---
name: tome-dev
description: >-
  Project-specific API cheatsheet and file landmarks for Tome (yahoo_finance_api
  4.2.0 usage, lightweight-charts v5 usage, build.rs frontend rebuild flow, and
  index/grep landmarks for large files). Activate when modifying market data
  fetching, Svelte charts, Axum routes, SQLite migrations, or CLI subcommands so
  you do not re-scan crate sources or whole 2,000-line files.
---

# Tome Internals & API Cheatsheet

## `yahoo_finance_api` 4.2.0 (verified in `src/app/market_data.rs`)

- Constructor: `YahooConnector::new()` (fallible).
- Quotes & history:
  - `get_latest_quotes(symbol, "1d")` -> `YResponse` -> `last_quote()` / `quotes()`
  - `get_quote_range(symbol, interval, range)` -> `YResponse` (used for intraday/chart bars)
  - `get_quote_history(symbol, start, end)` -> `YResponse` where `start`/`end` are `yahoo_finance_api::time::OffsetDateTime` (re-exported by the crate; convert from `NaiveDate` via `OffsetDateTime::from_unix_timestamp`).
  - `search_ticker(query)` -> ticker metadata search.
- **Split adjustment gotcha**: Yahoo `quote.close` values are split-adjusted to today's share basis, while Tome's ledger stores as-traded quantities with explicit `TransactionType::Split`. Fetch through `today` and revert splits with `response.splits()` via `unsplit_daily_closes` in `src/app/market_data.rs` before storing in `daily_price_cache`.
- Inspect `src/app/market_data.rs` (via `grep -n`) before ever touching `~/.cargo/registry/src/yahoo_finance_api-*`.

## `lightweight-charts` v5 (verified in `web/src/components/`)

- v5 uses `chart.addSeries(CandlestickSeries, opts)`, `chart.addSeries(AreaSeries, opts)`, `chart.addSeries(LineSeries, opts)`, `chart.addSeries(HistogramSeries, opts)` — **not** v4's `addAreaSeries`/`addCandlestickSeries`.
- Series markers use `createSeriesMarkers(series, markers)`.
- `Time` values: `'YYYY-MM-DD'` strings for daily series (`EquityCurveChart.svelte`), UTC unix seconds (`UTCTimestamp`) for intraday OHLCV (`TickerView.svelte`).
- Always wire a `ResizeObserver` on the chart container and clean up `chart.remove()` in `$effect` teardown.

## Full-Stack Build & Verify Flow

1. Frontend check + build (single bypassed login-shell call, `WaitMsBeforeAsync: 10000`):
   ```bash
   bash -lc 'npm --prefix web run check && npm --prefix web run build'
   ```
2. Verify Rust (`build.rs` auto-embeds `web/dist/`, sandboxed, `WaitMsBeforeAsync: 10000`):
   ```bash
   cargo fmt && cargo clippy -q --all-targets -- -D warnings && cargo test -q
   ```

## Demo Sandbox & UI Screenshot Capture

- **Binary & `demo` flags**: `target/debug/tome demo [--host 127.0.0.1] [--port 3000] [--persist <path> [--reset]] [--live-providers]`
  - In-memory SQLite + offline deterministic providers by default (never touches `tome.db`).
  - Seeded demo tickers: `VKTX`, `VRTX`, `ARGX`, `VWCE.DE`.
- **Reusable Playwright capture script** (single command, `BypassSandbox: true`, boots `tome demo` automatically):
  ```bash
  bash -lc 'node web/scripts/capture-ui.mjs --out /tmp/tome-shots \
    --view overview \
    --view ticker:VKTX:chart:catalysts \
    --view ticker:VKTX:research:filings \
    --view ticker:VKTX:research:catalysts'
  ```
  - View specs: `overview`, `ledger`, `hub[:<subtab>]`, `ticker:<SYM>[:chart|research[:<subtab>]]`.
  - Options: `--viewport 1440x900`, `--full-page`, `--port 18085`, `--url http://...`, `--wait 500`.
- **PR screenshots without committing images** (`BypassSandbox: true`):
  1. Upload PNGs to a secret gist: `gh gist create /tmp/tome-shots/*.png` -> raw URLs are `https://gist.githubusercontent.com/<user>/<gist-id>/raw/<filename>`.
  2. Update an existing PR description via REST API (avoids `gh pr edit`'s Projects Classic GraphQL error):
     ```bash
     gh api -X PATCH repos/{owner}/{repo}/pulls/<PR_NUM> -F body=@/tmp/pr_body.md
     ```

## Frontend CSS & Component Ownership Map

Stylesheet import order in `web/src/main.ts` (**later files override earlier ones** — check `archival.css` first for Archival Desk overrides before editing `styles.css` or `research.css`):

1. `web/src/styles/tokens.css` — color/font/spacing CSS variables, light & dark themes, semantic tokens (`--pos`, `--neg`, `--warn`).
2. `web/src/styles.css` (~2.2k lines) — base layout, buttons, tables, modals, `OverviewView`, `TransactionsView`, `TickerView` (`grep -n "^/\*" web/src/styles.css`).
3. `web/src/styles/research.css` (~2.0k lines) — ticker research tabs & hub views (`TickerResearchView`, `BiotechMatrix`, `CatalystCalendar`, `HedgeFundsView`, `AlertsInbox`, `DiscoveryRadar`).
4. `web/src/styles/primitives.css` — shared feature UI primitives.
5. `web/src/styles/trial-intelligence.css`, `target-biology.css`, `clinical-evidence.css`, `moa-alpha.css`, `forensics.css`, `quant-forensics.css`, `translational-modality.css`, `asymmetric-alpha.css` — feature-scoped styles.
6. `web/src/styles/workspace.css` — `TopBar`, `TabBar`, `WatchlistRail`, workspace shell grid.
7. `web/src/styles/archival.css` (~1.9k lines) — Archival Desk theme overrides across workspace, ticker dock, filings/catalysts/pipeline controls, and hub views.
8. `web/src/styles/command-palette.css` — `CommandPalette`.

## Generated Index & Large-File Landmarks

Query `.agents/index/` first with `rg` instead of scanning the codebase (auto-refreshed via `.agents/hooks.json` on session start / source edits and `.githooks/` on commit/merge/checkout/rebase; manual refresh: `python3 scripts/gen_index.py`, <0.5s sandboxed). For structural Rust/TS queries or refactors, use `ast-grep` (not `sg`).

- `.agents/index/symbols.tsv` — `path:line`, kind, symbol name, and signature for Rust `pub`/`pub(crate)` items (excluding test modules), TS exports, and Svelte components/functions.
- `.agents/index/routes.tsv` — all Axum REST routes (`method`, `path`, `handler`, `file:line`) across `src/app/server.rs` and every `src/app/server/*.rs` subrouter.
- `.agents/index/tables.tsv` — all SQLite tables (v1–v23) with line numbers in `src/app/storage/migrations.rs` and column lists.
- `.agents/index/slices.md` — vertical-slice file map by layer plus summaries of grouped modules (`quant_forensics`, `translational_modality`, `asymmetric_alpha`, `causal_synthesis`, etc.).

Quick fallback landmarks for large files:
- `web/src/styles.css`: `grep -n "^/\*" web/src/styles.css`
- `web/src/components/TickerView.svelte` (~1.8k lines): `grep -n "^<script\|^</script>\|^<style" web/src/components/TickerView.svelte`
