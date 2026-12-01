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
  import {
    assetSymbol,
    fmtCompact,
    fmtMoney,
    fmtPct,
    fmtQty,
    num,
    signClass,
  } from '../lib/format';
  import { computeEma, computeSma } from '../lib/indicators';
  import type {
    Asset,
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
    onQuoteLoaded: (assetId: string, quote: QuoteSummary) => void;
    onToggleWatch: (asset: Asset) => void;
    onOpenTrade: (symbol: string, kind: 'buy' | 'sell' | 'dividend' | 'split', price?: string) => void;
    onDeleteTx: (txId: string) => Promise<void>;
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
    onQuoteLoaded,
    onToggleWatch,
    onOpenTrade,
    onDeleteTx,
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

  let range = $state<ChartRange>('1y');
  let chartMode = $state<'candles' | 'line'>('candles');
  let showEma = $state(true);
  let showSma = $state(true);
  let showVol = $state(true);
  let showAvgCost = $state(true);
  let showMarkers = $state(true);
  let dockTab = $state<'tx' | 'notes' | 'filings' | 'catalysts'>('tx');

  let candles = $state<Candle[]>([]);
  let loadingChart = $state(false);
  let chartError = $state<string | null>(null);
  let assetTxs = $state<TransactionEntry[]>([]);
  let hoverBar = $state<{
    o: number;
    h: number;
    l: number;
    c: number;
    v: number;
    ema?: number;
    sma?: number;
  } | null>(null);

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

  // Load saved ticker notes from localStorage
  $effect(() => {
    const key = `sextant:notes:${asset.id}`;
    noteText = localStorage.getItem(key) ?? '';
  });

  function saveNotes(val: string) {
    noteText = val;
    localStorage.setItem(`sextant:notes:${asset.id}`, val);
  }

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

  // Fetch OHLCV history (cached first for instant paint, then live refresh)
  $effect(() => {
    const aid = asset.id;
    const r = range;
    const isOffline = offline;
    let cancelled = false;

    async function loadHistory() {
      chartError = null;
      let hadCache = false;
      try {
        const cached = await api.getAssetHistory(aid, r, true);
        if (!cancelled && cached.candles.length > 0) {
          candles = cached.candles;
          hadCache = true;
        }
      } catch {
        // No cached history yet
      }

      if (isOffline) {
        if (!hadCache && !cancelled) {
          candles = [];
          chartError = 'No cached chart data for this timeframe (offline mode).';
        }
        return;
      }

      if (!hadCache) loadingChart = true;
      try {
        const live = await api.getAssetHistory(aid, r, false);
        if (!cancelled) {
          candles = live.candles;
          if (live.candles.length === 0) {
            chartError = 'No historical data returned for this symbol.';
          }
        }
      } catch (err) {
        if (!cancelled && !hadCache) {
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

  function themePalette(t: 'dark' | 'light') {
    if (t === 'light') {
      return {
        bg: '#fafafa',
        text: '#71717a',
        grid: '#efefef',
        border: '#e4e4e7',
        up: '#138477',
        down: '#c93b38',
        line: '#111113',
        ema: '#9a6b22',
        sma: '#4b6a91',
        accent: '#9a6b22',
        volUp: 'rgba(19, 132, 119, 0.22)',
        volDown: 'rgba(201, 59, 56, 0.22)',
      };
    }
    return {
      bg: '#09090b',
      text: '#71717a',
      grid: '#18181d',
      border: '#222227',
      up: '#26a69a',
      down: '#ef5350',
      line: '#ededef',
      ema: '#d4a55a',
      sma: '#6e88a8',
      accent: '#d4a55a',
      volUp: 'rgba(38, 166, 154, 0.22)',
      volDown: 'rgba(239, 83, 80, 0.22)',
    };
  }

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
    const markersOn = showMarkers;
    const avg = avgCostPrice;
    const txs = assetTxs;
    const intraday = range === '1d' || range === '1w';

    const pal = themePalette(t);

    const chart: IChartApi = createChart(container, {
      width: container.clientWidth || 640,
      height: container.clientHeight || 320,
      layout: {
        background: { type: ColorType.Solid, color: pal.bg },
        textColor: pal.text,
        fontFamily:
          "'JetBrains Mono', 'IBM Plex Mono', ui-monospace, SFMono-Regular, Menlo, monospace",
        fontSize: 11,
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

    if (mode === 'candles') {
      mainSeries = chart.addSeries(CandlestickSeries, {
        upColor: pal.up,
        downColor: pal.down,
        borderVisible: false,
        wickUpColor: pal.up,
        wickDownColor: pal.down,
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

    // Execution markers (match Buy/Sell tx dates to nearest candle <= +3 days)
    if (markersOn && deduped.length > 0 && txs.length > 0) {
      const markers: SeriesMarker<Time>[] = [];
      for (const tx of [...txs].reverse()) {
        const isBuy = 'Buy' in tx.transaction_type;
        const isSell = 'Sell' in tx.transaction_type;
        if (!isBuy && !isSell) continue;

        const targetTs = Math.floor(Date.parse(`${tx.date}T16:00:00Z`) / 1000);
        if (targetTs < deduped[0].timestamp - 86400 * 3) continue;
        if (targetTs > deduped[deduped.length - 1].timestamp + 86400 * 3) continue;

        let best = deduped[0];
        let bestDiff = Math.abs(best.timestamp - targetTs);
        for (const c of deduped) {
          const diff = Math.abs(c.timestamp - targetTs);
          if (diff < bestDiff) {
            best = c;
            bestDiff = diff;
          }
        }
        markers.push({
          time: best.timestamp as UTCTimestamp,
          position: isBuy ? 'belowBar' : 'aboveBar',
          color: isBuy ? pal.up : pal.down,
          shape: isBuy ? 'arrowUp' : 'arrowDown',
          text: isBuy ? 'B' : 'S',
        });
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

    chart.timeScale().fitContent();

    const ro = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect && rect.width > 0 && rect.height > 0) {
        chart.applyOptions({ width: Math.floor(rect.width), height: Math.floor(rect.height) });
      }
    });
    ro.observe(container);

    return () => {
      ro.disconnect();
      if (avgPriceLine) mainSeries.removePriceLine(avgPriceLine);
      if (markersPlugin) markersPlugin.setMarkers([]);
      chart.remove();
    };
  });

  function txKind(tx: TransactionEntry): { label: string; cls: string; qty: string; price: string; fee: string; total: string } {
    const t = tx.transaction_type;
    if ('Buy' in t) {
      const total = num(t.Buy.quantity) * num(t.Buy.price) + num(t.Buy.fee);
      return {
        label: 'BUY',
        cls: 'type-buy',
        qty: fmtQty(t.Buy.quantity),
        price: fmtMoney(t.Buy.price, tx.asset_currency),
        fee: fmtMoney(t.Buy.fee, tx.asset_currency),
        total: fmtMoney(total, tx.asset_currency),
      };
    }
    if ('Sell' in t) {
      const total = num(t.Sell.quantity) * num(t.Sell.price) - num(t.Sell.fee);
      return {
        label: 'SELL',
        cls: 'type-sell',
        qty: fmtQty(t.Sell.quantity),
        price: fmtMoney(t.Sell.price, tx.asset_currency),
        fee: fmtMoney(t.Sell.fee, tx.asset_currency),
        total: fmtMoney(total, tx.asset_currency),
      };
    }
    if ('Dividend' in t) {
      const net = num(t.Dividend.amount) - num(t.Dividend.tax);
      return {
        label: 'DIV',
        cls: 'type-dividend',
        qty: '—',
        price: fmtMoney(t.Dividend.amount, tx.asset_currency),
        fee: fmtMoney(t.Dividend.tax, tx.asset_currency),
        total: fmtMoney(net, tx.asset_currency, { signed: true }),
      };
    }
    return {
      label: 'SPLIT',
      cls: 'type-split',
      qty: `${t.Split.ratio}:1`,
      price: '—',
      fee: '—',
      total: '—',
    };
  }
</script>

<div class="view-scroll">
  <!-- TICKER HEADER & TA CONTROLS -->
  <div class="ta-header">
    <div class="ta-id">
      <span class="ta-sym mono">{sym}</span>
      <span class="muted">{asset.name}</span>
      <span class="ccy-tag mono">{asset.exchange}</span>
      <span class="ccy-tag mono">{asset.currency}</span>
      <span class="ta-price mono">
        {quote ? fmtMoney(quote.price, asset.currency) : position ? fmtMoney(position.valuation.market_price, asset.currency) : '—'}
      </span>
      {#if quote?.day_change != null && quote?.day_change_pct != null}
        <span class="ta-chg mono {signClass(quote.day_change)}">
          {fmtMoney(quote.day_change, asset.currency, { signed: true })}
          ({fmtPct(quote.day_change_pct)})
        </span>
      {/if}
    </div>

    <div class="ta-controls">
      <div class="tf-group">
        {#each RANGES as r (r.id)}
          <button
            class="tf-btn mono"
            class:active={range === r.id}
            onclick={() => (range = r.id)}
          >
            {r.label}
          </button>
        {/each}
      </div>

      <span class="v-sep"></span>

      <button
        class="ind-chip on"
        onclick={() => (chartMode = chartMode === 'candles' ? 'line' : 'candles')}
      >
        {chartMode === 'candles' ? 'Candles' : 'Line'}
      </button>
      <button class="ind-chip ema" class:on={showEma} onclick={() => (showEma = !showEma)}>
        EMA 20
      </button>
      <button class="ind-chip sma" class:on={showSma} onclick={() => (showSma = !showSma)}>
        SMA 50
      </button>
      <button class="ind-chip" class:on={showVol} onclick={() => (showVol = !showVol)}>
        Vol
      </button>
      {#if avgCostPrice !== null}
        <button class="ind-chip" class:on={showAvgCost} onclick={() => (showAvgCost = !showAvgCost)}>
          Avg Cost
        </button>
      {/if}
      {#if assetTxs.length > 0}
        <button class="ind-chip" class:on={showMarkers} onclick={() => (showMarkers = !showMarkers)}>
          Trades
        </button>
      {/if}

      <span class="v-sep"></span>

      <button
        class="btn btn-buy"
        onclick={() => onOpenTrade(sym, 'buy', quote?.price ?? position?.valuation.market_price)}
      >
        + Buy
      </button>
      <button
        class="btn btn-sell"
        onclick={() => onOpenTrade(sym, 'sell', quote?.price ?? position?.valuation.market_price)}
      >
        Sell
      </button>
      <button class="btn" onclick={() => onOpenTrade(sym, 'dividend')}>Div</button>
      <button
        class="icon-btn"
        class:active={watched}
        onclick={() => onToggleWatch(asset)}
        title={watched ? 'Remove from Watchlist' : 'Pin to Watchlist'}
      >
        {watched ? '★' : '☆'}
      </button>
    </div>
  </div>

  <!-- WORKBENCH BODY: CHART + BOTTOM DOCK | RIGHT INSPECTOR -->
  <div class="ta-body">
    <div class="ta-center">
      <div class="chart-stage">
        {#if hoverBar}
          {@const barUp = hoverBar.c >= hoverBar.o}
          <div class="ohlc-bar mono">
            <strong>{sym} · {range.toUpperCase()}</strong>
            <span>O <span class={barUp ? 'up' : 'down'}>{hoverBar.o.toFixed(2)}</span></span>
            <span>H <span class={barUp ? 'up' : 'down'}>{hoverBar.h.toFixed(2)}</span></span>
            <span>L <span class={barUp ? 'up' : 'down'}>{hoverBar.l.toFixed(2)}</span></span>
            <span>C <span class={barUp ? 'up' : 'down'}>{hoverBar.c.toFixed(2)}</span></span>
            <span>Vol {fmtCompact(hoverBar.v)}</span>
            {#if showEma && hoverBar.ema !== undefined}
              <span style="color:var(--ema)">EMA20 {hoverBar.ema.toFixed(2)}</span>
            {/if}
            {#if showSma && hoverBar.sma !== undefined}
              <span style="color:var(--sma)">SMA50 {hoverBar.sma.toFixed(2)}</span>
            {/if}
          </div>
        {/if}

        <div class="chart-mount" bind:this={chartContainer}></div>

        {#if loadingChart && candles.length === 0}
          <div class="chart-status mono">Loading {sym} {range.toUpperCase()} candles…</div>
        {:else if chartError && candles.length === 0}
          <div class="chart-status">{chartError}</div>
        {/if}
      </div>

      <!-- BOTTOM TABBED DOCK -->
      <div class="dock">
        <div class="dock-tabs">
          <button
            class="dock-tab"
            class:active={dockTab === 'tx'}
            onclick={() => (dockTab = 'tx')}
          >
            Transactions ({assetTxs.length})
          </button>
          <button
            class="dock-tab"
            class:active={dockTab === 'notes'}
            onclick={() => (dockTab = 'notes')}
          >
            Research &amp; Notes
          </button>
          <button
            class="dock-tab"
            class:active={dockTab === 'filings'}
            onclick={() => (dockTab = 'filings')}
          >
            SEC Filings
          </button>
          <button
            class="dock-tab"
            class:active={dockTab === 'catalysts'}
            onclick={() => (dockTab = 'catalysts')}
          >
            Catalysts
          </button>
        </div>

        <div class="dock-body">
          {#if dockTab === 'tx'}
            {#if assetTxs.length === 0}
              <div class="empty-state" style="padding:20px">
                <span>No transactions recorded for {sym} in this portfolio.</span>
                <button
                  class="btn btn-buy"
                  onclick={() => onOpenTrade(sym, 'buy', quote?.price)}
                >
                  + Log Buy for {sym}
                </button>
              </div>
            {:else}
              <table>
                <thead>
                  <tr>
                    <th>Date</th>
                    <th>Type</th>
                    <th class="right">Qty</th>
                    <th class="right">Price / Gross</th>
                    <th class="right">Fee / Tax</th>
                    <th class="right">Total</th>
                    <th>Notes</th>
                    <th class="right"></th>
                  </tr>
                </thead>
                <tbody>
                  {#each assetTxs as tx (tx.id)}
                    {@const row = txKind(tx)}
                    <tr>
                      <td class="mono muted">{tx.date}</td>
                      <td><span class="type-badge mono {row.cls}">{row.label}</span></td>
                      <td class="right mono">{row.qty}</td>
                      <td class="right mono">{row.price}</td>
                      <td class="right mono muted">{row.fee}</td>
                      <td class="right mono">{row.total}</td>
                      <td class="muted" style="max-width:180px;overflow:hidden;text-overflow:ellipsis">
                        {tx.notes ?? '—'}
                      </td>
                      <td class="right">
                        <button
                          class="icon-btn sm"
                          title="Delete transaction"
                          onclick={() => onDeleteTx(tx.id)}
                        >
                          ✕
                        </button>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {/if}
          {:else if dockTab === 'notes'}
            <div class="notes-wrap">
              <div style="display:flex;justify-content:space-between;align-items:center">
                <span class="micro-label">Thesis &amp; TA Notes for {sym}</span>
                <span class="dim" style="font-size:10.5px">Auto-saved locally</span>
              </div>
              <textarea
                class="notes-textarea"
                value={noteText}
                oninput={(e) => saveNotes((e.currentTarget as HTMLTextAreaElement).value)}
                placeholder="Write entry thesis, key support/resistance levels, valuation targets, or risk notes for {sym}…"
              ></textarea>
            </div>
          {:else if dockTab === 'filings'}
            <div class="empty-state" style="padding:24px">
              <div style="color:var(--fg);font-weight:500">SEC EDGAR Integration (Phase 6)</div>
              <div style="font-size:12px">
                Automated 10-K, 10-Q, and 8-K ingestion is scheduled for Phase 6.
              </div>
              <a
                class="btn"
                href="https://www.sec.gov/edgar/search/#/q={encodeURIComponent(asset.ticker)}"
                target="_blank"
                rel="noopener noreferrer"
                style="text-decoration:none"
              >
                Search {asset.ticker} on SEC EDGAR ↗
              </a>
            </div>
          {:else}
            <div class="empty-state" style="padding:24px">
              <div style="color:var(--fg);font-weight:500">Catalysts &amp; Clinical Pipeline (Phase 6)</div>
              <div style="font-size:12px">
                Earnings dates, PDUFA readouts, and custom catalyst reminders will live here in Phase 6.
              </div>
            </div>
          {/if}
        </div>
      </div>
    </div>

    <!-- RIGHT INSPECTOR RAIL -->
    <aside class="inspector">
      <div class="insp-section">
        <span class="micro-label">Your Position</span>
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
              <span class="k">Net Dividends</span>
              <span class="v mono">{fmtMoney(position.net_dividends, asset.currency)}</span>
            </div>
            <div class="kv-row">
              <span class="k">Portfolio Weight</span>
              <span class="v mono">{num(position.allocation_pct).toFixed(1)}%</span>
            </div>
          </div>
        {:else}
          <div class="rail-empty" style="padding:10px 0 4px">
            Not held in the active portfolio.
          </div>
          <button
            class="btn btn-buy"
            style="width:100%;margin-top:6px"
            onclick={() => onOpenTrade(sym, 'buy', quote?.price)}
          >
            + Open Position ({sym})
          </button>
        {/if}
      </div>

      <div class="insp-section">
        <span class="micro-label">Key Metrics</span>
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
            <span class="m-k">Day High</span>
            <span class="m-v mono">
              {quote?.day_high ? fmtMoney(quote.day_high, asset.currency) : '—'}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-k">Day Low</span>
            <span class="m-v mono">
              {quote?.day_low ? fmtMoney(quote.day_low, asset.currency) : '—'}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-k">52W High</span>
            <span class="m-v mono">
              {quote?.fifty_two_week_high
                ? fmtMoney(quote.fifty_two_week_high, asset.currency)
                : '—'}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-k">52W Low</span>
            <span class="m-v mono">
              {quote?.fifty_two_week_low
                ? fmtMoney(quote.fifty_two_week_low, asset.currency)
                : '—'}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-k">Type</span>
            <span class="m-v mono" style="text-transform:uppercase">{asset.asset_type}</span>
          </div>
          <div class="m-cell">
            <span class="m-k">Exchange</span>
            <span class="m-v mono">{asset.exchange}</span>
          </div>
          {#if asset.isin}
            <div class="m-cell" style="grid-column:1 / -1">
              <span class="m-k">ISIN</span>
              <span class="m-v mono">{asset.isin}</span>
            </div>
          {/if}
        </div>
      </div>
    </aside>
  </div>
</div>
