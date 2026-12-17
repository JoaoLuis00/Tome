//! SQLite persistence for 7-Rule Biotech Investment Scorecard overrides & diligence notes.

use std::collections::HashMap;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use rusqlite::{Row, params};

use crate::domain::scorecard::{RuleStatus, ScorecardRuleKey, ScorecardRuleOverride};
use crate::ids::AssetId;

use super::{StorageError, Store, invalid};

impl Store {
    pub fn list_scorecard_overrides(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<ScorecardRuleKey, ScorecardRuleOverride>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, rule_key, status_override, rationale, named_competitors,
                    cross_moa_note, acquirer_fit_note, competing_p23_count, updated_at
             FROM investment_scorecard_overrides
             WHERE asset_id = ?1",
        )?;
        let rows = stmt.query_map(
            params![asset_id.to_string()],
            Self::read_scorecard_override_row,
        )?;
        let mut map = HashMap::new();
        for row in rows {
            let ov = row??;
            map.insert(ov.rule_key, ov);
        }
        Ok(map)
    }

    pub fn list_all_scorecard_overrides_grouped(
        &self,
    ) -> Result<HashMap<AssetId, HashMap<ScorecardRuleKey, ScorecardRuleOverride>>, StorageError>
    {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, rule_key, status_override, rationale, named_competitors,
                    cross_moa_note, acquirer_fit_note, competing_p23_count, updated_at
             FROM investment_scorecard_overrides",
        )?;
        let rows = stmt.query_map([], Self::read_scorecard_override_row)?;
        let mut out: HashMap<AssetId, HashMap<ScorecardRuleKey, ScorecardRuleOverride>> =
            HashMap::new();
        for row in rows {
            let ov = row??;
            out.entry(ov.asset_id).or_default().insert(ov.rule_key, ov);
        }
        Ok(out)
    }

    pub fn upsert_scorecard_override(
        &self,
        ov: &ScorecardRuleOverride,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO investment_scorecard_overrides (
                asset_id, rule_key, status_override, rationale, named_competitors,
                cross_moa_note, acquirer_fit_note, competing_p23_count, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(asset_id, rule_key) DO UPDATE SET
                status_override = excluded.status_override,
                rationale = excluded.rationale,
                named_competitors = excluded.named_competitors,
                cross_moa_note = excluded.cross_moa_note,
                acquirer_fit_note = excluded.acquirer_fit_note,
                competing_p23_count = excluded.competing_p23_count,
                updated_at = excluded.updated_at",
            params![
                ov.asset_id.to_string(),
                ov.rule_key.as_str(),
                ov.status_override.map(|s| s.as_str().to_string()),
                ov.rationale,
                ov.named_competitors,
                ov.cross_moa_note,
                ov.acquirer_fit_note,
                ov.competing_p23_trial_count.map(i64::from),
                ov.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_scorecard_override(
        &self,
        asset_id: AssetId,
        rule_key: ScorecardRuleKey,
    ) -> Result<bool, StorageError> {
        let rows = self.conn.execute(
            "DELETE FROM investment_scorecard_overrides WHERE asset_id = ?1 AND rule_key = ?2",
            params![asset_id.to_string(), rule_key.as_str()],
        )?;
        Ok(rows > 0)
    }

    fn read_scorecard_override_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<ScorecardRuleOverride, StorageError>> {
        let asset_raw: String = row.get(0)?;
        let rule_raw: String = row.get(1)?;
        let status_raw: Option<String> = row.get(2)?;
        let rationale: String = row.get(3)?;
        let named_competitors: Option<String> = row.get(4)?;
        let cross_moa_note: Option<String> = row.get(5)?;
        let acquirer_fit_note: Option<String> = row.get(6)?;
        let p23_raw: Option<i64> = row.get(7)?;
        let updated_raw: String = row.get(8)?;

        Ok((|| {
            let asset_id = AssetId::from_str(&asset_raw).map_err(invalid)?;
            let rule_key = ScorecardRuleKey::from_str(&rule_raw).map_err(invalid)?;
            let status_override = status_raw
                .as_deref()
                .map(RuleStatus::from_str)
                .transpose()
                .map_err(invalid)?;
            let competing_p23_trial_count = p23_raw.and_then(|v| u32::try_from(v).ok());
            let updated_at = DateTime::parse_from_rfc3339(&updated_raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(invalid)?;
            Ok(ScorecardRuleOverride {
                asset_id,
                rule_key,
                status_override,
                rationale,
                named_competitors,
                cross_moa_note,
                acquirer_fit_note,
                competing_p23_trial_count,
                updated_at,
            })
        })())
    }
}
