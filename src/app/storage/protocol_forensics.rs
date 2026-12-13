//! Phase 8B SQLite persistence (v16):
//! - `protocol_comparisons` (Phase-to-Phase protocol cross-examinations)
//! - `trial_safety_profiles` (structured CT.gov safety & disposition snapshots)
//! - `curated_control_benchmarks` (user-pinned SoC / peer control benchmarks)

use std::str::FromStr;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};

use crate::domain::protocol_forensics::ProtocolCrossExamResult;
use crate::domain::safety_forensics::{CuratedControlBenchmark, TrialSafetyProfile};
use crate::ids::{ClinicalTrialId, ControlBenchmarkId, DrugProgramId, ProtocolComparisonId};

use super::{StorageError, Store, invalid, parse_optional_decimal, parse_required_decimal};

fn parse_dt(raw: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(invalid)
}

impl Store {
    // -----------------------------------------------------------------------
    // Protocol Comparisons
    // -----------------------------------------------------------------------

    pub fn insert_protocol_comparison(
        &self,
        result: &ProtocolCrossExamResult,
    ) -> Result<ProtocolComparisonId, StorageError> {
        let id = result.id.unwrap_or_default();
        let mut to_store = result.clone();
        to_store.id = Some(id);
        let result_json = serde_json::to_string(&to_store).map_err(invalid)?;

        self.conn.execute(
            "INSERT INTO protocol_comparisons (
                id, early_trial_id, pivotal_trial_id,
                translation_risk_score, risk_tier, result_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id.to_string(),
                result.early_trial_id.to_string(),
                result.pivotal_trial_id.to_string(),
                result.translation_risk_score.to_string(),
                result.risk_tier.as_str(),
                result_json,
                result.created_at.to_rfc3339(),
            ],
        )?;
        Ok(id)
    }

    pub fn list_protocol_comparisons_for_trial(
        &self,
        trial_id: ClinicalTrialId,
    ) -> Result<Vec<ProtocolCrossExamResult>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, result_json
               FROM protocol_comparisons
              WHERE early_trial_id = ?1 OR pivotal_trial_id = ?1
              ORDER BY created_at DESC
              LIMIT 50",
        )?;
        let rows = stmt.query_map(params![trial_id.to_string()], |row| {
            let id_str: String = row.get(0)?;
            let json_str: String = row.get(1)?;
            Ok((id_str, json_str))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (id_str, json_str) = r?;
            let id = ProtocolComparisonId::from_str(&id_str).map_err(invalid)?;
            let mut parsed: ProtocolCrossExamResult =
                serde_json::from_str(&json_str).map_err(invalid)?;
            parsed.id = Some(id);
            out.push(parsed);
        }
        Ok(out)
    }

    pub fn delete_protocol_comparison(
        &self,
        id: ProtocolComparisonId,
    ) -> Result<bool, StorageError> {
        let affected = self.conn.execute(
            "DELETE FROM protocol_comparisons WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(affected > 0)
    }

    // -----------------------------------------------------------------------
    // Trial Safety Profiles
    // -----------------------------------------------------------------------

    pub fn upsert_trial_safety_profile(
        &self,
        profile: &TrialSafetyProfile,
    ) -> Result<(), StorageError> {
        let profile_json = serde_json::to_string(profile).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO trial_safety_profiles (trial_id, nct_id, profile_json, fetched_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(trial_id) DO UPDATE SET
                nct_id = excluded.nct_id,
                profile_json = excluded.profile_json,
                fetched_at = excluded.fetched_at",
            params![
                profile.trial_id.to_string(),
                profile.nct_id,
                profile_json,
                profile.fetched_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn get_trial_safety_profile(
        &self,
        trial_id: ClinicalTrialId,
    ) -> Result<Option<TrialSafetyProfile>, StorageError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT profile_json FROM trial_safety_profiles WHERE trial_id = ?1",
                params![trial_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|s| serde_json::from_str(&s).map_err(invalid))
            .transpose()
    }

    // -----------------------------------------------------------------------
    // Curated Control Benchmarks
    // -----------------------------------------------------------------------

    pub fn list_curated_control_benchmarks(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Vec<CuratedControlBenchmark>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, program_id, label, source_citation, endpoint_name,
                    timepoint_weeks, line_of_therapy, control_rate_or_mean,
                    control_sd, control_n, is_binary_rate, higher_is_better, created_at
               FROM curated_control_benchmarks
              WHERE program_id = ?1
              ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(
            params![program_id.to_string()],
            Self::read_control_benchmark_row,
        )?;
        rows.map(|r| r?).collect()
    }

    pub fn get_curated_control_benchmark(
        &self,
        id: ControlBenchmarkId,
    ) -> Result<Option<CuratedControlBenchmark>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, program_id, label, source_citation, endpoint_name,
                        timepoint_weeks, line_of_therapy, control_rate_or_mean,
                        control_sd, control_n, is_binary_rate, higher_is_better, created_at
                   FROM curated_control_benchmarks
                  WHERE id = ?1",
                params![id.to_string()],
                Self::read_control_benchmark_row,
            )
            .optional()?
            .transpose()
    }

    pub fn insert_curated_control_benchmark(
        &self,
        benchmark: &CuratedControlBenchmark,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO curated_control_benchmarks (
                id, program_id, label, source_citation, endpoint_name,
                timepoint_weeks, line_of_therapy, control_rate_or_mean,
                control_sd, control_n, is_binary_rate, higher_is_better, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                benchmark.id.to_string(),
                benchmark.program_id.to_string(),
                benchmark.label,
                benchmark.source_citation,
                benchmark.endpoint_name,
                benchmark.timepoint_weeks.map(|d| d.to_string()),
                benchmark.line_of_therapy,
                benchmark.control_rate_or_mean.to_string(),
                benchmark.control_sd.map(|d| d.to_string()),
                benchmark.control_n,
                i64::from(benchmark.is_binary_rate),
                i64::from(benchmark.higher_is_better),
                benchmark.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_curated_control_benchmark(
        &self,
        program_id: DrugProgramId,
        benchmark_id: ControlBenchmarkId,
    ) -> Result<bool, StorageError> {
        let affected = self.conn.execute(
            "DELETE FROM curated_control_benchmarks WHERE id = ?1 AND program_id = ?2",
            params![benchmark_id.to_string(), program_id.to_string()],
        )?;
        Ok(affected > 0)
    }

    fn read_control_benchmark_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<CuratedControlBenchmark, StorageError>> {
        let id_str: String = row.get(0)?;
        let prog_str: String = row.get(1)?;
        let label: String = row.get(2)?;
        let source_citation: String = row.get(3)?;
        let endpoint_name: String = row.get(4)?;
        let timepoint_weeks_raw: Option<String> = row.get(5)?;
        let line_of_therapy: String = row.get(6)?;
        let control_rate_raw: Option<String> = row.get(7)?;
        let control_sd_raw: Option<String> = row.get(8)?;
        let control_n: i64 = row.get(9)?;
        let is_binary_rate: i64 = row.get(10)?;
        let higher_is_better: i64 = row.get(11)?;
        let created_raw: String = row.get(12)?;

        Ok((|| {
            Ok(CuratedControlBenchmark {
                id: ControlBenchmarkId::from_str(&id_str).map_err(invalid)?,
                program_id: DrugProgramId::from_str(&prog_str).map_err(invalid)?,
                label,
                source_citation,
                endpoint_name,
                timepoint_weeks: parse_optional_decimal(timepoint_weeks_raw)?,
                line_of_therapy,
                control_rate_or_mean: parse_required_decimal(
                    control_rate_raw,
                    "control_rate_or_mean",
                )?,
                control_sd: parse_optional_decimal(control_sd_raw)?,
                control_n,
                is_binary_rate: is_binary_rate != 0,
                higher_is_better: higher_is_better != 0,
                created_at: parse_dt(&created_raw)?,
            })
        })())
    }
}
