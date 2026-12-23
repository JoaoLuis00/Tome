use super::{Cli, CliError};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::market_data::MockProvider;
use chrono::Utc;
use clap::Parser;
use rust_decimal::dec;

#[tokio::test]
async fn research_sync_and_runway_cli_commands_work_offline() {
    use std::sync::Arc;

    use chrono::NaiveDate;

    use super::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::research::{FilingCategory, SecFiling};
    use crate::research_data::{
        FilingsSyncResult, MockResearchProvider, NoopAnalystRatingsProvider, XbrlFinancialsSnapshot,
    };

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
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

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock_sec) as Arc<dyn crate::research_data::FilingsProvider>,
        xbrl: Arc::clone(&mock_sec) as Arc<dyn crate::research_data::XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock_sec)
            as Arc<dyn crate::research_data::ClinicalTrialsProvider>,
        institutional_holdings: mock_sec
            as Arc<dyn crate::research_data::InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    let cli = Cli::try_parse_from(["tome", "research", "sync", "VKTX"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let sync_out = String::from_utf8(buf).unwrap();
    assert!(sync_out.contains("0001607678"));
    assert!(sync_out.contains("1 cached (1 new)"));
    assert!(sync_out.contains("18.0 months"));

    let runway_cli = Cli::try_parse_from(["tome", "research", "runway", "VKTX", "--json"]).unwrap();
    let mut buf2 = Vec::new();
    execute_with_research(
        runway_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf2,
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&buf2).unwrap();
    assert_eq!(parsed["cik"], "0001607678");
    assert_eq!(parsed["summary"]["runway_months"], "18.0");
    assert_eq!(parsed["summary"]["dilution_1y_pct"], "10.00");
}

#[tokio::test]
async fn catalysts_and_trials_only_sync_cli_commands() {
    use std::sync::Arc;

    use chrono::{Duration, NaiveDate, Utc};

    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial,
        ClinicalTrialSearchHit, DatePrecision,
    };
    use crate::ids::{CatalystId, ClinicalTrialId};
    use crate::research_data::{
        ClinicalTrialsProvider, FilingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
    };

    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store
        .upsert_transaction(
            &crate::domain::transaction::Transaction::new(
                portfolio.id(),
                vktx.id(),
                NaiveDate::from_ymd_opt(2026, 1, 10).unwrap(),
                crate::domain::transaction::TransactionType::Buy {
                    quantity: dec!(5),
                    price: dec!(40),
                    fee: dec!(0),
                },
                None,
            )
            .unwrap(),
        )
        .unwrap();

    let now = Utc::now();
    let target = now.date_naive() + Duration::days(30);
    store
        .create_catalyst(&Catalyst {
            id: CatalystId::new(),
            asset_id: vktx.id(),
            program_id: None,
            trial_id: None,
            title: "Phase 2 Oral Readout".into(),
            catalyst_type: CatalystType::Phase2Readout,
            date_precision: DatePrecision::Exact,
            target_date: target,
            date_label: target.format("%Y-%m-%d").to_string(),
            impact: CatalystImpact::Binary,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    let overdue_target = now.date_naive() - Duration::days(3);
    store
        .create_catalyst(&Catalyst {
            id: CatalystId::new(),
            asset_id: vktx.id(),
            program_id: None,
            trial_id: None,
            title: "Overdue FDA Briefing".into(),
            catalyst_type: CatalystType::AdCom,
            date_precision: DatePrecision::Exact,
            target_date: overdue_target,
            date_label: overdue_target.format("%Y-%m-%d").to_string(),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    let far_target = now.date_naive() + Duration::days(180);
    store
        .create_catalyst(&Catalyst {
            id: CatalystId::new(),
            asset_id: vktx.id(),
            program_id: None,
            trial_id: None,
            title: "Phase 3 Initiation".into(),
            catalyst_type: CatalystType::Phase3Readout,
            date_precision: DatePrecision::Exact,
            target_date: far_target,
            date_label: far_target.format("%Y-%m-%d").to_string(),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    store
        .create_clinical_trial(&ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: vktx.id(),
            program_id: None,
            nct_id: "NCT06068946".into(),
            brief_title: "VENTURE".into(),
            phase: "Phase 2".into(),
            overall_status: "RECRUITING".into(),
            conditions: vec!["Obesity".into()],
            interventions: vec!["VK2735".into()],
            enrollment: Some(176),
            primary_completion_date: NaiveDate::from_ymd_opt(2026, 6, 30),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: None,
            endpoint_hardness_override: None,
            source: "clinicaltrials_gov".into(),
            external_id: Some("NCT06068946".into()),
            last_synced_at: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        })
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
            primary_completion_date: NaiveDate::from_ymd_opt(2026, 6, 30),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: NaiveDate::from_ymd_opt(2026, 12, 31),
            protocol: None,
        }),
    );
    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<
            dyn crate::research_data::InstitutionalHoldingsProvider,
        >,
        ..ResearchServices::default()
    };

    // 1. `tome catalysts --held --days 90` table + json
    let cat_cli = Cli::try_parse_from(["tome", "catalysts", "--held", "--days", "90"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(cat_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("VKTX"));
    assert!(out.contains("Phase 2 Oral Readout"));
    assert!(out.contains("HELD"));

    let cat_json_cli =
        Cli::try_parse_from(["tome", "catalysts", "--held", "--days", "90", "--json"]).unwrap();
    let mut buf_json = Vec::new();
    execute_with_research(
        cat_json_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf_json,
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&buf_json).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    assert_eq!(parsed[0]["ticker"], "VKTX");
    assert_eq!(parsed[0]["days_until"], 30);

    // 1b. Default `tome catalysts --json` shows overdue upcoming + next 90 days; `--all` includes far-out catalysts
    let default_cat_cli = Cli::try_parse_from(["tome", "catalysts", "--json"]).unwrap();
    let mut buf_default = Vec::new();
    execute_with_research(
        default_cat_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf_default,
    )
    .await
    .unwrap();
    let default_parsed: serde_json::Value = serde_json::from_slice(&buf_default).unwrap();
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

    let all_cat_cli = Cli::try_parse_from(["tome", "catalysts", "--all", "--json"]).unwrap();
    let mut buf_all = Vec::new();
    execute_with_research(
        all_cat_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf_all,
    )
    .await
    .unwrap();
    let all_parsed: serde_json::Value = serde_json::from_slice(&buf_all).unwrap();
    assert_eq!(all_parsed.as_array().unwrap().len(), 3);

    // 2. `tome research sync VKTX --trials-only --json` (works without SEC User-Agent!)
    let sync_cli = Cli::try_parse_from([
        "tome",
        "research",
        "sync",
        "VKTX",
        "--trials-only",
        "--json",
    ])
    .unwrap();
    let mut buf_sync = Vec::new();
    execute_with_research(
        sync_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf_sync,
    )
    .await
    .unwrap();
    let sync_json: serde_json::Value = serde_json::from_slice(&buf_sync).unwrap();
    assert_eq!(sync_json["trials_synced"], 1);
    assert_eq!(sync_json["trials_changed"], 1);
    assert_eq!(sync_json["trial_diffs"][0]["new_status"], "COMPLETED");

    // 3. Overflowing `--days` returns InvalidInput instead of panicking
    let bad_days_cli = Cli::try_parse_from(["tome", "catalysts", "--days", "999999999"]).unwrap();
    let mut err_buf = Vec::new();
    let err = execute_with_research(
        bad_days_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut err_buf,
    )
    .await
    .unwrap_err();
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
            "0001607678",
        ])
        .is_err()
    );

    // 5. Partial trial sync error does not discard successful trial updates
    store
        .create_clinical_trial(&ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: vktx.id(),
            program_id: None,
            nct_id: "NCT99999999".into(),
            brief_title: "Missing Trial".into(),
            phase: "Phase 1".into(),
            overall_status: "RECRUITING".into(),
            conditions: vec![],
            interventions: vec![],
            enrollment: None,
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: None,
            endpoint_hardness_override: None,
            source: "clinicaltrials_gov".into(),
            external_id: None,
            last_synced_at: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    let partial_cli = Cli::try_parse_from([
        "tome",
        "research",
        "sync",
        "VKTX",
        "--trials-only",
        "--json",
    ])
    .unwrap();
    let mut partial_buf = Vec::new();
    execute_with_research(
        partial_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut partial_buf,
    )
    .await
    .unwrap();
    let partial_json: serde_json::Value = serde_json::from_slice(&partial_buf).unwrap();
    assert_eq!(partial_json["trials_synced"], 1);
    assert_eq!(partial_json["trial_errors"].as_array().unwrap().len(), 1);
}
