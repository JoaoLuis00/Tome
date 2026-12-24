//! 7-Rule Biotech Investment Scorecard REST handlers & cached builder.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::extract::{Path, Query, State};
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;

use crate::app::storage::Store;
use crate::domain::research::{LandscapeQuery, ProgramStage};
use crate::domain::scorecard::{
    InvestmentScorecard, RuleStatus, ScorecardRuleKey, ScorecardRuleOverride,
};
use crate::engine::funds::{FundLatestQuarter, compute_ticker_fund_ownership};
use crate::engine::research::{compute_enterprise_value_usd, resolve_pro_forma_market_cap};
use crate::engine::scorecard::{ScorecardInputs, evaluate_investment_scorecard};
use crate::ids::AssetId;
use crate::market_data::MarketDataProvider;

use super::catalyst_sizing::build_asset_catalyst_risk;
use super::causal_synthesis::build_offline_program_conviction_tree;
use super::funds::load_latest_fund_quarters;
use super::pipeline::load_cached_usd_fx_rates;
use super::{ApiError, AppState};

pub(super) fn routes<P>() -> Router<AppState<P>>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    Router::new()
        .route("/api/assets/{id}/scorecard", get(get_asset_scorecard::<P>))
        .route(
            "/api/assets/{id}/scorecard/{rule_key}",
            put(put_scorecard_override::<P>).delete(delete_scorecard_override::<P>),
        )
}

#[derive(Deserialize, Default)]
pub(super) struct ScorecardQuery {
    #[serde(default)]
    sync_landscape: bool,
}

#[derive(Deserialize)]
pub(super) struct UpsertScorecardOverrideRequest {
    #[serde(default)]
    status_override: Option<String>,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    named_competitors: Option<String>,
    #[serde(default)]
    cross_moa_note: Option<String>,
    #[serde(default)]
    acquirer_fit_note: Option<String>,
    #[serde(default)]
    competing_p23_trial_count: Option<u32>,
}

/// Pure SQLite-cached builder shared by `GET /api/assets/{id}/scorecard` and CLI
/// `tome research scorecard <SYM>`.
pub(crate) fn build_asset_scorecard(
    store: &Store,
    asset_id: AssetId,
    today: NaiveDate,
    live_landscape_p23: Option<usize>,
) -> Result<InvestmentScorecard, ApiError> {
    build_asset_scorecard_with_ipo(store, asset_id, today, live_landscape_p23, None)
}

/// Variant of `build_asset_scorecard` that reuses a pre-loaded `IpoContext` to avoid
/// repeated bulk SQLite queries inside multi-asset callers (e.g. Discovery Radar).
pub(crate) fn build_asset_scorecard_with_ipo(
    store: &Store,
    asset_id: AssetId,
    today: NaiveDate,
    live_landscape_p23: Option<usize>,
    shared_ipo_ctx: Option<&super::ipo::IpoContext>,
) -> Result<InvestmentScorecard, ApiError> {
    let asset = store
        .get_asset(asset_id)?
        .ok_or_else(|| ApiError::NotFound(format!("asset {asset_id} not found")))?;

    let quote = store.get_cached_quote(asset.market_symbol())?;
    let fundamentals = store.get_cached_fundamentals(asset.market_symbol())?;
    let financials = store.get_biotech_financials(asset_id)?;
    let runway = super::filings::compute_asset_runway_from_store(
        store,
        asset_id,
        &asset.currency().to_string(),
        financials.as_ref(),
        today,
    )?;
    let programs = store.list_drug_programs(asset_id)?;
    let catalysts = store.list_asset_catalysts(asset_id)?;
    let filings = store.list_sec_filings(asset_id, None, Some(100))?;
    let readouts = store.list_asset_readouts(asset_id)?;
    let competitive_matrices = store.list_competitive_matrix_sets()?;

    let mut commercial_models = HashMap::new();
    let mut ip_profiles = HashMap::new();
    for p in &programs {
        let pid = p.id.to_string();
        if let Some((cm, _)) = store.get_program_commercial_model(&pid)? {
            commercial_models.insert(p.id, cm);
        }
        if let Some((ip, _)) = store.get_program_ip_exclusivity(&pid)? {
            ip_profiles.insert(p.id, ip);
        }
    }

    let lead_prog = programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued && p.is_lead)
        .max_by_key(|p| p.stage.rank())
        .or_else(|| {
            programs
                .iter()
                .filter(|p| p.stage != ProgramStage::Discontinued)
                .max_by_key(|p| p.stage.rank())
        });

    let lead_conviction = if let Some(lp) = lead_prog {
        build_offline_program_conviction_tree(store, lp.id).ok()
    } else {
        None
    };

    let (_funds, latest_quarters) = load_latest_fund_quarters(store)?;
    let fund_ownership = if latest_quarters.is_empty() {
        None
    } else {
        let refs: Vec<FundLatestQuarter<'_>> = latest_quarters
            .iter()
            .map(|item| FundLatestQuarter {
                fund: &item.fund,
                summary: &item.summary,
            })
            .collect();
        let shares_out = financials.as_ref().and_then(|f| f.shares_outstanding);
        Some(compute_ticker_fund_ownership(
            asset.id(),
            asset.ticker().as_str(),
            shares_out,
            &refs,
        ))
    };

    let fx = load_cached_usd_fx_rates(store)?;
    let reported_mcap = fundamentals
        .as_ref()
        .and_then(|f| f.market_cap)
        .map(Decimal::from);
    let (effective_mcap, _) = resolve_pro_forma_market_cap(
        reported_mcap,
        quote.as_ref().map(|q| q.price),
        runway.as_ref(),
    );
    let enterprise_value_usd = compute_enterprise_value_usd(
        effective_mcap,
        asset.currency(),
        runway.as_ref().and_then(|r| r.total_cash),
        runway.as_ref().and_then(|r| r.total_debt),
        runway
            .as_ref()
            .map(|r| r.reporting_currency.as_str())
            .or_else(|| financials.as_ref().map(|f| f.reporting_currency.as_str())),
        &fx,
    );

    let cat_risk = build_asset_catalyst_risk(store, asset_id, today)?;
    let up_down_skew = cat_risk
        .catalyst_payoffs
        .iter()
        .filter_map(|p| p.up_down_skew)
        .next();
    let mut financing_flags = Vec::new();
    for p in &cat_risk.catalyst_payoffs {
        for flag in &p.financing_flags {
            if !financing_flags.contains(flag) {
                financing_flags.push(*flag);
            }
        }
    }

    let overrides = store.list_scorecard_overrides(asset_id)?;
    let owned_ipo_ctx;
    let ipo_ctx = match shared_ipo_ctx {
        Some(ctx) => ctx,
        None => {
            owned_ipo_ctx = super::ipo::IpoContext::load(store)?;
            &owned_ipo_ctx
        }
    };
    let ipo_status = ipo_ctx.resolve_for_asset(
        store,
        &asset,
        Some(&filings),
        fund_ownership.as_ref(),
        runway.as_ref().and_then(|r| r.dilution_1y_pct),
        today,
    )?;

    Ok(evaluate_investment_scorecard(&ScorecardInputs {
        asset: &asset,
        today,
        evaluated_at: Utc::now(),
        quote: quote.as_ref(),
        fundamentals: fundamentals.as_ref(),
        financials: financials.as_ref(),
        runway: runway.as_ref(),
        programs: &programs,
        catalysts: &catalysts,
        filings: &filings,
        readouts: &readouts,
        competitive_matrices: &competitive_matrices,
        commercial_models: &commercial_models,
        ip_profiles: &ip_profiles,
        lead_conviction: lead_conviction.as_ref(),
        fund_ownership: fund_ownership.as_ref(),
        enterprise_value_usd,
        up_down_skew,
        financing_flags: &financing_flags,
        landscape_p23_competitor_count: live_landscape_p23,
        overrides: &overrides,
        ipo_status: ipo_status.as_ref(),
    }))
}

async fn get_asset_scorecard<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Query(query): Query<ScorecardQuery>,
) -> Result<Json<InvestmentScorecard>, ApiError> {
    let today = Utc::now().date_naive();
    let mut live_count: Option<usize> = None;

    if query.sync_landscape {
        let (query_opt, own_ncts) = {
            let store = state.lock_store()?;
            if store.get_asset(asset_id)?.is_none() {
                return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
            }
            let programs = store.list_drug_programs(asset_id)?;
            let own_ncts: HashSet<String> = store
                .list_clinical_trials(asset_id)?
                .into_iter()
                .map(|t| t.nct_id.to_ascii_uppercase())
                .collect();
            let lead_prog = programs
                .iter()
                .filter(|p| p.stage != ProgramStage::Discontinued && p.is_lead)
                .max_by_key(|p| p.stage.rank())
                .or_else(|| {
                    programs
                        .iter()
                        .filter(|p| p.stage != ProgramStage::Discontinued)
                        .max_by_key(|p| p.stage.rank())
                });
            let q = if let Some(lp) = lead_prog {
                let symbols: Vec<String> = store
                    .list_targets_for_program(lp.id)?
                    .into_iter()
                    .map(|b| b.hgnc_symbol)
                    .filter(|s| !s.trim().is_empty())
                    .collect();
                let cond = lp.indication.trim().to_string();
                let terms = if !symbols.is_empty() {
                    symbols.join(" OR ")
                } else {
                    lp.mechanism_of_action.trim().to_string()
                };
                if cond.is_empty() && terms.is_empty() {
                    None
                } else {
                    Some(LandscapeQuery {
                        condition: cond,
                        terms,
                        statuses: vec![
                            "RECRUITING".into(),
                            "ACTIVE_NOT_RECRUITING".into(),
                            "NOT_YET_RECRUITING".into(),
                            "ENROLLING_BY_INVITATION".into(),
                        ],
                        phases: vec!["PHASE2".into(), "PHASE3".into()],
                        limit: 50,
                    })
                }
            } else {
                None
            };
            (q, own_ncts)
        };

        if let Some(lq) = query_opt
            && let Ok(hits) = state.research.clinical_trials.search_landscape(&lq).await
        {
            let count = hits
                .iter()
                .filter(|h| !own_ncts.contains(&h.nct_id.to_ascii_uppercase()))
                .count();
            live_count = Some(count);

            let store = state.lock_store()?;
            let existing = store
                .list_scorecard_overrides(asset_id)?
                .remove(&ScorecardRuleKey::Rule6MinimalCompetition);
            let updated = ScorecardRuleOverride {
                asset_id,
                rule_key: ScorecardRuleKey::Rule6MinimalCompetition,
                status_override: existing.as_ref().and_then(|e| e.status_override),
                rationale: existing
                    .as_ref()
                    .map(|e| e.rationale.clone())
                    .unwrap_or_default(),
                named_competitors: existing.as_ref().and_then(|e| e.named_competitors.clone()),
                cross_moa_note: existing.as_ref().and_then(|e| e.cross_moa_note.clone()),
                acquirer_fit_note: existing.as_ref().and_then(|e| e.acquirer_fit_note.clone()),
                competing_p23_trial_count: u32::try_from(count).ok(),
                updated_at: Utc::now(),
            };
            store.upsert_scorecard_override(&updated)?;
        }
    }

    let store = state.lock_store()?;
    let sc = build_asset_scorecard(&store, asset_id, today, live_count)?;
    Ok(Json(sc))
}

async fn put_scorecard_override<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((asset_id, rule_key_raw)): Path<(AssetId, String)>,
    Json(req): Json<UpsertScorecardOverrideRequest>,
) -> Result<Json<InvestmentScorecard>, ApiError> {
    let rule_key = ScorecardRuleKey::from_str(&rule_key_raw).map_err(ApiError::BadRequest)?;
    let status_override = req
        .status_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(RuleStatus::from_str)
        .transpose()
        .map_err(ApiError::BadRequest)?;

    let clean_opt = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    let store = state.lock_store()?;
    if store.get_asset(asset_id)?.is_none() {
        return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
    }

    let existing = store.list_scorecard_overrides(asset_id)?.remove(&rule_key);

    let ov = ScorecardRuleOverride {
        asset_id,
        rule_key,
        status_override,
        rationale: req.rationale.trim().to_string(),
        named_competitors: clean_opt(req.named_competitors),
        cross_moa_note: clean_opt(req.cross_moa_note),
        acquirer_fit_note: clean_opt(req.acquirer_fit_note),
        competing_p23_trial_count: req
            .competing_p23_trial_count
            .or_else(|| existing.and_then(|e| e.competing_p23_trial_count)),
        updated_at: Utc::now(),
    };
    store.upsert_scorecard_override(&ov)?;

    let sc = build_asset_scorecard(&store, asset_id, Utc::now().date_naive(), None)?;
    Ok(Json(sc))
}

async fn delete_scorecard_override<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((asset_id, rule_key_raw)): Path<(AssetId, String)>,
) -> Result<Json<InvestmentScorecard>, ApiError> {
    let rule_key = ScorecardRuleKey::from_str(&rule_key_raw).map_err(ApiError::BadRequest)?;
    let store = state.lock_store()?;
    if store.get_asset(asset_id)?.is_none() {
        return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
    }

    if rule_key == ScorecardRuleKey::Rule6MinimalCompetition
        && let Some(existing) = store.list_scorecard_overrides(asset_id)?.remove(&rule_key)
        && let Some(cached_count) = existing.competing_p23_trial_count
    {
        let cleared = ScorecardRuleOverride {
            asset_id,
            rule_key,
            status_override: None,
            rationale: String::new(),
            named_competitors: None,
            cross_moa_note: None,
            acquirer_fit_note: None,
            competing_p23_trial_count: Some(cached_count),
            updated_at: Utc::now(),
        };
        store.upsert_scorecard_override(&cleared)?;
    } else {
        store.delete_scorecard_override(asset_id, rule_key)?;
    }

    let sc = build_asset_scorecard(&store, asset_id, Utc::now().date_naive(), None)?;
    Ok(Json(sc))
}
