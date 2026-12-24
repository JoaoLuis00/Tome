//! Zero-key normal-tissue gene expression client for GTEx Portal v2 and Human Protein Atlas.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde_json::Value;

use super::http::{ThrottledClient, json_str, url_with_params, value_to_decimal};
use crate::domain::safety_forensics::{ExpressionLevel, NormalTissueExpression};
use crate::engine::safety_forensics::normalize_tissue_to_organ;
use crate::research_data::{BoxFuture, ResearchDataError, TissueExpressionProvider};

const GTEX_BASE_URL: &str = "https://gtexportal.org/api/v2";
const HPA_BASE_URL: &str = "https://www.proteinatlas.org";
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; GTEx/HPA Expression Client)";

pub struct GtexHpaProvider {
    http: ThrottledClient,
    gtex_base_url: String,
    hpa_base_url: String,
}

impl Default for GtexHpaProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GtexHpaProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("gtex_hpa", USER_AGENT, 20, 250),
            gtex_base_url: GTEX_BASE_URL.to_string(),
            hpa_base_url: HPA_BASE_URL.to_string(),
        }
    }

    async fn get_json(&self, provider: &str, url: &str) -> Result<Value, ResearchDataError> {
        Ok(self
            .http
            .get_json_with(provider, url, &[], false, false)
            .await?
            .expect("non-404 json"))
    }

    async fn fetch_gtex_expression(
        &self,
        gene_symbol: &str,
    ) -> Result<Vec<NormalTissueExpression>, ResearchDataError> {
        let lookup_url = url_with_params(
            "gtex_v2",
            &format!("{}/reference/gene", self.gtex_base_url),
            &[("geneId", gene_symbol), ("genomeBuild", "GRCh38/hg38")],
        )?;
        let Some(gencode_id) =
            parse_gtex_gene_lookup(&self.get_json("gtex_v2", &lookup_url).await?, gene_symbol)
        else {
            return Ok(Vec::new());
        };
        let expr_url = url_with_params(
            "gtex_v2",
            &format!("{}/expression/medianGeneExpression", self.gtex_base_url),
            &[("gencodeId", &gencode_id), ("datasetId", "gtex_v8")],
        )?;
        Ok(parse_gtex_median_expression(
            &self.get_json("gtex_v2", &expr_url).await?,
            gene_symbol,
        ))
    }

    async fn fetch_hpa_expression(
        &self,
        gene_symbol: &str,
    ) -> Result<Vec<NormalTissueExpression>, ResearchDataError> {
        let url = url_with_params(
            "hpa",
            &format!("{}/api/search_download.php", self.hpa_base_url),
            &[
                ("search", gene_symbol),
                ("format", "json"),
                ("columns", "g,eg,rnatsm,t_RNA_tissue_specificity"),
                ("compress", "no"),
            ],
        )?;
        Ok(parse_hpa_search_json(
            &self.get_json("hpa", &url).await?,
            gene_symbol,
        ))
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
            match (
                self.fetch_gtex_expression(&symbol).await,
                self.fetch_hpa_expression(&symbol).await,
            ) {
                (Ok(gtex), Ok(hpa)) => Ok(merge_expression_profiles(gtex, hpa)),
                (Ok(gtex), Err(_)) => Ok(gtex),
                (Err(_), Ok(hpa)) => Ok(hpa),
                (Err(gtex_err), Err(_)) => Err(gtex_err),
            }
        })
    }
}

fn sort_expressions(mut out: Vec<NormalTissueExpression>) -> Vec<NormalTissueExpression> {
    out.sort_by(|a, b| {
        b.rna_tpm
            .unwrap_or(Decimal::ZERO)
            .cmp(&a.rna_tpm.unwrap_or(Decimal::ZERO))
            .then_with(|| a.tissue_name.cmp(&b.tissue_name))
    });
    out
}

#[must_use]
pub fn parse_gtex_gene_lookup(json: &Value, expected_symbol: &str) -> Option<String> {
    let items = json.get("data")?.as_array()?;
    let target = expected_symbol.trim().to_ascii_uppercase();
    let chosen = items
        .iter()
        .find(|row| json_str(row, "geneSymbol").is_some_and(|s| s.eq_ignore_ascii_case(&target)))
        .or_else(|| items.first())?;
    json_str(chosen, "gencodeId")
}

#[must_use]
pub fn parse_gtex_median_expression(
    json: &Value,
    gene_symbol: &str,
) -> Vec<NormalTissueExpression> {
    let Some(items) = json.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let symbol = gene_symbol.trim().to_ascii_uppercase();
    let out = items
        .iter()
        .filter_map(|row| {
            let raw_tissue = json_str(row, "tissueSiteDetailId")
                .or_else(|| json_str(row, "tissueSiteDetail"))?;
            let tissue_name = raw_tissue.replace('_', " ");
            let organ = normalize_tissue_to_organ(&tissue_name);
            Some(NormalTissueExpression {
                gene_symbol: symbol.clone(),
                organ,
                tissue_name,
                rna_tpm: row
                    .get("median")
                    .and_then(value_to_decimal)
                    .map(|d| d.round_dp(2)),
                protein_level: None,
                source: "gtex_v2".into(),
            })
        })
        .collect();
    sort_expressions(out)
}

#[must_use]
pub fn parse_hpa_search_json(json: &Value, gene_symbol: &str) -> Vec<NormalTissueExpression> {
    let target = gene_symbol.trim().to_ascii_uppercase();
    let record = match json {
        Value::Array(arr) => arr
            .iter()
            .find(|r| json_str(r, "Gene").is_some_and(|g| g.eq_ignore_ascii_case(&target)))
            .or_else(|| arr.first()),
        Value::Object(_) => Some(json),
        _ => None,
    };
    let Some(obj) = record else {
        return Vec::new();
    };

    let mut by_tissue: BTreeMap<String, NormalTissueExpression> = BTreeMap::new();
    if let Some(ntpm) = obj
        .get("RNA tissue specific nTPM")
        .or_else(|| obj.get("rnatsm"))
        .and_then(Value::as_object)
    {
        for (tissue, val) in ntpm {
            let t_clean = tissue.trim();
            if !t_clean.is_empty() {
                by_tissue.insert(
                    t_clean.to_ascii_lowercase(),
                    NormalTissueExpression {
                        gene_symbol: target.clone(),
                        organ: normalize_tissue_to_organ(t_clean),
                        tissue_name: t_clean.to_string(),
                        rna_tpm: value_to_decimal(val).map(|d| d.round_dp(2)),
                        protein_level: None,
                        source: "hpa".into(),
                    },
                );
            }
        }
    }
    if let Some(prot) = obj
        .get("Tissue expression")
        .or_else(|| obj.get("protein_expression"))
        .and_then(Value::as_object)
    {
        for (tissue, val) in prot {
            let t_clean = tissue.trim();
            let Some(level) = (!t_clean.is_empty())
                .then(|| val.as_str().and_then(parse_hpa_protein_level))
                .flatten()
            else {
                continue;
            };
            by_tissue
                .entry(t_clean.to_ascii_lowercase())
                .and_modify(|e| e.protein_level = Some(level))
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
    sort_expressions(by_tissue.into_values().collect())
}

#[must_use]
pub fn merge_expression_profiles(
    gtex: Vec<NormalTissueExpression>,
    hpa: Vec<NormalTissueExpression>,
) -> Vec<NormalTissueExpression> {
    let mut merged: BTreeMap<String, NormalTissueExpression> = gtex
        .into_iter()
        .map(|i| (i.tissue_name.to_ascii_lowercase(), i))
        .collect();
    for item in hpa {
        merged
            .entry(item.tissue_name.to_ascii_lowercase())
            .and_modify(|e| {
                e.rna_tpm = e.rna_tpm.or(item.rna_tpm);
                e.protein_level = e.protein_level.or(item.protein_level);
                if e.source != item.source {
                    e.source = "gtex_v2+hpa".into();
                }
            })
            .or_insert(item);
    }
    sort_expressions(merged.into_values().collect())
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

#[cfg(test)]
mod tests {
    use rust_decimal::dec;
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_gtex_v2_gene_lookup_and_median_expression_fixtures() {
        let lookup = json!({
            "data": [
                { "geneSymbol": "ERBB2", "gencodeId": "ENSG00000141736.13", "geneType": "protein coding" },
                { "geneSymbol": "ERBB2IP", "gencodeId": "ENSG00000112851.14", "geneType": "protein coding" }
            ]
        });
        assert_eq!(
            parse_gtex_gene_lookup(&lookup, "erbb2").as_deref(),
            Some("ENSG00000141736.13")
        );

        let expr = json!({
            "data": [
                { "tissueSiteDetailId": "Lung", "median": 46.842, "unit": "TPM" },
                { "tissueSiteDetailId": "Heart_Left_Ventricle", "median": 28.15, "unit": "TPM" },
                { "tissueSiteDetailId": "Liver", "median": 2.41, "unit": "TPM" }
            ]
        });
        let p = parse_gtex_median_expression(&expr, "ERBB2");
        assert_eq!(p.len(), 3);
        assert_eq!(
            (
                p[0].tissue_name.as_str(),
                p[0].organ.as_str(),
                p[0].rna_tpm,
                p[0].source.as_str()
            ),
            ("Lung", "Pulmonary", Some(dec!(46.84)), "gtex_v2")
        );
        assert_eq!(
            (p[1].tissue_name.as_str(), p[1].organ.as_str(), p[1].rna_tpm),
            (
                "Heart Left Ventricle",
                "Cardiac / Vascular",
                Some(dec!(28.15))
            )
        );
        assert_eq!(
            (p[2].organ.as_str(), p[2].rna_tpm),
            ("Hepatic", Some(dec!(2.41)))
        );
    }

    #[test]
    fn parses_hpa_fixture_and_merges_with_gtex_profile() {
        let hpa_fixture = json!([{
            "Gene": "ERBB2",
            "Ensembl": "ENSG00000141736",
            "RNA tissue specific nTPM": { "Lung": 51.2, "Skin": 34.7 },
            "Tissue expression": { "Lung": "High", "Liver": "Not detected" }
        }]);
        let hpa = parse_hpa_search_json(&hpa_fixture, "ERBB2");
        assert_eq!(hpa.len(), 3);
        let lung_hpa = hpa.iter().find(|r| r.tissue_name == "Lung").unwrap();
        assert_eq!(
            (
                lung_hpa.organ.as_str(),
                lung_hpa.rna_tpm,
                lung_hpa.protein_level
            ),
            ("Pulmonary", Some(dec!(51.20)), Some(ExpressionLevel::High))
        );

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
        assert_eq!(
            (lung.rna_tpm, lung.protein_level, lung.source.as_str()),
            (
                Some(dec!(46.84)),
                Some(ExpressionLevel::High),
                "gtex_v2+hpa"
            )
        );
    }
}
