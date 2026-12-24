use std::collections::BTreeMap;

use chrono::{Duration, Utc};
use rust_decimal::dec;

use super::{CliError, run_cmd, sample_provider, seed_us_stock, short_id};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::snapshot::PortfolioSnapshot;
use crate::errors::{EngineError, Error};
use crate::market_data::MockProvider;

#[tokio::test]
async fn end_to_end_cli_workflow_with_auto_registration_multi_currency_and_snapshot() {
    let store = Store::open_in_memory().unwrap();
    let base_provider = sample_provider();

    let search_out = run_cmd(
        &store,
        &base_provider,
        &["tome", "asset", "search", "vanguard"],
    )
    .await
    .unwrap();
    assert!(search_out.contains("VWCE.DE") && search_out.contains("Vanguard FTSE All-World"));

    let buy_aapl = run_cmd(
        &store,
        &base_provider,
        &[
            "tome",
            "buy",
            "AAPL",
            "10",
            "150",
            "--fee",
            "1",
            "--date",
            "2024-01-10",
        ],
    )
    .await
    .unwrap();
    assert!(
        buy_aapl.contains("Registered asset: AAPL")
            && buy_aapl.contains("Recorded BUY 10 AAPL @ 150.00 USD")
    );

    let buy_vwce = run_cmd(
        &store,
        &base_provider,
        &[
            "tome",
            "buy",
            "VWCE.DE",
            "10",
            "100",
            "--fx-rate",
            "1.10",
            "--date",
            "2024-01-15",
        ],
    )
    .await
    .unwrap();
    assert!(buy_vwce.contains("Registered asset: VWCE"));

    let div_out = run_cmd(
        &store,
        &base_provider,
        &[
            "tome",
            "dividend",
            "AAPL",
            "20",
            "--tax",
            "3",
            "--date",
            "2024-03-01",
        ],
    )
    .await
    .unwrap();
    assert!(div_out.contains("Recorded DIVIDEND 20.00 USD (tax 3.00 USD)"));

    run_cmd(
        &store,
        &base_provider,
        &["tome", "split", "AAPL", "2", "--date", "2024-04-01"],
    )
    .await
    .unwrap();
    run_cmd(
        &store,
        &base_provider,
        &["tome", "sell", "AAPL", "5", "100", "--date", "2024-05-01"],
    )
    .await
    .unwrap();

    let holdings_out = run_cmd(&store, &base_provider, &["tome", "holdings"])
        .await
        .unwrap();
    assert!(holdings_out.contains("AAPL") && holdings_out.contains("VWCE"));

    let aapl = store.find_assets_by_ticker("AAPL").unwrap().pop().unwrap();
    let vwce = store.find_assets_by_ticker("VWCE").unwrap().pop().unwrap();
    let priced_provider = sample_provider()
        .with_price(aapl.id(), dec!(110))
        .with_price(vwce.id(), dec!(120))
        .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.20));

    let snap_json = run_cmd(&store, &priced_provider, &["tome", "snapshot", "--json"])
        .await
        .unwrap();
    let snapshot: PortfolioSnapshot = serde_json::from_str(&snap_json).unwrap();
    assert_eq!(snapshot.base_currency(), Currency::Usd);
    assert_eq!(snapshot.positions().len(), 2);
    assert_eq!(snapshot.total_market_value(), dec!(3090));
    assert_eq!(snapshot.total_net_dividends(), dec!(17));

    let offline_table = run_cmd(
        &store,
        &MockProvider::new(),
        &["tome", "snapshot", "--offline"],
    )
    .await
    .unwrap();
    assert!(offline_table.contains("offline cache") && offline_table.contains("3090.00 USD"));
}

#[tokio::test]
async fn oversell_is_rejected_before_persisting() {
    let store = Store::open_in_memory().unwrap();
    let provider = sample_provider();

    run_cmd(&store, &provider, &["tome", "buy", "AAPL", "5", "100"])
        .await
        .unwrap();
    let err = run_cmd(&store, &provider, &["tome", "sell", "AAPL", "6", "120"])
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        CliError::Core(Error::Engine(EngineError::OversoldAsset { .. }))
    ));

    let portfolio = store.get_or_create_default_portfolio().unwrap();
    assert_eq!(
        store
            .list_transactions(Some(portfolio.id()), None)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn tx_delete_accepts_unique_prefix_and_removes_transaction() {
    let store = Store::open_in_memory().unwrap();
    let provider = sample_provider();

    run_cmd(&store, &provider, &["tome", "buy", "AAPL", "5", "100"])
        .await
        .unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let txs = store.list_transactions(Some(portfolio.id()), None).unwrap();
    assert_eq!(txs.len(), 1);
    let prefix = short_id(txs[0].id());

    let del_out = run_cmd(&store, &provider, &["tome", "tx", "delete", &prefix])
        .await
        .unwrap();
    assert!(del_out.contains("Deleted transaction"));
    assert!(
        store
            .list_transactions(Some(portfolio.id()), None)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn manual_asset_add_offline_and_custom_portfolio_work() {
    let store = Store::open_in_memory().unwrap();
    let empty = MockProvider::new();

    run_cmd(
        &store,
        &empty,
        &["tome", "portfolio", "create", "Euro", "--currency", "EUR"],
    )
    .await
    .unwrap();
    run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "asset",
            "add",
            "IWDA",
            "--no-lookup",
            "--name",
            "iShares Core MSCI World",
            "--exchange",
            "AMS",
            "--currency",
            "EUR",
            "--type",
            "etf",
            "--yahoo-symbol",
            "IWDA.AS",
            "--isin",
            "IE00B4L5Y983",
        ],
    )
    .await
    .unwrap();

    let out = run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "--portfolio",
            "Euro",
            "buy",
            "IWDA",
            "20",
            "95",
            "--no-lookup",
        ],
    )
    .await
    .unwrap();
    assert!(out.contains("Recorded BUY 20 IWDA @ 95.00 EUR"));

    let missing = run_cmd(&store, &empty, &["tome", "-p", "Nope", "holdings"])
        .await
        .unwrap_err();
    assert!(matches!(missing, CliError::PortfolioNotFound(_)));
}

#[tokio::test]
async fn ambiguous_ticker_requires_exchange_and_closed_positions_show_with_all() {
    let store = Store::open_in_memory().unwrap();
    let empty = MockProvider::new();

    for (ex, ys) in [("XETRA", "VWCE.DE"), ("MIB", "VWCE.MI")] {
        store
            .upsert_asset(
                &Asset::new(
                    Ticker::new("VWCE"),
                    "Vanguard FTSE All-World",
                    ex,
                    Currency::Eur,
                    AssetType::Etf,
                )
                .with_yahoo_symbol(ys),
            )
            .unwrap();
    }

    let err = run_cmd(
        &store,
        &empty,
        &["tome", "buy", "VWCE", "5", "100", "--no-lookup"],
    )
    .await
    .unwrap_err();
    assert!(matches!(err, CliError::AmbiguousAsset { .. }));

    run_cmd(
        &store,
        &empty,
        &["tome", "buy", "VWCE.DE", "5", "100", "--date", "2024-01-01"],
    )
    .await
    .unwrap();
    run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "sell",
            "VWCE",
            "5",
            "120",
            "--exchange",
            "XETRA",
            "--date",
            "2024-02-01",
        ],
    )
    .await
    .unwrap();

    let tx_out = run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "tx",
            "list",
            "--ticker",
            "VWCE",
            "--exchange",
            "XETRA",
        ],
    )
    .await
    .unwrap();
    assert!(tx_out.contains("BUY") && tx_out.contains("SELL"));

    let open_only = run_cmd(&store, &empty, &["tome", "holdings"])
        .await
        .unwrap();
    assert!(open_only.contains("No open holdings."));

    let with_closed = run_cmd(&store, &empty, &["tome", "holdings", "--all"])
        .await
        .unwrap();
    assert!(with_closed.contains("VWCE") && with_closed.contains("+100.00"));
}

#[tokio::test]
async fn performance_command_prints_metrics_and_json_and_serves_offline() {
    let store = Store::open_in_memory().unwrap();
    let aapl = seed_us_stock(&store, "AAPL", "Apple Inc.");
    let d1 = Utc::now().date_naive() - Duration::days(30);
    let d2 = Utc::now().date_naive();
    let empty = MockProvider::new();

    run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "buy",
            "AAPL",
            "10",
            "100",
            "--date",
            &d1.to_string(),
            "--no-lookup",
        ],
    )
    .await
    .unwrap();

    let provider = MockProvider::new().with_daily_closes(
        aapl.id(),
        BTreeMap::from([(d1, dec!(100)), (d2, dec!(125))]),
    );
    let text = run_cmd(
        &store,
        &provider,
        &["tome", "performance", "--range", "all"],
    )
    .await
    .unwrap();
    assert!(text.contains("TWR") && text.contains("+25.00%") && text.contains("1250.00 USD"));

    let json_out = run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "performance",
            "--range",
            "all",
            "--offline",
            "--json",
        ],
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed["twr_pct"], "25.00");
    assert!(!parsed["series"].as_array().unwrap().is_empty());
}
