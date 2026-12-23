//! Pure clinical trial design rigor scoring, protocol amendment diffing,
//! and competitive landscape / graveyard analysis (zero I/O, exact `Decimal`).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::domain::research::{
    ClinicalTrial, ClinicalTrialSearchHit, EndpointHardness, LandscapeQuery, LandscapeSummary,
    PhaseCount, ProgramLandscapeResponse, StopReasonCategory, StopReasonCount, TrialAmendment,
    TrialAmendmentKind, TrialAmendmentSeverity, TrialDiff, TrialOutcome, TrialRevision,
    TrialRigorDimension, TrialRigorScore,
};
use crate::engine::math::contains_word;
use crate::ids::TrialRevisionId;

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

    use EndpointHardness::*;
    #[rustfmt::skip]
    const RULES: &[(&[&str], &[&str], EndpointHardness)] = &[
        (&["overall survival", "all-cause mortality", "cardiovascular death", "major adverse cardiovascular", "hospitalization", "clinical remission", "complete remission", "disease-free survival", "event-free survival", "relapse-free survival", "metastasis-free survival", "disability progression", "clinical cure", "exacerbation rate", "annualized relapse rate", "seizure frequency", "pain score", "six-minute walk", "6-minute walk"], &["mace", "nyha", "6mwd", "edss", "cdr-sb", "adas-cog", "updrs", "alsfrs"], HardClinical),
        (&["progression-free survival", "progression free survival", "objective response rate", "overall response rate", "complete response", "pathological complete response", "pathologic complete response", "ldl cholesterol", "systolic blood pressure", "pasi 75", "pasi 90", "mayo score", "nash resolution", "mash resolution", "fibrosis improvement", "body weight", "weight loss", "viral load", "sustained virologic", "minimal residual disease", "proteinuria"], &["orr", "pfs", "hba1c", "ldl-c", "fev1", "fvc", "acr20", "acr50", "pasi75", "pasi90", "easi-75", "easi75", "iga", "svr12", "mrd", "egfr"], ValidatedSurrogate),
        (&["adverse event", "dose-limiting toxicit", "dose limiting toxicit", "maximum tolerated dose", "recommended phase 2 dose", "safety", "tolerability", "pharmacokinetic", "half-life"], &["dlt", "dlts", "mtd", "rp2d", "cmax", "auc", "t1/2", "teae", "teaes", "sae", "saes"], SafetyPk),
        (&["biomarker", "pharmacodynamic", "target engagement", "cytokine", "expression", "methylation", "immunogenicity", "antibody titer", "exploratory", "imaging"], &["pet", "mri", "rt-pcr", "qpcr", "pcr"], ExploratoryBiomarker),
    ];

    for (phrases, words, hardness) in RULES {
        if crate::engine::math::has_any(&combined, phrases)
            || words.iter().any(|w| contains_word(&combined, w))
            || (*hardness == ValidatedSurrogate && contains_word(&combined_raw, "pCR"))
        {
            return *hardness;
        }
    }

    if is_phase1_only(phase) {
        SafetyPk
    } else {
        Unknown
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

    let mut push_dim =
        |key: &str, label: &str, score: Decimal, max_score: Decimal, detail: String| {
            dimensions.push(TrialRigorDimension {
                key: key.into(),
                label: label.into(),
                score,
                max_score,
                detail,
            });
        };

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
    push_dim(
        "randomization_control",
        "Randomization & Control",
        rand_score,
        dec!(25),
        rand_detail,
    );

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
    push_dim(
        "masking",
        "Masking / Blinding",
        mask_score,
        dec!(20),
        mask_detail,
    );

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
    push_dim(
        "endpoint_hardness",
        "Primary Endpoint",
        ep_score,
        dec!(25),
        ep_detail,
    );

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
    push_dim(
        "sample_size",
        "Sample Size",
        enroll_score,
        dec!(20),
        enroll_detail,
    );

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
    push_dim(
        "site_breadth",
        "Multi-Center Breadth",
        site_score,
        dec!(10),
        site_detail,
    );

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
    let mut push_amend = |kind,
                          field: &str,
                          old_value: Option<String>,
                          new_value: Option<String>,
                          severity,
                          summary: String| {
        amendments.push(TrialAmendment {
            kind,
            field: field.into(),
            old_value,
            new_value,
            severity,
            summary,
        });
    };

    if status_changed {
        let new_upper = new_status_trim.to_ascii_uppercase();
        let severity = if matches!(new_upper.as_str(), "TERMINATED" | "SUSPENDED" | "WITHDRAWN") {
            TrialAmendmentSeverity::Critical
        } else {
            TrialAmendmentSeverity::Warning
        };
        push_amend(
            TrialAmendmentKind::StatusChanged,
            "overall_status",
            Some(old_status_trim.to_string()),
            Some(new_status_trim.to_string()),
            severity,
            format!("Status: {old_status_trim} -> {new_status_trim}"),
        );
    }

    if primary_completion_changed {
        let old_str = existing.primary_completion_date.map(|d| d.to_string());
        let new_str = fresh.primary_completion_date.map(|d| d.to_string());
        let summary = format!(
            "Primary completion: {} -> {}",
            old_str.as_deref().unwrap_or("none"),
            new_str.as_deref().unwrap_or("none")
        );
        push_amend(
            TrialAmendmentKind::PrimaryCompletionChanged,
            "primary_completion_date",
            old_str,
            new_str,
            TrialAmendmentSeverity::Warning,
            summary,
        );
    }

    // Enrollment shift detection (>= 15% change, or >= 10 patients when N < 60)
    if let (Some(old_n), Some(new_n)) = (existing.enrollment, fresh.enrollment)
        && old_n > 0
        && new_n != old_n
    {
        let delta = i128::from(new_n) - i128::from(old_n);
        let abs_delta = delta.abs();
        let pct_x100 = (abs_delta * 100) / i128::from(old_n);
        if pct_x100 >= 15 || (old_n < 60 && abs_delta >= 10) {
            let signed_pct = (delta * 100) / i128::from(old_n);
            let severity = if delta < 0 && pct_x100 >= 15 {
                TrialAmendmentSeverity::Critical
            } else {
                TrialAmendmentSeverity::Warning
            };
            push_amend(
                TrialAmendmentKind::EnrollmentChanged,
                "enrollment",
                Some(old_n.to_string()),
                Some(new_n.to_string()),
                severity,
                format!(
                    "Enrollment: {old_n} -> {new_n} ({}{signed_pct}%)",
                    if delta > 0 { "+" } else { "" }
                ),
            );
        }
    }

    // Deep protocol mutations only run when the existing row already had a protocol snapshot
    // so first-time backfill from legacy rows never spams phantom amendment alerts.
    if let (Some(old_proto), Some(new_proto)) = (&existing.protocol, &fresh.protocol) {
        let tier = phase_tier(&existing.phase);
        let join_measures = |outcomes: &[TrialOutcome]| {
            outcomes
                .iter()
                .map(|o| o.measure.trim())
                .collect::<Vec<_>>()
                .join("; ")
        };
        let join_tfs = |outcomes: &[TrialOutcome]| {
            outcomes
                .iter()
                .filter_map(|o| o.time_frame.as_deref().map(str::trim))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("; ")
        };

        // Primary outcomes changed (measures) vs timeframe-only shift
        let old_primary = normalize_outcome_measures(&old_proto.primary_outcomes);
        let new_primary = normalize_outcome_measures(&new_proto.primary_outcomes);
        if !old_primary.is_empty() && !new_primary.is_empty() && old_primary != new_primary {
            let severity = if tier >= 2 {
                TrialAmendmentSeverity::Critical
            } else {
                TrialAmendmentSeverity::Warning
            };
            push_amend(
                TrialAmendmentKind::PrimaryEndpointChanged,
                "primary_outcomes",
                Some(join_measures(&old_proto.primary_outcomes)),
                Some(join_measures(&new_proto.primary_outcomes)),
                severity,
                format!(
                    "Primary endpoint(s) amended ({} -> {} measures)",
                    old_proto.primary_outcomes.len(),
                    new_proto.primary_outcomes.len()
                ),
            );
        } else {
            let old_primary_tf = normalize_outcome_timeframes(&old_proto.primary_outcomes);
            let new_primary_tf = normalize_outcome_timeframes(&new_proto.primary_outcomes);
            if !old_primary_tf.is_empty()
                && !new_primary_tf.is_empty()
                && old_primary_tf != new_primary_tf
            {
                let (old_tf, new_tf) = (
                    join_tfs(&old_proto.primary_outcomes),
                    join_tfs(&new_proto.primary_outcomes),
                );
                let summary = format!("Primary outcome timeframe amended: {old_tf} -> {new_tf}");
                let severity = if tier >= 2 {
                    TrialAmendmentSeverity::Critical
                } else {
                    TrialAmendmentSeverity::Warning
                };
                push_amend(
                    TrialAmendmentKind::OutcomeTimeframeChanged,
                    "primary_outcomes.time_frame",
                    Some(old_tf),
                    Some(new_tf),
                    severity,
                    summary,
                );
            }
        }

        // Secondary outcomes changed (measure or timeframe)
        let old_secondary = normalize_outcome_signatures(&old_proto.secondary_outcomes);
        let new_secondary = normalize_outcome_signatures(&new_proto.secondary_outcomes);
        if !old_secondary.is_empty() && !new_secondary.is_empty() && old_secondary != new_secondary
        {
            let (ol, nl) = (
                old_proto.secondary_outcomes.len(),
                new_proto.secondary_outcomes.len(),
            );
            push_amend(
                TrialAmendmentKind::SecondaryOutcomeChanged,
                "secondary_outcomes",
                Some(format!("{ol} outcomes")),
                Some(format!("{nl} outcomes")),
                if tier >= 3 {
                    TrialAmendmentSeverity::Warning
                } else {
                    TrialAmendmentSeverity::Info
                },
                format!("Secondary outcomes amended ({ol} -> {nl} measures)"),
            );
        }

        // Eligibility criteria text changed materially
        if let (Some(oe), Some(ne)) = (
            normalize_opt_str(old_proto.eligibility_criteria.as_deref()),
            normalize_opt_str(new_proto.eligibility_criteria.as_deref()),
        ) && oe != ne
        {
            let delta_pct = (oe.len().abs_diff(ne.len()) * 100) / oe.len().max(1);
            let severity = if tier >= 2 && delta_pct >= 15 {
                TrialAmendmentSeverity::Critical
            } else {
                TrialAmendmentSeverity::Warning
            };
            push_amend(
                TrialAmendmentKind::EligibilityChanged,
                "eligibility_criteria",
                Some(format!("{} chars", oe.len())),
                Some(format!("{} chars", ne.len())),
                severity,
                format!(
                    "Eligibility criteria amended ({} -> {} chars)",
                    oe.len(),
                    ne.len()
                ),
            );
        }

        // Site or country footprint shrunk >= 25%
        let site_shrink = match (old_proto.site_count, new_proto.site_count) {
            (Some(old_s), Some(new_s)) if old_s >= 4 && new_s < old_s => {
                let drop_pct = ((old_s - new_s) * 100) / old_s;
                (drop_pct >= 25).then_some((old_s, new_s, drop_pct, "sites", "site_count"))
            }
            _ => None,
        };
        let country_shrink = if site_shrink.is_none()
            && old_proto.countries.len() >= 4
            && new_proto.countries.len() < old_proto.countries.len()
        {
            let (old_c, new_c) = (
                old_proto.countries.len() as i64,
                new_proto.countries.len() as i64,
            );
            let drop_pct = ((old_c - new_c) * 100) / old_c;
            (drop_pct >= 25).then_some((old_c, new_c, drop_pct, "countries", "countries"))
        } else {
            None
        };
        if let Some((old_cnt, new_cnt, drop_pct, unit, field)) = site_shrink.or(country_shrink) {
            push_amend(
                TrialAmendmentKind::SiteFootprintShrunk,
                field,
                Some(old_cnt.to_string()),
                Some(new_cnt.to_string()),
                if drop_pct >= 40 {
                    TrialAmendmentSeverity::Critical
                } else {
                    TrialAmendmentSeverity::Warning
                },
                format!("Trial footprint shrunk: {old_cnt} -> {new_cnt} {unit} (-{drop_pct}%)"),
            );
        }

        // Arm groups changed (count or normalized labels)
        let old_arms = normalize_arm_signatures(&old_proto.arm_groups);
        let new_arms = normalize_arm_signatures(&new_proto.arm_groups);
        if !old_arms.is_empty() && !new_arms.is_empty() && old_arms != new_arms {
            let (ol, nl) = (old_proto.arm_groups.len(), new_proto.arm_groups.len());
            push_amend(
                TrialAmendmentKind::ArmsChanged,
                "arm_groups",
                Some(format!("{ol} arms")),
                Some(format!("{nl} arms")),
                TrialAmendmentSeverity::Warning,
                format!("Study arms amended ({ol} -> {nl} arms)"),
            );
        }

        // ClinicalTrials.gov results posted
        if !old_proto.has_results && new_proto.has_results {
            push_amend(
                TrialAmendmentKind::ResultsPosted,
                "has_results",
                Some("false".into()),
                Some("true".into()),
                TrialAmendmentSeverity::Warning,
                "Results posted on ClinicalTrials.gov".into(),
            );
        }

        // whyStopped added or changed
        let old_why = normalize_opt_str(old_proto.why_stopped.as_deref());
        let new_why = normalize_opt_str(new_proto.why_stopped.as_deref());
        if new_why.is_some() && old_why != new_why {
            push_amend(
                TrialAmendmentKind::WhyStoppedAdded,
                "why_stopped",
                old_proto.why_stopped.clone(),
                new_proto.why_stopped.clone(),
                TrialAmendmentSeverity::Critical,
                format!(
                    "Stop reason: {}",
                    new_proto.why_stopped.as_deref().unwrap_or("")
                ),
            );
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

    #[rustfmt::skip]
    const NEGATED: &[&str] = &[
        "not related to safety or efficacy", "not due to safety or efficacy",
        "unrelated to safety or efficacy", "no safety or efficacy",
        "not related to efficacy or safety", "not due to efficacy or safety",
        "unrelated to efficacy or safety", "no efficacy or safety",
        "not related to safety", "unrelated to safety", "not due to safety", "not for safety",
        "not safety-related", "not safety related", "not a safety", "non-safety",
        "without safety", "no safety", "no toxicity",
        "not related to efficacy", "unrelated to efficacy", "not due to efficacy", "not for efficacy",
    ];
    let mut cleaned = lower;
    for negated in NEGATED {
        cleaned = cleaned.replace(negated, " ");
    }

    #[rustfmt::skip]
    const RULES: &[(&[&str], &[&str], StopReasonCategory)] = &[
        (&["safety", "toxicit", "adverse", "clinical hold", "fda hold", "dsmb", "dsmc",
           "hepatotox", "cardiotox", "mortality", "death", "side effect", "tolerab",
           "benefit-risk", "risk-benefit"], &[], StopReasonCategory::SafetyToxicity),
        (&["futility", "lack of efficacy", "efficacy", "primary endpoint", "did not meet",
           "failed to meet", "no clinical benefit", "interim analysis", "insufficient activity",
           "not effective"], &[], StopReasonCategory::EfficacyFutility),
        (&["enrollment", "accrual", "recruitment", "slow", "covid", "pandemic", "feasibility",
           "investigator", "supply", "manufacturing"], &["site", "sites"],
           StopReasonCategory::EnrollmentOperational),
        (&["business", "strategic", "funding", "financial", "sponsor decision", "priorit",
           "pipeline", "commercial", "portfolio", "terminated by sponsor", "administrative"],
           &[], StopReasonCategory::BusinessStrategic),
    ];
    for &(phrases, words, cat) in RULES {
        if crate::engine::math::has_any(&cleaned, phrases)
            || words.iter().any(|w| contains_word(&cleaned, w))
        {
            return cat;
        }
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

const CORPORATE_LEGAL_SUFFIXES: &[&str] = &[
    "incorporated",
    "inc",
    "corporation",
    "corp",
    "limited",
    "ltd",
    "llc",
    "plc",
    "nv",
    "bv",
    "sa",
    "ag",
    "se",
    "lp",
    "co",
    "company",
    "holdings",
    "holding",
];

const GENERIC_SPONSOR_WORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "bio",
    "biotech",
    "biotechnology",
    "biopharma",
    "biopharmaceutical",
    "biopharmaceuticals",
    "bioscience",
    "biosciences",
    "pharma",
    "pharmaceutical",
    "pharmaceuticals",
    "therapeutics",
    "therapeutic",
    "medicine",
    "medicines",
    "medical",
    "science",
    "sciences",
    "health",
    "healthcare",
    "oncology",
    "group",
    "international",
    "global",
    "labs",
    "laboratories",
];

fn normalize_word_tokens(raw: &str) -> Vec<String> {
    raw.split(|c: char| !c.is_ascii_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Strips trailing corporate entity suffixes (e.g. `, Inc.`, `Corp.`, `Ltd.`, `N.V.`) so
/// ClinicalTrials.gov `query.spons` matches sponsor records reliably.
pub fn clean_sponsor_query(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut words: Vec<&str> = trimmed
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, ',' | ';' | ':')))
        .filter(|w| !w.is_empty())
        .collect();

    while words.len() > 1 {
        let last_norm: String = words
            .last()
            .unwrap()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if CORPORATE_LEGAL_SUFFIXES.contains(&last_norm.as_str()) {
            words.pop();
        } else {
            break;
        }
    }

    let cleaned = words.join(" ");
    if cleaned.is_empty() {
        trimmed.to_string()
    } else {
        cleaned
    }
}

/// Returns true when a ClinicalTrials.gov hit is an active Phase 1–3 interventional study.
pub fn is_active_phase1_to_3_trial(hit: &ClinicalTrialSearchHit) -> bool {
    let status = hit.overall_status.trim().to_ascii_uppercase();
    let is_active = matches!(
        status.as_str(),
        "RECRUITING" | "ACTIVE_NOT_RECRUITING" | "NOT_YET_RECRUITING" | "ENROLLING_BY_INVITATION"
    );
    is_active && matches!(phase_tier(&hit.phase), 1..=3)
}

/// Guards against unrelated collaborator hits when searching ClinicalTrials.gov by sponsor name.
pub fn sponsor_matches_query(hit_sponsor: &str, cleaned_query: &str) -> bool {
    let sponsor_clean = clean_sponsor_query(hit_sponsor);
    let query_clean = clean_sponsor_query(cleaned_query);
    if sponsor_clean.is_empty() || query_clean.is_empty() {
        return true;
    }

    let s_lower = sponsor_clean.to_ascii_lowercase();
    let q_lower = query_clean.to_ascii_lowercase();
    if s_lower.contains(&q_lower) || q_lower.contains(&s_lower) {
        return true;
    }

    let sponsor_tokens: HashSet<String> =
        normalize_word_tokens(&sponsor_clean).into_iter().collect();
    let query_tokens = normalize_word_tokens(&query_clean);
    if query_tokens.is_empty() {
        return true;
    }

    let distinctive: Vec<&String> = query_tokens
        .iter()
        .filter(|t| t.len() >= 3 && !GENERIC_SPONSOR_WORDS.contains(&t.as_str()))
        .collect();
    if !distinctive.is_empty() {
        distinctive.iter().any(|t| sponsor_tokens.contains(*t))
    } else {
        query_tokens.iter().all(|t| sponsor_tokens.contains(t))
    }
}

/// Filters, deduplicates, and prioritizes discovered active Phase 1–3 trials for a sponsor.
pub fn select_discovered_active_trials(
    hits: Vec<ClinicalTrialSearchHit>,
    cleaned_query: &str,
    max_trials: usize,
) -> Vec<ClinicalTrialSearchHit> {
    let mut seen = HashSet::new();
    let mut selected: Vec<ClinicalTrialSearchHit> = hits
        .into_iter()
        .filter(|h| {
            is_active_phase1_to_3_trial(h) && sponsor_matches_query(&h.sponsor, cleaned_query)
        })
        .filter(|h| seen.insert(h.nct_id.to_ascii_uppercase()))
        .collect();

    selected.sort_by(|a, b| {
        phase_tier(&b.phase)
            .cmp(&phase_tier(&a.phase))
            .then_with(
                || match (a.primary_completion_date, b.primary_completion_date) {
                    (Some(da), Some(db)) => da.cmp(&db),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                },
            )
            .then_with(|| a.nct_id.cmp(&b.nct_id))
    });
    selected.truncate(max_trials);
    selected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::{DatePrecision, TrialProtocolDetails};
    use crate::engine::test_fixtures::{arm, outcome, proto_randomized, trial, trial_hit, ymd};
    use crate::ids::AssetId;

    fn sample_trial(
        phase: &str,
        enrollment: Option<i64>,
        protocol: Option<TrialProtocolDetails>,
    ) -> ClinicalTrial {
        ClinicalTrial {
            brief_title: "Phase 3 Randomized Study".into(),
            conditions: vec!["MASH".into()],
            interventions: vec!["Drug X".into(), "Placebo".into()],
            enrollment,
            primary_completion_date: Some(ymd(2027, 6, 30)),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: Some(ymd(2028, 6, 30)),
            protocol,
            ..trial(AssetId::new(), "NCT05551234", phase, "RECRUITING")
        }
    }

    fn hit_from(existing: &ClinicalTrial) -> ClinicalTrialSearchHit {
        ClinicalTrialSearchHit {
            brief_title: existing.brief_title.clone(),
            sponsor: "BioCo".into(),
            conditions: existing.conditions.clone(),
            interventions: existing.interventions.clone(),
            enrollment: existing.enrollment,
            primary_completion_date: existing.primary_completion_date,
            primary_completion_precision: existing.primary_completion_precision,
            completion_date: existing.completion_date,
            ..trial_hit(&existing.nct_id, &existing.phase, &existing.overall_status)
        }
    }

    #[test]
    fn phase3_double_blind_placebo_hard_endpoint_scores_a() {
        let proto = TrialProtocolDetails {
            site_count: Some(45),
            countries: vec!["United States".into(), "Germany".into()],
            primary_outcomes: vec![outcome("Overall Survival (OS)", "Up to 36 months")],
            ..proto_randomized(
                "Overall Survival (OS)",
                vec![
                    arm("Drug X", "EXPERIMENTAL"),
                    arm("Placebo", "PLACEBO_COMPARATOR"),
                ],
            )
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
            arm_groups: vec![arm("Drug Y", "EXPERIMENTAL")],
            primary_outcomes: vec![outcome(
                "Exploratory serum cytokine biomarker change",
                "12 weeks",
            )],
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
            intervention_model: None,
            site_count: Some(10),
            ..proto_randomized(
                "Custom composite index",
                vec![
                    arm("Active", "EXPERIMENTAL"),
                    arm("Placebo", "PLACEBO_COMPARATOR"),
                ],
            )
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
            protocol: Some(TrialProtocolDetails {
                primary_outcomes: vec![outcome("PFS", "")],
                has_results: true,
                ..Default::default()
            }),
            ..hit_from(&existing)
        };
        let diff = diff_trial_protocol(&existing, &fresh);
        assert!(!diff.has_changes());
        assert!(diff.amendments.is_empty());
    }

    #[test]
    fn protocol_amendment_detects_enrollment_cut_endpoint_swap_and_results() {
        let old_proto = TrialProtocolDetails {
            primary_outcomes: vec![outcome("Overall Survival", "")],
            arm_groups: vec![
                arm("High Dose", "EXPERIMENTAL"),
                arm("Low Dose", "EXPERIMENTAL"),
                arm("Placebo", "PLACEBO_COMPARATOR"),
            ],
            ..Default::default()
        };
        let existing = sample_trial("Phase 3", Some(400), Some(old_proto));
        let new_proto = TrialProtocolDetails {
            primary_outcomes: vec![outcome("Progression-Free Survival", "")],
            arm_groups: vec![
                arm("High Dose", "EXPERIMENTAL"),
                arm("Placebo", "PLACEBO_COMPARATOR"),
            ],
            has_results: true,
            ..Default::default()
        };
        let fresh = ClinicalTrialSearchHit {
            enrollment: Some(280), // -30% cut
            protocol: Some(new_proto),
            ..hit_from(&existing)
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
        let make_hit = |nct, title: &str, sponsor: &str, phase, status, enrollment, pcd, proto| {
            ClinicalTrialSearchHit {
                brief_title: title.into(),
                sponsor: sponsor.into(),
                conditions: vec!["MASH".into()],
                enrollment: Some(enrollment),
                primary_completion_date: pcd,
                primary_completion_precision: pcd.map(|_| DatePrecision::Month),
                protocol: Some(proto),
                ..trial_hit(nct, phase, status)
            }
        };
        let hits = vec![
            make_hit(
                "NCT00000001",
                "Active Rival",
                "BigPharma",
                "Phase 3",
                "RECRUITING",
                500,
                Some(ymd(2027, 3, 31)),
                TrialProtocolDetails {
                    sponsor_class: Some("INDUSTRY".into()),
                    ..Default::default()
                },
            ),
            make_hit(
                "NCT00000002",
                "Failed Rival",
                "OldBio",
                "Phase 2",
                "TERMINATED",
                150,
                Some(ymd(2024, 6, 30)),
                TrialProtocolDetails {
                    sponsor_class: Some("INDUSTRY".into()),
                    why_stopped: Some("Terminated for futility at interim analysis".into()),
                    has_results: true,
                    ..Default::default()
                },
            ),
            make_hit(
                "NCT00000003",
                "Toxic Rival",
                "ToxBio",
                "Phase 2",
                "SUSPENDED",
                80,
                None,
                TrialProtocolDetails {
                    why_stopped: Some("FDA clinical hold due to hepatotoxicity".into()),
                    ..Default::default()
                },
            ),
        ];

        let resp = summarize_landscape(
            LandscapeQuery {
                condition: "MASH".into(),
                ..Default::default()
            },
            hits,
        );
        assert_eq!(resp.summary.total_hits, 3);
        assert_eq!(resp.summary.active_count, 1);
        assert_eq!(resp.summary.graveyard_count, 2);
        assert_eq!(resp.summary.industry_count, 2);
        assert_eq!(resp.summary.with_results_count, 1);
        assert_eq!(
            resp.summary.earliest_active_completion,
            Some(ymd(2027, 3, 31))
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
        let qtc = vec![outcome(
            "Change from baseline in QTcF corrected interval",
            "",
        )];
        assert_eq!(
            classify_endpoint_hardness(&qtc, "Phase 1"),
            EndpointHardness::SafetyPk
        );
        assert_eq!(
            classify_endpoint_hardness(&qtc, "Phase 2"),
            EndpointHardness::Unknown
        );
        assert_eq!(
            classify_endpoint_hardness(
                &[outcome("Pharmaceutical acceptability questionnaire", "")],
                "Phase 2"
            ),
            EndpointHardness::Unknown
        );
        assert_eq!(
            classify_endpoint_hardness(
                &[outcome("Viral RNA positivity by RT-PCR assay", "")],
                "Phase 2"
            ),
            EndpointHardness::ExploratoryBiomarker
        );
        assert_eq!(
            classify_endpoint_hardness(&[outcome("Rate of pCR at surgery", "")], "Phase 3"),
            EndpointHardness::ValidatedSurrogate
        );
        assert_eq!(
            classify_endpoint_hardness(
                &[outcome(
                    "Change in amyloid plaque burden via (PET) scan",
                    ""
                )],
                "Phase 2"
            ),
            EndpointHardness::ExploratoryBiomarker
        );
        assert_eq!(
            classify_endpoint_hardness(&[outcome("Incidence of TEAEs and DLTs", "")], "Phase 1"),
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
        let hit = hit_from(&existing);
        let (next, diff, rev) = apply_trial_hit(&existing, &hit, Utc::now());
        assert!(next.protocol.is_none());
        assert!(score_trial_design(&next).is_none());
        assert!(!diff.has_changes());
        assert!(rev.is_none());
    }

    #[test]
    fn results_posted_is_not_a_red_flag_and_lead_rigor_prefers_active_trials() {
        let arms = || {
            vec![
                arm("Drug", "EXPERIMENTAL"),
                arm("Placebo", "PLACEBO_COMPARATOR"),
            ]
        };
        let strong_proto = TrialProtocolDetails {
            site_count: Some(25),
            countries: vec!["United States".into()],
            has_results: true,
            ..proto_randomized("Overall Survival", arms())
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
            intervention_model: None,
            site_count: Some(10),
            ..proto_randomized("Progression-Free Survival", arms())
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
            primary_outcomes: vec![outcome("Progression-Free Survival", "12 months")],
            secondary_outcomes: vec![outcome("Overall Survival", "24 months")],
            eligibility_criteria: Some(
                "Inclusion Criteria:\n- ECOG 0-1\n- PD-L1 >= 50%\n- 1 prior line".into(),
            ),
            ..Default::default()
        };
        let existing = sample_trial("Phase 3", Some(300), Some(old_proto));
        let new_proto = TrialProtocolDetails {
            site_count: Some(22), // -45% -> Critical SiteFootprintShrunk
            countries: vec!["United States".into(), "Germany".into()],
            primary_outcomes: vec![outcome("Progression-Free Survival", "18 months")],
            secondary_outcomes: vec![outcome("Objective Response Rate", "12 months")],
            eligibility_criteria: Some("Inclusion Criteria:\n- ECOG 0-2\n- All-comers\n- 1 to 3 prior lines of systemic therapy".into()),
            ..Default::default()
        };
        let fresh = ClinicalTrialSearchHit {
            protocol: Some(new_proto),
            ..hit_from(&existing)
        };

        let diff = diff_trial_protocol(&existing, &fresh);
        let kinds: Vec<TrialAmendmentKind> = diff.amendments.iter().map(|a| a.kind).collect();
        assert!(kinds.contains(&TrialAmendmentKind::OutcomeTimeframeChanged));
        assert!(kinds.contains(&TrialAmendmentKind::SecondaryOutcomeChanged));
        assert!(kinds.contains(&TrialAmendmentKind::EligibilityChanged));
        assert!(kinds.contains(&TrialAmendmentKind::SiteFootprintShrunk));
    }

    #[test]
    fn clean_sponsor_query_strips_corporate_legal_suffixes() {
        assert_eq!(
            clean_sponsor_query("VIKING THERAPEUTICS, INC."),
            "VIKING THERAPEUTICS"
        );
        assert_eq!(clean_sponsor_query("Alumis Inc."), "Alumis");
        assert_eq!(clean_sponsor_query("Abivax S.A."), "Abivax");
        assert_eq!(
            clean_sponsor_query("Structure Therapeutics Holdings Ltd."),
            "Structure Therapeutics"
        );
        assert_eq!(clean_sponsor_query("Inc."), "Inc.");
    }

    #[test]
    fn select_discovered_active_trials_filters_phase_status_and_sponsor() {
        let mk = |nct: &str, sponsor: &str, phase: &str, status: &str, pcd: Option<NaiveDate>| {
            ClinicalTrialSearchHit {
                sponsor: sponsor.into(),
                primary_completion_date: pcd,
                ..trial_hit(nct, phase, status)
            }
        };
        let hits = vec![
            mk(
                "NCT01000001",
                "Viking Therapeutics, Inc.",
                "PHASE1",
                "RECRUITING",
                Some(ymd(2027, 9, 1)),
            ),
            mk(
                "NCT01000002",
                "Viking Therapeutics, Inc.",
                "PHASE3",
                "ACTIVE_NOT_RECRUITING",
                Some(ymd(2027, 6, 1)),
            ),
            mk(
                "NCT01000002",
                "Viking Therapeutics, Inc.",
                "PHASE3",
                "ACTIVE_NOT_RECRUITING",
                Some(ymd(2027, 6, 1)),
            ),
            mk(
                "NCT01000003",
                "Viking Therapeutics, Inc.",
                "PHASE2",
                "COMPLETED",
                Some(ymd(2026, 1, 1)),
            ),
            mk(
                "NCT01000004",
                "Viking Therapeutics, Inc.",
                "PHASE4",
                "RECRUITING",
                Some(ymd(2027, 3, 1)),
            ),
            mk(
                "NCT01000005",
                "Big Pharma Corp.",
                "PHASE3",
                "RECRUITING",
                Some(ymd(2027, 2, 1)),
            ),
        ];
        let selected = select_discovered_active_trials(hits, "VIKING THERAPEUTICS", 10);
        let ids: Vec<&str> = selected.iter().map(|h| h.nct_id.as_str()).collect();
        assert_eq!(ids, vec!["NCT01000002", "NCT01000001"]);
    }
}
