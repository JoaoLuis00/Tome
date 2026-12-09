//! Axum HTTP handlers for Phase 7B:
//! - Structured `BiologicalTarget` CRUD & Target / Pathway Hub
//! - Open Targets GraphQL live search & profile sync
//! - Many-to-many `DrugProgram` <-> `BiologicalTarget` linking (bispecifics, ADCs, combos)
//! - Europe PMC literature live search, auto-sync, and Preclinical Rigor Checklist CRUD

use std::collections::{BTreeSet, HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use super::{ApiError, AppState};
use crate::app::storage::{LiteratureFilter, Store};
use crate::domain::research::{ClinicalTrial, DrugModality, DrugProgram, ProgramStage};
use crate::domain::target_biology::{
    BiologicalTarget, LiteraturePaper, LiteratureSearchHit, OpenTargetsSearchHit,
    PreclinicalRigorChecklist, PreclinicalRigorSummary, ProgramTargetBadge, ProgramTargetLink,
    PublicationSource, TargetActionType, TargetBiologyProfile, TargetBiologySummary,
    normalize_ensembl_id, normalize_hgnc_symbol,
};
use crate::engine::alerts::is_trial_halt_status;
use crate::engine::target_biology::{
    build_literature_search_queries, score_preclinical_rigor, summarize_target_biology,
};
use crate::engine::trial_analysis::compute_lead_trial_rigor;
use crate::ids::{AssetId, BiologicalTargetId, DrugProgramId, LiteraturePaperId};
use crate::market_data::MarketDataProvider;

// ---------------------------------------------------------------------------
// Response & Request DTOs
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub(super) struct TargetLinkedProgramRow {
    program_id: DrugProgramId,
    asset_id: AssetId,
    ticker: String,
    asset_name: String,
    is_held: bool,
    is_watchlisted: bool,
    program_name: String,
    modality: DrugModality,
    indication: String,
    stage: ProgramStage,
    is_lead: bool,
    action_type: TargetActionType,
    link_notes: String,
    lead_trial_rigor_grade: Option<String>,
    active_trial_count: usize,
    halted_trial_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    indication_summary: Option<TargetBiologySummary>,
}

#[derive(Serialize)]
pub(super) struct TargetHubRow {
    target: BiologicalTarget,
    biology_summary: Option<TargetBiologySummary>,
    linked_programs: Vec<TargetLinkedProgramRow>,
    literature_count: usize,
}

#[derive(Serialize)]
pub(super) struct TargetHubResponse {
    targets: Vec<TargetHubRow>,
    pathways: Vec<String>,
    total_programs_linked: usize,
    total_papers: usize,
}

#[derive(Serialize)]
pub(super) struct LiteraturePaperView {
    #[serde(flatten)]
    paper: LiteraturePaper,
    rigor_summary: Option<PreclinicalRigorSummary>,
}

#[derive(Serialize)]
pub(super) struct TargetDetailResponse {
    target: BiologicalTarget,
    biology_summary: Option<TargetBiologySummary>,
    linked_programs: Vec<TargetLinkedProgramRow>,
    literature: Vec<LiteraturePaperView>,
}

#[derive(Deserialize)]
pub(super) struct CreateTargetRequest {
    hgnc_symbol: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    ensembl_id: Option<String>,
    #[serde(default)]
    uniprot_id: Option<String>,
    #[serde(default)]
    pathway: Option<String>,
    #[serde(default)]
    biology_summary: String,
    #[serde(default)]
    auto_sync: bool,
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
pub(super) struct UpdateTargetRequest {
    name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    ensembl_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    uniprot_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pathway: Option<Option<String>>,
    biology_summary: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct SearchQueryParams {
    q: String,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub(super) struct LinkProgramTargetRequest {
    #[serde(default)]
    target_id: Option<BiologicalTargetId>,
    #[serde(default)]
    hgnc_symbol: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    ensembl_id: Option<String>,
    #[serde(default)]
    pathway: Option<String>,
    #[serde(default)]
    action_type: TargetActionType,
    #[serde(default)]
    notes: String,
}

#[derive(Deserialize)]
pub(super) struct ListLiteratureQuery {
    #[serde(default)]
    asset_id: Option<AssetId>,
    #[serde(default)]
    program_id: Option<DrugProgramId>,
    #[serde(default)]
    target_id: Option<BiologicalTargetId>,
    #[serde(default)]
    nct_id: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub(super) struct SaveLiteratureRequest {
    #[serde(default)]
    external_key: Option<String>,
    #[serde(default)]
    asset_id: Option<AssetId>,
    #[serde(default)]
    program_id: Option<DrugProgramId>,
    #[serde(default)]
    target_id: Option<BiologicalTargetId>,
    #[serde(default)]
    nct_id: Option<String>,
    #[serde(default)]
    pmid: Option<String>,
    #[serde(default)]
    pmcid: Option<String>,
    #[serde(default)]
    doi: Option<String>,
    #[serde(default)]
    source: PublicationSource,
    title: String,
    #[serde(default)]
    authors: String,
    #[serde(default)]
    journal: Option<String>,
    #[serde(default)]
    pub_year: Option<i32>,
    #[serde(default)]
    published_date: Option<NaiveDate>,
    #[serde(default)]
    abstract_text: Option<String>,
    #[serde(default)]
    cited_by_count: u32,
    #[serde(default)]
    is_open_access: bool,
    #[serde(default)]
    is_preprint: Option<bool>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    query_tag: Option<String>,
    #[serde(default)]
    preclinical_rigor: Option<PreclinicalRigorChecklist>,
}

#[derive(Deserialize)]
pub(super) struct SyncLiteratureRequest {
    #[serde(default)]
    asset_id: Option<AssetId>,
    #[serde(default)]
    program_id: Option<DrugProgramId>,
    #[serde(default)]
    target_id: Option<BiologicalTargetId>,
    #[serde(default)]
    nct_id: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct SyncLiteratureResponse {
    synced: usize,
    queries_run: Vec<String>,
    errors: Vec<String>,
    papers: Vec<LiteraturePaperView>,
}

#[derive(Deserialize)]
pub(super) struct UpdateLiteratureRequest {
    #[serde(default, deserialize_with = "deserialize_double_option")]
    preclinical_rigor: Option<Option<PreclinicalRigorChecklist>>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn to_literature_view(paper: LiteraturePaper) -> LiteraturePaperView {
    let rigor_summary = paper
        .preclinical_rigor
        .as_ref()
        .and_then(|c| score_preclinical_rigor(c, paper.effective_is_preprint()));
    LiteraturePaperView {
        paper,
        rigor_summary,
    }
}

fn load_held_and_watchlisted_sets(
    store: &Store,
) -> Result<(HashSet<AssetId>, HashSet<AssetId>), ApiError> {
    let held = store.list_held_asset_ids()?;
    let watchlisted = store.list_all_watchlisted_asset_ids()?;
    Ok((held, watchlisted))
}

fn validate_optional_http_url(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(ApiError::BadRequest(
            "url must start with http:// or https://".into(),
        ));
    }
    Ok(Some(trimmed.to_string()))
}

fn build_linked_program_rows_by_target(
    store: &Store,
) -> Result<HashMap<BiologicalTargetId, Vec<TargetLinkedProgramRow>>, ApiError> {
    let links = store.list_all_program_target_links()?;
    if links.is_empty() {
        return Ok(HashMap::new());
    }

    let (held_set, watch_set) = load_held_and_watchlisted_sets(store)?;
    let assets_by_id: HashMap<AssetId, crate::domain::asset::Asset> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a))
        .collect();
    let programs_grouped = store.list_all_drug_programs_grouped()?;
    let mut programs_by_id: HashMap<DrugProgramId, DrugProgram> = HashMap::new();
    for (_aid, progs) in programs_grouped {
        for p in progs {
            programs_by_id.insert(p.id, p);
        }
    }

    // Group trials by program_id for active/halted counts & rigor grade
    let mut trials_by_prog: HashMap<DrugProgramId, Vec<ClinicalTrial>> = HashMap::new();
    for aid in assets_by_id.keys().copied() {
        for t in store.list_clinical_trials(aid)? {
            if let Some(pid) = t.program_id {
                trials_by_prog.entry(pid).or_default().push(t);
            }
        }
    }

    let mut out: HashMap<BiologicalTargetId, Vec<TargetLinkedProgramRow>> = HashMap::new();
    for link in links {
        let Some(prog) = programs_by_id.get(&link.program_id) else {
            continue;
        };
        let Some(asset) = assets_by_id.get(&prog.asset_id) else {
            continue;
        };
        let prog_trials = trials_by_prog
            .get(&prog.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let lead_rigor = compute_lead_trial_rigor(prog_trials).map(|r| r.grade.to_string());
        let halted_trial_count = prog_trials
            .iter()
            .filter(|t| is_trial_halt_status(&t.overall_status))
            .count();
        let active_trial_count = prog_trials
            .iter()
            .filter(|t| {
                let s = t.overall_status.to_ascii_uppercase();
                matches!(
                    s.as_str(),
                    "RECRUITING"
                        | "ACTIVE_NOT_RECRUITING"
                        | "NOT_YET_RECRUITING"
                        | "ENROLLING_BY_INVITATION"
                )
            })
            .count();

        out.entry(link.target_id)
            .or_default()
            .push(TargetLinkedProgramRow {
                program_id: prog.id,
                asset_id: asset.id(),
                ticker: asset.ticker().as_str().to_string(),
                asset_name: asset.name().to_string(),
                is_held: held_set.contains(&asset.id()),
                is_watchlisted: watch_set.contains(&asset.id()),
                program_name: prog.name.clone(),
                modality: prog.modality,
                indication: prog.indication.clone(),
                stage: prog.stage,
                is_lead: prog.is_lead,
                action_type: link.action_type,
                link_notes: link.notes,
                lead_trial_rigor_grade: lead_rigor,
                active_trial_count,
                halted_trial_count,
                indication_summary: None,
            });
    }

    for rows in out.values_mut() {
        rows.sort_by(|a, b| {
            b.is_held
                .cmp(&a.is_held)
                .then_with(|| a.ticker.cmp(&b.ticker))
                .then_with(|| a.program_name.cmp(&b.program_name))
        });
    }

    Ok(out)
}

fn evaluate_target_across_programs(
    profile: Option<&TargetBiologyProfile>,
    linked_programs: &mut [TargetLinkedProgramRow],
) -> Option<TargetBiologySummary> {
    let profile = profile?;
    let mut best: Option<TargetBiologySummary> = None;

    for row in linked_programs.iter_mut() {
        let hint = row.indication.trim();
        if hint.is_empty() {
            continue;
        }
        let summary = summarize_target_biology(profile, Some(hint));
        let is_better = match &best {
            None => true,
            Some(prev) => {
                let rank = |s: &TargetBiologySummary| {
                    let tier_r = match s.genetic_validation_tier {
                        crate::domain::target_biology::GeneticValidationTier::Strong => 4u8,
                        crate::domain::target_biology::GeneticValidationTier::Moderate => 3,
                        crate::domain::target_biology::GeneticValidationTier::Weak => 2,
                        crate::domain::target_biology::GeneticValidationTier::None => 1,
                    };
                    (
                        s.matched_disease.is_some(),
                        tier_r,
                        s.genetic_validation_score,
                    )
                };
                rank(&summary) > rank(prev)
            }
        };
        if is_better {
            best = Some(summary.clone());
        }
        row.indication_summary = Some(summary);
    }

    best.or_else(|| Some(summarize_target_biology(profile, None)))
}

fn build_target_detail(
    store: &Store,
    target: BiologicalTarget,
) -> Result<TargetDetailResponse, ApiError> {
    let mut by_target = build_linked_program_rows_by_target(store)?;
    let mut linked_programs = by_target.remove(&target.id).unwrap_or_default();
    let biology_summary =
        evaluate_target_across_programs(target.open_targets_profile.as_ref(), &mut linked_programs);
    let literature = store
        .list_literature_papers(&LiteratureFilter {
            target_id: Some(target.id),
            limit: Some(100),
            ..Default::default()
        })?
        .into_iter()
        .map(to_literature_view)
        .collect();

    Ok(TargetDetailResponse {
        target,
        biology_summary,
        linked_programs,
        literature,
    })
}

// ---------------------------------------------------------------------------
// Target Hub & CRUD Handlers
// ---------------------------------------------------------------------------

pub(super) async fn list_targets<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<TargetHubResponse>, ApiError> {
    let store = state.lock_store()?;
    let targets = store.list_biological_targets()?;
    let mut by_target = build_linked_program_rows_by_target(&store)?;
    let lit_counts = store.count_literature_by_target()?;

    let mut pathways_set = BTreeSet::new();
    let mut total_programs_linked = 0usize;
    let mut total_papers = 0usize;
    let mut rows = Vec::with_capacity(targets.len());

    for target in targets {
        if let Some(ref p) = target.pathway
            && !p.trim().is_empty()
        {
            pathways_set.insert(p.trim().to_string());
        }
        let mut linked = by_target.remove(&target.id).unwrap_or_default();
        total_programs_linked += linked.len();
        let biology_summary =
            evaluate_target_across_programs(target.open_targets_profile.as_ref(), &mut linked);
        let literature_count = lit_counts.get(&target.id).copied().unwrap_or(0);
        total_papers += literature_count;

        rows.push(TargetHubRow {
            target,
            biology_summary,
            linked_programs: linked,
            literature_count,
        });
    }

    Ok(Json(TargetHubResponse {
        targets: rows,
        pathways: pathways_set.into_iter().collect(),
        total_programs_linked,
        total_papers,
    }))
}

pub(super) async fn get_target<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(target_id): Path<BiologicalTargetId>,
) -> Result<Json<TargetDetailResponse>, ApiError> {
    let store = state.lock_store()?;
    let target = store
        .get_biological_target(target_id)?
        .ok_or_else(|| ApiError::NotFound(format!("biological target {target_id} not found")))?;
    Ok(Json(build_target_detail(&store, target)?))
}

pub(super) async fn create_target<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreateTargetRequest>,
) -> Result<(StatusCode, Json<TargetDetailResponse>), ApiError> {
    let hgnc_symbol = normalize_hgnc_symbol(&req.hgnc_symbol).map_err(ApiError::BadRequest)?;
    let name = if req.name.trim().is_empty() {
        hgnc_symbol.clone()
    } else {
        req.name.trim().to_string()
    };
    let ensembl_id = normalize_ensembl_id(req.ensembl_id.as_deref());
    let uniprot_id = req
        .uniprot_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let pathway = req
        .pathway
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let now = Utc::now();
    let target = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: hgnc_symbol.clone(),
        name,
        ensembl_id: ensembl_id.clone(),
        uniprot_id,
        biotype: None,
        pathway,
        biology_summary: req.biology_summary.trim().to_string(),
        directionality_verified: None,
        open_targets_profile: None,
        synced_at: None,
        created_at: now,
        updated_at: now,
    };

    {
        let store = state.lock_store()?;
        if store
            .get_biological_target_by_symbol(&hgnc_symbol)?
            .is_some()
        {
            return Err(ApiError::Conflict(format!(
                "biological target '{hgnc_symbol}' already exists"
            )));
        }
        store.create_biological_target(&target)?;
    }

    let final_target = if req.auto_sync {
        sync_target_profile_inner(&state, target.id)
            .await
            .unwrap_or(target)
    } else {
        target
    };

    let store = state.lock_store()?;
    let detail = build_target_detail(&store, final_target)?;
    Ok((StatusCode::CREATED, Json(detail)))
}

pub(super) async fn update_target<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(target_id): Path<BiologicalTargetId>,
    Json(req): Json<UpdateTargetRequest>,
) -> Result<Json<TargetDetailResponse>, ApiError> {
    let store = state.lock_store()?;
    let mut target = store
        .get_biological_target(target_id)?
        .ok_or_else(|| ApiError::NotFound(format!("biological target {target_id} not found")))?;

    if let Some(name) = req.name {
        if name.trim().is_empty() {
            return Err(ApiError::BadRequest("target name cannot be empty".into()));
        }
        target.name = name.trim().to_string();
    }
    if let Some(eid) = req.ensembl_id {
        target.ensembl_id = normalize_ensembl_id(eid.as_deref());
    }
    if let Some(uid) = req.uniprot_id {
        target.uniprot_id = uid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    if let Some(pw) = req.pathway {
        target.pathway = pw
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    if let Some(summary) = req.biology_summary {
        target.biology_summary = summary.trim().to_string();
    }
    target.updated_at = Utc::now();
    store.update_biological_target(&target)?;

    Ok(Json(build_target_detail(&store, target)?))
}

pub(super) async fn delete_target<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(target_id): Path<BiologicalTargetId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if !store.delete_biological_target(target_id)? {
        return Err(ApiError::NotFound(format!(
            "biological target {target_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Open Targets Search & Sync
// ---------------------------------------------------------------------------

pub(super) async fn search_open_targets<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(params): Query<SearchQueryParams>,
) -> Result<Json<Vec<OpenTargetsSearchHit>>, ApiError> {
    let q = params.q.trim();
    if q.is_empty() {
        return Err(ApiError::BadRequest("query 'q' cannot be empty".into()));
    }
    let limit = params.limit.unwrap_or(10).clamp(1, 25);
    let hits = state
        .research
        .target_biology
        .search_targets(q, limit)
        .await?;
    Ok(Json(hits))
}

pub(super) async fn sync_target<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(target_id): Path<BiologicalTargetId>,
) -> Result<Json<TargetDetailResponse>, ApiError> {
    let updated = sync_target_profile_inner(&state, target_id).await?;
    let store = state.lock_store()?;
    Ok(Json(build_target_detail(&store, updated)?))
}

async fn sync_target_profile_inner<P: MarketDataProvider>(
    state: &AppState<P>,
    target_id: BiologicalTargetId,
) -> Result<BiologicalTarget, ApiError> {
    let target = {
        let store = state.lock_store()?;
        store
            .get_biological_target(target_id)?
            .ok_or_else(|| ApiError::NotFound(format!("biological target {target_id} not found")))?
    };

    let ensembl_id = match target.ensembl_id.clone() {
        Some(eid) if !eid.trim().is_empty() => eid,
        _ => {
            let hits = state
                .research
                .target_biology
                .search_targets(&target.hgnc_symbol, 10)
                .await?;
            let exact = hits
                .iter()
                .find(|h| h.approved_symbol.eq_ignore_ascii_case(&target.hgnc_symbol))
                .or_else(|| hits.first())
                .ok_or_else(|| {
                    ApiError::NotFound(format!(
                        "Open Targets could not resolve gene symbol '{}'",
                        target.hgnc_symbol
                    ))
                })?;
            exact.ensembl_id.clone()
        }
    };

    let profile = state
        .research
        .target_biology
        .fetch_target_profile(&ensembl_id)
        .await?;

    let now = Utc::now();
    let store = state.lock_store()?;
    let mut fresh = store
        .get_biological_target(target_id)?
        .ok_or_else(|| ApiError::NotFound(format!("biological target {target_id} not found")))?;

    fresh.ensembl_id = Some(profile.ensembl_id.clone());
    if fresh.uniprot_id.is_none() || profile.uniprot_id.is_some() {
        fresh.uniprot_id = profile.uniprot_id.clone().or(fresh.uniprot_id);
    }
    fresh.biotype = profile.biotype.clone().or(fresh.biotype);
    if !profile.approved_name.is_empty()
        && (fresh.name.is_empty() || fresh.name.eq_ignore_ascii_case(&fresh.hgnc_symbol))
    {
        fresh.name = profile.approved_name.clone();
    }
    if fresh.pathway.is_none() {
        fresh.pathway = profile.pathways.first().map(|p| {
            p.top_level_term
                .clone()
                .unwrap_or_else(|| p.pathway.clone())
        });
    }
    if fresh.biology_summary.trim().is_empty()
        && let Some(desc) = profile.function_descriptions.first()
    {
        fresh.biology_summary = desc.clone();
    }
    fresh.open_targets_profile = Some(profile);
    fresh.synced_at = Some(now);
    fresh.updated_at = now;
    store.update_biological_target(&fresh)?;
    Ok(fresh)
}

// ---------------------------------------------------------------------------
// Many-to-Many Program <-> Target Links
// ---------------------------------------------------------------------------

pub(super) async fn list_program_targets<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<Vec<ProgramTargetBadge>>, ApiError> {
    let store = state.lock_store()?;
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }
    Ok(Json(store.list_targets_for_program(program_id)?))
}

pub(super) async fn link_program_target<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(req): Json<LinkProgramTargetRequest>,
) -> Result<(StatusCode, Json<Vec<ProgramTargetBadge>>), ApiError> {
    let store = state.lock_store()?;
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }

    let now = Utc::now();
    let target_id = if let Some(tid) = req.target_id {
        if store.get_biological_target(tid)?.is_none() {
            return Err(ApiError::NotFound(format!(
                "biological target {tid} not found"
            )));
        }
        tid
    } else if let Some(raw_sym) = req.hgnc_symbol.as_deref() {
        let sym = normalize_hgnc_symbol(raw_sym).map_err(ApiError::BadRequest)?;
        if let Some(existing) = store.get_biological_target_by_symbol(&sym)? {
            existing.id
        } else {
            let new_target = BiologicalTarget {
                id: BiologicalTargetId::new(),
                hgnc_symbol: sym.clone(),
                name: req
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&sym)
                    .to_string(),
                ensembl_id: normalize_ensembl_id(req.ensembl_id.as_deref()),
                uniprot_id: None,
                biotype: None,
                pathway: req
                    .pathway
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                biology_summary: String::new(),
                directionality_verified: None,
                open_targets_profile: None,
                synced_at: None,
                created_at: now,
                updated_at: now,
            };
            store.create_biological_target(&new_target)?;
            new_target.id
        }
    } else {
        return Err(ApiError::BadRequest(
            "provide either 'target_id' or 'hgnc_symbol'".into(),
        ));
    };

    let link = ProgramTargetLink {
        program_id,
        target_id,
        action_type: req.action_type,
        notes: req.notes.trim().to_string(),
        created_at: now,
    };
    store.upsert_program_target_link(&link)?;

    let badges = store.list_targets_for_program(program_id)?;
    Ok((StatusCode::CREATED, Json(badges)))
}

pub(super) async fn unlink_program_target<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((program_id, target_id)): Path<(DrugProgramId, BiologicalTargetId)>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if !store.delete_program_target_link(program_id, target_id)? {
        return Err(ApiError::NotFound(format!(
            "program-target link ({program_id}, {target_id}) not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Literature (Europe PMC) & Preclinical Rigor Handlers
// ---------------------------------------------------------------------------

pub(super) async fn search_literature<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(params): Query<SearchQueryParams>,
) -> Result<Json<Vec<LiteratureSearchHit>>, ApiError> {
    let q = params.q.trim();
    if q.is_empty() {
        return Err(ApiError::BadRequest("query 'q' cannot be empty".into()));
    }
    let limit = params.limit.unwrap_or(15).clamp(1, 50);
    let hits = state.research.literature.search_papers(q, limit).await?;
    Ok(Json(hits))
}

pub(super) async fn list_literature<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(params): Query<ListLiteratureQuery>,
) -> Result<Json<Vec<LiteraturePaperView>>, ApiError> {
    let store = state.lock_store()?;
    let nct_id = params
        .nct_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let papers = store.list_literature_papers(&LiteratureFilter {
        asset_id: params.asset_id,
        program_id: params.program_id,
        target_id: params.target_id,
        nct_id,
        limit: params.limit.or(Some(100)),
    })?;
    Ok(Json(papers.into_iter().map(to_literature_view).collect()))
}

pub(super) async fn save_literature<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<SaveLiteratureRequest>,
) -> Result<(StatusCode, Json<LiteraturePaperView>), ApiError> {
    let title = req.title.trim().to_string();
    if title.is_empty() {
        return Err(ApiError::BadRequest("paper title cannot be empty".into()));
    }
    let url = validate_optional_http_url(req.url.as_deref())?;
    let pmid = req
        .pmid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let pmcid = req
        .pmcid
        .as_deref()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty());
    let doi = req
        .doi
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let nct_id = req
        .nct_id
        .as_deref()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty());
    let journal = req
        .journal
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let abstract_text = req
        .abstract_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let query_tag = req
        .query_tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let now = Utc::now();
    let external_key = req
        .external_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .or_else(|| pmid.as_deref().map(|p| format!("pmid:{p}")))
        .or_else(|| doi.as_deref().map(|d| format!("doi:{d}")))
        .or_else(|| {
            pmcid
                .as_deref()
                .map(|c| format!("pmcid:{}", c.to_ascii_lowercase()))
        })
        .unwrap_or_else(|| format!("manual:{}", LiteraturePaperId::new()));

    let store = state.lock_store()?;
    let mut asset_id = req.asset_id;
    if let Some(aid) = asset_id
        && store.get_asset(aid)?.is_none()
    {
        return Err(ApiError::NotFound(format!("asset {aid} not found")));
    }
    if let Some(pid) = req.program_id {
        let prog = store
            .get_drug_program(pid)?
            .ok_or_else(|| ApiError::NotFound(format!("drug program {pid} not found")))?;
        if let Some(aid) = asset_id {
            if aid != prog.asset_id {
                return Err(ApiError::BadRequest(
                    "program_id does not belong to asset_id".into(),
                ));
            }
        } else {
            asset_id = Some(prog.asset_id);
        }
    }
    if let Some(tid) = req.target_id
        && store.get_biological_target(tid)?.is_none()
    {
        return Err(ApiError::NotFound(format!(
            "biological target {tid} not found"
        )));
    }

    let is_preprint = req.is_preprint.unwrap_or(false) || req.source.is_preprint();
    let paper = LiteraturePaper {
        id: LiteraturePaperId::new(),
        external_key,
        asset_id,
        program_id: req.program_id,
        target_id: req.target_id,
        nct_id,
        pmid,
        pmcid,
        doi,
        source: req.source,
        title,
        authors: req.authors.trim().to_string(),
        journal,
        pub_year: req.pub_year,
        published_date: req.published_date,
        abstract_text,
        cited_by_count: req.cited_by_count,
        is_open_access: req.is_open_access,
        is_preprint,
        url,
        query_tag,
        preclinical_rigor: req.preclinical_rigor,
        created_at: now,
        updated_at: now,
    };

    let saved = store.upsert_literature_paper(&paper)?;
    Ok((StatusCode::CREATED, Json(to_literature_view(saved))))
}

pub(super) async fn sync_literature<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<SyncLiteratureRequest>,
) -> Result<Json<SyncLiteratureResponse>, ApiError> {
    let limit = req.limit.unwrap_or(10).clamp(1, 30);

    // Build queries and resolve linked entity scope without holding store lock across .await
    let (resolved_asset_id, resolved_program_id, resolved_target_id, resolved_nct, queries) = {
        let store = state.lock_store()?;
        let mut asset_id = req.asset_id;
        let program_id = req.program_id;
        let target_id = req.target_id;
        let nct_id = req
            .nct_id
            .as_deref()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty());

        if let Some(aid) = asset_id
            && store.get_asset(aid)?.is_none()
        {
            return Err(ApiError::NotFound(format!("asset {aid} not found")));
        }

        let program = match program_id {
            Some(pid) => {
                let p = store
                    .get_drug_program(pid)?
                    .ok_or_else(|| ApiError::NotFound(format!("drug program {pid} not found")))?;
                if let Some(aid) = asset_id {
                    if aid != p.asset_id {
                        return Err(ApiError::BadRequest(
                            "program_id does not belong to asset_id".into(),
                        ));
                    }
                } else {
                    asset_id = Some(p.asset_id);
                }
                Some(p)
            }
            None => None,
        };

        let mut targets = Vec::new();
        if let Some(tid) = target_id {
            let t = store
                .get_biological_target(tid)?
                .ok_or_else(|| ApiError::NotFound(format!("biological target {tid} not found")))?;
            targets.push(t);
        } else if let Some(pid) = program_id {
            for badge in store.list_targets_for_program(pid)? {
                if let Some(t) = store.get_biological_target(badge.target_id)? {
                    targets.push(t);
                }
            }
        }

        let mut ncts = Vec::new();
        if let Some(ref n) = nct_id {
            ncts.push(n.clone());
        } else if let Some(pid) = program_id
            && let Some(aid) = asset_id
        {
            for tr in store.list_clinical_trials(aid)? {
                if tr.program_id == Some(pid) {
                    ncts.push(tr.nct_id);
                }
            }
        } else if let Some(aid) = asset_id
            && program_id.is_none()
            && target_id.is_none()
        {
            for tr in store.list_clinical_trials(aid)?.into_iter().take(3) {
                ncts.push(tr.nct_id);
            }
        }

        let mut built_queries = if let Some(ref custom) = req.query
            && !custom.trim().is_empty()
        {
            vec![("custom".to_string(), custom.trim().to_string())]
        } else {
            build_literature_search_queries(program.as_ref(), &targets, &ncts)
        };

        // Fallback to asset name/ticker if syncing at asset level with no programs/trials yet
        if built_queries.is_empty()
            && let Some(aid) = asset_id
            && let Some(asset) = store.get_asset(aid)?
        {
            let name = asset.name().trim();
            if name.len() >= 3 {
                built_queries.push((
                    format!("asset:{}", asset.ticker()),
                    format!("\"{}\"", name.replace('"', "")),
                ));
            }
        }

        if built_queries.is_empty() {
            return Err(ApiError::BadRequest(
                "provide 'query', 'target_id', 'program_id', 'asset_id', or 'nct_id' to sync literature".into(),
            ));
        }

        (asset_id, program_id, target_id, nct_id, built_queries)
    };

    let mut collected: Vec<(String, LiteratureSearchHit)> = Vec::new();
    let mut queries_run = Vec::new();
    let mut errors = Vec::new();

    for (tag, q) in queries.into_iter().take(4) {
        queries_run.push(q.clone());
        match state.research.literature.search_papers(&q, limit).await {
            Ok(hits) => {
                for h in hits {
                    collected.push((tag.clone(), h));
                }
            }
            Err(err) => {
                errors.push(format!("{q}: {err}"));
            }
        }
    }

    let now = Utc::now();
    let mut synced_ids: HashSet<LiteraturePaperId> = HashSet::new();
    let papers = {
        let store = state.lock_store()?;
        for (tag, hit) in collected {
            let nct_tag = resolved_nct
                .clone()
                .or_else(|| tag.strip_prefix("nct:").map(str::to_string));
            let paper = LiteraturePaper {
                id: LiteraturePaperId::new(),
                external_key: hit.external_key,
                asset_id: resolved_asset_id,
                program_id: resolved_program_id,
                target_id: resolved_target_id,
                nct_id: nct_tag,
                pmid: hit.pmid,
                pmcid: hit.pmcid,
                doi: hit.doi,
                source: hit.source,
                title: hit.title,
                authors: hit.authors,
                journal: hit.journal,
                pub_year: hit.pub_year,
                published_date: hit.published_date,
                abstract_text: hit.abstract_text,
                cited_by_count: hit.cited_by_count,
                is_open_access: hit.is_open_access,
                is_preprint: hit.is_preprint,
                url: hit.url,
                query_tag: Some(tag),
                preclinical_rigor: None,
                created_at: now,
                updated_at: now,
            };
            let saved = store.upsert_literature_paper(&paper)?;
            synced_ids.insert(saved.id);
        }

        store
            .list_literature_papers(&LiteratureFilter {
                asset_id: resolved_asset_id,
                program_id: resolved_program_id,
                target_id: resolved_target_id,
                nct_id: resolved_nct,
                limit: Some(100),
            })?
            .into_iter()
            .map(to_literature_view)
            .collect()
    };

    Ok(Json(SyncLiteratureResponse {
        synced: synced_ids.len(),
        queries_run,
        errors,
        papers,
    }))
}

pub(super) async fn update_literature<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(paper_id): Path<LiteraturePaperId>,
    Json(req): Json<UpdateLiteratureRequest>,
) -> Result<Json<LiteraturePaperView>, ApiError> {
    let store = state.lock_store()?;
    let existing = store
        .get_literature_paper(paper_id)?
        .ok_or_else(|| ApiError::NotFound(format!("literature paper {paper_id} not found")))?;

    if let Some(rigor_opt) = req.preclinical_rigor {
        store.update_literature_paper_rigor(paper_id, rigor_opt.as_ref(), Utc::now())?;
    }

    let updated = store.get_literature_paper(paper_id)?.unwrap_or(existing);
    Ok(Json(to_literature_view(updated)))
}

pub(super) async fn delete_literature<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(paper_id): Path<LiteraturePaperId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if !store.delete_literature_paper(paper_id)? {
        return Err(ApiError::NotFound(format!(
            "literature paper {paper_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use chrono::Utc;
    use rust_decimal::dec;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::app::server::{AppState, ResearchServices, router};
    use crate::app::storage::Store;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::research::{ClinicalTrialSearchHit, DatePrecision, TrialProtocolDetails};
    use crate::domain::target_biology::{
        LiteratureSearchHit, OpenTargetsSearchHit, PublicationSource, TargetBiologyProfile,
        TargetDiseaseAssociation, TargetSafetyLiability, TargetTractabilityBucket,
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
    async fn target_hub_sync_literature_and_class_read_through_flow() {
        let store = Store::open_in_memory().unwrap();
        let now = Utc::now();

        let my_asset = Asset::new(
            Ticker::new("MINE"),
            "Mine Therapeutics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let rival_asset = Asset::new(
            Ticker::new("RIVL"),
            "Rival Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&my_asset).unwrap();
        store.upsert_asset(&rival_asset).unwrap();

        // Watchlist MINE so it is in AlertScope::Watchlist and receives ClassReadThrough alerts
        let wls = store.list_watchlists().unwrap();
        store
            .add_watchlist_member(wls[0].id, my_asset.id())
            .unwrap();

        let kras_profile = TargetBiologyProfile {
            ensembl_id: "ENSG00000133703".into(),
            approved_symbol: "KRAS".into(),
            approved_name: "KRAS proto-oncogene, GTPase".into(),
            biotype: Some("protein_coding".into()),
            uniprot_id: Some("P01116".into()),
            function_descriptions: vec!["GTPase signaling switch".into()],
            pathways: vec![],
            associated_diseases: vec![TargetDiseaseAssociation {
                disease_id: "EFO_0003060".into(),
                disease_name: "non-small cell lung carcinoma".into(),
                overall_score: dec!(0.89),
                genetic_association: Some(dec!(0.40)),
                somatic_mutation: Some(dec!(0.92)),
                known_drug: Some(dec!(0.85)),
                animal_model: None,
                literature: None,
                affected_pathway: None,
            }],
            tractability: vec![TargetTractabilityBucket {
                modality: "SM".into(),
                label: "Approved Drug".into(),
                value: true,
            }],
            baseline_expressions: vec![],
            safety_liabilities: vec![TargetSafetyLiability {
                event: "hepatotoxicity".into(),
                event_id: None,
                datasource: Some("Tox".into()),
                literature: None,
                url: None,
                effects: vec![],
                tissues: vec!["liver".into()],
            }],
            subcellular_locations: vec![],
            genetic_constraint: None,
            depmap_essentiality: vec![],
            interactions: vec![],
            known_drugs: vec![],
            fetched_at: now,
        };

        let mock_research = Arc::new(
            MockResearchProvider::new()
                .with_target_search(
                    "KRAS",
                    vec![OpenTargetsSearchHit {
                        ensembl_id: "ENSG00000133703".into(),
                        approved_symbol: "KRAS".into(),
                        approved_name: "KRAS proto-oncogene, GTPase".into(),
                        description: None,
                    }],
                )
                .with_target_profile(kras_profile)
                .with_literature_search(
                    "KRAS",
                    vec![LiteratureSearchHit {
                        external_key: "pmid:99001122".into(),
                        pmid: Some("99001122".into()),
                        pmcid: None,
                        doi: Some("10.1038/kras-test".into()),
                        source: PublicationSource::PubMed,
                        title: "KRAS G12D inhibitor preclinical validation".into(),
                        authors: "Doe J.".into(),
                        journal: Some("Nature Medicine".into()),
                        pub_year: Some(2026),
                        published_date: None,
                        abstract_text: Some("Strong tumor regression.".into()),
                        cited_by_count: 19,
                        is_open_access: true,
                        is_preprint: false,
                        url: Some("https://doi.org/10.1038/kras-test".into()),
                    }],
                )
                .with_trial(ClinicalTrialSearchHit {
                    nct_id: "NCT05559999".into(),
                    brief_title: "RIVL Phase 2 KRAS Trial".into(),
                    phase: "PHASE2".into(),
                    overall_status: "TERMINATED".into(),
                    sponsor: "Rival Bio".into(),
                    conditions: vec!["NSCLC".into()],
                    interventions: vec!["RIVL-1".into()],
                    enrollment: Some(90),
                    primary_completion_date: None,
                    primary_completion_precision: Some(DatePrecision::Exact),
                    completion_date: None,
                    protocol: Some(TrialProtocolDetails {
                        why_stopped: Some("Futility at interim analysis".into()),
                        ..Default::default()
                    }),
                }),
        );

        let services = ResearchServices {
            clinical_trials: Arc::clone(&mock_research) as _,
            target_biology: Arc::clone(&mock_research) as _,
            literature: mock_research as _,
            ..ResearchServices::default()
        };
        let state = AppState::new(store, MockProvider::new(), chrono::Duration::seconds(60))
            .with_research_services(services);
        let app = router(state.clone());

        // 1. Create KRAS target & sync Open Targets profile
        let (st, created) = json_req(
            &app,
            Method::POST,
            "/api/targets",
            Some(json!({ "hgnc_symbol": "kras", "auto_sync": true })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let target_id = created["target"]["id"].as_str().unwrap().to_string();
        assert_eq!(created["target"]["hgnc_symbol"], "KRAS");
        assert_eq!(created["target"]["uniprot_id"], "P01116");
        assert_eq!(
            created["biology_summary"]["genetic_validation_tier"],
            "strong"
        );

        // 2. Create programs on MINE and RIVL and link both to KRAS (plus second target EGFR on MINE)
        let (st, my_prog) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{}/programs", my_asset.id()),
            Some(json!({ "name": "MINE-101", "indication": "NSCLC" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let my_prog_id = my_prog["id"].as_str().unwrap().to_string();

        let (st, rival_prog) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{}/programs", rival_asset.id()),
            Some(json!({ "name": "RIVL-1", "indication": "NSCLC" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let rival_prog_id = rival_prog["id"].as_str().unwrap().to_string();

        let (st, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/programs/{my_prog_id}/targets"),
            Some(json!({ "target_id": target_id, "action_type": "inhibitor" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let (st, badges) = json_req(
            &app,
            Method::POST,
            &format!("/api/programs/{my_prog_id}/targets"),
            Some(json!({ "hgnc_symbol": "EGFR", "action_type": "binder" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert_eq!(badges.as_array().unwrap().len(), 2);

        let (st, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/programs/{rival_prog_id}/targets"),
            Some(json!({ "target_id": target_id, "action_type": "inhibitor" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        // 3. Sync literature for target KRAS and save preclinical rigor checklist
        let (st, lit_sync) = json_req(
            &app,
            Method::POST,
            "/api/literature/sync",
            Some(json!({ "target_id": target_id })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(lit_sync["synced"], 1);
        let paper_id = lit_sync["papers"][0]["id"].as_str().unwrap().to_string();

        let (st, patched_paper) = json_req(
            &app,
            Method::PATCH,
            &format!("/api/literature/{paper_id}"),
            Some(json!({
                "preclinical_rigor": {
                    "randomized": true,
                    "blinded_assessment": true,
                    "independent_replication": false,
                    "peer_reviewed": true
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(patched_paper["rigor_summary"]["grade"].as_str().is_some());

        // 4. Track RIVL trial as RECRUITING (offline manual), then sync -> TERMINATED -> triggers ClassReadThrough on MINE!
        let (st, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{}/trials", rival_asset.id()),
            Some(json!({
                "nct_id": "NCT05559999",
                "program_id": rival_prog_id,
                "brief_title": "RIVL Phase 2 KRAS Trial",
                "overall_status": "RECRUITING"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{}/trials/sync", rival_asset.id()),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        // 5. Record a missed catalyst on RIVL -> triggers second ClassReadThrough alert on MINE!
        let (st, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{}/catalysts", rival_asset.id()),
            Some(json!({
                "title": "RIVL Phase 2 Readout",
                "program_id": rival_prog_id,
                "date_precision": "exact",
                "target_date": "2026-12-08",
                "outcome": "miss",
                "outcome_notes": "Missed ORR threshold"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, alerts_resp) = json_req(&app, Method::GET, "/api/alerts", None).await;
        assert_eq!(st, StatusCode::OK);
        let items = alerts_resp["alerts"].as_array().unwrap();
        let rt_alerts: Vec<&Value> = items
            .iter()
            .filter(|a| a["kind"] == "class_read_through")
            .collect();
        assert_eq!(rt_alerts.len(), 2);
        assert!(
            rt_alerts
                .iter()
                .all(|a| a["asset_id"] == my_asset.id().to_string())
        );

        // 6. Verify Target Hub lists KRAS with both MINE & RIVL programs and 1 paper
        let (st, hub) = json_req(&app, Method::GET, "/api/targets", None).await;
        assert_eq!(st, StatusCode::OK);
        let kras_row = hub["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["target"]["hgnc_symbol"] == "KRAS")
            .unwrap();
        assert_eq!(kras_row["linked_programs"].as_array().unwrap().len(), 2);
        assert_eq!(kras_row["literature_count"], 1);

        // 7. Verify Asset Dossier JSON includes linked targets and literature
        let (st, dossier_json) = json_req(
            &app,
            Method::GET,
            &format!("/api/assets/{}/dossier?format=json", my_asset.id()),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let dossier_targets = dossier_json["targets"].as_array().unwrap();
        assert_eq!(dossier_targets.len(), 2);
        assert!(dossier_targets.iter().any(|t| t["hgnc_symbol"] == "KRAS"));

        // 8. Save literature validation: empty pmid/doi don't collide, invalid URL -> 400, bad asset -> 404, cross-asset -> 400
        let (st, _) = json_req(
            &app,
            Method::POST,
            "/api/literature",
            Some(json!({
                "title": "Bad URL paper",
                "url": "javascript:alert(1)"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        let (st, _) = json_req(
            &app,
            Method::POST,
            "/api/literature",
            Some(json!({
                "title": "Unknown asset",
                "asset_id": crate::ids::AssetId::new().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        let (st, _) = json_req(
            &app,
            Method::POST,
            "/api/literature",
            Some(json!({
                "title": "Cross-asset mismatch",
                "asset_id": my_asset.id().to_string(),
                "program_id": rival_prog_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        let (st, p1) = json_req(
            &app,
            Method::POST,
            "/api/literature",
            Some(json!({
                "title": "Manual paper 1",
                "asset_id": my_asset.id().to_string(),
                "pmid": "   ",
                "doi": " "
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let (st, p2) = json_req(
            &app,
            Method::POST,
            "/api/literature",
            Some(json!({
                "title": "Manual paper 2",
                "asset_id": my_asset.id().to_string(),
                "pmid": "",
                "doi": ""
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert_ne!(p1["id"], p2["id"]);

        // 9. PATCH catalyst transition Upcoming -> Miss fires once; editing notes on already-Miss does NOT fire for newly watchlisted peer
        let (st, upcoming_cat) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{}/catalysts", rival_asset.id()),
            Some(json!({
                "title": "RIVL Phase 3 Interim",
                "program_id": rival_prog_id,
                "date_precision": "exact",
                "target_date": "2027-01-15",
                "outcome": "upcoming"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let cat_id = upcoming_cat["id"].as_str().unwrap().to_string();

        let (st, _) = json_req(
            &app,
            Method::PATCH,
            &format!("/api/catalysts/{cat_id}"),
            Some(json!({
                "outcome": "miss",
                "outcome_notes": "Interim futility stop"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, alerts_after_patch) = json_req(&app, Method::GET, "/api/alerts", None).await;
        assert_eq!(st, StatusCode::OK);
        let rt_count_after_miss = alerts_after_patch["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["kind"] == "class_read_through")
            .count();
        assert_eq!(rt_count_after_miss, 3);

        // Add a brand-new peer sharing KRAS and edit notes on the already-Miss catalyst -> must NOT emit a new alert
        let late_peer = Asset::new(
            Ticker::new("LATE"),
            "Late Peer Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        {
            let store = state.lock_store().unwrap();
            store.upsert_asset(&late_peer).unwrap();
            let wl = store.list_watchlists().unwrap().into_iter().next().unwrap();
            store.add_watchlist_member(wl.id, late_peer.id()).unwrap();
        }
        let (st, late_prog) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{}/programs", late_peer.id()),
            Some(json!({
                "name": "LATE-1",
                "stage": "phase1",
                "indication": "NSCLC"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let late_prog_id = late_prog["id"].as_str().unwrap();
        let (st, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/programs/{late_prog_id}/targets"),
            Some(json!({ "hgnc_symbol": "KRAS", "action_type": "inhibitor" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, _) = json_req(
            &app,
            Method::PATCH,
            &format!("/api/catalysts/{cat_id}"),
            Some(json!({ "notes": "Added post-hoc commentary" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, alerts_after_note_edit) = json_req(&app, Method::GET, "/api/alerts", None).await;
        assert_eq!(st, StatusCode::OK);
        let late_peer_alerts = alerts_after_note_edit["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| {
                a["kind"] == "class_read_through" && a["asset_id"] == late_peer.id().to_string()
            })
            .count();
        assert_eq!(late_peer_alerts, 0);
    }

    #[tokio::test]
    async fn target_hub_does_not_flag_closed_positions_as_held() {
        use chrono::NaiveDate;

        use crate::domain::portfolio::Portfolio;
        use crate::domain::transaction::{Transaction, TransactionType};

        let store = Store::open_in_memory().unwrap();
        let portfolio = Portfolio::new("Main");
        store.upsert_portfolio(&portfolio).unwrap();

        let sold_asset = Asset::new(
            Ticker::new("SOLD"),
            "Sold Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&sold_asset).unwrap();

        let d1 = NaiveDate::from_ymd_opt(2026, 1, 10).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 2, 10).unwrap();
        let buy = Transaction::new(
            portfolio.id(),
            sold_asset.id(),
            d1,
            TransactionType::buy(dec!(100), dec!(10)).unwrap(),
            None,
        )
        .unwrap();
        let sell = Transaction::new(
            portfolio.id(),
            sold_asset.id(),
            d2,
            TransactionType::sell(dec!(100), dec!(15)).unwrap(),
            None,
        )
        .unwrap();
        store.upsert_transaction(&buy).unwrap();
        store.upsert_transaction(&sell).unwrap();

        let state = AppState::new(store, MockProvider::new(), chrono::Duration::minutes(15));
        let app = router(state);

        let (st, prog) = json_req(
            &app,
            Method::POST,
            &format!("/api/assets/{}/programs", sold_asset.id()),
            Some(json!({ "name": "SOLD-1", "stage": "phase2", "indication": "NSCLC" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let prog_id = prog["id"].as_str().unwrap();

        let (st, _) = json_req(
            &app,
            Method::POST,
            &format!("/api/programs/{prog_id}/targets"),
            Some(json!({ "hgnc_symbol": "EGFR", "action_type": "inhibitor" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);

        let (st, hub) = json_req(&app, Method::GET, "/api/targets", None).await;
        assert_eq!(st, StatusCode::OK);
        let egfr = hub["targets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["target"]["hgnc_symbol"] == "EGFR")
            .unwrap();
        assert_eq!(egfr["linked_programs"][0]["is_held"], false);
    }
}
