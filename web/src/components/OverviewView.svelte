<script lang="ts">
  import { api } from '../lib/api';
  import {
    assetSymbol,
    fmtMoney,
    fmtMoneyParts,
    fmtPct,
    fmtQty,
    num,
    signClass,
  } from '../lib/format';
  import { readStoredSize, saveStoredSize, startResizeDrag } from '../lib/resize';
  import type {
    Asset,
    Currency,
    PerformanceRange,
    PerformanceResponse,
    QuoteSummary,
    SnapshotPositionEntry,
    SnapshotResponse,
  } from '../lib/types';
  import AllocationChart from './AllocationChart.svelte';
  import EquityCurveChart from './EquityCurveChart.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    portfolioId: string | null;
    snapshot: SnapshotResponse | null;
    loading: boolean;
    error: string | null;
    quotesByAssetId: Record<string, QuoteSummary>;
    offline: boolean;
    theme: 'dark' | 'light';
    refreshTick: number;
    onOpenAsset: (asset: Asset) => void;
    onQuickTrade: (symbol: string, kind: 'buy' | 'sell' | 'dividend') => void;
    onNewTrade: () => void;
    onRetry: () => void;
  }

  let {
    portfolioId,
    snapshot,
    loading,
    error,
    quotesByAssetId,
    offline,
    theme,
    refreshTick,
    onOpenAsset,
    onQuickTrade,
    onNewTrade,
    onRetry,
  }: Props = $props();

  const DEFAULT_ALLOC_W = 370;
  const DEFAULT_MID_H = 310;
  let allocWidth = $state(readStoredSize('tome:allocWidth', DEFAULT_ALLOC_W, 240, 560));
  let midHeight = $state(readStoredSize('tome:overviewMidHeight', DEFAULT_MID_H, 230, 520));
  let draggingAlloc = $state(false);
  let draggingMid = $state(false);

  const VALID_RANGES: PerformanceRange[] = ['1m', '3m', '6m', 'ytd', '1y', 'all'];
  function readStoredPerfRange(): PerformanceRange {
    if (typeof localStorage === 'undefined') return '1y';
    const raw = localStorage.getItem('tome:perfRange') as PerformanceRange | null;
    return raw && VALID_RANGES.includes(raw) ? raw : '1y';
  }

  let perfRange = $state<PerformanceRange>(readStoredPerfRange());
  let performance = $state<PerformanceResponse | null>(null);
  let perfLoading = $state(false);
  let perfError = $state<string | null>(null);
  let perfRetryTick = $state(0);

  function selectPerfRange(r: PerformanceRange) {
    perfRange = r;
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem('tome:perfRange', r);
    }
  }

  $effect(() => {
    const pid = portfolioId;
    const range = perfRange;
    const isOffline = offline;
    const _tick = refreshTick + perfRetryTick;

    if (!pid) {
      performance = null;
      return;
    }

    let cancelled = false;

    async function loadPerformance() {
      perfError = null;
      let paintedFromCache = false;

      try {
        const cached = await api.getPerformance(pid!, { range, offline: true });
        if (!cancelled) {
          performance = cached;
          paintedFromCache = true;
        }
      } catch {
        // Cache miss before first daily fetch
      }

      if (isOffline) {
        if (!cancelled) perfLoading = false;
        return;
      }

      if (!paintedFromCache && !cancelled) {
        perfLoading = true;
      }

      try {
        const live = await api.getPerformance(pid!, { range, offline: false, ttlMins: 60 });
        if (!cancelled) {
          performance = live;
        }
      } catch (err) {
        if (!cancelled && !paintedFromCache) {
          perfError = err instanceof Error ? err.message : 'Failed to load performance history';
        }
      } finally {
        if (!cancelled) perfLoading = false;
      }
    }

    loadPerformance();
    return () => {
      cancelled = true;
    };
  });

  const baseCcy = $derived<Currency>(snapshot?.base_currency ?? 'USD');
  const positions = $derived<SnapshotPositionEntry[]>(snapshot?.positions ?? []);

  const sortedByWeight = $derived(
    [...positions].sort((a, b) => num(b.allocation_pct) - num(a.allocation_pct)),
  );

  const showMidCharts = $derived(
    positions.length > 0 || (performance !== null && performance.series.length > 0),
  );

  const totalUnrealPct = $derived.by(() => {
    if (!snapshot) return null;
    const cost = num(snapshot.total_cost_basis);
    if (cost <= 0) return null;
    return (num(snapshot.total_unrealized_pnl) / cost) * 100;
  });

  const totalReturnPct = $derived.by(() => {
    if (!snapshot) return null;
    const cost = num(snapshot.total_cost_basis);
    if (cost <= 0) return null;
    return (num(snapshot.total_return) / cost) * 100;
  });

  function avgCost(entry: SnapshotPositionEntry): number {
    const qty = num(entry.valuation.position.quantity);
    if (qty <= 0) return 0;
    return num(entry.valuation.position.cost_basis) / qty;
  }

  function posUnrealPct(entry: SnapshotPositionEntry): number | null {
    const basis = num(entry.valuation.position.cost_basis);
    if (basis <= 0) return null;
    return (num(entry.valuation.unrealized_pnl) / basis) * 100;
  }
</script>

<div class="view-scroll">
  {#if error}
    <div style="padding:14px">
      <div class="error-banner" style="display:flex;justify-content:space-between;align-items:center">
        <span>{error}</span>
        <button class="btn" onclick={onRetry}>Retry</button>
      </div>
    </div>
  {/if}

  <!-- TOP BALANCE SHEET LEDGER -->
  <section class="ledger-strip" aria-label="Portfolio summary">
    <div class="ledger-hero">
      <div class="ledger-hero-head">
        <h1 class="ledger-portfolio-name">
          {snapshot?.portfolio.name ?? 'Portfolio'}
        </h1>
        <span class="ccy-tag mono">{baseCcy}</span>
      </div>
      {#if snapshot}
        {@const parts = fmtMoneyParts(snapshot.total_market_value, baseCcy)}
        <div class="ledger-hero-row">
          <span class="ledger-val hero mono">
            {parts.whole}<span class="cents">{parts.frac}</span>
          </span>
          <span class="return-pill mono {signClass(snapshot.total_return)}">
            {fmtMoney(snapshot.total_return, baseCcy, { signed: true })}
            {#if totalReturnPct !== null}
              <span>({fmtPct(totalReturnPct)})</span>
            {/if}
          </span>
          <span class="ledger-sub">total return</span>
        </div>
      {:else}
        <span class="ledger-val hero mono muted">{loading ? 'Loading…' : '—'}</span>
      {/if}
    </div>

    <div class="ledger-metrics">
      <div class="ledger-cell">
        <span class="micro-label">Cost basis</span>
        {#if snapshot}
          {@const parts = fmtMoneyParts(snapshot.total_cost_basis, baseCcy)}
          <span class="ledger-val mono">{parts.whole}<span class="cents">{parts.frac}</span></span>
          <span class="ledger-sub">
            {positions.length} open position{positions.length === 1 ? '' : 's'}
          </span>
        {:else}
          <span class="ledger-val mono muted">—</span>
        {/if}
      </div>

      <div class="ledger-cell">
        <span class="micro-label">Unrealized P&amp;L</span>
        {#if snapshot}
          {@const parts = fmtMoneyParts(snapshot.total_unrealized_pnl, baseCcy, true)}
          <span class="ledger-val mono {signClass(snapshot.total_unrealized_pnl)}">
            {parts.whole}<span class="cents">{parts.frac}</span>
          </span>
          <span class="ledger-sub mono {signClass(totalUnrealPct)}">
            {totalUnrealPct !== null ? fmtPct(totalUnrealPct) : '—'}
          </span>
        {:else}
          <span class="ledger-val mono muted">—</span>
        {/if}
      </div>

      <div class="ledger-cell">
        <span class="micro-label">Realized P&amp;L</span>
        {#if snapshot}
          {@const parts = fmtMoneyParts(snapshot.total_realized_pnl, baseCcy, true)}
          <span class="ledger-val mono {signClass(snapshot.total_realized_pnl)}">
            {parts.whole}<span class="cents">{parts.frac}</span>
          </span>
          <span class="ledger-sub">Closed lots</span>
        {:else}
          <span class="ledger-val mono muted">—</span>
        {/if}
      </div>

      <div class="ledger-cell">
        <span class="micro-label">Net dividends</span>
        {#if snapshot}
          {@const parts = fmtMoneyParts(snapshot.total_net_dividends, baseCcy)}
          <span class="ledger-val mono">{parts.whole}<span class="cents">{parts.frac}</span></span>
          <span class="ledger-sub">
            After {fmtMoney(snapshot.total_dividend_tax, baseCcy)} tax
          </span>
        {:else}
          <span class="ledger-val mono muted">—</span>
        {/if}
      </div>
    </div>
  </section>

  <!-- MIDDLE EQUITY CURVE + INTERACTIVE ALLOCATION -->
  {#if showMidCharts}
    <div class="overview-mid" style="--alloc-w:{allocWidth}px;--mid-h:{midHeight}px">
      <EquityCurveChart
        {performance}
        range={perfRange}
        loading={perfLoading}
        error={perfError}
        {theme}
        baseCurrency={baseCcy}
        onSelectRange={selectPerfRange}
        onRetry={() => (perfRetryTick += 1)}
      />

      <div class="resize-x">
        <div
          class="resize-x-hit"
          class:dragging={draggingAlloc}
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize allocation pane"
          title="Drag to resize · Double-click to reset"
          onpointerdown={(e) =>
            startResizeDrag({
              event: e,
              axis: 'x',
              direction: -1,
              initial: allocWidth,
              min: 240,
              max: 560,
              storageKey: 'tome:allocWidth',
              onResize: (w) => (allocWidth = w),
              onDragging: (d) => (draggingAlloc = d),
            })}
          ondblclick={() => {
            allocWidth = DEFAULT_ALLOC_W;
            saveStoredSize('tome:allocWidth', DEFAULT_ALLOC_W);
          }}
        ></div>
      </div>

      <AllocationChart {positions} baseCurrency={baseCcy} {onOpenAsset} />
    </div>

    <div class="resize-y">
      <div
        class="resize-y-hit"
        class:dragging={draggingMid}
        role="separator"
        aria-orientation="horizontal"
        aria-label="Resize equity curve height"
        title="Drag to resize · Double-click to reset"
        onpointerdown={(e) =>
          startResizeDrag({
            event: e,
            axis: 'y',
            direction: 1,
            initial: midHeight,
            min: 230,
            max: 520,
            storageKey: 'tome:overviewMidHeight',
            onResize: (h) => (midHeight = h),
            onDragging: (d) => (draggingMid = d),
          })}
        ondblclick={() => {
          midHeight = DEFAULT_MID_H;
          saveStoredSize('tome:overviewMidHeight', DEFAULT_MID_H);
        }}
      ></div>
    </div>
  {/if}

  <!-- FULL-WIDTH HOLDINGS TABLE -->
  <div class="holdings-pane">
    <div class="pane-header">
      <div class="pane-head-left">
        <span class="pane-title">Holdings</span>
        <span class="count-pill mono">{positions.length}</span>
        {#if snapshot}
          <span class="dim mono pane-timestamp">
            Updated {new Date(snapshot.generated_at).toLocaleTimeString()}
          </span>
        {/if}
      </div>
      <button type="button" class="btn btn-sm" onclick={onNewTrade}>
        <Icon name="plus" size={13} />
        <span>Log trade</span>
      </button>
    </div>

    {#if positions.length === 0 && !loading}
      <div class="empty-state">
        <h2 class="empty-title">
          No open positions in {snapshot?.portfolio.name ?? 'this portfolio'}
        </h2>
        <p class="empty-desc">
          Log your first purchase to track multi-currency cost basis, P&amp;L, and allocation, or
          search any ticker above to open its chart and research workspace.
        </p>
        <button type="button" class="btn btn-primary" onclick={onNewTrade}>
          <Icon name="plus" size={13} />
          <span>Log first trade</span>
        </button>
      </div>
    {:else}
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Ticker</th>
              <th class="right">Price</th>
              <th class="right">Day %</th>
              <th class="right">Shares</th>
              <th class="right">Avg cost</th>
              <th class="right">Market value</th>
              <th class="right">Unrealized P&amp;L</th>
              <th class="right">Weight</th>
              <th class="right">Actions</th>
            </tr>
          </thead>
          <tbody>
            {#each sortedByWeight as entry (entry.asset.id)}
              {@const q = quotesByAssetId[entry.asset.id] ?? entry.quote}
              {@const sym = assetSymbol(entry.asset)}
              {@const foreign = entry.asset.currency !== baseCcy}
              {@const pct = posUnrealPct(entry)}
              {@const wt = num(entry.allocation_pct)}
              <tr class="clickable" onclick={() => onOpenAsset(entry.asset)}>
                <td>
                  <div class="ticker-cell">
                    <span class="ticker-sym mono">{sym}</span>
                    {#if foreign}
                      <span class="ccy-tag mono">{entry.asset.currency}</span>
                    {/if}
                    <span class="ticker-name">{entry.asset.name}</span>
                  </div>
                </td>
                <td class="right mono">
                  {fmtMoney(q?.price ?? entry.valuation.market_price, entry.asset.currency)}
                </td>
                <td class="right mono {signClass(q?.day_change_pct)}">
                  {q?.day_change_pct != null ? fmtPct(q.day_change_pct) : '—'}
                </td>
                <td class="right mono">{fmtQty(entry.valuation.position.quantity)}</td>
                <td class="right mono muted">{fmtMoney(avgCost(entry), entry.asset.currency)}</td>
                <td class="right mono">
                  <div class="dual-val">
                    <span>{fmtMoney(entry.valuation.market_value, entry.asset.currency)}</span>
                    {#if foreign}
                      <span class="dual-sub">
                        {fmtMoney(entry.valuation.base_market_value, baseCcy)}
                      </span>
                    {/if}
                  </div>
                </td>
                <td class="right mono {signClass(entry.valuation.unrealized_pnl)}">
                  {fmtMoney(entry.valuation.unrealized_pnl, entry.asset.currency, { signed: true })}
                  {#if pct !== null}
                    <span class="pct-inline">({fmtPct(pct)})</span>
                  {/if}
                </td>
                <td class="right mono muted">
                  <div class="weight-cell">
                    <span class="weight-track" aria-hidden="true">
                      <span class="weight-fill" style="width:{Math.min(100, Math.max(2, wt))}%"></span>
                    </span>
                    <span class="weight-num">{wt.toFixed(1)}%</span>
                  </div>
                </td>
                <!-- svelte-ignore a11y_click_events_have_key_events -->
                <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
                <td class="right" onclick={(e) => e.stopPropagation()}>
                  <span class="row-actions">
                    <button
                      type="button"
                      class="icon-btn sm"
                      title="Open {sym} workbench"
                      aria-label="Open {sym} workbench"
                      onclick={() => onOpenAsset(entry.asset)}
                    >
                      <Icon name="arrow-up-right" size={13} />
                    </button>
                    <button
                      type="button"
                      class="icon-btn sm"
                      title="Buy more {sym}"
                      aria-label="Buy more {sym}"
                      onclick={() => onQuickTrade(sym, 'buy')}
                    >
                      <Icon name="plus" size={13} />
                    </button>
                    <button
                      type="button"
                      class="icon-btn sm"
                      title="Sell {sym}"
                      aria-label="Sell {sym}"
                      onclick={() => onQuickTrade(sym, 'sell')}
                    >
                      <Icon name="minus" size={13} />
                    </button>
                  </span>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </div>
</div>
