<script lang="ts">
  import { researchApi } from '../../lib/researchApi';
  import type {
    DiscoveryCandidate,
    DiscoveryFeedKind,
    DiscoveryRadarResponse,
    DiscoveryStateKind,
    QuickScreenResponse,
    RuleStatus,
    TickerNavTarget,
    WatchlistSummary,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';
  import TickerScorecardPanel from '../research/TickerScorecardPanel.svelte';

  interface Props {
    refreshTick: number;
    watchlists?: WatchlistSummary[];
    activeWatchlistId?: string | null;
    onOpenAsset: (asset: Asset, target?: TickerNavTarget) => void;
    onToast?: (msg: string) => void;
  }

  let {
    refreshTick,
    watchlists = [],
    activeWatchlistId = null,
    onOpenAsset,
    onToast,
  }: Props = $props();

  type FeedFilter = DiscoveryFeedKind | 'all';
  type WindowFilter = 'all' | '30d' | '90d' | '180d' | '365d';

  let radar = $state<DiscoveryRadarResponse | null>(null);
  let loading = $state(true);
  let syncing = $state(false);
  let error = $state<string | null>(null);
  let syncWarnings = $state<string[]>([]);
  let feedFilter = $state<FeedFilter>('all');
  let windowFilter = $state<WindowFilter>('all');
  let publicOnly = $state(false);
  let includeHidden = $state(false);

  // Quick Screen drawer state
  let quickScreenKey = $state<string | null>(null);
  let quickScreenCandidate = $state<DiscoveryCandidate | null>(null);
  let quickScreenResult = $state<QuickScreenResponse | null>(null);
  let quickScreenError = $state<string | null>(null);
  let quickScreening = $state(false);
  let busyStateKey = $state<string | null>(null);

  let loadSeq = 0;
  let quickScreenSeq = 0;

  const targetWatchlistId = $derived(activeWatchlistId ?? watchlists[0]?.id ?? undefined);

  async function loadRadar(showSpinner = true) {
    const seq = ++loadSeq;
    if (showSpinner) loading = true;
    error = null;
    try {
      const res = await researchApi.getDiscoveryRadar({
        feed: feedFilter,
        window: windowFilter,
        publicOnly,
        includeHidden,
      });
      if (seq !== loadSeq) return;
      radar = res;
    } catch (err) {
      if (seq !== loadSeq) return;
      error = err instanceof Error ? err.message : 'Failed to load Discovery Radar';
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  $effect(() => {
    const _tick = refreshTick;
    const _feed = feedFilter;
    const _win = windowFilter;
    const _pub = publicOnly;
    const _hidden = includeHidden;
    void loadRadar(true);
  });

  async function handleSyncFeeds() {
    const seq = ++loadSeq;
    syncing = true;
    syncWarnings = [];
    error = null;
    try {
      const res = await researchApi.syncDiscoveryFeeds();
      if (seq !== loadSeq) return;
      syncWarnings = res.warnings;
      if (feedFilter === 'all' && windowFilter === 'all' && !publicOnly && !includeHidden) {
        radar = res.radar;
      } else {
        const filtered = await researchApi.getDiscoveryRadar({
          feed: feedFilter,
          window: windowFilter,
          publicOnly,
          includeHidden,
        });
        if (seq !== loadSeq) return;
        radar = filtered;
      }
      const pdufaPart =
        res.synced_pdufa_count && res.synced_pdufa_count > 0
          ? ` · ${res.synced_pdufa_count} PDUFAs`
          : '';
      onToast?.(
        `Synced ${res.synced_13dg_count} new 13D/13G filings · ${res.synced_trials_count} trial inflections${pdufaPart}`,
      );
    } catch (err) {
      if (seq !== loadSeq) return;
      const msg = err instanceof Error ? err.message : 'Failed to sync discovery feeds';
      error = msg;
      onToast?.(msg);
    } finally {
      syncing = false;
    }
  }

  async function handleQuickScreen(cand: DiscoveryCandidate) {
    if (!cand.ticker) {
      onToast?.(`No public ticker resolved yet for ${cand.name}`);
      return;
    }
    const seq = ++quickScreenSeq;
    const key = cand.candidate_key;
    quickScreenKey = key;
    quickScreenCandidate = cand;
    quickScreenResult = null;
    quickScreenError = null;
    quickScreening = true;

    const firstNct = cand.trial_inflection?.trials[0]?.nct_id;
    try {
      const res = await researchApi.quickScreenCandidate({
        ticker: cand.ticker,
        asset_id: cand.asset_id ?? undefined,
        watchlist_id: targetWatchlistId,
        sponsor_name: cand.name,
        nct_id: firstNct,
      });
      if (seq !== quickScreenSeq || quickScreenKey !== key) return;
      quickScreenResult = res;
      onToast?.(`Screened ${cand.ticker} and staged to ${res.watchlist_name}`);
      void loadRadar(false);
    } catch (err) {
      if (seq !== quickScreenSeq || quickScreenKey !== key) return;
      quickScreenError = err instanceof Error ? err.message : 'Quick Screen failed';
    } finally {
      if (seq === quickScreenSeq && quickScreenKey === key) {
        quickScreening = false;
      }
    }
  }

  async function handleSetState(cand: DiscoveryCandidate, kind: DiscoveryStateKind) {
    busyStateKey = cand.candidate_key;
    try {
      await researchApi.setDiscoveryState(cand.candidate_key, {
        state: kind,
        snooze_days: kind === 'snoozed' ? 30 : undefined,
        ticker: cand.ticker ?? undefined,
        reason: kind === 'snoozed' ? 'Snoozed 30d from Discovery Radar' : 'Dismissed from Discovery Radar',
      });
      onToast?.(
        kind === 'snoozed'
          ? `Snoozed ${cand.ticker ?? cand.name} for 30 days`
          : `Dismissed ${cand.ticker ?? cand.name}`,
      );
      if (quickScreenCandidate?.candidate_key === cand.candidate_key) {
        closeQuickScreen();
      }
      await loadRadar(false);
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to update candidate state');
    } finally {
      busyStateKey = null;
    }
  }

  async function handleRestore(cand: DiscoveryCandidate) {
    busyStateKey = cand.candidate_key;
    try {
      await researchApi.clearDiscoveryState(cand.candidate_key);
      onToast?.(`Restored ${cand.ticker ?? cand.name}`);
      await loadRadar(false);
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to restore candidate');
    } finally {
      busyStateKey = null;
    }
  }

  function closeQuickScreen() {
    quickScreenSeq += 1;
    quickScreening = false;
    quickScreenKey = null;
    quickScreenCandidate = null;
    quickScreenResult = null;
    quickScreenError = null;
  }

  function feedLabel(feed: DiscoveryFeedKind): string {
    switch (feed) {
      case 'conviction_cluster':
        return '13F Conviction';
      case 'schedule_13dg':
        return '13G/13D >5%';
      case 'trial_inflection':
        return 'Trial Inflection';
      case 'fda_pdufa':
        return 'FDA PDUFA';
      case 'specialist_dislocation':
        return 'Dislocation';
    }
  }

  function feedClass(feed: DiscoveryFeedKind): string {
    switch (feed) {
      case 'conviction_cluster':
        return 'feed-13f';
      case 'schedule_13dg':
        return 'feed-13dg';
      case 'trial_inflection':
        return 'feed-trial';
      case 'fda_pdufa':
        return 'feed-pdufa';
      case 'specialist_dislocation':
        return 'feed-disloc';
    }
  }

  function dotClass(status: RuleStatus): string {
    switch (status) {
      case 'pass':
        return 'dot-pass';
      case 'watch':
        return 'dot-watch';
      case 'fail':
        return 'dot-fail';
      default:
        return 'dot-none';
    }
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && quickScreenKey) {
      closeQuickScreen();
    }
  }}
/>

<div class="dr-wrap">
  <section class="res-card dr-header-card">
    <div class="dr-top-row">
      <div>
        <div class="dr-title-row">
          <span class="micro-label">Opportunity Discovery Radar</span>
          {#if radar}
            <span class="dr-meta mono">As of {radar.as_of}</span>
            {#if radar.last_13dg_sync_at}
              <span class="dr-meta">13G/13D: {radar.last_13dg_sync_at.slice(0, 10)}</span>
            {/if}
            {#if radar.last_trials_sync_at}
              <span class="dr-meta">Trials: {radar.last_trials_sync_at.slice(0, 10)}</span>
            {/if}
          {/if}
        </div>
        <p class="dr-sub">
          High-signal unheld &amp; watchlisted biotech setups across specialist 13F clusters,
          &gt;5% 13D/13G stakes, Phase 2b/3 trial inflections, and zero-distress dislocations.
        </p>
      </div>
      <div class="dr-actions">
        <select
          class="input mono dr-window-select"
          aria-label="Catalyst date window"
          bind:value={windowFilter}
        >
          <option value="all">Any window</option>
          <option value="30d">Next 30d</option>
          <option value="90d">Next 90d</option>
          <option value="180d">Next 180d</option>
          <option value="365d">Next 12m</option>
        </select>
        <label class="dr-toggle">
          <input type="checkbox" bind:checked={publicOnly} />
          <span>Public only</span>
        </label>
        <label class="dr-toggle">
          <input type="checkbox" bind:checked={includeHidden} />
          <span>Show Hidden ({radar?.counts.hidden_count ?? 0})</span>
        </label>
        <button
          type="button"
          class="btn btn-primary sm"
          disabled={syncing}
          onclick={handleSyncFeeds}
        >
          {syncing ? 'Syncing Feeds…' : 'Sync Live 13G/13D, Trials & PDUFAs'}
        </button>
      </div>
    </div>

    <div class="dr-filter-bar" role="tablist" aria-label="Discovery feeds">
      <button
        type="button"
        role="tab"
        aria-selected={feedFilter === 'all'}
        class="dr-pill"
        class:active={feedFilter === 'all'}
        onclick={() => (feedFilter = 'all')}
      >
        <span>All Feeds</span>
        <span class="mono">{radar?.counts.total ?? 0}</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={feedFilter === 'conviction_cluster'}
        class="dr-pill"
        class:active={feedFilter === 'conviction_cluster'}
        onclick={() => (feedFilter = 'conviction_cluster')}
      >
        <span>13F Conviction</span>
        <span class="mono">{radar?.counts.conviction_cluster ?? 0}</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={feedFilter === 'schedule_13dg'}
        class="dr-pill"
        class:active={feedFilter === 'schedule_13dg'}
        onclick={() => (feedFilter = 'schedule_13dg')}
      >
        <span>13G/13D &gt;5%</span>
        <span class="mono">{radar?.counts.schedule_13dg ?? 0}</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={feedFilter === 'trial_inflection'}
        class="dr-pill"
        class:active={feedFilter === 'trial_inflection'}
        onclick={() => (feedFilter = 'trial_inflection')}
      >
        <span>Trial Inflections</span>
        <span class="mono">{radar?.counts.trial_inflection ?? 0}</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={feedFilter === 'fda_pdufa'}
        class="dr-pill"
        class:active={feedFilter === 'fda_pdufa'}
        onclick={() => (feedFilter = 'fda_pdufa')}
      >
        <span>FDA PDUFA</span>
        <span class="mono">{radar?.counts.fda_pdufa ?? 0}</span>
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={feedFilter === 'specialist_dislocation'}
        class="dr-pill"
        class:active={feedFilter === 'specialist_dislocation'}
        onclick={() => (feedFilter = 'specialist_dislocation')}
      >
        <span>Dislocations</span>
        <span class="mono">{radar?.counts.specialist_dislocation ?? 0}</span>
      </button>
    </div>

    {#if syncWarnings.length > 0}
      <div class="dr-warnings">
        {#each syncWarnings as w, idx (idx)}
          <div>{w}</div>
        {/each}
      </div>
    {/if}
  </section>

  {#if error}
    <div class="form-error">{error}</div>
  {:else if loading && !radar}
    <section class="res-card">
      <div class="dim" style="padding:18px;font-size:13px">Loading discovery feeds…</div>
    </section>
  {:else if radar && radar.candidates.length === 0}
    <section class="res-card">
      <div class="empty-state" style="padding:28px">
        <div style="color:var(--fg);font-weight:500">No candidates match the current feed filter</div>
        <div style="font-size:13px;margin-top:4px">
          Run <strong>Sync Live 13G/13D, Trials &amp; PDUFAs</strong> or sync tracked specialist funds on the
          Hedge Funds (13F) tab to surface fresh biotech ideas.
        </div>
      </div>
    </section>
  {:else if radar}
    <section class="res-card dr-table-card">
      <div style="overflow-x:auto">
        <table class="data-table dr-table">
          <thead>
            <tr>
              <th>Candidate</th>
              <th class="num">Score</th>
              <th>Signal Feeds</th>
              <th>Evidence &amp; Catalyst Context</th>
              <th>7-Rule</th>
              <th class="num">Actions</th>
            </tr>
          </thead>
          <tbody>
            {#each radar.candidates as cand (cand.candidate_key)}
              <tr class:dr-hidden-row={Boolean(cand.hidden_state)}>
                <td>
                  <div class="dr-cand-cell">
                    <div class="dr-cand-top">
                      {#if cand.ticker}
                        <strong class="mono dr-ticker">{cand.ticker}</strong>
                      {:else}
                        <span class="mono muted">{cand.cusip ?? '—'}</span>
                      {/if}
                      {#if cand.is_held}
                        <span class="dr-tag held">HELD</span>
                      {:else if cand.in_watchlist}
                        <span class="dr-tag watch">WATCHLIST</span>
                      {/if}
                      {#if cand.ipo_status?.is_recent_ipo}
                        <span
                          class="ipo-pill"
                          class:heuristic={cand.ipo_status.confidence === 'heuristic'}
                          title={cand.ipo_status.is_ipo_debut_quarter
                            ? `${cand.ipo_status.label} — debut 13F quarter (pre-IPO specialist positions qualified)`
                            : cand.ipo_status.label}
                        >
                          {cand.ipo_status.confidence === 'heuristic' ? 'FIRST 13F QTR' : 'RECENT IPO'}
                        </span>
                      {/if}
                      {#if cand.hidden_state}
                        <span class="dr-tag hidden">{cand.hidden_state.state.toUpperCase()}</span>
                      {/if}
                    </div>
                    <div class="dr-cand-name">{cand.name}</div>
                  </div>
                </td>
                <td class="num">
                  <span class="dr-score mono">{cand.signal_score}</span>
                </td>
                <td>
                  <div class="dr-feed-list">
                    {#each cand.feeds as fk (fk)}
                      <span class="dr-feed-badge {feedClass(fk)}">{feedLabel(fk)}</span>
                    {/each}
                  </div>
                </td>
                <td>
                  <div class="dr-headline">{cand.headline}</div>
                  {#if cand.conviction_cluster}
                    <div class="dr-subline">
                      13F: {cand.conviction_cluster.funds
                        .slice(0, 3)
                        .map((f) => `${f.short_name} (${f.action})`)
                        .join(', ')}
                    </div>
                  {/if}
                  {#if cand.trial_inflection && cand.trial_inflection.trials.length > 0}
                    {@const tr = cand.trial_inflection.trials[0]}
                    <div class="dr-subline">
                      {tr.nct_id}: {tr.brief_title}
                    </div>
                  {/if}
                  {#if cand.dislocation && cand.dislocation.drawdown_from_90d_high_pct}
                    <div class="dr-subline">
                      Spot ${cand.dislocation.latest_price} vs 90d ago ${cand.dislocation.price_90d_ago}
                      (DD vs 90d high {cand.dislocation.drawdown_from_90d_high_pct}%)
                    </div>
                  {/if}
                </td>
                <td>
                  {#if cand.scorecard}
                    <div class="dr-dots" title="7-Rule Grade {cand.scorecard.overall_grade}">
                      {#each cand.scorecard.rule_statuses as st, idx (idx)}
                        <span class="dr-dot {dotClass(st)}"></span>
                      {/each}
                      <span class="mono dr-grade">{cand.scorecard.overall_grade}</span>
                    </div>
                  {:else}
                    <span class="dim" style="font-size:12px">Unscreened</span>
                  {/if}
                </td>
                <td class="num">
                  <div class="dr-row-btns">
                    <button
                      type="button"
                      class="btn btn-primary sm"
                      disabled={!cand.ticker || (quickScreening && quickScreenKey === cand.candidate_key)}
                      onclick={() => handleQuickScreen(cand)}
                    >
                      {#if quickScreening && quickScreenKey === cand.candidate_key}
                        Screening…
                      {:else}
                        Quick Screen
                      {/if}
                    </button>
                    {#if cand.hidden_state}
                      <button
                        type="button"
                        class="btn btn-ghost sm"
                        disabled={busyStateKey === cand.candidate_key}
                        onclick={() => handleRestore(cand)}
                      >
                        Restore
                      </button>
                    {:else}
                      <button
                        type="button"
                        class="btn btn-ghost sm"
                        disabled={busyStateKey === cand.candidate_key}
                        onclick={() => handleSetState(cand, 'snoozed')}
                        title="Snooze 30 days"
                      >
                        Snooze 30d
                      </button>
                      <button
                        type="button"
                        class="btn btn-ghost sm"
                        disabled={busyStateKey === cand.candidate_key}
                        onclick={() => handleSetState(cand, 'dismissed')}
                        title="Dismiss from radar"
                      >
                        Dismiss
                      </button>
                    {/if}
                  </div>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  {/if}
</div>

{#if quickScreenKey && quickScreenCandidate}
  <div
    class="dr-drawer-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) closeQuickScreen();
    }}
  >
    <div
      class="dr-drawer"
      role="dialog"
      aria-modal="true"
      aria-label="Quick Screen 7-Rule Scorecard"
    >
      <div class="dr-drawer-head">
        <div>
          <span class="micro-label">Quick Screen · Fast Disqualification</span>
          <h2 class="dr-drawer-title">
            <span class="mono">{quickScreenCandidate.ticker ?? quickScreenCandidate.candidate_key}</span>
            <span class="muted" style="font-weight:400;margin-left:8px;font-size:14px">
              {quickScreenCandidate.name}
            </span>
          </h2>
        </div>
        <button
          type="button"
          class="icon-btn sm"
          aria-label="Close Quick Screen drawer"
          onclick={closeQuickScreen}
        >
          ×
        </button>
      </div>

      <div class="dr-drawer-body">
        {#if quickScreening && !quickScreenResult}
          <div class="res-card" style="padding:18px;font-size:13px">
            Staging to Watchlist and syncing quote, fundamentals, SEC filings + cached 8-K/6-K
            Ex.99.1/99.2 exhibits, XBRL cash runway, and ClinicalTrials.gov…
          </div>
        {:else if quickScreenError}
          <div class="form-error">{quickScreenError}</div>
        {:else if quickScreenResult}
          <div class="dr-sync-strip">
            <span class="dr-sync-pill ok">Watchlist: {quickScreenResult.watchlist_name}</span>
            <span class="dr-sync-pill" class:ok={quickScreenResult.sync_summary.quote_synced}>
              Quote {quickScreenResult.sync_summary.quote_synced ? '✓' : '—'}
            </span>
            <span
              class="dr-sync-pill"
              class:ok={quickScreenResult.sync_summary.fundamentals_synced}
            >
              Fundamentals {quickScreenResult.sync_summary.fundamentals_synced ? '✓' : '—'}
            </span>
            <span
              class="dr-sync-pill"
              class:ok={quickScreenResult.sync_summary.filings_count > 0}
            >
              Filings ({quickScreenResult.sync_summary.filings_count}) · Ex.99 cached (
              {quickScreenResult.sync_summary.filing_docs_cached})
            </span>
            <span class="dr-sync-pill" class:ok={quickScreenResult.sync_summary.xbrl_synced}>
              XBRL Runway {quickScreenResult.sync_summary.xbrl_synced ? '✓' : '—'}
            </span>
            <span
              class="dr-sync-pill"
              class:ok={quickScreenResult.sync_summary.trials_tracked > 0}
            >
              Trials ({quickScreenResult.sync_summary.trials_tracked})
            </span>
          </div>

          {#if quickScreenResult.sync_summary.warnings.length > 0}
            <div class="dr-warnings" style="margin-bottom:12px">
              {#each quickScreenResult.sync_summary.warnings as w, idx (idx)}
                <div>{w}</div>
              {/each}
            </div>
          {/if}

          <div class="dr-drawer-nav">
            <button
              type="button"
              class="btn btn-primary sm"
              onclick={() => {
                const asset = quickScreenResult?.asset;
                if (asset) {
                  closeQuickScreen();
                  onOpenAsset(asset, { viewMode: 'research', researchSubTab: 'scorecard' });
                }
              }}
            >
              Open Full Ticker Research
            </button>
            <button
              type="button"
              class="btn btn-ghost sm"
              onclick={() => {
                const asset = quickScreenResult?.asset;
                if (asset) {
                  closeQuickScreen();
                  onOpenAsset(asset, { viewMode: 'research', researchSubTab: 'filings' });
                }
              }}
            >
              Inspect Cached 8-K / Ex.99
            </button>
            <button
              type="button"
              class="btn btn-ghost sm"
              disabled={!quickScreenCandidate || busyStateKey === quickScreenCandidate.candidate_key}
              onclick={() =>
                quickScreenCandidate && handleSetState(quickScreenCandidate, 'snoozed')}
            >
              Snooze 30d
            </button>
            <button
              type="button"
              class="btn btn-ghost sm"
              disabled={!quickScreenCandidate || busyStateKey === quickScreenCandidate.candidate_key}
              onclick={() =>
                quickScreenCandidate && handleSetState(quickScreenCandidate, 'dismissed')}
            >
              Disqualify / Dismiss
            </button>
          </div>

          <TickerScorecardPanel
            asset={quickScreenResult.asset}
            initialScorecard={quickScreenResult.scorecard}
            {onToast}
          />
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .dr-wrap {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .dr-header-card {
    padding: 16px 18px;
  }

  .dr-top-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }

  .dr-title-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .dr-meta {
    font-size: 11.5px;
    color: var(--fg-muted);
    background: var(--bg-low);
    border: 1px solid var(--border-subtle);
    padding: 1px 7px;
    border-radius: 4px;
  }

  .dr-sub {
    margin: 6px 0 0;
    font-size: 12.5px;
    color: var(--fg-secondary);
    max-width: 78ch;
  }

  .dr-actions {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .dr-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--fg-secondary);
    cursor: pointer;
  }

  .dr-filter-bar {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--border-subtle);
  }

  .dr-pill {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 5px 10px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--fg-secondary);
    font-size: 12px;
    cursor: pointer;
    transition: background 0.14s ease, border-color 0.14s ease, color 0.14s ease;
  }

  .dr-pill:hover {
    background: var(--bg-low);
    border-color: var(--border-subtle);
    color: var(--fg);
  }

  .dr-pill.active {
    background: var(--accent-container);
    color: var(--on-accent-container);
    border-color: var(--accent);
    font-weight: 500;
  }

  .dr-warnings {
    margin-top: 10px;
    padding: 8px 10px;
    border-radius: 6px;
    background: var(--warn-soft);
    color: var(--warn);
    font-size: 12px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .dr-table-card {
    padding: 0;
  }

  .dr-cand-cell {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 140px;
  }

  .dr-cand-top {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .dr-ticker {
    font-size: 13px;
    color: var(--fg);
  }

  .dr-cand-name {
    font-size: 11.5px;
    color: var(--fg-muted);
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dr-tag {
    font-size: 10px;
    padding: 1px 5px;
    border-radius: 4px;
    letter-spacing: 0.04em;
    font-weight: 600;
  }

  .dr-tag.watch {
    background: var(--accent-container);
    color: var(--on-accent-container);
  }

  .dr-tag.held {
    background: var(--up-container);
    color: var(--on-up-container);
  }

  .dr-tag.hidden {
    background: var(--warn-soft);
    color: var(--warn);
  }

  .dr-score {
    display: inline-block;
    padding: 2px 7px;
    border-radius: 4px;
    background: var(--bg-low);
    border: 1px solid var(--border-subtle);
    font-weight: 600;
    font-size: 12px;
  }

  .dr-feed-list {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    min-width: 150px;
  }

  .dr-feed-badge {
    font-size: 11px;
    padding: 2px 6px;
    border-radius: 4px;
    border: 1px solid var(--border-subtle);
    background: var(--tag-bg);
    color: var(--fg-secondary);
    white-space: nowrap;
  }

  .dr-feed-badge.feed-13dg {
    background: var(--up-container);
    color: var(--on-up-container);
    border-color: transparent;
  }

  .dr-feed-badge.feed-13f {
    background: var(--accent-container);
    color: var(--on-accent-container);
    border-color: transparent;
  }

  .dr-feed-badge.feed-disloc {
    background: var(--warn-soft);
    color: var(--warn);
    border-color: transparent;
  }

  .dr-feed-badge.feed-pdufa {
    background: var(--accent-container);
    color: var(--on-accent-container);
    border-color: var(--accent);
  }

  .dr-window-select {
    height: 28px;
    padding: 0 8px;
    font-size: 12px;
    width: auto;
  }

  .dr-headline {
    font-size: 12.5px;
    color: var(--fg);
  }

  .dr-subline {
    font-size: 11.5px;
    color: var(--fg-muted);
    margin-top: 2px;
    max-width: 52ch;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dr-dots {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .dr-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--border-strong);
  }

  .dr-dot.dot-pass {
    background: var(--up);
  }

  .dr-dot.dot-watch {
    background: var(--warn);
  }

  .dr-dot.dot-fail {
    background: var(--down);
  }

  .dr-grade {
    margin-left: 4px;
    font-size: 11.5px;
    color: var(--fg-secondary);
  }

  .dr-row-btns {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    justify-content: flex-end;
    white-space: nowrap;
  }

  .dr-hidden-row {
    opacity: 0.65;
  }

  .dr-drawer-backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    background: var(--backdrop);
    display: flex;
    justify-content: flex-end;
  }

  .dr-drawer {
    width: min(820px, 95vw);
    height: 100%;
    background: var(--bg);
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .dr-drawer-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 20px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elev);
  }

  .dr-drawer-title {
    margin: 4px 0 0;
    font-size: 18px;
    color: var(--fg);
  }

  .dr-drawer-body {
    padding: 18px 20px;
    overflow-y: auto;
    flex: 1;
  }

  .dr-sync-strip {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 12px;
  }

  .dr-sync-pill {
    font-size: 11.5px;
    padding: 3px 8px;
    border-radius: 4px;
    background: var(--bg-low);
    border: 1px solid var(--border-subtle);
    color: var(--fg-muted);
  }

  .dr-sync-pill.ok {
    background: var(--up-container);
    color: var(--on-up-container);
    border-color: transparent;
  }

  .dr-drawer-nav {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 14px;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--border-subtle);
  }
</style>
