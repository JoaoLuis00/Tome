//! Phase 8B Feature #5 domain types: Phase-to-Phase Protocol Cross-Examiner.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::EndpointHardness;
use crate::ids::{ClinicalTrialId, ProtocolComparisonId};

string_enum! {
    /// Shared 3-level risk tier used across protocol cross-exam and safety forensics.
    #[derive(PartialOrd, Ord)]
    pub enum RiskTier {
        Low => "low",
        Moderate => "moderate",
        High => "high",
    }
}

string_enum! {
    /// Severity tag for individual protocol predicate diffs and forensics flags.
    #[derive(PartialOrd, Ord)]
    pub enum ForensicsSeverity {
        Info => "info",
        Warning => "warning",
        Critical => "critical",
    }
}

/// Deterministic structured fingerprint parsed from a [`crate::domain::research::ClinicalTrial`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolFingerprint {
    pub trial_id: ClinicalTrialId,
    pub nct_id: String,
    pub phase: String,
    #[serde(default)]
    pub enrollment: Option<i64>,
    #[serde(default)]
    pub inclusion_clauses: Vec<String>,
    #[serde(default)]
    pub exclusion_clauses: Vec<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub min_age_years: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub max_age_years: Option<Decimal>,
    #[serde(default)]
    pub ecog_max: Option<u8>,
    #[serde(default)]
    pub prior_lines_min: Option<u8>,
    #[serde(default)]
    pub prior_lines_max: Option<u8>,
    #[serde(default)]
    pub biomarker_tokens: Vec<String>,
    #[serde(default)]
    pub lab_thresholds: Vec<String>,
    #[serde(default)]
    pub primary_endpoint: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub primary_timeframe_weeks: Option<Decimal>,
    pub endpoint_hardness: EndpointHardness,
    pub comparator_type: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub us_eu_site_share_pct: Option<Decimal>,
    #[serde(default)]
    pub recruiting_site_count: Option<u32>,
    pub country_count: usize,
    #[serde(default)]
    pub has_dmc: Option<bool>,
}

/// Single row in the side-by-side protocol predicate redline table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolPredicateDiff {
    pub dimension: String,
    pub early_value: String,
    pub pivotal_value: String,
    pub shift_label: String,
    pub severity: ForensicsSeverity,
}

string_enum! {
    /// Structured translation-risk drift flag produced by `cross_examine_protocols`.
    pub enum ProtocolDriftFlagKind {
        EligibilityBroadening => "eligibility_broadening",
        EligibilityNarrowing => "eligibility_narrowing",
        EndpointHardnessJump => "endpoint_hardness_jump",
        TimeframeExtension => "timeframe_extension",
        GeoMixDilution => "geo_mix_dilution",
        ComparatorUpgrade => "comparator_upgrade",
        BiomarkerEnrichmentShift => "biomarker_enrichment_shift",
        SmallNOverfittingRisk => "small_n_overfitting_risk",
    }
    no_display;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolDriftFlag {
    pub kind: ProtocolDriftFlagKind,
    pub severity: ForensicsSeverity,
    pub title: String,
    pub detail: String,
}

/// Complete Phase-to-Phase or peer protocol cross-examination result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolCrossExamResult {
    #[serde(default)]
    pub id: Option<ProtocolComparisonId>,
    pub early_trial_id: ClinicalTrialId,
    pub pivotal_trial_id: ClinicalTrialId,
    pub early: ProtocolFingerprint,
    pub pivotal: ProtocolFingerprint,
    #[serde(with = "rust_decimal::serde::str")]
    pub translation_risk_score: Decimal,
    pub risk_tier: RiskTier,
    #[serde(default)]
    pub predicate_diffs: Vec<ProtocolPredicateDiff>,
    #[serde(default)]
    pub flags: Vec<ProtocolDriftFlag>,
    pub summary: String,
    pub created_at: DateTime<Utc>,
}

/// Compact trial candidate descriptor for the cross-exam comparison picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolCrossExamCandidate {
    pub id: ClinicalTrialId,
    pub nct_id: String,
    pub title: String,
    pub phase: String,
    #[serde(default)]
    pub enrollment: Option<i64>,
}

/// Response envelope for `GET /api/trials/{id}/cross-exams`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialCrossExamsResponse {
    pub comparisons: Vec<ProtocolCrossExamResult>,
    pub candidate_trials: Vec<ProtocolCrossExamCandidate>,
}
