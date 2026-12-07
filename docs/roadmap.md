# Tome — Product Roadmap

Product-driven milestones for building Tome into a self-hosted personal investment platform. Default reporting currency is `USD`, with multi-currency support (EUR, USD, GBP, CHF, JPY).

---

## Phase 1 — Cleanup & Foundation Refactor (Done)

Remove early learning scaffolding and put the core on a fast, scalable foundation.

- [x] Remove learning artifacts (`dispatch.rs`, walkthrough docs, feature-flag matrix)
- [x] Add `serde`, `serde_json`, and async runtime (`tokio` + async `yahoo_finance_api`)
- [x] Fix core domain & engine foundations:
  - Sort transactions inside `build_holdings` (engine no longer depends on pre-sorted input)
  - Track `cost_basis` directly during replay to eliminate repeating-decimal rounding drift
  - Switch `AssetId` to UUIDv7; add `yahoo_symbol` and `isin` to `Asset`; normalize `Ticker`
  - Make `Portfolio` a lightweight persisted entity (`id`, `name`, `base_currency` defaulting to `USD`) and link `Transaction` via `portfolio_id`
- [x] Replace `Repository<T>` with a single SQLite `Store` using `PRAGMA user_version` migrations, foreign keys, `UNIQUE(ticker, exchange)`, and a `price_cache` table
- [x] Update `MarketDataProvider` to async, accepting `&Asset` (no manual ticker map), returning `MarketData` (preserving timestamps), with concurrent batch fetching
- [x] Compose `StorageError` into top-level `tome::Error`

---

## Phase 2 — Core Portfolio Engine Upgrade (Done)

Real-world accounting for US + European portfolios.

- [x] Extend `TransactionType`:
  - `Buy { quantity, price, fee }`
  - `Sell { quantity, price, fee }`
  - `Dividend { amount, tax }` (supports US withholding tax)
  - `Split { ratio }`
- [x] Multi-currency valuation & FX:
  - Fetch live FX rates via Yahoo (`EURUSD=X`, etc.) with caching in `price_cache` (`CachedMarketData`)
  - Optional `fx_rate` on `Transaction` (asset currency → portfolio base currency)
  - Expose native and base-currency figures on `PositionValuation` and `PortfolioSnapshot`
- [x] Add `total_dividends` (gross/tax/net) and `total_return` (`realized_pnl + unrealized_pnl + net_dividends`)

---

## Phase 3 — Ergonomic CLI (Done)

Fast daily-driver terminal interface (`clap`) over SQLite + live cached quotes.

- [x] `tome portfolio list` / `create`
- [x] `tome buy` / `sell` / `dividend` / `split` / `tx list` / `tx delete`
- [x] `tome asset search` / `add` / `list` (auto-populates metadata from Yahoo on first use)
- [x] `tome holdings` / `snapshot` (live quotes + FX conversion by default, `--offline` cache fallback, `--json`)
- [ ] *(Deferred)* `tome import <file.csv>` for bulk loading broker trade history (can be added later as a standalone subcommand)

---

## Phase 4 — Self-Hosted Web App (API + Mobile-Friendly PWA) (Done)

Single self-hosted binary (`tome serve`) serving a Rust JSON API (`axum`) and an embedded Svelte 5 + TradingView `lightweight-charts` workbench (`rust-embed`).

- [x] `axum` REST API over `Store`, engine, cached live intraday quotes, OHLCV history, and persisted watchlist (`tome serve`)
- [x] Responsive, mobile-friendly PWA workbench (collapsible Watchlist Rail, multi-ticker TA tabs with candlesticks/EMA/SMA/volume/`Avg Cost`/trade markers, portfolio overview, holdings & allocation, transaction entry/history, dark & light modes)
- [x] Self-hosted packaging (single embedded binary, multi-stage `Dockerfile`, SQLite backup guidance)

---

## Phase 5 — Historical Performance & Charting (Done)

- [x] Fetch and cache daily historical prices & FX rates
- [x] Compute historical portfolio value series, TWR, and XIRR
- [x] Interactive equity curve and allocation charts in the web UI

---

## Phase 6 — Investment & Biotech Research Hub (Done)

Separate module(s) keyed by `AssetId` behind swappable provider traits (free public feeds on day 1, upgradeable to paid biotech/market providers later).

- [x] **6A — Research Foundation:** Multiple watchlists, per-asset Living Thesis (Markdown) & dated Research Journal, Wall Street consensus ratings/targets + per-bank targets table, dual-mode `TickerView` (`Chart | Research`), `Research Hub` tab shell, and minimal Settings modal
- [x] **6B — SEC EDGAR & Biotech Cash Runway:** Filterable EDGAR filings feed (`10-K/Q`, `8-K`, `S-3/424B5` dilution, `Form 4/13D/G`), auto XBRL cash/burn/runway/dilution with manual pro-forma overrides, and cross-portfolio Biotech Matrix
- [x] **6C — Drug Pipeline, ClinicalTrials.gov & Catalysts:** Curated drug programs + selective ClinicalTrials.gov v2 NCT tracking/diffing, optional rNPV-lite vs EV, exact + fuzzy catalyst tracker (`Q3 2026` / `2H 2026`), chart overlays, and cross-portfolio Catalyst Calendar
- [x] **6D — Specialist Hedge Funds (13F):** Quarterly SEC `13F-HR` holdings & QoQ variance (`NEW / ADDED / TRIMMED / EXITED`) for tracked biotech funds (Baker Bros, RA Capital, Perceptive, etc.), OpenFIGI CUSIP→Ticker mapping, Smart Money Consensus, and per-ticker fund ownership table
- [x] **6E — Live Alerts, PRs, Weekly Digest & Dossier Export:** Wire-filtered PR / Company IR RSS alerts, intraday price-spike safety net, Held vs Watchlist policy matrix (`Off | In-App | Weekly Digest | Instant Push`), dual-cadence scheduler, push channels (`ntfy`, Discord, Telegram, Webhook), and full Markdown/JSON dossier export

---

## Phase 7 — Scientific & Clinical Intelligence (In Progress)

Deepen the biotech research hub from financial/event tracking into clinical rigor, biological target validation, and translational analysis (details in [phase_7_plan.md](phase_7_plan.md)).

- [x] **7A — Deep ClinicalTrials.gov, Trial Rigor, Protocol Drift & Competitive Graveyard:** Full CT.gov v2 protocol ingestion (design, masking, arms, primary/secondary endpoints, eligibility, site footprint, `whyStopped`, `hasResults`), pure 0–100 Trial Design Rigor Scorecard, protocol-amendment revision history & drift alerts, and per-program Competitive Landscape & Trial Graveyard analysis
- [ ] **7B — Target Biology (Open Targets), Literature (Europe PMC) & Class Read-Through Alerts:** Structured `BiologicalTarget` graph linked to `DrugProgram`, human genetic validation/tractability/safety liabilities via Open Targets, PubMed/PMC/bioRxiv evidence feed via Europe PMC, Target Hub view, and cross-ticker `ClassReadThrough` alerts
- [ ] **7C — Statistical Readout Auditor, Translational Matrix, openFDA & Evidence-Anchored PoS:** Structured `TrialReadout` cards (CT.gov `resultsSection` + manual PR/poster entry) with power/MDE & red-flag checks, 5-pillar Translational Fidelity Matrix, openFDA class safety/SoC lookup, and evidence-calibrated PoS wired into rNPV & dossier export
