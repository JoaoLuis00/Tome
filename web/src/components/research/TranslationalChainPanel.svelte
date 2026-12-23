<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import { optStr } from '../../lib/format';
  import {
    CONFIDENCE_TIER_LABELS,
    FDA_PRECEDENT_LABELS,
    PRECLINICAL_DOSING_LABELS,
    PRECLINICAL_MODEL_LABELS,
    PRECLINICAL_TIER_LABELS,
    SURROGATE_TA_LABELS,
    TRANSLATIONAL_LINK_SHORT_LABELS,
    translationalModalityApi,
    type FdaPrecedentStrength,
    type LinkStatus,
    type PreclinicalAnimalModel,
    type PreclinicalDosingRegimen,
    type PreclinicalStudyInput,
    type PreclinicalTrapAudit,
    type SurrogateCalibrationEntry,
    type SurrogateTherapeuticArea,
    type TranslationalChainAudit,
    type TranslationalChainInput,
    type TranslationalLink,
  } from '../../lib/translationalModalityApi';

  let {
    programId,
    programName,
    onToast,
  }: {
    programId: string;
    programName: string;
    onToast?: (msg: string) => void;
  } = $props();

  const ALL_SURROGATE_TAS = Object.keys(SURROGATE_TA_LABELS) as SurrogateTherapeuticArea[];
  const ALL_DOSING = Object.keys(PRECLINICAL_DOSING_LABELS) as PreclinicalDosingRegimen[];
  const ALL_MODELS = Object.keys(PRECLINICAL_MODEL_LABELS) as PreclinicalAnimalModel[];
  const ALL_PRECEDENTS = Object.keys(FDA_PRECEDENT_LABELS) as FdaPrecedentStrength[];

  let loading = $state(false);
  let savingChain = $state(false);
  let evaluatingChain = $state(false);
  let savingPreclinical = $state(false);
  let error = $state<string | null>(null);

  let selectedLink = $state<TranslationalLink>('biomarker_to_clinical_surrogacy');
  let chainAudit = $state<TranslationalChainAudit | null>(null);
  let chainUpdatedAt = $state<string | null>(null);

  // Link 1
  let cminIc90 = $state('');
  let cminIc50 = $state('');
  let tissueKpuu = $state('');
  let requiresCns = $state(false);
  let link1Human = $state(false);
  let link1Notes = $state('');

  // Link 2
  let roPct = $state('');
  let roThresholdPct = $state('80');
  let directTissue = $state(false);
  let link2Human = $state(false);
  let link2Notes = $state('');

  // Link 3
  let pdBiomarkerName = $state('');
  let pdModulationPct = $state('');
  let pdThresholdPct = $state('50');
  let pdDoseResponse = $state(false);
  let pdStatSig = $state(false);
  let pdReproducible = $state(false);
  let link3Notes = $state('');

  // Link 4 & Surrogate Picker
  let surrogateQuery = $state('');
  let surrogateTa = $state<SurrogateTherapeuticArea | ''>('');
  let surrogates = $state<SurrogateCalibrationEntry[]>([]);
  let surrogatesLoading = $state(false);
  let selectedSurrogateId = $state<string>('');
  let rSquaredOverride = $state('');
  let fdaPrecedentOverride = $state<FdaPrecedentStrength | ''>('');
  let geneticCausal = $state(false);
  let link4Notes = $state('');

  // Preclinical Trap Rubric (collapsible)
  let preclinicalOpen = $state(false);
  let preclinicalAudit = $state<PreclinicalTrapAudit | null>(null);
  let preclinicalUpdatedAt = $state<string | null>(null);
  let studyLabel = $state('');
  let dosingRegimen = $state<PreclinicalDosingRegimen>('unknown');
  let aucMultiple = $state('');
  let animalModel = $state<PreclinicalAnimalModel>('unknown');
  let homologyPct = $state('');
  let crossReactivity = $state<'unknown' | 'yes' | 'no'>('unknown');
  let blinded = $state<'unknown' | 'yes' | 'no'>('unknown');
  let randomized = $state<'unknown' | 'yes' | 'no'>('unknown');
  let sampleSizePerArm = $state('');
  let powerCalc = $state<'unknown' | 'yes' | 'no'>('unknown');
  let vehicleArtifact = $state(false);
  let vehicleNotes = $state('');

  let lastProgramId: string | null = null;
  let loadSeq = 0;
  let searchTimer: ReturnType<typeof setTimeout> | null = null;

  function triToBool(v: 'unknown' | 'yes' | 'no'): boolean | null {
    if (v === 'yes') return true;
    if (v === 'no') return false;
    return null;
  }

  function boolToTri(v?: boolean | null): 'unknown' | 'yes' | 'no' {
    if (v === true) return 'yes';
    if (v === false) return 'no';
    return 'unknown';
  }

  function buildChainInput(): TranslationalChainInput {
    return {
      program_name: programName,
      link1_exposure: {
        cmin_u_over_ic90: optStr(cminIc90),
        cmin_u_over_ic50: optStr(cminIc50),
        tissue_kp_uu: optStr(tissueKpuu),
        requires_cns_penetration: requiresCns,
        measured_in_humans: link1Human,
        notes: link1Notes.trim(),
      },
      link2_target_engagement: {
        receptor_occupancy_pct: optStr(roPct),
        target_threshold_pct: optStr(roThresholdPct),
        direct_disease_tissue_assay: directTissue,
        measured_in_humans: link2Human,
        notes: link2Notes.trim(),
      },
      link3_pd_biomarker: {
        biomarker_name: pdBiomarkerName.trim(),
        observed_modulation_pct: optStr(pdModulationPct),
        meaningful_threshold_pct: optStr(pdThresholdPct),
        dose_response_confirmed: pdDoseResponse,
        placebo_adjusted_stat_sig: pdStatSig,
        assay_reproducible: pdReproducible,
        notes: link3Notes.trim(),
      },
      link4_surrogacy: {
        surrogate_id_or_name: optStr(selectedSurrogateId),
        r_squared_override: optStr(rSquaredOverride),
        fda_precedent_override: fdaPrecedentOverride || null,
        prior_class_biomarker_hits_with_clinical_miss: [],
        genetic_causal_validation: geneticCausal,
        notes: link4Notes.trim(),
      },
    };
  }

  function hydrateChain(inp: TranslationalChainInput) {
    cminIc90 = inp.link1_exposure.cmin_u_over_ic90 ?? '';
    cminIc50 = inp.link1_exposure.cmin_u_over_ic50 ?? '';
    tissueKpuu = inp.link1_exposure.tissue_kp_uu ?? '';
    requiresCns = inp.link1_exposure.requires_cns_penetration;
    link1Human = inp.link1_exposure.measured_in_humans;
    link1Notes = inp.link1_exposure.notes ?? '';

    roPct = inp.link2_target_engagement.receptor_occupancy_pct ?? '';
    roThresholdPct = inp.link2_target_engagement.target_threshold_pct ?? '80';
    directTissue = inp.link2_target_engagement.direct_disease_tissue_assay;
    link2Human = inp.link2_target_engagement.measured_in_humans;
    link2Notes = inp.link2_target_engagement.notes ?? '';

    pdBiomarkerName = inp.link3_pd_biomarker.biomarker_name ?? '';
    pdModulationPct = inp.link3_pd_biomarker.observed_modulation_pct ?? '';
    pdThresholdPct = inp.link3_pd_biomarker.meaningful_threshold_pct ?? '50';
    pdDoseResponse = inp.link3_pd_biomarker.dose_response_confirmed;
    pdStatSig = inp.link3_pd_biomarker.placebo_adjusted_stat_sig;
    pdReproducible = inp.link3_pd_biomarker.assay_reproducible;
    link3Notes = inp.link3_pd_biomarker.notes ?? '';

    selectedSurrogateId = inp.link4_surrogacy.surrogate_id_or_name ?? '';
    rSquaredOverride = inp.link4_surrogacy.r_squared_override ?? '';
    fdaPrecedentOverride = inp.link4_surrogacy.fda_precedent_override ?? '';
    geneticCausal = inp.link4_surrogacy.genetic_causal_validation;
    link4Notes = inp.link4_surrogacy.notes ?? '';
  }

  function buildPreclinicalInput(): PreclinicalStudyInput {
    const nVal = sampleSizePerArm.trim() ? Number.parseInt(sampleSizePerArm.trim(), 10) : null;
    return {
      study_label: studyLabel.trim() || `${programName} Pivotal Preclinical Study`,
      dosing_regimen: dosingRegimen,
      mouse_to_human_auc_multiple: optStr(aucMultiple),
      animal_model: animalModel,
      species_target_homology_pct: optStr(homologyPct),
      cross_reactivity_confirmed: triToBool(crossReactivity),
      blinded: triToBool(blinded),
      randomized: triToBool(randomized),
      sample_size_per_arm: Number.isFinite(nVal ?? NaN) ? nVal : null,
      power_calculation_reported: triToBool(powerCalc),
      vehicle_or_formulation_artifact: vehicleArtifact,
      vehicle_notes: vehicleNotes.trim(),
    };
  }

  function hydratePreclinical(inp: PreclinicalStudyInput) {
    studyLabel = inp.study_label ?? '';
    dosingRegimen = inp.dosing_regimen;
    aucMultiple = inp.mouse_to_human_auc_multiple ?? '';
    animalModel = inp.animal_model;
    homologyPct = inp.species_target_homology_pct ?? '';
    crossReactivity = boolToTri(inp.cross_reactivity_confirmed);
    blinded = boolToTri(inp.blinded);
    randomized = boolToTri(inp.randomized);
    sampleSizePerArm = inp.sample_size_per_arm != null ? String(inp.sample_size_per_arm) : '';
    powerCalc = boolToTri(inp.power_calculation_reported);
    vehicleArtifact = inp.vehicle_or_formulation_artifact;
    vehicleNotes = inp.vehicle_notes ?? '';
  }

  async function fetchSurrogates() {
    surrogatesLoading = true;
    try {
      const res = await translationalModalityApi.listSurrogates({
        ta: surrogateTa,
        q: surrogateQuery,
      });
      surrogates = res.surrogates;
    } catch {
      // keep existing list
    } finally {
      surrogatesLoading = false;
    }
  }

  function scheduleSurrogateSearch() {
    if (searchTimer) clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      void fetchSurrogates();
    }, 120);
  }

  function resetChainDefaults() {
    cminIc90 = '';
    cminIc50 = '';
    tissueKpuu = '';
    requiresCns = false;
    link1Human = false;
    link1Notes = '';

    roPct = '';
    roThresholdPct = '80';
    directTissue = false;
    link2Human = false;
    link2Notes = '';

    pdBiomarkerName = '';
    pdModulationPct = '';
    pdThresholdPct = '50';
    pdDoseResponse = false;
    pdStatSig = false;
    pdReproducible = false;
    link3Notes = '';

    selectedSurrogateId = '';
    rSquaredOverride = '';
    fdaPrecedentOverride = '';
    geneticCausal = false;
    link4Notes = '';
  }

  function resetPreclinicalDefaults() {
    studyLabel = '';
    dosingRegimen = 'unknown';
    aucMultiple = '';
    animalModel = 'unknown';
    homologyPct = '';
    crossReactivity = 'unknown';
    blinded = 'unknown';
    randomized = 'unknown';
    sampleSizePerArm = '';
    powerCalc = 'unknown';
    vehicleArtifact = false;
    vehicleNotes = '';
  }

  async function loadAll(id: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const [chainRes, preRes, surRes] = await Promise.all([
        translationalModalityApi.getProgramTranslationalChain(id),
        translationalModalityApi.getProgramPreclinicalAudit(id),
        translationalModalityApi.listSurrogates(),
      ]);
      if (seq !== loadSeq || id !== programId) return;
      surrogates = surRes.surrogates;
      chainUpdatedAt = chainRes.updated_at;
      if (chainRes.input) {
        hydrateChain(chainRes.input);
        chainAudit = chainRes.audit;
      } else {
        resetChainDefaults();
        const evaluated = await translationalModalityApi.evaluateSurrogacy(buildChainInput());
        if (seq !== loadSeq || id !== programId) return;
        chainAudit = evaluated;
      }
      preclinicalUpdatedAt = preRes.updated_at;
      if (preRes.input) {
        hydratePreclinical(preRes.input);
        preclinicalAudit = preRes.audit;
      } else {
        resetPreclinicalDefaults();
        preclinicalAudit = null;
      }
    } catch (e) {
      if (seq !== loadSeq || id !== programId) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load translational chain';
    } finally {
      if (seq === loadSeq && id === programId) loading = false;
    }
  }

  async function handleEvaluateChain() {
    evaluatingChain = true;
    error = null;
    try {
      chainAudit = await translationalModalityApi.evaluateSurrogacy(buildChainInput());
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Evaluation failed';
    } finally {
      evaluatingChain = false;
    }
  }

  async function handleSaveChain() {
    savingChain = true;
    error = null;
    try {
      const res = await translationalModalityApi.putProgramTranslationalChain(programId, buildChainInput());
      chainAudit = res.audit;
      chainUpdatedAt = res.updated_at;
      onToast?.('Translational chain audit saved');
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Failed to save translational chain';
    } finally {
      savingChain = false;
    }
  }

  async function handleSavePreclinical() {
    savingPreclinical = true;
    error = null;
    try {
      const res = await translationalModalityApi.putProgramPreclinicalAudit(programId, buildPreclinicalInput());
      preclinicalAudit = res.audit;
      preclinicalUpdatedAt = res.updated_at;
      onToast?.('Preclinical study rubric saved');
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Failed to save preclinical audit';
    } finally {
      savingPreclinical = false;
    }
  }

  function selectSurrogate(entry: SurrogateCalibrationEntry) {
    selectedSurrogateId = entry.id;
    if (!pdBiomarkerName.trim()) {
      pdBiomarkerName = entry.biomarker_name;
    }
    void handleEvaluateChain();
  }

  $effect(() => {
    const id = programId;
    if (id !== lastProgramId) {
      lastProgramId = id;
      void loadAll(id);
    }
  });

  let selectedSurrogate = $derived(
    surrogates.find(
      (s) =>
        s.id === selectedSurrogateId ||
        s.id === chainAudit?.resolved_surrogate_id,
    ) ?? null,
  );

  let priorMissAlert = $derived(
    chainAudit?.alerts.find((a) => a.kind === 'prior_biomarker_hit_clinical_miss') ?? null,
  );

  function statusPillClass(status: LinkStatus): string {
    if (status === 'strong') return 'up';
    if (status === 'moderate') return 'accent';
    if (status === 'weak') return 'warn';
    if (status === 'broken') return 'down';
    return '';
  }

  function tierPillClass(tier: string): string {
    if (tier === 'high') return 'up';
    if (tier === 'moderate') return 'accent';
    if (tier === 'low') return 'warn';
    return 'down';
  }

  function precedentPillClass(p: FdaPrecedentStrength): string {
    if (p === 'validated') return 'up';
    if (p === 'reasonably_likely') return 'accent';
    if (p === 'exploratory') return 'warn';
    return 'down';
  }
</script>

<div class="p9b-panel">
  <div class="p9b-header-bar">
    <div class="p9b-title-group">
      <h4 class="p9b-title">4-Link Translational Chain &amp; Surrogacy</h4>
      {#if chainAudit}
        <span class="p9b-pill {tierPillClass(chainAudit.overall_tier)}">
          {CONFIDENCE_TIER_LABELS[chainAudit.overall_tier]}
        </span>
        <span class="p9b-pill mono">
          Score {Number(chainAudit.overall_confidence_score).toFixed(0)}/100
        </span>
      {/if}
    </div>
    <div class="p9b-actions">
      {#if chainUpdatedAt}
        <span class="p9b-subtitle">Saved {chainUpdatedAt.slice(0, 10)}</span>
      {/if}
      <button type="button" class="btn sm" disabled={evaluatingChain || loading} onclick={handleEvaluateChain}>
        {evaluatingChain ? 'Scoring…' : 'Evaluate'}
      </button>
      <button type="button" class="btn sm primary" disabled={savingChain || loading} onclick={handleSaveChain}>
        {savingChain ? 'Saving…' : 'Save Chain'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="p9b-banner critical">
      <div class="p9b-banner-body">{error}</div>
    </div>
  {/if}

  <!-- Prior Biomarker Hit / Clinical Miss Alert Banner -->
  {#if priorMissAlert}
    <div class="p9b-banner critical">
      <div class="p9b-banner-title">Prior Biomarker Hit / Clinical Miss — {priorMissAlert.title}</div>
      <div class="p9b-banner-body">{priorMissAlert.detail}</div>
    </div>
  {:else if selectedSurrogate && selectedSurrogate.historical_class_misses.length > 0}
    <div class="p9b-banner critical">
      <div class="p9b-banner-title">
        Prior Biomarker Hit / Clinical Miss ({selectedSurrogate.historical_class_misses.length} historical case{selectedSurrogate.historical_class_misses.length === 1 ? '' : 's'})
      </div>
      <div class="p9b-banner-body">
        {#each selectedSurrogate.historical_class_misses.slice(0, 2) as miss, i (i)}
          <div>
            <strong>{miss.drug_or_class}{miss.year ? ` (${miss.year})` : ''}:</strong>
            {miss.biomarker_outcome} → {miss.clinical_outcome}
          </div>
        {/each}
      </div>
    </div>
  {/if}

  <!-- 4-Node Horizontal Translational Chain Strip -->
  {#if chainAudit}
    <div class="p9b-chain-strip">
      {#each chainAudit.links as node (node.link)}
        {@const isWeakest = chainAudit.weakest_link === node.link}
        <button
          type="button"
          class="p9b-chain-node"
          class:selected={selectedLink === node.link}
          class:weakest={isWeakest}
          onclick={() => (selectedLink = node.link)}
        >
          <div class="p9b-chain-node-top">
            <span class="p9b-chain-node-name">{TRANSLATIONAL_LINK_SHORT_LABELS[node.link]}</span>
            <span class="p9b-pill {statusPillClass(node.status)}">{node.status}</span>
          </div>
          <div class="p9b-chain-node-top">
            <span class="p9b-chain-node-score">{Number(node.score).toFixed(0)}</span>
            {#if isWeakest}
              <span class="p9b-pill down">Weakest Link</span>
            {/if}
          </div>
          <div class="p9b-chain-node-summary">{node.evidence_summary}</div>
        </button>
      {/each}
    </div>
  {/if}

  <!-- Active Link Input Editor -->
  <div class="p9b-card">
    <div class="p9b-card-head">
      <span class="p9b-card-title">{TRANSLATIONAL_LINK_SHORT_LABELS[selectedLink]} Evidence</span>
      <span class="p9b-subtitle">Click any link node above to inspect or edit</span>
    </div>

    {#if selectedLink === 'free_drug_exposure'}
      <div class="p9b-form-grid">
        <div class="p9b-field">
          <label for="p9b-l1-ic90">Cmin,u / IC90</label>
          <input id="p9b-l1-ic90" class="mono" type="text" placeholder="e.g. 2.5" bind:value={cminIc90} />
        </div>
        <div class="p9b-field">
          <label for="p9b-l1-ic50">Cmin,u / IC50</label>
          <input id="p9b-l1-ic50" class="mono" type="text" placeholder="e.g. 8.0" bind:value={cminIc50} />
        </div>
        <div class="p9b-field">
          <label for="p9b-l1-kpuu">Tissue Kp,uu</label>
          <input id="p9b-l1-kpuu" class="mono" type="text" placeholder="e.g. 0.45" bind:value={tissueKpuu} />
        </div>
      </div>
      <div class="p9b-check-row">
        <label class="p9b-check"><input type="checkbox" bind:checked={requiresCns} /> Requires CNS penetration</label>
        <label class="p9b-check"><input type="checkbox" bind:checked={link1Human} /> Measured in humans</label>
      </div>
    {:else if selectedLink === 'target_engagement'}
      <div class="p9b-form-grid">
        <div class="p9b-field">
          <label for="p9b-l2-ro">Observed RO / TE (%)</label>
          <input id="p9b-l2-ro" class="mono" type="text" placeholder="e.g. 85" bind:value={roPct} />
        </div>
        <div class="p9b-field">
          <label for="p9b-l2-thr">Target Threshold (%)</label>
          <input id="p9b-l2-thr" class="mono" type="text" placeholder="80" bind:value={roThresholdPct} />
        </div>
      </div>
      <div class="p9b-check-row">
        <label class="p9b-check"><input type="checkbox" bind:checked={directTissue} /> Direct disease-tissue assay (biopsy/PET/CSF)</label>
        <label class="p9b-check"><input type="checkbox" bind:checked={link2Human} /> Measured in humans</label>
      </div>
    {:else if selectedLink === 'pd_biomarker_modulation'}
      <div class="p9b-form-grid">
        <div class="p9b-field">
          <label for="p9b-l3-name">PD Biomarker</label>
          <input id="p9b-l3-name" type="text" placeholder="e.g. pERK, HbA1c, NfL" bind:value={pdBiomarkerName} />
        </div>
        <div class="p9b-field">
          <label for="p9b-l3-mod">Observed Modulation (%)</label>
          <input id="p9b-l3-mod" class="mono" type="text" placeholder="e.g. 72" bind:value={pdModulationPct} />
        </div>
        <div class="p9b-field">
          <label for="p9b-l3-thr">Meaningful Threshold (%)</label>
          <input id="p9b-l3-thr" class="mono" type="text" placeholder="50" bind:value={pdThresholdPct} />
        </div>
      </div>
      <div class="p9b-check-row">
        <label class="p9b-check"><input type="checkbox" bind:checked={pdDoseResponse} /> Dose-response confirmed</label>
        <label class="p9b-check"><input type="checkbox" bind:checked={pdStatSig} /> Placebo-adjusted stat. sig.</label>
        <label class="p9b-check"><input type="checkbox" bind:checked={pdReproducible} /> Assay reproducible</label>
      </div>
    {:else}
      <!-- Link 4: Searchable Canonical Surrogate Picker -->
      <div class="p9b-form-grid">
        <div class="p9b-field">
          <label for="p9b-sur-q">Search Canonical Surrogates</label>
          <input
            id="p9b-sur-q"
            type="text"
            placeholder="e.g. amyloid, LDL, pCR, MASH, NfL…"
            bind:value={surrogateQuery}
            oninput={scheduleSurrogateSearch}
          />
        </div>
        <div class="p9b-field">
          <label for="p9b-sur-ta">Therapeutic Area</label>
          <select id="p9b-sur-ta" bind:value={surrogateTa} onchange={() => void fetchSurrogates()}>
            <option value="">All Therapeutic Areas</option>
            {#each ALL_SURROGATE_TAS as ta (ta)}
              <option value={ta}>{SURROGATE_TA_LABELS[ta]}</option>
            {/each}
          </select>
        </div>
        <div class="p9b-field">
          <label for="p9b-l4-r2">R² Override (optional)</label>
          <input id="p9b-l4-r2" class="mono" type="text" placeholder="0.00–1.00" bind:value={rSquaredOverride} />
        </div>
        <div class="p9b-field">
          <label for="p9b-l4-fda">FDA Precedent Override</label>
          <select id="p9b-l4-fda" bind:value={fdaPrecedentOverride}>
            <option value="">Use Registry Default</option>
            {#each ALL_PRECEDENTS as p (p)}
              <option value={p}>{FDA_PRECEDENT_LABELS[p]}</option>
            {/each}
          </select>
        </div>
      </div>

      <div class="p9b-check-row">
        <label class="p9b-check"><input type="checkbox" bind:checked={geneticCausal} /> Human genetics / MR causal validation</label>
      </div>

      <div class="p9b-surrogate-list">
        {#if surrogatesLoading}
          <div class="p9b-muted">Searching surrogate registry…</div>
        {:else if surrogates.length === 0}
          <div class="p9b-muted">No matching surrogates in registry.</div>
        {:else}
          {#each surrogates as entry (entry.id)}
            <button
              type="button"
              class="p9b-surrogate-item"
              class:active={selectedSurrogateId === entry.id}
              onclick={() => selectSurrogate(entry)}
            >
              <div class="p9b-surrogate-row">
                <strong style="font-size: 12px;">{entry.biomarker_name}</strong>
                <div style="display: flex; gap: 5px; flex-wrap: wrap;">
                  <span class="p9b-pill mono">R² {Number(entry.r_squared_to_clinical).toFixed(2)}</span>
                  <span class="p9b-pill {precedentPillClass(entry.fda_precedent_strength)}">
                    {FDA_PRECEDENT_LABELS[entry.fda_precedent_strength]}
                  </span>
                  {#if entry.historical_class_misses.length > 0}
                    <span class="p9b-pill down">
                      {entry.historical_class_misses.length} Prior Miss{entry.historical_class_misses.length === 1 ? '' : 'es'}
                    </span>
                  {/if}
                </div>
              </div>
              <div class="p9b-muted">
                {entry.indication_context} → <strong>{entry.clinical_endpoint}</strong>
              </div>
            </button>
          {/each}
        {/if}
      </div>
    {/if}
  </div>

  <!-- Other Chain Alerts -->
  {#if chainAudit && chainAudit.alerts.filter((a) => a.kind !== 'prior_biomarker_hit_clinical_miss').length > 0}
    <div class="p9b-list">
      {#each chainAudit.alerts.filter((a) => a.kind !== 'prior_biomarker_hit_clinical_miss') as alert, i (i)}
        <div class="p9b-banner {alert.severity === 'critical' ? 'critical' : ''}">
          <div class="p9b-banner-title">{alert.title}</div>
          <div class="p9b-banner-body">{alert.detail}</div>
        </div>
      {/each}
    </div>
  {/if}

  <!-- Collapsible Preclinical Study Trap Rubric -->
  <div>
    <button
      type="button"
      class="p9b-disclosure-btn"
      onclick={() => (preclinicalOpen = !preclinicalOpen)}
    >
      <div class="p9b-title-group">
        <span class="p9b-mono">{preclinicalOpen ? '▾' : '▸'}</span>
        <span class="p9b-card-title">Preclinical Study Trap Rubric</span>
        {#if preclinicalAudit}
          <span class="p9b-pill mono">
            {Number(preclinicalAudit.rubric_score).toFixed(0)}/100
          </span>
          <span class="p9b-pill {tierPillClass(preclinicalAudit.translatability_tier)}">
            {PRECLINICAL_TIER_LABELS[preclinicalAudit.translatability_tier]}
          </span>
          {#if preclinicalAudit.red_flags.length > 0}
            <span class="p9b-pill down">
              {preclinicalAudit.red_flags.length} Red Flag{preclinicalAudit.red_flags.length === 1 ? '' : 's'}
            </span>
          {/if}
        {:else}
          <span class="p9b-subtitle">Unscored</span>
        {/if}
      </div>
      {#if preclinicalUpdatedAt}
        <span class="p9b-subtitle">Saved {preclinicalUpdatedAt.slice(0, 10)}</span>
      {/if}
    </button>

    {#if preclinicalOpen}
      <div class="p9b-card" style="margin-top: 8px;">
        <div class="p9b-form-grid">
          <div class="p9b-field">
            <label for="p9b-pre-label">Study Label</label>
            <input id="p9b-pre-label" type="text" placeholder="e.g. Mouse Xenograft PoC" bind:value={studyLabel} />
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-dose">Dosing Regimen</label>
            <select id="p9b-pre-dose" bind:value={dosingRegimen}>
              {#each ALL_DOSING as d (d)}
                <option value={d}>{PRECLINICAL_DOSING_LABELS[d]}</option>
              {/each}
            </select>
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-model">Animal Model</label>
            <select id="p9b-pre-model" bind:value={animalModel}>
              {#each ALL_MODELS as m (m)}
                <option value={m}>{PRECLINICAL_MODEL_LABELS[m]}</option>
              {/each}
            </select>
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-auc">Mouse/Human AUC Multiple</label>
            <input id="p9b-pre-auc" class="mono" type="text" placeholder="e.g. 12" bind:value={aucMultiple} />
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-hom">Target Homology (%)</label>
            <input id="p9b-pre-hom" class="mono" type="text" placeholder="e.g. 92" bind:value={homologyPct} />
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-n">Sample Size / Arm (n)</label>
            <input id="p9b-pre-n" class="mono" type="text" placeholder="e.g. 10" bind:value={sampleSizePerArm} />
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-xr">Cross-Reactivity Confirmed</label>
            <select id="p9b-pre-xr" bind:value={crossReactivity}>
              <option value="unknown">Unknown</option>
              <option value="yes">Yes</option>
              <option value="no">No</option>
            </select>
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-blind">Blinded</label>
            <select id="p9b-pre-blind" bind:value={blinded}>
              <option value="unknown">Unknown</option>
              <option value="yes">Yes</option>
              <option value="no">No</option>
            </select>
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-rand">Randomized</label>
            <select id="p9b-pre-rand" bind:value={randomized}>
              <option value="unknown">Unknown</option>
              <option value="yes">Yes</option>
              <option value="no">No</option>
            </select>
          </div>
          <div class="p9b-field">
            <label for="p9b-pre-pwr">Power Calc Reported</label>
            <select id="p9b-pre-pwr" bind:value={powerCalc}>
              <option value="unknown">Unknown</option>
              <option value="yes">Yes</option>
              <option value="no">No</option>
            </select>
          </div>
        </div>

        <div class="p9b-check-row">
          <label class="p9b-check">
            <input type="checkbox" bind:checked={vehicleArtifact} />
            Vehicle / formulation artifact suspected
          </label>
          <button
            type="button"
            class="btn sm primary"
            style="margin-left: auto;"
            disabled={savingPreclinical}
            onclick={handleSavePreclinical}
          >
            {savingPreclinical ? 'Scoring…' : 'Score & Save Preclinical Audit'}
          </button>
        </div>

        {#if preclinicalAudit && preclinicalAudit.red_flags.length > 0}
          <div class="p9b-list">
            {#each preclinicalAudit.red_flags as flag, i (i)}
              <div class="p9b-item-card {flag.severity === 'critical' ? 'kill-switch' : 'warn-accent'}">
                <div class="p9b-surrogate-row">
                  <strong style="font-size: 12px;">{flag.title}</strong>
                  <span class="p9b-pill {flag.severity === 'critical' ? 'down' : 'warn'}">
                    {flag.severity}
                  </span>
                </div>
                <div class="p9b-muted">{flag.detail}</div>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </div>
</div>
