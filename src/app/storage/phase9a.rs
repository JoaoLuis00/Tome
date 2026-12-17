//! Phase 9A SQLite persistence (v18):
//! - `readout_endpoints`: 1-to-N structured trial readout endpoints for adversarial stat forensics
//! - `trial_baseline_vectors`: Table-1 baseline confounder vectors keyed by `nct_id`
//! - `competitive_matrix_sets`: saved head-to-head competitive matrices
//! - `program_commercial_models`: deterministic rNPV commercial model inputs per program
//! - `program_ip_exclusivity`: patent & FDA statutory exclusivity dates per program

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
use crate::ids::ClinicalTrialId;

use super::{StorageError, Store, invalid};

/// Persisted `ReadoutEndpoint` row enriched with `nct_id`, optional `program_id`, and timestamps.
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

/// Persisted `TrialBaselineVector` keyed by `nct_id`.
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

/// Persisted competitive matrix comparison set.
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

fn parse_dt(raw: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(invalid)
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

impl Store {
    // -----------------------------------------------------------------------
    // Readout Endpoints (Stat Forensics)
    // -----------------------------------------------------------------------

    pub fn upsert_readout_endpoint(
        &self,
        nct_id: &str,
        program_id: Option<&str>,
        endpoint: &ReadoutEndpoint,
    ) -> Result<StoredReadoutEndpoint, StorageError> {
        let nct = normalize_nct(nct_id);
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let payload_json = serde_json::to_string(endpoint).map_err(invalid)?;

        let created_raw: String = self.conn.query_row(
            "INSERT INTO readout_endpoints (
                id, nct_id, program_id, endpoint_name, hierarchy, endpoint_type,
                payload_json, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                nct_id = excluded.nct_id,
                program_id = excluded.program_id,
                endpoint_name = excluded.endpoint_name,
                hierarchy = excluded.hierarchy,
                endpoint_type = excluded.endpoint_type,
                payload_json = excluded.payload_json,
                updated_at = excluded.updated_at
             RETURNING created_at",
            params![
                endpoint.id.to_string(),
                nct,
                program_id,
                endpoint.endpoint_name,
                endpoint.hierarchy.as_str(),
                endpoint.endpoint_type.as_str(),
                payload_json,
                now_str,
                now_str,
            ],
            |row| row.get(0),
        )?;
        let created_at = parse_dt(&created_raw)?;

        Ok(StoredReadoutEndpoint {
            nct_id: nct,
            program_id: program_id.map(str::to_string),
            endpoint: endpoint.clone(),
            created_at,
            updated_at: now,
        })
    }

    pub fn list_readout_endpoints_by_nct(
        &self,
        nct_id: &str,
    ) -> Result<Vec<StoredReadoutEndpoint>, StorageError> {
        let nct = normalize_nct(nct_id);
        let mut stmt = self.conn.prepare(
            "SELECT nct_id, program_id, payload_json, created_at, updated_at
               FROM readout_endpoints
              WHERE UPPER(nct_id) = ?1
              ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map(params![nct], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;

        let mut out = Vec::new();
        for r in rows {
            let (nct_val, program_id, payload_json, created_raw, updated_raw) = r?;
            let endpoint: ReadoutEndpoint = serde_json::from_str(&payload_json).map_err(invalid)?;
            out.push(StoredReadoutEndpoint {
                nct_id: nct_val,
                program_id,
                endpoint,
                created_at: parse_dt(&created_raw)?,
                updated_at: parse_dt(&updated_raw)?,
            });
        }
        Ok(out)
    }

    pub fn delete_readout_endpoint(
        &self,
        nct_id: &str,
        endpoint_id: Uuid,
    ) -> Result<bool, StorageError> {
        let nct = normalize_nct(nct_id);
        let affected = self.conn.execute(
            "DELETE FROM readout_endpoints WHERE UPPER(nct_id) = ?1 AND id = ?2",
            params![nct, endpoint_id.to_string()],
        )?;
        Ok(affected > 0)
    }

    // -----------------------------------------------------------------------
    // Trial Baseline Vectors (Cross-Trial De-Biasing)
    // -----------------------------------------------------------------------

    pub fn upsert_trial_baseline_vector(
        &self,
        nct_id: &str,
        program_id: Option<&str>,
        label: &str,
        vector: &TrialBaselineVector,
    ) -> Result<StoredTrialBaselineVector, StorageError> {
        let nct = normalize_nct(nct_id);
        let now = Utc::now();
        let vector_json = serde_json::to_string(vector).map_err(invalid)?;

        self.conn.execute(
            "INSERT INTO trial_baseline_vectors (
                nct_id, program_id, label, vector_json, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(nct_id) DO UPDATE SET
                program_id = excluded.program_id,
                label = excluded.label,
                vector_json = excluded.vector_json,
                updated_at = excluded.updated_at",
            params![nct, program_id, label, vector_json, now.to_rfc3339()],
        )?;

        Ok(StoredTrialBaselineVector {
            nct_id: nct,
            program_id: program_id.map(str::to_string),
            label: label.to_string(),
            vector: vector.clone(),
            updated_at: now,
        })
    }

    pub fn get_trial_baseline_vector(
        &self,
        nct_id: &str,
    ) -> Result<Option<StoredTrialBaselineVector>, StorageError> {
        let nct = normalize_nct(nct_id);
        let raw = self
            .conn
            .query_row(
                "SELECT nct_id, program_id, label, vector_json, updated_at
                   FROM trial_baseline_vectors
                  WHERE UPPER(nct_id) = ?1",
                params![nct],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()?;

        match raw {
            Some((nct_val, program_id, label, vector_json, updated_raw)) => {
                let vector: TrialBaselineVector =
                    serde_json::from_str(&vector_json).map_err(invalid)?;
                Ok(Some(StoredTrialBaselineVector {
                    nct_id: nct_val,
                    program_id,
                    label,
                    vector,
                    updated_at: parse_dt(&updated_raw)?,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn delete_trial_baseline_vector(&self, nct_id: &str) -> Result<bool, StorageError> {
        let nct = normalize_nct(nct_id);
        let affected = self.conn.execute(
            "DELETE FROM trial_baseline_vectors WHERE UPPER(nct_id) = ?1",
            params![nct],
        )?;
        Ok(affected > 0)
    }

    // -----------------------------------------------------------------------
    // Competitive Matrix Sets
    // -----------------------------------------------------------------------

    pub fn upsert_competitive_matrix_set(
        &self,
        id: Option<Uuid>,
        name: &str,
        target_or_indication: &str,
        therapeutic_area: TherapeuticAreaWeighting,
        entries: &[CompetitiveProgramEntry],
    ) -> Result<CompetitiveMatrixSet, StorageError> {
        let set_id = id.unwrap_or_else(Uuid::now_v7);
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let entries_json = serde_json::to_string(entries).map_err(invalid)?;

        let created_raw: String = self.conn.query_row(
            "INSERT INTO competitive_matrix_sets (
                id, name, target_or_indication, therapeutic_area, entries_json,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                target_or_indication = excluded.target_or_indication,
                therapeutic_area = excluded.therapeutic_area,
                entries_json = excluded.entries_json,
                updated_at = excluded.updated_at
             RETURNING created_at",
            params![
                set_id.to_string(),
                name,
                target_or_indication,
                ta_as_str(therapeutic_area),
                entries_json,
                now_str,
                now_str,
            ],
            |row| row.get(0),
        )?;
        let created_at = parse_dt(&created_raw)?;

        Ok(CompetitiveMatrixSet {
            id: set_id,
            name: name.to_string(),
            target_or_indication: target_or_indication.to_string(),
            therapeutic_area,
            entries: entries.to_vec(),
            created_at,
            updated_at: now,
        })
    }

    pub fn list_competitive_matrix_sets(&self) -> Result<Vec<CompetitiveMatrixSet>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, target_or_indication, therapeutic_area, entries_json,
                    created_at, updated_at
               FROM competitive_matrix_sets
              ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?;

        let mut out = Vec::new();
        for r in rows {
            let (
                id_str,
                name,
                target_or_indication,
                ta_raw,
                entries_json,
                created_raw,
                updated_raw,
            ) = r?;
            let id = Uuid::from_str(&id_str).map_err(invalid)?;
            let entries: Vec<CompetitiveProgramEntry> =
                serde_json::from_str(&entries_json).map_err(invalid)?;
            out.push(CompetitiveMatrixSet {
                id,
                name,
                target_or_indication,
                therapeutic_area: parse_ta(&ta_raw),
                entries,
                created_at: parse_dt(&created_raw)?,
                updated_at: parse_dt(&updated_raw)?,
            });
        }
        Ok(out)
    }

    pub fn get_competitive_matrix_set(
        &self,
        id: Uuid,
    ) -> Result<Option<CompetitiveMatrixSet>, StorageError> {
        let raw = self
            .conn
            .query_row(
                "SELECT id, name, target_or_indication, therapeutic_area, entries_json,
                        created_at, updated_at
                   FROM competitive_matrix_sets
                  WHERE id = ?1",
                params![id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()?;

        match raw {
            Some((
                id_str,
                name,
                target_or_indication,
                ta_raw,
                entries_json,
                created_raw,
                updated_raw,
            )) => {
                let id = Uuid::from_str(&id_str).map_err(invalid)?;
                let entries: Vec<CompetitiveProgramEntry> =
                    serde_json::from_str(&entries_json).map_err(invalid)?;
                Ok(Some(CompetitiveMatrixSet {
                    id,
                    name,
                    target_or_indication,
                    therapeutic_area: parse_ta(&ta_raw),
                    entries,
                    created_at: parse_dt(&created_raw)?,
                    updated_at: parse_dt(&updated_raw)?,
                }))
            }
            None => Ok(None),
        }
    }

    pub fn delete_competitive_matrix_set(&self, id: Uuid) -> Result<bool, StorageError> {
        let affected = self.conn.execute(
            "DELETE FROM competitive_matrix_sets WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(affected > 0)
    }

    // -----------------------------------------------------------------------
    // Program Commercial Models & IP Exclusivity
    // -----------------------------------------------------------------------

    pub fn upsert_program_commercial_model(
        &self,
        program_id: &str,
        model: &CommercialModel,
    ) -> Result<DateTime<Utc>, StorageError> {
        let now = Utc::now();
        let model_json = serde_json::to_string(model).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO program_commercial_models (program_id, model_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(program_id) DO UPDATE SET
                model_json = excluded.model_json,
                updated_at = excluded.updated_at",
            params![program_id, model_json, now.to_rfc3339()],
        )?;
        Ok(now)
    }

    pub fn get_program_commercial_model(
        &self,
        program_id: &str,
    ) -> Result<Option<(CommercialModel, DateTime<Utc>)>, StorageError> {
        let raw = self
            .conn
            .query_row(
                "SELECT model_json, updated_at
                   FROM program_commercial_models
                  WHERE program_id = ?1",
                params![program_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        match raw {
            Some((model_json, updated_raw)) => {
                let model: CommercialModel = serde_json::from_str(&model_json).map_err(invalid)?;
                Ok(Some((model, parse_dt(&updated_raw)?)))
            }
            None => Ok(None),
        }
    }

    pub fn upsert_program_ip_exclusivity(
        &self,
        program_id: &str,
        ip: &IpExclusivityProfile,
    ) -> Result<DateTime<Utc>, StorageError> {
        let now = Utc::now();
        let ip_json = serde_json::to_string(ip).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO program_ip_exclusivity (program_id, ip_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(program_id) DO UPDATE SET
                ip_json = excluded.ip_json,
                updated_at = excluded.updated_at",
            params![program_id, ip_json, now.to_rfc3339()],
        )?;
        Ok(now)
    }

    pub fn get_program_ip_exclusivity(
        &self,
        program_id: &str,
    ) -> Result<Option<(IpExclusivityProfile, DateTime<Utc>)>, StorageError> {
        let raw = self
            .conn
            .query_row(
                "SELECT ip_json, updated_at
                   FROM program_ip_exclusivity
                  WHERE program_id = ?1",
                params![program_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        match raw {
            Some((ip_json, updated_raw)) => {
                let ip: IpExclusivityProfile = serde_json::from_str(&ip_json).map_err(invalid)?;
                Ok(Some((ip, parse_dt(&updated_raw)?)))
            }
            None => Ok(None),
        }
    }

    pub fn list_all_program_commercial_models(
        &self,
    ) -> Result<std::collections::HashMap<crate::ids::DrugProgramId, CommercialModel>, StorageError>
    {
        let mut stmt = self
            .conn
            .prepare("SELECT program_id, model_json FROM program_commercial_models")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (pid_raw, model_json) = row?;
            if let Ok(pid) = crate::ids::DrugProgramId::from_str(&pid_raw)
                && let Ok(model) = serde_json::from_str::<CommercialModel>(&model_json)
            {
                out.insert(pid, model);
            }
        }
        Ok(out)
    }

    pub fn list_all_program_ip_exclusivities(
        &self,
    ) -> Result<
        std::collections::HashMap<crate::ids::DrugProgramId, IpExclusivityProfile>,
        StorageError,
    > {
        let mut stmt = self
            .conn
            .prepare("SELECT program_id, ip_json FROM program_ip_exclusivity")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (pid_raw, ip_json) = row?;
            if let Ok(pid) = crate::ids::DrugProgramId::from_str(&pid_raw)
                && let Ok(ip) = serde_json::from_str::<IpExclusivityProfile>(&ip_json)
            {
                out.insert(pid, ip);
            }
        }
        Ok(out)
    }

    // -----------------------------------------------------------------------
    // Safety Maturity Lookup Helpers (by NCT ID)
    // -----------------------------------------------------------------------

    pub fn get_trial_safety_profile_by_nct(
        &self,
        nct_id: &str,
    ) -> Result<Option<TrialSafetyProfile>, StorageError> {
        let nct = normalize_nct(nct_id);
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT profile_json
                   FROM trial_safety_profiles
                  WHERE UPPER(nct_id) = ?1
                  ORDER BY fetched_at DESC
                  LIMIT 1",
                params![nct],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|s| serde_json::from_str(&s).map_err(invalid))
            .transpose()
    }

    pub fn list_trial_readouts_by_nct(
        &self,
        nct_id: &str,
    ) -> Result<Vec<TrialReadout>, StorageError> {
        let nct = normalize_nct(nct_id);
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM clinical_trials WHERE UPPER(nct_id) = ?1")?;
        let trial_ids: Vec<ClinicalTrialId> = stmt
            .query_map(params![nct], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter_map(|s| ClinicalTrialId::from_str(&s).ok())
            .collect();

        let mut out = Vec::new();
        for tid in trial_ids {
            out.extend(self.list_trial_readouts(tid)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use rust_decimal::dec;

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

    use super::*;

    #[test]
    fn phase9a_migration_v18_and_crud_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap();
        assert!(version >= 18);

        // 1. ReadoutEndpoint CRUD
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
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].endpoint.endpoint_name, "ORR (BICR)");
        assert_eq!(list[0].program_id.as_deref(), Some("prog-1"));

        assert!(store.delete_readout_endpoint("NCT04917874", ep.id).unwrap());
        assert!(
            store
                .list_readout_endpoints_by_nct("NCT04917874")
                .unwrap()
                .is_empty()
        );

        // 2. TrialBaselineVector CRUD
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
        let fetched_vec = store
            .get_trial_baseline_vector("nct04917874")
            .unwrap()
            .unwrap();
        assert_eq!(fetched_vec.label, "Phase 2b");
        assert_eq!(fetched_vec.vector.biologic_naive_pct, Some(dec!(70)));
        assert!(store.delete_trial_baseline_vector("NCT04917874").unwrap());
        assert!(
            store
                .get_trial_baseline_vector("NCT04917874")
                .unwrap()
                .is_none()
        );

        // 3. CompetitiveMatrixSet CRUD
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
        assert_eq!(all_sets.len(), 1);
        assert_eq!(all_sets[0].id, matrix.id);
        assert_eq!(
            all_sets[0].therapeutic_area,
            TherapeuticAreaWeighting::Immunology
        );
        assert!(store.delete_competitive_matrix_set(matrix.id).unwrap());
        assert!(
            store
                .get_competitive_matrix_set(matrix.id)
                .unwrap()
                .is_none()
        );

        // 4. CommercialModel & IpExclusivityProfile CRUD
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

        let (got_model, _) = store
            .get_program_commercial_model("prog-1")
            .unwrap()
            .unwrap();
        assert_eq!(got_model.peak_sales_usd, dec!(1500000000));
        let (got_ip, _) = store.get_program_ip_exclusivity("prog-1").unwrap().unwrap();
        assert_eq!(got_ip.exclusivity_type, Some(ExclusivityType::Biologic12Yr));
    }

    #[test]
    fn phase9a_upserts_preserve_original_created_at() {
        let store = Store::open_in_memory().unwrap();
        let mut ep = ReadoutEndpoint {
            readout_id: crate::ids::TrialReadoutId::new(),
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
