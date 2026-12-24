use std::collections::HashSet;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Row, params};

use crate::domain::discovery::{
    Discovery13dgFiling, DiscoveryCandidateState, DiscoveryPdufaEvent, DiscoveryTrialInflection,
};
use crate::ids::TrackedFundId;

use super::{
    StorageError, Store, col_bool, col_date, col_dt, col_json, col_opt_date, col_opt_dec,
    col_parse, fmt_opt_date, parse_opt_dt, to_json,
};

impl Store {
    pub fn upsert_discovery_candidate_state(
        &self,
        state: &DiscoveryCandidateState,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO discovery_candidate_states (candidate_key, ticker, state, snooze_until, reason, updated_at) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(candidate_key) DO UPDATE SET ticker = excluded.ticker, state = excluded.state,
                snooze_until = excluded.snooze_until, reason = excluded.reason, updated_at = excluded.updated_at",
            params![state.candidate_key, state.ticker.as_deref(), state.state.as_str(), fmt_opt_date(state.snooze_until), state.reason, state.updated_at.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn delete_discovery_candidate_state(
        &self,
        candidate_key: &str,
    ) -> Result<bool, StorageError> {
        self.delete_by_key("discovery_candidate_states", "candidate_key", candidate_key)
    }

    pub fn list_discovery_candidate_states(
        &self,
    ) -> Result<Vec<DiscoveryCandidateState>, StorageError> {
        self.query_all(
            "SELECT candidate_key, ticker, state, snooze_until, reason, updated_at FROM discovery_candidate_states ORDER BY updated_at DESC",
            [],
            Self::read_candidate_state_row,
        )
    }

    fn read_candidate_state_row(r: &Row<'_>) -> Result<DiscoveryCandidateState, StorageError> {
        Ok(DiscoveryCandidateState {
            candidate_key: r.get(0)?,
            ticker: r.get(1)?,
            state: col_parse(r, 2)?,
            snooze_until: col_opt_date(r, 3)?,
            reason: r.get(4)?,
            updated_at: col_dt(r, 5)?,
        })
    }

    pub fn upsert_discovery_13dg_batch(
        &self,
        rows: &[Discovery13dgFiling],
    ) -> Result<usize, StorageError> {
        if rows.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0_usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO discovery_13dg_cache (fund_id, accession_number, fund_short_name, form_type, filing_date,
                    subject_company, subject_cik, cusip, ticker, ownership_pct, is_activist, sec_url, fetched_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                 ON CONFLICT(fund_id, accession_number) DO UPDATE SET
                    fund_short_name = excluded.fund_short_name, form_type = excluded.form_type, filing_date = excluded.filing_date,
                    subject_company = excluded.subject_company,
                    subject_cik = COALESCE(excluded.subject_cik, discovery_13dg_cache.subject_cik),
                    cusip = COALESCE(excluded.cusip, discovery_13dg_cache.cusip),
                    ticker = COALESCE(excluded.ticker, discovery_13dg_cache.ticker),
                    ownership_pct = COALESCE(excluded.ownership_pct, discovery_13dg_cache.ownership_pct),
                    is_activist = excluded.is_activist, sec_url = excluded.sec_url, fetched_at = excluded.fetched_at",
            )?;
            for row in rows {
                count += stmt.execute(params![
                    row.fund_id.to_string(),
                    row.accession_number,
                    row.fund_short_name,
                    row.form_type,
                    row.filing_date.to_string(),
                    row.subject_company,
                    row.subject_cik.as_deref(),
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
        Ok(count)
    }

    pub fn cached_discovery_13dg_accessions(
        &self,
        fund_id: TrackedFundId,
    ) -> Result<HashSet<String>, StorageError> {
        Ok(self
            .query_all(
                "SELECT accession_number FROM discovery_13dg_cache WHERE fund_id = ?1",
                params![fund_id.to_string()],
                |r| Ok(r.get::<_, String>(0)?),
            )?
            .into_iter()
            .collect())
    }

    pub fn list_discovery_13dg_filings(
        &self,
        since: Option<NaiveDate>,
    ) -> Result<Vec<Discovery13dgFiling>, StorageError> {
        self.query_all(
            "SELECT fund_id, accession_number, fund_short_name, form_type, filing_date, subject_company, subject_cik, cusip, ticker, ownership_pct, is_activist, sec_url, fetched_at
             FROM discovery_13dg_cache WHERE (?1 IS NULL OR filing_date >= ?1) ORDER BY filing_date DESC, accession_number ASC",
            params![since.map(|d| d.to_string())],
            Self::read_13dg_row,
        )
    }

    fn read_13dg_row(r: &Row<'_>) -> Result<Discovery13dgFiling, StorageError> {
        Ok(Discovery13dgFiling {
            fund_id: col_parse(r, 0)?,
            accession_number: r.get(1)?,
            fund_short_name: r.get(2)?,
            form_type: r.get(3)?,
            filing_date: col_date(r, 4)?,
            subject_company: r.get(5)?,
            subject_cik: r.get(6)?,
            cusip: r.get(7)?,
            ticker: r.get(8)?,
            ownership_pct: col_opt_dec(r, 9)?,
            is_activist: col_bool(r, 10)?,
            sec_url: r.get(11)?,
            fetched_at: col_dt(r, 12)?,
        })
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
                "INSERT INTO discovery_trial_inflections_cache (nct_id, brief_title, sponsor_name, ticker, phase, overall_status,
                    inflection_kind, conditions_json, interventions_json, enrollment, start_date, primary_completion_date, allocation, fetched_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            )?;
            for row in rows {
                count += stmt.execute(params![
                    row.nct_id,
                    row.brief_title,
                    row.sponsor_name,
                    row.ticker.as_deref(),
                    row.phase,
                    row.overall_status,
                    row.inflection_kind.as_str(),
                    to_json(&row.conditions)?,
                    to_json(&row.interventions)?,
                    row.enrollment,
                    fmt_opt_date(row.start_date),
                    fmt_opt_date(row.primary_completion_date),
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
        self.query_all(
            "SELECT nct_id, brief_title, sponsor_name, ticker, phase, overall_status, inflection_kind, conditions_json,
                    interventions_json, enrollment, start_date, primary_completion_date, allocation, fetched_at
             FROM discovery_trial_inflections_cache ORDER BY COALESCE(primary_completion_date, '9999-12-31') ASC, nct_id ASC",
            [],
            Self::read_trial_inflection_row,
        )
    }

    fn read_trial_inflection_row(r: &Row<'_>) -> Result<DiscoveryTrialInflection, StorageError> {
        Ok(DiscoveryTrialInflection {
            nct_id: r.get(0)?,
            brief_title: r.get(1)?,
            sponsor_name: r.get(2)?,
            ticker: r.get(3)?,
            phase: r.get(4)?,
            overall_status: r.get(5)?,
            inflection_kind: col_parse(r, 6)?,
            conditions: col_json(r, 7)?,
            interventions: col_json(r, 8)?,
            enrollment: r.get(9)?,
            start_date: col_opt_date(r, 10)?,
            primary_completion_date: col_opt_date(r, 11)?,
            allocation: r.get(12)?,
            fetched_at: col_dt(r, 13)?,
        })
    }

    pub fn replace_sec_company_directory(
        &self,
        entries: &[(String, String, String, String)],
        updated_at: DateTime<Utc>,
    ) -> Result<usize, StorageError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM sec_company_directory", [])?;
        let mut count = 0_usize;
        if !entries.is_empty() {
            let updated_str = updated_at.to_rfc3339();
            let mut stmt = tx.prepare("INSERT OR REPLACE INTO sec_company_directory (ticker, cik, title, normalized_name, updated_at) VALUES (?1,?2,?3,?4,?5)")?;
            for (ticker, cik, title, norm) in entries {
                count += stmt.execute(params![ticker, cik, title, norm, &updated_str])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn list_sec_company_directory(
        &self,
    ) -> Result<Vec<(String, String, String)>, StorageError> {
        self.query_all("SELECT ticker, cik, title FROM sec_company_directory ORDER BY LENGTH(ticker) ASC, ticker ASC", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
    }

    pub fn sec_company_directory_updated_at(&self) -> Result<Option<DateTime<Utc>>, StorageError> {
        let raw: Option<String> = self.conn.query_row(
            "SELECT MAX(updated_at) FROM sec_company_directory",
            [],
            |r| r.get(0),
        )?;
        parse_opt_dt(raw)
    }

    pub fn upsert_discovery_pdufa_batch(
        &self,
        events: &[DiscoveryPdufaEvent],
    ) -> Result<usize, StorageError> {
        if events.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0_usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO discovery_pdufa_events (event_key, company_name, ticker, drug_name, application_type,
                    pdufa_date, headline, source, source_url, published_at, fetched_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                 ON CONFLICT(event_key) DO UPDATE SET
                    company_name = excluded.company_name,
                    ticker = COALESCE(excluded.ticker, discovery_pdufa_events.ticker),
                    drug_name = COALESCE(excluded.drug_name, discovery_pdufa_events.drug_name),
                    application_type = COALESCE(excluded.application_type, discovery_pdufa_events.application_type),
                    pdufa_date = excluded.pdufa_date, headline = excluded.headline, source = excluded.source,
                    source_url = COALESCE(excluded.source_url, discovery_pdufa_events.source_url),
                    published_at = excluded.published_at, fetched_at = excluded.fetched_at",
            )?;
            for ev in events {
                count += stmt.execute(params![
                    ev.event_key,
                    ev.company_name,
                    ev.ticker.as_deref(),
                    ev.drug_name.as_deref(),
                    ev.application_type.as_deref(),
                    ev.pdufa_date.to_string(),
                    ev.headline,
                    ev.source,
                    ev.source_url.as_deref(),
                    ev.published_at.to_rfc3339(),
                    ev.fetched_at.to_rfc3339(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn list_discovery_pdufa_events(
        &self,
        min_date: Option<NaiveDate>,
    ) -> Result<Vec<DiscoveryPdufaEvent>, StorageError> {
        self.query_all(
            "SELECT event_key, company_name, ticker, drug_name, application_type, pdufa_date, headline, source, source_url, published_at, fetched_at
             FROM discovery_pdufa_events WHERE (?1 IS NULL OR pdufa_date >= ?1) ORDER BY pdufa_date ASC, event_key ASC",
            params![min_date.map(|d| d.to_string())],
            Self::read_pdufa_event_row,
        )
    }

    fn read_pdufa_event_row(r: &Row<'_>) -> Result<DiscoveryPdufaEvent, StorageError> {
        Ok(DiscoveryPdufaEvent {
            event_key: r.get(0)?,
            company_name: r.get(1)?,
            ticker: r.get(2)?,
            drug_name: r.get(3)?,
            application_type: r.get(4)?,
            pdufa_date: col_date(r, 5)?,
            headline: r.get(6)?,
            source: r.get(7)?,
            source_url: r.get(8)?,
            published_at: col_dt(r, 9)?,
            fetched_at: col_dt(r, 10)?,
        })
    }
}
