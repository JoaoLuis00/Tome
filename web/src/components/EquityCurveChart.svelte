<script lang="ts">
  import {
    AreaSeries,
    ColorType,
    CrosshairMode,
    LineSeries,
    LineStyle,
    createChart,
    type IChartApi,
    type IPriceLine,
    type ISeriesApi,
    type Time,
  } from 'lightweight-charts';
  import { fmtMoney, fmtPct, num, signClass } from '../lib/format';
  import type {
    Currency,
    PerformancePoint,
    PerformanceRange,
    PerformanceResponse,
  } from '../lib/types';

  interface Props {
    performance: PerformanceResponse | null;
    range: PerformanceRange;
    loading: boolean;
    error: string | null;
    theme: 'dark' | 'light';
    baseCurrency: Currency;
    onSelectRange: (r: PerformanceRange) => void;
    onRetry: () => void;
  }

  let {
    performance,
    range,
    loading,
    error,
    theme,
    baseCurrency,
    onSelectRange,
    onRetry,
  }: Props = $props();

  const RANGES: { id: PerformanceRange; label: string }[] = [
    { id: '1m', label: '1M' },
    { id: '3m', label: '3M' },
    { id: '6m', label: '6M' },
    { id: 'ytd', label: 'YTD' },
    { id: '1y', label: '1Y' },
    { id: 'all', label: 'ALL' },
  ];

  let mode = $state<'value' | 'twr'>('value');
  let chartContainer = $state<HTMLDivElement | null>(null);
  let hoverPoint = $state<PerformancePoint | null>(null);

  const series = $derived(performance?.series ?? []);

  function palette(t: 'dark' | 'light') {
    if (t === 'light') {
      return {
        bg: '#f3eee4',
        text: '#766f65',
        grid: '#e8e1d4',
        border: '#d8cfc0',
        up: '#1a7f6d',
        upTop: 'rgba(26, 127, 109, 0.24)',
        upBot: 'rgba(26, 127, 109, 0.01)',
        down: '#c0403c',
        downTop: 'rgba(192, 64, 60, 0.22)',
        downBot: 'rgba(192, 64, 60, 0.01)',
        basis: '#3262a8',
        zero: '#9c9488',
      };
    }
    return {
      bg: '#16181c',
      text: '#848c99',
      grid: '#22262e',
      border: '#2e333d',
      up: '#2fb39a',
      upTop: 'rgba(47, 179, 154, 0.26)',
      upBot: 'rgba(47, 179, 154, 0.01)',
      down: '#e86360',
      downTop: 'rgba(232, 99, 96, 0.24)',
      downBot: 'rgba(232, 99, 96, 0.01)',
      basis: '#6e9ce6',
      zero: '#606875',
    };
  }

  $effect(() => {
    const container = chartContainer;
    if (!container) return;

    const points = series;
    const activeMode = mode;
    const t = theme;
    const pal = palette(t);

    if (points.length === 0) {
      hoverPoint = null;
      return;
    }

    const last = points[points.length - 1];
    const first = points[0];
    const isPositive =
      activeMode === 'twr'
        ? num(last.twr_pct) >= 0
        : num(last.market_value) >= num(first.market_value);

    const lineColor = isPositive ? pal.up : pal.down;
    const topColor = isPositive ? pal.upTop : pal.downTop;
    const bottomColor = isPositive ? pal.upBot : pal.downBot;

    const chart: IChartApi = createChart(container, {
      width: container.clientWidth || 640,
      height: container.clientHeight || 240,
      layout: {
        background: { type: ColorType.Solid, color: pal.bg },
        textColor: pal.text,
        fontFamily:
          "'JetBrains Mono', 'IBM Plex Mono', ui-monospace, SFMono-Regular, Menlo, monospace",
        fontSize: 12,
        attributionLogo: false,
      },
      grid: {
        vertLines: { color: pal.grid },
        horzLines: { color: pal.grid },
      },
      crosshair: {
        mode: CrosshairMode.Normal,
        vertLine: {
          color: pal.text,
          style: LineStyle.Dashed,
          width: 1,
          labelBackgroundColor: pal.border,
        },
        horzLine: {
          color: pal.text,
          style: LineStyle.Dashed,
          width: 1,
          labelBackgroundColor: pal.border,
        },
      },
      rightPriceScale: {
        borderColor: pal.border,
      },
      timeScale: {
        borderColor: pal.border,
        timeVisible: false,
        secondsVisible: false,
      },
    });

    let zeroLine: IPriceLine | null = null;
    let mainSeries: ISeriesApi<'Area'>;

    if (activeMode === 'value') {
      mainSeries = chart.addSeries(AreaSeries, {
        lineColor,
        topColor,
        bottomColor,
        lineWidth: 2,
        title: 'Value',
        priceFormat: {
          type: 'price',
          precision: baseCurrency === 'JPY' ? 0 : 2,
          minMove: baseCurrency === 'JPY' ? 1 : 0.01,
        },
      });
      mainSeries.setData(
        points.map((p) => ({
          time: p.date as Time,
          value: num(p.market_value),
        })),
      );

      const basisSeries = chart.addSeries(LineSeries, {
        color: pal.basis,
        lineWidth: 1,
        lineStyle: LineStyle.Dashed,
        priceLineVisible: false,
        lastValueVisible: false,
        crosshairMarkerVisible: false,
        title: 'Cost Basis',
      });
      basisSeries.setData(
        points.map((p) => ({
          time: p.date as Time,
          value: num(p.cost_basis),
        })),
      );
    } else {
      mainSeries = chart.addSeries(AreaSeries, {
        lineColor,
        topColor,
        bottomColor,
        lineWidth: 2,
        title: 'TWR',
        priceFormat: {
          type: 'custom',
          formatter: (v: number) => `${v >= 0 ? '+' : ''}${v.toFixed(1)}%`,
        },
      });
      mainSeries.setData(
        points.map((p) => ({
          time: p.date as Time,
          value: num(p.twr_pct),
        })),
      );
      zeroLine = mainSeries.createPriceLine({
        price: 0,
        color: pal.zero,
        lineWidth: 1,
        lineStyle: LineStyle.Dashed,
        axisLabelVisible: true,
        title: '0%',
      });
    }

    const byDate = new Map(points.map((p) => [p.date, p]));
    hoverPoint = last;

    chart.subscribeCrosshairMove((param) => {
      const key = typeof param.time === 'string' ? param.time : null;
      const pt = key ? byDate.get(key) : last;
      if (pt) {
        hoverPoint = pt;
      }
    });

    chart.timeScale().fitContent();

    const ro = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect && rect.width > 0 && rect.height > 0) {
        chart.applyOptions({
          width: Math.floor(rect.width),
          height: Math.floor(rect.height),
        });
      }
    });
    ro.observe(container);

    return () => {
      ro.disconnect();
      if (zeroLine) mainSeries.removePriceLine(zeroLine);
      chart.remove();
    };
  });
</script>

<div class="pane equity-pane">
  <div class="pane-header">
    <div class="eq-head-left">
      <span class="micro-label">Equity Curve ({baseCurrency})</span>
      <div class="eq-mode-group">
        <button
          class="ind-chip"
          class:on={mode === 'value'}
          onclick={() => (mode = 'value')}
          title="Portfolio market value vs. cost basis"
        >
          Value
        </button>
        <button
          class="ind-chip"
          class:on={mode === 'twr'}
          onclick={() => (mode = 'twr')}
          title="Cumulative Time-Weighted Return (%)"
        >
          TWR %
        </button>
      </div>

      {#if performance}
        <div class="eq-telemetry">
          <span
            class="eq-metric"
            title="Time-Weighted Return: measures strategy performance independent of deposit/withdrawal timing"
          >
            <span class="dim">TWR</span>
            <span class="mono {signClass(performance.twr_pct)}">
              {performance.twr_pct != null ? fmtPct(performance.twr_pct) : '—'}
            </span>
          </span>
          <span
            class="eq-metric"
            title="Annualized Money-Weighted Return (XIRR): accounts for size and timing of every cashflow"
          >
            <span class="dim">XIRR</span>
            <span class="mono {signClass(performance.xirr_pct)}">
              {performance.xirr_pct != null ? fmtPct(performance.xirr_pct) : '—'}
            </span>
          </span>
          <span
            class="eq-metric"
            title="Maximum peak-to-trough decline in TWR over the selected period"
          >
            <span class="dim">MAX DD</span>
            <span class="mono {signClass(performance.max_drawdown_pct)}">
              {performance.max_drawdown_pct != null ? fmtPct(performance.max_drawdown_pct, false) : '—'}
            </span>
          </span>
        </div>
      {/if}
    </div>

    <div class="tf-group">
      {#each RANGES as r (r.id)}
        <button
          class="tf-btn mono"
          class:active={range === r.id}
          onclick={() => onSelectRange(r.id)}
        >
          {r.label}
        </button>
      {/each}
    </div>
  </div>

  <div class="eq-stage">
    {#if hoverPoint && series.length > 0}
      <div class="ohlc-bar mono">
        <span>{hoverPoint.date}</span>
        <span>Val <strong>{fmtMoney(hoverPoint.market_value, baseCurrency)}</strong></span>
        <span>
          Basis
          <strong style="color:var(--ema)">{fmtMoney(hoverPoint.cost_basis, baseCurrency)}</strong>
        </span>
        <span>
          Ret
          <strong class={signClass(hoverPoint.total_return)}>
            {fmtMoney(hoverPoint.total_return, baseCurrency, { signed: true })}
          </strong>
        </span>
        <span>
          TWR
          <strong class={signClass(hoverPoint.twr_pct)}>
            {fmtPct(hoverPoint.twr_pct)}
          </strong>
        </span>
      </div>
    {/if}

    <div class="chart-mount" bind:this={chartContainer}></div>

    {#if error && series.length === 0}
      <div class="chart-status" style="pointer-events:auto;gap:10px">
        <span style="color:var(--down)">{error}</span>
        <button class="btn" onclick={onRetry}>Retry</button>
      </div>
    {:else if loading && series.length === 0}
      <div class="chart-status">Computing historical performance…</div>
    {:else if series.length === 0}
      <div class="chart-status">Record your first trade to plot the portfolio equity curve.</div>
    {/if}
  </div>
</div>
