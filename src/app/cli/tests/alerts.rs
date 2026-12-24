use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::dec;

use super::{
    CliError, eq_holding, exec_res_err, exec_res_json, exec_res_ok, filing_13f, make_catalyst,
    make_sec_filing, make_trial, mock_services, seed_us_stock,
};
use crate::app::server::ResearchServices;
use crate::app::storage::{AlertFilter, Store};
use crate::domain::alerts::{AlertKind, PressRelease};
use crate::domain::asset::Asset;
use crate::domain::research::{
    CatalystImpact, CatalystType, ClinicalTrialSearchHit, DatePrecision, FilingCategory,
};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::MockProvider;
use crate::research_data::{
    FilingsSyncResult, MockResearchProvider, PressReleaseProvider, ResearchDataError,
    XbrlFinancialsSnapshot,
};

#[tokio::test]
async fn cli_alerts_check_digest_and_research_export_work_offline() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = seed_us_stock(&store, "VKTX", "Viking Therapeutics");
    store
        .upsert_transaction(
            &Transaction::new(
                portfolio.id(),
                vktx.id(),
                Utc::now().date_naive(),
                TransactionType::buy(dec!(50), dec!(40)).unwrap(),
                None,
            )
            .unwrap(),
        )
        .unwrap();

    let now = Utc::now();
    let in_2d = now.date_naive() + Duration::days(2);
    store
        .create_catalyst(&make_catalyst(
            vktx.id(),
            "FDA Type C meeting",
            CatalystType::Other,
            in_2d,
            CatalystImpact::High,
            now,
        ))
        .unwrap();

    let pr = PressRelease {
        asset_id: vktx.id(),
        guid: "cli-pr-1".into(),
        source: "GlobeNewswire".into(),
        title: "Viking Reports Phase 2 Topline Results".into(),
        url: Some("https://example.com/cli-pr".into()),
        published_at: now - Duration::hours(1),
        is_material_pr: true,
        fetched_at: now,
    };
    let services = ResearchServices {
        press_releases: Arc::new(
            MockResearchProvider::new().with_press_releases(vktx.id(), vec![pr]),
        ) as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };
    let p = MockProvider::new();

    let out = exec_res_ok(
        &store,
        &p,
        &services,
        &["tome", "research", "sync", "VKTX", "--prs-only"],
    )
    .await;
    assert!(out.contains("Press Rels  : 1 fetched (1 new)"));

    let check_json = exec_res_json(
        &store,
        &p,
        &services,
        &["tome", "alerts", "check", "--json"],
    )
    .await;
    assert!(check_json["new_alerts"].as_u64().unwrap() >= 1);

    let digest_md = exec_res_ok(
        &store,
        &p,
        &services,
        &["tome", "alerts", "digest", "--days", "7"],
    )
    .await;
    assert!(digest_md.contains("Portfolio Holdings") && digest_md.contains("FDA Type C meeting"));

    let md = exec_res_ok(
        &store,
        &p,
        &services,
        &["tome", "research", "export", "VKTX", "--md"],
    )
    .await;
    assert!(
        md.contains("# VKTX — Viking Therapeutics")
            && md.contains("Viking Reports Phase 2 Topline Results")
    );

    let dossier_json = exec_res_json(
        &store,
        &p,
        &services,
        &["tome", "research", "export", "VKTX", "--json"],
    )
    .await;
    assert_eq!(dossier_json["asset"]["ticker"], "VKTX");
    assert_eq!(dossier_json["press_releases"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn cli_pr6_regressions_validate_digest_days_pr_error_and_filings_baseline() {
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
    let vktx = seed_us_stock(&store, "VKTX", "Viking Therapeutics");
    store
        .upsert_transaction(
            &Transaction::new(
                portfolio.id(),
                vktx.id(),
                Utc::now().date_naive(),
                TransactionType::buy(dec!(20), dec!(40)).unwrap(),
                None,
            )
            .unwrap(),
        )
        .unwrap();

    let p = MockProvider::new();
    for bad_days in ["0", "91"] {
        let err = exec_res_err(
            &store,
            &p,
            &ResearchServices::default(),
            &["tome", "alerts", "digest", "--days", bad_days],
        )
        .await;
        assert!(matches!(err, CliError::InvalidInput(_)));
    }

    let now = Utc::now();
    let mock_research = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                vktx.id(),
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    filings: vec![make_sec_filing(
                        vktx.id(),
                        "0001607678-26-000099",
                        "8-K",
                        FilingCategory::Material,
                        now.date_naive(),
                        vec!["8.01"],
                    )],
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
    let mut services = mock_services(mock_research);
    services.press_releases = Arc::new(FailingPrProvider);

    let pr_err = exec_res_err(
        &store,
        &p,
        &services,
        &["tome", "research", "sync", "VKTX", "--prs-only"],
    )
    .await;
    assert!(matches!(pr_err, CliError::Research(_)));

    let sync_json = exec_res_json(
        &store,
        &p,
        &services,
        &["tome", "research", "sync", "VKTX", "--json"],
    )
    .await;
    assert!(
        sync_json["pr_error"]
            .as_str()
            .is_some_and(|e| e.contains("rss feed unreachable")),
        "expected pr_error in JSON output, got: {sync_json}"
    );

    let check_json = exec_res_json(
        &store,
        &p,
        &services,
        &["tome", "alerts", "check", "--json"],
    )
    .await;
    assert_eq!(
        check_json["new_alerts"], 0,
        "CLI first filings sync baseline must not emit SEC alerts on subsequent alert check"
    );
}

#[tokio::test]
async fn cli_research_sync_and_funds_sync_emit_alerts_after_silent_baseline() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "Tome/0.1 (dev@example.com)")
        .unwrap();
    let vktx = seed_us_stock(&store, "VKTX", "Viking Therapeutics");
    store.add_to_watchlist(vktx.id()).unwrap();

    let now = Utc::now();
    let pcd = NaiveDate::from_ymd_opt(2026, 9, 30);
    let mut trial = make_trial(
        vktx.id(),
        "NCT06068946",
        "VANQUISH-1",
        "PHASE2",
        "RECRUITING",
        pcd,
        now,
    );
    trial.last_synced_at = Some(now);
    store.create_clinical_trial(&trial).unwrap();

    let baseline_filing = make_sec_filing(
        vktx.id(),
        "0001607678-26-000010",
        "8-K",
        FilingCategory::Material,
        now.date_naive(),
        vec![],
    );
    let make_xbrl = |cash: i64| XbrlFinancialsSnapshot {
        cik: "0001607678".into(),
        entity_name: Some("Viking Therapeutics".into()),
        reporting_currency: "USD".into(),
        cash_and_equivalents: Some(dec!(1) * rust_decimal::Decimal::from(cash)),
        marketable_securities: None,
        total_debt: None,
        quarterly_operating_burn: Some(dec!(40_000_000)),
        rd_expense_ttm: None,
        shares_outstanding: Some(dec!(100_000_000)),
        shares_1y_ago: None,
        shares_3y_ago: None,
        period_end_date: Some(now.date_naive()),
    };

    let mock1 = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                vktx.id(),
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    filings: vec![baseline_filing.clone()],
                },
            )
            .with_xbrl(vktx.id(), make_xbrl(800_000_000))
            .with_trial(ClinicalTrialSearchHit {
                nct_id: "NCT06068946".into(),
                brief_title: "VANQUISH-1".into(),
                phase: "PHASE2".into(),
                overall_status: "RECRUITING".into(),
                sponsor: "Viking".into(),
                conditions: vec!["Obesity".into()],
                interventions: vec!["VK2735".into()],
                enrollment: Some(200),
                primary_completion_date: pcd,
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
    let p = MockProvider::new();
    let s1 = exec_res_json(
        &store,
        &p,
        &mock_services(mock1),
        &["tome", "research", "sync", "VKTX", "--json"],
    )
    .await;
    assert_eq!(s1["alerts_created"], 0);

    let mock2 = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                vktx.id(),
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    filings: vec![
                        baseline_filing,
                        make_sec_filing(
                            vktx.id(),
                            "0001607678-26-000099",
                            "S-3ASR",
                            FilingCategory::Dilution,
                            now.date_naive(),
                            vec![],
                        ),
                    ],
                },
            )
            .with_xbrl(vktx.id(), make_xbrl(80_000_000))
            .with_trial(ClinicalTrialSearchHit {
                nct_id: "NCT06068946".into(),
                brief_title: "VANQUISH-1".into(),
                phase: "PHASE2".into(),
                overall_status: "COMPLETED".into(),
                sponsor: "Viking".into(),
                conditions: vec!["Obesity".into()],
                interventions: vec!["VK2735".into()],
                enrollment: Some(200),
                primary_completion_date: pcd,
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
    let s2 = exec_res_json(
        &store,
        &p,
        &mock_services(mock2),
        &["tome", "research", "sync", "VKTX", "--json"],
    )
    .await;
    assert_eq!(s2["alerts_created"], 4);

    let alerts = store
        .list_research_alerts(&AlertFilter {
            asset_id: Some(vktx.id()),
            limit: Some(20),
            ..AlertFilter::default()
        })
        .unwrap();
    let kinds: HashSet<AlertKind> = alerts.into_iter().map(|a| a.kind).collect();
    for k in [
        AlertKind::SecDilution,
        AlertKind::LowRunway,
        AlertKind::TrialShift,
        AlertKind::PressRelease,
    ] {
        assert!(kinds.contains(&k));
    }

    let baker = store.find_tracked_fund("Baker Bros").unwrap().unwrap();
    for (acc, period, fdate, val, expected_alerts) in [
        (
            "0001263508-26-000101",
            (2025, 12, 31),
            (2026, 2, 14),
            50_000_000,
            0,
        ),
        (
            "0001263508-26-000202",
            (2026, 3, 31),
            (2026, 5, 15),
            75_000_000,
            1,
        ),
    ] {
        let fmock = Arc::new(MockResearchProvider::new().with_13f_filings(
            &baker.cik,
            vec![filing_13f(
                acc,
                NaiveDate::from_ymd_opt(period.0, period.1, period.2).unwrap(),
                NaiveDate::from_ymd_opt(fdate.0, fdate.1, fdate.2).unwrap(),
                vec![eq_holding(
                    "92686J106",
                    "VIKING THERAPEUTICS",
                    dec!(1_000_000),
                    rust_decimal::Decimal::from(val),
                )],
            )],
        ));
        let fj = exec_res_json(
            &store,
            &p,
            &mock_services(fmock),
            &["tome", "funds", "sync", "--fund", "Baker", "--json"],
        )
        .await;
        assert_eq!(fj[0]["alerts_created"], expected_alerts);
    }
    assert_eq!(
        store
            .list_research_alerts(&AlertFilter {
                kind: Some(AlertKind::Fund13fUpdate),
                limit: Some(10),
                ..AlertFilter::default()
            })
            .unwrap()
            .len(),
        1
    );
}
