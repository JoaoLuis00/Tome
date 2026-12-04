//! Integration tests exercising the public API end to end.

use std::collections::{BTreeMap, HashMap};

use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};
use tome::{
    Asset, AssetId, AssetType, CachedMarketData, Currency, EngineError, FxRates, MarketData,
    MockProvider, PerformanceRange, PortfolioId, Store, Ticker, Transaction, TransactionError,
    TransactionType, compute_performance, generate_snapshot,
};

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, d).unwrap()
}

fn asset_map(assets: &[Asset]) -> HashMap<AssetId, Asset> {
    assets.iter().map(|a| (a.id(), a.clone())).collect()
}

fn tx(portfolio: PortfolioId, asset: AssetId, d: u32, kind: TransactionType) -> Transaction {
    Transaction::new(portfolio, asset, day(d), kind, None).unwrap()
}

fn prices(entries: &[(AssetId, Decimal)]) -> HashMap<AssetId, MarketData> {
    entries
        .iter()
        .map(|(id, price)| (*id, MarketData::new(*id, *price, Utc::now())))
        .collect()
}

#[tokio::test]
async fn multi_currency_portfolio_lifecycle_with_store_cache_fees_dividends_and_splits() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap(); // USD base

    let nvda = Asset::new(
        Ticker::new("NVDA"),
        "NVIDIA Corp.",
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
    store.upsert_asset(&nvda).unwrap();
    store.upsert_asset(&vwce).unwrap();

    // NVDA (USD): Buy 1 @ $1000 + $5 fee -> 10:1 split -> 10 shares, basis $1005
    //             Sell 4 @ $120 - $2 fee -> proceeds $478, cost of sold $402 -> realized +$76
    //             Dividend $10 gross, $1.50 tax -> net +$8.50
    //             Remaining 6 shares, cost basis $603; spot $130 -> market value $780, unrealized +$177
    // VWCE (EUR): Buy 10 @ €100 + €0 fee with historical EUR/USD = 1.10 -> basis €1000 / $1100
    //             Spot €110 @ EUR/USD = 1.20 -> value €1100 / $1320, unrealized +$220
    let txs = [
        tx(
            portfolio.id(),
            nvda.id(),
            1,
            TransactionType::buy_with_fee(dec!(1), dec!(1000), dec!(5)).unwrap(),
        ),
        tx(
            portfolio.id(),
            nvda.id(),
            2,
            TransactionType::split(dec!(10)).unwrap(),
        ),
        tx(
            portfolio.id(),
            nvda.id(),
            3,
            TransactionType::sell_with_fee(dec!(4), dec!(120), dec!(2)).unwrap(),
        ),
        tx(
            portfolio.id(),
            nvda.id(),
            4,
            TransactionType::dividend(dec!(10), dec!(1.50)).unwrap(),
        ),
        tx(
            portfolio.id(),
            vwce.id(),
            1,
            TransactionType::buy(dec!(10), dec!(100)).unwrap(),
        )
        .with_fx_rate(dec!(1.10))
        .unwrap(),
    ];
    for t in &txs {
        store.upsert_transaction(t).unwrap();
    }

    let provider = MockProvider::new()
        .with_price(nvda.id(), dec!(130))
        .with_price(vwce.id(), dec!(110))
        .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.20));
    let cache = CachedMarketData::new(&store, &provider, Duration::minutes(15));

    let history = store.list_transactions(Some(portfolio.id()), None).unwrap();
    let market = cache.prices(&[&nvda, &vwce]).await.unwrap();
    let fx = cache
        .fx_rates(&[(Currency::Eur, Currency::Usd)])
        .await
        .unwrap();

    let snapshot = generate_snapshot(
        portfolio.base_currency(),
        &history,
        &asset_map(&[nvda, vwce]),
        &market,
        &fx,
    )
    .unwrap();

    assert_eq!(snapshot.base_currency(), Currency::Usd);
    assert_eq!(snapshot.positions().len(), 2);
    assert_eq!(snapshot.total_cost_basis(), dec!(1703)); // 603 + 1100
    assert_eq!(snapshot.total_market_value(), dec!(2100)); // 780 + 1320
    assert_eq!(snapshot.total_realized_pnl(), dec!(76));
    assert_eq!(snapshot.total_unrealized_pnl(), dec!(397)); // 177 + 220
    assert_eq!(snapshot.total_net_dividends(), dec!(8.50));
    assert_eq!(snapshot.total_return(), dec!(481.50)); // 76 + 397 + 8.50
}

#[test]
fn closing_a_position_keeps_realized_pnl_and_dividends_but_drops_holding() {
    let portfolio = PortfolioId::new();
    let apple = Asset::new(
        Ticker::new("AAPL"),
        "Apple Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let msft = Asset::new(
        Ticker::new("MSFT"),
        "Microsoft",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );

    let history = [
        tx(
            portfolio,
            apple.id(),
            1,
            TransactionType::buy(dec!(10), dec!(100)).unwrap(),
        ),
        tx(
            portfolio,
            apple.id(),
            2,
            TransactionType::sell(dec!(10), dec!(150)).unwrap(),
        ),
        tx(
            portfolio,
            apple.id(),
            3,
            TransactionType::dividend(dec!(30), dec!(4.5)).unwrap(),
        ),
        tx(
            portfolio,
            msft.id(),
            3,
            TransactionType::buy(dec!(5), dec!(200)).unwrap(),
        ),
    ];

    let market = prices(&[(msft.id(), dec!(220))]);
    let snapshot = generate_snapshot(
        Currency::Usd,
        &history,
        &asset_map(&[apple, msft.clone()]),
        &market,
        &FxRates::new(),
    )
    .unwrap();

    assert_eq!(snapshot.positions().len(), 1);
    assert_eq!(snapshot.positions()[0].position().asset_id(), msft.id());
    assert_eq!(snapshot.total_realized_pnl(), dec!(500));
    assert_eq!(snapshot.total_net_dividends(), dec!(25.5));
    assert_eq!(snapshot.total_return(), dec!(625.5)); // 500 + 100 + 25.5
}

#[test]
fn missing_price_and_oversell_fail_loud() {
    let portfolio = PortfolioId::new();
    let apple = Asset::new(
        Ticker::new("AAPL"),
        "Apple Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let assets = asset_map(std::slice::from_ref(&apple));

    let missing_res = generate_snapshot(
        Currency::Usd,
        &[tx(
            portfolio,
            apple.id(),
            1,
            TransactionType::buy(dec!(10), dec!(150)).unwrap(),
        )],
        &assets,
        &HashMap::new(),
        &FxRates::new(),
    );
    assert_eq!(missing_res, Err(EngineError::MissingMarketData(apple.id())));

    let oversell_res = generate_snapshot(
        Currency::Usd,
        &[
            tx(
                portfolio,
                apple.id(),
                1,
                TransactionType::buy(dec!(5), dec!(150)).unwrap(),
            ),
            tx(
                portfolio,
                apple.id(),
                2,
                TransactionType::sell(dec!(6), dec!(180)).unwrap(),
            ),
        ],
        &assets,
        &prices(&[(apple.id(), dec!(210))]),
        &FxRates::new(),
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
                fee: Decimal::ZERO,
            },
            None,
        ),
        Err(TransactionError::NonPositiveQuantity)
    );
}

#[tokio::test]
async fn multi_currency_historical_performance_end_to_end() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();

    let nvda = Asset::new(
        Ticker::new("NVDA"),
        "NVIDIA Corp.",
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
    store.upsert_asset(&nvda).unwrap();
    store.upsert_asset(&vwce).unwrap();

    let d1 = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    let d3 = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    let d4 = NaiveDate::from_ymd_opt(2024, 4, 1).unwrap();

    let txs = [
        tx(
            portfolio.id(),
            nvda.id(),
            1,
            TransactionType::buy_with_fee(dec!(1), dec!(1000), dec!(5)).unwrap(),
        ),
        tx(
            portfolio.id(),
            nvda.id(),
            2,
            TransactionType::split(dec!(10)).unwrap(),
        ),
        tx(
            portfolio.id(),
            nvda.id(),
            3,
            TransactionType::dividend(dec!(10), dec!(1.50)).unwrap(),
        ),
        tx(
            portfolio.id(),
            vwce.id(),
            1,
            TransactionType::buy(dec!(10), dec!(100)).unwrap(),
        )
        .with_fx_rate(dec!(1.10))
        .unwrap(),
    ];
    for t in &txs {
        store.upsert_transaction(t).unwrap();
    }

    let provider = MockProvider::new()
        .with_daily_closes(
            nvda.id(),
            BTreeMap::from([
                (d1, dec!(1000)),
                (d2, dec!(110)),
                (d3, dec!(120)),
                (d4, dec!(130)),
            ]),
        )
        .with_daily_closes(
            vwce.id(),
            BTreeMap::from([
                (d1, dec!(100)),
                (d2, dec!(105)),
                (d3, dec!(108)),
                (d4, dec!(110)),
            ]),
        )
        .with_daily_fx(
            Currency::Eur,
            Currency::Usd,
            BTreeMap::from([
                (d1, dec!(1.10)),
                (d2, dec!(1.15)),
                (d3, dec!(1.18)),
                (d4, dec!(1.20)),
            ]),
        );

    let cache = CachedMarketData::new(&store, &provider, Duration::minutes(60));
    let history = store.list_transactions(Some(portfolio.id()), None).unwrap();
    let daily_prices = cache.daily_prices(&[&nvda, &vwce], d1, d4).await.unwrap();
    let daily_fx = cache
        .daily_fx_rates(&[(Currency::Eur, Currency::Usd)], d1, d4)
        .await
        .unwrap();

    let perf = compute_performance(
        portfolio.base_currency(),
        &history,
        &asset_map(&[nvda, vwce]),
        &daily_prices,
        &daily_fx,
        PerformanceRange::All,
        d4,
    )
    .unwrap();

    // End: NVDA 10 @ $130 = $1300; VWCE 10 @ €110 * 1.20 = $1320 -> $2620 total MV
    // Cost basis: $1005 + $1100 = $2105; Net divs: $8.50; Total return = $515 + $8.50 = $523.50
    let last = perf.series.last().unwrap();
    assert_eq!(last.market_value, dec!(2620.00));
    assert_eq!(last.cost_basis, dec!(2105.00));
    assert_eq!(last.net_dividends, dec!(8.50));
    assert_eq!(last.total_return, dec!(523.50));
    assert!(perf.twr_pct.unwrap() > dec!(20.00));
    assert!(perf.xirr_pct.is_some());
}
