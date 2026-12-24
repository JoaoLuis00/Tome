use std::net::IpAddr;
use std::path::PathBuf;

use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use rust_decimal::Decimal;

use crate::domain::asset::{AssetType, Currency};

use super::DEFAULT_PORTFOLIO_NAME;

#[derive(Debug, Parser)]
#[command(name = "tome", version, about = "Personal investment platform")]
pub struct Cli {
    /// Path to the SQLite database file.
    #[arg(long, global = true, env = "TOME_DB", default_value = "tome.db")]
    pub db: PathBuf,

    /// Target portfolio name.
    #[arg(
        short = 'p',
        long,
        global = true,
        env = "TOME_PORTFOLIO",
        default_value = DEFAULT_PORTFOLIO_NAME
    )]
    pub portfolio: String,

    /// Emit single-line minified JSON (with `--json`) or tight TSV/compact text output.
    #[arg(long, global = true)]
    pub compact: bool,

    /// Comma-separated JSON field names to project when `--json` is enabled.
    #[arg(long, global = true, value_name = "KEYS")]
    pub fields: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Manage portfolios.
    Portfolio {
        #[command(subcommand)]
        action: PortfolioCommand,
    },

    /// Search, add, and list tracked assets.
    Asset {
        #[command(subcommand)]
        action: AssetCommand,
    },

    /// Record a buy transaction (auto-registers unknown assets via Yahoo Finance).
    Buy {
        /// Ticker or Yahoo symbol (e.g. AAPL, VWCE.DE).
        ticker: String,
        /// Number of shares/units purchased.
        quantity: Decimal,
        /// Execution price per unit in the asset's native currency.
        price: Decimal,
        /// Trade date (YYYY-MM-DD, defaults to today UTC).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Commission / broker fee in the asset's native currency.
        #[arg(long, default_value = "0")]
        fee: Decimal,
        /// Historical FX rate (asset currency -> portfolio base currency).
        #[arg(long)]
        fx_rate: Option<Decimal>,
        /// Exchange disambiguator (e.g. XETRA, NASDAQ).
        #[arg(long)]
        exchange: Option<String>,
        /// Optional free-form notes.
        #[arg(long)]
        notes: Option<String>,
        /// Do not query Yahoo Finance if the asset is not yet registered.
        #[arg(long)]
        no_lookup: bool,
    },

    /// Record a sell transaction.
    Sell {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Number of shares/units sold.
        quantity: Decimal,
        /// Execution price per unit in the asset's native currency.
        price: Decimal,
        /// Trade date (YYYY-MM-DD, defaults to today UTC).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Commission / broker fee in the asset's native currency.
        #[arg(long, default_value = "0")]
        fee: Decimal,
        /// Historical FX rate (asset currency -> portfolio base currency).
        #[arg(long)]
        fx_rate: Option<Decimal>,
        /// Exchange disambiguator.
        #[arg(long)]
        exchange: Option<String>,
        /// Optional free-form notes.
        #[arg(long)]
        notes: Option<String>,
    },

    /// Record a cash dividend (with optional withholding tax).
    Dividend {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Gross dividend amount in the asset's native currency.
        amount: Decimal,
        /// Withholding tax in the asset's native currency.
        #[arg(long, default_value = "0")]
        tax: Decimal,
        /// Payment date (YYYY-MM-DD, defaults to today UTC).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Historical FX rate (asset currency -> portfolio base currency).
        #[arg(long)]
        fx_rate: Option<Decimal>,
        /// Exchange disambiguator.
        #[arg(long)]
        exchange: Option<String>,
        /// Optional free-form notes.
        #[arg(long)]
        notes: Option<String>,
    },

    /// Record a stock split (e.g. 4 for a 4:1 forward split, 0.2 for a 1:5 reverse split).
    Split {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Split multiplier applied to held shares.
        ratio: Decimal,
        /// Effective date (YYYY-MM-DD, defaults to today UTC).
        #[arg(long)]
        date: Option<NaiveDate>,
        /// Exchange disambiguator.
        #[arg(long)]
        exchange: Option<String>,
        /// Optional free-form notes.
        #[arg(long)]
        notes: Option<String>,
    },

    /// Inspect or delete recorded transactions.
    Tx {
        #[command(subcommand)]
        action: TxCommand,
    },

    /// Display current holdings replayed from transaction history (no network required).
    Holdings {
        /// Include closed positions (quantity == 0) that have realized P&L or dividends.
        #[arg(long)]
        all: bool,
        /// Output as JSON instead of a formatted table.
        #[arg(long)]
        json: bool,
    },

    /// Value the portfolio using live cached quotes and FX rates.
    Snapshot {
        /// Use cached quotes/FX only without making network requests.
        #[arg(long)]
        offline: bool,
        /// Cache freshness TTL in minutes before re-fetching from Yahoo Finance.
        #[arg(long, default_value_t = 15)]
        ttl_mins: i64,
        /// Output as JSON instead of a formatted table.
        #[arg(long)]
        json: bool,
    },

    /// Compute historical portfolio equity curve, TWR, XIRR, and Max Drawdown.
    Performance {
        /// Time range (1m, 3m, 6m, ytd, 1y, or all).
        #[arg(long, default_value = "1y")]
        range: String,
        /// Use cached daily prices/FX only without making network requests.
        #[arg(long)]
        offline: bool,
        /// Cache freshness TTL in minutes before re-fetching from Yahoo Finance.
        #[arg(long, default_value_t = 60)]
        ttl_mins: i64,
        /// Output as JSON instead of a formatted summary.
        #[arg(long)]
        json: bool,
    },

    /// Sync and inspect investment research data (SEC EDGAR filings, XBRL cash runway, clinical trials).
    Research {
        #[command(subcommand)]
        action: ResearchCommand,
    },

    /// Print upcoming clinical, regulatory, and corporate catalysts across held, watched, or market-wide biotech assets.
    Catalysts {
        /// Restrict output to currently held positions only.
        #[arg(long)]
        held: bool,
        /// Include broader market-wide biotech catalysts (FDA PDUFA wires, CT.gov Phase 2/3 readouts, medical conferences).
        #[arg(long)]
        market: bool,
        /// Filter market-wide catalysts by stage/type (`all`, `pdufa`, `phase3`, `phase2`, `phase1`, `conference`, `corporate`).
        #[arg(long)]
        stage: Option<String>,
        /// Filter to issuers backed by at least one tracked biotech specialist fund (13F or 13D/13G).
        #[arg(long)]
        specialist_only: bool,
        /// Require at least N tracked biotech specialist funds backing the issuer.
        #[arg(long)]
        min_funds: Option<usize>,
        /// Filter to issuers backed by a specific tracked specialist fund (substring match).
        #[arg(long)]
        fund: Option<String>,
        /// Restrict market-wide catalysts to issuers with a resolved public ticker.
        #[arg(long)]
        public_only: bool,
        /// Substring filter across ticker, company, drug, conference, NCT ID, or headline.
        #[arg(long)]
        search: Option<String>,
        /// Sync live market-wide PDUFA, ClinicalTrials.gov Phase 2/3, and medical conference feeds first.
        #[arg(long)]
        sync: bool,
        /// Limit to catalysts occurring within the next N days (default shows overdue upcoming + next 90 days; 180 days in `--market` mode).
        #[arg(long)]
        days: Option<i64>,
        /// Include all dates and resolved/past catalysts (disables the default lookahead).
        #[arg(long)]
        all: bool,
        /// Maximum catalysts to output.
        #[arg(long)]
        limit: Option<usize>,
        /// Emit concise summary rows (omitting nested catalyst notes/metadata).
        #[arg(long)]
        summary: bool,
        /// Output as JSON instead of an aligned table.
        #[arg(long)]
        json: bool,
    },

    /// Manage watchlists (list, add, or remove tickers).
    Watchlist {
        #[command(subcommand)]
        action: WatchlistCommand,
    },

    /// Track specialist hedge funds and sync quarterly SEC Form 13F-HR holdings.
    Funds {
        #[command(subcommand)]
        action: FundsCommand,
    },

    /// Evaluate breaking research alerts and generate/send the weekly digest.
    Alerts {
        #[command(subcommand)]
        action: AlertsCommand,
    },

    /// Start the self-hosted HTTP API server.
    Serve {
        /// Bind address (use 0.0.0.0 to listen on the local network).
        #[arg(long, env = "TOME_HOST", default_value = "127.0.0.1")]
        host: IpAddr,
        /// Port to listen on.
        #[arg(long, env = "TOME_PORT", default_value_t = 3000)]
        port: u16,
        /// Default market quote/FX cache freshness TTL in minutes.
        #[arg(long, default_value_t = 15)]
        ttl_mins: i64,
        /// Use deterministic offline market & research providers (for automated UI tests).
        #[arg(long, env = "TOME_MOCK_PROVIDERS", hide = true)]
        mock_providers: bool,
    },

    /// Launch an isolated demo instance pre-populated with sample portfolio & biotech research data.
    Demo {
        /// Bind address (use 0.0.0.0 to listen on the local network).
        #[arg(long, env = "TOME_HOST", default_value = "127.0.0.1")]
        host: IpAddr,
        /// Port to listen on.
        #[arg(long, env = "TOME_PORT", default_value_t = 3000)]
        port: u16,
        /// Default market quote/FX cache freshness TTL in minutes.
        #[arg(long, default_value_t = 15)]
        ttl_mins: i64,
        /// Optional SQLite file to persist demo edits across restarts (defaults to in-memory; never touches `tome.db`).
        #[arg(long)]
        persist: Option<PathBuf>,
        /// Wipe and re-seed the `--persist` database file before starting.
        #[arg(long, requires = "persist")]
        reset: bool,
        /// Use live Yahoo Finance & research APIs instead of deterministic offline synthetic providers.
        #[arg(long)]
        live_providers: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum PortfolioCommand {
    /// List all portfolios.
    List,
    /// Create a new portfolio.
    Create {
        /// Unique portfolio name.
        name: String,
        /// Base reporting currency (USD, EUR, GBP, CHF, JPY).
        #[arg(short, long, default_value = "USD")]
        currency: Currency,
    },
}

#[derive(Debug, Subcommand)]
pub enum AssetCommand {
    /// Search Yahoo Finance for matching tickers and symbols.
    Search {
        /// Search term (company name, ticker, or symbol).
        query: String,
        /// Maximum number of matches to display.
        #[arg(short, long, default_value_t = 10)]
        limit: usize,
    },
    /// Register an asset (auto-populates metadata from Yahoo unless `--no-lookup` is set).
    Add {
        /// Ticker or Yahoo symbol (e.g. AAPL, VWCE.DE).
        symbol: String,
        /// Asset display name (overrides Yahoo lookup).
        #[arg(long)]
        name: Option<String>,
        /// Listing exchange (overrides Yahoo lookup).
        #[arg(long)]
        exchange: Option<String>,
        /// Trading currency (USD, EUR, GBP, CHF, JPY; overrides Yahoo lookup).
        #[arg(long)]
        currency: Option<Currency>,
        /// Asset type (stock or etf; overrides Yahoo lookup).
        #[arg(long = "type")]
        asset_type: Option<AssetType>,
        /// Explicit Yahoo Finance symbol if different from ticker (e.g. VWCE.DE).
        #[arg(long)]
        yahoo_symbol: Option<String>,
        /// Optional ISIN identifier.
        #[arg(long)]
        isin: Option<String>,
        /// Skip Yahoo Finance lookup and require all metadata flags manually.
        #[arg(long)]
        no_lookup: bool,
    },
    /// List all registered assets.
    List,
}

#[derive(Debug, Subcommand)]
pub enum TxCommand {
    /// List transactions in the selected portfolio.
    List {
        /// Filter by ticker or Yahoo symbol.
        #[arg(long)]
        ticker: Option<String>,
        /// Exchange disambiguator when filtering by `--ticker`.
        #[arg(long)]
        exchange: Option<String>,
        /// Show only the N most recent transactions.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Delete a transaction by full UUID or unique prefix/suffix (as shown in `tx list`).
    Delete {
        /// Full transaction UUID or unambiguous prefix/suffix.
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ResearchCommand {
    /// Refresh Yahoo quote/fundamentals, SEC EDGAR filings, XBRL cash runway, ClinicalTrials.gov studies, and press releases.
    Sync {
        /// Ticker or Yahoo symbol (must already be registered in Tome).
        ticker: String,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Optional 10-digit SEC CIK override (saved for future syncs).
        #[arg(long, conflicts_with_all = ["trials_only", "prs_only", "market_only"])]
        cik: Option<String>,
        /// Sync Yahoo quote and fundamentals only.
        #[arg(long, conflicts_with_all = ["filings_only", "runway_only", "trials_only", "prs_only"])]
        market_only: bool,
        /// Sync SEC filings only.
        #[arg(long, conflicts_with_all = ["market_only", "runway_only", "trials_only", "prs_only"])]
        filings_only: bool,
        /// Sync XBRL cash runway only.
        #[arg(long, conflicts_with_all = ["market_only", "filings_only", "trials_only", "prs_only"])]
        runway_only: bool,
        /// Sync tracked ClinicalTrials.gov NCT studies (or auto-discover active Phase 1–3 trials by sponsor) only.
        #[arg(long, conflicts_with_all = ["market_only", "filings_only", "runway_only", "prs_only"])]
        trials_only: bool,
        /// Sync RSS / Company IR press releases only.
        #[arg(long, conflicts_with_all = ["market_only", "filings_only", "runway_only", "trials_only"])]
        prs_only: bool,
        /// Output sync result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Display cached XBRL / pro-forma cash runway and dilution for a ticker (offline).
    Runway {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Emit concise headline runway metrics only.
        #[arg(long)]
        summary: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Export a complete single-asset research dossier as Markdown or JSON (offline).
    Export {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Export as Markdown (default).
        #[arg(long, conflicts_with = "json")]
        md: bool,
        /// Export as structured JSON.
        #[arg(long, conflicts_with = "md")]
        json: bool,
        /// Optional output file path (prints to stdout when omitted).
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
    },
    /// Reverse-implied MoA valuation, financing traps, and binary catalyst sizing (offline).
    Risk {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Emit headline risk metrics only (omit verbose trap/program details).
        #[arg(long)]
        summary: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Portfolio MoA concentration, effective independent bets, and structural overlap (offline).
    MoaExposure {
        /// Portfolio name (defaults to `Default`).
        #[arg(long, default_value = "Default")]
        portfolio: String,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// 120-day multi-source operational distress convergence and 8-K item forensics (offline).
    Forensics {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Emit distress level and cluster/item counts only.
        #[arg(long)]
        summary: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// MoA Inflection & White-Space Radar across all tracked biological targets (offline).
    TargetsRadar {
        /// Optional therapeutic area filter (e.g. oncology, immunology, neurology_cns).
        #[arg(long)]
        ta: Option<String>,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Phase-to-Phase protocol cross-examination between two tracked NCT trials (offline).
    CrossExam {
        /// Early-phase or reference ClinicalTrials.gov NCT ID.
        early_nct: String,
        /// Pivotal or comparator ClinicalTrials.gov NCT ID.
        pivotal_nct: String,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Intra-trial safety, AE-vs-LoE dropout, and curated control forensics for an NCT trial (offline).
    Safety {
        /// ClinicalTrials.gov NCT ID (e.g. NCT06068946).
        nct_id: String,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// 4-factor causal conviction tree (H_bio * H_drug * H_trial * H_reg) for an asset's programs (offline).
    Conviction {
        /// Ticker symbol (e.g. VKTX).
        ticker: String,
        /// Optional exchange filter when ticker is ambiguous.
        #[arg(long)]
        exchange: Option<String>,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Coarse Brier Calibration Scorecard across resolved catalyst rubrics (N >= 10 gated, offline).
    Calibration {
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Unbound Cmin,u / IC90 PK/PD coverage bridge for an asset's programs (offline).
    #[command(name = "pk-pd")]
    PkPd {
        /// Ticker symbol (e.g. VKTX).
        ticker: String,
        /// Optional exchange filter when ticker is ambiguous.
        #[arg(long)]
        exchange: Option<String>,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Inspect cached SEC 8-K / 6-K and Exhibit 99.1 / 99.2 plain-text documents (offline).
    Filings {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Accession number (exact or unique prefix/suffix) to read full document text.
        #[arg(long)]
        accession: Option<String>,
        /// Specific document role within the accession (primary, ex99_1, ex99_2).
        #[arg(long)]
        doc_role: Option<String>,
        /// Read the newest cached filing/exhibit document text directly.
        #[arg(long)]
        latest: bool,
        /// Case-insensitive search query across cached filing/exhibit plain text.
        #[arg(long)]
        search: Option<String>,
        /// Print extracted clinical signals (NCT IDs, p-values, HRs, PDUFA, cash guidance, draft).
        #[arg(long)]
        signals: bool,
        /// Strip SEC 8-K/6-K cover-page headers, safe-harbor boilerplate, and signature blocks.
        #[arg(long, conflicts_with = "highlights")]
        body_only: bool,
        /// Extract only high-signal clinical, regulatory, runway, and financing lines after stripping boilerplate.
        #[arg(long, conflicts_with = "body_only")]
        highlights: bool,
        /// Omit full document text in JSON output (metadata, excerpt, and extracted signals only).
        #[arg(long)]
        summary: bool,
        /// Maximum plain-text characters to print when reading a document (0 = unlimited).
        #[arg(long, default_value_t = 4000)]
        max_chars: usize,
        /// Maximum cached documents to list or search (default 15).
        #[arg(long, default_value_t = 15)]
        limit: usize,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Automated 7-Rule Biotech Investment Scorecard for a ticker (offline).
    Scorecard {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Omit verbose per-rule evidence strings (grade, counts, and flags only).
        #[arg(long)]
        summary: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Single-call consolidated research brief combining market, runway, scorecard, catalysts, 13F, forensics, and alerts.
    Brief {
        /// Ticker or Yahoo symbol.
        ticker: String,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Run a full research sync (quote, fundamentals, filings, XBRL, trials, PRs) before building the brief.
        #[arg(long)]
        sync: bool,
        /// Maximum items per list section (catalysts, 13F holders, 8-K items, alerts; default 5).
        #[arg(long, default_value_t = 5)]
        limit: usize,
        /// Emit headline metrics and top catalysts only (omits per-rule breakdown, 8-K item list, and alert bodies).
        #[arg(long)]
        summary: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Opportunity Discovery Radar across 13F clusters, real-time 13D/13G, trial inflections, FDA PDUFAs, and dislocations.
    Discover {
        /// Feed filter: all, 13f, 13dg, trials, pdufa, or dislocations.
        #[arg(long, default_value = "all")]
        feed: String,
        /// Catalyst / Primary Completion Date horizon (e.g. 90d, 180d, 3m, 1y).
        #[arg(long)]
        window: Option<String>,
        /// Only show candidates resolved to a public stock ticker (exclude private/unmapped sponsors).
        #[arg(long)]
        public_only: bool,
        /// Sync live SEC company directory, Schedule 13D/13G, ClinicalTrials.gov inflections, and wire PDUFAs first.
        #[arg(long)]
        sync: bool,
        /// Include dismissed/snoozed candidates.
        #[arg(long)]
        include_hidden: bool,
        /// Maximum candidates to print (default 50).
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Emit concise candidate rows (omits nested evidence arrays and full scorecard rules).
        #[arg(long)]
        summary: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Register unknown tickers if needed, run full sync, and print a compact screening summary.
    QuickScreen {
        /// One or more ticker symbols (e.g. VKTX ALMS GPCR).
        #[arg(required = true, num_args = 1..)]
        tickers: Vec<String>,
        /// Exchange disambiguator (used when registering or resolving a ticker).
        #[arg(long)]
        exchange: Option<String>,
        /// Stage screened tickers into the default Watchlist.
        #[arg(long)]
        watchlist: bool,
        /// Skip network sync and summarize currently cached data only (offline).
        #[arg(long)]
        offline: bool,
        /// Emit compact summary JSON (omits per-rule scorecard arrays and verbose sync counts).
        #[arg(long)]
        summary: bool,
        /// Output screening summaries as JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum WatchlistCommand {
    /// List members of the default or named watchlist (or all watchlists with `--all-lists`).
    List {
        /// Optional watchlist name (defaults to the primary Watchlist).
        #[arg(long)]
        watchlist: Option<String>,
        /// List all watchlists and their member counts instead of members.
        #[arg(long)]
        all_lists: bool,
        /// Maximum rows to output.
        #[arg(long)]
        limit: Option<usize>,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Add one or more tickers to a watchlist (auto-registers unknown tickers via Yahoo unless `--no-lookup`).
    Add {
        /// One or more ticker symbols (e.g. VKTX ALMS GPCR).
        #[arg(required = true, num_args = 1..)]
        tickers: Vec<String>,
        /// Target watchlist name (defaults to the primary Watchlist).
        #[arg(long)]
        watchlist: Option<String>,
        /// Exchange disambiguator when resolving or registering tickers.
        #[arg(long)]
        exchange: Option<String>,
        /// Do not query Yahoo Finance for unregistered symbols.
        #[arg(long)]
        no_lookup: bool,
        /// Create the named `--watchlist` if it does not already exist.
        #[arg(long)]
        create: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Remove one or more tickers from a watchlist.
    Remove {
        /// One or more ticker symbols to remove.
        #[arg(required = true, num_args = 1..)]
        tickers: Vec<String>,
        /// Target watchlist name (defaults to the primary Watchlist).
        #[arg(long)]
        watchlist: Option<String>,
        /// Exchange disambiguator if multiple assets share the ticker.
        #[arg(long)]
        exchange: Option<String>,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum AlertsCommand {
    /// List cached research alerts (offline).
    List {
        /// Show unread alerts only.
        #[arg(long)]
        unread: bool,
        /// Optional ticker filter.
        #[arg(long)]
        ticker: Option<String>,
        /// Maximum alerts to output (default 25).
        #[arg(long, default_value_t = 25)]
        limit: usize,
        /// Emit concise rows (omits full alert bodies).
        #[arg(long)]
        summary: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Evaluate breaking alerts across held and watchlisted assets (cron-friendly).
    Check {
        /// Dispatch InstantPush alerts to enabled notification channels.
        #[arg(long)]
        notify: bool,
        /// Sync press releases and live quotes before evaluating alerts.
        #[arg(long)]
        sync: bool,
        /// Maximum newly created alerts to include in output.
        #[arg(long)]
        limit: Option<usize>,
        /// Emit counts and headlines only (omits full alert bodies).
        #[arg(long)]
        summary: bool,
        /// Output check report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Build and optionally send the prioritized Portfolio-first / Watchlist-second weekly digest.
    Digest {
        /// Lookahead horizon in days (defaults to configured `weekly_digest_horizon_days`).
        #[arg(long)]
        days: Option<i64>,
        /// Dispatch the weekly digest to all enabled notification channels.
        #[arg(long)]
        notify: bool,
        /// Maximum items per digest section when rendering summary/JSON.
        #[arg(long)]
        limit: Option<usize>,
        /// Emit counts and top headlines only (omits full rendered markdown in JSON).
        #[arg(long)]
        summary: bool,
        /// Output structured digest as JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum FundsCommand {
    /// List tracked specialist hedge funds and their latest cached 13F period.
    List {
        /// Maximum tracked funds to output.
        #[arg(long)]
        limit: Option<usize>,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Add a new fund to track by SEC CIK.
    Add {
        /// SEC CIK (digits; zero-padded to 10 digits automatically).
        #[arg(long)]
        cik: String,
        /// Full institutional manager name.
        #[arg(long)]
        name: String,
        /// Optional short display name (defaults to full name).
        #[arg(long)]
        short_name: Option<String>,
        /// Category (biotech_specialist, healthcare_generalist, generalist, activist, other).
        #[arg(long, default_value = "biotech_specialist")]
        category: String,
    },
    /// Sync latest quarterly SEC Form 13F-HR filings for one or all enabled tracked funds.
    Sync {
        /// Optional fund short name, full name, or CIK (syncs all enabled funds if omitted).
        #[arg(long)]
        fund: Option<String>,
        /// Number of recent quarters to fetch per fund (default 4, max 8).
        #[arg(long, default_value_t = 4)]
        quarters: usize,
        /// Output sync summary as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print Smart Money Consensus ranking across tracked funds' latest synced quarters (offline).
    Consensus {
        /// Maximum number of securities to print.
        #[arg(long, default_value_t = 25)]
        limit: usize,
        /// Include Put/Call option positions in addition to common equity.
        #[arg(long)]
        all_legs: bool,
        /// Emit concise consensus rows (omits per-fund nested holding details in JSON).
        #[arg(long)]
        summary: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
}
