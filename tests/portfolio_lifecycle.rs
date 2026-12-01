//! Integration tests exercising the public API end to end.

use std::collections::HashMap;

use chrono::{NaiveDate, Utc};
use rust_decimal::{Decimal, dec};
use sextant::{
    Asset, AssetId, AssetType, Currency, EngineError, MarketData, MarketDataProvider, MockProvider,
    PortfolioId, Store, Ticker, Transaction, TransactionError, TransactionType, generate_snapshot,
};

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, d).unwrap()
}

fn buy(
    portfolio: PortfolioId,
    asset: AssetId,
    d: u32,
    quantity: Decimal,
    price: Decimal,
) -> Transaction {
    Transaction::new(
        portfolio,
        asset,
        day(d),
        TransactionType::buy(quantity, price).unwrap(),
        None,
    )
    .unwrap()
}

fn sell(
    portfolio: PortfolioId,
    asset: AssetId,
    d: u32,
    quantity: Decimal,
    price: Decimal,
) -> Transaction {
    Transaction::new(
        portfolio,
        asset,
        day(d),
        TransactionType::sell(quantity, price).unwrap(),
        None,
    )
    .unwrap()
}

fn prices(entries: &[(AssetId, Decimal)]) -> HashMap<AssetId, MarketData> {
    entries
        .iter()
        .map(|(id, price)| (*id, MarketData::new(*id, *price, Utc::now())))
        .collect()
}

#[test]
fn full_portfolio_lifecycle_through_sqlite_store() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();

    let apple = Asset::new(
        Ticker::new("AAPL"),
        "Apple Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let vwce = Asset::new(
        Ticker::new("VWCE"),
        "Vanguard FTSE All-World",
        "XETRA",
        Currency::Eur,
        AssetType::Etf,
    )
    .with_yahoo_symbol("VWCE.DE");
    store.upsert_asset(&apple).unwrap();
    store.upsert_asset(&vwce).unwrap();

    // Insert out of chronological order to confirm SQLite + Engine ordering.
    store
        .upsert_transaction(&sell(portfolio.id(), apple.id(), 3, dec!(4), dec!(180)))
        .unwrap();
    store
        .upsert_transaction(&buy(portfolio.id(), apple.id(), 1, dec!(10), dec!(150)))
        .unwrap();
    store
        .upsert_transaction(&buy(portfolio.id(), vwce.id(), 2, dec!(20), dec!(100)))
        .unwrap();

    let history = store.list_transactions(Some(portfolio.id()), None).unwrap();
    let market = prices(&[(apple.id(), dec!(210)), (vwce.id(), dec!(110))]);
    let snapshot = generate_snapshot(&history, &market).unwrap();

    assert_eq!(snapshot.positions().len(), 2);
    assert_eq!(snapshot.total_cost_basis(), dec!(2900));
    assert_eq!(snapshot.total_market_value(), dec!(3460));
    assert_eq!(snapshot.total_realized_pnl(), dec!(120));
    assert_eq!(snapshot.total_unrealized_pnl(), dec!(560));
    assert_eq!(snapshot.total_pnl(), dec!(680));
}

#[test]
fn closing_a_position_keeps_its_realized_pnl_but_drops_its_holding() {
    let portfolio = PortfolioId::new();
    let apple = AssetId::new();
    let etf = AssetId::new();

    let history = [
        buy(portfolio, apple, 1, dec!(10), dec!(100)),
        sell(portfolio, apple, 2, dec!(10), dec!(150)),
        buy(portfolio, etf, 3, dec!(5), dec!(200)),
    ];

    let market = prices(&[(etf, dec!(220))]);
    let snapshot = generate_snapshot(&history, &market).unwrap();

    assert_eq!(snapshot.positions().len(), 1);
    assert_eq!(snapshot.positions()[0].position().asset_id(), etf);
    assert_eq!(snapshot.total_realized_pnl(), dec!(500));
}

#[test]
fn missing_price_and_oversell_fail_loud() {
    let portfolio = PortfolioId::new();
    let apple = AssetId::new();

    let missing_res = generate_snapshot(
        &[buy(portfolio, apple, 1, dec!(10), dec!(150))],
        &HashMap::new(),
    );
    assert_eq!(missing_res, Err(EngineError::MissingMarketData(apple)));

    let oversell_res = generate_snapshot(
        &[
            buy(portfolio, apple, 1, dec!(5), dec!(150)),
            sell(portfolio, apple, 2, dec!(6), dec!(180)),
        ],
        &prices(&[(apple, dec!(210))]),
    );
    assert!(matches!(
        oversell_res,
        Err(EngineError::OversoldAsset { .. })
    ));
}

#[test]
fn invalid_transactions_are_rejected_at_construction() {
    assert_eq!(
        Transaction::new(
            PortfolioId::new(),
            AssetId::new(),
            day(1),
            TransactionType::Buy {
                quantity: Decimal::ZERO,
                price: dec!(100),
            },
            None,
        ),
        Err(TransactionError::NonPositiveQuantity)
    );
}

#[test]
fn out_of_order_input_produces_identical_snapshot() {
    let portfolio = PortfolioId::new();
    let apple = AssetId::new();

    let in_order = [
        buy(portfolio, apple, 1, dec!(10), dec!(100)),
        buy(portfolio, apple, 2, dec!(10), dec!(200)),
        sell(portfolio, apple, 3, dec!(5), dec!(300)),
    ];
    let out_of_order = [
        in_order[2].clone(),
        in_order[0].clone(),
        in_order[1].clone(),
    ];

    let market = prices(&[(apple, dec!(250))]);
    let a = generate_snapshot(&in_order, &market).unwrap();
    let b = generate_snapshot(&out_of_order, &market).unwrap();

    assert_eq!(a.total_cost_basis(), b.total_cost_basis());
    assert_eq!(a.total_realized_pnl(), b.total_realized_pnl());
    assert_eq!(a.total_unrealized_pnl(), b.total_unrealized_pnl());
}

#[tokio::test]
async fn async_provider_supplies_quotes_for_engine_snapshot() {
    let portfolio = PortfolioId::new();
    let apple = Asset::new(
        Ticker::new("AAPL"),
        "Apple Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let provider = MockProvider::new().with_price(apple.id(), dec!(210));

    let history = [buy(portfolio, apple.id(), 1, dec!(10), dec!(150))];
    let market = provider.prices(&[&apple]).await.unwrap();
    let snapshot = generate_snapshot(&history, &market).unwrap();

    assert_eq!(snapshot.total_market_value(), dec!(2100));
    assert_eq!(snapshot.total_unrealized_pnl(), dec!(600));
}
