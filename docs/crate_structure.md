# Crate structure

Dependencies point inward: `app/` → `engine/` → `domain/`.

```
sextant/
├── Cargo.toml
├── tests/
│   └── portfolio_lifecycle.rs  # integration tests — public API only, via lib.rs
└── src/
    ├── main.rs                 # binary entrypoint (CLI via clap; `serve` in Phase 4)
    ├── lib.rs                  # module tree + flat re-exports of the public API
    │
    ├── domain.rs
    ├── domain/
    │   ├── asset.rs            # Asset, Ticker, Currency, AssetType
    │   ├── transaction.rs      # Transaction, TransactionType
    │   ├── position.rs         # Position, PositionValuation
    │   ├── snapshot.rs         # PortfolioSnapshot
    │   ├── errors.rs           # TransactionError, AssetError, DomainError
    │   └── portfolio.rs        # Portfolio (id, name, base_currency)
    │
    ├── engine.rs
    ├── engine/
    │   ├── portfolio_engine.rs # build_holdings, generate_snapshot
    │   └── errors.rs           # EngineError
    │
    ├── market_data.rs          # MarketData, MarketDataProvider port, MockProvider
    │
    ├── app.rs
    ├── app/
    │   ├── cli.rs              # clap CLI parser, command handlers, table formatters
    │   ├── server.rs           # axum REST API router & HTTP server (`sextant serve`)
    │   ├── storage.rs          # SQLite Store (migrations, portfolios, assets, transactions, price_cache)
    │   └── market_data.rs      # Async YahooFinanceProvider + CachedMarketData
    │
    ├── ids.rs                  # UUIDv7 newtypes: AssetId, PortfolioId, TransactionId
    └── errors.rs               # top-level Error composing Domain/Engine/MarketData/Storage
```

## Notes

- **`lib.rs` is the crate root; `main.rs` is a thin consumer of it.** Everything worth testing lives in the library.
- **No feature flags for core capabilities.** SQLite and Yahoo Finance are always compiled in; tests use `Store::open_in_memory()` and `MockProvider` to run fast and offline.
- **`domain/` never imports from `engine/`, and neither imports from `app/`.**
