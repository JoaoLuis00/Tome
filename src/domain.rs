//! Data only, no business logic.
//!
//! Everything here is either persisted (`Asset`, `Transaction`, `Portfolio`)
//! or produced by the Engine and never stored (`Position`,
//! `PositionValuation`, `PortfolioSnapshot`). Nothing in this module knows
//! about SQL, HTTP, or the CLI.

#[macro_use]
mod macros;

pub mod alerts;
pub mod asset;
pub mod captable_forensics;
pub mod catalyst_rubric;
pub mod catalyst_valuation;
pub mod clinical_evidence;
pub mod commercial_ip;
pub mod competitive_matrix;
pub mod conviction;
pub mod discovery;
pub mod errors;
pub mod funds;
pub mod market_calendar;
pub mod moa_exposure;
pub mod moa_radar;
pub mod modality_fit;
pub mod operational_forensics;
pub mod performance;
pub mod portfolio;
pub mod position;
pub mod protocol_forensics;
pub mod read_through;
pub mod research;
pub mod safety_forensics;
pub mod scorecard;
pub mod shockwave_arbitrage;
pub mod silent_conviction;
pub mod snapshot;
pub mod surrogacy;
pub mod target_biology;
pub mod transaction;
pub mod translational_forensics;
