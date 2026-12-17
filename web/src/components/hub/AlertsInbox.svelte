<script lang="ts">
  import { researchApi } from '../../lib/researchApi';
  import {
    SIGNED_READ_THROUGH_LABELS,
    type SignedReadThroughKind,
  } from '../../lib/forensicsTypes';
  import Icon from '../Icon.svelte';
  import {
    ALERT_KIND_LABELS,
    type AlertKind,
    type AlertScope,
    type ResearchAlert,
    type ResearchSubTab,
    type TickerNavTarget,
    type WeeklyDigestReport,
  } from '../../lib/researchTypes';

  interface Props {
    refreshTick: number;
    onOpenAssetById: (assetId: string, target?: TickerNavTarget) => void;
    onOpenFund?: (fundId: string) => void;
    onUnreadChange?: (count: number) => void;
    onToast?: (msg: string) => void;
  }

  let { refreshTick, onOpenAssetById, onOpenFund, onUnreadChange, onToast }: Props = $props();

  let alerts = $state<ResearchAlert[]>([]);
  let unreadCount = $state(0);
  let loading = $state(true);
  let error = $state<string | null>(null);

  let unreadOnly = $state(false);
  let scopeFilter = $state<AlertScope | ''>('');
  let kindFilter = $state<AlertKind | ''>('');

  let checking = $state(false);
  let digestLoading = $state(false);
  let sendingDigest = $state(false);
  let digestReport = $state<WeeklyDigestReport | null>(null);
  let showDigest = $state(false);
  let loadSeq = 0;

  async function loadAlerts() {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await researchApi.listAlerts({
        unread_only: unreadOnly,
        scope: scopeFilter,
        kind: kindFilter,
        limit: 100,
      });
      if (seq !== loadSeq) return;
      alerts = res.alerts;
      unreadCount = res.unread_count;
      onUnreadChange?.(res.unread_count);
    } catch (err) {
      if (seq !== loadSeq) return;
      error = err instanceof Error ? err.message : 'Failed to load alerts';
    } finally {
      if (seq === loadSeq) {
        loading = false;
      }
    }
  }

  $effect(() => {
    const _u = unreadOnly;
    const _s = scopeFilter;
    const _k = kindFilter;
    recentlyReadIds = new Set();
  });

  $effect(() => {
    const _tick = refreshTick;
    const _u = unreadOnly;
    const _s = scopeFilter;
    const _k = kindFilter;
    void loadAlerts();
    return () => {
      loadSeq += 1;
    };
  });

  async function handleCheckNow() {
    checking = true;
    error = null;
    try {
      const report = await researchApi.checkAlerts({ notify: true, sync_feeds: true });
      const msg =
        report.new_alerts > 0
          ? `Found ${report.new_alerts} new alert(s) across ${report.checked_assets} asset(s)`
          : `Checked ${report.checked_assets} asset(s) — no new alerts`;
      onToast?.(msg);
      await loadAlerts();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Alert check failed';
    } finally {
      checking = false;
    }
  }

  let recentlyReadIds = $state<Set<string>>(new Set());

  async function handleMarkRead(alert: ResearchAlert) {
    if (alert.read_at) return;
    try {
      const res = await researchApi.markAlertRead(alert.id);
      unreadCount = res.unread_count;
      onUnreadChange?.(res.unread_count);
      const nextRead = new Set(recentlyReadIds);
      nextRead.add(alert.id);
      recentlyReadIds = nextRead;
      alerts = alerts.map((a) =>
        a.id === alert.id ? { ...a, read_at: new Date().toISOString() } : a,
      );
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to mark alert read';
    }
  }

  const VALID_SUBTABS = new Set<ResearchSubTab>([
    'thesis',
    'scorecard',
    'pipeline',
    'catalysts',
    'filings',
  ]);

  type AlertAction =
    | { kind: 'asset'; assetId: string; target?: TickerNavTarget }
    | { kind: 'fund'; fundId: string };

  function resolveAlertAction(alert: ResearchAlert): AlertAction | null {
    const link = alert.link_target?.trim() ?? '';
    if (link.startsWith('ticker:')) {
      const parts = link.split(':');
      const aid = parts[1] || alert.asset_id;
      const rawTab = parts[2];
      if (aid) {
        if (rawTab === 'chart') {
          return { kind: 'asset', assetId: aid, target: { viewMode: 'chart' } };
        }
        if (rawTab && VALID_SUBTABS.has(rawTab as ResearchSubTab)) {
          return {
            kind: 'asset',
            assetId: aid,
            target: { viewMode: 'research', researchSubTab: rawTab as ResearchSubTab },
          };
        }
        return { kind: 'asset', assetId: aid };
      }
    }

    if (link.startsWith('hub:funds:')) {
      const fid = link.slice('hub:funds:'.length) || alert.fund_id;
      if (fid && onOpenFund) {
        return { kind: 'fund', fundId: fid };
      }
    }

    if (alert.fund_id && onOpenFund) {
      return { kind: 'fund', fundId: alert.fund_id };
    }

    if (alert.asset_id) {
      return { kind: 'asset', assetId: alert.asset_id };
    }

    return null;
  }

  function canOpenAlert(alert: ResearchAlert): boolean {
    return resolveAlertAction(alert) !== null;
  }

  function handleOpenAlert(alert: ResearchAlert) {
    const action = resolveAlertAction(alert);
    if (!action) return;
    if (!alert.read_at) {
      void handleMarkRead(alert);
    }
    if (action.kind === 'fund') {
      onOpenFund?.(action.fundId);
    } else {
      onOpenAssetById(action.assetId, action.target);
    }
  }

  async function handleMarkAllRead() {
    try {
      await researchApi.markAllAlertsRead();
      unreadCount = 0;
      onUnreadChange?.(0);
      const nowIso = new Date().toISOString();
      recentlyReadIds = new Set();
      alerts = unreadOnly ? [] : alerts.map((a) => ({ ...a, read_at: a.read_at ?? nowIso }));
      onToast?.('All alerts marked as read');
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to mark all read';
    }
  }

  async function toggleDigestPreview() {
    showDigest = !showDigest;
    if (showDigest && !digestReport) {
      await loadDigest();
    }
  }

  async function loadDigest() {
    digestLoading = true;
    try {
      digestReport = await researchApi.previewWeeklyDigest();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to build weekly digest';
    } finally {
      digestLoading = false;
    }
  }

  async function handleSendDigest() {
    sendingDigest = true;
    error = null;
    try {
      const res = await researchApi.sendWeeklyDigest();
      digestReport = res;
      if (res.push_errors.length > 0) {
        onToast?.(`Digest sent with errors: ${res.push_errors[0]}`);
      } else if (res.dispatched_channels === 0) {
        onToast?.('Digest built (no enabled notification channels configured)');
      } else {
        onToast?.(`Weekly digest sent to ${res.dispatched_channels} channel(s)`);
      }
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to send weekly digest';
    } finally {
      sendingDigest = false;
    }
  }

  function fmtTime(iso: string): string {
    return iso.replace('T', ' ').slice(0, 16) + ' UTC';
  }

  function alertKindShort(kind: AlertKind): string {
    switch (kind) {
      case 'operational_convergence':
        return 'Convergence';
      case 'class_read_through':
        return 'Read-through';
      case 'catalyst_upcoming':
        return 'Catalyst';
      case 'sec_material_8k':
        return '8-K';
      case 'sec_dilution':
        return 'Dilution';
      case 'trial_shift':
        return 'Trial shift';
      case 'low_runway':
        return 'Runway';
      case 'price_spike':
        return 'Price';
      case 'press_release':
        return 'PR';
      case 'sec_financial':
        return '10-K/Q';
      case 'sec_ownership':
        return 'Ownership';
      case 'fund_13f_update':
        return '13F';
    }
  }

  function detectSignedReadThrough(alert: ResearchAlert): SignedReadThroughKind | null {
    if (alert.kind !== 'class_read_through') return null;
    const raw = alert as ResearchAlert & {
      signed_outcome?: string;
      metadata?: Record<string, unknown> | null;
    };
    const metaOutcome =
      typeof raw.signed_outcome === 'string'
        ? raw.signed_outcome
        : typeof raw.metadata?.outcome === 'string'
          ? raw.metadata.outcome
          : typeof raw.metadata?.signed_outcome === 'string'
            ? raw.metadata.signed_outcome
            : '';
    const hay = `${metaOutcome} ${alert.title} ${alert.body}`.toLowerCase();
    if (hay.includes('validation_tailwind') || hay.includes('tailwind')) {
      return 'validation_tailwind';
    }
    if (hay.includes('competitive_clearance') || hay.includes('clearance')) {
      return 'competitive_clearance';
    }
    if (hay.includes('contagion_risk') || hay.includes('contagion')) {
      return 'contagion_risk';
    }
    if (hay.includes('orthogonal_neutral') || hay.includes('orthogonal')) {
      return 'orthogonal_neutral';
    }
    return null;
  }
</script>

<div class="alerts-wrap">
  <div class="alerts-toolbar">
    <div class="alerts-filters">
      <div class="mode-seg" role="group" aria-label="Scope Filter">
        <button
          type="button"
          class="mode-seg-btn"
          class:active={scopeFilter === ''}
          onclick={() => (scopeFilter = '')}
        >
          All
        </button>
        <button
          type="button"
          class="mode-seg-btn"
          class:active={scopeFilter === 'held'}
          onclick={() => (scopeFilter = 'held')}
        >
          Held
        </button>
        <button
          type="button"
          class="mode-seg-btn"
          class:active={scopeFilter === 'watchlist'}
          onclick={() => (scopeFilter = 'watchlist')}
        >
          Watchlist
        </button>
        <button
          type="button"
          class="mode-seg-btn"
          class:active={scopeFilter === 'fund'}
          onclick={() => (scopeFilter = 'fund')}
        >
          13F Funds
        </button>
      </div>

      <select class="input sm" bind:value={kindFilter} aria-label="Alert Kind Filter">
        <option value="">All Alert Types</option>
        {#each Object.entries(ALERT_KIND_LABELS) as [k, label] (k)}
          <option value={k}>{label}</option>
        {/each}
      </select>

      <label class="alerts-check-lbl">
        <input type="checkbox" bind:checked={unreadOnly} />
        <span>Unread only ({unreadCount})</span>
      </label>
    </div>

    <div class="alerts-actions">
      <button type="button" class="btn sm" onclick={toggleDigestPreview}>
        {showDigest ? 'Hide Digest' : 'Weekly Digest'}
      </button>
      {#if unreadCount > 0}
        <button type="button" class="btn sm" onclick={handleMarkAllRead}>Mark All Read</button>
      {/if}
      <button type="button" class="btn btn-primary sm" disabled={checking} onclick={handleCheckNow}>
        {checking ? 'Checking…' : 'Run Check Now'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="form-error">{error}</div>
  {/if}

  {#if showDigest}
    <section class="res-card digest-card">
      <div class="res-card-head">
        <span class="micro-label">
          Weekly Digest Preview {digestReport ? `(${digestReport.digest.as_of_date}, next ${digestReport.digest.horizon_days}d)` : ''}
        </span>
        <div style="display:flex;gap:8px">
          <button type="button" class="btn sm" disabled={digestLoading} onclick={loadDigest}>
            Refresh
          </button>
          <button
            type="button"
            class="btn btn-primary sm"
            disabled={sendingDigest}
            onclick={handleSendDigest}
          >
            {sendingDigest ? 'Sending…' : 'Send Digest Now'}
          </button>
        </div>
      </div>

      {#if digestLoading}
        <div class="muted" style="font-size:13px">Assembling weekly briefing…</div>
      {:else if digestReport}
        {@const d = digestReport.digest}
        {#if d.held.catalysts.length === 0 && d.held.low_runway.length === 0 && d.held.alerts.length === 0 && d.watchlist.catalysts.length === 0 && d.watchlist.low_runway.length === 0 && d.watchlist.alerts.length === 0 && d.fund_updates.length === 0}
          <div class="muted" style="font-size:13px">
            No upcoming catalysts, low-runway warnings, or queued digest alerts in this window.
          </div>
        {:else}
          <div class="digest-columns">
            <div class="digest-col">
              <div class="digest-col-title">Portfolio Holdings (Priority 1)</div>
              {#if d.held.catalysts.length > 0}
                <div class="digest-sub">Upcoming Catalysts</div>
                {#each d.held.catalysts as c, i (`${c.asset_id}:${c.target_date}:${c.title}:${i}`)}
                  <div class="digest-row">
                    <button
                      type="button"
                      class="ticker-link mono"
                      onclick={() => onOpenAssetById(c.asset_id)}
                    >
                      {c.ticker}
                    </button>
                    <span>{c.title}</span>
                    <span class="dim mono">{c.date_label}</span>
                  </div>
                {/each}
              {/if}
              {#if d.held.low_runway.length > 0}
                <div class="digest-sub">Low Cash Runway</div>
                {#each d.held.low_runway as r (r.asset_id)}
                  <div class="digest-row">
                    <button
                      type="button"
                      class="ticker-link mono"
                      onclick={() => onOpenAssetById(r.asset_id)}
                    >
                      {r.ticker}
                    </button>
                    <span class="down">{Number(r.runway_months).toFixed(1)} mo remaining</span>
                  </div>
                {/each}
              {/if}
              {#if d.held.alerts.length > 0}
                <div class="digest-sub">Queued Alerts ({d.held.alerts.length})</div>
                {#each d.held.alerts as a (a.alert_id)}
                  <div class="digest-row">
                    <span>{a.title}</span>
                  </div>
                {/each}
              {/if}
              {#if d.held.catalysts.length === 0 && d.held.low_runway.length === 0 && d.held.alerts.length === 0}
                <div class="dim" style="font-size:12px">No held items this week.</div>
              {/if}
            </div>

            <div class="digest-col">
              <div class="digest-col-title">Watchlist (Priority 2)</div>
              {#if d.watchlist.catalysts.length > 0}
                <div class="digest-sub">Upcoming Catalysts</div>
                {#each d.watchlist.catalysts as c, i (`${c.asset_id}:${c.target_date}:${c.title}:${i}`)}
                  <div class="digest-row">
                    <button
                      type="button"
                      class="ticker-link mono"
                      onclick={() => onOpenAssetById(c.asset_id)}
                    >
                      {c.ticker}
                    </button>
                    <span>{c.title}</span>
                    <span class="dim mono">{c.date_label}</span>
                  </div>
                {/each}
              {/if}
              {#if d.watchlist.low_runway.length > 0}
                <div class="digest-sub">Low Cash Runway</div>
                {#each d.watchlist.low_runway as r (r.asset_id)}
                  <div class="digest-row">
                    <button
                      type="button"
                      class="ticker-link mono"
                      onclick={() => onOpenAssetById(r.asset_id)}
                    >
                      {r.ticker}
                    </button>
                    <span class="down">{Number(r.runway_months).toFixed(1)} mo remaining</span>
                  </div>
                {/each}
              {/if}
              {#if d.watchlist.alerts.length > 0}
                <div class="digest-sub">Queued Alerts ({d.watchlist.alerts.length})</div>
                {#each d.watchlist.alerts as a (a.alert_id)}
                  <div class="digest-row">
                    <span>{a.title}</span>
                  </div>
                {/each}
              {/if}
              {#if d.watchlist.catalysts.length === 0 && d.watchlist.low_runway.length === 0 && d.watchlist.alerts.length === 0}
                <div class="dim" style="font-size:12px">No watchlist items this week.</div>
              {/if}
            </div>
          </div>

          {#if d.fund_updates.length > 0}
            <div class="digest-sub" style="margin-top:8px">Tracked Hedge Funds (13F)</div>
            {#each d.fund_updates as f (f.alert_id)}
              <div class="digest-row">{f.title}</div>
            {/each}
          {/if}
        {/if}
      {/if}
    </section>
  {/if}

  <section class="res-card">
    <div class="res-card-head">
      <span class="micro-label">Alerts Inbox ({alerts.length})</span>
      {#if loading}
        <span class="dim" style="font-size:12px">Loading…</span>
      {/if}
    </div>

    {#if !loading && alerts.length === 0}
      <div class="empty-state editorial-empty">
        <span class="editorial-empty-icon"><Icon name="bell" size={22} /></span>
        <div class="editorial-empty-title">No alerts match this filter</div>
        <div class="editorial-empty-desc">
          Click <strong>Run Check Now</strong> to evaluate catalysts, press releases, SEC filings,
          cash runway, and intraday price spikes across your portfolio and watchlists.
        </div>
      </div>
    {:else}
      <div class="alerts-list">
        {#each alerts as alert (alert.id)}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div
            class="alert-item"
            class:unread={!alert.read_at}
            class:clickable={canOpenAlert(alert)}
            class:just-read={recentlyReadIds.has(alert.id)}
            role={canOpenAlert(alert) ? 'button' : undefined}
            tabindex={canOpenAlert(alert) ? 0 : undefined}
            onclick={() => canOpenAlert(alert) && handleOpenAlert(alert)}
            onkeydown={(e) => {
              if (e.target !== e.currentTarget) return;
              if (canOpenAlert(alert) && (e.key === 'Enter' || e.key === ' ')) {
                e.preventDefault();
                handleOpenAlert(alert);
              }
            }}
          >
            <div class="alert-item-top">
              <div class="alert-badges">
                <span class="alert-scope-pill {alert.scope}">{alert.scope.toUpperCase()}</span>
                <span class="alert-sev-pill {alert.severity}">{alert.severity}</span>
                <span class="ccy-tag" title={ALERT_KIND_LABELS[alert.kind] ?? alert.kind}>
                  {#if alert.kind === 'operational_convergence'}
                    <span class="moa-dot {alert.severity === 'critical' ? 'bad' : 'warn'}" style="margin-right:4px"></span>
                  {/if}
                  {alertKindShort(alert.kind)}
                </span>
                {#if alert.kind === 'class_read_through'}
                  {@const rtOutcome = detectSignedReadThrough(alert)}
                  {#if rtOutcome}
                    <span class="fr-rt-tag {rtOutcome}">
                      {SIGNED_READ_THROUGH_LABELS[rtOutcome]}
                    </span>
                  {/if}
                {/if}
                <span class="ccy-tag mono">{alert.delivery_mode.replace('_', ' ')}</span>
                {#if alert.ticker && alert.asset_id}
                  <button
                    type="button"
                    class="ticker-link mono"
                    onclick={(e) => {
                      e.stopPropagation();
                      handleOpenAlert(alert);
                    }}
                  >
                    {alert.ticker}
                  </button>
                {:else if alert.fund_name && canOpenAlert(alert)}
                  <button
                    type="button"
                    class="ticker-link mono"
                    onclick={(e) => {
                      e.stopPropagation();
                      handleOpenAlert(alert);
                    }}
                  >
                    {alert.fund_name}
                  </button>
                {:else if alert.fund_name}
                  <span class="mono" style="font-size:12px;font-weight:600">{alert.fund_name}</span>
                {/if}
              </div>
              <div class="alert-item-meta">
                <span class="dim mono" style="font-size:11.5px">{fmtTime(alert.triggered_at)}</span>
                {#if !alert.read_at}
                  <button
                    type="button"
                    class="btn sm"
                    onclick={(e) => {
                      e.stopPropagation();
                      void handleMarkRead(alert);
                    }}
                  >
                    Mark read
                  </button>
                {:else if recentlyReadIds.has(alert.id)}
                  <span class="dim" style="font-size:11.5px">Read</span>
                {/if}
              </div>
            </div>
            <div class="alert-item-title">{alert.title}</div>
            <div class="alert-item-body">{alert.body}</div>
          </div>
        {/each}
      </div>
    {/if}
  </section>
</div>
