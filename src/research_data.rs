//! Swappable research data provider traits and offline mocks.
//!
//! Mirrors `crate::market_data`: zero I/O in this module so future paid feeds
//! (e.g. FMP, Finnhub, Benzinga, BioPharmCatalyst) can plug in behind the same
//! traits without touching domain types, storage schemas, or UI components.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use thiserror::Error;

use crate::domain::alerts::PressRelease;
use crate::domain::asset::Asset;
use crate::domain::clinical_evidence::{CtGovResultReadout, OpenFdaSearchHit};
use crate::domain::discovery::{Discovery13dgFiling, DiscoveryPdufaEvent};
use crate::domain::funds::{
    AmendmentType, CusipTickerMapping, FundSearchHit, PutCall, TrackedFund,
};
use crate::domain::market_calendar::DiscoveryConferenceEvent;
use crate::domain::modality_fit::PathwayInteractionEdge;
use crate::domain::read_through::ChEmblTargetBenchmark;
use crate::domain::research::{
    AnalystRating, ClinicalTrialSearchHit, LandscapeQuery, SecFiling, SecFilingDocument,
};
use crate::domain::safety_forensics::{
    FaersReactionCount, NormalTissueExpression, TrialSafetyProfile,
};
use crate::domain::target_biology::{
    LiteratureSearchHit, OpenTargetsSearchHit, TargetBiologyProfile,
};
use crate::domain::translational_forensics::MethodsHint;
use crate::ids::{AssetId, ClinicalTrialId};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type StudyResultsBundle = (Vec<CtGovResultReadout>, Option<TrialSafetyProfile>);

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ResearchDataError {
    #[error("provider not configured: {0}")]
    NotConfigured(String),
    #[error("{resource} not found via {provider}")]
    NotFound { provider: String, resource: String },
    #[error("failed to fetch research data from {provider}: {reason}")]
    FetchFailed { provider: String, reason: String },
    #[error("research provider unavailable: {0}")]
    ProviderUnavailable(String),
}

/// Optional per-bank analyst ratings & price targets provider.
///
/// Day 1 uses Yahoo consensus (already fetched via `MarketDataProvider::fundamentals`)
/// plus manual per-bank entries stored in `analyst_ratings`. Plugging in a paid
/// vendor (FMP, Finnhub, Benzinga, TipRanks) populates the same table using
/// `(asset_id, source, external_id)` upserts without overwriting manual rows.
pub trait AnalystRatingsProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_ratings<'a>(
        &'a self,
        asset: &'a Asset,
    ) -> BoxFuture<'a, Result<Vec<AnalystRating>, ResearchDataError>>;
}

/// Default no-op provider when no paid per-bank analyst feed is configured.
#[derive(Debug, Default)]
pub struct NoopAnalystRatingsProvider;

impl AnalystRatingsProvider for NoopAnalystRatingsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_ratings<'a>(
        &'a self,
        _asset: &'a Asset,
    ) -> BoxFuture<'a, Result<Vec<AnalystRating>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// In-memory mock provider for offline tests.
#[derive(Debug, Default, Clone)]
pub struct MockAnalystRatingsProvider {
    ratings: HashMap<AssetId, Vec<AnalystRating>>,
}

impl MockAnalystRatingsProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_ratings(mut self, asset_id: AssetId, ratings: Vec<AnalystRating>) -> Self {
        self.ratings.insert(asset_id, ratings);
        self
    }
}

impl AnalystRatingsProvider for MockAnalystRatingsProvider {
    fn provider_key(&self) -> &'static str {
        "mock"
    }

    fn fetch_ratings<'a>(
        &'a self,
        asset: &'a Asset,
    ) -> BoxFuture<'a, Result<Vec<AnalystRating>, ResearchDataError>> {
        let items = self.ratings.get(&asset.id()).cloned().unwrap_or_default();
        Box::pin(async move { Ok(items) })
    }
}

// ---- Phase 6B: SEC Filings & XBRL Financials Provider Traits ----

/// Output of syncing SEC / regulatory filings for a single asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilingsSyncResult {
    /// 10-digit zero-padded SEC CIK (or provider-specific issuer identifier).
    pub cik: String,
    pub entity_name: Option<String>,
    pub filings: Vec<SecFiling>,
}

/// Normalized XBRL financial figures extracted for a single asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XbrlFinancialsSnapshot {
    pub cik: String,
    pub entity_name: Option<String>,
    pub reporting_currency: String,
    pub cash_and_equivalents: Option<Decimal>,
    pub marketable_securities: Option<Decimal>,
    pub total_debt: Option<Decimal>,
    /// Positive = cash burned per quarter; <= 0 = cash-flow positive.
    pub quarterly_operating_burn: Option<Decimal>,
    pub rd_expense_ttm: Option<Decimal>,
    pub shares_outstanding: Option<Decimal>,
    pub shares_1y_ago: Option<Decimal>,
    pub shares_3y_ago: Option<Decimal>,
    pub period_end_date: Option<NaiveDate>,
}

/// Public SEC issuer directory row `(ticker, cik10, company_title)`.
pub type SecCompanyDirectoryEntry = (String, String, String);

/// Regulatory filings provider (Day 1: free `SecEdgarProvider`; future: global/EU paid aggregator).
pub trait FilingsProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_filings<'a>(
        &'a self,
        asset: &'a Asset,
        cik_override: Option<&'a str>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<FilingsSyncResult, ResearchDataError>>;

    fn fetch_filing_documents<'a>(
        &'a self,
        _cik: &'a str,
        _filings: &'a [SecFiling],
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<SecFilingDocument>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Fetch the public SEC issuer directory `(ticker, cik10, company_title)` from
    /// SEC EDGAR `company_tickers.json`.
    fn fetch_company_directory<'a>(
        &'a self,
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<SecCompanyDirectoryEntry>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// XBRL / fundamental cash & burn provider (Day 1: free `SecEdgarProvider`; future: paid biotech vendor).
pub trait XbrlFinancialsProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_xbrl_financials<'a>(
        &'a self,
        asset: &'a Asset,
        cik_override: Option<&'a str>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<XbrlFinancialsSnapshot, ResearchDataError>>;
}

/// No-op provider used in tests or when filings sync is intentionally disabled.
#[derive(Debug, Default)]
pub struct NoopFilingsProvider;

impl FilingsProvider for NoopFilingsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_filings<'a>(
        &'a self,
        _asset: &'a Asset,
        _cik_override: Option<&'a str>,
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<FilingsSyncResult, ResearchDataError>> {
        Box::pin(async {
            Err(ResearchDataError::NotConfigured(
                "no SEC filings provider is configured".into(),
            ))
        })
    }
}

/// No-op provider used in tests or when XBRL sync is intentionally disabled.
#[derive(Debug, Default)]
pub struct NoopXbrlFinancialsProvider;

impl XbrlFinancialsProvider for NoopXbrlFinancialsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_xbrl_financials<'a>(
        &'a self,
        _asset: &'a Asset,
        _cik_override: Option<&'a str>,
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<XbrlFinancialsSnapshot, ResearchDataError>> {
        Box::pin(async {
            Err(ResearchDataError::NotConfigured(
                "no XBRL financials provider is configured".into(),
            ))
        })
    }
}

/// Provider trait for searching and fetching ClinicalTrials.gov (or paid clinical intelligence)
/// studies by sponsor/query or NCT identifier.
pub trait ClinicalTrialsProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn search_studies<'a>(
        &'a self,
        query: &'a str,
        sponsor: Option<&'a str>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>>;

    fn fetch_study<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<ClinicalTrialSearchHit, ResearchDataError>>;

    fn search_landscape<'a>(
        &'a self,
        query: &'a LandscapeQuery,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>>;

    fn fetch_study_results<'a>(
        &'a self,
        _nct_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<CtGovResultReadout>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Fetch both structured efficacy readouts and arm-level safety/disposition profile
    /// from ClinicalTrials.gov `resultsSection` in a single request.
    fn fetch_study_results_bundle<'a>(
        &'a self,
        _trial_id: ClinicalTrialId,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<StudyResultsBundle, ResearchDataError>> {
        Box::pin(async move {
            let readouts = self.fetch_study_results(nct_id).await?;
            Ok((readouts, None))
        })
    }

    /// Search industry/public-sponsor Phase 2/3 trials entering pivotal windows or
    /// recently starting randomized Phase 2b/3 arms.
    fn search_trial_inflections<'a>(
        &'a self,
        _today: NaiveDate,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Default no-op clinical trials provider used when no live trials source is wired.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopClinicalTrialsProvider;

impl ClinicalTrialsProvider for NoopClinicalTrialsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn search_studies<'a>(
        &'a self,
        _query: &'a str,
        _sponsor: Option<&'a str>,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        Box::pin(async {
            Err(ResearchDataError::NotConfigured(
                "no clinical trials provider is configured".into(),
            ))
        })
    }

    fn fetch_study<'a>(
        &'a self,
        _nct_id: &'a str,
    ) -> BoxFuture<'a, Result<ClinicalTrialSearchHit, ResearchDataError>> {
        Box::pin(async {
            Err(ResearchDataError::NotConfigured(
                "no clinical trials provider is configured".into(),
            ))
        })
    }

    fn search_landscape<'a>(
        &'a self,
        _query: &'a LandscapeQuery,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        Box::pin(async {
            Err(ResearchDataError::NotConfigured(
                "no clinical trials provider is configured".into(),
            ))
        })
    }
}

/// Raw holding row returned by an `InstitutionalHoldingsProvider` (pre-persistence).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched13fHolding {
    pub cusip: String,
    pub put_call: PutCall,
    pub issuer_name: String,
    pub title_of_class: String,
    pub shares: Decimal,
    pub value_usd: Decimal,
}

/// Raw quarterly Form 13F-HR (or 13F-HR/A) filing returned by an `InstitutionalHoldingsProvider`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched13fFiling {
    pub accession_number: String,
    pub period_of_report: NaiveDate,
    pub filing_date: NaiveDate,
    pub is_amendment: bool,
    pub amendment_type: Option<AmendmentType>,
    pub holdings: Vec<Fetched13fHolding>,
}

/// Institutional 13F holdings & CUSIP mapping provider (Day 1: free `Sec13fProvider`
/// over `data.sec.gov` + cached OpenFIGI; future: WhaleWisdom / FMP full-market feed).
pub trait InstitutionalHoldingsProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_13f_filings<'a>(
        &'a self,
        cik: &'a str,
        max_quarters: usize,
        known_accessions: &'a HashSet<String>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Fetched13fFiling>, ResearchDataError>>;

    fn resolve_cusips<'a>(
        &'a self,
        cusips: &'a [String],
        openfigi_api_key: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<CusipTickerMapping>, ResearchDataError>>;

    fn search_managers<'a>(
        &'a self,
        query: &'a str,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<FundSearchHit>, ResearchDataError>>;

    /// Poll EDGAR submissions for a tracked fund CIK to catch recent Schedule 13D/13G
    /// (>5% beneficial ownership) filings since `since`.
    fn fetch_fund_beneficial_ownership_filings<'a>(
        &'a self,
        _fund: &'a TrackedFund,
        _since: NaiveDate,
        _known_accessions: &'a HashSet<String>,
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Discovery13dgFiling>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Default no-op institutional holdings provider when no 13F source is configured.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopInstitutionalHoldingsProvider;

impl InstitutionalHoldingsProvider for NoopInstitutionalHoldingsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_13f_filings<'a>(
        &'a self,
        _cik: &'a str,
        _max_quarters: usize,
        _known_accessions: &'a HashSet<String>,
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Fetched13fFiling>, ResearchDataError>> {
        Box::pin(async {
            Err(ResearchDataError::NotConfigured(
                "no institutional holdings (13F) provider is configured".into(),
            ))
        })
    }

    fn resolve_cusips<'a>(
        &'a self,
        _cusips: &'a [String],
        _openfigi_api_key: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<CusipTickerMapping>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn search_managers<'a>(
        &'a self,
        _query: &'a str,
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<FundSearchHit>, ResearchDataError>> {
        Box::pin(async {
            Err(ResearchDataError::NotConfigured(
                "no institutional holdings (13F) provider is configured".into(),
            ))
        })
    }
}

/// Press release provider (Phase 6E).
///
/// Day 1 implementation is `RssPressReleaseProvider` (wire-filtered Yahoo Finance
/// RSS + optional per-asset direct Company IR RSS). Future paid newswires plug in
/// behind this trait.
pub trait PressReleaseProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_press_releases<'a>(
        &'a self,
        asset: &'a Asset,
        ir_rss_url: Option<&'a str>,
        keywords: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<PressRelease>, ResearchDataError>>;

    /// Scan institutional newswires for upcoming FDA PDUFA target action dates
    /// announced for untracked or tracked biotech issuers.
    fn fetch_upcoming_pdufa_events<'a>(
        &'a self,
        _today: NaiveDate,
    ) -> BoxFuture<'a, Result<Vec<DiscoveryPdufaEvent>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Scan institutional newswires for upcoming major medical conference
    /// presentations (ASCO, ESMO, ASH, AACR, AAN, ADA, etc.) across the broader
    /// biotech universe.
    fn fetch_upcoming_conference_events<'a>(
        &'a self,
        _today: NaiveDate,
    ) -> BoxFuture<'a, Result<Vec<DiscoveryConferenceEvent>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Default no-op press release provider returning empty results.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPressReleaseProvider;

impl PressReleaseProvider for NoopPressReleaseProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_press_releases<'a>(
        &'a self,
        _asset: &'a Asset,
        _ir_rss_url: Option<&'a str>,
        _keywords: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<PressRelease>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Target biology provider (Phase 7B — Open Targets Platform GraphQL v4).
pub trait TargetBiologyProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn search_targets<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenTargetsSearchHit>, ResearchDataError>>;

    fn fetch_target_profile<'a>(
        &'a self,
        ensembl_id: &'a str,
    ) -> BoxFuture<'a, Result<TargetBiologyProfile, ResearchDataError>>;
}

/// Default no-op target biology provider returning empty search results.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopTargetBiologyProvider;

impl TargetBiologyProvider for NoopTargetBiologyProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn search_targets<'a>(
        &'a self,
        _query: &'a str,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenTargetsSearchHit>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn fetch_target_profile<'a>(
        &'a self,
        _ensembl_id: &'a str,
    ) -> BoxFuture<'a, Result<TargetBiologyProfile, ResearchDataError>> {
        Box::pin(async {
            Err(ResearchDataError::NotConfigured(
                "no target biology provider is configured".into(),
            ))
        })
    }
}

/// Scientific literature provider (Phase 7B — Europe PMC REST API).
pub trait LiteratureProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn search_papers<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<LiteratureSearchHit>, ResearchDataError>>;

    /// OA-aware methods excerpt fetcher (Phase 8C — Europe PMC `fullTextXML` with
    /// graceful fallback to `abstract_fallback` or `unavailable`).
    fn fetch_oa_methods_hints<'a>(
        &'a self,
        _pmcid: Option<&'a str>,
        fallback_abstract: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(String, Vec<MethodsHint>), ResearchDataError>> {
        let abs = fallback_abstract
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Box::pin(async move {
            if let Some(text) = abs {
                let hints = extract_fallback_methods_hints(&text);
                if !hints.is_empty() {
                    return Ok(("abstract_fallback".to_string(), hints));
                }
            }
            Ok(("unavailable".to_string(), Vec::new()))
        })
    }
}

fn extract_fallback_methods_hints(text: &str) -> Vec<MethodsHint> {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let rules: [(&str, &[&str]); 4] = [
        (
            "randomization",
            &["randomiz", "randomis", "randomly assigned", "1:1", "2:1"],
        ),
        (
            "blinding",
            &["blinded", "double-blind", "masked", "placebo-controlled"],
        ),
        (
            "sample_size",
            &[
                "sample size",
                "power",
                "n =",
                "n=",
                "patients were enrolled",
            ],
        ),
        (
            "pk_pd",
            &[
                "pharmacokinetic",
                "cmin",
                "cmax",
                "ic50",
                "ic90",
                "half-life",
                "trough",
                "unbound",
            ],
        ),
    ];
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for sentence in normalized.split(['.', ';']) {
        let s = sentence.trim();
        if s.len() < 20 {
            continue;
        }
        let lower = s.to_ascii_lowercase();
        for (cat, kws) in &rules {
            if seen.contains(*cat) {
                continue;
            }
            if kws.iter().any(|k| lower.contains(k)) {
                seen.insert(*cat);
                let excerpt: String = s.chars().take(260).collect();
                out.push(MethodsHint {
                    category: (*cat).to_string(),
                    excerpt,
                });
                break;
            }
        }
        if out.len() >= 4 {
            break;
        }
    }
    out
}

/// Optional EBI ChEMBL target-level class precedent & potency benchmark provider (Phase 8C).
pub trait ChEmblProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_target_benchmark<'a>(
        &'a self,
        hgnc_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChEmblTargetBenchmark>, ResearchDataError>>;
}

/// Default no-op ChEMBL provider for offline tests or when disabled.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopChEmblProvider;

impl ChEmblProvider for NoopChEmblProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_target_benchmark<'a>(
        &'a self,
        _hgnc_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChEmblTargetBenchmark>, ResearchDataError>> {
        Box::pin(async { Ok(None) })
    }
}

/// Optional normal-tissue baseline gene expression provider (Phase 9A Feature #2 —
/// GTEx Portal API v2 + Human Protein Atlas JSON).
pub trait TissueExpressionProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_normal_expression<'a>(
        &'a self,
        gene_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Vec<NormalTissueExpression>, ResearchDataError>>;
}

/// Default no-op tissue expression provider returning empty profiles.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopTissueExpressionProvider;

impl TissueExpressionProvider for NoopTissueExpressionProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_normal_expression<'a>(
        &'a self,
        _gene_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Vec<NormalTissueExpression>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Optional directed pathway interaction provider (Phase 9B Feature #7 —
/// Reactome Content Service REST API) feeding the oncology escape-pathway stress tester.
pub trait PathwayInteractionProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn fetch_pathway_interactions<'a>(
        &'a self,
        gene_symbol: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<PathwayInteractionEdge>, ResearchDataError>>;
}

/// Default no-op pathway interaction provider returning empty edge lists.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPathwayInteractionProvider;

impl PathwayInteractionProvider for NoopPathwayInteractionProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn fetch_pathway_interactions<'a>(
        &'a self,
        _gene_symbol: &'a str,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<PathwayInteractionEdge>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Default no-op literature provider returning empty results.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopLiteratureProvider;

impl LiteratureProvider for NoopLiteratureProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn search_papers<'a>(
        &'a self,
        _query: &'a str,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<LiteratureSearchHit>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// openFDA drug labeling provider (Phase 7C — `api.fda.gov/drug/label.json`).
pub trait OpenFdaProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;

    fn search_labels<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenFdaSearchHit>, ResearchDataError>>;

    /// Lightweight single-call openFDA FAERS top adverse reaction count query.
    fn fetch_faers_top_reactions<'a>(
        &'a self,
        _generic_name: &'a str,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FaersReactionCount>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Default no-op openFDA provider returning empty results.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopOpenFdaProvider;

impl OpenFdaProvider for NoopOpenFdaProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }

    fn search_labels<'a>(
        &'a self,
        _query: &'a str,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenFdaSearchHit>, ResearchDataError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Offline in-memory mock implementing `FilingsProvider`, `XbrlFinancialsProvider`,
/// `ClinicalTrialsProvider`, `InstitutionalHoldingsProvider`, `PressReleaseProvider`,
/// `TargetBiologyProvider`, and `LiteratureProvider`.
#[derive(Debug, Default, Clone)]
pub struct MockResearchProvider {
    filings: HashMap<AssetId, FilingsSyncResult>,
    filings_by_ticker: HashMap<String, FilingsSyncResult>,
    filing_documents: HashMap<AssetId, Vec<SecFilingDocument>>,
    xbrl: HashMap<AssetId, XbrlFinancialsSnapshot>,
    xbrl_by_ticker: HashMap<String, XbrlFinancialsSnapshot>,
    trials: HashMap<String, ClinicalTrialSearchHit>,
    trial_results: HashMap<String, Vec<CtGovResultReadout>>,
    trial_safety_profiles: HashMap<String, TrialSafetyProfile>,
    trial_searches: HashMap<String, Vec<ClinicalTrialSearchHit>>,
    trial_inflection_hits: Vec<ClinicalTrialSearchHit>,
    fund_13f: HashMap<String, Vec<Fetched13fFiling>>,
    fund_13dg: HashMap<String, Vec<Discovery13dgFiling>>,
    cusip_mappings: HashMap<String, CusipTickerMapping>,
    cusip_error: Option<String>,
    manager_hits: Vec<FundSearchHit>,
    press_releases: HashMap<AssetId, Vec<PressRelease>>,
    target_searches: HashMap<String, Vec<OpenTargetsSearchHit>>,
    target_profiles: HashMap<String, TargetBiologyProfile>,
    literature_searches: HashMap<String, Vec<LiteratureSearchHit>>,
    oa_methods_hints: HashMap<String, Vec<MethodsHint>>,
    fda_searches: HashMap<String, Vec<OpenFdaSearchHit>>,
    faers_reactions: HashMap<String, Vec<FaersReactionCount>>,
    chembl_benchmarks: HashMap<String, ChEmblTargetBenchmark>,
    company_directory: Vec<(String, String, String)>,
    pdufa_events: Vec<DiscoveryPdufaEvent>,
    conference_events: Vec<DiscoveryConferenceEvent>,
    require_user_agent: bool,
}

impl MockResearchProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn require_user_agent(mut self, required: bool) -> Self {
        self.require_user_agent = required;
        self
    }

    pub fn with_filings(mut self, asset_id: AssetId, result: FilingsSyncResult) -> Self {
        self.filings.insert(asset_id, result);
        self
    }

    pub fn with_filings_by_ticker(
        mut self,
        ticker: impl Into<String>,
        result: FilingsSyncResult,
    ) -> Self {
        self.filings_by_ticker
            .insert(ticker.into().trim().to_ascii_uppercase(), result);
        self
    }

    pub fn with_filing_documents(
        mut self,
        asset_id: AssetId,
        docs: Vec<SecFilingDocument>,
    ) -> Self {
        self.filing_documents.insert(asset_id, docs);
        self
    }

    pub fn with_xbrl(mut self, asset_id: AssetId, snapshot: XbrlFinancialsSnapshot) -> Self {
        self.xbrl.insert(asset_id, snapshot);
        self
    }

    pub fn with_xbrl_by_ticker(
        mut self,
        ticker: impl Into<String>,
        snapshot: XbrlFinancialsSnapshot,
    ) -> Self {
        self.xbrl_by_ticker
            .insert(ticker.into().trim().to_ascii_uppercase(), snapshot);
        self
    }

    pub fn with_trial(mut self, hit: ClinicalTrialSearchHit) -> Self {
        self.trials.insert(hit.nct_id.to_ascii_uppercase(), hit);
        self
    }

    pub fn with_trial_results(
        mut self,
        nct_id: impl Into<String>,
        readouts: Vec<CtGovResultReadout>,
    ) -> Self {
        self.trial_results
            .insert(nct_id.into().trim().to_ascii_uppercase(), readouts);
        self
    }

    pub fn with_oa_methods_hints(
        mut self,
        pmcid: impl Into<String>,
        hints: Vec<MethodsHint>,
    ) -> Self {
        self.oa_methods_hints
            .insert(pmcid.into().trim().to_ascii_uppercase(), hints);
        self
    }

    pub fn with_chembl_benchmark(mut self, benchmark: ChEmblTargetBenchmark) -> Self {
        self.chembl_benchmarks
            .insert(benchmark.hgnc_symbol.trim().to_ascii_uppercase(), benchmark);
        self
    }

    pub fn with_trial_safety_profile(
        mut self,
        nct_id: impl Into<String>,
        profile: TrialSafetyProfile,
    ) -> Self {
        self.trial_safety_profiles
            .insert(nct_id.into().trim().to_ascii_uppercase(), profile);
        self
    }

    pub fn with_fda_search(
        mut self,
        query: impl Into<String>,
        hits: Vec<OpenFdaSearchHit>,
    ) -> Self {
        self.fda_searches
            .insert(query.into().trim().to_ascii_lowercase(), hits);
        self
    }

    pub fn with_faers_reactions(
        mut self,
        generic_name: impl Into<String>,
        reactions: Vec<FaersReactionCount>,
    ) -> Self {
        self.faers_reactions
            .insert(generic_name.into().trim().to_ascii_lowercase(), reactions);
        self
    }

    pub fn with_trial_search(
        mut self,
        key: impl Into<String>,
        hits: Vec<ClinicalTrialSearchHit>,
    ) -> Self {
        self.trial_searches
            .insert(key.into().trim().to_ascii_lowercase(), hits);
        self
    }

    pub fn with_13f_filings(
        mut self,
        cik: impl Into<String>,
        filings: Vec<Fetched13fFiling>,
    ) -> Self {
        let normalized = crate::domain::research::normalize_sec_cik(&cik.into())
            .unwrap_or_else(|_| String::new());
        self.fund_13f.insert(normalized, filings);
        self
    }

    pub fn with_beneficial_ownership_filings(
        mut self,
        cik: impl Into<String>,
        filings: Vec<Discovery13dgFiling>,
    ) -> Self {
        let normalized = crate::domain::research::normalize_sec_cik(&cik.into())
            .unwrap_or_else(|_| String::new());
        self.fund_13dg.insert(normalized, filings);
        self
    }

    pub fn with_inflection_hits(mut self, hits: Vec<ClinicalTrialSearchHit>) -> Self {
        self.trial_inflection_hits = hits;
        self
    }

    pub fn with_cusip_mapping(mut self, mapping: CusipTickerMapping) -> Self {
        self.cusip_mappings
            .insert(mapping.cusip.to_ascii_uppercase(), mapping);
        self
    }

    pub fn with_cusip_error(mut self, reason: impl Into<String>) -> Self {
        self.cusip_error = Some(reason.into());
        self
    }

    pub fn with_manager_hits(mut self, hits: Vec<FundSearchHit>) -> Self {
        self.manager_hits = hits;
        self
    }

    pub fn with_press_releases(mut self, asset_id: AssetId, prs: Vec<PressRelease>) -> Self {
        self.press_releases.insert(asset_id, prs);
        self
    }

    pub fn with_company_directory(mut self, entries: Vec<(String, String, String)>) -> Self {
        self.company_directory = entries;
        self
    }

    pub fn with_pdufa_events(mut self, events: Vec<DiscoveryPdufaEvent>) -> Self {
        self.pdufa_events = events;
        self
    }

    pub fn with_conference_events(mut self, events: Vec<DiscoveryConferenceEvent>) -> Self {
        self.conference_events = events;
        self
    }

    pub fn with_target_search(
        mut self,
        query: impl Into<String>,
        hits: Vec<OpenTargetsSearchHit>,
    ) -> Self {
        self.target_searches
            .insert(query.into().trim().to_ascii_lowercase(), hits);
        self
    }

    pub fn with_target_profile(mut self, profile: TargetBiologyProfile) -> Self {
        self.target_profiles
            .insert(profile.ensembl_id.trim().to_ascii_uppercase(), profile);
        self
    }

    pub fn with_literature_search(
        mut self,
        query: impl Into<String>,
        hits: Vec<LiteratureSearchHit>,
    ) -> Self {
        self.literature_searches
            .insert(query.into().trim().to_ascii_lowercase(), hits);
        self
    }
}

impl FilingsProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_sec"
    }

    fn fetch_filings<'a>(
        &'a self,
        asset: &'a Asset,
        _cik_override: Option<&'a str>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<FilingsSyncResult, ResearchDataError>> {
        let missing_ua = self.require_user_agent && user_agent.trim().is_empty();
        let ticker = asset.ticker().as_str().to_string();
        let res = self.filings.get(&asset.id()).cloned().or_else(|| {
            self.filings_by_ticker
                .get(&ticker.to_ascii_uppercase())
                .cloned()
                .map(|mut r| {
                    for f in &mut r.filings {
                        f.asset_id = asset.id();
                    }
                    r
                })
        });
        Box::pin(async move {
            if missing_ua {
                return Err(ResearchDataError::NotConfigured(
                    "SEC User-Agent is not configured".into(),
                ));
            }
            res.ok_or_else(|| ResearchDataError::FetchFailed {
                provider: "mock_sec".into(),
                reason: format!("no mock filings configured for {ticker}"),
            })
        })
    }

    fn fetch_filing_documents<'a>(
        &'a self,
        _cik: &'a str,
        filings: &'a [SecFiling],
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<SecFilingDocument>, ResearchDataError>> {
        let missing_ua = self.require_user_agent && user_agent.trim().is_empty();
        let wanted_accs: HashSet<String> =
            filings.iter().map(|f| f.accession_number.clone()).collect();
        let mut matched = Vec::new();
        if let Some(first) = filings.first()
            && let Some(docs) = self.filing_documents.get(&first.asset_id)
        {
            for d in docs {
                if wanted_accs.contains(&d.accession_number) {
                    matched.push(d.clone());
                }
            }
        }
        Box::pin(async move {
            if missing_ua {
                return Err(ResearchDataError::NotConfigured(
                    "SEC User-Agent is not configured".into(),
                ));
            }
            Ok(matched)
        })
    }

    fn fetch_company_directory<'a>(
        &'a self,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<SecCompanyDirectoryEntry>, ResearchDataError>> {
        let missing_ua = self.require_user_agent && user_agent.trim().is_empty();
        let entries = self.company_directory.clone();
        Box::pin(async move {
            if missing_ua {
                return Err(ResearchDataError::NotConfigured(
                    "SEC User-Agent is not configured".into(),
                ));
            }
            Ok(entries)
        })
    }
}

impl XbrlFinancialsProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_sec"
    }

    fn fetch_xbrl_financials<'a>(
        &'a self,
        asset: &'a Asset,
        _cik_override: Option<&'a str>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<XbrlFinancialsSnapshot, ResearchDataError>> {
        let missing_ua = self.require_user_agent && user_agent.trim().is_empty();
        let ticker = asset.ticker().as_str().to_string();
        let res = self.xbrl.get(&asset.id()).cloned().or_else(|| {
            self.xbrl_by_ticker
                .get(&ticker.to_ascii_uppercase())
                .cloned()
        });
        Box::pin(async move {
            if missing_ua {
                return Err(ResearchDataError::NotConfigured(
                    "SEC User-Agent is not configured".into(),
                ));
            }
            res.ok_or_else(|| ResearchDataError::FetchFailed {
                provider: "mock_sec".into(),
                reason: format!("no mock XBRL snapshot configured for {ticker}"),
            })
        })
    }
}

impl ClinicalTrialsProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_clinicaltrials"
    }

    fn search_studies<'a>(
        &'a self,
        query: &'a str,
        sponsor: Option<&'a str>,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        let q_trim = query.trim().to_ascii_lowercase();
        let s_trim = sponsor.map(str::trim).unwrap_or("").to_ascii_lowercase();
        let page_size = if limit == 0 { 20 } else { limit };
        let exact_key = if !s_trim.is_empty() { &s_trim } else { &q_trim };
        let exact = self.trial_searches.get(exact_key).cloned().map(|hits| {
            if !s_trim.is_empty() && !q_trim.is_empty() {
                hits.into_iter()
                    .filter(|hit| {
                        hit.nct_id.to_ascii_lowercase().contains(&q_trim)
                            || hit.brief_title.to_ascii_lowercase().contains(&q_trim)
                            || hit
                                .interventions
                                .iter()
                                .any(|i| i.to_ascii_lowercase().contains(&q_trim))
                            || hit
                                .conditions
                                .iter()
                                .any(|c| c.to_ascii_lowercase().contains(&q_trim))
                    })
                    .collect()
            } else {
                hits
            }
        });
        let fallback_hits: Vec<ClinicalTrialSearchHit> = if exact.is_none() {
            let mut matched: Vec<ClinicalTrialSearchHit> = self
                .trials
                .values()
                .filter(|hit| {
                    let sponsor_ok =
                        s_trim.is_empty() || hit.sponsor.to_ascii_lowercase().contains(&s_trim);
                    let query_ok = q_trim.is_empty()
                        || hit.nct_id.to_ascii_lowercase().contains(&q_trim)
                        || hit.sponsor.to_ascii_lowercase().contains(&q_trim)
                        || hit.brief_title.to_ascii_lowercase().contains(&q_trim)
                        || hit
                            .interventions
                            .iter()
                            .any(|i| i.to_ascii_lowercase().contains(&q_trim))
                        || hit
                            .conditions
                            .iter()
                            .any(|c| c.to_ascii_lowercase().contains(&q_trim));
                    sponsor_ok && query_ok
                })
                .cloned()
                .collect();
            matched.sort_by(|a, b| a.nct_id.cmp(&b.nct_id));
            matched
        } else {
            Vec::new()
        };
        Box::pin(async move {
            let mut rows = exact.unwrap_or(fallback_hits);
            if rows.len() > page_size {
                rows.truncate(page_size);
            }
            Ok(rows)
        })
    }

    fn fetch_study<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<ClinicalTrialSearchHit, ResearchDataError>> {
        let key = nct_id.trim().to_ascii_uppercase();
        let res = self.trials.get(&key).cloned();
        Box::pin(async move {
            res.ok_or_else(|| ResearchDataError::NotFound {
                provider: "mock_clinicaltrials".into(),
                resource: key,
            })
        })
    }

    fn search_landscape<'a>(
        &'a self,
        query: &'a LandscapeQuery,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        let cond = query.condition.trim().to_ascii_lowercase();
        let terms = query.terms.trim().to_ascii_lowercase();
        let statuses: Vec<String> = query
            .statuses
            .iter()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .collect();
        let phases: Vec<String> = query
            .phases
            .iter()
            .map(|p| p.trim().to_ascii_lowercase().replace([' ', '_'], ""))
            .filter(|p| !p.is_empty())
            .collect();
        let limit = if query.limit == 0 { 40 } else { query.limit };

        let mut matched: Vec<ClinicalTrialSearchHit> = self
            .trials
            .values()
            .filter(|hit| {
                let cond_ok = cond.is_empty()
                    || hit
                        .conditions
                        .iter()
                        .any(|c| c.to_ascii_lowercase().contains(&cond))
                    || hit.brief_title.to_ascii_lowercase().contains(&cond);
                let terms_ok = terms.is_empty()
                    || hit.brief_title.to_ascii_lowercase().contains(&terms)
                    || hit
                        .interventions
                        .iter()
                        .any(|i| i.to_ascii_lowercase().contains(&terms))
                    || hit
                        .conditions
                        .iter()
                        .any(|c| c.to_ascii_lowercase().contains(&terms))
                    || hit.sponsor.to_ascii_lowercase().contains(&terms);
                let status_ok = statuses.is_empty()
                    || statuses
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(hit.overall_status.trim()));
                let normalized_phase = hit.phase.to_ascii_lowercase().replace([' ', '_'], "");
                let phase_ok =
                    phases.is_empty() || phases.iter().any(|p| normalized_phase.contains(p));
                cond_ok && terms_ok && status_ok && phase_ok
            })
            .cloned()
            .collect();
        matched.sort_by(|a, b| a.nct_id.cmp(&b.nct_id));
        if matched.len() > limit {
            matched.truncate(limit);
        }
        Box::pin(async move { Ok(matched) })
    }

    fn fetch_study_results<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<CtGovResultReadout>, ResearchDataError>> {
        let key = nct_id.trim().to_ascii_uppercase();
        let res = self.trial_results.get(&key).cloned().unwrap_or_default();
        Box::pin(async move { Ok(res) })
    }

    fn fetch_study_results_bundle<'a>(
        &'a self,
        trial_id: ClinicalTrialId,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<StudyResultsBundle, ResearchDataError>> {
        let key = nct_id.trim().to_ascii_uppercase();
        let readouts = self.trial_results.get(&key).cloned().unwrap_or_default();
        let safety = self.trial_safety_profiles.get(&key).cloned().map(|mut p| {
            p.trial_id = trial_id;
            p
        });
        Box::pin(async move { Ok((readouts, safety)) })
    }

    fn search_trial_inflections<'a>(
        &'a self,
        _today: NaiveDate,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        let mut hits = self.trial_inflection_hits.clone();
        let page_size = if limit == 0 { 40 } else { limit };
        if hits.len() > page_size {
            hits.truncate(page_size);
        }
        Box::pin(async move { Ok(hits) })
    }
}

impl InstitutionalHoldingsProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_sec_13f"
    }

    fn fetch_13f_filings<'a>(
        &'a self,
        cik: &'a str,
        max_quarters: usize,
        known_accessions: &'a HashSet<String>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Fetched13fFiling>, ResearchDataError>> {
        let missing_ua = self.require_user_agent && user_agent.trim().is_empty();
        let norm = crate::domain::research::normalize_sec_cik(cik).unwrap_or_else(|_| cik.into());
        let filings = self.fund_13f.get(&norm).cloned();
        let known = known_accessions.clone();
        Box::pin(async move {
            if missing_ua {
                return Err(ResearchDataError::NotConfigured(
                    "SEC User-Agent is not configured".into(),
                ));
            }
            let Some(mut list) = filings else {
                return Err(ResearchDataError::NotFound {
                    provider: "mock_sec_13f".into(),
                    resource: norm,
                });
            };
            if max_quarters > 0 {
                let mut distinct_periods: Vec<NaiveDate> =
                    list.iter().map(|f| f.period_of_report).collect();
                distinct_periods.sort();
                distinct_periods.dedup();
                distinct_periods.reverse();
                distinct_periods.truncate(max_quarters);
                list.retain(|f| distinct_periods.contains(&f.period_of_report));
            }
            list.retain(|f| !known.contains(&f.accession_number));
            Ok(list)
        })
    }

    fn resolve_cusips<'a>(
        &'a self,
        cusips: &'a [String],
        _openfigi_api_key: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<CusipTickerMapping>, ResearchDataError>> {
        if let Some(reason) = self.cusip_error.clone() {
            return Box::pin(async move {
                Err(ResearchDataError::FetchFailed {
                    provider: "mock_openfigi".into(),
                    reason,
                })
            });
        }
        let resolved: Vec<CusipTickerMapping> = cusips
            .iter()
            .filter_map(|c| self.cusip_mappings.get(&c.to_ascii_uppercase()).cloned())
            .collect();
        Box::pin(async move { Ok(resolved) })
    }

    fn search_managers<'a>(
        &'a self,
        query: &'a str,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<FundSearchHit>, ResearchDataError>> {
        let missing_ua = self.require_user_agent && user_agent.trim().is_empty();
        let q = query.trim().to_ascii_lowercase();
        let hits: Vec<FundSearchHit> = self
            .manager_hits
            .iter()
            .filter(|h| {
                q.is_empty()
                    || h.name.to_ascii_lowercase().contains(&q)
                    || h.cik.contains(&q)
                    || h.cik.trim_start_matches('0').contains(&q)
            })
            .cloned()
            .collect();
        Box::pin(async move {
            if missing_ua {
                return Err(ResearchDataError::NotConfigured(
                    "SEC User-Agent is not configured".into(),
                ));
            }
            Ok(hits)
        })
    }

    fn fetch_fund_beneficial_ownership_filings<'a>(
        &'a self,
        fund: &'a TrackedFund,
        since: NaiveDate,
        known_accessions: &'a HashSet<String>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Discovery13dgFiling>, ResearchDataError>> {
        let missing_ua = self.require_user_agent && user_agent.trim().is_empty();
        let norm = crate::domain::research::normalize_sec_cik(&fund.cik)
            .unwrap_or_else(|_| fund.cik.clone());
        let rows: Vec<Discovery13dgFiling> = self
            .fund_13dg
            .get(&norm)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f.filing_date >= since && !known_accessions.contains(&f.accession_number))
            .map(|mut f| {
                f.fund_id = fund.id;
                f.fund_short_name = fund.short_name.clone();
                f
            })
            .collect();
        Box::pin(async move {
            if missing_ua {
                return Err(ResearchDataError::NotConfigured(
                    "SEC User-Agent is not configured".into(),
                ));
            }
            Ok(rows)
        })
    }
}

impl PressReleaseProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_rss"
    }

    fn fetch_press_releases<'a>(
        &'a self,
        asset: &'a Asset,
        _ir_rss_url: Option<&'a str>,
        _keywords: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<PressRelease>, ResearchDataError>> {
        let rows = self
            .press_releases
            .get(&asset.id())
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(rows) })
    }

    fn fetch_upcoming_pdufa_events<'a>(
        &'a self,
        today: NaiveDate,
    ) -> BoxFuture<'a, Result<Vec<DiscoveryPdufaEvent>, ResearchDataError>> {
        let events: Vec<DiscoveryPdufaEvent> = self
            .pdufa_events
            .iter()
            .filter(|e| e.pdufa_date >= today)
            .cloned()
            .collect();
        Box::pin(async move { Ok(events) })
    }

    fn fetch_upcoming_conference_events<'a>(
        &'a self,
        today: NaiveDate,
    ) -> BoxFuture<'a, Result<Vec<DiscoveryConferenceEvent>, ResearchDataError>> {
        let events: Vec<DiscoveryConferenceEvent> = self
            .conference_events
            .iter()
            .filter(|e| e.event_date >= today)
            .cloned()
            .collect();
        Box::pin(async move { Ok(events) })
    }
}

impl TargetBiologyProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_open_targets"
    }

    fn search_targets<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenTargetsSearchHit>, ResearchDataError>> {
        let key = query.trim().to_ascii_lowercase();
        if key.is_empty() || limit == 0 {
            return Box::pin(async { Ok(Vec::new()) });
        }
        let hits: Vec<OpenTargetsSearchHit> = self
            .target_searches
            .get(&key)
            .cloned()
            .unwrap_or_else(|| {
                let mut matched: Vec<OpenTargetsSearchHit> = self
                    .target_profiles
                    .values()
                    .filter(|p| {
                        p.approved_symbol.to_ascii_lowercase().contains(&key)
                            || p.approved_name.to_ascii_lowercase().contains(&key)
                            || p.ensembl_id.to_ascii_lowercase() == key
                    })
                    .map(|p| OpenTargetsSearchHit {
                        ensembl_id: p.ensembl_id.clone(),
                        approved_symbol: p.approved_symbol.clone(),
                        approved_name: p.approved_name.clone(),
                        description: p.function_descriptions.first().cloned(),
                    })
                    .collect();
                matched.sort_by(|a, b| a.ensembl_id.cmp(&b.ensembl_id));
                matched
            })
            .into_iter()
            .take(limit)
            .collect();
        Box::pin(async move { Ok(hits) })
    }

    fn fetch_target_profile<'a>(
        &'a self,
        ensembl_id: &'a str,
    ) -> BoxFuture<'a, Result<TargetBiologyProfile, ResearchDataError>> {
        let key = ensembl_id.trim().to_ascii_uppercase();
        let profile = self.target_profiles.get(&key).cloned();
        Box::pin(async move {
            profile.ok_or_else(|| ResearchDataError::NotFound {
                provider: "mock_open_targets".into(),
                resource: key,
            })
        })
    }
}

impl LiteratureProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_europe_pmc"
    }

    fn search_papers<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<LiteratureSearchHit>, ResearchDataError>> {
        let key = query.trim().to_ascii_lowercase();
        if key.is_empty() || limit == 0 {
            return Box::pin(async { Ok(Vec::new()) });
        }
        let hits: Vec<LiteratureSearchHit> = self
            .literature_searches
            .get(&key)
            .cloned()
            .unwrap_or_else(|| {
                let mut seen = std::collections::HashSet::new();
                let mut matched: Vec<LiteratureSearchHit> = self
                    .literature_searches
                    .iter()
                    .filter(|(k, _)| key.contains(k.as_str()) || k.contains(key.as_str()))
                    .flat_map(|(_, v)| v.iter().cloned())
                    .filter(|h| seen.insert(h.external_key.to_ascii_lowercase()))
                    .collect();
                matched.sort_by(|a, b| a.external_key.cmp(&b.external_key));
                matched
            })
            .into_iter()
            .take(limit)
            .collect();
        Box::pin(async move { Ok(hits) })
    }

    fn fetch_oa_methods_hints<'a>(
        &'a self,
        pmcid: Option<&'a str>,
        fallback_abstract: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(String, Vec<MethodsHint>), ResearchDataError>> {
        if let Some(cid) = pmcid.map(str::trim).filter(|s| !s.is_empty())
            && let Some(hints) = self
                .oa_methods_hints
                .get(&cid.to_ascii_uppercase())
                .cloned()
        {
            return Box::pin(async move { Ok(("full_text_xml".to_string(), hints)) });
        }
        let abs = fallback_abstract
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Box::pin(async move {
            if let Some(text) = abs {
                let hints = extract_fallback_methods_hints(&text);
                if !hints.is_empty() {
                    return Ok(("abstract_fallback".to_string(), hints));
                }
            }
            Ok(("unavailable".to_string(), Vec::new()))
        })
    }
}

impl ChEmblProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_chembl"
    }

    fn fetch_target_benchmark<'a>(
        &'a self,
        hgnc_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChEmblTargetBenchmark>, ResearchDataError>> {
        let key = hgnc_symbol.trim().to_ascii_uppercase();
        let hit = self.chembl_benchmarks.get(&key).cloned();
        Box::pin(async move { Ok(hit) })
    }
}

impl OpenFdaProvider for MockResearchProvider {
    fn provider_key(&self) -> &'static str {
        "mock_openfda"
    }

    fn search_labels<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenFdaSearchHit>, ResearchDataError>> {
        let key = query.trim().to_ascii_lowercase();
        if key.is_empty() || limit == 0 {
            return Box::pin(async { Ok(Vec::new()) });
        }
        let hits: Vec<OpenFdaSearchHit> = self
            .fda_searches
            .get(&key)
            .cloned()
            .unwrap_or_else(|| {
                let mut seen = HashSet::new();
                let mut matched: Vec<OpenFdaSearchHit> = self
                    .fda_searches
                    .iter()
                    .filter(|(k, _)| key.contains(k.as_str()) || k.contains(key.as_str()))
                    .flat_map(|(_, v)| v.iter().cloned())
                    .filter(|h| seen.insert(h.set_id.to_ascii_lowercase()))
                    .collect();
                matched.sort_by(|a, b| a.brand_name.cmp(&b.brand_name));
                matched
            })
            .into_iter()
            .take(limit)
            .collect();
        Box::pin(async move { Ok(hits) })
    }

    fn fetch_faers_top_reactions<'a>(
        &'a self,
        generic_name: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FaersReactionCount>, ResearchDataError>> {
        let key = generic_name.trim().to_ascii_lowercase();
        let rows: Vec<FaersReactionCount> = self
            .faers_reactions
            .get(&key)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(limit)
            .collect();
        Box::pin(async move { Ok(rows) })
    }
}
