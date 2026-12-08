//! Phase 7C HTTP handlers & evidence assembly helpers:
//! - Trial Readouts & Statistical Readout Auditor (`/api/trials/{id}/readouts*`, `/api/readouts/{id}`)
//! - 5-Pillar Translational Fidelity Matrix (`/api/programs/{id}/translational`)
//! - openFDA Class Safety & Approved SoC Labels (`/api/openfda/search`, `/api/programs/{id}/fda-labels*`, `/api/fda-labels/{id}`)
//! - Shared `assemble_asset_program_evidence` used by `pipeline::list_programs`, `filings::get_research_matrix`, and `poller::build_asset_dossier`.

use std::collections::HashMap;
use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{NaiveDate, Utc};
use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};

use crate::app::server::{ApiError, AppState};
use crate::app::storage::{LiteratureFilter, StorageError, Store};
use crate::domain::clinical_evidence::{
    FdaDrugLabel, OpenFdaSearchHit, PosCalibration, ReadoutAnalysisPopulation, ReadoutArmResult,
    ReadoutAuditReport, ReadoutEndpointType, ReadoutSource, TranslationalAssessment,
    TranslationalScoreSummary, TrialReadout,
};
use crate::domain::research::{ClinicalTrial, DrugProgram};
use crate::domain::target_biology::{
    BiologicalTarget, PreclinicalRigorSummary, TargetBiologySummary,
};
use crate::engine::clinical_evidence::{
    audit_trial_readout, calibrate_program_pos, score_translational_assessment,
};
use crate::engine::target_biology::{score_preclinical_rigor, summarize_target_biology};
use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId, FdaLabelId, TrialReadoutId};
use crate::market_data::MarketDataProvider;

// ── Shared Zero-I/O Evidence Assembly ──────────────────────────────────────

pub(crate) struct AssetProgramEvidence {
    pub calibrations: HashMap<DrugProgramId, PosCalibration>,
    pub translational_summaries: HashMap<DrugProgramId, TranslationalScoreSummary>,
    pub fda_labels_by_program: HashMap<DrugProgramId, Vec<FdaDrugLabel>>,
    pub readout_audits: Vec<(TrialReadout, ReadoutAuditReport)>,
}

/// Pure SQLite assembly of 7A/7B/7C evidence for all programs of an asset.
/// Zero network I/O.
pub(crate) fn assemble_asset_program_evidence(
    store: &Store,
    asset_id: AssetId,
    programs: &[DrugProgram],
) -> Result<AssetProgramEvidence, StorageError> {
    let trials = store.list_clinical_trials(asset_id)?;
    let readouts = store.list_asset_readouts(asset_id)?;
    let translational_map = store.list_asset_translational_assessments(asset_id)?;
    let fda_labels = store.list_asset_fda_labels(asset_id)?;
    let literature = store.list_literature_papers(&LiteratureFilter {
        asset_id: Some(asset_id),
        limit: Some(200),
        ..Default::default()
    })?;

    let mut targets_by_id: HashMap<crate::ids::BiologicalTargetId, BiologicalTarget> =
        HashMap::new();
    for t in store.list_biological_targets()? {
        targets_by_id.insert(t.id, t);
    }
    let program_target_badges = store.list_targets_for_asset_programs(asset_id)?;

    let readout_audits: Vec<(TrialReadout, ReadoutAuditReport)> = readouts
        .into_iter()
        .map(|r| {
            let audit = audit_trial_readout(&r);
            (r, audit)
        })
        .collect();

    let mut fda_labels_by_program: HashMap<DrugProgramId, Vec<FdaDrugLabel>> = HashMap::new();
    for label in fda_labels {
        fda_labels_by_program
            .entry(label.program_id)
            .or_default()
            .push(label);
    }

    let mut calibrations = HashMap::with_capacity(programs.len());
    let mut translational_summaries = HashMap::with_capacity(programs.len());

    for prog in programs {
        let prog_trials: Vec<ClinicalTrial> = trials
            .iter()
            .filter(|t| t.program_id == Some(prog.id))
            .cloned()
            .collect();
        let prog_trial_ids: std::collections::HashSet<ClinicalTrialId> =
            prog_trials.iter().map(|t| t.id).collect();

        let prog_readouts: Vec<(&TrialReadout, &ReadoutAuditReport)> = readout_audits
            .iter()
            .filter(|(r, _)| r.program_id == Some(prog.id) || prog_trial_ids.contains(&r.trial_id))
            .map(|(r, a)| (r, a))
            .collect();

        let indication_hint =
            (!prog.indication.trim().is_empty()).then_some(prog.indication.as_str());
        let prog_target_summaries: Vec<TargetBiologySummary> = program_target_badges
            .get(&prog.id)
            .map(|badges| {
                badges
                    .iter()
                    .filter_map(|b| targets_by_id.get(&b.target_id))
                    .filter_map(|t| t.open_targets_profile.as_ref())
                    .map(|prof| summarize_target_biology(prof, indication_hint))
                    .collect()
            })
            .unwrap_or_default();

        let prog_lit_rigor: Vec<PreclinicalRigorSummary> = literature
            .iter()
            .filter(|p| p.program_id == Some(prog.id) || p.program_id.is_none())
            .filter_map(|p| {
                p.preclinical_rigor
                    .as_ref()
                    .and_then(|c| score_preclinical_rigor(c, p.is_preprint))
            })
            .collect();

        let prog_fda = fda_labels_by_program
            .get(&prog.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let tr_summary = score_translational_assessment(
            translational_map.get(&prog.id),
            &prog_target_summaries,
            prog_fda,
        );

        let cal = calibrate_program_pos(
            prog,
            &prog_trials,
            &prog_readouts,
            &prog_target_summaries,
            &prog_lit_rigor,
            Some(&tr_summary),
            prog_fda,
        );

        translational_summaries.insert(prog.id, tr_summary);
        calibrations.insert(prog.id, cal);
    }

    Ok(AssetProgramEvidence {
        calibrations,
        translational_summaries,
        fda_labels_by_program,
        readout_audits,
    })
}

/// Load linked target biology summaries for a single program (used by `GET/PUT /api/programs/{id}/translational`).
fn load_program_target_summaries(
    store: &Store,
    program: &DrugProgram,
) -> Result<Vec<TargetBiologySummary>, StorageError> {
    let badges = store.list_targets_for_program(program.id)?;
    let hint = (!program.indication.trim().is_empty()).then_some(program.indication.as_str());
    let mut out = Vec::new();
    for b in badges {
        if let Some(target) = store.get_biological_target(b.target_id)?
            && let Some(prof) = target.open_targets_profile.as_ref()
        {
            out.push(summarize_target_biology(prof, hint));
        }
    }
    Ok(out)
}

// ── 1. Trial Readouts & Statistical Auditor Endpoints ──────────────────────

#[derive(Serialize)]
pub(super) struct TrialReadoutView {
    #[serde(flatten)]
    readout: TrialReadout,
    audit: ReadoutAuditReport,
}

#[derive(Serialize)]
pub(super) struct TrialReadoutsResponse {
    trial_id: ClinicalTrialId,
    readouts: Vec<TrialReadoutView>,
}

#[derive(Serialize)]
pub(super) struct ImportCtGovReadoutsResponse {
    trial_id: ClinicalTrialId,
    imported: usize,
    readouts: Vec<TrialReadoutView>,
}

#[derive(Deserialize)]
pub(super) struct ReadoutWriteRequest {
    title: String,
    #[serde(default)]
    readout_date: Option<String>,
    #[serde(default)]
    source: ReadoutSource,
    #[serde(default)]
    source_url: Option<String>,
    #[serde(default)]
    is_interim: bool,
    #[serde(default)]
    primary_endpoint_name: String,
    #[serde(default)]
    endpoint_type: ReadoutEndpointType,
    #[serde(default)]
    analysis_population: ReadoutAnalysisPopulation,
    #[serde(default)]
    effect_size_label: String,
    #[serde(default)]
    hazard_ratio: Option<String>,
    #[serde(default)]
    ci_lower: Option<String>,
    #[serde(default)]
    ci_upper: Option<String>,
    #[serde(default)]
    p_value: Option<String>,
    #[serde(default)]
    p_value_is_nominal: bool,
    #[serde(default)]
    alpha_threshold: Option<String>,
    #[serde(default)]
    multiplicity_adjusted: bool,
    #[serde(default)]
    primary_endpoint_met: Option<bool>,
    #[serde(default)]
    arms: Vec<ReadoutArmResult>,
    #[serde(default)]
    raw_notes: String,
}

fn parse_opt_dec_field(raw: Option<String>, name: &str) -> Result<Option<Decimal>, ApiError> {
    match raw {
        None => Ok(None),
        Some(s) => {
            let t = s.trim();
            if t.is_empty() {
                Ok(None)
            } else {
                Decimal::from_str(t)
                    .map(Some)
                    .map_err(|_| ApiError::BadRequest(format!("invalid decimal for {name}: '{s}'")))
            }
        }
    }
}

fn parse_opt_date_field(raw: Option<String>, name: &str) -> Result<Option<NaiveDate>, ApiError> {
    match raw {
        None => Ok(None),
        Some(s) => {
            let t = s.trim();
            if t.is_empty() {
                Ok(None)
            } else {
                NaiveDate::parse_from_str(t, "%Y-%m-%d")
                    .map(Some)
                    .map_err(|_| {
                        ApiError::BadRequest(format!("invalid YYYY-MM-DD date for {name}: '{s}'"))
                    })
            }
        }
    }
}

fn to_readout_view(readout: TrialReadout) -> TrialReadoutView {
    let audit = audit_trial_readout(&readout);
    TrialReadoutView { readout, audit }
}

pub(super) async fn list_trial_readouts<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
) -> Result<Json<TrialReadoutsResponse>, ApiError> {
    let store = state.lock_store()?;
    if store.get_clinical_trial(trial_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "clinical trial {trial_id} not found"
        )));
    }
    let readouts = store
        .list_trial_readouts(trial_id)?
        .into_iter()
        .map(to_readout_view)
        .collect();
    Ok(Json(TrialReadoutsResponse { trial_id, readouts }))
}

pub(super) async fn list_asset_readouts<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<Vec<TrialReadoutView>>, ApiError> {
    let store = state.lock_store()?;
    if store.get_asset(asset_id)?.is_none() {
        return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
    }
    let readouts = store
        .list_asset_readouts(asset_id)?
        .into_iter()
        .map(to_readout_view)
        .collect();
    Ok(Json(readouts))
}

pub(super) async fn create_trial_readout<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
    Json(req): Json<ReadoutWriteRequest>,
) -> Result<(StatusCode, Json<TrialReadoutView>), ApiError> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err(ApiError::BadRequest("readout title cannot be empty".into()));
    }
    let readout_date = parse_opt_date_field(req.readout_date, "readout_date")?;
    let hazard_ratio = parse_opt_dec_field(req.hazard_ratio, "hazard_ratio")?;
    let ci_lower = parse_opt_dec_field(req.ci_lower, "ci_lower")?;
    let ci_upper = parse_opt_dec_field(req.ci_upper, "ci_upper")?;
    let p_value = parse_opt_dec_field(req.p_value, "p_value")?;
    let alpha_threshold = parse_opt_dec_field(req.alpha_threshold, "alpha_threshold")?;

    let store = state.lock_store()?;
    let trial = store
        .get_clinical_trial(trial_id)?
        .ok_or_else(|| ApiError::NotFound(format!("clinical trial {trial_id} not found")))?;

    let now = Utc::now();
    let readout = TrialReadout {
        id: TrialReadoutId::new(),
        trial_id,
        asset_id: trial.asset_id,
        program_id: trial.program_id,
        title: title.to_string(),
        readout_date,
        source: req.source,
        source_url: req
            .source_url
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        is_interim: req.is_interim,
        primary_endpoint_name: req.primary_endpoint_name.trim().to_string(),
        endpoint_type: req.endpoint_type,
        analysis_population: req.analysis_population,
        effect_size_label: req.effect_size_label.trim().to_string(),
        hazard_ratio,
        ci_lower,
        ci_upper,
        p_value,
        p_value_is_nominal: req.p_value_is_nominal,
        alpha_threshold,
        multiplicity_adjusted: req.multiplicity_adjusted,
        primary_endpoint_met: req.primary_endpoint_met,
        arms: req.arms,
        raw_notes: req.raw_notes.trim().to_string(),
        created_at: now,
        updated_at: now,
    };
    store.create_trial_readout(&readout)?;
    Ok((StatusCode::CREATED, Json(to_readout_view(readout))))
}

pub(super) async fn update_trial_readout<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(readout_id): Path<TrialReadoutId>,
    Json(req): Json<ReadoutWriteRequest>,
) -> Result<Json<TrialReadoutView>, ApiError> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err(ApiError::BadRequest("readout title cannot be empty".into()));
    }
    let readout_date = parse_opt_date_field(req.readout_date, "readout_date")?;
    let hazard_ratio = parse_opt_dec_field(req.hazard_ratio, "hazard_ratio")?;
    let ci_lower = parse_opt_dec_field(req.ci_lower, "ci_lower")?;
    let ci_upper = parse_opt_dec_field(req.ci_upper, "ci_upper")?;
    let p_value = parse_opt_dec_field(req.p_value, "p_value")?;
    let alpha_threshold = parse_opt_dec_field(req.alpha_threshold, "alpha_threshold")?;

    let store = state.lock_store()?;
    let mut existing = store
        .get_trial_readout(readout_id)?
        .ok_or_else(|| ApiError::NotFound(format!("trial readout {readout_id} not found")))?;

    existing.title = title.to_string();
    existing.readout_date = readout_date;
    existing.source = req.source;
    existing.source_url = req
        .source_url
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    existing.is_interim = req.is_interim;
    existing.primary_endpoint_name = req.primary_endpoint_name.trim().to_string();
    existing.endpoint_type = req.endpoint_type;
    existing.analysis_population = req.analysis_population;
    existing.effect_size_label = req.effect_size_label.trim().to_string();
    existing.hazard_ratio = hazard_ratio;
    existing.ci_lower = ci_lower;
    existing.ci_upper = ci_upper;
    existing.p_value = p_value;
    existing.p_value_is_nominal = req.p_value_is_nominal;
    existing.alpha_threshold = alpha_threshold;
    existing.multiplicity_adjusted = req.multiplicity_adjusted;
    existing.primary_endpoint_met = req.primary_endpoint_met;
    existing.arms = req.arms;
    existing.raw_notes = req.raw_notes.trim().to_string();
    existing.updated_at = Utc::now();

    store.update_trial_readout(&existing)?;
    Ok(Json(to_readout_view(existing)))
}

pub(super) async fn delete_trial_readout<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(readout_id): Path<TrialReadoutId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if !store.delete_trial_readout(readout_id)? {
        return Err(ApiError::NotFound(format!(
            "trial readout {readout_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn import_ctgov_readouts<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
) -> Result<Json<ImportCtGovReadoutsResponse>, ApiError> {
    let (nct_id, asset_id, program_id) = {
        let store = state.lock_store()?;
        let trial = store
            .get_clinical_trial(trial_id)?
            .ok_or_else(|| ApiError::NotFound(format!("clinical trial {trial_id} not found")))?;
        (trial.nct_id, trial.asset_id, trial.program_id)
    };

    let fetched = state
        .research
        .clinical_trials
        .fetch_study_results(&nct_id)
        .await?;

    let store = state.lock_store()?;
    let existing = store.list_trial_readouts(trial_id)?;
    let now = Utc::now();
    let mut imported = 0usize;

    for raw in fetched {
        let ep_key = raw.primary_endpoint_name.trim().to_ascii_lowercase();
        let existing_match = existing.iter().find(|r| {
            r.source == ReadoutSource::CtgovResults
                && r.primary_endpoint_name.trim().to_ascii_lowercase() == ep_key
        });
        let ctgov_url = Some(format!(
            "https://clinicaltrials.gov/study/{nct_id}?tab=results"
        ));
        if let Some(prev) = existing_match {
            let mut updated = prev.clone();
            updated.title = raw.title;
            updated.readout_date = raw.readout_date;
            updated.source_url = ctgov_url;
            updated.endpoint_type = raw.endpoint_type;
            updated.effect_size_label = raw.effect_size_label;
            updated.hazard_ratio = raw.hazard_ratio;
            updated.ci_lower = raw.ci_lower;
            updated.ci_upper = raw.ci_upper;
            updated.p_value = raw.p_value;
            updated.arms = raw.arms;
            if updated.raw_notes.trim().is_empty() {
                updated.raw_notes = raw.raw_notes;
            }
            updated.updated_at = now;
            store.update_trial_readout(&updated)?;
        } else {
            let primary_endpoint_met = raw.p_value.map(|p| p < dec!(0.05));
            let readout = TrialReadout {
                id: TrialReadoutId::new(),
                trial_id,
                asset_id,
                program_id,
                title: raw.title,
                readout_date: raw.readout_date,
                source: ReadoutSource::CtgovResults,
                source_url: ctgov_url,
                is_interim: false,
                primary_endpoint_name: raw.primary_endpoint_name,
                endpoint_type: raw.endpoint_type,
                analysis_population: ReadoutAnalysisPopulation::Unknown,
                effect_size_label: raw.effect_size_label,
                hazard_ratio: raw.hazard_ratio,
                ci_lower: raw.ci_lower,
                ci_upper: raw.ci_upper,
                p_value: raw.p_value,
                p_value_is_nominal: false,
                alpha_threshold: Some(dec!(0.05)),
                multiplicity_adjusted: false,
                primary_endpoint_met,
                arms: raw.arms,
                raw_notes: raw.raw_notes,
                created_at: now,
                updated_at: now,
            };
            store.create_trial_readout(&readout)?;
            imported += 1;
        }
    }

    let readouts = store
        .list_trial_readouts(trial_id)?
        .into_iter()
        .map(to_readout_view)
        .collect();
    Ok(Json(ImportCtGovReadoutsResponse {
        trial_id,
        imported,
        readouts,
    }))
}

// ── 2. 5-Pillar Translational Fidelity Matrix Endpoints ────────────────────

#[derive(Serialize)]
pub(super) struct ProgramTranslationalResponse {
    program_id: DrugProgramId,
    assessment: Option<TranslationalAssessment>,
    summary: TranslationalScoreSummary,
}

#[derive(Deserialize)]
pub(super) struct PutTranslationalRequest {
    #[serde(default)]
    species_homology_score: Option<u8>,
    #[serde(default)]
    species_homology_notes: String,
    #[serde(default)]
    pk_pd_engagement_score: Option<u8>,
    #[serde(default)]
    pk_pd_engagement_notes: String,
    #[serde(default)]
    biomarker_bridge_score: Option<u8>,
    #[serde(default)]
    biomarker_bridge_notes: String,
    #[serde(default)]
    human_genetics_score: Option<u8>,
    #[serde(default)]
    human_genetics_notes: String,
    #[serde(default)]
    safety_margin_score: Option<u8>,
    #[serde(default)]
    safety_margin_notes: String,
}

fn validate_pillar_score(score: Option<u8>, name: &str) -> Result<Option<u8>, ApiError> {
    if let Some(s) = score
        && s > 5
    {
        return Err(ApiError::BadRequest(format!(
            "{name} must be between 0 and 5"
        )));
    }
    Ok(score)
}

pub(super) async fn get_program_translational<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ProgramTranslationalResponse>, ApiError> {
    let store = state.lock_store()?;
    let program = store
        .get_drug_program(program_id)?
        .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;
    let assessment = store.get_translational_assessment(program_id)?;
    let target_summaries = load_program_target_summaries(&store, &program)?;
    let fda_labels = store.list_program_fda_labels(program_id)?;
    let summary =
        score_translational_assessment(assessment.as_ref(), &target_summaries, &fda_labels);
    Ok(Json(ProgramTranslationalResponse {
        program_id,
        assessment,
        summary,
    }))
}

pub(super) async fn put_program_translational<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(req): Json<PutTranslationalRequest>,
) -> Result<Json<ProgramTranslationalResponse>, ApiError> {
    let species = validate_pillar_score(req.species_homology_score, "species_homology_score")?;
    let pk_pd = validate_pillar_score(req.pk_pd_engagement_score, "pk_pd_engagement_score")?;
    let bio = validate_pillar_score(req.biomarker_bridge_score, "biomarker_bridge_score")?;
    let genetics = validate_pillar_score(req.human_genetics_score, "human_genetics_score")?;
    let safety = validate_pillar_score(req.safety_margin_score, "safety_margin_score")?;

    let store = state.lock_store()?;
    let program = store
        .get_drug_program(program_id)?
        .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;

    let assessment = TranslationalAssessment {
        program_id,
        asset_id: program.asset_id,
        species_homology_score: species,
        species_homology_notes: req.species_homology_notes.trim().to_string(),
        pk_pd_engagement_score: pk_pd,
        pk_pd_engagement_notes: req.pk_pd_engagement_notes.trim().to_string(),
        biomarker_bridge_score: bio,
        biomarker_bridge_notes: req.biomarker_bridge_notes.trim().to_string(),
        human_genetics_score: genetics,
        human_genetics_notes: req.human_genetics_notes.trim().to_string(),
        safety_margin_score: safety,
        safety_margin_notes: req.safety_margin_notes.trim().to_string(),
        updated_at: Utc::now(),
    };
    store.upsert_translational_assessment(&assessment)?;
    let target_summaries = load_program_target_summaries(&store, &program)?;
    let fda_labels = store.list_program_fda_labels(program_id)?;
    let summary = score_translational_assessment(Some(&assessment), &target_summaries, &fda_labels);
    Ok(Json(ProgramTranslationalResponse {
        program_id,
        assessment: Some(assessment),
        summary,
    }))
}

// ── 3. openFDA Class Safety & Approved SoC Endpoints ───────────────────────

#[derive(Deserialize)]
pub(super) struct OpenFdaSearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct OpenFdaSearchResponse {
    query: String,
    hits: Vec<OpenFdaSearchHit>,
}

pub(super) async fn search_openfda<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(q): Query<OpenFdaSearchQuery>,
) -> Result<Json<OpenFdaSearchResponse>, ApiError> {
    let query = q.q.trim().to_string();
    if query.is_empty() {
        return Ok(Json(OpenFdaSearchResponse {
            query,
            hits: Vec::new(),
        }));
    }
    let limit = q.limit.unwrap_or(10).clamp(1, 25);
    let hits = state.research.open_fda.search_labels(&query, limit).await?;
    Ok(Json(OpenFdaSearchResponse { query, hits }))
}

#[derive(Serialize)]
pub(super) struct ProgramFdaLabelsResponse {
    program_id: DrugProgramId,
    labels: Vec<FdaDrugLabel>,
}

#[derive(Deserialize)]
pub(super) struct PinFdaLabelRequest {
    set_id: String,
    brand_name: String,
    #[serde(default)]
    generic_name: String,
    #[serde(default)]
    manufacturer: Option<String>,
    #[serde(default)]
    application_number: Option<String>,
    #[serde(default)]
    pharm_class: Vec<String>,
    #[serde(default)]
    route: Vec<String>,
    #[serde(default)]
    indications_and_usage: Option<String>,
    #[serde(default)]
    boxed_warning: Option<String>,
    #[serde(default)]
    has_boxed_warning: bool,
    #[serde(default)]
    warnings_and_cautions: Option<String>,
    #[serde(default)]
    adverse_reactions_summary: Option<String>,
    #[serde(default)]
    effective_time: Option<String>,
    #[serde(default)]
    is_soc_benchmark: bool,
    #[serde(default)]
    notes: String,
}

#[derive(Deserialize)]
pub(super) struct UpdateFdaLabelRequest {
    is_soc_benchmark: Option<bool>,
    notes: Option<String>,
}

pub(super) async fn list_program_fda_labels<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ProgramFdaLabelsResponse>, ApiError> {
    let store = state.lock_store()?;
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }
    let labels = store.list_program_fda_labels(program_id)?;
    Ok(Json(ProgramFdaLabelsResponse { program_id, labels }))
}

pub(super) async fn pin_program_fda_label<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(req): Json<PinFdaLabelRequest>,
) -> Result<(StatusCode, Json<FdaDrugLabel>), ApiError> {
    if req.set_id.trim().is_empty() || req.brand_name.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "set_id and brand_name are required".into(),
        ));
    }
    let store = state.lock_store()?;
    let program = store
        .get_drug_program(program_id)?
        .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;

    let now = Utc::now();
    let boxed_warning = req
        .boxed_warning
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let has_boxed_warning = req.has_boxed_warning || boxed_warning.is_some();

    let label = FdaDrugLabel {
        id: FdaLabelId::new(),
        program_id,
        asset_id: program.asset_id,
        set_id: req.set_id.trim().to_string(),
        brand_name: req.brand_name.trim().to_string(),
        generic_name: req.generic_name.trim().to_string(),
        manufacturer: req.manufacturer,
        application_number: req.application_number,
        pharm_class: req.pharm_class,
        route: req.route,
        indications_and_usage: req.indications_and_usage,
        boxed_warning,
        has_boxed_warning,
        warnings_and_cautions: req.warnings_and_cautions,
        adverse_reactions_summary: req.adverse_reactions_summary,
        effective_time: req.effective_time,
        is_soc_benchmark: req.is_soc_benchmark,
        notes: req.notes.trim().to_string(),
        fetched_at: now,
        created_at: now,
        updated_at: now,
    };
    let saved = store.upsert_fda_label(&label)?;
    Ok((StatusCode::CREATED, Json(saved)))
}

pub(super) async fn update_fda_label<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(label_id): Path<FdaLabelId>,
    Json(req): Json<UpdateFdaLabelRequest>,
) -> Result<Json<FdaDrugLabel>, ApiError> {
    let store = state.lock_store()?;
    let mut existing = store
        .get_fda_label(label_id)?
        .ok_or_else(|| ApiError::NotFound(format!("FDA label {label_id} not found")))?;
    if let Some(soc) = req.is_soc_benchmark {
        existing.is_soc_benchmark = soc;
    }
    if let Some(notes) = req.notes {
        existing.notes = notes.trim().to_string();
    }
    existing.updated_at = Utc::now();
    store.update_fda_label_meta(
        label_id,
        existing.is_soc_benchmark,
        &existing.notes,
        existing.updated_at,
    )?;
    Ok(Json(existing))
}

pub(super) async fn delete_fda_label<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(label_id): Path<FdaLabelId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if !store.delete_fda_label(label_id)? {
        return Err(ApiError::NotFound(format!(
            "FDA label {label_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use chrono::NaiveDate;
    use rust_decimal::dec;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::app::server::{AppState, ResearchServices, router};
    use crate::app::storage::Store;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::clinical_evidence::{
        CtGovResultReadout, OpenFdaSearchHit, ReadoutArmResult, ReadoutEndpointType,
    };
    use crate::market_data::MockProvider;
    use crate::research_data::MockResearchProvider;

    async fn json_req(
        app: &axum::Router,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        let req_body = if let Some(b) = body {
            builder = builder.header("content-type", "application/json");
            Body::from(b.to_string())
        } else {
            Body::empty()
        };
        let resp = app
            .clone()
            .oneshot(builder.body(req_body).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let val = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };
        (status, val)
    }

    #[tokio::test]
    async fn phase_7c_readouts_translational_openfda_pos_and_dossier_flow() {
        let store = Store::open_in_memory().unwrap();
        let asset = Asset::new(
            Ticker::new("EVID"),
            "Evidence Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let asset_id = asset.id();
        store.upsert_asset(&asset).unwrap();
        let wl = store.create_watchlist("Biotech").unwrap();
        store.add_watchlist_member(wl.id, asset_id).unwrap();

        let mock_research = Arc::new(
            MockResearchProvider::new()
                .with_trial_results(
                    "NCT05551234",
                    vec![CtGovResultReadout {
                        title: "CT.gov: ACR50 at Week 24".into(),
                        readout_date: NaiveDate::from_ymd_opt(2026, 3, 10),
                        primary_endpoint_name: "ACR50 at Week 24".into(),
                        endpoint_type: ReadoutEndpointType::Binary,
                        effect_size_label: "Diff: +26.0%".into(),
                        hazard_ratio: None,
                        ci_lower: Some(dec!(14.0)),
                        ci_upper: Some(dec!(38.0)),
                        p_value: Some(dec!(0.0002)),
                        arms: vec![
                            ReadoutArmResult {
                                arm_name: "EVID-101 100mg".into(),
                                is_control: false,
                                enrolled_n: Some(140),
                                analyzed_n: Some(136),
                                discontinued_n: Some(4),
                                response_rate_pct: Some(dec!(51.5)),
                                ..Default::default()
                            },
                            ReadoutArmResult {
                                arm_name: "Placebo".into(),
                                is_control: true,
                                enrolled_n: Some(140),
                                analyzed_n: Some(137),
                                discontinued_n: Some(3),
                                response_rate_pct: Some(dec!(25.5)),
                                ..Default::default()
                            },
                        ],
                        raw_notes: "Imported from CT.gov".into(),
                    }],
                )
                .with_fda_search(
                    "rinvoq",
                    vec![OpenFdaSearchHit {
                        set_id: "spl-rinvoq-1".into(),
                        brand_name: "RINVOQ".into(),
                        generic_name: "UPADACITINIB".into(),
                        manufacturer: Some("AbbVie Inc.".into()),
                        application_number: Some("NDA211675".into()),
                        pharm_class: vec!["Janus Kinase Inhibitor [EPC]".into()],
                        route: vec!["ORAL".into()],
                        indications_and_usage: Some("Rheumatoid arthritis".into()),
                        boxed_warning: Some("SERIOUS INFECTIONS AND MACE".into()),
                        has_boxed_warning: true,
                        warnings_and_cautions: Some("Infections".into()),
                        adverse_reactions_summary: Some("URI".into()),
                        effective_time: Some("20250401".into()),
                    }],
                ),
        );

        let services = ResearchServices {
            clinical_trials: mock_research.clone(),
            open_fda: mock_research.clone(),
            ..ResearchServices::default()
        };
        let state = AppState::new(store, MockProvider::new(), chrono::Duration::minutes(5))
            .with_research_services(services);
        let app = router(state);

        // 1. Create program & trial
        let (st, prog_val) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{asset_id}/programs"),
            Some(json!({
                "name": "EVID-101",
                "modality": "small_molecule",
                "mechanism_of_action": "Selective TYK2 inhibitor",
                "indication": "Rheumatoid Arthritis (Autoimmune)",
                "stage": "phase2",
                "is_lead": true,
                "peak_sales_usd": "2000000000",
                "probability_of_success": "30"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let program_id = prog_val["id"].as_str().unwrap().to_string();

        let (st, trial_val) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{asset_id}/trials"),
            Some(json!({
                "nct_id": "NCT05551234",
                "program_id": program_id,
                "brief_title": "Phase 2b RA Study",
                "phase": "PHASE2",
                "overall_status": "COMPLETED"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let trial_id = trial_val["id"].as_str().unwrap().to_string();

        // 2. Import CT.gov resultsSection (and verify idempotency on second call)
        let (st, imp1) = json_req(
            &app,
            Method::POST,
            &format!("/api/trials/{trial_id}/readouts/import-ctgov"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(imp1["imported"], 1);
        assert_eq!(imp1["readouts"].as_array().unwrap().len(), 1);
        assert_eq!(
            imp1["readouts"][0]["audit"]["statistical_verdict"],
            "Statistically Robust"
        );

        let (st, imp2) = json_req(
            &app,
            Method::POST,
            &format!("/api/trials/{trial_id}/readouts/import-ctgov"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(imp2["imported"], 0);
        assert_eq!(imp2["readouts"].as_array().unwrap().len(), 1);

        // 3. Log manual PR readout with nominal p-value + post-hoc subgroup and delete it afterwards
        let (st, man_r) = json_req(
            &app,
            Method::POST,
            &format!("/api/trials/{trial_id}/readouts"),
            Some(json!({
                "title": "Exploratory PR Update",
                "source": "press_release",
                "primary_endpoint_name": "DAS28-CRP",
                "endpoint_type": "continuous",
                "analysis_population": "post_hoc_subgroup",
                "p_value": "0.042",
                "p_value_is_nominal": true,
                "raw_notes": "Post-hoc subgroup showed nominal p=0.042."
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert_eq!(
            man_r["audit"]["statistical_verdict"],
            "Nominal / Unadjusted"
        );
        let man_id = man_r["id"].as_str().unwrap().to_string();
        let (st, _) = json_req(
            &app,
            Method::DELETE,
            &format!("/api/readouts/{man_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NO_CONTENT);

        // 4. Upsert 5-pillar Translational Fidelity Matrix
        let (st, tr_val) = json_req(
            &app,
            Method::PUT,
            &format!("/api/programs/{program_id}/translational"),
            Some(json!({
                "species_homology_score": 4,
                "species_homology_notes": "NHP cross-reactive",
                "pk_pd_engagement_score": 5,
                "pk_pd_engagement_notes": ">90% target coverage",
                "biomarker_bridge_score": 4,
                "biomarker_bridge_notes": "pSTAT4 validated",
                "human_genetics_score": 5,
                "human_genetics_notes": "Protective LoF variant",
                "safety_margin_score": 4,
                "safety_margin_notes": "15x NOAEL"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(tr_val["summary"]["grade"], "A");
        assert_eq!(tr_val["summary"]["assessed_pillars"], 5);

        // 5. Search openFDA & pin class label with Boxed Warning
        let (st, fda_hits) =
            json_req(&app, Method::GET, "/api/openfda/search?q=rinvoq", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(fda_hits["hits"].as_array().unwrap().len(), 1);
        let hit = &fda_hits["hits"][0];

        let (st, pinned) = json_req(
            &app,
            Method::POST,
            &format!("/api/programs/{program_id}/fda-labels"),
            Some(json!({
                "set_id": hit["set_id"],
                "brand_name": hit["brand_name"],
                "generic_name": hit["generic_name"],
                "application_number": hit["application_number"],
                "pharm_class": hit["pharm_class"],
                "boxed_warning": hit["boxed_warning"],
                "has_boxed_warning": true,
                "is_soc_benchmark": true,
                "notes": "JAK class comparator"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert_eq!(pinned["has_boxed_warning"], true);

        // 6. Verify Evidence-Anchored PoS in /api/assets/{id}/programs
        let (st, progs_resp) = json_req(
            &app,
            Method::GET,
            &format!("/api/assets/{asset_id}/programs"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(progs_resp["programs"][0]["boxed_warning_count"], 1);
        assert_eq!(
            progs_resp["programs"][0]["translational_summary"]["grade"],
            "A"
        );
        let pv = &progs_resp["valuation"];
        assert!(pv["evidence_total_pipeline_value_usd"].as_str().is_some());
        let cal = &pv["programs"][0]["pos_calibration"];
        assert_eq!(cal["therapeutic_area"], "immunology");
        assert_eq!(cal["base_rate_pct"], "24.0");
        assert!(cal["adjustments"].as_array().unwrap().len() >= 2);

        // 7. Verify Biotech Matrix rollup
        let (st, matrix) = json_req(&app, Method::GET, "/api/research/matrix", None).await;
        assert_eq!(st, StatusCode::OK);
        let row = &matrix.as_array().unwrap()[0];
        assert_eq!(row["lead_translational_grade"], "A");
        assert_eq!(row["readout_count"], 1);
        assert_eq!(row["fda_boxed_warning_count"], 1);
        assert!(row["lead_evidence_pos_pct"].as_str().is_some());

        // 8. Verify Markdown Dossier export contains all 7C sections
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(format!("/api/assets/{asset_id}/dossier?format=markdown"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let md = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), 1024 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(md.contains("Evidence PoS"));
        assert!(md.contains("## Clinical Readouts & Statistical Audit"));
        assert!(md.contains("## Translational Fidelity Matrix"));
        assert!(md.contains("## FDA Class Safety & Standard of Care Labels"));
        assert!(md.contains("RINVOQ"));
    }
}
