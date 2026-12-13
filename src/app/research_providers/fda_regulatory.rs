//! Public zero-key openFDA Drugs@FDA / Orange Book / Orphan Designation provider
//! (`https://api.fda.gov/drug/drugsfda.json`).
//!
//! Parses FDA NDA/BLA approval metadata, Orange Book therapeutic equivalence (`te_code`)
//! signals, Orphan/Accelerated Approval flags, and baseline statutory exclusivity windows
//! (NCE 5yr, Orphan 7yr, Biologic 12yr).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate};
use reqwest::Client;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::domain::commercial_ip::{ExclusivityType, FdaApplicationRecord, IpExclusivityProfile};
use crate::research_data::ResearchDataError;

const OPENFDA_DRUGSFDA_ENDPOINT: &str = "https://api.fda.gov/drug/drugsfda.json";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(250);
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; openFDA Drugs@FDA Client)";

pub struct OpenFdaRegulatoryProvider {
    client: Client,
    endpoint: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for OpenFdaRegulatoryProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenFdaRegulatoryProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build reqwest client for openFDA Drugs@FDA");
        Self {
            client,
            endpoint: OPENFDA_DRUGSFDA_ENDPOINT.to_string(),
            last_request: Mutex::new(None),
        }
    }

    pub fn provider_key(&self) -> &'static str {
        "openfda_drugsfda"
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

    /// Searches openFDA Drugs@FDA by brand name, generic name, active ingredient, or NDA/BLA number.
    pub async fn search_applications(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<FdaApplicationRecord>, ResearchDataError> {
        let Some(expr) = build_drugsfda_search_expr(query) else {
            return Ok(Vec::new());
        };
        let lim = limit.clamp(1, 25);
        self.throttle().await;
        let url = format!("{}?search={}&limit={}", self.endpoint, expr, lim);
        let resp =
            self.client
                .get(&url)
                .send()
                .await
                .map_err(|e| ResearchDataError::FetchFailed {
                    provider: "openfda_drugsfda".into(),
                    reason: e.to_string(),
                })?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ResearchDataError::FetchFailed {
                provider: "openfda_drugsfda".into(),
                reason: "openFDA rate limit exceeded (HTTP 429); retry shortly".into(),
            });
        }
        if !resp.status().is_success() {
            return Err(ResearchDataError::FetchFailed {
                provider: "openfda_drugsfda".into(),
                reason: format!("HTTP {}", resp.status()),
            });
        }

        let val: Value = resp
            .json()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "openfda_drugsfda".into(),
                reason: format!("invalid JSON: {e}"),
            })?;
        Ok(parse_drugsfda_json(&val))
    }
}

/// Builds a quoted, URL-encoded openFDA Lucene search expression for `drug/drugsfda.json`.
pub fn build_drugsfda_search_expr(query: &str) -> Option<String> {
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
    let encoded_term = format!("%22{}%22", trimmed.replace(' ', "+"));
    Some(format!(
        "application_number:{encoded_term}+OR+openfda.brand_name:{encoded_term}+OR+openfda.generic_name:{encoded_term}+OR+products.brand_name:{encoded_term}+OR+products.active_ingredients.name:{encoded_term}"
    ))
}

/// Parses an openFDA `drug/drugsfda.json` response payload into normalized [`FdaApplicationRecord`]s.
pub fn parse_drugsfda_json(root: &Value) -> Vec<FdaApplicationRecord> {
    let Some(results) = root.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut seen_apps = HashSet::new();
    let mut records = Vec::new();

    for entry in results {
        let Some(app_num) = entry
            .get("application_number")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let app_key = app_num.to_ascii_uppercase();
        if !seen_apps.insert(app_key.clone()) {
            continue;
        }

        let application_type = infer_application_type(&app_key);
        let sponsor_name = entry
            .get("sponsor_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);

        let openfda = entry.get("openfda");
        let mut brand_names = collect_unique_strings(openfda.and_then(|o| o.get("brand_name")));
        let generic_names = collect_unique_strings(openfda.and_then(|o| o.get("generic_name")));

        let mut active_ingredients: Vec<String> = Vec::new();
        let mut te_codes: Vec<String> = Vec::new();
        if let Some(products) = entry.get("products").and_then(Value::as_array) {
            for prod in products {
                if let Some(bn) = prod
                    .get("brand_name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    push_unique_ci(&mut brand_names, bn);
                }
                if let Some(te) = prod
                    .get("te_code")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    push_unique_ci(&mut te_codes, te);
                }
                if let Some(ings) = prod.get("active_ingredients").and_then(Value::as_array) {
                    for ing in ings {
                        if let Some(name) = ing
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            push_unique_ci(&mut active_ingredients, name);
                        }
                    }
                }
            }
        }

        let mut approval_date: Option<NaiveDate> = None;
        let mut submission_class_codes: Vec<String> = Vec::new();
        let mut is_accelerated_approval = false;
        let mut is_orphan_designated = false;
        let mut is_type_1_nme = false;

        if let Some(submissions) = entry.get("submissions").and_then(Value::as_array) {
            for sub in submissions {
                let sub_type = sub
                    .get("submission_type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                let sub_status = sub
                    .get("submission_status")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_ascii_uppercase();

                if sub_type == "ORIG"
                    && sub_status == "AP"
                    && let Some(date) = sub
                        .get("submission_status_date")
                        .and_then(Value::as_str)
                        .and_then(parse_openfda_yyyymmdd)
                {
                    approval_date = Some(match approval_date {
                        Some(prev) => prev.min(date),
                        None => date,
                    });
                }

                if let Some(priority) = sub
                    .get("review_priority")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    push_unique_ci(&mut submission_class_codes, priority);
                    if priority.to_ascii_uppercase().contains("ORPHAN") {
                        is_orphan_designated = true;
                    }
                }

                if let Some(code) = sub
                    .get("submission_class_code")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    push_unique_ci(&mut submission_class_codes, code);
                    let upper = code.to_ascii_uppercase();
                    if upper == "TYPE 1" || upper == "1" {
                        is_type_1_nme = true;
                    }
                }

                if let Some(desc) = sub
                    .get("submission_class_code_description")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let upper = desc.to_ascii_uppercase();
                    if upper.contains("NEW MOLECULAR ENTITY") || upper.contains("TYPE 1") {
                        is_type_1_nme = true;
                    }
                    if upper.contains("ORPHAN") {
                        is_orphan_designated = true;
                    }
                    if upper.contains("ACCELERATED")
                        || upper.contains("SUBPART H")
                        || upper.contains("SUBPART E")
                    {
                        is_accelerated_approval = true;
                    }
                }

                if let Some(notes) = sub.get("submission_public_notes").and_then(Value::as_str) {
                    let upper = notes.to_ascii_uppercase();
                    if upper.contains("ACCELERATED APPROVAL") || upper.contains("SUBPART H") {
                        is_accelerated_approval = true;
                    }
                    if upper.contains("ORPHAN") {
                        is_orphan_designated = true;
                    }
                }
            }
        }

        let (inferred_exclusivity_type, inferred_fda_exclusivity_end) = infer_statutory_exclusivity(
            &application_type,
            approval_date,
            is_orphan_designated,
            is_type_1_nme,
        );

        records.push(FdaApplicationRecord {
            application_number: app_key,
            application_type,
            sponsor_name,
            brand_names,
            generic_names,
            active_ingredients,
            approval_date,
            submission_class_codes,
            is_accelerated_approval,
            is_orphan_designated,
            inferred_exclusivity_type,
            inferred_fda_exclusivity_end,
            te_codes,
        });
    }

    records
}

/// Converts a parsed [`FdaApplicationRecord`] into a baseline [`IpExclusivityProfile`].
pub fn infer_ip_profile_from_application(record: &FdaApplicationRecord) -> IpExclusivityProfile {
    let source = if record.application_type == "BLA" {
        "openfda_drugsfda_purple_book_inferred"
    } else {
        "openfda_drugsfda_orange_book_inferred"
    };
    IpExclusivityProfile {
        earliest_patent_expiry: None,
        latest_composition_expiry: None,
        fda_exclusivity_end: record.inferred_fda_exclusivity_end,
        exclusivity_type: record.inferred_exclusivity_type,
        orange_purple_book_source: Some(source.to_string()),
    }
}

fn infer_application_type(app_num: &str) -> String {
    if app_num.starts_with("BLA") {
        "BLA".into()
    } else if app_num.starts_with("ANDA") {
        "ANDA".into()
    } else if app_num.starts_with("NDA") {
        "NDA".into()
    } else {
        "OTHER".into()
    }
}

fn infer_statutory_exclusivity(
    application_type: &str,
    approval_date: Option<NaiveDate>,
    is_orphan_designated: bool,
    is_type_1_nme: bool,
) -> (Option<ExclusivityType>, Option<NaiveDate>) {
    let Some(app_date) = approval_date else {
        return (None, None);
    };
    if application_type == "BLA" {
        return (
            Some(ExclusivityType::Biologic12Yr),
            add_years_clamped(app_date, 12),
        );
    }
    if application_type == "NDA" {
        if is_orphan_designated {
            return (
                Some(ExclusivityType::Orphan7Yr),
                add_years_clamped(app_date, 7),
            );
        }
        if is_type_1_nme {
            return (Some(ExclusivityType::Nce), add_years_clamped(app_date, 5));
        }
    }
    (None, None)
}

fn add_years_clamped(date: NaiveDate, years: i32) -> Option<NaiveDate> {
    let target_year = date.year() + years;
    NaiveDate::from_ymd_opt(target_year, date.month(), date.day())
        .or_else(|| NaiveDate::from_ymd_opt(target_year, date.month(), 28))
}

fn parse_openfda_yyyymmdd(raw: &str) -> Option<NaiveDate> {
    let s = raw.trim();
    if s.len() < 8 {
        return None;
    }
    let y: i32 = s.get(0..4)?.parse().ok()?;
    let m: u32 = s.get(4..6)?.parse().ok()?;
    let d: u32 = s.get(6..8)?.parse().ok()?;
    NaiveDate::from_ymd_opt(y, m, d)
}

fn collect_unique_strings(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = val.and_then(Value::as_array) else {
        return out;
    };
    for item in arr {
        if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            push_unique_ci(&mut out, s);
        }
    }
    out
}

fn push_unique_ci(vec: &mut Vec<String>, item: &str) {
    if !vec
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(item))
    {
        vec.push(item.to_string());
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_nda_nce_with_orange_book_te_codes_and_infers_5yr_exclusivity() {
        let fixture = json!({
            "results": [
                {
                    "application_number": "NDA211675",
                    "sponsor_name": "ABBVIE INC",
                    "openfda": {
                        "brand_name": ["RINVOQ"],
                        "generic_name": ["UPADACITINIB"]
                    },
                    "products": [
                        {
                            "brand_name": "RINVOQ",
                            "te_code": "AB",
                            "active_ingredients": [
                                { "name": "UPADACITINIB", "strength": "15MG" }
                            ]
                        }
                    ],
                    "submissions": [
                        {
                            "submission_type": "ORIG",
                            "submission_status": "AP",
                            "submission_status_date": "20190816",
                            "review_priority": "PRIORITY",
                            "submission_class_code": "TYPE 1",
                            "submission_class_code_description": "Type 1 - New Molecular Entity"
                        }
                    ]
                },
                {
                    "application_number": "NDA211675",
                    "sponsor_name": "DUPLICATE IGNORED"
                }
            ]
        });

        let records = parse_drugsfda_json(&fixture);
        assert_eq!(records.len(), 1);
        let r = &records[0];
        assert_eq!(r.application_number, "NDA211675");
        assert_eq!(r.application_type, "NDA");
        assert_eq!(r.sponsor_name.as_deref(), Some("ABBVIE INC"));
        assert_eq!(r.brand_names, vec!["RINVOQ"]);
        assert_eq!(r.active_ingredients, vec!["UPADACITINIB"]);
        assert_eq!(r.te_codes, vec!["AB"]);
        assert_eq!(r.approval_date, NaiveDate::from_ymd_opt(2019, 8, 16));
        assert_eq!(r.inferred_exclusivity_type, Some(ExclusivityType::Nce));
        assert_eq!(
            r.inferred_fda_exclusivity_end,
            NaiveDate::from_ymd_opt(2024, 8, 16)
        );
        assert!(!r.is_accelerated_approval);
        assert!(!r.is_orphan_designated);
    }

    #[test]
    fn parses_bla_orphan_accelerated_approval_and_infers_12yr_biologic_exclusivity() {
        let fixture = json!({
            "results": [
                {
                    "application_number": "BLA125514",
                    "sponsor_name": "MERCK SHARP DOHME",
                    "openfda": {
                        "brand_name": ["KEYTRUDA"],
                        "generic_name": ["PEMBROLIZUMAB"]
                    },
                    "products": [
                        {
                            "brand_name": "KEYTRUDA",
                            "active_ingredients": [
                                { "name": "PEMBROLIZUMAB", "strength": "100MG/4ML" }
                            ]
                        }
                    ],
                    "submissions": [
                        {
                            "submission_type": "ORIG",
                            "submission_status": "AP",
                            "submission_status_date": "20140904",
                            "review_priority": "PRIORITY ORPHAN",
                            "submission_public_notes": "Accelerated Approval under Subpart E"
                        }
                    ]
                }
            ]
        });

        let records = parse_drugsfda_json(&fixture);
        assert_eq!(records.len(), 1);
        let r = &records[0];
        assert_eq!(r.application_type, "BLA");
        assert!(r.is_accelerated_approval);
        assert!(r.is_orphan_designated);
        assert_eq!(
            r.inferred_exclusivity_type,
            Some(ExclusivityType::Biologic12Yr)
        );
        assert_eq!(
            r.inferred_fda_exclusivity_end,
            NaiveDate::from_ymd_opt(2026, 9, 4)
        );

        let ip = infer_ip_profile_from_application(r);
        assert_eq!(ip.exclusivity_type, Some(ExclusivityType::Biologic12Yr));
        assert_eq!(ip.fda_exclusivity_end, NaiveDate::from_ymd_opt(2026, 9, 4));
        assert_eq!(
            ip.orange_purple_book_source.as_deref(),
            Some("openfda_drugsfda_purple_book_inferred")
        );
    }

    #[test]
    fn builds_clean_drugsfda_lucene_query() {
        assert_eq!(build_drugsfda_search_expr("   "), None);
        assert_eq!(build_drugsfda_search_expr("!!!"), None);
        let expr = build_drugsfda_search_expr("selpercatinib").unwrap();
        assert!(expr.contains("openfda.generic_name:%22selpercatinib%22"));
        assert!(expr.contains("application_number:%22selpercatinib%22"));
    }
}
