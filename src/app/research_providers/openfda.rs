//! openFDA Drug Labeling API adapter (`https://api.fda.gov/drug/label.json`)
//! for class boxed warnings and approved Standard of Care (SoC) label lookups.

use std::time::{Duration, Instant};

use reqwest::Client;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::domain::clinical_evidence::OpenFdaSearchHit;
use crate::domain::safety_forensics::FaersReactionCount;
use crate::research_data::{BoxFuture, OpenFdaProvider, ResearchDataError};

const OPENFDA_LABEL_ENDPOINT: &str = "https://api.fda.gov/drug/label.json";
const OPENFDA_FAERS_ENDPOINT: &str = "https://api.fda.gov/drug/event.json";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(250);
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; openFDA Drug Label Client)";
const MAX_EXCERPT_CHARS: usize = 700;
const MAX_CLINPHARM_EXCERPT_CHARS: usize = 1_800;

pub struct OpenFdaApiProvider {
    client: Client,
    endpoint: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for OpenFdaApiProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenFdaApiProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build reqwest client for openFDA");
        Self {
            client,
            endpoint: OPENFDA_LABEL_ENDPOINT.to_string(),
            last_request: Mutex::new(None),
        }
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
}

pub(crate) fn build_openfda_search_expr(query: &str) -> Option<String> {
    let cleaned: String = query
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let mut trimmed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.len() > 120 {
        trimmed.truncate(120);
        trimmed = trimmed.trim().to_string();
    }
    if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // Always quote and URL-encode so hyphens (PD-1, GLP-1), spaces, and Lucene
    // keywords (OR/AND/NOT) are treated as literal search terms.
    let encoded_term = format!("%22{}%22", trimmed.replace(' ', "+"));
    Some(format!(
        "openfda.brand_name:{encoded_term}+OR+openfda.generic_name:{encoded_term}+OR+openfda.pharm_class_epc:{encoded_term}+OR+openfda.pharm_class_moa:{encoded_term}+OR+indications_and_usage:{encoded_term}"
    ))
}

impl OpenFdaProvider for OpenFdaApiProvider {
    fn provider_key(&self) -> &'static str {
        "openfda"
    }

    fn search_labels<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenFdaSearchHit>, ResearchDataError>> {
        let q = query.to_string();
        let lim = limit.clamp(1, 25);
        Box::pin(async move {
            let Some(expr) = build_openfda_search_expr(&q) else {
                return Ok(Vec::new());
            };
            self.throttle().await;
            let url = format!("{}?search={}&limit={}", self.endpoint, expr, lim);
            let resp =
                self.client
                    .get(&url)
                    .send()
                    .await
                    .map_err(|e| ResearchDataError::FetchFailed {
                        provider: "openfda".into(),
                        reason: e.to_string(),
                    })?;

            // openFDA returns HTTP 404 when a valid search matches zero labels.
            if resp.status() == reqwest::StatusCode::NOT_FOUND {
                return Ok(Vec::new());
            }
            if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(ResearchDataError::FetchFailed {
                    provider: "openfda".into(),
                    reason: "openFDA rate limit exceeded (HTTP 429); retry shortly".into(),
                });
            }
            if !resp.status().is_success() {
                return Err(ResearchDataError::FetchFailed {
                    provider: "openfda".into(),
                    reason: format!("HTTP {}", resp.status()),
                });
            }

            let val: Value = resp
                .json()
                .await
                .map_err(|e| ResearchDataError::FetchFailed {
                    provider: "openfda".into(),
                    reason: format!("invalid JSON: {e}"),
                })?;
            Ok(parse_openfda_labels_json(&val))
        })
    }

    fn fetch_faers_top_reactions<'a>(
        &'a self,
        generic_name: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FaersReactionCount>, ResearchDataError>> {
        let name = generic_name.to_string();
        let lim = limit.clamp(1, 25);
        Box::pin(async move {
            let Some(expr) = build_faers_drug_search_expr(&name) else {
                return Ok(Vec::new());
            };
            self.throttle().await;
            let url = format!(
                "{OPENFDA_FAERS_ENDPOINT}?search={expr}&count=patient.reaction.reactionmeddrapt.exact&limit={lim}"
            );
            let resp =
                self.client
                    .get(&url)
                    .send()
                    .await
                    .map_err(|e| ResearchDataError::FetchFailed {
                        provider: "openfda_faers".into(),
                        reason: e.to_string(),
                    })?;

            // openFDA returns HTTP 404 when zero FAERS reports match a drug name.
            if resp.status() == reqwest::StatusCode::NOT_FOUND {
                return Ok(Vec::new());
            }
            if !resp.status().is_success() {
                return Err(ResearchDataError::FetchFailed {
                    provider: "openfda_faers".into(),
                    reason: format!("HTTP {}", resp.status()),
                });
            }
            let val: Value = resp
                .json()
                .await
                .map_err(|e| ResearchDataError::FetchFailed {
                    provider: "openfda_faers".into(),
                    reason: format!("invalid JSON: {e}"),
                })?;
            Ok(parse_openfda_faers_counts_json(&val, lim))
        })
    }
}

pub(crate) fn build_faers_drug_search_expr(generic_name: &str) -> Option<String> {
    let cleaned: String = generic_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let trimmed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let encoded = format!("%22{}%22", trimmed.replace(' ', "+"));
    Some(format!("patient.drug.medicinalproduct:{encoded}"))
}

pub(crate) fn parse_openfda_faers_counts_json(
    root: &Value,
    limit: usize,
) -> Vec<FaersReactionCount> {
    let Some(results) = root.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    results
        .iter()
        .filter_map(|item| {
            let term = item
                .get("term")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?
                .to_string();
            let count = item.get("count").and_then(Value::as_u64)?;
            Some(FaersReactionCount { term, count })
        })
        .take(limit)
        .collect()
}

fn clean_excerpt(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let text = raw?.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= max_chars {
        return Some(trimmed.to_string());
    }
    let truncated: String = trimmed.chars().take(max_chars).collect();
    Some(format!("{}…", truncated.trim_end()))
}

fn first_string_in_array(val: Option<&Value>) -> Option<String> {
    val?.as_array()?
        .iter()
        .find_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
        .map(String::from)
}

fn join_strings_in_array(val: Option<&Value>) -> Option<String> {
    let joined = val?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
        .collect::<Vec<_>>()
        .join(" ");
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

fn all_strings_in_array(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return out;
    };
    for item in arr {
        if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty())
            && !out
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(s))
        {
            out.push(s.to_string());
        }
    }
    out
}

pub(crate) fn parse_openfda_labels_json(root: &Value) -> Vec<OpenFdaSearchHit> {
    let Some(results) = root.get("results").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut seen_sets = std::collections::HashSet::new();
    let mut hits = Vec::new();

    for entry in results {
        let openfda = entry.get("openfda");
        let set_id = entry
            .get("set_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                entry
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });
        let Some(set_id) = set_id else {
            continue;
        };
        if !seen_sets.insert(set_id.to_ascii_lowercase()) {
            continue;
        }

        let brand_name = first_string_in_array(openfda.and_then(|o| o.get("brand_name")))
            .or_else(|| first_string_in_array(openfda.and_then(|o| o.get("generic_name"))))
            .unwrap_or_else(|| "Unknown Drug".to_string());
        let generic_name =
            first_string_in_array(openfda.and_then(|o| o.get("generic_name"))).unwrap_or_default();
        let manufacturer = first_string_in_array(openfda.and_then(|o| o.get("manufacturer_name")));
        let application_number =
            first_string_in_array(openfda.and_then(|o| o.get("application_number")));

        let mut pharm_class = all_strings_in_array(openfda.and_then(|o| o.get("pharm_class_epc")));
        for moa in all_strings_in_array(openfda.and_then(|o| o.get("pharm_class_moa"))) {
            if !pharm_class
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&moa))
            {
                pharm_class.push(moa);
            }
        }
        let route = all_strings_in_array(openfda.and_then(|o| o.get("route")));

        let boxed_raw = join_strings_in_array(entry.get("boxed_warning"));
        let boxed_warning = clean_excerpt(boxed_raw.as_deref(), MAX_EXCERPT_CHARS);
        let has_boxed_warning = boxed_warning.is_some();

        let indications_raw = join_strings_in_array(entry.get("indications_and_usage"));
        let indications_and_usage = clean_excerpt(indications_raw.as_deref(), MAX_EXCERPT_CHARS);

        let warnings_raw = join_strings_in_array(entry.get("warnings_and_cautions"))
            .or_else(|| join_strings_in_array(entry.get("warnings")));
        let warnings_and_cautions = clean_excerpt(warnings_raw.as_deref(), MAX_EXCERPT_CHARS);

        let ae_raw = join_strings_in_array(entry.get("adverse_reactions"));
        let adverse_reactions_summary = clean_excerpt(ae_raw.as_deref(), MAX_EXCERPT_CHARS);

        let clinpharm_raw = join_strings_in_array(entry.get("clinical_pharmacology"));
        let clinical_pharmacology =
            clean_excerpt(clinpharm_raw.as_deref(), MAX_CLINPHARM_EXCERPT_CHARS);

        let studies_raw = join_strings_in_array(entry.get("clinical_studies"));
        let clinical_studies = clean_excerpt(studies_raw.as_deref(), MAX_CLINPHARM_EXCERPT_CHARS);

        let dosage_raw = join_strings_in_array(entry.get("dosage_and_administration"));
        let dosage_and_administration =
            clean_excerpt(dosage_raw.as_deref(), MAX_CLINPHARM_EXCERPT_CHARS);

        let effective_time = entry
            .get("effective_time")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        hits.push(OpenFdaSearchHit {
            set_id: set_id.to_string(),
            brand_name,
            generic_name,
            manufacturer,
            application_number,
            pharm_class,
            route,
            indications_and_usage,
            boxed_warning,
            has_boxed_warning,
            warnings_and_cautions,
            adverse_reactions_summary,
            clinical_pharmacology,
            clinical_studies,
            dosage_and_administration,
            effective_time,
        });
    }

    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_openfda_label_json_with_boxed_warning_and_dedupes_set_id() {
        let payload = json!({
            "results": [
                {
                    "set_id": "abc-123",
                    "effective_time": "20250412",
                    "boxed_warning": ["WARNING: SERIOUS INFECTIONS, MORTALITY, MALIGNANCY, MAJOR ADVERSE CARDIOVASCULAR EVENTS, AND THROMBOSIS"],
                    "indications_and_usage": ["1 INDICATIONS AND USAGE RINVOQ is a Janus kinase (JAK) inhibitor indicated for rheumatoid arthritis."],
                    "warnings_and_cautions": ["5 WARNINGS AND PRECAUTIONS Serious infections and hypersensitivity."],
                    "adverse_reactions": ["Most common adverse reactions (>=1%) are upper respiratory tract infections."],
                    "openfda": {
                        "brand_name": ["RINVOQ"],
                        "generic_name": ["UPADACITINIB"],
                        "manufacturer_name": ["AbbVie Inc."],
                        "application_number": ["NDA211675"],
                        "pharm_class_epc": ["Janus Kinase Inhibitor [EPC]"],
                        "pharm_class_moa": ["Janus Kinase Inhibitor [MoA]"],
                        "route": ["ORAL"]
                    }
                },
                {
                    "set_id": "abc-123",
                    "openfda": { "brand_name": ["RINVOQ DUPLICATE"] }
                }
            ]
        });

        let hits = parse_openfda_labels_json(&payload);
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        assert_eq!(h.set_id, "abc-123");
        assert_eq!(h.brand_name, "RINVOQ");
        assert_eq!(h.generic_name, "UPADACITINIB");
        assert_eq!(h.application_number.as_deref(), Some("NDA211675"));
        assert!(h.has_boxed_warning);
        assert!(
            h.boxed_warning
                .as_deref()
                .unwrap()
                .contains("SERIOUS INFECTIONS")
        );
        assert_eq!(h.pharm_class.len(), 2);
    }

    #[test]
    fn builds_clean_lucene_query_expression() {
        assert_eq!(build_openfda_search_expr("   "), None);
        assert_eq!(build_openfda_search_expr("---"), None);
        let single = build_openfda_search_expr("upadacitinib").unwrap();
        assert!(single.contains("openfda.generic_name:%22upadacitinib%22"));
        let hyphenated = build_openfda_search_expr("PD-1").unwrap();
        assert!(hyphenated.contains("openfda.brand_name:%22PD-1%22"));
        let multi = build_openfda_search_expr("GLP-1 agonist").unwrap();
        assert!(multi.contains("%22GLP-1+agonist%22"));
    }

    #[test]
    fn parses_openfda_faers_top_reactions_json() {
        let payload = json!({
            "results": [
                {"term": "HEPATOTOXICITY", "count": 312},
                {"term": "NAUSEA", "count": 198},
                {"term": "", "count": 5}
            ]
        });
        let rows = parse_openfda_faers_counts_json(&payload, 25);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].term, "HEPATOTOXICITY");
        assert_eq!(rows[0].count, 312);
        assert_eq!(
            build_faers_drug_search_expr("upadacitinib").as_deref(),
            Some("patient.drug.medicinalproduct:%22upadacitinib%22")
        );
    }

    #[test]
    fn parses_openfda_clinpharm_studies_and_dosage_sections() {
        let payload = json!({
            "results": [{
                "set_id": "set-pk-01",
                "openfda": {
                    "brand_name": ["SOTYKTU"],
                    "generic_name": ["DEUCRAVACITINIB"]
                },
                "clinical_pharmacology": ["Mean steady-state Cmin was 45 ng/mL with 82% plasma protein binding."],
                "clinical_studies": ["In POETYK PSO-1 (N=666), PASI 75 at Week 16 was 58.4% vs 12.7% placebo."],
                "dosage_and_administration": ["Recommended dosage is 6 mg taken orally once daily."]
            }]
        });
        let hits = parse_openfda_labels_json(&payload);
        assert_eq!(hits.len(), 1);
        assert!(
            hits[0]
                .clinical_pharmacology
                .as_deref()
                .unwrap()
                .contains("45 ng/mL")
        );
        assert!(
            hits[0]
                .clinical_studies
                .as_deref()
                .unwrap()
                .contains("POETYK")
        );
        assert!(
            hits[0]
                .dosage_and_administration
                .as_deref()
                .unwrap()
                .contains("6 mg")
        );
    }
}
