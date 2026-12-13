<script lang="ts">
  import { assetSymbol, fmtMoney, fmtMoneyCompact, num } from '../lib/format';
  import type { Asset, Currency, SnapshotPositionEntry } from '../lib/types';

  interface Props {
    positions: SnapshotPositionEntry[];
    baseCurrency: Currency;
    onOpenAsset: (asset: Asset) => void;
    onSwitchToMoa?: () => void;
  }

  let { positions, baseCurrency, onOpenAsset, onSwitchToMoa }: Props = $props();

  type GroupMode = 'asset' | 'currency' | 'type';

  interface Slice {
    key: string;
    label: string;
    sublabel?: string;
    value: number;
    pct: number;
    color: string;
    asset?: Asset;
  }

  const SEG_COLORS = [
    'var(--seg-1)',
    'var(--seg-2)',
    'var(--seg-3)',
    'var(--seg-4)',
    'var(--seg-5)',
    'var(--seg-6)',
    'var(--seg-7)',
    'var(--seg-8)',
  ];

  let groupMode = $state<GroupMode>('asset');
  let hoveredKey = $state<string | null>(null);

  const slices = $derived.by<Slice[]>(() => {
    if (positions.length === 0) return [];

    const total = positions.reduce((acc, p) => acc + num(p.valuation.base_market_value), 0);
    if (total <= 0) return [];

    if (groupMode === 'asset') {
      const sorted = [...positions].sort(
        (a, b) => num(b.valuation.base_market_value) - num(a.valuation.base_market_value),
      );
      return sorted.map((p, idx) => {
        const val = num(p.valuation.base_market_value);
        return {
          key: p.asset.id,
          label: assetSymbol(p.asset),
          sublabel: p.asset.currency !== baseCurrency ? p.asset.currency : undefined,
          value: val,
          pct: (val / total) * 100,
          color: SEG_COLORS[idx % SEG_COLORS.length],
          asset: p.asset,
        };
      });
    }

    const buckets = new Map<string, { label: string; value: number }>();
    for (const p of positions) {
      const val = num(p.valuation.base_market_value);
      const rawKey = groupMode === 'currency' ? p.asset.currency : p.asset.asset_type.toUpperCase();
      const prev = buckets.get(rawKey);
      if (prev) {
        prev.value += val;
      } else {
        buckets.set(rawKey, { label: rawKey, value: val });
      }
    }

    return [...buckets.entries()]
      .sort((a, b) => b[1].value - a[1].value)
      .map(([key, item], idx) => ({
        key,
        label: item.label,
        value: item.value,
        pct: (item.value / total) * 100,
        color: SEG_COLORS[idx % SEG_COLORS.length],
      }));
  });

  // Compute SVG donut ring segments (radius = 40, circumference = 2 * pi * 40)
  const R = 40;
  const CIRC = 2 * Math.PI * R;

  const arcSlices = $derived.by(() => {
    let offset = 0;
    return slices.map((s) => {
      const len = (s.pct / 100) * CIRC;
      const item = {
        ...s,
        dashArray: `${Math.max(0, len - (slices.length > 1 ? 1.5 : 0))} ${CIRC}`,
        dashOffset: -offset,
      };
      offset += len;
      return item;
    });
  });

  const hoveredSlice = $derived(
    hoveredKey ? slices.find((s) => s.key === hoveredKey) ?? null : null,
  );

  const totalValue = $derived(slices.reduce((acc, s) => acc + s.value, 0));

  const centerNoun = $derived.by(() => {
    const n = slices.length;
    if (groupMode === 'asset') return `${n} asset${n === 1 ? '' : 's'}`;
    if (groupMode === 'currency') return `${n} currenc${n === 1 ? 'y' : 'ies'}`;
    return `${n} type${n === 1 ? '' : 's'}`;
  });
</script>

<div class="pane alloc-pane">
  <div class="pane-header">
    {#if onSwitchToMoa}
      <div class="mode-seg compact" role="tablist" aria-label="Right pane view">
        <button type="button" role="tab" aria-selected="true" class="mode-seg-btn active">
          Allocation
        </button>
        <button
          type="button"
          role="tab"
          aria-selected="false"
          class="mode-seg-btn"
          onclick={onSwitchToMoa}
        >
          MoA risk
        </button>
      </div>
    {:else}
      <span class="pane-title">Allocation</span>
    {/if}
    <div class="mode-seg compact" role="group" aria-label="Allocation grouping">
      <button
        type="button"
        class="mode-seg-btn"
        class:active={groupMode === 'asset'}
        onclick={() => (groupMode = 'asset')}
      >
        Asset
      </button>
      <button
        type="button"
        class="mode-seg-btn"
        class:active={groupMode === 'currency'}
        onclick={() => (groupMode = 'currency')}
      >
        Ccy
      </button>
      <button
        type="button"
        class="mode-seg-btn"
        class:active={groupMode === 'type'}
        onclick={() => (groupMode = 'type')}
      >
        Type
      </button>
    </div>
  </div>

  {#if slices.length === 0}
    <div class="empty-state" style="padding:24px;flex:1">No open allocation</div>
  {:else}
    <div class="alloc-body alloc-donut-layout">
      <div class="donut-wrap">
        <svg class="donut-svg" viewBox="0 0 108 108" role="img" aria-label="Portfolio allocation">
          <circle class="donut-track" cx="54" cy="54" r={R} />
          {#each arcSlices as slice (slice.key)}
            {@const isHovered = hoveredKey === slice.key}
            {@const dimmed = hoveredKey !== null && !isHovered}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <circle
              class="donut-seg"
              class:clickable={Boolean(slice.asset)}
              class:hovered={isHovered}
              class:dimmed
              cx="54"
              cy="54"
              r={R}
              stroke={slice.color}
              stroke-dasharray={slice.dashArray}
              stroke-dashoffset={slice.dashOffset}
              transform="rotate(-90 54 54)"
              onmouseenter={() => (hoveredKey = slice.key)}
              onmouseleave={() => (hoveredKey = null)}
              onclick={() => slice.asset && onOpenAsset(slice.asset)}
            />
          {/each}
        </svg>

        <div class="donut-center">
          {#if hoveredSlice}
            <span class="donut-center-title mono">{hoveredSlice.label}</span>
            <span class="donut-center-pct display-num">{hoveredSlice.pct.toFixed(1)}%</span>
            <span class="donut-center-val mono">
              {fmtMoney(hoveredSlice.value, baseCurrency)}
            </span>
          {:else}
            <span class="donut-center-pct display-num">{fmtMoneyCompact(totalValue, baseCurrency)}</span>
            <span class="donut-center-title dim">{centerNoun}</span>
          {/if}
        </div>
      </div>

      <div class="alloc-list">
        {#each slices as slice (slice.key)}
          {@const isHovered = hoveredKey === slice.key}
          {#if slice.asset}
            {@const asset = slice.asset}
            <button
              type="button"
              class="alloc-row alloc-row-btn"
              class:hovered={isHovered}
              onmouseenter={() => (hoveredKey = slice.key)}
              onmouseleave={() => (hoveredKey = null)}
              onclick={() => onOpenAsset(asset)}
            >
              <span class="swatch" style="background:{slice.color}"></span>
              <span class="mono" style="font-weight:500;overflow:hidden;text-overflow:ellipsis">
                {slice.label}
              </span>
              {#if slice.sublabel}
                <span class="ccy-tag mono">{slice.sublabel}</span>
              {:else}
                <span></span>
              {/if}
              <span class="mono right alloc-val">{fmtMoneyCompact(slice.value, baseCurrency)}</span>
              <span class="mono right alloc-pct">{slice.pct.toFixed(1)}%</span>
            </button>
          {:else}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div
              class="alloc-row"
              class:hovered={isHovered}
              onmouseenter={() => (hoveredKey = slice.key)}
              onmouseleave={() => (hoveredKey = null)}
            >
              <span class="swatch" style="background:{slice.color}"></span>
              <span class="mono" style="font-weight:500;overflow:hidden;text-overflow:ellipsis">
                {slice.label}
              </span>
              <span></span>
              <span class="mono right alloc-val">{fmtMoneyCompact(slice.value, baseCurrency)}</span>
              <span class="mono right alloc-pct">{slice.pct.toFixed(1)}%</span>
            </div>
          {/if}
        {/each}
      </div>
    </div>
  {/if}
</div>
