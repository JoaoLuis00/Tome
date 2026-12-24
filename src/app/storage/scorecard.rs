use std::collections::HashMap;

use rusqlite::{Row, params};

use crate::domain::scorecard::{ScorecardRuleKey, ScorecardRuleOverride};
use crate::ids::AssetId;

use super::{StorageError, Store, col_dt, col_opt_parse, col_parse};

const COLS: &str = "asset_id, rule_key, status_override, rationale, named_competitors, cross_moa_note, acquirer_fit_note, competing_p23_count, updated_at";

impl Store {
    pub fn list_scorecard_overrides(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<ScorecardRuleKey, ScorecardRuleOverride>, StorageError> {
        let rows = self.query_all(
            &format!("SELECT {COLS} FROM investment_scorecard_overrides WHERE asset_id = ?1"),
            params![asset_id.to_string()],
            Self::read_scorecard_override_row,
        )?;
        Ok(rows.into_iter().map(|ov| (ov.rule_key, ov)).collect())
    }

    pub fn list_all_scorecard_overrides_grouped(
        &self,
    ) -> Result<HashMap<AssetId, HashMap<ScorecardRuleKey, ScorecardRuleOverride>>, StorageError>
    {
        let rows = self.query_all(
            &format!("SELECT {COLS} FROM investment_scorecard_overrides"),
            [],
            Self::read_scorecard_override_row,
        )?;
        let mut out: HashMap<AssetId, HashMap<ScorecardRuleKey, ScorecardRuleOverride>> =
            HashMap::new();
        for ov in rows {
            out.entry(ov.asset_id).or_default().insert(ov.rule_key, ov);
        }
        Ok(out)
    }

    pub fn upsert_scorecard_override(
        &self,
        ov: &ScorecardRuleOverride,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO investment_scorecard_overrides (asset_id, rule_key, status_override, rationale, named_competitors, cross_moa_note, acquirer_fit_note, competing_p23_count, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(asset_id, rule_key) DO UPDATE SET status_override = excluded.status_override, rationale = excluded.rationale,
                named_competitors = excluded.named_competitors, cross_moa_note = excluded.cross_moa_note,
                acquirer_fit_note = excluded.acquirer_fit_note, competing_p23_count = excluded.competing_p23_count, updated_at = excluded.updated_at",
            params![
                ov.asset_id.to_string(), ov.rule_key.as_str(), ov.status_override.map(|s| s.as_str().to_string()),
                ov.rationale, ov.named_competitors, ov.cross_moa_note, ov.acquirer_fit_note,
                ov.competing_p23_trial_count.map(i64::from), ov.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_scorecard_override(
        &self,
        asset_id: AssetId,
        rule_key: ScorecardRuleKey,
    ) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "DELETE FROM investment_scorecard_overrides WHERE asset_id = ?1 AND rule_key = ?2",
            params![asset_id.to_string(), rule_key.as_str()],
        )? > 0)
    }

    fn read_scorecard_override_row(r: &Row<'_>) -> Result<ScorecardRuleOverride, StorageError> {
        Ok(ScorecardRuleOverride {
            asset_id: col_parse(r, 0)?,
            rule_key: col_parse(r, 1)?,
            status_override: col_opt_parse(r, 2)?,
            rationale: r.get(3)?,
            named_competitors: r.get(4)?,
            cross_moa_note: r.get(5)?,
            acquirer_fit_note: r.get(6)?,
            competing_p23_trial_count: r
                .get::<_, Option<i64>>(7)?
                .and_then(|v| u32::try_from(v).ok()),
            updated_at: col_dt(r, 8)?,
        })
    }
}
