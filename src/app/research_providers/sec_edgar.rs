//! Free SEC EDGAR provider (`data.sec.gov`) for regulatory filings and XBRL company facts.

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

use super::http::{DEFAULT_USER_AGENT, ThrottledClient, fetch_err, json_str};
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

    async fn send_sec_get(
        &self,
        url: &str,
        user_agent: &str,
        accept: &'static str,
        cached: Option<&ConditionalCacheEntry>,
    ) -> Result<reqwest::Response, ResearchDataError> {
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
        if let Some(entry) = cached {
            if let Some(val) = entry
                .etag
                .as_deref()
                .and_then(|s| HeaderValue::from_str(s).ok())
            {
                headers.insert(IF_NONE_MATCH, val);
            }
            if let Some(val) = entry
                .last_modified
                .as_deref()
                .and_then(|s| HeaderValue::from_str(s).ok())
            {
                headers.insert(IF_MODIFIED_SINCE, val);
            }
        }
        self.http
            .client()
            .get(url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| fetch_err("sec_edgar", format!("HTTP request failed: {e}")))
    }

    fn check_sec_status(
        &self,
        status: reqwest::StatusCode,
        url: &str,
    ) -> Result<(), ResearchDataError> {
        if status == reqwest::StatusCode::FORBIDDEN
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            return Err(fetch_err(
                "sec_edgar",
                format!(
                    "SEC EDGAR returned HTTP {} — verify your SEC User-Agent includes a valid contact email and retry shortly",
                    status.as_u16()
                ),
            ));
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(ResearchDataError::NotFound {
                provider: "sec_edgar".into(),
                resource: url.to_string(),
            });
        }
        if !status.is_success() {
            return Err(fetch_err(
                "sec_edgar",
                format!("SEC EDGAR returned HTTP {}", status.as_u16()),
            ));
        }
        Ok(())
    }

    pub(crate) async fn fetch_json(
        &self,
        url: &str,
        user_agent: &str,
    ) -> Result<Value, ResearchDataError> {
        let body = self.fetch_text(url, user_agent, "application/json").await?;
        serde_json::from_str(&body)
            .map_err(|e| fetch_err("sec_edgar", format!("failed to decode SEC EDGAR JSON: {e}")))
    }

    pub(crate) async fn fetch_json_conditional(
        &self,
        url: &str,
        user_agent: &str,
    ) -> Result<Value, ResearchDataError> {
        let cached = self.submissions_cache.read().await.get(url).cloned();
        let resp = self
            .send_sec_get(url, user_agent, "application/json", cached.as_ref())
            .await?;
        let status = resp.status();
        let header_str = |name| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let (resp_etag, resp_lm) = (header_str(ETAG), header_str(LAST_MODIFIED));

        if status == reqwest::StatusCode::NOT_MODIFIED
            && let Some(entry) = cached
        {
            let mut guard = self.submissions_cache.write().await;
            if let Some(slot) = guard.get_mut(url) {
                slot.last_used = Instant::now();
                slot.etag = resp_etag.or(slot.etag.take());
                slot.last_modified = resp_lm.or(slot.last_modified.take());
            }
            return Ok(entry.payload);
        }
        self.check_sec_status(status, url)?;

        let body = resp.text().await.map_err(|e| {
            fetch_err(
                "sec_edgar",
                format!("failed to read SEC EDGAR response body: {e}"),
            )
        })?;
        let payload: Value = serde_json::from_str(&body)
            .map_err(|e| fetch_err("sec_edgar", format!("failed to decode SEC EDGAR JSON: {e}")))?;

        let mut guard = self.submissions_cache.write().await;
        if resp_etag.is_some() || resp_lm.is_some() {
            if !guard.contains_key(url)
                && guard.len() >= MAX_SUBMISSIONS_CACHE_ENTRIES
                && let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, v)| v.last_used)
                    .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
            guard.insert(
                url.into(),
                ConditionalCacheEntry {
                    etag: resp_etag,
                    last_modified: resp_lm,
                    payload: payload.clone(),
                    last_used: Instant::now(),
                },
            );
        } else {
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
        let mut resp = self.send_sec_get(url, user_agent, accept, None).await?;
        self.check_sec_status(resp.status(), url)?;
        if let Some(len) = resp.content_length().filter(|&len| len > max_bytes) {
            return Err(fetch_err(
                "sec_edgar",
                format!(
                    "SEC EDGAR response exceeds maximum allowed size ({len} > {max_bytes} bytes)"
                ),
            ));
        }
        let cap = resp
            .content_length()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(16 * 1024)
            .min(max_bytes as usize);
        let mut buf = Vec::with_capacity(cap);
        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            fetch_err(
                "sec_edgar",
                format!("failed to read SEC EDGAR response body: {e}"),
            )
        })? {
            if buf.len().saturating_add(chunk.len()) > max_bytes as usize {
                return Err(fetch_err(
                    "sec_edgar",
                    format!("SEC EDGAR response exceeds maximum allowed size ({max_bytes} bytes)"),
                ));
            }
            buf.extend_from_slice(&chunk);
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    async fn ticker_map(&self, user_agent: &str) -> Result<TickerCikMap, ResearchDataError> {
        if let Some((fetched_at, map)) = self.ticker_cache.read().await.as_ref()
            && fetched_at.elapsed() < TICKER_MAP_TTL
        {
            return Ok(map.clone());
        }
        let map =
            parse_company_tickers_json(&self.fetch_json(COMPANY_TICKERS_URL, user_agent).await?);
        *self.ticker_cache.write().await = Some((Instant::now(), map.clone()));
        Ok(map)
    }

    async fn resolve_cik(
        &self,
        asset: &Asset,
        cik_override: Option<&str>,
        user_agent: &str,
    ) -> Result<(String, Option<String>), ResearchDataError> {
        if let Some(raw) = cik_override.map(str::trim).filter(|s| !s.is_empty()) {
            return normalize_sec_cik(raw)
                .map(|cik| (cik, None))
                .map_err(|r| fetch_err("sec_edgar", r));
        }
        let map = self.ticker_map(user_agent).await?;
        lookup_ticker_in_map(&map, asset)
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
            let json = self
                .fetch_json_conditional(&format!("{SUBMISSIONS_URL_PREFIX}{cik}.json"), user_agent)
                .await?;
            let mut res = parse_submissions_json(asset.id(), &cik, &json)?;
            res.entity_name = res.entity_name.or(fallback_name);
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
                let base_url = format!(
                    "https://www.sec.gov/Archives/edgar/data/{cik_path}/{}",
                    filing.accession_number.replace('-', "")
                );
                let mut targets = match self
                    .fetch_text(
                        &format!("{base_url}/{}-index.htm", filing.accession_number),
                        user_agent,
                        "text/html, */*",
                    )
                    .await
                {
                    Ok(html) => select_target_documents(
                        &parse_filing_index_html(&html, &base_url),
                        filing,
                        &base_url,
                    ),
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
                    && let Some(primary_doc) = filing
                        .primary_document
                        .as_deref()
                        .filter(|p| is_readable_doc_filename(p))
                {
                    targets.push(TargetFilingDoc {
                        doc_role: if is_business_summary_candidate(filing) {
                            "business_summary"
                        } else {
                            "primary"
                        }
                        .into(),
                        doc_type: filing.form_type.clone(),
                        filename: primary_doc
                            .rsplit('/')
                            .next()
                            .unwrap_or(primary_doc)
                            .to_string(),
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
                    let (char_count, excerpt) = (
                        plain_text.chars().count(),
                        build_document_excerpt(&plain_text, 220),
                    );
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
            Ok(self
                .ticker_map(user_agent)
                .await?
                .into_iter()
                .map(|(t, (c, title))| (t, c, title))
                .collect())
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

pub(crate) fn is_material_text_candidate(filing: &SecFiling) -> bool {
    let norm = filing.form_type.trim().to_ascii_uppercase();
    let base = norm.strip_suffix("/A").unwrap_or(&norm);
    matches!(base, "6-K" | "424B5" | "424B4")
        || (base == "8-K"
            && filing
                .items
                .iter()
                .any(|item| MATERIAL_8K_TEXT_ITEMS.contains(&item.trim())))
}

pub(crate) fn is_business_summary_candidate(filing: &SecFiling) -> bool {
    let norm = filing.form_type.trim().to_ascii_uppercase();
    matches!(
        norm.strip_suffix("/A").unwrap_or(&norm),
        "10-K" | "20-F" | "S-1" | "F-1"
    )
}

pub(crate) fn unwrap_ixbrl_url(href: &str) -> String {
    let trimmed = href.trim();
    if let Some(idx) = trimmed.find("doc=") {
        let clean = trimmed[idx + 4..].split('&').next().unwrap_or("").trim();
        return if clean.starts_with('/') {
            format!("https://www.sec.gov{clean}")
        } else {
            clean.to_string()
        };
    }
    if trimmed.starts_with('/') {
        format!("https://www.sec.gov{trimmed}")
    } else {
        trimmed.to_string()
    }
}

fn is_readable_doc_filename(filename: &str) -> bool {
    let lower = filename.trim().to_ascii_lowercase();
    lower.ends_with(".htm") || lower.ends_with(".html") || lower.ends_with(".txt")
}

pub(crate) fn parse_filing_index_html(html: &str, base_url: &str) -> Vec<SecIndexDocEntry> {
    let (mut entries, lower, mut pos) = (Vec::new(), html.to_ascii_lowercase(), 0usize);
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
        let desc_raw = strip_edgar_html_to_text(&cells[1], 300);
        let doc_type = strip_edgar_html_to_text(&cells[3], 64)
            .trim()
            .to_ascii_uppercase();
        let size_bytes = cells
            .get(4)
            .map(|c| strip_edgar_html_to_text(c, 64))
            .and_then(|s| s.trim().replace(',', "").parse().ok());
        let doc_text = strip_edgar_html_to_text(&cells[2], 256);
        let unwrapped = unwrap_ixbrl_url(
            extract_first_href(&cells[2])
                .as_deref()
                .unwrap_or(&doc_text),
        );
        let url = if unwrapped.starts_with("http://") || unwrapped.starts_with("https://") {
            unwrapped
        } else {
            format!(
                "{}/{}",
                base_url.trim_end_matches('/'),
                unwrapped.trim_start_matches('/')
            )
        };
        let filename = url
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&doc_text)
            .trim()
            .to_string();
        if !filename.is_empty() && !doc_type.is_empty() {
            entries.push(SecIndexDocEntry {
                description: (!desc_raw.is_empty()).then_some(desc_raw),
                filename,
                url,
                doc_type,
                size_bytes,
            });
        }
    }
    entries
}

fn extract_td_cells(row_html: &str) -> Vec<String> {
    let (lower, mut cells, mut pos) = (row_html.to_ascii_lowercase(), Vec::new(), 0usize);
    while let Some(rel) = lower[pos..].find("<td") {
        let td_start = pos + rel;
        let Some(gt_rel) = lower[td_start..].find('>') else {
            break;
        };
        let content_start = td_start + gt_rel + 1;
        let Some(end_rel) = lower[content_start..].find("</td>") else {
            break;
        };
        cells.push(row_html[content_start..content_start + end_rel].to_string());
        pos = content_start + end_rel + 5;
    }
    cells
}

fn extract_first_href(cell_html: &str) -> Option<String> {
    let idx = cell_html.to_ascii_lowercase().find("href=")?;
    let rest = cell_html[idx + 5..].trim_start();
    let quote = rest.as_bytes().first().copied()?;
    if quote == b'"' || quote == b'\'' {
        let inner = &rest[1..];
        Some(inner[..inner.find(quote as char)?].trim().to_string())
    } else {
        let end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '>')
            .unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    }
}

fn matches_ex99_num(e: &SecIndexDocEntry, num: &str) -> bool {
    let fname = e.filename.to_ascii_lowercase();
    let (d1, d2, d3) = (
        format!("EX-99.{num}"),
        format!("EX-99.0{num}"),
        format!("EX-99.{num}A"),
    );
    e.doc_type == d1
        || e.doc_type == d2
        || e.doc_type == d3
        || fname.contains(&format!("99-{num}"))
        || fname.contains(&format!("99_{num}"))
        || fname.contains(&format!("99{num}"))
}

pub(crate) fn select_target_documents(
    entries: &[SecIndexDocEntry],
    filing: &SecFiling,
    base_url: &str,
) -> Vec<TargetFilingDoc> {
    let is_business = is_business_summary_candidate(filing);
    let form_upper = filing.form_type.trim().to_ascii_uppercase();
    let form_base = form_upper.strip_suffix("/A").unwrap_or(&form_upper);
    let max_bytes = if is_business {
        MAX_BUSINESS_RAW_DOC_BYTES
    } else if matches!(form_base, "424B5" | "424B4") {
        MAX_PROSPECTUS_RAW_DOC_BYTES
    } else {
        MAX_RAW_DOC_BYTES
    };

    let readable: Vec<_> = entries
        .iter()
        .filter(|e| {
            is_readable_doc_filename(&e.filename)
                && e.size_bytes.is_none_or(|sz| sz <= max_bytes)
                && !e.doc_type.starts_with("COMPLETE SUBMISSION")
        })
        .collect();

    let mut targets = Vec::new();
    let primary_role = if is_business {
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
            dt == form_base || (!is_business && (dt == "8-K" || dt == "6-K"))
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
            doc_role: primary_role.into(),
            doc_type: p.doc_type.clone(),
            filename: p.filename.clone(),
            description: p.description.clone().or_else(|| filing.description.clone()),
            url: p.url.clone(),
        });
    } else if let Some(primary_doc) = filing
        .primary_document
        .as_deref()
        .filter(|p| is_readable_doc_filename(p))
    {
        let fname = primary_doc
            .rsplit('/')
            .next()
            .unwrap_or(primary_doc)
            .to_string();
        targets.push(TargetFilingDoc {
            doc_role: primary_role.into(),
            doc_type: filing.form_type.clone(),
            url: format!("{}/{}", base_url.trim_end_matches('/'), fname),
            filename: fname,
            description: filing.description.clone(),
        });
    }

    if is_business {
        return targets;
    }

    let ex99: Vec<_> = readable
        .into_iter()
        .filter(|e| e.doc_type.starts_with("EX-99"))
        .collect();
    if let Some(&ex1) = ex99
        .iter()
        .find(|e| matches!(e.doc_type.as_str(), "EX-99.1" | "EX-99.01" | "EX-99.1A"))
        .or_else(|| ex99.iter().find(|e| matches_ex99_num(e, "1")))
        .or_else(|| {
            (ex99.len() == 1)
                .then(|| ex99.first())
                .flatten()
                .filter(|e| !matches_ex99_num(e, "2"))
        })
    {
        targets.push(TargetFilingDoc {
            doc_role: "ex99_1".into(),
            doc_type: if ex1.doc_type == "EX-99" {
                "EX-99.1".into()
            } else {
                ex1.doc_type.clone()
            },
            filename: ex1.filename.clone(),
            description: ex1.description.clone(),
            url: ex1.url.clone(),
        });
    }
    if let Some(&ex2) = ex99.iter().find(|e| {
        !targets
            .iter()
            .any(|t| t.url == e.url || t.filename == e.filename)
            && matches_ex99_num(e, "2")
    }) {
        targets.push(TargetFilingDoc {
            doc_role: "ex99_2".into(),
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
    let entries: Vec<_> = items
        .iter()
        .filter_map(|item| {
            let name = json_str(item, "name").filter(|n| is_readable_doc_filename(n))?;
            let lower = name.to_ascii_lowercase();
            let size_bytes = item.get("size").and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
            });
            let doc_type = if ["99-1", "99_1", "991"].iter().any(|k| lower.contains(k)) {
                "EX-99.1".into()
            } else if ["99-2", "99_2", "992"].iter().any(|k| lower.contains(k)) {
                "EX-99.2".into()
            } else if filing
                .primary_document
                .as_deref()
                .and_then(|p| p.rsplit('/').next())
                .is_some_and(|p| p.eq_ignore_ascii_case(&name))
            {
                filing.form_type.clone()
            } else {
                return None;
            };
            Some(SecIndexDocEntry {
                description: None,
                url: format!("{}/{}", base_url.trim_end_matches('/'), name),
                filename: name,
                doc_type,
                size_bytes,
            })
        })
        .collect();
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
            let json = self
                .fetch_json(&format!("{COMPANY_FACTS_URL_PREFIX}{cik}.json"), user_agent)
                .await?;
            let mut snap = parse_company_facts_json(&cik, &json)?;
            snap.entity_name = snap.entity_name.or(fallback_name);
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
    fetch_err(
        "sec_edgar",
        format!(
            "ticker '{}' was not found in SEC EDGAR company_tickers.json (set a 10-digit SEC CIK override manually, or use Pro-Forma Overrides for non-US issuers)",
            asset.ticker()
        ),
    )
}

fn lookup_ticker_in_map(map: &TickerCikMap, asset: &Asset) -> Option<(String, String)> {
    let raw = asset.ticker().as_str().trim().to_ascii_uppercase();
    [
        raw.clone(),
        raw.replace('.', "-"),
        raw.replace('-', "."),
        raw.split('.').next().unwrap_or(&raw).to_string(),
    ]
    .into_iter()
    .find_map(|c| map.get(&c).cloned())
}

pub(crate) fn parse_company_tickers_json(root: &Value) -> TickerCikMap {
    root.as_object()
        .into_iter()
        .flat_map(|obj| obj.values())
        .filter_map(|entry| {
            let ticker = entry.get("ticker")?.as_str()?.trim().to_ascii_uppercase();
            let cik_raw = match entry.get("cik_str") {
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::String(s)) => s.clone(),
                _ => return None,
            };
            let cik = normalize_sec_cik(&cik_raw).ok()?;
            let title = entry
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            Some((ticker, (cik, title)))
        })
        .collect()
}

pub(crate) fn parse_submissions_json(
    asset_id: AssetId,
    cik: &str,
    root: &Value,
) -> Result<FilingsSyncResult, ResearchDataError> {
    let entity_name = json_str(root, "name");
    let recent = root
        .pointer("/filings/recent")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            fetch_err(
                "sec_edgar",
                "missing `filings.recent` object in SEC submissions payload",
            )
        })?;

    let (accessions, forms, filing_dates, report_dates, primary_docs, descriptions) = (
        json_str_array(recent.get("accessionNumber")),
        json_str_array(recent.get("form")),
        json_str_array(recent.get("filingDate")),
        json_str_array(recent.get("reportDate")),
        json_str_array(recent.get("primaryDocument")),
        json_str_array(recent.get("primaryDocDescription")),
    );
    let items_rows = json_items_array(recent.get("items"));
    let cik_num = cik.trim_start_matches('0');
    let cik_path = if cik_num.is_empty() { "0" } else { cik_num };
    let opt_str = |v: &[&str], idx: usize| {
        v.get(idx)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let len = accessions.len().min(forms.len()).min(filing_dates.len());
    let mut filings = Vec::with_capacity(len.min(MAX_RECENT_FILINGS));
    for i in 0..len {
        if filings.len() >= MAX_RECENT_FILINGS {
            break;
        }
        let (acc, form) = (accessions[i].trim(), forms[i].trim());
        let Ok(filing_date) = NaiveDate::parse_from_str(filing_dates[i].trim(), "%Y-%m-%d") else {
            continue;
        };
        if acc.is_empty() || form.is_empty() {
            continue;
        }
        let report_date =
            opt_str(&report_dates, i).and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok());
        let primary_document = opt_str(&primary_docs, i);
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
            description: opt_str(&descriptions, i),
            sec_url,
            source: "sec_edgar".into(),
            items: items_rows.get(i).cloned().unwrap_or_default(),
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
        .map(|arr| arr.iter().map(|v| v.as_str().unwrap_or("")).collect())
        .unwrap_or_default()
}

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
        matches!(
            self.form.trim().to_ascii_uppercase().as_str(),
            "10-Q" | "10-K" | "20-F" | "40-F" | "10-Q/A" | "10-K/A" | "20-F/A" | "10-KT" | "10-QT"
        )
    }

    fn duration_days(&self) -> Option<i64> {
        let d = (self.end - self.start?).num_days() + 1;
        (d > 0).then_some(d)
    }
}

pub(crate) fn parse_company_facts_json(
    cik: &str,
    root: &Value,
) -> Result<XbrlFinancialsSnapshot, ResearchDataError> {
    let entity_name = json_str(root, "entityName");
    let facts = root
        .get("facts")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            fetch_err(
                "sec_edgar",
                "missing `facts` object in SEC XBRL companyfacts payload",
            )
        })?;
    let currency = detect_reporting_currency(facts);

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
    let (shares_outstanding, shares_1y_ago, shares_3y_ago, shares_end_date) =
        extract_share_history(facts);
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
    let Some(target_end) = [combined, cash_only]
        .into_iter()
        .flatten()
        .map(|p| p.end)
        .max()
    else {
        return mkt_sec.map_or((None, None, None), |m| {
            (None, Some(m.val.round_dp(0)), Some(m.end))
        });
    };
    let cash_fresh = cash_only.is_some_and(|p| p.end == target_end);
    let mkt_matches = mkt_sec.is_some_and(|m| (m.end - target_end).num_days().abs() <= 7);
    if cash_fresh && mkt_matches {
        return (
            Some(cash_only.unwrap().val.round_dp(0)),
            Some(mkt_sec.unwrap().val.round_dp(0)),
            Some(target_end),
        );
    }
    if combined.is_some_and(|p| p.end == target_end) {
        return (
            Some(combined.unwrap().val.round_dp(0)),
            None,
            Some(target_end),
        );
    }
    cash_only.map_or((None, None, None), |c| {
        (Some(c.val.round_dp(0)), None, Some(c.end))
    })
}

fn filter_pos(o: Option<&XbrlPoint>) -> Option<&XbrlPoint> {
    o.filter(|pt| pt.val >= Decimal::ZERO)
}

fn is_fresh_debt(p: Option<&XbrlPoint>, target_end: NaiveDate) -> Option<&XbrlPoint> {
    p.filter(|pt| (target_end - pt.end).num_days().abs() <= 7)
}

fn select_total_debt(
    combined: Option<&XbrlPoint>,
    noncurrent: Option<&XbrlPoint>,
    current: Option<&XbrlPoint>,
    cash_end_date: Option<NaiveDate>,
) -> Option<Decimal> {
    let (combined, noncurrent, current) = (
        filter_pos(combined),
        filter_pos(noncurrent),
        filter_pos(current),
    );
    let target_end = [combined, noncurrent, current]
        .into_iter()
        .flatten()
        .map(|p| p.end)
        .max()?;
    if cash_end_date.is_some_and(|cash_end| (cash_end - target_end).num_days() > 180) {
        return None;
    }
    let combined_val = is_fresh_debt(combined, target_end).map(|c| c.val.round_dp(0));
    let split_val = match (
        is_fresh_debt(noncurrent, target_end),
        is_fresh_debt(current, target_end),
    ) {
        (Some(nc), Some(cur)) => nc.val.checked_add(cur.val).map(|s| s.round_dp(0)),
        (Some(nc), None) => Some(nc.val.round_dp(0)),
        (None, Some(cur)) => Some(cur.val.round_dp(0)),
        (None, None) => None,
    };
    [combined_val, split_val].into_iter().flatten().max()
}

fn preferred_periodic_pool(points: &[XbrlPoint]) -> Option<(NaiveDate, Vec<&XbrlPoint>)> {
    let valid: Vec<_> = points
        .iter()
        .filter(|p| p.duration_days().is_some_and(|d| (60..=400).contains(&d)))
        .collect();
    if valid.is_empty() {
        return None;
    }
    let periodic: Vec<_> = valid
        .iter()
        .copied()
        .filter(|p| p.is_periodic_form())
        .collect();
    let pool = if periodic.is_empty() { valid } else { periodic };
    let max_end = pool.iter().map(|p| p.end).max()?;
    Some((max_end, pool))
}

fn compute_quarterly_burn_from_ocf(points: &[XbrlPoint]) -> (Option<Decimal>, Option<NaiveDate>) {
    let Some((max_end, pool)) = preferred_periodic_pool(points) else {
        return (None, None);
    };
    let Some(pt) = pool
        .iter()
        .copied()
        .filter(|p| p.end == max_end)
        .max_by(|a, b| {
            a.duration_days()
                .unwrap_or(0)
                .cmp(&b.duration_days().unwrap_or(0))
                .then_with(|| a.filed.cmp(&b.filed))
        })
    else {
        return (None, None);
    };
    let days = pt.duration_days().unwrap_or(91);

    if (75..=105).contains(&days)
        && let Some(prior_fy) = pool
            .iter()
            .copied()
            .filter(|p| {
                p.duration_days().is_some_and(|d| (330..=400).contains(&d))
                    && ((pt.end - p.end).num_days() > 60 && (pt.end - p.end).num_days() <= 125)
            })
            .max_by(|a, b| a.end.cmp(&b.end).then_with(|| a.filed.cmp(&b.filed)))
    {
        let prior_q1 = pool
            .iter()
            .copied()
            .filter(|p| {
                p.duration_days().is_some_and(|d| (75..=105).contains(&d))
                    && ((pt.end - p.end).num_days() >= 350 && (pt.end - p.end).num_days() <= 380)
            })
            .max_by(|a, b| a.filed.cmp(&b.filed));
        let quarterly_ocf = match prior_q1 {
            Some(pq1) => (prior_fy.val - pq1.val + pt.val) / dec!(4),
            None => {
                ((prior_fy.val + pt.val) * dec!(91.25))
                    / Decimal::from(days + prior_fy.duration_days().unwrap_or(365))
            }
        };
        return (Some((-quarterly_ocf).round_dp(0)), Some(pt.end));
    }

    let quarterly_ocf = if (80..=100).contains(&days) {
        pt.val
    } else {
        (pt.val * dec!(91.25)) / Decimal::from(days)
    };
    (Some((-quarterly_ocf).round_dp(0)), Some(pt.end))
}

fn compute_ttm_expense(points: &[XbrlPoint]) -> Option<Decimal> {
    let (max_end, pool) = preferred_periodic_pool(points)?;
    let latest_annual = pool
        .iter()
        .copied()
        .filter(|p| p.duration_days().is_some_and(|d| (330..=400).contains(&d)))
        .max_by(|a, b| a.end.cmp(&b.end).then_with(|| a.filed.cmp(&b.filed)));
    if let Some(ann) = latest_annual.filter(|a| (max_end - a.end).num_days() <= 100) {
        return Some(ann.val.round_dp(0));
    }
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
    Some(if (330..=400).contains(&days) {
        best_at_max.val.round_dp(0)
    } else {
        ((best_at_max.val * dec!(365)) / Decimal::from(days)).round_dp(0)
    })
}

type ShareByDateMap = BTreeMap<NaiveDate, (u8, Reverse<i64>, Option<NaiveDate>, Decimal)>;

fn collect_share_by_date(
    facts: &serde_json::Map<String, Value>,
    tags: &[(&str, &str, u8)],
) -> ShareByDateMap {
    let raw: Vec<_> = tags
        .iter()
        .flat_map(|&(ns, tag, prio)| {
            collect_points_for_tag(facts, ns, tag, "shares")
                .into_iter()
                .filter(|p| p.val > Decimal::ZERO)
                .map(move |pt| (prio, pt))
        })
        .collect();
    let has_periodic = raw.iter().any(|(_, pt)| pt.is_periodic_form());
    let mut by_date = ShareByDateMap::new();
    for (prio, pt) in raw {
        if has_periodic && !pt.is_periodic_form() {
            continue;
        }
        let key = (prio, Reverse(pt.duration_days().unwrap_or(0)), pt.filed);
        if by_date
            .get(&pt.end)
            .is_none_or(|&(op, od, of, _)| key > (op, od, of))
        {
            by_date.insert(pt.end, (prio, key.1, pt.filed, pt.val.round_dp(0)));
        }
    }
    by_date
}

fn extract_share_history(
    facts: &serde_json::Map<String, Value>,
) -> (
    Option<Decimal>,
    Option<Decimal>,
    Option<Decimal>,
    Option<NaiveDate>,
) {
    let mut by_date = collect_share_by_date(
        facts,
        &[
            ("dei", "EntityCommonStockSharesOutstanding", 2),
            ("us-gaap", "CommonStockSharesOutstanding", 1),
        ],
    );
    if by_date.is_empty() {
        by_date = collect_share_by_date(
            facts,
            &[
                (
                    "us-gaap",
                    "WeightedAverageNumberOfSharesOutstandingBasic",
                    1,
                ),
                ("ifrs-full", "NumberOfSharesIssued", 0),
            ],
        );
    }
    let Some((&latest_date, &(_, _, _, latest_shares))) = by_date.iter().next_back() else {
        return (None, None, None, None);
    };
    let nearest = |target: NaiveDate, tol: i64| {
        by_date
            .iter()
            .filter_map(|(&d, &(_, _, _, val))| {
                let diff = (d - target).num_days().abs();
                (diff <= tol).then_some((diff, val))
            })
            .min_by_key(|(diff, _)| *diff)
            .map(|(_, val)| val)
    };
    (
        Some(latest_shares),
        nearest(latest_date - chrono::Duration::days(365), 95),
        nearest(latest_date - chrono::Duration::days(1095), 130),
        Some(latest_date),
    )
}

fn detect_reporting_currency(facts: &serde_json::Map<String, Value>) -> String {
    const PROBE: &[(&str, &str)] = &[
        ("us-gaap", "CashAndCashEquivalentsAtCarryingValue"),
        ("us-gaap", "CashCashEquivalentsAndShortTermInvestments"),
        ("us-gaap", "NetCashProvidedByUsedInOperatingActivities"),
        ("ifrs-full", "CashAndCashEquivalents"),
        ("ifrs-full", "CashFlowsFromUsedInOperatingActivities"),
    ];
    let mut fallback = None;
    for (ns, tag) in PROBE {
        let Some(units) = facts
            .get(*ns)
            .and_then(|n| n.get(*tag))
            .and_then(|t| t.get("units"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        if units.contains_key("USD") {
            return "USD".into();
        }
        fallback = fallback.or_else(|| {
            units
                .keys()
                .find(|k| k.len() == 3 && k.bytes().all(|b| b.is_ascii_uppercase()))
                .cloned()
        });
    }
    fallback.unwrap_or_else(|| "USD".into())
}

fn latest_instant_from_tags(
    facts: &serde_json::Map<String, Value>,
    tags: &[(&str, &str)],
    currency: &str,
) -> Option<XbrlPoint> {
    let mut best: Option<(usize, bool, XbrlPoint)> = None;
    for (idx, &(ns, tag)) in tags.iter().enumerate() {
        let pts: Vec<_> = collect_points_for_tag(facts, ns, tag, currency)
            .into_iter()
            .filter(|p| p.start.is_none())
            .collect();
        if pts.is_empty() {
            continue;
        }
        let periodic: Vec<_> = pts
            .iter()
            .filter(|p| p.is_periodic_form())
            .cloned()
            .collect();
        let has_periodic = !periodic.is_empty();
        let pool = if has_periodic { periodic } else { pts };
        let Some(cand) = pool
            .into_iter()
            .max_by(|a, b| a.end.cmp(&b.end).then_with(|| a.filed.cmp(&b.filed)))
        else {
            continue;
        };
        if best.as_ref().is_none_or(|(oi, op, opt)| {
            (has_periodic, cand.end, Reverse(idx), cand.filed)
                > (*op, opt.end, Reverse(*oi), opt.filed)
        }) {
            best = Some((idx, has_periodic, cand));
        }
    }
    best.map(|(_, _, pt)| pt)
}

fn collect_duration_points(
    facts: &serde_json::Map<String, Value>,
    tags: &[(&str, &str)],
    currency: &str,
) -> Vec<XbrlPoint> {
    let mut best: Option<(usize, bool, NaiveDate, Vec<XbrlPoint>)> = None;
    for (idx, &(ns, tag)) in tags.iter().enumerate() {
        let pts: Vec<_> = collect_points_for_tag(facts, ns, tag, currency)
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
        let (has_periodic, max_end) = periodic_max.map_or_else(
            || (false, pts.iter().map(|p| p.end).max().unwrap()),
            |d| (true, d),
        );
        if best.as_ref().is_none_or(|(oi, op, om, _)| {
            (has_periodic, max_end, Reverse(idx)) > (*op, *om, Reverse(*oi))
        }) {
            best = Some((idx, has_periodic, max_end, pts));
        }
    }
    best.map(|(_, _, _, pts)| pts).unwrap_or_default()
}

fn collect_points_for_tag(
    facts: &serde_json::Map<String, Value>,
    namespace: &str,
    tag: &str,
    unit: &str,
) -> Vec<XbrlPoint> {
    facts
        .get(namespace)
        .and_then(|ns| ns.get(tag))
        .and_then(|t| t.get("units"))
        .and_then(|u| u.get(unit))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let end =
                        NaiveDate::parse_from_str(item.get("end")?.as_str()?, "%Y-%m-%d").ok()?;
                    let val = json_number_to_decimal(item.get("val")?)?;
                    let date_field = |k| {
                        item.get(k)
                            .and_then(Value::as_str)
                            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                    };
                    Some(XbrlPoint {
                        start: date_field("start"),
                        end,
                        filed: date_field("filed"),
                        form: item
                            .get("form")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .into(),
                        val,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn json_number_to_decimal(v: &Value) -> Option<Decimal> {
    match v {
        Value::Number(n) => n.as_i64().map(Decimal::from).or_else(|| {
            let s = n.to_string();
            Decimal::from_str(&s)
                .or_else(|_| Decimal::from_scientific(&s))
                .ok()
        }),
        Value::String(s) => Decimal::from_str(s.trim())
            .or_else(|_| Decimal::from_scientific(s.trim()))
            .ok(),
        _ => None,
    }
}

pub(crate) fn validate_sec_url(raw: &str) -> Result<url::Url, ResearchDataError> {
    let parsed = url::Url::parse(raw.trim())
        .map_err(|e| fetch_err("sec_edgar", format!("invalid SEC EDGAR URL: {e}")))?;
    if parsed.scheme() != "https" {
        return Err(fetch_err(
            "sec_edgar",
            format!("disallowed SEC URL scheme '{}'", parsed.scheme()),
        ));
    }
    let host = parsed
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if host != "sec.gov" && !host.ends_with(".sec.gov") {
        return Err(fetch_err(
            "sec_edgar",
            format!("disallowed SEC host '{host}'"),
        ));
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
        let map = parse_company_tickers_json(&json!({
            "0": { "cik_str": 1607678, "ticker": "VKTX", "title": "Viking Therapeutics, Inc." },
            "1": { "cik_str": "0000320193", "ticker": "AAPL", "title": "Apple Inc." }
        }));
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
        let payload = json!({
            "name": "Viking Therapeutics, Inc.",
            "filings": { "recent": {
                "accessionNumber": ["0001607678-26-000015", "0001607678-26-000012", "0001607678-26-000010", "0001607678-26-000008"],
                "form": ["424B5", "8-K", "10-Q", "SC 13G/A"],
                "filingDate": ["2026-05-02", "2026-04-30", "2026-04-28", "2026-02-14"],
                "reportDate": ["", "2026-04-29", "2026-03-31", ""],
                "primaryDocument": ["prospectus.htm", "form8k.htm", "vktx-q1.htm", ""],
                "primaryDocDescription": ["Prospectus Supplement", "Current Report", "10-Q", "Ownership"]
            } }
        });
        let res = parse_submissions_json(AssetId::new(), "0001607678", &payload).unwrap();
        assert_eq!(
            (res.entity_name.as_deref(), res.filings.len()),
            (Some("Viking Therapeutics, Inc."), 4)
        );
        assert_eq!(
            (
                res.filings[0].category,
                res.filings[1].category,
                res.filings[2].category,
                res.filings[3].category
            ),
            (
                FilingCategory::Dilution,
                FilingCategory::Material,
                FilingCategory::Financial,
                FilingCategory::Ownership
            )
        );
        assert_eq!(
            res.filings[0].sec_url,
            "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000015/prospectus.htm"
        );
        assert!(
            res.filings[3]
                .sec_url
                .ends_with("0001607678-26-000008-index.htm")
        );
    }

    #[test]
    fn xbrl_parser_normalizes_ytd_burn_avoids_cash_double_count_and_extracts_dilution() {
        let payload = json!({
            "entityName": "Example Bio Inc.",
            "facts": {
                "dei": { "EntityCommonStockSharesOutstanding": { "units": { "shares": [
                    { "end": "2023-09-30", "val": 80000000, "form": "10-Q", "filed": "2023-11-05" },
                    { "end": "2025-09-30", "val": 100000000, "form": "10-Q", "filed": "2025-11-05" },
                    { "end": "2026-09-30", "val": 115000000, "form": "10-Q", "filed": "2026-11-04" }
                ] } } },
                "us-gaap": {
                    "CashCashEquivalentsAndShortTermInvestments": { "units": { "USD": [{ "end": "2026-09-30", "val": 800000000, "form": "10-Q", "filed": "2026-11-04" }] } },
                    "CashAndCashEquivalentsAtCarryingValue": { "units": { "USD": [{ "end": "2026-09-30", "val": 200000000, "form": "10-Q", "filed": "2026-11-04" }] } },
                    "MarketableSecuritiesCurrent": { "units": { "USD": [{ "end": "2026-09-30", "val": 600000000, "form": "10-Q", "filed": "2026-11-04" }] } },
                    "NetCashProvidedByUsedInOperatingActivities": { "units": { "USD": [{ "start": "2026-01-01", "end": "2026-09-30", "val": -135000000, "form": "10-Q", "filed": "2026-11-04" }] } },
                    "ResearchAndDevelopmentExpense": { "units": { "USD": [{ "start": "2026-01-01", "end": "2026-09-30", "val": 120000000, "form": "10-Q", "filed": "2026-11-04" }] } }
                }
            }
        });
        let s = parse_company_facts_json("0001234567", &payload).unwrap();
        assert_eq!(
            (
                s.reporting_currency.as_str(),
                s.cash_and_equivalents,
                s.marketable_securities
            ),
            ("USD", Some(dec!(200000000)), Some(dec!(600000000)))
        );
        assert_eq!(
            (s.quarterly_operating_burn, s.rd_expense_ttm),
            (Some(dec!(45123626)), Some(dec!(160439560)))
        );
        assert_eq!(
            (
                s.shares_outstanding,
                s.shares_1y_ago,
                s.shares_3y_ago,
                s.period_end_date
            ),
            (
                Some(dec!(115000000)),
                Some(dec!(100000000)),
                Some(dec!(80000000)),
                NaiveDate::from_ymd_opt(2026, 9, 30)
            )
        );
    }

    #[test]
    fn xbrl_parser_uses_combined_cash_when_separate_marketable_securities_absent() {
        let payload = json!({
            "entityName": "Combined Cash Corp.",
            "facts": { "us-gaap": {
                "CashCashEquivalentsAndShortTermInvestments": { "units": { "USD": [{ "end": "2026-03-31", "val": 420000000, "form": "10-Q", "filed": "2026-05-01" }] } },
                "CashAndCashEquivalentsAtCarryingValue": { "units": { "USD": [{ "end": "2026-03-31", "val": 120000000, "form": "10-Q", "filed": "2026-05-01" }] } },
                "NetCashProvidedByUsedInOperatingActivities": { "units": { "USD": [{ "start": "2026-01-01", "end": "2026-03-31", "val": 30000000, "form": "10-Q", "filed": "2026-05-01" }] } }
            } }
        });
        let s = parse_company_facts_json("0009999999", &payload).unwrap();
        assert_eq!(
            (
                s.cash_and_equivalents,
                s.marketable_securities,
                s.quarterly_operating_burn
            ),
            (Some(dec!(420000000)), None, Some(dec!(-30000000)))
        );
    }

    #[test]
    fn xbrl_parser_picks_freshest_tag_on_gaap_switch_and_anchors_period_on_financials() {
        let payload = json!({
            "entityName": "Tag Switch Bio Inc.",
            "facts": {
                "dei": { "EntityCommonStockSharesOutstanding": { "units": { "shares": [{ "end": "2026-05-04", "val": 50000000, "form": "10-Q", "filed": "2026-05-06" }] } } },
                "us-gaap": {
                    "CashAndCashEquivalentsAtCarryingValue": { "units": { "USD": [{ "end": "2026-03-31", "val": 100000000, "form": "10-Q", "filed": "2026-05-06" }] } },
                    "MarketableSecuritiesCurrent": { "units": { "USD": [{ "end": "2023-12-31", "val": 50000000, "form": "10-K", "filed": "2024-03-01" }] } },
                    "ShortTermInvestments": { "units": { "USD": [{ "end": "2026-03-31", "val": 350000000, "form": "10-Q", "filed": "2026-05-06" }] } },
                    "NetCashProvidedByUsedInOperatingActivities": { "units": { "USD": [{ "start": "2023-01-01", "end": "2023-12-31", "val": -40000000, "form": "10-K", "filed": "2024-03-01" }] } },
                    "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations": { "units": { "USD": [{ "start": "2026-01-01", "end": "2026-03-31", "val": -25000000, "form": "10-Q", "filed": "2026-05-06" }] } }
                }
            }
        });
        let s = parse_company_facts_json("0001112223", &payload).unwrap();
        assert_eq!(
            (
                s.cash_and_equivalents,
                s.marketable_securities,
                s.quarterly_operating_burn,
                s.period_end_date
            ),
            (
                Some(dec!(100000000)),
                Some(dec!(350000000)),
                Some(dec!(25000000)),
                NaiveDate::from_ymd_opt(2026, 3, 31)
            )
        );
    }

    #[test]
    fn xbrl_parser_extracts_total_debt_and_ignores_stale_retired_debt() {
        let cash = json!({ "units": { "USD": [{ "end": "2026-03-31", "val": 300000000, "form": "10-Q", "filed": "2026-05-05" }] } });
        let pt = |end, val| json!({ "units": { "USD": [{ "end": end, "val": val, "form": "10-Q", "filed": "2026-05-05" }] } });

        let s1 = parse_company_facts_json("0002223334", &json!({ "facts": { "us-gaap": { "CashAndCashEquivalentsAtCarryingValue": cash, "LongTermDebtNoncurrent": pt("2026-03-31", 80000000), "LongTermDebtCurrent": pt("2026-03-31", 20000000) } } })).unwrap();
        assert_eq!(s1.total_debt, Some(dec!(100000000)));

        let s2 = parse_company_facts_json("0002223335", &json!({ "facts": { "us-gaap": { "CashAndCashEquivalentsAtCarryingValue": cash, "LongTermDebtNoncurrent": pt("2024-12-31", 50000000) } } })).unwrap();
        assert_eq!(s2.total_debt, None);

        let s3 = parse_company_facts_json("0002223336", &json!({ "facts": { "us-gaap": { "CashAndCashEquivalentsAtCarryingValue": cash, "DebtAndCapitalLeaseObligations": pt("2026-03-30", 500000000), "ConvertibleLongTermNotesPayable": pt("2026-03-31", 50000000), "LongTermDebtCurrent": pt("2026-03-31", 50000000) } } })).unwrap();
        assert_eq!(s3.total_debt, Some(dec!(500000000)));

        let s4 = parse_company_facts_json("0002223337", &json!({ "facts": { "us-gaap": { "CashAndCashEquivalentsAtCarryingValue": cash, "LongTermDebt": pt("2026-03-31", 100000000), "LongTermDebtNoncurrent": pt("2026-03-31", 80000000), "DebtCurrent": pt("2026-03-31", 40000000) } } })).unwrap();
        assert_eq!(s4.total_debt, Some(dec!(120000000)));
    }

    #[test]
    fn xbrl_burn_smooths_q1_with_prior_fy_and_q1_for_ttm_average() {
        let payload = json!({
            "entityName": "Smoothed Burn Bio Inc.",
            "facts": { "us-gaap": {
                "CashAndCashEquivalentsAtCarryingValue": { "units": { "USD": [{ "end": "2026-03-31", "val": 300000000, "form": "10-Q", "filed": "2026-05-05" }] } },
                "NetCashProvidedByUsedInOperatingActivities": { "units": { "USD": [
                    { "start": "2025-01-01", "end": "2025-03-31", "val": -30000000, "form": "10-Q", "filed": "2025-05-05" },
                    { "start": "2025-01-01", "end": "2025-12-31", "val": -160000000, "form": "10-K", "filed": "2026-02-28" },
                    { "start": "2026-01-01", "end": "2026-03-31", "val": -70000000, "form": "10-Q", "filed": "2026-05-05" }
                ] } }
            } }
        });
        let s = parse_company_facts_json("0002223338", &payload).unwrap();
        assert_eq!(
            (s.quarterly_operating_burn, s.period_end_date),
            (Some(dec!(50000000)), NaiveDate::from_ymd_opt(2026, 3, 31))
        );
    }

    #[test]
    fn parse_submissions_extracts_8k_items_without_extra_requests() {
        let payload = json!({
            "name": "Example Bio Inc.",
            "filings": { "recent": {
                "accessionNumber": ["0001234567-26-000001", "0001234567-26-000002"],
                "form": ["8-K", "10-Q"],
                "filingDate": ["2026-05-12", "2026-05-01"],
                "reportDate": ["2026-05-10", "2026-03-31"],
                "primaryDocument": ["f8k.htm", "f10q.htm"],
                "primaryDocDescription": ["Current Report", "Quarterly Report"],
                "items": [["5.02", "8.01"], []]
            } }
        });
        let res = parse_submissions_json(AssetId::new(), "0001234567", &payload).unwrap();
        assert_eq!(
            (
                res.filings.len(),
                &res.filings[0].items,
                res.filings[1].items.is_empty()
            ),
            (2, &vec!["5.02".into(), "8.01".into()], true)
        );
    }

    #[test]
    fn material_text_candidate_matches_6k_and_material_8k_items() {
        let f = |form: &str, items: Vec<&str>| SecFiling {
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
        for form in ["6-K", "6-K/A", "424B5", "424B4"] {
            assert!(is_material_text_candidate(&f(form, vec![])));
        }
        for item in ["2.02", "8.01", "1.01", "2.03", "3.02"] {
            assert!(is_material_text_candidate(&f("8-K", vec![item])));
        }
        assert!(is_material_text_candidate(&f("8-K", vec!["7.01", "9.01"])));
        assert!(!is_material_text_candidate(&f("8-K", vec!["5.07"])));
        assert!(!is_material_text_candidate(&f("10-Q", vec![])));

        for form in ["10-K", "10-K/A", "S-1", "20-F", "F-1"] {
            assert!(is_business_summary_candidate(&f(form, vec![])));
        }
        assert!(!is_business_summary_candidate(&f("10-Q", vec![])));
        assert!(!is_business_summary_candidate(&f("8-K", vec!["1.01"])));

        let ten_k = f("10-K", vec![]);
        let ten_k_entries = vec![
            SecIndexDocEntry {
                description: Some("10-K Annual Report".into()),
                filename: "acme-10k.htm".into(),
                url: "https://www.sec.gov/Archives/edgar/data/1/10/acme-10k.htm".into(),
                doc_type: "10-K".into(),
                size_bytes: Some(12_000_000),
            },
            SecIndexDocEntry {
                description: Some("Exhibit 99.1".into()),
                filename: "ex99-1.htm".into(),
                url: "https://www.sec.gov/Archives/edgar/data/1/10/ex99-1.htm".into(),
                doc_type: "EX-99.1".into(),
                size_bytes: Some(50_000),
            },
        ];
        let targets = select_target_documents(
            &ten_k_entries,
            &ten_k,
            "https://www.sec.gov/Archives/edgar/data/1/10",
        );
        assert_eq!(
            (
                targets.len(),
                targets[0].doc_role.as_str(),
                targets[0].filename.as_str()
            ),
            (1, "business_summary", "acme-10k.htm")
        );
    }

    #[test]
    fn unwrap_ixbrl_and_parse_index_html_selects_primary_and_ex99_only() {
        assert_eq!(
            unwrap_ixbrl_url("/ix?doc=/Archives/edgar/data/1607678/000156459026004999/vktx-8k.htm"),
            "https://www.sec.gov/Archives/edgar/data/1607678/000156459026004999/vktx-8k.htm"
        );
        let index_html = r#"<table class="tableFile"><tr><th>Seq</th><th>Description</th><th>Document</th><th>Type</th><th>Size</th></tr>
          <tr><td>1</td><td>8-K</td><td><a href="/ix?doc=/Archives/edgar/data/1607678/000156459026004999/vktx-8k.htm">vktx-8k.htm</a></td><td>8-K</td><td>45,120</td></tr>
          <tr><td>2</td><td>Press Release</td><td><a href="/Archives/edgar/data/1607678/000156459026004999/ex99-1.htm">ex99-1.htm</a></td><td>EX-99.1</td><td>28,400</td></tr>
          <tr><td>3</td><td>Investor Deck</td><td><a href="/Archives/edgar/data/1607678/000156459026004999/ex99-2.htm">ex99-2.htm</a></td><td>EX-99.2</td><td>91,000</td></tr>
          <tr><td>4</td><td>Slide PDF</td><td><a href="/Archives/edgar/data/1607678/000156459026004999/deck.pdf">deck.pdf</a></td><td>EX-99.3</td><td>2,100,000</td></tr>
          <tr><td>5</td><td>Giant Exhibit</td><td><a href="/Archives/edgar/data/1607678/000156459026004999/huge.htm">huge.htm</a></td><td>EX-99.4</td><td>9,500,000</td></tr></table>"#;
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
        let t = select_target_documents(&entries, &filing, base_url);
        assert_eq!(t.len(), 3);
        assert_eq!(
            (t[0].doc_role.as_str(), t[0].url.as_str()),
            ("primary", format!("{base_url}/vktx-8k.htm").as_str())
        );
        assert_eq!(
            (
                t[1].doc_role.as_str(),
                t[1].doc_type.as_str(),
                t[2].doc_role.as_str(),
                t[2].doc_type.as_str()
            ),
            ("ex99_1", "EX-99.1", "ex99_2", "EX-99.2")
        );
    }

    #[test]
    fn validate_sec_url_restricts_to_https_sec_gov_hosts() {
        for ok in [
            "https://www.sec.gov/Archives/edgar/data/1/a.htm",
            "https://data.sec.gov/submissions/CIK0001234567.json",
            "https://sec.gov/files/company_tickers.json",
        ] {
            assert!(validate_sec_url(ok).is_ok());
        }
        for bad in [
            "http://www.sec.gov/Archives/edgar/data/1/a.htm",
            "https://evil.com/sec.gov",
            "https://sec.gov.evil.com/test",
        ] {
            assert!(validate_sec_url(bad).is_err());
        }
    }

    #[test]
    fn single_ex99_2_is_not_duplicated_as_ex99_1() {
        let base_url = "https://www.sec.gov/Archives/edgar/data/1607678/000156459026005000";
        let index_html = r#"<table class="tableFile"><tr><th>Seq</th><th>Description</th><th>Document</th><th>Type</th><th>Size</th></tr>
          <tr><td>1</td><td>8-K</td><td><a href="/Archives/edgar/data/1607678/000156459026005000/main-8k.htm">main-8k.htm</a></td><td>8-K</td><td>12,000</td></tr>
          <tr><td>2</td><td>Investor Slides</td><td><a href="/Archives/edgar/data/1607678/000156459026005000/ex99-2.htm">ex99-2.htm</a></td><td>EX-99.2</td><td>85,000</td></tr></table>"#;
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
        let t = select_target_documents(
            &parse_filing_index_html(index_html, base_url),
            &filing,
            base_url,
        );
        assert_eq!(
            (t.len(), t[0].doc_role.as_str(), t[1].doc_role.as_str()),
            (2, "primary", "ex99_2")
        );
        assert!(!t.iter().any(|x| x.doc_role == "ex99_1"));
    }
}
