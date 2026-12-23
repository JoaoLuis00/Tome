//! SQLite persistence for tracked specialist hedge funds, Form 13F-HR filings,
//! holdings, and cached CUSIP-to-ticker mappings.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use rust_decimal::Decimal;

use super::{StorageError, Store, invalid, parse_required_decimal};
use crate::domain::funds::{
    AmendmentType, CusipTickerMapping, Fund13fFiling, Fund13fHolding, FundCategory, PutCall,
    TrackedFund, normalize_cusip,
};
use crate::domain::research::{CachedIssuerIpo, normalize_sec_cik};
use crate::ids::{AssetId, FundFilingId, TrackedFundId};
use crate::research_data::Fetched13fFiling;

/// Aggregated multi-quarter 13F appearance history across enabled tracked funds.
#[derive(Debug, Default)]
pub struct Cusip13fHistory {
    pub earliest_by_cusip: HashMap<String, NaiveDate>,
    pub latest_by_cusip: HashMap<String, NaiveDate>,
    pub distinct_quarters: usize,
    pub latest_period: Option<NaiveDate>,
}

impl Store {
    pub fn list_tracked_funds(&self) -> Result<Vec<TrackedFund>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, cik, name, short_name, category, enabled, created_at
             FROM tracked_funds
             ORDER BY enabled DESC, short_name ASC, name ASC",
        )?;
        let rows = stmt.query_map([], map_tracked_fund_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_tracked_fund(&self, id: TrackedFundId) -> Result<Option<TrackedFund>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, cik, name, short_name, category, enabled, created_at
                 FROM tracked_funds WHERE id = ?1",
                params![id.to_string()],
                map_tracked_fund_row,
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn get_tracked_fund_by_cik(&self, cik: &str) -> Result<Option<TrackedFund>, StorageError> {
        let norm = normalize_sec_cik(cik).map_err(StorageError::InvalidData)?;
        self.conn
            .query_row(
                "SELECT id, cik, name, short_name, category, enabled, created_at
                 FROM tracked_funds WHERE cik = ?1",
                params![norm],
                map_tracked_fund_row,
            )
            .optional()
            .map_err(StorageError::from)
    }

    /// Find all tracked funds matching a normalized CIK, exact name/short_name, or substring.
    /// Exact matches (by CIK, short_name, or full name) return a single-element vector;
    /// substring matches return all matching funds so callers can report ambiguity.
    pub fn find_tracked_funds_matching(
        &self,
        query: &str,
    ) -> Result<Vec<TrackedFund>, StorageError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if let Ok(norm) = normalize_sec_cik(trimmed)
            && let Some(fund) = self.get_tracked_fund_by_cik(&norm)?
        {
            return Ok(vec![fund]);
        }
        let funds = self.list_tracked_funds()?;
        let q_lower = trimmed.to_ascii_lowercase();
        if let Some(exact) = funds.iter().find(|f| {
            f.short_name.to_ascii_lowercase() == q_lower || f.name.to_ascii_lowercase() == q_lower
        }) {
            return Ok(vec![exact.clone()]);
        }
        Ok(funds
            .into_iter()
            .filter(|f| {
                f.short_name.to_ascii_lowercase().contains(&q_lower)
                    || f.name.to_ascii_lowercase().contains(&q_lower)
            })
            .collect())
    }

    /// Find a tracked fund by normalized CIK, short name, or full name (case-insensitive).
    pub fn find_tracked_fund(&self, query: &str) -> Result<Option<TrackedFund>, StorageError> {
        Ok(self.find_tracked_funds_matching(query)?.into_iter().next())
    }

    pub fn create_tracked_fund(&self, fund: &TrackedFund) -> Result<(), StorageError> {
        let cik = normalize_sec_cik(&fund.cik).map_err(StorageError::InvalidData)?;
        self.conn.execute(
            "INSERT INTO tracked_funds (id, cik, name, short_name, category, enabled, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                fund.id.to_string(),
                cik,
                fund.name.trim(),
                fund.short_name.trim(),
                fund.category.as_str(),
                if fund.enabled { 1_i64 } else { 0_i64 },
                fund.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_tracked_fund(
        &self,
        id: TrackedFundId,
        name: Option<&str>,
        short_name: Option<&str>,
        category: Option<FundCategory>,
        enabled: Option<bool>,
    ) -> Result<Option<TrackedFund>, StorageError> {
        let Some(mut fund) = self.get_tracked_fund(id)? else {
            return Ok(None);
        };
        if let Some(v) = name {
            fund.name = v.trim().to_string();
        }
        if let Some(v) = short_name {
            fund.short_name = v.trim().to_string();
        }
        if let Some(v) = category {
            fund.category = v;
        }
        if let Some(v) = enabled {
            fund.enabled = v;
        }
        self.conn.execute(
            "UPDATE tracked_funds
             SET name = ?2, short_name = ?3, category = ?4, enabled = ?5
             WHERE id = ?1",
            params![
                fund.id.to_string(),
                fund.name,
                fund.short_name,
                fund.category.as_str(),
                if fund.enabled { 1_i64 } else { 0_i64 },
            ],
        )?;
        Ok(Some(fund))
    }

    pub fn delete_tracked_fund(&self, id: TrackedFundId) -> Result<bool, StorageError> {
        let rows = self.conn.execute(
            "DELETE FROM tracked_funds WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(rows > 0)
    }

    /// Persist a batch of fetched 13F-HR / 13F-HR/A filings and their holdings for one fund
    /// in a single `BEGIN IMMEDIATE` transaction, idempotently upserting by `accession_number`.
    pub fn save_fund_13f_filings(
        &self,
        fund_id: TrackedFundId,
        fetched: &[Fetched13fFiling],
        cusip_map: &HashMap<String, CusipTickerMapping>,
        ticker_to_asset: &HashMap<String, AssetId>,
    ) -> Result<usize, StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let now = Utc::now().to_rfc3339();
        let fund_id_str = fund_id.to_string();
        let mut saved = 0_usize;

        for filing in fetched {
            // Normalize CUSIPs and pre-aggregate duplicate `(cusip, put_call)` rows so
            // stored holdings and `total_value_usd` always agree.
            let mut aggregated: BTreeMap<(String, PutCall), (String, String, Decimal, Decimal)> =
                BTreeMap::new();
            for h in &filing.holdings {
                let cusip = normalize_cusip(&h.cusip).map_err(StorageError::InvalidData)?;
                aggregated
                    .entry((cusip, h.put_call))
                    .and_modify(|(issuer, title, shares, val)| {
                        *shares += h.shares;
                        *val += h.value_usd;
                        if issuer.is_empty() && !h.issuer_name.trim().is_empty() {
                            *issuer = h.issuer_name.trim().to_string();
                        }
                        if title.is_empty() && !h.title_of_class.trim().is_empty() {
                            *title = h.title_of_class.trim().to_string();
                        }
                    })
                    .or_insert_with(|| {
                        (
                            h.issuer_name.trim().to_string(),
                            h.title_of_class.trim().to_string(),
                            h.shares,
                            h.value_usd,
                        )
                    });
            }
            let total_value: Decimal = aggregated.values().map(|(_, _, _, v)| *v).sum();
            let existing_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM fund_13f_filings WHERE fund_id = ?1 AND accession_number = ?2",
                    params![&fund_id_str, &filing.accession_number],
                    |row| row.get(0),
                )
                .optional()?;

            let filing_id_str = match existing_id {
                Some(id) => {
                    tx.execute(
                        "UPDATE fund_13f_filings
                         SET period_of_report = ?2, filing_date = ?3,
                             is_amendment = ?4, amendment_type = ?5, total_value_usd = ?6,
                             synced_at = ?7
                         WHERE id = ?1",
                        params![
                            &id,
                            filing.period_of_report.format("%Y-%m-%d").to_string(),
                            filing.filing_date.format("%Y-%m-%d").to_string(),
                            if filing.is_amendment { 1_i64 } else { 0_i64 },
                            filing.amendment_type.map(AmendmentType::as_str),
                            total_value.to_string(),
                            &now,
                        ],
                    )?;
                    tx.execute(
                        "DELETE FROM fund_13f_holdings WHERE filing_id = ?1",
                        params![&id],
                    )?;
                    id
                }
                None => {
                    let id = FundFilingId::new().to_string();
                    tx.execute(
                        "INSERT INTO fund_13f_filings
                            (id, fund_id, accession_number, period_of_report, filing_date,
                             is_amendment, amendment_type, total_value_usd, synced_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            &id,
                            &fund_id_str,
                            &filing.accession_number,
                            filing.period_of_report.format("%Y-%m-%d").to_string(),
                            filing.filing_date.format("%Y-%m-%d").to_string(),
                            if filing.is_amendment { 1_i64 } else { 0_i64 },
                            filing.amendment_type.map(AmendmentType::as_str),
                            total_value.to_string(),
                            &now,
                        ],
                    )?;
                    id
                }
            };

            {
                let mut stmt = tx.prepare(
                    "INSERT INTO fund_13f_holdings
                        (filing_id, cusip, put_call, issuer_name, title_of_class, shares, value_usd, asset_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )?;
                for ((cusip, put_call), (issuer_name, title_of_class, shares, value_usd)) in
                    aggregated
                {
                    let asset_id = cusip_map
                        .get(&cusip)
                        .and_then(|m| m.ticker.as_ref())
                        .and_then(|t| ticker_to_asset.get(&t.to_ascii_uppercase()))
                        .map(ToString::to_string);
                    stmt.execute(params![
                        &filing_id_str,
                        &cusip,
                        put_call.as_str(),
                        &issuer_name,
                        &title_of_class,
                        shares.to_string(),
                        value_usd.to_string(),
                        asset_id,
                    ])?;
                }
            }
            saved += 1;
        }

        tx.commit()?;
        Ok(saved)
    }

    pub fn list_fund_13f_filings(
        &self,
        fund_id: TrackedFundId,
    ) -> Result<Vec<Fund13fFiling>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, fund_id, accession_number, period_of_report, filing_date,
                    is_amendment, amendment_type, total_value_usd, synced_at
             FROM fund_13f_filings
             WHERE fund_id = ?1
             ORDER BY period_of_report DESC, filing_date DESC, accession_number DESC",
        )?;
        let rows = stmt.query_map(params![fund_id.to_string()], map_filing_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_all_fund_13f_filings(&self) -> Result<Vec<Fund13fFiling>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, fund_id, accession_number, period_of_report, filing_date,
                    is_amendment, amendment_type, total_value_usd, synced_at
             FROM fund_13f_filings
             ORDER BY fund_id ASC, period_of_report DESC, filing_date DESC, accession_number DESC",
        )?;
        let rows = stmt.query_map([], map_filing_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_fund_13f_holdings(
        &self,
        filing_id: FundFilingId,
    ) -> Result<Vec<Fund13fHolding>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT filing_id, cusip, put_call, issuer_name, title_of_class, shares, value_usd, asset_id
             FROM fund_13f_holdings
             WHERE filing_id = ?1
             ORDER BY cusip ASC, put_call ASC",
        )?;
        let rows = stmt.query_map(params![filing_id.to_string()], map_holding_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Bulk-load holdings for a slice of filing IDs to avoid N+1 SQL queries.
    pub fn list_fund_13f_holdings_for_filings(
        &self,
        filing_ids: &[FundFilingId],
    ) -> Result<HashMap<FundFilingId, Vec<Fund13fHolding>>, StorageError> {
        let mut map: HashMap<FundFilingId, Vec<Fund13fHolding>> = HashMap::new();
        if filing_ids.is_empty() {
            return Ok(map);
        }

        // Chunk by 400 to stay safely below SQLite's variable limit.
        for chunk in filing_ids.chunks(400) {
            let placeholders: String = (1..=chunk.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT filing_id, cusip, put_call, issuer_name, title_of_class, shares, value_usd, asset_id
                 FROM fund_13f_holdings
                 WHERE filing_id IN ({placeholders})
                 ORDER BY filing_id ASC, cusip ASC, put_call ASC"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let id_strings: Vec<String> = chunk.iter().map(ToString::to_string).collect();
            let params_vec: Vec<&dyn rusqlite::ToSql> = id_strings
                .iter()
                .map(|s| s as &dyn rusqlite::ToSql)
                .collect();
            let rows = stmt.query_map(params_vec.as_slice(), map_holding_row)?;
            for row in rows {
                let holding = row?;
                map.entry(holding.filing_id).or_default().push(holding);
            }
        }
        Ok(map)
    }

    pub fn list_all_cusip_mappings(
        &self,
    ) -> Result<HashMap<String, CusipTickerMapping>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT cusip, ticker, exchange, figi, name, source, updated_at
             FROM cusip_ticker_map",
        )?;
        let rows = stmt.query_map([], map_cusip_row)?;
        let mut out = HashMap::new();
        for row in rows {
            let m = row?;
            out.insert(m.cusip.clone(), m);
        }
        Ok(out)
    }

    /// Upsert CUSIP-to-ticker mappings in a single transaction.
    /// When `preserve_manual` is true, existing rows with `source = 'manual'` are not overwritten.
    pub fn upsert_cusip_mappings(
        &self,
        mappings: &[CusipTickerMapping],
        preserve_manual: bool,
    ) -> Result<usize, StorageError> {
        if mappings.is_empty() {
            return Ok(0);
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let sql = if preserve_manual {
            "INSERT INTO cusip_ticker_map (cusip, ticker, exchange, figi, name, source, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(cusip) DO UPDATE SET
                ticker = excluded.ticker,
                exchange = excluded.exchange,
                figi = excluded.figi,
                name = excluded.name,
                source = excluded.source,
                updated_at = excluded.updated_at
             WHERE cusip_ticker_map.source != 'manual'"
        } else {
            "INSERT INTO cusip_ticker_map (cusip, ticker, exchange, figi, name, source, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(cusip) DO UPDATE SET
                ticker = excluded.ticker,
                exchange = excluded.exchange,
                figi = excluded.figi,
                name = excluded.name,
                source = excluded.source,
                updated_at = excluded.updated_at"
        };

        let mut count = 0_usize;
        {
            let mut stmt = tx.prepare(sql)?;
            for m in mappings {
                let cusip = normalize_cusip(&m.cusip).map_err(StorageError::InvalidData)?;
                let ticker = m
                    .ticker
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_ascii_uppercase);
                count += stmt.execute(params![
                    cusip,
                    ticker,
                    m.exchange.as_deref(),
                    m.figi.as_deref(),
                    m.name.as_deref(),
                    &m.source,
                    m.updated_at.to_rfc3339(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Re-link `fund_13f_holdings.asset_id` whenever `cusip_ticker_map.ticker` matches
    /// an asset's ticker in `assets` (case-insensitive), clearing stale links when a
    /// CUSIP mapping is removed or cleared to `NULL`.
    pub fn relink_fund_holding_assets(&self) -> Result<usize, StorageError> {
        let updated = self.conn.execute(
            "UPDATE fund_13f_holdings
             SET asset_id = (
                 SELECT a.id
                 FROM cusip_ticker_map m
                 JOIN assets a ON UPPER(a.ticker) = UPPER(m.ticker)
                 WHERE m.cusip = fund_13f_holdings.cusip
                   AND m.ticker IS NOT NULL
                 ORDER BY
                     CASE
                         WHEN m.exchange IS NOT NULL AND UPPER(a.exchange) = UPPER(m.exchange) THEN 0
                         WHEN UPPER(a.exchange) IN ('NASDAQ', 'NYSE', 'AMEX', 'NYSE ARCA', 'BATS', 'US') THEN 1
                         ELSE 2
                     END,
                     a.id ASC
                 LIMIT 1
             )
             WHERE asset_id IS NOT NULL
                OR cusip IN (SELECT cusip FROM cusip_ticker_map WHERE ticker IS NOT NULL)",
            [],
        )?;
        Ok(updated)
    }

    /// Upsert a cached listing/first-trade date entry keyed by uppercase ticker or CUSIP.
    pub fn upsert_issuer_ipo_cache(&self, entry: &CachedIssuerIpo) -> Result<(), StorageError> {
        let key = entry.lookup_key.trim().to_ascii_uppercase();
        if key.is_empty() {
            return Ok(());
        }
        let ticker = entry
            .ticker
            .as_deref()
            .map(|t| t.trim().to_ascii_uppercase())
            .filter(|t| !t.is_empty());
        let cusip = entry
            .cusip
            .as_deref()
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty());
        self.conn.execute(
            "INSERT INTO issuer_ipo_cache (lookup_key, ticker, cusip, first_trade_date, source, checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(lookup_key) DO UPDATE SET
                ticker = COALESCE(excluded.ticker, issuer_ipo_cache.ticker),
                cusip = COALESCE(excluded.cusip, issuer_ipo_cache.cusip),
                first_trade_date = COALESCE(excluded.first_trade_date, issuer_ipo_cache.first_trade_date),
                source = excluded.source,
                checked_at = excluded.checked_at",
            params![
                key,
                ticker,
                cusip,
                entry.first_trade_date.map(|d| d.format("%Y-%m-%d").to_string()),
                entry.source,
                entry.checked_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    /// Loads all cached listing/first-trade date records indexed by uppercase `lookup_key`
    /// (plus secondary indexes by `ticker` and `cusip` when present).
    pub fn list_issuer_ipo_cache(&self) -> Result<HashMap<String, CachedIssuerIpo>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT lookup_key, ticker, cusip, first_trade_date, source, checked_at
             FROM issuer_ipo_cache",
        )?;
        let rows = stmt.query_map([], |row| {
            let lookup_key: String = row.get(0)?;
            let ticker: Option<String> = row.get(1)?;
            let cusip: Option<String> = row.get(2)?;
            let first_trade_str: Option<String> = row.get(3)?;
            let source: String = row.get(4)?;
            let checked_str: String = row.get(5)?;
            let first_trade_date = first_trade_str
                .as_deref()
                .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
            let checked_at = DateTime::parse_from_rfc3339(&checked_str)
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            Ok(CachedIssuerIpo {
                lookup_key,
                ticker,
                cusip,
                first_trade_date,
                source,
                checked_at,
            })
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let entry = row?;
            if let Some(ref t) = entry.ticker {
                out.entry(t.to_ascii_uppercase())
                    .or_insert_with(|| entry.clone());
            }
            if let Some(ref c) = entry.cusip {
                out.entry(c.to_ascii_uppercase())
                    .or_insert_with(|| entry.clone());
            }
            out.insert(entry.lookup_key.to_ascii_uppercase(), entry);
        }
        Ok(out)
    }

    /// Returns multi-quarter 13F history across all enabled tracked funds' synced filings.
    pub fn list_cusip_earliest_13f_periods(&self) -> Result<Cusip13fHistory, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT h.cusip, MIN(f.period_of_report), MAX(f.period_of_report)
             FROM fund_13f_holdings h
             JOIN fund_13f_filings f ON f.id = h.filing_id
             JOIN tracked_funds tf ON tf.id = f.fund_id
             WHERE tf.enabled = 1
             GROUP BY h.cusip",
        )?;
        let rows = stmt.query_map([], |row| {
            let cusip: String = row.get(0)?;
            let earliest_str: String = row.get(1)?;
            let latest_str: String = row.get(2)?;
            Ok((cusip, earliest_str, latest_str))
        })?;
        let mut earliest_by_cusip = HashMap::new();
        let mut latest_by_cusip = HashMap::new();
        for row in rows {
            let (cusip, earliest_str, latest_str) = row?;
            let key = cusip.to_ascii_uppercase();
            if let Ok(d) = NaiveDate::parse_from_str(&earliest_str, "%Y-%m-%d") {
                earliest_by_cusip.insert(key.clone(), d);
            }
            if let Ok(d) = NaiveDate::parse_from_str(&latest_str, "%Y-%m-%d") {
                latest_by_cusip.insert(key, d);
            }
        }

        let (distinct_qtrs, latest_str): (i64, Option<String>) = self.conn.query_row(
            "SELECT COUNT(DISTINCT f.period_of_report), MAX(f.period_of_report)
             FROM fund_13f_filings f
             JOIN tracked_funds tf ON tf.id = f.fund_id
             WHERE tf.enabled = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let latest_period = latest_str
            .as_deref()
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());

        Ok(Cusip13fHistory {
            earliest_by_cusip,
            latest_by_cusip,
            distinct_quarters: distinct_qtrs.max(0) as usize,
            latest_period,
        })
    }

    /// Loads earliest cached daily price date per uppercase symbol from `daily_price_meta`.
    pub fn list_earliest_daily_price_dates(
        &self,
    ) -> Result<HashMap<String, NaiveDate>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT symbol, earliest_date FROM daily_price_meta")?;
        let rows = stmt.query_map([], |row| {
            let sym: String = row.get(0)?;
            let date_str: String = row.get(1)?;
            Ok((sym, date_str))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (sym, date_str) = row?;
            if let Ok(d) = NaiveDate::parse_from_str(&date_str, "%Y-%m-%d") {
                out.insert(sym.to_ascii_uppercase(), d);
            }
        }
        Ok(out)
    }
}

fn map_tracked_fund_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TrackedFund> {
    let id_str: String = row.get(0)?;
    let cik: String = row.get(1)?;
    let name: String = row.get(2)?;
    let short_name: String = row.get(3)?;
    let cat_str: String = row.get(4)?;
    let enabled_i: i64 = row.get(5)?;
    let created_str: String = row.get(6)?;

    let id = id_str.parse::<TrackedFundId>().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let category = cat_str.parse::<FundCategory>().unwrap_or_default();
    let created_at = DateTime::parse_from_rfc3339(&created_str)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
        })?;

    Ok(TrackedFund {
        id,
        cik,
        name,
        short_name,
        category,
        enabled: enabled_i != 0,
        created_at,
    })
}

fn map_filing_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Fund13fFiling> {
    let id_str: String = row.get(0)?;
    let fund_id_str: String = row.get(1)?;
    let accession_number: String = row.get(2)?;
    let period_str: String = row.get(3)?;
    let filing_date_str: String = row.get(4)?;
    let is_amend_i: i64 = row.get(5)?;
    let amend_type_opt: Option<String> = row.get(6)?;
    let total_val_str: Option<String> = row.get(7)?;
    let synced_str: String = row.get(8)?;

    let id = id_str.parse::<FundFilingId>().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let fund_id = fund_id_str.parse::<TrackedFundId>().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let period_of_report = NaiveDate::parse_from_str(&period_str, "%Y-%m-%d").map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let filing_date = NaiveDate::parse_from_str(&filing_date_str, "%Y-%m-%d").map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let amendment_type = amend_type_opt.and_then(|s| s.parse::<AmendmentType>().ok());
    let total_value_usd =
        parse_required_decimal(total_val_str, "total_value_usd").map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(e))
        })?;
    let synced_at = DateTime::parse_from_rfc3339(&synced_str)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(8, rusqlite::types::Type::Text, Box::new(e))
        })?;

    Ok(Fund13fFiling {
        id,
        fund_id,
        accession_number,
        period_of_report,
        filing_date,
        is_amendment: is_amend_i != 0,
        amendment_type,
        total_value_usd,
        synced_at,
    })
}

fn map_holding_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Fund13fHolding> {
    let filing_id_str: String = row.get(0)?;
    let cusip: String = row.get(1)?;
    let put_call_str: String = row.get(2)?;
    let issuer_name: String = row.get(3)?;
    let title_of_class: String = row.get(4)?;
    let shares_str: Option<String> = row.get(5)?;
    let value_str: Option<String> = row.get(6)?;
    let asset_id_opt: Option<String> = row.get(7)?;

    let filing_id = filing_id_str.parse::<FundFilingId>().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let put_call = put_call_str.parse::<PutCall>().unwrap_or(PutCall::Equity);
    let shares = parse_required_decimal(shares_str, "shares").map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let value_usd = parse_required_decimal(value_str, "value_usd").map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let asset_id = asset_id_opt
        .map(|s| s.parse::<AssetId>().map_err(invalid))
        .transpose()
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(e))
        })?;

    Ok(Fund13fHolding {
        filing_id,
        cusip,
        put_call,
        issuer_name,
        title_of_class,
        shares,
        value_usd,
        asset_id,
    })
}

fn map_cusip_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CusipTickerMapping> {
    let cusip: String = row.get(0)?;
    let ticker: Option<String> = row.get(1)?;
    let exchange: Option<String> = row.get(2)?;
    let figi: Option<String> = row.get(3)?;
    let name: Option<String> = row.get(4)?;
    let source: String = row.get(5)?;
    let updated_str: String = row.get(6)?;

    let updated_at = DateTime::parse_from_rfc3339(&updated_str)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
        })?;

    Ok(CusipTickerMapping {
        cusip,
        ticker,
        exchange,
        figi,
        name,
        source,
        updated_at,
    })
}
