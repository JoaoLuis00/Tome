//! Phase 6E domain types: Press Releases, Alert Policies, Notification Channels,
//! Research Alerts, Weekly Digest, and Asset Dossier Export.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::{Asset, Currency};
use crate::domain::funds::TickerFundOwnershipSummary;
use crate::domain::research::{
    AnalystRating, AssetThesis, BiotechFinancials, Catalyst, ClinicalTrial, DrugProgram,
    PipelineValuationSummary, ResearchNote, RunwaySummary, SecFiling,
};
use crate::ids::{AssetId, NotificationChannelId, ResearchAlertId, TrackedFundId};

// ---------------------------------------------------------------------------
// App Settings Keys & Defaults (6E)
// ---------------------------------------------------------------------------

pub const KEY_POLLER_ENABLED: &str = "poller_enabled";
pub const KEY_INTRADAY_INTERVAL_MINUTES: &str = "intraday_interval_minutes";
pub const KEY_TRIALS_INTERVAL_HOURS: &str = "trials_interval_hours";
pub const KEY_WEEKLY_DIGEST_DAY: &str = "weekly_digest_day";
pub const KEY_WEEKLY_DIGEST_TIME: &str = "weekly_digest_time";
pub const KEY_WEEKLY_DIGEST_TIMEZONE: &str = "weekly_digest_timezone";
pub const KEY_LAST_WEEKLY_DIGEST_ISO_WEEK: &str = "last_weekly_digest_iso_week";
pub const KEY_WEEKLY_DIGEST_HORIZON_DAYS: &str = "weekly_digest_horizon_days";
pub const KEY_CATALYST_LEAD_DAYS: &str = "catalyst_lead_days";
pub const KEY_RUNWAY_WARNING_MONTHS: &str = "runway_warning_months";
pub const KEY_PRICE_SPIKE_HELD_PCT: &str = "price_spike_held_pct";
pub const KEY_PRICE_SPIKE_WATCH_PCT: &str = "price_spike_watch_pct";
pub const KEY_PR_KEYWORDS: &str = "pr_keywords";

pub const DEFAULT_POLLER_ENABLED: &str = "true";
pub const DEFAULT_INTRADAY_INTERVAL_MINUTES: &str = "20";
pub const DEFAULT_TRIALS_INTERVAL_HOURS: &str = "6";
pub const DEFAULT_WEEKLY_DIGEST_DAY: &str = "monday";
pub const DEFAULT_WEEKLY_DIGEST_TIME: &str = "08:00";
pub const DEFAULT_WEEKLY_DIGEST_TIMEZONE: &str = "UTC";
pub const DEFAULT_WEEKLY_DIGEST_HORIZON_DAYS: &str = "7";
pub const DEFAULT_CATALYST_LEAD_DAYS: &str = "7,1";
pub const DEFAULT_RUNWAY_WARNING_MONTHS: &str = "12";
pub const DEFAULT_PRICE_SPIKE_HELD_PCT: &str = "10";
pub const DEFAULT_PRICE_SPIKE_WATCH_PCT: &str = "15";
pub const DEFAULT_PR_KEYWORDS: &str = "FDA,PDUFA,Phase,topline,clinical,CRL,approval,offering,hold,trial,NDA,BLA,IND,breakthrough,orphan,fast track,readout,interim,efficacy,safety,acquisition,merger,partnership";

// ---------------------------------------------------------------------------
// Press Releases & Asset Feeds
// ---------------------------------------------------------------------------

/// Optional direct Company IR RSS feed URL and last PR sync marker per asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetFeed {
    pub asset_id: AssetId,
    pub ir_rss_url: Option<String>,
    pub last_pr_synced_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

/// Cached press release fetched from a wire-filtered RSS or Company IR RSS feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PressRelease {
    pub asset_id: AssetId,
    pub guid: String,
    pub source: String,
    pub title: String,
    pub url: Option<String>,
    pub published_at: DateTime<Utc>,
    pub is_material_pr: bool,
    pub fetched_at: DateTime<Utc>,
}

/// Validate a custom Company IR RSS URL (must be http:// or https://).
pub fn validate_http_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL must not be empty".to_string());
    }
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("URL must start with http:// or https://".to_string());
    }
    if trimmed.len() <= "https://".len() || trimmed.contains(char::is_whitespace) {
        return Err("URL is malformed".to_string());
    }
    Ok(trimmed.to_string())
}

// ---------------------------------------------------------------------------
// Alert Enums & Policies
// ---------------------------------------------------------------------------

/// The 10 research alert categories configurable in the Held vs Watchlist matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    CatalystUpcoming,
    PressRelease,
    SecMaterial8K,
    SecDilution,
    TrialShift,
    PriceSpike,
    LowRunway,
    SecFinancial,
    SecOwnership,
    Fund13fUpdate,
}

impl AlertKind {
    pub const ALL: [AlertKind; 10] = [
        AlertKind::CatalystUpcoming,
        AlertKind::PressRelease,
        AlertKind::SecMaterial8K,
        AlertKind::SecDilution,
        AlertKind::TrialShift,
        AlertKind::PriceSpike,
        AlertKind::LowRunway,
        AlertKind::SecFinancial,
        AlertKind::SecOwnership,
        AlertKind::Fund13fUpdate,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            AlertKind::CatalystUpcoming => "catalyst_upcoming",
            AlertKind::PressRelease => "press_release",
            AlertKind::SecMaterial8K => "sec_material_8k",
            AlertKind::SecDilution => "sec_dilution",
            AlertKind::TrialShift => "trial_shift",
            AlertKind::PriceSpike => "price_spike",
            AlertKind::LowRunway => "low_runway",
            AlertKind::SecFinancial => "sec_financial",
            AlertKind::SecOwnership => "sec_ownership",
            AlertKind::Fund13fUpdate => "fund_13f_update",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            AlertKind::CatalystUpcoming => "Upcoming Catalyst",
            AlertKind::PressRelease => "Material Press Release / IR RSS",
            AlertKind::SecMaterial8K => "SEC Material Event (8-K / 6-K)",
            AlertKind::SecDilution => "SEC Dilution Filing (S-3 / 424B5 / S-1)",
            AlertKind::TrialShift => "Clinical Trial Status / Date Shift",
            AlertKind::PriceSpike => "Intraday Price Spike",
            AlertKind::LowRunway => "Low Cash Runway",
            AlertKind::SecFinancial => "SEC Financial Filing (10-K / 10-Q)",
            AlertKind::SecOwnership => "SEC Ownership (Form 4 / 13D / 13G)",
            AlertKind::Fund13fUpdate => "Tracked Hedge Fund 13F Update",
        }
    }
}

impl fmt::Display for AlertKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "catalyst_upcoming" => Ok(AlertKind::CatalystUpcoming),
            "press_release" => Ok(AlertKind::PressRelease),
            "sec_material_8k" => Ok(AlertKind::SecMaterial8K),
            "sec_dilution" => Ok(AlertKind::SecDilution),
            "trial_shift" => Ok(AlertKind::TrialShift),
            "price_spike" => Ok(AlertKind::PriceSpike),
            "low_runway" => Ok(AlertKind::LowRunway),
            "sec_financial" => Ok(AlertKind::SecFinancial),
            "sec_ownership" => Ok(AlertKind::SecOwnership),
            "fund_13f_update" => Ok(AlertKind::Fund13fUpdate),
            other => Err(format!("unknown alert kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertDeliveryMode {
    Off,
    InApp,
    WeeklyDigest,
    InstantPush,
}

impl AlertDeliveryMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AlertDeliveryMode::Off => "off",
            AlertDeliveryMode::InApp => "in_app",
            AlertDeliveryMode::WeeklyDigest => "weekly_digest",
            AlertDeliveryMode::InstantPush => "instant_push",
        }
    }
}

impl fmt::Display for AlertDeliveryMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertDeliveryMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Ok(AlertDeliveryMode::Off),
            "in_app" => Ok(AlertDeliveryMode::InApp),
            "weekly_digest" => Ok(AlertDeliveryMode::WeeklyDigest),
            "instant_push" => Ok(AlertDeliveryMode::InstantPush),
            other => Err(format!("unknown alert delivery mode: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertScope {
    Held,
    Watchlist,
    Fund,
}

impl AlertScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            AlertScope::Held => "held",
            AlertScope::Watchlist => "watchlist",
            AlertScope::Fund => "fund",
        }
    }

    pub fn tag(&self) -> &'static str {
        match self {
            AlertScope::Held => "[HELD]",
            AlertScope::Watchlist => "[WATCH]",
            AlertScope::Fund => "[13F]",
        }
    }
}

impl fmt::Display for AlertScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertScope {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "held" => Ok(AlertScope::Held),
            "watchlist" => Ok(AlertScope::Watchlist),
            "fund" => Ok(AlertScope::Fund),
            other => Err(format!("unknown alert scope: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

impl AlertSeverity {
    pub fn as_str(&self) -> &'static str {
        match self {
            AlertSeverity::Info => "info",
            AlertSeverity::Warning => "warning",
            AlertSeverity::Critical => "critical",
        }
    }
}

impl fmt::Display for AlertSeverity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AlertSeverity {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "info" => Ok(AlertSeverity::Info),
            "warning" => Ok(AlertSeverity::Warning),
            "critical" => Ok(AlertSeverity::Critical),
            other => Err(format!("unknown alert severity: {other}")),
        }
    }
}

/// Per-alert-kind routing policy for Portfolio (Held) vs Watchlist assets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertPolicy {
    pub alert_kind: AlertKind,
    pub held_mode: AlertDeliveryMode,
    pub watchlist_mode: AlertDeliveryMode,
}

/// Default alert policy matrix matching the Phase 6 blueprint.
pub fn default_alert_policies() -> Vec<AlertPolicy> {
    use AlertDeliveryMode::{InApp, InstantPush, Off, WeeklyDigest};
    use AlertKind::*;

    vec![
        AlertPolicy {
            alert_kind: CatalystUpcoming,
            held_mode: WeeklyDigest,
            watchlist_mode: WeeklyDigest,
        },
        AlertPolicy {
            alert_kind: PressRelease,
            held_mode: InstantPush,
            watchlist_mode: InApp,
        },
        AlertPolicy {
            alert_kind: SecMaterial8K,
            held_mode: InstantPush,
            watchlist_mode: InApp,
        },
        AlertPolicy {
            alert_kind: SecDilution,
            held_mode: InstantPush,
            watchlist_mode: InstantPush,
        },
        AlertPolicy {
            alert_kind: TrialShift,
            held_mode: InstantPush,
            watchlist_mode: WeeklyDigest,
        },
        AlertPolicy {
            alert_kind: PriceSpike,
            held_mode: InstantPush,
            watchlist_mode: Off,
        },
        AlertPolicy {
            alert_kind: LowRunway,
            held_mode: WeeklyDigest,
            watchlist_mode: WeeklyDigest,
        },
        AlertPolicy {
            alert_kind: SecFinancial,
            held_mode: WeeklyDigest,
            watchlist_mode: InApp,
        },
        AlertPolicy {
            alert_kind: SecOwnership,
            held_mode: InApp,
            watchlist_mode: Off,
        },
        AlertPolicy {
            alert_kind: Fund13fUpdate,
            held_mode: WeeklyDigest,
            watchlist_mode: WeeklyDigest,
        },
    ]
}

// ---------------------------------------------------------------------------
// Notification Channels
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationChannelKind {
    Ntfy,
    Discord,
    Telegram,
    Webhook,
}

impl NotificationChannelKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            NotificationChannelKind::Ntfy => "ntfy",
            NotificationChannelKind::Discord => "discord",
            NotificationChannelKind::Telegram => "telegram",
            NotificationChannelKind::Webhook => "webhook",
        }
    }
}

impl fmt::Display for NotificationChannelKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for NotificationChannelKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ntfy" => Ok(NotificationChannelKind::Ntfy),
            "discord" => Ok(NotificationChannelKind::Discord),
            "telegram" => Ok(NotificationChannelKind::Telegram),
            "webhook" => Ok(NotificationChannelKind::Webhook),
            other => Err(format!("unknown notification channel kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NtfyConfig {
    #[serde(default)]
    pub server_url: Option<String>,
    pub topic: String,
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscordConfig {
    pub webhook_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramConfig {
    pub bot_token: String,
    pub chat_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookConfig {
    pub url: String,
    #[serde(default)]
    pub secret_header_name: Option<String>,
    #[serde(default)]
    pub secret_header_value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationChannel {
    pub id: NotificationChannelId,
    pub name: String,
    pub kind: NotificationChannelKind,
    pub config_json: String,
    pub enabled: bool,
    pub last_sent_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Mask a secret token/URL showing only its last 4 characters.
pub fn mask_secret_value(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 4 {
        "****".to_string()
    } else {
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("****{tail}")
    }
}

/// Returns true if a string looks like our masked secret placeholder (`****...`).
pub fn is_masked_secret(raw: &str) -> bool {
    raw.starts_with("****")
}

/// Validate a channel's JSON config according to its kind and return canonical JSON.
pub fn validate_channel_config(
    kind: NotificationChannelKind,
    config_json: &str,
) -> Result<String, String> {
    match kind {
        NotificationChannelKind::Ntfy => {
            let mut cfg: NtfyConfig = serde_json::from_str(config_json)
                .map_err(|e| format!("invalid ntfy config: {e}"))?;
            cfg.topic = cfg.topic.trim().to_string();
            if cfg.topic.is_empty() {
                return Err("ntfy topic must not be empty".to_string());
            }
            if let Some(ref url) = cfg.server_url {
                let trimmed = url.trim();
                if trimmed.is_empty() {
                    cfg.server_url = None;
                } else {
                    cfg.server_url = Some(validate_http_url(trimmed)?);
                }
            }
            cfg.token = cfg
                .token
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
        NotificationChannelKind::Discord => {
            let mut cfg: DiscordConfig = serde_json::from_str(config_json)
                .map_err(|e| format!("invalid discord config: {e}"))?;
            cfg.webhook_url = validate_http_url(&cfg.webhook_url)?;
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
        NotificationChannelKind::Telegram => {
            let mut cfg: TelegramConfig = serde_json::from_str(config_json)
                .map_err(|e| format!("invalid telegram config: {e}"))?;
            cfg.bot_token = cfg.bot_token.trim().to_string();
            cfg.chat_id = cfg.chat_id.trim().to_string();
            if cfg.bot_token.is_empty() || cfg.chat_id.is_empty() {
                return Err("telegram bot_token and chat_id must not be empty".to_string());
            }
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
        NotificationChannelKind::Webhook => {
            let mut cfg: WebhookConfig = serde_json::from_str(config_json)
                .map_err(|e| format!("invalid webhook config: {e}"))?;
            cfg.url = validate_http_url(&cfg.url)?;
            cfg.secret_header_name = cfg
                .secret_header_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            cfg.secret_header_value = cfg
                .secret_header_value
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
    }
}

/// Produce a safe, masked `config_json` for API GET responses.
pub fn mask_channel_config(kind: NotificationChannelKind, config_json: &str) -> String {
    match kind {
        NotificationChannelKind::Ntfy => match serde_json::from_str::<NtfyConfig>(config_json) {
            Ok(mut cfg) => {
                cfg.token = cfg.token.map(|t| mask_secret_value(&t));
                serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string())
            }
            Err(_) => "{}".to_string(),
        },
        NotificationChannelKind::Discord => {
            match serde_json::from_str::<DiscordConfig>(config_json) {
                Ok(mut cfg) => {
                    cfg.webhook_url = mask_secret_value(&cfg.webhook_url);
                    serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string())
                }
                Err(_) => "{}".to_string(),
            }
        }
        NotificationChannelKind::Telegram => {
            match serde_json::from_str::<TelegramConfig>(config_json) {
                Ok(mut cfg) => {
                    cfg.bot_token = mask_secret_value(&cfg.bot_token);
                    serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string())
                }
                Err(_) => "{}".to_string(),
            }
        }
        NotificationChannelKind::Webhook => {
            match serde_json::from_str::<WebhookConfig>(config_json) {
                Ok(mut cfg) => {
                    cfg.secret_header_value =
                        cfg.secret_header_value.map(|v| mask_secret_value(&v));
                    serde_json::to_string(&cfg).unwrap_or_else(|_| "{}".to_string())
                }
                Err(_) => "{}".to_string(),
            }
        }
    }
}

/// Merge an updated channel config with an existing persisted config, preserving
/// secret fields when the incoming payload carries a masked placeholder (`****...`).
pub fn merge_channel_config_secrets(
    kind: NotificationChannelKind,
    existing_json: &str,
    incoming_json: &str,
) -> Result<String, String> {
    let merged = match kind {
        NotificationChannelKind::Ntfy => {
            let old = serde_json::from_str::<NtfyConfig>(existing_json).ok();
            let mut new_cfg: NtfyConfig = serde_json::from_str(incoming_json)
                .map_err(|e| format!("invalid ntfy config: {e}"))?;
            if let Some(ref token) = new_cfg.token
                && is_masked_secret(token)
            {
                new_cfg.token = old.and_then(|o| o.token);
            }
            serde_json::to_string(&new_cfg).map_err(|e| e.to_string())?
        }
        NotificationChannelKind::Discord => {
            let old = serde_json::from_str::<DiscordConfig>(existing_json).ok();
            let mut new_cfg: DiscordConfig = serde_json::from_str(incoming_json)
                .map_err(|e| format!("invalid discord config: {e}"))?;
            if is_masked_secret(&new_cfg.webhook_url)
                && let Some(o) = old
            {
                new_cfg.webhook_url = o.webhook_url;
            }
            serde_json::to_string(&new_cfg).map_err(|e| e.to_string())?
        }
        NotificationChannelKind::Telegram => {
            let old = serde_json::from_str::<TelegramConfig>(existing_json).ok();
            let mut new_cfg: TelegramConfig = serde_json::from_str(incoming_json)
                .map_err(|e| format!("invalid telegram config: {e}"))?;
            if is_masked_secret(&new_cfg.bot_token)
                && let Some(o) = old
            {
                new_cfg.bot_token = o.bot_token;
            }
            serde_json::to_string(&new_cfg).map_err(|e| e.to_string())?
        }
        NotificationChannelKind::Webhook => {
            let old = serde_json::from_str::<WebhookConfig>(existing_json).ok();
            let mut new_cfg: WebhookConfig = serde_json::from_str(incoming_json)
                .map_err(|e| format!("invalid webhook config: {e}"))?;
            if let Some(ref val) = new_cfg.secret_header_value
                && is_masked_secret(val)
            {
                new_cfg.secret_header_value = old.and_then(|o| o.secret_header_value);
            }
            serde_json::to_string(&new_cfg).map_err(|e| e.to_string())?
        }
    };
    validate_channel_config(kind, &merged)
}

// ---------------------------------------------------------------------------
// Research Alerts
// ---------------------------------------------------------------------------

/// Persisted alert event surfaced in the Alerts Inbox and/or pushed to channels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchAlert {
    pub id: ResearchAlertId,
    pub asset_id: Option<AssetId>,
    pub fund_id: Option<TrackedFundId>,
    pub scope: AlertScope,
    pub dedupe_key: String,
    pub kind: AlertKind,
    pub delivery_mode: AlertDeliveryMode,
    pub severity: AlertSeverity,
    pub title: String,
    pub body: String,
    pub link_target: Option<String>,
    pub triggered_at: DateTime<Utc>,
    pub read_at: Option<DateTime<Utc>>,
    pub notified_at: Option<DateTime<Utc>>,
}

/// Candidate alert generated by the pure alert evaluation engine prior to deduped persistence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewResearchAlert {
    pub asset_id: Option<AssetId>,
    pub fund_id: Option<TrackedFundId>,
    pub scope: AlertScope,
    pub dedupe_key: String,
    pub kind: AlertKind,
    pub delivery_mode: AlertDeliveryMode,
    pub severity: AlertSeverity,
    pub title: String,
    pub body: String,
    pub link_target: Option<String>,
    pub triggered_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Weekly Digest
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestCatalystItem {
    pub asset_id: AssetId,
    pub ticker: String,
    pub asset_name: String,
    pub scope: AlertScope,
    pub title: String,
    pub date_label: String,
    pub target_date: NaiveDate,
    pub days_until: i64,
    pub impact: String,
    pub is_fuzzy_window: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestRunwayItem {
    pub asset_id: AssetId,
    pub ticker: String,
    pub asset_name: String,
    pub scope: AlertScope,
    #[serde(with = "rust_decimal::serde::str")]
    pub runway_months: Decimal,
    pub cash_out_date: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestAlertItem {
    pub alert_id: ResearchAlertId,
    pub asset_id: Option<AssetId>,
    pub ticker: Option<String>,
    pub scope: AlertScope,
    pub kind: AlertKind,
    pub severity: AlertSeverity,
    pub title: String,
    pub body: String,
    pub triggered_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DigestSection {
    pub catalysts: Vec<DigestCatalystItem>,
    pub low_runway: Vec<DigestRunwayItem>,
    pub alerts: Vec<DigestAlertItem>,
}

impl DigestSection {
    pub fn is_empty(&self) -> bool {
        self.catalysts.is_empty() && self.low_runway.is_empty() && self.alerts.is_empty()
    }

    pub fn item_count(&self) -> usize {
        self.catalysts.len() + self.low_runway.len() + self.alerts.len()
    }
}

/// Prioritized start-of-week briefing: Portfolio Holdings first, Watchlist second, Funds third.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeeklyDigest {
    pub generated_at: DateTime<Utc>,
    pub as_of_date: NaiveDate,
    pub horizon_days: i64,
    pub held: DigestSection,
    pub watchlist: DigestSection,
    pub fund_updates: Vec<DigestAlertItem>,
}

impl WeeklyDigest {
    pub fn total_items(&self) -> usize {
        self.held.item_count() + self.watchlist.item_count() + self.fund_updates.len()
    }

    pub fn included_alert_ids(&self) -> Vec<ResearchAlertId> {
        let mut ids = Vec::new();
        for a in &self.held.alerts {
            ids.push(a.alert_id);
        }
        for a in &self.watchlist.alerts {
            ids.push(a.alert_id);
        }
        for a in &self.fund_updates {
            ids.push(a.alert_id);
        }
        ids
    }
}

// ---------------------------------------------------------------------------
// Asset Dossier Export
// ---------------------------------------------------------------------------

/// Decoupled market & consensus snapshot embedded inside an [`AssetDossier`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DossierMarketSnapshot {
    #[serde(with = "rust_decimal::serde::str_option")]
    pub price: Option<Decimal>,
    pub currency: Option<Currency>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub day_change_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub market_cap: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub target_low: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub target_mean: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub target_median: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub target_high: Option<Decimal>,
    pub recommendation_key: Option<String>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub recommendation_mean: Option<Decimal>,
    pub analyst_count: Option<u32>,
}

/// Complete research dossier for a single asset, exportable as JSON or Markdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetDossier {
    pub generated_at: DateTime<Utc>,
    pub asset: Asset,
    pub sec_cik: Option<String>,
    pub ir_rss_url: Option<String>,
    pub market: Option<DossierMarketSnapshot>,
    pub thesis: Option<AssetThesis>,
    pub notes: Vec<ResearchNote>,
    pub analyst_ratings: Vec<AnalystRating>,
    pub biotech_financials: Option<BiotechFinancials>,
    pub runway: Option<RunwaySummary>,
    pub programs: Vec<DrugProgram>,
    pub pipeline_valuation: Option<PipelineValuationSummary>,
    pub trials: Vec<ClinicalTrial>,
    pub catalysts: Vec<Catalyst>,
    pub fund_ownership: Option<TickerFundOwnershipSummary>,
    pub filings: Vec<SecFiling>,
    pub press_releases: Vec<PressRelease>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alert_kind_round_trip() {
        for kind in AlertKind::ALL {
            let parsed = AlertKind::from_str(kind.as_str()).expect("valid kind");
            assert_eq!(parsed, kind);
        }
    }

    #[test]
    fn default_policies_cover_all_kinds() {
        let policies = default_alert_policies();
        assert_eq!(policies.len(), AlertKind::ALL.len());
        for kind in AlertKind::ALL {
            assert!(policies.iter().any(|p| p.alert_kind == kind));
        }
    }

    #[test]
    fn mask_and_merge_channel_secrets_preserve_values() {
        let orig =
            r#"{"server_url":"https://ntfy.sh","topic":"tome-alerts","token":"tk_secret_9876"}"#;
        let masked = mask_channel_config(NotificationChannelKind::Ntfy, orig);
        assert!(masked.contains("****9876"));
        assert!(!masked.contains("tk_secret_9876"));

        let updated =
            r#"{"server_url":"https://ntfy.example.com","topic":"tome-2","token":"****9876"}"#;
        let merged = merge_channel_config_secrets(NotificationChannelKind::Ntfy, orig, updated)
            .expect("merge succeeds");
        let parsed: NtfyConfig = serde_json::from_str(&merged).unwrap();
        assert_eq!(parsed.token.as_deref(), Some("tk_secret_9876"));
        assert_eq!(parsed.topic, "tome-2");
    }

    #[test]
    fn validate_http_url_rejects_bad_schemes() {
        assert!(validate_http_url("https://ir.example.com/rss").is_ok());
        assert!(validate_http_url("http://localhost:8080/rss").is_ok());
        assert!(validate_http_url("file:///etc/passwd").is_err());
        assert!(validate_http_url("   ").is_err());
    }
}
