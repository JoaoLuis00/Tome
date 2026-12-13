//! Phase 9B SQLite persistence (v19):
//! - `program_pkpd_specs`: modality PK/PD specs + optional PubChem & ChEMBL potency splits
//! - `preclinical_study_audits`: preclinical study trap rubric inputs per program
//! - `program_translational_chains`: 4-link translational chain inputs per program
//! - `program_modality_audits`: modality-fit + optional escape-pathway stress test inputs per program
//! - `target_pathway_edges_cache`: cached Reactome directed pathway edges per target symbol

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::domain::modality_fit::{
    EscapeStressTestInput, ModalityFitInput, PathwayInteractionEdge,
};
use crate::domain::surrogacy::{PreclinicalStudyInput, TranslationalChainInput};
use crate::domain::translational_forensics::{
    ChEmblAssayPotencySplit, ModalityPkPdSpec, PubChemCompoundProperties,
};

use super::{StorageError, Store, invalid};

/// Persisted modality PK/PD spec and optional compound/assay metadata for a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredProgramPkPdSpec {
    pub program_id: String,
    pub spec: ModalityPkPdSpec,
    #[serde(default)]
    pub pubchem: Option<PubChemCompoundProperties>,
    #[serde(default)]
    pub chembl_split: Option<ChEmblAssayPotencySplit>,
    pub updated_at: DateTime<Utc>,
}

/// Persisted preclinical study trap rubric input for a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredPreclinicalStudyAudit {
    pub program_id: String,
    pub input: PreclinicalStudyInput,
    pub updated_at: DateTime<Utc>,
}

/// Persisted 4-link translational chain input for a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTranslationalChain {
    pub program_id: String,
    pub input: TranslationalChainInput,
    pub updated_at: DateTime<Utc>,
}

/// Persisted modality-fit + optional escape-pathway stress test inputs for a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredModalityAudit {
    pub program_id: String,
    pub input: ModalityFitInput,
    #[serde(default)]
    pub escape_input: Option<EscapeStressTestInput>,
    pub updated_at: DateTime<Utc>,
}

/// Cached Reactome directed pathway interaction edges keyed by target gene symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedPathwayEdges {
    pub target_symbol: String,
    pub edges: Vec<PathwayInteractionEdge>,
    pub fetched_at: DateTime<Utc>,
}

fn parse_dt(raw: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(invalid)
}

fn normalize_symbol(symbol: &str) -> String {
    symbol.trim().to_ascii_uppercase()
}

impl Store {
    // -----------------------------------------------------------------------
    // 1. Program PK/PD Specs
    // -----------------------------------------------------------------------

    pub fn upsert_program_pkpd_spec(
        &self,
        program_id: &str,
        spec: &ModalityPkPdSpec,
        pubchem: Option<&PubChemCompoundProperties>,
        chembl_split: Option<&ChEmblAssayPotencySplit>,
    ) -> Result<StoredProgramPkPdSpec, StorageError> {
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let spec_json = serde_json::to_string(spec).map_err(invalid)?;
        let pubchem_json = pubchem
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;
        let chembl_split_json = chembl_split
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;

        self.conn.execute(
            "INSERT INTO program_pkpd_specs (
                program_id, spec_json, pubchem_json, chembl_split_json, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(program_id) DO UPDATE SET
                spec_json = excluded.spec_json,
                pubchem_json = excluded.pubchem_json,
                chembl_split_json = excluded.chembl_split_json,
                updated_at = excluded.updated_at",
            params![
                program_id,
                spec_json,
                pubchem_json,
                chembl_split_json,
                now_str
            ],
        )?;

        Ok(StoredProgramPkPdSpec {
            program_id: program_id.to_string(),
            spec: spec.clone(),
            pubchem: pubchem.cloned(),
            chembl_split: chembl_split.cloned(),
            updated_at: now,
        })
    }

    pub fn get_program_pkpd_spec(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredProgramPkPdSpec>, StorageError> {
        let row = self
            .conn
            .query_row(
                "SELECT program_id, spec_json, pubchem_json, chembl_split_json, updated_at
                 FROM program_pkpd_specs
                 WHERE program_id = ?1",
                params![program_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()?;

        let Some((pid, spec_json, pubchem_json, chembl_split_json, updated_str)) = row else {
            return Ok(None);
        };
        let spec: ModalityPkPdSpec = serde_json::from_str(&spec_json).map_err(invalid)?;
        let pubchem: Option<PubChemCompoundProperties> = pubchem_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(invalid)?;
        let chembl_split: Option<ChEmblAssayPotencySplit> = chembl_split_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(invalid)?;
        let updated_at = parse_dt(&updated_str)?;

        Ok(Some(StoredProgramPkPdSpec {
            program_id: pid,
            spec,
            pubchem,
            chembl_split,
            updated_at,
        }))
    }

    // -----------------------------------------------------------------------
    // 2. Preclinical Study Audits
    // -----------------------------------------------------------------------

    pub fn upsert_preclinical_study_audit(
        &self,
        program_id: &str,
        input: &PreclinicalStudyInput,
    ) -> Result<StoredPreclinicalStudyAudit, StorageError> {
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let input_json = serde_json::to_string(input).map_err(invalid)?;

        self.conn.execute(
            "INSERT INTO preclinical_study_audits (program_id, input_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(program_id) DO UPDATE SET
                input_json = excluded.input_json,
                updated_at = excluded.updated_at",
            params![program_id, input_json, now_str],
        )?;

        Ok(StoredPreclinicalStudyAudit {
            program_id: program_id.to_string(),
            input: input.clone(),
            updated_at: now,
        })
    }

    pub fn get_preclinical_study_audit(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredPreclinicalStudyAudit>, StorageError> {
        let row = self
            .conn
            .query_row(
                "SELECT program_id, input_json, updated_at
                 FROM preclinical_study_audits
                 WHERE program_id = ?1",
                params![program_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;

        let Some((pid, input_json, updated_str)) = row else {
            return Ok(None);
        };
        let input: PreclinicalStudyInput = serde_json::from_str(&input_json).map_err(invalid)?;
        let updated_at = parse_dt(&updated_str)?;

        Ok(Some(StoredPreclinicalStudyAudit {
            program_id: pid,
            input,
            updated_at,
        }))
    }

    // -----------------------------------------------------------------------
    // 3. Program Translational Chains
    // -----------------------------------------------------------------------

    pub fn upsert_program_translational_chain(
        &self,
        program_id: &str,
        input: &TranslationalChainInput,
    ) -> Result<StoredTranslationalChain, StorageError> {
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let input_json = serde_json::to_string(input).map_err(invalid)?;

        self.conn.execute(
            "INSERT INTO program_translational_chains (program_id, input_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(program_id) DO UPDATE SET
                input_json = excluded.input_json,
                updated_at = excluded.updated_at",
            params![program_id, input_json, now_str],
        )?;

        Ok(StoredTranslationalChain {
            program_id: program_id.to_string(),
            input: input.clone(),
            updated_at: now,
        })
    }

    pub fn get_program_translational_chain(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredTranslationalChain>, StorageError> {
        let row = self
            .conn
            .query_row(
                "SELECT program_id, input_json, updated_at
                 FROM program_translational_chains
                 WHERE program_id = ?1",
                params![program_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;

        let Some((pid, input_json, updated_str)) = row else {
            return Ok(None);
        };
        let input: TranslationalChainInput = serde_json::from_str(&input_json).map_err(invalid)?;
        let updated_at = parse_dt(&updated_str)?;

        Ok(Some(StoredTranslationalChain {
            program_id: pid,
            input,
            updated_at,
        }))
    }

    // -----------------------------------------------------------------------
    // 4. Program Modality Audits
    // -----------------------------------------------------------------------

    pub fn upsert_program_modality_audit(
        &self,
        program_id: &str,
        input: &ModalityFitInput,
        escape_input: Option<&EscapeStressTestInput>,
    ) -> Result<StoredModalityAudit, StorageError> {
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let input_json = serde_json::to_string(input).map_err(invalid)?;
        let escape_input_json = escape_input
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;

        self.conn.execute(
            "INSERT INTO program_modality_audits (
                program_id, input_json, escape_input_json, updated_at
             ) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(program_id) DO UPDATE SET
                input_json = excluded.input_json,
                escape_input_json = excluded.escape_input_json,
                updated_at = excluded.updated_at",
            params![program_id, input_json, escape_input_json, now_str],
        )?;

        Ok(StoredModalityAudit {
            program_id: program_id.to_string(),
            input: input.clone(),
            escape_input: escape_input.cloned(),
            updated_at: now,
        })
    }

    pub fn get_program_modality_audit(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredModalityAudit>, StorageError> {
        let row = self
            .conn
            .query_row(
                "SELECT program_id, input_json, escape_input_json, updated_at
                 FROM program_modality_audits
                 WHERE program_id = ?1",
                params![program_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;

        let Some((pid, input_json, escape_input_json, updated_str)) = row else {
            return Ok(None);
        };
        let input: ModalityFitInput = serde_json::from_str(&input_json).map_err(invalid)?;
        let escape_input: Option<EscapeStressTestInput> = escape_input_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(invalid)?;
        let updated_at = parse_dt(&updated_str)?;

        Ok(Some(StoredModalityAudit {
            program_id: pid,
            input,
            escape_input,
            updated_at,
        }))
    }

    // -----------------------------------------------------------------------
    // 5. Target Pathway Edges Cache
    // -----------------------------------------------------------------------

    pub fn upsert_target_pathway_edges_cache(
        &self,
        target_symbol: &str,
        edges: &[PathwayInteractionEdge],
    ) -> Result<CachedPathwayEdges, StorageError> {
        let symbol = normalize_symbol(target_symbol);
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let edges_json = serde_json::to_string(edges).map_err(invalid)?;

        self.conn.execute(
            "INSERT INTO target_pathway_edges_cache (target_symbol, edges_json, fetched_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(target_symbol) DO UPDATE SET
                edges_json = excluded.edges_json,
                fetched_at = excluded.fetched_at",
            params![symbol, edges_json, now_str],
        )?;

        Ok(CachedPathwayEdges {
            target_symbol: symbol,
            edges: edges.to_vec(),
            fetched_at: now,
        })
    }

    pub fn get_target_pathway_edges_cache(
        &self,
        target_symbol: &str,
    ) -> Result<Option<CachedPathwayEdges>, StorageError> {
        let symbol = normalize_symbol(target_symbol);
        let row = self
            .conn
            .query_row(
                "SELECT target_symbol, edges_json, fetched_at
                 FROM target_pathway_edges_cache
                 WHERE target_symbol = ?1",
                params![symbol],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;

        let Some((sym, edges_json, fetched_str)) = row else {
            return Ok(None);
        };
        let edges: Vec<PathwayInteractionEdge> =
            serde_json::from_str(&edges_json).map_err(invalid)?;
        let fetched_at = parse_dt(&fetched_str)?;

        Ok(Some(CachedPathwayEdges {
            target_symbol: sym,
            edges,
            fetched_at,
        }))
    }
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;

    use crate::domain::clinical_evidence::TherapeuticArea;
    use crate::domain::modality_fit::{
        EscapeStressTestInput, ModalityFitInput, PathwayEdgeKind, PathwayInteractionEdge,
        TargetFunctionClass, TargetLocalization, TumorVsNormalExpression,
    };
    use crate::domain::research::DrugModality;
    use crate::domain::surrogacy::{
        Link1ExposureInput, Link2TargetEngagementInput, Link3PdBiomarkerInput, Link4SurrogacyInput,
        PreclinicalAnimalModel, PreclinicalDosingRegimen, PreclinicalStudyInput,
        TranslationalChainInput,
    };
    use crate::domain::target_biology::{GeneticDirectionality, TargetActionType};
    use crate::domain::translational_forensics::{
        ChEmblAssayPotencySplit, CnsPermeabilityTier, ModalityPkPdSpec, PubChemCompoundProperties,
    };

    use super::*;

    #[test]
    fn phase9b_migration_v19_and_crud_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(
            version >= 19,
            "expected schema version >= 19, got {version}"
        );

        // 1. program_pkpd_specs
        let pid = "prog-9b-1";
        assert!(store.get_program_pkpd_spec(pid).unwrap().is_none());

        let spec = ModalityPkPdSpec::SmallMolecule {
            fu_plasma: dec!(0.05),
            kpuu: dec!(0.8),
            half_life_hours: dec!(12),
            dosing_interval_hours: dec!(24),
            cmax_total_nm: dec!(1000),
            cmin_total_nm: dec!(250),
            biochemical_ic50_nm: dec!(2),
            cellular_ic50_nm: dec!(10),
            hill_n: dec!(1),
            free_noael_nm: Some(dec!(500)),
            herg_ic50_nm: Some(dec!(2000)),
        };
        let pubchem = PubChemCompoundProperties {
            cid: 12345,
            query_name: "compound-x".into(),
            molecular_weight_da: Some(dec!(380.4)),
            xlogp: Some(dec!(2.5)),
            tpsa: Some(dec!(65.0)),
            hbond_donor_count: Some(1),
            hbond_acceptor_count: Some(5),
            canonical_smiles: Some("CCO".into()),
            inchikey: Some("LFQSCWFLJHTTHZ-UHFFFAOYSA-N".into()),
            cns_mpo_score: Some(dec!(4.8)),
            bbb_permeability_tier: CnsPermeabilityTier::High,
            estimated_kpuu: dec!(0.65),
        };
        let chembl_split = ChEmblAssayPotencySplit {
            target_chembl_id: Some("CHEMBL203".into()),
            biochemical_median_ic50_nm: Some(dec!(2.1)),
            biochemical_best_ic50_nm: Some(dec!(0.9)),
            biochemical_sample_count: 14,
            cellular_median_ic50_nm: Some(dec!(11.5)),
            cellular_best_ic50_nm: Some(dec!(5.0)),
            cellular_sample_count: 8,
            biochemical_to_cellular_shift: Some(dec!(5.48)),
        };

        store
            .upsert_program_pkpd_spec(pid, &spec, Some(&pubchem), Some(&chembl_split))
            .unwrap();
        let loaded_pkpd = store.get_program_pkpd_spec(pid).unwrap().unwrap();
        assert_eq!(loaded_pkpd.program_id, pid);
        assert_eq!(loaded_pkpd.spec, spec);
        assert_eq!(loaded_pkpd.pubchem, Some(pubchem));
        assert_eq!(loaded_pkpd.chembl_split, Some(chembl_split));

        // Update clearing optional metadata
        store
            .upsert_program_pkpd_spec(pid, &spec, None, None)
            .unwrap();
        let updated_pkpd = store.get_program_pkpd_spec(pid).unwrap().unwrap();
        assert!(updated_pkpd.pubchem.is_none());
        assert!(updated_pkpd.chembl_split.is_none());

        // 2. preclinical_study_audits
        assert!(store.get_preclinical_study_audit(pid).unwrap().is_none());
        let preclin = PreclinicalStudyInput {
            study_label: "PDX NSCLC study".into(),
            dosing_regimen: PreclinicalDosingRegimen::TherapeuticEstablishedDisease,
            mouse_to_human_auc_multiple: Some(dec!(1.8)),
            animal_model: PreclinicalAnimalModel::Pdx,
            species_target_homology_pct: Some(dec!(95)),
            cross_reactivity_confirmed: Some(true),
            blinded: Some(true),
            randomized: Some(true),
            sample_size_per_arm: Some(12),
            power_calculation_reported: Some(true),
            vehicle_or_formulation_artifact: false,
            vehicle_notes: String::new(),
        };
        store.upsert_preclinical_study_audit(pid, &preclin).unwrap();
        let loaded_preclin = store.get_preclinical_study_audit(pid).unwrap().unwrap();
        assert_eq!(loaded_preclin.input, preclin);

        // 3. program_translational_chains
        assert!(
            store
                .get_program_translational_chain(pid)
                .unwrap()
                .is_none()
        );
        let chain = TranslationalChainInput {
            program_name: "PROG-9B".into(),
            link1_exposure: Link1ExposureInput::default(),
            link2_target_engagement: Link2TargetEngagementInput::default(),
            link3_pd_biomarker: Link3PdBiomarkerInput::default(),
            link4_surrogacy: Link4SurrogacyInput::default(),
        };
        store
            .upsert_program_translational_chain(pid, &chain)
            .unwrap();
        let loaded_chain = store.get_program_translational_chain(pid).unwrap().unwrap();
        assert_eq!(loaded_chain.input, chain);

        // 4. program_modality_audits
        assert!(store.get_program_modality_audit(pid).unwrap().is_none());
        let modality_input = ModalityFitInput {
            target_symbol: "EGFR".into(),
            modality: DrugModality::SmallMolecule,
            action_type: TargetActionType::Inhibitor,
            therapeutic_area: TherapeuticArea::Oncology,
            localization: TargetLocalization::Transmembrane,
            function_class: TargetFunctionClass::Enzymatic,
            expression: TumorVsNormalExpression::default(),
            genetic_directionality: GeneticDirectionality::default(),
            genetic_constraint: None,
            safety_liabilities: vec![],
            phewas_associations: vec![],
            adc: None,
            protac: None,
            oligo: None,
            biologic: None,
        };
        let escape_input = EscapeStressTestInput {
            target_symbol: "EGFR".into(),
            therapeutic_area: TherapeuticArea::Oncology,
            edges: vec![],
            combination_targets: vec!["MET".into()],
            excluded_biomarkers: vec!["KRAS".into()],
        };
        store
            .upsert_program_modality_audit(pid, &modality_input, Some(&escape_input))
            .unwrap();
        let loaded_mod = store.get_program_modality_audit(pid).unwrap().unwrap();
        assert_eq!(loaded_mod.input, modality_input);
        assert_eq!(loaded_mod.escape_input, Some(escape_input));

        // 5. target_pathway_edges_cache (normalizes symbol to uppercase)
        assert!(
            store
                .get_target_pathway_edges_cache("egfr")
                .unwrap()
                .is_none()
        );
        let edges = vec![PathwayInteractionEdge {
            source_symbol: "EGFR".into(),
            target_symbol: "MET".into(),
            edge_kind: PathwayEdgeKind::CompensatesParallel,
            pathway_id: "R-HSA-177929".into(),
            pathway_name: "Signaling by EGFR".into(),
            confidence: Some(dec!(0.92)),
            source_database: "Reactome".into(),
        }];
        store
            .upsert_target_pathway_edges_cache(" egfr ", &edges)
            .unwrap();
        let cached = store
            .get_target_pathway_edges_cache("EGFR")
            .unwrap()
            .unwrap();
        assert_eq!(cached.target_symbol, "EGFR");
        assert_eq!(cached.edges, edges);
    }
}
