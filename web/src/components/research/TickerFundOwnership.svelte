<script lang="ts">
  import { assetSymbol, fmtCompact, fmtPct, num } from '../../lib/format';
  import { researchApi } from '../../lib/researchApi';
  import type {
    FundPositionAction,
    PutCall,
    TickerFundOwnershipSummary,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';

  interface Props {
    asset: Asset;
  }

  let { asset }: Props = $props();

  let summary = $state<TickerFundOwnershipSummary | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);

  const sym = $derived(assetSymbol(asset));

  $effect(() => {
    const id = asset.id;
    let cancelled = false;
    summary = null;
    loading = true;
    error = null;
    researchApi
      .getAssetFundOwnership(id)
      .then((res) => {
        if (!cancelled) summary = res;
      })
      .catch((err) => {
        if (!cancelled) {
          error = err instanceof Error ? err.message : 'Failed to load tracked fund ownership';
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  function fmtUsdCompact(val: string | number): string {
    const n = typeof val === 'number' ? val : num(val);
    if (!Number.isFinite(n)) return '—';
    const sign = n < 0 ? '-' : '';
    return `${sign}$${fmtCompact(Math.abs(n))}`;
  }

  function fmtShares(val: string): string {
    const n = num(val);
    if (!Number.isFinite(n)) return '—';
    return fmtCompact(n);
  }

  function actionBadge(action: FundPositionAction, deltaPct?: string | null): string {
    if (action === 'new') return 'NEW';
    if (action === 'exited') return 'EXITED';
    if (action === 'unchanged') return 'FLAT';
    if (deltaPct !== null && deltaPct !== undefined) {
      return fmtPct(deltaPct, true, 1);
    }
    return action === 'added' ? 'ADDED' : 'TRIMMED';
  }

  function legLabel(pc: PutCall): string {
    if (pc === 'call') return 'CALL';
    if (pc === 'put') return 'PUT';
    return 'SH';
  }
</script>

<section class="res-card">
  <div class="res-card-head">
    <div>
      <span class="micro-label">Tracked Specialist Hedge Funds (13F-HR)</span>
      {#if !error && summary && summary.holders_count > 0}
        <div class="fund-own-summary mono">
          <strong>{summary.holders_count}</strong>
          {summary.holders_count === 1 ? 'fund holds' : 'funds hold'} {sym}
          <span>·</span>
          <span>{fmtUsdCompact(summary.total_tracked_value_usd)}</span>
          {#if summary.total_pct_of_shares_outstanding}
            <span>·</span>
            <span>{num(summary.total_pct_of_shares_outstanding).toFixed(2)}% of shares</span>
          {/if}
          {#if summary.added_or_new_count > 0}
            <span>·</span>
            <span class="up">+{summary.added_or_new_count} added/new</span>
          {/if}
          {#if summary.trimmed_or_exited_count > 0}
            <span>·</span>
            <span class="down">-{summary.trimmed_or_exited_count} trimmed/exited</span>
          {/if}
        </div>
      {/if}
    </div>
    {#if loading}
      <span class="dim" style="font-size:12px">Loading…</span>
    {/if}
  </div>

  {#if error}
    <div class="form-error">{error}</div>
  {:else if !loading && (!summary || summary.rows.length === 0)}
    <div class="empty-state" style="padding:18px">
      <div style="color:var(--fg);font-weight:500">No tracked 13F ownership cached for {sym}</div>
      <div style="font-size:12.5px">
        Open <strong>Research Hub → Hedge Funds (13F)</strong> to sync specialist funds (Baker Bros,
        RA Capital, Perceptive, OrbiMed, etc.) and map CUSIPs to tickers.
      </div>
    </div>
  {:else if summary && summary.rows.length > 0}
    <div style="overflow-x:auto">
      <table class="data-table">
        <thead>
          <tr>
            <th>Fund</th>
            <th>Quarter</th>
            <th>Leg</th>
            <th class="num">Shares</th>
            <th class="num">Value ($)</th>
            <th class="num">% of Fund</th>
            <th class="num">% of Co.</th>
            <th class="num">QoQ Change</th>
          </tr>
        </thead>
        <tbody>
          {#each summary.rows as row (`${row.fund_id}-${row.cusip}-${row.put_call}`)}
            <tr>
              <td>
                <div style="font-weight:500;color:var(--fg)">{row.fund_short_name}</div>
                <div class="dim" style="font-size:11px">{row.fund_name}</div>
              </td>
              <td class="mono muted" style="white-space:nowrap">{row.period_of_report}</td>
              <td>
                <span class="leg-pill {row.put_call} mono">{legLabel(row.put_call)}</span>
              </td>
              <td class="num mono">{row.action === 'exited' ? '0' : fmtShares(row.shares)}</td>
              <td class="num mono">{row.action === 'exited' ? '—' : fmtUsdCompact(row.value_usd)}</td>
              <td class="num mono muted">
                {row.action === 'exited' ? '—' : `${num(row.portfolio_weight_pct).toFixed(2)}%`}
              </td>
              <td class="num mono muted">
                {row.pct_of_shares_outstanding
                  ? `${num(row.pct_of_shares_outstanding).toFixed(2)}%`
                  : '—'}
              </td>
              <td class="num" style="white-space:nowrap">
                <span class="fund-action-pill {row.action} mono">
                  {actionBadge(row.action, row.share_delta_pct)}
                </span>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>
