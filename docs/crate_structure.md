# Crate Structure

Dependencies point strictly inward: `app/` → `engine/` → `domain/`.

```
tome/
├── Cargo.toml
├── Dockerfile                          # multi-stage build (Node 22 -> Rust single binary -> slim runtime)
├── .github/workflows/ci.yml            # Rust fmt/clippy/test, Svelte check/build, scoped Playwright E2E
├── tests/
│   └── portfolio_lifecycle.rs          # integration tests — public API only, via lib.rs
├── web/                                # Svelte 5 + TypeScript + Vite + lightweight-charts PWA (embedded via rust-embed)
│   ├── public/                         # PWA manifest.json + SVG icon
│   ├── e2e/                            # Playwright E2E suite (runs against `tome serve --mock-providers`)
│   │   ├── start-server.mjs            # ephemeral temp-DB server launcher
│   │   ├── fixtures.ts                 # shared Playwright helpers
│   │   └── *.spec.ts                   # portfolio, pipeline, catalysts, ticker-research, hub/themes, command-palette, settings-dossier
│   └── src/
│       ├── main.ts                     # SPA entrypoint & stylesheet imports
│       ├── App.svelte                  # root workbench coordinator (tabs, watchlists, polling, Cmd+K, themes)
│       ├── styles.css                  # base layout & component styles
│       ├── styles/                     # modular CSS: tokens, workspace, archival, research, trial-intelligence, target-biology, clinical-evidence, command-palette
│       ├── lib/
│       │   ├── api.ts, types.ts        # core portfolio/market REST client & types
│       │   ├── researchApi.ts          # Phase 6/7 research, pipeline, targets, readouts, openFDA API client
│       │   ├── researchTypes.ts        # Phase 6/7 TypeScript domain & view contracts
│       │   ├── format.ts, markdown.ts  # number/currency/date formatters, safe Markdown renderer
│       │   ├── indicators.ts           # EMA / SMA chart overlays
│       │   ├── chartTheme.ts           # dark/light lightweight-charts palettes
│       │   ├── commandPalette.ts, fuzzy.ts # Cmd+K action registry & fuzzy search
│       │   └── resize.ts               # pointer-driven hairline pane resizer
│       └── components/
│           ├── TopBar.svelte, TabBar.svelte, WatchlistRail.svelte, CommandPalette.svelte, Icon.svelte
│           ├── OverviewView.svelte, EquityCurveChart.svelte, AllocationChart.svelte, TransactionsView.svelte
│           ├── TickerView.svelte, TradeModal.svelte, PortfolioModal.svelte, SettingsModal.svelte
│           ├── hub/
│           │   ├── ResearchHubView.svelte     # cross-portfolio hub container
│           │   ├── BiotechMatrix.svelte       # multi-asset runway, rigor, PoS, rNPV/EV, smart-money table
│           │   ├── CatalystCalendar.svelte    # cross-portfolio exact & fuzzy catalyst timeline
│           │   ├── HedgeFundsView.svelte      # 13F specialist fund consensus & holdings
│           │   ├── TargetHubView.svelte       # cross-asset biological target graph & literature
│           │   └── AlertsInbox.svelte         # alert inbox, policy matrix, push channels
│           └── research/
│               ├── TickerResearchView.svelte  # per-ticker Research sub-tabs + dossier export
│               ├── TickerFilingsRunway.svelte # SEC EDGAR filings + XBRL cash runway & pro-forma overrides
│               ├── TickerPipelineView.svelte  # drug programs, rNPV, trials, targets, literature
│               ├── ProgramLandscapeModal.svelte # competitive landscape & trial graveyard modal (7A)
│               ├── ProgramEvidenceDrawer.svelte # PoS calibration, translational matrix & openFDA drawer (7C)
│               ├── TrialDetailDrawer.svelte   # deep CT.gov protocol, rigor scorecard, revisions, readouts
│               ├── TrialReadoutsPanel.svelte  # statistical readout auditor & CT.gov resultsSection import (7C)
│               ├── LiteraturePanel.svelte     # Europe PMC search & preclinical rigor checklist (7B)
│               ├── TickerCatalystsView.svelte # per-ticker catalyst CRUD
│               ├── TickerFundOwnership.svelte # per-ticker 13F specialist ownership
│               └── TickerPressReleases.svelte # wire-filtered PR / IR RSS feed
└── src/
    ├── main.rs                         # binary entrypoint (CLI via clap + `serve`)
    ├── lib.rs                          # module tree + flat re-exports of the public API
    ├── ids.rs                          # 18 UUIDv7 newtypes (AssetId, PortfolioId, TransactionId, research/7C IDs)
    ├── errors.rs                       # top-level Error composing Domain/Engine/MarketData/ResearchData/Storage
    ├── market_data.rs                  # MarketDataProvider trait, QuoteSummary, Candle, Fundamentals, HistoricalFxRates, MockProvider
    ├── research_data.rs                # Phase 6/7 research provider traits (EDGAR, 13F, OpenFIGI, CT.gov, PR, Open Targets, Literature, openFDA) + MockResearchProvider
    │
    ├── domain.rs
    ├── domain/
    │   ├── portfolio.rs                # Portfolio (id, name, base_currency)
    │   ├── asset.rs                    # Asset, Ticker, Currency, AssetType
    │   ├── transaction.rs              # Transaction, TransactionType (Buy, Sell, Dividend, Split)
    │   ├── position.rs                 # Position, PositionValuation
    │   ├── snapshot.rs                 # PortfolioSnapshot
    │   ├── performance.rs              # PerformanceRange, PerformancePoint, PortfolioPerformance
    │   ├── research.rs                 # Watchlist, Thesis, Note, AnalystRating, SecFiling, BiotechFinancials, DrugProgram, ClinicalTrial, TrialProtocolDetails, TrialRevision, Catalyst, Valuations
    │   ├── funds.rs                    # TrackedFund, Fund13fFiling, Fund13fHolding, FundHoldingDiff, SmartMoneyConsensus
    │   ├── alerts.rs                   # AssetFeed, PressRelease, AlertPolicy, NotificationChannel, ResearchAlert, AssetDossier
    │   ├── target_biology.rs           # BiologicalTarget, OpenTargetsProfile, ProgramTargetLink, LiteraturePaper, PreclinicalRigorChecklist
    │   ├── clinical_evidence.rs        # TherapeuticArea, TrialReadout, ReadoutAuditReport, TranslationalAssessment, FdaDrugLabel, PosCalibration
    │   └── errors.rs                   # TransactionError, AssetError, DomainError
    │
    ├── engine.rs
    ├── engine/
    │   ├── portfolio_engine.rs         # build_holdings, generate_snapshot
    │   ├── performance.rs              # compute_performance, compute_xirr (daily equity curve, TWR, XIRR, max drawdown)
    │   ├── research.rs                 # compute_runway, compute_enterprise_value_usd, compute_pipeline_valuation(_with_evidence), catalyst resolution, trial diffing
    │   ├── trial_analysis.rs           # score_trial_design, diff_trial_protocol, summarize_competitive_landscape, stop-reason classification
    │   ├── target_biology.rs           # summarize_target_biology, score_preclinical_rigor, literature query builders
    │   ├── clinical_evidence.rs        # audit_trial_readout (two-prop Z, Welch Student-t, Schoenfeld log-rank, spin linting), score_translational_assessment, calibrate_program_pos
    │   ├── funds.rs                    # compute_13f_qoq_diff, compute_smart_money_consensus
    │   ├── alerts.rs                   # evaluate_alert_policy, price-spike & class read-through alert generation, weekly digest formatting
    │   ├── dossier.rs                  # render_dossier_markdown (full Markdown research dossier export)
    │   └── errors.rs                   # EngineError
    │
    ├── app.rs
    └── app/
        ├── market_data.rs              # Async YahooFinanceProvider + CachedMarketData
        ├── synthetic_market_data.rs    # Deterministic offline MarketDataProvider for `--mock-providers`, `demo`, & E2E
        ├── demo.rs                     # Isolated demo store initializer & sample portfolio/biotech seeder (`tome demo`)
        ├── poller.rs                   # Dual-cadence background poller, alert dispatch, build_asset_dossier (zero I/O)
        ├── notifier.rs                 # Push delivery adapters (ntfy, Discord, Telegram, Webhook)
        ├── research_providers/
        │   ├── mod.rs                  # provider exports
        │   ├── sec_edgar.rs            # SEC EDGAR submissions, CIK lookup & XBRL cash/burn/dilution parser
        │   ├── sec_13f.rs              # SEC 13F-HR XML parser, EFTS manager lookup & OpenFIGI CUSIP->Ticker client
        │   ├── clinical_trials.rs      # ClinicalTrials.gov v2 study/protocol/landscape & resultsSection parser
        │   ├── press_releases.rs       # Company IR Atom/RSS & wire-filtered press release parser
        │   ├── open_targets.rs         # Open Targets GraphQL target biology & genetic validation client
        │   ├── europe_pmc.rs           # Europe PMC / PubMed / bioRxiv literature search client
        │   └── openfda.rs              # openFDA Drug Labeling API client (boxed warnings & SoC labels)
        ├── storage.rs                  # Store handle, StorageError, cache DTOs
        ├── storage/
        │   ├── migrations.rs           # PRAGMA user_version schema migrations (v1-v14)
        │   ├── portfolio.rs            # portfolios, assets, and transactions persistence
        │   ├── cache.rs                # price/quote/candle/fundamentals/daily caches
        │   ├── research.rs             # watchlists, theses, notes, analyst ratings, app settings
        │   ├── filings.rs              # SEC external IDs, filings, biotech financials
        │   ├── pipeline.rs             # drug programs, clinical trials, trial revisions, catalysts
        │   ├── funds.rs                # tracked 13F funds, filings, holdings, CUSIP mappings
        │   ├── alerts.rs               # asset feeds, press releases, alert policies, channels, alerts
        │   ├── target_biology.rs       # biological targets, program-target graph, literature papers
        │   ├── clinical_evidence.rs    # trial readouts, translational matrix, FDA drug labels
        │   └── tests.rs                # SQLite storage tests
        ├── server.rs                   # Axum router, AppState, ResearchServices, ApiError, rust-embed static UI
        ├── server/
        │   ├── portfolios.rs, assets.rs, transactions.rs, snapshot.rs, performance.rs, market.rs, watchlist.rs
        │   ├── research.rs             # theses, notes, ratings, settings, overview
        │   ├── filings.rs              # SEC filings, cash runway, Biotech Matrix bulk rollup
        │   ├── pipeline.rs             # drug programs, clinical trials, revisions, landscape, catalysts
        │   ├── funds.rs                # tracked 13F funds, holdings, consensus, per-ticker ownership
        │   ├── alerts.rs               # feeds, press releases, alerts inbox, policies, channels, dossier export
        │   ├── target_biology.rs       # targets, program-target links, Open Targets sync, Europe PMC literature
        │   ├── clinical_evidence.rs    # readouts, CT.gov results import, translational matrix, openFDA, BulkEvidenceCache
        │   ├── command_palette.rs      # unified Cmd+K search endpoint
        │   └── tests.rs                # Axum router integration tests
        └── cli.rs                      # CLI dispatcher, CliError, shared resolvers (`tome`)
            └── cli/
                ├── args.rs             # clap Cli/Command argument definitions
                ├── manage.rs           # portfolio, asset, and tx subcommand handlers
                ├── reports.rs          # holdings, snapshot, and performance handlers
                ├── research.rs         # SEC sync, runway, pipeline, trials, dossier export CLI handlers
                ├── funds.rs            # 13F fund tracking & sync CLI handlers
                ├── alerts.rs           # alert listing, digest & channel test CLI handlers
                ├── format.rs           # terminal table and number formatters
                └── tests.rs            # CLI integration tests
```

## Notes

- **`lib.rs` is the crate root; `main.rs` is a thin consumer of it.** Everything worth testing lives in the library.
- **No feature flags for core capabilities.** SQLite, Yahoo Finance, and all research providers are compiled in; tests use `Store::open_in_memory()`, `MockProvider`, and `MockResearchProvider` to run fast and offline.
- **`domain/` never imports from `engine/`, and neither imports from `app/`.**
