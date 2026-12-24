//! Unified SQLite persistence layer with versioned migrations.
//!
//! Decimals and dates are stored as `TEXT` to preserve `rust_decimal` precision
//! and ISO-8601 ordering through round trips.

mod alerts;
mod asymmetric_alpha;
mod cache;
mod catalyst_rubrics;
mod clinical_evidence;
mod conviction;
mod discovery;
mod filings;
mod funds;
mod market_calendar;
mod migrations;
mod pipeline;
mod portfolio;
mod protocol_forensics;
mod quant_forensics;
mod research;
mod scorecard;
mod target_biology;
#[cfg(test)]
mod tests;
mod translational_modality;

pub use alerts::AlertFilter;
pub use asymmetric_alpha::{
    StoredCapTableForensics, StoredShelfProvenance, StoredShockwaveScan, StoredSilentConviction,
};
pub use pipeline::CatalystFilter;
pub use quant_forensics::{CompetitiveMatrixSet, StoredReadoutEndpoint, StoredTrialBaselineVector};
pub use target_biology::LiteratureFilter;
pub use translational_modality::{
    CachedPathwayEdges, StoredModalityAudit, StoredPreclinicalStudyAudit, StoredProgramPkPdSpec,
    StoredTranslationalChain,
};

use std::path::Path;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::Connection;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::market_data::Candle;

const DEFAULT_PORTFOLIO_NAME: &str = "Default";
const DEFAULT_WATCHLIST_NAME: &str = "Watchlist";

#[derive(Debug, Error)]
pub enum StorageError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("storage I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid stored data: {0}")]
    InvalidData(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedPrice {
    pub symbol: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub price: Decimal,
    pub as_of: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedCandles {
    pub candles: Vec<Candle>,
    pub as_of: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyPriceMeta {
    pub symbol: String,
    pub earliest_date: NaiveDate,
    pub latest_date: NaiveDate,
    pub as_of: DateTime<Utc>,
}

fn invalid(e: impl std::fmt::Display) -> StorageError {
    StorageError::InvalidData(e.to_string())
}

fn parse_required_decimal(opt: Option<String>, field: &str) -> Result<Decimal, StorageError> {
    let raw = opt.ok_or_else(|| StorageError::InvalidData(format!("missing {field}")))?;
    Decimal::from_str(&raw).map_err(invalid)
}

fn parse_optional_decimal(opt: Option<String>) -> Result<Option<Decimal>, StorageError> {
    opt.map(|raw| Decimal::from_str(&raw).map_err(invalid))
        .transpose()
}

pub(super) fn parse_dt(raw: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(invalid)
}

pub(super) fn parse_opt_dt(raw: Option<String>) -> Result<Option<DateTime<Utc>>, StorageError> {
    raw.as_deref().map(parse_dt).transpose()
}

pub(super) fn parse_date(raw: &str) -> Result<NaiveDate, StorageError> {
    NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(invalid)
}

pub(super) fn parse_opt_date(raw: Option<String>) -> Result<Option<NaiveDate>, StorageError> {
    raw.filter(|v| !v.trim().is_empty())
        .as_deref()
        .map(parse_date)
        .transpose()
}

pub(super) fn to_json<T: Serialize + ?Sized>(val: &T) -> Result<String, StorageError> {
    serde_json::to_string(val).map_err(invalid)
}

pub(super) fn to_opt_json<T: Serialize>(val: Option<&T>) -> Result<Option<String>, StorageError> {
    val.map(to_json).transpose()
}

pub(super) fn from_json<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, StorageError> {
    serde_json::from_str(raw).map_err(invalid)
}

pub(super) fn from_opt_json<T: serde::de::DeserializeOwned>(
    raw: Option<String>,
) -> Result<Option<T>, StorageError> {
    raw.as_deref().map(from_json).transpose()
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub(super) fn upsert_json_doc<T: Serialize + ?Sized>(
        &self,
        table: &'static str,
        key_col: &'static str,
        key: &str,
        json_col: &'static str,
        ts_col: &'static str,
        payload: &T,
    ) -> Result<DateTime<Utc>, StorageError> {
        let now = Utc::now();
        let json = to_json(payload)?;
        let sql = format!(
            "INSERT INTO {table} ({key_col}, {json_col}, {ts_col}) VALUES (?1, ?2, ?3)
             ON CONFLICT({key_col}) DO UPDATE SET {json_col} = excluded.{json_col}, {ts_col} = excluded.{ts_col}"
        );
        self.conn
            .execute(&sql, rusqlite::params![key, json, now.to_rfc3339()])?;
        Ok(now)
    }

    pub(super) fn get_json_doc<T: serde::de::DeserializeOwned>(
        &self,
        table: &'static str,
        key_col: &'static str,
        key: &str,
        json_col: &'static str,
        ts_col: &'static str,
    ) -> Result<Option<(T, DateTime<Utc>)>, StorageError> {
        let sql = format!("SELECT {json_col}, {ts_col} FROM {table} WHERE {key_col} = ?1");
        let row = rusqlite::OptionalExtension::optional(self.conn.query_row(
            &sql,
            rusqlite::params![key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        ))?;
        row.map(|(json, ts)| Ok((from_json(&json)?, parse_dt(&ts)?)))
            .transpose()
    }

    pub(super) fn delete_by_key(
        &self,
        table: &'static str,
        key_col: &'static str,
        key: &str,
    ) -> Result<bool, StorageError> {
        let sql = format!("DELETE FROM {table} WHERE {key_col} = ?1");
        Ok(self.conn.execute(&sql, rusqlite::params![key])? > 0)
    }
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;",
        )?;
        migrations::migrate(&conn)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        migrations::migrate(&conn)?;
        Ok(Self { conn })
    }
}
