//! Free ClinicalTrials.gov API v2 provider (`clinicaltrials.gov/api/v2/studies`)
//! for sponsor/keyword study discovery and selective NCT trial syncing.
//!
//! All JSON and partial-date parsing lives in pure helper functions so every
//! edge case is unit-tested offline.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::str::FromStr;
use std::time::{Duration, Instant};

use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, USER_AGENT};
use rust_decimal::Decimal;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::domain::clinical_evidence::{CtGovResultReadout, ReadoutArmResult, ReadoutEndpointType};
use crate::domain::research::{
    ClinicalTrialSearchHit, DatePrecision, LandscapeQuery, TrialArmGroup, TrialOutcome,
    TrialProtocolDetails, month_end, normalize_nct_id,
};
use crate::domain::safety_forensics::{ArmSafetySlice, TrialSafetyProfile};
use crate::engine::protocol_forensics::is_us_eu_country;
use crate::engine::safety_forensics::extract_dose_from_label;
use crate::ids::ClinicalTrialId;
use crate::research_data::{
    BoxFuture, ClinicalTrialsProvider, ResearchDataError, StudyResultsBundle,
};

const STUDIES_API_BASE: &str = "https://clinicaltrials.gov/api/v2/studies";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(200);
const DEFAULT_USER_AGENT: &str = "Tome/0.1 (+https://github.com/JoaoLuis00/Tome)";
const MAX_PAGE_SIZE: usize = 50;
const STUDY_FIELDS: &str = "protocolSection.identificationModule.nctId,protocolSection.identificationModule.briefTitle,protocolSection.identificationModule.officialTitle,protocolSection.identificationModule.acronym,protocolSection.sponsorCollaboratorsModule.leadSponsor,protocolSection.sponsorCollaboratorsModule.collaborators,protocolSection.statusModule.overallStatus,protocolSection.statusModule.startDateStruct,protocolSection.statusModule.primaryCompletionDateStruct,protocolSection.statusModule.completionDateStruct,protocolSection.statusModule.lastUpdatePostDateStruct,protocolSection.statusModule.whyStopped,protocolSection.oversightModule,protocolSection.designModule,protocolSection.conditionsModule.conditions,protocolSection.armsInterventionsModule,protocolSection.outcomesModule,protocolSection.eligibilityModule,protocolSection.contactsLocationsModule.locations,hasResults";
const RESULTS_FIELDS: &str = "protocolSection.statusModule.resultsFirstPostDateStruct,hasResults,resultsSection.participantFlowModule,resultsSection.baselineCharacteristicsModule,resultsSection.outcomeMeasuresModule,resultsSection.adverseEventsModule";
const MAX_ELIGIBILITY_CRITERIA_CHARS: usize = 16_000;

/// Rate-limited ClinicalTrials.gov v2 HTTP client implementing `ClinicalTrialsProvider`.
pub struct ClinicalTrialsGovProvider {
    client: reqwest::Client,
    last_request: Mutex<Option<Instant>>,
}

impl Default for ClinicalTrialsGovProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ClinicalTrialsGovProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("failed to construct reqwest HTTP client");
        Self {
            client,
            last_request: Mutex::new(None),
        }
    }

    async fn wait_rate_limit(&self) {
        let mut last = self.last_request.lock().await;
        if let Some(prev) = *last {
            let elapsed = prev.elapsed();
            if elapsed < MIN_REQUEST_INTERVAL {
                tokio::time::sleep(MIN_REQUEST_INTERVAL - elapsed).await;
            }
        }
        *last = Some(Instant::now());
    }

    fn default_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_USER_AGENT));
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers
    }

    async fn fetch_json(
        &self,
        url: &str,
        query_params: &[(&str, String)],
    ) -> Result<Value, ResearchDataError> {
        self.wait_rate_limit().await;

        let full_url = build_url_with_params(url, query_params);
        let req = self.client.get(&full_url).headers(Self::default_headers());

        let resp = req
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "clinicaltrials_gov".into(),
                reason: format!("request to {url} failed: {e}"),
            })?;

        let status = resp.status();
        if status.as_u16() == 404 {
            return Err(ResearchDataError::NotFound {
                provider: "clinicaltrials_gov".into(),
                resource: url.to_string(),
            });
        }
        if status.as_u16() == 429 {
            return Err(ResearchDataError::FetchFailed {
                provider: "clinicaltrials_gov".into(),
                reason: "ClinicalTrials.gov rate limit exceeded (HTTP 429); retry shortly".into(),
            });
        }
        if !status.is_success() {
            return Err(ResearchDataError::FetchFailed {
                provider: "clinicaltrials_gov".into(),
                reason: format!("ClinicalTrials.gov returned HTTP {}", status.as_u16()),
            });
        }

        resp.json::<Value>()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "clinicaltrials_gov".into(),
                reason: format!("failed to decode ClinicalTrials.gov JSON: {e}"),
            })
    }
}

impl ClinicalTrialsProvider for ClinicalTrialsGovProvider {
    fn provider_key(&self) -> &'static str {
        "clinicaltrials_gov"
    }

    fn search_studies<'a>(
        &'a self,
        query: &'a str,
        sponsor: Option<&'a str>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        let q = query.trim().to_string();
        let spons = sponsor.map(str::trim).unwrap_or("").to_string();
        let page_size = if limit == 0 {
            20
        } else {
            limit.min(MAX_PAGE_SIZE)
        };

        Box::pin(async move {
            if q.is_empty() && spons.is_empty() {
                return Ok(Vec::new());
            }

            // If the user typed a single NCT ID into the search box, fetch it directly so exact
            // NCT lookups always return the study immediately.
            if spons.is_empty()
                && let Ok(nct) = normalize_nct_id(&q)
            {
                return match self.fetch_study(&nct).await {
                    Ok(hit) => Ok(vec![hit]),
                    Err(ResearchDataError::NotFound { .. }) => Ok(Vec::new()),
                    Err(e) => Err(e),
                };
            }

            let mut params: Vec<(&str, String)> = vec![
                ("pageSize", page_size.to_string()),
                ("sort", "LastUpdatePostDate:desc".to_string()),
                ("fields", STUDY_FIELDS.to_string()),
            ];
            if !spons.is_empty() {
                params.push(("query.spons", spons));
            }
            if !q.is_empty() {
                params.push(("query.term", q));
            }

            let json = self.fetch_json(STUDIES_API_BASE, &params).await?;
            parse_search_response_json(&json)
        })
    }

    fn fetch_study<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<ClinicalTrialSearchHit, ResearchDataError>> {
        let raw = nct_id.to_string();
        Box::pin(async move {
            let normalized =
                normalize_nct_id(&raw).map_err(|reason| ResearchDataError::FetchFailed {
                    provider: "clinicaltrials_gov".into(),
                    reason,
                })?;
            let url = format!("{STUDIES_API_BASE}/{normalized}");
            let params = [("fields", STUDY_FIELDS.to_string())];
            let json = self.fetch_json(&url, &params).await.map_err(|e| match e {
                ResearchDataError::NotFound { provider, .. } => ResearchDataError::NotFound {
                    provider,
                    resource: normalized.clone(),
                },
                other => other,
            })?;
            parse_study_json(&json)
        })
    }

    fn search_landscape<'a>(
        &'a self,
        query: &'a LandscapeQuery,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        let q = query.clone();
        Box::pin(async move {
            let params = build_landscape_query_params(&q);
            if params.is_empty() {
                return Ok(Vec::new());
            }
            let json = self.fetch_json(STUDIES_API_BASE, &params).await?;
            parse_search_response_json(&json)
        })
    }

    fn fetch_study_results<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<CtGovResultReadout>, ResearchDataError>> {
        let raw = nct_id.to_string();
        Box::pin(async move {
            let normalized =
                normalize_nct_id(&raw).map_err(|reason| ResearchDataError::FetchFailed {
                    provider: "clinicaltrials_gov".into(),
                    reason,
                })?;
            let url = format!("{STUDIES_API_BASE}/{normalized}");
            let params = [("fields", RESULTS_FIELDS.to_string())];
            let json = self.fetch_json(&url, &params).await.map_err(|e| match e {
                ResearchDataError::NotFound { provider, .. } => ResearchDataError::NotFound {
                    provider,
                    resource: normalized.clone(),
                },
                other => other,
            })?;
            Ok(parse_study_results_json(&json))
        })
    }

    fn fetch_study_results_bundle<'a>(
        &'a self,
        trial_id: ClinicalTrialId,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<StudyResultsBundle, ResearchDataError>> {
        let raw = nct_id.to_string();
        Box::pin(async move {
            let normalized =
                normalize_nct_id(&raw).map_err(|reason| ResearchDataError::FetchFailed {
                    provider: "clinicaltrials_gov".into(),
                    reason,
                })?;
            let url = format!("{STUDIES_API_BASE}/{normalized}");
            let params = [("fields", RESULTS_FIELDS.to_string())];
            let json = self.fetch_json(&url, &params).await.map_err(|e| match e {
                ResearchDataError::NotFound { provider, .. } => ResearchDataError::NotFound {
                    provider,
                    resource: normalized.clone(),
                },
                other => other,
            })?;
            let readouts = parse_study_results_json(&json);
            let safety = parse_study_safety_profile_json(&json, trial_id, &normalized, Utc::now());
            Ok((readouts, safety))
        })
    }

    fn search_trial_inflections<'a>(
        &'a self,
        today: NaiveDate,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        Box::pin(async move {
            let (win_params, start_params) = build_inflection_query_params(today, limit);
            let mut seen = std::collections::HashSet::new();
            let mut combined = Vec::new();
            for params in [win_params, start_params] {
                let json = self.fetch_json(STUDIES_API_BASE, &params).await?;
                for hit in parse_search_response_json(&json)? {
                    if seen.insert(hit.nct_id.clone()) {
                        combined.push(hit);
                    }
                }
            }
            Ok(combined)
        })
    }
}

pub(crate) type CtGovQueryParams = Vec<(&'static str, String)>;

pub(crate) fn build_inflection_query_params(
    today: NaiveDate,
    limit: usize,
) -> (CtGovQueryParams, CtGovQueryParams) {
    let page_size = limit.clamp(10, MAX_PAGE_SIZE);
    let win_start = today + ChronoDuration::days(90);
    let win_end = today + ChronoDuration::days(365);
    let recent_start = today - ChronoDuration::days(180);

    let win_params = vec![
        ("pageSize", page_size.to_string()),
        ("sort", "LastUpdatePostDate:desc".to_string()),
        ("fields", STUDY_FIELDS.to_string()),
        (
            "filter.overallStatus",
            "RECRUITING,ACTIVE_NOT_RECRUITING,NOT_YET_RECRUITING".to_string(),
        ),
        (
            "filter.advanced",
            format!(
                "AREA[LeadSponsorClass]INDUSTRY AND AREA[Phase](PHASE2 OR PHASE3) AND AREA[PrimaryCompletionDate]RANGE[{win_start},{win_end}]"
            ),
        ),
    ];

    let start_params = vec![
        ("pageSize", page_size.to_string()),
        ("sort", "LastUpdatePostDate:desc".to_string()),
        ("fields", STUDY_FIELDS.to_string()),
        (
            "filter.overallStatus",
            "RECRUITING,ACTIVE_NOT_RECRUITING,NOT_YET_RECRUITING".to_string(),
        ),
        (
            "filter.advanced",
            format!(
                "AREA[LeadSponsorClass]INDUSTRY AND AREA[Phase](PHASE2 OR PHASE3) AND AREA[DesignAllocation]RANDOMIZED AND AREA[StartDate]RANGE[{recent_start},MAX]"
            ),
        ),
    ];

    (win_params, start_params)
}

pub(crate) fn build_landscape_query_params(query: &LandscapeQuery) -> Vec<(&'static str, String)> {
    let cond = query.condition.trim();
    let terms = query.terms.trim();
    if cond.is_empty() && terms.is_empty() {
        return Vec::new();
    }
    let page_size = if query.limit == 0 {
        40
    } else {
        query.limit.min(MAX_PAGE_SIZE)
    };
    let mut params: Vec<(&'static str, String)> = vec![
        ("pageSize", page_size.to_string()),
        ("sort", "LastUpdatePostDate:desc".to_string()),
        ("fields", STUDY_FIELDS.to_string()),
    ];
    if !cond.is_empty() {
        params.push(("query.cond", cond.to_string()));
    }
    if !terms.is_empty() {
        params.push(("query.term", terms.to_string()));
    }
    if !query.statuses.is_empty() {
        let joined = query
            .statuses
            .iter()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        if !joined.is_empty() {
            params.push(("filter.overallStatus", joined));
        }
    }
    if !query.phases.is_empty() {
        let mapped: Vec<&str> = query
            .phases
            .iter()
            .filter_map(|p| match p.trim().to_ascii_uppercase().as_str() {
                "EARLY_PHASE1" | "EARLY_PHASE_1" | "EARLY PHASE 1" => Some("EARLY_PHASE1"),
                "PHASE1" | "PHASE 1" | "1" => Some("PHASE1"),
                "PHASE2" | "PHASE 2" | "2" => Some("PHASE2"),
                "PHASE3" | "PHASE 3" | "3" => Some("PHASE3"),
                "PHASE4" | "PHASE 4" | "4" => Some("PHASE4"),
                "NA" | "N/A" => Some("NA"),
                _ => None,
            })
            .collect();
        if !mapped.is_empty() {
            params.push((
                "filter.advanced",
                format!("AREA[Phase]({})", mapped.join(" OR ")),
            ));
        }
    }
    params
}

/// Builds a URL with RFC-3986 percent-encoded query parameters without requiring
/// extra `reqwest` feature flags.
fn build_url_with_params(base: &str, params: &[(&str, String)]) -> String {
    if params.is_empty() {
        return base.to_string();
    }
    let mut out = String::from(base);
    out.push('?');
    for (i, (k, v)) in params.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        percent_encode_into(k, &mut out);
        out.push('=');
        percent_encode_into(v, &mut out);
    }
    out
}

fn percent_encode_into(raw: &str, out: &mut String) {
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
}

/// Parses a ClinicalTrials.gov v2 date string (`YYYY-MM-DD`, `YYYY-MM`, or `YYYY`)
/// into a canonical `NaiveDate` (snapping partial dates to month-end / year-end)
/// paired with its `DatePrecision`.
pub(crate) fn parse_ctgov_date(raw: &str) -> Option<(NaiveDate, DatePrecision)> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let parts: Vec<&str> = s.split('-').collect();
    match parts.as_slice() {
        [y_str, m_str, d_str]
            if y_str.len() == 4
                && y_str.bytes().all(|b| b.is_ascii_digit())
                && (1..=2).contains(&m_str.len())
                && m_str.bytes().all(|b| b.is_ascii_digit())
                && (1..=2).contains(&d_str.len())
                && d_str.bytes().all(|b| b.is_ascii_digit()) =>
        {
            let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
            Some((d, DatePrecision::Exact))
        }
        [y_str, m_str]
            if y_str.len() == 4
                && y_str.bytes().all(|b| b.is_ascii_digit())
                && (1..=2).contains(&m_str.len())
                && m_str.bytes().all(|b| b.is_ascii_digit()) =>
        {
            let y = y_str.parse::<i32>().ok()?;
            let m = m_str.parse::<u32>().ok()?;
            Some((month_end(y, m)?, DatePrecision::Month))
        }
        [y_str] if y_str.len() == 4 && y_str.bytes().all(|b| b.is_ascii_digit()) => {
            let y = y_str.parse::<i32>().ok()?;
            Some((NaiveDate::from_ymd_opt(y, 12, 31)?, DatePrecision::Year))
        }
        _ => None,
    }
}

pub(crate) fn format_ctgov_phases(phases: &[String]) -> String {
    let formatted: Vec<String> = phases
        .iter()
        .filter_map(|p| {
            let trimmed = p.trim();
            if trimmed.is_empty() {
                return None;
            }
            let mapped = match trimmed.to_ascii_uppercase().as_str() {
                "EARLY_PHASE1" => "Early Phase 1",
                "PHASE1" => "Phase 1",
                "PHASE2" => "Phase 2",
                "PHASE3" => "Phase 3",
                "PHASE4" => "Phase 4",
                "NA" | "NOT_APPLICABLE" => "N/A",
                _ => trimmed,
            };
            Some(mapped.to_string())
        })
        .collect();
    formatted.join(" / ")
}

pub(crate) fn parse_study_json(study: &Value) -> Result<ClinicalTrialSearchHit, ResearchDataError> {
    let protocol = study
        .get("protocolSection")
        .ok_or_else(|| ResearchDataError::FetchFailed {
            provider: "clinicaltrials_gov".into(),
            reason: "missing protocolSection in ClinicalTrials.gov study payload".into(),
        })?;

    let ident = protocol.get("identificationModule");
    let raw_nct = ident
        .and_then(|m| m.get("nctId"))
        .and_then(Value::as_str)
        .ok_or_else(|| ResearchDataError::FetchFailed {
            provider: "clinicaltrials_gov".into(),
            reason: "missing identificationModule.nctId in study payload".into(),
        })?;
    let nct_id = normalize_nct_id(raw_nct).map_err(|reason| ResearchDataError::FetchFailed {
        provider: "clinicaltrials_gov".into(),
        reason,
    })?;

    let brief_title = ident
        .and_then(|m| {
            m.get("briefTitle")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    m.get("officialTitle")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
        })
        .unwrap_or("")
        .to_string();

    let acronym = opt_trimmed_str(ident.and_then(|m| m.get("acronym")));

    let sponsor_mod = protocol.get("sponsorCollaboratorsModule");
    let lead_sponsor = sponsor_mod.and_then(|m| m.get("leadSponsor"));
    let sponsor = lead_sponsor
        .and_then(|s| s.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let sponsor_class = opt_trimmed_str(lead_sponsor.and_then(|s| s.get("class")));
    let collaborators: Vec<String> = sponsor_mod
        .and_then(|m| m.get("collaborators"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| opt_trimmed_str(c.get("name")))
                .collect()
        })
        .unwrap_or_default();

    let status_mod = protocol.get("statusModule");
    let overall_status = status_mod
        .and_then(|m| m.get("overallStatus"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let start_date = status_mod
        .and_then(|m| m.get("startDateStruct"))
        .and_then(|d| d.get("date"))
        .and_then(Value::as_str)
        .and_then(parse_ctgov_date)
        .map(|(d, _)| d);

    let primary_completion = status_mod
        .and_then(|m| m.get("primaryCompletionDateStruct"))
        .and_then(|d| d.get("date"))
        .and_then(Value::as_str)
        .and_then(parse_ctgov_date);

    let completion_date = status_mod
        .and_then(|m| m.get("completionDateStruct"))
        .and_then(|d| d.get("date"))
        .and_then(Value::as_str)
        .and_then(parse_ctgov_date)
        .map(|(d, _)| d);

    let last_update_post_date = status_mod
        .and_then(|m| m.get("lastUpdatePostDateStruct"))
        .and_then(|d| d.get("date"))
        .and_then(Value::as_str)
        .and_then(parse_ctgov_date)
        .map(|(d, _)| d);

    let why_stopped = opt_trimmed_str(status_mod.and_then(|m| m.get("whyStopped")));
    let has_results = study
        .get("hasResults")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let design_mod = protocol.get("designModule");
    let study_type = opt_trimmed_str(design_mod.and_then(|m| m.get("studyType")));
    let design_info = design_mod.and_then(|m| m.get("designInfo"));
    let allocation = opt_trimmed_str(design_info.and_then(|d| d.get("allocation")));
    let intervention_model = opt_trimmed_str(design_info.and_then(|d| d.get("interventionModel")));
    let primary_purpose = opt_trimmed_str(design_info.and_then(|d| d.get("primaryPurpose")));
    let masking_info = design_info.and_then(|d| d.get("maskingInfo"));
    let masking = opt_trimmed_str(masking_info.and_then(|m| m.get("masking")));
    let masked_roles: Vec<String> = masking_info
        .and_then(|m| m.get("whoMasked"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| opt_trimmed_str(Some(v)))
                .collect()
        })
        .unwrap_or_default();

    let raw_phases: Vec<String> = design_mod
        .and_then(|m| m.get("phases"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let phase = format_ctgov_phases(&raw_phases);

    let enrollment_info = design_mod.and_then(|m| m.get("enrollmentInfo"));
    let enrollment = enrollment_info
        .and_then(|e| e.get("count"))
        .and_then(Value::as_i64);
    let enrollment_type = opt_trimmed_str(enrollment_info.and_then(|e| e.get("type")));

    let conditions: Vec<String> = protocol
        .get("conditionsModule")
        .and_then(|m| m.get("conditions"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let arms_mod = protocol.get("armsInterventionsModule");
    let mut interventions: Vec<String> = Vec::new();
    let mut intervention_descriptions: Vec<String> = Vec::new();
    if let Some(arr) = arms_mod
        .and_then(|m| m.get("interventions"))
        .and_then(Value::as_array)
    {
        for item in arr {
            if let Some(name) = item.get("name").and_then(Value::as_str) {
                let cleaned = name.trim();
                if !cleaned.is_empty()
                    && !interventions
                        .iter()
                        .any(|x| x.eq_ignore_ascii_case(cleaned))
                {
                    interventions.push(cleaned.to_string());
                }
                if let Some(desc) = opt_trimmed_str(item.get("description")) {
                    let combined = if cleaned.is_empty() {
                        truncate_chars(&desc, 500)
                    } else {
                        truncate_chars(&format!("{cleaned}: {desc}"), 500)
                    };
                    if intervention_descriptions.len() < 12 {
                        intervention_descriptions.push(combined);
                    }
                }
            }
        }
    }

    let arm_groups: Vec<TrialArmGroup> = arms_mod
        .and_then(|m| m.get("armGroups"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let label = opt_trimmed_str(item.get("label"))?;
                    let arm_type = opt_trimmed_str(item.get("type"));
                    let description = opt_trimmed_str(item.get("description"));
                    let intervention_names = item
                        .get("interventionNames")
                        .and_then(Value::as_array)
                        .map(|names| {
                            names
                                .iter()
                                .filter_map(|v| opt_trimmed_str(Some(v)))
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(TrialArmGroup {
                        label,
                        arm_type,
                        description,
                        intervention_names,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let outcomes_mod = protocol.get("outcomesModule");
    let primary_outcomes = parse_outcomes(outcomes_mod.and_then(|m| m.get("primaryOutcomes")));
    let secondary_outcomes = parse_outcomes(outcomes_mod.and_then(|m| m.get("secondaryOutcomes")));

    let elig_mod = protocol.get("eligibilityModule");
    let eligibility_sex = opt_trimmed_str(elig_mod.and_then(|m| m.get("sex")));
    let eligibility_min_age = opt_trimmed_str(elig_mod.and_then(|m| m.get("minimumAge")));
    let eligibility_max_age = opt_trimmed_str(elig_mod.and_then(|m| m.get("maximumAge")));
    let healthy_volunteers = elig_mod
        .and_then(|m| m.get("healthyVolunteers"))
        .and_then(Value::as_bool);
    let eligibility_criteria = opt_trimmed_str(elig_mod.and_then(|m| m.get("eligibilityCriteria")))
        .map(|s| truncate_chars(&s, MAX_ELIGIBILITY_CRITERIA_CHARS));

    let has_dmc = protocol
        .get("oversightModule")
        .and_then(|m| m.get("oversightHasDmc"))
        .and_then(Value::as_bool);

    let locations = protocol
        .get("contactsLocationsModule")
        .and_then(|m| m.get("locations"))
        .and_then(Value::as_array);
    let site_count = locations.map(|arr| arr.len() as i64);
    let mut countries: Vec<String> = Vec::new();
    let mut recruiting_sites: u32 = 0;
    let mut saw_location_status = false;
    let mut us_eu_sites: u64 = 0;
    let mut total_sites_with_country: u64 = 0;
    if let Some(arr) = locations {
        for loc in arr {
            if let Some(status) = opt_trimmed_str(loc.get("status")) {
                saw_location_status = true;
                if status.eq_ignore_ascii_case("RECRUITING") {
                    recruiting_sites = recruiting_sites.saturating_add(1);
                }
            }
            if let Some(country) = opt_trimmed_str(loc.get("country")) {
                total_sites_with_country += 1;
                if is_us_eu_country(&country) {
                    us_eu_sites += 1;
                }
                if !countries.iter().any(|c| c.eq_ignore_ascii_case(&country)) {
                    countries.push(country);
                }
            }
        }
        countries.sort();
    }
    let recruiting_site_count = saw_location_status.then_some(recruiting_sites);
    let us_eu_site_share_pct = if total_sites_with_country > 0 {
        Some(
            (Decimal::from(us_eu_sites) * Decimal::from(100)
                / Decimal::from(total_sites_with_country))
            .round_dp(1),
        )
    } else {
        None
    };

    let protocol_details = TrialProtocolDetails {
        acronym,
        sponsor: if sponsor.is_empty() {
            None
        } else {
            Some(sponsor.clone())
        },
        sponsor_class,
        collaborators,
        study_type,
        allocation,
        intervention_model,
        masking,
        masked_roles,
        primary_purpose,
        enrollment_type,
        start_date,
        last_update_post_date,
        why_stopped,
        has_results,
        site_count,
        countries,
        arm_groups,
        primary_outcomes,
        secondary_outcomes,
        eligibility_sex,
        eligibility_min_age,
        eligibility_max_age,
        healthy_volunteers,
        eligibility_criteria,
        has_dmc,
        recruiting_site_count,
        us_eu_site_share_pct,
        intervention_descriptions,
    };

    Ok(ClinicalTrialSearchHit {
        nct_id,
        brief_title,
        sponsor,
        phase,
        overall_status,
        conditions,
        interventions,
        enrollment,
        primary_completion_date: primary_completion.map(|(d, _)| d),
        primary_completion_precision: primary_completion.map(|(_, p)| p),
        completion_date,
        protocol: Some(protocol_details),
    })
}

fn opt_trimmed_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_outcomes(val: Option<&Value>) -> Vec<TrialOutcome> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let measure = opt_trimmed_str(item.get("measure"))?;
                    Some(TrialOutcome {
                        measure,
                        time_frame: opt_trimmed_str(item.get("timeFrame")),
                        description: opt_trimmed_str(item.get("description")),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

pub(crate) fn parse_search_response_json(
    root: &Value,
) -> Result<Vec<ClinicalTrialSearchHit>, ResearchDataError> {
    let studies = root
        .get("studies")
        .and_then(Value::as_array)
        .ok_or_else(|| ResearchDataError::FetchFailed {
            provider: "clinicaltrials_gov".into(),
            reason: "missing or invalid 'studies' array in ClinicalTrials.gov response".into(),
        })?;
    let mut hits = Vec::with_capacity(studies.len());
    for study in studies {
        if let Ok(hit) = parse_study_json(study) {
            hits.push(hit);
        }
    }
    Ok(hits)
}

fn parse_decimal_loose(raw: &str) -> Option<Decimal> {
    let trimmed = raw
        .trim()
        .trim_start_matches('<')
        .trim_start_matches('>')
        .trim_start_matches('=')
        .trim_start_matches('≤')
        .trim_start_matches('≥')
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    Decimal::from_str(trimmed)
        .ok()
        .or_else(|| Decimal::from_scientific(trimmed).ok())
}

/// Parses CT.gov free-text `pValue` strings such as `"<0.0001"`, `"<0.05"`, `"p < 0.001 (nominal)"`,
/// `">0.05"`, `">0.04"`, `"1.2e-7"`, preserving `<`/`>` semantics so `<0.05` is not misclassified
/// as `>= 0.05` and `>0.04` is never treated as statistically significant.
fn parse_p_value_loose(raw: &str) -> (Option<Decimal>, Option<String>) {
    let orig = raw.trim();
    if orig.is_empty() {
        return (None, None);
    }
    // Strip trailing parentheticals like "(nominal)" or "(two-sided)"
    let without_paren = orig.split('(').next().unwrap_or(orig).trim();
    // Strip optional leading "p" / "P" + ":" / "="
    let mut s = without_paren;
    if let Some(rest) = s
        .strip_prefix("p ")
        .or_else(|| s.strip_prefix("P "))
        .or_else(|| s.strip_prefix("p="))
        .or_else(|| s.strip_prefix("P="))
        .or_else(|| s.strip_prefix("p<"))
        .or_else(|| s.strip_prefix("P<"))
        .or_else(|| s.strip_prefix("p>"))
        .or_else(|| s.strip_prefix("P>"))
    {
        // Keep the comparison symbol if stripped as part of "p<" / "p>"
        if s.starts_with("p<") || s.starts_with("P<") || s.starts_with("p>") || s.starts_with("P>")
        {
            s = &without_paren[1..];
        } else {
            s = rest.trim();
        }
    }
    let is_lt = s.starts_with('<');
    let is_gt = s.starts_with('>') || s.starts_with('≥');
    let num_part = s
        .trim_start_matches('<')
        .trim_start_matches('>')
        .trim_start_matches('=')
        .trim_start_matches('≤')
        .trim_start_matches('≥')
        .trim();
    // Take first whitespace-delimited token for the number
    let token = num_part.split_whitespace().next().unwrap_or("");
    let Some(val) = Decimal::from_str(token)
        .ok()
        .or_else(|| Decimal::from_scientific(token).ok())
    else {
        return (None, Some(format!("Reported pValue: '{orig}'")));
    };
    if val < Decimal::ZERO || val > Decimal::ONE {
        return (None, Some(format!("Reported pValue: '{orig}'")));
    }

    let alpha_05 = Decimal::new(5, 2); // 0.05
    if is_gt {
        // Never treat ">0.04" as "< 0.05"
        if val < alpha_05 {
            return (None, Some(format!("Reported pValue: '{orig}'")));
        }
        return (Some(val), Some(format!("Reported pValue: '{orig}'")));
    }
    if is_lt {
        // Strict upper bound at the exact 0.05 threshold: represent as 0.0499 so `p < 0.05` holds.
        let adjusted = if val == alpha_05 {
            Decimal::new(499, 4) // 0.0499
        } else {
            val
        };
        let note = if adjusted != val {
            Some(format!("Reported pValue: '{orig}'"))
        } else {
            None
        };
        return (Some(adjusted), note);
    }
    (Some(val), None)
}

fn parse_i64_loose(raw: &str) -> Option<i64> {
    raw.trim().parse::<i64>().ok()
}

fn contains_word_ascii(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let wlen = word.len();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(word) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_idx = abs + wlen;
        let right_ok = right_idx >= bytes.len() || !bytes[right_idx].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn is_control_arm_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("placebo")
        || lower.contains("control")
        || lower.contains("standard of care")
        || contains_word_ascii(&lower, "soc")
        || lower.contains("sham")
        || lower.contains("vehicle")
}

#[derive(Debug, Default, Clone)]
struct ParsedArmFlow {
    display_title: String,
    started_n: Option<i64>,
    not_completed_n: Option<i64>,
    completed_n: Option<i64>,
    ae_dropout_n: Option<i64>,
    loe_dropout_n: Option<i64>,
    other_dropout_n: Option<i64>,
}

#[derive(Debug, Default, Clone)]
struct ParsedArmSafetyEvents {
    display_title: String,
    sae_rate_pct: Option<Decimal>,
    other_ae_rate_pct: Option<Decimal>,
    mortality_rate_pct: Option<Decimal>,
}

#[derive(Debug, Default, Clone)]
struct ParsedArmBaseline {
    age_mean: Option<Decimal>,
    female_pct: Option<Decimal>,
}

fn parse_participant_flow(results: &Value) -> (Vec<String>, HashMap<String, ParsedArmFlow>) {
    let mut order: Vec<String> = Vec::new();
    let mut by_title: HashMap<String, ParsedArmFlow> = HashMap::new();
    let Some(flow) = results.get("participantFlowModule") else {
        return (order, by_title);
    };
    let mut gid_to_key: HashMap<String, String> = HashMap::new();
    if let Some(groups) = flow.get("groups").and_then(Value::as_array) {
        for g in groups {
            if let (Some(id), Some(title)) = (
                g.get("id").and_then(Value::as_str),
                g.get("title").and_then(Value::as_str).map(str::trim),
            ) {
                if title.is_empty() {
                    continue;
                }
                let key = title.to_ascii_lowercase();
                gid_to_key.insert(id.to_string(), key.clone());
                if let Entry::Vacant(vac) = by_title.entry(key.clone()) {
                    order.push(key);
                    vac.insert(ParsedArmFlow {
                        display_title: title.to_string(),
                        ..Default::default()
                    });
                }
            }
        }
    }

    if let Some(periods) = flow.get("periods").and_then(Value::as_array) {
        for (p_idx, period) in periods.iter().enumerate() {
            let is_last = p_idx + 1 == periods.len();
            if let Some(milestones) = period.get("milestones").and_then(Value::as_array) {
                for ms in milestones {
                    let mtype = ms
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_uppercase();
                    let Some(achs) = ms.get("achievements").and_then(Value::as_array) else {
                        continue;
                    };
                    for ach in achs {
                        let Some(gid) = ach.get("groupId").and_then(Value::as_str) else {
                            continue;
                        };
                        let Some(key) = gid_to_key.get(gid) else {
                            continue;
                        };
                        let Some(num) = ach
                            .get("numSubjects")
                            .and_then(Value::as_str)
                            .and_then(parse_i64_loose)
                        else {
                            continue;
                        };
                        if let Some(entry) = by_title.get_mut(key) {
                            if mtype == "STARTED" && (p_idx == 0 || entry.started_n.is_none()) {
                                entry.started_n = Some(num);
                            } else if mtype == "NOT COMPLETED" {
                                entry.not_completed_n =
                                    Some(entry.not_completed_n.unwrap_or(0) + num);
                            } else if mtype == "COMPLETED"
                                && (is_last || entry.completed_n.is_none())
                            {
                                entry.completed_n = Some(num);
                            }
                        }
                    }
                }
            }

            if let Some(reasons) = period.get("dropWithdrawReasons").and_then(Value::as_array) {
                for rsn in reasons {
                    let rtype = rsn
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_uppercase();
                    let Some(sub_reasons) = rsn.get("reasons").and_then(Value::as_array) else {
                        continue;
                    };
                    for sr in sub_reasons {
                        let Some(gid) = sr.get("groupId").and_then(Value::as_str) else {
                            continue;
                        };
                        let Some(key) = gid_to_key.get(gid) else {
                            continue;
                        };
                        let Some(num) = sr
                            .get("numSubjects")
                            .and_then(Value::as_str)
                            .and_then(parse_i64_loose)
                        else {
                            continue;
                        };
                        if let Some(entry) = by_title.get_mut(key) {
                            if rtype.contains("ADVERSE") {
                                entry.ae_dropout_n = Some(entry.ae_dropout_n.unwrap_or(0) + num);
                            } else if rtype.contains("EFFICACY") {
                                entry.loe_dropout_n = Some(entry.loe_dropout_n.unwrap_or(0) + num);
                            } else {
                                entry.other_dropout_n =
                                    Some(entry.other_dropout_n.unwrap_or(0) + num);
                            }
                        }
                    }
                }
            }
        }
    }

    (order, by_title)
}

fn pct_ratio(num: Option<i64>, den: Option<i64>) -> Option<Decimal> {
    let (n, d) = (num?, den?);
    if d <= 0 || n < 0 {
        return None;
    }
    Some(
        (Decimal::from(n) * Decimal::from(100) / Decimal::from(d))
            .clamp(Decimal::ZERO, Decimal::from(100))
            .round_dp(1),
    )
}

fn json_i64_loose(val: Option<&Value>) -> Option<i64> {
    let v = val?;
    v.as_i64()
        .or_else(|| v.as_u64().and_then(|u| i64::try_from(u).ok()))
        .or_else(|| v.as_str().and_then(parse_i64_loose))
}

fn parse_adverse_events(
    results: &Value,
) -> (
    Vec<String>,
    HashMap<String, ParsedArmSafetyEvents>,
    Vec<String>,
) {
    let mut order = Vec::new();
    let mut by_title: HashMap<String, ParsedArmSafetyEvents> = HashMap::new();
    let mut sae_terms: Vec<String> = Vec::new();

    let Some(ae_mod) = results.get("adverseEventsModule") else {
        return (order, by_title, sae_terms);
    };

    if let Some(groups) = ae_mod.get("eventGroups").and_then(Value::as_array) {
        for g in groups {
            let Some(title) = g
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let key = title.to_ascii_lowercase();
            let sae_rate_pct = pct_ratio(
                json_i64_loose(g.get("seriousNumAffected")),
                json_i64_loose(g.get("seriousNumAtRisk")),
            );
            let other_ae_rate_pct = pct_ratio(
                json_i64_loose(g.get("otherNumAffected")),
                json_i64_loose(g.get("otherNumAtRisk")),
            );
            let mortality_rate_pct = pct_ratio(
                json_i64_loose(g.get("deathsNumAffected")),
                json_i64_loose(g.get("deathsNumAtRisk")),
            );
            if !by_title.contains_key(&key) {
                order.push(key.clone());
            }
            by_title.insert(
                key,
                ParsedArmSafetyEvents {
                    display_title: title.to_string(),
                    sae_rate_pct,
                    other_ae_rate_pct,
                    mortality_rate_pct,
                },
            );
        }
    }

    if let Some(serious) = ae_mod.get("seriousEvents").and_then(Value::as_array) {
        for ev in serious {
            let term = ev
                .get("term")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let organ = ev
                .get("organSystem")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(t) = term {
                let label = match organ {
                    Some(o) => format!("{t} ({o})"),
                    None => t.to_string(),
                };
                if !sae_terms.iter().any(|x| x.eq_ignore_ascii_case(&label)) {
                    sae_terms.push(label);
                }
            }
            if sae_terms.len() >= 30 {
                break;
            }
        }
    }

    (order, by_title, sae_terms)
}

fn parse_baseline_characteristics(results: &Value) -> HashMap<String, ParsedArmBaseline> {
    let mut by_title: HashMap<String, ParsedArmBaseline> = HashMap::new();
    let Some(base_mod) = results.get("baselineCharacteristicsModule") else {
        return by_title;
    };

    let mut gid_to_key: HashMap<String, String> = HashMap::new();
    if let Some(groups) = base_mod.get("groups").and_then(Value::as_array) {
        for g in groups {
            if let (Some(id), Some(title)) = (
                g.get("id").and_then(Value::as_str),
                g.get("title").and_then(Value::as_str).map(str::trim),
            ) && !title.is_empty()
            {
                gid_to_key.insert(id.to_string(), title.to_ascii_lowercase());
            }
        }
    }

    let mut denom_by_gid: HashMap<String, i64> = HashMap::new();
    if let Some(denoms) = base_mod.get("denoms").and_then(Value::as_array) {
        for d in denoms {
            if let Some(counts) = d.get("counts").and_then(Value::as_array) {
                for c in counts {
                    if let (Some(gid), Some(n)) = (
                        c.get("groupId").and_then(Value::as_str),
                        c.get("value")
                            .and_then(Value::as_str)
                            .and_then(parse_i64_loose),
                    ) {
                        denom_by_gid.entry(gid.to_string()).or_insert(n);
                    }
                }
            }
        }
    }

    let Some(measures) = base_mod.get("measures").and_then(Value::as_array) else {
        return by_title;
    };
    for m in measures {
        let title = m
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let unit = m
            .get("unitOfMeasure")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let param_type = m
            .get("paramType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();

        let Some(classes) = m.get("classes").and_then(Value::as_array) else {
            continue;
        };

        // Continuous Age (Mean / Median in years)
        if title.contains("age")
            && (param_type.contains("MEAN") || param_type.contains("MEDIAN"))
            && (unit.is_empty() || unit.contains("year"))
        {
            for cls in classes {
                if let Some(cats) = cls.get("categories").and_then(Value::as_array) {
                    for cat in cats {
                        if let Some(meass) = cat.get("measurements").and_then(Value::as_array) {
                            for meas in meass {
                                if let (Some(gid), Some(val)) = (
                                    meas.get("groupId").and_then(Value::as_str),
                                    meas.get("value")
                                        .and_then(Value::as_str)
                                        .and_then(parse_decimal_loose),
                                ) && let Some(key) = gid_to_key.get(gid)
                                {
                                    let entry = by_title.entry(key.clone()).or_default();
                                    if entry.age_mean.is_none() {
                                        entry.age_mean = Some(val.round_dp(1));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Sex: Female percentage or count
        if title.contains("sex") {
            let is_pct = unit.contains("percent") || unit.contains('%');
            for cls in classes {
                if let Some(cats) = cls.get("categories").and_then(Value::as_array) {
                    for cat in cats {
                        let cat_title = cat
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if !cat_title.contains("female") {
                            continue;
                        }
                        if let Some(meass) = cat.get("measurements").and_then(Value::as_array) {
                            for meas in meass {
                                if let (Some(gid), Some(val)) = (
                                    meas.get("groupId").and_then(Value::as_str),
                                    meas.get("value")
                                        .and_then(Value::as_str)
                                        .and_then(parse_decimal_loose),
                                ) && let Some(key) = gid_to_key.get(gid)
                                {
                                    let female_pct = if is_pct {
                                        Some(
                                            val.clamp(Decimal::ZERO, Decimal::from(100))
                                                .round_dp(1),
                                        )
                                    } else if let Some(&den) = denom_by_gid.get(gid)
                                        && den > 0
                                    {
                                        Some(
                                            (val * Decimal::from(100) / Decimal::from(den))
                                                .clamp(Decimal::ZERO, Decimal::from(100))
                                                .round_dp(1),
                                        )
                                    } else {
                                        None
                                    };
                                    if let Some(pct) = female_pct {
                                        let entry = by_title.entry(key.clone()).or_default();
                                        entry.female_pct = Some(pct);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    by_title
}

fn select_primary_analysis(analyses: Option<&Vec<Value>>) -> Option<&Value> {
    let arr = analyses?;
    if arr.is_empty() {
        return None;
    }
    // Prefer an analysis with a numeric pValue (and ideally a hazard ratio or non-inferiority/superiority comparison)
    arr.iter()
        .find(|a| {
            a.get("pValue")
                .and_then(Value::as_str)
                .and_then(|s| parse_p_value_loose(s).0)
                .is_some()
        })
        .or_else(|| arr.first())
}

/// Pure parser for ClinicalTrials.gov v2 `resultsSection` into structured `CtGovResultReadout`s.
pub(crate) fn parse_study_results_json(study: &Value) -> Vec<CtGovResultReadout> {
    let Some(results) = study.get("resultsSection") else {
        return Vec::new();
    };
    let readout_date = study
        .pointer("/protocolSection/statusModule/resultsFirstPostDateStruct/date")
        .and_then(|v| v.as_str())
        .and_then(parse_ctgov_date)
        .map(|(d, _)| d);

    // 1. Parse all participant flow periods + dropWithdrawReasons, adverseEvents, and baseline
    let (_, flow_by_title) = parse_participant_flow(results);
    let (_, ae_by_title, _) = parse_adverse_events(results);
    let baseline_by_title = parse_baseline_characteristics(results);

    // 2. Parse outcome measures (prioritize PRIMARY outcomes; fall back to top 2 if none tagged).
    let Some(measures) = results
        .pointer("/outcomeMeasuresModule/outcomeMeasures")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };

    let primary_measures: Vec<&Value> = measures
        .iter()
        .filter(|m| {
            m.get("type")
                .and_then(|v| v.as_str())
                .is_some_and(|t| t.eq_ignore_ascii_case("PRIMARY"))
        })
        .collect();
    let selected: Vec<&Value> = if primary_measures.is_empty() {
        measures.iter().take(2).collect()
    } else {
        primary_measures.into_iter().take(4).collect()
    };

    let mut out = Vec::new();
    for m in selected {
        let base_ep_title = m
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Primary Outcome");
        let time_frame = m
            .get("timeFrame")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let ep_title = match time_frame {
            Some(tf)
                if !base_ep_title
                    .to_ascii_lowercase()
                    .contains(&tf.to_ascii_lowercase()) =>
            {
                format!("{base_ep_title} ({tf})")
            }
            _ => base_ep_title.to_string(),
        };
        let ep_title_lower = ep_title.to_ascii_lowercase();
        let unit = m
            .get("unitOfMeasure")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let param_type = m
            .get("paramType")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        let dispersion_type = m
            .get("dispersionType")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_uppercase();

        let analyses_arr = m.get("analyses").and_then(Value::as_array);
        let analysis = select_primary_analysis(analyses_arr);
        let analysis_param = analysis
            .and_then(|a| a.get("paramType"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let is_count_measure = param_type == "COUNT_OF_PARTICIPANTS"
            || (unit.contains("participant") && !unit.contains("percent") && !unit.contains('%'));
        let is_percent_measure = unit.contains("percent") || unit.contains('%');
        let is_time_unit = unit.contains("month")
            || unit.contains("day")
            || unit.contains("week")
            || unit.contains("year");

        let endpoint_type = if analysis_param.contains("hazard") {
            ReadoutEndpointType::TimeToEvent
        } else if is_percent_measure
            || is_count_measure
            || ep_title_lower.contains("percentage")
            || ep_title_lower.contains("proportion")
            || ep_title_lower.contains("response rate")
        {
            ReadoutEndpointType::Binary
        } else if is_time_unit
            || ep_title_lower.contains("survival")
            || ep_title_lower.contains("time to")
        {
            ReadoutEndpointType::TimeToEvent
        } else if param_type.contains("MEAN") || param_type.contains("LEAST_SQUARES") {
            ReadoutEndpointType::Continuous
        } else {
            ReadoutEndpointType::Other
        };

        // Group denominators (analyzed N)
        let mut analyzed_by_gid: HashMap<String, i64> = HashMap::new();
        if let Some(denoms) = m.get("denoms").and_then(|v| v.as_array()) {
            for d in denoms {
                if let Some(counts) = d.get("counts").and_then(|v| v.as_array()) {
                    for c in counts {
                        if let (Some(gid), Some(n)) = (
                            c.get("groupId").and_then(|v| v.as_str()),
                            c.get("value")
                                .and_then(|v| v.as_str())
                                .and_then(parse_i64_loose),
                        ) {
                            analyzed_by_gid.entry(gid.to_string()).or_insert(n);
                        }
                    }
                }
            }
        }

        // Scan all classes/categories so multi-dose/multi-class measurements are preserved
        // (preferring the first numeric value per groupId, and retaining class-qualified rows
        // when distinct titled classes report separate cohorts/doses).
        let mut meas_by_gid: HashMap<String, (Option<Decimal>, Option<Decimal>)> = HashMap::new();
        let mut extra_class_rows: Vec<(String, String, Option<Decimal>, Option<Decimal>)> =
            Vec::new();
        if let Some(classes) = m.get("classes").and_then(|v| v.as_array()) {
            let multi_class = classes.len() > 1;
            for (c_idx, cls) in classes.iter().enumerate() {
                let cls_title = cls
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if let Some(cats) = cls.get("categories").and_then(|v| v.as_array())
                    && let Some(first_cat) = cats.first()
                    && let Some(measurements) =
                        first_cat.get("measurements").and_then(|v| v.as_array())
                {
                    for meas in measurements {
                        if let Some(gid) = meas.get("groupId").and_then(|v| v.as_str()) {
                            let val = meas
                                .get("value")
                                .and_then(|v| v.as_str())
                                .and_then(parse_decimal_loose);
                            let spread = meas
                                .get("spread")
                                .and_then(|v| v.as_str())
                                .and_then(parse_decimal_loose);
                            if c_idx == 0 || !meas_by_gid.contains_key(gid) {
                                meas_by_gid.insert(gid.to_string(), (val, spread));
                            } else if multi_class
                                && val.is_some()
                                && let Some(ref ct) = cls_title
                            {
                                extra_class_rows.push((gid.to_string(), ct.clone(), val, spread));
                            }
                        }
                    }
                }
            }
        }

        let mut arms = Vec::new();
        let mut gid_to_name: HashMap<String, String> = HashMap::new();
        if let Some(groups) = m.get("groups").and_then(|v| v.as_array()) {
            for g in groups {
                let Some(gid) = g.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let arm_name = g
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(gid)
                    .to_string();
                gid_to_name.insert(gid.to_string(), arm_name.clone());
                let key = arm_name.to_ascii_lowercase();
                let analyzed_n = analyzed_by_gid.get(gid).copied();
                let flow = flow_by_title.get(&key);
                let ae = ae_by_title.get(&key);
                let base = baseline_by_title.get(&key);

                let (enrolled_n, discontinued_n, ae_dropout_n, loe_dropout_n, ae_disc_pct) =
                    match flow {
                        Some(f) => {
                            let disc = f.not_completed_n.or_else(|| {
                                f.started_n
                                    .zip(f.completed_n)
                                    .and_then(|(s, c)| (s >= c && c >= 0).then_some(s - c))
                            });
                            let enrolled = f.started_n.or(analyzed_n);
                            let ae_pct = pct_ratio(f.ae_dropout_n, enrolled);
                            (enrolled, disc, f.ae_dropout_n, f.loe_dropout_n, ae_pct)
                        }
                        None => (analyzed_n, None, None, None, None),
                    };

                let (val, spread) = meas_by_gid.get(gid).copied().unwrap_or((None, None));
                let mut arm = ReadoutArmResult {
                    arm_name: arm_name.clone(),
                    is_control: is_control_arm_name(&arm_name),
                    enrolled_n,
                    analyzed_n,
                    discontinued_n,
                    sae_rate_pct: ae.and_then(|x| x.sae_rate_pct),
                    ae_discontinuation_pct: ae_disc_pct,
                    ae_dropout_n,
                    lack_of_efficacy_dropout_n: loe_dropout_n,
                    baseline_age_mean: base.and_then(|b| b.age_mean),
                    baseline_female_pct: base.and_then(|b| b.female_pct),
                    ..Default::default()
                };
                populate_arm_efficacy(
                    &mut arm,
                    endpoint_type,
                    is_count_measure,
                    is_percent_measure,
                    &unit,
                    &dispersion_type,
                    analyzed_n,
                    val,
                    spread,
                );
                arms.push(arm);
            }
        }

        // Preserve additional multi-dose/multi-class slices (up to 6 extra slices) if present
        for (gid, cls_title, val, spread) in extra_class_rows.into_iter().take(6) {
            let base_name = gid_to_name
                .get(&gid)
                .cloned()
                .unwrap_or_else(|| gid.clone());
            let slice_name = format!("{base_name} [{cls_title}]");
            let analyzed_n = analyzed_by_gid.get(&gid).copied();
            let mut arm = ReadoutArmResult {
                arm_name: slice_name,
                is_control: is_control_arm_name(&base_name),
                enrolled_n: analyzed_n,
                analyzed_n,
                ..Default::default()
            };
            populate_arm_efficacy(
                &mut arm,
                endpoint_type,
                is_count_measure,
                is_percent_measure,
                &unit,
                &dispersion_type,
                analyzed_n,
                val,
                spread,
            );
            arms.push(arm);
        }

        let (p_value, p_value_note) = analysis
            .and_then(|a| a.get("pValue"))
            .and_then(|v| v.as_str())
            .map(parse_p_value_loose)
            .unwrap_or((None, None));
        let ci_lower = analysis
            .and_then(|a| a.get("ciLowerLimit"))
            .and_then(|v| v.as_str())
            .and_then(parse_decimal_loose);
        let ci_upper = analysis
            .and_then(|a| a.get("ciUpperLimit"))
            .and_then(|v| v.as_str())
            .and_then(parse_decimal_loose);
        let param_val = analysis
            .and_then(|a| a.get("paramValue"))
            .and_then(|v| v.as_str())
            .and_then(parse_decimal_loose);
        let hazard_ratio = if analysis_param.contains("hazard") {
            param_val
        } else {
            None
        };
        let effect_size_label = match (
            analysis
                .and_then(|a| a.get("paramType"))
                .and_then(|v| v.as_str()),
            analysis
                .and_then(|a| a.get("paramValue"))
                .and_then(|v| v.as_str()),
        ) {
            (Some(pt), Some(pv)) => format!("{pt}: {pv}"),
            (None, Some(pv)) => pv.to_string(),
            _ => String::new(),
        };
        let stat_method = analysis
            .and_then(|a| a.get("statisticalMethod"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let p_comment = analysis
            .and_then(|a| a.get("pValueComment"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut note_parts = Vec::new();
        if !stat_method.is_empty() {
            note_parts.push(format!("Method: {stat_method}"));
        }
        if let Some(pn) = p_value_note {
            note_parts.push(pn);
        }
        if let Some(pc) = p_comment {
            note_parts.push(format!("pValueComment: {pc}"));
        }
        if let Some(arr) = analyses_arr
            && arr.len() > 1
        {
            note_parts.push(format!("{} analyses reported", arr.len()));
        }
        let raw_notes = if note_parts.is_empty() {
            "Imported from ClinicalTrials.gov resultsSection.".to_string()
        } else {
            format!(
                "Imported from ClinicalTrials.gov resultsSection ({}).",
                note_parts.join("; ")
            )
        };

        let short_title = if ep_title.chars().count() > 72 {
            format!(
                "CT.gov: {}…",
                ep_title.chars().take(72).collect::<String>().trim_end()
            )
        } else {
            format!("CT.gov: {ep_title}")
        };

        out.push(CtGovResultReadout {
            title: short_title,
            readout_date,
            primary_endpoint_name: ep_title,
            endpoint_type,
            effect_size_label,
            hazard_ratio,
            ci_lower,
            ci_upper,
            p_value,
            arms,
            raw_notes,
        });
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn populate_arm_efficacy(
    arm: &mut ReadoutArmResult,
    endpoint_type: ReadoutEndpointType,
    is_count_measure: bool,
    is_percent_measure: bool,
    unit: &str,
    dispersion_type: &str,
    analyzed_n: Option<i64>,
    val: Option<Decimal>,
    spread: Option<Decimal>,
) {
    match endpoint_type {
        ReadoutEndpointType::Binary => {
            if let Some(v) = val {
                if is_count_measure {
                    if let Some(n) = analyzed_n
                        && n > 0
                    {
                        arm.responder_n = v.trunc().to_string().parse::<i64>().ok();
                        let pct = (v * Decimal::from(100) / Decimal::from(n))
                            .clamp(Decimal::ZERO, Decimal::from(100))
                            .round_dp(1);
                        arm.response_rate_pct = Some(pct);
                    } else {
                        arm.responder_n = v.trunc().to_string().parse::<i64>().ok();
                    }
                } else if is_percent_measure || v <= Decimal::from(100) {
                    arm.response_rate_pct = Some(v.round_dp(1));
                } else if let Some(n) = analyzed_n
                    && n > 0
                {
                    arm.responder_n = v.trunc().to_string().parse::<i64>().ok();
                    let pct = (v * Decimal::from(100) / Decimal::from(n))
                        .clamp(Decimal::ZERO, Decimal::from(100))
                        .round_dp(1);
                    arm.response_rate_pct = Some(pct);
                }
            }
        }
        ReadoutEndpointType::Continuous => {
            arm.mean_change = val;
            arm.sd = match (spread, dispersion_type) {
                (Some(s), "STANDARD_DEVIATION" | "") => Some(s),
                (Some(s), "STANDARD_ERROR") => analyzed_n.filter(|&n| n > 0).and_then(|n| {
                    let sd_f = s.to_string().parse::<f64>().ok()? * (n as f64).sqrt();
                    Decimal::try_from(sd_f).ok().map(|d| d.round_dp(2))
                }),
                _ => None,
            };
        }
        ReadoutEndpointType::TimeToEvent => {
            arm.median_tte_months = val.map(|v| {
                if unit.contains("day") {
                    (v / Decimal::new(304375, 4)).round_dp(2)
                } else if unit.contains("week") {
                    (v / Decimal::new(4345, 3)).round_dp(2)
                } else if unit.contains("year") {
                    (v * Decimal::from(12)).round_dp(2)
                } else {
                    v
                }
            });
        }
        ReadoutEndpointType::Other => {
            arm.mean_change = val;
        }
    }
}

/// Pure structured safety & disposition parser for ClinicalTrials.gov v2 `resultsSection`.
pub(crate) fn parse_study_safety_profile_json(
    study: &Value,
    trial_id: ClinicalTrialId,
    nct_id: &str,
    now: DateTime<Utc>,
) -> Option<TrialSafetyProfile> {
    let results = study.get("resultsSection")?;
    let (flow_order, flow_by_title) = parse_participant_flow(results);
    let (ae_order, ae_by_title, sae_terms) = parse_adverse_events(results);
    let baseline_by_title = parse_baseline_characteristics(results);

    // Pull first primary readout efficacy values per arm for toxicity-cliff correlation
    let readouts = parse_study_results_json(study);
    let mut efficacy_by_title: HashMap<String, (Option<Decimal>, Option<String>)> = HashMap::new();
    if let Some(first_ro) = readouts.first() {
        for arm in &first_ro.arms {
            let (val, unit) = match first_ro.endpoint_type {
                ReadoutEndpointType::Binary => (arm.response_rate_pct, Some("%".into())),
                ReadoutEndpointType::TimeToEvent => (arm.median_tte_months, Some("months".into())),
                ReadoutEndpointType::Continuous | ReadoutEndpointType::Other => {
                    (arm.mean_change, None)
                }
            };
            efficacy_by_title
                .entry(arm.arm_name.to_ascii_lowercase())
                .or_insert((val, unit));
        }
    }

    let mut ordered_keys: Vec<String> = Vec::new();
    for k in flow_order.into_iter().chain(ae_order) {
        if !ordered_keys.contains(&k) {
            ordered_keys.push(k);
        }
    }
    if ordered_keys.is_empty() && sae_terms.is_empty() {
        return None;
    }

    let mut arms = Vec::new();
    for key in ordered_keys {
        let flow = flow_by_title.get(&key);
        let ae = ae_by_title.get(&key);
        let base = baseline_by_title.get(&key);
        let eff = efficacy_by_title.get(&key);

        let arm_name = flow
            .map(|f| f.display_title.clone())
            .or_else(|| ae.map(|a| a.display_title.clone()))
            .unwrap_or_else(|| key.clone());
        let (dose_label, dose_numeric, dose_unit) = extract_dose_from_label(&arm_name);

        let started_n = flow.and_then(|f| f.started_n);
        let completed_n = flow.and_then(|f| f.completed_n);
        let ae_dropout_n = flow.and_then(|f| f.ae_dropout_n);
        let lack_of_efficacy_dropout_n = flow.and_then(|f| f.loe_dropout_n);
        let other_dropout_n = flow.and_then(|f| f.other_dropout_n);
        let ae_dropout_pct = pct_ratio(ae_dropout_n, started_n);
        let loe_dropout_pct = pct_ratio(lack_of_efficacy_dropout_n, started_n);

        arms.push(ArmSafetySlice {
            arm_name,
            dose_label,
            dose_numeric,
            dose_unit,
            started_n,
            completed_n,
            ae_dropout_n,
            lack_of_efficacy_dropout_n,
            other_dropout_n,
            ae_dropout_pct,
            loe_dropout_pct,
            sae_rate_pct: ae.and_then(|a| a.sae_rate_pct),
            other_ae_rate_pct: ae.and_then(|a| a.other_ae_rate_pct),
            mortality_rate_pct: ae.and_then(|a| a.mortality_rate_pct),
            efficacy_value: eff.and_then(|(v, _)| *v),
            efficacy_unit: eff.and_then(|(_, u)| u.clone()),
            baseline_age_mean: base.and_then(|b| b.age_mean),
            baseline_female_pct: base.and_then(|b| b.female_pct),
            ..Default::default()
        });
    }

    Some(TrialSafetyProfile {
        trial_id,
        nct_id: nct_id.to_string(),
        arms,
        sae_terms,
        source: "ctgov_results".into(),
        fetched_at: now,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_ctgov_exact_and_partial_dates() {
        assert_eq!(
            parse_ctgov_date("2026-08-14"),
            Some((
                NaiveDate::from_ymd_opt(2026, 8, 14).unwrap(),
                DatePrecision::Exact
            ))
        );
        // Partial YYYY-MM normalizes to month-end (including leap-year Feb)
        assert_eq!(
            parse_ctgov_date("2028-02"),
            Some((
                NaiveDate::from_ymd_opt(2028, 2, 29).unwrap(),
                DatePrecision::Month
            ))
        );
        assert_eq!(
            parse_ctgov_date("2026-06"),
            Some((
                NaiveDate::from_ymd_opt(2026, 6, 30).unwrap(),
                DatePrecision::Month
            ))
        );
        assert_eq!(
            parse_ctgov_date("2027"),
            Some((
                NaiveDate::from_ymd_opt(2027, 12, 31).unwrap(),
                DatePrecision::Year
            ))
        );
        assert_eq!(parse_ctgov_date(""), None);
    }

    #[test]
    fn parses_clinicaltrials_v2_search_and_study_payload() {
        let payload = json!({
            "studies": [
                {
                    "protocolSection": {
                        "identificationModule": {
                            "nctId": "NCT06068946",
                            "briefTitle": "A Phase 2 Study of VK2735 in Adults With Obesity (VENTURE)"
                        },
                        "sponsorCollaboratorsModule": {
                            "leadSponsor": { "name": "Viking Therapeutics, Inc." }
                        },
                        "statusModule": {
                            "overallStatus": "ACTIVE_NOT_RECRUITING",
                            "primaryCompletionDateStruct": { "date": "2026-09", "type": "ESTIMATED" },
                            "completionDateStruct": { "date": "2027-02-15", "type": "ESTIMATED" }
                        },
                        "designModule": {
                            "phases": ["PHASE2", "PHASE3"],
                            "enrollmentInfo": { "count": 176, "type": "ACTUAL" }
                        },
                        "conditionsModule": {
                            "conditions": ["Obesity", "Overweight"]
                        },
                        "armsInterventionsModule": {
                            "interventions": [
                                { "type": "DRUG", "name": "VK2735" },
                                { "type": "DRUG", "name": "vk2735" },
                                { "type": "OTHER", "name": "Placebo" }
                            ]
                        }
                    }
                }
            ]
        });

        let hits = parse_search_response_json(&payload).unwrap();
        assert_eq!(hits.len(), 1);
        let hit = &hits[0];
        assert_eq!(hit.nct_id, "NCT06068946");
        assert_eq!(hit.sponsor, "Viking Therapeutics, Inc.");
        assert_eq!(hit.phase, "Phase 2 / Phase 3");
        assert_eq!(hit.overall_status, "ACTIVE_NOT_RECRUITING");
        assert_eq!(hit.enrollment, Some(176));
        assert_eq!(
            hit.primary_completion_date,
            NaiveDate::from_ymd_opt(2026, 9, 30)
        );
        assert_eq!(hit.primary_completion_precision, Some(DatePrecision::Month));
        assert_eq!(hit.completion_date, NaiveDate::from_ymd_opt(2027, 2, 15));
        assert_eq!(hit.conditions, vec!["Obesity", "Overweight"]);
        assert_eq!(hit.interventions, vec!["VK2735", "Placebo"]);
    }

    #[test]
    fn ctgov_helpers_handle_malformed_dates_unknown_phases_official_title_and_missing_studies() {
        // Signed/malformed dates are rejected
        assert_eq!(parse_ctgov_date("-202"), None);
        assert_eq!(parse_ctgov_date("+2026-+02"), None);
        assert_eq!(parse_ctgov_date("2026-02-99"), None);

        // Unknown phase tokens are preserved alongside known ones; blanks skipped
        assert_eq!(
            format_ctgov_phases(&["PHASE2".into(), "CUSTOM".into(), " ".into()]),
            "Phase 2 / CUSTOM"
        );
        assert_eq!(format_ctgov_phases(&[" ".into()]), "");

        // Empty/null briefTitle falls back to officialTitle
        let study = json!({
            "protocolSection": {
                "identificationModule": {
                    "nctId": "NCT06068946",
                    "briefTitle": "",
                    "officialTitle": "Official Study Title Fallback"
                }
            }
        });
        let hit = parse_study_json(&study).unwrap();
        assert_eq!(hit.brief_title, "Official Study Title Fallback");

        // Missing "studies" array returns an error instead of silently returning empty
        assert!(parse_search_response_json(&json!({ "error": "bad" })).is_err());
    }

    #[test]
    fn parses_deep_protocol_details_and_builds_landscape_params() {
        let payload = json!({
            "hasResults": true,
            "protocolSection": {
                "identificationModule": {
                    "nctId": "NCT05551234",
                    "briefTitle": "VENTURE Phase 3",
                    "acronym": "VENTURE"
                },
                "sponsorCollaboratorsModule": {
                    "leadSponsor": { "name": "Viking Therapeutics", "class": "INDUSTRY" },
                    "collaborators": [{ "name": "Partner Pharma" }]
                },
                "statusModule": {
                    "overallStatus": "TERMINATED",
                    "startDateStruct": { "date": "2024-01-15" },
                    "lastUpdatePostDateStruct": { "date": "2026-04-02" },
                    "whyStopped": "Terminated due to futility at interim analysis"
                },
                "designModule": {
                    "studyType": "INTERVENTIONAL",
                    "phases": ["PHASE3"],
                    "enrollmentInfo": { "count": 320, "type": "ACTUAL" },
                    "designInfo": {
                        "allocation": "RANDOMIZED",
                        "interventionModel": "PARALLEL",
                        "primaryPurpose": "TREATMENT",
                        "maskingInfo": {
                            "masking": "DOUBLE",
                            "whoMasked": ["PARTICIPANT", "INVESTIGATOR"]
                        }
                    }
                },
                "armsInterventionsModule": {
                    "armGroups": [
                        {
                            "label": "Drug A",
                            "type": "EXPERIMENTAL",
                            "description": "Once weekly",
                            "interventionNames": ["Drug: Drug A"]
                        },
                        {
                            "label": "Placebo",
                            "type": "PLACEBO_COMPARATOR"
                        }
                    ],
                    "interventions": [{ "name": "Drug A" }, { "name": "Placebo" }]
                },
                "outcomesModule": {
                    "primaryOutcomes": [
                        { "measure": "Percent Change in Body Weight", "timeFrame": "52 weeks" }
                    ],
                    "secondaryOutcomes": [
                        { "measure": "Incidence of TEAEs", "timeFrame": "56 weeks" }
                    ]
                },
                "eligibilityModule": {
                    "sex": "ALL",
                    "minimumAge": "18 Years",
                    "maximumAge": "75 Years",
                    "healthyVolunteers": false,
                    "eligibilityCriteria": "Inclusion: BMI >= 30"
                },
                "contactsLocationsModule": {
                    "locations": [
                        { "country": "United States" },
                        { "country": "United States" },
                        { "country": "Germany" }
                    ]
                }
            }
        });

        let hit = parse_study_json(&payload).unwrap();
        let proto = hit.protocol.expect("protocol parsed");
        assert_eq!(proto.acronym.as_deref(), Some("VENTURE"));
        assert_eq!(proto.sponsor_class.as_deref(), Some("INDUSTRY"));
        assert_eq!(proto.collaborators, vec!["Partner Pharma"]);
        assert_eq!(proto.allocation.as_deref(), Some("RANDOMIZED"));
        assert_eq!(proto.masking.as_deref(), Some("DOUBLE"));
        assert_eq!(proto.masked_roles, vec!["PARTICIPANT", "INVESTIGATOR"]);
        assert_eq!(proto.enrollment_type.as_deref(), Some("ACTUAL"));
        assert!(proto.has_results);
        assert_eq!(
            proto.why_stopped.as_deref(),
            Some("Terminated due to futility at interim analysis")
        );
        assert_eq!(proto.site_count, Some(3));
        assert_eq!(proto.countries, vec!["Germany", "United States"]);
        assert_eq!(proto.arm_groups.len(), 2);
        assert_eq!(proto.primary_outcomes.len(), 1);
        assert_eq!(proto.secondary_outcomes.len(), 1);
        assert_eq!(proto.eligibility_sex.as_deref(), Some("ALL"));
        assert_eq!(proto.healthy_volunteers, Some(false));

        let params = build_landscape_query_params(&LandscapeQuery {
            condition: "Obesity".into(),
            terms: "GLP-1".into(),
            statuses: vec!["RECRUITING".into(), "TERMINATED".into()],
            phases: vec!["Phase 2".into(), "Phase 3".into()],
            limit: 30,
        });
        assert!(
            params
                .iter()
                .any(|(k, v)| *k == "query.cond" && v == "Obesity")
        );
        assert!(
            params
                .iter()
                .any(|(k, v)| *k == "query.term" && v == "GLP-1")
        );
        assert!(
            params
                .iter()
                .any(|(k, v)| *k == "filter.overallStatus" && v == "RECRUITING,TERMINATED")
        );
        assert!(
            params
                .iter()
                .any(|(k, v)| *k == "filter.advanced" && v == "AREA[Phase](PHASE2 OR PHASE3)")
        );
    }

    #[test]
    fn parses_ctgov_results_section_into_structured_readouts() {
        let payload = serde_json::json!({
            "hasResults": true,
            "protocolSection": {
                "statusModule": {
                    "resultsFirstPostDateStruct": { "date": "2026-02-15" }
                }
            },
            "resultsSection": {
                "participantFlowModule": {
                    "groups": [
                        { "id": "FG000", "title": "Drug 100mg" },
                        { "id": "FG001", "title": "Placebo" }
                    ],
                    "periods": [
                        {
                            "milestones": [
                                {
                                    "type": "STARTED",
                                    "achievements": [
                                        { "groupId": "FG000", "numSubjects": "120" },
                                        { "groupId": "FG001", "numSubjects": "120" }
                                    ]
                                },
                                {
                                    "type": "COMPLETED",
                                    "achievements": [
                                        { "groupId": "FG000", "numSubjects": "108" },
                                        { "groupId": "FG001", "numSubjects": "114" }
                                    ]
                                },
                                {
                                    "type": "NOT COMPLETED",
                                    "achievements": [
                                        { "groupId": "FG000", "numSubjects": "12" },
                                        { "groupId": "FG001", "numSubjects": "6" }
                                    ]
                                }
                            ]
                        }
                    ]
                },
                "outcomeMeasuresModule": {
                    "outcomeMeasures": [
                        {
                            "type": "PRIMARY",
                            "title": "Percentage of Participants Achieving ACR50 at Week 24",
                            "paramType": "NUMBER",
                            "unitOfMeasure": "percentage of participants",
                            "groups": [
                                { "id": "OG000", "title": "Drug 100mg" },
                                { "id": "OG001", "title": "Placebo" }
                            ],
                            "denoms": [
                                {
                                    "units": "Participants",
                                    "counts": [
                                        { "groupId": "OG000", "value": "118" },
                                        { "groupId": "OG001", "value": "119" }
                                    ]
                                }
                            ],
                            "classes": [
                                {
                                    "categories": [
                                        {
                                            "measurements": [
                                                { "groupId": "OG000", "value": "52.5" },
                                                { "groupId": "OG001", "value": "24.4" }
                                            ]
                                        }
                                    ]
                                }
                            ],
                            "analyses": [
                                {
                                    "pValue": "<0.0001",
                                    "statisticalMethod": "Cochran-Mantel-Haenszel",
                                    "paramType": "Risk Difference",
                                    "paramValue": "28.1",
                                    "ciLowerLimit": "16.2",
                                    "ciUpperLimit": "40.0"
                                }
                            ]
                        }
                    ]
                }
            }
        });

        let readouts = parse_study_results_json(&payload);
        assert_eq!(readouts.len(), 1);
        let r = &readouts[0];
        assert_eq!(r.readout_date, NaiveDate::from_ymd_opt(2026, 2, 15));
        assert_eq!(r.endpoint_type, ReadoutEndpointType::Binary);
        assert_eq!(r.p_value, Some(Decimal::from_str("0.0001").unwrap()));
        assert_eq!(r.ci_lower, Some(Decimal::from_str("16.2").unwrap()));
        assert_eq!(r.ci_upper, Some(Decimal::from_str("40.0").unwrap()));
        assert_eq!(r.arms.len(), 2);
        assert_eq!(r.arms[0].enrolled_n, Some(120));
        assert_eq!(r.arms[0].analyzed_n, Some(118));
        assert_eq!(r.arms[0].discontinued_n, Some(12));
        assert_eq!(
            r.arms[0].response_rate_pct,
            Some(Decimal::from_str("52.5").unwrap())
        );
        assert!(r.arms[1].is_control);
    }

    #[test]
    fn parses_ctgov_count_of_participants_inequality_p_values_and_time_units() {
        let payload = json!({
            "resultsSection": {
                "outcomeMeasuresModule": {
                    "outcomeMeasures": [
                        {
                            "type": "PRIMARY",
                            "title": "Complete Remission Count",
                            "timeFrame": "Week 24",
                            "paramType": "COUNT_OF_PARTICIPANTS",
                            "unitOfMeasure": "participants",
                            "groups": [
                                { "id": "OG000", "title": "Active Drug" },
                                { "id": "OG001", "title": "Socazolimab Control" }
                            ],
                            "denoms": [
                                {
                                    "counts": [
                                        { "groupId": "OG000", "value": "50" },
                                        { "groupId": "OG001", "value": "50" }
                                    ]
                                }
                            ],
                            "classes": [
                                {
                                    "categories": [
                                        {
                                            "measurements": [
                                                { "groupId": "OG000", "value": "25" },
                                                { "groupId": "OG001", "value": "10" }
                                            ]
                                        }
                                    ]
                                }
                            ],
                            "analyses": [
                                { "pValue": "<0.05" }
                            ]
                        },
                        {
                            "type": "PRIMARY",
                            "title": "Progression-Free Survival",
                            "paramType": "MEDIAN",
                            "unitOfMeasure": "days",
                            "groups": [
                                { "id": "OG000", "title": "Drug" },
                                { "id": "OG001", "title": "Placebo" }
                            ],
                            "denoms": [
                                {
                                    "counts": [
                                        { "groupId": "OG000", "value": "100" },
                                        { "groupId": "OG001", "value": "100" }
                                    ]
                                }
                            ],
                            "classes": [
                                {
                                    "categories": [
                                        {
                                            "measurements": [
                                                { "groupId": "OG000", "value": "365" },
                                                { "groupId": "OG001", "value": "183" }
                                            ]
                                        }
                                    ]
                                }
                            ],
                            "analyses": [
                                { "pValue": ">0.04", "paramType": "Hazard Ratio (HR)", "paramValue": "0.85" }
                            ]
                        }
                    ]
                }
            }
        });

        let readouts = parse_study_results_json(&payload);
        assert_eq!(readouts.len(), 2);

        // First outcome: 25/50 = 50.0% (NOT 25.0%), "<0.05" < 0.05
        let bin = &readouts[0];
        assert_eq!(bin.endpoint_type, ReadoutEndpointType::Binary);
        assert_eq!(bin.arms[0].responder_n, Some(25));
        assert_eq!(
            bin.arms[0].response_rate_pct,
            Some(Decimal::from_str("50.0").unwrap())
        );
        assert_eq!(bin.arms[1].responder_n, Some(10));
        assert_eq!(
            bin.arms[1].response_rate_pct,
            Some(Decimal::from_str("20.0").unwrap())
        );
        assert!(bin.p_value.unwrap() < Decimal::from_str("0.05").unwrap());

        // Second outcome: 365 days -> ~11.99 months, ">0.04" NOT treated as significant
        let tte = &readouts[1];
        assert_eq!(tte.endpoint_type, ReadoutEndpointType::TimeToEvent);
        assert!(tte.arms[0].median_tte_months.unwrap() < Decimal::from(13));
        assert!(tte.arms[0].median_tte_months.unwrap() > Decimal::from(11));
        assert_eq!(tte.p_value, None);
    }

    #[test]
    fn parses_phase_8b_protocol_dmc_sites_and_safety_profile_results() {
        let study = json!({
            "hasResults": true,
            "protocolSection": {
                "identificationModule": {
                    "nctId": "NCT08880001",
                    "briefTitle": "Dose-Finding Study of BX-100"
                },
                "sponsorCollaboratorsModule": {
                    "leadSponsor": {"name": "BioX Corp", "class": "INDUSTRY"}
                },
                "statusModule": {
                    "overallStatus": "COMPLETED",
                    "resultsFirstPostDateStruct": {"date": "2026-04-10"}
                },
                "oversightModule": {
                    "oversightHasDmc": true
                },
                "designModule": {
                    "phases": ["PHASE2"],
                    "enrollmentInfo": {"count": 120, "type": "ACTUAL"}
                },
                "armsInterventionsModule": {
                    "interventions": [
                        {"name": "BX-100", "description": "Oral small-molecule inhibitor QD"}
                    ]
                },
                "contactsLocationsModule": {
                    "locations": [
                        {"country": "United States", "status": "RECRUITING"},
                        {"country": "Germany", "status": "RECRUITING"},
                        {"country": "Japan", "status": "COMPLETED"},
                        {"country": "China", "status": "RECRUITING"}
                    ]
                }
            },
            "resultsSection": {
                "participantFlowModule": {
                    "groups": [
                        {"id": "FG000", "title": "BX-100 50 mg"},
                        {"id": "FG001", "title": "BX-100 150 mg"}
                    ],
                    "periods": [
                        {
                            "title": "Induction",
                            "milestones": [
                                {"type": "STARTED", "achievements": [{"groupId": "FG000", "numSubjects": "60"}, {"groupId": "FG001", "numSubjects": "60"}]},
                                {"type": "COMPLETED", "achievements": [{"groupId": "FG000", "numSubjects": "55"}, {"groupId": "FG001", "numSubjects": "46"}]}
                            ],
                            "dropWithdrawReasons": [
                                {"type": "Adverse Event", "reasons": [{"groupId": "FG000", "numSubjects": "2"}, {"groupId": "FG001", "numSubjects": "10"}]},
                                {"type": "Lack of Efficacy", "reasons": [{"groupId": "FG000", "numSubjects": "3"}, {"groupId": "FG001", "numSubjects": "4"}]}
                            ]
                        },
                        {
                            "title": "Maintenance",
                            "milestones": [
                                {"type": "COMPLETED", "achievements": [{"groupId": "FG000", "numSubjects": "52"}, {"groupId": "FG001", "numSubjects": "40"}]}
                            ],
                            "dropWithdrawReasons": [
                                {"type": "Adverse Event", "reasons": [{"groupId": "FG000", "numSubjects": "1"}, {"groupId": "FG001", "numSubjects": "4"}]}
                            ]
                        }
                    ]
                },
                "baselineCharacteristicsModule": {
                    "groups": [
                        {"id": "BG000", "title": "BX-100 50 mg"},
                        {"id": "BG001", "title": "BX-100 150 mg"}
                    ],
                    "denoms": [{"counts": [{"groupId": "BG000", "value": "60"}, {"groupId": "BG001", "value": "60"}]}],
                    "measures": [
                        {
                            "title": "Age, Continuous",
                            "paramType": "MEAN",
                            "unitOfMeasure": "years",
                            "classes": [{"categories": [{"measurements": [
                                {"groupId": "BG000", "value": "58.2"},
                                {"groupId": "BG001", "value": "63.4"}
                            ]}]}]
                        },
                        {
                            "title": "Sex: Female, Male",
                            "unitOfMeasure": "participants",
                            "classes": [{"categories": [
                                {"title": "Female", "measurements": [
                                    {"groupId": "BG000", "value": "30"},
                                    {"groupId": "BG001", "value": "39"}
                                ]}
                            ]}]
                        }
                    ]
                },
                "adverseEventsModule": {
                    "eventGroups": [
                        {
                            "id": "EG000",
                            "title": "BX-100 50 mg",
                            "seriousNumAffected": 4,
                            "seriousNumAtRisk": 60,
                            "otherNumAffected": 20,
                            "otherNumAtRisk": 60,
                            "deathsNumAffected": 0,
                            "deathsNumAtRisk": 60
                        },
                        {
                            "id": "EG001",
                            "title": "BX-100 150 mg",
                            "seriousNumAffected": 18,
                            "seriousNumAtRisk": 60,
                            "otherNumAffected": 42,
                            "otherNumAtRisk": 60,
                            "deathsNumAffected": 1,
                            "deathsNumAtRisk": 60
                        }
                    ],
                    "seriousEvents": [
                        {"term": "Hepatotoxicity", "organSystem": "Hepatobiliary disorders"}
                    ]
                },
                "outcomeMeasuresModule": {
                    "outcomeMeasures": [
                        {
                            "type": "PRIMARY",
                            "title": "Response Rate at Week 12",
                            "paramType": "NUMBER",
                            "unitOfMeasure": "percentage of participants",
                            "groups": [
                                {"id": "OG000", "title": "BX-100 50 mg"},
                                {"id": "OG001", "title": "BX-100 150 mg"}
                            ],
                            "denoms": [{"counts": [{"groupId": "OG000", "value": "60"}, {"groupId": "OG001", "value": "60"}]}],
                            "classes": [{"categories": [{"measurements": [
                                {"groupId": "OG000", "value": "48.3"},
                                {"groupId": "OG001", "value": "42.0"}
                            ]}]}]
                        }
                    ]
                }
            }
        });

        let hit = parse_study_json(&study).unwrap();
        let proto = hit.protocol.expect("protocol details parsed");
        assert_eq!(proto.has_dmc, Some(true));
        assert_eq!(proto.recruiting_site_count, Some(3));
        assert_eq!(
            proto.us_eu_site_share_pct,
            Some(Decimal::from_str("50.0").unwrap())
        );
        assert_eq!(proto.intervention_descriptions.len(), 1);

        let tid = ClinicalTrialId::new();
        let safety = parse_study_safety_profile_json(&study, tid, "NCT08880001", Utc::now())
            .expect("safety profile parsed");
        assert_eq!(safety.arms.len(), 2);
        // Multi-period AE dropout summed: 2+1 = 3 for 50mg, 10+4 = 14 for 150mg
        assert_eq!(safety.arms[0].ae_dropout_n, Some(3));
        assert_eq!(safety.arms[0].lack_of_efficacy_dropout_n, Some(3));
        assert_eq!(
            safety.arms[0].sae_rate_pct,
            Some(Decimal::from_str("6.7").unwrap())
        );
        assert_eq!(
            safety.arms[0].baseline_age_mean,
            Some(Decimal::from_str("58.2").unwrap())
        );
        assert_eq!(
            safety.arms[0].baseline_female_pct,
            Some(Decimal::from_str("50.0").unwrap())
        );
        assert_eq!(safety.arms[1].ae_dropout_n, Some(14));
        assert_eq!(
            safety.arms[1].sae_rate_pct,
            Some(Decimal::from_str("30.0").unwrap())
        );
        assert_eq!(safety.arms[1].dose_numeric, Some(Decimal::from(150)));
        assert_eq!(
            safety.sae_terms,
            vec!["Hepatotoxicity (Hepatobiliary disorders)"]
        );

        let readouts = parse_study_results_json(&study);
        assert_eq!(readouts.len(), 1);
        assert_eq!(
            readouts[0].arms[1].sae_rate_pct,
            Some(Decimal::from_str("30.0").unwrap())
        );
        assert_eq!(readouts[0].arms[1].ae_dropout_n, Some(14));
    }

    #[tokio::test]
    #[ignore]
    async fn live_clinicaltrials_v2_deep_protocol_fetch() {
        let provider = ClinicalTrialsGovProvider::new();
        let hit = provider.fetch_study("NCT06068946").await.unwrap();
        let proto = hit.protocol.expect("live protocol should populate");
        assert!(!proto.primary_outcomes.is_empty());
        assert!(proto.study_type.is_some());
    }

    #[test]
    fn build_inflection_query_params_targets_industry_p23_windows() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let (win, start) = build_inflection_query_params(today, 25);
        let win_adv = win
            .iter()
            .find(|(k, _)| *k == "filter.advanced")
            .unwrap()
            .1
            .as_str();
        assert!(win_adv.contains("AREA[LeadSponsorClass]INDUSTRY"));
        assert!(win_adv.contains("RANGE[2027-03-17,2027-12-17]"));

        let start_adv = start
            .iter()
            .find(|(k, _)| *k == "filter.advanced")
            .unwrap()
            .1
            .as_str();
        assert!(start_adv.contains("AREA[DesignAllocation]RANDOMIZED"));
        assert!(start_adv.contains("RANGE[2026-06-20,MAX]"));
    }
}
