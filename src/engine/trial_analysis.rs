//! Pure clinical trial design rigor scoring, protocol amendment diffing,
//! and competitive landscape / graveyard analysis (zero I/O, exact `Decimal`).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::domain::research::{
    ClinicalTrial, ClinicalTrialSearchHit, EndpointHardness, LandscapeQuery, LandscapeSummary,
    PhaseCount, ProgramLandscapeResponse, StopReasonCategory, StopReasonCount, TrialAmendment,
    TrialAmendmentKind, TrialAmendmentSeverity, TrialDiff, TrialOutcome, TrialRevision,
    TrialRigorDimension, TrialRigorScore,
};
use crate::ids::TrialRevisionId;

/// Checks whether `needle` appears in `haystack` bounded by non-alphanumeric characters
/// (or string edges), preventing short acronyms like "orr" or "mace" from matching inside
/// unrelated words such as "corrected" or "pharmaceutical".
fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let before_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// Deterministic keyword heuristic classifying a trial's primary outcomes into endpoint hardness.
pub fn classify_endpoint_hardness(
    primary_outcomes: &[TrialOutcome],
    phase: &str,
) -> EndpointHardness {
    if primary_outcomes.is_empty() {
        return EndpointHardness::Unknown;
    }

    let combined_raw = primary_outcomes
        .iter()
        .map(|o| format!("{} {}", o.measure, o.description.as_deref().unwrap_or("")))
        .collect::<Vec<_>>()
        .join(" | ");
    let combined = combined_raw.to_ascii_lowercase();

    let hard_phrases = [
        "overall survival",
        "all-cause mortality",
        "cardiovascular death",
        "major adverse cardiovascular",
        "hospitalization",
        "clinical remission",
        "complete remission",
        "disease-free survival",
        "event-free survival",
        "relapse-free survival",
        "metastasis-free survival",
        "disability progression",
        "clinical cure",
        "exacerbation rate",
        "annualized relapse rate",
        "seizure frequency",
        "pain score",
        "six-minute walk",
        "6-minute walk",
    ];
    let hard_words = [
        "mace", "nyha", "6mwd", "edss", "cdr-sb", "adas-cog", "updrs", "alsfrs",
    ];
    if hard_phrases.iter().any(|k| combined.contains(k))
        || hard_words.iter().any(|w| contains_word(&combined, w))
    {
        return EndpointHardness::HardClinical;
    }

    let surrogate_phrases = [
        "progression-free survival",
        "progression free survival",
        "objective response rate",
        "overall response rate",
        "complete response",
        "pathological complete response",
        "pathologic complete response",
        "ldl cholesterol",
        "systolic blood pressure",
        "pasi 75",
        "pasi 90",
        "mayo score",
        "nash resolution",
        "mash resolution",
        "fibrosis improvement",
        "body weight",
        "weight loss",
        "viral load",
        "sustained virologic",
        "minimal residual disease",
        "proteinuria",
    ];
    let surrogate_words = [
        "orr", "pfs", "hba1c", "ldl-c", "fev1", "fvc", "acr20", "acr50", "pasi75", "pasi90",
        "easi-75", "easi75", "iga", "svr12", "mrd", "egfr",
    ];
    if surrogate_phrases.iter().any(|k| combined.contains(k))
        || surrogate_words.iter().any(|w| contains_word(&combined, w))
        || contains_word(&combined_raw, "pCR")
    {
        return EndpointHardness::ValidatedSurrogate;
    }

    let safety_phrases = [
        "adverse event",
        "dose-limiting toxicit",
        "dose limiting toxicit",
        "maximum tolerated dose",
        "recommended phase 2 dose",
        "safety",
        "tolerability",
        "pharmacokinetic",
        "half-life",
    ];
    let safety_words = [
        "dlt", "dlts", "mtd", "rp2d", "cmax", "auc", "t1/2", "teae", "teaes", "sae", "saes",
    ];
    if safety_phrases.iter().any(|k| combined.contains(k))
        || safety_words.iter().any(|w| contains_word(&combined, w))
    {
        return EndpointHardness::SafetyPk;
    }

    let biomarker_phrases = [
        "biomarker",
        "pharmacodynamic",
        "target engagement",
        "cytokine",
        "expression",
        "methylation",
        "immunogenicity",
        "antibody titer",
        "exploratory",
        "imaging",
    ];
    let biomarker_words = ["pet", "mri", "rt-pcr", "qpcr", "pcr"];
    if biomarker_phrases.iter().any(|k| combined.contains(k))
        || biomarker_words.iter().any(|w| contains_word(&combined, w))
    {
        return EndpointHardness::ExploratoryBiomarker;
    }

    if is_phase1_only(phase) {
        EndpointHardness::SafetyPk
    } else {
        EndpointHardness::Unknown
    }
}

fn phase_tier(phase: &str) -> u8 {
    let upper = phase.to_ascii_uppercase();
    if upper.contains("PHASE 3") || upper.contains("PHASE3") {
        3
    } else if upper.contains("PHASE 2") || upper.contains("PHASE2") {
        2
    } else if upper.contains("PHASE 1") || upper.contains("PHASE1") {
        1
    } else if upper.contains("PHASE 4") || upper.contains("PHASE4") {
        4
    } else {
        0
    }
}

fn is_phase1_only(phase: &str) -> bool {
    let upper = phase.to_ascii_uppercase();
    (upper.contains("PHASE 1") || upper.contains("PHASE1"))
        && !upper.contains("PHASE 2")
        && !upper.contains("PHASE2")
        && !upper.contains("PHASE 3")
        && !upper.contains("PHASE3")
}

/// Computes a transparent 0–100 Trial Design Rigor Score from deep ClinicalTrials.gov v2 protocol details.
/// Returns `None` when deep protocol metadata has not been synced yet.
pub fn score_trial_design(trial: &ClinicalTrial) -> Option<TrialRigorScore> {
    let proto = trial.protocol.as_ref()?;
    let tier = phase_tier(&trial.phase);
    let mut flags: Vec<String> = Vec::new();
    let mut dimensions: Vec<TrialRigorDimension> = Vec::with_capacity(5);

    // 1. Randomization & Control (25 pts)
    let alloc = proto
        .allocation
        .as_deref()
        .unwrap_or("")
        .to_ascii_uppercase();
    let model = proto
        .intervention_model
        .as_deref()
        .unwrap_or("")
        .to_ascii_uppercase();
    let has_comparator_arm = proto.arm_groups.iter().any(|a| {
        let t = a.arm_type.as_deref().unwrap_or("").to_ascii_uppercase();
        t.contains("PLACEBO") || t.contains("ACTIVE_COMPARATOR") || t.contains("SHAM")
    });
    let is_single_arm = model.contains("SINGLE_GROUP") || proto.arm_groups.len() == 1;
    let is_randomized = alloc == "RANDOMIZED";

    let (rand_score, rand_detail) = if is_randomized && has_comparator_arm {
        (dec!(25), "Randomized with placebo/active comparator".into())
    } else if is_randomized && !is_single_arm {
        (
            dec!(18),
            "Randomized multi-arm (no explicit placebo/SOC arm)".into(),
        )
    } else if !is_single_arm && has_comparator_arm {
        (dec!(12), "Non-randomized with comparator arm".into())
    } else if is_single_arm {
        if tier >= 2 {
            flags.push(format!("Single-arm {} study", trial.phase));
        }
        (
            if tier == 1 { dec!(10) } else { dec!(4) },
            "Single-arm / uncontrolled design".into(),
        )
    } else {
        (dec!(8), "Allocation / comparator not specified".into())
    };
    dimensions.push(TrialRigorDimension {
        key: "randomization_control".into(),
        label: "Randomization & Control".into(),
        score: rand_score,
        max_score: dec!(25),
        detail: rand_detail,
    });

    // 2. Masking / Blinding (20 pts)
    let masking = proto.masking.as_deref().unwrap_or("").to_ascii_uppercase();
    let (mask_score, mask_detail) = match masking.as_str() {
        "QUADRUPLE" | "TRIPLE" | "DOUBLE" => {
            (dec!(20), format!("{} blinding", title_case_enum(&masking)))
        }
        "SINGLE" => (dec!(10), "Single-blind".into()),
        "NONE" => {
            if tier >= 3 {
                flags.push("Open-label Phase 3 trial".into());
            } else if tier == 2 {
                flags.push("Open-label Phase 2 trial".into());
            }
            (
                if tier == 1 { dec!(8) } else { dec!(3) },
                "Open-label (no masking)".into(),
            )
        }
        _ => (dec!(6), "Masking not reported".into()),
    };
    dimensions.push(TrialRigorDimension {
        key: "masking".into(),
        label: "Masking / Blinding".into(),
        score: mask_score,
        max_score: dec!(20),
        detail: mask_detail,
    });

    // 3. Primary Endpoint Hardness (25 pts)
    let (endpoint_hardness, endpoint_hardness_is_override) = match trial.endpoint_hardness_override
    {
        Some(ov) => (ov, true),
        None => (
            classify_endpoint_hardness(&proto.primary_outcomes, &trial.phase),
            false,
        ),
    };
    let (ep_score, ep_detail) = if proto.primary_outcomes.is_empty()
        && !endpoint_hardness_is_override
    {
        flags.push("No primary outcomes listed".into());
        (dec!(0), "No primary outcome measures recorded".into())
    } else {
        match endpoint_hardness {
            EndpointHardness::HardClinical => (dec!(25), "Hard clinical outcome endpoint".into()),
            EndpointHardness::ValidatedSurrogate => {
                (dec!(18), "Validated surrogate clinical endpoint".into())
            }
            EndpointHardness::SafetyPk => {
                if tier >= 2 {
                    flags.push(format!("Safety/PK primary endpoint in {}", trial.phase));
                    (
                        dec!(8),
                        "Safety/PK primary endpoint in efficacy phase".into(),
                    )
                } else {
                    (
                        dec!(16),
                        "Safety/PK primary endpoint (Phase 1 appropriate)".into(),
                    )
                }
            }
            EndpointHardness::ExploratoryBiomarker => {
                if tier >= 2 {
                    flags.push("Exploratory biomarker primary endpoint".into());
                }
                (dec!(8), "Exploratory / biomarker primary endpoint".into())
            }
            EndpointHardness::Unknown => (dec!(10), "Unclassified primary endpoint".into()),
        }
    };
    dimensions.push(TrialRigorDimension {
        key: "endpoint_hardness".into(),
        label: "Primary Endpoint".into(),
        score: ep_score,
        max_score: dec!(25),
        detail: ep_detail,
    });

    // 4. Phase-Adjusted Sample Size Adequacy (20 pts)
    let (enroll_score, enroll_detail) = match trial.enrollment {
        Some(n) if n > 0 => {
            let (full, good, min_ok) = match tier {
                3 | 4 => (300, 150, 80),
                2 => (120, 60, 30),
                1 => (40, 20, 10),
                _ => (100, 50, 20),
            };
            let suffix = proto
                .enrollment_type
                .as_deref()
                .map(|t| format!(" ({})", t.to_ascii_lowercase()))
                .unwrap_or_default();
            if n >= full {
                (dec!(20), format!("N = {n}{suffix} — strong for phase"))
            } else if n >= good {
                (dec!(14), format!("N = {n}{suffix} — adequate for phase"))
            } else if n >= min_ok {
                if tier >= 3 {
                    flags.push(format!("Small Phase 3 sample size (N = {n})"));
                }
                (dec!(8), format!("N = {n}{suffix} — modest for phase"))
            } else {
                if tier >= 2 {
                    flags.push(format!("Small sample size for {} (N = {n})", trial.phase));
                }
                (dec!(3), format!("N = {n}{suffix} — very small cohort"))
            }
        }
        _ => (dec!(0), "Enrollment not reported".into()),
    };
    dimensions.push(TrialRigorDimension {
        key: "sample_size".into(),
        label: "Sample Size".into(),
        score: enroll_score,
        max_score: dec!(20),
        detail: enroll_detail,
    });

    // 5. Multi-Center Breadth (10 pts)
    let country_count = proto.countries.len();
    let (site_score, site_detail) = match proto.site_count {
        Some(sites) if sites >= 20 => (dec!(10), format_site_breadth(sites, country_count)),
        Some(sites) if sites >= 5 => (dec!(7), format_site_breadth(sites, country_count)),
        Some(sites) if sites >= 2 => (dec!(4), format_site_breadth(sites, country_count)),
        Some(1) => {
            if tier >= 2 {
                flags.push("Single-center trial".into());
            }
            (dec!(1), "Single-center study".into())
        }
        _ => (dec!(3), "Site footprint not reported".into()),
    };
    dimensions.push(TrialRigorDimension {
        key: "site_breadth".into(),
        label: "Multi-Center Breadth".into(),
        score: site_score,
        max_score: dec!(10),
        detail: site_detail,
    });

    // Status risk flags (positive signals like results posting are rendered as separate badges)
    let status_upper = trial.overall_status.trim().to_ascii_uppercase();
    if matches!(
        status_upper.as_str(),
        "TERMINATED" | "SUSPENDED" | "WITHDRAWN"
    ) {
        flags.push(format!("Trial status: {}", trial.overall_status));
    }

    let total: Decimal = dimensions.iter().map(|d| d.score).sum();
    let grade = if total >= dec!(80) {
        "A"
    } else if total >= dec!(65) {
        "B"
    } else if total >= dec!(50) {
        "C"
    } else if total >= dec!(35) {
        "D"
    } else {
        "F"
    }
    .to_string();

    Some(TrialRigorScore {
        total,
        grade,
        endpoint_hardness,
        endpoint_hardness_is_override,
        flags,
        dimensions,
    })
}

fn format_site_breadth(sites: i64, country_count: usize) -> String {
    let site_word = if sites == 1 { "site" } else { "sites" };
    match country_count {
        0 => format!("{sites} {site_word}"),
        1 => format!("{sites} {site_word} in 1 country"),
        n => format!("{sites} {site_word} across {n} countries"),
    }
}

fn title_case_enum(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase().replace('_', " ");
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Pure diff comparing a tracked `ClinicalTrial` against a fresh ClinicalTrials.gov hit,
/// detecting both status/date shifts and deep protocol mutations.
pub fn diff_trial_protocol(existing: &ClinicalTrial, fresh: &ClinicalTrialSearchHit) -> TrialDiff {
    let old_status_trim = existing.overall_status.trim();
    let new_status_trim = fresh.overall_status.trim();
    let status_changed = !old_status_trim.is_empty()
        && !new_status_trim.is_empty()
        && !old_status_trim.eq_ignore_ascii_case(new_status_trim);
    let primary_completion_changed = existing.primary_completion_date.is_some()
        && existing.primary_completion_date != fresh.primary_completion_date;

    let mut amendments: Vec<TrialAmendment> = Vec::new();

    if status_changed {
        let new_upper = new_status_trim.to_ascii_uppercase();
        let severity = if matches!(new_upper.as_str(), "TERMINATED" | "SUSPENDED" | "WITHDRAWN") {
            TrialAmendmentSeverity::Critical
        } else {
            TrialAmendmentSeverity::Warning
        };
        amendments.push(TrialAmendment {
            kind: TrialAmendmentKind::StatusChanged,
            field: "overall_status".into(),
            old_value: Some(old_status_trim.to_string()),
            new_value: Some(new_status_trim.to_string()),
            severity,
            summary: format!("Status: {old_status_trim} -> {new_status_trim}"),
        });
    }

    if primary_completion_changed {
        let old_str = existing.primary_completion_date.map(|d| d.to_string());
        let new_str = fresh.primary_completion_date.map(|d| d.to_string());
        amendments.push(TrialAmendment {
            kind: TrialAmendmentKind::PrimaryCompletionChanged,
            field: "primary_completion_date".into(),
            old_value: old_str.clone(),
            new_value: new_str.clone(),
            severity: TrialAmendmentSeverity::Warning,
            summary: format!(
                "Primary completion: {} -> {}",
                old_str.as_deref().unwrap_or("none"),
                new_str.as_deref().unwrap_or("none")
            ),
        });
    }

    // Enrollment shift detection (>= 15% change, or >= 10 patients when N < 60)
    if let (Some(old_n), Some(new_n)) = (existing.enrollment, fresh.enrollment)
        && old_n > 0
        && new_n != old_n
    {
        let delta = i128::from(new_n) - i128::from(old_n);
        let abs_delta = delta.abs();
        let pct_x100 = (abs_delta * 100) / i128::from(old_n);
        let material = pct_x100 >= 15 || (old_n < 60 && abs_delta >= 10);
        if material {
            let signed_pct = (delta * 100) / i128::from(old_n);
            let severity = if delta < 0 && pct_x100 >= 15 {
                TrialAmendmentSeverity::Critical
            } else {
                TrialAmendmentSeverity::Warning
            };
            amendments.push(TrialAmendment {
                kind: TrialAmendmentKind::EnrollmentChanged,
                field: "enrollment".into(),
                old_value: Some(old_n.to_string()),
                new_value: Some(new_n.to_string()),
                severity,
                summary: format!(
                    "Enrollment: {old_n} -> {new_n} ({}{signed_pct}%)",
                    if delta > 0 { "+" } else { "" }
                ),
            });
        }
    }

    // Deep protocol mutations only run when the existing row already had a protocol snapshot
    // so first-time backfill from legacy rows never spams phantom amendment alerts.
    if let (Some(old_proto), Some(new_proto)) = (&existing.protocol, &fresh.protocol) {
        let tier = phase_tier(&existing.phase);

        // Primary outcomes changed (measures) vs timeframe-only shift
        let old_primary = normalize_outcome_measures(&old_proto.primary_outcomes);
        let new_primary = normalize_outcome_measures(&new_proto.primary_outcomes);
        if !old_primary.is_empty() && !new_primary.is_empty() && old_primary != new_primary {
            let severity = if tier >= 2 {
                TrialAmendmentSeverity::Critical
            } else {
                TrialAmendmentSeverity::Warning
            };
            let old_joined = old_proto
                .primary_outcomes
                .iter()
                .map(|o| o.measure.trim())
                .collect::<Vec<_>>()
                .join("; ");
            let new_joined = new_proto
                .primary_outcomes
                .iter()
                .map(|o| o.measure.trim())
                .collect::<Vec<_>>()
                .join("; ");
            amendments.push(TrialAmendment {
                kind: TrialAmendmentKind::PrimaryEndpointChanged,
                field: "primary_outcomes".into(),
                old_value: Some(old_joined),
                new_value: Some(new_joined),
                severity,
                summary: format!(
                    "Primary endpoint(s) amended ({} -> {} measures)",
                    old_proto.primary_outcomes.len(),
                    new_proto.primary_outcomes.len()
                ),
            });
        } else {
            let old_primary_tf = normalize_outcome_timeframes(&old_proto.primary_outcomes);
            let new_primary_tf = normalize_outcome_timeframes(&new_proto.primary_outcomes);
            if !old_primary_tf.is_empty()
                && !new_primary_tf.is_empty()
                && old_primary_tf != new_primary_tf
            {
                let old_tf_joined = old_proto
                    .primary_outcomes
                    .iter()
                    .filter_map(|o| o.time_frame.as_deref().map(str::trim))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("; ");
                let new_tf_joined = new_proto
                    .primary_outcomes
                    .iter()
                    .filter_map(|o| o.time_frame.as_deref().map(str::trim))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("; ");
                amendments.push(TrialAmendment {
                    kind: TrialAmendmentKind::OutcomeTimeframeChanged,
                    field: "primary_outcomes.time_frame".into(),
                    old_value: Some(old_tf_joined.clone()),
                    new_value: Some(new_tf_joined.clone()),
                    severity: if tier >= 2 {
                        TrialAmendmentSeverity::Critical
                    } else {
                        TrialAmendmentSeverity::Warning
                    },
                    summary: format!(
                        "Primary outcome timeframe amended: {old_tf_joined} -> {new_tf_joined}"
                    ),
                });
            }
        }

        // Secondary outcomes changed (measure or timeframe)
        let old_secondary = normalize_outcome_signatures(&old_proto.secondary_outcomes);
        let new_secondary = normalize_outcome_signatures(&new_proto.secondary_outcomes);
        if !old_secondary.is_empty() && !new_secondary.is_empty() && old_secondary != new_secondary
        {
            amendments.push(TrialAmendment {
                kind: TrialAmendmentKind::SecondaryOutcomeChanged,
                field: "secondary_outcomes".into(),
                old_value: Some(format!("{} outcomes", old_proto.secondary_outcomes.len())),
                new_value: Some(format!("{} outcomes", new_proto.secondary_outcomes.len())),
                severity: if tier >= 3 {
                    TrialAmendmentSeverity::Warning
                } else {
                    TrialAmendmentSeverity::Info
                },
                summary: format!(
                    "Secondary outcomes amended ({} -> {} measures)",
                    old_proto.secondary_outcomes.len(),
                    new_proto.secondary_outcomes.len()
                ),
            });
        }

        // Eligibility criteria text changed materially
        let old_elig = normalize_opt_str(old_proto.eligibility_criteria.as_deref());
        let new_elig = normalize_opt_str(new_proto.eligibility_criteria.as_deref());
        if let (Some(oe), Some(ne)) = (old_elig, new_elig)
            && oe != ne
        {
            let old_len = oe.len().max(1);
            let delta_pct = (oe.len().abs_diff(ne.len()) * 100) / old_len;
            let severity = if tier >= 2 && delta_pct >= 15 {
                TrialAmendmentSeverity::Critical
            } else {
                TrialAmendmentSeverity::Warning
            };
            amendments.push(TrialAmendment {
                kind: TrialAmendmentKind::EligibilityChanged,
                field: "eligibility_criteria".into(),
                old_value: Some(format!("{} chars", oe.len())),
                new_value: Some(format!("{} chars", ne.len())),
                severity,
                summary: format!(
                    "Eligibility criteria amended ({} -> {} chars)",
                    oe.len(),
                    ne.len()
                ),
            });
        }

        // Site or country footprint shrunk >= 25%
        let site_shrink = match (old_proto.site_count, new_proto.site_count) {
            (Some(old_s), Some(new_s)) if old_s >= 4 && new_s < old_s => {
                let drop_pct = ((old_s - new_s) * 100) / old_s;
                (drop_pct >= 25).then_some((old_s, new_s, drop_pct, "sites"))
            }
            _ => None,
        };
        let country_shrink = if site_shrink.is_none()
            && old_proto.countries.len() >= 4
            && new_proto.countries.len() < old_proto.countries.len()
        {
            let old_c = old_proto.countries.len() as i64;
            let new_c = new_proto.countries.len() as i64;
            let drop_pct = ((old_c - new_c) * 100) / old_c;
            (drop_pct >= 25).then_some((old_c, new_c, drop_pct, "countries"))
        } else {
            None
        };
        if let Some((old_cnt, new_cnt, drop_pct, unit)) = site_shrink.or(country_shrink) {
            amendments.push(TrialAmendment {
                kind: TrialAmendmentKind::SiteFootprintShrunk,
                field: if unit == "sites" {
                    "site_count".into()
                } else {
                    "countries".into()
                },
                old_value: Some(old_cnt.to_string()),
                new_value: Some(new_cnt.to_string()),
                severity: if drop_pct >= 40 {
                    TrialAmendmentSeverity::Critical
                } else {
                    TrialAmendmentSeverity::Warning
                },
                summary: format!(
                    "Trial footprint shrunk: {old_cnt} -> {new_cnt} {unit} (-{drop_pct}%)"
                ),
            });
        }

        // Arm groups changed (count or normalized labels)
        let old_arms = normalize_arm_signatures(&old_proto.arm_groups);
        let new_arms = normalize_arm_signatures(&new_proto.arm_groups);
        if !old_arms.is_empty() && !new_arms.is_empty() && old_arms != new_arms {
            amendments.push(TrialAmendment {
                kind: TrialAmendmentKind::ArmsChanged,
                field: "arm_groups".into(),
                old_value: Some(format!("{} arms", old_proto.arm_groups.len())),
                new_value: Some(format!("{} arms", new_proto.arm_groups.len())),
                severity: TrialAmendmentSeverity::Warning,
                summary: format!(
                    "Study arms amended ({} -> {} arms)",
                    old_proto.arm_groups.len(),
                    new_proto.arm_groups.len()
                ),
            });
        }

        // ClinicalTrials.gov results posted
        if !old_proto.has_results && new_proto.has_results {
            amendments.push(TrialAmendment {
                kind: TrialAmendmentKind::ResultsPosted,
                field: "has_results".into(),
                old_value: Some("false".into()),
                new_value: Some("true".into()),
                severity: TrialAmendmentSeverity::Warning,
                summary: "Results posted on ClinicalTrials.gov".into(),
            });
        }

        // whyStopped added or changed
        let old_why = normalize_opt_str(old_proto.why_stopped.as_deref());
        let new_why = normalize_opt_str(new_proto.why_stopped.as_deref());
        if new_why.is_some() && old_why != new_why {
            amendments.push(TrialAmendment {
                kind: TrialAmendmentKind::WhyStoppedAdded,
                field: "why_stopped".into(),
                old_value: old_proto.why_stopped.clone(),
                new_value: new_proto.why_stopped.clone(),
                severity: TrialAmendmentSeverity::Critical,
                summary: format!(
                    "Stop reason: {}",
                    new_proto.why_stopped.as_deref().unwrap_or("")
                ),
            });
        }
    }

    TrialDiff {
        trial_id: existing.id,
        nct_id: existing.nct_id.clone(),
        status_changed,
        old_status: if status_changed {
            Some(old_status_trim.to_string())
        } else {
            None
        },
        new_status: new_status_trim.to_string(),
        primary_completion_changed,
        old_primary_completion_date: if primary_completion_changed {
            existing.primary_completion_date
        } else {
            None
        },
        new_primary_completion_date: fresh.primary_completion_date,
        amendments,
    }
}

fn normalize_outcome_measures(outcomes: &[TrialOutcome]) -> BTreeSet<String> {
    outcomes
        .iter()
        .map(|o| {
            o.measure
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn normalize_outcome_timeframes(outcomes: &[TrialOutcome]) -> BTreeSet<String> {
    outcomes
        .iter()
        .filter_map(|o| {
            let tf = o
                .time_frame
                .as_deref()?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            if tf.is_empty() {
                None
            } else {
                let meas = o
                    .measure
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_ascii_lowercase();
                Some(format!("{meas}|{tf}"))
            }
        })
        .collect()
}

fn normalize_outcome_signatures(outcomes: &[TrialOutcome]) -> BTreeSet<String> {
    outcomes
        .iter()
        .map(|o| {
            let meas = o
                .measure
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            let tf = o
                .time_frame
                .as_deref()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            format!("{meas}|{tf}")
        })
        .filter(|s| s != "|")
        .collect()
}

fn normalize_arm_signatures(arms: &[crate::domain::research::TrialArmGroup]) -> BTreeSet<String> {
    arms.iter()
        .map(|a| {
            format!(
                "{}|{}",
                a.arm_type
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase(),
                a.label
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_ascii_lowercase()
            )
        })
        .filter(|s| s != "|")
        .collect()
}

fn normalize_opt_str(val: Option<&str>) -> Option<String> {
    val.map(|s| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase()
    })
    .filter(|s| !s.is_empty())
}

/// Applies a fresh ClinicalTrials.gov hit to an existing tracked `ClinicalTrial`,
/// returning the updated trial, its `TrialDiff`, and an optional persisted `TrialRevision`.
pub fn apply_trial_hit(
    existing: &ClinicalTrial,
    hit: &ClinicalTrialSearchHit,
    now: DateTime<Utc>,
) -> (ClinicalTrial, TrialDiff, Option<TrialRevision>) {
    let diff = diff_trial_protocol(existing, hit);
    let mut next = existing.clone();

    if diff.status_changed {
        next.prev_status = Some(existing.overall_status.trim().to_string());
    }
    if diff.primary_completion_changed {
        next.prev_primary_completion_date = existing.primary_completion_date;
    }

    next.brief_title = hit.brief_title.clone();
    next.phase = hit.phase.clone();
    if !hit.overall_status.trim().is_empty() {
        next.overall_status = hit.overall_status.trim().to_string();
    }
    next.conditions = hit.conditions.clone();
    next.interventions = hit.interventions.clone();
    next.enrollment = hit.enrollment;
    next.primary_completion_date = hit.primary_completion_date;
    next.primary_completion_precision = hit.primary_completion_precision;
    next.completion_date = hit.completion_date;
    if let Some(proto) = &hit.protocol {
        next.protocol = Some(proto.clone());
    }
    next.last_synced_at = Some(now);
    next.updated_at = now;

    let revision = if diff.has_changes() && !diff.amendments.is_empty() {
        let summary = diff
            .amendments
            .iter()
            .map(|a| a.summary.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        Some(TrialRevision {
            id: TrialRevisionId::new(),
            trial_id: existing.id,
            nct_id: existing.nct_id.clone(),
            detected_at: now,
            summary,
            amendments: diff.amendments.clone(),
        })
    } else {
        None
    };

    (next, diff, revision)
}

/// Categorizes ClinicalTrials.gov `whyStopped` free text into standard biotech failure buckets.
pub fn classify_stop_reason(why_stopped: Option<&str>) -> StopReasonCategory {
    let Some(raw) = why_stopped else {
        return StopReasonCategory::Other;
    };
    let lower = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if lower.is_empty() {
        return StopReasonCategory::Other;
    }

    // Strip common negated safety/efficacy disclaimers (e.g. "no safety concerns",
    // "business decision; not related to safety or efficacy") before keyword matching.
    let mut cleaned = lower;
    for negated in [
        "not related to safety or efficacy",
        "not due to safety or efficacy",
        "unrelated to safety or efficacy",
        "no safety or efficacy",
        "not related to efficacy or safety",
        "not due to efficacy or safety",
        "unrelated to efficacy or safety",
        "no efficacy or safety",
        "not related to safety",
        "unrelated to safety",
        "not due to safety",
        "not for safety",
        "not safety-related",
        "not safety related",
        "not a safety",
        "non-safety",
        "without safety",
        "no safety",
        "no toxicity",
        "not related to efficacy",
        "unrelated to efficacy",
        "not due to efficacy",
        "not for efficacy",
    ] {
        cleaned = cleaned.replace(negated, " ");
    }

    let safety_kw = [
        "safety",
        "toxicit",
        "adverse",
        "clinical hold",
        "fda hold",
        "dsmb",
        "dsmc",
        "hepatotox",
        "cardiotox",
        "mortality",
        "death",
        "side effect",
        "tolerab",
        "benefit-risk",
        "risk-benefit",
    ];
    if safety_kw.iter().any(|k| cleaned.contains(k)) {
        return StopReasonCategory::SafetyToxicity;
    }

    let efficacy_kw = [
        "futility",
        "lack of efficacy",
        "efficacy",
        "primary endpoint",
        "did not meet",
        "failed to meet",
        "no clinical benefit",
        "interim analysis",
        "insufficient activity",
        "not effective",
    ];
    if efficacy_kw.iter().any(|k| cleaned.contains(k)) {
        return StopReasonCategory::EfficacyFutility;
    }

    let enroll_phrases = [
        "enrollment",
        "accrual",
        "recruitment",
        "slow",
        "covid",
        "pandemic",
        "feasibility",
        "investigator",
        "supply",
        "manufacturing",
    ];
    let enroll_words = ["site", "sites"];
    if enroll_phrases.iter().any(|k| cleaned.contains(k))
        || enroll_words.iter().any(|w| contains_word(&cleaned, w))
    {
        return StopReasonCategory::EnrollmentOperational;
    }

    let business_kw = [
        "business",
        "strategic",
        "funding",
        "financial",
        "sponsor decision",
        "priorit",
        "pipeline",
        "commercial",
        "portfolio",
        "terminated by sponsor",
        "administrative",
    ];
    if business_kw.iter().any(|k| cleaned.contains(k)) {
        return StopReasonCategory::BusinessStrategic;
    }

    StopReasonCategory::Other
}

/// Buckets landscape search hits into active rivals, trial graveyard, and completed precedents.
pub fn summarize_landscape(
    query: LandscapeQuery,
    hits: Vec<ClinicalTrialSearchHit>,
) -> ProgramLandscapeResponse {
    let mut active_rivals = Vec::new();
    let mut graveyard = Vec::new();
    let mut completed = Vec::new();
    let mut industry_count = 0usize;
    let mut with_results_count = 0usize;
    let mut earliest_active: Option<NaiveDate> = None;
    let mut phase_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut stop_counts: BTreeMap<u8, (StopReasonCategory, usize)> = BTreeMap::new();

    for hit in hits {
        let phase_key = if hit.phase.trim().is_empty() {
            "N/A".to_string()
        } else {
            hit.phase.trim().to_string()
        };
        *phase_counts.entry(phase_key).or_insert(0) += 1;

        if let Some(proto) = &hit.protocol {
            if proto
                .sponsor_class
                .as_deref()
                .map(|c| c.eq_ignore_ascii_case("INDUSTRY"))
                .unwrap_or(false)
            {
                industry_count += 1;
            }
            if proto.has_results {
                with_results_count += 1;
            }
        }

        let status = hit.overall_status.trim().to_ascii_uppercase();
        match status.as_str() {
            "RECRUITING"
            | "ACTIVE_NOT_RECRUITING"
            | "NOT_YET_RECRUITING"
            | "ENROLLING_BY_INVITATION" => {
                if let Some(d) = hit.primary_completion_date {
                    earliest_active = Some(match earliest_active {
                        Some(cur) if cur <= d => cur,
                        _ => d,
                    });
                }
                active_rivals.push(hit);
            }
            "TERMINATED" | "SUSPENDED" | "WITHDRAWN" => {
                let why = hit.protocol.as_ref().and_then(|p| p.why_stopped.as_deref());
                let cat = classify_stop_reason(why);
                let order = match cat {
                    StopReasonCategory::EfficacyFutility => 0,
                    StopReasonCategory::SafetyToxicity => 1,
                    StopReasonCategory::EnrollmentOperational => 2,
                    StopReasonCategory::BusinessStrategic => 3,
                    StopReasonCategory::Other => 4,
                };
                stop_counts
                    .entry(order)
                    .and_modify(|(_, c)| *c += 1)
                    .or_insert((cat, 1));
                graveyard.push(hit);
            }
            "COMPLETED" => {
                completed.push(hit);
            }
            _ => {
                // Unknown/other historical statuses go into completed/precedents so nothing is dropped.
                completed.push(hit);
            }
        }
    }

    // Sort active rivals by earliest primary completion date first (nearest threat at top).
    active_rivals.sort_by_key(|h| h.primary_completion_date.unwrap_or(NaiveDate::MAX));

    let total_hits = active_rivals.len() + graveyard.len() + completed.len();
    let by_phase = phase_counts
        .into_iter()
        .map(|(phase, count)| PhaseCount { phase, count })
        .collect();
    let stop_reasons = stop_counts
        .into_values()
        .map(|(category, count)| StopReasonCount {
            category,
            label: category.label().to_string(),
            count,
        })
        .collect();

    let summary = LandscapeSummary {
        total_hits,
        active_count: active_rivals.len(),
        completed_count: completed.len(),
        graveyard_count: graveyard.len(),
        industry_count,
        with_results_count,
        earliest_active_completion: earliest_active,
        by_phase,
        stop_reasons,
    };

    ProgramLandscapeResponse {
        query,
        summary,
        active_rivals,
        graveyard,
        completed,
    }
}

/// Computes the best (lead) trial rigor score across an asset's tracked trials for BiotechMatrix.
/// Prefers active/completed trials over terminated or suspended studies (and always skips withdrawn).
pub fn compute_lead_trial_rigor(trials: &[ClinicalTrial]) -> Option<TrialRigorScore> {
    let pick_best = |include_stopped: bool| {
        trials
            .iter()
            .filter(|t| {
                let st = t.overall_status.trim().to_ascii_uppercase();
                if st == "WITHDRAWN" {
                    return false;
                }
                include_stopped || !matches!(st.as_str(), "TERMINATED" | "SUSPENDED")
            })
            .filter_map(|t| {
                let score = score_trial_design(t)?;
                Some((phase_tier(&t.phase), score))
            })
            .max_by(|(p_a, s_a), (p_b, s_b)| p_a.cmp(p_b).then_with(|| s_a.total.cmp(&s_b.total)))
            .map(|(_, score)| score)
    };
    pick_best(false).or_else(|| pick_best(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::{DatePrecision, TrialArmGroup, TrialProtocolDetails};
    use crate::ids::{AssetId, ClinicalTrialId};

    fn sample_trial(
        phase: &str,
        enrollment: Option<i64>,
        protocol: Option<TrialProtocolDetails>,
    ) -> ClinicalTrial {
        let now = Utc::now();
        ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: None,
            nct_id: "NCT05551234".into(),
            brief_title: "Phase 3 Randomized Study".into(),
            phase: phase.into(),
            overall_status: "RECRUITING".into(),
            conditions: vec!["MASH".into()],
            interventions: vec!["Drug X".into(), "Placebo".into()],
            enrollment,
            primary_completion_date: NaiveDate::from_ymd_opt(2027, 6, 30),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: NaiveDate::from_ymd_opt(2028, 6, 30),
            prev_status: None,
            prev_primary_completion_date: None,
            protocol,
            endpoint_hardness_override: None,
            source: "clinicaltrials_gov".into(),
            external_id: Some("NCT05551234".into()),
            last_synced_at: Some(now),
            notes: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn phase3_double_blind_placebo_hard_endpoint_scores_a() {
        let proto = TrialProtocolDetails {
            allocation: Some("RANDOMIZED".into()),
            intervention_model: Some("PARALLEL".into()),
            masking: Some("DOUBLE".into()),
            site_count: Some(45),
            countries: vec!["United States".into(), "Germany".into()],
            arm_groups: vec![
                TrialArmGroup {
                    label: "Drug X".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    ..Default::default()
                },
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Overall Survival (OS)".into(),
                time_frame: Some("Up to 36 months".into()),
                description: None,
            }],
            ..Default::default()
        };
        let trial = sample_trial("Phase 3", Some(420), Some(proto));
        let score = score_trial_design(&trial).expect("should score");
        assert_eq!(score.total, dec!(100));
        assert_eq!(score.grade, "A");
        assert_eq!(score.endpoint_hardness, EndpointHardness::HardClinical);
        assert!(score.flags.is_empty());
    }

    #[test]
    fn phase2_open_label_single_arm_biomarker_scores_low_with_flags() {
        let proto = TrialProtocolDetails {
            allocation: Some("NA".into()),
            intervention_model: Some("SINGLE_GROUP".into()),
            masking: Some("NONE".into()),
            site_count: Some(1),
            countries: vec!["United States".into()],
            arm_groups: vec![TrialArmGroup {
                label: "Drug Y".into(),
                arm_type: Some("EXPERIMENTAL".into()),
                ..Default::default()
            }],
            primary_outcomes: vec![TrialOutcome {
                measure: "Exploratory serum cytokine biomarker change".into(),
                time_frame: Some("12 weeks".into()),
                description: None,
            }],
            ..Default::default()
        };
        let trial = sample_trial("Phase 2", Some(18), Some(proto));
        let score = score_trial_design(&trial).expect("should score");
        assert_eq!(score.total, dec!(19));
        assert_eq!(score.grade, "F");
        assert!(score.flags.iter().any(|f| f.contains("Single-arm")));
        assert!(score.flags.iter().any(|f| f.contains("Open-label")));
        assert!(score.flags.iter().any(|f| f.contains("Single-center")));
    }

    #[test]
    fn endpoint_hardness_override_changes_score() {
        let proto = TrialProtocolDetails {
            allocation: Some("RANDOMIZED".into()),
            masking: Some("DOUBLE".into()),
            site_count: Some(10),
            arm_groups: vec![
                TrialArmGroup {
                    label: "Active".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    ..Default::default()
                },
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Custom composite index".into(),
                time_frame: Some("24 weeks".into()),
                description: None,
            }],
            ..Default::default()
        };
        let mut trial = sample_trial("Phase 2", Some(130), Some(proto));
        let base = score_trial_design(&trial).unwrap();
        assert_eq!(base.endpoint_hardness, EndpointHardness::Unknown);
        assert!(!base.endpoint_hardness_is_override);

        trial.endpoint_hardness_override = Some(EndpointHardness::HardClinical);
        let overridden = score_trial_design(&trial).unwrap();
        assert_eq!(overridden.endpoint_hardness, EndpointHardness::HardClinical);
        assert!(overridden.endpoint_hardness_is_override);
        assert_eq!(overridden.total, base.total + dec!(15));
    }

    #[test]
    fn first_protocol_backfill_does_not_emit_false_amendments() {
        let existing = sample_trial("Phase 2", Some(100), None);
        let fresh = ClinicalTrialSearchHit {
            nct_id: existing.nct_id.clone(),
            brief_title: existing.brief_title.clone(),
            sponsor: "BioCo".into(),
            phase: existing.phase.clone(),
            overall_status: existing.overall_status.clone(),
            conditions: existing.conditions.clone(),
            interventions: existing.interventions.clone(),
            enrollment: existing.enrollment,
            primary_completion_date: existing.primary_completion_date,
            primary_completion_precision: existing.primary_completion_precision,
            completion_date: existing.completion_date,
            protocol: Some(TrialProtocolDetails {
                primary_outcomes: vec![TrialOutcome {
                    measure: "PFS".into(),
                    ..Default::default()
                }],
                has_results: true,
                ..Default::default()
            }),
        };
        let diff = diff_trial_protocol(&existing, &fresh);
        assert!(!diff.has_changes());
        assert!(diff.amendments.is_empty());
    }

    #[test]
    fn protocol_amendment_detects_enrollment_cut_endpoint_swap_and_results() {
        let old_proto = TrialProtocolDetails {
            primary_outcomes: vec![TrialOutcome {
                measure: "Overall Survival".into(),
                ..Default::default()
            }],
            arm_groups: vec![
                TrialArmGroup {
                    label: "High Dose".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Low Dose".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    ..Default::default()
                },
            ],
            has_results: false,
            ..Default::default()
        };
        let existing = sample_trial("Phase 3", Some(400), Some(old_proto));

        let new_proto = TrialProtocolDetails {
            primary_outcomes: vec![TrialOutcome {
                measure: "Progression-Free Survival".into(),
                ..Default::default()
            }],
            arm_groups: vec![
                TrialArmGroup {
                    label: "High Dose".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    ..Default::default()
                },
            ],
            has_results: true,
            ..Default::default()
        };
        let fresh = ClinicalTrialSearchHit {
            nct_id: existing.nct_id.clone(),
            brief_title: existing.brief_title.clone(),
            sponsor: "BioCo".into(),
            phase: existing.phase.clone(),
            overall_status: existing.overall_status.clone(),
            conditions: existing.conditions.clone(),
            interventions: existing.interventions.clone(),
            enrollment: Some(280), // -30% cut
            primary_completion_date: existing.primary_completion_date,
            primary_completion_precision: existing.primary_completion_precision,
            completion_date: existing.completion_date,
            protocol: Some(new_proto),
        };

        let (_, diff, rev) = apply_trial_hit(&existing, &fresh, Utc::now());
        assert!(diff.has_changes());
        assert!(
            diff.amendments
                .iter()
                .any(|a| a.kind == TrialAmendmentKind::EnrollmentChanged
                    && a.severity == TrialAmendmentSeverity::Critical)
        );
        assert!(
            diff.amendments
                .iter()
                .any(|a| a.kind == TrialAmendmentKind::PrimaryEndpointChanged
                    && a.severity == TrialAmendmentSeverity::Critical)
        );
        assert!(
            diff.amendments
                .iter()
                .any(|a| a.kind == TrialAmendmentKind::ArmsChanged)
        );
        assert!(
            diff.amendments
                .iter()
                .any(|a| a.kind == TrialAmendmentKind::ResultsPosted)
        );
        let revision = rev.expect("should produce TrialRevision");
        assert_eq!(revision.amendments.len(), 4);
    }

    #[test]
    fn landscape_summary_categorizes_rivals_and_graveyard_stop_reasons() {
        let hit_active = ClinicalTrialSearchHit {
            nct_id: "NCT00000001".into(),
            brief_title: "Active Rival".into(),
            sponsor: "BigPharma".into(),
            phase: "Phase 3".into(),
            overall_status: "RECRUITING".into(),
            conditions: vec!["MASH".into()],
            interventions: vec!["Rival".into()],
            enrollment: Some(500),
            primary_completion_date: NaiveDate::from_ymd_opt(2027, 3, 31),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: None,
            protocol: Some(TrialProtocolDetails {
                sponsor_class: Some("INDUSTRY".into()),
                ..Default::default()
            }),
        };
        let hit_futility = ClinicalTrialSearchHit {
            nct_id: "NCT00000002".into(),
            brief_title: "Failed Rival".into(),
            sponsor: "OldBio".into(),
            phase: "Phase 2".into(),
            overall_status: "TERMINATED".into(),
            conditions: vec!["MASH".into()],
            interventions: vec!["OldDrug".into()],
            enrollment: Some(150),
            primary_completion_date: NaiveDate::from_ymd_opt(2024, 6, 30),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: None,
            protocol: Some(TrialProtocolDetails {
                sponsor_class: Some("INDUSTRY".into()),
                why_stopped: Some("Terminated for futility at interim analysis".into()),
                has_results: true,
                ..Default::default()
            }),
        };
        let hit_safety = ClinicalTrialSearchHit {
            nct_id: "NCT00000003".into(),
            brief_title: "Toxic Rival".into(),
            sponsor: "ToxBio".into(),
            phase: "Phase 2".into(),
            overall_status: "SUSPENDED".into(),
            conditions: vec!["MASH".into()],
            interventions: vec!["ToxDrug".into()],
            enrollment: Some(80),
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            protocol: Some(TrialProtocolDetails {
                why_stopped: Some("FDA clinical hold due to hepatotoxicity".into()),
                ..Default::default()
            }),
        };

        let resp = summarize_landscape(
            LandscapeQuery {
                condition: "MASH".into(),
                ..Default::default()
            },
            vec![hit_active, hit_futility, hit_safety],
        );
        assert_eq!(resp.summary.total_hits, 3);
        assert_eq!(resp.summary.active_count, 1);
        assert_eq!(resp.summary.graveyard_count, 2);
        assert_eq!(resp.summary.industry_count, 2);
        assert_eq!(resp.summary.with_results_count, 1);
        assert_eq!(
            resp.summary.earliest_active_completion,
            NaiveDate::from_ymd_opt(2027, 3, 31)
        );
        assert!(
            resp.summary
                .stop_reasons
                .iter()
                .any(|s| s.category == StopReasonCategory::EfficacyFutility && s.count == 1)
        );
        assert!(
            resp.summary
                .stop_reasons
                .iter()
                .any(|s| s.category == StopReasonCategory::SafetyToxicity && s.count == 1)
        );
    }

    #[test]
    fn endpoint_hardness_uses_word_boundaries_and_avoids_substring_false_positives() {
        let qtc = vec![TrialOutcome {
            measure: "Change from baseline in QTcF corrected interval".into(),
            ..Default::default()
        }];
        assert_eq!(
            classify_endpoint_hardness(&qtc, "Phase 1"),
            EndpointHardness::SafetyPk
        );
        assert_eq!(
            classify_endpoint_hardness(&qtc, "Phase 2"),
            EndpointHardness::Unknown
        );

        let pharma = vec![TrialOutcome {
            measure: "Pharmaceutical acceptability questionnaire".into(),
            ..Default::default()
        }];
        assert_eq!(
            classify_endpoint_hardness(&pharma, "Phase 2"),
            EndpointHardness::Unknown
        );

        let rt_pcr = vec![TrialOutcome {
            measure: "Viral RNA positivity by RT-PCR assay".into(),
            ..Default::default()
        }];
        assert_eq!(
            classify_endpoint_hardness(&rt_pcr, "Phase 2"),
            EndpointHardness::ExploratoryBiomarker
        );

        let pcr_oncology = vec![TrialOutcome {
            measure: "Rate of pCR at surgery".into(),
            ..Default::default()
        }];
        assert_eq!(
            classify_endpoint_hardness(&pcr_oncology, "Phase 3"),
            EndpointHardness::ValidatedSurrogate
        );

        let pet_imaging = vec![TrialOutcome {
            measure: "Change in amyloid plaque burden via (PET) scan".into(),
            ..Default::default()
        }];
        assert_eq!(
            classify_endpoint_hardness(&pet_imaging, "Phase 2"),
            EndpointHardness::ExploratoryBiomarker
        );

        let teaes = vec![TrialOutcome {
            measure: "Incidence of TEAEs and DLTs".into(),
            ..Default::default()
        }];
        assert_eq!(
            classify_endpoint_hardness(&teaes, "Phase 1"),
            EndpointHardness::SafetyPk
        );
    }

    #[test]
    fn stop_reason_handles_negated_safety_and_word_boundaries() {
        assert_eq!(
            classify_stop_reason(Some("Terminated for futility; no safety concerns")),
            StopReasonCategory::EfficacyFutility
        );
        assert_eq!(
            classify_stop_reason(Some("Business decision; not related to safety or efficacy")),
            StopReasonCategory::BusinessStrategic
        );
        assert_eq!(
            classify_stop_reason(Some(
                "Strategic portfolio decision regarding composite endpoint"
            )),
            StopReasonCategory::BusinessStrategic
        );
        assert_eq!(
            classify_stop_reason(Some("Slow enrollment at clinical sites")),
            StopReasonCategory::EnrollmentOperational
        );
    }

    #[test]
    fn apply_trial_hit_without_protocol_does_not_synthesize_stub_protocol() {
        let existing = sample_trial("Phase 2", Some(100), None);
        let hit = ClinicalTrialSearchHit {
            nct_id: existing.nct_id.clone(),
            brief_title: existing.brief_title.clone(),
            sponsor: "BioCo".into(),
            phase: existing.phase.clone(),
            overall_status: existing.overall_status.clone(),
            conditions: existing.conditions.clone(),
            interventions: existing.interventions.clone(),
            enrollment: existing.enrollment,
            primary_completion_date: existing.primary_completion_date,
            primary_completion_precision: existing.primary_completion_precision,
            completion_date: existing.completion_date,
            protocol: None,
        };
        let (next, diff, rev) = apply_trial_hit(&existing, &hit, Utc::now());
        assert!(next.protocol.is_none());
        assert!(score_trial_design(&next).is_none());
        assert!(!diff.has_changes());
        assert!(rev.is_none());
    }

    #[test]
    fn results_posted_is_not_a_red_flag_and_lead_rigor_prefers_active_trials() {
        let strong_proto = TrialProtocolDetails {
            allocation: Some("RANDOMIZED".into()),
            intervention_model: Some("PARALLEL".into()),
            masking: Some("DOUBLE".into()),
            site_count: Some(25),
            countries: vec!["United States".into()],
            has_results: true,
            arm_groups: vec![
                TrialArmGroup {
                    label: "Drug".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    ..Default::default()
                },
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Overall Survival".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut terminated_p3 = sample_trial("Phase 3", Some(400), Some(strong_proto.clone()));
        terminated_p3.overall_status = "TERMINATED".into();

        let active_score_check = sample_trial("Phase 3", Some(400), Some(strong_proto));
        let score = score_trial_design(&active_score_check).unwrap();
        assert!(
            !score.flags.iter().any(|f| f.contains("Results posted")),
            "results posted should not be a red flag: {:?}",
            score.flags
        );
        assert!(
            score
                .dimensions
                .iter()
                .any(|d| d.key == "site_breadth" && d.detail == "25 sites in 1 country")
        );

        let active_p2_proto = TrialProtocolDetails {
            allocation: Some("RANDOMIZED".into()),
            masking: Some("DOUBLE".into()),
            site_count: Some(10),
            arm_groups: vec![
                TrialArmGroup {
                    label: "Drug".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    ..Default::default()
                },
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Progression-Free Survival".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let active_p2 = sample_trial("Phase 2", Some(120), Some(active_p2_proto));
        let active_p2_score = score_trial_design(&active_p2).unwrap();

        // Active Phase 2 should win over a TERMINATED Phase 3 trial.
        let lead = compute_lead_trial_rigor(&[terminated_p3.clone(), active_p2]).unwrap();
        assert_eq!(lead.total, active_p2_score.total);

        // Falls back to TERMINATED if no active/completed trials exist.
        let fallback = compute_lead_trial_rigor(&[terminated_p3]).unwrap();
        assert_eq!(fallback.grade, "A");
    }

    #[test]
    fn diff_trial_protocol_detects_phase_8b_amendment_kinds() {
        let old_proto = TrialProtocolDetails {
            site_count: Some(40),
            countries: vec![
                "United States".into(),
                "Germany".into(),
                "France".into(),
                "Spain".into(),
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Progression-Free Survival".into(),
                time_frame: Some("12 months".into()),
                description: None,
            }],
            secondary_outcomes: vec![TrialOutcome {
                measure: "Overall Survival".into(),
                time_frame: Some("24 months".into()),
                description: None,
            }],
            eligibility_criteria: Some(
                "Inclusion Criteria:\n- ECOG 0-1\n- PD-L1 >= 50%\n- 1 prior line".into(),
            ),
            ..Default::default()
        };
        let existing = sample_trial("Phase 3", Some(300), Some(old_proto));

        let new_proto = TrialProtocolDetails {
            site_count: Some(22), // -45% -> Critical SiteFootprintShrunk
            countries: vec!["United States".into(), "Germany".into()],
            primary_outcomes: vec![TrialOutcome {
                measure: "Progression-Free Survival".into(),
                time_frame: Some("18 months".into()), // OutcomeTimeframeChanged
                description: None,
            }],
            secondary_outcomes: vec![TrialOutcome {
                measure: "Objective Response Rate".into(),
                time_frame: Some("12 months".into()),
                description: None,
            }],
            eligibility_criteria: Some(
                "Inclusion Criteria:\n- ECOG 0-2\n- All-comers\n- 1 to 3 prior lines of systemic therapy".into(),
            ),
            ..Default::default()
        };
        let fresh = ClinicalTrialSearchHit {
            nct_id: existing.nct_id.clone(),
            brief_title: existing.brief_title.clone(),
            sponsor: "Sponsor".into(),
            phase: "Phase 3".into(),
            overall_status: existing.overall_status.clone(),
            conditions: existing.conditions.clone(),
            interventions: existing.interventions.clone(),
            enrollment: Some(300),
            primary_completion_date: existing.primary_completion_date,
            primary_completion_precision: None,
            completion_date: existing.completion_date,
            protocol: Some(new_proto),
        };

        let diff = diff_trial_protocol(&existing, &fresh);
        let kinds: Vec<TrialAmendmentKind> = diff.amendments.iter().map(|a| a.kind).collect();
        assert!(kinds.contains(&TrialAmendmentKind::OutcomeTimeframeChanged));
        assert!(kinds.contains(&TrialAmendmentKind::SecondaryOutcomeChanged));
        assert!(kinds.contains(&TrialAmendmentKind::EligibilityChanged));
        assert!(kinds.contains(&TrialAmendmentKind::SiteFootprintShrunk));
    }
}
