<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import { forensicsApi } from '../../lib/forensicsApi';
  import {
    ALL_CMC_STATUSES,
    CAUSAL_FACTOR_SHORT_LABELS,
    CMC_STATUS_LABELS,
    PK_PD_TIER_LABELS,
    type CausalFactorKey,
    type CmcItemStatus,
    type ConvictionTreeResponse,
    type HypothesisWhatIfResponse,
    type ProgramCmcChecklist,
    type ProgramPkPdProfile,
  } from '../../lib/forensicsTypes';
  import { researchApi } from '../../lib/researchApi';
  import {
    PROGRAM_STAGE_LABELS,
    THERAPEUTIC_AREA_LABELS,
    type DrugProgram,
    type FdaDrugLabel,
    type OpenFdaSearchHit,
    type ProgramValuation,
    type TherapeuticArea,
    type TranslationalScoreSummary,
  } from '../../lib/researchTypes';

  import CommercialIpRnpvPanel from './CommercialIpRnpvPanel.svelte';
  import ModalityFitPanel from './ModalityFitPanel.svelte';
  import PkPdWindowPanel from './PkPdWindowPanel.svelte';
  import ShelfProvenancePanel from './ShelfProvenancePanel.svelte';
  import SilentConvictionPanel from './SilentConvictionPanel.svelte';
  import TranslationalChainPanel from './TranslationalChainPanel.svelte';

  type EvidenceTab =
    | 'pos'
    | 'translational'
    | 'fda'
    | 'commercial'
    | 'pkpd'
    | 'surrogacy'
    | 'modality_fit'
    | 'conviction'
    | 'shelf_lineage';

  type EvidenceLens = 'evidence' | 'biology' | 'commercial' | 'signals';

  const TAB_TO_LENS: Record<EvidenceTab, EvidenceLens> = {
    pos: 'evidence',
    fda: 'evidence',
    pkpd: 'biology',
    translational: 'biology',
    surrogacy: 'biology',
    modality_fit: 'biology',
    commercial: 'commercial',
    conviction: 'signals',
    shelf_lineage: 'signals',
  };

  const LENS_DEFAULT_TAB: Record<EvidenceLens, EvidenceTab> = {
    evidence: 'pos',
    biology: 'pkpd',
    commercial: 'commercial',
    signals: 'conviction',
  };

  let {
    program,
    valuation = null,
    initialTab = 'pos',
    onClose,
    onProgramUpdated,
    onToast,
  }: {
    program: DrugProgram;
    valuation?: ProgramValuation | null;
    initialTab?: EvidenceTab;
    onClose: () => void;
    onProgramUpdated?: () => Promise<void> | void;
    onToast?: (msg: string) => void;
  } = $props();

  let activeTab = $state<EvidenceTab>('pos');
  let activeLens = $derived<EvidenceLens>(TAB_TO_LENS[activeTab]);
  let error = $state<string | null>(null);

  function selectLens(lens: EvidenceLens) {
    if (activeLens === lens) return;
    activeTab = LENS_DEFAULT_TAB[lens];
  }

  // PoS tab controls
  let taSaving = $state(false);
  let applyingPos = $state(false);
  let selectedTa = $state<string>('');

  // Phase 8C: 4-factor causal conviction tree & what-if shock
  let convictionTree = $state<ConvictionTreeResponse | null>(null);
  let convictionLoading = $state(false);
  let whatIfOpen = $state(false);
  let whatIfFactor = $state<CausalFactorKey>('h_bio');
  let whatIfDelta = $state('-0.5');
  let whatIfLabel = $state('');
  let whatIfBusy = $state(false);
  let whatIfResult = $state<HypothesisWhatIfResponse | null>(null);

  // Phase 8C: PK/PD Coverage (Cmin,u / IC90)
  let pkpd = $state<ProgramPkPdProfile | null>(null);
  let pkpdSaving = $state(false);
  let pkpdCmin = $state('');
  let pkpdCmax = $state('');
  let pkpdFu = $state('');
  let pkpdIc50 = $state('');
  let pkpdIc90 = $state('');
  let pkpdMw = $state('');

  // Phase 8C: Modality Pre-BLA CMC Checklist
  let cmcChecklist = $state<ProgramCmcChecklist | null>(null);
  let cmcOpen = $state(false);
  let cmcSaving = $state(false);

  // Translational matrix state
  let trLoading = $state(false);
  let trSaving = $state(false);
  let trSummary = $state<TranslationalScoreSummary | null>(null);
  let speciesScore = $state<number | null>(null);
  let speciesNotes = $state('');
  let pkPdScore = $state<number | null>(null);
  let pkPdNotes = $state('');
  let bioScore = $state<number | null>(null);
  let bioNotes = $state('');
  let genScore = $state<number | null>(null);
  let genNotes = $state('');
  let safetyScore = $state<number | null>(null);
  let safetyNotes = $state('');

  // openFDA state
  let fdaLoading = $state(false);
  let fdaSearching = $state(false);
  let fdaPinning = $state<string | null>(null);
  let busyLabelId = $state<string | null>(null);
  let fdaLabels = $state<FdaDrugLabel[]>([]);
  let fdaQuery = $state('');
  let fdaHits = $state<OpenFdaSearchHit[]>([]);
  let fdaSearched = $state(false);

  const ALL_TAS = Object.keys(THERAPEUTIC_AREA_LABELS) as TherapeuticArea[];
  const SCORE_STEPS = [0, 1, 2, 3, 4, 5];

  let lastProgramId: string | null = null;
  let loadSeq = 0;
  let fdaSearchSeq = 0;

  $effect(() => {
    const id = program.id;
    if (id !== lastProgramId) {
      lastProgramId = id;
      loadSeq += 1;
      fdaSearchSeq += 1;
      activeTab = initialTab;
      selectedTa = program.therapeutic_area ?? '';
      fdaQuery = program.mechanism_of_action || program.indication || program.name;
      fdaHits = [];
      fdaSearched = false;
      trSummary = null;
      fdaLabels = [];
      convictionTree = null;
      whatIfResult = null;
      whatIfOpen = false;
      pkpd = null;
      pkpdCmin = '';
      pkpdCmax = '';
      pkpdFu = '';
      pkpdIc50 = '';
      pkpdIc90 = '';
      pkpdMw = '';
      cmcChecklist = null;
      cmcOpen = false;
      error = null;
      void loadTranslational(id, loadSeq);
      void loadFdaLabels(id, loadSeq);
      void loadConvictionTree(id, loadSeq);
      void loadPkPdAndCmc(id, loadSeq);
    }
  });

  $effect(() => {
    selectedTa = program.therapeutic_area ?? '';
  });

  async function loadTranslational(programId: string, seq: number, summaryOnly = false) {
    if (!summaryOnly) trLoading = true;
    try {
      const res = await researchApi.getProgramTranslational(programId);
      if (seq !== loadSeq || programId !== program.id) return;
      trSummary = res.summary;
      if (!summaryOnly) {
        speciesScore = res.assessment?.species_homology_score ?? null;
        speciesNotes = res.assessment?.species_homology_notes ?? '';
        pkPdScore = res.assessment?.pk_pd_engagement_score ?? null;
        pkPdNotes = res.assessment?.pk_pd_engagement_notes ?? '';
        bioScore = res.assessment?.biomarker_bridge_score ?? null;
        bioNotes = res.assessment?.biomarker_bridge_notes ?? '';
        genScore = res.assessment?.human_genetics_score ?? null;
        genNotes = res.assessment?.human_genetics_notes ?? '';
        safetyScore = res.assessment?.safety_margin_score ?? null;
        safetyNotes = res.assessment?.safety_margin_notes ?? '';
      }
    } catch (e) {
      if (seq !== loadSeq || programId !== program.id) return;
      if (!summaryOnly) {
        error = e instanceof ApiClientError ? e.message : 'Failed to load translational matrix';
      }
    } finally {
      if (!summaryOnly && seq === loadSeq && programId === program.id) {
        trLoading = false;
      }
    }
  }

  async function saveTranslational() {
    trSaving = true;
    error = null;
    try {
      const res = await researchApi.putProgramTranslational(program.id, {
        species_homology_score: speciesScore,
        species_homology_notes: speciesNotes,
        pk_pd_engagement_score: pkPdScore,
        pk_pd_engagement_notes: pkPdNotes,
        biomarker_bridge_score: bioScore,
        biomarker_bridge_notes: bioNotes,
        human_genetics_score: genScore,
        human_genetics_notes: genNotes,
        safety_margin_score: safetyScore,
        safety_margin_notes: safetyNotes,
      });
      trSummary = res.summary;
      onToast?.('Translational matrix saved — PoS calibration refreshed');
      await onProgramUpdated?.();
      void loadConvictionTree(program.id, loadSeq);
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Failed to save translational matrix';
    } finally {
      trSaving = false;
    }
  }

  async function loadFdaLabels(programId: string, seq: number) {
    fdaLoading = true;
    try {
      const res = await researchApi.listProgramFdaLabels(programId);
      if (seq !== loadSeq || programId !== program.id) return;
      fdaLabels = res.labels;
    } catch (e) {
      if (seq !== loadSeq || programId !== program.id) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load FDA labels';
    } finally {
      if (seq === loadSeq && programId === program.id) {
        fdaLoading = false;
      }
    }
  }

  async function handleFdaSearch(e?: SubmitEvent) {
    e?.preventDefault();
    if (!fdaQuery.trim()) return;
    const seq = ++fdaSearchSeq;
    const pid = program.id;
    fdaSearching = true;
    error = null;
    try {
      const res = await researchApi.searchOpenFda(fdaQuery.trim(), 10);
      if (seq !== fdaSearchSeq || pid !== program.id) return;
      fdaHits = res.hits;
      fdaSearched = true;
    } catch (err) {
      if (seq !== fdaSearchSeq || pid !== program.id) return;
      error = err instanceof ApiClientError ? err.message : 'openFDA search failed';
    } finally {
      if (seq === fdaSearchSeq && pid === program.id) {
        fdaSearching = false;
      }
    }
  }

  async function handlePinFda(hit: OpenFdaSearchHit, isSoc: boolean) {
    fdaPinning = hit.set_id;
    error = null;
    const existing = fdaLabels.find(
      (l) => l.set_id.toLowerCase() === hit.set_id.toLowerCase(),
    );
    try {
      const saved = await researchApi.pinProgramFdaLabel(program.id, {
        ...hit,
        is_soc_benchmark: isSoc || (existing?.is_soc_benchmark ?? false),
        notes: existing?.notes ?? '',
      });
      const exists = fdaLabels.some((l) => l.id === saved.id);
      fdaLabels = exists
        ? fdaLabels.map((l) => (l.id === saved.id ? saved : l))
        : [saved, ...fdaLabels];
      onToast?.(`Pinned ${saved.brand_name} FDA label`);
      await onProgramUpdated?.();
      void loadTranslational(program.id, loadSeq, true);
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to pin FDA label';
    } finally {
      fdaPinning = null;
    }
  }

  async function handleToggleSoc(label: FdaDrugLabel) {
    if (busyLabelId) return;
    busyLabelId = label.id;
    error = null;
    try {
      const updated = await researchApi.updateFdaLabel(label.id, {
        is_soc_benchmark: !label.is_soc_benchmark,
      });
      fdaLabels = fdaLabels.map((l) => (l.id === updated.id ? updated : l));
      await onProgramUpdated?.();
      void loadTranslational(program.id, loadSeq, true);
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to update FDA label';
    } finally {
      busyLabelId = null;
    }
  }

  async function handleDeleteFda(label: FdaDrugLabel) {
    if (busyLabelId) return;
    if (!confirm(`Unpin FDA label "${label.brand_name}" from ${program.name}?`)) {
      return;
    }
    busyLabelId = label.id;
    error = null;
    try {
      await researchApi.deleteFdaLabel(label.id);
      fdaLabels = fdaLabels.filter((l) => l.id !== label.id);
      onToast?.('Removed FDA label');
      await onProgramUpdated?.();
      void loadTranslational(program.id, loadSeq, true);
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to remove FDA label';
    } finally {
      busyLabelId = null;
    }
  }

  async function handleTaChange(val: string) {
    selectedTa = val;
    taSaving = true;
    error = null;
    try {
      await researchApi.updateProgram(program.id, {
        therapeutic_area: (val || null) as TherapeuticArea | null,
      });
      onToast?.('Therapeutic area updated');
      await onProgramUpdated?.();
      void loadConvictionTree(program.id, loadSeq);
    } catch (err) {
      selectedTa = program.therapeutic_area ?? '';
      error = err instanceof ApiClientError ? err.message : 'Failed to update therapeutic area';
    } finally {
      taSaving = false;
    }
  }

  async function handleApplyEvidencePos() {
    const evPos = valuation?.pos_calibration?.evidence_pos_pct;
    if (!evPos) return;
    applyingPos = true;
    error = null;
    try {
      await researchApi.updateProgram(program.id, {
        probability_of_success: evPos,
      });
      onToast?.(`Applied Evidence PoS (${evPos}%) to ${program.name}`);
      await onProgramUpdated?.();
      void loadConvictionTree(program.id, loadSeq);
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to apply PoS';
    } finally {
      applyingPos = false;
    }
  }

  async function loadConvictionTree(programId: string, seq: number) {
    convictionLoading = true;
    try {
      const res = await forensicsApi.getProgramConvictionTree(programId);
      if (seq !== loadSeq || programId !== program.id) return;
      convictionTree = res;
      if (res.top_bottleneck) {
        whatIfFactor = res.top_bottleneck;
      }
    } catch {
      if (seq !== loadSeq || programId !== program.id) return;
      convictionTree = null;
    } finally {
      if (seq === loadSeq && programId === program.id) {
        convictionLoading = false;
      }
    }
  }

  async function runWhatIf(persist: boolean) {
    if (!convictionTree || whatIfBusy) return;
    const trimmedDelta = whatIfDelta.trim();
    if (!trimmedDelta || !Number.isFinite(Number(trimmedDelta))) {
      error = 'Enter a numeric log-odds shock (e.g. -0.5 or +0.4).';
      return;
    }
    whatIfBusy = true;
    error = null;
    try {
      const res = await forensicsApi.runHypothesisWhatIf(convictionTree.hypothesis_id, {
        factor_key: whatIfFactor,
        delta_log_odds: trimmedDelta,
        event_label: whatIfLabel.trim() || null,
        persist,
      });
      whatIfResult = res;
      if (persist) {
        onToast?.(`Persisted ${CAUSAL_FACTOR_SHORT_LABELS[whatIfFactor]} shock (${fmtDelta(res.delta_pp)})`);
        whatIfLabel = '';
        await loadConvictionTree(program.id, loadSeq);
        await onProgramUpdated?.();
      }
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'What-if simulation failed';
    } finally {
      whatIfBusy = false;
    }
  }

  async function loadPkPdAndCmc(programId: string, seq: number) {
    try {
      const [pkRes, cmcRes] = await Promise.all([
        forensicsApi.getProgramPkPd(programId).catch(() => null),
        forensicsApi.getProgramCmcChecklist(programId).catch(() => null),
      ]);
      if (seq !== loadSeq || programId !== program.id) return;
      pkpd = pkRes;
      if (pkRes) {
        pkpdCmin = pkRes.cmin_total_ng_ml ?? '';
        pkpdCmax = pkRes.cmax_total_ng_ml ?? '';
        pkpdFu = pkRes.fu_plasma ?? '';
        pkpdIc50 = pkRes.ic50_nm ?? '';
        pkpdIc90 = pkRes.ic90_nm ?? '';
        pkpdMw = pkRes.mw_da ?? '';
      }
      cmcChecklist = cmcRes;
    } catch {
      if (seq !== loadSeq || programId !== program.id) return;
    }
  }

  function optNumericStr(val: string): string | null {
    const t = val.trim();
    return t ? t : null;
  }

  async function savePkPd(e?: SubmitEvent) {
    e?.preventDefault();
    if (pkpdSaving) return;
    pkpdSaving = true;
    error = null;
    try {
      const saved = await forensicsApi.saveProgramPkPd(program.id, {
        cmin_total_ng_ml: optNumericStr(pkpdCmin),
        cmax_total_ng_ml: optNumericStr(pkpdCmax),
        fu_plasma: optNumericStr(pkpdFu),
        ic50_nm: optNumericStr(pkpdIc50),
        ic90_nm: optNumericStr(pkpdIc90),
        mw_da: optNumericStr(pkpdMw),
      });
      pkpd = saved;
      onToast?.('PK/PD coverage saved');
      void loadConvictionTree(program.id, loadSeq);
      await onProgramUpdated?.();
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to save PK/PD profile';
    } finally {
      pkpdSaving = false;
    }
  }

  async function handleCmcStatusChange(itemKey: string, nextStatus: CmcItemStatus) {
    if (!cmcChecklist || cmcSaving) return;
    cmcSaving = true;
    error = null;
    const nextItems = cmcChecklist.items.map((it) => ({
      key: it.key,
      status: it.key === itemKey ? nextStatus : it.status,
      notes: it.notes,
    }));
    try {
      const saved = await forensicsApi.saveProgramCmcChecklist(program.id, {
        items: nextItems,
      });
      cmcChecklist = saved;
      void loadConvictionTree(program.id, loadSeq);
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to update CMC checklist';
    } finally {
      cmcSaving = false;
    }
  }

  function fmtRatio(raw?: string | null): string {
    if (!raw) return '—';
    const n = Number(raw);
    return Number.isFinite(n) ? `${n.toFixed(2)}×` : raw;
  }

  function fmtPctClean(raw?: string | null): string {
    if (!raw) return '—';
    const n = Number(raw);
    return Number.isFinite(n) ? `${n.toFixed(1)}%` : `${raw}%`;
  }

  function clampPct(raw?: string | null): number {
    const n = Number(raw ?? 0);
    if (!Number.isFinite(n)) return 0;
    return Math.max(0, Math.min(100, n));
  }

  function cmcTierClass(chk: ProgramCmcChecklist): string {
    const raw = (chk.risk_tier ?? chk.readiness_tier ?? '').toLowerCase();
    if (raw === 'low' || raw === 'ready' || raw === 'robust') return 'low';
    if (raw === 'high' || raw === 'at_risk' || raw === 'critical') return 'high';
    if (raw === 'moderate' || raw === 'watch' || raw === 'marginal') return 'moderate';
    return 'info';
  }

  function cmcTierLabel(chk: ProgramCmcChecklist): string {
    const raw = chk.risk_tier ?? chk.readiness_tier ?? '';
    return raw ? raw.replace(/_/g, ' ') : '';
  }

  function gradeClass(grade?: string | null): string {
    return grade ? `g-${grade.toLowerCase()}` : '';
  }

  function fmtDelta(raw?: string | null): string {
    if (!raw) return '—';
    const n = Number(raw);
    if (!Number.isFinite(n)) return raw;
    return `${n >= 0 ? '+' : ''}${n.toFixed(1)}pp`;
  }

  let cal = $derived(valuation?.pos_calibration ?? null);
  let geneticsAutoHint = $derived(
    trSummary?.pillars.find((p) => p.key === 'human_genetics' && p.is_auto_suggested) ?? null,
  );
  let pinnedSetIds = $derived(new Set(fdaLabels.map((l) => l.set_id.toLowerCase())));
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      onClose();
    }
  }}
/>

<div
  class="modal-backdrop"
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget) onClose();
  }}
>
  <div class="modal ti-modal-wide" role="dialog" aria-modal="true" aria-label="Program Clinical Evidence">
    <div class="modal-head">
      <div>
        <div class="ce-pill-row">
          <h3 style="margin: 0;">{program.name}</h3>
          <span class="stage-pill {program.stage}">{PROGRAM_STAGE_LABELS[program.stage] ?? program.stage}</span>
          {#if cal}
            <span class="ce-badge accent mono">Ev. PoS {cal.evidence_pos_pct}%</span>
          {/if}
          {#if trSummary?.grade}
            <span class="ce-grade-box {gradeClass(trSummary.grade)}">
              Trans. {trSummary.grade}
            </span>
          {/if}
          {#if fdaLabels.some((l) => l.has_boxed_warning)}
            <span class="ce-badge bad">FDA Boxed Warning</span>
          {/if}
        </div>
        <div class="field-hint" style="margin-top: 3px;">
          {program.indication || 'No indication'} {program.mechanism_of_action ? `· ${program.mechanism_of_action}` : ''}
        </div>
      </div>
      <button type="button" class="btn sm" onclick={onClose}>Close</button>
    </div>

    <div class="modal-body ti-modal-body">
      {#if error}
        <div class="ce-flag critical" style="margin-bottom: 10px;">
          <div class="ce-flag-detail">{error}</div>
        </div>
      {/if}

      <div class="ce-lens-nav">
        <div class="ce-lens-tabs" role="tablist" aria-label="Program evidence lenses">
          <button
            type="button"
            role="tab"
            aria-selected={activeLens === 'evidence'}
            class="ce-lens-tab"
            class:active={activeLens === 'evidence'}
            onclick={() => selectLens('evidence')}
          >
            Evidence &amp; PoS
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeLens === 'biology'}
            class="ce-lens-tab"
            class:active={activeLens === 'biology'}
            onclick={() => selectLens('biology')}
          >
            Biology &amp; PK/PD
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeLens === 'commercial'}
            class="ce-lens-tab"
            class:active={activeLens === 'commercial'}
            onclick={() => selectLens('commercial')}
          >
            Commercial &amp; IP
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeLens === 'signals'}
            class="ce-lens-tab"
            class:active={activeLens === 'signals'}
            onclick={() => selectLens('signals')}
          >
            Alpha Signals <span class="ce-lens-count mono">2</span>
          </button>
        </div>

        {#if activeLens === 'evidence'}
          <div class="ce-subnav" role="tablist" aria-label="Evidence and PoS views">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'pos'}
              class="ce-subnav-btn"
              class:active={activeTab === 'pos'}
              onclick={() => (activeTab = 'pos')}
            >
              PoS Calibration {cal ? `(${cal.evidence_pos_pct}%)` : ''}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'fda'}
              class="ce-subnav-btn"
              class:active={activeTab === 'fda'}
              onclick={() => (activeTab = 'fda')}
            >
              openFDA Class &amp; SoC ({fdaLabels.length})
            </button>
          </div>
        {:else if activeLens === 'biology'}
          <div class="ce-subnav" role="tablist" aria-label="Biology and PK/PD views">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'pkpd'}
              class="ce-subnav-btn"
              class:active={activeTab === 'pkpd'}
              onclick={() => (activeTab = 'pkpd')}
            >
              PK/PD Window
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'translational'}
              class="ce-subnav-btn"
              class:active={activeTab === 'translational'}
              onclick={() => (activeTab = 'translational')}
            >
              Translational Matrix {trSummary ? `(${trSummary.assessed_pillars}/5)` : ''}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'surrogacy'}
              class="ce-subnav-btn"
              class:active={activeTab === 'surrogacy'}
              onclick={() => (activeTab = 'surrogacy')}
            >
              Biomarker Surrogacy
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'modality_fit'}
              class="ce-subnav-btn"
              class:active={activeTab === 'modality_fit'}
              onclick={() => (activeTab = 'modality_fit')}
            >
              Modality Fit
            </button>
          </div>
        {:else if activeLens === 'signals'}
          <div class="ce-subnav" role="tablist" aria-label="Alpha signals views">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'conviction'}
              class="ce-subnav-btn"
              class:active={activeTab === 'conviction'}
              onclick={() => (activeTab = 'conviction')}
            >
              Silent Conviction
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === 'shelf_lineage'}
              class="ce-subnav-btn"
              class:active={activeTab === 'shelf_lineage'}
              onclick={() => (activeTab = 'shelf_lineage')}
            >
              Shelf Lineage
            </button>
          </div>
        {/if}
      </div>

      {#if activeTab === 'pos'}
        <div class="ce-toolbar">
          <label class="field" style="min-width: 240px;">
            <span>Therapeutic Area (for historical base rate)</span>
            <select
              class="input"
              value={selectedTa}
              disabled={taSaving}
              onchange={(e) => handleTaChange((e.currentTarget as HTMLSelectElement).value)}
            >
              <option value="">
                Auto-detect ({cal ? THERAPEUTIC_AREA_LABELS[cal.therapeutic_area] : 'from indication'})
              </option>
              {#each ALL_TAS as ta (ta)}
                <option value={ta}>{THERAPEUTIC_AREA_LABELS[ta]}</option>
              {/each}
            </select>
          </label>
          {#if cal}
            <button
              type="button"
              class="btn sm btn-primary"
              disabled={applyingPos}
              onclick={handleApplyEvidencePos}
            >
              {applyingPos ? 'Applying…' : `Apply Evidence PoS (${cal.evidence_pos_pct}%)`}
            </button>
          {/if}
        </div>

        {#if cal}
          <div class="ce-pos-hero">
            <div class="ce-pos-kpi">
              <div class="ce-stat-label">Historical Base Rate</div>
              <div class="ce-pos-num">{cal.base_rate_pct}%</div>
              <div class="field-hint">
                {THERAPEUTIC_AREA_LABELS[cal.therapeutic_area]} · {PROGRAM_STAGE_LABELS[cal.stage] ?? cal.stage}
              </div>
            </div>
            <div class="ce-pos-kpi">
              <div class="ce-stat-label">Evidence-Anchored PoS</div>
              <div class="ce-pos-num" style="color: var(--accent);">{cal.evidence_pos_pct}%</div>
              <div class="field-hint">
                Confidence: {cal.confidence} ({cal.evidence_streams_count}/6 streams)
              </div>
            </div>
            <div class="ce-pos-kpi">
              <div class="ce-stat-label">Manual Analyst PoS</div>
              <div class="ce-pos-num">{cal.manual_pos_pct ? `${cal.manual_pos_pct}%` : '—'}</div>
              <div class="field-hint">
                {#if cal.delta_vs_manual_pp}
                  Ev. vs Manual: <span class="mono">{fmtDelta(cal.delta_vs_manual_pp)}</span>
                {:else}
                  No manual PoS entered yet
                {/if}
              </div>
            </div>
          </div>

          <div class="fr-conv-wrap">
            <div class="fr-section-head">
              <span class="micro-label">Causal 4-Factor Conviction</span>
              <div style="display:flex;align-items:center;gap:8px">
                {#if convictionTree}
                  <span class="fr-disclosure-meta">
                    Composite <strong class="fr-num" style="color:var(--fg)">{fmtPctClean(convictionTree.composite_pos_pct)}</strong>
                  </span>
                  <button
                    type="button"
                    class="btn btn-ghost sm"
                    onclick={() => (whatIfOpen = !whatIfOpen)}
                  >
                    {whatIfOpen ? 'Hide what-if' : 'What-if shock'}
                  </button>
                {:else if convictionLoading}
                  <span class="fr-disclosure-meta">Loading…</span>
                {/if}
              </div>
            </div>

            {#if convictionTree && convictionTree.factors.length > 0}
              <div class="fr-conv-bar-grid">
                {#each convictionTree.factors as f (f.factor_key)}
                  <div
                    class="fr-conv-factor"
                    class:bottleneck={f.is_top_bottleneck}
                    title={f.evidence_notes?.join(' · ') ?? ''}
                  >
                    <div class="fr-conv-factor-head">
                      <span class="fr-conv-factor-key">{CAUSAL_FACTOR_SHORT_LABELS[f.factor_key] ?? f.factor_key}</span>
                      <span class="fr-conv-factor-pct">{fmtPctClean(f.probability_pct)}</span>
                    </div>
                    <div class="fr-conv-track">
                      <div class="fr-conv-fill" style="width:{clampPct(f.probability_pct)}%"></div>
                    </div>
                    <div class="fr-conv-factor-sub">{f.label}</div>
                  </div>
                {/each}
              </div>

              {#if convictionTree.top_bottleneck_summary}
                <div class="fr-conv-bottleneck-line">
                  <div>
                    <span class="fr-conv-bottleneck-label">Top bottleneck</span>
                    <span>{convictionTree.top_bottleneck_summary}</span>
                  </div>
                </div>
              {/if}

              {#if whatIfOpen}
                <form
                  class="fr-whatif-bar"
                  onsubmit={(e) => {
                    e.preventDefault();
                    void runWhatIf(false);
                  }}
                >
                  <select class="input" style="width:92px" bind:value={whatIfFactor} aria-label="Causal factor">
                    <option value="h_bio">H_bio</option>
                    <option value="h_drug">H_drug</option>
                    <option value="h_trial">H_trial</option>
                    <option value="h_reg">H_reg</option>
                  </select>
                  <input
                    class="input fr-num"
                    style="width:76px"
                    type="text"
                    inputmode="decimal"
                    bind:value={whatIfDelta}
                    placeholder="-0.5"
                    aria-label="Log-odds delta"
                    title="Delta log-odds (e.g. -0.5 or +0.4)"
                  />
                  <input
                    class="input"
                    style="flex:1;min-width:140px"
                    type="text"
                    bind:value={whatIfLabel}
                    placeholder="Optional event label (e.g. rival Ph2 futility)"
                  />
                  <button type="submit" class="btn btn-ghost sm" disabled={whatIfBusy}>
                    {whatIfBusy ? '…' : 'Preview'}
                  </button>
                  <button
                    type="button"
                    class="btn btn-ghost sm"
                    disabled={whatIfBusy}
                    onclick={() => void runWhatIf(true)}
                  >
                    Persist
                  </button>
                  {#if whatIfResult}
                    {@const isPos = Number(whatIfResult.delta_pp) >= 0}
                    <span class="fr-whatif-delta {isPos ? 'pos' : 'neg'}">
                      {fmtPctClean(whatIfResult.before_pos_pct)} → {fmtPctClean(whatIfResult.after_pos_pct)} ({fmtDelta(whatIfResult.delta_pp)})
                    </span>
                  {/if}
                </form>
              {/if}
            {/if}
          </div>

          <div class="micro-label" style="margin-bottom: 8px;">Evidence Calibration Waterfall</div>
          {#if cal.adjustments.length === 0}
            <div class="empty-state">
              No 7A/7B/7C scientific evidence signals attached yet — Evidence PoS equals the
              historical {THERAPEUTIC_AREA_LABELS[cal.therapeutic_area]} × {PROGRAM_STAGE_LABELS[cal.stage] ?? cal.stage} base rate.
              Link targets (7B), score trial rigor (7A), log readouts, complete the translational
              matrix, or pin FDA class labels to calibrate.
            </div>
          {:else}
            <div class="ce-waterfall">
              {#each cal.adjustments as adj (adj.source + adj.label)}
                {@const isPos = Number(adj.delta_pp) >= 0}
                <div class="ce-wf-row">
                  <div><strong>{adj.label}</strong></div>
                  <div class="ce-wf-delta {isPos ? 'pos' : 'neg'}">{fmtDelta(adj.delta_pp)}</div>
                  <div class="field-hint">{adj.rationale}</div>
                </div>
              {/each}
            </div>
          {/if}
        {:else}
          <div class="empty-state">PoS calibration is unavailable for this program.</div>
        {/if}

      {:else if activeTab === 'translational'}
        <div class="ce-toolbar">
          <div>
            <div class="micro-label">5-Pillar Animal-to-Human Translational Fidelity Matrix</div>
            <div class="field-hint">
              Score each pillar 0 (poor / high risk) to 5 (gold-standard human translatability). Leave blank if unassessed.
            </div>
          </div>
          <div class="ce-pill-row">
            {#if trSummary?.total_score}
              <span class="ce-grade-box {gradeClass(trSummary.grade)}">
                {#if trSummary.grade}Grade {trSummary.grade} · {/if}{trSummary.total_score}/100
              </span>
            {/if}
            <button type="button" class="btn sm btn-primary" disabled={trSaving} onclick={saveTranslational}>
              {trSaving ? 'Saving…' : 'Save Matrix'}
            </button>
          </div>
        </div>

        {#if trLoading}
          <div class="empty-state">Loading translational matrix…</div>
        {:else}
          {#if trSummary && trSummary.flags.length > 0}
            <div class="ce-flag-list" style="margin-bottom: 10px;">
              {#each trSummary.flags as fl, idx (idx)}
                <div class="ce-flag warning">
                  <div class="ce-flag-detail">{fl}</div>
                </div>
              {/each}
            </div>
          {/if}

          <div class="ce-pillar-card">
            <div class="ce-pillar-head">
              <div>
                <strong>1. Species Homology &amp; Preclinical Model Fidelity</strong>
                <span class="field-hint"> (20% weight — NHP/humanized vs rodent xenograft)</span>
              </div>
              <div class="ce-score-pills">
                <button type="button" class="ce-score-pill" class:active={speciesScore === null} onclick={() => (speciesScore = null)}>—</button>
                {#each SCORE_STEPS as s (s)}
                  <button type="button" class="ce-score-pill" class:active={speciesScore === s} onclick={() => (speciesScore = s)}>{s}</button>
                {/each}
              </div>
            </div>
            <input class="input" type="text" bind:value={speciesNotes} placeholder="Rationale: e.g. 98% NHP homology, human primary organoid confirmation…" />
          </div>

          <div class="ce-pillar-card">
            <div class="ce-pillar-head">
              <div>
                <strong>2. PK/PD &amp; Target Engagement</strong>
                <span class="field-hint"> (25% weight — free drug exposure vs IC90, receptor occupancy)</span>
              </div>
              <div class="ce-score-pills">
                <button type="button" class="ce-score-pill" class:active={pkPdScore === null} onclick={() => (pkPdScore = null)}>—</button>
                {#each SCORE_STEPS as s (s)}
                  <button type="button" class="ce-score-pill" class:active={pkPdScore === s} onclick={() => (pkPdScore = s)}>{s}</button>
                {/each}
              </div>
            </div>
            <input class="input" type="text" bind:value={pkPdNotes} placeholder="Rationale: e.g. >90% target occupancy at trough in human MAD…" />
          </div>

          <div class="ce-pillar-card">
            <div class="ce-pillar-head">
              <div>
                <strong>3. Translational Biomarker Bridge</strong>
                <span class="field-hint"> (20% weight — validated PD/surrogate bridge to clinical endpoint)</span>
              </div>
              <div class="ce-score-pills">
                <button type="button" class="ce-score-pill" class:active={bioScore === null} onclick={() => (bioScore = null)}>—</button>
                {#each SCORE_STEPS as s (s)}
                  <button type="button" class="ce-score-pill" class:active={bioScore === s} onclick={() => (bioScore = s)}>{s}</button>
                {/each}
              </div>
            </div>
            <input class="input" type="text" bind:value={bioNotes} placeholder="Rationale: e.g. pSTAT4 inhibition tracks PASI75 across prior class drugs…" />
          </div>

          <div class="ce-pillar-card">
            <div class="ce-pillar-head">
              <div>
                <strong>4. Human Genetic Concordance</strong>
                <span class="field-hint"> (20% weight — GWAS / Mendelian LoF / GoF directional match)</span>
                {#if geneticsAutoHint && genScore === null}
                  <span class="ce-badge accent" style="margin-left: 6px;">
                    Auto-suggested: {geneticsAutoHint.score}/5 (Open Targets)
                  </span>
                {/if}
              </div>
              <div class="ce-score-pills">
                <button type="button" class="ce-score-pill" class:active={genScore === null} onclick={() => (genScore = null)}>Auto</button>
                {#each SCORE_STEPS as s (s)}
                  <button type="button" class="ce-score-pill" class:active={genScore === s} onclick={() => (genScore = s)}>{s}</button>
                {/each}
              </div>
            </div>
            <input
              class="input"
              type="text"
              bind:value={genNotes}
              placeholder={geneticsAutoHint ? geneticsAutoHint.notes : 'Rationale: human protective variants or somatic driver evidence…'}
            />
          </div>

          <div class="ce-pillar-card">
            <div class="ce-pillar-head">
              <div>
                <strong>5. Safety Margin &amp; Therapeutic Index</strong>
                <span class="field-hint"> (15% weight — NOAEL exposure multiple, GLP tox, class black boxes)</span>
              </div>
              <div class="ce-score-pills">
                <button type="button" class="ce-score-pill" class:active={safetyScore === null} onclick={() => (safetyScore = null)}>—</button>
                {#each SCORE_STEPS as s (s)}
                  <button type="button" class="ce-score-pill" class:active={safetyScore === s} onclick={() => (safetyScore = s)}>{s}</button>
                {/each}
              </div>
            </div>
            <input class="input" type="text" bind:value={safetyNotes} placeholder="Rationale: e.g. 12× NOAEL margin in 28-day NHP GLP tox…" />
          </div>

          <div class="fr-pkpd-section">
            <div class="fr-section-head">
              <div>
                <div class="micro-label">PK/PD Coverage (Cmin,u / IC90)</div>
                <div class="field-hint">
                  Free trough concentration bridge against cellular potency.
                </div>
              </div>
              <button
                type="button"
                class="btn btn-ghost sm"
                disabled={pkpdSaving}
                onclick={() => void savePkPd()}
              >
                {pkpdSaving ? 'Saving…' : 'Save PK/PD'}
              </button>
            </div>

            <form class="fr-pkpd-inputs" onsubmit={savePkPd}>
              <label class="fr-bm-field">
                <span>Cmin tot (ng/mL)</span>
                <input class="input fr-num" type="text" inputmode="decimal" bind:value={pkpdCmin} placeholder="e.g. 420" />
              </label>
              <label class="fr-bm-field">
                <span>Cmax tot (ng/mL)</span>
                <input class="input fr-num" type="text" inputmode="decimal" bind:value={pkpdCmax} placeholder="e.g. 1800" />
              </label>
              <label class="fr-bm-field">
                <span>fu (0–1)</span>
                <input class="input fr-num" type="text" inputmode="decimal" bind:value={pkpdFu} placeholder="e.g. 0.05" />
              </label>
              <label class="fr-bm-field">
                <span>IC50 (nM)</span>
                <input class="input fr-num" type="text" inputmode="decimal" bind:value={pkpdIc50} placeholder="e.g. 4.2" />
              </label>
              <label class="fr-bm-field">
                <span>IC90 (nM)</span>
                <input class="input fr-num" type="text" inputmode="decimal" bind:value={pkpdIc90} placeholder="e.g. 18.0" />
              </label>
              <label class="fr-bm-field">
                <span>MW (Da)</span>
                <input class="input fr-num" type="text" inputmode="decimal" bind:value={pkpdMw} placeholder="e.g. 480" />
              </label>
            </form>

            {#if pkpd}
              <div class="fr-pkpd-metrics {pkpd.coverage_tier}">
                <span class="fr-pkpd-kv">
                  <span class="fr-pkpd-k">Cmin,u</span>
                  <span class="fr-pkpd-v">{pkpd.cmin_unbound_nm ? `${Number(pkpd.cmin_unbound_nm).toFixed(1)} nM` : '—'}</span>
                </span>
                <span class="fr-pkpd-kv">
                  <span class="fr-pkpd-k">Cmin,u/IC50</span>
                  <span class="fr-pkpd-v">{fmtRatio(pkpd.cmin_u_over_ic50)}</span>
                </span>
                <span class="fr-pkpd-kv">
                  <span class="fr-pkpd-k">Cmin,u/IC90</span>
                  <span class="fr-pkpd-v">{fmtRatio(pkpd.cmin_u_over_ic90)}</span>
                </span>
                <span class="fr-pkpd-kv">
                  <span class="fr-pkpd-k">Peak/Trough</span>
                  <span class="fr-pkpd-v">{fmtRatio(pkpd.peak_trough_ratio)}</span>
                </span>
                <span class="fr-tier-text {pkpd.coverage_tier}" style="margin-left:auto">
                  {PK_PD_TIER_LABELS[pkpd.coverage_tier] ?? pkpd.coverage_tier}
                </span>
              </div>
            {/if}
          </div>

          <div class="fr-disclosure-bar" style="margin-top: var(--gutter-sm);">
            <button
              type="button"
              class="fr-disclosure-toggle"
              aria-expanded={cmcOpen}
              onclick={() => (cmcOpen = !cmcOpen)}
            >
              <span>{cmcOpen ? '▾' : '▸'} Pre-BLA CMC Checklist</span>
              {#if cmcChecklist}
                <span class="fr-disclosure-meta">
                  {cmcChecklist.modality.replace(/_/g, ' ')} · {fmtPctClean(cmcChecklist.readiness_score_pct)}
                </span>
                <span class="fr-tier-text {cmcTierClass(cmcChecklist)}">
                  {cmcTierLabel(cmcChecklist)}
                </span>
              {/if}
            </button>
          </div>

          {#if cmcOpen}
            <div class="fr-disclosure-body">
              {#if cmcChecklist && cmcChecklist.items.length > 0}
                <table class="fr-cmc-table">
                  <thead>
                    <tr>
                      <th>CMC Readiness Item</th>
                      <th class="num">Wt</th>
                      <th style="width:128px">Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {#each cmcChecklist.items as item (item.key)}
                      <tr>
                        <td>
                          <div style="color:var(--fg)">{item.label}</div>
                          {#if item.category}
                            <div class="fr-disclosure-meta">{item.category}</div>
                          {/if}
                        </td>
                        <td class="num">{item.weight_pct ?? item.weight ?? '—'}%</td>
                        <td>
                          <select
                            class="input fr-cmc-status-select"
                            value={item.status}
                            disabled={cmcSaving}
                            aria-label={`Status for ${item.label}`}
                            onchange={(e) =>
                              handleCmcStatusChange(
                                item.key,
                                (e.currentTarget as HTMLSelectElement).value as CmcItemStatus,
                              )}
                          >
                            {#each ALL_CMC_STATUSES as st (st)}
                              <option value={st}>{CMC_STATUS_LABELS[st]}</option>
                            {/each}
                          </select>
                        </td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              {:else}
                <div class="dim" style="font-size:12px">No CMC checklist items available for this modality.</div>
              {/if}
            </div>
          {/if}
        {/if}

      {:else if activeTab === 'fda'}
        <form class="ce-toolbar" onsubmit={handleFdaSearch}>
          <input
            class="input"
            type="text"
            bind:value={fdaQuery}
            placeholder="Search openFDA by brand, generic, pharmacologic class, or indication…"
            style="flex: 1; min-width: 240px;"
          />
          <button type="submit" class="btn sm btn-primary" disabled={fdaSearching}>
            {fdaSearching ? 'Searching openFDA…' : 'Search FDA Labels'}
          </button>
        </form>

        {#if fdaHits.length > 0}
          <div class="micro-label" style="margin-bottom: 6px;">openFDA Search Results ({fdaHits.length})</div>
          {#each fdaHits as hit (hit.set_id)}
            {@const alreadyPinned = pinnedSetIds.has(hit.set_id.toLowerCase())}
            <div class="ce-card">
              <div class="ce-card-head">
                <div>
                  <div class="ce-card-title">
                    {hit.brand_name}
                    {#if hit.generic_name && hit.generic_name.toLowerCase() !== hit.brand_name.toLowerCase()}
                      <span class="field-hint">({hit.generic_name})</span>
                    {/if}
                  </div>
                  <div class="ce-card-sub">
                    {hit.manufacturer ?? 'Unknown sponsor'}
                    {#if hit.application_number} · <span class="mono">{hit.application_number}</span>{/if}
                    {#if hit.pharm_class.length > 0} · {hit.pharm_class.slice(0, 2).join(', ')}{/if}
                  </div>
                </div>
                <div class="ce-pill-row">
                  {#if hit.has_boxed_warning}
                    <span class="ce-badge bad">BOXED WARNING</span>
                  {/if}
                  <button
                    type="button"
                    class="btn sm"
                    disabled={fdaPinning === hit.set_id}
                    onclick={() => handlePinFda(hit, false)}
                  >
                    {alreadyPinned ? 'Update Pin' : '+ Pin Class'}
                  </button>
                  <button
                    type="button"
                    class="btn sm btn-primary"
                    disabled={fdaPinning === hit.set_id}
                    onclick={() => handlePinFda(hit, true)}
                  >
                    + Pin as SoC
                  </button>
                </div>
              </div>
              {#if hit.boxed_warning}
                <div class="ce-boxed-warning">
                  <div class="ce-boxed-warning-label">FDA Boxed Warning</div>
                  {hit.boxed_warning}
                </div>
              {/if}
              {#if hit.indications_and_usage}
                <div class="field-hint">{hit.indications_and_usage}</div>
              {/if}
            </div>
          {/each}
        {:else if fdaSearched}
          <div class="empty-state" style="margin-bottom: 12px;">
            No FDA drug labels matched “{fdaQuery}”. Try a generic drug name or approved class comparator.
          </div>
        {/if}

        <div class="micro-label" style="margin: 12px 0 6px;">
          Pinned FDA Class &amp; SoC Labels ({fdaLabels.length})
        </div>
        {#if fdaLoading}
          <div class="empty-state">Loading pinned FDA labels…</div>
        {:else if fdaLabels.length === 0}
          <div class="empty-state">
            No FDA labels pinned to {program.name} yet. Search openFDA above to benchmark approved
            Standard of Care drugs and check for class Boxed Warnings.
          </div>
        {:else}
          {#each fdaLabels as lbl (lbl.id)}
            <div class="ce-card">
              <div class="ce-card-head">
                <div>
                  <div class="ce-card-title">
                    {lbl.brand_name}
                    {#if lbl.generic_name && lbl.generic_name.toLowerCase() !== lbl.brand_name.toLowerCase()}
                      <span class="field-hint">({lbl.generic_name})</span>
                    {/if}
                  </div>
                  <div class="ce-card-sub">
                    {lbl.manufacturer ?? 'Unknown manufacturer'}
                    {#if lbl.application_number} · <span class="mono">{lbl.application_number}</span>{/if}
                    {#if lbl.effective_time} · Label {lbl.effective_time}{/if}
                  </div>
                </div>
                <div class="ce-pill-row">
                  {#if lbl.is_soc_benchmark}
                    <span class="ce-badge accent">SoC Benchmark</span>
                  {/if}
                  {#if lbl.has_boxed_warning}
                    <span class="ce-badge bad">BOXED WARNING</span>
                  {:else}
                    <span class="ce-badge good">No Boxed Warning</span>
                  {/if}
                  <button
                    type="button"
                    class="btn sm"
                    disabled={busyLabelId === lbl.id}
                    onclick={() => handleToggleSoc(lbl)}
                  >
                    {lbl.is_soc_benchmark ? 'Unmark SoC' : 'Mark SoC'}
                  </button>
                  <button
                    type="button"
                    class="btn sm"
                    disabled={busyLabelId === lbl.id}
                    onclick={() => handleDeleteFda(lbl)}
                    title="Unpin"
                  >
                    ×
                  </button>
                </div>
              </div>
              {#if lbl.pharm_class.length > 0}
                <div class="ce-pill-row" style="margin-bottom: 6px;">
                  {#each lbl.pharm_class.slice(0, 3) as pc (pc)}
                    <span class="ce-badge">{pc}</span>
                  {/each}
                </div>
              {/if}
              {#if lbl.boxed_warning}
                <div class="ce-boxed-warning">
                  <div class="ce-boxed-warning-label">FDA Boxed Warning</div>
                  {lbl.boxed_warning}
                </div>
              {/if}
              {#if lbl.indications_and_usage}
                <div class="field-hint" style="margin-top: 4px;">
                  <strong>Indications:</strong> {lbl.indications_and_usage}
                </div>
              {/if}
              {#if lbl.warnings_and_cautions}
                <div class="field-hint" style="margin-top: 4px;">
                  <strong>Warnings:</strong> {lbl.warnings_and_cautions}
                </div>
              {/if}
            </div>
          {/each}
        {/if}
      {:else if activeTab === 'commercial'}
        <CommercialIpRnpvPanel
          programId={program.id}
          programName={program.name}
          programStage={PROGRAM_STAGE_LABELS[program.stage] ?? program.stage}
          indication={program.indication ?? ''}
          {onToast}
        />
      {:else if activeTab === 'pkpd'}
        <PkPdWindowPanel
          programId={program.id}
          programModality={program.modality}
          {onToast}
        />
      {:else if activeTab === 'surrogacy'}
        <TranslationalChainPanel
          programId={program.id}
          programName={program.name}
          {onToast}
        />
      {:else if activeTab === 'modality_fit'}
        <ModalityFitPanel
          programId={program.id}
          defaultTargetSymbol={program.targets?.[0]?.hgnc_symbol ?? ''}
          defaultModality={program.modality}
          defaultTa={program.therapeutic_area ?? 'oncology'}
          {onToast}
        />
      {:else if activeTab === 'conviction'}
        <SilentConvictionPanel
          programId={program.id}
          programName={program.name}
          sponsorName={program.partner_name ?? ''}
          {onToast}
        />
      {:else if activeTab === 'shelf_lineage'}
        <ShelfProvenancePanel
          programId={program.id}
          programName={program.name}
          currentStage={program.stage}
          currentSponsor={program.partner_name ?? ''}
          {onToast}
        />
      {/if}
    </div>
  </div>
</div>
