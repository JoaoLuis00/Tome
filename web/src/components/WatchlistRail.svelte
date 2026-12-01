<script lang="ts">
  import { api } from '../lib/api';
  import { assetSymbol, fmtMoney, fmtPct, signClass } from '../lib/format';
  import type { Asset, QuoteSummary, SearchResult, SnapshotPositionEntry, WatchlistItem } from '../lib/types';

  interface Props {
    watchlist: WatchlistItem[];
    positions: SnapshotPositionEntry[];
    quotesByAssetId: Record<string, QuoteSummary>;
    activeTabId: string;
    refreshing: boolean;
    onOpenAsset: (asset: Asset) => void;
    onAddWatchSymbol: (symbol: string) => Promise<void>;
    onRemoveWatchAsset: (assetId: string) => Promise<void>;
    onRefreshQuotes: () => void;
  }

  let {
    watchlist,
    positions,
    quotesByAssetId,
    activeTabId,
    refreshing,
    onOpenAsset,
    onAddWatchSymbol,
    onRemoveWatchAsset,
    onRefreshQuotes,
  }: Props = $props();

  let adding = $state(false);
  let input = $state('');
  let matches = $state<SearchResult[]>([]);
  let busy = $state(false);
  let timer: ReturnType<typeof setTimeout> | null = null;

  function onInput(value: string) {
    input = value;
    if (timer) clearTimeout(timer);
    const trimmed = value.trim();
    if (!trimmed) {
      matches = [];
      return;
    }
    timer = setTimeout(async () => {
      try {
        matches = await api.searchAssets(trimmed, 5);
      } catch {
        matches = [];
      }
    }, 220);
  }

  async function pickSymbol(symbol: string) {
    if (!symbol.trim()) return;
    busy = true;
    try {
      await onAddWatchSymbol(symbol.trim().toUpperCase());
      input = '';
      matches = [];
      adding = false;
    } finally {
      busy = false;
    }
  }

  const watchedIds = $derived(new Set(watchlist.map((w) => w.asset.id)));
  const nonWatchedPositions = $derived(
    positions.filter((p) => !watchedIds.has(p.asset.id)),
  );
</script>

<aside class="rail">
  <div class="rail-head">
    <span class="micro-label">Watchlist</span>
    <div style="display:flex;gap:4px">
      <button
        class="icon-btn sm"
        onclick={onRefreshQuotes}
        title="Refresh quotes"
        disabled={refreshing}
      >
        {refreshing ? '·' : '↻'}
      </button>
      <button
        class="icon-btn sm"
        class:active={adding}
        onclick={() => {
          adding = !adding;
          input = '';
          matches = [];
        }}
        title="Add ticker to Watchlist"
      >
        +
      </button>
    </div>
  </div>

  {#if adding}
    <div class="rail-add-bar">
      <form
        onsubmit={(e) => {
          e.preventDefault();
          pickSymbol(input);
        }}
      >
        <input
          class="input"
          style="height:26px;font-size:11.5px"
          value={input}
          oninput={(e) => onInput((e.currentTarget as HTMLInputElement).value)}
          placeholder="Add symbol (e.g. NVDA, VWCE.DE)"
          disabled={busy}
        />
      </form>
      {#if matches.length > 0}
        <div style="margin-top:4px;border:1px solid var(--border);background:var(--bg-elev)">
          {#each matches as m (m.symbol)}
            <button
              class="search-item"
              style="width:100%;border:none;border-bottom:1px solid var(--border);background:transparent;text-align:left"
              onclick={() => pickSymbol(m.symbol)}
              disabled={busy}
            >
              <div class="search-item-main">
                <span class="search-item-sym mono">{m.symbol}</span>
                <span class="search-item-name">{m.name}</span>
              </div>
              <span class="ccy-tag mono">{m.exchange}</span>
            </button>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  <div class="rail-scroll">
    {#if watchlist.length === 0}
      <div class="rail-empty">
        No pinned tickers yet. Click <strong>+</strong> to watch intraday moves.
      </div>
    {:else}
      {#each watchlist as item (item.asset.id)}
        {@const q = quotesByAssetId[item.asset.id] ?? item.quote}
        <div
          class="rail-row"
          class:active={activeTabId === item.asset.id}
          role="button"
          tabindex="0"
          onclick={() => onOpenAsset(item.asset)}
          onkeydown={(e) => e.key === 'Enter' && onOpenAsset(item.asset)}
        >
          <div class="rail-row-left">
            <div class="rail-sym-line">
              <span class="rail-sym mono">{assetSymbol(item.asset)}</span>
              {#if item.asset.currency !== 'USD'}
                <span class="ccy-tag mono">{item.asset.currency}</span>
              {/if}
            </div>
            <span class="rail-name">{item.asset.name}</span>
          </div>

          <div class="rail-row-right mono">
            <span class="rail-price">
              {q ? fmtMoney(q.price, item.asset.currency) : '—'}
            </span>
            <span class="rail-chg {signClass(q?.day_change_pct)}">
              {q?.day_change_pct != null ? fmtPct(q.day_change_pct) : '—'}
            </span>
          </div>

          <button
            class="rail-remove"
            title="Remove from watchlist"
            onclick={(e) => {
              e.stopPropagation();
              onRemoveWatchAsset(item.asset.id);
            }}
          >
            ×
          </button>
        </div>
      {/each}
    {/if}

    {#if nonWatchedPositions.length > 0}
      <div class="rail-section-label">
        <span class="micro-label">Holdings</span>
        <span class="dim mono" style="font-size:10px">{nonWatchedPositions.length}</span>
      </div>

      {#each nonWatchedPositions as pos (pos.asset.id)}
        {@const q = quotesByAssetId[pos.asset.id] ?? pos.quote}
        <div
          class="rail-row"
          class:active={activeTabId === pos.asset.id}
          role="button"
          tabindex="0"
          onclick={() => onOpenAsset(pos.asset)}
          onkeydown={(e) => e.key === 'Enter' && onOpenAsset(pos.asset)}
        >
          <div class="rail-row-left">
            <div class="rail-sym-line">
              <span class="rail-sym mono">{assetSymbol(pos.asset)}</span>
              {#if pos.asset.currency !== 'USD'}
                <span class="ccy-tag mono">{pos.asset.currency}</span>
              {/if}
            </div>
            <span class="rail-name">{pos.asset.name}</span>
          </div>

          <div class="rail-row-right mono">
            <span class="rail-price">
              {fmtMoney(q?.price ?? pos.valuation.market_price, pos.asset.currency)}
            </span>
            <span class="rail-chg {signClass(q?.day_change_pct)}">
              {q?.day_change_pct != null ? fmtPct(q.day_change_pct) : '—'}
            </span>
          </div>
        </div>
      {/each}
    {/if}
  </div>
</aside>
