use rusqlite::params;

use crate::domain::catalyst_rubric::{CatalystKillSwitchRubric, RubricRevision};
use crate::ids::{AssetId, CatalystId, CatalystRubricId};

use super::{StorageError, Store, col_bool, col_dt, col_opt_dec, col_opt_parse, col_parse};

const RUBRIC_COLS: &str = "id, catalyst_id, asset_id, program_id, trial_id, min_delta_pp, max_hr, max_p_value, require_itt, \
    max_sae_rate_pct, max_ae_discontinuation_pct, max_dropout_imbalance_pp, action_on_hit, action_on_mixed, action_on_kill, \
    locked_manual_pos_pct, locked_evidence_pos_pct, notes, locked_at, created_at, updated_at";

impl Store {
    pub fn get_catalyst_rubric_by_catalyst(
        &self,
        catalyst_id: CatalystId,
    ) -> Result<Option<CatalystKillSwitchRubric>, StorageError> {
        self.query_opt(
            &format!("SELECT {RUBRIC_COLS} FROM catalyst_rubrics WHERE catalyst_id = ?1"),
            params![catalyst_id.to_string()],
            Self::read_catalyst_rubric_row,
        )
    }

    pub fn list_catalyst_rubrics_for_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<CatalystKillSwitchRubric>, StorageError> {
        self.query_all(&format!("SELECT {RUBRIC_COLS} FROM catalyst_rubrics WHERE asset_id = ?1 ORDER BY locked_at DESC"), params![asset_id.to_string()], Self::read_catalyst_rubric_row)
    }

    pub fn list_all_catalyst_rubrics(&self) -> Result<Vec<CatalystKillSwitchRubric>, StorageError> {
        self.query_all(
            &format!("SELECT {RUBRIC_COLS} FROM catalyst_rubrics ORDER BY locked_at DESC"),
            [],
            Self::read_catalyst_rubric_row,
        )
    }

    pub fn insert_catalyst_rubric(&self, r: &CatalystKillSwitchRubric) -> Result<(), StorageError> {
        let opt_s = |d: Option<rust_decimal::Decimal>| d.map(|v| v.to_string());
        self.conn.execute(
            "INSERT INTO catalyst_rubrics (id, catalyst_id, asset_id, program_id, trial_id, min_delta_pp, max_hr, max_p_value, require_itt,
                max_sae_rate_pct, max_ae_discontinuation_pct, max_dropout_imbalance_pp, action_on_hit, action_on_mixed, action_on_kill,
                locked_manual_pos_pct, locked_evidence_pos_pct, notes, locked_at, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
            params![
                r.id.to_string(), r.catalyst_id.to_string(), r.asset_id.to_string(),
                r.program_id.map(|v| v.to_string()), r.trial_id.map(|v| v.to_string()),
                opt_s(r.min_delta_pp), opt_s(r.max_hr), opt_s(r.max_p_value), i64::from(r.require_itt),
                opt_s(r.max_sae_rate_pct), opt_s(r.max_ae_discontinuation_pct), opt_s(r.max_dropout_imbalance_pp),
                r.action_on_hit, r.action_on_mixed, r.action_on_kill,
                opt_s(r.locked_manual_pos_pct), opt_s(r.locked_evidence_pos_pct), r.notes,
                r.locked_at.to_rfc3339(), r.created_at.to_rfc3339(), r.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_catalyst_rubric(
        &self,
        r: &CatalystKillSwitchRubric,
    ) -> Result<bool, StorageError> {
        let opt_s = |d: Option<rust_decimal::Decimal>| d.map(|v| v.to_string());
        Ok(self.conn.execute(
            "UPDATE catalyst_rubrics SET program_id = ?2, trial_id = ?3, min_delta_pp = ?4, max_hr = ?5, max_p_value = ?6, require_itt = ?7,
                max_sae_rate_pct = ?8, max_ae_discontinuation_pct = ?9, max_dropout_imbalance_pp = ?10,
                action_on_hit = ?11, action_on_mixed = ?12, action_on_kill = ?13, notes = ?14, updated_at = ?15 WHERE id = ?1",
            params![
                r.id.to_string(), r.program_id.map(|v| v.to_string()), r.trial_id.map(|v| v.to_string()),
                opt_s(r.min_delta_pp), opt_s(r.max_hr), opt_s(r.max_p_value), i64::from(r.require_itt),
                opt_s(r.max_sae_rate_pct), opt_s(r.max_ae_discontinuation_pct), opt_s(r.max_dropout_imbalance_pp),
                r.action_on_hit, r.action_on_mixed, r.action_on_kill, r.notes, r.updated_at.to_rfc3339(),
            ],
        )? > 0)
    }

    pub fn insert_rubric_revision(&self, rev: &RubricRevision) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO catalyst_rubric_revisions (id, rubric_id, catalyst_id, changed_at, summary, softened_threshold, days_before_catalyst, post_readout, diff_json)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                rev.id.to_string(), rev.rubric_id.to_string(), rev.catalyst_id.to_string(), rev.changed_at.to_rfc3339(),
                rev.summary, i64::from(rev.softened_threshold), rev.days_before_catalyst, i64::from(rev.post_readout), rev.diff_json,
            ],
        )?;
        Ok(())
    }

    pub fn list_rubric_revisions(
        &self,
        rubric_id: CatalystRubricId,
    ) -> Result<Vec<RubricRevision>, StorageError> {
        self.query_all(
            "SELECT id, rubric_id, catalyst_id, changed_at, summary, softened_threshold, days_before_catalyst, post_readout, diff_json
             FROM catalyst_rubric_revisions WHERE rubric_id = ?1 ORDER BY changed_at DESC, id DESC",
            params![rubric_id.to_string()],
            |r| Ok(RubricRevision {
                id: col_parse(r, 0)?, rubric_id: col_parse(r, 1)?, catalyst_id: col_parse(r, 2)?,
                changed_at: col_dt(r, 3)?, summary: r.get(4)?, softened_threshold: col_bool(r, 5)?,
                days_before_catalyst: r.get(6)?, post_readout: col_bool(r, 7)?, diff_json: r.get(8)?,
            }),
        )
    }

    fn read_catalyst_rubric_row(
        r: &rusqlite::Row<'_>,
    ) -> Result<CatalystKillSwitchRubric, StorageError> {
        Ok(CatalystKillSwitchRubric {
            id: col_parse(r, 0)?,
            catalyst_id: col_parse(r, 1)?,
            asset_id: col_parse(r, 2)?,
            program_id: col_opt_parse(r, 3)?,
            trial_id: col_opt_parse(r, 4)?,
            min_delta_pp: col_opt_dec(r, 5)?,
            max_hr: col_opt_dec(r, 6)?,
            max_p_value: col_opt_dec(r, 7)?,
            require_itt: col_bool(r, 8)?,
            max_sae_rate_pct: col_opt_dec(r, 9)?,
            max_ae_discontinuation_pct: col_opt_dec(r, 10)?,
            max_dropout_imbalance_pp: col_opt_dec(r, 11)?,
            action_on_hit: r.get(12)?,
            action_on_mixed: r.get(13)?,
            action_on_kill: r.get(14)?,
            locked_manual_pos_pct: col_opt_dec(r, 15)?,
            locked_evidence_pos_pct: col_opt_dec(r, 16)?,
            notes: r.get(17)?,
            locked_at: col_dt(r, 18)?,
            created_at: col_dt(r, 19)?,
            updated_at: col_dt(r, 20)?,
        })
    }
}
