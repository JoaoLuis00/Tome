//! Optional EBI ChEMBL REST API provider for class precedent, IC50 benchmarks, and warnings.

use chrono::Utc;
use rust_decimal::Decimal;
use serde_json::Value;

use super::http::{ThrottledClient, json_decimal, json_str, url_with_params};
use crate::domain::read_through::{ChEmblDrugWarning, ChEmblTargetBenchmark};
use crate::domain::translational_forensics::ChEmblAssayPotencySplit;
use crate::research_data::{BoxFuture, ChEmblProvider, ResearchDataError};

const CHEMBL_BASE_URL: &str = "https://www.ebi.ac.uk/chembl/api/data";
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; EBI ChEMBL Client)";

pub struct EbiChEmblProvider {
    http: ThrottledClient,
    base_url: String,
}

impl Default for EbiChEmblProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl EbiChEmblProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("chembl", USER_AGENT, 20, 300),
            base_url: CHEMBL_BASE_URL.to_string(),
        }
    }

    async fn fetch_target_and_ic50(
        &self,
        symbol: &str,
        act_limit: &str,
        tolerate_act_err: bool,
    ) -> Result<Option<(String, String, Value)>, ResearchDataError> {
        let target_url = url_with_params(
            "chembl",
            &format!("{}/target.json", self.base_url),
            &[
                ("target_synonym__iexact", symbol),
                ("organism__iexact", "Homo sapiens"),
                ("limit", "5"),
            ],
        )?;
        let target_json = self.http.get_json(&target_url).await?;
        let Some((id, pref)) = parse_chembl_target(&target_json) else {
            return Ok(None);
        };
        let act_url = url_with_params(
            "chembl",
            &format!("{}/activity.json", self.base_url),
            &[
                ("target_chembl_id", &id),
                ("standard_type", "IC50"),
                ("standard_units", "nM"),
                ("limit", act_limit),
            ],
        )?;
        let act_json = if tolerate_act_err {
            self.http.get_json(&act_url).await.unwrap_or(Value::Null)
        } else {
            self.http.get_json(&act_url).await?
        };
        Ok(Some((id, pref, act_json)))
    }

    pub async fn fetch_target_assay_potency_split(
        &self,
        hgnc_symbol: &str,
    ) -> Result<Option<ChEmblAssayPotencySplit>, ResearchDataError> {
        let symbol = hgnc_symbol.trim().to_ascii_uppercase();
        if symbol.is_empty() {
            return Ok(None);
        }
        let Some((id, _, act_json)) = self.fetch_target_and_ic50(&symbol, "100", false).await?
        else {
            return Ok(None);
        };
        Ok(Some(parse_chembl_assay_potency_split(&act_json, Some(id))))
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
            let Some((target_chembl_id, pref_name, act_json)) =
                self.fetch_target_and_ic50(&symbol, "50", true).await?
            else {
                return Ok(None);
            };
            let mech_url = url_with_params(
                "chembl",
                &format!("{}/mechanism.json", self.base_url),
                &[
                    ("target_chembl_id", target_chembl_id.as_str()),
                    ("limit", "50"),
                ],
            )?;
            let mech_json = self.http.get_json(&mech_url).await.unwrap_or(Value::Null);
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
                if let Ok(warn_url) = url_with_params(
                    "chembl",
                    &format!("{}/drug_warning.json", self.base_url),
                    &[
                        ("molecule_chembl_id__in", ids_csv.as_str()),
                        ("limit", "20"),
                    ],
                ) && let Ok(warn_json) = self.http.get_json(&warn_url).await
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
            json_str(t, "target_type").is_some_and(|tt| tt.eq_ignore_ascii_case("SINGLE PROTEIN"))
        })
        .or_else(|| targets.first())?;
    let id = json_str(chosen, "target_chembl_id")?;
    let pref_name = json_str(chosen, "pref_name").unwrap_or_else(|| id.clone());
    Some((id, pref_name))
}

pub(crate) fn parse_chembl_mechanisms(val: &Value) -> (u32, u32, Vec<String>, Vec<String>) {
    let Some(mechs) = val.get("mechanisms").and_then(Value::as_array) else {
        return (0, 0, Vec::new(), Vec::new());
    };
    let (mut actions, mut molecules, mut approved) = (Vec::new(), Vec::new(), 0u32);
    for m in mechs {
        if let Some(a) = json_str(m, "action_type")
            && !actions.contains(&a)
        {
            actions.push(a);
        }
        if let Some(id) = json_str(m, "molecule_chembl_id")
            && !molecules.contains(&id)
        {
            molecules.push(id);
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

fn positive_standard_value(activity: &Value) -> Option<Decimal> {
    json_decimal(activity, "standard_value").filter(|&d| d > Decimal::ZERO)
}

pub(crate) fn parse_chembl_ic50_summary(val: &Value) -> (Option<Decimal>, Option<Decimal>) {
    let mut vals: Vec<Decimal> = val
        .get("activities")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(positive_standard_value).collect())
        .unwrap_or_default();
    median_and_best(&mut vals)
}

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
    let (mut biochemical, mut cellular) = (Vec::new(), Vec::new());
    for activity in activities {
        let Some(ic50) = positive_standard_value(activity) else {
            continue;
        };
        let ty = json_str(activity, "assay_type").unwrap_or_default();
        if ty.eq_ignore_ascii_case("B") {
            biochemical.push(ic50);
        } else if ty.eq_ignore_ascii_case("F") {
            cellular.push(ic50);
        }
    }
    let (biochemical_sample_count, cellular_sample_count) =
        (biochemical.len() as u32, cellular.len() as u32);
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
    val.get("drug_warnings")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|w| {
                    Some(ChEmblDrugWarning {
                        molecule_chembl_id: json_str(w, "molecule_chembl_id")?,
                        warning_type: json_str(w, "warning_type")
                            .unwrap_or_else(|| "Warning".into()),
                        warning_class: json_str(w, "warning_class"),
                        description: json_str(w, "warning_description"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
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
            Some(("CHEMBL3553".into(), "Tyrosine-protein kinase TYK2".into()))
        );

        let mech_val = json!({
            "mechanisms": [
                { "action_type": "INHIBITOR", "molecule_chembl_id": "CHEMBL4297528", "max_phase": 4.0 },
                { "action_type": "ALLOSTERIC ANTAGONIST", "molecule_chembl_id": "CHEMBL5000001", "max_phase": 3.0 }
            ]
        });
        let (approved, total, actions, mols) = parse_chembl_mechanisms(&mech_val);
        assert_eq!((approved, total, actions.len(), mols.len()), (1, 2, 2, 2));

        let act_val = json!({ "activities": [{ "standard_value": "12.5" }, { "standard_value": "2.0" }, { "standard_value": "5.5" }] });
        assert_eq!(
            parse_chembl_ic50_summary(&act_val),
            (Some(dec!(5.50)), Some(dec!(2.00)))
        );

        let warn_val = json!({
            "drug_warnings": [{
                "molecule_chembl_id": "CHEMBL4297528",
                "warning_type": "Black Box Warning",
                "warning_class": "Immunotoxicity",
                "warning_description": "Serious infections"
            }]
        });
        let warnings = parse_chembl_drug_warnings(&warn_val);
        assert_eq!(
            (warnings.len(), warnings[0].warning_type.as_str()),
            (1, "Black Box Warning")
        );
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
        let s = parse_chembl_assay_potency_split(&act_val, Some("CHEMBL3553".into()));
        assert_eq!(s.target_chembl_id.as_deref(), Some("CHEMBL3553"));
        assert_eq!(
            (
                s.biochemical_sample_count,
                s.biochemical_median_ic50_nm,
                s.biochemical_best_ic50_nm
            ),
            (3, Some(dec!(4.00)), Some(dec!(2.00)))
        );
        assert_eq!(
            (
                s.cellular_sample_count,
                s.cellular_median_ic50_nm,
                s.cellular_best_ic50_nm
            ),
            (4, Some(dec!(60.00)), Some(dec!(30.00)))
        );
        assert_eq!(s.biochemical_to_cellular_shift, Some(dec!(15.00)));

        let bio_only = json!({ "activities": [{ "assay_type": "B", "standard_value": "3.5" }] });
        let s2 = parse_chembl_assay_potency_split(&bio_only, None);
        assert_eq!(
            (
                s2.biochemical_median_ic50_nm,
                s2.cellular_median_ic50_nm,
                s2.biochemical_to_cellular_shift
            ),
            (Some(dec!(3.50)), None, None)
        );
    }
}
