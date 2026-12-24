use std::sync::Arc;

use axum::http::StatusCode;
use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};
use serde_json::json;

use crate::app::storage::Store;
use crate::domain::funds::{CusipTickerMapping, FundSearchHit, PutCall};
use crate::domain::research::BiotechFinancials;
use crate::research_data::{
    ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
    InstitutionalHoldingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
    XbrlFinancialsProvider,
};

use super::{
    AppState, ResearchServices, delete_json, get_json, patch_json, post_empty, post_json, put_json,
    router, sample_provider, stock,
};

fn holding(
    cusip: &str,
    issuer_name: &str,
    shares: Decimal,
    value_usd: Decimal,
) -> Fetched13fHolding {
    Fetched13fHolding {
        cusip: cusip.into(),
        put_call: PutCall::Equity,
        issuer_name: issuer_name.into(),
        title_of_class: "COM".into(),
        shares,
        value_usd,
    }
}

fn filing(
    accession: &str,
    period: (i32, u32, u32),
    date: (i32, u32, u32),
    holdings: Vec<Fetched13fHolding>,
) -> Fetched13fFiling {
    Fetched13fFiling {
        accession_number: accession.into(),
        period_of_report: NaiveDate::from_ymd_opt(period.0, period.1, period.2).unwrap(),
        filing_date: NaiveDate::from_ymd_opt(date.0, date.1, date.2).unwrap(),
        is_amendment: false,
        amendment_type: None,
        holdings,
    }
}

fn research_services(mock: Arc<MockResearchProvider>) -> ResearchServices {
    ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    }
}

#[tokio::test]
async fn hedge_funds_13f_sync_diff_consensus_ownership_and_matrix() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();

    let vktx = stock("VKTX", "Viking Therapeutics");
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
                    filing(
                        "0001263508-25-000010",
                        (2025, 9, 30),
                        (2025, 11, 14),
                        vec![
                            holding(
                                "92686J106",
                                "VIKING THERAPEUTICS INC",
                                dec!(2_000_000),
                                dec!(100_000_000),
                            ),
                            holding("111111111", "EXITED BIO", dec!(500_000), dec!(20_000_000)),
                        ],
                    ),
                    filing(
                        "0001263508-26-000011",
                        (2025, 12, 31),
                        (2026, 2, 14),
                        vec![
                            holding(
                                "92686J106",
                                "VIKING THERAPEUTICS INC",
                                dec!(3_000_000),
                                dec!(180_000_000),
                            ),
                            holding(
                                "222222222",
                                "UNMAPPED BIOTECH",
                                dec!(1_000_000),
                                dec!(20_000_000),
                            ),
                        ],
                    ),
                ],
            )
            .with_13f_filings(
                "0001346824",
                vec![filing(
                    "0001346824-26-000001",
                    (2025, 12, 31),
                    (2026, 2, 14),
                    vec![holding(
                        "92686J106",
                        "VIKING THERAPEUTICS INC",
                        dec!(2_000_000),
                        dec!(120_000_000),
                    )],
                )],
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

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(research_services(mock));
    let app = router(state.clone());

    let (status, funds) = get_json(&app, "/api/funds").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(funds.as_array().unwrap().len(), 9);

    let (status, hits) = get_json(&app, "/api/funds/search?q=avidity").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hits[0]["cik"], "0001657335");

    let (status, created) = post_json(
        &app,
        "/api/funds",
        json!({ "cik": "1657335", "name": "Avidity Partners Management LP", "short_name": "Avidity" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["cik"], "0001657335");
    let custom_id = created["id"].as_str().unwrap();

    assert_eq!(
        post_json(
            &app,
            "/api/funds",
            json!({ "cik": "0001657335", "name": "Dup" })
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        delete_json(&app, &format!("/api/funds/{custom_id}"))
            .await
            .0,
        StatusCode::NO_CONTENT
    );

    let (status, sync1) = post_empty(&app, &format!("/api/funds/{}/sync", baker.id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync1["filings_synced"], 2);
    assert_eq!(sync1["quarters_synced"], 2);
    assert_eq!(sync1["cusips_resolved"], 1);
    assert_eq!(sync1["unmapped_cusips"], 2);

    let (status, sync2) = post_empty(&app, &format!("/api/funds/{}/sync", ra.id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync2["filings_synced"], 1);

    let (status, h_resp) = get_json(&app, &format!("/api/funds/{}/holdings", baker.id)).await;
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

    let (status, mapped) = put_json(
        &app,
        "/api/funds/cusip-map/222222222",
        json!({ "ticker": "unmp", "exchange": "NASDAQ" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mapped["ticker"], "UNMP");
    assert_eq!(mapped["source"], "manual");

    let (status, consensus) = get_json(&app, "/api/funds/consensus").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(consensus["synced_funds_count"], 2);
    assert_eq!(consensus["rows"][0]["ticker"], "VKTX");
    assert_eq!(consensus["rows"][0]["holders_count"], 2);

    let (status, own) = get_json(&app, &format!("/api/assets/{}/fund-ownership", vktx.id())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(own["holders_count"], 2);
    assert_eq!(own["added_or_new_count"], 1);
    assert_eq!(own["total_pct_of_shares_outstanding"], "5.00");

    let (status, matrix) = get_json(&app, "/api/research/matrix").await;
    assert_eq!(status, StatusCode::OK);
    let row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["ticker"] == "VKTX")
        .unwrap();
    assert_eq!(row["tracked_funds_count"], 2);
    assert_eq!(row["tracked_funds_added_count"], 1);

    let (status, resync) = post_empty(&app, &format!("/api/funds/{}/sync", baker.id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resync["filings_synced"], 0);

    let (status, activity) = get_json(
        &app,
        &format!("/api/funds/{}/activity?quarters=4", baker.id),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(activity["available_periods"].as_array().unwrap().len(), 2);
    assert_eq!(activity["quarters"].as_array().unwrap().len(), 2);
    assert_eq!(activity["quarters"][0]["period_of_report"], "2025-12-31");
    assert_eq!(activity["quarters"][1]["period_of_report"], "2025-09-30");
    assert!(activity["top10_weight_pct"].is_string());

    let (status, patched) = patch_json(
        &app,
        &format!("/api/funds/{}", ra.id),
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["enabled"], false);

    let (status, own_after_disable) =
        get_json(&app, &format!("/api/assets/{}/fund-ownership", vktx.id())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(own_after_disable["holders_count"], 1);

    let (status, cleared) = put_json(
        &app,
        "/api/funds/cusip-map/92686J106",
        json!({ "ticker": null }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cleared["ticker"].is_null());

    let (status, own_cleared) =
        get_json(&app, &format!("/api/assets/{}/fund-ownership", vktx.id())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(own_cleared["holders_count"], 0);

    assert_eq!(
        put_json(
            &app,
            "/api/funds/cusip-map/92686J106",
            json!({ "ticker": "BAD TICKER!" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get_json(&app, "/api/funds/search?q=0000000000").await.0,
        StatusCode::BAD_REQUEST
    );

    let orbimed = funds
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["short_name"] == "OrbiMed")
        .unwrap();
    assert_eq!(
        get_json(
            &app,
            &format!(
                "/api/funds/{}/holdings?period=2025-12-31",
                orbimed["id"].as_str().unwrap()
            )
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn fund_sync_persists_filings_with_warning_when_openfigi_fails() {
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
                vec![filing(
                    "0001263508-26-000099",
                    (2025, 12, 31),
                    (2026, 2, 14),
                    vec![holding(
                        "92686J106",
                        "VIKING THERAPEUTICS INC",
                        dec!(1_000_000),
                        dec!(50_000_000),
                    )],
                )],
            )
            .with_cusip_error("OpenFIGI rate limit exceeded (HTTP 429)"),
    );

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(research_services(mock));
    let app = router(state);

    let (status, sync_res) = post_empty(&app, &format!("/api/funds/{}/sync", baker.id)).await;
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
