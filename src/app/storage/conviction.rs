//! Phase 8C SQLite persistence (`v17` tables):
//! - `program_moa_attributes`
//! - `chembl_target_cache`
//! - `moa_hypotheses`
//! - `hypothesis_updates`
//! - `program_pk_pd_profiles`
//! - `program_cmc_checklists`

use std::str::FromStr;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};

use crate::app::storage::{
    StorageError, Store, invalid, parse_optional_decimal, parse_required_decimal,
};
use crate::domain::conviction::{CausalFactorKey, HypothesisUpdateRecord, MoaHypothesis};
use crate::domain::read_through::{ChEmblTargetBenchmark, EngineeredFixTag, ProgramMoaAttributes};
use crate::domain::research::DrugModality;
use crate::domain::target_biology::TargetActionType;
use crate::domain::translational_forensics::{
    CmcChecklistItem, PkPdCoverageTier, ProgramCmcChecklist, ProgramPkPdProfile,
};
use crate::engine::translational_forensics::{compute_pk_pd_coverage, score_cmc_checklist};
use crate::ids::{BiologicalTargetId, DrugProgramId, HypothesisUpdateId, MoaHypothesisId};

fn parse_dt(raw: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(invalid)
}

fn parse_hypothesis_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<MoaHypothesis, StorageError>> {
    let id_str: String = row.get(0)?;
    let program_id_str: Option<String> = row.get(1)?;
    let target_id_str: Option<String> = row.get(2)?;
    let action_str: Option<String> = row.get(3)?;
    let disease_cluster: String = row.get(4)?;
    let h_bio: Option<String> = row.get(5)?;
    let h_drug: Option<String> = row.get(6)?;
    let h_trial: Option<String> = row.get(7)?;
    let h_reg: Option<String> = row.get(8)?;
    let updated_str: String = row.get(9)?;

    Ok((|| {
        Ok(MoaHypothesis {
            id: MoaHypothesisId::from_str(&id_str).map_err(invalid)?,
            program_id: program_id_str
                .as_deref()
                .map(DrugProgramId::from_str)
                .transpose()
                .map_err(invalid)?,
            target_id: target_id_str
                .as_deref()
                .map(BiologicalTargetId::from_str)
                .transpose()
                .map_err(invalid)?,
            action_type: action_str
                .as_deref()
                .map(TargetActionType::from_str)
                .transpose()
                .map_err(invalid)?,
            disease_cluster,
            h_bio_prob: parse_required_decimal(h_bio, "h_bio_prob")?,
            h_drug_prob: parse_required_decimal(h_drug, "h_drug_prob")?,
            h_trial_prob: parse_required_decimal(h_trial, "h_trial_prob")?,
            h_reg_prob: parse_required_decimal(h_reg, "h_reg_prob")?,
            updated_at: parse_dt(&updated_str)?,
        })
    })())
}

impl Store {
    // ── Program MoA Attributes ──────────────────────────────────────────────

    pub fn get_program_moa_attributes(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<ProgramMoaAttributes>, StorageError> {
        self.conn
            .query_row(
                "SELECT program_id, engineered_fix_for_json, differentiation_notes, updated_at
                 FROM program_moa_attributes WHERE program_id = ?1",
                params![program_id.to_string()],
                |row| {
                    let pid_str: String = row.get(0)?;
                    let tags_json: String = row.get(1)?;
                    let notes: String = row.get(2)?;
                    let updated_str: String = row.get(3)?;
                    Ok((|| {
                        let engineered_fix_for: Vec<EngineeredFixTag> =
                            serde_json::from_str(&tags_json).map_err(invalid)?;
                        Ok(ProgramMoaAttributes {
                            program_id: DrugProgramId::from_str(&pid_str).map_err(invalid)?,
                            engineered_fix_for,
                            differentiation_notes: notes,
                            updated_at: parse_dt(&updated_str)?,
                        })
                    })())
                },
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_program_moa_attributes(
        &self,
        attrs: &ProgramMoaAttributes,
    ) -> Result<ProgramMoaAttributes, StorageError> {
        let tags_json = serde_json::to_string(&attrs.engineered_fix_for).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO program_moa_attributes (program_id, engineered_fix_for_json, differentiation_notes, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(program_id) DO UPDATE SET
                 engineered_fix_for_json = excluded.engineered_fix_for_json,
                 differentiation_notes = excluded.differentiation_notes,
                 updated_at = excluded.updated_at",
            params![
                attrs.program_id.to_string(),
                tags_json,
                attrs.differentiation_notes,
                attrs.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(attrs.clone())
    }

    // ── ChEMBL Target Cache ─────────────────────────────────────────────────

    pub fn get_chembl_target_cache(
        &self,
        hgnc_symbol: &str,
    ) -> Result<Option<ChEmblTargetBenchmark>, StorageError> {
        let sym = hgnc_symbol.trim().to_ascii_uppercase();
        self.conn
            .query_row(
                "SELECT payload_json FROM chembl_target_cache WHERE hgnc_symbol = ?1",
                params![sym],
                |row| {
                    let json: String = row.get(0)?;
                    Ok(serde_json::from_str::<ChEmblTargetBenchmark>(&json).map_err(invalid))
                },
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_chembl_target_cache(
        &self,
        benchmark: &ChEmblTargetBenchmark,
    ) -> Result<(), StorageError> {
        let sym = benchmark.hgnc_symbol.trim().to_ascii_uppercase();
        let json = serde_json::to_string(benchmark).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO chembl_target_cache (hgnc_symbol, target_chembl_id, payload_json, fetched_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(hgnc_symbol) DO UPDATE SET
                 target_chembl_id = excluded.target_chembl_id,
                 payload_json = excluded.payload_json,
                 fetched_at = excluded.fetched_at",
            params![
                sym,
                benchmark.target_chembl_id,
                json,
                benchmark.fetched_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    // ── MoA Hypotheses & Append-Only Updates ────────────────────────────────

    pub fn get_moa_hypothesis(
        &self,
        id: MoaHypothesisId,
    ) -> Result<Option<MoaHypothesis>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, program_id, target_id, action_type, disease_cluster,
                        h_bio_prob, h_drug_prob, h_trial_prob, h_reg_prob, updated_at
                 FROM moa_hypotheses WHERE id = ?1",
                params![id.to_string()],
                parse_hypothesis_row,
            )
            .optional()?
            .transpose()
    }

    pub fn get_moa_hypothesis_for_program(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<MoaHypothesis>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, program_id, target_id, action_type, disease_cluster,
                        h_bio_prob, h_drug_prob, h_trial_prob, h_reg_prob, updated_at
                 FROM moa_hypotheses WHERE program_id = ?1",
                params![program_id.to_string()],
                parse_hypothesis_row,
            )
            .optional()?
            .transpose()
    }

    /// Look up any peer hypothesis sharing `(target_id, action_type, disease_cluster)`
    /// to propagate shared `H_bio` updates.
    pub fn list_shared_biology_hypotheses(
        &self,
        target_id: BiologicalTargetId,
        action_type: TargetActionType,
        disease_cluster: &str,
    ) -> Result<Vec<MoaHypothesis>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, program_id, target_id, action_type, disease_cluster,
                    h_bio_prob, h_drug_prob, h_trial_prob, h_reg_prob, updated_at
             FROM moa_hypotheses
             WHERE target_id = ?1 AND action_type = ?2 AND disease_cluster = ?3",
        )?;
        let rows = stmt.query_map(
            params![target_id.to_string(), action_type.as_str(), disease_cluster],
            parse_hypothesis_row,
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn upsert_moa_hypothesis(
        &self,
        hyp: &MoaHypothesis,
    ) -> Result<MoaHypothesis, StorageError> {
        self.conn.execute(
            "INSERT INTO moa_hypotheses (
                id, program_id, target_id, action_type, disease_cluster,
                h_bio_prob, h_drug_prob, h_trial_prob, h_reg_prob, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(id) DO UPDATE SET
                program_id = excluded.program_id,
                target_id = excluded.target_id,
                action_type = excluded.action_type,
                disease_cluster = excluded.disease_cluster,
                h_bio_prob = excluded.h_bio_prob,
                h_drug_prob = excluded.h_drug_prob,
                h_trial_prob = excluded.h_trial_prob,
                h_reg_prob = excluded.h_reg_prob,
                updated_at = excluded.updated_at",
            params![
                hyp.id.to_string(),
                hyp.program_id.map(|p| p.to_string()),
                hyp.target_id.map(|t| t.to_string()),
                hyp.action_type.map(|a| a.as_str().to_string()),
                hyp.disease_cluster,
                hyp.h_bio_prob.to_string(),
                hyp.h_drug_prob.to_string(),
                hyp.h_trial_prob.to_string(),
                hyp.h_reg_prob.to_string(),
                hyp.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(hyp.clone())
    }

    pub fn insert_hypothesis_update(
        &self,
        rec: &HypothesisUpdateRecord,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO hypothesis_updates (
                id, hypothesis_id, factor_key, delta_log_odds,
                prior_prob, posterior_prob, event_label, rationale, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                rec.id.to_string(),
                rec.hypothesis_id.to_string(),
                rec.factor_key.as_str(),
                rec.delta_log_odds.to_string(),
                rec.prior_prob.to_string(),
                rec.posterior_prob.to_string(),
                rec.event_label,
                rec.rationale,
                rec.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn list_hypothesis_updates(
        &self,
        hypothesis_id: MoaHypothesisId,
        limit: usize,
    ) -> Result<Vec<HypothesisUpdateRecord>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, hypothesis_id, factor_key, delta_log_odds,
                    prior_prob, posterior_prob, event_label, rationale, created_at
             FROM hypothesis_updates
             WHERE hypothesis_id = ?1
             ORDER BY created_at DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![hypothesis_id.to_string(), limit as i64], |row| {
            let id_str: String = row.get(0)?;
            let hyp_str: String = row.get(1)?;
            let factor_str: String = row.get(2)?;
            let dl: Option<String> = row.get(3)?;
            let prior: Option<String> = row.get(4)?;
            let post: Option<String> = row.get(5)?;
            let event_label: String = row.get(6)?;
            let rationale: String = row.get(7)?;
            let created_str: String = row.get(8)?;
            Ok((|| -> Result<HypothesisUpdateRecord, StorageError> {
                Ok(HypothesisUpdateRecord {
                    id: HypothesisUpdateId::from_str(&id_str).map_err(invalid)?,
                    hypothesis_id: MoaHypothesisId::from_str(&hyp_str).map_err(invalid)?,
                    factor_key: CausalFactorKey::from_str(&factor_str).map_err(invalid)?,
                    delta_log_odds: parse_required_decimal(dl, "delta_log_odds")?,
                    prior_prob: parse_required_decimal(prior, "prior_prob")?,
                    posterior_prob: parse_required_decimal(post, "posterior_prob")?,
                    event_label,
                    rationale,
                    created_at: parse_dt(&created_str)?,
                })
            })())
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    // ── Program PK/PD Profiles ──────────────────────────────────────────────

    pub fn get_program_pk_pd_profile(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<ProgramPkPdProfile>, StorageError> {
        self.conn
            .query_row(
                "SELECT program_id, cmin_total_ng_ml, cmax_total_ng_ml, fu_plasma,
                        mw_da, ic50_nm, ic90_nm, notes, updated_at
                 FROM program_pk_pd_profiles WHERE program_id = ?1",
                params![program_id.to_string()],
                |row| {
                    let pid_str: String = row.get(0)?;
                    let cmin: Option<String> = row.get(1)?;
                    let cmax: Option<String> = row.get(2)?;
                    let fu: Option<String> = row.get(3)?;
                    let mw: Option<String> = row.get(4)?;
                    let ic50: Option<String> = row.get(5)?;
                    let ic90: Option<String> = row.get(6)?;
                    let notes: String = row.get(7)?;
                    let updated_str: String = row.get(8)?;
                    Ok((|| {
                        let raw = ProgramPkPdProfile {
                            program_id: DrugProgramId::from_str(&pid_str).map_err(invalid)?,
                            cmin_total_ng_ml: parse_optional_decimal(cmin)?,
                            cmax_total_ng_ml: parse_optional_decimal(cmax)?,
                            fu_plasma: parse_optional_decimal(fu)?,
                            mw_da: parse_optional_decimal(mw)?,
                            ic50_nm: parse_optional_decimal(ic50)?,
                            ic90_nm: parse_optional_decimal(ic90)?,
                            notes,
                            cmin_unbound_nm: None,
                            cmin_u_over_ic50: None,
                            cmin_u_over_ic90: None,
                            peak_trough_ratio: None,
                            coverage_tier: PkPdCoverageTier::Incomplete,
                            updated_at: parse_dt(&updated_str)?,
                        };
                        Ok(compute_pk_pd_coverage(&raw))
                    })())
                },
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_program_pk_pd_profile(
        &self,
        profile: &ProgramPkPdProfile,
    ) -> Result<ProgramPkPdProfile, StorageError> {
        let computed = compute_pk_pd_coverage(profile);
        self.conn.execute(
            "INSERT INTO program_pk_pd_profiles (
                program_id, cmin_total_ng_ml, cmax_total_ng_ml, fu_plasma,
                mw_da, ic50_nm, ic90_nm, notes, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(program_id) DO UPDATE SET
                cmin_total_ng_ml = excluded.cmin_total_ng_ml,
                cmax_total_ng_ml = excluded.cmax_total_ng_ml,
                fu_plasma = excluded.fu_plasma,
                mw_da = excluded.mw_da,
                ic50_nm = excluded.ic50_nm,
                ic90_nm = excluded.ic90_nm,
                notes = excluded.notes,
                updated_at = excluded.updated_at",
            params![
                computed.program_id.to_string(),
                computed.cmin_total_ng_ml.map(|d| d.to_string()),
                computed.cmax_total_ng_ml.map(|d| d.to_string()),
                computed.fu_plasma.map(|d| d.to_string()),
                computed.mw_da.map(|d| d.to_string()),
                computed.ic50_nm.map(|d| d.to_string()),
                computed.ic90_nm.map(|d| d.to_string()),
                computed.notes,
                computed.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(computed)
    }

    // ── Program CMC Checklists ──────────────────────────────────────────────

    pub fn get_program_cmc_checklist(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<ProgramCmcChecklist>, StorageError> {
        self.conn
            .query_row(
                "SELECT program_id, modality, items_json, updated_at
                 FROM program_cmc_checklists WHERE program_id = ?1",
                params![program_id.to_string()],
                |row| {
                    let pid_str: String = row.get(0)?;
                    let mod_str: String = row.get(1)?;
                    let items_json: String = row.get(2)?;
                    let updated_str: String = row.get(3)?;
                    Ok((|| {
                        let modality = DrugModality::from_str(&mod_str).map_err(invalid)?;
                        let items: Vec<CmcChecklistItem> =
                            serde_json::from_str(&items_json).map_err(invalid)?;
                        let (readiness_score_pct, readiness_tier) = score_cmc_checklist(&items);
                        Ok(ProgramCmcChecklist {
                            program_id: DrugProgramId::from_str(&pid_str).map_err(invalid)?,
                            modality,
                            readiness_score_pct,
                            readiness_tier,
                            items,
                            updated_at: parse_dt(&updated_str)?,
                        })
                    })())
                },
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_program_cmc_checklist(
        &self,
        checklist: &ProgramCmcChecklist,
    ) -> Result<ProgramCmcChecklist, StorageError> {
        let items_json = serde_json::to_string(&checklist.items).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO program_cmc_checklists (program_id, modality, items_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(program_id) DO UPDATE SET
                 modality = excluded.modality,
                 items_json = excluded.items_json,
                 updated_at = excluded.updated_at",
            params![
                checklist.program_id.to_string(),
                checklist.modality.as_str(),
                items_json,
                checklist.updated_at.to_rfc3339(),
            ],
        )?;
        let (readiness_score_pct, readiness_tier) = score_cmc_checklist(&checklist.items);
        Ok(ProgramCmcChecklist {
            program_id: checklist.program_id,
            modality: checklist.modality,
            readiness_score_pct,
            readiness_tier,
            items: checklist.items.clone(),
            updated_at: checklist.updated_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use crate::app::storage::Store;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::conviction::{CausalFactorKey, HypothesisUpdateRecord, MoaHypothesis};
    use crate::domain::read_through::{
        ChEmblDrugWarning, ChEmblTargetBenchmark, EngineeredFixTag, ProgramMoaAttributes,
    };
    use crate::domain::research::{DrugModality, DrugProgram, ProgramStage};
    use crate::domain::target_biology::{BiologicalTarget, TargetActionType};
    use crate::domain::translational_forensics::{
        CmcItemStatus, PkPdCoverageTier, ProgramCmcChecklist, ProgramPkPdProfile,
    };
    use crate::engine::translational_forensics::default_cmc_checklist_for_modality;
    use crate::ids::{BiologicalTargetId, DrugProgramId, HypothesisUpdateId, MoaHypothesisId};

    #[test]
    fn v17_migration_is_idempotent_and_persists_all_phase_8c_tables() {
        let store = Store::open_in_memory().expect("in-memory store");
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 17);
        // Re-running migrate on v17 must be a clean no-op.
        crate::app::storage::migrations::migrate(&store.conn).expect("idempotent v17");

        let asset = Asset::new(
            Ticker::new("TYK"),
            "Tyk2 Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset).unwrap();

        let now = Utc::now();
        let prog = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: asset.id(),
            name: "TYK-101".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "Allosteric TYK2 inhibitor".into(),
            indication: "Psoriasis".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(2_000_000_000)),
            probability_of_success: Some(dec!(45)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: Some(dec!(3.0)),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
        store.create_drug_program(&prog).unwrap();

        let target = BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "TYK2".into(),
            name: "Tyrosine kinase 2".into(),
            ensembl_id: Some("ENSG00000105397".into()),
            uniprot_id: None,
            biotype: None,
            pathway: None,
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        };
        store.create_biological_target(&target).unwrap();

        // 1. program_moa_attributes
        let moa = ProgramMoaAttributes {
            program_id: prog.id,
            engineered_fix_for: vec![
                EngineeredFixTag::NarrowTherapeuticIndex,
                EngineeredFixTag::OffTargetToxicity,
            ],
            differentiation_notes: "JH2 pseudokinase selective".into(),
            updated_at: now,
        };
        store.upsert_program_moa_attributes(&moa).unwrap();
        let loaded_moa = store.get_program_moa_attributes(prog.id).unwrap().unwrap();
        assert_eq!(loaded_moa.engineered_fix_for.len(), 2);

        // 2. chembl_target_cache
        let chembl = ChEmblTargetBenchmark {
            target_chembl_id: "CHEMBL3553".into(),
            hgnc_symbol: "TYK2".into(),
            pref_name: "TYK2".into(),
            approved_drug_count: 1,
            clinical_mechanism_count: 3,
            median_ic50_nm: Some(dec!(4.20)),
            best_ic50_nm: Some(dec!(0.80)),
            mechanism_actions: vec!["INHIBITOR".into()],
            drug_warnings: vec![ChEmblDrugWarning {
                molecule_chembl_id: "CHEMBL4297528".into(),
                warning_type: "Warning".into(),
                warning_class: None,
                description: None,
            }],
            fetched_at: now,
        };
        store.upsert_chembl_target_cache(&chembl).unwrap();
        let loaded_chembl = store.get_chembl_target_cache("tyk2").unwrap().unwrap();
        assert_eq!(loaded_chembl.target_chembl_id, "CHEMBL3553");
        assert_eq!(loaded_chembl.median_ic50_nm, Some(dec!(4.20)));

        // 3. moa_hypotheses & hypothesis_updates
        let hyp = MoaHypothesis {
            id: MoaHypothesisId::new(),
            program_id: Some(prog.id),
            target_id: Some(target.id),
            action_type: Some(TargetActionType::Inhibitor),
            disease_cluster: "immunology".into(),
            h_bio_prob: dec!(0.7500),
            h_drug_prob: dec!(0.8000),
            h_trial_prob: dec!(0.7000),
            h_reg_prob: dec!(0.9000),
            updated_at: now,
        };
        store.upsert_moa_hypothesis(&hyp).unwrap();
        let shared = store
            .list_shared_biology_hypotheses(target.id, TargetActionType::Inhibitor, "immunology")
            .unwrap();
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].id, hyp.id);

        let upd = HypothesisUpdateRecord {
            id: HypothesisUpdateId::new(),
            hypothesis_id: hyp.id,
            factor_key: CausalFactorKey::HBio,
            delta_log_odds: dec!(0.50),
            prior_prob: dec!(0.7500),
            posterior_prob: dec!(0.8318),
            event_label: "Rival Ph3 hit".into(),
            rationale: "Positive class read-through".into(),
            created_at: now,
        };
        store.insert_hypothesis_update(&upd).unwrap();
        let updates = store.list_hypothesis_updates(hyp.id, 10).unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].event_label, "Rival Ph3 hit");

        // 4. program_pk_pd_profiles
        let pk_pd = ProgramPkPdProfile {
            program_id: prog.id,
            cmin_total_ng_ml: Some(dec!(500)),
            cmax_total_ng_ml: Some(dec!(1500)),
            fu_plasma: Some(dec!(0.10)),
            mw_da: Some(dec!(500)),
            ic50_nm: Some(dec!(10)),
            ic90_nm: Some(dec!(50)),
            notes: "MAD cohort 3".into(),
            cmin_unbound_nm: None,
            cmin_u_over_ic50: None,
            cmin_u_over_ic90: None,
            peak_trough_ratio: None,
            coverage_tier: PkPdCoverageTier::Incomplete,
            updated_at: now,
        };
        let saved_pk = store.upsert_program_pk_pd_profile(&pk_pd).unwrap();
        assert_eq!(saved_pk.cmin_unbound_nm, Some(dec!(100.00)));
        assert_eq!(saved_pk.coverage_tier, PkPdCoverageTier::Robust);

        // 5. program_cmc_checklists
        let mut items = default_cmc_checklist_for_modality(DrugModality::SmallMolecule);
        items[0].status = CmcItemStatus::Pass;
        items[1].status = CmcItemStatus::Pass;
        let cmc = ProgramCmcChecklist {
            program_id: prog.id,
            modality: DrugModality::SmallMolecule,
            readiness_score_pct: None,
            readiness_tier: String::new(),
            items,
            updated_at: now,
        };
        let saved_cmc = store.upsert_program_cmc_checklist(&cmc).unwrap();
        assert_eq!(saved_cmc.readiness_score_pct, Some(dec!(100.0)));
        assert_eq!(saved_cmc.readiness_tier, "ready");
    }
}
