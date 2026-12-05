//! Concrete HTTP adapters implementing the research data provider traits.

pub mod clinical_trials;
pub mod press_releases;
pub mod sec_13f;
pub mod sec_edgar;

pub use clinical_trials::ClinicalTrialsGovProvider;
pub use press_releases::RssPressReleaseProvider;
pub use sec_13f::Sec13fProvider;
pub use sec_edgar::SecEdgarProvider;
