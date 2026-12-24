//! Zero-key public API clients and offline JSON parsers for OpenAlex, ATS job boards, and PatentsView.

use std::collections::BTreeSet;

use chrono::{DateTime, NaiveDate};
use serde_json::Value;

use super::http::{
    ThrottledClient, fetch_err, is_safe_path_segment, json_str, non_empty_str,
    parse_iso_date_prefix, url_with_params,
};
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
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; Silent Conviction Signals)";

fn parse_epoch_ms_date(ms: Option<i64>) -> Option<NaiveDate> {
    DateTime::from_timestamp_millis(ms?).map(|dt| dt.date_naive())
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

#[must_use]
pub fn parse_openalex_works(json: &Value) -> Vec<AcademicWorkRecord> {
    let Some(results) = json.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut works = Vec::with_capacity(results.len());
    for item in results {
        let work_id = json_str(item, "id").unwrap_or_default();
        let title = json_str(item, "display_name")
            .or_else(|| json_str(item, "title"))
            .unwrap_or_default();
        if work_id.is_empty() && title.is_empty() {
            continue;
        }
        let mut inst_set = BTreeSet::new();
        for auth in item
            .get("authorships")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for inst in auth
                .get("institutions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(name) = json_str(inst, "display_name") {
                    inst_set.insert(name);
                }
            }
        }
        let has_term_in = |key: &str| {
            item.get(key).and_then(Value::as_array).is_some_and(|arr| {
                arr.iter().any(|x| {
                    x.get("display_name")
                        .and_then(Value::as_str)
                        .is_some_and(is_clinical_or_translational_text)
                })
            })
        };
        let is_clinical = is_clinical_or_translational_text(&title)
            || has_term_in("concepts")
            || has_term_in("topics");
        let source_url = json_str(item, "doi")
            .or_else(|| non_empty_str(item.pointer("/primary_location/landing_page_url")))
            .or_else(|| (!work_id.is_empty()).then(|| work_id.clone()));

        works.push(AcademicWorkRecord {
            work_id,
            title,
            publication_date: parse_iso_date_prefix(
                item.get("publication_date").and_then(Value::as_str),
            ),
            publication_year: item
                .get("publication_year")
                .and_then(Value::as_i64)
                .and_then(|y| i32::try_from(y).ok()),
            cited_by_count: item
                .get("cited_by_count")
                .and_then(Value::as_u64)
                .and_then(|c| u32::try_from(c).ok())
                .unwrap_or(0),
            institutions: inst_set.into_iter().collect(),
            source_url,
            is_clinical_or_translational: is_clinical,
        });
    }
    works
}

pub struct OpenAlexClient {
    http: ThrottledClient,
    base_url: String,
}

impl Default for OpenAlexClient {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenAlexClient {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("openalex", USER_AGENT, 20, 250),
            base_url: OPENALEX_BASE_URL.into(),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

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
        let url = url_with_params(
            "openalex",
            &format!("{}/works", self.base_url),
            &[
                ("search", trimmed),
                ("per-page", &per_page),
                ("sort", "publication_date:desc"),
            ],
        )?;
        Ok(parse_openalex_works(
            &self.http.get_json_404_err(&url).await?,
        ))
    }
}

fn build_job(
    title: Option<String>,
    external_id: String,
    department: Option<String>,
    location: Option<String>,
    posted_date: Option<NaiveDate>,
    url: Option<String>,
    ats: AtsProvider,
) -> Option<JobPostingRecord> {
    let title = title?;
    let category = classify_job_function(&title, department.as_deref());
    Some(JobPostingRecord {
        external_id,
        title,
        department,
        location,
        posted_date,
        url,
        ats,
        category,
    })
}

#[must_use]
pub fn parse_greenhouse_jobs(json: &Value) -> Vec<JobPostingRecord> {
    json.get("jobs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let ext_id = item
                .get("id")
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                        .or_else(|| v.as_u64().map(|n| n.to_string()))
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            let dept = item
                .get("departments")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|d| json_str(d, "name"));
            let loc = non_empty_str(item.pointer("/location/name"));
            let date = parse_iso_date_prefix(
                item.get("first_published")
                    .or_else(|| item.get("updated_at"))
                    .and_then(Value::as_str),
            );
            build_job(
                json_str(item, "title"),
                ext_id,
                dept,
                loc,
                date,
                json_str(item, "absolute_url"),
                AtsProvider::Greenhouse,
            )
        })
        .collect()
}

#[must_use]
pub fn parse_lever_jobs(json: &Value) -> Vec<JobPostingRecord> {
    json.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let cats = item.get("categories");
            let dept = cats.and_then(|c| json_str(c, "department").or_else(|| json_str(c, "team")));
            let loc = cats.and_then(|c| json_str(c, "location"));
            let date = parse_epoch_ms_date(item.get("createdAt").and_then(Value::as_i64));
            let url = json_str(item, "hostedUrl").or_else(|| json_str(item, "applyUrl"));
            build_job(
                json_str(item, "text"),
                json_str(item, "id").unwrap_or_default(),
                dept,
                loc,
                date,
                url,
                AtsProvider::Lever,
            )
        })
        .collect()
}

#[must_use]
pub fn parse_ashby_jobs(json: &Value) -> Vec<JobPostingRecord> {
    json.get("jobs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let dept = json_str(item, "department").or_else(|| json_str(item, "team"));
            let date = parse_iso_date_prefix(
                item.get("publishedAt")
                    .or_else(|| item.get("publishedDate"))
                    .and_then(Value::as_str),
            );
            let url = json_str(item, "jobUrl").or_else(|| json_str(item, "applyUrl"));
            build_job(
                json_str(item, "title"),
                json_str(item, "id").unwrap_or_default(),
                dept,
                json_str(item, "location"),
                date,
                url,
                AtsProvider::Ashby,
            )
        })
        .collect()
}

pub struct AtsJobBoardClient {
    http: ThrottledClient,
    greenhouse_base_url: String,
    lever_base_url: String,
    ashby_base_url: String,
}

impl Default for AtsJobBoardClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AtsJobBoardClient {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("ats", USER_AGENT, 20, 250),
            greenhouse_base_url: GREENHOUSE_BASE_URL.into(),
            lever_base_url: LEVER_BASE_URL.into(),
            ashby_base_url: ASHBY_BASE_URL.into(),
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

    async fn fetch_board_json(
        &self,
        provider: &str,
        raw_slug: &str,
        invalid_msg: &str,
        url: impl FnOnce(&str) -> Result<String, ResearchDataError>,
    ) -> Result<Option<Value>, ResearchDataError> {
        let slug = raw_slug.trim();
        if slug.is_empty() {
            return Ok(None);
        }
        if !is_safe_path_segment(slug) {
            return Err(fetch_err(provider, invalid_msg));
        }
        self.http
            .get_json_with(provider, &url(slug)?, &[], false, true)
            .await
    }

    pub async fn fetch_greenhouse_jobs(
        &self,
        board_token: &str,
    ) -> Result<Vec<JobPostingRecord>, ResearchDataError> {
        let Some(json) = self
            .fetch_board_json("greenhouse", board_token, "invalid board token", |s| {
                Ok(format!("{}/v1/boards/{s}/jobs", self.greenhouse_base_url))
            })
            .await?
        else {
            return Ok(Vec::new());
        };
        Ok(parse_greenhouse_jobs(&json))
    }

    pub async fn fetch_lever_jobs(
        &self,
        site: &str,
    ) -> Result<Vec<JobPostingRecord>, ResearchDataError> {
        let Some(json) = self
            .fetch_board_json("lever", site, "invalid site identifier", |s| {
                url_with_params(
                    "lever",
                    &format!("{}/v0/postings/{s}", self.lever_base_url),
                    &[("mode", "json")],
                )
            })
            .await?
        else {
            return Ok(Vec::new());
        };
        Ok(parse_lever_jobs(&json))
    }

    pub async fn fetch_ashby_jobs(
        &self,
        board_name: &str,
    ) -> Result<Vec<JobPostingRecord>, ResearchDataError> {
        let Some(json) = self
            .fetch_board_json("ashby", board_name, "invalid board name", |s| {
                Ok(format!("{}/posting-api/job-board/{s}", self.ashby_base_url))
            })
            .await?
        else {
            return Ok(Vec::new());
        };
        Ok(parse_ashby_jobs(&json))
    }
}

#[must_use]
pub fn parse_patentsview_response(json: &Value) -> Vec<PatentFilingRecord> {
    json.get("patents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let patent_number = json_str(item, "patent_id")
                .or_else(|| json_str(item, "patent_number"))
                .unwrap_or_default();
            let title = json_str(item, "patent_title").unwrap_or_default();
            if patent_number.is_empty() && title.is_empty() {
                return None;
            }
            let abstract_text = json_str(item, "patent_abstract");
            let assignee = item
                .get("assignees")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|a| json_str(a, "assignee_organization"));
            let filing_date = item
                .get("application")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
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
            Some(PatentFilingRecord {
                patent_number,
                title,
                abstract_text,
                assignee,
                filing_date,
                grant_date: parse_iso_date_prefix(item.get("patent_date").and_then(Value::as_str)),
                kind,
                url,
            })
        })
        .collect()
}

pub struct UsptoPatentsViewClient {
    http: ThrottledClient,
    base_url: String,
    api_key: Option<String>,
}

impl Default for UsptoPatentsViewClient {
    fn default() -> Self {
        Self::new()
    }
}

impl UsptoPatentsViewClient {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("uspto_patentsview", USER_AGENT, 20, 250),
            base_url: PATENTSVIEW_BASE_URL.into(),
            api_key: None,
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
            Some(kw) => {
                serde_json::json!({ "_and": [{ "_text_phrase": { "assignees.assignee_organization": org } }, { "_text_any": { "patent_title": kw } }] })
            }
            None => {
                serde_json::json!({ "_text_phrase": { "assignees.assignee_organization": org } })
            }
        };
        let fields_json = serde_json::json!([
            "patent_id",
            "patent_title",
            "patent_abstract",
            "patent_date",
            "assignees.assignee_organization",
            "application.filing_date"
        ]);
        let options_json = serde_json::json!({ "size": limit.clamp(1, 100) });
        let url = url_with_params(
            "uspto_patentsview",
            &self.base_url,
            &[
                ("q", &query_json.to_string()),
                ("f", &fields_json.to_string()),
                ("o", &options_json.to_string()),
            ],
        )?;
        let extra: Vec<_> = self
            .api_key
            .as_deref()
            .map(|k| vec![("X-Api-Key", k)])
            .unwrap_or_default();
        let json = self
            .http
            .get_json_with("uspto_patentsview", &url, &extra, false, true)
            .await?
            .expect("non-404 json");
        Ok(parse_patentsview_response(&json))
    }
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
                        { "institutions": [{ "display_name": "MD Anderson Cancer Center" }, { "display_name": "Memorial Sloan Kettering Cancer Center" }] },
                        { "institutions": [{ "display_name": "MD Anderson Cancer Center" }] }
                    ],
                    "concepts": [{ "display_name": "Oncology" }]
                },
                {
                    "id": "https://openalex.org/W4390011999",
                    "display_name": "Structural Crystallography of Target Z",
                    "publication_date": "2025-02-01",
                    "publication_year": 2025,
                    "cited_by_count": 5,
                    "authorships": [{ "institutions": [{ "display_name": "Stanford University" }] }]
                }
            ]
        });
        let w = parse_openalex_works(&fixture);
        assert_eq!(w.len(), 2);
        assert_eq!(
            (
                w[0].work_id.as_str(),
                w[0].publication_date,
                w[0].cited_by_count,
                w[0].institutions.len()
            ),
            (
                "https://openalex.org/W4390011223",
                NaiveDate::from_ymd_opt(2026, 3, 14),
                18,
                2
            )
        );
        assert!(w[0].is_clinical_or_translational && !w[1].is_clinical_or_translational);
    }

    #[test]
    fn greenhouse_lever_and_ashby_fixtures_classify_biotech_roles() {
        let gh = parse_greenhouse_jobs(&json!({
            "jobs": [
                { "id": 7001234, "title": "VP, Commercial Launch & Market Access", "departments": [{ "name": "Commercial" }], "location": { "name": "Boston, MA" }, "first_published": "2026-05-01T14:20:00Z", "absolute_url": "https://boards.greenhouse.io/apexbio/jobs/7001234" },
                { "id": 7001235, "title": "Senior Director, Drug Product CMC", "departments": [{ "name": "Technical Operations" }], "location": { "name": "Cambridge, MA" }, "updated_at": "2026-05-10T09:00:00Z", "absolute_url": "https://boards.greenhouse.io/apexbio/jobs/7001235" }
            ]
        }));
        assert_eq!(gh.len(), 2);
        assert_eq!(
            (gh[0].ats, gh[0].category, gh[0].posted_date),
            (
                AtsProvider::Greenhouse,
                JobFunctionCategory::CommercialLaunch,
                NaiveDate::from_ymd_opt(2026, 5, 1)
            )
        );
        assert_eq!(gh[1].category, JobFunctionCategory::CmcManufacturing);

        let lev = parse_lever_jobs(
            &json!([{ "id": "lev-001", "text": "Senior Medical Science Liaison (Oncology)", "categories": { "department": "Medical Affairs", "location": "Remote - US" }, "createdAt": 1778803200000_i64, "hostedUrl": "https://jobs.lever.co/apexbio/lev-001" }]),
        );
        assert_eq!(lev.len(), 1);
        assert_eq!(
            (lev[0].ats, lev[0].category, lev[0].posted_date),
            (
                AtsProvider::Lever,
                JobFunctionCategory::RegulatoryMedicalAffairs,
                NaiveDate::from_ymd_opt(2026, 5, 15)
            )
        );

        let ash = parse_ashby_jobs(
            &json!({ "jobs": [{ "id": "ash-99", "title": "Principal Scientist, Translational Immunology", "department": "Research & Development", "location": "South San Francisco, CA", "publishedAt": "2026-04-20T18:30:00.000Z", "jobUrl": "https://jobs.ashbyhq.com/apexbio/ash-99" }] }),
        );
        assert_eq!(ash.len(), 1);
        assert_eq!(
            (ash[0].ats, ash[0].category, ash[0].posted_date),
            (
                AtsProvider::Ashby,
                JobFunctionCategory::ResearchDevelopment,
                NaiveDate::from_ymd_opt(2026, 4, 20)
            )
        );
    }

    #[test]
    fn patentsview_v1_and_legacy_fixtures_classify_cmc_lockin() {
        let p = parse_patentsview_response(&json!({
            "patents": [
                { "patent_id": "12111222", "patent_title": "Crystalline Polymorph Form A of XYZ-101", "patent_abstract": "Solid-state crystalline form characterized by XRPD peaks.", "patent_date": "2026-02-10", "assignees": [{ "assignee_organization": "Apex Bio, Inc." }], "application": [{ "filing_date": "2024-10-05" }] },
                { "patent_number": "12111333", "patent_title": "Oral Tablet Formulation and Dosing Regimen of XYZ-101", "patent_abstract": "Extended-release pharmaceutical composition for once-daily dosing.", "patent_date": "2026-04-01", "app_date": "2025-01-12", "assignees": [{ "assignee_organization": "Apex Bio, Inc." }] }
            ]
        }));
        assert_eq!(p.len(), 2);
        assert_eq!(
            (p[0].patent_number.as_str(), p[0].kind, p[0].filing_date),
            (
                "12111222",
                PatentSignalKind::PolymorphCrystalline,
                NaiveDate::from_ymd_opt(2024, 10, 5)
            )
        );
        assert_eq!(
            (p[1].patent_number.as_str(), p[1].kind, p[1].filing_date),
            (
                "12111333",
                PatentSignalKind::FormulationDosing,
                NaiveDate::from_ymd_opt(2025, 1, 12)
            )
        );
    }

    #[test]
    fn end_to_end_parsed_fixtures_feed_engine_cleanly() {
        let works = parse_openalex_works(&json!({
            "results": [
                { "id": "https://openalex.org/W1", "display_name": "Phase 2 Biomarker Analysis of XYZ-101", "publication_date": "2026-03-01", "publication_year": 2026, "cited_by_count": 12, "authorships": [{ "institutions": [{ "display_name": "Dana-Farber Cancer Institute" }] }] },
                { "id": "https://openalex.org/W2", "display_name": "Clinical Activity of XYZ-101 in Refractory Cohort", "publication_date": "2026-04-15", "publication_year": 2026, "cited_by_count": 8, "authorships": [{ "institutions": [{ "display_name": "Mayo Clinic" }] }] }
            ]
        }));
        let mut jobs = parse_greenhouse_jobs(&json!({
            "jobs": [
                { "id": 1, "title": "VP Commercial Launch", "departments": [{ "name": "Commercial" }], "first_published": "2026-05-01T00:00:00Z" },
                { "id": 2, "title": "Director Market Access", "departments": [{ "name": "Commercial" }], "first_published": "2026-05-02T00:00:00Z" },
                { "id": 3, "title": "Director GMP Manufacturing CMC", "departments": [{ "name": "Tech Ops" }], "first_published": "2026-05-03T00:00:00Z" }
            ]
        }));
        jobs.extend(parse_ashby_jobs(&json!({ "jobs": [{ "id": "a1", "title": "Research Scientist", "department": "R&D", "publishedAt": "2026-05-04T00:00:00Z" }] })));
        let patents = parse_patentsview_response(&json!({
            "patents": [{ "patent_id": "12345678", "patent_title": "Crystalline Form B of XYZ-101", "patent_date": "2026-03-10", "application": [{ "filing_date": "2025-04-01" }] }]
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
        assert_eq!(
            (
                report.tier,
                report.conviction_score,
                report.bullish_signal_count
            ),
            (ConvictionTier::QuietAccumulation, dec!(64.70), 3)
        );
    }

    #[test]
    fn parsers_handle_empty_and_malformed_json_gracefully() {
        assert!(parse_openalex_works(&json!({})).is_empty());
        assert!(parse_greenhouse_jobs(&json!({})).is_empty());
        assert!(parse_lever_jobs(&json!({ "not": "an array" })).is_empty());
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
        for bad in [
            "../admin",
            "foo/bar",
            "foo\\bar",
            "foo?bar=1",
            "foo#frag",
            "",
        ] {
            assert!(!is_safe_path_segment(bad));
        }
    }
}
