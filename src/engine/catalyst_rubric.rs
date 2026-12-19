//! Phase 8A pure engine: Pre-Catalyst Kill-Switch TPP Rubric Evaluation &
//! Goalpost-Drift Detection (Feature #8b).
//!
//! Zero I/O; exact `Decimal` comparisons.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde_json::json;

use crate::domain::catalyst_rubric::{
    CatalystKillSwitchRubric, RubricBreach, RubricEvaluation, RubricRevision, RubricVerdict,
};
use crate::domain::clinical_evidence::{
    ReadoutAnalysisPopulation, ReadoutAuditReport, TrialReadout,
};
use crate::domain::research::Catalyst;
use crate::ids::RubricRevisionId;

fn check_min_softened(old: Option<Decimal>, new: Option<Decimal>) -> bool {
    match (old, new) {
        (Some(o), Some(n)) => n < o,
        (Some(_), None) => true,
        _ => false,
    }
}

fn check_max_softened(old: Option<Decimal>, new: Option<Decimal>) -> bool {
    match (old, new) {
        (Some(o), Some(n)) => n > o,
        (Some(_), None) => true,
        _ => false,
    }
}

/// Diff an existing locked rubric against a proposed update, producing an append-only
/// [`RubricRevision`] flagging whether any hurdle was softened.
pub fn build_rubric_revision(
    existing: &CatalystKillSwitchRubric,
    updated: &CatalystKillSwitchRubric,
    catalyst: &Catalyst,
    has_readout: bool,
    now: DateTime<Utc>,
) -> Option<RubricRevision> {
    let mut changes: Vec<serde_json::Value> = Vec::new();
    let mut summary_parts: Vec<String> = Vec::new();
    let mut softened = false;

    let mut record_opt_dec =
        |field: &str, old: Option<Decimal>, new: Option<Decimal>, is_soft: bool| {
            if old != new {
                if is_soft {
                    softened = true;
                }
                summary_parts.push(format!(
                    "{field}: {} -> {}{}",
                    old.map(|d| d.to_string()).unwrap_or_else(|| "none".into()),
                    new.map(|d| d.to_string()).unwrap_or_else(|| "none".into()),
                    if is_soft { " (softened)" } else { "" }
                ));
                changes.push(json!({
                    "field": field,
                    "old": old.map(|d| d.to_string()),
                    "new": new.map(|d| d.to_string()),
                    "softened": is_soft,
                }));
            }
        };

    #[rustfmt::skip]
    let dec_fields: &[(&str, Option<Decimal>, Option<Decimal>, bool)] = &[
        ("min_delta_pp",               existing.min_delta_pp,               updated.min_delta_pp,               check_min_softened(existing.min_delta_pp, updated.min_delta_pp)),
        ("max_hr",                     existing.max_hr,                     updated.max_hr,                     check_max_softened(existing.max_hr, updated.max_hr)),
        ("max_p_value",                existing.max_p_value,                updated.max_p_value,                check_max_softened(existing.max_p_value, updated.max_p_value)),
        ("max_sae_rate_pct",           existing.max_sae_rate_pct,           updated.max_sae_rate_pct,           check_max_softened(existing.max_sae_rate_pct, updated.max_sae_rate_pct)),
        ("max_ae_discontinuation_pct", existing.max_ae_discontinuation_pct, updated.max_ae_discontinuation_pct, check_max_softened(existing.max_ae_discontinuation_pct, updated.max_ae_discontinuation_pct)),
        ("max_dropout_imbalance_pp",   existing.max_dropout_imbalance_pp,   updated.max_dropout_imbalance_pp,   check_max_softened(existing.max_dropout_imbalance_pp, updated.max_dropout_imbalance_pp)),
    ];
    for &(field, old, new, is_soft) in dec_fields {
        record_opt_dec(field, old, new, is_soft);
    }

    if existing.require_itt != updated.require_itt {
        let is_soft = existing.require_itt && !updated.require_itt;
        if is_soft {
            softened = true;
        }
        summary_parts.push(format!(
            "require_itt: {} -> {}{}",
            existing.require_itt,
            updated.require_itt,
            if is_soft { " (softened)" } else { "" }
        ));
        changes.push(json!({
            "field": "require_itt",
            "old": existing.require_itt,
            "new": updated.require_itt,
            "softened": is_soft,
        }));
    }

    if existing.action_on_hit != updated.action_on_hit
        || existing.action_on_mixed != updated.action_on_mixed
        || existing.action_on_kill != updated.action_on_kill
    {
        summary_parts.push("action bindings updated".to_string());
        changes.push(json!({
            "field": "actions",
            "old": {
                "hit": existing.action_on_hit,
                "mixed": existing.action_on_mixed,
                "kill": existing.action_on_kill,
            },
            "new": {
                "hit": updated.action_on_hit,
                "mixed": updated.action_on_mixed,
                "kill": updated.action_on_kill,
            },
            "softened": false,
        }));
    }

    if existing.notes != updated.notes && changes.is_empty() {
        summary_parts.push("notes updated".to_string());
        changes.push(json!({ "field": "notes", "softened": false }));
    }

    if changes.is_empty() {
        return None;
    }

    let days_before_catalyst = Some((catalyst.target_date - now.date_naive()).num_days());
    Some(RubricRevision {
        id: RubricRevisionId::new(),
        rubric_id: existing.id,
        catalyst_id: existing.catalyst_id,
        changed_at: now,
        summary: summary_parts.join("; "),
        softened_threshold: softened,
        days_before_catalyst,
        post_readout: has_readout,
        diff_json: serde_json::to_string(&changes).unwrap_or_else(|_| "[]".to_string()),
    })
}

/// Detect goalpost drift: threshold softening occurring within 30 days of catalyst
/// or after a readout has already landed.
pub fn detect_goalpost_drift(revisions: &[RubricRevision]) -> (bool, Vec<String>) {
    let mut reasons = Vec::new();
    for rev in revisions {
        if !rev.softened_threshold {
            continue;
        }
        if rev.post_readout {
            reasons.push(format!(
                "Post-readout threshold softening on {}: {}",
                rev.changed_at.format("%Y-%m-%d"),
                rev.summary
            ));
        } else if rev.days_before_catalyst.is_some_and(|d| d <= 30) {
            reasons.push(format!(
                "Late threshold softening ({}d before catalyst): {}",
                rev.days_before_catalyst.unwrap_or(0),
                rev.summary
            ));
        }
    }
    (!reasons.is_empty(), reasons)
}

/// Deterministically evaluate a locked Kill-Switch TPP rubric against a linked readout
/// and its revision history.
pub fn evaluate_catalyst_rubric(
    rubric: &CatalystKillSwitchRubric,
    revisions: &[RubricRevision],
    readout_with_audit: Option<(&TrialReadout, &ReadoutAuditReport)>,
) -> RubricEvaluation {
    let (goalpost_drift_detected, drift_reasons) = detect_goalpost_drift(revisions);

    let Some((readout, audit)) = readout_with_audit else {
        return RubricEvaluation {
            verdict: RubricVerdict::Pending,
            readout_id: None,
            readout_title: None,
            breaches: Vec::new(),
            goalpost_drift_detected,
            drift_reasons,
        };
    };

    let mut breaches = Vec::new();

    if readout.primary_endpoint_met == Some(false) {
        breaches.push(RubricBreach {
            metric: "Primary Endpoint".into(),
            threshold: "Primary endpoint met".into(),
            observed: "Missed".into(),
            detail: "Primary endpoint reported as not met.".into(),
            severity: "critical".into(),
        });
    }

    if let Some(max_p) = rubric.max_p_value {
        if readout.p_value_is_nominal {
            breaches.push(RubricBreach {
                metric: "Alpha / Multiplicity".into(),
                threshold: format!("p <= {max_p} (adjusted)"),
                observed: format!(
                    "nominal p = {}",
                    readout
                        .p_value
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "n/a".into())
                ),
                detail: "Reported p-value is nominal / unadjusted.".into(),
                severity: "critical".into(),
            });
        } else if let Some(actual_p) = readout.p_value
            && actual_p > max_p
        {
            breaches.push(RubricBreach {
                metric: "p-value".into(),
                threshold: format!("p <= {max_p}"),
                observed: format!("p = {actual_p}"),
                detail: format!("Observed p={actual_p} exceeds locked bar {max_p}."),
                severity: "critical".into(),
            });
        }
    }

    if let (Some(max_hr), Some(actual_hr)) = (rubric.max_hr, readout.hazard_ratio)
        && actual_hr > max_hr
    {
        breaches.push(RubricBreach {
            metric: "Hazard Ratio".into(),
            threshold: format!("HR <= {max_hr}"),
            observed: format!("HR = {actual_hr}"),
            detail: format!("Observed HR={actual_hr} exceeds locked bar {max_hr}."),
            severity: "critical".into(),
        });
    }

    if let Some(min_delta) = rubric.min_delta_pp
        && let Some(ref pe) = audit.power_estimate
        && pe.observed_effect < min_delta
    {
        breaches.push(RubricBreach {
            metric: "Effect Delta".into(),
            threshold: format!(">= {min_delta}"),
            observed: format!("{}", pe.observed_effect),
            detail: format!(
                "Observed effect {} fell short of locked hurdle {min_delta}.",
                pe.observed_effect
            ),
            severity: "critical".into(),
        });
    }

    if rubric.require_itt && readout.analysis_population != ReadoutAnalysisPopulation::Itt {
        let severity = match readout.analysis_population {
            ReadoutAnalysisPopulation::PostHocSubgroup | ReadoutAnalysisPopulation::PerProtocol => {
                "critical"
            }
            _ => "warning",
        };
        breaches.push(RubricBreach {
            metric: "Analysis Population".into(),
            threshold: "ITT required".into(),
            observed: readout.analysis_population.as_str().to_string(),
            detail: format!(
                "Readout reported on '{}' instead of pre-specified ITT.",
                readout.analysis_population.as_str()
            ),
            severity: severity.into(),
        });
    }

    let max_tx_sae = readout
        .arms
        .iter()
        .filter(|a| !a.is_control)
        .filter_map(|a| a.sae_rate_pct)
        .max();
    if let (Some(max_sae), Some(actual_sae)) = (rubric.max_sae_rate_pct, max_tx_sae)
        && actual_sae > max_sae
    {
        breaches.push(RubricBreach {
            metric: "SAE Rate".into(),
            threshold: format!("<= {max_sae}%"),
            observed: format!("{actual_sae}%"),
            detail: format!("Treatment SAE rate {actual_sae}% breached {max_sae}% ceiling."),
            severity: "critical".into(),
        });
    }

    let max_tx_ae_disc = readout
        .arms
        .iter()
        .filter(|a| !a.is_control)
        .filter_map(|a| a.ae_discontinuation_pct)
        .max();
    if let (Some(max_disc), Some(actual_disc)) = (rubric.max_ae_discontinuation_pct, max_tx_ae_disc)
        && actual_disc > max_disc
    {
        breaches.push(RubricBreach {
            metric: "AE Discontinuation".into(),
            threshold: format!("<= {max_disc}%"),
            observed: format!("{actual_disc}%"),
            detail: format!(
                "Treatment AE discontinuation {actual_disc}% breached {max_disc}% ceiling."
            ),
            severity: "critical".into(),
        });
    }

    if let (Some(max_imb), Some(actual_imb)) =
        (rubric.max_dropout_imbalance_pp, audit.dropout_imbalance_pp)
        && actual_imb > max_imb
    {
        breaches.push(RubricBreach {
            metric: "Dropout Imbalance".into(),
            threshold: format!("<= {max_imb}pp"),
            observed: format!("{actual_imb}pp"),
            detail: format!("Arm dropout imbalance {actual_imb}pp breached {max_imb}pp ceiling."),
            severity: "warning".into(),
        });
    }

    let has_critical = breaches.iter().any(|b| b.severity == "critical");
    let verdict = if has_critical {
        RubricVerdict::KillSwitchTripped
    } else if !breaches.is_empty() {
        RubricVerdict::MixedBoundary
    } else {
        RubricVerdict::ThesisConfirmed
    };

    RubricEvaluation {
        verdict,
        readout_id: Some(readout.id),
        readout_title: Some(readout.title.clone()),
        breaches,
        goalpost_drift_detected,
        drift_reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::clinical_evidence::{ReadoutArmResult, ReadoutEndpointType, ReadoutSource};
    use crate::domain::research::{CatalystImpact, CatalystOutcome, CatalystType, DatePrecision};
    use crate::engine::clinical_evidence::audit_trial_readout;
    use crate::ids::{AssetId, CatalystId, CatalystRubricId, ClinicalTrialId, TrialReadoutId};
    use chrono::NaiveDate;
    use rust_decimal::dec;

    fn sample_rubric() -> CatalystKillSwitchRubric {
        let now = Utc::now();
        CatalystKillSwitchRubric {
            id: CatalystRubricId::new(),
            catalyst_id: CatalystId::new(),
            asset_id: AssetId::new(),
            program_id: None,
            trial_id: None,
            min_delta_pp: Some(dec!(15)),
            max_hr: Some(dec!(0.75)),
            max_p_value: Some(dec!(0.05)),
            require_itt: true,
            max_sae_rate_pct: Some(dec!(10)),
            max_ae_discontinuation_pct: Some(dec!(12)),
            max_dropout_imbalance_pp: Some(dec!(8)),
            action_on_hit: "Add to full weight".into(),
            action_on_mixed: "Trim 50%".into(),
            action_on_kill: "Exit immediately".into(),
            locked_manual_pos_pct: Some(dec!(40)),
            locked_evidence_pos_pct: Some(dec!(38.5)),
            notes: String::new(),
            locked_at: now,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn late_threshold_softening_triggers_goalpost_drift() {
        let orig = sample_rubric();
        let mut softened = orig.clone();
        softened.max_hr = Some(dec!(0.85)); // softened from 0.75 -> 0.85

        let now = NaiveDate::from_ymd_opt(2026, 6, 15)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc();
        let cat = Catalyst {
            id: orig.catalyst_id,
            asset_id: orig.asset_id,
            program_id: None,
            trial_id: None,
            title: "Ph3 OS readout".into(),
            catalyst_type: CatalystType::Phase3Readout,
            date_precision: DatePrecision::Exact,
            target_date: NaiveDate::from_ymd_opt(2026, 6, 30).unwrap(),
            date_label: "2026-06-30".into(),
            impact: CatalystImpact::Binary,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        let rev = build_rubric_revision(&orig, &softened, &cat, false, now).expect("revision");
        assert!(rev.softened_threshold);
        assert_eq!(rev.days_before_catalyst, Some(15));
        let eval = evaluate_catalyst_rubric(&softened, &[rev], None);
        assert!(eval.goalpost_drift_detected);
        assert_eq!(eval.verdict, RubricVerdict::Pending);
    }

    #[test]
    fn breached_hr_and_post_hoc_trips_kill_switch() {
        let mut rubric = sample_rubric();
        rubric.min_delta_pp = None;
        let now = Utc::now();
        let readout = TrialReadout {
            id: TrialReadoutId::new(),
            trial_id: ClinicalTrialId::new(),
            asset_id: rubric.asset_id,
            program_id: None,
            title: "Topline".into(),
            readout_date: None,
            source: ReadoutSource::PressRelease,
            source_url: None,
            is_interim: false,
            primary_endpoint_name: "OS".into(),
            endpoint_type: ReadoutEndpointType::TimeToEvent,
            analysis_population: ReadoutAnalysisPopulation::PostHocSubgroup,
            effect_size_label: "HR 0.82".into(),
            hazard_ratio: Some(dec!(0.82)),
            ci_lower: Some(dec!(0.68)),
            ci_upper: Some(dec!(0.98)),
            p_value: Some(dec!(0.04)),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(true),
            arms: vec![
                ReadoutArmResult {
                    arm_name: "Drug".into(),
                    is_control: false,
                    enrolled_n: Some(150),
                    analyzed_n: Some(150),
                    sae_rate_pct: Some(dec!(14)),
                    ..Default::default()
                },
                ReadoutArmResult {
                    arm_name: "Placebo".into(),
                    is_control: true,
                    enrolled_n: Some(150),
                    analyzed_n: Some(150),
                    ..Default::default()
                },
            ],
            raw_notes: String::new(),
            created_at: now,
            updated_at: now,
        };
        let audit = audit_trial_readout(&readout);
        let eval = evaluate_catalyst_rubric(&rubric, &[], Some((&readout, &audit)));
        assert_eq!(eval.verdict, RubricVerdict::KillSwitchTripped);
        assert!(eval.breaches.iter().any(|b| b.metric == "Hazard Ratio"));
        assert!(
            eval.breaches
                .iter()
                .any(|b| b.metric == "Analysis Population")
        );
        assert!(eval.breaches.iter().any(|b| b.metric == "SAE Rate"));
    }
}
