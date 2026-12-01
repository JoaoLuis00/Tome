//! Unified SQLite persistence layer with versioned migrations.
//!
//! Decimals and dates are stored as `TEXT` to preserve `rust_decimal` precision
//! and ISO-8601 ordering through round trips.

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

fn invalid(e: impl std::fmt::Display) -> StorageError {
    StorageError::InvalidData(e.to_string())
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
        let version: i64 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;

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
        let (kind, quantity, price) = match *tx.transaction_type() {
            TransactionType::Buy { quantity, price } => ("buy", quantity, price),
            TransactionType::Sell { quantity, price } => ("sell", quantity, price),
        };

        self.conn.execute(
            "INSERT INTO transactions (id, portfolio_id, asset_id, date, kind, quantity, price, notes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                portfolio_id = excluded.portfolio_id,
                asset_id = excluded.asset_id,
                date = excluded.date,
                kind = excluded.kind,
                quantity = excluded.quantity,
                price = excluded.price,
                notes = excluded.notes",
            params![
                tx.id().to_string(),
                tx.portfolio_id().to_string(),
                tx.asset_id().to_string(),
                tx.date().to_string(),
                kind,
                quantity.to_string(),
                price.to_string(),
                tx.notes(),
            ],
        )?;
        Ok(())
    }

    pub fn get_transaction(&self, id: TransactionId) -> Result<Option<Transaction>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, portfolio_id, asset_id, date, kind, quantity, price, notes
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
            "SELECT id, portfolio_id, asset_id, date, kind, quantity, price, notes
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
        let notes: Option<String> = row.get(7)?;

        Ok((|| {
            let id = TransactionId::from_str(&id_str).map_err(invalid)?;
            let portfolio_id = PortfolioId::from_str(&portfolio_id_str).map_err(invalid)?;
            let asset_id = AssetId::from_str(&asset_id_str).map_err(invalid)?;
            let date = NaiveDate::from_str(&date_str).map_err(invalid)?;

            let transaction_type =
                match kind.as_str() {
                    "buy" => {
                        let qty =
                            Decimal::from_str(quantity_str.as_deref().ok_or_else(|| {
                                StorageError::InvalidData("missing quantity".into())
                            })?)
                            .map_err(invalid)?;
                        let price =
                            Decimal::from_str(price_str.as_deref().ok_or_else(|| {
                                StorageError::InvalidData("missing price".into())
                            })?)
                            .map_err(invalid)?;
                        TransactionType::buy(qty, price).map_err(invalid)?
                    }
                    "sell" => {
                        let qty =
                            Decimal::from_str(quantity_str.as_deref().ok_or_else(|| {
                                StorageError::InvalidData("missing quantity".into())
                            })?)
                            .map_err(invalid)?;
                        let price =
                            Decimal::from_str(price_str.as_deref().ok_or_else(|| {
                                StorageError::InvalidData("missing price".into())
                            })?)
                            .map_err(invalid)?;
                        TransactionType::sell(qty, price).map_err(invalid)?
                    }
                    other => {
                        return Err(StorageError::InvalidData(format!("unknown kind: {other}")));
                    }
                };

            Ok(Transaction::from_stored(
                id,
                portfolio_id,
                asset_id,
                date,
                transaction_type,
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
        assert_eq!(store.find_assets_by_ticker("vwce").unwrap(), vec![asset]);
    }

    #[test]
    fn duplicate_ticker_and_exchange_is_rejected_by_unique_constraint() {
        let store = store();
        store.upsert_asset(&apple()).unwrap();
        let duplicate = apple();

        assert!(store.upsert_asset(&duplicate).is_err());
    }

    #[test]
    fn transactions_round_trip_and_filter_by_portfolio_and_asset() {
        let store = store();
        let p1 = store.get_or_create_default_portfolio().unwrap();
        let p2 = Portfolio::with_base_currency("Euro", Currency::Eur);
        store.upsert_portfolio(&p2).unwrap();

        let a1 = apple();
        let a2 = vwce();
        store.upsert_asset(&a1).unwrap();
        store.upsert_asset(&a2).unwrap();

        let later = Transaction::new(
            p1.id(),
            a1.id(),
            NaiveDate::from_ymd_opt(2024, 3, 20).unwrap(),
            TransactionType::sell(dec!(2), dec!(180)).unwrap(),
            Some("trim".to_string()),
        )
        .unwrap();
        let earlier = Transaction::new(
            p1.id(),
            a1.id(),
            NaiveDate::from_ymd_opt(2024, 1, 10).unwrap(),
            TransactionType::buy(dec!(10), dec!(150)).unwrap(),
            None,
        )
        .unwrap();
        let other_portfolio = Transaction::new(
            p2.id(),
            a2.id(),
            NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
            TransactionType::buy(dec!(5), dec!(110)).unwrap(),
            None,
        )
        .unwrap();

        store.upsert_transaction(&later).unwrap();
        store.upsert_transaction(&earlier).unwrap();
        store.upsert_transaction(&other_portfolio).unwrap();

        assert_eq!(
            store.list_transactions(Some(p1.id()), None).unwrap(),
            vec![earlier.clone(), later.clone()]
        );
        assert_eq!(
            store.list_transactions(None, Some(a2.id())).unwrap(),
            vec![other_portfolio]
        );
        assert_eq!(store.get_transaction(earlier.id()).unwrap(), Some(earlier));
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

        let t2 = Utc::now();
        store
            .upsert_cached_price("VWCE.DE", dec!(125.00), t2)
            .unwrap();
        let updated = store.get_cached_price("VWCE.DE").unwrap().unwrap();
        assert_eq!(updated.price, dec!(125.00));
    }
}
