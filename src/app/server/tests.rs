use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::AssetId;
use crate::market_data::{
    AssetFundamentals, AssetMetadata, Candle, ChartRange, MockProvider, QuoteSummary, SearchResult,
};

use super::{AppState, router};

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let req_body = if let Some(payload) = body {
        builder = builder.header("content-type", "application/json");
        Body::from(payload.to_string())
    } else {
        Body::empty()
    };

    let response = app
        .clone()
        .oneshot(builder.body(req_body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, json)
}

fn sample_provider() -> MockProvider {
    MockProvider::new()
        .with_search_results(vec![
            SearchResult {
                symbol: "AAPL".into(),
                name: "Apple Inc.".into(),
                exchange: "NMS".into(),
                quote_type: "EQUITY".into(),
            },
            SearchResult {
                symbol: "VWCE.DE".into(),
                name: "Vanguard FTSE All-World UCITS ETF".into(),
                exchange: "GER".into(),
                quote_type: "ETF".into(),
            },
        ])
        .with_metadata(AssetMetadata {
            symbol: "AAPL".into(),
            name: "Apple Inc.".into(),
            exchange: "NASDAQ".into(),
            currency: Currency::Usd,
            asset_type: AssetType::Stock,
        })
        .with_metadata(AssetMetadata {
            symbol: "VWCE.DE".into(),
            name: "Vanguard FTSE All-World UCITS ETF".into(),
            exchange: "XETRA".into(),
            currency: Currency::Eur,
            asset_type: AssetType::Etf,
        })
}

#[tokio::test]
async fn health_and_portfolio_crud_endpoints_work() {
    let store = Store::open_in_memory().unwrap();
    let app = router(AppState::new(
        store,
        sample_provider(),
        Duration::minutes(15),
    ));

    let (status, health) = send_json(&app, Method::GET, "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["status"], "ok");

    // Create default USD portfolio
    let (status, created) = send_json(
        &app,
        Method::POST,
        "/api/portfolios",
        Some(json!({ "name": "Main" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["name"], "Main");
    assert_eq!(created["base_currency"], "USD");
    let id = created["id"].as_str().unwrap().to_string();

    // Duplicate name -> 409 Conflict
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/portfolios",
        Some(json!({ "name": "Main", "base_currency": "EUR" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Fetch and list
    let (status, fetched) =
        send_json(&app, Method::GET, &format!("/api/portfolios/{id}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["id"], id);

    let (status, list) = send_json(&app, Method::GET, "/api/portfolios", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);

    // Rename portfolio -> 200, empty -> 400, duplicate -> 409, unknown -> 404
    let (status, renamed) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/portfolios/{id}"),
        Some(json!({ "name": "Core Equity" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["name"], "Core Equity");
    assert_eq!(renamed["base_currency"], "USD");

    let (status, _) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/portfolios/{id}"),
        Some(json!({ "name": "   " })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, second) = send_json(
        &app,
        Method::POST,
        "/api/portfolios",
        Some(json!({ "name": "BIO" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let second_id = second["id"].as_str().unwrap().to_string();

    let (status, _) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/portfolios/{second_id}"),
        Some(json!({ "name": "Core Equity" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/portfolios/{second_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Delete -> 204, then GET & PATCH -> 404
    let (status, _) = send_json(&app, Method::DELETE, &format!("/api/portfolios/{id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = send_json(&app, Method::GET, &format!("/api/portfolios/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/portfolios/{id}"),
        Some(json!({ "name": "Ghost" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn end_to_end_api_multi_currency_transactions_holdings_and_cached_snapshot() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let pid = portfolio.id().to_string();

    // Pre-seed provider with quotes once we know the created asset IDs
    let state = AppState::new(store, sample_provider(), Duration::minutes(15));
    let app = router(state.clone());

    // 1. Search and lookup
    let (status, search) =
        send_json(&app, Method::GET, "/api/assets/search?q=vanguard", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(search[0]["symbol"], "VWCE.DE");

    let (status, meta) = send_json(&app, Method::GET, "/api/assets/lookup?symbol=AAPL", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meta["currency"], "USD");

    // 2. Buy AAPL (auto-registers asset) and VWCE.DE (with historical FX rate)
    let (status, aapl_tx) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{pid}/transactions"),
        Some(json!({
            "symbol": "AAPL",
            "kind": "buy",
            "quantity": "10",
            "price": "150",
            "fee": "0",
            "date": "2024-01-10"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let aapl_id: AssetId = aapl_tx["asset_id"].as_str().unwrap().parse().unwrap();

    let (status, vwce_tx) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{pid}/transactions"),
        Some(json!({
            "symbol": "VWCE.DE",
            "kind": "buy",
            "quantity": "10",
            "price": "100",
            "fx_rate": "1.10",
            "date": "2024-01-15"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let vwce_id: AssetId = vwce_tx["asset_id"].as_str().unwrap().parse().unwrap();

    // 3. Dividend on AAPL
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{pid}/transactions"),
        Some(json!({
            "asset_id": aapl_id,
            "kind": "dividend",
            "amount": "20",
            "tax": "3",
            "date": "2024-03-01"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // 4. Oversell rejected with 422
    let (status, err) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{pid}/transactions"),
        Some(json!({
            "asset_id": aapl_id,
            "kind": "sell",
            "quantity": "50",
            "price": "200"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(err["error"].as_str().unwrap().contains("oversold"));

    // 5. Deleting a referenced asset returns 409 Conflict
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/assets/{aapl_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 6. Enriched holdings endpoint
    let (status, holdings) = send_json(
        &app,
        Method::GET,
        &format!("/api/portfolios/{pid}/holdings"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(holdings["positions"].as_array().unwrap().len(), 2);
    assert_eq!(holdings["positions"][0]["asset"]["ticker"], "AAPL");
    assert_eq!(holdings["positions"][0]["net_dividends"], "17");

    // 7. Live snapshot with priced provider, populating SQLite cache
    let priced = sample_provider()
        .with_price(aapl_id, dec!(200))
        .with_price(vwce_id, dec!(100))
        .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.20));
    let priced_state = AppState {
        store: Arc::clone(&state.store),
        provider: Arc::new(priced),
        research: super::ResearchServices::default(),
        notifier: Arc::new(crate::app::notifier::Notifier::new()),
        in_flight_syncs: Arc::clone(&state.in_flight_syncs),
        in_flight_fund_syncs: Arc::clone(&state.in_flight_fund_syncs),
        default_cache_ttl: Duration::minutes(15),
    };
    let priced_app = router(priced_state);

    // AAPL: 10 @ $200 = $2000 (basis $1500, +$500 unreal, +$17 net div)
    // VWCE: 10 @ €100 * 1.20 = $1200 (basis $1100, +$100 FX unreal)
    // Total MV = $3200, Cost = $2600, Unreal = $600, Total Return = $617
    let (status, snap) = send_json(
        &priced_app,
        Method::GET,
        &format!("/api/portfolios/{pid}/snapshot"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let parse_dec = |v: &Value| v.as_str().unwrap().parse::<Decimal>().unwrap();
    assert_eq!(snap["base_currency"], "USD");
    assert_eq!(parse_dec(&snap["total_market_value"]), dec!(3200));
    assert_eq!(parse_dec(&snap["total_cost_basis"]), dec!(2600));
    assert_eq!(parse_dec(&snap["total_unrealized_pnl"]), dec!(600));
    assert_eq!(parse_dec(&snap["total_net_dividends"]), dec!(17));
    assert_eq!(parse_dec(&snap["total_return"]), dec!(617));
    assert_eq!(
        parse_dec(&snap["positions"][0]["allocation_pct"]),
        dec!(62.5)
    );
    assert_eq!(
        parse_dec(&snap["positions"][1]["allocation_pct"]),
        dec!(37.5)
    );

    // 8. Offline snapshot serves cleanly from cache using an empty MockProvider
    let offline_state = AppState {
        store: Arc::clone(&state.store),
        provider: Arc::new(MockProvider::new()),
        research: super::ResearchServices::default(),
        notifier: Arc::new(crate::app::notifier::Notifier::new()),
        in_flight_syncs: Arc::clone(&state.in_flight_syncs),
        in_flight_fund_syncs: Arc::clone(&state.in_flight_fund_syncs),
        default_cache_ttl: Duration::seconds(0),
    };
    let offline_app = router(offline_state);
    let (status, offline_snap) = send_json(
        &offline_app,
        Method::GET,
        &format!("/api/portfolios/{pid}/snapshot?offline=true"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parse_dec(&offline_snap["total_market_value"]), dec!(3200));

    // 9. List & delete transaction
    let (status, txs) = send_json(
        &app,
        Method::GET,
        &format!("/api/portfolios/{pid}/transactions"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(txs.as_array().unwrap().len(), 3);
    let tx_to_del = txs[2]["id"].as_str().unwrap();

    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/portfolios/{pid}/transactions/{tx_to_del}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn manual_asset_creation_validates_required_fields() {
    let store = Store::open_in_memory().unwrap();
    let app = router(AppState::new(
        store,
        MockProvider::new(),
        Duration::minutes(15),
    ));

    let (status, err) = send_json(
        &app,
        Method::POST,
        "/api/assets",
        Some(json!({ "symbol": "IWDA", "no_lookup": true })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains("missing required fields")
    );

    let (status, asset) = send_json(
        &app,
        Method::POST,
        "/api/assets",
        Some(json!({
            "symbol": "IWDA",
            "no_lookup": true,
            "name": "iShares Core MSCI World",
            "exchange": "AMS",
            "currency": "EUR",
            "asset_type": "etf",
            "yahoo_symbol": "IWDA.AS"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(asset["ticker"], "IWDA");
    assert_eq!(asset["yahoo_symbol"], "IWDA.AS");
}

#[tokio::test]
async fn watchlist_quote_and_history_endpoints_cache_and_serve_offline() {
    let store = Store::open_in_memory().unwrap();
    let aapl = Asset::new(
        Ticker::new("AAPL"),
        "Apple Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let aapl_id = aapl.id();
    store.upsert_asset(&aapl).unwrap();

    let summary = QuoteSummary::from_price("AAPL", dec!(228.45), Utc::now())
        .with_previous_close(dec!(225.00));
    let candles = vec![
        Candle {
            timestamp: 1_700_000_000,
            open: dec!(220),
            high: dec!(226),
            low: dec!(219),
            close: dec!(225),
            volume: 50_000_000,
        },
        Candle {
            timestamp: 1_700_086_400,
            open: dec!(225),
            high: dec!(230),
            low: dec!(224),
            close: dec!(228.45),
            volume: 52_400_000,
        },
    ];

    let mut fundamentals = AssetFundamentals::empty("AAPL", Utc::now());
    fundamentals.market_cap = Some(3_450_000_000_000);
    fundamentals.trailing_pe = Some(dec!(34.12));
    fundamentals.forward_pe = Some(dec!(28.50));

    let provider = sample_provider()
        .with_quote_summary(aapl_id, summary)
        .with_fundamentals(aapl_id, fundamentals)
        .with_history(aapl_id, ChartRange::Year1, candles);
    let state = AppState::new(store, provider, Duration::minutes(15));
    let app = router(state.clone());

    // Add AAPL to watchlist (and auto-register VWCE.DE via symbol lookup)
    let (status, added) = send_json(
        &app,
        Method::POST,
        "/api/watchlist",
        Some(json!({ "symbol": "AAPL" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(added["asset"]["ticker"], "AAPL");
    assert_eq!(added["quote"]["price"], "228.45");
    assert_eq!(added["quote"]["day_change_pct"], "1.53");

    let (status, added_eu) = send_json(
        &app,
        Method::POST,
        "/api/watchlist",
        Some(json!({ "symbol": "VWCE.DE" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(added_eu["asset"]["yahoo_symbol"], "VWCE.DE");

    let (status, list) = send_json(&app, Method::GET, "/api/watchlist", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 2);

    // Fetch quote & history, populating SQLite cache
    let (status, q) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aapl_id}/quote"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(q["quote"]["day_change"], "3.45");

    let (status, hist) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aapl_id}/history?range=1y"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hist["range"], "1y");
    assert_eq!(hist["candles"].as_array().unwrap().len(), 2);

    let (status, fund) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aapl_id}/fundamentals"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fund["fundamentals"]["trailing_pe"], "34.12");
    assert_eq!(fund["fundamentals"]["forward_pe"], "28.50");
    assert_eq!(fund["fundamentals"]["market_cap"], 3_450_000_000_000u64);

    // Invalid range -> 400
    let (status, _) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aapl_id}/history?range=99y"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Offline serves both quote and history from SQLite cache with an empty provider
    let offline_app = router(AppState {
        store: Arc::clone(&state.store),
        provider: Arc::new(MockProvider::new()),
        research: super::ResearchServices::default(),
        notifier: Arc::new(crate::app::notifier::Notifier::new()),
        in_flight_syncs: Arc::clone(&state.in_flight_syncs),
        in_flight_fund_syncs: Arc::clone(&state.in_flight_fund_syncs),
        default_cache_ttl: Duration::seconds(0),
    });
    let (status, off_hist) = send_json(
        &offline_app,
        Method::GET,
        &format!("/api/assets/{aapl_id}/history?range=1y&offline=true"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(off_hist["candles"].as_array().unwrap().len(), 2);

    let (status, off_fund) = send_json(
        &offline_app,
        Method::GET,
        &format!("/api/assets/{aapl_id}/fundamentals?offline=true"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(off_fund["fundamentals"]["trailing_pe"], "34.12");

    // Remove from watchlist
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/watchlist/{aapl_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/watchlist/{aapl_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Unknown API route returns JSON 404 (never HTML SPA fallback)
    let (status, not_found) = send_json(&app, Method::GET, "/api/does-not-exist", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(not_found["error"].as_str().unwrap().contains("not found"));
}

#[tokio::test]
async fn performance_endpoint_computes_caches_and_serves_offline() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let pid = portfolio.id().to_string();

    // Empty portfolio returns 200 with empty series
    let empty_app = router(AppState::new(
        store,
        sample_provider(),
        Duration::minutes(15),
    ));
    let (status, empty_perf) = send_json(
        &empty_app,
        Method::GET,
        &format!("/api/portfolios/{pid}/performance?range=1y"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty_perf["series"].as_array().unwrap().len(), 0);
    assert!(empty_perf["twr_pct"].is_null());

    // Invalid range -> 400
    let (status, _) = send_json(
        &empty_app,
        Method::GET,
        &format!("/api/portfolios/{pid}/performance?range=bad"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Populated multi-currency portfolio
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let pid = portfolio.id().to_string();
    let aapl = Asset::new(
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
    store.upsert_asset(&aapl).unwrap();
    store.upsert_asset(&vwce).unwrap();

    let d1 = Utc::now().date_naive() - Duration::days(30);
    let d2 = Utc::now().date_naive();
    store
        .upsert_transaction(
            &Transaction::new(
                portfolio.id(),
                aapl.id(),
                d1,
                TransactionType::buy(dec!(10), dec!(100)).unwrap(),
                None,
            )
            .unwrap(),
        )
        .unwrap();
    store
        .upsert_transaction(
            &Transaction::new(
                portfolio.id(),
                vwce.id(),
                d1,
                TransactionType::buy(dec!(10), dec!(100)).unwrap(),
                None,
            )
            .unwrap()
            .with_fx_rate(dec!(1.10))
            .unwrap(),
        )
        .unwrap();

    let provider = MockProvider::new()
        .with_daily_closes(
            aapl.id(),
            BTreeMap::from([(d1, dec!(100)), (d2, dec!(120))]),
        )
        .with_daily_closes(
            vwce.id(),
            BTreeMap::from([(d1, dec!(100)), (d2, dec!(105))]),
        )
        .with_daily_fx(
            Currency::Eur,
            Currency::Usd,
            BTreeMap::from([(d1, dec!(1.10)), (d2, dec!(1.20))]),
        );
    let state = AppState::new(store, provider, Duration::minutes(60));
    let app = router(state.clone());

    let (status, perf) = send_json(
        &app,
        Method::GET,
        &format!("/api/portfolios/{pid}/performance?range=all"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(perf["range"], "all");
    assert!(!perf["series"].as_array().unwrap().is_empty());
    let last = perf["series"].as_array().unwrap().last().unwrap();
    // End value: 10 * 120 + 10 * 105 * 1.20 = 1200 + 1260 = 2460
    assert_eq!(last["market_value"], "2460.00");

    // Offline serves cleanly from SQLite daily_price_cache
    let offline_app = router(AppState {
        store: Arc::clone(&state.store),
        provider: Arc::new(MockProvider::new()),
        research: super::ResearchServices::default(),
        notifier: Arc::new(crate::app::notifier::Notifier::new()),
        in_flight_syncs: Arc::clone(&state.in_flight_syncs),
        in_flight_fund_syncs: Arc::clone(&state.in_flight_fund_syncs),
        default_cache_ttl: Duration::seconds(0),
    });
    let (status, off_perf) = send_json(
        &offline_app,
        Method::GET,
        &format!("/api/portfolios/{pid}/performance?range=all&offline=true"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(off_perf["twr_pct"], perf["twr_pct"]);
}

#[tokio::test]
async fn multi_watchlist_crud_and_legacy_alias_work() {
    let store = Store::open_in_memory().unwrap();
    let app = router(AppState::new(
        store,
        sample_provider(),
        Duration::minutes(15),
    ));

    // Default watchlist exists automatically
    let (status, lists) = send_json(&app, Method::GET, "/api/watchlists", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(lists.as_array().unwrap().len(), 1);
    let default_id = lists[0]["id"].as_str().unwrap().to_string();
    assert_eq!(lists[0]["name"], "Watchlist");

    // Cannot delete the last remaining watchlist
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/watchlists/{default_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Create a second named watchlist & rename it
    let (status, bio) = send_json(
        &app,
        Method::POST,
        "/api/watchlists",
        Some(json!({ "name": "Biotech" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bio_id = bio["id"].as_str().unwrap().to_string();

    // Duplicate name rejected with 409 Conflict
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/watchlists",
        Some(json!({ "name": "Biotech" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, renamed) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/watchlists/{bio_id}"),
        Some(json!({ "name": "Biotech Catalysts" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["name"], "Biotech Catalysts");

    // Add AAPL to Biotech Catalysts via symbol lookup
    let (status, added) = send_json(
        &app,
        Method::POST,
        &format!("/api/watchlists/{bio_id}/items"),
        Some(json!({ "symbol": "AAPL" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let aapl_id = added["asset"]["id"].as_str().unwrap().to_string();

    let (status, items) = send_json(
        &app,
        Method::GET,
        &format!("/api/watchlists/{bio_id}/items?offline=true"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["asset"]["ticker"], "AAPL");

    // Default watchlist is still empty
    let (status, default_items) =
        send_json(&app, Method::GET, "/api/watchlist?offline=true", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(default_items.as_array().unwrap().len(), 0);

    // Remove item & delete the second watchlist
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/watchlists/{bio_id}/items/{aapl_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/watchlists/{bio_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn research_thesis_notes_analyst_ratings_overview_and_settings_work() {
    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    let mut fundamentals = AssetFundamentals::empty("VKTX", Utc::now());
    fundamentals.target_low = Some(dec!(70));
    fundamentals.target_mean = Some(dec!(98.50));
    fundamentals.target_median = Some(dec!(95));
    fundamentals.target_high = Some(dec!(125));
    fundamentals.recommendation_key = Some("strong_buy".into());
    fundamentals.recommendation_mean = Some(dec!(1.4));
    fundamentals.analyst_count = Some(14);
    store
        .upsert_cached_fundamentals("VKTX", &fundamentals)
        .unwrap();

    let app = router(AppState::new(
        store,
        sample_provider().with_fundamentals(aid, fundamentals),
        Duration::minutes(15),
    ));

    // Thesis starts empty, validates fair_value, then saves
    let (status, empty) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/thesis"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(empty["thesis"].is_null());

    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/thesis"),
        Some(json!({
            "stance": "bullish",
            "conviction": "high",
            "fair_value": "-5",
            "body_md": "bad"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, saved) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/thesis"),
        Some(json!({
            "stance": "bullish",
            "conviction": "high",
            "fair_value": "110.00",
            "body_md": "## Bull Case\nBest-in-class oral GLP-1."
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["stance"], "bullish");
    assert_eq!(saved["fair_value"], "110.00");

    // Research notes CRUD + category filtering
    let (status, note) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/notes"),
        Some(json!({
            "note_date": "2026-03-10",
            "category": "trial_data",
            "title": "Oral Phase 2 topline",
            "body_md": "Clean tolerability profile."
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let note_id = note["id"].as_str().unwrap().to_string();

    let (status, updated) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/notes/{note_id}"),
        Some(json!({ "title": "Oral Phase 2 topline (updated)" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["title"], "Oral Phase 2 topline (updated)");

    let (status, filtered) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/notes?category=filing"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered.as_array().unwrap().len(), 0);

    // Per-bank analyst ratings CRUD
    let (status, rating) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/analyst-ratings"),
        Some(json!({
            "firm": "Goldman Sachs",
            "rating": "Buy",
            "action": "initiated",
            "price_target": "115",
            "rating_date": "2026-03-12",
            "notes": "Obesity pipeline catalyst"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let rating_id = rating["id"].as_str().unwrap().to_string();
    assert_eq!(rating["source"], "manual");

    // Research overview bulk rollup
    let (status, overview) = send_json(&app, Method::GET, "/api/research/overview", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overview.as_array().unwrap().len(), 1);
    assert_eq!(overview[0]["asset"]["ticker"], "VKTX");
    assert_eq!(overview[0]["note_count"], 1);
    assert_eq!(overview[0]["analyst_rating_count"], 1);
    assert_eq!(overview[0]["fundamentals"]["target_mean"], "98.50");

    // Clean delete of note & rating
    let (status, _) = send_json(&app, Method::DELETE, &format!("/api/notes/{note_id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/analyst-ratings/{rating_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Settings validation + secret masking preservation
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "sec_user_agent": "no-email-here" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, settings) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "sec_user_agent": "TomeResearch analyst@example.com",
            "openfigi_api_key": "secret-token-9876"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        settings["sec_user_agent"]["value"],
        "TomeResearch analyst@example.com"
    );
    assert_eq!(settings["openfigi_api_key"]["value"], "****9876");
    assert_eq!(settings["openfigi_api_key"]["is_set"], true);

    // Sending masked placeholder back keeps the existing key intact
    let (status, settings2) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "openfigi_api_key": "****9876" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings2["openfigi_api_key"]["value"], "****9876");
}

#[tokio::test]
async fn sec_filings_runway_overrides_and_biotech_matrix_end_to_end() {
    use std::sync::Arc;

    use chrono::NaiveDate;

    use crate::app::server::ResearchServices;
    use crate::domain::research::{FilingCategory, SecFiling};
    use crate::research_data::{
        FilingsSyncResult, MockResearchProvider, NoopAnalystRatingsProvider, XbrlFinancialsSnapshot,
    };

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    let mock_sec = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_filings(
                aid,
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics, Inc.".into()),
                    filings: vec![
                        SecFiling {
                            asset_id: aid,
                            accession_number: "0001607678-26-000015".into(),
                            form_type: "S-3ASR".into(),
                            category: FilingCategory::Dilution,
                            filing_date: NaiveDate::from_ymd_opt(2026, 5, 2).unwrap(),
                            report_date: None,
                            primary_document: Some("s3asr.htm".into()),
                            description: Some("Automatic shelf".into()),
                            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000015/s3asr.htm".into(),
                            source: "mock_sec".into(),
                            items: Vec::new(),
                        },
                        SecFiling {
                            asset_id: aid,
                            accession_number: "0001607678-26-000010".into(),
                            form_type: "10-Q".into(),
                            category: FilingCategory::Financial,
                            filing_date: NaiveDate::from_ymd_opt(2026, 4, 28).unwrap(),
                            report_date: NaiveDate::from_ymd_opt(2026, 3, 31),
                            primary_document: Some("q1.htm".into()),
                            description: Some("Form 10-Q".into()),
                            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000010/q1.htm".into(),
                            source: "mock_sec".into(),
                            items: Vec::new(),
                        },
                    ],
                },
            )
            .with_xbrl(
                aid,
                XbrlFinancialsSnapshot {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics, Inc.".into()),
                    reporting_currency: "USD".into(),
                    cash_and_equivalents: Some(dec!(100_000_000)),
                    marketable_securities: Some(dec!(200_000_000)),
                    total_debt: Some(dec!(50_000_000)),
                    quarterly_operating_burn: Some(dec!(60_000_000)), // 15.0m (Watch)
                    rd_expense_ttm: Some(dec!(180_000_000)),
                    shares_outstanding: Some(dec!(110_000_000)),
                    shares_1y_ago: Some(dec!(100_000_000)),
                    shares_3y_ago: Some(dec!(80_000_000)),
                    period_end_date: Some(Utc::now().date_naive()),
                },
            ),
    );

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock_sec) as Arc<dyn crate::research_data::FilingsProvider>,
        xbrl: Arc::clone(&mock_sec) as Arc<dyn crate::research_data::XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock_sec)
            as Arc<dyn crate::research_data::ClinicalTrialsProvider>,
        institutional_holdings: mock_sec
            as Arc<dyn crate::research_data::InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Syncing without SEC User-Agent returns 422 with clear guidance
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // 2. Configure SEC User-Agent in Settings
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "sec_user_agent": "TomeResearch test@example.com" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 3. Sync filings -> 2 new; re-sync -> 0 new
    let (status, synced) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(synced["cik"], "0001607678");
    assert_eq!(synced["total_filings"], 2);
    assert_eq!(synced["new_filings"], 2);

    let (status, resynced) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resynced["new_filings"], 0);

    // 4. Filter cached filings by category
    let (status, dilution) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/filings?category=dilution"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(dilution["filings"].as_array().unwrap().len(), 1);
    assert_eq!(dilution["filings"][0]["form_type"], "S-3ASR");

    // 5. Sync XBRL runway
    let (status, runway) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/runway/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(runway["summary"]["total_cash"], "300000000");
    assert_eq!(runway["summary"]["net_cash"], "250000000");
    assert_eq!(runway["summary"]["runway_months"], "15.0");
    assert_eq!(runway["summary"]["reported_runway_months"], "15.0");
    assert_eq!(runway["summary"]["tier"], "watch");
    assert_eq!(runway["summary"]["dilution_1y_pct"], "10.00");

    // 6. Save pro-forma overrides (e.g. post-quarter raise -> 600M cash -> 30.0m Healthy)
    let (status, overridden) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/runway"),
        Some(json!({
            "override_cash": "600000000",
            "stated_runway_note": "Cash into 2029",
            "shelf_atm_notes": "$500M S-3ASR"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overridden["summary"]["cash_is_override"], true);
    assert_eq!(overridden["summary"]["runway_months"], "30.0");
    assert_eq!(overridden["summary"]["tier"], "healthy");

    // Re-syncing XBRL preserves manual overrides!
    let (status, after_resync) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/runway/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after_resync["summary"]["cash_is_override"], true);
    assert_eq!(after_resync["summary"]["total_cash"], "600000000");
    assert_eq!(
        after_resync["financials"]["stated_runway_note"],
        "Cash into 2029"
    );

    // 7. Manual SEC CIK override validation & save
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/external-ids/sec-cik"),
        Some(json!({ "cik": "not-digits" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, cik_res) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/external-ids/sec-cik"),
        Some(json!({ "cik": "1607678" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cik_res["cik"], "0001607678");

    // 8. Cross-portfolio Biotech Matrix returns VKTX with runway & filing count
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(matrix.as_array().unwrap().len(), 1);
    assert_eq!(matrix[0]["asset"]["ticker"], "VKTX");
    assert_eq!(matrix[0]["filing_count"], 2);
    assert_eq!(matrix[0]["runway"]["tier"], "healthy");
    assert_eq!(matrix[0]["cik"], "0001607678");

    // 9. Text-only override note edit preserves override_updated_at anchor
    let prev_override_ts = after_resync["financials"]["override_updated_at"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, note_only) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/runway"),
        Some(json!({
            "override_cash": "600000000",
            "stated_runway_note": "Cash into 2029 (updated note)",
            "shelf_atm_notes": "$500M S-3ASR"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        note_only["financials"]["override_updated_at"].as_str(),
        Some(prev_override_ts.as_str())
    );

    // 10. Changing CIK to a different issuer clears stale entity_name, synced_at, and filings
    let (status, new_cik) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/external-ids/sec-cik"),
        Some(json!({ "cik": "0000320193" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(new_cik["cik"], "0000320193");

    let (status, after_cik_change) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/filings"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after_cik_change["cik"], "0000320193");
    assert!(after_cik_change["entity_name"].is_null());
    assert!(after_cik_change["synced_at"].is_null());
    assert!(after_cik_change["filings"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn pipeline_trials_sync_catalysts_and_matrix_enrichment_flow() {
    use chrono::NaiveDate;

    use crate::app::server::ResearchServices;
    use crate::domain::research::{ClinicalTrialSearchHit, DatePrecision};
    use crate::market_data::AssetFundamentals;
    use crate::research_data::{
        ClinicalTrialsProvider, FilingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
    };

    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    // Hold VKTX so scope=held includes it, and cache market cap ($4B) + override cash ($200M) -> EV = $3.8B.
    store
        .upsert_transaction(
            &crate::domain::transaction::Transaction::new(
                portfolio.id(),
                aid,
                NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
                crate::domain::transaction::TransactionType::Buy {
                    quantity: dec!(10),
                    price: dec!(50),
                    fee: dec!(0),
                },
                None,
            )
            .unwrap(),
        )
        .unwrap();
    let mut f = AssetFundamentals::empty("VKTX", Utc::now());
    f.market_cap = Some(4_000_000_000);
    store.upsert_cached_fundamentals("VKTX", &f).unwrap();

    let updated_hit = ClinicalTrialSearchHit {
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 2 Study of VK2735".into(),
        sponsor: "Viking Therapeutics".into(),
        phase: "Phase 2".into(),
        overall_status: "ACTIVE_NOT_RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(180),
        primary_completion_date: NaiveDate::from_ymd_opt(2026, 9, 30),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: NaiveDate::from_ymd_opt(2027, 3, 31),
        protocol: None,
    };
    let mock = Arc::new(MockResearchProvider::new().with_trial(updated_hit));
    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<
            dyn crate::research_data::InstitutionalHoldingsProvider,
        >,
        ..ResearchServices::default()
    };

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Set $200M pro-forma cash so EV = $3.8B
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/runway"),
        Some(json!({ "override_cash": "200000000" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 2. Create lead DrugProgram -> risk-adj peak = 4B * 0.45 = 1.8B; 3x = 5.4B; 5.4 / 3.8 = 1.42x
    let (status, prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/programs"),
        Some(json!({
            "name": "VK2735",
            "modality": "peptide",
            "mechanism_of_action": "GLP-1/GIP dual agonist",
            "indication": "Obesity",
            "stage": "phase2",
            "is_lead": true,
            "peak_sales_usd": "4000000000",
            "probability_of_success": "45",
            "ownership_pct": "100",
            "peak_sales_multiple": "3.0"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let pid = prog["id"].as_str().unwrap().to_string();

    let (status, progs_res) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/programs"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(progs_res["valuation"]["lead_stage"], "phase2");
    assert_eq!(
        progs_res["valuation"]["enterprise_value_usd"],
        "3800000000.00"
    );
    assert_eq!(
        progs_res["valuation"]["total_pipeline_value_usd"],
        "5400000000.00"
    );
    assert_eq!(progs_res["valuation"]["pipeline_to_ev_ratio"], "1.42");

    // 3. Search ClinicalTrials.gov via mock provider
    let (status, hits) = send_json(
        &app,
        Method::GET,
        "/api/clinicaltrials/search?sponsor=Viking",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(hits[0]["nct_id"], "NCT06068946");

    // 4. Track trial with older status/date so sync produces a real diff!
    let (status, trial) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({
            "nct_id": "nct06068946",
            "program_id": pid,
            "brief_title": "VENTURE Phase 2",
            "phase": "Phase 2",
            "overall_status": "RECRUITING",
            "primary_completion_date": "2026-06-30",
            "primary_completion_precision": "month"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let tid = trial["id"].as_str().unwrap().to_string();

    // Duplicate NCT returns 409 Conflict
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({ "nct_id": "NCT06068946" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 5. Sync tracked trials -> detects status & primary completion shift!
    let (status, synced) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(synced["synced"], 1);
    assert_eq!(synced["changed"], 1);
    assert_eq!(synced["diffs"][0]["status_changed"], true);
    assert_eq!(synced["diffs"][0]["primary_completion_changed"], true);
    assert_eq!(synced["trials"][0]["prev_status"], "RECRUITING");
    assert_eq!(
        synced["trials"][0]["overall_status"],
        "ACTIVE_NOT_RECRUITING"
    );
    assert_eq!(
        synced["trials"][0]["prev_primary_completion_date"],
        "2026-06-30"
    );
    assert_eq!(synced["trials"][0]["primary_completion_date"], "2026-09-30");

    // 6. Create fuzzy Q3 2026 catalyst linked to program & trial
    let (status, cat) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/catalysts"),
        Some(json!({
            "title": "VENTURE Phase 2 Topline Readout",
            "catalyst_type": "phase2_readout",
            "date_precision": "quarter",
            "date_label": "Q3 2026",
            "impact": "binary",
            "program_id": pid,
            "trial_id": tid
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(cat["target_date"], "2026-09-30");
    assert_eq!(cat["date_label"], "Q3 2026");
    let cid = cat["id"].as_str().unwrap().to_string();

    // Cross-portfolio catalyst endpoint returns VKTX under scope=held with program & trial links
    let (status, cross) = send_json(
        &app,
        Method::GET,
        "/api/catalysts?scope=held&impact=binary",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cross.as_array().unwrap().len(), 1);
    assert_eq!(cross[0]["asset"]["ticker"], "VKTX");
    assert_eq!(cross[0]["program_name"], "VK2735");
    assert_eq!(cross[0]["trial_nct_id"], "NCT06068946");

    // Biotech Matrix exposes lead_stage, pipeline_to_ev_ratio, and next_catalyst!
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(matrix[0]["lead_stage"], "phase2");
    assert_eq!(matrix[0]["program_count"], 1);
    assert_eq!(matrix[0]["trial_count"], 1);
    assert_eq!(matrix[0]["pipeline_to_ev_ratio"], "1.42");
    assert_eq!(matrix[0]["next_catalyst"]["date_label"], "Q3 2026");

    // Update catalyst outcome -> Hit
    let (status, updated_cat) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/catalysts/{cid}"),
        Some(json!({ "outcome": "hit", "outcome_notes": "14.7% mean weight loss" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated_cat["outcome"], "hit");
    assert_eq!(updated_cat["outcome_notes"], "14.7% mean weight loss");

    // Delete catalyst -> 204
    let (status, _) = send_json(&app, Method::DELETE, &format!("/api/catalysts/{cid}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn pipeline_patch_clears_nullable_fields_and_validates_inputs() {
    use crate::app::server::ResearchServices;
    use crate::research_data::{
        ClinicalTrialsProvider, FilingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
    };

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    let mock = Arc::new(MockResearchProvider::new());
    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<
            dyn crate::research_data::InstitutionalHoldingsProvider,
        >,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // Create program with optional fields populated, then PATCH them explicitly to null
    let (status, prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/programs"),
        Some(json!({
            "name": "VK2735",
            "partner_name": "BigPharma",
            "peak_sales_usd": "4000000000",
            "probability_of_success": "45",
            "ownership_pct": "80",
            "peak_sales_multiple": "3.5"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let pid = prog["id"].as_str().unwrap().to_string();

    let (status, cleared_prog) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/programs/{pid}"),
        Some(json!({
            "partner_name": null,
            "peak_sales_usd": null,
            "probability_of_success": null,
            "ownership_pct": null,
            "peak_sales_multiple": null
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cleared_prog["partner_name"].is_null());
    assert!(cleared_prog["peak_sales_usd"].is_null());
    assert!(cleared_prog["probability_of_success"].is_null());
    assert!(cleared_prog["ownership_pct"].is_null());
    assert!(cleared_prog["peak_sales_multiple"].is_null());

    // Negative enrollment rejected (400); nonexistent NCT auto-fetch returns 404
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({
            "nct_id": "NCT06068946",
            "brief_title": "Bad enrollment",
            "enrollment": -10
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({ "nct_id": "NCT99999999" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Track trial linked to program, then unlink via PATCH { "program_id": null }
    let (status, trial) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({
            "nct_id": "NCT06068946",
            "program_id": pid,
            "brief_title": "VENTURE Phase 2",
            "overall_status": "RECRUITING"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let tid = trial["id"].as_str().unwrap().to_string();
    assert_eq!(trial["program_id"], pid);

    let (status, unlinked_trial) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/trials/{tid}"),
        Some(json!({ "program_id": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(unlinked_trial["program_id"].is_null());

    // Create catalyst linked to program & trial, then unlink both via null & re-bucket precision
    let (status, cat) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/catalysts"),
        Some(json!({
            "title": "Topline",
            "date_precision": "exact",
            "target_date": "2026-08-15",
            "program_id": pid,
            "trial_id": tid
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cid = cat["id"].as_str().unwrap().to_string();

    let (status, updated_cat) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/catalysts/{cid}"),
        Some(json!({
            "date_precision": "quarter",
            "program_id": null,
            "trial_id": null
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated_cat["date_label"], "Q3 2026");
    assert_eq!(updated_cat["target_date"], "2026-09-30");
    assert!(updated_cat["program_id"].is_null());
    assert!(updated_cat["trial_id"].is_null());

    // Invalid date_label even when target_date is supplied -> 400
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/catalysts"),
        Some(json!({
            "title": "Bad window",
            "date_precision": "quarter",
            "date_label": "Q9 2026",
            "target_date": "2026-08-15"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Invalid scope, negative days, and overflowing days return 400 instead of silently passing/panicking
    let (status, _) = send_json(&app, Method::GET, "/api/catalysts?scope=bogus", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(&app, Method::GET, "/api/catalysts?days=-5", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(&app, Method::GET, "/api/catalysts?days=999999999", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn hedge_funds_13f_sync_diff_consensus_ownership_and_matrix() {
    use chrono::{NaiveDate, Utc};

    use crate::app::server::ResearchServices;
    use crate::domain::funds::{CusipTickerMapping, FundSearchHit, PutCall};
    use crate::domain::research::BiotechFinancials;
    use crate::research_data::{
        ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
        InstitutionalHoldingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
    };

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();

    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let wl = store.get_or_create_default_watchlist().unwrap();
    store.add_watchlist_member(wl.id, vktx.id()).unwrap();
    store
        .upsert_biotech_financials(&BiotechFinancials {
            asset_id: vktx.id(),
            reporting_currency: "USD".into(),
            cash_and_equivalents: Some(dec!(800_000_000)),
            marketable_securities: None,
            total_debt: None,
            quarterly_operating_burn: Some(dec!(40_000_000)),
            rd_expense_ttm: None,
            shares_outstanding: Some(dec!(100_000_000)),
            shares_1y_ago: None,
            shares_3y_ago: None,
            period_end_date: NaiveDate::from_ymd_opt(2025, 12, 31),
            xbrl_synced_at: None,
            override_cash: None,
            override_debt: None,
            override_quarterly_burn: None,
            stated_runway_note: None,
            shelf_atm_notes: None,
            override_updated_at: None,
        })
        .unwrap();

    let baker = store.find_tracked_fund("Baker Bros").unwrap().unwrap();
    let ra = store.find_tracked_fund("RA Capital").unwrap().unwrap();

    let mock = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_13f_filings(
                "0001263508",
                vec![
                    Fetched13fFiling {
                        accession_number: "0001263508-25-000010".into(),
                        period_of_report: NaiveDate::from_ymd_opt(2025, 9, 30).unwrap(),
                        filing_date: NaiveDate::from_ymd_opt(2025, 11, 14).unwrap(),
                        is_amendment: false,
                        amendment_type: None,
                        holdings: vec![
                            Fetched13fHolding {
                                cusip: "92686J106".into(),
                                put_call: PutCall::Equity,
                                issuer_name: "VIKING THERAPEUTICS INC".into(),
                                title_of_class: "COM".into(),
                                shares: dec!(2_000_000),
                                value_usd: dec!(100_000_000),
                            },
                            Fetched13fHolding {
                                cusip: "111111111".into(),
                                put_call: PutCall::Equity,
                                issuer_name: "EXITED BIO".into(),
                                title_of_class: "COM".into(),
                                shares: dec!(500_000),
                                value_usd: dec!(20_000_000),
                            },
                        ],
                    },
                    Fetched13fFiling {
                        accession_number: "0001263508-26-000011".into(),
                        period_of_report: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
                        filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
                        is_amendment: false,
                        amendment_type: None,
                        holdings: vec![
                            Fetched13fHolding {
                                cusip: "92686J106".into(),
                                put_call: PutCall::Equity,
                                issuer_name: "VIKING THERAPEUTICS INC".into(),
                                title_of_class: "COM".into(),
                                shares: dec!(3_000_000),
                                value_usd: dec!(180_000_000),
                            },
                            Fetched13fHolding {
                                cusip: "222222222".into(),
                                put_call: PutCall::Equity,
                                issuer_name: "UNMAPPED BIOTECH".into(),
                                title_of_class: "COM".into(),
                                shares: dec!(1_000_000),
                                value_usd: dec!(20_000_000),
                            },
                        ],
                    },
                ],
            )
            .with_13f_filings(
                "0001346824",
                vec![Fetched13fFiling {
                    accession_number: "0001346824-26-000001".into(),
                    period_of_report: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
                    filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
                    is_amendment: false,
                    amendment_type: None,
                    holdings: vec![Fetched13fHolding {
                        cusip: "92686J106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "VIKING THERAPEUTICS INC".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(2_000_000),
                        value_usd: dec!(120_000_000),
                    }],
                }],
            )
            .with_cusip_mapping(CusipTickerMapping {
                cusip: "92686J106".into(),
                ticker: Some("VKTX".into()),
                exchange: Some("US".into()),
                figi: Some("BBG0063Q".into()),
                name: Some("VIKING THERAPEUTICS INC".into()),
                source: "openfigi".into(),
                updated_at: Utc::now(),
            })
            .with_manager_hits(vec![FundSearchHit {
                cik: "0001657335".into(),
                name: "AVIDITY PARTNERS MANAGEMENT LP".into(),
            }]),
    );

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Pre-seeded funds list
    let (status, funds) = send_json(&app, Method::GET, "/api/funds", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(funds.as_array().unwrap().len(), 9);

    // 2. Search SEC managers
    let (status, hits) = send_json(&app, Method::GET, "/api/funds/search?q=avidity", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hits[0]["cik"], "0001657335");

    // 3. Create & delete custom fund (+ duplicate 409)
    let (status, created) = send_json(
        &app,
        Method::POST,
        "/api/funds",
        Some(json!({
            "cik": "1657335",
            "name": "Avidity Partners Management LP",
            "short_name": "Avidity"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["cik"], "0001657335");
    let custom_id = created["id"].as_str().unwrap();

    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/funds",
        Some(json!({ "cik": "0001657335", "name": "Dup" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/funds/{custom_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // 4. Sync Baker Bros & RA Capital
    let (status, sync1) = send_json(
        &app,
        Method::POST,
        &format!("/api/funds/{}/sync", baker.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync1["filings_synced"], 2);
    assert_eq!(sync1["quarters_synced"], 2);
    assert_eq!(sync1["cusips_resolved"], 1);
    assert_eq!(sync1["unmapped_cusips"], 2); // 111111111 + 222222222

    let (status, sync2) = send_json(
        &app,
        Method::POST,
        &format!("/api/funds/{}/sync", ra.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync2["filings_synced"], 1);

    // 5. Baker Bros holdings QoQ diff
    let (status, h_resp) = send_json(
        &app,
        Method::GET,
        &format!("/api/funds/{}/holdings", baker.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(h_resp["available_periods"].as_array().unwrap().len(), 2);
    assert_eq!(h_resp["summary"]["added_count"], 1);
    assert_eq!(h_resp["summary"]["new_count"], 1);
    assert_eq!(h_resp["summary"]["exited_count"], 1);
    let vktx_row = h_resp["summary"]["holdings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["cusip"] == "92686J106")
        .unwrap();
    assert_eq!(vktx_row["action"], "added");
    assert_eq!(vktx_row["share_delta_pct"], "50.00");
    assert_eq!(
        vktx_row["portfolio_weight_pct"]
            .as_str()
            .unwrap()
            .parse::<Decimal>()
            .unwrap(),
        dec!(90)
    );

    // 6. Manual CUSIP override maps 222222222 -> UNMP
    let (status, mapped) = send_json(
        &app,
        Method::PUT,
        "/api/funds/cusip-map/222222222",
        Some(json!({ "ticker": "unmp", "exchange": "NASDAQ" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mapped["ticker"], "UNMP");
    assert_eq!(mapped["source"], "manual");

    // 7. Smart Money Consensus ranks VKTX #1 with 2 tracked funds
    let (status, consensus) = send_json(&app, Method::GET, "/api/funds/consensus", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(consensus["synced_funds_count"], 2);
    assert_eq!(consensus["rows"][0]["ticker"], "VKTX");
    assert_eq!(consensus["rows"][0]["holders_count"], 2);

    // 8. Per-ticker fund ownership includes % of shares outstanding (5M / 100M = 5.00%)
    let (status, own) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{}/fund-ownership", vktx.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(own["holders_count"], 2);
    assert_eq!(own["added_or_new_count"], 1);
    assert_eq!(own["total_pct_of_shares_outstanding"], "5.00");

    // 9. Biotech Matrix includes tracked_funds_count & tracked_funds_added_count
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    let row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["ticker"] == "VKTX")
        .unwrap();
    assert_eq!(row["tracked_funds_count"], 2);
    assert_eq!(row["tracked_funds_added_count"], 1);

    // 10. Repeat sync skips already-cached accessions (`filings_synced == 0`).
    let (status, resync) = send_json(
        &app,
        Method::POST,
        &format!("/api/funds/{}/sync", baker.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resync["filings_synced"], 0);

    // 11. PATCH enabled=false excludes RA Capital from consensus & ownership.
    let (status, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/funds/{}", ra.id),
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["enabled"], false);

    let (status, own_after_disable) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{}/fund-ownership", vktx.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(own_after_disable["holders_count"], 1);

    // 12. Clearing CUSIP mapping unlinks VKTX across ownership & matrix.
    let (status, cleared) = send_json(
        &app,
        Method::PUT,
        "/api/funds/cusip-map/92686J106",
        Some(json!({ "ticker": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cleared["ticker"].is_null());

    let (status, own_cleared) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{}/fund-ownership", vktx.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(own_cleared["holders_count"], 0);

    // 13. Validation & error status codes (400 invalid ticker, 400 invalid CIK search, 404 missing period on unsynced fund).
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/funds/cusip-map/92686J106",
        Some(json!({ "ticker": "BAD TICKER!" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(&app, Method::GET, "/api/funds/search?q=0000000000", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let orbimed = funds
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["short_name"] == "OrbiMed")
        .unwrap();
    let (status, _) = send_json(
        &app,
        Method::GET,
        &format!(
            "/api/funds/{}/holdings?period=2025-12-31",
            orbimed["id"].as_str().unwrap()
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn fund_sync_persists_filings_with_warning_when_openfigi_fails() {
    use chrono::NaiveDate;

    use crate::app::server::ResearchServices;
    use crate::domain::funds::PutCall;
    use crate::research_data::{
        ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
        InstitutionalHoldingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
    };

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();
    let baker = store.find_tracked_fund("Baker Bros").unwrap().unwrap();

    let mock = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_13f_filings(
                "0001263508",
                vec![Fetched13fFiling {
                    accession_number: "0001263508-26-000099".into(),
                    period_of_report: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
                    filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
                    is_amendment: false,
                    amendment_type: None,
                    holdings: vec![Fetched13fHolding {
                        cusip: "92686J106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "VIKING THERAPEUTICS INC".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(1_000_000),
                        value_usd: dec!(50_000_000),
                    }],
                }],
            )
            .with_cusip_error("OpenFIGI rate limit exceeded (HTTP 429)"),
    );

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    let (status, sync_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/funds/{}/sync", baker.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync_res["filings_synced"], 1);
    assert_eq!(sync_res["cusips_resolved"], 0);
    assert_eq!(sync_res["unmapped_cusips"], 1);
    assert!(
        sync_res["cusip_warning"]
            .as_str()
            .is_some_and(|w| w.contains("429"))
    );
}

#[tokio::test]
async fn phase_6e_prs_alerts_policies_channels_digest_settings_and_dossier_export() {
    use crate::app::server::ResearchServices;
    use crate::domain::alerts::PressRelease;
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision,
    };
    use crate::ids::CatalystId;
    use crate::research_data::{MockResearchProvider, PressReleaseProvider};

    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    // Hold VKTX so it is classified as AlertScope::Held (Priority 1)
    let buy = Transaction::new(
        portfolio.id(),
        aid,
        Utc::now().date_naive(),
        TransactionType::buy(dec!(100), dec!(40)).unwrap(),
        None,
    )
    .unwrap();
    store.upsert_transaction(&buy).unwrap();

    // Add an upcoming catalyst tomorrow (1d -> Held promotes WeeklyDigest to InstantPush)
    let now = Utc::now();
    let tomorrow = now.date_naive() + chrono::Duration::days(1);
    store
        .create_catalyst(&Catalyst {
            id: CatalystId::new(),
            asset_id: aid,
            program_id: None,
            trial_id: None,
            title: "Phase 3 VANQUISH readout".into(),
            catalyst_type: CatalystType::Phase3Readout,
            date_precision: DatePrecision::Exact,
            target_date: tomorrow,
            date_label: tomorrow.to_string(),
            impact: CatalystImpact::Binary,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    // Configure mock press releases
    let pr1 = PressRelease {
        asset_id: aid,
        guid: "pr-baseline".into(),
        source: "GlobeNewswire".into(),
        title: "FDA Grants Fast Track Designation".into(),
        url: Some("https://example.com/pr1".into()),
        published_at: now - chrono::Duration::hours(2),
        is_material_pr: true,
        fetched_at: now,
    };
    let mock = Arc::new(MockResearchProvider::new().with_press_releases(aid, vec![pr1.clone()]));
    let services = ResearchServices {
        press_releases: Arc::clone(&mock) as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Save custom Company IR RSS URL & reject bad URL scheme
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/feed"),
        Some(json!({ "ir_rss_url": "file:///etc/passwd" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, feed_body) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/feed"),
        Some(json!({ "ir_rss_url": "https://ir.vikingtherapeutics.com/rss" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        feed_body["ir_rss_url"],
        "https://ir.vikingtherapeutics.com/rss"
    );

    // 2. First PR sync is a silent baseline (0 alerts created)
    let (status, sync_body) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/press-releases/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync_body["was_first_sync"], true);
    assert_eq!(sync_body["inserted_count"], 1);
    assert_eq!(sync_body["alerts_created"], 0);

    let (status, prs_body) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/press-releases"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(prs_body["press_releases"].as_array().unwrap().len(), 1);

    // 3. Alert Policies GET & PUT
    let (status, pol_body) = send_json(&app, Method::GET, "/api/alert-policies", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        pol_body["policies"].as_array().unwrap().len(),
        crate::domain::alerts::AlertKind::ALL.len()
    );

    let (status, pol_upd) = send_json(
        &app,
        Method::PUT,
        "/api/alert-policies",
        Some(json!({
            "policies": [
                { "alert_kind": "price_spike", "held_mode": "instant_push", "watchlist_mode": "in_app" }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        pol_upd["policies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["alert_kind"] == "price_spike" && p["watchlist_mode"] == "in_app")
    );

    // 4. Notification Channels CRUD + secret masking + preservation on PATCH
    let (status, ch_body) = send_json(
        &app,
        Method::POST,
        "/api/notification-channels",
        Some(json!({
            "name": "Phone ntfy",
            "kind": "ntfy",
            "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome-test\",\"token\":\"tk_supersecret_9999\"}",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let ch_id = ch_body["id"].as_str().unwrap().to_string();
    assert!(
        ch_body["config_json"]
            .as_str()
            .unwrap()
            .contains("****9999")
    );
    assert!(
        !ch_body["config_json"]
            .as_str()
            .unwrap()
            .contains("supersecret")
    );

    let (status, ch_upd) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/notification-channels/{ch_id}"),
        Some(json!({
            "name": "Phone ntfy renamed",
            "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome-test-2\",\"token\":\"  ****9999  \"}",
            "enabled": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ch_upd["name"], "Phone ntfy renamed");
    assert_eq!(ch_upd["enabled"], false);
    assert!(ch_upd["config_json"].as_str().unwrap().contains("****9999"));
    // Verify the persisted secret in SQLite was preserved verbatim (not overwritten with "****9999")
    let ch_uuid = ch_id.parse().expect("valid channel id");
    let raw_ch = state
        .store_arc()
        .lock()
        .unwrap()
        .get_notification_channel(ch_uuid)
        .unwrap()
        .expect("channel exists in DB");
    assert!(
        raw_ch.config_json.contains("tk_supersecret_9999"),
        "PATCH must preserve raw DB secret, got: {}",
        raw_ch.config_json
    );
    assert!(!raw_ch.config_json.contains("****9999"));

    // 5. Run alert check (emits 1d catalyst alert with InstantPush for Held)
    let (status, check_body) = send_json(
        &app,
        Method::POST,
        "/api/alerts/check",
        Some(json!({ "notify": false, "sync_feeds": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(check_body["new_alerts"].as_u64().unwrap() >= 1);

    // Re-running check is idempotent (0 new deduped alerts)
    let (status, check2) = send_json(
        &app,
        Method::POST,
        "/api/alerts/check",
        Some(json!({ "notify": false, "sync_feeds": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(check2["new_alerts"], 0);

    // List alerts & mark all read
    let (status, alerts_body) = send_json(&app, Method::GET, "/api/alerts", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(alerts_body["unread_count"].as_u64().unwrap() >= 1);
    let alert_id = alerts_body["alerts"][0]["id"].as_str().unwrap();

    let (status, read_one) = send_json(
        &app,
        Method::POST,
        &format!("/api/alerts/{alert_id}/read"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read_one["marked"], 1);

    let (status, read_all) = send_json(&app, Method::POST, "/api/alerts/read-all", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read_all["unread_count"], 0);

    // 6. Weekly Digest preview includes VKTX under Held section
    let (status, digest_body) =
        send_json(&app, Method::GET, "/api/alerts/digest?days=7", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        digest_body["digest"]["held"]["catalysts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        digest_body["markdown"]
            .as_str()
            .unwrap()
            .contains("Portfolio Holdings")
    );
    assert!(digest_body["markdown"].as_str().unwrap().contains("VKTX"));

    // 7. Extended Settings PUT & validation
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "weekly_digest_timezone": "Not/A_Zone" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, settings_body) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "weekly_digest_day": "monday",
            "weekly_digest_time": "08:30",
            "weekly_digest_timezone": "Europe/Lisbon",
            "price_spike_held_pct": "12"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        settings_body["weekly_digest_timezone"]["value"],
        "Europe/Lisbon"
    );
    assert_eq!(settings_body["price_spike_held_pct"]["value"], "12");

    // 8. Dossier Export (Markdown & JSON)
    let md_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/assets/{aid}/dossier?format=md"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(md_resp.status(), StatusCode::OK);
    let md_bytes = to_bytes(md_resp.into_body(), usize::MAX).await.unwrap();
    let md_text = String::from_utf8(md_bytes.to_vec()).unwrap();
    assert!(md_text.contains("# VKTX — Viking Therapeutics (NASDAQ)"));
    assert!(md_text.contains("Phase 3 VANQUISH readout"));
    assert!(md_text.contains("FDA Grants Fast Track Designation"));

    let (status, json_dossier) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/dossier?format=json"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_dossier["asset"]["ticker"], "VKTX");
    assert_eq!(json_dossier["catalysts"].as_array().unwrap().len(), 1);
    assert_eq!(json_dossier["press_releases"].as_array().unwrap().len(), 1);

    // 9. Delete notification channel
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/notification-channels/{ch_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn phase_6e_pr6_review_regressions() {
    use crate::app::server::ResearchServices;
    use crate::domain::research::{AssetExternalId, FilingCategory, PROVIDER_SEC_CIK, SecFiling};
    use crate::research_data::{FilingsProvider, FilingsSyncResult, MockResearchProvider};

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();
    let buy = Transaction::new(
        portfolio.id(),
        aid,
        Utc::now().date_naive(),
        TransactionType::buy(dec!(10), dec!(40)).unwrap(),
        None,
    )
    .unwrap();
    store.upsert_transaction(&buy).unwrap();

    // Pre-seed CIK row WITHOUT `filings_synced_at` (simulates PUT /cik or sync_runway before first filings sync)
    let now = Utc::now();
    store
        .upsert_asset_external_id(&AssetExternalId {
            asset_id: aid,
            provider: PROVIDER_SEC_CIK.to_string(),
            external_id: "0001607678".to_string(),
            metadata_json: Some(json!({ "entity_name": "Viking Therapeutics" }).to_string()),
            synced_at: now,
        })
        .unwrap();

    let filing = SecFiling {
        asset_id: aid,
        accession_number: "0001607678-26-000010".into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: now.date_naive(),
        report_date: Some(now.date_naive()),
        primary_document: Some("vktx-8k.htm".into()),
        description: Some("Item 8.01 Other Events".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000010/vktx-8k.htm"
            .into(),
        source: "sec_edgar".into(),
        items: vec!["8.01".into()],
    };
    let mock = Arc::new(MockResearchProvider::new().with_filings(
        aid,
        FilingsSyncResult {
            cik: "0001607678".into(),
            entity_name: Some("Viking Therapeutics".into()),
            filings: vec![filing],
        },
    ));
    let services = ResearchServices {
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. AlertPolicy serde wire names accept sec_material_8k and fund_13f_update
    let (status, pol_upd) = send_json(
        &app,
        Method::PUT,
        "/api/alert-policies",
        Some(json!({
            "policies": [
                { "alert_kind": "sec_material_8k", "held_mode": "instant_push", "watchlist_mode": "in_app" },
                { "alert_kind": "fund_13f_update", "held_mode": "weekly_digest", "watchlist_mode": "off" }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let policies = pol_upd["policies"].as_array().unwrap();
    assert!(
        policies
            .iter()
            .any(|p| p["alert_kind"] == "sec_material_8k" && p["watchlist_mode"] == "in_app")
    );
    assert!(
        policies
            .iter()
            .any(|p| p["alert_kind"] == "fund_13f_update" && p["watchlist_mode"] == "off")
    );

    // 2. POST /api/notification-channels rejects masked secret placeholders
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/notification-channels",
        Some(json!({
            "name": "Bad masked",
            "kind": "ntfy",
            "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome\",\"token\":\"****9999\"}",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 3. PUT /api/settings validates atomically (invalid later field does not persist earlier field),
    //    rejects comma-only pr_keywords, and canonicalizes day/time
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "price_spike_held_pct": "25",
            "weekly_digest_timezone": "Invalid/Zone"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, after_fail) = send_json(&app, Method::GET, "/api/settings", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(
        after_fail["price_spike_held_pct"]["value"], "25",
        "failed PUT /api/settings must not partially persist earlier valid fields"
    );

    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "pr_keywords": " , , , " })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, canon) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "weekly_digest_day": "MONDAY",
            "weekly_digest_time": "8:5"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(canon["weekly_digest_day"]["value"], "monday");
    assert_eq!(canon["weekly_digest_time"]["value"], "08:05");

    // 4. Digest days query rejects out-of-range values instead of silently clamping
    let (status, _) = send_json(&app, Method::GET, "/api/alerts/digest?days=0", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send_json(&app, Method::GET, "/api/alerts/digest?days=91", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 5. Feed URL validation blocks private/loopback hosts and allows hex-letter public domains
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/feed"),
        Some(json!({ "ir_rss_url": "http://127.0.0.1:8080/rss" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/feed"),
        Some(json!({ "ir_rss_url": "https://cafe.de/rss" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 6. First filings sync is silent even when CIK row pre-existed, and alert check does not re-emit baseline
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, check_body) = send_json(
        &app,
        Method::POST,
        "/api/alerts/check",
        Some(json!({ "notify": false, "sync_feeds": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        check_body["new_alerts"], 0,
        "first SEC filings sync baseline must not emit alerts on subsequent alert check"
    );
}

#[tokio::test]
async fn pr8_regressions_debt_override_preserves_anchor_and_shared_symbol_cache_lookup() {
    use crate::domain::research::{AssetThesis, BiotechFinancials, Conviction, ThesisStance};
    use crate::market_data::{AssetFundamentals, QuoteSummary};

    let store = Store::open_in_memory().unwrap();
    let a1 = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk NYSE",
        "NYSE",
        Currency::Usd,
        AssetType::Stock,
    );
    let a2 = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk ARCA",
        "ARCA",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&a1).unwrap();
    store.upsert_asset(&a2).unwrap();

    // Seed a historical pro-forma cash override anchored 90 days ago on a1.
    let old_anchor = Utc::now() - Duration::days(90);
    let mut fin = BiotechFinancials::empty(a1.id(), "USD");
    fin.override_cash = Some(dec!(300_000_000));
    fin.override_quarterly_burn = Some(dec!(60_000_000));
    fin.override_updated_at = Some(old_anchor);
    store.upsert_biotech_financials(&fin).unwrap();

    // Seed financials and theses on both assets so they appear in Biotech Matrix and Research Overview.
    let mut fin2 = BiotechFinancials::empty(a2.id(), "USD");
    fin2.cash_and_equivalents = Some(dec!(100_000_000));
    store.upsert_biotech_financials(&fin2).unwrap();

    let now = Utc::now();
    for aid in [a1.id(), a2.id()] {
        store
            .upsert_thesis(&AssetThesis {
                asset_id: aid,
                stance: ThesisStance::Bullish,
                conviction: Conviction::High,
                fair_value: Some(dec!(150)),
                body_md: "GLP-1 leader".into(),
                updated_at: now,
            })
            .unwrap();
    }

    let wl = store.get_or_create_default_watchlist().unwrap();
    store.add_watchlist_member(wl.id, a1.id()).unwrap();
    store.add_watchlist_member(wl.id, a2.id()).unwrap();
    store
        .upsert_cached_quote("NVO", &QuoteSummary::from_price("NVO", dec!(125.00), now))
        .unwrap();
    store
        .upsert_cached_fundamentals(
            "NVO",
            &AssetFundamentals {
                symbol: "NVO".into(),
                as_of: now,
                market_cap: Some(500_000_000_000),
                ..AssetFundamentals::empty("NVO", now)
            },
        )
        .unwrap();

    let state = AppState::new(store, sample_provider(), Duration::minutes(15));
    let app = router(state.clone());

    // 1. Updating override_debt alone must NOT reset override_updated_at (cash_out_date anchor).
    let (status, put_body) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{}/runway", a1.id()),
        Some(json!({
            "override_cash": "300000000",
            "override_debt": "50000000",
            "override_quarterly_burn": "60000000"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(put_body["summary"]["total_debt"], "50000000");
    assert_eq!(put_body["summary"]["debt_is_override"], true);
    let updated_at_str = put_body["financials"]["override_updated_at"]
        .as_str()
        .unwrap();
    let updated_at = chrono::DateTime::parse_from_rfc3339(updated_at_str)
        .unwrap()
        .with_timezone(&Utc);
    assert_eq!(
        updated_at.date_naive(),
        old_anchor.date_naive(),
        "editing override_debt alone must not shift override_updated_at"
    );

    // 2. Both assets sharing market_symbol "NVO" receive cached quote and fundamentals
    //    in both /api/research/matrix and /api/research/overview.
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    let m_rows = matrix.as_array().unwrap();
    assert_eq!(m_rows.len(), 2);
    for row in m_rows {
        assert_eq!(row["quote"]["price"], "125.00");
        assert_eq!(row["fundamentals"]["market_cap"], 500_000_000_000_u64);
    }

    let (status, overview) = send_json(&app, Method::GET, "/api/research/overview", None).await;
    assert_eq!(status, StatusCode::OK);
    let o_rows = overview.as_array().unwrap();
    assert_eq!(o_rows.len(), 2);
    for row in o_rows {
        assert_eq!(row["quote"]["price"], "125.00");
        assert_eq!(row["fundamentals"]["market_cap"], 500_000_000_000_u64);
    }
}

#[tokio::test]
async fn command_palette_index_returns_local_assets_catalysts_funds_and_alerts() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();

    let nvda = Asset::new(
        Ticker::new("NVDA"),
        "NVIDIA Corporation",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let vrtx = Asset::new(
        Ticker::new("VRTX"),
        "Vertex Pharmaceuticals",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let bio_cat = Asset::new(
        Ticker::new("BMRN"),
        "BioMarin Pharmaceutical",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&nvda).unwrap();
    store.upsert_asset(&vrtx).unwrap();
    store.upsert_asset(&bio_cat).unwrap();

    // Hold NVDA and watchlist VRTX
    let tx = Transaction::new(
        portfolio.id(),
        nvda.id(),
        Utc::now().date_naive(),
        TransactionType::Buy {
            quantity: dec!(10),
            price: dec!(120.00),
            fee: dec!(0),
        },
        None,
    )
    .unwrap();
    store.upsert_transaction(&tx).unwrap();
    store.add_to_watchlist(vrtx.id()).unwrap();

    // Seed cached quote for VRTX
    store
        .upsert_cached_quote(
            "VRTX",
            &QuoteSummary {
                symbol: "VRTX".into(),
                price: dec!(547.34),
                previous_close: Some(dec!(532.74)),
                day_change: Some(dec!(14.60)),
                day_change_pct: Some(dec!(2.74)),
                day_high: None,
                day_low: None,
                fifty_two_week_high: None,
                fifty_two_week_low: None,
                volume: None,
                as_of: Utc::now(),
            },
        )
        .unwrap();

    let app = router(AppState::new(
        store,
        sample_provider(),
        Duration::minutes(15),
    ));

    // Add a drug program, clinical trial, and upcoming PDUFA catalyst for VRTX
    let (status, prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{}/programs", vrtx.id()),
        Some(json!({
            "name": "VX-548 (Suzetrigine)",
            "stage": "phase3",
            "is_lead": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let program_id = prog["id"].as_str().unwrap().to_string();

    let (status, trial) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{}/trials", vrtx.id()),
        Some(json!({
            "nct_id": "NCT05558410",
            "program_id": program_id,
            "brief_title": "Phase 3 Acute Pain Study",
            "phase": "PHASE3",
            "overall_status": "ACTIVE_NOT_RECRUITING"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let trial_id = trial["id"].as_str().unwrap().to_string();

    let earnings_date = (Utc::now().date_naive() + Duration::days(5))
        .format("%Y-%m-%d")
        .to_string();
    let pdufa_date = (Utc::now().date_naive() + Duration::days(14))
        .format("%Y-%m-%d")
        .to_string();

    // Add an earlier non-biotech catalyst + later biotech catalyst on BMRN (with no programs/trials)
    // to verify `has_biotech` inspects all upcoming catalysts rather than only the earliest one.
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{}/catalysts", bio_cat.id()),
        Some(json!({
            "title": "Q4 Earnings Release",
            "catalyst_type": "earnings",
            "date_precision": "exact",
            "target_date": earnings_date,
            "impact": "medium",
            "outcome": "upcoming"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{}/catalysts", bio_cat.id()),
        Some(json!({
            "title": "Phase 2 Top-Line Readout",
            "catalyst_type": "phase2_readout",
            "date_precision": "exact",
            "target_date": pdufa_date,
            "impact": "high",
            "outcome": "upcoming"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, cat) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{}/catalysts", vrtx.id()),
        Some(json!({
            "title": "VX-548 PDUFA Decision",
            "catalyst_type": "pdufa",
            "date_precision": "exact",
            "target_date": pdufa_date,
            "impact": "binary",
            "outcome": "upcoming",
            "program_id": program_id,
            "trial_id": trial_id
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cat_id = cat["id"].as_str().unwrap().to_string();

    // Add a custom tracked 13F fund (in addition to seeded specialist funds)
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/funds",
        Some(json!({
            "cik": "0009999999",
            "name": "Custom Biotech Capital LP",
            "short_name": "Custom Bio",
            "category": "biotech_specialist"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, body) = send_json(&app, Method::GET, "/api/command-palette", None).await;
    assert_eq!(status, StatusCode::OK);

    let assets = body["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 3);

    let nvda_entry = assets
        .iter()
        .find(|a| a["asset_id"] == nvda.id().to_string())
        .unwrap();
    assert_eq!(nvda_entry["is_held"], true);
    assert_eq!(nvda_entry["has_biotech"], false);

    let bmrn_entry = assets
        .iter()
        .find(|a| a["asset_id"] == bio_cat.id().to_string())
        .unwrap();
    assert_eq!(bmrn_entry["has_biotech"], true);
    assert_eq!(bmrn_entry["next_catalyst_type"], "earnings");

    let vrtx_entry = assets
        .iter()
        .find(|a| a["asset_id"] == vrtx.id().to_string())
        .unwrap();
    assert_eq!(vrtx_entry["is_watchlisted"], true);
    assert_eq!(vrtx_entry["has_biotech"], true);
    assert_eq!(vrtx_entry["lead_stage"], "phase3");
    assert_eq!(vrtx_entry["next_catalyst_type"], "pdufa");
    assert_eq!(vrtx_entry["program_names"][0], "VX-548 (Suzetrigine)");
    assert_eq!(vrtx_entry["trial_nct_ids"][0], "NCT05558410");
    assert_eq!(vrtx_entry["cached_quote"]["price"], "547.34");

    let catalysts = body["catalysts"].as_array().unwrap();
    assert_eq!(catalysts.len(), 3);
    assert_eq!(catalysts[0]["symbol"], "BMRN");
    assert_eq!(catalysts[0]["days_until"], 5);
    let vrtx_cat = catalysts
        .iter()
        .find(|c| c["id"] == cat_id)
        .expect("expected VRTX PDUFA catalyst");
    assert_eq!(vrtx_cat["symbol"], "VRTX");
    assert_eq!(vrtx_cat["title"], "VX-548 PDUFA Decision");
    assert_eq!(vrtx_cat["program_name"], "VX-548 (Suzetrigine)");
    assert_eq!(vrtx_cat["trial_nct_id"], "NCT05558410");
    assert_eq!(vrtx_cat["days_until"], 14);

    let funds = body["funds"].as_array().unwrap();
    assert!(
        funds.iter().any(|f| f["short_name"] == "Custom Bio"),
        "expected custom tracked fund in palette index"
    );
    assert_eq!(body["unread_alerts"], 0);
}

#[tokio::test]
async fn pr14_note_link_validation_dynamic_fx_caching_and_auto_sync_settings() {
    use chrono::Utc;
    use rust_decimal::dec;

    use crate::app::server::{ResearchServices, sync_asset_filings_inner};
    use crate::domain::research::{FilingCategory, SecFiling};
    use crate::market_data::AssetFundamentals;
    use crate::research_data::{
        FilingsProvider, FilingsSyncResult, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider, XbrlFinancialsSnapshot,
    };

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest qa@example.com")
        .unwrap();
    let nvo = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk",
        "NYSE",
        Currency::Usd,
        AssetType::Stock,
    );
    let other = Asset::new(
        Ticker::new("OTHR"),
        "Other Bio",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&nvo).unwrap();
    store.upsert_asset(&other).unwrap();
    let wl = store.get_or_create_default_watchlist().unwrap();
    store.add_watchlist_member(wl.id, nvo.id()).unwrap();

    // Seed cached fundamentals with USD market cap so Biotech Matrix can compute EV once DKK FX is cached
    let mut funds = AssetFundamentals::empty("NVO", Utc::now());
    funds.market_cap = Some(1_000_000_000);
    store.upsert_cached_fundamentals("NVO", &funds).unwrap();

    let today = Utc::now().date_naive();
    let baseline_filing = SecFiling {
        asset_id: nvo.id(),
        accession_number: "000111-26-000001".into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: today - chrono::Duration::days(3),
        report_date: None,
        primary_document: Some("f8k.htm".into()),
        description: Some("Baseline 8-K".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1/f8k.htm".into(),
        source: "sec_edgar".into(),
        items: Vec::new(),
    };
    let new_10q = SecFiling {
        asset_id: nvo.id(),
        accession_number: "000111-26-000002".into(),
        form_type: "10-Q".into(),
        category: FilingCategory::Financial,
        filing_date: today,
        report_date: Some(today),
        primary_document: Some("f10q.htm".into()),
        description: Some("Q1 10-Q".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1/f10q.htm".into(),
        source: "sec_edgar".into(),
        items: Vec::new(),
    };

    let mock_research = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                nvo.id(),
                FilingsSyncResult {
                    cik: "0000353278".into(),
                    entity_name: Some("Novo Nordisk A/S".into()),
                    filings: vec![baseline_filing.clone()],
                },
            )
            .with_xbrl(
                nvo.id(),
                XbrlFinancialsSnapshot {
                    cik: "0000353278".into(),
                    entity_name: Some("Novo Nordisk A/S".into()),
                    reporting_currency: "DKK".into(),
                    cash_and_equivalents: Some(dec!(1_000_000_000)),
                    marketable_securities: None,
                    total_debt: Some(dec!(200_000_000)),
                    quarterly_operating_burn: Some(dec!(400_000_000)), // 7.5m -> Critical (<12m)
                    rd_expense_ttm: None,
                    shares_outstanding: None,
                    shares_1y_ago: None,
                    shares_3y_ago: None,
                    period_end_date: Some(today),
                },
            ),
    );
    let provider = MockProvider::new().with_fx_rate_code("DKK", "USD", dec!(0.145));
    let state = AppState::new(store, provider, chrono::Duration::minutes(15))
        .with_research_services(ResearchServices {
            analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
            filings: mock_research.clone() as Arc<dyn FilingsProvider>,
            xbrl: mock_research.clone() as Arc<dyn XbrlFinancialsProvider>,
            ..ResearchServices::default()
        });
    let app = router(state.clone());

    let nvo_id = nvo.id().to_string();
    let other_id = other.id().to_string();

    // 1. Create programs & catalysts on NVO and OTHER, then test note link validation + PATCH clearing
    let (status, nvo_prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{nvo_id}/programs"),
        Some(json!({ "name": "CagriSema", "stage": "phase3" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let nvo_prog_id = nvo_prog["id"].as_str().unwrap().to_string();

    let (status, other_prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{other_id}/programs"),
        Some(json!({ "name": "Foreign Drug", "stage": "phase1" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let other_prog_id = other_prog["id"].as_str().unwrap().to_string();

    let (status, nvo_cat) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{nvo_id}/catalysts"),
        Some(json!({
            "title": "REDEFINE-1 Readout",
            "date_precision": "exact",
            "target_date": "2026-11-15"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let nvo_cat_id = nvo_cat["id"].as_str().unwrap().to_string();

    // Cross-asset program_id rejected on create
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{nvo_id}/notes"),
        Some(json!({
            "title": "Bad Link",
            "program_id": other_prog_id
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Valid same-asset links succeed
    let (status, note) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{nvo_id}/notes"),
        Some(json!({
            "title": "Linked Entry",
            "program_id": nvo_prog_id,
            "catalyst_id": nvo_cat_id,
            "filing_accession": "000111-26-000001"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let note_id = note["id"].as_str().unwrap().to_string();
    assert_eq!(note["program_id"], nvo_prog_id);
    assert_eq!(note["catalyst_id"], nvo_cat_id);

    // Omitted link fields stay intact on PATCH; explicit null clears program_id, "" clears catalyst_id
    let (status, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/notes/{note_id}"),
        Some(json!({
            "program_id": null,
            "catalyst_id": ""
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(patched["program_id"].is_null());
    assert!(patched["catalyst_id"].is_null());
    assert_eq!(patched["filing_accession"], "000111-26-000001");

    // Bogus UUID on PATCH returns 400
    let (status, _) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/notes/{note_id}"),
        Some(json!({ "program_id": "not-a-uuid" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 2. Auto-sync settings validation & persistence
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "sec_held_interval_hours": "99" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, saved_settings) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "sec_auto_sync_enabled": "false",
            "sec_held_interval_hours": "6",
            "sec_watch_interval_hours": "48",
            "funds_auto_sync_enabled": "false"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved_settings["sec_auto_sync_enabled"]["value"], "false");
    assert_eq!(saved_settings["sec_held_interval_hours"]["value"], "6");
    assert_eq!(saved_settings["sec_watch_interval_hours"]["value"], "48");
    assert_eq!(saved_settings["funds_auto_sync_enabled"]["value"], "false");

    // 3. Baseline filings sync (silent, no XBRL refresh), then new 10-Q triggers event-driven XBRL + DKK FX cache + LowRunway alert
    let resp1 = sync_asset_filings_inner(&state, nvo.id(), None, true)
        .await
        .unwrap();
    assert_eq!(resp1.new_filings, 1);
    assert!(
        state
            .lock_store()
            .unwrap()
            .get_biotech_financials(nvo.id())
            .unwrap()
            .is_none(),
        "baseline sync must not trigger event-driven XBRL fetch"
    );

    // Swap in a new state sharing the same DB/provider with a fresh 10-Q added
    let mock_research_v2 = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                nvo.id(),
                FilingsSyncResult {
                    cik: "0000353278".into(),
                    entity_name: Some("Novo Nordisk A/S".into()),
                    filings: vec![new_10q, baseline_filing],
                },
            )
            .with_xbrl(
                nvo.id(),
                XbrlFinancialsSnapshot {
                    cik: "0000353278".into(),
                    entity_name: Some("Novo Nordisk A/S".into()),
                    reporting_currency: "DKK".into(),
                    cash_and_equivalents: Some(dec!(1_000_000_000)),
                    marketable_securities: None,
                    total_debt: Some(dec!(200_000_000)),
                    quarterly_operating_burn: Some(dec!(400_000_000)),
                    rd_expense_ttm: None,
                    shares_outstanding: None,
                    shares_1y_ago: None,
                    shares_3y_ago: None,
                    period_end_date: Some(today),
                },
            ),
    );
    let state_v2 = state.clone().with_research_services(ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: mock_research_v2.clone() as Arc<dyn FilingsProvider>,
        xbrl: mock_research_v2 as Arc<dyn XbrlFinancialsProvider>,
        ..ResearchServices::default()
    });

    let resp2 = sync_asset_filings_inner(&state_v2, nvo.id(), None, true)
        .await
        .unwrap();
    assert_eq!(resp2.new_filings, 1);

    // Event-driven XBRL persisted financials AND auto-cached DKKUSD=X so Biotech Matrix EV resolves!
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    let row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["id"] == nvo_id)
        .expect("NVO row in Biotech Matrix");
    // 1_000M USD - (1_000M DKK * 0.145) + (200M DKK * 0.145) = 884M USD
    assert_eq!(row["enterprise_value_usd"], "884000000.00");

    // LowRunway alert was emitted automatically by the event-driven XBRL refresh
    let (status, alerts_resp) = send_json(&app, Method::GET, "/api/alerts", None).await;
    assert_eq!(status, StatusCode::OK);
    let alerts = alerts_resp["alerts"].as_array().unwrap();
    assert!(
        alerts.iter().any(|a| a["kind"] == "low_runway"),
        "expected LowRunway alert from event-driven XBRL refresh"
    );
}

#[tokio::test]
async fn phase_7a_trial_rigor_revisions_alerts_landscape_and_matrix_flow() {
    use chrono::NaiveDate;

    use crate::app::server::ResearchServices;
    use crate::domain::research::{
        ClinicalTrialSearchHit, DatePrecision, TrialArmGroup, TrialOutcome, TrialProtocolDetails,
    };
    use crate::research_data::{ClinicalTrialsProvider, MockResearchProvider};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store.add_to_watchlist(vktx.id()).unwrap();
    let vktx_id = vktx.id();

    let amended_hit = ClinicalTrialSearchHit {
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 3".into(),
        sponsor: "Viking Therapeutics".into(),
        phase: "Phase 3".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into(), "Placebo".into()],
        enrollment: Some(280), // Cut from 400 (-30% -> Critical amendment)
        primary_completion_date: NaiveDate::from_ymd_opt(2027, 6, 30),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: NaiveDate::from_ymd_opt(2028, 6, 30),
        protocol: Some(TrialProtocolDetails {
            allocation: Some("RANDOMIZED".into()),
            intervention_model: Some("PARALLEL".into()),
            masking: Some("DOUBLE".into()),
            site_count: Some(30),
            countries: vec!["United States".into(), "Germany".into()],
            arm_groups: vec![
                TrialArmGroup {
                    label: "VK2735".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    ..Default::default()
                },
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Percent Change in Body Weight".into(),
                time_frame: Some("52 weeks".into()),
                description: None,
            }],
            has_results: true,
            ..Default::default()
        }),
    };

    let rival_hit = ClinicalTrialSearchHit {
        nct_id: "NCT07000001".into(),
        brief_title: "BigPharma Phase 3 Obesity Study".into(),
        sponsor: "BigPharma".into(),
        phase: "Phase 3".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["GLP-1 Rival".into()],
        enrollment: Some(600),
        primary_completion_date: NaiveDate::from_ymd_opt(2027, 3, 31),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: None,
        protocol: Some(TrialProtocolDetails {
            sponsor_class: Some("INDUSTRY".into()),
            ..Default::default()
        }),
    };

    let graveyard_hit = ClinicalTrialSearchHit {
        nct_id: "NCT07000002".into(),
        brief_title: "Failed GLP-1 Obesity Trial".into(),
        sponsor: "OldBio".into(),
        phase: "Phase 2".into(),
        overall_status: "TERMINATED".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["GLP-1 Old".into()],
        enrollment: Some(120),
        primary_completion_date: NaiveDate::from_ymd_opt(2024, 5, 31),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: None,
        protocol: Some(TrialProtocolDetails {
            sponsor_class: Some("INDUSTRY".into()),
            why_stopped: Some("Terminated for futility at interim analysis".into()),
            ..Default::default()
        }),
    };

    let mock = Arc::new(
        MockResearchProvider::new()
            .with_trial(amended_hit)
            .with_trial(rival_hit)
            .with_trial(graveyard_hit),
    );
    let services = ResearchServices {
        clinical_trials: mock as Arc<dyn ClinicalTrialsProvider>,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state);

    // 1. Create a DrugProgram for landscape testing
    let (status, prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{vktx_id}/programs"),
        Some(json!({
            "name": "VK2735",
            "modality": "peptide",
            "mechanism_of_action": "GLP-1",
            "indication": "Obesity",
            "stage": "phase3",
            "is_lead": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let prog_id = prog["id"].as_str().unwrap().to_string();

    // 2. Track trial with initial protocol (N=400, Overall Survival primary outcome, has_results=false)
    let (status, tracked) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{vktx_id}/trials"),
        Some(json!({
            "nct_id": "NCT06068946",
            "program_id": prog_id,
            "brief_title": "VENTURE Phase 3",
            "phase": "Phase 3",
            "overall_status": "RECRUITING",
            "conditions": ["Obesity"],
            "interventions": ["VK2735", "Placebo"],
            "enrollment": 400,
            "primary_completion_date": "2027-06-30",
            "protocol": {
                "allocation": "RANDOMIZED",
                "intervention_model": "PARALLEL",
                "masking": "DOUBLE",
                "site_count": 30,
                "countries": ["United States", "Germany"],
                "arm_groups": [
                    { "label": "VK2735", "arm_type": "EXPERIMENTAL" },
                    { "label": "Placebo", "arm_type": "PLACEBO_COMPARATOR" }
                ],
                "primary_outcomes": [
                    { "measure": "Overall Survival", "time_frame": "52 weeks" }
                ],
                "has_results": false
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let trial_id = tracked["id"].as_str().unwrap().to_string();
    assert_eq!(tracked["rigor"]["grade"], "A");
    assert_eq!(tracked["rigor"]["total"], "100");
    assert_eq!(tracked["revision_count"], 0);

    // 3. Sync trials -> detects -30% enrollment cut, primary endpoint swap, and has_results posted
    let (status, sync_resp) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{vktx_id}/trials/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync_resp["changed"], 1);
    let amendments = sync_resp["diffs"][0]["amendments"].as_array().unwrap();
    assert_eq!(amendments.len(), 3);
    assert_eq!(sync_resp["trials"][0]["revision_count"], 1);

    // 4. Revision history endpoint returns persisted amendments
    let (status, revs) = send_json(
        &app,
        Method::GET,
        &format!("/api/trials/{trial_id}/revisions"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revs.as_array().unwrap().len(), 1);
    assert_eq!(revs[0]["amendments"].as_array().unwrap().len(), 3);

    // 5. Critical TrialShift alert emitted for protocol amendments on watchlisted asset
    let (status, alerts_resp) = send_json(&app, Method::GET, "/api/alerts", None).await;
    assert_eq!(status, StatusCode::OK);
    let alerts = alerts_resp["alerts"].as_array().unwrap();
    assert!(
        alerts
            .iter()
            .any(|a| a["kind"] == "trial_shift" && a["severity"] == "critical"),
        "expected critical trial_shift alert for enrollment cut + endpoint swap"
    );

    // 6. PATCH endpoint_hardness_override recalculates rigor score
    let (status, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/trials/{trial_id}"),
        Some(json!({ "endpoint_hardness_override": "hard_clinical" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["rigor"]["endpoint_hardness"], "hard_clinical");
    assert_eq!(patched["rigor"]["endpoint_hardness_is_override"], true);

    // 7. Biotech Matrix surfaces lead_trial_rigor_grade & score
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    let row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["id"] == vktx_id.to_string())
        .expect("VKTX matrix row");
    assert_eq!(row["lead_trial_rigor_grade"], "A");
    assert!(row["lead_trial_rigor_score"].is_string());

    // 8. Program Landscape & Graveyard endpoint buckets rivals vs. terminated studies
    let (status, landscape) = send_json(
        &app,
        Method::GET,
        &format!("/api/programs/{prog_id}/landscape"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(landscape["summary"]["active_count"], 1);
    assert_eq!(landscape["summary"]["graveyard_count"], 1);
    assert_eq!(landscape["graveyard"][0]["nct_id"], "NCT07000002");
    assert_eq!(
        landscape["summary"]["stop_reasons"][0]["category"],
        "efficacy_futility"
    );

    // 9. Explicit empty ?condition= clears program.indication default; invalid filters return 400
    let (status, cleared) = send_json(
        &app,
        Method::GET,
        &format!("/api/programs/{prog_id}/landscape?condition=&terms=GLP-1&phases=Phase%203"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cleared["query"]["condition"], "");
    assert_eq!(cleared["query"]["terms"], "GLP-1");
    assert_eq!(cleared["query"]["phases"], json!(["PHASE3"]));

    let (status, _) = send_json(
        &app,
        Method::GET,
        &format!("/api/programs/{prog_id}/landscape?statuses=NOT_A_REAL_STATUS"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(
        &app,
        Method::GET,
        "/api/clinicaltrials/landscape?condition=Obesity&phases=Phase99",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn phase_8a_endpoints_catalyst_risk_moa_exposure_forensics_rubric_and_blindspots() {
    use crate::app::server::ResearchServices;
    use crate::domain::clinical_evidence::{
        ReadoutAnalysisPopulation, ReadoutArmResult, ReadoutEndpointType, ReadoutSource,
        TrialReadout,
    };
    use crate::domain::research::{
        BiotechFinancials, Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial,
        DatePrecision, DrugModality, DrugProgram, FilingCategory, ProgramStage, SecFiling,
        TrialAmendment, TrialAmendmentKind, TrialAmendmentSeverity, TrialRevision,
    };
    use crate::domain::target_biology::{
        BiologicalTarget, ProgramTargetLink, TargetActionType, TargetBiologyProfile,
        TargetDiseaseAssociation,
    };
    use crate::ids::{
        BiologicalTargetId, CatalystId, ClinicalTrialId, DrugProgramId, TrialReadoutId,
        TrialRevisionId,
    };
    use crate::market_data::AssetFundamentals;
    use crate::research_data::{ClinicalTrialsProvider, MockResearchProvider};

    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let now = Utc::now();
    let today = now.date_naive();

    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "NASDAQ",
        "Viking",
        Currency::Usd,
        AssetType::Stock,
    );
    let rival = Asset::new(
        Ticker::new("GPCR"),
        "NASDAQ",
        "Structure",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store.upsert_asset(&rival).unwrap();

    // Hold VKTX in portfolio
    let tx = Transaction::new(
        portfolio.id(),
        vktx.id(),
        today - chrono::Duration::days(30),
        TransactionType::Buy {
            quantity: dec!(1000),
            price: dec!(50),
            fee: Decimal::ZERO,
        },
        None,
    )
    .unwrap();
    store.upsert_transaction(&tx).unwrap();
    store
        .upsert_cached_quote("VKTX", &QuoteSummary::from_price("VKTX", dec!(50), now))
        .unwrap();
    store
        .upsert_cached_fundamentals(
            "VKTX",
            &AssetFundamentals {
                symbol: "VKTX".into(),
                as_of: now,
                market_cap: Some(1_000_000_000),
                ..AssetFundamentals::empty("VKTX", now)
            },
        )
        .unwrap();

    // Cash = $300M, burn = $15M/qtr ($5M/mo -> 60m runway)
    let mut fin = BiotechFinancials::empty(vktx.id(), "USD");
    fin.cash_and_equivalents = Some(dec!(300_000_000));
    fin.total_debt = Some(Decimal::ZERO);
    fin.quarterly_operating_burn = Some(dec!(15_000_000));
    fin.period_end_date = Some(today);
    store.upsert_biotech_financials(&fin).unwrap();

    // Create target GLP1R with multi-indication profile
    let target = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: "GLP1R".into(),
        name: "Glucagon-like peptide 1 receptor".into(),
        ensembl_id: Some("ENSG00000112164".into()),
        uniprot_id: None,
        biotype: None,
        pathway: Some("Incretin Signaling".into()),
        biology_summary: String::new(),
        directionality_verified: None,
        open_targets_profile: Some(TargetBiologyProfile {
            ensembl_id: "ENSG00000112164".into(),
            approved_symbol: "GLP1R".into(),
            approved_name: "GLP1R".into(),
            biotype: None,
            uniprot_id: None,
            function_descriptions: Vec::new(),
            pathways: Vec::new(),
            associated_diseases: vec![
                TargetDiseaseAssociation {
                    disease_id: "EFO_1".into(),
                    disease_name: "obesity".into(),
                    overall_score: dec!(0.85),
                    genetic_association: Some(dec!(0.78)),
                    somatic_mutation: None,
                    known_drug: Some(dec!(1.0)),
                    animal_model: None,
                    literature: None,
                    affected_pathway: None,
                },
                TargetDiseaseAssociation {
                    disease_id: "EFO_2".into(),
                    disease_name: "acne".into(),
                    overall_score: dec!(0.10),
                    genetic_association: Some(dec!(0.05)),
                    somatic_mutation: None,
                    known_drug: None,
                    animal_model: None,
                    literature: None,
                    affected_pathway: None,
                },
            ],
            tractability: Vec::new(),
            baseline_expressions: Vec::new(),
            safety_liabilities: Vec::new(),
            subcellular_locations: Vec::new(),
            genetic_constraint: None,
            depmap_essentiality: Vec::new(),
            interactions: Vec::new(),
            known_drugs: Vec::new(),
            fetched_at: now,
        }),
        synced_at: Some(now),
        created_at: now,
        updated_at: now,
    };
    store.create_biological_target(&target).unwrap();

    // Create programs using new DrugModality::Bispecific & link to GLP1R
    let prog_vktx = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vktx.id(),
        name: "VK2735".into(),
        modality: DrugModality::Bispecific,
        mechanism_of_action: "Dual agonist".into(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(1_000_000_000)),
        probability_of_success: Some(dec!(45)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(4)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    let prog_rival = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: rival.id(),
        name: "GSBR-1290".into(),
        modality: DrugModality::SmallMolecule,
        mechanism_of_action: "Oral agonist".into(),
        indication: "Acne".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(800_000_000)),
        probability_of_success: Some(dec!(30)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(4)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog_vktx).unwrap();
    store.create_drug_program(&prog_rival).unwrap();
    store
        .upsert_program_target_link(&ProgramTargetLink {
            program_id: prog_vktx.id,
            target_id: target.id,
            action_type: TargetActionType::Agonist,
            notes: String::new(),
            created_at: now,
        })
        .unwrap();
    store
        .upsert_program_target_link(&ProgramTargetLink {
            program_id: prog_rival.id,
            target_id: target.id,
            action_type: TargetActionType::Agonist,
            notes: String::new(),
            created_at: now,
        })
        .unwrap();

    // Add trial, revision, 8-K Item 5.02, and upcoming catalyst (15d out)
    let trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog_vktx.id),
        nct_id: "NCT06068946".into(),
        brief_title: "VANQUISH".into(),
        phase: "PHASE2".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(200),
        primary_completion_date: Some(today + chrono::Duration::days(15)),
        primary_completion_precision: Some(DatePrecision::Exact),
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "clinicaltrials_gov".into(),
        external_id: None,
        last_synced_at: Some(now),
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&trial).unwrap();
    store
        .insert_trial_revisions(&[TrialRevision {
            id: TrialRevisionId::new(),
            trial_id: trial.id,
            nct_id: trial.nct_id.clone(),
            detected_at: now,
            summary: "Enrollment cut 250 -> 200".into(),
            amendments: vec![TrialAmendment {
                kind: TrialAmendmentKind::EnrollmentChanged,
                field: "enrollment".into(),
                old_value: Some("250".into()),
                new_value: Some("200".into()),
                severity: TrialAmendmentSeverity::Critical,
                summary: "Enrollment cut".into(),
            }],
        }])
        .unwrap();
    store
        .upsert_sec_filings_batch(&[SecFiling {
            asset_id: vktx.id(),
            accession_number: "0001607678-26-000502".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: today - chrono::Duration::days(5),
            report_date: None,
            primary_document: Some("f8k.htm".into()),
            description: Some("Officer departure".into()),
            sec_url: "https://www.sec.gov/f8k".into(),
            source: "sec_edgar".into(),
            items: vec!["5.02".into()],
        }])
        .unwrap();

    let cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog_vktx.id),
        trial_id: Some(trial.id),
        title: "Ph2b Obesity Readout".into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Exact,
        target_date: today + chrono::Duration::days(15),
        date_label: (today + chrono::Duration::days(15)).to_string(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_catalyst(&cat).unwrap();

    let mock_research =
        Arc::new(MockResearchProvider::new().with_trial_search("glp1r", Vec::new()));
    let state = AppState::new(store, MockProvider::new(), Duration::minutes(15))
        .with_research_services(ResearchServices {
            clinical_trials: Arc::clone(&mock_research) as Arc<dyn ClinicalTrialsProvider>,
            ..ResearchServices::default()
        });
    let app = router(state.clone());

    // 1. Multi-indication target detail picks Obesity (0.78) even if Acne program exists
    let (status, target_detail) = send_json(
        &app,
        Method::GET,
        &format!("/api/targets/{}", target.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        target_detail["biology_summary"]["matched_disease"],
        "obesity"
    );

    // 2. Landscape query uses linked HGNC symbol `GLP1R` instead of free-text MoA
    let (status, landscape) = send_json(
        &app,
        Method::GET,
        &format!("/api/programs/{}/landscape", prog_vktx.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(landscape["query"]["terms"], "GLP1R");

    // 3. Binary risk settings GET/PUT + catalyst-risk + BiotechMatrix Phase 8A columns
    let (status, br_default) =
        send_json(&app, Method::GET, "/api/settings/binary-risk", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(br_default["post_miss_cash_haircut_pct"], "65");

    let (status, br_updated) = send_json(
        &app,
        Method::PUT,
        "/api/settings/binary-risk",
        Some(json!({ "post_miss_cash_haircut_pct": "60", "max_binary_loss_pct": "2.5" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(br_updated["post_miss_cash_haircut_pct"], "60");

    let (status, cat_risk) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{}/catalyst-risk", vktx.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cat_risk["implied_valuation"]["base_implied_pos_pct"].is_string());
    assert_eq!(cat_risk["catalyst_payoffs"].as_array().unwrap().len(), 1);

    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    let vktx_row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["ticker"] == "VKTX")
        .expect("VKTX row");
    assert_eq!(vktx_row["targets"], json!(["GLP1R"]));
    assert_eq!(vktx_row["lead_modality"], "bispecific");
    assert_eq!(vktx_row["operational_distress_level"], "high");

    // 4. Portfolio MoA exposure, shock stress test, and pre-trade overlap check
    let (status, exp) = send_json(
        &app,
        Method::GET,
        &format!("/api/portfolios/{}/moa-exposure", portfolio.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(exp["by_target"][0]["key"], "GLP1R");
    assert_eq!(exp["effective_independent_bets"], "1.00");

    let (status, shock) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{}/moa-stress-test", portfolio.id()),
        Some(json!({ "kind": "target_failure", "key": "GLP1R" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shock["affected_holdings"].as_array().unwrap().len(), 1);

    // Rival readout miss accepts a rival catalyst UUID and resolves its linked HGNC target
    let rival_cat = Catalyst {
        id: CatalystId::new(),
        asset_id: rival.id(),
        program_id: Some(prog_rival.id),
        trial_id: None,
        title: "Rival Ph2 readout".into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Exact,
        target_date: today + chrono::Duration::days(20),
        date_label: (today + chrono::Duration::days(20)).to_string(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    state
        .lock_store()
        .unwrap()
        .create_catalyst(&rival_cat)
        .unwrap();
    let (status, rival_shock) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{}/moa-stress-test", portfolio.id()),
        Some(json!({ "kind": "rival_readout_miss", "key": rival_cat.id.to_string() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        rival_shock["affected_holdings"].as_array().unwrap().len(),
        1
    );
    assert!(
        rival_shock["shock_label"]
            .as_str()
            .unwrap()
            .contains("GLP1R")
    );

    let (status, trade_check) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{}/trade-moa-check", portfolio.id()),
        Some(json!({ "symbol": "GPCR", "notional_usd": "20000" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(trade_check["has_warning"], true);
    assert_eq!(trade_check["overlapping_targets"], json!(["GLP1R"]));

    // 5. Operational forensics endpoint
    let (status, forensics) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{}/forensics", vktx.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(forensics["distress_level"], "high");
    assert_eq!(forensics["clusters"][0]["kind"], "governance_trial_drift");

    // 6. Kill-switch rubric lock, late softening -> goalpost drift, and readout breach -> KillSwitchTripped
    let (status, locked) = send_json(
        &app,
        Method::POST,
        &format!("/api/catalysts/{}/rubric", cat.id),
        Some(json!({
            "max_hr": "0.75",
            "max_p_value": "0.05",
            "require_itt": true,
            "action_on_hit": "Hold",
            "action_on_kill": "Exit"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(locked["evaluation"]["verdict"], "pending");

    let (status, softened) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/catalysts/{}/rubric", cat.id),
        Some(json!({ "max_hr": "0.80" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(softened["revisions"].as_array().unwrap().len(), 1);
    assert_eq!(softened["evaluation"]["goalpost_drift_detected"], true);

    // Add readout that breaches max_hr (0.88 > 0.80)
    {
        let guard = state.lock_store().unwrap();
        guard
            .create_trial_readout(&TrialReadout {
                id: TrialReadoutId::new(),
                trial_id: trial.id,
                asset_id: vktx.id(),
                program_id: Some(prog_vktx.id),
                title: "Topline".into(),
                readout_date: Some(today),
                source: ReadoutSource::PressRelease,
                source_url: None,
                is_interim: false,
                primary_endpoint_name: "OS".into(),
                endpoint_type: ReadoutEndpointType::TimeToEvent,
                analysis_population: ReadoutAnalysisPopulation::Itt,
                effect_size_label: "HR 0.88".into(),
                hazard_ratio: Some(dec!(0.88)),
                ci_lower: Some(dec!(0.74)),
                ci_upper: Some(dec!(1.04)),
                p_value: Some(dec!(0.09)),
                p_value_is_nominal: false,
                alpha_threshold: Some(dec!(0.05)),
                multiplicity_adjusted: true,
                primary_endpoint_met: Some(false),
                arms: vec![
                    ReadoutArmResult {
                        arm_name: "VK2735".into(),
                        is_control: false,
                        enrolled_n: Some(100),
                        analyzed_n: Some(100),
                        ..Default::default()
                    },
                    ReadoutArmResult {
                        arm_name: "Placebo".into(),
                        is_control: true,
                        enrolled_n: Some(100),
                        analyzed_n: Some(100),
                        ..Default::default()
                    },
                ],
                raw_notes: String::new(),
                created_at: now,
                updated_at: now,
            })
            .unwrap();
    }
    let (status, evaluated) = send_json(
        &app,
        Method::GET,
        &format!("/api/catalysts/{}/rubric", cat.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(evaluated["evaluation"]["verdict"], "kill_switch_tripped");
}

#[tokio::test]
async fn sec_8k_ex99_cache_and_readout_extraction_end_to_end() {
    use crate::app::server::ResearchServices;
    use crate::domain::research::{ClinicalTrial, FilingCategory, SecFiling, SecFilingDocument};
    use crate::ids::ClinicalTrialId;
    use crate::research_data::{FilingsProvider, FilingsSyncResult, MockResearchProvider};

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();

    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    let now = Utc::now();
    let trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: aid,
        program_id: None,
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 2b Trial".into(),
        phase: "PHASE2".into(),
        overall_status: "ACTIVE_NOT_RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(176),
        primary_completion_date: None,
        primary_completion_precision: None,
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "manual".into(),
        external_id: None,
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&trial).unwrap();

    let acc = "0001607678-26-000042";
    let filing = SecFiling {
        asset_id: aid,
        accession_number: acc.into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: now.date_naive(),
        report_date: Some(now.date_naive()),
        primary_document: Some("vktx-8k.htm".into()),
        description: Some("Current Report — Clinical Topline".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000042/vktx-8k.htm"
            .to_string(),
        source: "sec_edgar".into(),
        items: vec!["7.01".into(), "8.01".into()],
    };
    let ex99_doc = SecFilingDocument {
        asset_id: aid,
        accession_number: acc.into(),
        doc_role: "ex99_1".into(),
        doc_type: "EX-99.1".into(),
        filename: "ex99-1.htm".into(),
        description: Some("Topline Readout Press Release".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000042/ex99-1.htm"
            .to_string(),
        plain_text: "Viking Therapeutics Announces Positive Phase 2b Results from NCT06068946\nThe trial met its primary endpoint in the ITT population with p < 0.0001 and hazard ratio of 0.58 (95% CI: 0.41-0.82).\nCash and marketable securities expected to fund operations into 2028.".into(),
        char_count: 256,
        excerpt: "Viking Therapeutics Announces Positive Phase 2b Results from NCT06068946".into(),
        fetched_at: now,
    };

    let mock = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                aid,
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    filings: vec![filing],
                },
            )
            .with_filing_documents(aid, vec![ex99_doc]),
    );
    let services = ResearchServices {
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Sync filings also caches material 8-K/Ex.99 document metas
    let (status, sync_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync_res["docs_cached"], 1);
    assert_eq!(sync_res["document_metas"].as_array().unwrap().len(), 1);
    assert_eq!(sync_res["document_metas"][0]["doc_role"], "ex99_1");

    // 2. GET documents returns full text + extracted signals + pre-filled readout draft
    let (status, doc_res) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/filings/{acc}/documents"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(doc_res["documents"].as_array().unwrap().len(), 1);
    assert_eq!(
        doc_res["documents"][0]["signals"]["nct_ids"][0],
        "NCT06068946"
    );
    assert_eq!(
        doc_res["documents"][0]["readout_draft"]["suggested_nct_id"],
        "NCT06068946"
    );
    assert_eq!(
        doc_res["documents"][0]["readout_draft"]["p_value"],
        "0.0001"
    );

    // 3. POST fetch-documents re-fetches / returns cached documents cleanly
    let (status, refetch_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/{acc}/fetch-documents"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refetch_res["documents"].as_array().unwrap().len(), 1);

    // 4. POST extract-readout persists both TrialReadout and linked ReadoutEndpoint
    let (status, extracted) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/{acc}/extract-readout"),
        Some(json!({
            "doc_role": "ex99_1",
            "trial_id": trial.id,
            "create_endpoint": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(extracted["readout"]["trial_id"], trial.id.to_string());
    assert_eq!(extracted["readout"]["p_value"], "0.0001");
    assert_eq!(extracted["endpoint"]["nct_id"], "NCT06068946");
}

#[tokio::test]
async fn scorecard_rest_endpoints_and_matrix_summary() {
    use crate::domain::research::{DrugModality, DrugProgram, ProgramStage};
    use crate::ids::DrugProgramId;

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    let now = Utc::now();
    store
        .create_drug_program(&DrugProgram {
            id: DrugProgramId::new(),
            asset_id: aid,
            name: "VK2735".into(),
            modality: DrugModality::Peptide,
            mechanism_of_action: "GLP-1/GIP".into(),
            indication: "Obesity".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(2_500_000_000)),
            probability_of_success: Some(dec!(45)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: None,
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    let state = AppState::new(store, sample_provider(), Duration::minutes(15));
    let app = router(state);

    // 1. GET scorecard evaluates all 7 rules
    let (status, sc) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/scorecard"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sc["rules"].as_array().unwrap().len(), 7);
    assert_eq!(sc["rules"][4]["effective_status"], "pass"); // Rule 5 >= $1B

    // 2. PUT override updates Rule 2
    let (status, updated) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/scorecard/rule_2_acquirer_value"),
        Some(json!({
            "status_override": "pass",
            "rationale": "Strong bolt-on",
            "acquirer_fit_note": "PFE / LLY"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["rules"][1]["effective_status"], "pass");
    assert_eq!(updated["rules"][1]["is_overridden"], true);

    // 3. Matrix row includes compact scorecard summary
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    let rows = matrix.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0]["scorecard"]["rule_statuses"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    assert_eq!(rows[0]["scorecard"]["rule_statuses"][1], "pass");

    // 4. DELETE override resets Rule 2 back to needs_data
    let (status, reset) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/assets/{aid}/scorecard/rule_2_acquirer_value"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reset["rules"][1]["effective_status"], "needs_data");
    assert_eq!(reset["rules"][1]["is_overridden"], false);
}

#[tokio::test]
async fn opportunity_discovery_radar_sync_triage_and_quick_screen_end_to_end() {
    use crate::app::server::ResearchServices;
    use crate::domain::discovery::Discovery13dgFiling;
    use crate::domain::funds::{CusipTickerMapping, FundCategory, PutCall, TrackedFund};
    use crate::domain::research::{
        BiotechFinancials, ClinicalTrialSearchHit, FilingCategory, SecFiling, SecFilingDocument,
        TrialProtocolDetails,
    };
    use crate::ids::TrackedFundId;
    use crate::research_data::{
        Fetched13fFiling, Fetched13fHolding, FilingsSyncResult, MockResearchProvider,
        NoopAnalystRatingsProvider, XbrlFinancialsSnapshot,
    };

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest dev@example.com")
        .unwrap();

    let now = Utc::now();
    let today = now.date_naive();

    // Portfolio holding VKTX so Feed 1 must exclude VKTX
    let pf = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let tx = Transaction::new(
        pf.id(),
        vktx.id(),
        today - Duration::days(30),
        TransactionType::buy(dec!(100), dec!(45)).unwrap(),
        Some("core".into()),
    )
    .unwrap();
    store.upsert_transaction(&tx).unwrap();

    // Unheld dislocation candidate CYTK down 34% over 90d with 28m runway & zero distress
    let cytk = Asset::new(
        Ticker::new("CYTK"),
        "Cytokinetics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&cytk).unwrap();
    let mut cytk_prices = BTreeMap::new();
    cytk_prices.insert(today - Duration::days(90), dec!(60));
    cytk_prices.insert(today - Duration::days(45), dec!(62));
    cytk_prices.insert(today, dec!(39.6));
    store
        .upsert_daily_prices(
            cytk.market_symbol(),
            &cytk_prices,
            today - Duration::days(90),
            today,
            now,
        )
        .unwrap();
    store
        .upsert_cached_quote(
            cytk.market_symbol(),
            &QuoteSummary::from_price(cytk.market_symbol(), dec!(39.6), now)
                .with_previous_close(dec!(40)),
        )
        .unwrap();
    let mut cytk_fin = BiotechFinancials::empty(cytk.id(), "USD");
    cytk_fin.override_cash = Some(dec!(840_000_000));
    cytk_fin.override_quarterly_burn = Some(dec!(90_000_000)); // 28.0m runway
    cytk_fin.override_updated_at = Some(now);
    store.upsert_biotech_financials(&cytk_fin).unwrap();

    let f1 = match store.get_tracked_fund_by_cik("0001263508").unwrap() {
        Some(existing) => existing,
        None => {
            let f = TrackedFund {
                id: TrackedFundId::new(),
                cik: "0001263508".into(),
                name: "Baker Bros Advisors LP".into(),
                short_name: "Baker Bros".into(),
                category: FundCategory::BiotechSpecialist,
                enabled: true,
                created_at: now,
            };
            store.create_tracked_fund(&f).unwrap();
            f
        }
    };
    let f2 = match store.get_tracked_fund_by_cik("0001346824").unwrap() {
        Some(existing) => existing,
        None => {
            let f = TrackedFund {
                id: TrackedFundId::new(),
                cik: "0001346824".into(),
                name: "RA Capital Management LP".into(),
                short_name: "RA Capital".into(),
                category: FundCategory::BiotechSpecialist,
                enabled: true,
                created_at: now,
            };
            store.create_tracked_fund(&f).unwrap();
            f
        }
    };

    let cusip_mappings: Vec<CusipTickerMapping> = [
        ("92686J106", "VKTX", "Viking Therapeutics Inc."),
        ("92337R101", "VERA", "Vera Therapeutics Inc."),
        ("23282W605", "CYTK", "Cytokinetics Inc."),
        ("86366E106", "GPCR", "Structure Therapeutics Inc."),
    ]
    .into_iter()
    .map(|(cusip, sym, name)| CusipTickerMapping {
        cusip: cusip.into(),
        ticker: Some(sym.into()),
        exchange: Some("NASDAQ".into()),
        figi: None,
        name: Some(name.into()),
        source: "test".into(),
        updated_at: now,
    })
    .collect();
    store.upsert_cusip_mappings(&cusip_mappings, true).unwrap();
    let cusip_lookup: std::collections::HashMap<String, CusipTickerMapping> = cusip_mappings
        .into_iter()
        .map(|m| (m.cusip.clone(), m))
        .collect();
    let ticker_to_asset = std::collections::HashMap::from([
        ("VKTX".to_string(), vktx.id()),
        ("CYTK".to_string(), cytk.id()),
    ]);

    let q_prev = chrono::NaiveDate::from_ymd_opt(2026, 6, 30).unwrap();
    let q_cur = chrono::NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
    for fund in [&f1, &f2] {
        let mut h_cur = vec![
            Fetched13fHolding {
                cusip: "92686J106".into(),
                put_call: PutCall::Equity,
                issuer_name: "Viking Therapeutics Inc.".into(),
                title_of_class: "COM".into(),
                shares: dec!(1_200_000),
                value_usd: dec!(60_000_000),
            },
            Fetched13fHolding {
                cusip: "92337R101".into(),
                put_call: PutCall::Equity,
                issuer_name: "Vera Therapeutics Inc.".into(),
                title_of_class: "COM".into(),
                shares: dec!(800_000),
                value_usd: dec!(30_000_000),
            },
        ];
        if fund.short_name == "Baker Bros" {
            h_cur.push(Fetched13fHolding {
                cusip: "23282W605".into(),
                put_call: PutCall::Equity,
                issuer_name: "Cytokinetics Inc.".into(),
                title_of_class: "COM".into(),
                shares: dec!(900_000),
                value_usd: dec!(35_000_000),
            });
        }
        store
            .save_fund_13f_filings(
                fund.id,
                &[
                    Fetched13fFiling {
                        accession_number: format!("{}-prev", fund.short_name),
                        period_of_report: q_prev,
                        filing_date: q_prev + Duration::days(45),
                        is_amendment: false,
                        amendment_type: None,
                        holdings: vec![Fetched13fHolding {
                            cusip: "92686J106".into(),
                            put_call: PutCall::Equity,
                            issuer_name: "Viking Therapeutics Inc.".into(),
                            title_of_class: "COM".into(),
                            shares: dec!(1_000_000),
                            value_usd: dec!(50_000_000),
                        }],
                    },
                    Fetched13fFiling {
                        accession_number: format!("{}-cur", fund.short_name),
                        period_of_report: q_cur,
                        filing_date: q_cur + Duration::days(45),
                        is_amendment: false,
                        amendment_type: None,
                        holdings: h_cur,
                    },
                ],
                &cusip_lookup,
                &ticker_to_asset,
            )
            .unwrap();
    }

    // Seed GPCR asset so Quick Screen on GPCR hits MockResearchProvider + MockProvider cleanly
    let gpcr = Asset::new(
        Ticker::new("GPCR"),
        "Structure Therapeutics Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&gpcr).unwrap();

    let mut gpcr_fund = AssetFundamentals::empty("GPCR", now);
    gpcr_fund.market_cap = Some(1_400_000_000);
    gpcr_fund.target_high = Some(dec!(95));
    gpcr_fund.target_low = Some(dec!(40));
    gpcr_fund.target_mean = Some(dec!(72));
    gpcr_fund.analyst_count = Some(12);
    gpcr_fund.recommendation_key = Some("buy".into());

    let market_provider = sample_provider()
        .with_quote_summary(
            gpcr.id(),
            QuoteSummary::from_price("GPCR", dec!(28.5), now).with_previous_close(dec!(27)),
        )
        .with_fundamentals(gpcr.id(), gpcr_fund);

    let gpcr_trial = ClinicalTrialSearchHit {
        nct_id: "NCT06598765".into(),
        brief_title: "ACCESS-2 Randomized Phase 2b Study".into(),
        sponsor: "Structure Therapeutics Inc.".into(),
        phase: "PHASE2".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["GSBR-1290".into()],
        enrollment: Some(180),
        primary_completion_date: Some(today + Duration::days(240)),
        primary_completion_precision: None,
        completion_date: None,
        protocol: Some(TrialProtocolDetails {
            start_date: Some(today - Duration::days(30)),
            allocation: Some("RANDOMIZED".into()),
            ..Default::default()
        }),
    };

    let mock_research = Arc::new(
        MockResearchProvider::new()
            .with_beneficial_ownership_filings(
                "0001346824",
                vec![Discovery13dgFiling {
                    accession_number: "0001346824-26-000777".into(),
                    fund_id: f2.id,
                    fund_short_name: "RA Capital".into(),
                    form_type: "SC 13G".into(),
                    filing_date: today - Duration::days(4),
                    subject_company: "Structure Therapeutics Inc.".into(),
                    cusip: Some("86366E106".into()),
                    ticker: None,
                    ownership_pct: Some(dec!(7.4)),
                    is_activist: false,
                    sec_url: "https://www.sec.gov/13g/gpcr".into(),
                    fetched_at: now,
                }],
            )
            .with_inflection_hits(vec![gpcr_trial.clone()])
            .with_trial(gpcr_trial)
            .with_filings(
                gpcr.id(),
                FilingsSyncResult {
                    cik: "0001888888".into(),
                    entity_name: Some("Structure Therapeutics Inc.".into()),
                    filings: vec![SecFiling {
                        asset_id: gpcr.id(),
                        accession_number: "0001888888-26-000101".into(),
                        form_type: "8-K".into(),
                        filing_date: today - Duration::days(5),
                        report_date: Some(today - Duration::days(5)),
                        category: FilingCategory::Material,
                        items: vec!["8.01".into()],
                        primary_document: Some("d8k.htm".into()),
                        description: Some("Positive interim data".into()),
                        sec_url: "https://sec.gov/8k".into(),
                        source: "mock_sec".into(),
                    }],
                },
            )
            .with_filing_documents(
                gpcr.id(),
                vec![SecFilingDocument {
                    asset_id: gpcr.id(),
                    accession_number: "0001888888-26-000101".into(),
                    doc_role: "ex99_1".into(),
                    doc_type: "EX-99.1".into(),
                    filename: "ex99_1.htm".into(),
                    description: Some("Press Release".into()),
                    sec_url: "https://sec.gov/ex99_1.htm".into(),
                    plain_text:
                        "NCT06598765 met primary endpoint p<0.001 with cash runway into 2029."
                            .into(),
                    char_count: 68,
                    excerpt: "NCT06598765 met primary endpoint".into(),
                    fetched_at: now,
                }],
            )
            .with_xbrl(
                gpcr.id(),
                XbrlFinancialsSnapshot {
                    cik: "0001888888".into(),
                    entity_name: Some("Structure Therapeutics Inc.".into()),
                    reporting_currency: "USD".into(),
                    cash_and_equivalents: Some(dec!(800_000_000)),
                    marketable_securities: None,
                    total_debt: None,
                    quarterly_operating_burn: Some(dec!(50_000_000)),
                    rd_expense_ttm: Some(dec!(160_000_000)),
                    shares_outstanding: Some(dec!(50_000_000)),
                    shares_1y_ago: None,
                    shares_3y_ago: None,
                    period_end_date: Some(today - Duration::days(30)),
                },
            ),
    );

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock_research) as Arc<dyn crate::research_data::FilingsProvider>,
        xbrl: Arc::clone(&mock_research) as Arc<dyn crate::research_data::XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock_research)
            as Arc<dyn crate::research_data::ClinicalTrialsProvider>,
        institutional_holdings: mock_research
            as Arc<dyn crate::research_data::InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    let app = router(
        AppState::new(store, market_provider, Duration::minutes(15))
            .with_research_services(services),
    );

    // 1. Offline radar initially has VERA (13F cluster) + CYTK (Dislocation), excluding held VKTX
    let (status, radar0) = send_json(&app, Method::GET, "/api/research/discover", None).await;
    assert_eq!(status, StatusCode::OK);
    let tickers0: Vec<&str> = radar0["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["ticker"].as_str())
        .collect();
    assert!(tickers0.contains(&"VERA"));
    assert!(tickers0.contains(&"CYTK"));
    assert!(!tickers0.contains(&"VKTX"));

    // 2. Sync live feeds (13D/13G + CT.gov) surfaces GPCR across both feeds
    let (status, synced) = send_json(&app, Method::POST, "/api/research/discover/sync", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(synced["synced_13dg_count"], 1);
    assert_eq!(synced["synced_trials_count"], 1);
    let gpcr_row = synced["radar"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["ticker"] == "GPCR")
        .expect("GPCR candidate should be present");
    assert_eq!(gpcr_row["feeds"].as_array().unwrap().len(), 2);

    // 3. Quick Screen GPCR -> adds to Watchlist, caches Ex.99.1 + XBRL + Trial, returns 7-Rule Scorecard
    let (status, qs) = send_json(
        &app,
        Method::POST,
        "/api/research/discover/quick-screen",
        Some(json!({
            "ticker": "GPCR",
            "nct_id": "NCT06598765"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(qs["sync_summary"]["quote_synced"], true);
    assert_eq!(qs["sync_summary"]["fundamentals_synced"], true);
    assert_eq!(qs["sync_summary"]["filing_docs_cached"], 1);
    assert_eq!(qs["sync_summary"]["xbrl_synced"], true);
    assert_eq!(qs["sync_summary"]["trials_tracked"], 1);
    assert_eq!(qs["scorecard"]["rules"].as_array().unwrap().len(), 7);
    assert_eq!(qs["scorecard"]["rules"][3]["effective_status"], "pass"); // 48m runway, no binary catalyst dilution

    // 4. Snooze GPCR -> hidden by default, shown with ?include_hidden=true, restored on DELETE
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/research/discover/state/ticker:GPCR",
        Some(json!({
            "state": "snoozed",
            "snooze_days": 14,
            "ticker": "GPCR",
            "reason": "Review next fortnight"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, filtered) = send_json(&app, Method::GET, "/api/research/discover", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered["counts"]["hidden_count"], 1);
    assert!(
        filtered["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["ticker"] != "GPCR")
    );

    let (status, _) = send_json(
        &app,
        Method::DELETE,
        "/api/research/discover/state/ticker:GPCR",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, visible_again) =
        send_json(&app, Method::GET, "/api/research/discover", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        visible_again["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["ticker"] == "GPCR" && c["in_watchlist"] == true)
    );
}
