//! Public zero-key openFDA Drugs@FDA / Orange Book / Orphan Designation provider.

use std::collections::HashSet;

use chrono::{Datelike, NaiveDate};
use serde_json::Value;

use super::http::{
    ThrottledClient, collect_unique_strings, encode_openfda_phrase, json_str, non_empty_str,
    push_unique_ci,
};
use crate::domain::commercial_ip::{ExclusivityType, FdaApplicationRecord, IpExclusivityProfile};
use crate::research_data::ResearchDataError;

const OPENFDA_DRUGSFDA_ENDPOINT: &str = "https://api.fda.gov/drug/drugsfda.json";
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; openFDA Drugs@FDA Client)";

pub struct OpenFdaRegulatoryProvider {
    http: ThrottledClient,
    endpoint: String,
}

impl Default for OpenFdaRegulatoryProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenFdaRegulatoryProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("openfda_drugsfda", USER_AGENT, 20, 250)
                .with_rate_limit_fetch_failed(),
            endpoint: OPENFDA_DRUGSFDA_ENDPOINT.to_string(),
        }
    }

    pub fn provider_key(&self) -> &'static str {
        "openfda_drugsfda"
    }

    pub async fn search_applications(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<FdaApplicationRecord>, ResearchDataError> {
        let Some(expr) = build_drugsfda_search_expr(query) else {
            return Ok(Vec::new());
        };
        let url = format!(
            "{}?search={expr}&limit={}",
            self.endpoint,
            limit.clamp(1, 25)
        );
        Ok(self
            .http
            .get_json_allow_404(&url)
            .await?
            .map(|v| parse_drugsfda_json(&v))
            .unwrap_or_default())
    }
}

pub fn build_drugsfda_search_expr(query: &str) -> Option<String> {
    let t = encode_openfda_phrase(query, 120)?;
    Some(format!(
        "application_number:{t}+OR+openfda.brand_name:{t}+OR+openfda.generic_name:{t}+OR+products.brand_name:{t}+OR+products.active_ingredients.name:{t}"
    ))
}

pub fn parse_drugsfda_json(root: &Value) -> Vec<FdaApplicationRecord> {
    let Some(results) = root.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let (mut seen_apps, mut records) = (HashSet::new(), Vec::new());

    for entry in results {
        let Some(app_key) = json_str(entry, "application_number").map(|s| s.to_ascii_uppercase())
        else {
            continue;
        };
        if !seen_apps.insert(app_key.clone()) {
            continue;
        }
        let application_type = infer_application_type(&app_key);
        let openfda = entry.get("openfda");
        let mut brand_names = collect_unique_strings(openfda.and_then(|o| o.get("brand_name")));
        let generic_names = collect_unique_strings(openfda.and_then(|o| o.get("generic_name")));
        let (mut active_ingredients, mut te_codes) = (Vec::new(), Vec::new());

        for prod in entry
            .get("products")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(bn) = json_str(prod, "brand_name") {
                push_unique_ci(&mut brand_names, &bn);
            }
            if let Some(te) = json_str(prod, "te_code") {
                push_unique_ci(&mut te_codes, &te);
            }
            for ing in prod
                .get("active_ingredients")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(name) = json_str(ing, "name") {
                    push_unique_ci(&mut active_ingredients, &name);
                }
            }
        }

        let (mut approval_date, mut submission_class_codes) = (None::<NaiveDate>, Vec::new());
        let (mut is_accelerated_approval, mut is_orphan_designated, mut is_type_1_nme) =
            (false, false, false);

        for sub in entry
            .get("submissions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let sub_type = json_str(sub, "submission_type")
                .unwrap_or_default()
                .to_ascii_uppercase();
            let sub_status = json_str(sub, "submission_status")
                .unwrap_or_default()
                .to_ascii_uppercase();
            if sub_type == "ORIG"
                && sub_status == "AP"
                && let Some(date) = non_empty_str(sub.get("submission_status_date"))
                    .as_deref()
                    .and_then(parse_openfda_yyyymmdd)
            {
                approval_date = Some(approval_date.map_or(date, |prev| prev.min(date)));
            }
            if let Some(priority) = json_str(sub, "review_priority") {
                push_unique_ci(&mut submission_class_codes, &priority);
                if priority.to_ascii_uppercase().contains("ORPHAN") {
                    is_orphan_designated = true;
                }
            }
            if let Some(code) = json_str(sub, "submission_class_code") {
                push_unique_ci(&mut submission_class_codes, &code);
                let upper = code.to_ascii_uppercase();
                if upper == "TYPE 1" || upper == "1" {
                    is_type_1_nme = true;
                }
            }
            if let Some(desc) = json_str(sub, "submission_class_code_description") {
                let upper = desc.to_ascii_uppercase();
                is_type_1_nme |= upper.contains("NEW MOLECULAR ENTITY") || upper.contains("TYPE 1");
                is_orphan_designated |= upper.contains("ORPHAN");
                is_accelerated_approval |= ["ACCELERATED", "SUBPART H", "SUBPART E"]
                    .iter()
                    .any(|k| upper.contains(k));
            }
            if let Some(notes) = sub.get("submission_public_notes").and_then(Value::as_str) {
                let upper = notes.to_ascii_uppercase();
                is_accelerated_approval |=
                    upper.contains("ACCELERATED APPROVAL") || upper.contains("SUBPART H");
                is_orphan_designated |= upper.contains("ORPHAN");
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
            sponsor_name: json_str(entry, "sponsor_name"),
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
    ["BLA", "ANDA", "NDA"]
        .into_iter()
        .find(|p| app_num.starts_with(p))
        .unwrap_or("OTHER")
        .into()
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
    let add_years = |yrs| {
        let y = app_date.year() + yrs;
        NaiveDate::from_ymd_opt(y, app_date.month(), app_date.day())
            .or_else(|| NaiveDate::from_ymd_opt(y, app_date.month(), 28))
    };
    if application_type == "BLA" {
        (Some(ExclusivityType::Biologic12Yr), add_years(12))
    } else if application_type == "NDA" && is_orphan_designated {
        (Some(ExclusivityType::Orphan7Yr), add_years(7))
    } else if application_type == "NDA" && is_type_1_nme {
        (Some(ExclusivityType::Nce), add_years(5))
    } else {
        (None, None)
    }
}

fn parse_openfda_yyyymmdd(raw: &str) -> Option<NaiveDate> {
    let s = raw.trim();
    NaiveDate::from_ymd_opt(
        s.get(0..4)?.parse().ok()?,
        s.get(4..6)?.parse().ok()?,
        s.get(6..8)?.parse().ok()?,
    )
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
                    "openfda": { "brand_name": ["RINVOQ"], "generic_name": ["UPADACITINIB"] },
                    "products": [{ "brand_name": "RINVOQ", "te_code": "AB", "active_ingredients": [{ "name": "UPADACITINIB", "strength": "15MG" }] }],
                    "submissions": [{
                        "submission_type": "ORIG",
                        "submission_status": "AP",
                        "submission_status_date": "20190816",
                        "review_priority": "PRIORITY",
                        "submission_class_code": "TYPE 1",
                        "submission_class_code_description": "Type 1 - New Molecular Entity"
                    }]
                },
                { "application_number": "NDA211675", "sponsor_name": "DUPLICATE IGNORED" }
            ]
        });
        let records = parse_drugsfda_json(&fixture);
        assert_eq!(records.len(), 1);
        let r = &records[0];
        assert_eq!(
            (
                r.application_number.as_str(),
                r.application_type.as_str(),
                r.sponsor_name.as_deref()
            ),
            ("NDA211675", "NDA", Some("ABBVIE INC"))
        );
        assert_eq!(
            (&r.brand_names, &r.active_ingredients, &r.te_codes),
            (
                &vec!["RINVOQ".into()],
                &vec!["UPADACITINIB".into()],
                &vec!["AB".into()]
            )
        );
        assert_eq!(
            (
                r.approval_date,
                r.inferred_exclusivity_type,
                r.inferred_fda_exclusivity_end
            ),
            (
                NaiveDate::from_ymd_opt(2019, 8, 16),
                Some(ExclusivityType::Nce),
                NaiveDate::from_ymd_opt(2024, 8, 16)
            )
        );
        assert!(!r.is_accelerated_approval && !r.is_orphan_designated);
    }

    #[test]
    fn parses_bla_orphan_accelerated_approval_and_infers_12yr_biologic_exclusivity() {
        let fixture = json!({
            "results": [{
                "application_number": "BLA125514",
                "sponsor_name": "MERCK SHARP DOHME",
                "openfda": { "brand_name": ["KEYTRUDA"], "generic_name": ["PEMBROLIZUMAB"] },
                "products": [{ "brand_name": "KEYTRUDA", "active_ingredients": [{ "name": "PEMBROLIZUMAB", "strength": "100MG/4ML" }] }],
                "submissions": [{
                    "submission_type": "ORIG",
                    "submission_status": "AP",
                    "submission_status_date": "20140904",
                    "review_priority": "PRIORITY ORPHAN",
                    "submission_public_notes": "Accelerated Approval under Subpart E"
                }]
            }]
        });
        let records = parse_drugsfda_json(&fixture);
        assert_eq!(records.len(), 1);
        let r = &records[0];
        assert_eq!(
            (
                r.application_type.as_str(),
                r.is_accelerated_approval,
                r.is_orphan_designated
            ),
            ("BLA", true, true)
        );
        assert_eq!(
            (r.inferred_exclusivity_type, r.inferred_fda_exclusivity_end),
            (
                Some(ExclusivityType::Biologic12Yr),
                NaiveDate::from_ymd_opt(2026, 9, 4)
            )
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
