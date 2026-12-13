<script lang="ts">
  import { untrack } from 'svelte';
  import type { Asset } from '../../lib/types';
  import type {
    AssetCatalystRow,
    CatalystDraft,
    CatalystImpact,
    CatalystOutcome,
    CatalystType,
    ClinicalTrial,
    DatePrecision,
    DrugProgram,
  } from '../../lib/researchTypes';
  import { researchApi } from '../../lib/researchApi';
  import { forensicsApi } from '../../lib/forensicsApi';
  import type {
    CatalystPayoffProfile,
    CatalystRubricResponse,
  } from '../../lib/forensicsTypes';
  import { assetSymbol, todayIso } from '../../lib/format';
  import KillSwitchRubricPopover from './KillSwitchRubricPopover.svelte';

  interface Props {
    asset: Asset;
    draft?: CatalystDraft | null;
    onDraftConsumed?: () => void;
    onChanged?: () => void;
    onToast?: (msg: string) => void;
  }

  let { asset, draft = null, onDraftConsumed, onChanged, onToast }: Props = $props();

  const sym = $derived(assetSymbol(asset));

  const CATALYST_TYPES: { value: CatalystType; label: string }[] = [
    { value: 'pdufa', label: 'PDUFA' },
    { value: 'ad_com', label: 'AdCom' },
    { value: 'phase1_readout', label: 'Phase 1 Readout' },
    { value: 'phase2_readout', label: 'Phase 2 Readout' },
    { value: 'phase3_readout', label: 'Phase 3 Readout' },
    { value: 'ind_filing', label: 'IND Filing' },
    { value: 'nda_bla_filing', label: 'NDA / BLA Filing' },
    { value: 'conference', label: 'Medical Conference' },
    { value: 'earnings', label: 'Earnings / Cash Update' },
    { value: 'financing', label: 'Financing / Offering' },
    { value: 'other', label: 'Other' },
  ];

  const IMPACTS: { value: CatalystImpact; label: string }[] = [
    { value: 'binary', label: 'Binary' },
    { value: 'high', label: 'High' },
    { value: 'medium', label: 'Medium' },
    { value: 'low', label: 'Low' },
  ];

  const OUTCOMES: { value: CatalystOutcome; label: string }[] = [
    { value: 'upcoming', label: 'Upcoming' },
    { value: 'hit', label: 'Hit' },
    { value: 'mixed', label: 'Mixed' },
    { value: 'miss', label: 'Miss' },
    { value: 'delayed', label: 'Delayed' },
    { value: 'cancelled', label: 'Cancelled' },
  ];

  const PRECISIONS: { value: DatePrecision; label: string }[] = [
    { value: 'exact', label: 'Exact Date' },
    { value: 'month', label: 'Month (e.g. Aug 2026)' },
    { value: 'quarter', label: 'Quarter (e.g. Q3 2026)' },
    { value: 'half', label: 'Half-Year (e.g. 2H 2026)' },
    { value: 'year', label: 'Year (e.g. 2026)' },
  ];

  const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

  let catalysts = $state<AssetCatalystRow[]>([]);
  let programs = $state<DrugProgram[]>([]);
  let trials = $state<ClinicalTrial[]>([]);
  let loading = $state(false);
  let statusFilter = $state<'all' | 'upcoming' | 'resolved'>('all');

  // Create / Edit form
  let formOpen = $state(false);
  let editingId = $state<string | null>(null);
  let saving = $state(false);
  let formError = $state<string | null>(null);

  let title = $state('');
  let catalystType = $state<CatalystType>('phase2_readout');
  let impact = $state<CatalystImpact>('binary');
  let outcome = $state<CatalystOutcome>('upcoming');
  let outcomeNotes = $state('');
  let notes = $state('');
  let programId = $state('');
  let trialId = $state('');

  const currentYear = new Date().getFullYear();
  let datePrecision = $state<DatePrecision>('quarter');
  let exactDate = $state(todayIso());
  let fuzzyYear = $state(String(currentYear));
  let fuzzyMonth = $state('06');
  let fuzzyQuarter = $state('Q3');
  let fuzzyHalf = $state('2H');

  const filtered = $derived.by(() => {
    if (statusFilter === 'upcoming') {
      return catalysts.filter((c) => c.outcome === 'upcoming');
    }
    if (statusFilter === 'resolved') {
      return catalysts.filter((c) => c.outcome !== 'upcoming');
    }
    return catalysts;
  });

  let lastAssetId: string | null = null;
  $effect(() => {
    const id = asset.id;
    if (id !== lastAssetId) {
      lastAssetId = id;
      untrack(() => {
        resetForm();
        void loadAll(id);
      });
    }
  });

  // Consume one-click "Create Catalyst" draft passed from Pipeline -> Trial row
  $effect(() => {
    const d = draft;
    if (!d) return;
    untrack(() => {
      applyDraft(d);
      onDraftConsumed?.();
    });
  });

  function applyDraft(d: CatalystDraft) {
    editingId = null;
    formError = null;
    formOpen = true;
    title = d.title;
    catalystType = d.catalyst_type;
    impact = d.impact ?? 'high';
    outcome = 'upcoming';
    outcomeNotes = '';
    notes = d.notes ?? '';
    programId = d.program_id ?? '';
    trialId = d.trial_id ?? '';
    datePrecision = d.date_precision;
    if (d.target_date) {
      exactDate = d.target_date;
      const [y, m] = d.target_date.split('-');
      if (y) fuzzyYear = y;
      if (m) {
        fuzzyMonth = m;
        const mNum = Number(m);
        fuzzyQuarter = `Q${Math.ceil(mNum / 3)}`;
        fuzzyHalf = mNum <= 6 ? '1H' : '2H';
      }
    }
  }

  let deletingId = $state<string | null>(null);
  let payoffByCatalystId = $state<Record<string, CatalystPayoffProfile>>({});
  let rubricByCatalystId = $state<Record<string, CatalystRubricResponse>>({});
  let openTppId = $state<string | null>(null);

  function rubricDotClass(res?: CatalystRubricResponse | null): string | null {
    if (!res?.rubric) return null;
    if (res.evaluation?.goalpost_drift_detected) return 'warn';
    switch (res.evaluation?.verdict) {
      case 'thesis_confirmed':
        return 'good';
      case 'mixed_boundary':
        return 'warn';
      case 'kill_switch_tripped':
        return 'bad';
      default:
        return 'accent';
    }
  }

  function payoffTooltip(p: CatalystPayoffProfile): string {
    const parts: string[] = [];
    if (p.hit_upside_pct) parts.push(`Hit ${p.hit_upside_pct}%`);
    if (p.miss_downside_pct) parts.push(`Miss ${p.miss_downside_pct}%`);
    if (p.expected_value_pct) parts.push(`EV ${p.expected_value_pct}%`);
    if (p.raw_kelly_pct) parts.push(`Raw Kelly ${p.raw_kelly_pct}%`);
    if (p.dilution_adjusted) parts.push('Dilution-adjusted');
    return parts.join(' · ');
  }

  async function loadAll(assetId: string) {
    loading = true;
    openTppId = null;
    try {
      const [cats, progRes, trialList, riskRes] = await Promise.all([
        researchApi.listAssetCatalysts(assetId),
        researchApi.listPrograms(assetId),
        researchApi.listTrials(assetId),
        forensicsApi.getAssetCatalystRisk(assetId).catch(() => null),
      ]);
      if (assetId !== asset.id) return;
      catalysts = cats;
      programs = progRes.programs;
      trials = trialList;

      const payoffMap: Record<string, CatalystPayoffProfile> = {};
      for (const p of riskRes?.catalyst_payoffs ?? []) {
        payoffMap[p.catalyst_id] = p;
      }
      payoffByCatalystId = payoffMap;

      const rubrics = await Promise.all(
        cats.slice(0, 20).map(async (c) => {
          const r = await forensicsApi.getCatalystRubric(c.id).catch(() => null);
          return [c.id, r] as const;
        }),
      );
      if (assetId !== asset.id) return;
      const rubricMap: Record<string, CatalystRubricResponse> = {};
      for (const [cid, r] of rubrics) {
        if (r?.rubric) rubricMap[cid] = r;
      }
      rubricByCatalystId = rubricMap;
    } catch (err) {
      if (assetId !== asset.id) return;
      onToast?.(err instanceof Error ? err.message : 'Failed to load catalysts');
    } finally {
      if (assetId !== asset.id) return;
      loading = false;
    }
  }

  function resetForm() {
    editingId = null;
    formOpen = false;
    formError = null;
    title = '';
    catalystType = 'phase2_readout';
    impact = 'binary';
    outcome = 'upcoming';
    outcomeNotes = '';
    notes = '';
    programId = '';
    trialId = '';
    datePrecision = 'quarter';
    exactDate = todayIso();
    fuzzyYear = String(currentYear);
    fuzzyMonth = '06';
    fuzzyQuarter = 'Q3';
    fuzzyHalf = '2H';
  }

  function openEdit(c: AssetCatalystRow) {
    editingId = c.id;
    formOpen = true;
    formError = null;
    title = c.title;
    catalystType = c.catalyst_type;
    impact = c.impact;
    outcome = c.outcome;
    outcomeNotes = c.outcome_notes;
    notes = c.notes;
    programId = c.program_id ?? '';
    trialId = c.trial_id ?? '';
    datePrecision = c.date_precision;
    exactDate = c.target_date;
    const [y, m] = c.target_date.split('-');
    if (y) fuzzyYear = y;
    if (m) {
      fuzzyMonth = m;
      const mNum = Number(m);
      fuzzyQuarter = `Q${Math.ceil(mNum / 3)}`;
      fuzzyHalf = mNum <= 6 ? '1H' : '2H';
    }
  }

  function normalizedFuzzyYear(): string | null {
    const y = String(fuzzyYear ?? '').trim();
    if (!/^\d{4}$/.test(y)) return null;
    const yr = Number(y);
    if (yr < 1900 || yr > 2200) return null;
    return y;
  }

  function buildDatePayload(): { target_date?: string; date_label?: string } | null {
    if (datePrecision === 'exact') {
      return { target_date: exactDate };
    }
    const yr = normalizedFuzzyYear();
    if (!yr) return null;
    if (datePrecision === 'month') {
      return { date_label: `${yr}-${fuzzyMonth}` };
    }
    if (datePrecision === 'quarter') {
      return { date_label: `${fuzzyQuarter} ${yr}` };
    }
    if (datePrecision === 'half') {
      return { date_label: `${fuzzyHalf} ${yr}` };
    }
    return { date_label: yr };
  }

  async function submitCatalyst(e: SubmitEvent) {
    e.preventDefault();
    if (!title.trim()) {
      formError = 'Catalyst title is required.';
      return;
    }
    const datePart = buildDatePayload();
    if (!datePart) {
      formError = 'Enter a valid 4-digit year (1900–2200).';
      return;
    }
    saving = true;
    formError = null;
    try {
      const payload = {
        title: title.trim(),
        catalyst_type: catalystType,
        date_precision: datePrecision,
        ...datePart,
        impact,
        outcome,
        outcome_notes: outcomeNotes.trim(),
        program_id: programId || null,
        trial_id: trialId || null,
        notes: notes.trim(),
      };
      if (editingId) {
        await researchApi.updateCatalyst(editingId, payload);
        onToast?.('Catalyst updated');
      } else {
        await researchApi.createCatalyst(asset.id, payload);
        onToast?.('Catalyst added');
      }
      resetForm();
      catalysts = await researchApi.listAssetCatalysts(asset.id);
      onChanged?.();
    } catch (err) {
      formError = err instanceof Error ? err.message : 'Failed to save catalyst';
    } finally {
      saving = false;
    }
  }

  async function quickOutcomeChange(
    c: AssetCatalystRow,
    nextOutcome: CatalystOutcome,
    selectEl?: HTMLSelectElement,
  ) {
    const prevOutcome = c.outcome;
    try {
      await researchApi.updateCatalyst(c.id, { outcome: nextOutcome });
      catalysts = await researchApi.listAssetCatalysts(asset.id);
      onChanged?.();
      onToast?.(`Marked "${c.title}" as ${nextOutcome}`);
    } catch (err) {
      if (selectEl) {
        selectEl.value = prevOutcome;
      }
      onToast?.(err instanceof Error ? err.message : 'Failed to update outcome');
    }
  }

  async function removeCatalyst(c: AssetCatalystRow) {
    if (deletingId) return;
    if (!confirm(`Delete catalyst "${c.title}"?`)) {
      return;
    }
    deletingId = c.id;
    try {
      await researchApi.deleteCatalyst(c.id);
      if (editingId === c.id) {
        resetForm();
      }
      catalysts = catalysts.filter((row) => row.id !== c.id);
      onChanged?.();
      onToast?.('Catalyst removed');
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to delete catalyst');
    } finally {
      deletingId = null;
    }
  }

  function typeLabel(t: CatalystType): string {
    return CATALYST_TYPES.find((x) => x.value === t)?.label ?? t;
  }

  function countdownLabel(c: AssetCatalystRow): string {
    if (c.outcome !== 'upcoming') return c.outcome.toUpperCase();
    if (c.days_until === 0) return 'Today';
    if (c.days_until > 0) return `in ${c.days_until}d`;
    return `${Math.abs(c.days_until)}d overdue`;
  }
</script>

<section class="res-card">
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
      <span class="micro-label">Catalysts · {sym} ({catalysts.length})</span>
      <div class="chip-bar">
        <button
          type="button"
          class="chip-btn"
          class:active={statusFilter === 'all'}
          onclick={() => (statusFilter = 'all')}
        >
          All
        </button>
        <button
          type="button"
          class="chip-btn"
          class:active={statusFilter === 'upcoming'}
          onclick={() => (statusFilter = 'upcoming')}
        >
          Upcoming
        </button>
        <button
          type="button"
          class="chip-btn"
          class:active={statusFilter === 'resolved'}
          onclick={() => (statusFilter = 'resolved')}
        >
          Past / Resolved
        </button>
      </div>
    </div>

    <button
      type="button"
      class="btn btn-primary"
      onclick={() => (formOpen ? resetForm() : (formOpen = true))}
    >
      {formOpen ? 'Cancel' : '+ Add Catalyst'}
    </button>
  </div>

  {#if formOpen}
    <form class="override-drawer" onsubmit={submitCatalyst}>
      <div class="override-grid-2">
        <label class="res-field">
          <span class="micro-label">Catalyst Title *</span>
          <input
            class="input"
            placeholder="e.g. Phase 2 Oral VK2735 Topline Readout"
            bind:value={title}
            required
          />
        </label>
        <div class="override-grid-2">
          <label class="res-field">
            <span class="micro-label">Type</span>
            <select class="input" bind:value={catalystType}>
              {#each CATALYST_TYPES as ct}
                <option value={ct.value}>{ct.label}</option>
              {/each}
            </select>
          </label>
          <label class="res-field">
            <span class="micro-label">Impact</span>
            <select class="input" bind:value={impact}>
              {#each IMPACTS as imp}
                <option value={imp.value}>{imp.label}</option>
              {/each}
            </select>
          </label>
        </div>
      </div>

      <div class="form-grid-4">
        <label class="res-field">
          <span class="micro-label">Date Precision</span>
          <select class="input" bind:value={datePrecision}>
            {#each PRECISIONS as p}
              <option value={p.value}>{p.label}</option>
            {/each}
          </select>
        </label>

        {#if datePrecision === 'exact'}
          <label class="res-field">
            <span class="micro-label">Target Date</span>
            <input class="input mono" type="date" bind:value={exactDate} required />
          </label>
        {:else if datePrecision === 'month'}
          <label class="res-field">
            <span class="micro-label">Month</span>
            <select class="input" bind:value={fuzzyMonth}>
              {#each MONTHS as name, idx}
                <option value={String(idx + 1).padStart(2, '0')}>{name}</option>
              {/each}
            </select>
          </label>
          <label class="res-field">
            <span class="micro-label">Year</span>
            <input
              class="input mono"
              type="text"
              inputmode="numeric"
              maxlength="4"
              placeholder="2026"
              bind:value={fuzzyYear}
            />
          </label>
        {:else if datePrecision === 'quarter'}
          <label class="res-field">
            <span class="micro-label">Quarter</span>
            <select class="input" bind:value={fuzzyQuarter}>
              <option value="Q1">Q1</option>
              <option value="Q2">Q2</option>
              <option value="Q3">Q3</option>
              <option value="Q4">Q4</option>
            </select>
          </label>
          <label class="res-field">
            <span class="micro-label">Year</span>
            <input
              class="input mono"
              type="text"
              inputmode="numeric"
              maxlength="4"
              placeholder="2026"
              bind:value={fuzzyYear}
            />
          </label>
        {:else if datePrecision === 'half'}
          <label class="res-field">
            <span class="micro-label">Half</span>
            <select class="input" bind:value={fuzzyHalf}>
              <option value="1H">1H (Jan–Jun)</option>
              <option value="2H">2H (Jul–Dec)</option>
            </select>
          </label>
          <label class="res-field">
            <span class="micro-label">Year</span>
            <input
              class="input mono"
              type="text"
              inputmode="numeric"
              maxlength="4"
              placeholder="2026"
              bind:value={fuzzyYear}
            />
          </label>
        {:else}
          <label class="res-field">
            <span class="micro-label">Year</span>
            <input
              class="input mono"
              type="text"
              inputmode="numeric"
              maxlength="4"
              placeholder="2026"
              bind:value={fuzzyYear}
            />
          </label>
        {/if}

        <label class="res-field">
          <span class="micro-label">Outcome</span>
          <select class="input" bind:value={outcome}>
            {#each OUTCOMES as o}
              <option value={o.value}>{o.label}</option>
            {/each}
          </select>
        </label>
      </div>

      <div class="form-grid-4">
        <label class="res-field">
          <span class="micro-label">Linked Program (Optional)</span>
          <select class="input" bind:value={programId}>
            <option value="">None</option>
            {#each programs as p}
              <option value={p.id}>{p.name}</option>
            {/each}
          </select>
        </label>
        <label class="res-field">
          <span class="micro-label">Linked Trial (Optional)</span>
          <select class="input" bind:value={trialId}>
            <option value="">None</option>
            {#each trials as t}
              <option value={t.id}>{t.nct_id}</option>
            {/each}
          </select>
        </label>
        <label class="res-field">
          <span class="micro-label">Notes</span>
          <input class="input" placeholder="Key endpoint, bar for success…" bind:value={notes} />
        </label>
        <label class="res-field">
          <span class="micro-label">Outcome Notes</span>
          <input
            class="input"
            placeholder="Logged result after event…"
            bind:value={outcomeNotes}
          />
        </label>
      </div>

      <div style="display:flex;justify-content:flex-end;gap:8px">
        <button type="submit" class="btn btn-primary" disabled={saving}>
          {saving ? 'Saving…' : editingId ? 'Save Catalyst' : 'Create Catalyst'}
        </button>
      </div>

      {#if formError}
        <div class="form-error">{formError}</div>
      {/if}
    </form>
  {/if}

  {#if loading}
    <div class="empty-state" style="padding:20px">Loading catalysts…</div>
  {:else if filtered.length === 0}
    <div class="empty-state" style="padding:24px">
      No {statusFilter === 'all' ? '' : statusFilter + ' '}catalysts tracked for {sym}. Add an exact
      PDUFA date or fuzzy readout window (e.g. Q3 2026 / 2H 2026).
    </div>
  {:else}
    <div class="catalyst-list">
      {#each filtered as c (c.id)}
        {@const payoff = payoffByCatalystId[c.id]}
        {@const rubricRes = rubricByCatalystId[c.id]}
        {@const dotCls = rubricDotClass(rubricRes)}
        <div class="catalyst-item-wrap">
          <article class="catalyst-row" class:resolved={c.outcome !== 'upcoming'}>
            <div class="catalyst-date-col">
              <span class="mono catalyst-date-label">{c.date_label}</span>
              <span
                class="countdown-pill"
                class:soon={c.outcome === 'upcoming' && c.days_until >= 0 && c.days_until <= 30}
                class:overdue={c.outcome === 'upcoming' && c.days_until < 0}
                class:resolved={c.outcome !== 'upcoming'}
              >
                {countdownLabel(c)}
              </span>
            </div>

            <div class="catalyst-main">
              <div class="catalyst-title-line">
                <strong>{c.title}</strong>
                <span class="impact-pill {c.impact}">{c.impact}</span>
                <span class="journal-cat">{typeLabel(c.catalyst_type)}</span>
                {#if c.program_name}
                  <span class="scope-pill watch">{c.program_name}</span>
                {/if}
                {#if c.trial_nct_id}
                  <a
                    class="mono field-hint filing-link"
                    href={`https://clinicaltrials.gov/study/${c.trial_nct_id}`}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    {c.trial_nct_id}
                  </a>
                {/if}
              </div>
              {#if c.notes}
                <div class="field-hint" style="margin-top:4px">{c.notes}</div>
              {/if}
              {#if c.outcome_notes}
                <div class="outcome-note">
                  <strong>Outcome:</strong> {c.outcome_notes}
                </div>
              {/if}
            </div>

            <div class="catalyst-actions">
              {#if payoff && (payoff.up_down_skew || payoff.recommended_max_weight_pct)}
                <div class="cat-risk-cells" title={payoffTooltip(payoff)}>
                  {#if payoff.up_down_skew}
                    <span class="cat-risk-cell">
                      <span class="cat-risk-lbl">Skew</span>
                      <span>{payoff.up_down_skew}×</span>
                    </span>
                  {/if}
                  {#if payoff.recommended_max_weight_pct}
                    <span class="cat-risk-cell">
                      <span class="cat-risk-lbl">Max wt</span>
                      <span>{payoff.recommended_max_weight_pct}%</span>
                    </span>
                  {/if}
                </div>
              {/if}
              <button
                type="button"
                class="tpp-trigger"
                class:locked={Boolean(rubricRes?.rubric)}
                onclick={() => (openTppId = openTppId === c.id ? null : c.id)}
                title={rubricRes?.evaluation?.goalpost_drift_detected
                  ? 'Kill-Switch TPP locked (goalpost drift flagged)'
                  : rubricRes?.rubric
                    ? 'Inspect or update Kill-Switch TPP'
                    : 'Lock pre-catalyst Kill-Switch TPP'}
              >
                {#if dotCls}
                  <span class="moa-dot {dotCls}"></span>
                {/if}
                <span>{rubricRes?.rubric ? 'TPP' : 'Lock TPP'}</span>
              </button>
              <select
                class="outcome-select {c.outcome}"
                aria-label="Catalyst outcome"
                value={c.outcome}
                onchange={(e) => {
                  const sel = e.currentTarget as HTMLSelectElement;
                  void quickOutcomeChange(c, sel.value as CatalystOutcome, sel);
                }}
              >
                {#each OUTCOMES as o}
                  <option value={o.value}>{o.label}</option>
                {/each}
              </select>
              <button type="button" class="btn btn-ghost" onclick={() => openEdit(c)}>Edit</button>
              <button
                type="button"
                class="icon-btn"
                title="Delete catalyst"
                aria-label="Delete catalyst"
                disabled={deletingId === c.id}
                onclick={() => removeCatalyst(c)}
              >
                ×
              </button>
            </div>
          </article>
          {#if openTppId === c.id}
            <KillSwitchRubricPopover
              catalystId={c.id}
              catalystTitle={c.title}
              onClose={() => (openTppId = null)}
              onSaved={(res) => {
                rubricByCatalystId = { ...rubricByCatalystId, [c.id]: res };
              }}
              {onToast}
            />
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</section>
