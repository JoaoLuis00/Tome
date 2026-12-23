//! Business logic — stateless and deterministic.

pub mod alerts;
pub mod captable_forensics;
pub mod catalyst_rubric;
pub mod catalyst_valuation;
pub mod clinical_evidence;
pub mod competitive_matrix;
pub mod conviction_tree;
pub mod discovery;
pub mod dossier;
pub mod errors;
pub mod filing_extract;
pub mod funds;
pub mod ipo;
pub(crate) mod math;
pub mod moa_exposure;
pub mod moa_radar;
pub mod modality_fit;
pub mod operational_forensics;
pub mod performance;
pub mod portfolio_engine;
pub mod protocol_forensics;
pub mod read_through;
pub mod regulatory_forensics;
pub mod research;
pub mod rnpv;
pub mod safety_forensics;
pub mod scorecard;
pub mod shockwave_arbitrage;
pub mod silent_conviction;
pub mod stat_forensics;
pub mod surrogacy;
pub mod target_biology;
#[cfg(test)]
pub(crate) mod test_fixtures;
pub mod translational_forensics;
pub mod trial_analysis;
