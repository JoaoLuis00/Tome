//! Outbound push notification dispatchers (`ntfy`, `Discord`, `Telegram`,
//! and `Generic Webhook`) for Phase 6E alerts and weekly digests.

use std::time::Duration;

use chrono::Utc;
use serde::Serialize;

use crate::domain::alerts::{
    AlertScope, AlertSeverity, DiscordConfig, NotificationChannel, NotificationChannelKind,
    NtfyConfig, ResearchAlert, TelegramConfig, WebhookConfig, WeeklyDigest,
};
use crate::engine::alerts::render_digest_markdown;

const DEFAULT_NTFY_SERVER: &str = "https://ntfy.sh";

#[derive(Debug, Clone)]
pub struct Notifier {
    client: reqwest::Client,
}

impl Default for Notifier {
    fn default() -> Self {
        Self::new()
    }
}

impl Notifier {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("TomeNotifier/1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client }
    }

    pub async fn send_alert(
        &self,
        channel: &NotificationChannel,
        alert: &ResearchAlert,
    ) -> Result<(), String> {
        let priority = ntfy_priority(alert.scope, alert.severity);
        let tags = ntfy_tags(alert.scope, alert.severity);
        let webhook_payload = WebhookEventPayload {
            event: "research_alert",
            title: &alert.title,
            body: &alert.body,
            severity: Some(alert.severity.as_str()),
            scope: Some(alert.scope.as_str()),
            kind: Some(alert.kind.as_str()),
            triggered_at: alert.triggered_at.to_rfc3339(),
        };

        self.dispatch(
            channel,
            &alert.title,
            &alert.body,
            priority,
            tags,
            &webhook_payload,
        )
        .await
    }

    pub async fn send_digest(
        &self,
        channel: &NotificationChannel,
        digest: &WeeklyDigest,
    ) -> Result<(), String> {
        let title = format!(
            "Tome Weekly Digest ({}, {} items)",
            digest.as_of_date,
            digest.total_items()
        );
        let body = render_digest_markdown(digest);
        let webhook_payload = WebhookEventPayload {
            event: "weekly_digest",
            title: &title,
            body: &body,
            severity: Some("info"),
            scope: None,
            kind: None,
            triggered_at: digest.generated_at.to_rfc3339(),
        };

        self.dispatch(
            channel,
            &title,
            &body,
            3,
            &["newspaper", "chart_with_upwards_trend"],
            &webhook_payload,
        )
        .await
    }

    pub async fn send_test(&self, channel: &NotificationChannel) -> Result<(), String> {
        let title = format!("Tome Test Notification ({})", channel.name);
        let body = "Your Tome investment research notification channel is configured and working.";
        let webhook_payload = WebhookEventPayload {
            event: "test",
            title: &title,
            body,
            severity: Some("info"),
            scope: None,
            kind: None,
            triggered_at: Utc::now().to_rfc3339(),
        };

        self.dispatch(
            channel,
            &title,
            body,
            3,
            &["white_check_mark"],
            &webhook_payload,
        )
        .await
    }

    async fn dispatch(
        &self,
        channel: &NotificationChannel,
        title: &str,
        body: &str,
        ntfy_prio: u8,
        ntfy_tags: &[&str],
        webhook_payload: &WebhookEventPayload<'_>,
    ) -> Result<(), String> {
        match channel.kind {
            NotificationChannelKind::Ntfy => {
                let cfg: NtfyConfig = serde_json::from_str(&channel.config_json)
                    .map_err(|e| format!("invalid ntfy config: {e}"))?;
                let base = cfg
                    .server_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_NTFY_SERVER)
                    .trim_end_matches('/');
                let topic = cfg.topic.trim().trim_start_matches('/');

                // Use ntfy's JSON publish API so UTF-8 titles (em-dashes, quotes, ®, ™)
                // and control characters never break HTTP/1.1 header serialization.
                let payload = NtfyJsonPayload {
                    topic,
                    title: truncate_chars(&strip_controls(title), 200),
                    message: body,
                    priority: ntfy_prio,
                    tags: ntfy_tags,
                };
                let mut req = self.client.post(base).json(&payload);
                if let Some(ref token) = cfg.token
                    && !token.trim().is_empty()
                {
                    req = req.bearer_auth(token.trim());
                }
                send_and_check(req, "ntfy").await
            }
            NotificationChannelKind::Discord => {
                let cfg: DiscordConfig = serde_json::from_str(&channel.config_json)
                    .map_err(|e| format!("invalid discord config: {e}"))?;
                let content = truncate_chars(&format!("**{title}**\n{body}"), 1950);
                let req = self
                    .client
                    .post(cfg.webhook_url.trim())
                    .json(&serde_json::json!({ "content": content }));
                send_and_check(req, "discord").await
            }
            NotificationChannelKind::Telegram => {
                let cfg: TelegramConfig = serde_json::from_str(&channel.config_json)
                    .map_err(|e| format!("invalid telegram config: {e}"))?;
                let url = format!(
                    "https://api.telegram.org/bot{}/sendMessage",
                    cfg.bot_token.trim()
                );
                let text = truncate_chars(&format!("{title}\n\n{body}"), 4000);
                let req = self.client.post(&url).json(&serde_json::json!({
                    "chat_id": cfg.chat_id.trim(),
                    "text": text,
                    "disable_web_page_preview": true
                }));
                send_and_check(req, "telegram").await
            }
            NotificationChannelKind::Webhook => {
                let cfg: WebhookConfig = serde_json::from_str(&channel.config_json)
                    .map_err(|e| format!("invalid webhook config: {e}"))?;
                let mut req = self.client.post(cfg.url.trim()).json(webhook_payload);
                if let (Some(name), Some(val)) = (
                    cfg.secret_header_name
                        .as_deref()
                        .filter(|s| !s.trim().is_empty()),
                    cfg.secret_header_value
                        .as_deref()
                        .filter(|s| !s.trim().is_empty()),
                ) {
                    req = req.header(name.trim(), val.trim());
                }
                send_and_check(req, "webhook").await
            }
        }
    }
}

#[derive(Serialize)]
struct NtfyJsonPayload<'a> {
    topic: &'a str,
    title: String,
    message: &'a str,
    priority: u8,
    tags: &'a [&'a str],
}

#[derive(Serialize)]
struct WebhookEventPayload<'a> {
    event: &'static str,
    title: &'a str,
    body: &'a str,
    severity: Option<&'static str>,
    scope: Option<&'static str>,
    kind: Option<&'static str>,
    triggered_at: String,
}

async fn send_and_check(req: reqwest::RequestBuilder, label: &str) -> Result<(), String> {
    let resp = req
        .send()
        .await
        .map_err(|e| format!("{label} request failed: {}", e.without_url()))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let snippet = truncate_chars(body.trim(), 200);
        return Err(format!("{label} returned HTTP {status}: {snippet}"));
    }
    Ok(())
}

fn ntfy_priority(scope: AlertScope, severity: AlertSeverity) -> u8 {
    match (scope, severity) {
        (AlertScope::Held, AlertSeverity::Critical) => 5,
        (AlertScope::Held, _) | (_, AlertSeverity::Critical) => 4,
        (_, AlertSeverity::Warning) => 3,
        _ => 2,
    }
}

fn ntfy_tags(scope: AlertScope, severity: AlertSeverity) -> &'static [&'static str] {
    match (scope, severity) {
        (AlertScope::Held, AlertSeverity::Critical) => &["rotating_light", "briefcase"],
        (AlertScope::Held, _) => &["briefcase", "bell"],
        (AlertScope::Watchlist, _) => &["eyes", "bell"],
        (AlertScope::Fund, _) => &["classical_building", "chart_with_upwards_trend"],
    }
}

fn strip_controls(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntfy_priority_elevates_held_alerts() {
        assert_eq!(ntfy_priority(AlertScope::Held, AlertSeverity::Critical), 5);
        assert_eq!(ntfy_priority(AlertScope::Held, AlertSeverity::Info), 4);
        assert_eq!(
            ntfy_priority(AlertScope::Watchlist, AlertSeverity::Warning),
            3
        );
    }

    #[test]
    fn truncate_and_strip_controls_are_safe() {
        assert_eq!(strip_controls("Line1\r\n\x00Line2"), "Line1   Line2");
        assert_eq!(truncate_chars("abcdef", 10), "abcdef");
        assert_eq!(truncate_chars("abcdefghij", 7), "abcd...");
    }

    #[test]
    fn ntfy_json_payload_preserves_utf8_and_strips_controls() {
        let payload = NtfyJsonPayload {
            topic: "tome-alerts",
            title: strip_controls("VKTX — Phase 3\r\nResults’®"),
            message: "Topline met primary endpoint.",
            priority: 5,
            tags: &["rotating_light", "briefcase"],
        };
        let json = serde_json::to_value(&payload).expect("serialize ntfy json");
        assert_eq!(json["topic"], "tome-alerts");
        assert_eq!(json["title"], "VKTX — Phase 3  Results’®");
        assert_eq!(json["priority"], 5);
    }

    #[tokio::test]
    async fn transport_error_does_not_leak_secret_url() {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let secret = "SUPER_SECRET_BOT_TOKEN_987654321";
        let req = client.post(format!("http://127.0.0.1:1/bot{secret}/sendMessage"));
        let err = send_and_check(req, "telegram")
            .await
            .expect_err("connection to port 1 must fail");
        assert!(
            !err.contains(secret),
            "transport error leaked secret URL: {err}"
        );
        assert!(err.starts_with("telegram request failed:"));
    }
}
