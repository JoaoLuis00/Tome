<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    DELIVERY_PK_LABELS,
    READOUT_OUTCOME_LABELS,
    SHOCKWAVE_CLASS_LABELS,
    TARGET_OVERLAP_LABELS,
    asymmetricAlphaApi,
    type DeliveryPkProfile,
    type ReadoutOutcome,
    type SavedShockwaveScanResponse,
    type ShockwaveEventInput,
    type ShockwavePeerClassification,
    type ShockwaveScanReport,
    type TargetPathwayOverlap,
  } from '../../lib/asymmetricAlphaApi';
  import type { DrugModality } from '../../lib/researchTypes';

  interface Props {
    defaultTarget?: string;
    onToast?: (msg: string) => void;
  }

  let { defaultTarget = '', onToast }: Props = $props();

  let savedScans = $state<SavedShockwaveScanResponse[]>([]);
  let activeScanId = $state<string | null>(null);
  let scanLabel = $state('');
  let loadingScans = $state(false);
  let scanning = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let report = $state<ShockwaveScanReport | null>(null);

  // Event readout form state
  let eventTicker = $state('');
  let eventProgram = $state('');
  let target = $state('');
  let pathway = $state('');
  let indication = $state('');
  let outcome = $state<ReadoutOutcome>('off_target_safety_blowup');
  let eventModality = $state<DrugModality>('small_molecule');
  let eventDeliveryPk = $state<DeliveryPkProfile>('oral_systemic');
  let eventSelectivityRatio = $state('');
  let failureNotes = $state('');

  let peers = $state<
    Array<{
      ticker: string;
      company_name: string;
      program_name: string;
      modality: DrugModality;
      delivery_pk: DeliveryPkProfile;
      target_overlap: TargetPathwayOverlap;
      stock_drawdown_pct: string;
      selectivity_ratio: string;
      differentiation_note: string;
    }>
  >([
    {
      ticker: '',
      company_name: '',
      program_name: '',
      modality: 'small_molecule',
      delivery_pk: 'oral_cns_penetrant',
      target_overlap: 'exact_target',
      stock_drawdown_pct: '-18.0',
      selectivity_ratio: '100',
      differentiation_note: '',
    },
  ]);

  const OUTCOMES = Object.keys(READOUT_OUTCOME_LABELS) as ReadoutOutcome[];
  const DELIVERY_PROFILES = Object.keys(DELIVERY_PK_LABELS) as DeliveryPkProfile[];
  const OVERLAPS = Object.keys(TARGET_OVERLAP_LABELS) as TargetPathwayOverlap[];
  const MODALITIES: DrugModality[] = [
    'small_molecule',
    'antibody',
    'adc',
    'bispecific',
    'degrader',
    'radioligand',
    'mrna',
    'gene_therapy',
    'gene_editing',
    'cell_therapy',
    'peptide',
    'rnai',
    'aso',
    'other',
  ];

  let lastDefaultTarget = '';

  $effect(() => {
    if (defaultTarget && defaultTarget !== lastDefaultTarget) {
      lastDefaultTarget = defaultTarget;
      if (!activeScanId) {
        target = defaultTarget;
      }
    }
  });

  function classTone(cls: ShockwavePeerClassification): string {
    switch (cls) {
      case 'sympathy_crash_opportunity':
        return 'up';
      case 'validation_tailwind':
        return 'accent';
      case 'read_through_risk':
        return 'down';
      default:
        return '';
    }
  }

  async function loadSavedScans() {
    loadingScans = true;
    try {
      const res = await asymmetricAlphaApi.listShockwaveScans();
      savedScans = res.scans;
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Failed to load saved shockwave scans';
    } finally {
      loadingScans = false;
    }
  }

  $effect(() => {
    void loadSavedScans();
  });

  function loadScanIntoForm(scan: SavedShockwaveScanResponse) {
    activeScanId = scan.id;
    scanLabel = scan.label;
    const inp = scan.input;
    eventTicker = inp.event_ticker;
    eventProgram = inp.event_program;
    target = inp.target;
    pathway = inp.pathway;
    indication = inp.indication;
    outcome = inp.outcome;
    eventModality = inp.event_modality;
    eventDeliveryPk = inp.event_delivery_pk;
    eventSelectivityRatio = inp.event_selectivity_ratio ?? '';
    failureNotes = inp.failure_mechanism_notes ?? '';
    peers = inp.peers.map((p) => ({
      ticker: p.ticker,
      company_name: p.company_name,
      program_name: p.program_name,
      modality: p.modality,
      delivery_pk: p.delivery_pk,
      target_overlap: p.target_overlap,
      stock_drawdown_pct: p.stock_drawdown_pct,
      selectivity_ratio: p.selectivity_ratio ?? '',
      differentiation_note: (p.differentiation_notes ?? []).join('; '),
    }));
    report = scan.report;
    error = null;
  }

  function resetNewScan() {
    activeScanId = null;
    scanLabel = '';
    eventTicker = '';
    eventProgram = '';
    target = defaultTarget || '';
    pathway = '';
    indication = '';
    outcome = 'off_target_safety_blowup';
    eventModality = 'small_molecule';
    eventDeliveryPk = 'oral_systemic';
    eventSelectivityRatio = '';
    failureNotes = '';
    peers = [
      {
        ticker: '',
        company_name: '',
        program_name: '',
        modality: 'small_molecule',
        delivery_pk: 'oral_cns_penetrant',
        target_overlap: 'exact_target',
        stock_drawdown_pct: '-18.0',
        selectivity_ratio: '100',
        differentiation_note: '',
      },
    ];
    report = null;
    error = null;
  }

  function addPeer() {
    peers = [
      ...peers,
      {
        ticker: '',
        company_name: '',
        program_name: '',
        modality: eventModality,
        delivery_pk: eventDeliveryPk,
        target_overlap: 'exact_target',
        stock_drawdown_pct: '-12.0',
        selectivity_ratio: '',
        differentiation_note: '',
      },
    ];
  }

  function buildInput(): ShockwaveEventInput {
    return {
      event_ticker: eventTicker.trim().toUpperCase(),
      event_program: eventProgram.trim(),
      target: target.trim(),
      pathway: pathway.trim(),
      indication: indication.trim(),
      outcome,
      event_modality: eventModality,
      event_delivery_pk: eventDeliveryPk,
      event_selectivity_ratio: eventSelectivityRatio.trim() || null,
      failure_mechanism_notes: failureNotes.trim() || null,
      peers: peers
        .filter((p) => p.ticker.trim() || p.program_name.trim())
        .map((p) => ({
          ticker: p.ticker.trim().toUpperCase(),
          company_name: p.company_name.trim() || p.ticker.trim().toUpperCase(),
          program_name: p.program_name.trim() || 'Peer Program',
          target: target.trim(),
          pathway: pathway.trim(),
          indication: indication.trim(),
          modality: p.modality,
          delivery_pk: p.delivery_pk,
          target_overlap: p.target_overlap,
          stock_drawdown_pct: p.stock_drawdown_pct.trim() || '0',
          selectivity_ratio: p.selectivity_ratio.trim() || null,
          differentiation_notes: p.differentiation_note
            .split(';')
            .map((s) => s.trim())
            .filter(Boolean),
        })),
    };
  }

  async function runScan(e?: SubmitEvent) {
    e?.preventDefault();
    if (!eventTicker.trim() || !target.trim()) {
      error = 'Event ticker and target are required to run a shockwave scan.';
      return;
    }
    scanning = true;
    error = null;
    try {
      report = await asymmetricAlphaApi.scanShockwave(buildInput());
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Shockwave scan failed';
    } finally {
      scanning = false;
    }
  }

  async function saveScan() {
    if (!eventTicker.trim() || !target.trim()) {
      error = 'Event ticker and target are required to save a shockwave scan.';
      return;
    }
    saving = true;
    error = null;
    try {
      const res = await asymmetricAlphaApi.saveShockwaveScan({
        id: activeScanId ?? undefined,
        label: scanLabel.trim() || undefined,
        input: buildInput(),
      });
      activeScanId = res.id;
      scanLabel = res.label;
      report = res.report;
      await loadSavedScans();
      onToast?.(`Saved shockwave scan: ${res.label}`);
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to save shockwave scan';
    } finally {
      saving = false;
    }
  }

  async function removeScan(id: string) {
    try {
      await asymmetricAlphaApi.deleteShockwaveScan(id);
      if (activeScanId === id) {
        activeScanId = null;
      }
      await loadSavedScans();
      onToast?.('Shockwave scan deleted');
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to delete scan';
    }
  }
</script>

<section class="res-card">
  <div class="p9c-panel">
    <div class="p9c-header">
      <div class="p9c-title-group">
        <h3 class="p9c-title">Event-Driven Shockwave Hunter</h3>
        <span class="p9c-subtitle">
          Separate mechanistic sympathy-crash alpha from true class read-through risk
        </span>
      </div>
      <div class="p9c-actions">
        <button type="button" class="btn sm" onclick={resetNewScan}>New Scan</button>
      </div>
    </div>

    <!-- Saved Scans Strip -->
    {#if savedScans.length > 0 || loadingScans}
      <div class="p9c-saved-list">
        {#each savedScans as scan (scan.id)}
          <div class="p9c-saved-chip" class:active={activeScanId === scan.id}>
            <button
              type="button"
              style="background:none;border:none;color:inherit;cursor:pointer;padding:0;font:inherit"
              onclick={() => loadScanIntoForm(scan)}
            >
              {scan.label}
            </button>
            <button
              type="button"
              style="background:none;border:none;color:var(--fg-muted);cursor:pointer;padding:0 2px;font-size:12px"
              title="Delete saved scan"
              onclick={() => removeScan(scan.id)}
            >
              ×
            </button>
          </div>
        {/each}
      </div>
    {/if}

    {#if error}
      <div class="p9c-error">{error}</div>
    {/if}

    <!-- Catalyst Readout Input Form -->
    <form class="p9c-editor" onsubmit={runScan}>
      <div class="p9c-form-grid">
        <label class="p9c-field">
          <span>Scan Label (optional)</span>
          <input class="input" type="text" bind:value={scanLabel} placeholder="Auto-generated if blank" />
        </label>
        <label class="p9c-field">
          <span>Readout Ticker</span>
          <input class="input p9c-mono" type="text" bind:value={eventTicker} placeholder="e.g. RIVAL" required />
        </label>
        <label class="p9c-field">
          <span>Readout Program</span>
          <input class="input" type="text" bind:value={eventProgram} placeholder="e.g. RVL-101" required />
        </label>
        <label class="p9c-field">
          <span>Target</span>
          <input class="input p9c-mono" type="text" bind:value={target} placeholder="e.g. TYK2" required />
        </label>
        <label class="p9c-field">
          <span>Pathway</span>
          <input class="input" type="text" bind:value={pathway} placeholder="e.g. JAK/STAT" />
        </label>
        <label class="p9c-field">
          <span>Indication</span>
          <input class="input" type="text" bind:value={indication} placeholder="e.g. Psoriasis" />
        </label>
        <label class="p9c-field">
          <span>Readout Outcome</span>
          <select class="input" bind:value={outcome}>
            {#each OUTCOMES as o}
              <option value={o}>{READOUT_OUTCOME_LABELS[o]}</option>
            {/each}
          </select>
        </label>
        <label class="p9c-field">
          <span>Event Modality</span>
          <select class="input" bind:value={eventModality}>
            {#each MODALITIES as m}
              <option value={m}>{m.replace(/_/g, ' ')}</option>
            {/each}
          </select>
        </label>
        <label class="p9c-field">
          <span>Event Delivery / PK</span>
          <select class="input" bind:value={eventDeliveryPk}>
            {#each DELIVERY_PROFILES as pk}
              <option value={pk}>{DELIVERY_PK_LABELS[pk]}</option>
            {/each}
          </select>
        </label>
        <label class="p9c-field">
          <span>Event Selectivity Fold (opt)</span>
          <input class="input p9c-mono" type="text" inputmode="decimal" bind:value={eventSelectivityRatio} placeholder="e.g. 5" />
        </label>
      </div>

      <label class="p9c-field">
        <span>Failure / Mechanism Notes (optional)</span>
        <input
          class="input"
          type="text"
          bind:value={failureNotes}
          placeholder="e.g. Off-target JAK2 inhibition caused dose-limiting cytopenia"
        />
      </label>

      <!-- Peer List -->
      <div class="p9c-sublist">
        <div class="p9c-section-label">
          <span>Peer Programs to Classify ({peers.length})</span>
          <button type="button" class="btn sm" onclick={addPeer}>+ Peer</button>
        </div>
        {#each peers as p, i (i)}
          <div class="p9c-sublist-row">
            <input class="input p9c-mono" type="text" bind:value={p.ticker} placeholder="Peer Ticker" />
            <input class="input" type="text" bind:value={p.program_name} placeholder="Program Name" />
            <select class="input" bind:value={p.modality}>
              {#each MODALITIES as m}
                <option value={m}>{m.replace(/_/g, ' ')}</option>
              {/each}
            </select>
            <select class="input" bind:value={p.delivery_pk}>
              {#each DELIVERY_PROFILES as pk}
                <option value={pk}>{DELIVERY_PK_LABELS[pk]}</option>
              {/each}
            </select>
            <select class="input" bind:value={p.target_overlap}>
              {#each OVERLAPS as ov}
                <option value={ov}>{TARGET_OVERLAP_LABELS[ov]}</option>
              {/each}
            </select>
            <input class="input p9c-mono" type="text" bind:value={p.stock_drawdown_pct} placeholder="Move % (e.g. -22)" />
            <input class="input p9c-mono" type="text" bind:value={p.selectivity_ratio} placeholder="Selectivity x" />
            <input class="input" type="text" bind:value={p.differentiation_note} placeholder="Differentiation note" />
            <button
              type="button"
              class="btn sm"
              onclick={() => (peers = peers.filter((_, idx) => idx !== i))}
            >
              Remove
            </button>
          </div>
        {/each}
      </div>

      <div class="p9c-actions" style="justify-content: flex-end;">
        <button type="submit" class="btn sm btn-primary" disabled={scanning}>
          {scanning ? 'Scanning…' : 'Run Shockwave Scan'}
        </button>
        <button type="button" class="btn sm" disabled={saving} onclick={saveScan}>
          {saving ? 'Saving…' : activeScanId ? 'Update Saved Scan' : 'Save Scan'}
        </button>
      </div>
    </form>

    <!-- Shockwave Classification Report -->
    {#if report}
      <div class="p9c-hero-strip">
        <div class="p9c-title-group">
          <strong class="p9c-mono">{report.event_ticker}</strong>
          <span>{report.event_program} ({report.target})</span>
          <span class="p9c-pill accent">{READOUT_OUTCOME_LABELS[report.outcome]}</span>
        </div>
        <div class="p9c-kpi-row">
          <div class="p9c-kpi">
            <span class="p9c-kpi-label">Sympathy Crash</span>
            <span class="p9c-kpi-val up">{report.sympathy_crash_count}</span>
          </div>
          <div class="p9c-kpi">
            <span class="p9c-kpi-label">Validation Tailwind</span>
            <span class="p9c-kpi-val">{report.validation_tailwind_count}</span>
          </div>
          <div class="p9c-kpi">
            <span class="p9c-kpi-label">Read-Through Risk</span>
            <span class="p9c-kpi-val down">{report.read_through_risk_count}</span>
          </div>
          {#if report.top_alpha_opportunity}
            <div class="p9c-kpi">
              <span class="p9c-kpi-label">Top Alpha</span>
              <span class="p9c-kpi-val up">{report.top_alpha_opportunity}</span>
            </div>
          {/if}
        </div>
      </div>

      {#if report.assessments.length > 0}
        <div class="p9c-table-wrap">
          <table class="p9c-table">
            <thead>
              <tr>
                <th>Peer</th>
                <th>Classification</th>
                <th class="num">Move %</th>
                <th class="num">Selectivity Mismatch</th>
                <th class="num">Shockwave Alpha</th>
                <th>Mechanistic Rationale</th>
              </tr>
            </thead>
            <tbody>
              {#each report.assessments as row, idx (idx)}
                <tr>
                  <td>
                    <strong class="p9c-mono">{row.ticker}</strong>
                    <div class="p9c-subtitle">{row.program_name}</div>
                  </td>
                  <td>
                    <span class="p9c-pill {classTone(row.classification)}">
                      {SHOCKWAVE_CLASS_LABELS[row.classification]}
                    </span>
                  </td>
                  <td class="num">
                    {Number(row.stock_drawdown_pct).toFixed(1)}%
                  </td>
                  <td class="num">
                    {Number(row.selectivity_mismatch_score).toFixed(1)}
                  </td>
                  <td class="num">
                    <strong>{Number(row.shockwave_alpha_score).toFixed(1)}</strong>
                  </td>
                  <td>
                    <ul class="p9c-rationale-list">
                      {#each row.mechanistic_rationale as line, rIdx (rIdx)}
                        <li>{line}</li>
                      {/each}
                    </ul>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {:else}
        <div class="p9c-empty">No peer assessments returned. Add at least one peer program above.</div>
      {/if}
    {/if}
  </div>
</section>
