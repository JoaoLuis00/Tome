use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::app::storage::{CatalystFilter, Store};
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::discovery::{
    DiscoveryCandidateState, DiscoveryFeedKind, DiscoveryPdufaEvent, DiscoveryRadarResponse,
    DiscoveryStateKind,
};
use crate::domain::funds::FundCategory;
use crate::domain::research::{CatalystOutcome, CatalystType, ClinicalTrial};
use crate::domain::scorecard::InvestmentScorecard;
use crate::engine::discovery::{
    DiscoveryRadarInputs, DislocationCandidate, build_discovery_radar,
    evaluate_specialist_dislocation, trial_hit_to_inflection,
};
use crate::engine::funds::FundLatestQuarter;
use crate::engine::trial_analysis::{
    apply_trial_hit, clean_sponsor_query, select_discovered_active_trials,
};
use crate::ids::{AssetId, ClinicalTrialId, TrackedFundId, WatchlistId};
use crate::market_data::MarketDataProvider;
use crate::research_data::ResearchDataError;

use super::filings::{resolve_sec_user_agent, sync_asset_filings_inner, sync_asset_runway_inner};
use super::forensics::build_asset_forensics;
use super::funds::{load_latest_fund_quarters, resolve_openfigi_api_key};
use super::scorecard::build_asset_scorecard;
use super::ticker_resolution::{NameTickerLookup, ensure_sec_company_directory_fresh};
use super::{ApiError, AppState, deleted_or_404, opt_trimmed, require_row, resolve_asset_for_tx};

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
    Router::new()
        .route("/api/research/discover", get(get_discovery_radar::<P>))
        .route(
            "/api/research/discover/sync",
            post(sync_discovery_feeds::<P>),
        )
        .route(
            "/api/research/discover/quick-screen",
            post(quick_screen_candidate::<P>),
        )
        .route(
            "/api/research/discover/state/{candidate_key}",
            put(put_discovery_state::<P>).delete(delete_discovery_state::<P>),
        )
}

#[derive(Deserialize, Default)]
pub(super) struct DiscoverQuery {
    feed: Option<String>,
    window: Option<String>,
    window_days: Option<i64>,
    #[serde(default)]
    public_only: bool,
    #[serde(default)]
    include_hidden: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DiscoveryRadarQueryOptions {
    pub feed_filter: Option<DiscoveryFeedKind>,
    pub window_days: Option<i64>,
    pub public_only: bool,
    pub include_hidden: bool,
}

pub(crate) fn parse_discovery_window_days(raw: &str) -> Result<i64, String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err("window cannot be empty".into());
    }
    let (num_str, mult) = if let Some(s) = trimmed.strip_suffix('d') {
        (s, 1_i64)
    } else if let Some(s) = trimmed.strip_suffix('w') {
        (s, 7_i64)
    } else if let Some(s) = trimmed.strip_suffix('m') {
        (s, 30_i64)
    } else if let Some(s) = trimmed.strip_suffix('y') {
        (s, 365_i64)
    } else {
        (trimmed.as_str(), 1_i64)
    };
    let val: i64 = num_str
        .trim()
        .parse()
        .map_err(|_| format!("invalid window '{raw}': expected e.g. 90, 90d, 3m, or 1y"))?;
    if val <= 0 {
        return Err(format!("invalid window '{raw}': must be > 0"));
    }
    Ok(val.saturating_mul(mult).clamp(1, 730))
}

#[derive(Serialize)]
pub(crate) struct DiscoverySyncResponse {
    pub synced_13dg_count: usize,
    pub synced_trials_count: usize,
    pub synced_pdufa_count: usize,
    pub warnings: Vec<String>,
    pub radar: DiscoveryRadarResponse,
}

#[derive(Deserialize)]
pub(super) struct UpsertDiscoveryStateRequest {
    state: String,
    #[serde(default)]
    snooze_days: Option<i64>,
    #[serde(default)]
    snooze_until: Option<NaiveDate>,
    #[serde(default)]
    ticker: Option<String>,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
pub(super) struct QuickScreenRequest {
    ticker: String,
    #[serde(default)]
    exchange: Option<String>,
    #[serde(default)]
    asset_id: Option<AssetId>,
    #[serde(default)]
    watchlist_id: Option<WatchlistId>,
    #[serde(default)]
    cik: Option<String>,
    #[serde(default)]
    sponsor_name: Option<String>,
    #[serde(default)]
    nct_id: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct QuickScreenSyncSummary {
    pub quote_synced: bool,
    pub fundamentals_synced: bool,
    pub filings_count: usize,
    pub filing_docs_cached: usize,
    pub xbrl_synced: bool,
    pub trials_tracked: usize,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct QuickScreenResponse {
    pub asset: Asset,
    pub watchlist_id: WatchlistId,
    pub watchlist_name: String,
    pub scorecard: InvestmentScorecard,
    pub sync_summary: QuickScreenSyncSummary,
}

fn normalize_discovery_candidate_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((prefix, val)) = trimmed.split_once(':') {
        let p = prefix.trim().to_ascii_lowercase();
        let v = val.trim();
        if matches!(p.as_str(), "ticker" | "cusip" | "nct") {
            return format!("{p}:{}", v.to_ascii_uppercase());
        }
        return format!("{p}:{v}");
    }
    trimmed.to_string()
}

pub(crate) fn build_discovery_radar_from_store(
    store: &Store,
    today: NaiveDate,
    opts: DiscoveryRadarQueryOptions,
) -> Result<DiscoveryRadarResponse, ApiError> {
    let assets = store.list_assets()?;
    let held_ids = store.list_held_asset_ids()?;
    let watchlist_ids = store.list_all_watchlisted_asset_ids()?;
    let (mut asset_ids_by_ticker, mut asset_names_by_ticker) = (HashMap::new(), HashMap::new());
    let (mut held_tickers, mut watchlist_tickers) = (HashSet::new(), HashSet::new());
    let mut asset_by_id = HashMap::new();

    for a in &assets {
        let sym = a.ticker().as_str().trim().to_ascii_uppercase();
        asset_ids_by_ticker.insert(sym.clone(), a.id());
        asset_names_by_ticker.insert(sym.clone(), a.name().to_string());
        if held_ids.contains(&a.id()) {
            held_tickers.insert(sym.clone());
        }
        if watchlist_ids.contains(&a.id()) {
            watchlist_tickers.insert(sym);
        }
        asset_by_id.insert(a.id(), a.clone());
    }

    let lookup = NameTickerLookup::from_store(store)?;
    let (funds, latest_quarters) = load_latest_fund_quarters(store)?;
    let quarter_refs: Vec<FundLatestQuarter<'_>> = latest_quarters
        .iter()
        .map(|i| FundLatestQuarter {
            fund: &i.fund,
            summary: &i.summary,
        })
        .collect();

    let ipo_ctx = super::ipo::IpoContext::load(store)?;
    let spec_ids: HashSet<TrackedFundId> = funds
        .iter()
        .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
        .map(|f| f.id)
        .collect();
    let spec_refs: Vec<FundLatestQuarter<'_>> = quarter_refs
        .iter()
        .filter(|fq| fq.fund.enabled && fq.fund.category == FundCategory::BiotechSpecialist)
        .map(|fq| FundLatestQuarter {
            fund: fq.fund,
            summary: fq.summary,
        })
        .collect();
    let mut consensus_for_ipo =
        crate::engine::funds::compute_smart_money_consensus(&spec_refs, false);
    for row in &mut consensus_for_ipo {
        if row.ticker.is_none()
            && let Some(resolved) = lookup.resolve(Some(&row.cusip), &row.issuer_name)
        {
            row.ticker = Some(resolved.clone());
            row.asset_id = row
                .asset_id
                .or_else(|| asset_ids_by_ticker.get(&resolved).copied());
        }
    }
    let mut ipo_status_by_key =
        ipo_ctx.build_lookup_for_consensus(store, &consensus_for_ipo, &spec_ids, today)?;

    let mut clusters = crate::engine::discovery::detect_conviction_clusters_with_ipo(
        &quarter_refs,
        &held_ids,
        &held_tickers,
        &ipo_status_by_key,
    );
    for c in &mut clusters {
        if c.ticker.is_none()
            && let Some(resolved) = lookup.resolve(Some(&c.detail.cusip), &c.name)
        {
            c.ticker = Some(resolved.clone());
            c.asset_id = c
                .asset_id
                .or_else(|| asset_ids_by_ticker.get(&resolved).copied());
        }
    }

    let mut filings_13dg = store.list_discovery_13dg_filings(Some(today - Duration::days(90)))?;
    let last_13dg_sync_at: Option<DateTime<Utc>> = filings_13dg.iter().map(|f| f.fetched_at).max();
    for f in &mut filings_13dg {
        if f.ticker.is_none() {
            f.ticker = lookup.resolve_full(
                f.subject_cik.as_deref(),
                f.cusip.as_deref(),
                &f.subject_company,
            );
        }
    }

    let mut trial_inflections = store.list_discovery_trial_inflections()?;
    let last_trials_sync_at: Option<DateTime<Utc>> =
        trial_inflections.iter().map(|t| t.fetched_at).max();
    for t in &mut trial_inflections {
        if t.ticker.is_none() {
            t.ticker = lookup.resolve(None, &t.sponsor_name);
        }
    }

    let mut pdufa_events = store.list_discovery_pdufa_events(Some(today))?;
    let last_pdufa_sync_at: Option<DateTime<Utc>> = pdufa_events.iter().map(|e| e.fetched_at).max();
    for ev in &mut pdufa_events {
        if ev.ticker.is_none() {
            ev.ticker = lookup.resolve(None, &ev.company_name);
        }
    }
    let mut seen_pdufa: HashSet<(String, NaiveDate)> = pdufa_events
        .iter()
        .filter_map(|e| {
            e.ticker
                .as_ref()
                .map(|t| (t.to_ascii_uppercase(), e.pdufa_date))
        })
        .collect();
    for cat in store.list_catalysts(&CatalystFilter::default())? {
        if cat.catalyst_type == CatalystType::Pdufa
            && cat.outcome == CatalystOutcome::Upcoming
            && cat.target_date >= today
            && !held_ids.contains(&cat.asset_id)
            && let Some(asset) = asset_by_id.get(&cat.asset_id)
        {
            let sym = asset.ticker().as_str().trim().to_ascii_uppercase();
            if seen_pdufa.insert((sym.clone(), cat.target_date)) {
                pdufa_events.push(DiscoveryPdufaEvent {
                    event_key: format!("cat:{}", cat.id),
                    company_name: asset.name().to_string(),
                    ticker: Some(sym),
                    drug_name: None,
                    application_type: Some("PDUFA".into()),
                    pdufa_date: cat.target_date,
                    headline: cat.title,
                    source: "Tracked Catalyst".into(),
                    source_url: None,
                    published_at: cat.updated_at,
                    fetched_at: cat.updated_at,
                });
            }
        }
    }

    let specialist_by_asset =
        collect_specialist_holders_by_asset(&quarter_refs, &asset_ids_by_ticker);
    let price_start = today - Duration::days(110);
    let mut dislocations = Vec::new();
    for (asset_id, (holders_count, max_wt)) in specialist_by_asset {
        let Some(asset) = asset_by_id.get(&asset_id) else {
            continue;
        };
        let prices = store.get_daily_prices(asset.market_symbol(), price_start, today)?;
        if prices.is_empty() {
            continue;
        }
        let latest_price = store
            .get_cached_quote(asset.market_symbol())?
            .map(|q| q.price);
        let financials = store.get_biotech_financials(asset_id)?;
        let runway = super::filings::compute_asset_runway_from_store(
            store,
            asset_id,
            &asset.currency().to_string(),
            financials.as_ref(),
            today,
        )?;
        let distress_none = build_asset_forensics(store, asset_id, today)?
            .distress_level
            .is_none();
        if let Some(detail) = evaluate_specialist_dislocation(
            &prices,
            latest_price,
            runway.as_ref(),
            distress_none,
            holders_count,
            max_wt,
            today,
        ) {
            dislocations.push(DislocationCandidate {
                asset_id,
                ticker: asset.ticker().as_str().to_string(),
                name: asset.name().to_string(),
                detail,
            });
        }
    }

    let states_by_key: HashMap<String, DiscoveryCandidateState> = store
        .list_discovery_candidate_states()?
        .into_iter()
        .map(|s| (s.candidate_key.clone(), s))
        .collect();

    let mut scorecards_by_asset = HashMap::new();
    let mut candidate_ids: HashSet<AssetId> = HashSet::new();
    candidate_ids.extend(clusters.iter().filter_map(|c| c.asset_id));
    let id_for = |sym: &str| asset_ids_by_ticker.get(&sym.to_ascii_uppercase()).copied();
    candidate_ids.extend(
        filings_13dg
            .iter()
            .filter_map(|f| id_for(f.ticker.as_deref()?)),
    );
    candidate_ids.extend(
        trial_inflections
            .iter()
            .filter_map(|t| id_for(t.ticker.as_deref()?)),
    );
    candidate_ids.extend(
        pdufa_events
            .iter()
            .filter_map(|p| id_for(p.ticker.as_deref()?)),
    );
    candidate_ids.extend(dislocations.iter().map(|d| d.asset_id));

    for asset_id in &candidate_ids {
        if let Ok(sc) = super::scorecard::build_asset_scorecard_with_ipo(
            store,
            *asset_id,
            today,
            None,
            Some(&ipo_ctx),
        ) {
            if let Some(ref ipo) = sc.ipo_status
                && let Some(asset) = asset_by_id.get(asset_id)
            {
                ipo_status_by_key.insert(asset.ticker().as_str().to_ascii_uppercase(), ipo.clone());
            }
            scorecards_by_asset.insert(*asset_id, sc.compact());
        }
    }
    for (t_opt, cusip_opt) in filings_13dg
        .iter()
        .map(|f| (f.ticker.as_deref(), f.cusip.as_deref()))
        .chain(
            trial_inflections
                .iter()
                .map(|t| (t.ticker.as_deref(), None)),
        )
    {
        if let Some(k) = opt_trimmed(t_opt).map(|s| s.to_ascii_uppercase())
            && !ipo_status_by_key.contains_key(&k)
            && let Ok(Some(status)) = ipo_ctx.resolve_by_keys(
                store,
                Some(&k),
                cusip_opt,
                asset_ids_by_ticker.get(&k).copied(),
                today,
            )
        {
            ipo_status_by_key.insert(k, status);
        }
    }

    Ok(build_discovery_radar(DiscoveryRadarInputs {
        today,
        last_13dg_sync_at,
        last_trials_sync_at,
        last_pdufa_sync_at,
        feed_filter: opts.feed_filter,
        window_days: opts.window_days,
        public_only: opts.public_only,
        include_hidden: opts.include_hidden,
        held_asset_ids: &held_ids,
        held_tickers: &held_tickers,
        watchlist_asset_ids: &watchlist_ids,
        watchlist_tickers: &watchlist_tickers,
        clusters,
        filings_13dg,
        trial_inflections,
        pdufa_events,
        dislocations,
        asset_ids_by_ticker: &asset_ids_by_ticker,
        asset_names_by_ticker: &asset_names_by_ticker,
        states_by_key: &states_by_key,
        scorecards_by_asset: &scorecards_by_asset,
        ipo_status_by_key: &ipo_status_by_key,
    }))
}

fn collect_specialist_holders_by_asset(
    quarters: &[FundLatestQuarter<'_>],
    asset_ids_by_ticker: &HashMap<String, AssetId>,
) -> HashMap<AssetId, (usize, Decimal)> {
    let mut per_asset: HashMap<AssetId, HashMap<TrackedFundId, Decimal>> = HashMap::new();
    for fq in quarters {
        if !fq.fund.enabled || fq.fund.category != FundCategory::BiotechSpecialist {
            continue;
        }
        for h in &fq.summary.holdings {
            if h.action == crate::domain::funds::FundPositionAction::Exited
                || h.put_call == crate::domain::funds::PutCall::Put
            {
                continue;
            }
            let Some(aid) = h.asset_id.or_else(|| {
                h.ticker.as_deref().and_then(|t| {
                    asset_ids_by_ticker
                        .get(&t.trim().to_ascii_uppercase())
                        .copied()
                })
            }) else {
                continue;
            };
            per_asset
                .entry(aid)
                .or_default()
                .entry(fq.fund.id)
                .and_modify(|w| *w += h.portfolio_weight_pct)
                .or_insert(h.portfolio_weight_pct);
        }
    }
    per_asset
        .into_iter()
        .map(|(aid, fw)| {
            (
                aid,
                (fw.len(), fw.into_values().max().unwrap_or(Decimal::ZERO)),
            )
        })
        .collect()
}

pub(crate) async fn sync_discovery_feeds_inner<P: MarketDataProvider>(
    state: &AppState<P>,
) -> Result<DiscoverySyncResponse, ApiError> {
    let today = Utc::now().date_naive();
    let since_13dg = today - Duration::days(90);

    let (specialist_funds, ua_res, openfigi_key, known_by_fund, dir_updated_at) = state
        .with_store(|store| {
            let funds: Vec<_> = store
                .list_tracked_funds()?
                .into_iter()
                .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
                .collect();
            let ua = resolve_sec_user_agent(store);
            let openfigi = resolve_openfigi_api_key(store).ok().flatten();
            let mut known = HashMap::new();
            for f in &funds {
                known.insert(f.id, store.cached_discovery_13dg_accessions(f.id)?);
            }
            Ok((
                funds,
                ua,
                openfigi,
                known,
                store.sec_company_directory_updated_at()?,
            ))
        })?;

    let mut warnings = Vec::new();
    let mut fetched_13dg = Vec::new();
    if let Ok(ref ua) = ua_res {
        match ensure_sec_company_directory_fresh(
            state.research.filings.as_ref(),
            dir_updated_at,
            ua,
        )
        .await
        {
            Ok(Some(rows)) => {
                if let Err(err) =
                    state.with_store(|s| Ok(s.replace_sec_company_directory(&rows, Utc::now())?))
                {
                    warnings.push(format!("SEC company directory cache write: {err}"));
                }
            }
            Ok(None) => {}
            Err(err) => warnings.push(format!("SEC company directory: {err}")),
        }
    }

    let mut lookup = state.with_store(|s| Ok(NameTickerLookup::from_store(s)?))?;
    match ua_res {
        Ok(ua) => {
            for fund in &specialist_funds {
                let known = known_by_fund.get(&fund.id).cloned().unwrap_or_default();
                match state
                    .research
                    .institutional_holdings
                    .fetch_fund_beneficial_ownership_filings(fund, since_13dg, &known, &ua)
                    .await
                {
                    Ok(mut rows) => {
                        for r in &mut rows {
                            if r.ticker.is_none() {
                                r.ticker = lookup.resolve_full(
                                    r.subject_cik.as_deref(),
                                    r.cusip.as_deref(),
                                    &r.subject_company,
                                );
                            }
                        }
                        fetched_13dg.extend(rows);
                    }
                    Err(err) => warnings.push(format!("{} 13D/13G: {err}", fund.short_name)),
                }
            }
        }
        Err(err) => warnings.push(format!("SEC 13D/13G skipped: {err}")),
    }

    let unmapped_cusips: Vec<String> = fetched_13dg
        .iter()
        .filter(|r| r.ticker.is_none())
        .filter_map(|r| r.cusip.as_ref().map(|c| c.to_ascii_uppercase()))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if !unmapped_cusips.is_empty() {
        match state
            .research
            .institutional_holdings
            .resolve_cusips(&unmapped_cusips, openfigi_key.as_deref())
            .await
        {
            Ok(mappings) if !mappings.is_empty() => {
                let store = state.lock_store()?;
                let _ = store.upsert_cusip_mappings(&mappings, true);
                lookup = NameTickerLookup::from_store(&store)?;
                for r in &mut fetched_13dg {
                    if r.ticker.is_none() {
                        r.ticker = lookup.resolve_full(
                            r.subject_cik.as_deref(),
                            r.cusip.as_deref(),
                            &r.subject_company,
                        );
                    }
                }
            }
            Ok(_) => {}
            Err(err) => warnings.push(format!("OpenFIGI 13D/13G CUSIP lookup: {err}")),
        }
    }

    let mut fetched_trials = Vec::new();
    let mut trials_sync_ok = false;
    let now = Utc::now();
    match state
        .research
        .clinical_trials
        .search_trial_inflections(today, 40)
        .await
    {
        Ok(hits) => {
            trials_sync_ok = true;
            for hit in hits {
                let ticker = lookup.resolve(None, &hit.sponsor);
                if let Some(inf) = trial_hit_to_inflection(&hit, ticker, today, now) {
                    fetched_trials.push(inf);
                }
            }
        }
        Err(err) => warnings.push(format!("ClinicalTrials.gov inflections: {err}")),
    }

    let mut fetched_pdufa = Vec::new();
    match state
        .research
        .press_releases
        .fetch_upcoming_pdufa_events(today)
        .await
    {
        Ok(mut events) => {
            for ev in &mut events {
                if ev.ticker.is_none() {
                    ev.ticker = lookup.resolve(None, &ev.company_name);
                }
            }
            fetched_pdufa = events;
        }
        Err(err) => warnings.push(format!("FDA PDUFA wire scan: {err}")),
    }

    let (ipo_cands, existing_ipo) = state.with_store(|store| {
        let lookup = NameTickerLookup::from_store(store)?;
        let (_, latest) = load_latest_fund_quarters(store)?;
        let refs: Vec<FundLatestQuarter<'_>> = latest
            .iter()
            .filter(|i| i.fund.enabled && i.fund.category == FundCategory::BiotechSpecialist)
            .map(|i| FundLatestQuarter {
                fund: &i.fund,
                summary: &i.summary,
            })
            .collect();
        let cands = crate::engine::funds::compute_smart_money_consensus(&refs, false)
            .into_iter()
            .filter(|r| r.new_count >= 2)
            .filter_map(|r| {
                let ticker = r
                    .ticker
                    .or_else(|| lookup.resolve(Some(&r.cusip), &r.issuer_name))?;
                Some((ticker, Some(r.cusip)))
            })
            .collect();
        Ok((cands, store.list_issuer_ipo_cache()?))
    })?;
    let enriched_ipo = super::ipo::enrich_unverified_ipo_dates_from_market(
        ipo_cands,
        &existing_ipo,
        state.provider.as_ref(),
    )
    .await;

    let (synced_13dg_count, synced_trials_count, synced_pdufa_count, radar) =
        state.with_store(|store| {
            for entry in &enriched_ipo {
                let _ = store.upsert_issuer_ipo_cache(entry);
            }
            let c_13dg = if fetched_13dg.is_empty() {
                0
            } else {
                store.upsert_discovery_13dg_batch(&fetched_13dg)?
            };
            let c_trials = if trials_sync_ok {
                store.replace_discovery_trial_inflections(&fetched_trials)?
            } else {
                0
            };
            let c_pdufa = if fetched_pdufa.is_empty() {
                0
            } else {
                store.upsert_discovery_pdufa_batch(&fetched_pdufa)?
            };
            let radar = build_discovery_radar_from_store(
                store,
                today,
                DiscoveryRadarQueryOptions::default(),
            )?;
            Ok((c_13dg, c_trials, c_pdufa, radar))
        })?;

    Ok(DiscoverySyncResponse {
        synced_13dg_count,
        synced_trials_count,
        synced_pdufa_count,
        warnings,
        radar,
    })
}

async fn get_discovery_radar<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<DiscoverQuery>,
) -> Result<Json<DiscoveryRadarResponse>, ApiError> {
    let feed_filter = match opt_trimmed(query.feed.as_deref()) {
        Some(s) if !s.eq_ignore_ascii_case("all") => {
            Some(DiscoveryFeedKind::from_str(&s).map_err(ApiError::BadRequest)?)
        }
        _ => None,
    };
    let window_days = if let Some(d) = query.window_days {
        if d <= 0 {
            return Err(ApiError::BadRequest("window_days must be > 0".into()));
        }
        Some(d.clamp(1, 730))
    } else if let Some(ref raw) = query.window {
        match opt_trimmed(Some(raw)) {
            Some(t) if !t.eq_ignore_ascii_case("all") => {
                Some(parse_discovery_window_days(&t).map_err(ApiError::BadRequest)?)
            }
            _ => None,
        }
    } else {
        None
    };
    let store = state.lock_store()?;
    Ok(Json(build_discovery_radar_from_store(
        &store,
        Utc::now().date_naive(),
        DiscoveryRadarQueryOptions {
            feed_filter,
            window_days,
            public_only: query.public_only,
            include_hidden: query.include_hidden,
        },
    )?))
}

async fn sync_discovery_feeds<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<DiscoverySyncResponse>, ApiError> {
    Ok(Json(sync_discovery_feeds_inner(&state).await?))
}

async fn put_discovery_state<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(candidate_key): Path<String>,
    Json(req): Json<UpsertDiscoveryStateRequest>,
) -> Result<Json<DiscoveryCandidateState>, ApiError> {
    let key = normalize_discovery_candidate_key(&candidate_key);
    if key.is_empty() {
        return Err(ApiError::BadRequest("candidate_key cannot be empty".into()));
    }
    let kind = DiscoveryStateKind::from_str(&req.state).map_err(ApiError::BadRequest)?;
    let today = Utc::now().date_naive();
    let snooze_until = match kind {
        DiscoveryStateKind::Dismissed => None,
        DiscoveryStateKind::Snoozed => {
            let days = req.snooze_days.unwrap_or(30).clamp(1, 365);
            Some(
                req.snooze_until
                    .unwrap_or_else(|| today + Duration::days(days)),
            )
        }
    };
    let entry = DiscoveryCandidateState {
        candidate_key: key,
        ticker: opt_trimmed(req.ticker.as_deref()).map(|t| t.to_ascii_uppercase()),
        state: kind,
        snooze_until,
        reason: req.reason.trim().to_string(),
        updated_at: Utc::now(),
    };
    state.with_store(|s| Ok(s.upsert_discovery_candidate_state(&entry)?))?;
    Ok(Json(entry))
}

async fn delete_discovery_state<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(candidate_key): Path<String>,
) -> Result<StatusCode, ApiError> {
    let key = normalize_discovery_candidate_key(&candidate_key);
    let store = state.lock_store()?;
    deleted_or_404(
        store.delete_discovery_candidate_state(&key)?,
        "discovery state for",
        format!("'{key}'"),
    )
}

fn trial_from_hit(
    asset_id: AssetId,
    hit: crate::domain::research::ClinicalTrialSearchHit,
    provider_key: String,
    now: DateTime<Utc>,
) -> ClinicalTrial {
    ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id,
        program_id: None,
        nct_id: hit.nct_id.clone(),
        brief_title: hit.brief_title,
        phase: hit.phase,
        overall_status: hit.overall_status,
        conditions: hit.conditions,
        interventions: hit.interventions,
        enrollment: hit.enrollment,
        primary_completion_date: hit.primary_completion_date,
        primary_completion_precision: hit.primary_completion_precision,
        completion_date: hit.completion_date,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: hit.protocol,
        endpoint_hardness_override: None,
        source: provider_key,
        external_id: Some(hit.nct_id),
        last_synced_at: Some(now),
        notes: String::new(),
        created_at: now,
        updated_at: now,
    }
}

async fn quick_screen_candidate<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<QuickScreenRequest>,
) -> Result<Json<QuickScreenResponse>, ApiError> {
    let sym = opt_trimmed(Some(&req.ticker))
        .map(|s| s.to_ascii_uppercase())
        .ok_or_else(|| ApiError::BadRequest("ticker is required for Quick Screen".into()))?;

    let asset = match resolve_asset_for_tx(
        &state,
        req.asset_id,
        Some(&sym),
        req.exchange.as_deref(),
        true,
    )
    .await
    {
        Ok(a) => a,
        Err(ApiError::Unprocessable(_)) | Err(ApiError::BadGateway(_)) => {
            let name = opt_trimmed(req.sponsor_name.as_deref()).unwrap_or_else(|| sym.clone());
            let exch = opt_trimmed(req.exchange.as_deref()).unwrap_or_else(|| "NASDAQ".into());
            let fallback = Asset::new(
                Ticker::new(&sym),
                name,
                exch,
                Currency::Usd,
                AssetType::Stock,
            );
            state.with_store(|store| {
                if let Some(existing) = store.find_asset_by_ticker_exchange(
                    fallback.ticker().as_str(),
                    fallback.exchange(),
                )? {
                    Ok(existing)
                } else {
                    store.upsert_asset(&fallback)?;
                    Ok(fallback)
                }
            })?
        }
        Err(e) => return Err(e),
    };

    let (watchlist_id, watchlist_name) = state.with_store(|store| {
        let wl = match req.watchlist_id {
            Some(id) => require_row(store.get_watchlist(id)?, "watchlist", id)?,
            None => store.get_or_create_default_watchlist()?,
        };
        store.add_watchlist_member(wl.id, asset.id())?;
        Ok((wl.id, wl.name))
    })?;

    let mut warnings = Vec::new();
    let quote_synced = match state.provider.quote_summary(&asset).await {
        Ok(q) => {
            state.with_store(|s| Ok(s.upsert_cached_quote(asset.market_symbol(), &q)?))?;
            true
        }
        Err(e) => {
            warnings.push(format!("Quote sync: {e}"));
            false
        }
    };
    let fundamentals_synced = match state.provider.fundamentals(&asset).await {
        Ok(f) => {
            state.with_store(|s| Ok(s.upsert_cached_fundamentals(asset.market_symbol(), &f)?))?;
            true
        }
        Err(e) => {
            warnings.push(format!("Fundamentals sync: {e}"));
            false
        }
    };

    let req_cik = opt_trimmed(req.cik.as_deref());
    let (filings_count, filing_docs_cached) =
        match sync_asset_filings_inner(&state, asset.id(), req_cik.clone(), false).await {
            Ok(resp) => (resp.filings.len(), resp.docs_cached),
            Err(e) => {
                warnings.push(format!("SEC filings/8-K cache: {e}"));
                (0, 0)
            }
        };
    let xbrl_synced = match sync_asset_runway_inner(&state, asset.id(), req_cik, false).await {
        Ok(_) => true,
        Err(e) => {
            warnings.push(format!("XBRL runway: {e}"));
            false
        }
    };

    let existing_trials = state.with_store(|s| Ok(s.list_clinical_trials(asset.id())?))?;
    if let Some(raw_nct) = opt_trimmed(req.nct_id.as_deref()) {
        if !existing_trials
            .iter()
            .any(|t| t.nct_id.eq_ignore_ascii_case(&raw_nct))
        {
            match state.research.clinical_trials.fetch_study(&raw_nct).await {
                Ok(hit) => {
                    let key = state.research.clinical_trials.provider_key().to_string();
                    let trial = trial_from_hit(asset.id(), hit, key, Utc::now());
                    state.with_store(|store| {
                        if store
                            .get_clinical_trial_by_nct(asset.id(), &trial.nct_id)?
                            .is_none()
                        {
                            store.create_clinical_trial(&trial)?;
                        }
                        Ok(())
                    })?;
                }
                Err(ResearchDataError::NotFound { .. }) => {}
                Err(e) => warnings.push(format!("Trial {raw_nct}: {e}")),
            }
        }
    } else if existing_trials.is_empty() {
        let sponsor_query = clean_sponsor_query(
            &opt_trimmed(req.sponsor_name.as_deref()).unwrap_or_else(|| asset.name().into()),
        );
        match state
            .research
            .clinical_trials
            .search_studies("", Some(&sponsor_query), 25)
            .await
        {
            Ok(hits) => {
                let now = Utc::now();
                let key = state.research.clinical_trials.provider_key().to_string();
                let filtered = select_discovered_active_trials(hits, &sponsor_query, 10);
                let store = state.lock_store()?;
                for hit in filtered {
                    if store
                        .get_clinical_trial_by_nct(asset.id(), &hit.nct_id)?
                        .is_none()
                    {
                        store.create_clinical_trial(&trial_from_hit(
                            asset.id(),
                            hit,
                            key.clone(),
                            now,
                        ))?;
                    }
                }
            }
            Err(e) => warnings.push(format!("Trials search: {e}")),
        }
    } else {
        let now = Utc::now();
        let mut updates = Vec::new();
        for t in existing_trials.into_iter().take(5) {
            if let Ok(hit) = state.research.clinical_trials.fetch_study(&t.nct_id).await {
                updates.push(apply_trial_hit(&t, &hit, now).0);
            }
        }
        if !updates.is_empty() {
            state.with_store(|s| Ok(s.update_clinical_trials_batch(&updates)?))?;
        }
    }

    let (scorecard, trials_tracked) = state.with_store(|store| {
        Ok((
            build_asset_scorecard(store, asset.id(), Utc::now().date_naive(), None)?,
            store.list_clinical_trials(asset.id())?.len(),
        ))
    })?;
    Ok(Json(QuickScreenResponse {
        asset,
        watchlist_id,
        watchlist_name,
        scorecard,
        sync_summary: QuickScreenSyncSummary {
            quote_synced,
            fundamentals_synced,
            filings_count,
            filing_docs_cached,
            xbrl_synced,
            trials_tracked,
            warnings,
        },
    }))
}
