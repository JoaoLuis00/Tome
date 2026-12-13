//! Phase 9C Feature #8 deterministic engine: Silent Conviction & Buildout Engine.
//!
//! Pure, stateless, deterministic Rust — zero I/O, zero LLM, `Decimal` math only.
//! Evaluates five non-public-guidance / operational-buildout pillars:
//! 1. Mid-Trial OLE / EAP Spawn Detector
//! 2. Pull-In + Upsize Divergence
//! 3. Academic IIT & Tier-1 Center Velocity
//! 4. Pre-Readout Commercial / CMC Hiring Buildout
//! 5. Late-Stage Polymorph / Formulation Patent Signal

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use rust_decimal::dec;

use crate::domain::silent_conviction::{
    AcademicVelocityAssessment, AcademicWorkRecord, ConvictionSignalCard, ConvictionTier,
    DivergenceClassification, ExtensionProgramKind, HiringBuildoutAssessment, JobFunctionCategory,
    JobPostingRecord, OleEapAssessment, OleEapSpawnEvent, PatentFilingRecord,
    PatentLockInAssessment, PatentSignalKind, PullInUpsizeAssessment, SignalCategory,
    SignalDirection, SignalProvenance, SilentConvictionInput, SilentConvictionReport,
    Tier1CenterHit, TrialDivergenceFinding, TrialRegistryRecord, TrialTrajectoryDelta,
};

// Pillar weights (sum = 1.00)
const WEIGHT_OLE_EAP: Decimal = dec!(0.25);
const WEIGHT_DIVERGENCE: Decimal = dec!(0.25);
const WEIGHT_HIRING: Decimal = dec!(0.20);
const WEIGHT_ACADEMIC: Decimal = dec!(0.15);
const WEIGHT_PATENT: Decimal = dec!(0.15);

const NEUTRAL_SCORE: Decimal = dec!(50);
const MIN_SCORE: Decimal = dec!(0);
const MAX_SCORE: Decimal = dec!(100);

/// Curated Tier-1 academic medical / oncology / translational research centers.
/// `(pattern_lowercase, canonical_display_name)`
const TIER1_CENTERS: &[(&str, &str)] = &[
    ("md anderson", "MD Anderson Cancer Center"),
    ("m.d. anderson", "MD Anderson Cancer Center"),
    ("memorial sloan kettering", "Memorial Sloan Kettering"),
    ("sloan-kettering", "Memorial Sloan Kettering"),
    ("mskcc", "Memorial Sloan Kettering"),
    ("dana-farber", "Dana-Farber Cancer Institute"),
    ("dana farber", "Dana-Farber Cancer Institute"),
    ("mayo clinic", "Mayo Clinic"),
    ("stanford", "Stanford University"),
    ("johns hopkins", "Johns Hopkins"),
    ("sidney kimmel", "Johns Hopkins"),
    ("ucsf", "UCSF"),
    ("university of california, san francisco", "UCSF"),
    ("university of california san francisco", "UCSF"),
    ("massachusetts general", "Massachusetts General Hospital"),
    ("mass general", "Massachusetts General Hospital"),
    ("harvard medical", "Harvard Medical School"),
    ("brigham and women", "Brigham and Women's Hospital"),
    ("fred hutch", "Fred Hutchinson Cancer Center"),
    ("university of pennsylvania", "University of Pennsylvania"),
    ("penn medicine", "University of Pennsylvania"),
    ("abramson cancer", "University of Pennsylvania"),
    ("university of chicago", "University of Chicago"),
    ("columbia university", "Columbia University"),
    ("weill cornell", "Weill Cornell Medicine"),
    ("cleveland clinic", "Cleveland Clinic"),
    ("city of hope", "City of Hope"),
    ("gustave roussy", "Gustave Roussy"),
    ("royal marsden", "The Royal Marsden"),
    ("broad institute", "Broad Institute"),
    ("national cancer institute", "NIH / NCI"),
    ("national institutes of health", "NIH / NCI"),
];

fn clamp_score(score: Decimal) -> Decimal {
    score.clamp(MIN_SCORE, MAX_SCORE).round_dp(2)
}

fn direction_from_sub_score(sub_score: Decimal) -> SignalDirection {
    if sub_score >= dec!(60) {
        SignalDirection::Bullish
    } else if sub_score <= dec!(40) {
        SignalDirection::Bearish
    } else {
        SignalDirection::Neutral
    }
}

fn tier_from_score(score: Decimal) -> ConvictionTier {
    if score >= dec!(75) {
        ConvictionTier::BreakoutBuildout
    } else if score >= dec!(58) {
        ConvictionTier::QuietAccumulation
    } else if score >= dec!(38) {
        ConvictionTier::Neutral
    } else {
        ConvictionTier::RetrenchmentWarning
    }
}

/// Match an institution string to a canonical Tier-1 academic medical center.
#[must_use]
pub fn match_tier1_center(institution: &str) -> Option<&'static str> {
    let lower = institution.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    TIER1_CENTERS
        .iter()
        .find(|(pat, _)| lower.contains(pat))
        .map(|(_, canonical)| *canonical)
}

/// Deterministically classify a biotech job requisition into a functional bucket.
#[must_use]
pub fn classify_job_function(title: &str, department: Option<&str>) -> JobFunctionCategory {
    let combined = match department {
        Some(dept) if !dept.trim().is_empty() => {
            format!(
                "{} {}",
                title.trim().to_ascii_lowercase(),
                dept.trim().to_ascii_lowercase()
            )
        }
        _ => title.trim().to_ascii_lowercase(),
    };

    const COMMERCIAL_KEYWORDS: &[&str] = &[
        "commercial",
        "launch",
        "market access",
        "pricing",
        "reimbursement",
        "payer",
        "sales",
        "territory manager",
        "account executive",
        "account director",
        "brand director",
        "brand manager",
        "product marketing",
        "commercial operations",
        "patient services",
        "hub services",
        "field reimbursement",
        "trade and distribution",
        "managed markets",
        "national account",
    ];
    if COMMERCIAL_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return JobFunctionCategory::CommercialLaunch;
    }

    const CMC_KEYWORDS: &[&str] = &[
        "cmc",
        "chemistry, manufacturing",
        "chemistry manufacturing",
        "manufacturing",
        "process development",
        "process chemistry",
        "analytical development",
        "drug product",
        "drug substance",
        "formulation",
        "supply chain",
        "technical operations",
        "tech ops",
        "gmp",
        "cgmp",
        "quality assurance",
        "quality control",
        "qa/qc",
        "fill finish",
        "fill-finish",
        "bioprocess",
        "scale-up",
        "cdmo",
        "validation engineer",
    ];
    if CMC_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return JobFunctionCategory::CmcManufacturing;
    }

    const REG_MED_KEYWORDS: &[&str] = &[
        "medical science liaison",
        " msl",
        "msl ",
        "msl,",
        "msl-",
        "medical affairs",
        "regulatory affairs",
        "regulatory strategy",
        "regulatory operations",
        "pharmacovigilance",
        "drug safety",
        "medical director",
        "heor",
        "health economics",
        "medical information",
        "nda",
        "bla ",
        "submission lead",
    ];
    if combined == "msl" || REG_MED_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return JobFunctionCategory::RegulatoryMedicalAffairs;
    }

    const RD_KEYWORDS: &[&str] = &[
        "scientist",
        "research",
        "discovery",
        "biology",
        "pharmacology",
        "toxicology",
        "translational",
        "bioinformatics",
        "computational",
        "medicinal chemistry",
        "preclinical",
        "clinical trial",
        "clinical operations",
        "clinical development",
        "biostatistic",
        "immunology",
        "oncology",
        "assay",
    ];
    if RD_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return JobFunctionCategory::ResearchDevelopment;
    }

    JobFunctionCategory::GeneralAdmin
}

/// Deterministically classify a patent filing/grant for late-stage CMC lock-in signals.
#[must_use]
pub fn classify_patent_signal(title: &str, abstract_text: Option<&str>) -> PatentSignalKind {
    let combined = match abstract_text {
        Some(abs) if !abs.trim().is_empty() => {
            format!(
                "{} {}",
                title.trim().to_ascii_lowercase(),
                abs.trim().to_ascii_lowercase()
            )
        }
        _ => title.trim().to_ascii_lowercase(),
    };

    const POLYMORPH_KEYWORDS: &[&str] = &[
        "polymorph",
        "crystalline form",
        "crystal form",
        "solid form",
        "solid state form",
        "solid-state form",
        "x-ray powder diffraction",
        "xrpd",
        "hydrate form",
        "anhydrous form",
        "amorphous dispersion",
        "amorphous solid",
    ];
    if POLYMORPH_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return PatentSignalKind::PolymorphCrystalline;
    }

    const SALT_KEYWORDS: &[&str] = &[
        "co-crystal",
        "cocrystal",
        "pharmaceutically acceptable salt",
        "mesylate salt",
        "tosylate salt",
        "maleate salt",
        "fumarate salt",
        "succinate salt",
        "besylate salt",
        "tartrate salt",
        "hydrochloride salt",
        "salts thereof",
        "salt forms",
    ];
    if SALT_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return PatentSignalKind::SaltCocrystal;
    }

    const FORMULATION_KEYWORDS: &[&str] = &[
        "pharmaceutical formulation",
        "pharmaceutical composition",
        "dosage form",
        "dosing regimen",
        "oral formulation",
        "tablet formulation",
        "capsule formulation",
        "lyophilized formulation",
        "subcutaneous formulation",
        "liquid formulation",
        "extended-release",
        "extended release",
        "sustained release",
        "controlled release",
        "autoinjector",
        "pre-filled syringe",
        "drug delivery device",
    ];
    if FORMULATION_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return PatentSignalKind::FormulationDosing;
    }

    const PROCESS_KEYWORDS: &[&str] = &[
        "process for preparing",
        "process for the preparation",
        "method of manufacturing",
        "synthetic process",
        "large-scale synthesis",
        "purification process",
        "intermediates for",
        "scalable synthesis",
    ];
    if PROCESS_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return PatentSignalKind::ProcessChemistryCmc;
    }

    const COM_KEYWORDS: &[&str] = &[
        "compounds",
        "inhibitors of",
        "agonists of",
        "antagonists of",
        "antibodies binding",
        "monoclonal antibody",
        "conjugates",
        "methods of treating",
    ];
    if COM_KEYWORDS.iter().any(|k| combined.contains(k)) {
        return PatentSignalKind::CompositionOfMatter;
    }

    PatentSignalKind::Other
}

// ---------------------------------------------------------------------------
// Pillar 1: Mid-Trial OLE / EAP Spawn Detector
// ---------------------------------------------------------------------------

fn detect_extension_kind(trial: &TrialRegistryRecord) -> Option<ExtensionProgramKind> {
    let title = trial.title.to_ascii_lowercase();
    let study_type = trial
        .study_type
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    if study_type.contains("expanded_access")
        || study_type.contains("expanded access")
        || title.contains("expanded access")
        || title.contains("compassionate use")
        || title.contains("early access program")
        || title.contains("managed access")
        || title.contains("(eap)")
        || title.contains(" eap ")
    {
        return Some(ExtensionProgramKind::ExpandedAccessProgram);
    }

    if title.contains("open-label extension")
        || title.contains("open label extension")
        || title.contains("long-term extension")
        || title.contains("long term extension")
        || title.contains("extension study")
        || title.contains("(ole)")
        || title.contains(" ole ")
        || title.ends_with(" ole")
    {
        return Some(ExtensionProgramKind::OpenLabelExtension);
    }

    if title.contains("rollover")
        || title.contains("roll-over")
        || title.contains("long-term follow-up")
        || title.contains("long term follow-up")
    {
        return Some(ExtensionProgramKind::RolloverStudy);
    }

    None
}

fn is_inactive_or_cancelled_status(status: Option<&str>) -> bool {
    let s = status.unwrap_or("").trim().to_ascii_uppercase();
    matches!(
        s.as_str(),
        "TERMINATED" | "WITHDRAWN" | "SUSPENDED" | "NO_LONGER_AVAILABLE"
    )
}

/// Pillar 1: Detect mid-trial Open-Label Extension (OLE), Expanded Access Program
/// (EAP), or rollover studies spawned prior to parent pivotal readout.
#[must_use]
pub fn evaluate_ole_eap_spawns(
    trials: &[TrialRegistryRecord],
    pivotal_readout_date: Option<NaiveDate>,
) -> OleEapAssessment {
    // Index non-extension trials by NCT ID for explicit parent lookup
    let by_nct: BTreeMap<String, &TrialRegistryRecord> = trials
        .iter()
        .map(|t| (t.nct_id.trim().to_ascii_uppercase(), t))
        .collect();

    // Fallback parent readout date: explicit pivotal_readout_date, else latest
    // non-extension trial primary completion date.
    let fallback_parent: Option<(Option<String>, NaiveDate)> =
        pivotal_readout_date.map(|d| (None, d)).or_else(|| {
            trials
                .iter()
                .filter(|t| detect_extension_kind(t).is_none())
                .filter_map(|t| {
                    t.primary_completion_date
                        .map(|d| (Some(t.nct_id.clone()), d))
                })
                .max_by_key(|(_, d)| *d)
        });

    let mut events = Vec::new();
    let mut pre_readout_count: u32 = 0;
    let mut eap_pre_readout = false;
    let mut max_lead_days: i64 = 0;

    for trial in trials {
        if is_inactive_or_cancelled_status(trial.status.as_deref()) {
            continue;
        }
        let Some(kind) = detect_extension_kind(trial) else {
            continue;
        };

        let spawn_date = trial.first_posted_date.or(trial.start_date);
        let (parent_nct_id, parent_pcd) = if let Some(parent_id) = &trial.linked_parent_nct_id {
            let norm = parent_id.trim().to_ascii_uppercase();
            let pcd = by_nct
                .get(&norm)
                .and_then(|p| p.primary_completion_date)
                .or(pivotal_readout_date);
            (Some(norm), pcd)
        } else if let Some((ref fallback_id, d)) = fallback_parent {
            (fallback_id.clone(), Some(d))
        } else {
            (None, None)
        };

        let days_before_readout = match (spawn_date, parent_pcd) {
            (Some(sd), Some(pcd)) => Some((pcd - sd).num_days()),
            _ => None,
        };

        let is_pre_readout = days_before_readout.is_some_and(|days| days > 0);
        if is_pre_readout {
            pre_readout_count += 1;
            if kind == ExtensionProgramKind::ExpandedAccessProgram {
                eap_pre_readout = true;
            }
            if let Some(days) = days_before_readout {
                max_lead_days = max_lead_days.max(days);
            }
        }

        let rationale = match days_before_readout {
            Some(days) if days > 0 => format!(
                "{} ({}) spawned {} days before primary readout — signals internal confidence in ongoing efficacy/tolerability.",
                kind.label(),
                trial.nct_id,
                days
            ),
            Some(days) => format!(
                "{} ({}) posted {} days after primary completion date (post-readout extension).",
                kind.label(),
                trial.nct_id,
                days.abs()
            ),
            None => format!(
                "{} ({}) detected without complete spawn/readout dates for lead-time verification.",
                kind.label(),
                trial.nct_id
            ),
        };

        events.push(OleEapSpawnEvent {
            nct_id: trial.nct_id.clone(),
            kind,
            parent_nct_id,
            spawn_date,
            parent_primary_completion_date: parent_pcd,
            days_before_readout,
            rationale,
        });
    }

    let total_extension_count = events.len() as u32;
    let sub_score = if pre_readout_count >= 2 {
        let mut s = dec!(92);
        if eap_pre_readout {
            s += dec!(4);
        }
        if max_lead_days >= 90 {
            s += dec!(4);
        }
        clamp_score(s)
    } else if pre_readout_count == 1 {
        let mut s = dec!(80);
        if eap_pre_readout {
            s += dec!(6);
        }
        if max_lead_days >= 60 {
            s += dec!(4);
        }
        clamp_score(s)
    } else if total_extension_count > 0 {
        let extra = Decimal::from((total_extension_count - 1).min(2)) * dec!(4);
        clamp_score(dec!(62) + extra)
    } else {
        NEUTRAL_SCORE
    };

    OleEapAssessment {
        spawn_detected: total_extension_count > 0,
        pre_readout_spawn_count: pre_readout_count,
        total_extension_count,
        events,
        sub_score,
    }
}

// ---------------------------------------------------------------------------
// Pillar 2: Pull-In + Upsize Divergence
// ---------------------------------------------------------------------------

fn phase_rank(phase: Option<&str>) -> Option<u8> {
    let p = phase?.trim().to_ascii_uppercase().replace([' ', '-'], "");
    if p.contains("PHASE3") && p.contains("PHASE2") || p.contains("2/3") {
        Some(4)
    } else if p.contains("PHASE3") || p == "3" || p == "III" {
        Some(5)
    } else if p.contains("PHASE2") && p.contains("PHASE1") || p.contains("1/2") {
        Some(2)
    } else if p.contains("PHASE2") || p == "2" || p == "II" {
        Some(3)
    } else if p.contains("PHASE1") || p == "1" || p == "I" {
        Some(1)
    } else {
        None
    }
}

/// Pillar 2: Detect simultaneous primary completion date pull-in + enrollment
/// upsize (or Phase 2 -> 2/3 expansion) vs. bearish push-out + downsize.
#[must_use]
pub fn evaluate_pull_in_upsize(deltas: &[TrialTrajectoryDelta]) -> PullInUpsizeAssessment {
    if deltas.is_empty() {
        return PullInUpsizeAssessment {
            overall_classification: DivergenceClassification::Neutral,
            bullish_divergences: 0,
            bearish_divergences: 0,
            findings: Vec::new(),
            sub_score: NEUTRAL_SCORE,
        };
    }

    let mut findings = Vec::with_capacity(deltas.len());
    let mut score_sum = Decimal::ZERO;
    let mut bullish_divergences: u32 = 0;
    let mut bearish_divergences: u32 = 0;
    let mut has_bullish_pull_in_upsize = false;
    let mut has_bullish_phase_expansion = false;
    let mut has_bearish_push_out_downsize = false;
    let mut has_bullish_single = false;
    let mut has_bearish_single = false;
    let mut has_mixed = false;

    for delta in deltas {
        let date_shift_days = match (
            delta.previous_primary_completion,
            delta.current_primary_completion,
        ) {
            (Some(prev), Some(curr)) => Some((curr - prev).num_days()),
            _ => None,
        };

        let (enrollment_delta, enrollment_delta_pct) =
            match (delta.previous_enrollment, delta.current_enrollment) {
                (Some(prev), Some(curr)) if prev > 0 => {
                    let diff = i64::from(curr) - i64::from(prev);
                    let pct = (Decimal::from(diff) * dec!(100) / Decimal::from(prev)).round_dp(2);
                    (Some(diff), Some(pct))
                }
                (Some(prev), Some(curr)) => (Some(i64::from(curr) - i64::from(prev)), None),
                _ => (None, None),
            };

        let phase_expanded = match (
            phase_rank(delta.previous_phase.as_deref()),
            phase_rank(delta.current_phase.as_deref()),
        ) {
            (Some(prev), Some(curr)) => curr > prev,
            _ => false,
        };

        let pulled_in = date_shift_days.is_some_and(|d| d <= -30);
        let pushed_out = date_shift_days.is_some_and(|d| d >= 45);
        let upsized = enrollment_delta_pct.is_some_and(|p| p >= dec!(10))
            || enrollment_delta.is_some_and(|d| d >= 20);
        let downsized = enrollment_delta_pct.is_some_and(|p| p <= dec!(-10))
            || enrollment_delta.is_some_and(|d| d <= -20);

        let (classification, finding_score, rationale) = if pulled_in && (upsized || phase_expanded)
        {
            bullish_divergences += 1;
            has_bullish_pull_in_upsize = true;
            let mut s = dec!(92);
            if date_shift_days.is_some_and(|d| d <= -90)
                && enrollment_delta_pct.is_some_and(|p| p >= dec!(20))
            {
                s += dec!(6);
            }
            (
                DivergenceClassification::BullishPullInUpsize,
                clamp_score(s),
                format!(
                    "{} pulled primary completion in by {} days while expanding enrollment/scope — strong operational acceleration.",
                    delta.nct_id,
                    date_shift_days.unwrap_or(0).abs()
                ),
            )
        } else if pushed_out && downsized {
            bearish_divergences += 1;
            has_bearish_push_out_downsize = true;
            let mut s = dec!(14);
            if date_shift_days.is_some_and(|d| d >= 120)
                && enrollment_delta_pct.is_some_and(|p| p <= dec!(-20))
            {
                s -= dec!(6);
            }
            (
                DivergenceClassification::BearishPushOutDownsize,
                clamp_score(s),
                format!(
                    "{} pushed primary completion out by {} days while cutting enrollment — retrenchment / enrollment-difficulty warning.",
                    delta.nct_id,
                    date_shift_days.unwrap_or(0)
                ),
            )
        } else if phase_expanded && !pushed_out && !downsized {
            bullish_divergences += 1;
            has_bullish_phase_expansion = true;
            (
                DivergenceClassification::BullishPhaseExpansion,
                dec!(84),
                format!(
                    "{} expanded trial phase ({} -> {}) without timeline slippage.",
                    delta.nct_id,
                    delta.previous_phase.as_deref().unwrap_or("prior"),
                    delta.current_phase.as_deref().unwrap_or("current")
                ),
            )
        } else if (pulled_in && downsized)
            || (pushed_out && upsized)
            || (phase_expanded && (pushed_out || downsized))
        {
            has_mixed = true;
            (
                DivergenceClassification::MixedSignal,
                dec!(48),
                format!(
                    "{} shows mixed trajectory adjustments (timeline vs. enrollment/phase moving in opposite directions).",
                    delta.nct_id
                ),
            )
        } else if pulled_in || upsized {
            bullish_divergences += 1;
            has_bullish_single = true;
            (
                DivergenceClassification::BullishSingleSignal,
                dec!(68),
                format!(
                    "{} shows a single bullish operational adjustment ({}).",
                    delta.nct_id,
                    if pulled_in {
                        "timeline pull-in"
                    } else {
                        "enrollment upsize"
                    }
                ),
            )
        } else if pushed_out || downsized {
            bearish_divergences += 1;
            has_bearish_single = true;
            (
                DivergenceClassification::BearishSingleSignal,
                dec!(32),
                format!(
                    "{} shows a single bearish operational adjustment ({}).",
                    delta.nct_id,
                    if pushed_out {
                        "timeline push-out"
                    } else {
                        "enrollment downsize"
                    }
                ),
            )
        } else {
            (
                DivergenceClassification::Neutral,
                NEUTRAL_SCORE,
                format!(
                    "{} has no material primary completion or enrollment divergence.",
                    delta.nct_id
                ),
            )
        };

        score_sum += finding_score;
        findings.push(TrialDivergenceFinding {
            nct_id: delta.nct_id.clone(),
            date_shift_days,
            enrollment_delta,
            enrollment_delta_pct,
            phase_expanded,
            classification,
            rationale,
        });
    }

    let sub_score = clamp_score(score_sum / Decimal::from(findings.len() as u64));

    let overall_classification = match (
        has_bullish_pull_in_upsize,
        has_bearish_push_out_downsize,
        has_bullish_phase_expansion,
        has_bullish_single,
        has_bearish_single,
        has_mixed,
    ) {
        (true, true, _, _, _, _) => DivergenceClassification::MixedSignal,
        (true, false, _, _, _, _) => DivergenceClassification::BullishPullInUpsize,
        (false, true, _, _, _, _) => DivergenceClassification::BearishPushOutDownsize,
        (false, false, true, _, false, _) => DivergenceClassification::BullishPhaseExpansion,
        (false, false, true, _, true, _) => DivergenceClassification::MixedSignal,
        (false, false, false, true, true, _) => DivergenceClassification::MixedSignal,
        (false, false, false, true, false, _) => DivergenceClassification::BullishSingleSignal,
        (false, false, false, false, true, _) => DivergenceClassification::BearishSingleSignal,
        (false, false, false, false, false, true) => DivergenceClassification::MixedSignal,
        (false, false, false, false, false, false) => DivergenceClassification::Neutral,
    };

    PullInUpsizeAssessment {
        overall_classification,
        bullish_divergences,
        bearish_divergences,
        findings,
        sub_score,
    }
}

// ---------------------------------------------------------------------------
// Pillar 3: Academic IIT & Tier-1 Center Velocity
// ---------------------------------------------------------------------------

fn is_academic_sponsor(trial: &TrialRegistryRecord, primary_sponsor: &str) -> bool {
    if trial.is_investigator_initiated {
        return true;
    }
    let trial_sponsor = trial.sponsor.trim().to_ascii_lowercase();
    let main_sponsor = primary_sponsor.trim().to_ascii_lowercase();
    if trial_sponsor.is_empty() || (!main_sponsor.is_empty() && trial_sponsor == main_sponsor) {
        return false;
    }
    match_tier1_center(&trial.sponsor).is_some()
        || trial_sponsor.contains("university")
        || trial_sponsor.contains("hospital")
        || trial_sponsor.contains("cancer center")
        || trial_sponsor.contains("medical center")
        || trial_sponsor.contains("institute")
}

/// Pillar 3: Score independent investigator-initiated trials (IITs), Tier-1
/// center clustering, and 12-month academic publication velocity.
#[must_use]
pub fn evaluate_academic_velocity(
    trials: &[TrialRegistryRecord],
    works: &[AcademicWorkRecord],
    sponsor_name: &str,
    as_of_date: NaiveDate,
) -> AcademicVelocityAssessment {
    let mut center_map: BTreeMap<&'static str, (u32, u32)> = BTreeMap::new();
    let mut iit_trial_count: u32 = 0;

    for trial in trials {
        if is_inactive_or_cancelled_status(trial.status.as_deref()) {
            continue;
        }
        let is_iit = is_academic_sponsor(trial, sponsor_name);
        if is_iit {
            iit_trial_count += 1;
            let mut matched_in_trial = std::collections::BTreeSet::new();
            if let Some(center) = match_tier1_center(&trial.sponsor) {
                matched_in_trial.insert(center);
            }
            for inst in &trial.lead_institutions {
                if let Some(center) = match_tier1_center(inst) {
                    matched_in_trial.insert(center);
                }
            }
            for center in matched_in_trial {
                center_map.entry(center).or_insert((0, 0)).0 += 1;
            }
        }
    }

    let mut recent_works_12m: u32 = 0;
    let mut prior_works_12m: u32 = 0;
    let current_year = as_of_date
        .format("%Y")
        .to_string()
        .parse::<i32>()
        .unwrap_or(2026);

    for work in works {
        let is_recent = if let Some(d) = work.publication_date {
            let age_days = (as_of_date - d).num_days();
            (0..=365).contains(&age_days)
        } else {
            work.publication_year == Some(current_year)
        };
        let is_prior = if let Some(d) = work.publication_date {
            let age_days = (as_of_date - d).num_days();
            (366..=730).contains(&age_days)
        } else {
            work.publication_year == Some(current_year - 1)
        };

        if is_recent {
            recent_works_12m += 1;
        } else if is_prior {
            prior_works_12m += 1;
        }

        let mut matched_in_work = std::collections::BTreeSet::new();
        for inst in &work.institutions {
            if let Some(center) = match_tier1_center(inst) {
                matched_in_work.insert(center);
            }
        }
        for center in matched_in_work {
            center_map.entry(center).or_insert((0, 0)).1 += 1;
        }
    }

    let velocity_ratio = if prior_works_12m > 0 {
        Some((Decimal::from(recent_works_12m) / Decimal::from(prior_works_12m)).round_dp(2))
    } else {
        None
    };

    let mut tier1_hits: Vec<Tier1CenterHit> = center_map
        .into_iter()
        .map(|(canonical, (iit_count, work_count))| Tier1CenterHit {
            canonical_center: canonical.to_string(),
            iit_trial_count: iit_count,
            academic_work_count: work_count,
        })
        .collect();
    tier1_hits.sort_by(|a, b| {
        (b.iit_trial_count + b.academic_work_count)
            .cmp(&(a.iit_trial_count + a.academic_work_count))
            .then_with(|| a.canonical_center.cmp(&b.canonical_center))
    });

    let distinct_tier1_centers = tier1_hits.len() as u32;

    let sub_score = if iit_trial_count == 0 && works.is_empty() {
        NEUTRAL_SCORE
    } else {
        let mut s = NEUTRAL_SCORE;
        s += Decimal::from(iit_trial_count.min(3)) * dec!(8);
        s += Decimal::from(distinct_tier1_centers.min(4)) * dec!(5);

        if let Some(ratio) = velocity_ratio {
            if ratio >= dec!(2) && recent_works_12m >= 2 {
                s += dec!(12);
            } else if ratio >= dec!(1.25) {
                s += dec!(6);
            } else if ratio <= dec!(0.5) && prior_works_12m >= 3 {
                s -= dec!(10);
            }
        } else if recent_works_12m >= 2 {
            s += dec!(8);
        } else if recent_works_12m == 1 {
            s += dec!(3);
        }

        clamp_score(s)
    };

    AcademicVelocityAssessment {
        iit_trial_count,
        recent_works_12m,
        prior_works_12m,
        velocity_ratio,
        distinct_tier1_centers,
        tier1_hits,
        sub_score,
    }
}

// ---------------------------------------------------------------------------
// Pillar 4: Pre-Readout Commercial / CMC Hiring Buildout
// ---------------------------------------------------------------------------

/// Pillar 4: Compute commercial/launch/MSL/market-access/CMC job share and
/// hiring velocity ahead of pivotal readout.
#[must_use]
pub fn evaluate_hiring_buildout(
    postings: &[JobPostingRecord],
    as_of_date: NaiveDate,
    pivotal_readout_date: Option<NaiveDate>,
) -> HiringBuildoutAssessment {
    let days_to_pivotal_readout = pivotal_readout_date.map(|d| (d - as_of_date).num_days());
    let is_pre_readout_window = days_to_pivotal_readout.is_some_and(|d| (1..=365).contains(&d));

    let total_open_roles = postings.len() as u32;
    if total_open_roles == 0 {
        return HiringBuildoutAssessment {
            total_open_roles: 0,
            commercial_launch_roles: 0,
            cmc_manufacturing_roles: 0,
            regulatory_med_affairs_roles: 0,
            rd_roles: 0,
            commercial_cmc_share_pct: Decimal::ZERO,
            recent_90d_commercial_cmc_roles: 0,
            days_to_pivotal_readout,
            is_pre_readout_window,
            sub_score: NEUTRAL_SCORE,
        };
    }

    let mut commercial_launch_roles: u32 = 0;
    let mut cmc_manufacturing_roles: u32 = 0;
    let mut regulatory_med_affairs_roles: u32 = 0;
    let mut rd_roles: u32 = 0;
    let mut recent_90d_commercial_cmc_roles: u32 = 0;

    for job in postings {
        let is_launch_readiness = match job.category {
            JobFunctionCategory::CommercialLaunch => {
                commercial_launch_roles += 1;
                true
            }
            JobFunctionCategory::CmcManufacturing => {
                cmc_manufacturing_roles += 1;
                true
            }
            JobFunctionCategory::RegulatoryMedicalAffairs => {
                regulatory_med_affairs_roles += 1;
                true
            }
            JobFunctionCategory::ResearchDevelopment => {
                rd_roles += 1;
                false
            }
            JobFunctionCategory::GeneralAdmin => false,
        };

        if is_launch_readiness && let Some(posted) = job.posted_date {
            let age_days = (as_of_date - posted).num_days();
            if (0..=90).contains(&age_days) {
                recent_90d_commercial_cmc_roles += 1;
            }
        }
    }

    let launch_readiness_roles =
        commercial_launch_roles + cmc_manufacturing_roles + regulatory_med_affairs_roles;
    let commercial_cmc_share_pct = (Decimal::from(launch_readiness_roles) * dec!(100)
        / Decimal::from(total_open_roles))
    .round_dp(2);

    let mut s = NEUTRAL_SCORE;
    if commercial_cmc_share_pct >= dec!(50) {
        s += dec!(22);
    } else if commercial_cmc_share_pct >= dec!(35) {
        s += dec!(15);
    } else if commercial_cmc_share_pct >= dec!(20) {
        s += dec!(8);
    } else if commercial_cmc_share_pct < dec!(10) && total_open_roles >= 5 && is_pre_readout_window
    {
        s -= dec!(12);
    }

    // Dual commercial + CMC hiring synergy
    if commercial_launch_roles >= 2 && cmc_manufacturing_roles >= 1 {
        s += dec!(10);
    }

    // Recent 90-day velocity
    if recent_90d_commercial_cmc_roles >= 5 {
        s += dec!(10);
    } else if recent_90d_commercial_cmc_roles >= 2 {
        s += dec!(5);
    }

    // Pre-readout timing amplification
    if is_pre_readout_window && commercial_cmc_share_pct >= dec!(25) {
        s += dec!(8);
    }

    HiringBuildoutAssessment {
        total_open_roles,
        commercial_launch_roles,
        cmc_manufacturing_roles,
        regulatory_med_affairs_roles,
        rd_roles,
        commercial_cmc_share_pct,
        recent_90d_commercial_cmc_roles,
        days_to_pivotal_readout,
        is_pre_readout_window,
        sub_score: clamp_score(s),
    }
}

// ---------------------------------------------------------------------------
// Pillar 5: Late-Stage Polymorph / Formulation Patent Signal
// ---------------------------------------------------------------------------

/// Pillar 5: Score crystalline/polymorph/formulation/dosing/salt patent filings
/// that signal internal late-stage CMC lock-in.
#[must_use]
pub fn evaluate_patent_lockin(
    patents: &[PatentFilingRecord],
    as_of_date: NaiveDate,
) -> PatentLockInAssessment {
    let total_patents_reviewed = patents.len() as u32;
    if total_patents_reviewed == 0 {
        return PatentLockInAssessment {
            total_patents_reviewed: 0,
            polymorph_crystalline_count: 0,
            formulation_dosing_count: 0,
            salt_cocrystal_count: 0,
            process_cmc_count: 0,
            recent_24m_cmc_lockin_count: 0,
            sub_score: NEUTRAL_SCORE,
        };
    }

    let mut polymorph_crystalline_count: u32 = 0;
    let mut formulation_dosing_count: u32 = 0;
    let mut salt_cocrystal_count: u32 = 0;
    let mut process_cmc_count: u32 = 0;
    let mut recent_24m_cmc_lockin_count: u32 = 0;

    for patent in patents {
        match patent.kind {
            PatentSignalKind::PolymorphCrystalline => polymorph_crystalline_count += 1,
            PatentSignalKind::FormulationDosing => formulation_dosing_count += 1,
            PatentSignalKind::SaltCocrystal => salt_cocrystal_count += 1,
            PatentSignalKind::ProcessChemistryCmc => process_cmc_count += 1,
            PatentSignalKind::CompositionOfMatter | PatentSignalKind::Other => {}
        }

        if patent.kind.is_late_stage_cmc_lockin()
            && let Some(date) = patent.filing_date.or(patent.grant_date)
        {
            let age_days = (as_of_date - date).num_days();
            if (0..=730).contains(&age_days) {
                recent_24m_cmc_lockin_count += 1;
            }
        }
    }

    let mut s = NEUTRAL_SCORE;
    if polymorph_crystalline_count > 0 {
        s += dec!(14) + Decimal::from((polymorph_crystalline_count - 1).min(2)) * dec!(6);
    }
    if salt_cocrystal_count > 0 {
        s += Decimal::from(salt_cocrystal_count.min(2)) * dec!(8);
    }
    if formulation_dosing_count > 0 {
        s += dec!(8) + Decimal::from((formulation_dosing_count - 1).min(2)) * dec!(4);
    }
    if process_cmc_count > 0 {
        s += Decimal::from(process_cmc_count.min(2)) * dec!(6);
    }
    if recent_24m_cmc_lockin_count >= 2 {
        s += dec!(10);
    } else if recent_24m_cmc_lockin_count == 1 {
        s += dec!(6);
    }

    PatentLockInAssessment {
        total_patents_reviewed,
        polymorph_crystalline_count,
        formulation_dosing_count,
        salt_cocrystal_count,
        process_cmc_count,
        recent_24m_cmc_lockin_count,
        sub_score: clamp_score(s),
    }
}

// ---------------------------------------------------------------------------
// Composite Synthesis
// ---------------------------------------------------------------------------

/// Evaluate all five silent conviction & buildout pillars and synthesize a
/// composite `0..=100` `Decimal` score, [`ConvictionTier`], and provenance-backed
/// signal cards.
#[must_use]
pub fn evaluate_silent_conviction(input: &SilentConvictionInput) -> SilentConvictionReport {
    let ole_eap = evaluate_ole_eap_spawns(&input.trials, input.pivotal_readout_date);
    let divergence = evaluate_pull_in_upsize(&input.trial_deltas);
    let academic = evaluate_academic_velocity(
        &input.trials,
        &input.academic_works,
        &input.sponsor_name,
        input.as_of_date,
    );
    let hiring = evaluate_hiring_buildout(
        &input.job_postings,
        input.as_of_date,
        input.pivotal_readout_date,
    );
    let patent = evaluate_patent_lockin(&input.patents, input.as_of_date);

    // Weighted composite score
    let mut composite = ole_eap.sub_score * WEIGHT_OLE_EAP
        + divergence.sub_score * WEIGHT_DIVERGENCE
        + hiring.sub_score * WEIGHT_HIRING
        + academic.sub_score * WEIGHT_ACADEMIC
        + patent.sub_score * WEIGHT_PATENT;

    let sub_scores = [
        ole_eap.sub_score,
        divergence.sub_score,
        hiring.sub_score,
        academic.sub_score,
        patent.sub_score,
    ];
    let strong_bullish_pillars = sub_scores.iter().filter(|&&s| s >= dec!(70)).count();
    let bearish_pillars = sub_scores.iter().filter(|&&s| s < dec!(40)).count();

    // Multi-pillar convergence bonus when independent buildout signals align
    if strong_bullish_pillars >= 4 && bearish_pillars == 0 {
        composite += dec!(8);
    } else if strong_bullish_pillars >= 3 && bearish_pillars == 0 {
        composite += dec!(5);
    }

    // Hard retrenchment penalty when push-out + downsize occurs with no OLE/EAP offset
    if divergence.overall_classification == DivergenceClassification::BearishPushOutDownsize
        && ole_eap.pre_readout_spawn_count == 0
    {
        composite -= dec!(8);
    }

    let conviction_score = clamp_score(composite);
    let tier = tier_from_score(conviction_score);

    // Build structured signal cards with provenance
    let ole_card = ConvictionSignalCard {
        category: SignalCategory::OleEapSpawn,
        direction: direction_from_sub_score(ole_eap.sub_score),
        title: if ole_eap.pre_readout_spawn_count > 0 {
            format!(
                "{} pre-readout OLE/EAP spawn(s) detected",
                ole_eap.pre_readout_spawn_count
            )
        } else if ole_eap.total_extension_count > 0 {
            format!(
                "{} extension study record(s) (post-readout or undated)",
                ole_eap.total_extension_count
            )
        } else {
            "No OLE or EAP spawn detected".to_string()
        },
        summary: ole_eap
            .events
            .first()
            .map(|e| e.rationale.clone())
            .unwrap_or_else(|| {
                "No active open-label extension or expanded access program found in registry inputs."
                    .to_string()
            }),
        sub_score: ole_eap.sub_score,
        weight: WEIGHT_OLE_EAP,
        score_delta: ((ole_eap.sub_score - NEUTRAL_SCORE) * WEIGHT_OLE_EAP).round_dp(2),
        evidence_count: ole_eap.total_extension_count,
        provenance: ole_eap
            .events
            .iter()
            .take(5)
            .map(|ev| SignalProvenance {
                source: "clinicaltrials.gov".to_string(),
                reference_id: Some(ev.nct_id.clone()),
                url: Some(format!("https://clinicaltrials.gov/study/{}", ev.nct_id)),
                observed_date: ev.spawn_date,
                detail: ev.rationale.clone(),
            })
            .collect(),
    };

    let divergence_card = ConvictionSignalCard {
        category: SignalCategory::PullInUpsizeDivergence,
        direction: direction_from_sub_score(divergence.sub_score),
        title: divergence.overall_classification.label().to_string(),
        summary: divergence
            .findings
            .first()
            .map(|f| f.rationale.clone())
            .unwrap_or_else(|| {
                "No trial amendment deltas provided for timeline/enrollment divergence analysis."
                    .to_string()
            }),
        sub_score: divergence.sub_score,
        weight: WEIGHT_DIVERGENCE,
        score_delta: ((divergence.sub_score - NEUTRAL_SCORE) * WEIGHT_DIVERGENCE).round_dp(2),
        evidence_count: divergence.findings.len() as u32,
        provenance: divergence
            .findings
            .iter()
            .take(5)
            .map(|f| SignalProvenance {
                source: "clinicaltrials.gov".to_string(),
                reference_id: Some(f.nct_id.clone()),
                url: Some(format!("https://clinicaltrials.gov/study/{}", f.nct_id)),
                observed_date: input
                    .trial_deltas
                    .iter()
                    .find(|d| d.nct_id == f.nct_id)
                    .and_then(|d| d.amended_date),
                detail: f.rationale.clone(),
            })
            .collect(),
    };

    let academic_card = ConvictionSignalCard {
        category: SignalCategory::AcademicIitVelocity,
        direction: direction_from_sub_score(academic.sub_score),
        title: if academic.distinct_tier1_centers > 0 || academic.iit_trial_count > 0 {
            format!(
                "{} IIT(s) & {} Tier-1 center(s) active",
                academic.iit_trial_count, academic.distinct_tier1_centers
            )
        } else {
            "Baseline academic & IIT activity".to_string()
        },
        summary: format!(
            "{} investigator-initiated trial(s), {} Tier-1 center(s), {} works in last 12m (vs {} prior 12m).",
            academic.iit_trial_count,
            academic.distinct_tier1_centers,
            academic.recent_works_12m,
            academic.prior_works_12m
        ),
        sub_score: academic.sub_score,
        weight: WEIGHT_ACADEMIC,
        score_delta: ((academic.sub_score - NEUTRAL_SCORE) * WEIGHT_ACADEMIC).round_dp(2),
        evidence_count: academic.iit_trial_count + academic.recent_works_12m,
        provenance: input
            .academic_works
            .iter()
            .take(5)
            .map(|w| SignalProvenance {
                source: "openalex".to_string(),
                reference_id: Some(w.work_id.clone()),
                url: w.source_url.clone(),
                observed_date: w.publication_date,
                detail: w.title.clone(),
            })
            .collect(),
    };

    let hiring_card = ConvictionSignalCard {
        category: SignalCategory::CommercialCmcHiring,
        direction: direction_from_sub_score(hiring.sub_score),
        title: if hiring.total_open_roles > 0 {
            format!(
                "{}% launch/CMC hiring share ({} open roles)",
                hiring.commercial_cmc_share_pct, hiring.total_open_roles
            )
        } else {
            "No ATS job board postings supplied".to_string()
        },
        summary: format!(
            "{} commercial/launch, {} CMC/manufacturing, {} regulatory/medical affairs out of {} total roles ({} posted in last 90d).",
            hiring.commercial_launch_roles,
            hiring.cmc_manufacturing_roles,
            hiring.regulatory_med_affairs_roles,
            hiring.total_open_roles,
            hiring.recent_90d_commercial_cmc_roles
        ),
        sub_score: hiring.sub_score,
        weight: WEIGHT_HIRING,
        score_delta: ((hiring.sub_score - NEUTRAL_SCORE) * WEIGHT_HIRING).round_dp(2),
        evidence_count: hiring.commercial_launch_roles
            + hiring.cmc_manufacturing_roles
            + hiring.regulatory_med_affairs_roles,
        provenance: input
            .job_postings
            .iter()
            .filter(|j| {
                matches!(
                    j.category,
                    JobFunctionCategory::CommercialLaunch
                        | JobFunctionCategory::CmcManufacturing
                        | JobFunctionCategory::RegulatoryMedicalAffairs
                )
            })
            .take(5)
            .map(|j| SignalProvenance {
                source: j.ats.as_str().to_string(),
                reference_id: Some(j.external_id.clone()),
                url: j.url.clone(),
                observed_date: j.posted_date,
                detail: format!("{} [{}]", j.title, j.category.as_str()),
            })
            .collect(),
    };

    let lockin_total = patent.polymorph_crystalline_count
        + patent.formulation_dosing_count
        + patent.salt_cocrystal_count
        + patent.process_cmc_count;
    let patent_card = ConvictionSignalCard {
        category: SignalCategory::PolymorphFormulationPatent,
        direction: direction_from_sub_score(patent.sub_score),
        title: if lockin_total > 0 {
            format!("{lockin_total} late-stage CMC/polymorph patent signal(s)")
        } else {
            "No polymorph or formulation lock-in patents detected".to_string()
        },
        summary: format!(
            "{} polymorph/crystalline, {} formulation/dosing, {} salt/cocrystal, {} process CMC patents ({} in last 24m).",
            patent.polymorph_crystalline_count,
            patent.formulation_dosing_count,
            patent.salt_cocrystal_count,
            patent.process_cmc_count,
            patent.recent_24m_cmc_lockin_count
        ),
        sub_score: patent.sub_score,
        weight: WEIGHT_PATENT,
        score_delta: ((patent.sub_score - NEUTRAL_SCORE) * WEIGHT_PATENT).round_dp(2),
        evidence_count: lockin_total,
        provenance: input
            .patents
            .iter()
            .filter(|p| p.kind.is_late_stage_cmc_lockin())
            .take(5)
            .map(|p| SignalProvenance {
                source: "uspto_patentsview".to_string(),
                reference_id: Some(p.patent_number.clone()),
                url: p.url.clone(),
                observed_date: p.filing_date.or(p.grant_date),
                detail: format!("{} [{}]", p.title, p.kind.as_str()),
            })
            .collect(),
    };

    let signal_cards = vec![
        ole_card,
        divergence_card,
        academic_card,
        hiring_card,
        patent_card,
    ];

    let bullish_signal_count = signal_cards
        .iter()
        .filter(|c| c.direction == SignalDirection::Bullish)
        .count() as u32;
    let bearish_signal_count = signal_cards
        .iter()
        .filter(|c| c.direction == SignalDirection::Bearish)
        .count() as u32;

    let summary = format!(
        "{} ({}) scored {}/100 ({}) with {} bullish and {} bearish silent conviction pillar(s).",
        input.program_name,
        input.sponsor_name,
        conviction_score,
        tier.label(),
        bullish_signal_count,
        bearish_signal_count
    );

    SilentConvictionReport {
        program_name: input.program_name.clone(),
        sponsor_name: input.sponsor_name.clone(),
        as_of_date: input.as_of_date,
        conviction_score,
        tier,
        bullish_signal_count,
        bearish_signal_count,
        ole_eap_detection: ole_eap,
        divergence_assessment: divergence,
        academic_velocity: academic,
        hiring_buildout: hiring,
        patent_lockin: patent,
        signal_cards,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::silent_conviction::AtsProvider;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    fn base_input() -> SilentConvictionInput {
        SilentConvictionInput {
            program_name: "XYZ-101".to_string(),
            sponsor_name: "Apex Bio".to_string(),
            as_of_date: d(2026, 6, 1),
            pivotal_readout_date: Some(d(2026, 12, 15)),
            trials: Vec::new(),
            trial_deltas: Vec::new(),
            academic_works: Vec::new(),
            job_postings: Vec::new(),
            patents: Vec::new(),
        }
    }

    #[test]
    fn empty_input_returns_neutral_baseline_50() {
        let report = evaluate_silent_conviction(&base_input());
        assert_eq!(report.conviction_score, dec!(50.00));
        assert_eq!(report.tier, ConvictionTier::Neutral);
        assert_eq!(report.bullish_signal_count, 0);
        assert_eq!(report.bearish_signal_count, 0);
        assert_eq!(report.signal_cards.len(), 5);
    }

    #[test]
    fn mid_trial_ole_and_eap_spawn_before_readout_scores_high() {
        let trials = vec![
            TrialRegistryRecord {
                nct_id: "NCT05000001".into(),
                title: "Phase 3 Pivotal Study of XYZ-101".into(),
                sponsor: "Apex Bio".into(),
                phase: Some("PHASE3".into()),
                status: Some("ACTIVE_NOT_RECRUITING".into()),
                study_type: Some("INTERVENTIONAL".into()),
                start_date: Some(d(2024, 1, 10)),
                first_posted_date: Some(d(2024, 1, 5)),
                primary_completion_date: Some(d(2026, 12, 15)),
                enrollment: Some(320),
                is_investigator_initiated: false,
                lead_institutions: vec![],
                linked_parent_nct_id: None,
            },
            TrialRegistryRecord {
                nct_id: "NCT06000002".into(),
                title: "Open-Label Extension Study of XYZ-101".into(),
                sponsor: "Apex Bio".into(),
                phase: Some("PHASE3".into()),
                status: Some("RECRUITING".into()),
                study_type: Some("INTERVENTIONAL".into()),
                start_date: Some(d(2026, 3, 1)),
                first_posted_date: Some(d(2026, 2, 15)),
                primary_completion_date: Some(d(2028, 12, 1)),
                enrollment: Some(250),
                is_investigator_initiated: false,
                lead_institutions: vec![],
                linked_parent_nct_id: Some("NCT05000001".into()),
            },
            TrialRegistryRecord {
                nct_id: "NCT06000003".into(),
                title: "Expanded Access Program for XYZ-101".into(),
                sponsor: "Apex Bio".into(),
                phase: None,
                status: Some("AVAILABLE".into()),
                study_type: Some("EXPANDED_ACCESS".into()),
                start_date: Some(d(2026, 4, 1)),
                first_posted_date: Some(d(2026, 4, 1)),
                primary_completion_date: None,
                enrollment: None,
                is_investigator_initiated: false,
                lead_institutions: vec![],
                linked_parent_nct_id: Some("NCT05000001".into()),
            },
        ];

        let assessment = evaluate_ole_eap_spawns(&trials, Some(d(2026, 12, 15)));
        assert!(assessment.spawn_detected);
        assert_eq!(assessment.pre_readout_spawn_count, 2);
        assert_eq!(assessment.sub_score, dec!(100.00));
        assert!(assessment.events[0].days_before_readout.unwrap() > 200);
    }

    #[test]
    fn pull_in_upsize_vs_push_out_downsize_divergence() {
        let bullish = evaluate_pull_in_upsize(&[TrialTrajectoryDelta {
            nct_id: "NCT05000001".into(),
            title: "Pivotal XYZ-101".into(),
            previous_phase: Some("PHASE2".into()),
            current_phase: Some("PHASE2/PHASE3".into()),
            previous_primary_completion: Some(d(2027, 3, 1)),
            current_primary_completion: Some(d(2026, 10, 1)),
            previous_enrollment: Some(120),
            current_enrollment: Some(180),
            amended_date: Some(d(2026, 5, 1)),
        }]);
        assert_eq!(
            bullish.overall_classification,
            DivergenceClassification::BullishPullInUpsize
        );
        assert!(bullish.sub_score >= dec!(92));
        assert!(bullish.findings[0].phase_expanded);
        assert_eq!(bullish.findings[0].enrollment_delta_pct, Some(dec!(50.00)));

        let bearish = evaluate_pull_in_upsize(&[TrialTrajectoryDelta {
            nct_id: "NCT05000099".into(),
            title: "Delayed Trial".into(),
            previous_phase: Some("PHASE3".into()),
            current_phase: Some("PHASE3".into()),
            previous_primary_completion: Some(d(2026, 6, 1)),
            current_primary_completion: Some(d(2027, 1, 1)),
            previous_enrollment: Some(200),
            current_enrollment: Some(120),
            amended_date: Some(d(2026, 5, 1)),
        }]);
        assert_eq!(
            bearish.overall_classification,
            DivergenceClassification::BearishPushOutDownsize
        );
        assert!(bearish.sub_score <= dec!(14));
    }

    #[test]
    fn academic_iit_and_tier1_center_velocity_scoring() {
        let trials = vec![TrialRegistryRecord {
            nct_id: "NCT07000010".into(),
            title: "Investigator Study of XYZ-101 in Refractory AML".into(),
            sponsor: "M.D. Anderson Cancer Center".into(),
            phase: Some("PHASE2".into()),
            status: Some("RECRUITING".into()),
            study_type: Some("INTERVENTIONAL".into()),
            start_date: Some(d(2025, 11, 1)),
            first_posted_date: Some(d(2025, 10, 15)),
            primary_completion_date: Some(d(2027, 6, 1)),
            enrollment: Some(45),
            is_investigator_initiated: true,
            lead_institutions: vec!["Memorial Sloan Kettering Cancer Center".into()],
            linked_parent_nct_id: None,
        }];
        let works = vec![
            AcademicWorkRecord {
                work_id: "W1".into(),
                title: "Translational Biomarkers of XYZ-101".into(),
                publication_date: Some(d(2026, 4, 10)),
                publication_year: Some(2026),
                cited_by_count: 14,
                institutions: vec!["Dana-Farber Cancer Institute".into()],
                source_url: None,
                is_clinical_or_translational: true,
            },
            AcademicWorkRecord {
                work_id: "W2".into(),
                title: "Phase 1b Correlates of XYZ-101".into(),
                publication_date: Some(d(2026, 2, 1)),
                publication_year: Some(2026),
                cited_by_count: 9,
                institutions: vec!["Mayo Clinic".into()],
                source_url: None,
                is_clinical_or_translational: true,
            },
            AcademicWorkRecord {
                work_id: "W0".into(),
                title: "Preclinical Mechanism of XYZ-101".into(),
                publication_date: Some(d(2025, 1, 15)),
                publication_year: Some(2025),
                cited_by_count: 30,
                institutions: vec!["Stanford University".into()],
                source_url: None,
                is_clinical_or_translational: true,
            },
        ];

        let vel = evaluate_academic_velocity(&trials, &works, "Apex Bio", d(2026, 6, 1));
        assert_eq!(vel.iit_trial_count, 1);
        assert_eq!(vel.recent_works_12m, 2);
        assert_eq!(vel.prior_works_12m, 1);
        assert_eq!(vel.velocity_ratio, Some(dec!(2.00)));
        assert_eq!(vel.distinct_tier1_centers, 5);
        assert!(vel.sub_score >= dec!(85));
    }

    #[test]
    fn commercial_cmc_hiring_buildout_and_classifiers() {
        assert_eq!(
            classify_job_function("VP, Market Access & Pricing", Some("Commercial")),
            JobFunctionCategory::CommercialLaunch
        );
        assert_eq!(
            classify_job_function("Director, Drug Product CMC", Some("Technical Operations")),
            JobFunctionCategory::CmcManufacturing
        );
        assert_eq!(
            classify_job_function("Senior Medical Science Liaison - Oncology", None),
            JobFunctionCategory::RegulatoryMedicalAffairs
        );
        assert_eq!(
            classify_job_function("Principal Scientist, Immunology", Some("Discovery")),
            JobFunctionCategory::ResearchDevelopment
        );

        let postings = vec![
            JobPostingRecord {
                external_id: "1".into(),
                title: "VP, Commercial Launch Strategy".into(),
                department: Some("Commercial".into()),
                location: Some("Boston, MA".into()),
                posted_date: Some(d(2026, 5, 10)),
                url: None,
                ats: AtsProvider::Greenhouse,
                category: JobFunctionCategory::CommercialLaunch,
            },
            JobPostingRecord {
                external_id: "2".into(),
                title: "Director, Market Access & Payer Strategy".into(),
                department: Some("Commercial".into()),
                location: Some("Remote".into()),
                posted_date: Some(d(2026, 5, 12)),
                url: None,
                ats: AtsProvider::Greenhouse,
                category: JobFunctionCategory::CommercialLaunch,
            },
            JobPostingRecord {
                external_id: "3".into(),
                title: "Senior Manager, GMP Manufacturing & CMC".into(),
                department: Some("Tech Ops".into()),
                location: Some("Cambridge, MA".into()),
                posted_date: Some(d(2026, 5, 15)),
                url: None,
                ats: AtsProvider::Greenhouse,
                category: JobFunctionCategory::CmcManufacturing,
            },
            JobPostingRecord {
                external_id: "4".into(),
                title: "Medical Science Liaison".into(),
                department: Some("Medical Affairs".into()),
                location: Some("New York, NY".into()),
                posted_date: Some(d(2026, 5, 18)),
                url: None,
                ats: AtsProvider::Greenhouse,
                category: JobFunctionCategory::RegulatoryMedicalAffairs,
            },
            JobPostingRecord {
                external_id: "5".into(),
                title: "Research Scientist".into(),
                department: Some("R&D".into()),
                location: Some("Boston, MA".into()),
                posted_date: Some(d(2026, 5, 1)),
                url: None,
                ats: AtsProvider::Greenhouse,
                category: JobFunctionCategory::ResearchDevelopment,
            },
        ];

        let assessment = evaluate_hiring_buildout(&postings, d(2026, 6, 1), Some(d(2026, 12, 15)));
        assert_eq!(assessment.commercial_cmc_share_pct, dec!(80.00));
        assert!(assessment.is_pre_readout_window);
        assert_eq!(assessment.recent_90d_commercial_cmc_roles, 4);
        assert!(assessment.sub_score >= dec!(90));
    }

    #[test]
    fn patent_lockin_classifier_and_scoring() {
        assert_eq!(
            classify_patent_signal(
                "Crystalline Form A of XYZ-101 and XRPD Characterization",
                None
            ),
            PatentSignalKind::PolymorphCrystalline
        );
        assert_eq!(
            classify_patent_signal(
                "Oral Tablet Formulation and Dosing Regimen of XYZ-101",
                None
            ),
            PatentSignalKind::FormulationDosing
        );
        assert_eq!(
            classify_patent_signal("Mesylate Salt and Co-Crystal of XYZ-101", None),
            PatentSignalKind::SaltCocrystal
        );

        let patents = vec![
            PatentFilingRecord {
                patent_number: "US12000111B2".into(),
                title: "Crystalline Form A of XYZ-101".into(),
                abstract_text: None,
                assignee: Some("Apex Bio".into()),
                filing_date: Some(d(2025, 8, 10)),
                grant_date: Some(d(2026, 3, 1)),
                kind: PatentSignalKind::PolymorphCrystalline,
                url: None,
            },
            PatentFilingRecord {
                patent_number: "US12000222B2".into(),
                title: "Extended-Release Oral Tablet Formulation of XYZ-101".into(),
                abstract_text: None,
                assignee: Some("Apex Bio".into()),
                filing_date: Some(d(2025, 11, 20)),
                grant_date: None,
                kind: PatentSignalKind::FormulationDosing,
                url: None,
            },
        ];

        let assessment = evaluate_patent_lockin(&patents, d(2026, 6, 1));
        assert_eq!(assessment.polymorph_crystalline_count, 1);
        assert_eq!(assessment.formulation_dosing_count, 1);
        assert_eq!(assessment.recent_24m_cmc_lockin_count, 2);
        assert_eq!(assessment.sub_score, dec!(82.00));
    }

    #[test]
    fn composite_breakout_buildout_vs_retrenchment_warning() {
        // Breakout buildout: multiple strong pillars aligning
        let mut bull = base_input();
        bull.trials.push(TrialRegistryRecord {
            nct_id: "NCT06000002".into(),
            title: "Open-Label Extension Study of XYZ-101".into(),
            sponsor: "Apex Bio".into(),
            phase: Some("PHASE3".into()),
            status: Some("RECRUITING".into()),
            study_type: Some("INTERVENTIONAL".into()),
            start_date: Some(d(2026, 3, 1)),
            first_posted_date: Some(d(2026, 2, 15)),
            primary_completion_date: Some(d(2028, 12, 1)),
            enrollment: Some(250),
            is_investigator_initiated: false,
            lead_institutions: vec![],
            linked_parent_nct_id: None,
        });
        bull.trial_deltas.push(TrialTrajectoryDelta {
            nct_id: "NCT05000001".into(),
            title: "Pivotal XYZ-101".into(),
            previous_phase: Some("PHASE2".into()),
            current_phase: Some("PHASE2/PHASE3".into()),
            previous_primary_completion: Some(d(2027, 4, 1)),
            current_primary_completion: Some(d(2026, 12, 15)),
            previous_enrollment: Some(150),
            current_enrollment: Some(220),
            amended_date: Some(d(2026, 5, 1)),
        });
        bull.job_postings = vec![
            JobPostingRecord {
                external_id: "j1".into(),
                title: "VP Commercial".into(),
                department: Some("Commercial".into()),
                location: None,
                posted_date: Some(d(2026, 5, 1)),
                url: None,
                ats: AtsProvider::Greenhouse,
                category: JobFunctionCategory::CommercialLaunch,
            },
            JobPostingRecord {
                external_id: "j2".into(),
                title: "Market Access Director".into(),
                department: Some("Commercial".into()),
                location: None,
                posted_date: Some(d(2026, 5, 5)),
                url: None,
                ats: AtsProvider::Greenhouse,
                category: JobFunctionCategory::CommercialLaunch,
            },
            JobPostingRecord {
                external_id: "j3".into(),
                title: "Director CMC Manufacturing".into(),
                department: Some("CMC".into()),
                location: None,
                posted_date: Some(d(2026, 5, 10)),
                url: None,
                ats: AtsProvider::Greenhouse,
                category: JobFunctionCategory::CmcManufacturing,
            },
        ];
        bull.patents.push(PatentFilingRecord {
            patent_number: "US12123456B2".into(),
            title: "Crystalline Polymorph Form I of XYZ-101".into(),
            abstract_text: None,
            assignee: Some("Apex Bio".into()),
            filing_date: Some(d(2025, 10, 1)),
            grant_date: None,
            kind: PatentSignalKind::PolymorphCrystalline,
            url: None,
        });

        let bull_report = evaluate_silent_conviction(&bull);
        assert_eq!(bull_report.tier, ConvictionTier::BreakoutBuildout);
        assert!(bull_report.conviction_score >= dec!(80));
        assert!(bull_report.bullish_signal_count >= 4);

        // Retrenchment warning: push-out + downsize with zero OLE/EAP offset
        let mut bear = base_input();
        bear.trial_deltas.push(TrialTrajectoryDelta {
            nct_id: "NCT05000099".into(),
            title: "Pivotal XYZ-101".into(),
            previous_phase: Some("PHASE3".into()),
            current_phase: Some("PHASE3".into()),
            previous_primary_completion: Some(d(2026, 7, 1)),
            current_primary_completion: Some(d(2027, 3, 1)),
            previous_enrollment: Some(250),
            current_enrollment: Some(150),
            amended_date: Some(d(2026, 5, 1)),
        });
        let bear_report = evaluate_silent_conviction(&bear);
        assert_eq!(bear_report.tier, ConvictionTier::RetrenchmentWarning);
        assert!(bear_report.conviction_score < dec!(38));
        assert_eq!(bear_report.bearish_signal_count, 1);
    }

    #[test]
    fn terminated_ole_is_ignored_and_mixed_divergence_is_classified() {
        let terminated_ole = vec![TrialRegistryRecord {
            nct_id: "NCT06999999".into(),
            title: "Open-Label Extension Study of XYZ-101".into(),
            sponsor: "Apex Bio".into(),
            phase: Some("PHASE3".into()),
            status: Some("TERMINATED".into()),
            study_type: Some("INTERVENTIONAL".into()),
            start_date: Some(d(2026, 1, 1)),
            first_posted_date: Some(d(2026, 1, 1)),
            primary_completion_date: Some(d(2028, 1, 1)),
            enrollment: Some(100),
            is_investigator_initiated: false,
            lead_institutions: vec![],
            linked_parent_nct_id: None,
        }];
        let ole = evaluate_ole_eap_spawns(&terminated_ole, Some(d(2026, 12, 15)));
        assert!(!ole.spawn_detected);
        assert_eq!(ole.sub_score, dec!(50));

        let mixed = evaluate_pull_in_upsize(&[TrialTrajectoryDelta {
            nct_id: "NCT05000055".into(),
            title: "Mixed Trial".into(),
            previous_phase: Some("PHASE3".into()),
            current_phase: Some("PHASE3".into()),
            previous_primary_completion: Some(d(2026, 6, 1)),
            current_primary_completion: Some(d(2026, 10, 1)),
            previous_enrollment: Some(100),
            current_enrollment: Some(160),
            amended_date: Some(d(2026, 5, 1)),
        }]);
        assert_eq!(
            mixed.overall_classification,
            DivergenceClassification::MixedSignal
        );
        assert_eq!(mixed.sub_score, dec!(48.00));
    }
}
