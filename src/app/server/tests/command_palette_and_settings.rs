use std::sync::Arc;

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use rust_decimal::dec;
use serde_json::json;

use crate::app::server::{ResearchServices, sync_asset_filings_inner};
use crate::app::storage::Store;
use crate::domain::research::{FilingCategory, SecFiling};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::{AssetFundamentals, MockProvider, QuoteSummary};
use crate::research_data::{
    FilingsProvider, FilingsSyncResult, MockResearchProvider, NoopAnalystRatingsProvider,
    XbrlFinancialsProvider, XbrlFinancialsSnapshot,
};

use super::{AppState, get_json, patch_json, post_json, put_json, router, sample_provider, stock};

#[tokio::test]
async fn command_palette_index_returns_local_assets_catalysts_funds_and_alerts() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let (nvda, vrtx, bio_cat) = (
        stock("NVDA", "NVIDIA Corporation"),
        stock("VRTX", "Vertex Pharmaceuticals"),
        stock("BMRN", "BioMarin Pharmaceutical"),
    );
    for a in [&nvda, &vrtx, &bio_cat] {
        store.upsert_asset(a).unwrap();
    }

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

    let (status, prog) = post_json(
        &app,
        &format!("/api/assets/{}/programs", vrtx.id()),
        json!({ "name": "VX-548 (Suzetrigine)", "stage": "phase3", "is_lead": true }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let program_id = prog["id"].as_str().unwrap().to_string();

    let (status, trial) = post_json(
        &app,
        &format!("/api/assets/{}/trials", vrtx.id()),
        json!({
            "nct_id": "NCT05558410",
            "program_id": program_id,
            "brief_title": "Phase 3 Acute Pain Study",
            "phase": "PHASE3",
            "overall_status": "ACTIVE_NOT_RECRUITING"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let trial_id = trial["id"].as_str().unwrap().to_string();

    let fmt_in = |days| {
        (Utc::now().date_naive() + Duration::days(days))
            .format("%Y-%m-%d")
            .to_string()
    };
    let (earnings_date, pdufa_date) = (fmt_in(5), fmt_in(14));

    // Earlier non-biotech + later biotech catalyst on BMRN checks `has_biotech` inspects all upcoming catalysts.
    assert_eq!(
        post_json(
            &app,
            &format!("/api/assets/{}/catalysts", bio_cat.id()),
            json!({
                "title": "Q4 Earnings Release",
                "catalyst_type": "earnings",
                "date_precision": "exact",
                "target_date": earnings_date,
                "impact": "medium",
                "outcome": "upcoming"
            }),
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        post_json(
            &app,
            &format!("/api/assets/{}/catalysts", bio_cat.id()),
            json!({
                "title": "Phase 2 Top-Line Readout",
                "catalyst_type": "phase2_readout",
                "date_precision": "exact",
                "target_date": pdufa_date,
                "impact": "high",
                "outcome": "upcoming"
            }),
        )
        .await
        .0,
        StatusCode::CREATED
    );
    let (status, cat) = post_json(
        &app,
        &format!("/api/assets/{}/catalysts", vrtx.id()),
        json!({
            "title": "VX-548 PDUFA Decision",
            "catalyst_type": "pdufa",
            "date_precision": "exact",
            "target_date": pdufa_date,
            "impact": "binary",
            "outcome": "upcoming",
            "program_id": program_id,
            "trial_id": trial_id
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cat_id = cat["id"].as_str().unwrap().to_string();

    assert_eq!(
        post_json(
            &app,
            "/api/funds",
            json!({
                "cik": "0009999999",
                "name": "Custom Biotech Capital LP",
                "short_name": "Custom Bio",
                "category": "biotech_specialist"
            }),
        )
        .await
        .0,
        StatusCode::CREATED
    );

    let (status, body) = get_json(&app, "/api/command-palette").await;
    assert_eq!(status, StatusCode::OK);
    let assets = body["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 3);

    let find_asset = |id| assets.iter().find(|a| a["asset_id"] == id).unwrap();
    let nvda_entry = find_asset(nvda.id().to_string());
    assert_eq!(
        (&nvda_entry["is_held"], &nvda_entry["has_biotech"]),
        (&json!(true), &json!(false))
    );

    let bmrn_entry = find_asset(bio_cat.id().to_string());
    assert_eq!(
        (
            &bmrn_entry["has_biotech"],
            &bmrn_entry["next_catalyst_type"]
        ),
        (&json!(true), &json!("earnings"))
    );

    let vrtx_entry = find_asset(vrtx.id().to_string());
    assert_eq!(vrtx_entry["is_watchlisted"], true);
    assert_eq!(vrtx_entry["has_biotech"], true);
    assert_eq!(vrtx_entry["lead_stage"], "phase3");
    assert_eq!(vrtx_entry["next_catalyst_type"], "pdufa");
    assert_eq!(vrtx_entry["program_names"][0], "VX-548 (Suzetrigine)");
    assert_eq!(vrtx_entry["trial_nct_ids"][0], "NCT05558410");
    assert_eq!(vrtx_entry["cached_quote"]["price"], "547.34");

    let catalysts = body["catalysts"].as_array().unwrap();
    assert_eq!(catalysts.len(), 3);
    assert_eq!(
        (&catalysts[0]["symbol"], &catalysts[0]["days_until"]),
        (&json!("BMRN"), &json!(5))
    );
    let vrtx_cat = catalysts
        .iter()
        .find(|c| c["id"] == cat_id)
        .expect("expected VRTX PDUFA catalyst");
    assert_eq!(vrtx_cat["symbol"], "VRTX");
    assert_eq!(vrtx_cat["title"], "VX-548 PDUFA Decision");
    assert_eq!(vrtx_cat["program_name"], "VX-548 (Suzetrigine)");
    assert_eq!(vrtx_cat["trial_nct_id"], "NCT05558410");
    assert_eq!(vrtx_cat["days_until"], 14);

    assert!(
        body["funds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["short_name"] == "Custom Bio"),
        "expected custom tracked fund in palette index"
    );
    assert_eq!(body["unread_alerts"], 0);
}

#[tokio::test]
async fn pr14_note_link_validation_dynamic_fx_caching_and_auto_sync_settings() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest qa@example.com")
        .unwrap();
    let (nvo, other) = (stock("NVO", "Novo Nordisk"), stock("OTHR", "Other Bio"));
    store.upsert_asset(&nvo).unwrap();
    store.upsert_asset(&other).unwrap();
    let wl = store.get_or_create_default_watchlist().unwrap();
    store.add_watchlist_member(wl.id, nvo.id()).unwrap();

    let mut funds = AssetFundamentals::empty("NVO", Utc::now());
    funds.market_cap = Some(1_000_000_000);
    store.upsert_cached_fundamentals("NVO", &funds).unwrap();

    let today = Utc::now().date_naive();
    let mk_filing = |acc: &str, form: &str, cat, fdate, rdate, doc, desc| SecFiling {
        asset_id: nvo.id(),
        accession_number: acc.into(),
        form_type: form.into(),
        category: cat,
        filing_date: fdate,
        report_date: rdate,
        primary_document: Some(doc),
        description: Some(desc),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1/f.htm".into(),
        source: "sec_edgar".into(),
        items: Vec::new(),
    };
    let baseline_filing = mk_filing(
        "000111-26-000001",
        "8-K",
        FilingCategory::Material,
        today - Duration::days(3),
        None,
        "f8k.htm".into(),
        "Baseline 8-K".into(),
    );
    let new_10q = mk_filing(
        "000111-26-000002",
        "10-Q",
        FilingCategory::Financial,
        today,
        Some(today),
        "f10q.htm".into(),
        "Q1 10-Q".into(),
    );
    let xbrl_snap = || XbrlFinancialsSnapshot {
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
    };
    let make_services = |filings: Vec<SecFiling>| {
        let mock = Arc::new(
            MockResearchProvider::new()
                .with_filings(
                    nvo.id(),
                    FilingsSyncResult {
                        cik: "0000353278".into(),
                        entity_name: Some("Novo Nordisk A/S".into()),
                        filings,
                    },
                )
                .with_xbrl(nvo.id(), xbrl_snap()),
        );
        ResearchServices {
            analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
            filings: mock.clone() as Arc<dyn FilingsProvider>,
            xbrl: mock as Arc<dyn XbrlFinancialsProvider>,
            ..ResearchServices::default()
        }
    };

    let state = AppState::new(
        store,
        MockProvider::new().with_fx_rate_code("DKK", "USD", dec!(0.145)),
        Duration::minutes(15),
    )
    .with_research_services(make_services(vec![baseline_filing.clone()]));
    let app = router(state.clone());
    let (nvo_id, other_id) = (nvo.id().to_string(), other.id().to_string());

    let (status, nvo_prog) = post_json(
        &app,
        &format!("/api/assets/{nvo_id}/programs"),
        json!({ "name": "CagriSema", "stage": "phase3" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let nvo_prog_id = nvo_prog["id"].as_str().unwrap().to_string();

    let (status, other_prog) = post_json(
        &app,
        &format!("/api/assets/{other_id}/programs"),
        json!({ "name": "Foreign Drug", "stage": "phase1" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let other_prog_id = other_prog["id"].as_str().unwrap().to_string();

    let (status, nvo_cat) = post_json(
        &app,
        &format!("/api/assets/{nvo_id}/catalysts"),
        json!({ "title": "REDEFINE-1 Readout", "date_precision": "exact", "target_date": "2026-11-15" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let nvo_cat_id = nvo_cat["id"].as_str().unwrap().to_string();

    assert_eq!(
        post_json(
            &app,
            &format!("/api/assets/{nvo_id}/notes"),
            json!({ "title": "Bad Link", "program_id": other_prog_id })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let (status, note) = post_json(
        &app,
        &format!("/api/assets/{nvo_id}/notes"),
        json!({
            "title": "Linked Entry",
            "program_id": nvo_prog_id,
            "catalyst_id": nvo_cat_id,
            "filing_accession": "000111-26-000001"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let note_id = note["id"].as_str().unwrap().to_string();
    assert_eq!(
        (&note["program_id"], &note["catalyst_id"]),
        (&json!(nvo_prog_id), &json!(nvo_cat_id))
    );

    let (status, patched) = patch_json(
        &app,
        &format!("/api/notes/{note_id}"),
        json!({ "program_id": null, "catalyst_id": "" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(patched["program_id"].is_null());
    assert!(patched["catalyst_id"].is_null());
    assert_eq!(patched["filing_accession"], "000111-26-000001");

    assert_eq!(
        patch_json(
            &app,
            &format!("/api/notes/{note_id}"),
            json!({ "program_id": "not-a-uuid" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    assert_eq!(
        put_json(
            &app,
            "/api/settings",
            json!({ "sec_held_interval_hours": "99" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, saved_settings) = put_json(
        &app,
        "/api/settings",
        json!({
            "sec_auto_sync_enabled": "false",
            "sec_held_interval_hours": "6",
            "sec_watch_interval_hours": "48",
            "funds_auto_sync_enabled": "false"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved_settings["sec_auto_sync_enabled"]["value"], "false");
    assert_eq!(saved_settings["sec_held_interval_hours"]["value"], "6");
    assert_eq!(saved_settings["sec_watch_interval_hours"]["value"], "48");
    assert_eq!(saved_settings["funds_auto_sync_enabled"]["value"], "false");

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

    let state_v2 = state
        .clone()
        .with_research_services(make_services(vec![new_10q, baseline_filing]));
    let resp2 = sync_asset_filings_inner(&state_v2, nvo.id(), None, true)
        .await
        .unwrap();
    assert_eq!(resp2.new_filings, 1);

    let (status, matrix) = get_json(&app, "/api/research/matrix").await;
    assert_eq!(status, StatusCode::OK);
    let row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["id"] == nvo_id)
        .expect("NVO row in Biotech Matrix");
    assert_eq!(row["enterprise_value_usd"], "884000000.00");

    let (status, alerts_resp) = get_json(&app, "/api/alerts").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        alerts_resp["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["kind"] == "low_runway"),
        "expected LowRunway alert from event-driven XBRL refresh"
    );
}
