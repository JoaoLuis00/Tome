use super::{
    AppState, clone_with_provider, delete_json, get_json, patch_json, post_json, router,
    sample_provider, stock,
};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::AssetId;
use crate::market_data::{AssetFundamentals, Candle, ChartRange, MockProvider, QuoteSummary};
use axum::http::StatusCode;
use chrono::{Duration, Utc};
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[tokio::test]
async fn health_and_portfolio_crud_endpoints_work() {
    let app = router(AppState::new(
        Store::open_in_memory().unwrap(),
        sample_provider(),
        Duration::minutes(15),
    ));

    let (st, health) = get_json(&app, "/api/health").await;
    assert_eq!(
        (st, health["status"].as_str()),
        (StatusCode::OK, Some("ok"))
    );

    let (st, created) = post_json(&app, "/api/portfolios", json!({ "name": "Main" })).await;
    assert_eq!(
        (
            st,
            created["name"].as_str(),
            created["base_currency"].as_str()
        ),
        (StatusCode::CREATED, Some("Main"), Some("USD"))
    );
    let id = created["id"].as_str().unwrap().to_string();

    assert_eq!(
        post_json(
            &app,
            "/api/portfolios",
            json!({ "name": "Main", "base_currency": "EUR" })
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (st, fetched) = get_json(&app, &format!("/api/portfolios/{id}")).await;
    assert_eq!(
        (st, fetched["id"].as_str()),
        (StatusCode::OK, Some(id.as_str()))
    );
    let (st, list) = get_json(&app, "/api/portfolios").await;
    assert_eq!((st, list.as_array().unwrap().len()), (StatusCode::OK, 1));

    let (st, renamed) = patch_json(
        &app,
        &format!("/api/portfolios/{id}"),
        json!({ "name": "Core Equity" }),
    )
    .await;
    assert_eq!(
        (
            st,
            renamed["name"].as_str(),
            renamed["base_currency"].as_str()
        ),
        (StatusCode::OK, Some("Core Equity"), Some("USD"))
    );
    assert_eq!(
        patch_json(
            &app,
            &format!("/api/portfolios/{id}"),
            json!({ "name": "   " })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let (st, second) = post_json(&app, "/api/portfolios", json!({ "name": "BIO" })).await;
    assert_eq!(st, StatusCode::CREATED);
    let sid = second["id"].as_str().unwrap().to_string();
    assert_eq!(
        patch_json(
            &app,
            &format!("/api/portfolios/{sid}"),
            json!({ "name": "Core Equity" })
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        delete_json(&app, &format!("/api/portfolios/{sid}")).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        delete_json(&app, &format!("/api/portfolios/{id}")).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get_json(&app, &format!("/api/portfolios/{id}")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        patch_json(
            &app,
            &format!("/api/portfolios/{id}"),
            json!({ "name": "Ghost" })
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn end_to_end_api_multi_currency_transactions_holdings_and_cached_snapshot() {
    let store = Store::open_in_memory().unwrap();
    let pid = store
        .get_or_create_default_portfolio()
        .unwrap()
        .id()
        .to_string();
    let state = AppState::new(store, sample_provider(), Duration::minutes(15));
    let app = router(state.clone());

    let (st, search) = get_json(&app, "/api/assets/search?q=vanguard").await;
    assert_eq!(
        (st, search[0]["symbol"].as_str()),
        (StatusCode::OK, Some("VWCE.DE"))
    );
    let (st, meta) = get_json(&app, "/api/assets/lookup?symbol=AAPL").await;
    assert_eq!(
        (st, meta["currency"].as_str()),
        (StatusCode::OK, Some("USD"))
    );

    let (st, aapl_tx) = post_json(&app, &format!("/api/portfolios/{pid}/transactions"), json!({ "symbol": "AAPL", "kind": "buy", "quantity": "10", "price": "150", "fee": "0", "date": "2024-01-10" })).await;
    assert_eq!(st, StatusCode::CREATED);
    let aapl_id: AssetId = aapl_tx["asset_id"].as_str().unwrap().parse().unwrap();

    let (st, vwce_tx) = post_json(&app, &format!("/api/portfolios/{pid}/transactions"), json!({ "symbol": "VWCE.DE", "kind": "buy", "quantity": "10", "price": "100", "fx_rate": "1.10", "date": "2024-01-15" })).await;
    assert_eq!(st, StatusCode::CREATED);
    let vwce_id: AssetId = vwce_tx["asset_id"].as_str().unwrap().parse().unwrap();

    assert_eq!(post_json(&app, &format!("/api/portfolios/{pid}/transactions"), json!({ "asset_id": aapl_id, "kind": "dividend", "amount": "20", "tax": "3", "date": "2024-03-01" })).await.0, StatusCode::CREATED);
    let (st, err) = post_json(
        &app,
        &format!("/api/portfolios/{pid}/transactions"),
        json!({ "asset_id": aapl_id, "kind": "sell", "quantity": "50", "price": "200" }),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(err["error"].as_str().unwrap().contains("oversold"));
    assert_eq!(
        delete_json(&app, &format!("/api/assets/{aapl_id}")).await.0,
        StatusCode::CONFLICT
    );

    let (st, holdings) = get_json(&app, &format!("/api/portfolios/{pid}/holdings")).await;
    assert_eq!(
        (
            st,
            holdings["positions"].as_array().unwrap().len(),
            holdings["positions"][0]["asset"]["ticker"].as_str(),
            holdings["positions"][0]["net_dividends"].as_str()
        ),
        (StatusCode::OK, 2, Some("AAPL"), Some("17"))
    );

    let priced = sample_provider()
        .with_price(aapl_id, dec!(200))
        .with_price(vwce_id, dec!(100))
        .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.20));
    let priced_app = router(clone_with_provider(&state, priced));
    let (st, snap) = get_json(&priced_app, &format!("/api/portfolios/{pid}/snapshot")).await;
    assert_eq!(st, StatusCode::OK);
    let parse_dec = |v: &Value| v.as_str().unwrap().parse::<Decimal>().unwrap();
    assert_eq!(snap["base_currency"], "USD");
    assert_eq!(
        (
            parse_dec(&snap["total_market_value"]),
            parse_dec(&snap["total_cost_basis"]),
            parse_dec(&snap["total_unrealized_pnl"]),
            parse_dec(&snap["total_net_dividends"]),
            parse_dec(&snap["total_return"])
        ),
        (dec!(3200), dec!(2600), dec!(600), dec!(17), dec!(617))
    );
    assert_eq!(
        (
            parse_dec(&snap["positions"][0]["allocation_pct"]),
            parse_dec(&snap["positions"][1]["allocation_pct"])
        ),
        (dec!(62.5), dec!(37.5))
    );

    let mut off_state = clone_with_provider(&state, MockProvider::new());
    off_state.default_cache_ttl = Duration::seconds(0);
    let offline_app = router(off_state);
    let (st, off_snap) = get_json(
        &offline_app,
        &format!("/api/portfolios/{pid}/snapshot?offline=true"),
    )
    .await;
    assert_eq!(
        (st, parse_dec(&off_snap["total_market_value"])),
        (StatusCode::OK, dec!(3200))
    );

    let (st, txs) = get_json(&app, &format!("/api/portfolios/{pid}/transactions")).await;
    assert_eq!((st, txs.as_array().unwrap().len()), (StatusCode::OK, 3));
    let tx_del = txs[2]["id"].as_str().unwrap();
    assert_eq!(
        delete_json(
            &app,
            &format!("/api/portfolios/{pid}/transactions/{tx_del}")
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn manual_asset_creation_validates_required_fields() {
    let app = router(AppState::new(
        Store::open_in_memory().unwrap(),
        MockProvider::new(),
        Duration::minutes(15),
    ));
    let (st, err) = post_json(
        &app,
        "/api/assets",
        json!({ "symbol": "IWDA", "no_lookup": true }),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains("missing required fields")
    );

    let (st, asset) = post_json(&app, "/api/assets", json!({ "symbol": "IWDA", "no_lookup": true, "name": "iShares Core MSCI World", "exchange": "AMS", "currency": "EUR", "asset_type": "etf", "yahoo_symbol": "IWDA.AS" })).await;
    assert_eq!(
        (st, asset["ticker"].as_str(), asset["yahoo_symbol"].as_str()),
        (StatusCode::CREATED, Some("IWDA"), Some("IWDA.AS"))
    );
}

#[tokio::test]
async fn watchlist_quote_and_history_endpoints_cache_and_serve_offline() {
    let store = Store::open_in_memory().unwrap();
    let aapl = stock("AAPL", "Apple Inc.");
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

    let (st, added) = post_json(&app, "/api/watchlist", json!({ "symbol": "AAPL" })).await;
    assert_eq!(
        (
            st,
            added["asset"]["ticker"].as_str(),
            added["quote"]["price"].as_str(),
            added["quote"]["day_change_pct"].as_str()
        ),
        (
            StatusCode::CREATED,
            Some("AAPL"),
            Some("228.45"),
            Some("1.53")
        )
    );
    let (st, added_eu) = post_json(&app, "/api/watchlist", json!({ "symbol": "VWCE.DE" })).await;
    assert_eq!(
        (st, added_eu["asset"]["yahoo_symbol"].as_str()),
        (StatusCode::CREATED, Some("VWCE.DE"))
    );
    let (st, list) = get_json(&app, "/api/watchlist").await;
    assert_eq!((st, list.as_array().unwrap().len()), (StatusCode::OK, 2));

    let (st, q) = get_json(&app, &format!("/api/assets/{aapl_id}/quote")).await;
    assert_eq!(
        (st, q["quote"]["day_change"].as_str()),
        (StatusCode::OK, Some("3.45"))
    );
    let (st, hist) = get_json(&app, &format!("/api/assets/{aapl_id}/history?range=1y")).await;
    assert_eq!(
        (
            st,
            hist["range"].as_str(),
            hist["candles"].as_array().unwrap().len()
        ),
        (StatusCode::OK, Some("1y"), 2)
    );
    let (st, fund) = get_json(&app, &format!("/api/assets/{aapl_id}/fundamentals")).await;
    assert_eq!(
        (
            st,
            fund["fundamentals"]["trailing_pe"].as_str(),
            fund["fundamentals"]["forward_pe"].as_str(),
            fund["fundamentals"]["market_cap"].as_u64()
        ),
        (
            StatusCode::OK,
            Some("34.12"),
            Some("28.50"),
            Some(3_450_000_000_000)
        )
    );
    assert_eq!(
        get_json(&app, &format!("/api/assets/{aapl_id}/history?range=99y"))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    let mut off_state = clone_with_provider(&state, MockProvider::new());
    off_state.default_cache_ttl = Duration::seconds(0);
    let offline_app = router(off_state);
    let (st, off_hist) = get_json(
        &offline_app,
        &format!("/api/assets/{aapl_id}/history?range=1y&offline=true"),
    )
    .await;
    assert_eq!(
        (st, off_hist["candles"].as_array().unwrap().len()),
        (StatusCode::OK, 2)
    );
    let (st, off_fund) = get_json(
        &offline_app,
        &format!("/api/assets/{aapl_id}/fundamentals?offline=true"),
    )
    .await;
    assert_eq!(
        (st, off_fund["fundamentals"]["trailing_pe"].as_str()),
        (StatusCode::OK, Some("34.12"))
    );

    assert_eq!(
        delete_json(&app, &format!("/api/watchlist/{aapl_id}"))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        delete_json(&app, &format!("/api/watchlist/{aapl_id}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let (st, not_found) = get_json(&app, "/api/does-not-exist").await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert!(not_found["error"].as_str().unwrap().contains("not found"));
}

#[tokio::test]
async fn performance_endpoint_computes_caches_and_serves_offline() {
    let store = Store::open_in_memory().unwrap();
    let pid = store
        .get_or_create_default_portfolio()
        .unwrap()
        .id()
        .to_string();
    let empty_app = router(AppState::new(
        store,
        sample_provider(),
        Duration::minutes(15),
    ));
    let (st, empty_perf) = get_json(
        &empty_app,
        &format!("/api/portfolios/{pid}/performance?range=1y"),
    )
    .await;
    assert_eq!(
        (st, empty_perf["series"].as_array().unwrap().len()),
        (StatusCode::OK, 0)
    );
    assert!(empty_perf["twr_pct"].is_null());
    assert_eq!(
        get_json(
            &empty_app,
            &format!("/api/portfolios/{pid}/performance?range=bad")
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let pid = portfolio.id().to_string();
    let aapl = stock("AAPL", "Apple Inc.");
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
    let (d1, d2) = (
        Utc::now().date_naive() - Duration::days(30),
        Utc::now().date_naive(),
    );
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

    let (st, perf) = get_json(
        &app,
        &format!("/api/portfolios/{pid}/performance?range=all"),
    )
    .await;
    assert_eq!((st, perf["range"].as_str()), (StatusCode::OK, Some("all")));
    assert!(!perf["series"].as_array().unwrap().is_empty());
    assert_eq!(
        perf["series"].as_array().unwrap().last().unwrap()["market_value"],
        "2460.00"
    );

    let mut off_state = clone_with_provider(&state, MockProvider::new());
    off_state.default_cache_ttl = Duration::seconds(0);
    let offline_app = router(off_state);
    let (st, off_perf) = get_json(
        &offline_app,
        &format!("/api/portfolios/{pid}/performance?range=all&offline=true"),
    )
    .await;
    assert_eq!(
        (st, off_perf["twr_pct"].as_str()),
        (StatusCode::OK, perf["twr_pct"].as_str())
    );
}

#[tokio::test]
async fn multi_watchlist_crud_and_legacy_alias_work() {
    let app = router(AppState::new(
        Store::open_in_memory().unwrap(),
        sample_provider(),
        Duration::minutes(15),
    ));
    let (st, lists) = get_json(&app, "/api/watchlists").await;
    assert_eq!(
        (
            st,
            lists.as_array().unwrap().len(),
            lists[0]["name"].as_str()
        ),
        (StatusCode::OK, 1, Some("Watchlist"))
    );
    let default_id = lists[0]["id"].as_str().unwrap();
    assert_eq!(
        delete_json(&app, &format!("/api/watchlists/{default_id}"))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    let (st, bio) = post_json(&app, "/api/watchlists", json!({ "name": "Biotech" })).await;
    assert_eq!(st, StatusCode::CREATED);
    let bio_id = bio["id"].as_str().unwrap();
    assert_eq!(
        post_json(&app, "/api/watchlists", json!({ "name": "Biotech" }))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (st, renamed) = patch_json(
        &app,
        &format!("/api/watchlists/{bio_id}"),
        json!({ "name": "Biotech Catalysts" }),
    )
    .await;
    assert_eq!(
        (st, renamed["name"].as_str()),
        (StatusCode::OK, Some("Biotech Catalysts"))
    );

    let (st, added) = post_json(
        &app,
        &format!("/api/watchlists/{bio_id}/items"),
        json!({ "symbol": "AAPL" }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let aapl_id = added["asset"]["id"].as_str().unwrap();
    let (st, items) = get_json(
        &app,
        &format!("/api/watchlists/{bio_id}/items?offline=true"),
    )
    .await;
    assert_eq!(
        (
            st,
            items.as_array().unwrap().len(),
            items[0]["asset"]["ticker"].as_str()
        ),
        (StatusCode::OK, 1, Some("AAPL"))
    );
    let (st, def_items) = get_json(&app, "/api/watchlist?offline=true").await;
    assert_eq!(
        (st, def_items.as_array().unwrap().len()),
        (StatusCode::OK, 0)
    );

    assert_eq!(
        delete_json(&app, &format!("/api/watchlists/{bio_id}/items/{aapl_id}"))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        delete_json(&app, &format!("/api/watchlists/{bio_id}"))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
}
