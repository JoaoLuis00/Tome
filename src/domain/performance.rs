use chrono::{Datelike, Duration, NaiveDate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::Currency;

/// Supported time windows for historical portfolio performance analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PerformanceRange {
    #[serde(rename = "1m")]
    Month1,
    #[serde(rename = "3m")]
    Month3,
    #[serde(rename = "6m")]
    Month6,
    #[serde(rename = "ytd")]
    Ytd,
    #[serde(rename = "1y")]
    Year1,
    #[serde(rename = "all")]
    All,
}

impl PerformanceRange {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1m" | "1mo" => Some(Self::Month1),
            "3m" | "3mo" => Some(Self::Month3),
            "6m" | "6mo" => Some(Self::Month6),
            "ytd" => Some(Self::Ytd),
            "1y" => Some(Self::Year1),
            "all" | "max" => Some(Self::All),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Month1 => "1m",
            Self::Month3 => "3m",
            Self::Month6 => "6m",
            Self::Ytd => "ytd",
            Self::Year1 => "1y",
            Self::All => "all",
        }
    }

    /// Resolves the effective window start date clamped to `[first_tx_date, end_date]`.
    pub fn start_date(self, first_tx_date: NaiveDate, end_date: NaiveDate) -> NaiveDate {
        let raw = match self {
            Self::Month1 => end_date - Duration::days(30),
            Self::Month3 => end_date - Duration::days(90),
            Self::Month6 => end_date - Duration::days(180),
            Self::Ytd => NaiveDate::from_ymd_opt(end_date.year(), 1, 1).unwrap_or(first_tx_date),
            Self::Year1 => end_date - Duration::days(365),
            Self::All => first_tx_date,
        };
        raw.max(first_tx_date).min(end_date)
    }
}

/// Single daily valuation point along a portfolio's equity curve in `base_currency`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerformancePoint {
    pub date: NaiveDate,
    #[serde(with = "rust_decimal::serde::str")]
    pub market_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub cost_basis: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub unrealized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub realized_pnl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub net_dividends: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub total_return: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub twr_pct: Decimal,
}

/// Replayed historical performance series and return metrics for a portfolio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioPerformance {
    pub base_currency: Currency,
    pub range: PerformanceRange,
    pub start_date: Option<NaiveDate>,
    pub end_date: NaiveDate,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub twr_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub xirr_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub max_drawdown_pct: Option<Decimal>,
    pub series: Vec<PerformancePoint>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn performance_range_parses_aliases_and_clamps_start_dates() {
        assert_eq!(
            PerformanceRange::parse("1m"),
            Some(PerformanceRange::Month1)
        );
        assert_eq!(
            PerformanceRange::parse("1MO"),
            Some(PerformanceRange::Month1)
        );
        assert_eq!(
            PerformanceRange::parse("3m"),
            Some(PerformanceRange::Month3)
        );
        assert_eq!(
            PerformanceRange::parse("6mo"),
            Some(PerformanceRange::Month6)
        );
        assert_eq!(PerformanceRange::parse("YTD"), Some(PerformanceRange::Ytd));
        assert_eq!(PerformanceRange::parse("1y"), Some(PerformanceRange::Year1));
        assert_eq!(PerformanceRange::parse("max"), Some(PerformanceRange::All));
        assert_eq!(PerformanceRange::parse("invalid"), None);

        let first = NaiveDate::from_ymd_opt(2025, 6, 15).unwrap();
        let end = NaiveDate::from_ymd_opt(2025, 10, 1).unwrap();
        assert_eq!(PerformanceRange::Year1.start_date(first, end), first);
        assert_eq!(PerformanceRange::Ytd.start_date(first, end), first);
        assert_eq!(
            PerformanceRange::Month1.start_date(first, end),
            NaiveDate::from_ymd_opt(2025, 9, 1).unwrap()
        );
    }
}
