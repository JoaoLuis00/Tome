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

use super::{ApiError, AppState, opt_trimmed, require_row};

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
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
    let ticker_by_asset: HashMap<AssetId, String> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a.ticker().as_str().to_string()))
        .collect();
    let program_by_id: HashMap<DrugProgramId, DrugProgram> = store
        .list_all_drug_programs_grouped()?
        .into_values()
        .flatten()
        .map(|p| (p.id, p))
        .collect();
    let mut programs_by_target: HashMap<BiologicalTargetId, Vec<&DrugProgram>> = HashMap::new();
    for link in store.list_all_program_target_links()? {
        if let Some(prog) = program_by_id.get(&link.program_id) {
            programs_by_target
                .entry(link.target_id)
                .or_default()
                .push(prog);
        }
    }

    Ok(targets
        .into_iter()
        .map(|target| {
            let linked = programs_by_target
                .get(&target.id)
                .cloned()
                .unwrap_or_default();
            let tracked_program_count = linked.len();
            let mut indication_hints = Vec::new();
            let mut tickers_set = HashSet::new();
            let mut inferred_ta = None;
            for prog in &linked {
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
                } else if inferred_ta.is_none() {
                    inferred_ta = prog.therapeutic_area;
                }
                if let Some(tk) = ticker_by_asset.get(&prog.asset_id) {
                    tickers_set.insert(tk.clone());
                }
            }
            if inferred_ta.is_none()
                && let Some(top_d) = target
                    .open_targets_profile
                    .as_ref()
                    .and_then(|p| p.associated_diseases.first())
            {
                inferred_ta = Some(infer_therapeutic_area(&top_d.disease_name));
            }
            let mut linked_tickers: Vec<_> = tickers_set.into_iter().collect();
            linked_tickers.sort();
            TargetRadarContext {
                target,
                indication_hints,
                inferred_ta: inferred_ta.unwrap_or(TherapeuticArea::Other),
                tracked_program_count,
                linked_tickers,
            }
        })
        .collect())
}

fn score_contexts(
    contexts: &[TargetRadarContext],
    ta_filter: Option<TherapeuticArea>,
    live_trials_by_target: &HashMap<BiologicalTargetId, Vec<ClinicalTrialSearchHit>>,
) -> TargetRadarResponse {
    let mut points: Vec<TargetRadarPoint> = contexts
        .iter()
        .filter(|ctx| {
            ta_filter.is_none_or(|req| {
                ctx.inferred_ta == req || ctx.inferred_ta == TherapeuticArea::Other
            })
        })
        .map(|ctx| {
            score_moa_white_space(MoaRadarInput {
                target: &ctx.target,
                indication_hints: &ctx.indication_hints,
                therapeutic_area: ta_filter.unwrap_or(ctx.inferred_ta),
                live_ctgov_trials: live_trials_by_target.get(&ctx.target.id).map(Vec::as_slice),
                tracked_program_count: ctx.tracked_program_count,
                linked_tickers: ctx.linked_tickers.clone(),
            })
        })
        .collect();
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

pub(crate) fn build_offline_targets_radar(
    store: &Store,
    ta_filter: Option<TherapeuticArea>,
) -> Result<TargetRadarResponse, ApiError> {
    Ok(score_contexts(
        &collect_radar_contexts(store)?,
        ta_filter,
        &HashMap::new(),
    ))
}

async fn get_targets_radar<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(params): Query<RadarQueryParams>,
) -> Result<Json<TargetRadarResponse>, ApiError> {
    let ta_filter = match opt_trimmed(params.ta.as_deref()) {
        Some(raw) if !raw.eq_ignore_ascii_case("all") => Some(
            TherapeuticArea::from_str(&raw)
                .map_err(|_| ApiError::BadRequest(format!("invalid therapeutic area '{raw}'")))?,
        ),
        _ => None,
    };
    let contexts = state.with_store(collect_radar_contexts)?;
    let mut live = HashMap::new();
    if params.refresh_crowding.unwrap_or(false) {
        for ctx in &contexts {
            if ta_filter.is_some_and(|req| {
                ctx.inferred_ta != req && ctx.inferred_ta != TherapeuticArea::Other
            }) {
                continue;
            }
            let query = LandscapeQuery {
                condition: String::new(),
                terms: ctx.target.hgnc_symbol.clone(),
                statuses: ["RECRUITING", "ACTIVE_NOT_RECRUITING", "NOT_YET_RECRUITING"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                phases: Vec::new(),
                limit: 50,
            };
            if let Ok(hits) = state
                .research
                .clinical_trials
                .search_landscape(&query)
                .await
            {
                live.insert(ctx.target.id, hits);
            }
        }
    }
    Ok(Json(score_contexts(&contexts, ta_filter, &live)))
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
    let target = require_row(
        store.get_biological_target(target_id)?,
        "biological target",
        target_id,
    )?;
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
