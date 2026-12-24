//! openFDA Drug Labeling & FAERS API adapter.

use std::collections::HashSet;

use serde_json::Value;

use super::http::{
    ThrottledClient, clean_excerpt, collect_unique_strings, encode_openfda_phrase, json_str,
    non_empty_str, push_unique_ci,
};
use crate::domain::clinical_evidence::OpenFdaSearchHit;
use crate::domain::safety_forensics::FaersReactionCount;
use crate::research_data::{BoxFuture, OpenFdaProvider, ResearchDataError};

const OPENFDA_LABEL_ENDPOINT: &str = "https://api.fda.gov/drug/label.json";
const OPENFDA_FAERS_ENDPOINT: &str = "https://api.fda.gov/drug/event.json";
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; openFDA Drug Label Client)";
const MAX_EXCERPT_CHARS: usize = 700;
const MAX_CLINPHARM_EXCERPT_CHARS: usize = 1_800;

pub struct OpenFdaApiProvider {
    http: ThrottledClient,
    endpoint: String,
}

impl Default for OpenFdaApiProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenFdaApiProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("openfda", USER_AGENT, 20, 250)
                .with_rate_limit_fetch_failed(),
            endpoint: OPENFDA_LABEL_ENDPOINT.to_string(),
        }
    }
}

pub(crate) fn build_openfda_search_expr(query: &str) -> Option<String> {
    let t = encode_openfda_phrase(query, 120)?;
    Some(format!(
        "openfda.brand_name:{t}+OR+openfda.generic_name:{t}+OR+openfda.pharm_class_epc:{t}+OR+openfda.pharm_class_moa:{t}+OR+indications_and_usage:{t}"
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
        let (q, lim) = (query.to_string(), limit.clamp(1, 25));
        Box::pin(async move {
            let Some(expr) = build_openfda_search_expr(&q) else {
                return Ok(Vec::new());
            };
            let url = format!("{}?search={expr}&limit={lim}", self.endpoint);
            Ok(self
                .http
                .get_json_allow_404(&url)
                .await?
                .map(|v| parse_openfda_labels_json(&v))
                .unwrap_or_default())
        })
    }

    fn fetch_faers_top_reactions<'a>(
        &'a self,
        generic_name: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FaersReactionCount>, ResearchDataError>> {
        let (name, lim) = (generic_name.to_string(), limit.clamp(1, 25));
        Box::pin(async move {
            let Some(expr) = build_faers_drug_search_expr(&name) else {
                return Ok(Vec::new());
            };
            let url = format!(
                "{OPENFDA_FAERS_ENDPOINT}?search={expr}&count=patient.reaction.reactionmeddrapt.exact&limit={lim}"
            );
            Ok(self
                .http
                .get_json_with("openfda_faers", &url, &[], true, false)
                .await?
                .map(|v| parse_openfda_faers_counts_json(&v, lim))
                .unwrap_or_default())
        })
    }
}

pub(crate) fn build_faers_drug_search_expr(generic_name: &str) -> Option<String> {
    encode_openfda_phrase(generic_name, usize::MAX)
        .map(|e| format!("patient.drug.medicinalproduct:{e}"))
}

pub(crate) fn parse_openfda_faers_counts_json(
    root: &Value,
    limit: usize,
) -> Vec<FaersReactionCount> {
    root.get("results")
        .and_then(Value::as_array)
        .map(|results| {
            results
                .iter()
                .filter_map(|item| {
                    Some(FaersReactionCount {
                        term: json_str(item, "term")?,
                        count: item.get("count").and_then(Value::as_u64)?,
                    })
                })
                .take(limit)
                .collect()
        })
        .unwrap_or_default()
}

fn first_arr_str(val: Option<&Value>) -> Option<String> {
    val?.as_array()?.iter().find_map(|v| non_empty_str(Some(v)))
}

fn join_arr_excerpt(val: Option<&Value>, max_chars: usize) -> Option<String> {
    let joined = val?
        .as_array()?
        .iter()
        .filter_map(|v| non_empty_str(Some(v)))
        .collect::<Vec<_>>()
        .join(" ");
    (!joined.is_empty())
        .then_some(joined)
        .and_then(|s| clean_excerpt(Some(&s), max_chars))
}

pub(crate) fn parse_openfda_labels_json(root: &Value) -> Vec<OpenFdaSearchHit> {
    let Some(results) = root.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen_sets = HashSet::new();
    let mut hits = Vec::new();

    for entry in results {
        let Some(set_id) = json_str(entry, "set_id").or_else(|| json_str(entry, "id")) else {
            continue;
        };
        if !seen_sets.insert(set_id.to_ascii_lowercase()) {
            continue;
        }
        let openfda = entry.get("openfda");
        let fda_first = |k| first_arr_str(openfda.and_then(|o| o.get(k)));
        let generic_name = fda_first("generic_name").unwrap_or_default();
        let brand_name = fda_first("brand_name")
            .or_else(|| (!generic_name.is_empty()).then(|| generic_name.clone()))
            .unwrap_or_else(|| "Unknown Drug".to_string());

        let mut pharm_class =
            collect_unique_strings(openfda.and_then(|o| o.get("pharm_class_epc")));
        for moa in collect_unique_strings(openfda.and_then(|o| o.get("pharm_class_moa"))) {
            push_unique_ci(&mut pharm_class, &moa);
        }

        let boxed_warning = join_arr_excerpt(entry.get("boxed_warning"), MAX_EXCERPT_CHARS);
        let has_boxed_warning = boxed_warning.is_some();

        hits.push(OpenFdaSearchHit {
            set_id,
            brand_name,
            generic_name,
            manufacturer: fda_first("manufacturer_name"),
            application_number: fda_first("application_number"),
            pharm_class,
            route: collect_unique_strings(openfda.and_then(|o| o.get("route"))),
            indications_and_usage: join_arr_excerpt(
                entry.get("indications_and_usage"),
                MAX_EXCERPT_CHARS,
            ),
            boxed_warning,
            has_boxed_warning,
            warnings_and_cautions: join_arr_excerpt(
                entry.get("warnings_and_cautions"),
                MAX_EXCERPT_CHARS,
            )
            .or_else(|| join_arr_excerpt(entry.get("warnings"), MAX_EXCERPT_CHARS)),
            adverse_reactions_summary: join_arr_excerpt(
                entry.get("adverse_reactions"),
                MAX_EXCERPT_CHARS,
            ),
            clinical_pharmacology: join_arr_excerpt(
                entry.get("clinical_pharmacology"),
                MAX_CLINPHARM_EXCERPT_CHARS,
            ),
            clinical_studies: join_arr_excerpt(
                entry.get("clinical_studies"),
                MAX_CLINPHARM_EXCERPT_CHARS,
            ),
            dosage_and_administration: join_arr_excerpt(
                entry.get("dosage_and_administration"),
                MAX_CLINPHARM_EXCERPT_CHARS,
            ),
            effective_time: json_str(entry, "effective_time"),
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
                { "set_id": "abc-123", "openfda": { "brand_name": ["RINVOQ DUPLICATE"] } }
            ]
        });
        let hits = parse_openfda_labels_json(&payload);
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        assert_eq!(
            (
                h.set_id.as_str(),
                h.brand_name.as_str(),
                h.generic_name.as_str()
            ),
            ("abc-123", "RINVOQ", "UPADACITINIB")
        );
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
        assert!(
            build_openfda_search_expr("upadacitinib")
                .unwrap()
                .contains("openfda.generic_name:%22upadacitinib%22")
        );
        assert!(
            build_openfda_search_expr("PD-1")
                .unwrap()
                .contains("openfda.brand_name:%22PD-1%22")
        );
        assert!(
            build_openfda_search_expr("GLP-1 agonist")
                .unwrap()
                .contains("%22GLP-1+agonist%22")
        );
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
        assert_eq!(
            (rows[0].term.as_str(), rows[0].count),
            ("HEPATOTOXICITY", 312)
        );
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
                "openfda": { "brand_name": ["SOTYKTU"], "generic_name": ["DEUCRAVACITINIB"] },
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
