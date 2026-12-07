# Tome — CI & UI Testing Strategy

Notes on adding automated CI and lightweight UI testing to Tome in a way that fits a **backend-first, iterate-on-UI-freely** workflow.

## Design Principles

1. **Protect real contracts, not DOM structure:** Backend invariants live in Rust unit/integration tests (`domain/`, `engine/`, `storage/`, `server/`, `cli/`). UI tests should catch runtime crashes, broken API contracts (e.g., `PATCH` null-clearing, JSON type mismatches), and broken flows — not punish CSS/layout tweaks.
2. **Skip heavy mocked component suites:** Fine-grained Svelte component tests mocking `fetch` are high-maintenance for a personal app and miss real Rust↔Svelte serialization bugs. Pixel-diff visual testing is also too noisy while the UI evolves.
3. **Leverage the single-binary architecture:** Because `tome serve` embeds the built Svelte bundle (`rust-embed`) and uses SQLite, end-to-end tests can boot the **real server** against a fresh temp SQLite database with zero external network dependencies.

---

## Staged Rollout

### Stage 1 — Core GitHub Actions CI *(implemented)*

Add `.github/workflows/ci.yml` running on pushes to `main`, pull requests, and manual `workflow_dispatch`:

- **Frontend check & build** (Node 22 + npm cache):
  - `npm --prefix web ci`
  - `npm --prefix web run check` (`svelte-check`)
  - `npm --prefix web run build` (`vite build`)
- **Backend lint & tests** (Rust stable + Cargo cache):
  - `cargo fmt --check`
  - `mkdir -p web/dist` (required by `rust-embed` on a fresh checkout)
  - `cargo clippy --all-targets --locked -- -D warnings`
  - `cargo test --locked` (offline suite using `Store::open_in_memory()` and `MockProvider`)

### Stage 2 — Playwright E2E Smoke Suite *(implemented)*

Uses **Playwright** (`@playwright/test` in `web/package.json`, config in `web/playwright.config.ts`, tests in `web/e2e/`).

#### Harness Design
- **Real backend + embedded UI:** Playwright's `webServer` hook launches the compiled `tome --db <tmp.db> serve --host 127.0.0.1 --port <port> --mock-providers` binary against a fresh temporary SQLite DB (`SyntheticMarketDataProvider` + `Noop*` research providers, background poller disabled — zero live Yahoo/SEC/ClinicalTrials.gov traffic). Tests seed records strictly via real REST API calls.
- **Global failure traps (`web/e2e/fixtures.ts`):** Shared base fixture automatically fails any test on:
  - Uncaught JS exceptions (`page.on('pageerror', ...)`)
  - Console errors (`page.on('console', ...)` for `type === 'error'`, tolerating only Chromium's resource error for intentional `?offline=true` cache-probe `422`s)
  - Unexpected HTTP 4xx/5xx responses from `/api/*`
- **Layout-resilient locators:** Uses semantic/accessible locators (`getByRole`, `getByLabel`, `getByPlaceholder`) rather than brittle CSS selectors or DOM paths.
- **CI triggers & artifacts (`.github/workflows/ci.yml`):**
  - Runs in the `e2e` job on pushes to `main`, manual `workflow_dispatch`, and PRs touching `web/**`, `src/app/server*`, `src/app/cli*`, `src/app/synthetic_market_data.rs`, `Cargo.*`, or `.github/workflows/ci.yml`.
  - Caches Playwright Chromium (`~/.cache/ms-playwright`) and uploads `web/playwright-report/` + `web/test-results/` artifacts **on failure only** (`trace: 'retain-on-failure'`).

#### Running Locally
```bash
npm --prefix web run build
touch src/app/server.rs && cargo build
npm --prefix web run test:e2e
```

#### Smoke Journeys (`web/e2e/`)
1. `portfolio-transactions.spec.ts` — Create isolated portfolio, log Buy trade via modal, verify holdings & `100.0%` allocation, delete transaction in Ledger, verify empty state.
2. `ticker-research.spec.ts` — Open ticker chart, verify `lightweight-charts` canvas renders cleanly, switch range & indicator, toggle `Chart | Research`, persist Living Thesis & dated Journal note across reload, delete journal entry.
3. `pipeline-crud.spec.ts` — Verify empty rNPV KPI placeholders (`—`, never `$0`), create drug program with numeric inputs, verify computed KPIs, edit & clear optional fields (`PATCH` explicit `null` round-trip), verify persistence after reload, delete program.
4. `catalysts-crud.spec.ts` — Create exact, quarter (`Q3 2026`), and year (`2027`) catalysts, link/unlink drug program & clinical trial, log outcome via inline select, verify persistence after reload, delete catalysts.
5. `research-hub-themes.spec.ts` — Load Biotech Matrix, Catalyst Calendar (`Timeline` + `Month Grid`), Hedge Funds (13F) views, Alerts Inbox + Weekly Digest preview, and Theses & Coverage cleanly in both dark and light themes.
6. `settings-dossier.spec.ts` — Save Settings & Alert Policy Matrix, verify persistence across reload, and verify Markdown & JSON dossier export endpoints.
7. `command-palette.spec.ts` — Open Command Palette via `Ctrl+K`, jump to ticker & Biotech Matrix, and dismiss via `Escape`.

#### Optional: Pure-TS Unit Tests (`vitest`)
If pure frontend utilities grow more complex (`web/src/lib/format.ts`, `indicators.ts`, `markdown.ts`), add minimal `vitest` tests strictly for pure functions — no DOM rendering or API mocking.
