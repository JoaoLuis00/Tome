//! Free Open Targets Platform GraphQL v4 provider
//! (`https://api.platform.opentargets.org/api/v4/graphql`) for human genetic
//! validation scores, druggability tractability, baseline tissue expression,
//! pathways, and target safety liabilities.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::domain::target_biology::{
    DepMapLineageDependency, OpenTargetsSearchHit, TargetBaselineExpression, TargetBiologyProfile,
    TargetDiseaseAssociation, TargetGeneticConstraint, TargetInteractionEdge, TargetKnownDrugRef,
    TargetPathwayRef, TargetSafetyEffect, TargetSafetyLiability, TargetTractabilityBucket,
};
use crate::research_data::{BoxFuture, ResearchDataError, TargetBiologyProvider};

const OPEN_TARGETS_GRAPHQL_URL: &str = "https://api.platform.opentargets.org/api/v4/graphql";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(200);
const DEFAULT_USER_AGENT: &str = "Tome/0.1 (+https://github.com/JoaoLuis00/Tome)";
const MAX_EXPRESSION_ROWS: usize = 16;

const SEARCH_TARGETS_QUERY: &str = r#"
query SearchTargets($queryString: String!, $size: Int!) {
  search(queryString: $queryString, entityNames: ["target"], page: { index: 0, size: $size }) {
    hits {
      id
      entity
      name
      description
    }
  }
}
"#;

const TARGET_PROFILE_QUERY: &str = r#"
query TargetProfile($ensemblId: String!) {
  target(ensemblId: $ensemblId) {
    id
    approvedSymbol
    approvedName
    biotype
    proteinIds {
      id
      source
    }
    functionDescriptions
    subcellularLocations {
      location
      source
    }
    geneticConstraint {
      constraintType
      score
      oe
      oeUpper
    }
    depMapEssentiality {
      tissueName
      screens {
        geneEffect
      }
    }
    interactions(page: { index: 0, size: 25 }) {
      rows {
        sourceDatabase
        score
        targetB {
          id
          approvedSymbol
        }
      }
    }
    knownDrugs(size: 50) {
      rows {
        phase
        status
        drugType
        mechanismOfAction
        drug {
          id
          name
        }
        disease {
          name
        }
      }
    }
    pathways {
      pathwayId
      pathway
      topLevelTerm
    }
    tractability {
      label
      modality
      value
    }
    safetyLiabilities {
      event
      eventId
      datasource
      url
      literature
      effects {
        direction
        dosing
      }
      biosamples {
        tissueLabel
      }
    }
    baselineExpression(page: { index: 0, size: 500 }) {
      count
      rows {
        datatypeId
        datasourceId
        unit
        median
        max
        specificity_score
        tissueBiosampleFromSource
        tissueBiosample {
          biosampleId
          biosampleName
        }
      }
    }
    associatedDiseases(page: { index: 0, size: 50 }) {
      count
      rows {
        score
        disease {
          id
          name
        }
        datatypeScores {
          id
          score
        }
      }
    }
  }
}
"#;

/// Fallback query if an upstream Open Targets v4 release renames or deprecates
/// one of the extended Phase 8B fields (e.g. `knownDrugs` / `depMapEssentiality`).
const TARGET_PROFILE_QUERY_CORE: &str = r#"
query TargetProfileCore($ensemblId: String!) {
  target(ensemblId: $ensemblId) {
    id
    approvedSymbol
    approvedName
    biotype
    proteinIds {
      id
      source
    }
    functionDescriptions
    subcellularLocations {
      location
      source
    }
    geneticConstraint {
      constraintType
      score
      oe
      oeUpper
    }
    pathways {
      pathwayId
      pathway
      topLevelTerm
    }
    tractability {
      label
      modality
      value
    }
    safetyLiabilities {
      event
      eventId
      datasource
      url
      literature
      effects {
        direction
        dosing
      }
      biosamples {
        tissueLabel
      }
    }
    baselineExpression(page: { index: 0, size: 500 }) {
      count
      rows {
        datatypeId
        datasourceId
        unit
        median
        max
        specificity_score
        tissueBiosampleFromSource
        tissueBiosample {
          biosampleId
          biosampleName
        }
      }
    }
    associatedDiseases(page: { index: 0, size: 50 }) {
      count
      rows {
        score
        disease {
          id
          name
        }
        datatypeScores {
          id
          score
        }
      }
    }
  }
}
"#;

/// Rate-limited Open Targets GraphQL v4 client implementing [`TargetBiologyProvider`].
pub struct OpenTargetsProvider {
    client: reqwest::Client,
    endpoint: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for OpenTargetsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenTargetsProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("failed to construct reqwest HTTP client");
        Self {
            client,
            endpoint: OPEN_TARGETS_GRAPHQL_URL.to_string(),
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
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers
    }

    async fn post_graphql(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<Value, ResearchDataError> {
        self.wait_rate_limit().await;

        let payload = json!({
            "query": query,
            "variables": variables,
        });

        let resp = self
            .client
            .post(&self.endpoint)
            .headers(Self::default_headers())
            .json(&payload)
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "open_targets".into(),
                reason: format!("request failed: {e}"),
            })?;

        let status = resp.status();
        if status.as_u16() == 429 {
            return Err(ResearchDataError::ProviderUnavailable(
                "open_targets rate limited (HTTP 429)".into(),
            ));
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(ResearchDataError::FetchFailed {
                provider: "open_targets".into(),
                reason: format!("HTTP {}: {}", status.as_u16(), truncate(&body, 240)),
            });
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "open_targets".into(),
                reason: format!("invalid JSON: {e}"),
            })?;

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
            return Err(ResearchDataError::FetchFailed {
                provider: "open_targets".into(),
                reason: format!("GraphQL error: {msg}"),
            });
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
        let q = query.trim().to_string();
        let size = limit.clamp(1, 25);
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
                return Err(ResearchDataError::FetchFailed {
                    provider: "open_targets".into(),
                    reason: "Ensembl ID cannot be empty".into(),
                });
            }
            let body = match self
                .post_graphql(TARGET_PROFILE_QUERY, json!({ "ensemblId": eid }))
                .await
            {
                Ok(b) => b,
                Err(ResearchDataError::FetchFailed { reason, .. })
                    if reason.contains("GraphQL error") || reason.contains("HTTP 400") =>
                {
                    self.post_graphql(TARGET_PROFILE_QUERY_CORE, json!({ "ensemblId": eid }))
                        .await?
                }
                Err(e) => return Err(e),
            };
            parse_target_profile_response(&body, &eid, Utc::now())
        })
    }
}

// ---------------------------------------------------------------------------
// Pure JSON Parsers (unit-tested offline)
// ---------------------------------------------------------------------------

pub(crate) fn parse_search_response(
    body: &Value,
) -> Result<Vec<OpenTargetsSearchHit>, ResearchDataError> {
    let Some(hits) = body.pointer("/data/search/hits").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };

    let mut out = Vec::new();
    for hit in hits {
        let entity = hit
            .get("entity")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !entity.is_empty() && !entity.eq_ignore_ascii_case("target") {
            continue;
        }
        let Some(id) = hit.get("id").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let Some(name) = hit.get("name").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if id.is_empty() || name.is_empty() {
            continue;
        }
        let description = hit
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        out.push(OpenTargetsSearchHit {
            ensembl_id: id.to_string(),
            approved_symbol: name.to_ascii_uppercase(),
            approved_name: description.clone().unwrap_or_else(|| name.to_string()),
            description,
        });
    }
    Ok(out)
}

pub(crate) fn parse_target_profile_response(
    body: &Value,
    requested_ensembl_id: &str,
    now: DateTime<Utc>,
) -> Result<TargetBiologyProfile, ResearchDataError> {
    let target = body.pointer("/data/target");
    let Some(obj) = target.and_then(Value::as_object) else {
        return Err(ResearchDataError::NotFound {
            provider: "open_targets".into(),
            resource: requested_ensembl_id.to_string(),
        });
    };

    let ensembl_id = obj
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or(requested_ensembl_id)
        .to_string();
    let approved_symbol = obj
        .get("approvedSymbol")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_uppercase();
    let approved_name = obj
        .get("approvedName")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let biotype = obj
        .get("biotype")
        .and_then(Value::as_str)
        .map(str::to_string);

    // Prefer reviewed UniProt Swiss-Prot accession, fallback to TrEMBL
    let mut uniprot_swiss: Option<String> = None;
    let mut uniprot_trembl: Option<String> = None;
    if let Some(pids) = obj.get("proteinIds").and_then(Value::as_array) {
        for p in pids {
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
    }
    let uniprot_id = uniprot_swiss.or(uniprot_trembl);

    let function_descriptions: Vec<String> = obj
        .get("functionDescriptions")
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

    let pathways: Vec<TargetPathwayRef> = obj
        .get("pathways")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let pathway_id = p.get("pathwayId").and_then(Value::as_str)?.to_string();
                    let pathway = p.get("pathway").and_then(Value::as_str)?.to_string();
                    let top_level_term = p
                        .get("topLevelTerm")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    Some(TargetPathwayRef {
                        pathway_id,
                        pathway,
                        top_level_term,
                    })
                })
                .take(15)
                .collect()
        })
        .unwrap_or_default();

    let tractability: Vec<TargetTractabilityBucket> = obj
        .get("tractability")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|b| {
                    let modality = b.get("modality").and_then(Value::as_str)?.to_string();
                    let label = b.get("label").and_then(Value::as_str)?.to_string();
                    let value = b.get("value").and_then(Value::as_bool).unwrap_or(false);
                    Some(TargetTractabilityBucket {
                        modality,
                        label,
                        value,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let safety_liabilities: Vec<TargetSafetyLiability> = obj
        .get("safetyLiabilities")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let event = s.get("event").and_then(Value::as_str)?.trim().to_string();
                    if event.is_empty() {
                        return None;
                    }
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
                    let mut tissues: Vec<String> = s
                        .get("biosamples")
                        .and_then(Value::as_array)
                        .map(|ba| {
                            ba.iter()
                                .filter_map(|b| b.get("tissueLabel").and_then(Value::as_str))
                                .map(str::trim)
                                .filter(|t| !t.is_empty())
                                .map(str::to_string)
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

    // Baseline expression: prefer GTEx bulk RNA-seq (TPM), fallback to other datasources if GTEx absent;
    // deduplicate per tissue keeping highest median, then take top MAX_EXPRESSION_ROWS.
    let raw_exprs: Vec<TargetBaselineExpression> = obj
        .get("baselineExpression")
        .and_then(|be| be.get("rows"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let tissue_obj = r.get("tissueBiosample");
                    let tissue_name = tissue_obj
                        .and_then(|t| t.get("biosampleName"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            r.get("tissueBiosampleFromSource")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        })?
                        .to_string();
                    let tissue_id = tissue_obj
                        .and_then(|t| t.get("biosampleId"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let datatype = r
                        .get("datatypeId")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let datasource = r
                        .get("datasourceId")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let unit = r
                        .get("unit")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let median = json_to_decimal(r.get("median"));
                    let max = json_to_decimal(r.get("max"));
                    let specificity_score = json_to_decimal(r.get("specificity_score"));
                    Some(TargetBaselineExpression {
                        tissue_id,
                        tissue_name,
                        datatype,
                        datasource,
                        unit,
                        median,
                        max,
                        specificity_score,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let has_gtex = raw_exprs
        .iter()
        .any(|e| e.datasource.eq_ignore_ascii_case("gtex"));
    let filtered_exprs: Vec<TargetBaselineExpression> = if has_gtex {
        raw_exprs
            .into_iter()
            .filter(|e| e.datasource.eq_ignore_ascii_case("gtex"))
            .collect()
    } else {
        // Keep a single consistent (datasource, unit) group so incomparable units
        // (e.g. proteomics PPB vs RNA-seq TPM/CPM) are never ranked together.
        let mut counts: HashMap<(String, String), (u8, usize)> = HashMap::new();
        for e in &raw_exprs {
            let ds = e.datasource.to_ascii_lowercase();
            let unit = e.unit.to_ascii_lowercase();
            let unit_priority = match unit.as_str() {
                "tpm" => 3,
                "cpm" | "fpkm" | "rpkm" => 2,
                _ if e.datatype.to_ascii_lowercase().contains("rna") => 1,
                _ => 0,
            };
            let entry = counts.entry((ds, unit)).or_insert((unit_priority, 0));
            entry.1 += 1;
        }
        let best_group = counts
            .into_iter()
            .max_by(|(k1, v1), (k2, v2)| v1.cmp(v2).then_with(|| k2.cmp(k1)))
            .map(|(k, _)| k);
        if let Some((best_ds, best_unit)) = best_group {
            raw_exprs
                .into_iter()
                .filter(|e| {
                    e.datasource.eq_ignore_ascii_case(&best_ds)
                        && e.unit.eq_ignore_ascii_case(&best_unit)
                })
                .collect()
        } else {
            raw_exprs
        }
    };

    let mut by_tissue: HashMap<String, TargetBaselineExpression> = HashMap::new();
    for expr in filtered_exprs {
        let key = expr.tissue_name.to_ascii_lowercase();
        let replace = by_tissue
            .get(&key)
            .is_none_or(|prev| expr.median > prev.median);
        if replace {
            by_tissue.insert(key, expr);
        }
    }
    let mut baseline_expressions: Vec<TargetBaselineExpression> = by_tissue.into_values().collect();
    baseline_expressions.sort_by(|a, b| {
        b.median
            .cmp(&a.median)
            .then_with(|| a.tissue_name.cmp(&b.tissue_name))
    });
    baseline_expressions.truncate(MAX_EXPRESSION_ROWS);

    let associated_diseases: Vec<TargetDiseaseAssociation> = obj
        .get("associatedDiseases")
        .and_then(|ad| ad.get("rows"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|row| {
                    let disease = row.get("disease")?;
                    let disease_id = disease.get("id").and_then(Value::as_str)?.to_string();
                    let disease_name = disease.get("name").and_then(Value::as_str)?.to_string();
                    let overall_score = json_to_decimal(row.get("score"))?;

                    let mut dt_map: HashMap<&str, Decimal> = HashMap::new();
                    if let Some(dts) = row.get("datatypeScores").and_then(Value::as_array) {
                        for dt in dts {
                            if let (Some(id), Some(sc)) = (
                                dt.get("id").and_then(Value::as_str),
                                json_to_decimal(dt.get("score")),
                            ) {
                                dt_map.insert(id, sc);
                            }
                        }
                    }

                    Some(TargetDiseaseAssociation {
                        disease_id,
                        disease_name,
                        overall_score,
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

    let subcellular_locations: Vec<String> = {
        let mut locs: Vec<String> = obj
            .get("subcellularLocations")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        item.get("location")
                            .and_then(Value::as_str)
                            .or_else(|| item.as_str())
                    })
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        locs.sort();
        locs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        locs.truncate(12);
        locs
    };

    let genetic_constraint: Option<TargetGeneticConstraint> = obj
        .get("geneticConstraint")
        .and_then(Value::as_array)
        .and_then(|arr| {
            let lof = arr.iter().find(|entry| {
                entry
                    .get("constraintType")
                    .and_then(Value::as_str)
                    .is_some_and(|ct| ct.eq_ignore_ascii_case("lof"))
            })?;
            let pli = json_to_decimal(lof.get("score"));
            let oe_lof = json_to_decimal(lof.get("oe"));
            let loeuf = json_to_decimal(lof.get("oeUpper"));
            if pli.is_none() && oe_lof.is_none() && loeuf.is_none() {
                None
            } else {
                Some(TargetGeneticConstraint { pli, loeuf, oe_lof })
            }
        });

    let depmap_essentiality: Vec<DepMapLineageDependency> = obj
        .get("depMapEssentiality")
        .and_then(Value::as_array)
        .map(|arr| {
            let mut rows: Vec<DepMapLineageDependency> = arr
                .iter()
                .filter_map(|entry| {
                    let lineage = entry
                        .get("tissueName")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())?
                        .to_string();
                    let screens = entry.get("screens").and_then(Value::as_array);
                    let mut effects: Vec<Decimal> = screens
                        .map(|sarr| {
                            sarr.iter()
                                .filter_map(|s| json_to_decimal(s.get("geneEffect")))
                                .collect()
                        })
                        .unwrap_or_default();
                    let total = screens.map(|s| s.len() as u32);
                    let dep_count = if !effects.is_empty() {
                        Some(
                            effects
                                .iter()
                                .filter(|&&e| e <= Decimal::new(-5, 1))
                                .count() as u32,
                        )
                    } else {
                        None
                    };
                    effects.sort();
                    let gene_effect = if effects.is_empty() {
                        None
                    } else {
                        // Use median across lineage cell lines (resistant to single-line outliers)
                        Some(effects[effects.len() / 2])
                    };
                    Some(DepMapLineageDependency {
                        lineage,
                        gene_effect,
                        dependent_cell_lines: dep_count,
                        total_cell_lines: total,
                    })
                })
                .collect();
            rows.sort_by(|a, b| a.gene_effect.cmp(&b.gene_effect));
            rows.truncate(16);
            rows
        })
        .unwrap_or_default();

    let interactions: Vec<TargetInteractionEdge> = obj
        .get("interactions")
        .and_then(|v| v.get("rows"))
        .and_then(Value::as_array)
        .map(|arr| {
            let mut out = Vec::new();
            for row in arr {
                let Some(tb) = row.get("targetB") else {
                    continue;
                };
                let Some(target_b_ensembl_id) = tb
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let target_b_symbol = tb
                    .get("approvedSymbol")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(target_b_ensembl_id)
                    .to_ascii_uppercase();
                let source_database = row
                    .get("sourceDatabase")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let score = json_to_decimal(row.get("score"));
                out.push(TargetInteractionEdge {
                    target_b_ensembl_id: target_b_ensembl_id.to_string(),
                    target_b_symbol,
                    source_database,
                    score,
                    interaction_type: None,
                });
            }
            out.truncate(25);
            out
        })
        .unwrap_or_default();

    let known_drugs: Vec<TargetKnownDrugRef> = obj
        .get("knownDrugs")
        .and_then(|v| v.get("rows"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|row| {
                    let drug = row.get("drug")?;
                    let drug_id = drug
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())?
                        .to_string();
                    let drug_name = drug
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&drug_id)
                        .to_string();
                    let phase = row
                        .get("phase")
                        .and_then(|p| p.as_u64().or_else(|| p.as_f64().map(|f| f as u64)))
                        .and_then(|p| u8::try_from(p).ok());
                    let status = row
                        .get("status")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let drug_type = row
                        .get("drugType")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let mechanism_of_action = row
                        .get("mechanismOfAction")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let disease_name = row
                        .pointer("/disease/name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    Some(TargetKnownDrugRef {
                        drug_id,
                        drug_name,
                        drug_type,
                        phase,
                        status,
                        disease_name,
                        mechanism_of_action,
                    })
                })
                .take(50)
                .collect()
        })
        .unwrap_or_default();

    Ok(TargetBiologyProfile {
        ensembl_id,
        approved_symbol,
        approved_name,
        biotype,
        uniprot_id,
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

fn json_to_decimal(val: Option<&Value>) -> Option<Decimal> {
    let f = val?.as_f64()?;
    if !f.is_finite() {
        return None;
    }
    Decimal::from_f64(f).map(|d| d.round_dp(4))
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;

    use super::*;

    #[test]
    fn parses_open_targets_search_and_profile_offline() {
        let search_json = json!({
            "data": {
                "search": {
                    "hits": [
                        {
                            "id": "ENSG00000133703",
                            "entity": "target",
                            "name": "KRAS",
                            "description": "KRas proto-oncogene, GTPase"
                        },
                        {
                            "id": "EFO_0003060",
                            "entity": "disease",
                            "name": "NSCLC"
                        }
                    ]
                }
            }
        });
        let hits = parse_search_response(&search_json).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].ensembl_id, "ENSG00000133703");
        assert_eq!(hits[0].approved_symbol, "KRAS");

        let profile_json = json!({
            "data": {
                "target": {
                    "id": "ENSG00000133703",
                    "approvedSymbol": "KRAS",
                    "approvedName": "KRAS proto-oncogene, GTPase",
                    "biotype": "protein_coding",
                    "proteinIds": [
                        {"id": "A0A8I5KQ21", "source": "uniprot_trembl"},
                        {"id": "P01116", "source": "uniprot_swissprot"}
                    ],
                    "functionDescriptions": ["Ras GTPase involved in MAPK signaling."],
                    "pathways": [
                        {"pathwayId": "R-HSA-5673001", "pathway": "RAF/MAP kinase cascade", "topLevelTerm": "Signal Transduction"}
                    ],
                    "tractability": [
                        {"modality": "SM", "label": "Approved Drug", "value": true},
                        {"modality": "AB", "label": "Approved Drug", "value": false}
                    ],
                    "safetyLiabilities": [
                        {
                            "event": "hepatotoxicity",
                            "eventId": "EFO_0001",
                            "datasource": "ToxCast",
                            "effects": [{"direction": "Inhibition", "dosing": "Chronic"}],
                            "biosamples": [{"tissueLabel": "liver"}]
                        }
                    ],
                    "baselineExpression": {
                        "count": 2,
                        "rows": [
                            {
                                "datatypeId": "bulk rna-seq",
                                "datasourceId": "gtex",
                                "unit": "TPM",
                                "median": 12.3456,
                                "max": 20.0,
                                "specificity_score": 0.1,
                                "tissueBiosample": {"biosampleId": "UBERON_1", "biosampleName": "lung"}
                            },
                            {
                                "datatypeId": "mass-spectrometry proteomics",
                                "datasourceId": "PRIDE",
                                "unit": "PPB",
                                "median": 55000.0,
                                "tissueBiosampleFromSource": "Pituitary"
                            }
                        ]
                    },
                    "associatedDiseases": {
                        "count": 1,
                        "rows": [
                            {
                                "score": 0.85,
                                "disease": {"id": "EFO_0003060", "name": "non-small cell lung carcinoma"},
                                "datatypeScores": [
                                    {"id": "somatic_mutation", "score": 0.91},
                                    {"id": "known_drug", "score": 0.88}
                                ]
                            }
                        ]
                    }
                }
            }
        });

        let profile =
            parse_target_profile_response(&profile_json, "ENSG00000133703", Utc::now()).unwrap();
        assert_eq!(profile.uniprot_id.as_deref(), Some("P01116"));
        assert_eq!(profile.baseline_expressions.len(), 1);
        assert_eq!(profile.baseline_expressions[0].tissue_name, "lung");
        assert_eq!(profile.baseline_expressions[0].median, Some(dec!(12.3456)));
        assert_eq!(
            profile.associated_diseases[0].somatic_mutation,
            Some(dec!(0.91))
        );
        assert_eq!(profile.safety_liabilities[0].tissues, vec!["liver"]);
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
                    "subcellularLocations": [
                        {"location": "Nucleoplasm", "source": "HPA_main"},
                        {"location": "Nucleolus", "source": "HPA_main"}
                    ],
                    "geneticConstraint": [
                        {"constraintType": "syn", "score": 0.1, "oe": 1.0, "oeUpper": 1.1},
                        {"constraintType": "lof", "score": 0.992, "oe": 0.14, "oeUpper": 0.24}
                    ],
                    "depMapEssentiality": [
                        {
                            "tissueName": "Bowel",
                            "screens": [
                                {"geneEffect": -1.10},
                                {"geneEffect": -0.82},
                                {"geneEffect": -0.20}
                            ]
                        }
                    ],
                    "interactions": {
                        "rows": [
                            {
                                "sourceDatabase": "signor",
                                "score": 0.85,
                                "targetB": {"id": "ENSG00000141510", "approvedSymbol": "TP53"}
                            }
                        ]
                    },
                    "knownDrugs": {
                        "rows": [
                            {
                                "phase": 2,
                                "status": "Recruiting",
                                "drugType": "Small molecule",
                                "mechanismOfAction": "WRN inhibitor",
                                "drug": {"id": "CHEMBL123", "name": "HRO761"},
                                "disease": {"name": "colorectal cancer"}
                            }
                        ]
                    },
                    "associatedDiseases": {"count": 0, "rows": []}
                }
            }
        });

        let prof = parse_target_profile_response(&payload, "ENSG00000165392", Utc::now()).unwrap();
        assert_eq!(prof.subcellular_locations, vec!["Nucleolus", "Nucleoplasm"]);
        let gc = prof.genetic_constraint.expect("genetic constraint parsed");
        assert_eq!(gc.loeuf, Some(dec!(0.24)));
        assert_eq!(gc.pli, Some(dec!(0.992)));
        assert_eq!(prof.depmap_essentiality.len(), 1);
        assert_eq!(prof.depmap_essentiality[0].gene_effect, Some(dec!(-0.82)));
        assert_eq!(prof.depmap_essentiality[0].dependent_cell_lines, Some(2));
        assert_eq!(prof.interactions.len(), 1);
        assert_eq!(prof.interactions[0].target_b_symbol, "TP53");
        assert_eq!(prof.known_drugs.len(), 1);
        assert_eq!(prof.known_drugs[0].drug_name, "HRO761");
    }

    #[tokio::test]
    #[ignore = "live network test against api.platform.opentargets.org"]
    async fn live_open_targets_kras_lookup() {
        let provider = OpenTargetsProvider::new();
        let hits = provider.search_targets("KRAS", 5).await.unwrap();
        assert!(hits.iter().any(|h| h.approved_symbol == "KRAS"));
        let profile = provider
            .fetch_target_profile("ENSG00000133703")
            .await
            .unwrap();
        assert_eq!(profile.approved_symbol, "KRAS");
        assert_eq!(profile.uniprot_id.as_deref(), Some("P01116"));
        assert!(!profile.associated_diseases.is_empty());
        assert!(!profile.tractability.is_empty());
    }
}
