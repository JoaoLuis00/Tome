use std::collections::{BTreeSet, HashMap, HashSet};
use std::str::FromStr;

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;

use crate::app::storage::{CatalystFilter, Store};
use crate::domain::asset::{Asset, Currency};
use crate::domain::moa_exposure::{
    BiologicalShockKind, BiologicalShockResult, BiologicalShockSpec, PortfolioMoaExposure,
    TradeMoaOverlapCheck,
};
use crate::domain::research::{CatalystOutcome, ProgramStage};
use crate::domain::target_biology::{BiologicalTarget, TargetActionType};
use crate::engine::catalyst_valuation::parse_binary_risk_settings;
use crate::engine::clinical_evidence::infer_therapeutic_area;
use crate::engine::moa_exposure::{
    HoldingMoaInput, ProgramExposureInput, ProgramTargetExposureInput, RivalCatalystInput,
    compute_portfolio_moa_exposure, evaluate_trade_moa_impact, simulate_biological_shock,
};
use crate::engine::portfolio_engine::build_holdings;
use crate::engine::research::{
    compute_pipeline_valuation_with_evidence, resolve_pro_forma_market_cap,
};
use crate::ids::{AssetId, BiologicalTargetId, CatalystId, DrugProgramId, PortfolioId};
use crate::market_data::{FxRates, MarketDataProvider};

use super::clinical_evidence::BulkEvidenceCache;
use super::pipeline::load_cached_usd_fx_rates;
use super::{ApiError, AppState, opt_trimmed, require_asset, require_portfolio};

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
    Router::new()
        .route(
            "/api/portfolios/{id}/moa-exposure",
            get(get_portfolio_moa_exposure::<P>),
        )
        .route(
            "/api/portfolios/{id}/moa-stress-test",
            post(post_portfolio_moa_stress_test::<P>),
        )
        .route(
            "/api/portfolios/{id}/trade-moa-check",
            post(post_trade_moa_check::<P>),
        )
}

fn convert_to_usd(amount: Decimal, currency: Currency, fx: &FxRates) -> Decimal {
    fx.rate(currency, Currency::Usd)
        .map_or(amount, |r| amount * r)
}

fn convert_code_to_usd(amount: Decimal, code: &str, fx: &FxRates) -> Decimal {
    match code.trim().to_ascii_uppercase().as_str() {
        "EUR" => convert_to_usd(amount, Currency::Eur, fx),
        "GBP" => convert_to_usd(amount, Currency::Gbp, fx),
        "CHF" => convert_to_usd(amount, Currency::Chf, fx),
        "JPY" => convert_to_usd(amount, Currency::Jpy, fx),
        _ => amount,
    }
}

fn compute_cash_to_mcap_ratio(
    store: &Store,
    asset: &Asset,
    fin: Option<&crate::domain::research::BiotechFinancials>,
    spot_price: Option<Decimal>,
    reported_mcap: Option<Decimal>,
    fx: &FxRates,
    today: NaiveDate,
) -> Option<Decimal> {
    let runway = super::filings::compute_asset_runway_from_store(
        store,
        asset.id(),
        &asset.currency().to_string(),
        fin,
        today,
    )
    .ok()
    .flatten()?;
    let nc_usd = convert_code_to_usd(runway.net_cash?, &runway.reporting_currency, fx);
    let (eff_mcap, _) = resolve_pro_forma_market_cap(reported_mcap, spot_price, Some(&runway));
    let mcap_usd = convert_to_usd(eff_mcap?, asset.currency(), fx);
    (mcap_usd > Decimal::ZERO).then(|| (nc_usd / mcap_usd).clamp(Decimal::ZERO, Decimal::ONE))
}

fn target_pathways(target: &BiologicalTarget) -> Vec<String> {
    let mut set = BTreeSet::new();
    if let Some(p) = opt_trimmed(target.pathway.as_deref()) {
        set.insert(p);
    }
    if let Some(ref prof) = target.open_targets_profile {
        for pw in &prof.pathways {
            if let Some(term) =
                opt_trimmed(pw.top_level_term.as_deref()).or_else(|| opt_trimmed(Some(&pw.pathway)))
            {
                set.insert(term);
            }
        }
    }
    set.into_iter().collect()
}

#[allow(clippy::too_many_arguments)]
fn build_holding_input_for_asset(
    asset: &Asset,
    market_value_usd: Decimal,
    cash_to_mcap_ratio: Option<Decimal>,
    programs: &[crate::domain::research::DrugProgram],
    trials: &[crate::domain::research::ClinicalTrial],
    catalysts: Vec<crate::domain::research::Catalyst>,
    evidence_cache: &mut BulkEvidenceCache,
    targets_by_id: &HashMap<BiologicalTargetId, BiologicalTarget>,
    links_by_program: &HashMap<DrugProgramId, Vec<(BiologicalTargetId, TargetActionType)>>,
) -> HoldingMoaInput {
    let ev = evidence_cache.assemble_for_asset(asset.id(), programs, trials);
    let pipe = compute_pipeline_valuation_with_evidence(programs, None, &ev.calibrations);
    let val_map: HashMap<DrugProgramId, Option<Decimal>> = pipe
        .programs
        .iter()
        .map(|pv| {
            (
                pv.program_id,
                pv.evidence_estimated_value_usd.or(pv.estimated_value_usd),
            )
        })
        .collect();

    let prog_inputs = programs
        .iter()
        .map(|p| {
            let ta = p
                .therapeutic_area
                .unwrap_or_else(|| infer_therapeutic_area(&p.indication));
            let targets = links_by_program
                .get(&p.id)
                .into_iter()
                .flatten()
                .filter_map(|(tid, action)| {
                    let t = targets_by_id.get(tid)?;
                    Some(ProgramTargetExposureInput {
                        hgnc_symbol: t.hgnc_symbol.clone(),
                        target_name: t.name.clone(),
                        action_type: *action,
                        pathways: target_pathways(t),
                    })
                })
                .collect();
            ProgramExposureInput {
                program_id: p.id,
                name: p.name.clone(),
                modality: p.modality,
                therapeutic_area: ta,
                stage: p.stage,
                is_lead: p.is_lead,
                estimated_value_usd: val_map.get(&p.id).copied().flatten(),
                targets,
            }
        })
        .collect();

    HoldingMoaInput {
        asset_id: asset.id(),
        ticker: asset.ticker().as_str().to_string(),
        market_value_usd,
        cash_to_mcap_ratio,
        programs: prog_inputs,
        upcoming_catalysts: catalysts,
    }
}

struct LoadedPortfolioMoaContext {
    total_nav_usd: Decimal,
    holdings: Vec<HoldingMoaInput>,
    rivals: Vec<RivalCatalystInput>,
    targets_by_id: HashMap<BiologicalTargetId, BiologicalTarget>,
    links_by_program: HashMap<DrugProgramId, Vec<(BiologicalTargetId, TargetActionType)>>,
    evidence_cache: BulkEvidenceCache,
    fx: FxRates,
}

fn load_portfolio_moa_context(
    store: &Store,
    portfolio_id: PortfolioId,
    today: NaiveDate,
) -> Result<LoadedPortfolioMoaContext, ApiError> {
    let _portfolio = require_portfolio(store, portfolio_id)?;
    let txs = store.list_transactions(Some(portfolio_id), None)?;
    let positions = build_holdings(&txs)?;
    let fx = load_cached_usd_fx_rates(store)?;
    let assets: HashMap<AssetId, Asset> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a))
        .collect();
    let symbols: Vec<String> = assets
        .values()
        .map(|a| a.market_symbol().trim().to_ascii_uppercase())
        .collect();
    let quote_map = store.list_cached_quotes_by_symbols(&symbols)?;
    let fundamentals_map = store.list_cached_fundamentals_by_symbols(&symbols)?;
    let mut programs_by_asset = store.list_all_drug_programs_grouped()?;
    let mut trials_by_asset = store.list_all_clinical_trials_grouped()?;
    let mut evidence_cache = BulkEvidenceCache::load(store)?;
    let targets_by_id: HashMap<BiologicalTargetId, BiologicalTarget> = store
        .list_biological_targets()?
        .into_iter()
        .map(|t| (t.id, t))
        .collect();
    let mut links_by_program: HashMap<DrugProgramId, Vec<(BiologicalTargetId, TargetActionType)>> =
        HashMap::new();
    for link in store.list_all_program_target_links()? {
        links_by_program
            .entry(link.program_id)
            .or_default()
            .push((link.target_id, link.action_type));
    }
    let fin_map: HashMap<AssetId, _> = store
        .list_biotech_financials()?
        .into_iter()
        .map(|f| (f.asset_id, f))
        .collect();
    let mut cats_by_asset: HashMap<AssetId, Vec<_>> = HashMap::new();
    for c in store.list_catalysts(&CatalystFilter {
        outcome: Some(CatalystOutcome::Upcoming),
        from_date: Some(today),
        to_date: Some(today + chrono::Duration::days(180)),
        ..Default::default()
    })? {
        cats_by_asset.entry(c.asset_id).or_default().push(c);
    }

    let mut total_nav_usd = Decimal::ZERO;
    let mut holdings = Vec::new();
    let mut held_ids = HashSet::new();
    let mut held_targets = HashSet::new();

    for (asset_id, pos) in positions {
        if !pos.is_open() {
            continue;
        }
        let Some(asset) = assets.get(&asset_id) else {
            continue;
        };
        held_ids.insert(asset_id);
        let sym_key = asset.market_symbol().trim().to_ascii_uppercase();
        let unit_price = quote_map
            .get(&sym_key)
            .map(|q| q.price)
            .or_else(|| {
                store
                    .get_cached_price(asset.market_symbol())
                    .ok()
                    .flatten()
                    .map(|p| p.price)
            })
            .unwrap_or_else(|| pos.average_cost());
        let mv_usd =
            convert_to_usd(pos.quantity() * unit_price, asset.currency(), &fx).max(Decimal::ZERO);
        total_nav_usd += mv_usd;

        let mcap = fundamentals_map
            .get(&sym_key)
            .and_then(|f| f.market_cap)
            .map(Decimal::from);
        let cash_ratio = compute_cash_to_mcap_ratio(
            store,
            asset,
            fin_map.get(&asset_id),
            Some(unit_price),
            mcap,
            &fx,
            today,
        );
        let progs = programs_by_asset.remove(&asset_id).unwrap_or_default();
        let trials = trials_by_asset.remove(&asset_id).unwrap_or_default();
        let cats = cats_by_asset.remove(&asset_id).unwrap_or_default();
        let h_input = build_holding_input_for_asset(
            asset,
            mv_usd,
            cash_ratio,
            &progs,
            &trials,
            cats,
            &mut evidence_cache,
            &targets_by_id,
            &links_by_program,
        );
        for p in &h_input.programs {
            if p.stage != ProgramStage::Discontinued {
                for t in &p.targets {
                    held_targets.insert(t.hgnc_symbol.to_ascii_uppercase());
                }
            }
        }
        holdings.push(h_input);
    }

    let mut rivals = Vec::new();
    for (rival_id, rival_cats) in cats_by_asset {
        if held_ids.contains(&rival_id) {
            continue;
        }
        let Some(rival_asset) = assets.get(&rival_id) else {
            continue;
        };
        let rival_progs = programs_by_asset.get(&rival_id);
        for cat in rival_cats {
            let mut shared = BTreeSet::new();
            for p in rival_progs.into_iter().flatten() {
                if cat.program_id.is_some_and(|pid| pid != p.id) {
                    continue;
                }
                for (tid, _) in links_by_program.get(&p.id).into_iter().flatten() {
                    if let Some(t) = targets_by_id.get(tid) {
                        let sym = t.hgnc_symbol.to_ascii_uppercase();
                        if held_targets.contains(&sym) {
                            shared.insert(sym);
                        }
                    }
                }
            }
            if !shared.is_empty() {
                rivals.push(RivalCatalystInput {
                    catalyst: cat,
                    asset_id: rival_id,
                    ticker: rival_asset.ticker().as_str().to_string(),
                    shared_targets: shared.into_iter().collect(),
                });
            }
        }
    }

    Ok(LoadedPortfolioMoaContext {
        total_nav_usd,
        holdings,
        rivals,
        targets_by_id,
        links_by_program,
        evidence_cache,
        fx,
    })
}

pub(crate) fn build_portfolio_moa_exposure(
    store: &Store,
    portfolio_id: PortfolioId,
    today: NaiveDate,
) -> Result<PortfolioMoaExposure, ApiError> {
    let ctx = load_portfolio_moa_context(store, portfolio_id, today)?;
    Ok(compute_portfolio_moa_exposure(
        portfolio_id,
        ctx.total_nav_usd,
        &ctx.holdings,
        &ctx.rivals,
        today,
    ))
}

async fn get_portfolio_moa_exposure<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
) -> Result<Json<PortfolioMoaExposure>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(build_portfolio_moa_exposure(
        &store,
        portfolio_id,
        Utc::now().date_naive(),
    )?))
}

async fn post_portfolio_moa_stress_test<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
    Json(spec): Json<BiologicalShockSpec>,
) -> Result<Json<BiologicalShockResult>, ApiError> {
    if spec.key.trim().is_empty() {
        return Err(ApiError::BadRequest("shock key cannot be empty".into()));
    }
    let today = Utc::now().date_naive();
    let store = state.lock_store()?;
    let ctx = load_portfolio_moa_context(&store, portfolio_id, today)?;
    let settings = parse_binary_risk_settings(&store.list_settings()?);
    let mut effective_spec = spec.clone();
    let mut resolved_label = None;

    if spec.kind == BiologicalShockKind::RivalReadoutMiss
        && let Ok(cat_id) = CatalystId::from_str(spec.key.trim())
        && let Some(cat) = store.get_catalyst(cat_id)?
    {
        let mut symbols = BTreeSet::new();
        for p in store.list_drug_programs(cat.asset_id)? {
            if cat.program_id.is_some_and(|pid| pid != p.id) {
                continue;
            }
            for (tid, _) in ctx.links_by_program.get(&p.id).into_iter().flatten() {
                if let Some(t) = ctx.targets_by_id.get(tid) {
                    symbols.insert(t.hgnc_symbol.to_ascii_uppercase());
                }
            }
        }
        if !symbols.is_empty() {
            let joined: Vec<String> = symbols.into_iter().collect();
            effective_spec.key = joined.join(",");
            let ticker = store
                .get_asset(cat.asset_id)?
                .map(|a| a.ticker().as_str().to_string())
                .unwrap_or_else(|| "Rival".into());
            resolved_label = Some(format!(
                "Rival readout miss — {ticker}: {} ({})",
                cat.title,
                joined.join(", ")
            ));
        }
    }

    let mut res = simulate_biological_shock(
        ctx.total_nav_usd,
        &ctx.holdings,
        &effective_spec,
        settings.post_miss_cash_haircut_pct,
    );
    if let Some(label) = resolved_label {
        res.shock_label = label;
    }
    Ok(Json(res))
}

#[derive(Deserialize)]
struct TradeMoaCheckRequest {
    #[serde(default)]
    asset_id: Option<AssetId>,
    #[serde(default)]
    symbol: Option<String>,
    #[serde(with = "rust_decimal::serde::str")]
    notional_usd: Decimal,
}

async fn post_trade_moa_check<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(portfolio_id): Path<PortfolioId>,
    Json(req): Json<TradeMoaCheckRequest>,
) -> Result<Json<TradeMoaOverlapCheck>, ApiError> {
    if req.notional_usd < Decimal::ZERO {
        return Err(ApiError::BadRequest(
            "notional_usd cannot be negative".into(),
        ));
    }
    let today = Utc::now().date_naive();
    let store = state.lock_store()?;
    let mut ctx = load_portfolio_moa_context(&store, portfolio_id, today)?;

    let asset = if let Some(aid) = req.asset_id {
        require_asset(&store, aid)?
    } else if let Some(trimmed) = opt_trimmed(req.symbol.as_deref()) {
        store
            .list_assets()?
            .into_iter()
            .find(|a| {
                a.ticker().as_str().eq_ignore_ascii_case(&trimmed)
                    || a.yahoo_symbol()
                        .is_some_and(|y| y.eq_ignore_ascii_case(&trimmed))
            })
            .ok_or_else(|| ApiError::NotFound(format!("asset '{trimmed}' not found")))?
    } else {
        return Err(ApiError::BadRequest(
            "asset_id or symbol is required".into(),
        ));
    };

    let cid = asset.id();
    let progs = store.list_drug_programs(cid)?;
    let trials = store.list_clinical_trials(cid)?;
    let fin = store.get_biotech_financials(cid)?;
    let mcap = store
        .get_cached_fundamentals(asset.market_symbol())
        .ok()
        .flatten()
        .and_then(|f| f.market_cap)
        .map(Decimal::from);
    let spot = store
        .get_cached_quote(asset.market_symbol())
        .ok()
        .flatten()
        .map(|q| q.price);
    let cash_ratio =
        compute_cash_to_mcap_ratio(&store, &asset, fin.as_ref(), spot, mcap, &ctx.fx, today);
    let candidate = build_holding_input_for_asset(
        &asset,
        req.notional_usd,
        cash_ratio,
        &progs,
        &trials,
        Vec::new(),
        &mut ctx.evidence_cache,
        &ctx.targets_by_id,
        &ctx.links_by_program,
    );
    Ok(Json(evaluate_trade_moa_impact(
        portfolio_id,
        ctx.total_nav_usd,
        &ctx.holdings,
        &candidate,
        req.notional_usd,
        today,
    )))
}
