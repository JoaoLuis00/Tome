<script lang="ts">
  import { api } from '../../lib/api';
  import { fmtCompact, fmtPct, num } from '../../lib/format';
  import { researchApi } from '../../lib/researchApi';
  import type {
    FundCategory,
    FundHoldingDiff,
    FundHoldingsResponse,
    FundPositionAction,
    FundSearchHit,
    PutCall,
    SmartMoneyConsensusResponse,
    SmartMoneyConsensusRow,
    TrackedFundSummary,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';

  interface Props {
    refreshTick: number;
    onOpenAsset: (asset: Asset) => void;
  }

  let { refreshTick, onOpenAsset }: Props = $props();

  type SubView = 'quarter' | 'consensus' | 'manage';
  type ActionFilter = 'all' | FundPositionAction;
  type LegFilter = 'equity' | 'all' | 'options';
  type QuarterSort = 'value' | 'weight' | 'shares' | 'delta' | 'ticker';
  type ConsensusFilter = 'all' | 'multi' | 'new' | 'added' | 'in_tome';

  let subView = $state<SubView>('quarter');
  let funds = $state<TrackedFundSummary[]>([]);
  let assetsById = $state<Map<string, Asset>>(new Map());
  let assetsByTicker = $state<Map<string, Asset>>(new Map());
  let loadingFunds = $state(true);
  let bannerMsg = $state<string | null>(null);
  let errorMsg = $state<string | null>(null);

  // Quarter view state
  let selectedFundId = $state<string>('');
  let selectedPeriod = $state<string>('');
  let holdingsData = $state<FundHoldingsResponse | null>(null);
  let loadingHoldings = $state(false);
  let syncingFundId = $state<string | null>(null);
  let syncAllProgress = $state<string | null>(null);
  let actionFilter = $state<ActionFilter>('all');
  let legFilter = $state<LegFilter>('equity');
  let quarterQuery = $state('');
  let quarterSort = $state<QuarterSort>('value');
  let quarterSortDir = $state<'asc' | 'desc'>('desc');

  // Inline CUSIP -> Ticker override editor
  let mappingCusip = $state<string | null>(null);
  let mappingTickerDraft = $state('');
  let savingMapping = $state(false);
  let openingTicker = $state<string | null>(null);

  // Consensus state
  let consensusData = $state<SmartMoneyConsensusResponse | null>(null);
  let loadingConsensus = $state(false);
  let consensusEquityOnly = $state(true);
  let consensusFilter = $state<ConsensusFilter>('all');
  let consensusQuery = $state('');

  // Manage Funds state
  let secSearchQuery = $state('');
  let secSearchHits = $state<FundSearchHit[]>([]);
  let searchingSec = $state(false);
  let newCik = $state('');
  let newName = $state('');
  let newShortName = $state('');
  let newCategory = $state<FundCategory>('biotech_specialist');
  let addingFund = $state(false);

  const selectedFund = $derived(funds.find((f) => f.id === selectedFundId) ?? null);
  const trackedCiks = $derived(new Set(funds.map((f) => f.cik)));

  async function loadBaseData() {
    loadingFunds = true;
    errorMsg = null;
    try {
      const [fundList, assetList] = await Promise.all([
        researchApi.listFunds(),
        api.listAssets(),
      ]);
      funds = fundList;
      const byId = new Map<string, Asset>();
      const byTicker = new Map<string, Asset>();
      for (const a of assetList) {
        byId.set(a.id, a);
        byTicker.set(a.ticker.toUpperCase(), a);
      }
      assetsById = byId;
      assetsByTicker = byTicker;

      if (!selectedFundId || !fundList.some((f) => f.id === selectedFundId)) {
        const syncedFirst = fundList.find((f) => f.filing_count > 0) ?? fundList[0];
        selectedFundId = syncedFirst?.id ?? '';
        selectedPeriod = '';
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to load tracked funds';
    } finally {
      loadingFunds = false;
    }
  }

  async function loadQuarterHoldings(fundId: string, period?: string) {
    if (!fundId) {
      holdingsData = null;
      return;
    }
    loadingHoldings = true;
    errorMsg = null;
    try {
      const res = await researchApi.getFundHoldings(fundId, period || undefined);
      holdingsData = res;
      if (!period && res.available_periods.length > 0) {
        selectedPeriod = res.available_periods[0];
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to load 13F holdings';
    } finally {
      loadingHoldings = false;
    }
  }

  async function loadConsensus() {
    loadingConsensus = true;
    errorMsg = null;
    try {
      consensusData = await researchApi.getFundsConsensus(consensusEquityOnly);
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to load Smart Money Consensus';
    } finally {
      loadingConsensus = false;
    }
  }

  $effect(() => {
    const _tick = refreshTick;
    void loadBaseData();
  });

  $effect(() => {
    const id = selectedFundId;
    const p = selectedPeriod;
    if (subView === 'quarter' && id) {
      void loadQuarterHoldings(id, p);
    }
  });

  $effect(() => {
    const _eq = consensusEquityOnly;
    if (subView === 'consensus') {
      void loadConsensus();
    }
  });

  async function handleSyncFund(fundId: string) {
    if (syncingFundId) return;
    syncingFundId = fundId;
    errorMsg = null;
    bannerMsg = null;
    try {
      const res = await researchApi.syncFund(fundId, 4);
      const fundLabel = funds.find((f) => f.id === fundId)?.short_name ?? res.cik;
      const warnSuffix = res.cusip_warning ? ` (${res.cusip_warning})` : '';
      bannerMsg = `Synced ${fundLabel}: ${res.filings_synced} filings (${res.quarters_synced} quarters), ${res.holdings_saved} rows, ${res.cusips_resolved} CUSIPs mapped${warnSuffix}`;
      await loadBaseData();
      if (subView === 'quarter' && selectedFundId === fundId) {
        selectedPeriod = '';
        await loadQuarterHoldings(fundId);
      } else if (subView === 'consensus') {
        await loadConsensus();
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to sync 13F filings';
    } finally {
      syncingFundId = null;
    }
  }

  async function handleSyncAllEnabled() {
    if (syncingFundId || syncAllProgress) return;
    const targets = funds.filter((f) => f.enabled);
    if (targets.length === 0) return;
    errorMsg = null;
    bannerMsg = null;
    let okCount = 0;
    const failures: string[] = [];
    for (let i = 0; i < targets.length; i++) {
      const f = targets[i];
      syncAllProgress = `Syncing ${f.short_name} (${i + 1}/${targets.length})…`;
      try {
        await researchApi.syncFund(f.id, 4);
        okCount += 1;
      } catch (err) {
        const msg = err instanceof Error ? err.message : 'sync error';
        failures.push(`${f.short_name}: ${msg}`);
      }
    }
    syncAllProgress = null;
    await loadBaseData();
    if (subView === 'consensus') {
      await loadConsensus();
    } else if (subView === 'quarter' && selectedFundId) {
      selectedPeriod = '';
      await loadQuarterHoldings(selectedFundId);
    }
    if (failures.length > 0) {
      errorMsg = `Synced ${okCount}/${targets.length} funds. Errors: ${failures.join(' · ')}`;
    } else {
      bannerMsg = `Synced all ${okCount} enabled specialist funds.`;
    }
  }

  async function openOrAddTicker(ticker: string, assetId?: string | null) {
    const clean = ticker.trim().toUpperCase();
    if (!clean) return;
    const existing =
      (assetId ? assetsById.get(assetId) : undefined) ?? assetsByTicker.get(clean);
    if (existing) {
      onOpenAsset(existing);
      return;
    }
    openingTicker = clean;
    errorMsg = null;
    try {
      const created = await api.createAsset(clean);
      assetsById = new Map(assetsById).set(created.id, created);
      assetsByTicker = new Map(assetsByTicker).set(created.ticker.toUpperCase(), created);
      onOpenAsset(created);
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : `Could not open ${clean}`;
    } finally {
      openingTicker = null;
    }
  }

  function startMapping(h: FundHoldingDiff) {
    mappingCusip = h.cusip;
    mappingTickerDraft = h.ticker ?? '';
  }

  async function saveMapping(cusip: string) {
    savingMapping = true;
    errorMsg = null;
    try {
      await researchApi.putCusipMapping(cusip, {
        ticker: mappingTickerDraft.trim() || null,
      });
      mappingCusip = null;
      mappingTickerDraft = '';
      if (selectedFundId) {
        await loadQuarterHoldings(selectedFundId, selectedPeriod || undefined);
      }
      if (subView === 'consensus') {
        await loadConsensus();
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to save CUSIP mapping';
    } finally {
      savingMapping = false;
    }
  }

  async function handleSecSearch(e: SubmitEvent) {
    e.preventDefault();
    const q = secSearchQuery.trim();
    if (!q) return;
    searchingSec = true;
    errorMsg = null;
    try {
      secSearchHits = await researchApi.searchFunds(q);
      if (secSearchHits.length === 0) {
        bannerMsg = `No SEC 13F managers matched "${q}".`;
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'SEC manager search failed';
    } finally {
      searchingSec = false;
    }
  }

  async function handleAddFund(
    cik: string,
    name: string,
    shortName?: string,
    category: FundCategory = 'biotech_specialist',
  ) {
    addingFund = true;
    errorMsg = null;
    bannerMsg = null;
    try {
      const created = await researchApi.createFund({
        cik,
        name,
        short_name: shortName?.trim() || undefined,
        category,
      });
      bannerMsg = `Added ${created.short_name} (CIK ${created.cik}). Click Sync 13F to fetch quarterly holdings.`;
      newCik = '';
      newName = '';
      newShortName = '';
      await loadBaseData();
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to add fund';
    } finally {
      addingFund = false;
    }
  }

  async function handleManualAddSubmit(e: SubmitEvent) {
    e.preventDefault();
    if (!newCik.trim() || !newName.trim()) return;
    await handleAddFund(newCik.trim(), newName.trim(), newShortName.trim(), newCategory);
  }

  async function handleToggleEnabled(fund: TrackedFundSummary) {
    errorMsg = null;
    try {
      await researchApi.updateFund(fund.id, { enabled: !fund.enabled });
      await loadBaseData();
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to update fund';
    }
  }

  async function handleDeleteFund(fund: TrackedFundSummary) {
    errorMsg = null;
    try {
      await researchApi.deleteFund(fund.id);
      if (selectedFundId === fund.id) {
        selectedFundId = '';
        selectedPeriod = '';
        holdingsData = null;
      }
      await loadBaseData();
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : 'Failed to delete fund';
    }
  }

  function toggleQuarterSort(key: QuarterSort) {
    if (quarterSort === key) {
      quarterSortDir = quarterSortDir === 'asc' ? 'desc' : 'asc';
    } else {
      quarterSort = key;
      quarterSortDir = key === 'ticker' ? 'asc' : 'desc';
    }
  }

  function qSortIcon(key: QuarterSort): string {
    if (quarterSort !== key) return '';
    return quarterSortDir === 'asc' ? ' ▲' : ' ▼';
  }

  const filteredHoldings = $derived.by(() => {
    const all = holdingsData?.summary?.holdings ?? [];
    const q = quarterQuery.trim().toLowerCase();
    const list = all.filter((h) => {
      if (actionFilter !== 'all' && h.action !== actionFilter) return false;
      if (legFilter === 'equity' && h.put_call !== 'equity') return false;
      if (legFilter === 'options' && h.put_call === 'equity') return false;
      if (!q) return true;
      return (
        (h.ticker?.toLowerCase().includes(q) ?? false) ||
        h.issuer_name.toLowerCase().includes(q) ||
        h.cusip.toLowerCase().includes(q)
      );
    });
    const dir = quarterSortDir === 'asc' ? 1 : -1;
    return [...list].sort((a, b) => {
      switch (quarterSort) {
        case 'ticker':
          return dir * (a.ticker ?? a.issuer_name).localeCompare(b.ticker ?? b.issuer_name);
        case 'shares':
          return dir * (num(a.shares) - num(b.shares));
        case 'weight':
          return dir * (num(a.portfolio_weight_pct) - num(b.portfolio_weight_pct));
        case 'delta':
          return dir * (num(a.value_delta_usd) - num(b.value_delta_usd));
        case 'value':
        default:
          return dir * (num(a.value_usd) - num(b.value_usd));
      }
    });
  });

  const filteredConsensus = $derived.by(() => {
    const all = consensusData?.rows ?? [];
    const q = consensusQuery.trim().toLowerCase();
    return all.filter((r: SmartMoneyConsensusRow) => {
      if (consensusFilter === 'multi' && r.holders_count < 2) return false;
      if (consensusFilter === 'new' && r.new_count === 0) return false;
      if (consensusFilter === 'added' && r.new_count + r.added_count === 0) return false;
      if (
        consensusFilter === 'in_tome' &&
        !r.asset_id &&
        !(r.ticker && assetsByTicker.has(r.ticker.toUpperCase()))
      ) {
        return false;
      }
      if (!q) return true;
      return (
        (r.ticker?.toLowerCase().includes(q) ?? false) ||
        r.issuer_name.toLowerCase().includes(q) ||
        r.cusip.toLowerCase().includes(q) ||
        r.funds.some((f) => f.short_name.toLowerCase().includes(q))
      );
    });
  });

  function fmtUsd(val: string | number | null | undefined): string {
    if (val === null || val === undefined || val === '') return '—';
    const n = typeof val === 'number' ? val : num(val);
    if (!Number.isFinite(n)) return '—';
    const sign = n < 0 ? '-' : '';
    return `${sign}$${fmtCompact(Math.abs(n))}`;
  }

  function fmtSignedUsd(val: string): string {
    const n = num(val);
    if (!Number.isFinite(n) || n === 0) return '—';
    const sign = n > 0 ? '+' : '-';
    return `${sign}$${fmtCompact(Math.abs(n))}`;
  }

  function actionLabel(action: FundPositionAction, deltaPct?: string | null): string {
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
</script>

<section class="res-card">
  <div class="res-card-head" style="flex-wrap:wrap;gap:10px">
    <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
      <span class="micro-label">Specialist Hedge Funds (SEC 13F-HR)</span>
      <div class="mode-seg" role="tablist" aria-label="Hedge Fund Views">
        <button
          type="button"
          role="tab"
          aria-selected={subView === 'quarter'}
          class="mode-seg-btn"
          class:active={subView === 'quarter'}
          onclick={() => (subView = 'quarter')}
        >
          Fund Quarter View
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={subView === 'consensus'}
          class="mode-seg-btn"
          class:active={subView === 'consensus'}
          onclick={() => (subView = 'consensus')}
        >
          Smart Money Consensus
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={subView === 'manage'}
          class="mode-seg-btn"
          class:active={subView === 'manage'}
          onclick={() => (subView = 'manage')}
        >
          Tracked Funds ({funds.length})
        </button>
      </div>
    </div>

    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      {#if syncAllProgress}
        <span class="dim mono" style="font-size:12px">{syncAllProgress}</span>
      {/if}
      <button
        type="button"
        class="btn btn-ghost"
        style="padding:5px 10px;font-size:12px"
        disabled={!!syncingFundId || !!syncAllProgress || funds.filter((f) => f.enabled).length === 0}
        onclick={handleSyncAllEnabled}
      >
        {syncAllProgress ? 'Syncing…' : 'Sync All Enabled'}
      </button>
    </div>
  </div>

  {#if errorMsg}
    <div class="form-error" style="margin-bottom:10px">{errorMsg}</div>
  {/if}
  {#if bannerMsg}
    <div class="fund-banner" style="margin-bottom:10px">{bannerMsg}</div>
  {/if}

  {#if subView === 'quarter'}
    <!-- Fund + Quarter Selector Toolbar -->
    <div class="fund-toolbar">
      <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
        <select
          class="input"
          style="min-width:210px;padding:5px 8px;font-size:12.5px"
          aria-label="Select tracked fund"
          bind:value={selectedFundId}
          onchange={() => {
            selectedPeriod = '';
            actionFilter = 'all';
          }}
        >
          {#each funds as f (f.id)}
            <option value={f.id}>
              {f.short_name} {f.latest_period ? `(${f.latest_period})` : '(not synced)'}
            </option>
          {/each}
        </select>

        {#if holdingsData && holdingsData.available_periods.length > 0}
          <select
            class="input mono"
            style="min-width:135px;padding:5px 8px;font-size:12.5px"
            aria-label="Select 13F quarter"
            bind:value={selectedPeriod}
          >
            {#each holdingsData.available_periods as p (p)}
              <option value={p}>{p}</option>
            {/each}
          </select>
        {/if}

        <button
          type="button"
          class="btn btn-primary"
          style="padding:5px 11px;font-size:12px"
          disabled={!selectedFundId || !!syncingFundId || !!syncAllProgress}
          onclick={() => selectedFundId && handleSyncFund(selectedFundId)}
        >
          {syncingFundId === selectedFundId ? 'Syncing 13F…' : 'Sync 13F'}
        </button>

        {#if selectedFund}
          <span class="dim mono" style="font-size:11.5px">CIK {selectedFund.cik}</span>
        {/if}
      </div>

      <input
        class="input"
        style="width:190px;padding:5px 8px;font-size:12px"
        placeholder="Filter ticker, issuer, CUSIP…"
        bind:value={quarterQuery}
      />
    </div>

    {#if loadingFunds || loadingHoldings}
      <div class="empty-state" style="padding:24px">Loading 13F holdings…</div>
    {:else if !holdingsData?.summary}
      <div class="empty-state" style="padding:28px">
        <div style="color:var(--fg);font-weight:500">
          No 13F-HR filings cached for {selectedFund?.short_name ?? 'this fund'} yet
        </div>
        <div style="font-size:13px;max-width:520px">
          Click <strong>Sync 13F</strong> to pull the last 4 quarters from SEC EDGAR and map
          CUSIPs to tickers via OpenFIGI (requires SEC User-Agent in Settings; optional free
          OpenFIGI API key increases mapping speed).
        </div>
      </div>
    {:else}
      {@const s = holdingsData.summary}
      <!-- KPI Strip -->
      <div class="fund-kpi-strip">
        <div class="fund-kpi">
          <span class="micro-label">13F Value ({s.period_of_report})</span>
          <div class="mono" style="font-size:15px;font-weight:600">{fmtUsd(s.total_value_usd)}</div>
          <span class="dim mono" style="font-size:11px">Filed {s.filing_date}</span>
        </div>
        <div class="fund-kpi">
          <span class="micro-label">Positions</span>
          <div class="mono" style="font-size:15px;font-weight:600">{s.total_positions}</div>
          <span class="dim mono" style="font-size:11px">
            {s.prior_period_of_report ? `vs ${s.prior_period_of_report}` : 'First cached quarter'}
          </span>
        </div>
        <div class="fund-kpi">
          <span class="micro-label">New / Added</span>
          <div class="mono up" style="font-size:15px;font-weight:600">
            {s.new_count} / {s.added_count}
          </div>
          <span class="dim" style="font-size:11px">QoQ increases</span>
        </div>
        <div class="fund-kpi">
          <span class="micro-label">Trimmed / Exited</span>
          <div class="mono down" style="font-size:15px;font-weight:600">
            {s.trimmed_count} / {s.exited_count}
          </div>
          <span class="dim" style="font-size:11px">QoQ reductions</span>
        </div>
      </div>

      <!-- Filter Chips -->
      <div class="fund-filter-bar">
        <div style="display:flex;gap:5px;flex-wrap:wrap">
          {#each [
            { key: 'all', label: `All (${s.holdings.length})` },
            { key: 'new', label: `New (${s.new_count})` },
            { key: 'added', label: `Added (${s.added_count})` },
            { key: 'trimmed', label: `Trimmed (${s.trimmed_count})` },
            { key: 'exited', label: `Exited (${s.exited_count})` },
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

        <div style="display:flex;gap:5px;flex-wrap:wrap">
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
        </div>
      </div>

      {#if filteredHoldings.length === 0}
        <div class="empty-state" style="padding:20px;font-size:13px">
          No holdings match the active filters.
        </div>
      {:else}
        <div style="overflow-x:auto">
          <table class="data-table">
            <thead>
              <tr>
                <th class="sortable" onclick={() => toggleQuarterSort('ticker')}>
                  Ticker / Issuer{qSortIcon('ticker')}
                </th>
                <th>Leg</th>
                <th class="num sortable" onclick={() => toggleQuarterSort('shares')}>
                  Shares{qSortIcon('shares')}
                </th>
                <th class="num sortable" onclick={() => toggleQuarterSort('value')}>
                  Value ($){qSortIcon('value')}
                </th>
                <th class="num sortable" onclick={() => toggleQuarterSort('weight')}>
                  % Fund{qSortIcon('weight')}
                </th>
                <th class="num sortable" onclick={() => toggleQuarterSort('delta')}>
                  QoQ Δ ($){qSortIcon('delta')}
                </th>
                <th class="num">Status</th>
                <th class="num">Action</th>
              </tr>
            </thead>
            <tbody>
              {#each filteredHoldings as h (`${h.cusip}-${h.put_call}`)}
                {@const inTome =
                  !!h.asset_id || (!!h.ticker && assetsByTicker.has(h.ticker.toUpperCase()))}
                <tr>
                  <td>
                    <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                      {#if mappingCusip === h.cusip}
                        <form
                          style="display:flex;align-items:center;gap:4px"
                          onsubmit={(e) => {
                            e.preventDefault();
                            void saveMapping(h.cusip);
                          }}
                        >
                          <input
                            class="input mono"
                            style="width:76px;padding:2px 6px;font-size:12px"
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
                            onclick={() => (mappingCusip = null)}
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
                      style="font-size:11.5px;max-width:260px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap"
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
                    {#if h.share_delta !== '0' && holdingsData.summary.prior_period_of_report}
                      <div
                        class="mono {num(h.share_delta) > 0 ? 'up' : 'down'}"
                        style="font-size:10.5px"
                      >
                        {num(h.share_delta) > 0 ? '+' : '-'}{fmtCompact(Math.abs(num(h.share_delta)))}
                      </div>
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
                    {holdingsData.summary.prior_period_of_report
                      ? fmtSignedUsd(h.value_delta_usd)
                      : '—'}
                  </td>
                  <td class="num" style="white-space:nowrap">
                    <span class="fund-action-pill {h.action} mono">
                      {actionLabel(h.action, h.share_delta_pct)}
                    </span>
                  </td>
                  <td class="num" style="white-space:nowrap">
                    <div style="display:inline-flex;gap:5px;align-items:center">
                      {#if h.ticker}
                        <button
                          type="button"
                          class="btn btn-ghost"
                          style="padding:3px 7px;font-size:11.5px"
                          disabled={openingTicker === h.ticker}
                          onclick={() => h.ticker && openOrAddTicker(h.ticker, h.asset_id)}
                        >
                          {openingTicker === h.ticker ? '…' : inTome ? 'Open' : '+ Open'}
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
    {/if}
  {:else if subView === 'consensus'}
    <!-- Smart Money Consensus View -->
    <div class="fund-filter-bar" style="margin-bottom:10px">
      <div style="display:flex;gap:5px;flex-wrap:wrap;align-items:center">
        {#each [
          { key: 'all', label: 'All Securities' },
          { key: 'multi', label: 'Multi-Fund (2+)' },
          { key: 'new', label: 'New Buys' },
          { key: 'added', label: 'New or Added' },
          { key: 'in_tome', label: 'In Tome' },
        ] as chip (chip.key)}
          <button
            type="button"
            class="chip-btn"
            class:active={consensusFilter === chip.key}
            onclick={() => (consensusFilter = chip.key as ConsensusFilter)}
          >
            {chip.label}
          </button>
        {/each}
        <label class="muted" style="display:inline-flex;align-items:center;gap:5px;font-size:12px;margin-left:6px;cursor:pointer">
          <input type="checkbox" bind:checked={consensusEquityOnly} />
          Equity only
        </label>
      </div>

      <input
        class="input"
        style="width:190px;padding:5px 8px;font-size:12px"
        placeholder="Search ticker, issuer, fund…"
        bind:value={consensusQuery}
      />
    </div>

    {#if loadingConsensus}
      <div class="empty-state" style="padding:24px">Computing Smart Money Consensus…</div>
    {:else if !consensusData || consensusData.synced_funds_count === 0}
      <div class="empty-state" style="padding:28px">
        <div style="color:var(--fg);font-weight:500">No tracked funds synced yet</div>
        <div style="font-size:13px">
          Click <strong>Sync All Enabled</strong> above (or sync individual funds) to rank the
          most widely held and newly accumulated stocks across your specialist biotech funds.
        </div>
      </div>
    {:else}
      <div class="dim mono" style="font-size:11.5px;margin-bottom:8px">
        Aggregating latest 13F quarters across {consensusData.synced_funds_count} of {consensusData.total_enabled_funds} enabled funds ({filteredConsensus.length} securities shown)
      </div>

      {#if filteredConsensus.length === 0}
        <div class="empty-state" style="padding:20px;font-size:13px">
          No consensus rows match the active filter.
        </div>
      {:else}
        <div style="overflow-x:auto">
          <table class="data-table">
            <thead>
              <tr>
                <th>Ticker / Issuer</th>
                <th class="num">Funds</th>
                <th>QoQ Activity</th>
                <th class="num">Total Value</th>
                <th class="num">QoQ Net Δ</th>
                <th>Tracked Holders</th>
                <th class="num">Action</th>
              </tr>
            </thead>
            <tbody>
              {#each filteredConsensus.slice(0, 150) as row (`${row.ticker ?? row.cusip}`)}
                {@const inTome =
                  !!row.asset_id || (!!row.ticker && assetsByTicker.has(row.ticker.toUpperCase()))}
                <tr>
                  <td>
                    <div style="display:flex;align-items:center;gap:6px">
                      <strong class="mono">{row.ticker ?? row.cusip}</strong>
                      {#if inTome}
                        <span class="scope-pill watch">IN TOME</span>
                      {/if}
                    </div>
                    <div
                      class="muted"
                      style="font-size:11.5px;max-width:220px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap"
                      title={row.issuer_name}
                    >
                      {row.issuer_name}
                    </div>
                  </td>
                  <td class="num mono" style="font-weight:600">{row.holders_count}</td>
                  <td style="white-space:nowrap">
                    <div style="display:flex;gap:4px;flex-wrap:wrap">
                      {#if row.new_count > 0}
                        <span class="fund-action-pill new mono">+{row.new_count} NEW</span>
                      {/if}
                      {#if row.added_count > 0}
                        <span class="fund-action-pill added mono">+{row.added_count} ADD</span>
                      {/if}
                      {#if row.trimmed_count > 0}
                        <span class="fund-action-pill trimmed mono">-{row.trimmed_count} TRIM</span>
                      {/if}
                      {#if row.exited_count > 0}
                        <span class="fund-action-pill exited mono">{row.exited_count} EXIT</span>
                      {/if}
                      {#if row.new_count + row.added_count + row.trimmed_count + row.exited_count === 0}
                        <span class="dim mono" style="font-size:11px">Flat</span>
                      {/if}
                    </div>
                  </td>
                  <td class="num mono">{fmtUsd(row.total_value_usd)}</td>
                  <td
                    class="num mono {num(row.net_value_delta_usd) > 0
                      ? 'up'
                      : num(row.net_value_delta_usd) < 0
                        ? 'down'
                        : 'dim'}"
                  >
                    {fmtSignedUsd(row.net_value_delta_usd)}
                  </td>
                  <td>
                    <div style="display:flex;gap:4px;flex-wrap:wrap;max-width:340px">
                      {#each row.funds as fb (fb.fund_id)}
                        <span
                          class="fund-chip {fb.action}"
                          title={`${fb.short_name}: ${fmtUsd(fb.value_usd)} (${num(fb.portfolio_weight_pct).toFixed(1)}% of fund)`}
                        >
                          {fb.short_name}
                        </span>
                      {/each}
                    </div>
                  </td>
                  <td class="num" style="white-space:nowrap">
                    {#if row.ticker}
                      <button
                        type="button"
                        class="btn btn-ghost"
                        style="padding:3px 7px;font-size:11.5px"
                        disabled={openingTicker === row.ticker}
                        onclick={() => row.ticker && openOrAddTicker(row.ticker, row.asset_id)}
                      >
                        {openingTicker === row.ticker ? '…' : inTome ? 'Open' : '+ Open'}
                      </button>
                    {:else}
                      <span class="dim mono" style="font-size:11px">Unmapped</span>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    {/if}
  {:else}
    <!-- Manage Tracked Funds View -->
    <div class="fund-manage-grid">
      <!-- SEC EDGAR Manager Search -->
      <div class="fund-subpanel">
        <span class="micro-label">Search SEC EDGAR 13F Managers</span>
        <form onsubmit={handleSecSearch} style="display:flex;gap:6px;margin-top:8px">
          <input
            class="input"
            style="flex:1;padding:6px 8px;font-size:12.5px"
            placeholder="Manager name or CIK (e.g. Boxer, Avidity, 0001263508)…"
            bind:value={secSearchQuery}
          />
          <button
            type="submit"
            class="btn btn-primary"
            style="padding:6px 12px;font-size:12px"
            disabled={searchingSec || !secSearchQuery.trim()}
          >
            {searchingSec ? 'Searching…' : 'Search SEC'}
          </button>
        </form>

        {#if secSearchHits.length > 0}
          <div class="fund-search-results">
            {#each secSearchHits as hit (hit.cik)}
              {@const already = trackedCiks.has(hit.cik)}
              <div class="fund-search-row">
                <div>
                  <div style="font-size:12.5px;font-weight:500">{hit.name}</div>
                  <div class="dim mono" style="font-size:11px">CIK {hit.cik}</div>
                </div>
                <button
                  type="button"
                  class="btn btn-ghost"
                  style="padding:3px 9px;font-size:11.5px"
                  disabled={already || addingFund}
                  onclick={() => handleAddFund(hit.cik, hit.name)}
                >
                  {already ? 'Tracked' : '+ Track'}
                </button>
              </div>
            {/each}
          </div>
        {/if}
      </div>

      <!-- Manual Add by CIK -->
      <div class="fund-subpanel">
        <span class="micro-label">Add Fund Manually by CIK</span>
        <form onsubmit={handleManualAddSubmit} class="fund-add-form">
          <input
            class="input mono"
            placeholder="SEC CIK (e.g. 0001657335)"
            bind:value={newCik}
            required
          />
          <input
            class="input"
            placeholder="Full Manager Name"
            bind:value={newName}
            required
          />
          <input
            class="input"
            placeholder="Short Name (optional)"
            bind:value={newShortName}
          />
          <select class="input" bind:value={newCategory}>
            <option value="biotech_specialist">Biotech Specialist</option>
            <option value="healthcare_generalist">Healthcare Generalist</option>
            <option value="generalist">Generalist</option>
            <option value="activist">Activist</option>
            <option value="other">Other</option>
          </select>
          <button
            type="submit"
            class="btn btn-primary"
            style="padding:6px 12px;font-size:12px"
            disabled={addingFund || !newCik.trim() || !newName.trim()}
          >
            {addingFund ? 'Adding…' : 'Add Fund'}
          </button>
        </form>
      </div>
    </div>

    <!-- Tracked Funds Table -->
    <div style="overflow-x:auto;margin-top:14px">
      <table class="data-table">
        <thead>
          <tr>
            <th>Fund</th>
            <th>CIK</th>
            <th>Category</th>
            <th>Latest Qtr</th>
            <th class="num">13F Value</th>
            <th class="num">Positions</th>
            <th>Enabled</th>
            <th class="num">Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each funds as f (f.id)}
            <tr style:opacity={f.enabled ? 1 : 0.55}>
              <td>
                <div style="font-weight:500">{f.short_name}</div>
                <div class="dim" style="font-size:11px">{f.name}</div>
              </td>
              <td class="mono muted">{f.cik}</td>
              <td class="muted" style="font-size:12px">{categoryLabel(f.category)}</td>
              <td class="mono muted">{f.latest_period ?? '—'}</td>
              <td class="num mono">{fmtUsd(f.latest_total_value_usd)}</td>
              <td class="num mono">{f.latest_position_count || '—'}</td>
              <td>
                <input
                  type="checkbox"
                  checked={f.enabled}
                  aria-label="Enable {f.short_name}"
                  onchange={() => handleToggleEnabled(f)}
                />
              </td>
              <td class="num" style="white-space:nowrap">
                <div style="display:inline-flex;gap:6px">
                  <button
                    type="button"
                    class="btn btn-ghost"
                    style="padding:3px 8px;font-size:11.5px"
                    disabled={!!syncingFundId || !!syncAllProgress}
                    onclick={() => handleSyncFund(f.id)}
                  >
                    {syncingFundId === f.id ? 'Syncing…' : 'Sync'}
                  </button>
                  <button
                    type="button"
                    class="btn btn-ghost"
                    style="padding:3px 8px;font-size:11.5px"
                    onclick={() => {
                      selectedFundId = f.id;
                      selectedPeriod = '';
                      subView = 'quarter';
                    }}
                  >
                    View
                  </button>
                  <button
                    type="button"
                    class="btn btn-ghost"
                    style="padding:3px 7px;font-size:11.5px;color:var(--down)"
                    onclick={() => handleDeleteFund(f)}
                  >
                    Delete
                  </button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>
