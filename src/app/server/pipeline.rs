//! Axum REST handlers for Phase 6C: Drug Pipeline (rNPV-lite), ClinicalTrials.gov
//! discovery & NCT sync, and exact/fuzzy Catalysts.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};

use super::clinical_evidence::assemble_asset_program_evidence;
use super::{ApiError, AppState};
use crate::app::poller::{
    dispatch_instant_alerts, load_class_read_through_peers, resolve_asset_scope,
};
use crate::app::storage::{CatalystFilter, StorageError, Store};
use crate::domain::alerts::NewResearchAlert;
use crate::domain::asset::Asset;
use crate::domain::clinical_evidence::{TherapeuticArea, TranslationalScoreSummary};
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, ClinicalTrialSearchHit,
    DatePrecision, DrugModality, DrugProgram, EndpointHardness, LandscapeQuery,
    PipelineValuationSummary, ProgramLandscapeResponse, ProgramStage, TrialDiff,
    TrialProtocolDetails, TrialRevision, TrialRigorScore, normalize_nct_id, resolve_catalyst_date,
};
use crate::domain::target_biology::ProgramTargetBadge;
use crate::engine::alerts::{
    evaluate_class_read_through_catalyst_alerts, evaluate_class_read_through_trial_alerts,
    evaluate_trial_shift_alert, policy_map,
};
use crate::engine::research::{
    compute_enterprise_value_usd, compute_pipeline_valuation_with_evidence,
    resolve_pro_forma_market_cap,
};
use crate::engine::trial_analysis::{apply_trial_hit, score_trial_design, summarize_landscape};
use crate::ids::{AssetId, CatalystId, ClinicalTrialId, DrugProgramId};
use crate::market_data::{FxRates, MarketDataProvider};

// ---- Shared Cached-FX Helper (Zero Network I/O) ----

/// Loads any cached FX pairs involving USD from SQLite so EV / rNPV-lite comparisons
/// stay aligned across currencies (including non-core reporting currencies like DKK,
/// SEK, CAD, AUD, HKD) without triggering network requests.
pub(crate) fn load_cached_usd_fx_rates(store: &Store) -> Result<FxRates, StorageError> {
    let mut fx = FxRates::new();
    let mut codes: HashSet<String> = ["EUR", "GBP", "CHF", "JPY"]
        .into_iter()
        .map(String::from)
        .collect();
    for fin in store.list_biotech_financials()? {
        let code = fin.reporting_currency.trim().to_ascii_uppercase();
        if code.len() == 3 && code != "USD" {
            codes.insert(code);
        }
    }
    for code in codes {
        let direct = FxRates::yahoo_symbol_code(&code, "USD");
        if let Some(cached) = store.get_cached_price(&direct)? {
            fx.insert_code(&code, "USD", cached.price);
            continue;
        }
        let inverse = FxRates::yahoo_symbol_code("USD", &code);
        if let Some(cached) = store.get_cached_price(&inverse)? {
            fx.insert_code("USD", &code, cached.price);
        }
    }
    Ok(fx)
}

pub(super) fn compute_cached_asset_ev_usd(
    store: &Store,
    asset: &Asset,
    fx: &FxRates,
    today: NaiveDate,
) -> Result<Option<Decimal>, StorageError> {
    let sym = asset.market_symbol();
    let quote = store.get_cached_quote(sym)?;
    let fundamentals = store.get_cached_fundamentals(sym)?;
    let market_cap = fundamentals.and_then(|f| f.market_cap).map(Decimal::from);
    let financials = store.get_biotech_financials(asset.id())?;
    let runway = super::filings::compute_asset_runway_from_store(
        store,
        asset.id(),
        &asset.currency().to_string(),
        financials.as_ref(),
        today,
    )?;
    let (effective_mcap, _) =
        resolve_pro_forma_market_cap(market_cap, quote.as_ref().map(|q| q.price), runway.as_ref());
    Ok(compute_enterprise_value_usd(
        effective_mcap,
        asset.currency(),
        runway.as_ref().and_then(|r| r.total_cash),
        runway.as_ref().and_then(|r| r.total_debt),
        runway
            .as_ref()
            .map(|r| r.reporting_currency.as_str())
            .or_else(|| financials.as_ref().map(|f| f.reporting_currency.as_str())),
        fx,
    ))
}

// ---- Drug Programs ----

#[derive(Serialize)]
pub(super) struct DrugProgramView {
    #[serde(flatten)]
    program: DrugProgram,
    targets: Vec<ProgramTargetBadge>,
    translational_summary: Option<TranslationalScoreSummary>,
    fda_label_count: usize,
    boxed_warning_count: usize,
}

#[derive(Serialize)]
pub(super) struct AssetProgramsResponse {
    asset_id: AssetId,
    programs: Vec<DrugProgramView>,
    valuation: PipelineValuationSummary,
}

#[derive(Deserialize)]
pub(super) struct CreateProgramRequest {
    name: String,
    #[serde(default)]
    modality: DrugModality,
    #[serde(default)]
    mechanism_of_action: String,
    #[serde(default)]
    indication: String,
    #[serde(default)]
    therapeutic_area: Option<TherapeuticArea>,
    #[serde(default)]
    stage: ProgramStage,
    #[serde(default)]
    is_lead: bool,
    #[serde(default)]
    partner_name: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    peak_sales_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    probability_of_success: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    ownership_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    peak_sales_multiple: Option<Decimal>,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    position: Option<i64>,
}

/// Deserializes an explicit JSON `null` as `Some(None)` and a present value as `Some(Some(v))`,
/// while `#[serde(default)]` handles an omitted key as `None` (no change).
pub(super) fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
pub(super) struct UpdateProgramRequest {
    name: Option<String>,
    modality: Option<DrugModality>,
    mechanism_of_action: Option<String>,
    indication: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    therapeutic_area: Option<Option<TherapeuticArea>>,
    stage: Option<ProgramStage>,
    is_lead: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    partner_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    peak_sales_usd: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    probability_of_success: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    ownership_pct: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    peak_sales_multiple: Option<Option<String>>,
    notes: Option<String>,
    position: Option<i64>,
}

fn validate_program_inputs(
    name: &str,
    peak_sales_usd: Option<Decimal>,
    pos: Option<Decimal>,
    ownership_pct: Option<Decimal>,
    multiple: Option<Decimal>,
) -> Result<(), ApiError> {
    if name.trim().is_empty() {
        return Err(ApiError::BadRequest("program name cannot be empty".into()));
    }
    if let Some(v) = peak_sales_usd
        && v < Decimal::ZERO
    {
        return Err(ApiError::BadRequest(
            "peak_sales_usd cannot be negative".into(),
        ));
    }
    if let Some(v) = pos
        && !(Decimal::ZERO..=dec!(100)).contains(&v)
    {
        return Err(ApiError::BadRequest(
            "probability_of_success must be between 0 and 100".into(),
        ));
    }
    if let Some(v) = ownership_pct
        && !(Decimal::ZERO..=dec!(100)).contains(&v)
    {
        return Err(ApiError::BadRequest(
            "ownership_pct must be between 0 and 100".into(),
        ));
    }
    if let Some(v) = multiple
        && v < Decimal::ZERO
    {
        return Err(ApiError::BadRequest(
            "peak_sales_multiple cannot be negative".into(),
        ));
    }
    Ok(())
}

fn parse_patch_decimal(
    field: Option<Option<String>>,
    name: &str,
) -> Result<Option<Option<Decimal>>, ApiError> {
    match field {
        None => Ok(None),
        Some(None) => Ok(Some(None)),
        Some(Some(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(Some(None))
            } else {
                let d = Decimal::from_str(trimmed).map_err(|_| {
                    ApiError::BadRequest(format!("invalid decimal for {name}: '{raw}'"))
                })?;
                Ok(Some(Some(d)))
            }
        }
    }
}

pub(super) async fn list_programs<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<AssetProgramsResponse>, ApiError> {
    let today = Utc::now().date_naive();
    let store = state.lock_store()?;
    let asset = store
        .get_asset(asset_id)?
        .ok_or_else(|| ApiError::NotFound(format!("asset {asset_id} not found")))?;
    let programs = store.list_drug_programs(asset_id)?;
    let mut evidence = assemble_asset_program_evidence(&store, asset_id, &programs)?;
    let fx = load_cached_usd_fx_rates(&store)?;
    let ev_usd = compute_cached_asset_ev_usd(&store, &asset, &fx, today)?;
    let valuation =
        compute_pipeline_valuation_with_evidence(&programs, ev_usd, &evidence.calibrations);

    let views = programs
        .into_iter()
        .map(|program| {
            let targets = evidence
                .program_target_badges
                .remove(&program.id)
                .unwrap_or_default();
            let translational_summary = evidence.translational_summaries.remove(&program.id);
            let fda_labels = evidence
                .fda_labels_by_program
                .get(&program.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let fda_label_count = fda_labels.len();
            let boxed_warning_count = fda_labels.iter().filter(|l| l.has_boxed_warning).count();
            DrugProgramView {
                program,
                targets,
                translational_summary,
                fda_label_count,
                boxed_warning_count,
            }
        })
        .collect();

    Ok(Json(AssetProgramsResponse {
        asset_id,
        programs: views,
        valuation,
    }))
}

pub(super) async fn create_program<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<CreateProgramRequest>,
) -> Result<(StatusCode, Json<DrugProgram>), ApiError> {
    validate_program_inputs(
        &req.name,
        req.peak_sales_usd,
        req.probability_of_success,
        req.ownership_pct,
        req.peak_sales_multiple,
    )?;

    let store = state.lock_store()?;
    if store.get_asset(asset_id)?.is_none() {
        return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
    }

    let existing_count = store.list_drug_programs(asset_id)?.len() as i64;
    let now = Utc::now();
    let program = DrugProgram {
        id: DrugProgramId::new(),
        asset_id,
        name: req.name.trim().to_string(),
        modality: req.modality,
        mechanism_of_action: req.mechanism_of_action.trim().to_string(),
        indication: req.indication.trim().to_string(),
        therapeutic_area: req.therapeutic_area,
        stage: req.stage,
        is_lead: req.is_lead,
        partner_name: req
            .partner_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        peak_sales_usd: req.peak_sales_usd,
        probability_of_success: req.probability_of_success,
        ownership_pct: req.ownership_pct,
        peak_sales_multiple: req.peak_sales_multiple,
        source: "manual".into(),
        external_id: None,
        notes: req.notes.trim().to_string(),
        position: req.position.unwrap_or(existing_count),
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&program)?;
    Ok((StatusCode::CREATED, Json(program)))
}

pub(super) async fn update_program<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(req): Json<UpdateProgramRequest>,
) -> Result<Json<DrugProgram>, ApiError> {
    let peak_patch = parse_patch_decimal(req.peak_sales_usd, "peak_sales_usd")?;
    let pos_patch = parse_patch_decimal(req.probability_of_success, "probability_of_success")?;
    let own_patch = parse_patch_decimal(req.ownership_pct, "ownership_pct")?;
    let mult_patch = parse_patch_decimal(req.peak_sales_multiple, "peak_sales_multiple")?;

    let store = state.lock_store()?;
    let mut program = store
        .get_drug_program(program_id)?
        .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;

    if let Some(name) = req.name {
        program.name = name.trim().to_string();
    }
    if let Some(modality) = req.modality {
        program.modality = modality;
    }
    if let Some(moa) = req.mechanism_of_action {
        program.mechanism_of_action = moa.trim().to_string();
    }
    if let Some(indication) = req.indication {
        program.indication = indication.trim().to_string();
    }
    if let Some(ta_opt) = req.therapeutic_area {
        program.therapeutic_area = ta_opt;
    }
    if let Some(stage) = req.stage {
        program.stage = stage;
    }
    if let Some(is_lead) = req.is_lead {
        program.is_lead = is_lead;
    }
    if let Some(partner_opt) = req.partner_name {
        program.partner_name = partner_opt
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    if let Some(v) = peak_patch {
        program.peak_sales_usd = v;
    }
    if let Some(v) = pos_patch {
        program.probability_of_success = v;
    }
    if let Some(v) = own_patch {
        program.ownership_pct = v;
    }
    if let Some(v) = mult_patch {
        program.peak_sales_multiple = v;
    }
    if let Some(notes) = req.notes {
        program.notes = notes.trim().to_string();
    }
    if let Some(pos) = req.position {
        program.position = pos;
    }

    validate_program_inputs(
        &program.name,
        program.peak_sales_usd,
        program.probability_of_success,
        program.ownership_pct,
        program.peak_sales_multiple,
    )?;

    program.updated_at = Utc::now();
    store.update_drug_program(&program)?;
    Ok(Json(program))
}

pub(super) async fn delete_program<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    let deleted = store.delete_drug_program(program_id)?;
    if !deleted {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- ClinicalTrials.gov Search & Tracked Trials ----

#[derive(Deserialize)]
pub(super) struct ClinicalTrialsSearchQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    sponsor: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

pub(super) async fn search_clinical_trials<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(query): Query<ClinicalTrialsSearchQuery>,
) -> Result<Json<Vec<ClinicalTrialSearchHit>>, ApiError> {
    let q = query.q.as_deref().unwrap_or("").trim();
    let sponsor = query
        .sponsor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if q.is_empty() && sponsor.is_none() {
        return Err(ApiError::BadRequest(
            "provide `q` or `sponsor` query parameter to search ClinicalTrials.gov".into(),
        ));
    }
    let limit = query.limit.unwrap_or(20).clamp(1, 50);
    let hits = state
        .research
        .clinical_trials
        .search_studies(q, sponsor, limit)
        .await?;
    Ok(Json(hits))
}

#[derive(Serialize)]
pub(super) struct ClinicalTrialView {
    #[serde(flatten)]
    trial: ClinicalTrial,
    rigor: Option<TrialRigorScore>,
    revision_count: usize,
    readout_count: usize,
}

fn to_trial_view(
    trial: ClinicalTrial,
    revision_count: usize,
    readout_count: usize,
) -> ClinicalTrialView {
    let rigor = score_trial_design(&trial);
    ClinicalTrialView {
        trial,
        rigor,
        revision_count,
        readout_count,
    }
}

pub(super) async fn list_trials<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<Vec<ClinicalTrialView>>, ApiError> {
    let store = state.lock_store()?;
    if store.get_asset(asset_id)?.is_none() {
        return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
    }
    let trials = store.list_clinical_trials(asset_id)?;
    let rev_counts = store.count_trial_revisions_by_asset(asset_id)?;
    let readout_counts = store.count_trial_readouts_by_asset(asset_id)?;
    let views = trials
        .into_iter()
        .map(|t| {
            let cnt = rev_counts.get(&t.id).copied().unwrap_or(0);
            let r_cnt = readout_counts.get(&t.id).copied().unwrap_or(0);
            to_trial_view(t, cnt, r_cnt)
        })
        .collect();
    Ok(Json(views))
}

#[derive(Deserialize)]
pub(super) struct TrackTrialRequest {
    nct_id: String,
    #[serde(default)]
    program_id: Option<DrugProgramId>,
    #[serde(default)]
    brief_title: Option<String>,
    #[serde(default)]
    phase: Option<String>,
    #[serde(default)]
    overall_status: Option<String>,
    #[serde(default)]
    conditions: Option<Vec<String>>,
    #[serde(default)]
    interventions: Option<Vec<String>>,
    #[serde(default)]
    enrollment: Option<i64>,
    #[serde(default)]
    primary_completion_date: Option<NaiveDate>,
    #[serde(default)]
    primary_completion_precision: Option<DatePrecision>,
    #[serde(default)]
    completion_date: Option<NaiveDate>,
    #[serde(default)]
    protocol: Option<TrialProtocolDetails>,
    #[serde(default)]
    notes: String,
}

#[derive(Deserialize)]
pub(super) struct UpdateTrialRequest {
    #[serde(default, deserialize_with = "deserialize_double_option")]
    program_id: Option<Option<DrugProgramId>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    endpoint_hardness_override: Option<Option<EndpointHardness>>,
    notes: Option<String>,
}

pub(super) async fn track_trial<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<TrackTrialRequest>,
) -> Result<(StatusCode, Json<ClinicalTrialView>), ApiError> {
    let nct_id = normalize_nct_id(&req.nct_id).map_err(ApiError::BadRequest)?;
    if req.enrollment.is_some_and(|e| e < 0) {
        return Err(ApiError::BadRequest("enrollment cannot be negative".into()));
    }

    // Validate asset, optional program ownership, and duplicate NCT before any HTTP call.
    {
        let store = state.lock_store()?;
        if store.get_asset(asset_id)?.is_none() {
            return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
        }
        if let Some(pid) = req.program_id {
            let prog = store
                .get_drug_program(pid)?
                .ok_or_else(|| ApiError::NotFound(format!("drug program {pid} not found")))?;
            if prog.asset_id != asset_id {
                return Err(ApiError::BadRequest(
                    "program_id does not belong to this asset".into(),
                ));
            }
        }
        if store
            .get_clinical_trial_by_nct(asset_id, &nct_id)?
            .is_some()
        {
            return Err(ApiError::Conflict(format!(
                "trial {nct_id} is already tracked for this asset"
            )));
        }
    }

    // If caller supplied only an NCT ID (without metadata from search modal), fetch from provider.
    let needs_fetch = req
        .brief_title
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty();

    let fetched = if needs_fetch {
        Some(state.research.clinical_trials.fetch_study(&nct_id).await?)
    } else {
        None
    };

    let now = Utc::now();
    let provider_key = state.research.clinical_trials.provider_key().to_string();
    let trial = if let Some(hit) = fetched {
        ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id,
            program_id: req.program_id,
            nct_id: hit.nct_id.clone(),
            brief_title: hit.brief_title,
            phase: hit.phase,
            overall_status: hit.overall_status,
            conditions: hit.conditions,
            interventions: hit.interventions,
            enrollment: hit.enrollment,
            primary_completion_date: hit.primary_completion_date,
            primary_completion_precision: hit.primary_completion_precision,
            completion_date: hit.completion_date,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: hit.protocol,
            endpoint_hardness_override: None,
            source: provider_key,
            external_id: Some(hit.nct_id),
            last_synced_at: Some(now),
            notes: req.notes.trim().to_string(),
            created_at: now,
            updated_at: now,
        }
    } else {
        ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id,
            program_id: req.program_id,
            nct_id: nct_id.clone(),
            brief_title: req.brief_title.unwrap_or_default().trim().to_string(),
            phase: req.phase.unwrap_or_default().trim().to_string(),
            overall_status: req.overall_status.unwrap_or_default().trim().to_string(),
            conditions: req.conditions.unwrap_or_default(),
            interventions: req.interventions.unwrap_or_default(),
            enrollment: req.enrollment,
            primary_completion_date: req.primary_completion_date,
            primary_completion_precision: req.primary_completion_precision,
            completion_date: req.completion_date,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: req.protocol,
            endpoint_hardness_override: None,
            source: provider_key,
            external_id: Some(nct_id),
            last_synced_at: None,
            notes: req.notes.trim().to_string(),
            created_at: now,
            updated_at: now,
        }
    };

    let store = state.lock_store()?;
    store.create_clinical_trial(&trial)?;
    Ok((StatusCode::CREATED, Json(to_trial_view(trial, 0, 0))))
}

pub(super) async fn update_trial<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
    Json(req): Json<UpdateTrialRequest>,
) -> Result<Json<ClinicalTrialView>, ApiError> {
    let store = state.lock_store()?;
    let mut trial = store
        .get_clinical_trial(trial_id)?
        .ok_or_else(|| ApiError::NotFound(format!("clinical trial {trial_id} not found")))?;

    if let Some(pid_opt) = req.program_id {
        if let Some(pid) = pid_opt {
            let prog = store
                .get_drug_program(pid)?
                .ok_or_else(|| ApiError::NotFound(format!("drug program {pid} not found")))?;
            if prog.asset_id != trial.asset_id {
                return Err(ApiError::BadRequest(
                    "program_id does not belong to this asset".into(),
                ));
            }
        }
        trial.program_id = pid_opt;
    }
    if let Some(eh_opt) = req.endpoint_hardness_override {
        trial.endpoint_hardness_override = eh_opt;
    }
    if let Some(notes) = req.notes {
        trial.notes = notes.trim().to_string();
    }
    trial.updated_at = Utc::now();
    store.update_clinical_trial(&trial)?;
    let rev_count = store
        .count_trial_revisions_by_asset(trial.asset_id)?
        .get(&trial.id)
        .copied()
        .unwrap_or(0);
    let readout_count = store
        .count_trial_readouts_by_asset(trial.asset_id)?
        .get(&trial.id)
        .copied()
        .unwrap_or(0);
    Ok(Json(to_trial_view(trial, rev_count, readout_count)))
}

#[derive(Deserialize)]
pub(super) struct RevisionsQuery {
    limit: Option<usize>,
}

pub(super) async fn list_trial_revisions<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
    Query(params): Query<RevisionsQuery>,
) -> Result<Json<Vec<TrialRevision>>, ApiError> {
    let store = state.lock_store()?;
    if store.get_clinical_trial(trial_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "clinical trial {trial_id} not found"
        )));
    }
    let revisions = store.list_trial_revisions(trial_id, params.limit.unwrap_or(50))?;
    Ok(Json(revisions))
}

#[derive(Deserialize)]
pub(super) struct LandscapeQueryParams {
    condition: Option<String>,
    terms: Option<String>,
    statuses: Option<String>,
    phases: Option<String>,
    limit: Option<usize>,
}

fn split_csv(raw: Option<String>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn validate_landscape_statuses(raw: Vec<String>) -> Result<Vec<String>, ApiError> {
    const VALID_STATUSES: &[&str] = &[
        "ACTIVE_NOT_RECRUITING",
        "COMPLETED",
        "ENROLLING_BY_INVITATION",
        "NOT_YET_RECRUITING",
        "RECRUITING",
        "SUSPENDED",
        "TERMINATED",
        "WITHDRAWN",
        "AVAILABLE",
        "NO_LONGER_AVAILABLE",
        "TEMPORARILY_NOT_AVAILABLE",
        "APPROVED_FOR_MARKETING",
        "WITHHELD",
        "UNKNOWN",
    ];
    let mut out = Vec::with_capacity(raw.len());
    for s in raw {
        let upper = s.trim().to_ascii_uppercase();
        if !VALID_STATUSES.contains(&upper.as_str()) {
            return Err(ApiError::BadRequest(format!(
                "invalid clinical trial status filter '{s}'"
            )));
        }
        out.push(upper);
    }
    Ok(out)
}

fn validate_landscape_phases(raw: Vec<String>) -> Result<Vec<String>, ApiError> {
    let mut out = Vec::with_capacity(raw.len());
    for p in raw {
        let canonical = match p.trim().to_ascii_uppercase().as_str() {
            "EARLY_PHASE1" | "EARLY_PHASE_1" | "EARLY PHASE 1" => "EARLY_PHASE1",
            "PHASE1" | "PHASE 1" | "1" => "PHASE1",
            "PHASE2" | "PHASE 2" | "2" => "PHASE2",
            "PHASE3" | "PHASE 3" | "3" => "PHASE3",
            "PHASE4" | "PHASE 4" | "4" => "PHASE4",
            "NA" | "N/A" => "NA",
            _ => {
                return Err(ApiError::BadRequest(format!(
                    "invalid clinical trial phase filter '{p}'"
                )));
            }
        };
        out.push(canonical.to_string());
    }
    Ok(out)
}

pub(super) async fn search_clinical_landscape<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(params): Query<LandscapeQueryParams>,
) -> Result<Json<ProgramLandscapeResponse>, ApiError> {
    let query = LandscapeQuery {
        condition: params.condition.unwrap_or_default().trim().to_string(),
        terms: params.terms.unwrap_or_default().trim().to_string(),
        statuses: validate_landscape_statuses(split_csv(params.statuses))?,
        phases: validate_landscape_phases(split_csv(params.phases))?,
        limit: params.limit.unwrap_or(40).clamp(1, 50),
    };
    if query.condition.is_empty() && query.terms.is_empty() {
        return Err(ApiError::BadRequest(
            "provide at least 'condition' or 'terms' for landscape search".into(),
        ));
    }
    let hits = state
        .research
        .clinical_trials
        .search_landscape(&query)
        .await?;
    Ok(Json(summarize_landscape(query, hits)))
}

pub(super) async fn get_program_landscape<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Query(params): Query<LandscapeQueryParams>,
) -> Result<Json<ProgramLandscapeResponse>, ApiError> {
    let (program, linked_target_symbols) = {
        let store = state.lock_store()?;
        let prog = store
            .get_drug_program(program_id)?
            .ok_or_else(|| ApiError::NotFound(format!("drug program {program_id} not found")))?;
        let symbols: Vec<String> = store
            .list_targets_for_program(program_id)?
            .into_iter()
            .map(|b| b.hgnc_symbol)
            .filter(|s| !s.trim().is_empty())
            .collect();
        (prog, symbols)
    };

    let condition = match params.condition {
        Some(c) => c.trim().to_string(),
        None => program.indication.trim().to_string(),
    };
    let terms = match params.terms {
        Some(t) => t.trim().to_string(),
        None if !linked_target_symbols.is_empty() => linked_target_symbols.join(" OR "),
        None => program.mechanism_of_action.trim().to_string(),
    };

    if condition.is_empty() && terms.is_empty() {
        return Err(ApiError::BadRequest(
            "program has no indication or mechanism of action; pass ?condition= or ?terms=".into(),
        ));
    }

    let query = LandscapeQuery {
        condition,
        terms,
        statuses: validate_landscape_statuses(split_csv(params.statuses))?,
        phases: validate_landscape_phases(split_csv(params.phases))?,
        limit: params.limit.unwrap_or(40).clamp(1, 50),
    };
    let hits = state
        .research
        .clinical_trials
        .search_landscape(&query)
        .await?;
    Ok(Json(summarize_landscape(query, hits)))
}

pub(super) async fn delete_trial<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    let deleted = store.delete_clinical_trial(trial_id)?;
    if !deleted {
        return Err(ApiError::NotFound(format!(
            "clinical trial {trial_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub(super) struct TrialsSyncResponse {
    asset_id: AssetId,
    synced: usize,
    changed: usize,
    errors: Vec<String>,
    diffs: Vec<TrialDiff>,
    trials: Vec<ClinicalTrialView>,
}

pub(super) async fn sync_trials<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<TrialsSyncResponse>, ApiError> {
    let _guard = state.try_begin_sync(asset_id, crate::app::poller::SYNC_KIND_TRIALS)?;

    let existing_trials = {
        let store = state.lock_store()?;
        if store.get_asset(asset_id)?.is_none() {
            return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
        }
        store.list_clinical_trials(asset_id)?
    };

    if existing_trials.is_empty() {
        return Ok(Json(TrialsSyncResponse {
            asset_id,
            synced: 0,
            changed: 0,
            errors: Vec::new(),
            diffs: Vec::new(),
            trials: Vec::new(),
        }));
    }

    let now = Utc::now();
    let mut updated_trials = Vec::new();
    let mut revisions = Vec::new();
    let mut diffs = Vec::new();
    let mut errors = Vec::new();

    for trial in existing_trials {
        match state
            .research
            .clinical_trials
            .fetch_study(&trial.nct_id)
            .await
        {
            Ok(hit) => {
                let (next, diff, rev) = apply_trial_hit(&trial, &hit, now);
                if diff.has_changes() {
                    diffs.push(diff);
                }
                if let Some(r) = rev {
                    revisions.push(r);
                }
                updated_trials.push(next);
            }
            Err(e) => {
                errors.push(format!("{}: {e}", trial.nct_id));
            }
        }
    }

    let (updated_ids, trial_views, new_alerts, enabled_channels) = {
        let store = state.lock_store()?;
        let updated_ids = if !updated_trials.is_empty() {
            store.update_clinical_trials_batch(&updated_trials)?
        } else {
            HashSet::new()
        };
        let persisted_revs: Vec<TrialRevision> = revisions
            .into_iter()
            .filter(|r| updated_ids.contains(&r.trial_id))
            .collect();
        if !persisted_revs.is_empty() {
            store.insert_trial_revisions(&persisted_revs)?;
        }

        let trials = store.list_clinical_trials(asset_id)?;
        let rev_counts = store.count_trial_revisions_by_asset(asset_id)?;

        // Emit TrialShift alerts for changed trials on Held/Watchlist assets, plus
        // ClassReadThrough alerts for Held/Watchlist peers sharing a target with any halted trial.
        let mut new_alerts = Vec::new();
        let mut channels = Vec::new();
        if !diffs.is_empty()
            && let Some(asset) = store.get_asset(asset_id)?
        {
            let policies = policy_map(&store.list_alert_policies()?);
            let trials_by_id: HashMap<_, _> = trials.iter().map(|t| (t.id, t)).collect();
            let mut cands: Vec<NewResearchAlert> = Vec::new();

            if let Some(scope) = resolve_asset_scope(&store, asset_id)? {
                for d in diffs.iter().filter(|d| updated_ids.contains(&d.trial_id)) {
                    if let Some(t) = trials_by_id.get(&d.trial_id)
                        && let Some(alert) =
                            evaluate_trial_shift_alert(&asset, scope, t, d, &policies, now)
                    {
                        cands.push(alert);
                    }
                }
            }

            for d in diffs
                .iter()
                .filter(|d| d.status_changed && updated_ids.contains(&d.trial_id))
            {
                let Some(t) = trials_by_id.get(&d.trial_id) else {
                    continue;
                };
                let Some(pid) = t.program_id else {
                    continue;
                };
                let peers = load_class_read_through_peers(&store, pid)?;
                if peers.is_empty() {
                    continue;
                }
                let prog_name = store.get_drug_program(pid)?.map(|p| p.name);
                cands.extend(evaluate_class_read_through_trial_alerts(
                    &asset,
                    prog_name.as_deref(),
                    t,
                    d.old_status.as_deref(),
                    &peers,
                    &policies,
                    now,
                ));
            }

            if !cands.is_empty() {
                new_alerts = store.insert_alerts_deduped(&cands)?;
                if !new_alerts.is_empty() {
                    channels = store
                        .list_notification_channels()?
                        .into_iter()
                        .filter(|c| c.enabled)
                        .collect();
                }
            }
        }
        let readout_counts = store.count_trial_readouts_by_asset(asset_id)?;
        let views = trials
            .into_iter()
            .map(|t| {
                let cnt = rev_counts.get(&t.id).copied().unwrap_or(0);
                let r_cnt = readout_counts.get(&t.id).copied().unwrap_or(0);
                to_trial_view(t, cnt, r_cnt)
            })
            .collect();
        (updated_ids, views, new_alerts, channels)
    };

    if !new_alerts.is_empty() && !enabled_channels.is_empty() {
        let _ = dispatch_instant_alerts(
            state.store_arc(),
            state.notifier(),
            &new_alerts,
            &enabled_channels,
        )
        .await;
    }

    diffs.retain(|d| updated_ids.contains(&d.trial_id));
    let synced = updated_ids.len();
    let changed = diffs.len();

    Ok(Json(TrialsSyncResponse {
        asset_id,
        synced,
        changed,
        errors,
        diffs,
        trials: trial_views,
    }))
}

// ---- Catalysts ----

#[derive(Serialize)]
pub(super) struct CatalystView {
    #[serde(flatten)]
    catalyst: Catalyst,
    program_name: Option<String>,
    trial_nct_id: Option<String>,
    days_until: i64,
}

#[derive(Serialize)]
pub(super) struct CrossPortfolioCatalystRow {
    catalyst: Catalyst,
    asset: Asset,
    is_held: bool,
    is_watchlisted: bool,
    program_name: Option<String>,
    trial_nct_id: Option<String>,
    days_until: i64,
}

#[derive(Deserialize)]
pub(super) struct ListCatalystsQuery {
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    catalyst_type: Option<String>,
    #[serde(default)]
    impact: Option<String>,
    #[serde(default)]
    outcome: Option<String>,
    #[serde(default)]
    from: Option<NaiveDate>,
    #[serde(default)]
    to: Option<NaiveDate>,
    #[serde(default)]
    days: Option<i64>,
}

#[derive(Deserialize)]
pub(super) struct CreateCatalystRequest {
    title: String,
    #[serde(default)]
    catalyst_type: CatalystType,
    #[serde(default)]
    date_precision: DatePrecision,
    #[serde(default)]
    target_date: Option<NaiveDate>,
    #[serde(default)]
    date_label: Option<String>,
    #[serde(default)]
    impact: CatalystImpact,
    #[serde(default)]
    outcome: CatalystOutcome,
    #[serde(default)]
    outcome_notes: String,
    #[serde(default)]
    program_id: Option<DrugProgramId>,
    #[serde(default)]
    trial_id: Option<ClinicalTrialId>,
    #[serde(default)]
    notes: String,
}

#[derive(Deserialize)]
pub(super) struct UpdateCatalystRequest {
    title: Option<String>,
    catalyst_type: Option<CatalystType>,
    date_precision: Option<DatePrecision>,
    target_date: Option<NaiveDate>,
    date_label: Option<String>,
    impact: Option<CatalystImpact>,
    outcome: Option<CatalystOutcome>,
    outcome_notes: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    program_id: Option<Option<DrugProgramId>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    trial_id: Option<Option<ClinicalTrialId>>,
    notes: Option<String>,
}

pub(super) async fn list_cross_portfolio_catalysts<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(q): Query<ListCatalystsQuery>,
) -> Result<Json<Vec<CrossPortfolioCatalystRow>>, ApiError> {
    let today = Utc::now().date_naive();
    let catalyst_type = q
        .catalyst_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        .map(CatalystType::from_str)
        .transpose()
        .map_err(ApiError::BadRequest)?;
    let impact = q
        .impact
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        .map(CatalystImpact::from_str)
        .transpose()
        .map_err(ApiError::BadRequest)?;
    let outcome = q
        .outcome
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        .map(CatalystOutcome::from_str)
        .transpose()
        .map_err(ApiError::BadRequest)?;

    let (from_date, to_date) = match q.days {
        Some(days) if days < 0 => {
            return Err(ApiError::BadRequest(
                "days must be a non-negative integer".into(),
            ));
        }
        Some(days) => {
            let end = Duration::try_days(days)
                .and_then(|delta| today.checked_add_signed(delta))
                .ok_or_else(|| ApiError::BadRequest("days value is out of range".into()))?;
            (q.from.or(Some(today)), q.to.or(Some(end)))
        }
        None => (q.from, q.to),
    };

    let scope_filter = q
        .scope
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "all".into());
    if !matches!(scope_filter.as_str(), "all" | "held" | "watchlist") {
        return Err(ApiError::BadRequest(format!(
            "invalid scope '{scope_filter}' (expected all, held, or watchlist)"
        )));
    }

    let store = state.lock_store()?;
    let held_ids: HashSet<AssetId> = store.list_held_asset_ids()?;
    let watchlisted_ids: HashSet<AssetId> = store.list_all_watchlisted_asset_ids()?;
    let assets: HashMap<AssetId, Asset> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a))
        .collect();
    let programs_grouped = store.list_all_drug_programs_grouped()?;
    let mut program_names: HashMap<DrugProgramId, String> = HashMap::new();
    for list in programs_grouped.values() {
        for p in list {
            program_names.insert(p.id, p.name.clone());
        }
    }

    let catalysts = store.list_catalysts(&CatalystFilter {
        asset_id: None,
        catalyst_type,
        impact,
        outcome,
        from_date,
        to_date,
    })?;

    let trial_ncts = store.list_all_trial_ncts()?;

    let mut rows = Vec::with_capacity(catalysts.len());
    for cat in catalysts {
        let is_held = held_ids.contains(&cat.asset_id);
        let is_watchlisted = watchlisted_ids.contains(&cat.asset_id);
        match scope_filter.as_str() {
            "held" if !is_held => continue,
            "watchlist" if !is_watchlisted => continue,
            _ => {}
        }
        let Some(asset) = assets.get(&cat.asset_id).cloned() else {
            continue;
        };
        let program_name = cat
            .program_id
            .and_then(|id| program_names.get(&id).cloned());
        let trial_nct_id = cat.trial_id.and_then(|id| trial_ncts.get(&id).cloned());
        let days_until = (cat.target_date - today).num_days();
        rows.push(CrossPortfolioCatalystRow {
            catalyst: cat,
            asset,
            is_held,
            is_watchlisted,
            program_name,
            trial_nct_id,
            days_until,
        });
    }

    Ok(Json(rows))
}

pub(super) async fn list_asset_catalysts<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<Vec<CatalystView>>, ApiError> {
    let today = Utc::now().date_naive();
    let store = state.lock_store()?;
    if store.get_asset(asset_id)?.is_none() {
        return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
    }
    let programs: HashMap<DrugProgramId, String> = store
        .list_drug_programs(asset_id)?
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();
    let trials: HashMap<ClinicalTrialId, String> = store
        .list_clinical_trials(asset_id)?
        .into_iter()
        .map(|t| (t.id, t.nct_id))
        .collect();

    let catalysts = store.list_asset_catalysts(asset_id)?;
    let views = catalysts
        .into_iter()
        .map(|c| {
            let program_name = c.program_id.and_then(|id| programs.get(&id).cloned());
            let trial_nct_id = c.trial_id.and_then(|id| trials.get(&id).cloned());
            let days_until = (c.target_date - today).num_days();
            CatalystView {
                catalyst: c,
                program_name,
                trial_nct_id,
                days_until,
            }
        })
        .collect();

    Ok(Json(views))
}

pub(super) async fn create_catalyst<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<CreateCatalystRequest>,
) -> Result<(StatusCode, Json<Catalyst>), ApiError> {
    if req.title.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "catalyst title cannot be empty".into(),
        ));
    }
    let (target_date, date_label) = resolve_catalyst_date(
        req.date_precision,
        req.target_date,
        req.date_label.as_deref(),
    )
    .map_err(ApiError::BadRequest)?;

    let (catalyst, new_alerts, enabled_channels) = {
        let store = state.lock_store()?;
        if store.get_asset(asset_id)?.is_none() {
            return Err(ApiError::NotFound(format!("asset {asset_id} not found")));
        }
        if let Some(pid) = req.program_id {
            let prog = store
                .get_drug_program(pid)?
                .ok_or_else(|| ApiError::NotFound(format!("drug program {pid} not found")))?;
            if prog.asset_id != asset_id {
                return Err(ApiError::BadRequest(
                    "program_id does not belong to this asset".into(),
                ));
            }
        }
        if let Some(tid) = req.trial_id {
            let trial = store
                .get_clinical_trial(tid)?
                .ok_or_else(|| ApiError::NotFound(format!("clinical trial {tid} not found")))?;
            if trial.asset_id != asset_id {
                return Err(ApiError::BadRequest(
                    "trial_id does not belong to this asset".into(),
                ));
            }
        }

        let now = Utc::now();
        let catalyst = Catalyst {
            id: CatalystId::new(),
            asset_id,
            program_id: req.program_id,
            trial_id: req.trial_id,
            title: req.title.trim().to_string(),
            catalyst_type: req.catalyst_type,
            date_precision: req.date_precision,
            target_date,
            date_label,
            impact: req.impact,
            outcome: req.outcome,
            outcome_notes: req.outcome_notes.trim().to_string(),
            source: "manual".into(),
            external_id: None,
            notes: req.notes.trim().to_string(),
            created_at: now,
            updated_at: now,
        };

        store.create_catalyst(&catalyst)?;
        let (alerts, channels) =
            collect_catalyst_read_through_alerts(&store, &catalyst, None, now)?;
        (catalyst, alerts, channels)
    };

    if !new_alerts.is_empty() && !enabled_channels.is_empty() {
        let _ = dispatch_instant_alerts(
            state.store_arc(),
            state.notifier(),
            &new_alerts,
            &enabled_channels,
        )
        .await;
    }

    Ok((StatusCode::CREATED, Json(catalyst)))
}

fn resolve_catalyst_program_id(
    store: &Store,
    catalyst: &Catalyst,
) -> Result<Option<DrugProgramId>, ApiError> {
    if catalyst.program_id.is_some() {
        return Ok(catalyst.program_id);
    }
    if let Some(tid) = catalyst.trial_id {
        return Ok(store.get_clinical_trial(tid)?.and_then(|t| t.program_id));
    }
    Ok(None)
}

fn collect_catalyst_read_through_alerts(
    store: &Store,
    catalyst: &Catalyst,
    previous_outcome: Option<CatalystOutcome>,
    now: chrono::DateTime<Utc>,
) -> Result<
    (
        Vec<crate::domain::alerts::ResearchAlert>,
        Vec<crate::domain::alerts::NotificationChannel>,
    ),
    ApiError,
> {
    if catalyst.outcome != CatalystOutcome::Miss || previous_outcome == Some(CatalystOutcome::Miss)
    {
        return Ok((Vec::new(), Vec::new()));
    }
    let Some(pid) = resolve_catalyst_program_id(store, catalyst)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let Some(asset) = store.get_asset(catalyst.asset_id)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let peers = load_class_read_through_peers(store, pid)?;
    if peers.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let prog_name = store.get_drug_program(pid)?.map(|p| p.name);
    let policies = policy_map(&store.list_alert_policies()?);
    let cands = evaluate_class_read_through_catalyst_alerts(
        &asset,
        prog_name.as_deref(),
        catalyst,
        previous_outcome,
        &peers,
        &policies,
        now,
    );
    if cands.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let inserted = store.insert_alerts_deduped(&cands)?;
    let channels = if inserted.is_empty() {
        Vec::new()
    } else {
        store
            .list_notification_channels()?
            .into_iter()
            .filter(|c| c.enabled)
            .collect()
    };
    Ok((inserted, channels))
}

pub(super) async fn update_catalyst<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(catalyst_id): Path<CatalystId>,
    Json(req): Json<UpdateCatalystRequest>,
) -> Result<Json<Catalyst>, ApiError> {
    let (cat, new_alerts, enabled_channels) = {
        let store = state.lock_store()?;
        let mut cat = store
            .get_catalyst(catalyst_id)?
            .ok_or_else(|| ApiError::NotFound(format!("catalyst {catalyst_id} not found")))?;
        let prev_outcome = cat.outcome;
        let prev_effective_program_id = resolve_catalyst_program_id(&store, &cat)?;

        if let Some(title) = req.title {
            if title.trim().is_empty() {
                return Err(ApiError::BadRequest(
                    "catalyst title cannot be empty".into(),
                ));
            }
            cat.title = title.trim().to_string();
        }
        if let Some(ct) = req.catalyst_type {
            cat.catalyst_type = ct;
        }
        if req.date_precision.is_some() || req.target_date.is_some() || req.date_label.is_some() {
            let next_prec = req.date_precision.unwrap_or(cat.date_precision);
            let precision_only = req.date_precision.is_some()
                && req.target_date.is_none()
                && req.date_label.is_none();
            let next_target = req.target_date.or(if req.date_label.is_none() {
                Some(cat.target_date)
            } else {
                None
            });
            let next_label = if precision_only {
                None
            } else {
                req.date_label.as_deref().or(if req.target_date.is_none() {
                    Some(cat.date_label.as_str())
                } else {
                    None
                })
            };
            let (target_date, date_label) =
                resolve_catalyst_date(next_prec, next_target, next_label)
                    .map_err(ApiError::BadRequest)?;
            cat.date_precision = next_prec;
            cat.target_date = target_date;
            cat.date_label = date_label;
        }
        if let Some(impact) = req.impact {
            cat.impact = impact;
        }
        if let Some(outcome) = req.outcome {
            cat.outcome = outcome;
        }
        if let Some(notes) = req.outcome_notes {
            cat.outcome_notes = notes.trim().to_string();
        }
        if let Some(notes) = req.notes {
            cat.notes = notes.trim().to_string();
        }
        if let Some(pid_opt) = req.program_id {
            if let Some(pid) = pid_opt {
                let prog = store
                    .get_drug_program(pid)?
                    .ok_or_else(|| ApiError::NotFound(format!("drug program {pid} not found")))?;
                if prog.asset_id != cat.asset_id {
                    return Err(ApiError::BadRequest(
                        "program_id does not belong to this asset".into(),
                    ));
                }
            }
            cat.program_id = pid_opt;
        }
        if let Some(tid_opt) = req.trial_id {
            if let Some(tid) = tid_opt {
                let trial = store
                    .get_clinical_trial(tid)?
                    .ok_or_else(|| ApiError::NotFound(format!("clinical trial {tid} not found")))?;
                if trial.asset_id != cat.asset_id {
                    return Err(ApiError::BadRequest(
                        "trial_id does not belong to this asset".into(),
                    ));
                }
            }
            cat.trial_id = tid_opt;
        }

        let now = Utc::now();
        cat.updated_at = now;
        store.update_catalyst(&cat)?;
        let next_effective_program_id = resolve_catalyst_program_id(&store, &cat)?;
        let effective_prev_outcome = if prev_effective_program_id != next_effective_program_id {
            None
        } else {
            Some(prev_outcome)
        };
        let (alerts, channels) =
            collect_catalyst_read_through_alerts(&store, &cat, effective_prev_outcome, now)?;
        (cat, alerts, channels)
    };

    if !new_alerts.is_empty() && !enabled_channels.is_empty() {
        let _ = dispatch_instant_alerts(
            state.store_arc(),
            state.notifier(),
            &new_alerts,
            &enabled_channels,
        )
        .await;
    }

    Ok(Json(cat))
}

pub(super) async fn delete_catalyst<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(catalyst_id): Path<CatalystId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    let deleted = store.delete_catalyst(catalyst_id)?;
    if !deleted {
        return Err(ApiError::NotFound(format!(
            "catalyst {catalyst_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}
