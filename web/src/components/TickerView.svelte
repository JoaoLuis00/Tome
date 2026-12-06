<script lang="ts">
  import {
    CandlestickSeries,
    ColorType,
    CrosshairMode,
    HistogramSeries,
    LineSeries,
    LineStyle,
    createChart,
    createSeriesMarkers,
    type IChartApi,
    type IPriceLine,
    type ISeriesApi,
    type ISeriesMarkersPluginApi,
    type SeriesMarker,
    type Time,
    type UTCTimestamp,
  } from 'lightweight-charts';
  import { api } from '../lib/api';
  import { CHART_FONT_FAMILY, getChartPalette } from '../lib/chartTheme';
  import {
    assetSymbol,
    currencySymbol,
    fmtCompact,
    fmtMoney,
    fmtPct,
    fmtQty,
    num,
    signClass,
  } from '../lib/format';
  import { computeEma, computeSma } from '../lib/indicators';
  import { readStoredSize, saveStoredSize, startResizeDrag } from '../lib/resize';
  import { researchApi } from '../lib/researchApi';
  import type {
    AssetCatalystRow,
    DrugProgram,
    PipelineValuationSummary,
    ResearchSubTab,
    SecFiling,
  } from '../lib/researchTypes';
  import Icon from './Icon.svelte';
  import TickerResearchView from './research/TickerResearchView.svelte';
  import type {
    Asset,
    AssetFundamentals,
    Candle,
    ChartRange,
    Currency,
    QuoteSummary,
    SnapshotPositionEntry,
    TransactionEntry,
  } from '../lib/types';

  interface Props {
    asset: Asset;
    portfolioId: string | null;
    baseCurrency: Currency;
    position: SnapshotPositionEntry | null;
    quote: QuoteSummary | null;
    watched: boolean;
    offline: boolean;
    theme: 'dark' | 'light';
    refreshTick: number;
    initialViewMode?: 'chart' | 'research';
    initialResearchSubTab?: ResearchSubTab;
    navTick?: number;
    onNavConsumed?: () => void;
    onQuoteLoaded: (assetId: string, quote: QuoteSummary) => void;
    onToggleWatch: (asset: Asset) => void;
    onOpenTrade: (symbol: string, kind: 'buy' | 'sell' | 'dividend' | 'split', price?: string) => void;
    onViewTransactions: (ticker: string) => void;
    onToast?: (msg: string) => void;
  }

  let {
    asset,
    portfolioId,
    baseCurrency,
    position,
    quote,
    watched,
    offline,
    theme,
    refreshTick,
    initialViewMode,
    initialResearchSubTab,
    navTick = 0,
    onNavConsumed,
    onQuoteLoaded,
    onToggleWatch,
    onOpenTrade,
    onViewTransactions,
    onToast,
  }: Props = $props();

  const RANGES: { id: ChartRange; label: string }[] = [
    { id: '1d', label: '1D' },
    { id: '1w', label: '1W' },
    { id: '1m', label: '1M' },
    { id: '3m', label: '3M' },
    { id: '6m', label: '6M' },
    { id: '1y', label: '1Y' },
    { id: 'all', label: 'ALL' },
  ];

  let viewMode = $state<'chart' | 'research'>('chart');
  let researchSubTab = $state<ResearchSubTab>('thesis');

  $effect(() => {
    const _tick = navTick;
    if (_tick > 0 && (initialViewMode || initialResearchSubTab)) {
      viewMode = initialViewMode ?? (initialResearchSubTab ? 'research' : 'chart');
      if (initialResearchSubTab) {
        researchSubTab = initialResearchSubTab;
      }
      onNavConsumed?.();
    }
  });
  const VALID_CHART_RANGES: ChartRange[] = ['1d', '1w', '1m', '3m', '6m', '1y', 'all'];
  const VALID_DOCK_TABS = ['notes', 'filings', 'catalysts', 'pipeline'] as const;

  function readStoredRange(): ChartRange {
    if (typeof localStorage === 'undefined') return '1y';
    const raw = localStorage.getItem('tome:chartRange') as ChartRange | null;
    return raw && VALID_CHART_RANGES.includes(raw) ? raw : '1y';
  }

  function readStoredDockTab(): 'notes' | 'filings' | 'catalysts' | 'pipeline' {
    if (typeof localStorage === 'undefined') return 'notes';
    const raw = localStorage.getItem('tome:dockTab') as (typeof VALID_DOCK_TABS)[number] | null;
    return raw && VALID_DOCK_TABS.includes(raw) ? raw : 'notes';
  }

  let dockFilings = $state<SecFiling[]>([]);
  let dockFilingsLoading = $state(false);
  let dockFilingsError = $state<string | null>(null);
  let dockPrograms = $state<DrugProgram[]>([]);
  let dockPipelineVal = $state<PipelineValuationSummary | null>(null);
  let dockTrialsCount = $state(0);
  let dockPipelineLoading = $state(false);
  let dockPipelineError = $state<string | null>(null);
  let assetCatalysts = $state<AssetCatalystRow[]>([]);
  let catalystsLoading = $state(false);
  let catalystsError = $state<string | null>(null);
  let catalystsRev = $state(0);
  let filingsRetryTick = $state(0);
  let pipelineRetryTick = $state(0);
  let catalystsRetryTick = $state(0);
  let chartRetryTick = $state(0);
  let range = $state<ChartRange>(readStoredRange());
  let chartMode = $state<'candles' | 'line'>(
    typeof localStorage !== 'undefined' && localStorage.getItem('tome:chartMode') === 'line'
      ? 'line'
      : 'candles',
  );
  let showEma = $state(true);
  let showSma = $state(true);
  let showVol = $state(true);
  let showAvgCost = $state(true);
  let showMeanTarget = $state(false);
  let showMarkers = $state(true);
  let showCatalysts = $state(true);
  let dockTab = $state<'notes' | 'filings' | 'catalysts' | 'pipeline'>(readStoredDockTab());

  function selectRange(r: ChartRange) {
    range = r;
    if (typeof localStorage !== 'undefined') localStorage.setItem('tome:chartRange', r);
  }

  function toggleChartMode() {
    chartMode = chartMode === 'candles' ? 'line' : 'candles';
    if (typeof localStorage !== 'undefined') localStorage.setItem('tome:chartMode', chartMode);
  }

  function selectDockTab(t: 'notes' | 'filings' | 'catalysts' | 'pipeline') {
    dockTab = t;
    if (typeof localStorage !== 'undefined') localStorage.setItem('tome:dockTab', t);
  }

  let candles = $state<Candle[]>([]);
  let loadingChart = $state(false);
  let chartError = $state<string | null>(null);
  let fundamentals = $state<AssetFundamentals | null>(null);
  let loadingFundamentals = $state(false);
  let assetTxs = $state<TransactionEntry[]>([]);
  let hoverBar = $state<{
    ts: number;
    o: number;
    h: number;
    l: number;
    c: number;
    v: number;
    ema?: number;
    sma?: number;
  } | null>(null);

  let candlesKey = '';
  let savedRangeKey = '';
  let savedLogicalRange: { from: number; to: number } | null = null;

  function chartPricePrecision(sample: number): number {
    if (asset.currency === 'JPY') return 0;
    return Math.abs(sample) > 0 && Math.abs(sample) < 1 ? 4 : 2;
  }

  function fmtBarPrice(v: number): string {
    if (!Number.isFinite(v)) return '—';
    return v.toFixed(chartPricePrecision(v));
  }

  function fmtBarTime(ts: number, isIntraday: boolean): string {
    const d = new Date(ts * 1000);
    if (Number.isNaN(d.getTime())) return '';
    const y = d.getUTCFullYear();
    const m = String(d.getUTCMonth() + 1).padStart(2, '0');
    const day = String(d.getUTCDate()).padStart(2, '0');
    if (!isIntraday) return `${y}-${m}-${day}`;
    const hh = String(d.getUTCHours()).padStart(2, '0');
    const mm = String(d.getUTCMinutes()).padStart(2, '0');
    return `${m}-${day} ${hh}:${mm}`;
  }

  const DEFAULT_INSPECTOR_W = 272;
  const DEFAULT_DOCK_H = 235;
  let inspectorWidth = $state(
    readStoredSize('tome:inspectorWidth', DEFAULT_INSPECTOR_W, 210, 540),
  );
  let dockHeight = $state(readStoredSize('tome:dockHeight', DEFAULT_DOCK_H, 140, 460));
  let draggingInspector = $state(false);
  let draggingDock = $state(false);

  let noteText = $state('');
  let chartContainer = $state<HTMLDivElement | null>(null);

  const sym = $derived(assetSymbol(asset));
  const avgCostPrice = $derived.by(() => {
    if (!position) return null;
    const qty = num(position.valuation.position.quantity);
    if (qty <= 0) return null;
    return num(position.valuation.position.cost_basis) / qty;
  });

  const posUnrealPct = $derived.by(() => {
    if (!position) return null;
    const basis = num(position.valuation.position.cost_basis);
    if (basis <= 0) return null;
    return (num(position.valuation.unrealized_pnl) / basis) * 100;
  });

  const nextUpcomingCatalyst = $derived.by(() => {
    const upcoming = assetCatalysts.filter((c) => c.outcome === 'upcoming');
    return upcoming.length > 0 ? upcoming[0] : null;
  });

  // Load saved ticker notes from localStorage (with fallback to legacy key)
  $effect(() => {
    const key = `tome:notes:${asset.id}`;
    noteText = localStorage.getItem(key) ?? localStorage.getItem(`sextant:notes:${asset.id}`) ?? '';
  });

  function saveNotes(val: string) {
    noteText = val;
    localStorage.setItem(`tome:notes:${asset.id}`, val);
  }

  // Lazily load cached SEC filings when the bottom dock's SEC Filings tab is visible
  $effect(() => {
    const aid = asset.id;
    const mode = viewMode;
    const tab = dockTab;
    const _tick = refreshTick + filingsRetryTick;
    if (tab !== 'filings' || mode !== 'chart') return;
    let cancelled = false;
    dockFilingsLoading = true;
    dockFilingsError = null;
    researchApi
      .getFilings(aid, { limit: 12 })
      .then((res) => {
        if (!cancelled) {
          dockFilings = res.filings;
        }
      })
      .catch((err) => {
        if (!cancelled) {
          dockFilingsError = err instanceof Error ? err.message : 'Failed to load SEC filings';
        }
      })
      .finally(() => {
        if (!cancelled) dockFilingsLoading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  // Lazily load cached drug pipeline & trial count when the bottom dock's Pipeline tab is visible
  $effect(() => {
    const aid = asset.id;
    const mode = viewMode;
    const tab = dockTab;
    const _tick = refreshTick + pipelineRetryTick;
    if (tab !== 'pipeline' || mode !== 'chart') return;
    let cancelled = false;
    dockPipelineLoading = true;
    dockPipelineError = null;
    Promise.all([researchApi.listPrograms(aid), researchApi.listTrials(aid)])
      .then(([progRes, trials]) => {
        if (!cancelled) {
          dockPrograms = progRes.programs;
          dockPipelineVal = progRes.valuation;
          dockTrialsCount = trials.length;
        }
      })
      .catch((err) => {
        if (!cancelled) {
          dockPipelineError = err instanceof Error ? err.message : 'Failed to load pipeline data';
        }
      })
      .finally(() => {
        if (!cancelled) dockPipelineLoading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  // Fetch cached catalysts for Next Catalyst strip, historical chart markers, and bottom dock
  $effect(() => {
    const aid = asset.id;
    const _tick = refreshTick + catalystsRetryTick;
    const _rev = catalystsRev;
    let cancelled = false;
    catalystsLoading = true;
    catalystsError = null;
    researchApi
      .listAssetCatalysts(aid)
      .then((rows) => {
        if (!cancelled) assetCatalysts = rows;
      })
      .catch((err) => {
        if (!cancelled) {
          catalystsError = err instanceof Error ? err.message : 'Failed to load catalysts';
        }
      })
      .finally(() => {
        if (!cancelled) catalystsLoading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  // Fetch asset transactions for the active portfolio
  $effect(() => {
    const pid = portfolioId;
    const aid = asset.id;
    const _tick = refreshTick;
    if (!pid) {
      assetTxs = [];
      return;
    }
    let cancelled = false;
    api
      .listTransactions(pid, aid)
      .then((rows) => {
        if (!cancelled) assetTxs = [...rows].reverse();
      })
      .catch(() => {
        if (!cancelled) assetTxs = [];
      });
    return () => {
      cancelled = true;
    };
  });

  // Fetch quote summary (cached first, then live)
  $effect(() => {
    const aid = asset.id;
    const isOffline = offline;
    const _tick = refreshTick;
    let cancelled = false;

    async function loadQuote() {
      try {
        const res = await api.getAssetQuote(aid, { offline: isOffline, ttlSecs: 45 });
        if (!cancelled) onQuoteLoaded(aid, res.quote);
      } catch {
        // Keep any existing quote on transient errors
      }
    }
    loadQuote();
    return () => {
      cancelled = true;
    };
  });

  // Fetch valuation fundamentals (cached first from SQLite, then live refresh in background)
  $effect(() => {
    const aid = asset.id;
    const isOffline = offline;
    let cancelled = false;

    async function loadFundamentals() {
      let hadCache = false;
      try {
        const cached = await api.getAssetFundamentals(aid, { offline: true });
        if (!cancelled) {
          fundamentals = cached.fundamentals;
          hadCache = true;
        }
      } catch {
        // Cache miss on first open
      }

      if (isOffline) return;
      if (!hadCache) loadingFundamentals = true;
      try {
        const live = await api.getAssetFundamentals(aid, { offline: false, ttlSecs: 21_600 });
        if (!cancelled) {
          fundamentals = live.fundamentals;
        }
      } catch {
        // Degrade gracefully when fundamentals are unavailable (e.g. some ETFs/indices)
      } finally {
        if (!cancelled) loadingFundamentals = false;
      }
    }

    loadFundamentals();
    return () => {
      cancelled = true;
    };
  });

  // Fetch OHLCV history (cached first for instant paint, then live refresh)
  $effect(() => {
    const aid = asset.id;
    const r = range;
    const isOffline = offline;
    const _retry = chartRetryTick;
    let cancelled = false;

    async function loadHistory() {
      const targetKey = `${aid}:${r}`;
      chartError = null;
      loadingChart = false;
      if (candlesKey !== targetKey) {
        candles = [];
        hoverBar = null;
        candlesKey = targetKey;
      }
      let hadCache = false;
      try {
        const cached = await api.getAssetHistory(aid, r, true);
        if (!cancelled && cached.candles.length > 0) {
          candlesKey = targetKey;
          candles = cached.candles;
          hadCache = true;
        }
      } catch {
        // No cached history yet
      }

      if (isOffline) {
        if (!hadCache && !cancelled) {
          candlesKey = targetKey;
          candles = [];
          chartError = 'No cached chart data for this timeframe (offline mode).';
        }
        return;
      }

      if (!hadCache) loadingChart = true;
      try {
        const live = await api.getAssetHistory(aid, r, false);
        if (!cancelled) {
          candlesKey = targetKey;
          candles = live.candles;
          if (live.candles.length === 0) {
            chartError = 'No historical data returned for this symbol.';
          }
        }
      } catch (err) {
        if (!cancelled && !hadCache) {
          candlesKey = targetKey;
          candles = [];
          chartError = err instanceof Error ? err.message : 'Failed to load chart history';
        }
      } finally {
        if (!cancelled) loadingChart = false;
      }
    }

    loadHistory();
    return () => {
      cancelled = true;
    };
  });

  // Mount & reactively update TradingView lightweight-charts
  $effect(() => {
    const container = chartContainer;
    if (!container) return;

    const data = candles;
    const mode = chartMode;
    const t = theme;
    const emaOn = showEma;
    const smaOn = showSma;
    const volOn = showVol;
    const avgOn = showAvgCost;
    const targetOn = showMeanTarget;
    const markersOn = showMarkers;
    const catalystsOn = showCatalysts;
    const avg = avgCostPrice;
    const meanTarget =
      targetOn && fundamentals?.target_mean ? num(fundamentals.target_mean) : null;
    const txs = assetTxs;
    const cats = assetCatalysts;
    const intraday = range === '1d' || range === '1w';

    const pal = getChartPalette(t);

    const chart: IChartApi = createChart(container, {
      width: container.clientWidth || 640,
      height: container.clientHeight || 320,
      layout: {
        background: { type: ColorType.Solid, color: 'transparent' },
        textColor: pal.text,
        fontFamily: CHART_FONT_FAMILY,
        fontSize: 12,
        attributionLogo: false,
      },
      grid: {
        vertLines: { color: pal.grid },
        horzLines: { color: pal.grid },
      },
      crosshair: {
        mode: CrosshairMode.Normal,
        vertLine: { color: pal.text, style: LineStyle.Dashed, width: 1, labelBackgroundColor: pal.border },
        horzLine: { color: pal.text, style: LineStyle.Dashed, width: 1, labelBackgroundColor: pal.border },
      },
      rightPriceScale: {
        borderColor: pal.border,
      },
      timeScale: {
        borderColor: pal.border,
        timeVisible: intraday,
        secondsVisible: false,
      },
    });

    // Deduplicate & sort strictly ascending timestamps (lightweight-charts requirement)
    const sorted = [...data].sort((a, b) => a.timestamp - b.timestamp);
    const deduped: Candle[] = [];
    for (const c of sorted) {
      if (deduped.length === 0 || deduped[deduped.length - 1].timestamp !== c.timestamp) {
        deduped.push(c);
      } else {
        deduped[deduped.length - 1] = c;
      }
    }

    let mainSeries: ISeriesApi<'Candlestick'> | ISeriesApi<'Line'>;
    let markersPlugin: ISeriesMarkersPluginApi<Time> | null = null;
    let avgPriceLine: IPriceLine | null = null;
    let targetPriceLine: IPriceLine | null = null;

    const sampleClose = deduped.length > 0 ? Number(deduped[deduped.length - 1].close) : 10;
    const pricePrecision = chartPricePrecision(Number.isFinite(sampleClose) ? sampleClose : 10);
    const priceFormat = {
      type: 'price' as const,
      precision: pricePrecision,
      minMove: Math.pow(10, -pricePrecision),
    };

    if (mode === 'candles') {
      mainSeries = chart.addSeries(CandlestickSeries, {
        upColor: pal.up,
        downColor: pal.down,
        borderVisible: false,
        wickUpColor: pal.up,
        wickDownColor: pal.down,
        priceFormat,
      });
      mainSeries.setData(
        deduped.map((c) => ({
          time: c.timestamp as UTCTimestamp,
          open: Number(c.open),
          high: Number(c.high),
          low: Number(c.low),
          close: Number(c.close),
        })),
      );
    } else {
      mainSeries = chart.addSeries(LineSeries, {
        color: pal.line,
        lineWidth: 2,
        priceFormat,
      });
      mainSeries.setData(
        deduped.map((c) => ({
          time: c.timestamp as UTCTimestamp,
          value: Number(c.close),
        })),
      );
    }

    if (avgOn && avg !== null && deduped.length > 0) {
      avgPriceLine = mainSeries.createPriceLine({
        price: avg,
        color: pal.accent,
        lineWidth: 1,
        lineStyle: LineStyle.Dashed,
        axisLabelVisible: true,
        title: 'AVG COST',
      });
    }

    if (targetOn && meanTarget !== null && meanTarget > 0 && deduped.length > 0) {
      targetPriceLine = mainSeries.createPriceLine({
        price: meanTarget,
        color: pal.up,
        lineWidth: 1,
        lineStyle: LineStyle.Dashed,
        axisLabelVisible: true,
        title: 'MEAN PT',
      });
    }

    const emaPoints = emaOn ? computeEma(deduped, 20) : [];
    const smaPoints = smaOn ? computeSma(deduped, 50) : [];
    const emaMap = new Map(emaPoints.map((p) => [p.time, p.value]));
    const smaMap = new Map(smaPoints.map((p) => [p.time, p.value]));

    if (emaOn && emaPoints.length > 0) {
      const emaSeries = chart.addSeries(LineSeries, {
        color: pal.ema,
        lineWidth: 1,
        priceLineVisible: false,
        lastValueVisible: false,
        crosshairMarkerVisible: false,
      });
      emaSeries.setData(
        emaPoints.map((p) => ({ time: p.time as UTCTimestamp, value: p.value })),
      );
    }

    if (smaOn && smaPoints.length > 0) {
      const smaSeries = chart.addSeries(LineSeries, {
        color: pal.sma,
        lineWidth: 1,
        priceLineVisible: false,
        lastValueVisible: false,
        crosshairMarkerVisible: false,
      });
      smaSeries.setData(
        smaPoints.map((p) => ({ time: p.time as UTCTimestamp, value: p.value })),
      );
    }

    // Reserve the bottom band for volume so bars never sit on top of candles.
    chart.priceScale('right').applyOptions({
      scaleMargins: { top: 0.08, bottom: volOn ? 0.24 : 0.08 },
    });

    if (volOn && deduped.length > 0) {
      const volSeries = chart.addSeries(HistogramSeries, {
        priceFormat: { type: 'volume' },
        priceScaleId: '',
        lastValueVisible: false,
        priceLineVisible: false,
      });
      volSeries.priceScale().applyOptions({
        scaleMargins: { top: 0.82, bottom: 0 },
      });
      volSeries.setData(
        deduped.map((c) => ({
          time: c.timestamp as UTCTimestamp,
          value: c.volume,
          color: Number(c.close) >= Number(c.open) ? pal.volUp : pal.volDown,
        })),
      );
    }

    // Execution + historical catalyst markers (combined and sorted ascending by timestamp)
    if (deduped.length > 0 && (markersOn || catalystsOn)) {
      const markers: SeriesMarker<Time>[] = [];
      const firstTs = deduped[0].timestamp;
      const lastTs = deduped[deduped.length - 1].timestamp;

      const snapToCandle = (isoDate: string): Candle | null => {
        const targetTs = Math.floor(Date.parse(`${isoDate}T16:00:00Z`) / 1000);
        if (targetTs < firstTs - 86400 * 3 || targetTs > lastTs + 86400 * 3) return null;
        let best = deduped[0];
        let bestDiff = Math.abs(best.timestamp - targetTs);
        for (const c of deduped) {
          const diff = Math.abs(c.timestamp - targetTs);
          if (diff < bestDiff) {
            best = c;
            bestDiff = diff;
          }
        }
        return best;
      };

      if (markersOn && txs.length > 0) {
        for (const tx of [...txs].reverse()) {
          const isBuy = tx.transaction_type.kind === 'buy';
          const isSell = tx.transaction_type.kind === 'sell';
          if (!isBuy && !isSell) continue;
          const best = snapToCandle(tx.date);
          if (!best) continue;
          markers.push({
            time: best.timestamp as UTCTimestamp,
            position: isBuy ? 'belowBar' : 'aboveBar',
            color: isBuy ? pal.up : pal.down,
            shape: isBuy ? 'arrowUp' : 'arrowDown',
            text: isBuy ? 'B' : 'S',
          });
        }
      }

      if (catalystsOn && cats.length > 0) {
        const maxSnapSec = intraday ? 43200 : 86400 * 3;
        for (const cat of cats) {
          if (cat.outcome === 'cancelled') continue;
          if (cat.date_precision !== 'exact') continue;
          if (cat.outcome === 'upcoming' && cat.days_until > 0) continue;
          const targetTs = Math.floor(Date.parse(`${cat.target_date}T16:00:00Z`) / 1000);
          if (targetTs < firstTs - maxSnapSec || targetTs > lastTs + (intraday ? maxSnapSec : 86400)) {
            continue;
          }
          const best = snapToCandle(cat.target_date);
          if (!best || Math.abs(best.timestamp - targetTs) > maxSnapSec) continue;
          const color =
            cat.outcome === 'hit'
              ? pal.up
              : cat.outcome === 'miss'
                ? pal.down
                : cat.impact === 'binary'
                  ? pal.warn
                  : pal.ema;
          const tag =
            cat.catalyst_type === 'pdufa'
              ? 'PDUFA'
              : cat.catalyst_type.includes('readout')
                ? 'DATA'
                : 'CAT';
          markers.push({
            time: best.timestamp as UTCTimestamp,
            position: 'aboveBar',
            color,
            shape: 'circle',
            text: cat.outcome === 'upcoming' ? tag : `${tag}:${cat.outcome.toUpperCase()}`,
          });
        }
      }

      markers.sort((a, b) => Number(a.time) - Number(b.time));
      if (markers.length > 0) {
        markersPlugin = createSeriesMarkers(mainSeries, markers);
      }
    }

    const barByTs = new Map(deduped.map((c) => [c.timestamp, c]));
    const lastCandle = deduped[deduped.length - 1];
    if (lastCandle) {
      hoverBar = {
        ts: lastCandle.timestamp,
        o: Number(lastCandle.open),
        h: Number(lastCandle.high),
        l: Number(lastCandle.low),
        c: Number(lastCandle.close),
        v: lastCandle.volume,
        ema: emaMap.get(lastCandle.timestamp),
        sma: smaMap.get(lastCandle.timestamp),
      };
    } else {
      hoverBar = null;
    }

    chart.subscribeCrosshairMove((param) => {
      const ts = typeof param.time === 'number' ? param.time : null;
      const bar = ts !== null ? barByTs.get(ts) : lastCandle;
      if (bar) {
        hoverBar = {
          ts: bar.timestamp,
          o: Number(bar.open),
          h: Number(bar.high),
          l: Number(bar.low),
          c: Number(bar.close),
          v: bar.volume,
          ema: emaMap.get(bar.timestamp),
          sma: smaMap.get(bar.timestamp),
        };
      }
    });

    const curKey = `${asset.id}:${range}:${deduped.length}:${deduped[0]?.timestamp ?? 0}:${deduped[deduped.length - 1]?.timestamp ?? 0}`;
    if (savedRangeKey === curKey && savedLogicalRange && deduped.length > 0) {
      chart.timeScale().setVisibleLogicalRange(savedLogicalRange);
    } else {
      savedRangeKey = curKey;
      savedLogicalRange = null;
      chart.timeScale().fitContent();
    }

    const ro = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect && rect.width > 0 && rect.height > 0) {
        chart.applyOptions({ width: Math.floor(rect.width), height: Math.floor(rect.height) });
      }
    });
    ro.observe(container);

    return () => {
      const lr = chart.timeScale().getVisibleLogicalRange();
      if (lr && deduped.length > 0) {
        savedRangeKey = curKey;
        savedLogicalRange = { from: lr.from, to: lr.to };
      }
      ro.disconnect();
      if (avgPriceLine) mainSeries.removePriceLine(avgPriceLine);
      if (targetPriceLine) mainSeries.removePriceLine(targetPriceLine);
      if (markersPlugin) markersPlugin.setMarkers([]);
      chart.remove();
    };
  });

  function fmtRatio(val: string | null | undefined, suffix = ''): string {
    if (val === null || val === undefined || val === '') return '—';
    const n = num(val);
    if (!Number.isFinite(n)) return '—';
    return `${n.toFixed(2)}${suffix}`;
  }

  function fmtMarketCap(val: number | null | undefined): string {
    if (val === null || val === undefined || !Number.isFinite(val) || val <= 0) return '—';
    return `${currencySymbol(asset.currency)}${fmtCompact(val)}`;
  }

  const range52wPos = $derived.by(() => {
    const low = quote?.fifty_two_week_low != null ? num(quote.fifty_two_week_low) : null;
    const high = quote?.fifty_two_week_high != null ? num(quote.fifty_two_week_high) : null;
    const cur =
      quote?.price != null
        ? num(quote.price)
        : position?.valuation.market_price != null
          ? num(position.valuation.market_price)
          : null;
    if (low === null || high === null || cur === null || high <= low) return null;
    return Math.min(100, Math.max(0, ((cur - low) / (high - low)) * 100));
  });

  const sectorLine = $derived.by(() => {
    const sec = fundamentals?.sector ?? asset.sector;
    const ind = fundamentals?.industry ?? asset.industry;
    if (sec && ind) return `${sec} · ${ind}`;
    return sec || ind || null;
  });

  const consensusInfo = $derived.by(() => {
    const f = fundamentals;
    if (!f) return null;
    const rawLow = f.target_low ? num(f.target_low) : null;
    const rawMean = f.target_mean ? num(f.target_mean) : null;
    const rawHigh = f.target_high ? num(f.target_high) : null;
    const low = rawLow !== null && rawLow > 0 ? rawLow : null;
    const mean = rawMean !== null && rawMean > 0 ? rawMean : null;
    const high = rawHigh !== null && rawHigh > 0 ? rawHigh : null;
    const hasAny =
      low !== null || mean !== null || high !== null || Boolean(f.recommendation_key) || Boolean(f.analyst_count);
    if (!hasAny) return null;

    const cur =
      quote?.price != null
        ? num(quote.price)
        : position?.valuation.market_price != null
          ? num(position.valuation.market_price)
          : null;

    const upsidePct = mean !== null && cur !== null && cur > 0 ? ((mean - cur) / cur) * 100 : null;
    let pricePos: number | null = null;
    let meanPos: number | null = null;
    if (low !== null && high !== null && high > low) {
      if (cur !== null) pricePos = Math.min(100, Math.max(0, ((cur - low) / (high - low)) * 100));
      if (mean !== null) meanPos = Math.min(100, Math.max(0, ((mean - low) / (high - low)) * 100));
    }

    const key = f.recommendation_key ?? '';
    const badgeLabel =
      key === 'strong_buy'
        ? 'Strong Buy'
        : key === 'buy'
          ? 'Buy'
          : key === 'hold'
            ? 'Hold'
            : key === 'underperform'
              ? 'Underperform'
              : key === 'sell'
                ? 'Sell'
                : key
                  ? key.replaceAll('_', ' ')
                  : null;
    const badgeClass =
      key === 'strong_buy' || key === 'buy'
        ? 'bullish'
        : key === 'sell' || key === 'underperform'
          ? 'bearish'
          : key === 'hold'
            ? 'neutral'
            : '';

    return { low, mean, high, upsidePct, pricePos, meanPos, badgeLabel, badgeClass, count: f.analyst_count };
  });
</script>

<div class="view-scroll">
  <!-- TICKER HEADER & TWO-TIER WORKBENCH CONTROLS -->
  <div class="ta-header">
    <div class="ta-header-primary">
      <div class="ta-id">
        <span class="ta-sym mono">{sym}</span>
        <span class="ta-name">{asset.name}</span>
        <span class="ccy-tag mono">{asset.exchange}</span>
        <span class="ccy-tag mono">{asset.currency}</span>
        <span class="ta-price-cluster">
          <span class="ta-price mono">
            {quote
              ? fmtMoney(quote.price, asset.currency)
              : position
                ? fmtMoney(position.valuation.market_price, asset.currency)
                : '—'}
          </span>
          {#if quote?.day_change != null && quote?.day_change_pct != null}
            <span class="ta-chg mono {signClass(quote.day_change)}">
              {fmtMoney(quote.day_change, asset.currency, { signed: true })}
              ({fmtPct(quote.day_change_pct)})
            </span>
          {/if}
        </span>
      </div>

      <div class="ta-actions">
        <div class="mode-seg" role="tablist" aria-label="Ticker workspace mode">
          <button
            type="button"
            role="tab"
            aria-selected={viewMode === 'chart'}
            class="mode-seg-btn"
            class:active={viewMode === 'chart'}
            onclick={() => (viewMode = 'chart')}
          >
            Chart
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={viewMode === 'research'}
            class="mode-seg-btn"
            class:active={viewMode === 'research'}
            onclick={() => (viewMode = 'research')}
          >
            Research
          </button>
        </div>

        <div class="export-group" title="Export complete research dossier">
          <a
            class="btn btn-xs btn-ghost"
            href={researchApi.dossierExportUrl(asset.id, 'md')}
            download
            style="text-decoration:none"
          >
            <Icon name="download" size={12} />
            <span>MD</span>
          </a>
          <a
            class="btn btn-xs btn-ghost"
            href={researchApi.dossierExportUrl(asset.id, 'json')}
            download
            style="text-decoration:none"
          >
            <Icon name="download" size={12} />
            <span>JSON</span>
          </a>
        </div>

        <span class="v-sep"></span>

        <button
          type="button"
          class="btn btn-sm btn-buy"
          onclick={() => onOpenTrade(sym, 'buy', quote?.price ?? position?.valuation.market_price)}
        >
          Buy
        </button>
        <button
          type="button"
          class="btn btn-sm btn-sell"
          onclick={() => onOpenTrade(sym, 'sell', quote?.price ?? position?.valuation.market_price)}
        >
          Sell
        </button>
        <button
          type="button"
          class="btn btn-sm"
          onclick={() => onOpenTrade(sym, 'dividend')}
        >
          Div
        </button>
        <button
          type="button"
          class="icon-btn sm"
          class:active={watched}
          onclick={() => onToggleWatch(asset)}
          title={watched ? 'Remove from watchlist' : 'Pin to watchlist'}
          aria-label={watched ? 'Remove from watchlist' : 'Pin to watchlist'}
          aria-pressed={watched}
        >
          <Icon name={watched ? 'star-filled' : 'star'} size={14} />
        </button>
      </div>
    </div>

    {#if viewMode === 'chart'}
      <div class="ta-toolbar">
        <div class="tf-group" role="group" aria-label="Chart range">
          {#each RANGES as r (r.id)}
            <button
              type="button"
              class="tf-btn mono"
              class:active={range === r.id}
              onclick={() => selectRange(r.id)}
            >
              {r.label}
            </button>
          {/each}
        </div>

        <span class="v-sep"></span>

        <div class="ta-overlays">
          <button
            type="button"
            class="ind-chip on"
            onclick={toggleChartMode}
          >
            {chartMode === 'candles' ? 'Candles' : 'Line'}
          </button>
          <button
            type="button"
            class="ind-chip ema"
            class:on={showEma}
            onclick={() => (showEma = !showEma)}
          >
            EMA 20
          </button>
          <button
            type="button"
            class="ind-chip sma"
            class:on={showSma}
            onclick={() => (showSma = !showSma)}
          >
            SMA 50
          </button>
          <button
            type="button"
            class="ind-chip"
            class:on={showVol}
            onclick={() => (showVol = !showVol)}
          >
            Volume
          </button>
          {#if avgCostPrice !== null}
            <button
              type="button"
              class="ind-chip"
              class:on={showAvgCost}
              onclick={() => (showAvgCost = !showAvgCost)}
            >
              Avg cost
            </button>
          {/if}
          {#if consensusInfo?.mean != null}
            <button
              type="button"
              class="ind-chip"
              class:on={showMeanTarget}
              onclick={() => (showMeanTarget = !showMeanTarget)}
              title="Show Wall Street mean price target line"
            >
              Mean PT
            </button>
          {/if}
          {#if assetTxs.length > 0}
            <button
              type="button"
              class="ind-chip"
              class:on={showMarkers}
              onclick={() => (showMarkers = !showMarkers)}
            >
              Trades
            </button>
          {/if}
          {#if assetCatalysts.length > 0}
            <button
              type="button"
              class="ind-chip"
              class:on={showCatalysts}
              onclick={() => (showCatalysts = !showCatalysts)}
              title="Show catalyst markers on chart"
            >
              Catalysts
            </button>
          {/if}
        </div>
      </div>
    {/if}
  </div>

  <!-- FULL-PANE RESEARCH MODE (kept separate; Chart body stays mounted below with `hidden`) -->
  {#if viewMode === 'research'}
    <TickerResearchView
      {asset}
      {quote}
      {fundamentals}
      initialSubTab={researchSubTab}
      onCatalystsChanged={() => (catalystsRev += 1)}
      {onToast}
    />
  {/if}

  <!-- WORKBENCH BODY: CHART + BOTTOM DOCK | RIGHT INSPECTOR (kept mounted to preserve zoom/pan) -->
  <div
    class="ta-body"
    style="--inspector-w:{inspectorWidth}px;{viewMode === 'research' ? 'display:none' : ''}"
  >
    <div class="ta-center">
      {#if nextUpcomingCatalyst}
        <button
          type="button"
          class="next-cat-strip"
          onclick={() => {
            researchSubTab = 'catalysts';
            viewMode = 'research';
          }}
          title="Open Catalysts in Research Mode"
        >
          <span class="micro-label" style="color:var(--accent)">Next Catalyst</span>
          <span class="mono" style="font-weight:600">{nextUpcomingCatalyst.date_label}</span>
          <span
            class="countdown-pill"
            class:soon={nextUpcomingCatalyst.days_until >= 0 && nextUpcomingCatalyst.days_until <= 30}
            class:overdue={nextUpcomingCatalyst.days_until < 0}
          >
            {#if nextUpcomingCatalyst.days_until === 0}
              Today
            {:else if nextUpcomingCatalyst.days_until > 0}
              in {nextUpcomingCatalyst.days_until}d
            {:else}
              {Math.abs(nextUpcomingCatalyst.days_until)}d overdue
            {/if}
          </span>
          <span class="impact-pill {nextUpcomingCatalyst.impact}">{nextUpcomingCatalyst.impact}</span>
          <span class="next-cat-title">{nextUpcomingCatalyst.title}</span>
          <span class="insp-link" style="margin-left:auto">Open ↗</span>
        </button>
      {/if}
      <div class="chart-stage">
        {#if hoverBar}
          {@const barUp = hoverBar.c >= hoverBar.o}
          {@const isIntraday = range === '1d' || range === '1w'}
          <div class="ohlc-bar mono">
            <strong>{sym}</strong>
            <span class="dim">{fmtBarTime(hoverBar.ts, isIntraday)}</span>
            <span>O <span class={barUp ? 'up' : 'down'}>{fmtBarPrice(hoverBar.o)}</span></span>
            <span>H <span class={barUp ? 'up' : 'down'}>{fmtBarPrice(hoverBar.h)}</span></span>
            <span>L <span class={barUp ? 'up' : 'down'}>{fmtBarPrice(hoverBar.l)}</span></span>
            <span>C <span class={barUp ? 'up' : 'down'}>{fmtBarPrice(hoverBar.c)}</span></span>
            <span>Vol {fmtCompact(hoverBar.v)}</span>
            {#if showEma && hoverBar.ema !== undefined}
              <span style="color:var(--ema)">EMA20 {fmtBarPrice(hoverBar.ema)}</span>
            {/if}
            {#if showSma && hoverBar.sma !== undefined}
              <span style="color:var(--sma)">SMA50 {fmtBarPrice(hoverBar.sma)}</span>
            {/if}
          </div>
        {/if}

        <div class="chart-mount" bind:this={chartContainer}></div>

        {#if loadingChart && candles.length === 0}
          <div class="chart-status mono">Loading {sym} {range.toUpperCase()} candles…</div>
        {:else if chartError && candles.length === 0}
          <div class="chart-status" style="pointer-events:auto;gap:10px">
            <span style="color:var(--down)">{chartError}</span>
            <button type="button" class="btn btn-xs" onclick={() => (chartRetryTick += 1)}>
              Retry
            </button>
          </div>
        {/if}
      </div>

      <div class="resize-y">
        <div
          class="resize-y-hit"
          class:dragging={draggingDock}
          role="separator"
          aria-orientation="horizontal"
          aria-label="Resize research dock"
          title="Drag to resize · Double-click to reset"
          onpointerdown={(e) =>
            startResizeDrag({
              event: e,
              axis: 'y',
              direction: -1,
              initial: dockHeight,
              min: 140,
              max: 460,
              storageKey: 'tome:dockHeight',
              onResize: (h) => (dockHeight = h),
              onDragging: (d) => (draggingDock = d),
            })}
          ondblclick={() => {
            dockHeight = DEFAULT_DOCK_H;
            saveStoredSize('tome:dockHeight', DEFAULT_DOCK_H);
          }}
        ></div>
      </div>

      <!-- BOTTOM RESEARCH DOCK -->
      <div class="dock" style="height:{dockHeight}px">
        <div class="dock-tabs">
          <button
            type="button"
            class="dock-tab"
            class:active={dockTab === 'notes'}
            onclick={() => selectDockTab('notes')}
          >
            Scratchpad (local)
          </button>
          <button
            type="button"
            class="dock-tab"
            class:active={dockTab === 'filings'}
            onclick={() => selectDockTab('filings')}
          >
            SEC Filings
          </button>
          <button
            type="button"
            class="dock-tab"
            class:active={dockTab === 'catalysts'}
            onclick={() => selectDockTab('catalysts')}
          >
            Catalysts
          </button>
          <button
            type="button"
            class="dock-tab"
            class:active={dockTab === 'pipeline'}
            onclick={() => selectDockTab('pipeline')}
          >
            Pipeline
          </button>
        </div>

        <div class="dock-body">
          {#if dockTab === 'notes'}
            <div class="notes-wrap">
              <div style="display:flex;justify-content:space-between;align-items:center;gap:8px">
                <span class="micro-label">
                  Browser scratchpad for {sym} (not exported — use Research mode for database notes)
                </span>
                <button
                  type="button"
                  class="insp-link mono"
                  onclick={() => {
                    researchSubTab = 'thesis';
                    viewMode = 'research';
                  }}
                >
                  Open Living Thesis &amp; Journal ↗
                </button>
              </div>
              <textarea
                class="notes-textarea"
                value={noteText}
                oninput={(e) => saveNotes((e.currentTarget as HTMLTextAreaElement).value)}
                placeholder="Quick local browser scratchpad — open Research → Thesis & Journal to save notes in SQLite & dossier exports…"
              ></textarea>
            </div>
          {:else if dockTab === 'filings'}
            <div class="notes-wrap">
              <div style="display:flex;justify-content:space-between;align-items:center;gap:8px">
                <span class="micro-label">Recent cached SEC filings ({sym})</span>
                <button
                  type="button"
                  class="insp-link mono"
                  onclick={() => {
                    researchSubTab = 'filings';
                    viewMode = 'research';
                  }}
                >
                  Open Filings &amp; Runway ↗
                </button>
              </div>
              {#if dockFilingsError}
                <div class="error-banner" style="display:flex;justify-content:space-between;align-items:center;gap:8px">
                  <span>{dockFilingsError}</span>
                  <button type="button" class="btn btn-xs" onclick={() => (filingsRetryTick += 1)}>Retry</button>
                </div>
              {:else if dockFilingsLoading}
                <div class="dim" style="font-size:12px;padding:8px 0">Loading cached filings…</div>
              {:else if dockFilings.length === 0}
                <div class="empty-state" style="padding:14px">
                  <div style="font-size:12.5px">
                    No SEC filings synced yet for {sym}. Open <strong>Filings &amp; Runway</strong>
                    to sync EDGAR filings &amp; XBRL cash runway.
                  </div>
                </div>
              {:else}
                <div style="overflow-y:auto;flex:1">
                  <table class="data-table">
                    <tbody>
                      {#each dockFilings as f (f.accession_number)}
                        <tr>
                          <td class="mono muted" style="white-space:nowrap;width:96px">
                            {f.filing_date}
                          </td>
                          <td style="width:82px">
                            <span class="filing-pill {f.category} mono">{f.form_type}</span>
                          </td>
                          <td style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:260px">
                            {f.description || f.primary_document || '—'}
                          </td>
                          <td class="num" style="width:68px">
                            <a
                              class="insp-link mono"
                              href={f.sec_url}
                              target="_blank"
                              rel="noopener noreferrer"
                            >
                              SEC ↗
                            </a>
                          </td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
            </div>
          {:else if dockTab === 'catalysts'}
            <div style="display:flex;flex-direction:column;height:100%;gap:6px">
              <div style="display:flex;justify-content:space-between;align-items:center">
                <span class="micro-label">Catalysts ({assetCatalysts.length})</span>
                <div style="display:flex;gap:12px">
                  <button
                    type="button"
                    class="insp-link"
                    onclick={() => {
                      researchSubTab = 'pipeline';
                      viewMode = 'research';
                    }}
                  >
                    Open Pipeline ↗
                  </button>
                  <button
                    type="button"
                    class="insp-link"
                    onclick={() => {
                      researchSubTab = 'catalysts';
                      viewMode = 'research';
                    }}
                  >
                    Open Catalysts ↗
                  </button>
                </div>
              </div>
              {#if catalystsError}
                <div class="error-banner" style="display:flex;justify-content:space-between;align-items:center;gap:8px">
                  <span>{catalystsError}</span>
                  <button type="button" class="btn btn-xs" onclick={() => (catalystsRetryTick += 1)}>Retry</button>
                </div>
              {:else if catalystsLoading}
                <div class="empty-state" style="padding:18px">Loading catalysts…</div>
              {:else if assetCatalysts.length === 0}
                <div class="empty-state" style="padding:18px">
                  <div style="color:var(--fg);font-weight:500">No catalysts tracked yet</div>
                  <div style="font-size:12.5px">
                    Open <strong>Research → Catalysts</strong> to add exact PDUFA dates or fuzzy
                    windows (Q3 2026 / 2H 2026).
                  </div>
                </div>
              {:else}
                <div style="overflow:auto;flex:1">
                  <table class="data-table">
                    <tbody>
                      {#each [...assetCatalysts]
                        .sort((a, b) => {
                          const aUp = a.outcome === 'upcoming' ? 0 : 1;
                          const bUp = b.outcome === 'upcoming' ? 0 : 1;
                          if (aUp !== bUp) return aUp - bUp;
                          return aUp === 0
                            ? a.target_date.localeCompare(b.target_date)
                            : b.target_date.localeCompare(a.target_date);
                        })
                        .slice(0, 10) as c (c.id)}
                        <tr>
                          <td class="mono" style="width:94px;white-space:nowrap">{c.date_label}</td>
                          <td style="width:74px">
                            <span class="impact-pill {c.impact}">{c.impact}</span>
                          </td>
                          <td style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:280px">
                            {c.title}
                          </td>
                          <td class="num mono" style="width:86px;white-space:nowrap">
                            {#if c.outcome !== 'upcoming'}
                              <span class="outcome-pill {c.outcome}">{c.outcome}</span>
                            {:else if c.days_until === 0}
                              Today
                            {:else if c.days_until > 0}
                              in {c.days_until}d
                            {:else}
                              {Math.abs(c.days_until)}d late
                            {/if}
                          </td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
              {/if}
            </div>
          {:else}
            <div style="display:flex;flex-direction:column;height:100%;gap:6px">
              <div style="display:flex;justify-content:space-between;align-items:center">
                <span class="micro-label">
                  Drug Pipeline ({dockPrograms.length}
                  {#if dockTrialsCount > 0}
                    · {dockTrialsCount} tracked {dockTrialsCount === 1 ? 'trial' : 'trials'}
                  {/if})
                  {#if dockPipelineVal?.pipeline_to_ev_ratio}
                    {@const ratio = Number(dockPipelineVal.pipeline_to_ev_ratio)}
                    <span
                      class="mono"
                      class:up={Number.isFinite(ratio) && ratio >= 1.2}
                      class:down={Number.isFinite(ratio) && ratio < 0.7}
                      style="margin-left:8px"
                    >
                      rNPV/EV {dockPipelineVal.pipeline_to_ev_ratio}×
                    </span>
                  {/if}
                </span>
                <button
                  type="button"
                  class="insp-link"
                  onclick={() => {
                    researchSubTab = 'pipeline';
                    viewMode = 'research';
                  }}
                >
                  Open Pipeline &amp; Trials ↗
                </button>
              </div>
              {#if dockPipelineError}
                <div class="error-banner" style="display:flex;justify-content:space-between;align-items:center;gap:8px">
                  <span>{dockPipelineError}</span>
                  <button type="button" class="btn btn-xs" onclick={() => (pipelineRetryTick += 1)}>Retry</button>
                </div>
              {:else if dockPipelineLoading}
                <div class="empty-state" style="padding:18px">Loading pipeline…</div>
              {:else if dockPrograms.length === 0}
                <div class="empty-state" style="padding:18px">
                  <div style="color:var(--fg);font-weight:500">No drug programs tracked yet</div>
                  <div style="font-size:12.5px">
                    Open <strong>Research → Pipeline &amp; Trials</strong> to add drug candidates,
                    track ClinicalTrials.gov NCTs, and model rNPV-lite valuation.
                  </div>
                </div>
              {:else}
                <div style="overflow:auto;flex:1">
                  <table class="data-table">
                    <tbody>
                      {#each dockPrograms.slice(0, 10) as p (p.id)}
                        <tr>
                          <td style="white-space:nowrap;width:140px">
                            <strong>{p.name}</strong>
                            {#if p.is_lead}
                              <span class="scope-pill held" style="margin-left:5px">LEAD</span>
                            {/if}
                          </td>
                          <td style="width:94px;white-space:nowrap">
                            <span class="stage-pill {p.stage}">{p.stage.replace('_', '/')}</span>
                          </td>
                          <td style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:260px">
                            {p.indication || p.mechanism_of_action || '—'}
                          </td>
                          <td class="num mono dim" style="width:120px;white-space:nowrap">
                            {#if p.peak_sales_usd && p.probability_of_success}
                              ${fmtCompact(num(p.peak_sales_usd))} · {p.probability_of_success}% PoS
                            {:else if p.partner_name}
                              {p.partner_name}
                            {:else}
                              —
                            {/if}
                          </td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                  {#if dockPrograms.length > 10}
                    <div class="dim" style="font-size:11.5px;padding:6px 8px">
                      Showing 10 of {dockPrograms.length} programs — open Pipeline &amp; Trials to view all.
                    </div>
                  {/if}
                </div>
              {/if}
            </div>
          {/if}
        </div>
      </div>
    </div>

    <div class="resize-x">
      <div
        class="resize-x-hit"
        class:dragging={draggingInspector}
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize key metrics pane"
        title="Drag to resize · Double-click to reset"
        onpointerdown={(e) =>
          startResizeDrag({
            event: e,
            axis: 'x',
            direction: -1,
            initial: inspectorWidth,
            min: 210,
            max: 540,
            storageKey: 'tome:inspectorWidth',
            onResize: (w) => (inspectorWidth = w),
            onDragging: (d) => (draggingInspector = d),
          })}
        ondblclick={() => {
          inspectorWidth = DEFAULT_INSPECTOR_W;
          saveStoredSize('tome:inspectorWidth', DEFAULT_INSPECTOR_W);
        }}
      ></div>
    </div>

    <!-- RIGHT INSPECTOR RAIL: KEY METRICS (PRIMARY TOP) + YOUR POSITION (BOTTOM RIGHT) -->
    <aside class="inspector">
      <div class="insp-section insp-metrics">
        <div class="insp-head">
          <span class="micro-label">Key Metrics</span>
          {#if loadingFundamentals && !fundamentals}
            <span class="dim mono" style="font-size:11.5px">Loading…</span>
          {/if}
        </div>

        {#if sectorLine}
          <div class="insp-sub">{sectorLine}</div>
        {/if}

        <div class="metric-grid">
          <div class="m-cell">
            <span class="m-k">Market Cap</span>
            <span class="m-v mono">{fmtMarketCap(fundamentals?.market_cap)}</span>
          </div>
          <div class="m-cell">
            <span class="m-k">P/E (TTM)</span>
            <span class="m-v mono">{fmtRatio(fundamentals?.trailing_pe)}</span>
          </div>
          <div class="m-cell">
            <span class="m-k">Forward P/E</span>
            <span class="m-v mono">{fmtRatio(fundamentals?.forward_pe)}</span>
          </div>
          <div class="m-cell">
            <span class="m-k">EPS (TTM)</span>
            <span class="m-v mono">
              {fundamentals?.trailing_eps != null
                ? fmtMoney(fundamentals.trailing_eps, asset.currency)
                : '—'}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-k">Div Yield</span>
            <span class="m-v mono">{fmtRatio(fundamentals?.dividend_yield_pct, '%')}</span>
          </div>
          <div class="m-cell">
            <span class="m-k">Beta</span>
            <span class="m-v mono">{fmtRatio(fundamentals?.beta)}</span>
          </div>
          <div class="m-cell">
            <span class="m-k">P/B</span>
            <span class="m-v mono">{fmtRatio(fundamentals?.price_to_book)}</span>
          </div>
          <div class="m-cell">
            <span class="m-k">P/S (TTM)</span>
            <span class="m-v mono">{fmtRatio(fundamentals?.price_to_sales)}</span>
          </div>
          {#if fundamentals?.profit_margin_pct != null || fundamentals?.revenue_growth_pct != null}
            <div class="m-cell">
              <span class="m-k">Profit Margin</span>
              <span class="m-v mono">{fmtRatio(fundamentals?.profit_margin_pct, '%')}</span>
            </div>
            <div class="m-cell">
              <span class="m-k">Rev Growth</span>
              <span class="m-v mono {signClass(fundamentals?.revenue_growth_pct)}">
                {fundamentals?.revenue_growth_pct != null
                  ? fmtPct(fundamentals.revenue_growth_pct)
                  : '—'}
              </span>
            </div>
          {/if}
        </div>

        <div class="insp-divider"></div>

        <div class="metric-grid">
          <div class="m-cell">
            <span class="m-k">Prev Close</span>
            <span class="m-v mono">
              {quote?.previous_close ? fmtMoney(quote.previous_close, asset.currency) : '—'}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-k">Volume</span>
            <span class="m-v mono">{fmtCompact(quote?.volume)}</span>
          </div>
          <div class="m-cell">
            <span class="m-k">Day Range</span>
            <span class="m-v mono" style="font-size:12.5px">
              {#if quote?.day_low && quote?.day_high}
                {fmtMoney(quote.day_low, asset.currency)} – {fmtMoney(quote.day_high, asset.currency)}
              {:else}
                —
              {/if}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-k">Avg Volume</span>
            <span class="m-v mono">{fmtCompact(fundamentals?.average_volume)}</span>
          </div>

          {#if quote?.fifty_two_week_low && quote?.fifty_two_week_high}
            <div class="m-cell" style="grid-column:1 / -1">
              <span class="m-k">52W Range</span>
              <div class="range-bar">
                <span class="mono">{fmtMoney(quote.fifty_two_week_low, asset.currency)}</span>
                <div class="range-track">
                  {#if range52wPos !== null}
                    <span class="range-dot" style="left:{range52wPos}%"></span>
                  {/if}
                </div>
                <span class="mono">{fmtMoney(quote.fifty_two_week_high, asset.currency)}</span>
              </div>
            </div>
          {/if}
        </div>

        {#if consensusInfo}
          <div class="insp-divider"></div>
          <div class="consensus-box">
            <div class="consensus-head">
              <span class="micro-label">Analyst Consensus</span>
              {#if consensusInfo.badgeLabel}
                <span class="consensus-pill {consensusInfo.badgeClass}">
                  {consensusInfo.badgeLabel}
                </span>
              {/if}
            </div>
            <div style="display:flex;justify-content:space-between;align-items:baseline;font-size:12.5px">
              <span class="mono" style="font-weight:600">
                {consensusInfo.mean !== null
                  ? fmtMoney(consensusInfo.mean, asset.currency)
                  : '—'}
                {#if consensusInfo.upsidePct !== null}
                  <span class={signClass(consensusInfo.upsidePct)} style="margin-left:4px;font-weight:500">
                    ({fmtPct(consensusInfo.upsidePct)})
                  </span>
                {/if}
              </span>
              {#if consensusInfo.count}
                <span class="dim mono" style="font-size:11px">
                  {consensusInfo.count} analyst{consensusInfo.count === 1 ? '' : 's'}
                </span>
              {/if}
            </div>
            {#if consensusInfo.low !== null && consensusInfo.high !== null}
              <div class="target-bar-wrap">
                <div class="target-bar-track">
                  {#if consensusInfo.meanPos !== null}
                    <span
                      class="target-bar-mean"
                      style="left:{consensusInfo.meanPos}%"
                      title="Mean target"
                    ></span>
                  {/if}
                  {#if consensusInfo.pricePos !== null}
                    <span
                      class="target-bar-price"
                      style="left:{consensusInfo.pricePos}%"
                      title="Current price"
                    ></span>
                  {/if}
                </div>
                <div class="target-bar-labels mono">
                  <span>{fmtMoney(consensusInfo.low, asset.currency)}</span>
                  <span>{fmtMoney(consensusInfo.high, asset.currency)}</span>
                </div>
              </div>
            {/if}
          </div>
        {/if}
      </div>

      <div class="insp-section insp-position">
        <div class="insp-head">
          <span class="micro-label">Your Position</span>
          {#if assetTxs.length > 0}
            <button
              type="button"
              class="insp-link mono"
              onclick={() => onViewTransactions(asset.ticker)}
              title="Open transaction ledger filtered to {asset.ticker}"
            >
              {assetTxs.length} trade{assetTxs.length === 1 ? '' : 's'} ↗
            </button>
          {/if}
        </div>

        {#if position}
          <div class="kv-list">
            <div class="kv-row">
              <span class="k">Shares</span>
              <span class="v mono">{fmtQty(position.valuation.position.quantity)}</span>
            </div>
            <div class="kv-row">
              <span class="k">Avg Cost</span>
              <span class="v mono">{fmtMoney(avgCostPrice, asset.currency)}</span>
            </div>
            <div class="kv-row">
              <span class="k">Market Value</span>
              <span class="v mono">
                {fmtMoney(position.valuation.market_value, asset.currency)}
                {#if asset.currency !== baseCurrency}
                  <div class="dual-sub">
                    {fmtMoney(position.valuation.base_market_value, baseCurrency)}
                  </div>
                {/if}
              </span>
            </div>
            <div class="kv-row">
              <span class="k">Unrealized P&amp;L</span>
              <span class="v mono {signClass(position.valuation.unrealized_pnl)}">
                {fmtMoney(position.valuation.unrealized_pnl, asset.currency, { signed: true })}
                {#if posUnrealPct !== null}
                  <div class="dual-sub {signClass(posUnrealPct)}">{fmtPct(posUnrealPct)}</div>
                {/if}
              </span>
            </div>
            <div class="kv-row">
              <span class="k">Realized P&amp;L</span>
              <span class="v mono {signClass(position.valuation.position.realized_pnl)}">
                {fmtMoney(position.valuation.position.realized_pnl, asset.currency, { signed: true })}
              </span>
            </div>
            <div class="kv-row">
              <span class="k">Weight</span>
              <span class="v mono">{num(position.allocation_pct).toFixed(1)}%</span>
            </div>
          </div>
        {:else}
          <div class="rail-empty" style="padding:10px 0 4px">
            Not held in the active portfolio.
          </div>
          <button
            type="button"
            class="btn btn-buy"
            style="width:100%;margin-top:6px"
            onclick={() => onOpenTrade(sym, 'buy', quote?.price)}
          >
            + Open Position ({sym})
          </button>
        {/if}
      </div>
    </aside>
  </div>
</div>
