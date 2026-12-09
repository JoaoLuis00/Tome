# Tome — Agent Guide

Personal investment platform in Rust + embedded Svelte 5 PWA (`rust-embed`).
Stateless/pure portfolio engine: only `Portfolio`, `Asset`, and `Transaction`
are persisted — positions, snapshots, and performance series are always
regenerated from history.

## Docs (read on demand, not all upfront)

- `docs/architecture.md` — layer boundaries, data flows, schema diagrams
- `docs/roadmap.md` — product milestones and status
- `docs/domain.md` — domain model and invariants
- `docs/crate_structure.md` — module layout
- `docs/design_system.md` — Archival Desk UI design system, color tokens, typography, and borderless control conventions (read before UI changes)

## Environment & Commands

- **Rust (sandboxed)**:
  - Iterate with targeted tests: `cargo test <filter>` (e.g. `cargo test performance`).
  - Full milestone check: `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test`.
  - Live Yahoo tests: `cargo test -- --ignored` (requires `BypassSandbox: true`).
- **Frontend (`web/`)**:
  - Check & build: `npm --prefix web run check` and `npm --prefix web run build`.
  - If `npm` is missing in the sandbox PATH (e.g. installed via a user-level Node version manager), run it once via `bash -lc 'npm --prefix web run check && npm --prefix web run build'` with `BypassSandbox: true` — don't waste turns probing directories inside the sandbox.
  - After rebuilding `web/dist/`, run `touch src/app/server.rs` before `cargo build`/`cargo test` so `rust-embed` refreshes the embedded bundle.
- **Network / Git**: `cargo fetch`, `git push`, `gh` need `BypassSandbox: true`.
- Never touch `tome.db` in tests (use `Store::open_in_memory()` and `MockProvider`).

## Core Code Conventions

- Monetary values use `rust_decimal::Decimal` — never `f64` (except internal numerical solvers that convert results back to `Decimal`).
- IDs (`AssetId`, `PortfolioId`, `TransactionId`) are UUIDv7 newtypes over `Uuid`.
- Default portfolio base currency is `USD` (`Currency::Usd`).
- Dependencies point inward: `app/` -> `engine/` -> `domain/`; zero I/O in `domain/` or `engine/`.
- Axum `AppState.store` is `Arc<Mutex<Store>>` — never hold the lock across `.await`.
- No tautological tests; comments only when *why* isn't obvious; prefer the simplest working design.
- Clean, logical commits per verified milestone; short summary body (don't narrate).

## Token & Usage Hygiene

- **Never front-load the repo**: read files just-in-time for the current step, not every layer upfront.
- **Avoid whole-file reads on large files** (`styles.css` ~1.8k lines, `TickerView.svelte` ~1.0k, `market_data.rs` ~900, `performance.rs` ~780). Run `grep -n` first, then `read_file` with narrow `StartLine`/`EndLine` windows.
- **Delegate broad surveys**: for multi-file codebase exploration or external crate/package API lookups (`yahoo_finance_api`, `lightweight-charts`), use a `research` subagent with `Model: "flash"` and ask for a compact summary (signatures + `file:line` anchors) instead of dumping raw files into the main context.
- **Batch tool calls**: run independent reads, greps, and edits in parallel rather than serial single-tool turns.
- **Keep plans concise**: list target files, types/contracts, and invariants — don't write multi-thousand-token essays or duplicate implementation code in plans. Avoid re-entering plan mode mid-implementation (switching modes/models invalidates prompt cache).
- **Never decompile minified bundles**: inspect `web/src/` directly (or run `vite build --minify false` if needed); never slice `web/dist/assets/*.js` across turns.
- **Keep context bounded**: between major stages (e.g., backend done -> frontend next, or after a large phase), recommend `/compact` or a fresh conversation rather than carrying 150k+ tokens forward.
- **Keep new code modular**: avoid growing `server.rs`, `cli.rs`, `storage.rs`, or `styles.css` further — split new endpoints, commands, or styles into focused submodules/files when practical.
