<script lang="ts">
  import { assetSymbol, fmtMoney, fmtPct, num, signClass } from '../../lib/format';
  import { forensicsApi } from '../../lib/forensicsApi';
  import type { CalibrationScorecardResponse } from '../../lib/forensicsTypes';
  import { researchApi } from '../../lib/researchApi';
  import type {
    ResearchOverviewRow,
    ThesisStance,
    TickerNavTarget,
    WatchlistSummary,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';
  import type { HubTab } from '../../lib/commandPalette';
  import AlertsInbox from './AlertsInbox.svelte';
  import BiotechMatrix from './BiotechMatrix.svelte';
  import CatalystCalendar from './CatalystCalendar.svelte';
  import DiscoveryRadar from './DiscoveryRadar.svelte';
  import HedgeFundsView from './HedgeFundsView.svelte';
  import TargetHubView from './TargetHubView.svelte';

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

  // Phase 8C: Quiet Calibration Scorecard trigger/popover
  let calibration = $state<CalibrationScorecardResponse | null>(null);
  let calOpen = $state(false);
  let calLoading = $state(false);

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
    calLoading = true;
    forensicsApi
      .getCalibrationScorecard()
      .then((sc) => {
        if (!cancelled) calibration = sc;
      })
      .catch(() => {
        if (!cancelled) calibration = null;
      })
      .finally(() => {
        if (!cancelled) calLoading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  function fmtBrier(val: string | null): string {
    if (val === null || val === undefined || val === '') return '—';
    const n = Number(val);
    return Number.isFinite(n) ? n.toFixed(3) : val;
  }

  function fmtSkillDelta(val: string | null): string {
    if (val === null || val === undefined || val === '') return '—';
    const n = Number(val);
    if (!Number.isFinite(n)) return val;
    return `${n >= 0 ? '+' : ''}${n.toFixed(3)}`;
  }

  function skillDeltaClass(val: string | null): string {
    if (!val) return '';
    const n = Number(val);
    if (!Number.isFinite(n) || n === 0) return '';
    return n > 0 ? 'up' : 'down';
  }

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

<svelte:window
  onkeydown={(e) => {
    if (calOpen && e.key === 'Escape') {
      calOpen = false;
    }
  }}
/>

<div class="hub-wrap">
  <header class="hub-header">
    <div class="fr-hub-title-row">
      <h1 class="hub-title">Research Hub</h1>
      <div class="fr-cal-anchor">
        <button
          type="button"
          class="btn btn-ghost sm fr-cal-trigger"
          class:open={calOpen}
          aria-expanded={calOpen}
          onclick={() => (calOpen = !calOpen)}
        >
          <span>Calibration</span>
          <span class="fr-num">
            {#if calLoading && !calibration}
              …
            {:else if calibration}
              {calibration.total_resolved} / {calibration.min_required_n} resolved
            {:else}
              0 / 10 resolved
            {/if}
          </span>
        </button>

        {#if calOpen}
          <div class="fr-cal-popover" role="dialog" aria-label="PoS Brier Calibration Scorecard">
            <div class="fr-cal-head">
              <div>
                <span class="micro-label">PoS Brier Calibration</span>
                <div class="field-hint" style="margin-top:2px">
                  {#if calibration?.is_unlocked}
                    Lower Brier is better · Positive skill delta means Evidence PoS beats Manual.
                  {:else}
                    Quiet until {calibration?.min_required_n ?? 10} resolved catalysts ({calibration?.total_resolved ?? 0}/{calibration?.min_required_n ?? 10}).
                  {/if}
                </div>
              </div>
              <button
                type="button"
                class="icon-btn sm"
                aria-label="Close calibration popover"
                onclick={() => (calOpen = false)}
              >
                ×
              </button>
            </div>

            {#if calibration && calibration.buckets.length > 0}
              <table class="fr-cal-table">
                <thead>
                  <tr>
                    <th>Bucket</th>
                    <th class="num">N</th>
                    <th class="num">Manual</th>
                    <th class="num">Evidence</th>
                    <th class="num">Skill Δ</th>
                  </tr>
                </thead>
                <tbody>
                  {#each calibration.buckets as b (b.bucket)}
                    <tr>
                      <td>{b.label}</td>
                      <td class="num">{b.resolved_count}</td>
                      <td class="num">{b.is_unlocked ? fmtBrier(b.manual_brier) : '—'}</td>
                      <td class="num">{b.is_unlocked ? fmtBrier(b.evidence_brier) : '—'}</td>
                      <td class="num {b.is_unlocked ? skillDeltaClass(b.skill_delta) : 'dim'}">
                        {b.is_unlocked ? fmtSkillDelta(b.skill_delta) : 'n < 10'}
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {:else}
              <div class="dim" style="font-size:12px">
                No resolved catalyst outcomes recorded yet.
              </div>
            {/if}
          </div>
        {/if}
      </div>
    </div>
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
        aria-selected={hubTab === 'discover'}
        class="hub-tab"
        class:active={hubTab === 'discover'}
        onclick={() => selectHubTab('discover')}
      >
        Discovery Radar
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
  {:else if hubTab === 'discover'}
    <DiscoveryRadar
      {refreshTick}
      {watchlists}
      {activeWatchlistId}
      {onOpenAsset}
      {onToast}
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
