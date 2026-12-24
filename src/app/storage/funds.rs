use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use rust_decimal::Decimal;

use super::{
    StorageError, Store, col_bool, col_date, col_dec, col_dt, col_opt_parse, col_parse,
    fmt_opt_date,
};
use crate::domain::funds::{
    AmendmentType, CusipTickerMapping, Fund13fFiling, Fund13fHolding, FundCategory, PutCall,
    TrackedFund, normalize_cusip,
};
use crate::domain::research::{CachedIssuerIpo, normalize_sec_cik};
use crate::ids::{AssetId, FundFilingId, TrackedFundId};
use crate::research_data::Fetched13fFiling;

#[derive(Debug, Default)]
pub struct Cusip13fHistory {
    pub earliest_by_cusip: HashMap<String, NaiveDate>,
    pub latest_by_cusip: HashMap<String, NaiveDate>,
    pub distinct_quarters: usize,
    pub latest_period: Option<NaiveDate>,
}

const FUND_COLS: &str = "id, cik, name, short_name, category, enabled, created_at";
const FILING_COLS: &str = "id, fund_id, accession_number, period_of_report, filing_date, is_amendment, amendment_type, total_value_usd, synced_at";
const HOLDING_COLS: &str =
    "filing_id, cusip, put_call, issuer_name, title_of_class, shares, value_usd, asset_id";

impl Store {
    pub fn list_tracked_funds(&self) -> Result<Vec<TrackedFund>, StorageError> {
        self.query_all(&format!("SELECT {FUND_COLS} FROM tracked_funds ORDER BY enabled DESC, short_name ASC, name ASC"), [], map_tracked_fund_row)
    }

    pub fn get_tracked_fund(&self, id: TrackedFundId) -> Result<Option<TrackedFund>, StorageError> {
        self.query_opt(
            &format!("SELECT {FUND_COLS} FROM tracked_funds WHERE id = ?1"),
            params![id.to_string()],
            map_tracked_fund_row,
        )
    }

    pub fn get_tracked_fund_by_cik(&self, cik: &str) -> Result<Option<TrackedFund>, StorageError> {
        let norm = normalize_sec_cik(cik).map_err(StorageError::InvalidData)?;
        self.query_opt(
            &format!("SELECT {FUND_COLS} FROM tracked_funds WHERE cik = ?1"),
            params![norm],
            map_tracked_fund_row,
        )
    }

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
        let q = trimmed.to_ascii_lowercase();
        if let Some(exact) = funds
            .iter()
            .find(|f| f.short_name.to_ascii_lowercase() == q || f.name.to_ascii_lowercase() == q)
        {
            return Ok(vec![exact.clone()]);
        }
        Ok(funds
            .into_iter()
            .filter(|f| {
                f.short_name.to_ascii_lowercase().contains(&q)
                    || f.name.to_ascii_lowercase().contains(&q)
            })
            .collect())
    }

    pub fn find_tracked_fund(&self, query: &str) -> Result<Option<TrackedFund>, StorageError> {
        Ok(self.find_tracked_funds_matching(query)?.into_iter().next())
    }

    pub fn create_tracked_fund(&self, fund: &TrackedFund) -> Result<(), StorageError> {
        let cik = normalize_sec_cik(&fund.cik).map_err(StorageError::InvalidData)?;
        self.conn.execute(
            "INSERT INTO tracked_funds (id, cik, name, short_name, category, enabled, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![fund.id.to_string(), cik, fund.name.trim(), fund.short_name.trim(), fund.category.as_str(), i64::from(fund.enabled), fund.created_at.to_rfc3339()],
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
            fund.name = v.trim().into();
        }
        if let Some(v) = short_name {
            fund.short_name = v.trim().into();
        }
        if let Some(v) = category {
            fund.category = v;
        }
        if let Some(v) = enabled {
            fund.enabled = v;
        }
        self.conn.execute(
            "UPDATE tracked_funds SET name = ?2, short_name = ?3, category = ?4, enabled = ?5 WHERE id = ?1",
            params![fund.id.to_string(), fund.name, fund.short_name, fund.category.as_str(), i64::from(fund.enabled)],
        )?;
        Ok(Some(fund))
    }

    pub fn delete_tracked_fund(&self, id: TrackedFundId) -> Result<bool, StorageError> {
        self.delete_by_key("tracked_funds", "id", &id.to_string())
    }

    pub fn save_fund_13f_filings(
        &self,
        fund_id: TrackedFundId,
        fetched: &[Fetched13fFiling],
        cusip_map: &HashMap<String, CusipTickerMapping>,
        ticker_to_asset: &HashMap<String, AssetId>,
    ) -> Result<usize, StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let (now, fund_id_str) = (Utc::now().to_rfc3339(), fund_id.to_string());
        let mut saved = 0_usize;

        for filing in fetched {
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
                            *issuer = h.issuer_name.trim().into();
                        }
                        if title.is_empty() && !h.title_of_class.trim().is_empty() {
                            *title = h.title_of_class.trim().into();
                        }
                    })
                    .or_insert_with(|| {
                        (
                            h.issuer_name.trim().into(),
                            h.title_of_class.trim().into(),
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
                    |r| r.get(0),
                )
                .optional()?;

            let (p_str, f_str, amend_i, amend_t) = (
                filing.period_of_report.format("%Y-%m-%d").to_string(),
                filing.filing_date.format("%Y-%m-%d").to_string(),
                i64::from(filing.is_amendment),
                filing.amendment_type.map(AmendmentType::as_str),
            );
            let filing_id_str = match existing_id {
                Some(id) => {
                    tx.execute(
                        "UPDATE fund_13f_filings SET period_of_report = ?2, filing_date = ?3, is_amendment = ?4, amendment_type = ?5, total_value_usd = ?6, synced_at = ?7 WHERE id = ?1",
                        params![&id, p_str, f_str, amend_i, amend_t, total_value.to_string(), &now],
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
                        "INSERT INTO fund_13f_filings (id, fund_id, accession_number, period_of_report, filing_date, is_amendment, amendment_type, total_value_usd, synced_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                        params![&id, &fund_id_str, &filing.accession_number, p_str, f_str, amend_i, amend_t, total_value.to_string(), &now],
                    )?;
                    id
                }
            };

            let mut stmt = tx.prepare(
                "INSERT INTO fund_13f_holdings (filing_id, cusip, put_call, issuer_name, title_of_class, shares, value_usd, asset_id) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            )?;
            for ((cusip, put_call), (issuer, title, shares, val)) in aggregated {
                let asset_id = cusip_map
                    .get(&cusip)
                    .and_then(|m| m.ticker.as_ref())
                    .and_then(|t| ticker_to_asset.get(&t.to_ascii_uppercase()))
                    .map(ToString::to_string);
                stmt.execute(params![
                    &filing_id_str,
                    &cusip,
                    put_call.as_str(),
                    &issuer,
                    &title,
                    shares.to_string(),
                    val.to_string(),
                    asset_id
                ])?;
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
        let sql = format!(
            "SELECT {FILING_COLS} FROM fund_13f_filings WHERE fund_id = ?1 ORDER BY period_of_report DESC, filing_date DESC, accession_number DESC"
        );
        self.query_all(&sql, params![fund_id.to_string()], map_filing_row)
    }

    pub fn list_all_fund_13f_filings(&self) -> Result<Vec<Fund13fFiling>, StorageError> {
        let sql = format!(
            "SELECT {FILING_COLS} FROM fund_13f_filings ORDER BY fund_id ASC, period_of_report DESC, filing_date DESC, accession_number DESC"
        );
        self.query_all(&sql, [], map_filing_row)
    }

    pub fn list_fund_13f_holdings(
        &self,
        filing_id: FundFilingId,
    ) -> Result<Vec<Fund13fHolding>, StorageError> {
        let sql = format!(
            "SELECT {HOLDING_COLS} FROM fund_13f_holdings WHERE filing_id = ?1 ORDER BY cusip ASC, put_call ASC"
        );
        self.query_all(&sql, params![filing_id.to_string()], map_holding_row)
    }

    pub fn list_fund_13f_holdings_for_filings(
        &self,
        filing_ids: &[FundFilingId],
    ) -> Result<HashMap<FundFilingId, Vec<Fund13fHolding>>, StorageError> {
        let mut map: HashMap<FundFilingId, Vec<Fund13fHolding>> = HashMap::new();
        for chunk in filing_ids.chunks(400) {
            let ph: String = (1..=chunk.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT {HOLDING_COLS} FROM fund_13f_holdings WHERE filing_id IN ({ph}) ORDER BY filing_id ASC, cusip ASC, put_call ASC"
            );
            let id_strs: Vec<String> = chunk.iter().map(ToString::to_string).collect();
            for h in self.query_all(
                &sql,
                rusqlite::params_from_iter(id_strs.iter()),
                map_holding_row,
            )? {
                map.entry(h.filing_id).or_default().push(h);
            }
        }
        Ok(map)
    }

    pub fn list_all_cusip_mappings(
        &self,
    ) -> Result<HashMap<String, CusipTickerMapping>, StorageError> {
        Ok(self.query_all("SELECT cusip, ticker, exchange, figi, name, source, updated_at FROM cusip_ticker_map", [], map_cusip_row)?.into_iter().map(|m| (m.cusip.clone(), m)).collect())
    }

    pub fn upsert_cusip_mappings(
        &self,
        mappings: &[CusipTickerMapping],
        preserve_manual: bool,
    ) -> Result<usize, StorageError> {
        if mappings.is_empty() {
            return Ok(0);
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let suffix = if preserve_manual {
            " WHERE cusip_ticker_map.source != 'manual'"
        } else {
            ""
        };
        let sql = format!(
            "INSERT INTO cusip_ticker_map (cusip, ticker, exchange, figi, name, source, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(cusip) DO UPDATE SET ticker = excluded.ticker, exchange = excluded.exchange, figi = excluded.figi,
             name = excluded.name, source = excluded.source, updated_at = excluded.updated_at{suffix}"
        );
        let mut count = 0_usize;
        {
            let mut stmt = tx.prepare(&sql)?;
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
                    m.updated_at.to_rfc3339()
                ])?;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn relink_fund_holding_assets(&self) -> Result<usize, StorageError> {
        Ok(self.conn.execute(
            "UPDATE fund_13f_holdings SET asset_id = (
                 SELECT a.id FROM cusip_ticker_map m JOIN assets a ON UPPER(a.ticker) = UPPER(m.ticker)
                 WHERE m.cusip = fund_13f_holdings.cusip AND m.ticker IS NOT NULL
                 ORDER BY CASE
                     WHEN m.exchange IS NOT NULL AND UPPER(a.exchange) = UPPER(m.exchange) THEN 0
                     WHEN UPPER(a.exchange) IN ('NASDAQ', 'NYSE', 'AMEX', 'NYSE ARCA', 'BATS', 'US') THEN 1
                     ELSE 2 END, a.id ASC LIMIT 1
             ) WHERE asset_id IS NOT NULL OR cusip IN (SELECT cusip FROM cusip_ticker_map WHERE ticker IS NOT NULL)",
            [],
        )?)
    }

    pub fn upsert_issuer_ipo_cache(&self, entry: &CachedIssuerIpo) -> Result<(), StorageError> {
        let key = entry.lookup_key.trim().to_ascii_uppercase();
        if key.is_empty() {
            return Ok(());
        }
        let norm_opt = |o: Option<&str>| {
            o.map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| !s.is_empty())
        };
        self.conn.execute(
            "INSERT INTO issuer_ipo_cache (lookup_key, ticker, cusip, first_trade_date, source, checked_at) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(lookup_key) DO UPDATE SET
                ticker = COALESCE(excluded.ticker, issuer_ipo_cache.ticker),
                cusip = COALESCE(excluded.cusip, issuer_ipo_cache.cusip),
                first_trade_date = COALESCE(excluded.first_trade_date, issuer_ipo_cache.first_trade_date),
                source = excluded.source, checked_at = excluded.checked_at",
            params![key, norm_opt(entry.ticker.as_deref()), norm_opt(entry.cusip.as_deref()), fmt_opt_date(entry.first_trade_date), entry.source, entry.checked_at.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn list_issuer_ipo_cache(&self) -> Result<HashMap<String, CachedIssuerIpo>, StorageError> {
        let rows = self.query_all("SELECT lookup_key, ticker, cusip, first_trade_date, source, checked_at FROM issuer_ipo_cache", [], |r| {
            let first_s: Option<String> = r.get(3)?;
            let checked_s: String = r.get(5)?;
            Ok(CachedIssuerIpo {
                lookup_key: r.get(0)?, ticker: r.get(1)?, cusip: r.get(2)?,
                first_trade_date: first_s.as_deref().and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()),
                source: r.get(4)?,
                checked_at: DateTime::parse_from_rfc3339(&checked_s).map(|dt| dt.with_timezone(&Utc)).unwrap_or_else(|_| Utc::now()),
            })
        })?;
        let mut out = HashMap::new();
        for entry in rows {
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

    pub fn list_cusip_earliest_13f_periods(&self) -> Result<Cusip13fHistory, StorageError> {
        let rows = self.query_all(
            "SELECT h.cusip, MIN(f.period_of_report), MAX(f.period_of_report)
             FROM fund_13f_holdings h JOIN fund_13f_filings f ON f.id = h.filing_id JOIN tracked_funds tf ON tf.id = f.fund_id
             WHERE tf.enabled = 1 GROUP BY h.cusip",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
        )?;
        let (mut earliest_by_cusip, mut latest_by_cusip) = (HashMap::new(), HashMap::new());
        for (cusip, es, ls) in rows {
            let k = cusip.to_ascii_uppercase();
            if let Ok(d) = NaiveDate::parse_from_str(&es, "%Y-%m-%d") {
                earliest_by_cusip.insert(k.clone(), d);
            }
            if let Ok(d) = NaiveDate::parse_from_str(&ls, "%Y-%m-%d") {
                latest_by_cusip.insert(k, d);
            }
        }
        let (distinct_qtrs, latest_str): (i64, Option<String>) = self.conn.query_row(
            "SELECT COUNT(DISTINCT f.period_of_report), MAX(f.period_of_report) FROM fund_13f_filings f JOIN tracked_funds tf ON tf.id = f.fund_id WHERE tf.enabled = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Cusip13fHistory {
            earliest_by_cusip,
            latest_by_cusip,
            distinct_quarters: distinct_qtrs.max(0) as usize,
            latest_period: latest_str
                .as_deref()
                .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()),
        })
    }

    pub fn list_earliest_daily_price_dates(
        &self,
    ) -> Result<HashMap<String, NaiveDate>, StorageError> {
        let rows = self.query_all(
            "SELECT symbol, earliest_date FROM daily_price_meta",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        Ok(rows
            .into_iter()
            .filter_map(|(s, ds)| {
                NaiveDate::parse_from_str(&ds, "%Y-%m-%d")
                    .ok()
                    .map(|d| (s.to_ascii_uppercase(), d))
            })
            .collect())
    }
}

fn map_tracked_fund_row(r: &Row<'_>) -> Result<TrackedFund, StorageError> {
    let cat_str: String = r.get(4)?;
    Ok(TrackedFund {
        id: col_parse(r, 0)?,
        cik: r.get(1)?,
        name: r.get(2)?,
        short_name: r.get(3)?,
        category: cat_str.parse().unwrap_or_default(),
        enabled: col_bool(r, 5)?,
        created_at: col_dt(r, 6)?,
    })
}

fn map_filing_row(r: &Row<'_>) -> Result<Fund13fFiling, StorageError> {
    let amend_opt: Option<String> = r.get(6)?;
    Ok(Fund13fFiling {
        id: col_parse(r, 0)?,
        fund_id: col_parse(r, 1)?,
        accession_number: r.get(2)?,
        period_of_report: col_date(r, 3)?,
        filing_date: col_date(r, 4)?,
        is_amendment: col_bool(r, 5)?,
        amendment_type: amend_opt.and_then(|s| s.parse().ok()),
        total_value_usd: col_dec(r, 7, "total_value_usd")?,
        synced_at: col_dt(r, 8)?,
    })
}

fn map_holding_row(r: &Row<'_>) -> Result<Fund13fHolding, StorageError> {
    let pc_str: String = r.get(2)?;
    Ok(Fund13fHolding {
        filing_id: col_parse(r, 0)?,
        cusip: r.get(1)?,
        put_call: pc_str.parse().unwrap_or(PutCall::Equity),
        issuer_name: r.get(3)?,
        title_of_class: r.get(4)?,
        shares: col_dec(r, 5, "shares")?,
        value_usd: col_dec(r, 6, "value_usd")?,
        asset_id: col_opt_parse(r, 7)?,
    })
}

fn map_cusip_row(r: &Row<'_>) -> Result<CusipTickerMapping, StorageError> {
    Ok(CusipTickerMapping {
        cusip: r.get(0)?,
        ticker: r.get(1)?,
        exchange: r.get(2)?,
        figi: r.get(3)?,
        name: r.get(4)?,
        source: r.get(5)?,
        updated_at: col_dt(r, 6)?,
    })
}
