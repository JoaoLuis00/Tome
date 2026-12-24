use std::sync::Arc;

use chrono::{DateTime, NaiveDate, Utc};
use clap::Parser;
use rust_decimal::Decimal;

use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::funds::{CusipTickerMapping, PutCall};
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, ClinicalTrialSearchHit,
    DatePrecision, FilingCategory, SecFiling,
};
use crate::ids::{AssetId, CatalystId, ClinicalTrialId};
use crate::market_data::{AssetMetadata, MockProvider, SearchResult};
use crate::research_data::{
    ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
    InstitutionalHoldingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
    PressReleaseProvider, XbrlFinancialsProvider,
};

use super::format::short_id;
use super::{Cli, CliError, execute_with, execute_with_research};

mod agent_cli;
mod alerts;
mod funds;
mod manage_and_reports;
mod market_calendar;
mod quick_screen;
mod research;
mod research_analysis;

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

async fn exec_res_raw(
    store: &Store,
    provider: &MockProvider,
    services: &ResearchServices,
    args: &[&str],
) -> Result<Vec<u8>, CliError> {
    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(args).expect("CLI args should parse"),
        store,
        provider,
        services,
        &mut buf,
    )
    .await?;
    Ok(buf)
}

async fn exec_res_ok(
    store: &Store,
    provider: &MockProvider,
    services: &ResearchServices,
    args: &[&str],
) -> String {
    let buf = exec_res_raw(store, provider, services, args)
        .await
        .expect("CLI command should succeed");
    String::from_utf8(buf).unwrap()
}

async fn exec_res_json(
    store: &Store,
    provider: &MockProvider,
    services: &ResearchServices,
    args: &[&str],
) -> serde_json::Value {
    let buf = exec_res_raw(store, provider, services, args)
        .await
        .expect("CLI command should succeed");
    serde_json::from_slice(&buf).expect("valid JSON")
}

async fn exec_res_err(
    store: &Store,
    provider: &MockProvider,
    services: &ResearchServices,
    args: &[&str],
) -> CliError {
    exec_res_raw(store, provider, services, args)
        .await
        .expect_err("CLI command should fail")
}

async fn run_cli_text(store: &Store, provider: &MockProvider, argv: &[&str]) -> String {
    exec_res_ok(store, provider, &ResearchServices::default(), argv).await
}

async fn run_cli_json(store: &Store, argv: &[&str]) -> serde_json::Value {
    exec_res_json(
        store,
        &MockProvider::new(),
        &ResearchServices::default(),
        argv,
    )
    .await
}

fn mock_services(mock: Arc<MockResearchProvider>) -> ResearchServices {
    ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        press_releases: Arc::clone(&mock) as Arc<dyn PressReleaseProvider>,
        institutional_holdings: mock as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    }
}

fn seed_us_stock(store: &Store, ticker: &str, name: &str) -> Asset {
    let asset = Asset::new(
        Ticker::new(ticker),
        name,
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset).unwrap();
    asset
}

fn make_trial(
    asset_id: AssetId,
    nct_id: &str,
    brief_title: &str,
    phase: &str,
    status: &str,
    pcd: Option<NaiveDate>,
    now: DateTime<Utc>,
) -> ClinicalTrial {
    ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id,
        program_id: None,
        nct_id: nct_id.into(),
        brief_title: brief_title.into(),
        phase: phase.into(),
        overall_status: status.into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(200),
        primary_completion_date: pcd,
        primary_completion_precision: pcd.map(|_| DatePrecision::Month),
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "clinicaltrials_gov".into(),
        external_id: Some(nct_id.into()),
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    }
}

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

fn make_catalyst(
    asset_id: AssetId,
    title: &str,
    catalyst_type: CatalystType,
    target_date: NaiveDate,
    impact: CatalystImpact,
    now: DateTime<Utc>,
) -> Catalyst {
    Catalyst {
        id: CatalystId::new(),
        asset_id,
        program_id: None,
        trial_id: None,
        title: title.into(),
        catalyst_type,
        date_precision: DatePrecision::Exact,
        target_date,
        date_label: target_date.format("%Y-%m-%d").to_string(),
        impact,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    }
}

fn make_sec_filing(
    asset_id: AssetId,
    accession: &str,
    form_type: &str,
    category: FilingCategory,
    filing_date: NaiveDate,
    items: Vec<&str>,
) -> SecFiling {
    SecFiling {
        asset_id,
        accession_number: accession.into(),
        form_type: form_type.into(),
        category,
        filing_date,
        report_date: None,
        primary_document: Some(format!("{form_type}.htm")),
        description: Some(format!("Form {form_type}")),
        sec_url: format!("https://www.sec.gov/{accession}"),
        source: "sec_edgar".into(),
        items: items.into_iter().map(str::to_string).collect(),
    }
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

fn cusip_mapping(cusip: &str, ticker: &str, name: &str, source: &str) -> CusipTickerMapping {
    CusipTickerMapping {
        cusip: cusip.into(),
        ticker: Some(ticker.into()),
        exchange: Some("NASDAQ".into()),
        figi: None,
        name: Some(name.into()),
        source: source.into(),
        updated_at: Utc::now(),
    }
}

fn eq_holding(
    cusip: &str,
    issuer_name: &str,
    shares: Decimal,
    value_usd: Decimal,
) -> Fetched13fHolding {
    Fetched13fHolding {
        cusip: cusip.into(),
        put_call: PutCall::Equity,
        issuer_name: issuer_name.into(),
        title_of_class: "COM".into(),
        shares,
        value_usd,
    }
}

fn filing_13f(
    accession: &str,
    period: NaiveDate,
    filing_date: NaiveDate,
    holdings: Vec<Fetched13fHolding>,
) -> Fetched13fFiling {
    Fetched13fFiling {
        accession_number: accession.into(),
        period_of_report: period,
        filing_date,
        is_amendment: false,
        amendment_type: None,
        holdings,
    }
}
