# Tome

Personal investment platform in Rust. Stateless/pure portfolio engine: only
`Portfolio`, `Asset`, and `Transaction` are persisted — positions and snapshots
are always regenerated from history, never stored.

## Docs

- [`docs/architecture.md`](docs/architecture.md) — system philosophy, layer boundaries, data flows, and schema diagrams
- [`docs/roadmap.md`](docs/roadmap.md) — product milestones, status, and scope
- [`docs/domain.md`](docs/domain.md) — domain model and invariants
- [`docs/crate_structure.md`](docs/crate_structure.md) — module layout

## Commands

```bash
cargo test                # run unit + integration tests (in-memory SQLite, mocked market data)
cargo test -- --ignored   # also run live Yahoo Finance network tests
cargo clippy --all-targets
```

## Conventions

- Monetary values use `rust_decimal::Decimal` — never `f64`.
- IDs (`AssetId`, `PortfolioId`, `TransactionId`) are UUIDv7 newtypes over `Uuid`.
- Default portfolio base currency is `USD` (`Currency::Usd`).
- Domain and engine logic stay pure — no I/O or side effects in `domain/` or `engine/`.
- Dependencies point inward: `app/` → `engine/` → `domain/`.
- No tautological tests (set a value, immediately assert it back).
- Comments only where the *why* isn't obvious from the code.
- Prefer the simplest implementation that works; don't overcomplicate.
- Make clean, logical commits as each milestone or self-contained step is completed and verified.
- Commit messages: keep the body short (summarize, don't narrate).
