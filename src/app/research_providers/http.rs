//! Shared throttled HTTP client and JSON/XML/query parsing helpers for research providers.

use std::str::FromStr;
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use reqwest::header::{ACCEPT, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, Response, StatusCode};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;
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

    pub(super) async fn check_status(
        &self,
        provider: &str,
        url: &str,
        resp: Response,
        allow_404: bool,
        not_found_as_err: bool,
    ) -> Result<Option<Response>, ResearchDataError> {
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
            let reason = if body.trim().is_empty() {
                format!("HTTP {}", status.as_u16())
            } else {
                format!("HTTP {}: {}", status.as_u16(), truncate_str(&body, 240))
            };
            return Err(ResearchDataError::FetchFailed {
                provider: provider.into(),
                reason,
            });
        }
        Ok(Some(resp))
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
        let Some(ok_resp) = self
            .check_status(provider, url, resp, allow_404, not_found_as_err)
            .await?
        else {
            return Ok(None);
        };
        ok_resp
            .json::<Value>()
            .await
            .map(Some)
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: provider.into(),
                reason: format!("invalid JSON: {e}"),
            })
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
        let ok_resp = self
            .check_status(self.provider, url, resp, false, false)
            .await?
            .expect("post_json returns Some");
        ok_resp
            .json::<Value>()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: self.provider.into(),
                reason: format!("invalid JSON: {e}"),
            })
    }
}

pub(super) fn fetch_err(provider: &str, reason: impl Into<String>) -> ResearchDataError {
    ResearchDataError::FetchFailed {
        provider: provider.into(),
        reason: reason.into(),
    }
}

pub(super) fn url_with_params(
    provider: &str,
    base: &str,
    params: &[(&str, &str)],
) -> Result<String, ResearchDataError> {
    Url::parse_with_params(base, params)
        .map(|u| u.to_string())
        .map_err(|e| fetch_err(provider, format!("invalid URL: {e}")))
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

pub(super) fn clean_excerpt(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let text = raw?.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= max_chars {
        Some(trimmed.to_string())
    } else {
        let truncated: String = trimmed.chars().take(max_chars).collect();
        Some(format!("{}…", truncated.trim_end()))
    }
}

pub(super) fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val?.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(super) fn json_str(obj: &Value, key: &str) -> Option<String> {
    non_empty_str(obj.get(key))
}

pub(super) fn json_decimal(obj: &Value, key: &str) -> Option<Decimal> {
    value_to_decimal(obj.get(key)?)
}

pub(super) fn value_to_decimal(v: &Value) -> Option<Decimal> {
    if let Some(s) = v.as_str() {
        Decimal::from_str(s.trim()).ok()
    } else if let Some(i) = v.as_i64() {
        Some(Decimal::from(i))
    } else {
        v.as_f64()
            .and_then(|f| Decimal::from_f64(f).or_else(|| Decimal::from_str(&f.to_string()).ok()))
    }
}

pub(super) fn json_u32(obj: &Value, key: &str) -> Option<u32> {
    let v = obj.get(key)?;
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
}

pub(super) fn push_unique_ci(vec: &mut Vec<String>, item: &str) {
    if !vec
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(item))
    {
        vec.push(item.to_string());
    }
}

pub(super) fn collect_unique_strings(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = val.and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = non_empty_str(Some(item)) {
                push_unique_ci(&mut out, &s);
            }
        }
    }
    out
}

pub(super) fn parse_iso_date_prefix(raw: Option<&str>) -> Option<NaiveDate> {
    let prefix = raw?.trim().get(..10)?;
    NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok()
}

pub(super) fn strip_inline_html(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let after_lt = i + 1;
            let starts_tag = after_lt < bytes.len()
                && if bytes[after_lt] == b'/' {
                    after_lt + 1 < bytes.len() && bytes[after_lt + 1].is_ascii_alphabetic()
                } else {
                    bytes[after_lt].is_ascii_alphabetic()
                };
            if starts_tag && let Some(rel_end) = raw[after_lt..].find('>') {
                let tag_body = &raw[after_lt..after_lt + rel_end];
                if !tag_body.contains('<') {
                    let tag_name = tag_body
                        .trim_start_matches('/')
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if matches!(
                        tag_name.as_str(),
                        "h1" | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "p"
                            | "br"
                            | "div"
                            | "li"
                            | "tr"
                            | "td"
                            | "th"
                            | "sec"
                            | "title"
                    ) {
                        out.push(' ');
                    }
                    i = after_lt + rel_end + 1;
                    continue;
                }
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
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
    (!trimmed.is_empty() && trimmed.chars().any(|c| c.is_ascii_alphanumeric()))
        .then(|| format!("%22{}%22", trimmed.replace(' ', "+")))
}
