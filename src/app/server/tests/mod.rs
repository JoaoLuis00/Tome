use std::sync::Arc;

use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::market_data::{AssetMetadata, MockProvider, SearchResult};

use super::test_support::{delete_json, get_json, patch_json, post_empty, post_json, put_json};
use super::{AppState, ResearchServices, router};

mod alerts;
mod command_palette_and_settings;
mod forensics_and_moa;
mod funds;
mod market_calendar;
mod pipeline;
mod portfolio_and_market;
mod research_and_filings;
mod scorecard_and_discovery;

fn stock(sym: &str, name: &str) -> Asset {
    Asset::new(
        Ticker::new(sym),
        name,
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    )
}

fn clone_with_provider(
    state: &AppState<MockProvider>,
    provider: MockProvider,
) -> AppState<MockProvider> {
    AppState {
        store: Arc::clone(&state.store),
        provider: Arc::new(provider),
        research: ResearchServices::default(),
        notifier: Arc::new(crate::app::notifier::Notifier::new()),
        in_flight_syncs: Arc::clone(&state.in_flight_syncs),
        in_flight_fund_syncs: Arc::clone(&state.in_flight_fund_syncs),
        default_cache_ttl: state.default_cache_ttl,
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
