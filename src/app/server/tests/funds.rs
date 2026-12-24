use super::{AppState, router, sample_provider, send_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use axum::http::{Method, StatusCode};
use chrono::Duration;
use rust_decimal::{Decimal, dec};
use serde_json::json;
use std::sync::Arc;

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

    // 10b. Multi-quarter activity endpoint returns ordered quarters, top-10 concentration, and QoQ diffs.
    let (status, activity) = send_json(
        &app,
        Method::GET,
        &format!("/api/funds/{}/activity?quarters=4", baker.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(activity["available_periods"].as_array().unwrap().len(), 2);
    assert_eq!(activity["quarters"].as_array().unwrap().len(), 2);
    assert_eq!(activity["quarters"][0]["period_of_report"], "2025-12-31");
    assert_eq!(activity["quarters"][1]["period_of_report"], "2025-09-30");
    assert!(activity["top10_weight_pct"].is_string());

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
