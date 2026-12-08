# Domain Model

Core entities, invariants, and boundaries for Tome across the portfolio ledger, performance analytics, biotech research hub, and scientific/clinical intelligence layers.

## Core Principles

1. **Event-sourced ledger, derived analytics:** Only source-of-truth records are persisted. `Position`, `PositionValuation`, `PortfolioSnapshot`, `PortfolioPerformance`, `CashRunwaySummary`, `PipelineValuationSummary`, `TrialDesignScore`, `TargetBiologySummary`, `ReadoutAuditReport`, `TranslationalScoreSummary`, and `PosCalibration` are pure Engine outputs regenerated on demand.
2. **Exact decimal math:** All monetary, quantity, runway, valuation, and score values use `rust_decimal::Decimal` — never `f64` (numerical solvers convert outputs back to `Decimal`).
3. **Time-ordered UUIDv7 IDs (`src/ids.rs`):** Every entity uses a distinct UUIDv7 newtype over `Uuid`:
   - Ledger: `PortfolioId`, `AssetId`, `TransactionId`
   - Research & Pipeline: `WatchlistId`, `ResearchNoteId`, `AnalystRatingId`, `DrugProgramId`, `ClinicalTrialId`, `TrialRevisionId`, `CatalystId`
   - 13F & Alerts: `TrackedFundId`, `FundFilingId`, `NotificationChannelId`, `ResearchAlertId`
   - Scientific & Clinical Intelligence: `BiologicalTargetId`, `LiteraturePaperId`, `TrialReadoutId`, `FdaLabelId`
   Sorting transactions by `(date, id)` deterministically orders same-day entries by creation time.
4. **Pure Engine:** Everything under `src/engine/` is deterministic and side-effect free (zero I/O). `build_holdings` sorts per-asset transactions by `ordering_key()` internally so callers never have to pre-sort.

---

## 1. Core Portfolio Ledger & Performance

### `Portfolio` (`src/domain/portfolio.rs`)
Persisted container for a set of transactions.
- `id: PortfolioId`, `name: String`, `base_currency: Currency` (defaults to `Currency::Usd`).

### `Asset` (`src/domain/asset.rs`)
Static descriptive metadata for a tradable instrument.
- `id: AssetId` (uniqueness on `(ticker, exchange)` enforced by SQLite)
- `ticker: Ticker` (trimmed & uppercased newtype over `String`), `name`, `exchange`
- `currency: Currency` (`Usd`, `Eur`, `Gbp`, `Chf`, `Jpy`), `asset_type: AssetType` (`Stock`, `Etf`)
- `yahoo_symbol: Option<String>` (provider override, e.g. `"VWCE.DE"`; falls back to `ticker` via `Asset::market_symbol()`)
- Optional metadata: `isin`, `sector`, `industry`, `country`

### `Transaction` (`src/domain/transaction.rs`)
Immutable trade/event record belonging to a portfolio and asset.
- `id: TransactionId`, `portfolio_id: PortfolioId`, `asset_id: AssetId`, `date: NaiveDate`
- `transaction_type: TransactionType`:
  - `Buy { quantity, price, fee }` (buy fee added to cost basis)
  - `Sell { quantity, price, fee }` (sell fee deducted from net proceeds; oversell rejected)
  - `Dividend { amount, tax }` (`net = amount - tax`)
  - `Split { ratio }` (scales held quantity while keeping total cost basis unchanged)
- `fx_rate: Option<Decimal>` (optional historical rate from asset currency → portfolio base currency; falls back to spot/daily FX when absent)
- `notes: Option<String>`

### `Position`, `PositionValuation` & `PortfolioSnapshot` (`src/domain/position.rs`, `src/domain/snapshot.rs`)
- `Position` (native currency): `asset_id`, `quantity`, `average_cost`, `cost_basis`, `realized_pnl`, `gross_dividends`, `dividend_tax` (`net_dividends()`). Tracks `cost_basis` directly to prevent repeating-decimal drift; full exit (`quantity == 0`) resets `cost_basis`/`average_cost` to zero while preserving cumulative `realized_pnl` and dividends.
- `PositionValuation`: pairs `Position` with spot `current_price` and `fx_rate` to expose both native and base-currency figures.
- `PortfolioSnapshot`: point-in-time valuation in `base_currency` with deterministically sorted open positions and aggregate totals (`total_net_dividends()`, `total_pnl()`, `total_return()`).

### `PortfolioPerformance` (`src/domain/performance.rs`)
Pure daily time-series replay (`compute_performance`, `compute_xirr`):
- `PerformanceRange` (`1M`, `3M`, `6M`, `YTD`, `1Y`, `ALL`)
- Daily `PerformancePoint` series (total value, cost basis, cumulative TWR, net cashflows)
- Summary metrics: `twr_pct`, `xirr_pct` (money-weighted IRR), `max_drawdown_pct`, `net_contributions`, `total_return`.

---

## 2. Investment & Biotech Research (`src/domain/research.rs`)

All research entities attach to `AssetId` (and optionally `DrugProgramId` or `ClinicalTrialId`).

- **Watchlists & Workspace (`Watchlist`, `AssetThesis`, `ResearchNote`, `AnalystRating`):**
  - Multiple named watchlists (`watchlist_members`), per-asset Markdown living thesis, dated research journal notes, and analyst price targets/actions (`Buy`/`Hold`/`Sell`, `Initiate`/`Upgrade`/`Downgrade`/`Reiterate`).
- **SEC EDGAR & Biotech Cash Runway (`SecFiling`, `BiotechFinancials`, `CashRunwaySummary`):**
  - Categorized EDGAR filings (`10-K/Q`, `8-K`, `S-3/424B5` dilution, `Form 4/13D/G`) and XBRL-extracted cash, marketable securities, debt, operating cash burn, and share counts.
  - Manual pro-forma overrides (`override_cash`, `override_debt`, `override_quarterly_burn`, `override_as_of_date`) take precedence over XBRL values.
  - `CashRunwaySummary` computes months of runway, cash-out date, `RunwayTier` (`Critical`, `Watch`, `Healthy`, `CashFlowPositive`, `Unknown`), and 1-year share dilution %.
- **Drug Pipeline & Valuations (`DrugProgram`, `ProgramStage`, `DrugModality`, `ProgramValuation`, `PipelineValuationSummary`):**
  - Curated therapeutic programs with `stage` (`Preclinical`, `Phase1`, `Phase1_2`, `Phase2`, `Phase2_3`, `Phase3`, `Filed`, `Approved`, `Discontinued`), `modality`, `mechanism_of_action`, `indication`, optional explicit `therapeutic_area: Option<TherapeuticArea>`, and optional rNPV-lite parameters (`peak_sales_usd`, `probability_of_success`, `ownership_pct`, `peak_sales_multiple`).
  - `PipelineValuationSummary` computes both manual-PoS rNPV-lite and Evidence-Anchored PoS rNPV-lite (plus `pipeline_to_ev_ratio` / `evidence_pipeline_to_ev_ratio`), excluding `Discontinued` programs from totals.
- **Clinical Trials, Rigor & Protocol Drift (`ClinicalTrial`, `TrialProtocolDetails`, `TrialDesignScore`, `TrialRevision`, `CompetitiveLandscapeSummary`):**
  - Deep CT.gov v2 protocol details (study type, allocation, masking, primary/secondary outcomes, arm groups, site footprint, countries, `why_stopped`, `has_results`).
  - Pure 0–100 `TrialDesignScore` (A–F grade) across randomization, blinding, control arm, endpoint hardness (with analyst override), sample size, and multi-center rigor.
  - `TrialRevision` tracks protocol amendments (status shifts, primary completion date drift, enrollment cuts, endpoint/arm changes, results posting); `CompetitiveLandscapeSummary` categorizes active rivals vs terminated/withdrawn graveyard trials by inferred stop reason.
- **Catalysts (`Catalyst`, `CatalystKind`, `DatePrecision`):**
  - Exact dates or fuzzy windows (`Quarter`, `HalfYear`, `Year`, `Month`, `Exact`) with deterministic resolution bounds for upcoming/overdue calendar sorting.

---

## 3. Specialist Hedge Funds & Alerts (`src/domain/funds.rs`, `src/domain/alerts.rs`)

- **13F Hedge Funds (`TrackedFund`, `Fund13fFiling`, `Fund13fHolding`, `FundHoldingDiff`, `SmartMoneyConsensus`):**
  - Tracks specialist funds by SEC CIK, parses quarterly `13F-HR` holdings (mapping CUSIPs to tickers via OpenFIGI), computes QoQ changes (`New`, `Added`, `Unchanged`, `Trimmed`, `Exited`), and rolls up cross-fund consensus per asset.
- **Feeds, Alerts & Dossiers (`AssetFeed`, `PressRelease`, `AlertPolicy`, `NotificationChannel`, `ResearchAlert`, `AssetDossier`):**
  - Per-asset IR RSS/Atom feeds and wire-filtered press releases.
  - Held vs Watchlist `AlertPolicy` matrix (`Off`, `InApp`, `WeeklyDigest`, `InstantPush`) across alert categories (filings, trial drift, catalysts, runway, price spikes, PRs, 13F moves, class read-through).
  - `AssetDossier`: zero-I/O complete research snapshot (market, thesis, notes, ratings, financials/runway, pipeline/valuations, trials, catalysts, 13F ownership, filings, PRs, targets, literature, readouts, translational assessments, FDA labels) rendered to JSON or Markdown.

---

## 4. Target Biology & Preclinical Literature (`src/domain/target_biology.rs`)

- **`BiologicalTarget` & `ProgramTargetLink`:** Gene/protein target graph (`hgnc_symbol`, `ensembl_id`, `uniprot_id`, `pathway`) linked M:N to `DrugProgram` (`Inhibitor`, `Agonist`, `Degrader`, `Antagonist`, `Modulator`, `Other`), enabling cross-ticker `ClassReadThrough` alerts when a rival program sharing a target hits a safety/clinical event.
- **`OpenTargetsProfile` & `TargetBiologySummary`:** Persisted Open Targets genetics/tractability/safety profile summarized deterministically into `GeneticValidationTier` (`Strong`, `Moderate`, `Weak`, `None`), modality tractability, and critical organ safety liabilities.
- **`LiteraturePaper` & `PreclinicalRigorChecklist`:** PubMed/PMC/bioRxiv publications linked to assets/programs/targets with a 7-criterion `PreclinicalRigorSummary` (randomization, blinding, replication, power/sample size, human primary/PDX model, dose-response/PK-PD, peer review — treating preprints as non-peer-reviewed).

---

## 5. Clinical Evidence & PoS Calibration (`src/domain/clinical_evidence.rs`)

- **`TrialReadout`, `ReadoutArmResult` & `ReadoutAuditReport`:**
  - Structured trial readout (imported from CT.gov `resultsSection` or logged from PR/poster/paper) with `ReadoutSource`, `ReadoutEndpointType` (`Binary`, `Continuous`, `TimeToEvent`, `Other`), `ReadoutAnalysisPopulation` (`Itt`, `Mitt`, `PerProtocol`, `PostHocSubgroup`, `Unknown`), effect size/HR/CI/p-value/alpha/multiplicity flags, and per-arm counts & outcomes.
  - Pure `audit_trial_readout` computes `StatisticalPowerEstimate` (two-proportion Z, Welch-Satterthwaite Student-t, or Schoenfeld log-rank with CI-derived SE fallback), bidirectional arm dropout imbalance, unfavorable effect direction detection, MDE-based design power checks, sparse/single-arm transparency caps, and PR spin red flags -> 0–100 `credibility_score`, `grade` (A–F), and `statistical_verdict`.
- **`TranslationalAssessment` & `TranslationalScoreSummary`:**
  - 5-pillar 0–5 rubric: Species Homology (20%), PK/PD & Target Engagement (25%), Biomarker Bridge (20%), Human Genetic Concordance (20%, auto-suggested from Open Targets when unassessed), Safety Margin (15%).
- **`FdaDrugLabel` & `OpenFdaSearchHit`:**
  - Pinned openFDA comparator / Standard-of-Care labels keyed by `(program_id, set_id)` capturing boxed warnings, indications, warnings/cautions, adverse reactions, and pharmacologic class.
- **`PosCalibration` & `PosAdjustment`:**
  - Pure `calibrate_program_pos` starts from historical `TherapeuticArea × ProgramStage` LoA base rates (inferred from indication when not explicitly set) and applies bounded cumulative log-odds shifts (`[-1.6, +1.6]`) across all 6 evidence streams (7A trial rigor/halts, 7B target genetics/organ safety, 7B preclinical rigor, 7C readout audit, 7C translational matrix without genetics double-counting, 7C FDA class safety/SoC) with exact additive `delta_pp` waterfall attribution (`base_rate_pct + sum(delta_pp) == evidence_pos_pct`).

---

## 6. External Provider Contracts (`src/market_data.rs`, `src/research_data.rs`)

Intentionally outside `domain/` so domain types remain free of transport concerns:
- `src/market_data.rs`: `MarketData`, `FxRates`, `HistoricalFxRates`, `QuoteSummary`, `Candle`, `ChartRange`, `AssetFundamentals`, `MarketDataProvider` trait, and `MockProvider`.
- `src/research_data.rs`: provider traits and raw fetch DTOs for SEC EDGAR, SEC 13F, OpenFIGI, ClinicalTrials.gov v2 (including `CtGovResultReadout`), Press Releases, Open Targets, Europe PMC, and openFDA, plus `Noop*` adapters and `MockResearchProvider`.
