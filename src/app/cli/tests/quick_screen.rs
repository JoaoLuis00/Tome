use std::collections::HashMap;
use std::sync::Arc;

use chrono::{Duration, NaiveDate, Utc};
use clap::Parser;
use rust_decimal::dec;

use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::funds::{CusipTickerMapping, PutCall};
use crate::domain::research::{ClinicalTrialSearchHit, DatePrecision, FilingCategory, SecFiling};
use crate::market_data::{AssetFundamentals, AssetMetadata, MockProvider, QuoteSummary};
use crate::research_data::{
    ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
    FilingsSyncResult, InstitutionalHoldingsProvider, MockResearchProvider,
    NoopAnalystRatingsProvider, XbrlFinancialsProvider, XbrlFinancialsSnapshot,
};

use super::{Cli, execute_with_research};

fn make_trial_hit(
    nct_id: &str,
    sponsor: &str,
    phase: &str,
    status: &str,
    pcd: Option<NaiveDate>,
) -> ClinicalTrialSearchHit {
    ClinicalTrialSearchHit {
        nct_id: nct_id.into(),
        brief_title: format!("{phase} {nct_id} Study"),
        sponsor: sponsor.into(),
        phase: phase.into(),
        overall_status: status.into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(320),
        primary_completion_date: pcd,
        primary_completion_precision: pcd.map(|_| DatePrecision::Month),
        completion_date: None,
        protocol: None,
    }
}

#[tokio::test]
async fn research_sync_refreshes_market_data_enables_rule7_and_discovers_active_trials() {
    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics, Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store
        .set_setting("sec_user_agent", "TomeCLI test@example.com")
        .unwrap();

    let now = Utc::now();
    let today = now.date_naive();
    let pcd_ph3 = today + Duration::days(180);
    let pcd_ph2 = today + Duration::days(90);

    let mut quote = QuoteSummary::from_price("VKTX", dec!(48.50), now);
    quote.fifty_two_week_low = Some(dec!(24.00));
    quote.fifty_two_week_high = Some(dec!(82.00));

    let mut fundamentals = AssetFundamentals::empty("VKTX", now);
    fundamentals.market_cap = Some(5_400_000_000);
    fundamentals.target_mean = Some(dec!(95.00));

    let market_provider = MockProvider::new()
        .with_quote_summary(vktx.id(), quote)
        .with_fundamentals(vktx.id(), fundamentals);

    let mock_research = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_filings(
                vktx.id(),
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("VIKING THERAPEUTICS, INC.".into()),
                    filings: vec![SecFiling {
                        asset_id: vktx.id(),
                        accession_number: "0001607678-26-000011".into(),
                        form_type: "10-Q".into(),
                        category: FilingCategory::Financial,
                        filing_date: today - Duration::days(10),
                        report_date: Some(today - Duration::days(30)),
                        primary_document: Some("q3.htm".into()),
                        description: Some("Form 10-Q".into()),
                        sec_url: "https://example.test/q3.htm".into(),
                        source: "mock_sec".into(),
                        items: Vec::new(),
                    }],
                },
            )
            .with_xbrl(
                vktx.id(),
                XbrlFinancialsSnapshot {
                    cik: "0001607678".into(),
                    entity_name: Some("VIKING THERAPEUTICS, INC.".into()),
                    reporting_currency: "USD".into(),
                    cash_and_equivalents: Some(dec!(900_000_000)),
                    marketable_securities: None,
                    total_debt: Some(dec!(0)),
                    quarterly_operating_burn: Some(dec!(60_000_000)),
                    rd_expense_ttm: Some(dec!(180_000_000)),
                    shares_outstanding: Some(dec!(111_000_000)),
                    shares_1y_ago: Some(dec!(105_000_000)),
                    shares_3y_ago: None,
                    period_end_date: Some(today - Duration::days(30)),
                },
            )
            .with_trial_search(
                "VIKING THERAPEUTICS",
                vec![
                    make_trial_hit(
                        "NCT06000001",
                        "Viking Therapeutics, Inc.",
                        "PHASE3",
                        "RECRUITING",
                        Some(pcd_ph3),
                    ),
                    make_trial_hit(
                        "NCT06000002",
                        "Viking Therapeutics, Inc.",
                        "PHASE2",
                        "ACTIVE_NOT_RECRUITING",
                        Some(pcd_ph2),
                    ),
                    make_trial_hit(
                        "NCT06000003",
                        "Viking Therapeutics, Inc.",
                        "PHASE2",
                        "COMPLETED",
                        Some(today - Duration::days(60)),
                    ),
                    make_trial_hit(
                        "NCT06000004",
                        "Viking Therapeutics, Inc.",
                        "PHASE4",
                        "RECRUITING",
                        Some(pcd_ph3),
                    ),
                    make_trial_hit(
                        "NCT06000005",
                        "Unrelated Pharma Corp.",
                        "PHASE3",
                        "RECRUITING",
                        Some(pcd_ph3),
                    ),
                ],
            ),
    );

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock_research) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock_research) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock_research) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: Arc::clone(&mock_research)
            as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    // Full sync refreshes Yahoo quote + fundamentals and discovers active Phase 1–3 trials
    let cli = Cli::try_parse_from(["tome", "research", "sync", "VKTX", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(cli, &store, &market_provider, &services, &mut buf)
        .await
        .unwrap();
    let sync_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(sync_json["quote_synced"], true);
    assert_eq!(sync_json["fundamentals_synced"], true);
    assert_eq!(sync_json["quote_price"], "48.50");
    assert_eq!(sync_json["market_cap"], 5_400_000_000_u64);
    assert_eq!(sync_json["analyst_target_mean"], "95.00");
    assert_eq!(sync_json["trials_discovered"], 2);

    let stored_trials = store.list_clinical_trials(vktx.id()).unwrap();
    let ncts: Vec<&str> = stored_trials.iter().map(|t| t.nct_id.as_str()).collect();
    assert_eq!(ncts.len(), 2);
    assert!(ncts.contains(&"NCT06000001"));
    assert!(ncts.contains(&"NCT06000002"));

    // Scorecard Rule 7 (valuation_asymmetry) is immediately populated instead of NeedsData
    let sc_cli = Cli::try_parse_from(["tome", "research", "scorecard", "VKTX", "--json"]).unwrap();
    let mut sc_buf = Vec::new();
    execute_with_research(sc_cli, &store, &market_provider, &services, &mut sc_buf)
        .await
        .unwrap();
    let sc_json: serde_json::Value = serde_json::from_slice(&sc_buf).unwrap();
    let rule7 = sc_json["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["rule_number"] == 7)
        .expect("Rule 7 should be present");
    assert_ne!(
        rule7["effective_status"], "needs_data",
        "Rule 7 should evaluate immediately after sync: {rule7}"
    );

    // Also verify `--trials-only` auto-discovers active trials for a fresh ticker
    let alms = Asset::new(
        Ticker::new("ALMS"),
        "Alumis Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&alms).unwrap();
    let alms_mock = Arc::new(MockResearchProvider::new().with_trial_search(
        "Alumis",
        vec![make_trial_hit(
            "NCT07000001",
            "Alumis Inc.",
            "PHASE3",
            "RECRUITING",
            Some(pcd_ph3),
        )],
    ));
    let alms_services = ResearchServices {
        clinical_trials: alms_mock as Arc<dyn ClinicalTrialsProvider>,
        ..ResearchServices::default()
    };
    let trials_cli = Cli::try_parse_from([
        "tome",
        "research",
        "sync",
        "ALMS",
        "--trials-only",
        "--json",
    ])
    .unwrap();
    let mut tbuf = Vec::new();
    execute_with_research(
        trials_cli,
        &store,
        &MockProvider::new(),
        &alms_services,
        &mut tbuf,
    )
    .await
    .unwrap();
    let tjson: serde_json::Value = serde_json::from_slice(&tbuf).unwrap();
    assert_eq!(tjson["trials_discovered"], 1);
    assert_eq!(store.list_clinical_trials(alms.id()).unwrap().len(), 1);
}

#[tokio::test]
async fn research_quick_screen_multi_ticker_registers_syncs_and_summarizes() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeCLI test@example.com")
        .unwrap();

    let now = Utc::now();
    let today = now.date_naive();
    let pcd = today + Duration::days(150);

    // Use the preset Baker Bros specialist 13F fund seeded by migrations
    let baker = store
        .get_tracked_fund_by_cik("0001263508")
        .unwrap()
        .expect("preset Baker Bros fund should be seeded");
    let cusip_mapping = CusipTickerMapping {
        cusip: "92686J106".into(),
        ticker: Some("VKTX".into()),
        exchange: Some("NASDAQ".into()),
        figi: None,
        name: Some("Viking Therapeutics, Inc.".into()),
        source: "test".into(),
        updated_at: now,
    };
    store
        .upsert_cusip_mappings(std::slice::from_ref(&cusip_mapping), false)
        .unwrap();
    let mut cusip_map = HashMap::new();
    cusip_map.insert("92686J106".to_string(), cusip_mapping);
    store
        .save_fund_13f_filings(
            baker.id,
            &[Fetched13fFiling {
                accession_number: "0001263508-26-000001".into(),
                period_of_report: today - Duration::days(45),
                filing_date: today - Duration::days(15),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![Fetched13fHolding {
                    cusip: "92686J106".into(),
                    issuer_name: "VIKING THERAPEUTICS INC".into(),
                    title_of_class: "COM".into(),
                    put_call: PutCall::Equity,
                    shares: dec!(9_000_000),
                    value_usd: dec!(450_000_000),
                }],
            }],
            &cusip_map,
            &HashMap::new(),
        )
        .unwrap();

    // Note: neither VKTX nor UNKNOWNX is registered in `store` yet.
    // MockProvider knows VKTX metadata/quote/fundamentals by symbol, while UNKNOWNX exercises fallback registration.
    let vktx_meta = AssetMetadata {
        symbol: "VKTX".into(),
        name: "Viking Therapeutics, Inc.".into(),
        exchange: "NASDAQ".into(),
        currency: Currency::Usd,
        asset_type: AssetType::Stock,
    };
    let mut vktx_quote = QuoteSummary::from_price("VKTX", dec!(50.00), now);
    vktx_quote.fifty_two_week_low = Some(dec!(25.00));
    vktx_quote.fifty_two_week_high = Some(dec!(80.00));
    let mut vktx_fund = AssetFundamentals::empty("VKTX", now);
    vktx_fund.market_cap = Some(5_000_000_000);
    vktx_fund.target_mean = Some(dec!(92.00));

    let market_provider = MockProvider::new()
        .with_metadata(vktx_meta)
        .with_quote_summary_for_symbol("VKTX", vktx_quote)
        .with_fundamentals_for_symbol("VKTX", vktx_fund);

    let mock_research = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_filings_by_ticker(
                "VKTX",
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("VIKING THERAPEUTICS, INC.".into()),
                    filings: vec![SecFiling {
                        asset_id: crate::ids::AssetId::new(),
                        accession_number: "0001607678-26-000099".into(),
                        form_type: "8-K".into(),
                        category: FilingCategory::Material,
                        filing_date: today - Duration::days(5),
                        report_date: None,
                        primary_document: Some("k8.htm".into()),
                        description: Some("Form 8-K".into()),
                        sec_url: "https://example.test/k8.htm".into(),
                        source: "mock_sec".into(),
                        items: vec!["5.02".into()],
                    }],
                },
            )
            .with_xbrl_by_ticker(
                "VKTX",
                XbrlFinancialsSnapshot {
                    cik: "0001607678".into(),
                    entity_name: Some("VIKING THERAPEUTICS, INC.".into()),
                    reporting_currency: "USD".into(),
                    cash_and_equivalents: Some(dec!(1_000_000_000)),
                    marketable_securities: None,
                    total_debt: Some(dec!(0)),
                    quarterly_operating_burn: Some(dec!(50_000_000)),
                    rd_expense_ttm: Some(dec!(160_000_000)),
                    shares_outstanding: Some(dec!(100_000_000)),
                    shares_1y_ago: Some(dec!(98_000_000)),
                    shares_3y_ago: None,
                    period_end_date: Some(today),
                },
            )
            .with_trial_search(
                "VIKING THERAPEUTICS",
                vec![make_trial_hit(
                    "NCT06111111",
                    "Viking Therapeutics, Inc.",
                    "PHASE3",
                    "RECRUITING",
                    Some(pcd),
                )],
            ),
    );

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock_research) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock_research) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock_research) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: Arc::clone(&mock_research)
            as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    let cli = Cli::try_parse_from([
        "tome",
        "research",
        "quick-screen",
        "VKTX",
        "UNKNOWNX",
        "--watchlist",
        "--json",
    ])
    .unwrap();
    let mut buf = Vec::new();
    execute_with_research(cli, &store, &market_provider, &services, &mut buf)
        .await
        .unwrap();

    let rows: Vec<serde_json::Value> = serde_json::from_slice(&buf).unwrap();
    assert_eq!(rows.len(), 2);

    let v = &rows[0];
    assert_eq!(v["ticker"], "VKTX");
    assert_eq!(v["registered_new"], true);
    assert_eq!(v["price"], "50.00");
    assert_eq!(v["market_cap"], 5_000_000_000_u64);
    assert_eq!(v["cash"], "1000000000");
    assert_eq!(v["est_ev_usd"], "4000000000.00");
    assert_eq!(v["runway_months"], "60.0");
    assert_eq!(v["specialist_13f_count"], 1);
    assert_eq!(v["specialist_13f_funds"][0], "Baker Bros");
    assert_eq!(v["sync_summary"]["trials_discovered"], 1);
    assert_eq!(v["top_catalysts"].as_array().unwrap().len(), 1);
    assert!(
        v["top_catalysts"][0]["title"]
            .as_str()
            .unwrap()
            .contains("NCT06111111")
    );
    let v_rule7 = v["scorecard"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["rule_number"] == 7)
        .unwrap();
    assert_ne!(v_rule7["effective_status"], "needs_data");

    // UNKNOWNX registered via fallback and surfaced warnings without aborting the batch
    let u = &rows[1];
    assert_eq!(u["ticker"], "UNKNOWNX");
    assert_eq!(u["registered_new"], true);
    assert!(!u["sync_summary"]["warnings"].as_array().unwrap().is_empty());

    // Both assets were staged into the default Watchlist
    let wl = store.get_or_create_default_watchlist().unwrap();
    let members = store.list_watchlist_members(wl.id).unwrap();
    assert_eq!(members.len(), 2);

    // Compact table rendering (offline) includes headers and both tickers
    let tbl_cli = Cli::try_parse_from([
        "tome",
        "research",
        "quick-screen",
        "VKTX",
        "UNKNOWNX",
        "--offline",
    ])
    .unwrap();
    let mut tbuf = Vec::new();
    execute_with_research(tbl_cli, &store, &market_provider, &services, &mut tbuf)
        .await
        .unwrap();
    let table = String::from_utf8(tbuf).unwrap();
    assert!(table.contains("TICKER"));
    assert!(table.contains("EST EV"));
    assert!(table.contains("SCORECARD"));
    assert!(table.contains("FORENSICS"));
    assert!(table.contains("VKTX"));
    assert!(table.contains("UNKNOWNX"));
    assert!(table.contains("4.00B"));
}
