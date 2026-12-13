//! Zero-key public API clients and offline JSON parsers for Phase 9C Feature #8
//! (Silent Conviction & Buildout Engine):
//! - OpenAlex (`https://api.openalex.org/works`) for IIT & Tier-1 academic velocity
//! - Public ATS job boards (Greenhouse, Lever, Ashby) for Commercial/CMC hiring
//! - USPTO PatentsView (`https://search.patentsview.org/api/v1/patent/`) for
//!   polymorph / crystalline / formulation patent lock-in signals

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate};
use reqwest::Client;
use serde_json::Value;
use tokio::sync::Mutex;
use url::Url;

use crate::domain::silent_conviction::{
    AcademicWorkRecord, AtsProvider, JobPostingRecord, PatentFilingRecord,
};
use crate::engine::silent_conviction::{classify_job_function, classify_patent_signal};
use crate::research_data::ResearchDataError;

const OPENALEX_BASE_URL: &str = "https://api.openalex.org";
const GREENHOUSE_BASE_URL: &str = "https://boards-api.greenhouse.io";
const LEVER_BASE_URL: &str = "https://api.lever.co";
const ASHBY_BASE_URL: &str = "https://api.ashbyhq.com";
const PATENTSVIEW_BASE_URL: &str = "https://search.patentsview.org/api/v1/patent/";

const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(250);
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; Silent Conviction Signals)";

// ---------------------------------------------------------------------------
// Date Parsing Helpers
// ---------------------------------------------------------------------------

fn parse_iso_date_prefix(raw: Option<&str>) -> Option<NaiveDate> {
    let s = raw?.trim();
    let prefix = s.get(..10)?;
    NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok()
}

fn is_safe_path_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.contains('/')
        && !segment.contains('\\')
        && !segment.contains("..")
        && !segment.contains('?')
        && !segment.contains('#')
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn parse_epoch_ms_date(ms: Option<i64>) -> Option<NaiveDate> {
    let millis = ms?;
    DateTime::from_timestamp_millis(millis).map(|dt| dt.date_naive())
}

fn is_clinical_or_translational_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const TERMS: &[&str] = &[
        "clinical trial",
        "phase 1",
        "phase 2",
        "phase 3",
        "phase i",
        "phase ii",
        "phase iii",
        "patients",
        "translational",
        "biomarker",
        "efficacy",
        "tolerability",
        "pharmacokinetics",
        "pharmacodynamics",
        "oncology",
        "randomized",
        "open-label",
        "cohort",
    ];
    TERMS.iter().any(|t| lower.contains(t))
}

// ---------------------------------------------------------------------------
// 1. OpenAlex Parser & Client
// ---------------------------------------------------------------------------

/// Offline parser for OpenAlex `/works` JSON responses.
#[must_use]
pub fn parse_openalex_works(json: &Value) -> Vec<AcademicWorkRecord> {
    let Some(results) = json.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut works = Vec::with_capacity(results.len());
    for item in results {
        let work_id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let title = item
            .get("display_name")
            .or_else(|| item.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if work_id.is_empty() && title.is_empty() {
            continue;
        }

        let publication_date =
            parse_iso_date_prefix(item.get("publication_date").and_then(Value::as_str));
        let publication_year = item
            .get("publication_year")
            .and_then(Value::as_i64)
            .and_then(|y| i32::try_from(y).ok());
        let cited_by_count = item
            .get("cited_by_count")
            .and_then(Value::as_u64)
            .and_then(|c| u32::try_from(c).ok())
            .unwrap_or(0);

        let mut inst_set = BTreeSet::new();
        if let Some(authorships) = item.get("authorships").and_then(Value::as_array) {
            for auth in authorships {
                if let Some(institutions) = auth.get("institutions").and_then(Value::as_array) {
                    for inst in institutions {
                        if let Some(name) = inst.get("display_name").and_then(Value::as_str) {
                            let trimmed = name.trim();
                            if !trimmed.is_empty() {
                                inst_set.insert(trimmed.to_string());
                            }
                        }
                    }
                }
            }
        }

        let source_url = item
            .get("doi")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                item.get("primary_location")
                    .and_then(|pl| pl.get("landing_page_url"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            })
            .or_else(|| (!work_id.is_empty()).then(|| work_id.clone()));

        let mut clinical = is_clinical_or_translational_text(&title);
        if !clinical && let Some(concepts) = item.get("concepts").and_then(Value::as_array) {
            clinical = concepts.iter().any(|c| {
                c.get("display_name")
                    .and_then(Value::as_str)
                    .is_some_and(is_clinical_or_translational_text)
            });
        }
        if !clinical && let Some(topics) = item.get("topics").and_then(Value::as_array) {
            clinical = topics.iter().any(|t| {
                t.get("display_name")
                    .and_then(Value::as_str)
                    .is_some_and(is_clinical_or_translational_text)
            });
        }

        works.push(AcademicWorkRecord {
            work_id,
            title,
            publication_date,
            publication_year,
            cited_by_count,
            institutions: inst_set.into_iter().collect(),
            source_url,
            is_clinical_or_translational: clinical,
        });
    }

    works
}

/// Rate-limited zero-key OpenAlex API client (`https://api.openalex.org/works`).
pub struct OpenAlexClient {
    client: Client,
    base_url: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for OpenAlexClient {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenAlexClient {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build reqwest client for OpenAlex");
        Self {
            client,
            base_url: OPENALEX_BASE_URL.to_string(),
            last_request: Mutex::new(None),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    async fn throttle(&self) {
        let mut guard = self.last_request.lock().await;
        if let Some(prev) = *guard {
            let elapsed = prev.elapsed();
            if elapsed < MIN_REQUEST_INTERVAL {
                tokio::time::sleep(MIN_REQUEST_INTERVAL - elapsed).await;
            }
        }
        *guard = Some(Instant::now());
    }

    /// Fetch academic works matching a drug/target/program search query.
    pub async fn fetch_works(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<AcademicWorkRecord>, ResearchDataError> {
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let per_page = limit.clamp(1, 50).to_string();
        let endpoint = format!("{}/works", self.base_url);
        let url = Url::parse_with_params(
            &endpoint,
            &[
                ("search", trimmed),
                ("per-page", per_page.as_str()),
                ("sort", "publication_date:desc"),
            ],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "openalex".into(),
            reason: format!("invalid URL: {e}"),
        })?;

        self.throttle().await;
        let resp = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "openalex".into(),
                reason: e.to_string(),
            })?;

        let json = decode_json_response(resp, "openalex").await?;
        Ok(parse_openalex_works(&json))
    }
}

// ---------------------------------------------------------------------------
// 2. Public ATS Job Board Parsers & Client (Greenhouse, Lever, Ashby)
// ---------------------------------------------------------------------------

/// Offline parser for Greenhouse public board JSON
/// (`GET https://boards-api.greenhouse.io/v1/boards/{token}/jobs`).
#[must_use]
pub fn parse_greenhouse_jobs(json: &Value) -> Vec<JobPostingRecord> {
    let Some(jobs) = json.get("jobs").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(jobs.len());
    for item in jobs {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        let external_id = item
            .get("id")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();

        let department = item
            .get("departments")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|d| d.get("name"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let location = item
            .get("location")
            .and_then(|l| l.get("name"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let posted_date = parse_iso_date_prefix(
            item.get("first_published")
                .or_else(|| item.get("updated_at"))
                .and_then(Value::as_str),
        );

        let url = item
            .get("absolute_url")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let category = classify_job_function(&title, department.as_deref());

        out.push(JobPostingRecord {
            external_id,
            title,
            department,
            location,
            posted_date,
            url,
            ats: AtsProvider::Greenhouse,
            category,
        });
    }
    out
}

/// Offline parser for Lever public postings JSON
/// (`GET https://api.lever.co/v0/postings/{site}?mode=json`).
#[must_use]
pub fn parse_lever_jobs(json: &Value) -> Vec<JobPostingRecord> {
    let Some(jobs) = json.as_array() else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(jobs.len());
    for item in jobs {
        let title = item
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        let external_id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        let categories = item.get("categories");
        let department = categories
            .and_then(|c| c.get("department").or_else(|| c.get("team")))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let location = categories
            .and_then(|c| c.get("location"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let posted_date = parse_epoch_ms_date(item.get("createdAt").and_then(Value::as_i64));
        let url = item
            .get("hostedUrl")
            .or_else(|| item.get("applyUrl"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let category = classify_job_function(&title, department.as_deref());

        out.push(JobPostingRecord {
            external_id,
            title,
            department,
            location,
            posted_date,
            url,
            ats: AtsProvider::Lever,
            category,
        });
    }
    out
}

/// Offline parser for Ashby public job board JSON
/// (`GET https://api.ashbyhq.com/posting-api/job-board/{board_name}`).
#[must_use]
pub fn parse_ashby_jobs(json: &Value) -> Vec<JobPostingRecord> {
    let Some(jobs) = json.get("jobs").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(jobs.len());
    for item in jobs {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        let external_id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        let department = item
            .get("department")
            .or_else(|| item.get("team"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let location = item
            .get("location")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let posted_date = parse_iso_date_prefix(
            item.get("publishedAt")
                .or_else(|| item.get("publishedDate"))
                .and_then(Value::as_str),
        );

        let url = item
            .get("jobUrl")
            .or_else(|| item.get("applyUrl"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let category = classify_job_function(&title, department.as_deref());

        out.push(JobPostingRecord {
            external_id,
            title,
            department,
            location,
            posted_date,
            url,
            ats: AtsProvider::Ashby,
            category,
        });
    }
    out
}

/// Rate-limited zero-key public ATS client for Greenhouse, Lever, and Ashby.
pub struct AtsJobBoardClient {
    client: Client,
    greenhouse_base_url: String,
    lever_base_url: String,
    ashby_base_url: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for AtsJobBoardClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AtsJobBoardClient {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build reqwest client for ATS boards");
        Self {
            client,
            greenhouse_base_url: GREENHOUSE_BASE_URL.to_string(),
            lever_base_url: LEVER_BASE_URL.to_string(),
            ashby_base_url: ASHBY_BASE_URL.to_string(),
            last_request: Mutex::new(None),
        }
    }

    pub fn with_base_urls(
        mut self,
        greenhouse: impl Into<String>,
        lever: impl Into<String>,
        ashby: impl Into<String>,
    ) -> Self {
        self.greenhouse_base_url = greenhouse.into().trim_end_matches('/').to_string();
        self.lever_base_url = lever.into().trim_end_matches('/').to_string();
        self.ashby_base_url = ashby.into().trim_end_matches('/').to_string();
        self
    }

    async fn throttle(&self) {
        let mut guard = self.last_request.lock().await;
        if let Some(prev) = *guard {
            let elapsed = prev.elapsed();
            if elapsed < MIN_REQUEST_INTERVAL {
                tokio::time::sleep(MIN_REQUEST_INTERVAL - elapsed).await;
            }
        }
        *guard = Some(Instant::now());
    }

    pub async fn fetch_greenhouse_jobs(
        &self,
        board_token: &str,
    ) -> Result<Vec<JobPostingRecord>, ResearchDataError> {
        let token = board_token.trim();
        if token.is_empty() {
            return Ok(Vec::new());
        }
        if !is_safe_path_segment(token) {
            return Err(ResearchDataError::FetchFailed {
                provider: "greenhouse".into(),
                reason: "invalid board token".into(),
            });
        }
        let url = Url::parse(&format!(
            "{}/v1/boards/{}/jobs",
            self.greenhouse_base_url, token
        ))
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "greenhouse".into(),
            reason: format!("invalid URL: {e}"),
        })?;
        self.throttle().await;
        let resp = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "greenhouse".into(),
                reason: e.to_string(),
            })?;
        let json = decode_json_response(resp, "greenhouse").await?;
        Ok(parse_greenhouse_jobs(&json))
    }

    pub async fn fetch_lever_jobs(
        &self,
        site: &str,
    ) -> Result<Vec<JobPostingRecord>, ResearchDataError> {
        let slug = site.trim();
        if slug.is_empty() {
            return Ok(Vec::new());
        }
        if !is_safe_path_segment(slug) {
            return Err(ResearchDataError::FetchFailed {
                provider: "lever".into(),
                reason: "invalid site identifier".into(),
            });
        }
        let url = Url::parse_with_params(
            &format!("{}/v0/postings/{}", self.lever_base_url, slug),
            &[("mode", "json")],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "lever".into(),
            reason: format!("invalid URL: {e}"),
        })?;
        self.throttle().await;
        let resp = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "lever".into(),
                reason: e.to_string(),
            })?;
        let json = decode_json_response(resp, "lever").await?;
        Ok(parse_lever_jobs(&json))
    }

    pub async fn fetch_ashby_jobs(
        &self,
        board_name: &str,
    ) -> Result<Vec<JobPostingRecord>, ResearchDataError> {
        let slug = board_name.trim();
        if slug.is_empty() {
            return Ok(Vec::new());
        }
        if !is_safe_path_segment(slug) {
            return Err(ResearchDataError::FetchFailed {
                provider: "ashby".into(),
                reason: "invalid board name".into(),
            });
        }
        let url = Url::parse(&format!(
            "{}/posting-api/job-board/{}",
            self.ashby_base_url, slug
        ))
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "ashby".into(),
            reason: format!("invalid URL: {e}"),
        })?;
        self.throttle().await;
        let resp = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "ashby".into(),
                reason: e.to_string(),
            })?;
        let json = decode_json_response(resp, "ashby").await?;
        Ok(parse_ashby_jobs(&json))
    }
}

// ---------------------------------------------------------------------------
// 3. USPTO PatentsView Parser & Client
// ---------------------------------------------------------------------------

/// Offline parser for USPTO PatentsView JSON responses (supports both v1
/// `search.patentsview.org` and legacy `api.patentsview.org` payload shapes).
#[must_use]
pub fn parse_patentsview_response(json: &Value) -> Vec<PatentFilingRecord> {
    let Some(patents) = json.get("patents").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(patents.len());
    for item in patents {
        let patent_number = item
            .get("patent_id")
            .or_else(|| item.get("patent_number"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let title = item
            .get("patent_title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if patent_number.is_empty() && title.is_empty() {
            continue;
        }

        let abstract_text = item
            .get("patent_abstract")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let assignee = item
            .get("assignees")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|a| a.get("assignee_organization"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let grant_date = parse_iso_date_prefix(item.get("patent_date").and_then(Value::as_str));

        let filing_date = item
            .get("application")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|app| app.get("filing_date").or_else(|| app.get("app_date")))
            .and_then(Value::as_str)
            .and_then(|s| parse_iso_date_prefix(Some(s)))
            .or_else(|| {
                parse_iso_date_prefix(
                    item.get("app_date")
                        .or_else(|| item.get("filing_date"))
                        .and_then(Value::as_str),
                )
            });

        let kind = classify_patent_signal(&title, abstract_text.as_deref());
        let url = (!patent_number.is_empty())
            .then(|| format!("https://patents.google.com/patent/US{patent_number}"));

        out.push(PatentFilingRecord {
            patent_number,
            title,
            abstract_text,
            assignee,
            filing_date,
            grant_date,
            kind,
            url,
        });
    }

    out
}

/// Rate-limited USPTO PatentsView client for polymorph / formulation / CMC
/// patent discovery.
pub struct UsptoPatentsViewClient {
    client: Client,
    base_url: String,
    api_key: Option<String>,
    last_request: Mutex<Option<Instant>>,
}

impl Default for UsptoPatentsViewClient {
    fn default() -> Self {
        Self::new()
    }
}

impl UsptoPatentsViewClient {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build reqwest client for USPTO PatentsView");
        Self {
            client,
            base_url: PATENTSVIEW_BASE_URL.to_string(),
            api_key: None,
            last_request: Mutex::new(None),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        let key = api_key.into();
        if !key.trim().is_empty() {
            self.api_key = Some(key);
        }
        self
    }

    async fn throttle(&self) {
        let mut guard = self.last_request.lock().await;
        if let Some(prev) = *guard {
            let elapsed = prev.elapsed();
            if elapsed < MIN_REQUEST_INTERVAL {
                tokio::time::sleep(MIN_REQUEST_INTERVAL - elapsed).await;
            }
        }
        *guard = Some(Instant::now());
    }

    /// Query PatentsView for patents matching a sponsor/assignee organization
    /// name and optional compound/program keyword.
    pub async fn fetch_patents(
        &self,
        assignee_org: &str,
        keyword: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PatentFilingRecord>, ResearchDataError> {
        let org = assignee_org.trim();
        if org.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let query_json = match keyword.map(str::trim).filter(|k| !k.is_empty()) {
            Some(kw) => serde_json::json!({
                "_and": [
                    {"_text_phrase": {"assignees.assignee_organization": org}},
                    {"_text_any": {"patent_title": kw}}
                ]
            }),
            None => serde_json::json!({
                "_text_phrase": {"assignees.assignee_organization": org}
            }),
        };
        let fields_json = serde_json::json!([
            "patent_id",
            "patent_title",
            "patent_abstract",
            "patent_date",
            "assignees.assignee_organization",
            "application.filing_date"
        ]);
        let options_json = serde_json::json!({
            "size": limit.clamp(1, 100)
        });

        let url = Url::parse_with_params(
            &self.base_url,
            &[
                ("q", query_json.to_string()),
                ("f", fields_json.to_string()),
                ("o", options_json.to_string()),
            ],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "uspto_patentsview".into(),
            reason: format!("invalid URL: {e}"),
        })?;

        self.throttle().await;
        let mut req = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(ref key) = self.api_key {
            req = req.header("X-Api-Key", key);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "uspto_patentsview".into(),
                reason: e.to_string(),
            })?;
        let json = decode_json_response(resp, "uspto_patentsview").await?;
        Ok(parse_patentsview_response(&json))
    }
}

async fn decode_json_response(
    resp: reqwest::Response,
    provider: &str,
) -> Result<Value, ResearchDataError> {
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(ResearchDataError::NotFound {
            provider: provider.to_string(),
            resource: resp.url().to_string(),
        });
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(ResearchDataError::ProviderUnavailable(format!(
            "{provider} rate limited (HTTP 429)"
        )));
    }
    if !status.is_success() {
        return Err(ResearchDataError::FetchFailed {
            provider: provider.to_string(),
            reason: format!("HTTP {status}"),
        });
    }
    resp.json::<Value>()
        .await
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: provider.to_string(),
            reason: format!("invalid JSON: {e}"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::silent_conviction::{
        ConvictionTier, JobFunctionCategory, PatentSignalKind, SilentConvictionInput,
    };
    use crate::engine::silent_conviction::evaluate_silent_conviction;
    use rust_decimal::dec;
    use serde_json::json;

    #[test]
    fn openalex_fixture_parses_institutions_dates_and_clinical_flag() {
        let fixture = json!({
            "results": [
                {
                    "id": "https://openalex.org/W4390011223",
                    "display_name": "Phase 2 Biomarker Correlates of XYZ-101 in Solid Tumors",
                    "publication_date": "2026-03-14",
                    "publication_year": 2026,
                    "cited_by_count": 18,
                    "doi": "https://doi.org/10.1000/xyz101",
                    "authorships": [
                        {
                            "institutions": [
                                {"display_name": "MD Anderson Cancer Center"},
                                {"display_name": "Memorial Sloan Kettering Cancer Center"}
                            ]
                        },
                        {
                            "institutions": [
                                {"display_name": "MD Anderson Cancer Center"}
                            ]
                        }
                    ],
                    "concepts": [
                        {"display_name": "Oncology"}
                    ]
                },
                {
                    "id": "https://openalex.org/W4390011999",
                    "display_name": "Structural Crystallography of Target Z",
                    "publication_date": "2025-02-01",
                    "publication_year": 2025,
                    "cited_by_count": 5,
                    "authorships": [
                        {
                            "institutions": [
                                {"display_name": "Stanford University"}
                            ]
                        }
                    ]
                }
            ]
        });

        let works = parse_openalex_works(&fixture);
        assert_eq!(works.len(), 2);
        assert_eq!(works[0].work_id, "https://openalex.org/W4390011223");
        assert_eq!(
            works[0].publication_date,
            NaiveDate::from_ymd_opt(2026, 3, 14)
        );
        assert_eq!(works[0].cited_by_count, 18);
        assert_eq!(works[0].institutions.len(), 2);
        assert!(works[0].is_clinical_or_translational);
        assert!(!works[1].is_clinical_or_translational);
    }

    #[test]
    fn greenhouse_lever_and_ashby_fixtures_classify_biotech_roles() {
        let gh_fixture = json!({
            "jobs": [
                {
                    "id": 7001234,
                    "title": "VP, Commercial Launch & Market Access",
                    "departments": [{"name": "Commercial"}],
                    "location": {"name": "Boston, MA"},
                    "first_published": "2026-05-01T14:20:00Z",
                    "absolute_url": "https://boards.greenhouse.io/apexbio/jobs/7001234"
                },
                {
                    "id": 7001235,
                    "title": "Senior Director, Drug Product CMC",
                    "departments": [{"name": "Technical Operations"}],
                    "location": {"name": "Cambridge, MA"},
                    "updated_at": "2026-05-10T09:00:00Z",
                    "absolute_url": "https://boards.greenhouse.io/apexbio/jobs/7001235"
                }
            ]
        });
        let gh_jobs = parse_greenhouse_jobs(&gh_fixture);
        assert_eq!(gh_jobs.len(), 2);
        assert_eq!(gh_jobs[0].ats, AtsProvider::Greenhouse);
        assert_eq!(gh_jobs[0].category, JobFunctionCategory::CommercialLaunch);
        assert_eq!(gh_jobs[1].category, JobFunctionCategory::CmcManufacturing);
        assert_eq!(gh_jobs[0].posted_date, NaiveDate::from_ymd_opt(2026, 5, 1));

        // 2026-05-15T00:00:00Z in epoch ms = 1778803200000
        let lever_fixture = json!([
            {
                "id": "lev-001",
                "text": "Senior Medical Science Liaison (Oncology)",
                "categories": {
                    "department": "Medical Affairs",
                    "location": "Remote - US"
                },
                "createdAt": 1778803200000_i64,
                "hostedUrl": "https://jobs.lever.co/apexbio/lev-001"
            }
        ]);
        let lever_jobs = parse_lever_jobs(&lever_fixture);
        assert_eq!(lever_jobs.len(), 1);
        assert_eq!(lever_jobs[0].ats, AtsProvider::Lever);
        assert_eq!(
            lever_jobs[0].category,
            JobFunctionCategory::RegulatoryMedicalAffairs
        );
        assert_eq!(
            lever_jobs[0].posted_date,
            NaiveDate::from_ymd_opt(2026, 5, 15)
        );

        let ashby_fixture = json!({
            "jobs": [
                {
                    "id": "ash-99",
                    "title": "Principal Scientist, Translational Immunology",
                    "department": "Research & Development",
                    "location": "South San Francisco, CA",
                    "publishedAt": "2026-04-20T18:30:00.000Z",
                    "jobUrl": "https://jobs.ashbyhq.com/apexbio/ash-99"
                }
            ]
        });
        let ashby_jobs = parse_ashby_jobs(&ashby_fixture);
        assert_eq!(ashby_jobs.len(), 1);
        assert_eq!(ashby_jobs[0].ats, AtsProvider::Ashby);
        assert_eq!(
            ashby_jobs[0].category,
            JobFunctionCategory::ResearchDevelopment
        );
        assert_eq!(
            ashby_jobs[0].posted_date,
            NaiveDate::from_ymd_opt(2026, 4, 20)
        );
    }

    #[test]
    fn patentsview_v1_and_legacy_fixtures_classify_cmc_lockin() {
        let fixture = json!({
            "patents": [
                {
                    "patent_id": "12111222",
                    "patent_title": "Crystalline Polymorph Form A of XYZ-101",
                    "patent_abstract": "Solid-state crystalline form characterized by XRPD peaks.",
                    "patent_date": "2026-02-10",
                    "assignees": [{"assignee_organization": "Apex Bio, Inc."}],
                    "application": [{"filing_date": "2024-10-05"}]
                },
                {
                    "patent_number": "12111333",
                    "patent_title": "Oral Tablet Formulation and Dosing Regimen of XYZ-101",
                    "patent_abstract": "Extended-release pharmaceutical composition for once-daily dosing.",
                    "patent_date": "2026-04-01",
                    "app_date": "2025-01-12",
                    "assignees": [{"assignee_organization": "Apex Bio, Inc."}]
                }
            ]
        });

        let patents = parse_patentsview_response(&fixture);
        assert_eq!(patents.len(), 2);
        assert_eq!(patents[0].patent_number, "12111222");
        assert_eq!(patents[0].kind, PatentSignalKind::PolymorphCrystalline);
        assert_eq!(patents[0].filing_date, NaiveDate::from_ymd_opt(2024, 10, 5));
        assert_eq!(patents[1].patent_number, "12111333");
        assert_eq!(patents[1].kind, PatentSignalKind::FormulationDosing);
        assert_eq!(patents[1].filing_date, NaiveDate::from_ymd_opt(2025, 1, 12));
    }

    #[test]
    fn end_to_end_parsed_fixtures_feed_engine_cleanly() {
        let works = parse_openalex_works(&json!({
            "results": [
                {
                    "id": "https://openalex.org/W1",
                    "display_name": "Phase 2 Biomarker Analysis of XYZ-101",
                    "publication_date": "2026-03-01",
                    "publication_year": 2026,
                    "cited_by_count": 12,
                    "authorships": [{"institutions": [{"display_name": "Dana-Farber Cancer Institute"}]}]
                },
                {
                    "id": "https://openalex.org/W2",
                    "display_name": "Clinical Activity of XYZ-101 in Refractory Cohort",
                    "publication_date": "2026-04-15",
                    "publication_year": 2026,
                    "cited_by_count": 8,
                    "authorships": [{"institutions": [{"display_name": "Mayo Clinic"}]}]
                }
            ]
        }));
        let mut jobs = parse_greenhouse_jobs(&json!({
            "jobs": [
                {"id": 1, "title": "VP Commercial Launch", "departments": [{"name": "Commercial"}], "first_published": "2026-05-01T00:00:00Z"},
                {"id": 2, "title": "Director Market Access", "departments": [{"name": "Commercial"}], "first_published": "2026-05-02T00:00:00Z"},
                {"id": 3, "title": "Director GMP Manufacturing CMC", "departments": [{"name": "Tech Ops"}], "first_published": "2026-05-03T00:00:00Z"}
            ]
        }));
        jobs.extend(parse_ashby_jobs(&json!({
            "jobs": [
                {"id": "a1", "title": "Research Scientist", "department": "R&D", "publishedAt": "2026-05-04T00:00:00Z"}
            ]
        })));
        let patents = parse_patentsview_response(&json!({
            "patents": [
                {
                    "patent_id": "12345678",
                    "patent_title": "Crystalline Form B of XYZ-101",
                    "patent_date": "2026-03-10",
                    "application": [{"filing_date": "2025-04-01"}]
                }
            ]
        }));

        let report = evaluate_silent_conviction(&SilentConvictionInput {
            program_name: "XYZ-101".into(),
            sponsor_name: "Apex Bio".into(),
            as_of_date: NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
            pivotal_readout_date: NaiveDate::from_ymd_opt(2026, 11, 15),
            trials: vec![],
            trial_deltas: vec![],
            academic_works: works,
            job_postings: jobs,
            patents,
        });

        assert_eq!(report.tier, ConvictionTier::QuietAccumulation);
        assert_eq!(report.conviction_score, dec!(64.70));
        assert_eq!(report.bullish_signal_count, 3);
    }

    #[test]
    fn parsers_handle_empty_and_malformed_json_gracefully() {
        assert!(parse_openalex_works(&json!({})).is_empty());
        assert!(parse_greenhouse_jobs(&json!({})).is_empty());
        assert!(parse_lever_jobs(&json!({"not": "an array"})).is_empty());
        assert!(parse_ashby_jobs(&json!({})).is_empty());
        assert!(parse_patentsview_response(&json!({})).is_empty());
    }

    #[test]
    fn parse_iso_date_prefix_handles_multibyte_utf8_without_panicking() {
        assert_eq!(
            parse_iso_date_prefix(Some("2026-05-01T00:00:00Z")),
            NaiveDate::from_ymd_opt(2026, 5, 1)
        );
        assert_eq!(parse_iso_date_prefix(Some("日本語テスト2026-05-01")), None);
        assert_eq!(parse_iso_date_prefix(Some("2026-é-01-extra")), None);
    }

    #[test]
    fn path_segment_validator_rejects_traversal_and_query_injection() {
        assert!(is_safe_path_segment("apex-bio_1.2"));
        assert!(!is_safe_path_segment("../admin"));
        assert!(!is_safe_path_segment("foo/bar"));
        assert!(!is_safe_path_segment("foo\\bar"));
        assert!(!is_safe_path_segment("foo?bar=1"));
        assert!(!is_safe_path_segment("foo#frag"));
        assert!(!is_safe_path_segment(""));
    }
}
