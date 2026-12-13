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

use crate::domain::read_through::{ChEmblDrugWarning, ChEmblTargetBenchmark};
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

            let target_url = format!(
                "{}/target.json?target_synonym__iexact={}&organism__iexact=Homo%20sapiens&limit=5",
                self.base_url, symbol
            );
            let target_json = self.get_json(&target_url).await?;
            let Some((target_chembl_id, pref_name)) = parse_chembl_target(&target_json) else {
                return Ok(None);
            };

            let mech_url = format!(
                "{}/mechanism.json?target_chembl_id={}&limit=50",
                self.base_url, target_chembl_id
            );
            let mech_json = self.get_json(&mech_url).await.unwrap_or(Value::Null);

            let act_url = format!(
                "{}/activity.json?target_chembl_id={}&standard_type=IC50&standard_units=nM&limit=50",
                self.base_url, target_chembl_id
            );
            let act_json = self.get_json(&act_url).await.unwrap_or(Value::Null);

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
                let warn_url = format!(
                    "{}/drug_warning.json?molecule_chembl_id__in={}&limit=20",
                    self.base_url, ids_csv
                );
                if let Ok(warn_json) = self.get_json(&warn_url).await {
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

pub(crate) fn parse_chembl_ic50_summary(val: &Value) -> (Option<Decimal>, Option<Decimal>) {
    let Some(activities) = val.get("activities").and_then(Value::as_array) else {
        return (None, None);
    };
    let mut vals: Vec<Decimal> = activities
        .iter()
        .filter_map(|a| {
            let raw = a.get("standard_value").and_then(|v| {
                v.as_str()
                    .map(str::to_string)
                    .or_else(|| v.as_f64().map(|f| f.to_string()))
            })?;
            let d = Decimal::from_str(raw.trim()).ok()?;
            (d > Decimal::ZERO).then_some(d)
        })
        .collect();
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
}
