<script lang="ts">
  import { countdownLabel } from '../../lib/format';
  import { researchApi } from '../../lib/researchApi';
  import type {
    DatePrecision,
    MarketCalendarScopeFilter,
    MarketCatalystCalendarResponse,
    MarketCatalystEvent,
    MarketCatalystStage,
    TickerNavTarget,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';
  import Icon from '../Icon.svelte';

  interface Props {
    refreshTick: number;
    activeWatchlistId?: string | null;
    onOpenAsset: (asset: Asset, target?: TickerNavTarget) => void;
    onOpenAssetById?: (assetId: string, target?: TickerNavTarget) => void;
    onToast?: (msg: string) => void;
  }

  let {
    refreshTick,
    activeWatchlistId = null,
    onOpenAsset,
    onOpenAssetById,
    onToast,
  }: Props = $props();

  type ViewMode = 'timeline' | 'month';
  type TimelineGrouping = 'quarter' | 'month';
  type WindowOption = 30 | 90 | 180 | 365 | null;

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

  const WINDOW_OPTIONS: { value: WindowOption; label: string }[] = [
    { value: 30, label: '30d' },
    { value: 90, label: '90d' },
    { value: 180, label: '180d' },
    { value: 365, label: '12m' },
    { value: null, label: 'All' },
  ];

  const STAGE_OPTIONS: { value: MarketCatalystStage | 'all'; label: string }[] = [
    { value: 'all', label: 'All Stages' },
    { value: 'pdufa', label: 'FDA PDUFA' },
    { value: 'phase3', label: 'Phase 3' },
    { value: 'phase2', label: 'Phase 2' },
    { value: 'conference', label: 'Conferences' },
    { value: 'phase1', label: 'Phase 1' },
    { value: 'corporate', label: 'Other' },
  ];

  let viewMode = $state<ViewMode>('timeline');
  let timelineGrouping = $state<TimelineGrouping>('quarter');
  let windowDays = $state<WindowOption>(180);
  let stageFilter = $state<MarketCatalystStage | 'all'>('all');
  let scopeFilter = $state<MarketCalendarScopeFilter>('market');
  let minSpecialistFunds = $state<number>(0);
  let fundFilter = $state('');
  let publicOnly = $state(false);
  let searchQuery = $state('');

  let data = $state<MarketCatalystCalendarResponse | null>(null);
  let loading = $state(true);
  let syncing = $state(false);
  let error = $state<string | null>(null);
  let syncWarnings = $state<string[]>([]);
  let reloadSeq = $state(0);

  let selectedEvent = $state<MarketCatalystEvent | null>(null);
  let screeningKey = $state<string | null>(null);

  const now = new Date();
  let gridYear = $state(now.getFullYear());
  let gridMonth = $state(now.getMonth());

  $effect(() => {
    const _tick = refreshTick;
    const _reload = reloadSeq;
    const scope = scopeFilter;
    const stage = stageFilter;
    const days = windowDays;
    const minFunds = minSpecialistFunds;
    const pub = publicOnly;
    let cancelled = false;
    loading = true;
    error = null;

    researchApi
      .getMarketCatalystCalendar({
        scope,
        stage,
        days,
        min_specialist_funds: minFunds,
        public_only: pub,
      })
      .then((res) => {
        if (!cancelled) {
          data = res;
          if (selectedEvent) {
            const updated = res.events.find((e) => e.event_key === selectedEvent?.event_key);
            if (updated) selectedEvent = updated;
          }
        }
      })
      .catch((err) => {
        if (!cancelled) {
          error = err instanceof Error ? err.message : 'Failed to load Market Catalyst Calendar';
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });

    return () => {
      cancelled = true;
    };
  });

  async function handleSyncFeeds() {
    if (syncing) return;
    syncing = true;
    syncWarnings = [];
    error = null;
    try {
      const res = await researchApi.syncMarketCatalystCalendar();
      syncWarnings = res.warnings;
      onToast?.(
        `Synced ${res.synced_pdufa_count} PDUFA · ${res.synced_trials_count} P2/P3 trials · ${res.synced_conferences_count} conference events`,
      );
      reloadSeq += 1;
    } catch (err) {
      const msg = err instanceof Error ? err.message : 'Failed to sync market catalyst feeds';
      error = msg;
      onToast?.(msg);
    } finally {
      syncing = false;
    }
  }

  async function handleQuickScreen(ev: MarketCatalystEvent, e?: MouseEvent) {
    e?.stopPropagation();
    if (!ev.ticker || screeningKey) return;
    screeningKey = ev.event_key;
    try {
      const res = await researchApi.quickScreenCandidate({
        ticker: ev.ticker,
        asset_id: ev.asset_id ?? undefined,
        watchlist_id: activeWatchlistId ?? undefined,
        sponsor_name: ev.company_name,
        nct_id: ev.nct_id ?? undefined,
      });
      onToast?.(`Screened ${ev.ticker} and added to ${res.watchlist_name}`);
      reloadSeq += 1;
      onOpenAsset(res.asset, { viewMode: 'research', researchSubTab: 'catalysts' });
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : `Failed to quick-screen ${ev.ticker}`);
    } finally {
      screeningKey = null;
    }
  }

  function handleOpenTracked(ev: MarketCatalystEvent, e?: MouseEvent) {
    e?.stopPropagation();
    if (!ev.asset_id) return;
    selectedEvent = null;
    onOpenAssetById?.(ev.asset_id, { viewMode: 'research', researchSubTab: 'catalysts' });
  }

  const allEvents = $derived(data?.events ?? []);

  const visibleEvents = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    const fQuery = fundFilter.trim().toLowerCase();
    if (!q && !fQuery) return allEvents;
    return allEvents.filter((ev) => {
      if (fQuery && !ev.specialist_funds.some((f) => f.toLowerCase().includes(fQuery))) {
        return false;
      }
      if (!q) return true;
      return (
        (ev.ticker?.toLowerCase().includes(q) ?? false) ||
        ev.company_name.toLowerCase().includes(q) ||
        ev.title.toLowerCase().includes(q) ||
        (ev.drug_name?.toLowerCase().includes(q) ?? false) ||
        (ev.indication?.toLowerCase().includes(q) ?? false) ||
        (ev.conference_name?.toLowerCase().includes(q) ?? false) ||
        (ev.nct_id?.toLowerCase().includes(q) ?? false) ||
        ev.specialist_funds.some((f) => f.toLowerCase().includes(q))
      );
    });
  });

  const timelineGroups = $derived.by(() => {
    const groups: { key: string; label: string; items: MarketCatalystEvent[] }[] = [];
    const byKey = new Map<string, { key: string; label: string; items: MarketCatalystEvent[] }>();
    for (const ev of visibleEvents) {
      const [yStr, mStr] = ev.target_date.split('-');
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
      group.items.push(ev);
    }
    return groups;
  });

  const monthPrefix = $derived(`${gridYear}-${String(gridMonth + 1).padStart(2, '0')}`);

  const exactByDay = $derived.by(() => {
    const map = new Map<number, MarketCatalystEvent[]>();
    for (const ev of visibleEvents) {
      if (ev.date_precision !== 'exact') continue;
      if (!ev.target_date.startsWith(monthPrefix)) continue;
      const day = Number(ev.target_date.slice(8, 10));
      const arr = map.get(day) ?? [];
      arr.push(ev);
      map.set(day, arr);
    }
    return map;
  });

  const fuzzyInMonth = $derived.by(() => {
    const mNum = gridMonth + 1;
    return visibleEvents.filter((ev) => {
      if (ev.date_precision === 'exact') return false;
      const y = Number(ev.target_date.slice(0, 4));
      const endM = Number(ev.target_date.slice(5, 7));
      if (y !== gridYear) return false;
      if (ev.date_precision === 'month') return endM === mNum;
      if (ev.date_precision === 'quarter') return mNum >= endM - 2 && mNum <= endM;
      if (ev.date_precision === 'half') return mNum >= endM - 5 && mNum <= endM;
      if (ev.date_precision === 'year') return true;
      return false;
    });
  });

  const calendarCells = $derived.by(() => {
    const first = new Date(gridYear, gridMonth, 1);
    const daysInMonth = new Date(gridYear, gridMonth + 1, 0).getDate();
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

  function stageBadgeLabel(ev: MarketCatalystEvent): string {
    if (ev.stage === 'conference') {
      return ev.conference_name ?? 'Conference';
    }
    if (ev.stage === 'pdufa') {
      return ev.application_type ? `FDA ${ev.application_type}` : 'FDA PDUFA';
    }
    switch (ev.stage) {
      case 'phase3':
        return 'Phase 3';
      case 'phase2':
        return 'Phase 2';
      case 'phase1':
        return 'Phase 1';
      case 'corporate':
        return 'Corporate';
    }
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

  const latestSyncLabel = $derived.by(() => {
    const f = data?.freshness;
    if (!f) return null;
    const timestamps = [
      f.last_pdufa_sync_at,
      f.last_trials_sync_at,
      f.last_conferences_sync_at,
    ].filter((s): s is string => Boolean(s));
    if (timestamps.length === 0) return 'Not synced yet';
    timestamps.sort();
    const newest = timestamps[timestamps.length - 1];
    const d = new Date(newest);
    if (Number.isNaN(d.getTime())) return null;
    return `Synced ${d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })} ${d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}`;
  });
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && selectedEvent && (selectedEvent = null)} />

<div class="res-card-head" style="margin-bottom:10px">
  <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
    <span class="micro-label">
      Market-Wide Biotech Catalyst Calendar ({searchQuery.trim() || fundFilter.trim()
        ? `${visibleEvents.length} of ${allEvents.length}`
        : allEvents.length})
    </span>
    {#if latestSyncLabel}
      <span class="mcal-freshness mono">{latestSyncLabel}</span>
    {/if}
    {#if loading}
      <span class="dim" style="font-size:12px">Loading…</span>
    {/if}
  </div>

  <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
    <button
      type="button"
      class="btn sm"
      disabled={syncing}
      onclick={handleSyncFeeds}
      title="Refresh live FDA PDUFA wires, ClinicalTrials.gov Phase 2/3 readouts, and medical conference announcements"
    >
      <Icon name="refresh" size={13} />
      <span>{syncing ? 'Syncing Feeds…' : 'Sync Market Feeds'}</span>
    </button>

    {#if viewMode === 'timeline'}
      <div class="mode-seg" role="group" aria-label="Market Timeline Grouping">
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

    <div class="mode-seg" role="tablist" aria-label="Market Calendar Layout">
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

<!-- KPI Summary Ribbon (click to quick-filter) -->
{#if data}
  <div class="mcal-kpi-strip">
    <button
      type="button"
      class="mcal-kpi"
      class:active={stageFilter === 'all' && minSpecialistFunds === 0}
      onclick={() => {
        stageFilter = 'all';
        minSpecialistFunds = 0;
      }}
    >
      <span class="mcal-kpi-label">Total Upcoming</span>
      <span class="mcal-kpi-val">{data.counts.total}</span>
    </button>
    <button
      type="button"
      class="mcal-kpi"
      class:active={stageFilter === 'pdufa'}
      onclick={() => (stageFilter = stageFilter === 'pdufa' ? 'all' : 'pdufa')}
    >
      <span class="mcal-kpi-label">FDA PDUFA</span>
      <span class="mcal-kpi-val">{data.counts.fda_regulatory}</span>
    </button>
    <button
      type="button"
      class="mcal-kpi"
      class:active={stageFilter === 'phase3'}
      onclick={() => (stageFilter = stageFilter === 'phase3' ? 'all' : 'phase3')}
    >
      <span class="mcal-kpi-label">Phase 3</span>
      <span class="mcal-kpi-val">{data.counts.phase3}</span>
    </button>
    <button
      type="button"
      class="mcal-kpi"
      class:active={stageFilter === 'phase2'}
      onclick={() => (stageFilter = stageFilter === 'phase2' ? 'all' : 'phase2')}
    >
      <span class="mcal-kpi-label">Phase 2</span>
      <span class="mcal-kpi-val">{data.counts.phase2}</span>
    </button>
    <button
      type="button"
      class="mcal-kpi"
      class:active={stageFilter === 'conference'}
      onclick={() => (stageFilter = stageFilter === 'conference' ? 'all' : 'conference')}
    >
      <span class="mcal-kpi-label">Conferences</span>
      <span class="mcal-kpi-val">{data.counts.conference}</span>
    </button>
    <button
      type="button"
      class="mcal-kpi"
      class:active={minSpecialistFunds > 0}
      onclick={() => (minSpecialistFunds = minSpecialistFunds > 0 ? 0 : 1)}
    >
      <span class="mcal-kpi-label">Specialist-Backed</span>
      <span class="mcal-kpi-val">{data.counts.specialist_backed}</span>
    </button>
  </div>
{/if}

<!-- Filter Controls -->
<div class="mcal-filter-rows">
  <div class="mcal-filter-row">
    <div class="chip-bar" role="group" aria-label="Timeframe window">
      {#each WINDOW_OPTIONS as opt}
        <button
          type="button"
          class="chip-btn"
          class:active={windowDays === opt.value}
          onclick={() => (windowDays = opt.value)}
        >
          {opt.label}
        </button>
      {/each}
    </div>

    <div class="chip-bar" role="group" aria-label="Stage or type">
      {#each STAGE_OPTIONS as opt}
        <button
          type="button"
          class="chip-btn"
          class:active={stageFilter === opt.value}
          onclick={() => (stageFilter = opt.value)}
        >
          {opt.label}
        </button>
      {/each}
    </div>
  </div>

  <div class="mcal-filter-row">
    <select
      class="input"
      style="max-width:170px"
      bind:value={scopeFilter}
      aria-label="Universe scope"
    >
      <option value="market">All Biotech Universe</option>
      <option value="unheld">Unheld Only</option>
      <option value="tracked">Tracked Assets</option>
      <option value="held">Held Only</option>
      <option value="watchlist">Watchlist Only</option>
    </select>

    <select
      class="input"
      style="max-width:165px"
      bind:value={minSpecialistFunds}
      aria-label="Specialist fund backing"
    >
      <option value={0}>Any Specialist Backing</option>
      <option value={1}>1+ Specialist Funds</option>
      <option value={2}>2+ Specialist Funds</option>
      <option value={3}>3+ Specialist Funds</option>
    </select>

    <input
      class="input"
      style="max-width:155px"
      bind:value={fundFilter}
      placeholder="Filter by fund…"
      aria-label="Filter by specialist fund name"
    />

    <button
      type="button"
      class="chip-btn"
      class:active={publicOnly}
      onclick={() => (publicOnly = !publicOnly)}
    >
      Public Tickers Only
    </button>

    <input
      class="input"
      style="max-width:230px"
      bind:value={searchQuery}
      placeholder="Search ticker, drug, conference, NCT…"
      aria-label="Search market-wide catalysts"
    />
  </div>
</div>

{#if syncWarnings.length > 0}
  <div class="mcal-warnings">
    <strong>Sync warnings:</strong> {syncWarnings.join(' · ')}
  </div>
{/if}

{#if error}
  <div class="form-error">{error}</div>
{:else if viewMode === 'timeline'}
  {#if !loading && visibleEvents.length === 0}
    <div class="empty-state editorial-empty">
      <span class="editorial-empty-icon"><Icon name="calendar" size={22} /></span>
      <div class="editorial-empty-title">No matching market-wide catalysts</div>
      <div class="editorial-empty-desc">
        {#if allEvents.length === 0}
          Click <strong>Sync Market Feeds</strong> to pull upcoming FDA PDUFA dates, ClinicalTrials.gov
          Phase 2/3 readouts, and major medical conference presentations across the biotech universe.
        {:else}
          Relax the timeframe, stage, specialist-fund, or search filter to inspect more catalysts.
        {/if}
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
            {#each group.items as ev (ev.event_key)}
              <div
                role="button"
                tabindex="0"
                class="catalyst-row clickable"
                onclick={() => (selectedEvent = ev)}
                onkeydown={(e) => {
                  if (e.target !== e.currentTarget) return;
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    selectedEvent = ev;
                  }
                }}
              >
                <div class="catalyst-date-col">
                  <span class="mono catalyst-date-label">{ev.date_label}</span>
                  <span
                    class="countdown-pill"
                    class:soon={ev.outcome === 'upcoming' && ev.days_until >= 0 && ev.days_until <= 30}
                    class:overdue={ev.outcome === 'upcoming' && ev.days_until < 0}
                  >
                    {countdownLabel(ev.outcome, ev.days_until)}
                  </span>
                </div>

                <div class="catalyst-main" style="text-align:left">
                  <div class="catalyst-title-line">
                    {#if ev.ticker}
                      <strong class="mono">{ev.ticker}</strong>
                    {:else}
                      <strong class="dim">{ev.company_name}</strong>
                    {/if}

                    {#if ev.is_held}
                      <span class="scope-pill held">HELD</span>
                    {:else if ev.is_watchlisted}
                      <span class="scope-pill watch">WATCH</span>
                    {:else if ev.asset_id}
                      <span class="scope-pill mcal-scope-market">TRACKED</span>
                    {:else}
                      <span class="scope-pill mcal-scope-market">MARKET</span>
                    {/if}

                    <span class="mcal-stage-pill {ev.stage}">{stageBadgeLabel(ev)}</span>
                    {#if ev.presentation_type}
                      <span class="journal-cat">{ev.presentation_type}</span>
                    {/if}
                    <span>{ev.title}</span>
                  </div>

                  <div class="mcal-meta-line">
                    {#if ev.ticker}
                      <span>{ev.company_name}</span>
                    {/if}
                    {#if ev.drug_name}
                      <span>· {ev.drug_name}</span>
                    {/if}
                    {#if ev.indication}
                      <span>· {ev.indication}</span>
                    {/if}
                    {#if ev.nct_id}
                      <span class="mono">· {ev.nct_id}</span>
                    {/if}
                    {#if ev.enrollment}
                      <span class="mono">· n={ev.enrollment}</span>
                    {/if}
                    {#if ev.source_label}
                      <span class="dim">· {ev.source_label}</span>
                    {/if}
                  </div>

                  {#if ev.specialist_fund_count > 0}
                    <div class="mcal-fund-strip">
                      <span class="mcal-fund-pill">
                        {ev.specialist_fund_count} Specialist{ev.specialist_fund_count === 1 ? '' : 's'}:
                        {ev.specialist_funds.slice(0, 3).join(', ')}{ev.specialist_fund_count > 3
                          ? ` +${ev.specialist_fund_count - 3}`
                          : ''}
                      </span>
                      {#if ev.max_specialist_weight_pct}
                        <span class="field-hint mono">max {ev.max_specialist_weight_pct}% wt</span>
                      {/if}
                      {#if ev.has_activist_13d}
                        <span class="mcal-fund-pill activist">13D Activist</span>
                      {/if}
                    </div>
                  {/if}
                </div>

                <div class="mcal-row-actions">
                  {#if ev.asset_id}
                    <button
                      type="button"
                      class="btn sm"
                      onclick={(e) => handleOpenTracked(ev, e)}
                    >
                      Open
                    </button>
                  {:else if ev.ticker}
                    <button
                      type="button"
                      class="btn sm"
                      disabled={screeningKey !== null}
                      onclick={(e) => handleQuickScreen(ev, e)}
                      title="Register, sync filings/trials/runway, and add to watchlist"
                    >
                      {screeningKey === ev.event_key ? 'Screening…' : 'Quick-Screen'}
                    </button>
                  {/if}
                  {#if ev.source_url}
                    <a
                      href={ev.source_url}
                      target="_blank"
                      rel="noopener noreferrer"
                      class="btn btn-ghost sm"
                      onclick={(e) => e.stopPropagation()}
                      title="Open primary source"
                    >
                      Source ↗
                    </a>
                  {/if}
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
        {#each fuzzyInMonth as ev (ev.event_key)}
          <button
            type="button"
            class="cal-event-chip {ev.impact}"
            onclick={() => (selectedEvent = ev)}
            title="{ev.ticker ?? ev.company_name} — {ev.title} ({ev.date_label})"
          >
            <strong class="mono">{ev.ticker ?? ev.company_name.slice(0, 12)}</strong>
            <span class="mono dim">{ev.date_label}</span>
            <span>{ev.title}</span>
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
              {#each exactByDay.get(cell.day) ?? [] as ev (ev.event_key)}
                <button
                  type="button"
                  class="cal-event-chip {ev.impact}"
                  onclick={() => (selectedEvent = ev)}
                  title="{ev.ticker ?? ev.company_name}: {ev.title}"
                >
                  <strong class="mono">{ev.ticker ?? ev.company_name.slice(0, 10)}</strong>
                  <span>{ev.conference_name ?? ev.application_type ?? ev.title}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    </div>
  </div>
{/if}

<!-- Market Catalyst Detail Modal -->
{#if selectedEvent}
  {@const ev = selectedEvent}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) selectedEvent = null;
    }}
  >
    <div
      class="modal modal-wide"
      role="dialog"
      aria-modal="true"
      aria-label="Market catalyst details"
    >
      <div class="modal-head">
        <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
          {#if ev.ticker}
            <strong class="mono" style="font-size:15px">{ev.ticker}</strong>
          {/if}
          <span class="mcal-stage-pill {ev.stage}">{stageBadgeLabel(ev)}</span>
          {#if ev.presentation_type}
            <span class="journal-cat">{ev.presentation_type}</span>
          {/if}
          <span
            class="countdown-pill"
            class:soon={ev.outcome === 'upcoming' && ev.days_until >= 0 && ev.days_until <= 30}
            class:overdue={ev.outcome === 'upcoming' && ev.days_until < 0}
          >
            {countdownLabel(ev.outcome, ev.days_until)}
          </span>
        </div>
        <button
          type="button"
          class="icon-btn"
          aria-label="Close catalyst details"
          onclick={() => (selectedEvent = null)}
        >
          ×
        </button>
      </div>

      <div class="modal-body">
        <div style="font-size:15px;font-weight:600;line-height:1.35">{ev.title}</div>
        <div class="dim" style="font-size:12px;margin-top:4px">{ev.company_name}</div>

        <div class="mcal-detail-grid">
          <div class="mcal-detail-kv">
            <span class="micro-label">Target Date / Window</span>
            <div class="mono">
              {ev.date_label}
              <span class="dim" style="font-size:11px">({precisionLabel(ev.date_precision)})</span>
            </div>
          </div>
          <div class="mcal-detail-kv">
            <span class="micro-label">Source</span>
            <div>{ev.source_label ?? ev.source}</div>
          </div>
          {#if ev.drug_name || ev.indication}
            <div class="mcal-detail-kv">
              <span class="micro-label">Asset / Indication</span>
              <div>
                {ev.drug_name ?? '—'}{#if ev.indication} · {ev.indication}{/if}
              </div>
            </div>
          {/if}
          {#if ev.nct_id || ev.enrollment}
            <div class="mcal-detail-kv">
              <span class="micro-label">Clinical Trial</span>
              <div class="mono">
                {ev.nct_id ?? '—'}{#if ev.enrollment} · n={ev.enrollment}{/if}
              </div>
            </div>
          {/if}
          {#if ev.conference_name}
            <div class="mcal-detail-kv">
              <span class="micro-label">Medical Conference</span>
              <div>
                {ev.conference_name}{#if ev.presentation_type} ({ev.presentation_type}){/if}
              </div>
            </div>
          {/if}
          <div class="mcal-detail-kv">
            <span class="micro-label">Specialist Fund Backing</span>
            {#if ev.specialist_fund_count > 0}
              <div>
                <strong>{ev.specialist_fund_count}</strong>: {ev.specialist_funds.join(', ')}
                {#if ev.max_specialist_weight_pct}
                  <span class="dim mono"> (max {ev.max_specialist_weight_pct}%)</span>
                {/if}
                {#if ev.has_activist_13d}
                  <span class="mcal-fund-pill activist" style="margin-left:4px">13D</span>
                {/if}
              </div>
            {:else}
              <div class="dim">None in tracked specialist 13F/13DG</div>
            {/if}
          </div>
        </div>

        {#if ev.notes}
          <div class="field-hint" style="margin-top:10px">{ev.notes}</div>
        {/if}

        <div class="modal-actions" style="margin-top:14px;display:flex;gap:8px;flex-wrap:wrap;justify-content:flex-end">
          {#if ev.source_url}
            <a
              href={ev.source_url}
              target="_blank"
              rel="noopener noreferrer"
              class="btn"
            >
              Open Source ↗
            </a>
          {/if}
          {#if ev.asset_id}
            <button type="button" class="btn btn-primary" onclick={() => handleOpenTracked(ev)}>
              Open {ev.ticker ?? 'Asset'}
            </button>
          {:else if ev.ticker}
            <button
              type="button"
              class="btn btn-primary"
              disabled={screeningKey !== null}
              onclick={() => handleQuickScreen(ev)}
            >
              {screeningKey === ev.event_key ? 'Screening…' : `Quick-Screen ${ev.ticker}`}
            </button>
          {/if}
          <button type="button" class="btn btn-ghost" onclick={() => (selectedEvent = null)}>
            Close
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}
