# Sextant

A self-hosted personal investment platform built in Rust.

**Core idea:** transaction history plus market data in, a reproducible portfolio snapshot out.

## Goals

- Build a robust, multi-currency portfolio engine (average cost, dividends, splits, fees, FX).
- Provide a fast CLI and a self-hosted, mobile-friendly web app (PWA) from a single binary.
- Leave clean room for future investment research aggregation (watchlists, filings, catalysts).

## Quick Start (CLI)

```bash
# Search Yahoo Finance tickers
cargo run -- asset search "vanguard all world"

# Record buys (auto-registers asset metadata from Yahoo Finance on first use)
cargo run -- buy AAPL 10 185.50 --fee 1.00
cargo run -- buy VWCE.DE 25 120.00 --fx-rate 1.09

# Record dividends, splits, and sells
cargo run -- dividend AAPL 24.00 --tax 3.60
cargo run -- split AAPL 4 --date 2020-08-31
cargo run -- sell AAPL 5 210.00

# View holdings (offline) or live multi-currency valuation snapshot
cargo run -- holdings
cargo run -- snapshot
cargo run -- snapshot --offline
cargo run -- snapshot --json

# Start the self-hosted HTTP JSON API server (default http://127.0.0.1:3000)
cargo run -- serve --port 3000
```

Use `--db <PATH>` (or `SEXTANT_DB`) to pick the SQLite database file and `-p / --portfolio <NAME>` (or `SEXTANT_PORTFOLIO`) to target a specific portfolio (`Default` in `USD` is created automatically).

## Architecture

The engine is stateless and pure: only portfolios, assets, and transactions are persisted in SQLite. Positions and snapshots are always regenerated on demand from history alone.

```bash
cargo test                # unit + integration tests (in-memory SQLite, mocked market data)
cargo test -- --ignored   # also exercises live Yahoo Finance fetching
```

See [`docs/roadmap.md`](docs/roadmap.md) for current progress and upcoming milestones,
[`docs/domain.md`](docs/domain.md) for the domain model, and
[`docs/crate_structure.md`](docs/crate_structure.md) for module layout.
