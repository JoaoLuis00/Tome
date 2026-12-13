//! Zero-key public normal-tissue gene expression client for GTEx Portal API v2
//! (`https://gtexportal.org/api/v2`) and Human Protein Atlas JSON
//! (`https://www.proteinatlas.org/api/search_download.php`).
//!
//! Feeds [`crate::engine::safety_forensics::deconvolve_ae_organ_origin`] so
//! Tome can separate on-target class toxicity ceilings from off-target chemical
//! liabilities without any API key.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use reqwest::Client;
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;
use serde_json::Value;
use tokio::sync::Mutex;
use url::Url;

use crate::domain::safety_forensics::{ExpressionLevel, NormalTissueExpression};
use crate::engine::safety_forensics::normalize_tissue_to_organ;
use crate::research_data::{BoxFuture, ResearchDataError, TissueExpressionProvider};

const GTEX_BASE_URL: &str = "https://gtexportal.org/api/v2";
const HPA_BASE_URL: &str = "https://www.proteinatlas.org";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(250);
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; GTEx/HPA Expression Client)";

/// Rate-limited GTEx v2 + Human Protein Atlas JSON client implementing
/// [`TissueExpressionProvider`].
pub struct GtexHpaProvider {
    client: Client,
    gtex_base_url: String,
    hpa_base_url: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for GtexHpaProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GtexHpaProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build reqwest client for GTEx/HPA");
        Self {
            client,
            gtex_base_url: GTEX_BASE_URL.to_string(),
            hpa_base_url: HPA_BASE_URL.to_string(),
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

    async fn get_json(&self, provider: &str, url: &str) -> Result<Value, ResearchDataError> {
        self.throttle().await;
        let resp = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: provider.into(),
                reason: e.to_string(),
            })?;
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ResearchDataError::ProviderUnavailable(format!(
                "{provider} rate limited (HTTP 429)"
            )));
        }
        if !resp.status().is_success() {
            return Err(ResearchDataError::FetchFailed {
                provider: provider.into(),
                reason: format!("HTTP {}", resp.status()),
            });
        }
        resp.json::<Value>()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: provider.into(),
                reason: format!("invalid JSON: {e}"),
            })
    }

    async fn fetch_gtex_expression(
        &self,
        gene_symbol: &str,
    ) -> Result<Vec<NormalTissueExpression>, ResearchDataError> {
        let lookup_url = Url::parse_with_params(
            &format!("{}/reference/gene", self.gtex_base_url),
            &[("geneId", gene_symbol), ("genomeBuild", "GRCh38/hg38")],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "gtex_v2".into(),
            reason: format!("invalid URL: {e}"),
        })?;
        let lookup_json = self.get_json("gtex_v2", lookup_url.as_str()).await?;
        let Some(gencode_id) = parse_gtex_gene_lookup(&lookup_json, gene_symbol) else {
            return Ok(Vec::new());
        };

        let expr_url = Url::parse_with_params(
            &format!("{}/expression/medianGeneExpression", self.gtex_base_url),
            &[("gencodeId", gencode_id.as_str()), ("datasetId", "gtex_v8")],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "gtex_v2".into(),
            reason: format!("invalid URL: {e}"),
        })?;
        let expr_json = self.get_json("gtex_v2", expr_url.as_str()).await?;
        Ok(parse_gtex_median_expression(&expr_json, gene_symbol))
    }

    async fn fetch_hpa_expression(
        &self,
        gene_symbol: &str,
    ) -> Result<Vec<NormalTissueExpression>, ResearchDataError> {
        let url = Url::parse_with_params(
            &format!("{}/api/search_download.php", self.hpa_base_url),
            &[
                ("search", gene_symbol),
                ("format", "json"),
                ("columns", "g,eg,rnatsm,t_RNA_tissue_specificity"),
                ("compress", "no"),
            ],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "hpa".into(),
            reason: format!("invalid URL: {e}"),
        })?;
        let json = self.get_json("hpa", url.as_str()).await?;
        Ok(parse_hpa_search_json(&json, gene_symbol))
    }
}

impl TissueExpressionProvider for GtexHpaProvider {
    fn provider_key(&self) -> &'static str {
        "gtex_hpa"
    }

    fn fetch_normal_expression<'a>(
        &'a self,
        gene_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Vec<NormalTissueExpression>, ResearchDataError>> {
        let symbol = gene_symbol.trim().to_ascii_uppercase();
        Box::pin(async move {
            if symbol.is_empty() {
                return Ok(Vec::new());
            }

            let gtex_res = self.fetch_gtex_expression(&symbol).await;
            let hpa_res = self.fetch_hpa_expression(&symbol).await;

            match (gtex_res, hpa_res) {
                (Ok(gtex), Ok(hpa)) => Ok(merge_expression_profiles(gtex, hpa)),
                (Ok(gtex), Err(_)) => Ok(gtex),
                (Err(_), Ok(hpa)) => Ok(hpa),
                (Err(gtex_err), Err(_)) => Err(gtex_err),
            }
        })
    }
}

/// Extract the versioned `gencodeId` (e.g. `ENSG00000141736.13`) from a GTEx v2
/// `/reference/gene` response payload, preferring exact `geneSymbol` matches.
#[must_use]
pub fn parse_gtex_gene_lookup(json: &Value, expected_symbol: &str) -> Option<String> {
    let items = json.get("data")?.as_array()?;
    let target = expected_symbol.trim().to_ascii_uppercase();

    let exact = items.iter().find(|row| {
        row.get("geneSymbol")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case(&target))
    });
    let chosen = exact.or_else(|| items.first())?;
    chosen
        .get("gencodeId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Parse a GTEx v2 `/expression/medianGeneExpression` JSON response into
/// normalized [`NormalTissueExpression`] entries sorted by descending TPM.
#[must_use]
pub fn parse_gtex_median_expression(
    json: &Value,
    gene_symbol: &str,
) -> Vec<NormalTissueExpression> {
    let Some(items) = json.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let symbol = gene_symbol.trim().to_ascii_uppercase();
    let mut out = Vec::new();
    for row in items {
        let raw_tissue = row
            .get("tissueSiteDetailId")
            .or_else(|| row.get("tissueSiteDetail"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if raw_tissue.is_empty() {
            continue;
        }
        let median_tpm = row
            .get("median")
            .and_then(value_to_decimal)
            .map(|d| d.round_dp(2));
        let tissue_name = raw_tissue.replace('_', " ");
        let organ = normalize_tissue_to_organ(&tissue_name);
        out.push(NormalTissueExpression {
            gene_symbol: symbol.clone(),
            organ,
            tissue_name,
            rna_tpm: median_tpm,
            protein_level: None,
            source: "gtex_v2".into(),
        });
    }
    out.sort_by(|a, b| {
        b.rna_tpm
            .unwrap_or(Decimal::ZERO)
            .cmp(&a.rna_tpm.unwrap_or(Decimal::ZERO))
            .then_with(|| a.tissue_name.cmp(&b.tissue_name))
    });
    out
}

/// Parse a Human Protein Atlas JSON search/download payload (`search_download.php`
/// or per-gene `{ensembl}.json` object) into [`NormalTissueExpression`] entries.
///
/// Supports:
/// - `RNA tissue specific nTPM` object map (`{"lung": 42.3, "liver": 1.1}`)
/// - `Tissue expression` / `ihc_tissue` qualitative protein levels (`High`/`Medium`/`Low`/`Not detected`)
#[must_use]
pub fn parse_hpa_search_json(json: &Value, gene_symbol: &str) -> Vec<NormalTissueExpression> {
    let target = gene_symbol.trim().to_ascii_uppercase();
    let record = if let Some(arr) = json.as_array() {
        arr.iter()
            .find(|row| {
                row.get("Gene")
                    .and_then(Value::as_str)
                    .is_some_and(|g| g.eq_ignore_ascii_case(&target))
            })
            .or_else(|| arr.first())
    } else if json.is_object() {
        Some(json)
    } else {
        None
    };

    let Some(obj) = record else {
        return Vec::new();
    };

    let mut by_tissue: BTreeMap<String, NormalTissueExpression> = BTreeMap::new();

    if let Some(ntpm_map) = obj
        .get("RNA tissue specific nTPM")
        .or_else(|| obj.get("rnatsm"))
        .and_then(Value::as_object)
    {
        for (tissue, val) in ntpm_map {
            let t_clean = tissue.trim();
            if t_clean.is_empty() {
                continue;
            }
            let rna_tpm = value_to_decimal(val).map(|d| d.round_dp(2));
            let key = t_clean.to_ascii_lowercase();
            let organ = normalize_tissue_to_organ(t_clean);
            by_tissue.insert(
                key,
                NormalTissueExpression {
                    gene_symbol: target.clone(),
                    organ,
                    tissue_name: t_clean.to_string(),
                    rna_tpm,
                    protein_level: None,
                    source: "hpa".into(),
                },
            );
        }
    }

    if let Some(protein_map) = obj
        .get("Tissue expression")
        .or_else(|| obj.get("protein_expression"))
        .and_then(Value::as_object)
    {
        for (tissue, val) in protein_map {
            let t_clean = tissue.trim();
            if t_clean.is_empty() {
                continue;
            }
            let Some(level) = val.as_str().and_then(parse_hpa_protein_level) else {
                continue;
            };
            let key = t_clean.to_ascii_lowercase();
            by_tissue
                .entry(key)
                .and_modify(|entry| entry.protein_level = Some(level))
                .or_insert_with(|| NormalTissueExpression {
                    gene_symbol: target.clone(),
                    organ: normalize_tissue_to_organ(t_clean),
                    tissue_name: t_clean.to_string(),
                    rna_tpm: None,
                    protein_level: Some(level),
                    source: "hpa".into(),
                });
        }
    }

    let mut out: Vec<NormalTissueExpression> = by_tissue.into_values().collect();
    out.sort_by(|a, b| {
        b.rna_tpm
            .unwrap_or(Decimal::ZERO)
            .cmp(&a.rna_tpm.unwrap_or(Decimal::ZERO))
            .then_with(|| a.tissue_name.cmp(&b.tissue_name))
    });
    out
}

/// Merge GTEx v2 (RNA TPM) and HPA (nTPM + IHC protein level) records by
/// lowercased tissue name, preserving GTEx RNA TPM while enriching with HPA
/// protein level when both report the same tissue.
#[must_use]
pub fn merge_expression_profiles(
    gtex: Vec<NormalTissueExpression>,
    hpa: Vec<NormalTissueExpression>,
) -> Vec<NormalTissueExpression> {
    let mut merged: BTreeMap<String, NormalTissueExpression> = BTreeMap::new();
    for item in gtex {
        merged.insert(item.tissue_name.to_ascii_lowercase(), item);
    }
    for item in hpa {
        let key = item.tissue_name.to_ascii_lowercase();
        merged
            .entry(key)
            .and_modify(|existing| {
                if existing.rna_tpm.is_none() {
                    existing.rna_tpm = item.rna_tpm;
                }
                if existing.protein_level.is_none() {
                    existing.protein_level = item.protein_level;
                }
                if existing.source != item.source {
                    existing.source = "gtex_v2+hpa".into();
                }
            })
            .or_insert(item);
    }
    let mut out: Vec<NormalTissueExpression> = merged.into_values().collect();
    out.sort_by(|a, b| {
        b.rna_tpm
            .unwrap_or(Decimal::ZERO)
            .cmp(&a.rna_tpm.unwrap_or(Decimal::ZERO))
            .then_with(|| a.tissue_name.cmp(&b.tissue_name))
    });
    out
}

fn parse_hpa_protein_level(raw: &str) -> Option<ExpressionLevel> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "high" => Some(ExpressionLevel::High),
        "medium" => Some(ExpressionLevel::Medium),
        "low" => Some(ExpressionLevel::Low),
        "not detected" | "none" | "n/a" => Some(ExpressionLevel::None),
        _ => None,
    }
}

fn value_to_decimal(v: &Value) -> Option<Decimal> {
    if let Some(f) = v.as_f64() {
        Decimal::from_f64(f)
    } else if let Some(i) = v.as_i64() {
        Some(Decimal::from(i))
    } else if let Some(s) = v.as_str() {
        s.trim().parse::<Decimal>().ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_gtex_v2_gene_lookup_and_median_expression_fixtures() {
        let lookup_fixture = json!({
            "data": [
                {
                    "geneSymbol": "ERBB2",
                    "gencodeId": "ENSG00000141736.13",
                    "geneType": "protein coding"
                },
                {
                    "geneSymbol": "ERBB2IP",
                    "gencodeId": "ENSG00000112851.14",
                    "geneType": "protein coding"
                }
            ]
        });
        assert_eq!(
            parse_gtex_gene_lookup(&lookup_fixture, "erbb2").as_deref(),
            Some("ENSG00000141736.13")
        );

        let expr_fixture = json!({
            "data": [
                {
                    "tissueSiteDetailId": "Lung",
                    "median": 46.842,
                    "unit": "TPM"
                },
                {
                    "tissueSiteDetailId": "Heart_Left_Ventricle",
                    "median": 28.15,
                    "unit": "TPM"
                },
                {
                    "tissueSiteDetailId": "Liver",
                    "median": 2.41,
                    "unit": "TPM"
                }
            ]
        });

        let parsed = parse_gtex_median_expression(&expr_fixture, "ERBB2");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].tissue_name, "Lung");
        assert_eq!(parsed[0].organ, "Pulmonary");
        assert_eq!(parsed[0].rna_tpm, Some(dec!(46.84)));
        assert_eq!(parsed[0].source, "gtex_v2");

        assert_eq!(parsed[1].tissue_name, "Heart Left Ventricle");
        assert_eq!(parsed[1].organ, "Cardiac / Vascular");
        assert_eq!(parsed[1].rna_tpm, Some(dec!(28.15)));

        assert_eq!(parsed[2].organ, "Hepatic");
        assert_eq!(parsed[2].rna_tpm, Some(dec!(2.41)));
    }

    #[test]
    fn parses_hpa_fixture_and_merges_with_gtex_profile() {
        let hpa_fixture = json!([
            {
                "Gene": "ERBB2",
                "Ensembl": "ENSG00000141736",
                "RNA tissue specific nTPM": {
                    "Lung": 51.2,
                    "Skin": 34.7
                },
                "Tissue expression": {
                    "Lung": "High",
                    "Liver": "Not detected"
                }
            }
        ]);

        let hpa = parse_hpa_search_json(&hpa_fixture, "ERBB2");
        assert_eq!(hpa.len(), 3);
        let lung_hpa = hpa.iter().find(|r| r.tissue_name == "Lung").unwrap();
        assert_eq!(lung_hpa.organ, "Pulmonary");
        assert_eq!(lung_hpa.rna_tpm, Some(dec!(51.20)));
        assert_eq!(lung_hpa.protein_level, Some(ExpressionLevel::High));

        let gtex = vec![NormalTissueExpression {
            gene_symbol: "ERBB2".into(),
            organ: "Pulmonary".into(),
            tissue_name: "Lung".into(),
            rna_tpm: Some(dec!(46.84)),
            protein_level: None,
            source: "gtex_v2".into(),
        }];

        let merged = merge_expression_profiles(gtex, hpa);
        assert_eq!(merged.len(), 3);
        let lung = merged.iter().find(|r| r.tissue_name == "Lung").unwrap();
        assert_eq!(lung.rna_tpm, Some(dec!(46.84)));
        assert_eq!(lung.protein_level, Some(ExpressionLevel::High));
        assert_eq!(lung.source, "gtex_v2+hpa");
    }
}
