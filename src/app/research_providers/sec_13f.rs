//! Free SEC EDGAR Form 13F-HR + OpenFIGI CUSIP-to-ticker provider.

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

use super::http::{fetch_err, json_str, non_empty_str};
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

fn exact_usd_cutoff_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2023, 1, 3).expect("valid static date")
}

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
        let cik10 = normalize_sec_cik(cik).map_err(|r| fetch_err("sec_13f", r))?;
        let target_quarters = max_quarters.max(1);
        let submissions = self
            .sec
            .fetch_json_conditional(&format!("{SUBMISSIONS_URL_PREFIX}{cik10}.json"), user_agent)
            .await?;
        let mut all_candidates = submissions
            .pointer("/filings/recent")
            .map(extract_13f_rows)
            .unwrap_or_default();

        let mut periods_found: BTreeSet<_> =
            all_candidates.iter().map(|c| c.period_of_report).collect();
        if periods_found.len() < target_quarters
            && let Some(files) = submissions
                .pointer("/filings/files")
                .and_then(Value::as_array)
        {
            for file_entry in files.iter().take(MAX_SUBMISSION_HISTORY_FILES) {
                if periods_found.len() >= target_quarters {
                    break;
                }
                let Some(name) =
                    json_str(file_entry, "name").filter(|s| !s.contains('/') && !s.contains(".."))
                else {
                    continue;
                };
                match self
                    .sec
                    .fetch_json(&format!("{SUBMISSIONS_BASE_URL}/{name}"), user_agent)
                    .await
                {
                    Ok(page_json) => {
                        let page_rows = extract_13f_rows(&page_json);
                        periods_found.extend(page_rows.iter().map(|r| r.period_of_report));
                        all_candidates.extend(page_rows);
                    }
                    Err(ResearchDataError::NotFound { .. }) => continue,
                    Err(err) => return Err(err),
                }
            }
        }

        let candidates = select_latest_quarter_candidates(all_candidates, target_quarters);
        let cik_unpadded = cik10.trim_start_matches('0');
        let mut results = Vec::with_capacity(candidates.len());

        for cand in candidates {
            if known_accessions.contains(&cand.accession_number) {
                continue;
            }
            let base_dir = format!(
                "{ARCHIVES_DATA_URL_PREFIX}/{cik_unpadded}/{}",
                cand.accession_number.replace('-', "")
            );
            let index_json = match self
                .sec
                .fetch_json(&format!("{base_dir}/index.json"), user_agent)
                .await
            {
                Ok(v) => v,
                Err(ResearchDataError::NotFound { .. }) => continue,
                Err(err) => return Err(err),
            };
            let (primary_xml_name, infotable_xml_name) =
                find_13f_xml_files(&index_json, cand.primary_document.as_deref());
            let Some(infotable_name) = infotable_xml_name else {
                continue;
            };

            let primary_meta = if let Some(primary_name) = primary_xml_name {
                match self
                    .sec
                    .fetch_text(
                        &format!("{base_dir}/{primary_name}"),
                        user_agent,
                        "application/xml, text/xml, */*",
                    )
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

            let infotable_xml = self
                .sec
                .fetch_text(
                    &format!("{base_dir}/{infotable_name}"),
                    user_agent,
                    "application/xml, text/xml, */*",
                )
                .await?;
            let period_of_report = primary_meta
                .as_ref()
                .and_then(|m| m.period_of_report)
                .unwrap_or(cand.period_of_report);
            let is_amendment = primary_meta
                .as_ref()
                .and_then(|m| m.is_amendment)
                .unwrap_or(cand.is_amendment);
            let amendment_type = is_amendment.then(|| {
                primary_meta
                    .as_ref()
                    .and_then(|m| m.amendment_type)
                    .unwrap_or(AmendmentType::Restatement)
            });

            results.push(Fetched13fFiling {
                accession_number: cand.accession_number,
                period_of_report,
                filing_date: cand.filing_date,
                is_amendment,
                amendment_type,
                holdings: parse_infotable_xml(&infotable_xml, cand.filing_date)?,
            });
        }
        Ok(results)
    }

    async fn resolve_cusips_inner(
        &self,
        cusips: &[String],
        openfigi_api_key: Option<&str>,
    ) -> Result<Vec<CusipTickerMapping>, ResearchDataError> {
        let mut seen = HashSet::new();
        let mut deduped: Vec<_> = cusips
            .iter()
            .filter_map(|r| normalize_cusip(r).ok())
            .filter(|n| seen.insert(n.clone()))
            .collect();
        if deduped.is_empty() {
            return Ok(Vec::new());
        }

        let api_key_header = openfigi_api_key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(|k| {
                HeaderValue::from_str(k).map_err(|e| {
                    ResearchDataError::NotConfigured(format!(
                        "invalid OpenFIGI API key header: {e}"
                    ))
                })
            })
            .transpose()?;
        let has_key = api_key_header.is_some();
        let (batch_size, max_total) = if has_key {
            (OPENFIGI_BATCH_WITH_KEY, OPENFIGI_MAX_PER_CALL_WITH_KEY)
        } else {
            (OPENFIGI_BATCH_NO_KEY, OPENFIGI_MAX_PER_CALL_NO_KEY)
        };
        deduped.truncate(max_total);

        let (mut resolved, now) = (Vec::with_capacity(deduped.len()), Utc::now());
        for chunk in deduped.chunks(batch_size) {
            let payload: Vec<_> = chunk
                .iter()
                .map(|c| json!({ "idType": "ID_CUSIP", "idValue": c, "marketSecDes": "Equity" }))
                .collect();
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
            if let Some(ref hv) = api_key_header {
                headers.insert("X-OPENFIGI-APIKEY", hv.clone());
            }

            let batch_res = self
                .post_openfigi_batch(has_key, &headers, &payload)
                .await
                .and_then(|body| parse_openfigi_response(chunk, &body, now));
            match batch_res {
                Ok(batch) => resolved.extend(batch),
                Err(_) if !resolved.is_empty() => return Ok(resolved),
                Err(err) => return Err(err),
            }
        }
        Ok(resolved)
    }

    async fn post_openfigi_batch(
        &self,
        has_key: bool,
        headers: &HeaderMap,
        payload: &[Value],
    ) -> Result<Value, ResearchDataError> {
        let mut attempt = 0_u8;
        loop {
            self.wait_openfigi_rate_limit(has_key).await;
            let resp = self
                .sec
                .http_client()
                .post(OPENFIGI_MAPPING_URL)
                .headers(headers.clone())
                .json(payload)
                .send()
                .await
                .map_err(|e| fetch_err("openfigi", format!("OpenFIGI HTTP request failed: {e}")))?;

            if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                if attempt == 0 {
                    attempt += 1;
                    let secs = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .unwrap_or(3)
                        .clamp(1, 10);
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                    continue;
                }
                return Err(fetch_err(
                    "openfigi",
                    "OpenFIGI rate limit exceeded (HTTP 429)",
                ));
            }
            if !resp.status().is_success() {
                return Err(fetch_err(
                    "openfigi",
                    format!("OpenFIGI returned HTTP {}", resp.status().as_u16()),
                ));
            }
            return resp.json::<Value>().await.map_err(|e| {
                fetch_err(
                    "openfigi",
                    format!("failed to decode OpenFIGI response: {e}"),
                )
            });
        }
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
        let digits_candidate = if trimmed
            .get(..3)
            .is_some_and(|p| p.eq_ignore_ascii_case("cik"))
        {
            trimmed[3..].trim()
        } else {
            trimmed
        };
        if !digits_candidate.is_empty() && digits_candidate.chars().all(|c| c.is_ascii_digit()) {
            let cik10 = normalize_sec_cik(digits_candidate).map_err(|r| fetch_err("sec_13f", r))?;
            return match self
                .sec
                .fetch_json(&format!("{SUBMISSIONS_URL_PREFIX}{cik10}.json"), user_agent)
                .await
            {
                Ok(json) => Ok(vec![FundSearchHit {
                    cik: cik10,
                    name: json_str(&json, "name").unwrap_or_else(|| "Unknown Manager".into()),
                }]),
                Err(ResearchDataError::NotFound { .. }) => Ok(Vec::new()),
                Err(err) => Err(err),
            };
        }
        let url = format!(
            "{EFTS_SEARCH_URL}?entityName={}&forms=13F-HR",
            url_encode_query(trimmed)
        );
        Ok(parse_efts_manager_hits(
            &self.sec.fetch_json(&url, user_agent).await?,
            20,
        ))
    }

    async fn fetch_fund_beneficial_ownership_filings_inner(
        &self,
        fund: &TrackedFund,
        since: NaiveDate,
        known_accessions: &HashSet<String>,
        user_agent: &str,
    ) -> Result<Vec<Discovery13dgFiling>, ResearchDataError> {
        let cik10 = normalize_sec_cik(&fund.cik).map_err(|r| fetch_err("sec_13f", r))?;
        let submissions = self
            .sec
            .fetch_json_conditional(&format!("{SUBMISSIONS_URL_PREFIX}{cik10}.json"), user_agent)
            .await?;
        let mut candidates: Vec<_> = parse_submissions_alpha_filings(&cik10, &submissions)?
            .beneficial_ownership_filings
            .into_iter()
            .filter(|f| f.filing_date >= since && !known_accessions.contains(&f.accession_number))
            .collect();
        candidates.sort_by_key(|a| std::cmp::Reverse(a.filing_date));
        candidates.truncate(8);

        let (mut out, now) = (Vec::with_capacity(candidates.len()), Utc::now());
        for f in candidates {
            let mut subject_company = f.description.clone().unwrap_or_default();
            let (mut subject_cik, mut cusip, mut ownership_pct) = (None, None, None);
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
                let parsed = parse_13dg_document_summary(&strip_edgar_html_to_text(&raw, 40_000));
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Filing13fCandidate {
    pub accession_number: String,
    pub period_of_report: NaiveDate,
    pub filing_date: NaiveDate,
    pub is_amendment: bool,
    pub primary_document: Option<String>,
}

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
    let get_arr = |k| node.get(k).and_then(Value::as_array);
    let (accessions, filing_dates, report_dates, primary_docs) = (
        get_arr("accessionNumber"),
        get_arr("filingDate"),
        get_arr("reportDate"),
        get_arr("primaryDocument"),
    );
    let at_str = |arr: Option<&Vec<Value>>, idx| {
        arr.and_then(|a| a.get(idx))
            .and_then(|v| non_empty_str(Some(v)))
    };

    forms
        .iter()
        .enumerate()
        .filter_map(|(idx, form_val)| {
            let is_amendment = match form_val.as_str().map(str::trim)? {
                "13F-HR" => false,
                "13F-HR/A" => true,
                _ => return None,
            };
            let accession_number = at_str(accessions, idx)?;
            let filing_date = at_str(filing_dates, idx)
                .as_deref()
                .and_then(parse_sec_date)?;
            let period_of_report = at_str(report_dates, idx)
                .as_deref()
                .and_then(parse_sec_date)
                .unwrap_or(filing_date);
            Some(Filing13fCandidate {
                accession_number,
                period_of_report,
                filing_date,
                is_amendment,
                primary_document: at_str(primary_docs, idx),
            })
        })
        .collect()
}

fn select_latest_quarter_candidates(
    all: Vec<Filing13fCandidate>,
    max_quarters: usize,
) -> Vec<Filing13fCandidate> {
    let mut periods: BTreeSet<_> = all.iter().map(|c| c.period_of_report).collect();
    while periods.len() > max_quarters {
        let oldest = *periods.iter().next().unwrap();
        periods.remove(&oldest);
    }
    let mut seen_acc = HashSet::new();
    all.into_iter()
        .filter(|c| {
            periods.contains(&c.period_of_report) && seen_acc.insert(c.accession_number.clone())
        })
        .collect()
}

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
    let hint_base = primary_doc_hint
        .and_then(|p| p.rsplit('/').next())
        .map(str::to_ascii_lowercase);
    let xml_files: Vec<(String, u64)> = items
        .iter()
        .filter_map(|item| {
            let name =
                json_str(item, "name").filter(|n| n.to_ascii_lowercase().ends_with(".xml"))?;
            let size = item
                .get("size")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                })
                .unwrap_or(0);
            Some((name, size))
        })
        .collect();

    let primary = xml_files
        .iter()
        .find(|(n, _)| {
            let low = n.to_ascii_lowercase();
            hint_base.as_deref() == Some(low.as_str()) || low == "primary_doc.xml"
        })
        .or_else(|| {
            xml_files
                .iter()
                .find(|(n, _)| n.to_ascii_lowercase().contains("primary"))
        })
        .map(|(n, _)| n.clone());

    let candidates: Vec<_> = xml_files
        .into_iter()
        .filter(|(n, _)| {
            let low = n.to_ascii_lowercase();
            primary.as_deref() != Some(n.as_str())
                && low != "filingsummary.xml"
                && !low.starts_with("index")
                && !(low.starts_with('r')
                    && low
                        .strip_suffix(".xml")
                        .and_then(|s| s.get(1..))
                        .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())))
        })
        .collect();

    let infotable = candidates
        .iter()
        .filter(|(n, _)| {
            [
                "infotable",
                "info_table",
                "form13f",
                "13f",
                "holding",
                "table",
            ]
            .iter()
            .any(|k| n.to_ascii_lowercase().contains(k))
        })
        .max_by_key(|(_, sz)| *sz)
        .or_else(|| candidates.iter().max_by_key(|(_, sz)| *sz))
        .map(|(n, _)| n.clone());

    (primary, infotable)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PrimaryDocMeta {
    pub period_of_report: Option<NaiveDate>,
    pub is_amendment: Option<bool>,
    pub amendment_type: Option<AmendmentType>,
}

fn read_xml_text_event(
    ev: &Event<'_>,
    doc_name: &str,
) -> Result<Option<String>, ResearchDataError> {
    match ev {
        Event::Text(e) => e.unescape().map(|c| Some(c.into_owned())).map_err(|err| {
            fetch_err(
                "sec_13f",
                format!("malformed XML text in {doc_name}: {err}"),
            )
        }),
        Event::CData(e) => std::str::from_utf8(e.as_ref())
            .map(|s| Some(s.to_string()))
            .map_err(|err| {
                fetch_err(
                    "sec_13f",
                    format!("invalid UTF-8 CDATA in {doc_name}: {err}"),
                )
            }),
        _ => Ok(None),
    }
}

pub(crate) fn parse_primary_doc_xml(xml: &str) -> Result<PrimaryDocMeta, ResearchDataError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let (mut meta, mut current_tag, mut text_buf) =
        (PrimaryDocMeta::default(), String::new(), String::new());

    loop {
        let ev = reader.read_event().map_err(|err| {
            fetch_err("sec_13f", format!("failed to parse primary_doc.xml: {err}"))
        })?;
        match ev {
            Event::Start(e) => {
                current_tag = local_tag_name(e.name().as_ref());
                text_buf.clear();
            }
            Event::End(_) => {
                let val = text_buf.trim();
                if !val.is_empty() {
                    match current_tag.as_str() {
                        "periodofreport" => {
                            meta.period_of_report = parse_sec_date(val).or(meta.period_of_report)
                        }
                        "reportcalendarorquarter" if meta.period_of_report.is_none() => {
                            meta.period_of_report = parse_sec_date(val)
                        }
                        "isamendment" => {
                            meta.is_amendment = match val.to_ascii_lowercase().as_str() {
                                "true" | "1" | "y" | "yes" => Some(true),
                                "false" | "0" | "n" | "no" => Some(false),
                                _ => meta.is_amendment,
                            };
                        }
                        "amendmenttype" => {
                            meta.amendment_type = val.parse().ok().or(meta.amendment_type)
                        }
                        _ => {}
                    }
                }
                current_tag.clear();
                text_buf.clear();
            }
            Event::Eof => break,
            other if !current_tag.is_empty() => {
                if let Some(t) = read_xml_text_event(&other, "primary_doc.xml")? {
                    text_buf.push_str(&t);
                }
            }
            _ => {}
        }
    }
    Ok(meta)
}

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

    let (mut in_row, mut row, mut current_tag) = (false, RowBuf::default(), String::new());
    let mut aggregated: BTreeMap<(String, PutCall), Fetched13fHolding> = BTreeMap::new();

    loop {
        let ev = reader
            .read_event()
            .map_err(|err| fetch_err("sec_13f", format!("failed to parse infotable.xml: {err}")))?;
        match ev {
            Event::Start(e) => {
                let tag = local_tag_name(e.name().as_ref());
                if tag == "infotable" {
                    in_row = true;
                    row = RowBuf::default();
                    current_tag.clear();
                } else if in_row {
                    current_tag = tag;
                }
            }
            Event::End(e) => {
                let tag = local_tag_name(e.name().as_ref());
                if tag == "infotable" && in_row {
                    in_row = false;
                    current_tag.clear();
                    let put_call = row.put_call.parse::<PutCall>().unwrap_or(PutCall::Equity);
                    if put_call == PutCall::Equity
                        && row.shrs_or_prn_type.trim().eq_ignore_ascii_case("prn")
                    {
                        continue;
                    }
                    if let Ok(cusip) = normalize_cusip(&row.cusip) {
                        let shares = parse_decimal_field(&row.shares).unwrap_or(Decimal::ZERO);
                        let value_usd = parse_decimal_field(&row.value).unwrap_or(Decimal::ZERO)
                            * value_multiplier;
                        if shares > Decimal::ZERO || value_usd > Decimal::ZERO {
                            let (issuer_name, title_of_class) = (
                                row.issuer_name.trim().to_string(),
                                row.title_of_class.trim().to_string(),
                            );
                            aggregated
                                .entry((cusip.clone(), put_call))
                                .and_modify(|e| {
                                    e.shares += shares;
                                    e.value_usd += value_usd;
                                    if e.issuer_name.is_empty() && !issuer_name.is_empty() {
                                        e.issuer_name = issuer_name.clone();
                                    }
                                    if e.title_of_class.is_empty() && !title_of_class.is_empty() {
                                        e.title_of_class = title_of_class.clone();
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
            Event::Eof => break,
            other if in_row => {
                if let Some(text) = read_xml_text_event(&other, "infotable.xml")? {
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
            }
            _ => {}
        }
    }
    Ok(aggregated.into_values().collect())
}

pub(crate) fn parse_openfigi_response(
    cusips: &[String],
    body: &Value,
    now: chrono::DateTime<Utc>,
) -> Result<Vec<CusipTickerMapping>, ResearchDataError> {
    let items = body
        .as_array()
        .ok_or_else(|| fetch_err("openfigi", "unexpected non-array OpenFIGI mapping response"))?;
    if items.len() != cusips.len() {
        return Err(fetch_err(
            "openfigi",
            format!(
                "OpenFIGI response length mismatch: expected {}, got {}",
                cusips.len(),
                items.len()
            ),
        ));
    }
    let mut out = Vec::with_capacity(cusips.len());
    for (cusip, entry) in cusips.iter().zip(items.iter()) {
        if let Some(hit) = entry
            .get("data")
            .and_then(Value::as_array)
            .and_then(|arr| pick_best_openfigi_entry(arr))
        {
            out.push(CusipTickerMapping {
                cusip: cusip.clone(),
                ticker: json_str(hit, "ticker").map(|s| s.to_ascii_uppercase()),
                exchange: json_str(hit, "exchCode"),
                figi: json_str(hit, "figi"),
                name: json_str(hit, "name"),
                source: "openfigi".into(),
                updated_at: now,
            });
        } else if entry.get("error").is_none()
            && (entry.get("warning").is_some() || entry.get("data").is_some())
        {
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
    [
        "option", "warrant", "wrt", "right", "pref", "pfd", "bond", "note",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn pick_best_openfigi_entry(entries: &[Value]) -> Option<&Value> {
    entries
        .iter()
        .filter(|e| {
            e.get("marketSector")
                .or_else(|| e.get("marketSecDes"))
                .and_then(Value::as_str)
                == Some("Equity")
                && json_str(e, "exchCode").is_some_and(|exch| is_us_openfigi_exchange(&exch))
                && !e
                    .get("securityType")
                    .and_then(Value::as_str)
                    .is_some_and(is_excluded_security_type)
                && json_str(e, "ticker").is_some_and(|t| !t.contains(' ') && !t.contains('/'))
        })
        .max_by_key(|e| {
            let ex = match e.get("exchCode").and_then(Value::as_str) {
                Some("US") => 50,
                Some("UW" | "UN" | "UA" | "UR" | "UQ" | "UP") => 40,
                _ => 10,
            };
            let ty = match e.get("securityType").and_then(Value::as_str) {
                Some("Common Stock") => 25,
                Some("ADR" | "NY Reg Shrs" | "REIT" | "ETP") => 20,
                _ => 0,
            };
            ex + ty
        })
}

pub(crate) fn parse_efts_manager_hits(json: &Value, limit: usize) -> Vec<FundSearchHit> {
    let Some(hits) = json.pointer("/hits/hits").and_then(Value::as_array) else {
        return Vec::new();
    };
    let (mut seen, mut results) = (HashSet::new(), Vec::new());
    for src in hits.iter().filter_map(|h| h.get("_source")) {
        let (Some(ciks), Some(names)) = (
            src.get("ciks").and_then(Value::as_array),
            src.get("display_names").and_then(Value::as_array),
        ) else {
            continue;
        };
        for (cik_v, name_v) in ciks.iter().zip(names.iter()) {
            let Some(cik10) = cik_v.as_str().and_then(|s| normalize_sec_cik(s).ok()) else {
                continue;
            };
            let raw_name = name_v.as_str().unwrap_or("").trim();
            let name = raw_name
                .split(" (CIK")
                .next()
                .unwrap_or(raw_name)
                .trim()
                .to_string();
            if !name.is_empty() && seen.insert(cik10.clone()) {
                results.push(FundSearchHit { cik: cik10, name });
                if results.len() >= limit {
                    return results;
                }
            }
        }
    }
    results
}

fn local_tag_name(raw: &[u8]) -> String {
    let s = std::str::from_utf8(raw).unwrap_or("");
    s.rsplit(':').next().unwrap_or(s).to_ascii_lowercase()
}

fn parse_sec_date(raw: &str) -> Option<NaiveDate> {
    let s = raw.trim();
    (!s.is_empty())
        .then(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .or_else(|_| NaiveDate::parse_from_str(s, "%m-%d-%Y"))
                .ok()
        })
        .flatten()
}

fn parse_decimal_field(raw: &str) -> Option<Decimal> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();
    (!cleaned.is_empty())
        .then(|| Decimal::from_str(&cleaned).ok())
        .flatten()
}

fn url_encode_query(input: &str) -> String {
    input
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "%20".into(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Parsed13dgSummary {
    pub subject_company: Option<String>,
    pub subject_cik: Option<String>,
    pub cusip: Option<String>,
    pub ownership_pct: Option<Decimal>,
}

pub(crate) fn extract_13dg_xml_issuer_fields(raw: &str) -> Parsed13dgSummary {
    let extract_tag = |tag: &str| -> Option<String> {
        let lower = raw.to_ascii_lowercase();
        let start = lower.find(&format!("<{}", tag.to_ascii_lowercase()))?;
        let after_open = &raw[start + 1 + tag.len()..];
        let rest = &after_open[after_open.find('>')? + 1..];
        let end = rest
            .to_ascii_lowercase()
            .find(&format!("</{}>", tag.to_ascii_lowercase()))?;
        let val = rest[..end].trim();
        (!val.is_empty()).then(|| val.to_string())
    };
    let subject_cik = extract_tag("issuerCik")
        .or_else(|| extract_tag("cik"))
        .and_then(|v| {
            let digits: String = v.chars().filter(|c| c.is_ascii_digit()).collect();
            (!digits.is_empty() && digits.len() <= 10)
                .then(|| normalize_sec_cik(&digits).ok())
                .flatten()
        });
    Parsed13dgSummary {
        subject_company: extract_tag("issuerName"),
        subject_cik,
        cusip: extract_tag("issuerCusip").and_then(|v| normalize_cusip(&v).ok()),
        ownership_pct: None,
    }
}

pub(crate) fn parse_13dg_document_summary(plain: &str) -> Parsed13dgSummary {
    let lines: Vec<_> = plain
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let (mut subject_company, mut subject_cik, mut cusip, mut ownership_pct, mut in_subject) =
        (None, None, None, None, false);

    for (idx, line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("subject company") {
            in_subject = true;
        } else if ["filed by", "reporting person", "filing person", "filer cik"]
            .iter()
            .any(|k| lower.contains(k))
            || lower.starts_with("filer")
        {
            in_subject = false;
        }
        if subject_cik.is_none()
            && (in_subject || lower.contains("issuer cik") || lower.contains("subject company cik"))
            && (lower.contains("central index key") || lower.contains("cik"))
            && let Some((_, rhs)) = line.split_once(':')
        {
            let digits: String = rhs.chars().filter(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() && digits.len() <= 10 {
                subject_cik = normalize_sec_cik(&digits).ok();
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
                || (in_subject && lower.starts_with("company conformed name:")))
            && let Some((_, rhs)) = line.split_once(':')
        {
            let t = rhs.trim();
            if !t.is_empty() {
                subject_company = Some(t.to_string());
            }
        }
        if cusip.is_none() && lower.contains("cusip") {
            cusip = find_cusip_token(line)
                .or_else(|| lines.get(idx + 1).and_then(|l| find_cusip_token(l)))
                .or_else(|| lines.get(idx + 2).and_then(|l| find_cusip_token(l)))
                .or_else(|| idx.checked_sub(1).and_then(|p| find_cusip_token(lines[p])));
        }
        if ownership_pct.is_none()
            && [
                "percent of class",
                "percent of class represented",
                "beneficially owned",
            ]
            .iter()
            .any(|k| lower.contains(k))
        {
            ownership_pct = extract_first_ownership_pct(line).or_else(|| {
                lines
                    .get(idx + 1)
                    .and_then(|n| extract_first_ownership_pct(n))
            });
        }
    }

    if ownership_pct.is_none() {
        ownership_pct = lines
            .iter()
            .filter(|l| {
                let lo = l.to_ascii_lowercase();
                lo.contains("percent") || lo.contains("class") || lo.contains("aggregate")
            })
            .find_map(|l| extract_first_ownership_pct(l));
    }

    Parsed13dgSummary {
        subject_company,
        subject_cik,
        cusip,
        ownership_pct,
    }
}

fn find_cusip_token(line: &str) -> Option<String> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .find_map(|raw| {
            let trimmed = raw.trim_matches('-');
            let c = (trimmed.len() >= 9)
                .then(|| normalize_cusip(trimmed).ok())
                .flatten()?;
            let digits = c.chars().filter(|ch| ch.is_ascii_digit()).count();
            let has_alpha = c.chars().any(|ch| ch.is_ascii_alphabetic());
            let is_prose = ["SECTION", "EXHIBIT", "SCHEDULE", "ITEM"]
                .iter()
                .any(|p| c.starts_with(p));
            (digits >= 4 && has_alpha && !is_prose).then_some(c)
        })
}

fn extract_first_ownership_pct(line: &str) -> Option<Decimal> {
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'%' {
            continue;
        }
        let mut end = i;
        while end > 0 && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        let mut start = end;
        while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
            start -= 1;
        }
        if start < end
            && let Ok(val) = Decimal::from_str(&line[start..end])
            && (Decimal::ZERO..=Decimal::from(100)).contains(&val)
        {
            return Some(val);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;

    use super::*;

    #[test]
    fn parses_namespaced_infotable_aggregates_duplicates_and_separates_options() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ns1:informationTable xmlns:ns1="http://www.sec.gov/edgar/document/thirteenf/informationtable">
  <ns1:infoTable><ns1:nameOfIssuer>VIKING THERAPEUTICS INC</ns1:nameOfIssuer><ns1:titleOfClass>COM</ns1:titleOfClass><ns1:cusip>92686J106</ns1:cusip><ns1:value>150000000</ns1:value><ns1:shrsOrPrnAmt><ns1:sshPrnamt>3000000</ns1:sshPrnamt><ns1:sshPrnamtType>SH</ns1:sshPrnamtType></ns1:shrsOrPrnAmt></ns1:infoTable>
  <ns1:infoTable><ns1:nameOfIssuer>VIKING THERAPEUTICS INC</ns1:nameOfIssuer><ns1:titleOfClass>COM</ns1:titleOfClass><ns1:cusip>92686j-106</ns1:cusip><ns1:value>50,000,000</ns1:value><ns1:shrsOrPrnAmt><ns1:sshPrnamt>1,000,000</ns1:sshPrnamt><ns1:sshPrnamtType>SH</ns1:sshPrnamtType></ns1:shrsOrPrnAmt></ns1:infoTable>
  <ns1:infoTable><ns1:nameOfIssuer>VIKING THERAPEUTICS INC</ns1:nameOfIssuer><ns1:titleOfClass>COM</ns1:titleOfClass><ns1:cusip>92686J106</ns1:cusip><ns1:value>10000000</ns1:value><ns1:shrsOrPrnAmt><ns1:sshPrnamt>200000</ns1:sshPrnamt><ns1:sshPrnamtType>SH</ns1:sshPrnamtType></ns1:shrsOrPrnAmt><ns1:putCall>Call</ns1:putCall></ns1:infoTable>
</ns1:informationTable>"#;
        let rows = parse_infotable_xml(xml, NaiveDate::from_ymd_opt(2026, 2, 14).unwrap()).unwrap();
        assert_eq!(rows.len(), 2);
        let eq = rows.iter().find(|r| r.put_call == PutCall::Equity).unwrap();
        assert_eq!(
            (eq.cusip.as_str(), eq.shares, eq.value_usd),
            ("92686J106", dec!(4000000), dec!(200000000))
        );
        let call = rows.iter().find(|r| r.put_call == PutCall::Call).unwrap();
        assert_eq!(
            (call.shares, call.value_usd),
            (dec!(200000), dec!(10000000))
        );

        let pre = parse_infotable_xml(xml, NaiveDate::from_ymd_opt(2022, 11, 14).unwrap()).unwrap();
        assert_eq!(
            pre.iter()
                .find(|r| r.put_call == PutCall::Equity)
                .unwrap()
                .value_usd,
            dec!(200000000000)
        );
    }

    #[test]
    fn parses_primary_doc_amendment_metadata() {
        let xml = r#"<edgarSubmission><headerData><filerInfo><periodOfReport>09-30-2025</periodOfReport></filerInfo></headerData>
            <formData><coverPage><reportCalendarOrQuarter>09-30-2025</reportCalendarOrQuarter><isAmendment>true</isAmendment>
            <amendmentInfo><amendmentType>NEW HOLDINGS</amendmentType></amendmentInfo></coverPage></formData></edgarSubmission>"#;
        let meta = parse_primary_doc_xml(xml).unwrap();
        assert_eq!(
            (
                meta.period_of_report,
                meta.is_amendment,
                meta.amendment_type
            ),
            (
                NaiveDate::from_ymd_opt(2025, 9, 30),
                Some(true),
                Some(AmendmentType::NewHoldings)
            )
        );
    }

    #[test]
    fn extracts_candidates_keeping_amendments_for_latest_quarters() {
        let json = json!({
            "filings": { "recent": {
                "form": ["13F-HR/A", "13F-HR", "13F-HR", "13F-HR", "8-K"],
                "accessionNumber": ["0001-26-000002", "0001-26-000001", "0001-25-000003", "0001-25-000002", "0001-25-000001"],
                "filingDate": ["2026-02-20", "2026-02-14", "2025-11-14", "2025-08-14", "2025-08-01"],
                "reportDate": ["2025-12-31", "2025-12-31", "2025-09-30", "2025-06-30", "2025-08-01"],
                "primaryDocument": ["xslForm13F_X02/primary_doc.xml", "xslForm13F_X02/primary_doc.xml", "primary_doc.xml", "primary_doc.xml", "doc.htm"]
            } }
        });
        let c = extract_13f_candidates(&json, 2);
        assert_eq!(
            (
                c.len(),
                c[0].is_amendment,
                !c[1].is_amendment,
                c[2].period_of_report
            ),
            (3, true, true, NaiveDate::from_ymd_opt(2025, 9, 30).unwrap())
        );
    }

    #[test]
    fn locates_primary_and_infotable_xml_from_index() {
        let index = json!({ "directory": { "item": [
            { "name": "primary_doc.xml", "size": "4500" },
            { "name": "form13fInfoTable.xml", "size": "98000" },
            { "name": "FilingSummary.xml", "size": "1200" },
            { "name": "R1.xml", "size": "800" },
            { "name": "0001-index.htm", "size": "3200" }
        ] } });
        let (p, i) = find_13f_xml_files(&index, Some("xslForm13F_X02/primary_doc.xml"));
        assert_eq!(
            (p.as_deref(), i.as_deref()),
            (Some("primary_doc.xml"), Some("form13fInfoTable.xml"))
        );
    }

    #[test]
    fn picks_best_us_equity_from_openfigi_response() {
        let cusips = vec!["92686J106".into(), "000000000".into(), "123456AA1".into()];
        let body = json!([
            { "data": [
                { "ticker": "VKT", "exchCode": "GR", "marketSector": "Equity", "securityType": "Common Stock", "figi": "BBG0001", "name": "VIKING" },
                { "ticker": "VKTX", "exchCode": "US", "marketSector": "Equity", "securityType": "Common Stock", "figi": "BBG0002", "name": "VIKING THERAPEUTICS INC" }
            ] },
            { "warning": "No identifier found." },
            { "data": [{ "ticker": "VKTX 3.5 2029", "exchCode": "US", "marketSector": "Corp", "securityType": "Convertible", "figi": "BBG0003", "name": "VIKING CONV NOTE" }] }
        ]);
        let m = parse_openfigi_response(&cusips, &body, Utc::now()).unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!(
            (
                m[0].ticker.as_deref(),
                m[0].exchange.as_deref(),
                m[1].ticker.as_deref(),
                m[2].ticker.as_deref()
            ),
            (Some("VKTX"), Some("US"), None, None)
        );
    }

    #[test]
    fn parses_efts_manager_search_hits() {
        let json = json!({ "hits": { "hits": [
            { "_source": { "ciks": ["0001263508"], "display_names": ["BAKER BROS. ADVISORS LP (CIK 0001263508)"] } },
            { "_source": { "ciks": ["1263508"], "display_names": ["BAKER BROS. ADVISORS LP (CIK 0001263508)"] } },
            { "_source": { "ciks": ["0001346824"], "display_names": ["RA CAPITAL MANAGEMENT, L.P. (CIK 0001346824)"] } }
        ] } });
        let hits = parse_efts_manager_hits(&json, 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(
            (
                hits[0].cik.as_str(),
                hits[0].name.as_str(),
                hits[1].cik.as_str()
            ),
            ("0001263508", "BAKER BROS. ADVISORS LP", "0001346824")
        );
    }

    #[test]
    fn skips_prn_debt_rows_and_parses_cdata_in_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><informationTable>
  <infoTable><nameOfIssuer><![CDATA[AT&T & BIOTECH INC]]></nameOfIssuer><titleOfClass>COM</titleOfClass><cusip>92686J106</cusip><value>50000000</value><shrsOrPrnAmt><sshPrnamt>1000000</sshPrnamt><sshPrnamtType>SH</sshPrnamtType></shrsOrPrnAmt></infoTable>
  <infoTable><nameOfIssuer>VIKING CONV NOTE 3.5%</nameOfIssuer><titleOfClass>NOTE 3.500%</titleOfClass><cusip>92686JAA4</cusip><value>25000000</value><shrsOrPrnAmt><sshPrnamt>25000000</sshPrnamt><sshPrnamtType>PRN</sshPrnamtType></shrsOrPrnAmt></infoTable>
</informationTable>"#;
        let rows = parse_infotable_xml(xml, NaiveDate::from_ymd_opt(2026, 2, 14).unwrap()).unwrap();
        assert_eq!(
            (
                rows.len(),
                rows[0].cusip.as_str(),
                rows[0].issuer_name.as_str()
            ),
            (1, "92686J106", "AT&T & BIOTECH INC")
        );

        let primary_xml = r#"<edgarSubmission><formData><coverPage><reportCalendarOrQuarter><![CDATA[12-31-2025]]></reportCalendarOrQuarter></coverPage></formData></edgarSubmission>"#;
        assert_eq!(
            parse_primary_doc_xml(primary_xml).unwrap().period_of_report,
            NaiveDate::from_ymd_opt(2025, 12, 31)
        );
    }

    #[test]
    fn openfigi_validates_length_and_skips_malformed_empty_objects() {
        let cusips = vec!["92686J106".into(), "111111111".into()];
        assert!(parse_openfigi_response(&cusips, &json!([{}]), Utc::now()).is_err());
        let body = json!([{ "data": [{ "ticker": "VKT", "exchCode": "GR", "marketSector": "Equity", "securityType": "Common Stock" }] }, {}]);
        let m = parse_openfigi_response(&cusips, &body, Utc::now()).unwrap();
        assert_eq!(
            (m.len(), m[0].cusip.as_str(), m[0].ticker.as_deref()),
            (1, "92686J106", None)
        );
    }

    #[test]
    fn efts_empty_display_name_does_not_suppress_later_valid_hit() {
        let json = json!({ "hits": { "hits": [
            { "_source": { "ciks": ["0001263508"], "display_names": [""] } },
            { "_source": { "ciks": ["0001263508"], "display_names": ["BAKER BROS. ADVISORS LP (CIK 0001263508)"] } }
        ] } });
        let hits = parse_efts_manager_hits(&json, 10);
        assert_eq!(
            (hits.len(), hits[0].name.as_str()),
            (1, "BAKER BROS. ADVISORS LP")
        );
    }

    #[test]
    fn parse_13dg_document_summary_extracts_issuer_cusip_and_pct() {
        let sample = "SCHEDULE 13G\nUnder the Securities Exchange Act of 1934\nStructure Therapeutics Inc.\n(Name of Issuer)\nCommon Stock\n(Title of Class of Securities)\n86366E106\n(CUSIP Number)\nITEM 4. OWNERSHIP\n(b) Percent of class: 7.4%\n";
        let p = parse_13dg_document_summary(sample);
        assert_eq!(
            (
                p.subject_company.as_deref(),
                p.cusip.as_deref(),
                p.ownership_pct
            ),
            (
                Some("Structure Therapeutics Inc."),
                Some("86366E106"),
                Some(Decimal::from_str("7.4").unwrap())
            )
        );
    }
}

#[cfg(test)]
mod tests_13dg_parser {
    use super::*;
    use rust_decimal::dec;

    #[test]
    fn rejects_sec_prose_as_cusip_and_parses_spaced_and_exit_percentages() {
        let s1 = parse_13dg_document_summary(
            "Pursuant to Section13 and Exhibit99 of Schedule13G Item13d1b\n(Name of Issuer)\nExample Biotech Inc.\nPercent of class represented by amount in Row (9): 3.2 %\n",
        );
        assert_eq!((s1.cusip, s1.ownership_pct), (None, Some(dec!(3.2))));
        let s2 = parse_13dg_document_summary(
            "Acme Bio Corp.\n(Name of Issuer)\nCUSIP Number\n00462M107\nPercent of class represented by amount in Row (9): 7.4 %\n",
        );
        assert_eq!(
            (s2.cusip.as_deref(), s2.ownership_pct),
            (Some("00462M107"), Some(dec!(7.4)))
        );
    }
}
