use rusqlite::params;

use crate::app::storage::{
    StorageError, Store, col_dec, col_dt, col_json, col_opt_dec, col_opt_parse, col_parse, to_json,
};
use crate::domain::conviction::{HypothesisUpdateRecord, MoaHypothesis};
use crate::domain::read_through::{ChEmblTargetBenchmark, ProgramMoaAttributes};
use crate::domain::target_biology::TargetActionType;
use crate::domain::translational_forensics::{
    PkPdCoverageTier, ProgramCmcChecklist, ProgramPkPdProfile,
};
use crate::engine::translational_forensics::{compute_pk_pd_coverage, score_cmc_checklist};
use crate::ids::{BiologicalTargetId, DrugProgramId, MoaHypothesisId};

fn parse_hypothesis_row(r: &rusqlite::Row<'_>) -> Result<MoaHypothesis, StorageError> {
    Ok(MoaHypothesis {
        id: col_parse(r, 0)?,
        program_id: col_opt_parse(r, 1)?,
        target_id: col_opt_parse(r, 2)?,
        action_type: col_opt_parse(r, 3)?,
        disease_cluster: r.get(4)?,
        h_bio_prob: col_dec(r, 5, "h_bio_prob")?,
        h_drug_prob: col_dec(r, 6, "h_drug_prob")?,
        h_trial_prob: col_dec(r, 7, "h_trial_prob")?,
        h_reg_prob: col_dec(r, 8, "h_reg_prob")?,
        updated_at: col_dt(r, 9)?,
    })
}

const HYP_COLS: &str = "id, program_id, target_id, action_type, disease_cluster, h_bio_prob, h_drug_prob, h_trial_prob, h_reg_prob, updated_at";

impl Store {
    pub fn get_program_moa_attributes(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<ProgramMoaAttributes>, StorageError> {
        self.query_opt(
            "SELECT program_id, engineered_fix_for_json, differentiation_notes, updated_at FROM program_moa_attributes WHERE program_id = ?1",
            params![program_id.to_string()],
            |r| Ok(ProgramMoaAttributes { program_id: col_parse(r, 0)?, engineered_fix_for: col_json(r, 1)?, differentiation_notes: r.get(2)?, updated_at: col_dt(r, 3)? }),
        )
    }

    pub fn upsert_program_moa_attributes(
        &self,
        attrs: &ProgramMoaAttributes,
    ) -> Result<ProgramMoaAttributes, StorageError> {
        let tags_json = to_json(&attrs.engineered_fix_for)?;
        self.conn.execute(
            "INSERT INTO program_moa_attributes (program_id, engineered_fix_for_json, differentiation_notes, updated_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(program_id) DO UPDATE SET engineered_fix_for_json = excluded.engineered_fix_for_json,
                differentiation_notes = excluded.differentiation_notes, updated_at = excluded.updated_at",
            params![attrs.program_id.to_string(), tags_json, attrs.differentiation_notes, attrs.updated_at.to_rfc3339()],
        )?;
        Ok(attrs.clone())
    }

    pub fn get_chembl_target_cache(
        &self,
        hgnc_symbol: &str,
    ) -> Result<Option<ChEmblTargetBenchmark>, StorageError> {
        self.query_opt(
            "SELECT payload_json FROM chembl_target_cache WHERE hgnc_symbol = ?1",
            params![hgnc_symbol.trim().to_ascii_uppercase()],
            |r| col_json(r, 0),
        )
    }

    pub fn upsert_chembl_target_cache(
        &self,
        benchmark: &ChEmblTargetBenchmark,
    ) -> Result<(), StorageError> {
        let sym = benchmark.hgnc_symbol.trim().to_ascii_uppercase();
        self.conn.execute(
            "INSERT INTO chembl_target_cache (hgnc_symbol, target_chembl_id, payload_json, fetched_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(hgnc_symbol) DO UPDATE SET target_chembl_id = excluded.target_chembl_id, payload_json = excluded.payload_json, fetched_at = excluded.fetched_at",
            params![sym, benchmark.target_chembl_id, to_json(benchmark)?, benchmark.fetched_at.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_moa_hypothesis(
        &self,
        id: MoaHypothesisId,
    ) -> Result<Option<MoaHypothesis>, StorageError> {
        self.query_opt(
            &format!("SELECT {HYP_COLS} FROM moa_hypotheses WHERE id = ?1"),
            params![id.to_string()],
            parse_hypothesis_row,
        )
    }

    pub fn get_moa_hypothesis_for_program(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<MoaHypothesis>, StorageError> {
        self.query_opt(
            &format!("SELECT {HYP_COLS} FROM moa_hypotheses WHERE program_id = ?1"),
            params![program_id.to_string()],
            parse_hypothesis_row,
        )
    }

    pub fn list_shared_biology_hypotheses(
        &self,
        target_id: BiologicalTargetId,
        action_type: TargetActionType,
        disease_cluster: &str,
    ) -> Result<Vec<MoaHypothesis>, StorageError> {
        self.query_all(
            &format!("SELECT {HYP_COLS} FROM moa_hypotheses WHERE target_id = ?1 AND action_type = ?2 AND disease_cluster = ?3"),
            params![target_id.to_string(), action_type.as_str(), disease_cluster],
            parse_hypothesis_row,
        )
    }

    pub fn upsert_moa_hypothesis(
        &self,
        hyp: &MoaHypothesis,
    ) -> Result<MoaHypothesis, StorageError> {
        self.conn.execute(
            "INSERT INTO moa_hypotheses (id, program_id, target_id, action_type, disease_cluster, h_bio_prob, h_drug_prob, h_trial_prob, h_reg_prob, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(id) DO UPDATE SET program_id = excluded.program_id, target_id = excluded.target_id,
                action_type = excluded.action_type, disease_cluster = excluded.disease_cluster, h_bio_prob = excluded.h_bio_prob,
                h_drug_prob = excluded.h_drug_prob, h_trial_prob = excluded.h_trial_prob, h_reg_prob = excluded.h_reg_prob, updated_at = excluded.updated_at",
            params![
                hyp.id.to_string(), hyp.program_id.map(|p| p.to_string()), hyp.target_id.map(|t| t.to_string()),
                hyp.action_type.map(|a| a.as_str().to_string()), hyp.disease_cluster,
                hyp.h_bio_prob.to_string(), hyp.h_drug_prob.to_string(), hyp.h_trial_prob.to_string(),
                hyp.h_reg_prob.to_string(), hyp.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(hyp.clone())
    }

    pub fn insert_hypothesis_update(
        &self,
        rec: &HypothesisUpdateRecord,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO hypothesis_updates (id, hypothesis_id, factor_key, delta_log_odds, prior_prob, posterior_prob, event_label, rationale, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                rec.id.to_string(), rec.hypothesis_id.to_string(), rec.factor_key.as_str(),
                rec.delta_log_odds.to_string(), rec.prior_prob.to_string(), rec.posterior_prob.to_string(),
                rec.event_label, rec.rationale, rec.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn list_hypothesis_updates(
        &self,
        hypothesis_id: MoaHypothesisId,
        limit: usize,
    ) -> Result<Vec<HypothesisUpdateRecord>, StorageError> {
        self.query_all(
            "SELECT id, hypothesis_id, factor_key, delta_log_odds, prior_prob, posterior_prob, event_label, rationale, created_at
             FROM hypothesis_updates WHERE hypothesis_id = ?1 ORDER BY created_at DESC LIMIT ?2",
            params![hypothesis_id.to_string(), limit as i64],
            |r| Ok(HypothesisUpdateRecord {
                id: col_parse(r, 0)?, hypothesis_id: col_parse(r, 1)?, factor_key: col_parse(r, 2)?,
                delta_log_odds: col_dec(r, 3, "delta_log_odds")?, prior_prob: col_dec(r, 4, "prior_prob")?,
                posterior_prob: col_dec(r, 5, "posterior_prob")?, event_label: r.get(6)?,
                rationale: r.get(7)?, created_at: col_dt(r, 8)?,
            }),
        )
    }

    pub fn get_program_pk_pd_profile(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<ProgramPkPdProfile>, StorageError> {
        self.query_opt(
            "SELECT program_id, cmin_total_ng_ml, cmax_total_ng_ml, fu_plasma, mw_da, ic50_nm, ic90_nm, notes, updated_at
             FROM program_pk_pd_profiles WHERE program_id = ?1",
            params![program_id.to_string()],
            |r| Ok(compute_pk_pd_coverage(&ProgramPkPdProfile {
                program_id: col_parse(r, 0)?, cmin_total_ng_ml: col_opt_dec(r, 1)?, cmax_total_ng_ml: col_opt_dec(r, 2)?,
                fu_plasma: col_opt_dec(r, 3)?, mw_da: col_opt_dec(r, 4)?, ic50_nm: col_opt_dec(r, 5)?,
                ic90_nm: col_opt_dec(r, 6)?, notes: r.get(7)?, cmin_unbound_nm: None, cmin_u_over_ic50: None,
                cmin_u_over_ic90: None, peak_trough_ratio: None, coverage_tier: PkPdCoverageTier::Incomplete,
                updated_at: col_dt(r, 8)?,
            })),
        )
    }

    pub fn upsert_program_pk_pd_profile(
        &self,
        profile: &ProgramPkPdProfile,
    ) -> Result<ProgramPkPdProfile, StorageError> {
        let c = compute_pk_pd_coverage(profile);
        let opt_s = |d: Option<rust_decimal::Decimal>| d.map(|v| v.to_string());
        self.conn.execute(
            "INSERT INTO program_pk_pd_profiles (program_id, cmin_total_ng_ml, cmax_total_ng_ml, fu_plasma, mw_da, ic50_nm, ic90_nm, notes, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(program_id) DO UPDATE SET cmin_total_ng_ml = excluded.cmin_total_ng_ml, cmax_total_ng_ml = excluded.cmax_total_ng_ml,
                fu_plasma = excluded.fu_plasma, mw_da = excluded.mw_da, ic50_nm = excluded.ic50_nm, ic90_nm = excluded.ic90_nm,
                notes = excluded.notes, updated_at = excluded.updated_at",
            params![c.program_id.to_string(), opt_s(c.cmin_total_ng_ml), opt_s(c.cmax_total_ng_ml), opt_s(c.fu_plasma), opt_s(c.mw_da), opt_s(c.ic50_nm), opt_s(c.ic90_nm), c.notes, c.updated_at.to_rfc3339()],
        )?;
        Ok(c)
    }

    pub fn get_program_cmc_checklist(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<ProgramCmcChecklist>, StorageError> {
        self.query_opt(
            "SELECT program_id, modality, items_json, updated_at FROM program_cmc_checklists WHERE program_id = ?1",
            params![program_id.to_string()],
            |r| {
                let items: Vec<_> = col_json(r, 2)?;
                let (readiness_score_pct, readiness_tier) = score_cmc_checklist(&items);
                Ok(ProgramCmcChecklist {
                    program_id: col_parse(r, 0)?, modality: col_parse(r, 1)?,
                    readiness_score_pct, readiness_tier, items, updated_at: col_dt(r, 3)?,
                })
            },
        )
    }

    pub fn upsert_program_cmc_checklist(
        &self,
        checklist: &ProgramCmcChecklist,
    ) -> Result<ProgramCmcChecklist, StorageError> {
        self.conn.execute(
            "INSERT INTO program_cmc_checklists (program_id, modality, items_json, updated_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(program_id) DO UPDATE SET modality = excluded.modality, items_json = excluded.items_json, updated_at = excluded.updated_at",
            params![checklist.program_id.to_string(), checklist.modality.as_str(), to_json(&checklist.items)?, checklist.updated_at.to_rfc3339()],
        )?;
        let (readiness_score_pct, readiness_tier) = score_cmc_checklist(&checklist.items);
        Ok(ProgramCmcChecklist {
            readiness_score_pct,
            readiness_tier,
            ..checklist.clone()
        })
    }
}

#[cfg(test)]
mod tests {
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
    use chrono::Utc;
    use rust_decimal::dec;

    #[test]
    fn v17_migration_is_idempotent_and_persists_all_phase_8c_tables() {
        let store = Store::open_in_memory().unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(version >= 17);
        crate::app::storage::migrations::migrate(&store.conn).unwrap();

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

        store
            .upsert_program_moa_attributes(&ProgramMoaAttributes {
                program_id: prog.id,
                engineered_fix_for: vec![
                    EngineeredFixTag::NarrowTherapeuticIndex,
                    EngineeredFixTag::OffTargetToxicity,
                ],
                differentiation_notes: "JH2 pseudokinase selective".into(),
                updated_at: now,
            })
            .unwrap();
        assert_eq!(
            store
                .get_program_moa_attributes(prog.id)
                .unwrap()
                .unwrap()
                .engineered_fix_for
                .len(),
            2
        );

        store
            .upsert_chembl_target_cache(&ChEmblTargetBenchmark {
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
            })
            .unwrap();
        let chembl = store.get_chembl_target_cache("tyk2").unwrap().unwrap();
        assert_eq!(
            (chembl.target_chembl_id.as_str(), chembl.median_ic50_nm),
            ("CHEMBL3553", Some(dec!(4.20)))
        );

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
        assert_eq!((shared.len(), shared[0].id), (1, hyp.id));
        store
            .insert_hypothesis_update(&HypothesisUpdateRecord {
                id: HypothesisUpdateId::new(),
                hypothesis_id: hyp.id,
                factor_key: CausalFactorKey::HBio,
                delta_log_odds: dec!(0.50),
                prior_prob: dec!(0.7500),
                posterior_prob: dec!(0.8318),
                event_label: "Rival Ph3 hit".into(),
                rationale: "Positive class read-through".into(),
                created_at: now,
            })
            .unwrap();
        let updates = store.list_hypothesis_updates(hyp.id, 10).unwrap();
        assert_eq!(
            (updates.len(), updates[0].event_label.as_str()),
            (1, "Rival Ph3 hit")
        );

        let saved_pk = store
            .upsert_program_pk_pd_profile(&ProgramPkPdProfile {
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
            })
            .unwrap();
        assert_eq!(
            (saved_pk.cmin_unbound_nm, saved_pk.coverage_tier),
            (Some(dec!(100.00)), PkPdCoverageTier::Robust)
        );

        let mut items = default_cmc_checklist_for_modality(DrugModality::SmallMolecule);
        items[0].status = CmcItemStatus::Pass;
        items[1].status = CmcItemStatus::Pass;
        let saved_cmc = store
            .upsert_program_cmc_checklist(&ProgramCmcChecklist {
                program_id: prog.id,
                modality: DrugModality::SmallMolecule,
                readiness_score_pct: None,
                readiness_tier: String::new(),
                items,
                updated_at: now,
            })
            .unwrap();
        assert_eq!(
            (
                saved_cmc.readiness_score_pct,
                saved_cmc.readiness_tier.as_str()
            ),
            (Some(dec!(100.0)), "ready")
        );
    }
}
