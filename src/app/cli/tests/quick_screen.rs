use std::collections::HashMap;
use std::sync::Arc;

use chrono::{Duration, Utc};
use rust_decimal::dec;

use super::{
    cusip_mapping, eq_holding, exec_res_json, exec_res_ok, filing_13f, make_sec_filing,
    make_trial_hit, mock_services, seed_us_stock,
};
use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::asset::{AssetType, Currency};
use crate::domain::research::FilingCategory;
use crate::market_data::{AssetFundamentals, AssetMetadata, MockProvider, QuoteSummary};
use crate::research_data::{
    ClinicalTrialsProvider, FilingsSyncResult, MockResearchProvider, XbrlFinancialsSnapshot,
};

#[tokio::test]
async fn research_sync_refreshes_market_data_enables_rule7_and_discovers_active_trials() {
    let store = Store::open_in_memory().unwrap();
    let vktx = seed_us_stock(&store, "VKTX", "Viking Therapeutics, Inc.");
    store
        .set_setting("sec_user_agent", "TomeCLI test@example.com")
        .unwrap();

    let now = Utc::now();
    let today = now.date_naive();
    let (pcd_ph3, pcd_ph2) = (today + Duration::days(180), today + Duration::days(90));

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
                    filings: vec![make_sec_filing(
                        vktx.id(),
                        "0001607678-26-000011",
                        "10-Q",
                        FilingCategory::Financial,
                        today - Duration::days(10),
                        vec![],
                    )],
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
    let services = mock_services(mock_research);

    let sync_json = exec_res_json(
        &store,
        &market_provider,
        &services,
        &["tome", "research", "sync", "VKTX", "--json"],
    )
    .await;
    assert_eq!(sync_json["quote_synced"], true);
    assert_eq!(sync_json["fundamentals_synced"], true);
    assert_eq!(sync_json["quote_price"], "48.50");
    assert_eq!(sync_json["market_cap"], 5_400_000_000_u64);
    assert_eq!(sync_json["analyst_target_mean"], "95.00");
    assert_eq!(sync_json["trials_discovered"], 2);

    let ncts: Vec<String> = store
        .list_clinical_trials(vktx.id())
        .unwrap()
        .into_iter()
        .map(|t| t.nct_id)
        .collect();
    assert_eq!(ncts.len(), 2);
    assert!(ncts.iter().any(|n| n == "NCT06000001") && ncts.iter().any(|n| n == "NCT06000002"));

    let sc_json = exec_res_json(
        &store,
        &market_provider,
        &services,
        &["tome", "research", "scorecard", "VKTX", "--json"],
    )
    .await;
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

    let alms = seed_us_stock(&store, "ALMS", "Alumis Inc.");
    let alms_services = ResearchServices {
        clinical_trials: Arc::new(MockResearchProvider::new().with_trial_search(
            "Alumis",
            vec![make_trial_hit(
                "NCT07000001",
                "Alumis Inc.",
                "PHASE3",
                "RECRUITING",
                Some(pcd_ph3),
            )],
        )) as Arc<dyn ClinicalTrialsProvider>,
        ..ResearchServices::default()
    };
    let tjson = exec_res_json(
        &store,
        &MockProvider::new(),
        &alms_services,
        &[
            "tome",
            "research",
            "sync",
            "ALMS",
            "--trials-only",
            "--json",
        ],
    )
    .await;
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

    let baker = store
        .get_tracked_fund_by_cik("0001263508")
        .unwrap()
        .expect("preset Baker Bros fund should be seeded");
    let mapping = cusip_mapping("92686J106", "VKTX", "Viking Therapeutics, Inc.", "test");
    store
        .upsert_cusip_mappings(std::slice::from_ref(&mapping), false)
        .unwrap();
    let cusip_map = HashMap::from([("92686J106".to_string(), mapping)]);
    store
        .save_fund_13f_filings(
            baker.id,
            &[filing_13f(
                "0001263508-26-000001",
                today - Duration::days(45),
                today - Duration::days(15),
                vec![eq_holding(
                    "92686J106",
                    "VIKING THERAPEUTICS INC",
                    dec!(9_000_000),
                    dec!(450_000_000),
                )],
            )],
            &cusip_map,
            &HashMap::new(),
        )
        .unwrap();

    let mut vktx_quote = QuoteSummary::from_price("VKTX", dec!(50.00), now);
    vktx_quote.fifty_two_week_low = Some(dec!(25.00));
    vktx_quote.fifty_two_week_high = Some(dec!(80.00));
    let mut vktx_fund = AssetFundamentals::empty("VKTX", now);
    vktx_fund.market_cap = Some(5_000_000_000);
    vktx_fund.target_mean = Some(dec!(92.00));

    let market_provider = MockProvider::new()
        .with_metadata(AssetMetadata {
            symbol: "VKTX".into(),
            name: "Viking Therapeutics, Inc.".into(),
            exchange: "NASDAQ".into(),
            currency: Currency::Usd,
            asset_type: AssetType::Stock,
        })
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
                    filings: vec![make_sec_filing(
                        crate::ids::AssetId::new(),
                        "0001607678-26-000099",
                        "8-K",
                        FilingCategory::Material,
                        today - Duration::days(5),
                        vec!["5.02"],
                    )],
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
    let services = mock_services(mock_research);

    let rows = exec_res_json(
        &store,
        &market_provider,
        &services,
        &[
            "tome",
            "research",
            "quick-screen",
            "VKTX",
            "UNKNOWNX",
            "--watchlist",
            "--json",
        ],
    )
    .await;
    let rows = rows.as_array().unwrap();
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

    let u = &rows[1];
    assert_eq!(u["ticker"], "UNKNOWNX");
    assert_eq!(u["registered_new"], true);
    assert!(!u["sync_summary"]["warnings"].as_array().unwrap().is_empty());

    let wl = store.get_or_create_default_watchlist().unwrap();
    assert_eq!(store.list_watchlist_members(wl.id).unwrap().len(), 2);

    let table = exec_res_ok(
        &store,
        &market_provider,
        &services,
        &[
            "tome",
            "research",
            "quick-screen",
            "VKTX",
            "UNKNOWNX",
            "--offline",
        ],
    )
    .await;
    for needle in [
        "TICKER",
        "EST EV",
        "SCORECARD",
        "FORENSICS",
        "VKTX",
        "UNKNOWNX",
        "4.00B",
    ] {
        assert!(table.contains(needle));
    }
}
