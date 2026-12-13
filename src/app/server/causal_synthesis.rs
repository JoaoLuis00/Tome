//! Phase 8C REST handlers & offline builders:
//! - Feature #2: `GET/POST /api/programs/{id}/moa-attributes`, `GET /api/programs/{id}/read-through-sim`
//! - Feature #8a: `GET /api/programs/{id}/conviction-tree`, `POST /api/hypotheses/{id}/what-if`, `GET /api/research/calibration-scorecard`
//! - Feature #7b: `GET/PUT /api/programs/{id}/pk-pd`, `GET/PUT /api/programs/{id}/cmc-checklist`, `GET /api/literature/{id}/methods-hints`

use std::collections::HashMap;
use std::str::FromStr;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use rust_decimal::{Decimal, dec};
use serde::Deserialize;

use crate::app::storage::{CatalystFilter, Store};
use crate::domain::conviction::{
    CalibrationScorecardResponse, CausalFactorKey, ConvictionTreeResponse, WhatIfSimulationResponse,
};
use crate::domain::read_through::{
    EngineeredFixTag, ProgramMoaAttributes, ReadThroughEvent, ReadThroughEventKind,
    ReadThroughSimResponse, RivalFailureAttribution, SignedReadThroughAssessment,
};
use crate::domain::research::{CatalystOutcome, DrugProgram};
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

use super::{ApiError, AppState, build_offline_trial_safety_forensics};

pub(super) fn routes<P>() -> Router<AppState<P>>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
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

// ── Flexible Decimal deserializers (accepts string, number, empty string, or null) ──

fn deserialize_opt_decimal<'de, D>(deserializer: D) -> Result<Option<Decimal>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    match val {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Decimal::from_str(trimmed)
                    .map(Some)
                    .map_err(serde::de::Error::custom)
            }
        }
        Some(serde_json::Value::Number(n)) => Decimal::from_str(&n.to_string())
            .map(Some)
            .map_err(serde::de::Error::custom),
        Some(other) => Err(serde::de::Error::custom(format!(
            "expected decimal string or number, got {other}"
        ))),
    }
}

fn deserialize_req_decimal<'de, D>(deserializer: D) -> Result<Decimal, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_opt_decimal(deserializer)?
        .ok_or_else(|| serde::de::Error::custom("missing required decimal value"))
}

// ── Feature #2: MoA Differentiation Attributes & Signed Read-Through Sim ────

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
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }
    let attrs = store
        .get_program_moa_attributes(program_id)?
        .unwrap_or(ProgramMoaAttributes {
            program_id,
            engineered_fix_for: Vec::new(),
            differentiation_notes: String::new(),
            updated_at: Utc::now(),
        });
    Ok(Json(attrs))
}

async fn post_program_moa_attributes<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(req): Json<UpsertMoaAttributesRequest>,
) -> Result<Json<ProgramMoaAttributes>, ApiError> {
    let store = state.lock_store()?;
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }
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
    let saved = store.upsert_program_moa_attributes(&attrs)?;
    Ok(Json(saved))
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
    let event_kind = match query
        .event_kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => ReadThroughEventKind::from_str(raw)
            .map_err(|e| ApiError::BadRequest(format!("invalid event_kind: {e}")))?,
        None => ReadThroughEventKind::RivalFailure,
    };

    let store = state.lock_store()?;
    let source_program = store
        .get_drug_program(program_id)?
        .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;
    let source_ticker = store
        .get_asset(source_program.asset_id)?
        .map(|a| a.ticker().to_string())
        .unwrap_or_else(|| "UNKNOWN".to_string());

    let source_targets = store.list_targets_for_program(program_id)?;
    if source_targets.is_empty() {
        return Ok(Json(ReadThroughSimResponse {
            program_id,
            event_kind,
            assessments: Vec::new(),
        }));
    }

    // Gather optional trial/readout/safety forensics for the source program to attribute failure.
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
    let latest_readout_audit = readouts
        .iter()
        .max_by_key(|r| (r.readout_date, r.created_at))
        .map(audit_trial_readout);
    let safety_forensics =
        lead_trial.and_then(|t| build_offline_trial_safety_forensics(&store, t.id).ok());

    let inferred_attr = match event_kind {
        ReadThroughEventKind::RivalSafetyHold => {
            RivalFailureAttribution::FixableModalityOrSafetyFlaw
        }
        ReadThroughEventKind::RivalPositiveReadout => RivalFailureAttribution::Indeterminate,
        ReadThroughEventKind::RivalFailure | ReadThroughEventKind::RivalTrialHalt => {
            attribute_rival_failure(
                lead_trial,
                latest_readout_audit.as_ref(),
                safety_forensics.as_ref(),
            )
        }
    };
    let clean_futility = match event_kind {
        ReadThroughEventKind::RivalFailure | ReadThroughEventKind::RivalTrialHalt => {
            is_clean_efficacy_futility(
                lead_trial,
                latest_readout_audit.as_ref(),
                safety_forensics.as_ref(),
            )
        }
        _ => false,
    };
    let mut corroborating_flaws = infer_corroborating_flaws(
        lead_trial,
        latest_readout_audit.as_ref(),
        safety_forensics.as_ref(),
    );
    if event_kind == ReadThroughEventKind::RivalSafetyHold && corroborating_flaws.is_empty() {
        corroborating_flaws.push(EngineeredFixTag::NarrowTherapeuticIndex);
        corroborating_flaws.push(EngineeredFixTag::OffTargetToxicity);
    }

    // Load all candidate peer programs, assets, and target links across the store.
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
    let all_links = store.list_all_program_target_links()?;
    let mut links_by_program: HashMap<DrugProgramId, Vec<PeerTargetLinkInput>> = HashMap::new();
    for link in all_links {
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
            readout_grade: latest_readout_audit.as_ref().map(|a| a.grade.clone()),
            clean_efficacy_futility: clean_futility,
            corroborating_flaws: corroborating_flaws.clone(),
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
            if let Some(assessment) = evaluate_signed_read_through(
                &event,
                peer,
                peer_ticker,
                peer_links,
                peer_moa.as_ref(),
                interactions,
            ) && seen_peers.insert((assessment.peer_program_id, assessment.target_id))
            {
                assessments.push(assessment);
            }
        }
    }

    // Sort direct matches before 1-hop, then by peer ticker/name for deterministic output.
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

// ── Feature #8a: 4-Factor Conviction Tree, What-If & Brier Calibration ──────

/// Pure offline builder shared by `GET /api/programs/{id}/conviction-tree` and CLI `tome research conviction`.
pub(crate) fn build_offline_program_conviction_tree(
    store: &Store,
    program_id: DrugProgramId,
) -> Result<ConvictionTreeResponse, ApiError> {
    let program = store
        .get_drug_program(program_id)?
        .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;

    let asset_trials = store.list_clinical_trials(program.asset_id)?;
    let trials: Vec<_> = asset_trials
        .iter()
        .filter(|t| t.program_id == Some(program_id))
        .cloned()
        .collect();

    let readouts_raw: Vec<_> = store
        .list_asset_readouts(program.asset_id)?
        .into_iter()
        .filter(|r| r.program_id == Some(program_id))
        .collect();
    let readout_pairs_owned: Vec<_> = readouts_raw
        .into_iter()
        .map(|r| {
            let audit = audit_trial_readout(&r);
            (r, audit)
        })
        .collect();
    let readout_refs: Vec<_> = readout_pairs_owned.iter().map(|(r, a)| (r, a)).collect();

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
            // If another program already shares (target_id, action_type, disease_cluster), inherit its H_bio.
            if let (Some(tid), Some(act)) = (target_id, action_type)
                && let Some(peer_hyp) = store
                    .list_shared_biology_hypotheses(tid, act, &disease_cluster)?
                    .into_iter()
                    .next()
            {
                synth.h_bio_prob = peer_hyp.h_bio_prob;
            }
            store.upsert_moa_hypothesis(&synth)?
        }
    };

    let recent_updates = store.list_hypothesis_updates(hypothesis.id, 15)?;
    let is_shared_biology = hypothesis.target_id.is_some();

    let unrisked_value_usd = program.peak_sales_usd.map(|ps| {
        let own = program.ownership_pct.unwrap_or(dec!(100)) / dec!(100);
        let mult = program.peak_sales_multiple.unwrap_or(dec!(3.0));
        (ps * own * mult).round_dp(2)
    });

    Ok(build_conviction_tree(
        program_id,
        &hypothesis,
        pos_cal.evidence_pos_pct,
        program.probability_of_success,
        unrisked_value_usd,
        &pos_cal.adjustments,
        recent_updates,
        is_shared_biology,
    ))
}

async fn get_program_conviction_tree<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ConvictionTreeResponse>, ApiError> {
    let store = state.lock_store()?;
    let tree = build_offline_program_conviction_tree(&store, program_id)?;
    Ok(Json(tree))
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
    let hypothesis = store
        .get_moa_hypothesis(hypothesis_id)?
        .ok_or_else(|| ApiError::NotFound(format!("hypothesis {hypothesis_id} not found")))?;

    let unrisked_value_usd = hypothesis
        .program_id
        .and_then(|pid| store.get_drug_program(pid).ok().flatten())
        .and_then(|p| {
            p.peak_sales_usd.map(|ps| {
                let own = p.ownership_pct.unwrap_or(dec!(100)) / dec!(100);
                let mult = p.peak_sales_multiple.unwrap_or(dec!(3.0));
                (ps * own * mult).round_dp(2)
            })
        });

    let now = Utc::now();
    let (resp, updated_hyp) = simulate_what_if(
        &hypothesis,
        req.factor_key,
        req.delta_log_odds,
        req.event_label.as_deref(),
        unrisked_value_usd,
        req.persist,
        now,
    );

    if req.persist {
        store.upsert_moa_hypothesis(&updated_hyp)?;
        if let Some(ref rec) = resp.persisted_update {
            store.insert_hypothesis_update(rec)?;
        }
        // Propagate shared H_bio updates across peer hypotheses with same (target_id, action_type, disease_cluster).
        if req.factor_key == CausalFactorKey::HBio
            && let (Some(tid), Some(act)) = (updated_hyp.target_id, updated_hyp.action_type)
        {
            for mut peer in
                store.list_shared_biology_hypotheses(tid, act, &updated_hyp.disease_cluster)?
            {
                if peer.id == updated_hyp.id {
                    continue;
                }
                peer.h_bio_prob = updated_hyp.h_bio_prob;
                peer.updated_at = now;
                store.upsert_moa_hypothesis(&peer)?;
            }
        }
    }

    Ok(Json(resp))
}

/// Pure offline builder shared by `GET /api/research/calibration-scorecard` and CLI `tome research calibration`.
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
        let stage = prog
            .map(|p| p.stage)
            .unwrap_or(crate::domain::research::ProgramStage::Phase2);
        let therapeutic_area = prog
            .map(|p| {
                p.therapeutic_area
                    .unwrap_or_else(|| infer_therapeutic_area(&p.indication))
            })
            .unwrap_or(crate::domain::clinical_evidence::TherapeuticArea::Other);

        samples.push(ResolvedCalibrationSample {
            outcome_hit,
            manual_pos_pct: rubric.locked_manual_pos_pct,
            evidence_pos_pct: rubric.locked_evidence_pos_pct,
            stage,
            therapeutic_area,
        });
    }

    Ok(compute_brier_calibration_scorecard(&samples))
}

async fn get_calibration_scorecard<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<CalibrationScorecardResponse>, ApiError> {
    let store = state.lock_store()?;
    let scorecard = build_offline_calibration_scorecard(&store)?;
    Ok(Json(scorecard))
}

// ── Feature #7b: PK/PD Bridge, Modality CMC Checklist & OA Methods Hints ────

pub(crate) fn build_offline_program_pk_pd(
    store: &Store,
    program_id: DrugProgramId,
) -> Result<ProgramPkPdProfile, ApiError> {
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }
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
    let profile = build_offline_program_pk_pd(&store, program_id)?;
    Ok(Json(profile))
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
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }
    if let Some(fu) = req.fu_plasma
        && (fu <= Decimal::ZERO || fu > Decimal::ONE)
    {
        return Err(ApiError::BadRequest(
            "fu_plasma must be in (0, 1]".to_string(),
        ));
    }
    let raw = ProgramPkPdProfile {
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
    };
    let computed = compute_pk_pd_coverage(&raw);
    let saved = store.upsert_program_pk_pd_profile(&computed)?;
    Ok(Json(saved))
}

async fn get_program_cmc_checklist<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ProgramCmcChecklist>, ApiError> {
    let store = state.lock_store()?;
    let program = store
        .get_drug_program(program_id)?
        .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;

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
    let program = store
        .get_drug_program(program_id)?
        .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;

    let defaults = default_cmc_checklist_for_modality(program.modality);
    let default_by_key: HashMap<_, _> = defaults.iter().map(|i| (i.key.as_str(), i)).collect();

    let mut items: Vec<CmcChecklistItem> = Vec::new();
    if req.items.is_empty() {
        items = defaults;
    } else {
        for input in req.items {
            let key = input.key.trim().to_string();
            if key.is_empty() {
                continue;
            }
            let tmpl = default_by_key.get(key.as_str()).copied();
            items.push(CmcChecklistItem {
                label: input
                    .label
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| tmpl.map(|t| t.label.clone()))
                    .unwrap_or_else(|| key.clone()),
                weight_pct: input
                    .weight_pct
                    .or_else(|| tmpl.map(|t| t.weight_pct))
                    .unwrap_or(20),
                key,
                status: input.status,
                notes: input.notes.unwrap_or_default().trim().to_string(),
            });
        }
    }

    let (readiness_score_pct, readiness_tier) = score_cmc_checklist(&items);
    let checklist = ProgramCmcChecklist {
        program_id,
        modality: program.modality,
        readiness_score_pct,
        readiness_tier,
        items,
        updated_at: Utc::now(),
    };
    let saved = store.upsert_program_cmc_checklist(&checklist)?;
    Ok(Json(saved))
}

async fn get_literature_methods_hints<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(paper_id): Path<LiteraturePaperId>,
) -> Result<Json<LiteratureMethodsHintsResponse>, ApiError> {
    // Never hold store mutex across `.await`: extract paper metadata first, then drop lock.
    let paper = {
        let store = state.lock_store()?;
        store
            .get_literature_paper(paper_id)?
            .ok_or_else(|| ApiError::NotFound(format!("literature paper {paper_id} not found")))?
    };

    let pmcid_arg = if paper.is_open_access {
        paper.pmcid.as_deref()
    } else {
        None
    };

    let (source, hints) = state
        .research
        .literature
        .fetch_oa_methods_hints(pmcid_arg, paper.abstract_text.as_deref())
        .await
        .unwrap_or_else(|_| ("unavailable".to_string(), Vec::new()));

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

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use chrono::Utc;
    use rust_decimal::dec;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::app::server::{AppState, ResearchServices, router};
    use crate::app::storage::Store;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::research::{DrugModality, DrugProgram, ProgramStage};
    use crate::domain::target_biology::{
        BiologicalTarget, LiteraturePaper, ProgramTargetLink, PublicationSource, TargetActionType,
    };
    use crate::domain::translational_forensics::MethodsHint;
    use crate::ids::{BiologicalTargetId, DrugProgramId, LiteraturePaperId};
    use crate::market_data::MockProvider;
    use crate::research_data::MockResearchProvider;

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

        let p1 = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: a1.id(),
            name: "RIVL-1".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "TYK2 inhibitor".into(),
            indication: "Psoriasis".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(1_000_000_000)),
            probability_of_success: Some(dec!(40)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: Some(dec!(3.0)),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
        let p2 = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: a2.id(),
            name: "NEXT-2".into(),
            modality: DrugModality::Adc,
            mechanism_of_action: "Selective TYK2".into(),
            indication: "Psoriasis".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(1_500_000_000)),
            probability_of_success: Some(dec!(50)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: Some(dec!(3.0)),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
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
        store
            .upsert_program_target_link(&ProgramTargetLink {
                program_id: p1.id,
                target_id: target.id,
                action_type: TargetActionType::Inhibitor,
                notes: String::new(),
                created_at: now,
            })
            .unwrap();
        store
            .upsert_program_target_link(&ProgramTargetLink {
                program_id: p2.id,
                target_id: target.id,
                action_type: TargetActionType::Inhibitor,
                notes: String::new(),
                created_at: now,
            })
            .unwrap();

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
                "Patients were randomly assigned 1:1 in a double-blind trial with unbound trough Cmin exceeding IC90."
                    .into(),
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
        let state = AppState::new(store, MockProvider::new(), chrono::Duration::minutes(5))
            .with_research_services(services);
        let app = router(state);

        // 1. POST /api/programs/{id}/moa-attributes with null differentiation_notes
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/programs/{}/moa-attributes", p2.id))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "engineered_fix_for": ["narrow_therapeutic_index"],
                            "differentiation_notes": null
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        // 2. GET /api/programs/{id}/read-through-sim?event_kind=rival_safety_hold
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/programs/{}/read-through-sim?event_kind=rival_safety_hold",
                        p1.id
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let sim_json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            sim_json["assessments"][0]["outcome"],
            "competitive_clearance"
        );

        // 3. GET /api/programs/{id}/conviction-tree + POST /api/hypotheses/{id}/what-if
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/programs/{}/conviction-tree", p1.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let tree: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(tree["factors"].as_array().unwrap().len(), 4);
        let hyp_id = tree["hypothesis_id"].as_str().unwrap().to_string();

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/hypotheses/{hyp_id}/what-if"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "factor_key": "h_bio",
                            "delta_log_odds": "0.6",
                            "event_label": null,
                            "persist": true
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let wi: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert!(wi["persisted_update"].is_object());

        // 4. GET /api/research/calibration-scorecard (N=0 -> gated)
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/research/calibration-scorecard")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cal: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(cal["min_required_n"], 10);
        assert_eq!(cal["is_unlocked"], false);

        // 5. PUT /api/programs/{id}/pk-pd
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/programs/{}/pk-pd", p2.id))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "cmin_total_ng_ml": "500",
                            "cmax_total_ng_ml": "2000",
                            "fu_plasma": "0.10",
                            "mw_da": "500",
                            "ic50_nm": "10",
                            "ic90_nm": "50",
                            "notes": null
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let pk: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(pk["cmin_unbound_nm"], "100.00");
        assert_eq!(pk["cmin_u_over_ic90"], "2.00");
        assert_eq!(pk["coverage_tier"], "robust");

        // 6. PUT /api/programs/{id}/cmc-checklist
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/programs/{}/cmc-checklist", p2.id))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "items": [
                                { "key": "dar_distribution", "status": "pass", "notes": null },
                                { "key": "free_payload_spec", "status": "in_progress", "notes": "Assay underway" }
                            ]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cmc: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(cmc["modality"], "adc");
        assert_eq!(cmc["readiness_tier"], "in_progress");

        // 7. GET /api/literature/{id}/methods-hints
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/literature/{}/methods-hints", saved_paper.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let mh: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(mh["source"], "full_text_xml");
        assert_eq!(mh["hints"].as_array().unwrap().len(), 1);
    }
}
