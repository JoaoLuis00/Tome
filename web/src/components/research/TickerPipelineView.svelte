<script lang="ts">
  import { untrack } from 'svelte';
  import type { Asset } from '../../lib/types';
  import type {
    CatalystDraft,
    CatalystType,
    ClinicalTrial,
    ClinicalTrialSearchHit,
    DrugModality,
    DrugProgram,
    PipelineValuationSummary,
    ProgramStage,
    ProgramValuation,
    TargetActionType,
  } from '../../lib/researchTypes';
  import { TARGET_ACTION_LABELS } from '../../lib/researchTypes';
  import { researchApi } from '../../lib/researchApi';
  import { assetSymbol } from '../../lib/format';
  import TrialDetailDrawer from './TrialDetailDrawer.svelte';
  import ProgramLandscapeModal from './ProgramLandscapeModal.svelte';
  import ProgramEvidenceDrawer from './ProgramEvidenceDrawer.svelte';
  import LiteraturePanel from './LiteraturePanel.svelte';

  interface Props {
    asset: Asset;
    onToast?: (msg: string) => void;
    onCreateCatalystFromTrial?: (draft: CatalystDraft) => void;
  }

  let { asset, onToast, onCreateCatalystFromTrial }: Props = $props();

  const sym = $derived(assetSymbol(asset));

  const MODALITIES: { value: DrugModality; label: string }[] = [
    { value: 'small_molecule', label: 'Small Molecule' },
    { value: 'antibody', label: 'Antibody (mAb)' },
    { value: 'adc', label: 'ADC' },
    { value: 'bispecific', label: 'Bispecific' },
    { value: 'degrader', label: 'Degrader / PROTAC' },
    { value: 'radioligand', label: 'Radioligand' },
    { value: 'peptide', label: 'Peptide' },
    { value: 'mrna', label: 'mRNA' },
    { value: 'rnai', label: 'RNAi' },
    { value: 'aso', label: 'ASO' },
    { value: 'gene_therapy', label: 'Gene Therapy' },
    { value: 'gene_editing', label: 'Gene Editing' },
    { value: 'cell_therapy', label: 'Cell Therapy' },
    { value: 'other', label: 'Other' },
  ];

  const STAGES: { value: ProgramStage; label: string }[] = [
    { value: 'preclinical', label: 'Preclinical' },
    { value: 'phase1', label: 'Phase 1' },
    { value: 'phase1_2', label: 'Phase 1/2' },
    { value: 'phase2', label: 'Phase 2' },
    { value: 'phase2_3', label: 'Phase 2/3' },
    { value: 'phase3', label: 'Phase 3' },
    { value: 'filed', label: 'NDA / BLA Filed' },
    { value: 'approved', label: 'Approved' },
    { value: 'discontinued', label: 'Discontinued' },
  ];

  // Pipeline state
  let programs = $state<DrugProgram[]>([]);
  let valuation = $state<PipelineValuationSummary | null>(null);
  let loadingPrograms = $state(false);
  let programFormOpen = $state(false);
  let editingProgramId = $state<string | null>(null);
  let savingProgram = $state(false);
  let programError = $state<string | null>(null);

  // Phase 7A & 7C: Protocol Detail Drawer, Landscape Modal & Evidence Drawer
  let inspectedTrialId = $state<string | null>(null);
  let inspectedTrialInitialTab = $state<'protocol' | 'outcomes' | 'readouts' | 'revisions'>('protocol');
  let landscapeProgram = $state<DrugProgram | null>(null);
  let evidenceProgramId = $state<string | null>(null);
  let evidenceInitialTab = $state<'pos' | 'translational' | 'fda'>('pos');
  const evidenceProgram = $derived(
    evidenceProgramId ? (programs.find((p) => p.id === evidenceProgramId) ?? null) : null,
  );

  // Phase 7B: Many-to-many Program <-> Target linking & Literature section
  const TARGET_ACTIONS = Object.entries(TARGET_ACTION_LABELS) as [TargetActionType, string][];
  let linkingTargetProgramId = $state<string | null>(null);
  let targetSymbolInput = $state('');
  let targetActionInput = $state<TargetActionType>('inhibitor');
  let targetNotesInput = $state('');
  let savingTargetLink = $state(false);
  let litProgramFilter = $state<string>('');

  let targetLinkError = $state<string | null>(null);
  let targetLinkErrorProgramId = $state<string | null>(null);
  let unlinkingKeys = $state<Set<string>>(new Set());

  function openLinkTargetForm(programId: string) {
    targetLinkError = null;
    targetLinkErrorProgramId = null;
    if (linkingTargetProgramId === programId) {
      linkingTargetProgramId = null;
      return;
    }
    linkingTargetProgramId = programId;
    targetSymbolInput = '';
    targetActionInput = 'inhibitor';
    targetNotesInput = '';
  }

  async function submitLinkTarget(e: SubmitEvent, program: DrugProgram) {
    e.preventDefault();
    const symInput = targetSymbolInput.trim();
    if (!symInput) return;
    savingTargetLink = true;
    targetLinkError = null;
    targetLinkErrorProgramId = null;
    try {
      const badges = await researchApi.linkProgramTarget(program.id, {
        hgnc_symbol: symInput,
        action_type: targetActionInput,
        notes: targetNotesInput.trim(),
      });
      programs = programs.map((p) => (p.id === program.id ? { ...p, targets: badges } : p));
      if (linkingTargetProgramId === program.id) {
        linkingTargetProgramId = null;
        targetSymbolInput = '';
        targetNotesInput = '';
      }
      onToast?.(`Linked ${symInput.toUpperCase()} to ${program.name}`);
      void refreshPrograms();
    } catch (err) {
      targetLinkError = err instanceof Error ? err.message : 'Failed to link target';
      targetLinkErrorProgramId = program.id;
    } finally {
      savingTargetLink = false;
    }
  }

  async function handleUnlinkTarget(program: DrugProgram, targetId: string, hgnc: string) {
    const key = `${program.id}:${targetId}`;
    if (unlinkingKeys.has(key)) return;
    const nextUnlinking = new Set(unlinkingKeys);
    nextUnlinking.add(key);
    unlinkingKeys = nextUnlinking;
    targetLinkError = null;
    targetLinkErrorProgramId = null;
    try {
      await researchApi.unlinkProgramTarget(program.id, targetId);
      programs = programs.map((p) =>
        p.id === program.id
          ? { ...p, targets: (p.targets ?? []).filter((t) => t.target_id !== targetId) }
          : p,
      );
      onToast?.(`Unlinked ${hgnc} from ${program.name}`);
      void refreshPrograms();
    } catch (err) {
      targetLinkError = err instanceof Error ? err.message : 'Failed to unlink target';
      targetLinkErrorProgramId = program.id;
    } finally {
      const done = new Set(unlinkingKeys);
      done.delete(key);
      unlinkingKeys = done;
    }
  }

  function openTrialDrawer(
    trialId: string,
    tab: 'protocol' | 'outcomes' | 'readouts' | 'revisions' = 'protocol',
  ) {
    inspectedTrialInitialTab = tab;
    inspectedTrialId = trialId;
  }

  function openEvidenceDrawer(
    programId: string,
    tab: 'pos' | 'translational' | 'fda' = 'pos',
  ) {
    evidenceInitialTab = tab;
    evidenceProgramId = programId;
  }

  function rigorGradeClass(grade: string | undefined): string {
    switch ((grade ?? '').toUpperCase()) {
      case 'A':
        return 'grade-a';
      case 'B':
        return 'grade-b';
      case 'C':
        return 'grade-c';
      case 'D':
        return 'grade-d';
      default:
        return 'grade-f';
    }
  }

  let pName = $state('');
  let pModality = $state<DrugModality>('small_molecule');
  let pStage = $state<ProgramStage>('phase2');
  let pIsLead = $state(false);
  let pIndication = $state('');
  let pMoa = $state('');
  let pPartner = $state('');
  let pPeakSalesM = $state(''); // Entered in $M for ergonomics, converted to raw USD on submit
  let pPos = $state('');
  let pOwnership = $state('100');
  let pMultiple = $state('3.0');
  let pNotes = $state('');

  // Tracked clinical trials state
  let trials = $state<ClinicalTrial[]>([]);
  let loadingTrials = $state(false);
  let syncingTrials = $state(false);
  let quickNct = $state('');
  let quickNctProgramId = $state('');
  let trackingNct = $state(false);
  let trialsError = $state<string | null>(null);

  // ClinicalTrials.gov discovery modal state
  let discoverOpen = $state(false);
  let discoverSponsor = $state('');
  let discoverQuery = $state('');
  let discoverProgramId = $state('');
  let discoverLoading = $state(false);
  let discoverError = $state<string | null>(null);
  let discoverHits = $state<ClinicalTrialSearchHit[]>([]);
  let trackingHitNct = $state<string | null>(null);

  function parseOptionalNum(raw?: string | null): number | null {
    if (raw === null || raw === undefined || raw === '') return null;
    const n = Number(raw);
    return Number.isFinite(n) ? n : null;
  }

  let deletingProgramId = $state<string | null>(null);
  let deletingTrialId = $state<string | null>(null);
  let discoverSearchSeq = 0;

  const pipelineToEvRatio = $derived(parseOptionalNum(valuation?.pipeline_to_ev_ratio));

  const valuationMap = $derived.by(() => {
    const map = new Map<string, ProgramValuation>();
    for (const v of valuation?.programs ?? []) {
      map.set(v.program_id, v);
    }
    return map;
  });

  const trackedNctSet = $derived(new Set(trials.map((t) => t.nct_id.toUpperCase())));
  const inspectedTrial = $derived(
    inspectedTrialId ? (trials.find((t) => t.id === inspectedTrialId) ?? null) : null,
  );

  const trialsByProgram = $derived.by(() => {
    const validIds = new Set(programs.map((p) => p.id));
    const map = new Map<string, ClinicalTrial[]>();
    for (const t of trials) {
      if (t.program_id && validIds.has(t.program_id)) {
        const list = map.get(t.program_id) ?? [];
        list.push(t);
        map.set(t.program_id, list);
      }
    }
    return map;
  });

  const unlinkedTrials = $derived.by(() => {
    const validIds = new Set(programs.map((p) => p.id));
    return trials.filter((t) => !t.program_id || !validIds.has(t.program_id));
  });

  let lastAssetId: string | null = null;
  $effect(() => {
    const id = asset.id;
    if (id !== lastAssetId) {
      lastAssetId = id;
      untrack(() => {
        discoverSearchSeq += 1;
        resetProgramForm();
        quickNct = '';
        quickNctProgramId = '';
        litProgramFilter = '';
        linkingTargetProgramId = null;
        targetLinkError = null;
        targetLinkErrorProgramId = null;
        discoverOpen = false;
        discoverLoading = false;
        discoverHits = [];
        inspectedTrialId = null;
        landscapeProgram = null;
        evidenceProgramId = null;
        void loadAll(id);
      });
    }
  });

  async function loadAll(assetId: string) {
    loadingPrograms = true;
    loadingTrials = true;
    trialsError = null;
    try {
      const [progRes, trialsRes] = await Promise.all([
        researchApi.listPrograms(assetId),
        researchApi.listTrials(assetId),
      ]);
      if (assetId !== asset.id) return;
      programs = progRes.programs;
      valuation = progRes.valuation;
      trials = trialsRes;
    } catch (err) {
      if (assetId !== asset.id) return;
      trialsError = err instanceof Error ? err.message : 'Failed to load pipeline data';
    } finally {
      if (assetId !== asset.id) return;
      loadingPrograms = false;
      loadingTrials = false;
    }
  }

  async function refreshPrograms() {
    const res = await researchApi.listPrograms(asset.id);
    programs = res.programs;
    valuation = res.valuation;
  }

  function resetProgramForm() {
    editingProgramId = null;
    programFormOpen = false;
    programError = null;
    pName = '';
    pModality = 'small_molecule';
    pStage = 'phase2';
    pIsLead = false;
    pIndication = '';
    pMoa = '';
    pPartner = '';
    pPeakSalesM = '';
    pPos = '';
    pOwnership = '100';
    pMultiple = '3.0';
    pNotes = '';
  }

  function openNewProgram() {
    resetProgramForm();
    pIsLead = programs.length === 0;
    programFormOpen = true;
  }

  function openEditProgram(p: DrugProgram) {
    editingProgramId = p.id;
    programFormOpen = true;
    programError = null;
    pName = p.name;
    pModality = p.modality;
    pStage = p.stage;
    pIsLead = p.is_lead;
    pIndication = p.indication;
    pMoa = p.mechanism_of_action;
    pPartner = p.partner_name ?? '';
    const peakNum = parseOptionalNum(p.peak_sales_usd);
    pPeakSalesM = peakNum !== null ? String(Math.round((peakNum / 1e6) * 100) / 100) : '';
    pPos = p.probability_of_success ?? '';
    pOwnership = p.ownership_pct ?? '100';
    pMultiple = p.peak_sales_multiple ?? '3.0';
    pNotes = p.notes;
  }

  function trimInput(val: string | number | null | undefined): string {
    return String(val ?? '').trim();
  }

  function parseMillionsToUsdStr(raw: string): string | null {
    const trimmed = trimInput(raw);
    if (!trimmed) return null;
    const v = Number(trimmed);
    if (!Number.isFinite(v) || v < 0) return null;
    return String(Math.round(v * 1e6));
  }

  async function submitProgram(e: SubmitEvent) {
    e.preventDefault();
    const nameStr = trimInput(pName);
    if (!nameStr) {
      programError = 'Program name is required.';
      return;
    }
    const peakRaw = trimInput(pPeakSalesM);
    const peakUsd = peakRaw ? parseMillionsToUsdStr(peakRaw) : null;
    if (peakRaw && peakUsd === null) {
      programError = 'Peak sales ($M) must be a valid non-negative number.';
      return;
    }
    const posRaw = trimInput(pPos);
    const ownRaw = trimInput(pOwnership);
    const multRaw = trimInput(pMultiple);

    savingProgram = true;
    programError = null;
    try {
      const payload = {
        name: nameStr,
        modality: pModality,
        mechanism_of_action: trimInput(pMoa),
        indication: trimInput(pIndication),
        stage: pStage,
        is_lead: pIsLead,
        partner_name: trimInput(pPartner) || null,
        peak_sales_usd: peakUsd,
        probability_of_success: posRaw || null,
        ownership_pct: ownRaw || null,
        peak_sales_multiple: multRaw || null,
        notes: trimInput(pNotes),
      };
      if (editingProgramId) {
        await researchApi.updateProgram(editingProgramId, payload);
        onToast?.(`Updated program ${payload.name}`);
      } else {
        await researchApi.createProgram(asset.id, payload);
        onToast?.(`Added program ${payload.name}`);
      }
      resetProgramForm();
      await refreshPrograms();
    } catch (err) {
      programError = err instanceof Error ? err.message : 'Failed to save program';
    } finally {
      savingProgram = false;
    }
  }

  async function removeProgram(p: DrugProgram) {
    if (deletingProgramId) return;
    if (!confirm(`Delete program "${p.name}"? Linked trials and catalysts will be unlinked.`)) {
      return;
    }
    deletingProgramId = p.id;
    try {
      await researchApi.deleteProgram(p.id);
      if (editingProgramId === p.id) {
        resetProgramForm();
      }
      if (quickNctProgramId === p.id) {
        quickNctProgramId = '';
      }
      if (litProgramFilter === p.id) {
        litProgramFilter = '';
      }
      if (linkingTargetProgramId === p.id) {
        linkingTargetProgramId = null;
      }
      onToast?.(`Removed program ${p.name}`);
      await Promise.all([
        refreshPrograms(),
        researchApi.listTrials(asset.id).then((t) => (trials = t)),
      ]);
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to delete program');
    } finally {
      deletingProgramId = null;
    }
  }

  async function handleQuickTrack(e: SubmitEvent) {
    e.preventDefault();
    const raw = quickNct.trim().toUpperCase();
    if (!raw) return;
    trackingNct = true;
    trialsError = null;
    try {
      const validProgramId = programs.some((p) => p.id === quickNctProgramId)
        ? quickNctProgramId
        : null;
      const created = await researchApi.trackTrial(asset.id, {
        nct_id: raw,
        program_id: validProgramId,
      });
      trials = [...trials, created];
      quickNct = '';
      onToast?.(`Tracking ${created.nct_id}`);
    } catch (err) {
      trialsError = err instanceof Error ? err.message : 'Failed to track NCT trial';
    } finally {
      trackingNct = false;
    }
  }

  async function handleSyncTrials() {
    syncingTrials = true;
    trialsError = null;
    try {
      const res = await researchApi.syncTrials(asset.id);
      trials = res.trials;
      if (res.errors.length > 0) {
        trialsError = `Some trials failed to sync: ${res.errors.join('; ')}`;
      }
      onToast?.(
        `Synced ${res.synced} trial${res.synced === 1 ? '' : 's'}${res.changed > 0 ? ` (${res.changed} changed!)` : ''}`,
      );
      void refreshPrograms();
    } catch (err) {
      trialsError = err instanceof Error ? err.message : 'ClinicalTrials.gov sync failed';
    } finally {
      syncingTrials = false;
    }
  }

  async function handleTrialProgramChange(
    trial: ClinicalTrial,
    programId: string,
    selectEl?: HTMLSelectElement,
  ) {
    const prevValue = trial.program_id ?? '';
    try {
      const updated = await researchApi.updateTrial(trial.id, {
        program_id: programId || null,
      });
      trials = trials.map((t) => (t.id === updated.id ? updated : t));
      void refreshPrograms();
    } catch (err) {
      if (selectEl) {
        selectEl.value = prevValue;
      }
      onToast?.(err instanceof Error ? err.message : 'Failed to update trial link');
    }
  }

  async function removeTrial(trial: ClinicalTrial) {
    if (deletingTrialId) return;
    if (!confirm(`Untrack trial ${trial.nct_id}? Linked catalysts will remain with the trial unlinked.`)) {
      return;
    }
    deletingTrialId = trial.id;
    try {
      await researchApi.deleteTrial(trial.id);
      trials = trials.filter((t) => t.id !== trial.id);
      onToast?.(`Untracked ${trial.nct_id}`);
      void refreshPrograms();
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to untrack trial');
    } finally {
      deletingTrialId = null;
    }
  }

  function closeDiscoverModal() {
    discoverSearchSeq += 1;
    discoverOpen = false;
    discoverLoading = false;
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && discoverOpen) {
      e.preventDefault();
      closeDiscoverModal();
    }
  }

  function openDiscoverModal(forProgramId?: string) {
    discoverSponsor = asset.name;
    discoverQuery = '';
    discoverProgramId = forProgramId !== undefined ? forProgramId : (programs[0]?.id ?? '');
    discoverError = null;
    discoverOpen = true;
    void runDiscoverSearch();
  }

  async function runDiscoverSearch(e?: SubmitEvent) {
    e?.preventDefault();
    if (!discoverSponsor.trim() && !discoverQuery.trim()) {
      discoverError = 'Enter a sponsor name, drug/keyword, or NCT ID.';
      return;
    }
    const seq = ++discoverSearchSeq;
    discoverLoading = true;
    discoverError = null;
    try {
      const hits = await researchApi.searchClinicalTrials({
        sponsor: discoverSponsor.trim() || undefined,
        q: discoverQuery.trim() || undefined,
        limit: 25,
      });
      if (seq !== discoverSearchSeq) return;
      discoverHits = hits;
    } catch (err) {
      if (seq !== discoverSearchSeq) return;
      discoverError = err instanceof Error ? err.message : 'ClinicalTrials.gov search failed';
      discoverHits = [];
    } finally {
      if (seq !== discoverSearchSeq) return;
      discoverLoading = false;
    }
  }

  async function trackSearchHit(hit: ClinicalTrialSearchHit) {
    trackingHitNct = hit.nct_id;
    discoverError = null;
    try {
      const created = await researchApi.trackTrial(asset.id, {
        nct_id: hit.nct_id,
        program_id: discoverProgramId || null,
        brief_title: hit.brief_title,
        phase: hit.phase,
        overall_status: hit.overall_status,
        conditions: hit.conditions,
        interventions: hit.interventions,
        enrollment: hit.enrollment ?? null,
        primary_completion_date: hit.primary_completion_date ?? null,
        primary_completion_precision: hit.primary_completion_precision ?? null,
        completion_date: hit.completion_date ?? null,
        protocol: hit.protocol ?? null,
      });
      trials = [...trials, created];
      onToast?.(`Tracked ${created.nct_id}`);
    } catch (err) {
      discoverError = err instanceof Error ? err.message : `Failed to track ${hit.nct_id}`;
    } finally {
      trackingHitNct = null;
    }
  }

  async function trackHitFromLandscape(hit: ClinicalTrialSearchHit, programId: string) {
    const created = await researchApi.trackTrial(asset.id, {
      nct_id: hit.nct_id,
      program_id: programId || null,
      brief_title: hit.brief_title,
      phase: hit.phase,
      overall_status: hit.overall_status,
      conditions: hit.conditions,
      interventions: hit.interventions,
      enrollment: hit.enrollment ?? null,
      primary_completion_date: hit.primary_completion_date ?? null,
      primary_completion_precision: hit.primary_completion_precision ?? null,
      completion_date: hit.completion_date ?? null,
      protocol: hit.protocol ?? null,
    });
    trials = [...trials, created];
    onToast?.(`Tracked ${created.nct_id}`);
  }

  function inferCatalystTypeFromPhase(phase: string): CatalystType {
    const p = phase.toLowerCase();
    if (p.includes('3')) return 'phase3_readout';
    if (p.includes('2')) return 'phase2_readout';
    if (p.includes('1')) return 'phase1_readout';
    return 'other';
  }

  function createCatalystForTrial(trial: ClinicalTrial) {
    const progName = programs.find((p) => p.id === trial.program_id)?.name;
    const prefix = progName ? `${progName}: ` : '';
    const title = `${prefix}${trial.brief_title || trial.nct_id} Primary Readout`;
    const prec = trial.primary_completion_precision ?? 'exact';
    onCreateCatalystFromTrial?.({
      title: title.slice(0, 140),
      catalyst_type: inferCatalystTypeFromPhase(trial.phase),
      date_precision: prec,
      target_date: trial.primary_completion_date ?? null,
      date_label: null,
      impact: trial.phase.includes('3') || trial.phase.includes('2') ? 'binary' : 'high',
      program_id: trial.program_id ?? null,
      trial_id: trial.id,
      notes: `ClinicalTrials.gov ${trial.nct_id} (${trial.overall_status || 'status unknown'})`,
    });
  }

  function fmtUsdCompact(raw?: string | null): string {
    const v = parseOptionalNum(raw);
    if (v === null) return '—';
    const abs = Math.abs(v);
    const sign = v < 0 ? '-' : '';
    if (abs >= 1e9) return `${sign}$${(abs / 1e9).toFixed(2)}B`;
    if (abs >= 1e6) return `${sign}$${(abs / 1e6).toFixed(1)}M`;
    if (abs >= 1e3) return `${sign}$${(abs / 1e3).toFixed(0)}K`;
    return `${sign}$${abs.toFixed(0)}`;
  }

  function stageLabel(s?: ProgramStage | null): string {
    return STAGES.find((x) => x.value === s)?.label ?? '—';
  }

  function modalityLabel(m: DrugModality): string {
    return MODALITIES.find((x) => x.value === m)?.label ?? m;
  }

  function formatTrialDate(date?: string | null, prec?: string | null): string {
    if (!date) return '—';
    if (prec === 'month') return date.slice(0, 7);
    if (prec === 'year') return date.slice(0, 4);
    return date;
  }

  function statusClass(status: string): string {
    const s = status.toUpperCase();
    if (s.includes('RECRUITING') && !s.includes('NOT')) return 'active';
    if (s.includes('ACTIVE')) return 'active';
    if (s === 'COMPLETED') return 'done';
    if (s.includes('TERMINATED') || s.includes('WITHDRAWN') || s.includes('SUSPENDED')) {
      return 'halted';
    }
    return 'neutral';
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<!-- 1. rNPV-LITE VS EV KPI STRIP -->
<section class="res-card">
  <div class="res-card-head">
    <span class="micro-label">Pipeline Valuation (rNPV-lite vs EV) · {sym}</span>
    <span class="field-hint">
      Risk-Adj Peak Sales = Peak × PoS × Ownership · Default Multiple 3.0×
    </span>
  </div>

  <div class="runway-kpi-grid">
    <div class="runway-kpi">
      <div class="runway-kpi-head">Active Programs</div>
      <div class="runway-kpi-val mono">{valuation?.active_program_count ?? programs.length}</div>
      <div class="runway-kpi-sub">
        {#if valuation?.lead_stage}
          Lead: <span class="stage-pill {valuation.lead_stage}">{stageLabel(valuation.lead_stage)}</span>
        {:else}
          No active programs
        {/if}
      </div>
    </div>

    <div class="runway-kpi">
      <div class="runway-kpi-head">Risk-Adj. Peak Sales</div>
      <div class="runway-kpi-val mono">
        {fmtUsdCompact(valuation?.total_risk_adjusted_peak_sales_usd)}
      </div>
      <div class="runway-kpi-sub">
        {valuation?.valued_program_count ?? 0} valued program{(valuation?.valued_program_count ?? 0) === 1 ? '' : 's'}
      </div>
    </div>

    <div class="runway-kpi">
      <div class="runway-kpi-head">Est. Pipeline Value</div>
      <div class="runway-kpi-val mono">
        {fmtUsdCompact(valuation?.total_pipeline_value_usd)}
      </div>
      <div class="runway-kpi-sub">
        {#if valuation?.evidence_total_pipeline_value_usd}
          Ev. PoS: <span class="mono">{fmtUsdCompact(valuation.evidence_total_pipeline_value_usd)}</span>
        {:else}
          Sum of active rNPV-lite
        {/if}
      </div>
    </div>

    <div class="runway-kpi">
      <div class="runway-kpi-head">Enterprise Value (USD)</div>
      <div class="runway-kpi-val mono">
        {fmtUsdCompact(valuation?.enterprise_value_usd)}
      </div>
      <div class="runway-kpi-sub">Market Cap − Cash + Debt</div>
    </div>

    <div class="runway-kpi">
      <div class="runway-kpi-head">Pipeline / EV</div>
      <div
        class="runway-kpi-val mono"
        class:up={pipelineToEvRatio !== null && pipelineToEvRatio >= 1.2}
        class:down={pipelineToEvRatio !== null && pipelineToEvRatio < 0.7}
      >
        {#if valuation?.pipeline_to_ev_ratio}
          {valuation.pipeline_to_ev_ratio}×
        {:else}
          —
        {/if}
      </div>
      <div class="runway-kpi-sub">
        {#if valuation?.evidence_pipeline_to_ev_ratio}
          Ev. PoS: <span class="mono">{valuation.evidence_pipeline_to_ev_ratio}×</span>
        {:else if pipelineToEvRatio !== null}
          {pipelineToEvRatio >= 1 ? 'Implied upside vs EV' : 'Trading above rNPV-lite'}
        {:else}
          Add peak sales &amp; PoS
        {/if}
      </div>
    </div>
  </div>
</section>

{#snippet trialsTable(list: ClinicalTrial[])}
  <div style="overflow-x:auto">
    <table class="data-table nested-trials-table">
      <thead>
        <tr>
          <th>NCT ID &amp; Study</th>
          <th>Program</th>
          <th>Phase / N</th>
          <th>Rigor</th>
          <th>Status</th>
          <th>Primary Completion</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        {#each list as t (t.id)}
          {@const statusShifted = Boolean(t.prev_status && t.prev_status !== t.overall_status)}
          {@const dateShifted = Boolean(
            t.prev_primary_completion_date &&
              t.prev_primary_completion_date !== t.primary_completion_date,
          )}
          <tr>
            <td style="min-width:230px">
              <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                <a
                  class="mono filing-link"
                  href={`https://clinicaltrials.gov/study/${t.nct_id}`}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  {t.nct_id} ↗
                </a>
                {#if t.protocol?.has_results || (t.readout_count ?? 0) > 0}
                  <button
                    type="button"
                    class="trial-meta-chip results"
                    style="border:none;cursor:pointer"
                    title="Inspect ClinicalTrials.gov results & statistical readout audit"
                    onclick={() => openTrialDrawer(t.id, 'readouts')}
                  >
                    {(t.readout_count ?? 0) > 0 ? `${t.readout_count} readout${t.readout_count === 1 ? '' : 's'}` : 'Results'}
                  </button>
                {/if}
                {#if t.protocol?.why_stopped}
                  <span class="trial-meta-chip stopped" title={t.protocol.why_stopped}>
                    Stopped
                  </span>
                {/if}
                {#if (t.revision_count ?? 0) > 0}
                  <button
                    type="button"
                    class="trial-meta-chip amended"
                    style="border:none;cursor:pointer"
                    title={`${t.revision_count} protocol amendment(s) recorded — click to view changelog`}
                    onclick={() => openTrialDrawer(t.id, 'revisions')}
                  >
                    {t.revision_count} rev
                  </button>
                {/if}
              </div>
              <div style="font-size:12.5px;margin-top:2px">{t.brief_title || '—'}</div>
              {#if t.conditions.length > 0}
                <div class="field-hint">{t.conditions.slice(0, 3).join(', ')}</div>
              {/if}
            </td>
            <td>
              <select
                class="input"
                style="min-width:126px;padding:4px 6px;font-size:12px"
                value={t.program_id ?? ''}
                aria-label={`Linked program for ${t.nct_id}`}
                onchange={(e) => {
                  const sel = e.currentTarget as HTMLSelectElement;
                  void handleTrialProgramChange(t, sel.value, sel);
                }}
              >
                <option value="">Unlinked</option>
                {#each programs as p}
                  <option value={p.id}>{p.name}</option>
                {/each}
              </select>
            </td>
            <td style="white-space:nowrap">
              <div>{t.phase || '—'}</div>
              {#if t.enrollment}
                <div class="field-hint mono">N = {t.enrollment.toLocaleString()}</div>
              {/if}
            </td>
            <td style="white-space:nowrap">
              {#if t.rigor}
                <button
                  type="button"
                  class="rigor-pill {rigorGradeClass(t.rigor.grade)}"
                  title={`Design Rigor ${Number(t.rigor.total).toFixed(0)}/100 — click to inspect protocol & endpoints`}
                  onclick={() => openTrialDrawer(t.id, 'protocol')}
                >
                  {t.rigor.grade}
                  <span class="mono" style="font-weight:500">{Number(t.rigor.total).toFixed(0)}</span>
                </button>
              {:else}
                <button
                  type="button"
                  class="btn sm"
                  title="Sync trials to score protocol rigor"
                  onclick={() => openTrialDrawer(t.id, 'protocol')}
                >
                  Inspect
                </button>
              {/if}
            </td>
            <td>
              <span class="trial-status-pill {statusClass(t.overall_status)}">
                {t.overall_status || 'UNKNOWN'}
              </span>
              {#if statusShifted}
                <div class="diff-badge" title="Status changed on sync">
                  was {t.prev_status}
                </div>
              {/if}
            </td>
            <td class="mono" style="white-space:nowrap">
              <div>{formatTrialDate(t.primary_completion_date, t.primary_completion_precision)}</div>
              {#if dateShifted}
                <div class="diff-badge" title="Primary completion date shifted on sync">
                  was {t.prev_primary_completion_date}
                </div>
              {/if}
            </td>
            <td class="num" style="white-space:nowrap">
              <button
                type="button"
                class="btn sm"
                title="Pre-fill a catalyst from this trial"
                onclick={() => createCatalystForTrial(t)}
              >
                + Catalyst
              </button>
              <button
                type="button"
                class="icon-btn sm"
                title="Untrack trial"
                aria-label="Untrack trial"
                disabled={deletingTrialId === t.id}
                onclick={() => removeTrial(t)}
              >
                ×
              </button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/snippet}

<!-- 2. DRUG PROGRAMS & NESTED CLINICAL TRIALS -->
<section class="res-card">
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
      <span class="micro-label">
        Drug Programs &amp; Clinical Trials ({programs.length} program{programs.length === 1 ? '' : 's'} · {trials.length} trial{trials.length === 1 ? '' : 's'})
      </span>
    </div>
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <button type="button" class="btn" onclick={() => openDiscoverModal()}>
        Discover on ClinicalTrials.gov
      </button>
      <button
        type="button"
        class="btn"
        disabled={syncingTrials || trials.length === 0}
        onclick={handleSyncTrials}
      >
        {syncingTrials ? 'Syncing…' : 'Sync Trials'}
      </button>
      <button
        type="button"
        class="btn btn-primary"
        onclick={() => (programFormOpen ? resetProgramForm() : openNewProgram())}
      >
        {programFormOpen ? 'Cancel' : '+ Add Program'}
      </button>
    </div>
  </div>

  <form class="cik-editor-bar" onsubmit={handleQuickTrack}>
    <span class="micro-label">Quick Track NCT</span>
    <input
      class="input mono"
      style="max-width:160px"
      placeholder="NCT06068946"
      bind:value={quickNct}
    />
    {#if programs.length > 0}
      <select
        class="input"
        style="max-width:180px;padding:4px 8px;font-size:12px"
        bind:value={quickNctProgramId}
        aria-label="Attach tracked NCT to program"
      >
        <option value="">Attach: Unlinked</option>
        {#each programs as p (p.id)}
          <option value={p.id}>Attach: {p.name}</option>
        {/each}
      </select>
    {/if}
    <button type="submit" class="btn" disabled={trackingNct || !quickNct.trim()}>
      {trackingNct ? 'Fetching…' : 'Track NCT'}
    </button>
  </form>

  {#if trialsError}
    <div class="form-error">{trialsError}</div>
  {/if}

  {#if programFormOpen}
    <form class="override-drawer" onsubmit={submitProgram}>
      <div class="form-grid-4">
        <label class="res-field">
          <span class="micro-label">Program Name *</span>
          <input class="input" placeholder="e.g. VK2735" bind:value={pName} required />
        </label>
        <label class="res-field">
          <span class="micro-label">Stage</span>
          <select class="input" bind:value={pStage}>
            {#each STAGES as s}
              <option value={s.value}>{s.label}</option>
            {/each}
          </select>
        </label>
        <label class="res-field">
          <span class="micro-label">Modality</span>
          <select class="input" bind:value={pModality}>
            {#each MODALITIES as m}
              <option value={m.value}>{m.label}</option>
            {/each}
          </select>
        </label>
        <label class="res-field">
          <span class="micro-label">Indication</span>
          <input class="input" placeholder="e.g. Obesity / MASH" bind:value={pIndication} />
        </label>
      </div>

      <div class="override-grid-2">
        <label class="res-field">
          <span class="micro-label">Mechanism of Action</span>
          <input class="input" placeholder="e.g. Dual GLP-1 / GIP agonist" bind:value={pMoa} />
        </label>
        <label class="res-field">
          <span class="micro-label">Partner (Optional)</span>
          <input class="input" placeholder="e.g. Roche / Wholly owned" bind:value={pPartner} />
        </label>
      </div>

      <div class="form-grid-4">
        <label class="res-field">
          <span class="micro-label">Peak Sales ($M USD)</span>
          <input
            class="input mono"
            type="text"
            inputmode="decimal"
            placeholder="e.g. 4000"
            bind:value={pPeakSalesM}
          />
        </label>
        <label class="res-field">
          <span class="micro-label">PoS (0–100%)</span>
          <input
            class="input mono"
            type="text"
            inputmode="decimal"
            placeholder="e.g. 45"
            bind:value={pPos}
          />
        </label>
        <label class="res-field">
          <span class="micro-label">Ownership %</span>
          <input
            class="input mono"
            type="text"
            inputmode="decimal"
            placeholder="100"
            bind:value={pOwnership}
          />
        </label>
        <label class="res-field">
          <span class="micro-label">Peak Sales Multiple (×)</span>
          <input
            class="input mono"
            type="text"
            inputmode="decimal"
            placeholder="3.0"
            bind:value={pMultiple}
          />
        </label>
      </div>

      <div class="override-grid-2" style="align-items:end">
        <label class="res-field">
          <span class="micro-label">Notes</span>
          <input class="input" placeholder="Differentiation, dosing, IP expiry…" bind:value={pNotes} />
        </label>
        <div style="display:flex;align-items:center;justify-content:space-between;gap:12px">
          <label class="lead-check">
            <input type="checkbox" bind:checked={pIsLead} />
            <span>Lead program</span>
          </label>
          <button type="submit" class="btn btn-primary" disabled={savingProgram}>
            {savingProgram ? 'Saving…' : editingProgramId ? 'Save Changes' : 'Create Program'}
          </button>
        </div>
      </div>

      {#if programError}
        <div class="form-error">{programError}</div>
      {/if}
    </form>
  {/if}

  {#if loadingPrograms || loadingTrials}
    <div class="empty-state" style="padding:20px">Loading drug programs &amp; clinical trials…</div>
  {:else if programs.length === 0 && trials.length === 0}
    <div class="empty-state" style="padding:22px">
      No drug programs or clinical trials tracked for {sym} yet. Add your first candidate or click
      <strong>Discover on ClinicalTrials.gov</strong> to pull NCT studies.
    </div>
  {:else}
    {#if programs.length > 0}
      <div class="program-stack">
        {#each programs as p (p.id)}
          {@const pv = valuationMap.get(p.id)}
          {@const linkedTrials = trialsByProgram.get(p.id) ?? []}
          <div class="program-card" class:row-muted={p.stage === 'discontinued'}>
            <div class="program-card-head">
              <div class="program-card-main">
                <div style="display:flex;align-items:center;gap:7px;flex-wrap:wrap">
                  <strong style="font-size:14px">{p.name}</strong>
                  {#if p.is_lead}
                    <span class="pf-tag">LEAD</span>
                  {/if}
                  <span class="stage-pill {p.stage}">{stageLabel(p.stage)}</span>
                  <span class="journal-cat">{modalityLabel(p.modality)}</span>
                  {#if pv?.evidence_pos_pct}
                    <button
                      type="button"
                      class="ce-ev-pos-chip"
                      title="Evidence-anchored PoS calibration — click to inspect waterfall"
                      onclick={() => openEvidenceDrawer(p.id, 'pos')}
                    >
                      Ev. PoS {pv.evidence_pos_pct}%
                    </button>
                  {/if}
                  {#if p.translational_summary?.grade}
                    <button
                      type="button"
                      class="ce-badge {p.translational_summary.grade === 'A' || p.translational_summary.grade === 'B' ? 'good' : p.translational_summary.grade === 'C' ? 'warn' : 'bad'}"
                      style="cursor:pointer"
                      title="Translational Fidelity Matrix ({p.translational_summary.total_score}/100)"
                      onclick={() => openEvidenceDrawer(p.id, 'translational')}
                    >
                      Trans. {p.translational_summary.grade}
                    </button>
                  {/if}
                  {#if (p.boxed_warning_count ?? 0) > 0}
                    <button
                      type="button"
                      class="ce-badge bad"
                      style="cursor:pointer"
                      title="{p.boxed_warning_count} pinned FDA class label(s) carry a Boxed Warning"
                      onclick={() => openEvidenceDrawer(p.id, 'fda')}
                    >
                      FDA Boxed Warning
                    </button>
                  {/if}
                  {#if p.partner_name}
                    <span class="field-hint">Partner: {p.partner_name}</span>
                  {/if}
                </div>
                {#if p.indication || p.mechanism_of_action}
                  <div style="font-size:12.5px;margin-top:4px;color:var(--fg)">
                    {#if p.indication}
                      <span>{p.indication}</span>
                    {/if}
                    {#if p.indication && p.mechanism_of_action}
                      <span class="dim"> · </span>
                    {/if}
                    {#if p.mechanism_of_action}
                      <span class="muted">{p.mechanism_of_action}</span>
                    {/if}
                  </div>
                {/if}
                {#if p.notes}
                  <div class="field-hint" style="margin-top:3px">{p.notes}</div>
                {/if}
                <div class="prog-targets-row">
                  {#each p.targets ?? [] as tgt (tgt.target_id)}
                    <span class="target-chip" title="{tgt.name} ({TARGET_ACTION_LABELS[tgt.action_type]})">
                      <span class="mono">{tgt.hgnc_symbol}</span>
                      <span class="target-chip-action">· {TARGET_ACTION_LABELS[tgt.action_type]}</span>
                      <button
                        type="button"
                        class="target-chip-rm"
                        title="Unlink {tgt.hgnc_symbol}"
                        aria-label="Unlink {tgt.hgnc_symbol}"
                        disabled={unlinkingKeys.has(`${p.id}:${tgt.target_id}`)}
                        onclick={() => handleUnlinkTarget(p, tgt.target_id, tgt.hgnc_symbol)}
                      >
                        ×
                      </button>
                    </span>
                  {/each}
                  <button
                    type="button"
                    class="btn sm"
                    style="padding:1px 7px;font-size:11px"
                    onclick={() => openLinkTargetForm(p.id)}
                  >
                    {linkingTargetProgramId === p.id ? 'Close' : '+ Target'}
                  </button>
                </div>
                {#if linkingTargetProgramId === p.id}
                  <form class="target-link-form" onsubmit={(e) => submitLinkTarget(e, p)}>
                    <input
                      class="input mono"
                      style="max-width:120px;padding:4px 8px;font-size:12px"
                      placeholder="HGNC (KRAS)"
                      bind:value={targetSymbolInput}
                      required
                    />
                    <select
                      class="input"
                      style="max-width:170px;padding:4px 8px;font-size:12px"
                      bind:value={targetActionInput}
                      aria-label="Target action type"
                    >
                      {#each TARGET_ACTIONS as [val, label]}
                        <option value={val}>{label}</option>
                      {/each}
                    </select>
                    <input
                      class="input"
                      style="max-width:160px;padding:4px 8px;font-size:12px"
                      placeholder="Notes (optional)"
                      bind:value={targetNotesInput}
                    />
                    <button
                      type="submit"
                      class="btn sm btn-primary"
                      disabled={savingTargetLink || !targetSymbolInput.trim()}
                    >
                      {savingTargetLink ? 'Linking…' : 'Link Target'}
                    </button>
                  </form>
                {/if}
                {#if targetLinkError && targetLinkErrorProgramId === p.id}
                  <div class="form-error" style="margin-top:6px">{targetLinkError}</div>
                {/if}
              </div>

              <div class="program-card-right">
                <div class="program-card-metrics">
                  <div class="program-metric">
                    <span class="micro-label" style="font-size:10px">Peak Sales</span>
                    <span class="mono">{fmtUsdCompact(p.peak_sales_usd)}</span>
                  </div>
                  <div class="program-metric">
                    <span class="micro-label" style="font-size:10px">PoS / Own</span>
                    <span class="mono">
                      {#if p.probability_of_success}
                        {p.probability_of_success}%{#if p.ownership_pct && p.ownership_pct !== '100'} · {p.ownership_pct}%{/if}
                      {:else}
                        —
                      {/if}
                    </span>
                  </div>
                  <div class="program-metric">
                    <span class="micro-label" style="font-size:10px">rNPV-lite</span>
                    {#if pv?.estimated_value_usd}
                      <strong class="mono">{fmtUsdCompact(pv.estimated_value_usd)}</strong>
                      <span class="field-hint mono" style="font-size:10px">
                        {#if pv.evidence_estimated_value_usd}
                          Ev: {fmtUsdCompact(pv.evidence_estimated_value_usd)}
                        {:else}
                          {fmtUsdCompact(pv.risk_adjusted_peak_sales_usd)} × {pv.effective_multiple ?? '3.0'}×
                        {/if}
                      </span>
                    {:else if pv?.evidence_estimated_value_usd}
                      <strong class="mono">{fmtUsdCompact(pv.evidence_estimated_value_usd)}</strong>
                      <span class="field-hint mono" style="font-size:10px">Evidence PoS</span>
                    {:else}
                      <span class="dim mono">—</span>
                    {/if}
                  </div>
                </div>
                <div class="program-card-actions">
                  <button
                    type="button"
                    class="btn sm"
                    title="Evidence PoS calibration, 5-pillar Translational Matrix & openFDA class safety"
                    onclick={() => openEvidenceDrawer(p.id, 'pos')}
                  >
                    Evidence
                  </button>
                  <button
                    type="button"
                    class="btn sm"
                    title="View active rivals and historical trial graveyard for {p.name}"
                    onclick={() => (landscapeProgram = p)}
                  >
                    Landscape
                  </button>
                  <button
                    type="button"
                    class="btn sm"
                    title="Discover & attach trials to {p.name}"
                    onclick={() => openDiscoverModal(p.id)}
                  >
                    + Trial
                  </button>
                  <button type="button" class="btn sm" onclick={() => openEditProgram(p)}>
                    Edit
                  </button>
                  <button
                    type="button"
                    class="icon-btn sm"
                    title="Delete program"
                    aria-label="Delete program"
                    disabled={deletingProgramId === p.id}
                    onclick={() => removeProgram(p)}
                  >
                    ×
                  </button>
                </div>
              </div>
            </div>

            <div class="program-trials">
              {#if linkedTrials.length > 0}
                <div class="program-trials-head">
                  <span class="micro-label" style="font-size:10.5px">
                    Linked Trials ({linkedTrials.length})
                  </span>
                </div>
                {@render trialsTable(linkedTrials)}
              {:else}
                <div class="program-trials-empty">
                  <span class="dim" style="font-size:12px">No clinical trials linked to {p.name} yet.</span>
                  <button
                    type="button"
                    class="insp-link"
                    style="background:none;border:0;padding:0;cursor:pointer;font-size:12px"
                    onclick={() => openDiscoverModal(p.id)}
                  >
                    Discover trials ↗
                  </button>
                </div>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    {/if}

    {#if unlinkedTrials.length > 0}
      <div class="unlinked-trials-box">
        <div class="program-trials-head" style="justify-content:space-between">
          <span class="micro-label" style="font-size:11px">
            Unlinked Clinical Trials ({unlinkedTrials.length})
          </span>
          {#if programs.length > 0}
            <span class="field-hint">
              Select a drug program in the Program column to nest a trial under its candidate.
            </span>
          {/if}
        </div>
        {@render trialsTable(unlinkedTrials)}
      </div>
    {/if}
  {/if}
</section>

<!-- 3. LITERATURE & PRECLINICAL RIGOR (EUROPE PMC) -->
<section class="res-card">
  {#if programs.length > 0}
    <div style="display:flex;align-items:center;justify-content:flex-end;gap:8px;margin-bottom:8px">
      <span class="micro-label">Scope</span>
      <select
        class="input"
        style="max-width:220px;padding:4px 8px;font-size:12px"
        bind:value={litProgramFilter}
        aria-label="Filter literature by drug program"
      >
        <option value="">All {sym} Literature</option>
        {#each programs as p (p.id)}
          <option value={p.id}>Program: {p.name}</option>
        {/each}
      </select>
    </div>
  {/if}
  <LiteraturePanel
    assetId={asset.id}
    programId={litProgramFilter || undefined}
    defaultQuery={litProgramFilter
      ? (programs.find((p) => p.id === litProgramFilter)?.name ?? sym)
      : (programs[0]?.name ?? asset.name)}
    heading={`Literature & Preclinical Rigor — ${sym}`}
    {onToast}
  />
</section>

<!-- CLINICALTRIALS.GOV DISCOVERY MODAL -->
{#if discoverOpen}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onclick={closeDiscoverModal}>
    <div
      class="modal modal-wide"
      role="dialog"
      aria-modal="true"
      tabindex="-1"
      aria-label={`Discover Trials for ${sym}`}
      onclick={(e) => e.stopPropagation()}
    >
      <div class="modal-head">
        <div>
          <span class="micro-label">ClinicalTrials.gov v2 Importer</span>
          <div style="font-size:15px;font-weight:600;margin-top:2px">
            Discover Trials for {sym}
          </div>
        </div>
        <button
          type="button"
          class="icon-btn"
          aria-label="Close"
          onclick={closeDiscoverModal}
        >
          ×
        </button>
      </div>

      <div class="modal-body" style="display:flex;flex-direction:column;gap:12px">
        <form class="form-grid-4" style="align-items:end" onsubmit={runDiscoverSearch}>
          <label class="res-field">
            <span class="micro-label">Sponsor</span>
            <input
              class="input"
              placeholder="e.g. Viking Therapeutics"
              bind:value={discoverSponsor}
            />
          </label>
          <label class="res-field">
            <span class="micro-label">Drug / Condition / NCT</span>
            <input class="input" placeholder="Optional filter…" bind:value={discoverQuery} />
          </label>
          <label class="res-field">
            <span class="micro-label">Attach to Program</span>
            <select class="input" bind:value={discoverProgramId}>
              <option value="">None</option>
              {#each programs as p}
                <option value={p.id}>{p.name}</option>
              {/each}
            </select>
          </label>
          <div>
            <button type="submit" class="btn btn-primary" disabled={discoverLoading}>
              {discoverLoading ? 'Searching…' : 'Search'}
            </button>
          </div>
        </form>

        {#if discoverError}
          <div class="form-error">{discoverError}</div>
        {/if}

        <div style="max-height:420px;overflow-y:auto;border:1px solid var(--border);border-radius:8px">
          {#if discoverLoading}
            <div class="empty-state" style="padding:28px">Querying ClinicalTrials.gov API v2…</div>
          {:else if discoverHits.length === 0}
            <div class="empty-state" style="padding:28px">
              No studies returned. Try shortening the sponsor name (e.g. removing "Inc." or
              "Therapeutics") or searching by drug code.
            </div>
          {:else}
            <table class="data-table">
              <thead>
                <tr>
                  <th>NCT / Study</th>
                  <th>Phase</th>
                  <th>Status</th>
                  <th>Prim. Comp.</th>
                  <th></th>
                </tr>
              </thead>
              <tbody>
                {#each discoverHits as hit (hit.nct_id)}
                  {@const alreadyTracked = trackedNctSet.has(hit.nct_id.toUpperCase())}
                  <tr>
                    <td>
                      <div style="display:flex;align-items:center;gap:8px">
                        <span class="mono" style="font-weight:600">{hit.nct_id}</span>
                        <span class="field-hint">{hit.sponsor}</span>
                      </div>
                      <div style="font-size:12.5px;margin-top:2px">{hit.brief_title}</div>
                      {#if hit.interventions.length > 0}
                        <div class="field-hint">{hit.interventions.slice(0, 3).join(', ')}</div>
                      {/if}
                    </td>
                    <td style="white-space:nowrap">{hit.phase || '—'}</td>
                    <td>
                      <span class="trial-status-pill {statusClass(hit.overall_status)}">
                        {hit.overall_status || '—'}
                      </span>
                    </td>
                    <td class="mono" style="white-space:nowrap">
                      {formatTrialDate(hit.primary_completion_date, hit.primary_completion_precision)}
                    </td>
                    <td class="num" style="white-space:nowrap">
                      {#if alreadyTracked}
                        <span class="scope-pill held">Tracked ✓</span>
                      {:else}
                        <button
                          type="button"
                          class="btn btn-primary"
                          disabled={trackingHitNct === hit.nct_id}
                          onclick={() => trackSearchHit(hit)}
                        >
                          {trackingHitNct === hit.nct_id ? 'Tracking…' : 'Track'}
                        </button>
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        </div>
      </div>

      <div class="modal-foot">
        <button type="button" class="btn" onclick={closeDiscoverModal}>Close</button>
      </div>
    </div>
  </div>
{/if}

{#if inspectedTrial}
  <TrialDetailDrawer
    trial={inspectedTrial}
    initialTab={inspectedTrialInitialTab}
    onClose={() => (inspectedTrialId = null)}
    onTrialUpdated={(updated) => {
      const prev = trials.find((t) => t.id === updated.id);
      trials = trials.map((t) => (t.id === updated.id ? updated : t));
      if (prev && prev.endpoint_hardness_override !== updated.endpoint_hardness_override) {
        void refreshPrograms();
      }
    }}
    onReadoutsChanged={() => {
      void refreshPrograms();
    }}
    {onToast}
  />
{/if}

{#if landscapeProgram}
  <ProgramLandscapeModal
    program={landscapeProgram}
    trackedNcts={trackedNctSet}
    onClose={() => (landscapeProgram = null)}
    onTrackHit={trackHitFromLandscape}
  />
{/if}

{#if evidenceProgram}
  <ProgramEvidenceDrawer
    program={evidenceProgram}
    valuation={valuationMap.get(evidenceProgram.id) ?? null}
    initialTab={evidenceInitialTab}
    onClose={() => (evidenceProgramId = null)}
    onProgramUpdated={refreshPrograms}
    {onToast}
  />
{/if}
