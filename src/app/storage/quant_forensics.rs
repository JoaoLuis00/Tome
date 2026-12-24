use std::collections::HashMap;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::clinical_evidence::{ReadoutEndpoint, TrialReadout};
use crate::domain::commercial_ip::{CommercialModel, IpExclusivityProfile};
use crate::domain::competitive_matrix::{
    CompetitiveProgramEntry, TherapeuticAreaWeighting, TrialBaselineVector,
};
use crate::domain::safety_forensics::TrialSafetyProfile;
use crate::ids::{ClinicalTrialId, DrugProgramId};

use super::{StorageError, Store, col_dt, col_json, col_parse, from_json, to_json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredReadoutEndpoint {
    pub nct_id: String,
    #[serde(default)]
    pub program_id: Option<String>,
    #[serde(flatten)]
    pub endpoint: ReadoutEndpoint,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredTrialBaselineVector {
    pub nct_id: String,
    #[serde(default)]
    pub program_id: Option<String>,
    #[serde(default)]
    pub label: String,
    pub vector: TrialBaselineVector,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitiveMatrixSet {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub target_or_indication: String,
    #[serde(default)]
    pub therapeutic_area: TherapeuticAreaWeighting,
    #[serde(default)]
    pub entries: Vec<CompetitiveProgramEntry>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn normalize_nct(nct_id: &str) -> String {
    nct_id.trim().to_ascii_uppercase()
}

fn ta_as_str(ta: TherapeuticAreaWeighting) -> &'static str {
    match ta {
        TherapeuticAreaWeighting::Oncology => "oncology",
        TherapeuticAreaWeighting::Immunology => "immunology",
        TherapeuticAreaWeighting::CnsGeneral => "cns_general",
    }
}

fn parse_ta(raw: &str) -> TherapeuticAreaWeighting {
    match raw.trim().to_ascii_lowercase().as_str() {
        "immunology" => TherapeuticAreaWeighting::Immunology,
        "cns_general" => TherapeuticAreaWeighting::CnsGeneral,
        _ => TherapeuticAreaWeighting::Oncology,
    }
}

fn parse_matrix_set_row(r: &rusqlite::Row<'_>) -> Result<CompetitiveMatrixSet, StorageError> {
    let ta_raw: String = r.get(3)?;
    Ok(CompetitiveMatrixSet {
        id: col_parse(r, 0)?,
        name: r.get(1)?,
        target_or_indication: r.get(2)?,
        therapeutic_area: parse_ta(&ta_raw),
        entries: col_json(r, 4)?,
        created_at: col_dt(r, 5)?,
        updated_at: col_dt(r, 6)?,
    })
}

impl Store {
    pub fn upsert_readout_endpoint(
        &self,
        nct_id: &str,
        program_id: Option<&str>,
        endpoint: &ReadoutEndpoint,
    ) -> Result<StoredReadoutEndpoint, StorageError> {
        let (nct, now) = (normalize_nct(nct_id), Utc::now());
        let (now_str, payload_json) = (now.to_rfc3339(), to_json(endpoint)?);
        let created_raw: String = self.conn.query_row(
            "INSERT INTO readout_endpoints (id, nct_id, program_id, endpoint_name, hierarchy, endpoint_type, payload_json, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(id) DO UPDATE SET nct_id = excluded.nct_id, program_id = excluded.program_id,
                endpoint_name = excluded.endpoint_name, hierarchy = excluded.hierarchy, endpoint_type = excluded.endpoint_type,
                payload_json = excluded.payload_json, updated_at = excluded.updated_at
             RETURNING created_at",
            params![endpoint.id.to_string(), nct, program_id, endpoint.endpoint_name, endpoint.hierarchy.as_str(), endpoint.endpoint_type.as_str(), payload_json, now_str, now_str],
            |r| r.get(0),
        )?;
        Ok(StoredReadoutEndpoint {
            nct_id: nct,
            program_id: program_id.map(str::to_string),
            endpoint: endpoint.clone(),
            created_at: super::parse_dt(&created_raw)?,
            updated_at: now,
        })
    }

    pub fn list_readout_endpoints_by_nct(
        &self,
        nct_id: &str,
    ) -> Result<Vec<StoredReadoutEndpoint>, StorageError> {
        self.query_all(
            "SELECT nct_id, program_id, payload_json, created_at, updated_at FROM readout_endpoints WHERE UPPER(nct_id) = ?1 ORDER BY created_at ASC",
            params![normalize_nct(nct_id)],
            |r| Ok(StoredReadoutEndpoint { nct_id: r.get(0)?, program_id: r.get(1)?, endpoint: col_json(r, 2)?, created_at: col_dt(r, 3)?, updated_at: col_dt(r, 4)? }),
        )
    }

    pub fn delete_readout_endpoint(
        &self,
        nct_id: &str,
        endpoint_id: Uuid,
    ) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "DELETE FROM readout_endpoints WHERE UPPER(nct_id) = ?1 AND id = ?2",
            params![normalize_nct(nct_id), endpoint_id.to_string()],
        )? > 0)
    }

    pub fn upsert_trial_baseline_vector(
        &self,
        nct_id: &str,
        program_id: Option<&str>,
        label: &str,
        vector: &TrialBaselineVector,
    ) -> Result<StoredTrialBaselineVector, StorageError> {
        let (nct, now) = (normalize_nct(nct_id), Utc::now());
        let vector_json = to_json(vector)?;
        self.conn.execute(
            "INSERT INTO trial_baseline_vectors (nct_id, program_id, label, vector_json, updated_at) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(nct_id) DO UPDATE SET program_id = excluded.program_id, label = excluded.label, vector_json = excluded.vector_json, updated_at = excluded.updated_at",
            params![nct, program_id, label, vector_json, now.to_rfc3339()],
        )?;
        Ok(StoredTrialBaselineVector {
            nct_id: nct,
            program_id: program_id.map(str::to_string),
            label: label.into(),
            vector: vector.clone(),
            updated_at: now,
        })
    }

    pub fn get_trial_baseline_vector(
        &self,
        nct_id: &str,
    ) -> Result<Option<StoredTrialBaselineVector>, StorageError> {
        self.query_opt(
            "SELECT nct_id, program_id, label, vector_json, updated_at FROM trial_baseline_vectors WHERE UPPER(nct_id) = ?1",
            params![normalize_nct(nct_id)],
            |r| Ok(StoredTrialBaselineVector { nct_id: r.get(0)?, program_id: r.get(1)?, label: r.get(2)?, vector: col_json(r, 3)?, updated_at: col_dt(r, 4)? }),
        )
    }

    pub fn delete_trial_baseline_vector(&self, nct_id: &str) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "DELETE FROM trial_baseline_vectors WHERE UPPER(nct_id) = ?1",
            params![normalize_nct(nct_id)],
        )? > 0)
    }

    pub fn upsert_competitive_matrix_set(
        &self,
        id: Option<Uuid>,
        name: &str,
        target_or_indication: &str,
        therapeutic_area: TherapeuticAreaWeighting,
        entries: &[CompetitiveProgramEntry],
    ) -> Result<CompetitiveMatrixSet, StorageError> {
        let (set_id, now) = (id.unwrap_or_else(Uuid::now_v7), Utc::now());
        let (now_str, entries_json) = (now.to_rfc3339(), to_json(entries)?);
        let created_raw: String = self.conn.query_row(
            "INSERT INTO competitive_matrix_sets (id, name, target_or_indication, therapeutic_area, entries_json, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, target_or_indication = excluded.target_or_indication,
                therapeutic_area = excluded.therapeutic_area, entries_json = excluded.entries_json, updated_at = excluded.updated_at
             RETURNING created_at",
            params![set_id.to_string(), name, target_or_indication, ta_as_str(therapeutic_area), entries_json, now_str, now_str],
            |r| r.get(0),
        )?;
        Ok(CompetitiveMatrixSet {
            id: set_id,
            name: name.into(),
            target_or_indication: target_or_indication.into(),
            therapeutic_area,
            entries: entries.to_vec(),
            created_at: super::parse_dt(&created_raw)?,
            updated_at: now,
        })
    }

    pub fn list_competitive_matrix_sets(&self) -> Result<Vec<CompetitiveMatrixSet>, StorageError> {
        self.query_all("SELECT id, name, target_or_indication, therapeutic_area, entries_json, created_at, updated_at FROM competitive_matrix_sets ORDER BY updated_at DESC", [], parse_matrix_set_row)
    }

    pub fn get_competitive_matrix_set(
        &self,
        id: Uuid,
    ) -> Result<Option<CompetitiveMatrixSet>, StorageError> {
        self.query_opt("SELECT id, name, target_or_indication, therapeutic_area, entries_json, created_at, updated_at FROM competitive_matrix_sets WHERE id = ?1", params![id.to_string()], parse_matrix_set_row)
    }

    pub fn delete_competitive_matrix_set(&self, id: Uuid) -> Result<bool, StorageError> {
        self.delete_by_key("competitive_matrix_sets", "id", &id.to_string())
    }

    pub fn upsert_program_commercial_model(
        &self,
        program_id: &str,
        model: &CommercialModel,
    ) -> Result<DateTime<Utc>, StorageError> {
        self.upsert_json_doc(
            "program_commercial_models",
            "program_id",
            program_id,
            "model_json",
            "updated_at",
            model,
        )
    }

    pub fn get_program_commercial_model(
        &self,
        program_id: &str,
    ) -> Result<Option<(CommercialModel, DateTime<Utc>)>, StorageError> {
        self.get_json_doc(
            "program_commercial_models",
            "program_id",
            program_id,
            "model_json",
            "updated_at",
        )
    }

    pub fn upsert_program_ip_exclusivity(
        &self,
        program_id: &str,
        ip: &IpExclusivityProfile,
    ) -> Result<DateTime<Utc>, StorageError> {
        self.upsert_json_doc(
            "program_ip_exclusivity",
            "program_id",
            program_id,
            "ip_json",
            "updated_at",
            ip,
        )
    }

    pub fn get_program_ip_exclusivity(
        &self,
        program_id: &str,
    ) -> Result<Option<(IpExclusivityProfile, DateTime<Utc>)>, StorageError> {
        self.get_json_doc(
            "program_ip_exclusivity",
            "program_id",
            program_id,
            "ip_json",
            "updated_at",
        )
    }

    fn list_all_program_json_map<T: serde::de::DeserializeOwned>(
        &self,
        sql: &str,
    ) -> Result<HashMap<DrugProgramId, T>, StorageError> {
        let rows = self.query_all(sql, [], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        Ok(rows
            .into_iter()
            .filter_map(|(pid, json)| {
                DrugProgramId::from_str(&pid)
                    .ok()
                    .zip(serde_json::from_str(&json).ok())
            })
            .collect())
    }

    pub fn list_all_program_commercial_models(
        &self,
    ) -> Result<HashMap<DrugProgramId, CommercialModel>, StorageError> {
        self.list_all_program_json_map(
            "SELECT program_id, model_json FROM program_commercial_models",
        )
    }

    pub fn list_all_program_ip_exclusivities(
        &self,
    ) -> Result<HashMap<DrugProgramId, IpExclusivityProfile>, StorageError> {
        self.list_all_program_json_map("SELECT program_id, ip_json FROM program_ip_exclusivity")
    }

    pub fn get_trial_safety_profile_by_nct(
        &self,
        nct_id: &str,
    ) -> Result<Option<TrialSafetyProfile>, StorageError> {
        let raw: Option<String> = self.conn
            .query_row("SELECT profile_json FROM trial_safety_profiles WHERE UPPER(nct_id) = ?1 ORDER BY fetched_at DESC LIMIT 1", params![normalize_nct(nct_id)], |r| r.get(0))
            .optional()?;
        raw.as_deref().map(from_json).transpose()
    }

    pub fn list_trial_readouts_by_nct(
        &self,
        nct_id: &str,
    ) -> Result<Vec<TrialReadout>, StorageError> {
        let raw_ids = self.query_all(
            "SELECT id FROM clinical_trials WHERE UPPER(nct_id) = ?1",
            params![normalize_nct(nct_id)],
            |r| Ok(r.get::<_, String>(0)?),
        )?;
        let mut out = Vec::new();
        for tid in raw_ids
            .into_iter()
            .filter_map(|s| ClinicalTrialId::from_str(&s).ok())
        {
            out.extend(self.list_trial_readouts(tid)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::clinical_evidence::{EndpointHierarchy, EndpointType, ReadoutEndpoint};
    use crate::domain::commercial_ip::{
        AnnualRdSpend, CommercialModel, ExclusivityType, IpExclusivityProfile, RampCurve,
        RoyaltyTier,
    };
    use crate::domain::competitive_matrix::{
        AssessmentMethod, CompetitiveProgramEntry, GeographyMix, StudyDesignType,
        TherapeuticAreaWeighting, TrialBaselineVector,
    };
    use crate::ids::TrialReadoutId;
    use chrono::NaiveDate;
    use rust_decimal::dec;

    #[test]
    fn quant_forensics_migration_v18_and_crud_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version;", [], |r| r.get(0))
            .unwrap();
        assert!(version >= 18);

        let ep = ReadoutEndpoint {
            id: Uuid::now_v7(),
            readout_id: TrialReadoutId::new(),
            endpoint_name: "ORR (BICR)".into(),
            hierarchy: EndpointHierarchy::Primary,
            endpoint_type: EndpointType::Binary,
            drug_n: Some(50),
            drug_events: Some(21),
            ctrl_n: Some(50),
            ctrl_events: Some(11),
            p_value: Some(dec!(0.049)),
            ..Default::default()
        };
        let saved = store
            .upsert_readout_endpoint("nct04917874", Some("prog-1"), &ep)
            .unwrap();
        assert_eq!(saved.nct_id, "NCT04917874");
        let list = store.list_readout_endpoints_by_nct("NCT04917874").unwrap();
        assert_eq!(
            (
                list.len(),
                list[0].endpoint.endpoint_name.as_str(),
                list[0].program_id.as_deref()
            ),
            (1, "ORR (BICR)", Some("prog-1"))
        );
        assert!(store.delete_readout_endpoint("NCT04917874", ep.id).unwrap());
        assert!(
            store
                .list_readout_endpoints_by_nct("NCT04917874")
                .unwrap()
                .is_empty()
        );

        let vec = TrialBaselineVector {
            median_prior_lines: Some(dec!(2.0)),
            ecog_0_pct: Some(dec!(45)),
            biologic_naive_pct: Some(dec!(70)),
            assessment_method: AssessmentMethod::Bicr,
            study_design: StudyDesignType::RandomizedDoubleBlind,
            geography_mix: GeographyMix::Global,
            ..Default::default()
        };
        store
            .upsert_trial_baseline_vector("NCT04917874", Some("prog-1"), "Phase 2b", &vec)
            .unwrap();
        let fetched = store
            .get_trial_baseline_vector("nct04917874")
            .unwrap()
            .unwrap();
        assert_eq!(
            (fetched.label.as_str(), fetched.vector.biologic_naive_pct),
            ("Phase 2b", Some(dec!(70)))
        );
        assert!(store.delete_trial_baseline_vector("NCT04917874").unwrap());
        assert!(
            store
                .get_trial_baseline_vector("NCT04917874")
                .unwrap()
                .is_none()
        );

        let entry = CompetitiveProgramEntry {
            program_name: "Candidate-A".into(),
            sponsor: "BioCo".into(),
            trial_name: "STUDY-1".into(),
            phase: "Phase 2b".into(),
            is_candidate: true,
            endpoint_name: "PASI-90".into(),
            efficacy_value: dec!(55),
            efficacy_unit: "%".into(),
            higher_is_better: true,
            sample_size_n: 120,
            grade3_plus_ae_pct: Some(dec!(8)),
            ae_discontinuation_pct: Some(dec!(3)),
            dosing_schedule: "PO QD".into(),
            dosing_convenience_score: None,
            estimated_launch_year: Some(2029),
            baseline: vec,
        };
        let matrix = store
            .upsert_competitive_matrix_set(
                None,
                "TYK2 Psoriasis",
                "Plaque Psoriasis",
                TherapeuticAreaWeighting::Immunology,
                &[entry],
            )
            .unwrap();
        let all_sets = store.list_competitive_matrix_sets().unwrap();
        assert_eq!(
            (all_sets.len(), all_sets[0].id, all_sets[0].therapeutic_area),
            (1, matrix.id, TherapeuticAreaWeighting::Immunology)
        );
        assert!(store.delete_competitive_matrix_set(matrix.id).unwrap());
        assert!(
            store
                .get_competitive_matrix_set(matrix.id)
                .unwrap()
                .is_none()
        );

        let model = CommercialModel {
            launch_year: 2029,
            peak_sales_usd: dec!(1500000000),
            years_to_peak: 5,
            loe_year: 2039,
            post_loe_erosion_pct: dec!(80),
            operating_margin_pct: dec!(75),
            wacc_pct: dec!(12),
            tax_rate_pct: dec!(21),
            ownership_pct: dec!(100),
            royalty_tiers: vec![RoyaltyTier {
                up_to_sales_usd: None,
                rate_pct: dec!(8),
            }],
            rd_spend_schedule: vec![AnnualRdSpend {
                year: 2027,
                spend_usd: dec!(60000000),
            }],
            pos_pct: dec!(45),
            ramp_curve: RampCurve::SCurve,
        };
        let ip = IpExclusivityProfile {
            earliest_patent_expiry: Some(NaiveDate::from_ymd_opt(2038, 6, 1).unwrap()),
            latest_composition_expiry: Some(NaiveDate::from_ymd_opt(2040, 11, 15).unwrap()),
            fda_exclusivity_end: Some(NaiveDate::from_ymd_opt(2041, 3, 1).unwrap()),
            exclusivity_type: Some(ExclusivityType::Biologic12Yr),
            orange_purple_book_source: Some("Purple Book".into()),
        };
        store
            .upsert_program_commercial_model("prog-1", &model)
            .unwrap();
        store.upsert_program_ip_exclusivity("prog-1", &ip).unwrap();
        assert_eq!(
            store
                .get_program_commercial_model("prog-1")
                .unwrap()
                .unwrap()
                .0
                .peak_sales_usd,
            dec!(1500000000)
        );
        assert_eq!(
            store
                .get_program_ip_exclusivity("prog-1")
                .unwrap()
                .unwrap()
                .0
                .exclusivity_type,
            Some(ExclusivityType::Biologic12Yr)
        );
    }

    #[test]
    fn quant_forensics_upserts_preserve_original_created_at() {
        let store = Store::open_in_memory().unwrap();
        let mut ep = ReadoutEndpoint {
            readout_id: TrialReadoutId::new(),
            endpoint_name: "Initial Endpoint".into(),
            ..Default::default()
        };
        let first = store
            .upsert_readout_endpoint("NCT12345678", None, &ep)
            .unwrap();
        ep.endpoint_name = "Updated Endpoint".into();
        let second = store
            .upsert_readout_endpoint("NCT12345678", None, &ep)
            .unwrap();
        assert_eq!(second.created_at, first.created_at);
        assert!(second.updated_at >= first.updated_at);

        let first_m = store
            .upsert_competitive_matrix_set(
                None,
                "Matrix A",
                "HER2",
                TherapeuticAreaWeighting::Oncology,
                &[],
            )
            .unwrap();
        let second_m = store
            .upsert_competitive_matrix_set(
                Some(first_m.id),
                "Matrix A Updated",
                "HER2",
                TherapeuticAreaWeighting::Oncology,
                &[],
            )
            .unwrap();
        assert_eq!(second_m.created_at, first_m.created_at);
        assert!(second_m.updated_at >= first_m.updated_at);
    }
}
