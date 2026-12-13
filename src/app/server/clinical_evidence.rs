//! Phase 7C HTTP handlers & evidence assembly helpers:
//! - Trial Readouts & Statistical Readout Auditor (`/api/trials/{id}/readouts*`, `/api/readouts/{id}`)
//! - 5-Pillar Translational Fidelity Matrix (`/api/programs/{id}/translational`)
//! - openFDA Class Safety & Approved SoC Labels (`/api/openfda/search`, `/api/programs/{id}/fda-labels*`, `/api/fda-labels/{id}`)
//! - Shared `assemble_asset_program_evidence` used by `pipeline::list_programs`, `filings::get_research_matrix`, and `poller::build_asset_dossier`.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{NaiveDate, Utc};
use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};

use crate::app::server::pipeline::deserialize_double_option;
use crate::app::server::{ApiError, AppState};
use crate::app::storage::{LiteratureFilter, StorageError, Store};
use crate::domain::clinical_evidence::{
    FdaDrugLabel, OpenFdaSearchHit, PosCalibration, ReadoutAnalysisPopulation, ReadoutArmResult,
    ReadoutAuditReport, ReadoutEndpointType, ReadoutSource, TranslationalAssessment,
    TranslationalScoreSummary, TrialReadout,
};
use crate::domain::research::{ClinicalTrial, DrugProgram};
use crate::domain::target_biology::{
    BiologicalTarget, LiteraturePaper, PreclinicalRigorSummary, ProgramTargetBadge,
    TargetBiologySummary,
};
use crate::engine::clinical_evidence::{
    audit_trial_readout, calibrate_program_pos, score_translational_assessment,
};
use crate::engine::target_biology::{score_preclinical_rigor, summarize_target_biology};
use crate::ids::{
    AssetId, BiologicalTargetId, ClinicalTrialId, DrugProgramId, FdaLabelId, TrialReadoutId,
};
use crate::market_data::MarketDataProvider;

// ── Shared Zero-I/O Evidence Assembly ──────────────────────────────────────

pub(crate) struct AssetProgramEvidence {
    pub trials: Vec<ClinicalTrial>,
    pub program_target_badges: HashMap<DrugProgramId, Vec<ProgramTargetBadge>>,
    pub calibrations: HashMap<DrugProgramId, PosCalibration>,
    pub translational_summaries: HashMap<DrugProgramId, TranslationalScoreSummary>,
    pub fda_labels_by_program: HashMap<DrugProgramId, Vec<FdaDrugLabel>>,
    pub readout_audits: Vec<(TrialReadout, ReadoutAuditReport)>,
}

/// Bulk-preloaded Phase 7B/7C cache for `GET /api/research/matrix` so assembling
/// evidence across all assets performs O(1) SQL queries instead of N+1 scans.
pub(crate) struct BulkEvidenceCache {
    readouts_by_asset: HashMap<AssetId, Vec<TrialReadout>>,
    translational_by_program: HashMap<DrugProgramId, TranslationalAssessment>,
    fda_labels_by_program: HashMap<DrugProgramId, Vec<FdaDrugLabel>>,
    targets_by_id: HashMap<BiologicalTargetId, BiologicalTarget>,
    target_ids_by_program: HashMap<DrugProgramId, Vec<BiologicalTargetId>>,
    literature_by_asset: HashMap<AssetId, Vec<LiteraturePaper>>,
}

impl BulkEvidenceCache {
    pub(crate) fn load(store: &Store) -> Result<Self, StorageError> {
        let readouts_by_asset = store.list_all_readouts_grouped()?;
        let translational_by_program = store.list_all_translational_assessments()?;
        let fda_labels_by_program = store.list_all_fda_labels_grouped()?;

        let mut targets_by_id = HashMap::new();
        for t in store.list_biological_targets()? {
            targets_by_id.insert(t.id, t);
        }

        let mut target_ids_by_program: HashMap<DrugProgramId, Vec<BiologicalTargetId>> =
            HashMap::new();
        for link in store.list_all_program_target_links()? {
            target_ids_by_program
                .entry(link.program_id)
                .or_default()
                .push(link.target_id);
        }

        let mut literature_by_asset: HashMap<AssetId, Vec<LiteraturePaper>> = HashMap::new();
        for paper in store.list_literature_papers(&LiteratureFilter::default())? {
            if let Some(aid) = paper.asset_id {
                literature_by_asset.entry(aid).or_default().push(paper);
            }
        }

        Ok(Self {
            readouts_by_asset,
            translational_by_program,
            fda_labels_by_program,
            targets_by_id,
            target_ids_by_program,
            literature_by_asset,
        })
    }

    pub(crate) fn target_symbols_for_programs(&self, programs: &[DrugProgram]) -> Vec<String> {
        let mut syms = std::collections::BTreeSet::new();
        for p in programs {
            if let Some(tids) = self.target_ids_by_program.get(&p.id) {
                for tid in tids {
                    if let Some(t) = self.targets_by_id.get(tid) {
                        syms.insert(t.hgnc_symbol.clone());
                    }
                }
            }
        }
        syms.into_iter().collect()
    }

    pub(crate) fn assemble_for_asset(
        &mut self,
        asset_id: AssetId,
        programs: &[DrugProgram],
        trials: &[ClinicalTrial],
    ) -> AssetProgramEvidence {
        let readouts = self.readouts_by_asset.remove(&asset_id).unwrap_or_default();
        let mut fda_labels_by_program = HashMap::new();
        for p in programs {
            if let Some(labels) = self.fda_labels_by_program.remove(&p.id) {
                fda_labels_by_program.insert(p.id, labels);
            }
        }
        let lit = self
            .literature_by_asset
            .get(&asset_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        assemble_asset_program_evidence_from_parts(
            programs,
            trials,
            readouts,
            &self.translational_by_program,
            fda_labels_by_program,
            &self.targets_by_id,
            &self.target_ids_by_program,
            lit,
            HashMap::new(),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn assemble_asset_program_evidence_from_parts(
    programs: &[DrugProgram],
    trials: &[ClinicalTrial],
    readouts: Vec<TrialReadout>,
    translational_map: &HashMap<DrugProgramId, TranslationalAssessment>,
    fda_labels_by_program: HashMap<DrugProgramId, Vec<FdaDrugLabel>>,
    targets_by_id: &HashMap<BiologicalTargetId, BiologicalTarget>,
    target_ids_by_program: &HashMap<DrugProgramId, Vec<BiologicalTargetId>>,
    literature: &[LiteraturePaper],
    program_target_badges: HashMap<DrugProgramId, Vec<ProgramTargetBadge>>,
) -> AssetProgramEvidence {
    let readout_audits: Vec<(TrialReadout, ReadoutAuditReport)> = readouts
        .into_iter()
        .map(|r| {
            let audit = audit_trial_readout(&r);
            (r, audit)
        })
        .collect();

    let mut calibrations = HashMap::with_capacity(programs.len());
    let mut translational_summaries = HashMap::with_capacity(programs.len());

    for prog in programs {
        let prog_trials: Vec<ClinicalTrial> = trials
            .iter()
            .filter(|t| t.program_id == Some(prog.id))
            .cloned()
            .collect();
        let prog_trial_ids: HashSet<ClinicalTrialId> = prog_trials.iter().map(|t| t.id).collect();

        // Match readouts strictly via the trial's current program assignment so reassigning
        // or unlinking a trial never double-counts readouts across programs.
        let prog_readouts: Vec<(&TrialReadout, &ReadoutAuditReport)> = readout_audits
            .iter()
            .filter(|(r, _)| prog_trial_ids.contains(&r.trial_id))
            .map(|(r, a)| (r, a))
            .collect();

        let indication_hint =
            (!prog.indication.trim().is_empty()).then_some(prog.indication.as_str());
        let prog_target_summaries: Vec<TargetBiologySummary> = target_ids_by_program
            .get(&prog.id)
            .map(|tids| {
                tids.iter()
                    .filter_map(|tid| targets_by_id.get(tid))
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

    AssetProgramEvidence {
        trials: trials.to_vec(),
        program_target_badges,
        calibrations,
        translational_summaries,
        fda_labels_by_program,
        readout_audits,
    }
}

/// Pure SQLite assembly of 7A/7B/7C evidence for all programs of a single asset.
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

    let program_target_badges = store.list_targets_for_asset_programs(asset_id)?;
    let mut target_ids_by_program: HashMap<DrugProgramId, Vec<BiologicalTargetId>> =
        HashMap::with_capacity(program_target_badges.len());
    let mut needed_target_ids: HashSet<BiologicalTargetId> = HashSet::new();
    for (&pid, badges) in &program_target_badges {
        let ids: Vec<BiologicalTargetId> = badges.iter().map(|b| b.target_id).collect();
        for &tid in &ids {
            needed_target_ids.insert(tid);
        }
        target_ids_by_program.insert(pid, ids);
    }

    let mut targets_by_id: HashMap<BiologicalTargetId, BiologicalTarget> =
        HashMap::with_capacity(needed_target_ids.len());
    for tid in needed_target_ids {
        if let Some(t) = store.get_biological_target(tid)? {
            targets_by_id.insert(t.id, t);
        }
    }

    let mut fda_labels_by_program: HashMap<DrugProgramId, Vec<FdaDrugLabel>> = HashMap::new();
    for label in fda_labels {
        fda_labels_by_program
            .entry(label.program_id)
            .or_default()
            .push(label);
    }

    Ok(assemble_asset_program_evidence_from_parts(
        programs,
        &trials,
        readouts,
        &translational_map,
        fda_labels_by_program,
        &targets_by_id,
        &target_ids_by_program,
        &literature,
        program_target_badges,
    ))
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

#[derive(Deserialize)]
pub(super) struct UpdateReadoutRequest {
    title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    readout_date: Option<Option<String>>,
    source: Option<ReadoutSource>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    source_url: Option<Option<String>>,
    is_interim: Option<bool>,
    primary_endpoint_name: Option<String>,
    endpoint_type: Option<ReadoutEndpointType>,
    analysis_population: Option<ReadoutAnalysisPopulation>,
    effect_size_label: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    hazard_ratio: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    ci_lower: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    ci_upper: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    p_value: Option<Option<String>>,
    p_value_is_nominal: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    alpha_threshold: Option<Option<String>>,
    multiplicity_adjusted: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    primary_endpoint_met: Option<Option<bool>>,
    arms: Option<Vec<ReadoutArmResult>>,
    raw_notes: Option<String>,
}

fn sanitize_opt_string(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn validate_source_url(raw: Option<String>) -> Result<Option<String>, ApiError> {
    let Some(url) = sanitize_opt_string(raw) else {
        return Ok(None);
    };
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(ApiError::BadRequest(
            "source_url must start with http:// or https://".into(),
        ));
    }
    Ok(Some(url))
}

#[allow(clippy::too_many_arguments)]
fn validate_readout_fields(
    title: &str,
    endpoint_type: ReadoutEndpointType,
    hazard_ratio: Option<Decimal>,
    ci_lower: Option<Decimal>,
    ci_upper: Option<Decimal>,
    p_value: Option<Decimal>,
    alpha_threshold: Option<Decimal>,
    arms: &mut [ReadoutArmResult],
) -> Result<(), ApiError> {
    if title.trim().is_empty() {
        return Err(ApiError::BadRequest("readout title cannot be empty".into()));
    }
    if let Some(p) = p_value
        && !(Decimal::ZERO..=Decimal::ONE).contains(&p)
    {
        return Err(ApiError::BadRequest(
            "p_value must be between 0 and 1".into(),
        ));
    }
    if let Some(a) = alpha_threshold
        && (a <= Decimal::ZERO || a >= Decimal::ONE)
    {
        return Err(ApiError::BadRequest(
            "alpha_threshold must be strictly between 0 and 1".into(),
        ));
    }
    if let Some(hr) = hazard_ratio
        && hr <= Decimal::ZERO
    {
        return Err(ApiError::BadRequest(
            "hazard_ratio must be greater than 0".into(),
        ));
    }
    if let (Some(lo), Some(hi)) = (ci_lower, ci_upper) {
        if lo > hi {
            return Err(ApiError::BadRequest(
                "ci_lower cannot exceed ci_upper".into(),
            ));
        }
        if endpoint_type == ReadoutEndpointType::TimeToEvent && lo <= Decimal::ZERO {
            return Err(ApiError::BadRequest(
                "time_to_event confidence interval bounds must be > 0".into(),
            ));
        }
    }
    for (idx, arm) in arms.iter_mut().enumerate() {
        arm.arm_name = arm.arm_name.trim().to_string();
        if arm.arm_name.is_empty() {
            return Err(ApiError::BadRequest(format!(
                "arm #{} arm_name cannot be empty",
                idx + 1
            )));
        }
        for (fname, val) in [
            ("enrolled_n", arm.enrolled_n),
            ("analyzed_n", arm.analyzed_n),
            ("discontinued_n", arm.discontinued_n),
            ("responder_n", arm.responder_n),
        ] {
            if val.is_some_and(|v| v < 0) {
                return Err(ApiError::BadRequest(format!(
                    "arm '{}' {fname} cannot be negative",
                    arm.arm_name
                )));
            }
        }
        if let (Some(enr), Some(ana)) = (arm.enrolled_n, arm.analyzed_n)
            && ana > enr
        {
            return Err(ApiError::BadRequest(format!(
                "arm '{}' analyzed_n ({ana}) cannot exceed enrolled_n ({enr})",
                arm.arm_name
            )));
        }
        if let (Some(enr), Some(disc)) = (arm.enrolled_n, arm.discontinued_n)
            && disc > enr
        {
            return Err(ApiError::BadRequest(format!(
                "arm '{}' discontinued_n ({disc}) cannot exceed enrolled_n ({enr})",
                arm.arm_name
            )));
        }
        if let Some(resp) = arm.responder_n
            && let Some(n) = arm.analyzed_n.or(arm.enrolled_n)
            && resp > n
        {
            return Err(ApiError::BadRequest(format!(
                "arm '{}' responder_n ({resp}) cannot exceed sample size ({n})",
                arm.arm_name
            )));
        }
        for (fname, pct) in [
            ("response_rate_pct", arm.response_rate_pct),
            ("sae_rate_pct", arm.sae_rate_pct),
            ("ae_discontinuation_pct", arm.ae_discontinuation_pct),
        ] {
            if let Some(v) = pct
                && !(Decimal::ZERO..=dec!(100)).contains(&v)
            {
                return Err(ApiError::BadRequest(format!(
                    "arm '{}' {fname} must be between 0 and 100",
                    arm.arm_name
                )));
            }
        }
        if let Some(sd) = arm.sd
            && sd < Decimal::ZERO
        {
            return Err(ApiError::BadRequest(format!(
                "arm '{}' sd cannot be negative",
                arm.arm_name
            )));
        }
        if let Some(med) = arm.median_tte_months
            && med < Decimal::ZERO
        {
            return Err(ApiError::BadRequest(format!(
                "arm '{}' median_tte_months cannot be negative",
                arm.arm_name
            )));
        }
    }
    Ok(())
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
    Json(mut req): Json<ReadoutWriteRequest>,
) -> Result<(StatusCode, Json<TrialReadoutView>), ApiError> {
    let title = req.title.trim().to_string();
    let readout_date = parse_opt_date_field(req.readout_date, "readout_date")?;
    let source_url = validate_source_url(req.source_url)?;
    let hazard_ratio = parse_opt_dec_field(req.hazard_ratio, "hazard_ratio")?;
    let ci_lower = parse_opt_dec_field(req.ci_lower, "ci_lower")?;
    let ci_upper = parse_opt_dec_field(req.ci_upper, "ci_upper")?;
    let p_value = parse_opt_dec_field(req.p_value, "p_value")?;
    let alpha_threshold = parse_opt_dec_field(req.alpha_threshold, "alpha_threshold")?;

    validate_readout_fields(
        &title,
        req.endpoint_type,
        hazard_ratio,
        ci_lower,
        ci_upper,
        p_value,
        alpha_threshold,
        &mut req.arms,
    )?;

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
        title,
        readout_date,
        source: req.source,
        source_url,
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
    Json(req): Json<UpdateReadoutRequest>,
) -> Result<Json<TrialReadoutView>, ApiError> {
    let parsed_date = match req.readout_date {
        None => None,
        Some(opt) => Some(parse_opt_date_field(opt, "readout_date")?),
    };
    let parsed_url = match req.source_url {
        None => None,
        Some(opt) => Some(validate_source_url(opt)?),
    };
    let parsed_hr = match req.hazard_ratio {
        None => None,
        Some(opt) => Some(parse_opt_dec_field(opt, "hazard_ratio")?),
    };
    let parsed_ci_lo = match req.ci_lower {
        None => None,
        Some(opt) => Some(parse_opt_dec_field(opt, "ci_lower")?),
    };
    let parsed_ci_hi = match req.ci_upper {
        None => None,
        Some(opt) => Some(parse_opt_dec_field(opt, "ci_upper")?),
    };
    let parsed_p = match req.p_value {
        None => None,
        Some(opt) => Some(parse_opt_dec_field(opt, "p_value")?),
    };
    let parsed_alpha = match req.alpha_threshold {
        None => None,
        Some(opt) => Some(parse_opt_dec_field(opt, "alpha_threshold")?),
    };

    let store = state.lock_store()?;
    let mut existing = store
        .get_trial_readout(readout_id)?
        .ok_or_else(|| ApiError::NotFound(format!("trial readout {readout_id} not found")))?;

    if let Some(title) = req.title {
        existing.title = title.trim().to_string();
    }
    if let Some(d) = parsed_date {
        existing.readout_date = d;
    }
    if let Some(src) = req.source {
        existing.source = src;
    }
    if let Some(url) = parsed_url {
        existing.source_url = url;
    }
    if let Some(interim) = req.is_interim {
        existing.is_interim = interim;
    }
    if let Some(ep) = req.primary_endpoint_name {
        existing.primary_endpoint_name = ep.trim().to_string();
    }
    if let Some(et) = req.endpoint_type {
        existing.endpoint_type = et;
    }
    if let Some(pop) = req.analysis_population {
        existing.analysis_population = pop;
    }
    if let Some(eff) = req.effect_size_label {
        existing.effect_size_label = eff.trim().to_string();
    }
    if let Some(hr) = parsed_hr {
        existing.hazard_ratio = hr;
    }
    if let Some(lo) = parsed_ci_lo {
        existing.ci_lower = lo;
    }
    if let Some(hi) = parsed_ci_hi {
        existing.ci_upper = hi;
    }
    if let Some(p) = parsed_p {
        existing.p_value = p;
    }
    if let Some(nom) = req.p_value_is_nominal {
        existing.p_value_is_nominal = nom;
    }
    if let Some(alpha) = parsed_alpha {
        existing.alpha_threshold = alpha;
    }
    if let Some(mult) = req.multiplicity_adjusted {
        existing.multiplicity_adjusted = mult;
    }
    if let Some(met) = req.primary_endpoint_met {
        existing.primary_endpoint_met = met;
    }
    if let Some(arms) = req.arms {
        existing.arms = arms;
    }
    if let Some(notes) = req.raw_notes {
        existing.raw_notes = notes.trim().to_string();
    }

    validate_readout_fields(
        &existing.title,
        existing.endpoint_type,
        existing.hazard_ratio,
        existing.ci_lower,
        existing.ci_upper,
        existing.p_value,
        existing.alpha_threshold,
        &mut existing.arms,
    )?;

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
    let (nct_id, asset_id) = {
        let store = state.lock_store()?;
        let trial = store
            .get_clinical_trial(trial_id)?
            .ok_or_else(|| ApiError::NotFound(format!("clinical trial {trial_id} not found")))?;
        (trial.nct_id, trial.asset_id)
    };

    let _guard = state.try_begin_sync(asset_id, "ctgov_readouts")?;

    let (fetched, safety_profile) = state
        .research
        .clinical_trials
        .fetch_study_results_bundle(trial_id, &nct_id)
        .await?;

    let store = state.lock_store()?;
    if let Some(ref safety) = safety_profile {
        store.upsert_trial_safety_profile(safety)?;
    }
    let trial = store
        .get_clinical_trial(trial_id)?
        .ok_or_else(|| ApiError::NotFound(format!("clinical trial {trial_id} not found")))?;
    let program_id = trial.program_id;
    let mut existing = store.list_trial_readouts(trial_id)?;
    let now = Utc::now();
    let mut imported = 0usize;

    for raw in fetched {
        let ep_key = raw.primary_endpoint_name.trim().to_ascii_lowercase();
        let existing_idx = existing.iter().position(|r| {
            r.source == ReadoutSource::CtgovResults
                && r.primary_endpoint_name.trim().to_ascii_lowercase() == ep_key
        });
        let ctgov_url = Some(format!(
            "https://clinicaltrials.gov/study/{nct_id}?tab=results"
        ));
        let inferred_met = raw.p_value.map(|p| {
            let hr_unfavorable = raw.endpoint_type == ReadoutEndpointType::TimeToEvent
                && raw.hazard_ratio.is_some_and(|hr| hr > Decimal::ONE);
            p < dec!(0.05) && !hr_unfavorable
        });
        if let Some(idx) = existing_idx {
            let mut updated = existing[idx].clone();
            updated.program_id = program_id;
            updated.title = raw.title;
            updated.readout_date = raw.readout_date;
            updated.source_url = ctgov_url;
            updated.endpoint_type = raw.endpoint_type;
            updated.effect_size_label = raw.effect_size_label;
            updated.hazard_ratio = raw.hazard_ratio;
            updated.ci_lower = raw.ci_lower;
            updated.ci_upper = raw.ci_upper;
            updated.p_value = raw.p_value;
            updated.primary_endpoint_met = inferred_met;
            updated.arms = raw.arms;
            if updated.raw_notes.trim().is_empty() {
                updated.raw_notes = raw.raw_notes;
            }
            updated.updated_at = now;
            store.update_trial_readout(&updated)?;
            existing[idx] = updated;
        } else {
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
                primary_endpoint_met: inferred_met,
                arms: raw.arms,
                raw_notes: raw.raw_notes,
                created_at: now,
                updated_at: now,
            };
            store.create_trial_readout(&readout)?;
            existing.push(readout);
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
    clinical_pharmacology: Option<String>,
    #[serde(default)]
    clinical_studies: Option<String>,
    #[serde(default)]
    dosage_and_administration: Option<String>,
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
    let boxed_warning = sanitize_opt_string(req.boxed_warning);
    let has_boxed_warning = req.has_boxed_warning || boxed_warning.is_some();

    let label = FdaDrugLabel {
        id: FdaLabelId::new(),
        program_id,
        asset_id: program.asset_id,
        set_id: req.set_id.trim().to_ascii_lowercase(),
        brand_name: req.brand_name.trim().to_string(),
        generic_name: req.generic_name.trim().to_string(),
        manufacturer: sanitize_opt_string(req.manufacturer),
        application_number: sanitize_opt_string(req.application_number),
        pharm_class: req
            .pharm_class
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        route: req
            .route
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        indications_and_usage: sanitize_opt_string(req.indications_and_usage),
        boxed_warning,
        has_boxed_warning,
        warnings_and_cautions: sanitize_opt_string(req.warnings_and_cautions),
        adverse_reactions_summary: sanitize_opt_string(req.adverse_reactions_summary),
        clinical_pharmacology: sanitize_opt_string(req.clinical_pharmacology),
        clinical_studies: sanitize_opt_string(req.clinical_studies),
        dosage_and_administration: sanitize_opt_string(req.dosage_and_administration),
        effective_time: sanitize_opt_string(req.effective_time),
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
                        clinical_pharmacology: None,
                        clinical_studies: None,
                        dosage_and_administration: None,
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

    async fn setup_app() -> (axum::Router, crate::ids::AssetId, String, String) {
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
        let state = AppState::new(store, MockProvider::new(), chrono::Duration::minutes(5));
        let app = router(state);
        let (st, prog_val) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{asset_id}/programs"),
            Some(json!({
                "name": "EVID-101",
                "modality": "small_molecule",
                "indication": "Rheumatoid Arthritis",
                "stage": "phase2"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let prog_a = prog_val["id"].as_str().unwrap().to_string();
        let (st, trial_val) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{asset_id}/trials"),
            Some(json!({
                "nct_id": "NCT05559999",
                "program_id": prog_a,
                "brief_title": "Phase 2b Study",
                "phase": "PHASE2",
                "overall_status": "COMPLETED"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let trial_id = trial_val["id"].as_str().unwrap().to_string();
        (app, asset_id, prog_a, trial_id)
    }

    #[tokio::test]
    async fn patch_readout_preserves_fields_validates_bounds_and_syncs_trial_reassign() {
        let (app, asset_id, prog_a, trial_id) = setup_app().await;

        // Create second program B
        let (st, prog_b_json) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{asset_id}/programs"),
            Some(json!({
                "name": "BTEC-202",
                "modality": "antibody",
                "indication": "Rheumatoid Arthritis",
                "stage": "phase2"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let prog_b = prog_b_json["id"].as_str().unwrap().to_string();

        // Reject javascript: XSS source_url and out-of-range p_value
        let (st_xss, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/trials/{trial_id}/readouts"),
            Some(json!({
                "title": "Bad URL",
                "source_url": "javascript:alert(1)"
            })),
        )
        .await;
        assert_eq!(st_xss, StatusCode::BAD_REQUEST);

        let (st_neg_p, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/trials/{trial_id}/readouts"),
            Some(json!({
                "title": "Negative p",
                "p_value": "-0.05"
            })),
        )
        .await;
        assert_eq!(st_neg_p, StatusCode::BAD_REQUEST);

        // Create valid controlled readout
        let (st_create, created) = json_req(
            &app,
            Method::POST,
            &format!("/api/trials/{trial_id}/readouts"),
            Some(json!({
                "title": "Original Title",
                "readout_date": "2026-03-01",
                "source": "press_release",
                "source_url": "https://example.com/pr",
                "primary_endpoint_name": "ACR50",
                "endpoint_type": "binary",
                "analysis_population": "itt",
                "p_value": "0.002",
                "multiplicity_adjusted": true,
                "primary_endpoint_met": true,
                "arms": [
                    { "arm_name": "Drug", "is_control": false, "enrolled_n": 100, "analyzed_n": 98, "discontinued_n": 2, "response_rate_pct": "55.0" },
                    { "arm_name": "Placebo", "is_control": true, "enrolled_n": 100, "analyzed_n": 97, "discontinued_n": 3, "response_rate_pct": "22.0" }
                ]
            })),
        )
        .await;
        assert_eq!(st_create, StatusCode::CREATED);
        let readout_id = created["id"].as_str().unwrap();

        // Partial PATCH with only title preserves p_value, arms, readout_date, source_url
        let (st_patch, patched) = json_req(
            &app,
            Method::PATCH,
            &format!("/api/readouts/{readout_id}"),
            Some(json!({ "title": "Renamed Title" })),
        )
        .await;
        assert_eq!(st_patch, StatusCode::OK);
        assert_eq!(patched["title"], "Renamed Title");
        assert_eq!(patched["p_value"], "0.002");
        assert_eq!(patched["readout_date"], "2026-03-01");
        assert_eq!(patched["source_url"], "https://example.com/pr");
        assert_eq!(patched["arms"].as_array().unwrap().len(), 2);

        // Reassign trial from Program A to Program B; readout PoS must move strictly to Program B
        let (st_move, _) = json_req(
            &app,
            Method::PATCH,
            &format!("/api/trials/{trial_id}"),
            Some(json!({ "program_id": prog_b })),
        )
        .await;
        assert_eq!(st_move, StatusCode::OK);

        let (st_progs, progs_res) = json_req(
            &app,
            Method::GET,
            &format!("/api/assets/{asset_id}/programs"),
            None,
        )
        .await;
        assert_eq!(st_progs, StatusCode::OK);
        let vals = progs_res["valuation"]["programs"].as_array().unwrap();
        let val_a = vals
            .iter()
            .find(|v| v["program_id"] == prog_a.as_str())
            .unwrap();
        let val_b = vals
            .iter()
            .find(|v| v["program_id"] == prog_b.as_str())
            .unwrap();
        assert!(
            !val_a["pos_calibration"]["adjustments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["source"] == "readout_audit"),
            "Program A must not retain readout credit after trial reassignment"
        );
        assert!(
            val_b["pos_calibration"]["adjustments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["source"] == "readout_audit"),
            "Program B must receive readout credit after trial reassignment"
        );

        // Pin FDA label as SoC, then re-pin with is_soc_benchmark=false -> must preserve SoC=true
        let (st_pin1, pin1) = json_req(
            &app,
            Method::POST,
            &format!("/api/programs/{prog_a}/fda-labels"),
            Some(json!({
                "set_id": "SET-MIXED-CASE",
                "brand_name": "RINVOQ",
                "generic_name": "UPADACITINIB",
                "is_soc_benchmark": true,
                "notes": "Key SoC"
            })),
        )
        .await;
        assert_eq!(st_pin1, StatusCode::CREATED);
        assert_eq!(pin1["is_soc_benchmark"], true);

        let (st_pin2, pin2) = json_req(
            &app,
            Method::POST,
            &format!("/api/programs/{prog_a}/fda-labels"),
            Some(json!({
                "set_id": "set-mixed-case",
                "brand_name": "RINVOQ",
                "generic_name": "UPADACITINIB",
                "is_soc_benchmark": false
            })),
        )
        .await;
        assert_eq!(st_pin2, StatusCode::CREATED);
        assert_eq!(pin2["id"], pin1["id"]);
        assert_eq!(pin2["is_soc_benchmark"], true);
        assert_eq!(pin2["notes"], "Key SoC");
    }
}
