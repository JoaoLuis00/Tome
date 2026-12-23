use super::{AppState, router, sample_provider, send_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::AssetId;
use crate::market_data::{AssetFundamentals, Candle, ChartRange, MockProvider, QuoteSummary};
use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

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
