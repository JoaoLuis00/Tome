<script lang="ts">
  import { fmtMoneyCompact, num } from '../lib/format';
  import { forensicsApi } from '../lib/forensicsApi';
  import type {
    BiologicalShockKind,
    BiologicalShockResult,
    MoaExposureBucket,
    PortfolioMoaExposure,
  } from '../lib/forensicsTypes';
  import type { Currency } from '../lib/types';

  interface Props {
    portfolioId: string | null;
    baseCurrency: Currency;
    refreshTick: number;
    onSwitchToAllocation?: () => void;
  }

  let { portfolioId, baseCurrency, refreshTick, onSwitchToAllocation }: Props = $props();

  type Dimension = 'target' | 'pathway' | 'modality' | 'ta';

  let exposure = $state<PortfolioMoaExposure | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let dimension = $state<Dimension>('target');

  // On-demand shock simulator state
  let shockOpen = $state(false);
  let shockKind = $state<BiologicalShockKind>('target_failure');
  let shockKey = $state('');
  let shockRunning = $state(false);
  let shockResult = $state<BiologicalShockResult | null>(null);
  let shockError = $state<string | null>(null);

  $effect(() => {
    const pid = portfolioId;
    const _tick = refreshTick;
    if (!pid) {
      exposure = null;
      return;
    }
    let cancelled = false;
    loading = true;
    error = null;
    shockResult = null;
    forensicsApi
      .getPortfolioMoaExposure(pid)
      .then((res) => {
        if (!cancelled) exposure = res;
      })
      .catch((err) => {
        if (!cancelled) {
          error = err instanceof Error ? err.message : 'Failed to load MoA exposure';
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  const activeBuckets = $derived.by<MoaExposureBucket[]>(() => {
    if (!exposure) return [];
    switch (dimension) {
      case 'pathway':
        return exposure.by_pathway;
      case 'modality':
        return exposure.by_modality;
      case 'ta':
        return exposure.by_ta;
      case 'target':
      default:
        return exposure.by_target;
    }
  });

  const shockOptions = $derived.by<{ key: string; label: string }[]>(() => {
    if (!exposure) return [];
    if (shockKind === 'target_failure') {
      return exposure.by_target.map((b) => ({ key: b.key, label: b.label }));
    }
    if (shockKind === 'modality_warning') {
      return exposure.by_modality.map((b) => ({ key: b.key, label: b.label }));
    }
    const events = [
      ...(exposure.catalyst_windows.days_30.events ?? []),
      ...(exposure.catalyst_windows.days_90.events ?? []),
      ...(exposure.catalyst_windows.days_180.events ?? []),
    ];
    const seen = new Set<string>();
    const out: { key: string; label: string }[] = [];
    for (const ev of events) {
      for (const sym of ev.shared_targets ?? []) {
        const key = sym.trim().toUpperCase();
        if (!key || seen.has(key)) continue;
        seen.add(key);
        out.push({
          key,
          label: ev.ticker ? `${key} · ${ev.ticker} rival miss` : `${key} · Rival readout`,
        });
      }
    }
    for (const b of exposure.by_target) {
      const key = b.key.trim().toUpperCase();
      if (!key || seen.has(key)) continue;
      seen.add(key);
      out.push({ key, label: `${b.label} · Rival readout` });
    }
    return out;
  });

  $effect(() => {
    const opts = shockOptions;
    if (opts.length > 0 && !opts.some((o) => o.key === shockKey)) {
      shockKey = opts[0].key;
    }
  });

  const topOverlap = $derived(exposure?.overlap_pairs?.[0] ?? null);

  async function runShock() {
    if (!portfolioId || !shockKey.trim()) return;
    shockRunning = true;
    shockError = null;
    try {
      shockResult = await forensicsApi.runMoaStressTest(portfolioId, {
        kind: shockKind,
        key: shockKey.trim(),
      });
    } catch (err) {
      shockError = err instanceof Error ? err.message : 'Shock simulation failed';
    } finally {
      shockRunning = false;
    }
  }

  function barClass(pctStr: string): string {
    const pct = num(pctStr);
    if (pct >= 35) return 'critical';
    if (pct >= 20) return 'high';
    return '';
  }

  function fmtWindowPct(direct: string, indirect: string): { direct: string; indirect: string | null } {
    const d = num(direct);
    const i = num(indirect);
    return {
      direct: `${d.toFixed(0)}%`,
      indirect: i > 0 ? `+${i.toFixed(0)}% rival` : null,
    };
  }
</script>

<div class="pane alloc-pane">
  <div class="pane-header">
    <div class="mode-seg compact" role="tablist" aria-label="Right pane view">
      <button
        type="button"
        role="tab"
        aria-selected="false"
        class="mode-seg-btn"
        onclick={() => onSwitchToAllocation?.()}
      >
        Allocation
      </button>
      <button type="button" role="tab" aria-selected="true" class="mode-seg-btn active">
        MoA risk
      </button>
    </div>

    <div class="mode-seg compact" role="group" aria-label="MoA grouping">
      <button
        type="button"
        class="mode-seg-btn"
        class:active={dimension === 'target'}
        onclick={() => (dimension = 'target')}
      >
        Target
      </button>
      <button
        type="button"
        class="mode-seg-btn"
        class:active={dimension === 'pathway'}
        onclick={() => (dimension = 'pathway')}
      >
        Path
      </button>
      <button
        type="button"
        class="mode-seg-btn"
        class:active={dimension === 'modality'}
        onclick={() => (dimension = 'modality')}
      >
        Mod
      </button>
    </div>
  </div>

  {#if loading && !exposure}
    <div class="empty-state" style="padding:20px;flex:1;font-size:12px">Loading MoA exposure…</div>
  {:else if error}
    <div class="empty-state" style="padding:16px;flex:1;font-size:12px;color:var(--down)">{error}</div>
  {:else if !exposure || exposure.nominal_biotech_count === 0}
    <div class="empty-state" style="padding:20px;flex:1;font-size:12px">
      Link drug programs &amp; biological targets to holdings to map MoA concentration.
    </div>
  {:else}
    {@const w30 = fmtWindowPct(exposure.catalyst_windows.days_30.direct_nav_pct, exposure.catalyst_windows.days_30.indirect_rival_nav_pct)}
    {@const w90 = fmtWindowPct(exposure.catalyst_windows.days_90.direct_nav_pct, exposure.catalyst_windows.days_90.indirect_rival_nav_pct)}
    {@const w180 = fmtWindowPct(exposure.catalyst_windows.days_180.direct_nav_pct, exposure.catalyst_windows.days_180.indirect_rival_nav_pct)}
    <div class="moa-exp-panel">
      <div class="moa-exp-kpi-strip">
        <div class="moa-exp-kpi" title="Effective independent biological bets vs nominal biotech positions">
          <span class="moa-exp-kpi-lbl">Eff. bets (N_eff)</span>
          <span class="moa-exp-kpi-val">
            {exposure.effective_independent_bets}
            <span class="dim" style="font-size:11px">/ {exposure.nominal_biotech_count}</span>
          </span>
        </div>
        <div class="moa-exp-kpi" title="Portfolio NAV with linked biotech programs">
          <span class="moa-exp-kpi-lbl">Biotech NAV</span>
          <span class="moa-exp-kpi-val">{exposure.biotech_nav_pct}%</span>
        </div>
        <div
          class="moa-exp-kpi"
          title={topOverlap
            ? `Structural biological overlap: ${topOverlap.ticker_a} × ${topOverlap.ticker_b} (${topOverlap.overlap_score})`
            : 'No shared target/pathway pairs'}
        >
          <span class="moa-exp-kpi-lbl">Max overlap</span>
          <span class="moa-exp-kpi-val">
            {#if topOverlap}
              {topOverlap.overlap_score}
              <span class="dim" style="font-size:10px">{topOverlap.ticker_a}/{topOverlap.ticker_b}</span>
            {:else}
              <span class="dim">0.00</span>
            {/if}
          </span>
        </div>
      </div>

      {#if activeBuckets.length === 0}
        <div class="dim" style="font-size:11.5px">No {dimension} exposure data mapped.</div>
      {:else}
        <div class="moa-bar-list">
          {#each activeBuckets.slice(0, 6) as b (b.key)}
            {@const pctNum = Math.min(100, Math.max(0, num(b.nav_pct)))}
            <div
              class="moa-bar-row"
              title={`${b.label}: ${b.nav_pct}% NAV (${fmtMoneyCompact(num(b.nav_usd), baseCurrency)})${b.tickers?.length ? ` · ${b.tickers.join(', ')}` : ''}`}
            >
              <span class="moa-bar-label">{b.label}</span>
              <div class="moa-bar-track">
                <div class="moa-bar-fill {barClass(b.nav_pct)}" style="width:{pctNum}%"></div>
              </div>
              <span class="moa-bar-pct">{num(b.nav_pct).toFixed(1)}%</span>
            </div>
          {/each}
        </div>
      {/if}

      <div class="moa-cat-strip" title="Portfolio NAV exposed to upcoming catalysts (direct + rival read-through)">
        <div class="moa-cat-cell">
          <span class="moa-cat-win">30d catalysts</span>
          <span class="moa-cat-val">{w30.direct}</span>
          {#if w30.indirect}<span class="moa-cat-ind">{w30.indirect}</span>{/if}
        </div>
        <div class="moa-cat-cell">
          <span class="moa-cat-win">90d catalysts</span>
          <span class="moa-cat-val">{w90.direct}</span>
          {#if w90.indirect}<span class="moa-cat-ind">{w90.indirect}</span>{/if}
        </div>
        <div class="moa-cat-cell">
          <span class="moa-cat-win">180d catalysts</span>
          <span class="moa-cat-val">{w180.direct}</span>
          {#if w180.indirect}<span class="moa-cat-ind">{w180.indirect}</span>{/if}
        </div>
      </div>

      <div class="moa-shock-section">
        <div class="moa-exp-subbar">
          <span class="dim" style="font-size:10.5px">Biological shock stress test</span>
          <button
            type="button"
            class="btn btn-xs btn-ghost"
            onclick={() => {
              shockOpen = !shockOpen;
              shockError = null;
            }}
          >
            {shockOpen ? 'Hide' : 'Simulate'}
          </button>
        </div>

        {#if shockOpen}
          <div class="moa-shock-controls">
            <select
              class="input"
              style="flex:0 0 102px"
              bind:value={shockKind}
              aria-label="Shock kind"
            >
              <option value="target_failure">Target fail</option>
              <option value="modality_warning">Modality warn</option>
              <option value="rival_readout_miss">Rival miss</option>
            </select>
            {#if shockOptions.length > 0}
              <select
                class="input"
                style="flex:1"
                bind:value={shockKey}
                aria-label="Shock subject"
              >
                {#each shockOptions as opt (opt.key)}
                  <option value={opt.key}>{opt.label}</option>
                {/each}
              </select>
            {:else}
              <input
                class="input mono"
                style="flex:1"
                placeholder="Target / key"
                bind:value={shockKey}
              />
            {/if}
            <button
              type="button"
              class="btn btn-xs btn-primary"
              disabled={shockRunning || !shockKey.trim()}
              onclick={runShock}
            >
              {shockRunning ? '…' : 'Run'}
            </button>
          </div>

          {#if shockError}
            <div class="down" style="font-size:11px">{shockError}</div>
          {/if}

          {#if shockResult}
            <div class="moa-shock-result">
              <div class="moa-shock-head">
                <span style="font-weight:500">{shockResult.shock_label}</span>
                <span class="mono down">
                  -{fmtMoneyCompact(Math.abs(num(shockResult.total_drawdown_usd)), baseCurrency)}
                  ({num(shockResult.total_drawdown_pct) > 0
                    ? `-${shockResult.total_drawdown_pct}`
                    : shockResult.total_drawdown_pct}%)
                </span>
              </div>
              {#if shockResult.affected_holdings.length > 0}
                <div class="moa-shock-holdings">
                  {#each shockResult.affected_holdings as h (h.asset_id)}
                    <span>
                      {h.ticker} {num(h.drawdown_pct) > 0 ? `-${h.drawdown_pct}` : h.drawdown_pct}%
                    </span>
                  {/each}
                </div>
              {/if}
            </div>
          {/if}
        {/if}
      </div>
    </div>
  {/if}
</div>
