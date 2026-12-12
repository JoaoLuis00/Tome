<script lang="ts">
  import type {
    ClinicalTrialSearchHit,
    DrugProgram,
    ProgramLandscapeResponse,
  } from '../../lib/researchTypes';
  import { researchApi } from '../../lib/researchApi';
  import { forensicsApi } from '../../lib/forensicsApi';
  import {
    ALL_ENGINEERED_FIX_TAGS,
    ENGINEERED_FIX_LABELS,
    READ_THROUGH_EVENT_LABELS,
    RIVAL_ATTRIBUTION_LABELS,
    SIGNED_READ_THROUGH_LABELS,
    type EngineeredFixTag,
    type ReadThroughEventKind,
    type SignedReadThroughAssessment,
  } from '../../lib/forensicsTypes';

  interface Props {
    program: DrugProgram;
    trackedNcts: Set<string>;
    onClose: () => void;
    onTrackHit?: (hit: ClinicalTrialSearchHit, programId: string) => Promise<void>;
  }

  let { program, trackedNcts, onClose, onTrackHit }: Props = $props();

  let condition = $state('');
  let terms = $state('');
  let phaseFilter = $state<'all' | 'p23' | 'p3'>('all');
  let activeTab = $state<'active' | 'graveyard' | 'completed'>('active');
  let loading = $state(false);
  let error = $state<string | null>(null);
  let data = $state<ProgramLandscapeResponse | null>(null);
  let trackingNct = $state<string | null>(null);
  let initializedForId = $state<string | null>(null);
  let searchSeq = 0;

  // Phase 8C: Signed Class Read-Through & MoA Differentiation
  const RT_EVENT_KINDS: ReadThroughEventKind[] = [
    'safety_halt',
    'efficacy_futility',
    'positive_readout',
    'trial_design_flaw',
  ];
  let rtOpen = $state(false);
  let rtEventKind = $state<ReadThroughEventKind>('safety_halt');
  let fixTags = $state<EngineeredFixTag[]>([]);
  let diffNotes = $state('');
  let rtAssessments = $state<SignedReadThroughAssessment[]>([]);
  let rtLoading = $state(false);
  let rtSaving = $state(false);
  let rtError = $state<string | null>(null);
  let rtLoadedForId = $state<string | null>(null);
  let rtSeq = 0;

  async function loadReadThroughData(programId: string, eventKind: ReadThroughEventKind, loadAttrs: boolean) {
    const seq = ++rtSeq;
    rtLoading = true;
    rtError = null;
    try {
      const [attrs, sim] = await Promise.all([
        loadAttrs ? forensicsApi.getProgramMoaAttributes(programId) : Promise.resolve(null),
        forensicsApi.getProgramReadThroughSim(programId, eventKind),
      ]);
      if (seq !== rtSeq || programId !== program.id) return;
      if (attrs) {
        fixTags = attrs.engineered_fix_for ?? [];
        diffNotes = attrs.differentiation_notes ?? '';
      }
      rtAssessments = sim.assessments ?? [];
      rtLoadedForId = programId;
    } catch (err) {
      if (seq !== rtSeq || programId !== program.id) return;
      rtError = err instanceof Error ? err.message : 'Failed to load signed read-through';
    } finally {
      if (seq === rtSeq && programId === program.id) {
        rtLoading = false;
      }
    }
  }

  function toggleRtStrip() {
    rtOpen = !rtOpen;
    if (rtOpen && rtLoadedForId !== program.id) {
      void loadReadThroughData(program.id, rtEventKind, true);
    }
  }

  async function saveMoaAttributes(nextTags: EngineeredFixTag[], nextNotes: string) {
    rtSaving = true;
    rtError = null;
    try {
      const saved = await forensicsApi.saveProgramMoaAttributes(program.id, {
        engineered_fix_for: nextTags,
        differentiation_notes: nextNotes.trim() || null,
      });
      fixTags = saved.engineered_fix_for ?? [];
      diffNotes = saved.differentiation_notes ?? '';
      await loadReadThroughData(program.id, rtEventKind, false);
    } catch (err) {
      rtError = err instanceof Error ? err.message : 'Failed to save differentiation tags';
    } finally {
      rtSaving = false;
    }
  }

  function toggleFixTag(tag: EngineeredFixTag) {
    if (rtSaving) return;
    const exists = fixTags.includes(tag);
    const nextTags = exists ? fixTags.filter((t) => t !== tag) : [...fixTags, tag];
    fixTags = nextTags;
    void saveMoaAttributes(nextTags, diffNotes);
  }

  function handleRtEventChange(val: string) {
    rtEventKind = val as ReadThroughEventKind;
    void loadReadThroughData(program.id, rtEventKind, false);
  }

  async function runSearch(e?: SubmitEvent) {
    e?.preventDefault();
    if (!condition.trim() && !terms.trim()) {
      error = 'Enter an indication or MoA / target term to search.';
      return;
    }
    const seq = ++searchSeq;
    loading = true;
    error = null;
    try {
      const phases =
        phaseFilter === 'p3'
          ? ['Phase 3']
          : phaseFilter === 'p23'
            ? ['Phase 2', 'Phase 3']
            : undefined;
      const result = await researchApi.getProgramLandscape(program.id, {
        condition: condition.trim(),
        terms: terms.trim(),
        phases,
        limit: 45,
      });
      if (seq !== searchSeq) return;
      data = result;
    } catch (err) {
      if (seq !== searchSeq) return;
      error = err instanceof Error ? err.message : 'Landscape lookup failed';
      data = null;
    } finally {
      if (seq === searchSeq) {
        loading = false;
      }
    }
  }

  $effect(() => {
    if (initializedForId !== program.id) {
      initializedForId = program.id;
      searchSeq += 1;
      condition = program.indication || '';
      terms = program.mechanism_of_action || '';
      phaseFilter = 'all';
      activeTab = 'active';
      data = null;
      error = null;
      loading = false;
      rtSeq += 1;
      rtLoadedForId = null;
      rtAssessments = [];
      fixTags = [];
      diffNotes = '';
      rtError = null;
      if (rtOpen) {
        void loadReadThroughData(program.id, rtEventKind, true);
      }
      if (condition.trim() || terms.trim()) {
        void runSearch();
      }
    }
  });

  async function handleTrack(hit: ClinicalTrialSearchHit) {
    if (!onTrackHit || trackingNct) return;
    trackingNct = hit.nct_id;
    error = null;
    try {
      await onTrackHit(hit, program.id);
    } catch (err) {
      error = err instanceof Error ? err.message : `Failed to track ${hit.nct_id}`;
    } finally {
      trackingNct = null;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      onClose();
    }
  }

  const currentList = $derived.by((): ClinicalTrialSearchHit[] => {
    if (!data) return [];
    if (activeTab === 'active') return data.active_rivals;
    if (activeTab === 'graveyard') return data.graveyard;
    return data.completed;
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="modal-backdrop" role="presentation" onclick={onClose}>
  <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions -->
  <div
    class="modal ti-modal-wide"
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
    role="dialog"
    aria-modal="true"
    aria-label={`Competitive Landscape for ${program.name}`}
  >
    <div class="modal-head">
      <div>
        <strong style="font-size:15px">Competitive Landscape &amp; Trial Graveyard — {program.name}</strong>
        <div class="field-hint" style="margin-top:2px">
          Active ClinicalTrials.gov rivals, historical completed precedents, and terminated/withdrawn studies.
        </div>
      </div>
      <button type="button" class="icon-btn" aria-label="Close" onclick={onClose}>×</button>
    </div>

    <form
      onsubmit={runSearch}
      style="display:flex;gap:8px;flex-wrap:wrap;align-items:flex-end;padding:12px 20px 0"
    >
      <label class="field" style="flex:1;min-width:170px;margin:0">
        <span class="field-label">Indication / Condition</span>
        <input class="input" bind:value={condition} placeholder="e.g. Obesity, MASH, NSCLC" />
      </label>
      <label class="field" style="flex:1;min-width:170px;margin:0">
        <span class="field-label">MoA / Target / Keywords (optional)</span>
        <input class="input" bind:value={terms} placeholder="e.g. GLP-1, TL1A, B7-H3" />
      </label>
      <label class="field" style="width:140px;margin:0">
        <span class="field-label">Phases</span>
        <select class="input" bind:value={phaseFilter}>
          <option value="all">All Phases</option>
          <option value="p23">Phase 2 &amp; 3</option>
          <option value="p3">Phase 3 Only</option>
        </select>
      </label>
      <button type="submit" class="btn primary" disabled={loading}>
        {loading ? 'Searching…' : 'Search Landscape'}
      </button>
    </form>

    {#if error}
      <div class="form-error" style="margin:10px 20px 0">{error}</div>
    {/if}

    <div class="ti-modal-body">
      <div class="fr-rt-strip">
        <div class="fr-rt-controls-row">
          <button
            type="button"
            class="fr-disclosure-toggle"
            aria-expanded={rtOpen}
            onclick={toggleRtStrip}
          >
            <span>{rtOpen ? '▾' : '▸'} Signed Read-Through &amp; Differentiation</span>
            <span class="fr-disclosure-meta">
              {#if fixTags.length > 0}
                {fixTags.length} fix tag{fixTags.length === 1 ? '' : 's'}
              {:else}
                {rtAssessments.length > 0 ? `${rtAssessments.length} peer${rtAssessments.length === 1 ? '' : 's'}` : 'Simulate rival event'}
              {/if}
            </span>
          </button>

          {#if rtOpen}
            <label class="fr-inline-control">
              <span>Rival event</span>
              <select
                class="input fr-inline-select"
                value={rtEventKind}
                disabled={rtLoading}
                onchange={(e) => handleRtEventChange((e.currentTarget as HTMLSelectElement).value)}
              >
                {#each RT_EVENT_KINDS as ek (ek)}
                  <option value={ek}>{READ_THROUGH_EVENT_LABELS[ek]}</option>
                {/each}
              </select>
            </label>
          {/if}
        </div>

        {#if rtOpen}
          {#if rtError}
            <div class="form-error" style="margin:0">{rtError}</div>
          {/if}

          <div class="fr-rt-chip-row" role="group" aria-label="Engineered fix tags">
            <span class="fr-disclosure-meta" style="margin-right:2px">Engineered fix:</span>
            {#each ALL_ENGINEERED_FIX_TAGS as tag (tag)}
              <button
                type="button"
                class="chip-btn"
                class:active={fixTags.includes(tag)}
                disabled={rtSaving}
                onclick={() => toggleFixTag(tag)}
              >
                {ENGINEERED_FIX_LABELS[tag]}
              </button>
            {/each}
          </div>

          <form
            class="fr-rt-notes-row"
            onsubmit={(e) => {
              e.preventDefault();
              void saveMoaAttributes(fixTags, diffNotes);
            }}
          >
            <input
              class="input"
              type="text"
              bind:value={diffNotes}
              placeholder="Differentiation note (e.g. linker stability vs first-gen ADC, selective isoform binding)…"
            />
            <button type="submit" class="btn btn-ghost sm" disabled={rtSaving}>
              {rtSaving ? 'Saving…' : 'Save note'}
            </button>
          </form>

          {#if rtLoading}
            <div class="dim" style="font-size:12px">Simulating signed peer read-through…</div>
          {:else if rtAssessments.length === 0}
            <div class="dim" style="font-size:12px">
              No linked peer programs sharing a target or 1-hop pathway found for {program.name}.
            </div>
          {:else}
            <div class="fr-rt-list">
              {#each rtAssessments as a (a.peer_program_id)}
                <div class="fr-rt-row">
                  <div class="fr-rt-row-main">
                    <span class="fr-rt-tag {a.outcome}">
                      {SIGNED_READ_THROUGH_LABELS[a.outcome]}
                    </span>
                    <span class="fr-rt-peer">
                      {a.peer_program_name}
                      {#if a.peer_ticker}
                        <span class="fr-num muted">({a.peer_ticker})</span>
                      {/if}
                    </span>
                    {#if a.shared_target_symbol}
                      <span class="fr-disclosure-meta">
                        {a.shared_target_symbol}{a.hop_distance > 0 ? ` · ${a.hop_distance}-hop` : ''}
                      </span>
                    {/if}
                    <span class="fr-rt-reason" title={a.rationale}>
                      {RIVAL_ATTRIBUTION_LABELS[a.attribution]} — {a.summary || a.rationale}
                    </span>
                  </div>
                  {#if a.clearance_guard_triggered}
                    <span class="fr-rt-guard" title="Grade A/B efficacy futility blocks Competitive Clearance">
                      Guard: Contagion
                    </span>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        {/if}
      </div>

      {#if data}
        <div class="ti-kpi-strip">
          <div class="ti-kpi-box">
            <div class="ti-kv-label">Active Rivals</div>
            <div class="ti-kpi-val mono">{data.summary.active_count}</div>
          </div>
          <div class="ti-kpi-box">
            <div class="ti-kv-label">Graveyard (Stopped)</div>
            <div class="ti-kpi-val mono" style="color:var(--down)">{data.summary.graveyard_count}</div>
          </div>
          <div class="ti-kpi-box">
            <div class="ti-kv-label">Completed</div>
            <div class="ti-kpi-val mono">{data.summary.completed_count}</div>
          </div>
          <div class="ti-kpi-box">
            <div class="ti-kv-label">Industry Sponsored</div>
            <div class="ti-kpi-val mono">
              {data.summary.industry_count}/{data.summary.total_hits}
            </div>
          </div>
          <div class="ti-kpi-box">
            <div class="ti-kv-label">Earliest Active Readout</div>
            <div class="ti-kpi-val mono" style="font-size:13.5px">
              {data.summary.earliest_active_completion ?? '—'}
            </div>
          </div>
        </div>

        {#if data.summary.stop_reasons.length > 0}
          <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
            <span class="ti-kv-label">Graveyard Stop Reasons:</span>
            {#each data.summary.stop_reasons as sr}
              <span class="trial-meta-chip stopped">{sr.label}: {sr.count}</span>
            {/each}
          </div>
        {/if}

        <div class="mode-seg compact" style="align-self:flex-start">
          <button
            type="button"
            class="mode-seg-btn"
            class:active={activeTab === 'active'}
            onclick={() => (activeTab = 'active')}
          >
            Active Rivals ({data.active_rivals.length})
          </button>
          <button
            type="button"
            class="mode-seg-btn"
            class:active={activeTab === 'graveyard'}
            onclick={() => (activeTab = 'graveyard')}
          >
            Trial Graveyard ({data.graveyard.length})
          </button>
          <button
            type="button"
            class="mode-seg-btn"
            class:active={activeTab === 'completed'}
            onclick={() => (activeTab = 'completed')}
          >
            Completed Precedents ({data.completed.length})
          </button>
        </div>

        {#if currentList.length === 0}
          <div class="empty-state" style="padding:18px">
            No studies in this bucket for the current query. Try broadening the MoA/target keywords.
          </div>
        {:else}
          <div class="ti-table-wrap">
            <table class="data-table">
              <thead>
                <tr>
                  <th>NCT / Study</th>
                  <th>Sponsor</th>
                  <th>Phase / N</th>
                  <th>{activeTab === 'graveyard' ? 'Status & Why Stopped' : 'Status / Completion'}</th>
                  <th></th>
                </tr>
              </thead>
              <tbody>
                {#each currentList as hit (hit.nct_id)}
                  {@const isTracked = trackedNcts.has(hit.nct_id.toUpperCase())}
                  <tr>
                    <td style="min-width:220px">
                      <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                        <a
                          class="mono filing-link"
                          href={`https://clinicaltrials.gov/study/${hit.nct_id}`}
                          target="_blank"
                          rel="noopener noreferrer"
                        >
                          {hit.nct_id} ↗
                        </a>
                        {#if hit.protocol?.has_results}
                          <span class="trial-meta-chip results">Results</span>
                        {/if}
                      </div>
                      <div style="font-size:12.5px;margin-top:2px">{hit.brief_title || '—'}</div>
                      {#if hit.interventions.length > 0}
                        <div class="field-hint">{hit.interventions.slice(0, 3).join(', ')}</div>
                      {/if}
                    </td>
                    <td style="font-size:12px">
                      <div>{hit.sponsor || '—'}</div>
                      {#if hit.protocol?.sponsor_class}
                        <div class="field-hint">{hit.protocol.sponsor_class}</div>
                      {/if}
                    </td>
                    <td style="white-space:nowrap">
                      <div>{hit.phase || '—'}</div>
                      {#if hit.enrollment}
                        <div class="field-hint mono">N = {hit.enrollment.toLocaleString()}</div>
                      {/if}
                    </td>
                    <td>
                      <span class="trial-meta-chip" class:stopped={activeTab === 'graveyard'}>
                        {hit.overall_status}
                      </span>
                      {#if activeTab === 'graveyard'}
                        <div class="ti-why-cell" style="margin-top:3px">
                          {hit.protocol?.why_stopped || 'No stop reason provided'}
                        </div>
                      {:else if hit.primary_completion_date}
                        <div class="field-hint mono" style="margin-top:2px">
                          PCD: {hit.primary_completion_date}
                        </div>
                      {/if}
                    </td>
                    <td class="num" style="white-space:nowrap">
                      {#if isTracked}
                        <span class="field-hint">Tracked</span>
                      {:else if onTrackHit}
                        <button
                          type="button"
                          class="btn sm"
                          disabled={trackingNct === hit.nct_id}
                          onclick={() => handleTrack(hit)}
                        >
                          {trackingNct === hit.nct_id ? '…' : '+ Track'}
                        </button>
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      {:else if !loading}
        <div class="empty-state" style="padding:18px">
          Enter an indication and optional MoA/target keywords to map active competitors and
          historical trial failures on ClinicalTrials.gov.
        </div>
      {/if}
    </div>
  </div>
</div>
