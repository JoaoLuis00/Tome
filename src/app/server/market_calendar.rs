use std::collections::{BTreeSet, HashMap, HashSet};
use std::str::FromStr;

use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::app::storage::{CatalystFilter, Store};
use crate::domain::funds::FundCategory;
use crate::domain::market_calendar::{
    MarketCatalystCalendarResponse, MarketCatalystFreshness, MarketCatalystStage,
    SpecialistBackingSummary,
};
use crate::domain::research::CatalystType;
use crate::engine::discovery::trial_hit_to_inflection;
use crate::engine::market_calendar::{
    MarketCalendarFilter, MarketCalendarInputs, MarketCalendarScopeFilter,
    TrackedMarketCatalystInput, build_market_catalyst_calendar, normalize_issuer_key,
};
use crate::ids::DrugProgramId;
use crate::market_data::MarketDataProvider;

use super::filings::resolve_sec_user_agent;
use super::funds::load_latest_fund_quarters;
use super::ticker_resolution::{NameTickerLookup, ensure_sec_company_directory_fresh};
use super::{ApiError, AppState, opt_trimmed};

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
    Router::new()
        .route(
            "/api/catalysts/market",
            get(get_market_catalyst_calendar::<P>),
        )
        .route(
            "/api/catalysts/market/sync",
            post(sync_market_catalyst_feeds::<P>),
        )
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct MarketCalendarQuery {
    pub scope: Option<String>,
    pub stage: Option<String>,
    pub catalyst_type: Option<String>,
    pub days: Option<i64>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub specialist_only: Option<bool>,
    pub min_specialist_funds: Option<usize>,
    pub fund: Option<String>,
    pub public_only: Option<bool>,
    pub include_resolved: Option<bool>,
    pub q: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct MarketCatalystSyncResponse {
    pub synced_pdufa_count: usize,
    pub synced_trials_count: usize,
    pub synced_conferences_count: usize,
    pub warnings: Vec<String>,
    pub calendar: MarketCatalystCalendarResponse,
}

#[derive(Default)]
struct SpecialistAccumulator {
    funds: BTreeSet<String>,
    max_weight_pct: Option<Decimal>,
    has_activist_13d: bool,
}

impl SpecialistAccumulator {
    fn add_holding(&mut self, fund_name: &str, weight_pct: Option<Decimal>, is_activist: bool) {
        self.funds.insert(fund_name.to_string());
        if let Some(wt) = weight_pct {
            self.max_weight_pct = Some(self.max_weight_pct.map_or(wt, |p| p.max(wt)));
        }
        self.has_activist_13d |= is_activist;
    }

    fn finish(self) -> SpecialistBackingSummary {
        SpecialistBackingSummary {
            fund_count: self.funds.len(),
            fund_names: self.funds.into_iter().collect(),
            max_weight_pct: self.max_weight_pct,
            has_activist_13d: self.has_activist_13d,
        }
    }
}

pub(crate) fn build_market_catalyst_calendar_from_store(
    store: &Store,
    today: NaiveDate,
    filter: &MarketCalendarFilter,
) -> Result<MarketCatalystCalendarResponse, ApiError> {
    let held_ids = store.list_held_asset_ids()?;
    let watchlisted_ids = store.list_all_watchlisted_asset_ids()?;
    let assets = store.list_assets()?;
    let asset_by_id: HashMap<_, _> = assets.iter().map(|a| (a.id(), a)).collect();
    let asset_id_by_ticker: HashMap<_, _> = assets
        .iter()
        .map(|a| (a.ticker().as_str().trim().to_ascii_uppercase(), a.id()))
        .collect();
    let lookup = NameTickerLookup::from_store(store)?;
    let program_names: HashMap<DrugProgramId, String> = store
        .list_all_drug_programs_grouped()?
        .into_values()
        .flatten()
        .map(|p| (p.id, p.name))
        .collect();
    let trial_ncts = store.list_all_trial_ncts()?;

    let tracked_catalysts: Vec<_> = store
        .list_catalysts(&CatalystFilter::default())?
        .into_iter()
        .filter_map(|cat| {
            let asset = asset_by_id.get(&cat.asset_id)?;
            let is_held = held_ids.contains(&cat.asset_id);
            let is_watchlisted = watchlisted_ids.contains(&cat.asset_id);
            let program_name = cat
                .program_id
                .and_then(|id| program_names.get(&id).cloned());
            let trial_nct_id = cat.trial_id.and_then(|id| trial_ncts.get(&id).cloned());
            Some(TrackedMarketCatalystInput {
                catalyst: cat,
                ticker: asset.ticker().as_str().into(),
                company_name: asset.name().into(),
                is_held,
                is_watchlisted,
                program_name,
                trial_nct_id,
            })
        })
        .collect();

    let min_date = (!filter.include_resolved).then_some(today);
    let mut pdufa_events = store.list_discovery_pdufa_events(min_date)?;
    let last_pdufa_sync_at: Option<DateTime<Utc>> = pdufa_events.iter().map(|e| e.fetched_at).max();
    for ev in &mut pdufa_events {
        ev.ticker = ev
            .ticker
            .take()
            .or_else(|| lookup.resolve(None, &ev.company_name));
    }

    let mut trial_inflections = store.list_discovery_trial_inflections()?;
    let last_trials_sync_at: Option<DateTime<Utc>> =
        trial_inflections.iter().map(|t| t.fetched_at).max();
    for t in &mut trial_inflections {
        t.ticker = t
            .ticker
            .take()
            .or_else(|| lookup.resolve(None, &t.sponsor_name));
    }

    let mut conference_events = store.list_discovery_conference_events(min_date)?;
    let last_conferences_sync_at: Option<DateTime<Utc>> =
        conference_events.iter().map(|e| e.fetched_at).max();
    for ev in &mut conference_events {
        ev.ticker = ev
            .ticker
            .take()
            .or_else(|| lookup.resolve(None, &ev.company_name));
    }

    let (all_funds, latest_quarters) = load_latest_fund_quarters(store)?;
    let spec_ids: HashSet<_> = all_funds
        .iter()
        .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
        .map(|f| f.id)
        .collect();
    let last_13f_sync_at: Option<DateTime<Utc>> = store
        .list_all_fund_13f_filings()?
        .into_iter()
        .filter(|f| spec_ids.contains(&f.fund_id))
        .map(|f| f.synced_at)
        .max();

    let mut by_ticker_acc: HashMap<String, SpecialistAccumulator> = HashMap::new();
    let mut by_name_acc: HashMap<String, SpecialistAccumulator> = HashMap::new();
    let mut record = |ticker: Option<String>,
                      issuer: &str,
                      fund_name: &str,
                      wt: Option<Decimal>,
                      activist: bool| {
        if let Some(sym) = ticker {
            by_ticker_acc
                .entry(sym)
                .or_default()
                .add_holding(fund_name, wt, activist);
        }
        let norm = normalize_issuer_key(issuer);
        if !norm.is_empty() {
            by_name_acc
                .entry(norm)
                .or_default()
                .add_holding(fund_name, wt, activist);
        }
    };

    for q in &latest_quarters {
        if !q.fund.enabled || q.fund.category != FundCategory::BiotechSpecialist {
            continue;
        }
        for h in &q.summary.holdings {
            if h.shares <= Decimal::ZERO || h.put_call.is_option() {
                continue;
            }
            let ticker = opt_trimmed(h.ticker.as_deref())
                .map(|s| s.to_ascii_uppercase())
                .or_else(|| lookup.resolve(Some(&h.cusip), &h.issuer_name));
            record(
                ticker,
                &h.issuer_name,
                &q.fund.short_name,
                Some(h.portfolio_weight_pct),
                false,
            );
        }
    }
    for f in store.list_discovery_13dg_filings(Some(today - Duration::days(180)))? {
        if !spec_ids.contains(&f.fund_id) {
            continue;
        }
        let ticker = opt_trimmed(f.ticker.as_deref())
            .map(|s| s.to_ascii_uppercase())
            .or_else(|| {
                lookup.resolve_full(
                    f.subject_cik.as_deref(),
                    f.cusip.as_deref(),
                    &f.subject_company,
                )
            });
        record(
            ticker,
            &f.subject_company,
            &f.fund_short_name,
            None,
            f.is_activist,
        );
    }

    let finish_map =
        |m: HashMap<String, SpecialistAccumulator>| -> HashMap<String, SpecialistBackingSummary> {
            m.into_iter().map(|(k, v)| (k, v.finish())).collect()
        };
    let specialist_by_ticker = finish_map(by_ticker_acc);
    let specialist_by_name = finish_map(by_name_acc);

    Ok(build_market_catalyst_calendar(
        MarketCalendarInputs {
            today,
            tracked_catalysts: &tracked_catalysts,
            pdufa_events: &pdufa_events,
            trial_inflections: &trial_inflections,
            conference_events: &conference_events,
            specialist_by_ticker: &specialist_by_ticker,
            specialist_by_name: &specialist_by_name,
            asset_id_by_ticker: &asset_id_by_ticker,
            held_asset_ids: &held_ids,
            watchlisted_asset_ids: &watchlisted_ids,
            freshness: MarketCatalystFreshness {
                last_pdufa_sync_at,
                last_trials_sync_at,
                last_conferences_sync_at,
                last_13f_sync_at,
            },
        },
        filter,
    ))
}

async fn get_market_catalyst_calendar<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(q): Query<MarketCalendarQuery>,
) -> Result<Json<MarketCatalystCalendarResponse>, ApiError> {
    let today = Utc::now().date_naive();
    let scope = match q.scope.as_deref() {
        Some(raw) => MarketCalendarScopeFilter::parse(raw).map_err(ApiError::BadRequest)?,
        None => MarketCalendarScopeFilter::Market,
    };
    let stage = match opt_trimmed(q.stage.as_deref()) {
        Some(s) if !s.eq_ignore_ascii_case("all") => {
            Some(MarketCatalystStage::from_str(&s).map_err(ApiError::BadRequest)?)
        }
        _ => None,
    };
    let catalyst_type = match opt_trimmed(q.catalyst_type.as_deref()) {
        Some(s) if !s.eq_ignore_ascii_case("all") => {
            Some(CatalystType::from_str(&s).map_err(ApiError::BadRequest)?)
        }
        _ => None,
    };
    let (from_date, to_date) = match q.days {
        Some(d) if d < 0 => {
            return Err(ApiError::BadRequest(
                "days must be a non-negative integer".into(),
            ));
        }
        Some(d) => {
            let end = Duration::try_days(d)
                .and_then(|delta| today.checked_add_signed(delta))
                .ok_or_else(|| ApiError::BadRequest("days value is out of range".into()))?;
            (q.from, q.to.or(Some(end)))
        }
        None => (q.from, q.to),
    };
    let filter = MarketCalendarFilter {
        scope,
        stage,
        catalyst_type,
        from_date,
        to_date,
        min_specialist_funds: q
            .min_specialist_funds
            .unwrap_or(usize::from(q.specialist_only.unwrap_or(false))),
        fund_name: q.fund,
        public_only: q.public_only.unwrap_or(false),
        include_resolved: q.include_resolved.unwrap_or(false),
        query: q.q,
        limit: q.limit,
    };
    let store = state.lock_store()?;
    Ok(Json(build_market_catalyst_calendar_from_store(
        &store, today, &filter,
    )?))
}

async fn sync_market_catalyst_feeds<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<MarketCatalystSyncResponse>, ApiError> {
    let today = Utc::now().date_naive();
    let mut warnings = Vec::new();
    let (ua_res, dir_updated_at) = state.with_store(|s| {
        Ok((
            resolve_sec_user_agent(s),
            s.sec_company_directory_updated_at()?,
        ))
    })?;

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

    let lookup = state.with_store(|s| Ok(NameTickerLookup::from_store(s)?))?;
    let now = Utc::now();
    let mut fetched_trials = Vec::new();
    let mut trials_sync_ok = false;
    match state
        .research
        .clinical_trials
        .search_trial_inflections(today, 80)
        .await
    {
        Ok(hits) => {
            trials_sync_ok = true;
            for hit in hits {
                if let Some(inf) =
                    trial_hit_to_inflection(&hit, lookup.resolve(None, &hit.sponsor), today, now)
                {
                    fetched_trials.push(inf);
                }
            }
        }
        Err(err) => warnings.push(format!("ClinicalTrials.gov Phase 2/3 readouts: {err}")),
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
                ev.ticker = ev
                    .ticker
                    .take()
                    .or_else(|| lookup.resolve(None, &ev.company_name));
            }
            fetched_pdufa = events;
        }
        Err(err) => warnings.push(format!("FDA PDUFA wire scan: {err}")),
    }

    let mut fetched_conferences = Vec::new();
    match state
        .research
        .press_releases
        .fetch_upcoming_conference_events(today)
        .await
    {
        Ok(mut events) => {
            for ev in &mut events {
                ev.ticker = ev
                    .ticker
                    .take()
                    .or_else(|| lookup.resolve(None, &ev.company_name));
            }
            fetched_conferences = events;
        }
        Err(err) => warnings.push(format!("Medical conference wire scan: {err}")),
    }

    let (synced_pdufa_count, synced_trials_count, synced_conferences_count, calendar) = state
        .with_store(|store| {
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
            let c_conf = if fetched_conferences.is_empty() {
                0
            } else {
                store.upsert_discovery_conference_batch(&fetched_conferences)?
            };
            let calendar = build_market_catalyst_calendar_from_store(
                store,
                today,
                &MarketCalendarFilter::default(),
            )?;
            Ok((c_pdufa, c_trials, c_conf, calendar))
        })?;

    Ok(Json(MarketCatalystSyncResponse {
        synced_pdufa_count,
        synced_trials_count,
        synced_conferences_count,
        warnings,
        calendar,
    }))
}
