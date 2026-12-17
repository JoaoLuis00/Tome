<script lang="ts">
  import {
    assetSymbol,
    currencySymbol,
    fmtCompact,
    fmtMoney,
    fmtPct,
    num,
    signClass,
  } from '../../lib/format';
  import {
    FINANCING_TRAP_LABELS,
    MISPRICING_SIGNAL_LABELS,
    MODALITY_SHORT_LABELS,
  } from '../../lib/forensicsTypes';
  import { researchApi } from '../../lib/researchApi';
  import type {
    BiotechMatrixRow,
    Conviction,
    ProgramStage,
    RunwayTier,
    ThesisStance,
    TickerNavTarget,
    WatchlistSummary,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';

  interface Props {
    refreshTick: number;
    activePortfolioName?: string;
    activePortfolioAssetIds?: string[];
    activePortfolioLoading?: boolean;
    watchlists?: WatchlistSummary[];
    activeWatchlistId?: string | null;
    onOpenAsset: (asset: Asset, target?: TickerNavTarget) => void;
  }

  let {
    refreshTick,
    activePortfolioName = 'Portfolio',
    activePortfolioAssetIds = [],
    activePortfolioLoading = false,
    watchlists = [],
    activeWatchlistId = null,
    onOpenAsset,
  }: Props = $props();

  type ScopeFilter = 'portfolio' | 'watchlist' | 'all';
  type TierFilter = 'all' | 'critical' | 'watch_or_less' | 'healthy_or_cf';
  type SignalPreset = 'all' | 'free_option' | 'smart_money' | 'dilution_trap';
  type SortKey =
    | 'ticker'
    | 'stance'
    | 'stage'
    | 'price'
    | 'cash'
    | 'burn'
    | 'runway'
    | 'dil1y'
    | 'rnpv'
    | 'imp_pos'
    | 'edge'
    | 'funds'
    | 'catalyst'
    | 'filings'
    | 'upside'
    | 'scorecard';

  let rows = $state<BiotechMatrixRow[]>([]);
  let loading = $state(true);
  let hasLoaded = $state(false);
  let error = $state<string | null>(null);

  let scopeFilter = $state<ScopeFilter>('portfolio');
  let selectedWatchlistId = $state<string>('ALL');
  let selectedWatchlistAssetIds = $state<Set<string> | null>(null);
  let loadedWatchlistId = $state<string | null>(null);
  let watchlistFilterLoading = $state(false);
  let watchlistError = $state<string | null>(null);
  let tierFilter = $state<TierFilter>('all');
  let signalPreset = $state<SignalPreset>('all');
  let query = $state('');
  let sortKey = $state<SortKey>('runway');
  let sortDir = $state<'asc' | 'desc'>('asc');

  const activePortfolioSet = $derived(new Set(activePortfolioAssetIds));

  // Sync default watchlist picker if the selected watchlist is removed
  $effect(() => {
    if (
      selectedWatchlistId !== 'ALL' &&
      !watchlists.some((w) => w.id === selectedWatchlistId)
    ) {
      selectedWatchlistId =
        activeWatchlistId && watchlists.some((w) => w.id === activeWatchlistId)
          ? activeWatchlistId
          : 'ALL';
    }
  });

  $effect(() => {
    const scope = scopeFilter;
    const wid = selectedWatchlistId;
    const _tick = refreshTick;
    if (scope !== 'watchlist' || wid === 'ALL') {
      selectedWatchlistAssetIds = null;
      loadedWatchlistId = null;
      watchlistFilterLoading = false;
      watchlistError = null;
      return;
    }
    let cancelled = false;
    watchlistFilterLoading = true;
    watchlistError = null;
    researchApi
      .listWatchlistItems(wid, { offline: true })
      .then((items) => {
        if (!cancelled) {
          selectedWatchlistAssetIds = new Set(items.map((it) => it.asset.id));
          loadedWatchlistId = wid;
        }
      })
      .catch((err) => {
        if (!cancelled) {
          watchlistError = err instanceof Error ? err.message : 'Failed to load watchlist items';
        }
      })
      .finally(() => {
        if (!cancelled) watchlistFilterLoading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    const _tick = refreshTick;
    let cancelled = false;
    loading = true;
    error = null;
    researchApi
      .getResearchMatrix()
      .then((data) => {
        if (!cancelled) {
          rows = data;
          hasLoaded = true;
        }
      })
      .catch((err) => {
        if (!cancelled) {
          error = err instanceof Error ? err.message : 'Failed to load Biotech Matrix';
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  function toggleSort(key: SortKey) {
    if (sortKey === key) {
      sortDir = sortDir === 'asc' ? 'desc' : 'asc';
    } else {
      sortKey = key;
      sortDir = key === 'ticker' || key === 'runway' || key === 'catalyst' ? 'asc' : 'desc';
    }
  }

  function sortIndicator(key: SortKey): string {
    if (sortKey !== key) return '';
    return sortDir === 'asc' ? ' ▲' : ' ▼';
  }

  function parseOptionalNum(val: string | null | undefined): number | null {
    if (val === null || val === undefined || val === '') return null;
    const n = Number(val);
    return Number.isFinite(n) ? n : null;
  }

  function compareNullableNum(a: number | null, b: number | null, dir: number): number {
    if (a === null && b === null) return 0;
    if (a === null) return 1;
    if (b === null) return -1;
    return dir * (a - b);
  }

  function compareRunway(a: BiotechMatrixRow, b: BiotechMatrixRow, dir: number): number {
    const rank = (row: BiotechMatrixRow): number | null => {
      const r = row.runway;
      if (!r) return null;
      if (r.status === 'cash_flow_positive') return Number.POSITIVE_INFINITY;
      return parseOptionalNum(r.runway_months);
    };
    const ra = rank(a);
    const rb = rank(b);
    if (ra === null && rb === null) return 0;
    if (ra === null) return 1;
    if (rb === null) return -1;
    if (ra === rb) return 0;
    return dir * (ra < rb ? -1 : 1);
  }

  const scopedRows = $derived.by(() => {
    return rows.filter((row) => {
      if (scopeFilter === 'portfolio') {
        return activePortfolioSet.has(row.asset.id);
      }
      if (scopeFilter === 'watchlist') {
        if (selectedWatchlistId === 'ALL') return row.is_watchlisted;
        if (!selectedWatchlistAssetIds) return false;
        return selectedWatchlistAssetIds.has(row.asset.id);
      }
      return true;
    });
  });

  const filteredRows = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const list = scopedRows.filter((row) => {
      if (tierFilter === 'critical' && row.runway?.tier !== 'critical') return false;
      if (
        tierFilter === 'watch_or_less' &&
        row.runway?.tier !== 'critical' &&
        row.runway?.tier !== 'watch'
      ) {
        return false;
      }
      if (
        tierFilter === 'healthy_or_cf' &&
        row.runway?.tier !== 'healthy' &&
        row.runway?.tier !== 'cash_flow_positive'
      ) {
        return false;
      }

      if (signalPreset === 'free_option') {
        if (!row.mispricing_signals?.includes('free_option_moa')) return false;
      } else if (signalPreset === 'smart_money') {
        if (!row.mispricing_signals?.includes('silent_smart_money_accumulation')) return false;
      } else if (signalPreset === 'dilution_trap') {
        const flags = row.financing_flags ?? [];
        if (
          !flags.includes('pre_catalyst_dilution_cliff') &&
          !flags.includes('fake_below_cash_mirage')
        ) {
          return false;
        }
      }

      if (!q) return true;
      return (
        row.asset.ticker.toLowerCase().includes(q) ||
        row.asset.name.toLowerCase().includes(q) ||
        (row.cik?.includes(q) ?? false) ||
        (row.targets?.some((t) => t.toLowerCase().includes(q)) ?? false)
      );
    });

    const dir = sortDir === 'asc' ? 1 : -1;
    return [...list].sort((a, b) => {
      let cmp = 0;
      switch (sortKey) {
        case 'ticker':
          cmp = dir * a.asset.ticker.localeCompare(b.asset.ticker);
          break;
        case 'stance':
          cmp = compareNullableNum(stanceScore(a), stanceScore(b), dir);
          break;
        case 'stage':
          cmp = compareNullableNum(stageRank(a.lead_stage), stageRank(b.lead_stage), dir);
          break;
        case 'price':
          cmp = compareNullableNum(
            parseOptionalNum(a.quote?.price),
            parseOptionalNum(b.quote?.price),
            dir,
          );
          break;
        case 'cash':
          cmp = compareNullableNum(
            parseOptionalNum(a.runway?.total_cash),
            parseOptionalNum(b.runway?.total_cash),
            dir,
          );
          break;
        case 'burn':
          cmp = compareNullableNum(
            parseOptionalNum(a.runway?.effective_quarterly_burn),
            parseOptionalNum(b.runway?.effective_quarterly_burn),
            dir,
          );
          break;
        case 'runway':
          cmp = compareRunway(a, b, dir);
          break;
        case 'dil1y':
          cmp = compareNullableNum(
            parseOptionalNum(a.runway?.dilution_1y_pct),
            parseOptionalNum(b.runway?.dilution_1y_pct),
            dir,
          );
          break;
        case 'rnpv':
          cmp = compareNullableNum(
            parseOptionalNum(a.pipeline_to_ev_ratio ?? a.evidence_pipeline_to_ev_ratio),
            parseOptionalNum(b.pipeline_to_ev_ratio ?? b.evidence_pipeline_to_ev_ratio),
            dir,
          );
          break;
        case 'imp_pos':
          cmp = compareNullableNum(
            parseOptionalNum(a.implied_pos_base_pct),
            parseOptionalNum(b.implied_pos_base_pct),
            dir,
          );
          break;
        case 'edge':
          cmp = compareNullableNum(
            parseOptionalNum(a.pos_edge_pp),
            parseOptionalNum(b.pos_edge_pp),
            dir,
          );
          break;
        case 'funds':
          cmp = dir * (a.tracked_funds_count - b.tracked_funds_count);
          break;
        case 'catalyst':
          cmp = compareNullableNum(
            a.next_catalyst_days ?? null,
            b.next_catalyst_days ?? null,
            dir,
          );
          break;
        case 'filings':
          cmp = dir * (a.filing_count - b.filing_count);
          break;
        case 'upside':
          cmp = compareNullableNum(primaryUpside(a), primaryUpside(b), dir);
          break;
        case 'scorecard':
          cmp = compareNullableNum(
            parseOptionalNum(a.scorecard?.overall_score_pct),
            parseOptionalNum(b.scorecard?.overall_score_pct),
            dir,
          );
          break;
      }
      return cmp !== 0 ? cmp : a.asset.ticker.localeCompare(b.asset.ticker);
    });
  });

  const criticalCount = $derived(scopedRows.filter((r) => r.runway?.tier === 'critical').length);
  const watchCount = $derived(scopedRows.filter((r) => r.runway?.tier === 'watch').length);

  function fmtCompactMoney(val: string | null | undefined, ccy: string): string {
    if (val === null || val === undefined || val === '') return '—';
    const n = num(val);
    const sign = n < 0 ? '-' : '';
    return `${sign}${currencySymbol(ccy)}${fmtCompact(Math.abs(n))}`;
  }

  function stageRank(s?: ProgramStage | null): number | null {
    switch (s) {
      case 'preclinical':
        return 1;
      case 'phase1':
        return 2;
      case 'phase1_2':
        return 3;
      case 'phase2':
        return 4;
      case 'phase2_3':
        return 5;
      case 'phase3':
        return 6;
      case 'filed':
        return 7;
      case 'approved':
        return 8;
      case 'discontinued':
        return 0;
      default:
        return null;
    }
  }

  function stageShort(s?: ProgramStage | null): string {
    switch (s) {
      case 'preclinical':
        return 'Preclin';
      case 'phase1':
        return 'Ph 1';
      case 'phase1_2':
        return 'Ph 1/2';
      case 'phase2':
        return 'Ph 2';
      case 'phase2_3':
        return 'Ph 2/3';
      case 'phase3':
        return 'Ph 3';
      case 'filed':
        return 'Filed';
      case 'approved':
        return 'Approved';
      case 'discontinued':
        return 'Disc.';
      default:
        return '—';
    }
  }

  function stanceScore(row: BiotechMatrixRow): number | null {
    const t = row.thesis;
    if (!t) return null;
    const sRank: Record<ThesisStance, number> = {
      bullish: 4,
      watching: 3,
      neutral: 2,
      bearish: 1,
    };
    const cRank: Record<Conviction, number> = {
      high: 5,
      medium: 4,
      low: 3,
      speculative: 2,
      pass: 1,
    };
    return (sRank[t.stance] ?? 0) * 10 + (cRank[t.conviction] ?? 0);
  }

  function primaryUpside(row: BiotechMatrixRow): number | null {
    const price = row.quote?.price ?? null;
    return (
      calcUpside(row.thesis?.fair_value, price) ??
      calcUpside(row.fundamentals?.target_mean, price)
    );
  }

  function stanceClass(stance?: ThesisStance | null): string {
    if (stance === 'bullish') return 'bullish';
    if (stance === 'bearish') return 'bearish';
    if (stance === 'neutral') return 'neutral';
    return '';
  }

  function tierShort(tier?: RunwayTier | null): string {
    switch (tier) {
      case 'critical':
        return 'Critical';
      case 'watch':
        return 'Watch';
      case 'healthy':
        return 'Healthy';
      case 'cash_flow_positive':
        return 'CF+';
      default:
        return '—';
    }
  }

  function calcUpside(target?: string | null, price?: string | null): number | null {
    if (!target || !price) return null;
    const t = num(target);
    const p = num(price);
    if (t <= 0 || p <= 0) return null;
    return ((t - p) / p) * 100;
  }
</script>

<section class="res-card">
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <span class="micro-label">Biotech Runway &amp; Dilution Matrix</span>
      <span class="dim mono" style="font-size:11.5px">
        {filteredRows.length} of {scopedRows.length} ticker{scopedRows.length === 1 ? '' : 's'}
      </span>
      {#if criticalCount > 0}
        <span class="runway-pill critical mono">{criticalCount} &lt;12m</span>
      {/if}
      {#if watchCount > 0}
        <span class="runway-pill watch mono">{watchCount} 12–18m</span>
      {/if}
    </div>
    {#if loading}
      <span class="dim" style="font-size:12px">Loading…</span>
    {/if}
  </div>

  <div class="matrix-toolbar">
    <div class="mode-seg" role="group" aria-label="Scope filter">
      <button
        type="button"
        class="mode-seg-btn"
        class:active={scopeFilter === 'portfolio'}
        onclick={() => (scopeFilter = 'portfolio')}
        title="Show only open positions in the active portfolio"
      >
        {activePortfolioName}
      </button>
      <button
        type="button"
        class="mode-seg-btn"
        class:active={scopeFilter === 'watchlist'}
        onclick={() => {
          scopeFilter = 'watchlist';
          if (selectedWatchlistId === 'ALL' && activeWatchlistId) {
            selectedWatchlistId = activeWatchlistId;
          }
        }}
      >
        Watchlist
      </button>
      <button
        type="button"
        class="mode-seg-btn"
        class:active={scopeFilter === 'all'}
        onclick={() => (scopeFilter = 'all')}
        title="Show all held, watchlisted, and researched tickers across every portfolio"
      >
        All
      </button>
    </div>

    {#if scopeFilter === 'watchlist' && watchlists.length > 0}
      <select
        class="input input-sm"
        style="width:auto;min-width:130px"
        bind:value={selectedWatchlistId}
        aria-label="Filter by watchlist"
      >
        <option value="ALL">All watchlists</option>
        {#each watchlists as wl (wl.id)}
          <option value={wl.id}>{wl.name}</option>
        {/each}
      </select>
    {/if}

    <div class="chip-bar" style="margin:0">
      <button
        type="button"
        class="chip-btn"
        class:active={tierFilter === 'all'}
        onclick={() => (tierFilter = 'all')}
      >
        Any Runway
      </button>
      <button
        type="button"
        class="chip-btn"
        class:active={tierFilter === 'critical'}
        onclick={() => (tierFilter = 'critical')}
      >
        Critical (&lt;12m)
      </button>
      <button
        type="button"
        class="chip-btn"
        class:active={tierFilter === 'watch_or_less'}
        onclick={() => (tierFilter = 'watch_or_less')}
      >
        &lt;18m
      </button>
      <button
        type="button"
        class="chip-btn"
        class:active={tierFilter === 'healthy_or_cf'}
        onclick={() => (tierFilter = 'healthy_or_cf')}
      >
        18m+ / CF+
      </button>
    </div>

    <div class="chip-bar" style="margin:0" role="group" aria-label="Signal presets">
      <button
        type="button"
        class="chip-btn"
        class:active={signalPreset === 'free_option'}
        onclick={() => (signalPreset = signalPreset === 'free_option' ? 'all' : 'free_option')}
        title="Show assets flagged as Free option MoA"
      >
        Free option
      </button>
      <button
        type="button"
        class="chip-btn"
        class:active={signalPreset === 'smart_money'}
        onclick={() => (signalPreset = signalPreset === 'smart_money' ? 'all' : 'smart_money')}
        title="Show assets with silent specialist 13F accumulation"
      >
        Smart money
      </button>
      <button
        type="button"
        class="chip-btn"
        class:active={signalPreset === 'dilution_trap'}
        onclick={() => (signalPreset = signalPreset === 'dilution_trap' ? 'all' : 'dilution_trap')}
        title="Show assets with pre-catalyst dilution cliff or below-cash burn mirage"
      >
        Dilution trap
      </button>
    </div>

    <input
      class="input"
      style="width:185px;padding:4px 8px;font-size:12px;margin-left:auto"
      placeholder="Search ticker, target…"
      bind:value={query}
    />
  </div>

  {#if error || (scopeFilter === 'watchlist' && watchlistError)}
    <div class="form-error">{error ?? watchlistError}</div>
  {:else if (loading && !hasLoaded) || (scopeFilter === 'portfolio' && activePortfolioLoading) || (scopeFilter === 'watchlist' && selectedWatchlistId !== 'ALL' && watchlistFilterLoading && loadedWatchlistId !== selectedWatchlistId)}
    <div class="empty-state" style="padding:24px">Loading matrix…</div>
  {:else if scopedRows.length === 0}
    <div class="empty-state" style="padding:28px">
      {#if scopeFilter === 'portfolio'}
        <h2 class="empty-title">No open positions in {activePortfolioName}</h2>
        <p class="empty-desc">
          Log a trade in <strong>{activePortfolioName}</strong> to track its cash runway, pipeline,
          and catalysts here — or switch scope to a Watchlist or All.
        </p>
        <div style="display:flex;gap:8px;margin-top:4px">
          {#if watchlists.length > 0}
            <button
              type="button"
              class="btn btn-sm"
              onclick={() => {
                scopeFilter = 'watchlist';
                if (activeWatchlistId) selectedWatchlistId = activeWatchlistId;
              }}
            >
              View Watchlist
            </button>
          {/if}
          <button type="button" class="btn btn-sm" onclick={() => (scopeFilter = 'all')}>
            View all tickers
          </button>
        </div>
      {:else if scopeFilter === 'watchlist'}
        <h2 class="empty-title">No tickers in this watchlist</h2>
        <p class="empty-desc">
          Add tickers to this watchlist in the left rail or pick another watchlist above.
        </p>
      {:else}
        <h2 class="empty-title">No tracked assets in matrix yet</h2>
        <p class="empty-desc">
          Hold a position, add tickers to a watchlist, or open a ticker's
          <strong>Research → Filings &amp; Runway</strong> tab to sync SEC EDGAR data.
        </p>
      {/if}
    </div>
  {:else if filteredRows.length === 0}
    <div class="empty-state" style="padding:20px;font-size:13px">
      No tickers match the active filters.
    </div>
  {:else}
    <div class="matrix-scroll">
      <table class="data-table matrix-table">
        <thead>
          <tr>
            <th class="sortable" onclick={() => toggleSort('ticker')}>
              Ticker{sortIndicator('ticker')}
            </th>
            <th class="sortable" onclick={() => toggleSort('stance')}>
              Stance{sortIndicator('stance')}
            </th>
            <th class="sortable" onclick={() => toggleSort('stage')}>
              Stage{sortIndicator('stage')}
            </th>
            <th class="num sortable" onclick={() => toggleSort('price')}>
              Price{sortIndicator('price')}
            </th>
            <th class="num sortable" onclick={() => toggleSort('runway')} title="Cash runway, total cash, quarterly burn & 1Y dilution">
              Runway / Cash{sortIndicator('runway')}
            </th>
            <th class="num sortable" onclick={() => toggleSort('rnpv')}>
              rNPV / EV{sortIndicator('rnpv')}
            </th>
            <th class="num sortable" onclick={() => toggleSort('imp_pos')} title="Market-implied PoS (Base, Bear–Bull range)">
              Imp. PoS{sortIndicator('imp_pos')}
            </th>
            <th class="num sortable" onclick={() => toggleSort('edge')} title="Evidence PoS minus Market-Implied PoS (percentage points)">
              Edge{sortIndicator('edge')}
            </th>
            <th class="num sortable" onclick={() => toggleSort('funds')}>
              Funds{sortIndicator('funds')}
            </th>
            <th class="sortable" onclick={() => toggleSort('catalyst')}>
              Next Catalyst{sortIndicator('catalyst')}
            </th>
            <th class="num sortable" onclick={() => toggleSort('upside')}>
              FV / Street{sortIndicator('upside')}
            </th>
            <th class="sortable" onclick={() => toggleSort('scorecard')} title="7-Rule Biotech Investment Scorecard">
              7-Rule{sortIndicator('scorecard')}
            </th>
          </tr>
        </thead>
        <tbody>
          {#each filteredRows as row (row.asset.id)}
            {@const price = row.quote?.price ?? null}
            {@const runway = row.runway}
            {@const ccy = runway?.reporting_currency || row.asset.currency}
            {@const fvUp = calcUpside(row.thesis?.fair_value, price)}
            {@const streetUp = calcUpside(row.fundamentals?.target_mean, price)}
            {@const moaSub = [
              row.targets?.slice(0, 3).join(', '),
              row.lead_modality ? MODALITY_SHORT_LABELS[row.lead_modality] : null,
            ]
              .filter(Boolean)
              .join(' · ')}
            {@const impTooltip = [
              row.implied_pos_bear_pct && row.implied_pos_bull_pct
                ? `Bear–Bull: ${row.implied_pos_bear_pct}%–${row.implied_pos_bull_pct}%`
                : null,
              row.up_down_skew ? `Skew: ${row.up_down_skew}×` : null,
              ...(row.mispricing_signals ?? []).map((s) => MISPRICING_SIGNAL_LABELS[s] ?? s),
              ...(row.financing_flags ?? []).map((f) => FINANCING_TRAP_LABELS[f] ?? f),
              row.smart_money_filing_age_days != null
                ? `13F age: ${row.smart_money_filing_age_days}d`
                : null,
            ]
              .filter(Boolean)
              .join(' · ')}
            {@const edgeVal = parseOptionalNum(row.pos_edge_pp)}
            {@const hasDilutionTrap = (row.financing_flags ?? []).some(
              (f) => f === 'pre_catalyst_dilution_cliff' || f === 'fake_below_cash_mirage',
            )}
            {@const hasFreeOption = row.mispricing_signals?.includes('free_option_moa') ?? false}
            <tr
              style="cursor:pointer"
              tabindex="0"
              onclick={() => onOpenAsset(row.asset)}
              onkeydown={(e) => {
                if (e.target !== e.currentTarget) return;
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  onOpenAsset(row.asset);
                }
              }}
              title="Open {assetSymbol(row.asset)}"
            >
              <td>
                <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                  <strong class="mono">{assetSymbol(row.asset)}</strong>
                  {#if row.is_held}
                    <span class="scope-pill held">HELD</span>
                  {/if}
                  {#if row.is_watchlisted}
                    <span class="scope-pill watch">WATCH</span>
                  {/if}
                  {#if row.operational_distress_level}
                    <span
                      class="moa-dot {row.operational_distress_level === 'high' ? 'bad' : 'warn'}"
                      title={`Operational distress convergence (${row.operational_distress_level})`}
                    ></span>
                  {/if}
                </div>
                <div class="muted" style="font-size:11.5px;max-width:160px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">
                  {row.asset.name}
                </div>
                {#if moaSub}
                  <div class="matrix-moa-sub" title={moaSub}>{moaSub}</div>
                {/if}
              </td>

              <td>
                {#if row.thesis}
                  <span class="consensus-pill {stanceClass(row.thesis.stance)}">
                    {row.thesis.stance}
                  </span>
                  <div
                    class="dim"
                    style="font-size:11px;text-transform:capitalize;margin-top:2px"
                  >
                    {row.thesis.conviction}
                  </div>
                {:else}
                  <span class="dim">—</span>
                {/if}
              </td>

              <td style="white-space:nowrap">
                {#if row.lead_stage}
                  <div style="display:flex;align-items:center;gap:5px">
                    <span class="stage-pill {row.lead_stage}">{stageShort(row.lead_stage)}</span>
                    {#if row.lead_trial_rigor_grade}
                      <span
                        class="rigor-pill grade-{row.lead_trial_rigor_grade.toLowerCase()}"
                        style="cursor:default;padding:1px 5px;font-size:10px"
                        title={`Lead trial design rigor: ${row.lead_trial_rigor_grade} (${row.lead_trial_rigor_score ?? '—'}/100)`}
                      >
                        {row.lead_trial_rigor_grade}
                      </span>
                    {/if}
                    {#if row.lead_translational_grade}
                      <span
                        class="rigor-pill grade-{row.lead_translational_grade.toLowerCase()}"
                        style="cursor:default;padding:1px 5px;font-size:10px"
                        title={`Lead translational fidelity grade: ${row.lead_translational_grade}`}
                      >
                        T:{row.lead_translational_grade}
                      </span>
                    {/if}
                  </div>
                  {#if row.program_count > 1 || row.trial_count > 0 || row.lead_evidence_pos_pct || (row.fda_boxed_warning_count ?? 0) > 0}
                    <div class="dim mono" style="font-size:10.5px;margin-top:2px">
                      {row.program_count}p · {row.trial_count}t{#if row.lead_evidence_pos_pct} · Ev {row.lead_evidence_pos_pct}%{/if}{#if (row.fda_boxed_warning_count ?? 0) > 0} · <span class="down" title="Pinned FDA class Boxed Warning">Box</span>{/if}
                    </div>
                  {/if}
                {:else if row.trial_count > 0}
                  <div style="display:flex;align-items:center;gap:5px">
                    <span class="dim mono" style="font-size:11px">{row.trial_count} trial{row.trial_count === 1 ? '' : 's'}</span>
                    {#if row.lead_trial_rigor_grade}
                      <span
                        class="rigor-pill grade-{row.lead_trial_rigor_grade.toLowerCase()}"
                        style="cursor:default;padding:1px 5px;font-size:10px"
                        title={`Lead trial design rigor: ${row.lead_trial_rigor_grade} (${row.lead_trial_rigor_score ?? '—'}/100)`}
                      >
                        {row.lead_trial_rigor_grade}
                      </span>
                    {/if}
                  </div>
                {:else}
                  <span class="dim">—</span>
                {/if}
              </td>

              <td class="num mono" style="white-space:nowrap">
                {price ? fmtMoney(price, row.asset.currency) : '—'}
              </td>

              <td class="num mono matrix-runway-cell" style="white-space:nowrap">
                {#if runway}
                  {@const rwTooltip = [
                    runway.reported_runway_months &&
                    runway.reported_runway_months !== runway.runway_months &&
                    runway.anchor_date
                      ? `${runway.runway_months}m est. today (${runway.reported_runway_months}m as of ${runway.anchor_date})`
                      : runway.runway_months
                        ? `Runway: ${runway.runway_months}m`
                        : null,
                    runway.total_cash
                      ? `Cash: ${fmtCompactMoney(runway.total_cash, ccy)}${runway.cash_is_override ? ' (PF)' : ''}`
                      : null,
                    runway.status === 'cash_flow_positive'
                      ? 'Cash-flow positive'
                      : runway.effective_quarterly_burn
                        ? `Burn/Q: ${fmtCompactMoney(runway.effective_quarterly_burn, ccy)}${runway.burn_is_override ? ' (PF)' : ''}`
                        : null,
                    runway.dilution_1y_pct ? `1Y Dil.: ${fmtPct(runway.dilution_1y_pct, true, 1)}` : null,
                    row.filing_count > 0 ? `${row.filing_count} SEC filings` : null,
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                  <button
                    type="button"
                    class="cell-jump num"
                    title={rwTooltip || `Open ${assetSymbol(row.asset)} Filings & Runway`}
                    onclick={(e) => {
                      e.stopPropagation();
                      onOpenAsset(row.asset, { viewMode: 'research', researchSubTab: 'filings' });
                    }}
                  >
                    <div>
                      {#if runway.status === 'cash_flow_positive'}
                        <span class="runway-pill cash_flow_positive">CF+</span>
                      {:else if runway.runway_months}
                        <span class="runway-pill {runway.tier}">
                          {runway.runway_months}m · {tierShort(runway.tier)}
                        </span>
                      {:else}
                        <span class="dim">—</span>
                      {/if}
                    </div>
                    {#if runway.total_cash || runway.effective_quarterly_burn || runway.dilution_1y_pct}
                      <div class="matrix-imp-sub">
                        {#if runway.total_cash}{fmtCompactMoney(runway.total_cash, ccy)}{/if}{#if runway.status !== 'cash_flow_positive' && runway.effective_quarterly_burn} · -{fmtCompactMoney(runway.effective_quarterly_burn, ccy)}/Q{/if}{#if runway.dilution_1y_pct && num(runway.dilution_1y_pct) > 15} · <span class="down">{fmtPct(runway.dilution_1y_pct, true, 0)}</span>{/if}
                      </div>
                    {/if}
                  </button>
                {:else}
                  <span class="dim">—</span>
                {/if}
              </td>

              <td class="num mono" style="white-space:nowrap">
                {#if row.pipeline_to_ev_ratio}
                  <button
                    type="button"
                    class="cell-jump num"
                    title="Open {assetSymbol(row.asset)} Pipeline & Trials"
                    onclick={(e) => {
                      e.stopPropagation();
                      onOpenAsset(row.asset, { viewMode: 'research', researchSubTab: 'pipeline' });
                    }}
                  >
                    <span
                      class={num(row.pipeline_to_ev_ratio) >= 1.2
                        ? 'up'
                        : num(row.pipeline_to_ev_ratio) < 0.7
                          ? 'down'
                          : ''}
                    >
                      {row.pipeline_to_ev_ratio}×
                    </span>
                    {#if row.total_pipeline_value_usd}
                      <div class="dim" style="font-size:10.5px">
                        {fmtCompactMoney(row.total_pipeline_value_usd, 'USD')}
                      </div>
                    {/if}
                    {#if row.evidence_pipeline_to_ev_ratio && row.evidence_pipeline_to_ev_ratio !== row.pipeline_to_ev_ratio}
                      <div class="dim" style="font-size:10px" title="Evidence-anchored PoS rNPV / EV">
                        Ev {row.evidence_pipeline_to_ev_ratio}×
                      </div>
                    {/if}
                  </button>
                {:else if row.evidence_pipeline_to_ev_ratio}
                  <button
                    type="button"
                    class="cell-jump num"
                    title="Evidence-anchored PoS rNPV / EV — open {assetSymbol(row.asset)} Pipeline"
                    onclick={(e) => {
                      e.stopPropagation();
                      onOpenAsset(row.asset, { viewMode: 'research', researchSubTab: 'pipeline' });
                    }}
                  >
                    <span class="muted">Ev {row.evidence_pipeline_to_ev_ratio}×</span>
                    {#if row.evidence_pipeline_value_usd}
                      <div class="dim" style="font-size:10.5px">
                        {fmtCompactMoney(row.evidence_pipeline_value_usd, 'USD')}
                      </div>
                    {/if}
                  </button>
                {:else if row.total_pipeline_value_usd}
                  <span>{fmtCompactMoney(row.total_pipeline_value_usd, 'USD')}</span>
                {:else if row.evidence_pipeline_value_usd}
                  <span class="muted">Ev {fmtCompactMoney(row.evidence_pipeline_value_usd, 'USD')}</span>
                {:else}
                  <span class="dim">—</span>
                {/if}
              </td>

              <td class="num mono matrix-imp-cell" title={impTooltip || undefined}>
                {#if row.implied_pos_base_pct}
                  <div>{row.implied_pos_base_pct}%</div>
                  {#if row.implied_pos_bear_pct && row.implied_pos_bull_pct}
                    <div class="matrix-imp-sub">
                      {row.implied_pos_bear_pct}–{row.implied_pos_bull_pct}%
                    </div>
                  {/if}
                {:else}
                  <span class="dim">—</span>
                {/if}
              </td>

              <td class="num mono matrix-imp-cell" title={impTooltip || undefined}>
                {#if edgeVal !== null}
                  <span class={edgeVal >= 10 ? 'up' : edgeVal <= -10 ? 'down' : 'muted'}>
                    {edgeVal > 0 ? `+${row.pos_edge_pp}` : row.pos_edge_pp}pp
                  </span>
                {:else}
                  <span class="dim">—</span>
                {/if}
                {#if hasFreeOption || hasDilutionTrap}
                  <span class="matrix-signal-dot-row">
                    {#if hasFreeOption}
                      <span class="moa-dot good" title="Free option MoA"></span>
                    {/if}
                    {#if hasDilutionTrap}
                      <span class="moa-dot warn" title="Financing / dilution trap"></span>
                    {/if}
                  </span>
                {/if}
                {#if row.up_down_skew}
                  <div class="matrix-imp-sub">{row.up_down_skew}× skew</div>
                {/if}
              </td>

              <td class="num mono" style="white-space:nowrap">
                {#if row.tracked_funds_count > 0}
                  <span>{row.tracked_funds_count}</span>
                  {#if row.tracked_funds_added_count > 0}
                    <span class="up" style="margin-left:4px;font-size:11px" title="Funds added or initiated last quarter">
                      +{row.tracked_funds_added_count}
                    </span>
                  {/if}
                {:else}
                  <span class="dim">—</span>
                {/if}
              </td>

              <td style="max-width:152px">
                {#if row.next_catalyst}
                  <button
                    type="button"
                    class="cell-jump"
                    title="Open {assetSymbol(row.asset)} Catalysts"
                    onclick={(e) => {
                      e.stopPropagation();
                      onOpenAsset(row.asset, { viewMode: 'research', researchSubTab: 'catalysts' });
                    }}
                  >
                    <div style="display:flex;align-items:center;gap:5px;flex-wrap:wrap">
                      <span class="mono" style="font-size:11.5px;font-weight:600">
                        {row.next_catalyst.date_label}
                      </span>
                      {#if row.next_catalyst_days !== null && row.next_catalyst_days !== undefined}
                        <span
                          class="countdown-pill"
                          class:soon={row.next_catalyst_days >= 0 && row.next_catalyst_days <= 30}
                          class:overdue={row.next_catalyst_days < 0}
                        >
                          {row.next_catalyst_days === 0
                            ? 'Today'
                            : row.next_catalyst_days > 0
                              ? `${row.next_catalyst_days}d`
                              : `${Math.abs(row.next_catalyst_days)}d late`}
                        </span>
                      {/if}
                      {#if (row.overdue_catalyst_count ?? 0) > 0 && (row.next_catalyst_days ?? 0) >= 0}
                        <span
                          class="countdown-pill overdue"
                          title="{row.overdue_catalyst_count} past catalyst(s) still marked upcoming"
                        >
                          +{row.overdue_catalyst_count} late
                        </span>
                      {/if}
                    </div>
                    <div
                      class="muted"
                      style="font-size:11px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:142px"
                      title={row.next_catalyst.title}
                    >
                      {row.next_catalyst.title}
                    </div>
                  </button>
                {:else}
                  <span class="dim">—</span>
                {/if}
              </td>

              <td class="num mono" style="font-size:11.5px;white-space:nowrap">
                {#if row.thesis?.fair_value}
                  <div>
                    FV {fmtMoney(row.thesis.fair_value, row.asset.currency)}
                    {#if fvUp !== null}
                      <span class={signClass(fvUp)} style="font-size:11px">
                        ({fmtPct(fvUp, true, 0)})
                      </span>
                    {/if}
                  </div>
                {/if}
                {#if row.fundamentals?.target_mean}
                  <div class="muted">
                    PT {fmtMoney(row.fundamentals.target_mean, row.asset.currency)}
                    {#if streetUp !== null}
                      <span class={signClass(streetUp)} style="font-size:11px">
                        ({fmtPct(streetUp, true, 0)})
                      </span>
                    {/if}
                  </div>
                {/if}
                {#if !row.thesis?.fair_value && !row.fundamentals?.target_mean}
                  <span class="dim">—</span>
                {/if}
              </td>

              <td style="white-space:nowrap">
                {#if row.scorecard}
                  {@const sc = row.scorecard}
                  <button
                    type="button"
                    class="cell-jump"
                    title="{assetSymbol(row.asset)} 7-Rule Scorecard: Grade {sc.overall_grade} ({sc.pass_count}P · {sc.watch_count}W · {sc.fail_count}F · {sc.needs_data_count}ND)"
                    onclick={(e) => {
                      e.stopPropagation();
                      onOpenAsset(row.asset, { viewMode: 'research', researchSubTab: 'scorecard' });
                    }}
                  >
                    <div style="display:flex;align-items:center;gap:5px">
                      <span
                        class="rigor-pill grade-{sc.overall_grade === '—' ? 'c' : sc.overall_grade.toLowerCase()}"
                        style="padding:1px 5px;font-size:10.5px"
                      >
                        {sc.overall_grade}
                      </span>
                      {#if sc.overall_score_pct}
                        <span class="mono" style="font-size:11px">{sc.overall_score_pct}%</span>
                      {/if}
                    </div>
                    <div style="display:flex;align-items:center;gap:3px;margin-top:3px">
                      {#each sc.rule_statuses as st, idx (idx)}
                        <span
                          class="moa-dot {st === 'pass' ? 'good' : st === 'watch' ? 'warn' : st === 'fail' ? 'bad' : ''}"
                          style={st === 'needs_data' ? 'background:var(--border-strong)' : ''}
                          title={`Rule ${idx + 1}: ${st}`}
                        ></span>
                      {/each}
                    </div>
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
</section>
