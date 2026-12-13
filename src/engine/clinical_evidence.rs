//! Phase 7C pure engine logic:
//! 1. Statistical Readout Auditor (power/MDE sanity checks + PR red-flag linting)
//! 2. 5-Pillar Animal-to-Human Translational Fidelity Matrix scoring
//! 3. Evidence-Anchored Probability of Success (PoS) Calibration combining
//!    historical Phase × Therapeutic Area base rates with 7A/7B/7C signals.
//!
//! Zero I/O. Numerical normal-distribution helpers use `f64` internally and
//! convert all outputs back to `rust_decimal::Decimal`.

use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::{
    FdaDrugLabel, PosAdjustment, PosCalibration, ReadoutAnalysisPopulation, ReadoutArmResult,
    ReadoutAuditFlag, ReadoutAuditReport, ReadoutEndpointType, ReadoutFlagSeverity,
    StatisticalPowerEstimate, TherapeuticArea, TranslationalAssessment, TranslationalPillarDetail,
    TranslationalPillarKey, TranslationalScoreSummary, TrialReadout,
};
use crate::domain::research::{ClinicalTrial, DrugProgram, ProgramStage};
use crate::domain::target_biology::{
    GeneticValidationTier, PreclinicalRigorSummary, TargetBiologySummary,
};
use crate::engine::trial_analysis::score_trial_design;

// ── Numerical Helpers (Normal CDF / Inverse Normal, converted to Decimal) ──

/// Standard normal cumulative distribution function Φ(x) via Abramowitz & Stegun 7.1.26.
fn norm_cdf(x: f64) -> f64 {
    if x.is_nan() {
        return 0.5;
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.3275911 * z);
    let poly = t
        * (0.254829592
            + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    let erf = 1.0 - poly * (-z * z).exp();
    0.5 * (1.0 + sign * erf)
}

/// Inverse standard normal CDF Φ⁻¹(p) via Acklam's rational approximation.
fn norm_inv(p: f64) -> f64 {
    let p = p.clamp(1e-12, 1.0 - 1e-12);
    const A: [f64; 6] = [
        -3.969683028665376e+01,
        2.209460984245205e+02,
        -2.759285104469687e+02,
        1.383_577_518_672_69e2,
        -3.066479806614716e+01,
        2.506628277459239e+00,
    ];
    const B: [f64; 5] = [
        -5.447609879822406e+01,
        1.615858368580409e+02,
        -1.556989798598866e+02,
        6.680131188771972e+01,
        -1.328068155288572e+01,
    ];
    const C: [f64; 6] = [
        -7.784894002430293e-03,
        -3.223964580411365e-01,
        -2.400758277161838e+00,
        -2.549732539343734e+00,
        4.374664141464968e+00,
        2.938163982698783e+00,
    ];
    const D: [f64; 4] = [
        7.784695709041462e-03,
        3.224671290700398e-01,
        2.445134137142996e+00,
        3.754408661907416e+00,
    ];
    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    }
}

/// Word-boundary check (ASCII alphanumeric) so short acronyms like "sle", "sma",
/// "hiv", "soc" do not substring-match unrelated words ("measles", "small", "hives", "associated").
fn contains_word(haystack: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let wlen = word.len();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(word) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_idx = abs + wlen;
        let right_ok = right_idx >= bytes.len() || !bytes[right_idx].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

/// Returns true if `phrase` appears in `haystack` without an immediate negation prefix
/// ("no ", "not ", "without ", "non-").
fn contains_unnegated(haystack: &str, phrase: &str) -> bool {
    if phrase.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(phrase) {
        let abs = start + pos;
        let prefix = haystack[..abs].trim_end();
        let negated = prefix.ends_with("no")
            || prefix.ends_with("not")
            || prefix.ends_with("without")
            || prefix.ends_with("non")
            || prefix.ends_with("non-");
        let negated_boundary = negated && {
            let check_len = if prefix.ends_with("without") {
                7
            } else if prefix.ends_with("non-") {
                4
            } else if prefix.ends_with("not") || prefix.ends_with("non") {
                3
            } else {
                2
            };
            let idx = prefix.len().saturating_sub(check_len);
            idx == 0 || !prefix.as_bytes()[idx - 1].is_ascii_alphanumeric()
        };
        if !negated_boundary {
            return true;
        }
        start = abs + 1;
    }
    false
}

/// Log-Gamma via Lanczos approximation (g=7, n=9).
fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let z = z - 1.0;
    let mut x = COEFFS[0];
    for (i, &c) in COEFFS.iter().enumerate().skip(1) {
        x += c / (z + i as f64);
    }
    let t = z + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + x.ln()
}

/// Lentz continued fraction for regularized incomplete beta function I_x(a, b).
fn beta_cf(a: f64, b: f64, x: f64) -> f64 {
    const MAX_ITER: usize = 200;
    const EPS: f64 = 3e-12;
    const FPMIN: f64 = 1e-30;

    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < FPMIN {
        d = FPMIN;
    }
    d = 1.0 / d;
    let mut h = d;

    for m in 1..=MAX_ITER {
        let m_f = m as f64;
        let m2 = 2.0 * m_f;
        let aa = m_f * (b - m_f) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        h *= d * c;

        let aa = -(a + m_f) * (qab + m_f) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < EPS {
            break;
        }
    }
    h
}

/// Regularized incomplete beta function I_x(a, b) for 0 <= x <= 1, a > 0, b > 0.
fn regularized_incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let bt = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln()).exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        (bt * beta_cf(a, b, x) / a).clamp(0.0, 1.0)
    } else {
        (1.0 - bt * beta_cf(b, a, 1.0 - x) / b).clamp(0.0, 1.0)
    }
}

/// Two-sided Student-t p-value P(|T_df| >= t_abs).
fn student_t_two_sided_p(t_abs: f64, df: f64) -> f64 {
    if !t_abs.is_finite() || !df.is_finite() || df <= 0.0 {
        return 1.0;
    }
    if t_abs <= 0.0 {
        return 1.0;
    }
    let x = df / (df + t_abs * t_abs);
    regularized_incomplete_beta(df * 0.5, 0.5, x)
}

/// Upper quantile t_{1 - alpha/2, df} for two-sided significance level `alpha` via bisection.
fn student_t_crit_two_sided(alpha: f64, df: f64) -> f64 {
    let target = alpha.clamp(1e-12, 0.999999);
    if !df.is_finite() || df >= 500.0 {
        return norm_inv(1.0 - target / 2.0);
    }
    let mut lo = 0.0_f64;
    let mut hi = norm_inv(1.0 - target / 2.0).max(2.0);
    while student_t_two_sided_p(hi, df) > target && hi < 1e6 {
        hi *= 2.0;
    }
    for _ in 0..64 {
        let mid = 0.5 * (lo + hi);
        if student_t_two_sided_p(mid, df) > target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn dec_from_f64_dp(val: f64, dp: u32) -> Option<Decimal> {
    if !val.is_finite() {
        return None;
    }
    Decimal::from_f64(val).map(|d| d.round_dp(dp))
}

fn score_to_grade(score: Decimal) -> String {
    if score >= dec!(80) {
        "A".to_string()
    } else if score >= dec!(65) {
        "B".to_string()
    } else if score >= dec!(50) {
        "C".to_string()
    } else if score >= dec!(35) {
        "D".to_string()
    } else {
        "F".to_string()
    }
}

// ── 1. Statistical Readout Auditor ─────────────────────────────────────────

fn arm_sample_size(arm: &ReadoutArmResult) -> Option<i64> {
    arm.analyzed_n
        .filter(|&n| n > 0)
        .or_else(|| arm.enrolled_n.filter(|&n| n > 0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropoutBasis {
    AllCause,
    AeOnly,
}

fn arm_dropout_pct(arm: &ReadoutArmResult) -> Option<(Decimal, DropoutBasis)> {
    if let (Some(enrolled), Some(disc)) = (arm.enrolled_n, arm.discontinued_n)
        && enrolled > 0
        && disc >= 0
    {
        let pct = Decimal::from(disc) * dec!(100) / Decimal::from(enrolled);
        return Some((
            pct.clamp(Decimal::ZERO, dec!(100)).round_dp(1),
            DropoutBasis::AllCause,
        ));
    }
    if let (Some(enrolled), Some(analyzed)) = (arm.enrolled_n, arm.analyzed_n)
        && enrolled > 0
        && analyzed >= 0
        && analyzed <= enrolled
    {
        let pct = Decimal::from(enrolled - analyzed) * dec!(100) / Decimal::from(enrolled);
        return Some((
            pct.clamp(Decimal::ZERO, dec!(100)).round_dp(1),
            DropoutBasis::AllCause,
        ));
    }
    arm.ae_discontinuation_pct
        .filter(|&v| v >= Decimal::ZERO && v <= dec!(100))
        .map(|v| (v.round_dp(1), DropoutBasis::AeOnly))
}

fn is_control_arm(arm: &ReadoutArmResult) -> bool {
    if arm.is_control {
        return true;
    }
    let lower = arm.arm_name.to_ascii_lowercase();
    lower.contains("placebo")
        || lower.contains("control")
        || lower.contains("standard of care")
        || contains_word(&lower, "soc")
}

/// Binary endpoints where a *lower* proportion in treatment than control is favorable
/// (e.g. mortality, relapse, hospitalization, AE rate, progression, failure).
fn is_lower_is_better_binary(endpoint_name: &str) -> bool {
    let lower = endpoint_name.to_ascii_lowercase();
    lower.contains("mortal")
        || lower.contains("death")
        || lower.contains("relaps")
        || lower.contains("recurren")
        || lower.contains("hospitaliz")
        || lower.contains("exacerbat")
        || lower.contains("adverse")
        || lower.contains("event rate")
        || lower.contains("bleed")
        || lower.contains("fracture")
        || lower.contains("infection")
        || lower.contains("failure")
        || lower.contains("progression")
        || lower.contains("stroke")
        || lower.contains("mace")
        || lower.contains("incidence")
}

fn arm_proportion(arm: &ReadoutArmResult) -> Option<f64> {
    if let Some(rate) = arm.response_rate_pct
        && rate >= Decimal::ZERO
        && rate <= dec!(100)
    {
        return rate.to_f64().map(|v| v / 100.0);
    }
    if let (Some(resp), Some(n)) = (arm.responder_n, arm_sample_size(arm))
        && resp >= 0
        && resp <= n
    {
        return Some(resp as f64 / n as f64);
    }
    None
}

fn pick_treatment_and_control(
    arms: &[ReadoutArmResult],
) -> Option<(&ReadoutArmResult, &ReadoutArmResult)> {
    if arms.len() < 2 {
        return None;
    }
    let control = arms
        .iter()
        .find(|a| a.is_control)
        .or_else(|| arms.iter().find(|a| is_control_arm(a)))
        .or_else(|| arms.last())?;

    // Choose the active treatment arm with the largest sample size (or first non-control).
    let treatment = arms
        .iter()
        .filter(|a| !std::ptr::eq(*a, control))
        .max_by_key(|a| arm_sample_size(a).unwrap_or(0))?;

    Some((treatment, control))
}

struct PowerCalcResult {
    estimate: StatisticalPowerEstimate,
    recomputed_p_reliable: bool,
    unfavorable_direction: bool,
}

fn estimate_statistical_power(readout: &TrialReadout, alpha: f64) -> Option<PowerCalcResult> {
    let z_alpha = norm_inv(1.0 - alpha / 2.0);
    let z_beta_80 = norm_inv(0.80);

    match readout.endpoint_type {
        ReadoutEndpointType::Binary => {
            let (tx, ctrl) = pick_treatment_and_control(&readout.arms)?;
            let n1 = arm_sample_size(tx)?;
            let n2 = arm_sample_size(ctrl)?;
            let p1 = arm_proportion(tx)?;
            let p2 = arm_proportion(ctrl)?;
            let n1_f = n1 as f64;
            let n2_f = n2 as f64;
            let diff = p1 - p2;
            let p_pool = (p1 * n1_f + p2 * n2_f) / (n1_f + n2_f);
            let se_null = (p_pool * (1.0 - p_pool) * (1.0 / n1_f + 1.0 / n2_f)).sqrt();
            let se_alt = (p1 * (1.0 - p1) / n1_f + p2 * (1.0 - p2) / n2_f).sqrt();

            let recomputed_p = if se_null > 1e-9 {
                let z = (diff / se_null).abs();
                let p = 2.0 * (1.0 - norm_cdf(z));
                dec_from_f64_dp(p, 4)
            } else {
                None
            };

            let power_pct = if se_alt > 1e-9 {
                let crit = z_alpha * se_null;
                let power = norm_cdf((diff.abs() - crit) / se_alt)
                    + norm_cdf((-diff.abs() - crit) / se_alt);
                dec_from_f64_dp(power * 100.0, 1)
            } else if diff.abs() > 1e-9 {
                Some(dec!(100.0))
            } else {
                None
            };

            // MDE at 80% power around control baseline p2 (bounded to [0.05, 0.95] to avoid zero variance).
            let p_ref = p2.clamp(0.05, 0.95);
            let se_mde = (p_ref * (1.0 - p_ref) * (1.0 / n1_f + 1.0 / n2_f)).sqrt();
            let raw_mde_pp = (z_alpha + z_beta_80) * se_mde * 100.0;
            let mde_pp = if raw_mde_pp <= 100.0 {
                dec_from_f64_dp(raw_mde_pp, 1)
            } else {
                None
            };

            let lower_better = is_lower_is_better_binary(&readout.primary_endpoint_name);
            let unfavorable_direction = if lower_better {
                diff > 1e-6
            } else {
                diff < -1e-6
            };

            Some(PowerCalcResult {
                estimate: StatisticalPowerEstimate {
                    method: "two_proportion_z".to_string(),
                    treatment_n: n1,
                    control_n: n2,
                    observed_effect: dec_from_f64_dp(diff * 100.0, 1).unwrap_or(Decimal::ZERO),
                    estimated_power_pct: power_pct,
                    mde_at_80_power: mde_pp,
                    recomputed_p_value: recomputed_p,
                    note: format!(
                        "Two-proportion Z check ({:.1}% vs {:.1}%, N={}/{}); MDE is absolute percentage-point delta at 80% power.",
                        p1 * 100.0,
                        p2 * 100.0,
                        n1,
                        n2
                    ),
                },
                recomputed_p_reliable: true,
                unfavorable_direction,
            })
        }
        ReadoutEndpointType::Continuous => {
            let (tx, ctrl) = pick_treatment_and_control(&readout.arms)?;
            let n1 = arm_sample_size(tx)?;
            let n2 = arm_sample_size(ctrl)?;
            if n1 < 2 || n2 < 2 {
                return None;
            }
            let m1 = tx.mean_change?.to_f64()?;
            let m2 = ctrl.mean_change?.to_f64()?;
            let sd1 = tx.sd?.to_f64()?;
            let sd2 = ctrl.sd?.to_f64()?;
            if !sd1.is_finite() || !sd2.is_finite() || sd1 <= 1e-9 || sd2 <= 1e-9 {
                return None;
            }
            let n1_f = n1 as f64;
            let n2_f = n2 as f64;
            let v1 = sd1 * sd1 / n1_f;
            let v2 = sd2 * sd2 / n2_f;
            let se = (v1 + v2).sqrt();
            if se <= 1e-9 {
                return None;
            }
            let df_denom = (v1 * v1) / (n1_f - 1.0) + (v2 * v2) / (n2_f - 1.0);
            let df = if df_denom > 1e-18 {
                ((v1 + v2) * (v1 + v2) / df_denom).max(1.0)
            } else {
                (n1_f + n2_f - 2.0).max(1.0)
            };
            let diff = m1 - m2;
            let t_obs = (diff / se).abs();
            let p = student_t_two_sided_p(t_obs, df);
            let t_crit = student_t_crit_two_sided(alpha, df);
            let power = norm_cdf(t_obs - t_crit) + norm_cdf(-t_obs - t_crit);
            let mde = (t_crit + z_beta_80) * se;

            Some(PowerCalcResult {
                estimate: StatisticalPowerEstimate {
                    method: "two_sample_welch".to_string(),
                    treatment_n: n1,
                    control_n: n2,
                    observed_effect: dec_from_f64_dp(diff, 2).unwrap_or(Decimal::ZERO),
                    estimated_power_pct: dec_from_f64_dp(power * 100.0, 1),
                    mde_at_80_power: dec_from_f64_dp(mde, 2),
                    recomputed_p_value: dec_from_f64_dp(p, 4),
                    note: format!(
                        "Welch two-sample t-test (Δ={:.2}, SE={:.2}, df={:.1}, N={}/{}); MDE is detectable mean difference at 80% power.",
                        diff, se, df, n1, n2
                    ),
                },
                recomputed_p_reliable: true,
                unfavorable_direction: false,
            })
        }
        ReadoutEndpointType::TimeToEvent => {
            let hr = readout.hazard_ratio?.to_f64()?;
            if hr <= 0.0 || !hr.is_finite() {
                return None;
            }
            let (tx, ctrl) = pick_treatment_and_control(&readout.arms)?;
            let n1 = arm_sample_size(tx).unwrap_or(0);
            let n2 = arm_sample_size(ctrl).unwrap_or(0);
            if n1 <= 0 || n2 <= 0 {
                return None;
            }
            let n1_f = n1 as f64;
            let n2_f = n2 as f64;
            let alloc = n1_f / (n1_f + n2_f);

            let explicit_events = tx.responder_n.zip(ctrl.responder_n).and_then(|(e1, e2)| {
                if e1 >= 0 && e2 >= 0 && e1 <= n1 && e2 <= n2 {
                    let sum = e1 as f64 + e2 as f64;
                    (sum >= 10.0).then_some(sum)
                } else {
                    None
                }
            });

            let ci_info = readout.ci_lower.zip(readout.ci_upper).and_then(|(lo, hi)| {
                let lo_f = lo.to_f64()?;
                let hi_f = hi.to_f64()?;
                if lo_f > 0.0 && hi_f > lo_f && lo_f.is_finite() && hi_f.is_finite() {
                    let se_ln = (hi_f.ln() - lo_f.ln()) / (2.0 * z_alpha);
                    if se_ln > 1e-6 {
                        Some(1.0 / se_ln)
                    } else {
                        None
                    }
                } else {
                    None
                }
            });

            let (info, recomputed_p_reliable, basis_note) = if let Some(ev) = explicit_events {
                (
                    (ev * alloc * (1.0 - alloc)).sqrt(),
                    true,
                    format!("{} reported events", ev.round() as i64),
                )
            } else if let Some(info_ci) = ci_info {
                let implied_events = (info_ci * info_ci / (alloc * (1.0 - alloc))).round() as i64;
                (
                    info_ci,
                    true,
                    format!("CI-derived SE (~{} implied events)", implied_events),
                )
            } else {
                let est_events = ((n1_f + n2_f) * 0.55).round();
                if est_events < 10.0 {
                    return None;
                }
                (
                    (est_events * alloc * (1.0 - alloc)).sqrt(),
                    false,
                    format!("~{} assumed events @55% maturity", est_events as i64),
                )
            };

            if info <= 1e-9 {
                return None;
            }
            let z_obs = hr.ln().abs() * info;
            let power = norm_cdf(z_obs - z_alpha) + norm_cdf(-z_obs - z_alpha);
            let recomputed_p = 2.0 * (1.0 - norm_cdf(z_obs));
            // Detectable protective HR (<1) at 80% power: exp(-(z_alpha + z_beta) / info)
            let mde_hr = (-((z_alpha + z_beta_80) / info)).exp();

            Some(PowerCalcResult {
                estimate: StatisticalPowerEstimate {
                    method: "schoenfeld_logrank".to_string(),
                    treatment_n: n1,
                    control_n: n2,
                    observed_effect: dec_from_f64_dp(hr, 2).unwrap_or(Decimal::ZERO),
                    estimated_power_pct: dec_from_f64_dp(power * 100.0, 1),
                    mde_at_80_power: dec_from_f64_dp(mde_hr, 2),
                    recomputed_p_value: dec_from_f64_dp(recomputed_p, 4),
                    note: format!(
                        "Schoenfeld log-rank check (HR={:.2}, {}, N={}/{}); MDE is weakest protective HR ≤ value detectable at 80% power.",
                        hr, basis_note, n1, n2
                    ),
                },
                recomputed_p_reliable,
                unfavorable_direction: hr > 1.0,
            })
        }
        ReadoutEndpointType::Other => None,
    }
}

fn flag_severity_rank(s: ReadoutFlagSeverity) -> u8 {
    match s {
        ReadoutFlagSeverity::Critical => 0,
        ReadoutFlagSeverity::Warning => 1,
        ReadoutFlagSeverity::Info => 2,
    }
}

/// Pure Statistical Readout Auditor: evaluates power/MDE, dropout imbalance,
/// multiplicity/nominal p-values, CI consistency, and PR spin red flags.
pub fn audit_trial_readout(readout: &TrialReadout) -> ReadoutAuditReport {
    let mut flags: Vec<ReadoutAuditFlag> = Vec::new();
    let alpha_dec = readout
        .alpha_threshold
        .filter(|&a| a > Decimal::ZERO && a < Decimal::ONE)
        .unwrap_or(dec!(0.05));
    let alpha_f64 = alpha_dec.to_f64().unwrap_or(0.05);

    let valid_p = match readout.p_value {
        Some(p) if p >= Decimal::ZERO && p <= Decimal::ONE => Some(p),
        Some(p) => {
            flags.push(ReadoutAuditFlag {
                code: "INVALID_P_VALUE".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!("Out-of-range p-value ({p})"),
                detail: "p-value must lie within [0, 1]; ignored for significance auditing."
                    .to_string(),
            });
            None
        }
        None => None,
    };

    let power_calc = estimate_statistical_power(readout, alpha_f64);
    let power_estimate = power_calc.as_ref().map(|c| c.estimate.clone());

    // 1. Dropout & attrition imbalance analysis (only compare arms sharing the same metric basis)
    let mut max_dropout_pct: Option<Decimal> = None;
    let mut tx_all_cause: Vec<Decimal> = Vec::new();
    let mut ctrl_all_cause: Vec<Decimal> = Vec::new();
    let mut tx_ae_only: Vec<Decimal> = Vec::new();
    let mut ctrl_ae_only: Vec<Decimal> = Vec::new();

    for arm in &readout.arms {
        if let Some((dp, basis)) = arm_dropout_pct(arm) {
            max_dropout_pct = Some(max_dropout_pct.map_or(dp, |cur| cur.max(dp)));
            let is_ctrl = is_control_arm(arm);
            match (basis, is_ctrl) {
                (DropoutBasis::AllCause, true) => ctrl_all_cause.push(dp),
                (DropoutBasis::AllCause, false) => tx_all_cause.push(dp),
                (DropoutBasis::AeOnly, true) => ctrl_ae_only.push(dp),
                (DropoutBasis::AeOnly, false) => tx_ae_only.push(dp),
            }
        }
    }

    let max_gap = |tx: &[Decimal], ctrl: &[Decimal]| -> Option<Decimal> {
        let tx_min = tx.iter().copied().min()?;
        let tx_max = tx.iter().copied().max()?;
        let ctrl_min = ctrl.iter().copied().min()?;
        let ctrl_max = ctrl.iter().copied().max()?;
        Some(
            (tx_max - ctrl_min)
                .abs()
                .max((ctrl_max - tx_min).abs())
                .round_dp(1),
        )
    };

    let dropout_imbalance_pp =
        max_gap(&tx_all_cause, &ctrl_all_cause).or_else(|| max_gap(&tx_ae_only, &ctrl_ae_only));

    if let Some(imb) = dropout_imbalance_pp {
        if imb >= dec!(15) {
            flags.push(ReadoutAuditFlag {
                code: "DROPOUT_IMBALANCE_SEVERE".to_string(),
                severity: ReadoutFlagSeverity::Critical,
                title: format!("Severe dropout imbalance ({imb}pp)"),
                detail: "Treatment and control discontinuation rates diverge by ≥15pp, creating severe informative-censoring / attrition bias risk.".to_string(),
            });
        } else if imb >= dec!(8) {
            flags.push(ReadoutAuditFlag {
                code: "DROPOUT_IMBALANCE".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!("Differential arm dropout ({imb}pp)"),
                detail: "Discontinuation gap ≥8pp between active and control arms; verify sensitivity/tipping-point imputation analyses.".to_string(),
            });
        }
    }

    if let Some(max_dp) = max_dropout_pct
        && max_dp >= dec!(25)
    {
        flags.push(ReadoutAuditFlag {
            code: "HIGH_ATTRITION".to_string(),
            severity: ReadoutFlagSeverity::Warning,
            title: format!("High study attrition ({max_dp}%)"),
            detail: "At least one arm lost ≥25% of enrolled patients prior to analysis; efficacy estimate is sensitive to missing-data handling.".to_string(),
        });
    }

    // 2. Unfavorable effect direction & primary endpoint miss
    let tte_unfavorable = readout.endpoint_type == ReadoutEndpointType::TimeToEvent
        && readout.hazard_ratio.is_some_and(|hr| hr > Decimal::ONE)
        && readout.primary_endpoint_met != Some(true);
    let binary_unfavorable = readout.endpoint_type == ReadoutEndpointType::Binary
        && power_calc.as_ref().is_some_and(|c| c.unfavorable_direction)
        && readout.primary_endpoint_met != Some(true);
    let unfavorable_effect = tte_unfavorable || binary_unfavorable;

    if unfavorable_effect {
        flags.push(ReadoutAuditFlag {
            code: "UNFAVORABLE_EFFECT_DIRECTION".to_string(),
            severity: ReadoutFlagSeverity::Critical,
            title: "Effect direction favors control arm".to_string(),
            detail: if tte_unfavorable {
                format!(
                    "Reported hazard ratio HR={} > 1.0 indicates worse outcome on treatment than control.",
                    readout.hazard_ratio.unwrap_or(Decimal::ONE)
                )
            } else {
                "Observed treatment response rate is lower than control on a higher-is-better endpoint.".to_string()
            },
        });
    }

    let p_missed = valid_p.is_some_and(|p| p >= alpha_dec);
    let primary_missed =
        readout.primary_endpoint_met == Some(false) || p_missed || unfavorable_effect;

    // 3. Analysis population & PR spin text checks (scope primary headline vs raw_notes)
    let headline_text = format!(
        "{} {}",
        readout.title.to_ascii_lowercase(),
        readout.effect_size_label.to_ascii_lowercase()
    );
    let notes_text = readout.raw_notes.to_ascii_lowercase();
    let combined_text = format!("{headline_text} {notes_text}");

    let has_post_hoc = |txt: &str| {
        contains_unnegated(txt, "post-hoc")
            || contains_unnegated(txt, "post hoc")
            || contains_unnegated(txt, "exploratory subgroup")
            || contains_unnegated(txt, "responder subgroup")
    };
    let has_nominal = |txt: &str| {
        contains_unnegated(txt, "nominal p")
            || contains_unnegated(txt, "unadjusted p")
            || contains_unnegated(txt, "nominally significant")
    };

    let structured_clean_itt = readout.analysis_population == ReadoutAnalysisPopulation::Itt
        && readout.multiplicity_adjusted
        && !readout.p_value_is_nominal
        && !primary_missed;

    let post_hoc_headline = has_post_hoc(&headline_text);
    let post_hoc_notes_only = !post_hoc_headline && has_post_hoc(&notes_text);

    if readout.analysis_population == ReadoutAnalysisPopulation::PostHocSubgroup
        || post_hoc_headline
        || (post_hoc_notes_only && !structured_clean_itt)
    {
        flags.push(ReadoutAuditFlag {
            code: "POST_HOC_SUBGROUP".to_string(),
            severity: ReadoutFlagSeverity::Critical,
            title: "Post-hoc subgroup emphasis".to_string(),
            detail: "Efficacy is reported on or leans on a post-hoc / exploratory subgroup rather than the pre-specified ITT population — high false-positive / data-dredging risk.".to_string(),
        });
    } else if post_hoc_notes_only {
        flags.push(ReadoutAuditFlag {
            code: "NOTES_SUBGROUP_MENTION".to_string(),
            severity: ReadoutFlagSeverity::Warning,
            title: "Notes mention exploratory/post-hoc subgroup".to_string(),
            detail: "Raw notes reference a post-hoc/exploratory subgroup; primary endpoint is logged as multiplicity-adjusted ITT, so verify subgroup claims separately.".to_string(),
        });
    } else if readout.analysis_population == ReadoutAnalysisPopulation::PerProtocol {
        flags.push(ReadoutAuditFlag {
            code: "PER_PROTOCOL_ANALYSIS".to_string(),
            severity: ReadoutFlagSeverity::Warning,
            title: "Per-protocol analysis population".to_string(),
            detail: "Per-protocol exclusions can inflate apparent treatment effect compared to Intent-to-Treat (ITT).".to_string(),
        });
    } else if readout.analysis_population == ReadoutAnalysisPopulation::Mitt {
        flags.push(ReadoutAuditFlag {
            code: "MITT_POPULATION".to_string(),
            severity: ReadoutFlagSeverity::Info,
            title: "Modified ITT (mITT) population".to_string(),
            detail: "Confirm mITT exclusion criteria were pre-specified and balanced across arms."
                .to_string(),
        });
    }

    // 4. Nominal vs multiplicity-adjusted p-value checks
    let nominal_headline = has_nominal(&headline_text);
    let nominal_notes_only = !nominal_headline && has_nominal(&notes_text);

    if readout.p_value_is_nominal
        || nominal_headline
        || (nominal_notes_only && !structured_clean_itt)
    {
        flags.push(ReadoutAuditFlag {
            code: "NOMINAL_P_VALUE".to_string(),
            severity: ReadoutFlagSeverity::Critical,
            title: "Nominal / unadjusted p-value".to_string(),
            detail: "Reported p-value is nominal without Type-I error / multiplicity control (e.g., after hierarchical gatekeeping failure or unadjusted multiple endpoints).".to_string(),
        });
    } else if nominal_notes_only {
        flags.push(ReadoutAuditFlag {
            code: "NOTES_NOMINAL_MENTION".to_string(),
            severity: ReadoutFlagSeverity::Warning,
            title: "Notes mention nominal/unadjusted p-value".to_string(),
            detail: "Raw notes mention a nominal p-value (often on a secondary endpoint); confirm the primary endpoint met pre-specified alpha.".to_string(),
        });
    }

    if readout.is_interim && !readout.multiplicity_adjusted {
        flags.push(ReadoutAuditFlag {
            code: "INTERIM_UNADJUSTED".to_string(),
            severity: ReadoutFlagSeverity::Warning,
            title: "Unadjusted interim look".to_string(),
            detail: "Interim readout without documented alpha-spending / group-sequential adjustment risks inflating false-positive rate.".to_string(),
        });
    }

    // 5. Primary endpoint miss & PR spin ("numerical trend", "directional benefit")
    let spin_trend = combined_text.contains("numerical trend")
        || combined_text.contains("favorable trend")
        || combined_text.contains("directional benefit")
        || combined_text.contains("trending toward");

    if primary_missed && !unfavorable_effect {
        flags.push(ReadoutAuditFlag {
            code: "PRIMARY_ENDPOINT_MISSED".to_string(),
            severity: ReadoutFlagSeverity::Critical,
            title: "Primary endpoint did not meet significance".to_string(),
            detail: match valid_p {
                Some(p) => format!(
                    "Reported p={p} fails to cross alpha={alpha_dec} (or primary endpoint marked missed)."
                ),
                None => "Primary endpoint was marked not met.".to_string(),
            },
        });
    }

    if spin_trend {
        flags.push(ReadoutAuditFlag {
            code: "PR_TREND_LANGUAGE".to_string(),
            severity: if primary_missed {
                ReadoutFlagSeverity::Critical
            } else {
                ReadoutFlagSeverity::Warning
            },
            title: "PR spin language ('trend' / 'directional')".to_string(),
            detail: "Notes reference non-significant trend language; treat claims skeptically unless confirmed by pre-specified statistical significance.".to_string(),
        });
    }

    // 6. Confidence interval sanity check
    let claimed_positive =
        valid_p.is_some_and(|p| p < alpha_dec) || readout.primary_endpoint_met == Some(true);

    if let (Some(lo), Some(hi)) = (readout.ci_lower, readout.ci_upper) {
        if lo > hi
            || (readout.endpoint_type == ReadoutEndpointType::TimeToEvent && lo <= Decimal::ZERO)
        {
            flags.push(ReadoutAuditFlag {
                code: "INVALID_CONFIDENCE_INTERVAL".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!("Invalid confidence interval [{lo}, {hi}]"),
                detail:
                    "Confidence interval bounds are inverted or non-positive for a hazard ratio."
                        .to_string(),
            });
        } else if readout.endpoint_type == ReadoutEndpointType::TimeToEvent {
            let crosses_one = lo <= Decimal::ONE && hi >= Decimal::ONE;
            if crosses_one && claimed_positive {
                flags.push(ReadoutAuditFlag {
                    code: "CI_CROSSES_NULL".to_string(),
                    severity: ReadoutFlagSeverity::Warning,
                    title: "95% CI crosses null (1.0)".to_string(),
                    detail: format!(
                        "Reported CI [{lo}, {hi}] includes HR=1.0 despite positive claim (alpha={alpha_dec}); verify one-sided vs two-sided alpha or stratification."
                    ),
                });
            }
            if lo.checked_mul(dec!(3.0)).is_none_or(|thresh| hi >= thresh) {
                flags.push(ReadoutAuditFlag {
                    code: "WIDE_CONFIDENCE_INTERVAL".to_string(),
                    severity: ReadoutFlagSeverity::Warning,
                    title: "Very wide HR confidence interval".to_string(),
                    detail: format!(
                        "CI [{lo}, {hi}] spans ≥3× width, indicating low event maturity and high uncertainty around true effect size."
                    ),
                });
            }
        } else if matches!(
            readout.endpoint_type,
            ReadoutEndpointType::Binary | ReadoutEndpointType::Continuous
        ) && lo <= Decimal::ZERO
            && hi >= Decimal::ZERO
            && claimed_positive
        {
            flags.push(ReadoutAuditFlag {
                code: "CI_CROSSES_NULL".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: "Confidence interval crosses zero".to_string(),
                detail: format!(
                    "Reported CI [{lo}, {hi}] crosses 0 despite positive claim (alpha={alpha_dec})."
                ),
            });
        }
    }

    // 7. Missing/single-arm transparency checks
    let has_claim = valid_p.is_some() || readout.primary_endpoint_met.is_some();
    let sparse_or_uncontrolled = if readout.arms.is_empty() && has_claim {
        flags.push(ReadoutAuditFlag {
            code: "MISSING_ARM_DATA".to_string(),
            severity: ReadoutFlagSeverity::Warning,
            title: "No arm-level data reported".to_string(),
            detail: "Without per-arm sample sizes, outcomes, and discontinuations, power, attrition, and p-value consistency cannot be independently audited.".to_string(),
        });
        true
    } else if readout.arms.len() == 1 {
        flags.push(ReadoutAuditFlag {
            code: "SINGLE_ARM_UNCONTROLLED".to_string(),
            severity: ReadoutFlagSeverity::Warning,
            title: "Single-arm uncontrolled readout".to_string(),
            detail: "Readout lacks a randomized comparator arm; efficacy relies on historical cross-trial comparisons.".to_string(),
        });
        true
    } else {
        false
    };

    // 8. Design power (MDE-based, avoiding post-hoc observed-power fallacy) & recomputed p-value check
    if let Some(ref calc) = power_calc {
        let pe = &calc.estimate;
        if pe.treatment_n < 20 || pe.control_n < 20 {
            flags.push(ReadoutAuditFlag {
                code: "SMALL_SAMPLE_SIZE".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!(
                    "Small per-arm sample size (N={}/{})",
                    pe.treatment_n, pe.control_n
                ),
                detail: "Very small arms (<20/arm) exhibit high variance and winner's-curse inflation in subsequent pivotal studies.".to_string(),
            });
        }
        let underpowered_design = match readout.endpoint_type {
            ReadoutEndpointType::Binary => pe.mde_at_80_power.is_none_or(|mde| mde > dec!(25.0)),
            ReadoutEndpointType::TimeToEvent => {
                pe.mde_at_80_power.is_some_and(|mde_hr| mde_hr < dec!(0.55))
            }
            _ => false,
        };
        if underpowered_design && !primary_missed {
            let mde_desc = match (readout.endpoint_type, pe.mde_at_80_power) {
                (ReadoutEndpointType::Binary, Some(m)) => format!("MDE @80% = {m}pp (>25pp)"),
                (ReadoutEndpointType::Binary, None) => "MDE @80% > 100pp".to_string(),
                (ReadoutEndpointType::TimeToEvent, Some(m)) => {
                    format!("MDE @80% = HR {m} (<0.55)")
                }
                _ => "wide MDE".to_string(),
            };
            flags.push(ReadoutAuditFlag {
                code: "UNDERPOWERED_DESIGN".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!("Underpowered trial design ({mde_desc})"),
                detail: "Sample size / event count only achieves 80% power for an unusually large effect size; positive findings carry elevated winner's-curse risk.".to_string(),
            });
        }
        if calc.recomputed_p_reliable
            && let (Some(rep_p), Some(rec_p)) = (valid_p, pe.recomputed_p_value)
            && rep_p < alpha_dec
            && rec_p > dec!(0.10)
        {
            flags.push(ReadoutAuditFlag {
                code: "P_VALUE_DISCREPANCY".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!("Reported p={rep_p} vs unadjusted arm check p={rec_p}"),
                detail: "Simple two-arm recomputation diverges from reported p-value; confirm covariate adjustment, stratification, or one-sided testing.".to_string(),
            });
        }
    }

    flags.sort_by(|a, b| {
        flag_severity_rank(a.severity)
            .cmp(&flag_severity_rank(b.severity))
            .then_with(|| a.code.cmp(&b.code))
    });

    // 9. Credibility score (0–100) & statistical verdict
    let mut score = dec!(100);
    for flag in &flags {
        match flag.severity {
            ReadoutFlagSeverity::Critical => score -= dec!(22),
            ReadoutFlagSeverity::Warning => score -= dec!(10),
            ReadoutFlagSeverity::Info => score -= dec!(3),
        }
    }
    if readout.arms.is_empty() && valid_p.is_none() && readout.primary_endpoint_met.is_none() {
        score = score.min(dec!(55));
    } else if sparse_or_uncontrolled {
        score = score.min(dec!(70));
    }
    score = score.clamp(Decimal::ZERO, dec!(100));

    let has_nominal_or_posthoc = flags
        .iter()
        .any(|f| f.code == "NOMINAL_P_VALUE" || f.code == "POST_HOC_SUBGROUP");

    let statistical_verdict = if primary_missed {
        "Failed / Negative".to_string()
    } else if has_nominal_or_posthoc {
        "Nominal / Unadjusted".to_string()
    } else if valid_p.is_none() && readout.primary_endpoint_met.is_none() && readout.arms.is_empty()
    {
        "Incomplete Data".to_string()
    } else if !sparse_or_uncontrolled
        && score >= dec!(75)
        && (valid_p.is_some_and(|p| p < alpha_dec) || readout.primary_endpoint_met == Some(true))
    {
        "Statistically Robust".to_string()
    } else if sparse_or_uncontrolled
        && (valid_p.is_some_and(|p| p < alpha_dec) || readout.primary_endpoint_met == Some(true))
    {
        "Positive (Unverified / Single-Arm)".to_string()
    } else {
        "Borderline / Cautious".to_string()
    };

    ReadoutAuditReport {
        credibility_score: score,
        grade: score_to_grade(score),
        statistical_verdict,
        max_dropout_pct,
        dropout_imbalance_pp,
        power_estimate,
        flags,
    }
}

// ── 2. 5-Pillar Animal-to-Human Translational Fidelity Matrix ──────────────

fn suggested_genetics_score(target_summaries: &[TargetBiologySummary]) -> Option<(u8, String)> {
    let best = target_summaries.iter().max_by_key(|s| {
        let tier_rank = match s.genetic_validation_tier {
            GeneticValidationTier::Strong => 4u8,
            GeneticValidationTier::Moderate => 3,
            GeneticValidationTier::Weak => 2,
            GeneticValidationTier::None => 1,
        };
        (tier_rank, s.genetic_validation_score)
    })?;
    let score = match best.genetic_validation_tier {
        GeneticValidationTier::Strong => 5,
        GeneticValidationTier::Moderate => 3,
        GeneticValidationTier::Weak => 2,
        GeneticValidationTier::None => 1,
    };
    let note = match best.genetic_validation_score {
        Some(val) => format!(
            "Auto-suggested from Open Targets ({:?} genetic validation, score {val}).",
            best.genetic_validation_tier
        ),
        None => format!(
            "Auto-suggested from Open Targets ({:?} genetic validation).",
            best.genetic_validation_tier
        ),
    };
    Some((score, note))
}

/// Pure scorer for the 5-pillar Translational Fidelity Matrix.
/// Auto-suggests the Human Genetics pillar from linked Phase 7B `TargetBiologySummary`
/// when the analyst hasn't manually overridden it.
pub fn score_translational_assessment(
    assessment: Option<&TranslationalAssessment>,
    target_summaries: &[TargetBiologySummary],
    fda_labels: &[FdaDrugLabel],
) -> TranslationalScoreSummary {
    let clamp_opt = |v: Option<u8>| v.map(|s| s.min(5));

    let species_score = assessment.and_then(|a| clamp_opt(a.species_homology_score));
    let pk_pd_score = assessment.and_then(|a| clamp_opt(a.pk_pd_engagement_score));
    let biomarker_score = assessment.and_then(|a| clamp_opt(a.biomarker_bridge_score));
    let manual_genetics = assessment.and_then(|a| clamp_opt(a.human_genetics_score));
    let safety_score = assessment.and_then(|a| clamp_opt(a.safety_margin_score));

    let auto_gen = if manual_genetics.is_none() {
        suggested_genetics_score(target_summaries)
    } else {
        None
    };

    let existing_gen_notes = assessment
        .map(|a| a.human_genetics_notes.trim().to_string())
        .unwrap_or_default();

    let (genetics_score, genetics_auto, genetics_notes) = match manual_genetics {
        Some(s) => (Some(s), false, existing_gen_notes),
        None => match auto_gen {
            Some((s, hint)) => {
                let merged = if existing_gen_notes.is_empty() {
                    hint
                } else {
                    format!("{existing_gen_notes} ({hint})")
                };
                (Some(s), true, merged)
            }
            None => (None, false, existing_gen_notes),
        },
    };

    let pillars = vec![
        TranslationalPillarDetail {
            key: TranslationalPillarKey::SpeciesHomology,
            label: "Species Homology & Model Fidelity".to_string(),
            score: species_score,
            max_score: 5,
            weight_pct: 20,
            is_auto_suggested: false,
            notes: assessment
                .map(|a| a.species_homology_notes.clone())
                .unwrap_or_default(),
        },
        TranslationalPillarDetail {
            key: TranslationalPillarKey::PkPdEngagement,
            label: "PK/PD & Target Engagement".to_string(),
            score: pk_pd_score,
            max_score: 5,
            weight_pct: 25,
            is_auto_suggested: false,
            notes: assessment
                .map(|a| a.pk_pd_engagement_notes.clone())
                .unwrap_or_default(),
        },
        TranslationalPillarDetail {
            key: TranslationalPillarKey::BiomarkerBridge,
            label: "Translational Biomarker Bridge".to_string(),
            score: biomarker_score,
            max_score: 5,
            weight_pct: 20,
            is_auto_suggested: false,
            notes: assessment
                .map(|a| a.biomarker_bridge_notes.clone())
                .unwrap_or_default(),
        },
        TranslationalPillarDetail {
            key: TranslationalPillarKey::HumanGenetics,
            label: "Human Genetic Concordance".to_string(),
            score: genetics_score,
            max_score: 5,
            weight_pct: 20,
            is_auto_suggested: genetics_auto,
            notes: genetics_notes,
        },
        TranslationalPillarDetail {
            key: TranslationalPillarKey::SafetyMargin,
            label: "Safety Margin & Therapeutic Index".to_string(),
            score: safety_score,
            max_score: 5,
            weight_pct: 15,
            is_auto_suggested: false,
            notes: assessment
                .map(|a| a.safety_margin_notes.clone())
                .unwrap_or_default(),
        },
    ];

    let mut weighted_earned = Decimal::ZERO;
    let mut weighted_possible = Decimal::ZERO;
    let mut assessed_pillars = 0usize;
    let mut manual_pillars = 0usize;

    for p in &pillars {
        if let Some(s) = p.score {
            assessed_pillars += 1;
            if !p.is_auto_suggested {
                manual_pillars += 1;
            }
            let w = Decimal::from(p.weight_pct);
            weighted_earned += Decimal::from(s) * w;
            weighted_possible += Decimal::from(p.max_score) * w;
        }
    }

    let (total_score, grade) = if manual_pillars > 0 && weighted_possible > Decimal::ZERO {
        let pct = (weighted_earned * dec!(100) / weighted_possible).round_dp(1);
        let grade = if assessed_pillars >= 2 {
            Some(score_to_grade(pct))
        } else {
            None
        };
        (Some(pct), grade)
    } else {
        (None, None)
    };

    let mut flags = Vec::new();
    if assessed_pillars > 0 && assessed_pillars < 3 {
        flags.push(format!(
            "Incomplete matrix: only {assessed_pillars}/5 pillars assessed"
        ));
    }
    if pk_pd_score.is_some_and(|s| s <= 2) {
        flags.push("Weak PK/PD target engagement (≤2/5) — dose selection risk".to_string());
    }
    if safety_score.is_some_and(|s| s <= 2) {
        flags.push("Narrow preclinical safety margin (≤2/5) — tox attrition risk".to_string());
    }
    if genetics_score.is_some_and(|s| s <= 1) {
        flags.push("No/minimal human genetic concordance (≤1/5)".to_string());
    }
    if fda_labels.iter().any(|l| l.has_boxed_warning) {
        flags.push("FDA class boxed warning present on comparator label(s)".to_string());
    }

    TranslationalScoreSummary {
        total_score,
        grade,
        assessed_pillars,
        pillars,
        flags,
    }
}

// ── 3. Evidence-Anchored PoS Calibration ───────────────────────────────────

/// Infer a `TherapeuticArea` from an indication string when not explicitly set.
pub fn infer_therapeutic_area(indication: &str) -> TherapeuticArea {
    let s = indication.to_ascii_lowercase();
    if s.contains("cancer")
        || s.contains("tumor")
        || s.contains("tumour")
        || s.contains("oncolog")
        || s.contains("carcinoma")
        || s.contains("melanoma")
        || s.contains("sarcoma")
        || s.contains("glioblastoma")
        || s.contains("blastoma")
        || s.contains("glioma")
        || s.contains("mesothelioma")
        || s.contains("myeloma")
        || s.contains("leukemia")
        || s.contains("leukaemia")
        || s.contains("lymphoma")
        || contains_word(&s, "nsclc")
        || contains_word(&s, "sclc")
        || s.contains("solid tumor")
        || s.contains("solid tumour")
    {
        TherapeuticArea::Oncology
    } else if s.contains("alzheimer")
        || s.contains("parkinson")
        || contains_word(&s, "cns")
        || s.contains("neuro")
        || s.contains("epilep")
        || s.contains("depress")
        || s.contains("schizophren")
        || s.contains("bipolar")
        || contains_word(&s, "als")
        || s.contains("migraine")
        || s.contains("multiple sclerosis")
        || s.contains("ataxia")
    {
        TherapeuticArea::NeurologyCns
    } else if s.contains("autoimmune")
        || s.contains("lupus")
        || contains_word(&s, "sle")
        || s.contains("psoriasis")
        || s.contains("arthritis")
        || contains_word(&s, "ibd")
        || s.contains("crohn")
        || s.contains("colitis")
        || s.contains("asthma")
        || s.contains("atopic")
        || s.contains("dermatitis")
        || s.contains("immun")
        || s.contains("inflam")
        || s.contains("myasthenia")
        || s.contains("hidradenitis")
    {
        TherapeuticArea::Immunology
    } else if s.contains("rare")
        || s.contains("orphan")
        || s.contains("duchenne")
        || contains_word(&s, "dmd")
        || contains_word(&s, "sma")
        || s.contains("huntington")
        || s.contains("cystic fibrosis")
        || s.contains("fabry")
        || s.contains("gaucher")
        || s.contains("pompe")
        || s.contains("hemophilia")
        || s.contains("sickle")
        || s.contains("angelman")
        || s.contains("rett")
        || s.contains("amyloidosis")
    {
        TherapeuticArea::RareDisease
    } else if s.contains("cardio")
        || s.contains("heart")
        || s.contains("hypertension")
        || s.contains("obesity")
        || s.contains("diabetes")
        || s.contains("steatohepatitis")
        || contains_word(&s, "mash")
        || contains_word(&s, "nash")
        || s.contains("metabolic")
        || s.contains("lipid")
        || s.contains("cholesterol")
        || s.contains("dyslipidemia")
        || s.contains("atheroscler")
    {
        TherapeuticArea::Cardiometabolic
    } else if s.contains("viral")
        || s.contains("virus")
        || contains_word(&s, "hiv")
        || contains_word(&s, "hbv")
        || contains_word(&s, "hcv")
        || s.contains("hepatitis")
        || s.contains("influenza")
        || contains_word(&s, "rsv")
        || s.contains("covid")
        || s.contains("antibiotic")
        || s.contains("bacterial")
        || s.contains("vaccine")
        || s.contains("infectious")
        || s.contains("malaria")
    {
        TherapeuticArea::InfectiousDisease
    } else if s.contains("macular")
        || contains_word(&s, "amd")
        || s.contains("retinal")
        || s.contains("glaucoma")
        || s.contains("uveitis")
        || s.contains("ophthalm")
        || s.contains("dry eye")
        || s.contains("diabetic retinopathy")
    {
        TherapeuticArea::Ophthalmology
    } else if s.contains("anemia")
        || s.contains("anaemia")
        || s.contains("thrombocyt")
        || contains_word(&s, "mds")
        || s.contains("myelodysplastic")
        || s.contains("hematol")
        || s.contains("polycythemia")
        || s.contains("thalassemia")
    {
        TherapeuticArea::Hematology
    } else {
        TherapeuticArea::Other
    }
}

/// Historical cumulative Likelihood of Approval (LoA %) by Therapeutic Area × Stage,
/// calibrated to published BIO / Citeline / Wong-Siah-Lo industry transition benchmarks.
pub fn historical_pos_base_rate(ta: TherapeuticArea, stage: ProgramStage) -> Decimal {
    match stage {
        ProgramStage::Approved => return dec!(100),
        ProgramStage::Discontinued => return dec!(0),
        _ => {}
    }
    match (ta, stage) {
        (TherapeuticArea::Oncology, ProgramStage::Preclinical) => dec!(3.5),
        (TherapeuticArea::Oncology, ProgramStage::Phase1) => dec!(5.5),
        (TherapeuticArea::Oncology, ProgramStage::Phase1_2) => dec!(8.5),
        (TherapeuticArea::Oncology, ProgramStage::Phase2) => dec!(12.0),
        (TherapeuticArea::Oncology, ProgramStage::Phase2_3) => dec!(22.0),
        (TherapeuticArea::Oncology, ProgramStage::Phase3) => dec!(36.0),
        (TherapeuticArea::Oncology, ProgramStage::Filed) => dec!(82.0),

        (TherapeuticArea::NeurologyCns, ProgramStage::Preclinical) => dec!(4.0),
        (TherapeuticArea::NeurologyCns, ProgramStage::Phase1) => dec!(6.5),
        (TherapeuticArea::NeurologyCns, ProgramStage::Phase1_2) => dec!(10.0),
        (TherapeuticArea::NeurologyCns, ProgramStage::Phase2) => dec!(15.0),
        (TherapeuticArea::NeurologyCns, ProgramStage::Phase2_3) => dec!(28.0),
        (TherapeuticArea::NeurologyCns, ProgramStage::Phase3) => dec!(45.0),
        (TherapeuticArea::NeurologyCns, ProgramStage::Filed) => dec!(83.0),

        (TherapeuticArea::Immunology, ProgramStage::Preclinical) => dec!(6.0),
        (TherapeuticArea::Immunology, ProgramStage::Phase1) => dec!(11.0),
        (TherapeuticArea::Immunology, ProgramStage::Phase1_2) => dec!(16.5),
        (TherapeuticArea::Immunology, ProgramStage::Phase2) => dec!(24.0),
        (TherapeuticArea::Immunology, ProgramStage::Phase2_3) => dec!(40.0),
        (TherapeuticArea::Immunology, ProgramStage::Phase3) => dec!(58.0),
        (TherapeuticArea::Immunology, ProgramStage::Filed) => dec!(87.0),

        (TherapeuticArea::RareDisease, ProgramStage::Preclinical) => dec!(9.0),
        (TherapeuticArea::RareDisease, ProgramStage::Phase1) => dec!(17.0),
        (TherapeuticArea::RareDisease, ProgramStage::Phase1_2) => dec!(24.0),
        (TherapeuticArea::RareDisease, ProgramStage::Phase2) => dec!(32.0),
        (TherapeuticArea::RareDisease, ProgramStage::Phase2_3) => dec!(48.0),
        (TherapeuticArea::RareDisease, ProgramStage::Phase3) => dec!(65.0),
        (TherapeuticArea::RareDisease, ProgramStage::Filed) => dec!(89.0),

        (TherapeuticArea::Cardiometabolic, ProgramStage::Preclinical) => dec!(5.5),
        (TherapeuticArea::Cardiometabolic, ProgramStage::Phase1) => dec!(10.0),
        (TherapeuticArea::Cardiometabolic, ProgramStage::Phase1_2) => dec!(15.0),
        (TherapeuticArea::Cardiometabolic, ProgramStage::Phase2) => dec!(22.0),
        (TherapeuticArea::Cardiometabolic, ProgramStage::Phase2_3) => dec!(37.0),
        (TherapeuticArea::Cardiometabolic, ProgramStage::Phase3) => dec!(55.0),
        (TherapeuticArea::Cardiometabolic, ProgramStage::Filed) => dec!(86.0),

        (TherapeuticArea::InfectiousDisease, ProgramStage::Preclinical) => dec!(8.0),
        (TherapeuticArea::InfectiousDisease, ProgramStage::Phase1) => dec!(15.0),
        (TherapeuticArea::InfectiousDisease, ProgramStage::Phase1_2) => dec!(21.0),
        (TherapeuticArea::InfectiousDisease, ProgramStage::Phase2) => dec!(29.0),
        (TherapeuticArea::InfectiousDisease, ProgramStage::Phase2_3) => dec!(46.0),
        (TherapeuticArea::InfectiousDisease, ProgramStage::Phase3) => dec!(64.0),
        (TherapeuticArea::InfectiousDisease, ProgramStage::Filed) => dec!(89.0),

        (TherapeuticArea::Ophthalmology, ProgramStage::Preclinical) => dec!(7.0),
        (TherapeuticArea::Ophthalmology, ProgramStage::Phase1) => dec!(12.0),
        (TherapeuticArea::Ophthalmology, ProgramStage::Phase1_2) => dec!(18.0),
        (TherapeuticArea::Ophthalmology, ProgramStage::Phase2) => dec!(26.0),
        (TherapeuticArea::Ophthalmology, ProgramStage::Phase2_3) => dec!(42.0),
        (TherapeuticArea::Ophthalmology, ProgramStage::Phase3) => dec!(58.0),
        (TherapeuticArea::Ophthalmology, ProgramStage::Filed) => dec!(87.0),

        (TherapeuticArea::Hematology, ProgramStage::Preclinical) => dec!(7.0),
        (TherapeuticArea::Hematology, ProgramStage::Phase1) => dec!(14.0),
        (TherapeuticArea::Hematology, ProgramStage::Phase1_2) => dec!(20.0),
        (TherapeuticArea::Hematology, ProgramStage::Phase2) => dec!(28.0),
        (TherapeuticArea::Hematology, ProgramStage::Phase2_3) => dec!(44.0),
        (TherapeuticArea::Hematology, ProgramStage::Phase3) => dec!(62.0),
        (TherapeuticArea::Hematology, ProgramStage::Filed) => dec!(88.0),

        (TherapeuticArea::Other, ProgramStage::Preclinical) => dec!(6.0),
        (TherapeuticArea::Other, ProgramStage::Phase1) => dec!(10.0),
        (TherapeuticArea::Other, ProgramStage::Phase1_2) => dec!(15.0),
        (TherapeuticArea::Other, ProgramStage::Phase2) => dec!(21.0),
        (TherapeuticArea::Other, ProgramStage::Phase2_3) => dec!(36.0),
        (TherapeuticArea::Other, ProgramStage::Phase3) => dec!(54.0),
        (TherapeuticArea::Other, ProgramStage::Filed) => dec!(86.0),

        (_, ProgramStage::Approved) => dec!(100),
        (_, ProgramStage::Discontinued) => dec!(0),
    }
}

fn prob_to_logit(p: f64) -> f64 {
    let clamped = p.clamp(0.01, 0.99);
    (clamped / (1.0 - clamped)).ln()
}

fn logit_to_prob_pct(logit: f64) -> f64 {
    let p = 1.0 / (1.0 + (-logit).exp());
    (p * 100.0).clamp(1.0, 99.0)
}

/// Pure Evidence-Anchored PoS Calibration combining historical Phase × TA base rate
/// with 7A (trial design rigor), 7B (human genetics + preclinical literature rigor),
/// and 7C (statistical readout audits, translational fidelity matrix, openFDA class safety).
///
/// Internally delegates to [`calibrate_program_pos_with_factors`] so Tome maintains one
/// unified PoS + 4-factor causal decomposition engine.
pub fn calibrate_program_pos(
    program: &DrugProgram,
    trials: &[ClinicalTrial],
    readouts: &[(&TrialReadout, &ReadoutAuditReport)],
    target_summaries: &[TargetBiologySummary],
    literature_rigor: &[PreclinicalRigorSummary],
    translational: Option<&TranslationalScoreSummary>,
    fda_labels: &[FdaDrugLabel],
) -> PosCalibration {
    calibrate_program_pos_with_factors(
        program,
        trials,
        readouts,
        target_summaries,
        literature_rigor,
        translational,
        fda_labels,
    )
    .0
}

/// Unified PoS calibration returning both [`PosCalibration`] and the per-factor
/// log-odds deltas mapped onto `H_bio`, `H_drug`, `H_trial`, and `H_reg`.
pub fn calibrate_program_pos_with_factors(
    program: &DrugProgram,
    trials: &[ClinicalTrial],
    readouts: &[(&TrialReadout, &ReadoutAuditReport)],
    target_summaries: &[TargetBiologySummary],
    literature_rigor: &[PreclinicalRigorSummary],
    translational: Option<&TranslationalScoreSummary>,
    fda_labels: &[FdaDrugLabel],
) -> (
    PosCalibration,
    Vec<(crate::domain::conviction::CausalFactorKey, Decimal)>,
) {
    let (ta, inferred) = match program.therapeutic_area {
        Some(explicit) => (explicit, false),
        None => (infer_therapeutic_area(&program.indication), true),
    };
    let base_rate_pct = historical_pos_base_rate(ta, program.stage);

    if matches!(
        program.stage,
        ProgramStage::Approved | ProgramStage::Discontinued
    ) {
        let delta_vs_manual_pp = program
            .probability_of_success
            .map(|m| (base_rate_pct - m).round_dp(1));
        return (
            PosCalibration {
                therapeutic_area: ta,
                therapeutic_area_inferred: inferred,
                stage: program.stage,
                base_rate_pct,
                evidence_pos_pct: base_rate_pct,
                manual_pos_pct: program.probability_of_success,
                delta_vs_manual_pp,
                confidence: "High".to_string(),
                evidence_streams_count: 0,
                adjustments: Vec::new(),
            },
            Vec::new(),
        );
    }

    // Collect (source, label, delta_logit, rationale) items across the 6 evidence streams.
    let mut raw_steps: Vec<(&'static str, &'static str, f64, String)> = Vec::new();
    let mut evidence_streams_count = 0usize;

    // Stream 1 (7A): Clinical Trial Design Rigor & Halted Trials
    let trial_scores: Vec<_> = trials
        .iter()
        .filter(|t| !t.overall_status.eq_ignore_ascii_case("WITHDRAWN"))
        .filter_map(score_trial_design)
        .collect();
    let halted_trial = trials.iter().any(|t| {
        matches!(
            t.overall_status.to_ascii_uppercase().as_str(),
            "TERMINATED" | "SUSPENDED" | "WITHDRAWN"
        )
    });
    if !trial_scores.is_empty() || halted_trial {
        evidence_streams_count += 1;
        if let Some(best) = trial_scores.iter().max_by_key(|s| s.total) {
            let total = best.total;
            let (dl, note): (f64, String) = if total >= dec!(80) {
                (
                    0.25,
                    format!(
                        "Lead trial rigor Grade {} ({}/100) supports clean readout.",
                        best.grade, total
                    ),
                )
            } else if total >= dec!(65) {
                (
                    0.10,
                    format!(
                        "Lead trial rigor Grade {} ({}/100) is solid.",
                        best.grade, total
                    ),
                )
            } else if total < dec!(35) {
                (
                    -0.40,
                    format!(
                        "Lead trial rigor Grade {} ({}/100) carries major design bias risk.",
                        best.grade, total
                    ),
                )
            } else if total < dec!(50) {
                (
                    -0.20,
                    format!(
                        "Lead trial rigor Grade {} ({}/100) has notable design limitations.",
                        best.grade, total
                    ),
                )
            } else {
                (
                    0.0,
                    format!(
                        "Lead trial rigor Grade {} ({}/100) is neutral.",
                        best.grade, total
                    ),
                )
            };
            if dl.abs() > 1e-6 {
                raw_steps.push(("trial_rigor", "Trial Design Rigor (7A)", dl, note));
            }
        }
        if halted_trial {
            raw_steps.push((
                "trial_halt",
                "Halted / Terminated Trial (7A)",
                -0.50,
                "Program has a terminated, suspended, or withdrawn clinical trial.".to_string(),
            ));
        }
    }

    // Stream 2 (7B): Open Targets Human Genetic Validation & Safety Liabilities
    if !target_summaries.is_empty() {
        evidence_streams_count += 1;
        let best_tier = target_summaries
            .iter()
            .map(|s| s.genetic_validation_tier)
            .max_by_key(|t| match t {
                GeneticValidationTier::Strong => 4,
                GeneticValidationTier::Moderate => 3,
                GeneticValidationTier::Weak => 2,
                GeneticValidationTier::None => 1,
            })
            .unwrap_or(GeneticValidationTier::None);
        let (dl, note): (f64, String) = match best_tier {
            GeneticValidationTier::Strong => (
                0.45,
                "Strong human genetic validation (Open Targets) historically ~1.6–2× lifts clinical PoS."
                    .to_string(),
            ),
            GeneticValidationTier::Moderate => (
                0.20,
                "Moderate human genetic support (Open Targets) provides modest PoS tailwind."
                    .to_string(),
            ),
            GeneticValidationTier::Weak => (0.0, String::new()),
            GeneticValidationTier::None => (
                -0.12,
                "No human genetic disease link found on Open Targets for linked target(s)."
                    .to_string(),
            ),
        };
        if dl.abs() > 1e-6 {
            raw_steps.push(("target_genetics", "Human Genetic Validation (7B)", dl, note));
        }
        let max_critical_organs = target_summaries
            .iter()
            .map(|s| s.critical_organ_risks.len())
            .max()
            .unwrap_or(0);
        if max_critical_organs >= 2 {
            raw_steps.push((
                "target_safety",
                "Target Organ Safety Risks (7B)",
                -0.15,
                format!(
                    "Linked target carries {max_critical_organs} critical organ safety/expression liabilities."
                ),
            ));
        }
    }

    // Stream 3 (7B): Preclinical Literature Rigor
    if !literature_rigor.is_empty() {
        evidence_streams_count += 1;
        let sum: Decimal = literature_rigor.iter().map(|r| r.score).sum();
        let avg = (sum / Decimal::from(literature_rigor.len() as i64)).round_dp(1);
        if avg >= dec!(75) {
            raw_steps.push((
                "preclinical_rigor",
                "Preclinical Literature Rigor (7B)",
                0.15,
                format!(
                    "Average preclinical rigor score {avg}/100 across {} paper(s).",
                    literature_rigor.len()
                ),
            ));
        } else if avg < dec!(45) {
            raw_steps.push((
                "preclinical_rigor",
                "Preclinical Literature Rigor (7B)",
                -0.20,
                format!(
                    "Low average preclinical rigor score ({avg}/100) raises reproducibility risk."
                ),
            ));
        }
    }

    // Stream 4 (7C): Statistical Readout Audit (ignore incomplete-data placeholders)
    let scored_readouts: Vec<&(&TrialReadout, &ReadoutAuditReport)> = readouts
        .iter()
        .filter(|(_, audit)| audit.statistical_verdict != "Incomplete Data")
        .collect();
    if !scored_readouts.is_empty() {
        evidence_streams_count += 1;
        if let Some((latest_r, latest_audit)) = scored_readouts
            .iter()
            .copied()
            .max_by_key(|(r, _)| (r.readout_date, r.created_at))
        {
            let (dl, note): (f64, String) = match latest_audit.statistical_verdict.as_str() {
                "Statistically Robust" => (
                    0.55,
                    format!(
                        "Readout '{}' passed statistical audit (Grade {}, {}/100).",
                        latest_r.title, latest_audit.grade, latest_audit.credibility_score
                    ),
                ),
                "Positive (Unverified / Single-Arm)" => (
                    0.15,
                    format!(
                        "Readout '{}' reported positive outcome but lacks randomized/complete arm data (Grade {}, {}/100).",
                        latest_r.title, latest_audit.grade, latest_audit.credibility_score
                    ),
                ),
                "Failed / Negative" => (
                    -0.90,
                    format!(
                        "Readout '{}' missed primary endpoint or showed unfavorable direction.",
                        latest_r.title
                    ),
                ),
                "Nominal / Unadjusted" => (
                    -0.45,
                    format!(
                        "Readout '{}' relies on nominal p-value or post-hoc subgroup (Grade {}).",
                        latest_r.title, latest_audit.grade
                    ),
                ),
                "Borderline / Cautious" => (
                    -0.12,
                    format!(
                        "Readout '{}' flagged statistical caveats (Grade {}, {}/100).",
                        latest_r.title, latest_audit.grade, latest_audit.credibility_score
                    ),
                ),
                _ => (0.0, String::new()),
            };
            if dl.abs() > 1e-6 {
                raw_steps.push(("readout_audit", "Statistical Readout Audit (7C)", dl, note));
            }
            let has_prior_failure = latest_audit.statistical_verdict != "Failed / Negative"
                && scored_readouts.iter().any(|(r, a)| {
                    r.id != latest_r.id && a.statistical_verdict == "Failed / Negative"
                });
            if has_prior_failure {
                raw_steps.push((
                    "readout_prior_failure",
                    "Prior Failed Readout (7C)",
                    -0.25,
                    "Program has an earlier failed/negative clinical readout on record."
                        .to_string(),
                ));
            }
        }
    }

    // Stream 5 (7C): Translational Fidelity Matrix
    // Exclude auto-suggested HumanGenetics when Stream 2 already scored Open Targets genetics
    // to prevent double-counting the same target link across Streams 2 and 5.
    if let Some(tr) = translational {
        let exclude_auto_gen = !target_summaries.is_empty();
        let mut earned = Decimal::ZERO;
        let mut possible = Decimal::ZERO;
        let mut manual_count = 0usize;
        let mut effective_count = 0usize;
        for p in &tr.pillars {
            if let Some(s) = p.score {
                if !p.is_auto_suggested {
                    manual_count += 1;
                }
                if exclude_auto_gen && p.is_auto_suggested {
                    continue;
                }
                effective_count += 1;
                let w = Decimal::from(p.weight_pct);
                earned += Decimal::from(s) * w;
                possible += Decimal::from(p.max_score) * w;
            }
        }

        if manual_count >= 2 && possible > Decimal::ZERO {
            evidence_streams_count += 1;
            let score = (earned * dec!(100) / possible).round_dp(1);
            let grade = score_to_grade(score);
            let (dl, note): (f64, String) = if score >= dec!(80) {
                (
                    0.35,
                    format!(
                        "Strong animal-to-human translational fidelity (Grade {grade}, {score}/100 across {effective_count} non-overlapping pillars)."
                    ),
                )
            } else if score >= dec!(65) {
                (
                    0.15,
                    format!(
                        "Solid translational fidelity (Grade {grade}, {score}/100 across {effective_count} non-overlapping pillars)."
                    ),
                )
            } else if score < dec!(35) {
                (
                    -0.40,
                    format!(
                        "Weak translational fidelity (Grade {grade}, {score}/100) indicates high clinical translation risk."
                    ),
                )
            } else if score < dec!(50) {
                (
                    -0.20,
                    format!("Below-average translational fidelity (Grade {grade}, {score}/100)."),
                )
            } else {
                (0.0, String::new())
            };
            if dl.abs() > 1e-6 {
                raw_steps.push((
                    "translational_matrix",
                    "Translational Fidelity Matrix (7C)",
                    dl,
                    note,
                ));
            }
        }
    }

    // Stream 6 (7C): openFDA Class Safety & SoC Labels
    if !fda_labels.is_empty() {
        evidence_streams_count += 1;
        let boxed_count = fda_labels.iter().filter(|l| l.has_boxed_warning).count();
        let clean_soc = fda_labels
            .iter()
            .any(|l| l.is_soc_benchmark && !l.has_boxed_warning);
        if boxed_count > 0 {
            raw_steps.push((
                "fda_class_safety",
                "FDA Class Boxed Warning (7C)",
                -0.18,
                format!(
                    "{boxed_count} pinned FDA class/SoC label(s) carry a Boxed Warning, elevating regulatory/REMS hurdle."
                ),
            ));
        } else if clean_soc {
            raw_steps.push((
                "fda_class_safety",
                "FDA Approved Class Precedent (7C)",
                0.10,
                "Pinned approved FDA SoC label in class with no Boxed Warning supports regulatory precedent."
                    .to_string(),
            ));
        }
    }

    // Apply log-odds adjustments tracking the true unclamped cumulative shift so final
    // calibrated PoS is order-independent (clamped to [-1.6, +1.6]) while preserving
    // exact waterfall additivity: base_rate_pct + sum(delta_pp) == evidence_pos_pct.
    let base_logit = prob_to_logit(base_rate_pct.to_f64().unwrap_or(15.0) / 100.0);
    let mut unclamped_shift = 0.0_f64;
    let mut running_pct = base_rate_pct;
    let mut adjustments = Vec::with_capacity(raw_steps.len());
    let mut factor_deltas = Vec::with_capacity(raw_steps.len());

    for (source, label, dl, rationale) in raw_steps {
        let factor_key = crate::engine::conviction_tree::map_evidence_source_to_factor(source);
        if let Some(dl_dec) = dec_from_f64_dp(dl, 2) {
            factor_deltas.push((factor_key, dl_dec));
        }
        unclamped_shift += dl;
        let next_shift = unclamped_shift.clamp(-1.6, 1.6);
        let next_pct_f = logit_to_prob_pct(base_logit + next_shift);
        let next_pct = dec_from_f64_dp(next_pct_f, 1).unwrap_or(running_pct);
        let delta_pp = (next_pct - running_pct).round_dp(1);
        running_pct = next_pct;
        let final_rationale = if delta_pp == Decimal::ZERO {
            format!("{rationale} (absorbed by ±1.6 log-odds cap)")
        } else {
            rationale
        };
        adjustments.push(PosAdjustment {
            source: source.to_string(),
            label: label.to_string(),
            delta_pp,
            rationale: final_rationale,
        });
    }

    let evidence_pos_pct = running_pct;
    let delta_vs_manual_pp = program
        .probability_of_success
        .map(|m| (evidence_pos_pct - m).round_dp(1));

    let confidence = if evidence_streams_count >= 4 {
        "High".to_string()
    } else if evidence_streams_count >= 2 {
        "Medium".to_string()
    } else {
        "Low".to_string()
    };

    (
        PosCalibration {
            therapeutic_area: ta,
            therapeutic_area_inferred: inferred,
            stage: program.stage,
            base_rate_pct,
            evidence_pos_pct,
            manual_pos_pct: program.probability_of_success,
            delta_vs_manual_pp,
            confidence,
            evidence_streams_count,
            adjustments,
        },
        factor_deltas,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::clinical_evidence::ReadoutSource;
    use crate::domain::research::DrugModality;
    use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId, FdaLabelId, TrialReadoutId};
    use chrono::Utc;

    fn sample_readout() -> TrialReadout {
        let now = Utc::now();
        TrialReadout {
            id: TrialReadoutId::new(),
            trial_id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: Some(DrugProgramId::new()),
            title: "Phase 3 Primary Readout".to_string(),
            readout_date: None,
            source: ReadoutSource::PressRelease,
            source_url: None,
            is_interim: false,
            primary_endpoint_name: "ACR50 at Week 24".to_string(),
            endpoint_type: ReadoutEndpointType::Binary,
            analysis_population: ReadoutAnalysisPopulation::Itt,
            effect_size_label: "+24% vs placebo".to_string(),
            hazard_ratio: None,
            ci_lower: Some(dec!(12.0)),
            ci_upper: Some(dec!(36.0)),
            p_value: Some(dec!(0.0004)),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(true),
            arms: vec![
                ReadoutArmResult {
                    arm_name: "Drug 100mg".to_string(),
                    is_control: false,
                    enrolled_n: Some(150),
                    analyzed_n: Some(145),
                    discontinued_n: Some(5),
                    responder_n: Some(72),
                    response_rate_pct: Some(dec!(49.7)),
                    ..Default::default()
                },
                ReadoutArmResult {
                    arm_name: "Placebo".to_string(),
                    is_control: true,
                    enrolled_n: Some(150),
                    analyzed_n: Some(144),
                    discontinued_n: Some(6),
                    responder_n: Some(36),
                    response_rate_pct: Some(dec!(25.0)),
                    ..Default::default()
                },
            ],
            raw_notes: "Pre-specified ITT hierarchical endpoint met.".to_string(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn clean_well_powered_binary_readout_audits_as_grade_a_robust() {
        let readout = sample_readout();
        let report = audit_trial_readout(&readout);

        assert_eq!(report.grade, "A");
        assert_eq!(report.statistical_verdict, "Statistically Robust");
        assert!(
            report.flags.is_empty(),
            "unexpected flags: {:?}",
            report.flags
        );
        let pe = report.power_estimate.expect("power estimate");
        assert_eq!(pe.method, "two_proportion_z");
        assert!(pe.estimated_power_pct.unwrap() >= dec!(95));
        assert!(pe.recomputed_p_value.unwrap() < dec!(0.001));
    }

    #[test]
    fn readout_auditor_flags_post_hoc_nominal_p_and_dropout_imbalance() {
        let mut readout = sample_readout();
        readout.analysis_population = ReadoutAnalysisPopulation::PostHocSubgroup;
        readout.p_value_is_nominal = true;
        readout.p_value = Some(dec!(0.041));
        readout.arms[0].discontinued_n = Some(45); // 30% dropout vs 4% placebo -> 26pp imbalance
        readout.raw_notes =
            "Post-hoc responder subgroup showed a favorable trend with nominal p=0.041."
                .to_string();

        let report = audit_trial_readout(&readout);
        let codes: Vec<&str> = report.flags.iter().map(|f| f.code.as_str()).collect();
        assert!(codes.contains(&"POST_HOC_SUBGROUP"));
        assert!(codes.contains(&"NOMINAL_P_VALUE"));
        assert!(codes.contains(&"DROPOUT_IMBALANCE_SEVERE"));
        assert!(codes.contains(&"HIGH_ATTRITION"));
        assert!(codes.contains(&"PR_TREND_LANGUAGE"));
        assert_eq!(report.statistical_verdict, "Nominal / Unadjusted");
        assert!(report.credibility_score < dec!(35));
        assert_eq!(report.grade, "F");
    }

    #[test]
    fn schoenfeld_tte_power_and_ci_check() {
        let mut readout = sample_readout();
        readout.endpoint_type = ReadoutEndpointType::TimeToEvent;
        readout.hazard_ratio = Some(dec!(0.65));
        readout.ci_lower = Some(dec!(0.48));
        readout.ci_upper = Some(dec!(0.88));
        readout.p_value = Some(dec!(0.005));
        readout.arms[0].enrolled_n = Some(200);
        readout.arms[0].analyzed_n = Some(200);
        readout.arms[0].responder_n = Some(90); // events
        readout.arms[1].enrolled_n = Some(200);
        readout.arms[1].analyzed_n = Some(200);
        readout.arms[1].responder_n = Some(120); // events

        let report = audit_trial_readout(&readout);
        let pe = report.power_estimate.expect("tte power");
        assert_eq!(pe.method, "schoenfeld_logrank");
        assert!(pe.estimated_power_pct.unwrap() >= dec!(80));
        assert!(pe.mde_at_80_power.unwrap() < dec!(0.75));
    }

    #[test]
    fn translational_matrix_auto_suggests_genetics_and_flags_weak_pillars() {
        let target_summary = TargetBiologySummary {
            genetic_validation_score: Some(dec!(0.78)),
            genetic_validation_tier: GeneticValidationTier::Strong,
            matched_disease: Some("NSCLC".to_string()),
            associated_disease_count: 12,
            tractability_summary: Vec::new(),
            safety_liability_count: 0,
            critical_organ_risks: Vec::new(),
            flags: Vec::new(),
        };
        let assessment = TranslationalAssessment {
            program_id: DrugProgramId::new(),
            asset_id: AssetId::new(),
            species_homology_score: Some(4),
            species_homology_notes: "NHP cross-reactive".to_string(),
            pk_pd_engagement_score: Some(2),
            pk_pd_engagement_notes: "Target engagement unclear".to_string(),
            biomarker_bridge_score: Some(4),
            biomarker_bridge_notes: "Validated PD marker".to_string(),
            human_genetics_score: None, // should auto-suggest 5 from Strong target genetics
            human_genetics_notes: String::new(),
            safety_margin_score: Some(2),
            safety_margin_notes: "3x NOAEL".to_string(),
            updated_at: Utc::now(),
        };
        let summary = score_translational_assessment(Some(&assessment), &[target_summary], &[]);
        assert_eq!(summary.assessed_pillars, 5);
        let gen_pillar = summary
            .pillars
            .iter()
            .find(|p| p.key == TranslationalPillarKey::HumanGenetics)
            .unwrap();
        assert_eq!(gen_pillar.score, Some(5));
        assert!(gen_pillar.is_auto_suggested);
        assert!(summary.total_score.unwrap() > dec!(60));
        assert!(summary.flags.iter().any(|f| f.contains("PK/PD")));
        assert!(summary.flags.iter().any(|f| f.contains("safety margin")));
    }

    #[test]
    fn pos_calibration_combines_base_rate_with_7a_7b_7c_signals_additively() {
        let now = Utc::now();
        let program = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: AssetId::new(),
            name: "TOM-101".to_string(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "TYK2 inhibitor".to_string(),
            indication: "Plaque Psoriasis (Autoimmune)".to_string(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(2_000_000_000)),
            probability_of_success: Some(dec!(30)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: Some(dec!(3.5)),
            source: "manual".to_string(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };

        let target_summary = TargetBiologySummary {
            genetic_validation_score: Some(dec!(0.85)),
            genetic_validation_tier: GeneticValidationTier::Strong,
            matched_disease: Some("Psoriasis".to_string()),
            associated_disease_count: 5,
            tractability_summary: Vec::new(),
            safety_liability_count: 0,
            critical_organ_risks: Vec::new(),
            flags: Vec::new(),
        };
        let readout = sample_readout();
        let audit = audit_trial_readout(&readout);
        let fda_label = FdaDrugLabel {
            id: FdaLabelId::new(),
            program_id: program.id,
            asset_id: program.asset_id,
            set_id: "set-1".to_string(),
            brand_name: "ClassDrug".to_string(),
            generic_name: "classdrug".to_string(),
            manufacturer: None,
            application_number: Some("NDA123456".to_string()),
            pharm_class: vec!["JAK Inhibitor [EPC]".to_string()],
            route: vec!["ORAL".to_string()],
            indications_and_usage: None,
            boxed_warning: Some("SERIOUS INFECTIONS AND MACE".to_string()),
            has_boxed_warning: true,
            warnings_and_cautions: None,
            adverse_reactions_summary: None,
            clinical_pharmacology: None,
            clinical_studies: None,
            dosage_and_administration: None,
            effective_time: Some("20250101".to_string()),
            is_soc_benchmark: true,
            notes: String::new(),
            fetched_at: now,
            created_at: now,
            updated_at: now,
        };

        let cal = calibrate_program_pos(
            &program,
            &[],
            &[(&readout, &audit)],
            &[target_summary],
            &[],
            None,
            &[fda_label],
        );

        assert_eq!(cal.therapeutic_area, TherapeuticArea::Immunology);
        assert!(cal.therapeutic_area_inferred);
        assert_eq!(cal.base_rate_pct, dec!(24.0));
        // Strong genetics (+0.45) + robust readout (+0.55) - FDA boxed warning (-0.18) -> net lift
        assert!(cal.evidence_pos_pct > cal.base_rate_pct);
        // Verify exact waterfall additivity: base + sum(delta_pp) == evidence_pos_pct
        let sum_deltas: Decimal = cal.adjustments.iter().map(|a| a.delta_pp).sum();
        assert_eq!(cal.base_rate_pct + sum_deltas, cal.evidence_pos_pct);
        assert_eq!(
            cal.delta_vs_manual_pp,
            Some(cal.evidence_pos_pct - dec!(30))
        );
    }

    #[test]
    fn unfavorable_tte_and_binary_harm_audit_as_failed_negative() {
        let mut tte = sample_readout();
        tte.endpoint_type = ReadoutEndpointType::TimeToEvent;
        tte.hazard_ratio = Some(dec!(1.60));
        tte.ci_lower = Some(dec!(1.20));
        tte.ci_upper = Some(dec!(2.13));
        tte.p_value = Some(dec!(0.001));
        tte.primary_endpoint_met = None;
        tte.arms[0].responder_n = Some(100);
        tte.arms[1].responder_n = Some(70);

        let report = audit_trial_readout(&tte);
        assert_eq!(report.statistical_verdict, "Failed / Negative");
        assert!(
            report
                .flags
                .iter()
                .any(|f| f.code == "UNFAVORABLE_EFFECT_DIRECTION")
        );

        let mut bin = sample_readout();
        bin.primary_endpoint_met = None;
        bin.arms[0].response_rate_pct = Some(dec!(15.0));
        bin.arms[1].response_rate_pct = Some(dec!(45.0));
        let bin_report = audit_trial_readout(&bin);
        assert_eq!(bin_report.statistical_verdict, "Failed / Negative");
        assert!(
            bin_report
                .flags
                .iter()
                .any(|f| f.code == "UNFAVORABLE_EFFECT_DIRECTION")
        );
    }

    #[test]
    fn sparse_and_single_arm_readouts_are_capped_and_not_robust() {
        let mut sparse = sample_readout();
        sparse.arms.clear();
        sparse.ci_lower = None;
        sparse.ci_upper = None;
        sparse.p_value = Some(dec!(0.04));
        let sparse_rep = audit_trial_readout(&sparse);
        assert!(sparse_rep.credibility_score <= dec!(70));
        assert_ne!(sparse_rep.statistical_verdict, "Statistically Robust");
        assert!(
            sparse_rep
                .flags
                .iter()
                .any(|f| f.code == "MISSING_ARM_DATA")
        );

        let mut single = sample_readout();
        single.arms.truncate(1);
        single.p_value = None;
        single.primary_endpoint_met = Some(true);
        let single_rep = audit_trial_readout(&single);
        assert!(single_rep.credibility_score <= dec!(70));
        assert_ne!(single_rep.statistical_verdict, "Statistically Robust");
        assert!(
            single_rep
                .flags
                .iter()
                .any(|f| f.code == "SINGLE_ARM_UNCONTROLLED")
        );
    }

    #[test]
    fn welch_student_t_matches_tabulated_small_sample_p_and_phase3_not_flagged_underpowered() {
        // N=10/10, sd1=sd2=1.0 -> se = sqrt(0.2) = 0.4472136, df = 18;
        // diff = 2.100922 * se = 0.93956 -> exact two-sided Student-t p = 0.0500 (vs Normal Z 0.0357).
        let mut cont = sample_readout();
        cont.endpoint_type = ReadoutEndpointType::Continuous;
        cont.p_value = Some(dec!(0.05));
        cont.arms[0].enrolled_n = Some(10);
        cont.arms[0].analyzed_n = Some(10);
        cont.arms[0].discontinued_n = Some(0);
        cont.arms[0].mean_change = Some(dec!(0.9396));
        cont.arms[0].sd = Some(dec!(1.0));
        cont.arms[1].enrolled_n = Some(10);
        cont.arms[1].analyzed_n = Some(10);
        cont.arms[1].discontinued_n = Some(0);
        cont.arms[1].mean_change = Some(dec!(0.0));
        cont.arms[1].sd = Some(dec!(1.0));

        let rep = audit_trial_readout(&cont);
        let rec_p = rep.power_estimate.unwrap().recomputed_p_value.unwrap();
        assert!(
            (rec_p - dec!(0.0500)).abs() <= dec!(0.0010),
            "expected Welch Student-t p ~0.0500, got {rec_p}"
        );

        // Large Phase 3 trial (N=1000/1000) with borderline p=0.025 must NOT be flagged underpowered.
        let mut big = sample_readout();
        big.p_value = Some(dec!(0.025));
        big.arms[0].enrolled_n = Some(1000);
        big.arms[0].analyzed_n = Some(1000);
        big.arms[0].discontinued_n = Some(20);
        big.arms[0].response_rate_pct = Some(dec!(35.0));
        big.arms[1].enrolled_n = Some(1000);
        big.arms[1].analyzed_n = Some(1000);
        big.arms[1].discontinued_n = Some(20);
        big.arms[1].response_rate_pct = Some(dec!(30.3));
        let big_rep = audit_trial_readout(&big);
        assert!(
            !big_rep
                .flags
                .iter()
                .any(|f| f.code == "UNDERPOWERED_DESIGN"),
            "unexpected underpowered flag on N=1000/1000: {:?}",
            big_rep.flags
        );
    }

    #[test]
    fn notes_only_secondary_nominal_mention_and_negations_do_not_flip_clean_itt() {
        let mut r = sample_readout();
        r.raw_notes = "No post-hoc exclusions. Secondary endpoint achieved nominal p=0.03.".into();
        let rep = audit_trial_readout(&r);
        assert_eq!(rep.statistical_verdict, "Statistically Robust");
        assert!(!rep.flags.iter().any(|f| f.code == "POST_HOC_SUBGROUP"));
        assert!(!rep.flags.iter().any(|f| f.code == "NOMINAL_P_VALUE"));
        assert!(rep.flags.iter().any(|f| f.code == "NOTES_NOMINAL_MENTION"));
    }

    #[test]
    fn pos_calibration_unclamped_sum_is_order_independent_and_avoids_genetics_double_count() {
        let now = Utc::now();
        let program = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: AssetId::new(),
            name: "ORD-1".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "MoA".into(),
            indication: "Plaque Psoriasis".into(),
            therapeutic_area: Some(TherapeuticArea::Immunology),
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: None,
            probability_of_success: None,
            ownership_pct: None,
            peak_sales_multiple: None,
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
        let target_summary = TargetBiologySummary {
            genetic_validation_score: Some(dec!(0.90)),
            genetic_validation_tier: GeneticValidationTier::Strong,
            matched_disease: Some("Psoriasis".into()),
            associated_disease_count: 5,
            tractability_summary: Vec::new(),
            safety_liability_count: 0,
            critical_organ_risks: Vec::new(),
            flags: Vec::new(),
        };
        // Only 1 manual pillar + auto-suggested Strong genetics -> must NOT trigger Stream 5.
        let one_pillar_assessment = TranslationalAssessment {
            program_id: program.id,
            asset_id: program.asset_id,
            species_homology_score: Some(5),
            species_homology_notes: String::new(),
            pk_pd_engagement_score: None,
            pk_pd_engagement_notes: String::new(),
            biomarker_bridge_score: None,
            biomarker_bridge_notes: String::new(),
            human_genetics_score: None,
            human_genetics_notes: String::new(),
            safety_margin_score: None,
            safety_margin_notes: String::new(),
            updated_at: now,
        };
        let tr = score_translational_assessment(
            Some(&one_pillar_assessment),
            std::slice::from_ref(&target_summary),
            &[],
        );
        let cal = calibrate_program_pos(
            &program,
            &[],
            &[],
            std::slice::from_ref(&target_summary),
            &[],
            Some(&tr),
            &[],
        );
        assert!(
            !cal.adjustments
                .iter()
                .any(|a| a.source == "translational_matrix"),
            "1 manual pillar + auto genetics must not double-count into Stream 5"
        );

        // Unclamped total shift check: Strong genetics (+0.45) + Robust readout (+0.55) +
        // Preclinical (+0.15) + Strong 4-pillar manual translational (+0.35) + Trial rigor (+0.25)
        // = +1.75, followed by FDA boxed warning (-0.18) -> true sum is +1.57 (NOT clamped 1.60 - 0.18 = 1.42).
        let base_logit = prob_to_logit(0.24);
        let expected_pct = dec_from_f64_dp(logit_to_prob_pct(base_logit + 1.57), 1).unwrap();
        let full_tr = TranslationalAssessment {
            pk_pd_engagement_score: Some(5),
            biomarker_bridge_score: Some(5),
            safety_margin_score: Some(5),
            ..one_pillar_assessment
        };
        let tr_full = score_translational_assessment(
            Some(&full_tr),
            std::slice::from_ref(&target_summary),
            &[],
        );
        let readout = sample_readout();
        let audit = audit_trial_readout(&readout);
        let high_rigor_lit = PreclinicalRigorSummary {
            score: dec!(85),
            grade: crate::domain::target_biology::PreclinicalRigorGrade::A,
            evaluated_count: 7,
            passed_count: 6,
            total_criteria: 7,
            red_flags: Vec::new(),
        };
        let fda = FdaDrugLabel {
            id: FdaLabelId::new(),
            program_id: program.id,
            asset_id: program.asset_id,
            set_id: "s1".into(),
            brand_name: "Drug".into(),
            generic_name: "drug".into(),
            manufacturer: None,
            application_number: None,
            pharm_class: Vec::new(),
            route: Vec::new(),
            indications_and_usage: None,
            boxed_warning: Some("BOX".into()),
            has_boxed_warning: true,
            warnings_and_cautions: None,
            adverse_reactions_summary: None,
            clinical_pharmacology: None,
            clinical_studies: None,
            dosage_and_administration: None,
            effective_time: None,
            is_soc_benchmark: true,
            notes: String::new(),
            fetched_at: now,
            created_at: now,
            updated_at: now,
        };
        let trial = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: program.asset_id,
            program_id: Some(program.id),
            nct_id: "NCT99999999".into(),
            brief_title: "Phase 3 Randomized Double-Blind".into(),
            phase: "PHASE3".into(),
            overall_status: "ACTIVE_NOT_RECRUITING".into(),
            conditions: vec!["Psoriasis".into()],
            interventions: vec!["Drug".into()],
            enrollment: Some(400),
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: Some(crate::domain::research::TrialProtocolDetails {
                study_type: Some("INTERVENTIONAL".into()),
                allocation: Some("RANDOMIZED".into()),
                intervention_model: Some("PARALLEL".into()),
                masking: Some("DOUBLE".into()),
                masked_roles: vec!["PARTICIPANT".into(), "INVESTIGATOR".into()],
                primary_purpose: Some("TREATMENT".into()),
                enrollment_type: Some("ACTUAL".into()),
                site_count: Some(50),
                countries: vec!["United States".into()],
                primary_outcomes: vec![crate::domain::research::TrialOutcome {
                    measure: "Overall Survival".into(),
                    time_frame: Some("24 months".into()),
                    description: None,
                }],
                arm_groups: vec![
                    crate::domain::research::TrialArmGroup {
                        label: "Active".into(),
                        arm_type: Some("EXPERIMENTAL".into()),
                        description: None,
                        intervention_names: Vec::new(),
                    },
                    crate::domain::research::TrialArmGroup {
                        label: "Placebo".into(),
                        arm_type: Some("PLACEBO_COMPARATOR".into()),
                        description: None,
                        intervention_names: Vec::new(),
                    },
                ],
                ..Default::default()
            }),
            endpoint_hardness_override: None,
            source: "manual".into(),
            external_id: None,
            last_synced_at: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };
        let cal2 = calibrate_program_pos(
            &program,
            &[trial],
            &[(&readout, &audit)],
            &[target_summary],
            &[high_rigor_lit],
            Some(&tr_full),
            &[fda],
        );
        assert_eq!(cal2.evidence_pos_pct, expected_pct);
        let sum_d: Decimal = cal2.adjustments.iter().map(|a| a.delta_pp).sum();
        assert_eq!(cal2.base_rate_pct + sum_d, cal2.evidence_pos_pct);
    }

    #[test]
    fn infer_therapeutic_area_avoids_acronym_false_positives() {
        assert_ne!(
            infer_therapeutic_area("Measles"),
            TherapeuticArea::Immunology
        );
        assert_ne!(
            infer_therapeutic_area("Chronic Urticaria (Hives)"),
            TherapeuticArea::InfectiousDisease
        );
        assert_ne!(
            infer_therapeutic_area("Small Vessel Disease"),
            TherapeuticArea::RareDisease
        );
        assert_ne!(
            infer_therapeutic_area("Solid Organ Transplant Rejection"),
            TherapeuticArea::Oncology
        );
        assert_eq!(
            infer_therapeutic_area("Non-alcoholic steatohepatitis"),
            TherapeuticArea::Cardiometabolic
        );
        assert_eq!(
            infer_therapeutic_area("Pediatric Neuroblastoma"),
            TherapeuticArea::Oncology
        );
        assert_eq!(
            infer_therapeutic_area("Systemic Lupus (SLE)"),
            TherapeuticArea::Immunology
        );
    }
}
