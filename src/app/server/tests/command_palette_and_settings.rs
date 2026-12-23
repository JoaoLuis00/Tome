use super::{AppState, router, sample_provider, send_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::{MockProvider, QuoteSummary};
use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::dec;
use serde_json::json;
use std::sync::Arc;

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
                first_trade_date: None,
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
