//! Phase 9C Feature #8 domain types: Silent Conviction & Buildout Engine.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Top-Level Conviction Tier & Signal Taxonomy
// ---------------------------------------------------------------------------

/// Overall conviction tier synthesized from the five silent buildout pillars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConvictionTier {
    BreakoutBuildout,
    QuietAccumulation,
    #[default]
    Neutral,
    RetrenchmentWarning,
}

impl ConvictionTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BreakoutBuildout => "breakout_buildout",
            Self::QuietAccumulation => "quiet_accumulation",
            Self::Neutral => "neutral",
            Self::RetrenchmentWarning => "retrenchment_warning",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BreakoutBuildout => "Breakout Buildout",
            Self::QuietAccumulation => "Quiet Accumulation",
            Self::Neutral => "Neutral",
            Self::RetrenchmentWarning => "Retrenchment Warning",
        }
    }
}

impl fmt::Display for ConvictionTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ConvictionTier {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "breakout_buildout" => Ok(Self::BreakoutBuildout),
            "quiet_accumulation" => Ok(Self::QuietAccumulation),
            "neutral" => Ok(Self::Neutral),
            "retrenchment_warning" => Ok(Self::RetrenchmentWarning),
            other => Err(format!("unknown conviction tier: {other}")),
        }
    }
}

/// Polarity of a silent conviction signal card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalDirection {
    Bullish,
    #[default]
    Neutral,
    Bearish,
}

impl SignalDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bullish => "bullish",
            Self::Neutral => "neutral",
            Self::Bearish => "bearish",
        }
    }
}

/// Which of the five silent conviction pillars a signal card represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalCategory {
    OleEapSpawn,
    PullInUpsizeDivergence,
    AcademicIitVelocity,
    CommercialCmcHiring,
    PolymorphFormulationPatent,
}

impl SignalCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OleEapSpawn => "ole_eap_spawn",
            Self::PullInUpsizeDivergence => "pull_in_upsize_divergence",
            Self::AcademicIitVelocity => "academic_iit_velocity",
            Self::CommercialCmcHiring => "commercial_cmc_hiring",
            Self::PolymorphFormulationPatent => "polymorph_formulation_patent",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OleEapSpawn => "Mid-Trial OLE / EAP Spawn",
            Self::PullInUpsizeDivergence => "Pull-In + Upsize Divergence",
            Self::AcademicIitVelocity => "Academic IIT & Tier-1 Center Velocity",
            Self::CommercialCmcHiring => "Pre-Readout Commercial / CMC Hiring",
            Self::PolymorphFormulationPatent => "Polymorph / Formulation Patent Lock-In",
        }
    }
}

/// Verifiable provenance record attached to a silent conviction signal card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalProvenance {
    pub source: String,
    pub reference_id: Option<String>,
    pub url: Option<String>,
    pub observed_date: Option<NaiveDate>,
    pub detail: String,
}

/// Structured signal card surfaced in a [`SilentConvictionReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvictionSignalCard {
    pub category: SignalCategory,
    pub direction: SignalDirection,
    pub title: String,
    pub summary: String,
    /// Normalized pillar score in `0..=100` (`50` = neutral baseline).
    pub sub_score: Decimal,
    /// Pillar weight in the composite calculation (weights sum to `1.00`).
    pub weight: Decimal,
    /// Signed contribution relative to the neutral 50 baseline: `(sub_score - 50) * weight`.
    pub score_delta: Decimal,
    pub evidence_count: u32,
    pub provenance: Vec<SignalProvenance>,
}

// ---------------------------------------------------------------------------
// Pillar 1: Mid-Trial OLE / EAP Spawn Detector
// ---------------------------------------------------------------------------

/// Type of extension or early-access program spawned alongside a pivotal trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionProgramKind {
    OpenLabelExtension,
    ExpandedAccessProgram,
    RolloverStudy,
}

impl ExtensionProgramKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenLabelExtension => "Open-Label Extension (OLE)",
            Self::ExpandedAccessProgram => "Expanded Access Program (EAP)",
            Self::RolloverStudy => "Long-Term Rollover Study",
        }
    }
}

/// Registry snapshot of a clinical trial used for OLE/EAP spawn and IIT detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialRegistryRecord {
    pub nct_id: String,
    pub title: String,
    pub sponsor: String,
    pub phase: Option<String>,
    pub status: Option<String>,
    pub study_type: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub first_posted_date: Option<NaiveDate>,
    pub primary_completion_date: Option<NaiveDate>,
    pub enrollment: Option<u32>,
    pub is_investigator_initiated: bool,
    pub lead_institutions: Vec<String>,
    pub linked_parent_nct_id: Option<String>,
}

/// Detected OLE / EAP / rollover spawn event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OleEapSpawnEvent {
    pub nct_id: String,
    pub kind: ExtensionProgramKind,
    pub parent_nct_id: Option<String>,
    pub spawn_date: Option<NaiveDate>,
    pub parent_primary_completion_date: Option<NaiveDate>,
    /// Positive when the extension was posted/started before parent primary completion.
    pub days_before_readout: Option<i64>,
    pub rationale: String,
}

/// Pillar 1 output summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OleEapAssessment {
    pub spawn_detected: bool,
    pub pre_readout_spawn_count: u32,
    pub total_extension_count: u32,
    pub events: Vec<OleEapSpawnEvent>,
    pub sub_score: Decimal,
}

// ---------------------------------------------------------------------------
// Pillar 2: Pull-In + Upsize Divergence
// ---------------------------------------------------------------------------

/// Protocol amendment trajectory between two snapshots of the same trial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialTrajectoryDelta {
    pub nct_id: String,
    pub title: String,
    pub previous_phase: Option<String>,
    pub current_phase: Option<String>,
    pub previous_primary_completion: Option<NaiveDate>,
    pub current_primary_completion: Option<NaiveDate>,
    pub previous_enrollment: Option<u32>,
    pub current_enrollment: Option<u32>,
    pub amended_date: Option<NaiveDate>,
}

/// Classification of a trial's timeline + enrollment + phase trajectory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DivergenceClassification {
    BullishPullInUpsize,
    BullishPhaseExpansion,
    BullishSingleSignal,
    #[default]
    Neutral,
    MixedSignal,
    BearishSingleSignal,
    BearishPushOutDownsize,
}

impl DivergenceClassification {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BullishPullInUpsize => "bullish_pull_in_upsize",
            Self::BullishPhaseExpansion => "bullish_phase_expansion",
            Self::BullishSingleSignal => "bullish_single_signal",
            Self::Neutral => "neutral",
            Self::MixedSignal => "mixed_signal",
            Self::BearishSingleSignal => "bearish_single_signal",
            Self::BearishPushOutDownsize => "bearish_push_out_downsize",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BullishPullInUpsize => "Bullish Pull-In + Upsize",
            Self::BullishPhaseExpansion => "Bullish Phase Expansion",
            Self::BullishSingleSignal => "Bullish Single Signal",
            Self::Neutral => "Neutral",
            Self::MixedSignal => "Mixed Signal",
            Self::BearishSingleSignal => "Bearish Single Signal",
            Self::BearishPushOutDownsize => "Bearish Push-Out + Downsize",
        }
    }
}

/// Per-trial divergence finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialDivergenceFinding {
    pub nct_id: String,
    /// Negative = pulled in (earlier completion); positive = pushed out (delayed).
    pub date_shift_days: Option<i64>,
    pub enrollment_delta: Option<i64>,
    pub enrollment_delta_pct: Option<Decimal>,
    pub phase_expanded: bool,
    pub classification: DivergenceClassification,
    pub rationale: String,
}

/// Pillar 2 output summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullInUpsizeAssessment {
    pub overall_classification: DivergenceClassification,
    pub bullish_divergences: u32,
    pub bearish_divergences: u32,
    pub findings: Vec<TrialDivergenceFinding>,
    pub sub_score: Decimal,
}

// ---------------------------------------------------------------------------
// Pillar 3: Academic IIT & Tier-1 Center Velocity
// ---------------------------------------------------------------------------

/// Academic publication / preprint record (e.g. from OpenAlex).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcademicWorkRecord {
    pub work_id: String,
    pub title: String,
    pub publication_date: Option<NaiveDate>,
    pub publication_year: Option<i32>,
    pub cited_by_count: u32,
    pub institutions: Vec<String>,
    pub source_url: Option<String>,
    pub is_clinical_or_translational: bool,
}

/// Aggregated Tier-1 academic medical center presence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tier1CenterHit {
    pub canonical_center: String,
    pub iit_trial_count: u32,
    pub academic_work_count: u32,
}

/// Pillar 3 output summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcademicVelocityAssessment {
    pub iit_trial_count: u32,
    pub recent_works_12m: u32,
    pub prior_works_12m: u32,
    /// `recent_works_12m / prior_works_12m` when `prior_works_12m > 0`.
    pub velocity_ratio: Option<Decimal>,
    pub distinct_tier1_centers: u32,
    pub tier1_hits: Vec<Tier1CenterHit>,
    pub sub_score: Decimal,
}

// ---------------------------------------------------------------------------
// Pillar 4: Pre-Readout Commercial / CMC Hiring Buildout
// ---------------------------------------------------------------------------

/// Public ATS source for a job posting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AtsProvider {
    Greenhouse,
    Lever,
    Ashby,
    #[default]
    Manual,
}

impl AtsProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Greenhouse => "greenhouse",
            Self::Lever => "lever",
            Self::Ashby => "ashby",
            Self::Manual => "manual",
        }
    }
}

/// Functional classification of a biotech job requisition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobFunctionCategory {
    CommercialLaunch,
    CmcManufacturing,
    RegulatoryMedicalAffairs,
    ResearchDevelopment,
    #[default]
    GeneralAdmin,
}

impl JobFunctionCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CommercialLaunch => "commercial_launch",
            Self::CmcManufacturing => "cmc_manufacturing",
            Self::RegulatoryMedicalAffairs => "regulatory_medical_affairs",
            Self::ResearchDevelopment => "research_development",
            Self::GeneralAdmin => "general_admin",
        }
    }
}

/// Normalized job posting from a public ATS board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPostingRecord {
    pub external_id: String,
    pub title: String,
    pub department: Option<String>,
    pub location: Option<String>,
    pub posted_date: Option<NaiveDate>,
    pub url: Option<String>,
    pub ats: AtsProvider,
    pub category: JobFunctionCategory,
}

/// Pillar 4 output summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiringBuildoutAssessment {
    pub total_open_roles: u32,
    pub commercial_launch_roles: u32,
    pub cmc_manufacturing_roles: u32,
    pub regulatory_med_affairs_roles: u32,
    pub rd_roles: u32,
    /// `(commercial + cmc + reg/med_affairs) / total * 100` (launch-readiness share).
    pub commercial_cmc_share_pct: Decimal,
    pub recent_90d_commercial_cmc_roles: u32,
    pub days_to_pivotal_readout: Option<i64>,
    pub is_pre_readout_window: bool,
    pub sub_score: Decimal,
}

// ---------------------------------------------------------------------------
// Pillar 5: Late-Stage Polymorph / Formulation Patent Signal
// ---------------------------------------------------------------------------

/// Classification of a patent filing for CMC lock-in detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatentSignalKind {
    PolymorphCrystalline,
    FormulationDosing,
    SaltCocrystal,
    ProcessChemistryCmc,
    CompositionOfMatter,
    #[default]
    Other,
}

impl PatentSignalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PolymorphCrystalline => "polymorph_crystalline",
            Self::FormulationDosing => "formulation_dosing",
            Self::SaltCocrystal => "salt_cocrystal",
            Self::ProcessChemistryCmc => "process_chemistry_cmc",
            Self::CompositionOfMatter => "composition_of_matter",
            Self::Other => "other",
        }
    }

    pub fn is_late_stage_cmc_lockin(self) -> bool {
        matches!(
            self,
            Self::PolymorphCrystalline
                | Self::FormulationDosing
                | Self::SaltCocrystal
                | Self::ProcessChemistryCmc
        )
    }
}

/// Normalized patent filing or grant record (e.g. from USPTO PatentsView).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatentFilingRecord {
    pub patent_number: String,
    pub title: String,
    pub abstract_text: Option<String>,
    pub assignee: Option<String>,
    pub filing_date: Option<NaiveDate>,
    pub grant_date: Option<NaiveDate>,
    pub kind: PatentSignalKind,
    pub url: Option<String>,
}

/// Pillar 5 output summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatentLockInAssessment {
    pub total_patents_reviewed: u32,
    pub polymorph_crystalline_count: u32,
    pub formulation_dosing_count: u32,
    pub salt_cocrystal_count: u32,
    pub process_cmc_count: u32,
    pub recent_24m_cmc_lockin_count: u32,
    pub sub_score: Decimal,
}

// ---------------------------------------------------------------------------
// Top-Level Engine Input & Report
// ---------------------------------------------------------------------------

/// Complete deterministic input bundle for [`crate::engine::silent_conviction::evaluate_silent_conviction`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SilentConvictionInput {
    pub program_name: String,
    pub sponsor_name: String,
    pub as_of_date: NaiveDate,
    pub pivotal_readout_date: Option<NaiveDate>,
    pub trials: Vec<TrialRegistryRecord>,
    pub trial_deltas: Vec<TrialTrajectoryDelta>,
    pub academic_works: Vec<AcademicWorkRecord>,
    pub job_postings: Vec<JobPostingRecord>,
    pub patents: Vec<PatentFilingRecord>,
}

/// Complete deterministic output report from [`crate::engine::silent_conviction::evaluate_silent_conviction`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SilentConvictionReport {
    pub program_name: String,
    pub sponsor_name: String,
    pub as_of_date: NaiveDate,
    /// Composite score in `0..=100` (`Decimal`).
    pub conviction_score: Decimal,
    pub tier: ConvictionTier,
    pub bullish_signal_count: u32,
    pub bearish_signal_count: u32,
    pub ole_eap_detection: OleEapAssessment,
    pub divergence_assessment: PullInUpsizeAssessment,
    pub academic_velocity: AcademicVelocityAssessment,
    pub hiring_buildout: HiringBuildoutAssessment,
    pub patent_lockin: PatentLockInAssessment,
    pub signal_cards: Vec<ConvictionSignalCard>,
    pub summary: String,
}
