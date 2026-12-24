use chrono::{DateTime, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::domain::modality_fit::{
    EscapeStressTestInput, ModalityFitInput, PathwayInteractionEdge,
};
use crate::domain::surrogacy::{PreclinicalStudyInput, TranslationalChainInput};
use crate::domain::translational_forensics::{
    ChEmblAssayPotencySplit, ModalityPkPdSpec, PubChemCompoundProperties,
};

use super::{StorageError, Store, col_dt, col_json, col_opt_json, to_json, to_opt_json};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredPreclinicalStudyAudit {
    pub program_id: String,
    pub input: PreclinicalStudyInput,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTranslationalChain {
    pub program_id: String,
    pub input: TranslationalChainInput,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredModalityAudit {
    pub program_id: String,
    pub input: ModalityFitInput,
    #[serde(default)]
    pub escape_input: Option<EscapeStressTestInput>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedPathwayEdges {
    pub target_symbol: String,
    pub edges: Vec<PathwayInteractionEdge>,
    pub fetched_at: DateTime<Utc>,
}

fn normalize_symbol(symbol: &str) -> String {
    symbol.trim().to_ascii_uppercase()
}

impl Store {
    pub fn upsert_program_pkpd_spec(
        &self,
        program_id: &str,
        spec: &ModalityPkPdSpec,
        pubchem: Option<&PubChemCompoundProperties>,
        chembl_split: Option<&ChEmblAssayPotencySplit>,
    ) -> Result<StoredProgramPkPdSpec, StorageError> {
        let now = Utc::now();
        self.conn.execute(
            "INSERT INTO program_pkpd_specs (program_id, spec_json, pubchem_json, chembl_split_json, updated_at) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(program_id) DO UPDATE SET spec_json = excluded.spec_json, pubchem_json = excluded.pubchem_json,
                chembl_split_json = excluded.chembl_split_json, updated_at = excluded.updated_at",
            params![program_id, to_json(spec)?, to_opt_json(pubchem)?, to_opt_json(chembl_split)?, now.to_rfc3339()],
        )?;
        Ok(StoredProgramPkPdSpec {
            program_id: program_id.into(),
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
        self.query_opt(
            "SELECT program_id, spec_json, pubchem_json, chembl_split_json, updated_at FROM program_pkpd_specs WHERE program_id = ?1",
            params![program_id],
            |r| Ok(StoredProgramPkPdSpec { program_id: r.get(0)?, spec: col_json(r, 1)?, pubchem: col_opt_json(r, 2)?, chembl_split: col_opt_json(r, 3)?, updated_at: col_dt(r, 4)? }),
        )
    }

    pub fn upsert_preclinical_study_audit(
        &self,
        program_id: &str,
        input: &PreclinicalStudyInput,
    ) -> Result<StoredPreclinicalStudyAudit, StorageError> {
        let updated_at = self.upsert_json_doc(
            "preclinical_study_audits",
            "program_id",
            program_id,
            "input_json",
            "updated_at",
            input,
        )?;
        Ok(StoredPreclinicalStudyAudit {
            program_id: program_id.into(),
            input: input.clone(),
            updated_at,
        })
    }

    pub fn get_preclinical_study_audit(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredPreclinicalStudyAudit>, StorageError> {
        Ok(self
            .get_json_doc(
                "preclinical_study_audits",
                "program_id",
                program_id,
                "input_json",
                "updated_at",
            )?
            .map(|(input, updated_at)| StoredPreclinicalStudyAudit {
                program_id: program_id.into(),
                input,
                updated_at,
            }))
    }

    pub fn upsert_program_translational_chain(
        &self,
        program_id: &str,
        input: &TranslationalChainInput,
    ) -> Result<StoredTranslationalChain, StorageError> {
        let updated_at = self.upsert_json_doc(
            "program_translational_chains",
            "program_id",
            program_id,
            "input_json",
            "updated_at",
            input,
        )?;
        Ok(StoredTranslationalChain {
            program_id: program_id.into(),
            input: input.clone(),
            updated_at,
        })
    }

    pub fn get_program_translational_chain(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredTranslationalChain>, StorageError> {
        Ok(self
            .get_json_doc(
                "program_translational_chains",
                "program_id",
                program_id,
                "input_json",
                "updated_at",
            )?
            .map(|(input, updated_at)| StoredTranslationalChain {
                program_id: program_id.into(),
                input,
                updated_at,
            }))
    }

    pub fn upsert_program_modality_audit(
        &self,
        program_id: &str,
        input: &ModalityFitInput,
        escape_input: Option<&EscapeStressTestInput>,
    ) -> Result<StoredModalityAudit, StorageError> {
        let now = Utc::now();
        self.conn.execute(
            "INSERT INTO program_modality_audits (program_id, input_json, escape_input_json, updated_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(program_id) DO UPDATE SET input_json = excluded.input_json, escape_input_json = excluded.escape_input_json, updated_at = excluded.updated_at",
            params![program_id, to_json(input)?, to_opt_json(escape_input)?, now.to_rfc3339()],
        )?;
        Ok(StoredModalityAudit {
            program_id: program_id.into(),
            input: input.clone(),
            escape_input: escape_input.cloned(),
            updated_at: now,
        })
    }

    pub fn get_program_modality_audit(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredModalityAudit>, StorageError> {
        self.query_opt(
            "SELECT program_id, input_json, escape_input_json, updated_at FROM program_modality_audits WHERE program_id = ?1",
            params![program_id],
            |r| Ok(StoredModalityAudit { program_id: r.get(0)?, input: col_json(r, 1)?, escape_input: col_opt_json(r, 2)?, updated_at: col_dt(r, 3)? }),
        )
    }

    pub fn upsert_target_pathway_edges_cache(
        &self,
        target_symbol: &str,
        edges: &[PathwayInteractionEdge],
    ) -> Result<CachedPathwayEdges, StorageError> {
        let sym = normalize_symbol(target_symbol);
        let fetched_at = self.upsert_json_doc(
            "target_pathway_edges_cache",
            "target_symbol",
            &sym,
            "edges_json",
            "fetched_at",
            edges,
        )?;
        Ok(CachedPathwayEdges {
            target_symbol: sym,
            edges: edges.to_vec(),
            fetched_at,
        })
    }

    pub fn get_target_pathway_edges_cache(
        &self,
        target_symbol: &str,
    ) -> Result<Option<CachedPathwayEdges>, StorageError> {
        let sym = normalize_symbol(target_symbol);
        Ok(self
            .get_json_doc(
                "target_pathway_edges_cache",
                "target_symbol",
                &sym,
                "edges_json",
                "fetched_at",
            )?
            .map(|(edges, fetched_at)| CachedPathwayEdges {
                target_symbol: sym,
                edges,
                fetched_at,
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    use rust_decimal::dec;

    #[test]
    fn translational_modality_migration_v19_and_crud_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(
            version >= 19,
            "expected schema version >= 19, got {version}"
        );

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
        let loaded = store.get_program_pkpd_spec(pid).unwrap().unwrap();
        assert_eq!(
            (
                &loaded.program_id,
                &loaded.spec,
                &loaded.pubchem,
                &loaded.chembl_split
            ),
            (&pid.to_string(), &spec, &Some(pubchem), &Some(chembl_split))
        );
        store
            .upsert_program_pkpd_spec(pid, &spec, None, None)
            .unwrap();
        let upd = store.get_program_pkpd_spec(pid).unwrap().unwrap();
        assert!(upd.pubchem.is_none() && upd.chembl_split.is_none());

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
        assert_eq!(
            store
                .get_preclinical_study_audit(pid)
                .unwrap()
                .unwrap()
                .input,
            preclin
        );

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
        assert_eq!(
            store
                .get_program_translational_chain(pid)
                .unwrap()
                .unwrap()
                .input,
            chain
        );

        assert!(store.get_program_modality_audit(pid).unwrap().is_none());
        let mod_in = ModalityFitInput {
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
        let esc_in = EscapeStressTestInput {
            target_symbol: "EGFR".into(),
            therapeutic_area: TherapeuticArea::Oncology,
            edges: vec![],
            combination_targets: vec!["MET".into()],
            excluded_biomarkers: vec!["KRAS".into()],
        };
        store
            .upsert_program_modality_audit(pid, &mod_in, Some(&esc_in))
            .unwrap();
        let loaded_mod = store.get_program_modality_audit(pid).unwrap().unwrap();
        assert_eq!(
            (&loaded_mod.input, &loaded_mod.escape_input),
            (&mod_in, &Some(esc_in))
        );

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
        assert_eq!(
            (cached.target_symbol.as_str(), &cached.edges),
            ("EGFR", &edges)
        );
    }
}
