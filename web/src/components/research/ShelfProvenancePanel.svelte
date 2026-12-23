<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    NON_SCIENTIFIC_DRIVER_LABELS,
    PROVENANCE_SOURCE_LABELS,
    SHELVING_REASON_LABELS,
    asymmetricAlphaApi,
    type PatentTransferHop,
    type PriorClinicalTrialRecord,
    type ShelfArbitrageReport,
    type ShelfProvenanceInput,
    type ShelvingReason,
  } from '../../lib/asymmetricAlphaApi';
  import { PROGRAM_STAGE_LABELS, type ProgramStage } from '../../lib/researchTypes';

  interface Props {
    programId: string;
    programName: string;
    currentStage: ProgramStage;
    currentTicker?: string;
    currentSponsor?: string;
    onToast?: (msg: string) => void;
  }

  let {
    programId,
    programName,
    currentStage,
    currentTicker = '',
    currentSponsor = '',
    onToast,
  }: Props = $props();

  let loading = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let report = $state<ShelfArbitrageReport | null>(null);
  let updatedAt = $state<string | null>(null);
  let editorOpen = $state(false);

  // Draft fields
  let draftTicker = $state('');
  let draftSponsor = $state('');
  let draftInchiKey = $state('');
  let draftSynonymsText = $state('');
  let draftShelvingNotesText = $state('');
  let draftHighestPhase = $state<ProgramStage | ''>('');
  let draftFocusedAcquirer = $state(true);
  let draftUpfrontM = $state('');
  let draftPriorTrials = $state<PriorClinicalTrialRecord[]>([]);
  let draftPatentTransfers = $state<PatentTransferHop[]>([]);

  const ALL_STAGES = Object.keys(PROGRAM_STAGE_LABELS) as ProgramStage[];
  let loadSeq = 0;

  function scoreTone(scoreStr: string): string {
    const n = Number(scoreStr);
    if (!Number.isFinite(n)) return '';
    if (n >= 70) return 'up';
    if (n >= 45) return 'accent';
    if (n < 25) return 'down';
    return 'warn';
  }

  function shelvingTone(reason: ShelvingReason): string {
    switch (reason) {
      case 'non_scientific_shelving':
        return 'up';
      case 'scientific_failure':
        return 'down';
      default:
        return 'warn';
    }
  }

  function hydrateDraft(input: ShelfProvenanceInput | null) {
    if (input) {
      draftTicker = input.current_ticker;
      draftSponsor = input.current_sponsor;
      draftInchiKey = input.inchikey ?? '';
      draftSynonymsText = input.synonyms.join(', ');
      draftShelvingNotesText = input.shelving_notes.join('\n');
      draftHighestPhase = input.highest_derisked_phase_at_shelving ?? '';
      draftFocusedAcquirer = input.is_focused_biotech_acquirer;
      draftUpfrontM = input.upfront_deal_value_usd_m ?? '';
      draftPriorTrials = input.prior_trials.map((t) => ({
        ...t,
        collaborators: [...(t.collaborators ?? [])],
        other_names: [...(t.other_names ?? [])],
      }));
      draftPatentTransfers = input.patent_transfers.map((p) => ({ ...p }));
    } else {
      draftTicker = currentTicker;
      draftSponsor = currentSponsor;
      draftInchiKey = '';
      draftSynonymsText = '';
      draftShelvingNotesText = '';
      draftHighestPhase = '';
      draftFocusedAcquirer = true;
      draftUpfrontM = '';
      draftPriorTrials = [];
      draftPatentTransfers = [];
    }
  }

  async function loadData(pid: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await asymmetricAlphaApi.getProgramShelfProvenance(pid);
      if (seq !== loadSeq) return;
      report = res.report;
      updatedAt = res.updated_at;
      hydrateDraft(res.input);
    } catch (e) {
      if (seq !== loadSeq) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load shelf provenance';
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  $effect(() => {
    void loadData(programId);
  });

  function addPriorTrial() {
    draftPriorTrials = [
      ...draftPriorTrials,
      {
        nct_id: '',
        lead_sponsor: '',
        collaborators: [],
        other_names: [],
        max_phase: 'phase2',
        overall_status: 'Completed',
        why_stopped: null,
      },
    ];
  }

  function addPatentTransfer() {
    draftPatentTransfers = [
      ...draftPatentTransfers,
      {
        patent_or_application_id: '',
        assignor: '',
        assignee: draftSponsor || currentSponsor || '',
        recorded_date: null,
        conveyance_text: 'Assignment of Assignors Interest',
      },
    ];
  }

  async function saveProvenance(e: SubmitEvent) {
    e.preventDefault();
    if (saving) return;
    saving = true;
    error = null;
    try {
      const payload: ShelfProvenanceInput = {
        current_ticker: draftTicker.trim().toUpperCase() || currentTicker || 'TBD',
        current_sponsor: draftSponsor.trim() || currentSponsor || 'Sponsor',
        program_name: programName,
        inchikey: draftInchiKey.trim() || null,
        synonyms: draftSynonymsText
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        prior_trials: draftPriorTrials.filter((t) => t.nct_id.trim() || t.lead_sponsor.trim()),
        patent_transfers: draftPatentTransfers.filter(
          (p) => p.patent_or_application_id.trim() || p.assignor.trim(),
        ),
        current_stage: currentStage,
        highest_derisked_phase_at_shelving: draftHighestPhase ? draftHighestPhase : null,
        shelving_notes: draftShelvingNotesText
          .split('\n')
          .map((s) => s.trim())
          .filter(Boolean),
        is_focused_biotech_acquirer: draftFocusedAcquirer,
        upfront_deal_value_usd_m: draftUpfrontM.trim() || null,
      };
      const res = await asymmetricAlphaApi.putProgramShelfProvenance(programId, payload);
      report = res.report;
      updatedAt = res.updated_at;
      hydrateDraft(res.input);
      editorOpen = false;
      onToast?.('Shelf-arbitrage provenance saved');
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to save shelf provenance';
    } finally {
      saving = false;
    }
  }
</script>

<div class="p9c-panel">
  <div class="p9c-header">
    <div class="p9c-title-group">
      <h4 class="p9c-title">Big Pharma Shelf-Arbitrage Provenance</h4>
      {#if updatedAt}
        <span class="p9c-subtitle p9c-mono">Updated {updatedAt.slice(0, 10)}</span>
      {/if}
    </div>
    <div class="p9c-actions">
      <button type="button" class="btn sm" onclick={() => (editorOpen = !editorOpen)}>
        {editorOpen ? 'Close Editor' : report ? 'Edit Lineage' : 'Audit Shelf Lineage'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="p9c-error">{error}</div>
  {/if}

  {#if loading && !report}
    <div class="p9c-empty">Loading shelf provenance audit…</div>
  {:else if report}
    <div class="p9c-hero-strip">
      <div class="p9c-score-block">
        <span class="p9c-score-num {scoreTone(report.shelf_arbitrage_score)}">
          {Number(report.shelf_arbitrage_score).toFixed(1)}
        </span>
        <span class="p9c-score-denom">/ 100</span>
        <span class="p9c-pill {shelvingTone(report.shelving_reason)}">
          {SHELVING_REASON_LABELS[report.shelving_reason]}
        </span>
      </div>
      <div class="p9c-kpi-row">
        <div class="p9c-kpi">
          <span class="p9c-kpi-label">Originator</span>
          <span class="p9c-kpi-val {report.big_pharma_origin_detected ? 'accent' : ''}">
            {report.ancestral_big_pharma.length > 0
              ? report.ancestral_big_pharma.join(', ')
              : 'No Big Pharma Link'}
          </span>
        </div>
        <div class="p9c-kpi">
          <span class="p9c-kpi-label">De-Risked Phase</span>
          <span class="p9c-kpi-val">
            {PROGRAM_STAGE_LABELS[report.highest_derisked_phase] ?? report.highest_derisked_phase}
          </span>
        </div>
      </div>
    </div>

    {#if report.non_scientific_drivers.length > 0}
      <div class="p9c-actions">
        {#each report.non_scientific_drivers as drv (drv)}
          <span class="p9c-pill up">{NON_SCIENTIFIC_DRIVER_LABELS[drv]}</span>
        {/each}
      </div>
    {/if}

    <!-- Provenance Evidence Trail -->
    {#if report.matched_evidence.length > 0}
      <div class="p9c-card">
        <div class="p9c-card-head">
          <span class="p9c-card-title">Ancestral Provenance Trail ({report.matched_evidence.length})</span>
        </div>
        <div class="p9c-signal-list">
          {#each report.matched_evidence as ev, idx (idx)}
            <div class="p9c-signal-card accent">
              <div class="p9c-signal-head">
                <span class="p9c-signal-title">
                  {ev.canonical_big_pharma}
                  <span class="p9c-subtitle">({ev.matched_sponsor})</span>
                </span>
                <div class="p9c-actions">
                  <span class="p9c-pill accent">{PROVENANCE_SOURCE_LABELS[ev.source] ?? ev.source}</span>
                  <span class="p9c-pill mono">{ev.identifier}</span>
                </div>
              </div>
              <p class="p9c-signal-summary">{ev.detail}</p>
            </div>
          {/each}
        </div>
      </div>
    {/if}

    {#if report.rationale.length > 0}
      <div class="p9c-card">
        <span class="p9c-card-title">Arbitrage Rationale</span>
        <ul class="p9c-rationale-list">
          {#each report.rationale as line, idx (idx)}
            <li>{line}</li>
          {/each}
        </ul>
      </div>
    {/if}
  {:else if !editorOpen}
    <div class="p9c-empty">
      No Big Pharma shelf-arbitrage lineage audited for <strong>{programName}</strong> yet.
      Click <strong>Audit Shelf Lineage</strong> to record PubChem InChIKeys, legacy CT.gov sponsor codes,
      USPTO patent transfer hops, and non-scientific shelving drivers.
    </div>
  {/if}

  {#if editorOpen}
    <form class="p9c-editor" onsubmit={saveProvenance}>
      <div class="p9c-form-grid">
        <label class="p9c-field">
          <span>Current Ticker</span>
          <input class="input p9c-mono" type="text" bind:value={draftTicker} placeholder="e.g. NUVL" />
        </label>
        <label class="p9c-field">
          <span>Current Sponsor</span>
          <input class="input" type="text" bind:value={draftSponsor} placeholder="e.g. Focused Biotech Inc." />
        </label>
        <label class="p9c-field">
          <span>PubChem InChIKey</span>
          <input class="input p9c-mono" type="text" bind:value={draftInchiKey} placeholder="27-char InChIKey" />
        </label>
        <label class="p9c-field">
          <span>Upfront Deal Value ($M)</span>
          <input class="input p9c-mono" type="text" inputmode="decimal" bind:value={draftUpfrontM} placeholder="e.g. 25" />
        </label>
        <label class="p9c-field">
          <span>Highest De-Risked Phase at Shelving</span>
          <select class="input" bind:value={draftHighestPhase}>
            <option value="">Infer from prior trials</option>
            {#each ALL_STAGES as st}
              <option value={st}>{PROGRAM_STAGE_LABELS[st]}</option>
            {/each}
          </select>
        </label>
        <label class="p9c-check-row" style="align-self: end; padding-bottom: 6px;">
          <input type="checkbox" bind:checked={draftFocusedAcquirer} />
          <span>Focused biotech acquirer</span>
        </label>
      </div>

      <label class="p9c-field">
        <span>Legacy Synonyms / Pharma Codes (comma-separated, e.g. PF-06821497, BMS-986165)</span>
        <input class="input p9c-mono" type="text" bind:value={draftSynonymsText} placeholder="PF-..., AZD-..., LSN-..." />
      </label>

      <label class="p9c-field">
        <span>Shelving Context Notes (one per line — e.g. "Shelved after Pfizer-Seagen merger portfolio overlap")</span>
        <textarea class="input" rows="2" bind:value={draftShelvingNotesText}></textarea>
      </label>

      <!-- Prior CT.gov Trials -->
      <div class="p9c-sublist">
        <div class="p9c-section-label">
          <span>Prior CT.gov Trials ({draftPriorTrials.length})</span>
          <button type="button" class="btn sm" onclick={addPriorTrial}>+ Prior Trial</button>
        </div>
        {#each draftPriorTrials as tr, i (i)}
          <div class="p9c-sublist-row">
            <input class="input p9c-mono" type="text" bind:value={tr.nct_id} placeholder="NCT ID" />
            <input class="input" type="text" bind:value={tr.lead_sponsor} placeholder="Lead Sponsor (e.g. Pfizer)" />
            <input
              class="input p9c-mono"
              type="text"
              value={(tr.other_names ?? []).join(', ')}
              onchange={(e) => {
                tr.other_names = (e.currentTarget as HTMLInputElement).value
                  .split(',')
                  .map((s) => s.trim())
                  .filter(Boolean);
              }}
              placeholder="otherName codes"
            />
            <select class="input" bind:value={tr.max_phase}>
              {#each ALL_STAGES as st}
                <option value={st}>{PROGRAM_STAGE_LABELS[st]}</option>
              {/each}
            </select>
            <input class="input" type="text" bind:value={tr.why_stopped} placeholder="Why stopped (opt)" />
            <button
              type="button"
              class="btn sm"
              onclick={() => (draftPriorTrials = draftPriorTrials.filter((_, idx) => idx !== i))}
            >
              Remove
            </button>
          </div>
        {/each}
      </div>

      <!-- USPTO Patent Assignment Hops -->
      <div class="p9c-sublist">
        <div class="p9c-section-label">
          <span>USPTO Patent Assignment Hops ({draftPatentTransfers.length})</span>
          <button type="button" class="btn sm" onclick={addPatentTransfer}>+ Assignment Hop</button>
        </div>
        {#each draftPatentTransfers as hop, i (i)}
          <div class="p9c-sublist-row">
            <input class="input p9c-mono" type="text" bind:value={hop.patent_or_application_id} placeholder="US10987654B2" />
            <input class="input" type="text" bind:value={hop.assignor} placeholder="Assignor (e.g. AstraZeneca AB)" />
            <input class="input" type="text" bind:value={hop.assignee} placeholder="Assignee" />
            <input class="input p9c-mono" type="date" bind:value={hop.recorded_date} />
            <button
              type="button"
              class="btn sm"
              onclick={() => (draftPatentTransfers = draftPatentTransfers.filter((_, idx) => idx !== i))}
            >
              Remove
            </button>
          </div>
        {/each}
      </div>

      <div class="p9c-actions" style="justify-content: flex-end;">
        <button type="button" class="btn sm" onclick={() => (editorOpen = false)}>Cancel</button>
        <button type="submit" class="btn sm btn-primary" disabled={saving}>
          {saving ? 'Saving…' : 'Save & Audit Provenance'}
        </button>
      </div>
    </form>
  {/if}
</div>
