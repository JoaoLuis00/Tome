<script lang="ts">
  import { ApiClientError } from '../../lib/api';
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
  let error = $state<string | null>(null);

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
    loading = true;
    error = null;
    try {
      const res = await researchApi.listTrialReadouts(trialId);
      readouts = res.readouts;
      onReadoutsChanged?.(readouts.length);
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Failed to load trial readouts';
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    const id = trial.id;
    formOpen = false;
    editingId = null;
    void loadReadouts(id);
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

  function cleanArms(raw: ReadoutArmResult[]): ReadoutArmResult[] {
    return raw
      .filter((a) => a.arm_name.trim().length > 0)
      .map((a) => ({
        arm_name: a.arm_name.trim(),
        is_control: !!a.is_control,
        enrolled_n: a.enrolled_n === null || a.enrolled_n === undefined || String(a.enrolled_n) === '' ? null : Number(a.enrolled_n),
        analyzed_n: a.analyzed_n === null || a.analyzed_n === undefined || String(a.analyzed_n) === '' ? null : Number(a.analyzed_n),
        discontinued_n: a.discontinued_n === null || a.discontinued_n === undefined || String(a.discontinued_n) === '' ? null : Number(a.discontinued_n),
        responder_n: a.responder_n === null || a.responder_n === undefined || String(a.responder_n) === '' ? null : Number(a.responder_n),
        response_rate_pct: a.response_rate_pct?.toString().trim() || null,
        mean_change: a.mean_change?.toString().trim() || null,
        sd: a.sd?.toString().trim() || null,
        median_tte_months: a.median_tte_months?.toString().trim() || null,
        sae_rate_pct: a.sae_rate_pct?.toString().trim() || null,
        ae_discontinuation_pct: a.ae_discontinuation_pct?.toString().trim() || null,
      }));
  }

  async function handleSave(e: SubmitEvent) {
    e.preventDefault();
    if (!fTitle.trim()) return;
    saving = true;
    error = null;
    try {
      const payload = {
        title: fTitle.trim(),
        readout_date: fDate.trim() || null,
        source: fSource,
        source_url: fSourceUrl.trim() || null,
        is_interim: fIsInterim,
        primary_endpoint_name: fEndpointName.trim(),
        endpoint_type: fEndpointType,
        analysis_population: fPopulation,
        effect_size_label: fEffectLabel.trim(),
        hazard_ratio: fHr.trim() || null,
        ci_lower: fCiLo.trim() || null,
        ci_upper: fCiHi.trim() || null,
        p_value: fPVal.trim() || null,
        p_value_is_nominal: fPNominal,
        alpha_threshold: fAlpha.trim() || null,
        multiplicity_adjusted: fMultAdj,
        primary_endpoint_met: fEpMet === 'yes' ? true : fEpMet === 'no' ? false : null,
        arms: cleanArms(fArms),
        raw_notes: fNotes.trim(),
      };
      if (editingId) {
        const updated = await researchApi.updateTrialReadout(editingId, payload);
        readouts = readouts.map((r) => (r.id === updated.id ? updated : r));
        onToast?.('Readout updated & re-audited');
      } else {
        const created = await researchApi.createTrialReadout(trial.id, payload);
        readouts = [created, ...readouts];
        onReadoutsChanged?.(readouts.length);
        onToast?.('Readout logged & audited');
      }
      formOpen = false;
      editingId = null;
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to save readout';
    } finally {
      saving = false;
    }
  }

  async function handleDelete(id: string) {
    try {
      await researchApi.deleteTrialReadout(id);
      readouts = readouts.filter((r) => r.id !== id);
      onReadoutsChanged?.(readouts.length);
      onToast?.('Readout deleted');
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to delete readout';
    }
  }

  function gradeClass(grade: string): string {
    return `g-${grade.toLowerCase()}`;
  }

  function verdictTone(verdict: string): string {
    if (verdict.includes('Robust')) return 'good';
    if (verdict.includes('Failed') || verdict.includes('Nominal')) return 'bad';
    if (verdict.includes('Borderline')) return 'warn';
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
      class="btn sm primary"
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
        <input type="text" required bind:value={fTitle} placeholder="e.g. Phase 2b Top-Line PR" />
      </label>
      <label class="field">
        <span>Readout Date</span>
        <input type="date" bind:value={fDate} />
      </label>
      <label class="field">
        <span>Source</span>
        <select bind:value={fSource}>
          <option value="press_release">Press Release</option>
          <option value="conference_poster">Conference Poster</option>
          <option value="publication">Peer-Reviewed Paper</option>
          <option value="ctgov_results">CT.gov Results</option>
          <option value="manual">Manual</option>
        </select>
      </label>
      <label class="field">
        <span>Endpoint Type</span>
        <select bind:value={fEndpointType}>
          <option value="binary">Binary / Proportion (%)</option>
          <option value="continuous">Continuous Mean ± SD</option>
          <option value="time_to_event">Time-to-Event (HR)</option>
          <option value="other">Other</option>
        </select>
      </label>
      <label class="field">
        <span>Analysis Population</span>
        <select bind:value={fPopulation}>
          <option value="itt">Intent-to-Treat (ITT)</option>
          <option value="mitt">Modified ITT (mITT)</option>
          <option value="per_protocol">Per-Protocol</option>
          <option value="post_hoc_subgroup">Post-Hoc Subgroup</option>
          <option value="unknown">Unknown / Unspecified</option>
        </select>
      </label>
      <label class="field">
        <span>Primary Endpoint Met?</span>
        <select bind:value={fEpMet}>
          <option value="unset">Unspecified</option>
          <option value="yes">Yes — Met</option>
          <option value="no">No — Missed</option>
        </select>
      </label>
      <label class="field" style="grid-column: span 2;">
        <span>Primary Endpoint Name</span>
        <input type="text" bind:value={fEndpointName} placeholder="e.g. ACR50 at Week 24" />
      </label>
      <label class="field">
        <span>Effect Size Summary</span>
        <input type="text" bind:value={fEffectLabel} placeholder="e.g. +24% vs PBO or HR 0.68" />
      </label>
      <label class="field">
        <span>Reported p-value</span>
        <input type="text" bind:value={fPVal} placeholder="e.g. 0.004" />
      </label>
      <label class="field">
        <span>Alpha Threshold</span>
        <input type="text" bind:value={fAlpha} placeholder="0.05" />
      </label>
      {#if fEndpointType === 'time_to_event'}
        <label class="field">
          <span>Hazard Ratio (HR)</span>
          <input type="text" bind:value={fHr} placeholder="e.g. 0.68" />
        </label>
      {/if}
      <label class="field">
        <span>95% CI Lower</span>
        <input type="text" bind:value={fCiLo} placeholder="e.g. 0.51" />
      </label>
      <label class="field">
        <span>95% CI Upper</span>
        <input type="text" bind:value={fCiHi} placeholder="e.g. 0.90" />
      </label>
      <label class="field">
        <span>Source URL</span>
        <input type="url" bind:value={fSourceUrl} placeholder="https://…" />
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
          <input type="text" bind:value={arm.arm_name} placeholder="Arm name" />
          <label class="check-row" style="font-size: 0.74rem;">
            <input type="checkbox" bind:checked={arm.is_control} />
            <span>Ctrl</span>
          </label>
          <input type="number" bind:value={arm.enrolled_n} placeholder="Enrolled N" />
          <input type="number" bind:value={arm.analyzed_n} placeholder="Analyzed N" />
          <input type="number" bind:value={arm.discontinued_n} placeholder="Dropouts" />
          {#if fEndpointType === 'binary'}
            <input type="text" bind:value={arm.response_rate_pct} placeholder="Resp %" />
            <input type="text" bind:value={arm.sae_rate_pct} placeholder="SAE %" />
          {:else if fEndpointType === 'continuous'}
            <input type="text" bind:value={arm.mean_change} placeholder="Mean Δ" />
            <input type="text" bind:value={arm.sd} placeholder="SD" />
          {:else if fEndpointType === 'time_to_event'}
            <input type="number" bind:value={arm.responder_n} placeholder="Events N" />
            <input type="text" bind:value={arm.median_tte_months} placeholder="Med. mo" />
          {:else}
            <input type="text" bind:value={arm.mean_change} placeholder="Value" />
            <input type="text" bind:value={arm.sae_rate_pct} placeholder="SAE %" />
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
        rows="3"
        bind:value={fNotes}
        placeholder="Paste key PR wording, sensitivity analyses, imputation method…"
      ></textarea>
    </label>

    <div class="ce-toolbar-actions">
      <button type="submit" class="btn sm primary" disabled={saving}>
        {saving ? 'Saving…' : editingId ? 'Update & Re-Audit' : 'Save & Audit Readout'}
      </button>
      <button type="button" class="btn sm" onclick={() => (formOpen = false)}>Cancel</button>
    </div>
  </form>
{/if}

{#if loading}
  <div class="empty-msg">Loading trial readouts…</div>
{:else if readouts.length === 0}
  <div class="empty-msg">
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
            {#if r.source_url}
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
          <button type="button" class="btn sm" onclick={() => handleDelete(r.id)} title="Delete">×</button>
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
                {r.audit.power_estimate.mde_at_80_power ?? '—'}
                {r.endpoint_type === 'binary' ? 'pp' : r.endpoint_type === 'time_to_event' ? ' HR' : ''}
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
                      {arm.median_tte_months} mo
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

      {#if r.audit.flags.length > 0}
        <div class="ce-flag-list">
          {#each r.audit.flags as flag (flag.code)}
            <div class="ce-flag {flag.severity}">
              <div class="ce-flag-title">{flag.title}</div>
              <div class="ce-flag-detail">{flag.detail}</div>
            </div>
          {/each}
        </div>
      {:else}
        <div class="field-hint" style="margin-top: 6px; color: var(--up);">
          No statistical red flags or PR spin markers detected.
        </div>
      {/if}

      {#if r.raw_notes}
        <div class="field-hint" style="margin-top: 6px;">
          <strong>Notes:</strong> {r.raw_notes}
        </div>
      {/if}
    </div>
  {/each}
{/if}
