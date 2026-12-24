//! REST API handlers for specialist hedge funds, SEC Form 13F-HR syncing,
//! CUSIP-to-ticker overrides, Smart Money Consensus, and per-ticker fund ownership.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::filings::resolve_sec_user_agent;
use super::ticker_resolution::NameTickerLookup;
use super::{ApiError, AppState};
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
    if let Ok(env_val) = std::env::var(ENV_OPENFIGI_API_KEY) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    if let Some(db_val) = store.get_setting(KEY_OPENFIGI_API_KEY)? {
        let trimmed = db_val.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    Ok(None)
}

// ---- Shared Cached-First Bulk Quarter Computation ----

pub(crate) struct ComputedFundLatest {
    pub fund: TrackedFund,
    pub summary: FundQuarterSummary,
}

/// Bulk-loads all enabled tracked funds' latest effective quarters (with QoQ diff against
/// their prior synced quarter) in a handful of SQL queries — zero N+1 queries or network I/O.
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

    type PeriodBatch = (NaiveDate, Vec<Fund13fFiling>);

    // Only load holdings for the latest 2 periods per enabled fund.
    let mut needed_filing_ids = Vec::new();
    let mut selected_by_fund: HashMap<TrackedFundId, (PeriodBatch, Option<PeriodBatch>)> =
        HashMap::new();

    for fund in &funds {
        if !fund.enabled {
            continue;
        }
        let Some(fund_filings) = filings_by_fund.get(&fund.id) else {
            continue;
        };
        let mut by_period: BTreeMap<NaiveDate, Vec<Fund13fFiling>> = BTreeMap::new();
        for f in fund_filings {
            by_period
                .entry(f.period_of_report)
                .or_default()
                .push(f.clone());
        }
        let mut periods_desc: Vec<PeriodBatch> = by_period.into_iter().rev().collect();
        if periods_desc.is_empty() {
            continue;
        }
        let cur_batch = periods_desc.remove(0);
        for f in &cur_batch.1 {
            needed_filing_ids.push(f.id);
        }
        let prior = if !periods_desc.is_empty() {
            let p_batch = periods_desc.remove(0);
            for f in &p_batch.1 {
                needed_filing_ids.push(f.id);
            }
            Some(p_batch)
        } else {
            None
        };
        selected_by_fund.insert(fund.id, (cur_batch, prior));
    }

    if needed_filing_ids.is_empty() {
        return Ok((funds, Vec::new()));
    }

    let holdings_by_filing = store.list_fund_13f_holdings_for_filings(&needed_filing_ids)?;
    let cusip_map = store.list_all_cusip_mappings()?;
    let ticker_to_asset = build_ticker_to_asset_map(store)?;

    let mut computed = Vec::new();
    for fund in &funds {
        let Some(((cur_period, cur_filings), prior_opt)) = selected_by_fund.get(&fund.id) else {
            continue;
        };
        let cur_pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = cur_filings
            .iter()
            .map(|f| {
                let slice = holdings_by_filing
                    .get(&f.id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                (f, slice)
            })
            .collect();
        let Some((filing_date, cur_effective)) = resolve_effective_quarter_holdings(&cur_pairs)
        else {
            continue;
        };

        let (prior_period, prior_effective) = match prior_opt {
            Some((p_period, p_filings)) => {
                let p_pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = p_filings
                    .iter()
                    .map(|f| {
                        let slice = holdings_by_filing
                            .get(&f.id)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        (f, slice)
                    })
                    .collect();
                let resolved = resolve_effective_quarter_holdings(&p_pairs).map(|(_, h)| h);
                (Some(*p_period), resolved)
            }
            None => (None, None),
        };

        let summary = compute_fund_quarter_diff(
            *cur_period,
            filing_date,
            &cur_effective,
            prior_period,
            prior_effective.as_deref(),
            &cusip_map,
            &ticker_to_asset,
        );
        computed.push(ComputedFundLatest {
            fund: fund.clone(),
            summary,
        });
    }

    Ok((funds, computed))
}

pub(super) fn compute_matrix_fund_counts(
    store: &Store,
    assets: &[(AssetId, String)],
) -> Result<HashMap<AssetId, (usize, usize)>, ApiError> {
    let (_funds, latest) = load_latest_fund_quarters(store)?;
    let refs: Vec<FundLatestQuarter<'_>> = latest
        .iter()
        .map(|item| FundLatestQuarter {
            fund: &item.fund,
            summary: &item.summary,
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
    // Deterministic ordering preferring US exchanges so multi-exchange tickers link predictably.
    assets.sort_by(|a, b| {
        let a_us = !is_us_asset_exchange(a.exchange());
        let b_us = !is_us_asset_exchange(b.exchange());
        a_us.cmp(&b_us).then_with(|| a.id().cmp(&b.id()))
    });
    let mut map = HashMap::with_capacity(assets.len());
    for a in assets {
        map.entry(a.ticker().as_str().to_ascii_uppercase())
            .or_insert_with(|| a.id());
    }
    Ok(map)
}

// ---- Request & Response DTOs ----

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

// ---- Handlers ----

pub(super) async fn list_funds<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<TrackedFundSummary>>, ApiError> {
    let store = state.lock_store()?;
    let funds = store.list_tracked_funds()?;
    let all_filings = store.list_all_fund_13f_filings()?;

    let mut by_fund: HashMap<TrackedFundId, Vec<Fund13fFiling>> = HashMap::new();
    for f in all_filings {
        by_fund.entry(f.fund_id).or_default().push(f);
    }

    type PeriodBatch = (NaiveDate, Vec<Fund13fFiling>);
    // Bulk load latest 2 periods' filings per fund for accurate effective position count,
    // total value, and latest-quarter QoQ activity counts (zero N+1 queries).
    let mut needed_filing_ids = Vec::new();
    let mut latest_pair_by_fund: HashMap<TrackedFundId, (PeriodBatch, Option<PeriodBatch>)> =
        HashMap::new();
    for fund in &funds {
        if let Some(list) = by_fund.get(&fund.id) {
            let mut by_period: BTreeMap<NaiveDate, Vec<Fund13fFiling>> = BTreeMap::new();
            for f in list {
                by_period
                    .entry(f.period_of_report)
                    .or_default()
                    .push(f.clone());
            }
            let mut periods_desc: Vec<(NaiveDate, Vec<Fund13fFiling>)> =
                by_period.into_iter().rev().collect();
            if !periods_desc.is_empty() {
                let cur = periods_desc.remove(0);
                for f in &cur.1 {
                    needed_filing_ids.push(f.id);
                }
                let prior = if !periods_desc.is_empty() {
                    let prev = periods_desc.remove(0);
                    for f in &prev.1 {
                        needed_filing_ids.push(f.id);
                    }
                    Some(prev)
                } else {
                    None
                };
                latest_pair_by_fund.insert(fund.id, (cur, prior));
            }
        }
    }
    let holdings_map = store.list_fund_13f_holdings_for_filings(&needed_filing_ids)?;
    let empty_cusip_map = HashMap::new();
    let empty_ticker_map = HashMap::new();

    let mut out = Vec::with_capacity(funds.len());
    for fund in funds {
        let filings = by_fund.get(&fund.id);
        let filing_count = filings.map_or(0, Vec::len);
        let quarter_count = filings
            .map(|list| {
                list.iter()
                    .map(|f| f.period_of_report)
                    .collect::<HashSet<_>>()
                    .len()
            })
            .unwrap_or(0);
        let last_synced_at = filings.and_then(|list| list.iter().map(|f| f.synced_at).max());

        let (
            latest_period,
            latest_filing_date,
            latest_total_value_usd,
            latest_position_count,
            latest_new_count,
            latest_added_count,
            latest_trimmed_count,
            latest_exited_count,
        ) = if let Some(((cur_period, cur_list), prior_opt)) = latest_pair_by_fund.get(&fund.id) {
            let cur_pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = cur_list
                .iter()
                .map(|f| {
                    let slice = holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[]);
                    (f, slice)
                })
                .collect();
            if let Some((filing_date, effective)) = resolve_effective_quarter_holdings(&cur_pairs) {
                let (prior_period, prior_effective) = match prior_opt {
                    Some((p_period, p_list)) => {
                        let p_pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = p_list
                            .iter()
                            .map(|f| {
                                let slice =
                                    holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[]);
                                (f, slice)
                            })
                            .collect();
                        (
                            Some(*p_period),
                            resolve_effective_quarter_holdings(&p_pairs).map(|(_, h)| h),
                        )
                    }
                    None => (None, None),
                };
                let diff = compute_fund_quarter_diff(
                    *cur_period,
                    filing_date,
                    &effective,
                    prior_period,
                    prior_effective.as_deref(),
                    &empty_cusip_map,
                    &empty_ticker_map,
                );
                (
                    Some(*cur_period),
                    Some(filing_date),
                    Some(diff.total_value_usd),
                    diff.total_positions,
                    diff.new_count,
                    diff.added_count,
                    diff.trimmed_count,
                    diff.exited_count,
                )
            } else {
                (None, None, None, 0, 0, 0, 0, 0)
            }
        } else {
            (None, None, None, 0, 0, 0, 0, 0)
        };

        out.push(TrackedFundSummary {
            fund,
            filing_count,
            quarter_count,
            latest_period,
            latest_filing_date,
            latest_total_value_usd,
            latest_position_count,
            latest_new_count,
            latest_added_count,
            latest_trimmed_count,
            latest_exited_count,
            last_synced_at,
        });
    }

    Ok(Json(out))
}

pub(super) async fn create_fund<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreateFundRequest>,
) -> Result<(StatusCode, Json<TrackedFund>), ApiError> {
    let cik = normalize_sec_cik(&req.cik).map_err(ApiError::BadRequest)?;
    let name = req.name.trim();
    if name.is_empty() {
        return Err(ApiError::BadRequest("fund name cannot be empty".into()));
    }
    let short_name = req
        .short_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
        .to_string();

    let store = state.lock_store()?;
    if store.get_tracked_fund_by_cik(&cik)?.is_some() {
        return Err(ApiError::Conflict(format!(
            "fund with CIK {cik} is already tracked"
        )));
    }

    let fund = TrackedFund {
        id: TrackedFundId::new(),
        cik,
        name: name.to_string(),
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
    if let Some(ref name) = req.name
        && name.trim().is_empty()
    {
        return Err(ApiError::BadRequest("fund name cannot be empty".into()));
    }
    if let Some(ref short_name) = req.short_name
        && short_name.trim().is_empty()
    {
        return Err(ApiError::BadRequest("short_name cannot be empty".into()));
    }
    let store = state.lock_store()?;
    let updated = store
        .update_tracked_fund(
            id,
            req.name.as_deref(),
            req.short_name.as_deref(),
            req.category,
            req.enabled,
        )?
        .ok_or_else(|| ApiError::NotFound(format!("tracked fund {id} not found")))?;
    Ok(Json(updated))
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
    if !store.delete_tracked_fund(id)? {
        return Err(ApiError::NotFound(format!("tracked fund {id} not found")));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn search_funds<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<SearchFundsQuery>,
) -> Result<Json<Vec<FundSearchHit>>, ApiError> {
    let q = query.q.as_deref().unwrap_or("").trim().to_string();
    if q.is_empty() {
        return Ok(Json(Vec::new()));
    }
    // Validate direct numeric/CIK queries up front so invalid CIKs return 400 instead of 502.
    let digits_candidate = if q.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("cik")) {
        q[3..].trim()
    } else {
        q.as_str()
    };
    if !digits_candidate.is_empty() && digits_candidate.chars().all(|c| c.is_ascii_digit()) {
        normalize_sec_cik(digits_candidate).map_err(ApiError::BadRequest)?;
    }

    let ua = {
        let store = state.lock_store()?;
        resolve_sec_user_agent(&store)?
    };
    let hits = state
        .research
        .institutional_holdings
        .search_managers(&q, &ua)
        .await?;
    Ok(Json(hits))
}

pub(super) async fn sync_fund<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<TrackedFundId>,
    Query(query): Query<SyncFundQuery>,
) -> Result<Json<FundSyncResponse>, ApiError> {
    let max_quarters = query.quarters.unwrap_or(4).clamp(1, 8);
    let resp = sync_fund_inner(&state, id, max_quarters).await?;
    Ok(Json(resp))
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
    ) = {
        let store = state.lock_store()?;
        let fund = store
            .get_tracked_fund(id)?
            .ok_or_else(|| ApiError::NotFound(format!("tracked fund {id} not found")))?;
        let ua = resolve_sec_user_agent(&store)?;
        let openfigi_key = resolve_openfigi_api_key(&store)?;
        let cusip_map = store.list_all_cusip_mappings()?;
        let existing_filings = store.list_fund_13f_filings(id)?;
        let prev_max_period = existing_filings.iter().map(|f| f.period_of_report).max();
        let known_accessions: HashSet<String> = existing_filings
            .iter()
            .map(|f| f.accession_number.clone())
            .collect();
        let existing_ids: Vec<_> = existing_filings.iter().map(|f| f.id).collect();
        let existing_holdings = store.list_fund_13f_holdings_for_filings(&existing_ids)?;
        let mut cached_cusips: HashMap<String, Decimal> = HashMap::new();
        for rows in existing_holdings.values() {
            for h in rows {
                cached_cusips
                    .entry(h.cusip.clone())
                    .and_modify(|v| {
                        if h.value_usd > *v {
                            *v = h.value_usd;
                        }
                    })
                    .or_insert(h.value_usd);
            }
        }
        (
            fund,
            ua,
            openfigi_key,
            cusip_map,
            known_accessions,
            prev_max_period,
            cached_cusips,
        )
    };

    // Fetch only uncached 13F-HR filings over HTTP without holding SQLite lock.
    let fetched = state
        .research
        .institutional_holdings
        .fetch_13f_filings(&fund.cik, max_quarters, &known_accessions, &ua)
        .await?;

    // Prioritize uncached CUSIPs (from newly fetched + previously cached filings) by descending USD value.
    let mut cusip_max_value: HashMap<String, Decimal> = HashMap::new();
    let mut all_fund_cusips: HashSet<String> = cached_cusips.keys().cloned().collect();
    for (cusip, val) in &cached_cusips {
        if !existing_cusip_map.contains_key(cusip) {
            cusip_max_value.insert(cusip.clone(), *val);
        }
    }

    let mut holdings_saved = 0_usize;
    let mut distinct_quarters = HashSet::new();
    for f in &fetched {
        distinct_quarters.insert(f.period_of_report);
        holdings_saved += f.holdings.len();
        for h in &f.holdings {
            let norm = normalize_cusip(&h.cusip).unwrap_or_else(|_| h.cusip.clone());
            all_fund_cusips.insert(norm.clone());
            if !existing_cusip_map.contains_key(&norm) {
                cusip_max_value
                    .entry(norm)
                    .and_modify(|v| {
                        if h.value_usd > *v {
                            *v = h.value_usd;
                        }
                    })
                    .or_insert(h.value_usd);
            }
        }
    }
    let mut uncached_cusips: Vec<(String, Decimal)> = cusip_max_value.into_iter().collect();
    uncached_cusips.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let cusips_to_resolve: Vec<String> = uncached_cusips.into_iter().map(|(c, _)| c).collect();

    let (resolved_mappings, cusip_warning) = if cusips_to_resolve.is_empty() {
        (Vec::new(), None)
    } else {
        match state
            .research
            .institutional_holdings
            .resolve_cusips(&cusips_to_resolve, openfigi_key.as_deref())
            .await
        {
            Ok(m) => {
                let warn = if m.len() < cusips_to_resolve.len() {
                    Some(format!(
                        "OpenFIGI processed {} of {} uncached CUSIPs (batch/rate limit reached; sync again or add a free OpenFIGI API key for remaining CUSIPs)",
                        m.len(),
                        cusips_to_resolve.len()
                    ))
                } else {
                    None
                };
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

    let cusips_resolved = resolved_mappings
        .iter()
        .filter(|m| m.ticker.is_some())
        .count();

    let was_first_sync = known_accessions.is_empty();
    let (filings_synced, unmapped_cusips, new_alerts, enabled_channels) = {
        let store = state.lock_store()?;
        let Some(refreshed_fund) = store.get_tracked_fund(fund.id)? else {
            return Err(ApiError::NotFound(format!(
                "tracked fund {} not found",
                fund.id
            )));
        };
        if !resolved_mappings.is_empty() {
            store.upsert_cusip_mappings(&resolved_mappings, true)?;
        }
        let updated_cusip_map = store.list_all_cusip_mappings()?;
        let ticker_to_asset = build_ticker_to_asset_map(&store)?;
        let saved = if fetched.is_empty() {
            0
        } else {
            store.save_fund_13f_filings(
                refreshed_fund.id,
                &fetched,
                &updated_cusip_map,
                &ticker_to_asset,
            )?
        };
        if !fetched.is_empty() || !resolved_mappings.is_empty() {
            store.relink_fund_holding_assets()?;
        }

        // Silent first-sync baseline: only emit 13F alerts on subsequent quarter updates
        // (never for historical backfill quarters older than the previously synced max period
        // or when the fund was disabled mid-sync).
        let mut new_alerts = Vec::new();
        let mut channels = Vec::new();
        if !was_first_sync && saved > 0 && refreshed_fund.enabled {
            let policies = policy_map(&store.list_alert_policies()?);
            let now = Utc::now();
            let all_fund_filings = store.list_fund_13f_filings(refreshed_fund.id)?;
            let cands: Vec<_> = all_fund_filings
                .iter()
                .filter(|f| !known_accessions.contains(&f.accession_number))
                .filter(|f| prev_max_period.is_none_or(|max_p| f.period_of_report >= max_p))
                .filter_map(|f| evaluate_fund_13f_alert(&refreshed_fund, f, &policies, now))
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

        let unmapped = all_fund_cusips
            .iter()
            .filter(|c| {
                updated_cusip_map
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
        quarters_synced: distinct_quarters.len(),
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
    let requested_period = match query
        .period
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| {
            ApiError::BadRequest(format!("invalid period '{raw}': expected YYYY-MM-DD"))
        })?),
        None => None,
    };

    let store = state.lock_store()?;
    let fund = store
        .get_tracked_fund(id)?
        .ok_or_else(|| ApiError::NotFound(format!("tracked fund {id} not found")))?;
    let filings = store.list_fund_13f_filings(id)?;

    let mut by_period: BTreeMap<NaiveDate, Vec<Fund13fFiling>> = BTreeMap::new();
    for f in filings {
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

    let selected_period = match requested_period {
        Some(p) if by_period.contains_key(&p) => p,
        Some(p) => {
            return Err(ApiError::NotFound(format!(
                "no 13F filing cached for period {p}"
            )));
        }
        None => available_periods[0],
    };

    let prior_period = available_periods
        .iter()
        .copied()
        .find(|p| *p < selected_period);

    let mut filing_ids = Vec::new();
    if let Some(cur_list) = by_period.get(&selected_period) {
        filing_ids.extend(cur_list.iter().map(|f| f.id));
    }
    if let Some(pp) = prior_period
        && let Some(prev_list) = by_period.get(&pp)
    {
        filing_ids.extend(prev_list.iter().map(|f| f.id));
    }

    let holdings_map = store.list_fund_13f_holdings_for_filings(&filing_ids)?;
    let cusip_map = store.list_all_cusip_mappings()?;
    let ticker_to_asset = build_ticker_to_asset_map(&store)?;

    let cur_list = &by_period[&selected_period];
    let cur_pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = cur_list
        .iter()
        .map(|f| {
            let slice = holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[]);
            (f, slice)
        })
        .collect();
    let Some((filing_date, cur_effective)) = resolve_effective_quarter_holdings(&cur_pairs) else {
        return Ok(Json(FundHoldingsResponse {
            fund,
            available_periods,
            summary: None,
        }));
    };

    let prior_effective = prior_period.and_then(|pp| {
        let prev_list = by_period.get(&pp)?;
        let prev_pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = prev_list
            .iter()
            .map(|f| {
                let slice = holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[]);
                (f, slice)
            })
            .collect();
        resolve_effective_quarter_holdings(&prev_pairs).map(|(_, h)| h)
    });

    let mut summary = compute_fund_quarter_diff(
        selected_period,
        filing_date,
        &cur_effective,
        prior_period,
        prior_effective.as_deref(),
        &cusip_map,
        &ticker_to_asset,
    );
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
        if h.ticker.is_some() {
            continue;
        }
        // Respect explicit manual ticker clears (PUT /api/funds/cusip-map/{cusip} with ticker: null).
        if cusip_map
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
    let fund = store
        .get_tracked_fund(id)?
        .ok_or_else(|| ApiError::NotFound(format!("tracked fund {id} not found")))?;
    let filings = store.list_fund_13f_filings(id)?;

    let mut by_period: BTreeMap<NaiveDate, Vec<Fund13fFiling>> = BTreeMap::new();
    for f in filings {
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

    // Load up to `max_quarters + 1` periods so the oldest displayed quarter can still diff against its predecessor if cached.
    let needed_periods: Vec<NaiveDate> = available_periods
        .iter()
        .take(max_quarters + 1)
        .copied()
        .collect();
    let mut filing_ids = Vec::new();
    for p in &needed_periods {
        if let Some(list) = by_period.get(p) {
            filing_ids.extend(list.iter().map(|f| f.id));
        }
    }

    let holdings_map = store.list_fund_13f_holdings_for_filings(&filing_ids)?;
    let cusip_map = store.list_all_cusip_mappings()?;
    let ticker_to_asset = build_ticker_to_asset_map(&store)?;
    let lookup = NameTickerLookup::from_store(&store).ok();

    let mut effective_by_period: Vec<(NaiveDate, NaiveDate, Vec<Fund13fHolding>)> = Vec::new();
    for p in &needed_periods {
        if let Some(list) = by_period.get(p) {
            let pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = list
                .iter()
                .map(|f| {
                    let slice = holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[]);
                    (f, slice)
                })
                .collect();
            if let Some((filing_date, effective)) = resolve_effective_quarter_holdings(&pairs) {
                effective_by_period.push((*p, filing_date, effective));
            }
        }
    }

    let mut quarters = Vec::with_capacity(max_quarters.min(effective_by_period.len()));
    for idx in 0..max_quarters.min(effective_by_period.len()) {
        let (cur_period, filing_date, ref cur_effective) = effective_by_period[idx];
        let (prior_period, prior_effective) = match effective_by_period.get(idx + 1) {
            Some((pp, _, prev_h)) => (Some(*pp), Some(prev_h.as_slice())),
            None => (None, None),
        };
        let mut summary = compute_fund_quarter_diff(
            cur_period,
            filing_date,
            cur_effective,
            prior_period,
            prior_effective,
            &cusip_map,
            &ticker_to_asset,
        );
        if let Some(ref lkp) = lookup {
            enrich_quarter_summary_tickers(&mut summary, &cusip_map, lkp, &ticker_to_asset);
        }
        quarters.push(summary);
    }

    let top10_weight_pct = quarters.first().and_then(|q| {
        let mut weights: Vec<Decimal> = q
            .holdings
            .iter()
            .filter(|h| h.action != crate::domain::funds::FundPositionAction::Exited)
            .map(|h| h.portfolio_weight_pct)
            .collect();
        if weights.is_empty() {
            return None;
        }
        weights.sort_by(|a, b| b.cmp(a));
        Some(weights.into_iter().take(10).sum::<Decimal>().round_dp(2))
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
        .map(|item| FundLatestQuarter {
            fund: &item.fund,
            summary: &item.summary,
        })
        .collect();
    let mut rows = compute_smart_money_consensus(&refs, equity_only);

    let today = Utc::now().date_naive();
    let ipo_ctx = super::ipo::IpoContext::load(&store)?;
    let spec_fund_ids: std::collections::HashSet<TrackedFundId> = funds
        .iter()
        .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
        .map(|f| f.id)
        .collect();
    let ipo_map = ipo_ctx.build_lookup_for_consensus(&store, &rows, &spec_fund_ids, today)?;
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
    let ticker = match req
        .ticker
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(normalize_ticker_override(raw).map_err(ApiError::BadRequest)?),
        None => None,
    };
    let exchange = match req
        .exchange
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(normalize_exchange_override(raw).map_err(ApiError::BadRequest)?),
        None => None,
    };
    let mapping = CusipTickerMapping {
        cusip,
        ticker,
        exchange,
        figi: None,
        name: req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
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
    let asset = store
        .get_asset(asset_id)?
        .ok_or_else(|| ApiError::NotFound(format!("asset {asset_id} not found")))?;
    let shares_outstanding = store
        .get_biotech_financials(asset_id)?
        .and_then(|fin| fin.shares_outstanding);

    let (_funds, latest) = load_latest_fund_quarters(&store)?;
    let refs: Vec<FundLatestQuarter<'_>> = latest
        .iter()
        .map(|item| FundLatestQuarter {
            fund: &item.fund,
            summary: &item.summary,
        })
        .collect();
    let mut summary = compute_ticker_fund_ownership(
        asset.id(),
        asset.ticker().as_str(),
        shares_outstanding,
        &refs,
    );
    let today = Utc::now().date_naive();
    let ipo_ctx = super::ipo::IpoContext::load(&store)?;
    summary.ipo_status =
        ipo_ctx.resolve_for_asset(&store, &asset, None, Some(&summary), None, today)?;
    Ok(Json(summary))
}
