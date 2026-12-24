use super::{AppState, router, sample_provider, send_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::{AssetFundamentals, QuoteSummary};
use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::dec;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;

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
                    subject_cik: None,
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
