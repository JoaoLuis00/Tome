//! Phase 8B Feature #1 domain types: MoA Inflection & White-Space Radar.
//!
//! Pure data definitions only — zero I/O or business logic.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::target_biology::GeneticDirectionality;
use crate::ids::BiologicalTargetId;

string_enum! {
    /// Strategic MoA archetype positioned in Causal Biology × Industry Crowding × Modality Unlock space.
    pub enum MoaArchetype {
        ValidatedWhiteSpace => ("validated_white_space", "Validated White Space") | "white_space",
        ModalityUnlockInflection => ("modality_unlock_inflection", "Modality Unlock Inflection") | "modality_unlock",
        BestInClassFastFollower => ("best_in_class_fast_follower", "Best-in-Class Fast Follower") | "fast_follower",
        CrowdedMeToo => ("crowded_me_too", "Crowded Me-Too") | "crowded",
    }
    from_str: "unknown MoA archetype";
}

string_enum! {
    /// Source used to measure active industry competitive crowding for a target.
    pub enum CrowdingSource {
        CtgovIndustryLive => "ctgov_industry_live",
        OpenTargetsFallback => "open_targets_fallback",
        LocalTracked => "local_tracked",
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
