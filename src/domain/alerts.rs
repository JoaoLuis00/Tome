//! Phase 6E domain types: Press Releases, Alert Policies, Notification Channels,
//! Research Alerts, Weekly Digest, and Asset Dossier Export.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::asset::{Asset, Currency};
use crate::domain::catalyst_rubric::DossierRubricSummary;
use crate::domain::clinical_evidence::{
    DossierReadoutSummary, DossierTranslationalSummary, FdaDrugLabel,
};
use crate::domain::funds::TickerFundOwnershipSummary;
use crate::domain::operational_forensics::OperationalConvergenceCluster;
use crate::domain::research::{
    AnalystRating, AssetThesis, BiotechFinancials, Catalyst, ClinicalTrial, DrugProgram,
    PipelineValuationSummary, ResearchNote, RunwaySummary, SecFiling,
};
use crate::domain::target_biology::{DossierTargetSummary, LiteraturePaper};
use crate::ids::{AssetId, NotificationChannelId, ResearchAlertId, TrackedFundId};

// ---------------------------------------------------------------------------
// App Settings Keys & Defaults (6E)
// ---------------------------------------------------------------------------

pub const KEY_POLLER_ENABLED: &str = "poller_enabled";
pub const KEY_INTRADAY_INTERVAL_MINUTES: &str = "intraday_interval_minutes";
pub const KEY_TRIALS_INTERVAL_HOURS: &str = "trials_interval_hours";
pub const KEY_SEC_AUTO_SYNC_ENABLED: &str = "sec_auto_sync_enabled";
pub const KEY_SEC_HELD_INTERVAL_HOURS: &str = "sec_held_interval_hours";
pub const KEY_SEC_WATCH_INTERVAL_HOURS: &str = "sec_watch_interval_hours";
pub const KEY_FUNDS_AUTO_SYNC_ENABLED: &str = "funds_auto_sync_enabled";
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
pub const DEFAULT_TRIALS_INTERVAL_HOURS: &str = "12";
pub const DEFAULT_SEC_AUTO_SYNC_ENABLED: &str = "true";
pub const DEFAULT_SEC_HELD_INTERVAL_HOURS: &str = "3";
pub const DEFAULT_SEC_WATCH_INTERVAL_HOURS: &str = "24";
pub const DEFAULT_FUNDS_AUTO_SYNC_ENABLED: &str = "true";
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

/// Validate an HTTP/HTTPS URL (valid scheme, host, optional port; no whitespace, control chars, or userinfo).
pub fn validate_http_url(raw: &str) -> Result<String, String> {
    let (trimmed, _parsed) = parse_and_validate_http_url(raw)?;
    Ok(trimmed)
}

/// Validate a public HTTP/HTTPS URL suitable for external feeds (e.g. Company IR RSS),
/// rejecting loopback, private, link-local, metadata, and single-label internal hosts.
pub fn validate_public_http_url(raw: &str) -> Result<String, String> {
    let (trimmed, parsed) = parse_and_validate_http_url(raw)?;
    match parsed.host() {
        Some(url::Host::Ipv4(v4)) if is_non_public_ipv4(v4) => {
            return Err("URL host must be a public internet domain or address".to_string());
        }
        Some(url::Host::Ipv6(v6)) if is_non_public_ipv6(v6) => {
            return Err("URL host must be a public internet domain or address".to_string());
        }
        Some(url::Host::Domain(domain)) if is_non_public_domain(domain) => {
            return Err("URL host must be a public internet domain or address".to_string());
        }
        None => return Err("URL is missing a host".to_string()),
        _ => {}
    }
    Ok(trimmed)
}

fn validate_https_url(raw: &str) -> Result<String, String> {
    let (trimmed, parsed) = parse_and_validate_http_url(raw)?;
    if parsed.scheme() != "https" {
        return Err("URL must start with https://".to_string());
    }
    Ok(trimmed)
}

fn parse_and_validate_http_url(raw: &str) -> Result<(String, url::Url), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL must not be empty".to_string());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("URL must not contain whitespace or control characters".to_string());
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("invalid URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("URL must start with http:// or https://".to_string());
    }
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or("");
    if after_scheme.is_empty() || after_scheme.starts_with('/') {
        return Err("URL is missing a host".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URL must not contain userinfo".to_string());
    }
    if parsed.host().is_none() {
        return Err("URL is missing a host".to_string());
    }
    if parsed.port() == Some(0) {
        return Err("URL port must be >= 1".to_string());
    }
    Ok((trimmed.to_string(), parsed))
}

fn is_non_public_ipv4(v4: std::net::Ipv4Addr) -> bool {
    let oct = v4.octets();
    let is_cgnat = oct[0] == 100 && (oct[1] & 0xc0) == 64;
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_documentation()
        || is_cgnat
        || oct[0] == 0
}

fn is_non_public_ipv6(v6: std::net::Ipv6Addr) -> bool {
    let segs = v6.segments();
    let seg0 = segs[0];
    let is_ula = (seg0 & 0xfe00) == 0xfc00;
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    let is_site_local = (seg0 & 0xffc0) == 0xfec0;
    let is_documentation = seg0 == 0x2001 && segs[1] == 0x0db8;
    let is_nat64_non_public = seg0 == 0x0064
        && segs[1] == 0xff9b
        && segs[2] == 0
        && segs[3] == 0
        && segs[4] == 0
        && segs[5] == 0
        && is_non_public_ipv4(std::net::Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            segs[6] as u8,
            (segs[7] >> 8) as u8,
            segs[7] as u8,
        ));
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || is_ula
        || is_link_local
        || is_site_local
        || is_documentation
        || is_nat64_non_public
        || v6.to_ipv4_mapped().is_some_and(is_non_public_ipv4)
        || v6.to_ipv4().is_some_and(is_non_public_ipv4)
}

fn is_non_public_domain(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    lower.is_empty()
        || !lower.contains('.')
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".home.arpa")
}

fn is_valid_http_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn is_valid_http_header_value(val: &str) -> bool {
    !val.is_empty() && val.bytes().all(|b| (0x20..=0x7E).contains(&b))
}

// ---------------------------------------------------------------------------
// Alert Enums & Policies
// ---------------------------------------------------------------------------

/// The 12 research alert categories configurable in the Held vs Watchlist matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    CatalystUpcoming,
    PressRelease,
    #[serde(rename = "sec_material_8k")]
    SecMaterial8K,
    SecDilution,
    TrialShift,
    ClassReadThrough,
    OperationalConvergence,
    PriceSpike,
    LowRunway,
    SecFinancial,
    SecOwnership,
    #[serde(rename = "fund_13f_update")]
    Fund13fUpdate,
}

impl AlertKind {
    pub const ALL: [AlertKind; 12] = [
        AlertKind::CatalystUpcoming,
        AlertKind::PressRelease,
        AlertKind::SecMaterial8K,
        AlertKind::SecDilution,
        AlertKind::TrialShift,
        AlertKind::ClassReadThrough,
        AlertKind::OperationalConvergence,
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
            AlertKind::ClassReadThrough => "class_read_through",
            AlertKind::OperationalConvergence => "operational_convergence",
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
            AlertKind::ClassReadThrough => "Class Read-Through (Shared Target)",
            AlertKind::OperationalConvergence => "Operational Distress Convergence",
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
            "class_read_through" => Ok(AlertKind::ClassReadThrough),
            "operational_convergence" => Ok(AlertKind::OperationalConvergence),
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
            alert_kind: ClassReadThrough,
            held_mode: InstantPush,
            watchlist_mode: InApp,
        },
        AlertPolicy {
            alert_kind: OperationalConvergence,
            held_mode: InstantPush,
            watchlist_mode: InApp,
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
    raw.trim().starts_with("****")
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
            if cfg.topic.is_empty()
                || cfg.topic.len() > 64
                || !cfg
                    .topic
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(
                    "ntfy topic must be 1-64 characters of letters, digits, '-' or '_'".to_string(),
                );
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
            if let Some(ref token) = cfg.token {
                if is_masked_secret(token) {
                    return Err(
                        "ntfy token must be a real token, not a masked placeholder".to_string()
                    );
                }
                if !is_valid_http_header_value(token) {
                    return Err("ntfy token contains invalid header characters".to_string());
                }
            }
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
        NotificationChannelKind::Discord => {
            let mut cfg: DiscordConfig = serde_json::from_str(config_json)
                .map_err(|e| format!("invalid discord config: {e}"))?;
            if is_masked_secret(&cfg.webhook_url) {
                return Err("discord webhook_url must not be a masked placeholder".to_string());
            }
            cfg.webhook_url = validate_https_url(&cfg.webhook_url)?;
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
            if is_masked_secret(&cfg.bot_token) {
                return Err("telegram bot_token must not be a masked placeholder".to_string());
            }
            if !cfg
                .bot_token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-'))
            {
                return Err("telegram bot_token contains invalid characters".to_string());
            }
            if cfg.chat_id.chars().any(|c| c.is_control()) {
                return Err("telegram chat_id contains control characters".to_string());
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
            if let Some(ref name) = cfg.secret_header_name
                && !is_valid_http_header_name(name)
            {
                return Err(
                    "webhook secret_header_name is not a valid HTTP header name".to_string()
                );
            }
            if let Some(ref val) = cfg.secret_header_value {
                if is_masked_secret(val) {
                    return Err(
                        "webhook secret_header_value must not be a masked placeholder".to_string(),
                    );
                }
                if !is_valid_http_header_value(val) {
                    return Err(
                        "webhook secret_header_value contains invalid header characters"
                            .to_string(),
                    );
                }
            }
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
    /// Pending digest alert IDs already represented in live `catalysts` / `low_runway`
    /// sections, tracked so `included_alert_ids()` marks them notified on delivery.
    #[serde(default, skip_serializing)]
    pub covered_alert_ids: Vec<ResearchAlertId>,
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
        ids.extend(self.covered_alert_ids.iter().copied());
        ids
    }
}

// ---------------------------------------------------------------------------
// Asset Dossier Export
// ---------------------------------------------------------------------------

/// Decoupled market & consensus snapshot embedded inside an [`AssetDossier`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DossierMarketSnapshot {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub price: Option<Decimal>,
    #[serde(default)]
    pub currency: Option<Currency>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub day_change_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub market_cap: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_low: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_mean: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_median: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub target_high: Option<Decimal>,
    #[serde(default)]
    pub recommendation_key: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub recommendation_mean: Option<Decimal>,
    #[serde(default)]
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
    #[serde(default)]
    pub targets: Vec<DossierTargetSummary>,
    #[serde(default)]
    pub literature: Vec<LiteraturePaper>,
    #[serde(default)]
    pub readouts: Vec<DossierReadoutSummary>,
    #[serde(default)]
    pub translational_assessments: Vec<DossierTranslationalSummary>,
    #[serde(default)]
    pub fda_labels: Vec<FdaDrugLabel>,
    #[serde(default)]
    pub catalyst_rubrics: Vec<DossierRubricSummary>,
    #[serde(default)]
    pub operational_convergence: Vec<OperationalConvergenceCluster>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alert_kind_round_trip() {
        for kind in AlertKind::ALL {
            let parsed = AlertKind::from_str(kind.as_str()).expect("valid kind");
            assert_eq!(parsed, kind);
            let json_val = serde_json::to_value(kind).expect("serialize");
            assert_eq!(
                json_val,
                serde_json::Value::String(kind.as_str().to_string())
            );
            let deser: AlertKind = serde_json::from_value(json_val).expect("deserialize");
            assert_eq!(deser, kind);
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
            r#"{"server_url":"https://ntfy.example.com","topic":"tome-2","token":"  ****9876  "}"#;
        let merged = merge_channel_config_secrets(NotificationChannelKind::Ntfy, orig, updated)
            .expect("merge succeeds even with whitespace-padded placeholder");
        let parsed: NtfyConfig = serde_json::from_str(&merged).unwrap();
        assert_eq!(parsed.token.as_deref(), Some("tk_secret_9876"));
        assert_eq!(parsed.topic, "tome-2");

        // Creating a new channel with a literal masked placeholder is rejected.
        assert!(
            validate_channel_config(NotificationChannelKind::Ntfy, updated).is_err(),
            "masked placeholder must be rejected on create"
        );
    }

    #[test]
    fn validate_urls_and_channel_configs() {
        assert!(validate_http_url("https://ir.example.com/rss").is_ok());
        assert!(validate_http_url("HTTPS://ir.example.com/rss").is_ok());
        assert!(validate_http_url("http://localhost:8080/rss").is_ok());
        assert!(validate_http_url("file:///etc/passwd").is_err());
        assert!(validate_http_url("javascript:alert(1)").is_err());
        assert!(validate_http_url("https:///path").is_err());
        assert!(validate_http_url("https://user:pass@example.com").is_err());
        assert!(validate_http_url("https://example.com:0/rss").is_err());
        assert!(validate_http_url("   ").is_err());

        assert!(validate_public_http_url("https://ir.vikingtherapeutics.com/rss").is_ok());
        assert!(validate_public_http_url("HTTPS://ir.vikingtherapeutics.com/rss").is_ok());
        // Legitimate domains whose labels only use hex letters (a-f) must not be falsely blocked
        assert!(validate_public_http_url("https://cafe.de/rss").is_ok());
        assert!(validate_public_http_url("https://bbc.co/feed").is_ok());
        assert!(validate_public_http_url("https://dead.be/ir.xml").is_ok());
        assert!(validate_public_http_url("https://feed.ac/news").is_ok());
        assert!(validate_public_http_url("http://127.0.0.1:8080/rss").is_err());
        assert!(validate_public_http_url("http://2130706433/rss").is_err());
        assert!(validate_public_http_url("http://0x7f000001/rss").is_err());
        assert!(validate_public_http_url("http://0177.0.0.1/rss").is_err());
        assert!(validate_public_http_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_public_http_url("http://[::1]/rss").is_err());
        assert!(validate_public_http_url("http://[::ffff:127.0.0.1]/rss").is_err());
        assert!(validate_public_http_url("http://[::127.0.0.1]/rss").is_err());
        assert!(validate_public_http_url("http://[2001:db8::1]/rss").is_err());
        assert!(validate_public_http_url("http://[fec0::1]/rss").is_err());
        assert!(validate_public_http_url("http://[64:ff9b::127.0.0.1]/rss").is_err());
        assert!(validate_public_http_url("http://localhost/rss").is_err());
        assert!(validate_public_http_url("http://localhost./rss").is_err());
        assert!(validate_public_http_url("http://10.0.0.1/rss").is_err());
        assert!(validate_public_http_url("http://192.168.1.1/rss").is_err());
        assert!(validate_public_http_url("http://metadata/rss").is_err());

        // Channel injection checks
        assert!(
            validate_channel_config(
                NotificationChannelKind::Ntfy,
                r#"{"topic":"bad/topic?email=x"}"#,
            )
            .is_err()
        );
        assert!(
            validate_channel_config(
                NotificationChannelKind::Telegram,
                r#"{"bot_token":"123:abc/evil","chat_id":"42"}"#,
            )
            .is_err()
        );
        assert!(
            validate_channel_config(
                NotificationChannelKind::Discord,
                r#"{"webhook_url":"http://discord.com/api/webhooks/1/2"}"#,
            )
            .is_err()
        );
        assert!(
            validate_channel_config(
                NotificationChannelKind::Webhook,
                r#"{"url":"https://hook.example.com","secret_header_name":"Bad Header","secret_header_value":"ok"}"#,
            )
            .is_err()
        );
    }

    #[test]
    fn dossier_market_snapshot_deserializes_with_omitted_fields() {
        let parsed: DossierMarketSnapshot = serde_json::from_str("{}").expect("empty object");
        assert_eq!(parsed, DossierMarketSnapshot::default());
    }
}
