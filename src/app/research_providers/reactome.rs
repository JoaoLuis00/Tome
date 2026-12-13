//! Zero-key Reactome Content Service REST API client
//! (`https://reactome.org/ContentService`) implementing
//! [`PathwayInteractionProvider`].
//!
//! Fetches human signaling pathways and molecular interactors for an HGNC gene
//! symbol and normalizes them into directed [`PathwayInteractionEdge`] records
//! for [`crate::engine::modality_fit::stress_test_escape_pathways`].

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use reqwest::Client;
use rust_decimal::Decimal;
use rust_decimal::dec;
use rust_decimal::prelude::FromPrimitive;
use serde_json::Value;
use tokio::sync::Mutex;
use url::Url;

use crate::domain::modality_fit::{PathwayEdgeKind, PathwayInteractionEdge};
use crate::research_data::{BoxFuture, PathwayInteractionProvider, ResearchDataError};

const REACTOME_BASE_URL: &str = "https://reactome.org/ContentService";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(250);
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; Reactome Content Service Client)";
const MAX_PATHWAYS_PER_QUERY: usize = 3;

/// Rate-limited Reactome Content Service client implementing
/// [`PathwayInteractionProvider`].
pub struct ReactomePathwayProvider {
    client: Client,
    base_url: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for ReactomePathwayProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ReactomePathwayProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build reqwest client for Reactome");
        Self {
            client,
            base_url: REACTOME_BASE_URL.to_string(),
            last_request: Mutex::new(None),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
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

    async fn get_json(&self, url: &str) -> Result<Value, ResearchDataError> {
        self.throttle().await;
        let resp = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "reactome".into(),
                reason: e.to_string(),
            })?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(ResearchDataError::NotFound {
                provider: "reactome".into(),
                resource: url.to_string(),
            });
        }
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ResearchDataError::ProviderUnavailable(
                "reactome rate limited (HTTP 429)".into(),
            ));
        }
        if !resp.status().is_success() {
            return Err(ResearchDataError::FetchFailed {
                provider: "reactome".into(),
                reason: format!("HTTP {}", resp.status()),
            });
        }
        resp.json::<Value>()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "reactome".into(),
                reason: format!("invalid JSON: {e}"),
            })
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
            return Err(ResearchDataError::FetchFailed {
                provider: "reactome".into(),
                reason: "invalid gene symbol".into(),
            });
        }

        let search_url = Url::parse_with_params(
            &format!("{}/search/query", self.base_url),
            &[
                ("query", symbol.as_str()),
                ("species", "Homo sapiens"),
                ("types", "Pathway"),
                ("cluster", "true"),
            ],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "reactome".into(),
            reason: format!("invalid search URL: {e}"),
        })?;
        let pathways = match self.get_json(search_url.as_str()).await {
            Ok(json) => parse_reactome_pathway_search(&json, MAX_PATHWAYS_PER_QUERY),
            Err(ResearchDataError::NotFound { .. }) => Vec::new(),
            Err(err) => return Err(err),
        };

        let mut edges: Vec<PathwayInteractionEdge> = Vec::new();
        for (st_id, name) in pathways {
            if !is_safe_path_segment(&st_id) {
                continue;
            }
            let part_url = format!(
                "{}/data/participants/{}/referenceEntities",
                self.base_url, st_id
            );
            if let Ok(part_json) = self.get_json(&part_url).await {
                edges.extend(parse_reactome_participants(
                    &part_json, &symbol, &st_id, &name,
                ));
            }
        }

        // Supplement with Reactome IntAct static molecular interactors when available
        let interactors_url = format!(
            "{}/interactors/static/molecule/{}/details",
            self.base_url, symbol
        );
        if let Ok(inter_json) = self.get_json(&interactors_url).await {
            edges.extend(parse_reactome_interactors(&inter_json, &symbol));
        }

        Ok(dedup_and_truncate_edges(edges, limit))
    }
}

fn is_safe_path_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.contains('/')
        && !segment.contains('\\')
        && !segment.contains("..")
        && !segment.contains('?')
        && !segment.contains('#')
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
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

// ---------------------------------------------------------------------------
// Pure Offline JSON Parsers (Reactome Content Service)
// ---------------------------------------------------------------------------

/// Extract `(stId, pathway_name)` pairs from Reactome `/search/query` JSON.
#[must_use]
pub fn parse_reactome_pathway_search(json: &Value, max_pathways: usize) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    let Some(groups) = json.get("results").and_then(Value::as_array) else {
        return out;
    };

    for group in groups {
        let Some(entries) = group.get("entries").and_then(Value::as_array) else {
            continue;
        };
        for entry in entries {
            let st_id = entry
                .get("stId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if st_id.is_empty() || !st_id.starts_with("R-HSA-") {
                continue;
            }
            let raw_name = entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(st_id)
                .trim();
            let clean_name = strip_html_tags(raw_name);
            if seen.insert(st_id.to_string()) {
                out.push((st_id.to_string(), clean_name));
                if out.len() >= max_pathways {
                    return out;
                }
            }
        }
    }

    out
}

/// Infer directed [`PathwayEdgeKind`] from a Reactome pathway name / signaling context.
fn infer_edge_kind_from_pathway(pathway_name: &str) -> PathwayEdgeKind {
    let lower = pathway_name.to_ascii_lowercase();
    if lower.contains("negative regulation") || lower.contains("feedback") {
        PathwayEdgeKind::FeedbackLoop
    } else if lower.contains("inhibition") || lower.contains("downregulation") {
        PathwayEdgeKind::Inhibits
    } else if lower.contains("signaling")
        || lower.contains("cascade")
        || lower.contains("activation")
        || lower.contains("pathway")
    {
        PathwayEdgeKind::Activates
    } else {
        PathwayEdgeKind::ComplexMember
    }
}

/// Parse Reactome `/data/participants/{stId}/referenceEntities` JSON into directed
/// [`PathwayInteractionEdge`] records anchored around `target_symbol`.
#[must_use]
pub fn parse_reactome_participants(
    json: &Value,
    target_symbol: &str,
    pathway_id: &str,
    pathway_name: &str,
) -> Vec<PathwayInteractionEdge> {
    let target = target_symbol.trim().to_ascii_uppercase();
    if target.is_empty() {
        return Vec::new();
    }
    let Some(items) = json.as_array() else {
        return Vec::new();
    };

    let mut symbols: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for item in items {
        // Reactome ReferenceGeneProduct entries expose `geneName: ["EGFR", ...]`
        if let Some(genes) = item.get("geneName").and_then(Value::as_array) {
            for g in genes {
                if let Some(sym) = g.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let upper = sym.to_ascii_uppercase();
                    if is_plausible_gene_symbol(&upper) && seen.insert(upper.clone()) {
                        symbols.push(upper);
                        break;
                    }
                }
            }
        }
    }

    let edge_kind = infer_edge_kind_from_pathway(pathway_name);
    let mut edges = Vec::new();

    for partner in symbols {
        if partner == target {
            continue;
        }
        edges.push(PathwayInteractionEdge {
            source_symbol: target.clone(),
            target_symbol: partner,
            edge_kind,
            pathway_id: pathway_id.trim().to_string(),
            pathway_name: pathway_name.trim().to_string(),
            confidence: Some(dec!(0.75)),
            source_database: "reactome".into(),
        });
    }

    edges
}

/// Parse Reactome `/interactors/static/molecule/{symbol}/details` JSON into
/// [`PathwayInteractionEdge`] records with IntAct confidence scores.
#[must_use]
pub fn parse_reactome_interactors(
    json: &Value,
    target_symbol: &str,
) -> Vec<PathwayInteractionEdge> {
    let target = target_symbol.trim().to_ascii_uppercase();
    if target.is_empty() {
        return Vec::new();
    }
    let Some(entities) = json.get("entities").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut edges = Vec::new();
    for entity in entities {
        let Some(interactors) = entity.get("interactors").and_then(Value::as_array) else {
            continue;
        };
        for inter in interactors {
            let alias = inter
                .get("alias")
                .or_else(|| inter.get("acc"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase();
            if alias.is_empty() || alias == target || !is_plausible_gene_symbol(&alias) {
                continue;
            }
            let score = inter
                .get("score")
                .and_then(Value::as_f64)
                .and_then(Decimal::from_f64)
                .map(|d| d.round_dp(3).clamp(dec!(0.10), dec!(1.00)));

            edges.push(PathwayInteractionEdge {
                source_symbol: target.clone(),
                target_symbol: alias,
                edge_kind: PathwayEdgeKind::CompensatesParallel,
                pathway_id: "reactome_intact".into(),
                pathway_name: "Reactome IntAct Molecular Interaction".into(),
                confidence: score.or(Some(dec!(0.65))),
                source_database: "reactome_intact".into(),
            });
        }
    }

    edges
}

fn dedup_and_truncate_edges(
    edges: Vec<PathwayInteractionEdge>,
    limit: usize,
) -> Vec<PathwayInteractionEdge> {
    let mut seen: BTreeSet<(String, String, PathwayEdgeKind, String)> = BTreeSet::new();
    let mut out = Vec::new();
    for edge in edges {
        let key = (
            edge.source_symbol.clone(),
            edge.target_symbol.clone(),
            edge.edge_kind,
            edge.pathway_id.clone(),
        );
        if seen.insert(key) {
            out.push(edge);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn is_plausible_gene_symbol(sym: &str) -> bool {
    !sym.is_empty()
        && sym.len() <= 16
        && sym
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && sym.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}

// ---------------------------------------------------------------------------
// Offline JSON Fixture Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parse_reactome_pathway_search_extracts_human_pathways_and_strips_highlighting() {
        let fixture = json!({
            "results": [
                {
                    "typeName": "Pathway",
                    "entries": [
                        {
                            "stId": "R-HSA-177929",
                            "name": "Signaling by <span class=\"highlighting\">EGFR</span>"
                        },
                        {
                            "stId": "R-HSA-5673001",
                            "name": "RAF/MAP kinase cascade"
                        },
                        {
                            "stId": "R-MMU-177929",
                            "name": "Non-human mouse pathway should be ignored"
                        },
                        {
                            "stId": "R-HSA-177929",
                            "name": "Duplicate should be deduplicated"
                        }
                    ]
                }
            ]
        });

        let pathways = parse_reactome_pathway_search(&fixture, 5);
        assert_eq!(
            pathways,
            vec![
                ("R-HSA-177929".to_string(), "Signaling by EGFR".to_string()),
                (
                    "R-HSA-5673001".to_string(),
                    "RAF/MAP kinase cascade".to_string()
                ),
            ]
        );
    }

    #[test]
    fn parse_reactome_participants_builds_directed_edges_without_self_loops() {
        let fixture = json!([
            {
                "dbId": 68144,
                "schemaClass": "ReferenceGeneProduct",
                "geneName": ["EGFR", "ERBB1"]
            },
            {
                "dbId": 68145,
                "schemaClass": "ReferenceGeneProduct",
                "geneName": ["KRAS"]
            },
            {
                "dbId": 68146,
                "schemaClass": "ReferenceGeneProduct",
                "geneName": ["PIK3CA"]
            },
            {
                "dbId": 99999,
                "schemaClass": "ReferenceMolecule",
                "name": ["ATP"]
            }
        ]);

        let edges =
            parse_reactome_participants(&fixture, "EGFR", "R-HSA-177929", "Signaling by EGFR");
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[0].source_symbol, "EGFR");
        assert_eq!(edges[0].target_symbol, "KRAS");
        assert_eq!(edges[0].edge_kind, PathwayEdgeKind::Activates);
        assert_eq!(edges[1].target_symbol, "PIK3CA");
        assert_eq!(edges[1].source_database, "reactome");
    }

    #[test]
    fn parse_reactome_participants_detects_negative_feedback_pathway() {
        let fixture = json!([
            { "geneName": ["EGFR"] },
            { "geneName": ["DUSP6"] }
        ]);

        let edges = parse_reactome_participants(
            &fixture,
            "EGFR",
            "R-HSA-5675221",
            "Negative regulation of MAPK pathway",
        );
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].edge_kind, PathwayEdgeKind::FeedbackLoop);
        assert_eq!(edges[0].target_symbol, "DUSP6");
    }

    #[test]
    fn parse_reactome_interactors_extracts_scored_parallel_partners() {
        let fixture = json!({
            "resource": "STATIC",
            "entities": [
                {
                    "acc": "P00533",
                    "interactors": [
                        { "acc": "P04626", "alias": "ERBB2", "score": 0.912 },
                        { "acc": "P21860", "alias": "ERBB3", "score": 0.875 },
                        { "acc": "P00533", "alias": "EGFR", "score": 0.999 }
                    ]
                }
            ]
        });

        let edges = parse_reactome_interactors(&fixture, "EGFR");
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[0].target_symbol, "ERBB2");
        assert_eq!(edges[0].confidence, Some(dec!(0.912)));
        assert_eq!(edges[0].edge_kind, PathwayEdgeKind::CompensatesParallel);
        assert_eq!(edges[1].target_symbol, "ERBB3");
        assert_eq!(edges[1].confidence, Some(dec!(0.875)));
    }
}
