//! Free SEC EDGAR Form 13F-HR + OpenFIGI CUSIP-to-ticker provider.
//!
//! Shares `SecEdgarProvider`'s `reqwest::Client` and 200ms SEC rate limiter so
//! combined filings, XBRL, and 13F traffic stays safely under SEC's 10 req/s cap.
//! All XML/JSON parsing lives in pure helpers tested offline.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, Utc};
use quick_xml::Reader;
use quick_xml::events::Event;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::app::research_providers::SecEdgarProvider;
use crate::app::research_providers::sec_filings_alpha::parse_submissions_alpha_filings;
use crate::domain::discovery::Discovery13dgFiling;
use crate::domain::funds::{
    AmendmentType, CusipTickerMapping, FundSearchHit, PutCall, TrackedFund, normalize_cusip,
};
use crate::domain::research::normalize_sec_cik;
use crate::engine::filing_extract::strip_edgar_html_to_text;
use crate::research_data::{
    BoxFuture, Fetched13fFiling, Fetched13fHolding, InstitutionalHoldingsProvider,
    ResearchDataError,
};

const SUBMISSIONS_BASE_URL: &str = "https://data.sec.gov/submissions";
const SUBMISSIONS_URL_PREFIX: &str = "https://data.sec.gov/submissions/CIK";
const ARCHIVES_DATA_URL_PREFIX: &str = "https://www.sec.gov/Archives/edgar/data";
const EFTS_SEARCH_URL: &str = "https://efts.sec.gov/LATEST/search-index";
const OPENFIGI_MAPPING_URL: &str = "https://api.openfigi.com/v3/mapping";

const MAX_SUBMISSION_HISTORY_FILES: usize = 6;
const OPENFIGI_BATCH_NO_KEY: usize = 10;
const OPENFIGI_BATCH_WITH_KEY: usize = 100;
const OPENFIGI_MAX_PER_CALL_NO_KEY: usize = 50;
const OPENFIGI_MAX_PER_CALL_WITH_KEY: usize = 500;
const OPENFIGI_INTERVAL_NO_KEY: Duration = Duration::from_millis(2500);
const OPENFIGI_INTERVAL_WITH_KEY: Duration = Duration::from_millis(300);

/// SEC switched Form 13F `value` from thousands of USD to exact USD on Jan 3, 2023.
fn exact_usd_cutoff_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2023, 1, 3).expect("valid static date")
}

/// Free SEC EDGAR 13F-HR + OpenFIGI implementation of [`InstitutionalHoldingsProvider`].
pub struct Sec13fProvider {
    sec: Arc<SecEdgarProvider>,
    openfigi_last_request: Mutex<Option<Instant>>,
}

impl Sec13fProvider {
    pub fn new(sec: Arc<SecEdgarProvider>) -> Self {
        Self {
            sec,
            openfigi_last_request: Mutex::new(None),
        }
    }

    async fn wait_openfigi_rate_limit(&self, has_key: bool) {
        let interval = if has_key {
            OPENFIGI_INTERVAL_WITH_KEY
        } else {
            OPENFIGI_INTERVAL_NO_KEY
        };
        let mut last = self.openfigi_last_request.lock().await;
        if let Some(prev) = *last {
            let elapsed = prev.elapsed();
            if elapsed < interval {
                tokio::time::sleep(interval - elapsed).await;
            }
        }
        *last = Some(Instant::now());
    }

    async fn fetch_13f_filings_inner(
        &self,
        cik: &str,
        max_quarters: usize,
        known_accessions: &HashSet<String>,
        user_agent: &str,
    ) -> Result<Vec<Fetched13fFiling>, ResearchDataError> {
        let cik10 = normalize_sec_cik(cik).map_err(|reason| ResearchDataError::FetchFailed {
            provider: "sec_13f".into(),
            reason,
        })?;
        let target_quarters = max_quarters.max(1);
        let submissions_url = format!("{SUBMISSIONS_URL_PREFIX}{cik10}.json");
        let submissions = self
            .sec
            .fetch_json_conditional(&submissions_url, user_agent)
            .await?;
        let mut all_candidates = submissions
            .pointer("/filings/recent")
            .map(extract_13f_rows)
            .unwrap_or_default();

        // Paginate older `/filings/files` pages when prolific Form 4/13D filers have fewer
        // than `target_quarters` distinct 13F periods inside `/filings/recent`.
        let distinct_recent: BTreeSet<NaiveDate> =
            all_candidates.iter().map(|c| c.period_of_report).collect();
        if distinct_recent.len() < target_quarters
            && let Some(files) = submissions
                .pointer("/filings/files")
                .and_then(Value::as_array)
        {
            let mut periods_found = distinct_recent;
            for file_entry in files.iter().take(MAX_SUBMISSION_HISTORY_FILES) {
                if periods_found.len() >= target_quarters {
                    break;
                }
                let Some(name) = file_entry
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.contains('/') && !s.contains(".."))
                else {
                    continue;
                };
                let page_url = format!("{SUBMISSIONS_BASE_URL}/{name}");
                match self.sec.fetch_json(&page_url, user_agent).await {
                    Ok(page_json) => {
                        let page_rows = extract_13f_rows(&page_json);
                        for r in &page_rows {
                            periods_found.insert(r.period_of_report);
                        }
                        all_candidates.extend(page_rows);
                    }
                    Err(ResearchDataError::NotFound { .. }) => continue,
                    Err(err) => return Err(err),
                }
            }
        }

        let candidates = select_latest_quarter_candidates(all_candidates, target_quarters);
        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        let cik_unpadded = cik10.trim_start_matches('0');
        let mut results = Vec::with_capacity(candidates.len());

        for cand in candidates {
            if known_accessions.contains(&cand.accession_number) {
                continue;
            }
            let acc_nodash = cand.accession_number.replace('-', "");
            let base_dir = format!("{ARCHIVES_DATA_URL_PREFIX}/{cik_unpadded}/{acc_nodash}");
            let index_url = format!("{base_dir}/index.json");
            let index_json = match self.sec.fetch_json(&index_url, user_agent).await {
                Ok(v) => v,
                Err(ResearchDataError::NotFound { .. }) => continue,
                Err(err) => return Err(err),
            };

            let (primary_xml_name, infotable_xml_name) =
                find_13f_xml_files(&index_json, cand.primary_document.as_deref());

            let Some(infotable_name) = infotable_xml_name else {
                // Confidential-treatment-only or notice-only 13F with no infotable.
                continue;
            };

            let primary_meta = if let Some(primary_name) = primary_xml_name {
                let url = format!("{base_dir}/{primary_name}");
                match self
                    .sec
                    .fetch_text(&url, user_agent, "application/xml, text/xml, */*")
                    .await
                {
                    Ok(xml) => match parse_primary_doc_xml(&xml) {
                        Ok(meta) => Some(meta),
                        Err(err) if cand.is_amendment => return Err(err),
                        Err(_) => None,
                    },
                    Err(ResearchDataError::NotFound { .. }) if !cand.is_amendment => None,
                    Err(err) => return Err(err),
                }
            } else {
                None
            };

            let infotable_url = format!("{base_dir}/{infotable_name}");
            let infotable_xml = self
                .sec
                .fetch_text(&infotable_url, user_agent, "application/xml, text/xml, */*")
                .await?;

            let period_of_report = primary_meta
                .as_ref()
                .and_then(|m| m.period_of_report)
                .unwrap_or(cand.period_of_report);
            let is_amendment = primary_meta
                .as_ref()
                .and_then(|m| m.is_amendment)
                .unwrap_or(cand.is_amendment);
            let amendment_type = if is_amendment {
                primary_meta
                    .as_ref()
                    .and_then(|m| m.amendment_type)
                    .or(Some(AmendmentType::Restatement))
            } else {
                None
            };

            let holdings = parse_infotable_xml(&infotable_xml, cand.filing_date)?;

            results.push(Fetched13fFiling {
                accession_number: cand.accession_number,
                period_of_report,
                filing_date: cand.filing_date,
                is_amendment,
                amendment_type,
                holdings,
            });
        }

        Ok(results)
    }

    async fn resolve_cusips_inner(
        &self,
        cusips: &[String],
        openfigi_api_key: Option<&str>,
    ) -> Result<Vec<CusipTickerMapping>, ResearchDataError> {
        let mut deduped = Vec::new();
        let mut seen = HashSet::new();
        for raw in cusips {
            if let Ok(norm) = normalize_cusip(raw)
                && seen.insert(norm.clone())
            {
                deduped.push(norm);
            }
        }
        if deduped.is_empty() {
            return Ok(Vec::new());
        }

        let api_key = openfigi_api_key.map(str::trim).filter(|k| !k.is_empty());
        let api_key_header = match api_key {
            Some(key) => Some(HeaderValue::from_str(key).map_err(|e| {
                ResearchDataError::NotConfigured(format!("invalid OpenFIGI API key header: {e}"))
            })?),
            None => None,
        };
        let has_key = api_key_header.is_some();
        let batch_size = if has_key {
            OPENFIGI_BATCH_WITH_KEY
        } else {
            OPENFIGI_BATCH_NO_KEY
        };
        let max_total = if has_key {
            OPENFIGI_MAX_PER_CALL_WITH_KEY
        } else {
            OPENFIGI_MAX_PER_CALL_NO_KEY
        };
        if deduped.len() > max_total {
            deduped.truncate(max_total);
        }

        let mut resolved = Vec::with_capacity(deduped.len());
        let now = Utc::now();

        for chunk in deduped.chunks(batch_size) {
            let payload: Vec<Value> = chunk
                .iter()
                .map(|cusip| {
                    json!({
                        "idType": "ID_CUSIP",
                        "idValue": cusip,
                        "marketSecDes": "Equity"
                    })
                })
                .collect();

            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
            if let Some(ref hv) = api_key_header {
                headers.insert("X-OPENFIGI-APIKEY", hv.clone());
            }

            let mut attempt = 0_u8;
            let body: Value = loop {
                self.wait_openfigi_rate_limit(has_key).await;
                let resp = match self
                    .sec
                    .http_client()
                    .post(OPENFIGI_MAPPING_URL)
                    .headers(headers.clone())
                    .json(&payload)
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        if !resolved.is_empty() {
                            return Ok(resolved);
                        }
                        return Err(ResearchDataError::FetchFailed {
                            provider: "openfigi".into(),
                            reason: format!("OpenFIGI HTTP request failed: {e}"),
                        });
                    }
                };

                if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                    if attempt == 0 {
                        attempt += 1;
                        let retry_secs = resp
                            .headers()
                            .get("retry-after")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|s| s.trim().parse::<u64>().ok())
                            .unwrap_or(3)
                            .clamp(1, 10);
                        tokio::time::sleep(Duration::from_secs(retry_secs)).await;
                        continue;
                    }
                    if !resolved.is_empty() {
                        return Ok(resolved);
                    }
                    return Err(ResearchDataError::FetchFailed {
                        provider: "openfigi".into(),
                        reason: "OpenFIGI rate limit exceeded (HTTP 429)".into(),
                    });
                }

                if !resp.status().is_success() {
                    if !resolved.is_empty() {
                        return Ok(resolved);
                    }
                    return Err(ResearchDataError::FetchFailed {
                        provider: "openfigi".into(),
                        reason: format!("OpenFIGI returned HTTP {}", resp.status().as_u16()),
                    });
                }

                break match resp.json::<Value>().await {
                    Ok(v) => v,
                    Err(e) => {
                        if !resolved.is_empty() {
                            return Ok(resolved);
                        }
                        return Err(ResearchDataError::FetchFailed {
                            provider: "openfigi".into(),
                            reason: format!("failed to decode OpenFIGI response: {e}"),
                        });
                    }
                };
            };

            match parse_openfigi_response(chunk, &body, now) {
                Ok(batch) => resolved.extend(batch),
                Err(_) if !resolved.is_empty() => return Ok(resolved),
                Err(err) => return Err(err),
            }
        }

        Ok(resolved)
    }

    async fn search_managers_inner(
        &self,
        query: &str,
        user_agent: &str,
    ) -> Result<Vec<FundSearchHit>, ResearchDataError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        // Direct CIK lookup if query is all digits (optionally prefixed with "CIK", case-insensitive).
        let digits_candidate = if trimmed
            .get(..3)
            .is_some_and(|p| p.eq_ignore_ascii_case("cik"))
        {
            trimmed[3..].trim()
        } else {
            trimmed
        };
        if !digits_candidate.is_empty() && digits_candidate.chars().all(|c| c.is_ascii_digit()) {
            let cik10 = normalize_sec_cik(digits_candidate).map_err(|reason| {
                ResearchDataError::FetchFailed {
                    provider: "sec_13f".into(),
                    reason,
                }
            })?;
            let url = format!("{SUBMISSIONS_URL_PREFIX}{cik10}.json");
            let json = match self.sec.fetch_json(&url, user_agent).await {
                Ok(v) => v,
                Err(ResearchDataError::NotFound { .. }) => return Ok(Vec::new()),
                Err(err) => return Err(err),
            };
            let name = json
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Unknown Manager")
                .to_string();
            return Ok(vec![FundSearchHit { cik: cik10, name }]);
        }

        let encoded = url_encode_query(trimmed);
        let url = format!("{EFTS_SEARCH_URL}?entityName={encoded}&forms=13F-HR");
        let json = self.sec.fetch_json(&url, user_agent).await?;
        Ok(parse_efts_manager_hits(&json, 20))
    }

    async fn fetch_fund_beneficial_ownership_filings_inner(
        &self,
        fund: &TrackedFund,
        since: NaiveDate,
        known_accessions: &HashSet<String>,
        user_agent: &str,
    ) -> Result<Vec<Discovery13dgFiling>, ResearchDataError> {
        let cik10 =
            normalize_sec_cik(&fund.cik).map_err(|reason| ResearchDataError::FetchFailed {
                provider: "sec_13f".into(),
                reason,
            })?;
        let submissions_url = format!("{SUBMISSIONS_URL_PREFIX}{cik10}.json");
        let submissions = self
            .sec
            .fetch_json_conditional(&submissions_url, user_agent)
            .await?;
        let alpha = parse_submissions_alpha_filings(&cik10, &submissions)?;

        let mut candidates: Vec<_> = alpha
            .beneficial_ownership_filings
            .into_iter()
            .filter(|f| f.filing_date >= since && !known_accessions.contains(&f.accession_number))
            .collect();
        candidates.sort_by_key(|a| std::cmp::Reverse(a.filing_date));
        candidates.truncate(8);

        let mut out = Vec::with_capacity(candidates.len());
        let now = Utc::now();
        for f in candidates {
            let mut subject_company = f.description.clone().unwrap_or_default();
            let mut subject_cik = None;
            let mut cusip = None;
            let mut ownership_pct = None;

            if let Ok(raw) = self
                .sec
                .fetch_text(
                    &f.sec_url,
                    user_agent,
                    "text/html, text/plain, application/xml, */*",
                )
                .await
            {
                let xml_meta = extract_13dg_xml_issuer_fields(&raw);
                let plain = strip_edgar_html_to_text(&raw, 40_000);
                let parsed = parse_13dg_document_summary(&plain);
                if let Some(name) = xml_meta.subject_company.or(parsed.subject_company) {
                    subject_company = name;
                }
                subject_cik = xml_meta
                    .subject_cik
                    .or(parsed.subject_cik)
                    .filter(|c| c != &cik10);
                cusip = xml_meta.cusip.or(parsed.cusip);
                ownership_pct = parsed.ownership_pct;
            }

            if subject_company.trim().is_empty() {
                subject_company = format!("Issuer ({})", f.form_type);
            }
            let is_activist = f.form_type.to_ascii_uppercase().contains("13D");
            out.push(Discovery13dgFiling {
                accession_number: f.accession_number,
                fund_id: fund.id,
                fund_short_name: fund.short_name.clone(),
                form_type: f.form_type,
                filing_date: f.filing_date,
                subject_company,
                subject_cik,
                cusip,
                ticker: None,
                ownership_pct,
                is_activist,
                sec_url: f.sec_url,
                fetched_at: now,
            });
        }
        Ok(out)
    }
}

impl InstitutionalHoldingsProvider for Sec13fProvider {
    fn provider_key(&self) -> &'static str {
        "sec_edgar_13f"
    }

    fn fetch_13f_filings<'a>(
        &'a self,
        cik: &'a str,
        max_quarters: usize,
        known_accessions: &'a HashSet<String>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Fetched13fFiling>, ResearchDataError>> {
        Box::pin(async move {
            self.fetch_13f_filings_inner(cik, max_quarters, known_accessions, user_agent)
                .await
        })
    }

    fn resolve_cusips<'a>(
        &'a self,
        cusips: &'a [String],
        openfigi_api_key: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<CusipTickerMapping>, ResearchDataError>> {
        Box::pin(async move { self.resolve_cusips_inner(cusips, openfigi_api_key).await })
    }

    fn search_managers<'a>(
        &'a self,
        query: &'a str,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<FundSearchHit>, ResearchDataError>> {
        Box::pin(async move { self.search_managers_inner(query, user_agent).await })
    }

    fn fetch_fund_beneficial_ownership_filings<'a>(
        &'a self,
        fund: &'a TrackedFund,
        since: NaiveDate,
        known_accessions: &'a HashSet<String>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Discovery13dgFiling>, ResearchDataError>> {
        Box::pin(async move {
            self.fetch_fund_beneficial_ownership_filings_inner(
                fund,
                since,
                known_accessions,
                user_agent,
            )
            .await
        })
    }
}

// ---- Pure Parsers (Offline Unit-Tested) ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Filing13fCandidate {
    pub accession_number: String,
    pub period_of_report: NaiveDate,
    pub filing_date: NaiveDate,
    pub is_amendment: bool,
    pub primary_document: Option<String>,
}

/// Extract recent `13F-HR` and `13F-HR/A` filing candidates from SEC's `CIK*.json`,
/// preserving all filings (including amendments) for the latest `max_quarters` periods.
#[cfg(test)]
pub(crate) fn extract_13f_candidates(
    submissions: &Value,
    max_quarters: usize,
) -> Vec<Filing13fCandidate> {
    let all = submissions
        .pointer("/filings/recent")
        .map(extract_13f_rows)
        .unwrap_or_default();
    select_latest_quarter_candidates(all, max_quarters)
}

fn extract_13f_rows(node: &Value) -> Vec<Filing13fCandidate> {
    let Some(forms) = node.get("form").and_then(Value::as_array) else {
        return Vec::new();
    };
    let accessions = node.get("accessionNumber").and_then(Value::as_array);
    let filing_dates = node.get("filingDate").and_then(Value::as_array);
    let report_dates = node.get("reportDate").and_then(Value::as_array);
    let primary_docs = node.get("primaryDocument").and_then(Value::as_array);

    let mut all = Vec::new();
    for (idx, form_val) in forms.iter().enumerate() {
        let Some(form) = form_val.as_str().map(str::trim) else {
            continue;
        };
        let is_amendment = match form {
            "13F-HR" => false,
            "13F-HR/A" => true,
            _ => continue,
        };
        let Some(accession_number) = accessions
            .and_then(|a| a.get(idx))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(filing_date) = filing_dates
            .and_then(|a| a.get(idx))
            .and_then(Value::as_str)
            .and_then(parse_sec_date)
        else {
            continue;
        };
        let period_of_report = report_dates
            .and_then(|a| a.get(idx))
            .and_then(Value::as_str)
            .and_then(parse_sec_date)
            .unwrap_or(filing_date);
        let primary_document = primary_docs
            .and_then(|a| a.get(idx))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        all.push(Filing13fCandidate {
            accession_number: accession_number.to_string(),
            period_of_report,
            filing_date,
            is_amendment,
            primary_document,
        });
    }
    all
}

fn select_latest_quarter_candidates(
    all: Vec<Filing13fCandidate>,
    max_quarters: usize,
) -> Vec<Filing13fCandidate> {
    let mut periods: BTreeSet<NaiveDate> = all.iter().map(|c| c.period_of_report).collect();
    while periods.len() > max_quarters {
        if let Some(oldest) = periods.iter().next().copied() {
            periods.remove(&oldest);
        } else {
            break;
        }
    }

    let mut seen_acc = HashSet::new();
    all.into_iter()
        .filter(|c| {
            periods.contains(&c.period_of_report) && seen_acc.insert(c.accession_number.clone())
        })
        .collect()
}

/// Locate `(primary_doc_xml, infotable_xml)` filenames from a filing's `index.json`.
pub(crate) fn find_13f_xml_files(
    index_json: &Value,
    primary_doc_hint: Option<&str>,
) -> (Option<String>, Option<String>) {
    let Some(items) = index_json
        .pointer("/directory/item")
        .and_then(Value::as_array)
    else {
        return (None, None);
    };

    // SEC `primaryDocument` often includes an XSLT folder prefix like `xslForm13F_X02/primary_doc.xml`.
    let hint_basename = primary_doc_hint
        .and_then(|p| p.rsplit('/').next())
        .map(str::to_ascii_lowercase);

    let mut xml_files: Vec<(String, u64)> = Vec::new();
    for item in items {
        let Some(name) = item.get("name").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".xml") {
            continue;
        }
        let size = item
            .get("size")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
            })
            .unwrap_or(0);
        xml_files.push((name.to_string(), size));
    }

    let primary = xml_files
        .iter()
        .find(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            hint_basename.as_deref() == Some(lower.as_str()) || lower == "primary_doc.xml"
        })
        .or_else(|| {
            xml_files
                .iter()
                .find(|(name, _)| name.to_ascii_lowercase().contains("primary"))
        })
        .map(|(name, _)| name.clone());

    let candidates: Vec<(String, u64)> = xml_files
        .into_iter()
        .filter(|(name, _)| {
            if primary.as_deref() == Some(name.as_str()) {
                return false;
            }
            let lower = name.to_ascii_lowercase();
            !(lower == "filingsummary.xml"
                || lower.starts_with("index")
                || (lower.starts_with('r')
                    && lower
                        .strip_suffix(".xml")
                        .and_then(|s| s.get(1..))
                        .is_some_and(|rest| {
                            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
                        })))
        })
        .collect();

    let infotable = candidates
        .iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            lower.contains("infotable")
                || lower.contains("info_table")
                || lower.contains("form13f")
                || lower.contains("13f")
                || lower.contains("holding")
                || lower.contains("table")
        })
        .max_by_key(|(_, size)| *size)
        .or_else(|| candidates.iter().max_by_key(|(_, size)| *size))
        .map(|(name, _)| name.clone());

    (primary, infotable)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PrimaryDocMeta {
    pub period_of_report: Option<NaiveDate>,
    pub is_amendment: Option<bool>,
    pub amendment_type: Option<AmendmentType>,
}

/// Parse `primary_doc.xml` metadata (period of report + amendment classification).
pub(crate) fn parse_primary_doc_xml(xml: &str) -> Result<PrimaryDocMeta, ResearchDataError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut meta = PrimaryDocMeta::default();
    let mut current_tag = String::new();
    let mut text_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                current_tag = local_tag_name(e.name().as_ref());
                text_buf.clear();
            }
            Ok(Event::End(_)) => {
                let val = text_buf.trim();
                if !val.is_empty() {
                    match current_tag.as_str() {
                        "periodofreport" => {
                            if let Some(d) = parse_sec_date(val) {
                                meta.period_of_report = Some(d);
                            }
                        }
                        "reportcalendarorquarter" => {
                            if meta.period_of_report.is_none()
                                && let Some(d) = parse_sec_date(val)
                            {
                                meta.period_of_report = Some(d);
                            }
                        }
                        "isamendment" => {
                            meta.is_amendment = match val.to_ascii_lowercase().as_str() {
                                "true" | "1" | "y" | "yes" => Some(true),
                                "false" | "0" | "n" | "no" => Some(false),
                                _ => meta.is_amendment,
                            };
                        }
                        "amendmenttype" => {
                            if let Ok(parsed) = val.parse::<AmendmentType>() {
                                meta.amendment_type = Some(parsed);
                            }
                        }
                        _ => {}
                    }
                }
                current_tag.clear();
                text_buf.clear();
            }
            Ok(Event::Text(e)) if !current_tag.is_empty() => {
                let text = e.unescape().map_err(|err| ResearchDataError::FetchFailed {
                    provider: "sec_13f".into(),
                    reason: format!("malformed XML text in primary_doc.xml: {err}"),
                })?;
                text_buf.push_str(&text);
            }
            Ok(Event::CData(e)) if !current_tag.is_empty() => {
                let text = std::str::from_utf8(e.as_ref()).map_err(|err| {
                    ResearchDataError::FetchFailed {
                        provider: "sec_13f".into(),
                        reason: format!("invalid UTF-8 CDATA in primary_doc.xml: {err}"),
                    }
                })?;
                text_buf.push_str(text);
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ResearchDataError::FetchFailed {
                    provider: "sec_13f".into(),
                    reason: format!("failed to parse primary_doc.xml: {err}"),
                });
            }
            _ => {}
        }
    }

    Ok(meta)
}

/// Parse a SEC Form 13F `infotable.xml`, normalizing pre-2023 thousands vs post-2023 exact USD,
/// skipping `PRN` convertible-debt principal rows, and aggregating duplicate `(cusip, put_call)` lines.
pub(crate) fn parse_infotable_xml(
    xml: &str,
    filing_date: NaiveDate,
) -> Result<Vec<Fetched13fHolding>, ResearchDataError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let value_multiplier = if filing_date < exact_usd_cutoff_date() {
        Decimal::from(1_000)
    } else {
        Decimal::ONE
    };

    #[derive(Default)]
    struct RowBuf {
        issuer_name: String,
        title_of_class: String,
        cusip: String,
        value: String,
        shares: String,
        shrs_or_prn_type: String,
        put_call: String,
    }

    let mut in_row = false;
    let mut row = RowBuf::default();
    let mut current_tag = String::new();
    let mut aggregated: BTreeMap<(String, PutCall), Fetched13fHolding> = BTreeMap::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = local_tag_name(e.name().as_ref());
                if tag == "infotable" {
                    in_row = true;
                    row = RowBuf::default();
                    current_tag.clear();
                } else if in_row {
                    current_tag = tag;
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_tag_name(e.name().as_ref());
                if tag == "infotable" && in_row {
                    in_row = false;
                    current_tag.clear();
                    let put_call = row.put_call.parse::<PutCall>().unwrap_or(PutCall::Equity);
                    // Skip convertible-note/debt principal rows (`PRN`) so bond face dollars are
                    // never summed into equity share counts or `% of shares outstanding`.
                    if put_call == PutCall::Equity
                        && row.shrs_or_prn_type.trim().eq_ignore_ascii_case("prn")
                    {
                        continue;
                    }
                    if let Ok(cusip) = normalize_cusip(&row.cusip) {
                        let shares = parse_decimal_field(&row.shares).unwrap_or(Decimal::ZERO);
                        let raw_val = parse_decimal_field(&row.value).unwrap_or(Decimal::ZERO);
                        let value_usd = raw_val * value_multiplier;
                        if shares > Decimal::ZERO || value_usd > Decimal::ZERO {
                            let issuer_name = row.issuer_name.trim().to_string();
                            let title_of_class = row.title_of_class.trim().to_string();

                            aggregated
                                .entry((cusip.clone(), put_call))
                                .and_modify(|existing| {
                                    existing.shares += shares;
                                    existing.value_usd += value_usd;
                                    if existing.issuer_name.is_empty() && !issuer_name.is_empty() {
                                        existing.issuer_name = issuer_name.clone();
                                    }
                                    if existing.title_of_class.is_empty()
                                        && !title_of_class.is_empty()
                                    {
                                        existing.title_of_class = title_of_class.clone();
                                    }
                                })
                                .or_insert(Fetched13fHolding {
                                    cusip,
                                    put_call,
                                    issuer_name,
                                    title_of_class,
                                    shares,
                                    value_usd,
                                });
                        }
                    }
                } else if in_row {
                    current_tag.clear();
                }
            }
            Ok(Event::Text(e)) if in_row => {
                let text = e.unescape().map_err(|err| ResearchDataError::FetchFailed {
                    provider: "sec_13f".into(),
                    reason: format!("malformed XML text in infotable.xml: {err}"),
                })?;
                match current_tag.as_str() {
                    "nameofissuer" => row.issuer_name.push_str(&text),
                    "titleofclass" => row.title_of_class.push_str(&text),
                    "cusip" => row.cusip.push_str(&text),
                    "value" => row.value.push_str(&text),
                    "sshprnamt" => row.shares.push_str(&text),
                    "sshprnamttype" => row.shrs_or_prn_type.push_str(&text),
                    "putcall" => row.put_call.push_str(&text),
                    _ => {}
                }
            }
            Ok(Event::CData(e)) if in_row => {
                let text = std::str::from_utf8(e.as_ref()).map_err(|err| {
                    ResearchDataError::FetchFailed {
                        provider: "sec_13f".into(),
                        reason: format!("invalid UTF-8 CDATA in infotable.xml: {err}"),
                    }
                })?;
                match current_tag.as_str() {
                    "nameofissuer" => row.issuer_name.push_str(text),
                    "titleofclass" => row.title_of_class.push_str(text),
                    "cusip" => row.cusip.push_str(text),
                    "value" => row.value.push_str(text),
                    "sshprnamt" => row.shares.push_str(text),
                    "sshprnamttype" => row.shrs_or_prn_type.push_str(text),
                    "putcall" => row.put_call.push_str(text),
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ResearchDataError::FetchFailed {
                    provider: "sec_13f".into(),
                    reason: format!("failed to parse infotable.xml: {err}"),
                });
            }
            _ => {}
        }
    }

    Ok(aggregated.into_values().collect())
}

/// Parse OpenFIGI `/v3/mapping` array response paired 1-to-1 with input `cusips`.
pub(crate) fn parse_openfigi_response(
    cusips: &[String],
    body: &Value,
    now: chrono::DateTime<Utc>,
) -> Result<Vec<CusipTickerMapping>, ResearchDataError> {
    let Some(items) = body.as_array() else {
        return Err(ResearchDataError::FetchFailed {
            provider: "openfigi".into(),
            reason: "unexpected non-array OpenFIGI mapping response".into(),
        });
    };
    if items.len() != cusips.len() {
        return Err(ResearchDataError::FetchFailed {
            provider: "openfigi".into(),
            reason: format!(
                "OpenFIGI response length mismatch: expected {}, got {}",
                cusips.len(),
                items.len()
            ),
        });
    }

    let mut out = Vec::with_capacity(cusips.len());
    for (cusip, entry) in cusips.iter().zip(items.iter()) {
        let best = entry
            .get("data")
            .and_then(Value::as_array)
            .and_then(|arr| pick_best_openfigi_entry(arr));

        if let Some(hit) = best {
            let ticker = hit
                .get("ticker")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_uppercase());
            let exchange = hit
                .get("exchCode")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let figi = hit
                .get("figi")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let name = hit
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);

            out.push(CusipTickerMapping {
                cusip: cusip.clone(),
                ticker,
                exchange,
                figi,
                name,
                source: "openfigi".into(),
                updated_at: now,
            });
        } else if entry.get("error").is_none()
            && (entry.get("warning").is_some() || entry.get("data").is_some())
        {
            // Explicit OpenFIGI "no match" (warning / empty data): cache miss to avoid repeated lookups.
            out.push(CusipTickerMapping {
                cusip: cusip.clone(),
                ticker: None,
                exchange: None,
                figi: None,
                name: None,
                source: "openfigi".into(),
                updated_at: now,
            });
        }
    }
    Ok(out)
}

fn is_us_openfigi_exchange(exch: &str) -> bool {
    matches!(
        exch,
        "US" | "UW" | "UN" | "UA" | "UR" | "UQ" | "UP" | "UF" | "UV" | "UD"
    )
}

fn is_excluded_security_type(sec_type: &str) -> bool {
    let lower = sec_type.to_ascii_lowercase();
    lower.contains("option")
        || lower.contains("warrant")
        || lower.contains("wrt")
        || lower.contains("right")
        || lower.contains("pref")
        || lower.contains("pfd")
        || lower.contains("bond")
        || lower.contains("note")
}

fn pick_best_openfigi_entry(entries: &[Value]) -> Option<&Value> {
    entries
        .iter()
        .filter(|e| {
            // OpenFIGI responses return `marketSector` (accept `marketSecDes` only as fallback).
            let sector = e
                .get("marketSector")
                .or_else(|| e.get("marketSecDes"))
                .and_then(Value::as_str);
            if sector != Some("Equity") {
                return false;
            }
            let Some(exch) = e.get("exchCode").and_then(Value::as_str).map(str::trim) else {
                return false;
            };
            if !is_us_openfigi_exchange(exch) {
                return false;
            }
            if let Some(st) = e.get("securityType").and_then(Value::as_str)
                && is_excluded_security_type(st)
            {
                return false;
            }
            e.get("ticker")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|t| !t.is_empty() && !t.contains(' ') && !t.contains('/'))
        })
        .max_by_key(|e| {
            let mut score: i32 = 0;
            match e.get("exchCode").and_then(Value::as_str) {
                Some("US") => score += 50,
                Some("UW" | "UN" | "UA" | "UR" | "UQ" | "UP") => score += 40,
                _ => score += 10,
            }
            match e.get("securityType").and_then(Value::as_str) {
                Some("Common Stock") => score += 25,
                Some("ADR" | "NY Reg Shrs" | "REIT" | "ETP") => score += 20,
                _ => {}
            }
            score
        })
}

/// Parse SEC EFTS `/LATEST/search-index` response into deduplicated 13F manager hits.
pub(crate) fn parse_efts_manager_hits(json: &Value, limit: usize) -> Vec<FundSearchHit> {
    let Some(hits) = json.pointer("/hits/hits").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut results = Vec::new();
    for hit in hits {
        let Some(src) = hit.get("_source") else {
            continue;
        };
        let ciks = src.get("ciks").and_then(Value::as_array);
        let names = src.get("display_names").and_then(Value::as_array);
        let (Some(ciks), Some(names)) = (ciks, names) else {
            continue;
        };
        for (cik_v, name_v) in ciks.iter().zip(names.iter()) {
            let Some(raw_cik) = cik_v.as_str() else {
                continue;
            };
            let Ok(cik10) = normalize_sec_cik(raw_cik) else {
                continue;
            };
            let raw_name = name_v.as_str().unwrap_or("").trim();
            // EFTS display names look like "BAKER BROS. ADVISORS LP (CIK 0001263508)".
            let cleaned_name = raw_name
                .split(" (CIK")
                .next()
                .unwrap_or(raw_name)
                .trim()
                .to_string();
            if cleaned_name.is_empty() {
                continue;
            }
            if !seen.insert(cik10.clone()) {
                continue;
            }
            results.push(FundSearchHit {
                cik: cik10,
                name: cleaned_name,
            });
            if results.len() >= limit {
                return results;
            }
        }
    }
    results
}

fn local_tag_name(raw: &[u8]) -> String {
    let s = std::str::from_utf8(raw).unwrap_or("");
    let local = s.rsplit(':').next().unwrap_or(s);
    local.to_ascii_lowercase()
}

fn parse_sec_date(raw: &str) -> Option<NaiveDate> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(s, "%m-%d-%Y"))
        .ok()
}

fn parse_decimal_field(raw: &str) -> Option<Decimal> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    Decimal::from_str(&cleaned).ok()
}

fn url_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;

    use super::*;

    #[test]
    fn parses_namespaced_infotable_aggregates_duplicates_and_separates_options() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ns1:informationTable xmlns:ns1="http://www.sec.gov/edgar/document/thirteenf/informationtable">
  <ns1:infoTable>
    <ns1:nameOfIssuer>VIKING THERAPEUTICS INC</ns1:nameOfIssuer>
    <ns1:titleOfClass>COM</ns1:titleOfClass>
    <ns1:cusip>92686J106</ns1:cusip>
    <ns1:value>150000000</ns1:value>
    <ns1:shrsOrPrnAmt>
      <ns1:sshPrnamt>3000000</ns1:sshPrnamt>
      <ns1:sshPrnamtType>SH</ns1:sshPrnamtType>
    </ns1:shrsOrPrnAmt>
  </ns1:infoTable>
  <ns1:infoTable>
    <ns1:nameOfIssuer>VIKING THERAPEUTICS INC</ns1:nameOfIssuer>
    <ns1:titleOfClass>COM</ns1:titleOfClass>
    <ns1:cusip>92686j-106</ns1:cusip>
    <ns1:value>50,000,000</ns1:value>
    <ns1:shrsOrPrnAmt>
      <ns1:sshPrnamt>1,000,000</ns1:sshPrnamt>
      <ns1:sshPrnamtType>SH</ns1:sshPrnamtType>
    </ns1:shrsOrPrnAmt>
  </ns1:infoTable>
  <ns1:infoTable>
    <ns1:nameOfIssuer>VIKING THERAPEUTICS INC</ns1:nameOfIssuer>
    <ns1:titleOfClass>COM</ns1:titleOfClass>
    <ns1:cusip>92686J106</ns1:cusip>
    <ns1:value>10000000</ns1:value>
    <ns1:shrsOrPrnAmt>
      <ns1:sshPrnamt>200000</ns1:sshPrnamt>
      <ns1:sshPrnamtType>SH</ns1:sshPrnamtType>
    </ns1:shrsOrPrnAmt>
    <ns1:putCall>Call</ns1:putCall>
  </ns1:infoTable>
</ns1:informationTable>"#;

        let post_2023 = NaiveDate::from_ymd_opt(2026, 2, 14).unwrap();
        let rows = parse_infotable_xml(xml, post_2023).unwrap();
        assert_eq!(rows.len(), 2);

        let eq = rows.iter().find(|r| r.put_call == PutCall::Equity).unwrap();
        assert_eq!(eq.cusip, "92686J106");
        assert_eq!(eq.shares, dec!(4000000));
        assert_eq!(eq.value_usd, dec!(200000000));

        let call = rows.iter().find(|r| r.put_call == PutCall::Call).unwrap();
        assert_eq!(call.shares, dec!(200000));
        assert_eq!(call.value_usd, dec!(10000000));

        // Pre-2023 filing multiplies values reported in thousands by 1000.
        let pre_2023 = NaiveDate::from_ymd_opt(2022, 11, 14).unwrap();
        let pre_rows = parse_infotable_xml(xml, pre_2023).unwrap();
        let pre_eq = pre_rows
            .iter()
            .find(|r| r.put_call == PutCall::Equity)
            .unwrap();
        assert_eq!(pre_eq.value_usd, dec!(200000000000));
    }

    #[test]
    fn parses_primary_doc_amendment_metadata() {
        let xml = r#"<edgarSubmission>
            <headerData>
                <filerInfo>
                    <periodOfReport>09-30-2025</periodOfReport>
                </filerInfo>
            </headerData>
            <formData>
                <coverPage>
                    <reportCalendarOrQuarter>09-30-2025</reportCalendarOrQuarter>
                    <isAmendment>true</isAmendment>
                    <amendmentInfo>
                        <amendmentType>NEW HOLDINGS</amendmentType>
                    </amendmentInfo>
                </coverPage>
            </formData>
        </edgarSubmission>"#;
        let meta = parse_primary_doc_xml(xml).unwrap();
        assert_eq!(
            meta.period_of_report,
            Some(NaiveDate::from_ymd_opt(2025, 9, 30).unwrap())
        );
        assert_eq!(meta.is_amendment, Some(true));
        assert_eq!(meta.amendment_type, Some(AmendmentType::NewHoldings));
    }

    #[test]
    fn extracts_candidates_keeping_amendments_for_latest_quarters() {
        let json = json!({
            "filings": {
                "recent": {
                    "form": ["13F-HR/A", "13F-HR", "13F-HR", "13F-HR", "8-K"],
                    "accessionNumber": ["0001-26-000002", "0001-26-000001", "0001-25-000003", "0001-25-000002", "0001-25-000001"],
                    "filingDate": ["2026-02-20", "2026-02-14", "2025-11-14", "2025-08-14", "2025-08-01"],
                    "reportDate": ["2025-12-31", "2025-12-31", "2025-09-30", "2025-06-30", "2025-08-01"],
                    "primaryDocument": ["xslForm13F_X02/primary_doc.xml", "xslForm13F_X02/primary_doc.xml", "primary_doc.xml", "primary_doc.xml", "doc.htm"]
                }
            }
        });
        let cands = extract_13f_candidates(&json, 2);
        // 2 latest quarters (2025-12-31 with base + amendment, plus 2025-09-30) => 3 filings.
        assert_eq!(cands.len(), 3);
        assert!(cands[0].is_amendment);
        assert!(!cands[1].is_amendment);
        assert_eq!(
            cands[2].period_of_report,
            NaiveDate::from_ymd_opt(2025, 9, 30).unwrap()
        );
    }

    #[test]
    fn locates_primary_and_infotable_xml_from_index() {
        let index = json!({
            "directory": {
                "item": [
                    {"name": "primary_doc.xml", "size": "4500"},
                    {"name": "form13fInfoTable.xml", "size": "98000"},
                    {"name": "FilingSummary.xml", "size": "1200"},
                    {"name": "R1.xml", "size": "800"},
                    {"name": "0001-index.htm", "size": "3200"}
                ]
            }
        });
        let (primary, infotable) =
            find_13f_xml_files(&index, Some("xslForm13F_X02/primary_doc.xml"));
        assert_eq!(primary.as_deref(), Some("primary_doc.xml"));
        assert_eq!(infotable.as_deref(), Some("form13fInfoTable.xml"));
    }

    #[test]
    fn picks_best_us_equity_from_openfigi_response() {
        let cusips = vec![
            "92686J106".to_string(),
            "000000000".to_string(),
            "123456AA1".to_string(),
        ];
        let body = json!([
            {
                "data": [
                    {"ticker": "VKT", "exchCode": "GR", "marketSector": "Equity", "securityType": "Common Stock", "figi": "BBG0001", "name": "VIKING"},
                    {"ticker": "VKTX", "exchCode": "US", "marketSector": "Equity", "securityType": "Common Stock", "figi": "BBG0002", "name": "VIKING THERAPEUTICS INC"}
                ]
            },
            {
                "warning": "No identifier found."
            },
            {
                "data": [
                    {"ticker": "VKTX 3.5 2029", "exchCode": "US", "marketSector": "Corp", "securityType": "Convertible", "figi": "BBG0003", "name": "VIKING CONV NOTE"}
                ]
            }
        ]);
        let mappings = parse_openfigi_response(&cusips, &body, Utc::now()).unwrap();
        assert_eq!(mappings.len(), 3);
        assert_eq!(mappings[0].ticker.as_deref(), Some("VKTX"));
        assert_eq!(mappings[0].exchange.as_deref(), Some("US"));
        assert_eq!(mappings[1].ticker, None);
        // Corporate bond must not map as an equity ticker.
        assert_eq!(mappings[2].ticker, None);
    }

    #[test]
    fn parses_efts_manager_search_hits() {
        let json = json!({
            "hits": {
                "hits": [
                    {"_source": {"ciks": ["0001263508"], "display_names": ["BAKER BROS. ADVISORS LP (CIK 0001263508)"]}},
                    {"_source": {"ciks": ["1263508"], "display_names": ["BAKER BROS. ADVISORS LP (CIK 0001263508)"]}},
                    {"_source": {"ciks": ["0001346824"], "display_names": ["RA CAPITAL MANAGEMENT, L.P. (CIK 0001346824)"]}}
                ]
            }
        });
        let hits = parse_efts_manager_hits(&json, 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].cik, "0001263508");
        assert_eq!(hits[0].name, "BAKER BROS. ADVISORS LP");
        assert_eq!(hits[1].cik, "0001346824");
    }

    #[test]
    fn skips_prn_debt_rows_and_parses_cdata_in_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<informationTable>
  <infoTable>
    <nameOfIssuer><![CDATA[AT&T & BIOTECH INC]]></nameOfIssuer>
    <titleOfClass>COM</titleOfClass>
    <cusip>92686J106</cusip>
    <value>50000000</value>
    <shrsOrPrnAmt>
      <sshPrnamt>1000000</sshPrnamt>
      <sshPrnamtType>SH</sshPrnamtType>
    </shrsOrPrnAmt>
  </infoTable>
  <infoTable>
    <nameOfIssuer>VIKING CONV NOTE 3.5%</nameOfIssuer>
    <titleOfClass>NOTE 3.500%</titleOfClass>
    <cusip>92686JAA4</cusip>
    <value>25000000</value>
    <shrsOrPrnAmt>
      <sshPrnamt>25000000</sshPrnamt>
      <sshPrnamtType>PRN</sshPrnamtType>
    </shrsOrPrnAmt>
  </infoTable>
</informationTable>"#;
        let rows = parse_infotable_xml(xml, NaiveDate::from_ymd_opt(2026, 2, 14).unwrap()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].cusip, "92686J106");
        assert_eq!(rows[0].issuer_name, "AT&T & BIOTECH INC");

        let primary_xml = r#"<edgarSubmission>
            <formData>
                <coverPage>
                    <reportCalendarOrQuarter><![CDATA[12-31-2025]]></reportCalendarOrQuarter>
                </coverPage>
            </formData>
        </edgarSubmission>"#;
        let meta = parse_primary_doc_xml(primary_xml).unwrap();
        assert_eq!(
            meta.period_of_report,
            Some(NaiveDate::from_ymd_opt(2025, 12, 31).unwrap())
        );
    }

    #[test]
    fn openfigi_validates_length_and_skips_malformed_empty_objects() {
        let cusips = vec!["92686J106".to_string(), "111111111".to_string()];
        // Length mismatch errors instead of zipping silently.
        assert!(parse_openfigi_response(&cusips, &json!([{}]), Utc::now()).is_err());

        // Foreign-only listing returns a cached miss (data present), whereas empty `{}` is not cached.
        let body = json!([
            {
                "data": [
                    {"ticker": "VKT", "exchCode": "GR", "marketSector": "Equity", "securityType": "Common Stock"}
                ]
            },
            {}
        ]);
        let mappings = parse_openfigi_response(&cusips, &body, Utc::now()).unwrap();
        assert_eq!(mappings.len(), 1);
        assert_eq!(mappings[0].cusip, "92686J106");
        assert_eq!(mappings[0].ticker, None);
    }

    #[test]
    fn efts_empty_display_name_does_not_suppress_later_valid_hit() {
        let json = json!({
            "hits": {
                "hits": [
                    {"_source": {"ciks": ["0001263508"], "display_names": [""]}},
                    {"_source": {"ciks": ["0001263508"], "display_names": ["BAKER BROS. ADVISORS LP (CIK 0001263508)"]}}
                ]
            }
        });
        let hits = parse_efts_manager_hits(&json, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "BAKER BROS. ADVISORS LP");
    }

    #[test]
    fn parse_13dg_document_summary_extracts_issuer_cusip_and_pct() {
        let sample = r#"
SCHEDULE 13G
Under the Securities Exchange Act of 1934
Structure Therapeutics Inc.
(Name of Issuer)
Common Stock
(Title of Class of Securities)
86366E106
(CUSIP Number)
ITEM 4. OWNERSHIP
(b) Percent of class: 7.4%
"#;
        let parsed = parse_13dg_document_summary(sample);
        assert_eq!(
            parsed.subject_company.as_deref(),
            Some("Structure Therapeutics Inc.")
        );
        assert_eq!(parsed.cusip.as_deref(), Some("86366E106"));
        assert_eq!(
            parsed.ownership_pct,
            Some(Decimal::from_str("7.4").unwrap())
        );
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Parsed13dgSummary {
    pub subject_company: Option<String>,
    pub subject_cik: Option<String>,
    pub cusip: Option<String>,
    pub ownership_pct: Option<Decimal>,
}

/// Extract structured issuer fields (`<issuerCik>`, `<issuerName>`, `<issuerCusip>`)
/// from modern SEC XML Schedule 13D/13G filings prior to HTML tag stripping.
pub(crate) fn extract_13dg_xml_issuer_fields(raw: &str) -> Parsed13dgSummary {
    let extract_tag = |tag: &str| -> Option<String> {
        let lower = raw.to_ascii_lowercase();
        let open = format!("<{}", tag.to_ascii_lowercase());
        let start = lower.find(&open)?;
        let after_open = &raw[start + open.len()..];
        let gt = after_open.find('>')?;
        let rest = &after_open[gt + 1..];
        let close = format!("</{}>", tag.to_ascii_lowercase());
        let end = rest.to_ascii_lowercase().find(&close)?;
        let val = rest[..end].trim();
        if val.is_empty() {
            None
        } else {
            Some(val.to_string())
        }
    };

    let subject_cik = extract_tag("issuerCik")
        .or_else(|| extract_tag("cik"))
        .and_then(|v| {
            let digits: String = v.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() || digits.len() > 10 {
                None
            } else {
                normalize_sec_cik(&digits).ok()
            }
        });
    let subject_company = extract_tag("issuerName");
    let cusip = extract_tag("issuerCusip").and_then(|v| normalize_cusip(&v).ok());

    Parsed13dgSummary {
        subject_company,
        subject_cik,
        cusip,
        ownership_pct: None,
    }
}

pub(crate) fn parse_13dg_document_summary(plain: &str) -> Parsed13dgSummary {
    let lines: Vec<&str> = plain
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    let mut subject_company = None;
    let mut subject_cik = None;
    let mut cusip = None;
    let mut ownership_pct = None;
    let mut in_subject_section = false;

    for (idx, line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("subject company") {
            in_subject_section = true;
        } else if lower.contains("filed by")
            || lower.contains("reporting person")
            || lower.contains("filing person")
            || lower.starts_with("filer")
            || lower.contains("filer cik")
        {
            in_subject_section = false;
        }
        if subject_cik.is_none()
            && (in_subject_section
                || lower.contains("issuer cik")
                || lower.contains("subject company cik"))
            && (lower.contains("central index key") || lower.contains("cik"))
            && let Some((_, rhs)) = line.split_once(':')
        {
            let digits: String = rhs.chars().filter(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty()
                && digits.len() <= 10
                && let Ok(cik10) = normalize_sec_cik(&digits)
            {
                subject_cik = Some(cik10);
            }
        }
        if subject_company.is_none()
            && (lower.contains("(name of issuer)") || lower == "name of issuer")
            && idx > 0
        {
            let prev = lines[idx - 1].trim();
            if !prev.is_empty() && !prev.to_ascii_lowercase().contains("exchange act") {
                subject_company = Some(prev.to_string());
            }
        }
        if subject_company.is_none()
            && (lower.starts_with("name of issuer:")
                || lower.starts_with("subject company:")
                || (in_subject_section && lower.starts_with("company conformed name:")))
            && let Some((_, rhs)) = line.split_once(':')
        {
            let trimmed = rhs.trim();
            if !trimmed.is_empty() {
                subject_company = Some(trimmed.to_string());
            }
        }
        if cusip.is_none() && lower.contains("cusip") {
            cusip = find_cusip_token(line)
                .or_else(|| lines.get(idx + 1).and_then(|l| find_cusip_token(l)))
                .or_else(|| lines.get(idx + 2).and_then(|l| find_cusip_token(l)))
                .or_else(|| idx.checked_sub(1).and_then(|p| find_cusip_token(lines[p])));
        }
        if ownership_pct.is_none()
            && (lower.contains("percent of class")
                || lower.contains("percent of class represented")
                || lower.contains("beneficially owned"))
        {
            ownership_pct = extract_first_ownership_pct(line).or_else(|| {
                lines
                    .get(idx + 1)
                    .and_then(|next| extract_first_ownership_pct(next))
            });
        }
    }

    if ownership_pct.is_none() {
        for line in &lines {
            let lower = line.to_ascii_lowercase();
            if (lower.contains("percent") || lower.contains("class") || lower.contains("aggregate"))
                && let Some(p) = extract_first_ownership_pct(line)
            {
                ownership_pct = Some(p);
                break;
            }
        }
    }

    Parsed13dgSummary {
        subject_company,
        subject_cik,
        cusip,
        ownership_pct,
    }
}

fn find_cusip_token(line: &str) -> Option<String> {
    for raw in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        let trimmed = raw.trim_matches('-');
        if trimmed.len() >= 9
            && let Ok(c) = normalize_cusip(trimmed)
        {
            let digit_count = c.chars().filter(|ch| ch.is_ascii_digit()).count();
            let has_alpha = c.chars().any(|ch| ch.is_ascii_alphabetic());
            let looks_like_prose = c.starts_with("SECTION")
                || c.starts_with("EXHIBIT")
                || c.starts_with("SCHEDULE")
                || c.starts_with("ITEM");
            if digit_count >= 4 && has_alpha && !looks_like_prose {
                return Some(c);
            }
        }
    }
    None
}

fn extract_first_ownership_pct(line: &str) -> Option<Decimal> {
    let bytes = line.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'%' {
            let mut end = i;
            while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                end -= 1;
            }
            let mut start = end;
            while start > 0 {
                let prev = bytes[start - 1];
                if prev.is_ascii_digit() || prev == b'.' {
                    start -= 1;
                } else {
                    break;
                }
            }
            if start < end
                && let Ok(val) = Decimal::from_str(&line[start..end])
                && val >= Decimal::ZERO
                && val <= Decimal::from(100)
            {
                return Some(val);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests_13dg_parser {
    use super::*;
    use rust_decimal::dec;

    #[test]
    fn rejects_sec_prose_as_cusip_and_parses_spaced_and_exit_percentages() {
        let exit_text = "\
            Pursuant to Section13 and Exhibit99 of Schedule13G Item13d1b\n\
            (Name of Issuer)\n\
            Example Biotech Inc.\n\
            Percent of class represented by amount in Row (9): 3.2 %\n";
        let summary = parse_13dg_document_summary(exit_text);
        assert_eq!(summary.cusip, None);
        assert_eq!(summary.ownership_pct, Some(dec!(3.2)));

        let entry_text = "\
            Acme Bio Corp.\n\
            (Name of Issuer)\n\
            CUSIP Number\n\
            00462M107\n\
            Percent of class represented by amount in Row (9): 7.4 %\n";
        let summary2 = parse_13dg_document_summary(entry_text);
        assert_eq!(summary2.cusip.as_deref(), Some("00462M107"));
        assert_eq!(summary2.ownership_pct, Some(dec!(7.4)));
    }
}
