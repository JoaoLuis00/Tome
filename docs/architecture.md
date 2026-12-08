# Tome — Architecture

Tome is a single-binary, self-hosted personal investment and biotech research workbench written in Rust and Svelte 5. This document explains the design philosophy, layer boundaries, data flows, caching model, SQLite persistence schema, and frontend architecture.

---

## Core Philosophy

1. **Event-sourced ledger, stateless pure engines.**
   Only source-of-truth inputs (`Portfolio`, `Asset`, `Transaction`, watchlists, curated research records, and cached provider payloads) are persisted. Derived outputs — `Position`, `PositionValuation`, `PortfolioSnapshot`, `PortfolioPerformance`, `CashRunwaySummary`, `PipelineValuationSummary`, `TrialDesignScore`, `TargetBiologySummary`, `ReadoutAuditReport`, `TranslationalScoreSummary`, `PosCalibration`, and `AssetDossier` — are **never persisted** and are deterministically recomputed from stored state on demand.
2. **Exact decimal math end-to-end.**
   All quantities, prices, fees, taxes, FX rates, valuations, runway metrics, and audit/calibration scores use `rust_decimal::Decimal` — never `f64` (internal numerical solvers such as XIRR, normal/Student-t distributions, and log-odds calibration convert outputs back to `Decimal`). SQLite stores decimals as `TEXT`, and the JSON API serializes them as strings so JavaScript never introduces floating-point drift.
3. **Dependencies point strictly inward (`app/` → `engine/` → `domain/`).**
   `domain/` and `engine/` perform zero I/O (no SQLite, no HTTP, no filesystem). Portfolio accounting, performance analytics, runway/rNPV math, trial rigor scoring, statistical readout auditing, and PoS calibration are deterministic and tested entirely in memory.
4. **Single binary, local-first, cached-first.**
   The compiled Svelte 5 PWA (`web/dist/`) is embedded directly into the Rust binary via `rust-embed`, and SQLite is compiled in via bundled `rusqlite` (WAL mode, `PRAGMA foreign_keys = ON`). Running Tome is one executable and one database file (`tome.db`). Read endpoints paint immediately from local SQLite cache (`?offline=true` for market quotes; zero network I/O for research matrices, dossiers, and valuations) and refresh external providers only on explicit sync or background poller cadences.
5. **Asset-centric extensibility.**
   Research modules (theses, notes, SEC EDGAR filings, cash runway, drug programs, ClinicalTrials.gov trials, catalysts, 13F hedge funds, press releases, alerts, biological targets, preclinical literature, trial readouts, translational matrices, and FDA labels) attach by `AssetId` (UUIDv7) without complicating the core portfolio ledger.

---

## System Overview

Both the CLI (`tome buy`, `tome snapshot`, `tome research ...`, `tome funds ...`, `tome alerts ...`) and the HTTP server (`tome serve`) sit in `src/app/` and share the exact same `Store`, `CachedMarketData`, `ResearchServices`, background `poller`, and pure `engine/`.

```mermaid
flowchart TB
    subgraph Clients["Clients"]
        Browser["Browser / PWA (Svelte 5 + lightweight-charts)"]
        Terminal["Terminal (CLI)"]
    end

    subgraph Binary["Single Rust Binary (tome)"]
        subgraph AppLayer["app/ — I/O, Transport & Orchestration"]
            Server["app/server/ (Axum REST API + rust-embed UI)"]
            CLI["app/cli/ (clap subcommands & tables)"]
            Poller["app/poller.rs + notifier.rs (dual-cadence scheduler, dossier builder, push)"]
            MD["app/market_data.rs (YahooFinanceProvider + CachedMarketData)"]
            RP["app/research_providers/ (EDGAR, 13F/OpenFIGI, CT.gov, PR/RSS, Open Targets, Europe PMC, openFDA)"]
            Store["app/storage/ (SQLite Store, migrations v1-v14)"]
        end

        subgraph Core["Pure Core — Zero I/O"]
            Engine["engine/ (portfolio, performance, research/rNPV, trial_analysis, target_biology, clinical_evidence, funds, alerts, dossier)"]
            Domain["domain/ (Portfolio, Asset, Transaction, Research, TargetBiology, ClinicalEvidence, Funds, Alerts)"]
            Contracts["market_data.rs & research_data.rs (provider traits, DTOs, MockProvider, MockResearchProvider)"]
        end
    end

    subgraph External["External State & Feeds"]
        DB[("SQLite (tome.db, WAL)")]
        Yahoo["Yahoo Finance (Quotes, FX, OHLCV, Fundamentals)"]
        ResearchAPIs["SEC EDGAR · OpenFIGI · ClinicalTrials.gov v2 · IR/PR RSS · Open Targets · Europe PMC · openFDA"]
        Push["Push Channels (ntfy, Discord, Telegram, Webhook)"]
    end

    Browser -- "HTTP JSON (/api/*) & Embedded SPA" --> Server
    Terminal --> CLI

    Server --> Store
    Server --> MD
    Server --> RP
    Server --> Engine
    Server --> Poller

    CLI --> Store
    CLI --> MD
    CLI --> RP
    CLI --> Engine

    Poller --> Store
    Poller --> MD
    Poller --> RP
    Poller --> Engine
    Poller --> Push

    MD --> Store
    MD --> Yahoo
    RP --> ResearchAPIs
    Store --> DB

    Engine --> Domain
    Engine --> Contracts
    MD -. implements .-> Contracts
    RP -. implements .-> Contracts
```

---

## Layer Boundaries

| Layer | Path | Responsibility | Allowed Dependencies |
| :--- | :--- | :--- | :--- |
| **Domain** | `src/domain/` | Core ledger entities, biotech research & scientific intelligence models, value types (`Ticker`, `Currency`, 18 UUIDv7 IDs in `src/ids.rs`), and validation invariants. | `std`, `chrono`, `rust_decimal`, `serde`, `uuid` |
| **Provider Contracts** | `src/market_data.rs`, `src/research_data.rs` | Provider-agnostic DTOs and traits (`MarketDataProvider`, `SecEdgarProvider`, `ClinicalTrialsProvider`, `Sec13fProvider`, `OpenFigiProvider`, `PressReleaseProvider`, `OpenTargetsProvider`, `LiteratureProvider`, `OpenFdaProvider`) plus offline `MockProvider` / `MockResearchProvider` and `Noop*` adapters. | `domain/` |
| **Engine** | `src/engine/` | Pure accounting replay, TWR/XIRR/drawdown performance, cash runway & rNPV-lite valuation, trial design rigor & protocol drift diffing, target biology & preclinical literature rigor scoring, statistical readout auditing, 5-pillar translational fidelity scoring, evidence-anchored PoS calibration, 13F QoQ diffing, alert policy routing, and Markdown dossier rendering. | `domain/`, `market_data.rs`, `research_data.rs` |
| **App** | `src/app/` | SQLite persistence & migrations (`storage/`), Yahoo Finance + TTL caching (`market_data.rs`), rate-limited research providers (`research_providers/`), dual-cadence background poller & push notifier (`poller.rs`, `notifier.rs`), CLI (`cli/`), and Axum HTTP server + `rust-embed` UI (`server/`). | Everything inward |
| **Web Workbench** | `web/src/` | Svelte 5 + TypeScript SPA communicating strictly over `/api/*`, compiled by Vite into `web/dist/` and embedded into the binary. Verified by Playwright E2E specs (`web/e2e/`) running against `tome serve --mock-providers`. | REST API only |

### Concurrency Invariant

`AppState.store` is an `Arc<Mutex<Store>>`. Handlers acquire the lock only for synchronous SQLite reads/writes and **never hold the lock across `.await`**. Long-running external syncs (`SEC`, `ClinicalTrials.gov`, `13F`, `PRs`, `Open Targets`, `Europe PMC`, `CT.gov readouts`) are deduplicated via per-key `try_begin_sync` in-flight guards on `AppState`.

---

## Request & Data Flows

### 1. Cached-First Portfolio Snapshot & Oversell-Safe Trade Entry

On page load (and portfolio switch), the workbench fetches `?offline=true` first so holdings and P&L render immediately from SQLite, then issues a live refresh to update stale quotes and FX rates concurrently. Before persisting any `Buy`/`Sell`/`Split`/`Dividend`, the server replays existing history through `build_holdings` to guarantee invariants (such as rejecting oversells).

```mermaid
sequenceDiagram
    participant UI as Svelte Workbench
    participant API as Axum Server
    participant Store as SQLite Store
    participant Cache as CachedMarketData
    participant Yahoo as Yahoo Finance
    participant Engine as Pure Engine

    Note over UI,Engine: 1. Cached-first load (instant paint)
    UI->>API: GET /api/portfolios/{id}/snapshot?offline=true
    API->>Store: Load assets, transactions, cached prices & FX
    API->>Engine: generate_snapshot(txs, assets, cached_prices, cached_fx)
    Engine-->>API: PortfolioSnapshot
    API-->>UI: 200 OK (JSON, Decimal as string)

    Note over UI,Engine: 2. Background live refresh
    UI->>API: GET /api/portfolios/{id}/snapshot
    API->>Store: Load assets & transactions
    API->>Cache: get_prices_and_fx(open_assets, base_ccy, ttl)
    Cache->>Store: Check price_cache freshness
    alt Any symbol or FX pair is missing or expired
        Cache->>Yahoo: Concurrent batch fetch (stale symbols + FX pairs)
        Yahoo-->>Cache: Spot prices & FX rates
        Cache->>Store: Upsert price_cache
    end
    Cache-->>API: Fresh prices + FxRates
    API->>Engine: generate_snapshot(...)
    Engine-->>API: Updated PortfolioSnapshot
    API-->>UI: 200 OK (live valuation)

    Note over UI,Engine: 3. Validated trade write
    UI->>API: POST /api/portfolios/{id}/transactions
    API->>Store: Load existing portfolio transactions
    API->>Engine: build_holdings(existing + candidate_tx)
    alt Invariant violated (e.g. oversell)
        Engine-->>API: EngineError
        API-->>UI: 422 Unprocessable Entity
    else Valid ledger state
        Engine-->>API: Valid holdings
        API->>Store: INSERT INTO transactions
        API-->>UI: 201 Created
    end
```

### 2. Multi-Tier Market Data Caching

Different market data has distinct latency, rate-limit, and freshness profiles, isolated into independent cache tables:

- **`price_cache`** (TTL ~15m): spot price + serialized `QuoteSummary` JSON for watchlist/holdings quotes and FX pairs (`EURUSD=X`).
- **`candle_cache`** (TTL 5m intraday / 6h daily): range-keyed OHLCV candles for `TickerView` charts.
- **`fundamentals_cache`** (TTL 6h): valuation ratios and analyst consensus fetched through Yahoo's cookie/crumb-authenticated `info_connector` mutex so slow scrapes never block fast quote/chart calls.
- **`daily_price_cache` + `daily_price_meta`**: split-unadjusted daily closes and historical FX series backing `engine/performance.rs` (TWR, XIRR, Max Drawdown).

### 3. Research Sync, Evidence Assembly & Alert Routing

External scientific/regulatory providers are fetched only during explicit user syncs or background poller ticks (respecting per-provider rate limits and `try_begin_sync` deduplication). Read paths (`GET /api/research/matrix`, `GET /api/assets/{id}/programs`, `GET /api/assets/{id}/dossier`, `tome research export`) perform **zero network I/O**:

- **`BulkEvidenceCache`** (`src/app/server/clinical_evidence.rs`) preloads all Phase 7B/7C tables in O(1) SQL queries for `GET /api/research/matrix`, avoiding N+1 queries inside the `Store` mutex.
- **6-Stream Evidence-Anchored PoS Calibration** (`engine/clinical_evidence.rs`) combines historical Therapeutic Area × Stage base rates with bounded log-odds shifts from:
  1. Trial Design Rigor & Halted Trials (7A)
  2. Open Targets Human Genetic Validation & Organ Safety (7B)
  3. Preclinical Literature Rigor (7B)
  4. Statistical Readout Audit — power/MDE, Welch Student-t, Schoenfeld log-rank, dropout imbalance, PR spin linting (7C)
  5. 5-Pillar Translational Fidelity Matrix (7C, deduplicated against Stream 2 genetics)
  6. openFDA Class Safety & Approved SoC Labels (7C)
- **Dual-Cadence Poller & Alerts** (`src/app/poller.rs`, `src/app/notifier.rs`): runs intraday price-spike & PR/RSS checks alongside slower SEC/CT.gov/13F syncs, evaluates Held vs Watchlist `alert_policies`, emits cross-ticker `ClassReadThrough` alerts on shared biological targets, delivers instant push notifications (`ntfy`, Discord, Telegram, Webhook), and compiles weekly digests.

---

## SQLite Persistence Schema (v14)

Migrations run automatically on `Store::open` via `PRAGMA user_version` inside `BEGIN IMMEDIATE` transactions with `PRAGMA foreign_keys = ON` and `PRAGMA journal_mode = WAL`.

```mermaid
erDiagram
    PORTFOLIOS ||--o{ TRANSACTIONS : "contains (CASCADE)"
    ASSETS ||--o{ TRANSACTIONS : "referenced by (RESTRICT)"
    WATCHLISTS ||--o{ WATCHLIST_MEMBERS : "groups (CASCADE)"
    ASSETS ||--o{ WATCHLIST_MEMBERS : "pinned in (CASCADE)"
    ASSETS ||--o| ASSET_THESES : "has thesis (CASCADE)"
    ASSETS ||--o{ RESEARCH_NOTES : "has journal (CASCADE)"
    ASSETS ||--o{ SEC_FILINGS : "files (CASCADE)"
    ASSETS ||--o| BIOTECH_FINANCIALS : "has runway (CASCADE)"
    ASSETS ||--o{ DRUG_PROGRAMS : "develops (CASCADE)"
    ASSETS ||--o{ CLINICAL_TRIALS : "runs (CASCADE)"
    DRUG_PROGRAMS ||--o{ CLINICAL_TRIALS : "linked (SET NULL)"
    CLINICAL_TRIALS ||--o{ CLINICAL_TRIAL_REVISIONS : "amendments (CASCADE)"
    CLINICAL_TRIALS ||--o{ TRIAL_READOUTS : "readouts (CASCADE)"
    DRUG_PROGRAMS ||--o| PROGRAM_TRANSLATIONAL_MATRIX : "scored by (CASCADE)"
    DRUG_PROGRAMS ||--o{ FDA_DRUG_LABELS : "benchmarked by (CASCADE)"
    DRUG_PROGRAMS ||--o{ DRUG_PROGRAM_TARGETS : "targets (CASCADE)"
    BIOLOGICAL_TARGETS ||--o{ DRUG_PROGRAM_TARGETS : "linked (CASCADE)"
    TRACKED_FUNDS ||--o{ FUND_13F_FILINGS : "files (CASCADE)"
    FUND_13F_FILINGS ||--o{ FUND_13F_HOLDINGS : "reports (CASCADE)"
```

### Table Catalog by Migration

| Domain | Migrations | Tables |
| :--- | :--- | :--- |
| **Core Ledger** | v1–v2 | `portfolios`, `assets`, `transactions` |
| **Market Caches** | v1, v3–v5 | `price_cache`, `candle_cache`, `fundamentals_cache`, `daily_price_cache`, `daily_price_meta` |
| **Research Foundation** | v6 | `watchlists`, `watchlist_members` (migrated from v3 `watchlist_items`), `asset_theses`, `research_notes`, `analyst_ratings`, `app_settings` |
| **SEC EDGAR & Runway** | v7, v11 | `asset_external_ids`, `sec_filings`, `biotech_financials` (XBRL cash/burn/debt + pro-forma overrides) |
| **Pipeline, Trials & Catalysts** | v8, v12 | `drug_programs` (`therapeutic_area` added in v14), `clinical_trials` (`protocol_json`, `endpoint_hardness_override`), `clinical_trial_revisions`, `catalysts` |
| **Specialist 13F Funds** | v9 | `tracked_funds`, `fund_13f_filings`, `fund_13f_holdings`, `cusip_ticker_map` |
| **PRs, Alerts & Delivery** | v10 | `asset_feeds`, `press_releases`, `alert_policies`, `notification_channels`, `research_alerts` |
| **Target Biology & Literature** | v13 | `biological_targets`, `drug_program_targets`, `literature_papers` |
| **Clinical Evidence (7C)** | v14 | `trial_readouts`, `program_translational_matrix`, `fda_drug_labels` |

---

## Frontend Workbench Architecture

The web UI (`web/src/`) is a zero-framework-bloat Svelte 5 + TypeScript SPA built around hairline-divided panes with Dark (Soft Charcoal) and Light (Warm Cream Paper) themes:

- **`App.svelte` (Workbench Coordinator):** Manages active portfolio selection, multi-watchlist switching, open tabs (`Overview`, `Research Hub`, individual `TickerView` tabs), global `LIVE`/`OFFLINE` toggle, `Cmd+K` / `Ctrl+K` `CommandPalette`, settings modal, theme toggle, and intraday quote polling.
- **`OverviewView.svelte`:** Portfolio KPIs, interactive `EquityCurveChart` (`Value` / `TWR %`), interactive `AllocationChart` (`Asset` / `Ccy` / `Type`), open holdings table, and `TransactionsView`.
- **Dual-Mode `TickerView.svelte` (`Chart | Research`):**
  - *Chart mode:* `lightweight-charts` v5 OHLCV with EMA 20 / SMA 50, volume, `Avg Cost` line, trade execution markers, catalyst markers, and right-hand `Key Metrics` inspector.
  - *Research mode (`TickerResearchView.svelte`):* Living Thesis (Markdown) & Research Journal, Analyst Ratings, `TickerFilingsRunway` (SEC filings + cash runway/dilution overrides), `TickerPipelineView` (Drug Programs, rNPV vs EV, Target Biology linking, `ProgramLandscapeModal`, `ProgramEvidenceDrawer` for PoS/Translational/openFDA, `TrialDetailDrawer` with `TrialReadoutsPanel`, and `LiteraturePanel`), `TickerCatalystsView`, `TickerFundOwnership`, `TickerPressReleases`, and one-click Markdown/JSON Dossier export.
- **`ResearchHubView.svelte`:** Cross-portfolio command center with 5 sub-tabs — `BiotechMatrix` (cash runway, trial rigor, Evidence PoS, translational grade, FDA boxed warnings, rNPV/EV, smart money), `CatalystCalendar`, `HedgeFundsView` (13F consensus & holdings), `TargetHubView` (shared target graph & cross-ticker programs), and `AlertsInbox` (triage + policy/channel management).
- **Resizable Panes (`web/src/lib/resize.ts`) & Modular CSS (`web/src/styles/`):** Pointer-driven hairline drag handles persisted in `localStorage` (`tome:*`), with modular theme tokens (`tokens.css`) and feature stylesheets (`archival.css`, `research.css`, `trial-intelligence.css`, `target-biology.css`, `clinical-evidence.css`, `command-palette.css`, `workspace.css`).
- **Single-Binary Embedding & E2E Testing:** Vite builds static assets into `web/dist/` which `rust-embed` packs into `tome`. Playwright E2E specs (`web/e2e/*.spec.ts`) run against `tome serve --mock-providers` using isolated temporary SQLite databases.
