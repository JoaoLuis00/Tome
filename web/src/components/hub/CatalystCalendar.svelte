<script lang="ts">
  import { untrack } from 'svelte';
  import { assetSymbol, countdownLabel } from '../../lib/format';
  import { forensicsApi } from '../../lib/forensicsApi';
  import type {
    CatalystPayoffProfile,
    CatalystRubricResponse,
  } from '../../lib/forensicsTypes';
  import { researchApi } from '../../lib/researchApi';
  import Icon from '../Icon.svelte';
  import KillSwitchRubricPopover from '../research/KillSwitchRubricPopover.svelte';
  import MarketCatalystPanel from './MarketCatalystPanel.svelte';
  import type {
    CatalystImpact,
    CatalystOutcome,
    CatalystType,
    CrossPortfolioCatalystRow,
    DatePrecision,
    TickerNavTarget,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';

  interface Props {
    refreshTick: number;
    initialCatalystId?: string | null;
    navTick?: number;
    activeWatchlistId?: string | null;
    onOpenAsset: (asset: Asset, target?: TickerNavTarget) => void;
    onOpenAssetById?: (assetId: string, target?: TickerNavTarget) => void;
    onCatalystNavConsumed?: () => void;
    onToast?: (msg: string) => void;
  }

  let {
    refreshTick,
    initialCatalystId = null,
    navTick = 0,
    activeWatchlistId = null,
    onOpenAsset,
    onOpenAssetById,
    onCatalystNavConsumed,
    onToast,
  }: Props = $props();

  type CalendarUniverse = 'portfolio' | 'market';
  type ViewMode = 'timeline' | 'month';
  type TimelineGrouping = 'quarter' | 'month';
  type ScopeFilter = 'all' | 'held' | 'watchlist';
  type OutcomeFilter = 'upcoming' | 'all' | CatalystOutcome;

  let calendarUniverse = $state<CalendarUniverse>('portfolio');

  const CATALYST_TYPES: { value: CatalystType | 'all'; label: string }[] = [
    { value: 'all', label: 'All Types' },
    { value: 'pdufa', label: 'PDUFA' },
    { value: 'ad_com', label: 'AdCom' },
    { value: 'phase1_readout', label: 'Phase 1 Readout' },
    { value: 'phase2_readout', label: 'Phase 2 Readout' },
    { value: 'phase3_readout', label: 'Phase 3 Readout' },
    { value: 'ind_filing', label: 'IND Filing' },
    { value: 'nda_bla_filing', label: 'NDA / BLA Filing' },
    { value: 'conference', label: 'Conference' },
    { value: 'earnings', label: 'Earnings' },
    { value: 'financing', label: 'Financing' },
    { value: 'other', label: 'Other' },
  ];

  const MONTH_NAMES = [
    'January',
    'February',
    'March',
    'April',
    'May',
    'June',
    'July',
    'August',
    'September',
    'October',
    'November',
    'December',
  ];
  const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];

  let viewMode = $state<ViewMode>('timeline');
  let timelineGrouping = $state<TimelineGrouping>('quarter');
  let scopeFilter = $state<ScopeFilter>('all');
  let typeFilter = $state<CatalystType | 'all'>('all');
  let impactFilter = $state<CatalystImpact | 'all'>('all');
  let outcomeFilter = $state<OutcomeFilter>('upcoming');

  let rows = $state<CrossPortfolioCatalystRow[]>([]);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let reloadSeq = $state(0);

  // Catalyst detail / quick-edit modal state
  let selectedRow = $state<CrossPortfolioCatalystRow | null>(null);
  let pendingCatalystId = $state<string | null>(null);
  let lastHandledNavTick = 0;
  let editingSelected = $state(false);
  let editTitle = $state('');
  let editImpact = $state<CatalystImpact>('high');
  let searchQuery = $state('');
  let confirmDeleteSelected = $state(false);
  let editOutcome = $state<CatalystOutcome>('upcoming');
  let editNotes = $state('');
  let editOutcomeNotes = $state('');
  let savingEdit = $state(false);
  let deletingSelected = $state(false);
  let modalError = $state<string | null>(null);
  let showTppInModal = $state(false);
  let payoffByCatalystId = $state<Record<string, CatalystPayoffProfile>>({});
  let rubricByCatalystId = $state<Record<string, CatalystRubricResponse>>({});
  let loadedRiskAssetIds = new Set<string>();

  const now = new Date();
  let gridYear = $state(now.getFullYear());
  let gridMonth = $state(now.getMonth()); // 0..11

  $effect(() => {
    const tickVal = navTick;
    const targetId = initialCatalystId;
    if (targetId && tickVal > 0 && tickVal !== lastHandledNavTick) {
      lastHandledNavTick = tickVal;
      calendarUniverse = 'portfolio';
      pendingCatalystId = targetId;
      let filtersChanged = false;
      if (scopeFilter !== 'all') {
        scopeFilter = 'all';
        filtersChanged = true;
      }
      if (typeFilter !== 'all') {
        typeFilter = 'all';
        filtersChanged = true;
      }
      if (impactFilter !== 'all') {
        impactFilter = 'all';
        filtersChanged = true;
      }
      if (outcomeFilter !== 'upcoming' && outcomeFilter !== 'all') {
        outcomeFilter = 'all';
        filtersChanged = true;
      }
      searchQuery = '';
      const immediate = untrack(() => rows).find((r) => r.catalyst.id === targetId);
      if (immediate) {
        openDetail(immediate);
        pendingCatalystId = null;
        onCatalystNavConsumed?.();
      } else if (!filtersChanged && !untrack(() => loading)) {
        reloadSeq += 1;
      }
    }
  });

  $effect(() => {
    const _tick = refreshTick;
    const _reload = reloadSeq;
    const scope = scopeFilter;
    const cType = typeFilter;
    const imp = impactFilter;
    const out = outcomeFilter;
    let cancelled = false;
    loading = true;
    error = null;
    researchApi
      .listCrossPortfolioCatalysts({
        scope,
        catalyst_type: cType,
        impact: imp,
        outcome: out,
      })
      .then((data) => {
        if (!cancelled) {
          rows = data;
          const uniqueAssetIds = [...new Set(data.map((r) => r.asset.id))]
            .filter((aid) => !loadedRiskAssetIds.has(aid))
            .slice(0, 25);
          if (uniqueAssetIds.length > 0) {
            for (const aid of uniqueAssetIds) loadedRiskAssetIds.add(aid);
            void Promise.all(
              uniqueAssetIds.map((aid) =>
                forensicsApi.getAssetCatalystRisk(aid).catch(() => null),
              ),
            ).then((results) => {
              if (cancelled) return;
              const next: Record<string, CatalystPayoffProfile> = { ...payoffByCatalystId };
              for (const res of results) {
                for (const p of res?.catalyst_payoffs ?? []) {
                  next[p.catalyst_id] = p;
                }
              }
              payoffByCatalystId = next;
            });
          }
          if (pendingCatalystId) {
            const match = data.find((r) => r.catalyst.id === pendingCatalystId);
            if (match) {
              openDetail(match);
            }
            pendingCatalystId = null;
            onCatalystNavConsumed?.();
          } else if (selectedRow) {
            const refreshed = data.find((r) => r.catalyst.id === selectedRow?.catalyst.id);
            if (refreshed) {
              selectedRow = refreshed;
            }
          }
        }
      })
      .catch((err) => {
        if (!cancelled) {
          error = err instanceof Error ? err.message : 'Failed to load Catalyst Calendar';
          if (pendingCatalystId) {
            pendingCatalystId = null;
            onCatalystNavConsumed?.();
          }
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  const visibleRows = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return rows;
    return rows.filter((row) => {
      const sym = assetSymbol(row.asset).toLowerCase();
      return (
        sym.includes(q) ||
        row.asset.name.toLowerCase().includes(q) ||
        row.catalyst.title.toLowerCase().includes(q) ||
        (row.catalyst.notes?.toLowerCase().includes(q) ?? false) ||
        (row.program_name?.toLowerCase().includes(q) ?? false)
      );
    });
  });

  // Group timeline rows cleanly by Quarter or Month bucket
  const timelineGroups = $derived.by(() => {
    const groups: { key: string; label: string; items: CrossPortfolioCatalystRow[] }[] = [];
    const byKey = new Map<string, { key: string; label: string; items: CrossPortfolioCatalystRow[] }>();
    for (const row of visibleRows) {
      const [yStr, mStr] = row.catalyst.target_date.split('-');
      const y = Number(yStr);
      const m = Number(mStr);
      let key: string;
      let label: string;
      if (timelineGrouping === 'month') {
        key = `${y}-${String(m).padStart(2, '0')}`;
        label = `${MONTH_NAMES[Math.max(0, Math.min(11, m - 1))]} ${y}`;
      } else {
        const q = Math.ceil(m / 3);
        const span = q === 1 ? 'Jan–Mar' : q === 2 ? 'Apr–Jun' : q === 3 ? 'Jul–Sep' : 'Oct–Dec';
        key = `${y}-Q${q}`;
        label = `Q${q} ${y} · ${span}`;
      }
      let group = byKey.get(key);
      if (!group) {
        group = { key, label, items: [] };
        byKey.set(key, group);
        groups.push(group);
      }
      group.items.push(row);
    }
    return groups;
  });

  // Month Grid computations
  const monthPrefix = $derived(
    `${gridYear}-${String(gridMonth + 1).padStart(2, '0')}`,
  );

  // Exact-date catalysts in the selected month keyed by day-of-month (1..31)
  const exactByDay = $derived.by(() => {
    const map = new Map<number, CrossPortfolioCatalystRow[]>();
    for (const row of visibleRows) {
      if (row.catalyst.date_precision !== 'exact') continue;
      if (!row.catalyst.target_date.startsWith(monthPrefix)) continue;
      const day = Number(row.catalyst.target_date.slice(8, 10));
      const arr = map.get(day) ?? [];
      arr.push(row);
      map.set(day, arr);
    }
    return map;
  });

  // Fuzzy-window catalysts whose window overlaps the selected month
  const fuzzyInMonth = $derived.by(() => {
    const mNum = gridMonth + 1;
    return visibleRows.filter((row) => {
      const c = row.catalyst;
      if (c.date_precision === 'exact') return false;
      const y = Number(c.target_date.slice(0, 4));
      const endM = Number(c.target_date.slice(5, 7));
      if (y !== gridYear) return false;
      if (c.date_precision === 'month') return endM === mNum;
      if (c.date_precision === 'quarter') return mNum >= endM - 2 && mNum <= endM;
      if (c.date_precision === 'half') return mNum >= endM - 5 && mNum <= endM;
      if (c.date_precision === 'year') return true;
      return false;
    });
  });

  const calendarCells = $derived.by(() => {
    const first = new Date(gridYear, gridMonth, 1);
    const daysInMonth = new Date(gridYear, gridMonth + 1, 0).getDate();
    // Convert JS Sunday=0..Saturday=6 into Monday=0..Sunday=6
    const startOffset = (first.getDay() + 6) % 7;
    const cells: { day: number | null }[] = [];
    for (let i = 0; i < startOffset; i++) cells.push({ day: null });
    for (let d = 1; d <= daysInMonth; d++) cells.push({ day: d });
    while (cells.length % 7 !== 0) cells.push({ day: null });
    return cells;
  });

  function shiftMonth(delta: number) {
    const next = new Date(gridYear, gridMonth + delta, 1);
    gridYear = next.getFullYear();
    gridMonth = next.getMonth();
  }

  function jumpToToday() {
    const t = new Date();
    gridYear = t.getFullYear();
    gridMonth = t.getMonth();
  }

  function isToday(day: number | null): boolean {
    if (!day) return false;
    const t = new Date();
    return t.getFullYear() === gridYear && t.getMonth() === gridMonth && t.getDate() === day;
  }

  function typeLabel(t: CatalystType): string {
    return CATALYST_TYPES.find((x) => x.value === t)?.label ?? t;
  }

  function precisionLabel(p: DatePrecision): string {
    switch (p) {
      case 'exact':
        return 'Exact date';
      case 'month':
        return 'Month window';
      case 'quarter':
        return 'Quarter window';
      case 'half':
        return 'Half-year window';
      case 'year':
        return 'Year window';
    }
  }

  function openDetail(row: CrossPortfolioCatalystRow, expandTpp = false) {
    selectedRow = row;
    editingSelected = false;
    confirmDeleteSelected = false;
    modalError = null;
    showTppInModal = expandTpp;
    editTitle = row.catalyst.title;
    editImpact = row.catalyst.impact;
    editOutcome = row.catalyst.outcome;
    editNotes = row.catalyst.notes;
    editOutcomeNotes = row.catalyst.outcome_notes;
    if (!rubricByCatalystId[row.catalyst.id]) {
      void forensicsApi
        .getCatalystRubric(row.catalyst.id)
        .then((res) => {
          if (res?.rubric) {
            rubricByCatalystId = { ...rubricByCatalystId, [row.catalyst.id]: res };
          }
        })
        .catch(() => {});
    }
  }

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
    return parts.join(' · ');
  }

  function beginEdit() {
    if (!selectedRow) return;
    const c = selectedRow.catalyst;
    editTitle = c.title;
    editImpact = c.impact;
    editOutcome = c.outcome;
    editNotes = c.notes;
    editOutcomeNotes = c.outcome_notes;
    confirmDeleteSelected = false;
    modalError = null;
    editingSelected = true;
  }

  function closeDetail(force = false) {
    if (!force && (savingEdit || deletingSelected)) return;
    selectedRow = null;
    editingSelected = false;
    confirmDeleteSelected = false;
    modalError = null;
  }

  function jumpToAsset(asset: Asset, target?: TickerNavTarget) {
    if (savingEdit || deletingSelected) return;
    closeDetail(true);
    onOpenAsset(asset, target);
  }

  async function saveSelectedEdit(e: SubmitEvent) {
    e.preventDefault();
    const targetRow = selectedRow;
    if (!targetRow) return;
    const trimmedTitle = editTitle.trim();
    if (!trimmedTitle) {
      modalError = 'Catalyst title is required.';
      return;
    }
    savingEdit = true;
    modalError = null;
    try {
      const updated = await researchApi.updateCatalyst(targetRow.catalyst.id, {
        title: trimmedTitle,
        impact: editImpact,
        outcome: editOutcome,
        notes: editNotes.trim(),
        outcome_notes: editOutcome === 'upcoming' ? '' : editOutcomeNotes.trim(),
      });
      if (selectedRow?.catalyst.id === targetRow.catalyst.id) {
        selectedRow = { ...selectedRow, catalyst: updated };
        editingSelected = false;
        confirmDeleteSelected = false;
      }
      reloadSeq += 1;
      onToast?.('Catalyst updated');
    } catch (err) {
      modalError = err instanceof Error ? err.message : 'Failed to update catalyst';
    } finally {
      savingEdit = false;
    }
  }

  async function deleteSelectedCatalyst() {
    if (!selectedRow || deletingSelected) return;
    deletingSelected = true;
    modalError = null;
    try {
      const id = selectedRow.catalyst.id;
      await researchApi.deleteCatalyst(id);
      rows = rows.filter((r) => r.catalyst.id !== id);
      confirmDeleteSelected = false;
      closeDetail(true);
      onToast?.('Catalyst deleted');
    } catch (err) {
      modalError = err instanceof Error ? err.message : 'Failed to delete catalyst';
    } finally {
      deletingSelected = false;
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && selectedRow && closeDetail()} />

<section class="res-card">
  <div class="mcal-header-switcher">
    <div class="mode-seg" role="tablist" aria-label="Catalyst Calendar Universe">
      <button
        type="button"
        role="tab"
        aria-selected={calendarUniverse === 'portfolio'}
        class="mode-seg-btn"
        class:active={calendarUniverse === 'portfolio'}
        onclick={() => (calendarUniverse = 'portfolio')}
      >
        Portfolio &amp; Watchlist
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={calendarUniverse === 'market'}
        class="mode-seg-btn"
        class:active={calendarUniverse === 'market'}
        onclick={() => (calendarUniverse = 'market')}
      >
        Market-Wide Biotech
      </button>
    </div>
  </div>

  {#if calendarUniverse === 'market'}
    <MarketCatalystPanel
      {refreshTick}
      {activeWatchlistId}
      {onOpenAsset}
      {onOpenAssetById}
      {onToast}
    />
  {:else}
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
      <span class="micro-label">
        Cross-Portfolio Catalyst Calendar ({searchQuery.trim()
          ? `${visibleRows.length} of ${rows.length}`
          : rows.length})
      </span>
      {#if loading}
        <span class="dim" style="font-size:12px">Loading…</span>
      {/if}
    </div>
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      {#if viewMode === 'timeline'}
        <div class="mode-seg" role="group" aria-label="Timeline Grouping">
          <button
            type="button"
            class="mode-seg-btn"
            class:active={timelineGrouping === 'quarter'}
            onclick={() => (timelineGrouping = 'quarter')}
          >
            By Quarter
          </button>
          <button
            type="button"
            class="mode-seg-btn"
            class:active={timelineGrouping === 'month'}
            onclick={() => (timelineGrouping = 'month')}
          >
            By Month
          </button>
        </div>
      {/if}
      <div class="mode-seg" role="tablist" aria-label="Calendar Layout">
        <button
          type="button"
          role="tab"
          aria-selected={viewMode === 'timeline'}
          class="mode-seg-btn"
          class:active={viewMode === 'timeline'}
          onclick={() => (viewMode = 'timeline')}
        >
          Timeline
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={viewMode === 'month'}
          class="mode-seg-btn"
          class:active={viewMode === 'month'}
          onclick={() => (viewMode = 'month')}
        >
          Month Grid
        </button>
      </div>
    </div>
  </div>

  <!-- Filter Bar -->
  <div class="matrix-toolbar">
    <div class="chip-bar">
      <button
        type="button"
        class="chip-btn"
        class:active={scopeFilter === 'all'}
        onclick={() => (scopeFilter = 'all')}
      >
        All Scope
      </button>
      <button
        type="button"
        class="chip-btn"
        class:active={scopeFilter === 'held'}
        onclick={() => (scopeFilter = 'held')}
      >
        Held Only
      </button>
      <button
        type="button"
        class="chip-btn"
        class:active={scopeFilter === 'watchlist'}
        onclick={() => (scopeFilter = 'watchlist')}
      >
        Watchlist
      </button>
    </div>

    <input
      class="input"
      style="max-width:210px"
      bind:value={searchQuery}
      placeholder="Search ticker, drug, catalyst…"
      aria-label="Search catalysts"
    />

    <select class="input" style="max-width:165px" bind:value={typeFilter} aria-label="Catalyst type">
      {#each CATALYST_TYPES as ct}
        <option value={ct.value}>{ct.label}</option>
      {/each}
    </select>

    <select class="input" style="max-width:130px" bind:value={impactFilter} aria-label="Impact">
      <option value="all">All Impacts</option>
      <option value="binary">Binary</option>
      <option value="high">High</option>
      <option value="medium">Medium</option>
      <option value="low">Low</option>
    </select>

    <select class="input" style="max-width:140px" bind:value={outcomeFilter} aria-label="Outcome">
      <option value="upcoming">Upcoming</option>
      <option value="all">All Outcomes</option>
      <option value="hit">Hit</option>
      <option value="mixed">Mixed</option>
      <option value="miss">Miss</option>
      <option value="delayed">Delayed</option>
      <option value="cancelled">Cancelled</option>
    </select>
  </div>

  {#if error}
    <div class="form-error">{error}</div>
  {:else if viewMode === 'timeline'}
    {#if !loading && visibleRows.length === 0}
      <div class="empty-state editorial-empty">
        <span class="editorial-empty-icon"><Icon name="calendar" size={22} /></span>
        {#if rows.length > 0 && searchQuery.trim()}
          <div class="editorial-empty-title">
            No catalysts match "{searchQuery.trim()}"
          </div>
          <div class="editorial-empty-desc">
            Clear the search filter to see all {rows.length} catalyst{rows.length === 1 ? '' : 's'}.
          </div>
        {:else}
          <div class="editorial-empty-title">No matching catalysts</div>
          <div class="editorial-empty-desc">
            Open any ticker's <strong>Research → Catalysts</strong> (or <strong>Pipeline &amp; Trials</strong>)
            tab to track exact PDUFA dates or fuzzy quarterly readout windows.
          </div>
        {/if}
      </div>
    {:else}
      <div class="cal-timeline">
        {#each timelineGroups as group (group.key)}
          <div class="cal-group">
            <div class="cal-group-head">
              <span class="micro-label">{group.label}</span>
              <span class="dim mono" style="font-size:11px">{group.items.length}</span>
            </div>
            <div class="catalyst-list">
              {#each group.items as row (row.catalyst.id)}
                {@const c = row.catalyst}
                {@const payoff = payoffByCatalystId[c.id]}
                {@const rubricRes = rubricByCatalystId[c.id]}
                {@const dotCls = rubricDotClass(rubricRes)}
                <div
                  role="button"
                  tabindex="0"
                  class="catalyst-row clickable"
                  class:resolved={c.outcome !== 'upcoming'}
                  onclick={() => openDetail(row)}
                  onkeydown={(e) => {
                    if (e.target !== e.currentTarget) return;
                    if (e.key === 'Enter' || e.key === ' ') {
                      e.preventDefault();
                      openDetail(row);
                    }
                  }}
                >
                  <div class="catalyst-date-col">
                    <span class="mono catalyst-date-label">{c.date_label}</span>
                    <span
                      class="countdown-pill"
                      class:soon={c.outcome === 'upcoming' && row.days_until >= 0 && row.days_until <= 30}
                      class:overdue={c.outcome === 'upcoming' && row.days_until < 0}
                      class:resolved={c.outcome !== 'upcoming'}
                    >
                      {countdownLabel(row.catalyst.outcome, row.days_until)}
                    </span>
                  </div>

                  <div class="catalyst-main" style="text-align:left">
                    <div class="catalyst-title-line">
                      <strong class="mono">{assetSymbol(row.asset)}</strong>
                      {#if row.is_held}
                        <span class="scope-pill held">HELD</span>
                      {:else if row.is_watchlisted}
                        <span class="scope-pill watch">WATCH</span>
                      {/if}
                      <span>{c.title}</span>
                      <span class="impact-pill {c.impact}">{c.impact}</span>
                      <span class="journal-cat">{typeLabel(c.catalyst_type)}</span>
                      {#if row.program_name}
                        <span class="field-hint">· {row.program_name}</span>
                      {/if}
                      {#if row.trial_nct_id}
                        <span class="mono field-hint">· {row.trial_nct_id}</span>
                      {/if}
                    </div>
                    {#if c.notes}
                      <div class="field-hint" style="margin-top:3px">{c.notes}</div>
                    {/if}
                    {#if c.outcome !== 'upcoming'}
                      <div style="margin-top:4px;display:flex;align-items:center;gap:6px">
                        <span class="outcome-pill {c.outcome}">{c.outcome}</span>
                        {#if c.outcome_notes}
                          <span class="field-hint">{c.outcome_notes}</span>
                        {/if}
                      </div>
                    {/if}
                  </div>

                  <div class="catalyst-actions" style="margin-left:auto">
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
                      onclick={(e) => {
                        e.stopPropagation();
                        openDetail(row, true);
                      }}
                    >
                      {#if dotCls}
                        <span class="moa-dot {dotCls}"></span>
                      {/if}
                      <span>{rubricRes?.rubric ? 'TPP' : 'Lock TPP'}</span>
                    </button>
                  </div>
                </div>
              {/each}
            </div>
          </div>
        {/each}
      </div>
    {/if}
  {:else}
    <!-- MONTH GRID VIEW -->
    <div class="cal-month-nav">
      <button type="button" class="btn" onclick={() => shiftMonth(-1)}>← Prev</button>
      <strong style="font-size:15px">{MONTH_NAMES[gridMonth]} {gridYear}</strong>
      <button type="button" class="btn" onclick={() => shiftMonth(1)}>Next →</button>
      <button type="button" class="btn" onclick={jumpToToday}>Today</button>
    </div>

    {#if fuzzyInMonth.length > 0}
      <div class="cal-fuzzy-strip">
        <span class="micro-label" style="white-space:nowrap">
          Fuzzy Windows Active in {MONTH_NAMES[gridMonth]}:
        </span>
        <div class="cal-fuzzy-chips">
          {#each fuzzyInMonth as row (row.catalyst.id)}
            <button
              type="button"
              class="cal-event-chip {row.catalyst.impact}"
              onclick={() => openDetail(row)}
              title="{assetSymbol(row.asset)} — {row.catalyst.title} ({row.catalyst.date_label})"
            >
              <strong class="mono">{assetSymbol(row.asset)}</strong>
              <span class="mono dim">{row.catalyst.date_label}</span>
              <span>{row.catalyst.title}</span>
            </button>
          {/each}
        </div>
      </div>
    {/if}

    <div class="cal-grid-wrap">
      <div class="cal-grid">
        {#each WEEKDAYS as wd}
          <div class="cal-weekday">{wd}</div>
        {/each}
        {#each calendarCells as cell, idx (idx)}
          <div class="cal-cell" class:empty={cell.day === null} class:today={isToday(cell.day)}>
            {#if cell.day !== null}
              <div class="cal-day-num mono">{cell.day}</div>
              <div class="cal-day-events">
                {#each exactByDay.get(cell.day) ?? [] as row (row.catalyst.id)}
                  <button
                    type="button"
                    class="cal-event-chip {row.catalyst.impact}"
                    onclick={() => openDetail(row)}
                    title="{assetSymbol(row.asset)}: {row.catalyst.title}"
                  >
                    <strong class="mono">{assetSymbol(row.asset)}</strong>
                    <span>{row.catalyst.title}</span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {/each}
      </div>
    </div>
  {/if}
  {/if}
</section>

{#if selectedRow}
  {@const row = selectedRow}
  {@const c = row.catalyst}
  {@const sym = assetSymbol(row.asset)}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onclick={() => closeDetail()}>
    <div
      class="modal modal-wide"
      style="max-width:620px"
      role="dialog"
      aria-modal="true"
      tabindex="-1"
      aria-label={`Catalyst details: ${c.title}`}
      onclick={(e) => e.stopPropagation()}
    >
      <div class="modal-head">
        <div style="min-width:0">
          <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
            <span class="impact-pill {c.impact}">{c.impact}</span>
            <span class="journal-cat">{typeLabel(c.catalyst_type)}</span>
            <span class="outcome-pill {c.outcome}">{c.outcome}</span>
            <span
              class="countdown-pill"
              class:soon={c.outcome === 'upcoming' && row.days_until >= 0 && row.days_until <= 30}
              class:overdue={c.outcome === 'upcoming' && row.days_until < 0}
              class:resolved={c.outcome !== 'upcoming'}
            >
              {countdownLabel(row.catalyst.outcome, row.days_until)}
            </span>
          </div>
          <div style="font-size:15.5px;font-weight:600;margin-top:6px;line-height:1.35">
            {c.title}
          </div>
        </div>
        <button type="button" class="icon-btn sm" aria-label="Close" onclick={() => closeDetail()}>×</button>
      </div>

      <div class="modal-body" style="display:flex;flex-direction:column;gap:14px">
        {#if modalError}
          <div class="form-error">{modalError}</div>
        {/if}

        <!-- Clickable Associated Entities & Quick Jumps -->
        <div class="cal-detail-grid">
          <div class="cal-detail-cell">
            <span class="micro-label" style="font-size:10.5px">Ticker</span>
            <button
              type="button"
              class="cal-jump-btn"
              onclick={() => jumpToAsset(row.asset)}
              title="Open {sym} chart"
            >
              <strong class="mono">{sym}</strong>
              <span class="muted" style="font-size:12px">{row.asset.name}</span>
              {#if row.is_held}
                <span class="scope-pill held">HELD</span>
              {:else if row.is_watchlisted}
                <span class="scope-pill watch">WATCH</span>
              {/if}
              <span class="insp-link" style="margin-left:auto">↗</span>
            </button>
          </div>

          <div class="cal-detail-cell">
            <span class="micro-label" style="font-size:10.5px">Target Window</span>
            <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding:4px 0">
              <strong class="mono">{c.date_label}</strong>
              <span class="dim" style="font-size:12px">
                {precisionLabel(c.date_precision)}
                {#if c.date_precision !== 'exact'}
                  · sorts {c.target_date}
                {/if}
              </span>
            </div>
          </div>

          {#if row.program_name}
            <div class="cal-detail-cell">
              <span class="micro-label" style="font-size:10.5px">Linked Drug Program</span>
              <button
                type="button"
                class="cal-jump-btn"
                onclick={() =>
                  jumpToAsset(row.asset, { viewMode: 'research', researchSubTab: 'pipeline' })}
                title="Open {sym} Pipeline & Trials"
              >
                <span>{row.program_name}</span>
                <span class="insp-link" style="margin-left:auto">Pipeline ↗</span>
              </button>
            </div>
          {/if}

          {#if row.trial_nct_id}
            <div class="cal-detail-cell">
              <span class="micro-label" style="font-size:10.5px">Linked Clinical Trial</span>
              <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                <button
                  type="button"
                  class="cal-jump-btn"
                  style="flex:1"
                  onclick={() =>
                    jumpToAsset(row.asset, { viewMode: 'research', researchSubTab: 'pipeline' })}
                  title="Open {sym} Pipeline & Trials"
                >
                  <strong class="mono">{row.trial_nct_id}</strong>
                  <span class="insp-link" style="margin-left:auto">Trials ↗</span>
                </button>
                <a
                  class="btn sm"
                  href={`https://clinicaltrials.gov/study/${row.trial_nct_id}`}
                  target="_blank"
                  rel="noopener noreferrer"
                  style="text-decoration:none"
                >
                  CT.gov ↗
                </a>
              </div>
            </div>
          {/if}
        </div>

        <!-- Quick-jump links to Ticker Research sections -->
        <div class="cal-jump-strip">
          <span class="micro-label" style="font-size:10.5px">Jump to {sym}:</span>
          <button
            type="button"
            class="btn sm"
            onclick={() =>
              jumpToAsset(row.asset, { viewMode: 'research', researchSubTab: 'catalysts' })}
          >
            Catalysts ↗
          </button>
          <button
            type="button"
            class="btn sm"
            onclick={() =>
              jumpToAsset(row.asset, { viewMode: 'research', researchSubTab: 'pipeline' })}
          >
            Pipeline &amp; Trials ↗
          </button>
          <button
            type="button"
            class="btn sm"
            onclick={() =>
              jumpToAsset(row.asset, { viewMode: 'research', researchSubTab: 'thesis' })}
          >
            Thesis &amp; Journal ↗
          </button>
          <button
            type="button"
            class="btn sm"
            onclick={() =>
              jumpToAsset(row.asset, { viewMode: 'research', researchSubTab: 'filings' })}
          >
            Filings &amp; Runway ↗
          </button>
          <button
            type="button"
            class="tpp-trigger"
            style="margin-left:auto"
            class:locked={Boolean(rubricByCatalystId[c.id]?.rubric)}
            onclick={() => (showTppInModal = !showTppInModal)}
          >
            {#if rubricDotClass(rubricByCatalystId[c.id])}
              <span class="moa-dot {rubricDotClass(rubricByCatalystId[c.id])}"></span>
            {/if}
            <span>{showTppInModal ? 'Hide TPP' : rubricByCatalystId[c.id]?.rubric ? 'TPP' : 'Lock TPP'}</span>
          </button>
        </div>

        {#if showTppInModal}
          <KillSwitchRubricPopover
            catalystId={c.id}
            catalystTitle={c.title}
            onClose={() => (showTppInModal = false)}
            onSaved={(res) => {
              rubricByCatalystId = { ...rubricByCatalystId, [c.id]: res };
            }}
            {onToast}
          />
        {/if}

        {#if editingSelected}
          <form class="override-drawer" onsubmit={saveSelectedEdit}>
            <div class="res-field">
              <label class="micro-label" for="cal-ed-title" style="font-size:11px">Title</label>
              <input id="cal-ed-title" class="input" bind:value={editTitle} required />
            </div>
            <div class="override-grid-2">
              <div class="res-field">
                <label class="micro-label" for="cal-ed-impact" style="font-size:11px">Impact</label>
                <select id="cal-ed-impact" class="input" bind:value={editImpact}>
                  <option value="binary">Binary</option>
                  <option value="high">High</option>
                  <option value="medium">Medium</option>
                  <option value="low">Low</option>
                </select>
              </div>
              <div class="res-field">
                <label class="micro-label" for="cal-ed-outcome" style="font-size:11px">Outcome</label>
                <select id="cal-ed-outcome" class="input" bind:value={editOutcome}>
                  <option value="upcoming">Upcoming</option>
                  <option value="hit">Hit</option>
                  <option value="mixed">Mixed</option>
                  <option value="miss">Miss</option>
                  <option value="delayed">Delayed</option>
                  <option value="cancelled">Cancelled</option>
                </select>
              </div>
            </div>
            <div class="res-field">
              <label class="micro-label" for="cal-ed-notes" style="font-size:11px">Notes</label>
              <textarea id="cal-ed-notes" class="input" rows="2" bind:value={editNotes}></textarea>
            </div>
            {#if editOutcome !== 'upcoming'}
              <div class="res-field">
                <label class="micro-label" for="cal-ed-out-notes" style="font-size:11px">
                  Outcome Notes
                </label>
                <textarea
                  id="cal-ed-out-notes"
                  class="input"
                  rows="2"
                  placeholder="Readout details, FDA feedback, next steps…"
                  bind:value={editOutcomeNotes}
                ></textarea>
              </div>
            {/if}
            <div style="display:flex;justify-content:space-between;align-items:center;gap:8px">
              {#if confirmDeleteSelected}
                <span class="inline-confirm">
                  <button
                    type="button"
                    class="btn btn-xs btn-danger"
                    disabled={deletingSelected || savingEdit}
                    onclick={deleteSelectedCatalyst}
                  >
                    {deletingSelected ? 'Deleting…' : 'Confirm delete'}
                  </button>
                  <button
                    type="button"
                    class="btn btn-xs"
                    disabled={deletingSelected || savingEdit}
                    onclick={() => (confirmDeleteSelected = false)}
                  >
                    Cancel
                  </button>
                </span>
              {:else}
                <button
                  type="button"
                  class="btn btn-danger"
                  disabled={deletingSelected || savingEdit}
                  onclick={() => (confirmDeleteSelected = true)}
                >
                  Delete catalyst
                </button>
              {/if}
              <div style="display:flex;gap:8px">
                <button
                  type="button"
                  class="btn"
                  onclick={() => {
                    editingSelected = false;
                    confirmDeleteSelected = false;
                  }}
                >
                  Cancel
                </button>
                <button type="submit" class="btn btn-primary" disabled={savingEdit}>
                  {savingEdit ? 'Saving…' : 'Save changes'}
                </button>
              </div>
            </div>
          </form>
        {:else}
          {#if c.notes}
            <div class="cal-detail-note">
              <span class="micro-label" style="font-size:10.5px">Notes</span>
              <p style="margin:4px 0 0;font-size:13px;line-height:1.45">{c.notes}</p>
            </div>
          {/if}
          {#if c.outcome !== 'upcoming' && c.outcome_notes}
            <div class="cal-detail-note">
              <span class="micro-label" style="font-size:10.5px">Outcome Notes</span>
              <p style="margin:4px 0 0;font-size:13px;line-height:1.45">{c.outcome_notes}</p>
            </div>
          {/if}
        {/if}
      </div>

      <div class="modal-foot" style="justify-content:space-between">
        <span class="dim mono" style="font-size:11px">
          Source: {c.source} · Updated {c.updated_at.slice(0, 10)}
        </span>
        <div style="display:flex;gap:8px">
          {#if !editingSelected}
            <button type="button" class="btn" onclick={beginEdit}>
              Quick Edit
            </button>
          {/if}
          <button
            type="button"
            class="btn btn-primary"
            onclick={() =>
              jumpToAsset(row.asset, { viewMode: 'research', researchSubTab: 'catalysts' })}
          >
            Open {sym} Catalysts ↗
          </button>
          <button type="button" class="btn" onclick={() => closeDetail()}>Close</button>
        </div>
      </div>
    </div>
  </div>
{/if}
