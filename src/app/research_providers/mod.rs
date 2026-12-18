//! Concrete HTTP adapters implementing the research data provider traits.

pub mod chembl;
pub mod clinical_trials;
pub mod europe_pmc;
pub mod fda_regulatory;
pub mod gtex_hpa;
mod http;
pub mod open_targets;
pub mod openfda;
pub mod press_releases;
pub mod pubchem;
pub mod reactome;
pub mod sec_13f;
pub mod sec_edgar;
pub mod sec_filings_alpha;
pub mod shelf_provenance;
pub mod silent_signals;

pub use chembl::EbiChEmblProvider;
pub use clinical_trials::ClinicalTrialsGovProvider;
pub use europe_pmc::EuropePmcProvider;
pub use fda_regulatory::OpenFdaRegulatoryProvider;
pub use gtex_hpa::GtexHpaProvider;
pub use open_targets::OpenTargetsProvider;
pub use openfda::OpenFdaApiProvider;
pub use press_releases::RssPressReleaseProvider;
pub use pubchem::PubChemProvider;
pub use reactome::ReactomePathwayProvider;
pub use sec_13f::Sec13fProvider;
pub use sec_edgar::SecEdgarProvider;
pub use silent_signals::{AtsJobBoardClient, OpenAlexClient, UsptoPatentsViewClient};
