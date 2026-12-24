<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from './lib/api';
  import { assetSymbol } from './lib/format';
  import { researchApi } from './lib/researchApi';
  import type {
    ResearchSubTab,
    TickerNavTarget,
    TrackedFund,
    TrackedFundSummary,
    WatchlistSummary,
  } from './lib/researchTypes';
  import { readStoredSize, saveStoredSize, startResizeDrag } from './lib/resize';
  import type {
    Asset,
    Portfolio,
    QuoteSummary,
    SnapshotResponse,
    TransactionEntry,
    WatchlistItem,
  } from './lib/types';
  import CommandPalette, { type HubTab, type PaletteMode } from './components/CommandPalette.svelte';
  import OverviewView from './components/OverviewView.svelte';
  import TabBar from './components/TabBar.svelte';
  import TopBar from './components/TopBar.svelte';
  import WatchlistRail from './components/WatchlistRail.svelte';

  let portfolios = $state<Portfolio[]>([]);
  let activePortfolioId = $state<string | null>(null);
  let snapshot = $state<SnapshotResponse | null>(null);
  let snapshotLoading = $state(false);
  let snapshotError = $state<string | null>(null);

  let transactions = $state<TransactionEntry[]>([]);
  let txLoading = $state(false);
  let txError = $state<string | null>(null);

  let watchlists = $state<WatchlistSummary[]>([]);
  let activeWatchlistId = $state<string | null>(null);
  let watchlist = $state<WatchlistItem[]>([]);
  let quotesByAssetId = $state<Record<string, QuoteSummary>>({});
  let assetsById = $state<Record<string, Asset>>({});
  let openTabIds = $state<string[]>([]);
  let fundsById = $state<Record<string, TrackedFundSummary>>({});
  let openFundIds = $state<string[]>([]);
  let activeTab = $state<string>('OVERVIEW');
  let txFilterPrefill = $state('');
  let txFilterTick = $state(0);

  const DEFAULT_RAIL_W = 232;
  let railOpen = $state(true);
  let railWidth = $state(readStoredSize('tome:railWidth', DEFAULT_RAIL_W, 160, 460));
  let draggingRail = $state(false);
  let offline = $state(false);
  let theme = $state<'dark' | 'light'>('dark');
  let refreshing = $state(false);
  let refreshTick = $state(0);

  let tradeModal = $state<{
    open: boolean;
    symbol?: string;
    kind?: 'buy' | 'sell' | 'dividend' | 'split';
    price?: string;
  }>({ open: false });
  let portfolioModalOpen = $state(false);
  let settingsModalOpen = $state(false);
  let commandPaletteOpen = $state(false);
  let commandPaletteMode = $state<PaletteMode>('all');
  const anyModalOpen = $derived(
    tradeModal.open || portfolioModalOpen || settingsModalOpen || commandPaletteOpen,
  );
  let unreadAlerts = $state(0);
  let researchHubInitialTab = $state<HubTab>('matrix');
  let researchHubCatalystId = $state<string | null>(null);
  let researchHubFundId = $state<string | null>(null);
  let researchHubNavTick = $state(0);
  let tickerNavTarget = $state<{
    assetId: string;
    viewMode: 'chart' | 'research';
    researchSubTab: ResearchSubTab;
    tick: number;
  } | null>(null);
  let toast = $state<string | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  async function refreshUnreadAlerts() {
    try {
      const res = await researchApi.listAlerts({ unread_only: true, limit: 1 });
      unreadAlerts = res.unread_count;
    } catch {
      // ignore transient alert badge errors
    }
  }

  function showToast(msg: string) {
    toast = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = null), 2800);
  }

  function handlePortfolioRenamed(updated: Portfolio) {
    portfolios = portfolios
      .map((p) => (p.id === updated.id ? updated : p))
      .sort((a, b) => a.name.localeCompare(b.name));
    if (snapshot && snapshot.portfolio.id === updated.id) {
      snapshot = { ...snapshot, portfolio: updated };
    }
    showToast(`Renamed portfolio to "${updated.name}"`);
  }

  function applyTheme(t: 'dark' | 'light') {
    theme = t;
    document.documentElement.setAttribute('data-theme', t);
    localStorage.setItem('tome:theme', t);
    const meta = document.querySelector('meta[name="theme-color"]');
    if (meta) {
      meta.setAttribute('content', t === 'dark' ? '#11151b' : '#f4f5f3');
    }
  }

  function persistTabs(ids: string[]) {
    localStorage.setItem('tome:openTabs', JSON.stringify(ids));
  }

  function persistFundTabs(ids: string[]) {
    localStorage.setItem('tome:openFundTabs', JSON.stringify(ids));
  }

  function registerAssets(list: Asset[]) {
    const next = { ...assetsById };
    for (const a of list) next[a.id] = a;
    assetsById = next;
  }

  function registerFunds(list: TrackedFundSummary[], pruneMissing = false) {
    const next: Record<string, TrackedFundSummary> = pruneMissing ? {} : { ...fundsById };
    for (const f of list) next[f.id] = f;
    fundsById = next;
    if (pruneMissing) {
      const surviving = openFundIds.filter((id) => id in next);
      if (surviving.length !== openFundIds.length) {
        openFundIds = surviving;
        persistFundTabs(openFundIds);
        if (activeFundId && !(activeFundId in next)) {
          activeTab = openFundIds[0] ? `FUND:${openFundIds[0]}` : 'RESEARCH';
        }
      }
    }
  }

  function registerFundMeta(fund: TrackedFund) {
    if (fundsById[fund.id]) {
      fundsById = {
        ...fundsById,
        [fund.id]: { ...fundsById[fund.id], ...fund },
      };
    } else {
      fundsById = {
        ...fundsById,
        [fund.id]: {
          ...fund,
          filing_count: 0,
          quarter_count: 0,
          latest_position_count: 0,
        },
      };
    }
  }

  function handleFundDeleted(fundId: string) {
    closeFundTab(fundId);
    if (fundId in fundsById) {
      const next = { ...fundsById };
      delete next[fundId];
      fundsById = next;
    }
  }

  function mergeQuote(assetId: string, q: QuoteSummary) {
    quotesByAssetId = { ...quotesByAssetId, [assetId]: q };
  }

  const activePortfolio = $derived(
    portfolios.find((p) => p.id === activePortfolioId) ?? null,
  );

  const openAssets = $derived(
    openTabIds.map((id) => assetsById[id]).filter((a): a is Asset => Boolean(a)),
  );

  const openFunds = $derived(
    openFundIds.map((id) => fundsById[id]).filter((f): f is TrackedFundSummary => Boolean(f)),
  );

  const watchedSet = $derived(new Set(watchlist.map((w) => w.asset.id)));

  const activeFundId = $derived(
    activeTab.startsWith('FUND:') ? activeTab.slice('FUND:'.length) : null,
  );

  const activeTickerAsset = $derived(
    activeTab !== 'OVERVIEW' &&
      activeTab !== 'TRANSACTIONS' &&
      activeTab !== 'RESEARCH' &&
      !activeTab.startsWith('FUND:')
      ? assetsById[activeTab] ?? null
      : null,
  );

  const activeTickerPosition = $derived(
    activeTickerAsset && snapshot
      ? snapshot.positions.find((p) => p.asset.id === activeTickerAsset.id) ?? null
      : null,
  );

  const asOfLabel = $derived.by(() => {
    if (!snapshot?.generated_at) return null;
    const d = new Date(snapshot.generated_at);
    if (Number.isNaN(d.getTime())) return null;
    const yyyy = d.getFullYear();
    const mm = String(d.getMonth() + 1).padStart(2, '0');
    const dd = String(d.getDate()).padStart(2, '0');
    const time = d.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
    return `AS OF ${yyyy}-${mm}-${dd} · ${time}`;
  });

  async function loadPortfolioData(pid: string, opts: { silent?: boolean } = {}) {
    snapshotError = null;
    let paintedFromCache = false;

    // 1) Snappy cached-first paint from SQLite (<5ms)
    if (!opts.silent) {
      try {
        const cached = await api.getSnapshot(pid, { offline: true });
        if (activePortfolioId === pid) {
          snapshot = cached;
          registerAssets(cached.positions.map((p) => p.asset));
          const qNext = { ...quotesByAssetId };
          for (const pos of cached.positions) {
            if (pos.quote) qNext[pos.asset.id] = pos.quote;
          }
          quotesByAssetId = qNext;
          paintedFromCache = true;
        }
      } catch {
        // Cache miss on first run is expected
      }
    }

    if (!paintedFromCache && !opts.silent) {
      snapshotLoading = true;
    }

    // 2) Live refresh when online
    if (!offline) {
      try {
        const live = await api.getSnapshot(pid, { offline: false, ttlSecs: 45 });
        if (activePortfolioId === pid) {
          snapshot = live;
          registerAssets(live.positions.map((p) => p.asset));
          const qNext = { ...quotesByAssetId };
          for (const pos of live.positions) {
            if (pos.quote) qNext[pos.asset.id] = pos.quote;
          }
          quotesByAssetId = qNext;
        }
      } catch (err) {
        if (activePortfolioId === pid && !paintedFromCache) {
          snapshotError = err instanceof Error ? err.message : 'Failed to load snapshot';
        }
      } finally {
        if (activePortfolioId === pid) {
          snapshotLoading = false;
        }
      }
    } else if (activePortfolioId === pid) {
      snapshotLoading = false;
    }
  }

  let txReqSeq = 0;

  async function loadTransactions(pid: string) {
    txReqSeq += 1;
    const seq = txReqSeq;
    txLoading = true;
    txError = null;
    try {
      const list = await api.listTransactions(pid);
      if (seq === txReqSeq && activePortfolioId === pid) {
        transactions = list;
      }
    } catch (err) {
      if (seq === txReqSeq && activePortfolioId === pid) {
        txError = err instanceof Error ? err.message : 'Failed to load transactions';
      }
    } finally {
      if (seq === txReqSeq && activePortfolioId === pid) {
        txLoading = false;
      }
    }
  }

  async function loadWatchlists(): Promise<string | null> {
    try {
      const lists = await researchApi.listWatchlists();
      watchlists = lists;
      const saved = localStorage.getItem('tome:watchlistId');
      const nextId =
        lists.find((w) => w.id === activeWatchlistId)?.id ??
        lists.find((w) => w.id === saved)?.id ??
        lists[0]?.id ??
        null;
      activeWatchlistId = nextId;
      if (nextId) localStorage.setItem('tome:watchlistId', nextId);
      return nextId;
    } catch {
      return activeWatchlistId;
    }
  }

  async function loadWatchlist(opts: { silent?: boolean; watchlistId?: string | null } = {}) {
    const wid = opts.watchlistId ?? activeWatchlistId ?? (await loadWatchlists());
    if (!wid) {
      watchlist = [];
      return;
    }

    // Cached first
    if (!opts.silent) {
      try {
        const cached = await researchApi.listWatchlistItems(wid, { offline: true });
        if (activeWatchlistId === wid) {
          watchlist = cached;
          registerAssets(cached.map((w) => w.asset));
          const qNext = { ...quotesByAssetId };
          for (const w of cached) {
            if (w.quote) qNext[w.asset.id] = w.quote;
          }
          quotesByAssetId = qNext;
        }
      } catch {
        // Ignore
      }
    }

    if (!offline) {
      try {
        const live = await researchApi.listWatchlistItems(wid, { offline: false, ttlSecs: 45 });
        if (activeWatchlistId === wid) {
          watchlist = live;
          registerAssets(live.map((w) => w.asset));
          const qNext = { ...quotesByAssetId };
          for (const w of live) {
            if (w.quote) qNext[w.asset.id] = w.quote;
          }
          quotesByAssetId = qNext;
        }
      } catch {
        // Keep existing watchlist
      }
    }
  }

  async function handleSelectWatchlist(id: string) {
    activeWatchlistId = id;
    localStorage.setItem('tome:watchlistId', id);
    await loadWatchlist({ watchlistId: id });
  }

  async function handleCreateWatchlist(name: string): Promise<boolean> {
    try {
      const created = await researchApi.createWatchlist(name);
      watchlists = [...watchlists, created];
      activeWatchlistId = created.id;
      localStorage.setItem('tome:watchlistId', created.id);
      watchlist = [];
      showToast(`Created watchlist "${created.name}"`);
      return true;
    } catch (err) {
      showToast(err instanceof Error ? err.message : 'Failed to create watchlist');
      return false;
    }
  }

  async function handleRenameWatchlist(id: string, name: string): Promise<boolean> {
    try {
      const renamed = await researchApi.renameWatchlist(id, name);
      watchlists = watchlists.map((w) => (w.id === id ? renamed : w));
      showToast(`Renamed watchlist to "${renamed.name}"`);
      return true;
    } catch (err) {
      showToast(err instanceof Error ? err.message : 'Failed to rename watchlist');
      return false;
    }
  }

  async function handleDeleteWatchlist(id: string) {
    try {
      await researchApi.deleteWatchlist(id);
      watchlists = watchlists.filter((w) => w.id !== id);
      const next = watchlists[0]?.id ?? null;
      activeWatchlistId = next;
      if (next) {
        localStorage.setItem('tome:watchlistId', next);
        await loadWatchlist({ watchlistId: next });
      } else {
        watchlist = [];
      }
      showToast('Watchlist deleted');
    } catch (err) {
      showToast(err instanceof Error ? err.message : 'Failed to delete watchlist');
    }
  }

  async function refreshAll(silent = false) {
    refreshing = true;
    try {
      const tasks: Promise<unknown>[] = [loadWatchlist({ silent }), refreshUnreadAlerts()];
      if (activePortfolioId) {
        tasks.push(loadPortfolioData(activePortfolioId, { silent }));
        tasks.push(loadTransactions(activePortfolioId));
      }
      await Promise.all(tasks);
      refreshTick += 1;
    } finally {
      refreshing = false;
    }
  }

  async function openAssetById(assetId: string, target?: TickerNavTarget) {
    const cached = assetsById[assetId];
    if (cached) {
      openAssetTab(cached, target);
      return;
    }
    try {
      const allAssets = await api.listAssets();
      registerAssets(allAssets);
      const found = assetsById[assetId];
      if (found) {
        openAssetTab(found, target);
      } else {
        showToast('Asset not found');
      }
    } catch {
      showToast('Failed to load asset details');
    }
  }

  function openAssetTab(asset: Asset, target?: TickerNavTarget) {
    registerAssets([asset]);
    if (!openTabIds.includes(asset.id)) {
      openTabIds = [...openTabIds, asset.id];
      persistTabs(openTabIds);
    }
    if (target) {
      tickerNavTarget = {
        assetId: asset.id,
        viewMode: target.viewMode ?? (target.researchSubTab ? 'research' : 'chart'),
        researchSubTab: target.researchSubTab ?? 'thesis',
        tick: (tickerNavTarget?.tick ?? 0) + 1,
      };
    } else if (tickerNavTarget?.assetId === asset.id) {
      tickerNavTarget = null;
    }
    activeTab = asset.id;
  }

  async function openSymbolTab(symbol: string, target?: TickerNavTarget) {
    const upper = symbol.trim().toUpperCase();
    if (!upper) return;

    const existing = Object.values(assetsById).find(
      (a) => assetSymbol(a).toUpperCase() === upper || a.ticker.toUpperCase() === upper,
    );
    if (existing) {
      openAssetTab(existing, target);
      return;
    }

    try {
      const created = await api.createAsset(upper);
      openAssetTab(created, target);
    } catch {
      // If 409 Conflict, reload assets list and find it
      try {
        const all = await api.listAssets();
        registerAssets(all);
        const found = all.find(
          (a) => assetSymbol(a).toUpperCase() === upper || a.ticker.toUpperCase() === upper,
        );
        if (found) {
          openAssetTab(found, target);
        } else {
          showToast(`Could not open ${upper}`);
        }
      } catch (err) {
        showToast(err instanceof Error ? err.message : `Failed to lookup ${upper}`);
      }
    }
  }

  function triggerRefresh() {
    if (!refreshing) void refreshAll(true);
  }

  function openCommandPalette(initialMode: PaletteMode = 'all') {
    commandPaletteMode = initialMode;
    commandPaletteOpen = true;
  }

  async function openFundTab(fundId: string) {
    if (!fundsById[fundId]) {
      try {
        const list = await researchApi.listFunds();
        registerFunds(list);
      } catch {
        // BiofundDetailView will load fund metadata directly even if listFunds failed
      }
    }
    if (!openFundIds.includes(fundId)) {
      openFundIds = [...openFundIds, fundId];
      persistFundTabs(openFundIds);
    }
    tickerNavTarget = null;
    activeTab = `FUND:${fundId}`;
  }

  function closeFundTab(fundId: string) {
    const idx = openFundIds.indexOf(fundId);
    openFundIds = openFundIds.filter((id) => id !== fundId);
    persistFundTabs(openFundIds);
    if (activeTab === `FUND:${fundId}`) {
      const nextFund = openFundIds[idx] ?? openFundIds[idx - 1];
      activeTab = nextFund ? `FUND:${nextFund}` : openTabIds[openTabIds.length - 1] ?? 'RESEARCH';
    }
  }

  function openHubTab(tab: HubTab, opts?: { catalystId?: string; fundId?: string }) {
    if (tab === 'funds' && opts?.fundId) {
      void openFundTab(opts.fundId);
      return;
    }
    researchHubInitialTab = tab;
    researchHubCatalystId = opts?.catalystId ?? null;
    researchHubFundId = opts?.fundId ?? null;
    researchHubNavTick += 1;
    activeTab = 'RESEARCH';
  }

  async function handleRunAlertCheck() {
    try {
      showToast('Checking research alerts…');
      const report = await researchApi.checkAlerts({ notify: true, sync_feeds: true });
      await refreshUnreadAlerts();
      refreshTick += 1;
      showToast(
        report.new_alerts > 0
          ? `${report.new_alerts} new research alert${report.new_alerts === 1 ? '' : 's'}`
          : 'Alert check complete — no new alerts',
      );
    } catch (err) {
      showToast(err instanceof Error ? err.message : 'Alert check failed');
    }
  }

  function isEditableTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (target.isContentEditable) return true;
    const tag = target.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
    return Boolean(target.closest('[contenteditable="true"], [role="textbox"]'));
  }

  function handleGlobalKeydown(e: KeyboardEvent) {
    if (e.isComposing) return;

    // Ctrl+K / ⌘K toggles the Command Palette (blocked only if another modal is open)
    if ((e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === 'k') {
      if (e.repeat) return;
      if (commandPaletteOpen) {
        e.preventDefault();
        commandPaletteOpen = false;
        return;
      }
      if (tradeModal.open || portfolioModalOpen || settingsModalOpen) return;
      if (document.querySelector('[aria-modal="true"]')) return;
      e.preventDefault();
      openCommandPalette('all');
      return;
    }

    // Single-key workstation shortcuts (only when idle & no modal/input is active)
    if (e.repeat || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
    if (anyModalOpen || isEditableTarget(e.target)) return;
    if (document.querySelector('[aria-modal="true"]')) return;

    const key = e.key.toLowerCase();
    if (key === 't') {
      e.preventDefault();
      const sym = activeTickerAsset ? assetSymbol(activeTickerAsset) : undefined;
      tradeModal = { open: true, symbol: sym, kind: 'buy' };
    } else if (key === 'p') {
      e.preventDefault();
      if (portfolios.length <= 1) {
        portfolioModalOpen = true;
      } else {
        openCommandPalette('portfolio');
      }
    } else if (key === 'r') {
      e.preventDefault();
      triggerRefresh();
    } else if (e.key === '[') {
      e.preventDefault();
      railOpen = !railOpen;
      localStorage.setItem('tome:railOpen', String(railOpen));
    }
  }

  function closeTab(assetId: string) {
    const idx = openTabIds.indexOf(assetId);
    openTabIds = openTabIds.filter((id) => id !== assetId);
    persistTabs(openTabIds);
    if (tickerNavTarget?.assetId === assetId) {
      tickerNavTarget = null;
    }
    if (activeTab === assetId) {
      activeTab = openTabIds[idx] ?? openTabIds[idx - 1] ?? 'OVERVIEW';
    }
  }

  async function addWatchSymbol(symbol: string) {
    const wid = activeWatchlistId ?? (await loadWatchlists());
    if (!wid) return;
    try {
      const item = await researchApi.addWatchlistItem(wid, { symbol });
      registerAssets([item.asset]);
      if (item.quote) mergeQuote(item.asset.id, item.quote);
      if (activeWatchlistId === wid && !watchlist.some((w) => w.asset.id === item.asset.id)) {
        watchlist = [...watchlist, item];
      }
      refreshTick += 1;
      const listName = watchlists.find((w) => w.id === wid)?.name ?? 'Watchlist';
      showToast(`Pinned ${assetSymbol(item.asset)} to ${listName}`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : `Failed to watch ${symbol}`);
    }
  }

  async function removeWatchAsset(assetId: string) {
    const wid = activeWatchlistId;
    if (!wid) return;
    try {
      await researchApi.removeWatchlistItem(wid, assetId);
      if (activeWatchlistId === wid) {
        watchlist = watchlist.filter((w) => w.asset.id !== assetId);
      }
      refreshTick += 1;
    } catch (err) {
      showToast(err instanceof Error ? err.message : 'Failed to remove from watchlist');
    }
  }

  async function toggleWatchAsset(asset: Asset) {
    if (watchedSet.has(asset.id)) {
      await removeWatchAsset(asset.id);
      showToast(`Removed ${assetSymbol(asset)} from Watchlist`);
    } else {
      await addWatchSymbol(assetSymbol(asset));
    }
  }

  async function handleSelectPortfolio(id: string) {
    activePortfolioId = id;
    snapshot = null;
    transactions = [];
    txError = null;
    localStorage.setItem('tome:portfolioId', id);
    await Promise.all([loadPortfolioData(id), loadTransactions(id)]);
    refreshTick += 1;
  }

  async function handleDeleteTx(txId: string) {
    if (!activePortfolioId) return;
    try {
      await api.deleteTransaction(activePortfolioId, txId);
      await refreshAll(true);
      showToast('Transaction deleted');
    } catch (err) {
      showToast(err instanceof Error ? err.message : 'Failed to delete transaction');
    }
  }

  onMount(() => {
    const savedTheme = localStorage.getItem('tome:theme');
    applyTheme(savedTheme === 'light' ? 'light' : 'dark');

    const savedRail = localStorage.getItem('tome:railOpen');
    if (savedRail !== null) {
      railOpen = savedRail === 'true';
    } else if (window.innerWidth < 960) {
      railOpen = false;
    }

    (async () => {
      try {
        const [pfs, allAssets] = await Promise.all([api.listPortfolios(), api.listAssets()]);
        portfolios = pfs;
        registerAssets(allAssets);

        // Restore previously open ticker tabs that still exist
        try {
          const savedTabs = JSON.parse(localStorage.getItem('tome:openTabs') ?? '[]');
          if (Array.isArray(savedTabs)) {
            openTabIds = savedTabs.filter((id) => typeof id === 'string' && id in assetsById);
          }
        } catch {
          openTabIds = [];
        }

        // Hydrate tracked funds list and restore open biofund tabs
        try {
          const trackedFunds = await researchApi.listFunds();
          registerFunds(trackedFunds);
          const savedFundTabs = JSON.parse(localStorage.getItem('tome:openFundTabs') ?? '[]');
          if (Array.isArray(savedFundTabs)) {
            openFundIds = savedFundTabs.filter((id) => typeof id === 'string' && id in fundsById);
          }
        } catch {
          openFundIds = [];
        }

        const savedPid = localStorage.getItem('tome:portfolioId');
        const initial = pfs.find((p) => p.id === savedPid) ?? pfs[0];
        if (initial) {
          activePortfolioId = initial.id;
          await Promise.all([
            loadWatchlist(),
            loadPortfolioData(initial.id),
            loadTransactions(initial.id),
            refreshUnreadAlerts(),
          ]);
        } else {
          await Promise.all([loadWatchlist(), refreshUnreadAlerts()]);
        }
      } catch (err) {
        snapshotError = err instanceof Error ? err.message : 'Failed to connect to Tome API';
      }
    })();

    const onAlertsUpdated = () => {
      void refreshUnreadAlerts();
    };
    window.addEventListener('tome:alerts-updated', onAlertsUpdated);

    // Auto-refresh live intraday quotes (online) & unread alert count (local SQLite) every 45s while visible
    const interval = setInterval(() => {
      if (document.visibilityState === 'visible') {
        if (!offline) {
          refreshAll(true);
        } else {
          void refreshUnreadAlerts();
        }
      }
    }, 45_000);

    return () => {
      clearInterval(interval);
      window.removeEventListener('tome:alerts-updated', onAlertsUpdated);
    };
  });
</script>

<svelte:window onkeydown={handleGlobalKeydown} />

<div class="shell" class:modal-open={anyModalOpen}>
  <TopBar
    {portfolios}
    {activePortfolioId}
    {railOpen}
    {offline}
    {theme}
    onToggleRail={() => {
      railOpen = !railOpen;
      localStorage.setItem('tome:railOpen', String(railOpen));
    }}
    onSelectPortfolio={handleSelectPortfolio}
    onOpenPortfolioModal={() => (portfolioModalOpen = true)}
    onToggleOffline={() => {
      offline = !offline;
      refreshAll(false);
    }}
    onToggleTheme={() => applyTheme(theme === 'dark' ? 'light' : 'dark')}
    onOpenTrade={(symbol) => (tradeModal = { open: true, symbol, kind: 'buy' })}
    onOpenCommandPalette={() => openCommandPalette('all')}
    onGoOverview={() => (activeTab = 'OVERVIEW')}
    onOpenSettings={() => (settingsModalOpen = true)}
    {refreshing}
    onRefreshQuotes={triggerRefresh}
    {unreadAlerts}
    onOpenAlerts={() => openHubTab('alerts')}
  />

  <div class="shell-body" style="--rail-w:{railWidth}px">
    {#if railOpen}
      <button
        type="button"
        class="rail-backdrop"
        aria-label="Close watchlist drawer"
        onclick={() => {
          railOpen = false;
          localStorage.setItem('tome:railOpen', 'false');
        }}
      ></button>
      <WatchlistRail
        {watchlists}
        {activeWatchlistId}
        {watchlist}
        positions={snapshot?.positions ?? []}
        {quotesByAssetId}
        activeTabId={activeTab}
        {refreshing}
        onSelectWatchlist={handleSelectWatchlist}
        onCreateWatchlist={handleCreateWatchlist}
        onRenameWatchlist={handleRenameWatchlist}
        onDeleteWatchlist={handleDeleteWatchlist}
        onOpenAsset={openAssetTab}
        onAddWatchSymbol={addWatchSymbol}
        onRemoveWatchAsset={removeWatchAsset}
        onRefreshQuotes={triggerRefresh}
      />
      <div class="resize-x">
        <div
          class="resize-x-hit"
          class:dragging={draggingRail}
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize watchlist pane"
          title="Drag to resize · Double-click to reset"
          onpointerdown={(e) =>
            startResizeDrag({
              event: e,
              axis: 'x',
              direction: 1,
              initial: railWidth,
              min: 160,
              max: 460,
              storageKey: 'tome:railWidth',
              onResize: (w) => (railWidth = w),
              onDragging: (d) => (draggingRail = d),
            })}
          ondblclick={() => {
            railWidth = DEFAULT_RAIL_W;
            saveStoredSize('tome:railWidth', DEFAULT_RAIL_W);
          }}
        ></div>
      </div>
    {/if}

    <div class="main-col">
      <TabBar
        {openAssets}
        {openFunds}
        {activeTab}
        {quotesByAssetId}
        {unreadAlerts}
        {asOfLabel}
        onSelectTab={(id) => {
          if (id === 'TRANSACTIONS') {
            txFilterPrefill = '';
            txFilterTick += 1;
          }
          tickerNavTarget = null;
          activeTab = id;
        }}
        onCloseTab={closeTab}
        onCloseFundTab={closeFundTab}
      />

      {#if activeTab === 'OVERVIEW'}
        <OverviewView
          portfolioId={activePortfolioId}
          {snapshot}
          loading={snapshotLoading}
          error={snapshotError}
          {quotesByAssetId}
          {offline}
          {theme}
          {refreshTick}
          {refreshing}
          onRefreshQuotes={triggerRefresh}
          onOpenAsset={openAssetTab}
          onQuickTrade={(symbol, kind, price) =>
            (tradeModal = { open: true, symbol, kind, price })}
          onNewTrade={() => (tradeModal = { open: true, kind: 'buy' })}
          onRetry={() => activePortfolioId && loadPortfolioData(activePortfolioId)}
        />
      {:else if activeTab === 'RESEARCH'}
        {#await import('./components/hub/ResearchHubView.svelte') then { default: ResearchHubView }}
          <ResearchHubView
            {refreshTick}
            initialTab={researchHubInitialTab}
            initialCatalystId={researchHubCatalystId}
            initialFundId={researchHubFundId}
            navTick={researchHubNavTick}
            {unreadAlerts}
            activePortfolioName={activePortfolio?.name ?? 'Portfolio'}
            activePortfolioAssetIds={snapshot && snapshot.portfolio.id === activePortfolioId
              ? snapshot.positions.map((p) => p.asset.id)
              : []}
            activePortfolioLoading={snapshotLoading ||
              (activePortfolioId !== null && snapshot?.portfolio.id !== activePortfolioId)}
            {watchlists}
            {activeWatchlistId}
            onTabChange={(t) => (researchHubInitialTab = t)}
            onCatalystNavConsumed={() => (researchHubCatalystId = null)}
            onFundNavConsumed={() => (researchHubFundId = null)}
            onOpenSettings={() => (settingsModalOpen = true)}
            onOpenAsset={openAssetTab}
            onOpenAssetById={(assetId, target) => {
              void openAssetById(assetId, target);
            }}
            onOpenFund={(fundId) => {
              void openFundTab(fundId);
            }}
            onFundDeleted={handleFundDeleted}
            onUnreadChange={(cnt) => (unreadAlerts = cnt)}
            onToast={showToast}
          />
        {/await}
      {:else if activeTab === 'TRANSACTIONS'}
        {#await import('./components/TransactionsView.svelte') then { default: TransactionsView }}
          <TransactionsView
            {transactions}
            loading={txLoading}
            error={txError}
            initialFilter={txFilterPrefill}
            filterTick={txFilterTick}
            onRetry={() => activePortfolioId && loadTransactions(activePortfolioId)}
            onDelete={handleDeleteTx}
            onOpenTrade={() => (tradeModal = { open: true, kind: 'buy' })}
            onOpenTickerById={(assetId) => {
              void openAssetById(assetId);
            }}
          />
        {/await}
      {:else if activeTickerAsset}
        {#key activeTickerAsset.id}
          {#await import('./components/TickerView.svelte') then { default: TickerView }}
            <TickerView
              asset={activeTickerAsset}
              portfolioId={activePortfolioId}
              baseCurrency={activePortfolio?.base_currency ?? 'USD'}
              position={activeTickerPosition}
              quote={quotesByAssetId[activeTickerAsset.id] ?? activeTickerPosition?.quote ?? null}
              watched={watchedSet.has(activeTickerAsset.id)}
              {offline}
              {theme}
              {refreshTick}
              initialViewMode={
                tickerNavTarget?.assetId === activeTickerAsset.id
                  ? tickerNavTarget.viewMode
                  : undefined
              }
              initialResearchSubTab={
                tickerNavTarget?.assetId === activeTickerAsset.id
                  ? tickerNavTarget.researchSubTab
                  : undefined
              }
              navTick={
                tickerNavTarget?.assetId === activeTickerAsset.id ? tickerNavTarget.tick : 0
              }
              onNavConsumed={() => {
                if (tickerNavTarget?.assetId === activeTickerAsset.id) {
                  tickerNavTarget = null;
                }
              }}
              onQuoteLoaded={mergeQuote}
              onToggleWatch={toggleWatchAsset}
              onOpenTrade={(symbol, kind, price) =>
                (tradeModal = { open: true, symbol, kind, price })}
              onViewTransactions={(ticker) => {
                txFilterPrefill = ticker;
                txFilterTick += 1;
                activeTab = 'TRANSACTIONS';
              }}
              onOpenFund={(fundId) => {
                void openFundTab(fundId);
              }}
              onToast={showToast}
            />
          {/await}
        {/key}
      {:else if activeFundId}
        {#key activeFundId}
          {#await import('./components/BiofundDetailView.svelte') then { default: BiofundDetailView }}
            <BiofundDetailView
              fundId={activeFundId}
              initialFund={fundsById[activeFundId] ?? null}
              {refreshTick}
              onOpenAsset={openAssetTab}
              onBackToDirectory={() => openHubTab('funds')}
              onFundLoaded={registerFundMeta}
              onFundSynced={async () => {
                try {
                  const list = await researchApi.listFunds();
                  registerFunds(list, true);
                } catch {
                  // ignore transient summary refresh failure
                }
                refreshTick += 1;
              }}
              onOpenSettings={() => (settingsModalOpen = true)}
              onToast={showToast}
            />
          {/await}
        {/key}
      {/if}
    </div>
  </div>
</div>

{#if tradeModal.open && activePortfolio}
  {#await import('./components/TradeModal.svelte') then { default: TradeModal }}
    <TradeModal
      portfolioId={activePortfolio.id}
      portfolioName={activePortfolio.name}
      positions={snapshot?.positions ?? []}
      initialSymbol={tradeModal.symbol ?? ''}
      initialKind={tradeModal.kind ?? 'buy'}
      initialPrice={tradeModal.price ?? ''}
      onClose={() => (tradeModal = { open: false })}
      onSaved={async () => {
        await refreshAll(true);
        showToast('Transaction recorded');
      }}
    />
  {/await}
{/if}

{#if portfolioModalOpen}
  {#await import('./components/PortfolioModal.svelte') then { default: PortfolioModal }}
    <PortfolioModal
      {portfolios}
      {activePortfolioId}
      onClose={() => (portfolioModalOpen = false)}
      onCreated={async (created) => {
        portfolios = [...portfolios, created].sort((a, b) => a.name.localeCompare(b.name));
        await handleSelectPortfolio(created.id);
        showToast(`Created portfolio "${created.name}"`);
      }}
      onRenamed={handlePortfolioRenamed}
      onDeleted={async (id) => {
        portfolios = portfolios.filter((p) => p.id !== id);
        if (activePortfolioId === id && portfolios[0]) {
          await handleSelectPortfolio(portfolios[0].id);
        }
        showToast('Portfolio deleted');
      }}
    />
  {/await}
{/if}

{#if settingsModalOpen}
  {#await import('./components/SettingsModal.svelte') then { default: SettingsModal }}
    <SettingsModal
      onClose={() => (settingsModalOpen = false)}
      onSaved={() => showToast('Settings saved')}
      onToast={showToast}
    />
  {/await}
{/if}

<CommandPalette
  open={commandPaletteOpen}
  initialMode={commandPaletteMode}
  {portfolios}
  {activePortfolioId}
  positions={snapshot?.positions ?? []}
  {watchlists}
  {activeWatchlistId}
  {watchlist}
  {assetsById}
  {quotesByAssetId}
  {activeTickerAsset}
  {offline}
  {theme}
  {railOpen}
  {unreadAlerts}
  onClose={() => (commandPaletteOpen = false)}
  onOpenAsset={openAssetTab}
  onOpenSymbolTab={openSymbolTab}
  onWatchSymbol={addWatchSymbol}
  onOpenTrade={(symbol) => (tradeModal = { open: true, symbol, kind: 'buy' })}
  onSelectPortfolio={handleSelectPortfolio}
  onOpenPortfolioModal={() => (portfolioModalOpen = true)}
  onSelectWatchlist={handleSelectWatchlist}
  onToggleTheme={() => applyTheme(theme === 'dark' ? 'light' : 'dark')}
  onToggleOffline={() => {
    offline = !offline;
    refreshAll(false);
  }}
  onToggleRail={() => {
    railOpen = !railOpen;
    localStorage.setItem('tome:railOpen', String(railOpen));
  }}
  onRefreshQuotes={triggerRefresh}
  onOpenSettings={() => (settingsModalOpen = true)}
  onGoOverview={() => (activeTab = 'OVERVIEW')}
  onGoTransactions={() => {
    txFilterPrefill = '';
    txFilterTick += 1;
    activeTab = 'TRANSACTIONS';
  }}
  onOpenHubTab={openHubTab}
  onCheckAlerts={handleRunAlertCheck}
/>

{#if toast}
  <div class="toast">{toast}</div>
{/if}
