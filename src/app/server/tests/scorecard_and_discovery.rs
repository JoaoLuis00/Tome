use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::http::StatusCode;
use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::dec;
use serde_json::json;

use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::discovery::Discovery13dgFiling;
use crate::domain::funds::{CusipTickerMapping, FundCategory, PutCall, TrackedFund};
use crate::domain::research::{
    BiotechFinancials, ClinicalTrialSearchHit, DrugModality, DrugProgram, FilingCategory,
    ProgramStage, SecFiling, SecFilingDocument, TrialProtocolDetails,
};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::{DrugProgramId, TrackedFundId};
use crate::market_data::{AssetFundamentals, QuoteSummary};
use crate::research_data::{
    ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
    FilingsSyncResult, InstitutionalHoldingsProvider, MockResearchProvider,
    NoopAnalystRatingsProvider, XbrlFinancialsProvider, XbrlFinancialsSnapshot,
};

use super::{
    AppState, delete_json, get_json, post_empty, post_json, put_json, router, sample_provider,
    stock,
};

#[tokio::test]
async fn scorecard_rest_endpoints_and_matrix_summary() {
    let store = Store::open_in_memory().unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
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

    let app = router(AppState::new(
        store,
        sample_provider(),
        Duration::minutes(15),
    ));

    let (status, sc) = get_json(&app, &format!("/api/assets/{aid}/scorecard")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sc["rules"].as_array().unwrap().len(), 7);
    assert_eq!(sc["rules"][4]["effective_status"], "pass");

    let (status, updated) = put_json(
        &app,
        &format!("/api/assets/{aid}/scorecard/rule_2_acquirer_value"),
        json!({ "status_override": "pass", "rationale": "Strong bolt-on", "acquirer_fit_note": "PFE / LLY" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["rules"][1]["effective_status"], "pass");
    assert_eq!(updated["rules"][1]["is_overridden"], true);

    let (status, matrix) = get_json(&app, "/api/research/matrix").await;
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

    let (status, reset) = delete_json(
        &app,
        &format!("/api/assets/{aid}/scorecard/rule_2_acquirer_value"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reset["rules"][1]["effective_status"], "needs_data");
    assert_eq!(reset["rules"][1]["is_overridden"], false);
}

#[tokio::test]
async fn opportunity_discovery_radar_sync_triage_and_quick_screen_end_to_end() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest dev@example.com")
        .unwrap();
    let (now, today) = (Utc::now(), Utc::now().date_naive());

    let pf = store.get_or_create_default_portfolio().unwrap();
    let (vktx, cytk, gpcr) = (
        stock("VKTX", "Viking Therapeutics"),
        stock("CYTK", "Cytokinetics"),
        stock("GPCR", "Structure Therapeutics Inc."),
    );
    for a in [&vktx, &cytk, &gpcr] {
        store.upsert_asset(a).unwrap();
    }
    let tx = Transaction::new(
        pf.id(),
        vktx.id(),
        today - Duration::days(30),
        TransactionType::buy(dec!(100), dec!(45)).unwrap(),
        Some("core".into()),
    )
    .unwrap();
    store.upsert_transaction(&tx).unwrap();

    let cytk_prices = BTreeMap::from([
        (today - Duration::days(90), dec!(60)),
        (today - Duration::days(45), dec!(62)),
        (today, dec!(39.6)),
    ]);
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
    cytk_fin.override_quarterly_burn = Some(dec!(90_000_000));
    cytk_fin.override_updated_at = Some(now);
    store.upsert_biotech_financials(&cytk_fin).unwrap();

    let get_or_create_fund =
        |cik: &str, name: &str, short_name: &str| match store.get_tracked_fund_by_cik(cik).unwrap()
        {
            Some(existing) => existing,
            None => {
                let f = TrackedFund {
                    id: TrackedFundId::new(),
                    cik: cik.into(),
                    name: name.into(),
                    short_name: short_name.into(),
                    category: FundCategory::BiotechSpecialist,
                    enabled: true,
                    created_at: now,
                };
                store.create_tracked_fund(&f).unwrap();
                f
            }
        };
    let f1 = get_or_create_fund("0001263508", "Baker Bros Advisors LP", "Baker Bros");
    let f2 = get_or_create_fund("0001346824", "RA Capital Management LP", "RA Capital");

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
    let cusip_lookup: HashMap<String, CusipTickerMapping> = cusip_mappings
        .into_iter()
        .map(|m| (m.cusip.clone(), m))
        .collect();
    let ticker_to_asset = HashMap::from([("VKTX".into(), vktx.id()), ("CYTK".into(), cytk.id())]);

    let h = |cusip: &str, issuer_name: &str, shares, value_usd| Fetched13fHolding {
        cusip: cusip.into(),
        put_call: PutCall::Equity,
        issuer_name: issuer_name.into(),
        title_of_class: "COM".into(),
        shares,
        value_usd,
    };
    let (q_prev, q_cur) = (
        NaiveDate::from_ymd_opt(2026, 6, 30).unwrap(),
        NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
    );
    for fund in [&f1, &f2] {
        let mut h_cur = vec![
            h(
                "92686J106",
                "Viking Therapeutics Inc.",
                dec!(1_200_000),
                dec!(60_000_000),
            ),
            h(
                "92337R101",
                "Vera Therapeutics Inc.",
                dec!(800_000),
                dec!(30_000_000),
            ),
        ];
        if fund.short_name == "Baker Bros" {
            h_cur.push(h(
                "23282W605",
                "Cytokinetics Inc.",
                dec!(900_000),
                dec!(35_000_000),
            ));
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
                        holdings: vec![h(
                            "92686J106",
                            "Viking Therapeutics Inc.",
                            dec!(1_000_000),
                            dec!(50_000_000),
                        )],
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
        filings: Arc::clone(&mock_research) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock_research) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock_research) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock_research as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    let app = router(
        AppState::new(store, market_provider, Duration::minutes(15))
            .with_research_services(services),
    );

    let (status, radar0) = get_json(&app, "/api/research/discover").await;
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

    let (status, synced) = post_empty(&app, "/api/research/discover/sync").await;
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

    let (status, qs) = post_json(
        &app,
        "/api/research/discover/quick-screen",
        json!({ "ticker": "GPCR", "nct_id": "NCT06598765" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(qs["sync_summary"]["quote_synced"], true);
    assert_eq!(qs["sync_summary"]["fundamentals_synced"], true);
    assert_eq!(qs["sync_summary"]["filing_docs_cached"], 1);
    assert_eq!(qs["sync_summary"]["xbrl_synced"], true);
    assert_eq!(qs["sync_summary"]["trials_tracked"], 1);
    assert_eq!(qs["scorecard"]["rules"].as_array().unwrap().len(), 7);
    assert_eq!(qs["scorecard"]["rules"][3]["effective_status"], "pass");

    assert_eq!(
        put_json(
            &app,
            "/api/research/discover/state/ticker:GPCR",
            json!({ "state": "snoozed", "snooze_days": 14, "ticker": "GPCR", "reason": "Review next fortnight" }),
        )
        .await
        .0,
        StatusCode::OK
    );

    let (status, filtered) = get_json(&app, "/api/research/discover").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered["counts"]["hidden_count"], 1);
    assert!(
        filtered["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["ticker"] != "GPCR")
    );

    assert_eq!(
        delete_json(&app, "/api/research/discover/state/ticker:GPCR")
            .await
            .0,
        StatusCode::NO_CONTENT
    );

    let (status, visible_again) = get_json(&app, "/api/research/discover").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        visible_again["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["ticker"] == "GPCR" && c["in_watchlist"] == true)
    );
}
