# <img src="web/public/icon.svg" alt="Tome logo" width="28" height="28" align="absmiddle" /> Tome

A self-hosted personal investment & biotech research workbench built in Rust + Svelte 5.

**Core idea:** transaction history plus market data in, a reproducible portfolio snapshot out.

## Features

- **Multi-currency portfolio engine:** exact `rust_decimal` accounting (average cost, buy/sell fees, dividends with withholding tax, splits, historical & spot FX across USD, EUR, GBP, CHF, JPY).
- **Single-binary self-hosted web workbench (`tome serve`):**
  - Interactive **Portfolio Equity Curve** (`1M`–`ALL`, Value vs. Cost Basis & `TWR %` modes, XIRR, Max Drawdown) and **Allocation Donut** (grouped by Asset, Currency, or Type)
  - Persistent collapsible & resizable **Watchlist Rail** with live intraday `%` updates
  - Multi-ticker **workspace tabs** for keeping several charts open simultaneously
  - Interactive **TradingView `lightweight-charts`** candlestick/line charts (1D–ALL, EMA 20, SMA 50, volume, `Avg Cost` line, Buy/Sell execution markers)
  - Cached **Key Metrics & Valuation Fundamentals** (Market Cap, P/E, Forward P/E, EPS, Div Yield, Beta, P/B, P/S, margins, growth, 52W range) + per-ticker research dock
  - Dark & light modes, multi-portfolio switcher, live Yahoo Finance ticker search (`Ctrl+K` / `⌘K`), and PWA support
- **Fast CLI** over the same SQLite database (`tome buy/sell/dividend/split/holdings/snapshot/performance`).

## Quick Start

### Web Workbench (Single Binary)

```bash
# 1. Build the embedded Svelte 5 + Vite frontend once
cd web && npm ci && npm run build && cd ..

# 2. Run the self-hosted web app + JSON API (default http://127.0.0.1:3000)
cargo run -- serve --port 3000
```

For live frontend hot-reload during development, run `cargo run -- serve --port 8080` in one terminal and `cd web && npm run dev` (`http://localhost:5173`) in another.

### Docker (Self-Hosting)

```bash
docker build -t tome .
docker run -d --name tome -p 8080:8080 -v tome-data:/data tome
```

Back up your entire portfolio history by copying the single SQLite file (`tome.db` / `/data/tome.db`) — e.g. `sqlite3 /data/tome.db ".backup '/backups/tome.db'"`.

### CLI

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

# View holdings (offline) or live multi-currency valuation snapshot & performance
cargo run -- holdings
cargo run -- snapshot
cargo run -- snapshot --offline
cargo run -- snapshot --json
cargo run -- performance --range 1y
```

Use `--db <PATH>` (or `TOME_DB`) to pick the SQLite database file and `-p / --portfolio <NAME>` (or `TOME_PORTFOLIO`) to target a specific portfolio (`Default` in `USD` is created automatically).

## Architecture & Testing

The engine is stateless and pure: only portfolios, assets, watchlists, and transactions are persisted in SQLite. Positions and snapshots are always regenerated on demand from history alone.

```bash
cargo test                # Rust unit + integration tests (in-memory SQLite, mocked market data)
cargo test -- --ignored   # also exercises live Yahoo Finance fetching
cd web && npm run check   # Svelte 5 + TypeScript typecheck
```

See [`docs/architecture.md`](docs/architecture.md) for overall philosophy and system diagrams,
[`docs/roadmap.md`](docs/roadmap.md) for current progress and upcoming milestones,
[`docs/domain.md`](docs/domain.md) for the domain model, and
[`docs/crate_structure.md`](docs/crate_structure.md) for module layout.
