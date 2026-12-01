use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::errors::AssetError;
use crate::ids::AssetId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Ticker(String);

impl Ticker {
    /// Trims whitespace and normalizes to uppercase so `"aapl"` and `"AAPL"`
    /// never diverge across storage or lookups.
    pub fn new(value: impl Into<String>) -> Self {
        let normalized = value.into().trim().to_ascii_uppercase();
        Self(normalized)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Ticker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Currency {
    Usd,
    Eur,
    Gbp,
    Chf,
    Jpy,
}

impl Currency {
    pub fn code(&self) -> &'static str {
        match self {
            Currency::Usd => "USD",
            Currency::Eur => "EUR",
            Currency::Gbp => "GBP",
            Currency::Chf => "CHF",
            Currency::Jpy => "JPY",
        }
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl FromStr for Currency {
    type Err = AssetError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_uppercase().as_str() {
            "USD" => Ok(Currency::Usd),
            "EUR" => Ok(Currency::Eur),
            "GBP" => Ok(Currency::Gbp),
            "CHF" => Ok(Currency::Chf),
            "JPY" => Ok(Currency::Jpy),
            _ => Err(AssetError::UnknownCurrency(value.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetType {
    Stock,
    Etf,
}

impl AssetType {
    pub fn label(&self) -> &'static str {
        match self {
            AssetType::Stock => "Stock",
            AssetType::Etf => "ETF",
        }
    }
}

impl fmt::Display for AssetType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for AssetType {
    type Err = AssetError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "stock" | "equity" => Ok(AssetType::Stock),
            "etf" => Ok(AssetType::Etf),
            _ => Err(AssetError::UnknownAssetType(value.to_string())),
        }
    }
}

/// Static descriptive metadata for a tradable instrument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    id: AssetId,
    ticker: Ticker,
    name: String,
    exchange: String,
    currency: Currency,
    asset_type: AssetType,
    yahoo_symbol: Option<String>,
    isin: Option<String>,
    sector: Option<String>,
    industry: Option<String>,
    country: Option<String>,
}

impl Asset {
    pub fn new(
        ticker: Ticker,
        name: impl Into<String>,
        exchange: impl Into<String>,
        currency: Currency,
        asset_type: AssetType,
    ) -> Self {
        Self {
            id: AssetId::new(),
            ticker,
            name: name.into(),
            exchange: exchange.into().trim().to_ascii_uppercase(),
            currency,
            asset_type,
            yahoo_symbol: None,
            isin: None,
            sector: None,
            industry: None,
            country: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_stored(
        id: AssetId,
        ticker: Ticker,
        name: String,
        exchange: String,
        currency: Currency,
        asset_type: AssetType,
        yahoo_symbol: Option<String>,
        isin: Option<String>,
        sector: Option<String>,
        industry: Option<String>,
        country: Option<String>,
    ) -> Self {
        Self {
            id,
            ticker,
            name,
            exchange,
            currency,
            asset_type,
            yahoo_symbol,
            isin,
            sector,
            industry,
            country,
        }
    }

    pub fn with_yahoo_symbol(mut self, symbol: impl Into<String>) -> Self {
        let normalized = symbol.into().trim().to_ascii_uppercase();
        self.yahoo_symbol = (!normalized.is_empty()).then_some(normalized);
        self
    }

    pub fn with_isin(mut self, isin: impl Into<String>) -> Self {
        let normalized = isin.into().trim().to_ascii_uppercase();
        self.isin = (!normalized.is_empty()).then_some(normalized);
        self
    }

    pub fn with_classification(
        mut self,
        sector: Option<String>,
        industry: Option<String>,
        country: Option<String>,
    ) -> Self {
        self.sector = sector;
        self.industry = industry;
        self.country = country;
        self
    }

    pub fn id(&self) -> AssetId {
        self.id
    }

    pub fn ticker(&self) -> &Ticker {
        &self.ticker
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn exchange(&self) -> &str {
        &self.exchange
    }

    pub fn currency(&self) -> Currency {
        self.currency
    }

    pub fn asset_type(&self) -> AssetType {
        self.asset_type
    }

    pub fn yahoo_symbol(&self) -> Option<&str> {
        self.yahoo_symbol.as_deref()
    }

    /// Symbol to query against Yahoo Finance: uses `yahoo_symbol` if configured
    /// (e.g. `"VWCE.DE"` for XETRA), falling back to the bare `ticker`.
    pub fn market_symbol(&self) -> &str {
        self.yahoo_symbol.as_deref().unwrap_or(self.ticker.as_str())
    }

    pub fn isin(&self) -> Option<&str> {
        self.isin.as_deref()
    }

    pub fn sector(&self) -> Option<&str> {
        self.sector.as_deref()
    }

    pub fn industry(&self) -> Option<&str> {
        self.industry.as_deref()
    }

    pub fn country(&self) -> Option<&str> {
        self.country.as_deref()
    }
}

impl fmt::Display for Asset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}) — {}", self.ticker, self.exchange, self.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apple() -> Asset {
        Asset::new(
            Ticker::new("AAPL"),
            "Apple Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        )
    }

    #[test]
    fn ticker_normalizes_whitespace_and_case() {
        assert_eq!(Ticker::new(" aapl "), Ticker::new("AAPL"));
        assert_eq!(Ticker::new("vwce.de").as_str(), "VWCE.DE");
    }

    #[test]
    fn market_symbol_prefers_yahoo_symbol_when_set() {
        let vwce = Asset::new(
            Ticker::new("VWCE"),
            "Vanguard FTSE All-World",
            "xetra",
            Currency::Eur,
            AssetType::Etf,
        );
        assert_eq!(vwce.exchange(), "XETRA");
        assert_eq!(vwce.market_symbol(), "VWCE");

        let vwce = vwce.with_yahoo_symbol("vwce.de");
        assert_eq!(vwce.market_symbol(), "VWCE.DE");
    }

    #[test]
    fn with_classification_populates_optional_metadata() {
        let asset = apple().with_classification(
            Some("Technology".to_string()),
            Some("Consumer Electronics".to_string()),
            Some("US".to_string()),
        );

        assert_eq!(asset.sector(), Some("Technology"));
        assert_eq!(asset.industry(), Some("Consumer Electronics"));
        assert_eq!(asset.country(), Some("US"));
    }

    #[test]
    fn currency_parses_case_insensitively() {
        assert_eq!("usd".parse::<Currency>(), Ok(Currency::Usd));
        assert_eq!(" EUR ".parse::<Currency>(), Ok(Currency::Eur));
    }

    #[test]
    fn currency_rejects_unknown_codes() {
        assert_eq!(
            "XYZ".parse::<Currency>(),
            Err(AssetError::UnknownCurrency("XYZ".to_string()))
        );
    }

    #[test]
    fn asset_type_parses_known_labels() {
        assert_eq!("stock".parse::<AssetType>(), Ok(AssetType::Stock));
        assert_eq!("ETF".parse::<AssetType>(), Ok(AssetType::Etf));
        assert!("bond".parse::<AssetType>().is_err());
    }

    #[test]
    fn currency_round_trips_through_its_code() {
        for currency in [
            Currency::Usd,
            Currency::Eur,
            Currency::Gbp,
            Currency::Chf,
            Currency::Jpy,
        ] {
            assert_eq!(currency.code().parse::<Currency>(), Ok(currency));
        }
    }
}
