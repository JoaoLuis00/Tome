//! Phase 9C Feature #8 domain types: Silent Conviction & Buildout Engine.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

// Top-Level Conviction Tier & Signal Taxonomy

string_enum! {
    #[derive(Default)]
    pub enum ConvictionTier {
        BreakoutBuildout => ("breakout_buildout", "Breakout Buildout"),
        QuietAccumulation => ("quiet_accumulation", "Quiet Accumulation"),
        #[default]
        Neutral => ("neutral", "Neutral"),
        RetrenchmentWarning => ("retrenchment_warning", "Retrenchment Warning"),
    }
    from_str: "unknown conviction tier";
}

string_enum! {
    #[derive(Default)]
    pub enum SignalDirection {
        Bullish => "bullish",
        #[default]
        Neutral => "neutral",
        Bearish => "bearish",
    }
}

string_enum! {
    pub enum SignalCategory {
        OleEapSpawn => ("ole_eap_spawn", "Mid-Trial OLE / EAP Spawn"),
        PullInUpsizeDivergence => ("pull_in_upsize_divergence", "Pull-In + Upsize Divergence"),
        AcademicIitVelocity => ("academic_iit_velocity", "Academic IIT & Tier-1 Center Velocity"),
        CommercialCmcHiring => ("commercial_cmc_hiring", "Pre-Readout Commercial / CMC Hiring"),
        PolymorphFormulationPatent => ("polymorph_formulation_patent", "Polymorph / Formulation Patent Lock-In"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalProvenance {
    pub source: String,
    pub reference_id: Option<String>,
    pub url: Option<String>,
    pub observed_date: Option<NaiveDate>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvictionSignalCard {
    pub category: SignalCategory,
    pub direction: SignalDirection,
    pub title: String,
    pub summary: String,
    pub sub_score: Decimal,
    pub weight: Decimal,
    pub score_delta: Decimal,
    pub evidence_count: u32,
    pub provenance: Vec<SignalProvenance>,
}

// Pillar 1: Mid-Trial OLE / EAP Spawn Detector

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OleEapSpawnEvent {
    pub nct_id: String,
    pub kind: ExtensionProgramKind,
    pub parent_nct_id: Option<String>,
    pub spawn_date: Option<NaiveDate>,
    pub parent_primary_completion_date: Option<NaiveDate>,
    pub days_before_readout: Option<i64>,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OleEapAssessment {
    pub spawn_detected: bool,
    pub pre_readout_spawn_count: u32,
    pub total_extension_count: u32,
    pub events: Vec<OleEapSpawnEvent>,
    pub sub_score: Decimal,
}

// Pillar 2: Pull-In + Upsize Divergence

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

string_enum! {
    #[derive(Default)]
    pub enum DivergenceClassification {
        BullishPullInUpsize => ("bullish_pull_in_upsize", "Bullish Pull-In + Upsize"),
        BullishPhaseExpansion => ("bullish_phase_expansion", "Bullish Phase Expansion"),
        BullishSingleSignal => ("bullish_single_signal", "Bullish Single Signal"),
        #[default]
        Neutral => ("neutral", "Neutral"),
        MixedSignal => ("mixed_signal", "Mixed Signal"),
        BearishSingleSignal => ("bearish_single_signal", "Bearish Single Signal"),
        BearishPushOutDownsize => ("bearish_push_out_downsize", "Bearish Push-Out + Downsize"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialDivergenceFinding {
    pub nct_id: String,
    pub date_shift_days: Option<i64>,
    pub enrollment_delta: Option<i64>,
    pub enrollment_delta_pct: Option<Decimal>,
    pub phase_expanded: bool,
    pub classification: DivergenceClassification,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullInUpsizeAssessment {
    pub overall_classification: DivergenceClassification,
    pub bullish_divergences: u32,
    pub bearish_divergences: u32,
    pub findings: Vec<TrialDivergenceFinding>,
    pub sub_score: Decimal,
}

// Pillar 3: Academic IIT & Tier-1 Center Velocity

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tier1CenterHit {
    pub canonical_center: String,
    pub iit_trial_count: u32,
    pub academic_work_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcademicVelocityAssessment {
    pub iit_trial_count: u32,
    pub recent_works_12m: u32,
    pub prior_works_12m: u32,
    pub velocity_ratio: Option<Decimal>,
    pub distinct_tier1_centers: u32,
    pub tier1_hits: Vec<Tier1CenterHit>,
    pub sub_score: Decimal,
}

// Pillar 4: Pre-Readout Commercial / CMC Hiring Buildout

string_enum! {
    #[derive(Default)]
    pub enum AtsProvider {
        Greenhouse => "greenhouse",
        Lever => "lever",
        Ashby => "ashby",
        #[default]
        Manual => "manual",
    }
}

string_enum! {
    #[derive(Default)]
    pub enum JobFunctionCategory {
        CommercialLaunch => "commercial_launch",
        CmcManufacturing => "cmc_manufacturing",
        RegulatoryMedicalAffairs => "regulatory_medical_affairs",
        ResearchDevelopment => "research_development",
        #[default]
        GeneralAdmin => "general_admin",
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiringBuildoutAssessment {
    pub total_open_roles: u32,
    pub commercial_launch_roles: u32,
    pub cmc_manufacturing_roles: u32,
    pub regulatory_med_affairs_roles: u32,
    pub rd_roles: u32,
    pub commercial_cmc_share_pct: Decimal,
    pub recent_90d_commercial_cmc_roles: u32,
    pub days_to_pivotal_readout: Option<i64>,
    pub is_pre_readout_window: bool,
    pub sub_score: Decimal,
}

// Pillar 5: Late-Stage Polymorph / Formulation Patent Signal

string_enum! {
    #[derive(Default)]
    pub enum PatentSignalKind {
        PolymorphCrystalline => "polymorph_crystalline",
        FormulationDosing => "formulation_dosing",
        SaltCocrystal => "salt_cocrystal",
        ProcessChemistryCmc => "process_chemistry_cmc",
        CompositionOfMatter => "composition_of_matter",
        #[default]
        Other => "other",
    }
}

impl PatentSignalKind {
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

// Top-Level Engine Input & Report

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SilentConvictionReport {
    pub program_name: String,
    pub sponsor_name: String,
    pub as_of_date: NaiveDate,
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
