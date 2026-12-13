//! Pure, zero-I/O Phase-to-Phase Protocol Cross-Examiner (Phase 8B Feature #5).
//!
//! Deterministically fingerprints ClinicalTrials.gov v2 protocol details (section-split
//! Inclusion vs Exclusion criteria, age bounds, ECOG cap, prior lines of therapy,
//! biomarker enrichment tokens, lab thresholds, primary endpoint + timeframe weeks +
//! hardness, comparator rigor, US/EU site mix, DMC) and compares an early-phase or peer
//! study against a pivotal study to surface translation-risk redlines.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use rust_decimal::{Decimal, dec};

use crate::domain::protocol_forensics::{
    ForensicsSeverity, ProtocolCrossExamResult, ProtocolDriftFlag, ProtocolDriftFlagKind,
    ProtocolFingerprint, ProtocolPredicateDiff, RiskTier,
};
use crate::domain::research::{ClinicalTrial, EndpointHardness, TrialProtocolDetails};
use crate::engine::trial_analysis::classify_endpoint_hardness;

/// Curated biomarker / enrichment tokens scanned deterministically from eligibility criteria.
const BIOMARKER_PATTERNS: &[(&str, &str)] = &[
    ("pd-l1", "PD-L1"),
    ("pdl1", "PD-L1"),
    ("her2", "HER2"),
    ("erbb2", "HER2"),
    ("egfr", "EGFR"),
    ("kras", "KRAS"),
    ("g12c", "KRAS G12C"),
    ("g12d", "KRAS G12D"),
    ("alk", "ALK"),
    ("braf", "BRAF"),
    ("brca", "BRCA"),
    ("msi-h", "MSI-H"),
    ("dmmr", "dMMR"),
    ("tmb", "TMB"),
    ("ctdna", "ctDNA"),
    ("trop2", "TROP2"),
    ("trop-2", "TROP2"),
    ("cldn18", "CLDN18.2"),
    ("nectin-4", "Nectin-4"),
    ("bcma", "BCMA"),
    ("cd19", "CD19"),
    ("cd20", "CD20"),
    ("il-4", "IL-4"),
    ("il-13", "IL-13"),
    ("il-17", "IL-17"),
    ("il-23", "IL-23"),
    ("ige", "IgE"),
    ("eosinophil", "Eosinophil"),
    ("hba1c", "HbA1c"),
    ("bmi", "BMI"),
    ("apoe4", "APOE4"),
    ("amyloid", "Amyloid"),
    ("tau", "Tau"),
    ("achr", "anti-AChR"),
    ("musk", "anti-MuSK"),
    ("fcrn", "FcRn"),
    ("uacr", "UACR"),
    ("egfr ", "eGFR"),
    ("fev1", "FEV1"),
    ("pasi", "PASI"),
    ("easi", "EASI"),
    ("cdai", "CDAI"),
    ("mayo score", "Mayo Score"),
    ("fibrosis stage", "Fibrosis Stage"),
    ("nas ", "NAS"),
    ("f2", "Fibrosis F2"),
    ("f3", "Fibrosis F3"),
    ("fgfr", "FGFR"),
    ("met exon", "MET"),
    ("ret ", "RET"),
    ("ros1", "ROS1"),
    ("pik3ca", "PIK3CA"),
    ("esr1", "ESR1"),
];

const LAB_MARKERS: &[&str] = &[
    "alt",
    "ast",
    "bilirubin",
    "uln",
    "egfr",
    "crcl",
    "creatinine",
    "anc",
    "neutrophil",
    "platelet",
    "hemoglobin",
    "qtcf",
    "lvef",
    "hba1c",
    "bmi",
    "inr",
    "albumin",
];

const US_EU_COUNTRIES: &[&str] = &[
    "united states",
    "usa",
    "u.s.",
    "u.s.a.",
    "austria",
    "belgium",
    "bulgaria",
    "croatia",
    "cyprus",
    "czech republic",
    "czechia",
    "denmark",
    "estonia",
    "finland",
    "france",
    "germany",
    "greece",
    "hungary",
    "ireland",
    "italy",
    "latvia",
    "lithuania",
    "luxembourg",
    "malta",
    "netherlands",
    "poland",
    "portugal",
    "romania",
    "slovakia",
    "slovenia",
    "spain",
    "sweden",
    "united kingdom",
    "uk",
    "switzerland",
    "norway",
];

/// Returns true when a CT.gov country name falls within the US / EU-27 / UK / CH / NO tier.
#[must_use]
pub fn is_us_eu_country(country: &str) -> bool {
    let norm = country.trim().to_ascii_lowercase();
    US_EU_COUNTRIES.contains(&norm.as_str())
}

/// Parse a CT.gov age string (e.g. `"18 Years"`, `"6 Months"`, `"75 Years"`) into years.
#[must_use]
pub fn parse_age_years(raw: Option<&str>) -> Option<Decimal> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("N/A") {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let num_str: String = lower
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let val: Decimal = num_str.parse().ok()?;
    if lower.contains("month") {
        Some((val / dec!(12)).round_dp(2))
    } else if lower.contains("week") {
        Some((val / dec!(52)).round_dp(2))
    } else if lower.contains("day") {
        Some((val / dec!(365)).round_dp(2))
    } else {
        Some(val.round_dp(1))
    }
}

/// Parse an outcome `timeFrame` string (e.g. `"Week 24"`, `"Up to 18 months"`, `"2 years"`,
/// `"90 days"`) into weeks. When multiple timeframes appear, takes the largest milestone.
#[must_use]
pub fn parse_timeframe_weeks(raw: Option<&str>) -> Option<Decimal> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .filter(|t| !t.is_empty())
        .collect();

    let mut best_weeks: Option<Decimal> = None;

    for i in 0..tokens.len() {
        let tok = tokens[i];
        // Case A: "<number> <unit>" (e.g. "24 weeks", "12 months", "2 years")
        if let Ok(num) = tok.parse::<Decimal>()
            && num > Decimal::ZERO
        {
            if let Some(unit) = tokens.get(i + 1)
                && let Some(weeks) = scale_to_weeks(num, unit)
            {
                best_weeks = Some(best_weeks.map_or(weeks, |b| b.max(weeks)));
                continue;
            }
            // Case B: "<unit> <number>" (e.g. "Week 52", "Month 12", "Day 28")
            if i > 0
                && let Some(weeks) = scale_to_weeks(num, tokens[i - 1])
            {
                best_weeks = Some(best_weeks.map_or(weeks, |b| b.max(weeks)));
            }
        }
    }

    best_weeks.map(|w| w.round_dp(1))
}

fn scale_to_weeks(num: Decimal, unit: &str) -> Option<Decimal> {
    if unit.starts_with("week") || unit == "wk" || unit == "wks" {
        Some(num)
    } else if unit.starts_with("month") || unit == "mo" || unit == "mos" {
        Some(num * dec!(4.345))
    } else if unit.starts_with("year") || unit == "yr" || unit == "yrs" {
        Some(num * dec!(52))
    } else if unit.starts_with("day") {
        Some(num / dec!(7))
    } else {
        None
    }
}

/// Split raw CT.gov `eligibilityCriteria` text into `(inclusion_clauses, exclusion_clauses)`.
#[must_use]
pub fn split_eligibility_sections(raw: &str) -> (Vec<String>, Vec<String>) {
    let mut inclusion = Vec::new();
    let mut exclusion = Vec::new();
    let mut in_exclusion = false;
    let mut in_inclusion = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let is_excl_hdr = (lower.starts_with("exclusion")
            || lower.starts_with("key exclusion")
            || lower.starts_with("main exclusion"))
            && trimmed.len() <= 60;
        let is_incl_hdr = (lower.starts_with("inclusion")
            || lower.starts_with("key inclusion")
            || lower.starts_with("main inclusion"))
            && trimmed.len() <= 60;

        if is_excl_hdr {
            in_exclusion = true;
            in_inclusion = false;
            continue;
        }
        if is_incl_hdr {
            in_inclusion = true;
            in_exclusion = false;
            continue;
        }

        let cleaned = trimmed
            .trim_start_matches(['*', '-', '•', '·', '>', ' '])
            .trim();
        if cleaned.len() < 4 {
            continue;
        }
        if in_exclusion {
            if exclusion.len() < 40 {
                exclusion.push(truncate_clause(cleaned, 220));
            }
        } else if (in_inclusion || !in_exclusion) && inclusion.len() < 40 {
            inclusion.push(truncate_clause(cleaned, 220));
        }
    }

    (inclusion, exclusion)
}

fn truncate_clause(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Parse maximum allowed ECOG performance status (0..=4) from eligibility text.
fn extract_ecog_max(text: &str) -> Option<u8> {
    let lower = text.to_ascii_lowercase();
    let mut best: Option<u8> = None;

    for line in lower.lines() {
        if !line.contains("ecog") {
            continue;
        }
        // Look at characters after "ecog" within the same clause
        if let Some(idx) = line.find("ecog") {
            let tail = &line[idx..line.len().min(idx + 90)];
            // Collect standalone digits 0..=4 appearing in this ECOG clause
            let mut found_digits: Vec<u8> = Vec::new();
            let bytes = tail.as_bytes();
            for (i, &b) in bytes.iter().enumerate() {
                if b.is_ascii_digit() {
                    let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
                    let next_ok = i + 1 >= bytes.len() || !bytes[i + 1].is_ascii_alphanumeric();
                    if prev_ok && next_ok {
                        let d = b - b'0';
                        if d <= 4 {
                            found_digits.push(d);
                        }
                    }
                }
            }
            if let Some(&max_d) = found_digits.iter().max() {
                best = Some(best.map_or(max_d, |prev| prev.max(max_d)));
            }
        }
    }
    best
}

/// Extract `(prior_lines_min, prior_lines_max)` from eligibility text.
fn extract_prior_lines(inclusion: &[String], exclusion: &[String]) -> (Option<u8>, Option<u8>) {
    let mut min_lines: Option<u8> = None;
    let mut max_lines: Option<u8> = None;

    for clause in inclusion {
        let lower = clause.to_ascii_lowercase();
        if !(lower.contains("prior")
            && (lower.contains("line")
                || lower.contains("regimen")
                || lower.contains("therap")
                || lower.contains("treatment")))
        {
            continue;
        }
        if lower.contains("no prior")
            || lower.contains("treatment-naive")
            || lower.contains("treatment naive")
        {
            max_lines = Some(0);
            continue;
        }
        let nums = extract_small_ints(&lower, 10);
        if (lower.contains("to") || lower.contains('-')) && nums.len() >= 2 {
            let lo = nums[0].min(nums[1]);
            let hi = nums[0].max(nums[1]);
            min_lines = Some(min_lines.map_or(lo, |m| m.min(lo)));
            max_lines = Some(max_lines.map_or(hi, |m| m.max(hi)));
        } else if (lower.contains("at least")
            || lower.contains(">=")
            || lower.contains('≥')
            || lower.contains("minimum"))
            && let Some(&n) = nums.first()
        {
            min_lines = Some(min_lines.map_or(n, |m| m.min(n)));
        } else if (lower.contains("at most")
            || lower.contains("<=")
            || lower.contains('≤')
            || lower.contains("no more than")
            || lower.contains("up to"))
            && let Some(&n) = nums.first()
        {
            max_lines = Some(max_lines.map_or(n, |m| m.max(n)));
        }
    }

    // Exclusion clause like "More than 2 prior lines of systemic therapy" => max_lines = 2
    for clause in exclusion {
        let lower = clause.to_ascii_lowercase();
        if !(lower.contains("prior") && (lower.contains("line") || lower.contains("regimen"))) {
            continue;
        }
        if lower.contains("any prior") {
            max_lines = Some(0);
            continue;
        }
        let nums = extract_small_ints(&lower, 10);
        if (lower.contains("more than") || lower.contains('>') || lower.contains("greater than"))
            && let Some(&n) = nums.first()
        {
            max_lines = Some(max_lines.map_or(n, |m| m.min(n)));
        }
    }

    (min_lines, max_lines)
}

fn extract_small_ints(text: &str, cap: u8) -> Vec<u8> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u8>().ok())
        .filter(|&n| n <= cap)
        .collect()
}

fn extract_biomarker_tokens(text: &str) -> Vec<String> {
    let padded = format!(" {} ", text.to_ascii_lowercase());
    let mut found: BTreeSet<String> = BTreeSet::new();
    for &(needle, canonical) in BIOMARKER_PATTERNS {
        if contains_token(&padded, needle) {
            found.insert(canonical.to_string());
        }
    }
    found.into_iter().collect()
}

fn contains_token(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let before_ok = idx == 0 || !haystack.as_bytes()[idx - 1].is_ascii_alphanumeric();
        let after_ok = end >= haystack.len()
            || !haystack.as_bytes()[end].is_ascii_alphanumeric()
            || needle.ends_with(' ');
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn extract_lab_thresholds(clauses: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for clause in clauses {
        let lower = clause.to_ascii_lowercase();
        let has_marker = LAB_MARKERS.iter().any(|m| contains_token(&lower, m));
        let has_comparator = lower.contains('<')
            || lower.contains('>')
            || lower.contains('≤')
            || lower.contains('≥')
            || lower.contains("uln")
            || lower.contains("mg/dl")
            || lower.contains("ml/min")
            || lower.contains("g/dl")
            || lower.contains("mm3")
            || lower.contains("msec")
            || lower.contains("ms");
        if has_marker && has_comparator {
            out.push(truncate_clause(clause, 140));
            if out.len() >= 10 {
                break;
            }
        }
    }
    out
}

fn infer_comparator_type(proto: Option<&TrialProtocolDetails>) -> String {
    let Some(p) = proto else {
        return "unknown".into();
    };
    let mut has_active = false;
    let mut has_placebo = false;
    let mut has_no_int = false;
    for arm in &p.arm_groups {
        let t = arm.arm_type.as_deref().unwrap_or("").to_ascii_uppercase();
        let l = arm.label.to_ascii_lowercase();
        if t == "ACTIVE_COMPARATOR" {
            has_active = true;
        } else if t == "PLACEBO_COMPARATOR" || t == "SHAM_COMPARATOR" || l.contains("placebo") {
            has_placebo = true;
        } else if t == "NO_INTERVENTION" {
            has_no_int = true;
        }
    }
    if has_active {
        "active_comparator".into()
    } else if has_placebo {
        "placebo".into()
    } else if has_no_int {
        "no_intervention".into()
    } else if p
        .intervention_model
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("SINGLE_GROUP"))
        || p.arm_groups.len() == 1
    {
        "single_arm".into()
    } else if !p.arm_groups.is_empty() {
        "multi_arm_uncontrolled".into()
    } else {
        "unknown".into()
    }
}

fn comparator_rigor_rank(comp: &str) -> u8 {
    match comp {
        "active_comparator" => 4,
        "placebo" => 3,
        "no_intervention" => 2,
        "multi_arm_uncontrolled" => 1,
        "single_arm" => 0,
        _ => 0,
    }
}

fn endpoint_hardness_rank(h: EndpointHardness) -> u8 {
    match h {
        EndpointHardness::HardClinical => 4,
        EndpointHardness::ValidatedSurrogate => 3,
        EndpointHardness::ExploratoryBiomarker => 2,
        EndpointHardness::SafetyPk => 1,
        EndpointHardness::Unknown => 0,
    }
}

/// Deterministically extract a structured [`ProtocolFingerprint`] from a [`ClinicalTrial`].
#[must_use]
pub fn extract_protocol_fingerprint(trial: &ClinicalTrial) -> ProtocolFingerprint {
    let proto = trial.protocol.as_ref();
    let elig_text = proto
        .and_then(|p| p.eligibility_criteria.as_deref())
        .unwrap_or("");
    let (inclusion_clauses, exclusion_clauses) = split_eligibility_sections(elig_text);

    let min_age_years = parse_age_years(proto.and_then(|p| p.eligibility_min_age.as_deref()));
    let max_age_years = parse_age_years(proto.and_then(|p| p.eligibility_max_age.as_deref()));
    let ecog_max = extract_ecog_max(elig_text);
    let (prior_lines_min, prior_lines_max) =
        extract_prior_lines(&inclusion_clauses, &exclusion_clauses);
    let biomarker_tokens = extract_biomarker_tokens(elig_text);
    let mut all_clauses = inclusion_clauses.clone();
    all_clauses.extend(exclusion_clauses.iter().cloned());
    let lab_thresholds = extract_lab_thresholds(&all_clauses);

    let first_primary = proto.and_then(|p| p.primary_outcomes.first());
    let primary_endpoint = first_primary.map(|o| o.measure.clone());
    let primary_timeframe_weeks = first_primary
        .and_then(|o| parse_timeframe_weeks(o.time_frame.as_deref()))
        .or_else(|| first_primary.and_then(|o| parse_timeframe_weeks(Some(&o.measure))));

    let endpoint_hardness = trial.endpoint_hardness_override.unwrap_or_else(|| {
        proto
            .map(|p| classify_endpoint_hardness(&p.primary_outcomes, &trial.phase))
            .unwrap_or(EndpointHardness::Unknown)
    });

    let comparator_type = infer_comparator_type(proto);
    let country_count = proto.map(|p| p.countries.len()).unwrap_or(0);
    let us_eu_site_share_pct = proto.and_then(|p| {
        p.us_eu_site_share_pct.or_else(|| {
            if p.countries.is_empty() {
                None
            } else {
                let us_eu = p.countries.iter().filter(|c| is_us_eu_country(c)).count();
                Some(
                    (Decimal::from(us_eu as u64) * dec!(100)
                        / Decimal::from(p.countries.len() as u64))
                    .round_dp(1),
                )
            }
        })
    });
    let recruiting_site_count = proto.and_then(|p| p.recruiting_site_count);
    let has_dmc = proto.and_then(|p| p.has_dmc);

    ProtocolFingerprint {
        trial_id: trial.id,
        nct_id: trial.nct_id.clone(),
        phase: trial.phase.clone(),
        enrollment: trial.enrollment,
        inclusion_clauses,
        exclusion_clauses,
        min_age_years,
        max_age_years,
        ecog_max,
        prior_lines_min,
        prior_lines_max,
        biomarker_tokens,
        lab_thresholds,
        primary_endpoint,
        primary_timeframe_weeks,
        endpoint_hardness,
        comparator_type,
        us_eu_site_share_pct,
        recruiting_site_count,
        country_count,
        has_dmc,
    }
}

/// Cross-examine an early-phase (or reference) trial protocol against a pivotal (or target)
/// trial protocol, producing a side-by-side predicate redline, structured translation-risk
/// flags, and an overall `0..=100` translation risk score.
#[must_use]
pub fn cross_examine_protocols(
    early_trial: &ClinicalTrial,
    pivotal_trial: &ClinicalTrial,
    now: DateTime<Utc>,
) -> ProtocolCrossExamResult {
    let early = extract_protocol_fingerprint(early_trial);
    let pivotal = extract_protocol_fingerprint(pivotal_trial);

    let mut diffs: Vec<ProtocolPredicateDiff> = Vec::new();
    let mut flags: Vec<ProtocolDriftFlag> = Vec::new();

    // 1. Primary Endpoint & Hardness Jump
    let e_rank = endpoint_hardness_rank(early.endpoint_hardness);
    let p_rank = endpoint_hardness_rank(pivotal.endpoint_hardness);
    let hardness_diff_sev = if p_rank > e_rank && e_rank > 0 {
        let jump = p_rank - e_rank;
        let sev = if jump >= 2 || pivotal.endpoint_hardness == EndpointHardness::HardClinical {
            ForensicsSeverity::Critical
        } else {
            ForensicsSeverity::Warning
        };
        flags.push(ProtocolDriftFlag {
            kind: ProtocolDriftFlagKind::EndpointHardnessJump,
            severity: sev,
            title: format!(
                "Endpoint hardness jump: {} -> {}",
                early.endpoint_hardness.label(),
                pivotal.endpoint_hardness.label()
            ),
            detail: format!(
                "Early trial measured {} ({}) whereas pivotal requires {} ({}). Surrogate-to-clinical translation carries historical attrition.",
                early.primary_endpoint.as_deref().unwrap_or("unspecified"),
                early.endpoint_hardness.label(),
                pivotal.primary_endpoint.as_deref().unwrap_or("unspecified"),
                pivotal.endpoint_hardness.label(),
            ),
        });
        sev
    } else {
        ForensicsSeverity::Info
    };
    diffs.push(ProtocolPredicateDiff {
        dimension: "Primary Endpoint".into(),
        early_value: format!(
            "{} [{}]",
            early.primary_endpoint.as_deref().unwrap_or("—"),
            early.endpoint_hardness.label()
        ),
        pivotal_value: format!(
            "{} [{}]",
            pivotal.primary_endpoint.as_deref().unwrap_or("—"),
            pivotal.endpoint_hardness.label()
        ),
        shift_label: if p_rank > e_rank && e_rank > 0 {
            "Harder endpoint".into()
        } else if p_rank < e_rank && p_rank > 0 {
            "Softer endpoint".into()
        } else {
            "Aligned".into()
        },
        severity: hardness_diff_sev,
    });

    // 2. Primary Timeframe Extension
    let tf_sev = match (
        early.primary_timeframe_weeks,
        pivotal.primary_timeframe_weeks,
    ) {
        (Some(ew), Some(pw)) if ew > Decimal::ZERO => {
            let ratio = pw / ew;
            let delta = pw - ew;
            if ratio >= dec!(1.5) && delta >= dec!(8) {
                let sev = if ratio >= dec!(2.0) || delta >= dec!(24) {
                    ForensicsSeverity::Critical
                } else {
                    ForensicsSeverity::Warning
                };
                flags.push(ProtocolDriftFlag {
                    kind: ProtocolDriftFlagKind::TimeframeExtension,
                    severity: sev,
                    title: format!("Primary timeframe extended: {ew}w -> {pw}w"),
                    detail: format!(
                        "Pivotal endpoint durability window is {:.1}× longer (+{} weeks) than early readout — verify durability & late-onset toxicity.",
                        ratio.round_dp(1),
                        delta.round_dp(1)
                    ),
                });
                sev
            } else {
                ForensicsSeverity::Info
            }
        }
        _ => ForensicsSeverity::Info,
    };
    diffs.push(ProtocolPredicateDiff {
        dimension: "Primary Timeframe".into(),
        early_value: early
            .primary_timeframe_weeks
            .map(|w| format!("{w} wks"))
            .unwrap_or_else(|| "—".into()),
        pivotal_value: pivotal
            .primary_timeframe_weeks
            .map(|w| format!("{w} wks"))
            .unwrap_or_else(|| "—".into()),
        shift_label: match (
            early.primary_timeframe_weeks,
            pivotal.primary_timeframe_weeks,
        ) {
            (Some(ew), Some(pw)) if pw > ew => format!("+{} wks", (pw - ew).round_dp(1)),
            (Some(ew), Some(pw)) if pw < ew => format!("-{} wks", (ew - pw).round_dp(1)),
            (Some(_), Some(_)) => "Unchanged".into(),
            _ => "N/A".into(),
        },
        severity: tf_sev,
    });

    // 3. Comparator Rigor Upgrade
    let e_comp = comparator_rigor_rank(&early.comparator_type);
    let p_comp = comparator_rigor_rank(&pivotal.comparator_type);
    let comp_sev = if p_comp > e_comp && early.comparator_type != "unknown" {
        let sev = if early.comparator_type == "single_arm"
            && matches!(
                pivotal.comparator_type.as_str(),
                "placebo" | "active_comparator"
            ) {
            ForensicsSeverity::Critical
        } else {
            ForensicsSeverity::Warning
        };
        flags.push(ProtocolDriftFlag {
            kind: ProtocolDriftFlagKind::ComparatorUpgrade,
            severity: sev,
            title: format!(
                "Comparator upgrade: {} -> {}",
                early.comparator_type, pivotal.comparator_type
            ),
            detail: "Moving from uncontrolled/softer control to randomized placebo or active comparator increases placebo-response and SoC hurdle risk."
                .into(),
        });
        sev
    } else {
        ForensicsSeverity::Info
    };
    diffs.push(ProtocolPredicateDiff {
        dimension: "Comparator".into(),
        early_value: early.comparator_type.clone(),
        pivotal_value: pivotal.comparator_type.clone(),
        shift_label: if p_comp > e_comp && early.comparator_type != "unknown" {
            "Stricter control".into()
        } else if early.comparator_type == pivotal.comparator_type {
            "Matched".into()
        } else {
            "Changed".into()
        },
        severity: comp_sev,
    });

    // 4. ECOG / Eligibility Broadening or Narrowing
    let mut broadened_reasons: Vec<String> = Vec::new();
    let mut narrowed_reasons: Vec<String> = Vec::new();

    if let (Some(e_ecog), Some(p_ecog)) = (early.ecog_max, pivotal.ecog_max) {
        if p_ecog > e_ecog {
            broadened_reasons.push(format!("ECOG max broadened {e_ecog} -> {p_ecog}"));
        } else if p_ecog < e_ecog {
            narrowed_reasons.push(format!("ECOG max tightened {e_ecog} -> {p_ecog}"));
        }
    }
    diffs.push(ProtocolPredicateDiff {
        dimension: "ECOG Cap".into(),
        early_value: early
            .ecog_max
            .map(|e| format!("0–{e}"))
            .unwrap_or_else(|| "—".into()),
        pivotal_value: pivotal
            .ecog_max
            .map(|e| format!("0–{e}"))
            .unwrap_or_else(|| "—".into()),
        shift_label: match (early.ecog_max, pivotal.ecog_max) {
            (Some(e), Some(p)) if p > e => "Broadened (sicker patients)".into(),
            (Some(e), Some(p)) if p < e => "Narrowed (fitter patients)".into(),
            (Some(_), Some(_)) => "Matched".into(),
            _ => "N/A".into(),
        },
        severity: match (early.ecog_max, pivotal.ecog_max) {
            (Some(e), Some(p)) if p > e => ForensicsSeverity::Warning,
            _ => ForensicsSeverity::Info,
        },
    });

    // Prior lines of therapy
    let early_pl = format_prior_lines(early.prior_lines_min, early.prior_lines_max);
    let piv_pl = format_prior_lines(pivotal.prior_lines_min, pivotal.prior_lines_max);
    let mut pl_sev = ForensicsSeverity::Info;
    if let (Some(e_max), Some(p_max)) = (early.prior_lines_max, pivotal.prior_lines_max) {
        if p_max > e_max {
            broadened_reasons.push(format!("max prior lines {e_max} -> {p_max}"));
            pl_sev = ForensicsSeverity::Warning;
        } else if p_max < e_max {
            narrowed_reasons.push(format!("max prior lines {e_max} -> {p_max}"));
        }
    }
    if let (Some(e_min), Some(p_min)) = (early.prior_lines_min, pivotal.prior_lines_min) {
        if p_min < e_min {
            broadened_reasons.push(format!("earlier line entry (min {e_min} -> {p_min})"));
        } else if p_min > e_min {
            narrowed_reasons.push(format!("later line restriction (min {e_min} -> {p_min})"));
        }
    }
    diffs.push(ProtocolPredicateDiff {
        dimension: "Prior Lines".into(),
        early_value: early_pl,
        pivotal_value: piv_pl,
        shift_label: if pl_sev != ForensicsSeverity::Info {
            "Line shift".into()
        } else {
            "Aligned / N/A".into()
        },
        severity: pl_sev,
    });

    // Age window
    if let (Some(e_max), Some(p_max)) = (early.max_age_years, pivotal.max_age_years) {
        if p_max - e_max >= dec!(10) {
            broadened_reasons.push(format!("upper age {e_max}y -> {p_max}y"));
        } else if e_max - p_max >= dec!(10) {
            narrowed_reasons.push(format!("upper age {e_max}y -> {p_max}y"));
        }
    }
    diffs.push(ProtocolPredicateDiff {
        dimension: "Age Range".into(),
        early_value: format_age_range(early.min_age_years, early.max_age_years),
        pivotal_value: format_age_range(pivotal.min_age_years, pivotal.max_age_years),
        shift_label: if early.min_age_years == pivotal.min_age_years
            && early.max_age_years == pivotal.max_age_years
        {
            "Matched".into()
        } else {
            "Adjusted".into()
        },
        severity: ForensicsSeverity::Info,
    });

    // 5. Biomarker Enrichment Shift
    let early_bm: BTreeSet<&str> = early.biomarker_tokens.iter().map(String::as_str).collect();
    let piv_bm: BTreeSet<&str> = pivotal
        .biomarker_tokens
        .iter()
        .map(String::as_str)
        .collect();
    let added_bm: Vec<&str> = piv_bm.difference(&early_bm).copied().collect();
    let dropped_bm: Vec<&str> = early_bm.difference(&piv_bm).copied().collect();
    let bm_sev = if !dropped_bm.is_empty() || !added_bm.is_empty() {
        if !dropped_bm.is_empty() {
            broadened_reasons.push(format!(
                "dropped early biomarker gate(s): {}",
                dropped_bm.join(", ")
            ));
        }
        if !added_bm.is_empty() {
            narrowed_reasons.push(format!(
                "added pivotal biomarker enrichment: {}",
                added_bm.join(", ")
            ));
        }
        let sev = if !dropped_bm.is_empty() {
            ForensicsSeverity::Critical
        } else {
            ForensicsSeverity::Warning
        };
        flags.push(ProtocolDriftFlag {
            kind: ProtocolDriftFlagKind::BiomarkerEnrichmentShift,
            severity: sev,
            title: "Biomarker enrichment criteria shifted".into(),
            detail: format!(
                "Added in pivotal: [{}]; Dropped from early: [{}].",
                if added_bm.is_empty() {
                    "none".into()
                } else {
                    added_bm.join(", ")
                },
                if dropped_bm.is_empty() {
                    "none".into()
                } else {
                    dropped_bm.join(", ")
                },
            ),
        });
        sev
    } else {
        ForensicsSeverity::Info
    };
    diffs.push(ProtocolPredicateDiff {
        dimension: "Biomarker Gating".into(),
        early_value: if early.biomarker_tokens.is_empty() {
            "All-comers / none".into()
        } else {
            early.biomarker_tokens.join(", ")
        },
        pivotal_value: if pivotal.biomarker_tokens.is_empty() {
            "All-comers / none".into()
        } else {
            pivotal.biomarker_tokens.join(", ")
        },
        shift_label: if !dropped_bm.is_empty() {
            "Gate relaxed (all-comers)".into()
        } else if !added_bm.is_empty() {
            "Biomarker enriched".into()
        } else {
            "Matched".into()
        },
        severity: bm_sev,
    });

    if !broadened_reasons.is_empty() {
        flags.push(ProtocolDriftFlag {
            kind: ProtocolDriftFlagKind::EligibilityBroadening,
            severity: if broadened_reasons.len() >= 2 {
                ForensicsSeverity::Critical
            } else {
                ForensicsSeverity::Warning
            },
            title: "Eligibility broadened in pivotal study".into(),
            detail: format!(
                "Broader pivotal population ({}) can dilute effect size observed in a cleaner early cohort.",
                broadened_reasons.join("; ")
            ),
        });
    }
    if !narrowed_reasons.is_empty() {
        flags.push(ProtocolDriftFlag {
            kind: ProtocolDriftFlagKind::EligibilityNarrowing,
            severity: ForensicsSeverity::Info,
            title: "Eligibility narrowed / enriched in pivotal study".into(),
            detail: format!(
                "Tighter pivotal selection ({}) — confirm subgroup effect wasn't post-hoc overfitted.",
                narrowed_reasons.join("; ")
            ),
        });
    }

    // 6. Geographic Mix Dilution (US/EU site share drop)
    let geo_sev = match (early.us_eu_site_share_pct, pivotal.us_eu_site_share_pct) {
        (Some(es), Some(ps)) if es - ps >= dec!(15) => {
            let drop = (es - ps).round_dp(1);
            let sev = if drop >= dec!(30) || ps < dec!(40) {
                ForensicsSeverity::Critical
            } else {
                ForensicsSeverity::Warning
            };
            flags.push(ProtocolDriftFlag {
                kind: ProtocolDriftFlagKind::GeoMixDilution,
                severity: sev,
                title: format!("US/EU site share diluted: {es}% -> {ps}% (-{drop} pp)"),
                detail: "Heavy expansion outside US/EU sites increases standard-of-care heterogeneity, placebo drift, and FDA multi-regional inspection risk."
                    .into(),
            });
            sev
        }
        (_, Some(ps)) if pivotal.country_count >= 10 && ps < dec!(45) => {
            flags.push(ProtocolDriftFlag {
                kind: ProtocolDriftFlagKind::GeoMixDilution,
                severity: ForensicsSeverity::Warning,
                title: format!("Low US/EU site share ({ps}%) across {} countries", pivotal.country_count),
                detail: "Multi-regional footprint is heavily ex-US/EU; check FDA applicability and background therapy variance.".into(),
            });
            ForensicsSeverity::Warning
        }
        _ => ForensicsSeverity::Info,
    };
    diffs.push(ProtocolPredicateDiff {
        dimension: "US/EU Site Mix".into(),
        early_value: format_geo(early.us_eu_site_share_pct, early.country_count),
        pivotal_value: format_geo(pivotal.us_eu_site_share_pct, pivotal.country_count),
        shift_label: match (early.us_eu_site_share_pct, pivotal.us_eu_site_share_pct) {
            (Some(es), Some(ps)) if es - ps >= dec!(15) => {
                format!("-{} pp US/EU", (es - ps).round_dp(1))
            }
            (Some(es), Some(ps)) if ps - es >= dec!(15) => {
                format!("+{} pp US/EU", (ps - es).round_dp(1))
            }
            _ => "Stable".into(),
        },
        severity: geo_sev,
    });

    // 7. Sample Size / Small-N Overfitting Risk
    let enroll_sev = match (early.enrollment, pivotal.enrollment) {
        (Some(en), Some(pn)) if en > 0 && en < 60 && pn >= en * 2 => {
            let sev = if en < 35 || !added_bm.is_empty() {
                ForensicsSeverity::Critical
            } else {
                ForensicsSeverity::Warning
            };
            flags.push(ProtocolDriftFlag {
                kind: ProtocolDriftFlagKind::SmallNOverfittingRisk,
                severity: sev,
                title: format!("Small-N early readout (N={en}) scaling to N={pn}"),
                detail: "Early signal from <60 patients carries wide confidence intervals and winner's curse when scaling to a large pivotal study."
                    .into(),
            });
            sev
        }
        _ => ForensicsSeverity::Info,
    };
    diffs.push(ProtocolPredicateDiff {
        dimension: "Enrollment (N)".into(),
        early_value: early
            .enrollment
            .map(|n| n.to_string())
            .unwrap_or_else(|| "—".into()),
        pivotal_value: pivotal
            .enrollment
            .map(|n| n.to_string())
            .unwrap_or_else(|| "—".into()),
        shift_label: match (early.enrollment, pivotal.enrollment) {
            (Some(en), Some(pn)) if en > 0 => {
                let ratio = Decimal::from(pn) / Decimal::from(en);
                format!("{:.1}× scale", ratio.round_dp(1))
            }
            _ => "N/A".into(),
        },
        severity: enroll_sev,
    });

    // 8. Data Monitoring Committee (DMC)
    diffs.push(ProtocolPredicateDiff {
        dimension: "DMC Oversight".into(),
        early_value: format_opt_bool(early.has_dmc),
        pivotal_value: format_opt_bool(pivotal.has_dmc),
        shift_label: match (early.has_dmc, pivotal.has_dmc) {
            (_, Some(true)) => "DMC active".into(),
            (_, Some(false)) => "No DMC".into(),
            _ => "Unspecified".into(),
        },
        severity: ForensicsSeverity::Info,
    });

    // Score & Tier
    let mut score = Decimal::ZERO;
    for flag in &flags {
        score += match flag.severity {
            ForensicsSeverity::Critical => dec!(25),
            ForensicsSeverity::Warning => dec!(12),
            ForensicsSeverity::Info => dec!(4),
        };
    }
    let translation_risk_score = score.clamp(Decimal::ZERO, dec!(100)).round_dp(1);
    let risk_tier = if translation_risk_score >= dec!(50) {
        RiskTier::High
    } else if translation_risk_score >= dec!(22) {
        RiskTier::Moderate
    } else {
        RiskTier::Low
    };

    let crit_count = flags
        .iter()
        .filter(|f| f.severity == ForensicsSeverity::Critical)
        .count();
    let warn_count = flags
        .iter()
        .filter(|f| f.severity == ForensicsSeverity::Warning)
        .count();
    let summary = if flags.is_empty() {
        format!(
            "{} -> {}: protocol design closely aligned (translation risk {}/100, {}).",
            early.nct_id, pivotal.nct_id, translation_risk_score, risk_tier
        )
    } else {
        format!(
            "{} -> {}: {} critical, {} warning drift flag(s) (translation risk {}/100, {}).",
            early.nct_id, pivotal.nct_id, crit_count, warn_count, translation_risk_score, risk_tier
        )
    };

    ProtocolCrossExamResult {
        id: None,
        early_trial_id: early_trial.id,
        pivotal_trial_id: pivotal_trial.id,
        early,
        pivotal,
        translation_risk_score,
        risk_tier,
        predicate_diffs: diffs,
        flags,
        summary,
        created_at: now,
    }
}

fn format_prior_lines(min: Option<u8>, max: Option<u8>) -> String {
    match (min, max) {
        (Some(lo), Some(hi)) if lo == hi => format!("{lo} line(s)"),
        (Some(lo), Some(hi)) => format!("{lo}–{hi} lines"),
        (Some(lo), None) => format!(">={lo} lines"),
        (None, Some(0)) => "0 (naive)".into(),
        (None, Some(hi)) => format!("<={hi} lines"),
        (None, None) => "—".into(),
    }
}

fn format_age_range(min: Option<Decimal>, max: Option<Decimal>) -> String {
    match (min, max) {
        (Some(lo), Some(hi)) => format!("{lo}–{hi}y"),
        (Some(lo), None) => format!(">={lo}y"),
        (None, Some(hi)) => format!("<={hi}y"),
        (None, None) => "—".into(),
    }
}

fn format_geo(share: Option<Decimal>, countries: usize) -> String {
    match (share, countries) {
        (Some(s), c) if c > 0 => format!("{s}% ({c} ctry)"),
        (Some(s), _) => format!("{s}%"),
        (None, c) if c > 0 => format!("{c} ctry"),
        _ => "—".into(),
    }
}

fn format_opt_bool(v: Option<bool>) -> String {
    match v {
        Some(true) => "Yes".into(),
        Some(false) => "No".into(),
        None => "—".into(),
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::research::{TrialArmGroup, TrialOutcome};
    use crate::ids::{AssetId, ClinicalTrialId};

    fn make_trial(
        nct_id: &str,
        phase: &str,
        enrollment: i64,
        protocol: TrialProtocolDetails,
    ) -> ClinicalTrial {
        let now = Utc::now();
        ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: AssetId::new(),
            program_id: None,
            nct_id: nct_id.into(),
            brief_title: format!("Study {nct_id}"),
            phase: phase.into(),
            overall_status: "RECRUITING".into(),
            conditions: vec!["NSCLC".into()],
            interventions: vec!["Drug X".into()],
            enrollment: Some(enrollment),
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: Some(protocol),
            endpoint_hardness_override: None,
            source: "clinicaltrials_gov".into(),
            external_id: Some(nct_id.into()),
            last_synced_at: Some(now),
            notes: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn fingerprint_extracts_sections_ecog_biomarkers_and_timeframe() {
        let trial = make_trial(
            "NCT01111111",
            "Phase 2",
            45,
            TrialProtocolDetails {
                eligibility_min_age: Some("18 Years".into()),
                eligibility_max_age: Some("75 Years".into()),
                eligibility_criteria: Some(
                    "Inclusion Criteria:\n\
                     - Histologically confirmed NSCLC with PD-L1 >= 50% and KRAS G12C mutation\n\
                     - ECOG performance status 0-1\n\
                     - 1 to 2 prior lines of systemic therapy\n\
                     - ALT and AST <= 2.5 x ULN\n\
                     Exclusion Criteria:\n\
                     - Brain metastases\n\
                     - QTcF > 470 ms"
                        .into(),
                ),
                primary_outcomes: vec![TrialOutcome {
                    measure: "Objective Response Rate (ORR) per RECIST 1.1".into(),
                    time_frame: Some("Up to 24 weeks".into()),
                    description: None,
                }],
                arm_groups: vec![TrialArmGroup {
                    label: "Drug X".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    description: None,
                    intervention_names: vec!["Drug X".into()],
                }],
                countries: vec!["United States".into(), "Germany".into()],
                us_eu_site_share_pct: Some(dec!(100.0)),
                has_dmc: Some(false),
                ..Default::default()
            },
        );

        let fp = extract_protocol_fingerprint(&trial);
        assert_eq!(fp.min_age_years, Some(dec!(18.0)));
        assert_eq!(fp.max_age_years, Some(dec!(75.0)));
        assert_eq!(fp.ecog_max, Some(1));
        assert_eq!(fp.prior_lines_min, Some(1));
        assert_eq!(fp.prior_lines_max, Some(2));
        assert_eq!(fp.primary_timeframe_weeks, Some(dec!(24.0)));
        assert_eq!(fp.comparator_type, "single_arm");
        assert!(fp.biomarker_tokens.contains(&"PD-L1".to_string()));
        assert!(fp.biomarker_tokens.contains(&"KRAS".to_string()));
        assert!(!fp.lab_thresholds.is_empty());
        assert_eq!(fp.inclusion_clauses.len(), 4);
        assert_eq!(fp.exclusion_clauses.len(), 2);
    }

    #[test]
    fn cross_exam_detects_full_suite_of_phase2_to_phase3_redlines() {
        let early = make_trial(
            "NCT02000001",
            "Phase 2",
            40,
            TrialProtocolDetails {
                eligibility_criteria: Some(
                    "Inclusion Criteria:\n- PD-L1 >= 50%\n- ECOG 0-1\n- 1 to 2 prior lines\nExclusion Criteria:\n- Active CNS disease".into(),
                ),
                primary_outcomes: vec![TrialOutcome {
                    measure: "Objective Response Rate (ORR)".into(),
                    time_frame: Some("24 weeks".into()),
                    description: None,
                }],
                arm_groups: vec![TrialArmGroup {
                    label: "Drug X".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    description: None,
                    intervention_names: vec![],
                }],
                countries: vec!["United States".into(), "France".into()],
                us_eu_site_share_pct: Some(dec!(90.0)),
                has_dmc: Some(false),
                ..Default::default()
            },
        );

        let pivotal = make_trial(
            "NCT03000002",
            "Phase 3",
            450,
            TrialProtocolDetails {
                eligibility_criteria: Some(
                    "Inclusion Criteria:\n- All-comers NSCLC\n- ECOG 0-2\n- 1 to 4 prior lines\nExclusion Criteria:\n- Active CNS disease".into(),
                ),
                primary_outcomes: vec![TrialOutcome {
                    measure: "Overall Survival (OS)".into(),
                    time_frame: Some("24 months".into()),
                    description: None,
                }],
                arm_groups: vec![
                    TrialArmGroup {
                        label: "Drug X".into(),
                        arm_type: Some("EXPERIMENTAL".into()),
                        description: None,
                        intervention_names: vec![],
                    },
                    TrialArmGroup {
                        label: "Docetaxel".into(),
                        arm_type: Some("ACTIVE_COMPARATOR".into()),
                        description: None,
                        intervention_names: vec![],
                    },
                ],
                countries: vec![
                    "United States".into(),
                    "China".into(),
                    "India".into(),
                    "Brazil".into(),
                    "Poland".into(),
                ],
                us_eu_site_share_pct: Some(dec!(35.0)),
                has_dmc: Some(true),
                ..Default::default()
            },
        );

        let res = cross_examine_protocols(&early, &pivotal, Utc::now());
        assert_eq!(res.risk_tier, RiskTier::High);
        assert!(res.translation_risk_score >= dec!(75));

        let kinds: Vec<ProtocolDriftFlagKind> = res.flags.iter().map(|f| f.kind).collect();
        assert!(kinds.contains(&ProtocolDriftFlagKind::EndpointHardnessJump));
        assert!(kinds.contains(&ProtocolDriftFlagKind::TimeframeExtension));
        assert!(kinds.contains(&ProtocolDriftFlagKind::ComparatorUpgrade));
        assert!(kinds.contains(&ProtocolDriftFlagKind::BiomarkerEnrichmentShift));
        assert!(kinds.contains(&ProtocolDriftFlagKind::EligibilityBroadening));
        assert!(kinds.contains(&ProtocolDriftFlagKind::GeoMixDilution));
        assert!(kinds.contains(&ProtocolDriftFlagKind::SmallNOverfittingRisk));
    }
}
