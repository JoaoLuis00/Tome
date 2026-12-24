use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{NaiveDate, Utc};
use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};

use crate::app::server::{
    ApiError, AppState, deleted_or_404, deserialize_double_option, ensure_asset, opt_trimmed,
    require_row, validate_optional_http_url,
};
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

pub(crate) struct AssetProgramEvidence {
    pub trials: Vec<ClinicalTrial>,
    pub program_target_badges: HashMap<DrugProgramId, Vec<ProgramTargetBadge>>,
    pub calibrations: HashMap<DrugProgramId, PosCalibration>,
    pub translational_summaries: HashMap<DrugProgramId, TranslationalScoreSummary>,
    pub fda_labels_by_program: HashMap<DrugProgramId, Vec<FdaDrugLabel>>,
    pub readout_audits: Vec<(TrialReadout, ReadoutAuditReport)>,
}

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
        let targets_by_id = store
            .list_biological_targets()?
            .into_iter()
            .map(|t| (t.id, t))
            .collect();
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
            readouts_by_asset: store.list_all_readouts_grouped()?,
            translational_by_program: store.list_all_translational_assessments()?,
            fda_labels_by_program: store.list_all_fda_labels_grouped()?,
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
        let fda_labels_by_program = programs
            .iter()
            .filter_map(|p| self.fda_labels_by_program.remove(&p.id).map(|l| (p.id, l)))
            .collect();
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
        let prog_readouts: Vec<_> = readout_audits
            .iter()
            .filter(|(r, _)| prog_trial_ids.contains(&r.trial_id))
            .map(|(r, a)| (r, a))
            .collect();
        let hint = (!prog.indication.trim().is_empty()).then_some(prog.indication.as_str());
        let prog_target_summaries: Vec<TargetBiologySummary> = target_ids_by_program
            .get(&prog.id)
            .map(|tids| {
                tids.iter()
                    .filter_map(|tid| targets_by_id.get(tid)?.open_targets_profile.as_ref())
                    .map(|prof| summarize_target_biology(prof, hint))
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
    let mut target_ids_by_program = HashMap::with_capacity(program_target_badges.len());
    let mut needed_ids = HashSet::new();
    for (&pid, badges) in &program_target_badges {
        let ids: Vec<_> = badges.iter().map(|b| b.target_id).collect();
        needed_ids.extend(ids.iter().copied());
        target_ids_by_program.insert(pid, ids);
    }
    let mut targets_by_id = HashMap::with_capacity(needed_ids.len());
    for tid in needed_ids {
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

fn load_program_target_summaries(
    store: &Store,
    program: &DrugProgram,
) -> Result<Vec<TargetBiologySummary>, StorageError> {
    let hint = (!program.indication.trim().is_empty()).then_some(program.indication.as_str());
    let mut out = Vec::new();
    for b in store.list_targets_for_program(program.id)? {
        if let Some(t) = store.get_biological_target(b.target_id)?
            && let Some(prof) = t.open_targets_profile.as_ref()
        {
            out.push(summarize_target_biology(prof, hint));
        }
    }
    Ok(out)
}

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

fn validate_source_url(raw: Option<String>) -> Result<Option<String>, ApiError> {
    validate_optional_http_url(raw.as_deref()).map_err(|err| match err {
        ApiError::BadRequest(_) => {
            ApiError::BadRequest("source_url must start with http:// or https://".into())
        }
        other => other,
    })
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
    if p_value.is_some_and(|p| !(Decimal::ZERO..=Decimal::ONE).contains(&p)) {
        return Err(ApiError::BadRequest(
            "p_value must be between 0 and 1".into(),
        ));
    }
    if alpha_threshold.is_some_and(|a| a <= Decimal::ZERO || a >= Decimal::ONE) {
        return Err(ApiError::BadRequest(
            "alpha_threshold must be strictly between 0 and 1".into(),
        ));
    }
    if hazard_ratio.is_some_and(|hr| hr <= Decimal::ZERO) {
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
            if pct.is_some_and(|v| !(Decimal::ZERO..=dec!(100)).contains(&v)) {
                return Err(ApiError::BadRequest(format!(
                    "arm '{}' {fname} must be between 0 and 100",
                    arm.arm_name
                )));
            }
        }
        if arm.sd.is_some_and(|sd| sd < Decimal::ZERO) {
            return Err(ApiError::BadRequest(format!(
                "arm '{}' sd cannot be negative",
                arm.arm_name
            )));
        }
        if arm.median_tte_months.is_some_and(|med| med < Decimal::ZERO) {
            return Err(ApiError::BadRequest(format!(
                "arm '{}' median_tte_months cannot be negative",
                arm.arm_name
            )));
        }
    }
    Ok(())
}

fn parse_opt_dec_field(raw: Option<String>, name: &str) -> Result<Option<Decimal>, ApiError> {
    let Some(t) = opt_trimmed(raw.as_deref()) else {
        return Ok(None);
    };
    Decimal::from_str(&t)
        .map(Some)
        .map_err(|_| ApiError::BadRequest(format!("invalid decimal for {name}: '{t}'")))
}

fn parse_opt_date_field(raw: Option<String>, name: &str) -> Result<Option<NaiveDate>, ApiError> {
    let Some(t) = opt_trimmed(raw.as_deref()) else {
        return Ok(None);
    };
    NaiveDate::parse_from_str(&t, "%Y-%m-%d")
        .map(Some)
        .map_err(|_| ApiError::BadRequest(format!("invalid YYYY-MM-DD date for {name}: '{t}'")))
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
    require_row(
        store.get_clinical_trial(trial_id)?,
        "clinical trial",
        trial_id,
    )?;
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
    ensure_asset(&store, asset_id)?;
    Ok(Json(
        store
            .list_asset_readouts(asset_id)?
            .into_iter()
            .map(to_readout_view)
            .collect(),
    ))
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
    let trial = require_row(
        store.get_clinical_trial(trial_id)?,
        "clinical trial",
        trial_id,
    )?;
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
    let parsed_date = req
        .readout_date
        .map(|o| parse_opt_date_field(o, "readout_date"))
        .transpose()?;
    let parsed_url = req.source_url.map(validate_source_url).transpose()?;
    let parsed_hr = req
        .hazard_ratio
        .map(|o| parse_opt_dec_field(o, "hazard_ratio"))
        .transpose()?;
    let parsed_lo = req
        .ci_lower
        .map(|o| parse_opt_dec_field(o, "ci_lower"))
        .transpose()?;
    let parsed_hi = req
        .ci_upper
        .map(|o| parse_opt_dec_field(o, "ci_upper"))
        .transpose()?;
    let parsed_p = req
        .p_value
        .map(|o| parse_opt_dec_field(o, "p_value"))
        .transpose()?;
    let parsed_alpha = req
        .alpha_threshold
        .map(|o| parse_opt_dec_field(o, "alpha_threshold"))
        .transpose()?;

    let store = state.lock_store()?;
    let mut existing = require_row(
        store.get_trial_readout(readout_id)?,
        "trial readout",
        readout_id,
    )?;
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
    if let Some(lo) = parsed_lo {
        existing.ci_lower = lo;
    }
    if let Some(hi) = parsed_hi {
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
    deleted_or_404(
        store.delete_trial_readout(readout_id)?,
        "trial readout",
        readout_id,
    )
}

pub(super) async fn import_ctgov_readouts<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
) -> Result<Json<ImportCtGovReadoutsResponse>, ApiError> {
    let (nct_id, asset_id) = state.with_store(|store| {
        let t = require_row(
            store.get_clinical_trial(trial_id)?,
            "clinical trial",
            trial_id,
        )?;
        Ok((t.nct_id, t.asset_id))
    })?;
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
    let trial = require_row(
        store.get_clinical_trial(trial_id)?,
        "clinical trial",
        trial_id,
    )?;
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
            let hr_unfav = raw.endpoint_type == ReadoutEndpointType::TimeToEvent
                && raw.hazard_ratio.is_some_and(|hr| hr > Decimal::ONE);
            p < dec!(0.05) && !hr_unfav
        });
        if let Some(idx) = existing_idx {
            let mut u = existing[idx].clone();
            u.program_id = program_id;
            u.title = raw.title;
            u.readout_date = raw.readout_date;
            u.source_url = ctgov_url;
            u.endpoint_type = raw.endpoint_type;
            u.effect_size_label = raw.effect_size_label;
            u.hazard_ratio = raw.hazard_ratio;
            u.ci_lower = raw.ci_lower;
            u.ci_upper = raw.ci_upper;
            u.p_value = raw.p_value;
            u.primary_endpoint_met = inferred_met;
            u.arms = raw.arms;
            if u.raw_notes.trim().is_empty() {
                u.raw_notes = raw.raw_notes;
            }
            u.updated_at = now;
            store.update_trial_readout(&u)?;
            existing[idx] = u;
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
    if score.is_some_and(|s| s > 5) {
        return Err(ApiError::BadRequest(format!(
            "{name} must be between 0 and 5"
        )));
    }
    Ok(score)
}

fn build_translational_resp(
    store: &Store,
    program: &DrugProgram,
    assessment: Option<TranslationalAssessment>,
) -> Result<ProgramTranslationalResponse, ApiError> {
    let target_summaries = load_program_target_summaries(store, program)?;
    let fda_labels = store.list_program_fda_labels(program.id)?;
    let summary =
        score_translational_assessment(assessment.as_ref(), &target_summaries, &fda_labels);
    Ok(ProgramTranslationalResponse {
        program_id: program.id,
        assessment,
        summary,
    })
}

pub(super) async fn get_program_translational<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<ProgramTranslationalResponse>, ApiError> {
    let store = state.lock_store()?;
    let program = require_row(
        store.get_drug_program(program_id)?,
        "drug program",
        program_id,
    )?;
    let assessment = store.get_translational_assessment(program_id)?;
    Ok(Json(build_translational_resp(
        &store, &program, assessment,
    )?))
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
    let program = require_row(
        store.get_drug_program(program_id)?,
        "drug program",
        program_id,
    )?;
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
    Ok(Json(build_translational_resp(
        &store,
        &program,
        Some(assessment),
    )?))
}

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
    require_row(
        store.get_drug_program(program_id)?,
        "drug program",
        program_id,
    )?;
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
    let program = require_row(
        store.get_drug_program(program_id)?,
        "drug program",
        program_id,
    )?;
    let now = Utc::now();
    let boxed_warning = opt_trimmed(req.boxed_warning.as_deref());
    let has_boxed_warning = req.has_boxed_warning || boxed_warning.is_some();
    let trim_vec = |v: Vec<String>| {
        v.into_iter()
            .filter_map(|s| opt_trimmed(Some(&s)))
            .collect()
    };

    let label = FdaDrugLabel {
        id: FdaLabelId::new(),
        program_id,
        asset_id: program.asset_id,
        set_id: req.set_id.trim().to_ascii_lowercase(),
        brand_name: req.brand_name.trim().to_string(),
        generic_name: req.generic_name.trim().to_string(),
        manufacturer: opt_trimmed(req.manufacturer.as_deref()),
        application_number: opt_trimmed(req.application_number.as_deref()),
        pharm_class: trim_vec(req.pharm_class),
        route: trim_vec(req.route),
        indications_and_usage: opt_trimmed(req.indications_and_usage.as_deref()),
        boxed_warning,
        has_boxed_warning,
        warnings_and_cautions: opt_trimmed(req.warnings_and_cautions.as_deref()),
        adverse_reactions_summary: opt_trimmed(req.adverse_reactions_summary.as_deref()),
        clinical_pharmacology: opt_trimmed(req.clinical_pharmacology.as_deref()),
        clinical_studies: opt_trimmed(req.clinical_studies.as_deref()),
        dosage_and_administration: opt_trimmed(req.dosage_and_administration.as_deref()),
        effective_time: opt_trimmed(req.effective_time.as_deref()),
        is_soc_benchmark: req.is_soc_benchmark,
        notes: req.notes.trim().to_string(),
        fetched_at: now,
        created_at: now,
        updated_at: now,
    };
    Ok((StatusCode::CREATED, Json(store.upsert_fda_label(&label)?)))
}

pub(super) async fn update_fda_label<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(label_id): Path<FdaLabelId>,
    Json(req): Json<UpdateFdaLabelRequest>,
) -> Result<Json<FdaDrugLabel>, ApiError> {
    let store = state.lock_store()?;
    let mut existing = require_row(store.get_fda_label(label_id)?, "FDA label", label_id)?;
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
    deleted_or_404(store.delete_fda_label(label_id)?, "FDA label", label_id)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request, StatusCode};
    use chrono::NaiveDate;
    use rust_decimal::dec;
    use serde_json::json;
    use tower::ServiceExt;

    use crate::app::server::test_support::{
        delete_json, get_json, patch_json, post_empty, post_json, put_json,
    };
    use crate::app::server::{AppState, ResearchServices, router};
    use crate::app::storage::Store;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::clinical_evidence::{
        CtGovResultReadout, OpenFdaSearchHit, ReadoutArmResult, ReadoutEndpointType,
    };
    use crate::ids::AssetId;
    use crate::market_data::MockProvider;
    use crate::research_data::MockResearchProvider;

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
        let app = router(
            AppState::new(store, MockProvider::new(), chrono::Duration::minutes(5))
                .with_research_services(services),
        );

        let (st, prog_val) = post_json(
            &app,
            &format!("/api/assets/{asset_id}/programs"),
            json!({
                "name": "EVID-101",
                "modality": "small_molecule",
                "mechanism_of_action": "Selective TYK2 inhibitor",
                "indication": "Rheumatoid Arthritis (Autoimmune)",
                "stage": "phase2",
                "is_lead": true,
                "peak_sales_usd": "2000000000",
                "probability_of_success": "30"
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let program_id = prog_val["id"].as_str().unwrap().to_string();

        let (st, trial_val) = post_json(
            &app,
            &format!("/api/assets/{asset_id}/trials"),
            json!({ "nct_id": "NCT05551234", "program_id": program_id, "brief_title": "Phase 2b RA Study", "phase": "PHASE2", "overall_status": "COMPLETED" }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let trial_id = trial_val["id"].as_str().unwrap().to_string();

        let (st, imp1) = post_empty(
            &app,
            &format!("/api/trials/{trial_id}/readouts/import-ctgov"),
        )
        .await;
        assert_eq!(
            (
                st,
                imp1["imported"].as_u64(),
                imp1["readouts"].as_array().unwrap().len()
            ),
            (StatusCode::OK, Some(1), 1)
        );
        assert_eq!(
            imp1["readouts"][0]["audit"]["statistical_verdict"],
            "Statistically Robust"
        );

        let (st, imp2) = post_empty(
            &app,
            &format!("/api/trials/{trial_id}/readouts/import-ctgov"),
        )
        .await;
        assert_eq!(
            (
                st,
                imp2["imported"].as_u64(),
                imp2["readouts"].as_array().unwrap().len()
            ),
            (StatusCode::OK, Some(0), 1)
        );

        let (st, man_r) = post_json(
            &app,
            &format!("/api/trials/{trial_id}/readouts"),
            json!({ "title": "Exploratory PR Update", "source": "press_release", "primary_endpoint_name": "DAS28-CRP", "endpoint_type": "continuous", "analysis_population": "post_hoc_subgroup", "p_value": "0.042", "p_value_is_nominal": true, "raw_notes": "Post-hoc subgroup showed nominal p=0.042." }),
        )
        .await;
        assert_eq!(
            (st, man_r["audit"]["statistical_verdict"].as_str()),
            (StatusCode::CREATED, Some("Nominal / Unadjusted"))
        );
        let man_id = man_r["id"].as_str().unwrap();
        assert_eq!(
            delete_json(&app, &format!("/api/readouts/{man_id}"))
                .await
                .0,
            StatusCode::NO_CONTENT
        );

        let (st, tr_val) = put_json(
            &app,
            &format!("/api/programs/{program_id}/translational"),
            json!({ "species_homology_score": 4, "species_homology_notes": "NHP cross-reactive", "pk_pd_engagement_score": 5, "pk_pd_engagement_notes": ">90% target coverage", "biomarker_bridge_score": 4, "biomarker_bridge_notes": "pSTAT4 validated", "human_genetics_score": 5, "human_genetics_notes": "Protective LoF variant", "safety_margin_score": 4, "safety_margin_notes": "15x NOAEL" }),
        )
        .await;
        assert_eq!(
            (
                st,
                tr_val["summary"]["grade"].as_str(),
                tr_val["summary"]["assessed_pillars"].as_u64()
            ),
            (StatusCode::OK, Some("A"), Some(5))
        );

        let (st, fda_hits) = get_json(&app, "/api/openfda/search?q=rinvoq").await;
        assert_eq!(
            (st, fda_hits["hits"].as_array().unwrap().len()),
            (StatusCode::OK, 1)
        );
        let hit = &fda_hits["hits"][0];

        let (st, pinned) = post_json(
            &app,
            &format!("/api/programs/{program_id}/fda-labels"),
            json!({ "set_id": hit["set_id"], "brand_name": hit["brand_name"], "generic_name": hit["generic_name"], "application_number": hit["application_number"], "pharm_class": hit["pharm_class"], "boxed_warning": hit["boxed_warning"], "has_boxed_warning": true, "is_soc_benchmark": true, "notes": "JAK class comparator" }),
        )
        .await;
        assert_eq!(
            (st, pinned["has_boxed_warning"].as_bool()),
            (StatusCode::CREATED, Some(true))
        );

        let (st, progs_resp) = get_json(&app, &format!("/api/assets/{asset_id}/programs")).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(progs_resp["programs"][0]["boxed_warning_count"], 1);
        assert_eq!(
            progs_resp["programs"][0]["translational_summary"]["grade"],
            "A"
        );
        let pv = &progs_resp["valuation"];
        assert!(pv["evidence_total_pipeline_value_usd"].as_str().is_some());
        let cal = &pv["programs"][0]["pos_calibration"];
        assert_eq!(
            (
                cal["therapeutic_area"].as_str(),
                cal["base_rate_pct"].as_str()
            ),
            (Some("immunology"), Some("24.0"))
        );
        assert!(cal["adjustments"].as_array().unwrap().len() >= 2);

        let (st, matrix) = get_json(&app, "/api/research/matrix").await;
        assert_eq!(st, StatusCode::OK);
        let row = &matrix.as_array().unwrap()[0];
        assert_eq!(
            (
                row["lead_translational_grade"].as_str(),
                row["readout_count"].as_u64(),
                row["fda_boxed_warning_count"].as_u64()
            ),
            (Some("A"), Some(1), Some(1))
        );
        assert!(row["lead_evidence_pos_pct"].as_str().is_some());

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
            to_bytes(resp.into_body(), 1024 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        for needle in [
            "Evidence PoS",
            "## Clinical Readouts & Statistical Audit",
            "## Translational Fidelity Matrix",
            "## FDA Class Safety & Standard of Care Labels",
            "RINVOQ",
        ] {
            assert!(md.contains(needle));
        }
    }

    async fn setup_app() -> (axum::Router, AssetId, String, String) {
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
        let app = router(AppState::new(
            store,
            MockProvider::new(),
            chrono::Duration::minutes(5),
        ));
        let (st, prog_val) = post_json(
            &app,
            &format!("/api/assets/{asset_id}/programs"),
            json!({ "name": "EVID-101", "modality": "small_molecule", "indication": "Rheumatoid Arthritis", "stage": "phase2" }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let prog_a = prog_val["id"].as_str().unwrap().to_string();
        let (st, trial_val) = post_json(
            &app,
            &format!("/api/assets/{asset_id}/trials"),
            json!({ "nct_id": "NCT05559999", "program_id": prog_a, "brief_title": "Phase 2b Study", "phase": "PHASE2", "overall_status": "COMPLETED" }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let trial_id = trial_val["id"].as_str().unwrap().to_string();
        (app, asset_id, prog_a, trial_id)
    }

    #[tokio::test]
    async fn patch_readout_preserves_fields_validates_bounds_and_syncs_trial_reassign() {
        let (app, asset_id, prog_a, trial_id) = setup_app().await;
        let (st, prog_b_json) = post_json(
            &app,
            &format!("/api/assets/{asset_id}/programs"),
            json!({ "name": "BTEC-202", "modality": "antibody", "indication": "Rheumatoid Arthritis", "stage": "phase2" }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let prog_b = prog_b_json["id"].as_str().unwrap().to_string();

        assert_eq!(
            post_json(
                &app,
                &format!("/api/trials/{trial_id}/readouts"),
                json!({ "title": "Bad URL", "source_url": "javascript:alert(1)" })
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            post_json(
                &app,
                &format!("/api/trials/{trial_id}/readouts"),
                json!({ "title": "Negative p", "p_value": "-0.05" })
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );

        let (st_create, created) = post_json(
            &app,
            &format!("/api/trials/{trial_id}/readouts"),
            json!({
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
            }),
        )
        .await;
        assert_eq!(st_create, StatusCode::CREATED);
        let readout_id = created["id"].as_str().unwrap();

        let (st_patch, patched) = patch_json(
            &app,
            &format!("/api/readouts/{readout_id}"),
            json!({ "title": "Renamed Title" }),
        )
        .await;
        assert_eq!(
            (
                st_patch,
                patched["title"].as_str(),
                patched["p_value"].as_str(),
                patched["readout_date"].as_str(),
                patched["source_url"].as_str(),
                patched["arms"].as_array().unwrap().len()
            ),
            (
                StatusCode::OK,
                Some("Renamed Title"),
                Some("0.002"),
                Some("2026-03-01"),
                Some("https://example.com/pr"),
                2
            )
        );

        assert_eq!(
            patch_json(
                &app,
                &format!("/api/trials/{trial_id}"),
                json!({ "program_id": prog_b })
            )
            .await
            .0,
            StatusCode::OK
        );
        let (st_progs, progs_res) =
            get_json(&app, &format!("/api/assets/{asset_id}/programs")).await;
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
                .any(|a| a["source"] == "readout_audit")
        );
        assert!(
            val_b["pos_calibration"]["adjustments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["source"] == "readout_audit")
        );

        let (st1, pin1) = post_json(&app, &format!("/api/programs/{prog_a}/fda-labels"), json!({ "set_id": "SET-MIXED-CASE", "brand_name": "RINVOQ", "generic_name": "UPADACITINIB", "is_soc_benchmark": true, "notes": "Key SoC" })).await;
        assert_eq!(
            (st1, pin1["is_soc_benchmark"].as_bool()),
            (StatusCode::CREATED, Some(true))
        );
        let (st2, pin2) = post_json(&app, &format!("/api/programs/{prog_a}/fda-labels"), json!({ "set_id": "set-mixed-case", "brand_name": "RINVOQ", "generic_name": "UPADACITINIB", "is_soc_benchmark": false })).await;
        assert_eq!(
            (
                st2,
                pin2["id"].as_str(),
                pin2["is_soc_benchmark"].as_bool(),
                pin2["notes"].as_str()
            ),
            (
                StatusCode::CREATED,
                pin1["id"].as_str(),
                Some(true),
                Some("Key SoC")
            )
        );
    }
}
