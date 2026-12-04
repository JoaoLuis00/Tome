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

### Stage 2 — Playwright E2E Smoke Suite *(after Phase 6D & 6E UI settles)*

Use **Playwright** (free, open-source TypeScript runner — the standard web equivalent of GUI test tools like Squish, with auto-waiting, network inspection, and CI trace/screenshot replay on failure).

#### Harness Design
- **Real backend + embedded UI:** Start the compiled `tome serve --port <port> --db <tmp.db>` binary via Playwright's `webServer` hook (with deterministic seeded data via REST API calls — no live Yahoo/SEC/ClinicalTrials.gov traffic).
- **Global failure traps:** Register shared listeners in a base fixture to automatically fail any test on:
  - Uncaught JS exceptions (`page.on('pageerror', ...)`)
  - Console errors (`page.on('console', ...)` for `type === 'error'`)
  - Unexpected HTTP 4xx/5xx responses from `/api/*`
- **Layout-resilient locators:** Use only accessible/semantic locators (`getByRole`, `getByLabel`, `getByPlaceholder`) — never brittle CSS class selectors or deep DOM paths — so visual redesigns do not break tests.
- **CI triggers & artifacts:**
  - Run in a dedicated E2E GitHub Actions job on PRs touching `web/**`, `src/app/server.rs`, or `src/app/server/**` (plus `workflow_dispatch` on demand).
  - Upload Playwright HTML report / trace ZIPs as workflow artifacts **on failure only** (`trace: 'retain-on-failure'`).

#### Target Smoke Journeys (~6–8 tests total)
1. **Portfolio & Transactions:** Create asset/transaction → verify holdings & allocation update → delete transaction.
2. **Ticker Chart & Research Foundation:** Open ticker → verify chart renders with zero console errors → toggle `Chart | Research` → save Living Thesis & dated Journal note.
3. **Drug Pipeline CRUD & Validation:** Create drug program with numeric inputs (`Peak Sales`, `PoS`, `Ownership`, `Multiple`) → edit and clear optional fields (`null` PATCH round-trip) → verify empty KPI placeholders (`—`, not `$0`) → delete.
4. **Catalysts CRUD (Exact + Fuzzy):** Create exact, quarter (`Q3 2026`), and year (`2027`) catalysts → link/unlink program & trial → log outcome → delete.
5. **Research Hub Views:** Load Biotech Matrix, Catalyst Calendar (Timeline + Month Grid), Hedge Funds 13F (6D), and Alerts Inbox (6E) cleanly in both dark and light themes.
6. **Settings & Dossier Export (6E):** Save settings, verify Alert Policy Matrix persistence, trigger dossier export.

#### Optional: Pure-TS Unit Tests (`vitest`)
If pure frontend utilities grow more complex (`web/src/lib/format.ts`, `indicators.ts`, `markdown.ts`), add minimal `vitest` tests strictly for pure functions — no DOM rendering or API mocking.
