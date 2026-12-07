use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::app::poller::{
    ENV_CATALYST_LEAD_DAYS, ENV_FUNDS_AUTO_SYNC_ENABLED, ENV_INTRADAY_INTERVAL_MINUTES,
    ENV_POLLER_ENABLED, ENV_PR_KEYWORDS, ENV_PRICE_SPIKE_HELD_PCT, ENV_PRICE_SPIKE_WATCH_PCT,
    ENV_RUNWAY_WARNING_MONTHS, ENV_SEC_AUTO_SYNC_ENABLED, ENV_SEC_HELD_INTERVAL_HOURS,
    ENV_SEC_WATCH_INTERVAL_HOURS, ENV_TRIALS_INTERVAL_HOURS, ENV_WEEKLY_DIGEST_DAY,
    ENV_WEEKLY_DIGEST_HORIZON_DAYS, ENV_WEEKLY_DIGEST_TIME, ENV_WEEKLY_DIGEST_TIMEZONE,
    ResolvedAlertSettings,
};
use crate::domain::alerts::{
    KEY_CATALYST_LEAD_DAYS, KEY_FUNDS_AUTO_SYNC_ENABLED, KEY_INTRADAY_INTERVAL_MINUTES,
    KEY_POLLER_ENABLED, KEY_PR_KEYWORDS, KEY_PRICE_SPIKE_HELD_PCT, KEY_PRICE_SPIKE_WATCH_PCT,
    KEY_RUNWAY_WARNING_MONTHS, KEY_SEC_AUTO_SYNC_ENABLED, KEY_SEC_HELD_INTERVAL_HOURS,
    KEY_SEC_WATCH_INTERVAL_HOURS, KEY_TRIALS_INTERVAL_HOURS, KEY_WEEKLY_DIGEST_DAY,
    KEY_WEEKLY_DIGEST_HORIZON_DAYS, KEY_WEEKLY_DIGEST_TIME, KEY_WEEKLY_DIGEST_TIMEZONE,
};
use crate::domain::asset::Asset;
use crate::domain::research::{
    AnalystAction, AnalystRating, AssetThesis, Conviction, NoteCategory, ResearchNote, ThesisStance,
};
use crate::engine::alerts::{parse_hh_mm, parse_timezone, parse_weekday};
use crate::ids::{AnalystRatingId, AssetId, CatalystId, DrugProgramId, ResearchNoteId};
use crate::market_data::{AssetFundamentals, MarketDataProvider, QuoteSummary};

use super::pipeline::deserialize_double_option;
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
    #[serde(default, deserialize_with = "deserialize_double_option")]
    filing_accession: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    program_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    catalyst_id: Option<Option<String>>,
}

fn validate_note_links(
    store: &crate::app::storage::Store,
    asset_id: AssetId,
    program_id: Option<&str>,
    catalyst_id: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(pid_raw) = program_id {
        let pid = DrugProgramId::from_str(pid_raw)
            .map_err(|_| ApiError::BadRequest(format!("invalid program_id '{pid_raw}'")))?;
        let prog = store
            .get_drug_program(pid)?
            .ok_or_else(|| ApiError::BadRequest(format!("program {pid} not found")))?;
        if prog.asset_id != asset_id {
            return Err(ApiError::BadRequest(
                "program_id belongs to a different asset".into(),
            ));
        }
    }
    if let Some(cid_raw) = catalyst_id {
        let cid = CatalystId::from_str(cid_raw)
            .map_err(|_| ApiError::BadRequest(format!("invalid catalyst_id '{cid_raw}'")))?;
        let cat = store
            .get_catalyst(cid)?
            .ok_or_else(|| ApiError::BadRequest(format!("catalyst {cid} not found")))?;
        if cat.asset_id != asset_id {
            return Err(ApiError::BadRequest(
                "catalyst_id belongs to a different asset".into(),
            ));
        }
    }
    Ok(())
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

    let filing_accession = clean_optional(req.filing_accession);
    let program_id = clean_optional(req.program_id);
    let catalyst_id = clean_optional(req.catalyst_id);
    validate_note_links(
        &store,
        asset_id,
        program_id.as_deref(),
        catalyst_id.as_deref(),
    )?;

    let now = Utc::now();
    let note = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id,
        note_date: req.note_date.unwrap_or_else(|| now.date_naive()),
        category: req.category,
        title: title.to_string(),
        body_md: req.body_md,
        filing_accession,
        program_id,
        catalyst_id,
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
    if let Some(acc) = req.filing_accession {
        note.filing_accession = clean_optional(acc);
    }
    let next_program_id = match req.program_id {
        Some(pid) => clean_optional(pid),
        None => note.program_id.clone(),
    };
    let next_catalyst_id = match req.catalyst_id {
        Some(cid) => clean_optional(cid),
        None => note.catalyst_id.clone(),
    };
    validate_note_links(
        &store,
        note.asset_id,
        next_program_id.as_deref(),
        next_catalyst_id.as_deref(),
    )?;
    note.program_id = next_program_id;
    note.catalyst_id = next_catalyst_id;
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
    let covered_symbols: Vec<String> = assets
        .iter()
        .filter(|a| covered_ids.contains(&a.id()))
        .map(|a| a.market_symbol().trim().to_ascii_uppercase())
        .collect();
    let quote_map = store.list_cached_quotes_by_symbols(&covered_symbols)?;
    let fundamentals_map = store.list_cached_fundamentals_by_symbols(&covered_symbols)?;

    let mut rows = Vec::new();
    for asset in assets {
        if !covered_ids.contains(&asset.id()) {
            continue;
        }
        let id = asset.id();
        let sym_key = asset.market_symbol().trim().to_ascii_uppercase();
        let quote = quote_map.get(&sym_key).cloned();
        let fundamentals = fundamentals_map.get(&sym_key).cloned();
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
    poller_enabled: SettingFieldResponse,
    intraday_interval_minutes: SettingFieldResponse,
    trials_interval_hours: SettingFieldResponse,
    sec_auto_sync_enabled: SettingFieldResponse,
    sec_held_interval_hours: SettingFieldResponse,
    sec_watch_interval_hours: SettingFieldResponse,
    funds_auto_sync_enabled: SettingFieldResponse,
    weekly_digest_day: SettingFieldResponse,
    weekly_digest_time: SettingFieldResponse,
    weekly_digest_timezone: SettingFieldResponse,
    weekly_digest_horizon_days: SettingFieldResponse,
    catalyst_lead_days: SettingFieldResponse,
    runway_warning_months: SettingFieldResponse,
    price_spike_held_pct: SettingFieldResponse,
    price_spike_watch_pct: SettingFieldResponse,
    pr_keywords: SettingFieldResponse,
}

#[derive(Deserialize)]
pub(super) struct UpdateSettingsRequest {
    sec_user_agent: Option<String>,
    openfigi_api_key: Option<String>,
    poller_enabled: Option<String>,
    intraday_interval_minutes: Option<String>,
    trials_interval_hours: Option<String>,
    sec_auto_sync_enabled: Option<String>,
    sec_held_interval_hours: Option<String>,
    sec_watch_interval_hours: Option<String>,
    funds_auto_sync_enabled: Option<String>,
    weekly_digest_day: Option<String>,
    weekly_digest_time: Option<String>,
    weekly_digest_timezone: Option<String>,
    weekly_digest_horizon_days: Option<String>,
    catalyst_lead_days: Option<String>,
    runway_warning_months: Option<String>,
    price_spike_held_pct: Option<String>,
    price_spike_watch_pct: Option<String>,
    pr_keywords: Option<String>,
}

pub(super) async fn get_settings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<AppSettingsResponse>, ApiError> {
    let store = state.lock_store()?;
    let db_settings = store.list_settings()?;
    Ok(Json(build_settings_response(&db_settings)))
}

fn canonical_weekday(day: chrono::Weekday) -> &'static str {
    match day {
        chrono::Weekday::Mon => "monday",
        chrono::Weekday::Tue => "tuesday",
        chrono::Weekday::Wed => "wednesday",
        chrono::Weekday::Thu => "thursday",
        chrono::Weekday::Fri => "friday",
        chrono::Weekday::Sat => "saturday",
        chrono::Weekday::Sun => "sunday",
    }
}

pub(super) async fn put_settings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<UpdateSettingsRequest>,
) -> Result<Json<AppSettingsResponse>, ApiError> {
    // Validate and canonicalize every field BEFORE writing to SQLite so an
    // invalid later field never leaves partial updates committed.
    let mut updates: Vec<(&'static str, Option<String>)> = Vec::new();

    if let Some(raw_ua) = req.sec_user_agent {
        let trimmed = raw_ua.trim();
        if trimmed.is_empty() {
            updates.push((KEY_SEC_USER_AGENT, None));
        } else {
            validate_sec_user_agent(trimmed)?;
            updates.push((KEY_SEC_USER_AGENT, Some(trimmed.to_string())));
        }
    }

    if let Some(raw_key) = req.openfigi_api_key {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            updates.push((KEY_OPENFIGI_API_KEY, None));
        } else if !is_masked_placeholder(trimmed) {
            if trimmed.chars().any(char::is_control) {
                return Err(ApiError::BadRequest(
                    "openfigi_api_key contains invalid control characters".into(),
                ));
            }
            updates.push((KEY_OPENFIGI_API_KEY, Some(trimmed.to_string())));
        }
    }

    if let Some(val) = req.poller_enabled {
        let lower = val.trim().to_ascii_lowercase();
        if !matches!(lower.as_str(), "true" | "false") {
            return Err(ApiError::BadRequest(
                "poller_enabled must be 'true' or 'false'".into(),
            ));
        }
        updates.push((KEY_POLLER_ENABLED, Some(lower)));
    }

    if let Some(val) = req.intraday_interval_minutes {
        let mins: u64 = val.trim().parse().map_err(|_| {
            ApiError::BadRequest("intraday_interval_minutes must be an integer".into())
        })?;
        if !(5..=1440).contains(&mins) {
            return Err(ApiError::BadRequest(
                "intraday_interval_minutes must be between 5 and 1440".into(),
            ));
        }
        updates.push((KEY_INTRADAY_INTERVAL_MINUTES, Some(mins.to_string())));
    }

    if let Some(val) = req.trials_interval_hours {
        let hrs: u64 = val
            .trim()
            .parse()
            .map_err(|_| ApiError::BadRequest("trials_interval_hours must be an integer".into()))?;
        if !(1..=168).contains(&hrs) {
            return Err(ApiError::BadRequest(
                "trials_interval_hours must be between 1 and 168".into(),
            ));
        }
        updates.push((KEY_TRIALS_INTERVAL_HOURS, Some(hrs.to_string())));
    }

    if let Some(val) = req.sec_auto_sync_enabled {
        let lower = val.trim().to_ascii_lowercase();
        if !matches!(lower.as_str(), "true" | "false") {
            return Err(ApiError::BadRequest(
                "sec_auto_sync_enabled must be 'true' or 'false'".into(),
            ));
        }
        updates.push((KEY_SEC_AUTO_SYNC_ENABLED, Some(lower)));
    }

    if let Some(val) = req.sec_held_interval_hours {
        let hrs: u64 = val.trim().parse().map_err(|_| {
            ApiError::BadRequest("sec_held_interval_hours must be an integer".into())
        })?;
        if !(1..=24).contains(&hrs) {
            return Err(ApiError::BadRequest(
                "sec_held_interval_hours must be between 1 and 24".into(),
            ));
        }
        updates.push((KEY_SEC_HELD_INTERVAL_HOURS, Some(hrs.to_string())));
    }

    if let Some(val) = req.sec_watch_interval_hours {
        let hrs: u64 = val.trim().parse().map_err(|_| {
            ApiError::BadRequest("sec_watch_interval_hours must be an integer".into())
        })?;
        if !(4..=168).contains(&hrs) {
            return Err(ApiError::BadRequest(
                "sec_watch_interval_hours must be between 4 and 168".into(),
            ));
        }
        updates.push((KEY_SEC_WATCH_INTERVAL_HOURS, Some(hrs.to_string())));
    }

    if let Some(val) = req.funds_auto_sync_enabled {
        let lower = val.trim().to_ascii_lowercase();
        if !matches!(lower.as_str(), "true" | "false") {
            return Err(ApiError::BadRequest(
                "funds_auto_sync_enabled must be 'true' or 'false'".into(),
            ));
        }
        updates.push((KEY_FUNDS_AUTO_SYNC_ENABLED, Some(lower)));
    }

    if let Some(val) = req.weekly_digest_day {
        let day = parse_weekday(val.trim()).map_err(ApiError::BadRequest)?;
        updates.push((
            KEY_WEEKLY_DIGEST_DAY,
            Some(canonical_weekday(day).to_string()),
        ));
    }

    if let Some(val) = req.weekly_digest_time {
        let time = parse_hh_mm(val.trim()).map_err(ApiError::BadRequest)?;
        updates.push((
            KEY_WEEKLY_DIGEST_TIME,
            Some(time.format("%H:%M").to_string()),
        ));
    }

    if let Some(val) = req.weekly_digest_timezone {
        let trimmed = val.trim();
        let tz = parse_timezone(trimmed).map_err(ApiError::BadRequest)?;
        updates.push((KEY_WEEKLY_DIGEST_TIMEZONE, Some(tz.name().to_string())));
    }

    if let Some(val) = req.weekly_digest_horizon_days {
        let days: i64 = val.trim().parse().map_err(|_| {
            ApiError::BadRequest("weekly_digest_horizon_days must be an integer".into())
        })?;
        if !(1..=90).contains(&days) {
            return Err(ApiError::BadRequest(
                "weekly_digest_horizon_days must be between 1 and 90".into(),
            ));
        }
        updates.push((KEY_WEEKLY_DIGEST_HORIZON_DAYS, Some(days.to_string())));
    }

    if let Some(val) = req.catalyst_lead_days {
        let trimmed = val.trim();
        let parsed: Result<Vec<i64>, _> = trimmed
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().parse::<i64>())
            .collect();
        let mut days = parsed.map_err(|_| {
            ApiError::BadRequest("catalyst_lead_days must be comma-separated integers".into())
        })?;
        if days.is_empty() || days.iter().any(|&d| !(0..=365).contains(&d)) {
            return Err(ApiError::BadRequest(
                "catalyst_lead_days values must be between 0 and 365".into(),
            ));
        }
        days.sort_unstable_by_key(|&d| std::cmp::Reverse(d));
        days.dedup();
        let canonical = days
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        updates.push((KEY_CATALYST_LEAD_DAYS, Some(canonical)));
    }

    if let Some(val) = req.runway_warning_months {
        let d = Decimal::from_str(val.trim())
            .map_err(|_| ApiError::BadRequest("runway_warning_months must be a number".into()))?;
        if d <= Decimal::ZERO || d > Decimal::from(120) {
            return Err(ApiError::BadRequest(
                "runway_warning_months must be > 0 and <= 120".into(),
            ));
        }
        updates.push((KEY_RUNWAY_WARNING_MONTHS, Some(d.to_string())));
    }

    if let Some(val) = req.price_spike_held_pct {
        let d = Decimal::from_str(val.trim())
            .map_err(|_| ApiError::BadRequest("price_spike_held_pct must be a number".into()))?;
        if d <= Decimal::ZERO || d > Decimal::from(500) {
            return Err(ApiError::BadRequest(
                "price_spike_held_pct must be > 0 and <= 500".into(),
            ));
        }
        updates.push((KEY_PRICE_SPIKE_HELD_PCT, Some(d.to_string())));
    }

    if let Some(val) = req.price_spike_watch_pct {
        let d = Decimal::from_str(val.trim())
            .map_err(|_| ApiError::BadRequest("price_spike_watch_pct must be a number".into()))?;
        if d <= Decimal::ZERO || d > Decimal::from(500) {
            return Err(ApiError::BadRequest(
                "price_spike_watch_pct must be > 0 and <= 500".into(),
            ));
        }
        updates.push((KEY_PRICE_SPIKE_WATCH_PCT, Some(d.to_string())));
    }

    if let Some(val) = req.pr_keywords {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            updates.push((KEY_PR_KEYWORDS, None));
        } else {
            let tokens: Vec<&str> = trimmed
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if tokens.is_empty() {
                return Err(ApiError::BadRequest(
                    "pr_keywords must contain at least one keyword (or leave empty to reset to defaults)".into(),
                ));
            }
            updates.push((KEY_PR_KEYWORDS, Some(tokens.join(","))));
        }
    }

    let store = state.lock_store()?;
    store.apply_settings_batch(&updates)?;
    let db_settings = store.list_settings()?;
    Ok(Json(build_settings_response(&db_settings)))
}

fn resolved_setting_field(
    db: &HashMap<String, String>,
    db_key: &str,
    env_key: &str,
    effective_value: String,
) -> SettingFieldResponse {
    let env_override = read_non_empty_env(env_key).is_some();
    let is_set = env_override || db.get(db_key).is_some_and(|s| !s.trim().is_empty());
    SettingFieldResponse {
        value: effective_value,
        env_override,
        is_set,
    }
}

fn build_settings_response(db: &HashMap<String, String>) -> AppSettingsResponse {
    let resolved = ResolvedAlertSettings::from_db(db);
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

    let lead_days_str = resolved
        .catalyst_lead_days
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");

    AppSettingsResponse {
        sec_user_agent,
        openfigi_api_key,
        poller_enabled: resolved_setting_field(
            db,
            KEY_POLLER_ENABLED,
            ENV_POLLER_ENABLED,
            resolved.poller_enabled.to_string(),
        ),
        intraday_interval_minutes: resolved_setting_field(
            db,
            KEY_INTRADAY_INTERVAL_MINUTES,
            ENV_INTRADAY_INTERVAL_MINUTES,
            resolved.intraday_interval_minutes.to_string(),
        ),
        trials_interval_hours: resolved_setting_field(
            db,
            KEY_TRIALS_INTERVAL_HOURS,
            ENV_TRIALS_INTERVAL_HOURS,
            resolved.trials_interval_hours.to_string(),
        ),
        sec_auto_sync_enabled: resolved_setting_field(
            db,
            KEY_SEC_AUTO_SYNC_ENABLED,
            ENV_SEC_AUTO_SYNC_ENABLED,
            resolved.sec_auto_sync_enabled.to_string(),
        ),
        sec_held_interval_hours: resolved_setting_field(
            db,
            KEY_SEC_HELD_INTERVAL_HOURS,
            ENV_SEC_HELD_INTERVAL_HOURS,
            resolved.sec_held_interval_hours.to_string(),
        ),
        sec_watch_interval_hours: resolved_setting_field(
            db,
            KEY_SEC_WATCH_INTERVAL_HOURS,
            ENV_SEC_WATCH_INTERVAL_HOURS,
            resolved.sec_watch_interval_hours.to_string(),
        ),
        funds_auto_sync_enabled: resolved_setting_field(
            db,
            KEY_FUNDS_AUTO_SYNC_ENABLED,
            ENV_FUNDS_AUTO_SYNC_ENABLED,
            resolved.funds_auto_sync_enabled.to_string(),
        ),
        weekly_digest_day: resolved_setting_field(
            db,
            KEY_WEEKLY_DIGEST_DAY,
            ENV_WEEKLY_DIGEST_DAY,
            parse_weekday(&resolved.weekly_digest_day)
                .map(|d| canonical_weekday(d).to_string())
                .unwrap_or_else(|_| "monday".to_string()),
        ),
        weekly_digest_time: resolved_setting_field(
            db,
            KEY_WEEKLY_DIGEST_TIME,
            ENV_WEEKLY_DIGEST_TIME,
            parse_hh_mm(&resolved.weekly_digest_time)
                .map(|t| t.format("%H:%M").to_string())
                .unwrap_or_else(|_| "08:00".to_string()),
        ),
        weekly_digest_timezone: resolved_setting_field(
            db,
            KEY_WEEKLY_DIGEST_TIMEZONE,
            ENV_WEEKLY_DIGEST_TIMEZONE,
            parse_timezone(&resolved.weekly_digest_timezone)
                .map(|tz| tz.name().to_string())
                .unwrap_or_else(|_| "UTC".to_string()),
        ),
        weekly_digest_horizon_days: resolved_setting_field(
            db,
            KEY_WEEKLY_DIGEST_HORIZON_DAYS,
            ENV_WEEKLY_DIGEST_HORIZON_DAYS,
            resolved.weekly_digest_horizon_days.to_string(),
        ),
        catalyst_lead_days: resolved_setting_field(
            db,
            KEY_CATALYST_LEAD_DAYS,
            ENV_CATALYST_LEAD_DAYS,
            lead_days_str,
        ),
        runway_warning_months: resolved_setting_field(
            db,
            KEY_RUNWAY_WARNING_MONTHS,
            ENV_RUNWAY_WARNING_MONTHS,
            resolved.runway_warning_months.to_string(),
        ),
        price_spike_held_pct: resolved_setting_field(
            db,
            KEY_PRICE_SPIKE_HELD_PCT,
            ENV_PRICE_SPIKE_HELD_PCT,
            resolved.price_spike_held_pct.to_string(),
        ),
        price_spike_watch_pct: resolved_setting_field(
            db,
            KEY_PRICE_SPIKE_WATCH_PCT,
            ENV_PRICE_SPIKE_WATCH_PCT,
            resolved.price_spike_watch_pct.to_string(),
        ),
        pr_keywords: resolved_setting_field(
            db,
            KEY_PR_KEYWORDS,
            ENV_PR_KEYWORDS,
            resolved.pr_keywords.join(","),
        ),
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
