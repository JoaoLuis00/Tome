import type { IconName } from '../components/Icon.svelte';
import { assetSymbol, fmtMoney, fmtPct, fmtQty, num, signClass } from './format';
import { fuzzyScore, type FuzzyField } from './fuzzy';
import type {
  CatalystType,
  CommandPaletteIndex,
  PaletteAssetEntry,
  ProgramStage,
  TickerNavTarget,
  WatchlistSummary,
} from './researchTypes';
import type {
  Asset,
  Portfolio,
  QuoteSummary,
  SearchResult,
  SnapshotPositionEntry,
} from './types';

export type PaletteMode = 'all' | 'portfolio' | 'watchlist';
export type HubTab =
  | 'matrix'
  | 'discover'
  | 'targets'
  | 'catalysts'
  | 'funds'
  | 'alerts'
  | 'coverage';

export type PaletteSectionId =
  | 'portfolios'
  | 'watchlists'
  | 'tickers'
  | 'actions'
  | 'research'
  | 'market';

export interface PaletteRow {
  id: string;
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

export interface PaletteSection {
  id: PaletteSectionId;
  label: string;
  hint?: string;
  items: PaletteRow[];
}

export interface PaletteBuildInput {
  mode: PaletteMode;
  query: string;
  portfolios: Portfolio[];
  activePortfolioId: string | null;
  watchlists: WatchlistSummary[];
  activeWatchlistId: string | null;
  assetsById: Record<string, Asset>;
  quotesByAssetId: Record<string, QuoteSummary>;
  activeTickerAsset: Asset | null;
  offline: boolean;
  theme: 'dark' | 'light';
  railOpen: boolean;
  unreadAlerts: number;
  paletteIndex: CommandPaletteIndex | null;
  paletteMetaByAssetId: Map<string, PaletteAssetEntry>;
  positionByAssetId: Map<string, SnapshotPositionEntry>;
  activeWatchSet: Set<string>;
  marketResults: SearchResult[];
  marketSearching: boolean;
}

export interface PaletteActions {
  enterMode: (next: PaletteMode) => void;
  openAsset: (asset: Asset, target?: TickerNavTarget) => void;
  openSymbolTab: (symbol: string, target?: TickerNavTarget) => void;
  openTrade: (symbol?: string) => void;
  selectPortfolio: (id: string) => void;
  openPortfolioModal: () => void;
  selectWatchlist: (id: string) => void;
  toggleTheme: () => void;
  toggleOffline: () => void;
  toggleRail: () => void;
  refreshQuotes: () => void;
  openSettings: () => void;
  goOverview: () => void;
  goTransactions: () => void;
  openHubTab: (tab: HubTab, opts?: { catalystId?: string; fundId?: string }) => void;
  checkAlerts: () => void;
}

type SearchableRowSpec = Omit<PaletteRow, 'score'> & {
  fields: FuzzyField[];
  defaultVisible: boolean;
};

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

function filterSearchableRows(
  specs: SearchableRowSpec[],
  q: string,
  hasQuery: boolean,
): PaletteRow[] {
  const rows: PaletteRow[] = [];
  for (const spec of specs) {
    if (!hasQuery) {
      if (spec.defaultVisible) {
        const { fields: _fields, defaultVisible: _defaultVisible, ...row } = spec;
        rows.push({ ...row, score: 1 });
      }
    } else {
      const s = fuzzyScore(q, spec.fields);
      if (s > 0) {
        const { fields: _fields, defaultVisible: _defaultVisible, ...row } = spec;
        rows.push({ ...row, score: s });
      }
    }
  }
  return rows;
}

function buildTickerSubtitle(
  asset: Asset,
  pos?: SnapshotPositionEntry,
  meta?: PaletteAssetEntry,
): string {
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

function buildPortfolioPickerSection(
  input: PaletteBuildInput,
  actions: PaletteActions,
  q: string,
  hasQuery: boolean,
): PaletteSection {
  const items: PaletteRow[] = [];
  for (const p of input.portfolios) {
    const s = fuzzyScore(q, [
      { text: p.name, weight: 1.5 },
      { text: p.base_currency, weight: 1.0 },
    ]);
    if (hasQuery && s === 0) continue;
    const isCurrent = p.id === input.activePortfolioId;
    items.push({
      id: `pf:${p.id}`,
      kind: 'action',
      icon: 'wallet',
      title: p.name,
      subtitle: `${p.base_currency}${isCurrent ? ' · Active' : ''}`,
      activeCheck: isCurrent,
      badgeText: p.base_currency,
      score: s + (isCurrent ? 2 : 0),
      onPrimary: () => actions.selectPortfolio(p.id),
    });
  }
  if (hasQuery) items.sort((a, b) => b.score - a.score);
  items.push({
    id: 'pf:manage',
    kind: 'action',
    icon: 'plus',
    title: 'Manage portfolios',
    subtitle: 'Create, rename, or delete portfolios',
    score: 1,
    onPrimary: actions.openPortfolioModal,
  });
  return { id: 'portfolios', label: 'Switch portfolio', items };
}

function buildWatchlistPickerSection(
  input: PaletteBuildInput,
  actions: PaletteActions,
  q: string,
  hasQuery: boolean,
): PaletteSection | null {
  const items: PaletteRow[] = [];
  for (const w of input.watchlists) {
    const s = fuzzyScore(q, [{ text: w.name, weight: 1.5 }]);
    if (hasQuery && s === 0) continue;
    const isCurrent = w.id === input.activeWatchlistId;
    items.push({
      id: `wl:${w.id}`,
      kind: 'action',
      icon: 'star',
      title: w.name,
      subtitle: `${w.item_count} ticker${w.item_count === 1 ? '' : 's'}${isCurrent ? ' · Active' : ''}`,
      activeCheck: isCurrent,
      score: s + (isCurrent ? 2 : 0),
      onPrimary: () => actions.selectWatchlist(w.id),
    });
  }
  if (items.length === 0) return null;
  if (hasQuery) items.sort((a, b) => b.score - a.score);
  return { id: 'watchlists', label: 'Switch watchlist', items };
}

function buildTickersSection(
  input: PaletteBuildInput,
  actions: PaletteActions,
  q: string,
  hasQuery: boolean,
): { section: PaletteSection | null; seenSymbols: Set<string> } {
  const tickerRows: PaletteRow[] = [];
  const seenSymbols = new Set<string>();

  for (const asset of Object.values(input.assetsById)) {
    const sym = assetSymbol(asset);
    const pos = input.positionByAssetId.get(asset.id);
    const meta = input.paletteMetaByAssetId.get(asset.id);
    const isHeld = Boolean(pos) || Boolean(meta?.is_held);
    const isWatched = input.activeWatchSet.has(asset.id) || Boolean(meta?.is_watchlisted);
    const quote = input.quotesByAssetId[asset.id] ?? pos?.quote ?? meta?.cached_quote ?? null;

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
      ? isHeld
        ? 14
        : isWatched
          ? 8
          : 0
      : (pos ? 1000 + Math.min(500, Math.log10(Math.max(1, mv)) * 60) : 0) +
        (input.activeWatchSet.has(asset.id) ? 350 : isWatched ? 200 : 0) +
        (meta?.has_biotech ? 60 : 0);

    const pct = quote?.day_change_pct ?? null;
    const pctNum = pct !== null ? num(pct) : null;

    tickerRows.push({
      id: `asset:${asset.id}`,
      kind: 'ticker',
      icon: meta?.has_biotech ? 'biotech' : 'candlestick',
      title: sym,
      monoTitle: true,
      subtitle: buildTickerSubtitle(asset, pos, meta),
      priceText: quote ? fmtMoney(quote.price, asset.currency) : undefined,
      pctText: pct !== null ? fmtPct(pct) : undefined,
      pctClass: pct !== null ? signClass(pct) : undefined,
      pctBadge: pctNum !== null && Math.abs(pctNum) >= 4,
      secondaryHint: 'Research',
      score: rawScore + priorityBoost,
      onPrimary: () => actions.openAsset(asset, { viewMode: 'chart' }),
      onSecondary: () =>
        actions.openAsset(asset, { viewMode: 'research', researchSubTab: 'thesis' }),
    });
  }

  tickerRows.sort((a, b) => b.score - a.score || a.title.localeCompare(b.title));
  const shownTickers = tickerRows.slice(0, hasQuery ? 7 : 5);
  for (const r of shownTickers) seenSymbols.add(r.title.toUpperCase());

  return {
    section:
      shownTickers.length > 0
        ? {
            id: 'tickers',
            label: 'Tickers & holdings',
            hint: '↵ Chart · Tab Research',
            items: shownTickers,
          }
        : null,
    seenSymbols,
  };
}

function buildActionsSection(
  input: PaletteBuildInput,
  actions: PaletteActions,
  q: string,
  hasQuery: boolean,
): PaletteSection | null {
  const portfolioSummary = input.portfolios
    .slice(0, 3)
    .map((p) => `${p.name} (${p.base_currency})`)
    .join(' · ');
  const activeSym = input.activeTickerAsset ? assetSymbol(input.activeTickerAsset) : undefined;

  const coreActions: SearchableRowSpec[] = [
    {
      id: 'act:trade',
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
      onPrimary: () => actions.openTrade(activeSym),
    },
    {
      id: 'act:portfolio',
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
        if (input.portfolios.length <= 1) {
          actions.openPortfolioModal();
        } else {
          actions.enterMode('portfolio');
        }
      },
    },
    {
      id: 'act:refresh',
      kind: 'action',
      icon: 'refresh',
      title: 'Refresh quotes & data',
      subtitle: input.offline ? 'Offline cache mode' : 'Fetch latest live prices',
      kbd: 'R',
      defaultVisible: true,
      fields: [
        { text: 'Refresh quotes and data', weight: 1.5 },
        { text: 'sync reload prices market update', weight: 1.0 },
      ],
      onPrimary: actions.refreshQuotes,
    },
    {
      id: 'act:rail',
      kind: 'action',
      icon: 'sidebar',
      title: input.railOpen ? 'Hide watchlist rail' : 'Show watchlist rail',
      kbd: '[',
      defaultVisible: false,
      fields: [
        { text: 'Toggle watchlist rail sidebar', weight: 1.4 },
        { text: 'hide show panel drawer', weight: 0.9 },
      ],
      onPrimary: actions.toggleRail,
    },
    {
      id: 'act:offline',
      kind: 'action',
      icon: 'layers',
      title: input.offline ? 'Switch to Live quotes' : 'Switch to Offline cache mode',
      subtitle: input.offline
        ? 'Currently using local SQLite only'
        : 'Currently fetching live Yahoo quotes',
      defaultVisible: false,
      fields: [
        { text: 'Toggle offline live cache mode', weight: 1.4 },
        { text: 'sqlite network quotes', weight: 0.9 },
      ],
      onPrimary: actions.toggleOffline,
    },
    {
      id: 'act:overview',
      kind: 'action',
      icon: 'layers',
      title: 'Go to Portfolio Overview',
      defaultVisible: false,
      fields: [
        { text: 'Go to Portfolio Overview', weight: 1.4 },
        { text: 'home dashboard holdings allocation equity curve', weight: 0.9 },
      ],
      onPrimary: actions.goOverview,
    },
    {
      id: 'act:transactions',
      kind: 'action',
      icon: 'table',
      title: 'Go to Transactions Ledger',
      defaultVisible: false,
      fields: [
        { text: 'Go to Transactions Ledger', weight: 1.4 },
        { text: 'history trades buys sells dividends splits', weight: 0.9 },
      ],
      onPrimary: actions.goTransactions,
    },
    {
      id: 'act:settings',
      kind: 'action',
      icon: 'settings',
      title: 'Open Settings',
      subtitle: 'SEC User-Agent, alert policies, notification channels',
      defaultVisible: false,
      fields: [
        { text: 'Open Settings', weight: 1.5 },
        { text: 'preferences sec edgar notifications channels schedule', weight: 0.9 },
      ],
      onPrimary: actions.openSettings,
    },
    {
      id: 'act:check-alerts',
      kind: 'action',
      icon: 'bell',
      title: 'Run alert check now',
      subtitle: 'Evaluate filings, trials, catalysts & press releases',
      defaultVisible: false,
      fields: [
        { text: 'Run alert check now', weight: 1.4 },
        { text: 'sync poll notifications inbox', weight: 0.9 },
      ],
      onPrimary: actions.checkAlerts,
    },
    {
      id: 'act:manage-pf',
      kind: 'action',
      icon: 'wallet',
      title: 'Manage portfolios',
      subtitle: 'Create, rename, or delete portfolios',
      defaultVisible: false,
      fields: [
        { text: 'Manage portfolios', weight: 1.4 },
        { text: 'create new rename delete portfolio', weight: 0.9 },
      ],
      onPrimary: actions.openPortfolioModal,
    },
    {
      id: 'act:theme',
      kind: 'action',
      icon: input.theme === 'dark' ? 'sun' : 'moon',
      title:
        input.theme === 'dark'
          ? 'Switch to Archival Folio (Light theme)'
          : 'Switch to Inkwell Slate (Dark theme)',
      defaultVisible: false,
      fields: [
        { text: 'Toggle color theme light dark', weight: 1.4 },
        { text: 'archival folio inkwell slate appearance', weight: 0.9 },
      ],
      onPrimary: actions.toggleTheme,
    },
  ];

  if (input.watchlists.length > 1) {
    coreActions.push({
      id: 'act:watchlist-switch',
      kind: 'action',
      icon: 'star',
      title: 'Switch watchlist',
      subtitle: input.watchlists.map((w) => w.name).join(' · '),
      defaultVisible: false,
      fields: [
        { text: 'Switch watchlist', weight: 1.4 },
        { text: input.watchlists.map((w) => w.name).join(' '), weight: 1.0 },
      ],
      onPrimary: () => actions.enterMode('watchlist'),
    });
  }

  if (hasQuery && input.portfolios.length > 1) {
    for (const p of input.portfolios) {
      coreActions.push({
        id: `act:pf:${p.id}`,
        kind: 'action',
        icon: 'wallet',
        title: `Portfolio: ${p.name}`,
        subtitle:
          p.id === input.activePortfolioId
            ? `${p.base_currency} · Active`
            : `Switch to ${p.base_currency} portfolio`,
        activeCheck: p.id === input.activePortfolioId,
        defaultVisible: false,
        fields: [
          { text: p.name, weight: 1.5 },
          { text: `portfolio switch ${p.base_currency}`, weight: 0.8 },
        ],
        onPrimary: () => actions.selectPortfolio(p.id),
      });
    }
  }

  const actionRows = filterSearchableRows(coreActions, q, hasQuery);
  if (hasQuery) actionRows.sort((a, b) => b.score - a.score);
  const shownActions = hasQuery ? actionRows.slice(0, 5) : actionRows;

  return shownActions.length > 0
    ? { id: 'actions', label: 'Quick actions', items: shownActions }
    : null;
}

function buildResearchSection(
  input: PaletteBuildInput,
  actions: PaletteActions,
  q: string,
  hasQuery: boolean,
): PaletteSection | null {
  const researchRows: PaletteRow[] = [];

  const catalysts = input.paletteIndex?.catalysts ?? [];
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

    const asset = input.assetsById[cat.asset_id];
    const dateDisplay =
      cat.date_precision === 'exact' ? cat.target_date : cat.date_label || cat.target_date;
    matchedCatalysts.push({
      id: `cat:${cat.id}`,
      kind: 'catalyst',
      icon: 'calendar',
      title: `${cat.symbol} · ${cat.title}`,
      subtitle: cat.program_name ? `${cat.program_name} · Catalyst Calendar` : 'Catalyst Calendar',
      badgeText: dateDisplay,
      badgeAccent: true,
      secondaryHint: 'Ticker Catalysts',
      score: s + (cat.is_held ? 10 : cat.is_watchlisted ? 5 : 0),
      onPrimary: () => actions.openHubTab('catalysts', { catalystId: cat.id }),
      onSecondary: asset
        ? () => actions.openAsset(asset, { viewMode: 'research', researchSubTab: 'catalysts' })
        : () =>
            actions.openSymbolTab(cat.symbol, {
              viewMode: 'research',
              researchSubTab: 'catalysts',
            }),
    });
  }
  if (hasQuery) matchedCatalysts.sort((a, b) => b.score - a.score);
  researchRows.push(...matchedCatalysts.slice(0, hasQuery ? 5 : 2));

  const hubItems: SearchableRowSpec[] = [
    {
      id: 'hub:matrix',
      kind: 'action',
      icon: 'table',
      title: 'Open Biotech Matrix',
      badgeText: 'Research Hub',
      defaultVisible: true,
      fields: [
        { text: 'Open Biotech Matrix', weight: 1.5 },
        { text: 'research hub clinical phase runway pipeline ev valuation', weight: 1.0 },
      ],
      onPrimary: () => actions.openHubTab('matrix'),
    },
    {
      id: 'hub:discover',
      kind: 'action',
      icon: 'search',
      title: 'Open Opportunity Discovery Radar',
      badgeText: 'Research Hub',
      defaultVisible: true,
      fields: [
        { text: 'Open Opportunity Discovery Radar', weight: 1.5 },
        { text: 'discover 13f cluster 13g 13d stake trial inflection dislocation quick screen', weight: 1.0 },
      ],
      onPrimary: () => actions.openHubTab('discover'),
    },
    {
      id: 'hub:targets',
      kind: 'action',
      icon: 'layers',
      title: 'Open Targets & Pathways Hub',
      badgeText: 'Research Hub',
      defaultVisible: true,
      fields: [
        { text: 'Open Targets & Pathways Hub', weight: 1.5 },
        { text: 'biological target open targets genetics tractability safety europe pmc literature', weight: 1.0 },
      ],
      onPrimary: () => actions.openHubTab('targets'),
    },
    {
      id: 'hub:catalysts',
      kind: 'action',
      icon: 'calendar',
      title: 'Open Catalyst Calendar',
      badgeText: 'Research Hub',
      defaultVisible: matchedCatalysts.length === 0,
      fields: [
        { text: 'Open Catalyst Calendar', weight: 1.5 },
        { text: 'research hub pdufa timeline milestones events', weight: 1.0 },
      ],
      onPrimary: () => actions.openHubTab('catalysts'),
    },
    {
      id: 'hub:funds',
      kind: 'action',
      icon: 'bank',
      title: 'Open Hedge Funds 13F',
      badgeText: 'Research Hub',
      defaultVisible: true,
      fields: [
        { text: 'Open Hedge Funds 13F', weight: 1.5 },
        { text: 'institutional ownership smart money consensus filings', weight: 1.0 },
      ],
      onPrimary: () => actions.openHubTab('funds'),
    },
    {
      id: 'hub:alerts',
      kind: 'action',
      icon: 'bell',
      title: 'Open Alerts Inbox',
      badgeText: input.unreadAlerts > 0 ? `${input.unreadAlerts} unread` : 'Research Hub',
      badgeAccent: input.unreadAlerts > 0,
      defaultVisible: true,
      fields: [
        { text: 'Open Alerts Inbox', weight: 1.5 },
        { text: 'notifications sec filings trial shifts digest', weight: 1.0 },
      ],
      onPrimary: () => actions.openHubTab('alerts'),
    },
    {
      id: 'hub:coverage',
      kind: 'action',
      icon: 'layers',
      title: 'Open Research Coverage',
      badgeText: 'Research Hub',
      defaultVisible: false,
      fields: [
        { text: 'Open Research Coverage', weight: 1.5 },
        { text: 'thesis notes analyst ratings overview', weight: 1.0 },
      ],
      onPrimary: () => actions.openHubTab('coverage'),
    },
  ];
  researchRows.push(...filterSearchableRows(hubItems, q, hasQuery));

  if (hasQuery && input.paletteIndex?.funds.length) {
    const matchedFunds: PaletteRow[] = [];
    for (const f of input.paletteIndex.funds) {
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
        kind: 'fund',
        icon: 'bank',
        title: f.short_name || f.name,
        subtitle: f.enabled ? baseSub : `${baseSub} · Disabled`,
        badgeText: `CIK ${f.cik.replace(/^0+/, '') || f.cik}`,
        score: s + (f.enabled ? 2 : 0),
        onPrimary: () => actions.openHubTab('funds', { fundId: f.id }),
      });
    }
    matchedFunds.sort((a, b) => b.score - a.score);
    researchRows.push(...matchedFunds.slice(0, 4));
  }

  if (researchRows.length === 0) return null;
  const hasCatalystRow = researchRows.some((r) => r.kind === 'catalyst');
  return {
    id: 'research',
    label: 'Research & catalysts',
    hint: hasCatalystRow ? '↵ Calendar · Tab Ticker' : undefined,
    items: researchRows,
  };
}

function buildMarketSection(
  input: PaletteBuildInput,
  actions: PaletteActions,
  q: string,
  seenSymbols: Set<string>,
): PaletteSection | null {
  const remoteRows: PaletteRow[] = [];
  for (const r of input.marketResults) {
    if (seenSymbols.has(r.symbol.toUpperCase())) continue;
    remoteRows.push({
      id: `mkt:${r.symbol}`,
      kind: 'market',
      icon: 'candlestick',
      title: r.symbol,
      monoTitle: true,
      subtitle: `${r.name} · ${r.exchange} · ${r.quote_type}`,
      marketResult: r,
      secondaryHint: 'Research',
      score: 50,
      onPrimary: () => actions.openSymbolTab(r.symbol, { viewMode: 'chart' }),
      onSecondary: () =>
        actions.openSymbolTab(r.symbol, { viewMode: 'research', researchSubTab: 'thesis' }),
    });
  }

  const upper = q.toUpperCase();
  const looksLikeSymbol = /^[A-Z0-9][A-Z0-9.\-^=]{0,11}$/.test(upper);
  const alreadyListed =
    seenSymbols.has(upper) || remoteRows.some((r) => r.title.toUpperCase() === upper);
  if (looksLikeSymbol && !alreadyListed && !input.marketSearching) {
    remoteRows.push({
      id: `mkt:direct:${upper}`,
      kind: 'market',
      icon: 'arrow-up-right',
      title: upper,
      monoTitle: true,
      subtitle: `Open ${upper} via Yahoo Finance`,
      secondaryHint: 'Research',
      score: 10,
      onPrimary: () => actions.openSymbolTab(upper, { viewMode: 'chart' }),
      onSecondary: () =>
        actions.openSymbolTab(upper, { viewMode: 'research', researchSubTab: 'thesis' }),
    });
  }

  if (remoteRows.length === 0 && !input.marketSearching) return null;
  return {
    id: 'market',
    label: 'Market search (Yahoo Finance)',
    hint: '↵ Chart · Tab Research',
    items: remoteRows,
  };
}

export function buildPaletteSections(
  input: PaletteBuildInput,
  actions: PaletteActions,
): PaletteSection[] {
  const q = input.query.trim();
  const hasQuery = q.length > 0;

  if (input.mode === 'portfolio') {
    return [buildPortfolioPickerSection(input, actions, q, hasQuery)];
  }
  if (input.mode === 'watchlist') {
    const watchlistSection = buildWatchlistPickerSection(input, actions, q, hasQuery);
    return watchlistSection ? [watchlistSection] : [];
  }

  const out: PaletteSection[] = [];
  const { section: tickersSection, seenSymbols } = buildTickersSection(input, actions, q, hasQuery);
  if (tickersSection) out.push(tickersSection);

  const actionsSection = buildActionsSection(input, actions, q, hasQuery);
  if (actionsSection) out.push(actionsSection);

  const researchSection = buildResearchSection(input, actions, q, hasQuery);
  if (researchSection) out.push(researchSection);

  if (hasQuery && !input.offline) {
    const marketSection = buildMarketSection(input, actions, q, seenSymbols);
    if (marketSection) out.push(marketSection);
  }

  return out;
}
