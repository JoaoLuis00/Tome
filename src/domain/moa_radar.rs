//! Phase 8B Feature #1 domain types: MoA Inflection & White-Space Radar.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::target_biology::GeneticDirectionality;
use crate::ids::BiologicalTargetId;

/// Strategic MoA archetype positioned in Causal Biology × Industry Crowding × Modality Unlock space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoaArchetype {
    ValidatedWhiteSpace,
    ModalityUnlockInflection,
    BestInClassFastFollower,
    CrowdedMeToo,
}

impl MoaArchetype {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ValidatedWhiteSpace => "validated_white_space",
            Self::ModalityUnlockInflection => "modality_unlock_inflection",
            Self::BestInClassFastFollower => "best_in_class_fast_follower",
            Self::CrowdedMeToo => "crowded_me_too",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::ValidatedWhiteSpace => "Validated White Space",
            Self::ModalityUnlockInflection => "Modality Unlock Inflection",
            Self::BestInClassFastFollower => "Best-in-Class Fast Follower",
            Self::CrowdedMeToo => "Crowded Me-Too",
        }
    }
}

impl fmt::Display for MoaArchetype {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MoaArchetype {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "validated_white_space" | "white_space" => Ok(Self::ValidatedWhiteSpace),
            "modality_unlock_inflection" | "modality_unlock" => Ok(Self::ModalityUnlockInflection),
            "best_in_class_fast_follower" | "fast_follower" => Ok(Self::BestInClassFastFollower),
            "crowded_me_too" | "crowded" => Ok(Self::CrowdedMeToo),
            other => Err(format!("unknown MoA archetype: {other}")),
        }
    }
}

/// Source used to measure active industry competitive crowding for a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrowdingSource {
    CtgovIndustryLive,
    OpenTargetsFallback,
    LocalTracked,
}

impl CrowdingSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CtgovIndustryLive => "ctgov_industry_live",
            Self::OpenTargetsFallback => "open_targets_fallback",
            Self::LocalTracked => "local_tracked",
        }
    }
}

impl fmt::Display for CrowdingSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Scored radar coordinate for a single [`crate::domain::target_biology::BiologicalTarget`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetRadarPoint {
    pub target_id: BiologicalTargetId,
    pub hgnc_symbol: String,
    pub name: String,
    #[serde(default)]
    pub pathway: Option<String>,
    #[serde(default)]
    pub directionality_verified: Option<GeneticDirectionality>,
    #[serde(default)]
    pub directionality_warning: Option<String>,
    #[serde(with = "rust_decimal::serde::str")]
    pub causal_biology_score: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub crowding_score: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub white_space_score: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub modality_unlock_score: Decimal,
    pub archetype: MoaArchetype,
    pub industry_active_programs: usize,
    pub crowding_source: CrowdingSource,
    #[serde(default)]
    pub top_disease_name: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub top_genetics_score: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub depmap_min_effect: Option<Decimal>,
    pub depmap_gated_out: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub gnomad_loeuf: Option<Decimal>,
    pub haploinsufficiency_flag: bool,
    #[serde(default)]
    pub subcellular_locations: Vec<String>,
    #[serde(default)]
    pub tractable_modalities: Vec<String>,
    #[serde(default)]
    pub unlock_modalities: Vec<String>,
    pub tracked_program_count: usize,
    #[serde(default)]
    pub linked_tickers: Vec<String>,
    #[serde(default)]
    pub rationale: Vec<String>,
}

/// Response envelope for `GET /api/targets/radar`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetRadarResponse {
    pub computed_at: DateTime<Utc>,
    #[serde(default)]
    pub therapeutic_area: Option<TherapeuticArea>,
    pub points: Vec<TargetRadarPoint>,
}
