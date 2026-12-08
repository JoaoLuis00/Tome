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

## Phase 7B — Target Biology (Open Targets), Literature (Europe PMC) & Class Read-Through Alerts (Done)

- **Domain (`src/domain/target_biology.rs`, `src/domain/alerts.rs`) & Engine (`src/engine/target_biology.rs`, `src/engine/alerts.rs`):**
  - Structured `BiologicalTarget` entities (HGNC symbol, Ensembl/UniProt ID, biotype, pathway, biology summary, cached Open Targets profile) linked many-to-many to `DrugProgram` via `ProgramTargetLink` with `TargetActionType` (supports bispecifics, ADCs, combos).
  - `TargetBiologyProfile` + pure `summarize_target_biology` -> human genetic validation score/tier (`Strong`/`Moderate`/`Weak`/`None`), modality tractability breakdown (`SM`/`AB`/`PR`/`OC`), baseline tissue expression, safety liabilities, and critical organ flags.
  - `LiteraturePaper` + optional 7-criterion `PreclinicalRigorChecklist` + pure `score_preclinical_rigor` (0–100 `Decimal`, A–F grade, red-flag callouts) and `build_literature_search_queries`.
  - `AlertKind::ClassReadThrough` + pure `evaluate_class_read_through_trial_alerts` and `evaluate_class_read_through_catalyst_alerts` firing when a tracked competitor sharing a target halts a trial (`TERMINATED`/`SUSPENDED`/`WITHDRAWN`) or records a `Miss` catalyst outcome.
- **Storage (Migration v13):** `biological_targets`, `drug_program_targets`, `literature_papers`, and seeded `class_read_through` alert policy.
- **Providers & Server:** `OpenTargetsProvider` (GraphQL `api.platform.opentargets.org/api/v4/graphql`), `EuropePmcProvider` (`ebi.ac.uk/europepmc/webservices/rest/search`), `/api/targets*`, `/api/opentargets/search`, `/api/programs/{id}/targets*`, `/api/literature*`, `ClassReadThrough` hooks in trial sync/poller and catalyst updates, and `AssetDossier` JSON/Markdown enrichment.
- **Frontend:** `TargetHubView.svelte` (`Targets & Pathways` tab in `ResearchHubView` + command palette action), `LiteraturePanel.svelte` (Europe PMC sync/search + 7-item preclinical rigor checklist), and inline many-to-many target linking on `TickerPipelineView.svelte`.

---

## Phase 7C — Statistical Readout Auditor, Translational Matrix, openFDA & Evidence-Anchored PoS (Done)

- **Domain (`src/domain/clinical_evidence.rs`, `src/domain/research.rs`, `src/domain/alerts.rs`) & Engine (`src/engine/clinical_evidence.rs`, `src/engine/research.rs`, `src/engine/dossier.rs`):**
  - Structured `TrialReadout` + `ReadoutArmResult` cards (`ctgov_results`, `press_release`, `conference_poster`, `publication`, `manual`) with pure `audit_trial_readout` computing statistical power, MDE at 80% power, recomputed two-sided *p*-value (two-proportion Z, Welch two-sample, Schoenfeld log-rank), dropout imbalance, and PR spin/red-flag linting (`POST_HOC_SUBGROUP`, `NOMINAL_P_VALUE`, `DROPOUT_IMBALANCE`, `PRIMARY_ENDPOINT_MISSED`, `PR_TREND_LANGUAGE`, `CI_CROSSES_NULL`, etc.).
  - 5-pillar **Animal-to-Human Translational Fidelity Matrix** (`TranslationalAssessment` + pure `score_translational_assessment` covering species homology, PK/PD engagement, biomarker bridge, human genetics with Open Targets auto-suggestion, and safety margin).
  - `FdaDrugLabel` & `OpenFdaSearchHit` for approved Standard of Care benchmarks and FDA Boxed Warning tracking.
  - Pure **Evidence-Anchored PoS Calibration** (`calibrate_program_pos` + `compute_pipeline_valuation_with_evidence`) combining historical Phase × Therapeutic Area base rates with log-odds adjustments from 7A/7B/7C scientific streams, surfaced alongside manual PoS in `PipelineValuationSummary`, `BiotechMatrixRow`, and Markdown/JSON dossier export.
- **Storage (Migration v14):** `drug_programs.therapeutic_area`, `trial_readouts`, `program_translational_matrix`, and `fda_drug_labels`.
- **Providers & Server:** CT.gov v2 `resultsSection` ingestion (`ClinicalTrialsGovProvider::fetch_study_results`), `OpenFdaApiProvider` (`api.fda.gov/drug/label.json`), `/api/trials/{id}/readouts*`, `/api/readouts/{id}`, `/api/programs/{id}/translational`, `/api/openfda/search`, `/api/programs/{id}/fda-labels*`, and `/api/fda-labels/{id}`.
- **Frontend:** `TrialReadoutsPanel.svelte` (new `Readouts & Stats` tab in `TrialDetailDrawer.svelte`), `ProgramEvidenceDrawer.svelte` (PoS Calibration waterfall, 5-pillar Translational Matrix, openFDA search & Boxed Warning pinning), and inline Evidence PoS / Translational / FDA Boxed Warning badges in `TickerPipelineView.svelte` and `BiotechMatrix.svelte`.
