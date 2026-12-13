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
pub use app::notifier::Notifier;
pub use app::research_providers::{
    ClinicalTrialsGovProvider, OpenFdaApiProvider, RssPressReleaseProvider, Sec13fProvider,
    SecEdgarProvider,
};
pub use app::server::{ApiError, AppState, ResearchServices};
pub use app::storage::{
    AlertFilter, CachedPrice, CatalystFilter, DailyPriceMeta, StorageError, Store,
};
pub use domain::alerts::{
    AlertDeliveryMode, AlertKind, AlertPolicy, AlertScope, AlertSeverity, AssetDossier, AssetFeed,
    DigestAlertItem, DigestCatalystItem, DigestRunwayItem, DigestSection, DossierMarketSnapshot,
    NewResearchAlert, NotificationChannel, NotificationChannelKind, PressRelease, ResearchAlert,
    WeeklyDigest, default_alert_policies,
};
pub use domain::asset::{Asset, AssetType, Currency, Ticker};
pub use domain::catalyst_rubric::{
    CatalystKillSwitchRubric, DossierRubricSummary, RubricBreach, RubricEvaluation, RubricRevision,
    RubricVerdict,
};
pub use domain::catalyst_valuation::{
    BinaryRiskSettings, CatalystPayoffProfile, FinancingTrapFlag, ImpliedMoaValuation,
    MispricingSignal,
};
pub use domain::clinical_evidence::{
    CtGovResultReadout, DossierReadoutSummary, DossierTranslationalSummary, FdaDrugLabel,
    OpenFdaSearchHit, PosAdjustment, PosCalibration, ReadoutAnalysisPopulation, ReadoutArmResult,
    ReadoutAuditFlag, ReadoutAuditReport, ReadoutEndpointType, ReadoutFlagSeverity, ReadoutSource,
    StatisticalPowerEstimate, TherapeuticArea, TranslationalAssessment, TranslationalPillarDetail,
    TranslationalPillarKey, TranslationalScoreSummary, TrialReadout,
};
pub use domain::funds::{
    AmendmentType, ConsensusFundBrief, CusipTickerMapping, Fund13fFiling, Fund13fHolding,
    FundCategory, FundHoldingDiff, FundPositionAction, FundQuarterSummary, FundSearchHit, PutCall,
    SmartMoneyConsensusRow, TickerFundOwnershipRow, TickerFundOwnershipSummary, TrackedFund,
    normalize_cusip,
};
pub use domain::moa_exposure::{
    BiologicalOverlapPair, BiologicalShockKind, BiologicalShockResult, BiologicalShockSpec,
    CatalystExposureWindows, CatalystWindowEvent, CatalystWindowSummary, MoaExposureBucket,
    PortfolioMoaExposure, ShockAffectedHolding, TradeMoaOverlapCheck,
};
pub use domain::operational_forensics::{
    DistressLevel, Material8kItem, OperationalClusterKind, OperationalConvergenceCluster,
    OperationalForensicsReport, OperationalSignalEvidence,
};
pub use domain::performance::{PerformancePoint, PerformanceRange, PortfolioPerformance};
pub use domain::portfolio::Portfolio;
pub use domain::position::{Position, PositionValuation};
pub use domain::research::{
    AnalystAction, AnalystRating, AssetExternalId, AssetThesis, BiotechFinancials, Catalyst,
    CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, ClinicalTrialSearchHit,
    Conviction, DatePrecision, DrugModality, DrugProgram, EndpointHardness, FilingCategory,
    LandscapeQuery, LandscapeSummary, NoteCategory, PROVIDER_SEC_CIK, PhaseCount,
    PipelineValuationSummary, ProgramLandscapeResponse, ProgramStage, ProgramValuation,
    ResearchNote, RunwayStatus, RunwaySummary, RunwayTier, SecFiling, StopReasonCategory,
    StopReasonCount, ThesisStance, TrialAmendment, TrialAmendmentKind, TrialAmendmentSeverity,
    TrialArmGroup, TrialDiff, TrialOutcome, TrialProtocolDetails, TrialRevision,
    TrialRigorDimension, TrialRigorScore, Watchlist, month_end, normalize_nct_id,
    normalize_sec_cik, resolve_catalyst_date,
};
pub use domain::snapshot::PortfolioSnapshot;
pub use domain::transaction::{Transaction, TransactionType};
pub use engine::alerts::{
    AlertEvalConfig, DigestAssetInput, build_weekly_digest, evaluate_catalyst_alerts,
    evaluate_fund_13f_alert, evaluate_low_runway_alert, evaluate_operational_convergence_alerts,
    evaluate_press_release_alerts, evaluate_price_spike_alert, evaluate_sec_filing_alerts,
    evaluate_trial_shift_alert, render_digest_markdown, should_send_weekly_digest,
};
pub use engine::catalyst_rubric::{
    build_rubric_revision, detect_goalpost_drift, evaluate_catalyst_rubric,
};
pub use engine::catalyst_valuation::{
    compute_catalyst_payoff, compute_cumulative_slippage_days, detect_mispricing_signals,
    evaluate_catalyst_financing_flags, parse_binary_risk_settings, solve_implied_moa_valuation,
    validate_binary_risk_settings,
};
pub use engine::clinical_evidence::{
    audit_trial_readout, calibrate_program_pos, historical_pos_base_rate, infer_therapeutic_area,
    score_translational_assessment,
};
pub use engine::dossier::render_dossier_markdown;
pub use engine::funds::{
    FundLatestQuarter, compute_asset_fund_counts, compute_fund_quarter_diff,
    compute_smart_money_consensus, compute_ticker_fund_ownership,
    resolve_effective_quarter_holdings,
};
pub use engine::moa_exposure::{
    HoldingMoaInput, ProgramExposureInput, ProgramTargetExposureInput, RivalCatalystInput,
    compute_portfolio_moa_exposure, compute_structural_biological_overlap,
    evaluate_trade_moa_impact, is_opposite_action, simulate_biological_shock,
};
pub use engine::operational_forensics::{detect_operational_convergence, material_8k_item_label};
pub use engine::performance::{compute_performance, compute_xirr};
pub use engine::portfolio_engine::{build_holdings, generate_snapshot};
pub use engine::research::{
    compute_enterprise_value_usd, compute_pipeline_valuation,
    compute_pipeline_valuation_with_evidence, compute_runway, diff_clinical_trial,
};
pub use engine::trial_analysis::{
    apply_trial_hit, classify_endpoint_hardness, classify_stop_reason, compute_lead_trial_rigor,
    diff_trial_protocol, score_trial_design, summarize_landscape,
};
pub use errors::{AssetError, DomainError, EngineError, Error, MarketDataError, TransactionError};
pub use ids::{
    AnalystRatingId, AssetId, CatalystId, CatalystRubricId, ClinicalTrialId, DrugProgramId,
    FdaLabelId, FundFilingId, NotificationChannelId, PortfolioId, ResearchAlertId, ResearchNoteId,
    RubricRevisionId, TrackedFundId, TransactionId, TrialReadoutId, TrialRevisionId, WatchlistId,
};
pub use market_data::{
    AssetFundamentals, AssetMetadata, Candle, ChartRange, FxRates, HistoricalFxRates, MarketData,
    MarketDataProvider, MockProvider, QuoteSummary, SearchResult,
};
pub use research_data::{
    AnalystRatingsProvider, ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding,
    FilingsProvider, FilingsSyncResult, InstitutionalHoldingsProvider, MockAnalystRatingsProvider,
    MockResearchProvider, NoopAnalystRatingsProvider, NoopClinicalTrialsProvider,
    NoopFilingsProvider, NoopInstitutionalHoldingsProvider, NoopOpenFdaProvider,
    NoopPressReleaseProvider, NoopXbrlFinancialsProvider, OpenFdaProvider, PressReleaseProvider,
    ResearchDataError, XbrlFinancialsProvider, XbrlFinancialsSnapshot,
};

pub type Result<T> = std::result::Result<T, Error>;
