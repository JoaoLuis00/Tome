<script lang="ts">
  import { assetSymbol, fmtMoney, fmtPct, num, signClass } from '../../lib/format';
  import { researchApi } from '../../lib/researchApi';
  import type {
    ResearchOverviewRow,
    ThesisStance,
    TickerNavTarget,
    WatchlistSummary,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';
  import AlertsInbox from './AlertsInbox.svelte';
  import BiotechMatrix from './BiotechMatrix.svelte';
  import CatalystCalendar from './CatalystCalendar.svelte';
  import HedgeFundsView from './HedgeFundsView.svelte';
  import TargetHubView from './TargetHubView.svelte';

  type HubTab = 'matrix' | 'targets' | 'catalysts' | 'funds' | 'alerts' | 'coverage';

  interface Props {
    refreshTick: number;
    initialTab?: HubTab;
    initialCatalystId?: string | null;
    initialFundId?: string | null;
    navTick?: number;
    unreadAlerts?: number;
    activePortfolioName?: string;
    activePortfolioAssetIds?: string[];
    activePortfolioLoading?: boolean;
    watchlists?: WatchlistSummary[];
    activeWatchlistId?: string | null;
    onTabChange?: (tab: HubTab) => void;
    onCatalystNavConsumed?: () => void;
    onFundNavConsumed?: () => void;
    onOpenSettings?: () => void;
    onOpenAsset: (asset: Asset, target?: TickerNavTarget) => void;
    onOpenAssetById?: (assetId: string, target?: TickerNavTarget) => void;
    onOpenFund?: (fundId: string) => void;
    onUnreadChange?: (count: number) => void;
    onToast?: (msg: string) => void;
  }

  let {
    refreshTick,
    initialTab = 'matrix',
    initialCatalystId = null,
    initialFundId = null,
    navTick = 0,
    unreadAlerts = 0,
    activePortfolioName = 'Portfolio',
    activePortfolioAssetIds = [],
    activePortfolioLoading = false,
    watchlists = [],
    activeWatchlistId = null,
    onTabChange,
    onCatalystNavConsumed,
    onFundNavConsumed,
    onOpenSettings,
    onOpenAsset,
    onOpenAssetById,
    onOpenFund,
    onUnreadChange,
    onToast,
  }: Props = $props();

  let hubTab = $state<HubTab>('matrix');

  function selectHubTab(t: HubTab) {
    hubTab = t;
    onTabChange?.(t);
  }

  $effect(() => {
    const _n = navTick;
    if (initialTab) {
      hubTab = initialTab;
    }
  });
  let rows = $state<ResearchOverviewRow[]>([]);
  let loading = $state(true);
  let error = $state<string | null>(null);

  $effect(() => {
    const _tick = refreshTick;
    let cancelled = false;
    loading = true;
    error = null;
    researchApi
      .getResearchOverview()
      .then((data) => {
        if (!cancelled) rows = data;
      })
      .catch((err) => {
        if (!cancelled) {
          error = err instanceof Error ? err.message : 'Failed to load Research Hub';
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  function stanceClass(stance?: ThesisStance | null): string {
    if (stance === 'bullish') return 'bullish';
    if (stance === 'bearish') return 'bearish';
    if (stance === 'neutral') return 'neutral';
    return '';
  }

  function calcUpside(target?: string | null, price?: string | null): number | null {
    if (!target || !price) return null;
    const t = num(target);
    const p = num(price);
    if (t <= 0 || p <= 0) return null;
    return ((t - p) / p) * 100;
  }
</script>

<div class="hub-wrap">
  <header class="hub-header">
    <h1 class="hub-title">Research Hub</h1>
    <div class="hub-tabs" role="tablist" aria-label="Research Hub sections">
      <button
        type="button"
        role="tab"
        aria-selected={hubTab === 'matrix'}
        class="hub-tab"
        class:active={hubTab === 'matrix'}
        onclick={() => selectHubTab('matrix')}
      >
        Biotech Matrix
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={hubTab === 'targets'}
        class="hub-tab"
        class:active={hubTab === 'targets'}
        onclick={() => selectHubTab('targets')}
      >
        Targets &amp; Pathways
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={hubTab === 'catalysts'}
        class="hub-tab"
        class:active={hubTab === 'catalysts'}
        onclick={() => selectHubTab('catalysts')}
      >
        Catalyst Calendar
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={hubTab === 'funds'}
        class="hub-tab"
        class:active={hubTab === 'funds'}
        onclick={() => selectHubTab('funds')}
      >
        Hedge Funds (13F)
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={hubTab === 'alerts'}
        class="hub-tab"
        class:active={hubTab === 'alerts'}
        onclick={() => selectHubTab('alerts')}
      >
        <span>Alerts</span>
        {#if unreadAlerts > 0}
          <span class="unread-badge mono">{unreadAlerts}</span>
        {/if}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={hubTab === 'coverage'}
        class="hub-tab"
        class:active={hubTab === 'coverage'}
        onclick={() => selectHubTab('coverage')}
      >
        <span>Theses &amp; Coverage</span>
        <span class="hub-tab-count mono">{rows.length}</span>
      </button>
    </div>
  </header>

  {#if hubTab === 'matrix'}
    <BiotechMatrix
      {refreshTick}
      {activePortfolioName}
      {activePortfolioAssetIds}
      {activePortfolioLoading}
      {watchlists}
      {activeWatchlistId}
      {onOpenAsset}
    />
  {:else if hubTab === 'targets'}
    <TargetHubView
      {refreshTick}
      onOpenAssetById={(id, target) => onOpenAssetById?.(id, target)}
      {onToast}
    />
  {:else if hubTab === 'catalysts'}
    <CatalystCalendar
      {refreshTick}
      {initialCatalystId}
      {navTick}
      {onOpenAsset}
      {onCatalystNavConsumed}
      {onToast}
    />
  {:else if hubTab === 'funds'}
    <HedgeFundsView
      {refreshTick}
      {initialFundId}
      {navTick}
      {onOpenAsset}
      {onOpenSettings}
      {onFundNavConsumed}
      {onToast}
    />
  {:else if hubTab === 'alerts'}
    <AlertsInbox
      {refreshTick}
      onOpenAssetById={(id, target) => onOpenAssetById?.(id, target)}
      onOpenFund={(fundId) => onOpenFund?.(fundId)}
      {onUnreadChange}
      {onToast}
    />
  {:else}
    <!-- Active 6A Coverage Table -->
    <section class="res-card">
    <div class="res-card-head">
      <span class="micro-label">Active Research Coverage &amp; Theses</span>
      {#if loading}
        <span class="dim" style="font-size:12px">Loading…</span>
      {/if}
    </div>

    {#if error}
      <div class="form-error">{error}</div>
    {:else if !loading && rows.length === 0}
      <div class="empty-state" style="padding:24px">
        <div style="color:var(--fg);font-weight:500">No ticker research logged yet</div>
        <div style="font-size:13px">
          Open any ticker tab and switch to <strong>Research</strong> mode to write a Living Thesis,
          log Journal entries, or track Wall Street bank targets.
        </div>
      </div>
    {:else if rows.length > 0}
      <div style="overflow-x:auto">
        <table class="data-table">
          <thead>
            <tr>
              <th>Ticker</th>
              <th>Stance</th>
              <th>Conviction</th>
              <th class="num">Price</th>
              <th class="num">Fair Value</th>
              <th class="num">Street Mean</th>
              <th class="num">Notes</th>
              <th class="num">Bank PTs</th>
              <th class="num">Updated</th>
            </tr>
          </thead>
          <tbody>
            {#each rows as row (row.asset.id)}
              {@const price = row.quote?.price ?? null}
              {@const fvUp = calcUpside(row.thesis?.fair_value, price)}
              {@const streetUp = calcUpside(row.fundamentals?.target_mean, price)}
              <tr
                style="cursor:pointer"
                onclick={() => onOpenAsset(row.asset)}
                title="Open {assetSymbol(row.asset)}"
              >
                <td>
                  <strong class="mono">{assetSymbol(row.asset)}</strong>
                  <span class="muted" style="margin-left:6px;font-size:12px">
                    {row.asset.name}
                  </span>
                </td>
                <td>
                  {#if row.thesis}
                    <span class="consensus-pill {stanceClass(row.thesis.stance)}">
                      {row.thesis.stance}
                    </span>
                  {:else}
                    <span class="dim">—</span>
                  {/if}
                </td>
                <td style="text-transform:capitalize">
                  {row.thesis ? row.thesis.conviction : '—'}
                </td>
                <td class="num mono">
                  {price ? fmtMoney(price, row.asset.currency) : '—'}
                </td>
                <td class="num mono">
                  {#if row.thesis?.fair_value}
                    {fmtMoney(row.thesis.fair_value, row.asset.currency)}
                    {#if fvUp !== null}
                      <span class={signClass(fvUp)} style="margin-left:4px;font-size:11.5px">
                        ({fmtPct(fvUp)})
                      </span>
                    {/if}
                  {:else}
                    <span class="dim">—</span>
                  {/if}
                </td>
                <td class="num mono">
                  {#if row.fundamentals?.target_mean}
                    {fmtMoney(row.fundamentals.target_mean, row.asset.currency)}
                    {#if streetUp !== null}
                      <span class={signClass(streetUp)} style="margin-left:4px;font-size:11.5px">
                        ({fmtPct(streetUp)})
                      </span>
                    {/if}
                  {:else}
                    <span class="dim">—</span>
                  {/if}
                </td>
                <td class="num mono">{row.note_count}</td>
                <td class="num mono">{row.analyst_rating_count}</td>
                <td class="num mono muted">
                  {row.thesis ? row.thesis.updated_at.slice(0, 10) : '—'}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </section>
  {/if}
</div>
