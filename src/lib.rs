//! # Tome
//!
//! Personal investment platform. Stateless/pure portfolio engine: only
//! [`Portfolio`], [`Asset`], and [`Transaction`] are persisted; [`Position`]
//! and [`PortfolioSnapshot`] are regenerated on demand from history.

pub mod app;
pub mod domain;
pub mod engine;
pub mod errors;
pub mod ids;
pub mod market_data;
pub mod research_data;

pub use app::cli::{Cli, CliError};
pub use app::market_data::{CachedMarketData, YahooFinanceProvider};
pub use app::research_providers::{ClinicalTrialsGovProvider, Sec13fProvider, SecEdgarProvider};
pub use app::server::{ApiError, AppState, ResearchServices};
pub use app::storage::{CachedPrice, CatalystFilter, DailyPriceMeta, StorageError, Store};
pub use domain::asset::{Asset, AssetType, Currency, Ticker};
pub use domain::funds::{
    AmendmentType, ConsensusFundBrief, CusipTickerMapping, Fund13fFiling, Fund13fHolding,
    FundCategory, FundHoldingDiff, FundPositionAction, FundQuarterSummary, FundSearchHit, PutCall,
    SmartMoneyConsensusRow, TickerFundOwnershipRow, TickerFundOwnershipSummary, TrackedFund,
    normalize_cusip,
};
pub use domain::performance::{PerformancePoint, PerformanceRange, PortfolioPerformance};
pub use domain::portfolio::Portfolio;
pub use domain::position::{Position, PositionValuation};
pub use domain::research::{
    AnalystAction, AnalystRating, AssetExternalId, AssetThesis, BiotechFinancials, Catalyst,
    CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, ClinicalTrialSearchHit,
    Conviction, DatePrecision, DrugModality, DrugProgram, FilingCategory, NoteCategory,
    PROVIDER_SEC_CIK, PipelineValuationSummary, ProgramStage, ProgramValuation, ResearchNote,
    RunwayStatus, RunwaySummary, RunwayTier, SecFiling, ThesisStance, TrialDiff, Watchlist,
    month_end, normalize_nct_id, normalize_sec_cik, resolve_catalyst_date,
};
pub use domain::snapshot::PortfolioSnapshot;
pub use domain::transaction::{Transaction, TransactionType};
pub use engine::funds::{
    FundLatestQuarter, compute_asset_fund_counts, compute_fund_quarter_diff,
    compute_smart_money_consensus, compute_ticker_fund_ownership,
    resolve_effective_quarter_holdings,
};
pub use engine::performance::{compute_performance, compute_xirr};
pub use engine::portfolio_engine::{build_holdings, generate_snapshot};
pub use engine::research::{
    compute_enterprise_value_usd, compute_pipeline_valuation, compute_runway, diff_clinical_trial,
};
pub use errors::{AssetError, DomainError, EngineError, Error, MarketDataError, TransactionError};
pub use ids::{
    AnalystRatingId, AssetId, CatalystId, ClinicalTrialId, DrugProgramId, FundFilingId,
    PortfolioId, ResearchNoteId, TrackedFundId, TransactionId, WatchlistId,
};
pub use market_data::{
    AssetFundamentals, AssetMetadata, Candle, ChartRange, FxRates, HistoricalFxRates, MarketData,
    MarketDataProvider, MockProvider, QuoteSummary, SearchResult,
};
pub use research_data::{
    AnalystRatingsProvider, ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding,
    FilingsProvider, FilingsSyncResult, InstitutionalHoldingsProvider, MockAnalystRatingsProvider,
    MockResearchProvider, NoopAnalystRatingsProvider, NoopClinicalTrialsProvider,
    NoopFilingsProvider, NoopInstitutionalHoldingsProvider, NoopXbrlFinancialsProvider,
    ResearchDataError, XbrlFinancialsProvider, XbrlFinancialsSnapshot,
};

pub type Result<T> = std::result::Result<T, Error>;
