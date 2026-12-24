//! Free Open Targets Platform GraphQL v4 provider.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;
use serde_json::{Value, json};

use super::http::{
    DEFAULT_USER_AGENT, ThrottledClient, fetch_err, json_str, non_empty_str,
    truncate_ellipsis as truncate,
};
use crate::domain::target_biology::{
    DepMapLineageDependency, OpenTargetsSearchHit, TargetBaselineExpression, TargetBiologyProfile,
    TargetDiseaseAssociation, TargetGeneticConstraint, TargetInteractionEdge, TargetKnownDrugRef,
    TargetPathwayRef, TargetSafetyEffect, TargetSafetyLiability, TargetTractabilityBucket,
};
use crate::research_data::{BoxFuture, ResearchDataError, TargetBiologyProvider};

const OPEN_TARGETS_GRAPHQL_URL: &str = "https://api.platform.opentargets.org/api/v4/graphql";
const MAX_EXPRESSION_ROWS: usize = 16;

const SEARCH_TARGETS_QUERY: &str = r#"
query SearchTargets($queryString: String!, $size: Int!) {
  search(queryString: $queryString, entityNames: ["target"], page: { index: 0, size: $size }) {
    hits { id entity name description }
  }
}
"#;

const PROFILE_EXTENDED_FIELDS: &str = r#"
    depMapEssentiality { tissueName screens { geneEffect } }
    interactions(page: { index: 0, size: 25 }) { rows { sourceDatabase score targetB { id approvedSymbol } } }
    knownDrugs(size: 50) { rows { phase status drugType mechanismOfAction drug { id name } disease { name } } }
"#;

const PROFILE_BASE_FIELDS: &str = r#"
    id approvedSymbol approvedName biotype
    proteinIds { id source }
    functionDescriptions
    subcellularLocations { location source }
    geneticConstraint { constraintType score oe oeUpper }
    pathways { pathwayId pathway topLevelTerm }
    tractability { label modality value }
    safetyLiabilities { event eventId datasource url literature effects { direction dosing } biosamples { tissueLabel } }
    baselineExpression(page: { index: 0, size: 500 }) {
      count rows { datatypeId datasourceId unit median max specificity_score tissueBiosampleFromSource tissueBiosample { biosampleId biosampleName } }
    }
    associatedDiseases(page: { index: 0, size: 50 }) {
      count rows { score disease { id name } datatypeScores { id score } }
    }
"#;

fn target_profile_query(extended: bool) -> String {
    let op = if extended {
        "TargetProfile"
    } else {
        "TargetProfileCore"
    };
    let extra = if extended {
        PROFILE_EXTENDED_FIELDS
    } else {
        ""
    };
    format!(
        "query {op}($ensemblId: String!) {{ target(ensemblId: $ensemblId) {{ {PROFILE_BASE_FIELDS}{extra} }} }}"
    )
}

pub struct OpenTargetsProvider {
    http: ThrottledClient,
    endpoint: String,
}

impl Default for OpenTargetsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenTargetsProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("open_targets", DEFAULT_USER_AGENT, 30, 200),
            endpoint: OPEN_TARGETS_GRAPHQL_URL.to_string(),
        }
    }

    async fn post_graphql(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<Value, ResearchDataError> {
        let body = self
            .http
            .post_json(
                &self.endpoint,
                &json!({ "query": query, "variables": variables }),
            )
            .await?;
        if let Some(errors) = body.get("errors").and_then(Value::as_array)
            && !errors.is_empty()
            && body.get("data").is_none_or(Value::is_null)
        {
            let msg = errors
                .iter()
                .map(|e| {
                    e.get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| e.to_string())
                })
                .collect::<Vec<_>>()
                .join("; ");
            return Err(fetch_err("open_targets", format!("GraphQL error: {msg}")));
        }
        Ok(body)
    }
}

impl TargetBiologyProvider for OpenTargetsProvider {
    fn provider_key(&self) -> &'static str {
        "open_targets"
    }

    fn search_targets<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenTargetsSearchHit>, ResearchDataError>> {
        let (q, size) = (query.trim().to_string(), limit.clamp(1, 25));
        Box::pin(async move {
            if q.is_empty() {
                return Ok(Vec::new());
            }
            let body = self
                .post_graphql(
                    SEARCH_TARGETS_QUERY,
                    json!({ "queryString": q, "size": size }),
                )
                .await?;
            parse_search_response(&body)
        })
    }

    fn fetch_target_profile<'a>(
        &'a self,
        ensembl_id: &'a str,
    ) -> BoxFuture<'a, Result<TargetBiologyProfile, ResearchDataError>> {
        let eid = ensembl_id.trim().to_ascii_uppercase();
        Box::pin(async move {
            if eid.is_empty() {
                return Err(fetch_err("open_targets", "Ensembl ID cannot be empty"));
            }
            let vars = json!({ "ensemblId": eid });
            let body = match self
                .post_graphql(&target_profile_query(true), vars.clone())
                .await
            {
                Ok(b) => b,
                Err(ResearchDataError::FetchFailed { reason, .. })
                    if reason.contains("GraphQL error") || reason.contains("HTTP 400") =>
                {
                    self.post_graphql(&target_profile_query(false), vars)
                        .await?
                }
                Err(e) => return Err(e),
            };
            parse_target_profile_response(&body, &eid, Utc::now())
        })
    }
}

pub(crate) fn parse_search_response(
    body: &Value,
) -> Result<Vec<OpenTargetsSearchHit>, ResearchDataError> {
    let Some(hits) = body.pointer("/data/search/hits").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    Ok(hits
        .iter()
        .filter_map(|hit| {
            let entity = hit
                .get("entity")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !entity.is_empty() && !entity.eq_ignore_ascii_case("target") {
                return None;
            }
            let (id, name) = (json_str(hit, "id")?, json_str(hit, "name")?);
            let description = json_str(hit, "description");
            Some(OpenTargetsSearchHit {
                ensembl_id: id,
                approved_symbol: name.to_ascii_uppercase(),
                approved_name: description.clone().unwrap_or(name),
                description,
            })
        })
        .collect())
}

pub(crate) fn parse_target_profile_response(
    body: &Value,
    requested_ensembl_id: &str,
    now: DateTime<Utc>,
) -> Result<TargetBiologyProfile, ResearchDataError> {
    let Some(obj) = body.pointer("/data/target").and_then(Value::as_object) else {
        return Err(ResearchDataError::NotFound {
            provider: "open_targets".into(),
            resource: requested_ensembl_id.to_string(),
        });
    };
    let get = |k| obj.get(k);
    let get_str = |k| get(k).and_then(Value::as_str);

    let (mut uniprot_swiss, mut uniprot_trembl) = (None, None);
    for p in get("proteinIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let src = p.get("source").and_then(Value::as_str).unwrap_or_default();
        let pid = p.get("id").and_then(Value::as_str).unwrap_or_default();
        if pid.is_empty() {
            continue;
        }
        if src == "uniprot_swissprot" && uniprot_swiss.is_none() {
            uniprot_swiss = Some(pid.to_string());
        } else if src == "uniprot_trembl" && uniprot_trembl.is_none() {
            uniprot_trembl = Some(pid.to_string());
        }
    }

    let function_descriptions = get("functionDescriptions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| truncate(s.trim(), 500))
                .filter(|s| !s.is_empty())
                .take(3)
                .collect()
        })
        .unwrap_or_default();

    let pathways = get("pathways")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    Some(TargetPathwayRef {
                        pathway_id: p.get("pathwayId").and_then(Value::as_str)?.to_string(),
                        pathway: p.get("pathway").and_then(Value::as_str)?.to_string(),
                        top_level_term: p
                            .get("topLevelTerm")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    })
                })
                .take(15)
                .collect()
        })
        .unwrap_or_default();

    let tractability = get("tractability")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|b| {
                    Some(TargetTractabilityBucket {
                        modality: b.get("modality").and_then(Value::as_str)?.to_string(),
                        label: b.get("label").and_then(Value::as_str)?.to_string(),
                        value: b.get("value").and_then(Value::as_bool).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let safety_liabilities = get("safetyLiabilities")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let event = json_str(s, "event")?;
                    let effects = s
                        .get("effects")
                        .and_then(Value::as_array)
                        .map(|ea| {
                            ea.iter()
                                .map(|e| TargetSafetyEffect {
                                    direction: e
                                        .get("direction")
                                        .and_then(Value::as_str)
                                        .map(str::to_string),
                                    dosing: e
                                        .get("dosing")
                                        .and_then(Value::as_str)
                                        .map(str::to_string),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut tissues: Vec<_> = s
                        .get("biosamples")
                        .and_then(Value::as_array)
                        .map(|ba| {
                            ba.iter()
                                .filter_map(|b| json_str(b, "tissueLabel"))
                                .collect()
                        })
                        .unwrap_or_default();
                    tissues.sort();
                    tissues.dedup();
                    Some(TargetSafetyLiability {
                        event,
                        event_id: s.get("eventId").and_then(Value::as_str).map(str::to_string),
                        datasource: s
                            .get("datasource")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        literature: s
                            .get("literature")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        url: s.get("url").and_then(Value::as_str).map(str::to_string),
                        effects,
                        tissues,
                    })
                })
                .take(30)
                .collect()
        })
        .unwrap_or_default();

    let raw_exprs: Vec<TargetBaselineExpression> = get("baselineExpression")
        .and_then(|be| be.get("rows"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let tissue_obj = r.get("tissueBiosample");
                    let tissue_name = tissue_obj
                        .and_then(|t| json_str(t, "biosampleName"))
                        .or_else(|| json_str(r, "tissueBiosampleFromSource"))?;
                    Some(TargetBaselineExpression {
                        tissue_id: tissue_obj
                            .and_then(|t| t.get("biosampleId"))
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        tissue_name,
                        datatype: r
                            .get("datatypeId")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_string(),
                        datasource: r
                            .get("datasourceId")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_string(),
                        unit: r
                            .get("unit")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        median: json_to_decimal(r.get("median")),
                        max: json_to_decimal(r.get("max")),
                        specificity_score: json_to_decimal(r.get("specificity_score")),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let baseline_expressions = select_top_expressions(raw_exprs);

    let associated_diseases = get("associatedDiseases")
        .and_then(|ad| ad.get("rows"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|row| {
                    let disease = row.get("disease")?;
                    let dt_map: HashMap<&str, Decimal> = row
                        .get("datatypeScores")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|dt| {
                            Some((dt.get("id")?.as_str()?, json_to_decimal(dt.get("score"))?))
                        })
                        .collect();
                    Some(TargetDiseaseAssociation {
                        disease_id: disease.get("id")?.as_str()?.to_string(),
                        disease_name: disease.get("name")?.as_str()?.to_string(),
                        overall_score: json_to_decimal(row.get("score"))?,
                        genetic_association: dt_map.get("genetic_association").copied(),
                        somatic_mutation: dt_map.get("somatic_mutation").copied(),
                        known_drug: dt_map.get("known_drug").copied(),
                        animal_model: dt_map.get("animal_model").copied(),
                        literature: dt_map.get("literature").copied(),
                        affected_pathway: dt_map.get("affected_pathway").copied(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let mut subcellular_locations: Vec<_> = get("subcellularLocations")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|i| json_str(i, "location").or_else(|| non_empty_str(Some(i))))
                .collect()
        })
        .unwrap_or_default();
    subcellular_locations.sort();
    subcellular_locations.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    subcellular_locations.truncate(12);

    let genetic_constraint = get("geneticConstraint")
        .and_then(Value::as_array)
        .and_then(|arr| {
            let lof = arr.iter().find(|e| {
                e.get("constraintType")
                    .and_then(Value::as_str)
                    .is_some_and(|ct| ct.eq_ignore_ascii_case("lof"))
            })?;
            let (pli, oe_lof, loeuf) = (
                json_to_decimal(lof.get("score")),
                json_to_decimal(lof.get("oe")),
                json_to_decimal(lof.get("oeUpper")),
            );
            (pli.is_some() || oe_lof.is_some() || loeuf.is_some())
                .then_some(TargetGeneticConstraint { pli, loeuf, oe_lof })
        });

    let mut depmap_essentiality: Vec<_> = get("depMapEssentiality")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| {
                    let lineage = json_str(entry, "tissueName")?;
                    let screens = entry.get("screens").and_then(Value::as_array);
                    let mut effects: Vec<_> = screens
                        .into_iter()
                        .flatten()
                        .filter_map(|s| json_to_decimal(s.get("geneEffect")))
                        .collect();
                    let dep_count = (!effects.is_empty()).then(|| {
                        effects
                            .iter()
                            .filter(|&&e| e <= Decimal::new(-5, 1))
                            .count() as u32
                    });
                    effects.sort();
                    Some(DepMapLineageDependency {
                        lineage,
                        gene_effect: (!effects.is_empty()).then(|| effects[effects.len() / 2]),
                        dependent_cell_lines: dep_count,
                        total_cell_lines: screens.map(|s| s.len() as u32),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    depmap_essentiality.sort_by_key(|a| a.gene_effect);
    depmap_essentiality.truncate(16);

    let interactions = get("interactions")
        .and_then(|v| v.get("rows"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|row| {
                    let tb = row.get("targetB")?;
                    let target_b_ensembl_id = json_str(tb, "id")?;
                    let target_b_symbol = json_str(tb, "approvedSymbol")
                        .unwrap_or_else(|| target_b_ensembl_id.clone())
                        .to_ascii_uppercase();
                    Some(TargetInteractionEdge {
                        target_b_ensembl_id,
                        target_b_symbol,
                        source_database: row
                            .get("sourceDatabase")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        score: json_to_decimal(row.get("score")),
                        interaction_type: None,
                    })
                })
                .take(25)
                .collect()
        })
        .unwrap_or_default();

    let known_drugs = get("knownDrugs")
        .and_then(|v| v.get("rows"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|row| {
                    let drug = row.get("drug")?;
                    let drug_id = json_str(drug, "id")?;
                    Some(TargetKnownDrugRef {
                        drug_name: json_str(drug, "name").unwrap_or_else(|| drug_id.clone()),
                        drug_id,
                        drug_type: json_str(row, "drugType"),
                        phase: row
                            .get("phase")
                            .and_then(|p| p.as_u64().or_else(|| p.as_f64().map(|f| f as u64)))
                            .and_then(|p| u8::try_from(p).ok()),
                        status: json_str(row, "status"),
                        disease_name: non_empty_str(row.pointer("/disease/name")),
                        mechanism_of_action: json_str(row, "mechanismOfAction"),
                    })
                })
                .take(50)
                .collect()
        })
        .unwrap_or_default();

    Ok(TargetBiologyProfile {
        ensembl_id: get_str("id").unwrap_or(requested_ensembl_id).to_string(),
        approved_symbol: get_str("approvedSymbol")
            .unwrap_or_default()
            .to_ascii_uppercase(),
        approved_name: get_str("approvedName").unwrap_or_default().to_string(),
        biotype: get_str("biotype").map(str::to_string),
        uniprot_id: uniprot_swiss.or(uniprot_trembl),
        function_descriptions,
        pathways,
        associated_diseases,
        tractability,
        baseline_expressions,
        safety_liabilities,
        subcellular_locations,
        genetic_constraint,
        depmap_essentiality,
        interactions,
        known_drugs,
        fetched_at: now,
    })
}

fn select_top_expressions(
    raw_exprs: Vec<TargetBaselineExpression>,
) -> Vec<TargetBaselineExpression> {
    let filtered: Vec<_> = if raw_exprs
        .iter()
        .any(|e| e.datasource.eq_ignore_ascii_case("gtex"))
    {
        raw_exprs
            .into_iter()
            .filter(|e| e.datasource.eq_ignore_ascii_case("gtex"))
            .collect()
    } else {
        let mut counts: HashMap<(String, String), (u8, usize)> = HashMap::new();
        for e in &raw_exprs {
            let unit = e.unit.to_ascii_lowercase();
            let pri = match unit.as_str() {
                "tpm" => 3,
                "cpm" | "fpkm" | "rpkm" => 2,
                _ if e.datatype.to_ascii_lowercase().contains("rna") => 1,
                _ => 0,
            };
            counts
                .entry((e.datasource.to_ascii_lowercase(), unit))
                .or_insert((pri, 0))
                .1 += 1;
        }
        match counts
            .into_iter()
            .max_by(|(k1, v1), (k2, v2)| v1.cmp(v2).then_with(|| k2.cmp(k1)))
            .map(|(k, _)| k)
        {
            Some((ds, unit)) => raw_exprs
                .into_iter()
                .filter(|e| {
                    e.datasource.eq_ignore_ascii_case(&ds) && e.unit.eq_ignore_ascii_case(&unit)
                })
                .collect(),
            None => raw_exprs,
        }
    };
    let mut by_tissue: HashMap<String, TargetBaselineExpression> = HashMap::new();
    for expr in filtered {
        let key = expr.tissue_name.to_ascii_lowercase();
        if by_tissue
            .get(&key)
            .is_none_or(|prev| expr.median > prev.median)
        {
            by_tissue.insert(key, expr);
        }
    }
    let mut out: Vec<_> = by_tissue.into_values().collect();
    out.sort_by(|a, b| {
        b.median
            .cmp(&a.median)
            .then_with(|| a.tissue_name.cmp(&b.tissue_name))
    });
    out.truncate(MAX_EXPRESSION_ROWS);
    out
}

fn json_to_decimal(val: Option<&Value>) -> Option<Decimal> {
    let f = val?.as_f64()?;
    f.is_finite()
        .then(|| Decimal::from_f64(f).map(|d| d.round_dp(4)))
        .flatten()
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;

    use super::*;

    #[test]
    fn parses_open_targets_search_and_profile_offline() {
        let search_json = json!({
            "data": { "search": { "hits": [
                { "id": "ENSG00000133703", "entity": "target", "name": "KRAS", "description": "KRas proto-oncogene, GTPase" },
                { "id": "EFO_0003060", "entity": "disease", "name": "NSCLC" }
            ] } }
        });
        let hits = parse_search_response(&search_json).unwrap();
        assert_eq!(
            (
                hits.len(),
                hits[0].ensembl_id.as_str(),
                hits[0].approved_symbol.as_str()
            ),
            (1, "ENSG00000133703", "KRAS")
        );

        let profile_json = json!({
            "data": {
                "target": {
                    "id": "ENSG00000133703",
                    "approvedSymbol": "KRAS",
                    "approvedName": "KRAS proto-oncogene, GTPase",
                    "biotype": "protein_coding",
                    "proteinIds": [{ "id": "A0A8I5KQ21", "source": "uniprot_trembl" }, { "id": "P01116", "source": "uniprot_swissprot" }],
                    "functionDescriptions": ["Ras GTPase involved in MAPK signaling."],
                    "pathways": [{ "pathwayId": "R-HSA-5673001", "pathway": "RAF/MAP kinase cascade", "topLevelTerm": "Signal Transduction" }],
                    "tractability": [{ "modality": "SM", "label": "Approved Drug", "value": true }, { "modality": "AB", "label": "Approved Drug", "value": false }],
                    "safetyLiabilities": [{
                        "event": "hepatotoxicity",
                        "eventId": "EFO_0001",
                        "datasource": "ToxCast",
                        "effects": [{ "direction": "Inhibition", "dosing": "Chronic" }],
                        "biosamples": [{ "tissueLabel": "liver" }]
                    }],
                    "baselineExpression": {
                        "count": 2,
                        "rows": [
                            { "datatypeId": "bulk rna-seq", "datasourceId": "gtex", "unit": "TPM", "median": 12.3456, "max": 20.0, "specificity_score": 0.1, "tissueBiosample": { "biosampleId": "UBERON_1", "biosampleName": "lung" } },
                            { "datatypeId": "mass-spectrometry proteomics", "datasourceId": "PRIDE", "unit": "PPB", "median": 55000.0, "tissueBiosampleFromSource": "Pituitary" }
                        ]
                    },
                    "associatedDiseases": {
                        "count": 1,
                        "rows": [{ "score": 0.85, "disease": { "id": "EFO_0003060", "name": "non-small cell lung carcinoma" }, "datatypeScores": [{ "id": "somatic_mutation", "score": 0.91 }, { "id": "known_drug", "score": 0.88 }] }]
                    }
                }
            }
        });
        let p =
            parse_target_profile_response(&profile_json, "ENSG00000133703", Utc::now()).unwrap();
        assert_eq!(p.uniprot_id.as_deref(), Some("P01116"));
        assert_eq!(
            (
                p.baseline_expressions.len(),
                p.baseline_expressions[0].tissue_name.as_str(),
                p.baseline_expressions[0].median
            ),
            (1, "lung", Some(dec!(12.3456)))
        );
        assert_eq!(
            (
                p.associated_diseases[0].somatic_mutation,
                &p.safety_liabilities[0].tissues
            ),
            (Some(dec!(0.91)), &vec!["liver".into()])
        );
    }

    #[test]
    fn parses_phase_8b_open_targets_v4_extended_fields() {
        let payload = json!({
            "data": {
                "target": {
                    "id": "ENSG00000165392",
                    "approvedSymbol": "WRN",
                    "approvedName": "WRN RecQ like helicase",
                    "biotype": "protein_coding",
                    "subcellularLocations": [{ "location": "Nucleoplasm", "source": "HPA_main" }, { "location": "Nucleolus", "source": "HPA_main" }],
                    "geneticConstraint": [{ "constraintType": "syn", "score": 0.1, "oe": 1.0, "oeUpper": 1.1 }, { "constraintType": "lof", "score": 0.992, "oe": 0.14, "oeUpper": 0.24 }],
                    "depMapEssentiality": [{ "tissueName": "Bowel", "screens": [{ "geneEffect": -1.10 }, { "geneEffect": -0.82 }, { "geneEffect": -0.20 }] }],
                    "interactions": { "rows": [{ "sourceDatabase": "signor", "score": 0.85, "targetB": { "id": "ENSG00000141510", "approvedSymbol": "TP53" } }] },
                    "knownDrugs": { "rows": [{ "phase": 2, "status": "Recruiting", "drugType": "Small molecule", "mechanismOfAction": "WRN inhibitor", "drug": { "id": "CHEMBL123", "name": "HRO761" }, "disease": { "name": "colorectal cancer" } }] },
                    "associatedDiseases": { "count": 0, "rows": [] }
                }
            }
        });
        let prof = parse_target_profile_response(&payload, "ENSG00000165392", Utc::now()).unwrap();
        assert_eq!(prof.subcellular_locations, vec!["Nucleolus", "Nucleoplasm"]);
        let gc = prof.genetic_constraint.expect("genetic constraint parsed");
        assert_eq!((gc.loeuf, gc.pli), (Some(dec!(0.24)), Some(dec!(0.992))));
        assert_eq!(
            (
                prof.depmap_essentiality.len(),
                prof.depmap_essentiality[0].gene_effect,
                prof.depmap_essentiality[0].dependent_cell_lines
            ),
            (1, Some(dec!(-0.82)), Some(2))
        );
        assert_eq!(
            (
                prof.interactions.len(),
                prof.interactions[0].target_b_symbol.as_str()
            ),
            (1, "TP53")
        );
        assert_eq!(
            (
                prof.known_drugs.len(),
                prof.known_drugs[0].drug_name.as_str()
            ),
            (1, "HRO761")
        );
    }

    #[tokio::test]
    #[ignore = "live network test against api.platform.opentargets.org"]
    async fn live_open_targets_kras_lookup() {
        let provider = OpenTargetsProvider::new();
        assert!(
            provider
                .search_targets("KRAS", 5)
                .await
                .unwrap()
                .iter()
                .any(|h| h.approved_symbol == "KRAS")
        );
        let prof = provider
            .fetch_target_profile("ENSG00000133703")
            .await
            .unwrap();
        assert_eq!(
            (prof.approved_symbol.as_str(), prof.uniprot_id.as_deref()),
            ("KRAS", Some("P01116"))
        );
        assert!(!prof.associated_diseases.is_empty() && !prof.tractability.is_empty());
    }
}
