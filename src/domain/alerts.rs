//! Phase 6E domain types: Press Releases, Alert Policies, Notification Channels,
//! Research Alerts, Weekly Digest, and Asset Dossier Export.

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
pub const DEFAULT_PR_KEYWORDS: &str = "FDA,PDUFA,Phase,topline,clinical,CRL,approval,offering,hold,trial,NDA,BLA,IND,breakthrough,orphan,fast track,RMAT,priority review,designation,EMA,CHMP,readout,interim,efficacy,safety,pivotal,registrational,enrollment,clearance,ASCO,ESMO,ASH,AACR,EHA,abstract,oral presentation,late-breaking,poster,data presentation,acquisition,merger,partnership";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetFeed {
    pub asset_id: AssetId,
    pub ir_rss_url: Option<String>,
    pub last_pr_synced_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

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

pub fn validate_http_url(raw: &str) -> Result<String, String> {
    parse_and_validate_http_url(raw).map(|(s, _)| s)
}

pub fn validate_public_http_url(raw: &str) -> Result<String, String> {
    let (trimmed, parsed) = parse_and_validate_http_url(raw)?;
    let blocked = match parsed.host() {
        Some(url::Host::Ipv4(v4)) => is_non_public_ipv4(v4),
        Some(url::Host::Ipv6(v6)) => is_non_public_ipv6(v6),
        Some(url::Host::Domain(d)) => is_non_public_domain(d),
        None => return Err("URL is missing a host".into()),
    };
    if blocked {
        return Err("URL host must be a public internet domain or address".into());
    }
    Ok(trimmed)
}

fn validate_https_url(raw: &str) -> Result<String, String> {
    let (trimmed, parsed) = parse_and_validate_http_url(raw)?;
    if parsed.scheme() != "https" {
        return Err("URL must start with https://".into());
    }
    Ok(trimmed)
}

fn parse_and_validate_http_url(raw: &str) -> Result<(String, url::Url), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL must not be empty".into());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("URL must not contain whitespace or control characters".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("invalid URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("URL must start with http:// or https://".into());
    }
    let after = trimmed.split_once("://").map(|(_, r)| r).unwrap_or("");
    if after.is_empty() || after.starts_with('/') || parsed.host().is_none() {
        return Err("URL is missing a host".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URL must not contain userinfo".into());
    }
    if parsed.port() == Some(0) {
        return Err("URL port must be >= 1".into());
    }
    Ok((trimmed.to_string(), parsed))
}

fn is_non_public_ipv4(v4: std::net::Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_documentation()
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        || o[0] == 0
}

fn is_non_public_ipv6(v6: std::net::Ipv6Addr) -> bool {
    let s = v6.segments();
    let nat64 = s[0] == 0x0064
        && s[1] == 0xff9b
        && s[2..6] == [0, 0, 0, 0]
        && is_non_public_ipv4(std::net::Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        || (s[0] == 0x2001 && s[1] == 0x0db8)
        || nat64
        || v6.to_ipv4_mapped().is_some_and(is_non_public_ipv4)
        || v6.to_ipv4().is_some_and(is_non_public_ipv4)
}

fn is_non_public_domain(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    lower.is_empty()
        || !lower.contains('.')
        || lower == "localhost"
        || [".localhost", ".local", ".internal", ".home.arpa"]
            .iter()
            .any(|sfx| lower.ends_with(sfx))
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

string_enum! {
    pub enum AlertKind {
        CatalystUpcoming => ("catalyst_upcoming", "Upcoming Catalyst"),
        PressRelease => ("press_release", "Material Press Release / IR RSS"),
        #[serde(rename = "sec_material_8k")]
        SecMaterial8K => ("sec_material_8k", "SEC Material Event (8-K / 6-K)"),
        SecDilution => ("sec_dilution", "SEC Dilution Filing (S-3 / 424B5 / S-1)"),
        TrialShift => ("trial_shift", "Clinical Trial Status / Date Shift"),
        ClassReadThrough => ("class_read_through", "Class Read-Through (Shared Target)"),
        OperationalConvergence => ("operational_convergence", "Operational Distress Convergence"),
        PriceSpike => ("price_spike", "Intraday Price Spike"),
        LowRunway => ("low_runway", "Low Cash Runway"),
        SecFinancial => ("sec_financial", "SEC Financial Filing (10-K / 10-Q)"),
        SecOwnership => ("sec_ownership", "SEC Ownership (Form 4 / 13D / 13G)"),
        #[serde(rename = "fund_13f_update")]
        Fund13fUpdate => ("fund_13f_update", "Tracked Hedge Fund 13F Update"),
    }
    all;
    from_str: "unknown alert kind";
}

string_enum! {
    pub enum AlertDeliveryMode { Off => "off", InApp => "in_app", WeeklyDigest => "weekly_digest", InstantPush => "instant_push" }
    from_str: "unknown alert delivery mode";
}

string_enum! {
    pub enum AlertScope { Held => "held", Watchlist => "watchlist", Fund => "fund" }
    from_str: "unknown alert scope";
}

impl AlertScope {
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Held => "[HELD]",
            Self::Watchlist => "[WATCH]",
            Self::Fund => "[13F]",
        }
    }
}

string_enum! {
    pub enum AlertSeverity { Info => "info", Warning => "warning", Critical => "critical" }
    from_str: "unknown alert severity";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertPolicy {
    pub alert_kind: AlertKind,
    pub held_mode: AlertDeliveryMode,
    pub watchlist_mode: AlertDeliveryMode,
}

pub fn default_alert_policies() -> Vec<AlertPolicy> {
    use AlertDeliveryMode::{InApp, InstantPush, Off, WeeklyDigest};
    use AlertKind::*;
    [
        (CatalystUpcoming, WeeklyDigest, WeeklyDigest),
        (PressRelease, InstantPush, InApp),
        (SecMaterial8K, InstantPush, InApp),
        (SecDilution, InstantPush, InstantPush),
        (TrialShift, InstantPush, WeeklyDigest),
        (ClassReadThrough, InstantPush, InApp),
        (OperationalConvergence, InstantPush, InApp),
        (PriceSpike, InstantPush, Off),
        (LowRunway, WeeklyDigest, WeeklyDigest),
        (SecFinancial, WeeklyDigest, InApp),
        (SecOwnership, InApp, Off),
        (Fund13fUpdate, WeeklyDigest, WeeklyDigest),
    ]
    .into_iter()
    .map(|(alert_kind, held_mode, watchlist_mode)| AlertPolicy {
        alert_kind,
        held_mode,
        watchlist_mode,
    })
    .collect()
}

string_enum! {
    pub enum NotificationChannelKind { Ntfy => "ntfy", Discord => "discord", Telegram => "telegram", Webhook => "webhook" }
    from_str: "unknown notification channel kind";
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

pub fn mask_secret_value(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 4 {
        "****".into()
    } else {
        format!(
            "****{}",
            chars[chars.len() - 4..].iter().collect::<String>()
        )
    }
}

pub fn is_masked_secret(raw: &str) -> bool {
    raw.trim().starts_with("****")
}

fn parse_cfg<T: serde::de::DeserializeOwned>(raw: &str, label: &str) -> Result<T, String> {
    serde_json::from_str(raw).map_err(|e| format!("invalid {label} config: {e}"))
}

fn trim_opt(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().into())
        .filter(|v: &String| !v.is_empty())
}

fn check_secret(val: &str, name: &str, check_hdr: bool) -> Result<(), String> {
    if is_masked_secret(val) {
        return Err(format!("{name} must not be a masked placeholder"));
    }
    if check_hdr && !is_valid_http_header_value(val) {
        return Err(format!("{name} contains invalid header characters"));
    }
    Ok(())
}

pub fn validate_channel_config(
    kind: NotificationChannelKind,
    config_json: &str,
) -> Result<String, String> {
    match kind {
        NotificationChannelKind::Ntfy => {
            let mut cfg: NtfyConfig = parse_cfg(config_json, "ntfy")?;
            cfg.topic = cfg.topic.trim().into();
            if cfg.topic.is_empty()
                || cfg.topic.len() > 64
                || !cfg
                    .topic
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(
                    "ntfy topic must be 1-64 characters of letters, digits, '-' or '_'".into(),
                );
            }
            cfg.server_url = trim_opt(cfg.server_url)
                .map(|u| validate_http_url(&u))
                .transpose()?;
            cfg.token = trim_opt(cfg.token);
            if let Some(ref t) = cfg.token {
                check_secret(t, "ntfy token", true)?;
            }
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
        NotificationChannelKind::Discord => {
            let mut cfg: DiscordConfig = parse_cfg(config_json, "discord")?;
            check_secret(&cfg.webhook_url, "discord webhook_url", false)?;
            cfg.webhook_url = validate_https_url(&cfg.webhook_url)?;
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
        NotificationChannelKind::Telegram => {
            let mut cfg: TelegramConfig = parse_cfg(config_json, "telegram")?;
            cfg.bot_token = cfg.bot_token.trim().into();
            cfg.chat_id = cfg.chat_id.trim().into();
            if cfg.bot_token.is_empty() || cfg.chat_id.is_empty() {
                return Err("telegram bot_token and chat_id must not be empty".into());
            }
            check_secret(&cfg.bot_token, "telegram bot_token", false)?;
            if !cfg
                .bot_token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-'))
            {
                return Err("telegram bot_token contains invalid characters".into());
            }
            if cfg.chat_id.chars().any(|c| c.is_control()) {
                return Err("telegram chat_id contains control characters".into());
            }
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
        NotificationChannelKind::Webhook => {
            let mut cfg: WebhookConfig = parse_cfg(config_json, "webhook")?;
            cfg.url = validate_http_url(&cfg.url)?;
            cfg.secret_header_name = trim_opt(cfg.secret_header_name);
            cfg.secret_header_value = trim_opt(cfg.secret_header_value);
            if let Some(ref n) = cfg.secret_header_name
                && !is_valid_http_header_name(n)
            {
                return Err("webhook secret_header_name is not a valid HTTP header name".into());
            }
            if let Some(ref v) = cfg.secret_header_value {
                check_secret(v, "webhook secret_header_value", true)?;
            }
            serde_json::to_string(&cfg).map_err(|e| e.to_string())
        }
    }
}

fn mask_cfg<T: serde::de::DeserializeOwned + Serialize>(raw: &str, f: fn(&mut T)) -> String {
    serde_json::from_str::<T>(raw)
        .ok()
        .and_then(|mut cfg| {
            f(&mut cfg);
            serde_json::to_string(&cfg).ok()
        })
        .unwrap_or_else(|| "{}".into())
}

pub fn mask_channel_config(kind: NotificationChannelKind, config_json: &str) -> String {
    match kind {
        NotificationChannelKind::Ntfy => mask_cfg::<NtfyConfig>(config_json, |c| {
            c.token = c.token.as_deref().map(mask_secret_value)
        }),
        NotificationChannelKind::Discord => mask_cfg::<DiscordConfig>(config_json, |c| {
            c.webhook_url = mask_secret_value(&c.webhook_url)
        }),
        NotificationChannelKind::Telegram => mask_cfg::<TelegramConfig>(config_json, |c| {
            c.bot_token = mask_secret_value(&c.bot_token)
        }),
        NotificationChannelKind::Webhook => mask_cfg::<WebhookConfig>(config_json, |c| {
            c.secret_header_value = c.secret_header_value.as_deref().map(mask_secret_value)
        }),
    }
}

fn merge_cfg<T: serde::de::DeserializeOwned + Serialize>(
    existing: &str,
    incoming: &str,
    label: &str,
    f: fn(Option<T>, &mut T),
) -> Result<String, String> {
    let old = serde_json::from_str::<T>(existing).ok();
    let mut new_cfg: T = parse_cfg(incoming, label)?;
    f(old, &mut new_cfg);
    serde_json::to_string(&new_cfg).map_err(|e| e.to_string())
}

pub fn merge_channel_config_secrets(
    kind: NotificationChannelKind,
    existing_json: &str,
    incoming_json: &str,
) -> Result<String, String> {
    let merged = match kind {
        NotificationChannelKind::Ntfy => {
            merge_cfg::<NtfyConfig>(existing_json, incoming_json, "ntfy", |old, c| {
                if c.token.as_deref().is_some_and(is_masked_secret) {
                    c.token = old.and_then(|o| o.token);
                }
            })?
        }
        NotificationChannelKind::Discord => {
            merge_cfg::<DiscordConfig>(existing_json, incoming_json, "discord", |old, c| {
                if is_masked_secret(&c.webhook_url)
                    && let Some(o) = old
                {
                    c.webhook_url = o.webhook_url;
                }
            })?
        }
        NotificationChannelKind::Telegram => {
            merge_cfg::<TelegramConfig>(existing_json, incoming_json, "telegram", |old, c| {
                if is_masked_secret(&c.bot_token)
                    && let Some(o) = old
                {
                    c.bot_token = o.bot_token;
                }
            })?
        }
        NotificationChannelKind::Webhook => {
            merge_cfg::<WebhookConfig>(existing_json, incoming_json, "webhook", |old, c| {
                if c.secret_header_value
                    .as_deref()
                    .is_some_and(is_masked_secret)
                {
                    c.secret_header_value = old.and_then(|o| o.secret_header_value);
                }
            })?
        }
    };
    validate_channel_config(kind, &merged)
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeeklyDigest {
    pub generated_at: DateTime<Utc>,
    pub as_of_date: NaiveDate,
    pub horizon_days: i64,
    pub held: DigestSection,
    pub watchlist: DigestSection,
    pub fund_updates: Vec<DigestAlertItem>,
    #[serde(default, skip_serializing)]
    pub covered_alert_ids: Vec<ResearchAlertId>,
}

impl WeeklyDigest {
    pub fn total_items(&self) -> usize {
        self.held.item_count() + self.watchlist.item_count() + self.fund_updates.len()
    }
    pub fn included_alert_ids(&self) -> Vec<ResearchAlertId> {
        self.held
            .alerts
            .iter()
            .chain(&self.watchlist.alerts)
            .chain(&self.fund_updates)
            .map(|a| a.alert_id)
            .chain(self.covered_alert_ids.iter().copied())
            .collect()
    }
}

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
    use std::str::FromStr;

    #[test]
    fn alert_kind_round_trip() {
        for kind in AlertKind::ALL {
            assert_eq!(AlertKind::from_str(kind.as_str()).unwrap(), kind);
            let j = serde_json::to_value(kind).unwrap();
            assert_eq!(j, serde_json::Value::String(kind.as_str().into()));
            assert_eq!(serde_json::from_value::<AlertKind>(j).unwrap(), kind);
        }
    }

    #[test]
    fn default_policies_cover_all_kinds() {
        let p = default_alert_policies();
        assert_eq!(p.len(), AlertKind::ALL.len());
        for kind in AlertKind::ALL {
            assert!(p.iter().any(|x| x.alert_kind == kind));
        }
    }

    #[test]
    fn mask_and_merge_channel_secrets_preserve_values() {
        let orig =
            r#"{"server_url":"https://ntfy.sh","topic":"tome-alerts","token":"tk_secret_9876"}"#;
        let masked = mask_channel_config(NotificationChannelKind::Ntfy, orig);
        assert!(masked.contains("****9876") && !masked.contains("tk_secret_9876"));
        let upd =
            r#"{"server_url":"https://ntfy.example.com","topic":"tome-2","token":"  ****9876  "}"#;
        let merged =
            merge_channel_config_secrets(NotificationChannelKind::Ntfy, orig, upd).unwrap();
        let parsed: NtfyConfig = serde_json::from_str(&merged).unwrap();
        assert_eq!(
            (parsed.token.as_deref(), parsed.topic.as_str()),
            (Some("tk_secret_9876"), "tome-2")
        );
        assert!(validate_channel_config(NotificationChannelKind::Ntfy, upd).is_err());
    }

    #[test]
    fn validate_urls_and_channel_configs() {
        for ok in [
            "https://ir.example.com/rss",
            "HTTPS://ir.example.com/rss",
            "http://localhost:8080/rss",
        ] {
            assert!(validate_http_url(ok).is_ok());
        }
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https:///path",
            "https://user:pass@example.com",
            "https://example.com:0/rss",
            "   ",
        ] {
            assert!(validate_http_url(bad).is_err());
        }
        for ok in [
            "https://ir.vikingtherapeutics.com/rss",
            "HTTPS://ir.vikingtherapeutics.com/rss",
            "https://cafe.de/rss",
            "https://bbc.co/feed",
            "https://dead.be/ir.xml",
            "https://feed.ac/news",
        ] {
            assert!(validate_public_http_url(ok).is_ok());
        }
        for bad in [
            "http://127.0.0.1:8080/rss",
            "http://2130706433/rss",
            "http://0x7f000001/rss",
            "http://0177.0.0.1/rss",
            "http://169.254.169.254/latest/meta-data",
            "http://[::1]/rss",
            "http://[::ffff:127.0.0.1]/rss",
            "http://[::127.0.0.1]/rss",
            "http://[2001:db8::1]/rss",
            "http://[fec0::1]/rss",
            "http://[64:ff9b::127.0.0.1]/rss",
            "http://localhost/rss",
            "http://localhost./rss",
            "http://10.0.0.1/rss",
            "http://192.168.1.1/rss",
            "http://metadata/rss",
        ] {
            assert!(validate_public_http_url(bad).is_err());
        }
        assert!(
            validate_channel_config(
                NotificationChannelKind::Ntfy,
                r#"{"topic":"bad/topic?email=x"}"#
            )
            .is_err()
        );
        assert!(
            validate_channel_config(
                NotificationChannelKind::Telegram,
                r#"{"bot_token":"123:abc/evil","chat_id":"42"}"#
            )
            .is_err()
        );
        assert!(
            validate_channel_config(
                NotificationChannelKind::Discord,
                r#"{"webhook_url":"http://discord.com/api/webhooks/1/2"}"#
            )
            .is_err()
        );
        assert!(validate_channel_config(NotificationChannelKind::Webhook, r#"{"url":"https://hook.example.com","secret_header_name":"Bad Header","secret_header_value":"ok"}"#).is_err());
    }

    #[test]
    fn dossier_market_snapshot_deserializes_with_omitted_fields() {
        assert_eq!(
            serde_json::from_str::<DossierMarketSnapshot>("{}").unwrap(),
            DossierMarketSnapshot::default()
        );
    }
}
