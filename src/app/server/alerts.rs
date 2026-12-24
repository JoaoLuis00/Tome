use std::collections::HashMap;
use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::app::poller::{
    AlertCheckReport, PressReleaseSyncError, PressReleaseSyncReport, SYNC_KIND_PRESS_RELEASES,
    WeeklyDigestReport, build_asset_dossier, run_alert_check, run_weekly_digest,
    sync_asset_press_releases,
};
use crate::app::storage::AlertFilter;
use crate::domain::alerts::{
    AlertKind, AlertPolicy, AlertScope, AssetFeed, NotificationChannel, NotificationChannelKind,
    PressRelease, ResearchAlert, mask_channel_config, merge_channel_config_secrets,
    validate_channel_config, validate_public_http_url,
};
use crate::engine::dossier::render_dossier_markdown;
use crate::ids::{AssetId, NotificationChannelId, ResearchAlertId};
use crate::market_data::MarketDataProvider;

use super::{
    ApiError, AppState, deleted_or_404, ensure_asset, opt_trimmed, require_asset, require_row,
};

#[derive(Deserialize, Default)]
pub(super) struct PressReleasesQuery {
    limit: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct AssetPressReleasesResponse {
    asset_id: AssetId,
    ir_rss_url: Option<String>,
    last_pr_synced_at: Option<chrono::DateTime<Utc>>,
    press_releases: Vec<PressRelease>,
}

pub(super) async fn list_press_releases<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Query(q): Query<PressReleasesQuery>,
) -> Result<Json<AssetPressReleasesResponse>, ApiError> {
    let store = state.lock_store()?;
    ensure_asset(&store, asset_id)?;
    let feed = store.get_asset_feed(asset_id)?;
    let press_releases = store.list_press_releases(asset_id, q.limit.unwrap_or(50).min(200))?;
    Ok(Json(AssetPressReleasesResponse {
        asset_id,
        ir_rss_url: feed.as_ref().and_then(|f| f.ir_rss_url.clone()),
        last_pr_synced_at: feed.and_then(|f| f.last_pr_synced_at),
        press_releases,
    }))
}

pub(super) async fn sync_press_releases<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<PressReleaseSyncReport>, ApiError> {
    let _guard = state.try_begin_sync(asset_id, SYNC_KIND_PRESS_RELEASES)?;
    let asset = state.with_store(|s| require_asset(s, asset_id))?;
    sync_asset_press_releases(
        state.store_arc(),
        state.research_services(),
        state.notifier(),
        &asset,
        true,
    )
    .await
    .map(Json)
    .map_err(|e| match e {
        PressReleaseSyncError::Provider(msg) => ApiError::BadGateway(msg),
        PressReleaseSyncError::Storage(msg) => ApiError::Internal(msg),
    })
}

#[derive(Deserialize)]
pub(super) struct UpdateFeedRequest {
    ir_rss_url: Option<String>,
}

pub(super) async fn get_asset_feed<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<AssetFeed>, ApiError> {
    let store = state.lock_store()?;
    ensure_asset(&store, asset_id)?;
    Ok(Json(store.get_asset_feed(asset_id)?.unwrap_or(AssetFeed {
        asset_id,
        ir_rss_url: None,
        last_pr_synced_at: None,
        updated_at: Utc::now(),
    })))
}

pub(super) async fn put_asset_feed<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<UpdateFeedRequest>,
) -> Result<Json<AssetFeed>, ApiError> {
    let validated = opt_trimmed(req.ir_rss_url.as_deref())
        .map(|raw| validate_public_http_url(&raw).map_err(ApiError::BadRequest))
        .transpose()?;
    let store = state.lock_store()?;
    ensure_asset(&store, asset_id)?;
    Ok(Json(
        store.upsert_asset_feed(asset_id, validated.as_deref())?,
    ))
}

#[derive(Deserialize, Default)]
pub(super) struct ListAlertsQuery {
    unread_only: Option<bool>,
    kind: Option<String>,
    scope: Option<String>,
    asset_id: Option<AssetId>,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct AlertRowResponse {
    #[serde(flatten)]
    alert: ResearchAlert,
    ticker: Option<String>,
    fund_name: Option<String>,
}

#[derive(Serialize)]
pub(super) struct AlertsListResponse {
    unread_count: usize,
    alerts: Vec<AlertRowResponse>,
}

pub(super) async fn list_alerts<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(q): Query<ListAlertsQuery>,
) -> Result<Json<AlertsListResponse>, ApiError> {
    let kind = opt_trimmed(q.kind.as_deref())
        .map(|s| AlertKind::from_str(&s).map_err(ApiError::BadRequest))
        .transpose()?;
    let scope = opt_trimmed(q.scope.as_deref())
        .map(|s| AlertScope::from_str(&s).map_err(ApiError::BadRequest))
        .transpose()?;

    let store = state.lock_store()?;
    let unread_count = store.count_unread_alerts()?;
    let rows = store.list_research_alerts(&AlertFilter {
        unread_only: q.unread_only.unwrap_or(false),
        kind,
        scope,
        asset_id: q.asset_id,
        limit: q.limit,
    })?;
    let tickers: HashMap<AssetId, String> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a.ticker().as_str().to_string()))
        .collect();
    let funds: HashMap<_, String> = store
        .list_tracked_funds()?
        .into_iter()
        .map(|f| (f.id, opt_trimmed(Some(&f.short_name)).unwrap_or(f.name)))
        .collect();
    let alerts = rows
        .into_iter()
        .map(|alert| AlertRowResponse {
            ticker: alert.asset_id.and_then(|id| tickers.get(&id).cloned()),
            fund_name: alert.fund_id.and_then(|id| funds.get(&id).cloned()),
            alert,
        })
        .collect();
    Ok(Json(AlertsListResponse {
        unread_count,
        alerts,
    }))
}

#[derive(Serialize)]
pub(super) struct MarkReadResponse {
    marked: usize,
    unread_count: usize,
}

pub(super) async fn mark_alert_read<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<ResearchAlertId>,
) -> Result<Json<MarkReadResponse>, ApiError> {
    let store = state.lock_store()?;
    if !store.mark_alert_read(id)? {
        return Err(ApiError::NotFound(format!("alert {id} not found")));
    }
    Ok(Json(MarkReadResponse {
        marked: 1,
        unread_count: store.count_unread_alerts()?,
    }))
}

pub(super) async fn mark_all_alerts_read<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<MarkReadResponse>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(MarkReadResponse {
        marked: store.mark_all_alerts_read()?,
        unread_count: 0,
    }))
}

#[derive(Deserialize)]
pub(super) struct CheckAlertsRequest {
    #[serde(default)]
    notify: bool,
    #[serde(default = "default_true")]
    sync_feeds: bool,
}

fn default_true() -> bool {
    true
}

pub(super) async fn check_alerts<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    body: Option<Json<CheckAlertsRequest>>,
) -> Result<Json<AlertCheckReport>, ApiError> {
    let req = body.map(|Json(b)| b).unwrap_or(CheckAlertsRequest {
        notify: false,
        sync_feeds: true,
    });
    Ok(Json(
        run_alert_check(&state, req.notify, req.sync_feeds)
            .await
            .map_err(ApiError::Internal)?,
    ))
}

#[derive(Deserialize, Default)]
pub(super) struct DigestQuery {
    days: Option<i64>,
}

fn validate_digest_days(days: Option<i64>) -> Result<Option<i64>, ApiError> {
    if days.is_some_and(|d| !(1..=90).contains(&d)) {
        return Err(ApiError::BadRequest("days must be between 1 and 90".into()));
    }
    Ok(days)
}

async fn digest_inner<P: MarketDataProvider>(
    state: AppState<P>,
    q: DigestQuery,
    notify: bool,
) -> Result<Json<WeeklyDigestReport>, ApiError> {
    let days = validate_digest_days(q.days)?;
    Ok(Json(
        run_weekly_digest(state.store_arc(), state.notifier(), days, notify, None)
            .await
            .map_err(ApiError::Internal)?,
    ))
}

pub(super) async fn preview_weekly_digest<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(q): Query<DigestQuery>,
) -> Result<Json<WeeklyDigestReport>, ApiError> {
    digest_inner(state, q, false).await
}

pub(super) async fn send_weekly_digest<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Query(q): Query<DigestQuery>,
) -> Result<Json<WeeklyDigestReport>, ApiError> {
    digest_inner(state, q, true).await
}

#[derive(Serialize)]
pub(super) struct AlertPoliciesResponse {
    policies: Vec<AlertPolicy>,
}

#[derive(Deserialize)]
pub(super) struct UpdateAlertPoliciesRequest {
    policies: Vec<AlertPolicy>,
}

pub(super) async fn get_alert_policies<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<AlertPoliciesResponse>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(AlertPoliciesResponse {
        policies: store.list_alert_policies()?,
    }))
}

pub(super) async fn put_alert_policies<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<UpdateAlertPoliciesRequest>,
) -> Result<Json<AlertPoliciesResponse>, ApiError> {
    let store = state.lock_store()?;
    store.upsert_alert_policies(&req.policies)?;
    Ok(Json(AlertPoliciesResponse {
        policies: store.list_alert_policies()?,
    }))
}

fn mask_channel(mut ch: NotificationChannel) -> NotificationChannel {
    ch.config_json = mask_channel_config(ch.kind, &ch.config_json);
    ch
}

pub(super) async fn list_notification_channels<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<NotificationChannel>>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(
        store
            .list_notification_channels()?
            .into_iter()
            .map(mask_channel)
            .collect(),
    ))
}

#[derive(Deserialize)]
pub(super) struct CreateChannelRequest {
    name: String,
    kind: NotificationChannelKind,
    config_json: String,
    #[serde(default = "default_true")]
    enabled: bool,
}

pub(super) async fn create_notification_channel<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreateChannelRequest>,
) -> Result<(StatusCode, Json<NotificationChannel>), ApiError> {
    let name = opt_trimmed(Some(&req.name))
        .ok_or_else(|| ApiError::BadRequest("channel name must not be empty".into()))?;
    let validated =
        validate_channel_config(req.kind, &req.config_json).map_err(ApiError::BadRequest)?;
    let store = state.lock_store()?;
    let ch = store.create_notification_channel(&name, req.kind, &validated, req.enabled)?;
    Ok((StatusCode::CREATED, Json(mask_channel(ch))))
}

#[derive(Deserialize)]
pub(super) struct UpdateChannelRequest {
    name: Option<String>,
    config_json: Option<String>,
    enabled: Option<bool>,
}

pub(super) async fn update_notification_channel<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<NotificationChannelId>,
    Json(req): Json<UpdateChannelRequest>,
) -> Result<Json<NotificationChannel>, ApiError> {
    let store = state.lock_store()?;
    let existing = require_row(
        store.get_notification_channel(id)?,
        "notification channel",
        id,
    )?;
    let name = match req.name.as_deref() {
        Some(n) => opt_trimmed(Some(n))
            .ok_or_else(|| ApiError::BadRequest("channel name must not be empty".into()))?,
        None => existing.name.clone(),
    };
    let config_json = match req.config_json {
        Some(incoming) => {
            merge_channel_config_secrets(existing.kind, &existing.config_json, &incoming)
                .map_err(ApiError::BadRequest)?
        }
        None => existing.config_json.clone(),
    };
    let enabled = req.enabled.unwrap_or(existing.enabled);
    let updated = store.update_notification_channel(id, &name, &config_json, enabled)?;
    Ok(Json(mask_channel(require_row(
        updated,
        "notification channel",
        id,
    )?)))
}

pub(super) async fn delete_notification_channel<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<NotificationChannelId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    deleted_or_404(
        store.delete_notification_channel(id)?,
        "notification channel",
        id,
    )
}

#[derive(Serialize)]
pub(super) struct TestChannelResponse {
    ok: bool,
    message: String,
}

pub(super) async fn test_notification_channel<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<NotificationChannelId>,
) -> Result<Json<TestChannelResponse>, ApiError> {
    let channel = state
        .with_store(|s| require_row(s.get_notification_channel(id)?, "notification channel", id))?;
    match state.notifier().send_test(&channel).await {
        Ok(()) => {
            if let Ok(store) = state.lock_store() {
                let _ = store.record_channel_delivery(id, Some(Utc::now()), None);
            }
            Ok(Json(TestChannelResponse {
                ok: true,
                message: format!("Test notification delivered to '{}'", channel.name),
            }))
        }
        Err(err) => {
            if let Ok(store) = state.lock_store() {
                let _ = store.record_channel_delivery(id, None, Some(&err));
            }
            Err(ApiError::BadGateway(err))
        }
    }
}

#[derive(Deserialize, Default)]
pub(super) struct DossierQuery {
    format: Option<String>,
}

fn attachment_response(body: String, ctype: &'static str, filename: &str) -> Response {
    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    if let Ok(val) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, val);
    }
    resp
}

pub(super) async fn export_asset_dossier<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Query(q): Query<DossierQuery>,
) -> Result<Response, ApiError> {
    let dossier = state.with_store(|store| {
        require_row(build_asset_dossier(store, asset_id)?, "asset", asset_id)
    })?;
    let slug: String = dossier
        .asset
        .ticker()
        .as_str()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let date_slug = dossier.generated_at.format("%Y-%m-%d");
    match q
        .format
        .as_deref()
        .unwrap_or("md")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "json" => Ok(attachment_response(
            serde_json::to_string_pretty(&dossier)
                .map_err(|e| ApiError::Internal(e.to_string()))?,
            "application/json; charset=utf-8",
            &format!("{slug}_dossier_{date_slug}.json"),
        )),
        "md" | "markdown" => Ok(attachment_response(
            render_dossier_markdown(&dossier),
            "text/markdown; charset=utf-8",
            &format!("{slug}_dossier_{date_slug}.md"),
        )),
        other => Err(ApiError::BadRequest(format!(
            "unsupported dossier format '{other}': expected 'md' or 'json'"
        ))),
    }
}
