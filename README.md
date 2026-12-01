# Sextant

A self-hosted personal investment platform built in Rust.

**Core idea:** transaction history plus market data in, a reproducible portfolio snapshot out.

## Goals

- Build a robust, multi-currency portfolio engine (average cost, dividends, splits, fees, FX).
- Provide a fast CLI and a self-hosted, mobile-friendly web app (PWA) from a single binary.
- Leave clean room for future investment research aggregation (watchlists, filings, catalysts).

## Architecture

The engine is stateless and pure: only portfolios, assets, and transactions are persisted in SQLite. Positions and snapshots are always regenerated on demand from history alone.

```bash
cargo test                # unit + integration tests (in-memory SQLite, mocked market data)
cargo test -- --ignored   # also exercises live Yahoo Finance fetching
```

See [`docs/roadmap.md`](docs/roadmap.md) for current progress and upcoming milestones,
[`docs/domain.md`](docs/domain.md) for the domain model, and
[`docs/crate_structure.md`](docs/crate_structure.md) for module layout.
