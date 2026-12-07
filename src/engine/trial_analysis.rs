//! Pure clinical trial design rigor scoring, protocol amendment diffing,
//! and competitive landscape / graveyard analysis (zero I/O, exact `Decimal`).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::domain::research::{
    ClinicalTrial, ClinicalTrialSearchHit, EndpointHardness, LandscapeQuery, LandscapeSummary,
    PhaseCount, ProgramLandscapeResponse, StopReasonCategory, StopReasonCount, TrialAmendment,
    TrialAmendmentKind, TrialAmendmentSeverity, TrialDiff, TrialOutcome, TrialProtocolDetails,
    TrialRevision, TrialRigorDimension, TrialRigorScore,
};
use crate::ids::TrialRevisionId;

/// Deterministic keyword heuristic classifying a trial's primary outcomes into endpoint hardness.
pub fn classify_endpoint_hardness(
    primary_outcomes: &[TrialOutcome],
    phase: &str,
) -> EndpointHardness {
    if primary_outcomes.is_empty() {
        return EndpointHardness::Unknown;
    }

    let combined = primary_outcomes
        .iter()
        .map(|o| {
            format!(
                "{} {}",
                o.measure.to_ascii_lowercase(),
                o.description.as_deref().unwrap_or("").to_ascii_lowercase()
            )
        })
        .collect::<Vec<_>>()
        .join(" | ");

    let hard_keywords = [
        "overall survival",
        "all-cause mortality",
        "cardiovascular death",
        "mace",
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
        "nyha",
        "six-minute walk",
        "6-minute walk",
        "6mwd",
        "edss",
        "cdr-sb",
        "adas-cog",
        "updrs",
        "alsfrs",
    ];
    if hard_keywords.iter().any(|k| combined.contains(k)) {
        return EndpointHardness::HardClinical;
    }

    let surrogate_keywords = [
        "progression-free survival",
        "progression free survival",
        "objective response rate",
        "overall response rate",
        "complete response",
        "pathological complete response",
        "pcr",
        "orr",
        "pfs",
        "hba1c",
        "ldl-c",
        "ldl cholesterol",
        "systolic blood pressure",
        "fev1",
        "fvc",
        "acr20",
        "acr50",
        "pasi 75",
        "pasi 90",
        "pasi75",
        "pasi90",
        "easi-75",
        "easi75",
        "iga ",
        "mayo score",
        "nash resolution",
        "mash resolution",
        "fibrosis improvement",
        "body weight",
        "weight loss",
        "viral load",
        "svr12",
        "sustained virologic",
        "mrd",
        "minimal residual disease",
        "proteinuria",
        "egfr",
    ];
    if surrogate_keywords.iter().any(|k| combined.contains(k)) {
        return EndpointHardness::ValidatedSurrogate;
    }

    let safety_keywords = [
        "adverse event",
        "dose-limiting toxicit",
        "dose limiting toxicit",
        "dlt",
        "maximum tolerated dose",
        "mtd",
        "recommended phase 2 dose",
        "rp2d",
        "safety",
        "tolerability",
        "pharmacokinetic",
        "cmax",
        "auc",
        "t1/2",
        "half-life",
        "teae",
        "sae",
    ];
    if safety_keywords.iter().any(|k| combined.contains(k)) {
        return EndpointHardness::SafetyPk;
    }

    let biomarker_keywords = [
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
        "pet ",
        "mri ",
    ];
    if biomarker_keywords.iter().any(|k| combined.contains(k)) {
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
    let (site_score, site_detail) = match proto.site_count {
        Some(sites) if sites >= 20 => (
            dec!(10),
            format!(
                "{sites} sites across {} countries",
                proto.countries.len().max(1)
            ),
        ),
        Some(sites) if sites >= 5 => (
            dec!(7),
            format!(
                "{sites} sites across {} countries",
                proto.countries.len().max(1)
            ),
        ),
        Some(sites) if sites >= 2 => (dec!(4), format!("{sites} sites")),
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

    // Status / results flags
    let status_upper = trial.overall_status.trim().to_ascii_uppercase();
    if matches!(
        status_upper.as_str(),
        "TERMINATED" | "SUSPENDED" | "WITHDRAWN"
    ) {
        flags.push(format!("Trial status: {}", trial.overall_status));
    }
    if proto.has_results {
        flags.push("Results posted on ClinicalTrials.gov".into());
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
        let delta = new_n - old_n;
        let abs_delta = delta.abs();
        let pct_x100 = (abs_delta * 100) / old_n;
        let material = pct_x100 >= 15 || (old_n < 60 && abs_delta >= 10);
        if material {
            let signed_pct = (delta * 100) / old_n;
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

        // Primary outcomes changed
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
    } else if !hit.sponsor.trim().is_empty() && next.protocol.is_none() {
        next.protocol = Some(TrialProtocolDetails {
            sponsor: Some(hit.sponsor.trim().to_string()),
            ..Default::default()
        });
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
    let lower = raw.to_ascii_lowercase();
    if lower.trim().is_empty() {
        return StopReasonCategory::Other;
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
    if safety_kw.iter().any(|k| lower.contains(k)) {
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
    if efficacy_kw.iter().any(|k| lower.contains(k)) {
        return StopReasonCategory::EfficacyFutility;
    }

    let enroll_kw = [
        "enrollment",
        "accrual",
        "recruitment",
        "slow",
        "covid",
        "pandemic",
        "feasibility",
        "site",
        "investigator",
        "supply",
        "manufacturing",
    ];
    if enroll_kw.iter().any(|k| lower.contains(k)) {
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
    if business_kw.iter().any(|k| lower.contains(k)) {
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
pub fn compute_lead_trial_rigor(trials: &[ClinicalTrial]) -> Option<TrialRigorScore> {
    trials
        .iter()
        .filter(|t| {
            !matches!(
                t.overall_status.trim().to_ascii_uppercase().as_str(),
                "WITHDRAWN"
            )
        })
        .filter_map(|t| {
            let score = score_trial_design(t)?;
            Some((phase_tier(&t.phase), score))
        })
        .max_by(|(p_a, s_a), (p_b, s_b)| p_a.cmp(p_b).then_with(|| s_a.total.cmp(&s_b.total)))
        .map(|(_, score)| score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::{DatePrecision, TrialArmGroup};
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
}
