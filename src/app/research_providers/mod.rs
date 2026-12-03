//! Concrete HTTP adapters implementing the research data provider traits.

pub mod clinical_trials;
pub mod sec_edgar;

pub use clinical_trials::ClinicalTrialsGovProvider;
pub use sec_edgar::SecEdgarProvider;
