//! Phase 8B Feature #1 REST handlers: MoA Inflection & White-Space Radar
//! and BiologicalTarget genetic directionality verification.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::extract::{Path, Query, State};
use axum::routing::{get, patch};
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::app::storage::Store;
use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::moa_radar::{TargetRadarPoint, TargetRadarResponse};
use crate::domain::research::{ClinicalTrialSearchHit, DrugProgram, LandscapeQuery};
use crate::domain::target_biology::{BiologicalTarget, GeneticDirectionality};
use crate::engine::clinical_evidence::infer_therapeutic_area;
use crate::engine::moa_radar::{MoaRadarInput, score_moa_white_space};
use crate::ids::{AssetId, BiologicalTargetId, DrugProgramId};
use crate::market_data::MarketDataProvider;

use super::{ApiError, AppState};

pub(super) fn routes<P>() -> Router<AppState<P>>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    Router::new()
        .route("/api/targets/radar", get(get_targets_radar::<P>))
        .route(
            "/api/targets/{id}/directionality",
            patch(patch_target_directionality::<P>),
        )
}

#[derive(Debug, Deserialize)]
struct RadarQueryParams {
    #[serde(default)]
    ta: Option<String>,
    #[serde(default)]
    refresh_crowding: Option<bool>,
}

struct TargetRadarContext {
    target: BiologicalTarget,
    indication_hints: Vec<String>,
    inferred_ta: TherapeuticArea,
    tracked_program_count: usize,
    linked_tickers: Vec<String>,
}

fn collect_radar_contexts(store: &Store) -> Result<Vec<TargetRadarContext>, ApiError> {
    let targets = store.list_biological_targets()?;
    let links = store.list_all_program_target_links()?;
    let programs_grouped = store.list_all_drug_programs_grouped()?;
    let assets = store.list_assets()?;

    let ticker_by_asset: HashMap<AssetId, String> = assets
        .into_iter()
        .map(|a| (a.id(), a.ticker().as_str().to_string()))
        .collect();

    let mut program_by_id: HashMap<DrugProgramId, DrugProgram> = HashMap::new();
    for progs in programs_grouped.into_values() {
        for p in progs {
            program_by_id.insert(p.id, p);
        }
    }

    let mut programs_by_target: HashMap<BiologicalTargetId, Vec<&DrugProgram>> = HashMap::new();
    for link in &links {
        if let Some(prog) = program_by_id.get(&link.program_id) {
            programs_by_target
                .entry(link.target_id)
                .or_default()
                .push(prog);
        }
    }

    let mut contexts = Vec::with_capacity(targets.len());
    for target in targets {
        let linked_progs = programs_by_target
            .get(&target.id)
            .cloned()
            .unwrap_or_default();
        let tracked_program_count = linked_progs.len();
        let mut indication_hints = Vec::new();
        let mut tickers_set: HashSet<String> = HashSet::new();
        let mut inferred_ta: Option<TherapeuticArea> = None;

        for prog in &linked_progs {
            let ind = prog.indication.trim();
            if !ind.is_empty() {
                if inferred_ta.is_none() {
                    let ta = prog
                        .therapeutic_area
                        .unwrap_or_else(|| infer_therapeutic_area(ind));
                    if ta != TherapeuticArea::Other {
                        inferred_ta = Some(ta);
                    }
                }
                indication_hints.push(ind.to_string());
            } else if inferred_ta.is_none()
                && let Some(ta) = prog.therapeutic_area
            {
                inferred_ta = Some(ta);
            }
            if let Some(tk) = ticker_by_asset.get(&prog.asset_id) {
                tickers_set.insert(tk.clone());
            }
        }

        // Fall back to top Open Targets associated disease when no linked program gives a TA
        if inferred_ta.is_none()
            && let Some(top_disease) = target
                .open_targets_profile
                .as_ref()
                .and_then(|p| p.associated_diseases.first())
        {
            inferred_ta = Some(infer_therapeutic_area(&top_disease.disease_name));
        }

        let mut linked_tickers: Vec<String> = tickers_set.into_iter().collect();
        linked_tickers.sort();

        contexts.push(TargetRadarContext {
            target,
            indication_hints,
            inferred_ta: inferred_ta.unwrap_or(TherapeuticArea::Other),
            tracked_program_count,
            linked_tickers,
        });
    }

    Ok(contexts)
}

fn score_contexts(
    contexts: &[TargetRadarContext],
    ta_filter: Option<TherapeuticArea>,
    live_trials_by_target: &HashMap<BiologicalTargetId, Vec<ClinicalTrialSearchHit>>,
) -> TargetRadarResponse {
    let mut points: Vec<TargetRadarPoint> = Vec::new();

    for ctx in contexts {
        if let Some(req_ta) = ta_filter
            && ctx.inferred_ta != req_ta
            && ctx.inferred_ta != TherapeuticArea::Other
        {
            continue;
        }
        let effective_ta = ta_filter.unwrap_or(ctx.inferred_ta);
        let live_hits = live_trials_by_target.get(&ctx.target.id).map(Vec::as_slice);

        points.push(score_moa_white_space(MoaRadarInput {
            target: &ctx.target,
            indication_hints: &ctx.indication_hints,
            therapeutic_area: effective_ta,
            live_ctgov_trials: live_hits,
            tracked_program_count: ctx.tracked_program_count,
            linked_tickers: ctx.linked_tickers.clone(),
        }));
    }

    points.sort_by(|a, b| {
        b.white_space_score
            .cmp(&a.white_space_score)
            .then_with(|| b.causal_biology_score.cmp(&a.causal_biology_score))
            .then_with(|| a.hgnc_symbol.cmp(&b.hgnc_symbol))
    });

    TargetRadarResponse {
        computed_at: Utc::now(),
        therapeutic_area: ta_filter,
        points,
    }
}

/// Offline-safe MoA White-Space Radar builder shared by HTTP and CLI (`tome research targets-radar`).
pub(crate) fn build_offline_targets_radar(
    store: &Store,
    ta_filter: Option<TherapeuticArea>,
) -> Result<TargetRadarResponse, ApiError> {
    let contexts = collect_radar_contexts(store)?;
    Ok(score_contexts(&contexts, ta_filter, &HashMap::new()))
}

async fn get_targets_radar<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(params): Query<RadarQueryParams>,
) -> Result<Json<TargetRadarResponse>, ApiError> {
    let ta_filter = params
        .ta
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        .map(|raw| {
            TherapeuticArea::from_str(raw)
                .map_err(|_| ApiError::BadRequest(format!("invalid therapeutic area '{raw}'")))
        })
        .transpose()?;

    let refresh_crowding = params.refresh_crowding.unwrap_or(false);

    // Collect DB state synchronously and release mutex before any async CT.gov calls.
    let contexts = {
        let store = state.lock_store()?;
        collect_radar_contexts(&store)?
    };

    let mut live_trials_by_target: HashMap<BiologicalTargetId, Vec<ClinicalTrialSearchHit>> =
        HashMap::new();
    if refresh_crowding {
        for ctx in &contexts {
            if let Some(req_ta) = ta_filter
                && ctx.inferred_ta != req_ta
                && ctx.inferred_ta != TherapeuticArea::Other
            {
                continue;
            }
            let query = LandscapeQuery {
                condition: String::new(),
                terms: ctx.target.hgnc_symbol.clone(),
                statuses: vec![
                    "RECRUITING".into(),
                    "ACTIVE_NOT_RECRUITING".into(),
                    "NOT_YET_RECRUITING".into(),
                ],
                phases: vec![],
                limit: 50,
            };
            if let Ok(hits) = state
                .research
                .clinical_trials
                .search_landscape(&query)
                .await
            {
                live_trials_by_target.insert(ctx.target.id, hits);
            }
        }
    }

    let response = score_contexts(&contexts, ta_filter, &live_trials_by_target);
    Ok(Json(response))
}

#[derive(Debug, Deserialize)]
struct PatchDirectionalityBody {
    directionality_verified: Option<GeneticDirectionality>,
}

#[derive(Debug, Serialize)]
struct PatchDirectionalityResponse {
    target_id: BiologicalTargetId,
    hgnc_symbol: String,
    directionality_verified: Option<GeneticDirectionality>,
}

async fn patch_target_directionality<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(target_id): Path<BiologicalTargetId>,
    Json(body): Json<PatchDirectionalityBody>,
) -> Result<Json<PatchDirectionalityResponse>, ApiError> {
    let store = state.lock_store()?;
    let target = store
        .get_biological_target(target_id)?
        .ok_or_else(|| ApiError::NotFound(format!("biological target {target_id} not found")))?;

    store.update_biological_target_directionality(
        target_id,
        body.directionality_verified,
        Utc::now(),
    )?;

    Ok(Json(PatchDirectionalityResponse {
        target_id,
        hgnc_symbol: target.hgnc_symbol,
        directionality_verified: body.directionality_verified,
    }))
}
