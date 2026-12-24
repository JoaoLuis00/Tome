use chrono::{DateTime, Utc};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::{PosAdjustment, TherapeuticArea};
use crate::domain::conviction::{
    CalibrationBucket,
    CalibrationBucketKey::{self, *},
    CalibrationScorecardResponse,
    CausalFactorKey::{self, *},
    CausalFactorNode, ConvictionTreeResponse, HypothesisUpdateRecord, MoaHypothesis,
    WhatIfSimulationResponse,
};
use crate::domain::research::ProgramStage::{self, *};
use crate::engine::math::pick;
use crate::ids::{DrugProgramId, HypothesisUpdateId, MoaHypothesisId};

pub const BRIER_MIN_REQUIRED_N: usize = 10;
pub const MAX_ABS_DELTA_LOG_ODDS: Decimal = dec!(2.50);
const Z: Decimal = Decimal::ZERO;

fn dec_ret(v: f64, dp: u32) -> Decimal {
    if !v.is_finite() {
        Z
    } else {
        Decimal::from_f64_retain(v).unwrap_or(Z).round_dp(dp)
    }
}

/// Apply a bounded discrete log-odds update to a probability in `(0, 1)`.
pub fn apply_bounded_log_odds_update(prior_prob: Decimal, delta_log_odds: Decimal) -> Decimal {
    let p = prior_prob.to_f64().unwrap_or(0.5).clamp(0.01, 0.99);
    let d = delta_log_odds
        .clamp(-MAX_ABS_DELTA_LOG_ODDS, MAX_ABS_DELTA_LOG_ODDS)
        .to_f64()
        .unwrap_or(0.0);
    let logit = (p / (1.0 - p)).ln() + d;
    dec_ret((1.0 / (1.0 + (-logit).exp())).clamp(0.01, 0.99), 4)
}

/// Decompose a historical stage × TA base rate (0..100%) into 4 causal factor prior probabilities.
pub fn decompose_base_rate_into_factors(
    base_rate_pct: Decimal,
    stage: ProgramStage,
) -> (Decimal, Decimal, Decimal, Decimal) {
    match stage {
        Approved => (dec!(1.0000), dec!(1.0000), dec!(1.0000), dec!(1.0000)),
        Discontinued => (dec!(0.0100), dec!(0.0100), dec!(0.0100), dec!(0.0100)),
        _ => {
            let p0 = (base_rate_pct.to_f64().unwrap_or(20.0) / 100.0).clamp(0.01, 0.99);
            let f = |w: f64| dec_ret(p0.powf(w).clamp(0.05, 0.98), 4);
            (f(0.35), f(0.25), f(0.25), f(0.15))
        }
    }
}

/// Map a PoS calibration adjustment source string to its owning causal factor.
pub fn map_evidence_source_to_factor(source: &str) -> CausalFactorKey {
    match source {
        "target_genetics" | "preclinical_rigor" => HBio,
        "target_safety" | "translational_matrix" => HDrug,
        "fda_class_safety" => HReg,
        _ => HTrial,
    }
}

/// Compute composite PoS percentage (`0.0`–`100.0`) from the 4 multiplicative causal factors.
pub fn composite_pos_pct_from_factors(
    hb: Decimal,
    hd: Decimal,
    ht: Decimal,
    hr: Decimal,
) -> Decimal {
    (hb * hd * ht * hr * dec!(100))
        .clamp(dec!(0.0), dec!(100.0))
        .round_dp(1)
}

fn factor_mut(h: &mut MoaHypothesis, k: CausalFactorKey) -> &mut Decimal {
    match k {
        HBio => &mut h.h_bio_prob,
        HDrug => &mut h.h_drug_prob,
        HTrial => &mut h.h_trial_prob,
        HReg => &mut h.h_reg_prob,
    }
}

/// Build the 4 evaluated [`CausalFactorNode`]s with diligence-bottleneck sensitivity.
pub fn evaluate_causal_factors(
    h: &MoaHypothesis,
    unrisked_usd: Option<Decimal>,
    ev_deltas: &[(CausalFactorKey, Decimal, String)],
    is_shared_bio: bool,
) -> (Vec<CausalFactorNode>, CausalFactorKey, String) {
    let (scale, comp) = (
        unrisked_usd.filter(|&v| v > Z).unwrap_or(dec!(100)),
        h.h_bio_prob * h.h_drug_prob * h.h_trial_prob * h.h_reg_prob,
    );
    let mut nodes: Vec<_> = [
        (HBio, h.h_bio_prob),
        (HDrug, h.h_drug_prob),
        (HTrial, h.h_trial_prob),
        (HReg, h.h_reg_prob),
    ]
    .into_iter()
    .map(|(k, p)| {
        let (mut dsum, mut notes) = (Z, Vec::new());
        for (_, d, n) in ev_deltas.iter().filter(|(ek, _, _)| *ek == k) {
            dsum += *d;
            if !n.trim().is_empty() {
                notes.push(n.clone());
            }
        }
        CausalFactorNode {
            factor_key: k,
            label: k.label().into(),
            probability: p.round_dp(4),
            probability_pct: (p * dec!(100)).round_dp(1),
            evidence_delta_log_odds: dsum.round_dp(2),
            bottleneck_rnpv_sensitivity: (scale * (comp / p.max(dec!(0.01)))).round_dp(2),
            is_top_bottleneck: false,
            is_shared_biology: k == HBio && is_shared_bio,
            evidence_notes: notes,
        }
    })
    .collect();

    let top = nodes
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            a.bottleneck_rnpv_sensitivity
                .cmp(&b.bottleneck_rnpv_sensitivity)
                .then_with(|| b.probability.cmp(&a.probability))
        })
        .map_or(0, |(i, _)| i);
    nodes[top].is_top_bottleneck = true;
    let (tk, tp, tl) = (
        nodes[top].factor_key,
        nodes[top].probability_pct,
        nodes[top].factor_key.label(),
    );
    (
        nodes,
        tk,
        format!(
            "{tl} is the top diligence bottleneck ({tp}% probability; highest marginal rNPV leverage)."
        ),
    )
}

/// Assemble a full [`ConvictionTreeResponse`] for a program.
#[allow(clippy::too_many_arguments)]
pub fn build_conviction_tree(
    program_id: DrugProgramId,
    h: &MoaHypothesis,
    evidence_pos_pct: Decimal,
    manual_pos_pct: Option<Decimal>,
    unrisked_usd: Option<Decimal>,
    adjs: &[PosAdjustment],
    recent_updates: Vec<HypothesisUpdateRecord>,
    is_shared_bio: bool,
) -> ConvictionTreeResponse {
    let deltas: Vec<_> = adjs
        .iter()
        .map(|a| {
            (
                map_evidence_source_to_factor(&a.source),
                a.delta_pp,
                a.rationale.clone(),
            )
        })
        .collect();
    let (factors, top_bottleneck, top_bottleneck_summary) =
        evaluate_causal_factors(h, unrisked_usd, &deltas, is_shared_bio);
    ConvictionTreeResponse {
        program_id,
        hypothesis_id: h.id,
        composite_pos_pct: composite_pos_pct_from_factors(
            h.h_bio_prob,
            h.h_drug_prob,
            h.h_trial_prob,
            h.h_reg_prob,
        ),
        evidence_pos_pct,
        manual_pos_pct,
        top_bottleneck,
        top_bottleneck_summary,
        factors,
        recent_updates,
    }
}

/// Run a peer-readout what-if simulation on a [`MoaHypothesis`].
pub fn simulate_what_if(
    h: &MoaHypothesis,
    fk: CausalFactorKey,
    dlo: Decimal,
    ev_lbl: Option<&str>,
    unrisked_usd: Option<Decimal>,
    persist: bool,
    now: DateTime<Utc>,
) -> (WhatIfSimulationResponse, MoaHypothesis) {
    let before =
        composite_pos_pct_from_factors(h.h_bio_prob, h.h_drug_prob, h.h_trial_prob, h.h_reg_prob);
    let cd = dlo.clamp(-MAX_ABS_DELTA_LOG_ODDS, MAX_ABS_DELTA_LOG_ODDS);
    let mut upd = h.clone();
    let slot = factor_mut(&mut upd, fk);
    let (prior, post) = (*slot, apply_bounded_log_odds_update(*slot, cd));
    *slot = post;
    upd.updated_at = now;
    let after = composite_pos_pct_from_factors(
        upd.h_bio_prob,
        upd.h_drug_prob,
        upd.h_trial_prob,
        upd.h_reg_prob,
    );
    let (factors, _, _) = evaluate_causal_factors(&upd, unrisked_usd, &[], upd.target_id.is_some());
    let pu = persist.then(|| {
        let (cd2, lbl, pp, qp) = (
            cd.round_dp(2),
            fk.label(),
            (prior * dec!(100)).round_dp(1),
            (post * dec!(100)).round_dp(1),
        );
        HypothesisUpdateRecord {
            id: HypothesisUpdateId::new(),
            hypothesis_id: h.id,
            factor_key: fk,
            delta_log_odds: cd2,
            prior_prob: prior.round_dp(4),
            posterior_prob: post.round_dp(4),
            event_label: ev_lbl
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("What-if update")
                .into(),
            rationale: format!("Applied {cd2:+} log-odds to {lbl} ({pp}% -> {qp}%)."),
            created_at: now,
        }
    });
    (
        WhatIfSimulationResponse {
            hypothesis_id: h.id,
            before_pos_pct: before,
            after_pos_pct: after,
            delta_pp: (after - before).round_dp(1),
            factors,
            persisted_update: pu,
        },
        upd,
    )
}

/// Build a default [`MoaHypothesis`] from a program's historical base rate and evidence steps.
#[allow(clippy::too_many_arguments)]
pub fn synthesize_default_hypothesis(
    program_id: DrugProgramId,
    target_id: Option<crate::ids::BiologicalTargetId>,
    action_type: Option<crate::domain::target_biology::TargetActionType>,
    disease_cluster: String,
    base_rate_pct: Decimal,
    stage: ProgramStage,
    deltas: &[(CausalFactorKey, Decimal)],
    now: DateTime<Utc>,
) -> MoaHypothesis {
    let (hb, hd, ht, hr) = decompose_base_rate_into_factors(base_rate_pct, stage);
    let mut hyp = MoaHypothesis {
        id: MoaHypothesisId::new(),
        program_id: Some(program_id),
        target_id,
        action_type,
        disease_cluster,
        h_bio_prob: hb,
        h_drug_prob: hd,
        h_trial_prob: ht,
        h_reg_prob: hr,
        updated_at: now,
    };
    if !matches!(stage, Approved | Discontinued) {
        for &(k, dl) in deltas {
            let s = factor_mut(&mut hyp, k);
            *s = apply_bounded_log_odds_update(*s, dl);
        }
    }
    hyp
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCalibrationSample {
    pub outcome_hit: bool,
    pub manual_pos_pct: Option<Decimal>,
    pub evidence_pos_pct: Option<Decimal>,
    pub stage: ProgramStage,
    pub therapeutic_area: TherapeuticArea,
}

fn comp_bkt(
    bucket: CalibrationBucketKey,
    samples: &[&ResolvedCalibrationSample],
) -> CalibrationBucket {
    let n = samples.len();
    if n < BRIER_MIN_REQUIRED_N {
        return CalibrationBucket {
            bucket,
            label: bucket.label().into(),
            resolved_count: n,
            is_unlocked: false,
            manual_brier: None,
            evidence_brier: None,
            skill_delta: None,
            hit_rate_pct: None,
        };
    }
    let hits = samples.iter().filter(|s| s.outcome_hit).count();
    let brier = |gp: fn(&ResolvedCalibrationSample) -> Option<Decimal>| -> Option<Decimal> {
        let sc: Vec<_> = samples
            .iter()
            .filter_map(|s| {
                let d = gp(s)? / dec!(100) - pick(s.outcome_hit, Decimal::ONE, Z);
                Some(d * d)
            })
            .collect();
        (sc.len() >= BRIER_MIN_REQUIRED_N).then(|| {
            (sc.iter().copied().sum::<Decimal>() / Decimal::from(sc.len() as i64)).round_dp(4)
        })
    };
    let (mb, eb) = (brier(|s| s.manual_pos_pct), brier(|s| s.evidence_pos_pct));
    CalibrationBucket {
        bucket,
        label: bucket.label().into(),
        resolved_count: n,
        is_unlocked: true,
        manual_brier: mb,
        evidence_brier: eb,
        skill_delta: mb.zip(eb).map(|(m, e)| (m - e).round_dp(4)),
        hit_rate_pct: Some(
            (Decimal::from(hits as i64) * dec!(100) / Decimal::from(n as i64)).round_dp(1),
        ),
    }
}

/// Compute the coarse Brier Calibration Scorecard gated on `resolved_count >= 10`.
pub fn compute_brier_calibration_scorecard(
    samples: &[ResolvedCalibrationSample],
) -> CalibrationScorecardResponse {
    let is_piv = |s| matches!(s, Phase2_3 | Phase3 | Filed | Approved);
    let is_onc = |t| matches!(t, TherapeuticArea::Oncology | TherapeuticArea::Hematology);
    let filt = |p: &dyn Fn(&ResolvedCalibrationSample) -> bool| {
        samples.iter().filter(|s| p(s)).collect::<Vec<_>>()
    };
    let buckets = vec![
        comp_bkt(Global, &filt(&|_| true)),
        comp_bkt(Early, &filt(&|s| !is_piv(s.stage))),
        comp_bkt(Pivotal, &filt(&|s| is_piv(s.stage))),
        comp_bkt(Oncology, &filt(&|s| is_onc(s.therapeutic_area))),
        comp_bkt(NonOncology, &filt(&|s| !is_onc(s.therapeutic_area))),
    ];
    CalibrationScorecardResponse {
        min_required_n: BRIER_MIN_REQUIRED_N,
        total_resolved: samples.len(),
        is_unlocked: samples.len() >= BRIER_MIN_REQUIRED_N,
        buckets,
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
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
        assert_eq!(
            composite_pos_pct_from_factors(
                hyp.h_bio_prob,
                hyp.h_drug_prob,
                hyp.h_trial_prob,
                hyp.h_reg_prob
            ),
            dec!(21.6)
        );
        let (nodes, top, _) = evaluate_causal_factors(&hyp, Some(dec!(1000)), &[], false);
        let bio = nodes.iter().find(|n| n.factor_key == HBio).unwrap();
        assert!(
            (
                nodes.len(),
                top,
                bio.is_top_bottleneck,
                bio.bottleneck_rnpv_sensitivity
            ) == (4, HBio, true, dec!(540.00))
        );
        let (sim, upd) = simulate_what_if(
            &hyp,
            HBio,
            dec!(1.0),
            Some("Rival validation"),
            Some(dec!(1000)),
            true,
            Utc::now(),
        );
        assert!(
            sim.after_pos_pct > sim.before_pos_pct
                && upd.h_bio_prob > hyp.h_bio_prob
                && sim.persisted_update.is_some()
        );
    }

    #[test]
    fn brier_calibration_strictly_gated_on_ten_resolved_rubrics() {
        let mk = |i| ResolvedCalibrationSample {
            outcome_hit: i % 2 == 0,
            manual_pos_pct: Some(dec!(50)),
            evidence_pos_pct: Some(pick(i % 2 == 0, dec!(80), dec!(20))),
            stage: Phase2,
            therapeutic_area: TherapeuticArea::Oncology,
        };
        let mut samples: Vec<_> = (0..9).map(mk).collect();
        let gated = compute_brier_calibration_scorecard(&samples);
        assert!(
            (
                gated.min_required_n,
                gated.total_resolved,
                gated.is_unlocked
            ) == (10, 9, false)
        );
        assert!(gated.buckets.iter().all(|b| !b.is_unlocked
            && b.manual_brier.is_none()
            && b.evidence_brier.is_none()
            && b.skill_delta.is_none()));
        samples.push(mk(9));
        let unl = compute_brier_calibration_scorecard(&samples);
        let g = unl.buckets.iter().find(|b| b.bucket == Global).unwrap();
        let piv = unl.buckets.iter().find(|b| b.bucket == Pivotal).unwrap();
        assert!(
            unl.is_unlocked
                && (
                    g.is_unlocked,
                    g.manual_brier,
                    g.evidence_brier,
                    g.skill_delta
                ) == (
                    true,
                    Some(dec!(0.2500)),
                    Some(dec!(0.0400)),
                    Some(dec!(0.2100))
                )
        );
        assert!(!piv.is_unlocked && piv.manual_brier.is_none());
    }
}
