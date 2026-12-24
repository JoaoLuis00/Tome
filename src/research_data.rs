//! Swappable research data provider traits and offline mocks (zero I/O).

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
pub type SecCompanyDirectoryEntry = (String, String, String);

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

fn not_cfg<T: Send + 'static>(
    msg: &'static str,
) -> BoxFuture<'static, Result<T, ResearchDataError>> {
    Box::pin(async move { Err(ResearchDataError::NotConfigured(msg.into())) })
}

fn ok_empty_vec<T: Send + 'static>() -> BoxFuture<'static, Result<Vec<T>, ResearchDataError>> {
    Box::pin(async { Ok(Vec::new()) })
}

pub trait AnalystRatingsProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;
    fn fetch_ratings<'a>(
        &'a self,
        asset: &'a Asset,
    ) -> BoxFuture<'a, Result<Vec<AnalystRating>, ResearchDataError>>;
}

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
        ok_empty_vec()
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilingsSyncResult {
    pub cik: String,
    pub entity_name: Option<String>,
    pub filings: Vec<SecFiling>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XbrlFinancialsSnapshot {
    pub cik: String,
    pub entity_name: Option<String>,
    pub reporting_currency: String,
    pub cash_and_equivalents: Option<Decimal>,
    pub marketable_securities: Option<Decimal>,
    pub total_debt: Option<Decimal>,
    pub quarterly_operating_burn: Option<Decimal>,
    pub rd_expense_ttm: Option<Decimal>,
    pub shares_outstanding: Option<Decimal>,
    pub shares_1y_ago: Option<Decimal>,
    pub shares_3y_ago: Option<Decimal>,
    pub period_end_date: Option<NaiveDate>,
}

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
        ok_empty_vec()
    }
    fn fetch_company_directory<'a>(
        &'a self,
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<SecCompanyDirectoryEntry>, ResearchDataError>> {
        ok_empty_vec()
    }
}

pub trait XbrlFinancialsProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;
    fn fetch_xbrl_financials<'a>(
        &'a self,
        asset: &'a Asset,
        cik_override: Option<&'a str>,
        user_agent: &'a str,
    ) -> BoxFuture<'a, Result<XbrlFinancialsSnapshot, ResearchDataError>>;
}

#[derive(Debug, Default)]
pub struct NoopFilingsProvider;
impl FilingsProvider for NoopFilingsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn fetch_filings<'a>(
        &'a self,
        _: &'a Asset,
        _: Option<&'a str>,
        _: &'a str,
    ) -> BoxFuture<'a, Result<FilingsSyncResult, ResearchDataError>> {
        not_cfg("no SEC filings provider is configured")
    }
}

#[derive(Debug, Default)]
pub struct NoopXbrlFinancialsProvider;
impl XbrlFinancialsProvider for NoopXbrlFinancialsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn fetch_xbrl_financials<'a>(
        &'a self,
        _: &'a Asset,
        _: Option<&'a str>,
        _: &'a str,
    ) -> BoxFuture<'a, Result<XbrlFinancialsSnapshot, ResearchDataError>> {
        not_cfg("no XBRL financials provider is configured")
    }
}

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
        ok_empty_vec()
    }
    fn fetch_study_results_bundle<'a>(
        &'a self,
        _trial_id: ClinicalTrialId,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<StudyResultsBundle, ResearchDataError>> {
        Box::pin(async move { Ok((self.fetch_study_results(nct_id).await?, None)) })
    }
    fn search_trial_inflections<'a>(
        &'a self,
        _today: NaiveDate,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        ok_empty_vec()
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopClinicalTrialsProvider;
impl ClinicalTrialsProvider for NoopClinicalTrialsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn search_studies<'a>(
        &'a self,
        _: &'a str,
        _: Option<&'a str>,
        _: usize,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        not_cfg("no clinical trials provider is configured")
    }
    fn fetch_study<'a>(
        &'a self,
        _: &'a str,
    ) -> BoxFuture<'a, Result<ClinicalTrialSearchHit, ResearchDataError>> {
        not_cfg("no clinical trials provider is configured")
    }
    fn search_landscape<'a>(
        &'a self,
        _: &'a LandscapeQuery,
    ) -> BoxFuture<'a, Result<Vec<ClinicalTrialSearchHit>, ResearchDataError>> {
        not_cfg("no clinical trials provider is configured")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched13fHolding {
    pub cusip: String,
    pub put_call: PutCall,
    pub issuer_name: String,
    pub title_of_class: String,
    pub shares: Decimal,
    pub value_usd: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched13fFiling {
    pub accession_number: String,
    pub period_of_report: NaiveDate,
    pub filing_date: NaiveDate,
    pub is_amendment: bool,
    pub amendment_type: Option<AmendmentType>,
    pub holdings: Vec<Fetched13fHolding>,
}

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
    fn fetch_fund_beneficial_ownership_filings<'a>(
        &'a self,
        _fund: &'a TrackedFund,
        _since: NaiveDate,
        _known_accessions: &'a HashSet<String>,
        _user_agent: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Discovery13dgFiling>, ResearchDataError>> {
        ok_empty_vec()
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopInstitutionalHoldingsProvider;
impl InstitutionalHoldingsProvider for NoopInstitutionalHoldingsProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn fetch_13f_filings<'a>(
        &'a self,
        _: &'a str,
        _: usize,
        _: &'a HashSet<String>,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Fetched13fFiling>, ResearchDataError>> {
        not_cfg("no institutional holdings (13F) provider is configured")
    }
    fn resolve_cusips<'a>(
        &'a self,
        _: &'a [String],
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<CusipTickerMapping>, ResearchDataError>> {
        ok_empty_vec()
    }
    fn search_managers<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Vec<FundSearchHit>, ResearchDataError>> {
        not_cfg("no institutional holdings (13F) provider is configured")
    }
}

pub trait PressReleaseProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;
    fn fetch_press_releases<'a>(
        &'a self,
        asset: &'a Asset,
        ir_rss_url: Option<&'a str>,
        keywords: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<PressRelease>, ResearchDataError>>;
    fn fetch_upcoming_pdufa_events<'a>(
        &'a self,
        _today: NaiveDate,
    ) -> BoxFuture<'a, Result<Vec<DiscoveryPdufaEvent>, ResearchDataError>> {
        ok_empty_vec()
    }
    fn fetch_upcoming_conference_events<'a>(
        &'a self,
        _today: NaiveDate,
    ) -> BoxFuture<'a, Result<Vec<DiscoveryConferenceEvent>, ResearchDataError>> {
        ok_empty_vec()
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPressReleaseProvider;
impl PressReleaseProvider for NoopPressReleaseProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn fetch_press_releases<'a>(
        &'a self,
        _: &'a Asset,
        _: Option<&'a str>,
        _: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<PressRelease>, ResearchDataError>> {
        ok_empty_vec()
    }
}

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

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopTargetBiologyProvider;
impl TargetBiologyProvider for NoopTargetBiologyProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn search_targets<'a>(
        &'a self,
        _: &'a str,
        _: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenTargetsSearchHit>, ResearchDataError>> {
        ok_empty_vec()
    }
    fn fetch_target_profile<'a>(
        &'a self,
        _: &'a str,
    ) -> BoxFuture<'a, Result<TargetBiologyProfile, ResearchDataError>> {
        not_cfg("no target biology provider is configured")
    }
}

pub trait LiteratureProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;
    fn search_papers<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<LiteratureSearchHit>, ResearchDataError>>;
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
    for s in normalized
        .split(['.', ';'])
        .map(str::trim)
        .filter(|s| s.len() >= 20)
    {
        let lower = s.to_ascii_lowercase();
        for (cat, kws) in &rules {
            if !seen.contains(*cat) && kws.iter().any(|k| lower.contains(k)) {
                seen.insert(*cat);
                out.push(MethodsHint {
                    category: (*cat).into(),
                    excerpt: s.chars().take(260).collect(),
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

pub trait ChEmblProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;
    fn fetch_target_benchmark<'a>(
        &'a self,
        hgnc_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChEmblTargetBenchmark>, ResearchDataError>>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopChEmblProvider;
impl ChEmblProvider for NoopChEmblProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn fetch_target_benchmark<'a>(
        &'a self,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChEmblTargetBenchmark>, ResearchDataError>> {
        Box::pin(async { Ok(None) })
    }
}

pub trait TissueExpressionProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;
    fn fetch_normal_expression<'a>(
        &'a self,
        gene_symbol: &'a str,
    ) -> BoxFuture<'a, Result<Vec<NormalTissueExpression>, ResearchDataError>>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopTissueExpressionProvider;
impl TissueExpressionProvider for NoopTissueExpressionProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn fetch_normal_expression<'a>(
        &'a self,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Vec<NormalTissueExpression>, ResearchDataError>> {
        ok_empty_vec()
    }
}

pub trait PathwayInteractionProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;
    fn fetch_pathway_interactions<'a>(
        &'a self,
        gene_symbol: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<PathwayInteractionEdge>, ResearchDataError>>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPathwayInteractionProvider;
impl PathwayInteractionProvider for NoopPathwayInteractionProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn fetch_pathway_interactions<'a>(
        &'a self,
        _: &'a str,
        _: usize,
    ) -> BoxFuture<'a, Result<Vec<PathwayInteractionEdge>, ResearchDataError>> {
        ok_empty_vec()
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopLiteratureProvider;
impl LiteratureProvider for NoopLiteratureProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn search_papers<'a>(
        &'a self,
        _: &'a str,
        _: usize,
    ) -> BoxFuture<'a, Result<Vec<LiteratureSearchHit>, ResearchDataError>> {
        ok_empty_vec()
    }
}

pub trait OpenFdaProvider: Send + Sync {
    fn provider_key(&self) -> &'static str;
    fn search_labels<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenFdaSearchHit>, ResearchDataError>>;
    fn fetch_faers_top_reactions<'a>(
        &'a self,
        _generic_name: &'a str,
        _limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FaersReactionCount>, ResearchDataError>> {
        ok_empty_vec()
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopOpenFdaProvider;
impl OpenFdaProvider for NoopOpenFdaProvider {
    fn provider_key(&self) -> &'static str {
        "none"
    }
    fn search_labels<'a>(
        &'a self,
        _: &'a str,
        _: usize,
    ) -> BoxFuture<'a, Result<Vec<OpenFdaSearchHit>, ResearchDataError>> {
        ok_empty_vec()
    }
}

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

fn norm_up(s: impl Into<String>) -> String {
    s.into().trim().to_ascii_uppercase()
}
fn norm_lo(s: impl Into<String>) -> String {
    s.into().trim().to_ascii_lowercase()
}
fn check_ua(req: bool, ua: &str) -> Result<(), ResearchDataError> {
    if req && ua.trim().is_empty() {
        return Err(ResearchDataError::NotConfigured(
            "SEC User-Agent is not configured".into(),
        ));
    }
    Ok(())
}

impl MockResearchProvider {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn require_user_agent(mut self, required: bool) -> Self {
        self.require_user_agent = required;
        self
    }
    pub fn with_filings(mut self, id: AssetId, r: FilingsSyncResult) -> Self {
        self.filings.insert(id, r);
        self
    }
    pub fn with_filings_by_ticker(mut self, t: impl Into<String>, r: FilingsSyncResult) -> Self {
        self.filings_by_ticker.insert(norm_up(t), r);
        self
    }
    pub fn with_filing_documents(mut self, id: AssetId, d: Vec<SecFilingDocument>) -> Self {
        self.filing_documents.insert(id, d);
        self
    }
    pub fn with_xbrl(mut self, id: AssetId, s: XbrlFinancialsSnapshot) -> Self {
        self.xbrl.insert(id, s);
        self
    }
    pub fn with_xbrl_by_ticker(mut self, t: impl Into<String>, s: XbrlFinancialsSnapshot) -> Self {
        self.xbrl_by_ticker.insert(norm_up(t), s);
        self
    }
    pub fn with_trial(mut self, hit: ClinicalTrialSearchHit) -> Self {
        self.trials.insert(hit.nct_id.to_ascii_uppercase(), hit);
        self
    }
    pub fn with_trial_results(
        mut self,
        nct: impl Into<String>,
        r: Vec<CtGovResultReadout>,
    ) -> Self {
        self.trial_results.insert(norm_up(nct), r);
        self
    }
    pub fn with_oa_methods_hints(mut self, pmcid: impl Into<String>, h: Vec<MethodsHint>) -> Self {
        self.oa_methods_hints.insert(norm_up(pmcid), h);
        self
    }
    pub fn with_chembl_benchmark(mut self, b: ChEmblTargetBenchmark) -> Self {
        self.chembl_benchmarks
            .insert(norm_up(b.hgnc_symbol.clone()), b);
        self
    }
    pub fn with_trial_safety_profile(
        mut self,
        nct: impl Into<String>,
        p: TrialSafetyProfile,
    ) -> Self {
        self.trial_safety_profiles.insert(norm_up(nct), p);
        self
    }
    pub fn with_fda_search(mut self, q: impl Into<String>, h: Vec<OpenFdaSearchHit>) -> Self {
        self.fda_searches.insert(norm_lo(q), h);
        self
    }
    pub fn with_faers_reactions(
        mut self,
        g: impl Into<String>,
        r: Vec<FaersReactionCount>,
    ) -> Self {
        self.faers_reactions.insert(norm_lo(g), r);
        self
    }
    pub fn with_trial_search(
        mut self,
        k: impl Into<String>,
        h: Vec<ClinicalTrialSearchHit>,
    ) -> Self {
        self.trial_searches.insert(norm_lo(k), h);
        self
    }
    pub fn with_13f_filings(mut self, cik: impl Into<String>, f: Vec<Fetched13fFiling>) -> Self {
        let k = crate::domain::research::normalize_sec_cik(&cik.into()).unwrap_or_default();
        self.fund_13f.insert(k, f);
        self
    }
    pub fn with_beneficial_ownership_filings(
        mut self,
        cik: impl Into<String>,
        f: Vec<Discovery13dgFiling>,
    ) -> Self {
        let k = crate::domain::research::normalize_sec_cik(&cik.into()).unwrap_or_default();
        self.fund_13dg.insert(k, f);
        self
    }
    pub fn with_inflection_hits(mut self, hits: Vec<ClinicalTrialSearchHit>) -> Self {
        self.trial_inflection_hits = hits;
        self
    }
    pub fn with_cusip_mapping(mut self, m: CusipTickerMapping) -> Self {
        self.cusip_mappings.insert(m.cusip.to_ascii_uppercase(), m);
        self
    }
    pub fn with_cusip_error(mut self, r: impl Into<String>) -> Self {
        self.cusip_error = Some(r.into());
        self
    }
    pub fn with_manager_hits(mut self, hits: Vec<FundSearchHit>) -> Self {
        self.manager_hits = hits;
        self
    }
    pub fn with_press_releases(mut self, id: AssetId, prs: Vec<PressRelease>) -> Self {
        self.press_releases.insert(id, prs);
        self
    }
    pub fn with_company_directory(mut self, e: Vec<(String, String, String)>) -> Self {
        self.company_directory = e;
        self
    }
    pub fn with_pdufa_events(mut self, e: Vec<DiscoveryPdufaEvent>) -> Self {
        self.pdufa_events = e;
        self
    }
    pub fn with_conference_events(mut self, e: Vec<DiscoveryConferenceEvent>) -> Self {
        self.conference_events = e;
        self
    }
    pub fn with_target_search(
        mut self,
        q: impl Into<String>,
        h: Vec<OpenTargetsSearchHit>,
    ) -> Self {
        self.target_searches.insert(norm_lo(q), h);
        self
    }
    pub fn with_target_profile(mut self, p: TargetBiologyProfile) -> Self {
        self.target_profiles
            .insert(norm_up(p.ensembl_id.clone()), p);
        self
    }
    pub fn with_literature_search(
        mut self,
        q: impl Into<String>,
        h: Vec<LiteratureSearchHit>,
    ) -> Self {
        self.literature_searches.insert(norm_lo(q), h);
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
        _cik: Option<&'a str>,
        ua: &'a str,
    ) -> BoxFuture<'a, Result<FilingsSyncResult, ResearchDataError>> {
        let missing = check_ua(self.require_user_agent, ua);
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
            missing?;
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
        ua: &'a str,
    ) -> BoxFuture<'a, Result<Vec<SecFilingDocument>, ResearchDataError>> {
        let missing = check_ua(self.require_user_agent, ua);
        let wanted: HashSet<String> = filings.iter().map(|f| f.accession_number.clone()).collect();
        let matched = filings
            .first()
            .and_then(|f| self.filing_documents.get(&f.asset_id))
            .map(|docs| {
                docs.iter()
                    .filter(|d| wanted.contains(&d.accession_number))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        Box::pin(async move {
            missing?;
            Ok(matched)
        })
    }
    fn fetch_company_directory<'a>(
        &'a self,
        ua: &'a str,
    ) -> BoxFuture<'a, Result<Vec<SecCompanyDirectoryEntry>, ResearchDataError>> {
        let missing = check_ua(self.require_user_agent, ua);
        let entries = self.company_directory.clone();
        Box::pin(async move {
            missing?;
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
        _cik: Option<&'a str>,
        ua: &'a str,
    ) -> BoxFuture<'a, Result<XbrlFinancialsSnapshot, ResearchDataError>> {
        let missing = check_ua(self.require_user_agent, ua);
        let ticker = asset.ticker().as_str().to_string();
        let res = self.xbrl.get(&asset.id()).cloned().or_else(|| {
            self.xbrl_by_ticker
                .get(&ticker.to_ascii_uppercase())
                .cloned()
        });
        Box::pin(async move {
            missing?;
            res.ok_or_else(|| ResearchDataError::FetchFailed {
                provider: "mock_sec".into(),
                reason: format!("no mock XBRL snapshot configured for {ticker}"),
            })
        })
    }
}

fn trial_matches_query(hit: &ClinicalTrialSearchHit, q: &str) -> bool {
    hit.nct_id.to_ascii_lowercase().contains(q)
        || hit.brief_title.to_ascii_lowercase().contains(q)
        || hit
            .interventions
            .iter()
            .any(|i| i.to_ascii_lowercase().contains(q))
        || hit
            .conditions
            .iter()
            .any(|c| c.to_ascii_lowercase().contains(q))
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
        let (q, s) = (norm_lo(query), sponsor.map(norm_lo).unwrap_or_default());
        let page_size = if limit == 0 { 20 } else { limit };
        let key = if !s.is_empty() { &s } else { &q };
        let mut rows = if let Some(hits) = self.trial_searches.get(key) {
            if !s.is_empty() && !q.is_empty() {
                hits.iter()
                    .filter(|h| trial_matches_query(h, &q))
                    .cloned()
                    .collect()
            } else {
                hits.clone()
            }
        } else {
            let mut m: Vec<_> = self
                .trials
                .values()
                .filter(|h| {
                    (s.is_empty() || h.sponsor.to_ascii_lowercase().contains(&s))
                        && (q.is_empty()
                            || trial_matches_query(h, &q)
                            || h.sponsor.to_ascii_lowercase().contains(&q))
                })
                .cloned()
                .collect();
            m.sort_by(|a, b| a.nct_id.cmp(&b.nct_id));
            m
        };
        rows.truncate(page_size);
        Box::pin(async move { Ok(rows) })
    }
    fn fetch_study<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<ClinicalTrialSearchHit, ResearchDataError>> {
        let key = norm_up(nct_id);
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
        let (cond, terms) = (norm_lo(&query.condition), norm_lo(&query.terms));
        let statuses: Vec<String> = query
            .statuses
            .iter()
            .map(norm_up)
            .filter(|s| !s.is_empty())
            .collect();
        let phases: Vec<String> = query
            .phases
            .iter()
            .map(|p| norm_lo(p).replace([' ', '_'], ""))
            .filter(|p| !p.is_empty())
            .collect();
        let limit = if query.limit == 0 { 40 } else { query.limit };
        let mut m: Vec<_> = self
            .trials
            .values()
            .filter(|h| {
                let cond_ok = cond.is_empty()
                    || h.conditions
                        .iter()
                        .any(|c| c.to_ascii_lowercase().contains(&cond))
                    || h.brief_title.to_ascii_lowercase().contains(&cond);
                let terms_ok = terms.is_empty()
                    || trial_matches_query(h, &terms)
                    || h.sponsor.to_ascii_lowercase().contains(&terms);
                let status_ok = statuses.is_empty()
                    || statuses
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(h.overall_status.trim()));
                let np = h.phase.to_ascii_lowercase().replace([' ', '_'], "");
                let phase_ok = phases.is_empty() || phases.iter().any(|p| np.contains(p));
                cond_ok && terms_ok && status_ok && phase_ok
            })
            .cloned()
            .collect();
        m.sort_by(|a, b| a.nct_id.cmp(&b.nct_id));
        m.truncate(limit);
        Box::pin(async move { Ok(m) })
    }
    fn fetch_study_results<'a>(
        &'a self,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<CtGovResultReadout>, ResearchDataError>> {
        let res = self
            .trial_results
            .get(&norm_up(nct_id))
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(res) })
    }
    fn fetch_study_results_bundle<'a>(
        &'a self,
        trial_id: ClinicalTrialId,
        nct_id: &'a str,
    ) -> BoxFuture<'a, Result<StudyResultsBundle, ResearchDataError>> {
        let key = norm_up(nct_id);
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
        hits.truncate(if limit == 0 { 40 } else { limit });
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
        known: &'a HashSet<String>,
        ua: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Fetched13fFiling>, ResearchDataError>> {
        let missing = check_ua(self.require_user_agent, ua);
        let norm = crate::domain::research::normalize_sec_cik(cik).unwrap_or_else(|_| cik.into());
        let filings = self.fund_13f.get(&norm).cloned();
        let known = known.clone();
        Box::pin(async move {
            missing?;
            let mut list = filings.ok_or_else(|| ResearchDataError::NotFound {
                provider: "mock_sec_13f".into(),
                resource: norm,
            })?;
            if max_quarters > 0 {
                let mut periods: Vec<NaiveDate> = list.iter().map(|f| f.period_of_report).collect();
                periods.sort();
                periods.dedup();
                periods.reverse();
                periods.truncate(max_quarters);
                list.retain(|f| periods.contains(&f.period_of_report));
            }
            list.retain(|f| !known.contains(&f.accession_number));
            Ok(list)
        })
    }
    fn resolve_cusips<'a>(
        &'a self,
        cusips: &'a [String],
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<CusipTickerMapping>, ResearchDataError>> {
        if let Some(reason) = self.cusip_error.clone() {
            return Box::pin(async move {
                Err(ResearchDataError::FetchFailed {
                    provider: "mock_openfigi".into(),
                    reason,
                })
            });
        }
        let resolved = cusips
            .iter()
            .filter_map(|c| self.cusip_mappings.get(&c.to_ascii_uppercase()).cloned())
            .collect();
        Box::pin(async move { Ok(resolved) })
    }
    fn search_managers<'a>(
        &'a self,
        query: &'a str,
        ua: &'a str,
    ) -> BoxFuture<'a, Result<Vec<FundSearchHit>, ResearchDataError>> {
        let missing = check_ua(self.require_user_agent, ua);
        let q = norm_lo(query);
        let hits = self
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
            missing?;
            Ok(hits)
        })
    }
    fn fetch_fund_beneficial_ownership_filings<'a>(
        &'a self,
        fund: &'a TrackedFund,
        since: NaiveDate,
        known: &'a HashSet<String>,
        ua: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Discovery13dgFiling>, ResearchDataError>> {
        let missing = check_ua(self.require_user_agent, ua);
        let norm = crate::domain::research::normalize_sec_cik(&fund.cik)
            .unwrap_or_else(|_| fund.cik.clone());
        let rows = self
            .fund_13dg
            .get(&norm)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f.filing_date >= since && !known.contains(&f.accession_number))
            .map(|mut f| {
                f.fund_id = fund.id;
                f.fund_short_name = fund.short_name.clone();
                f
            })
            .collect();
        Box::pin(async move {
            missing?;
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
        _: Option<&'a str>,
        _: &'a [String],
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
        let events = self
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
        let events = self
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
        let key = norm_lo(query);
        if key.is_empty() || limit == 0 {
            return ok_empty_vec();
        }
        let hits: Vec<_> = self
            .target_searches
            .get(&key)
            .cloned()
            .unwrap_or_else(|| {
                let mut m: Vec<_> = self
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
                m.sort_by(|a, b| a.ensembl_id.cmp(&b.ensembl_id));
                m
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
        let key = norm_up(ensembl_id);
        let profile = self.target_profiles.get(&key).cloned();
        Box::pin(async move {
            profile.ok_or_else(|| ResearchDataError::NotFound {
                provider: "mock_open_targets".into(),
                resource: key,
            })
        })
    }
}

fn fuzzy_map_hits<T: Clone>(
    map: &HashMap<String, Vec<T>>,
    key: &str,
    limit: usize,
    key_of: fn(&T) -> &str,
    sort_of: fn(&T) -> &str,
) -> Vec<T> {
    let mut hits = map.get(key).cloned().unwrap_or_else(|| {
        let mut seen = HashSet::new();
        let mut m: Vec<T> = map
            .iter()
            .filter(|(k, _)| key.contains(k.as_str()) || k.contains(key))
            .flat_map(|(_, v)| v.iter().cloned())
            .filter(|h| seen.insert(key_of(h).to_ascii_lowercase()))
            .collect();
        m.sort_by(|a, b| sort_of(a).cmp(sort_of(b)));
        m
    });
    hits.truncate(limit);
    hits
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
        let key = norm_lo(query);
        if key.is_empty() || limit == 0 {
            return ok_empty_vec();
        }
        let hits = fuzzy_map_hits(
            &self.literature_searches,
            &key,
            limit,
            |h| &h.external_key,
            |h| &h.external_key,
        );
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
        hgnc: &'a str,
    ) -> BoxFuture<'a, Result<Option<ChEmblTargetBenchmark>, ResearchDataError>> {
        let hit = self.chembl_benchmarks.get(&norm_up(hgnc)).cloned();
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
        let key = norm_lo(query);
        if key.is_empty() || limit == 0 {
            return ok_empty_vec();
        }
        let hits = fuzzy_map_hits(
            &self.fda_searches,
            &key,
            limit,
            |h| &h.set_id,
            |h| &h.brand_name,
        );
        Box::pin(async move { Ok(hits) })
    }
    fn fetch_faers_top_reactions<'a>(
        &'a self,
        generic_name: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<FaersReactionCount>, ResearchDataError>> {
        let mut rows = self
            .faers_reactions
            .get(&norm_lo(generic_name))
            .cloned()
            .unwrap_or_default();
        rows.truncate(limit);
        Box::pin(async move { Ok(rows) })
    }
}
