//! Phase 6E orchestration: resolved alert settings, asset dossier assembly,
//! alert evaluation + push dispatch, weekly digest runner, and dual-cadence
//! background tokio scheduler for `tome serve`.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use rust_decimal::dec;
use serde::Serialize;

use crate::app::notifier::Notifier;
use crate::app::server::{AppState, ResearchServices};
use crate::app::storage::{CatalystFilter, StorageError, Store};
use crate::domain::alerts::{
    AlertDeliveryMode, AlertScope, AssetDossier, DEFAULT_CATALYST_LEAD_DAYS,
    DEFAULT_INTRADAY_INTERVAL_MINUTES, DEFAULT_POLLER_ENABLED, DEFAULT_PR_KEYWORDS,
    DEFAULT_PRICE_SPIKE_HELD_PCT, DEFAULT_PRICE_SPIKE_WATCH_PCT, DEFAULT_RUNWAY_WARNING_MONTHS,
    DEFAULT_TRIALS_INTERVAL_HOURS, DEFAULT_WEEKLY_DIGEST_DAY, DEFAULT_WEEKLY_DIGEST_HORIZON_DAYS,
    DEFAULT_WEEKLY_DIGEST_TIME, DEFAULT_WEEKLY_DIGEST_TIMEZONE, DossierMarketSnapshot,
    KEY_CATALYST_LEAD_DAYS, KEY_INTRADAY_INTERVAL_MINUTES, KEY_LAST_WEEKLY_DIGEST_ISO_WEEK,
    KEY_POLLER_ENABLED, KEY_PR_KEYWORDS, KEY_PRICE_SPIKE_HELD_PCT, KEY_PRICE_SPIKE_WATCH_PCT,
    KEY_RUNWAY_WARNING_MONTHS, KEY_TRIALS_INTERVAL_HOURS, KEY_WEEKLY_DIGEST_DAY,
    KEY_WEEKLY_DIGEST_HORIZON_DAYS, KEY_WEEKLY_DIGEST_TIME, KEY_WEEKLY_DIGEST_TIMEZONE,
    NewResearchAlert, PressRelease, ResearchAlert, WeeklyDigest,
};
use crate::domain::asset::{Asset, Currency};
use crate::domain::funds::{Fund13fFiling, TrackedFund};
use crate::domain::research::{PROVIDER_SEC_CIK, RunwaySummary};
use crate::engine::alerts::{
    AlertEvalConfig, DigestAssetInput, build_weekly_digest, evaluate_catalyst_alerts,
    evaluate_low_runway_alert, evaluate_press_release_alerts, evaluate_price_spike_alert,
    evaluate_sec_filing_alerts, evaluate_trial_shift_alert, parse_lead_days, parse_pr_keywords,
    policy_map, render_digest_markdown, should_send_weekly_digest,
};
use crate::engine::funds::{
    FundLatestQuarter, compute_fund_quarter_diff, compute_ticker_fund_ownership,
    resolve_effective_quarter_holdings,
};
use crate::engine::research::{
    compute_enterprise_value_usd, compute_pipeline_valuation, compute_runway, diff_clinical_trial,
};
use crate::ids::{AssetId, TrackedFundId};
use crate::market_data::{FxRates, MarketDataProvider};

// ---------------------------------------------------------------------------
// Settings Resolution (DB + TOME_* Env Overrides)
// ---------------------------------------------------------------------------

pub const ENV_POLLER_ENABLED: &str = "TOME_POLLER_ENABLED";
pub const ENV_INTRADAY_INTERVAL_MINUTES: &str = "TOME_INTRADAY_INTERVAL_MINUTES";
pub const ENV_TRIALS_INTERVAL_HOURS: &str = "TOME_TRIALS_INTERVAL_HOURS";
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
        .unwrap_or(6)
        .clamp(1, 168);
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

pub async fn sync_asset_press_releases(
    store: &Mutex<Store>,
    research: &ResearchServices,
    notifier: &Notifier,
    asset: &Asset,
    notify: bool,
) -> Result<PressReleaseSyncReport, String> {
    let (ir_rss_url, keywords) = {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        let feed = guard
            .get_asset_feed(asset.id())
            .map_err(|e| e.to_string())?;
        let db_settings = guard.list_settings().map_err(|e| e.to_string())?;
        let resolved = ResolvedAlertSettings::from_db(&db_settings);
        (feed.and_then(|f| f.ir_rss_url), resolved.pr_keywords)
    };

    let fetched = research
        .press_releases
        .fetch_press_releases(asset, ir_rss_url.as_deref(), &keywords)
        .await
        .map_err(|e| e.to_string())?;
    let fetched_count = fetched.len();

    let (was_first_sync, newly_inserted, new_alerts, enabled_channels) = {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        let (was_first, inserted) = guard
            .save_press_releases(asset.id(), &fetched)
            .map_err(|e| e.to_string())?;

        let new_alerts = if was_first || inserted.is_empty() {
            Vec::new()
        } else {
            let scope = resolve_asset_scope(&guard, asset.id()).map_err(|e| e.to_string())?;
            if let Some(scope) = scope {
                let policies = policy_map(&guard.list_alert_policies().map_err(|e| e.to_string())?);
                let settings = ResolvedAlertSettings::from_db(
                    &guard.list_settings().map_err(|e| e.to_string())?,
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
                    .map_err(|e| e.to_string())?
            } else {
                Vec::new()
            }
        };

        let channels = if notify && !new_alerts.is_empty() {
            guard
                .list_notification_channels()
                .map_err(|e| e.to_string())?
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
    store: &Mutex<Store>,
    provider: &P,
    research: &ResearchServices,
    notifier: &Notifier,
    notify: bool,
    sync_feeds: bool,
) -> Result<AlertCheckReport, String> {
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
    let mut quotes_by_asset: HashMap<AssetId, (Decimal, Decimal)> = HashMap::new();

    if sync_feeds {
        for (asset, _) in &scoped_assets {
            // 1. Sync PRs (outside Store lock)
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

            // 2. Refresh quote summary for intraday price-spike safety net
            if let Ok(qs) = provider.quote_summary(asset).await {
                if let Some(pct) = qs.day_change_pct {
                    quotes_by_asset.insert(asset.id(), (qs.price, pct));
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

            // Press releases: use newly fetched PRs if we synced, else recent cached PRs
            // (only if the asset has already had a baseline sync).
            let prs_to_check = if let Some(newly) = fresh_prs_by_asset.get(&asset.id()) {
                newly.clone()
            } else if !sync_feeds {
                guard
                    .list_press_releases(asset.id(), 25)
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            candidates.extend(evaluate_press_release_alerts(
                asset,
                *scope,
                &prs_to_check,
                &policies,
                &eval_cfg,
                now,
            ));

            // Fresh SEC filings (<=48h)
            let filings = guard
                .list_sec_filings(asset.id(), None, Some(20))
                .unwrap_or_default();
            candidates.extend(evaluate_sec_filing_alerts(
                asset, *scope, &filings, &policies, &eval_cfg, now,
            ));

            // Low runway
            if let Ok(Some(fin)) = guard.get_biotech_financials(asset.id()) {
                let runway = compute_runway(&fin, today);
                if let Some(alert) =
                    evaluate_low_runway_alert(asset, *scope, &runway, &policies, &eval_cfg, now)
                {
                    candidates.push(alert);
                }
            }

            // Intraday price spike (from live refresh or cached quote)
            let quote_pair = quotes_by_asset.get(&asset.id()).copied().or_else(|| {
                guard
                    .get_cached_quote(asset.market_symbol())
                    .ok()
                    .flatten()
                    .and_then(|q| q.day_change_pct.map(|pct| (q.price, pct)))
            });
            if let Some((price, day_pct)) = quote_pair
                && let Some(alert) = evaluate_price_spike_alert(
                    asset, *scope, price, day_pct, &policies, &eval_cfg, now,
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

pub async fn dispatch_instant_alerts(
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
            runways_by_asset.insert(fin.asset_id, compute_runway(&fin, today));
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

        let digest = build_weekly_digest(
            &inputs,
            &pending_alerts,
            &ticker_map,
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
        if let Ok(guard) = store.lock() {
            if dispatched_channels > 0 || enabled_channels.is_empty() {
                let _ = guard.mark_alerts_notified(&included_ids);
            }
            if let Some(ref iso_week) = record_iso_week
                && (dispatched_channels > 0 || enabled_channels.is_empty())
            {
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
    let runway = biotech_financials
        .as_ref()
        .map(|fin| compute_runway(fin, today));

    let programs = store.list_drug_programs(asset_id)?;
    let pipeline_valuation = if !programs.is_empty() {
        let fx = load_cached_usd_fx(store)?;
        let total_cash = runway.as_ref().and_then(|r| r.total_cash);
        let cash_ccy = runway.as_ref().map(|r| r.reporting_currency.as_str());
        let ev_usd = compute_enterprise_value_usd(
            market.as_ref().and_then(|m| m.market_cap),
            asset.currency(),
            total_cash,
            cash_ccy,
            &fx,
        );
        Some(compute_pipeline_valuation(&programs, ev_usd))
    } else {
        None
    };

    let trials = store.list_clinical_trials(asset_id)?;
    let catalysts = store.list_asset_catalysts(asset_id)?;
    let filings = store.list_sec_filings(asset_id, None, Some(50))?;
    let press_releases = store.list_press_releases(asset_id, 50)?;

    let shares_outstanding = biotech_financials
        .as_ref()
        .and_then(|f| f.shares_outstanding);
    let fund_ownership = compute_cached_fund_ownership(store, &asset, shares_outstanding)?;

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
    }))
}

fn load_cached_usd_fx(store: &Store) -> Result<FxRates, StorageError> {
    let mut fx = FxRates::new();
    for ccy in [Currency::Eur, Currency::Gbp, Currency::Chf, Currency::Jpy] {
        let direct = FxRates::yahoo_symbol(ccy, Currency::Usd);
        if let Some(cached) = store.get_cached_price(&direct)? {
            fx.insert(ccy, Currency::Usd, cached.price);
            continue;
        }
        let inverse = FxRates::yahoo_symbol(Currency::Usd, ccy);
        if let Some(cached) = store.get_cached_price(&inverse)? {
            fx.insert(Currency::Usd, ccy, cached.price);
        }
    }
    Ok(fx)
}

fn compute_cached_fund_ownership(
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
        let mut last_intraday = tokio::time::Instant::now()
            .checked_sub(Duration::from_secs(60 * 60))
            .unwrap_or_else(tokio::time::Instant::now);
        let mut last_trials = tokio::time::Instant::now();
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        // Skip the immediate startup tick so `tome serve` boots cleanly without network bursts.
        tick.tick().await;

        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = tick.tick() => {
                    let settings = {
                        let Ok(guard) = state.store_arc().lock() else { continue; };
                        let Ok(db) = guard.list_settings() else { continue; };
                        ResolvedAlertSettings::from_db(&db)
                    };
                    if !settings.poller_enabled {
                        continue;
                    }

                    // 1. Intraday breaking alert poller
                    let intraday_interval = Duration::from_secs(settings.intraday_interval_minutes * 60);
                    if last_intraday.elapsed() >= intraday_interval {
                        last_intraday = tokio::time::Instant::now();
                        let _ = run_alert_check(
                            state.store_arc(),
                            state.provider_ref(),
                            state.research_services(),
                            state.notifier(),
                            true,
                            true,
                        )
                        .await;
                    }

                    // 2. ClinicalTrials.gov tracked study diff sync
                    let trials_interval = Duration::from_secs(settings.trials_interval_hours * 3600);
                    if last_trials.elapsed() >= trials_interval {
                        last_trials = tokio::time::Instant::now();
                        run_background_trials_sync(&state).await;
                    }

                    // 3. Restart-safe start-of-week digest check
                    if let Some(iso_week) = should_send_weekly_digest(
                        Utc::now(),
                        &settings.weekly_digest_day,
                        &settings.weekly_digest_time,
                        &settings.weekly_digest_timezone,
                        settings.last_weekly_digest_iso_week.as_deref(),
                    ) {
                        let _ = run_weekly_digest(
                            state.store_arc(),
                            state.notifier(),
                            Some(settings.weekly_digest_horizon_days),
                            true,
                            Some(iso_week),
                        )
                        .await;
                    }
                }
            }
        }
    })
}

async fn run_background_trials_sync<P: MarketDataProvider>(state: &AppState<P>) {
    let (scoped, policies) = {
        let Ok(guard) = state.store_arc().lock() else {
            return;
        };
        let Ok(scoped) = load_scoped_assets(&guard) else {
            return;
        };
        let Ok(pols) = guard.list_alert_policies() else {
            return;
        };
        (scoped, policy_map(&pols))
    };

    for (asset, scope) in scoped {
        let trials = {
            let Ok(guard) = state.store_arc().lock() else {
                break;
            };
            guard.list_clinical_trials(asset.id()).unwrap_or_default()
        };
        if trials.is_empty() {
            continue;
        }
        let Ok(_sync_guard) = state.try_begin_sync(asset.id(), "clinical_trials") else {
            continue;
        };

        let now = Utc::now();
        let mut updated_trials = Vec::new();
        let mut alert_candidates = Vec::new();

        for mut existing in trials {
            let Ok(hit) = state
                .research_services()
                .clinical_trials
                .fetch_study(&existing.nct_id)
                .await
            else {
                continue;
            };
            let diff = diff_clinical_trial(&existing, &hit);
            if diff.status_changed {
                existing.prev_status = Some(existing.overall_status.clone());
            }
            if diff.primary_completion_changed {
                existing.prev_primary_completion_date = existing.primary_completion_date;
            }
            existing.brief_title = hit.brief_title;
            existing.phase = hit.phase;
            if !hit.overall_status.trim().is_empty() {
                existing.overall_status = hit.overall_status.trim().to_string();
            }
            existing.conditions = hit.conditions;
            existing.interventions = hit.interventions;
            existing.enrollment = hit.enrollment;
            existing.primary_completion_date = hit.primary_completion_date;
            existing.primary_completion_precision = hit.primary_completion_precision;
            existing.completion_date = hit.completion_date;
            existing.last_synced_at = Some(now);
            existing.updated_at = now;

            if let Some(alert) =
                evaluate_trial_shift_alert(&asset, scope, &existing, &diff, &policies, now)
            {
                alert_candidates.push(alert);
            }
            updated_trials.push(existing);
        }

        let (new_alerts, channels) = {
            let Ok(guard) = state.store_arc().lock() else {
                continue;
            };
            let _ = guard.update_clinical_trials_batch(&updated_trials);
            let inserted = guard
                .insert_alerts_deduped(&alert_candidates)
                .unwrap_or_default();
            let channels: Vec<_> = guard
                .list_notification_channels()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c.enabled)
                .collect();
            (inserted, channels)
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
