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
pub use app::research_providers::SecEdgarProvider;
pub use app::server::{ApiError, AppState, ResearchServices};
pub use app::storage::{CachedPrice, DailyPriceMeta, StorageError, Store};
pub use domain::asset::{Asset, AssetType, Currency, Ticker};
pub use domain::performance::{PerformancePoint, PerformanceRange, PortfolioPerformance};
pub use domain::portfolio::Portfolio;
pub use domain::position::{Position, PositionValuation};
pub use domain::research::{
    AnalystAction, AnalystRating, AssetExternalId, AssetThesis, BiotechFinancials, Conviction,
    FilingCategory, NoteCategory, PROVIDER_SEC_CIK, ResearchNote, RunwayStatus, RunwaySummary,
    RunwayTier, SecFiling, ThesisStance, Watchlist, normalize_sec_cik,
};
pub use domain::snapshot::PortfolioSnapshot;
pub use domain::transaction::{Transaction, TransactionType};
pub use engine::performance::{compute_performance, compute_xirr};
pub use engine::portfolio_engine::{build_holdings, generate_snapshot};
pub use engine::research::compute_runway;
pub use errors::{AssetError, DomainError, EngineError, Error, MarketDataError, TransactionError};
pub use ids::{AnalystRatingId, AssetId, PortfolioId, ResearchNoteId, TransactionId, WatchlistId};
pub use market_data::{
    AssetFundamentals, AssetMetadata, Candle, ChartRange, FxRates, HistoricalFxRates, MarketData,
    MarketDataProvider, MockProvider, QuoteSummary, SearchResult,
};
pub use research_data::{
    AnalystRatingsProvider, FilingsProvider, FilingsSyncResult, MockAnalystRatingsProvider,
    MockResearchProvider, NoopAnalystRatingsProvider, NoopFilingsProvider,
    NoopXbrlFinancialsProvider, ResearchDataError, XbrlFinancialsProvider, XbrlFinancialsSnapshot,
};

pub type Result<T> = std::result::Result<T, Error>;
