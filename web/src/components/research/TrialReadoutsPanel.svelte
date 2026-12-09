<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import { forensicsApi } from '../../lib/forensicsApi';
  import type {
    ControlStressTestVerdict,
    CuratedControlBenchmark,
    TrialSafetyForensicsResponse,
  } from '../../lib/forensicsTypes';
  import { researchApi } from '../../lib/researchApi';
  import type {
    ClinicalTrial,
    ReadoutAnalysisPopulation,
    ReadoutArmResult,
    ReadoutEndpointType,
    ReadoutSource,
    TrialReadout,
  } from '../../lib/researchTypes';

  let {
    trial,
    onReadoutsChanged,
    onToast,
  }: {
    trial: ClinicalTrial;
    onReadoutsChanged?: (count: number) => void;
    onToast?: (msg: string) => void;
  } = $props();

  let readouts = $state<TrialReadout[]>([]);
  let loading = $state(false);
  let importing = $state(false);
  let saving = $state(false);
  let deletingId = $state<string | null>(null);
  let error = $state<string | null>(null);

  let lastTrialId: string | null = null;
  let loadSeq = 0;

  // Phase 8B: Safety forensics & curated control stress-test state
  let safetyForensics = $state<TrialSafetyForensicsResponse | null>(null);
  let forensicsSeq = 0;
  let stressOpen = $state(false);
  let pinFormOpen = $state(false);
  let savingBm = $state(false);
  let deletingBmId = $state<string | null>(null);
  let bmError = $state<string | null>(null);

  let bmLabel = $state('');
  let bmSource = $state('');
  let bmEndpoint = $state('');
  let bmTimepoint = $state('');
  let bmLine = $state('');
  let bmControlVal = $state('');
  let bmControlSd = $state('');
  let bmControlN = $state('');
  let bmIsBinary = $state(true);
  let bmHigherBetter = $state(true);

  // Form state (create or edit)
  let formOpen = $state(false);
  let editingId = $state<string | null>(null);
  let fTitle = $state('');
  let fDate = $state('');
  let fSource = $state<ReadoutSource>('press_release');
  let fSourceUrl = $state('');
  let fIsInterim = $state(false);
  let fEndpointName = $state('');
  let fEndpointType = $state<ReadoutEndpointType>('binary');
  let fPopulation = $state<ReadoutAnalysisPopulation>('itt');
  let fEffectLabel = $state('');
  let fHr = $state('');
  let fCiLo = $state('');
  let fCiHi = $state('');
  let fPVal = $state('');
  let fPNominal = $state(false);
  let fAlpha = $state('0.05');
  let fMultAdj = $state(true);
  let fEpMet = $state<'unset' | 'yes' | 'no'>('unset');
  let fNotes = $state('');
  let fArms = $state<ReadoutArmResult[]>([]);

  function emptyArm(isControl = false): ReadoutArmResult {
    return {
      arm_name: isControl ? 'Placebo / Control' : 'Active Arm',
      is_control: isControl,
      enrolled_n: null,
      analyzed_n: null,
      discontinued_n: null,
      responder_n: null,
      response_rate_pct: null,
      mean_change: null,
      sd: null,
      median_tte_months: null,
      sae_rate_pct: null,
      ae_discontinuation_pct: null,
    };
  }

  async function loadReadouts(trialId: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await researchApi.listTrialReadouts(trialId);
      if (seq !== loadSeq || trialId !== trial.id) return;
      readouts = res.readouts;
    } catch (e) {
      if (seq !== loadSeq || trialId !== trial.id) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load trial readouts';
    } finally {
      if (seq === loadSeq && trialId === trial.id) {
        loading = false;
      }
    }
  }

  async function loadSafetyForensics(trialId: string) {
    const seq = ++forensicsSeq;
    try {
      const res = await forensicsApi.getTrialSafetyForensics(trialId);
      if (seq !== forensicsSeq || trialId !== trial.id) return;
      safetyForensics = res;
      if (res.control_stress_tests.some((t) => t.flips_significance)) {
        stressOpen = true;
      }
    } catch {
      if (seq !== forensicsSeq || trialId !== trial.id) return;
      safetyForensics = null;
    }
  }

  $effect(() => {
    const id = trial.id;
    if (id !== lastTrialId) {
      lastTrialId = id;
      formOpen = false;
      editingId = null;
      readouts = [];
      error = null;
      safetyForensics = null;
      stressOpen = false;
      pinFormOpen = false;
      bmError = null;
      void loadReadouts(id);
      void loadSafetyForensics(id);
    }
  });

  function openNewForm() {
    editingId = null;
    fTitle = `${trial.nct_id} Top-Line Readout`;
    fDate = new Date().toISOString().slice(0, 10);
    fSource = 'press_release';
    fSourceUrl = '';
    fIsInterim = false;
    fEndpointName = trial.protocol?.primary_outcomes?.[0]?.measure ?? '';
    fEndpointType = 'binary';
    fPopulation = 'itt';
    fEffectLabel = '';
    fHr = '';
    fCiLo = '';
    fCiHi = '';
    fPVal = '';
    fPNominal = false;
    fAlpha = '0.05';
    fMultAdj = true;
    fEpMet = 'unset';
    fNotes = '';
    fArms = [emptyArm(false), emptyArm(true)];
    formOpen = true;
  }

  function openEditForm(r: TrialReadout) {
    editingId = r.id;
    fTitle = r.title;
    fDate = r.readout_date ?? '';
    fSource = r.source;
    fSourceUrl = r.source_url ?? '';
    fIsInterim = r.is_interim;
    fEndpointName = r.primary_endpoint_name;
    fEndpointType = r.endpoint_type;
    fPopulation = r.analysis_population;
    fEffectLabel = r.effect_size_label;
    fHr = r.hazard_ratio ?? '';
    fCiLo = r.ci_lower ?? '';
    fCiHi = r.ci_upper ?? '';
    fPVal = r.p_value ?? '';
    fPNominal = r.p_value_is_nominal;
    fAlpha = r.alpha_threshold ?? '0.05';
    fMultAdj = r.multiplicity_adjusted;
    fEpMet = r.primary_endpoint_met === true ? 'yes' : r.primary_endpoint_met === false ? 'no' : 'unset';
    fNotes = r.raw_notes;
    fArms = r.arms.map((a) => ({ ...a }));
    formOpen = true;
  }

  async function handleImportCtGov() {
    importing = true;
    error = null;
    try {
      const res = await researchApi.importCtGovReadouts(trial.id);
      readouts = res.readouts;
      onReadoutsChanged?.(readouts.length);
      void loadSafetyForensics(trial.id);
      if (res.imported > 0) {
        onToast?.(`Imported ${res.imported} CT.gov result readout(s)`);
      } else if (res.readouts.length > 0) {
        onToast?.('Refreshed CT.gov resultsSection readouts');
      } else {
        onToast?.('No structured results posted on ClinicalTrials.gov yet');
      }
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Failed to import CT.gov results';
    } finally {
      importing = false;
    }
  }

  function parseOptNonNegInt(
    raw: number | string | null | undefined,
    label: string,
  ): number | null {
    if (raw === null || raw === undefined || String(raw).trim() === '') return null;
    const n = Number(raw);
    if (!Number.isFinite(n) || !Number.isInteger(n) || n < 0) {
      throw new Error(`${label} must be a non-negative whole number`);
    }
    return n;
  }

  function parseOptDecStr(
    raw: string | number | null | undefined,
    label: string,
    stripPercent = false,
  ): string | null {
    if (raw === null || raw === undefined) return null;
    let s = String(raw).trim();
    if (stripPercent && s.endsWith('%')) {
      s = s.slice(0, -1).trim();
    }
    if (!s) return null;
    if (!/^[+-]?(\d+(\.\d+)?|\.\d+)$/.test(s)) {
      throw new Error(`${label} must be a valid decimal number (got "${raw}")`);
    }
    return s;
  }

  function cleanArms(raw: ReadoutArmResult[]): ReadoutArmResult[] {
    return raw
      .filter((a) => a.arm_name.trim().length > 0)
      .map((a) => {
        const name = a.arm_name.trim();
        return {
          arm_name: name,
          is_control: !!a.is_control,
          enrolled_n: parseOptNonNegInt(a.enrolled_n, `${name} Enrolled N`),
          analyzed_n: parseOptNonNegInt(a.analyzed_n, `${name} Analyzed N`),
          discontinued_n: parseOptNonNegInt(a.discontinued_n, `${name} Dropouts`),
          responder_n: parseOptNonNegInt(a.responder_n, `${name} Events / Responders N`),
          response_rate_pct: parseOptDecStr(a.response_rate_pct, `${name} Resp %`, true),
          mean_change: parseOptDecStr(a.mean_change, `${name} Mean Δ`),
          sd: parseOptDecStr(a.sd, `${name} SD`),
          median_tte_months: parseOptDecStr(a.median_tte_months, `${name} Median mo`),
          sae_rate_pct: parseOptDecStr(a.sae_rate_pct, `${name} SAE %`, true),
          ae_discontinuation_pct: parseOptDecStr(
            a.ae_discontinuation_pct,
            `${name} AE Discont %`,
            true,
          ),
        };
      });
  }

  function isSafeHttpUrl(url?: string | null): boolean {
    return !!url && /^https?:\/\//i.test(url.trim());
  }

  async function handleSave(e: SubmitEvent) {
    e.preventDefault();
    if (!fTitle.trim()) return;
    saving = true;
    error = null;
    try {
      const trimmedUrl = fSourceUrl.trim();
      if (trimmedUrl && !isSafeHttpUrl(trimmedUrl)) {
        throw new Error('Source URL must start with http:// or https://');
      }
      const arms = cleanArms(fArms);
      const payload = {
        title: fTitle.trim(),
        readout_date: fDate.trim() || null,
        source: fSource,
        source_url: trimmedUrl || null,
        is_interim: fIsInterim,
        primary_endpoint_name: fEndpointName.trim(),
        endpoint_type: fEndpointType,
        analysis_population: fPopulation,
        effect_size_label: fEffectLabel.trim(),
        hazard_ratio: fEndpointType === 'time_to_event' ? fHr.trim() || null : null,
        ci_lower: fCiLo.trim() || null,
        ci_upper: fCiHi.trim() || null,
        p_value: fPVal.trim() || null,
        p_value_is_nominal: fPNominal,
        alpha_threshold: fAlpha.trim() || null,
        multiplicity_adjusted: fMultAdj,
        primary_endpoint_met: fEpMet === 'yes' ? true : fEpMet === 'no' ? false : null,
        arms,
        raw_notes: fNotes.trim(),
      };
      if (editingId) {
        const updated = await researchApi.updateTrialReadout(editingId, payload);
        readouts = readouts.map((r) => (r.id === updated.id ? updated : r));
        onReadoutsChanged?.(readouts.length);
        onToast?.('Readout updated & re-audited');
      } else {
        const created = await researchApi.createTrialReadout(trial.id, payload);
        readouts = [created, ...readouts];
        onReadoutsChanged?.(readouts.length);
        onToast?.('Readout logged & audited');
      }
      formOpen = false;
      editingId = null;
      void loadSafetyForensics(trial.id);
    } catch (err) {
      error =
        err instanceof ApiClientError
          ? err.message
          : err instanceof Error
            ? err.message
            : 'Failed to save readout';
    } finally {
      saving = false;
    }
  }

  async function handleDelete(r: TrialReadout) {
    if (deletingId) return;
    if (!confirm(`Delete readout "${r.title}"? This will also recalculate Evidence PoS.`)) {
      return;
    }
    deletingId = r.id;
    error = null;
    try {
      await researchApi.deleteTrialReadout(r.id);
      readouts = readouts.filter((item) => item.id !== r.id);
      if (editingId === r.id) {
        formOpen = false;
        editingId = null;
      }
      onReadoutsChanged?.(readouts.length);
      onToast?.('Readout deleted');
      void loadSafetyForensics(trial.id);
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to delete readout';
    } finally {
      deletingId = null;
    }
  }

  function gradeClass(grade: string): string {
    return `g-${grade.toLowerCase()}`;
  }

  function verdictTone(verdict: string): string {
    if (verdict.includes('Robust')) return 'good';
    if (verdict.includes('Failed') || verdict.includes('Nominal')) return 'bad';
    if (verdict.includes('Borderline') || verdict.includes('Unverified')) return 'warn';
    return '';
  }

  function sourceLabel(s: ReadoutSource): string {
    switch (s) {
      case 'ctgov_results':
        return 'CT.gov Results';
      case 'press_release':
        return 'Press Release';
      case 'conference_poster':
        return 'Poster / Abstract';
      case 'publication':
        return 'Publication';
      default:
        return 'Manual';
    }
  }

  function popLabel(p: ReadoutAnalysisPopulation): string {
    switch (p) {
      case 'itt':
        return 'ITT';
      case 'mitt':
        return 'mITT';
      case 'per_protocol':
        return 'Per-Protocol';
      case 'post_hoc_subgroup':
        return 'Post-Hoc Subgroup';
      default:
        return 'Pop. Unspecified';
    }
  }

  const effectiveProgramId = $derived(safetyForensics?.program_id ?? trial.program_id ?? null);

  const hasSafetyForensicsContent = $derived.by(() => {
    const sf = safetyForensics;
    if (!sf) return false;
    return (
      sf.arms.length > 0 ||
      sf.flags.length > 0 ||
      sf.overlapping_organs.length > 0 ||
      sf.faers_top_reactions.length > 0
    );
  });

  const hasStressSection = $derived.by(() => {
    const sf = safetyForensics;
    if (!sf) return false;
    return (
      sf.control_stress_tests.length > 0 ||
      sf.curated_benchmarks.length > 0 ||
      Boolean(effectiveProgramId)
    );
  });

  function fmtPctOpt(raw: string | null | undefined): string {
    if (raw === null || raw === undefined || raw === '') return '—';
    const n = Number(raw);
    return Number.isFinite(n) ? `${n.toFixed(1)}%` : '—';
  }

  function fmtSigned(raw: string | null | undefined): string {
    if (raw === null || raw === undefined || raw === '') return '—';
    const n = Number(raw);
    if (!Number.isFinite(n)) return raw;
    const sign = n > 0 ? '+' : '';
    return `${sign}${n.toFixed(1)}`;
  }

  function stressVerdictLabel(verdict: ControlStressTestVerdict): string {
    switch (verdict) {
      case 'holds':
        return 'Holds';
      case 'weakens':
        return 'Weakens';
      case 'flips_negative':
        return 'Flips neg.';
      default:
        return 'Insufficient';
    }
  }

  function openPinBenchmarkForm() {
    stressOpen = true;
    bmError = null;
    bmLabel = '';
    bmSource = '';
    bmEndpoint =
      readouts[0]?.primary_endpoint_name ||
      trial.protocol?.primary_outcomes?.[0]?.measure ||
      '';
    bmTimepoint = '';
    bmLine = '';
    bmControlVal = '';
    bmControlSd = '';
    bmControlN = '';
    bmIsBinary = readouts[0]?.endpoint_type !== 'continuous';
    bmHigherBetter = true;
    pinFormOpen = true;
  }

  async function handlePinBenchmark(e: SubmitEvent) {
    e.preventDefault();
    if (!effectiveProgramId || savingBm) return;
    bmError = null;
    savingBm = true;
    try {
      const controlVal = parseOptDecStr(bmControlVal, 'Control rate/mean', true);
      if (!controlVal) throw new Error('Control rate or mean is required');
      const controlN = parseOptNonNegInt(bmControlN, 'Control N');
      if (!controlN || controlN <= 0) throw new Error('Control N must be > 0');
      const controlSd = bmIsBinary ? null : parseOptDecStr(bmControlSd, 'Control SD');
      const timepointWeeks = parseOptNonNegInt(bmTimepoint, 'Timepoint (weeks)');

      await forensicsApi.createProgramControlBenchmark(effectiveProgramId, {
        label: bmLabel.trim(),
        source_citation: bmSource.trim(),
        endpoint_name: bmEndpoint.trim(),
        timepoint_weeks: timepointWeeks,
        line_of_therapy: bmLine.trim() || null,
        control_rate_or_mean: controlVal,
        control_sd: controlSd,
        control_n: controlN,
        is_binary_rate: bmIsBinary,
        higher_is_better: bmHigherBetter,
      });
      pinFormOpen = false;
      await loadSafetyForensics(trial.id);
      onToast?.('Pinned historical control benchmark');
    } catch (err) {
      bmError =
        err instanceof ApiClientError
          ? err.message
          : err instanceof Error
            ? err.message
            : 'Failed to save benchmark';
    } finally {
      savingBm = false;
    }
  }

  async function handleDeleteBenchmark(bm: CuratedControlBenchmark) {
    if (!effectiveProgramId || deletingBmId) return;
    deletingBmId = bm.id;
    bmError = null;
    try {
      await forensicsApi.deleteProgramControlBenchmark(effectiveProgramId, bm.id);
      await loadSafetyForensics(trial.id);
      onToast?.(`Removed benchmark "${bm.label}"`);
    } catch (err) {
      bmError = err instanceof ApiClientError ? err.message : 'Failed to delete benchmark';
    } finally {
      deletingBmId = null;
    }
  }
</script>

<div class="ce-toolbar">
  <div>
    <div class="micro-label">Statistical Readout Auditor</div>
    <div class="field-hint">
      Import CT.gov <code>resultsSection</code> or log PR/poster numbers for power/MDE checks &amp; PR spin linting.
    </div>
  </div>
  <div class="ce-toolbar-actions">
    <button
      type="button"
      class="btn sm"
      disabled={importing}
      onclick={handleImportCtGov}
    >
      {importing ? 'Importing…' : trial.protocol?.has_results ? 'Import CT.gov Results' : 'Check CT.gov Results'}
    </button>
    <button
      type="button"
      class="btn sm btn-primary"
      onclick={() => (formOpen ? (formOpen = false) : openNewForm())}
    >
      {formOpen ? 'Cancel' : '+ Log Readout / PR'}
    </button>
  </div>
</div>

{#if error}
  <div class="ce-flag critical" style="margin-bottom: 10px;">
    <div class="ce-flag-detail">{error}</div>
  </div>
{/if}

{#if formOpen}
  <form class="ce-card" onsubmit={handleSave}>
    <div class="ce-card-title" style="margin-bottom: 8px;">
      {editingId ? 'Edit Trial Readout' : 'Log Structured Readout (PR / Poster / Paper)'}
    </div>
    <div class="ce-form-grid">
      <label class="field">
        <span>Title *</span>
        <input class="input" type="text" required bind:value={fTitle} placeholder="e.g. Phase 2b Top-Line PR" />
      </label>
      <label class="field">
        <span>Readout Date</span>
        <input class="input" type="date" bind:value={fDate} />
      </label>
      <label class="field">
        <span>Source</span>
        <select class="input" bind:value={fSource}>
          <option value="press_release">Press Release</option>
          <option value="conference_poster">Conference Poster</option>
          <option value="publication">Peer-Reviewed Paper</option>
          <option value="ctgov_results">CT.gov Results</option>
          <option value="manual">Manual</option>
        </select>
      </label>
      <label class="field">
        <span>Endpoint Type</span>
        <select class="input" bind:value={fEndpointType}>
          <option value="binary">Binary / Proportion (%)</option>
          <option value="continuous">Continuous Mean ± SD</option>
          <option value="time_to_event">Time-to-Event (HR)</option>
          <option value="other">Other</option>
        </select>
      </label>
      <label class="field">
        <span>Analysis Population</span>
        <select class="input" bind:value={fPopulation}>
          <option value="itt">Intent-to-Treat (ITT)</option>
          <option value="mitt">Modified ITT (mITT)</option>
          <option value="per_protocol">Per-Protocol</option>
          <option value="post_hoc_subgroup">Post-Hoc Subgroup</option>
          <option value="unknown">Unknown / Unspecified</option>
        </select>
      </label>
      <label class="field">
        <span>Primary Endpoint Met?</span>
        <select class="input" bind:value={fEpMet}>
          <option value="unset">Unspecified</option>
          <option value="yes">Yes — Met</option>
          <option value="no">No — Missed</option>
        </select>
      </label>
      <label class="field" style="grid-column: span 2;">
        <span>Primary Endpoint Name</span>
        <input class="input" type="text" bind:value={fEndpointName} placeholder="e.g. ACR50 at Week 24" />
      </label>
      <label class="field">
        <span>Effect Size Summary</span>
        <input class="input" type="text" bind:value={fEffectLabel} placeholder="e.g. +24% vs PBO or HR 0.68" />
      </label>
      <label class="field">
        <span>Reported p-value</span>
        <input class="input" type="text" bind:value={fPVal} placeholder="e.g. 0.004" />
      </label>
      <label class="field">
        <span>Alpha Threshold</span>
        <input class="input" type="text" bind:value={fAlpha} placeholder="0.05" />
      </label>
      {#if fEndpointType === 'time_to_event'}
        <label class="field">
          <span>Hazard Ratio (HR)</span>
          <input class="input" type="text" bind:value={fHr} placeholder="e.g. 0.68" />
        </label>
      {/if}
      <label class="field">
        <span>95% CI Lower</span>
        <input class="input" type="text" bind:value={fCiLo} placeholder="e.g. 0.51" />
      </label>
      <label class="field">
        <span>95% CI Upper</span>
        <input class="input" type="text" bind:value={fCiHi} placeholder="e.g. 0.90" />
      </label>
      <label class="field">
        <span>Source URL</span>
        <input class="input" type="url" bind:value={fSourceUrl} placeholder="https://…" />
      </label>
    </div>

    <div class="ce-pill-row" style="margin-bottom: 10px;">
      <label class="check-row">
        <input type="checkbox" bind:checked={fPNominal} />
        <span>Nominal / unadjusted p-value</span>
      </label>
      <label class="check-row">
        <input type="checkbox" bind:checked={fMultAdj} />
        <span>Multiplicity controlled</span>
      </label>
      <label class="check-row">
        <input type="checkbox" bind:checked={fIsInterim} />
        <span>Interim analysis</span>
      </label>
    </div>

    <div class="ce-arm-editor">
      <div class="ce-toolbar" style="margin-bottom: 4px;">
        <span class="micro-label">Per-Arm Numbers (for Power/MDE &amp; Dropout Imbalance)</span>
        <button
          type="button"
          class="btn sm"
          onclick={() => (fArms = [...fArms, emptyArm(false)])}
        >
          + Add Arm
        </button>
      </div>
      {#each fArms as arm, idx (idx)}
        <div class="ce-arm-row">
          <input class="input input-sm" type="text" bind:value={arm.arm_name} placeholder="Arm name" />
          <label class="check-row" style="font-size: 0.74rem;">
            <input type="checkbox" bind:checked={arm.is_control} />
            <span>Ctrl</span>
          </label>
          <input class="input input-sm" type="number" min="0" step="1" bind:value={arm.enrolled_n} placeholder="Enrolled N" />
          <input class="input input-sm" type="number" min="0" step="1" bind:value={arm.analyzed_n} placeholder="Analyzed N" />
          <input class="input input-sm" type="number" min="0" step="1" bind:value={arm.discontinued_n} placeholder="Dropouts" />
          {#if fEndpointType === 'binary'}
            <input class="input input-sm" type="text" bind:value={arm.response_rate_pct} placeholder="Resp %" />
            <input class="input input-sm" type="text" bind:value={arm.sae_rate_pct} placeholder="SAE %" />
          {:else if fEndpointType === 'continuous'}
            <input class="input input-sm" type="text" bind:value={arm.mean_change} placeholder="Mean Δ" />
            <input class="input input-sm" type="text" bind:value={arm.sd} placeholder="SD" />
          {:else if fEndpointType === 'time_to_event'}
            <input class="input input-sm" type="number" min="0" step="1" bind:value={arm.responder_n} placeholder="Events N" />
            <input class="input input-sm" type="text" bind:value={arm.median_tte_months} placeholder="Med. mo" />
          {:else}
            <input class="input input-sm" type="text" bind:value={arm.mean_change} placeholder="Value" />
            <input class="input input-sm" type="text" bind:value={arm.sae_rate_pct} placeholder="SAE %" />
          {/if}
          <button
            type="button"
            class="btn sm"
            onclick={() => (fArms = fArms.filter((_, i) => i !== idx))}
            title="Remove arm"
          >
            ×
          </button>
        </div>
      {/each}
    </div>

    <label class="field" style="margin-bottom: 10px;">
      <span>PR Quotes / Statistical Notes (scanned for post-hoc, nominal p, trend spin)</span>
      <textarea
        class="input"
        rows="3"
        bind:value={fNotes}
        placeholder="Paste key PR wording, sensitivity analyses, imputation method…"
      ></textarea>
    </label>

    <div class="ce-toolbar-actions">
      <button type="submit" class="btn sm btn-primary" disabled={saving}>
        {saving ? 'Saving…' : editingId ? 'Update & Re-Audit' : 'Save & Audit Readout'}
      </button>
      <button type="button" class="btn sm" onclick={() => (formOpen = false)}>Cancel</button>
    </div>
  </form>
{/if}

{#if loading}
  <div class="empty-state">Loading trial readouts…</div>
{:else if readouts.length === 0}
  <div class="empty-state">
    No structured readouts logged for {trial.nct_id} yet.
    {trial.protocol?.has_results
      ? 'Click “Import CT.gov Results” to auto-parse the posted resultsSection.'
      : 'Click “+ Log Readout / PR” to audit top-line numbers and check statistical power.'}
  </div>
{:else}
  {#each readouts as r (r.id)}
    <div class="ce-card">
      <div class="ce-card-head">
        <div>
          <div class="ce-card-title">{r.title}</div>
          <div class="ce-card-sub">
            {r.primary_endpoint_name || 'Primary endpoint unspecified'}
            {#if r.readout_date}
              · <span class="mono">{r.readout_date}</span>
            {/if}
            · {sourceLabel(r.source)}
            {#if isSafeHttpUrl(r.source_url)}
              · <a href={r.source_url} target="_blank" rel="noopener noreferrer">Source ↗</a>
            {/if}
          </div>
        </div>
        <div class="ce-pill-row">
          <span class="ce-grade-box {gradeClass(r.audit.grade)}" title="Statistical credibility score">
            {r.audit.grade} · {Number(r.audit.credibility_score).toFixed(0)}
          </span>
          <span class="ce-badge {verdictTone(r.audit.statistical_verdict)}">
            {r.audit.statistical_verdict}
          </span>
          <button type="button" class="btn sm" onclick={() => openEditForm(r)}>Edit</button>
          <button
            type="button"
            class="btn sm"
            disabled={deletingId === r.id}
            onclick={() => handleDelete(r)}
            title="Delete"
          >
            ×
          </button>
        </div>
      </div>

      <div class="ce-pill-row" style="margin-bottom: 6px;">
        <span class="ce-badge">{popLabel(r.analysis_population)}</span>
        {#if r.primary_endpoint_met === true}
          <span class="ce-badge good">Primary Met</span>
        {:else if r.primary_endpoint_met === false}
          <span class="ce-badge bad">Primary Missed</span>
        {/if}
        {#if r.p_value}
          <span class="ce-badge {r.p_value_is_nominal ? 'bad' : 'accent'} mono">
            p={r.p_value}{r.p_value_is_nominal ? ' (NOMINAL)' : ''}
          </span>
        {/if}
        {#if r.hazard_ratio}
          <span class="ce-badge mono">
            HR {r.hazard_ratio}{#if r.ci_lower && r.ci_upper} ({r.ci_lower}–{r.ci_upper}){/if}
          </span>
        {:else if r.effect_size_label}
          <span class="ce-badge mono">{r.effect_size_label}</span>
        {/if}
        {#if r.is_interim}
          <span class="ce-badge warn">Interim</span>
        {/if}
      </div>

      {#if r.audit.power_estimate || r.audit.max_dropout_pct || r.audit.dropout_imbalance_pp}
        <div class="ce-stats-strip">
          {#if r.audit.power_estimate}
            <div class="ce-stat-cell">
              <span class="ce-stat-label">Arms N (Tx / Ctrl)</span>
              <span class="ce-stat-val">
                {r.audit.power_estimate.treatment_n} / {r.audit.power_estimate.control_n}
              </span>
            </div>
            <div class="ce-stat-cell">
              <span class="ce-stat-label">Implied Power</span>
              <span class="ce-stat-val">
                {r.audit.power_estimate.estimated_power_pct
                  ? `${r.audit.power_estimate.estimated_power_pct}%`
                  : '—'}
              </span>
            </div>
            <div class="ce-stat-cell">
              <span class="ce-stat-label">MDE @ 80% Power</span>
              <span class="ce-stat-val">
                {#if r.audit.power_estimate.mde_at_80_power}
                  {r.audit.power_estimate.mde_at_80_power}{r.endpoint_type === 'binary' ? 'pp' : r.endpoint_type === 'time_to_event' ? ' HR' : ''}
                {:else}
                  —
                {/if}
              </span>
            </div>
            <div class="ce-stat-cell">
              <span class="ce-stat-label">Recomputed p</span>
              <span class="ce-stat-val">
                {r.audit.power_estimate.recomputed_p_value ?? '—'}
              </span>
            </div>
          {/if}
          {#if r.audit.max_dropout_pct}
            <div class="ce-stat-cell">
              <span class="ce-stat-label">Max Dropout</span>
              <span class="ce-stat-val">{r.audit.max_dropout_pct}%</span>
            </div>
          {/if}
          {#if r.audit.dropout_imbalance_pp}
            <div class="ce-stat-cell">
              <span class="ce-stat-label">Dropout Gap</span>
              <span class="ce-stat-val">{r.audit.dropout_imbalance_pp}pp</span>
            </div>
          {/if}
        </div>
        {#if r.audit.power_estimate?.note}
          <div class="field-hint" style="margin-bottom: 6px;">{r.audit.power_estimate.note}</div>
        {/if}
      {/if}

      {#if r.arms.length > 0}
        <div class="table-wrap" style="margin-top: 6px;">
          <table class="data-table compact">
            <thead>
              <tr>
                <th>Arm</th>
                <th class="num">Enrolled</th>
                <th class="num">Analyzed</th>
                <th class="num">Discont.</th>
                <th class="num">Outcome</th>
                <th class="num">SAE %</th>
              </tr>
            </thead>
            <tbody>
              {#each r.arms as arm, idx (idx)}
                <tr>
                  <td>
                    {arm.arm_name}
                    {#if arm.is_control}<span class="ce-badge" style="margin-left: 4px;">Ctrl</span>{/if}
                  </td>
                  <td class="num mono">{arm.enrolled_n ?? '—'}</td>
                  <td class="num mono">{arm.analyzed_n ?? '—'}</td>
                  <td class="num mono">{arm.discontinued_n ?? '—'}</td>
                  <td class="num mono">
                    {#if arm.response_rate_pct}
                      {arm.response_rate_pct}%
                    {:else if arm.mean_change}
                      {arm.mean_change}{#if arm.sd} ± {arm.sd}{/if}
                    {:else if arm.median_tte_months}
                      {arm.median_tte_months} mo{#if arm.responder_n != null} ({arm.responder_n} ev){/if}
                    {:else if arm.responder_n != null}
                      {arm.responder_n} {r.endpoint_type === 'time_to_event' ? 'events' : 'resp.'}
                    {:else}
                      —
                    {/if}
                  </td>
                  <td class="num mono">{arm.sae_rate_pct ? `${arm.sae_rate_pct}%` : '—'}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}

      <div class="ce-card-footer">
        {#if r.audit.flags.length > 0}
          <div class="ce-flag-list" style="margin-top: 0;">
            {#each r.audit.flags as flag (flag.code)}
              <div class="ce-flag {flag.severity}">
                <div class="ce-flag-title">{flag.title}</div>
                <div class="ce-flag-detail">{flag.detail}</div>
              </div>
            {/each}
          </div>
        {:else}
          <div class="field-hint" style="color: var(--up);">
            ✓ No statistical red flags or PR spin markers detected.
          </div>
        {/if}

        {#if r.raw_notes}
          <div class="field-hint">
            <strong>Notes:</strong> {r.raw_notes}
          </div>
        {/if}
      </div>
    </div>
  {/each}
{/if}

{#if hasSafetyForensicsContent && safetyForensics}
  <section class="fr-forensics-section">
    <div class="fr-section-head">
      <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
        <span class="micro-label">Safety &amp; Dropout Forensics</span>
        <span class="fr-tier-text {safetyForensics.overall_risk_tier}">
          {safetyForensics.overall_risk_tier} risk
        </span>
      </div>
      {#if safetyForensics.summary}
        <span class="fr-section-sub">{safetyForensics.summary}</span>
      {/if}
    </div>

    {#if safetyForensics.arms.length > 0}
      <div class="ti-table-wrap">
        <table class="data-table compact">
          <thead>
            <tr>
              <th>Arm / Dose</th>
              <th class="num">N</th>
              <th class="num">SAE %</th>
              <th class="num">AE drop %</th>
              <th class="num">LoE drop %</th>
              <th class="num">Efficacy</th>
            </tr>
          </thead>
          <tbody>
            {#each safetyForensics.arms as arm, idx (`${arm.arm_name}:${idx}`)}
              <tr>
                <td>
                  <div style="font-weight:500">{arm.arm_name}</div>
                  {#if arm.dose_label && !arm.arm_name.toLowerCase().includes(arm.dose_label.toLowerCase())}
                    <div class="field-hint fr-num">{arm.dose_label}</div>
                  {/if}
                </td>
                <td
                  class="num mono"
                  title={arm.completed_n != null ? `Completed: ${arm.completed_n}` : undefined}
                >
                  {arm.started_n ?? '—'}
                </td>
                <td class="num mono">{fmtPctOpt(arm.sae_rate_pct)}</td>
                <td class="num mono">{fmtPctOpt(arm.ae_dropout_pct)}</td>
                <td class="num mono">{fmtPctOpt(arm.loe_dropout_pct)}</td>
                <td class="num mono">
                  {#if arm.efficacy_value}
                    {arm.efficacy_value}{#if arm.efficacy_unit}&nbsp;{arm.efficacy_unit}{/if}
                  {:else}
                    —
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}

    {#if safetyForensics.flags.length > 0}
      <div class="fr-flag-strip">
        {#each safetyForensics.flags as fl, idx (`${fl.kind}:${idx}`)}
          <div class="fr-flag-line {fl.severity}">
            <span class="fr-flag-title">{fl.title}</span>
            <span class="fr-flag-detail">{fl.detail}</span>
          </div>
        {/each}
      </div>
    {/if}

    {#if safetyForensics.overlapping_organs.length > 0 || safetyForensics.faers_top_reactions.length > 0}
      <div class="fr-organ-line">
        {#if safetyForensics.overlapping_organs.length > 0}
          <span class="fr-organ-warn">
            Target-organ overlap: {safetyForensics.overlapping_organs.join(', ')}
          </span>
        {/if}
        {#if safetyForensics.faers_top_reactions.length > 0}
          <span class="fr-num">
            FAERS top: {safetyForensics.faers_top_reactions
              .slice(0, 4)
              .map((rx) => `${rx.term} (${rx.count})`)
              .join(' · ')}
          </span>
        {/if}
      </div>
    {/if}
  </section>
{/if}

{#if hasStressSection && safetyForensics}
  {@const flipsCount = safetyForensics.control_stress_tests.filter((t) => t.flips_significance).length}
  <section class="fr-forensics-section" style={hasSafetyForensicsContent ? 'margin-top:8px;padding-top:4px;border-top:none' : ''}>
    <div class="fr-disclosure-bar">
      <button
        type="button"
        class="fr-disclosure-toggle"
        aria-expanded={stressOpen}
        onclick={() => (stressOpen = !stressOpen)}
      >
        <span class="fr-num">{stressOpen ? '▾' : '▸'}</span>
        <span>Control stress test</span>
        <span class="fr-disclosure-meta">
          {safetyForensics.control_stress_tests.length} test{safetyForensics.control_stress_tests.length === 1 ? '' : 's'}
          · {safetyForensics.curated_benchmarks.length} benchmark{safetyForensics.curated_benchmarks.length === 1 ? '' : 's'}
          {#if flipsCount > 0}
            · <span style="color:var(--down)">{flipsCount} flip{flipsCount === 1 ? '' : 's'}</span>
          {/if}
        </span>
      </button>

      {#if effectiveProgramId}
        <button
          type="button"
          class="btn sm btn-ghost"
          onclick={() => (pinFormOpen ? (pinFormOpen = false) : openPinBenchmarkForm())}
        >
          {pinFormOpen ? 'Cancel' : '+ Pin benchmark'}
        </button>
      {/if}
    </div>

    {#if stressOpen}
      <div class="fr-disclosure-body">
        {#if bmError}
          <div class="fr-flag-line critical">
            <span class="fr-flag-title">Benchmark error</span>
            <span class="fr-flag-detail">{bmError}</span>
          </div>
        {/if}

        {#if pinFormOpen && effectiveProgramId}
          <form class="fr-bm-form" onsubmit={handlePinBenchmark}>
            <div class="fr-bm-grid">
              <label class="fr-bm-field">
                <span>Label *</span>
                <input class="input" type="text" required bind:value={bmLabel} placeholder="e.g. Phase 3 SoC PBO" />
              </label>
              <label class="fr-bm-field">
                <span>Source citation *</span>
                <input class="input" type="text" required bind:value={bmSource} placeholder="e.g. NEJM 2024 / NCT..." />
              </label>
              <label class="fr-bm-field">
                <span>Endpoint *</span>
                <input class="input" type="text" required bind:value={bmEndpoint} placeholder="e.g. ACR50" />
              </label>
              <label class="fr-bm-field">
                <span>Line of therapy</span>
                <input class="input" type="text" bind:value={bmLine} placeholder="e.g. 2L+" />
              </label>
              <label class="fr-bm-field">
                <span>Control rate / mean *</span>
                <input class="input fr-num" type="text" required bind:value={bmControlVal} placeholder={bmIsBinary ? 'e.g. 22.5' : 'e.g. -1.4'} />
              </label>
              <label class="fr-bm-field">
                <span>Control N *</span>
                <input class="input fr-num" type="number" min="1" step="1" required bind:value={bmControlN} placeholder="e.g. 120" />
              </label>
              <label class="fr-bm-field">
                <span>Control SD</span>
                <input class="input fr-num" type="text" disabled={bmIsBinary} bind:value={bmControlSd} placeholder="Continuous only" />
              </label>
              <label class="fr-bm-field">
                <span>Timepoint (wks)</span>
                <input class="input fr-num" type="number" min="0" step="1" bind:value={bmTimepoint} placeholder="e.g. 24" />
              </label>
            </div>
            <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap">
              <div style="display:flex;align-items:center;gap:12px;font-size:11.5px">
                <label class="check-row">
                  <input type="checkbox" bind:checked={bmIsBinary} />
                  <span>Binary rate (%)</span>
                </label>
                <label class="check-row">
                  <input type="checkbox" bind:checked={bmHigherBetter} />
                  <span>Higher is better</span>
                </label>
              </div>
              <div style="display:flex;align-items:center;gap:6px">
                <button type="submit" class="btn sm btn-primary" disabled={savingBm}>
                  {savingBm ? 'Saving…' : 'Pin benchmark'}
                </button>
                <button type="button" class="btn sm btn-ghost" onclick={() => (pinFormOpen = false)}>
                  Cancel
                </button>
              </div>
            </div>
          </form>
        {/if}

        {#if safetyForensics.control_stress_tests.length > 0}
          <div class="ti-table-wrap">
            <table class="data-table compact">
              <thead>
                <tr>
                  <th>Benchmark</th>
                  <th class="num">Active vs Curated</th>
                  <th class="num">Delta</th>
                  <th class="num">Recomputed p</th>
                  <th>Verdict</th>
                </tr>
              </thead>
              <tbody>
                {#each safetyForensics.control_stress_tests as st, idx (`${st.benchmark_id}:${st.readout_id}:${st.active_arm_name}:${idx}`)}
                  <tr title={st.summary}>
                    <td>
                      <div style="font-weight:500">{st.benchmark_label}</div>
                      <div class="field-hint">{st.active_arm_name} · {st.endpoint_name}</div>
                    </td>
                    <td class="num mono">
                      <div>{st.active_value} vs {st.curated_control_value}</div>
                      {#if st.trial_control_value}
                        <div class="field-hint">trial ctrl {st.trial_control_value}</div>
                      {/if}
                    </td>
                    <td class="num mono">{fmtSigned(st.delta_vs_curated)}</td>
                    <td class="num mono">{st.recomputed_p_value ?? '—'}</td>
                    <td>
                      <span class="fr-tier-text {st.verdict}">{stressVerdictLabel(st.verdict)}</span>
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {:else if !pinFormOpen}
          <div class="field-hint">
            {safetyForensics.curated_benchmarks.length > 0
              ? 'Log a readout with active arm numbers to stress-test against pinned benchmarks.'
              : 'Pin an external historical control benchmark to test whether active arm efficacy survives a harder control rate.'}
          </div>
        {/if}

        {#if safetyForensics.curated_benchmarks.length > 0}
          <div class="fr-bm-list">
            {#each safetyForensics.curated_benchmarks as bm (bm.id)}
              <div class="fr-bm-row">
                <div class="fr-bm-row-main">
                  <span class="fr-bm-label">{bm.label}</span>
                  <span class="fr-num">
                    {bm.control_rate_or_mean}{bm.is_binary_rate ? '%' : ''}{#if bm.control_sd} ± {bm.control_sd}{/if} (N={bm.control_n})
                  </span>
                  <span class="fr-bm-cite">
                    {bm.endpoint_name}{#if bm.timepoint_weeks != null} @ W{bm.timepoint_weeks}{/if} · {bm.source_citation}
                  </span>
                </div>
                {#if effectiveProgramId}
                  <button
                    type="button"
                    class="btn sm btn-ghost"
                    title="Delete curated benchmark"
                    aria-label={`Delete benchmark ${bm.label}`}
                    disabled={deletingBmId === bm.id}
                    onclick={() => handleDeleteBenchmark(bm)}
                  >
                    ×
                  </button>
                {/if}
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </section>
{/if}
