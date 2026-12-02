use std::str::FromStr;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Row, params};
use rust_decimal::Decimal;

use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::portfolio::Portfolio;
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::{AssetId, PortfolioId, TransactionId};

use super::{
    DEFAULT_PORTFOLIO_NAME, StorageError, Store, invalid, parse_optional_decimal,
    parse_required_decimal,
};

impl Store {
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

    pub(super) fn read_asset_row(row: &Row<'_>) -> rusqlite::Result<Result<Asset, StorageError>> {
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
}
