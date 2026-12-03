//! Free ClinicalTrials.gov API v2 provider (`clinicaltrials.gov/api/v2/studies`)
//! for sponsor/keyword study discovery and selective NCT trial syncing.
//!
//! All JSON and partial-date parsing lives in pure helper functions so every
//! edge case is unit-tested offline.

use std::time::{Duration, Instant};

use chrono::NaiveDate;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::domain::research::{ClinicalTrialSearchHit, DatePrecision, month_end, normalize_nct_id};
use crate::research_data::{BoxFuture, ClinicalTrialsProvider, ResearchDataError};

const STUDIES_API_BASE: &str = "https://clinicaltrials.gov/api/v2/studies";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(200);
const DEFAULT_USER_AGENT: &str = "Tome/0.1 (+https://github.com/JoaoLuis00/Tome)";
const MAX_PAGE_SIZE: usize = 50;
const STUDY_FIELDS: &str = "protocolSection.identificationModule.nctId,protocolSection.identificationModule.briefTitle,protocolSection.identificationModule.officialTitle,protocolSection.sponsorCollaboratorsModule.leadSponsor.name,protocolSection.statusModule.overallStatus,protocolSection.statusModule.primaryCompletionDateStruct,protocolSection.statusModule.completionDateStruct,protocolSection.designModule.phases,protocolSection.designModule.enrollmentInfo,protocolSection.conditionsModule.conditions,protocolSection.armsInterventionsModule.interventions";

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

    let sponsor = protocol
        .get("sponsorCollaboratorsModule")
        .and_then(|m| m.get("leadSponsor"))
        .and_then(|s| s.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let status_mod = protocol.get("statusModule");
    let overall_status = status_mod
        .and_then(|m| m.get("overallStatus"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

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

    let design_mod = protocol.get("designModule");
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

    let enrollment = design_mod
        .and_then(|m| m.get("enrollmentInfo"))
        .and_then(|e| e.get("count"))
        .and_then(Value::as_i64);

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

    let mut interventions: Vec<String> = Vec::new();
    if let Some(arr) = protocol
        .get("armsInterventionsModule")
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
            }
        }
    }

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
    })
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
}
