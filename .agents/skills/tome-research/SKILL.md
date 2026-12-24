---
name: tome-research
description: >-
  Concise CLI reference and token-efficient agent workflow for Tome investment
  research (discovery radar, multi-ticker quick-screen, single-call brief,
  trimmed SEC 8-K/Exhibit filings, 13F specialist funds, alerts, catalysts, and
  watchlists). Activate before running `tome` CLI research commands so you skip
  `--help` discovery turns and avoid multi-turn / 40k-token dumps.
---

# Tome Research CLI Cheatsheet

Prefer the `tome` CLI directly over HTTP `curl` workarounds. Always pass global `--compact` (and `--summary`, `--limit`, or `--fields` in `--json` mode) to keep responses tight and single-line.

## Canonical Agentic Funnel

1. **Discover** candidates (13F clusters, 13D/13G, trial inflections, dislocations):
   `tome --compact research discover --feed all --limit 15 --summary --json`
2. **Batch screen** a shortlist in one call (auto-registers, full sync, optionally stages into Watchlist):
   `tome --compact research quick-screen VKTX ALMS GPCR --watchlist --summary --json`
3. **Deep-dive one ticker** in a single call (market, runway, 7-rule scorecard, top catalysts, 13F, forensics, alerts, latest filing):
   `tome --compact research brief VKTX --limit 5` (add `--sync` to refresh first; add `--json --fields ticker,market,runway,scorecard,top_catalysts`)
4. **Read SEC 8-K / Exhibit 99.1 filings** without cover-page & Safe Harbor boilerplate:
   - List cached docs: `tome --compact research filings VKTX --limit 10`
   - High-signal lines only: `tome --compact research filings VKTX --latest --highlights --max-chars 2500`
   - Clean body text (no cover/Safe Harbor/signatures): `tome --compact research filings VKTX --accession <ACC> --body-only --max-chars 4000`
   - Metadata + signals JSON without full text: `tome --compact research filings VKTX --json --summary`
5. **Manage watchlists** directly:
   - `tome --compact watchlist list` (`--all-lists` for all watchlists)
   - `tome --compact watchlist add VKTX ALMS --watchlist "Q4 Catalysts" --create`
   - `tome --compact watchlist remove ALMS`

## Global Flags

- Global: `--db`, `--portfolio`, `--compact`, `--fields`
  - `--compact`: single-line minified JSON (with `--json`) or tight TSV / key-value text (without `--json`).
  - `--fields <k1,k2,...>`: projects top-level JSON keys (or item keys on arrays and list envelopes like `candidates`/`alerts`).

## Command Reference (verified against `Cli::command()`)

### Research (`tome research ...`)

- `tome research brief <TICKER>` — flags: `--exchange`, `--sync`, `--limit`, `--summary`, `--json`
- `tome research quick-screen <TICKERS...>` — flags: `--exchange`, `--watchlist`, `--offline`, `--summary`, `--json`
- `tome research discover` — flags: `--feed`, `--window`, `--public-only`, `--sync`, `--include-hidden`, `--limit`, `--summary`, `--json`
- `tome research sync <TICKER>` — flags: `--exchange`, `--cik`, `--market-only`, `--filings-only`, `--runway-only`, `--trials-only`, `--prs-only`, `--json`
- `tome research filings <TICKER>` — flags: `--exchange`, `--accession`, `--doc-role`, `--latest`, `--search`, `--signals`, `--body-only`, `--highlights`, `--summary`, `--max-chars`, `--limit`, `--json`
- `tome research scorecard <TICKER>` — flags: `--exchange`, `--summary`, `--json`
- `tome research runway <TICKER>` — flags: `--exchange`, `--summary`, `--json`
- `tome research risk <TICKER>` — flags: `--exchange`, `--summary`, `--json`
- `tome research forensics <TICKER>` — flags: `--exchange`, `--summary`, `--json`
- `tome research export <TICKER>` — flags: `--exchange`, `--md`, `--json`, `--output`
- `tome research moa-exposure` — flags: `--portfolio`, `--json`
- `tome research targets-radar` — flags: `--ta`, `--json`
- `tome research cross-exam <EARLY_NCT> <PIVOTAL_NCT>` — flags: `--json`
- `tome research safety <NCT_ID>` — flags: `--json`
- `tome research conviction <TICKER>` — flags: `--exchange`, `--json`
- `tome research calibration` — flags: `--json`
- `tome research pk-pd <TICKER>` — flags: `--exchange`, `--json`

### Watchlist (`tome watchlist ...`)

- `tome watchlist list` — flags: `--watchlist`, `--all-lists`, `--limit`, `--json`
- `tome watchlist add <TICKERS...>` — flags: `--watchlist`, `--exchange`, `--no-lookup`, `--create`, `--json`
- `tome watchlist remove <TICKERS...>` — flags: `--watchlist`, `--exchange`, `--json`

### Catalysts (`tome catalysts`)

- `tome catalysts` — flags: `--held`, `--market`, `--stage`, `--specialist-only`, `--min-funds`, `--fund`, `--public-only`, `--search`, `--sync`, `--days`, `--all`, `--limit`, `--summary`, `--json`

### Funds (`tome funds ...`)

- `tome funds list` — flags: `--limit`, `--json`
- `tome funds add` — flags: `--cik`, `--name`, `--short-name`, `--category`
- `tome funds sync` — flags: `--fund`, `--quarters`, `--json`
- `tome funds consensus` — flags: `--limit`, `--all-legs`, `--summary`, `--json`

### Alerts (`tome alerts ...`)

- `tome alerts list` — flags: `--unread`, `--ticker`, `--limit`, `--summary`, `--json`
- `tome alerts check` — flags: `--notify`, `--sync`, `--limit`, `--summary`, `--json`
- `tome alerts digest` — flags: `--days`, `--notify`, `--limit`, `--summary`, `--json`
