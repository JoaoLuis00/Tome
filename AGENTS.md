# Tome — Agent Guide

Personal investment platform in Rust + embedded Svelte 5 PWA (`build.rs`).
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
  - Iterate with targeted tests: `cargo test -q <filter>` (e.g. `cargo test -q performance`).
  - Full milestone check (chain in one call, `WaitMsBeforeAsync: 10000`): `cargo fmt && cargo clippy -q --all-targets -- -D warnings && cargo test -q`.
  - Live Yahoo tests: `cargo test -q -- --ignored` (requires `BypassSandbox: true`).
- **Frontend (`web/`)**:
  - Check & build: `bash -lc 'npm --prefix web run check && npm --prefix web run build'` — requires `BypassSandbox: true` (Node/npm live in a user-level version manager outside the sandbox PATH; do not waste a failed sandbox attempt first). `build.rs` watches `web/dist/` automatically — no `touch` step needed.
- **Commands requiring `BypassSandbox: true`**: `npm`/`npx`/`node` (Playwright), `git` write ops (`checkout -b`, `add`, `commit`, `push`, `fetch`), `gh`, `cargo fetch`, and live `--ignored` tests. Pass `BypassSandbox: true` directly for these instead of retrying after a sandbox failure.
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

- **Use the generated index + `rg`/`ast-grep` first**: query `.agents/index/{symbols.tsv,routes.tsv,tables.tsv,slices.md}` with `rg` before scanning `src/` or `web/src/` (kept fresh automatically via `.agents/hooks.json` and `.githooks/`; manual refresh: `python3 scripts/gen_index.py`). Prefer `rg -n` over `grep -rn` (respects `.ignore`), and use `ast-grep` (not `sg`, which is `/usr/bin/sg`) for structural Rust/TS queries or bulk refactors.
- **Never front-load the repo**: read files just-in-time for the current step, not every layer upfront.
- **Avoid whole-file reads on large files** (`styles.css` ~2.2k lines, `research.css` ~2.0k, `archival.css` ~1.9k, `researchTypes.ts` ~1.9k, `TickerView.svelte` ~1.8k, `server/tests.rs` ~4.9k, etc.). Run `rg -n` (or `grep -n` scoped to `src/ web/src/ docs/ tests/`), then `read_file` with narrow `StartLine`/`EndLine` windows.
- **Subagents must be `flash`-only and bounded**: always pass `Model: "flash"` for `research`, codebase survey, and PR-review subagents — never `Model: "inherit"` unless the user explicitly asks. Launch at most 1–2 subagents at a time, and instruct them to `grep -n` / `git diff --stat` first and read narrow line slices (never whole-file sweeps).
- **Scoped PR reviews (no `output.txt` dumps)**: start reviews with `git diff --stat origin/main...HEAD` and inspect per-directory/file diffs (`git diff origin/main...HEAD -- <path>`). Never dump an unbounded diff and read all of `.system_generated/steps/*/output.txt` into context.
- **Batch tool calls & ceremony**: run independent reads, greps, and edits in parallel; combine git/PR commands (`git checkout -b ... && git add ... && git commit ...`, then `git push && gh pr create`); use `WaitMsBeforeAsync: 10000` on builds/tests to avoid empty async wait turns.
- **Screenshots on demand**: use `node web/scripts/capture-ui.mjs` (see `tome-dev` skill) instead of writing throwaway Playwright scripts. Only capture screenshots when visual layout verification is needed or requested.
- **Keep plans concise**: list target files, types/contracts, and invariants — don't write multi-thousand-token essays or duplicate implementation code in plans. Avoid re-entering plan mode mid-implementation (switching modes/models invalidates prompt cache).
- **Never decompile minified bundles**: inspect `web/src/` directly (or run `vite build --minify false` if needed); never slice `web/dist/assets/*.js` across turns.
- **Keep context bounded (<120k)**: recommend `/compact` or a fresh conversation around 100k–120k tokens (never carry sessions past 200k) and at phase boundaries (implement → PR review → docs/screenshots).
- **Keep new code modular**: avoid growing `server.rs`, `cli.rs`, `storage.rs`, or `styles.css` further — split new endpoints, commands, or styles into focused submodules/files when practical.
