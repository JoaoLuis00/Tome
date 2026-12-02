use rusqlite::Connection;

use super::StorageError;

pub(super) fn migrate(conn: &Connection) -> Result<(), StorageError> {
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
