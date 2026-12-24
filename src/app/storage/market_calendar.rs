use chrono::NaiveDate;
use rusqlite::{Row, params};

use crate::domain::market_calendar::DiscoveryConferenceEvent;

use super::{StorageError, Store, col_date, col_dt, col_parse};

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
                "INSERT INTO discovery_conference_events (event_key, company_name, ticker, conference_name, presentation_type,
                    drug_name, event_date, date_precision, date_label, headline, source, source_url, published_at, fetched_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
                 ON CONFLICT(event_key) DO UPDATE SET company_name = excluded.company_name,
                    ticker = COALESCE(excluded.ticker, discovery_conference_events.ticker),
                    conference_name = excluded.conference_name,
                    presentation_type = COALESCE(excluded.presentation_type, discovery_conference_events.presentation_type),
                    drug_name = COALESCE(excluded.drug_name, discovery_conference_events.drug_name),
                    event_date = excluded.event_date, date_precision = excluded.date_precision, date_label = excluded.date_label,
                    headline = excluded.headline, source = excluded.source,
                    source_url = COALESCE(excluded.source_url, discovery_conference_events.source_url),
                    published_at = excluded.published_at, fetched_at = excluded.fetched_at",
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
        self.query_all(
            "SELECT event_key, company_name, ticker, conference_name, presentation_type, drug_name, event_date,
                    date_precision, date_label, headline, source, source_url, published_at, fetched_at
             FROM discovery_conference_events WHERE (?1 IS NULL OR event_date >= ?1) ORDER BY event_date ASC, event_key ASC",
            params![min_date.map(|d| d.to_string())],
            Self::read_conference_event_row,
        )
    }

    fn read_conference_event_row(r: &Row<'_>) -> Result<DiscoveryConferenceEvent, StorageError> {
        Ok(DiscoveryConferenceEvent {
            event_key: r.get(0)?,
            company_name: r.get(1)?,
            ticker: r.get(2)?,
            conference_name: r.get(3)?,
            presentation_type: r.get(4)?,
            drug_name: r.get(5)?,
            event_date: col_date(r, 6)?,
            date_precision: col_parse(r, 7)?,
            date_label: r.get(8)?,
            headline: r.get(9)?,
            source: r.get(10)?,
            source_url: r.get(11)?,
            published_at: col_dt(r, 12)?,
            fetched_at: col_dt(r, 13)?,
        })
    }
}
