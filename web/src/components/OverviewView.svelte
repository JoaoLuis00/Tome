<script lang="ts">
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
    QuoteSummary,
    SnapshotPositionEntry,
    SnapshotResponse,
  } from '../lib/types';

  interface Props {
    snapshot: SnapshotResponse | null;
    loading: boolean;
    error: string | null;
    quotesByAssetId: Record<string, QuoteSummary>;
    onOpenAsset: (asset: Asset) => void;
    onQuickTrade: (symbol: string, kind: 'buy' | 'sell' | 'dividend') => void;
    onNewTrade: () => void;
    onRetry: () => void;
  }

  let {
    snapshot,
    loading,
    error,
    quotesByAssetId,
    onOpenAsset,
    onQuickTrade,
    onNewTrade,
    onRetry,
  }: Props = $props();

  const DEFAULT_ALLOC_W = 370;
  let allocWidth = $state(readStoredSize('tome:allocWidth', DEFAULT_ALLOC_W, 240, 560));
  let draggingAlloc = $state(false);

  const SEG_COLORS = [
    'var(--seg-1)',
    'var(--seg-2)',
    'var(--seg-3)',
    'var(--seg-4)',
    'var(--seg-5)',
    'var(--seg-6)',
  ];

  const baseCcy = $derived<Currency>(snapshot?.base_currency ?? 'USD');
  const positions = $derived<SnapshotPositionEntry[]>(snapshot?.positions ?? []);

  const sortedByWeight = $derived(
    [...positions].sort((a, b) => num(b.allocation_pct) - num(a.allocation_pct)),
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

  <!-- TOP KPI LEDGER STRIP -->
  <div class="ledger-strip">
    <div class="ledger-cell">
      <span class="micro-label">Net Worth ({baseCcy})</span>
      {#if snapshot}
        {@const parts = fmtMoneyParts(snapshot.total_market_value, baseCcy)}
        <span class="ledger-val hero mono">
          {parts.whole}<span class="cents">{parts.frac}</span>
        </span>
        <span class="ledger-sub mono {signClass(snapshot.total_return)}">
          {fmtMoney(snapshot.total_return, baseCcy, { signed: true })}
          {#if totalReturnPct !== null}
            ({fmtPct(totalReturnPct)})
          {/if}
          total return
        </span>
      {:else}
        <span class="ledger-val hero mono muted">{loading ? 'Loading…' : '—'}</span>
        <span class="ledger-sub">&nbsp;</span>
      {/if}
    </div>

    <div class="ledger-cell">
      <span class="micro-label">Cost Basis</span>
      {#if snapshot}
        {@const parts = fmtMoneyParts(snapshot.total_cost_basis, baseCcy)}
        <span class="ledger-val mono">{parts.whole}<span class="cents">{parts.frac}</span></span>
        <span class="ledger-sub">{positions.length} open position{positions.length === 1 ? '' : 's'}</span>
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
      <span class="micro-label">Net Dividends</span>
      {#if snapshot}
        {@const parts = fmtMoneyParts(snapshot.total_net_dividends, baseCcy)}
        <span class="ledger-val mono">{parts.whole}<span class="cents">{parts.frac}</span></span>
        <span class="ledger-sub">After tax ({fmtMoney(snapshot.total_dividend_tax, baseCcy)})</span>
      {:else}
        <span class="ledger-val mono muted">—</span>
      {/if}
    </div>
  </div>

  <!-- MIDDLE SUMMARY + ALLOCATION SPLIT -->
  {#if positions.length > 0}
    <div class="overview-mid" style="--alloc-w:{allocWidth}px">
      <div class="pane">
        <div class="pane-header">
          <span class="micro-label">Position Performance ({baseCcy})</span>
          <span class="dim mono" style="font-size:12px">
            Click any position to open full candlestick TA tab
          </span>
        </div>
        <div style="flex:1;padding:14px 16px;overflow-y:auto;display:flex;flex-direction:column;gap:9px">
          {#each sortedByWeight as entry (entry.asset.id)}
            {@const pct = posUnrealPct(entry) ?? 0}
            {@const width = Math.min(100, Math.max(4, Math.abs(pct) * 2))}
            <div
              class="perf-row"
              role="button"
              tabindex="0"
              onclick={() => onOpenAsset(entry.asset)}
              onkeydown={(e) => e.key === 'Enter' && onOpenAsset(entry.asset)}
            >
              <span class="mono" style="font-weight:600;font-size:13.5px">
                {assetSymbol(entry.asset)}
              </span>
              <div style="height:7px;background:var(--bg-subtle);position:relative;overflow:hidden">
                <div
                  style="height:100%;width:{width}%;background:{pct > 0 ? 'var(--up)' : pct < 0 ? 'var(--down)' : 'var(--border-strong)'}"
                ></div>
              </div>
              <span class="mono right {signClass(entry.valuation.base_unrealized_pnl)}" style="font-size:13px">
                {fmtMoney(entry.valuation.base_unrealized_pnl, baseCcy, { signed: true })}
              </span>
              <span class="mono right {signClass(pct)}" style="font-size:13px">
                {fmtPct(pct)}
              </span>
            </div>
          {/each}
        </div>
      </div>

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

      <div class="pane alloc-pane">
        <div class="pane-header">
          <span class="micro-label">Allocation</span>
          <span class="micro-label mono">100.0%</span>
        </div>
        <div class="alloc-body">
          <div class="seg-bar">
            {#each sortedByWeight as entry, idx (entry.asset.id)}
              <span
                style="width:{entry.allocation_pct}%;background:{SEG_COLORS[idx % SEG_COLORS.length]}"
                title="{assetSymbol(entry.asset)} ({entry.allocation_pct}%)"
              ></span>
            {/each}
          </div>
          <div class="alloc-list">
            {#each sortedByWeight as entry, idx (entry.asset.id)}
              <div
                class="alloc-row"
                role="button"
                tabindex="0"
                onclick={() => onOpenAsset(entry.asset)}
                onkeydown={(e) => e.key === 'Enter' && onOpenAsset(entry.asset)}
              >
                <span class="swatch" style="background:{SEG_COLORS[idx % SEG_COLORS.length]}"></span>
                <span class="mono" style="font-weight:500">{assetSymbol(entry.asset)}</span>
                <span class="ccy-tag mono">{entry.asset.currency}</span>
                <span class="mono right">{num(entry.allocation_pct).toFixed(1)}%</span>
              </div>
            {/each}
          </div>
        </div>
      </div>
    </div>
  {/if}

  <!-- FULL-WIDTH HOLDINGS TABLE -->
  <div class="holdings-pane">
    <div class="pane-header">
      <div style="display:flex;align-items:center;gap:12px">
        <span class="micro-label">Holdings ({positions.length})</span>
        {#if snapshot}
          <span class="dim mono" style="font-size:12px">
            Updated {new Date(snapshot.generated_at).toLocaleTimeString()}
          </span>
        {/if}
      </div>
      <button class="btn" onclick={onNewTrade}>+ Add Stock / Trade</button>
    </div>

    {#if positions.length === 0 && !loading}
      <div class="empty-state">
        <div style="font-size:16px;color:var(--fg);font-weight:500">
          No open positions in {snapshot?.portfolio.name ?? 'this portfolio'}
        </div>
        <div style="max-width:420px;font-size:13.5px">
          Log your first Buy trade to track multi-currency cost basis, P&amp;L, and allocation, or
          search any ticker in the top bar to open a live candlestick chart.
        </div>
        <button class="btn btn-primary" onclick={onNewTrade}>+ Log First Trade</button>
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
              <th class="right">Avg Cost</th>
              <th class="right">Market Value</th>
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
                    <span style="opacity:0.78;font-size:12px"> ({fmtPct(pct)})</span>
                  {/if}
                </td>
                <td class="right mono muted">{num(entry.allocation_pct).toFixed(1)}%</td>
                <!-- svelte-ignore a11y_click_events_have_key_events -->
                <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
                <td class="right" onclick={(e) => e.stopPropagation()}>
                  <span class="row-actions">
                    <button
                      class="icon-btn sm"
                      title="Open in TA tab"
                      onclick={() => onOpenAsset(entry.asset)}
                    >
                      ↗
                    </button>
                    <button
                      class="icon-btn sm"
                      title="Buy more"
                      onclick={() => onQuickTrade(sym, 'buy')}
                    >
                      +
                    </button>
                    <button
                      class="icon-btn sm"
                      title="Sell"
                      onclick={() => onQuickTrade(sym, 'sell')}
                    >
                      −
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
