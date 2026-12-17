//! Unified SQLite persistence layer with versioned migrations.
//!
//! Decimals and dates are stored as `TEXT` to preserve `rust_decimal` precision
//! and ISO-8601 ordering through round trips.

mod alerts;
mod cache;
mod catalyst_rubrics;
mod clinical_evidence;
mod conviction;
mod discovery;
mod filings;
mod funds;
mod migrations;
mod phase9a;
mod phase9b;
mod phase9c;
mod pipeline;
mod portfolio;
mod protocol_forensics;
mod research;
mod scorecard;
mod target_biology;
#[cfg(test)]
mod tests;

pub use alerts::AlertFilter;
pub use phase9a::{CompetitiveMatrixSet, StoredReadoutEndpoint, StoredTrialBaselineVector};
pub use phase9b::{
    CachedPathwayEdges, StoredModalityAudit, StoredPreclinicalStudyAudit, StoredProgramPkPdSpec,
    StoredTranslationalChain,
};
pub use phase9c::{
    StoredCapTableForensics, StoredShelfProvenance, StoredShockwaveScan, StoredSilentConviction,
};
pub use pipeline::CatalystFilter;
pub use target_biology::LiteratureFilter;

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

pub struct Store {
    conn: Connection,
}

impl Store {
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
