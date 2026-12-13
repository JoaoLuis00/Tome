//! Optional EBI ChEMBL REST API provider
//! (`https://www.ebi.ac.uk/chembl/api/data/{target,activity,mechanism,drug_warning}.json`)
//! for target-level class precedent, tool-compound IC50 benchmarks, and
//! known class drug warnings.

use std::str::FromStr;
use std::time::{Duration, Instant};

use chrono::Utc;
use reqwest::Client;
use rust_decimal::Decimal;
use serde_json::Value;
use tokio::sync::Mutex;
use url::Url;

use crate::domain::read_through::{ChEmblDrugWarning, ChEmblTargetBenchmark};
use crate::domain::translational_forensics::ChEmblAssayPotencySplit;
use crate::research_data::{BoxFuture, ChEmblProvider, ResearchDataError};

const CHEMBL_BASE_URL: &str = "https://www.ebi.ac.uk/chembl/api/data";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(300);
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; EBI ChEMBL Client)";

/// Rate-limited EBI ChEMBL REST client implementing [`ChEmblProvider`].
pub struct EbiChEmblProvider {
    client: Client,
    base_url: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for EbiChEmblProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl EbiChEmblProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build reqwest client for EBI ChEMBL");
        Self {
            client,
            base_url: CHEMBL_BASE_URL.to_string(),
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

    async fn get_json(&self, url: &str) -> Result<Value, ResearchDataError> {
        self.throttle().await;
        let resp = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "chembl".into(),
                reason: e.to_string(),
            })?;
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ResearchDataError::ProviderUnavailable(
                "EBI ChEMBL rate limited (HTTP 429)".into(),
            ));
        }
        if !resp.status().is_success() {
            return Err(ResearchDataError::FetchFailed {
                provider: "chembl".into(),
                reason: format!("HTTP {}", resp.status()),
            });
        }
        resp.json::<Value>()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "chembl".into(),
                reason: format!("invalid JSON: {e}"),
            })
    }

    /// Fetch IC50 activities for a human target and separate biochemical (`B`/binding)
    /// vs. cellular (`F`/functional) potency medians and `biochemical_to_cellular_shift`.
    pub async fn fetch_target_assay_potency_split(
        &self,
        hgnc_symbol: &str,
    ) -> Result<Option<ChEmblAssayPotencySplit>, ResearchDataError> {
        let symbol = hgnc_symbol.trim().to_ascii_uppercase();
        if symbol.is_empty() {
            return Ok(None);
        }

        let target_url = Url::parse_with_params(
            &format!("{}/target.json", self.base_url),
            &[
                ("target_synonym__iexact", symbol.as_str()),
                ("organism__iexact", "Homo sapiens"),
                ("limit", "5"),
            ],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "chembl".into(),
            reason: format!("invalid target URL: {e}"),
        })?;
        let target_json = self.get_json(target_url.as_str()).await?;
        let Some((target_chembl_id, _pref_name)) = parse_chembl_target(&target_json) else {
            return Ok(None);
        };

        let act_url = Url::parse_with_params(
            &format!("{}/activity.json", self.base_url),
            &[
                ("target_chembl_id", target_chembl_id.as_str()),
                ("standard_type", "IC50"),
                ("standard_units", "nM"),
                ("limit", "100"),
            ],
        )
        .map_err(|e| ResearchDataError::FetchFailed {
            provider: "chembl".into(),
            reason: format!("invalid activity URL: {e}"),
        })?;
        let act_json = self.get_json(act_url.as_str()).await?;
        Ok(Some(parse_chembl_assay_potency_split(
            &act_json,
            Some(target_chembl_id),
        )))
    }
}

impl ChEmblProvider for EbiChEmblProvider {
    fn provider_key(&self) -> &'static str {
        "ebi_chembl"
    }

    fn fetch_target_benchmark<'a>(
        &'a self,
        hgnc_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChEmblTargetBenchmark>, ResearchDataError>> {
        let symbol = hgnc_symbol.trim().to_ascii_uppercase();
        Box::pin(async move {
            if symbol.is_empty() {
                return Ok(None);
            }

            let target_url = Url::parse_with_params(
                &format!("{}/target.json", self.base_url),
                &[
                    ("target_synonym__iexact", symbol.as_str()),
                    ("organism__iexact", "Homo sapiens"),
                    ("limit", "5"),
                ],
            )
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "chembl".into(),
                reason: format!("invalid target URL: {e}"),
            })?;
            let target_json = self.get_json(target_url.as_str()).await?;
            let Some((target_chembl_id, pref_name)) = parse_chembl_target(&target_json) else {
                return Ok(None);
            };

            let mech_url = Url::parse_with_params(
                &format!("{}/mechanism.json", self.base_url),
                &[
                    ("target_chembl_id", target_chembl_id.as_str()),
                    ("limit", "50"),
                ],
            )
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "chembl".into(),
                reason: format!("invalid mechanism URL: {e}"),
            })?;
            let mech_json = self
                .get_json(mech_url.as_str())
                .await
                .unwrap_or(Value::Null);

            let act_url = Url::parse_with_params(
                &format!("{}/activity.json", self.base_url),
                &[
                    ("target_chembl_id", target_chembl_id.as_str()),
                    ("standard_type", "IC50"),
                    ("standard_units", "nM"),
                    ("limit", "50"),
                ],
            )
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "chembl".into(),
                reason: format!("invalid activity URL: {e}"),
            })?;
            let act_json = self.get_json(act_url.as_str()).await.unwrap_or(Value::Null);

            let (approved_drug_count, clinical_mechanism_count, mechanism_actions, molecule_ids) =
                parse_chembl_mechanisms(&mech_json);
            let (median_ic50_nm, best_ic50_nm) = parse_chembl_ic50_summary(&act_json);

            let mut drug_warnings = Vec::new();
            if !molecule_ids.is_empty() {
                let ids_csv = molecule_ids
                    .into_iter()
                    .take(10)
                    .collect::<Vec<_>>()
                    .join(",");
                if let Ok(warn_url) = Url::parse_with_params(
                    &format!("{}/drug_warning.json", self.base_url),
                    &[
                        ("molecule_chembl_id__in", ids_csv.as_str()),
                        ("limit", "20"),
                    ],
                ) && let Ok(warn_json) = self.get_json(warn_url.as_str()).await
                {
                    drug_warnings = parse_chembl_drug_warnings(&warn_json);
                }
            }

            Ok(Some(ChEmblTargetBenchmark {
                target_chembl_id,
                hgnc_symbol: symbol,
                pref_name,
                approved_drug_count,
                clinical_mechanism_count,
                median_ic50_nm,
                best_ic50_nm,
                mechanism_actions,
                drug_warnings,
                fetched_at: Utc::now(),
            }))
        })
    }
}

pub(crate) fn parse_chembl_target(val: &Value) -> Option<(String, String)> {
    let targets = val.get("targets")?.as_array()?;
    let chosen = targets
        .iter()
        .find(|t| {
            t.get("target_type")
                .and_then(Value::as_str)
                .is_some_and(|tt| tt.eq_ignore_ascii_case("SINGLE PROTEIN"))
        })
        .or_else(|| targets.first())?;
    let id = chosen.get("target_chembl_id")?.as_str()?.trim().to_string();
    if id.is_empty() {
        return None;
    }
    let pref_name = chosen
        .get("pref_name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .trim()
        .to_string();
    Some((id, pref_name))
}

pub(crate) fn parse_chembl_mechanisms(val: &Value) -> (u32, u32, Vec<String>, Vec<String>) {
    let Some(mechs) = val.get("mechanisms").and_then(Value::as_array) else {
        return (0, 0, Vec::new(), Vec::new());
    };
    let mut actions = Vec::new();
    let mut molecules = Vec::new();
    let mut approved = 0u32;
    for m in mechs {
        if let Some(action) = m.get("action_type").and_then(Value::as_str) {
            let trimmed = action.trim().to_string();
            if !trimmed.is_empty() && !actions.contains(&trimmed) {
                actions.push(trimmed);
            }
        }
        if let Some(mol_id) = m.get("molecule_chembl_id").and_then(Value::as_str) {
            let trimmed = mol_id.trim().to_string();
            if !trimmed.is_empty() && !molecules.contains(&trimmed) {
                molecules.push(trimmed);
            }
        }
        if m.get("max_phase")
            .and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .is_some_and(|p| p >= 4.0)
        {
            approved += 1;
        }
    }
    (approved, mechs.len() as u32, actions, molecules)
}

fn median_and_best(vals: &mut [Decimal]) -> (Option<Decimal>, Option<Decimal>) {
    if vals.is_empty() {
        return (None, None);
    }
    vals.sort();
    let best = vals.first().copied().map(|d| d.round_dp(2));
    let mid = vals.len() / 2;
    let median = if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) / Decimal::from(2)
    }
    .round_dp(2);
    (Some(median), best)
}

fn parse_positive_standard_value(activity: &Value) -> Option<Decimal> {
    let raw = activity.get("standard_value").and_then(|v| {
        v.as_str()
            .map(str::to_string)
            .or_else(|| v.as_f64().map(|f| f.to_string()))
    })?;
    let d = Decimal::from_str(raw.trim()).ok()?;
    (d > Decimal::ZERO).then_some(d)
}

pub(crate) fn parse_chembl_ic50_summary(val: &Value) -> (Option<Decimal>, Option<Decimal>) {
    let Some(activities) = val.get("activities").and_then(Value::as_array) else {
        return (None, None);
    };
    let mut vals: Vec<Decimal> = activities
        .iter()
        .filter_map(parse_positive_standard_value)
        .collect();
    median_and_best(&mut vals)
}

/// Separate ChEMBL IC50 activities into biochemical (`assay_type == "B"`, binding)
/// vs. cellular (`assay_type == "F"`, functional) medians and compute the
/// `biochemical_to_cellular_shift` (`cellular_median / biochemical_median`).
pub fn parse_chembl_assay_potency_split(
    val: &Value,
    target_chembl_id: Option<String>,
) -> ChEmblAssayPotencySplit {
    let Some(activities) = val.get("activities").and_then(Value::as_array) else {
        return ChEmblAssayPotencySplit {
            target_chembl_id,
            ..Default::default()
        };
    };

    let mut biochemical = Vec::new();
    let mut cellular = Vec::new();

    for activity in activities {
        let Some(ic50) = parse_positive_standard_value(activity) else {
            continue;
        };
        let assay_type = activity
            .get("assay_type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if assay_type.eq_ignore_ascii_case("B") {
            biochemical.push(ic50);
        } else if assay_type.eq_ignore_ascii_case("F") {
            cellular.push(ic50);
        }
    }

    let biochemical_sample_count = biochemical.len() as u32;
    let cellular_sample_count = cellular.len() as u32;
    let (biochemical_median_ic50_nm, biochemical_best_ic50_nm) = median_and_best(&mut biochemical);
    let (cellular_median_ic50_nm, cellular_best_ic50_nm) = median_and_best(&mut cellular);

    let biochemical_to_cellular_shift = match (biochemical_median_ic50_nm, cellular_median_ic50_nm)
    {
        (Some(bio), Some(cell)) if bio > Decimal::ZERO => Some((cell / bio).round_dp(2)),
        _ => None,
    };

    ChEmblAssayPotencySplit {
        target_chembl_id,
        biochemical_median_ic50_nm,
        biochemical_best_ic50_nm,
        biochemical_sample_count,
        cellular_median_ic50_nm,
        cellular_best_ic50_nm,
        cellular_sample_count,
        biochemical_to_cellular_shift,
    }
}

pub(crate) fn parse_chembl_drug_warnings(val: &Value) -> Vec<ChEmblDrugWarning> {
    let Some(list) = val.get("drug_warnings").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|w| {
            let mol_id = w.get("molecule_chembl_id")?.as_str()?.trim().to_string();
            let warning_type = w
                .get("warning_type")
                .and_then(Value::as_str)
                .unwrap_or("Warning")
                .trim()
                .to_string();
            let warning_class = w
                .get("warning_class")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let description = w
                .get("warning_description")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            Some(ChEmblDrugWarning {
                molecule_chembl_id: mol_id,
                warning_type,
                warning_class,
                description,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_chembl_target_mechanisms_ic50_and_warnings() {
        let target_val = json!({
            "targets": [
                { "target_chembl_id": "CHEMBL9999", "pref_name": "Complex", "target_type": "PROTEIN COMPLEX" },
                { "target_chembl_id": "CHEMBL3553", "pref_name": "Tyrosine-protein kinase TYK2", "target_type": "SINGLE PROTEIN" }
            ]
        });
        assert_eq!(
            parse_chembl_target(&target_val),
            Some((
                "CHEMBL3553".to_string(),
                "Tyrosine-protein kinase TYK2".to_string()
            ))
        );

        let mech_val = json!({
            "mechanisms": [
                { "action_type": "INHIBITOR", "molecule_chembl_id": "CHEMBL4297528", "max_phase": 4.0 },
                { "action_type": "ALLOSTERIC ANTAGONIST", "molecule_chembl_id": "CHEMBL5000001", "max_phase": 3.0 }
            ]
        });
        let (approved, total, actions, mols) = parse_chembl_mechanisms(&mech_val);
        assert_eq!(approved, 1);
        assert_eq!(total, 2);
        assert_eq!(actions.len(), 2);
        assert_eq!(mols.len(), 2);

        let act_val = json!({
            "activities": [
                { "standard_value": "12.5" },
                { "standard_value": "2.0" },
                { "standard_value": "5.5" }
            ]
        });
        assert_eq!(
            parse_chembl_ic50_summary(&act_val),
            (Some(dec!(5.50)), Some(dec!(2.00)))
        );

        let warn_val = json!({
            "drug_warnings": [
                {
                    "molecule_chembl_id": "CHEMBL4297528",
                    "warning_type": "Black Box Warning",
                    "warning_class": "Immunotoxicity",
                    "warning_description": "Serious infections"
                }
            ]
        });
        let warnings = parse_chembl_drug_warnings(&warn_val);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].warning_type, "Black Box Warning");
    }

    #[test]
    fn splits_biochemical_and_cellular_ic50_medians_and_computes_shift() {
        let act_val = json!({
            "activities": [
                { "assay_type": "B", "standard_value": "2.0" },
                { "assay_type": "B", "standard_value": "4.0" },
                { "assay_type": "B", "standard_value": "6.0" },
                { "assay_type": "F", "standard_value": "30.0" },
                { "assay_type": "F", "standard_value": "50.0" },
                { "assay_type": "F", "standard_value": "70.0" },
                { "assay_type": "F", "standard_value": "90.0" },
                { "assay_type": "A", "standard_value": "1000.0" },
                { "assay_type": "B", "standard_value": "0" }
            ]
        });

        let split = parse_chembl_assay_potency_split(&act_val, Some("CHEMBL3553".to_string()));
        assert_eq!(split.target_chembl_id.as_deref(), Some("CHEMBL3553"));
        assert_eq!(split.biochemical_sample_count, 3);
        assert_eq!(split.biochemical_median_ic50_nm, Some(dec!(4.00)));
        assert_eq!(split.biochemical_best_ic50_nm, Some(dec!(2.00)));
        assert_eq!(split.cellular_sample_count, 4);
        assert_eq!(split.cellular_median_ic50_nm, Some(dec!(60.00)));
        assert_eq!(split.cellular_best_ic50_nm, Some(dec!(30.00)));
        assert_eq!(split.biochemical_to_cellular_shift, Some(dec!(15.00)));

        // When only biochemical assays exist, shift is None.
        let bio_only = json!({
            "activities": [
                { "assay_type": "B", "standard_value": "3.5" }
            ]
        });
        let split_bio_only = parse_chembl_assay_potency_split(&bio_only, None);
        assert_eq!(split_bio_only.biochemical_median_ic50_nm, Some(dec!(3.50)));
        assert_eq!(split_bio_only.cellular_median_ic50_nm, None);
        assert_eq!(split_bio_only.biochemical_to_cellular_shift, None);
    }
}
