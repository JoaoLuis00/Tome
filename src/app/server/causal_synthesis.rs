use std::collections::HashMap;
use std::str::FromStr;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use rust_decimal::{Decimal, dec};
use serde::Deserialize;

use crate::app::storage::{CatalystFilter, Store};
use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::conviction::{
    CalibrationScorecardResponse, CausalFactorKey, ConvictionTreeResponse, WhatIfSimulationResponse,
};
use crate::domain::read_through::{
    EngineeredFixTag, ProgramMoaAttributes, ReadThroughEvent, ReadThroughEventKind,
    ReadThroughSimResponse, RivalFailureAttribution, SignedReadThroughAssessment,
};
use crate::domain::research::{CatalystOutcome, DrugProgram, ProgramStage};
use crate::domain::translational_forensics::{
    CmcChecklistItem, CmcItemStatus, LiteratureMethodsHintsResponse, PkPdCoverageTier,
    ProgramCmcChecklist, ProgramPkPdProfile,
};
use crate::engine::clinical_evidence::{
    audit_trial_readout, calibrate_program_pos_with_factors, infer_therapeutic_area,
    score_translational_assessment,
};
use crate::engine::conviction_tree::{
    ResolvedCalibrationSample, build_conviction_tree, compute_brier_calibration_scorecard,
    simulate_what_if, synthesize_default_hypothesis,
};
use crate::engine::read_through::{
    PeerTargetLinkInput, attribute_rival_failure, evaluate_signed_read_through,
    infer_corroborating_flaws, is_clean_efficacy_futility,
};
use crate::engine::target_biology::{score_preclinical_rigor, summarize_target_biology};
use crate::engine::translational_forensics::{
    compute_pk_pd_coverage, default_cmc_checklist_for_modality, score_cmc_checklist,
};
use crate::ids::{AssetId, DrugProgramId, LiteraturePaperId, MoaHypothesisId};
use crate::market_data::MarketDataProvider;

use super::{
    ApiError, AppState, build_offline_trial_safety_forensics, deserialize_opt_decimal,
    deserialize_req_decimal, opt_trimmed, require_row,
};

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
    Router::new()
        .route(
            "/api/programs/{id}/moa-attributes",
            get(get_program_moa_attributes::<P>).post(post_program_moa_attributes::<P>),
        )
        .route(
            "/api/programs/{id}/read-through-sim",
            get(get_program_read_through_sim::<P>),
        )
        .route(
            "/api/programs/{id}/conviction-tree",
            get(get_program_conviction_tree::<P>),
        )
        .route(
            "/api/hypotheses/{id}/what-if",
            post(post_hypothesis_what_if::<P>),
        )
        .route(
            "/api/research/calibration-scorecard",
            get(get_calibration_scorecard::<P>),
        )
        .route(
            "/api/programs/{id}/pk-pd",
            get(get_program_pk_pd::<P>).put(put_program_pk_pd::<P>),
        )
        .route(
            "/api/programs/{id}/cmc-checklist",
            get(get_program_cmc_checklist::<P>).put(put_program_cmc_checklist::<P>),
        )
        .route(
            "/api/literature/{id}/methods-hints",
            get(get_literature_methods_hints::<P>),
        )
}

fn require_prog(store: &Store, id: DrugProgramId) -> Result<DrugProgram, ApiError> {
    require_row(store.get_drug_program(id)?, "drug program", id)
}

fn unrisked_prog_val(p: &DrugProgram) -> Option<Decimal> {
    p.peak_sales_usd.map(|ps| {
        let own = p.ownership_pct.unwrap_or(dec!(100)) / dec!(100);
        let mult = p.peak_sales_multiple.unwrap_or(dec!(3.0));
        (ps * own * mult).round_dp(2)
    })
}

#[derive(Debug, Deserialize)]
struct UpsertMoaAttributesRequest {
    #[serde(default)]
    engineered_fix_for: Vec<EngineeredFixTag>,
    #[serde(default)]
    differentiation_notes: Option<String>,
}

async fn get_program_moa_attributes<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ProgramMoaAttributes>, ApiError> {
    let store = state.lock_store()?;
    require_prog(&store, program_id)?;
    Ok(Json(
        store
            .get_program_moa_attributes(program_id)?
            .unwrap_or(ProgramMoaAttributes {
                program_id,
                engineered_fix_for: Vec::new(),
                differentiation_notes: String::new(),
                updated_at: Utc::now(),
            }),
    ))
}

async fn post_program_moa_attributes<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(req): Json<UpsertMoaAttributesRequest>,
) -> Result<Json<ProgramMoaAttributes>, ApiError> {
    let store = state.lock_store()?;
    require_prog(&store, program_id)?;
    let mut deduped = Vec::new();
    for tag in req.engineered_fix_for {
        if !deduped.contains(&tag) {
            deduped.push(tag);
        }
    }
    let attrs = ProgramMoaAttributes {
        program_id,
        engineered_fix_for: deduped,
        differentiation_notes: req
            .differentiation_notes
            .unwrap_or_default()
            .trim()
            .to_string(),
        updated_at: Utc::now(),
    };
    Ok(Json(store.upsert_program_moa_attributes(&attrs)?))
}

#[derive(Debug, Deserialize)]
struct ReadThroughSimQuery {
    #[serde(default)]
    event_kind: Option<String>,
}

async fn get_program_read_through_sim<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Query(query): Query<ReadThroughSimQuery>,
) -> Result<Json<ReadThroughSimResponse>, ApiError> {
    let event_kind = match opt_trimmed(query.event_kind.as_deref()) {
        Some(raw) => ReadThroughEventKind::from_str(&raw)
            .map_err(|e| ApiError::BadRequest(format!("invalid event_kind: {e}")))?,
        None => ReadThroughEventKind::RivalFailure,
    };
    let store = state.lock_store()?;
    let source_program = require_prog(&store, program_id)?;
    let source_ticker = store
        .get_asset(source_program.asset_id)?
        .map(|a| a.ticker().to_string())
        .unwrap_or_else(|| "UNKNOWN".into());
    let source_targets = store.list_targets_for_program(program_id)?;
    if source_targets.is_empty() {
        return Ok(Json(ReadThroughSimResponse {
            program_id,
            event_kind,
            assessments: Vec::new(),
        }));
    }

    let source_trials = store.list_clinical_trials(source_program.asset_id)?;
    let prog_trials: Vec<_> = source_trials
        .iter()
        .filter(|t| t.program_id == Some(program_id))
        .collect();
    let lead_trial = prog_trials.first().copied();
    let readouts: Vec<_> = store
        .list_asset_readouts(source_program.asset_id)?
        .into_iter()
        .filter(|r| r.program_id == Some(program_id))
        .collect();
    let latest_audit = readouts
        .iter()
        .max_by_key(|r| (r.readout_date, r.created_at))
        .map(audit_trial_readout);
    let safety = lead_trial.and_then(|t| build_offline_trial_safety_forensics(&store, t.id).ok());

    let inferred_attr = match event_kind {
        ReadThroughEventKind::RivalSafetyHold => {
            RivalFailureAttribution::FixableModalityOrSafetyFlaw
        }
        ReadThroughEventKind::RivalPositiveReadout => RivalFailureAttribution::Indeterminate,
        ReadThroughEventKind::RivalFailure | ReadThroughEventKind::RivalTrialHalt => {
            attribute_rival_failure(lead_trial, latest_audit.as_ref(), safety.as_ref())
        }
    };
    let clean_futility =
        matches!(
            event_kind,
            ReadThroughEventKind::RivalFailure | ReadThroughEventKind::RivalTrialHalt
        ) && is_clean_efficacy_futility(lead_trial, latest_audit.as_ref(), safety.as_ref());
    let mut flaws = infer_corroborating_flaws(lead_trial, latest_audit.as_ref(), safety.as_ref());
    if event_kind == ReadThroughEventKind::RivalSafetyHold && flaws.is_empty() {
        flaws.extend([
            EngineeredFixTag::NarrowTherapeuticIndex,
            EngineeredFixTag::OffTargetToxicity,
        ]);
    }

    let all_assets: HashMap<AssetId, String> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a.ticker().to_string()))
        .collect();
    let all_programs: Vec<DrugProgram> = store
        .list_all_drug_programs_grouped()?
        .into_values()
        .flatten()
        .filter(|p| p.id != program_id)
        .collect();
    let all_targets_by_id: HashMap<_, _> = store
        .list_biological_targets()?
        .into_iter()
        .map(|t| (t.id, t))
        .collect();
    let mut links_by_program: HashMap<DrugProgramId, Vec<PeerTargetLinkInput>> = HashMap::new();
    for link in store.list_all_program_target_links()? {
        if let Some(target) = all_targets_by_id.get(&link.target_id) {
            links_by_program
                .entry(link.program_id)
                .or_default()
                .push(PeerTargetLinkInput {
                    target_id: target.id,
                    hgnc_symbol: target.hgnc_symbol.clone(),
                    action_type: link.action_type,
                });
        }
    }

    let mut assessments: Vec<SignedReadThroughAssessment> = Vec::new();
    let mut seen_peers = std::collections::HashSet::new();
    for src_badge in &source_targets {
        let interactions = all_targets_by_id
            .get(&src_badge.target_id)
            .and_then(|t| t.open_targets_profile.as_ref())
            .map(|p| p.interactions.as_slice())
            .unwrap_or(&[]);
        let event = ReadThroughEvent {
            kind: event_kind,
            source_program_id: program_id,
            source_program_name: source_program.name.clone(),
            source_asset_ticker: source_ticker.clone(),
            source_target_id: src_badge.target_id,
            source_target_symbol: src_badge.hgnc_symbol.clone(),
            source_action_type: src_badge.action_type,
            failure_attribution: Some(inferred_attr),
            readout_grade: latest_audit.as_ref().map(|a| a.grade.clone()),
            clean_efficacy_futility: clean_futility,
            corroborating_flaws: flaws.clone(),
            summary: format!(
                "Simulated {} for {}",
                event_kind.as_str(),
                source_program.name
            ),
        };
        for peer in &all_programs {
            let Some(peer_links) = links_by_program.get(&peer.id) else {
                continue;
            };
            let peer_ticker = all_assets
                .get(&peer.asset_id)
                .map(String::as_str)
                .unwrap_or("UNKNOWN");
            let peer_moa = store.get_program_moa_attributes(peer.id)?;
            if let Some(a) = evaluate_signed_read_through(
                &event,
                peer,
                peer_ticker,
                peer_links,
                peer_moa.as_ref(),
                interactions,
            ) && seen_peers.insert((a.peer_program_id, a.target_id))
            {
                assessments.push(a);
            }
        }
    }

    assessments.sort_by(|a, b| {
        a.hop_distance
            .cmp(&b.hop_distance)
            .then_with(|| a.peer_asset_ticker.cmp(&b.peer_asset_ticker))
            .then_with(|| a.peer_program_name.cmp(&b.peer_program_name))
    });
    Ok(Json(ReadThroughSimResponse {
        program_id,
        event_kind,
        assessments,
    }))
}

pub(crate) fn build_offline_program_conviction_tree(
    store: &Store,
    program_id: DrugProgramId,
) -> Result<ConvictionTreeResponse, ApiError> {
    let program = require_prog(store, program_id)?;
    let trials: Vec<_> = store
        .list_clinical_trials(program.asset_id)?
        .into_iter()
        .filter(|t| t.program_id == Some(program_id))
        .collect();
    let readout_pairs: Vec<_> = store
        .list_asset_readouts(program.asset_id)?
        .into_iter()
        .filter(|r| r.program_id == Some(program_id))
        .map(|r| {
            let audit = audit_trial_readout(&r);
            (r, audit)
        })
        .collect();
    let readout_refs: Vec<_> = readout_pairs.iter().map(|(r, a)| (r, a)).collect();

    let target_badges = store.list_targets_for_program(program_id)?;
    let mut target_summaries = Vec::new();
    for badge in &target_badges {
        if let Some(target) = store.get_biological_target(badge.target_id)?
            && let Some(ref prof) = target.open_targets_profile
        {
            target_summaries.push(summarize_target_biology(prof, Some(&program.indication)));
        }
    }
    let papers = store.list_literature_papers(&crate::app::storage::LiteratureFilter {
        program_id: Some(program_id),
        ..Default::default()
    })?;
    let lit_rigor: Vec<_> = papers
        .iter()
        .filter_map(|p| {
            p.preclinical_rigor
                .as_ref()
                .and_then(|r| score_preclinical_rigor(r, p.is_preprint))
        })
        .collect();
    let tr_assessment = store.get_translational_assessment(program_id)?;
    let fda_labels = store.list_program_fda_labels(program_id)?;
    let tr_summary = tr_assessment
        .as_ref()
        .map(|a| score_translational_assessment(Some(a), &target_summaries, &fda_labels));

    let (pos_cal, factor_deltas) = calibrate_program_pos_with_factors(
        &program,
        &trials,
        &readout_refs,
        &target_summaries,
        &lit_rigor,
        tr_summary.as_ref(),
        &fda_labels,
    );

    let primary_link = target_badges.first();
    let target_id = primary_link.map(|b| b.target_id);
    let action_type = primary_link.map(|b| b.action_type);
    let disease_cluster = pos_cal.therapeutic_area.as_str().to_string();
    let now = Utc::now();
    let hypothesis = match store.get_moa_hypothesis_for_program(program_id)? {
        Some(existing) => existing,
        None => {
            let mut synth = synthesize_default_hypothesis(
                program_id,
                target_id,
                action_type,
                disease_cluster.clone(),
                pos_cal.base_rate_pct,
                program.stage,
                &factor_deltas,
                now,
            );
            if let (Some(tid), Some(act)) = (target_id, action_type)
                && let Some(peer) = store
                    .list_shared_biology_hypotheses(tid, act, &disease_cluster)?
                    .into_iter()
                    .next()
            {
                synth.h_bio_prob = peer.h_bio_prob;
            }
            store.upsert_moa_hypothesis(&synth)?
        }
    };
    let recent_updates = store.list_hypothesis_updates(hypothesis.id, 15)?;
    let is_shared = hypothesis.target_id.is_some();
    Ok(build_conviction_tree(
        program_id,
        &hypothesis,
        pos_cal.evidence_pos_pct,
        program.probability_of_success,
        unrisked_prog_val(&program),
        &pos_cal.adjustments,
        recent_updates,
        is_shared,
    ))
}

async fn get_program_conviction_tree<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ConvictionTreeResponse>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(build_offline_program_conviction_tree(
        &store, program_id,
    )?))
}

#[derive(Debug, Deserialize)]
struct WhatIfRequest {
    factor_key: CausalFactorKey,
    #[serde(deserialize_with = "deserialize_req_decimal")]
    delta_log_odds: Decimal,
    #[serde(default)]
    event_label: Option<String>,
    #[serde(default)]
    persist: bool,
}

async fn post_hypothesis_what_if<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(hypothesis_id): Path<MoaHypothesisId>,
    Json(req): Json<WhatIfRequest>,
) -> Result<Json<WhatIfSimulationResponse>, ApiError> {
    let store = state.lock_store()?;
    let hypothesis = require_row(
        store.get_moa_hypothesis(hypothesis_id)?,
        "hypothesis",
        hypothesis_id,
    )?;
    let unrisked = hypothesis
        .program_id
        .and_then(|pid| store.get_drug_program(pid).ok().flatten())
        .as_ref()
        .and_then(unrisked_prog_val);

    let now = Utc::now();
    let (resp, updated_hyp) = simulate_what_if(
        &hypothesis,
        req.factor_key,
        req.delta_log_odds,
        req.event_label.as_deref(),
        unrisked,
        req.persist,
        now,
    );
    if req.persist {
        store.upsert_moa_hypothesis(&updated_hyp)?;
        if let Some(ref rec) = resp.persisted_update {
            store.insert_hypothesis_update(rec)?;
        }
        if req.factor_key == CausalFactorKey::HBio
            && let (Some(tid), Some(act)) = (updated_hyp.target_id, updated_hyp.action_type)
        {
            for mut peer in
                store.list_shared_biology_hypotheses(tid, act, &updated_hyp.disease_cluster)?
            {
                if peer.id != updated_hyp.id {
                    peer.h_bio_prob = updated_hyp.h_bio_prob;
                    peer.updated_at = now;
                    store.upsert_moa_hypothesis(&peer)?;
                }
            }
        }
    }
    Ok(Json(resp))
}

pub(crate) fn build_offline_calibration_scorecard(
    store: &Store,
) -> Result<CalibrationScorecardResponse, ApiError> {
    let rubrics = store.list_all_catalyst_rubrics()?;
    let catalysts_by_id: HashMap<_, _> = store
        .list_catalysts(&CatalystFilter::default())?
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let programs_by_id: HashMap<_, _> = store
        .list_all_drug_programs_grouped()?
        .into_values()
        .flatten()
        .map(|p| (p.id, p))
        .collect();

    let mut samples = Vec::new();
    for rubric in rubrics {
        let Some(cat) = catalysts_by_id.get(&rubric.catalyst_id) else {
            continue;
        };
        let outcome_hit = match cat.outcome {
            CatalystOutcome::Hit => true,
            CatalystOutcome::Miss => false,
            _ => continue,
        };
        let prog = rubric
            .program_id
            .or(cat.program_id)
            .and_then(|pid| programs_by_id.get(&pid));
        samples.push(ResolvedCalibrationSample {
            outcome_hit,
            manual_pos_pct: rubric.locked_manual_pos_pct,
            evidence_pos_pct: rubric.locked_evidence_pos_pct,
            stage: prog.map(|p| p.stage).unwrap_or(ProgramStage::Phase2),
            therapeutic_area: prog
                .map(|p| {
                    p.therapeutic_area
                        .unwrap_or_else(|| infer_therapeutic_area(&p.indication))
                })
                .unwrap_or(TherapeuticArea::Other),
        });
    }
    Ok(compute_brier_calibration_scorecard(&samples))
}

async fn get_calibration_scorecard<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<CalibrationScorecardResponse>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(build_offline_calibration_scorecard(&store)?))
}

pub(crate) fn build_offline_program_pk_pd(
    store: &Store,
    program_id: DrugProgramId,
) -> Result<ProgramPkPdProfile, ApiError> {
    require_prog(store, program_id)?;
    Ok(store
        .get_program_pk_pd_profile(program_id)?
        .unwrap_or(ProgramPkPdProfile {
            program_id,
            cmin_total_ng_ml: None,
            cmax_total_ng_ml: None,
            fu_plasma: None,
            mw_da: None,
            ic50_nm: None,
            ic90_nm: None,
            notes: String::new(),
            cmin_unbound_nm: None,
            cmin_u_over_ic50: None,
            cmin_u_over_ic90: None,
            peak_trough_ratio: None,
            coverage_tier: PkPdCoverageTier::Incomplete,
            updated_at: Utc::now(),
        }))
}

async fn get_program_pk_pd<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ProgramPkPdProfile>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(build_offline_program_pk_pd(&store, program_id)?))
}

#[derive(Debug, Deserialize)]
struct PutPkPdRequest {
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    cmin_total_ng_ml: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    cmax_total_ng_ml: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    fu_plasma: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    mw_da: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    ic50_nm: Option<Decimal>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal")]
    ic90_nm: Option<Decimal>,
    #[serde(default)]
    notes: Option<String>,
}

async fn put_program_pk_pd<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(req): Json<PutPkPdRequest>,
) -> Result<Json<ProgramPkPdProfile>, ApiError> {
    let store = state.lock_store()?;
    require_prog(&store, program_id)?;
    if let Some(fu) = req.fu_plasma
        && (fu <= Decimal::ZERO || fu > Decimal::ONE)
    {
        return Err(ApiError::BadRequest("fu_plasma must be in (0, 1]".into()));
    }
    let computed = compute_pk_pd_coverage(&ProgramPkPdProfile {
        program_id,
        cmin_total_ng_ml: req.cmin_total_ng_ml,
        cmax_total_ng_ml: req.cmax_total_ng_ml,
        fu_plasma: req.fu_plasma,
        mw_da: req.mw_da,
        ic50_nm: req.ic50_nm,
        ic90_nm: req.ic90_nm,
        notes: req.notes.unwrap_or_default().trim().to_string(),
        cmin_unbound_nm: None,
        cmin_u_over_ic50: None,
        cmin_u_over_ic90: None,
        peak_trough_ratio: None,
        coverage_tier: PkPdCoverageTier::Incomplete,
        updated_at: Utc::now(),
    });
    Ok(Json(store.upsert_program_pk_pd_profile(&computed)?))
}

async fn get_program_cmc_checklist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ProgramCmcChecklist>, ApiError> {
    let store = state.lock_store()?;
    let program = require_prog(&store, program_id)?;
    if let Some(existing) = store.get_program_cmc_checklist(program_id)? {
        return Ok(Json(existing));
    }
    let items = default_cmc_checklist_for_modality(program.modality);
    let (readiness_score_pct, readiness_tier) = score_cmc_checklist(&items);
    Ok(Json(ProgramCmcChecklist {
        program_id,
        modality: program.modality,
        readiness_score_pct,
        readiness_tier,
        items,
        updated_at: Utc::now(),
    }))
}

#[derive(Debug, Deserialize)]
struct PutCmcItemInput {
    key: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    weight_pct: Option<u8>,
    #[serde(default)]
    status: CmcItemStatus,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PutCmcChecklistRequest {
    #[serde(default)]
    items: Vec<PutCmcItemInput>,
}

async fn put_program_cmc_checklist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(req): Json<PutCmcChecklistRequest>,
) -> Result<Json<ProgramCmcChecklist>, ApiError> {
    let store = state.lock_store()?;
    let program = require_prog(&store, program_id)?;
    let defaults = default_cmc_checklist_for_modality(program.modality);
    let default_by_key: HashMap<_, _> = defaults.iter().map(|i| (i.key.as_str(), i)).collect();

    let items: Vec<CmcChecklistItem> = if req.items.is_empty() {
        defaults
    } else {
        req.items
            .into_iter()
            .filter_map(|input| {
                let key = opt_trimmed(Some(&input.key))?;
                let tmpl = default_by_key.get(key.as_str()).copied();
                Some(CmcChecklistItem {
                    label: opt_trimmed(input.label.as_deref())
                        .or_else(|| tmpl.map(|t| t.label.clone()))
                        .unwrap_or_else(|| key.clone()),
                    weight_pct: input
                        .weight_pct
                        .or_else(|| tmpl.map(|t| t.weight_pct))
                        .unwrap_or(20),
                    key,
                    status: input.status,
                    notes: input.notes.unwrap_or_default().trim().to_string(),
                })
            })
            .collect()
    };

    let (readiness_score_pct, readiness_tier) = score_cmc_checklist(&items);
    let checklist = ProgramCmcChecklist {
        program_id,
        modality: program.modality,
        readiness_score_pct,
        readiness_tier,
        items,
        updated_at: Utc::now(),
    };
    Ok(Json(store.upsert_program_cmc_checklist(&checklist)?))
}

async fn get_literature_methods_hints<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(paper_id): Path<LiteraturePaperId>,
) -> Result<Json<LiteratureMethodsHintsResponse>, ApiError> {
    let paper = state.with_store(|store| {
        require_row(
            store.get_literature_paper(paper_id)?,
            "literature paper",
            paper_id,
        )
    })?;
    let pmcid = if paper.is_open_access {
        paper.pmcid.as_deref()
    } else {
        None
    };
    let (source, hints) = state
        .research
        .literature
        .fetch_oa_methods_hints(pmcid, paper.abstract_text.as_deref())
        .await
        .unwrap_or_else(|_| ("unavailable".into(), Vec::new()));
    Ok(Json(LiteratureMethodsHintsResponse {
        paper_id,
        pmcid: paper.pmcid,
        is_open_access: paper.is_open_access,
        source,
        hints,
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::StatusCode;
    use chrono::Utc;
    use rust_decimal::dec;
    use serde_json::json;

    use crate::app::server::test_support::{get_json, post_json, put_json};
    use crate::app::server::{AppState, ResearchServices, router};
    use crate::app::storage::Store;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::research::{DrugModality, DrugProgram, ProgramStage};
    use crate::domain::target_biology::{
        BiologicalTarget, LiteraturePaper, ProgramTargetLink, PublicationSource, TargetActionType,
    };
    use crate::domain::translational_forensics::MethodsHint;
    use crate::ids::{AssetId, BiologicalTargetId, DrugProgramId, LiteraturePaperId};
    use crate::market_data::MockProvider;
    use crate::research_data::MockResearchProvider;

    fn mk_prog(
        aid: AssetId,
        name: &str,
        modality: DrugModality,
        sales: i64,
        pos: i64,
    ) -> DrugProgram {
        let now = Utc::now();
        DrugProgram {
            id: DrugProgramId::new(),
            asset_id: aid,
            name: name.into(),
            modality,
            mechanism_of_action: "TYK2 inhibitor".into(),
            indication: "Psoriasis".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(1_000_000) * rust_decimal::Decimal::from(sales)),
            probability_of_success: Some(rust_decimal::Decimal::from(pos)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: Some(dec!(3.0)),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        }
    }

    #[tokio::test]
    async fn phase_8c_endpoints_round_trip_and_handle_nulls_cleanly() {
        let store = Store::open_in_memory().unwrap();
        let now = Utc::now();
        let a1 = Asset::new(
            Ticker::new("RIVL"),
            "Rival Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let a2 = Asset::new(
            Ticker::new("NEXT"),
            "NextGen Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&a1).unwrap();
        store.upsert_asset(&a2).unwrap();

        let p1 = mk_prog(a1.id(), "RIVL-1", DrugModality::SmallMolecule, 1000, 40);
        let p2 = mk_prog(a2.id(), "NEXT-2", DrugModality::Adc, 1500, 50);
        store.create_drug_program(&p1).unwrap();
        store.create_drug_program(&p2).unwrap();

        let target = BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "TYK2".into(),
            name: "Tyrosine kinase 2".into(),
            ensembl_id: None,
            uniprot_id: None,
            biotype: None,
            pathway: None,
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        };
        store.create_biological_target(&target).unwrap();
        for pid in [p1.id, p2.id] {
            store
                .upsert_program_target_link(&ProgramTargetLink {
                    program_id: pid,
                    target_id: target.id,
                    action_type: TargetActionType::Inhibitor,
                    notes: String::new(),
                    created_at: now,
                })
                .unwrap();
        }

        let oa_paper = LiteraturePaper {
            id: LiteraturePaperId::new(),
            external_key: "pmcid:PMC999999".into(),
            asset_id: Some(a2.id()),
            program_id: Some(p2.id),
            target_id: Some(target.id),
            nct_id: None,
            pmid: None,
            pmcid: Some("PMC999999".into()),
            doi: None,
            source: PublicationSource::Pmc,
            title: "Selective TYK2 preclinical study".into(),
            authors: "Doe J".into(),
            journal: Some("Nature".into()),
            pub_year: Some(2025),
            published_date: None,
            abstract_text: Some(
                "Patients were randomly assigned 1:1 in a double-blind trial.".into(),
            ),
            cited_by_count: 10,
            is_open_access: true,
            is_preprint: false,
            url: None,
            query_tag: None,
            preclinical_rigor: None,
            created_at: now,
            updated_at: now,
        };
        let saved_paper = store.upsert_literature_paper(&oa_paper).unwrap();

        let mock_research = Arc::new(MockResearchProvider::new().with_oa_methods_hints(
            "PMC999999",
            vec![MethodsHint {
                category: "randomization".into(),
                excerpt: "Subjects were randomized 1:1 across arms".into(),
            }],
        ));
        let services = ResearchServices {
            literature: mock_research.clone(),
            chembl: mock_research,
            ..ResearchServices::default()
        };
        let app = router(
            AppState::new(store, MockProvider::new(), chrono::Duration::minutes(5))
                .with_research_services(services),
        );

        let (st, _) = post_json(
            &app,
            &format!("/api/programs/{}/moa-attributes", p2.id),
            json!({ "engineered_fix_for": ["narrow_therapeutic_index"], "differentiation_notes": null }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, sim) = get_json(
            &app,
            &format!(
                "/api/programs/{}/read-through-sim?event_kind=rival_safety_hold",
                p1.id
            ),
        )
        .await;
        assert_eq!(
            (st, sim["assessments"][0]["outcome"].as_str()),
            (StatusCode::OK, Some("competitive_clearance"))
        );

        let (st, tree) = get_json(&app, &format!("/api/programs/{}/conviction-tree", p1.id)).await;
        assert_eq!(
            (st, tree["factors"].as_array().unwrap().len()),
            (StatusCode::OK, 4)
        );
        let hyp_id = tree["hypothesis_id"].as_str().unwrap().to_string();

        let (st, wi) = post_json(
            &app,
            &format!("/api/hypotheses/{hyp_id}/what-if"),
            json!({ "factor_key": "h_bio", "delta_log_odds": "0.6", "event_label": null, "persist": true }),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(wi["persisted_update"].is_object());

        let (st, cal) = get_json(&app, "/api/research/calibration-scorecard").await;
        assert_eq!(
            (
                st,
                cal["min_required_n"].as_u64(),
                cal["is_unlocked"].as_bool()
            ),
            (StatusCode::OK, Some(10), Some(false))
        );

        let (st, pk) = put_json(
            &app,
            &format!("/api/programs/{}/pk-pd", p2.id),
            json!({ "cmin_total_ng_ml": "500", "cmax_total_ng_ml": "2000", "fu_plasma": "0.10", "mw_da": "500", "ic50_nm": "10", "ic90_nm": "50", "notes": null }),
        )
        .await;
        assert_eq!(
            (
                st,
                pk["cmin_unbound_nm"].as_str(),
                pk["cmin_u_over_ic90"].as_str(),
                pk["coverage_tier"].as_str()
            ),
            (StatusCode::OK, Some("100.00"), Some("2.00"), Some("robust"))
        );

        let (st, cmc) = put_json(
            &app,
            &format!("/api/programs/{}/cmc-checklist", p2.id),
            json!({ "items": [{ "key": "dar_distribution", "status": "pass", "notes": null }, { "key": "free_payload_spec", "status": "in_progress", "notes": "Assay underway" }] }),
        )
        .await;
        assert_eq!(
            (st, cmc["modality"].as_str(), cmc["readiness_tier"].as_str()),
            (StatusCode::OK, Some("adc"), Some("in_progress"))
        );

        let (st, mh) = get_json(
            &app,
            &format!("/api/literature/{}/methods-hints", saved_paper.id),
        )
        .await;
        assert_eq!(
            (
                st,
                mh["source"].as_str(),
                mh["hints"].as_array().unwrap().len()
            ),
            (StatusCode::OK, Some("full_text_xml"), 1)
        );
    }
}
