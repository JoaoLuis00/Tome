//! Zero-key Reactome Content Service REST API client.

use std::collections::BTreeSet;

use rust_decimal::prelude::FromPrimitive;
use rust_decimal::{Decimal, dec};
use serde_json::Value;

use super::http::{
    ThrottledClient, fetch_err, is_safe_path_segment, json_str, non_empty_str, strip_inline_html,
    url_with_params,
};
use crate::domain::modality_fit::{PathwayEdgeKind, PathwayInteractionEdge};
use crate::research_data::{BoxFuture, PathwayInteractionProvider, ResearchDataError};

const REACTOME_BASE_URL: &str = "https://reactome.org/ContentService";
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; Reactome Content Service Client)";
const MAX_PATHWAYS_PER_QUERY: usize = 3;

pub struct ReactomePathwayProvider {
    http: ThrottledClient,
    base_url: String,
}

impl Default for ReactomePathwayProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ReactomePathwayProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("reactome", USER_AGENT, 20, 250),
            base_url: REACTOME_BASE_URL.to_string(),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }

    async fn fetch_for_gene(
        &self,
        gene_symbol: &str,
        limit: usize,
    ) -> Result<Vec<PathwayInteractionEdge>, ResearchDataError> {
        let symbol = gene_symbol.trim().to_ascii_uppercase();
        if symbol.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        if !is_safe_path_segment(&symbol) {
            return Err(fetch_err("reactome", "invalid gene symbol"));
        }

        let search_url = url_with_params(
            "reactome",
            &format!("{}/search/query", self.base_url),
            &[
                ("query", symbol.as_str()),
                ("species", "Homo sapiens"),
                ("types", "Pathway"),
                ("cluster", "true"),
            ],
        )?;
        let pathways = match self.http.get_json_404_err(&search_url).await {
            Ok(json) => parse_reactome_pathway_search(&json, MAX_PATHWAYS_PER_QUERY),
            Err(ResearchDataError::NotFound { .. }) => Vec::new(),
            Err(err) => return Err(err),
        };

        let mut edges = Vec::new();
        for (st_id, name) in pathways {
            if is_safe_path_segment(&st_id)
                && let Ok(part_json) = self
                    .http
                    .get_json_404_err(&format!(
                        "{}/data/participants/{st_id}/referenceEntities",
                        self.base_url
                    ))
                    .await
            {
                edges.extend(parse_reactome_participants(
                    &part_json, &symbol, &st_id, &name,
                ));
            }
        }
        if let Ok(inter_json) = self
            .http
            .get_json_404_err(&format!(
                "{}/interactors/static/molecule/{symbol}/details",
                self.base_url
            ))
            .await
        {
            edges.extend(parse_reactome_interactors(&inter_json, &symbol));
        }
        Ok(dedup_and_truncate_edges(edges, limit))
    }
}

impl PathwayInteractionProvider for ReactomePathwayProvider {
    fn provider_key(&self) -> &'static str {
        "reactome"
    }

    fn fetch_pathway_interactions<'a>(
        &'a self,
        gene_symbol: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<PathwayInteractionEdge>, ResearchDataError>> {
        let symbol = gene_symbol.trim().to_ascii_uppercase();
        Box::pin(async move { self.fetch_for_gene(&symbol, limit).await })
    }
}

#[must_use]
pub fn parse_reactome_pathway_search(json: &Value, max_pathways: usize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let Some(groups) = json.get("results").and_then(Value::as_array) else {
        return out;
    };
    for entry in groups
        .iter()
        .filter_map(|g| g.get("entries").and_then(Value::as_array))
        .flatten()
    {
        let Some(st_id) = json_str(entry, "stId").filter(|id| id.starts_with("R-HSA-")) else {
            continue;
        };
        if seen.insert(st_id.clone()) {
            let name = strip_inline_html(&json_str(entry, "name").unwrap_or_else(|| st_id.clone()));
            out.push((st_id, name));
            if out.len() >= max_pathways {
                break;
            }
        }
    }
    out
}

fn infer_edge_kind_from_pathway(pathway_name: &str) -> PathwayEdgeKind {
    let lower = pathway_name.to_ascii_lowercase();
    if lower.contains("negative regulation") || lower.contains("feedback") {
        PathwayEdgeKind::FeedbackLoop
    } else if lower.contains("inhibition") || lower.contains("downregulation") {
        PathwayEdgeKind::Inhibits
    } else if ["signaling", "cascade", "activation", "pathway"]
        .iter()
        .any(|k| lower.contains(k))
    {
        PathwayEdgeKind::Activates
    } else {
        PathwayEdgeKind::ComplexMember
    }
}

#[must_use]
pub fn parse_reactome_participants(
    json: &Value,
    target_symbol: &str,
    pathway_id: &str,
    pathway_name: &str,
) -> Vec<PathwayInteractionEdge> {
    let target = target_symbol.trim().to_ascii_uppercase();
    let Some(items) = json.as_array().filter(|_| !target.is_empty()) else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let edge_kind = infer_edge_kind_from_pathway(pathway_name);
    let mut edges = Vec::new();

    for item in items {
        if let Some(sym) = item
            .get("geneName")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter().find_map(|g| {
                    non_empty_str(Some(g))
                        .map(|s| s.to_ascii_uppercase())
                        .filter(|u| is_plausible_gene_symbol(u))
                })
            })
            && sym != target
            && seen.insert(sym.clone())
        {
            edges.push(PathwayInteractionEdge {
                source_symbol: target.clone(),
                target_symbol: sym,
                edge_kind,
                pathway_id: pathway_id.trim().to_string(),
                pathway_name: pathway_name.trim().to_string(),
                confidence: Some(dec!(0.75)),
                source_database: "reactome".into(),
            });
        }
    }
    edges
}

#[must_use]
pub fn parse_reactome_interactors(
    json: &Value,
    target_symbol: &str,
) -> Vec<PathwayInteractionEdge> {
    let target = target_symbol.trim().to_ascii_uppercase();
    let Some(entities) = json
        .get("entities")
        .and_then(Value::as_array)
        .filter(|_| !target.is_empty())
    else {
        return Vec::new();
    };
    entities
        .iter()
        .filter_map(|e| e.get("interactors").and_then(Value::as_array))
        .flatten()
        .filter_map(|inter| {
            let alias = json_str(inter, "alias")
                .or_else(|| json_str(inter, "acc"))?
                .to_ascii_uppercase();
            (alias != target && is_plausible_gene_symbol(&alias)).then(|| PathwayInteractionEdge {
                source_symbol: target.clone(),
                target_symbol: alias,
                edge_kind: PathwayEdgeKind::CompensatesParallel,
                pathway_id: "reactome_intact".into(),
                pathway_name: "Reactome IntAct Molecular Interaction".into(),
                confidence: inter
                    .get("score")
                    .and_then(Value::as_f64)
                    .and_then(Decimal::from_f64)
                    .map(|d| d.round_dp(3).clamp(dec!(0.10), dec!(1.00)))
                    .or(Some(dec!(0.65))),
                source_database: "reactome_intact".into(),
            })
        })
        .collect()
}

fn dedup_and_truncate_edges(
    edges: Vec<PathwayInteractionEdge>,
    limit: usize,
) -> Vec<PathwayInteractionEdge> {
    let mut seen = BTreeSet::new();
    edges
        .into_iter()
        .filter(|e| {
            seen.insert((
                e.source_symbol.clone(),
                e.target_symbol.clone(),
                e.edge_kind,
                e.pathway_id.clone(),
            ))
        })
        .take(limit)
        .collect()
}

fn is_plausible_gene_symbol(sym: &str) -> bool {
    !sym.is_empty()
        && sym.len() <= 16
        && sym
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && sym.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parse_reactome_pathway_search_extracts_human_pathways_and_strips_highlighting() {
        let fixture = json!({
            "results": [{
                "typeName": "Pathway",
                "entries": [
                    { "stId": "R-HSA-177929", "name": "Signaling by <span class=\"highlighting\">EGFR</span>" },
                    { "stId": "R-HSA-5673001", "name": "RAF/MAP kinase cascade" },
                    { "stId": "R-MMU-177929", "name": "Non-human mouse pathway should be ignored" },
                    { "stId": "R-HSA-177929", "name": "Duplicate should be deduplicated" }
                ]
            }]
        });
        assert_eq!(
            parse_reactome_pathway_search(&fixture, 5),
            vec![
                ("R-HSA-177929".into(), "Signaling by EGFR".into()),
                ("R-HSA-5673001".into(), "RAF/MAP kinase cascade".into())
            ]
        );
    }

    #[test]
    fn parse_reactome_participants_builds_directed_edges_without_self_loops() {
        let fixture = json!([
            { "dbId": 68144, "schemaClass": "ReferenceGeneProduct", "geneName": ["EGFR", "ERBB1"] },
            { "dbId": 68145, "schemaClass": "ReferenceGeneProduct", "geneName": ["KRAS"] },
            { "dbId": 68146, "schemaClass": "ReferenceGeneProduct", "geneName": ["PIK3CA"] },
            { "dbId": 99999, "schemaClass": "ReferenceMolecule", "name": ["ATP"] }
        ]);
        let edges =
            parse_reactome_participants(&fixture, "EGFR", "R-HSA-177929", "Signaling by EGFR");
        assert_eq!(edges.len(), 2);
        assert_eq!(
            (
                edges[0].source_symbol.as_str(),
                edges[0].target_symbol.as_str(),
                edges[0].edge_kind
            ),
            ("EGFR", "KRAS", PathwayEdgeKind::Activates)
        );
        assert_eq!(
            (
                edges[1].target_symbol.as_str(),
                edges[1].source_database.as_str()
            ),
            ("PIK3CA", "reactome")
        );
    }

    #[test]
    fn parse_reactome_participants_detects_negative_feedback_pathway() {
        let edges = parse_reactome_participants(
            &json!([{ "geneName": ["EGFR"] }, { "geneName": ["DUSP6"] }]),
            "EGFR",
            "R-HSA-5675221",
            "Negative regulation of MAPK pathway",
        );
        assert_eq!(edges.len(), 1);
        assert_eq!(
            (edges[0].edge_kind, edges[0].target_symbol.as_str()),
            (PathwayEdgeKind::FeedbackLoop, "DUSP6")
        );
    }

    #[test]
    fn parse_reactome_interactors_extracts_scored_parallel_partners() {
        let fixture = json!({
            "resource": "STATIC",
            "entities": [{
                "acc": "P00533",
                "interactors": [
                    { "acc": "P04626", "alias": "ERBB2", "score": 0.912 },
                    { "acc": "P21860", "alias": "ERBB3", "score": 0.875 },
                    { "acc": "P00533", "alias": "EGFR", "score": 0.999 }
                ]
            }]
        });
        let edges = parse_reactome_interactors(&fixture, "EGFR");
        assert_eq!(edges.len(), 2);
        assert_eq!(
            (
                edges[0].target_symbol.as_str(),
                edges[0].confidence,
                edges[0].edge_kind
            ),
            (
                "ERBB2",
                Some(dec!(0.912)),
                PathwayEdgeKind::CompensatesParallel
            )
        );
        assert_eq!(
            (edges[1].target_symbol.as_str(), edges[1].confidence),
            ("ERBB3", Some(dec!(0.875)))
        );
    }
}
