//! Pure, zero-I/O Intra-Trial Safety Forensics & Curated Control Stress Tester
//! (Phase 8B Feature #6).
//!
//! - Audits per-arm safety/disposition slices for super-linear **toxicity cliffs**,
//!   **non-monotonic dose-response**, **AE-vs-LoE dropout asymmetry**, **baseline
//!   arm imbalance**, and **target-organ overlap** across Open Targets safety
//!   liabilities, CT.gov SAEs, and openFDA FAERS top reactions.
//! - Stress-tests persisted trial readouts strictly against user-pinned
//!   [`CuratedControlBenchmark`]s using two-proportion Z-test (binary) or
//!   Welch's t-test (continuous), converting internal `f64` CDF math back to `Decimal`.

use std::collections::BTreeSet;

use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::{ReadoutArmResult, ReadoutEndpointType, TrialReadout};
use crate::domain::protocol_forensics::{ForensicsSeverity, RiskTier};
use crate::domain::safety_forensics::{
    ArmSafetySlice, ControlStressTestMethod, ControlStressTestResult, ControlStressVerdict,
    CuratedControlBenchmark, FaersReactionCount, SafetyForensicsFlag, SafetyForensicsFlagKind,
};
use crate::domain::target_biology::TargetSafetyLiability;

/// Organ-system lexicon for cross-referencing Open Targets safety liabilities,
/// CT.gov serious adverse events, and openFDA FAERS reaction terms.
const ORGAN_LEXICON: &[(&str, &[&str])] = &[
    (
        "Cardiac / Vascular",
        &[
            "cardiac",
            "heart",
            "myocard",
            "arrhythm",
            "qt prolong",
            "qtcf",
            "tachycard",
            "bradycard",
            "atrial fibrill",
            "thrombo",
            "embol",
            "stroke",
            "infarct",
            "hypertens",
        ],
    ),
    (
        "Hepatic",
        &[
            "liver",
            "hepat",
            "transaminas",
            "alanine aminotransferase",
            "aspartate aminotransferase",
            "bilirubin",
            "jaundice",
            "cholesta",
            "dili",
        ],
    ),
    (
        "Renal",
        &[
            "kidney",
            "renal",
            "nephro",
            "creatinine",
            "proteinuria",
            "glomerul",
            "acute kidney",
        ],
    ),
    (
        "Neurologic / CNS",
        &[
            "brain",
            "neuro",
            "seizure",
            "encephalopath",
            "icns",
            "icans",
            "cerebral",
            "suicid",
            "depress",
            "psychos",
            "neuropath",
        ],
    ),
    (
        "Hematologic",
        &[
            "bone marrow",
            "hematopoiet",
            "neutropen",
            "thrombocytopen",
            "anemia",
            "anaemia",
            "pancytopen",
            "cytopen",
            "febrile neutropen",
            "hemorrhag",
            "haemorrhag",
            "bleed",
        ],
    ),
    (
        "Pulmonary",
        &[
            "lung",
            "pulmon",
            "pneumonit",
            "interstitial lung",
            "ild",
            "respirat",
            "dyspnoea",
            "dyspnea",
        ],
    ),
    (
        "Gastrointestinal",
        &[
            "colitis",
            "gastrointest",
            "pancreatit",
            "diarrh",
            "nausea",
            "vomit",
            "perforat",
        ],
    ),
    (
        "Infection / Immune",
        &[
            "sepsis",
            "pneumonia",
            "infect",
            "cytokine release",
            "crs",
            "anaphylax",
            "hypersensitiv",
            "opportunistic",
        ],
    ),
    (
        "Ocular",
        &[
            "ocular", "eye", "retin", "keratit", "uveit", "corneal", "vision",
        ],
    ),
    (
        "Dermatologic",
        &[
            "rash",
            "stevens-johnson",
            "dermatit",
            "alopecia",
            "pruritus",
            "skin",
        ],
    ),
];

/// Extract `(dose_label, dose_numeric, dose_unit)` from an arm title (e.g.
/// `"Drug X 150 mg Q2W"` -> `(Some("150 mg"), Some(150), Some("mg"))`,
/// `"ADC 3.2 mg/kg"` -> `(Some("3.2 mg/kg"), Some(3.2), Some("mg/kg"))`).
#[must_use]
pub fn extract_dose_from_label(
    arm_name: &str,
) -> (Option<String>, Option<Decimal>, Option<String>) {
    let lower = arm_name.to_ascii_lowercase();
    if is_control_arm(&lower) {
        return (None, None, None);
    }

    // Tokenize keeping numbers with decimal points and units like mg/kg, ug/kg, mg/m2
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut has_dot = false;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || (bytes[i] == b'.' && !has_dot)) {
                if bytes[i] == b'.' {
                    has_dot = true;
                }
                i += 1;
            }
            let num_slice = &lower[start..i];
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let tail = &lower[j..];
            let matched_unit = [
                "mg/kg", "mcg/kg", "ug/kg", "mg/m2", "mg/m²", "mg", "mcg", "ug", "g", "iu",
            ]
            .into_iter()
            .find(|u| {
                tail.starts_with(u)
                    && tail
                        .as_bytes()
                        .get(u.len())
                        .is_none_or(|b| !b.is_ascii_alphabetic())
            });
            if let Some(unit) = matched_unit
                && let Ok(num) = num_slice.parse::<Decimal>()
                && num > Decimal::ZERO
            {
                let label = format!("{num} {unit}");
                return (Some(label), Some(num), Some(unit.to_string()));
            }
        } else {
            i += 1;
        }
    }
    (None, None, None)
}

fn is_control_arm(lower: &str) -> bool {
    lower.contains("placebo")
        || lower.contains("vehicle")
        || lower.contains("control")
        || lower.contains("standard of care")
        || lower.contains("best supportive care")
        || lower.contains("saline")
}

/// Derive [`ArmSafetySlice`] entries on the fly from persisted [`TrialReadout`] arms
/// when no structured CT.gov `TrialSafetyProfile` has been cached yet.
#[must_use]
pub fn build_safety_slices_from_readout(readout: &TrialReadout) -> Vec<ArmSafetySlice> {
    readout
        .arms
        .iter()
        .map(|arm| slice_from_readout_arm(arm, readout.endpoint_type))
        .collect()
}

fn slice_from_readout_arm(
    arm: &ReadoutArmResult,
    endpoint_type: ReadoutEndpointType,
) -> ArmSafetySlice {
    let (dose_label, dose_numeric, dose_unit) = extract_dose_from_label(&arm.arm_name);
    let started_n = arm.enrolled_n.or(arm.analyzed_n);
    let completed_n = started_n
        .zip(arm.discontinued_n)
        .and_then(|(s, d)| (s >= d && d >= 0).then_some(s - d));
    let ae_dropout_pct = arm.ae_discontinuation_pct.or_else(|| {
        arm.ae_dropout_n.zip(started_n).and_then(|(ae, s)| {
            (s > 0).then(|| (Decimal::from(ae * 100) / Decimal::from(s)).round_dp(1))
        })
    });
    let loe_dropout_pct = arm
        .lack_of_efficacy_dropout_n
        .zip(started_n)
        .and_then(|(loe, s)| {
            (s > 0).then(|| (Decimal::from(loe * 100) / Decimal::from(s)).round_dp(1))
        });
    let (efficacy_value, efficacy_unit) = match endpoint_type {
        ReadoutEndpointType::Binary => (arm.response_rate_pct, Some("%".into())),
        ReadoutEndpointType::TimeToEvent => (arm.median_tte_months, Some("months".into())),
        ReadoutEndpointType::Continuous | ReadoutEndpointType::Other => (arm.mean_change, None),
    };

    ArmSafetySlice {
        arm_name: arm.arm_name.clone(),
        dose_label,
        dose_numeric,
        dose_unit,
        started_n,
        completed_n,
        ae_dropout_n: arm.ae_dropout_n,
        lack_of_efficacy_dropout_n: arm.lack_of_efficacy_dropout_n,
        other_dropout_n: None,
        ae_dropout_pct,
        loe_dropout_pct,
        sae_rate_pct: arm.sae_rate_pct,
        other_ae_rate_pct: None,
        mortality_rate_pct: None,
        efficacy_value,
        efficacy_unit,
        baseline_age_mean: arm.baseline_age_mean,
        baseline_female_pct: arm.baseline_female_pct,
    }
}

/// Output of [`audit_intra_trial_safety`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyAuditOutput {
    pub flags: Vec<SafetyForensicsFlag>,
    pub overlapping_organs: Vec<String>,
    pub overall_risk_tier: RiskTier,
    pub summary: String,
}

/// Pure intra-trial safety & disposition auditor.
#[must_use]
pub fn audit_intra_trial_safety(
    arms: &[ArmSafetySlice],
    sae_terms: &[String],
    target_safety_liabilities: &[TargetSafetyLiability],
    faers_top_reactions: &[FaersReactionCount],
) -> SafetyAuditOutput {
    let mut flags: Vec<SafetyForensicsFlag> = Vec::new();

    // Separate active vs control arms
    let control_arms: Vec<&ArmSafetySlice> = arms
        .iter()
        .filter(|a| is_control_arm(&a.arm_name.to_ascii_lowercase()))
        .collect();
    let active_arms: Vec<&ArmSafetySlice> = arms
        .iter()
        .filter(|a| !is_control_arm(&a.arm_name.to_ascii_lowercase()))
        .collect();

    // 1. Dose-ordered Toxicity Cliff & Non-Monotonic Dose-Response
    let mut dosed: Vec<&ArmSafetySlice> = active_arms
        .iter()
        .copied()
        .filter(|a| a.dose_numeric.is_some())
        .collect();
    dosed.sort_by(|a, b| a.dose_numeric.cmp(&b.dose_numeric));

    let mut cliff_flagged = false;
    let mut non_mono_flagged = false;
    for pair in dosed.windows(2) {
        let lo = pair[0];
        let hi = pair[1];
        if lo.dose_unit != hi.dose_unit || lo.dose_numeric == hi.dose_numeric {
            continue;
        }
        // Toxicity cliff: SAE jumps >= 10 pp AND >= 2x (or >= 15 pp absolute jump)
        if !cliff_flagged && let (Some(sae_lo), Some(sae_hi)) = (lo.sae_rate_pct, hi.sae_rate_pct) {
            let sae_delta = sae_hi - sae_lo;
            let ratio_jump = sae_lo <= dec!(0.5) && sae_hi >= dec!(12)
                || (sae_lo > dec!(0.5) && sae_hi >= sae_lo * dec!(2));
            let eff_gain = lo
                .efficacy_value
                .zip(hi.efficacy_value)
                .map(|(el, eh)| (eh - el).abs());
            if (sae_delta >= dec!(10) && ratio_jump) || sae_delta >= dec!(15) {
                let sev = if sae_hi >= dec!(25) || sae_delta >= dec!(18) {
                    ForensicsSeverity::Critical
                } else {
                    ForensicsSeverity::Warning
                };
                let eff_ctx = eff_gain
                    .map(|g| format!(" (efficacy delta {:.1})", g.round_dp(1)))
                    .unwrap_or_default();
                flags.push(SafetyForensicsFlag {
                    kind: SafetyForensicsFlagKind::ToxicityCliff,
                    severity: sev,
                    title: format!(
                        "Toxicity cliff: SAE jumps {sae_lo}% -> {sae_hi}% ({} -> {})",
                        lo.dose_label.as_deref().unwrap_or(&lo.arm_name),
                        hi.dose_label.as_deref().unwrap_or(&hi.arm_name),
                    ),
                    detail: format!(
                        "Super-linear serious adverse event escalation (+{} pp){} indicates narrowing therapeutic index at the higher dose.",
                        sae_delta.round_dp(1),
                        eff_ctx
                    ),
                });
                cliff_flagged = true;
            }
        }

        // Non-monotonic dose-response: higher dose underperforms lower dose by >= 10% relative & >= 4 units
        if !non_mono_flagged
            && let (Some(e_lo), Some(e_hi)) = (lo.efficacy_value, hi.efficacy_value)
        {
            // Support both positive-better (ORR/median) and negative-better (HbA1c / weight change)
            let worse = if e_lo > Decimal::ZERO && e_hi >= Decimal::ZERO {
                let drop = e_lo - e_hi;
                drop >= dec!(4) && drop * dec!(10) >= e_lo
            } else if e_lo < Decimal::ZERO && e_hi <= Decimal::ZERO {
                let drop = e_hi - e_lo; // less negative = worse
                drop >= dec!(1) && drop * dec!(10) >= e_lo.abs()
            } else {
                false
            };
            if worse {
                flags.push(SafetyForensicsFlag {
                    kind: SafetyForensicsFlagKind::NonMonotonicDoseResponse,
                    severity: ForensicsSeverity::Warning,
                    title: format!(
                        "Non-monotonic dose response: {} ({}) < {} ({})",
                        hi.dose_label.as_deref().unwrap_or(&hi.arm_name),
                        e_hi.round_dp(1),
                        lo.dose_label.as_deref().unwrap_or(&lo.arm_name),
                        e_lo.round_dp(1),
                    ),
                    detail: "Higher dose delivered lower efficacy than lower dose — check tolerability-driven dose reductions, bell-shaped PD, or AE discontinuations.".into(),
                });
                non_mono_flagged = true;
            }
        }
    }

    // 2. AE Dropout Asymmetry (active vs control >= 8 pp, or active >= 15% absolute)
    let ctrl_ae_max = control_arms.iter().filter_map(|a| a.ae_dropout_pct).max();
    if let Some((worst_arm, worst_ae)) = active_arms
        .iter()
        .filter_map(|a| a.ae_dropout_pct.map(|pct| (a, pct)))
        .max_by_key(|(_, pct)| *pct)
    {
        let diff_vs_ctrl = ctrl_ae_max.map(|c| worst_ae - c);
        if diff_vs_ctrl.is_some_and(|d| d >= dec!(8)) || worst_ae >= dec!(15) {
            let sev = if worst_ae >= dec!(20) || diff_vs_ctrl.is_some_and(|d| d >= dec!(12)) {
                ForensicsSeverity::Critical
            } else {
                ForensicsSeverity::Warning
            };
            let cmp_text = match ctrl_ae_max {
                Some(c) => format!(" vs {c}% in control (+{} pp)", (worst_ae - c).round_dp(1)),
                None => String::new(),
            };
            flags.push(SafetyForensicsFlag {
                kind: SafetyForensicsFlagKind::AeDropoutAsymmetry,
                severity: sev,
                title: format!(
                    "AE discontinuation asymmetry: {} ({worst_ae}%{cmp_text})",
                    worst_arm.arm_name
                ),
                detail: "Elevated adverse-event-driven discontinuation threatens real-world persistence, FDA tolerability review, and ITT imputation.".into(),
            });
        }
    }

    // 3. Lack-of-Efficacy (LoE) Dropout Surge
    if let Some((worst_arm, worst_loe)) = active_arms
        .iter()
        .filter_map(|a| a.loe_dropout_pct.map(|pct| (a, pct)))
        .max_by_key(|(_, pct)| *pct)
        && worst_loe >= dec!(15)
    {
        flags.push(SafetyForensicsFlag {
            kind: SafetyForensicsFlagKind::LoeDropoutSurge,
            severity: if worst_loe >= dec!(25) {
                ForensicsSeverity::Critical
            } else {
                ForensicsSeverity::Warning
            },
            title: format!(
                "Lack-of-efficacy dropout surge: {} ({worst_loe}%)",
                worst_arm.arm_name
            ),
            detail: "High LoE withdrawal in an active arm signals suboptimal target coverage, escape mutations, or early non-response.".into(),
        });
    }

    // 4. Baseline Arm Imbalance (age spread >= 4.0y or female % spread >= 12.0 pp)
    let ages: Vec<Decimal> = arms.iter().filter_map(|a| a.baseline_age_mean).collect();
    let females: Vec<Decimal> = arms.iter().filter_map(|a| a.baseline_female_pct).collect();
    let age_spread = ages
        .iter()
        .min()
        .zip(ages.iter().max())
        .map(|(lo, hi)| *hi - *lo);
    let female_spread = females
        .iter()
        .min()
        .zip(females.iter().max())
        .map(|(lo, hi)| *hi - *lo);
    if age_spread.is_some_and(|s| s >= dec!(4)) || female_spread.is_some_and(|s| s >= dec!(12)) {
        let mut parts = Vec::new();
        if let Some(s) = age_spread
            && s >= dec!(4)
        {
            parts.push(format!("mean age spread {:.1} yrs", s.round_dp(1)));
        }
        if let Some(s) = female_spread
            && s >= dec!(12)
        {
            parts.push(format!("female share spread {:.1} pp", s.round_dp(1)));
        }
        flags.push(SafetyForensicsFlag {
            kind: SafetyForensicsFlagKind::BaselineArmImbalance,
            severity: ForensicsSeverity::Warning,
            title: format!("Baseline arm imbalance ({})", parts.join(", ")),
            detail: "Imbalanced baseline demographics across arms can confound observed treatment deltas in small or stratified studies.".into(),
        });
    }

    // 5. Target-Organ Overlap across Open Targets safety liabilities, CT.gov SAEs, and FAERS
    let mut ot_organs: BTreeSet<&'static str> = BTreeSet::new();
    for liab in target_safety_liabilities {
        for organ in match_organs(&liab.event) {
            ot_organs.insert(organ);
        }
        for tissue in &liab.tissues {
            for organ in match_organs(tissue) {
                ot_organs.insert(organ);
            }
        }
    }
    let mut trial_sae_organs: BTreeSet<&'static str> = BTreeSet::new();
    for term in sae_terms {
        for organ in match_organs(term) {
            trial_sae_organs.insert(organ);
        }
    }
    let mut faers_organs: BTreeSet<&'static str> = BTreeSet::new();
    for rxn in faers_top_reactions {
        for organ in match_organs(&rxn.term) {
            faers_organs.insert(organ);
        }
    }

    let mut overlapping: BTreeSet<String> = BTreeSet::new();
    for organ in ot_organs.intersection(&trial_sae_organs) {
        overlapping.insert((*organ).to_string());
    }
    for organ in ot_organs.intersection(&faers_organs) {
        overlapping.insert((*organ).to_string());
    }
    for organ in trial_sae_organs.intersection(&faers_organs) {
        overlapping.insert((*organ).to_string());
    }
    let overlapping_organs: Vec<String> = overlapping.into_iter().collect();

    if !overlapping_organs.is_empty() {
        let has_vital = overlapping_organs.iter().any(|o| {
            o.contains("Cardiac")
                || o.contains("Hepatic")
                || o.contains("Neurologic")
                || o.contains("Pulmonary")
        });
        flags.push(SafetyForensicsFlag {
            kind: SafetyForensicsFlagKind::TargetOrganOverlap,
            severity: if has_vital {
                ForensicsSeverity::Critical
            } else {
                ForensicsSeverity::Warning
            },
            title: format!(
                "On-target / class organ overlap: {}",
                overlapping_organs.join(", ")
            ),
            detail: "Convergent safety signals across target biology (Open Targets), trial SAEs, and/or FAERS class reactions indicate mechanism-linked rather than idiosyncratic toxicity.".into(),
        });
    }

    let crit = flags
        .iter()
        .filter(|f| f.severity == ForensicsSeverity::Critical)
        .count();
    let warn = flags
        .iter()
        .filter(|f| f.severity == ForensicsSeverity::Warning)
        .count();
    let overall_risk_tier = if crit >= 1 || warn >= 3 {
        RiskTier::High
    } else if warn >= 1 {
        RiskTier::Moderate
    } else {
        RiskTier::Low
    };

    let summary = if arms.is_empty() && flags.is_empty() {
        "No structured arm-level safety or disposition data posted yet.".into()
    } else if flags.is_empty() {
        format!(
            "{} arm(s) audited with no toxicity cliff, dropout asymmetry, or target-organ overlap flags.",
            arms.len()
        )
    } else {
        format!(
            "{} arm(s) audited: {} critical, {} warning safety flag(s) ({}).",
            arms.len(),
            crit,
            warn,
            overall_risk_tier
        )
    };

    SafetyAuditOutput {
        flags,
        overlapping_organs,
        overall_risk_tier,
        summary,
    }
}

fn match_organs(text: &str) -> Vec<&'static str> {
    let lower = text.to_ascii_lowercase();
    let mut hits = Vec::new();
    for &(organ, needles) in ORGAN_LEXICON {
        if needles.iter().any(|n| lower.contains(n)) {
            hits.push(organ);
        }
    }
    hits
}

/// Recompute statistical significance of a trial readout's active arm strictly against a
/// user-pinned [`CuratedControlBenchmark`] using a two-proportion Z-test (binary) or
/// Welch's t-test (continuous).
#[must_use]
pub fn stress_test_against_curated_control(
    readout: &TrialReadout,
    benchmark: &CuratedControlBenchmark,
) -> ControlStressTestResult {
    let trial_control = readout.arms.iter().find(|a| a.is_control);
    let active_candidates: Vec<&ReadoutArmResult> =
        readout.arms.iter().filter(|a| !a.is_control).collect();

    if benchmark.is_binary_rate {
        let best_active = active_candidates
            .iter()
            .copied()
            .filter(|a| a.response_rate_pct.is_some())
            .max_by(|a, b| {
                let va = a.response_rate_pct.unwrap_or(Decimal::ZERO);
                let vb = b.response_rate_pct.unwrap_or(Decimal::ZERO);
                if benchmark.higher_is_better {
                    va.cmp(&vb)
                } else {
                    vb.cmp(&va)
                }
            });

        let Some(active) = best_active else {
            return insufficient_result(
                readout,
                benchmark,
                "No active binary response rate in readout.",
            );
        };
        let active_val = active.response_rate_pct.unwrap_or(Decimal::ZERO);
        let active_n = active.analyzed_n.or(active.enrolled_n).unwrap_or(0);
        let trial_ctrl_val = trial_control.and_then(|c| c.response_rate_pct);
        let delta = (active_val - benchmark.control_rate_or_mean).round_dp(2);

        if active_n <= 0 || benchmark.control_n <= 0 {
            return ControlStressTestResult {
                benchmark_id: benchmark.id,
                benchmark_label: benchmark.label.clone(),
                readout_id: readout.id,
                endpoint_name: readout.primary_endpoint_name.clone(),
                active_arm_name: active.arm_name.clone(),
                active_value: active_val,
                active_n,
                trial_control_value: trial_ctrl_val,
                curated_control_value: benchmark.control_rate_or_mean,
                delta_vs_curated: delta,
                recomputed_p_value: None,
                test_method: ControlStressTestMethod::InsufficientData,
                flips_significance: false,
                verdict: ControlStressVerdict::InsufficientData,
                summary: "Insufficient sample size (N) to run two-proportion Z-test.".into(),
            };
        }

        let p1 = (active_val.to_f64().unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
        let p2 = (benchmark.control_rate_or_mean.to_f64().unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
        let n1 = active_n as f64;
        let n2 = benchmark.control_n as f64;
        let p_pool = ((p1 * n1) + (p2 * n2)) / (n1 + n2);
        let se = (p_pool * (1.0 - p_pool) * (1.0 / n1 + 1.0 / n2)).sqrt();
        let p_val_f64 = if se <= 1e-12 {
            1.0
        } else {
            let z = ((p1 - p2) / se).abs();
            two_sided_normal_p(z)
        };
        let p_val = decimal_p_value(p_val_f64);
        let favorable = if benchmark.higher_is_better {
            active_val > benchmark.control_rate_or_mean
        } else {
            active_val < benchmark.control_rate_or_mean
        };

        return finalize_stress_result(
            readout,
            benchmark,
            active.arm_name.clone(),
            active_val,
            active_n,
            trial_ctrl_val,
            delta,
            p_val,
            ControlStressTestMethod::TwoProportionZ,
            favorable,
        );
    }

    // Continuous endpoint -> Welch's t-test
    let best_active = active_candidates
        .iter()
        .copied()
        .filter(|a| a.mean_change.is_some())
        .max_by(|a, b| {
            let va = a.mean_change.unwrap_or(Decimal::ZERO);
            let vb = b.mean_change.unwrap_or(Decimal::ZERO);
            if benchmark.higher_is_better {
                va.cmp(&vb)
            } else {
                vb.cmp(&va)
            }
        });

    let Some(active) = best_active else {
        return insufficient_result(readout, benchmark, "No active continuous mean in readout.");
    };
    let active_val = active.mean_change.unwrap_or(Decimal::ZERO);
    let active_n = active.analyzed_n.or(active.enrolled_n).unwrap_or(0);
    let trial_ctrl_val = trial_control.and_then(|c| c.mean_change);
    let delta = (active_val - benchmark.control_rate_or_mean).round_dp(2);

    let (Some(sd1_dec), Some(sd2_dec)) = (active.sd, benchmark.control_sd) else {
        return ControlStressTestResult {
            benchmark_id: benchmark.id,
            benchmark_label: benchmark.label.clone(),
            readout_id: readout.id,
            endpoint_name: readout.primary_endpoint_name.clone(),
            active_arm_name: active.arm_name.clone(),
            active_value: active_val,
            active_n,
            trial_control_value: trial_ctrl_val,
            curated_control_value: benchmark.control_rate_or_mean,
            delta_vs_curated: delta,
            recomputed_p_value: None,
            test_method: ControlStressTestMethod::InsufficientData,
            flips_significance: false,
            verdict: ControlStressVerdict::InsufficientData,
            summary: "Both active arm SD and curated benchmark SD are required for Welch's t-test."
                .into(),
        };
    };

    if active_n < 2 || benchmark.control_n < 2 {
        return insufficient_result(
            readout,
            benchmark,
            "Welch's t-test requires N >= 2 per arm.",
        );
    }

    let m1 = active_val.to_f64().unwrap_or(0.0);
    let m2 = benchmark.control_rate_or_mean.to_f64().unwrap_or(0.0);
    let s1 = sd1_dec.to_f64().unwrap_or(0.0).abs();
    let s2 = sd2_dec.to_f64().unwrap_or(0.0).abs();
    let n1 = active_n as f64;
    let n2 = benchmark.control_n as f64;
    let v1 = (s1 * s1) / n1;
    let v2 = (s2 * s2) / n2;
    let denom = (v1 + v2).sqrt();
    let p_val_f64 = if denom <= 1e-12 {
        1.0
    } else {
        let t_stat = ((m1 - m2) / denom).abs();
        let df_num = (v1 + v2) * (v1 + v2);
        let df_den = (v1 * v1) / (n1 - 1.0) + (v2 * v2) / (n2 - 1.0);
        let df = if df_den > 1e-12 {
            (df_num / df_den).max(1.0)
        } else {
            (n1 + n2 - 2.0).max(1.0)
        };
        two_sided_student_t_p(t_stat, df)
    };
    let p_val = decimal_p_value(p_val_f64);
    let favorable = if benchmark.higher_is_better {
        active_val > benchmark.control_rate_or_mean
    } else {
        active_val < benchmark.control_rate_or_mean
    };

    finalize_stress_result(
        readout,
        benchmark,
        active.arm_name.clone(),
        active_val,
        active_n,
        trial_ctrl_val,
        delta,
        p_val,
        ControlStressTestMethod::WelchT,
        favorable,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_stress_result(
    readout: &TrialReadout,
    benchmark: &CuratedControlBenchmark,
    active_arm_name: String,
    active_value: Decimal,
    active_n: i64,
    trial_control_value: Option<Decimal>,
    delta_vs_curated: Decimal,
    recomputed_p_value: Decimal,
    test_method: ControlStressTestMethod,
    favorable: bool,
) -> ControlStressTestResult {
    let originally_sig = readout.primary_endpoint_met == Some(true)
        || readout.p_value.is_some_and(|p| p < dec!(0.05));
    let stress_sig = favorable && recomputed_p_value < dec!(0.05);
    let flips_significance = originally_sig && !stress_sig;

    let verdict = if !favorable || flips_significance {
        ControlStressVerdict::FlipsNegative
    } else if recomputed_p_value < dec!(0.01) {
        ControlStressVerdict::Holds
    } else if recomputed_p_value < dec!(0.05) {
        if readout
            .p_value
            .is_some_and(|orig| recomputed_p_value > orig * dec!(2))
        {
            ControlStressVerdict::Weakens
        } else {
            ControlStressVerdict::Holds
        }
    } else {
        ControlStressVerdict::Weakens
    };

    let summary = format!(
        "{active_arm_name} ({active_value}, N={active_n}) vs {} ({}, N={}): delta {}{delta_vs_curated}, p={recomputed_p_value} -> {:?}",
        benchmark.label,
        benchmark.control_rate_or_mean,
        benchmark.control_n,
        if delta_vs_curated > Decimal::ZERO {
            "+"
        } else {
            ""
        },
        verdict
    );

    ControlStressTestResult {
        benchmark_id: benchmark.id,
        benchmark_label: benchmark.label.clone(),
        readout_id: readout.id,
        endpoint_name: readout.primary_endpoint_name.clone(),
        active_arm_name,
        active_value,
        active_n,
        trial_control_value,
        curated_control_value: benchmark.control_rate_or_mean,
        delta_vs_curated,
        recomputed_p_value: Some(recomputed_p_value),
        test_method,
        flips_significance,
        verdict,
        summary,
    }
}

fn insufficient_result(
    readout: &TrialReadout,
    benchmark: &CuratedControlBenchmark,
    reason: &str,
) -> ControlStressTestResult {
    ControlStressTestResult {
        benchmark_id: benchmark.id,
        benchmark_label: benchmark.label.clone(),
        readout_id: readout.id,
        endpoint_name: readout.primary_endpoint_name.clone(),
        active_arm_name: "—".into(),
        active_value: Decimal::ZERO,
        active_n: 0,
        trial_control_value: None,
        curated_control_value: benchmark.control_rate_or_mean,
        delta_vs_curated: Decimal::ZERO,
        recomputed_p_value: None,
        test_method: ControlStressTestMethod::InsufficientData,
        flips_significance: false,
        verdict: ControlStressVerdict::InsufficientData,
        summary: reason.into(),
    }
}

fn decimal_p_value(p: f64) -> Decimal {
    let clamped = p.clamp(0.0, 1.0);
    if clamped < 0.0001 {
        dec!(0.0001)
    } else {
        Decimal::from_f64(clamped)
            .map(|d| d.round_dp(4))
            .unwrap_or(Decimal::ONE)
    }
}

/// Two-sided standard normal p-value using Abramowitz & Stegun 7.1.26 (`|err| < 1.5e-7`).
fn two_sided_normal_p(abs_z: f64) -> f64 {
    erfc_approx(abs_z / std::f64::consts::SQRT_2).clamp(0.0, 1.0)
}

fn erfc_approx(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let poly = t
        * (-z * z - 1.26551223
            + t * (1.00002368
                + t * (0.37409196
                    + t * (0.09678418
                        + t * (-0.18628806
                            + t * (0.27886807
                                + t * (-1.13520398
                                    + t * (1.48851587 + t * (-0.82215223 + t * 0.17087277)))))))))
            .exp();
    if x >= 0.0 { poly } else { 2.0 - poly }
}

/// Two-sided Student's t p-value via regularized incomplete beta function `I_{df/(df+t^2)}(df/2, 1/2)`.
fn two_sided_student_t_p(abs_t: f64, df: f64) -> f64 {
    if df > 200.0 {
        return two_sided_normal_p(abs_t);
    }
    let x = df / (df + abs_t * abs_t);
    regularized_incomplete_beta(0.5 * df, 0.5, x).clamp(0.0, 1.0)
}

fn regularized_incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let ln_bt = ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln();
    let bt = ln_bt.exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        bt * betacf(a, b, x) / a
    } else {
        1.0 - bt * betacf(b, a, 1.0 - x) / b
    }
}

/// Lentz's continued fraction for the incomplete beta function.
fn betacf(a: f64, b: f64, x: f64) -> f64 {
    const MAX_ITER: usize = 200;
    const EPS: f64 = 3.0e-7;
    const FPMIN: f64 = 1.0e-30;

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
        let mf = m as f64;
        let m2 = 2.0 * mf;
        let aa = mf * (b - mf) * x / ((qam + m2) * (a + m2));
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

        let aa = -(a + mf) * (qab + mf) * x / ((a + m2) * (qap + m2));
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

/// Lanczos approximation for `ln(Gamma(z))`.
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

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::clinical_evidence::{ReadoutAnalysisPopulation, ReadoutSource};
    use crate::ids::{AssetId, ClinicalTrialId, ControlBenchmarkId, DrugProgramId, TrialReadoutId};

    #[test]
    fn detects_toxicity_cliff_ae_asymmetry_baseline_imbalance_and_organ_overlap() {
        let arms = vec![
            ArmSafetySlice {
                arm_name: "Placebo".into(),
                started_n: Some(60),
                completed_n: Some(54),
                ae_dropout_n: Some(2),
                ae_dropout_pct: Some(dec!(3.3)),
                loe_dropout_pct: Some(dec!(5.0)),
                sae_rate_pct: Some(dec!(3.3)),
                efficacy_value: Some(dec!(12.0)),
                baseline_age_mean: Some(dec!(58.0)),
                baseline_female_pct: Some(dec!(50.0)),
                ..Default::default()
            },
            ArmSafetySlice {
                arm_name: "Drug X 50 mg".into(),
                dose_label: Some("50 mg".into()),
                dose_numeric: Some(dec!(50)),
                dose_unit: Some("mg".into()),
                started_n: Some(60),
                completed_n: Some(52),
                ae_dropout_pct: Some(dec!(6.7)),
                loe_dropout_pct: Some(dec!(6.7)),
                sae_rate_pct: Some(dec!(6.7)),
                efficacy_value: Some(dec!(48.0)),
                baseline_age_mean: Some(dec!(59.0)),
                baseline_female_pct: Some(dec!(52.0)),
                ..Default::default()
            },
            ArmSafetySlice {
                arm_name: "Drug X 150 mg".into(),
                dose_label: Some("150 mg".into()),
                dose_numeric: Some(dec!(150)),
                dose_unit: Some("mg".into()),
                started_n: Some(60),
                completed_n: Some(40),
                ae_dropout_pct: Some(dec!(21.7)),
                loe_dropout_pct: Some(dec!(16.7)),
                sae_rate_pct: Some(dec!(26.7)),
                efficacy_value: Some(dec!(38.0)),
                baseline_age_mean: Some(dec!(64.5)),
                baseline_female_pct: Some(dec!(65.0)),
                ..Default::default()
            },
        ];

        let target_liabs = vec![TargetSafetyLiability {
            event: "Hepatotoxicity / ALT elevation".into(),
            event_id: None,
            datasource: Some("Force".into()),
            literature: None,
            url: None,
            effects: vec![],
            tissues: vec!["liver".into()],
        }];
        let sae_terms = vec!["Alanine aminotransferase increased".into()];
        let faers = vec![FaersReactionCount {
            term: "HEPATOTOXICITY".into(),
            count: 420,
        }];

        let audit = audit_intra_trial_safety(&arms, &sae_terms, &target_liabs, &faers);
        assert_eq!(audit.overall_risk_tier, RiskTier::High);
        let kinds: Vec<SafetyForensicsFlagKind> = audit.flags.iter().map(|f| f.kind).collect();
        assert!(kinds.contains(&SafetyForensicsFlagKind::ToxicityCliff));
        assert!(kinds.contains(&SafetyForensicsFlagKind::NonMonotonicDoseResponse));
        assert!(kinds.contains(&SafetyForensicsFlagKind::AeDropoutAsymmetry));
        assert!(kinds.contains(&SafetyForensicsFlagKind::LoeDropoutSurge));
        assert!(kinds.contains(&SafetyForensicsFlagKind::BaselineArmImbalance));
        assert!(kinds.contains(&SafetyForensicsFlagKind::TargetOrganOverlap));
        assert!(audit.overlapping_organs.contains(&"Hepatic".to_string()));
    }

    #[test]
    fn binary_curated_control_stress_test_flips_weak_control_win() {
        let now = Utc::now();
        let readout = TrialReadout {
            id: TrialReadoutId::new(),
            trial_id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: Some(DrugProgramId::new()),
            title: "Phase 2 Readout".into(),
            readout_date: None,
            source: ReadoutSource::CtgovResults,
            source_url: None,
            is_interim: false,
            primary_endpoint_name: "ACR20 at Week 12".into(),
            endpoint_type: ReadoutEndpointType::Binary,
            analysis_population: ReadoutAnalysisPopulation::Itt,
            effect_size_label: String::new(),
            hazard_ratio: None,
            ci_lower: None,
            ci_upper: None,
            p_value: Some(dec!(0.012)),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(true),
            arms: vec![
                ReadoutArmResult {
                    arm_name: "Drug X 100 mg".into(),
                    is_control: false,
                    enrolled_n: Some(60),
                    analyzed_n: Some(60),
                    response_rate_pct: Some(dec!(45.0)),
                    ..Default::default()
                },
                ReadoutArmResult {
                    arm_name: "Placebo".into(),
                    is_control: true,
                    enrolled_n: Some(60),
                    analyzed_n: Some(60),
                    response_rate_pct: Some(dec!(20.0)),
                    ..Default::default()
                },
            ],
            raw_notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        // Historical placebo in this indication averages 36% (not the unusually low 20% in-trial placebo)
        let benchmark = CuratedControlBenchmark {
            id: ControlBenchmarkId::new(),
            program_id: readout.program_id.unwrap(),
            label: "Historical Phase 3 Placebo Pool".into(),
            source_citation: "FDA Label Pool".into(),
            endpoint_name: "ACR20 at Week 12".into(),
            timepoint_weeks: Some(dec!(12)),
            line_of_therapy: "2L".into(),
            control_rate_or_mean: dec!(36.0),
            control_sd: None,
            control_n: 120,
            is_binary_rate: true,
            higher_is_better: true,
            created_at: now,
        };

        let res = stress_test_against_curated_control(&readout, &benchmark);
        assert_eq!(res.test_method, ControlStressTestMethod::TwoProportionZ);
        assert!(res.flips_significance);
        assert_eq!(res.verdict, ControlStressVerdict::FlipsNegative);
        assert!(res.recomputed_p_value.unwrap() > dec!(0.10));
    }

    #[test]
    fn continuous_curated_control_welch_t_test_holds_for_strong_signal() {
        let now = Utc::now();
        let readout = TrialReadout {
            id: TrialReadoutId::new(),
            trial_id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: Some(DrugProgramId::new()),
            title: "Obesity Phase 2".into(),
            readout_date: None,
            source: ReadoutSource::PressRelease,
            source_url: None,
            is_interim: false,
            primary_endpoint_name: "Body Weight Change % at Week 13".into(),
            endpoint_type: ReadoutEndpointType::Continuous,
            analysis_population: ReadoutAnalysisPopulation::Itt,
            effect_size_label: String::new(),
            hazard_ratio: None,
            ci_lower: None,
            ci_upper: None,
            p_value: Some(dec!(0.0001)),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(true),
            arms: vec![ReadoutArmResult {
                arm_name: "VK2735 15 mg".into(),
                is_control: false,
                enrolled_n: Some(35),
                analyzed_n: Some(35),
                mean_change: Some(dec!(-14.7)),
                sd: Some(dec!(4.2)),
                ..Default::default()
            }],
            raw_notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        let benchmark = CuratedControlBenchmark {
            id: ControlBenchmarkId::new(),
            program_id: readout.program_id.unwrap(),
            label: "Tirzepatide Historical Placebo".into(),
            source_citation: "SURMOUNT-1".into(),
            endpoint_name: "Body Weight Change %".into(),
            timepoint_weeks: Some(dec!(13)),
            line_of_therapy: "1L".into(),
            control_rate_or_mean: dec!(-2.5),
            control_sd: Some(dec!(3.8)),
            control_n: 80,
            is_binary_rate: false,
            higher_is_better: false,
            created_at: now,
        };

        let res = stress_test_against_curated_control(&readout, &benchmark);
        assert_eq!(res.test_method, ControlStressTestMethod::WelchT);
        assert!(!res.flips_significance);
        assert_eq!(res.verdict, ControlStressVerdict::Holds);
        assert!(res.recomputed_p_value.unwrap() <= dec!(0.001));
    }
}
