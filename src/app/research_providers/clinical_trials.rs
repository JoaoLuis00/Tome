//! Free ClinicalTrials.gov API v2 provider (`clinicaltrials.gov/api/v2/studies`).

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::str::FromStr;

use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde_json::Value;

use super::http::{
    DEFAULT_USER_AGENT, ThrottledClient, fetch_err, json_str, non_empty_str, url_with_params,
};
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
const MAX_PAGE_SIZE: usize = 50;
const STUDY_FIELDS: &str = "protocolSection.identificationModule.nctId,protocolSection.identificationModule.briefTitle,protocolSection.identificationModule.officialTitle,protocolSection.identificationModule.acronym,protocolSection.sponsorCollaboratorsModule.leadSponsor,protocolSection.sponsorCollaboratorsModule.collaborators,protocolSection.statusModule.overallStatus,protocolSection.statusModule.startDateStruct,protocolSection.statusModule.primaryCompletionDateStruct,protocolSection.statusModule.completionDateStruct,protocolSection.statusModule.lastUpdatePostDateStruct,protocolSection.statusModule.whyStopped,protocolSection.oversightModule,protocolSection.designModule,protocolSection.conditionsModule.conditions,protocolSection.armsInterventionsModule,protocolSection.outcomesModule,protocolSection.eligibilityModule,protocolSection.contactsLocationsModule.locations,hasResults";
const RESULTS_FIELDS: &str = "protocolSection.statusModule.resultsFirstPostDateStruct,hasResults,resultsSection.participantFlowModule,resultsSection.baselineCharacteristicsModule,resultsSection.outcomeMeasuresModule,resultsSection.adverseEventsModule";
const MAX_ELIGIBILITY_CRITERIA_CHARS: usize = 16_000;

pub struct ClinicalTrialsGovProvider {
    http: ThrottledClient,
}

impl Default for ClinicalTrialsGovProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ClinicalTrialsGovProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("clinicaltrials_gov", DEFAULT_USER_AGENT, 30, 200)
                .with_rate_limit_fetch_failed(),
        }
    }

    async fn fetch_json(
        &self,
        url: &str,
        query_params: &[(&str, String)],
    ) -> Result<Value, ResearchDataError> {
        let pairs: Vec<_> = query_params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let full_url = if pairs.is_empty() {
            url.to_string()
        } else {
            url_with_params("clinicaltrials_gov", url, &pairs)?
        };
        self.http.get_json_404_err(&full_url).await
    }

    async fn fetch_nct_json(
        &self,
        raw_nct: &str,
        fields: &str,
    ) -> Result<(String, Value), ResearchDataError> {
        let normalized =
            normalize_nct_id(raw_nct).map_err(|r| fetch_err("clinicaltrials_gov", r))?;
        let json = self
            .fetch_json(
                &format!("{STUDIES_API_BASE}/{normalized}"),
                &[("fields", fields.to_string())],
            )
            .await
            .map_err(|e| match e {
                ResearchDataError::NotFound { provider, .. } => ResearchDataError::NotFound {
                    provider,
                    resource: normalized.clone(),
                },
                other => other,
            })?;
        Ok((normalized, json))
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
        let (q, spons) = (
            query.trim().to_string(),
            sponsor.map(str::trim).unwrap_or("").to_string(),
        );
        let page_size = if limit == 0 {
            20
        } else {
            limit.min(MAX_PAGE_SIZE)
        };
        Box::pin(async move {
            if q.is_empty() && spons.is_empty() {
                return Ok(Vec::new());
            }
            if spons.is_empty()
                && let Ok(nct) = normalize_nct_id(&q)
            {
                return match self.fetch_study(&nct).await {
                    Ok(hit) => Ok(vec![hit]),
                    Err(ResearchDataError::NotFound { .. }) => Ok(Vec::new()),
                    Err(e) => Err(e),
                };
            }
            let mut params = vec![
                ("pageSize", page_size.to_string()),
                ("sort", "LastUpdatePostDate:desc".into()),
                ("fields", STUDY_FIELDS.into()),
            ];
            if !spons.is_empty() {
                params.push(("query.spons", spons));
            }
            if !q.is_empty() {
                params.push(("query.term", q));
            }
            parse_search_response_json(&self.fetch_json(STUDIES_API_BASE, &params).await?)
        })
    }

    fn fetch_study<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<ClinicalTrialSearchHit, ResearchDataError>> {
        let raw = nct_id.to_string();
        Box::pin(async move { parse_study_json(&self.fetch_nct_json(&raw, STUDY_FIELDS).await?.1) })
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
            parse_search_response_json(&self.fetch_json(STUDIES_API_BASE, &params).await?)
        })
    }

    fn fetch_study_results<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<CtGovResultReadout>, ResearchDataError>> {
        let raw = nct_id.to_string();
        Box::pin(async move {
            Ok(parse_study_results_json(
                &self.fetch_nct_json(&raw, RESULTS_FIELDS).await?.1,
            ))
        })
    }

    fn fetch_study_results_bundle<'a>(
        &'a self,
        trial_id: ClinicalTrialId,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<StudyResultsBundle, ResearchDataError>> {
        let raw = nct_id.to_string();
        Box::pin(async move {
            let (normalized, json) = self.fetch_nct_json(&raw, RESULTS_FIELDS).await?;
            Ok((
                parse_study_results_json(&json),
                parse_study_safety_profile_json(&json, trial_id, &normalized, Utc::now()),
            ))
        })
    }

    fn search_trial_inflections<'a>(
        &'a self,
        today: NaiveDate,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        Box::pin(async move {
            let (win_params, start_params) = build_inflection_query_params(today, limit);
            let (mut seen, mut combined) = (std::collections::HashSet::new(), Vec::new());
            for params in [win_params, start_params] {
                for hit in
                    parse_search_response_json(&self.fetch_json(STUDIES_API_BASE, &params).await?)?
                {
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
    let make = |adv: String| {
        vec![
            ("pageSize", page_size.to_string()),
            ("sort", "LastUpdatePostDate:desc".into()),
            ("fields", STUDY_FIELDS.into()),
            (
                "filter.overallStatus",
                "RECRUITING,ACTIVE_NOT_RECRUITING,NOT_YET_RECRUITING".into(),
            ),
            ("filter.advanced", adv),
        ]
    };
    (
        make(format!(
            "AREA[LeadSponsorClass]INDUSTRY AND AREA[Phase](PHASE2 OR PHASE3) AND AREA[PrimaryCompletionDate]RANGE[{today},{}]",
            today + ChronoDuration::days(365)
        )),
        make(format!(
            "AREA[LeadSponsorClass]INDUSTRY AND AREA[Phase](PHASE2 OR PHASE3) AND AREA[DesignAllocation]RANDOMIZED AND AREA[StartDate]RANGE[{},MAX]",
            today - ChronoDuration::days(180)
        )),
    )
}

pub(crate) fn build_landscape_query_params(query: &LandscapeQuery) -> Vec<(&'static str, String)> {
    let (cond, terms) = (query.condition.trim(), query.terms.trim());
    if cond.is_empty() && terms.is_empty() {
        return Vec::new();
    }
    let page_size = if query.limit == 0 {
        40
    } else {
        query.limit.min(MAX_PAGE_SIZE)
    };
    let mut params = vec![
        ("pageSize", page_size.to_string()),
        ("sort", "LastUpdatePostDate:desc".into()),
        ("fields", STUDY_FIELDS.into()),
    ];
    if !cond.is_empty() {
        params.push(("query.cond", cond.into()));
    }
    if !terms.is_empty() {
        params.push(("query.term", terms.into()));
    }
    let statuses = query
        .statuses
        .iter()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(",");
    if !statuses.is_empty() {
        params.push(("filter.overallStatus", statuses));
    }
    let phases: Vec<_> = query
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
    if !phases.is_empty() {
        params.push((
            "filter.advanced",
            format!("AREA[Phase]({})", phases.join(" OR ")),
        ));
    }
    params
}

pub(crate) fn parse_ctgov_date(raw: &str) -> Option<(NaiveDate, DatePrecision)> {
    let s = raw.trim();
    let is_digits = |p: &str, min_l, max_l| {
        (min_l..=max_l).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit())
    };
    let parts: Vec<_> = s.split('-').collect();
    match parts.as_slice() {
        [y, m, d] if is_digits(y, 4, 4) && is_digits(m, 1, 2) && is_digits(d, 1, 2) => Some((
            NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?,
            DatePrecision::Exact,
        )),
        [y, m] if is_digits(y, 4, 4) && is_digits(m, 1, 2) => Some((
            month_end(y.parse().ok()?, m.parse().ok()?)?,
            DatePrecision::Month,
        )),
        [y] if is_digits(y, 4, 4) => Some((
            NaiveDate::from_ymd_opt(y.parse().ok()?, 12, 31)?,
            DatePrecision::Year,
        )),
        _ => None,
    }
}

pub(crate) fn format_ctgov_phases(phases: &[String]) -> String {
    phases
        .iter()
        .filter_map(|p| {
            let t = p.trim();
            (!t.is_empty()).then(|| match t.to_ascii_uppercase().as_str() {
                "EARLY_PHASE1" => "Early Phase 1",
                "PHASE1" => "Phase 1",
                "PHASE2" => "Phase 2",
                "PHASE3" => "Phase 3",
                "PHASE4" => "Phase 4",
                "NA" | "NOT_APPLICABLE" => "N/A",
                _ => t,
            })
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

pub(crate) fn parse_study_json(study: &Value) -> Result<ClinicalTrialSearchHit, ResearchDataError> {
    let protocol = study.get("protocolSection").ok_or_else(|| {
        fetch_err(
            "clinicaltrials_gov",
            "missing protocolSection in ClinicalTrials.gov study payload",
        )
    })?;
    let ident = protocol.get("identificationModule");
    let raw_nct = ident
        .and_then(|m| m.get("nctId"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            fetch_err(
                "clinicaltrials_gov",
                "missing identificationModule.nctId in study payload",
            )
        })?;
    let nct_id = normalize_nct_id(raw_nct).map_err(|r| fetch_err("clinicaltrials_gov", r))?;
    let brief_title = ident
        .and_then(|m| json_str(m, "briefTitle").or_else(|| json_str(m, "officialTitle")))
        .unwrap_or_default();

    let sponsor_mod = protocol.get("sponsorCollaboratorsModule");
    let lead_sponsor = sponsor_mod.and_then(|m| m.get("leadSponsor"));
    let sponsor = lead_sponsor
        .and_then(|s| json_str(s, "name"))
        .unwrap_or_default();
    let collaborators = sponsor_mod
        .and_then(|m| m.get("collaborators"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|c| json_str(c, "name")).collect())
        .unwrap_or_default();

    let status_mod = protocol.get("statusModule");
    let struct_date = |k| {
        status_mod
            .and_then(|m| m.get(k))
            .and_then(|d| d.get("date"))
            .and_then(Value::as_str)
            .and_then(parse_ctgov_date)
    };
    let primary_completion = struct_date("primaryCompletionDateStruct");

    let design_mod = protocol.get("designModule");
    let design_info = design_mod.and_then(|m| m.get("designInfo"));
    let masking_info = design_info.and_then(|d| d.get("maskingInfo"));
    let raw_phases: Vec<_> = design_mod
        .and_then(|m| m.get("phases"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let enrollment_info = design_mod.and_then(|m| m.get("enrollmentInfo"));
    let conditions = protocol
        .pointer("/conditionsModule/conditions")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| non_empty_str(Some(v))).collect())
        .unwrap_or_default();

    let arms_mod = protocol.get("armsInterventionsModule");
    let (mut interventions, mut intervention_descriptions) =
        (Vec::<String>::new(), Vec::<String>::new());
    for item in arms_mod
        .and_then(|m| m.get("interventions"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(cleaned) = json_str(item, "name") {
            if !interventions
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&cleaned))
            {
                interventions.push(cleaned.clone());
            }
            if let Some(desc) = json_str(item, "description")
                && intervention_descriptions.len() < 12
            {
                intervention_descriptions.push(truncate_chars(&format!("{cleaned}: {desc}"), 500));
            }
        }
    }
    let arm_groups = arms_mod
        .and_then(|m| m.get("armGroups"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(TrialArmGroup {
                        label: json_str(item, "label")?,
                        arm_type: json_str(item, "type"),
                        description: json_str(item, "description"),
                        intervention_names: item
                            .get("interventionNames")
                            .and_then(Value::as_array)
                            .map(|n| n.iter().filter_map(|v| non_empty_str(Some(v))).collect())
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let outcomes_mod = protocol.get("outcomesModule");
    let elig_mod = protocol.get("eligibilityModule");
    let locations = protocol
        .pointer("/contactsLocationsModule/locations")
        .and_then(Value::as_array);
    let (
        mut countries,
        mut recruiting_sites,
        mut saw_loc_status,
        mut us_eu_sites,
        mut with_country,
    ) = (Vec::<String>::new(), 0u32, false, 0u64, 0u64);
    for loc in locations.into_iter().flatten() {
        if let Some(status) = json_str(loc, "status") {
            saw_loc_status = true;
            if status.eq_ignore_ascii_case("RECRUITING") {
                recruiting_sites = recruiting_sites.saturating_add(1);
            }
        }
        if let Some(country) = json_str(loc, "country") {
            with_country += 1;
            if is_us_eu_country(&country) {
                us_eu_sites += 1;
            }
            if !countries.iter().any(|c| c.eq_ignore_ascii_case(&country)) {
                countries.push(country);
            }
        }
    }
    countries.sort();

    let protocol_details = TrialProtocolDetails {
        acronym: ident.and_then(|m| json_str(m, "acronym")),
        sponsor: (!sponsor.is_empty()).then(|| sponsor.clone()),
        sponsor_class: lead_sponsor.and_then(|s| json_str(s, "class")),
        collaborators,
        study_type: design_mod.and_then(|m| json_str(m, "studyType")),
        allocation: design_info.and_then(|d| json_str(d, "allocation")),
        intervention_model: design_info.and_then(|d| json_str(d, "interventionModel")),
        masking: masking_info.and_then(|m| json_str(m, "masking")),
        masked_roles: masking_info
            .and_then(|m| m.get("whoMasked"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| non_empty_str(Some(v))).collect())
            .unwrap_or_default(),
        primary_purpose: design_info.and_then(|d| json_str(d, "primaryPurpose")),
        enrollment_type: enrollment_info.and_then(|e| json_str(e, "type")),
        start_date: struct_date("startDateStruct").map(|(d, _)| d),
        last_update_post_date: struct_date("lastUpdatePostDateStruct").map(|(d, _)| d),
        why_stopped: status_mod.and_then(|m| json_str(m, "whyStopped")),
        has_results: study
            .get("hasResults")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        site_count: locations.map(|a| a.len() as i64),
        countries,
        arm_groups,
        primary_outcomes: parse_outcomes(outcomes_mod.and_then(|m| m.get("primaryOutcomes"))),
        secondary_outcomes: parse_outcomes(outcomes_mod.and_then(|m| m.get("secondaryOutcomes"))),
        eligibility_sex: elig_mod.and_then(|m| json_str(m, "sex")),
        eligibility_min_age: elig_mod.and_then(|m| json_str(m, "minimumAge")),
        eligibility_max_age: elig_mod.and_then(|m| json_str(m, "maximumAge")),
        healthy_volunteers: elig_mod
            .and_then(|m| m.get("healthyVolunteers"))
            .and_then(Value::as_bool),
        eligibility_criteria: elig_mod
            .and_then(|m| json_str(m, "eligibilityCriteria"))
            .map(|s| truncate_chars(&s, MAX_ELIGIBILITY_CRITERIA_CHARS)),
        has_dmc: protocol
            .pointer("/oversightModule/oversightHasDmc")
            .and_then(Value::as_bool),
        recruiting_site_count: saw_loc_status.then_some(recruiting_sites),
        us_eu_site_share_pct: (with_country > 0).then(|| {
            (Decimal::from(us_eu_sites) * Decimal::from(100) / Decimal::from(with_country))
                .round_dp(1)
        }),
        intervention_descriptions,
    };

    Ok(ClinicalTrialSearchHit {
        nct_id,
        brief_title,
        sponsor,
        phase: format_ctgov_phases(&raw_phases),
        overall_status: status_mod
            .and_then(|m| json_str(m, "overallStatus"))
            .unwrap_or_default(),
        conditions,
        interventions,
        enrollment: enrollment_info
            .and_then(|e| e.get("count"))
            .and_then(Value::as_i64),
        primary_completion_date: primary_completion.map(|(d, _)| d),
        primary_completion_precision: primary_completion.map(|(_, p)| p),
        completion_date: struct_date("completionDateStruct").map(|(d, _)| d),
        protocol: Some(protocol_details),
    })
}

fn parse_outcomes(val: Option<&Value>) -> Vec<TrialOutcome> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|i| {
                    Some(TrialOutcome {
                        measure: json_str(i, "measure")?,
                        time_frame: json_str(i, "timeFrame"),
                        description: json_str(i, "description"),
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
        format!("{}…", s.chars().take(max_chars).collect::<String>())
    }
}

pub(crate) fn parse_search_response_json(
    root: &Value,
) -> Result<Vec<ClinicalTrialSearchHit>, ResearchDataError> {
    let studies = root
        .get("studies")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            fetch_err(
                "clinicaltrials_gov",
                "missing or invalid 'studies' array in ClinicalTrials.gov response",
            )
        })?;
    Ok(studies
        .iter()
        .filter_map(|s| parse_study_json(s).ok())
        .collect())
}

fn parse_decimal_loose(raw: &str) -> Option<Decimal> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['<', '>', '=', '≤', '≥'])
        .trim();
    (!trimmed.is_empty())
        .then(|| {
            Decimal::from_str(trimmed)
                .ok()
                .or_else(|| Decimal::from_scientific(trimmed).ok())
        })
        .flatten()
}

fn parse_p_value_loose(raw: &str) -> (Option<Decimal>, Option<String>) {
    let orig = raw.trim();
    if orig.is_empty() {
        return (None, None);
    }
    let without_paren = orig.split('(').next().unwrap_or(orig).trim();
    let s = if let Some(rest) = ["p ", "P ", "p=", "P="]
        .iter()
        .find_map(|p| without_paren.strip_prefix(p))
    {
        rest.trim()
    } else if ["p<", "P<", "p>", "P>"]
        .iter()
        .any(|p| without_paren.starts_with(p))
    {
        &without_paren[1..]
    } else {
        without_paren
    };
    let (is_lt, is_gt) = (s.starts_with('<'), s.starts_with('>') || s.starts_with('≥'));
    let token = s
        .trim_start_matches(['<', '>', '=', '≤', '≥'])
        .split_whitespace()
        .next()
        .unwrap_or("");
    let Some(val) = Decimal::from_str(token)
        .ok()
        .or_else(|| Decimal::from_scientific(token).ok())
        .filter(|v| *v >= Decimal::ZERO && *v <= Decimal::ONE)
    else {
        return (None, Some(format!("Reported pValue: '{orig}'")));
    };
    let alpha_05 = Decimal::new(5, 2);
    if is_gt {
        let out = (val >= alpha_05).then_some(val);
        return (out, Some(format!("Reported pValue: '{orig}'")));
    }
    if is_lt {
        let adjusted = if val == alpha_05 {
            Decimal::new(499, 4)
        } else {
            val
        };
        return (
            Some(adjusted),
            (adjusted != val).then(|| format!("Reported pValue: '{orig}'")),
        );
    }
    (Some(val), None)
}

fn parse_i64_loose(raw: &str) -> Option<i64> {
    raw.trim().parse().ok()
}

fn contains_word_ascii(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(word) {
        let (abs, right) = (start + pos, start + pos + word.len());
        if (abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric())
            && (right >= bytes.len() || !bytes[right].is_ascii_alphanumeric())
        {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn is_control_arm_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["placebo", "control", "standard of care", "sham", "vehicle"]
        .iter()
        .any(|k| lower.contains(k))
        || contains_word_ascii(&lower, "soc")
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

fn parse_denoms_counts(module: &Value) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    for d in module
        .get("denoms")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for c in d
            .get("counts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(gid), Some(n)) = (
                c.get("groupId").and_then(Value::as_str),
                c.get("value")
                    .and_then(Value::as_str)
                    .and_then(parse_i64_loose),
            ) {
                out.entry(gid.to_string()).or_insert(n);
            }
        }
    }
    out
}

fn parse_group_keys(module: &Value) -> HashMap<String, String> {
    module
        .get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| {
            Some((
                g.get("id")?.as_str()?.to_string(),
                json_str(g, "title")?.to_ascii_lowercase(),
            ))
        })
        .collect()
}

fn parse_participant_flow(results: &Value) -> (Vec<String>, HashMap<String, ParsedArmFlow>) {
    let (mut order, mut by_title) = (Vec::new(), HashMap::new());
    let Some(flow) = results.get("participantFlowModule") else {
        return (order, by_title);
    };
    let mut gid_to_key = HashMap::new();
    for g in flow
        .get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(id), Some(title)) = (g.get("id").and_then(Value::as_str), json_str(g, "title"))
        {
            let key = title.to_ascii_lowercase();
            gid_to_key.insert(id.to_string(), key.clone());
            if let Entry::Vacant(vac) = by_title.entry(key.clone()) {
                order.push(key);
                vac.insert(ParsedArmFlow {
                    display_title: title,
                    ..Default::default()
                });
            }
        }
    }

    if let Some(periods) = flow.get("periods").and_then(Value::as_array) {
        for (p_idx, period) in periods.iter().enumerate() {
            let is_last = p_idx + 1 == periods.len();
            for ms in period
                .get("milestones")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let mtype = ms
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_uppercase();
                for ach in ms
                    .get("achievements")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let (Some(gid), Some(num)) = (
                        ach.get("groupId").and_then(Value::as_str),
                        ach.get("numSubjects")
                            .and_then(Value::as_str)
                            .and_then(parse_i64_loose),
                    ) && let Some(entry) = gid_to_key.get(gid).and_then(|k| by_title.get_mut(k))
                    {
                        if mtype == "STARTED" && (p_idx == 0 || entry.started_n.is_none()) {
                            entry.started_n = Some(num);
                        } else if mtype == "NOT COMPLETED" {
                            entry.not_completed_n = Some(entry.not_completed_n.unwrap_or(0) + num);
                        } else if mtype == "COMPLETED" && (is_last || entry.completed_n.is_none()) {
                            entry.completed_n = Some(num);
                        }
                    }
                }
            }
            for rsn in period
                .get("dropWithdrawReasons")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let rtype = rsn
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_uppercase();
                for sr in rsn
                    .get("reasons")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let (Some(gid), Some(num)) = (
                        sr.get("groupId").and_then(Value::as_str),
                        sr.get("numSubjects")
                            .and_then(Value::as_str)
                            .and_then(parse_i64_loose),
                    ) && let Some(entry) = gid_to_key.get(gid).and_then(|k| by_title.get_mut(k))
                    {
                        if rtype.contains("ADVERSE") {
                            entry.ae_dropout_n = Some(entry.ae_dropout_n.unwrap_or(0) + num);
                        } else if rtype.contains("EFFICACY") {
                            entry.loe_dropout_n = Some(entry.loe_dropout_n.unwrap_or(0) + num);
                        } else {
                            entry.other_dropout_n = Some(entry.other_dropout_n.unwrap_or(0) + num);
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
    (d > 0 && n >= 0).then(|| {
        (Decimal::from(n) * Decimal::from(100) / Decimal::from(d))
            .clamp(Decimal::ZERO, Decimal::from(100))
            .round_dp(1)
    })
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
    let (mut order, mut by_title, mut sae_terms) = (Vec::new(), HashMap::new(), Vec::new());
    let Some(ae_mod) = results.get("adverseEventsModule") else {
        return (order, by_title, sae_terms);
    };
    for g in ae_mod
        .get("eventGroups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(title) = json_str(g, "title") else {
            continue;
        };
        let key = title.to_ascii_lowercase();
        if !by_title.contains_key(&key) {
            order.push(key.clone());
        }
        by_title.insert(
            key,
            ParsedArmSafetyEvents {
                display_title: title,
                sae_rate_pct: pct_ratio(
                    json_i64_loose(g.get("seriousNumAffected")),
                    json_i64_loose(g.get("seriousNumAtRisk")),
                ),
                other_ae_rate_pct: pct_ratio(
                    json_i64_loose(g.get("otherNumAffected")),
                    json_i64_loose(g.get("otherNumAtRisk")),
                ),
                mortality_rate_pct: pct_ratio(
                    json_i64_loose(g.get("deathsNumAffected")),
                    json_i64_loose(g.get("deathsNumAtRisk")),
                ),
            },
        );
    }
    for ev in ae_mod
        .get("seriousEvents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(t) = json_str(ev, "term") {
            let label = json_str(ev, "organSystem").map_or(t.clone(), |o| format!("{t} ({o})"));
            if !sae_terms
                .iter()
                .any(|x: &String| x.eq_ignore_ascii_case(&label))
            {
                sae_terms.push(label);
            }
        }
        if sae_terms.len() >= 30 {
            break;
        }
    }
    (order, by_title, sae_terms)
}

fn parse_baseline_characteristics(results: &Value) -> HashMap<String, ParsedArmBaseline> {
    let mut by_title: HashMap<String, ParsedArmBaseline> = HashMap::new();
    let Some(base_mod) = results.get("baselineCharacteristicsModule") else {
        return by_title;
    };
    let (gid_to_key, denom_by_gid) = (parse_group_keys(base_mod), parse_denoms_counts(base_mod));

    for m in base_mod
        .get("measures")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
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
        let is_age = title.contains("age")
            && (param_type.contains("MEAN") || param_type.contains("MEDIAN"))
            && (unit.is_empty() || unit.contains("year"));
        let is_sex = title.contains("sex");
        if !is_age && !is_sex {
            continue;
        }
        let is_pct = unit.contains("percent") || unit.contains('%');
        for cls in m
            .get("classes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for cat in cls
                .get("categories")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let is_female = cat
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains("female");
                for meas in cat
                    .get("measurements")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let Some((gid, val)) = meas.get("groupId").and_then(Value::as_str).zip(
                        meas.get("value")
                            .and_then(Value::as_str)
                            .and_then(parse_decimal_loose),
                    ) else {
                        continue;
                    };
                    let Some(key) = gid_to_key.get(gid) else {
                        continue;
                    };
                    let entry = by_title.entry(key.clone()).or_default();
                    if is_age && entry.age_mean.is_none() {
                        entry.age_mean = Some(val.round_dp(1));
                    }
                    if is_sex && is_female {
                        entry.female_pct = if is_pct {
                            Some(val.clamp(Decimal::ZERO, Decimal::from(100)).round_dp(1))
                        } else {
                            denom_by_gid.get(gid).filter(|&&d| d > 0).map(|&d| {
                                (val * Decimal::from(100) / Decimal::from(d))
                                    .clamp(Decimal::ZERO, Decimal::from(100))
                                    .round_dp(1)
                            })
                        };
                    }
                }
            }
        }
    }
    by_title
}

fn select_primary_analysis(analyses: Option<&Vec<Value>>) -> Option<&Value> {
    let arr = analyses?;
    arr.iter()
        .find(|a| {
            a.get("pValue")
                .and_then(Value::as_str)
                .and_then(|s| parse_p_value_loose(s).0)
                .is_some()
        })
        .or_else(|| arr.first())
}

pub(crate) fn parse_study_results_json(study: &Value) -> Vec<CtGovResultReadout> {
    let Some(results) = study.get("resultsSection") else {
        return Vec::new();
    };
    let readout_date = study
        .pointer("/protocolSection/statusModule/resultsFirstPostDateStruct/date")
        .and_then(Value::as_str)
        .and_then(parse_ctgov_date)
        .map(|(d, _)| d);

    let (_, flow_by_title) = parse_participant_flow(results);
    let (_, ae_by_title, _) = parse_adverse_events(results);
    let baseline_by_title = parse_baseline_characteristics(results);

    let Some(measures) = results
        .pointer("/outcomeMeasuresModule/outcomeMeasures")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let primary: Vec<_> = measures
        .iter()
        .filter(|m| {
            m.get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("PRIMARY"))
        })
        .collect();
    let selected: Vec<_> = if primary.is_empty() {
        measures.iter().take(2).collect()
    } else {
        primary.into_iter().take(4).collect()
    };

    let mut out = Vec::new();
    for m in selected {
        let base_ep = json_str(m, "title").unwrap_or_else(|| "Primary Outcome".into());
        let ep_title = match json_str(m, "timeFrame") {
            Some(tf)
                if !base_ep
                    .to_ascii_lowercase()
                    .contains(&tf.to_ascii_lowercase()) =>
            {
                format!("{base_ep} ({tf})")
            }
            _ => base_ep,
        };
        let ep_lower = ep_title.to_ascii_lowercase();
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
        let dispersion_type = m
            .get("dispersionType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();

        let analyses_arr = m.get("analyses").and_then(Value::as_array);
        let analysis = select_primary_analysis(analyses_arr);
        let analysis_param = analysis
            .and_then(|a| a.get("paramType"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();

        let is_count = param_type == "COUNT_OF_PARTICIPANTS"
            || (unit.contains("participant") && !unit.contains("percent") && !unit.contains('%'));
        let is_pct = unit.contains("percent") || unit.contains('%');
        let is_time = ["month", "day", "week", "year"]
            .iter()
            .any(|u| unit.contains(u));

        let endpoint_type = if analysis_param.contains("hazard") {
            ReadoutEndpointType::TimeToEvent
        } else if is_pct
            || is_count
            || ["percentage", "proportion", "response rate"]
                .iter()
                .any(|k| ep_lower.contains(k))
        {
            ReadoutEndpointType::Binary
        } else if is_time || ep_lower.contains("survival") || ep_lower.contains("time to") {
            ReadoutEndpointType::TimeToEvent
        } else if param_type.contains("MEAN") || param_type.contains("LEAST_SQUARES") {
            ReadoutEndpointType::Continuous
        } else {
            ReadoutEndpointType::Other
        };

        let analyzed_by_gid = parse_denoms_counts(m);
        let (mut meas_by_gid, mut extra_class_rows) = (HashMap::new(), Vec::new());
        if let Some(classes) = m.get("classes").and_then(Value::as_array) {
            let multi_class = classes.len() > 1;
            for (c_idx, cls) in classes.iter().enumerate() {
                let cls_title = json_str(cls, "title");
                for meas in cls
                    .get("categories")
                    .and_then(Value::as_array)
                    .and_then(|c| c.first())
                    .and_then(|c| c.get("measurements"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let Some(gid) = meas.get("groupId").and_then(Value::as_str) else {
                        continue;
                    };
                    let (val, spread) = (
                        meas.get("value")
                            .and_then(Value::as_str)
                            .and_then(parse_decimal_loose),
                        meas.get("spread")
                            .and_then(Value::as_str)
                            .and_then(parse_decimal_loose),
                    );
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

        let (mut arms, mut gid_to_name) = (Vec::new(), HashMap::new());
        for g in m
            .get("groups")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(gid) = g.get("id").and_then(Value::as_str) else {
                continue;
            };
            let arm_name = json_str(g, "title").unwrap_or_else(|| gid.to_string());
            gid_to_name.insert(gid.to_string(), arm_name.clone());
            let key = arm_name.to_ascii_lowercase();
            let analyzed_n = analyzed_by_gid.get(gid).copied();
            let (flow, ae, base) = (
                flow_by_title.get(&key),
                ae_by_title.get(&key),
                baseline_by_title.get(&key),
            );

            let (enrolled_n, discontinued_n, ae_dropout_n, loe_dropout_n, ae_disc_pct) = match flow
            {
                Some(f) => {
                    let disc = f.not_completed_n.or_else(|| {
                        f.started_n
                            .zip(f.completed_n)
                            .and_then(|(s, c)| (s >= c && c >= 0).then_some(s - c))
                    });
                    let enrolled = f.started_n.or(analyzed_n);
                    (
                        enrolled,
                        disc,
                        f.ae_dropout_n,
                        f.loe_dropout_n,
                        pct_ratio(f.ae_dropout_n, enrolled),
                    )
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
                is_count,
                is_pct,
                &unit,
                &dispersion_type,
                analyzed_n,
                val,
                spread,
            );
            arms.push(arm);
        }

        for (gid, cls_title, val, spread) in extra_class_rows.into_iter().take(6) {
            let base_name = gid_to_name.get(&gid).cloned().unwrap_or(gid.clone());
            let analyzed_n = analyzed_by_gid.get(&gid).copied();
            let mut arm = ReadoutArmResult {
                arm_name: format!("{base_name} [{cls_title}]"),
                is_control: is_control_arm_name(&base_name),
                enrolled_n: analyzed_n,
                analyzed_n,
                ..Default::default()
            };
            populate_arm_efficacy(
                &mut arm,
                endpoint_type,
                is_count,
                is_pct,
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
            .and_then(Value::as_str)
            .map(parse_p_value_loose)
            .unwrap_or((None, None));
        let a_dec = |k| {
            analysis
                .and_then(|a| a.get(k))
                .and_then(Value::as_str)
                .and_then(parse_decimal_loose)
        };
        let param_val = a_dec("paramValue");
        let effect_size_label = match (
            analysis
                .and_then(|a| a.get("paramType"))
                .and_then(Value::as_str),
            analysis
                .and_then(|a| a.get("paramValue"))
                .and_then(Value::as_str),
        ) {
            (Some(pt), Some(pv)) => format!("{pt}: {pv}"),
            (None, Some(pv)) => pv.to_string(),
            _ => String::new(),
        };
        let mut notes = Vec::new();
        if let Some(sm) = analysis
            .and_then(|a| a.get("statisticalMethod"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            notes.push(format!("Method: {sm}"));
        }
        if let Some(pn) = p_value_note {
            notes.push(pn);
        }
        if let Some(pc) = analysis.and_then(|a| json_str(a, "pValueComment")) {
            notes.push(format!("pValueComment: {pc}"));
        }
        if let Some(arr) = analyses_arr.filter(|a| a.len() > 1) {
            notes.push(format!("{} analyses reported", arr.len()));
        }

        out.push(CtGovResultReadout {
            title: if ep_title.chars().count() > 72 {
                format!(
                    "CT.gov: {}…",
                    ep_title.chars().take(72).collect::<String>().trim_end()
                )
            } else {
                format!("CT.gov: {ep_title}")
            },
            readout_date,
            primary_endpoint_name: ep_title,
            endpoint_type,
            effect_size_label,
            hazard_ratio: analysis_param
                .contains("hazard")
                .then_some(param_val)
                .flatten(),
            ci_lower: a_dec("ciLowerLimit"),
            ci_upper: a_dec("ciUpperLimit"),
            p_value,
            arms,
            raw_notes: if notes.is_empty() {
                "Imported from ClinicalTrials.gov resultsSection.".into()
            } else {
                format!(
                    "Imported from ClinicalTrials.gov resultsSection ({}).",
                    notes.join("; ")
                )
            },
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
                if is_count_measure || (!is_percent_measure && v > Decimal::from(100)) {
                    arm.responder_n = v.trunc().to_string().parse().ok();
                    if let Some(n) = analyzed_n.filter(|&n| n > 0) {
                        arm.response_rate_pct = Some(
                            (v * Decimal::from(100) / Decimal::from(n))
                                .clamp(Decimal::ZERO, Decimal::from(100))
                                .round_dp(1),
                        );
                    }
                } else {
                    arm.response_rate_pct = Some(v.round_dp(1));
                }
            }
        }
        ReadoutEndpointType::Continuous => {
            arm.mean_change = val;
            arm.sd = match (spread, dispersion_type) {
                (Some(s), "STANDARD_DEVIATION" | "") => Some(s),
                (Some(s), "STANDARD_ERROR") => analyzed_n.filter(|&n| n > 0).and_then(|n| {
                    Decimal::try_from(s.to_string().parse::<f64>().ok()? * (n as f64).sqrt())
                        .ok()
                        .map(|d| d.round_dp(2))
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
        ReadoutEndpointType::Other => arm.mean_change = val,
    }
}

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

    let mut efficacy_by_title = HashMap::new();
    if let Some(first_ro) = parse_study_results_json(study).first() {
        for arm in &first_ro.arms {
            let eff = match first_ro.endpoint_type {
                ReadoutEndpointType::Binary => (arm.response_rate_pct, Some("%".into())),
                ReadoutEndpointType::TimeToEvent => (arm.median_tte_months, Some("months".into())),
                ReadoutEndpointType::Continuous | ReadoutEndpointType::Other => {
                    (arm.mean_change, None)
                }
            };
            efficacy_by_title
                .entry(arm.arm_name.to_ascii_lowercase())
                .or_insert(eff);
        }
    }

    let mut ordered_keys = Vec::new();
    for k in flow_order.into_iter().chain(ae_order) {
        if !ordered_keys.contains(&k) {
            ordered_keys.push(k);
        }
    }
    if ordered_keys.is_empty() && sae_terms.is_empty() {
        return None;
    }

    let arms = ordered_keys
        .into_iter()
        .map(|key| {
            let (flow, ae, base, eff) = (
                flow_by_title.get(&key),
                ae_by_title.get(&key),
                baseline_by_title.get(&key),
                efficacy_by_title.get(&key),
            );
            let arm_name = flow
                .map(|f| f.display_title.clone())
                .or_else(|| ae.map(|a| a.display_title.clone()))
                .unwrap_or(key);
            let (dose_label, dose_numeric, dose_unit) = extract_dose_from_label(&arm_name);
            let started_n = flow.and_then(|f| f.started_n);
            let (ae_dropout_n, loe_n) = (
                flow.and_then(|f| f.ae_dropout_n),
                flow.and_then(|f| f.loe_dropout_n),
            );
            ArmSafetySlice {
                arm_name,
                dose_label,
                dose_numeric,
                dose_unit,
                started_n,
                completed_n: flow.and_then(|f| f.completed_n),
                ae_dropout_n,
                lack_of_efficacy_dropout_n: loe_n,
                other_dropout_n: flow.and_then(|f| f.other_dropout_n),
                ae_dropout_pct: pct_ratio(ae_dropout_n, started_n),
                loe_dropout_pct: pct_ratio(loe_n, started_n),
                sae_rate_pct: ae.and_then(|a| a.sae_rate_pct),
                other_ae_rate_pct: ae.and_then(|a| a.other_ae_rate_pct),
                mortality_rate_pct: ae.and_then(|a| a.mortality_rate_pct),
                efficacy_value: eff.and_then(|(v, _)| *v),
                efficacy_unit: eff.and_then(|(_, u)| u.clone()),
                baseline_age_mean: base.and_then(|b| b.age_mean),
                baseline_female_pct: base.and_then(|b| b.female_pct),
                ..Default::default()
            }
        })
        .collect();

    Some(TrialSafetyProfile {
        trial_id,
        nct_id: nct_id.into(),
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
            "studies": [{
                "protocolSection": {
                    "identificationModule": { "nctId": "NCT06068946", "briefTitle": "A Phase 2 Study of VK2735 in Adults With Obesity (VENTURE)" },
                    "sponsorCollaboratorsModule": { "leadSponsor": { "name": "Viking Therapeutics, Inc." } },
                    "statusModule": { "overallStatus": "ACTIVE_NOT_RECRUITING", "primaryCompletionDateStruct": { "date": "2026-09", "type": "ESTIMATED" }, "completionDateStruct": { "date": "2027-02-15", "type": "ESTIMATED" } },
                    "designModule": { "phases": ["PHASE2", "PHASE3"], "enrollmentInfo": { "count": 176, "type": "ACTUAL" } },
                    "conditionsModule": { "conditions": ["Obesity", "Overweight"] },
                    "armsInterventionsModule": { "interventions": [{ "type": "DRUG", "name": "VK2735" }, { "type": "DRUG", "name": "vk2735" }, { "type": "OTHER", "name": "Placebo" }] }
                }
            }]
        });
        let hits = parse_search_response_json(&payload).unwrap();
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        assert_eq!(
            (
                h.nct_id.as_str(),
                h.sponsor.as_str(),
                h.phase.as_str(),
                h.overall_status.as_str()
            ),
            (
                "NCT06068946",
                "Viking Therapeutics, Inc.",
                "Phase 2 / Phase 3",
                "ACTIVE_NOT_RECRUITING"
            )
        );
        assert_eq!(
            (
                h.enrollment,
                h.primary_completion_date,
                h.primary_completion_precision,
                h.completion_date
            ),
            (
                Some(176),
                NaiveDate::from_ymd_opt(2026, 9, 30),
                Some(DatePrecision::Month),
                NaiveDate::from_ymd_opt(2027, 2, 15)
            )
        );
        assert_eq!(
            (&h.conditions, &h.interventions),
            (
                &vec!["Obesity".into(), "Overweight".into()],
                &vec!["VK2735".into(), "Placebo".into()]
            )
        );
    }

    #[test]
    fn ctgov_helpers_handle_malformed_dates_unknown_phases_official_title_and_missing_studies() {
        for bad in ["-202", "+2026-+02", "2026-02-99"] {
            assert_eq!(parse_ctgov_date(bad), None);
        }
        assert_eq!(
            format_ctgov_phases(&["PHASE2".into(), "CUSTOM".into(), " ".into()]),
            "Phase 2 / CUSTOM"
        );
        assert_eq!(format_ctgov_phases(&[" ".into()]), "");

        let study = json!({ "protocolSection": { "identificationModule": { "nctId": "NCT06068946", "briefTitle": "", "officialTitle": "Official Study Title Fallback" } } });
        assert_eq!(
            parse_study_json(&study).unwrap().brief_title,
            "Official Study Title Fallback"
        );
        assert!(parse_search_response_json(&json!({ "error": "bad" })).is_err());
    }

    #[test]
    fn parses_deep_protocol_details_and_builds_landscape_params() {
        let payload = json!({
            "hasResults": true,
            "protocolSection": {
                "identificationModule": { "nctId": "NCT05551234", "briefTitle": "VENTURE Phase 3", "acronym": "VENTURE" },
                "sponsorCollaboratorsModule": { "leadSponsor": { "name": "Viking Therapeutics", "class": "INDUSTRY" }, "collaborators": [{ "name": "Partner Pharma" }] },
                "statusModule": { "overallStatus": "TERMINATED", "startDateStruct": { "date": "2024-01-15" }, "lastUpdatePostDateStruct": { "date": "2026-04-02" }, "whyStopped": "Terminated due to futility at interim analysis" },
                "designModule": {
                    "studyType": "INTERVENTIONAL", "phases": ["PHASE3"], "enrollmentInfo": { "count": 320, "type": "ACTUAL" },
                    "designInfo": { "allocation": "RANDOMIZED", "interventionModel": "PARALLEL", "primaryPurpose": "TREATMENT", "maskingInfo": { "masking": "DOUBLE", "whoMasked": ["PARTICIPANT", "INVESTIGATOR"] } }
                },
                "armsInterventionsModule": {
                    "armGroups": [{ "label": "Drug A", "type": "EXPERIMENTAL", "description": "Once weekly", "interventionNames": ["Drug: Drug A"] }, { "label": "Placebo", "type": "PLACEBO_COMPARATOR" }],
                    "interventions": [{ "name": "Drug A" }, { "name": "Placebo" }]
                },
                "outcomesModule": {
                    "primaryOutcomes": [{ "measure": "Percent Change in Body Weight", "timeFrame": "52 weeks" }],
                    "secondaryOutcomes": [{ "measure": "Incidence of TEAEs", "timeFrame": "56 weeks" }]
                },
                "eligibilityModule": { "sex": "ALL", "minimumAge": "18 Years", "maximumAge": "75 Years", "healthyVolunteers": false, "eligibilityCriteria": "Inclusion: BMI >= 30" },
                "contactsLocationsModule": { "locations": [{ "country": "United States" }, { "country": "United States" }, { "country": "Germany" }] }
            }
        });
        let p = parse_study_json(&payload)
            .unwrap()
            .protocol
            .expect("protocol parsed");
        assert_eq!(
            (
                p.acronym.as_deref(),
                p.sponsor_class.as_deref(),
                &p.collaborators
            ),
            (
                Some("VENTURE"),
                Some("INDUSTRY"),
                &vec!["Partner Pharma".into()]
            )
        );
        assert_eq!(
            (
                p.allocation.as_deref(),
                p.masking.as_deref(),
                p.enrollment_type.as_deref(),
                p.has_results
            ),
            (Some("RANDOMIZED"), Some("DOUBLE"), Some("ACTUAL"), true)
        );
        assert_eq!(
            (
                p.masked_roles.as_slice(),
                p.why_stopped.as_deref(),
                p.site_count
            ),
            (
                ["PARTICIPANT".to_string(), "INVESTIGATOR".to_string()].as_slice(),
                Some("Terminated due to futility at interim analysis"),
                Some(3)
            )
        );
        assert_eq!(
            (
                p.countries.as_slice(),
                p.arm_groups.len(),
                p.primary_outcomes.len(),
                p.secondary_outcomes.len()
            ),
            (
                ["Germany".to_string(), "United States".to_string()].as_slice(),
                2,
                1,
                1
            )
        );
        assert_eq!(
            (p.eligibility_sex.as_deref(), p.healthy_volunteers),
            (Some("ALL"), Some(false))
        );

        let params = build_landscape_query_params(&LandscapeQuery {
            condition: "Obesity".into(),
            terms: "GLP-1".into(),
            statuses: vec!["RECRUITING".into(), "TERMINATED".into()],
            phases: vec!["Phase 2".into(), "Phase 3".into()],
            limit: 30,
        });
        for expected in [
            ("query.cond", "Obesity"),
            ("query.term", "GLP-1"),
            ("filter.overallStatus", "RECRUITING,TERMINATED"),
            ("filter.advanced", "AREA[Phase](PHASE2 OR PHASE3)"),
        ] {
            assert!(params.iter().any(|(k, v)| (*k, v.as_str()) == expected));
        }
    }

    #[test]
    fn parses_ctgov_results_section_into_structured_readouts() {
        let payload = json!({
            "hasResults": true,
            "protocolSection": { "statusModule": { "resultsFirstPostDateStruct": { "date": "2026-02-15" } } },
            "resultsSection": {
                "participantFlowModule": {
                    "groups": [{ "id": "FG000", "title": "Drug 100mg" }, { "id": "FG001", "title": "Placebo" }],
                    "periods": [{ "milestones": [
                        { "type": "STARTED", "achievements": [{ "groupId": "FG000", "numSubjects": "120" }, { "groupId": "FG001", "numSubjects": "120" }] },
                        { "type": "COMPLETED", "achievements": [{ "groupId": "FG000", "numSubjects": "108" }, { "groupId": "FG001", "numSubjects": "114" }] },
                        { "type": "NOT COMPLETED", "achievements": [{ "groupId": "FG000", "numSubjects": "12" }, { "groupId": "FG001", "numSubjects": "6" }] }
                    ] }]
                },
                "outcomeMeasuresModule": { "outcomeMeasures": [{
                    "type": "PRIMARY", "title": "Percentage of Participants Achieving ACR50 at Week 24", "paramType": "NUMBER", "unitOfMeasure": "percentage of participants",
                    "groups": [{ "id": "OG000", "title": "Drug 100mg" }, { "id": "OG001", "title": "Placebo" }],
                    "denoms": [{ "units": "Participants", "counts": [{ "groupId": "OG000", "value": "118" }, { "groupId": "OG001", "value": "119" }] }],
                    "classes": [{ "categories": [{ "measurements": [{ "groupId": "OG000", "value": "52.5" }, { "groupId": "OG001", "value": "24.4" }] }] }],
                    "analyses": [{ "pValue": "<0.0001", "statisticalMethod": "Cochran-Mantel-Haenszel", "paramType": "Risk Difference", "paramValue": "28.1", "ciLowerLimit": "16.2", "ciUpperLimit": "40.0" }]
                }] }
            }
        });
        let readouts = parse_study_results_json(&payload);
        assert_eq!(readouts.len(), 1);
        let r = &readouts[0];
        assert_eq!(
            (r.readout_date, r.endpoint_type, r.arms.len()),
            (
                NaiveDate::from_ymd_opt(2026, 2, 15),
                ReadoutEndpointType::Binary,
                2
            )
        );
        assert_eq!(
            (r.p_value, r.ci_lower, r.ci_upper),
            (
                Some(Decimal::from_str("0.0001").unwrap()),
                Some(Decimal::from_str("16.2").unwrap()),
                Some(Decimal::from_str("40.0").unwrap())
            )
        );
        assert_eq!(
            (
                r.arms[0].enrolled_n,
                r.arms[0].analyzed_n,
                r.arms[0].discontinued_n,
                r.arms[0].response_rate_pct
            ),
            (
                Some(120),
                Some(118),
                Some(12),
                Some(Decimal::from_str("52.5").unwrap())
            )
        );
        assert!(r.arms[1].is_control);
    }

    #[test]
    fn parses_ctgov_count_of_participants_inequality_p_values_and_time_units() {
        let payload = json!({
            "resultsSection": { "outcomeMeasuresModule": { "outcomeMeasures": [
                {
                    "type": "PRIMARY", "title": "Complete Remission Count", "timeFrame": "Week 24", "paramType": "COUNT_OF_PARTICIPANTS", "unitOfMeasure": "participants",
                    "groups": [{ "id": "OG000", "title": "Active Drug" }, { "id": "OG001", "title": "Socazolimab Control" }],
                    "denoms": [{ "counts": [{ "groupId": "OG000", "value": "50" }, { "groupId": "OG001", "value": "50" }] }],
                    "classes": [{ "categories": [{ "measurements": [{ "groupId": "OG000", "value": "25" }, { "groupId": "OG001", "value": "10" }] }] }],
                    "analyses": [{ "pValue": "<0.05" }]
                },
                {
                    "type": "PRIMARY", "title": "Progression-Free Survival", "paramType": "MEDIAN", "unitOfMeasure": "days",
                    "groups": [{ "id": "OG000", "title": "Drug" }, { "id": "OG001", "title": "Placebo" }],
                    "denoms": [{ "counts": [{ "groupId": "OG000", "value": "100" }, { "groupId": "OG001", "value": "100" }] }],
                    "classes": [{ "categories": [{ "measurements": [{ "groupId": "OG000", "value": "365" }, { "groupId": "OG001", "value": "183" }] }] }],
                    "analyses": [{ "pValue": ">0.04", "paramType": "Hazard Ratio (HR)", "paramValue": "0.85" }]
                }
            ] } }
        });
        let readouts = parse_study_results_json(&payload);
        assert_eq!(readouts.len(), 2);
        let (bin, tte) = (&readouts[0], &readouts[1]);
        assert_eq!(
            (
                bin.endpoint_type,
                bin.arms[0].responder_n,
                bin.arms[0].response_rate_pct
            ),
            (
                ReadoutEndpointType::Binary,
                Some(25),
                Some(Decimal::from_str("50.0").unwrap())
            )
        );
        assert_eq!(
            (bin.arms[1].responder_n, bin.arms[1].response_rate_pct),
            (Some(10), Some(Decimal::from_str("20.0").unwrap()))
        );
        assert!(bin.p_value.unwrap() < Decimal::from_str("0.05").unwrap());
        assert_eq!(
            (tte.endpoint_type, tte.p_value),
            (ReadoutEndpointType::TimeToEvent, None)
        );
        assert!(
            tte.arms[0].median_tte_months.unwrap() > Decimal::from(11)
                && tte.arms[0].median_tte_months.unwrap() < Decimal::from(13)
        );
    }

    #[test]
    fn parses_phase_8b_protocol_dmc_sites_and_safety_profile_results() {
        let study = json!({
            "hasResults": true,
            "protocolSection": {
                "identificationModule": { "nctId": "NCT08880001", "briefTitle": "Dose-Finding Study of BX-100" },
                "sponsorCollaboratorsModule": { "leadSponsor": { "name": "BioX Corp", "class": "INDUSTRY" } },
                "statusModule": { "overallStatus": "COMPLETED", "resultsFirstPostDateStruct": { "date": "2026-04-10" } },
                "oversightModule": { "oversightHasDmc": true },
                "designModule": { "phases": ["PHASE2"], "enrollmentInfo": { "count": 120, "type": "ACTUAL" } },
                "armsInterventionsModule": { "interventions": [{ "name": "BX-100", "description": "Oral small-molecule inhibitor QD" }] },
                "contactsLocationsModule": { "locations": [{ "country": "United States", "status": "RECRUITING" }, { "country": "Germany", "status": "RECRUITING" }, { "country": "Japan", "status": "COMPLETED" }, { "country": "China", "status": "RECRUITING" }] }
            },
            "resultsSection": {
                "participantFlowModule": {
                    "groups": [{ "id": "FG000", "title": "BX-100 50 mg" }, { "id": "FG001", "title": "BX-100 150 mg" }],
                    "periods": [
                        {
                            "title": "Induction",
                            "milestones": [{ "type": "STARTED", "achievements": [{ "groupId": "FG000", "numSubjects": "60" }, { "groupId": "FG001", "numSubjects": "60" }] }, { "type": "COMPLETED", "achievements": [{ "groupId": "FG000", "numSubjects": "55" }, { "groupId": "FG001", "numSubjects": "46" }] }],
                            "dropWithdrawReasons": [{ "type": "Adverse Event", "reasons": [{ "groupId": "FG000", "numSubjects": "2" }, { "groupId": "FG001", "numSubjects": "10" }] }, { "type": "Lack of Efficacy", "reasons": [{ "groupId": "FG000", "numSubjects": "3" }, { "groupId": "FG001", "numSubjects": "4" }] }]
                        },
                        {
                            "title": "Maintenance",
                            "milestones": [{ "type": "COMPLETED", "achievements": [{ "groupId": "FG000", "numSubjects": "52" }, { "groupId": "FG001", "numSubjects": "40" }] }],
                            "dropWithdrawReasons": [{ "type": "Adverse Event", "reasons": [{ "groupId": "FG000", "numSubjects": "1" }, { "groupId": "FG001", "numSubjects": "4" }] }]
                        }
                    ]
                },
                "baselineCharacteristicsModule": {
                    "groups": [{ "id": "BG000", "title": "BX-100 50 mg" }, { "id": "BG001", "title": "BX-100 150 mg" }],
                    "denoms": [{ "counts": [{ "groupId": "BG000", "value": "60" }, { "groupId": "BG001", "value": "60" }] }],
                    "measures": [
                        { "title": "Age, Continuous", "paramType": "MEAN", "unitOfMeasure": "years", "classes": [{ "categories": [{ "measurements": [{ "groupId": "BG000", "value": "58.2" }, { "groupId": "BG001", "value": "63.4" }] }] }] },
                        { "title": "Sex: Female, Male", "unitOfMeasure": "participants", "classes": [{ "categories": [{ "title": "Female", "measurements": [{ "groupId": "BG000", "value": "30" }, { "groupId": "BG001", "value": "39" }] }] }] }
                    ]
                },
                "adverseEventsModule": {
                    "eventGroups": [
                        { "id": "EG000", "title": "BX-100 50 mg", "seriousNumAffected": 4, "seriousNumAtRisk": 60, "otherNumAffected": 20, "otherNumAtRisk": 60, "deathsNumAffected": 0, "deathsNumAtRisk": 60 },
                        { "id": "EG001", "title": "BX-100 150 mg", "seriousNumAffected": 18, "seriousNumAtRisk": 60, "otherNumAffected": 42, "otherNumAtRisk": 60, "deathsNumAffected": 1, "deathsNumAtRisk": 60 }
                    ],
                    "seriousEvents": [{ "term": "Hepatotoxicity", "organSystem": "Hepatobiliary disorders" }]
                },
                "outcomeMeasuresModule": { "outcomeMeasures": [{
                    "type": "PRIMARY", "title": "Response Rate at Week 12", "paramType": "NUMBER", "unitOfMeasure": "percentage of participants",
                    "groups": [{ "id": "OG000", "title": "BX-100 50 mg" }, { "id": "OG001", "title": "BX-100 150 mg" }],
                    "denoms": [{ "counts": [{ "groupId": "OG000", "value": "60" }, { "groupId": "OG001", "value": "60" }] }],
                    "classes": [{ "categories": [{ "measurements": [{ "groupId": "OG000", "value": "48.3" }, { "groupId": "OG001", "value": "42.0" }] }] }]
                }] }
            }
        });

        let proto = parse_study_json(&study)
            .unwrap()
            .protocol
            .expect("protocol details parsed");
        assert_eq!(
            (
                proto.has_dmc,
                proto.recruiting_site_count,
                proto.us_eu_site_share_pct,
                proto.intervention_descriptions.len()
            ),
            (
                Some(true),
                Some(3),
                Some(Decimal::from_str("50.0").unwrap()),
                1
            )
        );

        let safety = parse_study_safety_profile_json(
            &study,
            ClinicalTrialId::new(),
            "NCT08880001",
            Utc::now(),
        )
        .expect("safety profile parsed");
        assert_eq!(safety.arms.len(), 2);
        assert_eq!(
            (
                safety.arms[0].ae_dropout_n,
                safety.arms[0].lack_of_efficacy_dropout_n,
                safety.arms[0].sae_rate_pct
            ),
            (Some(3), Some(3), Some(Decimal::from_str("6.7").unwrap()))
        );
        assert_eq!(
            (
                safety.arms[0].baseline_age_mean,
                safety.arms[0].baseline_female_pct
            ),
            (
                Some(Decimal::from_str("58.2").unwrap()),
                Some(Decimal::from_str("50.0").unwrap())
            )
        );
        assert_eq!(
            (
                safety.arms[1].ae_dropout_n,
                safety.arms[1].sae_rate_pct,
                safety.arms[1].dose_numeric
            ),
            (
                Some(14),
                Some(Decimal::from_str("30.0").unwrap()),
                Some(Decimal::from(150))
            )
        );
        assert_eq!(
            safety.sae_terms,
            vec!["Hepatotoxicity (Hepatobiliary disorders)"]
        );

        let readouts = parse_study_results_json(&study);
        assert_eq!(
            (
                readouts.len(),
                readouts[0].arms[1].sae_rate_pct,
                readouts[0].arms[1].ae_dropout_n
            ),
            (1, Some(Decimal::from_str("30.0").unwrap()), Some(14))
        );
    }

    #[tokio::test]
    #[ignore]
    async fn live_clinicaltrials_v2_deep_protocol_fetch() {
        let proto = ClinicalTrialsGovProvider::new()
            .fetch_study("NCT06068946")
            .await
            .unwrap()
            .protocol
            .expect("live protocol should populate");
        assert!(!proto.primary_outcomes.is_empty() && proto.study_type.is_some());
    }

    #[test]
    fn build_inflection_query_params_targets_industry_p23_windows() {
        let (win, start) =
            build_inflection_query_params(NaiveDate::from_ymd_opt(2026, 12, 17).unwrap(), 25);
        let win_adv = win
            .iter()
            .find(|(k, _)| *k == "filter.advanced")
            .unwrap()
            .1
            .as_str();
        assert!(
            win_adv.contains("AREA[LeadSponsorClass]INDUSTRY")
                && win_adv.contains("RANGE[2026-12-17,2027-12-17]")
        );
        let start_adv = start
            .iter()
            .find(|(k, _)| *k == "filter.advanced")
            .unwrap()
            .1
            .as_str();
        assert!(
            start_adv.contains("AREA[DesignAllocation]RANDOMIZED")
                && start_adv.contains("RANGE[2026-06-20,MAX]")
        );
    }
}
