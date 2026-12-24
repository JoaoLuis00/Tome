//! Deterministic offline [`MarketDataProvider`] for end-to-end UI tests
//! (`tome serve --mock-providers`).
//!
//! Produces stable quotes, OHLCV candles, fundamentals, daily closes, FX rates,
//! and ticker metadata derived purely from each symbol with zero network I/O.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc, Weekday};
use rust_decimal::{Decimal, dec};

use crate::domain::asset::{Asset, AssetType, Currency};
use crate::errors::MarketDataError;
use crate::market_data::{
    AssetFundamentals, AssetMetadata, Candle, ChartRange, MarketData, MarketDataProvider,
    QuoteSummary, SearchResult,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct SyntheticMarketDataProvider;

impl SyntheticMarketDataProvider {
    fn symbol_seed(symbol: &str) -> u32 {
        symbol
            .trim()
            .to_ascii_uppercase()
            .bytes()
            .fold(17u32, |acc, b| {
                acc.wrapping_mul(31).wrapping_add(u32::from(b))
            })
    }

    pub(crate) fn base_price(symbol: &str) -> Decimal {
        let seed = Self::symbol_seed(symbol);
        let cents = 3_000 + i64::from(seed % 20_000); // $30.00 .. $229.99
        Decimal::new(cents, 2)
    }

    fn usd_per(currency: Currency) -> Decimal {
        match currency {
            Currency::Usd => dec!(1.0),
            Currency::Eur => dec!(1.10),
            Currency::Gbp => dec!(1.25),
            Currency::Chf => dec!(1.12),
            Currency::Jpy => dec!(0.0067),
        }
    }

    fn static_fx(from: Currency, to: Currency) -> Decimal {
        if from == to {
            return Decimal::ONE;
        }
        (Self::usd_per(from) / Self::usd_per(to)).round_dp(6)
    }

    fn wave_factor(step: usize, seed: u32) -> Decimal {
        // Gentle deterministic oscillation between -6% and +6%.
        const OFFSETS: [i64; 12] = [-40, -25, -10, 5, 22, 38, 52, 35, 18, 0, -15, -28];
        let idx = (step + (seed as usize)) % OFFSETS.len();
        Decimal::ONE + Decimal::new(OFFSETS[idx], 3)
    }

    fn build_quote_summary(symbol: &str, now: DateTime<Utc>) -> QuoteSummary {
        let sym = symbol.trim().to_ascii_uppercase();
        let price = Self::base_price(&sym);
        let prev = (price * dec!(0.98)).round_dp(2);
        let mut q = QuoteSummary::from_price(sym, price, now).with_previous_close(prev);
        q.day_high = Some((price * dec!(1.015)).round_dp(2));
        q.day_low = Some((price * dec!(0.975)).round_dp(2));
        q.fifty_two_week_high = Some((price * dec!(1.28)).round_dp(2));
        q.fifty_two_week_low = Some((price * dec!(0.72)).round_dp(2));
        q.volume = Some(1_250_000);
        q
    }

    fn make_candle(
        ts: i64,
        step: usize,
        is_last: bool,
        seed_base: (u32, Decimal),
        prev_close: &mut Decimal,
        wick: (Decimal, Decimal),
        vol: u64,
    ) -> Candle {
        let close = if is_last {
            seed_base.1
        } else {
            (seed_base.1 * Self::wave_factor(step, seed_base.0)).round_dp(2)
        };
        let open = *prev_close;
        *prev_close = close;
        Candle {
            timestamp: ts,
            open,
            high: open.max(close) + wick.0,
            low: (open.min(close) - wick.1).max(dec!(0.01)),
            close,
            volume: vol,
        }
    }

    fn build_candles(symbol: &str, range: ChartRange, now: DateTime<Utc>) -> Vec<Candle> {
        let (seed, base) = (Self::symbol_seed(symbol), Self::base_price(symbol));

        if range.is_intraday() {
            let (count, step_secs): (usize, i64) = match range {
                ChartRange::Day1 => (26, 15 * 60),
                ChartRange::Week1 => (35, 60 * 60),
                _ => (26, 15 * 60),
            };
            let end_ts = (now.timestamp() / step_secs) * step_secs;
            let start_ts = end_ts - step_secs * (count as i64 - 1);
            let mut prev = (base * dec!(0.97)).round_dp(2);
            return (0..count)
                .map(|i| {
                    Self::make_candle(
                        start_ts + step_secs * (i as i64),
                        i,
                        i + 1 == count,
                        (seed, base),
                        &mut prev,
                        (dec!(0.45), dec!(0.40)),
                        45_000 + ((seed as u64 + i as u64 * 1_733) % 80_000),
                    )
                })
                .collect();
        }

        let target_days: usize = match range {
            ChartRange::Month1 => 22,
            ChartRange::Month3 => 63,
            ChartRange::Month6 => 126,
            ChartRange::Year1 => 180,
            ChartRange::All => 240,
            ChartRange::Day1 | ChartRange::Week1 => 22,
        };
        let mut dates = Vec::with_capacity(target_days);
        let mut cursor = now.date_naive();
        while dates.len() < target_days {
            if !matches!(cursor.weekday(), Weekday::Sat | Weekday::Sun) {
                dates.push(cursor);
            }
            cursor -= Duration::days(1);
        }
        dates.reverse();

        let mut prev = (base * dec!(0.92)).round_dp(2);
        dates
            .iter()
            .enumerate()
            .map(|(i, day)| {
                let ts = Utc
                    .with_ymd_and_hms(day.year(), day.month(), day.day(), 16, 0, 0)
                    .single()
                    .map(|dt| dt.timestamp())
                    .unwrap_or_else(|| now.timestamp());
                Self::make_candle(
                    ts,
                    i,
                    i + 1 == dates.len(),
                    (seed, base),
                    &mut prev,
                    (dec!(1.15), dec!(1.05)),
                    650_000 + ((seed as u64 + i as u64 * 12_347) % 900_000),
                )
            })
            .collect()
    }
}

impl MarketDataProvider for SyntheticMarketDataProvider {
    async fn price(&self, asset: &Asset) -> Result<MarketData, MarketDataError> {
        let now = Utc::now();
        Ok(MarketData::new(
            asset.id(),
            Self::base_price(asset.market_symbol()),
            now,
        ))
    }

    async fn quote_summary(&self, asset: &Asset) -> Result<QuoteSummary, MarketDataError> {
        Ok(Self::build_quote_summary(asset.market_symbol(), Utc::now()))
    }

    async fn history(
        &self,
        asset: &Asset,
        range: ChartRange,
    ) -> Result<Vec<Candle>, MarketDataError> {
        Ok(Self::build_candles(
            asset.market_symbol(),
            range,
            Utc::now(),
        ))
    }

    async fn fundamentals(&self, asset: &Asset) -> Result<AssetFundamentals, MarketDataError> {
        let now = Utc::now();
        let sym = asset.market_symbol().trim().to_ascii_uppercase();
        let price = Self::base_price(&sym);
        let mut f = AssetFundamentals::empty(sym, now);
        f.market_cap = Some(4_200_000_000);
        f.trailing_pe = Some(dec!(24.5));
        f.forward_pe = Some(dec!(19.2));
        f.beta = Some(dec!(1.15));
        f.average_volume = Some(1_100_000);
        f.sector = Some("Healthcare".into());
        f.industry = Some("Biotechnology".into());
        f.target_low = Some((price * dec!(0.95)).round_dp(2));
        f.target_mean = Some((price * dec!(1.25)).round_dp(2));
        f.target_median = Some((price * dec!(1.22)).round_dp(2));
        f.target_high = Some((price * dec!(1.55)).round_dp(2));
        f.recommendation_key = Some("buy".into());
        f.recommendation_mean = Some(dec!(1.8));
        f.analyst_count = Some(10);
        Ok(f)
    }

    async fn fx_rate(&self, from: Currency, to: Currency) -> Result<Decimal, MarketDataError> {
        Ok(Self::static_fx(from, to))
    }

    async fn fx_rate_code(&self, from: &str, to: &str) -> Result<Decimal, MarketDataError> {
        let f = from.trim().to_ascii_uppercase();
        let t = to.trim().to_ascii_uppercase();
        if f == t {
            return Ok(Decimal::ONE);
        }
        let usd_per = |code: &str| -> Option<Decimal> {
            match code {
                "USD" => Some(Decimal::ONE),
                "EUR" => Some(dec!(1.08)),
                "GBP" => Some(dec!(1.27)),
                "CHF" => Some(dec!(1.12)),
                "JPY" => Some(dec!(0.0067)),
                "DKK" => Some(dec!(0.145)),
                "SEK" => Some(dec!(0.095)),
                "NOK" => Some(dec!(0.093)),
                "CAD" => Some(dec!(0.73)),
                "AUD" => Some(dec!(0.66)),
                "HKD" => Some(dec!(0.128)),
                "CNY" => Some(dec!(0.138)),
                _ => None,
            }
        };
        if let (Some(fu), Some(tu)) = (usd_per(&f), usd_per(&t)) {
            return Ok((fu / tu).round_dp(6));
        }
        Err(MarketDataError::FetchFailed {
            symbol: crate::market_data::FxRates::yahoo_symbol_code(&f, &t),
            reason: "unsupported synthetic FX pair".into(),
        })
    }

    async fn search(&self, query: &str) -> Result<Vec<SearchResult>, MarketDataError> {
        let clean = query.trim().to_ascii_uppercase();
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![SearchResult {
            symbol: clean.clone(),
            name: format!("{clean} Corp."),
            exchange: "NASDAQ".into(),
            quote_type: "EQUITY".into(),
        }])
    }

    async fn lookup_asset(&self, symbol: &str) -> Result<AssetMetadata, MarketDataError> {
        let clean = symbol.trim().to_ascii_uppercase();
        if clean.is_empty() {
            return Err(MarketDataError::ProviderUnavailable(
                "symbol cannot be empty".into(),
            ));
        }
        let base = clean.split('.').next().unwrap_or(&clean);
        Ok(AssetMetadata {
            symbol: clean.clone(),
            name: format!("{base} Corp."),
            exchange: "NASDAQ".into(),
            currency: Currency::Usd,
            asset_type: AssetType::Stock,
        })
    }

    async fn daily_closes(
        &self,
        asset: &Asset,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<BTreeMap<NaiveDate, Decimal>, MarketDataError> {
        let sym = asset.market_symbol();
        let seed = Self::symbol_seed(sym);
        let base = Self::base_price(sym);
        let mut series = BTreeMap::new();
        if start > end {
            return Ok(series);
        }
        let mut cursor = start;
        let mut step = 0usize;
        while cursor <= end {
            if !matches!(cursor.weekday(), Weekday::Sat | Weekday::Sun) || cursor == end {
                let price = if cursor == end {
                    base
                } else {
                    (base * Self::wave_factor(step, seed)).round_dp(2)
                };
                series.insert(cursor, price);
                step += 1;
            }
            cursor += Duration::days(1);
        }
        Ok(series)
    }

    async fn daily_fx_rates(
        &self,
        from: Currency,
        to: Currency,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<BTreeMap<NaiveDate, Decimal>, MarketDataError> {
        let rate = Self::static_fx(from, to);
        let mut series = BTreeMap::new();
        let mut cursor = start;
        while cursor <= end {
            series.insert(cursor, rate);
            cursor += Duration::days(1);
        }
        Ok(series)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::Ticker;

    #[tokio::test]
    async fn synthetic_candles_are_strictly_increasing_and_ohlc_valid() {
        let asset = Asset::new(
            Ticker::new("BCTX"),
            "BioCortex Inc.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        for range in [
            ChartRange::Day1,
            ChartRange::Week1,
            ChartRange::Month1,
            ChartRange::Year1,
        ] {
            let candles = SyntheticMarketDataProvider
                .history(&asset, range)
                .await
                .unwrap();
            assert!(!candles.is_empty());
            for pair in candles.windows(2) {
                assert!(pair[0].timestamp < pair[1].timestamp);
            }
            for c in &candles {
                assert!(c.low <= c.open && c.low <= c.close);
                assert!(c.high >= c.open && c.high >= c.close);
                assert!(c.volume > 0);
            }
        }
    }

    #[tokio::test]
    async fn synthetic_daily_closes_cover_requested_range() {
        let asset = Asset::new(
            Ticker::new("ACME"),
            "Acme Corp.",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 2, 1).unwrap();
        let closes = SyntheticMarketDataProvider
            .daily_closes(&asset, start, end)
            .await
            .unwrap();
        assert!(!closes.is_empty());
        assert!(closes.contains_key(&end));
        assert!(closes.values().all(|p| *p > Decimal::ZERO));
    }

    #[tokio::test]
    async fn synthetic_fx_lookup_and_search_cover_edge_cases() {
        let start = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 3, 5).unwrap();

        let same_ccy = SyntheticMarketDataProvider
            .daily_fx_rates(Currency::Usd, Currency::Usd, start, end)
            .await
            .unwrap();
        assert_eq!(same_ccy.len(), 5);
        assert!(same_ccy.values().all(|r| *r == Decimal::ONE));

        let inverted = SyntheticMarketDataProvider
            .daily_fx_rates(Currency::Eur, Currency::Usd, end, start)
            .await
            .unwrap();
        assert!(inverted.is_empty());

        let meta = SyntheticMarketDataProvider
            .lookup_asset("  bctx ")
            .await
            .unwrap();
        assert_eq!(meta.symbol, "BCTX");
        assert_eq!(meta.currency, Currency::Usd);
        assert!(
            SyntheticMarketDataProvider
                .lookup_asset("   ")
                .await
                .is_err()
        );

        assert!(
            SyntheticMarketDataProvider
                .search("  ")
                .await
                .unwrap()
                .is_empty()
        );
        let results = SyntheticMarketDataProvider.search("vktx").await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].symbol, "VKTX");
    }
}
