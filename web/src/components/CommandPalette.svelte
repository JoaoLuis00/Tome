<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { api } from '../lib/api';
  import { assetSymbol, fmtMoney, fmtPct, fmtQty, num, signClass } from '../lib/format';
  import { fuzzyScore, highlightFuzzy, type FuzzyField } from '../lib/fuzzy';
  import { researchApi } from '../lib/researchApi';
  import type {
    CatalystType,
    CommandPaletteIndex,
    PaletteAssetEntry,
    ProgramStage,
    TickerNavTarget,
    WatchlistSummary,
  } from '../lib/researchTypes';
  import type {
    Asset,
    Portfolio,
    QuoteSummary,
    SearchResult,
    SnapshotPositionEntry,
    WatchlistItem,
  } from '../lib/types';
  import Icon, { type IconName } from './Icon.svelte';

  export type PaletteMode = 'all' | 'portfolio' | 'watchlist';
  export type HubTab = 'matrix' | 'catalysts' | 'funds' | 'alerts' | 'coverage';

  interface Props {
    open: boolean;
    initialMode?: PaletteMode;
    portfolios: Portfolio[];
    activePortfolioId: string | null;
    positions: SnapshotPositionEntry[];
    watchlists: WatchlistSummary[];
    activeWatchlistId: string | null;
    watchlist: WatchlistItem[];
    assetsById: Record<string, Asset>;
    quotesByAssetId: Record<string, QuoteSummary>;
    activeTickerAsset: Asset | null;
    offline: boolean;
    theme: 'dark' | 'light';
    railOpen: boolean;
    unreadAlerts: number;
    onClose: () => void;
    onOpenAsset: (asset: Asset, target?: TickerNavTarget) => void;
    onOpenSymbolTab: (symbol: string, target?: TickerNavTarget) => void;
    onWatchSymbol: (symbol: string) => void;
    onOpenTrade: (symbol?: string) => void;
    onSelectPortfolio: (id: string) => void;
    onOpenPortfolioModal: () => void;
    onSelectWatchlist: (id: string) => void;
    onToggleTheme: () => void;
    onToggleOffline: () => void;
    onToggleRail: () => void;
    onRefreshQuotes: () => void;
    onOpenSettings: () => void;
    onGoOverview: () => void;
    onGoTransactions: () => void;
    onOpenHubTab: (tab: HubTab, opts?: { catalystId?: string; fundId?: string }) => void;
    onCheckAlerts: () => void;
  }

  let {
    open,
    initialMode = 'all',
    portfolios,
    activePortfolioId,
    positions,
    watchlists,
    activeWatchlistId,
    watchlist,
    assetsById,
    quotesByAssetId,
    activeTickerAsset,
    offline,
    theme,
    railOpen,
    unreadAlerts,
    onClose,
    onOpenAsset,
    onOpenSymbolTab,
    onWatchSymbol,
    onOpenTrade,
    onSelectPortfolio,
    onOpenPortfolioModal,
    onSelectWatchlist,
    onToggleTheme,
    onToggleOffline,
    onToggleRail,
    onRefreshQuotes,
    onOpenSettings,
    onGoOverview,
    onGoTransactions,
    onOpenHubTab,
    onCheckAlerts,
  }: Props = $props();

  interface PaletteRow {
    id: string;
    group: 'tickers' | 'actions' | 'research' | 'market';
    kind: 'ticker' | 'action' | 'catalyst' | 'fund' | 'market';
    icon: IconName;
    title: string;
    monoTitle?: boolean;
    subtitle?: string;
    priceText?: string;
    pctText?: string;
    pctClass?: 'up' | 'down' | 'muted';
    pctBadge?: boolean;
    kbd?: string;
    badgeText?: string;
    badgeAccent?: boolean;
    activeCheck?: boolean;
    secondaryHint?: string;
    marketResult?: SearchResult;
    score: number;
    onPrimary: () => void;
    onSecondary?: () => void;
  }

  interface PaletteSection {
    id: string;
    label: string;
    hint?: string;
    items: PaletteRow[];
  }

  const isMac =
    typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/i.test(navigator.userAgent);
  const shortcutLabel = isMac ? '⌘K' : 'Ctrl+K';

  let mode = $state<PaletteMode>('all');
  let query = $state('');
  let activeIndex = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);

  let paletteIndex = $state<CommandPaletteIndex | null>(null);
  let indexLoading = $state(false);

  let marketResults = $state<SearchResult[]>([]);
  let marketSearching = $state(false);
  let marketSeq = 0;
  let marketTimer: ReturnType<typeof setTimeout> | null = null;
  let previouslyFocused: HTMLElement | null = null;
  let wasOpen = false;
  let suppressRestore = false;

  const STAGE_LABELS: Record<ProgramStage, string> = {
    preclinical: 'Preclinical',
    phase1: 'Phase 1',
    phase1_2: 'Phase 1/2',
    phase2: 'Phase 2',
    phase2_3: 'Phase 2/3',
    phase3: 'Phase 3',
    filed: 'NDA / BLA',
    approved: 'Approved',
    discontinued: 'Discontinued',
  };

  const CATALYST_TYPE_LABELS: Record<CatalystType, string> = {
    pdufa: 'PDUFA',
    ad_com: 'AdCom',
    phase1_readout: 'Ph1 Readout',
    phase2_readout: 'Ph2 Readout',
    phase3_readout: 'Ph3 Readout',
    ind_filing: 'IND',
    nda_bla_filing: 'NDA/BLA',
    conference: 'Conference',
    earnings: 'Earnings',
    financing: 'Financing',
    other: 'Catalyst',
  };

  function closeAndRestore() {
    onClose();
  }

  function runAndClose(fn: () => void) {
    suppressRestore = true;
    onClose();
    fn();
  }

  // Open/close lifecycle & stale-while-revalidate local SQLite index load
  $effect(() => {
    if (!open) {
      marketSeq += 1;
      if (marketTimer) {
        clearTimeout(marketTimer);
        marketTimer = null;
      }
      if (wasOpen) {
        wasOpen = false;
        const shouldRestore = !suppressRestore;
        suppressRestore = false;
        const target = previouslyFocused;
        previouslyFocused = null;
        if (shouldRestore && target && target.isConnected && typeof target.focus === 'function') {
          void tick().then(() => {
            if (target.isConnected) target.focus();
          });
        }
      }
      return;
    }

    wasOpen = true;
    suppressRestore = false;
    previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    mode = untrack(() => initialMode);
    query = '';
    activeIndex = 0;
    marketResults = [];
    marketSearching = false;

    void tick().then(() => {
      inputEl?.focus();
    });

    let cancelled = false;
    indexLoading = true;
    researchApi
      .getCommandPalette()
      .then((idx) => {
        if (!cancelled) {
          paletteIndex = idx;
        }
      })
      .catch(() => {
        // Graceful degradation: palette still works with in-memory App.svelte state
      })
      .finally(() => {
        if (!cancelled) indexLoading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  // Debounced remote Yahoo search when typing in 'all' mode while online
  $effect(() => {
    if (!open || mode !== 'all' || offline) {
      marketSeq += 1;
      if (marketTimer) {
        clearTimeout(marketTimer);
        marketTimer = null;
      }
      marketResults = [];
      marketSearching = false;
      return;
    }

    const trimmed = query.trim();
    marketSeq += 1;
    const seq = marketSeq;
    if (marketTimer) {
      clearTimeout(marketTimer);
      marketTimer = null;
    }

    if (trimmed.length < 1) {
      marketResults = [];
      marketSearching = false;
      return;
    }

    marketSearching = true;
    marketTimer = setTimeout(async () => {
      try {
        const res = await api.searchAssets(trimmed, 6);
        if (seq !== marketSeq) return;
        marketResults = res;
      } catch {
        if (seq !== marketSeq) return;
        marketResults = [];
      } finally {
        if (seq === marketSeq) marketSearching = false;
      }
    }, 200);

    return () => {
      if (marketTimer) {
        clearTimeout(marketTimer);
        marketTimer = null;
      }
    };
  });

  const paletteMetaByAssetId = $derived.by(() => {
    const map = new Map<string, PaletteAssetEntry>();
    if (paletteIndex) {
      for (const entry of paletteIndex.assets) {
        map.set(entry.asset_id, entry);
      }
    }
    return map;
  });

  const positionByAssetId = $derived.by(() => {
    const map = new Map<string, SnapshotPositionEntry>();
    for (const p of positions) {
      map.set(p.asset.id, p);
    }
    return map;
  });

  const activeWatchSet = $derived(new Set(watchlist.map((w) => w.asset.id)));

  function buildTickerSubtitle(asset: Asset, pos?: SnapshotPositionEntry, meta?: PaletteAssetEntry): string {
    const parts: string[] = [asset.name];
    if (pos) {
      parts.push(`${fmtQty(pos.valuation.position.quantity)} sh`);
    } else if (meta?.has_biotech && (meta.lead_stage || meta.next_catalyst_type)) {
      const biotechParts: string[] = [];
      if (meta.lead_stage) biotechParts.push(STAGE_LABELS[meta.lead_stage]);
      if (meta.next_catalyst_type) biotechParts.push(CATALYST_TYPE_LABELS[meta.next_catalyst_type]);
      parts.push(biotechParts.join(' '));
    } else if (asset.currency !== 'USD') {
      parts.push(asset.currency);
    } else if (asset.exchange) {
      parts.push(asset.exchange);
    }
    return parts.join(' · ');
  }

  const sections = $derived.by((): PaletteSection[] => {
    const q = query.trim();
    const hasQuery = q.length > 0;

    // ---- Sub-mode: Portfolio Picker ----
    if (mode === 'portfolio') {
      const items: PaletteRow[] = [];
      for (const p of portfolios) {
        const s = fuzzyScore(q, [
          { text: p.name, weight: 1.5 },
          { text: p.base_currency, weight: 1.0 },
        ]);
        if (hasQuery && s === 0) continue;
        const isCurrent = p.id === activePortfolioId;
        items.push({
          id: `pf:${p.id}`,
          group: 'actions',
          kind: 'action',
          icon: 'wallet',
          title: p.name,
          subtitle: `${p.base_currency}${isCurrent ? ' · Active' : ''}`,
          activeCheck: isCurrent,
          badgeText: p.base_currency,
          score: s + (isCurrent ? 2 : 0),
          onPrimary: () => runAndClose(() => onSelectPortfolio(p.id)),
        });
      }
      if (hasQuery) items.sort((a, b) => b.score - a.score);
      items.push({
        id: 'pf:manage',
        group: 'actions',
        kind: 'action',
        icon: 'plus',
        title: 'Manage portfolios',
        subtitle: 'Create, rename, or delete portfolios',
        score: 1,
        onPrimary: () => runAndClose(onOpenPortfolioModal),
      });
      return [{ id: 'portfolios', label: 'Switch portfolio', items }];
    }

    // ---- Sub-mode: Watchlist Picker ----
    if (mode === 'watchlist') {
      const items: PaletteRow[] = [];
      for (const w of watchlists) {
        const s = fuzzyScore(q, [{ text: w.name, weight: 1.5 }]);
        if (hasQuery && s === 0) continue;
        const isCurrent = w.id === activeWatchlistId;
        items.push({
          id: `wl:${w.id}`,
          group: 'actions',
          kind: 'action',
          icon: 'star',
          title: w.name,
          subtitle: `${w.item_count} ticker${w.item_count === 1 ? '' : 's'}${isCurrent ? ' · Active' : ''}`,
          activeCheck: isCurrent,
          score: s + (isCurrent ? 2 : 0),
          onPrimary: () => runAndClose(() => onSelectWatchlist(w.id)),
        });
      }
      if (hasQuery) items.sort((a, b) => b.score - a.score);
      return [{ id: 'watchlists', label: 'Switch watchlist', items }];
    }

    // ---- Standard Unified Mode ----
    const out: PaletteSection[] = [];

    // 1. Tickers & Holdings
    const tickerRows: PaletteRow[] = [];
    const seenSymbols = new Set<string>();
    const allLocalAssets = Object.values(assetsById);

    for (const asset of allLocalAssets) {
      const sym = assetSymbol(asset);
      const pos = positionByAssetId.get(asset.id);
      const meta = paletteMetaByAssetId.get(asset.id);
      const isHeld = Boolean(pos) || Boolean(meta?.is_held);
      const isWatched = activeWatchSet.has(asset.id) || Boolean(meta?.is_watchlisted);
      const quote =
        quotesByAssetId[asset.id] ?? pos?.quote ?? meta?.cached_quote ?? null;

      const fields: FuzzyField[] = [
        { text: sym, weight: 1.65 },
        { text: asset.ticker, weight: 1.55 },
        { text: asset.name, weight: 1.15 },
        { text: asset.exchange, weight: 0.7 },
        { text: asset.currency, weight: 0.7 },
      ];
      if (asset.isin) fields.push({ text: asset.isin, weight: 1.2 });
      if (meta?.program_names.length) {
        fields.push({ text: meta.program_names.join(' '), weight: 1.1 });
      }
      if (meta?.trial_nct_ids.length) {
        fields.push({ text: meta.trial_nct_ids.join(' '), weight: 1.1 });
      }
      if (meta?.next_catalyst_title) {
        fields.push({ text: meta.next_catalyst_title, weight: 0.9 });
      }
      if (meta?.has_biotech) {
        fields.push({ text: 'biotech research pipeline clinical', weight: 0.55 });
      }

      const rawScore = fuzzyScore(q, fields);
      if (hasQuery && rawScore === 0) continue;

      // Default ordering boost: held (by market value) > active watchlist > biotech > other
      const mv = pos?.valuation.base_market_value ? num(pos.valuation.base_market_value) : 0;
      const priorityBoost = hasQuery
        ? (isHeld ? 14 : isWatched ? 8 : 0)
        : (pos ? 1000 + Math.min(500, Math.log10(Math.max(1, mv)) * 60) : 0) +
          (activeWatchSet.has(asset.id) ? 350 : isWatched ? 200 : 0) +
          (meta?.has_biotech ? 60 : 0);

      const pct = quote?.day_change_pct ?? null;
      const pctNum = pct !== null ? num(pct) : null;
      const subtitle = buildTickerSubtitle(asset, pos, meta);

      tickerRows.push({
        id: `asset:${asset.id}`,
        group: 'tickers',
        kind: 'ticker',
        icon: meta?.has_biotech ? 'biotech' : 'candlestick',
        title: sym,
        monoTitle: true,
        subtitle,
        priceText: quote ? fmtMoney(quote.price, asset.currency) : undefined,
        pctText: pct !== null ? fmtPct(pct) : undefined,
        pctClass: pct !== null ? signClass(pct) : undefined,
        pctBadge: pctNum !== null && Math.abs(pctNum) >= 4,
        secondaryHint: 'Research',
        score: rawScore + priorityBoost,
        onPrimary: () => runAndClose(() => onOpenAsset(asset, { viewMode: 'chart' })),
        onSecondary: () =>
          runAndClose(() =>
            onOpenAsset(asset, { viewMode: 'research', researchSubTab: 'thesis' }),
          ),
      });
    }

    tickerRows.sort((a, b) => b.score - a.score || a.title.localeCompare(b.title));
    const maxTickers = hasQuery ? 7 : 5;
    const shownTickers = tickerRows.slice(0, maxTickers);
    for (const r of shownTickers) seenSymbols.add(r.title.toUpperCase());

    if (shownTickers.length > 0) {
      out.push({
        id: 'tickers',
        label: 'Tickers & holdings',
        hint: '↵ Chart · Tab Research',
        items: shownTickers,
      });
    }

    // 2. Quick Actions
    const portfolioSummary = portfolios
      .slice(0, 3)
      .map((p) => `${p.name} (${p.base_currency})`)
      .join(' · ');
    const activeSym = activeTickerAsset ? assetSymbol(activeTickerAsset) : undefined;

    const coreActions: Array<Omit<PaletteRow, 'score'> & { fields: FuzzyField[]; defaultVisible: boolean }> = [
      {
        id: 'act:trade',
        group: 'actions',
        kind: 'action',
        icon: 'plus',
        title: activeSym ? `Log transaction (${activeSym})` : 'Log transaction',
        subtitle: activeSym ? 'Buy, sell, dividend, or split' : undefined,
        kbd: 'T',
        defaultVisible: true,
        fields: [
          { text: 'Log transaction', weight: 1.5 },
          { text: `trade buy sell dividend split ${activeSym ?? ''}`, weight: 1.0 },
        ],
        onPrimary: () => runAndClose(() => onOpenTrade(activeSym)),
      },
      {
        id: 'act:portfolio',
        group: 'actions',
        kind: 'action',
        icon: 'wallet',
        title: 'Switch portfolio',
        subtitle: portfolioSummary || undefined,
        kbd: 'P',
        defaultVisible: true,
        fields: [
          { text: 'Switch portfolio', weight: 1.5 },
          { text: `account wallet manage ${portfolioSummary}`, weight: 0.9 },
        ],
        onPrimary: () => {
          if (portfolios.length <= 1) {
            runAndClose(onOpenPortfolioModal);
          } else {
            mode = 'portfolio';
            query = '';
            activeIndex = 0;
            void tick().then(() => inputEl?.focus());
          }
        },
      },
      {
        id: 'act:refresh',
        group: 'actions',
        kind: 'action',
        icon: 'refresh',
        title: 'Refresh quotes & data',
        subtitle: offline ? 'Offline cache mode' : 'Fetch latest live prices',
        kbd: 'R',
        defaultVisible: true,
        fields: [
          { text: 'Refresh quotes and data', weight: 1.5 },
          { text: 'sync reload prices market update', weight: 1.0 },
        ],
        onPrimary: () => runAndClose(onRefreshQuotes),
      },
      {
        id: 'act:rail',
        group: 'actions',
        kind: 'action',
        icon: 'sidebar',
        title: railOpen ? 'Hide watchlist rail' : 'Show watchlist rail',
        kbd: '[',
        defaultVisible: false,
        fields: [
          { text: 'Toggle watchlist rail sidebar', weight: 1.4 },
          { text: 'hide show panel drawer', weight: 0.9 },
        ],
        onPrimary: () => runAndClose(onToggleRail),
      },
      {
        id: 'act:offline',
        group: 'actions',
        kind: 'action',
        icon: 'layers',
        title: offline ? 'Switch to Live quotes' : 'Switch to Offline cache mode',
        subtitle: offline ? 'Currently using local SQLite only' : 'Currently fetching live Yahoo quotes',
        defaultVisible: false,
        fields: [
          { text: 'Toggle offline live cache mode', weight: 1.4 },
          { text: 'sqlite network quotes', weight: 0.9 },
        ],
        onPrimary: () => runAndClose(onToggleOffline),
      },
      {
        id: 'act:overview',
        group: 'actions',
        kind: 'action',
        icon: 'layers',
        title: 'Go to Portfolio Overview',
        defaultVisible: false,
        fields: [
          { text: 'Go to Portfolio Overview', weight: 1.4 },
          { text: 'home dashboard holdings allocation equity curve', weight: 0.9 },
        ],
        onPrimary: () => runAndClose(onGoOverview),
      },
      {
        id: 'act:transactions',
        group: 'actions',
        kind: 'action',
        icon: 'table',
        title: 'Go to Transactions Ledger',
        defaultVisible: false,
        fields: [
          { text: 'Go to Transactions Ledger', weight: 1.4 },
          { text: 'history trades buys sells dividends splits', weight: 0.9 },
        ],
        onPrimary: () => runAndClose(onGoTransactions),
      },
      {
        id: 'act:settings',
        group: 'actions',
        kind: 'action',
        icon: 'settings',
        title: 'Open Settings',
        subtitle: 'SEC User-Agent, alert policies, notification channels',
        defaultVisible: false,
        fields: [
          { text: 'Open Settings', weight: 1.5 },
          { text: 'preferences sec edgar notifications channels schedule', weight: 0.9 },
        ],
        onPrimary: () => runAndClose(onOpenSettings),
      },
      {
        id: 'act:check-alerts',
        group: 'actions',
        kind: 'action',
        icon: 'bell',
        title: 'Run alert check now',
        subtitle: 'Evaluate filings, trials, catalysts & press releases',
        defaultVisible: false,
        fields: [
          { text: 'Run alert check now', weight: 1.4 },
          { text: 'sync poll notifications inbox', weight: 0.9 },
        ],
        onPrimary: () => runAndClose(onCheckAlerts),
      },
      {
        id: 'act:manage-pf',
        group: 'actions',
        kind: 'action',
        icon: 'wallet',
        title: 'Manage portfolios',
        subtitle: 'Create, rename, or delete portfolios',
        defaultVisible: false,
        fields: [
          { text: 'Manage portfolios', weight: 1.4 },
          { text: 'create new rename delete portfolio', weight: 0.9 },
        ],
        onPrimary: () => runAndClose(onOpenPortfolioModal),
      },
      {
        id: 'act:theme',
        group: 'actions',
        kind: 'action',
        icon: theme === 'dark' ? 'sun' : 'moon',
        title:
          theme === 'dark'
            ? 'Switch to Archival Folio (Light theme)'
            : 'Switch to Inkwell Slate (Dark theme)',
        defaultVisible: false,
        fields: [
          { text: 'Toggle color theme light dark', weight: 1.4 },
          { text: 'archival folio inkwell slate appearance', weight: 0.9 },
        ],
        onPrimary: () => runAndClose(onToggleTheme),
      },
    ];

    if (watchlists.length > 1) {
      coreActions.push({
        id: 'act:watchlist-switch',
        group: 'actions',
        kind: 'action',
        icon: 'star',
        title: 'Switch watchlist',
        subtitle: watchlists.map((w) => w.name).join(' · '),
        defaultVisible: false,
        fields: [
          { text: 'Switch watchlist', weight: 1.4 },
          { text: watchlists.map((w) => w.name).join(' '), weight: 1.0 },
        ],
        onPrimary: () => {
          mode = 'watchlist';
          query = '';
          activeIndex = 0;
          void tick().then(() => inputEl?.focus());
        },
      });
    }

    // Individual portfolios directly matchable when searching
    if (hasQuery && portfolios.length > 1) {
      for (const p of portfolios) {
        coreActions.push({
          id: `act:pf:${p.id}`,
          group: 'actions',
          kind: 'action',
          icon: 'wallet',
          title: `Portfolio: ${p.name}`,
          subtitle: p.id === activePortfolioId ? `${p.base_currency} · Active` : `Switch to ${p.base_currency} portfolio`,
          activeCheck: p.id === activePortfolioId,
          defaultVisible: false,
          fields: [
            { text: p.name, weight: 1.5 },
            { text: `portfolio switch ${p.base_currency}`, weight: 0.8 },
          ],
          onPrimary: () => runAndClose(() => onSelectPortfolio(p.id)),
        });
      }
    }

    const actionRows: PaletteRow[] = [];
    for (const act of coreActions) {
      if (!hasQuery) {
        if (act.defaultVisible) {
          actionRows.push({ ...act, score: 1 });
        }
      } else {
        const s = fuzzyScore(q, act.fields);
        if (s > 0) actionRows.push({ ...act, score: s });
      }
    }
    if (hasQuery) actionRows.sort((a, b) => b.score - a.score);
    const shownActions = hasQuery ? actionRows.slice(0, 5) : actionRows;

    if (shownActions.length > 0) {
      out.push({
        id: 'actions',
        label: 'Quick actions',
        items: shownActions,
      });
    }

    // 3. Research & Catalysts
    const researchRows: PaletteRow[] = [];

    // Upcoming catalysts from backend index
    const catalysts = paletteIndex?.catalysts ?? [];
    const matchedCatalysts: PaletteRow[] = [];
    for (const cat of catalysts) {
      const s = fuzzyScore(q, [
        { text: cat.symbol, weight: 1.5 },
        { text: cat.title, weight: 1.45 },
        { text: cat.program_name ?? '', weight: 1.3 },
        { text: cat.trial_nct_id ?? '', weight: 1.25 },
        { text: cat.asset_name, weight: 0.9 },
        { text: `${CATALYST_TYPE_LABELS[cat.catalyst_type]} catalyst calendar`, weight: 0.75 },
      ]);
      if (hasQuery && s === 0) continue;

      const asset = assetsById[cat.asset_id];
      const dateDisplay = cat.date_precision === 'exact' ? cat.target_date : cat.date_label || cat.target_date;
      matchedCatalysts.push({
        id: `cat:${cat.id}`,
        group: 'research',
        kind: 'catalyst',
        icon: 'calendar',
        title: `${cat.symbol} · ${cat.title}`,
        subtitle: cat.program_name ? `${cat.program_name} · Catalyst Calendar` : 'Catalyst Calendar',
        badgeText: dateDisplay,
        badgeAccent: true,
        secondaryHint: 'Ticker Catalysts',
        score: s + (cat.is_held ? 10 : cat.is_watchlisted ? 5 : 0),
        onPrimary: () => runAndClose(() => onOpenHubTab('catalysts', { catalystId: cat.id })),
        onSecondary: asset
          ? () =>
              runAndClose(() =>
                onOpenAsset(asset, { viewMode: 'research', researchSubTab: 'catalysts' }),
              )
          : () => runAndClose(() => onOpenSymbolTab(cat.symbol, { viewMode: 'research', researchSubTab: 'catalysts' })),
      });
    }
    if (hasQuery) matchedCatalysts.sort((a, b) => b.score - a.score);
    researchRows.push(...matchedCatalysts.slice(0, hasQuery ? 5 : 2));

    // Hub destinations
    const hubItems: Array<Omit<PaletteRow, 'score'> & { fields: FuzzyField[]; defaultVisible: boolean }> = [
      {
        id: 'hub:matrix',
        group: 'research',
        kind: 'action',
        icon: 'table',
        title: 'Open Biotech Matrix',
        badgeText: 'Research Hub',
        defaultVisible: true,
        fields: [
          { text: 'Open Biotech Matrix', weight: 1.5 },
          { text: 'research hub clinical phase runway pipeline ev valuation', weight: 1.0 },
        ],
        onPrimary: () => runAndClose(() => onOpenHubTab('matrix')),
      },
      {
        id: 'hub:catalysts',
        group: 'research',
        kind: 'action',
        icon: 'calendar',
        title: 'Open Catalyst Calendar',
        badgeText: 'Research Hub',
        defaultVisible: matchedCatalysts.length === 0,
        fields: [
          { text: 'Open Catalyst Calendar', weight: 1.5 },
          { text: 'research hub pdufa timeline milestones events', weight: 1.0 },
        ],
        onPrimary: () => runAndClose(() => onOpenHubTab('catalysts')),
      },
      {
        id: 'hub:funds',
        group: 'research',
        kind: 'action',
        icon: 'bank',
        title: 'Open Hedge Funds 13F',
        badgeText: 'Research Hub',
        defaultVisible: true,
        fields: [
          { text: 'Open Hedge Funds 13F', weight: 1.5 },
          { text: 'institutional ownership smart money consensus filings', weight: 1.0 },
        ],
        onPrimary: () => runAndClose(() => onOpenHubTab('funds')),
      },
      {
        id: 'hub:alerts',
        group: 'research',
        kind: 'action',
        icon: 'bell',
        title: 'Open Alerts Inbox',
        badgeText: unreadAlerts > 0 ? `${unreadAlerts} unread` : 'Research Hub',
        badgeAccent: unreadAlerts > 0,
        defaultVisible: true,
        fields: [
          { text: 'Open Alerts Inbox', weight: 1.5 },
          { text: 'notifications sec filings trial shifts digest', weight: 1.0 },
        ],
        onPrimary: () => runAndClose(() => onOpenHubTab('alerts')),
      },
      {
        id: 'hub:coverage',
        group: 'research',
        kind: 'action',
        icon: 'layers',
        title: 'Open Research Coverage',
        badgeText: 'Research Hub',
        defaultVisible: false,
        fields: [
          { text: 'Open Research Coverage', weight: 1.5 },
          { text: 'thesis notes analyst ratings overview', weight: 1.0 },
        ],
        onPrimary: () => runAndClose(() => onOpenHubTab('coverage')),
      },
    ];

    for (const h of hubItems) {
      if (!hasQuery) {
        if (h.defaultVisible) researchRows.push({ ...h, score: 1 });
      } else {
        const s = fuzzyScore(q, h.fields);
        if (s > 0) researchRows.push({ ...h, score: s });
      }
    }

    // Tracked 13F funds (shown on search)
    if (hasQuery && paletteIndex?.funds.length) {
      const matchedFunds: PaletteRow[] = [];
      for (const f of paletteIndex.funds) {
        const s = fuzzyScore(q, [
          { text: f.short_name, weight: 1.5 },
          { text: f.name, weight: 1.35 },
          { text: f.cik, weight: 1.1 },
          { text: 'hedge fund 13f institutional', weight: 0.6 },
        ]);
        if (s === 0) continue;
        const baseSub =
          f.short_name && f.short_name !== f.name ? `${f.name} · 13F` : '13F Holdings';
        matchedFunds.push({
          id: `fund:${f.id}`,
          group: 'research',
          kind: 'fund',
          icon: 'bank',
          title: f.short_name || f.name,
          subtitle: f.enabled ? baseSub : `${baseSub} · Disabled`,
          badgeText: `CIK ${f.cik.replace(/^0+/, '') || f.cik}`,
          score: s + (f.enabled ? 2 : 0),
          onPrimary: () => runAndClose(() => onOpenHubTab('funds', { fundId: f.id })),
        });
      }
      matchedFunds.sort((a, b) => b.score - a.score);
      researchRows.push(...matchedFunds.slice(0, 4));
    }

    if (researchRows.length > 0) {
      const hasCatalystRow = researchRows.some((r) => r.kind === 'catalyst');
      out.push({
        id: 'research',
        label: 'Research & catalysts',
        hint: hasCatalystRow ? '↵ Calendar · Tab Ticker' : undefined,
        items: researchRows,
      });
    }

    // 4. Remote Market Search (Yahoo Finance)
    if (hasQuery && !offline) {
      const remoteRows: PaletteRow[] = [];
      for (const r of marketResults) {
        if (seenSymbols.has(r.symbol.toUpperCase())) continue;
        remoteRows.push({
          id: `mkt:${r.symbol}`,
          group: 'market',
          kind: 'market',
          icon: 'candlestick',
          title: r.symbol,
          monoTitle: true,
          subtitle: `${r.name} · ${r.exchange} · ${r.quote_type}`,
          marketResult: r,
          secondaryHint: 'Research',
          score: 50,
          onPrimary: () => runAndClose(() => onOpenSymbolTab(r.symbol, { viewMode: 'chart' })),
          onSecondary: () =>
            runAndClose(() =>
              onOpenSymbolTab(r.symbol, { viewMode: 'research', researchSubTab: 'thesis' }),
            ),
        });
      }

      // Direct open fallback when query looks like a ticker and isn't already listed
      const upper = q.toUpperCase();
      const looksLikeSymbol = /^[A-Z0-9][A-Z0-9.\-^=]{0,11}$/.test(upper);
      const alreadyListed =
        seenSymbols.has(upper) ||
        remoteRows.some((r) => r.title.toUpperCase() === upper);
      if (looksLikeSymbol && !alreadyListed && !marketSearching) {
        remoteRows.push({
          id: `mkt:direct:${upper}`,
          group: 'market',
          kind: 'market',
          icon: 'arrow-up-right',
          title: upper,
          monoTitle: true,
          subtitle: `Open ${upper} via Yahoo Finance`,
          score: 10,
          onPrimary: () => runAndClose(() => onOpenSymbolTab(upper, { viewMode: 'chart' })),
          onSecondary: () =>
            runAndClose(() =>
              onOpenSymbolTab(upper, { viewMode: 'research', researchSubTab: 'thesis' }),
            ),
        });
      }

      if (remoteRows.length > 0 || marketSearching) {
        out.push({
          id: 'market',
          label: 'Market search (Yahoo Finance)',
          hint: '↵ Chart · Tab Research',
          items: remoteRows,
        });
      }
    }

    return out;
  });

  const flatItems = $derived(sections.flatMap((s) => s.items));

  // Keep activeIndex in bounds whenever filtered results change
  $effect(() => {
    const len = flatItems.length;
    if (len === 0) {
      activeIndex = 0;
    } else if (activeIndex >= len) {
      activeIndex = 0;
    }
  });

  function scrollActiveIntoView(index: number) {
    void tick().then(() => {
      const el = listEl?.querySelector<HTMLElement>(`[data-cmd-idx="${index}"]`);
      el?.scrollIntoView({ block: 'nearest' });
    });
  }

  function moveSelection(delta: number) {
    const len = flatItems.length;
    if (len === 0) return;
    activeIndex = (activeIndex + delta + len) % len;
    scrollActiveIntoView(activeIndex);
  }

  function handleKeydown(e: KeyboardEvent) {
    if (!open || e.isComposing) return;

    if (e.key === 'ArrowDown') {
      e.preventDefault();
      moveSelection(1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      moveSelection(-1);
    } else if (e.key === 'Enter') {
      if (e.target instanceof HTMLButtonElement) return;
      e.preventDefault();
      const item = flatItems[activeIndex];
      if (item) item.onPrimary();
    } else if (e.key === 'Tab') {
      e.preventDefault();
      const item = flatItems[activeIndex];
      if (item?.onSecondary) {
        item.onSecondary();
      } else {
        moveSelection(e.shiftKey ? -1 : 1);
      }
    } else if (e.key === 'Escape') {
      e.preventDefault();
      if (mode !== 'all' && initialMode === 'all') {
        mode = 'all';
        query = '';
        activeIndex = 0;
        void tick().then(() => inputEl?.focus());
      } else {
        closeAndRestore();
      }
    } else if (e.key === 'Backspace' && e.target === inputEl && query === '' && mode !== 'all') {
      e.preventDefault();
      mode = 'all';
      activeIndex = 0;
    }
  }

  function rowOffset(sectionIndex: number): number {
    let offset = 0;
    for (let i = 0; i < sectionIndex; i += 1) {
      offset += sections[i].items.length;
    }
    return offset;
  }

  const placeholderText = $derived(
    mode === 'portfolio'
      ? 'Filter portfolios…'
      : mode === 'watchlist'
        ? 'Filter watchlists…'
        : 'Jump to ticker, action, portfolio, fund, or catalyst…',
  );
</script>

<svelte:window onkeydown={handleKeydown} />

{#if open}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="cmd-backdrop"
    onpointerdown={(e) => {
      if (e.target === e.currentTarget) closeAndRestore();
    }}
  >
    <div
      class="cmd-dialog"
      role="dialog"
      aria-modal="true"
      aria-label="Command palette"
      tabindex="-1"
    >
      <div class="cmd-header">
        <Icon name="search" size={15} class="cmd-search-icon" />

        {#if mode !== 'all'}
          <button
            type="button"
            class="cmd-mode-chip"
            onclick={() => {
              mode = 'all';
              query = '';
              activeIndex = 0;
              inputEl?.focus();
            }}
            title="Back to all results (Backspace)"
          >
            <span>{mode === 'portfolio' ? 'Portfolios' : 'Watchlists'}</span>
            <Icon name="close" size={10} />
          </button>
        {/if}

        <label for="tome-cmd-input" class="sr-only">{placeholderText}</label>
        <input
          id="tome-cmd-input"
          bind:this={inputEl}
          type="text"
          class="cmd-input"
          value={query}
          oninput={(e) => {
            query = (e.currentTarget as HTMLInputElement).value;
            activeIndex = 0;
          }}
          placeholder={placeholderText}
          autocomplete="off"
          spellcheck="false"
          role="combobox"
          aria-expanded="true"
          aria-controls="tome-cmd-results"
          aria-autocomplete="list"
          aria-activedescendant={flatItems[activeIndex] ? `cmd-opt-${activeIndex}` : undefined}
        />

        <button
          type="button"
          class="cmd-esc-btn"
          onclick={closeAndRestore}
          title="Close (Esc)"
          aria-label="Close command palette"
        >
          <kbd>ESC</kbd>
        </button>
      </div>

      <div id="tome-cmd-results" class="cmd-body" role="listbox" bind:this={listEl}>
        {#if sections.length === 0 && !marketSearching}
          <div class="cmd-empty">
            <p>No matches for "{query.trim()}".</p>
            {#if offline}
              <p class="cmd-empty-sub">Offline cache mode — live Yahoo Finance search is paused.</p>
            {/if}
          </div>
        {:else}
          {#each sections as section, sIdx (section.id)}
            {@const baseIdx = rowOffset(sIdx)}
            <section class="cmd-section" aria-label={section.label}>
              <div class="cmd-section-head">
                <span class="cmd-section-title">{section.label}</span>
                {#if section.hint}
                  <span class="cmd-section-hint mono">{section.hint}</span>
                {/if}
              </div>

              {#if section.id === 'market' && marketSearching && section.items.length === 0}
                <div class="cmd-searching">Searching Yahoo Finance…</div>
              {:else}
                {#each section.items as item, i (item.id)}
                  {@const idx = baseIdx + i}
                  {@const isActive = idx === activeIndex}
                  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_interactive_supports_focus -->
                  <div
                    id="cmd-opt-{idx}"
                    class="cmd-row"
                    class:active={isActive}
                    role="option"
                    aria-selected={isActive}
                    data-cmd-idx={idx}
                    onpointermove={() => {
                      if (activeIndex !== idx) activeIndex = idx;
                    }}
                    onclick={() => item.onPrimary()}
                  >
                    <div class="cmd-row-left">
                      <span class="cmd-row-icon" class:accent={isActive}>
                        <Icon name={item.icon} size={15} />
                      </span>
                      <div class="cmd-row-text">
                        <span class="cmd-row-title" class:mono={item.monoTitle}>
                          {#each highlightFuzzy(item.title, query) as seg}
                            {#if seg.hit}<mark class="cmd-hit">{seg.text}</mark>{:else}{seg.text}{/if}
                          {/each}
                        </span>
                        {#if item.subtitle}
                          <span class="cmd-row-sub">
                            {#each highlightFuzzy(item.subtitle, query) as seg}
                              {#if seg.hit}<mark class="cmd-hit">{seg.text}</mark>{:else}{seg.text}{/if}
                            {/each}
                          </span>
                        {/if}
                      </div>
                    </div>

                    <div class="cmd-row-right">
                      {#if item.marketResult}
                        {@const mr = item.marketResult}
                        <div class="cmd-inline-actions">
                          <button
                            type="button"
                            class="btn btn-xs"
                            title="Pin to watchlist"
                            onclick={(e) => {
                              e.stopPropagation();
                              runAndClose(() => onWatchSymbol(mr.symbol));
                            }}
                          >
                            Watch
                          </button>
                          <button
                            type="button"
                            class="btn btn-xs btn-buy"
                            title="Log buy trade"
                            onclick={(e) => {
                              e.stopPropagation();
                              runAndClose(() => onOpenTrade(mr.symbol));
                            }}
                          >
                            Buy
                          </button>
                        </div>
                      {:else}
                        {#if item.priceText}
                          <span class="cmd-price mono">{item.priceText}</span>
                        {/if}
                        {#if item.pctText}
                          <span
                            class="cmd-pct mono {item.pctClass ?? 'muted'}"
                            class:pill={item.pctBadge || isActive}
                          >
                            {item.pctText}
                          </span>
                        {/if}
                        {#if item.activeCheck}
                          <span class="cmd-active-dot" aria-label="Active"></span>
                        {/if}
                        {#if item.badgeText}
                          <span class="cmd-badge mono" class:accent={item.badgeAccent}>
                            {item.badgeText}
                          </span>
                        {/if}
                        {#if item.kbd}
                          <kbd class="cmd-kbd">{item.kbd}</kbd>
                        {/if}
                      {/if}
                    </div>
                  </div>
                {/each}
                {#if section.id === 'market' && marketSearching}
                  <div class="cmd-searching">Refreshing Yahoo results…</div>
                {/if}
              {/if}
            </section>
          {/each}
        {/if}
      </div>

      <div class="cmd-footer">
        <div class="cmd-footer-hints">
          <span class="cmd-hint-item mono">
            <kbd>↑↓</kbd>
            <span>Navigate</span>
          </span>
          <span class="cmd-hint-item mono">
            <kbd>↵</kbd>
            <span>Open</span>
          </span>
          <span class="cmd-hint-item mono">
            <kbd>Tab</kbd>
            <span>{flatItems[activeIndex]?.secondaryHint ?? 'Next'}</span>
          </span>
        </div>
        <span class="cmd-footer-meta mono">
          {#if indexLoading}
            Indexing…
          {:else if offline}
            Offline · {shortcutLabel}
          {:else}
            {shortcutLabel}
          {/if}
        </span>
      </div>
    </div>
  </div>
{/if}
