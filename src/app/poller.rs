//! Phase 6E orchestration: resolved alert settings, asset dossier assembly,
//! alert evaluation + push dispatch, weekly digest runner, and dual-cadence
//! background tokio scheduler for `tome serve`.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use rust_decimal::dec;
use serde::Serialize;

use crate::app::notifier::Notifier;
use crate::app::server::{
    AppState, ResearchServices, assemble_asset_program_evidence, compute_asset_runway_from_store,
    extract_cik_info, load_cached_usd_fx_rates, resolve_sec_user_agent, sync_asset_filings_inner,
    sync_fund_inner,
};
use crate::app::storage::{CatalystFilter, LiteratureFilter, StorageError, Store};
use crate::domain::alerts::{
    AlertDeliveryMode, AlertScope, AssetDossier, DEFAULT_CATALYST_LEAD_DAYS,
    DEFAULT_FUNDS_AUTO_SYNC_ENABLED, DEFAULT_INTRADAY_INTERVAL_MINUTES, DEFAULT_POLLER_ENABLED,
    DEFAULT_PR_KEYWORDS, DEFAULT_PRICE_SPIKE_HELD_PCT, DEFAULT_PRICE_SPIKE_WATCH_PCT,
    DEFAULT_RUNWAY_WARNING_MONTHS, DEFAULT_SEC_AUTO_SYNC_ENABLED, DEFAULT_SEC_HELD_INTERVAL_HOURS,
    DEFAULT_SEC_WATCH_INTERVAL_HOURS, DEFAULT_TRIALS_INTERVAL_HOURS, DEFAULT_WEEKLY_DIGEST_DAY,
    DEFAULT_WEEKLY_DIGEST_HORIZON_DAYS, DEFAULT_WEEKLY_DIGEST_TIME, DEFAULT_WEEKLY_DIGEST_TIMEZONE,
    DossierMarketSnapshot, KEY_CATALYST_LEAD_DAYS, KEY_FUNDS_AUTO_SYNC_ENABLED,
    KEY_INTRADAY_INTERVAL_MINUTES, KEY_LAST_WEEKLY_DIGEST_ISO_WEEK, KEY_POLLER_ENABLED,
    KEY_PR_KEYWORDS, KEY_PRICE_SPIKE_HELD_PCT, KEY_PRICE_SPIKE_WATCH_PCT,
    KEY_RUNWAY_WARNING_MONTHS, KEY_SEC_AUTO_SYNC_ENABLED, KEY_SEC_HELD_INTERVAL_HOURS,
    KEY_SEC_WATCH_INTERVAL_HOURS, KEY_TRIALS_INTERVAL_HOURS, KEY_WEEKLY_DIGEST_DAY,
    KEY_WEEKLY_DIGEST_HORIZON_DAYS, KEY_WEEKLY_DIGEST_TIME, KEY_WEEKLY_DIGEST_TIMEZONE,
    NewResearchAlert, PressRelease, ResearchAlert, WeeklyDigest,
};
use crate::domain::asset::Asset;
use crate::domain::catalyst_rubric::DossierRubricSummary;
use crate::domain::clinical_evidence::{DossierReadoutSummary, DossierTranslationalSummary};
use crate::domain::funds::{Fund13fFiling, TrackedFund};
use crate::domain::research::{PROVIDER_SEC_CIK, RunwaySummary};
use crate::domain::target_biology::DossierTargetSummary;
use crate::engine::alerts::{
    AlertEvalConfig, ClassReadThroughPeer, DigestAssetInput, build_weekly_digest,
    evaluate_catalyst_alerts, evaluate_class_read_through_trial_alerts, evaluate_low_runway_alert,
    evaluate_operational_convergence_alerts, evaluate_press_release_alerts,
    evaluate_price_spike_alert, evaluate_sec_filing_alerts, evaluate_trial_shift_alert,
    is_sec_filing_window, is_weekday_et, parse_lead_days, parse_pr_keywords, policy_map,
    render_digest_markdown, should_poll_asset_sec, should_poll_fund_13f, should_send_weekly_digest,
};
use crate::engine::catalyst_rubric::evaluate_catalyst_rubric;
use crate::engine::funds::{
    FundLatestQuarter, compute_fund_quarter_diff, compute_ticker_fund_ownership,
    resolve_effective_quarter_holdings,
};
use crate::engine::operational_forensics::detect_operational_convergence;
use crate::engine::research::{compute_enterprise_value_usd, resolve_pro_forma_market_cap};
use crate::engine::target_biology::summarize_target_biology;
use crate::engine::trial_analysis::apply_trial_hit;
use crate::ids::{AssetId, TrackedFundId};
use crate::market_data::MarketDataProvider;

// ---------------------------------------------------------------------------
// Settings Resolution (DB + TOME_* Env Overrides)
// ---------------------------------------------------------------------------

pub const ENV_POLLER_ENABLED: &str = "TOME_POLLER_ENABLED";
pub const ENV_INTRADAY_INTERVAL_MINUTES: &str = "TOME_INTRADAY_INTERVAL_MINUTES";
pub const ENV_TRIALS_INTERVAL_HOURS: &str = "TOME_TRIALS_INTERVAL_HOURS";
pub const ENV_SEC_AUTO_SYNC_ENABLED: &str = "TOME_SEC_AUTO_SYNC_ENABLED";
pub const ENV_SEC_HELD_INTERVAL_HOURS: &str = "TOME_SEC_HELD_INTERVAL_HOURS";
pub const ENV_SEC_WATCH_INTERVAL_HOURS: &str = "TOME_SEC_WATCH_INTERVAL_HOURS";
pub const ENV_FUNDS_AUTO_SYNC_ENABLED: &str = "TOME_FUNDS_AUTO_SYNC_ENABLED";
pub const ENV_WEEKLY_DIGEST_DAY: &str = "TOME_WEEKLY_DIGEST_DAY";
pub const ENV_WEEKLY_DIGEST_TIME: &str = "TOME_WEEKLY_DIGEST_TIME";
pub const ENV_WEEKLY_DIGEST_TIMEZONE: &str = "TOME_WEEKLY_DIGEST_TIMEZONE";
pub const ENV_WEEKLY_DIGEST_HORIZON_DAYS: &str = "TOME_WEEKLY_DIGEST_HORIZON_DAYS";
pub const ENV_CATALYST_LEAD_DAYS: &str = "TOME_CATALYST_LEAD_DAYS";
pub const ENV_RUNWAY_WARNING_MONTHS: &str = "TOME_RUNWAY_WARNING_MONTHS";
pub const ENV_PRICE_SPIKE_HELD_PCT: &str = "TOME_PRICE_SPIKE_HELD_PCT";
pub const ENV_PRICE_SPIKE_WATCH_PCT: &str = "TOME_PRICE_SPIKE_WATCH_PCT";
pub const ENV_PR_KEYWORDS: &str = "TOME_PR_KEYWORDS";

#[derive(Debug, Clone)]
pub struct ResolvedAlertSettings {
    pub poller_enabled: bool,
    pub intraday_interval_minutes: u64,
    pub trials_interval_hours: u64,
    pub sec_auto_sync_enabled: bool,
    pub sec_held_interval_hours: u64,
    pub sec_watch_interval_hours: u64,
    pub funds_auto_sync_enabled: bool,
    pub weekly_digest_day: String,
    pub weekly_digest_time: String,
    pub weekly_digest_timezone: String,
    pub weekly_digest_horizon_days: i64,
    pub last_weekly_digest_iso_week: Option<String>,
    pub catalyst_lead_days: Vec<i64>,
    pub runway_warning_months: Decimal,
    pub price_spike_held_pct: Decimal,
    pub price_spike_watch_pct: Decimal,
    pub pr_keywords: Vec<String>,
}

impl ResolvedAlertSettings {
    pub fn from_db(db: &HashMap<String, String>) -> Self {
        let poller_raw = resolve_str(
            db,
            KEY_POLLER_ENABLED,
            ENV_POLLER_ENABLED,
            DEFAULT_POLLER_ENABLED,
        );
        let poller_enabled = matches!(
            poller_raw.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        );
        let intraday_interval_minutes = resolve_str(
            db,
            KEY_INTRADAY_INTERVAL_MINUTES,
            ENV_INTRADAY_INTERVAL_MINUTES,
            DEFAULT_INTRADAY_INTERVAL_MINUTES,
        )
        .parse::<u64>()
        .unwrap_or(20)
        .clamp(5, 1440);
        let trials_interval_hours = resolve_str(
            db,
            KEY_TRIALS_INTERVAL_HOURS,
            ENV_TRIALS_INTERVAL_HOURS,
            DEFAULT_TRIALS_INTERVAL_HOURS,
        )
        .parse::<u64>()
        .unwrap_or(12)
        .clamp(1, 168);
        let sec_auto_raw = resolve_str(
            db,
            KEY_SEC_AUTO_SYNC_ENABLED,
            ENV_SEC_AUTO_SYNC_ENABLED,
            DEFAULT_SEC_AUTO_SYNC_ENABLED,
        );
        let sec_auto_sync_enabled = matches!(
            sec_auto_raw.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        );
        let sec_held_interval_hours = resolve_str(
            db,
            KEY_SEC_HELD_INTERVAL_HOURS,
            ENV_SEC_HELD_INTERVAL_HOURS,
            DEFAULT_SEC_HELD_INTERVAL_HOURS,
        )
        .parse::<u64>()
        .unwrap_or(3)
        .clamp(1, 24);
        let sec_watch_interval_hours = resolve_str(
            db,
            KEY_SEC_WATCH_INTERVAL_HOURS,
            ENV_SEC_WATCH_INTERVAL_HOURS,
            DEFAULT_SEC_WATCH_INTERVAL_HOURS,
        )
        .parse::<u64>()
        .unwrap_or(24)
        .clamp(4, 168);
        let funds_auto_raw = resolve_str(
            db,
            KEY_FUNDS_AUTO_SYNC_ENABLED,
            ENV_FUNDS_AUTO_SYNC_ENABLED,
            DEFAULT_FUNDS_AUTO_SYNC_ENABLED,
        );
        let funds_auto_sync_enabled = matches!(
            funds_auto_raw.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        );
        let weekly_digest_day = resolve_str(
            db,
            KEY_WEEKLY_DIGEST_DAY,
            ENV_WEEKLY_DIGEST_DAY,
            DEFAULT_WEEKLY_DIGEST_DAY,
        );
        let weekly_digest_time = resolve_str(
            db,
            KEY_WEEKLY_DIGEST_TIME,
            ENV_WEEKLY_DIGEST_TIME,
            DEFAULT_WEEKLY_DIGEST_TIME,
        );
        let weekly_digest_timezone = resolve_str(
            db,
            KEY_WEEKLY_DIGEST_TIMEZONE,
            ENV_WEEKLY_DIGEST_TIMEZONE,
            DEFAULT_WEEKLY_DIGEST_TIMEZONE,
        );
        let weekly_digest_horizon_days = resolve_str(
            db,
            KEY_WEEKLY_DIGEST_HORIZON_DAYS,
            ENV_WEEKLY_DIGEST_HORIZON_DAYS,
            DEFAULT_WEEKLY_DIGEST_HORIZON_DAYS,
        )
        .parse::<i64>()
        .unwrap_or(7)
        .clamp(1, 90);
        let last_weekly_digest_iso_week = db
            .get(KEY_LAST_WEEKLY_DIGEST_ISO_WEEK)
            .cloned()
            .filter(|s| !s.trim().is_empty());
        let catalyst_lead_days = parse_lead_days(&resolve_str(
            db,
            KEY_CATALYST_LEAD_DAYS,
            ENV_CATALYST_LEAD_DAYS,
            DEFAULT_CATALYST_LEAD_DAYS,
        ));
        let runway_warning_months = Decimal::from_str(&resolve_str(
            db,
            KEY_RUNWAY_WARNING_MONTHS,
            ENV_RUNWAY_WARNING_MONTHS,
            DEFAULT_RUNWAY_WARNING_MONTHS,
        ))
        .unwrap_or(dec!(12))
        .max(Decimal::ZERO);
        let price_spike_held_pct = Decimal::from_str(&resolve_str(
            db,
            KEY_PRICE_SPIKE_HELD_PCT,
            ENV_PRICE_SPIKE_HELD_PCT,
            DEFAULT_PRICE_SPIKE_HELD_PCT,
        ))
        .unwrap_or(dec!(10))
        .max(Decimal::ZERO);
        let price_spike_watch_pct = Decimal::from_str(&resolve_str(
            db,
            KEY_PRICE_SPIKE_WATCH_PCT,
            ENV_PRICE_SPIKE_WATCH_PCT,
            DEFAULT_PRICE_SPIKE_WATCH_PCT,
        ))
        .unwrap_or(dec!(15))
        .max(Decimal::ZERO);
        let pr_keywords = parse_pr_keywords(&resolve_str(
            db,
            KEY_PR_KEYWORDS,
            ENV_PR_KEYWORDS,
            DEFAULT_PR_KEYWORDS,
        ));

        Self {
            poller_enabled,
            intraday_interval_minutes,
            trials_interval_hours,
            sec_auto_sync_enabled,
            sec_held_interval_hours,
            sec_watch_interval_hours,
            funds_auto_sync_enabled,
            weekly_digest_day,
            weekly_digest_time,
            weekly_digest_timezone,
            weekly_digest_horizon_days,
            last_weekly_digest_iso_week,
            catalyst_lead_days,
            runway_warning_months,
            price_spike_held_pct,
            price_spike_watch_pct,
            pr_keywords,
        }
    }

    pub fn eval_config(&self) -> AlertEvalConfig {
        AlertEvalConfig {
            catalyst_lead_days: self.catalyst_lead_days.clone(),
            runway_warning_months: self.runway_warning_months,
            price_spike_held_pct: self.price_spike_held_pct,
            price_spike_watch_pct: self.price_spike_watch_pct,
            fresh_window_hours: 48,
        }
    }
}

pub fn resolve_str(
    db: &HashMap<String, String>,
    db_key: &str,
    env_key: &str,
    default: &str,
) -> String {
    if let Ok(val) = std::env::var(env_key) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    db.get(db_key)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

// ---------------------------------------------------------------------------
// Press Release Sync Helper
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct PressReleaseSyncReport {
    pub asset_id: AssetId,
    pub fetched_count: usize,
    pub inserted_count: usize,
    pub was_first_sync: bool,
    pub alerts_created: usize,
}

/// Shared per-asset sync guard keys used across HTTP endpoints and the background poller.
pub(crate) const SYNC_KIND_TRIALS: &str = "trials";
pub(crate) const SYNC_KIND_PRESS_RELEASES: &str = "press_releases";

#[derive(Debug)]
pub enum PressReleaseSyncError {
    Provider(String),
    Storage(String),
}

impl std::fmt::Display for PressReleaseSyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PressReleaseSyncError::Provider(msg) | PressReleaseSyncError::Storage(msg) => {
                f.write_str(msg)
            }
        }
    }
}

pub async fn sync_asset_press_releases(
    store: &Mutex<Store>,
    research: &ResearchServices,
    notifier: &Notifier,
    asset: &Asset,
    notify: bool,
) -> Result<PressReleaseSyncReport, PressReleaseSyncError> {
    let (ir_rss_url, keywords) = {
        let guard = store
            .lock()
            .map_err(|_| PressReleaseSyncError::Storage("database lock poisoned".to_string()))?;
        let feed = guard
            .get_asset_feed(asset.id())
            .map_err(|e| PressReleaseSyncError::Storage(e.to_string()))?;
        let db_settings = guard
            .list_settings()
            .map_err(|e| PressReleaseSyncError::Storage(e.to_string()))?;
        let resolved = ResolvedAlertSettings::from_db(&db_settings);
        (feed.and_then(|f| f.ir_rss_url), resolved.pr_keywords)
    };

    let fetched = research
        .press_releases
        .fetch_press_releases(asset, ir_rss_url.as_deref(), &keywords)
        .await
        .map_err(|e| PressReleaseSyncError::Provider(e.to_string()))?;
    let fetched_count = fetched.len();

    let (was_first_sync, newly_inserted, new_alerts, enabled_channels) = {
        let guard = store
            .lock()
            .map_err(|_| PressReleaseSyncError::Storage("database lock poisoned".to_string()))?;
        let (was_first, inserted) = guard
            .save_press_releases(asset.id(), &fetched)
            .map_err(|e| PressReleaseSyncError::Storage(e.to_string()))?;

        let new_alerts = if was_first || inserted.is_empty() {
            Vec::new()
        } else {
            let scope = resolve_asset_scope(&guard, asset.id())
                .map_err(|e| PressReleaseSyncError::Storage(e.to_string()))?;
            if let Some(scope) = scope {
                let policies = policy_map(
                    &guard
                        .list_alert_policies()
                        .map_err(|e| PressReleaseSyncError::Storage(e.to_string()))?,
                );
                let settings = ResolvedAlertSettings::from_db(
                    &guard
                        .list_settings()
                        .map_err(|e| PressReleaseSyncError::Storage(e.to_string()))?,
                );
                let cands = evaluate_press_release_alerts(
                    asset,
                    scope,
                    &inserted,
                    &policies,
                    &settings.eval_config(),
                    Utc::now(),
                );
                guard
                    .insert_alerts_deduped(&cands)
                    .map_err(|e| PressReleaseSyncError::Storage(e.to_string()))?
            } else {
                Vec::new()
            }
        };

        let channels = if notify && !new_alerts.is_empty() {
            guard
                .list_notification_channels()
                .map_err(|e| PressReleaseSyncError::Storage(e.to_string()))?
                .into_iter()
                .filter(|c| c.enabled)
                .collect()
        } else {
            Vec::new()
        };

        (was_first, inserted, new_alerts, channels)
    };

    if notify && !enabled_channels.is_empty() {
        let _ = dispatch_instant_alerts(store, notifier, &new_alerts, &enabled_channels).await;
    }

    Ok(PressReleaseSyncReport {
        asset_id: asset.id(),
        fetched_count,
        inserted_count: newly_inserted.len(),
        was_first_sync,
        alerts_created: new_alerts.len(),
    })
}

// ---------------------------------------------------------------------------
// Alert Check Orchestrator
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct AlertCheckReport {
    pub checked_assets: usize,
    pub prs_synced: usize,
    pub new_alerts: usize,
    pub pushed_count: usize,
    pub push_errors: Vec<String>,
    pub alerts: Vec<ResearchAlert>,
}

/// Evaluate active Held + Watchlist assets for catalysts, breaking PRs, fresh
/// SEC filings, low runway, and intraday price spikes. Optionally syncs RSS PR
/// feeds + live quotes first, and optionally pushes `InstantPush` alerts.
pub async fn run_alert_check<P: MarketDataProvider>(
    state: &AppState<P>,
    notify: bool,
    sync_feeds: bool,
) -> Result<AlertCheckReport, String> {
    let store = state.store_arc();
    let provider = state.provider_ref();
    let research = state.research_services();
    let notifier = state.notifier();
    let (scoped_assets, settings, policies, feeds_map) = {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        let scoped = load_scoped_assets(&guard).map_err(|e| e.to_string())?;
        let db_settings = guard.list_settings().map_err(|e| e.to_string())?;
        let settings = ResolvedAlertSettings::from_db(&db_settings);
        let policies = policy_map(&guard.list_alert_policies().map_err(|e| e.to_string())?);
        let mut feeds = HashMap::new();
        for (asset, _) in &scoped {
            if let Ok(Some(f)) = guard.get_asset_feed(asset.id()) {
                feeds.insert(asset.id(), f);
            }
        }
        (scoped, settings, policies, feeds)
    };

    let mut prs_synced = 0usize;
    let mut fresh_prs_by_asset: HashMap<AssetId, Vec<PressRelease>> = HashMap::new();
    let mut quotes_by_asset: HashMap<AssetId, (Decimal, Decimal, DateTime<Utc>)> = HashMap::new();

    if sync_feeds {
        for (asset, _) in &scoped_assets {
            // 1. Sync PRs (outside Store lock, coordinated with manual PR sync)
            if let Ok(_pr_guard) = state.try_begin_sync(asset.id(), SYNC_KIND_PRESS_RELEASES) {
                let ir_url = feeds_map
                    .get(&asset.id())
                    .and_then(|f| f.ir_rss_url.as_deref());
                if let Ok(fetched) = research
                    .press_releases
                    .fetch_press_releases(asset, ir_url, &settings.pr_keywords)
                    .await
                {
                    let saved = {
                        let guard = store
                            .lock()
                            .map_err(|_| "database lock poisoned".to_string())?;
                        guard.save_press_releases(asset.id(), &fetched).ok()
                    };
                    if let Some((was_first, newly_inserted)) = saved {
                        prs_synced += 1;
                        // First sync is a silent baseline (never floods push channels).
                        if !was_first && !newly_inserted.is_empty() {
                            fresh_prs_by_asset.insert(asset.id(), newly_inserted);
                        }
                    }
                }
            }

            // 2. Refresh quote summary for intraday price-spike safety net
            if let Ok(qs) = provider.quote_summary(asset).await {
                if let Some(pct) = qs.day_change_pct {
                    quotes_by_asset.insert(asset.id(), (qs.price, pct, qs.as_of));
                }
                if let Ok(guard) = store.lock() {
                    let _ = guard.upsert_cached_quote(asset.market_symbol(), &qs);
                }
            }
        }
    }

    let now = Utc::now();
    let today = now.date_naive();
    let eval_cfg = settings.eval_config();

    let (inserted_alerts, enabled_channels) = {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        let mut candidates: Vec<NewResearchAlert> = Vec::new();

        for (asset, scope) in &scoped_assets {
            // Catalysts
            let catalysts = guard
                .list_asset_catalysts(asset.id())
                .map_err(|e| e.to_string())?;
            candidates.extend(evaluate_catalyst_alerts(
                asset, *scope, &catalysts, &policies, &eval_cfg, now,
            ));

            // Press releases: only evaluate newly fetched non-baseline PRs from this
            // check cycle (manual PR syncs already evaluate non-baseline PRs at sync time,
            // so baseline PRs from first sync are never leaked by `sync_feeds = false`).
            if let Some(newly) = fresh_prs_by_asset.get(&asset.id()) {
                candidates.extend(evaluate_press_release_alerts(
                    asset, *scope, newly, &policies, &eval_cfg, now,
                ));
            }

            // Fresh SEC filings (<=48h), excluding baseline accessions captured during the
            // initial SEC sync or CIK change so silent-first-sync stays respected.
            let baseline_accessions: HashSet<String> = guard
                .get_asset_external_id(asset.id(), PROVIDER_SEC_CIK)
                .ok()
                .flatten()
                .and_then(|ext| ext.metadata_json)
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|v| {
                    v.get("baseline_accessions")
                        .and_then(|a| a.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|item| item.as_str().map(str::to_string))
                                .collect()
                        })
                })
                .unwrap_or_default();
            let filings: Vec<_> = guard
                .list_sec_filings(asset.id(), None, Some(20))
                .unwrap_or_default()
                .into_iter()
                .filter(|f| !baseline_accessions.contains(&f.accession_number))
                .collect();
            candidates.extend(evaluate_sec_filing_alerts(
                asset, *scope, &filings, &policies, &eval_cfg, now,
            ));

            // Low runway (respecting post-quarter pro-forma financings)
            if let Ok(fin) = guard.get_biotech_financials(asset.id())
                && let Ok(Some(runway)) = compute_asset_runway_from_store(
                    &guard,
                    asset.id(),
                    &asset.currency().to_string(),
                    fin.as_ref(),
                    today,
                )
                && let Some(alert) =
                    evaluate_low_runway_alert(asset, *scope, &runway, &policies, &eval_cfg, now)
            {
                candidates.push(alert);
            }

            // Intraday price spike (from live refresh or fresh cached quote)
            let quote_triple = quotes_by_asset.get(&asset.id()).copied().or_else(|| {
                guard
                    .get_cached_quote(asset.market_symbol())
                    .ok()
                    .flatten()
                    .and_then(|q| q.day_change_pct.map(|pct| (q.price, pct, q.as_of)))
            });
            if let Some((price, day_pct, quote_as_of)) = quote_triple
                && let Some(alert) = evaluate_price_spike_alert(
                    asset,
                    *scope,
                    price,
                    day_pct,
                    quote_as_of,
                    &policies,
                    &eval_cfg,
                    now,
                )
            {
                candidates.push(alert);
            }
        }

        let inserted = guard
            .insert_alerts_deduped(&candidates)
            .map_err(|e| e.to_string())?;
        let channels = if notify {
            guard
                .list_notification_channels()
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|c| c.enabled)
                .collect()
        } else {
            Vec::new()
        };

        (inserted, channels)
    };

    let (pushed_count, push_errors) = if notify && !enabled_channels.is_empty() {
        dispatch_instant_alerts(store, notifier, &inserted_alerts, &enabled_channels).await
    } else {
        (0, Vec::new())
    };

    Ok(AlertCheckReport {
        checked_assets: scoped_assets.len(),
        prs_synced,
        new_alerts: inserted_alerts.len(),
        pushed_count,
        push_errors,
        alerts: inserted_alerts,
    })
}

pub(crate) async fn dispatch_instant_alerts(
    store: &Mutex<Store>,
    notifier: &Notifier,
    alerts: &[ResearchAlert],
    enabled_channels: &[crate::domain::alerts::NotificationChannel],
) -> (usize, Vec<String>) {
    let mut pushed_count = 0usize;
    let mut push_errors = Vec::new();
    let mut notified_ids = Vec::new();

    for alert in alerts {
        if alert.delivery_mode != AlertDeliveryMode::InstantPush {
            continue;
        }
        let mut any_ok = false;
        for ch in enabled_channels {
            match notifier.send_alert(ch, alert).await {
                Ok(()) => {
                    any_ok = true;
                    pushed_count += 1;
                    if let Ok(guard) = store.lock() {
                        let _ = guard.record_channel_delivery(ch.id, Some(Utc::now()), None);
                    }
                }
                Err(e) => {
                    let msg = format!("{}: {e}", ch.name);
                    push_errors.push(msg.clone());
                    if let Ok(guard) = store.lock() {
                        let _ = guard.record_channel_delivery(ch.id, None, Some(&e));
                    }
                }
            }
        }
        if any_ok {
            notified_ids.push(alert.id);
        }
    }

    if !notified_ids.is_empty()
        && let Ok(guard) = store.lock()
    {
        let _ = guard.mark_alerts_notified(&notified_ids);
    }

    (pushed_count, push_errors)
}

// ---------------------------------------------------------------------------
// Weekly Digest Runner
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct WeeklyDigestReport {
    pub digest: WeeklyDigest,
    pub markdown: String,
    pub dispatched_channels: usize,
    pub push_errors: Vec<String>,
}

pub async fn run_weekly_digest(
    store: &Mutex<Store>,
    notifier: &Notifier,
    horizon_days_override: Option<i64>,
    notify: bool,
    record_iso_week: Option<String>,
) -> Result<WeeklyDigestReport, String> {
    let now = Utc::now();
    let today = now.date_naive();

    let (digest, enabled_channels) = {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        let db_settings = guard.list_settings().map_err(|e| e.to_string())?;
        let settings = ResolvedAlertSettings::from_db(&db_settings);
        let horizon_days = horizon_days_override
            .unwrap_or(settings.weekly_digest_horizon_days)
            .clamp(1, 90);

        let scoped = load_scoped_assets(&guard).map_err(|e| e.to_string())?;
        let all_cats = guard
            .list_catalysts(&CatalystFilter::default())
            .map_err(|e| e.to_string())?;
        let mut cats_by_asset: HashMap<AssetId, Vec<_>> = HashMap::new();
        for c in all_cats {
            cats_by_asset.entry(c.asset_id).or_default().push(c);
        }

        let mut runways_by_asset: HashMap<AssetId, RunwaySummary> = HashMap::new();
        for fin in guard.list_biotech_financials().map_err(|e| e.to_string())? {
            let fallback_ccy = fin.reporting_currency.clone();
            if let Ok(Some(r)) = compute_asset_runway_from_store(
                &guard,
                fin.asset_id,
                &fallback_ccy,
                Some(&fin),
                today,
            ) {
                runways_by_asset.insert(fin.asset_id, r);
            }
        }

        let mut ticker_map: HashMap<AssetId, String> = HashMap::new();
        for (a, _) in &scoped {
            ticker_map.insert(a.id(), a.ticker().as_str().to_string());
        }

        let empty_cats = Vec::new();
        let inputs: Vec<DigestAssetInput<'_>> = scoped
            .iter()
            .map(|(asset, scope)| DigestAssetInput {
                asset,
                scope: *scope,
                catalysts: cats_by_asset.get(&asset.id()).unwrap_or(&empty_cats),
                runway: runways_by_asset.get(&asset.id()),
            })
            .collect();

        let pending_alerts = guard
            .list_pending_digest_alerts()
            .map_err(|e| e.to_string())?;
        let policies = policy_map(&guard.list_alert_policies().map_err(|e| e.to_string())?);

        let digest = build_weekly_digest(
            &inputs,
            &pending_alerts,
            &ticker_map,
            &policies,
            settings.runway_warning_months,
            horizon_days,
            now,
        );

        let channels = if notify {
            guard
                .list_notification_channels()
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|c| c.enabled)
                .collect()
        } else {
            Vec::new()
        };

        (digest, channels)
    };

    let markdown = render_digest_markdown(&digest);
    let mut dispatched_channels = 0usize;
    let mut push_errors = Vec::new();

    if notify {
        for ch in &enabled_channels {
            match notifier.send_digest(ch, &digest).await {
                Ok(()) => {
                    dispatched_channels += 1;
                    if let Ok(guard) = store.lock() {
                        let _ = guard.record_channel_delivery(ch.id, Some(Utc::now()), None);
                    }
                }
                Err(e) => {
                    push_errors.push(format!("{}: {e}", ch.name));
                    if let Ok(guard) = store.lock() {
                        let _ = guard.record_channel_delivery(ch.id, None, Some(&e));
                    }
                }
            }
        }

        let included_ids = digest.included_alert_ids();
        if dispatched_channels > 0
            && let Ok(guard) = store.lock()
        {
            let _ = guard.mark_alerts_notified(&included_ids);
            if let Some(ref iso_week) = record_iso_week {
                let _ = guard.set_setting(KEY_LAST_WEEKLY_DIGEST_ISO_WEEK, iso_week);
            }
        }
    }

    Ok(WeeklyDigestReport {
        digest,
        markdown,
        dispatched_channels,
        push_errors,
    })
}

// ---------------------------------------------------------------------------
// Complete Single-Asset Dossier Assembly (Zero Network I/O)
// ---------------------------------------------------------------------------

pub fn build_asset_dossier(
    store: &Store,
    asset_id: AssetId,
) -> Result<Option<AssetDossier>, StorageError> {
    let Some(asset) = store.get_asset(asset_id)? else {
        return Ok(None);
    };
    let now = Utc::now();
    let today = now.date_naive();

    let sec_cik = store
        .get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?
        .map(|ext| ext.external_id);
    let ir_rss_url = store.get_asset_feed(asset_id)?.and_then(|f| f.ir_rss_url);

    let sym = asset.market_symbol();
    let quote = store.get_cached_quote(sym)?;
    let fundamentals = store.get_cached_fundamentals(sym)?;
    let market = if quote.is_some() || fundamentals.is_some() {
        Some(DossierMarketSnapshot {
            price: quote.as_ref().map(|q| q.price),
            currency: Some(asset.currency()),
            day_change_pct: quote.as_ref().and_then(|q| q.day_change_pct),
            market_cap: fundamentals
                .as_ref()
                .and_then(|f| f.market_cap)
                .map(Decimal::from),
            target_low: fundamentals.as_ref().and_then(|f| f.target_low),
            target_mean: fundamentals.as_ref().and_then(|f| f.target_mean),
            target_median: fundamentals.as_ref().and_then(|f| f.target_median),
            target_high: fundamentals.as_ref().and_then(|f| f.target_high),
            recommendation_key: fundamentals
                .as_ref()
                .and_then(|f| f.recommendation_key.clone()),
            recommendation_mean: fundamentals.as_ref().and_then(|f| f.recommendation_mean),
            analyst_count: fundamentals
                .as_ref()
                .and_then(|f| f.analyst_count)
                .and_then(|n| u32::try_from(n).ok()),
        })
    } else {
        None
    };

    let thesis = store.get_thesis(asset_id)?;
    let notes = store.list_research_notes(asset_id, None)?;
    let analyst_ratings = store.list_analyst_ratings(asset_id)?;
    let biotech_financials = store.get_biotech_financials(asset_id)?;
    let runway = compute_asset_runway_from_store(
        store,
        asset_id,
        &asset.currency().to_string(),
        biotech_financials.as_ref(),
        today,
    )?;

    let programs = store.list_drug_programs(asset_id)?;
    let evidence = assemble_asset_program_evidence(store, asset_id, &programs)?;
    let pipeline_valuation = if !programs.is_empty() {
        let fx = load_cached_usd_fx_rates(store)?;
        let total_cash = runway.as_ref().and_then(|r| r.total_cash);
        let total_debt = runway.as_ref().and_then(|r| r.total_debt);
        let cash_ccy = runway.as_ref().map(|r| r.reporting_currency.as_str());
        let (effective_mcap, _) = resolve_pro_forma_market_cap(
            market.as_ref().and_then(|m| m.market_cap),
            market.as_ref().and_then(|m| m.price),
            runway.as_ref(),
        );
        let ev_usd = compute_enterprise_value_usd(
            effective_mcap,
            asset.currency(),
            total_cash,
            total_debt,
            cash_ccy,
            &fx,
        );
        Some(
            crate::engine::research::compute_pipeline_valuation_with_evidence(
                &programs,
                ev_usd,
                &evidence.calibrations,
            ),
        )
    } else {
        None
    };

    let trials = evidence.trials;
    let trial_nct_by_id: HashMap<_, _> = trials.iter().map(|t| (t.id, t.nct_id.clone())).collect();
    let trial_prog_by_id: HashMap<_, _> = trials.iter().map(|t| (t.id, t.program_id)).collect();
    let prog_name_by_id: HashMap<_, _> = programs.iter().map(|p| (p.id, p.name.clone())).collect();
    let readouts: Vec<DossierReadoutSummary> = evidence
        .readout_audits
        .into_iter()
        .map(|(readout, audit)| {
            let resolved_prog_id = trial_prog_by_id
                .get(&readout.trial_id)
                .copied()
                .flatten()
                .or(readout.program_id);
            DossierReadoutSummary {
                nct_id: trial_nct_by_id
                    .get(&readout.trial_id)
                    .cloned()
                    .unwrap_or_default(),
                program_name: resolved_prog_id.and_then(|pid| prog_name_by_id.get(&pid).cloned()),
                readout,
                audit,
            }
        })
        .collect();
    let translational_assessments: Vec<DossierTranslationalSummary> = programs
        .iter()
        .filter_map(|p| {
            let summary = evidence.translational_summaries.get(&p.id)?;
            if summary.assessed_pillars == 0 {
                return None;
            }
            Some(DossierTranslationalSummary {
                program_id: p.id,
                program_name: p.name.clone(),
                summary: summary.clone(),
            })
        })
        .collect();
    let mut fda_labels = Vec::new();
    for p in &programs {
        if let Some(labels) = evidence.fda_labels_by_program.get(&p.id) {
            fda_labels.extend(labels.iter().cloned());
        }
    }
    let catalysts = store.list_asset_catalysts(asset_id)?;
    let filings = store.list_sec_filings(asset_id, None, Some(50))?;
    let press_releases = store.list_press_releases(asset_id, 50)?;

    let shares_outstanding = biotech_financials
        .as_ref()
        .and_then(|f| f.shares_outstanding);
    let fund_ownership = compute_cached_fund_ownership(store, &asset, shares_outstanding)?;

    let indication_by_prog_name: HashMap<&str, &str> = programs
        .iter()
        .filter(|p| !p.indication.trim().is_empty())
        .map(|p| (p.name.as_str(), p.indication.as_str()))
        .collect();

    let targets: Vec<DossierTargetSummary> = store
        .list_targets_linked_to_asset(asset_id)?
        .into_iter()
        .map(|(target, progs)| {
            let indication_hint = progs
                .iter()
                .find_map(|(pname, _)| indication_by_prog_name.get(pname.as_str()).copied());
            let linked_programs = progs
                .into_iter()
                .map(|(pname, action)| format!("{pname} ({})", action.label()))
                .collect();
            let biology_summary = target
                .open_targets_profile
                .as_ref()
                .map(|p| summarize_target_biology(p, indication_hint));
            DossierTargetSummary {
                target_id: target.id,
                hgnc_symbol: target.hgnc_symbol,
                name: target.name,
                ensembl_id: target.ensembl_id,
                uniprot_id: target.uniprot_id,
                pathway: target.pathway,
                linked_programs,
                biology_summary,
            }
        })
        .collect();

    let literature = store.list_literature_papers(&LiteratureFilter {
        asset_id: Some(asset_id),
        limit: Some(50),
        ..Default::default()
    })?;

    let revisions = store.list_trial_revisions_for_asset(asset_id)?;
    let op_report = detect_operational_convergence(
        asset_id,
        &filings,
        &trials,
        &revisions,
        &catalysts,
        fund_ownership.as_ref(),
        today,
    );

    let cat_title_by_id: HashMap<_, _> =
        catalysts.iter().map(|c| (c.id, c.title.as_str())).collect();
    let mut catalyst_rubrics = Vec::new();
    for rubric in store.list_catalyst_rubrics_for_asset(asset_id)? {
        let rev_list = store.list_rubric_revisions(rubric.id)?;
        let linked_readout = readouts
            .iter()
            .filter(|dr| {
                if let Some(tid) = rubric.trial_id {
                    dr.readout.trial_id == tid
                } else if let Some(pid) = rubric.program_id {
                    dr.readout.program_id == Some(pid)
                } else {
                    true
                }
            })
            .max_by_key(|dr| (dr.readout.readout_date, dr.readout.created_at))
            .map(|dr| (&dr.readout, &dr.audit));
        let evaluation = evaluate_catalyst_rubric(&rubric, &rev_list, linked_readout);
        let catalyst_title = cat_title_by_id
            .get(&rubric.catalyst_id)
            .copied()
            .unwrap_or("Catalyst")
            .to_string();
        catalyst_rubrics.push(DossierRubricSummary {
            catalyst_title,
            rubric,
            evaluation,
        });
    }

    Ok(Some(AssetDossier {
        generated_at: now,
        asset,
        sec_cik,
        ir_rss_url,
        market,
        thesis,
        notes,
        analyst_ratings,
        biotech_financials,
        runway,
        programs,
        pipeline_valuation,
        trials,
        catalysts,
        fund_ownership,
        filings,
        press_releases,
        targets,
        literature,
        readouts,
        translational_assessments,
        fda_labels,
        catalyst_rubrics,
        operational_convergence: op_report.clusters,
    }))
}

/// Load all held/watchlisted peer assets whose drug programs share at least one
/// [`crate::domain::target_biology::BiologicalTarget`] with `source_program_id`.
pub fn load_class_read_through_peers(
    store: &Store,
    source_program_id: crate::ids::DrugProgramId,
) -> Result<Vec<ClassReadThroughPeer>, StorageError> {
    let pairs = store.list_peer_programs_sharing_targets(source_program_id)?;
    if pairs.is_empty() {
        return Ok(Vec::new());
    }

    let scoped: HashMap<AssetId, (Asset, AlertScope)> = load_scoped_assets(store)?
        .into_iter()
        .map(|(asset, scope)| (asset.id(), (asset, scope)))
        .collect();

    let source_links: HashMap<
        crate::ids::BiologicalTargetId,
        crate::domain::target_biology::TargetActionType,
    > = store
        .list_targets_for_program(source_program_id)?
        .into_iter()
        .map(|badge| (badge.target_id, badge.action_type))
        .collect();

    let all_links = store.list_all_program_target_links()?;
    let peer_action_map: HashMap<
        (crate::ids::DrugProgramId, crate::ids::BiologicalTargetId),
        crate::domain::target_biology::TargetActionType,
    > = all_links
        .into_iter()
        .map(|l| ((l.program_id, l.target_id), l.action_type))
        .collect();

    type PeerGroupEntry = (
        Vec<String>,
        Vec<String>,
        Option<crate::domain::read_through::SignedReadThroughKind>,
        Option<String>,
    );
    let mut grouped: HashMap<AssetId, PeerGroupEntry> = HashMap::new();
    for (target, prog) in pairs {
        if !scoped.contains_key(&prog.asset_id) {
            continue;
        }
        let src_action = source_links.get(&target.id).copied();
        let peer_action = peer_action_map.get(&(prog.id, target.id)).copied();
        let is_opposite = match (src_action, peer_action) {
            (Some(a), Some(b)) => crate::engine::moa_exposure::is_opposite_action(a, b),
            _ => false,
        };
        let entry = grouped.entry(prog.asset_id).or_default();
        if !entry.0.contains(&target.hgnc_symbol) {
            entry.0.push(target.hgnc_symbol.clone());
        }
        if !entry.1.contains(&prog.name) {
            entry.1.push(prog.name.clone());
        }
        if is_opposite {
            if entry.2.is_none() {
                entry.2 =
                    Some(crate::domain::read_through::SignedReadThroughKind::OrthogonalNeutral);
                entry.3 = Some(format!(
                    "Opposite action on {} ({} vs {}).",
                    target.hgnc_symbol,
                    src_action.map(|a| a.label()).unwrap_or("Unknown"),
                    peer_action.map(|a| a.label()).unwrap_or("Unknown"),
                ));
            }
        } else {
            // Aligned action overrides a prior orthogonal flag on another target.
            if entry.2
                == Some(crate::domain::read_through::SignedReadThroughKind::OrthogonalNeutral)
            {
                entry.2 = None;
                entry.3 = None;
            }
        }
    }

    let mut out = Vec::new();
    for (
        peer_asset_id,
        (mut shared_targets, mut affected_programs, signed_outcome, attribution_summary),
    ) in grouped
    {
        if let Some((asset, scope)) = scoped.get(&peer_asset_id) {
            shared_targets.sort();
            affected_programs.sort();
            out.push(ClassReadThroughPeer {
                asset: asset.clone(),
                scope: *scope,
                shared_targets,
                affected_programs,
                signed_outcome,
                attribution_summary,
            });
        }
    }
    Ok(out)
}

pub(crate) fn compute_cached_fund_ownership(
    store: &Store,
    asset: &Asset,
    shares_outstanding: Option<Decimal>,
) -> Result<Option<crate::domain::funds::TickerFundOwnershipSummary>, StorageError> {
    let funds = store.list_tracked_funds()?;
    let all_filings = store.list_all_fund_13f_filings()?;
    if all_filings.is_empty() {
        return Ok(None);
    }

    let mut filings_by_fund: HashMap<TrackedFundId, Vec<Fund13fFiling>> = HashMap::new();
    for f in all_filings {
        filings_by_fund.entry(f.fund_id).or_default().push(f);
    }

    let mut latest_filing_ids = Vec::new();
    let mut per_fund_batches: Vec<(TrackedFund, Vec<Fund13fFiling>, Option<Vec<Fund13fFiling>>)> =
        Vec::new();

    for fund in funds.into_iter().filter(|f| f.enabled) {
        let Some(filings) = filings_by_fund.get(&fund.id) else {
            continue;
        };
        let mut periods: Vec<NaiveDate> = filings.iter().map(|f| f.period_of_report).collect();
        periods.sort_unstable();
        periods.dedup();
        periods.reverse();
        let Some(&latest_period) = periods.first() else {
            continue;
        };
        let prior_period = periods.get(1).copied();
        let latest_batch: Vec<Fund13fFiling> = filings
            .iter()
            .filter(|f| f.period_of_report == latest_period)
            .cloned()
            .collect();
        let prior_batch: Option<Vec<Fund13fFiling>> = prior_period.map(|pp| {
            filings
                .iter()
                .filter(|f| f.period_of_report == pp)
                .cloned()
                .collect()
        });
        for f in &latest_batch {
            latest_filing_ids.push(f.id);
        }
        if let Some(ref pb) = prior_batch {
            for f in pb {
                latest_filing_ids.push(f.id);
            }
        }
        per_fund_batches.push((fund, latest_batch, prior_batch));
    }

    if per_fund_batches.is_empty() {
        return Ok(None);
    }

    let holdings_by_filing = store.list_fund_13f_holdings_for_filings(&latest_filing_ids)?;
    let cusip_map = store.list_all_cusip_mappings()?;
    let ticker_to_asset: HashMap<String, AssetId> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.ticker().as_str().to_ascii_uppercase(), a.id()))
        .collect();
    let mut summaries = Vec::new();

    for (fund, latest_batch, prior_batch) in per_fund_batches {
        let latest_period = latest_batch[0].period_of_report;
        let prior_period = prior_batch
            .as_ref()
            .and_then(|pb| pb.first().map(|f| f.period_of_report));
        let latest_refs: Vec<(&Fund13fFiling, &[crate::domain::funds::Fund13fHolding])> =
            latest_batch
                .iter()
                .map(|f| {
                    (
                        f,
                        holdings_by_filing
                            .get(&f.id)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]),
                    )
                })
                .collect();
        let Some((latest_filing_date, latest_holdings)) =
            resolve_effective_quarter_holdings(&latest_refs)
        else {
            continue;
        };
        let prior_resolved = prior_batch.as_ref().and_then(|pb| {
            let prior_refs: Vec<(&Fund13fFiling, &[crate::domain::funds::Fund13fHolding])> = pb
                .iter()
                .map(|f| {
                    (
                        f,
                        holdings_by_filing
                            .get(&f.id)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]),
                    )
                })
                .collect();
            resolve_effective_quarter_holdings(&prior_refs)
        });
        let prior_holdings_slice = prior_resolved.as_ref().map(|(_, h)| h.as_slice());
        let summary = compute_fund_quarter_diff(
            latest_period,
            latest_filing_date,
            &latest_holdings,
            prior_period,
            prior_holdings_slice,
            &cusip_map,
            &ticker_to_asset,
        );
        summaries.push((fund, summary));
    }

    let refs: Vec<FundLatestQuarter<'_>> = summaries
        .iter()
        .map(|(fund, summary)| FundLatestQuarter { fund, summary })
        .collect();
    let ownership = compute_ticker_fund_ownership(
        asset.id(),
        asset.ticker().as_str(),
        shares_outstanding,
        &refs,
    );
    if ownership.rows.is_empty() {
        Ok(None)
    } else {
        Ok(Some(ownership))
    }
}

// ---------------------------------------------------------------------------
// Asset Scope Helpers
// ---------------------------------------------------------------------------

pub fn resolve_asset_scope(
    store: &Store,
    asset_id: AssetId,
) -> Result<Option<AlertScope>, StorageError> {
    let held = store.list_held_asset_ids()?;
    if held.contains(&asset_id) {
        return Ok(Some(AlertScope::Held));
    }
    let watch = store.list_all_watchlisted_asset_ids()?;
    if watch.contains(&asset_id) {
        return Ok(Some(AlertScope::Watchlist));
    }
    Ok(None)
}

fn load_scoped_assets(store: &Store) -> Result<Vec<(Asset, AlertScope)>, StorageError> {
    let held = store.list_held_asset_ids()?;
    let watch = store.list_all_watchlisted_asset_ids()?;
    let active_ids: HashSet<AssetId> = held.union(&watch).copied().collect();
    let assets = store.list_assets()?;

    let mut out = Vec::new();
    for asset in assets {
        if !active_ids.contains(&asset.id()) {
            continue;
        }
        let scope = if held.contains(&asset.id()) {
            AlertScope::Held
        } else {
            AlertScope::Watchlist
        };
        out.push((asset, scope));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Dual-Cadence Background Tokio Poller (for `tome serve`)
// ---------------------------------------------------------------------------

/// Spawns the dual-cadence background scheduler used by `tome serve`:
/// - Intraday breaking-alert cadence (PRs, quotes/price spikes, catalysts, filings, runway)
/// - ClinicalTrials.gov tracked NCT sync cadence (diffing status/completion dates)
/// - Restart-safe weekly digest check (IANA timezone + ISO week dedupe)
pub fn spawn_background_poller<P: MarketDataProvider + Send + 'static>(
    state: AppState<P>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_intraday: Option<tokio::time::Instant> = None;
        let mut last_trials = tokio::time::Instant::now();
        let mut last_sec_sweep: Option<tokio::time::Instant> = None;
        let mut last_funds_sweep: Option<tokio::time::Instant> = None;
        let mut sec_last_attempted: HashMap<AssetId, DateTime<Utc>> = HashMap::new();
        let mut fund_last_checked: HashMap<TrackedFundId, DateTime<Utc>> = HashMap::new();
        let mut digest_backoff_week: Option<String> = None;
        let mut digest_fail_count: u32 = 0;
        let mut digest_next_retry: Option<tokio::time::Instant> = None;
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Skip the immediate startup tick so `tome serve` boots cleanly without network bursts.
        tick.tick().await;

        loop {
            tokio::select! {
                res = shutdown_rx.changed() => {
                    if res.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = tick.tick() => {
                    let (settings, has_enabled_channel) = {
                        let Ok(guard) = state.store_arc().lock() else { continue; };
                        let Ok(db) = guard.list_settings() else { continue; };
                        let has_ch = guard
                            .list_notification_channels()
                            .map(|chs| chs.iter().any(|c| c.enabled))
                            .unwrap_or(false);
                        (ResolvedAlertSettings::from_db(&db), has_ch)
                    };
                    if !settings.poller_enabled {
                        continue;
                    }

                    // 1. Intraday breaking alert poller
                    let intraday_interval = Duration::from_secs(settings.intraday_interval_minutes * 60);
                    if last_intraday.is_none_or(|t| t.elapsed() >= intraday_interval) {
                        last_intraday = Some(tokio::time::Instant::now());
                        let _ = run_alert_check(&state, true, true).await;
                    }

                    // 2. ClinicalTrials.gov tracked study diff sync (weekdays only)
                    let trials_interval = Duration::from_secs(settings.trials_interval_hours * 3600);
                    if last_trials.elapsed() >= trials_interval && is_weekday_et(Utc::now()) {
                        last_trials = tokio::time::Instant::now();
                        run_background_trials_sync(&state).await;
                    }

                    // 3. Event-driven SEC EDGAR submissions sync (Mon-Fri 06:00-22:00 ET only;
                    //    triggers XBRL runway refresh ONLY when a new 10-Q/10-K/20-F lands)
                    if settings.sec_auto_sync_enabled
                        && last_sec_sweep.is_none_or(|t| t.elapsed() >= Duration::from_secs(15 * 60))
                        && is_sec_filing_window(Utc::now())
                    {
                        last_sec_sweep = Some(tokio::time::Instant::now());
                        run_background_sec_sync(&state, &settings, &mut sec_last_attempted).await;
                    }

                    // 4. Quarter-aware 13F fund sync (Mon-Fri filing hours, checks at most
                    //    once/24h only for enabled funds missing the latest completed quarter)
                    if settings.funds_auto_sync_enabled
                        && last_funds_sweep.is_none_or(|t| t.elapsed() >= Duration::from_secs(60 * 60))
                        && is_sec_filing_window(Utc::now())
                    {
                        last_funds_sweep = Some(tokio::time::Instant::now());
                        run_background_funds_sync(&state, &mut fund_last_checked).await;
                    }

                    // 5. Restart-safe start-of-week digest check (with retry backoff when channels fail)
                    if has_enabled_channel
                        && let Some(iso_week) = should_send_weekly_digest(
                            Utc::now(),
                            &settings.weekly_digest_day,
                            &settings.weekly_digest_time,
                            &settings.weekly_digest_timezone,
                            settings.last_weekly_digest_iso_week.as_deref(),
                        )
                    {
                        if digest_backoff_week.as_deref() != Some(iso_week.as_str()) {
                            digest_backoff_week = Some(iso_week.clone());
                            digest_fail_count = 0;
                            digest_next_retry = None;
                        }
                        let ready = digest_next_retry
                            .is_none_or(|until| tokio::time::Instant::now() >= until);
                        if ready {
                            match run_weekly_digest(
                                state.store_arc(),
                                state.notifier(),
                                Some(settings.weekly_digest_horizon_days),
                                true,
                                Some(iso_week),
                            )
                            .await
                            {
                                Ok(rep) if rep.dispatched_channels > 0 => {
                                    digest_fail_count = 0;
                                    digest_next_retry = None;
                                }
                                _ => {
                                    digest_fail_count = digest_fail_count.saturating_add(1);
                                    let delay_secs = (300u64)
                                        .saturating_mul(1u64 << digest_fail_count.min(6))
                                        .min(6 * 3600);
                                    digest_next_retry = Some(
                                        tokio::time::Instant::now() + Duration::from_secs(delay_secs),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    })
}

async fn run_background_trials_sync<P: MarketDataProvider>(state: &AppState<P>) {
    let (sync_targets, policies) = {
        let Ok(guard) = state.store_arc().lock() else {
            return;
        };
        let Ok(scoped) = load_scoped_assets(&guard) else {
            return;
        };
        let Ok(pols) = guard.list_alert_policies() else {
            return;
        };
        let scoped_ids: HashSet<AssetId> = scoped.iter().map(|(a, _)| a.id()).collect();
        let mut targets: Vec<(Asset, Option<AlertScope>)> = scoped
            .into_iter()
            .map(|(asset, scope)| (asset, Some(scope)))
            .collect();
        // Also sync unscoped competitor assets sharing a biological target with a
        // held/watchlisted asset so automatic ClassReadThrough alerts fire on trial halts.
        if let Ok(rival_ids) = guard.list_unscoped_competitor_asset_ids(&scoped_ids) {
            for rival_id in rival_ids {
                if let Ok(Some(rival_asset)) = guard.get_asset(rival_id) {
                    targets.push((rival_asset, None));
                }
            }
        }
        (targets, policy_map(&pols))
    };

    for (asset, scope_opt) in sync_targets {
        let trials = {
            let Ok(guard) = state.store_arc().lock() else {
                break;
            };
            guard.list_clinical_trials(asset.id()).unwrap_or_default()
        };
        if trials.is_empty() {
            continue;
        }
        let Ok(_sync_guard) = state.try_begin_sync(asset.id(), SYNC_KIND_TRIALS) else {
            continue;
        };

        let now = Utc::now();
        let mut updated_trials = Vec::new();
        let mut revisions = Vec::new();
        let mut alert_candidates = Vec::new();
        let mut status_transitions = Vec::new();

        for existing in trials {
            let Ok(hit) = state
                .research_services()
                .clinical_trials
                .fetch_study(&existing.nct_id)
                .await
            else {
                continue;
            };
            let prev_status = existing.overall_status.clone();
            let (next, diff, rev) = apply_trial_hit(&existing, &hit, now);
            if let Some(scope) = scope_opt
                && let Some(alert) =
                    evaluate_trial_shift_alert(&asset, scope, &next, &diff, &policies, now)
            {
                alert_candidates.push((next.id, alert));
            }
            if diff.status_changed {
                status_transitions.push((next.id, prev_status));
            }
            if let Some(r) = rev {
                revisions.push(r);
            }
            updated_trials.push(next);
        }

        let (new_alerts, channels) = {
            let Ok(guard) = state.store_arc().lock() else {
                continue;
            };
            let Ok(updated_ids) = guard.update_clinical_trials_batch(&updated_trials) else {
                continue;
            };
            let persisted_revs: Vec<_> = revisions
                .into_iter()
                .filter(|r| updated_ids.contains(&r.trial_id))
                .collect();
            if !persisted_revs.is_empty() {
                let _ = guard.insert_trial_revisions(&persisted_revs);
            }
            let mut persisted_candidates: Vec<_> = alert_candidates
                .into_iter()
                .filter(|(tid, _)| updated_ids.contains(tid))
                .map(|(_, a)| a)
                .collect();

            // Emit ClassReadThrough alerts for peers sharing targets with any halted trial
            // (reload each persisted trial so current program_id linkage is authoritative).
            let current_trials: HashMap<_, _> = guard
                .list_clinical_trials(asset.id())
                .unwrap_or_default()
                .into_iter()
                .map(|t| (t.id, t))
                .collect();
            for (trial_id, prev_status) in &status_transitions {
                if !updated_ids.contains(trial_id) {
                    continue;
                }
                let Some(next_trial) = current_trials.get(trial_id) else {
                    continue;
                };
                if let Some(pid) = next_trial.program_id
                    && let Ok(peers) = load_class_read_through_peers(&guard, pid)
                    && !peers.is_empty()
                {
                    let prog_name = guard.get_drug_program(pid).ok().flatten().map(|p| p.name);
                    let rt_alerts = evaluate_class_read_through_trial_alerts(
                        &asset,
                        prog_name.as_deref(),
                        next_trial,
                        Some(prev_status.as_str()),
                        &peers,
                        &policies,
                        now,
                    );
                    persisted_candidates.extend(rt_alerts);
                }
            }

            // Emit OperationalConvergence alerts if newly recorded trial revisions form a 120d cluster.
            if let Some(scope) = scope_opt
                && !persisted_revs.is_empty()
            {
                let all_trials: Vec<_> = current_trials.values().cloned().collect();
                append_operational_convergence_alerts(
                    &guard,
                    &asset,
                    scope,
                    &all_trials,
                    &policies,
                    now,
                    &mut persisted_candidates,
                );
            }

            (
                guard
                    .insert_alerts_deduped(&persisted_candidates)
                    .unwrap_or_default(),
                guard
                    .list_notification_channels()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|c| c.enabled)
                    .collect::<Vec<_>>(),
            )
        };

        if !new_alerts.is_empty() && !channels.is_empty() {
            let _ = dispatch_instant_alerts(
                state.store_arc(),
                state.notifier(),
                &new_alerts,
                &channels,
            )
            .await;
        }
    }
}

fn append_operational_convergence_alerts(
    guard: &Store,
    asset: &crate::domain::asset::Asset,
    scope: AlertScope,
    trials: &[crate::domain::research::ClinicalTrial],
    policies: &HashMap<crate::domain::alerts::AlertKind, crate::domain::alerts::AlertPolicy>,
    now: DateTime<Utc>,
    out: &mut Vec<NewResearchAlert>,
) {
    let Ok(filings) = guard.list_sec_filings(asset.id(), None, Some(250)) else {
        return;
    };
    let Ok(all_revs) = guard.list_trial_revisions_for_asset(asset.id()) else {
        return;
    };
    let Ok(cats) = guard.list_asset_catalysts(asset.id()) else {
        return;
    };
    let shares = guard
        .get_biotech_financials(asset.id())
        .ok()
        .flatten()
        .and_then(|f| f.shares_outstanding);
    let ownership = compute_cached_fund_ownership(guard, asset, shares)
        .ok()
        .flatten();
    let op = detect_operational_convergence(
        asset.id(),
        &filings,
        trials,
        &all_revs,
        &cats,
        ownership.as_ref(),
        now.date_naive(),
    );
    out.extend(evaluate_operational_convergence_alerts(
        asset,
        scope,
        &op.clusters,
        policies,
        now,
    ));
}

async fn insert_and_dispatch_candidates<P: MarketDataProvider>(
    state: &AppState<P>,
    candidates: &[NewResearchAlert],
) {
    if candidates.is_empty() {
        return;
    }
    let (new_alerts, channels) = {
        let Ok(guard) = state.store_arc().lock() else {
            return;
        };
        let inserted = guard.insert_alerts_deduped(candidates).unwrap_or_default();
        let channels: Vec<_> = guard
            .list_notification_channels()
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.enabled)
            .collect();
        (inserted, channels)
    };
    if !new_alerts.is_empty() && !channels.is_empty() {
        let _ =
            dispatch_instant_alerts(state.store_arc(), state.notifier(), &new_alerts, &channels)
                .await;
    }
}

/// SEC filing-window-aware sweep: checks only scoped (Held/Watchlist)
/// assets that already have a `sec_cik` and an enabled SEC/runway policy, using
/// conditional HTTP (`ETag`/`If-Modified-Since`) and triggering XBRL runway refresh
/// ONLY when a brand-new `10-Q`/`10-K`/`20-F` filing lands.
async fn run_background_sec_sync<P: MarketDataProvider>(
    state: &AppState<P>,
    settings: &ResolvedAlertSettings,
    sec_last_attempted: &mut HashMap<AssetId, DateTime<Utc>>,
) {
    let now = Utc::now();
    let due_assets: Vec<AssetId> = {
        let Ok(guard) = state.store_arc().lock() else {
            return;
        };
        // Skip silently when SEC User-Agent is not configured yet.
        if resolve_sec_user_agent(&guard).is_err() {
            return;
        }
        let Ok(scoped) = load_scoped_assets(&guard) else {
            return;
        };
        let Ok(pols) = guard.list_alert_policies() else {
            return;
        };
        let policies = policy_map(&pols);
        let Ok(cik_map) = guard.list_asset_external_ids_by_provider(PROVIDER_SEC_CIK) else {
            return;
        };

        let mut out = Vec::new();
        for (asset, scope) in scoped {
            let Some(ext) = cik_map.get(&asset.id()) else {
                continue;
            };
            let (_, _, last_filings_synced_at) = extract_cik_info(Some(ext));
            let effective_last = match (
                last_filings_synced_at,
                sec_last_attempted.get(&asset.id()).copied(),
            ) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            if should_poll_asset_sec(
                scope,
                effective_last,
                settings.sec_held_interval_hours,
                settings.sec_watch_interval_hours,
                now,
                &policies,
            ) {
                out.push(asset.id());
            }
        }
        out
    };

    for asset_id in due_assets {
        sec_last_attempted.insert(asset_id, now);
        if let Ok(resp) = sync_asset_filings_inner(state, asset_id, None, true).await
            && resp.new_filings > 0
        {
            let candidates = {
                let Ok(guard) = state.store_arc().lock() else {
                    continue;
                };
                let Ok(Some(asset)) = guard.get_asset(asset_id) else {
                    continue;
                };
                let Some(scope) = resolve_asset_scope(&guard, asset_id).ok().flatten() else {
                    continue;
                };
                let Ok(pols) = guard.list_alert_policies() else {
                    continue;
                };
                let policies = policy_map(&pols);
                let trials = guard.list_clinical_trials(asset_id).unwrap_or_default();
                let mut out = Vec::new();
                append_operational_convergence_alerts(
                    &guard, &asset, scope, &trials, &policies, now, &mut out,
                );
                out
            };
            insert_and_dispatch_candidates(state, &candidates).await;
        }
    }
}

/// Quarter-aware 13F fund sweep: checks at most once per 24h only for enabled tracked
/// funds that do not yet have a filing for the most recently ended calendar quarter.
async fn run_background_funds_sync<P: MarketDataProvider>(
    state: &AppState<P>,
    fund_last_checked: &mut HashMap<TrackedFundId, DateTime<Utc>>,
) {
    let now = Utc::now();
    let due_funds: Vec<TrackedFundId> = {
        let Ok(guard) = state.store_arc().lock() else {
            return;
        };
        if resolve_sec_user_agent(&guard).is_err() {
            return;
        }
        let Ok(funds) = guard.list_tracked_funds() else {
            return;
        };
        let mut out = Vec::new();
        for fund in funds {
            if !fund.enabled {
                continue;
            }
            let latest_period = guard
                .list_fund_13f_filings(fund.id)
                .ok()
                .and_then(|rows| rows.into_iter().map(|f| f.period_of_report).max());
            if should_poll_fund_13f(latest_period, fund_last_checked.get(&fund.id).copied(), now) {
                out.push(fund.id);
            }
        }
        out
    };

    for fund_id in due_funds {
        fund_last_checked.insert(fund_id, now);
        // Fetch at most 2 recent quarters (enough to capture the newly filed quarter + QoQ diff).
        let _ = sync_fund_inner(state, fund_id, 2).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::{Duration, Utc};
    use rust_decimal::dec;

    use super::*;
    use crate::app::notifier::Notifier;
    use crate::app::server::{AppState, ResearchServices};
    use crate::app::storage::Store;
    use crate::domain::alerts::{
        AlertDeliveryMode, AlertKind, AlertScope, AlertSeverity, NewResearchAlert, PressRelease,
    };
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::transaction::{Transaction, TransactionType};
    use crate::market_data::{MockProvider, QuoteSummary};

    #[tokio::test]
    async fn weekly_digest_does_not_drain_alerts_when_no_enabled_channels() {
        let store = Store::open_in_memory().unwrap();
        let portfolio = store.get_or_create_default_portfolio().unwrap();
        let asset = Asset::new(
            Ticker::new("VKTX"),
            "Viking Therapeutics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset).unwrap();
        let buy = Transaction::new(
            portfolio.id(),
            asset.id(),
            Utc::now().date_naive(),
            TransactionType::buy(dec!(10), dec!(40)).unwrap(),
            None,
        )
        .unwrap();
        store.upsert_transaction(&buy).unwrap();

        let now = Utc::now();
        let inserted = store
            .insert_alerts_deduped(&[NewResearchAlert {
                asset_id: Some(asset.id()),
                fund_id: None,
                scope: AlertScope::Held,
                kind: AlertKind::PressRelease,
                severity: AlertSeverity::Warning,
                delivery_mode: AlertDeliveryMode::WeeklyDigest,
                title: "Pending digest PR".into(),
                body: "Body".into(),
                dedupe_key: "test:pending-digest:1".into(),
                link_target: None,
                triggered_at: now,
            }])
            .unwrap();
        assert_eq!(inserted.len(), 1);

        let store_mutex = std::sync::Mutex::new(store);
        let notifier = Notifier::new();
        let report = run_weekly_digest(&store_mutex, &notifier, Some(7), true, None)
            .await
            .expect("digest succeeds with 0 channels");
        assert_eq!(report.dispatched_channels, 0);

        let still_pending = store_mutex
            .lock()
            .unwrap()
            .list_pending_digest_alerts()
            .unwrap();
        assert_eq!(
            still_pending.len(),
            1,
            "pending digest alerts must not be marked notified when 0 channels delivered"
        );
    }

    #[tokio::test]
    async fn alert_check_skips_cached_baseline_prs_and_stale_quotes() {
        let store = Store::open_in_memory().unwrap();
        let portfolio = store.get_or_create_default_portfolio().unwrap();
        let asset = Asset::new(
            Ticker::new("VKTX"),
            "Viking Therapeutics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset).unwrap();
        let buy = Transaction::new(
            portfolio.id(),
            asset.id(),
            Utc::now().date_naive(),
            TransactionType::buy(dec!(10), dec!(40)).unwrap(),
            None,
        )
        .unwrap();
        store.upsert_transaction(&buy).unwrap();

        let now = Utc::now();
        // Save a baseline material PR (first sync)
        let pr = PressRelease {
            asset_id: asset.id(),
            guid: "baseline-pr-1".into(),
            source: "GlobeNewswire".into(),
            title: "FDA Approves Phase 3 Protocol".into(),
            url: Some("https://example.com/pr".into()),
            published_at: now - Duration::hours(2),
            is_material_pr: true,
            fetched_at: now,
        };
        let (was_first, _) = store.save_press_releases(asset.id(), &[pr]).unwrap();
        assert!(was_first);

        // Cache a stale Friday quote (> 24h old) with a huge price move
        let stale_quote = QuoteSummary {
            symbol: asset.market_symbol().to_string(),
            price: dec!(55),
            previous_close: Some(dec!(40)),
            day_change: Some(dec!(15)),
            day_change_pct: Some(dec!(37.5)),
            day_high: None,
            day_low: None,
            volume: None,
            fifty_two_week_high: None,
            fifty_two_week_low: None,
            first_trade_date: None,
            as_of: now - Duration::hours(36),
        };
        store
            .upsert_cached_quote(asset.market_symbol(), &stale_quote)
            .unwrap();

        let state = AppState::new(store, MockProvider::new(), Duration::minutes(15))
            .with_research_services(ResearchServices::default());

        let report = run_alert_check(&state, false, false).await.unwrap();
        assert_eq!(
            report.new_alerts, 0,
            "baseline cached PRs (sync_feeds=false) and stale >24h quotes must not emit alerts"
        );
    }

    #[tokio::test]
    async fn background_trials_sync_emits_class_read_through_for_unscoped_rival() {
        use crate::app::storage::AlertFilter;
        use crate::domain::research::{
            ClinicalTrial, ClinicalTrialSearchHit, DrugModality, DrugProgram, ProgramStage,
        };
        use crate::domain::target_biology::{
            BiologicalTarget, ProgramTargetLink, TargetActionType,
        };
        use crate::ids::{BiologicalTargetId, ClinicalTrialId, DrugProgramId};
        use crate::research_data::MockResearchProvider;

        let store = Store::open_in_memory().unwrap();
        let now = Utc::now();

        let my_asset = Asset::new(
            Ticker::new("MYCO"),
            "My Biotech",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let rival_asset = Asset::new(
            Ticker::new("RIVL"),
            "Unscoped Rival",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&my_asset).unwrap();
        store.upsert_asset(&rival_asset).unwrap();

        // Watchlist MYCO only; leave RIVL completely unscoped
        let wl = store.create_watchlist("Biotech").unwrap();
        store.add_watchlist_member(wl.id, my_asset.id()).unwrap();

        let target = BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "KRAS".into(),
            name: "KRAS".into(),
            ensembl_id: Some("ENSG00000133703".into()),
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

        let my_prog = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: my_asset.id(),
            name: "MYCO-101".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "KRAS inhibitor".into(),
            indication: "NSCLC".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: None,
            probability_of_success: None,
            ownership_pct: None,
            peak_sales_multiple: None,
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
        let rival_prog = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: rival_asset.id(),
            name: "RIVL-99".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "KRAS inhibitor".into(),
            indication: "NSCLC".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: None,
            probability_of_success: None,
            ownership_pct: None,
            peak_sales_multiple: None,
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
        store.create_drug_program(&my_prog).unwrap();
        store.create_drug_program(&rival_prog).unwrap();

        for pid in [my_prog.id, rival_prog.id] {
            store
                .upsert_program_target_link(&ProgramTargetLink {
                    program_id: pid,
                    target_id: target.id,
                    action_type: TargetActionType::Inhibitor,
                    notes: String::new(),
                    created_at: now,
                })
                .unwrap();
        }

        let rival_trial = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: rival_asset.id(),
            program_id: Some(rival_prog.id),
            nct_id: "NCT07770001".into(),
            brief_title: "RIVL Phase 2 KRAS".into(),
            phase: "PHASE2".into(),
            overall_status: "RECRUITING".into(),
            enrollment: Some(120),
            conditions: vec!["NSCLC".into()],
            interventions: vec!["RIVL-99".into()],
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            last_synced_at: None,
            source: "clinicaltrials_gov".into(),
            external_id: Some("NCT07770001".into()),
            protocol: None,
            endpoint_hardness_override: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };
        store.create_clinical_trial(&rival_trial).unwrap();

        let mock_research = Arc::new(MockResearchProvider::new().with_trial(
            ClinicalTrialSearchHit {
                nct_id: "NCT07770001".into(),
                brief_title: "RIVL Phase 2 KRAS".into(),
                phase: "PHASE2".into(),
                overall_status: "TERMINATED".into(),
                enrollment: Some(45),
                conditions: vec!["NSCLC".into()],
                interventions: vec!["RIVL-99".into()],
                primary_completion_date: None,
                primary_completion_precision: None,
                completion_date: None,
                sponsor: "Unscoped Rival".into(),
                protocol: None,
            },
        ));
        let research = ResearchServices {
            clinical_trials: Arc::clone(&mock_research) as _,
            target_biology: Arc::clone(&mock_research) as _,
            literature: mock_research as _,
            ..ResearchServices::default()
        };

        let state = AppState::new(store, MockProvider::new(), Duration::minutes(15))
            .with_research_services(research);

        run_background_trials_sync(&state).await;

        let alerts = {
            let guard = state.store_arc().lock().unwrap();
            guard.list_research_alerts(&AlertFilter::default()).unwrap()
        };
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].kind, AlertKind::ClassReadThrough);
        assert_eq!(alerts[0].asset_id, Some(my_asset.id()));
        assert!(alerts[0].title.contains("KRAS"));
    }
}
