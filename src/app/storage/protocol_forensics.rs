use rusqlite::{OptionalExtension, Row, params};

use crate::domain::protocol_forensics::ProtocolCrossExamResult;
use crate::domain::safety_forensics::{CuratedControlBenchmark, TrialSafetyProfile};
use crate::ids::{ClinicalTrialId, ControlBenchmarkId, DrugProgramId, ProtocolComparisonId};

use super::{
    StorageError, Store, col_bool, col_dec, col_dt, col_json, col_opt_dec, col_parse,
    from_opt_json, to_json,
};

const BENCHMARK_COLS: &str = "id, program_id, label, source_citation, endpoint_name, timepoint_weeks, line_of_therapy, \
    control_rate_or_mean, control_sd, control_n, is_binary_rate, higher_is_better, created_at";

impl Store {
    pub fn insert_protocol_comparison(
        &self,
        result: &ProtocolCrossExamResult,
    ) -> Result<ProtocolComparisonId, StorageError> {
        let id = result.id.unwrap_or_default();
        let mut to_store = result.clone();
        to_store.id = Some(id);
        self.conn.execute(
            "INSERT INTO protocol_comparisons (id, early_trial_id, pivotal_trial_id, translation_risk_score, risk_tier, result_json, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                id.to_string(), result.early_trial_id.to_string(), result.pivotal_trial_id.to_string(),
                result.translation_risk_score.to_string(), result.risk_tier.as_str(), to_json(&to_store)?, result.created_at.to_rfc3339(),
            ],
        )?;
        Ok(id)
    }

    pub fn list_protocol_comparisons_for_trial(
        &self,
        trial_id: ClinicalTrialId,
    ) -> Result<Vec<ProtocolCrossExamResult>, StorageError> {
        self.query_all(
            "SELECT id, result_json FROM protocol_comparisons WHERE early_trial_id = ?1 OR pivotal_trial_id = ?1 ORDER BY created_at DESC LIMIT 50",
            params![trial_id.to_string()],
            |r| {
                let id = col_parse(r, 0)?;
                let mut parsed: ProtocolCrossExamResult = col_json(r, 1)?;
                parsed.id = Some(id);
                Ok(parsed)
            },
        )
    }

    pub fn delete_protocol_comparison(
        &self,
        id: ProtocolComparisonId,
    ) -> Result<bool, StorageError> {
        self.delete_by_key("protocol_comparisons", "id", &id.to_string())
    }

    pub fn upsert_trial_safety_profile(
        &self,
        profile: &TrialSafetyProfile,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO trial_safety_profiles (trial_id, nct_id, profile_json, fetched_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(trial_id) DO UPDATE SET nct_id = excluded.nct_id, profile_json = excluded.profile_json, fetched_at = excluded.fetched_at",
            params![profile.trial_id.to_string(), profile.nct_id, to_json(profile)?, profile.fetched_at.to_rfc3339()],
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
                |r| r.get(0),
            )
            .optional()?;
        from_opt_json(raw)
    }

    pub fn list_curated_control_benchmarks(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Vec<CuratedControlBenchmark>, StorageError> {
        self.query_all(&format!("SELECT {BENCHMARK_COLS} FROM curated_control_benchmarks WHERE program_id = ?1 ORDER BY created_at DESC"), params![program_id.to_string()], Self::read_control_benchmark_row)
    }

    pub fn get_curated_control_benchmark(
        &self,
        id: ControlBenchmarkId,
    ) -> Result<Option<CuratedControlBenchmark>, StorageError> {
        self.query_opt(
            &format!("SELECT {BENCHMARK_COLS} FROM curated_control_benchmarks WHERE id = ?1"),
            params![id.to_string()],
            Self::read_control_benchmark_row,
        )
    }

    pub fn insert_curated_control_benchmark(
        &self,
        b: &CuratedControlBenchmark,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO curated_control_benchmarks (id, program_id, label, source_citation, endpoint_name, timepoint_weeks, line_of_therapy,
                control_rate_or_mean, control_sd, control_n, is_binary_rate, higher_is_better, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                b.id.to_string(), b.program_id.to_string(), b.label, b.source_citation, b.endpoint_name,
                b.timepoint_weeks.map(|d| d.to_string()), b.line_of_therapy, b.control_rate_or_mean.to_string(),
                b.control_sd.map(|d| d.to_string()), b.control_n, i64::from(b.is_binary_rate), i64::from(b.higher_is_better), b.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_curated_control_benchmark(
        &self,
        program_id: DrugProgramId,
        benchmark_id: ControlBenchmarkId,
    ) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "DELETE FROM curated_control_benchmarks WHERE id = ?1 AND program_id = ?2",
            params![benchmark_id.to_string(), program_id.to_string()],
        )? > 0)
    }

    fn read_control_benchmark_row(r: &Row<'_>) -> Result<CuratedControlBenchmark, StorageError> {
        Ok(CuratedControlBenchmark {
            id: col_parse(r, 0)?,
            program_id: col_parse(r, 1)?,
            label: r.get(2)?,
            source_citation: r.get(3)?,
            endpoint_name: r.get(4)?,
            timepoint_weeks: col_opt_dec(r, 5)?,
            line_of_therapy: r.get(6)?,
            control_rate_or_mean: col_dec(r, 7, "control_rate_or_mean")?,
            control_sd: col_opt_dec(r, 8)?,
            control_n: r.get(9)?,
            is_binary_rate: col_bool(r, 10)?,
            higher_is_better: col_bool(r, 11)?,
            created_at: col_dt(r, 12)?,
        })
    }
}
