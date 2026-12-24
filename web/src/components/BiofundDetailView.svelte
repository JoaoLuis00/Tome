<script lang="ts">
  import { api, ApiClientError } from '../lib/api';
  import { actionBadge as actionLabel, assetSymbol, fmtCompact, fmtPct, legLabel, num } from '../lib/format';
  import { researchApi } from '../lib/researchApi';
  import type {
    FundActivityResponse,
    FundCategory,
    FundHoldingDiff,
    FundPositionAction,
    FundQuarterSummary,
    TrackedFund,
    TrackedFundSummary,
  } from '../lib/researchTypes';
  import type { Asset } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    fundId: string;
    initialFund?: TrackedFundSummary | null;
    refreshTick: number;
    onOpenAsset: (asset: Asset) => void;
    onBackToDirectory?: () => void;
    onFundLoaded?: (fund: TrackedFund) => void;
    onFundSynced?: () => void;
    onOpenSettings?: () => void;
    onToast?: (msg: string) => void;
  }

  let {
    fundId,
    initialFund = null,
    refreshTick,
    onOpenAsset,
    onBackToDirectory,
    onFundLoaded,
    onFundSynced,
    onOpenSettings,
    onToast,
  }: Props = $props();

  type DetailTab = 'holdings' | 'activity';
  type ActionFilter = 'all' | FundPositionAction;
  type ActivityDirection = 'all' | 'buys' | 'sells' | 'new' | 'exited';
  type LegFilter = 'equity' | 'all' | 'options';
  type HoldingsSort = 'value' | 'weight' | 'shares' | 'delta' | 'ticker';
  type MinSizeFilter = 'any' | '5m' | '25m' | '1pct';

  let detailTab = $state<DetailTab>('holdings');
  let activityData = $state<FundActivityResponse | null>(null);
  let loading = $state(true);
  let syncing = $state(false);
  let errorMsg = $state<string | null>(null);
  let bannerMsg = $state<string | null>(null);

  let assetsById = $state<Map<string, Asset>>(new Map());
  let assetsByTicker = $state<Map<string, Asset>>(new Map());
  let openingTicker = $state<string | null>(null);

  // Holdings tab controls
  let selectedPeriod = $state<string>('');
  let actionFilter = $state<ActionFilter>('all');
  let legFilter = $state<LegFilter>('equity');
  let holdingsQuery = $state('');
  let holdingsSort = $state<HoldingsSort>('value');
  let holdingsSortAsc = $state(false);

  // Inline CUSIP -> ticker mapping
  let mappingRowKey = $state<string | null>(null);
  let mappingTickerDraft = $state('');
  let savingMapping = $state(false);

  // Transactions by quarter controls
  let activityDir = $state<ActivityDirection>('all');
  let activityLeg = $state<LegFilter>('equity');
  let minSize = $state<MinSizeFilter>('any');
  let activityQuery = $state('');
  let collapsedQuarters = $state<Record<string, boolean>>({});

  let loadSeq = 0;

  function indexAssets(assetList: Asset[]) {
    const byId = new Map<string, Asset>();
    const byTicker = new Map<string, Asset>();
    for (const a of assetList) {
      byId.set(a.id, a);
      const sym = assetSymbol(a).toUpperCase();
      if (!byTicker.has(sym)) byTicker.set(sym, a);
      const raw = a.ticker.toUpperCase();
      if (!byTicker.has(raw)) byTicker.set(raw, a);
    }
    assetsById = byId;
    assetsByTicker = byTicker;
  }

  async function loadAll(showSpinner = true) {
    const seq = ++loadSeq;
    const targetId = fundId;
    if (showSpinner) loading = true;
    errorMsg = null;
    try {
      const [act, assetList] = await Promise.all([
        researchApi.getFundActivity(targetId, 4),
        api.listAssets(),
      ]);
      if (seq !== loadSeq || targetId !== fundId) return;
      activityData = act;
      onFundLoaded?.(act.fund);
      indexAssets(assetList);
      if (
        act.quarters.length > 0 &&
        (!selectedPeriod || !act.quarters.some((q) => q.period_of_report === selectedPeriod))
      ) {
        selectedPeriod = act.quarters[0].period_of_report;
      }
    } catch (err) {
      if (seq !== loadSeq || targetId !== fundId) return;
      errorMsg = err instanceof Error ? err.message : 'Failed to load fund dossier';
    } finally {
      if (seq === loadSeq && targetId === fundId) loading = false;
    }
  }

  $effect(() => {
    const _id = fundId;
    const _tick = refreshTick;
    mappingRowKey = null;
    void loadAll(activityData?.fund.id !== _id);
  });

  const fundMeta = $derived(activityData?.fund ?? initialFund ?? null);
  const quarters = $derived<FundQuarterSummary[]>(activityData?.quarters ?? []);
  const latestQuarter = $derived<FundQuarterSummary | null>(quarters[0] ?? null);
  const activeQuarter = $derived<FundQuarterSummary | null>(
    quarters.find((q) => q.period_of_report === selectedPeriod) ?? quarters[0] ?? null,
  );

  // Ordered oldest -> newest for inline 4-quarter share-count progression bars
  const chronologicalQuarters = $derived([...quarters].reverse());

  // Map `(cusip, put_call)` -> per-quarter shares aligned with `chronologicalQuarters`
  const shareHistoryByKey = $derived.by(() => {
    const map = new Map<string, { period: string; shares: number }[]>();
    if (chronologicalQuarters.length === 0) return map;
    const allKeys = new Set<string>();
    for (const q of chronologicalQuarters) {
      for (const h of q.holdings) {
        allKeys.add(`${h.cusip}|${h.put_call}`);
      }
    }
    const perQuarterMaps = chronologicalQuarters.map((q) => {
      const m = new Map<string, number>();
      for (const h of q.holdings) {
        m.set(`${h.cusip}|${h.put_call}`, h.action === 'exited' ? 0 : num(h.shares));
      }
      return { period: q.period_of_report, m };
    });
    for (const key of allKeys) {
      map.set(
        key,
        perQuarterMaps.map(({ period, m }) => ({ period, shares: m.get(key) ?? 0 })),
      );
    }
    return map;
  });

  function formatQuarterLabel(isoDate: string): string {
    const parts = isoDate.split('-');
    if (parts.length < 2) return isoDate;
    const year = parts[0];
    const month = Number(parts[1]);
    if (!Number.isFinite(month) || month < 1 || month > 12) return isoDate;
    const q = Math.ceil(month / 3);
    return `Q${q} ${year}`;
  }

  function fmtUsd(val: string | number | null | undefined): string {
    if (val === null || val === undefined || val === '') return '—';
    const n = typeof val === 'number' ? val : num(val);
    if (!Number.isFinite(n)) return '—';
    if (n === 0) return '$0';
    return `$${fmtCompact(Math.abs(n))}`;
  }

  function fmtSignedUsd(val: string): string {
    const n = num(val);
    if (!Number.isFinite(n) || n === 0) return '—';
    return `${n > 0 ? '+' : '-'}$${fmtCompact(Math.abs(n))}`;
  }

  function categoryLabel(cat: FundCategory): string {
    switch (cat) {
      case 'biotech_specialist':
        return 'Biotech Specialist';
      case 'healthcare_generalist':
        return 'Healthcare';
      case 'generalist':
        return 'Generalist';
      case 'activist':
        return 'Activist';
      default:
        return 'Other';
    }
  }

  const latestAumDeltaPct = $derived.by(() => {
    if (!latestQuarter?.prior_total_value_usd) return null;
    const cur = num(latestQuarter.total_value_usd);
    const prev = num(latestQuarter.prior_total_value_usd);
    if (!Number.isFinite(cur) || !Number.isFinite(prev) || prev <= 0) return null;
    return ((cur - prev) / prev) * 100;
  });

  function matchesLeg(h: FundHoldingDiff, filter: LegFilter): boolean {
    if (filter === 'equity') return h.put_call === 'equity';
    if (filter === 'options') return h.put_call !== 'equity';
    return true;
  }

  const actionChipCounts = $derived.by(() => {
    const rows = (activeQuarter?.holdings ?? []).filter((h) => matchesLeg(h, legFilter));
    const counts = { all: rows.length, new: 0, added: 0, trimmed: 0, exited: 0 };
    for (const h of rows) {
      if (h.action === 'new') counts.new += 1;
      else if (h.action === 'added') counts.added += 1;
      else if (h.action === 'trimmed') counts.trimmed += 1;
      else if (h.action === 'exited') counts.exited += 1;
    }
    return counts;
  });

  const filteredHoldings = $derived.by(() => {
    let rows = (activeQuarter?.holdings ?? []).filter((h) => matchesLeg(h, legFilter));
    if (actionFilter !== 'all') {
      rows = rows.filter((h) => h.action === actionFilter);
    }
    const q = holdingsQuery.trim().toLowerCase();
    if (q) {
      rows = rows.filter(
        (h) =>
          (h.ticker ?? '').toLowerCase().includes(q) ||
          h.issuer_name.toLowerCase().includes(q) ||
          h.cusip.toLowerCase().includes(q),
      );
    }
    const sorted = [...rows];
    sorted.sort((a, b) => {
      let cmp = 0;
      switch (holdingsSort) {
        case 'value':
          cmp = num(a.value_usd) - num(b.value_usd);
          break;
        case 'weight':
          cmp = num(a.portfolio_weight_pct) - num(b.portfolio_weight_pct);
          break;
        case 'shares':
          cmp = num(a.shares) - num(b.shares);
          break;
        case 'delta':
          cmp = num(a.value_delta_usd) - num(b.value_delta_usd);
          break;
        case 'ticker':
          cmp = (a.ticker ?? a.issuer_name).localeCompare(b.ticker ?? b.issuer_name);
          break;
      }
      return holdingsSortAsc ? cmp : -cmp;
    });
    return sorted;
  });

  function toggleHoldingsSort(key: HoldingsSort) {
    if (holdingsSort === key) {
      holdingsSortAsc = !holdingsSortAsc;
    } else {
      holdingsSort = key;
      holdingsSortAsc = key === 'ticker';
    }
  }

  function sortIcon(key: HoldingsSort): string {
    if (holdingsSort !== key) return '';
    return holdingsSortAsc ? ' ↑' : ' ↓';
  }

  function filterQuarterTransactions(q: FundQuarterSummary): FundHoldingDiff[] {
    const search = activityQuery.trim().toLowerCase();
    const rows = q.holdings.filter((h) => {
      if (h.action === 'unchanged') return false;
      if (!matchesLeg(h, activityLeg)) return false;
      if (activityDir === 'buys' && h.action !== 'new' && h.action !== 'added') return false;
      if (activityDir === 'sells' && h.action !== 'trimmed' && h.action !== 'exited') return false;
      if (activityDir === 'new' && h.action !== 'new') return false;
      if (activityDir === 'exited' && h.action !== 'exited') return false;

      const absDelta = Math.abs(num(h.value_delta_usd));
      const wt = Math.max(num(h.portfolio_weight_pct), 0);
      const priorTotal = q.prior_total_value_usd ? num(q.prior_total_value_usd) : 0;
      const priorWt = priorTotal > 0 ? (num(h.prior_value_usd) / priorTotal) * 100 : 0;
      if (minSize === '5m' && absDelta < 5_000_000) return false;
      if (minSize === '25m' && absDelta < 25_000_000) return false;
      if (minSize === '1pct' && Math.max(wt, priorWt) < 1) return false;

      if (search) {
        const hit =
          (h.ticker ?? '').toLowerCase().includes(search) ||
          h.issuer_name.toLowerCase().includes(search) ||
          h.cusip.toLowerCase().includes(search);
        if (!hit) return false;
      }
      return true;
    });
    rows.sort((a, b) => Math.abs(num(b.value_delta_usd)) - Math.abs(num(a.value_delta_usd)));
    return rows;
  }

  const timelineSections = $derived(
    quarters.map((q) => ({
      quarter: q,
      txs: filterQuarterTransactions(q),
    })),
  );

  async function handleSyncFund() {
    syncing = true;
    errorMsg = null;
    bannerMsg = null;
    try {
      const res = await researchApi.syncFund(fundId, 4);
      const name = fundMeta?.short_name ?? 'Fund';
      const warn = res.cusip_warning ? ` (${res.cusip_warning})` : '';
      const msg = `Synced ${name}: ${res.quarters_synced} qtrs, ${res.holdings_saved} holdings, ${res.cusips_resolved} mapped${warn}`;
      bannerMsg = msg;
      onToast?.(msg);
      await loadAll(false);
      onFundSynced?.();
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : '13F sync failed';
    } finally {
      syncing = false;
    }
  }

  async function openOrAddTicker(ticker: string, assetId?: string | null) {
    const clean = ticker.trim().toUpperCase();
    if (!clean) return;
    if (assetId && assetsById.has(assetId)) {
      onOpenAsset(assetsById.get(assetId)!);
      return;
    }
    const existing = assetsByTicker.get(clean);
    if (existing) {
      onOpenAsset(existing);
      return;
    }
    openingTicker = clean;
    try {
      const created = await api.createAsset(clean);
      const nextById = new Map(assetsById);
      const nextByTicker = new Map(assetsByTicker);
      nextById.set(created.id, created);
      nextByTicker.set(created.ticker.toUpperCase(), created);
      nextByTicker.set(assetSymbol(created).toUpperCase(), created);
      assetsById = nextById;
      assetsByTicker = nextByTicker;
      onToast?.(`Added ${clean} to Tome`);
      onOpenAsset(created);
    } catch (err) {
      if (err instanceof ApiClientError && err.status === 409) {
        try {
          const list = await api.listAssets();
          indexAssets(list);
          const found = assetsByTicker.get(clean);
          if (found) {
            onOpenAsset(found);
            return;
          }
        } catch (reloadErr) {
          onToast?.(reloadErr instanceof Error ? reloadErr.message : `Could not open ${clean}`);
          return;
        }
      }
      onToast?.(err instanceof Error ? err.message : `Could not open ${clean}`);
    } finally {
      openingTicker = null;
    }
  }

  function holdingRowKey(h: FundHoldingDiff): string {
    return `${h.cusip}-${h.put_call}`;
  }

  function startMapping(h: FundHoldingDiff) {
    mappingRowKey = holdingRowKey(h);
    mappingTickerDraft = h.ticker ?? '';
  }

  async function saveMapping(cusip: string) {
    savingMapping = true;
    errorMsg = null;
    try {
      const cleaned = mappingTickerDraft.trim().toUpperCase();
      await researchApi.putCusipMapping(cusip, { ticker: cleaned || null });
      mappingRowKey = null;
      onToast?.(cleaned ? `Mapped CUSIP ${cusip} → ${cleaned}` : `Cleared ticker for ${cusip}`);
      await loadAll(false);
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to save CUSIP mapping';
    } finally {
      savingMapping = false;
    }
  }
</script>

<div class="bf-page">
  <header class="bf-header">
    <div class="bf-title-block">
      <div class="bf-eyebrow">
        {#if onBackToDirectory}
          <button type="button" class="btn btn-ghost sm" onclick={onBackToDirectory}>
            ← All Biofunds
          </button>
        {/if}
        {#if fundMeta}
          <span class="bf-cat-pill">{categoryLabel(fundMeta.category)}</span>
          <span class="dim mono" style="font-size:11.5px">CIK {fundMeta.cik}</span>
        {/if}
      </div>
      <h1 class="bf-title">{fundMeta?.short_name ?? 'Biofund Dossier'}</h1>
      {#if fundMeta && fundMeta.name !== fundMeta.short_name}
        <div class="bf-subtitle">{fundMeta.name}</div>
      {/if}
    </div>

    <div class="bf-header-actions">
      <button
        type="button"
        class="btn btn-primary sm"
        disabled={syncing}
        onclick={handleSyncFund}
      >
        {syncing ? 'Syncing 13F…' : 'Sync 13F (4Q)'}
      </button>
    </div>
  </header>

  {#if errorMsg}
    <div class="form-error">{errorMsg}</div>
  {/if}
  {#if bannerMsg}
    <div class="fund-banner">
      <span>{bannerMsg}</span>
      <button
        type="button"
        class="btn btn-ghost sm"
        aria-label="Dismiss notification"
        onclick={() => (bannerMsg = null)}
      >
        ×
      </button>
    </div>
  {/if}

  {#if loading && !activityData}
    <div class="empty-state" style="padding:36px">Loading 13F holdings &amp; quarterly activity…</div>
  {:else if quarters.length === 0}
    <div class="empty-state editorial-empty">
      <span class="editorial-empty-icon"><Icon name="bank" size={22} /></span>
      <div class="editorial-empty-title">
        No 13F-HR filings cached for {fundMeta?.short_name ?? 'this fund'} yet
      </div>
      <div class="editorial-empty-desc">
        Click <strong>Sync 13F (4Q)</strong> above to fetch the last 4 quarters from SEC EDGAR and
        resolve CUSIPs to tickers.
      </div>
      {#if onOpenSettings}
        <button type="button" class="btn btn-ghost sm" onclick={onOpenSettings}>
          Open Settings
        </button>
      {/if}
    </div>
  {:else if latestQuarter}
    <!-- KPI Strip -->
    <div class="bf-kpi-grid">
      <div class="bf-kpi-cell">
        <span class="micro-label">13F Value ({formatQuarterLabel(latestQuarter.period_of_report)})</span>
        <div class="bf-kpi-val mono">
          {fmtUsd(latestQuarter.total_value_usd)}
          {#if latestAumDeltaPct !== null}
            <span
              class="mono {latestAumDeltaPct >= 0 ? 'up' : 'down'}"
              style="font-size:12px;margin-left:6px"
            >
              {fmtPct(latestAumDeltaPct)}
            </span>
          {/if}
        </div>
        <span class="bf-kpi-sub mono">Filed {latestQuarter.filing_date}</span>
      </div>

      <div class="bf-kpi-cell">
        <span class="micro-label">Active Positions</span>
        <div class="bf-kpi-val mono">{latestQuarter.total_positions}</div>
        <span class="bf-kpi-sub mono">{quarters.length} cached quarters</span>
      </div>

      <div class="bf-kpi-cell">
        <span class="micro-label">Top-10 Concentration</span>
        <div class="bf-kpi-val mono">
          {activityData?.top10_weight_pct
            ? `${num(activityData.top10_weight_pct).toFixed(1)}%`
            : '—'}
        </div>
        <span class="bf-kpi-sub">Share of reported 13F</span>
      </div>

      <div class="bf-kpi-cell">
        <span class="micro-label">Latest QoQ Activity</span>
        <div class="bf-kpi-val mono" style="font-size:15px">
          <span class="up">+{latestQuarter.new_count} new</span>
          <span class="dim"> · </span>
          <span class="up">+{latestQuarter.added_count} add</span>
          <span class="dim"> · </span>
          <span class="down">-{latestQuarter.trimmed_count} trim</span>
          <span class="dim"> · </span>
          <span class="down">{latestQuarter.exited_count} exit</span>
        </div>
        <span class="bf-kpi-sub mono">
          {latestQuarter.prior_period_of_report
            ? `vs ${formatQuarterLabel(latestQuarter.prior_period_of_report)}`
            : 'Baseline quarter'}
        </span>
      </div>
    </div>

    <!-- Primary View Switcher -->
    <div class="bf-toolbar">
      <div class="mode-seg" role="tablist" aria-label="Biofund detail views">
        <button
          type="button"
          role="tab"
          aria-selected={detailTab === 'holdings'}
          class="mode-seg-btn"
          class:active={detailTab === 'holdings'}
          onclick={() => (detailTab = 'holdings')}
        >
          Full Holdings
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={detailTab === 'activity'}
          class="mode-seg-btn"
          class:active={detailTab === 'activity'}
          onclick={() => (detailTab = 'activity')}
        >
          Transactions by Quarter ({quarters.length})
        </button>
      </div>

      {#if detailTab === 'holdings'}
        <div class="bf-quarter-pills" role="group" aria-label="Select 13F quarter">
          {#each quarters as q (q.period_of_report)}
            <button
              type="button"
              class="chip-btn mono"
              class:active={activeQuarter?.period_of_report === q.period_of_report}
              onclick={() => {
                selectedPeriod = q.period_of_report;
                mappingRowKey = null;
              }}
            >
              {formatQuarterLabel(q.period_of_report)}
            </button>
          {/each}
        </div>
      {/if}
    </div>

    {#if detailTab === 'holdings' && activeQuarter}
      <!-- Holdings Filters -->
      <div class="bf-filter-row">
        <div class="bf-filter-group">
          {#each [
            { key: 'all', label: `All (${actionChipCounts.all})` },
            { key: 'new', label: `New (${actionChipCounts.new})` },
            { key: 'added', label: `Added (${actionChipCounts.added})` },
            { key: 'trimmed', label: `Trimmed (${actionChipCounts.trimmed})` },
            { key: 'exited', label: `Exited (${actionChipCounts.exited})` },
          ] as chip (chip.key)}
            <button
              type="button"
              class="chip-btn"
              class:active={actionFilter === chip.key}
              onclick={() => (actionFilter = chip.key as ActionFilter)}
            >
              {chip.label}
            </button>
          {/each}
        </div>

        <div class="bf-filter-group">
          {#each [
            { key: 'equity', label: 'Equity Only' },
            { key: 'all', label: 'All Legs' },
            { key: 'options', label: 'Options' },
          ] as leg (leg.key)}
            <button
              type="button"
              class="chip-btn"
              class:active={legFilter === leg.key}
              onclick={() => (legFilter = leg.key as LegFilter)}
            >
              {leg.label}
            </button>
          {/each}
          <input
            class="input"
            style="width:190px;padding:4px 8px;font-size:12px"
            placeholder="Filter ticker, issuer, CUSIP…"
            bind:value={holdingsQuery}
          />
        </div>
      </div>

      {#if filteredHoldings.length === 0}
        <div class="empty-state" style="padding:24px;font-size:13px">
          No holdings match the active filters for {formatQuarterLabel(activeQuarter.period_of_report)}.
        </div>
      {:else}
        <div class="res-card" style="padding:0;overflow-x:auto">
          <table class="data-table">
            <thead>
              <tr>
                <th class="sortable" onclick={() => toggleHoldingsSort('ticker')}>
                  Ticker / Issuer{sortIcon('ticker')}
                </th>
                <th>Leg</th>
                <th class="num sortable" onclick={() => toggleHoldingsSort('shares')}>
                  Shares{sortIcon('shares')}
                </th>
                <th>4Q Trend</th>
                <th class="num sortable" onclick={() => toggleHoldingsSort('value')}>
                  Value ($){sortIcon('value')}
                </th>
                <th class="num sortable" onclick={() => toggleHoldingsSort('weight')}>
                  % Fund{sortIcon('weight')}
                </th>
                <th class="num sortable" onclick={() => toggleHoldingsSort('delta')}>
                  QoQ Δ ($){sortIcon('delta')}
                </th>
                <th class="num">Status</th>
                <th class="num">Action</th>
              </tr>
            </thead>
            <tbody>
              {#each filteredHoldings as h (`${h.cusip}-${h.put_call}`)}
                {@const inTome =
                  !!h.asset_id || (!!h.ticker && assetsByTicker.has(h.ticker.toUpperCase()))}
                {@const hist = shareHistoryByKey.get(`${h.cusip}|${h.put_call}`) ?? []}
                {@const maxShares = Math.max(...hist.map((pt) => pt.shares), 1)}
                <tr>
                  <td>
                    <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                      {#if mappingRowKey === holdingRowKey(h)}
                        <form
                          style="display:flex;align-items:center;gap:4px"
                          onsubmit={(e) => {
                            e.preventDefault();
                            void saveMapping(h.cusip);
                          }}
                        >
                          <input
                            class="input mono"
                            style="width:76px;height:24px;padding:2px 6px;font-size:12px"
                            placeholder="TICKER"
                            bind:value={mappingTickerDraft}
                          />
                          <button
                            type="submit"
                            class="btn btn-primary"
                            style="padding:2px 7px;font-size:11px"
                            disabled={savingMapping}
                          >
                            Save
                          </button>
                          <button
                            type="button"
                            class="btn btn-ghost"
                            style="padding:2px 6px;font-size:11px"
                            onclick={() => (mappingRowKey = null)}
                          >
                            ×
                          </button>
                        </form>
                      {:else if h.ticker}
                        <strong class="mono">{h.ticker}</strong>
                        {#if inTome}
                          <span class="scope-pill watch">IN TOME</span>
                        {/if}
                      {:else}
                        <span class="mono muted">{h.cusip}</span>
                      {/if}
                    </div>
                    <div
                      class="muted"
                      style="font-size:11.5px;max-width:250px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap"
                      title={`${h.issuer_name} · CUSIP ${h.cusip}`}
                    >
                      {h.issuer_name}
                      {#if h.ticker}
                        <span class="dim mono" style="margin-left:4px;font-size:10.5px">
                          {h.cusip}
                        </span>
                      {/if}
                    </div>
                  </td>
                  <td>
                    <span class="leg-pill {h.put_call} mono">{legLabel(h.put_call)}</span>
                  </td>
                  <td class="num mono">
                    {h.action === 'exited' ? '0' : fmtCompact(num(h.shares))}
                    {#if num(h.share_delta) !== 0 && activeQuarter.prior_period_of_report}
                      <div
                        class="mono {num(h.share_delta) > 0 ? 'up' : 'down'}"
                        style="font-size:10.5px"
                      >
                        {num(h.share_delta) > 0 ? '+' : '-'}{fmtCompact(Math.abs(num(h.share_delta)))}
                      </div>
                    {/if}
                  </td>
                  <td style="white-space:nowrap">
                    {#if hist.length > 1}
                      <span
                        class="bf-trend-strip"
                        title={hist
                          .map((pt) => `${formatQuarterLabel(pt.period)}: ${fmtCompact(pt.shares)} sh`)
                          .join(' → ')}
                      >
                        {#each hist as pt, idx (pt.period)}
                          <span
                            class="bf-trend-bar"
                            class:zero={pt.shares <= 0}
                            class:latest={idx === hist.length - 1}
                            style="height:{Math.max(2, Math.round((pt.shares / maxShares) * 18))}px"
                          ></span>
                        {/each}
                      </span>
                      <span class="bf-trend-meta mono">
                        {hist.filter((pt) => pt.shares > 0).length}/{hist.length}Q
                      </span>
                    {:else}
                      <span class="dim mono" style="font-size:11px">1Q</span>
                    {/if}
                  </td>
                  <td class="num mono">
                    {h.action === 'exited' ? '—' : fmtUsd(h.value_usd)}
                  </td>
                  <td class="num mono muted">
                    {h.action === 'exited' ? '—' : `${num(h.portfolio_weight_pct).toFixed(2)}%`}
                  </td>
                  <td
                    class="num mono {num(h.value_delta_usd) > 0
                      ? 'up'
                      : num(h.value_delta_usd) < 0
                        ? 'down'
                        : 'dim'}"
                  >
                    {activeQuarter.prior_period_of_report ? fmtSignedUsd(h.value_delta_usd) : '—'}
                  </td>
                  <td class="num" style="white-space:nowrap">
                    <span class="fund-action-pill {h.action} mono">
                      {actionLabel(h.action, h.share_delta_pct)}
                    </span>
                  </td>
                  <td class="num" style="white-space:nowrap">
                    <div style="display:inline-flex;gap:5px;align-items:center">
                      {#if h.ticker}
                        {@const cleanTicker = h.ticker.trim().toUpperCase()}
                        <button
                          type="button"
                          class="btn btn-ghost"
                          style="padding:3px 7px;font-size:11.5px"
                          disabled={!!openingTicker}
                          onclick={() => h.ticker && openOrAddTicker(h.ticker, h.asset_id)}
                        >
                          {openingTicker === cleanTicker ? '…' : inTome ? 'Open' : '+ Open'}
                        </button>
                      {/if}
                      <button
                        type="button"
                        class="btn btn-ghost"
                        style="padding:3px 6px;font-size:11px"
                        title="Set or override ticker for CUSIP {h.cusip}"
                        onclick={() => startMapping(h)}
                      >
                        {h.ticker ? 'Edit' : 'Map'}
                      </button>
                    </div>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    {:else if detailTab === 'activity'}
      <!-- Transactions by Quarter Filters -->
      <div class="bf-filter-row">
        <div class="bf-filter-group">
          {#each [
            { key: 'all', label: 'All Changes' },
            { key: 'buys', label: 'Buys (New + Added)' },
            { key: 'sells', label: 'Sells (Trimmed + Exited)' },
            { key: 'new', label: 'New Only' },
            { key: 'exited', label: 'Exits Only' },
          ] as dir (dir.key)}
            <button
              type="button"
              class="chip-btn"
              class:active={activityDir === dir.key}
              onclick={() => (activityDir = dir.key as ActivityDirection)}
            >
              {dir.label}
            </button>
          {/each}
        </div>

        <div class="bf-filter-group">
          {#each [
            { key: 'equity', label: 'Equity Only' },
            { key: 'all', label: 'All Legs' },
          ] as leg (leg.key)}
            <button
              type="button"
              class="chip-btn"
              class:active={activityLeg === leg.key}
              onclick={() => (activityLeg = leg.key as LegFilter)}
            >
              {leg.label}
            </button>
          {/each}

          <select
            class="input mono"
            style="height:26px;padding:0 8px;font-size:11.5px;width:auto"
            aria-label="Minimum transaction size"
            bind:value={minSize}
          >
            <option value="any">Any size</option>
            <option value="5m">≥ $5M Δ</option>
            <option value="25m">≥ $25M Δ</option>
            <option value="1pct">≥ 1% fund</option>
          </select>

          <input
            class="input"
            style="width:180px;padding:4px 8px;font-size:12px"
            placeholder="Search ticker or issuer…"
            bind:value={activityQuery}
          />
        </div>
      </div>

      <div class="bf-timeline">
        {#each timelineSections as sec (sec.quarter.period_of_report)}
          {@const q = sec.quarter}
          {@const isCollapsed = !!collapsedQuarters[q.period_of_report]}
          <section class="bf-quarter-section">
            <button
              type="button"
              class="bf-quarter-head"
              class:collapsed={isCollapsed}
              onclick={() => {
                collapsedQuarters = {
                  ...collapsedQuarters,
                  [q.period_of_report]: !isCollapsed,
                };
              }}
            >
              <div class="bf-quarter-title">
                <span class="bf-quarter-label">{formatQuarterLabel(q.period_of_report)}</span>
                <span class="dim mono" style="font-size:11.5px">
                  Period {q.period_of_report} · Filed {q.filing_date} · {fmtUsd(q.total_value_usd)}
                </span>
              </div>
              <div class="bf-quarter-counts">
                {#if q.prior_period_of_report}
                  {#if q.new_count > 0}
                    <span class="fund-action-pill new mono">+{q.new_count} NEW</span>
                  {/if}
                  {#if q.added_count > 0}
                    <span class="fund-action-pill added mono">+{q.added_count} ADD</span>
                  {/if}
                  {#if q.trimmed_count > 0}
                    <span class="fund-action-pill trimmed mono">-{q.trimmed_count} TRIM</span>
                  {/if}
                  {#if q.exited_count > 0}
                    <span class="fund-action-pill exited mono">{q.exited_count} EXIT</span>
                  {/if}
                {:else}
                  <span class="dim mono" style="font-size:11px">
                    Baseline quarter ({q.total_positions} positions)
                  </span>
                {/if}
                <span class="dim mono" style="font-size:11px;margin-left:4px">
                  {isCollapsed ? '▸' : '▾'} {sec.txs.length} shown
                </span>
              </div>
            </button>

            {#if !isCollapsed}
              {#if !q.prior_period_of_report}
                <div class="empty-state" style="padding:14px 16px;font-size:12.5px">
                  Oldest cached quarter — no prior quarter on file to compute QoQ buys/sells. Switch
                  to <strong>Full Holdings</strong> to inspect all {q.total_positions} positions.
                </div>
              {:else if sec.txs.length === 0}
                <div class="empty-state" style="padding:14px 16px;font-size:12.5px">
                  No quarterly transactions match the active filters.
                </div>
              {:else}
                <div style="overflow-x:auto">
                  <table class="data-table">
                    <thead>
                      <tr>
                        <th>Action</th>
                        <th>Ticker / Issuer</th>
                        <th>Leg</th>
                        <th class="num">Prior → Current Shares</th>
                        <th class="num">QoQ Δ ($)</th>
                        <th class="num">End Value</th>
                        <th class="num">% Fund</th>
                        <th class="num">Open</th>
                      </tr>
                    </thead>
                    <tbody>
                      {#each sec.txs as h (`${q.period_of_report}-${h.cusip}-${h.put_call}`)}
                        {@const inTome =
                          !!h.asset_id || (!!h.ticker && assetsByTicker.has(h.ticker.toUpperCase()))}
                        <tr>
                          <td style="white-space:nowrap">
                            <span class="fund-action-pill {h.action} mono">
                              {actionLabel(h.action, h.share_delta_pct)}
                            </span>
                          </td>
                          <td>
                            <div style="display:flex;align-items:center;gap:6px">
                              {#if h.ticker}
                                <strong class="mono">{h.ticker}</strong>
                                {#if inTome}
                                  <span class="scope-pill watch">IN TOME</span>
                                {/if}
                              {:else}
                                <span class="mono muted">{h.cusip}</span>
                              {/if}
                            </div>
                            <div
                              class="muted"
                              style="font-size:11.5px;max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap"
                              title={h.issuer_name}
                            >
                              {h.issuer_name}
                            </div>
                          </td>
                          <td>
                            <span class="leg-pill {h.put_call} mono">{legLabel(h.put_call)}</span>
                          </td>
                          <td class="num mono" style="white-space:nowrap">
                            <span class="muted">{fmtCompact(num(h.prior_shares))}</span>
                            <span class="dim"> → </span>
                            <span>{h.action === 'exited' ? '0' : fmtCompact(num(h.shares))}</span>
                          </td>
                          <td
                            class="num mono {num(h.value_delta_usd) > 0
                              ? 'up'
                              : num(h.value_delta_usd) < 0
                                ? 'down'
                                : 'dim'}"
                          >
                            {fmtSignedUsd(h.value_delta_usd)}
                          </td>
                          <td class="num mono">
                            {h.action === 'exited' ? '—' : fmtUsd(h.value_usd)}
                          </td>
                          <td class="num mono muted">
                            {h.action === 'exited'
                              ? '—'
                              : `${num(h.portfolio_weight_pct).toFixed(2)}%`}
                          </td>
                          <td class="num" style="white-space:nowrap">
                            {#if h.ticker}
                              {@const cleanTicker = h.ticker.trim().toUpperCase()}
                              <button
                                type="button"
                                class="btn btn-ghost"
                                style="padding:3px 7px;font-size:11.5px"
                                disabled={!!openingTicker}
                                onclick={() => h.ticker && openOrAddTicker(h.ticker, h.asset_id)}
                              >
                                {openingTicker === cleanTicker ? '…' : inTome ? 'Open' : '+ Open'}
                              </button>
                            {:else}
                              <span class="dim">—</span>
                            {/if}
                          </td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
            {/if}
          </section>
        {/each}
      </div>
    {/if}
  {/if}
</div>
