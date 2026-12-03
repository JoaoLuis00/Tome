# Phase 6 — Investment & Biotech Research Hub (Design Blueprint)

Blueprint for extending Tome into a local-first, biotech-focused investment research workbench while preserving its core invariants: single Rust binary + SQLite (`tome.db`), zero I/O in `domain/` and `engine/`, exact `Decimal` math, and `AssetId`-centric extensibility.

---

## 1. Product Vision & Aligned Decisions

- **Investing Style:** Hybrid — deep fundamental biotech research (drug pipelines, ClinicalTrials.gov tracking, rNPV-lite valuation, cash runway & dilution, SEC filings, written theses) alongside clinical/FDA catalyst tracking and general-equity research.
- **Data Sourcing:** Trait-based provider architecture mirroring `MarketDataProvider`:
  - **Day 1 (Free, Cached in SQLite):** `SecEdgarProvider` (filings + XBRL company facts) and `ClinicalTrialsGovProvider` (API v2), paired with first-class manual entry and overrides (essential for PDUFA dates, readout windows, post-quarter raises, and non-US biotechs).
  - **Future Paid Plug-ins:** Swappable provider traits allow dropping in paid feeds (e.g. BioPharmCatalyst, FMP, Polygon) later without touching domain types, storage schemas, or UI components.
- **Workspace UX:** Dual-mode workbench:
  - Keep `TickerView`'s chart + quick bottom dock, and add a **`Chart | Research`** full-pane toggle inside each ticker tab for deep reading/writing.
  - Add a top-level **`Research Hub`** tab (next to `Overview` & `Transactions`) housing the cross-portfolio **Catalyst Calendar / Timeline**, **Biotech Runway & Pipeline Matrix**, and **Alerts Inbox**.
  - Keep `WatchlistRail` minimal (price + day change only) with a selector for **multiple named watchlists** (no tags).
- **Configuration:** In-app **Settings Modal** persisted in SQLite (`app_settings` + `notification_channels`) with optional `TOME_*` environment-variable overrides (useful for Docker/headless deployments) and a **Test** button per notification channel.
- **CLI & Export:** Practical CLI (`tome catalysts`, `tome alerts check`, `tome research sync <ticker>`, `tome research export <ticker> [--md|--json]`) plus a one-click **Export Dossier** action in the Web UI for backups or LLM-assisted research.

---

## 2. Architecture & Layer Boundaries

Phase 6 preserves Tome's strict inward dependency direction (`app/` → `engine/` → `domain/`):

```mermaid
flowchart TB
    subgraph Clients["Clients"]
        UI["Web Workbench (TickerView Research Mode + Research Hub Tab + Settings)"]
        CLI["CLI (catalysts, alerts check, research sync/export)"]
    end

    subgraph App["src/app/ — I/O, Persistence & Orchestration"]
        Server["server/research.rs (Axum /api/research/*, /api/watchlists/*, /api/alerts/*)"]
        Storage["storage/research.rs (SQLite migrations v6+)"]
        Providers["research_providers/ (SecEdgarProvider, ClinicalTrialsGovProvider)"]
        Notifier["notifier.rs (ntfy, Discord, Telegram, Generic Webhook)"]
        Poller["poller.rs (background tokio scheduler in `tome serve`)"]
    end

    subgraph Core["Pure Core — Zero I/O, Exact Decimal"]
        Contracts["src/research_data.rs (FilingsProvider, XbrlProvider, ClinicalTrialsProvider + Mocks)"]
        Engine["src/engine/research.rs (runway math, share dilution, rNPV-lite, alert evaluation)"]
        Domain["src/domain/research.rs (Thesis, Journal, Filing, Program, Trial, Catalyst, Alert)"]
    end

    UI --> Server
    CLI --> Storage
    CLI --> Providers
    CLI --> Notifier
    Server --> Storage
    Server --> Providers
    Server --> Engine
    Poller --> Storage
    Poller --> Providers
    Poller --> Engine
    Poller --> Notifier
    Providers -. implements .-> Contracts
    Engine --> Domain
    Contracts --> Domain
```

### Provider Contracts (`src/research_data.rs`)

| Trait | Free Implementation | Future Plug-in Use Case |
| :--- | :--- | :--- |
| `FilingsProvider` | `SecEdgarProvider` (`data.sec.gov/submissions/`) | Paid global/EU filings aggregator |
| `XbrlFinancialsProvider` | `SecEdgarProvider` (`data.sec.gov/api/xbrl/companyfacts/`) | Paid normalized biotech financials |
| `ClinicalTrialsProvider` | `ClinicalTrialsGovProvider` (`clinicaltrials.gov/api/v2/studies`) | Paid clinical intelligence / EU CTIS |
| `PressReleaseProvider` | `RssPressReleaseProvider` (wire-filtered Yahoo ticker RSS + optional per-asset company IR RSS URL) | Paid newswire / real-time biotech PR feed |
| `InstitutionalHoldingsProvider` | `Sec13fProvider` (`data.sec.gov` Form `13F-HR` `infotable.xml` + cached OpenFIGI CUSIP→Ticker mapping) | Paid full-market institutional ownership / real-time 13D/G feed (e.g. WhaleWisdom / FMP) |
| `AnalystRatingsProvider` | `YahooAnalystProvider` (consensus Buy/Hold/Sell + Low/Mean/Median/High targets from `get_ticker_info`) + manual bank targets | Paid full per-bank price target history (e.g. FMP, Finnhub, Benzinga, TipRanks) |
| `CatalystFeedProvider` *(optional hook)* | None required on day 1 (manual + trial suggestions) | BioPharmCatalyst / paid biotech catalyst & pipeline feed |

### Future Paid Provider Readiness (IBKR / Biotech Data Vendors)
- **Mirroring `MarketDataProvider`:** Tome's existing stock layer already isolates Yahoo behind `MarketDataProvider` (`src/market_data.rs`) and `AppState<P: MarketDataProvider>` (`src/app/server.rs`), so adding an IBKR adapter (e.g. Client Portal / TWS Gateway) or a composite provider (IBKR quotes + Yahoo fallback) requires no domain or engine changes.
- **Provenance & Upsert Safety:** Synced research entities (`drug_programs`, `clinical_trials`, `catalysts`, `sec_filings`, `press_releases`) carry `source` (e.g. `manual`, `sec_edgar`, `clinicaltrials_gov`, `rss`, or a future paid vendor key) and optional `external_id`. Future paid feeds upsert by `(asset_id, source, external_id)` without overwriting your manual entries, thesis notes, or outcome logs.
- **Vendor-Agnostic External IDs:** An `asset_external_ids (asset_id, provider, external_id)` table stores vendor identifiers (`sec_cik`, future `ibkr_conid`, `biopharmcatalyst_id`, etc.) without adding vendor-specific columns to `assets`.
- **Runtime Composition:** Research providers are wired via trait objects / dispatch enums so you can mix free and paid providers independently (e.g. free SEC EDGAR + paid biotech catalyst/pipeline feed).

SEC EDGAR rate limiting (≤10 req/s, conservative token bucket ~5 req/s) and custom `User-Agent` enforcement live inside `SecEdgarProvider`. If no `User-Agent` is configured, SEC sync returns a clear actionable error prompting the user to set it in Settings or `TOME_SEC_USER_AGENT`.

`RssPressReleaseProvider` filters headlines to press-release wires (`GlobeNewswire`, `Business Wire`, `PR Newswire`, `Accesswire`, or the ticker's direct Company IR RSS URL) plus configurable biotech-material keywords (`FDA`, `PDUFA`, `Phase`, `topline`, `clinical`, `CRL`, `approval`, `offering`, `hold`, etc.) so generic commentary articles never trigger push noise.

---

## 3. Domain Model & SQLite Schema

All new tables attach cleanly via `asset_id REFERENCES assets(id) ON DELETE CASCADE` and use UUIDv7 text primary keys and `TEXT`-encoded `Decimal` columns.

```mermaid
erDiagram
    ASSETS ||--o{ WATCHLIST_MEMBERS : "in"
    WATCHLISTS ||--o{ WATCHLIST_MEMBERS : "contains"
    ASSETS ||--o| ASSET_THESES : "has living thesis"
    ASSETS ||--o{ RESEARCH_NOTES : "has journal entries"
    ASSETS ||--o{ SEC_FILINGS : "files"
    ASSETS ||--o| BIOTECH_FINANCIALS : "runway cache + overrides"
    ASSETS ||--o{ DRUG_PROGRAMS : "develops"
    DRUG_PROGRAMS ||--o{ CLINICAL_TRIALS : "tested in"
    ASSETS ||--o{ CLINICAL_TRIALS : "sponsors"
    ASSETS ||--o{ CATALYSTS : "upcoming/past events"
    DRUG_PROGRAMS ||--o{ CATALYSTS : "optional link"
    CLINICAL_TRIALS ||--o{ CATALYSTS : "optional link"
    ASSETS ||--o| ASSET_FEEDS : "optional IR RSS"
    ASSETS ||--o{ PRESS_RELEASES : "publishes"
    ASSETS ||--o{ ANALYST_RATINGS : "covered by banks"
    ASSETS ||--o{ RESEARCH_ALERTS : "generates"
    TRACKED_FUNDS ||--o{ FUND_13F_FILINGS : "files quarterly"
    FUND_13F_FILINGS ||--o{ FUND_13F_HOLDINGS : "contains"
    ASSETS ||--o{ FUND_13F_HOLDINGS : "mapped via CUSIP"
```

### Key Entities & Invariants

1. **Multiple Watchlists (`watchlists`, `watchlist_members`)**
   - `watchlists (id, name UK, position, created_at)`
   - `watchlist_members (watchlist_id, asset_id, position, added_at)` with `PK (watchlist_id, asset_id)`.
   - Migration automatically creates a default `"Watchlist"` and migrates existing `watchlist_items` rows without data loss.

2. **Living Thesis & Dated Research Journal (`asset_theses`, `research_notes`)**
   - `asset_theses`: `asset_id PK`, `stance` (`Bullish | Neutral | Bearish | Watching`), `conviction` (`High | Medium | Low | Speculative | Pass`), `fair_value` (`Option<Decimal>`, in asset currency), `body_md` (Markdown — UI provides an optional one-click Biotech Template: *Overview, Mechanism of Action, Clinical Data, Competitive Landscape, Bull Case, Bear Case, Key Risks / Kill Criteria*), `updated_at`.
   - `research_notes`: `id PK`, `asset_id`, `note_date` (ISO date), `category` (`TrialData | Filing | Dilution | Conference | Earnings | ThesisUpdate | General`), `title`, `body_md`, optional `filing_accession`, `program_id`, `catalyst_id`, `created_at`, `updated_at`.

3. **SEC Filings, External IDs & Biotech Cash Runway (`asset_external_ids`, `sec_filings`, `biotech_financials`)**
   - `asset_external_ids (asset_id, provider, external_id, metadata_json, synced_at)` with `PK (asset_id, provider)`: stores vendor identifiers cleanly (`provider = 'sec_cik'` for 10-digit zero-padded CIK + entity name, and future IDs like `ibkr_conid` or paid biotech vendor IDs). Editable override if ticker→ID auto-match fails.
   - `sec_filings`: `asset_id`, `accession_number` (`PK (asset_id, accession_number)`), `form_type`, `category` (`Financial | Material | Dilution | Ownership | Other`), `filing_date`, `report_date`, `primary_document`, `description`, `sec_url`.
     - Default categories:
       - `Financial`: `10-K`, `10-Q`, `20-F`, `40-F`
       - `Material`: `8-K`, `6-K`
       - `Dilution`: `S-3`, `S-3ASR`, `424B5`, `424B4`, `S-1`, `F-3`
       - `Ownership`: `4`, `SC 13D`, `SC 13D/A`, `SC 13G`, `SC 13G/A`
   - `biotech_financials`: `asset_id PK`, `reporting_currency` (ISO currency from XBRL/manual), cached XBRL figures (`cash_and_equivalents`, `marketable_securities`, `quarterly_operating_burn`, `rd_expense_ttm`, `shares_outstanding`, `shares_1y_ago`, `shares_3y_ago`, `period_end_date`, `xbrl_synced_at`) **plus** user override fields (`override_cash`, `override_quarterly_burn`, `stated_runway_note`, `shelf_atm_notes`, `override_updated_at`).
   - Effective values prefer manual overrides when present, otherwise fall back to cached XBRL figures (and work cleanly for non-US biotechs with manual values only). XBRL operating cash flow is normalized by exact period duration (preventing YTD-vs-quarter 3× overstatement) and cash tags use a non-overlapping priority hierarchy.

4. **Drug Pipeline, Tracked Trials & rNPV-lite (`drug_programs`, `clinical_trials`)**
   - `drug_programs`: `id PK`, `asset_id`, `name` (e.g. `VK2735`), `modality` (`SmallMolecule | Antibody | Adc | Mrna | GeneTherapy | CellTherapy | Peptide | Rnai | Other`), `mechanism_of_action`, `indication`, `stage` (`Preclinical | Phase1 | Phase1_2 | Phase2 | Phase2_3 | Phase3 | Filed | Approved | Discontinued`), `is_lead` (bool), `partner_name`, optional rNPV-lite inputs (`peak_sales_usd`, `probability_of_success` in `0..=100`, `ownership_pct` in `0..=100`, `peak_sales_multiple` optional), `source` (`manual` or provider key), `external_id` (nullable), `notes`, `position`.
   - `clinical_trials`: `id PK`, `asset_id`, `program_id` (nullable FK), `nct_id` (`UNIQUE(asset_id, nct_id)`), `brief_title`, `phase`, `overall_status`, `conditions_json`, `interventions_json`, `enrollment`, `primary_completion_date`, `completion_date`, `prev_status`, `prev_primary_completion_date`, `last_synced_at`, `notes`.
   - **Selective Sync Workflow:** Users discover trials via a ClinicalTrials.gov sponsor search modal (pre-filled with company name, editable) or paste an `NCT...` ID directly, then click **Track**. Background/manual sync refreshes tracked NCT IDs and diffs `overall_status` and `primary_completion_date` to emit alerts.

5. **Catalysts (`catalysts`)**
   - `id PK`, `asset_id`, `program_id` (nullable FK), `trial_id` (nullable FK), `title`, `catalyst_type` (`Pdufa | AdCom | Phase1Readout | Phase2Readout | Phase3Readout | IndFiling | NdaBlaFiling | Conference | Earnings | Financing | Other`), `date_precision` (`Exact | Month | Quarter | Half | Year`), `target_date` (canonical ISO date used for sorting/countdowns, e.g., end of quarter/half or exact date), `date_label` (display string e.g. `2026-08-14`, `Q3 2026`, `2H 2026`), `impact` (`Binary | High | Medium | Low`), `outcome` (`Upcoming | Hit | Mixed | Miss | Delayed | Cancelled`), `outcome_notes`, `source` (`manual` or provider key), `external_id` (nullable), `notes`, `created_at`, `updated_at`.
   - One-click **"Create Catalyst"** action on any tracked NCT trial pre-fills `title`, `trial_id`, `program_id`, and `primary_completion_date`.

6. **Press Releases (`press_releases`, `asset_feeds`)**
   - `asset_feeds (asset_id PK, ir_rss_url)`: optional direct Company IR RSS feed URL per ticker (especially useful for non-US biotechs or zero-noise official PRs).
   - `press_releases (asset_id, guid PK, source, title, url, published_at, is_material_pr, fetched_at)`: cached breaking PRs surfaced in the ticker's Filings/PR view and used for intraday push deduping.

7. **Settings, Alert Policy Matrix & Notification Channels (`app_settings`, `alert_policies`, `notification_channels`, `research_alerts`)**
   - `app_settings (key PK, value)`: stores `sec_user_agent`, optional `openfigi_api_key`, `poller_enabled`, `intraday_interval_minutes` (default `20`), `trials_interval_hours` (default `6`), `weekly_digest_day` (default `Monday`), `weekly_digest_time` (default `08:00`), `weekly_digest_timezone` (IANA timezone via `chrono-tz`, e.g. `Europe/Lisbon` or `America/New_York`), `last_weekly_digest_iso_week` (restart-safe dedupe), `weekly_digest_horizon_days` (default `7`), `catalyst_lead_days` (e.g. `7,1`), `runway_warning_months` (default `12`), `price_spike_held_pct` (default `10`), `price_spike_watch_pct` (default `15`), `pr_keywords`. Env vars (`TOME_SEC_USER_AGENT`, etc.) override DB values at runtime and are surfaced as read-only "Env" badges in the UI.
   - `alert_policies (alert_kind PK, held_mode, watchlist_mode)`: per-alert-type routing where each mode is `Off | InApp | WeeklyDigest | InstantPush`. Held positions automatically carry **Priority 1** (`[HELD]`, high push priority on ntfy) and Watchlist assets carry **Priority 2** (`[WATCH]`, normal push priority):

     | Alert Kind | Default — Portfolio (Held) | Default — Watchlist |
     | :--- | :--- | :--- |
     | `CatalystUpcoming` | `WeeklyDigest` (+ 1d `InstantPush`) | `WeeklyDigest` |
     | `PressRelease` (material PR / IR RSS) | `InstantPush` | `InApp` |
     | `SecMaterial8K` (`8-K` / `6-K`) | `InstantPush` | `InApp` |
     | `SecDilution` (`S-3`, `424B5`, `S-1`) | `InstantPush` | `InstantPush` |
     | `TrialShift` (status / completion date shift) | `InstantPush` | `WeeklyDigest` |
     | `PriceSpike` (intraday `±X%` move) | `InstantPush` (`±10%`) | `Off` |
     | `LowRunway` (drops `< 12m`) | `WeeklyDigest` | `WeeklyDigest` |
     | `SecFinancial` (`10-K`, `10-Q`, `20-F`) | `WeeklyDigest` | `InApp` |
     | `SecOwnership` (`Form 4`, `13D/G`) | `InApp` | `Off` |
     | `Fund13fUpdate` (tracked fund quarterly `13F-HR`) | `WeeklyDigest` | `WeeklyDigest` |

   - `notification_channels (id PK, name, kind, config_json, enabled, last_sent_at, last_error)`: supports `Ntfy`, `Discord`, `Telegram`, `Webhook`. Secret tokens/URLs are masked in `GET` responses (`****1234`) and only overwritten on `PATCH` when explicitly updated.
   - `research_alerts (id PK, asset_id nullable FK, fund_id nullable FK, scope, dedupe_key UK, kind, delivery_mode, severity, title, body, link_target, triggered_at, read_at, notified_at)`: `dedupe_key` guarantees idempotent polling (e.g. filing accession, PR guid, trial diff hash, or `price_spike:{asset_id}:{date}:{dir}`). Nullable `asset_id` + `fund_id` supports fund-level 13F alerts cleanly.

8. **Specialist Hedge Funds & 13F Holdings (`tracked_funds`, `fund_13f_filings`, `fund_13f_holdings`, `cusip_ticker_map`)**
   - `tracked_funds (id PK, cik UK, name, short_name, category, enabled, created_at)`: pre-seeded with top biotech specialist funds (e.g. Baker Bros. Advisors, RA Capital, Perceptive Advisors, OrbiMed, RTW, Deerfield, Cormorant, EcoR1, BVF) plus user-editable add/remove by SEC CIK or manager name search.
   - `fund_13f_filings (id PK, fund_id FK, accession_number UK, period_of_report, filing_date, is_amendment, amendment_type, total_value_usd, synced_at)`: caches quarterly `13F-HR` filings and distinguishes `RESTATEMENT` (replace) vs `NEW HOLDINGS` (merge) amendments via `primary_doc.xml`.
   - `fund_13f_holdings (filing_id FK, cusip, put_call, issuer_name, title_of_class, shares, value_usd, asset_id nullable FK)` with `PK (filing_id, cusip, put_call)`: aggregates duplicate XML lines per `(cusip, put_call)` (common across sub-advisors) before insert, separates common equity from Put/Call options, and normalizes pre-2023 thousands vs post-2023 exact USD.
   - `cusip_ticker_map (cusip PK, ticker, exchange, figi, name, source, updated_at)`: permanently caches batched/throttled free OpenFIGI (`api.openfigi.com/v3/mapping`, 10 CUSIPs/req or 100 with optional free API key) + manual CUSIP→Ticker overrides.
   - **Upgrade path:** Free `Sec13fProvider` tracks your curated list of ~10–30 specialist funds quarterly (with SEC's 45-day reporting lag); plugging in a paid `InstitutionalHoldingsProvider` later seamlessly widens the same tables/UI to full-market institutional ownership without schema or UI changes.

9. **Wall Street Consensus & Investment Bank Ratings (`AssetFundamentals` + `analyst_ratings`)**
   - **Consensus (free, zero extra HTTP calls):** Extend `AssetFundamentals` (with `#[serde(default)]` for backwards-compatible `fundamentals_cache` deserialization) with the analyst fields already returned by Yahoo's `get_ticker_info`: `target_low`, `target_mean`, `target_median`, `target_high` (all `Option<Decimal>`), `recommendation_key` (`StrongBuy | Buy | Hold | Underperform | Sell`), `recommendation_mean` (`1.0..=5.0`), and `analyst_count`.
   - **Per-Bank Ratings & Price Targets (`analyst_ratings`):** `id PK`, `asset_id FK`, `firm` (e.g. `Goldman Sachs`, `Leerink Partners`, `Jefferies`), `rating` (e.g. `Buy`, `Overweight`, `Hold`, `Sell`), `action` (`Initiated | Upgraded | Downgraded | Maintained | Reiterated`), `price_target` (`Option<Decimal>`), `prior_price_target` (`Option<Decimal>`), `rating_date`, `source` (`manual` or future paid provider), `external_id` (nullable), `notes`.
   - Day 1 delivers automatic Yahoo consensus targets/ratings + manual per-bank entries; plugging in a paid `AnalystRatingsProvider` (FMP / Finnhub / Benzinga) automatically populates per-bank price targets into the exact same table.

---

## 4. Pure Engine Calculations (`src/engine/research.rs`)

All quantitative metrics remain pure, zero-I/O `Decimal` functions:

- **Cash Runway:**
  - `total_cash = cash_and_equivalents + marketable_securities` (or `override_cash`).
  - `monthly_burn = effective_quarterly_burn / 3` (only when company is cash-burning; profitable/cash-flow-positive biotechs report `Status::CashFlowPositive` instead of a nonsense runway number).
  - `runway_months = total_cash / monthly_burn`, projected `cash_out_date`, and tier (`Critical < 12m`, `Watch 12..18m`, `Healthy >= 18m`).
- **Share Dilution:**
  - `dilution_1y_pct = (shares_now - shares_1y_ago) / shares_1y_ago * 100` (same for 3Y).
- **rNPV-lite Pipeline Summary:**
  - Per program (when `peak_sales_usd` and `probability_of_success` are set):
    - `risk_adjusted_peak_sales = peak_sales_usd * (pos / 100) * (ownership_pct / 100)`
    - `estimated_program_value = risk_adjusted_peak_sales * peak_sales_multiple` (default multiple configurable, e.g. `3.0x`, or user-specified per program).
  - Asset-level summary aggregates `total_risk_adjusted_peak_sales`, `total_pipeline_value`, and compares against `enterprise_value` (`market_cap - total_cash + debt`, when available) as `pipeline_to_ev_ratio`.
- **13F Hedge Fund QoQ Diff & Smart Money Ownership:**
  - Pure quarter-over-quarter comparison between a fund's latest `13F-HR` and its prior quarter: classifies every position as `New`, `Added`, `Unchanged`, `Trimmed`, or `Exited`, computing `share_delta`, `share_delta_pct`, `value_delta_usd`, and `portfolio_weight_pct` (separating common equity from options).
  - Pure ticker-level ownership rollup across all tracked funds: aggregates which tracked funds hold an asset, their share counts, USD value, QoQ change badge, and estimated `pct_of_shares_outstanding` (using `shares_outstanding` from `biotech_financials`), plus a cross-fund consensus count ("N tracked funds hold; M added last quarter").
- **Alert Evaluation & Digest Builder:**
  - Pure diff functions taking `(existing_state, fresh_data, scope_map, alert_policies, today) -> Vec<NewAlert>` for catalyst countdowns, breaking PRs, new SEC filings, trial status/completion-date changes, low-runway crossings, and intraday price spikes.
  - Pure weekly digest builder assembling a single prioritized briefing (**Portfolio Holdings** first, then **Watchlist**) covering upcoming catalysts for the next `N` days, newly entering fuzzy windows, low-runway warnings, and any `WeeklyDigest`-routed items.

---

## 5. UI & Workspace Design

### A. Minimal Multi-Watchlist Left Rail (`WatchlistRail.svelte`)
- Compact watchlist selector dropdown + `+` / rename / delete controls at top of the rail.
- Rows stay minimal (**Ticker, Price, Day Change %** — no extra tags or badges).

### B. Dual-Mode Ticker Tab (`TickerView.svelte`)
- Header gains a clean **`Chart | Research`** segmented toggle plus an **Export Dossier** button (Markdown / JSON).
- **Chart mode (default):** Existing candlestick chart + Key Metrics inspector (now including **Analyst Consensus**: `Buy/Hold/Sell` badge, Low/Mean/High price target range bar, implied upside `%`, and analyst count) + resizable bottom Research Dock (`Notes`, `Filings`, `Catalysts`, `Pipeline`).
  - Keep the chart container mounted (`hidden` / `display: none`) when toggling to `Research` mode so switching back is instantaneous and preserves zoom/pan state.
  - Price chart gains a toggleable **`Catalysts`** overlay (snapping historical catalysts to the nearest trading candle, with upcoming catalysts shown in a compact **Next Catalyst** strip above the chart) plus an optional **`Mean Target`** dashed price line (`createPriceLine`).
- **Research mode (full-pane):** Full-height tabbed dossier for deep work (with debounced auto-save on thesis edits so switching ticker tabs never loses work):
  1. **Thesis & Journal** — split/preview Markdown editor for the Living Thesis (Stance, Conviction, your personal Fair Value vs Wall Street Consensus target, one-click Biotech Template), **Wall Street Ratings & Bank Price Targets** panel (consensus summary + per-bank firm/rating/target/date table with manual add), and chronological Journal Log with category filter.
  2. **Pipeline & Trials** — Drug Program cards/table (modality, MoA, stage pill, indication, rNPV-lite inputs & summary vs EV) + nested tracked NCT trials with **"Discover on ClinicalTrials.gov"** importer, **"Sync Trials"**, diff highlights on status/date shifts, and one-click **"Add Catalyst"**.
  3. **Catalysts** — Per-ticker upcoming & past catalyst timeline, exact/fuzzy date editor, impact & outcome logger.
  4. **Filings & Runway** — Cash Runway KPI strip (Cash, Quarterly Burn, Runway Months badge, 1Y/3Y Dilution %, Pro-Forma Override drawer, Shelf/ATM notes), **Tracked Hedge Fund Ownership** table (which tracked funds own this ticker, shares, value $, `% of fund`, `% of company`, and QoQ change badge `NEW / +X% / -X% / EXITED`), and filterable SEC EDGAR + Press Releases feed (`All | 10-K/Q | 8-K | Dilution | Ownership | PRs`) with one-click SEC.gov links and Sync button.

### C. Top-Level `Research Hub` Tab (`ResearchHubView.svelte`)
Added to `TabBar.svelte` next to `Overview` and `Transactions`, with an unread alerts badge:
1. **Catalyst Calendar:** Toggle between chronological **Timeline** (grouped by month/quarter, cleanly displaying both exact dates and fuzzy windows like `Q3 2026` / `2H 2026`) and **Month Grid**, filterable by Scope (`Held Only | Watchlist | All`), Catalyst Type, Impact, and Outcome.
2. **Biotech Runway & Pipeline Matrix:** Cross-portfolio sortable table across held + watchlisted tickers showing `Ticker`, `Stance / Conviction`, `Lead Stage`, `Cash`, `Burn/Q`, `Runway (mo)`, `1Y Dilution`, `rNPV-lite / EV`, `Tracked Funds`, and `Next Catalyst`. Clicking a row opens its `TickerView`.
3. **Hedge Funds (13F):** Manage tracked biotech specialist funds (Baker Bros, RA Capital, Perceptive, OrbiMed, RTW, Deerfield, etc. + add any fund by CIK/search). Includes:
   - **Fund Quarter View:** Select a fund + quarter → sortable table of holdings with `Ticker/Issuer`, `Shares`, `Value ($)`, `% of Fund`, `QoQ Delta (shares & %)`, and `Status` (`NEW | ADDED | TRIMMED | EXITED`), filterable by action and equity-vs-options, with one-click open/add ticker in Tome.
   - **Smart Money Consensus View:** Cross-fund rollup ranking tickers most widely held or newly bought across your tracked funds this quarter.
4. **Alerts Inbox:** Chronological alert stream (`Catalyst`, `PR`, `SEC Filing`, `Trial Shift`, `Price Spike`, `Low Runway`, `13F Update`) with mark-read / mark-all-read, quick jump to ticker, and manual **"Run Check Now"** button.

### D. Settings Modal (`SettingsModal.svelte`)
Accessible from a gear icon in `TopBar.svelte`:
- **Data Sources:** SEC EDGAR `User-Agent` (with validation & env-override indicator) and optional biotech PR keyword filter.
- **Alert Policy Matrix & Schedule:**
  - Toggle each of the 10 alert types independently for **Portfolio (Held)** vs **Watchlist** (`Off | In-App | Weekly Digest | Instant Push`).
  - Configure **Start-of-Week Digest** schedule (day of week, local time, lookahead days) and **Intraday Poller** cadence + price-spike `%` / runway-month thresholds.
- **Notification Channels:** Add/edit/enable/disable `ntfy`, `Discord`, `Telegram`, and `Generic Webhook` channels with a live **Send Test** button (and a **Send Weekly Digest Now** preview button).

---

## 6. REST API & CLI Surface

### REST API Groups (modularized under `src/app/server/`)
- **Watchlists:** `GET/POST /api/watchlists`, `PATCH/DELETE /api/watchlists/{id}`, `POST/DELETE /api/watchlists/{id}/items/{asset_id}`
- **Thesis, Notes & Analyst Ratings:** `GET/PUT /api/assets/{id}/thesis`, `GET/POST /api/assets/{id}/notes`, `PATCH/DELETE /api/notes/{note_id}`, `GET/POST /api/assets/{id}/analyst-ratings`, `DELETE /api/analyst-ratings/{rating_id}`
- **SEC & Runway:** `GET /api/assets/{id}/filings`, `POST /api/assets/{id}/filings/sync`, `GET/PUT /api/assets/{id}/runway`, `POST /api/assets/{id}/runway/sync`
- **Pipeline & Trials:** `GET/POST /api/assets/{id}/programs`, `PATCH/DELETE /api/programs/{program_id}`, `GET /api/clinicaltrials/search?q=...`, `GET/POST /api/assets/{id}/trials`, `POST /api/assets/{id}/trials/sync`, `DELETE /api/trials/{trial_id}`
- **Catalysts:** `GET /api/catalysts` (cross-portfolio filters), `GET/POST /api/assets/{id}/catalysts`, `PATCH/DELETE /api/catalysts/{catalyst_id}`
- **Research Hub & Export:** `GET /api/research/matrix`, `GET /api/assets/{id}/dossier?format=md|json`
- **Alerts & Settings:** `GET /api/alerts`, `POST /api/alerts/{id}/read`, `POST /api/alerts/check`, `POST /api/alerts/digest/send`, `GET/PUT /api/settings`, `GET/PUT /api/alert-policies`, `GET/POST /api/notification-channels`, `PATCH/DELETE /api/notification-channels/{id}`, `POST /api/notification-channels/{id}/test`
- **Press Releases:** `GET /api/assets/{id}/press-releases`, `PUT /api/assets/{id}/feed` (optional custom Company IR RSS URL)
- **Hedge Funds (13F):** `GET/POST /api/funds`, `DELETE /api/funds/{id}`, `POST /api/funds/{id}/sync`, `GET /api/funds/{id}/holdings?period=...`, `GET /api/funds/consensus`, `GET /api/assets/{id}/fund-ownership`

### CLI Subcommands (`src/app/cli/research.rs`)
- `tome catalysts [--held] [--days 90] [--json]` — print upcoming catalyst calendar
- `tome funds sync [--fund <name>]` — sync latest quarterly `13F-HR` holdings for tracked funds
- `tome research sync <ticker>` — refresh SEC filings, XBRL runway, tracked ClinicalTrials.gov studies, and PRs
- `tome research export <ticker> [--md | --json] [-o file]` — export complete asset dossier
- `tome alerts check [--notify] [--json]` — run intraday breaking-alert evaluation once and optionally dispatch `InstantPush` channels (cron-friendly)
- `tome alerts digest [--days 7] [--notify] [--json]` — generate and optionally send the start-of-week Portfolio-first / Watchlist-second digest

---

## 7. Engineering Safeguards & Module Boundaries

To keep both binary size, codebase maintainability, and UI fluidity crisp across all five sub-milestones:

- **Lean Crate Additions (`Cargo.toml`):** Add only `reqwest` (`json`, `rustls-tls`), `quick-xml` (13F XML + RSS/Atom), and `chrono-tz` (IANA DST-safe digest scheduling). Share a single configured `reqwest::Client`.
- **No Generic Bloat & Zero Lock Contention:** Wrap research providers in a non-generic `ResearchServices` container (`Arc<dyn ... + Send + Sync>`) on `AppState`. Always fetch over HTTP outside `Arc<Mutex<Store>>`, commit batch writes in one short `BEGIN IMMEDIATE` transaction (`PRAGMA busy_timeout = 5000`), and deduplicate concurrent syncs via an in-flight `HashSet<SyncKey>`.
- **Safe Schema & Migrations:**
  - `ON DELETE CASCADE` applies strictly to `asset_id`; optional cross-links (`program_id`, `catalyst_id`, `trial_id`) use `ON DELETE SET NULL` so deleting a program never wipes journal notes.
  - `#[serde(default)]` on all newly added `AssetFundamentals` fields so existing `fundamentals_cache` rows deserialize cleanly.
  - `GET /api/research/matrix` uses bulk SQL queries grouped into `HashMap<AssetId, ...>` (cached-first, zero `N+1` queries or network I/O on page load).
- **Noisy-Data & Poller Defenses:**
  - First sync for any asset or fund is a **silent baseline** (never floods push channels with historical filings/PRs); intraday push only fires for fresh items (≤48h).
  - ClinicalTrials.gov partial `"YYYY-MM"` dates normalize cleanly to month-end (`date_precision = Month`).
  - FX conversion (via `CachedMarketData`) aligns `biotech_financials.reporting_currency` and `market_cap` before computing EV and `rNPV-lite / EV`.
- **Modular Frontend & UI Fluidity (`web/src/`):**
  - Keep `TickerView.svelte` and `styles.css` from growing further — split new views into `web/src/components/research/`, `web/src/components/hub/`, `web/src/lib/researchApi.ts`, `web/src/lib/researchTypes.ts`, and component-scoped `<style>` (or a separate `web/src/styles/research.css`).
  - Safe Markdown rendering (strict HTML-escaped renderer or tiny `marked` + `dompurify` bundle — never unsanitized `{@html}`).
  - Keep chart canvases mounted across mode toggles (`hidden`), debounced auto-save on thesis edits, and cached-first rendering so switching tabs stays snappy.

---

## 8. Incremental Rollout Plan

Each sub-milestone is independently shippable, passes `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test` plus `npm --prefix web run check && npm --prefix web run build`, and keeps PRs focused:

1. **Milestone 6A — Research Foundation (Watchlists, Thesis & Journal, Analyst Targets/Ratings, UI Shell & Minimal Settings)**
   - SQLite migration v6 (`watchlists`, `watchlist_members`, `asset_theses`, `research_notes`, `analyst_ratings`, `app_settings`), migrating existing `watchlist_items` seamlessly into the default `"Watchlist"`.
   - Extend `AssetFundamentals` (`#[serde(default)]`) with Yahoo consensus rating (`Buy/Hold/Sell`), Low/Mean/Median/High price targets, and analyst count + `AnalystRatingsProvider` trait and per-bank ratings/targets table (manual + swappable provider).
   - Minimal multi-watchlist selector in `WatchlistRail`.
   - Dual-mode `TickerView` (`Chart | Research` with chart kept mounted) + Key Metrics consensus target bar + `Research Hub` tab shell + minimal `SettingsModal` (`sec_user_agent`, optional `openfigi_api_key`; alert matrix & channels plug in during 6E).
   - Living Thesis (safe Markdown + debounced auto-save + biotech quick-template + conviction/stance/fair value vs Wall Street target) + Dated Journal Log.
2. **Milestone 6B — SEC EDGAR Filings & Cash Runway / Dilution Monitor**
   - `FilingsProvider` & `XbrlFinancialsProvider` traits + `SecEdgarProvider` (rate-limited, User-Agent validated) + `MockResearchProvider`.
   - SQLite migration v7 (`asset_external_ids`, `sec_filings`, `biotech_financials`).
   - Pure `Decimal` runway & share-dilution calculations in `src/engine/research.rs`.
   - Filings & Runway view in `TickerView` + Biotech Matrix tab in `Research Hub`.
3. **Milestone 6C — Drug Pipeline, ClinicalTrials.gov v2 Sync, rNPV-lite & Catalyst Calendar**
   - `ClinicalTrialsProvider` trait + `ClinicalTrialsGovProvider` (sponsor search + NCT tracking/diffing).
   - SQLite migration v8 (`drug_programs`, `clinical_trials`, `catalysts`).
   - Pure `Decimal` rNPV-lite valuation summary in `src/engine/research.rs`.
   - Pipeline & Trials UI (with ClinicalTrials.gov importer), Catalysts CRUD (exact + fuzzy dates, outcomes), toggleable historical Catalyst markers + Next Catalyst strip on `TickerView` chart, Cross-Portfolio Catalyst Timeline & Month Calendar in `Research Hub`, and `tome catalysts` CLI.
4. **Milestone 6D — Specialist Hedge Fund & Smart Money Tracker (SEC 13F-HR)**
   - `InstitutionalHoldingsProvider` trait + free `Sec13fProvider` (EDGAR `13F-HR` `infotable.xml` parser with duplicate-CUSIP aggregation & amendment handling + cached OpenFIGI CUSIP→Ticker mapper).
   - SQLite migration v9 (`tracked_funds`, `fund_13f_filings`, `fund_13f_holdings`, `cusip_ticker_map`) pre-seeded with top biotech specialist funds.
   - Pure `Decimal` QoQ diff engine (`New / Added / Trimmed / Exited`, portfolio weight, `% of company shares outstanding`, cross-fund consensus).
   - `Hedge Funds (13F)` sub-tab in `Research Hub` (per-fund quarterly holdings & QoQ variance + Smart Money Consensus) + **Tracked Fund Ownership** table inside `TickerView` + `tome funds sync` CLI.
5. **Milestone 6E — Live Intelligence Capstone (Breaking PRs, Alert Policy Matrix, Weekly Digest, Push Channels & Full Dossier Export)**
   - `PressReleaseProvider` trait + free `RssPressReleaseProvider` (wire-filtered Yahoo RSS + optional per-asset Company IR RSS URL).
   - SQLite migration v10 (`asset_feeds`, `press_releases`, `alert_policies`, `notification_channels`, `research_alerts`).
   - Pure alert evaluation engine across all 6A–6D data sources (PRs, SEC 8-K/dilution/filings, trial shifts, catalyst countdowns, low runway, intraday price spikes, 13F quarter updates) + Portfolio-first Weekly Digest builder.
   - Alert Policy Matrix UI in Settings (per-alert-type toggles for Held vs Watchlist: `Off | In-App | Weekly Digest | Instant Push`) + HTTP push dispatchers (`ntfy`, `Discord`, `Telegram`, `Generic Webhook`) with **Send Test** & **Send Digest Now**.
   - Dual-cadence background `tokio` scheduler in `tome serve` (intraday breaking poller + restart-safe start-of-week digest), TopBar unread badge + Alerts Inbox in `Research Hub`, full Markdown/JSON Dossier Export (Web + `tome research export`), and `tome alerts check`, `tome alerts digest`, & `tome research sync` CLI commands.
