<script lang="ts">
  import { assetSymbol } from '../../lib/format';
  import { researchApi } from '../../lib/researchApi';
  import type {
    CatalystImpact,
    CatalystOutcome,
    CatalystType,
    CrossPortfolioCatalystRow,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';

  interface Props {
    refreshTick: number;
    onOpenAsset: (asset: Asset) => void;
  }

  let { refreshTick, onOpenAsset }: Props = $props();

  type ViewMode = 'timeline' | 'month';
  type ScopeFilter = 'all' | 'held' | 'watchlist';
  type OutcomeFilter = 'upcoming' | 'all' | CatalystOutcome;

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
  let scopeFilter = $state<ScopeFilter>('all');
  let typeFilter = $state<CatalystType | 'all'>('all');
  let impactFilter = $state<CatalystImpact | 'all'>('all');
  let outcomeFilter = $state<OutcomeFilter>('upcoming');

  let rows = $state<CrossPortfolioCatalystRow[]>([]);
  let loading = $state(true);
  let error = $state<string | null>(null);

  const now = new Date();
  let gridYear = $state(now.getFullYear());
  let gridMonth = $state(now.getMonth()); // 0..11

  $effect(() => {
    const _tick = refreshTick;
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
        if (!cancelled) rows = data;
      })
      .catch((err) => {
        if (!cancelled) {
          error = err instanceof Error ? err.message : 'Failed to load Catalyst Calendar';
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  // Group timeline rows cleanly by Quarter / Month bucket (e.g. "Q3 2026 · Jul–Sep")
  const timelineGroups = $derived.by(() => {
    const groups: { key: string; label: string; items: CrossPortfolioCatalystRow[] }[] = [];
    const byKey = new Map<string, { key: string; label: string; items: CrossPortfolioCatalystRow[] }>();
    for (const row of rows) {
      const [yStr, mStr] = row.catalyst.target_date.split('-');
      const y = Number(yStr);
      const m = Number(mStr);
      const q = Math.ceil(m / 3);
      const key = `${y}-Q${q}`;
      let group = byKey.get(key);
      if (!group) {
        const span = q === 1 ? 'Jan–Mar' : q === 2 ? 'Apr–Jun' : q === 3 ? 'Jul–Sep' : 'Oct–Dec';
        group = { key, label: `Q${q} ${y} · ${span}`, items: [] };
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
    for (const row of rows) {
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
    return rows.filter((row) => {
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

  function countdownLabel(row: CrossPortfolioCatalystRow): string {
    if (row.catalyst.outcome !== 'upcoming') return row.catalyst.outcome.toUpperCase();
    if (row.days_until === 0) return 'Today';
    if (row.days_until > 0) return `in ${row.days_until}d`;
    return `${Math.abs(row.days_until)}d overdue`;
  }
</script>

<section class="res-card">
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
      <span class="micro-label">Cross-Portfolio Catalyst Calendar ({rows.length})</span>
      {#if loading}
        <span class="dim" style="font-size:12px">Loading…</span>
      {/if}
    </div>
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
    {#if !loading && rows.length === 0}
      <div class="empty-state" style="padding:28px">
        <div style="color:var(--fg);font-weight:500">No matching catalysts</div>
        <div style="font-size:13px">
          Open any ticker's <strong>Research → Catalysts</strong> (or <strong>Pipeline &amp; Trials</strong>)
          tab to track exact PDUFA dates or fuzzy quarterly readout windows.
        </div>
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
                <button
                  type="button"
                  class="catalyst-row clickable"
                  class:resolved={c.outcome !== 'upcoming'}
                  onclick={() => onOpenAsset(row.asset)}
                >
                  <div class="catalyst-date-col">
                    <span class="mono catalyst-date-label">{c.date_label}</span>
                    <span
                      class="countdown-pill"
                      class:soon={c.outcome === 'upcoming' && row.days_until >= 0 && row.days_until <= 30}
                      class:overdue={c.outcome === 'upcoming' && row.days_until < 0}
                      class:resolved={c.outcome !== 'upcoming'}
                    >
                      {countdownLabel(row)}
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
                </button>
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
              onclick={() => onOpenAsset(row.asset)}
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
                    onclick={() => onOpenAsset(row.asset)}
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
</section>
