# Getting Started with Tome

This guide walks through installing Tome, configuring the required external data settings, setting up your first portfolio, and populating biotech research for your holdings and watchlist.

---

## 1. Prerequisites & First Launch

Tome compiles into a single self-hosted binary (`tome`) with the Svelte 5 web UI embedded inside it.

- **Rust** (stable toolchain via `rustup`)
- **Node.js 20+ & npm** (only needed once to build the embedded frontend bundle)

```bash
# 1. Build the embedded Svelte 5 frontend
npm --prefix web ci && npm --prefix web run build

# 2. Optional: explore with pre-seeded offline sample data (never touches tome.db)
cargo run -- demo

# 3. Launch your real workbench (creates tome.db in the current directory)
cargo run -- serve --port 3000
```

Open **http://127.0.0.1:3000** in your browser.

> **LAN / Docker access:** Pass `--host 0.0.0.0 --port 8080` (or set `TOME_HOST` / `TOME_PORT`), or run the included `Dockerfile`:
> ```bash
> docker build -t tome .
> docker run -d --name tome -p 8080:8080 -v tome-data:/data tome
> ```

---

## 2. Configure Settings (2 Minutes)

Most data providers work out of the box with **zero API keys**:
- **Yahoo Finance** (quotes, intraday/historical charts, FX rates, fundamentals)
- **ClinicalTrials.gov v2** (protocols, rigor scoring, amendment diffs, readouts)
- **Open Targets**, **Europe PMC**, **openFDA**, **ChEMBL**, **PubChem**, **GTEx / HPA**, and **Reactome**

Only **one setting** is required before syncing SEC data:

1. Click the **Settings (gear icon)** in the top-right bar.
2. **SEC EDGAR User-Agent (Required for SEC filings, XBRL runway & 13F funds):**
   - Enter a contact identifier in the format `AppName your@email.com` (e.g. `TomeResearch alice@example.com`). SEC EDGAR blocks requests without a contact User-Agent.
   - Alternatively, set the environment variable `TOME_SEC_USER_AGENT="TomeResearch alice@example.com"`.
3. **OpenFIGI API Key (Optional):**
   - Used to map `13F-HR` CUSIPs to stock tickers. Works without a key at lower rate limits; add a free OpenFIGI key in Settings or via `TOME_OPENFIGI_API_KEY` for faster bulk 13F syncs.
4. **Alerts & Background Poller (Optional):**
   - In Settings, configure your **Held vs. Watchlist** notification rules (`Off`, `In-App`, `Weekly Digest`, `Instant Push`) and add a push channel (`ntfy`, Discord, Telegram, or generic Webhook).
   - Background sync intervals can be adjusted in Settings or overridden via `TOME_POLLER_ENABLED`, `TOME_INTRADAY_INTERVAL_MINUTES`, `TOME_TRIALS_INTERVAL_HOURS`, `TOME_SEC_AUTO_SYNC_ENABLED`, and `TOME_FUNDS_AUTO_SYNC_ENABLED`.

---

## 3. Set Up Your Portfolio

Tome uses a **stateless ledger**: you only record portfolios, assets, and transactions — holdings, cost basis, realized/unrealized P&L, equity curves, and TWR/XIRR are always recomputed deterministically from history.

### Create or Switch Portfolios
A `Default` portfolio in `USD` is created automatically on first run. To add more portfolios (e.g. a dedicated biotech book or a EUR-denominated account):
- **Web UI:** Click the portfolio selector (`Default (USD)`) in the top-left bar, then click **`+`**, enter a name, and pick the base currency (`USD`, `EUR`, `GBP`, `CHF`, or `JPY`).
- **CLI:**
  ```bash
  cargo run -- portfolio create "Biotech" --currency USD
  cargo run -- portfolio list
  ```
  Target a specific portfolio in CLI commands with `-p "Biotech"` (or `TOME_PORTFOLIO="Biotech"`).

### Log Your First Transactions
- **Web UI:** Click **`+ Log trade`** in the top-right bar. Type a ticker (e.g. `VKTX`, `VRTX`, `AAPL`, or `VWCE.DE`), pick the transaction type (`Buy`, `Sell`, `Dividend`, or `Split`), enter quantity, native price, optional fee/tax, and date. Unknown tickers are auto-registered from Yahoo Finance on first use.
- **CLI:**
  ```bash
  # Buy (auto-registers ticker metadata from Yahoo Finance)
  cargo run -- buy VKTX 100 62.50 --date 2025-11-10 --fee 1.00

  # Multi-currency buy (specify historical FX rate to your portfolio base currency)
  cargo run -- buy VWCE.DE 25 120.00 --fx-rate 1.09

  # Dividends, splits, and sells
  cargo run -- dividend AAPL 24.00 --tax 3.60
  cargo run -- split AAPL 4 --date 2020-08-31
  cargo run -- sell VKTX 25 78.00

  # Inspect holdings, live snapshot, and performance
  cargo run -- holdings
  cargo run -- snapshot
  cargo run -- performance --range 1y
  ```

### Track Tickers Without Holding Them (Watchlists)
Use the left **Watchlist** rail (`+` icon) to organize tickers into named watchlists. Watchlisted tickers get full `Chart | Research` workspaces, filings, trials, and catalyst tracking without appearing in your portfolio positions.

---

## 4. Set Up Biotech Research

Click any ticker in your portfolio or watchlist and switch the top-right toggle from **`Chart`** to **`Research`**.

### A. Filings & Cash Runway
1. Open the **`Filings & Runway`** sub-tab.
2. Click **`Sync SEC All`** to resolve the company's CIK, fetch recent SEC filings (`10-K/Q`, `8-K`, `S-3/424B5`, `Form 4/13D/G`), and compute XBRL cash, quarterly burn, runway months, and 1Y/3Y share dilution.
3. If the company completed a financing after its latest 10-Q, click **`Pro-Forma Override`** to enter updated cash/burn figures without losing XBRL history.
4. *(Optional)* Click **`Sync PRs`** or **`+ Company IR RSS`** to pull press releases, or add cap-table cornering data in the **Cap-Table Cornering Forensics** section.

### B. Drug Pipeline, Clinical Trials & Evidence Drawer
1. Open the **`Pipeline & Trials`** sub-tab.
2. Click **`+ Add Program`** to register a drug candidate (name, stage, modality, indication, MoA, peak sales, PoS, ownership %).
3. Click **`+ Target`** on the program card to link its biological target(s) by HGNC symbol (e.g. `GLP1R`, `FCGRT`, `KRAS`).
4. Click **`Discover on ClinicalTrials.gov`** (or paste an `NCT` ID in `Quick Track NCT`) to attach clinical trials, score protocol rigor (0–100), and track protocol amendments and readouts.
5. Click **`Evidence`** on any program to open the **Program Evidence Drawer** across its 4 diligence lenses:
   - **Evidence & PoS** — Evidence-anchored PoS calibration waterfall, conviction tree, and openFDA class/SoC boxed warnings.
   - **Biology & PK/PD** — Unbound free-drug PK/PD window simulator, 5-pillar Translational Matrix, Biomarker Surrogacy chain, and Modality-to-Target Fit.
   - **Commercial & IP** — Decimal rNPV model, patent/LOE cliff, and FDA regulatory clock.
   - **Alpha Signals** — Silent Conviction & Buildout tracker and Big Pharma Shelf Provenance.

### C. Research Hub (Cross-Portfolio Views)
Open **`Research Hub`** in the top navigation bar to work across all tracked tickers at once:
- **Biotech Matrix** — side-by-side cash runway, EV, pipeline value, and upcoming catalysts.
- **Targets & Pathways** — Open Targets human genetics, safety liabilities, literature, MoA Radar, Head-to-Head Competitive Matrix, and Shockwave Scanner.
- **Catalyst Calendar** — upcoming exact and fuzzy binary readouts/PDUFA dates.
- **Hedge Funds (13F)** — track specialist biotech funds (`Baker Bros`, `RA Capital`, `Perceptive`, `OrbiMed`, etc.) and view Smart Money Consensus.
- **Alerts & Theses** — review triggered catalyst/amendment/price/runway alerts and all saved investment theses.

---

## 5. Backups & Environment Reference

All state lives in a single SQLite file (`tome.db` by default). Back it up safely while running using SQLite's online backup command:

```bash
sqlite3 tome.db ".backup 'tome-backup-$(date +%F).db'"
```

Schema migrations run automatically whenever you start a newer version of `tome`.

### Common Environment Variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `TOME_DB` | `tome.db` | Path to SQLite database file (`--db`) |
| `TOME_PORTFOLIO` | `Default` | Default CLI portfolio name (`-p`) |
| `TOME_HOST` | `127.0.0.1` | Bind address for `serve` / `demo` (`--host`) |
| `TOME_PORT` | `3000` | Listen port for `serve` / `demo` (`--port`) |
| `TOME_SEC_USER_AGENT` | *(unset)* | SEC EDGAR contact User-Agent (overrides Settings) |
| `TOME_OPENFIGI_API_KEY` | *(unset)* | Optional OpenFIGI API key for 13F CUSIP mapping |
| `TOME_POLLER_ENABLED` | `true` | Enable/disable background alert & sync poller |
