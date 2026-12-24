//! Zero-key Big Pharma shelf-arbitrage provenance parsers & matchers.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::http::{fetch_err, json_str, non_empty_str};
use crate::domain::research::ProgramStage;
use crate::domain::shockwave_arbitrage::{
    PatentTransferHop, PriorClinicalTrialRecord, ShelfProvenanceInput,
};
use crate::engine::shockwave_arbitrage::match_big_pharma_code_prefix;
use crate::research_data::ResearchDataError;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PubChemLineageRecord {
    pub cid: Option<u64>,
    pub inchikey: Option<String>,
    pub synonyms: Vec<String>,
    pub big_pharma_codes: Vec<(String, String)>,
}

pub fn parse_pubchem_inchikey_json(
    json: &Value,
) -> Result<Option<(u64, String)>, ResearchDataError> {
    let props = json
        .pointer("/PropertyTable/Properties")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            fetch_err(
                "pubchem_provenance",
                "missing PropertyTable.Properties array",
            )
        })?;
    let Some(first) = props.first() else {
        return Ok(None);
    };
    let cid = first.get("CID").and_then(Value::as_u64).ok_or_else(|| {
        fetch_err(
            "pubchem_provenance",
            "missing integer CID in PubChem property row",
        )
    })?;
    Ok(json_str(first, "InChIKey").map(|k| (cid, k)))
}

pub fn parse_pubchem_synonyms_json(json: &Value) -> Result<Vec<String>, ResearchDataError> {
    let info_list = json
        .pointer("/InformationList/Information")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            fetch_err(
                "pubchem_provenance",
                "missing InformationList.Information array",
            )
        })?;
    Ok(info_list
        .iter()
        .filter_map(|e| e.get("Synonym").and_then(Value::as_array))
        .flatten()
        .filter_map(|v| non_empty_str(Some(v)))
        .collect())
}

pub fn extract_pubchem_lineage(
    property_json: Option<&Value>,
    synonyms_json: Option<&Value>,
) -> Result<PubChemLineageRecord, ResearchDataError> {
    let (cid, inchikey) = match property_json {
        Some(j) => {
            parse_pubchem_inchikey_json(j)?.map_or((None, None), |(c, k)| (Some(c), Some(k)))
        }
        None => (None, None),
    };
    let synonyms = match synonyms_json {
        Some(j) => parse_pubchem_synonyms_json(j)?,
        None => Vec::new(),
    };
    let big_pharma_codes = synonyms
        .iter()
        .filter_map(|syn| match_big_pharma_code_prefix(syn).map(|p| (syn.clone(), p.to_string())))
        .collect();
    Ok(PubChemLineageRecord {
        cid,
        inchikey,
        synonyms,
        big_pharma_codes,
    })
}

pub fn parse_ctgov_study_provenance_json(
    json: &Value,
) -> Result<PriorClinicalTrialRecord, ResearchDataError> {
    let protocol = json.get("protocolSection").unwrap_or(json);
    let nct_id = protocol
        .get("identificationModule")
        .and_then(|m| json_str(m, "nctId"))
        .ok_or_else(|| {
            fetch_err(
                "ctgov_provenance",
                "missing protocolSection.identificationModule.nctId",
            )
        })?;

    let sponsor_mod = protocol.get("sponsorCollaboratorsModule");
    let lead_sponsor = sponsor_mod
        .and_then(|m| m.get("leadSponsor"))
        .and_then(|s| json_str(s, "name"))
        .unwrap_or_default();
    let collaborators = sponsor_mod
        .and_then(|m| m.get("collaborators"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|c| json_str(c, "name")).collect())
        .unwrap_or_default();

    let mut other_names = Vec::new();
    for iv in protocol
        .pointer("/armsInterventionsModule/interventions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for name in iv
            .get("otherNames")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(s) = non_empty_str(Some(name))
                && !other_names.contains(&s)
            {
                other_names.push(s);
            }
        }
    }

    let phases: Vec<&str> = protocol
        .pointer("/designModule/phases")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let status_mod = protocol.get("statusModule");

    Ok(PriorClinicalTrialRecord {
        nct_id,
        lead_sponsor,
        collaborators,
        other_names,
        max_phase: map_ctgov_phases(&phases),
        overall_status: status_mod
            .and_then(|m| json_str(m, "overallStatus"))
            .unwrap_or_default(),
        why_stopped: status_mod.and_then(|m| json_str(m, "whyStopped")),
    })
}

pub fn parse_ctgov_studies_provenance_json(
    json: &Value,
) -> Result<Vec<PriorClinicalTrialRecord>, ResearchDataError> {
    json.get("studies")
        .and_then(Value::as_array)
        .ok_or_else(|| fetch_err("ctgov_provenance", "missing top-level studies array"))?
        .iter()
        .map(parse_ctgov_study_provenance_json)
        .collect()
}

fn map_ctgov_phases(phases: &[&str]) -> ProgramStage {
    let has = |needle: &str| phases.iter().any(|p| p.trim().eq_ignore_ascii_case(needle));
    let (p1, p2, p3, p4) = (
        has("EARLY_PHASE1") || has("PHASE1"),
        has("PHASE2"),
        has("PHASE3"),
        has("PHASE4"),
    );
    match (p1, p2, p3, p4) {
        (_, _, _, true) => ProgramStage::Approved,
        (_, true, true, _) => ProgramStage::Phase2_3,
        (_, _, true, _) => ProgramStage::Phase3,
        (true, true, _, _) => ProgramStage::Phase1_2,
        (_, true, _, _) => ProgramStage::Phase2,
        (true, _, _, _) => ProgramStage::Phase1,
        _ => ProgramStage::Preclinical,
    }
}

pub fn parse_uspto_assignment_json(
    json: &Value,
) -> Result<Vec<PatentTransferHop>, ResearchDataError> {
    let docs = json
        .pointer("/response/docs")
        .and_then(Value::as_array)
        .or_else(|| json.get("assignments").and_then(Value::as_array))
        .ok_or_else(|| {
            fetch_err(
                "uspto_assignment",
                "missing response.docs or assignments array",
            )
        })?;

    let mut hops = Vec::new();
    for doc in docs {
        let patent_id = extract_str_list(doc, &["patNum", "patentNumber", "applNum", "id"])
            .into_iter()
            .next()
            .unwrap_or_else(|| "UNKNOWN".into());
        let assignors = extract_str_list(doc, &["patAssignorName", "assignor", "assignors"]);
        let assignees = extract_str_list(doc, &["patAssigneeName", "assignee", "assignees"]);
        if assignors.is_empty() || assignees.is_empty() {
            continue;
        }
        let recorded_date = extract_str_list(doc, &["recordedDate", "recorded_date"])
            .into_iter()
            .next();
        let conveyance_text = extract_str_list(doc, &["conveyanceText", "conveyance_text"])
            .into_iter()
            .next()
            .unwrap_or_default();
        for assignor in &assignors {
            for assignee in &assignees {
                hops.push(PatentTransferHop {
                    patent_or_application_id: patent_id.clone(),
                    assignor: assignor.clone(),
                    assignee: assignee.clone(),
                    recorded_date: recorded_date.clone(),
                    conveyance_text: conveyance_text.clone(),
                });
            }
        }
    }
    Ok(hops)
}

fn extract_str_list(obj: &Value, keys: &[&str]) -> Vec<String> {
    for key in keys {
        match obj.get(*key) {
            Some(Value::String(s)) if !s.trim().is_empty() => return vec![s.trim().to_string()],
            Some(Value::Array(arr)) => {
                let items: Vec<_> = arr.iter().filter_map(|v| non_empty_str(Some(v))).collect();
                if !items.is_empty() {
                    return items;
                }
            }
            _ => {}
        }
    }
    Vec::new()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfAssetContext {
    pub current_ticker: String,
    pub current_sponsor: String,
    pub program_name: String,
    pub current_stage: ProgramStage,
    pub is_focused_biotech_acquirer: bool,
    pub shelving_notes: Vec<String>,
}

pub fn build_shelf_provenance_input(
    context: ShelfAssetContext,
    pubchem: Option<PubChemLineageRecord>,
    prior_trials: Vec<PriorClinicalTrialRecord>,
    patent_transfers: Vec<PatentTransferHop>,
) -> ShelfProvenanceInput {
    let (inchikey, synonyms) = pubchem.map_or((None, Vec::new()), |p| (p.inchikey, p.synonyms));
    ShelfProvenanceInput {
        current_ticker: context.current_ticker,
        current_sponsor: context.current_sponsor,
        program_name: context.program_name,
        inchikey,
        synonyms,
        prior_trials,
        patent_transfers,
        current_stage: context.current_stage,
        highest_derisked_phase_at_shelving: None,
        shelving_notes: context.shelving_notes,
        is_focused_biotech_acquirer: context.is_focused_biotech_acquirer,
        upfront_deal_value_usd_m: None,
    }
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;
    use serde_json::json;

    use super::*;
    use crate::domain::shockwave_arbitrage::ShelvingReason;
    use crate::engine::shockwave_arbitrage::evaluate_shelf_arbitrage;

    #[test]
    fn parses_pubchem_inchikey_and_synonym_lineage_offline() {
        let property_json = json!({ "PropertyTable": { "Properties": [{ "CID": 135565082, "InChIKey": "QNAYBMKLOCPYGJ-REOHCLBHSA-N" }] } });
        let synonyms_json = json!({ "InformationList": { "Information": [{ "CID": 135565082, "Synonym": ["NWT-401", "PF-06821497", "Mevrometostat", "UNII-8K49A21"] }] } });
        let lineage = extract_pubchem_lineage(Some(&property_json), Some(&synonyms_json)).unwrap();
        assert_eq!(
            (
                lineage.cid,
                lineage.inchikey.as_deref(),
                lineage.synonyms.len()
            ),
            (Some(135565082), Some("QNAYBMKLOCPYGJ-REOHCLBHSA-N"), 4)
        );
        assert_eq!(
            lineage.big_pharma_codes,
            vec![("PF-06821497".into(), "Pfizer".into())]
        );
    }

    #[test]
    fn parses_ctgov_v2_other_names_and_historical_sponsor_offline() {
        let ctgov_json = json!({
            "studies": [{
                "protocolSection": {
                    "identificationModule": { "nctId": "NCT04123456" },
                    "statusModule": { "overallStatus": "TERMINATED", "whyStopped": "Business decision following therapeutic area exit; not due to safety or efficacy." },
                    "sponsorCollaboratorsModule": { "leadSponsor": { "name": "Eli Lilly and Company" }, "collaborators": [{ "name": "Academic Oncology Consortium" }] },
                    "designModule": { "phases": ["PHASE1", "PHASE2"] },
                    "armsInterventionsModule": { "interventions": [{ "name": "LY3502970", "otherNames": ["LY3502970", "Orforglipron-Analog"] }] }
                }
            }]
        });
        let trials = parse_ctgov_studies_provenance_json(&ctgov_json).unwrap();
        assert_eq!(trials.len(), 1);
        let t = &trials[0];
        assert_eq!(
            (t.nct_id.as_str(), t.lead_sponsor.as_str(), t.max_phase),
            (
                "NCT04123456",
                "Eli Lilly and Company",
                ProgramStage::Phase1_2
            )
        );
        assert_eq!(t.other_names, vec!["LY3502970", "Orforglipron-Analog"]);
        assert!(
            t.why_stopped
                .as_deref()
                .unwrap()
                .contains("therapeutic area exit")
        );
    }

    #[test]
    fn parses_uspto_patent_assignment_transfer_json_offline() {
        let uspto_json = json!({
            "response": {
                "numFound": 1,
                "docs": [{
                    "patNum": ["11234567"],
                    "patAssignorName": ["ELI LILLY AND COMPANY"],
                    "patAssigneeName": ["FOCUSED BIOTECH INC."],
                    "recordedDate": "2024-03-19T00:00:00Z",
                    "conveyanceText": "ASSIGNMENT OF ASSIGNORS INTEREST (SEE DOCUMENT FOR DETAILS)."
                }]
            }
        });
        let hops = parse_uspto_assignment_json(&uspto_json).unwrap();
        assert_eq!(hops.len(), 1);
        assert_eq!(
            (
                hops[0].patent_or_application_id.as_str(),
                hops[0].assignor.as_str(),
                hops[0].assignee.as_str(),
                hops[0].recorded_date.as_deref()
            ),
            (
                "11234567",
                "ELI LILLY AND COMPANY",
                "FOCUSED BIOTECH INC.",
                Some("2024-03-19T00:00:00Z")
            )
        );
    }

    #[test]
    fn end_to_end_offline_provenance_pipeline_scores_shelf_arbitrage() {
        let pubchem = extract_pubchem_lineage(
            Some(&json!({ "PropertyTable": { "Properties": [{ "CID": 999001, "InChIKey": "ABCDEFGHJKLMNP-UHFFFAOYSA-N" }] } })),
            Some(&json!({ "InformationList": { "Information": [{ "CID": 999001, "Synonym": ["FOC-101", "LY3502970"] }] } })),
        )
        .unwrap();
        let trials = parse_ctgov_studies_provenance_json(&json!({
            "studies": [{
                "protocolSection": {
                    "identificationModule": { "nctId": "NCT04123456" },
                    "statusModule": { "overallStatus": "TERMINATED", "whyStopped": "Strategic reprioritization after therapeutic area exit; not due to safety or efficacy." },
                    "sponsorCollaboratorsModule": { "leadSponsor": { "name": "Eli Lilly and Company" } },
                    "designModule": { "phases": ["PHASE2"] },
                    "armsInterventionsModule": { "interventions": [{ "otherNames": ["LY3502970"] }] }
                }
            }]
        }))
        .unwrap();
        let hops = parse_uspto_assignment_json(&json!({
            "response": { "docs": [{ "patNum": ["11234567"], "patAssignorName": ["ELI LILLY AND COMPANY"], "patAssigneeName": ["FOCUSED BIOTECH INC."], "recordedDate": "2024-03-19", "conveyanceText": "ASSIGNMENT OF ASSIGNORS INTEREST" }] }
        }))
        .unwrap();

        let report = evaluate_shelf_arbitrage(&build_shelf_provenance_input(
            ShelfAssetContext {
                current_ticker: "FOCB".into(),
                current_sponsor: "Focused Biotech Inc.".into(),
                program_name: "FOC-101".into(),
                current_stage: ProgramStage::Phase2,
                is_focused_biotech_acquirer: true,
                shelving_notes: vec![],
            },
            Some(pubchem),
            trials,
            hops,
        ));
        assert!(report.big_pharma_origin_detected);
        assert_eq!(report.ancestral_big_pharma, vec!["Eli Lilly".to_string()]);
        assert_eq!(
            (report.shelving_reason, report.highest_derisked_phase),
            (ShelvingReason::NonScientificShelving, ProgramStage::Phase2)
        );
        assert!(report.shelf_arbitrage_score >= dec!(95));
    }

    #[test]
    fn parses_flat_uspto_assignments_and_rejects_malformed_json() {
        let hops = parse_uspto_assignment_json(&json!({
            "assignments": [{ "patentNumber": "US11999888B2", "assignor": "Novartis AG", "assignee": "Spinout Bio Inc.", "recorded_date": "2025-01-10", "conveyance_text": "PATENT ASSIGNMENT" }]
        }))
        .unwrap();
        assert_eq!(hops.len(), 1);
        assert_eq!(
            (
                hops[0].patent_or_application_id.as_str(),
                hops[0].assignor.as_str()
            ),
            ("US11999888B2", "Novartis AG")
        );
        assert!(parse_pubchem_inchikey_json(&json!({})).is_err());
        assert!(parse_pubchem_synonyms_json(&json!({})).is_err());
        assert!(parse_ctgov_studies_provenance_json(&json!({})).is_err());
        assert!(parse_uspto_assignment_json(&json!({})).is_err());
    }
}
