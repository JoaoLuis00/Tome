# Tome — Architecture

Tome is a single-binary, self-hosted personal investment and research workbench written in Rust and Svelte 5. This document explains the design philosophy, layer boundaries, data flows, caching model, and how upcoming performance and biotech research modules fit into the system.

---

## Core Philosophy

1. **Event-sourced ledger, stateless pure engine.**
   Only immutable inputs (`Portfolio`, `Asset`, `Transaction`) and user workspace state (`watchlist_items`) are stored as source of truth. `Position`, `PositionValuation`, and `PortfolioSnapshot` are **never persisted** — they are deterministically replayed from transaction history on every request. Inserting a backdated trade, fixing a fee, or recording a stock split automatically recomputes every downstream number with zero state drift.
2. **Exact decimal math end-to-end.**
   All quantities, prices, fees, taxes, FX rates, and valuations use `rust_decimal::Decimal` — never `f64`. SQLite stores decimals as `TEXT`, and the JSON API serializes them as strings so JavaScript never introduces floating-point rounding drift.
3. **Dependencies point strictly inward (`app/` → `engine/` → `domain/`).**
   `domain/` and `engine/` perform zero I/O (no SQLite, no HTTP, no filesystem). Accounting logic is fast, deterministic, and tested entirely in memory.
4. **Single binary, local-first, cached-first.**
   The compiled Svelte 5 frontend (`web/dist/`) is embedded directly into the Rust binary via `rust-embed`, and SQLite is compiled in via bundled `rusqlite` (WAL mode). Running Tome is one executable and one database file (`tome.db`). The UI paints immediately from local cache (`?offline=true`), then refreshes live prices in the background.
5. **Asset-centric extensibility.**
   Everything beyond transaction accounting — watchlists, valuation fundamentals, and upcoming personal theses, SEC EDGAR filings, and biotech clinical pipelines/catalysts — attaches by `AssetId` (UUIDv7) in its own persistence/app modules without complicating the pure portfolio engine.

---

## System Overview

Both the CLI (`tome buy`, `tome snapshot`, ...) and the HTTP server (`tome serve`) sit in `src/app/` and share the exact same `Store`, `CachedMarketData`, and pure `engine/`.

```mermaid
flowchart TB
    subgraph Clients["Clients"]
        Browser["Browser / PWA (Svelte 5 + lightweight-charts)"]
        Terminal["Terminal (CLI)"]
    end

    subgraph Binary["Single Rust Binary (tome)"]
        subgraph AppLayer["app/ — I/O, Transport & Orchestration"]
            Server["app/server.rs (Axum REST API + rust-embed UI)"]
            CLI["app/cli.rs (clap commands & tables)"]
            MD["app/market_data.rs (YahooFinanceProvider + CachedMarketData)"]
            Store["app/storage.rs (SQLite Store, migrations v1-v5)"]
        end

        subgraph Core["Pure Core — Zero I/O"]
            Engine["engine/ (portfolio_engine, performance: TWR, XIRR, max drawdown)"]
            Domain["domain/ (Portfolio, Asset, Transaction, Position, Snapshot, Performance)"]
            MDTypes["market_data.rs (MarketDataProvider trait, HistoricalFxRates, Quote, Candle, Fundamentals)"]
        end
    end

    subgraph External["External State & Feeds"]
        DB[("SQLite (tome.db, WAL)")]
        Yahoo["Yahoo Finance (Quotes, FX, OHLCV, Fundamentals)"]
        FutureFeeds["Future Phase 6 Feeds (SEC EDGAR, ClinicalTrials / Catalysts)"]
    end

    Browser -- "HTTP JSON (/api/*) & Embedded Assets" --> Server
    Terminal --> CLI

    Server --> Store
    Server --> MD
    Server --> Engine

    CLI --> Store
    CLI --> MD
    CLI --> Engine

    MD --> Store
    MD --> Yahoo
    Store --> DB

    Engine --> Domain
    Engine --> MDTypes
    MD -. implements .-> MDTypes
    AppLayer -. "Phase 6 (keyed by AssetId)" .-> FutureFeeds
```

---

## Layer Boundaries

| Layer | Path | Responsibility | Allowed Dependencies |
| :--- | :--- | :--- | :--- |
| **Domain** | `src/domain/` | Entities (`Portfolio`, `Asset`, `Transaction`, `Position`, `PortfolioSnapshot`), value types (`Ticker`, `Currency`, UUIDv7 IDs), and validation invariants. | `std`, `chrono`, `rust_decimal`, `serde`, `uuid` |
| **Market Data Contract** | `src/market_data.rs` | Provider-agnostic data structs (`MarketData`, `FxRates`, `QuoteSummary`, `Candle`, `AssetFundamentals`), async `MarketDataProvider` trait, and `MockProvider` for tests. | `domain/` |
| **Engine** | `src/engine/` | Pure accounting replay (`build_holdings`) and multi-currency valuation (`generate_snapshot`). Sorts transactions internally by `(date, id)` and tracks `cost_basis` directly to prevent repeating-decimal drift. | `domain/`, `market_data.rs` |
| **App** | `src/app/` | SQLite persistence (`storage.rs`), Yahoo Finance & TTL caching (`market_data.rs`), CLI (`cli.rs`), and Axum HTTP server + embedded UI (`server.rs`). | Everything inward |
| **Web Workbench** | `web/src/` | Svelte 5 + TypeScript SPA communicating strictly over `/api/*`, compiled by Vite into `web/dist/` and embedded into the binary. | REST API only |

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

---

### 2. Multi-Tier Market Data & Ticker Workbench Caching

Different market data has very different latency, rate-limit, and freshness profiles. Tome isolates them into independent cache tables and endpoints so opening a ticker or polling the watchlist never blocks on slow fundamentals scrapes:

```mermaid
flowchart LR
    subgraph UI["Workbench Views"]
        WL["Watchlist Rail & Overview"]
        Chart["Ticker Chart (1D-ALL)"]
        Metrics["Ticker Key Metrics Inspector"]
    end

    subgraph API["Axum Endpoints"]
        QEP["/api/assets/{id}/quote & /snapshot"]
        HEP["/api/assets/{id}/history?range=..."]
        FEP["/api/assets/{id}/fundamentals"]
    end

    subgraph Cache["SQLite Cache Tables"]
        PC[("price_cache (TTL ~15m, spot + QuoteSummary)")]
        CC[("candle_cache (TTL 5m intraday / 6h daily)")]
        FC[("fundamentals_cache (TTL 6h, valuation ratios)")]
    end

    subgraph Yahoo["YahooFinanceProvider"]
        FastConn["Primary YahooConnector (stateless quote/chart/search)"]
        InfoConn["info_connector Mutex (cookie + crumb auth for ticker info)"]
    end

    WL --> QEP --> PC
    Chart --> HEP --> CC
    Metrics --> FEP --> FC

    PC -- miss/stale --> FastConn
    CC -- miss/stale --> FastConn
    FC -- miss/stale --> InfoConn
```

Keeping Yahoo's cookie/crumb-authenticated `info_connector` in its own `tokio::sync::Mutex` prevents fundamentals fetches from serializing fast quote, chart, or ticker-search calls.

---

## SQLite Persistence Schema (v5)

Migrations run automatically on `Store::open` via `PRAGMA user_version` inside `BEGIN IMMEDIATE` transactions with `PRAGMA foreign_keys = ON` and `PRAGMA journal_mode = WAL`.

```mermaid
erDiagram
    PORTFOLIOS ||--o{ TRANSACTIONS : "contains (CASCADE)"
    ASSETS ||--o{ TRANSACTIONS : "referenced by (RESTRICT)"
    ASSETS ||--o| WATCHLIST_ITEMS : "pinned in (CASCADE)"

    PORTFOLIOS {
        TEXT id PK "UUIDv7"
        TEXT name UK
        TEXT base_currency "USD | EUR | GBP | CHF | JPY"
    }

    ASSETS {
        TEXT id PK "UUIDv7"
        TEXT ticker "UNIQUE(ticker, exchange)"
        TEXT exchange "UNIQUE(ticker, exchange)"
        TEXT name
        TEXT currency
        TEXT asset_type "Stock | Etf"
        TEXT yahoo_symbol "nullable provider override"
        TEXT isin "nullable"
        TEXT sector "nullable"
        TEXT industry "nullable"
        TEXT country "nullable"
    }

    TRANSACTIONS {
        TEXT id PK "UUIDv7 (time-ordered)"
        TEXT portfolio_id FK
        TEXT asset_id FK
        TEXT date "ISO-8601 YYYY-MM-DD"
        TEXT kind "buy | sell | dividend | split"
        TEXT quantity "Decimal as TEXT"
        TEXT price "Decimal as TEXT"
        TEXT fee "Decimal as TEXT"
        TEXT amount "Decimal as TEXT"
        TEXT tax "Decimal as TEXT"
        TEXT split_ratio "Decimal as TEXT"
        TEXT fx_rate "optional historical FX"
        TEXT notes "nullable"
    }

    WATCHLIST_ITEMS {
        TEXT asset_id PK,FK
        INTEGER position
        TEXT added_at "RFC-3339 UTC"
    }

    PRICE_CACHE {
        TEXT symbol PK "ticker or FX pair e.g. EURUSD=X"
        TEXT price "Decimal as TEXT"
        TEXT quote_json "optional QuoteSummary JSON"
        TEXT as_of "RFC-3339 UTC"
    }

    CANDLE_CACHE {
        TEXT symbol PK
        TEXT range_key PK "1d | 5d | 1mo | 3mo | 6mo | ytd | 1y | 5y | max"
        TEXT candles_json "Vec of Candle JSON"
        TEXT as_of "RFC-3339 UTC"
    }

    FUNDAMENTALS_CACHE {
        TEXT symbol PK
        TEXT fundamentals_json "AssetFundamentals JSON"
        TEXT as_of "RFC-3339 UTC"
    }

    DAILY_PRICE_CACHE {
        TEXT symbol PK "ticker or FX pair"
        TEXT date PK "ISO-8601 YYYY-MM-DD"
        TEXT close "Unadjusted Decimal close as TEXT"
    }

    DAILY_PRICE_META {
        TEXT symbol PK
        TEXT earliest_date "ISO-8601 YYYY-MM-DD"
        TEXT latest_date "ISO-8601 YYYY-MM-DD"
        TEXT as_of "RFC-3339 UTC"
    }
```

---

## Frontend Workbench Architecture

The web UI (`web/src/`) is a deliberately minimal, zero-framework-bloat Svelte 5 workbench designed around edge-to-edge hairline-divided panes:

- **`App.svelte` (Workbench Coordinator):** Owns active portfolio selection, open ticker workspace tabs, watchlist state, global `LIVE`/`OFFLINE` toggle, theme (`dark` Soft Charcoal / `light` Warm Cream Paper), cached-first snapshot loading, and periodic intraday quote polling.
- **Independent Ticker Tabs (`TickerView.svelte`):** Each open ticker loads its own quote, OHLCV history (`lightweight-charts` with EMA 20 / SMA 50 / volume / `Avg Cost` line / Buy & Sell execution markers), valuation fundamentals (`Key Metrics` inspector), portfolio position summary, and bottom research dock (`Research & Notes`, `SEC Filings`, `Catalysts`).
- **Resizable Panes (`web/src/lib/resize.ts`):** Pointer-driven hairline drag handles let the user resize the left Watchlist Rail, Overview Allocation pane, right Key Metrics Inspector, and bottom Research Dock, persisted in `localStorage` (`tome:*`) with double-click reset to defaults.
- **Single-Binary Embedding:** Vite outputs static assets into `web/dist/`. At compile time, `rust-embed` packs `web/dist/` into the `tome` binary; `app/server.rs` serves `/api/*` first and falls back to the embedded SPA assets for all other routes.

---

## Extension Points (Roadmap Alignment)

The architecture is intentionally shaped for the next two major phases without refactoring the core:

- **Phase 5 — Historical Performance & Charting (Done):**
  - Daily historical price & FX series retrieval/caching (`daily_price_cache`, `daily_price_meta` with split-unadjusted closes) in `app/market_data.rs` + `app/storage.rs`.
  - Pure day-by-day time-series replay, Time-Weighted Return (TWR), Money-Weighted Return (XIRR), and Max Drawdown in `src/engine/performance.rs`.
  - Exposed via `GET /api/portfolios/{id}/performance` and `tome performance`, and rendered as an interactive Equity Curve (`Value` / `TWR %`) and interactive Allocation Donut (`Asset` / `Ccy` / `Type`) in `OverviewView.svelte`.
- **Phase 6 — Investment & Biotech Research Hub:**
  - Persist per-asset markdown theses/notes, SEC EDGAR filings (10-K, 10-Q, 8-K), and biotech clinical pipeline / PDUFA / readout catalyst records in new SQLite tables keyed by `asset_id REFERENCES assets(id)`.
  - Wire those endpoints directly into the existing bottom Research Dock tabs (`Research & Notes`, `SEC Filings`, `Catalysts`) in `TickerView.svelte` and add a cross-portfolio catalyst calendar view.
