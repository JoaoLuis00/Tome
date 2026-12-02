//! Unified SQLite persistence layer with versioned migrations.
//!
//! Decimals and dates are stored as `TEXT` to preserve `rust_decimal` precision
//! and ISO-8601 ordering through round trips.

use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::portfolio::Portfolio;
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::{AssetId, PortfolioId, TransactionId};
use crate::market_data::{AssetFundamentals, Candle, QuoteSummary};

const DEFAULT_PORTFOLIO_NAME: &str = "Default";

#[derive(Debug, Error)]
pub enum StorageError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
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
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        Self::migrate(&conn)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Self::migrate(&conn)?;
        Ok(Self { conn })
    }

    fn migrate(conn: &Connection) -> Result<(), StorageError> {
        let mut version: i64 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;

        if version < 1 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;

                CREATE TABLE portfolios (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    base_currency TEXT NOT NULL
                );

                CREATE TABLE assets (
                    id TEXT PRIMARY KEY,
                    ticker TEXT NOT NULL,
                    exchange TEXT NOT NULL,
                    name TEXT NOT NULL,
                    currency TEXT NOT NULL,
                    asset_type TEXT NOT NULL,
                    yahoo_symbol TEXT,
                    isin TEXT,
                    sector TEXT,
                    industry TEXT,
                    country TEXT,
                    UNIQUE(ticker, exchange)
                );

                CREATE TABLE transactions (
                    id TEXT PRIMARY KEY,
                    portfolio_id TEXT NOT NULL REFERENCES portfolios(id) ON DELETE CASCADE,
                    asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE RESTRICT,
                    date TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    quantity TEXT,
                    price TEXT,
                    notes TEXT
                );

                CREATE INDEX idx_transactions_portfolio_order
                    ON transactions(portfolio_id, date, id);
                CREATE INDEX idx_transactions_asset
                    ON transactions(asset_id);

                CREATE TABLE price_cache (
                    symbol TEXT PRIMARY KEY,
                    price TEXT NOT NULL,
                    as_of TEXT NOT NULL
                );

                PRAGMA user_version = 1;
                COMMIT;",
            )?;
            version = 1;
        }

        if version < 2 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;

                ALTER TABLE transactions ADD COLUMN fee TEXT;
                ALTER TABLE transactions ADD COLUMN amount TEXT;
                ALTER TABLE transactions ADD COLUMN tax TEXT;
                ALTER TABLE transactions ADD COLUMN split_ratio TEXT;
                ALTER TABLE transactions ADD COLUMN fx_rate TEXT;

                PRAGMA user_version = 2;
                COMMIT;",
            )?;
            version = 2;
        }

        if version < 3 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;

                ALTER TABLE price_cache ADD COLUMN quote_json TEXT;

                CREATE TABLE candle_cache (
                    symbol TEXT NOT NULL,
                    range_key TEXT NOT NULL,
                    candles_json TEXT NOT NULL,
                    as_of TEXT NOT NULL,
                    PRIMARY KEY (symbol, range_key)
                );

                CREATE TABLE watchlist_items (
                    asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
                    position INTEGER NOT NULL DEFAULT 0,
                    added_at TEXT NOT NULL
                );

                PRAGMA user_version = 3;
                COMMIT;",
            )?;
            version = 3;
        }

        if version < 4 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;

                CREATE TABLE fundamentals_cache (
                    symbol TEXT PRIMARY KEY,
                    fundamentals_json TEXT NOT NULL,
                    as_of TEXT NOT NULL
                );

                PRAGMA user_version = 4;
                COMMIT;",
            )?;
            version = 4;
        }

        if version < 5 {
            conn.execute_batch(
                "BEGIN IMMEDIATE;

                CREATE TABLE daily_price_cache (
                    symbol TEXT NOT NULL,
                    date TEXT NOT NULL,
                    close TEXT NOT NULL,
                    PRIMARY KEY (symbol, date)
                );

                CREATE TABLE daily_price_meta (
                    symbol TEXT PRIMARY KEY,
                    earliest_date TEXT NOT NULL,
                    latest_date TEXT NOT NULL,
                    as_of TEXT NOT NULL
                );

                PRAGMA user_version = 5;
                COMMIT;",
            )?;
        }

        Ok(())
    }

    // ---- Portfolios ----

    pub fn upsert_portfolio(&self, portfolio: &Portfolio) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO portfolios (id, name, base_currency)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                base_currency = excluded.base_currency",
            params![
                portfolio.id().to_string(),
                portfolio.name(),
                portfolio.base_currency().code(),
            ],
        )?;
        Ok(())
    }

    pub fn get_portfolio(&self, id: PortfolioId) -> Result<Option<Portfolio>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, name, base_currency FROM portfolios WHERE id = ?1",
                params![id.to_string()],
                Self::read_portfolio_row,
            )
            .optional()?
            .transpose()
    }

    pub fn find_portfolio_by_name(&self, name: &str) -> Result<Option<Portfolio>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, name, base_currency FROM portfolios WHERE name = ?1",
                params![name],
                Self::read_portfolio_row,
            )
            .optional()?
            .transpose()
    }

    pub fn get_or_create_default_portfolio(&self) -> Result<Portfolio, StorageError> {
        if let Some(existing) = self.find_portfolio_by_name(DEFAULT_PORTFOLIO_NAME)? {
            return Ok(existing);
        }
        let default = Portfolio::new(DEFAULT_PORTFOLIO_NAME);
        self.upsert_portfolio(&default)?;
        Ok(default)
    }

    pub fn list_portfolios(&self) -> Result<Vec<Portfolio>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, base_currency FROM portfolios ORDER BY name")?;
        let rows = stmt.query_map([], Self::read_portfolio_row)?;
        rows.map(|row| row?).collect()
    }

    pub fn delete_portfolio(&self, id: PortfolioId) -> Result<(), StorageError> {
        self.conn.execute(
            "DELETE FROM portfolios WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(())
    }

    fn read_portfolio_row(row: &Row<'_>) -> rusqlite::Result<Result<Portfolio, StorageError>> {
        let id_str: String = row.get(0)?;
        let name: String = row.get(1)?;
        let currency_str: String = row.get(2)?;

        Ok((|| {
            let id = PortfolioId::from_str(&id_str).map_err(invalid)?;
            let base_currency = Currency::from_str(&currency_str).map_err(invalid)?;
            Ok(Portfolio::from_stored(id, name, base_currency))
        })())
    }

    // ---- Assets ----

    pub fn upsert_asset(&self, asset: &Asset) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO assets (
                id, ticker, exchange, name, currency, asset_type,
                yahoo_symbol, isin, sector, industry, country
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                ticker = excluded.ticker,
                exchange = excluded.exchange,
                name = excluded.name,
                currency = excluded.currency,
                asset_type = excluded.asset_type,
                yahoo_symbol = excluded.yahoo_symbol,
                isin = excluded.isin,
                sector = excluded.sector,
                industry = excluded.industry,
                country = excluded.country",
            params![
                asset.id().to_string(),
                asset.ticker().as_str(),
                asset.exchange(),
                asset.name(),
                asset.currency().code(),
                asset.asset_type().label(),
                asset.yahoo_symbol(),
                asset.isin(),
                asset.sector(),
                asset.industry(),
                asset.country(),
            ],
        )?;
        Ok(())
    }

    pub fn get_asset(&self, id: AssetId) -> Result<Option<Asset>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, ticker, exchange, name, currency, asset_type,
                        yahoo_symbol, isin, sector, industry, country
                 FROM assets WHERE id = ?1",
                params![id.to_string()],
                Self::read_asset_row,
            )
            .optional()?
            .transpose()
    }

    pub fn find_assets_by_ticker(&self, ticker: &str) -> Result<Vec<Asset>, StorageError> {
        let normalized = Ticker::new(ticker);
        let mut stmt = self.conn.prepare(
            "SELECT id, ticker, exchange, name, currency, asset_type,
                    yahoo_symbol, isin, sector, industry, country
             FROM assets WHERE ticker = ?1 ORDER BY exchange",
        )?;
        let rows = stmt.query_map(params![normalized.as_str()], Self::read_asset_row)?;
        rows.map(|row| row?).collect()
    }

    pub fn find_asset_by_ticker_exchange(
        &self,
        ticker: &str,
        exchange: &str,
    ) -> Result<Option<Asset>, StorageError> {
        let normalized_ticker = Ticker::new(ticker);
        let normalized_exchange = exchange.trim().to_ascii_uppercase();
        self.conn
            .query_row(
                "SELECT id, ticker, exchange, name, currency, asset_type,
                        yahoo_symbol, isin, sector, industry, country
                 FROM assets WHERE ticker = ?1 AND exchange = ?2",
                params![normalized_ticker.as_str(), normalized_exchange],
                Self::read_asset_row,
            )
            .optional()?
            .transpose()
    }

    pub fn find_asset_by_yahoo_symbol(&self, symbol: &str) -> Result<Option<Asset>, StorageError> {
        let normalized = symbol.trim().to_ascii_uppercase();
        self.conn
            .query_row(
                "SELECT id, ticker, exchange, name, currency, asset_type,
                        yahoo_symbol, isin, sector, industry, country
                 FROM assets WHERE yahoo_symbol = ?1",
                params![normalized],
                Self::read_asset_row,
            )
            .optional()?
            .transpose()
    }

    pub fn list_assets(&self) -> Result<Vec<Asset>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, ticker, exchange, name, currency, asset_type,
                    yahoo_symbol, isin, sector, industry, country
             FROM assets ORDER BY ticker, exchange",
        )?;
        let rows = stmt.query_map([], Self::read_asset_row)?;
        rows.map(|row| row?).collect()
    }

    pub fn delete_asset(&self, id: AssetId) -> Result<(), StorageError> {
        self.conn
            .execute("DELETE FROM assets WHERE id = ?1", params![id.to_string()])?;
        Ok(())
    }

    fn read_asset_row(row: &Row<'_>) -> rusqlite::Result<Result<Asset, StorageError>> {
        let id_str: String = row.get(0)?;
        let ticker_str: String = row.get(1)?;
        let exchange: String = row.get(2)?;
        let name: String = row.get(3)?;
        let currency_str: String = row.get(4)?;
        let asset_type_str: String = row.get(5)?;
        let yahoo_symbol: Option<String> = row.get(6)?;
        let isin: Option<String> = row.get(7)?;
        let sector: Option<String> = row.get(8)?;
        let industry: Option<String> = row.get(9)?;
        let country: Option<String> = row.get(10)?;

        Ok((|| {
            let id = AssetId::from_str(&id_str).map_err(invalid)?;
            let currency = Currency::from_str(&currency_str).map_err(invalid)?;
            let asset_type = AssetType::from_str(&asset_type_str).map_err(invalid)?;
            Ok(Asset::from_stored(
                id,
                Ticker::new(ticker_str),
                name,
                exchange,
                currency,
                asset_type,
                yahoo_symbol,
                isin,
                sector,
                industry,
                country,
            ))
        })())
    }

    // ---- Transactions ----

    pub fn upsert_transaction(&self, tx: &Transaction) -> Result<(), StorageError> {
        let (kind, quantity, price, fee, amount, tax, split_ratio) = match *tx.transaction_type() {
            TransactionType::Buy {
                quantity,
                price,
                fee,
            } => (
                "buy",
                Some(quantity.to_string()),
                Some(price.to_string()),
                Some(fee.to_string()),
                None,
                None,
                None,
            ),
            TransactionType::Sell {
                quantity,
                price,
                fee,
            } => (
                "sell",
                Some(quantity.to_string()),
                Some(price.to_string()),
                Some(fee.to_string()),
                None,
                None,
                None,
            ),
            TransactionType::Dividend { amount, tax } => (
                "dividend",
                None,
                None,
                None,
                Some(amount.to_string()),
                Some(tax.to_string()),
                None,
            ),
            TransactionType::Split { ratio } => (
                "split",
                None,
                None,
                None,
                None,
                None,
                Some(ratio.to_string()),
            ),
        };

        self.conn.execute(
            "INSERT INTO transactions (
                id, portfolio_id, asset_id, date, kind,
                quantity, price, fee, amount, tax, split_ratio, fx_rate, notes
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET
                portfolio_id = excluded.portfolio_id,
                asset_id = excluded.asset_id,
                date = excluded.date,
                kind = excluded.kind,
                quantity = excluded.quantity,
                price = excluded.price,
                fee = excluded.fee,
                amount = excluded.amount,
                tax = excluded.tax,
                split_ratio = excluded.split_ratio,
                fx_rate = excluded.fx_rate,
                notes = excluded.notes",
            params![
                tx.id().to_string(),
                tx.portfolio_id().to_string(),
                tx.asset_id().to_string(),
                tx.date().to_string(),
                kind,
                quantity,
                price,
                fee,
                amount,
                tax,
                split_ratio,
                tx.fx_rate().map(|r| r.to_string()),
                tx.notes(),
            ],
        )?;
        Ok(())
    }

    pub fn get_transaction(&self, id: TransactionId) -> Result<Option<Transaction>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, portfolio_id, asset_id, date, kind,
                        quantity, price, fee, amount, tax, split_ratio, fx_rate, notes
                 FROM transactions WHERE id = ?1",
                params![id.to_string()],
                Self::read_transaction_row,
            )
            .optional()?
            .transpose()
    }

    /// Lists transactions in deterministic `(date, id)` replay order,
    /// optionally filtered by portfolio and/or asset.
    pub fn list_transactions(
        &self,
        portfolio_id: Option<PortfolioId>,
        asset_id: Option<AssetId>,
    ) -> Result<Vec<Transaction>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, portfolio_id, asset_id, date, kind,
                    quantity, price, fee, amount, tax, split_ratio, fx_rate, notes
             FROM transactions
             WHERE (?1 IS NULL OR portfolio_id = ?1)
               AND (?2 IS NULL OR asset_id = ?2)
             ORDER BY date, id",
        )?;
        let rows = stmt.query_map(
            params![
                portfolio_id.map(|id| id.to_string()),
                asset_id.map(|id| id.to_string()),
            ],
            Self::read_transaction_row,
        )?;
        rows.map(|row| row?).collect()
    }

    pub fn delete_transaction(&self, id: TransactionId) -> Result<(), StorageError> {
        self.conn.execute(
            "DELETE FROM transactions WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(())
    }

    fn read_transaction_row(row: &Row<'_>) -> rusqlite::Result<Result<Transaction, StorageError>> {
        let id_str: String = row.get(0)?;
        let portfolio_id_str: String = row.get(1)?;
        let asset_id_str: String = row.get(2)?;
        let date_str: String = row.get(3)?;
        let kind: String = row.get(4)?;
        let quantity_str: Option<String> = row.get(5)?;
        let price_str: Option<String> = row.get(6)?;
        let fee_str: Option<String> = row.get(7)?;
        let amount_str: Option<String> = row.get(8)?;
        let tax_str: Option<String> = row.get(9)?;
        let split_ratio_str: Option<String> = row.get(10)?;
        let fx_rate_str: Option<String> = row.get(11)?;
        let notes: Option<String> = row.get(12)?;

        Ok((|| {
            let id = TransactionId::from_str(&id_str).map_err(invalid)?;
            let portfolio_id = PortfolioId::from_str(&portfolio_id_str).map_err(invalid)?;
            let asset_id = AssetId::from_str(&asset_id_str).map_err(invalid)?;
            let date = NaiveDate::from_str(&date_str).map_err(invalid)?;
            let fx_rate = parse_optional_decimal(fx_rate_str)?;

            let transaction_type = match kind.as_str() {
                "buy" => {
                    let qty = parse_required_decimal(quantity_str, "quantity")?;
                    let price = parse_required_decimal(price_str, "price")?;
                    let fee = parse_optional_decimal(fee_str)?.unwrap_or(Decimal::ZERO);
                    TransactionType::buy_with_fee(qty, price, fee).map_err(invalid)?
                }
                "sell" => {
                    let qty = parse_required_decimal(quantity_str, "quantity")?;
                    let price = parse_required_decimal(price_str, "price")?;
                    let fee = parse_optional_decimal(fee_str)?.unwrap_or(Decimal::ZERO);
                    TransactionType::sell_with_fee(qty, price, fee).map_err(invalid)?
                }
                "dividend" => {
                    let amount = parse_required_decimal(amount_str, "amount")?;
                    let tax = parse_optional_decimal(tax_str)?.unwrap_or(Decimal::ZERO);
                    TransactionType::dividend(amount, tax).map_err(invalid)?
                }
                "split" => {
                    let ratio = parse_required_decimal(split_ratio_str, "split_ratio")?;
                    TransactionType::split(ratio).map_err(invalid)?
                }
                other => return Err(StorageError::InvalidData(format!("unknown kind: {other}"))),
            };

            Ok(Transaction::from_stored(
                id,
                portfolio_id,
                asset_id,
                date,
                transaction_type,
                fx_rate,
                notes,
            ))
        })())
    }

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

    pub fn get_daily_price_meta(&self, symbol: &str) -> Result<Option<DailyPriceMeta>, StorageError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::dec;

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn apple() -> Asset {
        Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        )
    }

    fn vwce() -> Asset {
        Asset::new(
            Ticker::new("VWCE"),
            "Vanguard FTSE All-World",
            "XETRA",
            Currency::Eur,
            AssetType::Etf,
        )
        .with_yahoo_symbol("VWCE.DE")
        .with_isin("IE00BK5BQT80")
    }

    #[test]
    fn default_portfolio_is_created_once_with_usd() {
        let store = store();
        let first = store.get_or_create_default_portfolio().unwrap();
        let second = store.get_or_create_default_portfolio().unwrap();

        assert_eq!(first, second);
        assert_eq!(first.name(), "Default");
        assert_eq!(first.base_currency(), Currency::Usd);
    }

    #[test]
    fn assets_round_trip_with_yahoo_symbol_and_isin() {
        let store = store();
        let asset = vwce().with_classification(
            Some("Broad Market".to_string()),
            None,
            Some("IE".to_string()),
        );

        store.upsert_asset(&asset).unwrap();

        assert_eq!(store.get_asset(asset.id()).unwrap(), Some(asset.clone()));
        assert_eq!(
            store.find_assets_by_ticker("vwce").unwrap(),
            vec![asset.clone()]
        );
        assert_eq!(
            store.find_asset_by_yahoo_symbol("vwce.de").unwrap(),
            Some(asset)
        );
    }

    #[test]
    fn duplicate_ticker_and_exchange_is_rejected_by_unique_constraint() {
        let store = store();
        store.upsert_asset(&apple()).unwrap();
        assert!(store.upsert_asset(&apple()).is_err());
    }

    #[test]
    fn all_transaction_variants_and_fx_rate_round_trip() {
        let store = store();
        let p = store.get_or_create_default_portfolio().unwrap();
        let a = vwce();
        store.upsert_asset(&a).unwrap();

        let txs = vec![
            Transaction::new(
                p.id(),
                a.id(),
                NaiveDate::from_ymd_opt(2024, 1, 10).unwrap(),
                TransactionType::buy_with_fee(dec!(10), dec!(100), dec!(2.50)).unwrap(),
                Some("initial".to_string()),
            )
            .unwrap()
            .with_fx_rate(dec!(1.09))
            .unwrap(),
            Transaction::new(
                p.id(),
                a.id(),
                NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
                TransactionType::dividend(dec!(25.00), dec!(3.75)).unwrap(),
                None,
            )
            .unwrap()
            .with_fx_rate(dec!(1.08))
            .unwrap(),
            Transaction::new(
                p.id(),
                a.id(),
                NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
                TransactionType::split(dec!(4)).unwrap(),
                None,
            )
            .unwrap(),
            Transaction::new(
                p.id(),
                a.id(),
                NaiveDate::from_ymd_opt(2024, 4, 20).unwrap(),
                TransactionType::sell_with_fee(dec!(5), dec!(30), dec!(1.00)).unwrap(),
                Some("trim".to_string()),
            )
            .unwrap()
            .with_fx_rate(dec!(1.07))
            .unwrap(),
        ];

        for tx in &txs {
            store.upsert_transaction(tx).unwrap();
        }

        assert_eq!(store.list_transactions(Some(p.id()), None).unwrap(), txs);
    }

    #[test]
    fn deleting_referenced_asset_is_blocked_by_foreign_key() {
        let store = store();
        let portfolio = store.get_or_create_default_portfolio().unwrap();
        let asset = apple();
        store.upsert_asset(&asset).unwrap();

        let tx = Transaction::new(
            portfolio.id(),
            asset.id(),
            NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            TransactionType::buy(dec!(1), dec!(100)).unwrap(),
            None,
        )
        .unwrap();
        store.upsert_transaction(&tx).unwrap();

        assert!(store.delete_asset(asset.id()).is_err());
    }

    #[test]
    fn price_cache_upserts_and_reads_back() {
        let store = store();
        let t1 = Utc::now();
        store
            .upsert_cached_price("vwce.de", dec!(123.45), t1)
            .unwrap();

        let cached = store.get_cached_price("VWCE.DE").unwrap().unwrap();
        assert_eq!(cached.symbol, "VWCE.DE");
        assert_eq!(cached.price, dec!(123.45));
        assert_eq!(cached.as_of, t1);
    }

    #[test]
    fn quote_candle_cache_and_watchlist_round_trip() {
        let store = store();
        let a = apple();
        let v = vwce();
        store.upsert_asset(&a).unwrap();
        store.upsert_asset(&v).unwrap();

        let t = Utc::now();
        let quote =
            QuoteSummary::from_price("AAPL", dec!(228.45), t).with_previous_close(dec!(225));
        store.upsert_cached_quote("AAPL", &quote).unwrap();
        let read_q = store.get_cached_quote("aapl").unwrap().unwrap();
        assert_eq!(read_q.price, dec!(228.45));
        assert_eq!(read_q.day_change, Some(dec!(3.45)));
        assert_eq!(read_q.day_change_pct, Some(dec!(1.53)));

        let candles = vec![Candle {
            timestamp: 1_700_000_000,
            open: dec!(220),
            high: dec!(230),
            low: dec!(219),
            close: dec!(228.45),
            volume: 1_000_000,
        }];
        store
            .upsert_cached_candles("AAPL", "1y", &candles, t)
            .unwrap();
        let read_c = store.get_cached_candles("AAPL", "1y").unwrap().unwrap();
        assert_eq!(read_c.candles, candles);
        assert_eq!(read_c.as_of, t);

        let mut fund = AssetFundamentals::empty("AAPL", t);
        fund.market_cap = Some(3_450_000_000_000);
        fund.trailing_pe = Some(dec!(34.12));
        fund.forward_pe = Some(dec!(28.50));
        store.upsert_cached_fundamentals("aapl", &fund).unwrap();
        let read_f = store.get_cached_fundamentals("AAPL").unwrap().unwrap();
        assert_eq!(read_f, fund);

        store.add_to_watchlist(a.id()).unwrap();
        store.add_to_watchlist(v.id()).unwrap();
        store.add_to_watchlist(a.id()).unwrap(); // idempotent
        assert_eq!(store.list_watchlist().unwrap(), vec![a.clone(), v.clone()]);

        assert!(store.remove_from_watchlist(a.id()).unwrap());
        assert!(!store.remove_from_watchlist(a.id()).unwrap());
        assert_eq!(store.list_watchlist().unwrap(), vec![v]);
    }

    #[test]
    fn daily_price_cache_widens_meta_range_and_filters_by_date() {
        let store = store();
        let d1 = NaiveDate::from_ymd_opt(2024, 6, 3).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2024, 6, 4).unwrap();
        let d3 = NaiveDate::from_ymd_opt(2024, 6, 10).unwrap();
        let d4 = NaiveDate::from_ymd_opt(2024, 6, 11).unwrap();
        let t1 = Utc::now();

        store
            .upsert_daily_prices(
                "aapl",
                &BTreeMap::from([(d1, dec!(190.5)), (d2, dec!(192.0))]),
                d1,
                d2,
                t1,
            )
            .unwrap();

        let t2 = t1 + chrono::Duration::minutes(5);
        store
            .upsert_daily_prices(
                "AAPL",
                &BTreeMap::from([(d3, dec!(195.25)), (d4, dec!(207.15))]),
                d3,
                d4,
                t2,
            )
            .unwrap();

        let meta = store.get_daily_price_meta("aapl").unwrap().unwrap();
        assert_eq!(meta.symbol, "AAPL");
        assert_eq!(meta.earliest_date, d1);
        assert_eq!(meta.latest_date, d4);
        assert_eq!(meta.as_of, t2);

        let subset = store.get_daily_prices("AAPL", d2, d3).unwrap();
        assert_eq!(
            subset,
            BTreeMap::from([(d2, dec!(192.0)), (d3, dec!(195.25))])
        );
    }
}
