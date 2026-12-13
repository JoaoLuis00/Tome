# <img src="web/public/icon.svg" alt="Tome logo" width="28" height="28" align="absmiddle" /> Tome

A self-hosted personal investment & biotech research workbench built in Rust + Svelte 5.

**Core idea:** transaction history plus market & scientific data in, reproducible portfolio valuations and evidence-anchored research out.

![Tome workbench presentation](docs/assets/tome-demo.gif)

## Features

- **Multi-currency portfolio engine:** exact `rust_decimal` accounting (average cost, buy/sell fees, dividends with withholding tax, splits, historical & spot FX across USD, EUR, GBP, CHF, JPY) with interactive **Equity Curve** (`1M`–`ALL`, Value vs. Cost Basis & `TWR %`, XIRR, Max Drawdown) and **Allocation Donut** (Asset / Currency / Type).
- **Single-binary self-hosted workbench (`tome serve`):**
  - Multi-watchlist collapsible & resizable **Watchlist Rail** with live intraday `%` updates
  - Dual-mode **Ticker Workspace** (`Chart | Research`): TradingView `lightweight-charts` v5 (1D–ALL, EMA 20, SMA 50, volume, `Avg Cost`, Buy/Sell & Catalyst markers), cached Valuation Fundamentals, Living Thesis (Markdown), Research Journal, and Analyst Ratings
  - **Biotech Research Hub:**
    - **SEC EDGAR & Cash Runway:** filterable filings (`10-K/Q`, `8-K`, `S-3/424B5`, `Form 4/13D/G`), XBRL cash/burn/runway/1Y dilution with pro-forma overrides, and cross-portfolio **Biotech Matrix**
    - **Pipeline, ClinicalTrials.gov v2 & Catalysts:** curated drug programs, rNPV-lite vs. EV, Trial Design Rigor Scorecard (0–100), protocol-amendment drift tracking, Competitive Landscape & Trial Graveyard, and exact/fuzzy Catalyst Calendar
    - **Target Biology & Preclinical Literature:** `BiologicalTarget` graph via **Open Targets** (human genetics, tractability, organ safety), PubMed/PMC/bioRxiv feed via **Europe PMC** with 7-criterion preclinical rigor checklists, **Target Hub**, and cross-ticker Class Read-Through alerts
    - **Statistical Readout Auditor, Translational Matrix, openFDA & Evidence-Anchored PoS:** CT.gov `resultsSection` & PR/poster readout auditing (two-proportion Z, Welch Student-t, Schoenfeld log-rank power/MDE, dropout imbalance, PR spin linting), 5-pillar Translational Fidelity Matrix, **openFDA** class boxed-warning & SoC lookup, and 6-stream Evidence-Anchored PoS calibration wired into rNPV & Markdown/JSON Dossier export
    - **Specialist Hedge Funds (13F):** quarterly SEC `13F-HR` holdings & QoQ variance (`NEW / ADDED / TRIMMED / EXITED`), OpenFIGI CUSIP→Ticker mapping, Smart Money Consensus, and per-ticker fund ownership
    - **Alerts & Push Delivery:** wire-filtered PR / IR RSS alerts, intraday price spikes, Held vs. Watchlist policy matrix (`Off | In-App | Weekly Digest | Instant Push`), dual-cadence background poller, and push channels (`ntfy`, Discord, Telegram, Webhook)
  - Dark & light modes, multi-portfolio switcher, `Ctrl+K` / `⌘K` Command Palette, and PWA support
- **Fast CLI** over the same SQLite database (`tome buy/sell/dividend/split/holdings/snapshot/performance/research/funds/alerts`).

## Quick Start

### Try It Immediately (Demo Mode)

Launch an isolated sandbox pre-populated with the portfolio, biotech pipeline, clinical readout, translational matrix, openFDA SoC label, and upcoming catalysts shown in the GIF above — **completely in-memory** (never touches `tome.db`, zero network calls):

```bash
# 1. Build the embedded Svelte 5 frontend once (if not already built)
npm --prefix web ci && npm --prefix web run build

# 2. Launch the in-memory demo workbench (default http://127.0.0.1:3000)
cargo run -- demo
# or pick a port / keep edits across restarts in a separate file:
cargo run -- demo --port 8081 --persist /tmp/tome-demo.db
cargo run -- demo --port 8081 --persist /tmp/tome-demo.db --reset
```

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

Back up your entire portfolio and research database by copying the single SQLite file (`tome.db` / `/data/tome.db`) — e.g. `sqlite3 /data/tome.db ".backup '/backups/tome.db'"`.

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

# Biotech research, 13F hedge funds & alerts
cargo run -- research sync MRNA
cargo run -- research runway MRNA
cargo run -- research export MRNA --md -o mrna-dossier.md
cargo run -- funds sync
cargo run -- funds consensus --limit 25
cargo run -- alerts check --sync --notify
cargo run -- alerts digest --notify
```

Use `--db <PATH>` (or `TOME_DB`) to pick the SQLite database file and `-p / --portfolio <NAME>` (or `TOME_PORTFOLIO`) to target a specific portfolio (`Default` in `USD` is created automatically).

## Architecture & Testing

All analytics engines under `src/engine/` are stateless and pure (zero I/O): positions, snapshots, performance series, runway tiers, trial rigor scores, statistical readout audits, translational scores, and calibrated PoS are always recomputed deterministically from persisted history in SQLite (`tome.db`).

```bash
cargo test                         # Rust unit + integration tests (in-memory SQLite, mocked providers)
cargo test -- --ignored            # also exercises live Yahoo / CT.gov / Open Targets / Europe PMC tests
npm --prefix web run check         # Svelte 5 + TypeScript typecheck
npm --prefix web run test:e2e      # Playwright E2E smoke suite against `tome serve --mock-providers`
```

See [`docs/getting_started.md`](docs/getting_started.md) for a step-by-step setup guide (settings, portfolios, trades, and biotech research),
[`docs/architecture.md`](docs/architecture.md) for overall philosophy and system diagrams,
[`docs/roadmap.md`](docs/roadmap.md) for completed milestones,
[`docs/domain.md`](docs/domain.md) for the domain model, and
[`docs/crate_structure.md`](docs/crate_structure.md) for module layout.
