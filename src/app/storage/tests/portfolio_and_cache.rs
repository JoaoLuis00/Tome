use super::{Store, apple, d, sample_asset, store, vwce};
use crate::domain::asset::Currency;
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::{AssetFundamentals, Candle, QuoteSummary};
use chrono::Utc;
use rust_decimal::dec;
use std::collections::BTreeMap;

#[test]
fn default_portfolio_is_created_once_with_usd() {
    let store = store();
    let first = store.get_or_create_default_portfolio().unwrap();
    assert_eq!(
        (&first, first.name(), first.base_currency()),
        (
            &store.get_or_create_default_portfolio().unwrap(),
            "Default",
            Currency::Usd
        )
    );
}

#[test]
fn assets_round_trip_with_yahoo_symbol_and_isin() {
    let store = store();
    let asset = vwce().with_classification(Some("Broad Market".into()), None, Some("IE".into()));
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
    let (p, a) = (store.get_or_create_default_portfolio().unwrap(), vwce());
    store.upsert_asset(&a).unwrap();
    let txs = vec![
        Transaction::new(
            p.id(),
            a.id(),
            d(2024, 1, 10),
            TransactionType::buy_with_fee(dec!(10), dec!(100), dec!(2.50)).unwrap(),
            Some("initial".into()),
        )
        .unwrap()
        .with_fx_rate(dec!(1.09))
        .unwrap(),
        Transaction::new(
            p.id(),
            a.id(),
            d(2024, 2, 15),
            TransactionType::dividend(dec!(25.00), dec!(3.75)).unwrap(),
            None,
        )
        .unwrap()
        .with_fx_rate(dec!(1.08))
        .unwrap(),
        Transaction::new(
            p.id(),
            a.id(),
            d(2024, 3, 1),
            TransactionType::split(dec!(4)).unwrap(),
            None,
        )
        .unwrap(),
        Transaction::new(
            p.id(),
            a.id(),
            d(2024, 4, 20),
            TransactionType::sell_with_fee(dec!(5), dec!(30), dec!(1.00)).unwrap(),
            Some("trim".into()),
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
    let (p, a) = (store.get_or_create_default_portfolio().unwrap(), apple());
    store.upsert_asset(&a).unwrap();
    let tx = Transaction::new(
        p.id(),
        a.id(),
        d(2024, 1, 1),
        TransactionType::buy(dec!(1), dec!(100)).unwrap(),
        None,
    )
    .unwrap();
    store.upsert_transaction(&tx).unwrap();
    assert!(store.delete_asset(a.id()).is_err());
}

#[test]
fn price_cache_upserts_and_reads_back() {
    let (store, t1) = (store(), Utc::now());
    store
        .upsert_cached_price("vwce.de", dec!(123.45), t1)
        .unwrap();
    let c = store.get_cached_price("VWCE.DE").unwrap().unwrap();
    assert_eq!(
        (c.symbol.as_str(), c.price, c.as_of),
        ("VWCE.DE", dec!(123.45), t1)
    );
}

#[test]
fn quote_candle_cache_and_watchlist_round_trip() {
    let (store, a, v, t) = (store(), apple(), vwce(), Utc::now());
    store.upsert_asset(&a).unwrap();
    store.upsert_asset(&v).unwrap();

    store
        .upsert_cached_quote(
            "AAPL",
            &QuoteSummary::from_price("AAPL", dec!(228.45), t).with_previous_close(dec!(225)),
        )
        .unwrap();
    let rq = store.get_cached_quote("aapl").unwrap().unwrap();
    assert_eq!(
        (rq.price, rq.day_change, rq.day_change_pct),
        (dec!(228.45), Some(dec!(3.45)), Some(dec!(1.53)))
    );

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
    let rc = store.get_cached_candles("AAPL", "1y").unwrap().unwrap();
    assert_eq!((&rc.candles, rc.as_of), (&candles, t));

    let mut fund = AssetFundamentals::empty("AAPL", t);
    fund.market_cap = Some(3_450_000_000_000);
    fund.trailing_pe = Some(dec!(34.12));
    fund.forward_pe = Some(dec!(28.50));
    store.upsert_cached_fundamentals("aapl", &fund).unwrap();
    assert_eq!(
        store.get_cached_fundamentals("AAPL").unwrap().unwrap(),
        fund
    );

    for id in [a.id(), v.id(), a.id()] {
        store.add_to_watchlist(id).unwrap();
    }
    assert_eq!(store.list_watchlist().unwrap(), vec![a.clone(), v.clone()]);
    assert!(
        store.remove_from_watchlist(a.id()).unwrap()
            && !store.remove_from_watchlist(a.id()).unwrap()
    );
    assert_eq!(store.list_watchlist().unwrap(), vec![v]);
}

#[test]
fn daily_price_cache_widens_meta_range_and_filters_by_date() {
    let store = store();
    let (d1, d2, d3, d4, t1) = (
        d(2024, 6, 3),
        d(2024, 6, 4),
        d(2024, 6, 10),
        d(2024, 6, 11),
        Utc::now(),
    );
    let t2 = t1 + chrono::Duration::minutes(5);
    store
        .upsert_daily_prices(
            "aapl",
            &BTreeMap::from([(d1, dec!(190.5)), (d2, dec!(192.0))]),
            d1,
            d2,
            t1,
        )
        .unwrap();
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
    assert_eq!(
        (
            meta.symbol.as_str(),
            meta.earliest_date,
            meta.latest_date,
            meta.as_of
        ),
        ("AAPL", d1, d4, t2)
    );
    assert_eq!(
        store.get_daily_prices("AAPL", d2, d3).unwrap(),
        BTreeMap::from([(d2, dec!(192.0)), (d3, dec!(195.25))])
    );
}

#[test]
fn migration_v5_to_v6_preserves_existing_watchlist_items() {
    use rusqlite::{Connection, params};
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE portfolios (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, base_currency TEXT NOT NULL);
         CREATE TABLE assets (id TEXT PRIMARY KEY, ticker TEXT NOT NULL, exchange TEXT NOT NULL, name TEXT NOT NULL,
             currency TEXT NOT NULL, asset_type TEXT NOT NULL, yahoo_symbol TEXT, isin TEXT, sector TEXT, industry TEXT, country TEXT, UNIQUE(ticker, exchange));
         CREATE TABLE watchlist_items (asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE, position INTEGER NOT NULL DEFAULT 0, added_at TEXT NOT NULL);
         PRAGMA user_version = 5;",
    ).unwrap();
    let asset = sample_asset("VKTX", "NASDAQ");
    conn.execute("INSERT INTO assets (id, ticker, exchange, name, currency, asset_type) VALUES (?1,'VKTX','NASDAQ','Viking Therapeutics','USD','stock')", params![asset.id().to_string()]).unwrap();
    conn.execute("INSERT INTO watchlist_items (asset_id, position, added_at) VALUES (?1,3,'2026-01-01T00:00:00+00:00')", params![asset.id().to_string()]).unwrap();

    super::migrations::migrate(&conn).unwrap();
    let store = Store { conn };
    let watchlists = store.list_watchlists().unwrap();
    assert_eq!(
        (watchlists.len(), watchlists[0].name.as_str()),
        (1, "Watchlist")
    );
    let members = store.list_watchlist_members(watchlists[0].id).unwrap();
    assert_eq!((members.len(), members[0].id()), (1, asset.id()));
    let legacy_exists: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='watchlist_items'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(legacy_exists, 0);
}
