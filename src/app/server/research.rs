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

use super::{
    ApiError, AppState, deleted_or_404, deserialize_double_option, ensure_asset, opt_trimmed,
    require_row,
};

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
    ensure_asset(&store, asset_id)?;
    Ok(Json(ThesisResponse {
        asset_id,
        thesis: store.get_thesis(asset_id)?,
    }))
}

pub(super) async fn put_thesis<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<UpsertThesisRequest>,
) -> Result<Json<AssetThesis>, ApiError> {
    let fair_value = parse_optional_positive_decimal(req.fair_value.as_deref(), "fair_value")?;
    let store = state.lock_store()?;
    ensure_asset(&store, asset_id)?;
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
    if let Some(raw) = program_id {
        let pid = DrugProgramId::from_str(raw)
            .map_err(|_| ApiError::BadRequest(format!("invalid program_id '{raw}'")))?;
        let prog = store
            .get_drug_program(pid)?
            .ok_or_else(|| ApiError::BadRequest(format!("program {pid} not found")))?;
        if prog.asset_id != asset_id {
            return Err(ApiError::BadRequest(
                "program_id belongs to a different asset".into(),
            ));
        }
    }
    if let Some(raw) = catalyst_id {
        let cid = CatalystId::from_str(raw).map_err(|_| {
            ApiError::BadRequest(format!("invalid catalyst_id '{cid_raw}'", cid_raw = raw))
        })?;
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
    ensure_asset(&store, asset_id)?;
    Ok(Json(store.list_research_notes(asset_id, category)?))
}

pub(super) async fn create_note<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<CreateNoteRequest>,
) -> Result<(StatusCode, Json<ResearchNote>), ApiError> {
    let title = opt_trimmed(Some(&req.title))
        .ok_or_else(|| ApiError::BadRequest("note title cannot be empty".into()))?;
    let store = state.lock_store()?;
    ensure_asset(&store, asset_id)?;
    let filing_accession = opt_trimmed(req.filing_accession.as_deref());
    let program_id = opt_trimmed(req.program_id.as_deref());
    let catalyst_id = opt_trimmed(req.catalyst_id.as_deref());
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
        title,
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
    let mut note = require_row(store.get_research_note(note_id)?, "research note", note_id)?;
    if let Some(d) = req.note_date {
        note.note_date = d;
    }
    if let Some(c) = req.category {
        note.category = c;
    }
    if let Some(title) = req.title {
        note.title = opt_trimmed(Some(&title))
            .ok_or_else(|| ApiError::BadRequest("note title cannot be empty".into()))?;
    }
    if let Some(body) = req.body_md {
        note.body_md = body;
    }
    if let Some(acc) = req.filing_accession {
        note.filing_accession = opt_trimmed(acc.as_deref());
    }
    let next_pid = req
        .program_id
        .map(|p| opt_trimmed(p.as_deref()))
        .unwrap_or_else(|| note.program_id.clone());
    let next_cid = req
        .catalyst_id
        .map(|c| opt_trimmed(c.as_deref()))
        .unwrap_or_else(|| note.catalyst_id.clone());
    validate_note_links(
        &store,
        note.asset_id,
        next_pid.as_deref(),
        next_cid.as_deref(),
    )?;
    note.program_id = next_pid;
    note.catalyst_id = next_cid;
    note.updated_at = Utc::now();
    store.upsert_research_note(&note)?;
    Ok(Json(note))
}

pub(super) async fn delete_note<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(note_id): Path<ResearchNoteId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    deleted_or_404(
        store.delete_research_note(note_id)?,
        "research note",
        note_id,
    )
}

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
    ensure_asset(&store, asset_id)?;
    Ok(Json(store.list_analyst_ratings(asset_id)?))
}

pub(super) async fn create_analyst_rating<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<CreateAnalystRatingRequest>,
) -> Result<(StatusCode, Json<AnalystRating>), ApiError> {
    let firm = opt_trimmed(Some(&req.firm))
        .ok_or_else(|| ApiError::BadRequest("analyst firm cannot be empty".into()))?;
    let rating = opt_trimmed(Some(&req.rating))
        .ok_or_else(|| ApiError::BadRequest("rating label cannot be empty".into()))?;
    let price_target =
        parse_optional_positive_decimal(req.price_target.as_deref(), "price_target")?;
    let prior_price_target =
        parse_optional_positive_decimal(req.prior_price_target.as_deref(), "prior_price_target")?;

    let store = state.lock_store()?;
    ensure_asset(&store, asset_id)?;
    let now = Utc::now();
    let entry = AnalystRating {
        id: AnalystRatingId::new(),
        asset_id,
        firm,
        rating,
        action: req.action,
        price_target,
        prior_price_target,
        rating_date: req.rating_date.unwrap_or_else(|| now.date_naive()),
        source: "manual".into(),
        external_id: None,
        notes: opt_trimmed(req.notes.as_deref()),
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
    deleted_or_404(
        store.delete_analyst_rating(rating_id)?,
        "analyst rating",
        rating_id,
    )
}

#[derive(Serialize)]
pub(super) struct ResearchOverviewRow {
    asset: Asset,
    thesis: Option<AssetThesis>,
    note_count: usize,
    analyst_rating_count: usize,
    quote: Option<QuoteSummary>,
    fundamentals: Option<AssetFundamentals>,
}

pub(super) async fn get_research_overview<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<ResearchOverviewRow>>, ApiError> {
    let store = state.lock_store()?;
    let note_counts = store.count_research_notes_by_asset()?;
    let rating_counts = store.count_analyst_ratings_by_asset()?;
    let mut thesis_map: HashMap<AssetId, AssetThesis> = store
        .list_theses()?
        .into_iter()
        .map(|t| (t.asset_id, t))
        .collect();
    let mut covered: HashSet<AssetId> = thesis_map.keys().copied().collect();
    covered.extend(note_counts.keys().copied());
    covered.extend(rating_counts.keys().copied());

    let assets = store.list_assets()?;
    let symbols: Vec<_> = assets
        .iter()
        .filter(|a| covered.contains(&a.id()))
        .map(|a| a.market_symbol().trim().to_ascii_uppercase())
        .collect();
    let quote_map = store.list_cached_quotes_by_symbols(&symbols)?;
    let fund_map = store.list_cached_fundamentals_by_symbols(&symbols)?;

    let mut rows: Vec<_> = assets
        .into_iter()
        .filter(|a| covered.contains(&a.id()))
        .map(|asset| {
            let id = asset.id();
            let sym = asset.market_symbol().trim().to_ascii_uppercase();
            ResearchOverviewRow {
                quote: quote_map.get(&sym).cloned(),
                fundamentals: fund_map.get(&sym).cloned(),
                thesis: thesis_map.remove(&id),
                note_count: note_counts.get(&id).copied().unwrap_or(0),
                analyst_rating_count: rating_counts.get(&id).copied().unwrap_or(0),
                asset,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.thesis
            .as_ref()
            .map(|t| t.updated_at)
            .cmp(&a.thesis.as_ref().map(|t| t.updated_at))
            .then_with(|| a.asset.ticker().as_str().cmp(b.asset.ticker().as_str()))
    });
    Ok(Json(rows))
}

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
    Ok(Json(build_settings_response(&store.list_settings()?)))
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

fn parse_bool_setting(
    raw: Option<String>,
    key: &'static str,
    name: &str,
    out: &mut Vec<(&'static str, Option<String>)>,
) -> Result<(), ApiError> {
    if let Some(val) = raw {
        let lower = val.trim().to_ascii_lowercase();
        if !matches!(lower.as_str(), "true" | "false") {
            return Err(ApiError::BadRequest(format!(
                "{name} must be 'true' or 'false'"
            )));
        }
        out.push((key, Some(lower)));
    }
    Ok(())
}

fn parse_u64_setting(
    raw: Option<String>,
    key: &'static str,
    name: &str,
    min: u64,
    max: u64,
    out: &mut Vec<(&'static str, Option<String>)>,
) -> Result<(), ApiError> {
    if let Some(val) = raw {
        let n: u64 = val
            .trim()
            .parse()
            .map_err(|_| ApiError::BadRequest(format!("{name} must be an integer")))?;
        if !(min..=max).contains(&n) {
            return Err(ApiError::BadRequest(format!(
                "{name} must be between {min} and {max}"
            )));
        }
        out.push((key, Some(n.to_string())));
    }
    Ok(())
}

fn parse_dec_setting(
    raw: Option<String>,
    key: &'static str,
    name: &str,
    max: i64,
    out: &mut Vec<(&'static str, Option<String>)>,
) -> Result<(), ApiError> {
    if let Some(val) = raw {
        let d = Decimal::from_str(val.trim())
            .map_err(|_| ApiError::BadRequest(format!("{name} must be a number")))?;
        if d <= Decimal::ZERO || d > Decimal::from(max) {
            return Err(ApiError::BadRequest(format!(
                "{name} must be > 0 and <= {max}"
            )));
        }
        out.push((key, Some(d.to_string())));
    }
    Ok(())
}

pub(super) async fn put_settings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<UpdateSettingsRequest>,
) -> Result<Json<AppSettingsResponse>, ApiError> {
    let mut updates: Vec<(&'static str, Option<String>)> = Vec::new();
    if let Some(raw_ua) = req.sec_user_agent {
        match opt_trimmed(Some(&raw_ua)) {
            None => updates.push((KEY_SEC_USER_AGENT, None)),
            Some(ua) => {
                validate_sec_user_agent(&ua)?;
                updates.push((KEY_SEC_USER_AGENT, Some(ua)));
            }
        }
    }
    if let Some(raw_key) = req.openfigi_api_key {
        let t = raw_key.trim();
        if t.is_empty() {
            updates.push((KEY_OPENFIGI_API_KEY, None));
        } else if !t.starts_with("****") {
            if t.chars().any(char::is_control) {
                return Err(ApiError::BadRequest(
                    "openfigi_api_key contains invalid control characters".into(),
                ));
            }
            updates.push((KEY_OPENFIGI_API_KEY, Some(t.to_string())));
        }
    }

    parse_bool_setting(
        req.poller_enabled,
        KEY_POLLER_ENABLED,
        "poller_enabled",
        &mut updates,
    )?;
    parse_u64_setting(
        req.intraday_interval_minutes,
        KEY_INTRADAY_INTERVAL_MINUTES,
        "intraday_interval_minutes",
        5,
        1440,
        &mut updates,
    )?;
    parse_u64_setting(
        req.trials_interval_hours,
        KEY_TRIALS_INTERVAL_HOURS,
        "trials_interval_hours",
        1,
        168,
        &mut updates,
    )?;
    parse_bool_setting(
        req.sec_auto_sync_enabled,
        KEY_SEC_AUTO_SYNC_ENABLED,
        "sec_auto_sync_enabled",
        &mut updates,
    )?;
    parse_u64_setting(
        req.sec_held_interval_hours,
        KEY_SEC_HELD_INTERVAL_HOURS,
        "sec_held_interval_hours",
        1,
        24,
        &mut updates,
    )?;
    parse_u64_setting(
        req.sec_watch_interval_hours,
        KEY_SEC_WATCH_INTERVAL_HOURS,
        "sec_watch_interval_hours",
        4,
        168,
        &mut updates,
    )?;
    parse_bool_setting(
        req.funds_auto_sync_enabled,
        KEY_FUNDS_AUTO_SYNC_ENABLED,
        "funds_auto_sync_enabled",
        &mut updates,
    )?;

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
        let tz = parse_timezone(val.trim()).map_err(ApiError::BadRequest)?;
        updates.push((KEY_WEEKLY_DIGEST_TIMEZONE, Some(tz.name().to_string())));
    }
    if let Some(val) = req.weekly_digest_horizon_days {
        let d: i64 = val.trim().parse().map_err(|_| {
            ApiError::BadRequest("weekly_digest_horizon_days must be an integer".into())
        })?;
        if !(1..=90).contains(&d) {
            return Err(ApiError::BadRequest(
                "weekly_digest_horizon_days must be between 1 and 90".into(),
            ));
        }
        updates.push((KEY_WEEKLY_DIGEST_HORIZON_DAYS, Some(d.to_string())));
    }
    if let Some(val) = req.catalyst_lead_days {
        let mut days: Vec<i64> = val
            .trim()
            .split(',')
            .filter_map(|s| opt_trimmed(Some(s)))
            .map(|s| s.parse::<i64>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| {
                ApiError::BadRequest("catalyst_lead_days must be comma-separated integers".into())
            })?;
        if days.is_empty() || days.iter().any(|&d| !(0..=365).contains(&d)) {
            return Err(ApiError::BadRequest(
                "catalyst_lead_days values must be between 0 and 365".into(),
            ));
        }
        days.sort_unstable_by_key(|&d| std::cmp::Reverse(d));
        days.dedup();
        updates.push((
            KEY_CATALYST_LEAD_DAYS,
            Some(
                days.iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            ),
        ));
    }
    parse_dec_setting(
        req.runway_warning_months,
        KEY_RUNWAY_WARNING_MONTHS,
        "runway_warning_months",
        120,
        &mut updates,
    )?;
    parse_dec_setting(
        req.price_spike_held_pct,
        KEY_PRICE_SPIKE_HELD_PCT,
        "price_spike_held_pct",
        500,
        &mut updates,
    )?;
    parse_dec_setting(
        req.price_spike_watch_pct,
        KEY_PRICE_SPIKE_WATCH_PCT,
        "price_spike_watch_pct",
        500,
        &mut updates,
    )?;

    if let Some(val) = req.pr_keywords {
        if val.trim().is_empty() {
            updates.push((KEY_PR_KEYWORDS, None));
        } else {
            let tokens: Vec<_> = val
                .trim()
                .split(',')
                .filter_map(|s| opt_trimmed(Some(s)))
                .collect();
            if tokens.is_empty() {
                return Err(ApiError::BadRequest(
                    "pr_keywords must contain at least one keyword (or leave empty to reset to defaults)".into(),
                ));
            }
            updates.push((KEY_PR_KEYWORDS, Some(tokens.join(","))));
        }
    }

    let db_settings = state.with_store(|store| {
        store.apply_settings_batch(&updates)?;
        Ok(store.list_settings()?)
    })?;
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
    let r = ResolvedAlertSettings::from_db(db);
    let f = |dk, ek, val: String| resolved_setting_field(db, dk, ek, val);
    let sec_user_agent = match read_non_empty_env(ENV_SEC_USER_AGENT) {
        Some(value) => SettingFieldResponse {
            value,
            env_override: true,
            is_set: true,
        },
        None => {
            let value = db.get(KEY_SEC_USER_AGENT).cloned().unwrap_or_default();
            let is_set = !value.is_empty();
            SettingFieldResponse {
                value,
                env_override: false,
                is_set,
            }
        }
    };
    let openfigi_api_key = match read_non_empty_env(ENV_OPENFIGI_API_KEY) {
        Some(v) => SettingFieldResponse {
            value: mask_secret(&v),
            env_override: true,
            is_set: true,
        },
        None => match db.get(KEY_OPENFIGI_API_KEY) {
            Some(s) if !s.is_empty() => SettingFieldResponse {
                value: mask_secret(s),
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
        poller_enabled: f(
            KEY_POLLER_ENABLED,
            ENV_POLLER_ENABLED,
            r.poller_enabled.to_string(),
        ),
        intraday_interval_minutes: f(
            KEY_INTRADAY_INTERVAL_MINUTES,
            ENV_INTRADAY_INTERVAL_MINUTES,
            r.intraday_interval_minutes.to_string(),
        ),
        trials_interval_hours: f(
            KEY_TRIALS_INTERVAL_HOURS,
            ENV_TRIALS_INTERVAL_HOURS,
            r.trials_interval_hours.to_string(),
        ),
        sec_auto_sync_enabled: f(
            KEY_SEC_AUTO_SYNC_ENABLED,
            ENV_SEC_AUTO_SYNC_ENABLED,
            r.sec_auto_sync_enabled.to_string(),
        ),
        sec_held_interval_hours: f(
            KEY_SEC_HELD_INTERVAL_HOURS,
            ENV_SEC_HELD_INTERVAL_HOURS,
            r.sec_held_interval_hours.to_string(),
        ),
        sec_watch_interval_hours: f(
            KEY_SEC_WATCH_INTERVAL_HOURS,
            ENV_SEC_WATCH_INTERVAL_HOURS,
            r.sec_watch_interval_hours.to_string(),
        ),
        funds_auto_sync_enabled: f(
            KEY_FUNDS_AUTO_SYNC_ENABLED,
            ENV_FUNDS_AUTO_SYNC_ENABLED,
            r.funds_auto_sync_enabled.to_string(),
        ),
        weekly_digest_day: f(
            KEY_WEEKLY_DIGEST_DAY,
            ENV_WEEKLY_DIGEST_DAY,
            parse_weekday(&r.weekly_digest_day)
                .map(|d| canonical_weekday(d).into())
                .unwrap_or_else(|_| "monday".into()),
        ),
        weekly_digest_time: f(
            KEY_WEEKLY_DIGEST_TIME,
            ENV_WEEKLY_DIGEST_TIME,
            parse_hh_mm(&r.weekly_digest_time)
                .map(|t| t.format("%H:%M").to_string())
                .unwrap_or_else(|_| "08:00".into()),
        ),
        weekly_digest_timezone: f(
            KEY_WEEKLY_DIGEST_TIMEZONE,
            ENV_WEEKLY_DIGEST_TIMEZONE,
            parse_timezone(&r.weekly_digest_timezone)
                .map(|tz| tz.name().into())
                .unwrap_or_else(|_| "UTC".into()),
        ),
        weekly_digest_horizon_days: f(
            KEY_WEEKLY_DIGEST_HORIZON_DAYS,
            ENV_WEEKLY_DIGEST_HORIZON_DAYS,
            r.weekly_digest_horizon_days.to_string(),
        ),
        catalyst_lead_days: f(
            KEY_CATALYST_LEAD_DAYS,
            ENV_CATALYST_LEAD_DAYS,
            r.catalyst_lead_days
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        ),
        runway_warning_months: f(
            KEY_RUNWAY_WARNING_MONTHS,
            ENV_RUNWAY_WARNING_MONTHS,
            r.runway_warning_months.to_string(),
        ),
        price_spike_held_pct: f(
            KEY_PRICE_SPIKE_HELD_PCT,
            ENV_PRICE_SPIKE_HELD_PCT,
            r.price_spike_held_pct.to_string(),
        ),
        price_spike_watch_pct: f(
            KEY_PRICE_SPIKE_WATCH_PCT,
            ENV_PRICE_SPIKE_WATCH_PCT,
            r.price_spike_watch_pct.to_string(),
        ),
        pr_keywords: f(KEY_PR_KEYWORDS, ENV_PR_KEYWORDS, r.pr_keywords.join(",")),
    }
}

fn read_non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().and_then(|s| opt_trimmed(Some(&s)))
}

fn validate_sec_user_agent(ua: &str) -> Result<(), ApiError> {
    if ua.chars().any(char::is_control) {
        return Err(ApiError::BadRequest(
            "SEC User-Agent must not contain control characters".into(),
        ));
    }
    if !ua.contains('@') || !ua.contains('.') {
        return Err(ApiError::BadRequest(
            "SEC EDGAR requires a contact email in User-Agent (e.g. 'TomeResearch you@example.com')".into(),
        ));
    }
    Ok(())
}

fn mask_secret(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 4 {
        return "****".into();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("****{tail}")
}

fn parse_optional_positive_decimal(
    raw: Option<&str>,
    field: &str,
) -> Result<Option<Decimal>, ApiError> {
    let Some(text) = opt_trimmed(raw) else {
        return Ok(None);
    };
    let val = Decimal::from_str(&text)
        .map_err(|_| ApiError::BadRequest(format!("invalid decimal for `{field}`: '{text}'")))?;
    if val <= Decimal::ZERO {
        return Err(ApiError::BadRequest(format!(
            "`{field}` must be greater than zero"
        )));
    }
    Ok(Some(val))
}
