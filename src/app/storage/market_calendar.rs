//! SQLite persistence for market-wide biotech catalyst calendar feeds
//! (upcoming medical conference presentations).

use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Row, params};

use crate::domain::market_calendar::DiscoveryConferenceEvent;
use crate::domain::research::DatePrecision;

use super::{StorageError, Store, invalid};

impl Store {
    pub fn upsert_discovery_conference_batch(
        &self,
        events: &[DiscoveryConferenceEvent],
    ) -> Result<usize, StorageError> {
        if events.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        let mut count = 0_usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO discovery_conference_events (
                    event_key, company_name, ticker, conference_name, presentation_type,
                    drug_name, event_date, date_precision, date_label, headline,
                    source, source_url, published_at, fetched_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(event_key) DO UPDATE SET
                    company_name = excluded.company_name,
                    ticker = COALESCE(excluded.ticker, discovery_conference_events.ticker),
                    conference_name = excluded.conference_name,
                    presentation_type = COALESCE(excluded.presentation_type, discovery_conference_events.presentation_type),
                    drug_name = COALESCE(excluded.drug_name, discovery_conference_events.drug_name),
                    event_date = excluded.event_date,
                    date_precision = excluded.date_precision,
                    date_label = excluded.date_label,
                    headline = excluded.headline,
                    source = excluded.source,
                    source_url = COALESCE(excluded.source_url, discovery_conference_events.source_url),
                    published_at = excluded.published_at,
                    fetched_at = excluded.fetched_at",
            )?;
            for ev in events {
                count += stmt.execute(params![
                    ev.event_key,
                    ev.company_name,
                    ev.ticker.as_deref(),
                    ev.conference_name,
                    ev.presentation_type.as_deref(),
                    ev.drug_name.as_deref(),
                    ev.event_date.to_string(),
                    ev.date_precision.as_str(),
                    ev.date_label,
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

    pub fn list_discovery_conference_events(
        &self,
        min_date: Option<NaiveDate>,
    ) -> Result<Vec<DiscoveryConferenceEvent>, StorageError> {
        let min_str = min_date.map(|d| d.to_string());
        let mut stmt = self.conn.prepare(
            "SELECT event_key, company_name, ticker, conference_name, presentation_type,
                    drug_name, event_date, date_precision, date_label, headline,
                    source, source_url, published_at, fetched_at
             FROM discovery_conference_events
             WHERE (?1 IS NULL OR event_date >= ?1)
             ORDER BY event_date ASC, event_key ASC",
        )?;
        let rows = stmt.query_map(params![min_str], Self::read_conference_event_row)?;
        rows.map(|r| r?).collect()
    }

    fn read_conference_event_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<DiscoveryConferenceEvent, StorageError>> {
        let event_key: String = row.get(0)?;
        let company_name: String = row.get(1)?;
        let ticker: Option<String> = row.get(2)?;
        let conference_name: String = row.get(3)?;
        let presentation_type: Option<String> = row.get(4)?;
        let drug_name: Option<String> = row.get(5)?;
        let date_raw: String = row.get(6)?;
        let precision_raw: String = row.get(7)?;
        let date_label: String = row.get(8)?;
        let headline: String = row.get(9)?;
        let source: String = row.get(10)?;
        let source_url: Option<String> = row.get(11)?;
        let published_raw: String = row.get(12)?;
        let fetched_raw: String = row.get(13)?;

        Ok((|| {
            let event_date = NaiveDate::from_str(&date_raw).map_err(invalid)?;
            let date_precision = DatePrecision::from_str(&precision_raw).map_err(invalid)?;
            let published_at = DateTime::parse_from_rfc3339(&published_raw)
                .map_err(invalid)?
                .with_timezone(&Utc);
            let fetched_at = DateTime::parse_from_rfc3339(&fetched_raw)
                .map_err(invalid)?
                .with_timezone(&Utc);
            Ok(DiscoveryConferenceEvent {
                event_key,
                company_name,
                ticker,
                conference_name,
                presentation_type,
                drug_name,
                event_date,
                date_precision,
                date_label,
                headline,
                source,
                source_url,
                published_at,
                fetched_at,
            })
        })())
    }
}
