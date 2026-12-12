//! Phase 8C Feature #7b domain types: Unbound `Cmin,u / IC90` PK/PD Bridge,
//! Modality-Weighted Pre-BLA CMC Readiness Checklist, and OA Europe PMC
//! Methods Excerpts.
//!
//! Pure data definitions only — zero I/O or business logic.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::research::DrugModality;
use crate::ids::{DrugProgramId, LiteraturePaperId};

/// Translational PK/PD target-coverage tier derived from unbound trough vs IC90/IC50.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PkPdCoverageTier {
    SubTherapeutic,
    Marginal,
    Robust,
    #[default]
    Incomplete,
}

impl PkPdCoverageTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SubTherapeutic => "sub_therapeutic",
            Self::Marginal => "marginal",
            Self::Robust => "robust",
            Self::Incomplete => "incomplete",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SubTherapeutic => "Sub-Therapeutic",
            Self::Marginal => "Marginal",
            Self::Robust => "Robust",
            Self::Incomplete => "Incomplete",
        }
    }
}

impl fmt::Display for PkPdCoverageTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PkPdCoverageTier {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sub_therapeutic" => Ok(Self::SubTherapeutic),
            "marginal" => Ok(Self::Marginal),
            "robust" => Ok(Self::Robust),
            "incomplete" => Ok(Self::Incomplete),
            other => Err(format!("unknown PK/PD coverage tier: {other}")),
        }
    }
}

/// Persisted & computed unbound `Cmin,u / IC90` PK/PD profile for a `DrugProgram`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramPkPdProfile {
    pub program_id: DrugProgramId,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_total_ng_ml: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmax_total_ng_ml: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub fu_plasma: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub mw_da: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ic50_nm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub ic90_nm: Option<Decimal>,
    #[serde(default)]
    pub notes: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_unbound_nm: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_u_over_ic50: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub cmin_u_over_ic90: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub peak_trough_ratio: Option<Decimal>,
    #[serde(default)]
    pub coverage_tier: PkPdCoverageTier,
    pub updated_at: DateTime<Utc>,
}

/// Readiness status of an individual pre-BLA CMC checklist item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CmcItemStatus {
    Pass,
    InProgress,
    Risk,
    NotApplicable,
    #[default]
    Unknown,
}

impl CmcItemStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::InProgress => "in_progress",
            Self::Risk => "risk",
            Self::NotApplicable => "not_applicable",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for CmcItemStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CmcItemStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pass" => Ok(Self::Pass),
            "in_progress" => Ok(Self::InProgress),
            "risk" => Ok(Self::Risk),
            "not_applicable" => Ok(Self::NotApplicable),
            "unknown" => Ok(Self::Unknown),
            other => Err(format!("unknown CMC item status: {other}")),
        }
    }
}

/// Single weighted item in a program's modality-specific CMC readiness checklist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmcChecklistItem {
    pub key: String,
    pub label: String,
    pub weight_pct: u8,
    #[serde(default)]
    pub status: CmcItemStatus,
    #[serde(default)]
    pub notes: String,
}

/// Persisted & scored pre-BLA CMC readiness checklist for a `DrugProgram`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramCmcChecklist {
    pub program_id: DrugProgramId,
    pub modality: DrugModality,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pub readiness_score_pct: Option<Decimal>,
    pub readiness_tier: String,
    #[serde(default)]
    pub items: Vec<CmcChecklistItem>,
    pub updated_at: DateTime<Utc>,
}

/// Single methods excerpt extracted from an OA Europe PMC full-text XML or abstract fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodsHint {
    pub category: String,
    pub excerpt: String,
}

/// API response for `GET /api/literature/{id}/methods-hints`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiteratureMethodsHintsResponse {
    pub paper_id: LiteraturePaperId,
    #[serde(default)]
    pub pmcid: Option<String>,
    pub is_open_access: bool,
    pub source: String,
    #[serde(default)]
    pub hints: Vec<MethodsHint>,
}
