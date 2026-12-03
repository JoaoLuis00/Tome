use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::Asset;
use crate::domain::research::{
    AnalystAction, AnalystRating, AssetThesis, Conviction, NoteCategory, ResearchNote, ThesisStance,
};
use crate::ids::{AnalystRatingId, AssetId, ResearchNoteId};
use crate::market_data::{AssetFundamentals, MarketDataProvider, QuoteSummary};

use super::{ApiError, AppState};

// ---- Living Thesis ----

#[derive(Serialize)]
pub(super) struct ThesisResponse {
    asset_id: AssetId,
    thesis: Option<AssetThesis>,
}

#[derive(Deserialize)]
pub(super) struct UpsertThesisRequest {
    stance: ThesisStance,
    conviction: Conviction,
    #[serde(default)]
    fair_value: Option<String>,
    #[serde(default)]
    body_md: String,
}

pub(super) async fn get_thesis<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<ThesisResponse>, ApiError> {
    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;
    let thesis = store.get_thesis(asset_id)?;
    Ok(Json(ThesisResponse { asset_id, thesis }))
}

pub(super) async fn put_thesis<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<UpsertThesisRequest>,
) -> Result<Json<AssetThesis>, ApiError> {
    let fair_value = parse_optional_positive_decimal(req.fair_value.as_deref(), "fair_value")?;

    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;

    let thesis = AssetThesis {
        asset_id,
        stance: req.stance,
        conviction: req.conviction,
        fair_value,
        body_md: req.body_md,
        updated_at: Utc::now(),
    };
    store.upsert_thesis(&thesis)?;
    Ok(Json(thesis))
}

// ---- Dated Research Journal ----

#[derive(Deserialize)]
pub(super) struct ListNotesQuery {
    category: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct CreateNoteRequest {
    note_date: Option<NaiveDate>,
    #[serde(default)]
    category: NoteCategory,
    title: String,
    #[serde(default)]
    body_md: String,
    filing_accession: Option<String>,
    program_id: Option<String>,
    catalyst_id: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct UpdateNoteRequest {
    note_date: Option<NaiveDate>,
    category: Option<NoteCategory>,
    title: Option<String>,
    body_md: Option<String>,
}

pub(super) async fn list_notes<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Query(query): Query<ListNotesQuery>,
) -> Result<Json<Vec<ResearchNote>>, ApiError> {
    let category = match query.category.as_deref().map(str::trim) {
        None | Some("") | Some("all") => None,
        Some(raw) => Some(NoteCategory::from_str(raw).map_err(ApiError::BadRequest)?),
    };

    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;
    let notes = store.list_research_notes(asset_id, category)?;
    Ok(Json(notes))
}

pub(super) async fn create_note<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<CreateNoteRequest>,
) -> Result<(StatusCode, Json<ResearchNote>), ApiError> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err(ApiError::BadRequest("note title cannot be empty".into()));
    }

    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;

    let now = Utc::now();
    let note = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id,
        note_date: req.note_date.unwrap_or_else(|| now.date_naive()),
        category: req.category,
        title: title.to_string(),
        body_md: req.body_md,
        filing_accession: clean_optional(req.filing_accession),
        program_id: clean_optional(req.program_id),
        catalyst_id: clean_optional(req.catalyst_id),
        created_at: now,
        updated_at: now,
    };
    store.upsert_research_note(&note)?;
    Ok((StatusCode::CREATED, Json(note)))
}

pub(super) async fn update_note<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(note_id): Path<ResearchNoteId>,
    Json(req): Json<UpdateNoteRequest>,
) -> Result<Json<ResearchNote>, ApiError> {
    let store = state.lock_store()?;
    let mut note = store
        .get_research_note(note_id)?
        .ok_or_else(|| ApiError::NotFound(format!("research note {note_id} not found")))?;

    if let Some(date) = req.note_date {
        note.note_date = date;
    }
    if let Some(category) = req.category {
        note.category = category;
    }
    if let Some(title) = req.title {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(ApiError::BadRequest("note title cannot be empty".into()));
        }
        note.title = trimmed.to_string();
    }
    if let Some(body) = req.body_md {
        note.body_md = body;
    }
    note.updated_at = Utc::now();
    store.upsert_research_note(&note)?;
    Ok(Json(note))
}

pub(super) async fn delete_note<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(note_id): Path<ResearchNoteId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if !store.delete_research_note(note_id)? {
        return Err(ApiError::NotFound(format!(
            "research note {note_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- Per-Bank Analyst Ratings & Targets ----

#[derive(Deserialize)]
pub(super) struct CreateAnalystRatingRequest {
    firm: String,
    rating: String,
    #[serde(default)]
    action: AnalystAction,
    #[serde(default)]
    price_target: Option<String>,
    #[serde(default)]
    prior_price_target: Option<String>,
    rating_date: Option<NaiveDate>,
    notes: Option<String>,
}

pub(super) async fn list_analyst_ratings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<Vec<AnalystRating>>, ApiError> {
    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;
    let ratings = store.list_analyst_ratings(asset_id)?;
    Ok(Json(ratings))
}

pub(super) async fn create_analyst_rating<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<CreateAnalystRatingRequest>,
) -> Result<(StatusCode, Json<AnalystRating>), ApiError> {
    let firm = req.firm.trim();
    if firm.is_empty() {
        return Err(ApiError::BadRequest("analyst firm cannot be empty".into()));
    }
    let rating_label = req.rating.trim();
    if rating_label.is_empty() {
        return Err(ApiError::BadRequest("rating label cannot be empty".into()));
    }
    let price_target =
        parse_optional_positive_decimal(req.price_target.as_deref(), "price_target")?;
    let prior_price_target =
        parse_optional_positive_decimal(req.prior_price_target.as_deref(), "prior_price_target")?;

    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;

    let now = Utc::now();
    let entry = AnalystRating {
        id: AnalystRatingId::new(),
        asset_id,
        firm: firm.to_string(),
        rating: rating_label.to_string(),
        action: req.action,
        price_target,
        prior_price_target,
        rating_date: req.rating_date.unwrap_or_else(|| now.date_naive()),
        source: "manual".to_string(),
        external_id: None,
        notes: clean_optional(req.notes),
        created_at: now,
    };
    store.upsert_analyst_rating(&entry)?;
    Ok((StatusCode::CREATED, Json(entry)))
}

pub(super) async fn delete_analyst_rating<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(rating_id): Path<AnalystRatingId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if !store.delete_analyst_rating(rating_id)? {
        return Err(ApiError::NotFound(format!(
            "analyst rating {rating_id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- Research Hub Overview (Cached-First Bulk Rollup) ----

#[derive(Serialize)]
pub(super) struct ResearchOverviewRow {
    asset: Asset,
    thesis: Option<AssetThesis>,
    note_count: usize,
    analyst_rating_count: usize,
    quote: Option<QuoteSummary>,
    fundamentals: Option<AssetFundamentals>,
}

/// Bulk cached-first summary of all assets with research coverage (thesis,
/// journal notes, or bank ratings). Performs zero network I/O.
pub(super) async fn get_research_overview<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<ResearchOverviewRow>>, ApiError> {
    let store = state.lock_store()?;
    let theses = store.list_theses()?;
    let note_counts = store.count_research_notes_by_asset()?;
    let rating_counts = store.count_analyst_ratings_by_asset()?;

    let mut thesis_map: HashMap<AssetId, AssetThesis> = HashMap::with_capacity(theses.len());
    let mut covered_ids: HashSet<AssetId> = HashSet::new();
    for t in theses {
        covered_ids.insert(t.asset_id);
        thesis_map.insert(t.asset_id, t);
    }
    for &id in note_counts.keys() {
        covered_ids.insert(id);
    }
    for &id in rating_counts.keys() {
        covered_ids.insert(id);
    }

    let assets = store.list_assets()?;
    let mut rows = Vec::new();
    for asset in assets {
        if !covered_ids.contains(&asset.id()) {
            continue;
        }
        let id = asset.id();
        let sym = asset.market_symbol();
        let quote = store.get_cached_quote(sym)?;
        let fundamentals = store.get_cached_fundamentals(sym)?;
        rows.push(ResearchOverviewRow {
            asset,
            thesis: thesis_map.remove(&id),
            note_count: note_counts.get(&id).copied().unwrap_or(0),
            analyst_rating_count: rating_counts.get(&id).copied().unwrap_or(0),
            quote,
            fundamentals,
        });
    }

    // Most recently updated theses first, then alphabetical by ticker.
    rows.sort_by(|a, b| {
        let a_ts = a.thesis.as_ref().map(|t| t.updated_at);
        let b_ts = b.thesis.as_ref().map(|t| t.updated_at);
        b_ts.cmp(&a_ts)
            .then_with(|| a.asset.ticker().as_str().cmp(b.asset.ticker().as_str()))
    });

    Ok(Json(rows))
}

// ---- App Settings (Minimal 6A: SEC User-Agent & OpenFIGI API Key) ----

const KEY_SEC_USER_AGENT: &str = "sec_user_agent";
const KEY_OPENFIGI_API_KEY: &str = "openfigi_api_key";
const ENV_SEC_USER_AGENT: &str = "TOME_SEC_USER_AGENT";
const ENV_OPENFIGI_API_KEY: &str = "TOME_OPENFIGI_API_KEY";

#[derive(Serialize)]
pub(super) struct SettingFieldResponse {
    value: String,
    env_override: bool,
    is_set: bool,
}

#[derive(Serialize)]
pub(super) struct AppSettingsResponse {
    sec_user_agent: SettingFieldResponse,
    openfigi_api_key: SettingFieldResponse,
}

#[derive(Deserialize)]
pub(super) struct UpdateSettingsRequest {
    sec_user_agent: Option<String>,
    openfigi_api_key: Option<String>,
}

pub(super) async fn get_settings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<AppSettingsResponse>, ApiError> {
    let store = state.lock_store()?;
    let db_settings = store.list_settings()?;
    Ok(Json(build_settings_response(&db_settings)))
}

pub(super) async fn put_settings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<UpdateSettingsRequest>,
) -> Result<Json<AppSettingsResponse>, ApiError> {
    let store = state.lock_store()?;

    if let Some(raw_ua) = req.sec_user_agent {
        let trimmed = raw_ua.trim();
        if trimmed.is_empty() {
            store.delete_setting(KEY_SEC_USER_AGENT)?;
        } else {
            validate_sec_user_agent(trimmed)?;
            store.set_setting(KEY_SEC_USER_AGENT, trimmed)?;
        }
    }

    if let Some(raw_key) = req.openfigi_api_key {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            store.delete_setting(KEY_OPENFIGI_API_KEY)?;
        } else if !is_masked_placeholder(trimmed) {
            if trimmed.chars().any(char::is_control) {
                return Err(ApiError::BadRequest(
                    "openfigi_api_key contains invalid control characters".into(),
                ));
            }
            store.set_setting(KEY_OPENFIGI_API_KEY, trimmed)?;
        }
    }

    let db_settings = store.list_settings()?;
    Ok(Json(build_settings_response(&db_settings)))
}

fn build_settings_response(db: &HashMap<String, String>) -> AppSettingsResponse {
    let sec_env = read_non_empty_env(ENV_SEC_USER_AGENT);
    let sec_user_agent = match sec_env {
        Some(val) => SettingFieldResponse {
            value: val,
            env_override: true,
            is_set: true,
        },
        None => {
            let stored = db.get(KEY_SEC_USER_AGENT).cloned().unwrap_or_default();
            let is_set = !stored.is_empty();
            SettingFieldResponse {
                value: stored,
                env_override: false,
                is_set,
            }
        }
    };

    let figi_env = read_non_empty_env(ENV_OPENFIGI_API_KEY);
    let openfigi_api_key = match figi_env {
        Some(val) => SettingFieldResponse {
            value: mask_secret(&val),
            env_override: true,
            is_set: true,
        },
        None => match db.get(KEY_OPENFIGI_API_KEY) {
            Some(stored) if !stored.is_empty() => SettingFieldResponse {
                value: mask_secret(stored),
                env_override: false,
                is_set: true,
            },
            _ => SettingFieldResponse {
                value: String::new(),
                env_override: false,
                is_set: false,
            },
        },
    };

    AppSettingsResponse {
        sec_user_agent,
        openfigi_api_key,
    }
}

fn read_non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn validate_sec_user_agent(ua: &str) -> Result<(), ApiError> {
    if ua.chars().any(char::is_control) {
        return Err(ApiError::BadRequest(
            "SEC User-Agent must not contain control characters".into(),
        ));
    }
    if !ua.contains('@') || !ua.contains('.') {
        return Err(ApiError::BadRequest(
            "SEC EDGAR requires a contact email in User-Agent (e.g. 'TomeResearch you@example.com')"
                .into(),
        ));
    }
    Ok(())
}

fn mask_secret(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 4 {
        return "****".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("****{tail}")
}

fn is_masked_placeholder(val: &str) -> bool {
    val.starts_with("****")
}

// ---- Shared Helpers ----

fn ensure_asset_exists(
    store: &crate::app::storage::Store,
    asset_id: AssetId,
) -> Result<(), ApiError> {
    store
        .get_asset(asset_id)?
        .ok_or_else(|| ApiError::NotFound(format!("asset {asset_id} not found")))?;
    Ok(())
}

fn parse_optional_positive_decimal(
    raw: Option<&str>,
    field: &str,
) -> Result<Option<Decimal>, ApiError> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let val = Decimal::from_str(text)
        .map_err(|_| ApiError::BadRequest(format!("invalid decimal for `{field}`: '{text}'")))?;
    if val <= Decimal::ZERO {
        return Err(ApiError::BadRequest(format!(
            "`{field}` must be greater than zero"
        )));
    }
    Ok(Some(val))
}

fn clean_optional(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}
