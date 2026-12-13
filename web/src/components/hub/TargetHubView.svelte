<script lang="ts">
  import { forensicsApi } from '../../lib/forensicsApi';
  import {
    GENETIC_DIRECTIONALITY_LABELS,
    type GeneticDirectionality,
    type TargetRadarPoint,
  } from '../../lib/forensicsTypes';
  import { researchApi } from '../../lib/researchApi';
  import {
    TARGET_ACTION_LABELS,
    type LiteraturePaper,
    type OpenTargetsSearchHit,
    type TargetDetailResponse,
    type TargetHubResponse,
    type TargetHubRow,
    type TickerNavTarget,
  } from '../../lib/researchTypes';
  import LiteraturePanel from '../research/LiteraturePanel.svelte';
  import CompetitiveMatrixPanel from './CompetitiveMatrixPanel.svelte';
  import MoaRadarView from './MoaRadarView.svelte';
  import ShockwaveScannerPanel from './ShockwaveScannerPanel.svelte';

  interface Props {
    refreshTick: number;
    onOpenAssetById?: (assetId: string, target?: TickerNavTarget) => void;
    onToast?: (msg: string) => void;
  }

  let { refreshTick, onOpenAssetById, onToast }: Props = $props();

  let hub = $state<TargetHubResponse | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  let searchFilter = $state('');
  let pathwayFilter = $state('');
  let heldOnly = $state(false);
  let viewMode = $state<'list' | 'radar' | 'matrix' | 'shockwave'>('list');
  let radarReloadTick = $state(0);
  let radarPointsById = $state<Record<string, TargetRadarPoint>>({});
  let savingDirectionalityId = $state<string | null>(null);

  const DIRECTIONALITY_OPTIONS: GeneticDirectionality[] = [
    'unverified',
    'gain_of_function_inhibit',
    'loss_of_function_protect',
    'loss_of_function_disease',
  ];

  let selectedTargetId = $state<string | null>(null);
  let detail = $state<TargetDetailResponse | null>(null);
  let loadingDetail = $state(false);
  let detailTab = $state<'genetics' | 'tractability' | 'literature'>('genetics');
  let syncingTargetId = $state<string | null>(null);
  let deletingTargetId = $state<string | null>(null);

  // Create / Open Targets search drawer
  let addOpen = $state(false);
  let otQuery = $state('');
  let otSearching = $state(false);
  let otHits = $state<OpenTargetsSearchHit[]>([]);
  let otError = $state<string | null>(null);

  let manualSymbol = $state('');
  let manualName = $state('');
  let manualEnsembl = $state('');
  let manualPathway = $state('');
  let manualSummary = $state('');
  let creating = $state(false);
  let hubLoadSeq = 0;
  let otSearchSeq = 0;

  const STAGE_LABELS: Record<string, string> = {
    preclinical: 'Preclinical',
    phase1: 'Phase 1',
    phase1_2: 'Phase 1/2',
    phase2: 'Phase 2',
    phase2_3: 'Phase 2/3',
    phase3: 'Phase 3',
    filed: 'Filed',
    approved: 'Approved',
    discontinued: 'Discontinued',
  };

  function formatStage(stage: string): string {
    return STAGE_LABELS[stage] ?? stage;
  }

  function safeHttpUrl(raw?: string | null): string | null {
    if (!raw) return null;
    const trimmed = raw.trim();
    if (!trimmed) return null;
    try {
      const parsed = new URL(trimmed);
      if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
        return parsed.toString();
      }
      return null;
    } catch {
      return null;
    }
  }

  function isNumericPmid(raw?: string | null): boolean {
    return Boolean(raw && /^\d+$/.test(raw.trim()));
  }

  function handleRadarPointsLoaded(points: TargetRadarPoint[]) {
    const next: Record<string, TargetRadarPoint> = {};
    for (const pt of points) {
      next[pt.target_id] = pt;
    }
    radarPointsById = next;
  }

  async function prefetchRadarMeta() {
    try {
      const res = await forensicsApi.getTargetRadar();
      handleRadarPointsLoaded(res.points);
    } catch {
      // Non-blocking background enrichment for LOEUF / subcellular metadata
    }
  }

  async function handleDirectionalityChange(targetId: string, rawVal: string) {
    const nextVal: GeneticDirectionality | null = rawVal
      ? (rawVal as GeneticDirectionality)
      : null;
    savingDirectionalityId = targetId;
    try {
      const res = await forensicsApi.updateTargetDirectionality(targetId, nextVal);
      if (detail && detail.target.id === targetId) {
        detail = {
          ...detail,
          target: {
            ...detail.target,
            directionality_verified: res.directionality_verified,
          },
        };
      }
      if (hub) {
        hub = {
          ...hub,
          targets: hub.targets.map((row) =>
            row.target.id === targetId
              ? {
                  ...row,
                  target: {
                    ...row.target,
                    directionality_verified: res.directionality_verified,
                  },
                }
              : row,
          ),
        };
      }
      radarReloadTick += 1;
      if (viewMode === 'list') {
        void prefetchRadarMeta();
      }
      const label = res.directionality_verified
        ? GENETIC_DIRECTIONALITY_LABELS[res.directionality_verified]
        : 'Unverified';
      onToast?.(`Directionality for ${res.hgnc_symbol}: ${label}`);
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to update directionality';
    } finally {
      if (savingDirectionalityId === targetId) {
        savingDirectionalityId = null;
      }
    }
  }

  async function loadHub() {
    const seq = ++hubLoadSeq;
    loading = true;
    error = null;
    try {
      const data = await researchApi.listTargets();
      if (seq !== hubLoadSeq) return;
      hub = data;
      if (data.targets.length > 0) {
        const stillExists = data.targets.some((t) => t.target.id === selectedTargetId);
        if (!stillExists) {
          selectedTargetId = data.targets[0].target.id;
        }
        if (viewMode === 'list') {
          void prefetchRadarMeta();
        }
      } else {
        selectedTargetId = null;
        detail = null;
      }
    } catch (err) {
      if (seq !== hubLoadSeq) return;
      error = err instanceof Error ? err.message : 'Failed to load Target Hub';
    } finally {
      if (seq === hubLoadSeq) {
        loading = false;
      }
    }
  }

  $effect(() => {
    const _tick = refreshTick;
    void loadHub();
  });

  $effect(() => {
    const id = selectedTargetId;
    if (!id) {
      detail = null;
      loadingDetail = false;
      return;
    }
    let cancelled = false;
    loadingDetail = true;
    error = null;
    researchApi
      .getTarget(id)
      .then((d) => {
        if (!cancelled) detail = d;
      })
      .catch((err) => {
        if (!cancelled) {
          detail = null;
          error = err instanceof Error ? err.message : 'Failed to load target details';
        }
      })
      .finally(() => {
        if (!cancelled) loadingDetail = false;
      });
    return () => {
      cancelled = true;
    };
  });

  const filteredTargets = $derived.by(() => {
    const rows = hub?.targets ?? [];
    const q = searchFilter.trim().toLowerCase();
    return rows.filter((row) => {
      if (pathwayFilter && (row.target.pathway ?? '') !== pathwayFilter) return false;
      if (heldOnly && !row.linked_programs.some((p) => p.is_held)) return false;
      if (!q) return true;
      return (
        row.target.hgnc_symbol.toLowerCase().includes(q) ||
        row.target.name.toLowerCase().includes(q) ||
        (row.target.pathway ?? '').toLowerCase().includes(q) ||
        row.linked_programs.some(
          (p) =>
            p.ticker.toLowerCase().includes(q) || p.program_name.toLowerCase().includes(q),
        )
      );
    });
  });

  const validatedCount = $derived(
    (hub?.targets ?? []).filter(
      (r) =>
        r.biology_summary?.genetic_validation_tier === 'strong' ||
        r.biology_summary?.genetic_validation_tier === 'moderate',
    ).length,
  );

  const safetyFlaggedCount = $derived(
    (hub?.targets ?? []).filter((r) => (r.biology_summary?.safety_liability_count ?? 0) > 0)
      .length,
  );

  function fmtScore(raw?: string | null): string {
    if (!raw) return '—';
    const n = Number(raw);
    return Number.isFinite(n) ? `${Math.round(n * 100)}%` : '—';
  }

  function scorePct(raw?: string | null): number {
    if (!raw) return 0;
    const n = Number(raw);
    return Number.isFinite(n) ? Math.max(0, Math.min(100, Math.round(n * 100))) : 0;
  }

  async function runOpenTargetsSearch(e?: SubmitEvent) {
    e?.preventDefault();
    if (!otQuery.trim()) return;
    const seq = ++otSearchSeq;
    otSearching = true;
    otError = null;
    try {
      const hits = await researchApi.searchOpenTargets(otQuery.trim(), 10);
      if (seq !== otSearchSeq) return;
      otHits = hits;
    } catch (err) {
      if (seq !== otSearchSeq) return;
      otError = err instanceof Error ? err.message : 'Open Targets search failed';
      otHits = [];
    } finally {
      if (seq === otSearchSeq) {
        otSearching = false;
      }
    }
  }

  async function importOpenTargetsHit(hit: OpenTargetsSearchHit) {
    creating = true;
    otError = null;
    try {
      const created = await researchApi.createTarget({
        hgnc_symbol: hit.approved_symbol,
        name: hit.approved_name,
        ensembl_id: hit.ensembl_id,
        auto_sync: true,
      });
      await loadHub();
      radarReloadTick += 1;
      selectedTargetId = created.target.id;
      detail = created;
      addOpen = false;
      otHits = [];
      otQuery = '';
      onToast?.(`Tracked target ${created.target.hgnc_symbol}`);
    } catch (err) {
      otError = err instanceof Error ? err.message : 'Failed to create target';
    } finally {
      creating = false;
    }
  }

  async function handleManualCreate(e: SubmitEvent) {
    e.preventDefault();
    if (!manualSymbol.trim()) return;
    creating = true;
    otError = null;
    try {
      const created = await researchApi.createTarget({
        hgnc_symbol: manualSymbol.trim(),
        name: manualName.trim() || undefined,
        ensembl_id: manualEnsembl.trim() || null,
        pathway: manualPathway.trim() || null,
        biology_summary: manualSummary.trim(),
        auto_sync: true,
      });
      await loadHub();
      radarReloadTick += 1;
      selectedTargetId = created.target.id;
      detail = created;
      manualSymbol = '';
      manualName = '';
      manualEnsembl = '';
      manualPathway = '';
      manualSummary = '';
      addOpen = false;
      onToast?.(`Added target ${created.target.hgnc_symbol}`);
    } catch (err) {
      otError = err instanceof Error ? err.message : 'Failed to create target';
    } finally {
      creating = false;
    }
  }

  async function handleSyncTarget(targetId: string) {
    syncingTargetId = targetId;
    error = null;
    try {
      const updated = await researchApi.syncTarget(targetId);
      if (selectedTargetId === targetId) {
        detail = updated;
      }
      await loadHub();
      radarReloadTick += 1;
      onToast?.(`Synced ${updated.target.hgnc_symbol} from Open Targets`);
    } catch (err) {
      error = err instanceof Error ? err.message : 'Open Targets sync failed';
    } finally {
      if (syncingTargetId === targetId) {
        syncingTargetId = null;
      }
    }
  }

  async function handleDeleteTarget(row: TargetHubRow | TargetDetailResponse) {
    const id = row.target.id;
    const sym = row.target.hgnc_symbol;
    if (
      !confirm(
        `Delete target "${sym}"? This will unlink all drug programs attached to ${sym} and remove target-only literature.`,
      )
    ) {
      return;
    }
    deletingTargetId = id;
    try {
      await researchApi.deleteTarget(id);
      if (selectedTargetId === id) {
        selectedTargetId = null;
        detail = null;
      }
      await loadHub();
      radarReloadTick += 1;
      onToast?.(`Removed target ${sym}`);
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to delete target';
    } finally {
      if (deletingTargetId === id) {
        deletingTargetId = null;
      }
    }
  }

  function handleLiteratureUpdated(targetId: string, nextPapers: LiteraturePaper[]) {
    if (detail && detail.target.id === targetId) {
      detail = { ...detail, literature: nextPapers };
    }
    if (hub) {
      const prevRow = hub.targets.find((r) => r.target.id === targetId);
      const delta = prevRow ? nextPapers.length - prevRow.literature_count : 0;
      hub = {
        ...hub,
        total_papers: Math.max(0, hub.total_papers + delta),
        targets: hub.targets.map((r) =>
          r.target.id === targetId ? { ...r, literature_count: nextPapers.length } : r,
        ),
      };
    }
  }

  const maxExprMedian = $derived.by(() => {
    const exprs = detail?.target.open_targets_profile?.baseline_expressions ?? [];
    let m = 0;
    for (const e of exprs) {
      const v = Number(e.median ?? 0);
      if (Number.isFinite(v) && v > m) m = v;
    }
    return m || 1;
  });
</script>

<div class="tb-hub">
  <div class="tb-kpi-strip">
    <div class="tb-kpi-card">
      <span class="micro-label">Tracked Targets</span>
      <span class="tb-kpi-value mono">{hub?.targets.length ?? 0}</span>
    </div>
    <div class="tb-kpi-card">
      <span class="micro-label">Linked Programs</span>
      <span class="tb-kpi-value mono">{hub?.total_programs_linked ?? 0}</span>
    </div>
    <div class="tb-kpi-card">
      <span class="micro-label">Genetically Validated</span>
      <span class="tb-kpi-value mono up">{validatedCount}</span>
    </div>
    <div class="tb-kpi-card">
      <span class="micro-label">Safety Liabilities</span>
      <span class="tb-kpi-value mono" class:down={safetyFlaggedCount > 0}>
        {safetyFlaggedCount}
      </span>
    </div>
    <div class="tb-kpi-card">
      <span class="micro-label">Saved Papers</span>
      <span class="tb-kpi-value mono">{hub?.total_papers ?? 0}</span>
    </div>
  </div>

  <div class="tb-toolbar">
    <div class="tb-toolbar-left">
      <div class="mode-seg compact" role="tablist" aria-label="Target hub view mode">
        <button
          type="button"
          role="tab"
          aria-selected={viewMode === 'list'}
          class="mode-seg-btn"
          class:active={viewMode === 'list'}
          onclick={() => (viewMode = 'list')}
        >
          List
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={viewMode === 'radar'}
          class="mode-seg-btn"
          class:active={viewMode === 'radar'}
          onclick={() => (viewMode = 'radar')}
        >
          Radar
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={viewMode === 'matrix'}
          class="mode-seg-btn"
          class:active={viewMode === 'matrix'}
          onclick={() => (viewMode = 'matrix')}
        >
          Head-to-Head
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={viewMode === 'shockwave'}
          class="mode-seg-btn"
          class:active={viewMode === 'shockwave'}
          onclick={() => (viewMode = 'shockwave')}
        >
          Shockwave
        </button>
      </div>

      {#if viewMode === 'list'}
        <input
          class="input"
          style="max-width:260px"
          placeholder="Filter HGNC symbol, pathway, ticker..."
          bind:value={searchFilter}
        />
        {#if (hub?.pathways.length ?? 0) > 0}
          <select class="input" style="max-width:220px" bind:value={pathwayFilter} aria-label="Filter by pathway">
            <option value="">All Pathways</option>
            {#each hub?.pathways ?? [] as pw}
              <option value={pw}>{pw}</option>
            {/each}
          </select>
        {/if}
        <label style="display:inline-flex;align-items:center;gap:6px;font-size:12px">
          <input type="checkbox" bind:checked={heldOnly} />
          <span>Held programs only</span>
        </label>
      {/if}
    </div>

    <button
      type="button"
      class="btn btn-primary"
      onclick={() => (addOpen = !addOpen)}
    >
      {addOpen ? 'Cancel' : '+ Add Biological Target'}
    </button>
  </div>

  {#if error}
    <div class="form-error" style="margin-bottom:10px">{error}</div>
  {/if}

  {#if addOpen}
    <section class="res-card" style="margin-bottom:14px">
      <div class="res-card-head">
        <span class="micro-label">Add Biological Target (Open Targets Lookup or Manual)</span>
      </div>
      <form class="target-link-form" onsubmit={runOpenTargetsSearch}>
        <input
          class="input"
          style="flex:1;min-width:200px"
          placeholder="Search Open Targets by gene symbol or name (e.g. KRAS, GLP1R, EGFR, HER2)"
          bind:value={otQuery}
        />
        <button type="submit" class="btn sm btn-primary" disabled={otSearching || !otQuery.trim()}>
          {otSearching ? 'Searching…' : 'Search Open Targets'}
        </button>
      </form>

      {#if otError}
        <div class="form-error" style="margin-top:6px">{otError}</div>
      {/if}

      {#if otHits.length > 0}
        <div class="ot-search-results">
          {#each otHits as hit (hit.ensembl_id)}
            <div class="ot-hit-row">
              <div>
                <strong class="mono">{hit.approved_symbol}</strong>
                <span class="muted"> · {hit.approved_name}</span>
                <span class="dim mono" style="margin-left:6px">{hit.ensembl_id}</span>
              </div>
              <button
                type="button"
                class="btn sm btn-primary"
                disabled={creating}
                onclick={() => importOpenTargetsHit(hit)}
              >
                {creating ? 'Importing…' : 'Import & Sync'}
              </button>
            </div>
          {/each}
        </div>
      {/if}

      <form class="override-drawer" style="margin-top:10px" onsubmit={handleManualCreate}>
        <div class="form-grid-4">
          <label class="res-field">
            <span class="micro-label">HGNC Symbol *</span>
            <input class="input mono" placeholder="e.g. KRAS" bind:value={manualSymbol} required />
          </label>
          <label class="res-field">
            <span class="micro-label">Target Name</span>
            <input class="input" placeholder="e.g. KRAS proto-oncogene" bind:value={manualName} />
          </label>
          <label class="res-field">
            <span class="micro-label">Ensembl ID (Optional)</span>
            <input class="input mono" placeholder="ENSG00000133703" bind:value={manualEnsembl} />
          </label>
          <label class="res-field">
            <span class="micro-label">Pathway (Optional)</span>
            <input class="input" placeholder="e.g. MAPK / Signal Transduction" bind:value={manualPathway} />
          </label>
        </div>
        <div style="display:flex;align-items:center;gap:8px;margin-top:6px">
          <input
            class="input"
            style="flex:1"
            placeholder="Biology / mechanism notes (optional)"
            bind:value={manualSummary}
          />
          <button type="submit" class="btn sm btn-primary" disabled={creating || !manualSymbol.trim()}>
            {creating ? 'Creating…' : 'Create Target'}
          </button>
        </div>
      </form>
    </section>
  {/if}

  {#if viewMode === 'matrix'}
    <CompetitiveMatrixPanel
      defaultTargetOrIndication={detail?.target.hgnc_symbol ?? ''}
      {onToast}
    />
  {:else if viewMode === 'shockwave'}
    <ShockwaveScannerPanel
      defaultTarget={detail?.target.hgnc_symbol ?? ''}
      {onToast}
    />
  {:else if loading && !hub}
    <div class="muted">Loading Target &amp; Pathway Hub…</div>
  {:else if (hub?.targets.length ?? 0) === 0}
    <section class="res-card">
      <div class="dim" style="padding:18px 8px;text-align:center">
        No biological targets tracked yet. Add a target above (e.g. <strong>KRAS</strong>, <strong>GLP1R</strong>, <strong>EGFR</strong>) or link targets directly on any Drug Program in a ticker's Pipeline view to unlock Open Targets biology profiles and Class Read-Through alerts.
      </div>
    </section>
  {:else if viewMode === 'list' && filteredTargets.length === 0}
    <section class="res-card">
      <div class="dim" style="padding:18px 8px;text-align:center;display:flex;flex-direction:column;align-items:center;gap:8px">
        <span>No targets match your current search or filter criteria.</span>
        <button
          type="button"
          class="btn sm"
          onclick={() => {
            searchFilter = '';
            pathwayFilter = '';
            heldOnly = false;
          }}
        >
          Clear Filters
        </button>
      </div>
    </section>
  {:else}
    <div class={viewMode === 'radar' ? 'fr-radar-split' : 'tb-split'}>
      {#if viewMode === 'radar'}
        <MoaRadarView
          {selectedTargetId}
          reloadTick={radarReloadTick + refreshTick}
          onSelectTarget={(id) => (selectedTargetId = id)}
          onRadarLoaded={handleRadarPointsLoaded}
          {onToast}
        />
      {:else}
        <div class="tb-list" role="listbox" aria-label="Tracked biological targets">
          {#each filteredTargets as row (row.target.id)}
            {@const tier = row.biology_summary?.genetic_validation_tier ?? 'none'}
            {@const safetyCount = row.biology_summary?.safety_liability_count ?? 0}
            <button
              type="button"
              role="option"
              aria-selected={selectedTargetId === row.target.id}
              class="tb-target-row"
              class:selected={selectedTargetId === row.target.id}
              onclick={() => (selectedTargetId = row.target.id)}
            >
              <div class="tb-target-row-head">
                <span class="tb-symbol mono">{row.target.hgnc_symbol}</span>
                <span
                  class="tb-score-text mono {tier}"
                  title={row.target.synced_at ? `Human genetics: ${tier}` : 'Not synced with Open Targets'}
                >
                  {#if row.biology_summary?.genetic_validation_score}
                    {fmtScore(row.biology_summary.genetic_validation_score)}
                  {:else if row.target.synced_at}
                    {tier}
                  {:else}
                    —
                  {/if}
                </span>
              </div>
              <div class="tb-name">{row.target.name}</div>
              <div class="tb-meta-row">
                {#if row.target.pathway}
                  <span class="tb-pathway-text">{row.target.pathway}</span>
                  <span class="tb-meta-sep">·</span>
                {/if}
                <span class="mono">{row.linked_programs.length} prog{row.linked_programs.length === 1 ? '' : 's'}</span>
                {#if row.literature_count > 0}
                  <span class="tb-meta-sep">·</span>
                  <span class="mono">{row.literature_count} paper{row.literature_count === 1 ? '' : 's'}</span>
                {/if}
              </div>
              {#if safetyCount > 0}
                <div class="tb-alert-row">
                  <span class="tb-alert-flag">
                    <span class="tb-alert-dot"></span>{safetyCount} safety {safetyCount === 1 ? 'liability' : 'liabilities'}
                  </span>
                </div>
              {/if}
            </button>
          {/each}
        </div>
      {/if}

      <div class="tb-detail-card">
        {#if loadingDetail && (!detail || detail.target.id !== selectedTargetId)}
          <div class="muted">Loading target biology profile…</div>
        {:else if detail && detail.target.id === selectedTargetId}
          {@const t = detail.target}
          {@const prof = t.open_targets_profile}
          {@const sum = detail.biology_summary}
          {@const radarPt = radarPointsById[t.id] ?? null}
          {@const loeuf = radarPt?.gnomad_loeuf ?? prof?.genetic_constraint?.loeuf ?? null}
          {@const subcell = (radarPt?.subcellular_locations?.length ? radarPt.subcellular_locations : prof?.subcellular_locations) ?? []}
          {@const profDepmapMin = (() => {
            const deps = prof?.depmap_essentiality ?? [];
            if (deps.length === 0) return null;
            let best: number | null = null;
            for (const d of deps) {
              const v = Number(d.gene_effect);
              if (Number.isFinite(v) && (best === null || v < best)) best = v;
            }
            return best !== null ? String(best) : null;
          })()}
          {@const depmap = radarPt?.depmap_min_effect ?? profDepmapMin}

          <header class="tb-detail-head">
            <div style="flex:1;min-width:0">
              <div style="display:flex;align-items:baseline;gap:10px;flex-wrap:wrap">
                <h2 class="tb-detail-title">{t.hgnc_symbol}</h2>
                <span style="font-size:13.5px;color:var(--fg-secondary)">{t.name}</span>
              </div>
              <div class="tb-meta-row" style="margin-top:4px">
                {#if t.pathway}
                  <span>{t.pathway}</span>
                {/if}
                {#if sum}
                  {#if t.pathway}<span class="tb-meta-sep">·</span>{/if}
                  <span>
                    Human genetics
                    <strong class="tb-score-text mono {sum.genetic_validation_tier}" style="margin-left:3px">
                      {#if sum.genetic_validation_score}{fmtScore(sum.genetic_validation_score)}{:else}{sum.genetic_validation_tier}{/if}
                    </strong>
                    {#if sum.genetic_validation_score}
                      <span class="dim"> ({sum.genetic_validation_tier})</span>
                    {/if}
                  </span>
                {/if}
                {#if sum && sum.flags.length > 0}
                  <span class="tb-meta-sep">·</span>
                  <span class="tb-inline-flags">{sum.flags.join(' · ')}</span>
                {/if}
              </div>
              <div class="tb-meta-row" style="margin-top:6px">
                {#if t.ensembl_id}
                  <a
                    href="https://platform.opentargets.org/target/{encodeURIComponent(t.ensembl_id)}"
                    target="_blank"
                    rel="noopener noreferrer"
                    class="insp-link mono"
                  >
                    {t.ensembl_id} ↗
                  </a>
                {/if}
                {#if t.uniprot_id}
                  <a
                    href="https://www.uniprot.org/uniprotkb/{encodeURIComponent(t.uniprot_id)}"
                    target="_blank"
                    rel="noopener noreferrer"
                    class="insp-link mono"
                  >
                    UniProt:{t.uniprot_id} ↗
                  </a>
                {/if}
                {#if t.biotype}
                  <span class="mono">{t.biotype}</span>
                {/if}
                {#if t.synced_at}
                  <span>Synced {new Date(t.synced_at).toLocaleDateString()}</span>
                {/if}
              </div>
              <div class="fr-detail-controls-row">
                <label class="fr-inline-control">
                  <span>Directionality</span>
                  <select
                    class="input fr-inline-select"
                    aria-label="Genetic directionality"
                    value={t.directionality_verified ?? radarPt?.directionality_verified ?? 'unverified'}
                    disabled={savingDirectionalityId === t.id}
                    onchange={(e) =>
                      handleDirectionalityChange(t.id, (e.currentTarget as HTMLSelectElement).value)}
                  >
                    {#each DIRECTIONALITY_OPTIONS as opt (opt)}
                      <option value={opt}>{GENETIC_DIRECTIONALITY_LABELS[opt]}</option>
                    {/each}
                  </select>
                </label>

                {#if loeuf || subcell.length > 0 || depmap}
                  <div class="fr-meta-quiet">
                    {#if loeuf}
                      <span>
                        LOEUF <strong class="fr-num">{Number(loeuf).toFixed(2)}</strong>{#if radarPt?.haploinsufficiency_flag}<span style="color:var(--warn)"> (HI)</span>{/if}
                      </span>
                    {/if}
                    {#if subcell.length > 0}
                      <span>
                        Subcellular: <strong>{subcell.slice(0, 3).join(', ')}</strong>
                      </span>
                    {/if}
                    {#if depmap}
                      <span>
                        DepMap <strong class="fr-num">{Number(depmap).toFixed(2)}</strong>
                      </span>
                    {/if}
                  </div>
                {/if}
              </div>
              {#if radarPt?.directionality_warning}
                <div class="fr-dir-warn-inline">{radarPt.directionality_warning}</div>
              {/if}
              {#if t.biology_summary}
                <p style="margin:8px 0 0;font-size:12.5px;color:var(--fg-secondary);line-height:1.45">
                  {t.biology_summary}
                </p>
              {/if}
            </div>

            <div style="display:flex;align-items:center;gap:6px;flex-shrink:0">
              <button
                type="button"
                class="btn sm tb-sync-btn"
                disabled={syncingTargetId === t.id}
                onclick={() => handleSyncTarget(t.id)}
              >
                {syncingTargetId === t.id ? 'Syncing…' : 'Sync'}
              </button>
              <button
                type="button"
                class="btn sm btn-ghost"
                disabled={deletingTargetId === t.id}
                onclick={() => handleDeleteTarget(detail!)}
              >
                Delete
              </button>
            </div>
          </header>

          <!-- Cross-Company Competitive Programs sharing this target -->
          <div>
            <div class="micro-label" style="margin-bottom:6px">
              Tracked Programs Targeting {t.hgnc_symbol} ({detail.linked_programs.length})
            </div>
            {#if detail.linked_programs.length === 0}
              <div class="dim" style="font-size:12px">
                No drug programs linked to {t.hgnc_symbol} yet. Link programs inside any ticker's Pipeline &amp; Trials tab to track cross-company competition and enable Class Read-Through alerts.
              </div>
            {:else}
              <div class="table-wrap">
                <table class="data-table">
                  <thead>
                    <tr>
                      <th>Ticker</th>
                      <th>Program</th>
                      <th>Action</th>
                      <th>Indication</th>
                      <th>Stage</th>
                      <th>Rigor</th>
                      <th>Trials</th>
                    </tr>
                  </thead>
                  <tbody>
                    {#each detail.linked_programs as p (p.program_id)}
                      <tr>
                        <td>
                          <button
                            type="button"
                            class="insp-link mono"
                            style="background:none;border:0;padding:0;cursor:pointer;font-weight:600"
                            onclick={() =>
                              onOpenAssetById?.(p.asset_id, {
                                viewMode: 'research',
                                researchSubTab: 'pipeline',
                              })}
                          >
                            {p.ticker}
                          </button>
                          {#if p.is_held}
                            <span class="tb-row-tag">· Held</span>
                          {:else if p.is_watchlisted}
                            <span class="tb-row-tag">· Watch</span>
                          {/if}
                        </td>
                        <td>
                          <strong>{p.program_name}</strong>
                          {#if p.is_lead}<span class="tb-row-tag">Lead</span>{/if}
                        </td>
                        <td class="muted">{TARGET_ACTION_LABELS[p.action_type]}</td>
                        <td>{p.indication || '—'}</td>
                        <td>
                          <span class="tb-stage-text {p.stage}">{formatStage(p.stage)}</span>
                        </td>
                        <td class="mono">
                          {#if p.lead_trial_rigor_grade}
                            <span class="tb-rigor-text grade-{p.lead_trial_rigor_grade.toLowerCase()}">
                              {p.lead_trial_rigor_grade}
                            </span>
                          {:else}
                            <span class="dim">—</span>
                          {/if}
                        </td>
                        <td class="mono">
                          {p.active_trial_count} active
                          {#if p.halted_trial_count > 0}
                            <span class="tb-alert-flag" style="margin-left:6px">
                              <span class="tb-alert-dot"></span>{p.halted_trial_count} halted
                            </span>
                          {/if}
                        </td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
          </div>

          <!-- Deep Biology & Literature Subtabs -->
          <div class="tb-subtabs" role="tablist" aria-label="Target biology sections">
            <button
              type="button"
              role="tab"
              aria-selected={detailTab === 'genetics'}
              class="tb-subtab"
              class:active={detailTab === 'genetics'}
              onclick={() => (detailTab = 'genetics')}
            >
              Genetic Validation ({prof?.associated_diseases.length ?? 0})
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={detailTab === 'tractability'}
              class="tb-subtab"
              class:active={detailTab === 'tractability'}
              onclick={() => (detailTab = 'tractability')}
            >
              Tractability, Expression &amp; Safety ({prof?.safety_liabilities.length ?? 0})
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={detailTab === 'literature'}
              class="tb-subtab"
              class:active={detailTab === 'literature'}
              onclick={() => (detailTab = 'literature')}
            >
              Literature &amp; Rigor ({detail.literature.length})
            </button>
          </div>

          {#if detailTab === 'genetics'}
            {#if !prof}
              <div class="dim" style="font-size:12.5px">
                Not yet synced with Open Targets. Click <strong>Sync Open Targets</strong> above to fetch human genetic validation scores, disease associations, druggability tractability, tissue expression, and safety liabilities.
              </div>
            {:else if prof.associated_diseases.length === 0}
              <div class="dim" style="font-size:12.5px">No associated diseases returned by Open Targets.</div>
            {:else}
              <div class="table-wrap">
                <table class="data-table">
                  <thead>
                    <tr>
                      <th>Disease</th>
                      <th>Overall</th>
                      <th>Human Genetics</th>
                      <th>Somatic</th>
                      <th>Known Drugs</th>
                      <th>Animal Model</th>
                    </tr>
                  </thead>
                  <tbody>
                    {#each prof.associated_diseases as d (d.disease_id)}
                      <tr>
                        <td>
                          <div>{d.disease_name}</div>
                          <div class="dim mono" style="font-size:10.5px">{d.disease_id}</div>
                        </td>
                        <td class="mono">
                          <div class="tb-score-bar-wrap">
                            <div class="tb-score-bar-track">
                              <div
                                class="tb-score-bar-fill"
                                class:strong={scorePct(d.overall_score) >= 50}
                                style="width:{scorePct(d.overall_score)}%"
                              ></div>
                            </div>
                            <span>{fmtScore(d.overall_score)}</span>
                          </div>
                        </td>
                        <td class="mono">{fmtScore(d.genetic_association)}</td>
                        <td class="mono">{fmtScore(d.somatic_mutation)}</td>
                        <td class="mono">{fmtScore(d.known_drug)}</td>
                        <td class="mono">{fmtScore(d.animal_model)}</td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
          {:else if detailTab === 'tractability'}
            {#if !prof}
              <div class="dim" style="font-size:12.5px">
                Click <strong>Sync Open Targets</strong> to populate tractability, baseline tissue expression, and target safety liabilities.
              </div>
            {:else}
              {#if sum && sum.tractability_summary.length > 0}
                <div>
                  <div class="micro-label" style="margin-bottom:6px">Modality Tractability</div>
                  <div class="tb-tract-grid">
                    {#each sum.tractability_summary as tr (tr.modality)}
                      <div class="tb-tract-card" class:tractable={tr.is_tractable}>
                        <div style="display:flex;justify-content:space-between;align-items:center">
                          <strong>{tr.modality_label}</strong>
                          <span class="tb-tier-pill {tr.is_tractable ? 'strong' : 'none'}">
                            {tr.is_tractable ? 'Tractable' : 'Limited'}
                          </span>
                        </div>
                        {#if tr.highest_evidence}
                          <div style="font-size:12px;color:var(--up)">{tr.highest_evidence}</div>
                        {/if}
                        {#if tr.positive_buckets.length > 0}
                          <div class="tb-meta-row">
                            {#each tr.positive_buckets as b}
                              <span class="trial-meta-chip">{b}</span>
                            {/each}
                          </div>
                        {/if}
                      </div>
                    {/each}
                  </div>
                </div>
              {/if}

              {#if prof.baseline_expressions.length > 0}
                <div>
                  <div class="micro-label" style="margin-bottom:6px">
                    Baseline Tissue Expression (Top {prof.baseline_expressions.length} · {prof.baseline_expressions[0].datasource.toUpperCase()} {prof.baseline_expressions[0].unit})
                  </div>
                  <div class="tb-expr-list">
                    {#each prof.baseline_expressions as expr (expr.tissue_name)}
                      {@const val = Number(expr.median ?? 0)}
                      {@const pct = Math.max(2, Math.min(100, Math.round((val / maxExprMedian) * 100)))}
                      <div class="tb-expr-row">
                        <span style="text-transform:capitalize">{expr.tissue_name}</span>
                        <div class="tb-expr-bar-track">
                          <div class="tb-expr-bar-fill" style="width:{pct}%"></div>
                        </div>
                        <span class="mono" style="text-align:right">
                          {expr.median ? Number(expr.median).toFixed(1) : '—'} {expr.unit}
                        </span>
                      </div>
                    {/each}
                  </div>
                </div>
              {/if}

              <div>
                <div class="micro-label" style="margin-bottom:6px">
                  Target Safety Liabilities ({prof.safety_liabilities.length})
                  {#if sum && sum.critical_organ_risks.length > 0}
                    <span class="down" style="margin-left:8px">
                      Vital organs: {sum.critical_organ_risks.join(', ')}
                    </span>
                  {/if}
                </div>
                {#if prof.safety_liabilities.length === 0}
                  <div class="dim" style="font-size:12px">No known safety liabilities reported in Open Targets.</div>
                {:else}
                  <div class="tb-safety-list">
                    {#each prof.safety_liabilities as liab}
                      <div class="tb-safety-item">
                        <div style="display:flex;justify-content:space-between;gap:8px;flex-wrap:wrap">
                          <strong>{liab.event}</strong>
                          {#if liab.datasource}
                            <span class="dim">{liab.datasource}</span>
                          {/if}
                        </div>
                        <div class="tb-meta-row" style="margin-top:4px">
                          {#each liab.effects as ef}
                            {#if ef.direction || ef.dosing}
                              <span class="trial-meta-chip stopped">
                                {ef.direction ?? 'Effect'}{ef.dosing ? ` (${ef.dosing})` : ''}
                              </span>
                            {/if}
                          {/each}
                          {#each liab.tissues as tis}
                            <span class="trial-meta-chip">{tis}</span>
                          {/each}
                          {#if liab.literature && isNumericPmid(liab.literature)}
                            <a
                              href="https://pubmed.ncbi.nlm.nih.gov/{encodeURIComponent(liab.literature.trim())}/"
                              target="_blank"
                              rel="noopener noreferrer"
                              class="insp-link mono"
                            >
                              PMID:{liab.literature.trim()} ↗
                            </a>
                          {:else if safeHttpUrl(liab.url)}
                            <a
                              href={safeHttpUrl(liab.url)!}
                              target="_blank"
                              rel="noopener noreferrer"
                              class="insp-link mono"
                            >
                              {liab.literature ? `${liab.literature} ↗` : 'Reference ↗'}
                            </a>
                          {:else if liab.literature}
                            <span class="trial-meta-chip mono">{liab.literature}</span>
                          {/if}
                        </div>
                      </div>
                    {/each}
                  </div>
                {/if}
              </div>
            {/if}
          {:else}
            <LiteraturePanel
              targetId={t.id}
              defaultQuery={`${t.hgnc_symbol} therapeutic`}
              initialPapers={detail.literature}
              onPapersChanged={(next) => handleLiteratureUpdated(t.id, next)}
              {onToast}
            />
          {/if}
        {/if}
      </div>
    </div>
  {/if}
</div>
