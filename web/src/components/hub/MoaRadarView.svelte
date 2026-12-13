<script lang="ts">
  import { forensicsApi } from '../../lib/forensicsApi';
  import {
    CROWDING_SOURCE_LABELS,
    MOA_ARCHETYPE_LABELS,
    type MoaArchetype,
    type TargetRadarPoint,
    type TargetRadarResponse,
  } from '../../lib/forensicsTypes';

  interface Props {
    selectedTargetId: string | null;
    reloadTick?: number;
    onSelectTarget: (targetId: string) => void;
    onRadarLoaded?: (points: TargetRadarPoint[]) => void;
    onToast?: (msg: string) => void;
  }

  let {
    selectedTargetId,
    reloadTick = 0,
    onSelectTarget,
    onRadarLoaded,
    onToast,
  }: Props = $props();

  type ArchetypeFilter = 'all' | MoaArchetype;
  type SortKey =
    | 'white_space_score'
    | 'causal_biology_score'
    | 'crowding_score'
    | 'modality_unlock_score'
    | 'industry_active_programs';

  const ARCHETYPE_ORDER: MoaArchetype[] = [
    'validated_white_space',
    'modality_unlock_inflection',
    'best_in_class_fast_follower',
    'crowded_me_too',
  ];

  let radar = $state<TargetRadarResponse | null>(null);
  let loading = $state(true);
  let refreshingCrowding = $state(false);
  let error = $state<string | null>(null);

  let archetypeFilter = $state<ArchetypeFilter>('all');
  let taInput = $state('');
  let appliedTa = $state('');
  let hoveredTargetId = $state<string | null>(null);
  let sortKey = $state<SortKey>('white_space_score');
  let sortAsc = $state(false);
  let loadSeq = 0;

  async function loadRadar(opts?: { ta?: string; refresh_crowding?: boolean }) {
    const seq = ++loadSeq;
    const isRefresh = Boolean(opts?.refresh_crowding);
    if (isRefresh) {
      refreshingCrowding = true;
    } else {
      loading = true;
    }
    error = null;
    try {
      const data = await forensicsApi.getTargetRadar({
        ta: opts?.ta ?? appliedTa,
        refresh_crowding: isRefresh,
      });
      if (seq !== loadSeq) return;
      radar = data;
      onRadarLoaded?.(data.points);
      if (isRefresh) {
        onToast?.(`Refreshed live CT.gov crowding for ${data.points.length} target(s)`);
      }
    } catch (err) {
      if (seq !== loadSeq) return;
      error = err instanceof Error ? err.message : 'Failed to load MoA Radar';
    } finally {
      if (seq === loadSeq) {
        loading = false;
        refreshingCrowding = false;
      }
    }
  }

  $effect(() => {
    const _tick = reloadTick;
    const ta = appliedTa;
    void loadRadar({ ta });
  });

  function applyTaFilter(e?: SubmitEvent) {
    e?.preventDefault();
    appliedTa = taInput.trim();
  }

  function num(val: string | number | null | undefined): number {
    if (val === null || val === undefined) return 0;
    const n = Number(val);
    return Number.isFinite(n) ? n : 0;
  }

  function fmt0(val: string | number | null | undefined): string {
    if (val === null || val === undefined || val === '') return '—';
    const n = Number(val);
    return Number.isFinite(n) ? Math.round(n).toString() : '—';
  }

  const allPoints = $derived(radar?.points ?? []);

  const archetypeCounts = $derived.by(() => {
    const counts: Record<MoaArchetype, number> = {
      validated_white_space: 0,
      modality_unlock_inflection: 0,
      best_in_class_fast_follower: 0,
      crowded_me_too: 0,
    };
    for (const pt of allPoints) {
      counts[pt.archetype] = (counts[pt.archetype] ?? 0) + 1;
    }
    return counts;
  });

  const filteredPoints = $derived.by(() => {
    const base =
      archetypeFilter === 'all'
        ? allPoints
        : allPoints.filter((p) => p.archetype === archetypeFilter);
    const dir = sortAsc ? 1 : -1;
    return [...base].sort((a, b) => {
      const av =
        sortKey === 'industry_active_programs'
          ? a.industry_active_programs
          : num(a[sortKey]);
      const bv =
        sortKey === 'industry_active_programs'
          ? b.industry_active_programs
          : num(b[sortKey]);
      if (av !== bv) return (av - bv) * dir;
      return a.hgnc_symbol.localeCompare(b.hgnc_symbol);
    });
  });

  function toggleSort(key: SortKey) {
    if (sortKey === key) {
      sortAsc = !sortAsc;
    } else {
      sortKey = key;
      sortAsc = false;
    }
  }

  // SVG plot geometry (540 x 236)
  const SVG_W = 540;
  const SVG_H = 236;
  const PAD_L = 36;
  const PAD_R = 16;
  const PAD_T = 14;
  const PAD_B = 26;
  const PLOT_W = SVG_W - PAD_L - PAD_R;
  const PLOT_H = SVG_H - PAD_T - PAD_B;

  function xPos(crowding: string): number {
    const clamped = Math.max(0, Math.min(100, num(crowding)));
    return PAD_L + (clamped / 100) * PLOT_W;
  }

  function yPos(biology: string): number {
    const clamped = Math.max(0, Math.min(100, num(biology)));
    return PAD_T + PLOT_H - (clamped / 100) * PLOT_H;
  }

  function dotRadius(trackedPrograms: number): number {
    const r = 4.5 + Math.sqrt(Math.max(0, trackedPrograms)) * 2.1;
    return Math.max(4.5, Math.min(10, r));
  }

  const focusedPoint = $derived.by(() => {
    const id = hoveredTargetId ?? selectedTargetId;
    if (!id) return null;
    return allPoints.find((p) => p.target_id === id) ?? null;
  });
</script>

<div class="fr-radar-pane">
  <div class="fr-radar-controls">
    <div class="chip-bar" role="group" aria-label="Filter by MoA archetype">
      <button
        type="button"
        class="chip-btn"
        class:active={archetypeFilter === 'all'}
        onclick={() => (archetypeFilter = 'all')}
      >
        All <span class="fr-num">{allPoints.length}</span>
      </button>
      {#each ARCHETYPE_ORDER as arch (arch)}
        <button
          type="button"
          class="chip-btn"
          class:active={archetypeFilter === arch}
          onclick={() => (archetypeFilter = arch)}
        >
          {MOA_ARCHETYPE_LABELS[arch]}
          <span class="fr-num">{archetypeCounts[arch]}</span>
        </button>
      {/each}
    </div>

    <div class="fr-radar-controls-right">
      <form onsubmit={applyTaFilter} style="display:inline-flex;align-items:center;gap:4px">
        <input
          class="input fr-ta-input"
          type="text"
          placeholder="TA filter…"
          aria-label="Therapeutic area filter"
          bind:value={taInput}
          onblur={() => {
            if (taInput.trim() !== appliedTa) appliedTa = taInput.trim();
          }}
        />
        {#if appliedTa}
          <button
            type="button"
            class="btn sm btn-ghost"
            title="Clear TA filter"
            onclick={() => {
              taInput = '';
              appliedTa = '';
            }}
          >
            ×
          </button>
        {/if}
      </form>
      <button
        type="button"
        class="btn sm btn-ghost"
        disabled={refreshingCrowding || loading}
        onclick={() => loadRadar({ ta: appliedTa, refresh_crowding: true })}
      >
        {refreshingCrowding ? 'Refreshing…' : 'Refresh live crowding'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="fr-flag-line critical">
      <span class="fr-flag-title">Radar error</span>
      <span class="fr-flag-detail">{error}</span>
    </div>
  {/if}

  {#if loading && !radar}
    <div class="muted" style="font-size:12px;padding:12px 2px">Computing MoA white-space radar…</div>
  {:else if allPoints.length === 0}
    <div class="dim" style="font-size:12px;padding:14px 2px">
      No targets available for the radar{appliedTa ? ` matching "${appliedTa}"` : ''}.
    </div>
  {:else}
    <div class="fr-radar-plot-wrap">
      <svg
        class="fr-radar-svg"
        viewBox={`0 0 ${SVG_W} ${SVG_H}`}
        role="img"
        aria-label="Causal Biology versus Industry Crowding quadrant plot"
      >
        <!-- Frame -->
        <rect class="fr-radar-frame" x={PAD_L} y={PAD_T} width={PLOT_W} height={PLOT_H} />

        <!-- Midpoint quadrant hairlines (50 / 50) -->
        <line
          class="fr-radar-grid-line"
          x1={PAD_L + PLOT_W / 2}
          y1={PAD_T}
          x2={PAD_L + PLOT_W / 2}
          y2={PAD_T + PLOT_H}
        />
        <line
          class="fr-radar-grid-line"
          x1={PAD_L}
          y1={PAD_T + PLOT_H / 2}
          x2={PAD_L + PLOT_W}
          y2={PAD_T + PLOT_H / 2}
        />

        <!-- Quadrant corner labels -->
        <text class="fr-radar-quad-label" x={PAD_L + 6} y={PAD_T + 13}>White Space</text>
        <text class="fr-radar-quad-label" x={PAD_L + PLOT_W - 6} y={PAD_T + 13} text-anchor="end">
          Crowded Validated
        </text>
        <text class="fr-radar-quad-label" x={PAD_L + 6} y={PAD_T + PLOT_H - 6}>Emerging</text>
        <text
          class="fr-radar-quad-label"
          x={PAD_L + PLOT_W - 6}
          y={PAD_T + PLOT_H - 6}
          text-anchor="end"
        >
          Crowded Unvalidated
        </text>

        <!-- Axis ticks -->
        <text class="fr-radar-tick" x={PAD_L - 5} y={PAD_T + 4} text-anchor="end">100</text>
        <text class="fr-radar-tick" x={PAD_L - 5} y={PAD_T + PLOT_H / 2 + 3} text-anchor="end">50</text>
        <text class="fr-radar-tick" x={PAD_L - 5} y={PAD_T + PLOT_H + 3} text-anchor="end">0</text>

        <text class="fr-radar-tick" x={PAD_L} y={PAD_T + PLOT_H + 12} text-anchor="start">0</text>
        <text class="fr-radar-tick" x={PAD_L + PLOT_W / 2} y={PAD_T + PLOT_H + 12} text-anchor="middle">
          50
        </text>
        <text class="fr-radar-tick" x={PAD_L + PLOT_W} y={PAD_T + PLOT_H + 12} text-anchor="end">
          100
        </text>

        <!-- Axis titles -->
        <text class="fr-radar-axis-label" x={PAD_L + PLOT_W / 2} y={SVG_H - 3} text-anchor="middle">
          Industry Crowding (0–100)
        </text>
        <text
          class="fr-radar-axis-label"
          x={11}
          y={PAD_T + PLOT_H / 2}
          text-anchor="middle"
          transform={`rotate(-90 11 ${PAD_T + PLOT_H / 2})`}
        >
          Causal Biology
        </text>

        <!-- Target dots -->
        {#each filteredPoints as pt (pt.target_id)}
          {@const cx = xPos(pt.crowding_score)}
          {@const cy = yPos(pt.causal_biology_score)}
          {@const r = dotRadius(pt.tracked_program_count)}
          {@const isSelected = selectedTargetId === pt.target_id}
          {@const isHovered = hoveredTargetId === pt.target_id}
          {@const flipLabel = num(pt.crowding_score) > 78}
          <g
            class="fr-radar-dot"
            class:active={isSelected || isHovered}
            class:dimmed={hoveredTargetId !== null && !isHovered && !isSelected}
            role="button"
            tabindex="0"
            aria-label={`${pt.hgnc_symbol}: Biology ${fmt0(pt.causal_biology_score)}, Crowding ${fmt0(pt.crowding_score)}, ${MOA_ARCHETYPE_LABELS[pt.archetype]}`}
            onclick={() => onSelectTarget(pt.target_id)}
            onkeydown={(e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                onSelectTarget(pt.target_id);
              }
            }}
            onmouseenter={() => (hoveredTargetId = pt.target_id)}
            onmouseleave={() => {
              if (hoveredTargetId === pt.target_id) hoveredTargetId = null;
            }}
          >
            <title>
              {pt.hgnc_symbol} · {MOA_ARCHETYPE_LABELS[pt.archetype]}
Biology: {fmt0(pt.causal_biology_score)} | Crowding: {fmt0(pt.crowding_score)} | White Space: {fmt0(pt.white_space_score)} | Unlock: {fmt0(pt.modality_unlock_score)}
Industry active: {pt.industry_active_programs} ({CROWDING_SOURCE_LABELS[pt.crowding_source]}) · Tracked: {pt.tracked_program_count}{pt.directionality_warning ? `\nWarning: ${pt.directionality_warning}` : ''}{pt.rationale.length > 0 ? `\n${pt.rationale.join(' · ')}` : ''}
            </title>
            {#if pt.directionality_warning}
              <circle class="fr-radar-dot-warn" {cx} {cy} r={r + 3.5} />
            {/if}
            {#if isSelected}
              <circle class="fr-radar-dot-ring" {cx} {cy} r={r + 2.5} />
            {/if}
            <circle class="fr-radar-dot-circle arch-{pt.archetype}" {cx} {cy} {r} />
            <text
              class="fr-radar-dot-label"
              x={flipLabel ? cx - r - 4 : cx + r + 4}
              y={cy + 3}
              text-anchor={flipLabel ? 'end' : 'start'}
            >
              {pt.hgnc_symbol}
            </text>
          </g>
        {/each}
      </svg>

      <div class="fr-radar-legend-bar">
        <div class="fr-radar-legend-items">
          {#each ARCHETYPE_ORDER as arch (arch)}
            <span class="fr-radar-legend-item">
              <span class="fr-arch-dot {arch}"></span>
              <span>{MOA_ARCHETYPE_LABELS[arch]}</span>
            </span>
          {/each}
        </div>
        {#if focusedPoint}
          <span class="fr-radar-focus-note">
            <strong class="fr-num">{focusedPoint.hgnc_symbol}</strong>
            · {CROWDING_SOURCE_LABELS[focusedPoint.crowding_source]}
            {#if focusedPoint.rationale.length > 0}
              · {focusedPoint.rationale[0]}
            {/if}
          </span>
        {/if}
      </div>
    </div>

    <div class="fr-radar-table-wrap">
      <table class="fr-radar-table">
        <thead>
          <tr>
            <th>Target</th>
            <th>Archetype</th>
            <th class="num">
              <button
                type="button"
                class="fr-sort-btn"
                class:active={sortKey === 'causal_biology_score'}
                onclick={() => toggleSort('causal_biology_score')}
              >
                Bio{sortKey === 'causal_biology_score' ? (sortAsc ? ' ↑' : ' ↓') : ''}
              </button>
            </th>
            <th class="num">
              <button
                type="button"
                class="fr-sort-btn"
                class:active={sortKey === 'crowding_score'}
                onclick={() => toggleSort('crowding_score')}
              >
                Crowd{sortKey === 'crowding_score' ? (sortAsc ? ' ↑' : ' ↓') : ''}
              </button>
            </th>
            <th class="num">
              <button
                type="button"
                class="fr-sort-btn"
                class:active={sortKey === 'white_space_score'}
                onclick={() => toggleSort('white_space_score')}
              >
                White Sp.{sortKey === 'white_space_score' ? (sortAsc ? ' ↑' : ' ↓') : ''}
              </button>
            </th>
            <th class="num">
              <button
                type="button"
                class="fr-sort-btn"
                class:active={sortKey === 'modality_unlock_score'}
                onclick={() => toggleSort('modality_unlock_score')}
              >
                Unlock{sortKey === 'modality_unlock_score' ? (sortAsc ? ' ↑' : ' ↓') : ''}
              </button>
            </th>
            <th class="num">
              <button
                type="button"
                class="fr-sort-btn"
                class:active={sortKey === 'industry_active_programs'}
                onclick={() => toggleSort('industry_active_programs')}
              >
                Progs{sortKey === 'industry_active_programs' ? (sortAsc ? ' ↑' : ' ↓') : ''}
              </button>
            </th>
          </tr>
        </thead>
        <tbody>
          {#if filteredPoints.length === 0}
            <tr>
              <td colspan="7" class="dim" style="text-align:center;padding:12px">
                No targets match this archetype filter.
              </td>
            </tr>
          {:else}
            {#each filteredPoints as pt (pt.target_id)}
              <tr
                class:selected={selectedTargetId === pt.target_id}
                onclick={() => onSelectTarget(pt.target_id)}
                onmouseenter={() => (hoveredTargetId = pt.target_id)}
                onmouseleave={() => {
                  if (hoveredTargetId === pt.target_id) hoveredTargetId = null;
                }}
              >
                <td class="fr-radar-target-cell">
                  <div style="display:flex;align-items:center;gap:5px">
                    <span class="fr-radar-sym">{pt.hgnc_symbol}</span>
                    {#if pt.directionality_warning}
                      <span
                        class="moa-dot warn"
                        title={pt.directionality_warning}
                      ></span>
                    {/if}
                  </div>
                  <div class="fr-radar-sub" title={pt.top_disease_name ?? pt.name}>
                    {pt.top_disease_name ?? pt.name}
                  </div>
                </td>
                <td>
                  <span class="fr-radar-arch-cell">
                    <span class="fr-arch-dot {pt.archetype}"></span>
                    <span>{MOA_ARCHETYPE_LABELS[pt.archetype]}</span>
                  </span>
                </td>
                <td class="num">{fmt0(pt.causal_biology_score)}</td>
                <td class="num" title={CROWDING_SOURCE_LABELS[pt.crowding_source]}>
                  {fmt0(pt.crowding_score)}
                </td>
                <td class="num" style={num(pt.white_space_score) >= 60 ? 'color:var(--up);font-weight:600' : ''}>
                  {fmt0(pt.white_space_score)}
                </td>
                <td class="num" style={num(pt.modality_unlock_score) >= 55 ? 'color:var(--purple);font-weight:600' : ''}>
                  {fmt0(pt.modality_unlock_score)}
                </td>
                <td class="num" title={`Industry active: ${pt.industry_active_programs} (${CROWDING_SOURCE_LABELS[pt.crowding_source]}), Tracked: ${pt.tracked_program_count}`}>
                  {pt.industry_active_programs}{#if pt.tracked_program_count > 0}<span class="dim"> ({pt.tracked_program_count})</span>{/if}
                </td>
              </tr>
            {/each}
          {/if}
        </tbody>
      </table>
    </div>
  {/if}
</div>
