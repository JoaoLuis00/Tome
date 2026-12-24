//! Unified SQLite persistence layer with versioned migrations.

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

use std::collections::HashMap;
use std::fmt::Display;
use std::hash::Hash;
use std::path::Path;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, Row};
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

pub(super) fn invalid(e: impl Display) -> StorageError {
    StorageError::InvalidData(e.to_string())
}

pub(super) fn parse_required_decimal(
    opt: Option<String>,
    field: &str,
) -> Result<Decimal, StorageError> {
    let raw = opt.ok_or_else(|| StorageError::InvalidData(format!("missing {field}")))?;
    Decimal::from_str(&raw).map_err(invalid)
}

pub(super) fn parse_optional_decimal(opt: Option<String>) -> Result<Option<Decimal>, StorageError> {
    opt.filter(|v| !v.trim().is_empty())
        .map(|raw| Decimal::from_str(&raw).map_err(invalid))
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
    raw.filter(|s| !s.trim().is_empty())
        .as_deref()
        .map(from_json)
        .transpose()
}

pub(super) fn col_parse<T>(row: &Row<'_>, idx: usize) -> Result<T, StorageError>
where
    T: FromStr,
    T::Err: Display,
{
    T::from_str(&row.get::<_, String>(idx)?).map_err(invalid)
}

pub(super) fn col_opt_parse<T>(row: &Row<'_>, idx: usize) -> Result<Option<T>, StorageError>
where
    T: FromStr,
    T::Err: Display,
{
    row.get::<_, Option<String>>(idx)?
        .filter(|s| !s.trim().is_empty())
        .map(|s| T::from_str(&s).map_err(invalid))
        .transpose()
}

pub(super) fn col_json<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    idx: usize,
) -> Result<T, StorageError> {
    from_json(&row.get::<_, String>(idx)?)
}

pub(super) fn col_opt_json<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    idx: usize,
) -> Result<Option<T>, StorageError> {
    from_opt_json(row.get(idx)?)
}

pub(super) fn col_dt(row: &Row<'_>, idx: usize) -> Result<DateTime<Utc>, StorageError> {
    parse_dt(&row.get::<_, String>(idx)?)
}

pub(super) fn col_opt_dt(row: &Row<'_>, idx: usize) -> Result<Option<DateTime<Utc>>, StorageError> {
    parse_opt_dt(row.get(idx)?)
}

pub(super) fn col_date(row: &Row<'_>, idx: usize) -> Result<NaiveDate, StorageError> {
    parse_date(&row.get::<_, String>(idx)?)
}

pub(super) fn col_opt_date(row: &Row<'_>, idx: usize) -> Result<Option<NaiveDate>, StorageError> {
    parse_opt_date(row.get(idx)?)
}

pub(super) fn col_opt_dec(row: &Row<'_>, idx: usize) -> Result<Option<Decimal>, StorageError> {
    parse_optional_decimal(row.get(idx)?)
}

pub(super) fn col_dec(row: &Row<'_>, idx: usize, field: &str) -> Result<Decimal, StorageError> {
    parse_required_decimal(row.get(idx)?, field)
}

pub(super) fn col_bool(row: &Row<'_>, idx: usize) -> Result<bool, StorageError> {
    Ok(row.get::<_, i64>(idx)? != 0)
}

pub(super) fn col_opt_u8(row: &Row<'_>, idx: usize) -> Result<Option<u8>, StorageError> {
    row.get::<_, Option<i64>>(idx)?
        .map(|n| u8::try_from(n).map_err(invalid))
        .transpose()
}

pub(super) fn fmt_opt_date(d: Option<NaiveDate>) -> Option<String> {
    d.map(|v| v.format("%Y-%m-%d").to_string())
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub(super) fn query_all<T, P, F>(
        &self,
        sql: &str,
        params: P,
        mut f: F,
    ) -> Result<Vec<T>, StorageError>
    where
        P: rusqlite::Params,
        F: FnMut(&Row<'_>) -> Result<T, StorageError>,
    {
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params, |r| Ok(f(r)))?;
        rows.map(|r| r?).collect()
    }

    pub(super) fn query_opt<T, P, F>(
        &self,
        sql: &str,
        params: P,
        mut f: F,
    ) -> Result<Option<T>, StorageError>
    where
        P: rusqlite::Params,
        F: FnMut(&Row<'_>) -> Result<T, StorageError>,
    {
        self.conn
            .query_row(sql, params, |r| Ok(f(r)))
            .optional()?
            .transpose()
    }

    pub(super) fn query_grouped<K, V, P, F, FK>(
        &self,
        sql: &str,
        params: P,
        f: F,
        key_of: FK,
    ) -> Result<HashMap<K, Vec<V>>, StorageError>
    where
        K: Eq + Hash,
        P: rusqlite::Params,
        F: FnMut(&Row<'_>) -> Result<V, StorageError>,
        FK: Fn(&V) -> K,
    {
        let mut map: HashMap<K, Vec<V>> = HashMap::new();
        for item in self.query_all(sql, params, f)? {
            map.entry(key_of(&item)).or_default().push(item);
        }
        Ok(map)
    }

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
        let row = self
            .conn
            .query_row(&sql, rusqlite::params![key], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?;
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
