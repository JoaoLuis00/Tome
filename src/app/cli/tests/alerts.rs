use super::{Cli, CliError};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::market_data::MockProvider;
use chrono::Utc;
use clap::Parser;
use rust_decimal::dec;

#[tokio::test]
async fn cli_alerts_check_digest_and_research_export_work_offline() {
    use std::sync::Arc;

    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::alerts::PressRelease;
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision,
    };
    use crate::domain::transaction::{Transaction, TransactionType};
    use crate::ids::CatalystId;
    use crate::research_data::{MockResearchProvider, PressReleaseProvider};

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
    let buy = Transaction::new(
        portfolio.id(),
        vktx.id(),
        Utc::now().date_naive(),
        TransactionType::buy(dec!(50), dec!(40)).unwrap(),
        None,
    )
    .unwrap();
    store.upsert_transaction(&buy).unwrap();

    let now = Utc::now();
    let in_2d = now.date_naive() + chrono::Duration::days(2);
    store
        .create_catalyst(&Catalyst {
            id: CatalystId::new(),
            asset_id: vktx.id(),
            program_id: None,
            trial_id: None,
            title: "FDA Type C meeting".into(),
            catalyst_type: CatalystType::Other,
            date_precision: DatePrecision::Exact,
            target_date: in_2d,
            date_label: in_2d.to_string(),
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

    let pr = PressRelease {
        asset_id: vktx.id(),
        guid: "cli-pr-1".into(),
        source: "GlobeNewswire".into(),
        title: "Viking Reports Phase 2 Topline Results".into(),
        url: Some("https://example.com/cli-pr".into()),
        published_at: now - chrono::Duration::hours(1),
        is_material_pr: true,
        fetched_at: now,
    };
    let mock = Arc::new(MockResearchProvider::new().with_press_releases(vktx.id(), vec![pr]));
    let services = ResearchServices {
        press_releases: Arc::clone(&mock) as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };

    // 1. `tome research sync VKTX --prs-only`
    let sync_cli = Cli::try_parse_from(["tome", "research", "sync", "VKTX", "--prs-only"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(sync_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("Press Rels  : 1 fetched (1 new)"));

    // 2. `tome alerts check --json`
    let check_cli = Cli::try_parse_from(["tome", "alerts", "check", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(check_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let check_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert!(check_json["new_alerts"].as_u64().unwrap() >= 1);

    // 3. `tome alerts digest --days 7`
    let digest_cli = Cli::try_parse_from(["tome", "alerts", "digest", "--days", "7"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        digest_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let digest_md = String::from_utf8(buf).unwrap();
    assert!(digest_md.contains("Portfolio Holdings"));
    assert!(digest_md.contains("FDA Type C meeting"));

    // 4. `tome research export VKTX --md` and `--json`
    let exp_md_cli = Cli::try_parse_from(["tome", "research", "export", "VKTX", "--md"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        exp_md_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let md = String::from_utf8(buf).unwrap();
    assert!(md.contains("# VKTX — Viking Therapeutics"));
    assert!(md.contains("Viking Reports Phase 2 Topline Results"));

    let exp_json_cli =
        Cli::try_parse_from(["tome", "research", "export", "VKTX", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        exp_json_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let dossier_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(dossier_json["asset"]["ticker"], "VKTX");
    assert_eq!(dossier_json["press_releases"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn cli_pr6_regressions_validate_digest_days_pr_error_and_filings_baseline() {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;

    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::alerts::PressRelease;
    use crate::domain::research::{FilingCategory, SecFiling};
    use crate::domain::transaction::{Transaction, TransactionType};
    use crate::research_data::{
        FilingsProvider, FilingsSyncResult, MockResearchProvider, PressReleaseProvider,
        ResearchDataError, XbrlFinancialsProvider, XbrlFinancialsSnapshot,
    };

    struct FailingPrProvider;
    impl PressReleaseProvider for FailingPrProvider {
        fn provider_key(&self) -> &'static str {
            "failing_pr"
        }

        fn fetch_press_releases<'a>(
            &'a self,
            _asset: &'a Asset,
            _ir_rss_url: Option<&'a str>,
            _keywords: &'a [String],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<PressRelease>, ResearchDataError>> + Send + 'a>>
        {
            Box::pin(async {
                Err(ResearchDataError::FetchFailed {
                    provider: "rss".into(),
                    reason: "rss feed unreachable".into(),
                })
            })
        }
    }

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let buy = Transaction::new(
        portfolio.id(),
        vktx.id(),
        Utc::now().date_naive(),
        TransactionType::buy(dec!(20), dec!(40)).unwrap(),
        None,
    )
    .unwrap();
    store.upsert_transaction(&buy).unwrap();

    // 1. `tome alerts digest --days 0` and `--days 91` fail with InvalidInput
    for bad_days in ["0", "91"] {
        let cli = Cli::try_parse_from(["tome", "alerts", "digest", "--days", bad_days]).unwrap();
        let mut buf = Vec::new();
        let err = execute_with_research(
            cli,
            &store,
            &MockProvider::new(),
            &ResearchServices::default(),
            &mut buf,
        )
        .await
        .expect_err("out-of-range days must be rejected");
        assert!(matches!(err, CliError::InvalidInput(_)));
    }

    // 2. `tome research sync --prs-only --json` surfaces `pr_error` instead of hiding failures
    let now = Utc::now();
    let filing = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000099".into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: now.date_naive(),
        report_date: Some(now.date_naive()),
        primary_document: Some("vktx-8k.htm".into()),
        description: Some("Item 8.01".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000099/vktx-8k.htm"
            .into(),
        source: "sec_edgar".into(),
        items: vec!["8.01".into()],
    };
    let mock_research = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                vktx.id(),
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    filings: vec![filing],
                },
            )
            .with_xbrl(
                vktx.id(),
                XbrlFinancialsSnapshot {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    reporting_currency: "USD".into(),
                    period_end_date: Some(now.date_naive()),
                    cash_and_equivalents: Some(dec!(500_000_000)),
                    marketable_securities: None,
                    total_debt: None,
                    quarterly_operating_burn: Some(dec!(50_000_000)),
                    rd_expense_ttm: None,
                    shares_outstanding: Some(dec!(100_000_000)),
                    shares_1y_ago: None,
                    shares_3y_ago: None,
                },
            ),
    );
    let services = ResearchServices {
        filings: Arc::clone(&mock_research) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock_research) as Arc<dyn XbrlFinancialsProvider>,
        press_releases: Arc::new(FailingPrProvider) as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };

    // 2a. `--prs-only` surfaces PR provider failure as an error
    let pr_only_cli =
        Cli::try_parse_from(["tome", "research", "sync", "VKTX", "--prs-only"]).unwrap();
    let mut buf = Vec::new();
    let pr_err = execute_with_research(
        pr_only_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .expect_err("--prs-only must return an error when PR fetch fails");
    assert!(matches!(pr_err, CliError::Research(_)));

    // 2b. Full `tome research sync --json` surfaces `pr_error` AND records baseline_accessions
    let full_sync_cli =
        Cli::try_parse_from(["tome", "research", "sync", "VKTX", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        full_sync_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let sync_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert!(
        sync_json["pr_error"]
            .as_str()
            .is_some_and(|e| e.contains("rss feed unreachable")),
        "expected pr_error in JSON output, got: {sync_json}"
    );

    // 3. Subsequent `tome alerts check` does not re-emit baseline SEC filings from the first CLI sync
    let check_cli = Cli::try_parse_from(["tome", "alerts", "check", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(check_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let check_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(
        check_json["new_alerts"], 0,
        "CLI first filings sync baseline must not emit SEC alerts on subsequent alert check"
    );
}

#[tokio::test]
async fn cli_research_sync_and_funds_sync_emit_alerts_after_silent_baseline() {
    use std::sync::Arc;

    use chrono::NaiveDate;

    use super::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::app::storage::AlertFilter;
    use crate::domain::alerts::{AlertKind, PressRelease};
    use crate::domain::funds::PutCall;
    use crate::domain::research::{
        ClinicalTrial, ClinicalTrialSearchHit, DatePrecision, FilingCategory, SecFiling,
    };
    use crate::ids::ClinicalTrialId;
    use crate::research_data::{
        ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
        FilingsSyncResult, InstitutionalHoldingsProvider, MockResearchProvider,
        PressReleaseProvider, XbrlFinancialsProvider, XbrlFinancialsSnapshot,
    };

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "Tome/0.1 (dev@example.com)")
        .unwrap();

    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store.add_to_watchlist(vktx.id()).unwrap();

    let now = Utc::now();
    let trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: vktx.id(),
        program_id: None,
        nct_id: "NCT06068946".into(),
        brief_title: "VANQUISH-1".into(),
        phase: "PHASE2".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(200),
        primary_completion_date: NaiveDate::from_ymd_opt(2026, 9, 30),
        primary_completion_precision: Some(DatePrecision::Exact),
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        last_synced_at: Some(now),
        source: "clinicaltrials_gov".into(),
        external_id: Some("NCT06068946".into()),
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&trial).unwrap();

    // Sync 1: silent baseline for filings + PRs, healthy runway, unchanged trial.
    let mock1 = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                vktx.id(),
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    filings: vec![SecFiling {
                        asset_id: vktx.id(),
                        accession_number: "0001607678-26-000010".into(),
                        form_type: "8-K".into(),
                        category: FilingCategory::Material,
                        filing_date: now.date_naive(),
                        report_date: None,
                        primary_document: None,
                        description: Some("Baseline 8-K".into()),
                        sec_url: "https://www.sec.gov/base".into(),
                        source: "sec_edgar".into(),
                        items: Vec::new(),
                    }],
                },
            )
            .with_xbrl(
                vktx.id(),
                XbrlFinancialsSnapshot {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    reporting_currency: "USD".into(),
                    cash_and_equivalents: Some(dec!(800_000_000)),
                    marketable_securities: None,
                    total_debt: None,
                    quarterly_operating_burn: Some(dec!(40_000_000)), // 60m Healthy
                    rd_expense_ttm: None,
                    shares_outstanding: Some(dec!(100_000_000)),
                    shares_1y_ago: None,
                    shares_3y_ago: None,
                    period_end_date: Some(now.date_naive()),
                },
            )
            .with_trial(ClinicalTrialSearchHit {
                nct_id: "NCT06068946".into(),
                brief_title: "VANQUISH-1".into(),
                phase: "PHASE2".into(),
                overall_status: "RECRUITING".into(),
                sponsor: "Viking".into(),
                conditions: vec!["Obesity".into()],
                interventions: vec!["VK2735".into()],
                enrollment: Some(200),
                primary_completion_date: NaiveDate::from_ymd_opt(2026, 9, 30),
                primary_completion_precision: Some(DatePrecision::Exact),
                completion_date: None,
                protocol: None,
            })
            .with_press_releases(
                vktx.id(),
                vec![PressRelease {
                    asset_id: vktx.id(),
                    guid: "pr-base".into(),
                    source: "GlobeNewswire".into(),
                    title: "Viking Announces Baseline Phase 2 Data".into(),
                    url: Some("https://example.com/base".into()),
                    published_at: now,
                    is_material_pr: true,
                    fetched_at: now,
                }],
            ),
    );
    let services1 = ResearchServices {
        filings: Arc::clone(&mock1) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock1) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock1) as Arc<dyn ClinicalTrialsProvider>,
        press_releases: Arc::clone(&mock1) as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };

    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "sync", "VKTX", "--json"]).unwrap(),
        &store,
        &MockProvider::new(),
        &services1,
        &mut buf,
    )
    .await
    .unwrap();
    let s1: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(s1["alerts_created"], 0);

    // Sync 2: new dilution S-3, low runway (<12m), trial status shift, and new material PR.
    let mock2 = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                vktx.id(),
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    filings: vec![
                        SecFiling {
                            asset_id: vktx.id(),
                            accession_number: "0001607678-26-000010".into(),
                            form_type: "8-K".into(),
                            category: FilingCategory::Material,
                            filing_date: now.date_naive(),
                            report_date: None,
                            primary_document: None,
                            description: Some("Baseline 8-K".into()),
                            sec_url: "https://www.sec.gov/base".into(),
                            source: "sec_edgar".into(),
                            items: Vec::new(),
                        },
                        SecFiling {
                            asset_id: vktx.id(),
                            accession_number: "0001607678-26-000099".into(),
                            form_type: "S-3ASR".into(),
                            category: FilingCategory::Dilution,
                            filing_date: now.date_naive(),
                            report_date: None,
                            primary_document: None,
                            description: Some("Shelf registration".into()),
                            sec_url: "https://www.sec.gov/s3".into(),
                            source: "sec_edgar".into(),
                            items: Vec::new(),
                        },
                    ],
                },
            )
            .with_xbrl(
                vktx.id(),
                XbrlFinancialsSnapshot {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    reporting_currency: "USD".into(),
                    cash_and_equivalents: Some(dec!(80_000_000)),
                    marketable_securities: None,
                    total_debt: None,
                    quarterly_operating_burn: Some(dec!(40_000_000)), // 6.0m Critical
                    rd_expense_ttm: None,
                    shares_outstanding: Some(dec!(100_000_000)),
                    shares_1y_ago: None,
                    shares_3y_ago: None,
                    period_end_date: Some(now.date_naive()),
                },
            )
            .with_trial(ClinicalTrialSearchHit {
                nct_id: "NCT06068946".into(),
                brief_title: "VANQUISH-1".into(),
                phase: "PHASE2".into(),
                overall_status: "COMPLETED".into(),
                sponsor: "Viking".into(),
                conditions: vec!["Obesity".into()],
                interventions: vec!["VK2735".into()],
                enrollment: Some(200),
                primary_completion_date: NaiveDate::from_ymd_opt(2026, 9, 30),
                primary_completion_precision: Some(DatePrecision::Exact),
                completion_date: None,
                protocol: None,
            })
            .with_press_releases(
                vktx.id(),
                vec![PressRelease {
                    asset_id: vktx.id(),
                    guid: "pr-new-topline".into(),
                    source: "GlobeNewswire".into(),
                    title: "Viking Reports Positive Phase 2 Topline Results".into(),
                    url: Some("https://example.com/new".into()),
                    published_at: now,
                    is_material_pr: true,
                    fetched_at: now,
                }],
            ),
    );
    let services2 = ResearchServices {
        filings: Arc::clone(&mock2) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock2) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock2) as Arc<dyn ClinicalTrialsProvider>,
        press_releases: Arc::clone(&mock2) as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };

    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "sync", "VKTX", "--json"]).unwrap(),
        &store,
        &MockProvider::new(),
        &services2,
        &mut buf,
    )
    .await
    .unwrap();
    let s2: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(s2["alerts_created"], 4);

    let alerts = store
        .list_research_alerts(&AlertFilter {
            asset_id: Some(vktx.id()),
            limit: Some(20),
            ..AlertFilter::default()
        })
        .unwrap();
    let kinds: std::collections::HashSet<AlertKind> = alerts.iter().map(|a| a.kind).collect();
    assert!(kinds.contains(&AlertKind::SecDilution));
    assert!(kinds.contains(&AlertKind::LowRunway));
    assert!(kinds.contains(&AlertKind::TrialShift));
    assert!(kinds.contains(&AlertKind::PressRelease));

    // Funds sync: baseline Q1 is silent, subsequent Q2 emits Fund13fUpdate alert.
    let baker = store.find_tracked_fund("Baker Bros").unwrap().unwrap();
    let q1_mock = Arc::new(MockResearchProvider::new().with_13f_filings(
        &baker.cik,
        vec![Fetched13fFiling {
            accession_number: "0001263508-26-000101".into(),
            period_of_report: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
            filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
            is_amendment: false,
            amendment_type: None,
            holdings: vec![Fetched13fHolding {
                cusip: "92686J106".into(),
                put_call: PutCall::Equity,
                issuer_name: "VIKING THERAPEUTICS".into(),
                title_of_class: "COM".into(),
                shares: dec!(1_000_000),
                value_usd: dec!(50_000_000),
            }],
        }],
    ));
    let fund_svc1 = ResearchServices {
        institutional_holdings: Arc::clone(&q1_mock) as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };
    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "funds", "sync", "--fund", "Baker", "--json"]).unwrap(),
        &store,
        &MockProvider::new(),
        &fund_svc1,
        &mut buf,
    )
    .await
    .unwrap();
    let f1: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(f1[0]["alerts_created"], 0);

    let q2_mock = Arc::new(MockResearchProvider::new().with_13f_filings(
        &baker.cik,
        vec![Fetched13fFiling {
            accession_number: "0001263508-26-000202".into(),
            period_of_report: NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(),
            filing_date: NaiveDate::from_ymd_opt(2026, 5, 15).unwrap(),
            is_amendment: false,
            amendment_type: None,
            holdings: vec![Fetched13fHolding {
                cusip: "92686J106".into(),
                put_call: PutCall::Equity,
                issuer_name: "VIKING THERAPEUTICS".into(),
                title_of_class: "COM".into(),
                shares: dec!(1_500_000),
                value_usd: dec!(75_000_000),
            }],
        }],
    ));
    let fund_svc2 = ResearchServices {
        institutional_holdings: Arc::clone(&q2_mock) as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };
    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "funds", "sync", "--fund", "Baker", "--json"]).unwrap(),
        &store,
        &MockProvider::new(),
        &fund_svc2,
        &mut buf,
    )
    .await
    .unwrap();
    let f2: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(f2[0]["alerts_created"], 1);
    let fund_alerts = store
        .list_research_alerts(&AlertFilter {
            kind: Some(AlertKind::Fund13fUpdate),
            limit: Some(10),
            ..AlertFilter::default()
        })
        .unwrap();
    assert_eq!(fund_alerts.len(), 1);
}
