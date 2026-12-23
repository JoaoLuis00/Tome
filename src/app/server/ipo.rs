//! Server-side bulk context loader and listing-date enrichment for recent IPO detection.

use std::collections::HashMap;

use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::Decimal;

use crate::app::storage::Store;
use crate::domain::asset::Asset;
use crate::domain::funds::{
    FundCategory, FundPositionAction, SmartMoneyConsensusRow, TickerFundOwnershipSummary,
};
use crate::domain::research::{CachedIssuerIpo, IpoStatus, SecFiling};
use crate::engine::ipo::{IpoDetectionInput, detect_ipo_status};
use crate::ids::AssetId;
use crate::market_data::MarketDataProvider;

use super::ApiError;

const IPO_CACHE_TTL_DAYS: i64 = 30;
const MAX_ENRICH_TICKERS_PER_SYNC: usize = 15;

/// Bulk-loaded SQLite cache context for computing `IpoStatus` across 13F consensus,
/// Discovery Radar, Ticker Ownership, and the 7-Rule Scorecard with zero N+1 queries.
pub(crate) struct IpoContext {
    ipo_cache: HashMap<String, CachedIssuerIpo>,
    earliest_13f_by_cusip: HashMap<String, NaiveDate>,
    latest_13f_by_cusip: HashMap<String, NaiveDate>,
    prior_13f_quarters_synced: usize,
    latest_global_13f_period: Option<NaiveDate>,
    earliest_price_by_symbol: HashMap<String, NaiveDate>,
}

impl IpoContext {
    pub(crate) fn load(store: &Store) -> Result<Self, ApiError> {
        let ipo_cache = store.list_issuer_ipo_cache()?;
        let history = store.list_cusip_earliest_13f_periods()?;
        let prior_13f_quarters_synced = history.distinct_quarters.saturating_sub(1);
        let earliest_price_by_symbol = store.list_earliest_daily_price_dates()?;
        Ok(Self {
            ipo_cache,
            earliest_13f_by_cusip: history.earliest_by_cusip,
            latest_13f_by_cusip: history.latest_by_cusip,
            prior_13f_quarters_synced,
            latest_global_13f_period: history.latest_period,
            earliest_price_by_symbol,
        })
    }

    pub(crate) fn market_first_trade_date(
        &self,
        ticker: Option<&str>,
        cusip: Option<&str>,
    ) -> Option<NaiveDate> {
        if let Some(t) = ticker
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            && let Some(entry) = self.ipo_cache.get(&t)
            && entry.first_trade_date.is_some()
        {
            return entry.first_trade_date;
        }
        if let Some(c) = cusip
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            && let Some(entry) = self.ipo_cache.get(&c)
        {
            return entry.first_trade_date;
        }
        None
    }

    /// Resolve `IpoStatus` for a registered Tome asset using its SEC filings, cached listing date,
    /// daily price range, and tracked 13F ownership rows.
    pub(crate) fn resolve_for_asset(
        &self,
        store: &Store,
        asset: &Asset,
        filings_override: Option<&[SecFiling]>,
        ownership: Option<&TickerFundOwnershipSummary>,
        dilution_1y_pct: Option<Decimal>,
        today: NaiveDate,
    ) -> Result<Option<IpoStatus>, ApiError> {
        let owned_filings: Vec<SecFiling>;
        let filings: &[SecFiling] = match filings_override {
            Some(slice) => slice,
            None => {
                owned_filings = store.list_sec_filings(asset.id(), None, Some(200))?;
                &owned_filings
            }
        };

        let ticker_upper = asset.ticker().as_str().trim().to_ascii_uppercase();
        let sym_upper = asset.market_symbol().trim().to_ascii_uppercase();

        let (latest_13f_period, earliest_13f_period, new_spec, cont_spec, first_cusip) =
            if let Some(own) = ownership {
                let latest_p = own.rows.iter().map(|r| r.period_of_report).max();
                let mut earliest_p: Option<NaiveDate> = None;
                let mut first_cusip: Option<String> = None;
                let mut new_spec = 0usize;
                let mut cont_spec = 0usize;

                for r in &own.rows {
                    let c_up = r.cusip.to_ascii_uppercase();
                    if first_cusip.is_none() {
                        first_cusip = Some(c_up.clone());
                    }
                    if let Some(&ep) = self.earliest_13f_by_cusip.get(&c_up) {
                        earliest_p = Some(earliest_p.map_or(ep, |cur| cur.min(ep)));
                    }
                    if r.fund_category == FundCategory::BiotechSpecialist
                        && r.put_call == crate::domain::funds::PutCall::Equity
                        && r.shares > Decimal::ZERO
                    {
                        match r.action {
                            FundPositionAction::New => new_spec += 1,
                            FundPositionAction::Added
                            | FundPositionAction::Unchanged
                            | FundPositionAction::Trimmed => cont_spec += 1,
                            FundPositionAction::Exited => {}
                        }
                    }
                }
                (latest_p, earliest_p, new_spec, cont_spec, first_cusip)
            } else {
                (None, None, 0, 0, None)
            };

        let quote_first_trade = store
            .get_cached_quote(asset.market_symbol())?
            .and_then(|q| q.first_trade_date);
        let market_first_trade = quote_first_trade
            .or_else(|| self.market_first_trade_date(Some(&sym_upper), first_cusip.as_deref()))
            .or_else(|| self.market_first_trade_date(Some(&ticker_upper), first_cusip.as_deref()));

        let earliest_daily_price_date = self
            .earliest_price_by_symbol
            .get(&sym_upper)
            .or_else(|| self.earliest_price_by_symbol.get(&ticker_upper))
            .copied();

        Ok(detect_ipo_status(&IpoDetectionInput {
            today,
            filings,
            market_first_trade_date: market_first_trade,
            earliest_daily_price_date,
            latest_13f_period,
            earliest_13f_period,
            prior_13f_quarters_synced: self.prior_13f_quarters_synced,
            new_specialist_count: new_spec,
            continuing_specialist_count: cont_spec,
            dilution_1y_pct,
        }))
    }

    /// Resolve `IpoStatus` for a Smart Money Consensus row (which may or may not be registered in Tome).
    pub(crate) fn resolve_for_consensus_row(
        &self,
        store: &Store,
        row: &SmartMoneyConsensusRow,
        specialist_new_count: usize,
        specialist_continuing_count: usize,
        today: NaiveDate,
    ) -> Result<Option<IpoStatus>, ApiError> {
        let filings = match row.asset_id {
            Some(aid) => store.list_sec_filings(aid, None, Some(200))?,
            None => Vec::new(),
        };
        let cusip_upper = row.cusip.to_ascii_uppercase();
        let ticker_upper = row
            .ticker
            .as_deref()
            .map(|t| t.trim().to_ascii_uppercase())
            .filter(|t| !t.is_empty());

        let market_first_trade =
            self.market_first_trade_date(ticker_upper.as_deref(), Some(&cusip_upper));
        let earliest_daily_price_date = ticker_upper
            .as_deref()
            .and_then(|t| self.earliest_price_by_symbol.get(t).copied());
        let earliest_13f_period = self.earliest_13f_by_cusip.get(&cusip_upper).copied();
        let latest_13f_period = self
            .latest_13f_by_cusip
            .get(&cusip_upper)
            .copied()
            .or(self.latest_global_13f_period);

        Ok(detect_ipo_status(&IpoDetectionInput {
            today,
            filings: &filings,
            market_first_trade_date: market_first_trade,
            earliest_daily_price_date,
            latest_13f_period,
            earliest_13f_period,
            prior_13f_quarters_synced: self.prior_13f_quarters_synced,
            new_specialist_count: specialist_new_count,
            continuing_specialist_count: specialist_continuing_count,
            dilution_1y_pct: None,
        }))
    }

    /// Builds a lookup map (`UPPER_TICKER` and `CUSIP` -> `IpoStatus`) for all consensus rows
    /// and registered assets, used by Discovery Radar & Smart Money Consensus.
    pub(crate) fn build_lookup_for_consensus(
        &self,
        store: &Store,
        rows: &[SmartMoneyConsensusRow],
        specialist_fund_ids: &std::collections::HashSet<crate::ids::TrackedFundId>,
        today: NaiveDate,
    ) -> Result<HashMap<String, IpoStatus>, ApiError> {
        let mut map = HashMap::new();
        for row in rows {
            let mut spec_new = 0usize;
            let mut spec_cont = 0usize;
            for f in &row.funds {
                if !specialist_fund_ids.contains(&f.fund_id) {
                    continue;
                }
                match f.action {
                    FundPositionAction::New => spec_new += 1,
                    FundPositionAction::Added
                    | FundPositionAction::Unchanged
                    | FundPositionAction::Trimmed => spec_cont += 1,
                    FundPositionAction::Exited => {}
                }
            }
            if let Some(status) =
                self.resolve_for_consensus_row(store, row, spec_new, spec_cont, today)?
            {
                map.insert(row.cusip.to_ascii_uppercase(), status.clone());
                if let Some(ref t) = row.ticker {
                    let tu = t.trim().to_ascii_uppercase();
                    if !tu.is_empty() {
                        map.insert(tu, status);
                    }
                }
            }
        }
        Ok(map)
    }

    /// Lightweight lookup by ticker/CUSIP/asset_id (for Feed 2/3/4 candidates not in Feed 1).
    pub(crate) fn resolve_by_keys(
        &self,
        store: &Store,
        ticker: Option<&str>,
        cusip: Option<&str>,
        asset_id: Option<AssetId>,
        today: NaiveDate,
    ) -> Result<Option<IpoStatus>, ApiError> {
        let filings = match asset_id {
            Some(aid) => store.list_sec_filings(aid, None, Some(200))?,
            None => Vec::new(),
        };
        let ticker_upper = ticker
            .map(|t| t.trim().to_ascii_uppercase())
            .filter(|t| !t.is_empty());
        let cusip_upper = cusip
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty());

        let market_first_trade =
            self.market_first_trade_date(ticker_upper.as_deref(), cusip_upper.as_deref());
        let earliest_daily_price_date = ticker_upper
            .as_deref()
            .and_then(|t| self.earliest_price_by_symbol.get(t).copied());
        let earliest_13f_period = cusip_upper
            .as_deref()
            .and_then(|c| self.earliest_13f_by_cusip.get(c).copied());
        let latest_13f_period = cusip_upper
            .as_deref()
            .and_then(|c| self.latest_13f_by_cusip.get(c).copied())
            .or(self.latest_global_13f_period);

        Ok(detect_ipo_status(&IpoDetectionInput {
            today,
            filings: &filings,
            market_first_trade_date: market_first_trade,
            earliest_daily_price_date,
            latest_13f_period,
            earliest_13f_period,
            prior_13f_quarters_synced: self.prior_13f_quarters_synced,
            new_specialist_count: 0,
            continuing_specialist_count: 0,
            dilution_1y_pct: None,
        }))
    }
}

/// Enriches `issuer_ipo_cache` with Yahoo `first_trade_date` for newly appearing multi-fund
/// `NEW` 13F consensus tickers that are not yet cached (or stale > 30 days). Bounded to
/// `MAX_ENRICH_TICKERS_PER_SYNC` requests per sync and silently skips failures.
pub(crate) async fn enrich_unverified_ipo_dates_from_market<P: MarketDataProvider>(
    candidates: Vec<(String, Option<String>)>, // (ticker, optional cusip)
    existing_cache: &HashMap<String, CachedIssuerIpo>,
    provider: &P,
) -> Vec<CachedIssuerIpo> {
    let now = Utc::now();
    let stale_cutoff = now - Duration::days(IPO_CACHE_TTL_DAYS);
    let mut results = Vec::new();
    let mut fetched = 0usize;

    for (raw_ticker, cusip) in candidates {
        if fetched >= MAX_ENRICH_TICKERS_PER_SYNC {
            break;
        }
        let ticker = raw_ticker.trim().to_ascii_uppercase();
        if ticker.is_empty() {
            continue;
        }
        if let Some(cached) = existing_cache.get(&ticker)
            && cached.checked_at >= stale_cutoff
        {
            continue;
        }
        fetched += 1;
        let probe = Asset::new(
            crate::domain::asset::Ticker::new(&ticker),
            ticker.clone(),
            "NASDAQ",
            crate::domain::asset::Currency::Usd,
            crate::domain::asset::AssetType::Stock,
        );
        if let Ok(quote) = provider.quote_summary(&probe).await
            && let Some(first_trade_date) = quote.first_trade_date
        {
            results.push(CachedIssuerIpo {
                lookup_key: ticker.clone(),
                ticker: Some(ticker),
                cusip,
                first_trade_date: Some(first_trade_date),
                source: "market_first_trade".to_string(),
                checked_at: now,
            });
        }
    }
    results
}
