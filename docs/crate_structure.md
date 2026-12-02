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
    │   ├── cli.rs              # clap CLI parser, command handlers, table formatters
    │   ├── server.rs           # axum REST API router, rust-embed static UI, HTTP server (`tome serve`)
    │   ├── storage.rs          # SQLite Store (migrations v1-v5, quote/candle/fundamentals/daily caches, watchlist)
    │   └── market_data.rs      # Async YahooFinanceProvider + CachedMarketData
    │
    ├── ids.rs                  # UUIDv7 newtypes: AssetId, PortfolioId, TransactionId
    └── errors.rs               # top-level Error composing Domain/Engine/MarketData/Storage
```

## Notes

- **`lib.rs` is the crate root; `main.rs` is a thin consumer of it.** Everything worth testing lives in the library.
- **No feature flags for core capabilities.** SQLite and Yahoo Finance are always compiled in; tests use `Store::open_in_memory()` and `MockProvider` to run fast and offline.
- **`domain/` never imports from `engine/`, and neither imports from `app/`.**
