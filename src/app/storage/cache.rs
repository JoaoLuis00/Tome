use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{params, params_from_iter};
use rust_decimal::Decimal;

use crate::domain::asset::Asset;
use crate::ids::AssetId;
use crate::market_data::{AssetFundamentals, Candle, QuoteSummary};

use super::{
    CachedCandles, CachedPrice, DailyPriceMeta, StorageError, Store, col_date, col_dt, col_json,
    invalid, to_json,
};

fn norm_sym(s: &str) -> String {
    s.trim().to_ascii_uppercase()
}

fn quote_from_cols(
    sym: String,
    price_s: &str,
    as_of_s: &str,
    qj: Option<&str>,
) -> Result<QuoteSummary, StorageError> {
    if let Some(raw) = qj {
        return super::from_json(raw);
    }
    Ok(QuoteSummary::from_price(
        sym,
        Decimal::from_str(price_s).map_err(invalid)?,
        super::parse_dt(as_of_s)?,
    ))
}

fn dedup_syms(symbols: &[String]) -> Vec<String> {
    let mut v: Vec<String> = symbols
        .iter()
        .map(|s| norm_sym(s))
        .filter(|s| !s.is_empty())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

impl Store {
    pub fn upsert_cached_price(
        &self,
        symbol: &str,
        price: Decimal,
        as_of: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO price_cache (symbol, price, as_of) VALUES (?1,?2,?3)
             ON CONFLICT(symbol) DO UPDATE SET price = excluded.price, as_of = excluded.as_of",
            params![norm_sym(symbol), price.to_string(), as_of.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_cached_price(&self, symbol: &str) -> Result<Option<CachedPrice>, StorageError> {
        self.query_opt(
            "SELECT symbol, price, as_of FROM price_cache WHERE symbol = ?1",
            params![norm_sym(symbol)],
            |r| {
                Ok(CachedPrice {
                    symbol: r.get(0)?,
                    price: Decimal::from_str(&r.get::<_, String>(1)?).map_err(invalid)?,
                    as_of: col_dt(r, 2)?,
                })
            },
        )
    }

    pub fn upsert_cached_quote(
        &self,
        symbol: &str,
        quote: &QuoteSummary,
    ) -> Result<(), StorageError> {
        let normalized = norm_sym(symbol);
        self.conn.execute(
            "INSERT INTO price_cache (symbol, price, as_of, quote_json) VALUES (?1,?2,?3,?4)
             ON CONFLICT(symbol) DO UPDATE SET price = excluded.price, as_of = excluded.as_of, quote_json = excluded.quote_json",
            params![normalized, quote.price.to_string(), quote.as_of.to_rfc3339(), to_json(quote)?],
        )?;
        if let Some(first_trade) = quote.first_trade_date {
            let _ = self.upsert_issuer_ipo_cache(&crate::domain::research::CachedIssuerIpo {
                lookup_key: normalized.clone(),
                ticker: Some(normalized),
                cusip: None,
                first_trade_date: Some(first_trade),
                source: "market_first_trade".into(),
                checked_at: quote.as_of,
            });
        }
        Ok(())
    }

    pub fn get_cached_quote(&self, symbol: &str) -> Result<Option<QuoteSummary>, StorageError> {
        self.query_opt(
            "SELECT symbol, price, as_of, quote_json FROM price_cache WHERE symbol = ?1",
            params![norm_sym(symbol)],
            |r| {
                quote_from_cols(
                    r.get(0)?,
                    &r.get::<_, String>(1)?,
                    &r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?.as_deref(),
                )
            },
        )
    }

    pub fn list_cached_quotes_by_symbols(
        &self,
        symbols: &[String],
    ) -> Result<HashMap<String, QuoteSummary>, StorageError> {
        let normalized = dedup_syms(symbols);
        let mut out = HashMap::with_capacity(normalized.len());
        for chunk in normalized.chunks(500) {
            let ph = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT symbol, price, as_of, quote_json FROM price_cache WHERE symbol IN ({ph})"
            );
            for (sym, q) in self.query_all(&sql, params_from_iter(chunk.iter()), |r| {
                let s: String = r.get(0)?;
                let q = quote_from_cols(
                    s.clone(),
                    &r.get::<_, String>(1)?,
                    &r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?.as_deref(),
                )?;
                Ok((s, q))
            })? {
                out.insert(sym, q);
            }
        }
        Ok(out)
    }

    pub fn upsert_cached_candles(
        &self,
        symbol: &str,
        range_key: &str,
        candles: &[Candle],
        as_of: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO candle_cache (symbol, range_key, candles_json, as_of) VALUES (?1,?2,?3,?4)
             ON CONFLICT(symbol, range_key) DO UPDATE SET candles_json = excluded.candles_json, as_of = excluded.as_of",
            params![norm_sym(symbol), range_key, to_json(candles)?, as_of.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_cached_candles(
        &self,
        symbol: &str,
        range_key: &str,
    ) -> Result<Option<CachedCandles>, StorageError> {
        self.query_opt(
            "SELECT candles_json, as_of FROM candle_cache WHERE symbol = ?1 AND range_key = ?2",
            params![norm_sym(symbol), range_key],
            |r| {
                Ok(CachedCandles {
                    candles: col_json(r, 0)?,
                    as_of: col_dt(r, 1)?,
                })
            },
        )
    }

    pub fn upsert_cached_fundamentals(
        &self,
        symbol: &str,
        fundamentals: &AssetFundamentals,
    ) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO fundamentals_cache (symbol, fundamentals_json, as_of) VALUES (?1,?2,?3)
             ON CONFLICT(symbol) DO UPDATE SET fundamentals_json = excluded.fundamentals_json, as_of = excluded.as_of",
            params![norm_sym(symbol), to_json(fundamentals)?, fundamentals.as_of.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_cached_fundamentals(
        &self,
        symbol: &str,
    ) -> Result<Option<AssetFundamentals>, StorageError> {
        self.query_opt(
            "SELECT fundamentals_json FROM fundamentals_cache WHERE symbol = ?1",
            params![norm_sym(symbol)],
            |r| col_json(r, 0),
        )
    }

    pub fn list_cached_fundamentals_by_symbols(
        &self,
        symbols: &[String],
    ) -> Result<HashMap<String, AssetFundamentals>, StorageError> {
        let normalized = dedup_syms(symbols);
        let mut out = HashMap::with_capacity(normalized.len());
        for chunk in normalized.chunks(500) {
            let ph = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT symbol, fundamentals_json FROM fundamentals_cache WHERE symbol IN ({ph})"
            );
            for (sym, f) in self.query_all(&sql, params_from_iter(chunk.iter()), |r| {
                Ok((r.get::<_, String>(0)?, col_json(r, 1)?))
            })? {
                out.insert(sym, f);
            }
        }
        Ok(out)
    }

    pub fn list_watchlist(&self) -> Result<Vec<Asset>, StorageError> {
        let wl = self.get_or_create_default_watchlist()?;
        self.list_watchlist_members(wl.id)
    }

    pub fn add_to_watchlist(&self, asset_id: AssetId) -> Result<(), StorageError> {
        let wl = self.get_or_create_default_watchlist()?;
        self.add_watchlist_member(wl.id, asset_id)
    }

    pub fn remove_from_watchlist(&self, asset_id: AssetId) -> Result<bool, StorageError> {
        let wl = self.get_or_create_default_watchlist()?;
        self.remove_watchlist_member(wl.id, asset_id)
    }

    pub fn upsert_daily_prices(
        &self,
        symbol: &str,
        prices: &BTreeMap<NaiveDate, Decimal>,
        covered_start: NaiveDate,
        covered_end: NaiveDate,
        as_of: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let normalized = norm_sym(symbol);
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare("INSERT INTO daily_price_cache (symbol, date, close) VALUES (?1,?2,?3) ON CONFLICT(symbol, date) DO UPDATE SET close = excluded.close")?;
            for (date, close) in prices {
                stmt.execute(params![normalized, date.to_string(), close.to_string()])?;
            }
        }
        tx.execute(
            "INSERT INTO daily_price_meta (symbol, earliest_date, latest_date, as_of) VALUES (?1,?2,?3,?4)
             ON CONFLICT(symbol) DO UPDATE SET earliest_date = MIN(daily_price_meta.earliest_date, excluded.earliest_date),
                latest_date = MAX(daily_price_meta.latest_date, excluded.latest_date), as_of = excluded.as_of",
            params![normalized, covered_start.to_string(), covered_end.to_string(), as_of.to_rfc3339()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_daily_prices(
        &self,
        symbol: &str,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<BTreeMap<NaiveDate, Decimal>, StorageError> {
        let rows = self.query_all(
            "SELECT date, close FROM daily_price_cache WHERE symbol = ?1 AND date >= ?2 AND date <= ?3 ORDER BY date",
            params![norm_sym(symbol), start.to_string(), end.to_string()],
            |r| Ok((col_date(r, 0)?, Decimal::from_str(&r.get::<_, String>(1)?).map_err(invalid)?)),
        )?;
        Ok(rows.into_iter().collect())
    }

    pub fn get_daily_price_meta(
        &self,
        symbol: &str,
    ) -> Result<Option<DailyPriceMeta>, StorageError> {
        self.query_opt(
            "SELECT symbol, earliest_date, latest_date, as_of FROM daily_price_meta WHERE symbol = ?1",
            params![norm_sym(symbol)],
            |r| Ok(DailyPriceMeta { symbol: r.get(0)?, earliest_date: col_date(r, 1)?, latest_date: col_date(r, 2)?, as_of: col_dt(r, 3)? }),
        )
    }
}
