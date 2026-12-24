//! Phase 8A REST handlers: Reverse-Implied MoA Valuation, Financing Traps,
//! Binary Catalyst Payoff/Sizing, and Binary Risk Settings (Feature #3).

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::app::storage::Store;
use crate::domain::asset::Currency;
use crate::domain::catalyst_valuation::{
    BinaryRiskSettings, CatalystPayoffProfile, ImpliedMoaValuation, MispricingSignal,
    SETTING_FRACTIONAL_KELLY, SETTING_MAX_BINARY_LOSS_PCT, SETTING_POST_MISS_CASH_HAIRCUT_PCT,
};
use crate::domain::research::CatalystOutcome;
use crate::engine::catalyst_valuation::{
    compute_catalyst_payoff, detect_mispricing_signals, parse_binary_risk_settings,
    solve_implied_moa_valuation, validate_binary_risk_settings,
};
use crate::engine::research::{compute_enterprise_value_usd, resolve_pro_forma_market_cap};
use crate::ids::AssetId;
use crate::market_data::MarketDataProvider;

use super::clinical_evidence::assemble_asset_program_evidence;
use super::pipeline::load_cached_usd_fx_rates;
use super::{ApiError, AppState};

pub(super) fn routes<P>() -> Router<AppState<P>>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    Router::new()
        .route(
            "/api/assets/{id}/catalyst-risk",
            get(get_asset_catalyst_risk::<P>),
        )
        .route(
            "/api/settings/binary-risk",
            get(get_binary_risk_settings::<P>).put(put_binary_risk_settings::<P>),
        )
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AssetCatalystRiskResponse {
    pub asset_id: AssetId,
    pub settings: BinaryRiskSettings,
    pub implied_valuation: ImpliedMoaValuation,
    pub catalyst_payoffs: Vec<CatalystPayoffProfile>,
    pub mispricing_signals: Vec<MispricingSignal>,
    pub smart_money_filing_age_days: Option<i64>,
}

/// Pure SQLite-cached assembly shared by the REST endpoint and CLI `tome research risk`.
pub(crate) fn build_asset_catalyst_risk(
    store: &Store,
    asset_id: AssetId,
    today: NaiveDate,
) -> Result<AssetCatalystRiskResponse, ApiError> {
    let asset = store
        .get_asset(asset_id)?
        .ok_or_else(|| ApiError::NotFound(format!("asset {asset_id} not found")))?;

    let db_settings = store.list_settings()?;
    let settings = parse_binary_risk_settings(&db_settings);

    let programs = store.list_drug_programs(asset_id)?;
    let evidence = assemble_asset_program_evidence(store, asset_id, &programs)?;
    let financials = store.get_biotech_financials(asset_id)?;
    let runway = super::filings::compute_asset_runway_from_store(
        store,
        asset_id,
        &asset.currency().to_string(),
        financials.as_ref(),
        today,
    )?;
    let catalysts = store.list_asset_catalysts(asset_id)?;
    let filings = store.list_sec_filings(asset_id, None, Some(100))?;
    let revisions = store.list_trial_revisions_for_asset(asset_id)?;
    let fx = load_cached_usd_fx_rates(store)?;

    let quote = store.get_cached_quote(asset.market_symbol())?;
    let fundamentals = store.get_cached_fundamentals(asset.market_symbol())?;
    let mcap_raw = fundamentals
        .as_ref()
        .and_then(|f| f.market_cap)
        .map(Decimal::from);
    let (effective_mcap, _) =
        resolve_pro_forma_market_cap(mcap_raw, quote.as_ref().map(|q| q.price), runway.as_ref());
    let mcap_usd = effective_mcap.and_then(|m| {
        fx.rate(asset.currency(), Currency::Usd)
            .map(|r| (m * r).round_dp(2))
    });
    let ev_usd = compute_enterprise_value_usd(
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

    let implied_valuation = solve_implied_moa_valuation(
        ev_usd,
        runway.as_ref(),
        &programs,
        &evidence.calibrations,
        &catalysts,
        &revisions,
        today,
        &settings,
    );

    let catalyst_payoffs: Vec<CatalystPayoffProfile> = catalysts
        .iter()
        .filter(|c| c.outcome == CatalystOutcome::Upcoming)
        .map(|cat| {
            compute_catalyst_payoff(
                cat,
                &programs,
                &evidence.calibrations,
                mcap_usd,
                ev_usd,
                runway.as_ref(),
                &filings,
                &revisions,
                today,
                &settings,
            )
        })
        .collect();

    let smart_money_filing_age_days = store
        .list_all_fund_13f_filings()?
        .into_iter()
        .map(|f| f.filing_date)
        .max()
        .map(|d| (today - d).num_days().max(0));

    let fund_counts = super::funds::compute_matrix_fund_counts(
        store,
        &[(asset_id, asset.ticker().as_str().to_string())],
    )?;
    let added_count = fund_counts.get(&asset_id).map_or(0, |(_, a)| *a);
    let top_flags = catalyst_payoffs
        .first()
        .map(|p| p.financing_flags.as_slice())
        .unwrap_or(&[]);

    let mispricing_signals = detect_mispricing_signals(
        ev_usd,
        &implied_valuation,
        top_flags,
        added_count,
        smart_money_filing_age_days,
    );

    Ok(AssetCatalystRiskResponse {
        asset_id,
        settings,
        implied_valuation,
        catalyst_payoffs,
        mispricing_signals,
        smart_money_filing_age_days,
    })
}

async fn get_asset_catalyst_risk<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<AssetCatalystRiskResponse>, ApiError> {
    let today = Utc::now().date_naive();
    let store = state.lock_store()?;
    let resp = build_asset_catalyst_risk(&store, asset_id, today)?;
    Ok(Json(resp))
}

async fn get_binary_risk_settings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<BinaryRiskSettings>, ApiError> {
    let store = state.lock_store()?;
    let db = store.list_settings()?;
    Ok(Json(parse_binary_risk_settings(&db)))
}

#[derive(Deserialize)]
struct PutBinaryRiskSettingsRequest {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    post_miss_cash_haircut_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    fractional_kelly: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    max_binary_loss_pct: Option<Decimal>,
}

async fn put_binary_risk_settings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<PutBinaryRiskSettingsRequest>,
) -> Result<Json<BinaryRiskSettings>, ApiError> {
    let store = state.lock_store()?;
    let mut current = parse_binary_risk_settings(&store.list_settings()?);
    if let Some(v) = req.post_miss_cash_haircut_pct {
        current.post_miss_cash_haircut_pct = v.round_dp(1);
    }
    if let Some(v) = req.fractional_kelly {
        current.fractional_kelly = v.round_dp(2);
    }
    if let Some(v) = req.max_binary_loss_pct {
        current.max_binary_loss_pct = v.round_dp(2);
    }
    validate_binary_risk_settings(&current).map_err(ApiError::BadRequest)?;

    store.set_setting(
        SETTING_POST_MISS_CASH_HAIRCUT_PCT,
        &current.post_miss_cash_haircut_pct.to_string(),
    )?;
    store.set_setting(
        SETTING_FRACTIONAL_KELLY,
        &current.fractional_kelly.to_string(),
    )?;
    store.set_setting(
        SETTING_MAX_BINARY_LOSS_PCT,
        &current.max_binary_loss_pct.to_string(),
    )?;

    Ok(Json(current))
}
