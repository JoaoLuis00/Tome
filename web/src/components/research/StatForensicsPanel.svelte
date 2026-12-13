<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    phase9aApi,
    type CensoringTippingPoint,
    type EndpointHierarchy,
    type EndpointType,
    type StatForensicsReport,
    type StoredReadoutEndpoint,
  } from '../../lib/phase9aApi';

  interface Props {
    nctId: string;
    programId?: string | null;
    onToast?: (msg: string) => void;
  }

  let { nctId, programId = null, onToast }: Props = $props();

  let expanded = $state(false);
  let loadedNct = $state<string | null>(null);
  let loading = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);

  let endpoints = $state<StoredReadoutEndpoint[]>([]);
  let reports = $state<StatForensicsReport[]>([]);

  // Add endpoint form state
  let addOpen = $state(false);
  let endpointName = $state('');
  let hierarchy = $state<EndpointHierarchy>('primary');
  let endpointType = $state<EndpointType>('binary');
  let subgroupLabel = $state('');
  let higherIsBetter = $state(true);
  let drugN = $state('');
  let drugEvents = $state('');
  let ctrlN = $state('');
  let ctrlEvents = $state('');
  let drugCensored = $state('');
  let ctrlCensored = $state('');
  let hazardRatio = $state('');
  let ciLow = $state('');
  let ciHigh = $state('');
  let pValue = $state('');
  let effectSize = $state('');
  let standardError = $state('');
  let alphaThreshold = $state('0.05');
  let plannedPhase3N = $state('');
  let plannedPhase3Alpha = $state('0.05');
  let notes = $state('');

  const HIERARCHY_LABELS: Record<EndpointHierarchy, string> = {
    primary: 'Primary',
    co_primary: 'Co-Primary',
    key_secondary: 'Key Secondary',
    biomarker_subgroup: 'Biomarker Subgroup',
  };

  const TYPE_LABELS: Record<EndpointType, string> = {
    binary: 'Binary',
    time_to_event: 'Time-to-Event',
    continuous: 'Continuous',
  };

  let unstableCount = $derived(
    reports.filter(
      (r) =>
        r.fragility?.unstable_signal ||
        r.censoring_tipping_point?.tipping_point_reached ||
        r.winners_curse?.underpowered_phase3_flag,
    ).length,
  );

  let loadSeq = 0;

  $effect(() => {
    const id = nctId;
    if (loadedNct && loadedNct !== id) {
      loadedNct = null;
      endpoints = [];
      reports = [];
      error = null;
    }
    if (expanded && id && loadedNct !== id) {
      void loadAll(id);
    }
  });

  async function loadAll(id = nctId) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const [epList, forensics] = await Promise.all([
        phase9aApi.listTrialEndpoints(id),
        phase9aApi.getTrialStatForensics(id),
      ]);
      if (seq !== loadSeq || id !== nctId) return;
      endpoints = epList;
      reports = forensics.reports;
      loadedNct = id;
    } catch (e) {
      if (seq !== loadSeq || id !== nctId) return;
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      if (seq === loadSeq && id === nctId) loading = false;
    }
  }

  function parseOptInt(raw: string | number | null | undefined): number | null {
    if (raw == null || raw === '') return null;
    const n = typeof raw === 'number' ? raw : Number.parseInt(raw.trim(), 10);
    return Number.isFinite(n) ? Math.trunc(n) : null;
  }

  function parseOptDec(raw: string): string | null {
    const t = raw.trim();
    return t ? t : null;
  }

  function resetForm() {
    endpointName = '';
    hierarchy = 'primary';
    endpointType = 'binary';
    subgroupLabel = '';
    higherIsBetter = true;
    drugN = '';
    drugEvents = '';
    ctrlN = '';
    ctrlEvents = '';
    drugCensored = '';
    ctrlCensored = '';
    hazardRatio = '';
    ciLow = '';
    ciHigh = '';
    pValue = '';
    effectSize = '';
    standardError = '';
    alphaThreshold = '0.05';
    plannedPhase3N = '';
    plannedPhase3Alpha = '0.05';
    notes = '';
  }

  async function handleAddEndpoint(e: SubmitEvent) {
    e.preventDefault();
    if (!endpointName.trim()) {
      error = 'Endpoint name is required.';
      return;
    }
    saving = true;
    error = null;
    try {
      await phase9aApi.upsertTrialEndpoint(nctId, {
        program_id: programId ?? null,
        endpoint_name: endpointName.trim(),
        hierarchy,
        endpoint_type: endpointType,
        subgroup_label: subgroupLabel.trim() || null,
        higher_is_better: higherIsBetter,
        drug_n: parseOptInt(drugN),
        drug_events: parseOptInt(drugEvents),
        ctrl_n: parseOptInt(ctrlN),
        ctrl_events: parseOptInt(ctrlEvents),
        drug_censored: parseOptInt(drugCensored),
        ctrl_censored: parseOptInt(ctrlCensored),
        hazard_ratio: parseOptDec(hazardRatio),
        ci_low: parseOptDec(ciLow),
        ci_high: parseOptDec(ciHigh),
        p_value: parseOptDec(pValue),
        effect_size: parseOptDec(effectSize),
        standard_error: parseOptDec(standardError),
        alpha_threshold: parseOptDec(alphaThreshold),
        planned_phase3_n: parseOptInt(plannedPhase3N),
        planned_phase3_alpha: parseOptDec(plannedPhase3Alpha),
        notes: notes.trim(),
      });
      resetForm();
      addOpen = false;
      await loadAll(nctId);
      onToast?.('Endpoint added & stat forensics updated');
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      saving = false;
    }
  }

  async function handleDeleteEndpoint(endpointId: string, name: string) {
    error = null;
    try {
      await phase9aApi.deleteTrialEndpoint(nctId, endpointId);
      await loadAll(nctId);
      onToast?.(`Removed endpoint "${name}"`);
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    }
  }

  function fmtDec(val: string | null | undefined, digits = 3): string {
    if (val == null || val === '') return '—';
    const n = Number(val);
    if (!Number.isFinite(n)) return val;
    return n.toFixed(digits);
  }

  function fmtPct01(val: string | null | undefined): string {
    if (val == null || val === '') return '—';
    const n = Number(val);
    if (!Number.isFinite(n)) return val;
    return `${(n * 100).toFixed(1)}%`;
  }

  function gridPivot(tp: CensoringTippingPoint) {
    const drugPcts = Array.from(new Set(tp.grid.map((c) => c.drug_assumption_pct)));
    const ctrlPcts = Array.from(new Set(tp.grid.map((c) => c.ctrl_assumption_pct)));
    const lookup = new Map(
      tp.grid.map((c) => [`${c.drug_assumption_pct}|${c.ctrl_assumption_pct}`, c]),
    );
    return { drugPcts, ctrlPcts, lookup };
  }

  function powerBarPct(planned: number | null, required: number): number {
    if (!planned || required <= 0) return 0;
    return Math.min(100, Math.round((planned / required) * 100));
  }

  function riskBadgeClass(grade: string): string {
    const g = grade.toLowerCase();
    if (g.includes('high') || g.includes('critical') || g === 'd' || g === 'f') return 'down';
    if (g.includes('moderate') || g.includes('caution') || g === 'c') return 'warn';
    return 'up';
  }
</script>

<section class="p9a-section">
  <button
    type="button"
    class="p9a-disclosure-btn"
    aria-expanded={expanded}
    onclick={() => (expanded = !expanded)}
  >
    <div class="p9a-disclosure-left">
      <span class="p9a-chevron">{expanded ? '▾' : '▸'}</span>
      <div>
        <div class="p9a-disclosure-title">Adversarial Stat Forensics</div>
        <div class="p9a-disclosure-sub">
          Fragility Index · Informative-Censoring Tipping Point · Phase 3 Power Reality
        </div>
      </div>
    </div>
    <div class="p9a-disclosure-right">
      {#if loadedNct === nctId}
        <span class="p9a-pill mono">{endpoints.length} ep</span>
        {#if unstableCount > 0}
          <span class="p9a-pill down">{unstableCount} flag{unstableCount === 1 ? '' : 's'}</span>
        {/if}
      {:else}
        <span class="p9a-pill">Expand</span>
      {/if}
    </div>
  </button>

  {#if expanded}
    <div class="p9a-body">
      {#if error}
        <div class="p9a-banner critical">{error}</div>
      {/if}

      <div class="p9a-toolbar">
        <span class="p9a-muted">
          Structured endpoints for <strong class="p9a-mono">{nctId}</strong>
        </span>
        <div class="p9a-toolbar-group">
          <button
            type="button"
            class="btn sm"
            onclick={() => (addOpen = !addOpen)}
          >
            {addOpen ? 'Cancel' : '+ Add Endpoint'}
          </button>
          <button
            type="button"
            class="btn sm"
            disabled={loading}
            onclick={() => void loadAll(nctId)}
          >
            {loading ? 'Auditing…' : 'Refresh'}
          </button>
        </div>
      </div>

      {#if addOpen}
        <form class="p9a-card" onsubmit={handleAddEndpoint}>
          <div class="p9a-card-head">
            <span class="p9a-card-title">New Readout Endpoint</span>
          </div>
          <div class="p9a-form-grid">
            <div class="p9a-field">
              <label for="sf-ep-name">Endpoint Name *</label>
              <input
                id="sf-ep-name"
                class="input"
                placeholder="e.g. ORR (BICR), mPFS"
                bind:value={endpointName}
                required
              />
            </div>
            <div class="p9a-field">
              <label for="sf-hierarchy">Hierarchy</label>
              <select id="sf-hierarchy" class="input" bind:value={hierarchy}>
                <option value="primary">Primary</option>
                <option value="co_primary">Co-Primary</option>
                <option value="key_secondary">Key Secondary</option>
                <option value="biomarker_subgroup">Biomarker Subgroup</option>
              </select>
            </div>
            <div class="p9a-field">
              <label for="sf-type">Type</label>
              <select id="sf-type" class="input" bind:value={endpointType}>
                <option value="binary">Binary</option>
                <option value="time_to_event">Time-to-Event</option>
                <option value="continuous">Continuous</option>
              </select>
            </div>
            <div class="p9a-field">
              <label for="sf-subgroup">Subgroup Label</label>
              <input
                id="sf-subgroup"
                class="input"
                placeholder="Optional (e.g. PD-L1 ≥50%)"
                bind:value={subgroupLabel}
              />
            </div>
            <div class="p9a-field">
              <label for="sf-drug-n">Drug N</label>
              <input id="sf-drug-n" class="input" type="number" bind:value={drugN} />
            </div>
            <div class="p9a-field">
              <label for="sf-drug-ev">Drug Events</label>
              <input id="sf-drug-ev" class="input" type="number" bind:value={drugEvents} />
            </div>
            <div class="p9a-field">
              <label for="sf-ctrl-n">Control N</label>
              <input id="sf-ctrl-n" class="input" type="number" bind:value={ctrlN} />
            </div>
            <div class="p9a-field">
              <label for="sf-ctrl-ev">Control Events</label>
              <input id="sf-ctrl-ev" class="input" type="number" bind:value={ctrlEvents} />
            </div>
            <div class="p9a-field">
              <label for="sf-drug-cens">Drug Censored</label>
              <input id="sf-drug-cens" class="input" type="number" bind:value={drugCensored} />
            </div>
            <div class="p9a-field">
              <label for="sf-ctrl-cens">Control Censored</label>
              <input id="sf-ctrl-cens" class="input" type="number" bind:value={ctrlCensored} />
            </div>
            {#if endpointType === 'time_to_event'}
              <div class="p9a-field">
                <label for="sf-hr">Hazard Ratio</label>
                <input id="sf-hr" class="input" placeholder="0.65" bind:value={hazardRatio} />
              </div>
              <div class="p9a-field">
                <label for="sf-cil">95% CI Low</label>
                <input id="sf-cil" class="input" placeholder="0.45" bind:value={ciLow} />
              </div>
              <div class="p9a-field">
                <label for="sf-cih">95% CI High</label>
                <input id="sf-cih" class="input" placeholder="0.92" bind:value={ciHigh} />
              </div>
            {/if}
            {#if endpointType === 'continuous'}
              <div class="p9a-field">
                <label for="sf-eff">Effect Size</label>
                <input id="sf-eff" class="input" placeholder="0.45" bind:value={effectSize} />
              </div>
              <div class="p9a-field">
                <label for="sf-se">Standard Error</label>
                <input id="sf-se" class="input" placeholder="0.18" bind:value={standardError} />
              </div>
            {/if}
            <div class="p9a-field">
              <label for="sf-p">p-value</label>
              <input id="sf-p" class="input" placeholder="0.024" bind:value={pValue} />
            </div>
            <div class="p9a-field">
              <label for="sf-alpha">Alpha</label>
              <input id="sf-alpha" class="input" placeholder="0.05" bind:value={alphaThreshold} />
            </div>
            <div class="p9a-field">
              <label for="sf-p3n">Planned Ph3 N</label>
              <input
                id="sf-p3n"
                class="input"
                type="number"
                placeholder="e.g. 300"
                bind:value={plannedPhase3N}
              />
            </div>
            <div class="p9a-field">
              <label for="sf-p3a">Planned Ph3 Alpha</label>
              <input
                id="sf-p3a"
                class="input"
                placeholder="0.05"
                bind:value={plannedPhase3Alpha}
              />
            </div>
          </div>
          <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap">
            <label style="display:inline-flex;align-items:center;gap:6px;font-size:12px">
              <input type="checkbox" bind:checked={higherIsBetter} />
              <span>More events in drug arm is favorable (e.g. ORR / CR)</span>
            </label>
            <button type="submit" class="btn primary sm" disabled={saving}>
              {saving ? 'Saving…' : 'Save & Audit'}
            </button>
          </div>
        </form>
      {/if}

      {#if loading && reports.length === 0}
        <div class="p9a-muted">Running adversarial statistical forensics…</div>
      {:else if reports.length === 0}
        <div class="p9a-muted">
          No structured endpoints stored for {nctId} yet. Add a primary or secondary endpoint above to
          compute Fisher's exact Fragility Index, 2D informative-censoring tipping points, and
          Winner's Curse Phase 3 power reality.
        </div>
      {:else}
        {#each reports as rep (rep.endpoint_id)}
          {@const ep = endpoints.find((x) => x.id === rep.endpoint_id)}
          <div class="p9a-card">
            <div class="p9a-card-head">
              <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                <span class="p9a-card-title">{rep.endpoint_name}</span>
                <span class="p9a-pill">{HIERARCHY_LABELS[rep.hierarchy]}</span>
                <span class="p9a-pill">{TYPE_LABELS[rep.endpoint_type]}</span>
                {#if rep.subgroup_label}
                  <span class="p9a-pill accent">{rep.subgroup_label}</span>
                {/if}
                <span class="p9a-pill {riskBadgeClass(rep.overall_risk_grade)}">
                  Risk: {rep.overall_risk_grade}
                </span>
              </div>
              <button
                type="button"
                class="btn sm"
                onclick={() => void handleDeleteEndpoint(rep.endpoint_id, rep.endpoint_name)}
              >
                Delete
              </button>
            </div>

            {#if ep && (ep.drug_n != null || ep.ctrl_n != null || ep.p_value)}
              <div class="p9a-muted p9a-mono">
                {#if ep.drug_n != null}
                  Drug {ep.drug_events ?? '—'}/{ep.drug_n}
                  {#if ep.drug_censored != null}(cens {ep.drug_censored}){/if}
                {/if}
                {#if ep.ctrl_n != null}
                  · Ctrl {ep.ctrl_events ?? '—'}/{ep.ctrl_n}
                  {#if ep.ctrl_censored != null}(cens {ep.ctrl_censored}){/if}
                {/if}
                {#if ep.hazard_ratio}· HR {ep.hazard_ratio}{/if}
                {#if ep.p_value}· p={ep.p_value}{/if}
              </div>
            {/if}

            <!-- Fragility Index -->
            {#if rep.fragility}
              {@const f = rep.fragility}
              <div class="p9a-kpi-strip">
                <div class="p9a-kpi">
                  <span class="p9a-kpi-label">Fragility Index (FI)</span>
                  <span class="p9a-kpi-val {f.unstable_signal ? 'down' : 'up'}">
                    {f.fragility_index}
                  </span>
                  <span class="p9a-kpi-sub">FQ {fmtDec(f.fragility_quotient, 4)} · N={f.total_n}</span>
                </div>
                <div class="p9a-kpi">
                  <span class="p9a-kpi-label">Fisher p (Base → +FI)</span>
                  <span class="p9a-kpi-val">{fmtDec(f.baseline_p_value, 4)}</span>
                  <span class="p9a-kpi-sub">→ {fmtDec(f.perturbed_p_value, 4)}</span>
                </div>
                <div class="p9a-kpi">
                  <span class="p9a-kpi-label">Signal Stability</span>
                  <div style="display:flex;gap:5px;flex-wrap:wrap;margin-top:2px">
                    {#if f.unstable_signal}
                      <span class="p9a-pill down">Unstable Signal</span>
                    {:else}
                      <span class="p9a-pill up">Robust (FI &gt; 3)</span>
                    {/if}
                    {#if f.exceeds_censored_flag}
                      <span class="p9a-pill warn">Censored &gt; FI</span>
                    {/if}
                  </div>
                </div>
              </div>
              {#if f.note}
                <div class="p9a-muted">{f.note}</div>
              {/if}
            {/if}

            <!-- 2D Informative-Censoring Tipping-Point Mini-Grid -->
            {#if rep.censoring_tipping_point}
              {@const tp = rep.censoring_tipping_point}
              {@const piv = gridPivot(tp)}
              <div class="p9a-divider"></div>
              <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap">
                <span style="font-size:12px;font-weight:600">
                  2D Informative-Censoring Tipping Point
                </span>
                <div style="display:flex;gap:6px;flex-wrap:wrap">
                  <span class="p9a-pill mono">
                    Δ Censored: {tp.differential_censored >= 0 ? '+' : ''}{tp.differential_censored}
                    (Drug {tp.drug_censored} vs Ctrl {tp.ctrl_censored})
                  </span>
                  {#if tp.tipping_point_reached}
                    <span class="p9a-pill down">
                      Breaks at {tp.min_breaking_excess_pct ?? '?'}% excess
                    </span>
                  {:else}
                    <span class="p9a-pill up">Holds across grid</span>
                  {/if}
                </div>
              </div>
              {#if piv.drugPcts.length > 0 && piv.ctrlPcts.length > 0}
                <div class="p9a-table-wrap">
                  <table class="p9a-tp-grid" aria-label="2D informative censoring tipping point grid">
                    <thead>
                      <tr>
                        <th>Drug \ Ctrl</th>
                        {#each piv.ctrlPcts as cp (cp)}
                          <th>{cp}%</th>
                        {/each}
                      </tr>
                    </thead>
                    <tbody>
                      {#each piv.drugPcts as dp (dp)}
                        <tr>
                          <th>{dp}%</th>
                          {#each piv.ctrlPcts as cp (cp)}
                            {@const cell = piv.lookup.get(`${dp}|${cp}`)}
                            {#if cell}
                              <td
                                class="p9a-tp-cell {cell.significance_broken ? 'broken' : 'holds'}"
                                title={`Drug +${cell.imputed_drug_events}, Ctrl +${cell.imputed_ctrl_events} → p=${cell.adjusted_p_value}`}
                              >
                                {fmtDec(cell.adjusted_p_value, 3)}
                              </td>
                            {:else}
                              <td class="p9a-tp-cell">—</td>
                            {/if}
                          {/each}
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
              {#if tp.note}
                <div class="p9a-muted">{tp.note}</div>
              {/if}
            {/if}

            <!-- Phase 3 Power Reality Bar (Winner's Curse Shrinkage) -->
            {#if rep.winners_curse}
              {@const wc = rep.winners_curse}
              {@const barPct = powerBarPct(wc.planned_phase3_n, wc.true_required_phase3_n_80)}
              <div class="p9a-divider"></div>
              <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap">
                <span style="font-size:12px;font-weight:600">
                  Phase 3 Power Reality (Winner's Curse)
                </span>
                {#if wc.underpowered_phase3_flag}
                  <span class="p9a-pill down">Underpowered Phase 3</span>
                {:else}
                  <span class="p9a-pill up">Adequately Powered</span>
                {/if}
              </div>
              <div class="p9a-kpi-strip">
                <div class="p9a-kpi">
                  <span class="p9a-kpi-label">Effect ({wc.effect_metric})</span>
                  <span class="p9a-kpi-val">
                    {fmtDec(wc.observed_effect_size, 3)} → {fmtDec(wc.debiased_effect_size, 3)}
                  </span>
                  <span class="p9a-kpi-sub">
                    Shrinkage {fmtDec(wc.shrinkage_factor, 2)}x · z={fmtDec(wc.observed_z_score, 2)}
                  </span>
                </div>
                <div class="p9a-kpi">
                  <span class="p9a-kpi-label">Required Ph3 N (80% / 90%)</span>
                  <span class="p9a-kpi-val">
                    {wc.true_required_phase3_n_80} / {wc.true_required_phase3_n_90}
                  </span>
                  <span class="p9a-kpi-sub">
                    Sponsor Planned N: {wc.planned_phase3_n ?? '—'}
                  </span>
                </div>
                <div class="p9a-kpi">
                  <span class="p9a-kpi-label">Implied True Power</span>
                  <span class="p9a-kpi-val {wc.underpowered_phase3_flag ? 'down' : 'up'}">
                    {fmtPct01(wc.implied_phase3_power)}
                  </span>
                  <span class="p9a-kpi-sub">At de-biased effect</span>
                </div>
              </div>
              {#if wc.planned_phase3_n != null && wc.true_required_phase3_n_80 > 0}
                <div style="display:flex;flex-direction:column;gap:4px">
                  <div
                    style="display:flex;justify-content:space-between;font-size:11px"
                    class="p9a-muted p9a-mono"
                  >
                    <span>Sponsor Planned N = {wc.planned_phase3_n}</span>
                    <span>True Required N (80%) = {wc.true_required_phase3_n_80} ({barPct}%)</span>
                  </div>
                  <div class="p9a-power-bar-track">
                    <div
                      class="p9a-power-bar-fill {wc.underpowered_phase3_flag
                        ? barPct < 60
                          ? 'under'
                          : 'warn'
                        : 'ok'}"
                      style="width: {barPct}%"
                    ></div>
                  </div>
                </div>
              {/if}
              {#if wc.note}
                <div class="p9a-muted">{wc.note}</div>
              {/if}
            {/if}

            <!-- Audit Flags -->
            {#if rep.flags.length > 0}
              <div style="display:flex;flex-direction:column;gap:4px">
                {#each rep.flags as fl, idx (idx)}
                  <div
                    class="p9a-banner {fl.severity === 'critical' ? 'critical' : ''}"
                    style="padding:6px 10px"
                  >
                    <div class="p9a-banner-title">
                      <span>{fl.title}</span>
                      <span class="p9a-pill {fl.severity === 'critical' ? 'down' : 'warn'}">
                        {fl.severity}
                      </span>
                    </div>
                    <span>{fl.detail}</span>
                  </div>
                {/each}
              </div>
            {/if}
          </div>
        {/each}
      {/if}
    </div>
  {/if}
</section>
