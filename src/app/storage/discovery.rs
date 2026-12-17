//! SQLite persistence for Opportunity Discovery Radar state and live feed caches.

use std::collections::HashSet;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Row, params};

use crate::domain::discovery::{
    Discovery13dgFiling, DiscoveryCandidateState, DiscoveryStateKind, DiscoveryTrialInflection,
    TrialInflectionKind,
};
use crate::ids::TrackedFundId;

use super::{StorageError, Store, invalid, parse_optional_decimal};

impl Store {
    pub fn upsert_discovery_candidate_state(
        &self,
        state: &DiscoveryCandidateState,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO discovery_candidate_states (
                candidate_key, ticker, state, snooze_until, reason, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(candidate_key) DO UPDATE SET
                ticker = excluded.ticker,
                state = excluded.state,
                snooze_until = excluded.snooze_until,
                reason = excluded.reason,
                updated_at = excluded.updated_at",
            params![
                state.candidate_key,
                state.ticker.as_deref(),
                state.state.as_str(),
                state.snooze_until.map(|d| d.to_string()),
                state.reason,
                state.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_discovery_candidate_state(
        &self,
        candidate_key: &str,
    ) -> Result<bool, StorageError> {
        let rows = self.conn.execute(
            "DELETE FROM discovery_candidate_states WHERE candidate_key = ?1",
            params![candidate_key],
        )?;
        Ok(rows > 0)
    }

    pub fn list_discovery_candidate_states(
        &self,
    ) -> Result<Vec<DiscoveryCandidateState>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT candidate_key, ticker, state, snooze_until, reason, updated_at
             FROM discovery_candidate_states
             ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], Self::read_candidate_state_row)?;
        rows.map(|r| r?).collect()
    }

    fn read_candidate_state_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<DiscoveryCandidateState, StorageError>> {
        let candidate_key: String = row.get(0)?;
        let ticker: Option<String> = row.get(1)?;
        let state_raw: String = row.get(2)?;
        let snooze_raw: Option<String> = row.get(3)?;
        let reason: String = row.get(4)?;
        let updated_raw: String = row.get(5)?;

        Ok((|| {
            let state = DiscoveryStateKind::from_str(&state_raw).map_err(invalid)?;
            let snooze_until = snooze_raw
                .as_deref()
                .map(|s| NaiveDate::from_str(s).map_err(invalid))
                .transpose()?;
            let updated_at = DateTime::parse_from_rfc3339(&updated_raw)
                .map_err(invalid)?
                .with_timezone(&Utc);
            Ok(DiscoveryCandidateState {
                candidate_key,
                ticker,
                state,
                snooze_until,
                reason,
                updated_at,
            })
        })())
    }

    pub fn upsert_discovery_13dg_batch(
        &self,
        rows: &[Discovery13dgFiling],
    ) -> Result<usize, StorageError> {
        if rows.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut inserted_or_updated = 0_usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO discovery_13dg_cache (
                    fund_id, accession_number, fund_short_name, form_type, filing_date,
                    subject_company, cusip, ticker, ownership_pct, is_activist, sec_url, fetched_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(fund_id, accession_number) DO UPDATE SET
                    fund_short_name = excluded.fund_short_name,
                    form_type = excluded.form_type,
                    filing_date = excluded.filing_date,
                    subject_company = excluded.subject_company,
                    cusip = COALESCE(excluded.cusip, discovery_13dg_cache.cusip),
                    ticker = COALESCE(excluded.ticker, discovery_13dg_cache.ticker),
                    ownership_pct = COALESCE(excluded.ownership_pct, discovery_13dg_cache.ownership_pct),
                    is_activist = excluded.is_activist,
                    sec_url = excluded.sec_url,
                    fetched_at = excluded.fetched_at",
            )?;
            for row in rows {
                inserted_or_updated += stmt.execute(params![
                    row.fund_id.to_string(),
                    row.accession_number,
                    row.fund_short_name,
                    row.form_type,
                    row.filing_date.to_string(),
                    row.subject_company,
                    row.cusip.as_deref(),
                    row.ticker.as_deref(),
                    row.ownership_pct.map(|p| p.to_string()),
                    i64::from(row.is_activist),
                    row.sec_url,
                    row.fetched_at.to_rfc3339(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(inserted_or_updated)
    }

    pub fn cached_discovery_13dg_accessions(
        &self,
        fund_id: TrackedFundId,
    ) -> Result<HashSet<String>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT accession_number FROM discovery_13dg_cache WHERE fund_id = ?1")?;
        let rows = stmt.query_map(params![fund_id.to_string()], |r| r.get::<_, String>(0))?;
        rows.map(|r| r.map_err(StorageError::from)).collect()
    }

    pub fn list_discovery_13dg_filings(
        &self,
        since: Option<NaiveDate>,
    ) -> Result<Vec<Discovery13dgFiling>, StorageError> {
        let since_str = since.map(|d| d.to_string());
        let mut stmt = self.conn.prepare(
            "SELECT fund_id, accession_number, fund_short_name, form_type, filing_date,
                    subject_company, cusip, ticker, ownership_pct, is_activist, sec_url, fetched_at
             FROM discovery_13dg_cache
             WHERE (?1 IS NULL OR filing_date >= ?1)
             ORDER BY filing_date DESC, accession_number ASC",
        )?;
        let rows = stmt.query_map(params![since_str], Self::read_13dg_row)?;
        rows.map(|r| r?).collect()
    }

    fn read_13dg_row(row: &Row<'_>) -> rusqlite::Result<Result<Discovery13dgFiling, StorageError>> {
        let fund_raw: String = row.get(0)?;
        let accession_number: String = row.get(1)?;
        let fund_short_name: String = row.get(2)?;
        let form_type: String = row.get(3)?;
        let filing_date_raw: String = row.get(4)?;
        let subject_company: String = row.get(5)?;
        let cusip: Option<String> = row.get(6)?;
        let ticker: Option<String> = row.get(7)?;
        let pct_raw: Option<String> = row.get(8)?;
        let activist_int: i64 = row.get(9)?;
        let sec_url: String = row.get(10)?;
        let fetched_raw: String = row.get(11)?;

        Ok((|| {
            let fund_id = TrackedFundId::from_str(&fund_raw).map_err(invalid)?;
            let filing_date = NaiveDate::from_str(&filing_date_raw).map_err(invalid)?;
            let ownership_pct = parse_optional_decimal(pct_raw)?;
            let fetched_at = DateTime::parse_from_rfc3339(&fetched_raw)
                .map_err(invalid)?
                .with_timezone(&Utc);
            Ok(Discovery13dgFiling {
                accession_number,
                fund_id,
                fund_short_name,
                form_type,
                filing_date,
                subject_company,
                cusip,
                ticker,
                ownership_pct,
                is_activist: activist_int != 0,
                sec_url,
                fetched_at,
            })
        })())
    }

    pub fn replace_discovery_trial_inflections(
        &self,
        rows: &[DiscoveryTrialInflection],
    ) -> Result<usize, StorageError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM discovery_trial_inflections_cache", [])?;
        let mut count = 0_usize;
        if !rows.is_empty() {
            let mut stmt = tx.prepare(
                "INSERT INTO discovery_trial_inflections_cache (
                    nct_id, brief_title, sponsor_name, ticker, phase, overall_status,
                    inflection_kind, conditions_json, interventions_json, enrollment,
                    start_date, primary_completion_date, allocation, fetched_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            )?;
            for row in rows {
                let cond_json = serde_json::to_string(&row.conditions).map_err(invalid)?;
                let intv_json = serde_json::to_string(&row.interventions).map_err(invalid)?;
                count += stmt.execute(params![
                    row.nct_id,
                    row.brief_title,
                    row.sponsor_name,
                    row.ticker.as_deref(),
                    row.phase,
                    row.overall_status,
                    row.inflection_kind.as_str(),
                    cond_json,
                    intv_json,
                    row.enrollment,
                    row.start_date.map(|d| d.to_string()),
                    row.primary_completion_date.map(|d| d.to_string()),
                    row.allocation.as_deref(),
                    row.fetched_at.to_rfc3339(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn list_discovery_trial_inflections(
        &self,
    ) -> Result<Vec<DiscoveryTrialInflection>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT nct_id, brief_title, sponsor_name, ticker, phase, overall_status,
                    inflection_kind, conditions_json, interventions_json, enrollment,
                    start_date, primary_completion_date, allocation, fetched_at
             FROM discovery_trial_inflections_cache
             ORDER BY COALESCE(primary_completion_date, '9999-12-31') ASC, nct_id ASC",
        )?;
        let rows = stmt.query_map([], Self::read_trial_inflection_row)?;
        rows.map(|r| r?).collect()
    }

    fn read_trial_inflection_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<DiscoveryTrialInflection, StorageError>> {
        let nct_id: String = row.get(0)?;
        let brief_title: String = row.get(1)?;
        let sponsor_name: String = row.get(2)?;
        let ticker: Option<String> = row.get(3)?;
        let phase: String = row.get(4)?;
        let overall_status: String = row.get(5)?;
        let kind_raw: String = row.get(6)?;
        let cond_raw: String = row.get(7)?;
        let intv_raw: String = row.get(8)?;
        let enrollment: Option<i64> = row.get(9)?;
        let start_raw: Option<String> = row.get(10)?;
        let pcd_raw: Option<String> = row.get(11)?;
        let allocation: Option<String> = row.get(12)?;
        let fetched_raw: String = row.get(13)?;

        Ok((|| {
            let inflection_kind = TrialInflectionKind::from_str(&kind_raw).map_err(invalid)?;
            let conditions: Vec<String> = serde_json::from_str(&cond_raw).map_err(invalid)?;
            let interventions: Vec<String> = serde_json::from_str(&intv_raw).map_err(invalid)?;
            let start_date = start_raw
                .as_deref()
                .map(|s| NaiveDate::from_str(s).map_err(invalid))
                .transpose()?;
            let primary_completion_date = pcd_raw
                .as_deref()
                .map(|s| NaiveDate::from_str(s).map_err(invalid))
                .transpose()?;
            let fetched_at = DateTime::parse_from_rfc3339(&fetched_raw)
                .map_err(invalid)?
                .with_timezone(&Utc);
            Ok(DiscoveryTrialInflection {
                nct_id,
                brief_title,
                sponsor_name,
                ticker,
                phase,
                overall_status,
                inflection_kind,
                conditions,
                interventions,
                enrollment,
                start_date,
                primary_completion_date,
                allocation,
                fetched_at,
            })
        })())
    }
}
