//! Free SEC EDGAR provider (`data.sec.gov`) for regulatory filings and XBRL
//! company facts.
//!
//! Enforces SEC's custom `User-Agent` policy and a conservative ~5 req/s rate
//! limit (well below SEC's 10 req/s cap). All JSON parsing lives in pure helper
//! functions so every edge case is unit-tested offline.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, Utc};
use reqwest::header::{
    ACCEPT, ETAG, HeaderMap, HeaderValue, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED,
    USER_AGENT,
};
use rust_decimal::{Decimal, dec};
use serde_json::Value;
use tokio::sync::RwLock;

use super::http::{DEFAULT_USER_AGENT, ThrottledClient};

use crate::domain::asset::Asset;
use crate::domain::research::{FilingCategory, SecFiling, SecFilingDocument, normalize_sec_cik};
use crate::engine::business_summary::{
    MAX_BUSINESS_EXCERPT_CHARS, extract_business_and_deals_excerpt,
};
use crate::engine::filing_extract::{build_document_excerpt, strip_edgar_html_to_text};
use crate::ids::AssetId;
use crate::research_data::{
    BoxFuture, FilingsProvider, FilingsSyncResult, ResearchDataError, XbrlFinancialsProvider,
    XbrlFinancialsSnapshot,
};

const COMPANY_TICKERS_URL: &str = "https://www.sec.gov/files/company_tickers.json";
const SUBMISSIONS_URL_PREFIX: &str = "https://data.sec.gov/submissions/CIK";
const COMPANY_FACTS_URL_PREFIX: &str = "https://data.sec.gov/api/xbrl/companyfacts/CIK";

const MAX_RECENT_FILINGS: usize = 250;
const TICKER_MAP_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_SUBMISSIONS_CACHE_ENTRIES: usize = 128;
pub(crate) const MATERIAL_8K_TEXT_ITEMS: &[&str] =
    &["1.01", "2.02", "2.03", "3.02", "7.01", "8.01"];
pub(crate) const MAX_MATERIAL_DOCS_PER_SYNC: usize = 10;
pub(crate) const MAX_FILING_TEXT_CHARS: usize = 120_000;
const MAX_BUSINESS_RAW_TEXT_CHARS: usize = 600_000;
const MAX_RAW_DOC_BYTES: u64 = 5 * 1024 * 1024;
const MAX_PROSPECTUS_RAW_DOC_BYTES: u64 = 10 * 1024 * 1024;
const MAX_BUSINESS_RAW_DOC_BYTES: u64 = 25 * 1024 * 1024;

type TickerCikMap = HashMap<String, (String, String)>;

#[derive(Clone)]
struct ConditionalCacheEntry {
    etag: Option<String>,
    last_modified: Option<String>,
    payload: Value,
    last_used: Instant,
}

/// Rate-limited SEC EDGAR client implementing both `FilingsProvider` and
/// `XbrlFinancialsProvider`.
pub struct SecEdgarProvider {
    http: ThrottledClient,
    ticker_cache: RwLock<Option<(Instant, TickerCikMap)>>,
    submissions_cache: RwLock<HashMap<String, ConditionalCacheEntry>>,
}

impl Default for SecEdgarProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl SecEdgarProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("sec_edgar", DEFAULT_USER_AGENT, 30, 200)
                .with_rate_limit_fetch_failed(),
            ticker_cache: RwLock::new(None),
            submissions_cache: RwLock::new(HashMap::new()),
        }
    }

    pub(crate) fn http_client(&self) -> &reqwest::Client {
        self.http.client()
    }

    pub(crate) async fn fetch_json(
        &self,
        url: &str,
        user_agent: &str,
    ) -> Result<Value, ResearchDataError> {
        let body = self.fetch_text(url, user_agent, "application/json").await?;
        serde_json::from_str::<Value>(&body).map_err(|e| ResearchDataError::FetchFailed {
            provider: "sec_edgar".into(),
            reason: format!("failed to decode SEC EDGAR JSON: {e}"),
        })
    }

    /// Fetches JSON with `If-None-Match` / `If-Modified-Since` conditional headers when a prior
    /// response for `url` is cached in memory, returning the cached payload on `304 Not Modified`.
    pub(crate) async fn fetch_json_conditional(
        &self,
        url: &str,
        user_agent: &str,
    ) -> Result<Value, ResearchDataError> {
        validate_sec_url(url)?;
        let ua = validate_user_agent(user_agent)?;
        let cached = {
            let guard = self.submissions_cache.read().await;
            guard.get(url).cloned()
        };

        self.http.throttle().await;

        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(ua).map_err(|e| {
                ResearchDataError::NotConfigured(format!("invalid SEC User-Agent header: {e}"))
            })?,
        );
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(ref entry) = cached {
            if let Some(ref etag) = entry.etag
                && let Ok(val) = HeaderValue::from_str(etag)
            {
                headers.insert(IF_NONE_MATCH, val);
            }
            if let Some(ref lm) = entry.last_modified
                && let Ok(val) = HeaderValue::from_str(lm)
            {
                headers.insert(IF_MODIFIED_SINCE, val);
            }
        }

        let resp = self
            .http
            .client()
            .get(url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!("HTTP request failed: {e}"),
            })?;

        let status = resp.status();
        let resp_etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let resp_last_modified = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        if status == reqwest::StatusCode::NOT_MODIFIED
            && let Some(entry) = cached
        {
            let mut guard = self.submissions_cache.write().await;
            if let Some(slot) = guard.get_mut(url) {
                slot.last_used = Instant::now();
                if resp_etag.is_some() {
                    slot.etag = resp_etag;
                }
                if resp_last_modified.is_some() {
                    slot.last_modified = resp_last_modified;
                }
            }
            return Ok(entry.payload);
        }
        if status == reqwest::StatusCode::FORBIDDEN
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            return Err(ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!(
                    "SEC EDGAR returned HTTP {} — verify your SEC User-Agent includes a valid contact email and retry shortly",
                    status.as_u16()
                ),
            });
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(ResearchDataError::NotFound {
                provider: "sec_edgar".into(),
                resource: url.to_string(),
            });
        }
        if !status.is_success() {
            return Err(ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!("SEC EDGAR returned HTTP {}", status.as_u16()),
            });
        }

        let body = resp
            .text()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!("failed to read SEC EDGAR response body: {e}"),
            })?;
        let payload =
            serde_json::from_str::<Value>(&body).map_err(|e| ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!("failed to decode SEC EDGAR JSON: {e}"),
            })?;

        let mut guard = self.submissions_cache.write().await;
        if resp_etag.is_some() || resp_last_modified.is_some() {
            if !guard.contains_key(url)
                && guard.len() >= MAX_SUBMISSIONS_CACHE_ENTRIES
                && let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, v)| v.last_used)
                    .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
            guard.insert(
                url.to_string(),
                ConditionalCacheEntry {
                    etag: resp_etag,
                    last_modified: resp_last_modified,
                    payload: payload.clone(),
                    last_used: Instant::now(),
                },
            );
        } else {
            // Avoid retaining stale validators when a 200 OK omits caching headers.
            guard.remove(url);
        }
        Ok(payload)
    }

    pub(crate) async fn fetch_text(
        &self,
        url: &str,
        user_agent: &str,
        accept: &'static str,
    ) -> Result<String, ResearchDataError> {
        self.fetch_text_with_limit(url, user_agent, accept, MAX_RAW_DOC_BYTES)
            .await
    }

    pub(crate) async fn fetch_text_with_limit(
        &self,
        url: &str,
        user_agent: &str,
        accept: &'static str,
        max_bytes: u64,
    ) -> Result<String, ResearchDataError> {
        validate_sec_url(url)?;
        let ua = validate_user_agent(user_agent)?;
        self.http.throttle().await;

        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_str(ua).map_err(|e| {
                ResearchDataError::NotConfigured(format!("invalid SEC User-Agent header: {e}"))
            })?,
        );
        headers.insert(ACCEPT, HeaderValue::from_static(accept));

        let mut resp = self
            .http
            .client()
            .get(url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!("HTTP request failed: {e}"),
            })?;

        let status = resp.status();
        if status == reqwest::StatusCode::FORBIDDEN
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            return Err(ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!(
                    "SEC EDGAR returned HTTP {} — verify your SEC User-Agent includes a valid contact email and retry shortly",
                    status.as_u16()
                ),
            });
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(ResearchDataError::NotFound {
                provider: "sec_edgar".into(),
                resource: url.to_string(),
            });
        }
        if !status.is_success() {
            return Err(ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!("SEC EDGAR returned HTTP {}", status.as_u16()),
            });
        }

        if let Some(len) = resp.content_length()
            && len > max_bytes
        {
            return Err(ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!(
                    "SEC EDGAR response exceeds maximum allowed size ({len} > {max_bytes} bytes)"
                ),
            });
        }

        let cap = resp
            .content_length()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(16 * 1024)
            .min(max_bytes as usize);
        let mut buf = Vec::with_capacity(cap);
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason: format!("failed to read SEC EDGAR response body: {e}"),
            })?
        {
            if buf.len().saturating_add(chunk.len()) > max_bytes as usize {
                return Err(ResearchDataError::FetchFailed {
                    provider: "sec_edgar".into(),
                    reason: format!(
                        "SEC EDGAR response exceeds maximum allowed size ({max_bytes} bytes)"
                    ),
                });
            }
            buf.extend_from_slice(&chunk);
        }

        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    async fn resolve_cik(
        &self,
        asset: &Asset,
        cik_override: Option<&str>,
        user_agent: &str,
    ) -> Result<(String, Option<String>), ResearchDataError> {
        if let Some(raw) = cik_override.map(str::trim).filter(|s| !s.is_empty()) {
            let cik = normalize_sec_cik(raw).map_err(|reason| ResearchDataError::FetchFailed {
                provider: "sec_edgar".into(),
                reason,
            })?;
            return Ok((cik, None));
        }

        // Fast path: check cached ticker -> CIK map (honor TTL on both hits and misses).
        {
            let guard = self.ticker_cache.read().await;
            if let Some((fetched_at, map)) = guard.as_ref()
                && fetched_at.elapsed() < TICKER_MAP_TTL
            {
                return lookup_ticker_in_map(map, asset)
                    .map(|(cik, title)| (cik, Some(title)))
                    .ok_or_else(|| ticker_not_found_error(asset));
            }
        }

        let json = self.fetch_json(COMPANY_TICKERS_URL, user_agent).await?;
        let map = parse_company_tickers_json(&json);

        let found = lookup_ticker_in_map(&map, asset);
        {
            let mut guard = self.ticker_cache.write().await;
            *guard = Some((Instant::now(), map));
        }

        found
            .map(|(cik, title)| (cik, Some(title)))
            .ok_or_else(|| ticker_not_found_error(asset))
    }
}

impl FilingsProvider for SecEdgarProvider {
    fn provider_key(&self) -> &'static str {
        "sec_edgar"
    }

    fn fetch_filings<'a>(
        &'a self,
        asset: &'a Asset,
        cik_override: Option<&'a str>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<FilingsSyncResult, ResearchDataError>> {
        Box::pin(async move {
            let (cik, fallback_name) = self.resolve_cik(asset, cik_override, user_agent).await?;
            let url = format!("{SUBMISSIONS_URL_PREFIX}{cik}.json");
            let json = self.fetch_json_conditional(&url, user_agent).await?;
            let mut res = parse_submissions_json(asset.id(), &cik, &json)?;
            if res.entity_name.is_none() {
                res.entity_name = fallback_name;
            }
            Ok(res)
        })
    }

    fn fetch_filing_documents<'a>(
        &'a self,
        cik: &'a str,
        filings: &'a [SecFiling],
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<SecFilingDocument>, ResearchDataError>> {
        Box::pin(async move {
            validate_user_agent(user_agent)?;
            let cik_num = cik.trim().trim_start_matches('0');
            let cik_path = if cik_num.is_empty() { "0" } else { cik_num };
            let mut out = Vec::new();

            for filing in filings {
                let acc_nodash = filing.accession_number.replace('-', "");
                let base_url =
                    format!("https://www.sec.gov/Archives/edgar/data/{cik_path}/{acc_nodash}");
                let index_htm_url = format!("{base_url}/{}-index.htm", filing.accession_number);

                let mut targets = match self
                    .fetch_text(&index_htm_url, user_agent, "text/html, */*")
                    .await
                {
                    Ok(index_html) => {
                        let entries = parse_filing_index_html(&index_html, &base_url);
                        select_target_documents(&entries, filing, &base_url)
                    }
                    Err(_) => Vec::new(),
                };

                if targets.is_empty()
                    && let Ok(index_json) = self
                        .fetch_json(&format!("{base_url}/index.json"), user_agent)
                        .await
                {
                    targets = select_targets_from_index_json(&index_json, filing, &base_url);
                }

                if targets.is_empty()
                    && let Some(primary_doc) = filing.primary_document.as_deref()
                    && is_readable_doc_filename(primary_doc)
                {
                    let clean_name = primary_doc
                        .rsplit('/')
                        .next()
                        .unwrap_or(primary_doc)
                        .to_string();
                    let fallback_role = if is_business_summary_candidate(filing) {
                        "business_summary"
                    } else {
                        "primary"
                    };
                    targets.push(TargetFilingDoc {
                        doc_role: fallback_role.to_string(),
                        doc_type: filing.form_type.clone(),
                        filename: clean_name.clone(),
                        description: filing.description.clone(),
                        url: unwrap_ixbrl_url(&filing.sec_url),
                    });
                }

                for target in targets {
                    let form_up = filing.form_type.trim().to_ascii_uppercase();
                    let form_base = form_up.strip_suffix("/A").unwrap_or(&form_up);
                    let download_limit = if target.doc_role == "business_summary" {
                        MAX_BUSINESS_RAW_DOC_BYTES
                    } else if matches!(form_base, "424B5" | "424B4") {
                        MAX_PROSPECTUS_RAW_DOC_BYTES
                    } else {
                        MAX_RAW_DOC_BYTES
                    };
                    let Ok(raw_body) = self
                        .fetch_text_with_limit(
                            &target.url,
                            user_agent,
                            "text/html, text/plain, */*",
                            download_limit,
                        )
                        .await
                    else {
                        continue;
                    };
                    let strip_limit = if target.doc_role == "business_summary" {
                        MAX_BUSINESS_RAW_TEXT_CHARS
                    } else {
                        MAX_FILING_TEXT_CHARS
                    };
                    let stripped = if target.filename.to_ascii_lowercase().ends_with(".txt")
                        && !raw_body.trim_start().starts_with('<')
                    {
                        strip_edgar_html_to_text(&raw_body.replace('\n', "<br>"), strip_limit)
                    } else {
                        strip_edgar_html_to_text(&raw_body, strip_limit)
                    };
                    let plain_text = if target.doc_role == "business_summary" {
                        extract_business_and_deals_excerpt(
                            &stripped,
                            &filing.form_type,
                            MAX_BUSINESS_EXCERPT_CHARS,
                        )
                    } else {
                        stripped
                    };
                    if plain_text.trim().is_empty() {
                        continue;
                    }
                    let char_count = plain_text.chars().count();
                    let excerpt = build_document_excerpt(&plain_text, 220);
                    out.push(SecFilingDocument {
                        asset_id: filing.asset_id,
                        accession_number: filing.accession_number.clone(),
                        doc_role: target.doc_role,
                        doc_type: target.doc_type,
                        filename: target.filename,
                        description: target.description,
                        sec_url: target.url,
                        plain_text,
                        char_count,
                        excerpt,
                        fetched_at: Utc::now(),
                    });
                }
            }

            Ok(out)
        })
    }

    fn fetch_company_directory<'a>(
        &'a self,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<crate::research_data::SecCompanyDirectoryEntry>, ResearchDataError>>
    {
        Box::pin(async move {
            {
                let guard = self.ticker_cache.read().await;
                if let Some((fetched_at, map)) = guard.as_ref()
                    && fetched_at.elapsed() < TICKER_MAP_TTL
                {
                    return Ok(map
                        .iter()
                        .map(|(ticker, (cik, title))| (ticker.clone(), cik.clone(), title.clone()))
                        .collect());
                }
            }

            let json = self.fetch_json(COMPANY_TICKERS_URL, user_agent).await?;
            let map = parse_company_tickers_json(&json);
            let out: Vec<(String, String, String)> = map
                .iter()
                .map(|(ticker, (cik, title))| (ticker.clone(), cik.clone(), title.clone()))
                .collect();
            {
                let mut guard = self.ticker_cache.write().await;
                *guard = Some((Instant::now(), map));
            }
            Ok(out)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SecIndexDocEntry {
    pub description: Option<String>,
    pub filename: String,
    pub url: String,
    pub doc_type: String,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TargetFilingDoc {
    pub doc_role: String,
    pub doc_type: String,
    pub filename: String,
    pub description: Option<String>,
    pub url: String,
}

/// Returns `true` for Form 6-K / 6-K/A (foreign private issuers), offering
/// prospectus supplements (`424B5`, `424B4`), and Form 8-K / 8-K/A filings
/// containing material corporate, financing, debt, or clinical disclosure items
/// (`1.01`, `2.02`, `2.03`, `3.02`, `7.01`, `8.01`).
pub(crate) fn is_material_text_candidate(filing: &SecFiling) -> bool {
    let norm = filing.form_type.trim().to_ascii_uppercase();
    let base = norm.strip_suffix("/A").unwrap_or(&norm);
    if matches!(base, "6-K" | "424B5" | "424B4") {
        return true;
    }
    if base == "8-K" {
        return filing.items.iter().any(|item| {
            let trimmed = item.trim();
            MATERIAL_8K_TEXT_ITEMS.contains(&trimmed)
        });
    }
    false
}

/// Returns `true` for annual reports (`10-K`, `20-F`) and IPO/registration
/// statements (`S-1`, `F-1`) from which we cache a compact Item 1 Business &
/// Collaboration/License Agreements excerpt (`doc_role = "business_summary"`).
pub(crate) fn is_business_summary_candidate(filing: &SecFiling) -> bool {
    let norm = filing.form_type.trim().to_ascii_uppercase();
    let base = norm.strip_suffix("/A").unwrap_or(&norm);
    matches!(base, "10-K" | "20-F" | "S-1" | "F-1")
}

/// Unwraps SEC inline XBRL viewer links (`/ix?doc=/Archives/...`) to raw document URLs.
pub(crate) fn unwrap_ixbrl_url(href: &str) -> String {
    let trimmed = href.trim();
    if let Some(idx) = trimmed.find("doc=") {
        let doc_path = &trimmed[idx + 4..];
        let clean = doc_path.split('&').next().unwrap_or(doc_path).trim();
        if clean.starts_with('/') {
            return format!("https://www.sec.gov{clean}");
        }
        return clean.to_string();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with('/') {
        format!("https://www.sec.gov{trimmed}")
    } else {
        trimmed.to_string()
    }
}

fn is_readable_doc_filename(filename: &str) -> bool {
    let lower = filename.trim().to_ascii_lowercase();
    lower.ends_with(".htm") || lower.ends_with(".html") || lower.ends_with(".txt")
}

/// Parses SEC EDGAR `{accession}-index.htm` document table rows into `SecIndexDocEntry`.
pub(crate) fn parse_filing_index_html(html: &str, base_url: &str) -> Vec<SecIndexDocEntry> {
    let mut entries = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut pos = 0usize;

    while let Some(rel_tr) = lower[pos..].find("<tr") {
        let tr_start = pos + rel_tr;
        let Some(rel_end) = lower[tr_start..].find("</tr>") else {
            break;
        };
        let tr_end = tr_start + rel_end + 5;
        let row_html = &html[tr_start..tr_end];
        pos = tr_end;

        if row_html.to_ascii_lowercase().contains("<th") {
            continue;
        }
        let cells = extract_td_cells(row_html);
        if cells.len() < 4 {
            continue;
        }

        // Standard SEC index table columns: Seq | Description | Document | Type | Size
        let desc_raw = strip_edgar_html_to_text(&cells[1], 300);
        let description = (!desc_raw.is_empty()).then_some(desc_raw);
        let doc_type = strip_edgar_html_to_text(&cells[3], 64)
            .trim()
            .to_ascii_uppercase();
        let size_bytes = cells
            .get(4)
            .map(|c| strip_edgar_html_to_text(c, 64))
            .and_then(|s| s.trim().replace(',', "").parse::<u64>().ok());

        let href = extract_first_href(&cells[2]);
        let doc_text = strip_edgar_html_to_text(&cells[2], 256);
        let raw_link = href.unwrap_or_else(|| doc_text.clone());
        let unwrapped = unwrap_ixbrl_url(&raw_link);
        let url = if unwrapped.starts_with("http://") || unwrapped.starts_with("https://") {
            unwrapped
        } else {
            let clean_rel = unwrapped.trim_start_matches('/');
            format!("{}/{}", base_url.trim_end_matches('/'), clean_rel)
        };
        let filename = url
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&doc_text)
            .trim()
            .to_string();

        if filename.is_empty() || doc_type.is_empty() {
            continue;
        }

        entries.push(SecIndexDocEntry {
            description,
            filename,
            url,
            doc_type,
            size_bytes,
        });
    }

    entries
}

fn extract_td_cells(row_html: &str) -> Vec<String> {
    let lower = row_html.to_ascii_lowercase();
    let mut cells = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<td") {
        let td_start = pos + rel;
        let Some(gt_rel) = lower[td_start..].find('>') else {
            break;
        };
        let content_start = td_start + gt_rel + 1;
        let Some(end_rel) = lower[content_start..].find("</td>") else {
            break;
        };
        let content_end = content_start + end_rel;
        cells.push(row_html[content_start..content_end].to_string());
        pos = content_end + 5;
    }
    cells
}

fn extract_first_href(cell_html: &str) -> Option<String> {
    let lower = cell_html.to_ascii_lowercase();
    let href_idx = lower.find("href=")?;
    let rest = cell_html[href_idx + 5..].trim_start();
    let quote = rest.as_bytes().first().copied()?;
    if quote == b'"' || quote == b'\'' {
        let inner = &rest[1..];
        let end = inner.find(quote as char)?;
        Some(inner[..end].trim().to_string())
    } else {
        let end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '>')
            .unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    }
}

/// Selects readable HTML/TXT primary body + Exhibit 99.1 + Exhibit 99.2 targets
/// (or primary-only `business_summary` target for `10-K`/`20-F`/`S-1`/`F-1`)
/// from parsed SEC index entries, skipping PDFs, images, XMLs, and oversized files.
pub(crate) fn select_target_documents(
    entries: &[SecIndexDocEntry],
    filing: &SecFiling,
    base_url: &str,
) -> Vec<TargetFilingDoc> {
    let is_business_doc = is_business_summary_candidate(filing);
    let form_upper = filing.form_type.trim().to_ascii_uppercase();
    let form_base = form_upper.strip_suffix("/A").unwrap_or(&form_upper);
    let max_bytes = if is_business_doc {
        MAX_BUSINESS_RAW_DOC_BYTES
    } else if matches!(form_base, "424B5" | "424B4") {
        MAX_PROSPECTUS_RAW_DOC_BYTES
    } else {
        MAX_RAW_DOC_BYTES
    };

    let readable: Vec<&SecIndexDocEntry> = entries
        .iter()
        .filter(|e| {
            is_readable_doc_filename(&e.filename)
                && e.size_bytes.is_none_or(|sz| sz <= max_bytes)
                && !e.doc_type.starts_with("COMPLETE SUBMISSION")
        })
        .collect();

    let mut targets: Vec<TargetFilingDoc> = Vec::new();
    let primary_role = if is_business_doc {
        "business_summary"
    } else {
        "primary"
    };
    let primary_hint = filing
        .primary_document
        .as_deref()
        .and_then(|p| p.rsplit('/').next())
        .map(str::to_ascii_lowercase);

    if let Some(p) = readable
        .iter()
        .find(|e| {
            let dt = e.doc_type.trim_end_matches("/A");
            dt == form_base || (!is_business_doc && (dt == "8-K" || dt == "6-K"))
        })
        .or_else(|| {
            readable.iter().find(|e| {
                primary_hint
                    .as_deref()
                    .is_some_and(|h| e.filename.to_ascii_lowercase() == h)
            })
        })
    {
        targets.push(TargetFilingDoc {
            doc_role: primary_role.to_string(),
            doc_type: p.doc_type.clone(),
            filename: p.filename.clone(),
            description: p.description.clone().or_else(|| filing.description.clone()),
            url: p.url.clone(),
        });
    } else if let Some(primary_doc) = filing.primary_document.as_deref()
        && is_readable_doc_filename(primary_doc)
    {
        let fname = primary_doc
            .rsplit('/')
            .next()
            .unwrap_or(primary_doc)
            .to_string();
        targets.push(TargetFilingDoc {
            doc_role: primary_role.to_string(),
            doc_type: filing.form_type.clone(),
            filename: fname.clone(),
            description: filing.description.clone(),
            url: format!("{}/{}", base_url.trim_end_matches('/'), fname),
        });
    }

    // For 10-K / 20-F / S-1 / F-1, only download & summarize the primary document
    // (skip huge annual report exhibits).
    if is_business_doc {
        return targets;
    }

    let ex99_entries: Vec<&&SecIndexDocEntry> = readable
        .iter()
        .filter(|e| e.doc_type.starts_with("EX-99"))
        .collect();

    let is_ex99_2_candidate = |e: &&SecIndexDocEntry| {
        let fname = e.filename.to_ascii_lowercase();
        matches!(e.doc_type.as_str(), "EX-99.2" | "EX-99.02" | "EX-99.2A")
            || fname.contains("99-2")
            || fname.contains("99_2")
            || fname.contains("992")
    };

    if let Some(ex1) = ex99_entries
        .iter()
        .find(|e| matches!(e.doc_type.as_str(), "EX-99.1" | "EX-99.01" | "EX-99.1A"))
        .or_else(|| {
            ex99_entries.iter().find(|e| {
                let fname = e.filename.to_ascii_lowercase();
                fname.contains("99-1") || fname.contains("99_1") || fname.contains("991")
            })
        })
        .or_else(|| {
            (ex99_entries.len() == 1)
                .then(|| ex99_entries.first())
                .flatten()
                .filter(|e| !is_ex99_2_candidate(e))
        })
    {
        targets.push(TargetFilingDoc {
            doc_role: "ex99_1".to_string(),
            doc_type: if ex1.doc_type == "EX-99" {
                "EX-99.1".to_string()
            } else {
                ex1.doc_type.clone()
            },
            filename: ex1.filename.clone(),
            description: ex1.description.clone(),
            url: ex1.url.clone(),
        });
    }

    if let Some(ex2) = ex99_entries
        .iter()
        .find(|e| {
            !targets
                .iter()
                .any(|t| t.url == e.url || t.filename == e.filename)
                && matches!(e.doc_type.as_str(), "EX-99.2" | "EX-99.02" | "EX-99.2A")
        })
        .or_else(|| {
            ex99_entries.iter().find(|e| {
                if targets
                    .iter()
                    .any(|t| t.url == e.url || t.filename == e.filename)
                {
                    return false;
                }
                let fname = e.filename.to_ascii_lowercase();
                fname.contains("99-2") || fname.contains("99_2") || fname.contains("992")
            })
        })
    {
        targets.push(TargetFilingDoc {
            doc_role: "ex99_2".to_string(),
            doc_type: ex2.doc_type.clone(),
            filename: ex2.filename.clone(),
            description: ex2.description.clone(),
            url: ex2.url.clone(),
        });
    }

    targets
}

fn select_targets_from_index_json(
    index_json: &Value,
    filing: &SecFiling,
    base_url: &str,
) -> Vec<TargetFilingDoc> {
    let Some(items) = index_json
        .pointer("/directory/item")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for item in items {
        let Some(name) = item.get("name").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if !is_readable_doc_filename(name) {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let size_bytes = item.get("size").and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        });
        let doc_type = if lower.contains("99-1") || lower.contains("99_1") || lower.contains("991")
        {
            "EX-99.1".to_string()
        } else if lower.contains("99-2") || lower.contains("99_2") || lower.contains("992") {
            "EX-99.2".to_string()
        } else if filing
            .primary_document
            .as_deref()
            .and_then(|p| p.rsplit('/').next())
            .is_some_and(|p| p.eq_ignore_ascii_case(name))
        {
            filing.form_type.clone()
        } else {
            continue;
        };
        entries.push(SecIndexDocEntry {
            description: None,
            filename: name.to_string(),
            url: format!("{}/{}", base_url.trim_end_matches('/'), name),
            doc_type,
            size_bytes,
        });
    }
    select_target_documents(&entries, filing, base_url)
}

impl XbrlFinancialsProvider for SecEdgarProvider {
    fn provider_key(&self) -> &'static str {
        "sec_edgar"
    }

    fn fetch_xbrl_financials<'a>(
        &'a self,
        asset: &'a Asset,
        cik_override: Option<&'a str>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<XbrlFinancialsSnapshot, ResearchDataError>> {
        Box::pin(async move {
            let (cik, fallback_name) = self.resolve_cik(asset, cik_override, user_agent).await?;
            let url = format!("{COMPANY_FACTS_URL_PREFIX}{cik}.json");
            let json = self.fetch_json(&url, user_agent).await?;
            let mut snap = parse_company_facts_json(&cik, &json)?;
            if snap.entity_name.is_none() {
                snap.entity_name = fallback_name;
            }
            Ok(snap)
        })
    }
}

pub fn validate_user_agent(user_agent: &str) -> Result<&str, ResearchDataError> {
    let trimmed = user_agent.trim();
    if trimmed.is_empty() {
        return Err(ResearchDataError::NotConfigured(
            "SEC User-Agent is not configured. Set it in Settings (e.g. 'TomeResearch you@example.com') or via TOME_SEC_USER_AGENT.".into(),
        ));
    }
    if trimmed.chars().any(char::is_control) || !trimmed.contains('@') || !trimmed.contains('.') {
        return Err(ResearchDataError::NotConfigured(
            "SEC EDGAR requires a contact email in User-Agent (e.g. 'TomeResearch you@example.com').".into(),
        ));
    }
    Ok(trimmed)
}

fn ticker_not_found_error(asset: &Asset) -> ResearchDataError {
    ResearchDataError::FetchFailed {
        provider: "sec_edgar".into(),
        reason: format!(
            "ticker '{}' was not found in SEC EDGAR company_tickers.json (set a 10-digit SEC CIK override manually, or use Pro-Forma Overrides for non-US issuers)",
            asset.ticker()
        ),
    }
}

fn lookup_ticker_in_map(map: &TickerCikMap, asset: &Asset) -> Option<(String, String)> {
    let raw = asset.ticker().as_str().trim().to_ascii_uppercase();
    let candidates = [
        raw.clone(),
        raw.replace('.', "-"),
        raw.replace('-', "."),
        raw.split('.').next().unwrap_or(&raw).to_string(),
    ];
    for c in candidates {
        if let Some(hit) = map.get(&c) {
            return Some(hit.clone());
        }
    }
    None
}

// ---- Pure JSON Parsers (Unit-Tested Offline) ----

pub(crate) fn parse_company_tickers_json(root: &Value) -> TickerCikMap {
    let mut map = HashMap::new();
    let Some(obj) = root.as_object() else {
        return map;
    };
    for entry in obj.values() {
        let Some(ticker) = entry.get("ticker").and_then(Value::as_str) else {
            continue;
        };
        let cik_raw = match entry.get("cik_str") {
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => continue,
        };
        let Ok(cik) = normalize_sec_cik(&cik_raw) else {
            continue;
        };
        let title = entry
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        map.insert(ticker.trim().to_ascii_uppercase(), (cik, title));
    }
    map
}

pub(crate) fn parse_submissions_json(
    asset_id: AssetId,
    cik: &str,
    root: &Value,
) -> Result<FilingsSyncResult, ResearchDataError> {
    let entity_name = root
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let recent = root
        .pointer("/filings/recent")
        .and_then(Value::as_object)
        .ok_or_else(|| ResearchDataError::FetchFailed {
            provider: "sec_edgar".into(),
            reason: "missing `filings.recent` object in SEC submissions payload".into(),
        })?;

    let accessions = json_str_array(recent.get("accessionNumber"));
    let forms = json_str_array(recent.get("form"));
    let filing_dates = json_str_array(recent.get("filingDate"));
    let report_dates = json_str_array(recent.get("reportDate"));
    let primary_docs = json_str_array(recent.get("primaryDocument"));
    let descriptions = json_str_array(recent.get("primaryDocDescription"));
    let items_rows = json_items_array(recent.get("items"));

    let cik_num = cik.trim_start_matches('0');
    let cik_path = if cik_num.is_empty() { "0" } else { cik_num };

    let len = accessions.len().min(forms.len()).min(filing_dates.len());
    let mut filings = Vec::with_capacity(len.min(MAX_RECENT_FILINGS));

    for i in 0..len {
        if filings.len() >= MAX_RECENT_FILINGS {
            break;
        }
        let acc = accessions[i].trim();
        let form = forms[i].trim();
        let fdate_raw = filing_dates[i].trim();
        if acc.is_empty() || form.is_empty() {
            continue;
        }
        let Ok(filing_date) = NaiveDate::parse_from_str(fdate_raw, "%Y-%m-%d") else {
            continue;
        };

        let report_date = report_dates
            .get(i)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());

        let primary_document = primary_docs
            .get(i)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let description = descriptions
            .get(i)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let items = items_rows.get(i).cloned().unwrap_or_default();

        let acc_nodash = acc.replace('-', "");
        let sec_url = match primary_document.as_deref() {
            Some(doc) => {
                format!("https://www.sec.gov/Archives/edgar/data/{cik_path}/{acc_nodash}/{doc}")
            }
            None => format!(
                "https://www.sec.gov/Archives/edgar/data/{cik_path}/{acc_nodash}/{acc}-index.htm"
            ),
        };

        filings.push(SecFiling {
            asset_id,
            accession_number: acc.to_string(),
            form_type: form.to_string(),
            category: FilingCategory::from_form_type(form),
            filing_date,
            report_date,
            primary_document,
            description,
            sec_url,
            source: "sec_edgar".to_string(),
            items,
        });
    }

    Ok(FilingsSyncResult {
        cik: cik.to_string(),
        entity_name,
        filings,
    })
}

fn json_items_array(val: Option<&Value>) -> Vec<Vec<String>> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|entry| match entry {
                    Value::Array(items) => items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect(),
                    Value::String(s) => s
                        .split([',', ';'])
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(str::to_string)
                        .collect(),
                    _ => Vec::new(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn json_str_array(val: Option<&Value>) -> Vec<&str> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or(""))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

// ---- XBRL Company Facts Parser ----

#[derive(Debug, Clone)]
struct XbrlPoint {
    start: Option<NaiveDate>,
    end: NaiveDate,
    filed: Option<NaiveDate>,
    form: String,
    val: Decimal,
}

impl XbrlPoint {
    fn is_periodic_form(&self) -> bool {
        let f = self.form.trim().to_ascii_uppercase();
        matches!(
            f.as_str(),
            "10-Q" | "10-K" | "20-F" | "40-F" | "10-Q/A" | "10-K/A" | "20-F/A" | "10-KT" | "10-QT"
        )
    }

    fn duration_days(&self) -> Option<i64> {
        let s = self.start?;
        let d = (self.end - s).num_days() + 1;
        (d > 0).then_some(d)
    }
}

pub(crate) fn parse_company_facts_json(
    cik: &str,
    root: &Value,
) -> Result<XbrlFinancialsSnapshot, ResearchDataError> {
    let entity_name = root
        .get("entityName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let facts = root
        .get("facts")
        .and_then(Value::as_object)
        .ok_or_else(|| ResearchDataError::FetchFailed {
            provider: "sec_edgar".into(),
            reason: "missing `facts` object in SEC XBRL companyfacts payload".into(),
        })?;

    let currency = detect_reporting_currency(facts);

    // 1. Cash & Marketable Securities (non-overlapping priority hierarchy)
    let combined_cash = latest_instant_from_tags(
        facts,
        &[("us-gaap", "CashCashEquivalentsAndShortTermInvestments")],
        &currency,
    );
    let cash_only = latest_instant_from_tags(
        facts,
        &[
            ("us-gaap", "CashAndCashEquivalentsAtCarryingValue"),
            ("us-gaap", "CashAndCashEquivalents"),
            ("ifrs-full", "CashAndCashEquivalents"),
            (
                "us-gaap",
                "CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents",
            ),
        ],
        &currency,
    );
    let mkt_sec = latest_instant_from_tags(
        facts,
        &[
            ("us-gaap", "MarketableSecuritiesCurrent"),
            ("us-gaap", "ShortTermInvestments"),
            ("us-gaap", "AvailableForSaleSecuritiesDebtSecuritiesCurrent"),
            ("ifrs-full", "OtherCurrentFinancialAssets"),
        ],
        &currency,
    );

    let (cash_and_equivalents, marketable_securities, cash_end_date) =
        select_cash_buckets(combined_cash.as_ref(), cash_only.as_ref(), mkt_sec.as_ref());

    // 1b. Total Debt (non-overlapping priority hierarchy, ignoring stale historical debt)
    let combined_debt = latest_instant_from_tags(
        facts,
        &[
            ("us-gaap", "DebtAndCapitalLeaseObligations"),
            (
                "us-gaap",
                "LongTermDebtAndCapitalLeaseObligationsIncludingCurrentMaturities",
            ),
            ("us-gaap", "LongTermDebt"),
        ],
        &currency,
    );
    let noncurrent_debt = latest_instant_from_tags(
        facts,
        &[
            ("us-gaap", "LongTermDebtNoncurrent"),
            ("us-gaap", "LongTermDebtAndCapitalLeaseObligations"),
            ("us-gaap", "ConvertibleLongTermNotesPayable"),
            ("ifrs-full", "NoncurrentBorrowings"),
            ("ifrs-full", "LongtermBorrowings"),
        ],
        &currency,
    );
    let current_debt = latest_instant_from_tags(
        facts,
        &[
            ("us-gaap", "LongTermDebtCurrent"),
            ("us-gaap", "LongTermDebtAndCapitalLeaseObligationsCurrent"),
            ("us-gaap", "ShortTermBorrowings"),
            ("us-gaap", "DebtCurrent"),
            (
                "ifrs-full",
                "CurrentBorrowingsAndCurrentPortionOfNoncurrentBorrowings",
            ),
            ("ifrs-full", "ShorttermBorrowings"),
        ],
        &currency,
    );
    let total_debt = select_total_debt(
        combined_debt.as_ref(),
        noncurrent_debt.as_ref(),
        current_debt.as_ref(),
        cash_end_date,
    );

    // 2. Quarterly Operating Burn (exact period-duration normalization)
    let ocf_points = collect_duration_points(
        facts,
        &[
            ("us-gaap", "NetCashProvidedByUsedInOperatingActivities"),
            (
                "us-gaap",
                "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
            ),
            ("ifrs-full", "CashFlowsFromUsedInOperatingActivities"),
        ],
        &currency,
    );
    let (quarterly_operating_burn, burn_end_date) = compute_quarterly_burn_from_ocf(&ocf_points);

    // 3. R&D Expense TTM
    let rd_points = collect_duration_points(
        facts,
        &[
            ("us-gaap", "ResearchAndDevelopmentExpense"),
            (
                "us-gaap",
                "ResearchAndDevelopmentExpenseExcludingAcquiredInProcessCost",
            ),
            ("ifrs-full", "ResearchAndDevelopmentExpense"),
        ],
        &currency,
    );
    let rd_expense_ttm = compute_ttm_expense(&rd_points);

    // 4. Shares Outstanding + 1Y / 3Y historical points
    let (shares_outstanding, shares_1y_ago, shares_3y_ago, shares_end_date) =
        extract_share_history(facts);

    // Anchor period_end_date on balance-sheet / cash-flow dates rather than DEI cover-page
    // share-count dates (which are typically 35-60 days after quarter end).
    let period_end_date = [cash_end_date, burn_end_date]
        .into_iter()
        .flatten()
        .max()
        .or(shares_end_date);

    Ok(XbrlFinancialsSnapshot {
        cik: cik.to_string(),
        entity_name,
        reporting_currency: currency,
        cash_and_equivalents,
        marketable_securities,
        total_debt,
        quarterly_operating_burn,
        rd_expense_ttm,
        shares_outstanding,
        shares_1y_ago,
        shares_3y_ago,
        period_end_date,
    })
}

fn select_cash_buckets(
    combined: Option<&XbrlPoint>,
    cash_only: Option<&XbrlPoint>,
    mkt_sec: Option<&XbrlPoint>,
) -> (Option<Decimal>, Option<Decimal>, Option<NaiveDate>) {
    let newest_end = [combined, cash_only]
        .into_iter()
        .flatten()
        .map(|p| p.end)
        .max();

    let Some(target_end) = newest_end else {
        return match mkt_sec {
            Some(m) => (None, Some(m.val.round_dp(0)), Some(m.end)),
            None => (None, None, None),
        };
    };

    let cash_is_fresh = cash_only.is_some_and(|p| p.end == target_end);
    let combined_is_fresh = combined.is_some_and(|p| p.end == target_end);
    let mkt_matches_target = mkt_sec.is_some_and(|m| (m.end - target_end).num_days().abs() <= 7);

    // If separate cash + marketable securities are both reported for the latest period,
    // keep the breakdown cleanly without double-counting the combined tag.
    if cash_is_fresh && mkt_matches_target {
        let c = cash_only.unwrap().val.round_dp(0);
        let m = mkt_sec.unwrap().val.round_dp(0);
        return (Some(c), Some(m), Some(target_end));
    }

    // Otherwise prefer the combined tag when fresh (it already includes marketable securities).
    if combined_is_fresh {
        return (
            Some(combined.unwrap().val.round_dp(0)),
            None,
            Some(target_end),
        );
    }

    if let Some(c) = cash_only {
        return (Some(c.val.round_dp(0)), None, Some(c.end));
    }

    (None, None, None)
}

fn select_total_debt(
    combined: Option<&XbrlPoint>,
    noncurrent: Option<&XbrlPoint>,
    current: Option<&XbrlPoint>,
    cash_end_date: Option<NaiveDate>,
) -> Option<Decimal> {
    let combined = combined.filter(|pt| pt.val >= Decimal::ZERO);
    let noncurrent = noncurrent.filter(|pt| pt.val >= Decimal::ZERO);
    let current = current.filter(|pt| pt.val >= Decimal::ZERO);

    let target_end = [combined, noncurrent, current]
        .into_iter()
        .flatten()
        .map(|p| p.end)
        .max()?;

    // Ignore stale debt facts from prior years when newer balance-sheet cash is available
    // (e.g. a biotech that retired its debt and stopped reporting debt line items).
    if let Some(cash_end) = cash_end_date
        && (cash_end - target_end).num_days() > 180
    {
        return None;
    }

    let nc_fresh = noncurrent.is_some_and(|p| (target_end - p.end).num_days().abs() <= 7);
    let cur_fresh = current.is_some_and(|p| (target_end - p.end).num_days().abs() <= 7);
    let comb_fresh = combined.is_some_and(|p| (target_end - p.end).num_days().abs() <= 7);

    let combined_val = comb_fresh.then(|| combined.unwrap().val.round_dp(0));
    let split_val = if nc_fresh && cur_fresh {
        noncurrent
            .unwrap()
            .val
            .checked_add(current.unwrap().val)
            .map(|sum| sum.round_dp(0))
    } else if nc_fresh {
        Some(noncurrent.unwrap().val.round_dp(0))
    } else if cur_fresh {
        Some(current.unwrap().val.round_dp(0))
    } else {
        None
    };

    [combined_val, split_val].into_iter().flatten().max()
}

fn compute_quarterly_burn_from_ocf(points: &[XbrlPoint]) -> (Option<Decimal>, Option<NaiveDate>) {
    let valid: Vec<&XbrlPoint> = points
        .iter()
        .filter(|p| p.duration_days().is_some_and(|d| (60..=400).contains(&d)))
        .collect();
    if valid.is_empty() {
        return (None, None);
    }

    let periodic: Vec<&XbrlPoint> = valid
        .iter()
        .copied()
        .filter(|p| p.is_periodic_form())
        .collect();
    let pool = if periodic.is_empty() { valid } else { periodic };

    let max_end = pool.iter().map(|p| p.end).max().unwrap();

    // Prefer the longest periodic YTD/FY window (6m/9m/12m) ending on `max_end` so
    // one-off quarterly working-capital or milestone swings are naturally smoothed.
    // Tie-break by latest filing date.
    let best = pool
        .iter()
        .copied()
        .filter(|p| p.end == max_end)
        .max_by(|a, b| {
            let da = a.duration_days().unwrap_or(0);
            let db = b.duration_days().unwrap_or(0);
            da.cmp(&db).then_with(|| a.filed.cmp(&b.filed))
        });

    let Some(pt) = best else {
        return (None, None);
    };
    let days = pt.duration_days().unwrap_or(91);

    // If the latest filing is Q1 (~3 months), compute a true TTM average when we also have
    // the prior fiscal year (330..=400d) and prior-year Q1 (~90d): TTM = FY - prior_Q1 + cur_Q1.
    if (75..=105).contains(&days)
        && let Some(prior_fy) = pool
            .iter()
            .copied()
            .filter(|p| {
                p.duration_days().is_some_and(|d| (330..=400).contains(&d))
                    && (pt.end - p.end).num_days() > 60
                    && (pt.end - p.end).num_days() <= 125
            })
            .max_by(|a, b| a.end.cmp(&b.end).then_with(|| a.filed.cmp(&b.filed)))
    {
        let prior_q1 = pool
            .iter()
            .copied()
            .filter(|p| {
                p.duration_days().is_some_and(|d| (75..=105).contains(&d))
                    && (pt.end - p.end).num_days() >= 350
                    && (pt.end - p.end).num_days() <= 380
            })
            .max_by(|a, b| a.filed.cmp(&b.filed));

        let quarterly_ocf = if let Some(pq1) = prior_q1 {
            // Exact TTM OCF / 4
            (prior_fy.val - pq1.val + pt.val) / dec!(4)
        } else {
            // 5-quarter weighted smooth (FY + Q1)
            let total_days = days + prior_fy.duration_days().unwrap_or(365);
            ((prior_fy.val + pt.val) * dec!(91.25)) / Decimal::from(total_days)
        };
        let burn = (-quarterly_ocf).round_dp(0);
        return (Some(burn), Some(pt.end));
    }

    let quarterly_ocf = if (80..=100).contains(&days) {
        pt.val
    } else {
        (pt.val * dec!(91.25)) / Decimal::from(days)
    };
    // Negate OCF so outflow (negative OCF) becomes positive burn.
    let burn = (-quarterly_ocf).round_dp(0);
    (Some(burn), Some(pt.end))
}

fn compute_ttm_expense(points: &[XbrlPoint]) -> Option<Decimal> {
    let valid: Vec<&XbrlPoint> = points
        .iter()
        .filter(|p| p.duration_days().is_some_and(|d| (60..=400).contains(&d)))
        .collect();
    if valid.is_empty() {
        return None;
    }

    let periodic: Vec<&XbrlPoint> = valid
        .iter()
        .copied()
        .filter(|p| p.is_periodic_form())
        .collect();
    let pool = if periodic.is_empty() { valid } else { periodic };

    let max_end = pool.iter().map(|p| p.end).max()?;

    // Prefer an actual full-year (330..=400d) figure if it is within ~1 year of max_end
    // and no newer YTD > 180d exists, otherwise annualize the longest YTD window at max_end.
    let latest_annual = pool
        .iter()
        .copied()
        .filter(|p| p.duration_days().is_some_and(|d| (330..=400).contains(&d)))
        .max_by(|a, b| a.end.cmp(&b.end).then_with(|| a.filed.cmp(&b.filed)));

    if let Some(ann) = latest_annual
        && (max_end - ann.end).num_days() <= 100
    {
        return Some(ann.val.round_dp(0));
    }

    // Annualize the longest duration window ending at max_end (e.g. 9m YTD > 3m Q3).
    let best_at_max = pool
        .into_iter()
        .filter(|p| p.end == max_end)
        .max_by(|a, b| {
            a.duration_days()
                .unwrap_or(0)
                .cmp(&b.duration_days().unwrap_or(0))
                .then_with(|| a.filed.cmp(&b.filed))
        })?;

    let days = best_at_max.duration_days()?;
    if (330..=400).contains(&days) {
        Some(best_at_max.val.round_dp(0))
    } else {
        Some(((best_at_max.val * dec!(365)) / Decimal::from(days)).round_dp(0))
    }
}

type ShareByDateMap = BTreeMap<NaiveDate, (u8, Reverse<i64>, Option<NaiveDate>, Decimal)>;

fn extract_share_history(
    facts: &serde_json::Map<String, Value>,
) -> (
    Option<Decimal>,
    Option<Decimal>,
    Option<Decimal>,
    Option<NaiveDate>,
) {
    // Prefer point-in-time outstanding share counts (DEI + US-GAAP) for apples-to-apples dilution.
    let mut primary_raw: Vec<(u8, XbrlPoint)> = Vec::new();
    let primary_tags = [
        ("dei", "EntityCommonStockSharesOutstanding", 2u8),
        ("us-gaap", "CommonStockSharesOutstanding", 1u8),
    ];
    for (ns, tag, prio) in primary_tags {
        for pt in collect_points_for_tag(facts, ns, tag, "shares") {
            if pt.val > Decimal::ZERO {
                primary_raw.push((prio, pt));
            }
        }
    }

    let mut by_date: ShareByDateMap = BTreeMap::new();
    if !primary_raw.is_empty() {
        let has_periodic = primary_raw.iter().any(|(_, pt)| pt.is_periodic_form());
        for (prio, pt) in primary_raw {
            if has_periodic && !pt.is_periodic_form() {
                continue;
            }
            let dur = Reverse(pt.duration_days().unwrap_or(0));
            let replace = match by_date.get(&pt.end) {
                None => true,
                Some(&(old_prio, old_dur, old_filed, _)) => {
                    (prio, dur, pt.filed) > (old_prio, old_dur, old_filed)
                }
            };
            if replace {
                by_date.insert(pt.end, (prio, dur, pt.filed, pt.val.round_dp(0)));
            }
        }
    }

    // Fallback to weighted average basic shares if point-in-time counts aren't tagged.
    if by_date.is_empty() {
        let mut fallback_raw: Vec<(u8, XbrlPoint)> = Vec::new();
        for (ns, tag, prio) in [
            (
                "us-gaap",
                "WeightedAverageNumberOfSharesOutstandingBasic",
                1u8,
            ),
            ("ifrs-full", "NumberOfSharesIssued", 0u8),
        ] {
            for pt in collect_points_for_tag(facts, ns, tag, "shares") {
                if pt.val > Decimal::ZERO {
                    fallback_raw.push((prio, pt));
                }
            }
        }
        let has_periodic = fallback_raw.iter().any(|(_, pt)| pt.is_periodic_form());
        for (prio, pt) in fallback_raw {
            if has_periodic && !pt.is_periodic_form() {
                continue;
            }
            // Prefer shorter duration (instant or single-quarter beats YTD) on the same end date.
            let dur = Reverse(pt.duration_days().unwrap_or(0));
            let replace = match by_date.get(&pt.end) {
                None => true,
                Some(&(old_prio, old_dur, old_filed, _)) => {
                    (prio, dur, pt.filed) > (old_prio, old_dur, old_filed)
                }
            };
            if replace {
                by_date.insert(pt.end, (prio, dur, pt.filed, pt.val.round_dp(0)));
            }
        }
    }

    let Some((&latest_date, &(_, _, _, latest_shares))) = by_date.iter().next_back() else {
        return (None, None, None, None);
    };

    let target_1y = latest_date - chrono::Duration::days(365);
    let target_3y = latest_date - chrono::Duration::days(1095);

    let shares_1y = nearest_within(&by_date, target_1y, 95);
    let shares_3y = nearest_within(&by_date, target_3y, 130);

    (Some(latest_shares), shares_1y, shares_3y, Some(latest_date))
}

fn nearest_within(
    by_date: &ShareByDateMap,
    target: NaiveDate,
    tolerance_days: i64,
) -> Option<Decimal> {
    by_date
        .iter()
        .filter_map(|(&d, &(_, _, _, val))| {
            let diff = (d - target).num_days().abs();
            (diff <= tolerance_days).then_some((diff, val))
        })
        .min_by_key(|(diff, _)| *diff)
        .map(|(_, val)| val)
}

fn detect_reporting_currency(facts: &serde_json::Map<String, Value>) -> String {
    let probe_tags = [
        ("us-gaap", "CashAndCashEquivalentsAtCarryingValue"),
        ("us-gaap", "CashCashEquivalentsAndShortTermInvestments"),
        ("us-gaap", "NetCashProvidedByUsedInOperatingActivities"),
        ("ifrs-full", "CashAndCashEquivalents"),
        ("ifrs-full", "CashFlowsFromUsedInOperatingActivities"),
    ];

    let mut fallback: Option<String> = None;
    for (ns, tag) in probe_tags {
        let Some(units) = facts
            .get(ns)
            .and_then(|n| n.get(tag))
            .and_then(|t| t.get("units"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        if units.contains_key("USD") {
            return "USD".to_string();
        }
        for key in units.keys() {
            if key.len() == 3 && key.bytes().all(|b| b.is_ascii_uppercase()) && fallback.is_none() {
                fallback = Some(key.clone());
            }
        }
    }
    fallback.unwrap_or_else(|| "USD".to_string())
}

fn latest_instant_from_tags(
    facts: &serde_json::Map<String, Value>,
    tags: &[(&str, &str)],
    currency: &str,
) -> Option<XbrlPoint> {
    let mut best_overall: Option<(usize, bool, XbrlPoint)> = None;

    for (idx, &(ns, tag)) in tags.iter().enumerate() {
        let pts: Vec<XbrlPoint> = collect_points_for_tag(facts, ns, tag, currency)
            .into_iter()
            .filter(|p| p.start.is_none())
            .collect();
        if pts.is_empty() {
            continue;
        }
        let periodic: Vec<XbrlPoint> = pts
            .iter()
            .filter(|p| p.is_periodic_form())
            .cloned()
            .collect();
        let has_periodic = !periodic.is_empty();
        let pool = if has_periodic { periodic } else { pts };
        let Some(candidate) = pool
            .into_iter()
            .max_by(|a, b| a.end.cmp(&b.end).then_with(|| a.filed.cmp(&b.filed)))
        else {
            continue;
        };

        let replace = match &best_overall {
            None => true,
            Some((old_idx, old_periodic, old_pt)) => {
                (has_periodic, candidate.end, Reverse(idx), candidate.filed)
                    > (*old_periodic, old_pt.end, Reverse(*old_idx), old_pt.filed)
            }
        };
        if replace {
            best_overall = Some((idx, has_periodic, candidate));
        }
    }

    best_overall.map(|(_, _, pt)| pt)
}

fn collect_duration_points(
    facts: &serde_json::Map<String, Value>,
    tags: &[(&str, &str)],
    currency: &str,
) -> Vec<XbrlPoint> {
    let mut best_overall: Option<(usize, bool, NaiveDate, Vec<XbrlPoint>)> = None;

    for (idx, &(ns, tag)) in tags.iter().enumerate() {
        let pts: Vec<XbrlPoint> = collect_points_for_tag(facts, ns, tag, currency)
            .into_iter()
            .filter(|p| {
                p.start.is_some() && p.duration_days().is_some_and(|d| (60..=400).contains(&d))
            })
            .collect();
        if pts.is_empty() {
            continue;
        }
        let periodic_max = pts
            .iter()
            .filter(|p| p.is_periodic_form())
            .map(|p| p.end)
            .max();
        let (has_periodic, max_end) = match periodic_max {
            Some(d) => (true, d),
            None => (false, pts.iter().map(|p| p.end).max().unwrap()),
        };

        let replace = match &best_overall {
            None => true,
            Some((old_idx, old_periodic, old_max_end, _)) => {
                (has_periodic, max_end, Reverse(idx))
                    > (*old_periodic, *old_max_end, Reverse(*old_idx))
            }
        };
        if replace {
            best_overall = Some((idx, has_periodic, max_end, pts));
        }
    }

    best_overall.map(|(_, _, _, pts)| pts).unwrap_or_default()
}

fn collect_points_for_tag(
    facts: &serde_json::Map<String, Value>,
    namespace: &str,
    tag: &str,
    unit: &str,
) -> Vec<XbrlPoint> {
    let Some(arr) = facts
        .get(namespace)
        .and_then(|ns| ns.get(tag))
        .and_then(|t| t.get("units"))
        .and_then(|u| u.get(unit))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(end_raw) = item.get("end").and_then(Value::as_str) else {
            continue;
        };
        let Ok(end) = NaiveDate::parse_from_str(end_raw, "%Y-%m-%d") else {
            continue;
        };
        let Some(val) = item.get("val").and_then(json_number_to_decimal) else {
            continue;
        };
        let start = item
            .get("start")
            .and_then(Value::as_str)
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
        let filed = item
            .get("filed")
            .and_then(Value::as_str)
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
        let form = item
            .get("form")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        out.push(XbrlPoint {
            start,
            end,
            filed,
            form,
            val,
        });
    }
    out
}

fn json_number_to_decimal(v: &Value) -> Option<Decimal> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Some(Decimal::from(i));
            }
            let s = n.to_string();
            Decimal::from_str(&s)
                .or_else(|_| Decimal::from_scientific(&s))
                .ok()
        }
        Value::String(s) => Decimal::from_str(s.trim())
            .or_else(|_| Decimal::from_scientific(s.trim()))
            .ok(),
        _ => None,
    }
}

pub(crate) fn validate_sec_url(raw: &str) -> Result<url::Url, ResearchDataError> {
    let parsed = url::Url::parse(raw.trim()).map_err(|e| ResearchDataError::FetchFailed {
        provider: "sec_edgar".into(),
        reason: format!("invalid SEC EDGAR URL: {e}"),
    })?;
    if parsed.scheme() != "https" {
        return Err(ResearchDataError::FetchFailed {
            provider: "sec_edgar".into(),
            reason: format!("disallowed SEC URL scheme '{}'", parsed.scheme()),
        });
    }
    let host = parsed
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if host != "sec.gov" && !host.ends_with(".sec.gov") {
        return Err(ResearchDataError::FetchFailed {
            provider: "sec_edgar".into(),
            reason: format!("disallowed SEC host '{host}'"),
        });
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn validates_sec_user_agent() {
        assert!(validate_user_agent("").is_err());
        assert!(validate_user_agent("Mozilla/5.0").is_err());
        assert!(validate_user_agent("TomeResearch me@example.com").is_ok());
    }

    #[test]
    fn parses_company_tickers_and_zero_pads_ciks() {
        let payload = json!({
            "0": { "cik_str": 1607678, "ticker": "VKTX", "title": "Viking Therapeutics, Inc." },
            "1": { "cik_str": "0000320193", "ticker": "AAPL", "title": "Apple Inc." }
        });
        let map = parse_company_tickers_json(&payload);
        assert_eq!(
            map.get("VKTX"),
            Some(&("0001607678".into(), "Viking Therapeutics, Inc.".into()))
        );
        assert_eq!(
            map.get("AAPL"),
            Some(&("0000320193".into(), "Apple Inc.".into()))
        );
    }

    #[test]
    fn parses_submissions_json_and_classifies_forms() {
        let asset_id = AssetId::new();
        let payload = json!({
            "name": "Viking Therapeutics, Inc.",
            "filings": {
                "recent": {
                    "accessionNumber": [
                        "0001607678-26-000015",
                        "0001607678-26-000012",
                        "0001607678-26-000010",
                        "0001607678-26-000008"
                    ],
                    "form": ["424B5", "8-K", "10-Q", "SC 13G/A"],
                    "filingDate": ["2026-05-02", "2026-04-30", "2026-04-28", "2026-02-14"],
                    "reportDate": ["", "2026-04-29", "2026-03-31", ""],
                    "primaryDocument": ["prospectus.htm", "form8k.htm", "vktx-q1.htm", ""],
                    "primaryDocDescription": ["Prospectus Supplement", "Current Report", "10-Q", "Ownership"]
                }
            }
        });

        let res = parse_submissions_json(asset_id, "0001607678", &payload).unwrap();
        assert_eq!(
            res.entity_name.as_deref(),
            Some("Viking Therapeutics, Inc.")
        );
        assert_eq!(res.filings.len(), 4);
        assert_eq!(res.filings[0].category, FilingCategory::Dilution);
        assert_eq!(
            res.filings[0].sec_url,
            "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000015/prospectus.htm"
        );
        assert_eq!(res.filings[1].category, FilingCategory::Material);
        assert_eq!(res.filings[2].category, FilingCategory::Financial);
        assert_eq!(res.filings[3].category, FilingCategory::Ownership);
        // Empty primaryDocument falls back to accession index page
        assert!(
            res.filings[3]
                .sec_url
                .ends_with("0001607678-26-000008-index.htm")
        );
    }

    #[test]
    fn xbrl_parser_normalizes_ytd_burn_avoids_cash_double_count_and_extracts_dilution() {
        // Realistic Q3 10-Q where OCF is reported as 9-month YTD (-135M over 273 days) -> ~45.12M/quarter burn,
        // NOT 135M/quarter (3x overstatement)!
        // Also has BOTH combined CashCashEquivalentsAndShortTermInvestments (800M) AND separate
        // Cash (200M) + MarketableSecurities (600M) on the same end date -> keeps 200M + 600M = 800M, NOT 1400M!
        let payload = json!({
            "entityName": "Example Bio Inc.",
            "facts": {
                "dei": {
                    "EntityCommonStockSharesOutstanding": {
                        "units": {
                            "shares": [
                                { "end": "2023-09-30", "val": 80000000, "form": "10-Q", "filed": "2023-11-05" },
                                { "end": "2025-09-30", "val": 100000000, "form": "10-Q", "filed": "2025-11-05" },
                                { "end": "2026-09-30", "val": 115000000, "form": "10-Q", "filed": "2026-11-04" }
                            ]
                        }
                    }
                },
                "us-gaap": {
                    "CashCashEquivalentsAndShortTermInvestments": {
                        "units": {
                            "USD": [
                                { "end": "2026-09-30", "val": 800000000, "form": "10-Q", "filed": "2026-11-04" }
                            ]
                        }
                    },
                    "CashAndCashEquivalentsAtCarryingValue": {
                        "units": {
                            "USD": [
                                { "end": "2026-09-30", "val": 200000000, "form": "10-Q", "filed": "2026-11-04" }
                            ]
                        }
                    },
                    "MarketableSecuritiesCurrent": {
                        "units": {
                            "USD": [
                                { "end": "2026-09-30", "val": 600000000, "form": "10-Q", "filed": "2026-11-04" }
                            ]
                        }
                    },
                    "NetCashProvidedByUsedInOperatingActivities": {
                        "units": {
                            "USD": [
                                {
                                    "start": "2026-01-01",
                                    "end": "2026-09-30",
                                    "val": -135000000,
                                    "form": "10-Q",
                                    "filed": "2026-11-04"
                                }
                            ]
                        }
                    },
                    "ResearchAndDevelopmentExpense": {
                        "units": {
                            "USD": [
                                {
                                    "start": "2026-01-01",
                                    "end": "2026-09-30",
                                    "val": 120000000,
                                    "form": "10-Q",
                                    "filed": "2026-11-04"
                                }
                            ]
                        }
                    }
                }
            }
        });

        let snap = parse_company_facts_json("0001234567", &payload).unwrap();
        assert_eq!(snap.reporting_currency, "USD");
        assert_eq!(snap.cash_and_equivalents, Some(dec!(200000000)));
        assert_eq!(snap.marketable_securities, Some(dec!(600000000)));
        // 273 days: 135_000_000 * 91.25 / 273 = 45_123_626
        assert_eq!(snap.quarterly_operating_burn, Some(dec!(45123626)));
        // Annualized R&D: 120_000_000 * 365 / 273 = 160_439_560
        assert_eq!(snap.rd_expense_ttm, Some(dec!(160439560)));
        assert_eq!(snap.shares_outstanding, Some(dec!(115000000)));
        assert_eq!(snap.shares_1y_ago, Some(dec!(100000000)));
        assert_eq!(snap.shares_3y_ago, Some(dec!(80000000)));
        assert_eq!(snap.period_end_date, NaiveDate::from_ymd_opt(2026, 9, 30));
    }

    #[test]
    fn xbrl_parser_uses_combined_cash_when_separate_marketable_securities_absent() {
        let payload = json!({
            "entityName": "Combined Cash Corp.",
            "facts": {
                "us-gaap": {
                    "CashCashEquivalentsAndShortTermInvestments": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 420000000, "form": "10-Q", "filed": "2026-05-01" }
                            ]
                        }
                    },
                    "CashAndCashEquivalentsAtCarryingValue": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 120000000, "form": "10-Q", "filed": "2026-05-01" }
                            ]
                        }
                    },
                    "NetCashProvidedByUsedInOperatingActivities": {
                        "units": {
                            "USD": [
                                {
                                    "start": "2026-01-01",
                                    "end": "2026-03-31",
                                    "val": 30000000,
                                    "form": "10-Q",
                                    "filed": "2026-05-01"
                                }
                            ]
                        }
                    }
                }
            }
        });

        let snap = parse_company_facts_json("0009999999", &payload).unwrap();
        assert_eq!(snap.cash_and_equivalents, Some(dec!(420000000)));
        assert_eq!(snap.marketable_securities, None);
        // Positive OCF (+30M) -> negative burn (-30M) -> CashFlowPositive
        assert_eq!(snap.quarterly_operating_burn, Some(dec!(-30000000)));
    }

    #[test]
    fn xbrl_parser_picks_freshest_tag_on_gaap_switch_and_anchors_period_on_financials() {
        // Company used MarketableSecuritiesCurrent & NetCashProvidedByUsedInOperatingActivities in 2023,
        // then switched to ShortTermInvestments & ...ContinuingOperations in 2026.
        // Cover-page DEI share date is 2026-05-04 (after 2026-03-31 quarter end) and must not shift period_end_date.
        let payload = json!({
            "entityName": "Tag Switch Bio Inc.",
            "facts": {
                "dei": {
                    "EntityCommonStockSharesOutstanding": {
                        "units": {
                            "shares": [
                                { "end": "2026-05-04", "val": 50000000, "form": "10-Q", "filed": "2026-05-06" }
                            ]
                        }
                    }
                },
                "us-gaap": {
                    "CashAndCashEquivalentsAtCarryingValue": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 100000000, "form": "10-Q", "filed": "2026-05-06" }
                            ]
                        }
                    },
                    "MarketableSecuritiesCurrent": {
                        "units": {
                            "USD": [
                                { "end": "2023-12-31", "val": 50000000, "form": "10-K", "filed": "2024-03-01" }
                            ]
                        }
                    },
                    "ShortTermInvestments": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 350000000, "form": "10-Q", "filed": "2026-05-06" }
                            ]
                        }
                    },
                    "NetCashProvidedByUsedInOperatingActivities": {
                        "units": {
                            "USD": [
                                { "start": "2023-01-01", "end": "2023-12-31", "val": -40000000, "form": "10-K", "filed": "2024-03-01" }
                            ]
                        }
                    },
                    "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations": {
                        "units": {
                            "USD": [
                                { "start": "2026-01-01", "end": "2026-03-31", "val": -25000000, "form": "10-Q", "filed": "2026-05-06" }
                            ]
                        }
                    }
                }
            }
        });

        let snap = parse_company_facts_json("0001112223", &payload).unwrap();
        assert_eq!(snap.cash_and_equivalents, Some(dec!(100000000)));
        assert_eq!(snap.marketable_securities, Some(dec!(350000000)));
        assert_eq!(snap.quarterly_operating_burn, Some(dec!(25000000)));
        assert_eq!(snap.period_end_date, NaiveDate::from_ymd_opt(2026, 3, 31));
    }

    #[test]
    fn xbrl_parser_extracts_total_debt_and_ignores_stale_retired_debt() {
        // Fresh noncurrent + current debt are summed cleanly without double-counting.
        let with_debt = serde_json::json!({
            "entityName": "Levered Biotech Inc.",
            "facts": {
                "us-gaap": {
                    "CashAndCashEquivalentsAtCarryingValue": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 300000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "LongTermDebtNoncurrent": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 80000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "LongTermDebtCurrent": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 20000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    }
                }
            }
        });
        let snap = parse_company_facts_json("0002223334", &with_debt).unwrap();
        assert_eq!(snap.total_debt, Some(dec!(100000000)));

        // Stale debt from >180 days before the latest balance-sheet cash date is ignored.
        let retired_debt = serde_json::json!({
            "entityName": "Debt-Free Biotech Inc.",
            "facts": {
                "us-gaap": {
                    "CashAndCashEquivalentsAtCarryingValue": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 300000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "LongTermDebtNoncurrent": {
                        "units": {
                            "USD": [
                                { "end": "2024-12-31", "val": 50000000, "form": "10-K", "filed": "2025-03-01" }
                            ]
                        }
                    }
                }
            }
        });
        let snap_retired = parse_company_facts_json("0002223335", &retired_debt).unwrap();
        assert_eq!(snap_retired.total_debt, None);

        // A broader combined aggregate is not shadowed by partial noncurrent + current tags,
        // and combined facts within 7 days of target_end still count as fresh.
        let combined_beats_partial = serde_json::json!({
            "entityName": "Multi-Tranche Biotech Inc.",
            "facts": {
                "us-gaap": {
                    "CashAndCashEquivalentsAtCarryingValue": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 400000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "DebtAndCapitalLeaseObligations": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-30", "val": 500000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "ConvertibleLongTermNotesPayable": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 50000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "LongTermDebtCurrent": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 50000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    }
                }
            }
        });
        let snap_combined =
            parse_company_facts_json("0002223336", &combined_beats_partial).unwrap();
        assert_eq!(snap_combined.total_debt, Some(dec!(500000000)));

        // When noncurrent + current (incl. short-term borrowings) exceeds a narrower LongTermDebt
        // tag, the complete non-overlapping sum wins.
        let split_beats_narrow = serde_json::json!({
            "entityName": "ShortTerm Revolver Biotech Inc.",
            "facts": {
                "us-gaap": {
                    "CashAndCashEquivalentsAtCarryingValue": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 400000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "LongTermDebt": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 100000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "LongTermDebtNoncurrent": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 80000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "DebtCurrent": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 40000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    }
                }
            }
        });
        let snap_split = parse_company_facts_json("0002223337", &split_beats_narrow).unwrap();
        assert_eq!(snap_split.total_debt, Some(dec!(120000000)));
    }

    #[test]
    fn xbrl_burn_smooths_q1_with_prior_fy_and_q1_for_ttm_average() {
        // FY2025 OCF = -160M, Q1 2025 OCF = -30M, Q1 2026 OCF = -70M (lumpy Q1 bonus/milestone).
        // Exact TTM OCF = -160M - (-30M) + (-70M) = -200M -> smoothed quarterly burn = 50M (not 70M).
        let payload = serde_json::json!({
            "entityName": "Smoothed Burn Bio Inc.",
            "facts": {
                "us-gaap": {
                    "CashAndCashEquivalentsAtCarryingValue": {
                        "units": {
                            "USD": [
                                { "end": "2026-03-31", "val": 300000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    },
                    "NetCashProvidedByUsedInOperatingActivities": {
                        "units": {
                            "USD": [
                                { "start": "2025-01-01", "end": "2025-03-31", "val": -30000000, "form": "10-Q", "filed": "2025-05-05" },
                                { "start": "2025-01-01", "end": "2025-12-31", "val": -160000000, "form": "10-K", "filed": "2026-02-28" },
                                { "start": "2026-01-01", "end": "2026-03-31", "val": -70000000, "form": "10-Q", "filed": "2026-05-05" }
                            ]
                        }
                    }
                }
            }
        });
        let snap = parse_company_facts_json("0002223338", &payload).unwrap();
        assert_eq!(snap.quarterly_operating_burn, Some(dec!(50000000)));
        assert_eq!(snap.period_end_date, NaiveDate::from_ymd_opt(2026, 3, 31));
    }

    #[test]
    fn parse_submissions_extracts_8k_items_without_extra_requests() {
        let payload = serde_json::json!({
            "name": "Example Bio Inc.",
            "filings": {
                "recent": {
                    "accessionNumber": ["0001234567-26-000001", "0001234567-26-000002"],
                    "form": ["8-K", "10-Q"],
                    "filingDate": ["2026-05-12", "2026-05-01"],
                    "reportDate": ["2026-05-10", "2026-03-31"],
                    "primaryDocument": ["f8k.htm", "f10q.htm"],
                    "primaryDocDescription": ["Current Report", "Quarterly Report"],
                    "items": [["5.02", "8.01"], []]
                }
            }
        });
        let res = parse_submissions_json(AssetId::new(), "0001234567", &payload).unwrap();
        assert_eq!(res.filings.len(), 2);
        assert_eq!(res.filings[0].items, vec!["5.02", "8.01"]);
        assert!(res.filings[1].items.is_empty());
    }

    #[test]
    fn material_text_candidate_matches_6k_and_material_8k_items() {
        let base_filing = |form: &str, items: Vec<&str>| SecFiling {
            asset_id: AssetId::new(),
            accession_number: "0001234567-26-000010".into(),
            form_type: form.into(),
            category: FilingCategory::from_form_type(form),
            filing_date: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            report_date: None,
            primary_document: Some("doc.htm".into()),
            description: None,
            sec_url: "https://www.sec.gov/Archives/edgar/data/1/000123456726000010/doc.htm".into(),
            source: "sec_edgar".into(),
            items: items.into_iter().map(str::to_string).collect(),
        };

        assert!(is_material_text_candidate(&base_filing("6-K", vec![])));
        assert!(is_material_text_candidate(&base_filing("6-K/A", vec![])));
        assert!(is_material_text_candidate(&base_filing(
            "8-K",
            vec!["7.01", "9.01"]
        )));
        assert!(is_material_text_candidate(&base_filing(
            "8-K",
            vec!["2.02"]
        )));
        assert!(is_material_text_candidate(&base_filing(
            "8-K",
            vec!["8.01"]
        )));
        assert!(is_material_text_candidate(&base_filing(
            "8-K",
            vec!["1.01"]
        )));
        assert!(is_material_text_candidate(&base_filing(
            "8-K",
            vec!["2.03"]
        )));
        assert!(is_material_text_candidate(&base_filing(
            "8-K",
            vec!["3.02"]
        )));
        assert!(is_material_text_candidate(&base_filing("424B5", vec![])));
        assert!(is_material_text_candidate(&base_filing("424B4", vec![])));
        assert!(!is_material_text_candidate(&base_filing(
            "8-K",
            vec!["5.07"]
        )));
        assert!(!is_material_text_candidate(&base_filing("10-Q", vec![])));

        assert!(is_business_summary_candidate(&base_filing("10-K", vec![])));
        assert!(is_business_summary_candidate(&base_filing(
            "10-K/A",
            vec![]
        )));
        assert!(is_business_summary_candidate(&base_filing("S-1", vec![])));
        assert!(is_business_summary_candidate(&base_filing("20-F", vec![])));
        assert!(is_business_summary_candidate(&base_filing("F-1", vec![])));
        assert!(!is_business_summary_candidate(&base_filing("10-Q", vec![])));
        assert!(!is_business_summary_candidate(&base_filing(
            "8-K",
            vec!["1.01"]
        )));

        // Verify 10-K selects only primary document as `business_summary` and skips EX-99 exhibits.
        let ten_k = base_filing("10-K", vec![]);
        let ten_k_entries = vec![
            SecIndexDocEntry {
                description: Some("10-K Annual Report".into()),
                filename: "acme-10k.htm".into(),
                url: "https://www.sec.gov/Archives/edgar/data/1/10/acme-10k.htm".into(),
                doc_type: "10-K".into(),
                size_bytes: Some(12_000_000), // >5MB, <=25MB allowed for 10-K
            },
            SecIndexDocEntry {
                description: Some("Exhibit 99.1".into()),
                filename: "ex99-1.htm".into(),
                url: "https://www.sec.gov/Archives/edgar/data/1/10/ex99-1.htm".into(),
                doc_type: "EX-99.1".into(),
                size_bytes: Some(50_000),
            },
        ];
        let ten_k_targets = select_target_documents(
            &ten_k_entries,
            &ten_k,
            "https://www.sec.gov/Archives/edgar/data/1/10",
        );
        assert_eq!(ten_k_targets.len(), 1);
        assert_eq!(ten_k_targets[0].doc_role, "business_summary");
        assert_eq!(ten_k_targets[0].filename, "acme-10k.htm");
    }

    #[test]
    fn unwrap_ixbrl_and_parse_index_html_selects_primary_and_ex99_only() {
        assert_eq!(
            unwrap_ixbrl_url("/ix?doc=/Archives/edgar/data/1607678/000156459026004999/vktx-8k.htm"),
            "https://www.sec.gov/Archives/edgar/data/1607678/000156459026004999/vktx-8k.htm"
        );

        let index_html = r#"
        <table class="tableFile">
          <tr><th>Seq</th><th>Description</th><th>Document</th><th>Type</th><th>Size</th></tr>
          <tr>
            <td>1</td>
            <td>8-K</td>
            <td><a href="/ix?doc=/Archives/edgar/data/1607678/000156459026004999/vktx-8k.htm">vktx-8k.htm</a></td>
            <td>8-K</td>
            <td>45,120</td>
          </tr>
          <tr>
            <td>2</td>
            <td>Press Release</td>
            <td><a href="/Archives/edgar/data/1607678/000156459026004999/ex99-1.htm">ex99-1.htm</a></td>
            <td>EX-99.1</td>
            <td>28,400</td>
          </tr>
          <tr>
            <td>3</td>
            <td>Investor Deck</td>
            <td><a href="/Archives/edgar/data/1607678/000156459026004999/ex99-2.htm">ex99-2.htm</a></td>
            <td>EX-99.2</td>
            <td>91,000</td>
          </tr>
          <tr>
            <td>4</td>
            <td>Slide PDF</td>
            <td><a href="/Archives/edgar/data/1607678/000156459026004999/deck.pdf">deck.pdf</a></td>
            <td>EX-99.3</td>
            <td>2,100,000</td>
          </tr>
          <tr>
            <td>5</td>
            <td>Giant Exhibit</td>
            <td><a href="/Archives/edgar/data/1607678/000156459026004999/huge.htm">huge.htm</a></td>
            <td>EX-99.4</td>
            <td>9,500,000</td>
          </tr>
        </table>
        "#;
        let base_url = "https://www.sec.gov/Archives/edgar/data/1607678/000156459026004999";
        let entries = parse_filing_index_html(index_html, base_url);
        assert_eq!(entries.len(), 5);

        let filing = SecFiling {
            asset_id: AssetId::new(),
            accession_number: "0001564590-26-004999".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            report_date: None,
            primary_document: Some("vktx-8k.htm".into()),
            description: Some("Current Report".into()),
            sec_url: format!("{base_url}/vktx-8k.htm"),
            source: "sec_edgar".into(),
            items: vec!["7.01".into(), "9.01".into()],
        };

        let targets = select_target_documents(&entries, &filing, base_url);
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0].doc_role, "primary");
        assert_eq!(targets[0].url, format!("{base_url}/vktx-8k.htm"));
        assert_eq!(targets[1].doc_role, "ex99_1");
        assert_eq!(targets[1].doc_type, "EX-99.1");
        assert_eq!(targets[2].doc_role, "ex99_2");
        assert_eq!(targets[2].doc_type, "EX-99.2");
    }

    #[test]
    fn validate_sec_url_restricts_to_https_sec_gov_hosts() {
        assert!(validate_sec_url("https://www.sec.gov/Archives/edgar/data/1/a.htm").is_ok());
        assert!(validate_sec_url("https://data.sec.gov/submissions/CIK0001234567.json").is_ok());
        assert!(validate_sec_url("https://sec.gov/files/company_tickers.json").is_ok());
        assert!(validate_sec_url("http://www.sec.gov/Archives/edgar/data/1/a.htm").is_err());
        assert!(validate_sec_url("https://evil.com/sec.gov").is_err());
        assert!(validate_sec_url("https://sec.gov.evil.com/test").is_err());
    }

    #[test]
    fn single_ex99_2_is_not_duplicated_as_ex99_1() {
        let base_url = "https://www.sec.gov/Archives/edgar/data/1607678/000156459026005000";
        let index_html = r#"
        <table class="tableFile">
          <tr><th>Seq</th><th>Description</th><th>Document</th><th>Type</th><th>Size</th></tr>
          <tr>
            <td>1</td><td>8-K</td>
            <td><a href="/Archives/edgar/data/1607678/000156459026005000/main-8k.htm">main-8k.htm</a></td>
            <td>8-K</td><td>12,000</td>
          </tr>
          <tr>
            <td>2</td><td>Investor Slides</td>
            <td><a href="/Archives/edgar/data/1607678/000156459026005000/ex99-2.htm">ex99-2.htm</a></td>
            <td>EX-99.2</td><td>85,000</td>
          </tr>
        </table>
        "#;
        let entries = parse_filing_index_html(index_html, base_url);
        let filing = SecFiling {
            asset_id: AssetId::new(),
            accession_number: "0001564590-26-005000".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            report_date: None,
            primary_document: Some("main-8k.htm".into()),
            description: None,
            sec_url: format!("{base_url}/main-8k.htm"),
            source: "sec_edgar".into(),
            items: vec!["7.01".into()],
        };
        let targets = select_target_documents(&entries, &filing, base_url);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].doc_role, "primary");
        assert_eq!(targets[1].doc_role, "ex99_2");
        assert!(!targets.iter().any(|t| t.doc_role == "ex99_1"));
    }
}
