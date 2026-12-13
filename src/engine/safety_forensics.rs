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
    AeOrganDeconvolution, AeOriginTag, ArmSafetySlice, ControlStressTestMethod,
    ControlStressTestResult, ControlStressVerdict, CuratedControlBenchmark,
    DrugClassOnsetBenchmark, ExposureNormalizedTolerability, FaersReactionCount,
    FollowUpMaturityAssessment, NormalTissueExpression, SafetyForensicsFlag,
    SafetyForensicsFlagKind,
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
        ..Default::default()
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
    dosed.sort_by_key(|a| a.dose_numeric);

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

/// Normalize a raw tissue/organ name (e.g. from GTEx or Human Protein Atlas) into
/// Tome's canonical organ lexicon label when possible.
#[must_use]
pub fn normalize_tissue_to_organ(tissue_name: &str) -> String {
    if let Some(organ) = match_organs(tissue_name).into_iter().next() {
        return organ.to_string();
    }
    let lower = tissue_name.to_ascii_lowercase();
    if lower.contains("blood") || lower.contains("spleen") || lower.contains("lymph") {
        return "Hematologic".to_string();
    }
    if lower.contains("colon")
        || lower.contains("stomach")
        || lower.contains("esophagus")
        || lower.contains("intestin")
        || lower.contains("pancreas")
    {
        return "Gastrointestinal".to_string();
    }
    if lower.contains("artery") || lower.contains("aorta") || lower.contains("coronary") {
        return "Cardiac / Vascular".to_string();
    }
    if lower.contains("nerve") || lower.contains("spinal") || lower.contains("cerebell") {
        return "Neurologic / CNS".to_string();
    }
    tissue_name.trim().to_string()
}

// ---------------------------------------------------------------------------
// Phase 9A Feature #2: Exposure-Normalized Tolerability, Follow-Up Maturity,
// and Normal-Tissue AE Organ Origin Deconvolution
// ---------------------------------------------------------------------------

/// Curated drug-class sentinel toxicity median time-to-onset benchmarks (months).
#[must_use]
pub fn curated_class_onset_benchmarks() -> Vec<DrugClassOnsetBenchmark> {
    vec![
        DrugClassOnsetBenchmark {
            drug_class: "ADC".into(),
            sentinel_toxicity: "Interstitial Lung Disease (ILD) / Pneumonitis".into(),
            median_time_to_onset_months: dec!(4.5),
            recommended_maturity_months: dec!(9.0),
        },
        DrugClassOnsetBenchmark {
            drug_class: "TKI".into(),
            sentinel_toxicity: "Hepatotoxicity / DILI".into(),
            median_time_to_onset_months: dec!(3.0),
            recommended_maturity_months: dec!(6.0),
        },
        DrugClassOnsetBenchmark {
            drug_class: "Bispecific".into(),
            sentinel_toxicity: "Late-Onset Infection / Hypogammaglobulinemia".into(),
            median_time_to_onset_months: dec!(5.0),
            recommended_maturity_months: dec!(9.0),
        },
        DrugClassOnsetBenchmark {
            drug_class: "Checkpoint Inhibitor".into(),
            sentinel_toxicity: "Immune-Mediated Colitis / Pneumonitis".into(),
            median_time_to_onset_months: dec!(3.5),
            recommended_maturity_months: dec!(6.0),
        },
        DrugClassOnsetBenchmark {
            drug_class: "CAR-T".into(),
            sentinel_toxicity: "Prolonged Cytopenia / Delayed Neurotoxicity".into(),
            median_time_to_onset_months: dec!(6.0),
            recommended_maturity_months: dec!(12.0),
        },
        DrugClassOnsetBenchmark {
            drug_class: "BTK Inhibitor".into(),
            sentinel_toxicity: "Atrial Fibrillation / Hemorrhage".into(),
            median_time_to_onset_months: dec!(6.0),
            recommended_maturity_months: dec!(12.0),
        },
        DrugClassOnsetBenchmark {
            drug_class: "Degrader / PROTAC".into(),
            sentinel_toxicity: "Cumulative Cytopenia / Peripheral Neuropathy".into(),
            median_time_to_onset_months: dec!(4.0),
            recommended_maturity_months: dec!(8.0),
        },
    ]
}

/// Aggregates dose reductions, dose interruptions, AE discontinuations, and
/// non-PD consent withdrawals normalized per patient-year of exposure.
///
/// Uses each arm's `median_follow_up_months` when present, falling back to
/// `fallback_follow_up_months`. Arms missing `started_n <= 0` or a positive
/// follow-up duration are skipped.
#[must_use]
pub fn compute_exposure_normalized_tolerability(
    arms: &[ArmSafetySlice],
    fallback_follow_up_months: Option<Decimal>,
) -> Vec<ExposureNormalizedTolerability> {
    let mut results = Vec::new();
    for arm in arms {
        let Some(started_n) = arm.started_n.filter(|&n| n > 0) else {
            continue;
        };
        let Some(follow_up) = arm
            .median_follow_up_months
            .or(fallback_follow_up_months)
            .filter(|&m| m > Decimal::ZERO)
        else {
            continue;
        };

        let patient_years = ((Decimal::from(started_n) * follow_up) / dec!(12)).round_dp(2);
        if patient_years <= Decimal::ZERO {
            continue;
        }

        let dose_reductions_n = arm.dose_reductions_n.unwrap_or(0).max(0);
        let dose_interruptions_n = arm.dose_interruptions_n.unwrap_or(0).max(0);
        let ae_discontinuations_n = arm
            .ae_dropout_n
            .unwrap_or_else(|| {
                arm.ae_dropout_pct
                    .map(|pct| {
                        ((pct * Decimal::from(started_n)) / dec!(100))
                            .round_dp(0)
                            .to_i64()
                            .unwrap_or(0)
                    })
                    .unwrap_or(0)
            })
            .max(0);
        let non_pd_consent_withdrawals_n = arm.non_pd_consent_withdrawals_n.unwrap_or(0).max(0);

        let total_tolerability_events = dose_reductions_n
            + dose_interruptions_n
            + ae_discontinuations_n
            + non_pd_consent_withdrawals_n;

        let events_per_patient_year =
            (Decimal::from(total_tolerability_events) / patient_years).round_dp(2);
        let discontinuation_plus_withdrawal_per_py =
            (Decimal::from(ae_discontinuations_n + non_pd_consent_withdrawals_n) / patient_years)
                .round_dp(2);
        let raw_composite_rate_pct = ((Decimal::from(total_tolerability_events) * dec!(100))
            / Decimal::from(started_n))
        .round_dp(1);

        let risk_tier = if events_per_patient_year >= dec!(1.50)
            || discontinuation_plus_withdrawal_per_py >= dec!(0.40)
        {
            RiskTier::High
        } else if events_per_patient_year >= dec!(0.75)
            || discontinuation_plus_withdrawal_per_py >= dec!(0.20)
        {
            RiskTier::Moderate
        } else {
            RiskTier::Low
        };

        let summary = format!(
            "{}: {} events over {} patient-years ({}/PY; disc+non-PD withdrawal {}/PY, raw composite {}%) -> {}",
            arm.arm_name,
            total_tolerability_events,
            patient_years,
            events_per_patient_year,
            discontinuation_plus_withdrawal_per_py,
            raw_composite_rate_pct,
            risk_tier
        );

        results.push(ExposureNormalizedTolerability {
            arm_name: arm.arm_name.clone(),
            started_n,
            median_follow_up_months: follow_up,
            patient_years_exposure: patient_years,
            dose_reductions_n,
            dose_interruptions_n,
            ae_discontinuations_n,
            non_pd_consent_withdrawals_n,
            total_tolerability_events,
            events_per_patient_year,
            discontinuation_plus_withdrawal_per_py,
            raw_composite_rate_pct,
            risk_tier,
            summary,
        });
    }
    results
}

/// Evaluates whether a trial's observed `median_follow_up_months` has reached
/// curated drug-class sentinel toxicity onset windows, emitting
/// [`SafetyForensicsFlagKind::ImmatureSafetyWindow`] flags when immature.
#[must_use]
pub fn evaluate_follow_up_maturity(
    median_follow_up_months: Decimal,
    drug_class: &str,
    custom_benchmark: Option<DrugClassOnsetBenchmark>,
) -> Vec<FollowUpMaturityAssessment> {
    let benchmarks: Vec<DrugClassOnsetBenchmark> = if let Some(custom) = custom_benchmark {
        vec![custom]
    } else {
        match_class_benchmarks(drug_class)
    };

    benchmarks
        .into_iter()
        .map(|bench| {
            let ratio = if bench.median_time_to_onset_months > Decimal::ZERO {
                (median_follow_up_months / bench.median_time_to_onset_months).round_dp(2)
            } else {
                Decimal::ONE
            };
            let is_immature = median_follow_up_months < bench.median_time_to_onset_months;
            let flag = if is_immature {
                let severity = if ratio < dec!(0.75) {
                    ForensicsSeverity::Critical
                } else {
                    ForensicsSeverity::Warning
                };
                Some(SafetyForensicsFlag {
                    kind: SafetyForensicsFlagKind::ImmatureSafetyWindow,
                    severity,
                    title: format!(
                        "Immature safety window ({}): {} mo follow-up < {} mo {} onset",
                        bench.drug_class,
                        median_follow_up_months.round_dp(1),
                        bench.median_time_to_onset_months.round_dp(1),
                        bench.sentinel_toxicity
                    ),
                    detail: format!(
                        "Observed median follow-up ({} mo) is below the curated {} median time-to-onset ({} mo; recommended maturity {} mo). Low reported toxicity rates may reflect right-censoring rather than true tolerability differentiation.",
                        median_follow_up_months.round_dp(1),
                        bench.drug_class,
                        bench.median_time_to_onset_months.round_dp(1),
                        bench.recommended_maturity_months.round_dp(1),
                    ),
                })
            } else {
                None
            };

            let summary = if is_immature {
                format!(
                    "Immature ({} mo vs {} mo {} onset benchmark; ratio {}x).",
                    median_follow_up_months.round_dp(1),
                    bench.median_time_to_onset_months.round_dp(1),
                    bench.sentinel_toxicity,
                    ratio
                )
            } else if median_follow_up_months < bench.recommended_maturity_months {
                format!(
                    "Past median onset ({} mo >= {} mo {}) but below full maturity window ({} mo).",
                    median_follow_up_months.round_dp(1),
                    bench.median_time_to_onset_months.round_dp(1),
                    bench.sentinel_toxicity,
                    bench.recommended_maturity_months.round_dp(1)
                )
            } else {
                format!(
                    "Mature safety window ({} mo >= {} mo recommended for {}).",
                    median_follow_up_months.round_dp(1),
                    bench.recommended_maturity_months.round_dp(1),
                    bench.sentinel_toxicity
                )
            };

            FollowUpMaturityAssessment {
                drug_class: bench.drug_class,
                sentinel_toxicity: bench.sentinel_toxicity,
                observed_median_follow_up_months: median_follow_up_months,
                benchmark_onset_months: bench.median_time_to_onset_months,
                recommended_maturity_months: bench.recommended_maturity_months,
                maturity_ratio: ratio,
                is_immature,
                flag,
                summary,
            }
        })
        .collect()
}

fn match_class_benchmarks(drug_class: &str) -> Vec<DrugClassOnsetBenchmark> {
    let lower = drug_class.trim().to_ascii_lowercase();
    let all = curated_class_onset_benchmarks();
    if lower.is_empty() {
        return Vec::new();
    }
    let mut matched = Vec::new();
    for bench in all {
        let key = bench.drug_class.to_ascii_lowercase();
        let is_match = match key.as_str() {
            "adc" => {
                lower.contains("adc")
                    || lower.contains("antibody-drug")
                    || lower.contains("antibody drug")
                    || lower.contains("conjugate")
            }
            "tki" => {
                lower.contains("tki")
                    || lower.contains("tyrosine kinase")
                    || (lower.contains("kinase") && !lower.contains("btk"))
            }
            "bispecific" => {
                lower.contains("bispecific")
                    || lower.contains("t-cell engager")
                    || lower.contains("tce")
                    || lower.contains("cd3")
            }
            "checkpoint inhibitor" => {
                lower.contains("checkpoint")
                    || lower.contains("pd-1")
                    || lower.contains("pd-l1")
                    || lower.contains("ctla-4")
                    || lower.contains("io")
            }
            "car-t" => {
                lower.contains("car-t") || lower.contains("cart") || lower.contains("cell therapy")
            }
            "btk inhibitor" => lower.contains("btk"),
            "degrader / protac" => {
                lower.contains("degrader") || lower.contains("protac") || lower.contains("celmod")
            }
            _ => lower.contains(&key),
        };
        if is_match {
            matched.push(bench);
        }
    }
    matched
}

/// Cross-checks observed major adverse events against normal-tissue expression
/// profiles (GTEx / HPA) and Open Targets knockout safety liabilities to tag
/// each AE as [`AeOriginTag::OnTargetClassCeiling`],
/// [`AeOriginTag::OffTargetChemicalLiability`], or [`AeOriginTag::Indeterminate`].
#[must_use]
pub fn deconvolve_ae_organ_origin(
    ae_terms: &[String],
    normal_expression: &[NormalTissueExpression],
    knockout_liabilities: &[TargetSafetyLiability],
) -> Vec<AeOrganDeconvolution> {
    const ELEVATED_TPM_THRESHOLD: Decimal = dec!(10);

    ae_terms
        .iter()
        .map(|term| {
            let mapped_organs: Vec<String> = match_organs(term)
                .into_iter()
                .map(str::to_string)
                .collect();

            if mapped_organs.is_empty() {
                return AeOrganDeconvolution {
                    ae_term: term.clone(),
                    mapped_organs,
                    matched_tissues: Vec::new(),
                    matched_knockout_phenotypes: Vec::new(),
                    origin_tag: AeOriginTag::Indeterminate,
                    rationale: "AE term did not map to a canonical organ system in Tome's lexicon."
                        .into(),
                };
            }

            let mut matched_tissues = Vec::new();
            let mut organ_covered_in_expression = false;
            for expr in normal_expression {
                let expr_organ = normalize_tissue_to_organ(&expr.organ);
                let tissue_organ = normalize_tissue_to_organ(&expr.tissue_name);
                let hits_organ = mapped_organs
                    .iter()
                    .any(|o| o.eq_ignore_ascii_case(&expr_organ) || o.eq_ignore_ascii_case(&tissue_organ));
                if !hits_organ {
                    continue;
                }
                organ_covered_in_expression = true;
                let high_rna = expr.rna_tpm.is_some_and(|tpm| tpm >= ELEVATED_TPM_THRESHOLD);
                let high_protein = expr.protein_level.is_some_and(|lvl| lvl.is_elevated());
                if high_rna || high_protein {
                    matched_tissues.push(expr.clone());
                }
            }

            let mut matched_knockout_phenotypes = Vec::new();
            for liab in knockout_liabilities {
                let mut liab_organs: BTreeSet<&'static str> =
                    match_organs(&liab.event).into_iter().collect();
                for tissue in &liab.tissues {
                    for o in match_organs(tissue) {
                        liab_organs.insert(o);
                    }
                }
                let overlaps = mapped_organs
                    .iter()
                    .any(|o| liab_organs.iter().any(|lo| lo.eq_ignore_ascii_case(o)));
                if overlaps {
                    matched_knockout_phenotypes.push(liab.event.clone());
                }
            }

            let (origin_tag, rationale) = if !matched_tissues.is_empty()
                || !matched_knockout_phenotypes.is_empty()
            {
                let mut evidence = Vec::new();
                if !matched_tissues.is_empty() {
                    let tissue_list: Vec<String> = matched_tissues
                        .iter()
                        .take(3)
                        .map(|t| {
                            if let Some(tpm) = t.rna_tpm {
                                format!("{} ({} TPM)", t.tissue_name, tpm.round_dp(1))
                            } else if let Some(lvl) = t.protein_level {
                                format!("{} ({lvl:?})", t.tissue_name)
                            } else {
                                t.tissue_name.clone()
                            }
                        })
                        .collect();
                    evidence.push(format!(
                        "elevated normal-tissue expression in {}",
                        tissue_list.join(", ")
                    ));
                }
                if !matched_knockout_phenotypes.is_empty() {
                    evidence.push(format!(
                        "Open Targets knockout/safety liability ({})",
                        matched_knockout_phenotypes.join(", ")
                    ));
                }
                (
                    AeOriginTag::OnTargetClassCeiling,
                    format!(
                        "{} maps to {} with {}; likely on-target class ceiling.",
                        term,
                        mapped_organs.join("/"),
                        evidence.join(" + ")
                    ),
                )
            } else if organ_covered_in_expression || !normal_expression.is_empty() {
                (
                    AeOriginTag::OffTargetChemicalLiability,
                    format!(
                        "{} maps to {}, where target shows low/absent normal-tissue expression (<10 TPM / low IHC) and no knockout safety liability; likely off-target chemical/payload liability.",
                        term,
                        mapped_organs.join("/")
                    ),
                )
            } else {
                (
                    AeOriginTag::Indeterminate,
                    format!(
                        "{} maps to {}, but no normal-tissue expression profile was supplied to separate on-target vs off-target origin.",
                        term,
                        mapped_organs.join("/")
                    ),
                )
            };

            AeOrganDeconvolution {
                ae_term: term.clone(),
                mapped_organs,
                matched_tissues,
                matched_knockout_phenotypes,
                origin_tag,
                rationale,
            }
        })
        .collect()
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

    #[test]
    fn exposure_normalized_tolerability_exposes_short_followup_hidden_intolerance() {
        // 60 patients followed for only 4 months (20.0 patient-years):
        // Raw AE discontinuation looks modest (5/60 = 8.3%), but adding dose reductions (14),
        // dose interruptions (18), and non-PD consent withdrawals (6) reveals 43 events / 20 PY = 2.15/PY!
        let arms = vec![
            ArmSafetySlice {
                arm_name: "ADC-X 5.4 mg/kg".into(),
                started_n: Some(60),
                ae_dropout_n: Some(5),
                median_follow_up_months: Some(dec!(4.0)),
                dose_reductions_n: Some(14),
                dose_interruptions_n: Some(18),
                non_pd_consent_withdrawals_n: Some(6),
                ..Default::default()
            },
            ArmSafetySlice {
                arm_name: "Placebo".into(),
                started_n: Some(60),
                ae_dropout_n: Some(2),
                median_follow_up_months: Some(dec!(12.0)),
                dose_reductions_n: Some(2),
                dose_interruptions_n: Some(3),
                non_pd_consent_withdrawals_n: Some(1),
                ..Default::default()
            },
        ];

        let results = compute_exposure_normalized_tolerability(&arms, None);
        assert_eq!(results.len(), 2);

        let active = &results[0];
        assert_eq!(active.patient_years_exposure, dec!(20.00));
        assert_eq!(active.total_tolerability_events, 43);
        assert_eq!(active.events_per_patient_year, dec!(2.15));
        assert_eq!(active.discontinuation_plus_withdrawal_per_py, dec!(0.55));
        assert_eq!(active.risk_tier, RiskTier::High);

        let placebo = &results[1];
        assert_eq!(placebo.patient_years_exposure, dec!(60.00));
        assert_eq!(placebo.events_per_patient_year, dec!(0.13));
        assert_eq!(placebo.risk_tier, RiskTier::Low);
    }

    #[test]
    fn four_month_adc_followup_triggers_ild_immature_safety_window_trap() {
        let immature = evaluate_follow_up_maturity(dec!(4.0), "HER2-directed ADC", None);
        assert_eq!(immature.len(), 1);
        assert!(immature[0].is_immature);
        assert_eq!(immature[0].benchmark_onset_months, dec!(4.5));
        let flag = immature[0]
            .flag
            .as_ref()
            .expect("expected ImmatureSafetyWindow flag");
        assert_eq!(flag.kind, SafetyForensicsFlagKind::ImmatureSafetyWindow);
        assert_eq!(flag.severity, ForensicsSeverity::Warning);

        // Very short 2.5-month ADC follow-up escalates to Critical (< 0.75 * 4.5)
        let very_immature = evaluate_follow_up_maturity(dec!(2.5), "ADC", None);
        assert_eq!(
            very_immature[0].flag.as_ref().unwrap().severity,
            ForensicsSeverity::Critical
        );

        // Mature 10-month follow-up clears the immature window flag
        let mature = evaluate_follow_up_maturity(dec!(10.0), "ADC", None);
        assert!(!mature[0].is_immature);
        assert!(mature[0].flag.is_none());

        // Check other drug classes: TKI (3.0 mo), Bispecific (5.0 mo), Checkpoint (3.5 mo)
        assert!(evaluate_follow_up_maturity(dec!(2.5), "Oral TKI", None)[0].is_immature);
        assert!(evaluate_follow_up_maturity(dec!(4.0), "CD3 Bispecific", None)[0].is_immature);
        assert!(evaluate_follow_up_maturity(dec!(3.0), "PD-1 Checkpoint", None)[0].is_immature);
    }

    #[test]
    fn deconvolves_on_target_class_ceiling_vs_off_target_chemical_liability() {
        use crate::domain::safety_forensics::ExpressionLevel;

        let expression = vec![
            NormalTissueExpression {
                gene_symbol: "ERBB2".into(),
                organ: "Pulmonary".into(),
                tissue_name: "Lung".into(),
                rna_tpm: Some(dec!(46.8)),
                protein_level: Some(ExpressionLevel::High),
                source: "gtex_v2+hpa".into(),
            },
            NormalTissueExpression {
                gene_symbol: "ERBB2".into(),
                organ: "Hepatic".into(),
                tissue_name: "Liver".into(),
                rna_tpm: Some(dec!(1.8)),
                protein_level: Some(ExpressionLevel::None),
                source: "gtex_v2+hpa".into(),
            },
        ];
        let knockouts = vec![TargetSafetyLiability {
            event: "Interstitial lung disease".into(),
            event_id: None,
            datasource: Some("Force".into()),
            literature: None,
            url: None,
            effects: vec![],
            tissues: vec!["lung".into()],
        }];

        let aes = vec![
            "Interstitial lung disease".into(),
            "Hepatotoxicity".into(),
            "Fatigue".into(),
        ];

        let out = deconvolve_ae_organ_origin(&aes, &expression, &knockouts);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].origin_tag, AeOriginTag::OnTargetClassCeiling);
        assert!(!out[0].matched_tissues.is_empty());
        assert!(!out[0].matched_knockout_phenotypes.is_empty());

        assert_eq!(out[1].origin_tag, AeOriginTag::OffTargetChemicalLiability);
        assert!(out[1].matched_tissues.is_empty());

        assert_eq!(out[2].origin_tag, AeOriginTag::Indeterminate);
    }

    #[test]
    fn legacy_trial_safety_profile_json_deserializes_backward_compatibly() {
        use crate::domain::safety_forensics::TrialSafetyProfile;

        let legacy_json = serde_json::json!({
            "trial_id": ClinicalTrialId::new().to_string(),
            "nct_id": "NCT09999999",
            "arms": [
                {
                    "arm_name": "Drug A 100 mg",
                    "started_n": 50,
                    "sae_rate_pct": "12.0"
                }
            ],
            "sae_terms": ["Pneumonitis"],
            "source": "ctgov_results",
            "fetched_at": Utc::now().to_rfc3339()
        });

        let parsed: TrialSafetyProfile = serde_json::from_value(legacy_json).unwrap();
        assert_eq!(parsed.arms.len(), 1);
        assert_eq!(parsed.arms[0].median_follow_up_months, None);
        assert_eq!(parsed.arms[0].dose_reductions_n, None);
        assert_eq!(parsed.effective_median_follow_up_months(), None);
    }
}
