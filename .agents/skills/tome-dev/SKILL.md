---
name: tome-dev
description: >-
  Project-specific API cheatsheet and file landmarks for Tome (yahoo_finance_api
  4.2.0 usage, lightweight-charts v5 usage, rust-embed frontend rebuild flow, and
  grep landmarks for large files). Activate when modifying market data fetching,
  Svelte charts, Axum routes, SQLite migrations, or CLI subcommands so you do not
  re-scan crate sources or whole 2,000-line files.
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

1. Frontend check + build (if `npm` isn't in the sandbox PATH, run in a single bypassed login-shell call):
   ```bash
   npm --prefix web run check && npm --prefix web run build
   ```
2. Refresh `rust-embed` + verify Rust (sandboxed):
   ```bash
   touch src/app/server.rs && cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
   ```

## Module Layout & Large-File Grep Landmarks

- `src/app/server.rs` + `src/app/server/`:
  - Routes & `WebAssets` embed: `src/app/server.rs` (`grep -n "\.route(" src/app/server.rs`)
  - Resource handlers: `portfolios.rs`, `assets.rs`, `transactions.rs`, `snapshot.rs`, `performance.rs`, `market.rs`, `watchlist.rs`, `tests.rs`
- `src/app/cli.rs` + `src/app/cli/`:
  - Dispatch & resolvers: `src/app/cli.rs`
  - Submodules: `args.rs`, `manage.rs`, `reports.rs`, `format.rs`, `tests.rs`
- `src/app/storage.rs` + `src/app/storage/`:
  - `Store` & error/cache types: `src/app/storage.rs`
  - Submodules: `migrations.rs` (v1–v5), `portfolio.rs`, `cache.rs`, `tests.rs`
- `web/src/styles.css` (~1,770 lines):
  - Section headers: `grep -n "^/\*" web/src/styles.css`
- `web/src/components/TickerView.svelte` (~1,015 lines):
  - Script vs template vs style split: `grep -n "^<script\|^</script>\|^<style" web/src/components/TickerView.svelte`
