//! Phase 8C Feature #8a pure engine: Causal 4-Factor Conviction Tree,
//! bounded discrete log-odds updates, diligence-bottleneck sensitivity
//! ranking, peer-readout what-if simulation, and `N >= 10`-gated Brier
//! Calibration Scorecard.
//!
//! Zero I/O — all scores, probabilities, and sensitivities are returned as `Decimal`.

use chrono::{DateTime, Utc};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::{PosAdjustment, TherapeuticArea};
use crate::domain::conviction::{
    CalibrationBucket, CalibrationBucketKey, CalibrationScorecardResponse, CausalFactorKey,
    CausalFactorNode, ConvictionTreeResponse, HypothesisUpdateRecord, MoaHypothesis,
    WhatIfSimulationResponse,
};
use crate::domain::research::ProgramStage;
use crate::ids::{DrugProgramId, HypothesisUpdateId, MoaHypothesisId};

/// Minimum number of resolved rubrics required before Brier metrics unlock.
pub const BRIER_MIN_REQUIRED_N: usize = 10;

/// Maximum magnitude of a single discrete log-odds update.
pub const MAX_ABS_DELTA_LOG_ODDS: Decimal = dec!(2.50);

/// Exponent weights decomposing a stage × TA prior `P0` into 4 factors whose product equals `P0`.
const WEIGHT_H_BIO: f64 = 0.35;
const WEIGHT_H_DRUG: f64 = 0.25;
const WEIGHT_H_TRIAL: f64 = 0.25;
const WEIGHT_H_REG: f64 = 0.15;

fn decimal_from_f64_dp(val: f64, dp: u32) -> Decimal {
    if !val.is_finite() {
        return Decimal::ZERO;
    }
    Decimal::from_f64_retain(val)
        .unwrap_or(Decimal::ZERO)
        .round_dp(dp)
}

/// Apply a bounded discrete log-odds update to a probability in `(0, 1)`.
///
/// Clamps `delta_log_odds` to `[-2.50, 2.50]` and clamps input/output
/// probabilities to `[0.01, 0.99]`.
pub fn apply_bounded_log_odds_update(prior_prob: Decimal, delta_log_odds: Decimal) -> Decimal {
    let p = prior_prob.to_f64().unwrap_or(0.5).clamp(0.01, 0.99);
    let delta = delta_log_odds
        .clamp(-MAX_ABS_DELTA_LOG_ODDS, MAX_ABS_DELTA_LOG_ODDS)
        .to_f64()
        .unwrap_or(0.0);
    let logit = (p / (1.0 - p)).ln() + delta;
    let post = (1.0 / (1.0 + (-logit).exp())).clamp(0.01, 0.99);
    decimal_from_f64_dp(post, 4)
}

/// Decompose a historical stage × TA base rate (0..100%) into 4 causal factor
/// prior probabilities `(h_bio, h_drug, h_trial, h_reg)` whose product equals `base_rate_pct / 100`.
pub fn decompose_base_rate_into_factors(
    base_rate_pct: Decimal,
    stage: ProgramStage,
) -> (Decimal, Decimal, Decimal, Decimal) {
    match stage {
        ProgramStage::Approved => (dec!(1.0000), dec!(1.0000), dec!(1.0000), dec!(1.0000)),
        ProgramStage::Discontinued => (dec!(0.0100), dec!(0.0100), dec!(0.0100), dec!(0.0100)),
        _ => {
            let p0 = (base_rate_pct.to_f64().unwrap_or(20.0) / 100.0).clamp(0.01, 0.99);
            let h_bio = decimal_from_f64_dp(p0.powf(WEIGHT_H_BIO).clamp(0.05, 0.98), 4);
            let h_drug = decimal_from_f64_dp(p0.powf(WEIGHT_H_DRUG).clamp(0.05, 0.98), 4);
            let h_trial = decimal_from_f64_dp(p0.powf(WEIGHT_H_TRIAL).clamp(0.05, 0.98), 4);
            let h_reg = decimal_from_f64_dp(p0.powf(WEIGHT_H_REG).clamp(0.05, 0.98), 4);
            (h_bio, h_drug, h_trial, h_reg)
        }
    }
}

/// Map a PoS calibration adjustment source string to its owning causal factor.
pub fn map_evidence_source_to_factor(source: &str) -> CausalFactorKey {
    match source {
        "target_genetics" | "preclinical_rigor" => CausalFactorKey::HBio,
        "target_safety" | "translational_matrix" => CausalFactorKey::HDrug,
        "trial_rigor" | "trial_halt" | "readout_audit" | "readout_prior_failure" => {
            CausalFactorKey::HTrial
        }
        "fda_class_safety" => CausalFactorKey::HReg,
        _ => CausalFactorKey::HTrial,
    }
}

/// Compute composite PoS percentage (`0.0` – `100.0`) from the 4 multiplicative causal factors.
pub fn composite_pos_pct_from_factors(
    h_bio: Decimal,
    h_drug: Decimal,
    h_trial: Decimal,
    h_reg: Decimal,
) -> Decimal {
    let prod = h_bio * h_drug * h_trial * h_reg * dec!(100);
    prod.clamp(dec!(0.0), dec!(100.0)).round_dp(1)
}

/// Build the 4 evaluated [`CausalFactorNode`]s with diligence-bottleneck sensitivity
/// ($\partial \text{rNPV} / \partial P(H_i) = V_{\text{unrisked}} \cdot \prod_{j \ne i} P(H_j)$).
pub fn evaluate_causal_factors(
    hypothesis: &MoaHypothesis,
    unrisked_value_usd: Option<Decimal>,
    evidence_deltas: &[(CausalFactorKey, Decimal, String)],
    is_shared_biology: bool,
) -> (Vec<CausalFactorNode>, CausalFactorKey, String) {
    let probs = [
        (CausalFactorKey::HBio, hypothesis.h_bio_prob),
        (CausalFactorKey::HDrug, hypothesis.h_drug_prob),
        (CausalFactorKey::HTrial, hypothesis.h_trial_prob),
        (CausalFactorKey::HReg, hypothesis.h_reg_prob),
    ];

    let scale_value = unrisked_value_usd
        .filter(|v| *v > Decimal::ZERO)
        .unwrap_or(dec!(100));

    let composite_prob = hypothesis.h_bio_prob
        * hypothesis.h_drug_prob
        * hypothesis.h_trial_prob
        * hypothesis.h_reg_prob;

    let mut nodes: Vec<CausalFactorNode> = probs
        .iter()
        .map(|&(key, prob)| {
            let safe_prob = prob.max(dec!(0.01));
            // Partial derivative of rNPV w.r.t. P(H_i) = V * (P / P(H_i))
            let sensitivity = (scale_value * (composite_prob / safe_prob)).round_dp(2);

            let mut delta_sum = Decimal::ZERO;
            let mut notes = Vec::new();
            for (k, d, note) in evidence_deltas {
                if *k == key {
                    delta_sum += *d;
                    if !note.trim().is_empty() {
                        notes.push(note.clone());
                    }
                }
            }

            CausalFactorNode {
                factor_key: key,
                label: key.label().to_string(),
                probability: prob.round_dp(4),
                probability_pct: (prob * dec!(100)).round_dp(1),
                evidence_delta_log_odds: delta_sum.round_dp(2),
                bottleneck_rnpv_sensitivity: sensitivity,
                is_top_bottleneck: false,
                is_shared_biology: key == CausalFactorKey::HBio && is_shared_biology,
                evidence_notes: notes,
            }
        })
        .collect();

    // Rank bottleneck by highest sensitivity (ties broken by lowest probability, then deterministic order).
    let top_idx = nodes
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            a.bottleneck_rnpv_sensitivity
                .cmp(&b.bottleneck_rnpv_sensitivity)
                .then_with(|| b.probability.cmp(&a.probability))
        })
        .map(|(i, _)| i)
        .unwrap_or(0);

    nodes[top_idx].is_top_bottleneck = true;
    let top_key = nodes[top_idx].factor_key;
    let top_pct = nodes[top_idx].probability_pct;
    let top_summary = format!(
        "{} is the top diligence bottleneck ({top_pct}% probability; highest marginal rNPV leverage).",
        top_key.label()
    );

    (nodes, top_key, top_summary)
}

/// Assemble a full [`ConvictionTreeResponse`] for a program from its hypothesis,
/// evidence PoS calibration, optional unrisked valuation, and update audit log.
#[allow(clippy::too_many_arguments)]
pub fn build_conviction_tree(
    program_id: DrugProgramId,
    hypothesis: &MoaHypothesis,
    evidence_pos_pct: Decimal,
    manual_pos_pct: Option<Decimal>,
    unrisked_value_usd: Option<Decimal>,
    adjustments: &[PosAdjustment],
    recent_updates: Vec<HypothesisUpdateRecord>,
    is_shared_biology: bool,
) -> ConvictionTreeResponse {
    let evidence_deltas: Vec<(CausalFactorKey, Decimal, String)> = adjustments
        .iter()
        .map(|adj| {
            let key = map_evidence_source_to_factor(&adj.source);
            (key, adj.delta_pp, adj.rationale.clone())
        })
        .collect();

    let (factors, top_bottleneck, top_bottleneck_summary) = evaluate_causal_factors(
        hypothesis,
        unrisked_value_usd,
        &evidence_deltas,
        is_shared_biology,
    );

    let composite_pos_pct = composite_pos_pct_from_factors(
        hypothesis.h_bio_prob,
        hypothesis.h_drug_prob,
        hypothesis.h_trial_prob,
        hypothesis.h_reg_prob,
    );

    ConvictionTreeResponse {
        program_id,
        hypothesis_id: hypothesis.id,
        composite_pos_pct,
        evidence_pos_pct,
        manual_pos_pct,
        top_bottleneck,
        top_bottleneck_summary,
        factors,
        recent_updates,
    }
}

/// Run a peer-readout what-if simulation on a [`MoaHypothesis`], returning both
/// the simulated [`WhatIfSimulationResponse`] and the updated [`MoaHypothesis`]
/// (which the caller may optionally persist).
pub fn simulate_what_if(
    hypothesis: &MoaHypothesis,
    factor_key: CausalFactorKey,
    delta_log_odds: Decimal,
    event_label: Option<&str>,
    unrisked_value_usd: Option<Decimal>,
    persist: bool,
    now: DateTime<Utc>,
) -> (WhatIfSimulationResponse, MoaHypothesis) {
    let before_pos_pct = composite_pos_pct_from_factors(
        hypothesis.h_bio_prob,
        hypothesis.h_drug_prob,
        hypothesis.h_trial_prob,
        hypothesis.h_reg_prob,
    );

    let clamped_delta = delta_log_odds.clamp(-MAX_ABS_DELTA_LOG_ODDS, MAX_ABS_DELTA_LOG_ODDS);
    let mut updated = hypothesis.clone();
    let (prior_prob, posterior_prob) = match factor_key {
        CausalFactorKey::HBio => {
            let post = apply_bounded_log_odds_update(updated.h_bio_prob, clamped_delta);
            let prior = updated.h_bio_prob;
            updated.h_bio_prob = post;
            (prior, post)
        }
        CausalFactorKey::HDrug => {
            let post = apply_bounded_log_odds_update(updated.h_drug_prob, clamped_delta);
            let prior = updated.h_drug_prob;
            updated.h_drug_prob = post;
            (prior, post)
        }
        CausalFactorKey::HTrial => {
            let post = apply_bounded_log_odds_update(updated.h_trial_prob, clamped_delta);
            let prior = updated.h_trial_prob;
            updated.h_trial_prob = post;
            (prior, post)
        }
        CausalFactorKey::HReg => {
            let post = apply_bounded_log_odds_update(updated.h_reg_prob, clamped_delta);
            let prior = updated.h_reg_prob;
            updated.h_reg_prob = post;
            (prior, post)
        }
    };
    updated.updated_at = now;

    let after_pos_pct = composite_pos_pct_from_factors(
        updated.h_bio_prob,
        updated.h_drug_prob,
        updated.h_trial_prob,
        updated.h_reg_prob,
    );
    let delta_pp = (after_pos_pct - before_pos_pct).round_dp(1);

    let (factors, _, _) = evaluate_causal_factors(
        &updated,
        unrisked_value_usd,
        &[],
        updated.target_id.is_some(),
    );

    let persisted_update = persist.then(|| HypothesisUpdateRecord {
        id: HypothesisUpdateId::new(),
        hypothesis_id: hypothesis.id,
        factor_key,
        delta_log_odds: clamped_delta.round_dp(2),
        prior_prob: prior_prob.round_dp(4),
        posterior_prob: posterior_prob.round_dp(4),
        event_label: event_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("What-if update")
            .to_string(),
        rationale: format!(
            "Applied {:+} log-odds to {} ({}% -> {}%).",
            clamped_delta.round_dp(2),
            factor_key.label(),
            (prior_prob * dec!(100)).round_dp(1),
            (posterior_prob * dec!(100)).round_dp(1),
        ),
        created_at: now,
    });

    (
        WhatIfSimulationResponse {
            hypothesis_id: hypothesis.id,
            before_pos_pct,
            after_pos_pct,
            delta_pp,
            factors,
            persisted_update,
        },
        updated,
    )
}

/// Build a default [`MoaHypothesis`] from a program's historical base rate + evidence steps.
#[allow(clippy::too_many_arguments)]
pub fn synthesize_default_hypothesis(
    program_id: DrugProgramId,
    target_id: Option<crate::ids::BiologicalTargetId>,
    action_type: Option<crate::domain::target_biology::TargetActionType>,
    disease_cluster: String,
    base_rate_pct: Decimal,
    stage: ProgramStage,
    factor_log_odds_deltas: &[(CausalFactorKey, Decimal)],
    now: DateTime<Utc>,
) -> MoaHypothesis {
    let (mut h_bio, mut h_drug, mut h_trial, mut h_reg) =
        decompose_base_rate_into_factors(base_rate_pct, stage);

    if !matches!(stage, ProgramStage::Approved | ProgramStage::Discontinued) {
        for &(key, dl) in factor_log_odds_deltas {
            match key {
                CausalFactorKey::HBio => h_bio = apply_bounded_log_odds_update(h_bio, dl),
                CausalFactorKey::HDrug => h_drug = apply_bounded_log_odds_update(h_drug, dl),
                CausalFactorKey::HTrial => h_trial = apply_bounded_log_odds_update(h_trial, dl),
                CausalFactorKey::HReg => h_reg = apply_bounded_log_odds_update(h_reg, dl),
            }
        }
    }

    MoaHypothesis {
        id: MoaHypothesisId::new(),
        program_id: Some(program_id),
        target_id,
        action_type,
        disease_cluster,
        h_bio_prob: h_bio,
        h_drug_prob: h_drug,
        h_trial_prob: h_trial,
        h_reg_prob: h_reg,
        updated_at: now,
    }
}

/// One resolved catalyst rubric observation fed into the Brier Calibration Scorecard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCalibrationSample {
    /// True if the catalyst outcome was a `Hit` (1.0), false if `Miss` (0.0).
    pub outcome_hit: bool,
    /// Locked manual PoS percentage (`0..=100`).
    pub manual_pos_pct: Option<Decimal>,
    /// Locked Tome evidence PoS percentage (`0..=100`).
    pub evidence_pos_pct: Option<Decimal>,
    pub stage: ProgramStage,
    pub therapeutic_area: TherapeuticArea,
}

fn is_pivotal_stage(stage: ProgramStage) -> bool {
    matches!(
        stage,
        ProgramStage::Phase2_3
            | ProgramStage::Phase3
            | ProgramStage::Filed
            | ProgramStage::Approved
    )
}

fn compute_bucket(
    bucket: CalibrationBucketKey,
    samples: &[&ResolvedCalibrationSample],
) -> CalibrationBucket {
    let resolved_count = samples.len();
    let is_unlocked = resolved_count >= BRIER_MIN_REQUIRED_N;

    if !is_unlocked {
        return CalibrationBucket {
            bucket,
            label: bucket.label().to_string(),
            resolved_count,
            is_unlocked: false,
            manual_brier: None,
            evidence_brier: None,
            skill_delta: None,
            hit_rate_pct: None,
        };
    }

    let n = Decimal::from(resolved_count as i64);
    let hits = samples.iter().filter(|s| s.outcome_hit).count();
    let hit_rate_pct = Some((Decimal::from(hits as i64) * dec!(100) / n).round_dp(1));

    let manual_scores: Vec<Decimal> = samples
        .iter()
        .filter_map(|s| {
            let p = s.manual_pos_pct? / dec!(100);
            let y = if s.outcome_hit {
                Decimal::ONE
            } else {
                Decimal::ZERO
            };
            let diff = p - y;
            Some(diff * diff)
        })
        .collect();
    let evidence_scores: Vec<Decimal> = samples
        .iter()
        .filter_map(|s| {
            let p = s.evidence_pos_pct? / dec!(100);
            let y = if s.outcome_hit {
                Decimal::ONE
            } else {
                Decimal::ZERO
            };
            let diff = p - y;
            Some(diff * diff)
        })
        .collect();

    let manual_brier = if manual_scores.len() >= BRIER_MIN_REQUIRED_N {
        let sum: Decimal = manual_scores.iter().copied().sum();
        Some((sum / Decimal::from(manual_scores.len() as i64)).round_dp(4))
    } else {
        None
    };

    let evidence_brier = if evidence_scores.len() >= BRIER_MIN_REQUIRED_N {
        let sum: Decimal = evidence_scores.iter().copied().sum();
        Some((sum / Decimal::from(evidence_scores.len() as i64)).round_dp(4))
    } else {
        None
    };

    let skill_delta = match (manual_brier, evidence_brier) {
        (Some(m), Some(e)) => Some((m - e).round_dp(4)),
        _ => None,
    };

    CalibrationBucket {
        bucket,
        label: bucket.label().to_string(),
        resolved_count,
        is_unlocked: true,
        manual_brier,
        evidence_brier,
        skill_delta,
        hit_rate_pct,
    }
}

/// Compute the coarse Brier Calibration Scorecard (`global`, `early`, `pivotal`,
/// `oncology`, `non_oncology`), strictly gating Brier metrics on `resolved_count >= 10`.
pub fn compute_brier_calibration_scorecard(
    samples: &[ResolvedCalibrationSample],
) -> CalibrationScorecardResponse {
    let global_refs: Vec<&ResolvedCalibrationSample> = samples.iter().collect();
    let early_refs: Vec<&ResolvedCalibrationSample> = samples
        .iter()
        .filter(|s| !is_pivotal_stage(s.stage))
        .collect();
    let pivotal_refs: Vec<&ResolvedCalibrationSample> = samples
        .iter()
        .filter(|s| is_pivotal_stage(s.stage))
        .collect();
    let onc_refs: Vec<&ResolvedCalibrationSample> = samples
        .iter()
        .filter(|s| {
            matches!(
                s.therapeutic_area,
                TherapeuticArea::Oncology | TherapeuticArea::Hematology
            )
        })
        .collect();
    let non_onc_refs: Vec<&ResolvedCalibrationSample> = samples
        .iter()
        .filter(|s| {
            !matches!(
                s.therapeutic_area,
                TherapeuticArea::Oncology | TherapeuticArea::Hematology
            )
        })
        .collect();

    let buckets = vec![
        compute_bucket(CalibrationBucketKey::Global, &global_refs),
        compute_bucket(CalibrationBucketKey::Early, &early_refs),
        compute_bucket(CalibrationBucketKey::Pivotal, &pivotal_refs),
        compute_bucket(CalibrationBucketKey::Oncology, &onc_refs),
        compute_bucket(CalibrationBucketKey::NonOncology, &non_onc_refs),
    ];

    let total_resolved = samples.len();
    CalibrationScorecardResponse {
        min_required_n: BRIER_MIN_REQUIRED_N,
        total_resolved,
        is_unlocked: total_resolved >= BRIER_MIN_REQUIRED_N,
        buckets,
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::domain::clinical_evidence::TherapeuticArea;
    use crate::ids::DrugProgramId;

    #[test]
    fn four_factor_product_and_bottleneck_ranking() {
        let hyp = MoaHypothesis {
            id: MoaHypothesisId::new(),
            program_id: Some(DrugProgramId::new()),
            target_id: None,
            action_type: None,
            disease_cluster: "oncology".into(),
            h_bio_prob: dec!(0.4000),
            h_drug_prob: dec!(0.8000),
            h_trial_prob: dec!(0.7500),
            h_reg_prob: dec!(0.9000),
            updated_at: Utc::now(),
        };
        // 0.4 * 0.8 * 0.75 * 0.9 = 0.216 -> 21.6%
        let composite = composite_pos_pct_from_factors(
            hyp.h_bio_prob,
            hyp.h_drug_prob,
            hyp.h_trial_prob,
            hyp.h_reg_prob,
        );
        assert_eq!(composite, dec!(21.6));

        let (nodes, top_key, _) = evaluate_causal_factors(&hyp, Some(dec!(1000)), &[], false);
        assert_eq!(nodes.len(), 4);
        // Lowest probability (H_bio = 0.40) has highest d(rNPV)/dP = 1000 * (0.216 / 0.40) = 540.00
        assert_eq!(top_key, CausalFactorKey::HBio);
        let bio_node = nodes
            .iter()
            .find(|n| n.factor_key == CausalFactorKey::HBio)
            .unwrap();
        assert!(bio_node.is_top_bottleneck);
        assert_eq!(bio_node.bottleneck_rnpv_sensitivity, dec!(540.00));

        // What-if positive log-odds update increases composite PoS
        let (sim, updated) = simulate_what_if(
            &hyp,
            CausalFactorKey::HBio,
            dec!(1.0),
            Some("Rival validation"),
            Some(dec!(1000)),
            true,
            Utc::now(),
        );
        assert!(sim.after_pos_pct > sim.before_pos_pct);
        assert!(updated.h_bio_prob > hyp.h_bio_prob);
        assert!(sim.persisted_update.is_some());
    }

    #[test]
    fn brier_calibration_strictly_gated_on_ten_resolved_rubrics() {
        let mut samples: Vec<ResolvedCalibrationSample> = (0..9)
            .map(|i| ResolvedCalibrationSample {
                outcome_hit: i % 2 == 0,
                manual_pos_pct: Some(dec!(50)),
                evidence_pos_pct: Some(if i % 2 == 0 { dec!(80) } else { dec!(20) }),
                stage: ProgramStage::Phase2,
                therapeutic_area: TherapeuticArea::Oncology,
            })
            .collect();

        let gated = compute_brier_calibration_scorecard(&samples);
        assert_eq!(gated.min_required_n, 10);
        assert_eq!(gated.total_resolved, 9);
        assert!(!gated.is_unlocked);
        for b in &gated.buckets {
            assert!(!b.is_unlocked);
            assert!(b.manual_brier.is_none());
            assert!(b.evidence_brier.is_none());
            assert!(b.skill_delta.is_none());
        }

        // Add 10th sample -> global, early, and oncology unlock
        samples.push(ResolvedCalibrationSample {
            outcome_hit: false,
            manual_pos_pct: Some(dec!(50)),
            evidence_pos_pct: Some(dec!(20)),
            stage: ProgramStage::Phase2,
            therapeutic_area: TherapeuticArea::Oncology,
        });
        let unlocked = compute_brier_calibration_scorecard(&samples);
        assert!(unlocked.is_unlocked);
        let global = unlocked
            .buckets
            .iter()
            .find(|b| b.bucket == CalibrationBucketKey::Global)
            .unwrap();
        assert!(global.is_unlocked);
        // Manual 50% on all 10 -> (0.5)^2 = 0.2500
        assert_eq!(global.manual_brier, Some(dec!(0.2500)));
        // Evidence 80% on hits / 20% on misses -> (0.2)^2 = 0.0400
        assert_eq!(global.evidence_brier, Some(dec!(0.0400)));
        // Skill delta = manual - evidence = +0.2100
        assert_eq!(global.skill_delta, Some(dec!(0.2100)));

        // Pivotal bucket still has 0 samples -> remains gated
        let pivotal = unlocked
            .buckets
            .iter()
            .find(|b| b.bucket == CalibrationBucketKey::Pivotal)
            .unwrap();
        assert!(!pivotal.is_unlocked);
        assert!(pivotal.manual_brier.is_none());
    }
}
