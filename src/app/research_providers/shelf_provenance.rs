//! Zero-key Big Pharma shelf-arbitrage provenance parsers & matchers.
//!
//! Offline-tested JSON parsers for:
//! 1. PubChem PUG-REST compound property (`InChIKey`) and synonym lineage
//! 2. ClinicalTrials.gov v2 `otherName`, historical lead sponsor/collaborators,
//!    and `whyStopped` extraction
//! 3. USPTO Patent Assignment Search transfer chain JSON

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::research::ProgramStage;
use crate::domain::shockwave_arbitrage::{
    PatentTransferHop, PriorClinicalTrialRecord, ShelfProvenanceInput,
};
use crate::engine::shockwave_arbitrage::match_big_pharma_code_prefix;
use crate::research_data::ResearchDataError;

/// Parsed PubChem chemical identity and synonym lineage record.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PubChemLineageRecord {
    pub cid: Option<u64>,
    pub inchikey: Option<String>,
    pub synonyms: Vec<String>,
    /// Pairs of `(synonym_code, canonical_big_pharma)` matched from `synonyms`.
    pub big_pharma_codes: Vec<(String, String)>,
}

/// Parse PubChem PUG-REST `/compound/.../property/InChIKey/JSON` response.
pub fn parse_pubchem_inchikey_json(
    json: &Value,
) -> Result<Option<(u64, String)>, ResearchDataError> {
    let Some(props) = json
        .get("PropertyTable")
        .and_then(|t| t.get("Properties"))
        .and_then(Value::as_array)
    else {
        return Err(ResearchDataError::FetchFailed {
            provider: "pubchem_provenance".into(),
            reason: "missing PropertyTable.Properties array".into(),
        });
    };

    let Some(first) = props.first() else {
        return Ok(None);
    };

    let cid =
        first
            .get("CID")
            .and_then(Value::as_u64)
            .ok_or_else(|| ResearchDataError::FetchFailed {
                provider: "pubchem_provenance".into(),
                reason: "missing integer CID in PubChem property row".into(),
            })?;

    let Some(inchikey) = first
        .get("InChIKey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };

    Ok(Some((cid, inchikey.to_string())))
}

/// Parse PubChem PUG-REST `/compound/.../synonyms/JSON` response.
pub fn parse_pubchem_synonyms_json(json: &Value) -> Result<Vec<String>, ResearchDataError> {
    let Some(info_list) = json
        .get("InformationList")
        .and_then(|l| l.get("Information"))
        .and_then(Value::as_array)
    else {
        return Err(ResearchDataError::FetchFailed {
            provider: "pubchem_provenance".into(),
            reason: "missing InformationList.Information array".into(),
        });
    };

    let mut synonyms = Vec::new();
    for entry in info_list {
        if let Some(arr) = entry.get("Synonym").and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    synonyms.push(s.to_string());
                }
            }
        }
    }
    Ok(synonyms)
}

/// Extract combined PubChem InChIKey + synonym lineage and flag any Big Pharma
/// internal compound codes.
pub fn extract_pubchem_lineage(
    property_json: Option<&Value>,
    synonyms_json: Option<&Value>,
) -> Result<PubChemLineageRecord, ResearchDataError> {
    let (cid, inchikey) = match property_json {
        Some(json) => match parse_pubchem_inchikey_json(json)? {
            Some((c, k)) => (Some(c), Some(k)),
            None => (None, None),
        },
        None => (None, None),
    };

    let synonyms = match synonyms_json {
        Some(json) => parse_pubchem_synonyms_json(json)?,
        None => Vec::new(),
    };

    let big_pharma_codes = synonyms
        .iter()
        .filter_map(|syn| {
            match_big_pharma_code_prefix(syn).map(|pharma| (syn.clone(), pharma.to_string()))
        })
        .collect();

    Ok(PubChemLineageRecord {
        cid,
        inchikey,
        synonyms,
        big_pharma_codes,
    })
}

/// Parse a single ClinicalTrials.gov API v2 study object for provenance fields
/// (`nctId`, `leadSponsor`, `collaborators`, intervention `otherNames`, `phases`,
/// `overallStatus`, and `whyStopped`).
pub fn parse_ctgov_study_provenance_json(
    json: &Value,
) -> Result<PriorClinicalTrialRecord, ResearchDataError> {
    let protocol = json.get("protocolSection").unwrap_or(json);

    let nct_id = protocol
        .get("identificationModule")
        .and_then(|m| m.get("nctId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ResearchDataError::FetchFailed {
            provider: "ctgov_provenance".into(),
            reason: "missing protocolSection.identificationModule.nctId".into(),
        })?
        .to_string();

    let sponsor_mod = protocol.get("sponsorCollaboratorsModule");
    let lead_sponsor = sponsor_mod
        .and_then(|m| m.get("leadSponsor"))
        .and_then(|s| s.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let collaborators = sponsor_mod
        .and_then(|m| m.get("collaborators"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("name").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let mut other_names = Vec::new();
    if let Some(interventions) = protocol
        .get("armsInterventionsModule")
        .and_then(|m| m.get("interventions"))
        .and_then(Value::as_array)
    {
        for intervention in interventions {
            if let Some(names) = intervention.get("otherNames").and_then(Value::as_array) {
                for name in names {
                    if let Some(s) = name.as_str().map(str::trim).filter(|s| !s.is_empty())
                        && !other_names.iter().any(|existing| existing == s)
                    {
                        other_names.push(s.to_string());
                    }
                }
            }
        }
    }

    let phases: Vec<&str> = protocol
        .get("designModule")
        .and_then(|m| m.get("phases"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let max_phase = map_ctgov_phases(&phases);

    let status_mod = protocol.get("statusModule");
    let overall_status = status_mod
        .and_then(|m| m.get("overallStatus"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let why_stopped = status_mod
        .and_then(|m| m.get("whyStopped"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Ok(PriorClinicalTrialRecord {
        nct_id,
        lead_sponsor,
        collaborators,
        other_names,
        max_phase,
        overall_status,
        why_stopped,
    })
}

/// Parse a ClinicalTrials.gov API v2 search payload (`{ "studies": [...] }`).
pub fn parse_ctgov_studies_provenance_json(
    json: &Value,
) -> Result<Vec<PriorClinicalTrialRecord>, ResearchDataError> {
    let Some(studies) = json.get("studies").and_then(Value::as_array) else {
        return Err(ResearchDataError::FetchFailed {
            provider: "ctgov_provenance".into(),
            reason: "missing top-level studies array".into(),
        });
    };

    studies
        .iter()
        .map(parse_ctgov_study_provenance_json)
        .collect()
}

fn map_ctgov_phases(phases: &[&str]) -> ProgramStage {
    let mut has_p1 = false;
    let mut has_p2 = false;
    let mut has_p3 = false;
    let mut has_p4 = false;

    for p in phases {
        match p.trim().to_ascii_uppercase().as_str() {
            "EARLY_PHASE1" | "PHASE1" => has_p1 = true,
            "PHASE2" => has_p2 = true,
            "PHASE3" => has_p3 = true,
            "PHASE4" => has_p4 = true,
            _ => {}
        }
    }

    if has_p4 {
        ProgramStage::Approved
    } else if has_p3 && has_p2 {
        ProgramStage::Phase2_3
    } else if has_p3 {
        ProgramStage::Phase3
    } else if has_p2 && has_p1 {
        ProgramStage::Phase1_2
    } else if has_p2 {
        ProgramStage::Phase2
    } else if has_p1 {
        ProgramStage::Phase1
    } else {
        ProgramStage::Preclinical
    }
}

/// Parse USPTO Patent Assignment Search JSON into structured transfer hops.
///
/// Supports both the official USPTO Solr search response (`response.docs[]` with
/// `patNum`/`applNum`, `patAssignorName`, `patAssigneeName`, `recordedDate`,
/// `conveyanceText`) and flat `assignments[]` arrays.
pub fn parse_uspto_assignment_json(
    json: &Value,
) -> Result<Vec<PatentTransferHop>, ResearchDataError> {
    let docs = json
        .get("response")
        .and_then(|r| r.get("docs"))
        .and_then(Value::as_array)
        .or_else(|| json.get("assignments").and_then(Value::as_array))
        .ok_or_else(|| ResearchDataError::FetchFailed {
            provider: "uspto_assignment".into(),
            reason: "missing response.docs or assignments array".into(),
        })?;

    let mut hops = Vec::new();
    for doc in docs {
        let patent_id = first_non_empty_str(doc, &["patNum", "patentNumber", "applNum", "id"])
            .unwrap_or_else(|| "UNKNOWN".to_string());

        let assignors = extract_string_list(doc, &["patAssignorName", "assignor", "assignors"]);
        let assignees = extract_string_list(doc, &["patAssigneeName", "assignee", "assignees"]);
        let recorded_date = first_non_empty_str(doc, &["recordedDate", "recorded_date"]);
        let conveyance_text =
            first_non_empty_str(doc, &["conveyanceText", "conveyance_text"]).unwrap_or_default();

        if assignors.is_empty() || assignees.is_empty() {
            continue;
        }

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

fn first_non_empty_str(obj: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(val) = obj.get(*key) {
            if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                return Some(s.to_string());
            }
            if let Some(arr) = val.as_array()
                && let Some(s) = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .find(|s| !s.is_empty())
            {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn extract_string_list(obj: &Value, keys: &[&str]) -> Vec<String> {
    for key in keys {
        if let Some(val) = obj.get(*key) {
            if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                return vec![s.to_string()];
            }
            if let Some(arr) = val.as_array() {
                let items: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                if !items.is_empty() {
                    return items;
                }
            }
        }
    }
    Vec::new()
}

/// Target asset metadata for assembling a [`ShelfProvenanceInput`] from parsed
/// provider records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfAssetContext {
    pub current_ticker: String,
    pub current_sponsor: String,
    pub program_name: String,
    pub current_stage: ProgramStage,
    pub is_focused_biotech_acquirer: bool,
    pub shelving_notes: Vec<String>,
}

/// Assemble parsed PubChem, CT.gov, and USPTO provenance records into a
/// [`ShelfProvenanceInput`] ready for [`crate::engine::shockwave_arbitrage::evaluate_shelf_arbitrage`].
pub fn build_shelf_provenance_input(
    context: ShelfAssetContext,
    pubchem: Option<PubChemLineageRecord>,
    prior_trials: Vec<PriorClinicalTrialRecord>,
    patent_transfers: Vec<PatentTransferHop>,
) -> ShelfProvenanceInput {
    let (inchikey, synonyms) = match pubchem {
        Some(p) => (p.inchikey, p.synonyms),
        None => (None, Vec::new()),
    };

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
        let property_json = json!({
            "PropertyTable": {
                "Properties": [
                    {
                        "CID": 135565082,
                        "InChIKey": "QNAYBMKLOCPYGJ-REOHCLBHSA-N"
                    }
                ]
            }
        });
        let synonyms_json = json!({
            "InformationList": {
                "Information": [
                    {
                        "CID": 135565082,
                        "Synonym": [
                            "NWT-401",
                            "PF-06821497",
                            "Mevrometostat",
                            "UNII-8K49A21"
                        ]
                    }
                ]
            }
        });

        let lineage = extract_pubchem_lineage(Some(&property_json), Some(&synonyms_json)).unwrap();
        assert_eq!(lineage.cid, Some(135565082));
        assert_eq!(
            lineage.inchikey.as_deref(),
            Some("QNAYBMKLOCPYGJ-REOHCLBHSA-N")
        );
        assert_eq!(lineage.synonyms.len(), 4);
        assert_eq!(
            lineage.big_pharma_codes,
            vec![("PF-06821497".to_string(), "Pfizer".to_string())]
        );
    }

    #[test]
    fn parses_ctgov_v2_other_names_and_historical_sponsor_offline() {
        let ctgov_json = json!({
            "studies": [
                {
                    "protocolSection": {
                        "identificationModule": {
                            "nctId": "NCT04123456"
                        },
                        "statusModule": {
                            "overallStatus": "TERMINATED",
                            "whyStopped": "Business decision following therapeutic area exit; not due to safety or efficacy."
                        },
                        "sponsorCollaboratorsModule": {
                            "leadSponsor": {
                                "name": "Eli Lilly and Company"
                            },
                            "collaborators": [
                                { "name": "Academic Oncology Consortium" }
                            ]
                        },
                        "designModule": {
                            "phases": ["PHASE1", "PHASE2"]
                        },
                        "armsInterventionsModule": {
                            "interventions": [
                                {
                                    "name": "LY3502970",
                                    "otherNames": ["LY3502970", "Orforglipron-Analog"]
                                }
                            ]
                        }
                    }
                }
            ]
        });

        let trials = parse_ctgov_studies_provenance_json(&ctgov_json).unwrap();
        assert_eq!(trials.len(), 1);
        let t = &trials[0];
        assert_eq!(t.nct_id, "NCT04123456");
        assert_eq!(t.lead_sponsor, "Eli Lilly and Company");
        assert_eq!(t.max_phase, ProgramStage::Phase1_2);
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
                "docs": [
                    {
                        "patNum": ["11234567"],
                        "patAssignorName": ["ELI LILLY AND COMPANY"],
                        "patAssigneeName": ["FOCUSED BIOTECH INC."],
                        "recordedDate": "2024-03-19T00:00:00Z",
                        "conveyanceText": "ASSIGNMENT OF ASSIGNORS INTEREST (SEE DOCUMENT FOR DETAILS)."
                    }
                ]
            }
        });

        let hops = parse_uspto_assignment_json(&uspto_json).unwrap();
        assert_eq!(hops.len(), 1);
        assert_eq!(hops[0].patent_or_application_id, "11234567");
        assert_eq!(hops[0].assignor, "ELI LILLY AND COMPANY");
        assert_eq!(hops[0].assignee, "FOCUSED BIOTECH INC.");
        assert_eq!(
            hops[0].recorded_date.as_deref(),
            Some("2024-03-19T00:00:00Z")
        );
    }

    #[test]
    fn end_to_end_offline_provenance_pipeline_scores_shelf_arbitrage() {
        let pubchem = extract_pubchem_lineage(
            Some(&json!({
                "PropertyTable": {
                    "Properties": [{ "CID": 999001, "InChIKey": "ABCDEFGHJKLMNP-UHFFFAOYSA-N" }]
                }
            })),
            Some(&json!({
                "InformationList": {
                    "Information": [{ "CID": 999001, "Synonym": ["FOC-101", "LY3502970"] }]
                }
            })),
        )
        .unwrap();

        let trials = parse_ctgov_studies_provenance_json(&json!({
            "studies": [{
                "protocolSection": {
                    "identificationModule": { "nctId": "NCT04123456" },
                    "statusModule": {
                        "overallStatus": "TERMINATED",
                        "whyStopped": "Strategic reprioritization after therapeutic area exit; not due to safety or efficacy."
                    },
                    "sponsorCollaboratorsModule": {
                        "leadSponsor": { "name": "Eli Lilly and Company" }
                    },
                    "designModule": { "phases": ["PHASE2"] },
                    "armsInterventionsModule": {
                        "interventions": [{ "otherNames": ["LY3502970"] }]
                    }
                }
            }]
        }))
        .unwrap();

        let hops = parse_uspto_assignment_json(&json!({
            "response": {
                "docs": [{
                    "patNum": ["11234567"],
                    "patAssignorName": ["ELI LILLY AND COMPANY"],
                    "patAssigneeName": ["FOCUSED BIOTECH INC."],
                    "recordedDate": "2024-03-19",
                    "conveyanceText": "ASSIGNMENT OF ASSIGNORS INTEREST"
                }]
            }
        }))
        .unwrap();

        let input = build_shelf_provenance_input(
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
        );

        let report = evaluate_shelf_arbitrage(&input);
        assert!(report.big_pharma_origin_detected);
        assert_eq!(report.ancestral_big_pharma, vec!["Eli Lilly".to_string()]);
        assert_eq!(
            report.shelving_reason,
            ShelvingReason::NonScientificShelving
        );
        assert_eq!(report.highest_derisked_phase, ProgramStage::Phase2);
        assert!(report.shelf_arbitrage_score >= dec!(95));
    }

    #[test]
    fn parses_flat_uspto_assignments_and_rejects_malformed_json() {
        let flat_uspto = json!({
            "assignments": [
                {
                    "patentNumber": "US11999888B2",
                    "assignor": "Novartis AG",
                    "assignee": "Spinout Bio Inc.",
                    "recorded_date": "2025-01-10",
                    "conveyance_text": "PATENT ASSIGNMENT"
                }
            ]
        });
        let hops = parse_uspto_assignment_json(&flat_uspto).unwrap();
        assert_eq!(hops.len(), 1);
        assert_eq!(hops[0].patent_or_application_id, "US11999888B2");
        assert_eq!(hops[0].assignor, "Novartis AG");

        assert!(parse_pubchem_inchikey_json(&json!({})).is_err());
        assert!(parse_pubchem_synonyms_json(&json!({})).is_err());
        assert!(parse_ctgov_studies_provenance_json(&json!({})).is_err());
        assert!(parse_uspto_assignment_json(&json!({})).is_err());
    }
}
