# Crate structure

Dependencies point inward: `app/` → `engine/` → `domain/`.

```
tome/
├── Cargo.toml
├── Dockerfile                  # multi-stage build (Node 22 -> Rust single binary -> slim runtime)
├── web/                        # Svelte 5 + TypeScript + Vite + lightweight-charts PWA (embedded via rust-embed)
│   ├── src/
│   │   ├── App.svelte          # root workbench coordinator (cached-first loading, polling, tabs)
│   │   ├── styles.css          # dark/light architectural CSS tokens
│   │   ├── lib/                # typed API client, formatters, EMA/SMA indicators, pane resizing
│   │   └── components/         # TopBar, WatchlistRail, TabBar, OverviewView, EquityCurveChart, AllocationChart, TickerView, modals
│   └── public/                 # PWA manifest.json + SVG icon
├── tests/
│   └── portfolio_lifecycle.rs  # integration tests — public API only, via lib.rs
└── src/
    ├── main.rs                 # binary entrypoint (CLI via clap + `serve`)
    ├── lib.rs                  # module tree + flat re-exports of the public API
    │
    ├── domain.rs
    ├── domain/
    │   ├── asset.rs            # Asset, Ticker, Currency, AssetType
    │   ├── performance.rs      # PerformanceRange, PerformancePoint, PortfolioPerformance
    │   ├── transaction.rs      # Transaction, TransactionType
    │   ├── position.rs         # Position, PositionValuation
    │   ├── snapshot.rs         # PortfolioSnapshot
    │   ├── errors.rs           # TransactionError, AssetError, DomainError
    │   └── portfolio.rs        # Portfolio (id, name, base_currency)
    │
    ├── engine.rs
    ├── engine/
    │   ├── performance.rs      # compute_performance, compute_xirr (daily equity curve, TWR, XIRR, max drawdown)
    │   ├── portfolio_engine.rs # build_holdings, generate_snapshot
    │   └── errors.rs           # EngineError
    │
    ├── market_data.rs          # MarketData, QuoteSummary, Candle, ChartRange, AssetFundamentals, HistoricalFxRates, MarketDataProvider, MockProvider
    │
    ├── app.rs
    ├── app/
    │   ├── cli.rs              # CLI dispatcher, CliError, shared resolvers (`tome`)
    │   ├── cli/
    │   │   ├── args.rs         # clap Cli/Command argument definitions
    │   │   ├── manage.rs       # portfolio, asset, and tx subcommand handlers
    │   │   ├── reports.rs      # holdings, snapshot, and performance handlers
    │   │   ├── format.rs       # terminal table and number formatters
    │   │   └── tests.rs        # CLI integration tests
    │   ├── server.rs           # Axum router, AppState, ApiError, rust-embed static UI (`tome serve`)
    │   ├── server/
    │   │   ├── portfolios.rs   # /api/portfolios CRUD handlers
    │   │   ├── assets.rs       # /api/assets CRUD, search, lookup handlers
    │   │   ├── transactions.rs # /api/portfolios/{id}/transactions handlers
    │   │   ├── snapshot.rs     # /holdings and /snapshot handlers
    │   │   ├── performance.rs  # /performance handler (daily cache + TWR/XIRR)
    │   │   ├── market.rs       # /assets/{id}/quote, /history, /fundamentals handlers
    │   │   ├── watchlist.rs    # /api/watchlist handlers
    │   │   └── tests.rs        # HTTP router tests
    │   ├── storage.rs          # Store handle, StorageError, cache DTOs
    │   ├── storage/
    │   │   ├── migrations.rs   # PRAGMA user_version schema migrations (v1-v5)
    │   │   ├── portfolio.rs    # portfolios, assets, and transactions persistence
    │   │   ├── cache.rs        # price/quote/candle/fundamentals/daily caches and watchlist
    │   │   └── tests.rs        # SQLite storage tests
    │   └── market_data.rs      # Async YahooFinanceProvider + CachedMarketData
    │
    ├── ids.rs                  # UUIDv7 newtypes: AssetId, PortfolioId, TransactionId
    └── errors.rs               # top-level Error composing Domain/Engine/MarketData/Storage
```

## Notes

- **`lib.rs` is the crate root; `main.rs` is a thin consumer of it.** Everything worth testing lives in the library.
- **No feature flags for core capabilities.** SQLite and Yahoo Finance are always compiled in; tests use `Store::open_in_memory()` and `MockProvider` to run fast and offline.
- **`domain/` never imports from `engine/`, and neither imports from `app/`.**
