use std::collections::{BTreeMap, HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::filings::resolve_sec_user_agent;
use super::ticker_resolution::NameTickerLookup;
use super::{ApiError, AppState, opt_trimmed, require_asset, require_row};
use crate::app::poller::dispatch_instant_alerts;
use crate::app::storage::Store;
use crate::domain::funds::{
    CusipTickerMapping, Fund13fFiling, Fund13fHolding, FundCategory, FundQuarterSummary,
    FundSearchHit, SmartMoneyConsensusRow, TickerFundOwnershipSummary, TrackedFund,
    normalize_cusip, normalize_exchange_override, normalize_ticker_override,
};
use crate::domain::research::normalize_sec_cik;
use crate::engine::alerts::{evaluate_fund_13f_alert, policy_map};
use crate::engine::funds::{
    FundLatestQuarter, compute_asset_fund_counts, compute_fund_quarter_diff,
    compute_smart_money_consensus, compute_ticker_fund_ownership,
    resolve_effective_quarter_holdings,
};
use crate::ids::{AssetId, TrackedFundId};
use crate::market_data::MarketDataProvider;

const KEY_OPENFIGI_API_KEY: &str = "openfigi_api_key";
const ENV_OPENFIGI_API_KEY: &str = "TOME_OPENFIGI_API_KEY";

pub(crate) fn resolve_openfigi_api_key(store: &Store) -> Result<Option<String>, ApiError> {
    if let Ok(env_val) = std::env::var(ENV_OPENFIGI_API_KEY)
        && let Some(t) = opt_trimmed(Some(&env_val))
    {
        return Ok(Some(t));
    }
    Ok(store
        .get_setting(KEY_OPENFIGI_API_KEY)?
        .and_then(|v| opt_trimmed(Some(&v))))
}

pub(crate) struct ComputedFundLatest {
    pub fund: TrackedFund,
    pub summary: FundQuarterSummary,
}

type PeriodBatch = (NaiveDate, Vec<Fund13fFiling>);

fn split_fund_latest_two(filings: &[Fund13fFiling]) -> Option<(PeriodBatch, Option<PeriodBatch>)> {
    let mut by_period: BTreeMap<NaiveDate, Vec<Fund13fFiling>> = BTreeMap::new();
    for f in filings {
        by_period
            .entry(f.period_of_report)
            .or_default()
            .push(f.clone());
    }
    let mut desc: Vec<PeriodBatch> = by_period.into_iter().rev().collect();
    if desc.is_empty() {
        return None;
    }
    let cur = desc.remove(0);
    let prior = (!desc.is_empty()).then(|| desc.remove(0));
    Some((cur, prior))
}

fn diff_latest_pair(
    cur: &PeriodBatch,
    prior: Option<&PeriodBatch>,
    holdings_map: &HashMap<crate::ids::FundFilingId, Vec<Fund13fHolding>>,
    cusip_map: &HashMap<String, CusipTickerMapping>,
    ticker_to_asset: &HashMap<String, AssetId>,
) -> Option<FundQuarterSummary> {
    let pairs = |(period, list): &PeriodBatch| {
        let refs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = list
            .iter()
            .map(|f| (f, holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[])))
            .collect();
        resolve_effective_quarter_holdings(&refs).map(|(fdate, h)| (*period, fdate, h))
    };
    let (cur_period, filing_date, cur_h) = pairs(cur)?;
    let (prior_period, prior_h) = match prior.and_then(pairs) {
        Some((pp, _, h)) => (Some(pp), Some(h)),
        None => (None, None),
    };
    Some(compute_fund_quarter_diff(
        cur_period,
        filing_date,
        &cur_h,
        prior_period,
        prior_h.as_deref(),
        cusip_map,
        ticker_to_asset,
    ))
}

pub(crate) fn load_latest_fund_quarters(
    store: &Store,
) -> Result<(Vec<TrackedFund>, Vec<ComputedFundLatest>), ApiError> {
    let funds = store.list_tracked_funds()?;
    let all_filings = store.list_all_fund_13f_filings()?;
    if all_filings.is_empty() {
        return Ok((funds, Vec::new()));
    }
    let mut filings_by_fund: HashMap<TrackedFundId, Vec<Fund13fFiling>> = HashMap::new();
    for f in all_filings {
        filings_by_fund.entry(f.fund_id).or_default().push(f);
    }

    let mut needed_ids = Vec::new();
    let mut selected: HashMap<TrackedFundId, (PeriodBatch, Option<PeriodBatch>)> = HashMap::new();
    for fund in &funds {
        if !fund.enabled {
            continue;
        }
        if let Some(list) = filings_by_fund.get(&fund.id)
            && let Some((cur, prior)) = split_fund_latest_two(list)
        {
            needed_ids.extend(cur.1.iter().map(|f| f.id));
            if let Some(ref p) = prior {
                needed_ids.extend(p.1.iter().map(|f| f.id));
            }
            selected.insert(fund.id, (cur, prior));
        }
    }
    if needed_ids.is_empty() {
        return Ok((funds, Vec::new()));
    }

    let holdings_map = store.list_fund_13f_holdings_for_filings(&needed_ids)?;
    let cusip_map = store.list_all_cusip_mappings()?;
    let ticker_to_asset = build_ticker_to_asset_map(store)?;
    let mut computed = Vec::new();
    for fund in &funds {
        if let Some((cur, prior)) = selected.get(&fund.id)
            && let Some(summary) = diff_latest_pair(
                cur,
                prior.as_ref(),
                &holdings_map,
                &cusip_map,
                &ticker_to_asset,
            )
        {
            computed.push(ComputedFundLatest {
                fund: fund.clone(),
                summary,
            });
        }
    }
    Ok((funds, computed))
}

pub(super) fn compute_matrix_fund_counts(
    store: &Store,
    assets: &[(AssetId, String)],
) -> Result<HashMap<AssetId, (usize, usize)>, ApiError> {
    let (_, latest) = load_latest_fund_quarters(store)?;
    let refs: Vec<FundLatestQuarter<'_>> = latest
        .iter()
        .map(|i| FundLatestQuarter {
            fund: &i.fund,
            summary: &i.summary,
        })
        .collect();
    Ok(compute_asset_fund_counts(assets, &refs))
}

fn is_us_asset_exchange(exchange: &str) -> bool {
    matches!(
        exchange.trim().to_ascii_uppercase().as_str(),
        "NASDAQ" | "NYSE" | "AMEX" | "NYSE ARCA" | "BATS" | "US"
    )
}

fn build_ticker_to_asset_map(store: &Store) -> Result<HashMap<String, AssetId>, ApiError> {
    let mut assets = store.list_assets()?;
    assets.sort_by(|a, b| {
        (!is_us_asset_exchange(a.exchange()))
            .cmp(&!is_us_asset_exchange(b.exchange()))
            .then_with(|| a.id().cmp(&b.id()))
    });
    let mut map = HashMap::with_capacity(assets.len());
    for a in assets {
        map.entry(a.ticker().as_str().to_ascii_uppercase())
            .or_insert_with(|| a.id());
    }
    Ok(map)
}

#[derive(Serialize)]
pub(super) struct TrackedFundSummary {
    #[serde(flatten)]
    fund: TrackedFund,
    filing_count: usize,
    quarter_count: usize,
    latest_period: Option<NaiveDate>,
    latest_filing_date: Option<NaiveDate>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    latest_total_value_usd: Option<Decimal>,
    latest_position_count: usize,
    latest_new_count: usize,
    latest_added_count: usize,
    latest_trimmed_count: usize,
    latest_exited_count: usize,
    last_synced_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
pub(super) struct CreateFundRequest {
    cik: String,
    name: String,
    short_name: Option<String>,
    category: Option<FundCategory>,
    enabled: Option<bool>,
}

#[derive(Deserialize)]
pub(super) struct UpdateFundRequest {
    name: Option<String>,
    short_name: Option<String>,
    category: Option<FundCategory>,
    enabled: Option<bool>,
}

#[derive(Deserialize)]
pub(super) struct SearchFundsQuery {
    q: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct SyncFundQuery {
    quarters: Option<usize>,
}

#[derive(Serialize)]
pub(crate) struct FundSyncResponse {
    pub(crate) fund_id: TrackedFundId,
    pub(crate) cik: String,
    pub(crate) filings_synced: usize,
    pub(crate) quarters_synced: usize,
    pub(crate) holdings_saved: usize,
    pub(crate) cusips_resolved: usize,
    pub(crate) unmapped_cusips: usize,
    pub(crate) cusip_warning: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct FundHoldingsQuery {
    period: Option<String>,
}

#[derive(Serialize)]
pub(super) struct FundHoldingsResponse {
    fund: TrackedFund,
    available_periods: Vec<NaiveDate>,
    summary: Option<FundQuarterSummary>,
}

#[derive(Deserialize)]
pub(super) struct FundActivityQuery {
    quarters: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct FundActivityResponse {
    fund: TrackedFund,
    available_periods: Vec<NaiveDate>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    top10_weight_pct: Option<Decimal>,
    quarters: Vec<FundQuarterSummary>,
}

#[derive(Deserialize)]
pub(super) struct ConsensusQuery {
    equity_only: Option<bool>,
}

#[derive(Serialize)]
pub(super) struct SmartMoneyConsensusResponse {
    synced_funds_count: usize,
    total_enabled_funds: usize,
    rows: Vec<SmartMoneyConsensusRow>,
}

#[derive(Deserialize)]
pub(super) struct PutCusipMappingRequest {
    ticker: Option<String>,
    exchange: Option<String>,
    name: Option<String>,
}

pub(super) async fn list_funds<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<TrackedFundSummary>>, ApiError> {
    let store = state.lock_store()?;
    let funds = store.list_tracked_funds()?;
    let mut by_fund: HashMap<TrackedFundId, Vec<Fund13fFiling>> = HashMap::new();
    for f in store.list_all_fund_13f_filings()? {
        by_fund.entry(f.fund_id).or_default().push(f);
    }

    let mut needed_ids = Vec::new();
    let mut latest_pair: HashMap<TrackedFundId, (PeriodBatch, Option<PeriodBatch>)> =
        HashMap::new();
    for fund in &funds {
        if let Some(list) = by_fund.get(&fund.id)
            && let Some((cur, prior)) = split_fund_latest_two(list)
        {
            needed_ids.extend(cur.1.iter().map(|f| f.id));
            if let Some(ref p) = prior {
                needed_ids.extend(p.1.iter().map(|f| f.id));
            }
            latest_pair.insert(fund.id, (cur, prior));
        }
    }
    let holdings_map = store.list_fund_13f_holdings_for_filings(&needed_ids)?;
    let (empty_cusip, empty_ticker) = (HashMap::new(), HashMap::new());

    let out = funds
        .into_iter()
        .map(|fund| {
            let filings = by_fund.get(&fund.id);
            let filing_count = filings.map_or(0, Vec::len);
            let quarter_count = filings
                .map(|l| {
                    l.iter()
                        .map(|f| f.period_of_report)
                        .collect::<HashSet<_>>()
                        .len()
                })
                .unwrap_or(0);
            let last_synced_at = filings.and_then(|l| l.iter().map(|f| f.synced_at).max());
            let diff = latest_pair.get(&fund.id).and_then(|(c, p)| {
                diff_latest_pair(c, p.as_ref(), &holdings_map, &empty_cusip, &empty_ticker)
            });
            TrackedFundSummary {
                fund,
                filing_count,
                quarter_count,
                latest_period: diff.as_ref().map(|d| d.period_of_report),
                latest_filing_date: diff.as_ref().map(|d| d.filing_date),
                latest_total_value_usd: diff.as_ref().map(|d| d.total_value_usd),
                latest_position_count: diff.as_ref().map_or(0, |d| d.total_positions),
                latest_new_count: diff.as_ref().map_or(0, |d| d.new_count),
                latest_added_count: diff.as_ref().map_or(0, |d| d.added_count),
                latest_trimmed_count: diff.as_ref().map_or(0, |d| d.trimmed_count),
                latest_exited_count: diff.as_ref().map_or(0, |d| d.exited_count),
                last_synced_at,
            }
        })
        .collect();
    Ok(Json(out))
}

pub(super) async fn create_fund<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreateFundRequest>,
) -> Result<(StatusCode, Json<TrackedFund>), ApiError> {
    let cik = normalize_sec_cik(&req.cik).map_err(ApiError::BadRequest)?;
    let name = opt_trimmed(Some(&req.name))
        .ok_or_else(|| ApiError::BadRequest("fund name cannot be empty".into()))?;
    let short_name = opt_trimmed(req.short_name.as_deref()).unwrap_or_else(|| name.clone());
    let store = state.lock_store()?;
    if store.get_tracked_fund_by_cik(&cik)?.is_some() {
        return Err(ApiError::Conflict(format!(
            "fund with CIK {cik} is already tracked"
        )));
    }
    let fund = TrackedFund {
        id: TrackedFundId::new(),
        cik,
        name,
        short_name,
        category: req.category.unwrap_or_default(),
        enabled: req.enabled.unwrap_or(true),
        created_at: Utc::now(),
    };
    store.create_tracked_fund(&fund)?;
    Ok((StatusCode::CREATED, Json(fund)))
}

pub(super) async fn update_fund<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<TrackedFundId>,
    Json(req): Json<UpdateFundRequest>,
) -> Result<Json<TrackedFund>, ApiError> {
    if req.name.as_deref().is_some_and(|n| n.trim().is_empty()) {
        return Err(ApiError::BadRequest("fund name cannot be empty".into()));
    }
    if req
        .short_name
        .as_deref()
        .is_some_and(|s| s.trim().is_empty())
    {
        return Err(ApiError::BadRequest("short_name cannot be empty".into()));
    }
    let store = state.lock_store()?;
    let updated = store.update_tracked_fund(
        id,
        req.name.as_deref(),
        req.short_name.as_deref(),
        req.category,
        req.enabled,
    )?;
    Ok(Json(require_row(updated, "tracked fund", id)?))
}

pub(super) async fn delete_fund<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<TrackedFundId>,
) -> Result<StatusCode, ApiError> {
    if state.is_fund_sync_in_flight(id)? {
        return Err(ApiError::Conflict(
            "cannot delete fund while 13F sync is in progress".into(),
        ));
    }
    let store = state.lock_store()?;
    super::deleted_or_404(store.delete_tracked_fund(id)?, "tracked fund", id)
}

pub(super) async fn search_funds<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<SearchFundsQuery>,
) -> Result<Json<Vec<FundSearchHit>>, ApiError> {
    let q = query.q.as_deref().unwrap_or("").trim().to_string();
    if q.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let digits = if q.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("cik")) {
        q[3..].trim()
    } else {
        q.as_str()
    };
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        normalize_sec_cik(digits).map_err(ApiError::BadRequest)?;
    }
    let ua = state.with_store(resolve_sec_user_agent)?;
    Ok(Json(
        state
            .research
            .institutional_holdings
            .search_managers(&q, &ua)
            .await?,
    ))
}

pub(super) async fn sync_fund<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<TrackedFundId>,
    Query(query): Query<SyncFundQuery>,
) -> Result<Json<FundSyncResponse>, ApiError> {
    let max_quarters = query.quarters.unwrap_or(4).clamp(1, 8);
    Ok(Json(sync_fund_inner(&state, id, max_quarters).await?))
}

pub(crate) async fn sync_fund_inner<P: MarketDataProvider>(
    state: &AppState<P>,
    id: TrackedFundId,
    max_quarters: usize,
) -> Result<FundSyncResponse, ApiError> {
    let _guard = state.try_begin_fund_sync(id)?;
    let max_quarters = max_quarters.clamp(1, 8);

    let (
        fund,
        ua,
        openfigi_key,
        existing_cusip_map,
        known_accessions,
        prev_max_period,
        cached_cusips,
    ) = state.with_store(|store| {
        let fund = require_row(store.get_tracked_fund(id)?, "tracked fund", id)?;
        let ua = resolve_sec_user_agent(store)?;
        let openfigi_key = resolve_openfigi_api_key(store)?;
        let cusip_map = store.list_all_cusip_mappings()?;
        let existing_filings = store.list_fund_13f_filings(id)?;
        let prev_max = existing_filings.iter().map(|f| f.period_of_report).max();
        let known: HashSet<String> = existing_filings
            .iter()
            .map(|f| f.accession_number.clone())
            .collect();
        let existing_ids: Vec<_> = existing_filings.iter().map(|f| f.id).collect();
        let mut cached_cusips: HashMap<String, Decimal> = HashMap::new();
        for rows in store
            .list_fund_13f_holdings_for_filings(&existing_ids)?
            .into_values()
        {
            for h in rows {
                cached_cusips
                    .entry(h.cusip)
                    .and_modify(|v| *v = (*v).max(h.value_usd))
                    .or_insert(h.value_usd);
            }
        }
        Ok((
            fund,
            ua,
            openfigi_key,
            cusip_map,
            known,
            prev_max,
            cached_cusips,
        ))
    })?;

    let fetched = state
        .research
        .institutional_holdings
        .fetch_13f_filings(&fund.cik, max_quarters, &known_accessions, &ua)
        .await?;

    let mut cusip_max: HashMap<String, Decimal> = cached_cusips
        .iter()
        .filter(|(c, _)| !existing_cusip_map.contains_key(c.as_str()))
        .map(|(c, v)| (c.clone(), *v))
        .collect();
    let mut all_cusips: HashSet<String> = cached_cusips.keys().cloned().collect();
    let mut holdings_saved = 0usize;
    let mut quarters = HashSet::new();
    for f in &fetched {
        quarters.insert(f.period_of_report);
        holdings_saved += f.holdings.len();
        for h in &f.holdings {
            let norm = normalize_cusip(&h.cusip).unwrap_or_else(|_| h.cusip.clone());
            all_cusips.insert(norm.clone());
            if !existing_cusip_map.contains_key(&norm) {
                cusip_max
                    .entry(norm)
                    .and_modify(|v| *v = (*v).max(h.value_usd))
                    .or_insert(h.value_usd);
            }
        }
    }
    let mut uncached: Vec<(String, Decimal)> = cusip_max.into_iter().collect();
    uncached.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let to_resolve: Vec<String> = uncached.into_iter().map(|(c, _)| c).collect();

    let (resolved, cusip_warning) = if to_resolve.is_empty() {
        (Vec::new(), None)
    } else {
        match state
            .research
            .institutional_holdings
            .resolve_cusips(&to_resolve, openfigi_key.as_deref())
            .await
        {
            Ok(m) => {
                let warn = (m.len() < to_resolve.len()).then(|| {
                    format!(
                        "OpenFIGI processed {} of {} uncached CUSIPs (batch/rate limit reached; sync again or add a free OpenFIGI API key for remaining CUSIPs)",
                        m.len(),
                        to_resolve.len()
                    )
                });
                (m, warn)
            }
            Err(err) => (
                Vec::new(),
                Some(format!(
                    "13F filings synced, but OpenFIGI CUSIP mapping skipped: {err}"
                )),
            ),
        }
    };
    let cusips_resolved = resolved.iter().filter(|m| m.ticker.is_some()).count();
    let was_first = known_accessions.is_empty();

    let (filings_synced, unmapped_cusips, new_alerts, enabled_channels) = {
        let store = state.lock_store()?;
        let refreshed = require_row(store.get_tracked_fund(fund.id)?, "tracked fund", fund.id)?;
        if !resolved.is_empty() {
            store.upsert_cusip_mappings(&resolved, true)?;
        }
        let updated_cusips = store.list_all_cusip_mappings()?;
        let ticker_to_asset = build_ticker_to_asset_map(&store)?;
        let saved = if fetched.is_empty() {
            0
        } else {
            store.save_fund_13f_filings(
                refreshed.id,
                &fetched,
                &updated_cusips,
                &ticker_to_asset,
            )?
        };
        if !fetched.is_empty() || !resolved.is_empty() {
            store.relink_fund_holding_assets()?;
        }

        let mut new_alerts = Vec::new();
        let mut channels = Vec::new();
        if !was_first && saved > 0 && refreshed.enabled {
            let policies = policy_map(&store.list_alert_policies()?);
            let now = Utc::now();
            let cands: Vec<_> = store
                .list_fund_13f_filings(refreshed.id)?
                .into_iter()
                .filter(|f| !known_accessions.contains(&f.accession_number))
                .filter(|f| prev_max_period.is_none_or(|m| f.period_of_report >= m))
                .filter_map(|f| evaluate_fund_13f_alert(&refreshed, &f, &policies, now))
                .collect();
            new_alerts = store.insert_alerts_deduped(&cands)?;
            if !new_alerts.is_empty() {
                channels = store
                    .list_notification_channels()?
                    .into_iter()
                    .filter(|c| c.enabled)
                    .collect();
            }
        }
        let unmapped = all_cusips
            .iter()
            .filter(|c| {
                updated_cusips
                    .get(c.as_str())
                    .and_then(|m| m.ticker.as_ref())
                    .is_none()
            })
            .count();
        (saved, unmapped, new_alerts, channels)
    };

    if !new_alerts.is_empty() && !enabled_channels.is_empty() {
        let _ = dispatch_instant_alerts(
            state.store_arc(),
            state.notifier(),
            &new_alerts,
            &enabled_channels,
        )
        .await;
    }

    Ok(FundSyncResponse {
        fund_id: fund.id,
        cik: fund.cik,
        filings_synced,
        quarters_synced: quarters.len(),
        holdings_saved,
        cusips_resolved,
        unmapped_cusips,
        cusip_warning,
    })
}

pub(super) async fn get_fund_holdings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<TrackedFundId>,
    Query(query): Query<FundHoldingsQuery>,
) -> Result<Json<FundHoldingsResponse>, ApiError> {
    let requested_period = opt_trimmed(query.period.as_deref())
        .map(|raw| {
            NaiveDate::parse_from_str(&raw, "%Y-%m-%d").map_err(|_| {
                ApiError::BadRequest(format!("invalid period '{raw}': expected YYYY-MM-DD"))
            })
        })
        .transpose()?;

    let store = state.lock_store()?;
    let fund = require_row(store.get_tracked_fund(id)?, "tracked fund", id)?;
    let mut by_period: BTreeMap<NaiveDate, Vec<Fund13fFiling>> = BTreeMap::new();
    for f in store.list_fund_13f_filings(id)? {
        by_period.entry(f.period_of_report).or_default().push(f);
    }
    let available_periods: Vec<NaiveDate> = by_period.keys().rev().copied().collect();
    if available_periods.is_empty() {
        if let Some(p) = requested_period {
            return Err(ApiError::NotFound(format!(
                "no 13F filing cached for period {p}"
            )));
        }
        return Ok(Json(FundHoldingsResponse {
            fund,
            available_periods,
            summary: None,
        }));
    }

    let selected = match requested_period {
        Some(p) if by_period.contains_key(&p) => p,
        Some(p) => {
            return Err(ApiError::NotFound(format!(
                "no 13F filing cached for period {p}"
            )));
        }
        None => available_periods[0],
    };
    let prior_period = available_periods.iter().copied().find(|p| *p < selected);
    let mut filing_ids: Vec<_> = by_period[&selected].iter().map(|f| f.id).collect();
    if let Some(pp) = prior_period {
        filing_ids.extend(by_period[&pp].iter().map(|f| f.id));
    }

    let holdings_map = store.list_fund_13f_holdings_for_filings(&filing_ids)?;
    let cusip_map = store.list_all_cusip_mappings()?;
    let ticker_to_asset = build_ticker_to_asset_map(&store)?;
    let cur = (selected, by_period[&selected].clone());
    let prior = prior_period.map(|pp| (pp, by_period[&pp].clone()));
    let Some(mut summary) = diff_latest_pair(
        &cur,
        prior.as_ref(),
        &holdings_map,
        &cusip_map,
        &ticker_to_asset,
    ) else {
        return Ok(Json(FundHoldingsResponse {
            fund,
            available_periods,
            summary: None,
        }));
    };
    if let Ok(lookup) = NameTickerLookup::from_store(&store) {
        enrich_quarter_summary_tickers(&mut summary, &cusip_map, &lookup, &ticker_to_asset);
    }
    Ok(Json(FundHoldingsResponse {
        fund,
        available_periods,
        summary: Some(summary),
    }))
}

fn enrich_quarter_summary_tickers(
    summary: &mut FundQuarterSummary,
    cusip_map: &HashMap<String, CusipTickerMapping>,
    lookup: &NameTickerLookup,
    ticker_to_asset: &HashMap<String, AssetId>,
) {
    for h in &mut summary.holdings {
        if h.ticker.is_some()
            || cusip_map
                .get(&h.cusip.to_ascii_uppercase())
                .is_some_and(|m| m.source == "manual" && m.ticker.is_none())
        {
            continue;
        }
        if let Some(resolved) = lookup.resolve(Some(&h.cusip), &h.issuer_name) {
            if h.asset_id.is_none() {
                h.asset_id = ticker_to_asset.get(&resolved).copied();
            }
            h.ticker = Some(resolved);
        }
    }
}

pub(super) async fn get_fund_activity<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<TrackedFundId>,
    Query(query): Query<FundActivityQuery>,
) -> Result<Json<FundActivityResponse>, ApiError> {
    let max_quarters = query.quarters.unwrap_or(4).clamp(1, 8);
    let store = state.lock_store()?;
    let fund = require_row(store.get_tracked_fund(id)?, "tracked fund", id)?;
    let mut by_period: BTreeMap<NaiveDate, Vec<Fund13fFiling>> = BTreeMap::new();
    for f in store.list_fund_13f_filings(id)? {
        by_period.entry(f.period_of_report).or_default().push(f);
    }
    let available_periods: Vec<NaiveDate> = by_period.keys().rev().copied().collect();
    if available_periods.is_empty() {
        return Ok(Json(FundActivityResponse {
            fund,
            available_periods,
            top10_weight_pct: None,
            quarters: Vec::new(),
        }));
    }

    let needed_periods: Vec<NaiveDate> = available_periods
        .iter()
        .take(max_quarters + 1)
        .copied()
        .collect();
    let mut filing_ids = Vec::new();
    for p in &needed_periods {
        filing_ids.extend(by_period[p].iter().map(|f| f.id));
    }
    let holdings_map = store.list_fund_13f_holdings_for_filings(&filing_ids)?;
    let cusip_map = store.list_all_cusip_mappings()?;
    let ticker_to_asset = build_ticker_to_asset_map(&store)?;
    let lookup = NameTickerLookup::from_store(&store).ok();

    let mut effective_by_period = Vec::new();
    for p in &needed_periods {
        let pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = by_period[p]
            .iter()
            .map(|f| (f, holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[])))
            .collect();
        if let Some((fdate, eff)) = resolve_effective_quarter_holdings(&pairs) {
            effective_by_period.push((*p, fdate, eff));
        }
    }

    let mut quarters = Vec::with_capacity(max_quarters.min(effective_by_period.len()));
    for idx in 0..max_quarters.min(effective_by_period.len()) {
        let (cur_p, fdate, ref cur_eff) = effective_by_period[idx];
        let (prior_p, prior_eff) = match effective_by_period.get(idx + 1) {
            Some((pp, _, prev)) => (Some(*pp), Some(prev.as_slice())),
            None => (None, None),
        };
        let mut summary = compute_fund_quarter_diff(
            cur_p,
            fdate,
            cur_eff,
            prior_p,
            prior_eff,
            &cusip_map,
            &ticker_to_asset,
        );
        if let Some(ref lkp) = lookup {
            enrich_quarter_summary_tickers(&mut summary, &cusip_map, lkp, &ticker_to_asset);
        }
        quarters.push(summary);
    }

    let top10_weight_pct = quarters.first().and_then(|q| {
        let mut w: Vec<Decimal> = q
            .holdings
            .iter()
            .filter(|h| h.action != crate::domain::funds::FundPositionAction::Exited)
            .map(|h| h.portfolio_weight_pct)
            .collect();
        if w.is_empty() {
            return None;
        }
        w.sort_by(|a, b| b.cmp(a));
        Some(w.into_iter().take(10).sum::<Decimal>().round_dp(2))
    });
    Ok(Json(FundActivityResponse {
        fund,
        available_periods,
        top10_weight_pct,
        quarters,
    }))
}

pub(super) async fn get_funds_consensus<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<ConsensusQuery>,
) -> Result<Json<SmartMoneyConsensusResponse>, ApiError> {
    let equity_only = query.equity_only.unwrap_or(true);
    let store = state.lock_store()?;
    let (funds, latest) = load_latest_fund_quarters(&store)?;
    let total_enabled_funds = funds.iter().filter(|f| f.enabled).count();
    let synced_funds_count = latest.len();
    let refs: Vec<FundLatestQuarter<'_>> = latest
        .iter()
        .map(|i| FundLatestQuarter {
            fund: &i.fund,
            summary: &i.summary,
        })
        .collect();
    let mut rows = compute_smart_money_consensus(&refs, equity_only);

    let today = Utc::now().date_naive();
    let ipo_ctx = super::ipo::IpoContext::load(&store)?;
    let spec_ids: HashSet<TrackedFundId> = funds
        .iter()
        .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
        .map(|f| f.id)
        .collect();
    let ipo_map = ipo_ctx.build_lookup_for_consensus(&store, &rows, &spec_ids, today)?;
    for row in &mut rows {
        row.ipo_status = row
            .ticker
            .as_deref()
            .and_then(|t| ipo_map.get(&t.trim().to_ascii_uppercase()).cloned())
            .or_else(|| ipo_map.get(&row.cusip.to_ascii_uppercase()).cloned());
    }
    Ok(Json(SmartMoneyConsensusResponse {
        synced_funds_count,
        total_enabled_funds,
        rows,
    }))
}

pub(super) async fn put_cusip_mapping<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(raw_cusip): Path<String>,
    Json(req): Json<PutCusipMappingRequest>,
) -> Result<Json<CusipTickerMapping>, ApiError> {
    let cusip = normalize_cusip(&raw_cusip).map_err(ApiError::BadRequest)?;
    let ticker = opt_trimmed(req.ticker.as_deref())
        .map(|r| normalize_ticker_override(&r))
        .transpose()
        .map_err(ApiError::BadRequest)?;
    let exchange = opt_trimmed(req.exchange.as_deref())
        .map(|r| normalize_exchange_override(&r))
        .transpose()
        .map_err(ApiError::BadRequest)?;
    let mapping = CusipTickerMapping {
        cusip,
        ticker,
        exchange,
        figi: None,
        name: opt_trimmed(req.name.as_deref()),
        source: "manual".into(),
        updated_at: Utc::now(),
    };
    let store = state.lock_store()?;
    store.upsert_cusip_mappings(std::slice::from_ref(&mapping), false)?;
    store.relink_fund_holding_assets()?;
    Ok(Json(mapping))
}

pub(super) async fn get_asset_fund_ownership<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<TickerFundOwnershipSummary>, ApiError> {
    let store = state.lock_store()?;
    let asset = require_asset(&store, asset_id)?;
    let shares_outstanding = store
        .get_biotech_financials(asset_id)?
        .and_then(|f| f.shares_outstanding);
    let (_, latest) = load_latest_fund_quarters(&store)?;
    let refs: Vec<FundLatestQuarter<'_>> = latest
        .iter()
        .map(|i| FundLatestQuarter {
            fund: &i.fund,
            summary: &i.summary,
        })
        .collect();
    let mut summary = compute_ticker_fund_ownership(
        asset.id(),
        asset.ticker().as_str(),
        shares_outstanding,
        &refs,
    );
    let ipo_ctx = super::ipo::IpoContext::load(&store)?;
    summary.ipo_status = ipo_ctx.resolve_for_asset(
        &store,
        &asset,
        None,
        Some(&summary),
        None,
        Utc::now().date_naive(),
    )?;
    Ok(Json(summary))
}
