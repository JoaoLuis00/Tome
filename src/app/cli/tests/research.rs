use std::sync::Arc;

use chrono::{Duration, NaiveDate, Utc};
use clap::Parser;
use rust_decimal::dec;

use super::{
    Cli, CliError, exec_res_err, exec_res_json, exec_res_ok, make_catalyst, make_trial,
    mock_services, seed_us_stock,
};
use crate::app::storage::Store;
use crate::domain::research::{
    CatalystImpact, CatalystType, ClinicalTrialSearchHit, DatePrecision, FilingCategory, SecFiling,
};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::MockProvider;
use crate::research_data::{FilingsSyncResult, MockResearchProvider, XbrlFinancialsSnapshot};

#[tokio::test]
async fn research_sync_and_runway_cli_commands_work_offline() {
    let store = Store::open_in_memory().unwrap();
    let vktx = seed_us_stock(&store, "VKTX", "Viking Therapeutics");
    store
        .set_setting("sec_user_agent", "TomeCLI test@example.com")
        .unwrap();

    let mock_sec = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_filings(
                vktx.id(),
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics, Inc.".into()),
                    filings: vec![SecFiling {
                        asset_id: vktx.id(),
                        accession_number: "0001607678-26-000010".into(),
                        form_type: "10-Q".into(),
                        category: FilingCategory::Financial,
                        filing_date: NaiveDate::from_ymd_opt(2026, 4, 28).unwrap(),
                        report_date: NaiveDate::from_ymd_opt(2026, 3, 31),
                        primary_document: Some("q1.htm".into()),
                        description: Some("Form 10-Q".into()),
                        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000010/q1.htm".into(),
                        source: "mock_sec".into(),
                        items: Vec::new(),
                    }],
                },
            )
            .with_xbrl(
                vktx.id(),
                XbrlFinancialsSnapshot {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics, Inc.".into()),
                    reporting_currency: "USD".into(),
                    cash_and_equivalents: Some(dec!(360_000_000)),
                    marketable_securities: None,
                    total_debt: Some(dec!(25_000_000)),
                    quarterly_operating_burn: Some(dec!(60_000_000)),
                    rd_expense_ttm: Some(dec!(140_000_000)),
                    shares_outstanding: Some(dec!(110_000_000)),
                    shares_1y_ago: Some(dec!(100_000_000)),
                    shares_3y_ago: None,
                    period_end_date: Some(Utc::now().date_naive()),
                },
            ),
    );
    let services = mock_services(mock_sec);
    let p = MockProvider::new();

    let sync_out = exec_res_ok(&store, &p, &services, &["tome", "research", "sync", "VKTX"]).await;
    assert!(
        sync_out.contains("0001607678")
            && sync_out.contains("1 cached (1 new)")
            && sync_out.contains("18.0 months")
    );

    let parsed = exec_res_json(
        &store,
        &p,
        &services,
        &["tome", "research", "runway", "VKTX", "--json"],
    )
    .await;
    assert_eq!(parsed["cik"], "0001607678");
    assert_eq!(parsed["summary"]["runway_months"], "18.0");
    assert_eq!(parsed["summary"]["dilution_1y_pct"], "10.00");
}

#[tokio::test]
async fn catalysts_and_trials_only_sync_cli_commands() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = seed_us_stock(&store, "VKTX", "Viking Therapeutics");
    store
        .upsert_transaction(
            &Transaction::new(
                portfolio.id(),
                vktx.id(),
                NaiveDate::from_ymd_opt(2026, 1, 10).unwrap(),
                TransactionType::buy(dec!(5), dec!(40)).unwrap(),
                None,
            )
            .unwrap(),
        )
        .unwrap();

    let now = Utc::now();
    let today = now.date_naive();
    for (title, ty, dt, impact) in [
        (
            "Phase 2 Oral Readout",
            CatalystType::Phase2Readout,
            today + Duration::days(30),
            CatalystImpact::Binary,
        ),
        (
            "Overdue FDA Briefing",
            CatalystType::AdCom,
            today - Duration::days(3),
            CatalystImpact::High,
        ),
        (
            "Phase 3 Initiation",
            CatalystType::Phase3Readout,
            today + Duration::days(180),
            CatalystImpact::High,
        ),
    ] {
        store
            .create_catalyst(&make_catalyst(vktx.id(), title, ty, dt, impact, now))
            .unwrap();
    }

    let pcd = NaiveDate::from_ymd_opt(2026, 6, 30);
    store
        .create_clinical_trial(&make_trial(
            vktx.id(),
            "NCT06068946",
            "VENTURE",
            "Phase 2",
            "RECRUITING",
            pcd,
            now,
        ))
        .unwrap();

    let mock = Arc::new(
        MockResearchProvider::new().with_trial(ClinicalTrialSearchHit {
            nct_id: "NCT06068946".into(),
            brief_title: "VENTURE".into(),
            sponsor: "Viking Therapeutics".into(),
            phase: "Phase 2".into(),
            overall_status: "COMPLETED".into(),
            conditions: vec!["Obesity".into()],
            interventions: vec!["VK2735".into()],
            enrollment: Some(176),
            primary_completion_date: pcd,
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: NaiveDate::from_ymd_opt(2026, 12, 31),
            protocol: None,
        }),
    );
    let services = mock_services(mock);
    let p = MockProvider::new();

    // 1. `tome catalysts --held --days 90` table + json
    let out = exec_res_ok(
        &store,
        &p,
        &services,
        &["tome", "catalysts", "--held", "--days", "90"],
    )
    .await;
    assert!(out.contains("VKTX") && out.contains("Phase 2 Oral Readout") && out.contains("HELD"));

    let parsed = exec_res_json(
        &store,
        &p,
        &services,
        &["tome", "catalysts", "--held", "--days", "90", "--json"],
    )
    .await;
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    assert_eq!(parsed[0]["ticker"], "VKTX");
    assert_eq!(parsed[0]["days_until"], 30);

    // 1b. Default `tome catalysts --json` shows overdue upcoming + next 90 days; `--all` includes far-out catalysts
    let default_parsed =
        exec_res_json(&store, &p, &services, &["tome", "catalysts", "--json"]).await;
    let default_titles: Vec<&str> = default_parsed
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["title"].as_str())
        .collect();
    assert_eq!(
        default_titles,
        vec!["Overdue FDA Briefing", "Phase 2 Oral Readout"]
    );

    let all_parsed = exec_res_json(
        &store,
        &p,
        &services,
        &["tome", "catalysts", "--all", "--json"],
    )
    .await;
    assert_eq!(all_parsed.as_array().unwrap().len(), 3);

    // 2. `tome research sync VKTX --trials-only --json` (works without SEC User-Agent!)
    let sync_json = exec_res_json(
        &store,
        &p,
        &services,
        &[
            "tome",
            "research",
            "sync",
            "VKTX",
            "--trials-only",
            "--json",
        ],
    )
    .await;
    assert_eq!(sync_json["trials_synced"], 1);
    assert_eq!(sync_json["trials_changed"], 1);
    assert_eq!(sync_json["trial_diffs"][0]["new_status"], "COMPLETED");

    // 3. Overflowing `--days` returns InvalidInput instead of panicking
    let err = exec_res_err(
        &store,
        &p,
        &services,
        &["tome", "catalysts", "--days", "999999999"],
    )
    .await;
    assert!(matches!(err, CliError::InvalidInput(_)));

    // 4. `--cik` conflicts with `--trials-only`
    assert!(
        Cli::try_parse_from([
            "tome",
            "research",
            "sync",
            "VKTX",
            "--trials-only",
            "--cik",
            "0001607678"
        ])
        .is_err()
    );

    // 5. Partial trial sync error does not discard successful trial updates
    store
        .create_clinical_trial(&make_trial(
            vktx.id(),
            "NCT99999999",
            "Missing Trial",
            "Phase 1",
            "RECRUITING",
            None,
            now,
        ))
        .unwrap();
    let partial_json = exec_res_json(
        &store,
        &p,
        &services,
        &[
            "tome",
            "research",
            "sync",
            "VKTX",
            "--trials-only",
            "--json",
        ],
    )
    .await;
    assert_eq!(partial_json["trials_synced"], 1);
    assert_eq!(partial_json["trial_errors"].as_array().unwrap().len(), 1);
}
