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

use crate::domain::research::{
    ClinicalTrialSearchHit, DatePrecision, LandscapeQuery, TrialArmGroup, TrialOutcome,
    TrialProtocolDetails, month_end, normalize_nct_id,
};
use crate::research_data::{BoxFuture, ClinicalTrialsProvider, ResearchDataError};

const STUDIES_API_BASE: &str = "https://clinicaltrials.gov/api/v2/studies";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(200);
const DEFAULT_USER_AGENT: &str = "Tome/0.1 (+https://github.com/JoaoLuis00/Tome)";
const MAX_PAGE_SIZE: usize = 50;
const STUDY_FIELDS: &str = "protocolSection.identificationModule.nctId,protocolSection.identificationModule.briefTitle,protocolSection.identificationModule.officialTitle,protocolSection.identificationModule.acronym,protocolSection.sponsorCollaboratorsModule.leadSponsor,protocolSection.sponsorCollaboratorsModule.collaborators,protocolSection.statusModule.overallStatus,protocolSection.statusModule.startDateStruct,protocolSection.statusModule.primaryCompletionDateStruct,protocolSection.statusModule.completionDateStruct,protocolSection.statusModule.lastUpdatePostDateStruct,protocolSection.statusModule.whyStopped,protocolSection.designModule,protocolSection.conditionsModule.conditions,protocolSection.armsInterventionsModule,protocolSection.outcomesModule,protocolSection.eligibilityModule,protocolSection.contactsLocationsModule.locations,hasResults";
const MAX_ELIGIBILITY_CRITERIA_CHARS: usize = 4_000;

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

    let locations = protocol
        .get("contactsLocationsModule")
        .and_then(|m| m.get("locations"))
        .and_then(Value::as_array);
    let site_count = locations.map(|arr| arr.len() as i64);
    let mut countries: Vec<String> = Vec::new();
    if let Some(arr) = locations {
        for loc in arr {
            if let Some(country) = opt_trimmed_str(loc.get("country"))
                && !countries.iter().any(|c| c.eq_ignore_ascii_case(&country))
            {
                countries.push(country);
            }
        }
        countries.sort();
    }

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

    #[tokio::test]
    #[ignore]
    async fn live_clinicaltrials_v2_deep_protocol_fetch() {
        let provider = ClinicalTrialsGovProvider::new();
        let hit = provider.fetch_study("NCT06068946").await.unwrap();
        let proto = hit.protocol.expect("live protocol should populate");
        assert!(!proto.primary_outcomes.is_empty());
        assert!(proto.study_type.is_some());
    }
}
