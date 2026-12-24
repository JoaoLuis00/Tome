use clap::Parser;

use crate::app::storage::Store;
use crate::domain::asset::{AssetType, Currency};
use crate::market_data::{AssetMetadata, MockProvider, SearchResult};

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

async fn run_cli_json(store: &Store, argv: &[&str]) -> serde_json::Value {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;

    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(argv).unwrap(),
        store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut buf,
    )
    .await
    .unwrap();
    serde_json::from_slice(&buf).expect("valid JSON")
}
