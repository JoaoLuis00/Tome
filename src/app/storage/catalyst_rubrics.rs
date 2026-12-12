//! Phase 8A SQLite persistence: Pre-Catalyst Kill-Switch TPP Rubrics &
//! append-only Goalpost-Drift Revisions (SQLite v15).

use std::str::FromStr;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};

use crate::domain::catalyst_rubric::{CatalystKillSwitchRubric, RubricRevision};
use crate::ids::{
    AssetId, CatalystId, CatalystRubricId, ClinicalTrialId, DrugProgramId, RubricRevisionId,
};

use super::{StorageError, Store, invalid, parse_optional_decimal};

fn parse_dt(raw: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(invalid)
}

impl Store {
    pub fn get_catalyst_rubric_by_catalyst(
        &self,
        catalyst_id: CatalystId,
    ) -> Result<Option<CatalystKillSwitchRubric>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, catalyst_id, asset_id, program_id, trial_id,
                        min_delta_pp, max_hr, max_p_value, require_itt,
                        max_sae_rate_pct, max_ae_discontinuation_pct, max_dropout_imbalance_pp,
                        action_on_hit, action_on_mixed, action_on_kill,
                        locked_manual_pos_pct, locked_evidence_pos_pct, notes,
                        locked_at, created_at, updated_at
                 FROM catalyst_rubrics
                 WHERE catalyst_id = ?1",
                params![catalyst_id.to_string()],
                Self::read_catalyst_rubric_row,
            )
            .optional()?
            .transpose()
    }

    pub fn list_catalyst_rubrics_for_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<CatalystKillSwitchRubric>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, catalyst_id, asset_id, program_id, trial_id,
                    min_delta_pp, max_hr, max_p_value, require_itt,
                    max_sae_rate_pct, max_ae_discontinuation_pct, max_dropout_imbalance_pp,
                    action_on_hit, action_on_mixed, action_on_kill,
                    locked_manual_pos_pct, locked_evidence_pos_pct, notes,
                    locked_at, created_at, updated_at
             FROM catalyst_rubrics
             WHERE asset_id = ?1
             ORDER BY locked_at DESC",
        )?;
        let rows = stmt.query_map(
            params![asset_id.to_string()],
            Self::read_catalyst_rubric_row,
        )?;
        rows.map(|r| r?).collect()
    }

    pub fn list_all_catalyst_rubrics(&self) -> Result<Vec<CatalystKillSwitchRubric>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, catalyst_id, asset_id, program_id, trial_id,
                    min_delta_pp, max_hr, max_p_value, require_itt,
                    max_sae_rate_pct, max_ae_discontinuation_pct, max_dropout_imbalance_pp,
                    action_on_hit, action_on_mixed, action_on_kill,
                    locked_manual_pos_pct, locked_evidence_pos_pct, notes,
                    locked_at, created_at, updated_at
             FROM catalyst_rubrics
             ORDER BY locked_at DESC",
        )?;
        let rows = stmt.query_map([], Self::read_catalyst_rubric_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn insert_catalyst_rubric(
        &self,
        rubric: &CatalystKillSwitchRubric,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO catalyst_rubrics (
                id, catalyst_id, asset_id, program_id, trial_id,
                min_delta_pp, max_hr, max_p_value, require_itt,
                max_sae_rate_pct, max_ae_discontinuation_pct, max_dropout_imbalance_pp,
                action_on_hit, action_on_mixed, action_on_kill,
                locked_manual_pos_pct, locked_evidence_pos_pct, notes,
                locked_at, created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9,
                ?10, ?11, ?12,
                ?13, ?14, ?15,
                ?16, ?17, ?18,
                ?19, ?20, ?21
             )",
            params![
                rubric.id.to_string(),
                rubric.catalyst_id.to_string(),
                rubric.asset_id.to_string(),
                rubric.program_id.map(|v| v.to_string()),
                rubric.trial_id.map(|v| v.to_string()),
                rubric.min_delta_pp.map(|v| v.to_string()),
                rubric.max_hr.map(|v| v.to_string()),
                rubric.max_p_value.map(|v| v.to_string()),
                i64::from(rubric.require_itt),
                rubric.max_sae_rate_pct.map(|v| v.to_string()),
                rubric.max_ae_discontinuation_pct.map(|v| v.to_string()),
                rubric.max_dropout_imbalance_pp.map(|v| v.to_string()),
                rubric.action_on_hit,
                rubric.action_on_mixed,
                rubric.action_on_kill,
                rubric.locked_manual_pos_pct.map(|v| v.to_string()),
                rubric.locked_evidence_pos_pct.map(|v| v.to_string()),
                rubric.notes,
                rubric.locked_at.to_rfc3339(),
                rubric.created_at.to_rfc3339(),
                rubric.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_catalyst_rubric(
        &self,
        rubric: &CatalystKillSwitchRubric,
    ) -> Result<bool, StorageError> {
        let rows = self.conn.execute(
            "UPDATE catalyst_rubrics
             SET program_id = ?2, trial_id = ?3,
                 min_delta_pp = ?4, max_hr = ?5, max_p_value = ?6, require_itt = ?7,
                 max_sae_rate_pct = ?8, max_ae_discontinuation_pct = ?9, max_dropout_imbalance_pp = ?10,
                 action_on_hit = ?11, action_on_mixed = ?12, action_on_kill = ?13,
                 notes = ?14, updated_at = ?15
             WHERE id = ?1",
            params![
                rubric.id.to_string(),
                rubric.program_id.map(|v| v.to_string()),
                rubric.trial_id.map(|v| v.to_string()),
                rubric.min_delta_pp.map(|v| v.to_string()),
                rubric.max_hr.map(|v| v.to_string()),
                rubric.max_p_value.map(|v| v.to_string()),
                i64::from(rubric.require_itt),
                rubric.max_sae_rate_pct.map(|v| v.to_string()),
                rubric.max_ae_discontinuation_pct.map(|v| v.to_string()),
                rubric.max_dropout_imbalance_pp.map(|v| v.to_string()),
                rubric.action_on_hit,
                rubric.action_on_mixed,
                rubric.action_on_kill,
                rubric.notes,
                rubric.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(rows > 0)
    }

    /// Append an immutable revision row to `catalyst_rubric_revisions`.
    pub fn insert_rubric_revision(&self, rev: &RubricRevision) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO catalyst_rubric_revisions (
                id, rubric_id, catalyst_id, changed_at, summary,
                softened_threshold, days_before_catalyst, post_readout, diff_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                rev.id.to_string(),
                rev.rubric_id.to_string(),
                rev.catalyst_id.to_string(),
                rev.changed_at.to_rfc3339(),
                rev.summary,
                i64::from(rev.softened_threshold),
                rev.days_before_catalyst,
                i64::from(rev.post_readout),
                rev.diff_json,
            ],
        )?;
        Ok(())
    }

    pub fn list_rubric_revisions(
        &self,
        rubric_id: CatalystRubricId,
    ) -> Result<Vec<RubricRevision>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, rubric_id, catalyst_id, changed_at, summary,
                    softened_threshold, days_before_catalyst, post_readout, diff_json
             FROM catalyst_rubric_revisions
             WHERE rubric_id = ?1
             ORDER BY changed_at DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![rubric_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, Option<i64>>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id_s, rid_s, cid_s, dt_s, summary, soft, days, post, diff_json) = row?;
            out.push(RubricRevision {
                id: RubricRevisionId::from_str(&id_s).map_err(invalid)?,
                rubric_id: CatalystRubricId::from_str(&rid_s).map_err(invalid)?,
                catalyst_id: CatalystId::from_str(&cid_s).map_err(invalid)?,
                changed_at: parse_dt(&dt_s)?,
                summary,
                softened_threshold: soft != 0,
                days_before_catalyst: days,
                post_readout: post != 0,
                diff_json,
            });
        }
        Ok(out)
    }

    fn read_catalyst_rubric_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<CatalystKillSwitchRubric, StorageError>> {
        let id_s: String = row.get(0)?;
        let cid_s: String = row.get(1)?;
        let aid_s: String = row.get(2)?;
        let pid_s: Option<String> = row.get(3)?;
        let tid_s: Option<String> = row.get(4)?;
        let min_delta_raw: Option<String> = row.get(5)?;
        let max_hr_raw: Option<String> = row.get(6)?;
        let max_p_raw: Option<String> = row.get(7)?;
        let require_itt: i64 = row.get(8)?;
        let max_sae_raw: Option<String> = row.get(9)?;
        let max_ae_disc_raw: Option<String> = row.get(10)?;
        let max_drop_imb_raw: Option<String> = row.get(11)?;
        let action_on_hit: String = row.get(12)?;
        let action_on_mixed: String = row.get(13)?;
        let action_on_kill: String = row.get(14)?;
        let locked_man_raw: Option<String> = row.get(15)?;
        let locked_ev_raw: Option<String> = row.get(16)?;
        let notes: String = row.get(17)?;
        let locked_at_s: String = row.get(18)?;
        let created_at_s: String = row.get(19)?;
        let updated_at_s: String = row.get(20)?;

        Ok((|| {
            Ok(CatalystKillSwitchRubric {
                id: CatalystRubricId::from_str(&id_s).map_err(invalid)?,
                catalyst_id: CatalystId::from_str(&cid_s).map_err(invalid)?,
                asset_id: AssetId::from_str(&aid_s).map_err(invalid)?,
                program_id: pid_s
                    .map(|s| DrugProgramId::from_str(&s).map_err(invalid))
                    .transpose()?,
                trial_id: tid_s
                    .map(|s| ClinicalTrialId::from_str(&s).map_err(invalid))
                    .transpose()?,
                min_delta_pp: parse_optional_decimal(min_delta_raw)?,
                max_hr: parse_optional_decimal(max_hr_raw)?,
                max_p_value: parse_optional_decimal(max_p_raw)?,
                require_itt: require_itt != 0,
                max_sae_rate_pct: parse_optional_decimal(max_sae_raw)?,
                max_ae_discontinuation_pct: parse_optional_decimal(max_ae_disc_raw)?,
                max_dropout_imbalance_pp: parse_optional_decimal(max_drop_imb_raw)?,
                action_on_hit,
                action_on_mixed,
                action_on_kill,
                locked_manual_pos_pct: parse_optional_decimal(locked_man_raw)?,
                locked_evidence_pos_pct: parse_optional_decimal(locked_ev_raw)?,
                notes,
                locked_at: parse_dt(&locked_at_s)?,
                created_at: parse_dt(&created_at_s)?,
                updated_at: parse_dt(&updated_at_s)?,
            })
        })())
    }
}
