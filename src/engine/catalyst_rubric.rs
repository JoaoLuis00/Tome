use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde_json::json;

use crate::domain::catalyst_rubric::{
    CatalystKillSwitchRubric, RubricBreach, RubricEvaluation, RubricRevision, RubricVerdict::*,
};
use crate::domain::clinical_evidence::{
    ReadoutAnalysisPopulation::*, ReadoutAuditReport, TrialReadout,
};
use crate::domain::research::Catalyst;
use crate::engine::math::pick;
use crate::ids::RubricRevisionId;

/// Diff an existing locked rubric against a proposed update, producing a [`RubricRevision`].
pub fn build_rubric_revision(
    ex: &CatalystKillSwitchRubric,
    up: &CatalystKillSwitchRubric,
    cat: &Catalyst,
    has_ro: bool,
    now: DateTime<Utc>,
) -> Option<RubricRevision> {
    let (mut chg, mut sum, mut soft) = (Vec::new(), Vec::new(), false);
    let is_sf = |o: Option<Decimal>, n: Option<Decimal>, is_min: bool| match (o, n) {
        (Some(a), Some(b)) => pick(is_min, b < a, b > a),
        (Some(_), None) => true,
        _ => false,
    };
    let fmt = |v: Option<Decimal>| v.map_or_else(|| "none".into(), |d| d.to_string());

    for (f, o, n, is_min) in [
        ("min_delta_pp", ex.min_delta_pp, up.min_delta_pp, true),
        ("max_hr", ex.max_hr, up.max_hr, false),
        ("max_p_value", ex.max_p_value, up.max_p_value, false),
        (
            "max_sae_rate_pct",
            ex.max_sae_rate_pct,
            up.max_sae_rate_pct,
            false,
        ),
        (
            "max_ae_discontinuation_pct",
            ex.max_ae_discontinuation_pct,
            up.max_ae_discontinuation_pct,
            false,
        ),
        (
            "max_dropout_imbalance_pp",
            ex.max_dropout_imbalance_pp,
            up.max_dropout_imbalance_pp,
            false,
        ),
    ] {
        if o != n {
            let s = is_sf(o, n, is_min);
            soft |= s;
            sum.push(format!(
                "{f}: {} -> {}{}",
                fmt(o),
                fmt(n),
                pick(s, " (softened)", "")
            ));
            chg.push(json!({ "field": f, "old": o.map(|d| d.to_string()), "new": n.map(|d| d.to_string()), "softened": s }));
        }
    }
    if ex.require_itt != up.require_itt {
        let s = ex.require_itt && !up.require_itt;
        soft |= s;
        sum.push(format!(
            "require_itt: {} -> {}{}",
            ex.require_itt,
            up.require_itt,
            pick(s, " (softened)", "")
        ));
        chg.push(json!({ "field": "require_itt", "old": ex.require_itt, "new": up.require_itt, "softened": s }));
    }
    if (ex.action_on_hit != up.action_on_hit)
        || (ex.action_on_mixed != up.action_on_mixed)
        || (ex.action_on_kill != up.action_on_kill)
    {
        sum.push("action bindings updated".into());
        chg.push(json!({
            "field": "actions",
            "old": { "hit": ex.action_on_hit, "mixed": ex.action_on_mixed, "kill": ex.action_on_kill },
            "new": { "hit": up.action_on_hit, "mixed": up.action_on_mixed, "kill": up.action_on_kill }, "softened": false,
        }));
    }
    if ex.notes != up.notes && chg.is_empty() {
        sum.push("notes updated".into());
        chg.push(json!({ "field": "notes", "softened": false }));
    }
    if chg.is_empty() {
        return None;
    }

    Some(RubricRevision {
        id: RubricRevisionId::new(),
        rubric_id: ex.id,
        catalyst_id: ex.catalyst_id,
        changed_at: now,
        summary: sum.join("; "),
        softened_threshold: soft,
        days_before_catalyst: Some((cat.target_date - now.date_naive()).num_days()),
        post_readout: has_ro,
        diff_json: serde_json::to_string(&chg).unwrap_or_else(|_| "[]".into()),
    })
}

/// Detect goalpost drift: threshold softening within 30d of catalyst or post-readout.
pub fn detect_goalpost_drift(revs: &[RubricRevision]) -> (bool, Vec<String>) {
    let reasons: Vec<_> = revs
        .iter()
        .filter(|r| r.softened_threshold)
        .filter_map(|r| {
            if r.post_readout {
                Some(format!(
                    "Post-readout threshold softening on {}: {}",
                    r.changed_at.format("%Y-%m-%d"),
                    r.summary
                ))
            } else if r.days_before_catalyst.is_some_and(|d| d <= 30) {
                Some(format!(
                    "Late threshold softening ({}d before catalyst): {}",
                    r.days_before_catalyst.unwrap_or(0),
                    r.summary
                ))
            } else {
                None
            }
        })
        .collect();
    (!reasons.is_empty(), reasons)
}

/// Deterministically evaluate a locked Kill-Switch TPP rubric against a linked readout.
pub fn evaluate_catalyst_rubric(
    rubric: &CatalystKillSwitchRubric,
    revs: &[RubricRevision],
    ro_audit: Option<(&TrialReadout, &ReadoutAuditReport)>,
) -> RubricEvaluation {
    let (drift, drift_reasons) = detect_goalpost_drift(revs);
    let Some((ro, au)) = ro_audit else {
        return RubricEvaluation {
            verdict: Pending,
            readout_id: None,
            readout_title: None,
            breaches: Vec::new(),
            goalpost_drift_detected: drift,
            drift_reasons,
        };
    };
    let mut breaches = Vec::new();
    let mut push = |m: &str, th: String, ob: String, det: String, sev: &str| {
        breaches.push(RubricBreach {
            metric: m.into(),
            threshold: th,
            observed: ob,
            detail: det,
            severity: sev.into(),
        });
    };
    if ro.primary_endpoint_met == Some(false) {
        push(
            "Primary Endpoint",
            "Primary endpoint met".into(),
            "Missed".into(),
            "Primary endpoint reported as not met.".into(),
            "critical",
        );
    }
    if let Some(mp) = rubric.max_p_value {
        if ro.p_value_is_nominal {
            let ps = ro.p_value.map_or_else(|| "n/a".into(), |v| v.to_string());
            push(
                "Alpha / Multiplicity",
                format!("p <= {mp} (adjusted)"),
                format!("nominal p = {ps}"),
                "Reported p-value is nominal / unadjusted.".into(),
                "critical",
            );
        } else if let Some(ap) = ro.p_value.filter(|&p| p > mp) {
            push(
                "p-value",
                format!("p <= {mp}"),
                format!("p = {ap}"),
                format!("Observed p={ap} exceeds locked bar {mp}."),
                "critical",
            );
        }
    }
    if let (Some(mh), Some(ah)) = (rubric.max_hr, ro.hazard_ratio)
        && ah > mh
    {
        push(
            "Hazard Ratio",
            format!("HR <= {mh}"),
            format!("HR = {ah}"),
            format!("Observed HR={ah} exceeds locked bar {mh}."),
            "critical",
        );
    }
    if let Some(md) = rubric.min_delta_pp
        && let Some(ref pe) = au.power_estimate
        && pe.observed_effect < md
    {
        let oe = pe.observed_effect;
        push(
            "Effect Delta",
            format!(">= {md}"),
            format!("{oe}"),
            format!("Observed effect {oe} fell short of locked hurdle {md}."),
            "critical",
        );
    }
    if rubric.require_itt && ro.analysis_population != Itt {
        let (ap, sev) = (
            ro.analysis_population.as_str(),
            pick(
                matches!(ro.analysis_population, PostHocSubgroup | PerProtocol),
                "critical",
                "warning",
            ),
        );
        push(
            "Analysis Population",
            "ITT required".into(),
            ap.into(),
            format!("Readout reported on '{ap}' instead of pre-specified ITT."),
            sev,
        );
    }
    let max_arm =
        |f: fn(&crate::domain::clinical_evidence::ReadoutArmResult) -> Option<Decimal>| {
            ro.arms.iter().filter(|a| !a.is_control).filter_map(f).max()
        };
    if let (Some(ms), Some(act)) = (rubric.max_sae_rate_pct, max_arm(|a| a.sae_rate_pct))
        && act > ms
    {
        push(
            "SAE Rate",
            format!("<= {ms}%"),
            format!("{act}%"),
            format!("Treatment SAE rate {act}% breached {ms}% ceiling."),
            "critical",
        );
    }
    if let (Some(md), Some(act)) = (
        rubric.max_ae_discontinuation_pct,
        max_arm(|a| a.ae_discontinuation_pct),
    ) && act > md
    {
        push(
            "AE Discontinuation",
            format!("<= {md}%"),
            format!("{act}%"),
            format!("Treatment AE discontinuation {act}% breached {md}% ceiling."),
            "critical",
        );
    }
    if let (Some(mi), Some(ai)) = (rubric.max_dropout_imbalance_pp, au.dropout_imbalance_pp)
        && ai > mi
    {
        push(
            "Dropout Imbalance",
            format!("<= {mi}pp"),
            format!("{ai}pp"),
            format!("Arm dropout imbalance {ai}pp breached {mi}pp ceiling."),
            "warning",
        );
    }
    let verdict = if breaches.iter().any(|b| b.severity == "critical") {
        KillSwitchTripped
    } else if !breaches.is_empty() {
        MixedBoundary
    } else {
        ThesisConfirmed
    };
    RubricEvaluation {
        verdict,
        readout_id: Some(ro.id),
        readout_title: Some(ro.title.clone()),
        breaches,
        goalpost_drift_detected: drift,
        drift_reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::clinical_evidence::{ReadoutArmResult, ReadoutEndpointType, ReadoutSource};
    use crate::domain::research::{CatalystType, DatePrecision};
    use crate::engine::clinical_evidence::audit_trial_readout;
    use crate::engine::test_fixtures::{catalyst, ymd};
    use crate::ids::{AssetId, CatalystId, CatalystRubricId, ClinicalTrialId, TrialReadoutId};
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
        let (orig, now) = (
            sample_rubric(),
            ymd(2026, 6, 15).and_hms_opt(12, 0, 0).unwrap().and_utc(),
        );
        let soft = CatalystKillSwitchRubric {
            max_hr: Some(dec!(0.85)),
            ..orig.clone()
        };
        let cat = Catalyst {
            id: orig.catalyst_id,
            date_precision: DatePrecision::Exact,
            ..catalyst(orig.asset_id, "Ph3 OS readout", ymd(2026, 6, 30))
        };
        let _ = CatalystType::Phase3Readout;
        let rev = build_rubric_revision(&orig, &soft, &cat, false, now).unwrap();
        let eval = evaluate_catalyst_rubric(&soft, std::slice::from_ref(&rev), None);
        assert!(
            rev.softened_threshold
                && rev.days_before_catalyst == Some(15)
                && eval.goalpost_drift_detected
                && eval.verdict == Pending
        );
    }

    #[test]
    fn breached_hr_and_post_hoc_trips_kill_switch() {
        let (rubric, now) = (
            CatalystKillSwitchRubric {
                min_delta_pp: None,
                ..sample_rubric()
            },
            Utc::now(),
        );
        let ro = TrialReadout {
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
            analysis_population: PostHocSubgroup,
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
        let eval = evaluate_catalyst_rubric(&rubric, &[], Some((&ro, &audit_trial_readout(&ro))));
        assert!(
            eval.verdict == KillSwitchTripped
                && ["Hazard Ratio", "Analysis Population", "SAE Rate"]
                    .iter()
                    .all(|m| eval.breaches.iter().any(|b| b.metric == *m))
        );
    }
}
