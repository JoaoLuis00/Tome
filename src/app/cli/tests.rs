use std::collections::BTreeMap;

use chrono::{Duration, Utc};
use clap::Parser;
use rust_decimal::dec;

use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::snapshot::PortfolioSnapshot;
use crate::errors::{EngineError, Error};
use crate::market_data::{AssetMetadata, MockProvider, SearchResult};

use super::format::short_id;
use super::{Cli, CliError, execute_with};

async fn run_cmd(
    store: &Store,
    provider: &MockProvider,
    args: &[&str],
) -> Result<String, CliError> {
    let cli = Cli::try_parse_from(args).expect("CLI args should parse");
    let mut buf = Vec::new();
    execute_with(cli, store, provider, &mut buf).await?;
    Ok(String::from_utf8(buf).unwrap())
}

fn sample_provider() -> MockProvider {
    MockProvider::new()
        .with_search_results(vec![
            SearchResult {
                symbol: "AAPL".into(),
                name: "Apple Inc.".into(),
                exchange: "NMS".into(),
                quote_type: "EQUITY".into(),
            },
            SearchResult {
                symbol: "VWCE.DE".into(),
                name: "Vanguard FTSE All-World UCITS ETF".into(),
                exchange: "GER".into(),
                quote_type: "ETF".into(),
            },
        ])
        .with_metadata(AssetMetadata {
            symbol: "AAPL".into(),
            name: "Apple Inc.".into(),
            exchange: "NASDAQ".into(),
            currency: Currency::Usd,
            asset_type: AssetType::Stock,
        })
        .with_metadata(AssetMetadata {
            symbol: "VWCE.DE".into(),
            name: "Vanguard FTSE All-World UCITS ETF".into(),
            exchange: "XETRA".into(),
            currency: Currency::Eur,
            asset_type: AssetType::Etf,
        })
}

#[tokio::test]
async fn end_to_end_cli_workflow_with_auto_registration_multi_currency_and_snapshot() {
    let store = Store::open_in_memory().unwrap();
    let base_provider = sample_provider();

    // 1. Search tickers
    let search_out = run_cmd(
        &store,
        &base_provider,
        &["tome", "asset", "search", "vanguard"],
    )
    .await
    .unwrap();
    assert!(search_out.contains("VWCE.DE"));
    assert!(search_out.contains("Vanguard FTSE All-World"));

    // 2. Buy AAPL and VWCE.DE — auto-registers both assets on first buy
    let buy_aapl = run_cmd(
        &store,
        &base_provider,
        &[
            "tome",
            "buy",
            "AAPL",
            "10",
            "150",
            "--fee",
            "1",
            "--date",
            "2024-01-10",
        ],
    )
    .await
    .unwrap();
    assert!(buy_aapl.contains("Registered asset: AAPL"));
    assert!(buy_aapl.contains("Recorded BUY 10 AAPL @ 150.00 USD"));

    let buy_vwce = run_cmd(
        &store,
        &base_provider,
        &[
            "tome",
            "buy",
            "VWCE.DE",
            "10",
            "100",
            "--fx-rate",
            "1.10",
            "--date",
            "2024-01-15",
        ],
    )
    .await
    .unwrap();
    assert!(buy_vwce.contains("Registered asset: VWCE"));

    // 3. Subsequent trade can reference VWCE by bare ticker without re-registering
    let div_out = run_cmd(
        &store,
        &base_provider,
        &[
            "tome",
            "dividend",
            "AAPL",
            "20",
            "--tax",
            "3",
            "--date",
            "2024-03-01",
        ],
    )
    .await
    .unwrap();
    assert!(div_out.contains("Recorded DIVIDEND 20.00 USD (tax 3.00 USD)"));

    // 4. Split + partial sell
    run_cmd(
        &store,
        &base_provider,
        &["tome", "split", "AAPL", "2", "--date", "2024-04-01"],
    )
    .await
    .unwrap();
    run_cmd(
        &store,
        &base_provider,
        &["tome", "sell", "AAPL", "5", "100", "--date", "2024-05-01"],
    )
    .await
    .unwrap();

    // 5. Holdings (offline, no prices needed)
    let holdings_out = run_cmd(&store, &base_provider, &["tome", "holdings"])
        .await
        .unwrap();
    assert!(holdings_out.contains("AAPL"));
    assert!(holdings_out.contains("VWCE"));

    // 6. Snapshot with live quotes + FX conversion
    let aapl = store.find_assets_by_ticker("AAPL").unwrap().pop().unwrap();
    let vwce = store.find_assets_by_ticker("VWCE").unwrap().pop().unwrap();
    let priced_provider = sample_provider()
        .with_price(aapl.id(), dec!(110))
        .with_price(vwce.id(), dec!(120))
        .with_fx_rate(Currency::Eur, Currency::Usd, dec!(1.20));

    let snap_json = run_cmd(&store, &priced_provider, &["tome", "snapshot", "--json"])
        .await
        .unwrap();
    let snapshot: PortfolioSnapshot = serde_json::from_str(&snap_json).unwrap();
    assert_eq!(snapshot.base_currency(), Currency::Usd);
    assert_eq!(snapshot.positions().len(), 2);
    // AAPL: 15 shares @ $110 = $1650; VWCE: 10 shares @ €120 * 1.20 = $1440 => $3090 total
    assert_eq!(snapshot.total_market_value(), dec!(3090));
    assert_eq!(snapshot.total_net_dividends(), dec!(17));

    // 7. Offline snapshot serves from SQLite price_cache using an empty provider
    let empty = MockProvider::new();
    let offline_table = run_cmd(&store, &empty, &["tome", "snapshot", "--offline"])
        .await
        .unwrap();
    assert!(offline_table.contains("offline cache"));
    assert!(offline_table.contains("3090.00 USD"));
}

#[tokio::test]
async fn oversell_is_rejected_before_persisting() {
    let store = Store::open_in_memory().unwrap();
    let provider = sample_provider();

    run_cmd(&store, &provider, &["tome", "buy", "AAPL", "5", "100"])
        .await
        .unwrap();

    let err = run_cmd(&store, &provider, &["tome", "sell", "AAPL", "6", "120"])
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        CliError::Core(Error::Engine(EngineError::OversoldAsset { .. }))
    ));

    let portfolio = store.get_or_create_default_portfolio().unwrap();
    assert_eq!(
        store
            .list_transactions(Some(portfolio.id()), None)
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn tx_delete_accepts_unique_prefix_and_removes_transaction() {
    let store = Store::open_in_memory().unwrap();
    let provider = sample_provider();

    run_cmd(&store, &provider, &["tome", "buy", "AAPL", "5", "100"])
        .await
        .unwrap();

    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let txs = store.list_transactions(Some(portfolio.id()), None).unwrap();
    assert_eq!(txs.len(), 1);
    let prefix = short_id(txs[0].id());

    let del_out = run_cmd(&store, &provider, &["tome", "tx", "delete", &prefix])
        .await
        .unwrap();
    assert!(del_out.contains("Deleted transaction"));
    assert!(
        store
            .list_transactions(Some(portfolio.id()), None)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn manual_asset_add_offline_and_custom_portfolio_work() {
    let store = Store::open_in_memory().unwrap();
    let empty = MockProvider::new();

    run_cmd(
        &store,
        &empty,
        &["tome", "portfolio", "create", "Euro", "--currency", "EUR"],
    )
    .await
    .unwrap();

    run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "asset",
            "add",
            "IWDA",
            "--no-lookup",
            "--name",
            "iShares Core MSCI World",
            "--exchange",
            "AMS",
            "--currency",
            "EUR",
            "--type",
            "etf",
            "--yahoo-symbol",
            "IWDA.AS",
            "--isin",
            "IE00B4L5Y983",
        ],
    )
    .await
    .unwrap();

    let out = run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "--portfolio",
            "Euro",
            "buy",
            "IWDA",
            "20",
            "95",
            "--no-lookup",
        ],
    )
    .await
    .unwrap();
    assert!(out.contains("Recorded BUY 20 IWDA @ 95.00 EUR"));

    let missing = run_cmd(&store, &empty, &["tome", "-p", "Nope", "holdings"])
        .await
        .unwrap_err();
    assert!(matches!(missing, CliError::PortfolioNotFound(_)));
}

#[tokio::test]
async fn ambiguous_ticker_requires_exchange_and_closed_positions_show_with_all() {
    let store = Store::open_in_memory().unwrap();
    let empty = MockProvider::new();

    let xetra = Asset::new(
        Ticker::new("VWCE"),
        "Vanguard FTSE All-World",
        "XETRA",
        Currency::Eur,
        AssetType::Etf,
    )
    .with_yahoo_symbol("VWCE.DE");
    let milan = Asset::new(
        Ticker::new("VWCE"),
        "Vanguard FTSE All-World",
        "MIB",
        Currency::Eur,
        AssetType::Etf,
    )
    .with_yahoo_symbol("VWCE.MI");
    store.upsert_asset(&xetra).unwrap();
    store.upsert_asset(&milan).unwrap();

    // Bare ticker is ambiguous across exchanges
    let err = run_cmd(
        &store,
        &empty,
        &["tome", "buy", "VWCE", "5", "100", "--no-lookup"],
    )
    .await
    .unwrap_err();
    assert!(matches!(err, CliError::AmbiguousAsset { .. }));

    // Yahoo symbol or `--exchange` resolves unambiguously
    run_cmd(
        &store,
        &empty,
        &["tome", "buy", "VWCE.DE", "5", "100", "--date", "2024-01-01"],
    )
    .await
    .unwrap();
    run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "sell",
            "VWCE",
            "5",
            "120",
            "--exchange",
            "XETRA",
            "--date",
            "2024-02-01",
        ],
    )
    .await
    .unwrap();

    let tx_out = run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "tx",
            "list",
            "--ticker",
            "VWCE",
            "--exchange",
            "XETRA",
        ],
    )
    .await
    .unwrap();
    assert!(tx_out.contains("BUY"));
    assert!(tx_out.contains("SELL"));

    let open_only = run_cmd(&store, &empty, &["tome", "holdings"])
        .await
        .unwrap();
    assert!(open_only.contains("No open holdings."));

    let with_closed = run_cmd(&store, &empty, &["tome", "holdings", "--all"])
        .await
        .unwrap();
    assert!(with_closed.contains("VWCE"));
    assert!(with_closed.contains("+100.00"));
}

#[tokio::test]
async fn performance_command_prints_metrics_and_json_and_serves_offline() {
    let store = Store::open_in_memory().unwrap();
    let aapl = Asset::new(
        Ticker::new("AAPL"),
        "Apple Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&aapl).unwrap();

    let d1 = Utc::now().date_naive() - Duration::days(30);
    let d2 = Utc::now().date_naive();
    let empty = MockProvider::new();

    run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "buy",
            "AAPL",
            "10",
            "100",
            "--date",
            &d1.to_string(),
            "--no-lookup",
        ],
    )
    .await
    .unwrap();

    let provider = MockProvider::new().with_daily_closes(
        aapl.id(),
        BTreeMap::from([(d1, dec!(100)), (d2, dec!(125))]),
    );

    let text = run_cmd(
        &store,
        &provider,
        &["tome", "performance", "--range", "all"],
    )
    .await
    .unwrap();
    assert!(text.contains("TWR"));
    assert!(text.contains("+25.00%"));
    assert!(text.contains("1250.00 USD"));

    let json_out = run_cmd(
        &store,
        &empty,
        &[
            "tome",
            "performance",
            "--range",
            "all",
            "--offline",
            "--json",
        ],
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed["twr_pct"], "25.00");
    assert!(!parsed["series"].as_array().unwrap().is_empty());
}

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

#[tokio::test]
async fn cli_funds_list_add_sync_and_consensus() {
    use std::sync::Arc;

    use chrono::{NaiveDate, Utc};

    use super::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::funds::{CusipTickerMapping, PutCall};
    use crate::research_data::{
        ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
        InstitutionalHoldingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
    };

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeCliTest cli@example.com")
        .unwrap();

    let mock = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_13f_filings(
                "0001263508",
                vec![Fetched13fFiling {
                    accession_number: "0001263508-26-000001".into(),
                    period_of_report: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
                    filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
                    is_amendment: false,
                    amendment_type: None,
                    holdings: vec![Fetched13fHolding {
                        cusip: "92686J106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "VIKING THERAPEUTICS INC".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(2_500_000),
                        value_usd: dec!(150_000_000),
                    }],
                }],
            )
            .with_cusip_mapping(CusipTickerMapping {
                cusip: "92686J106".into(),
                ticker: Some("VKTX".into()),
                exchange: Some("US".into()),
                figi: None,
                name: Some("VIKING THERAPEUTICS".into()),
                source: "openfigi".into(),
                updated_at: Utc::now(),
            }),
    );

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    // 1. `tome funds list`
    let list_cli = Cli::try_parse_from(["tome", "funds", "list"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(list_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("Baker Bros"));
    assert!(out.contains("0001263508"));

    // 2. `tome funds add`
    let add_cli = Cli::try_parse_from([
        "tome",
        "funds",
        "add",
        "--cik",
        "1657335",
        "--name",
        "Avidity Partners LP",
        "--short-name",
        "Avidity",
    ])
    .unwrap();
    let mut buf = Vec::new();
    execute_with_research(add_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("0001657335"));

    // 3. `tome funds sync --fund "Baker Bros"`
    let sync_cli = Cli::try_parse_from(["tome", "funds", "sync", "--fund", "Baker Bros"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(sync_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("1 filings (1 quarters)"));
    assert!(out.contains("1 CUSIPs mapped"));

    // 4. `tome funds consensus`
    let cons_cli = Cli::try_parse_from(["tome", "funds", "consensus"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(cons_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("VKTX"));
    assert!(out.contains("Baker Bros"));

    // 5. `tome funds list --json` includes filing_count & latest_period
    let list_json_cli = Cli::try_parse_from(["tome", "funds", "list", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        list_json_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let list_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    let baker_entry = list_json
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["short_name"] == "Baker Bros")
        .unwrap();
    assert_eq!(baker_entry["filing_count"], 1);
    assert_eq!(baker_entry["latest_period"], "2025-12-31");

    // 6. Ambiguous `--fund` substring fails instead of picking first alphabetical match
    let ambig_cli = Cli::try_parse_from(["tome", "funds", "sync", "--fund", "Advisors"]).unwrap();
    let mut buf = Vec::new();
    let err = execute_with_research(ambig_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("ambiguous"));

    // 7. Multi-fund `tome funds sync --json` continues past missing-CIK failures and outputs valid JSON
    let sync_all_cli = Cli::try_parse_from(["tome", "funds", "sync", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        sync_all_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let sync_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    let arr = sync_json.as_array().unwrap();
    assert!(
        arr.iter()
            .any(|item| item["short_name"] == "Baker Bros" && item["error"].is_null())
    );
    assert!(arr.iter().any(|item| item["error"].is_string()));

    // 8. When no enabled funds exist, `tome funds sync --json` outputs valid `[]`
    for f in store.list_tracked_funds().unwrap() {
        store
            .update_tracked_fund(f.id, None, None, None, Some(false))
            .unwrap();
    }
    let empty_sync_cli = Cli::try_parse_from(["tome", "funds", "sync", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        empty_sync_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let empty_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(empty_json, serde_json::json!([]));
}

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

#[test]
fn serve_mock_providers_flag_defaults_false_and_parses_true() {
    let default_cli = Cli::try_parse_from(["tome", "serve"]).unwrap();
    assert!(matches!(
        default_cli.command,
        super::Command::Serve {
            mock_providers: false,
            ..
        }
    ));

    let mock_cli = Cli::try_parse_from(["tome", "serve", "--mock-providers"]).unwrap();
    assert!(matches!(
        mock_cli.command,
        super::Command::Serve {
            mock_providers: true,
            ..
        }
    ));
}

#[test]
fn demo_subcommand_parses_defaults_and_flags() {
    let default_cli = Cli::try_parse_from(["tome", "demo"]).unwrap();
    assert!(matches!(
        default_cli.command,
        super::Command::Demo {
            port: 3000,
            persist: None,
            reset: false,
            live_providers: false,
            ..
        }
    ));

    let custom_cli = Cli::try_parse_from([
        "tome",
        "demo",
        "--port",
        "8081",
        "--persist",
        "/tmp/tome-demo.db",
        "--reset",
        "--live-providers",
    ])
    .unwrap();
    assert!(matches!(
        custom_cli.command,
        super::Command::Demo {
            port: 8081,
            persist: Some(_),
            reset: true,
            live_providers: true,
            ..
        }
    ));

    // `--reset` without `--persist` must be rejected by clap.
    assert!(Cli::try_parse_from(["tome", "demo", "--reset"]).is_err());
}

#[tokio::test]
async fn phase_8a_cli_risk_moa_exposure_and_forensics_commands_json() {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "NASDAQ",
        "Viking",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    for argv in [
        vec!["tome", "research", "risk", "VKTX", "--json"],
        vec!["tome", "research", "moa-exposure", "--json"],
        vec!["tome", "research", "forensics", "VKTX", "--json"],
    ] {
        let mut buf = Vec::new();
        execute_with_research(
            Cli::try_parse_from(argv).unwrap(),
            &store,
            &MockProvider::new(),
            &ResearchServices::default(),
            &mut buf,
        )
        .await
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&buf).expect("valid JSON");
        assert!(parsed.is_object());
    }
}

#[tokio::test]
async fn phase_8b_cli_targets_radar_cross_exam_and_safety_commands_json() {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::research::{ClinicalTrial, TrialProtocolDetails};
    use crate::domain::target_biology::BiologicalTarget;
    use crate::ids::{BiologicalTargetId, ClinicalTrialId};

    let store = Store::open_in_memory().unwrap();
    let now = Utc::now();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    store
        .create_biological_target(&BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "GLP1R".into(),
            name: "GLP-1 Receptor".into(),
            ensembl_id: None,
            uniprot_id: None,
            biotype: None,
            pathway: Some("Incretin".into()),
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    for (nct, phase, n) in [
        ("NCT08000001", "Phase 2", 45),
        ("NCT08000002", "Phase 3", 300),
    ] {
        store
            .create_clinical_trial(&ClinicalTrial {
                id: ClinicalTrialId::new(),
                asset_id: vktx.id(),
                program_id: None,
                nct_id: nct.into(),
                brief_title: format!("Study {nct}"),
                phase: phase.into(),
                overall_status: "RECRUITING".into(),
                conditions: vec!["Obesity".into()],
                interventions: vec!["VK-2735".into()],
                enrollment: Some(n),
                primary_completion_date: None,
                primary_completion_precision: None,
                completion_date: None,
                prev_status: None,
                prev_primary_completion_date: None,
                protocol: Some(TrialProtocolDetails::default()),
                endpoint_hardness_override: None,
                source: "manual".into(),
                external_id: None,
                last_synced_at: None,
                notes: String::new(),
                created_at: now,
                updated_at: now,
            })
            .unwrap();
    }

    for argv in [
        vec!["tome", "research", "targets-radar", "--json"],
        vec![
            "tome",
            "research",
            "cross-exam",
            "NCT08000001",
            "NCT08000002",
            "--json",
        ],
        vec!["tome", "research", "safety", "NCT08000001", "--json"],
    ] {
        let mut buf = Vec::new();
        execute_with_research(
            Cli::try_parse_from(argv).unwrap(),
            &store,
            &MockProvider::new(),
            &ResearchServices::default(),
            &mut buf,
        )
        .await
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&buf).expect("valid JSON");
        assert!(parsed.is_object());
    }
}

#[tokio::test]
async fn research_filings_list_read_search_signals_and_json() {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::research::{FilingCategory, SecFiling, SecFilingDocument};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    let now = Utc::now();
    let acc = "0001564590-26-007777";
    store
        .upsert_sec_filings_batch(&[SecFiling {
            asset_id: vktx.id(),
            accession_number: acc.into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: now.date_naive(),
            report_date: None,
            primary_document: Some("vktx-8k.htm".into()),
            description: Some("Item 7.01 FD Disclosure".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026007777/vktx-8k.htm"
                    .into(),
            source: "sec_edgar".into(),
            items: vec!["7.01".into(), "8.01".into()],
        }])
        .unwrap();

    store
        .upsert_sec_filing_documents_batch(&[SecFilingDocument {
            asset_id: vktx.id(),
            accession_number: acc.into(),
            doc_role: "ex99_1".into(),
            doc_type: "EX-99.1".into(),
            filename: "ex99-1.htm".into(),
            description: Some("Press Release".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000156459026007777/ex99-1.htm".into(),
            plain_text: "VKTX Phase 2b NCT06068946 met its primary endpoint (p < 0.0001).\nPDUFA target action date set for December 15, 2027.".into(),
            char_count: 118,
            excerpt: "VKTX Phase 2b NCT06068946 met its primary endpoint".into(),
            fetched_at: now,
        }])
        .unwrap();

    // 1. Default compact list
    let mut list_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "filings", "VKTX"]).unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut list_buf,
    )
    .await
    .unwrap();
    let list_out = String::from_utf8(list_buf).unwrap();
    assert!(list_out.contains("EX-99.1"));
    assert!(list_out.contains("NCT06068946"));

    // 2. --latest --signals
    let mut read_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from([
            "tome",
            "research",
            "filings",
            "VKTX",
            "--latest",
            "--signals",
        ])
        .unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut read_buf,
    )
    .await
    .unwrap();
    let read_out = String::from_utf8(read_buf).unwrap();
    assert!(read_out.contains("Signals — NCT IDs   : NCT06068946"));
    assert!(read_out.contains("PDUFA target action date"));

    // 3. --search --json
    let mut search_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from([
            "tome", "research", "filings", "VKTX", "--search", "PDUFA", "--json",
        ])
        .unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut search_buf,
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&search_buf).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    assert_eq!(parsed[0]["signals"]["nct_ids"][0], "NCT06068946");
}

#[tokio::test]
async fn research_scorecard_cli_prints_table_and_json() {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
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
    let now = Utc::now();
    store
        .create_drug_program(&DrugProgram {
            id: DrugProgramId::new(),
            asset_id: vktx.id(),
            name: "VK2735".into(),
            modality: DrugModality::Peptide,
            mechanism_of_action: "GLP-1/GIP".into(),
            indication: "Obesity".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(2_000_000_000)),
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

    let mut text_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "scorecard", "VKTX"]).unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut text_buf,
    )
    .await
    .unwrap();
    let text_out = String::from_utf8(text_buf).unwrap();
    assert!(text_out.contains("7-Rule Biotech Scorecard — VKTX"));
    assert!(text_out.contains("TAM > $1B & IRA Pricing Window"));

    let mut json_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "scorecard", "VKTX", "--json"]).unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut json_buf,
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&json_buf).unwrap();
    assert_eq!(parsed["rules"].as_array().unwrap().len(), 7);
}

#[tokio::test]
async fn research_discover_lists_and_syncs_candidates() {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::discovery::Discovery13dgFiling;
    use crate::domain::funds::{FundCategory, TrackedFund};
    use crate::ids::TrackedFundId;
    use crate::research_data::MockResearchProvider;

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeCliTest dev@example.com")
        .unwrap();
    let now = Utc::now();
    let today = now.date_naive();

    let fund = match store.get_tracked_fund_by_cik("0001346824").unwrap() {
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

    let mock = std::sync::Arc::new(
        MockResearchProvider::new().with_beneficial_ownership_filings(
            "0001346824",
            vec![Discovery13dgFiling {
                accession_number: "0001346824-26-000888".into(),
                fund_id: fund.id,
                fund_short_name: fund.short_name.clone(),
                form_type: "SC 13G".into(),
                filing_date: today - chrono::Duration::days(3),
                subject_company: "Structure Therapeutics Inc.".into(),
                cusip: Some("86366E106".into()),
                ticker: Some("GPCR".into()),
                ownership_pct: Some(dec!(7.2)),
                is_activist: false,
                sec_url: "https://www.sec.gov/13g/gpcr".into(),
                fetched_at: now,
            }],
        ),
    );
    let services = ResearchServices {
        institutional_holdings: mock,
        ..ResearchServices::default()
    };

    let mut text_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "discover", "--sync"]).unwrap(),
        &store,
        &MockProvider::new(),
        &services,
        &mut text_buf,
    )
    .await
    .unwrap();
    let text_out = String::from_utf8(text_buf).unwrap();
    assert!(text_out.contains("Opportunity Discovery Radar"));
    assert!(text_out.contains("GPCR"));

    let mut json_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "discover", "--json"]).unwrap(),
        &store,
        &MockProvider::new(),
        &services,
        &mut json_buf,
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&json_buf).unwrap();
    assert_eq!(parsed["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["candidates"][0]["ticker"], "GPCR");
}
