# Phase 7 — Scientific & Clinical Intelligence Plan

Multi-milestone plan for upgrading Tome's biotech research hub from financial/event tracking to deep scientific, clinical, and translational analysis. Each sub-phase is scoped as an independent, verifiable PR so context can be cleanly reset between phases.

---

## Phase 7A — Deep ClinicalTrials.gov, Trial Rigor, Protocol Drift & Competitive Graveyard (Done)

- **Zero new external API dependencies** — unlocks rich protocol fields already served by ClinicalTrials.gov API v2 (`clinicaltrials.gov/api/v2/studies`).
- **Domain (`src/domain/research.rs`) & Engine (`src/engine/trial_analysis.rs`):**
  - `TrialProtocolDetails` (acronym, sponsor/class, collaborators, study type, randomization, intervention model, masking/roles, primary purpose, enrollment type `ACTUAL`/`ESTIMATED`, start/update dates, `why_stopped`, `has_results`, site count, countries, arm groups, primary/secondary outcomes, eligibility summary).
  - Pure `score_trial_design` -> `TrialRigorScore` (0–100 `Decimal`, A–F grade, 5 transparent dimensions: Randomization & Control 25, Endpoint Hardness 25, Masking 20, Phase-Adjusted Sample Size 20, Multi-Center Breadth 10; plus red-flag callouts and optional manual `EndpointHardness` override).
  - Pure `diff_trial_protocol` -> detects status/date shifts plus enrollment cuts/shifts, primary endpoint edits, arm structure mutations, `why_stopped`, and `has_results` posting (`TrialAmendment` + `TrialRevision` history).
  - Pure `summarize_landscape` -> splits indication/MoA search hits into active rivals, completed precedents, and terminated/suspended/withdrawn graveyard with categorized `StopReasonCategory` counts.
- **Storage (Migration v12):** `clinical_trials.protocol_json`, `clinical_trials.endpoint_hardness_override`, and `clinical_trial_revisions` table.
- **Server, Alerts & Poller:** Unified sync/diff/revision/alert flow (routing protocol amendments & results postings under `AlertKind::TrialShift` with `Critical`/`High` severity), `GET /api/trials/{id}/revisions`, `GET /api/programs/{id}/landscape`, `GET /api/clinicaltrials/landscape`, rigor grade on `BiotechMatrixRow`, and dossier Markdown/JSON export enrichment.
- **Frontend:** `TrialDetailDrawer.svelte` (rigor scorecard, protocol/arms/endpoints, `whyStopped`, changelog), `ProgramLandscapeModal.svelte` (active rivals, graveyard, completed precedents), rigor badges in `TickerPipelineView.svelte` and `BiotechMatrix.svelte`.

---

## Phase 7B — Target Biology (Open Targets), Literature (Europe PMC) & Class Read-Through Alerts (Next)

- Structured `BiologicalTarget` entities (HGNC symbol, Ensembl/UniProt ID, action type) linked many-to-many to `DrugProgram` (supports bispecifics, ADCs, combos).
- `OpenTargetsProvider` (GraphQL `api.platform.opentargets.org/api/v4/graphql`) for human genetic validation scores, tractability, baseline tissue expression, and target safety liabilities.
- `EuropePmcProvider` (`ebi.ac.uk/europepmc/webservices/rest/search`) for auto-synced PubMed/PMC/bioRxiv/medRxiv papers per drug/target/NCT + optional preclinical rigor checklist.
- **Target / Pathway Hub** view in `ResearchHubView` + `AlertKind::ClassReadThrough` when a tracked competitor sharing a target terminates or misses a catalyst.

---

## Phase 7C — Statistical Readout Auditor, Translational Matrix, openFDA & Evidence-Anchored PoS (Planned)

- Structured `TrialReadout` cards (auto-ingesting CT.gov `resultsSection` + quick manual entry for PRs/posters) with pure `engine/` statistical power/MDE sanity checks and PR red-flag linting (post-hoc subgroups, dropout imbalance, nominal vs. multiplicity-adjusted *p*-values).
- 5-pillar **Animal-to-Human Translational Fidelity Matrix** (species homology/model fidelity, PK/PD target engagement, biomarker bridge, human genetic concordance, safety margin).
- Lightweight `OpenFdaProvider` (`api.fda.gov`) for class boxed warnings and approved SoC label lookups.
- **Evidence-Anchored PoS Calibration** in `engine/` combining historical phase × therapeutic-area base rates with 7A/7B/7C scientific signals, surfaced alongside manual PoS in `compute_pipeline_valuation`, `BiotechMatrix`, and dossier export.
