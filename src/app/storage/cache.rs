use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, params};
use rust_decimal::Decimal;

use crate::domain::asset::Asset;
use crate::ids::AssetId;
use crate::market_data::{AssetFundamentals, Candle, QuoteSummary};

use super::{CachedCandles, CachedPrice, DailyPriceMeta, StorageError, Store, invalid};

impl Store {
    // ---- Price Cache ----

    pub fn upsert_cached_price(
        &self,
        symbol: &str,
        price: Decimal,
        as_of: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        self.conn.execute(
            "INSERT INTO price_cache (symbol, price, as_of)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(symbol) DO UPDATE SET
                price = excluded.price,
                as_of = excluded.as_of",
            params![normalized, price.to_string(), as_of.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_cached_price(&self, symbol: &str) -> Result<Option<CachedPrice>, StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        self.conn
            .query_row(
                "SELECT symbol, price, as_of FROM price_cache WHERE symbol = ?1",
                params![normalized],
                |row| {
                    let sym: String = row.get(0)?;
                    let price_str: String = row.get(1)?;
                    let as_of_str: String = row.get(2)?;
                    Ok((|| {
                        let price = Decimal::from_str(&price_str).map_err(invalid)?;
                        let as_of = DateTime::parse_from_rfc3339(&as_of_str)
                            .map_err(invalid)?
                            .with_timezone(&Utc);
                        Ok(CachedPrice {
                            symbol: sym,
                            price,
                            as_of,
                        })
                    })())
                },
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_cached_quote(
        &self,
        symbol: &str,
        quote: &QuoteSummary,
    ) -> Result<(), StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        let json = serde_json::to_string(quote).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO price_cache (symbol, price, as_of, quote_json)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(symbol) DO UPDATE SET
                price = excluded.price,
                as_of = excluded.as_of,
                quote_json = excluded.quote_json",
            params![
                normalized,
                quote.price.to_string(),
                quote.as_of.to_rfc3339(),
                json,
            ],
        )?;
        Ok(())
    }

    pub fn get_cached_quote(&self, symbol: &str) -> Result<Option<QuoteSummary>, StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        self.conn
            .query_row(
                "SELECT symbol, price, as_of, quote_json FROM price_cache WHERE symbol = ?1",
                params![normalized],
                |row| {
                    let sym: String = row.get(0)?;
                    let price_str: String = row.get(1)?;
                    let as_of_str: String = row.get(2)?;
                    let quote_json: Option<String> = row.get(3)?;
                    Ok((|| {
                        if let Some(raw) = quote_json {
                            let parsed: QuoteSummary =
                                serde_json::from_str(&raw).map_err(invalid)?;
                            return Ok(parsed);
                        }
                        let price = Decimal::from_str(&price_str).map_err(invalid)?;
                        let as_of = DateTime::parse_from_rfc3339(&as_of_str)
                            .map_err(invalid)?
                            .with_timezone(&Utc);
                        Ok(QuoteSummary::from_price(sym, price, as_of))
                    })())
                },
            )
            .optional()?
            .transpose()
    }

    // ---- Candle Cache ----

    pub fn upsert_cached_candles(
        &self,
        symbol: &str,
        range_key: &str,
        candles: &[Candle],
        as_of: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        let json = serde_json::to_string(candles).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO candle_cache (symbol, range_key, candles_json, as_of)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(symbol, range_key) DO UPDATE SET
                candles_json = excluded.candles_json,
                as_of = excluded.as_of",
            params![normalized, range_key, json, as_of.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_cached_candles(
        &self,
        symbol: &str,
        range_key: &str,
    ) -> Result<Option<CachedCandles>, StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        self.conn
            .query_row(
                "SELECT candles_json, as_of FROM candle_cache WHERE symbol = ?1 AND range_key = ?2",
                params![normalized, range_key],
                |row| {
                    let json: String = row.get(0)?;
                    let as_of_str: String = row.get(1)?;
                    Ok((|| {
                        let candles: Vec<Candle> = serde_json::from_str(&json).map_err(invalid)?;
                        let as_of = DateTime::parse_from_rfc3339(&as_of_str)
                            .map_err(invalid)?
                            .with_timezone(&Utc);
                        Ok(CachedCandles { candles, as_of })
                    })())
                },
            )
            .optional()?
            .transpose()
    }

    // ---- Fundamentals Cache ----

    pub fn upsert_cached_fundamentals(
        &self,
        symbol: &str,
        fundamentals: &AssetFundamentals,
    ) -> Result<(), StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        let json = serde_json::to_string(fundamentals).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO fundamentals_cache (symbol, fundamentals_json, as_of)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(symbol) DO UPDATE SET
                fundamentals_json = excluded.fundamentals_json,
                as_of = excluded.as_of",
            params![normalized, json, fundamentals.as_of.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_cached_fundamentals(
        &self,
        symbol: &str,
    ) -> Result<Option<AssetFundamentals>, StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        self.conn
            .query_row(
                "SELECT fundamentals_json FROM fundamentals_cache WHERE symbol = ?1",
                params![normalized],
                |row| {
                    let json: String = row.get(0)?;
                    Ok(serde_json::from_str::<AssetFundamentals>(&json).map_err(invalid))
                },
            )
            .optional()?
            .transpose()
    }

    // ---- Watchlist ----

    pub fn list_watchlist(&self) -> Result<Vec<Asset>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.ticker, a.exchange, a.name, a.currency, a.asset_type,
                    a.yahoo_symbol, a.isin, a.sector, a.industry, a.country
             FROM watchlist_items w
             JOIN assets a ON a.id = w.asset_id
             ORDER BY w.position, w.added_at",
        )?;
        let rows = stmt.query_map([], Self::read_asset_row)?;
        rows.map(|row| row?).collect()
    }

    pub fn add_to_watchlist(&self, asset_id: AssetId) -> Result<(), StorageError> {
        let next_pos: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM watchlist_items",
            [],
            |row| row.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO watchlist_items (asset_id, position, added_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(asset_id) DO NOTHING",
            params![asset_id.to_string(), next_pos, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn remove_from_watchlist(&self, asset_id: AssetId) -> Result<bool, StorageError> {
        let deleted = self.conn.execute(
            "DELETE FROM watchlist_items WHERE asset_id = ?1",
            params![asset_id.to_string()],
        )?;
        Ok(deleted > 0)
    }

    // ---- Daily Historical Price & FX Cache ----

    pub fn upsert_daily_prices(
        &self,
        symbol: &str,
        prices: &BTreeMap<NaiveDate, Decimal>,
        covered_start: NaiveDate,
        covered_end: NaiveDate,
        as_of: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO daily_price_cache (symbol, date, close)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(symbol, date) DO UPDATE SET
                    close = excluded.close",
            )?;
            for (date, close) in prices {
                stmt.execute(params![normalized, date.to_string(), close.to_string()])?;
            }
        }
        tx.execute(
            "INSERT INTO daily_price_meta (symbol, earliest_date, latest_date, as_of)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(symbol) DO UPDATE SET
                earliest_date = MIN(daily_price_meta.earliest_date, excluded.earliest_date),
                latest_date = MAX(daily_price_meta.latest_date, excluded.latest_date),
                as_of = excluded.as_of",
            params![
                normalized,
                covered_start.to_string(),
                covered_end.to_string(),
                as_of.to_rfc3339(),
            ],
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
        let normalized = symbol.trim().to_ascii_uppercase();
        let mut stmt = self.conn.prepare(
            "SELECT date, close
             FROM daily_price_cache
             WHERE symbol = ?1 AND date >= ?2 AND date <= ?3
             ORDER BY date",
        )?;
        let rows = stmt.query_map(
            params![normalized, start.to_string(), end.to_string()],
            |row| {
                let date_str: String = row.get(0)?;
                let close_str: String = row.get(1)?;
                Ok((|| {
                    let date = NaiveDate::from_str(&date_str).map_err(invalid)?;
                    let close = Decimal::from_str(&close_str).map_err(invalid)?;
                    Ok((date, close))
                })())
            },
        )?;
        rows.map(|r| r?).collect()
    }

    pub fn get_daily_price_meta(
        &self,
        symbol: &str,
    ) -> Result<Option<DailyPriceMeta>, StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        self.conn
            .query_row(
                "SELECT symbol, earliest_date, latest_date, as_of
                 FROM daily_price_meta
                 WHERE symbol = ?1",
                params![normalized],
                |row| {
                    let sym: String = row.get(0)?;
                    let earliest_str: String = row.get(1)?;
                    let latest_str: String = row.get(2)?;
                    let as_of_str: String = row.get(3)?;
                    Ok((|| {
                        let earliest_date = NaiveDate::from_str(&earliest_str).map_err(invalid)?;
                        let latest_date = NaiveDate::from_str(&latest_str).map_err(invalid)?;
                        let as_of = DateTime::parse_from_rfc3339(&as_of_str)
                            .map_err(invalid)?
                            .with_timezone(&Utc);
                        Ok(DailyPriceMeta {
                            symbol: sym,
                            earliest_date,
                            latest_date,
                            as_of,
                        })
                    })())
                },
            )
            .optional()?
            .transpose()
    }
}
