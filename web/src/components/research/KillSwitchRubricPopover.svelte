<script lang="ts">
  import { forensicsApi } from '../../lib/forensicsApi';
  import type {
    CatalystRubricResponse,
    RubricVerdict,
    SaveCatalystRubricPayload,
  } from '../../lib/forensicsTypes';

  interface Props {
    catalystId: string;
    catalystTitle: string;
    onClose?: () => void;
    onSaved?: (res: CatalystRubricResponse) => void;
    onToast?: (msg: string) => void;
  }

  let { catalystId, catalystTitle, onClose, onSaved, onToast }: Props = $props();

  let data = $state<CatalystRubricResponse | null>(null);
  let loading = $state(true);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let editing = $state(false);

  // Draft form state
  let minDeltaPp = $state('');
  let maxHr = $state('');
  let maxPValue = $state('0.05');
  let requireItt = $state(true);
  let maxSaeRatePct = $state('');
  let maxAeDiscPct = $state('');
  let maxDropoutImbPp = $state('');
  let actionOnHit = $state('Hold / add on confirmation');
  let actionOnMixed = $state('Trim 50% pending full data');
  let actionOnKill = $state('Exit full position');
  let notes = $state('');
  let revisionReason = $state('');

  function populateFrom(res: CatalystRubricResponse | null) {
    const r = res?.rubric;
    if (!r) {
      minDeltaPp = '';
      maxHr = '';
      maxPValue = '0.05';
      requireItt = true;
      maxSaeRatePct = '';
      maxAeDiscPct = '';
      maxDropoutImbPp = '';
      actionOnHit = 'Hold / add on confirmation';
      actionOnMixed = 'Trim 50% pending full data';
      actionOnKill = 'Exit full position';
      notes = '';
      revisionReason = '';
      editing = true;
      return;
    }
    minDeltaPp = r.min_delta_pp ?? '';
    maxHr = r.max_hr ?? '';
    maxPValue = r.max_p_value ?? '';
    requireItt = r.require_itt;
    maxSaeRatePct = r.max_sae_rate_pct ?? '';
    maxAeDiscPct = r.max_ae_discontinuation_pct ?? '';
    maxDropoutImbPp = r.max_dropout_imbalance_pp ?? '';
    actionOnHit = r.action_on_hit || '';
    actionOnMixed = r.action_on_mixed || '';
    actionOnKill = r.action_on_kill || '';
    notes = r.notes ?? '';
    revisionReason = '';
    editing = false;
  }

  $effect(() => {
    const id = catalystId;
    let cancelled = false;
    loading = true;
    error = null;
    forensicsApi
      .getCatalystRubric(id)
      .then((res) => {
        if (cancelled) return;
        data = res;
        populateFrom(res);
      })
      .catch((err) => {
        if (cancelled) return;
        // Treat 404/empty as unlocked rubric ready for creation
        data = { rubric: null, revisions: [], evaluation: null };
        populateFrom(null);
        if (err instanceof Error && !err.message.toLowerCase().includes('not found')) {
          error = err.message;
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  function optStr(raw: string): string | null {
    const trimmed = raw.trim();
    return trimmed ? trimmed : null;
  }

  async function handleSave(e: SubmitEvent) {
    e.preventDefault();
    saving = true;
    error = null;
    const payload: SaveCatalystRubricPayload = {
      min_delta_pp: optStr(minDeltaPp),
      max_hr: optStr(maxHr),
      max_p_value: optStr(maxPValue),
      require_itt: requireItt,
      max_sae_rate_pct: optStr(maxSaeRatePct),
      max_ae_discontinuation_pct: optStr(maxAeDiscPct),
      max_dropout_imbalance_pp: optStr(maxDropoutImbPp),
      action_on_hit: actionOnHit.trim(),
      action_on_mixed: actionOnMixed.trim(),
      action_on_kill: actionOnKill.trim(),
      notes: notes.trim(),
      ...(data?.rubric && revisionReason.trim() ? { reason: revisionReason.trim() } : {}),
    };

    try {
      const res = data?.rubric
        ? await forensicsApi.updateCatalystRubric(catalystId, payload)
        : await forensicsApi.createCatalystRubric(catalystId, payload);
      data = res;
      populateFrom(res);
      onSaved?.(res);
      onToast?.(
        res.evaluation?.goalpost_drift_detected
          ? 'TPP updated — goalpost drift flagged'
          : data?.rubric
            ? 'Kill-switch TPP saved'
            : 'Kill-switch TPP locked',
      );
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to save TPP rubric';
    } finally {
      saving = false;
    }
  }

  function verdictLabel(v: RubricVerdict): string {
    switch (v) {
      case 'thesis_confirmed':
        return 'Thesis confirmed';
      case 'mixed_boundary':
        return 'Mixed boundary';
      case 'kill_switch_tripped':
        return 'Kill-switch tripped';
      default:
        return 'Locked · awaiting readout';
    }
  }

  function verdictClass(v: RubricVerdict): string {
    switch (v) {
      case 'thesis_confirmed':
        return 'confirmed';
      case 'mixed_boundary':
        return 'mixed';
      case 'kill_switch_tripped':
        return 'tripped';
      default:
        return '';
    }
  }
</script>

<div class="tpp-panel" role="region" aria-label={`Kill-switch TPP for ${catalystTitle}`}>
  <div class="tpp-panel-head">
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <span class="micro-label">Pre-catalyst Kill-Switch TPP</span>
      {#if data?.rubric}
        <span class="dim mono" style="font-size:10.5px">
          Locked {data.rubric.locked_at.slice(0, 10)}
          {#if data.rubric.locked_manual_pos_pct || data.rubric.locked_evidence_pos_pct}
            · PoS {data.rubric.locked_manual_pos_pct ?? '—'}% / Ev {data.rubric.locked_evidence_pos_pct ?? '—'}%
          {/if}
        </span>
      {/if}
    </div>
    <div style="display:flex;align-items:center;gap:4px">
      {#if data?.rubric && !editing}
        <button type="button" class="btn btn-xs btn-ghost" onclick={() => (editing = true)}>
          Revise
        </button>
      {/if}
      {#if onClose}
        <button type="button" class="icon-btn sm" onclick={onClose} aria-label="Close TPP panel">
          ×
        </button>
      {/if}
    </div>
  </div>

  {#if loading}
    <div class="dim" style="font-size:11.5px">Loading kill-switch rubric…</div>
  {:else}
    {#if error}
      <div class="form-error" style="font-size:11.5px">{error}</div>
    {/if}

    {#if data?.evaluation}
      {@const ev = data.evaluation}
      <div class="tpp-eval-strip {verdictClass(ev.verdict)}">
        <div style="display:flex;justify-content:space-between;align-items:center;gap:8px">
          <strong>{verdictLabel(ev.verdict)}</strong>
          {#if data.revisions.length > 0}
            <span class="dim mono" style="font-size:10.5px">
              {data.revisions.length} rev{data.revisions.length === 1 ? '' : 's'}
            </span>
          {/if}
        </div>
        {#if ev.breaches.length > 0}
          <div style="display:flex;flex-direction:column;gap:2px;font-family:var(--font-mono);font-size:11px">
            {#each ev.breaches as b, idx (idx)}
              <span class="down">
                {b.metric}: {b.observed} (bar {b.threshold}){b.detail ? ` — ${b.detail}` : ''}
              </span>
            {/each}
          </div>
        {/if}
        {#if ev.goalpost_drift_detected}
          <div class="tpp-drift-line">
            <span class="moa-dot warn"></span>
            <span>
              Goalpost drift detected{ev.drift_reasons.length > 0
                ? `: ${ev.drift_reasons.join('; ')}`
                : ''}
            </span>
          </div>
        {/if}
      </div>
    {/if}

    {#if data?.rubric && !editing}
      {@const r = data.rubric}
      <div class="tpp-grid mono" style="font-size:11.5px">
        <div>
          <span class="dim">Min delta:</span> {r.min_delta_pp ? `${r.min_delta_pp}pp` : '—'}
        </div>
        <div>
          <span class="dim">Max HR:</span> {r.max_hr ?? '—'}
        </div>
        <div>
          <span class="dim">Max p-val:</span> {r.max_p_value ?? '—'}{r.require_itt ? ' · ITT' : ''}
        </div>
        <div>
          <span class="dim">Max SAE:</span> {r.max_sae_rate_pct ? `${r.max_sae_rate_pct}%` : '—'}
        </div>
        <div>
          <span class="dim">Max AE disc:</span> {r.max_ae_discontinuation_pct ? `${r.max_ae_discontinuation_pct}%` : '—'}
        </div>
        <div>
          <span class="dim">Dropout imb:</span> {r.max_dropout_imbalance_pp ? `${r.max_dropout_imbalance_pp}pp` : '—'}
        </div>
      </div>
      <div style="display:flex;flex-wrap:wrap;gap:6px 14px;font-size:11.5px;color:var(--fg-secondary)">
        {#if r.action_on_hit}
          <span><strong class="up">Hit:</strong> {r.action_on_hit}</span>
        {/if}
        {#if r.action_on_mixed}
          <span><strong style="color:var(--warn)">Mixed:</strong> {r.action_on_mixed}</span>
        {/if}
        {#if r.action_on_kill}
          <span><strong class="down">Kill:</strong> {r.action_on_kill}</span>
        {/if}
      </div>
      {#if r.notes}
        <div class="dim" style="font-size:11px">{r.notes}</div>
      {/if}
    {:else}
      <form onsubmit={handleSave} style="display:flex;flex-direction:column;gap:8px">
        <div class="tpp-grid">
          <div class="tpp-field">
            <label for="tpp-delta-{catalystId}">Min delta (pp)</label>
            <input
              id="tpp-delta-{catalystId}"
              class="input mono"
              inputmode="decimal"
              placeholder="e.g. 15"
              bind:value={minDeltaPp}
            />
          </div>
          <div class="tpp-field">
            <label for="tpp-hr-{catalystId}">Max HR</label>
            <input
              id="tpp-hr-{catalystId}"
              class="input mono"
              inputmode="decimal"
              placeholder="e.g. 0.72"
              bind:value={maxHr}
            />
          </div>
          <div class="tpp-field">
            <label for="tpp-p-{catalystId}">Max p-value</label>
            <input
              id="tpp-p-{catalystId}"
              class="input mono"
              inputmode="decimal"
              placeholder="0.05"
              bind:value={maxPValue}
            />
          </div>
          <div class="tpp-field">
            <label for="tpp-sae-{catalystId}">Max SAE (%)</label>
            <input
              id="tpp-sae-{catalystId}"
              class="input mono"
              inputmode="decimal"
              placeholder="e.g. 10"
              bind:value={maxSaeRatePct}
            />
          </div>
          <div class="tpp-field">
            <label for="tpp-aedisc-{catalystId}">Max AE disc. (%)</label>
            <input
              id="tpp-aedisc-{catalystId}"
              class="input mono"
              inputmode="decimal"
              placeholder="e.g. 8"
              bind:value={maxAeDiscPct}
            />
          </div>
          <div class="tpp-field">
            <label for="tpp-drop-{catalystId}">Max dropout imb. (pp)</label>
            <input
              id="tpp-drop-{catalystId}"
              class="input mono"
              inputmode="decimal"
              placeholder="e.g. 10"
              bind:value={maxDropoutImbPp}
            />
          </div>
        </div>

        <div class="tpp-grid">
          <div class="tpp-field">
            <label for="tpp-hit-{catalystId}">Action on hit</label>
            <input id="tpp-hit-{catalystId}" class="input" bind:value={actionOnHit} />
          </div>
          <div class="tpp-field">
            <label for="tpp-mix-{catalystId}">Action on mixed</label>
            <input id="tpp-mix-{catalystId}" class="input" bind:value={actionOnMixed} />
          </div>
          <div class="tpp-field">
            <label for="tpp-kill-{catalystId}">Action on kill</label>
            <input id="tpp-kill-{catalystId}" class="input" bind:value={actionOnKill} />
          </div>
        </div>

        {#if data?.rubric}
          <div class="tpp-field">
            <label for="tpp-reason-{catalystId}">Revision reason (softening within 30d flags goalpost drift)</label>
            <input
              id="tpp-reason-{catalystId}"
              class="input"
              placeholder="Why are you changing pre-locked bars?"
              bind:value={revisionReason}
            />
          </div>
        {/if}

        <div class="tpp-actions-row">
          <label style="display:inline-flex;align-items:center;gap:6px;font-size:11.5px;color:var(--fg-secondary);cursor:pointer">
            <input type="checkbox" bind:checked={requireItt} />
            <span>Require ITT analysis</span>
          </label>
          <div style="display:flex;gap:6px">
            {#if data?.rubric}
              <button type="button" class="btn btn-xs btn-ghost" onclick={() => populateFrom(data)}>
                Cancel
              </button>
            {/if}
            <button type="submit" class="btn btn-xs btn-primary" disabled={saving}>
              {saving ? 'Saving…' : data?.rubric ? 'Update TPP' : 'Lock TPP'}
            </button>
          </div>
        </div>
      </form>
    {/if}
  {/if}
</div>
