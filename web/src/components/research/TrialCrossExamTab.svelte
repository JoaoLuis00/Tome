<script lang="ts">
  import { forensicsApi } from '../../lib/forensicsApi';
  import type {
    CrossExamCandidateTrial,
    ProtocolCrossExamResult,
  } from '../../lib/forensicsTypes';
  import type { ClinicalTrial } from '../../lib/researchTypes';

  interface Props {
    trial: ClinicalTrial;
    onToast?: (msg: string) => void;
  }

  let { trial, onToast }: Props = $props();

  let comparisons = $state<ProtocolCrossExamResult[]>([]);
  let candidates = $state<CrossExamCandidateTrial[]>([]);
  let selectedCandidateId = $state('');
  let activeComparison = $state<ProtocolCrossExamResult | null>(null);
  let swapOrder = $state(false);
  let loading = $state(false);
  let running = $state(false);
  let error = $state<string | null>(null);

  let loadSeq = 0;

  function phaseRank(phase: string | null | undefined): number {
    const p = (phase ?? '').toUpperCase();
    if (p.includes('EARLY') || p.includes('PHASE1') || p.includes('PHASE 1')) {
      if (p.includes('2')) return 1.5;
      return 1;
    }
    if (p.includes('PHASE2') || p.includes('PHASE 2')) {
      if (p.includes('3')) return 2.5;
      return 2;
    }
    if (p.includes('PHASE3') || p.includes('PHASE 3')) return 3;
    if (p.includes('PHASE4') || p.includes('PHASE 4')) return 4;
    return 2;
  }

  function truncate(s: string, maxLen: number): string {
    if (s.length <= maxLen) return s;
    return `${s.slice(0, maxLen - 1)}…`;
  }

  async function loadCrossExams(trialId: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const data = await forensicsApi.getTrialCrossExams(trialId);
      if (seq !== loadSeq || trialId !== trial.id) return;
      comparisons = data.comparisons;
      candidates = data.candidate_trials;
      activeComparison = data.comparisons[0] ?? null;
      if (data.candidate_trials.length > 0) {
        const currentStillValid = data.candidate_trials.some(
          (c) => c.id === selectedCandidateId,
        );
        if (!currentStillValid) {
          selectedCandidateId = data.candidate_trials[0].id;
        }
      } else {
        selectedCandidateId = '';
      }
      swapOrder = false;
    } catch (err) {
      if (seq !== loadSeq || trialId !== trial.id) return;
      error = err instanceof Error ? err.message : 'Failed to load cross-exams';
    } finally {
      if (seq === loadSeq && trialId === trial.id) {
        loading = false;
      }
    }
  }

  $effect(() => {
    const id = trial.id;
    void loadCrossExams(id);
  });

  const selectedCandidate = $derived(
    candidates.find((c) => c.id === selectedCandidateId) ?? null,
  );

  const orderedPair = $derived.by(() => {
    if (!selectedCandidate) return null;
    const trialRank = phaseRank(trial.phase);
    const candRank = phaseRank(selectedCandidate.phase);
    const candidateIsEarlier =
      candRank < trialRank ||
      (candRank === trialRank &&
        (selectedCandidate.enrollment ?? Number.MAX_SAFE_INTEGER) <
          (trial.enrollment ?? Number.MAX_SAFE_INTEGER));
    const flip = swapOrder ? !candidateIsEarlier : candidateIsEarlier;
    if (flip) {
      return {
        earlyId: selectedCandidate.id,
        earlyNct: selectedCandidate.nct_id,
        pivotalId: trial.id,
        pivotalNct: trial.nct_id,
      };
    }
    return {
      earlyId: trial.id,
      earlyNct: trial.nct_id,
      pivotalId: selectedCandidate.id,
      pivotalNct: selectedCandidate.nct_id,
    };
  });

  async function runCompare() {
    if (!orderedPair || running) return;
    running = true;
    error = null;
    try {
      const result = await forensicsApi.crossExamineTrials({
        early_trial_id: orderedPair.earlyId,
        pivotal_trial_id: orderedPair.pivotalId,
        persist: true,
      });
      activeComparison = result;
      comparisons = [
        result,
        ...comparisons.filter(
          (c) =>
            !(
              c.early_trial_id === result.early_trial_id &&
              c.pivotal_trial_id === result.pivotal_trial_id
            ),
        ),
      ];
      onToast?.(
        `Cross-examined ${result.early.nct_id} → ${result.pivotal.nct_id}`,
      );
    } catch (err) {
      error = err instanceof Error ? err.message : 'Cross-examination failed';
    } finally {
      running = false;
    }
  }

  function tierLabel(tier: 'low' | 'moderate' | 'high'): string {
    if (tier === 'high') return 'High risk';
    if (tier === 'moderate') return 'Moderate risk';
    return 'Low risk';
  }
</script>

<div class="fr-xexam-wrap">
  <div class="fr-xexam-bar">
    {#if candidates.length > 0}
      <select
        class="input fr-xexam-select"
        aria-label="Select comparator trial"
        bind:value={selectedCandidateId}
        onchange={() => (swapOrder = false)}
      >
        {#each candidates as c (c.id)}
          <option value={c.id}>
            {c.nct_id} · {c.phase || 'N/A'}{c.enrollment ? ` · N=${c.enrollment}` : ''} — {truncate(c.title, 52)}
          </option>
        {/each}
      </select>

      {#if orderedPair}
        <button
          type="button"
          class="btn sm btn-ghost fr-num"
          title="Swap early vs pivotal direction"
          onclick={() => (swapOrder = !swapOrder)}
        >
          {orderedPair.earlyNct} → {orderedPair.pivotalNct} ⇄
        </button>
      {/if}

      <button
        type="button"
        class="btn sm btn-ghost"
        disabled={running || !orderedPair}
        onclick={runCompare}
      >
        {running ? 'Comparing…' : 'Compare'}
      </button>
    {:else if !loading}
      <span class="field-hint">
        No peer trials found on this asset/program to cross-examine against <span class="mono">{trial.nct_id}</span>.
      </span>
    {/if}
  </div>

  {#if error}
    <div class="fr-flag-line critical">
      <span class="fr-flag-title">Error</span>
      <span class="fr-flag-detail">{error}</span>
    </div>
  {/if}

  {#if comparisons.length > 1}
    <div class="chip-bar" role="group" aria-label="Saved protocol comparisons">
      {#each comparisons as cmp (`${cmp.early_trial_id}:${cmp.pivotal_trial_id}:${cmp.created_at}`)}
        {@const isCurrent =
          activeComparison?.early_trial_id === cmp.early_trial_id &&
          activeComparison?.pivotal_trial_id === cmp.pivotal_trial_id &&
          activeComparison?.created_at === cmp.created_at}
        <button
          type="button"
          class="chip-btn fr-num"
          class:active={isCurrent}
          onclick={() => (activeComparison = cmp)}
        >
          {cmp.early.nct_id} → {cmp.pivotal.nct_id} ({Math.round(Number(cmp.translation_risk_score))})
        </button>
      {/each}
    </div>
  {/if}

  {#if loading && !activeComparison}
    <div class="field-hint">Loading protocol cross-examinations…</div>
  {:else if activeComparison}
    {@const cmp = activeComparison}
    <div class="fr-xexam-summary">
      <div>
        <div class="fr-xexam-score-block">
          <span class="micro-label">Translation Risk</span>
          <span class="fr-xexam-score">
            {Number(cmp.translation_risk_score).toFixed(0)}<span class="dim" style="font-size:12px">/100</span>
          </span>
          <span class="fr-tier-text {cmp.risk_tier}">{tierLabel(cmp.risk_tier)}</span>
        </div>
        <div class="fr-xexam-summary-text">{cmp.summary}</div>
      </div>
      <div class="field-hint fr-num" style="white-space:nowrap">
        {cmp.early.nct_id} ({cmp.early.phase || 'Early'}) → {cmp.pivotal.nct_id} ({cmp.pivotal.phase || 'Pivotal'})
      </div>
    </div>

    {#if cmp.flags.length > 0}
      <div class="fr-flag-strip">
        {#each cmp.flags as fl, idx (`${fl.kind}:${idx}`)}
          <div class="fr-flag-line {fl.severity}">
            <span class="fr-flag-title">{fl.title}</span>
            <span class="fr-flag-detail">{fl.detail}</span>
          </div>
        {/each}
      </div>
    {/if}

    {#if cmp.predicate_diffs.length > 0}
      <div class="ti-table-wrap">
        <table class="data-table compact">
          <thead>
            <tr>
              <th style="width:20%">Dimension</th>
              <th style="width:28%">Early ({cmp.early.nct_id})</th>
              <th style="width:28%">Pivotal ({cmp.pivotal.nct_id})</th>
              <th style="width:24%">Shift</th>
            </tr>
          </thead>
          <tbody>
            {#each cmp.predicate_diffs as diff, idx (`${diff.dimension}:${idx}`)}
              <tr>
                <td style="font-weight:500">{diff.dimension}</td>
                <td class="fr-num" style="font-size:12px">{diff.early_value}</td>
                <td class="fr-num" style="font-size:12px">{diff.pivotal_value}</td>
                <td>
                  <span class="fr-redline-shift {diff.severity}">{diff.shift_label}</span>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {:else if candidates.length > 0}
    <div class="empty-state" style="padding:16px">
      Select an earlier or pivotal trial above and click <strong>Compare</strong> to redline eligibility predicates, endpoint hardness, timeframe, comparator, and geographic site mix.
    </div>
  {/if}
</div>
