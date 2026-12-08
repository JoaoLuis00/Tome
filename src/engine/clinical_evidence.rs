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
    arm.analyzed_n.or(arm.enrolled_n).filter(|&n| n > 0)
}

fn arm_dropout_pct(arm: &ReadoutArmResult) -> Option<Decimal> {
    if let (Some(enrolled), Some(disc)) = (arm.enrolled_n, arm.discontinued_n)
        && enrolled > 0
        && disc >= 0
    {
        let pct = Decimal::from(disc) * dec!(100) / Decimal::from(enrolled);
        return Some(pct.clamp(Decimal::ZERO, dec!(100)).round_dp(1));
    }
    if let (Some(enrolled), Some(analyzed)) = (arm.enrolled_n, arm.analyzed_n)
        && enrolled > 0
        && analyzed >= 0
        && analyzed <= enrolled
    {
        let pct = Decimal::from(enrolled - analyzed) * dec!(100) / Decimal::from(enrolled);
        return Some(pct.clamp(Decimal::ZERO, dec!(100)).round_dp(1));
    }
    arm.ae_discontinuation_pct
        .filter(|&v| v >= Decimal::ZERO && v <= dec!(100))
        .map(|v| v.round_dp(1))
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
        .or_else(|| {
            arms.iter().find(|a| {
                let lower = a.arm_name.to_ascii_lowercase();
                lower.contains("placebo")
                    || lower.contains("control")
                    || lower.contains("soc")
                    || lower.contains("standard of care")
            })
        })
        .or_else(|| arms.last())?;

    // Choose the active treatment arm with the largest sample size (or first non-control).
    let treatment = arms
        .iter()
        .filter(|a| !std::ptr::eq(*a, control))
        .max_by_key(|a| arm_sample_size(a).unwrap_or(0))?;

    Some((treatment, control))
}

fn estimate_statistical_power(
    readout: &TrialReadout,
    alpha: f64,
) -> Option<StatisticalPowerEstimate> {
    let z_alpha = norm_inv(1.0 - alpha / 2.0);
    let z_beta_80 = norm_inv(0.80);

    match readout.endpoint_type {
        ReadoutEndpointType::Binary => {
            let (tx, ctrl) = pick_treatment_and_control(&readout.arms)?;
            let n1 = arm_sample_size(tx)?;
            let n2 = arm_sample_size(ctrl)?;
            let p1 = arm_proportion(tx)?;
            let p2 = arm_proportion(ctrl)?;
            let diff = p1 - p2;
            let p_pool = (p1 * n1 as f64 + p2 * n2 as f64) / (n1 + n2) as f64;
            let se_null = (p_pool * (1.0 - p_pool) * (1.0 / n1 as f64 + 1.0 / n2 as f64)).sqrt();
            let se_alt = (p1 * (1.0 - p1) / n1 as f64 + p2 * (1.0 - p2) / n2 as f64).sqrt();

            let recomputed_p = if se_null > 1e-9 {
                let z = (diff / se_null).abs();
                let p = 2.0 * (1.0 - norm_cdf(z));
                dec_from_f64_dp(p, 4)
            } else {
                None
            };

            let power_pct = if se_alt > 1e-9 {
                let z_obs = diff.abs() / se_alt;
                let power = norm_cdf(z_obs - z_alpha) + norm_cdf(-z_obs - z_alpha);
                dec_from_f64_dp(power * 100.0, 1)
            } else {
                None
            };

            // MDE at 80% power around control baseline p2 (fallback 0.5 if p2 extreme).
            let p_ref = p2.clamp(0.05, 0.95);
            let se_mde = (p_ref * (1.0 - p_ref) * (1.0 / n1 as f64 + 1.0 / n2 as f64)).sqrt();
            let mde_pp = dec_from_f64_dp((z_alpha + z_beta_80) * se_mde * 100.0, 1);

            Some(StatisticalPowerEstimate {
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
            })
        }
        ReadoutEndpointType::Continuous => {
            let (tx, ctrl) = pick_treatment_and_control(&readout.arms)?;
            let n1 = arm_sample_size(tx)?;
            let n2 = arm_sample_size(ctrl)?;
            let m1 = tx.mean_change?.to_f64()?;
            let m2 = ctrl.mean_change?.to_f64()?;
            let sd1 = tx.sd?.to_f64()?.abs();
            let sd2 = ctrl.sd?.to_f64()?.abs();
            if sd1 <= 1e-9 || sd2 <= 1e-9 {
                return None;
            }
            let diff = m1 - m2;
            let se = (sd1 * sd1 / n1 as f64 + sd2 * sd2 / n2 as f64).sqrt();
            if se <= 1e-9 {
                return None;
            }
            let z = (diff / se).abs();
            let p = 2.0 * (1.0 - norm_cdf(z));
            let power = norm_cdf(z - z_alpha) + norm_cdf(-z - z_alpha);
            let mde = (z_alpha + z_beta_80) * se;

            Some(StatisticalPowerEstimate {
                method: "two_sample_welch".to_string(),
                treatment_n: n1,
                control_n: n2,
                observed_effect: dec_from_f64_dp(diff, 2).unwrap_or(Decimal::ZERO),
                estimated_power_pct: dec_from_f64_dp(power * 100.0, 1),
                mde_at_80_power: dec_from_f64_dp(mde, 2),
                recomputed_p_value: dec_from_f64_dp(p, 4),
                note: format!(
                    "Welch two-sample mean check (Δ={:.2}, SE={:.2}, N={}/{}); MDE is detectable mean difference at 80% power.",
                    diff, se, n1, n2
                ),
            })
        }
        ReadoutEndpointType::TimeToEvent => {
            let hr = readout.hazard_ratio?.to_f64()?;
            if hr <= 0.0 || !hr.is_finite() {
                return None;
            }
            let (n1, n2, events) =
                if let Some((tx, ctrl)) = pick_treatment_and_control(&readout.arms) {
                    let n1 = arm_sample_size(tx).unwrap_or(0);
                    let n2 = arm_sample_size(ctrl).unwrap_or(0);
                    let explicit_events = tx
                        .responder_n
                        .zip(ctrl.responder_n)
                        .map(|(e1, e2)| e1 + e2)
                        .filter(|&e| e > 0);
                    let est_events =
                        explicit_events.unwrap_or(((n1 + n2) as f64 * 0.55).round() as i64);
                    (n1, n2, est_events)
                } else {
                    return None;
                };
            if n1 <= 0 || n2 <= 0 || events < 10 {
                return None;
            }
            let alloc = n1 as f64 / (n1 + n2) as f64;
            let info = (events as f64 * alloc * (1.0 - alloc)).sqrt();
            let z_obs = hr.ln().abs() * info;
            let power = norm_cdf(z_obs - z_alpha) + norm_cdf(-z_obs - z_alpha);
            let recomputed_p = 2.0 * (1.0 - norm_cdf(z_obs));
            // Detectable HR (<1) at 80% power: exp(-(z_alpha + z_beta) / info)
            let mde_hr = (-((z_alpha + z_beta_80) / info)).exp();

            Some(StatisticalPowerEstimate {
                method: "schoenfeld_logrank".to_string(),
                treatment_n: n1,
                control_n: n2,
                observed_effect: dec_from_f64_dp(hr, 2).unwrap_or(Decimal::ZERO),
                estimated_power_pct: dec_from_f64_dp(power * 100.0, 1),
                mde_at_80_power: dec_from_f64_dp(mde_hr, 2),
                recomputed_p_value: dec_from_f64_dp(recomputed_p, 4),
                note: format!(
                    "Schoenfeld log-rank approximation (HR={:.2}, ~{} events across N={}/{}); MDE is strongest HR ≤ value detectable at 80% power.",
                    hr, events, n1, n2
                ),
            })
        }
        ReadoutEndpointType::Other => None,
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

    let power_estimate = estimate_statistical_power(readout, alpha_f64);

    // 1. Dropout & attrition imbalance analysis
    let mut max_dropout_pct: Option<Decimal> = None;
    let mut tx_dropouts: Vec<Decimal> = Vec::new();
    let mut ctrl_dropouts: Vec<Decimal> = Vec::new();

    for arm in &readout.arms {
        if let Some(dp) = arm_dropout_pct(arm) {
            max_dropout_pct = Some(max_dropout_pct.map_or(dp, |cur| cur.max(dp)));
            let is_ctrl = arm.is_control
                || arm.arm_name.to_ascii_lowercase().contains("placebo")
                || arm.arm_name.to_ascii_lowercase().contains("control");
            if is_ctrl {
                ctrl_dropouts.push(dp);
            } else {
                tx_dropouts.push(dp);
            }
        }
    }

    let dropout_imbalance_pp = match (
        tx_dropouts.iter().copied().max(),
        ctrl_dropouts.iter().copied().min(),
    ) {
        (Some(tx_max), Some(ctrl_min)) => Some((tx_max - ctrl_min).abs().round_dp(1)),
        _ => None,
    };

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

    // 2. Analysis population & PR spin text checks
    let combined_text = format!(
        "{} {} {}",
        readout.title.to_ascii_lowercase(),
        readout.effect_size_label.to_ascii_lowercase(),
        readout.raw_notes.to_ascii_lowercase()
    );

    let post_hoc_text = combined_text.contains("post-hoc")
        || combined_text.contains("post hoc")
        || combined_text.contains("exploratory subgroup")
        || combined_text.contains("responder subgroup");

    if readout.analysis_population == ReadoutAnalysisPopulation::PostHocSubgroup || post_hoc_text {
        flags.push(ReadoutAuditFlag {
            code: "POST_HOC_SUBGROUP".to_string(),
            severity: ReadoutFlagSeverity::Critical,
            title: "Post-hoc subgroup emphasis".to_string(),
            detail: "Efficacy is reported on or leans on a post-hoc / exploratory subgroup rather than the pre-specified ITT population — high false-positive / data-dredging risk.".to_string(),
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

    // 3. Nominal vs multiplicity-adjusted p-value checks
    let nominal_text = combined_text.contains("nominal p")
        || combined_text.contains("unadjusted p")
        || combined_text.contains("nominally significant");

    if readout.p_value_is_nominal || nominal_text {
        flags.push(ReadoutAuditFlag {
            code: "NOMINAL_P_VALUE".to_string(),
            severity: ReadoutFlagSeverity::Critical,
            title: "Nominal / unadjusted p-value".to_string(),
            detail: "Reported p-value is nominal without Type-I error / multiplicity control (e.g., after hierarchical gatekeeping failure or unadjusted multiple endpoints).".to_string(),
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

    // 4. Primary endpoint miss & PR spin ("numerical trend", "directional benefit")
    let p_missed = readout.p_value.is_some_and(|p| p >= alpha_dec);
    let primary_missed = readout.primary_endpoint_met == Some(false) || p_missed;
    let spin_trend = combined_text.contains("numerical trend")
        || combined_text.contains("favorable trend")
        || combined_text.contains("directional benefit")
        || combined_text.contains("trending toward");

    if primary_missed {
        flags.push(ReadoutAuditFlag {
            code: "PRIMARY_ENDPOINT_MISSED".to_string(),
            severity: ReadoutFlagSeverity::Critical,
            title: "Primary endpoint did not meet significance".to_string(),
            detail: match readout.p_value {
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

    // 5. Confidence interval sanity check
    if let (Some(lo), Some(hi)) = (readout.ci_lower, readout.ci_upper) {
        if readout.endpoint_type == ReadoutEndpointType::TimeToEvent {
            let crosses_one = lo <= Decimal::ONE && hi >= Decimal::ONE;
            if crosses_one && readout.p_value.is_some_and(|p| p < alpha_dec) {
                flags.push(ReadoutAuditFlag {
                    code: "CI_CROSSES_NULL".to_string(),
                    severity: ReadoutFlagSeverity::Warning,
                    title: "95% CI crosses null (1.0)".to_string(),
                    detail: format!(
                        "Reported CI [{lo}, {hi}] includes HR=1.0 despite claimed p < {alpha_dec}; verify one-sided vs two-sided alpha or stratification."
                    ),
                });
            }
            if lo > Decimal::ZERO && hi / lo >= dec!(3.0) {
                flags.push(ReadoutAuditFlag {
                    code: "WIDE_CONFIDENCE_INTERVAL".to_string(),
                    severity: ReadoutFlagSeverity::Warning,
                    title: "Very wide HR confidence interval".to_string(),
                    detail: format!(
                        "CI [{lo}, {hi}] spans ≥3× width, indicating low event maturity and high uncertainty around true effect size."
                    ),
                });
            }
        } else if lo <= Decimal::ZERO
            && hi >= Decimal::ZERO
            && readout.p_value.is_some_and(|p| p < alpha_dec)
        {
            flags.push(ReadoutAuditFlag {
                code: "CI_CROSSES_NULL".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: "Confidence interval crosses zero".to_string(),
                detail: format!(
                    "Reported CI [{lo}, {hi}] crosses 0 despite claimed p < {alpha_dec}."
                ),
            });
        }
    }

    // 6. Power & recomputed p-value sanity check
    if let Some(ref pe) = power_estimate {
        if pe.treatment_n < 20 || pe.control_n < 20 {
            flags.push(ReadoutAuditFlag {
                code: "SMALL_SAMPLE_SIZE".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!("Small per-arm sample size (N={}/{})", pe.treatment_n, pe.control_n),
                detail: "Very small arms (<20/arm) exhibit high variance and winner's-curse inflation in subsequent pivotal studies.".to_string(),
            });
        }
        if let Some(pwr) = pe.estimated_power_pct
            && pwr < dec!(70)
            && !primary_missed
        {
            flags.push(ReadoutAuditFlag {
                code: "UNDERPOWERED_SIGNAL".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!("Low implied power ({pwr}%)"),
                detail: "Estimated statistical power is below 70%; positive signals from underpowered trials have elevated replication failure rates.".to_string(),
            });
        }
        if let (Some(rep_p), Some(rec_p)) = (readout.p_value, pe.recomputed_p_value)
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

    // 7. Credibility score (0–100) & statistical verdict
    let mut score = dec!(100);
    for flag in &flags {
        match flag.severity {
            ReadoutFlagSeverity::Critical => score -= dec!(22),
            ReadoutFlagSeverity::Warning => score -= dec!(10),
            ReadoutFlagSeverity::Info => score -= dec!(3),
        }
    }
    if readout.arms.is_empty() && readout.p_value.is_none() {
        score = score.min(dec!(55));
    }
    score = score.clamp(Decimal::ZERO, dec!(100));

    let has_nominal_or_posthoc = flags
        .iter()
        .any(|f| f.code == "NOMINAL_P_VALUE" || f.code == "POST_HOC_SUBGROUP");

    let statistical_verdict = if primary_missed {
        "Failed / Negative".to_string()
    } else if has_nominal_or_posthoc {
        "Nominal / Unadjusted".to_string()
    } else if readout.p_value.is_none()
        && readout.primary_endpoint_met.is_none()
        && readout.arms.is_empty()
    {
        "Incomplete Data".to_string()
    } else if score >= dec!(75)
        && (readout.p_value.is_some_and(|p| p < alpha_dec)
            || readout.primary_endpoint_met == Some(true))
    {
        "Statistically Robust".to_string()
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
    let best = target_summaries
        .iter()
        .max_by_key(|s| match s.genetic_validation_tier {
            GeneticValidationTier::Strong => 4,
            GeneticValidationTier::Moderate => 3,
            GeneticValidationTier::Weak => 2,
            GeneticValidationTier::None => 1,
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

    let (genetics_score, genetics_auto, genetics_notes) = match manual_genetics {
        Some(s) => (
            Some(s),
            false,
            assessment
                .map(|a| a.human_genetics_notes.clone())
                .unwrap_or_default(),
        ),
        None => match auto_gen {
            Some((s, hint)) => (Some(s), true, hint),
            None => (
                None,
                false,
                assessment
                    .map(|a| a.human_genetics_notes.clone())
                    .unwrap_or_default(),
            ),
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

    for p in &pillars {
        if let Some(s) = p.score {
            assessed_pillars += 1;
            let w = Decimal::from(p.weight_pct);
            weighted_earned += Decimal::from(s) * w;
            weighted_possible += Decimal::from(p.max_score) * w;
        }
    }

    let (total_score, grade) = if weighted_possible > Decimal::ZERO {
        let pct = (weighted_earned * dec!(100) / weighted_possible).round_dp(1);
        (Some(pct), Some(score_to_grade(pct)))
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
        || s.contains("myeloma")
        || s.contains("leukemia")
        || s.contains("leukaemia")
        || s.contains("lymphoma")
        || s.contains("nsclc")
        || s.contains("sclc")
        || s.contains("solid")
    {
        TherapeuticArea::Oncology
    } else if s.contains("alzheimer")
        || s.contains("parkinson")
        || s.contains("cns")
        || s.contains("neuro")
        || s.contains("epilep")
        || s.contains("depress")
        || s.contains("schizophren")
        || s.contains("bipolar")
        || s.contains("als")
        || s.contains("migraine")
        || s.contains("multiple sclerosis")
        || s.contains("ataxia")
    {
        TherapeuticArea::NeurologyCns
    } else if s.contains("autoimmune")
        || s.contains("lupus")
        || s.contains("sle")
        || s.contains("psoriasis")
        || s.contains("arthritis")
        || s.contains("ibd")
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
        || s.contains("dmd")
        || s.contains("sma")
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
        || s.contains("mash")
        || s.contains("nash")
        || s.contains("metabolic")
        || s.contains("lipid")
        || s.contains("cholesterol")
        || s.contains("dyslipidemia")
        || s.contains("atheroscler")
    {
        TherapeuticArea::Cardiometabolic
    } else if s.contains("viral")
        || s.contains("virus")
        || s.contains("hiv")
        || s.contains("hbv")
        || s.contains("hcv")
        || s.contains("hepatitis")
        || s.contains("influenza")
        || s.contains("rsv")
        || s.contains("covid")
        || s.contains("antibiotic")
        || s.contains("bacterial")
        || s.contains("vaccine")
        || s.contains("infectious")
        || s.contains("malaria")
    {
        TherapeuticArea::InfectiousDisease
    } else if s.contains("macular")
        || s.contains("amd")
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
        || s.contains("mds")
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
pub fn calibrate_program_pos(
    program: &DrugProgram,
    trials: &[ClinicalTrial],
    readouts: &[(&TrialReadout, &ReadoutAuditReport)],
    target_summaries: &[TargetBiologySummary],
    literature_rigor: &[PreclinicalRigorSummary],
    translational: Option<&TranslationalScoreSummary>,
    fda_labels: &[FdaDrugLabel],
) -> PosCalibration {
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
        return PosCalibration {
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
        };
    }

    // Collect (source, label, delta_logit, rationale) items across the 6 evidence streams.
    let mut raw_steps: Vec<(&'static str, &'static str, f64, String)> = Vec::new();
    let mut evidence_streams_count = 0usize;

    // Stream 1 (7A): Clinical Trial Design Rigor & Halted Trials
    let trial_scores: Vec<_> = trials.iter().filter_map(score_trial_design).collect();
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

    // Stream 4 (7C): Statistical Readout Audit
    if !readouts.is_empty() {
        evidence_streams_count += 1;
        // Prefer the most recent readout (by readout_date or created_at).
        if let Some((latest_r, latest_audit)) = readouts
            .iter()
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
                "Failed / Negative" => (
                    -0.90,
                    format!(
                        "Readout '{}' missed primary endpoint or failed statistical significance.",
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
        }
    }

    // Stream 5 (7C): Translational Fidelity Matrix
    if let Some(tr) = translational
        && tr.assessed_pillars >= 2
        && let Some(score) = tr.total_score
    {
        evidence_streams_count += 1;
        let grade = tr.grade.as_deref().unwrap_or("—");
        let (dl, note): (f64, String) = if score >= dec!(80) {
            (
                0.35,
                format!(
                    "Strong animal-to-human translational fidelity (Grade {grade}, {score}/100 across {}/5 pillars).",
                    tr.assessed_pillars
                ),
            )
        } else if score >= dec!(65) {
            (
                0.15,
                format!(
                    "Solid translational fidelity (Grade {grade}, {score}/100 across {}/5 pillars).",
                    tr.assessed_pillars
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

    // Apply log-odds adjustments sequentially (capping cumulative shift to [-1.6, +1.6])
    // and attribute exact delta_pp so base_rate_pct + sum(delta_pp) == evidence_pos_pct.
    let base_logit = prob_to_logit(base_rate_pct.to_f64().unwrap_or(15.0) / 100.0);
    let mut cumulative_shift = 0.0_f64;
    let mut running_pct = base_rate_pct;
    let mut adjustments = Vec::with_capacity(raw_steps.len());

    for (source, label, dl, rationale) in raw_steps {
        let next_shift = (cumulative_shift + dl).clamp(-1.6, 1.6);
        let next_pct_f = logit_to_prob_pct(base_logit + next_shift);
        let next_pct = dec_from_f64_dp(next_pct_f, 1).unwrap_or(running_pct);
        let delta_pp = (next_pct - running_pct).round_dp(1);
        cumulative_shift = next_shift;
        running_pct = next_pct;
        if delta_pp != Decimal::ZERO {
            adjustments.push(PosAdjustment {
                source: source.to_string(),
                label: label.to_string(),
                delta_pp,
                rationale,
            });
        }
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
    }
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
}
