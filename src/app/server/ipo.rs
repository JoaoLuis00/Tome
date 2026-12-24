use std::collections::{HashMap, HashSet};

use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::Decimal;

use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::funds::{
    FundCategory, FundPositionAction, PutCall, SmartMoneyConsensusRow, TickerFundOwnershipSummary,
};
use crate::domain::research::{CachedIssuerIpo, IpoStatus, SecFiling};
use crate::engine::ipo::{IpoDetectionInput, detect_ipo_status};
use crate::ids::{AssetId, TrackedFundId};
use crate::market_data::MarketDataProvider;

use super::{ApiError, opt_trimmed};

const IPO_CACHE_TTL_DAYS: i64 = 30;
const MAX_ENRICH_TICKERS_PER_SYNC: usize = 15;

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
        let h = store.list_cusip_earliest_13f_periods()?;
        Ok(Self {
            ipo_cache: store.list_issuer_ipo_cache()?,
            earliest_13f_by_cusip: h.earliest_by_cusip,
            latest_13f_by_cusip: h.latest_by_cusip,
            prior_13f_quarters_synced: h.distinct_quarters.saturating_sub(1),
            latest_global_13f_period: h.latest_period,
            earliest_price_by_symbol: store.list_earliest_daily_price_dates()?,
        })
    }

    pub(crate) fn market_first_trade_date(
        &self,
        ticker: Option<&str>,
        cusip: Option<&str>,
    ) -> Option<NaiveDate> {
        for key in [ticker, cusip].into_iter().flatten() {
            if let Some(k) = opt_trimmed(Some(key)).map(|s| s.to_ascii_uppercase())
                && let Some(d) = self.ipo_cache.get(&k).and_then(|e| e.first_trade_date)
            {
                return Some(d);
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn detect_from_keys(
        &self,
        filings: &[SecFiling],
        sym_upper: Option<&str>,
        ticker_upper: Option<&str>,
        cusip_upper: Option<&str>,
        market_first_trade_override: Option<NaiveDate>,
        latest_13f_override: Option<NaiveDate>,
        earliest_13f_override: Option<NaiveDate>,
        new_spec: usize,
        cont_spec: usize,
        dilution_1y_pct: Option<Decimal>,
        today: NaiveDate,
    ) -> Option<IpoStatus> {
        let market_first = market_first_trade_override
            .or_else(|| self.market_first_trade_date(sym_upper, cusip_upper))
            .or_else(|| self.market_first_trade_date(ticker_upper, cusip_upper));
        let earliest_price = sym_upper
            .and_then(|s| self.earliest_price_by_symbol.get(s))
            .or_else(|| ticker_upper.and_then(|t| self.earliest_price_by_symbol.get(t)))
            .copied();
        let earliest_13f = earliest_13f_override
            .or_else(|| cusip_upper.and_then(|c| self.earliest_13f_by_cusip.get(c).copied()));
        let latest_13f = latest_13f_override
            .or_else(|| cusip_upper.and_then(|c| self.latest_13f_by_cusip.get(c).copied()))
            .or_else(|| earliest_13f.and(self.latest_global_13f_period))
            .or(self.latest_global_13f_period);

        detect_ipo_status(&IpoDetectionInput {
            today,
            filings,
            market_first_trade_date: market_first,
            earliest_daily_price_date: earliest_price,
            latest_13f_period: latest_13f,
            earliest_13f_period: earliest_13f,
            prior_13f_quarters_synced: self.prior_13f_quarters_synced,
            new_specialist_count: new_spec,
            continuing_specialist_count: cont_spec,
            dilution_1y_pct,
        })
    }

    pub(crate) fn resolve_for_asset(
        &self,
        store: &Store,
        asset: &Asset,
        filings_override: Option<&[SecFiling]>,
        ownership: Option<&TickerFundOwnershipSummary>,
        dilution_1y_pct: Option<Decimal>,
        today: NaiveDate,
    ) -> Result<Option<IpoStatus>, ApiError> {
        let owned;
        let filings = match filings_override {
            Some(s) => s,
            None => {
                owned = store.list_sec_filings(asset.id(), None, Some(200))?;
                &owned
            }
        };
        let ticker_up = asset.ticker().as_str().trim().to_ascii_uppercase();
        let sym_up = asset.market_symbol().trim().to_ascii_uppercase();

        let (mut latest_13f, mut earliest_13f, mut new_s, mut cont_s, mut first_cusip) =
            (None, None, 0, 0, None);
        if let Some(own) = ownership {
            latest_13f = own.rows.iter().map(|r| r.period_of_report).max();
            for r in &own.rows {
                let c_up = r.cusip.to_ascii_uppercase();
                if first_cusip.is_none() {
                    first_cusip = Some(c_up.clone());
                }
                if let Some(&ep) = self.earliest_13f_by_cusip.get(&c_up) {
                    earliest_13f = Some(earliest_13f.map_or(ep, |cur: NaiveDate| cur.min(ep)));
                }
                if r.fund_category == FundCategory::BiotechSpecialist
                    && r.put_call == PutCall::Equity
                    && r.shares > Decimal::ZERO
                {
                    match r.action {
                        FundPositionAction::New => new_s += 1,
                        FundPositionAction::Added
                        | FundPositionAction::Unchanged
                        | FundPositionAction::Trimmed => {
                            cont_s += 1;
                        }
                        FundPositionAction::Exited => {}
                    }
                }
            }
        }
        let quote_first = store
            .get_cached_quote(asset.market_symbol())?
            .and_then(|q| q.first_trade_date);
        Ok(self.detect_from_keys(
            filings,
            Some(&sym_up),
            Some(&ticker_up),
            first_cusip.as_deref(),
            quote_first,
            latest_13f,
            earliest_13f,
            new_s,
            cont_s,
            dilution_1y_pct,
            today,
        ))
    }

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
        let cusip_up = row.cusip.to_ascii_uppercase();
        let ticker_up = opt_trimmed(row.ticker.as_deref()).map(|t| t.to_ascii_uppercase());
        Ok(self.detect_from_keys(
            &filings,
            None,
            ticker_up.as_deref(),
            Some(&cusip_up),
            None,
            None,
            None,
            specialist_new_count,
            specialist_continuing_count,
            None,
            today,
        ))
    }

    pub(crate) fn build_lookup_for_consensus(
        &self,
        store: &Store,
        rows: &[SmartMoneyConsensusRow],
        specialist_fund_ids: &HashSet<TrackedFundId>,
        today: NaiveDate,
    ) -> Result<HashMap<String, IpoStatus>, ApiError> {
        let mut map = HashMap::new();
        for row in rows {
            let (mut spec_new, mut spec_cont) = (0, 0);
            for f in &row.funds {
                if !specialist_fund_ids.contains(&f.fund_id) {
                    continue;
                }
                match f.action {
                    FundPositionAction::New => spec_new += 1,
                    FundPositionAction::Added
                    | FundPositionAction::Unchanged
                    | FundPositionAction::Trimmed => {
                        spec_cont += 1;
                    }
                    FundPositionAction::Exited => {}
                }
            }
            if let Some(status) =
                self.resolve_for_consensus_row(store, row, spec_new, spec_cont, today)?
            {
                map.insert(row.cusip.to_ascii_uppercase(), status.clone());
                if let Some(tu) = opt_trimmed(row.ticker.as_deref()).map(|t| t.to_ascii_uppercase())
                {
                    map.insert(tu, status);
                }
            }
        }
        Ok(map)
    }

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
        let ticker_up = opt_trimmed(ticker).map(|t| t.to_ascii_uppercase());
        let cusip_up = opt_trimmed(cusip).map(|c| c.to_ascii_uppercase());
        Ok(self.detect_from_keys(
            &filings,
            None,
            ticker_up.as_deref(),
            cusip_up.as_deref(),
            None,
            None,
            None,
            0,
            0,
            None,
            today,
        ))
    }
}

pub(crate) async fn enrich_unverified_ipo_dates_from_market<P: MarketDataProvider>(
    candidates: Vec<(String, Option<String>)>,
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
        if ticker.is_empty()
            || existing_cache
                .get(&ticker)
                .is_some_and(|c| c.checked_at >= stale_cutoff)
        {
            continue;
        }
        fetched += 1;
        let probe = Asset::new(
            Ticker::new(&ticker),
            ticker.clone(),
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        if let Ok(q) = provider.quote_summary(&probe).await
            && let Some(first_trade_date) = q.first_trade_date
        {
            results.push(CachedIssuerIpo {
                lookup_key: ticker.clone(),
                ticker: Some(ticker),
                cusip,
                first_trade_date: Some(first_trade_date),
                source: "market_first_trade".into(),
                checked_at: now,
            });
        }
    }
    results
}
