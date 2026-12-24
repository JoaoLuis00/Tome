use rusqlite::{Row, params};
use rust_decimal::Decimal;

use crate::domain::asset::{Asset, Ticker};
use crate::domain::portfolio::Portfolio;
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::{AssetId, PortfolioId, TransactionId};

use super::{
    DEFAULT_PORTFOLIO_NAME, StorageError, Store, col_date, col_dec, col_opt_dec, col_parse, invalid,
};

const ASSET_COLS: &str = "id, ticker, exchange, name, currency, asset_type, yahoo_symbol, isin, sector, industry, country";
const TX_COLS: &str = "id, portfolio_id, asset_id, date, kind, quantity, price, fee, amount, tax, split_ratio, fx_rate, notes";

impl Store {
    pub fn upsert_portfolio(&self, portfolio: &Portfolio) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO portfolios (id, name, base_currency) VALUES (?1,?2,?3)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, base_currency = excluded.base_currency",
            params![portfolio.id().to_string(), portfolio.name(), portfolio.base_currency().code()],
        )?;
        Ok(())
    }

    pub fn get_portfolio(&self, id: PortfolioId) -> Result<Option<Portfolio>, StorageError> {
        self.query_opt(
            "SELECT id, name, base_currency FROM portfolios WHERE id = ?1",
            params![id.to_string()],
            Self::read_portfolio_row,
        )
    }

    pub fn find_portfolio_by_name(&self, name: &str) -> Result<Option<Portfolio>, StorageError> {
        self.query_opt(
            "SELECT id, name, base_currency FROM portfolios WHERE name = ?1",
            params![name],
            Self::read_portfolio_row,
        )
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
        self.query_all(
            "SELECT id, name, base_currency FROM portfolios ORDER BY name",
            [],
            Self::read_portfolio_row,
        )
    }

    pub fn delete_portfolio(&self, id: PortfolioId) -> Result<(), StorageError> {
        self.delete_by_key("portfolios", "id", &id.to_string())?;
        Ok(())
    }

    fn read_portfolio_row(r: &Row<'_>) -> Result<Portfolio, StorageError> {
        Ok(Portfolio::from_stored(
            col_parse(r, 0)?,
            r.get(1)?,
            col_parse(r, 2)?,
        ))
    }

    pub fn upsert_asset(&self, asset: &Asset) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO assets (id, ticker, exchange, name, currency, asset_type, yahoo_symbol, isin, sector, industry, country)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(id) DO UPDATE SET ticker = excluded.ticker, exchange = excluded.exchange, name = excluded.name,
                currency = excluded.currency, asset_type = excluded.asset_type, yahoo_symbol = excluded.yahoo_symbol,
                isin = excluded.isin, sector = excluded.sector, industry = excluded.industry, country = excluded.country",
            params![
                asset.id().to_string(), asset.ticker().as_str(), asset.exchange(), asset.name(), asset.currency().code(),
                asset.asset_type().label(), asset.yahoo_symbol(), asset.isin(), asset.sector(), asset.industry(), asset.country(),
            ],
        )?;
        Ok(())
    }

    pub fn get_asset(&self, id: AssetId) -> Result<Option<Asset>, StorageError> {
        self.query_opt(
            &format!("SELECT {ASSET_COLS} FROM assets WHERE id = ?1"),
            params![id.to_string()],
            Self::read_asset_row,
        )
    }

    pub fn find_assets_by_ticker(&self, ticker: &str) -> Result<Vec<Asset>, StorageError> {
        let normalized = Ticker::new(ticker);
        self.query_all(
            &format!("SELECT {ASSET_COLS} FROM assets WHERE ticker = ?1 ORDER BY exchange"),
            params![normalized.as_str()],
            Self::read_asset_row,
        )
    }

    pub fn find_asset_by_ticker_exchange(
        &self,
        ticker: &str,
        exchange: &str,
    ) -> Result<Option<Asset>, StorageError> {
        let normalized_ticker = Ticker::new(ticker);
        self.query_opt(
            &format!("SELECT {ASSET_COLS} FROM assets WHERE ticker = ?1 AND exchange = ?2"),
            params![
                normalized_ticker.as_str(),
                exchange.trim().to_ascii_uppercase()
            ],
            Self::read_asset_row,
        )
    }

    pub fn find_asset_by_yahoo_symbol(&self, symbol: &str) -> Result<Option<Asset>, StorageError> {
        self.query_opt(
            &format!("SELECT {ASSET_COLS} FROM assets WHERE yahoo_symbol = ?1"),
            params![symbol.trim().to_ascii_uppercase()],
            Self::read_asset_row,
        )
    }

    pub fn list_assets(&self) -> Result<Vec<Asset>, StorageError> {
        self.query_all(
            &format!("SELECT {ASSET_COLS} FROM assets ORDER BY ticker, exchange"),
            [],
            Self::read_asset_row,
        )
    }

    pub fn delete_asset(&self, id: AssetId) -> Result<(), StorageError> {
        self.delete_by_key("assets", "id", &id.to_string())?;
        Ok(())
    }

    pub(super) fn read_asset_row(r: &Row<'_>) -> Result<Asset, StorageError> {
        Ok(Asset::from_stored(
            col_parse(r, 0)?,
            Ticker::new(r.get::<_, String>(1)?),
            r.get(3)?,
            r.get(2)?,
            col_parse(r, 4)?,
            col_parse(r, 5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            r.get(9)?,
            r.get(10)?,
        ))
    }

    pub fn upsert_transaction(&self, tx: &Transaction) -> Result<(), StorageError> {
        let (kind, qty, price, fee, amt, tax, ratio) = match *tx.transaction_type() {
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
            "INSERT INTO transactions (id, portfolio_id, asset_id, date, kind, quantity, price, fee, amount, tax, split_ratio, fx_rate, notes)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(id) DO UPDATE SET portfolio_id = excluded.portfolio_id, asset_id = excluded.asset_id,
                date = excluded.date, kind = excluded.kind, quantity = excluded.quantity, price = excluded.price,
                fee = excluded.fee, amount = excluded.amount, tax = excluded.tax, split_ratio = excluded.split_ratio,
                fx_rate = excluded.fx_rate, notes = excluded.notes",
            params![
                tx.id().to_string(), tx.portfolio_id().to_string(), tx.asset_id().to_string(), tx.date().to_string(),
                kind, qty, price, fee, amt, tax, ratio, tx.fx_rate().map(|r| r.to_string()), tx.notes(),
            ],
        )?;
        Ok(())
    }

    pub fn get_transaction(&self, id: TransactionId) -> Result<Option<Transaction>, StorageError> {
        self.query_opt(
            &format!("SELECT {TX_COLS} FROM transactions WHERE id = ?1"),
            params![id.to_string()],
            Self::read_transaction_row,
        )
    }

    pub fn list_transactions(
        &self,
        portfolio_id: Option<PortfolioId>,
        asset_id: Option<AssetId>,
    ) -> Result<Vec<Transaction>, StorageError> {
        self.query_all(
            &format!("SELECT {TX_COLS} FROM transactions WHERE (?1 IS NULL OR portfolio_id = ?1) AND (?2 IS NULL OR asset_id = ?2) ORDER BY date, id"),
            params![portfolio_id.map(|id| id.to_string()), asset_id.map(|id| id.to_string())],
            Self::read_transaction_row,
        )
    }

    pub fn delete_transaction(&self, id: TransactionId) -> Result<(), StorageError> {
        self.delete_by_key("transactions", "id", &id.to_string())?;
        Ok(())
    }

    fn read_transaction_row(r: &Row<'_>) -> Result<Transaction, StorageError> {
        let kind: String = r.get(4)?;
        let tx_type = match kind.as_str() {
            "buy" => TransactionType::buy_with_fee(
                col_dec(r, 5, "quantity")?,
                col_dec(r, 6, "price")?,
                col_opt_dec(r, 7)?.unwrap_or(Decimal::ZERO),
            )
            .map_err(invalid)?,
            "sell" => TransactionType::sell_with_fee(
                col_dec(r, 5, "quantity")?,
                col_dec(r, 6, "price")?,
                col_opt_dec(r, 7)?.unwrap_or(Decimal::ZERO),
            )
            .map_err(invalid)?,
            "dividend" => TransactionType::dividend(
                col_dec(r, 8, "amount")?,
                col_opt_dec(r, 9)?.unwrap_or(Decimal::ZERO),
            )
            .map_err(invalid)?,
            "split" => TransactionType::split(col_dec(r, 10, "split_ratio")?).map_err(invalid)?,
            other => return Err(StorageError::InvalidData(format!("unknown kind: {other}"))),
        };
        Ok(Transaction::from_stored(
            col_parse(r, 0)?,
            col_parse(r, 1)?,
            col_parse(r, 2)?,
            col_date(r, 3)?,
            tx_type,
            col_opt_dec(r, 11)?,
            r.get(12)?,
        ))
    }
}
