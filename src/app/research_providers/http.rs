//! Shared throttled HTTP client and JSON/query parsing helpers for research providers.

use std::str::FromStr;
use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, Response, StatusCode};
use rust_decimal::Decimal;
use serde_json::Value;
use tokio::sync::Mutex;
use url::Url;

use crate::research_data::ResearchDataError;

pub(super) const DEFAULT_USER_AGENT: &str = "Tome/0.1 (+https://github.com/JoaoLuis00/Tome)";

pub(super) struct ThrottledClient {
    client: Client,
    provider: &'static str,
    min_interval: Duration,
    last_request: Mutex<Option<Instant>>,
    rate_limit_as_unavailable: bool,
}

impl ThrottledClient {
    pub(super) fn new(
        provider: &'static str,
        user_agent: &str,
        timeout_secs: u64,
        min_interval_ms: u64,
    ) -> Self {
        let client = Client::builder()
            .user_agent(user_agent)
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .expect("failed to build reqwest HTTP client");
        Self {
            client,
            provider,
            min_interval: Duration::from_millis(min_interval_ms),
            last_request: Mutex::new(None),
            rate_limit_as_unavailable: true,
        }
    }

    pub(super) fn with_rate_limit_fetch_failed(mut self) -> Self {
        self.rate_limit_as_unavailable = false;
        self
    }

    pub(super) fn client(&self) -> &Client {
        &self.client
    }

    pub(super) async fn throttle(&self) {
        let mut guard = self.last_request.lock().await;
        if let Some(prev) = *guard {
            let elapsed = prev.elapsed();
            if elapsed < self.min_interval {
                tokio::time::sleep(self.min_interval - elapsed).await;
            }
        }
        *guard = Some(Instant::now());
    }

    pub(super) async fn request(
        &self,
        provider: &str,
        method: Method,
        url: &str,
        headers: Option<HeaderMap>,
        json_body: Option<&Value>,
    ) -> Result<Response, ResearchDataError> {
        self.throttle().await;
        let mut req = self.client.request(method, url);
        if let Some(h) = headers {
            req = req.headers(h);
        }
        if let Some(body) = json_body {
            req = req.json(body);
        }
        req.send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: provider.into(),
                reason: e.to_string(),
            })
    }

    pub(super) async fn check_and_decode_json(
        &self,
        provider: &str,
        url: &str,
        resp: Response,
        allow_404: bool,
        not_found_as_err: bool,
    ) -> Result<Option<Value>, ResearchDataError> {
        let status = resp.status();
        if status == StatusCode::NOT_FOUND {
            if allow_404 {
                return Ok(None);
            }
            if not_found_as_err {
                return Err(ResearchDataError::NotFound {
                    provider: provider.into(),
                    resource: url.to_string(),
                });
            }
        }
        if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE {
            let msg = format!(
                "{provider} rate limited / unavailable (HTTP {})",
                status.as_u16()
            );
            return Err(if self.rate_limit_as_unavailable {
                ResearchDataError::ProviderUnavailable(msg)
            } else {
                ResearchDataError::FetchFailed {
                    provider: provider.into(),
                    reason: msg,
                }
            });
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            let detail = if body.trim().is_empty() {
                format!("HTTP {}", status.as_u16())
            } else {
                format!("HTTP {}: {}", status.as_u16(), truncate_str(&body, 240))
            };
            return Err(ResearchDataError::FetchFailed {
                provider: provider.into(),
                reason: detail,
            });
        }
        resp.json::<Value>()
            .await
            .map(Some)
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: provider.into(),
                reason: format!("invalid JSON: {e}"),
            })
    }

    pub(super) async fn get_json_with(
        &self,
        provider: &str,
        url: &str,
        extra_headers: &[(&str, &str)],
        allow_404: bool,
        not_found_as_err: bool,
    ) -> Result<Option<Value>, ResearchDataError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        for &(k, v) in extra_headers {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                headers.insert(name, val);
            }
        }
        let resp = self
            .request(provider, Method::GET, url, Some(headers), None)
            .await?;
        self.check_and_decode_json(provider, url, resp, allow_404, not_found_as_err)
            .await
    }

    pub(super) async fn get_json(&self, url: &str) -> Result<Value, ResearchDataError> {
        self.get_json_with(self.provider, url, &[], false, false)
            .await
            .map(|opt| opt.expect("get_json without allow_404 returns Some"))
    }

    pub(super) async fn get_json_allow_404(
        &self,
        url: &str,
    ) -> Result<Option<Value>, ResearchDataError> {
        self.get_json_with(self.provider, url, &[], true, false)
            .await
    }

    pub(super) async fn get_json_404_err(&self, url: &str) -> Result<Value, ResearchDataError> {
        self.get_json_with(self.provider, url, &[], false, true)
            .await
            .map(|opt| opt.expect("get_json_404_err returns Some"))
    }

    pub(super) async fn post_json(
        &self,
        url: &str,
        payload: &Value,
    ) -> Result<Value, ResearchDataError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        let resp = self
            .request(
                self.provider,
                Method::POST,
                url,
                Some(headers),
                Some(payload),
            )
            .await?;
        self.check_and_decode_json(self.provider, url, resp, false, false)
            .await
            .map(|opt| opt.expect("post_json returns Some"))
    }
}

pub(super) fn url_with_params(
    provider: &str,
    base: &str,
    params: &[(&str, &str)],
) -> Result<String, ResearchDataError> {
    Url::parse_with_params(base, params)
        .map(|u| u.to_string())
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: provider.into(),
            reason: format!("invalid URL: {e}"),
        })
}

pub(super) fn is_safe_path_segment(s: &str) -> bool {
    !s.is_empty()
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub(super) fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

pub(super) fn truncate_ellipsis(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub(super) fn json_str(obj: &Value, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(super) fn json_decimal(obj: &Value, key: &str) -> Option<Decimal> {
    let v = obj.get(key)?;
    if let Some(s) = v.as_str() {
        Decimal::from_str(s.trim()).ok()
    } else if let Some(f) = v.as_f64() {
        Decimal::from_str(&f.to_string()).ok()
    } else {
        v.as_i64().map(Decimal::from)
    }
}

pub(super) fn json_u32(obj: &Value, key: &str) -> Option<u32> {
    let v = obj.get(key)?;
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
}

/// Sanitizes an openFDA Lucene literal phrase and returns `%22term+words%22`.
pub(super) fn encode_openfda_phrase(raw: &str, max_len: usize) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let mut trimmed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.len() > max_len {
        trimmed.truncate(max_len);
        trimmed = trimmed.trim().to_string();
    }
    if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(format!("%22{}%22", trimmed.replace(' ', "+")))
}
