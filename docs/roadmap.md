# Sextant — Product Roadmap

Product-driven milestones for building Sextant into a self-hosted personal investment platform. Default reporting currency is `USD`, with multi-currency support (EUR, USD, GBP, CHF, JPY).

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
- [x] Compose `StorageError` into top-level `sextant::Error`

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

- [x] `sextant portfolio list` / `create`
- [x] `sextant buy` / `sell` / `dividend` / `split` / `tx list` / `tx delete`
- [x] `sextant asset search` / `add` / `list` (auto-populates metadata from Yahoo on first use)
- [x] `sextant holdings` / `snapshot` (live quotes + FX conversion by default, `--offline` cache fallback, `--json`)
- [ ] *(Deferred)* `sextant import <file.csv>` for bulk loading broker trade history (can be added later as a standalone subcommand)

---

## Phase 4 — Self-Hosted Web App (API + Mobile-Friendly PWA) (Done)

Single self-hosted binary (`sextant serve`) serving a Rust JSON API (`axum`) and an embedded Svelte 5 + TradingView `lightweight-charts` workbench (`rust-embed`).

- [x] `axum` REST API over `Store`, engine, cached live intraday quotes, OHLCV history, and persisted watchlist (`sextant serve`)
- [x] Responsive, mobile-friendly PWA workbench (collapsible Watchlist Rail, multi-ticker TA tabs with candlesticks/EMA/SMA/volume/`Avg Cost`/trade markers, portfolio overview, holdings & allocation, transaction entry/history, dark & light modes)
- [x] Self-hosted packaging (single embedded binary, multi-stage `Dockerfile`, SQLite backup guidance)

---

## Phase 5 — Historical Performance & Charting

- [ ] Fetch and cache daily historical prices & FX rates
- [ ] Compute historical portfolio value series, TWR, and XIRR
- [ ] Interactive equity curve and allocation charts in the web UI

---

## Phase 6 — Investment Research Hub (Future)

Separate module(s) keyed by `AssetId`, built after the portfolio tracker is solid.

- [ ] Watchlists and per-asset personal notes / thesis
- [ ] Filing aggregation (SEC EDGAR, etc.)
- [ ] Biotech pipelines, catalyst calendars, and alerts
