use crate::domain::asset::{Asset, AssetType, Currency, Ticker};

use super::{Store, migrations};

mod forensics_and_rubrics;
mod funds;
mod pipeline;
mod portfolio_and_cache;
mod research_and_filings;
mod scorecard_and_discovery;

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn sample_asset(ticker: &str, exchange: &str) -> Asset {
    Asset::new(
        Ticker::new(ticker),
        format!("{ticker} Corp."),
        exchange,
        Currency::Usd,
        AssetType::Stock,
    )
}

fn apple() -> Asset {
    Asset::new(
        Ticker::new("AAPL"),
        "Apple Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    )
}

fn vwce() -> Asset {
    Asset::new(
        Ticker::new("VWCE"),
        "Vanguard FTSE All-World",
        "XETRA",
        Currency::Eur,
        AssetType::Etf,
    )
    .with_yahoo_symbol("VWCE.DE")
    .with_isin("IE00BK5BQT80")
}
