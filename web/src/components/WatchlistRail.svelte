<script lang="ts">
  import { tick } from 'svelte';
  import { api } from '../lib/api';
  import { assetSymbol, fmtMoney, fmtPct, signClass } from '../lib/format';
  import type { WatchlistSummary } from '../lib/researchTypes';
  import type {
    Asset,
    QuoteSummary,
    SearchResult,
    SnapshotPositionEntry,
    WatchlistItem,
  } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    watchlists: WatchlistSummary[];
    activeWatchlistId: string | null;
    watchlist: WatchlistItem[];
    positions: SnapshotPositionEntry[];
    quotesByAssetId: Record<string, QuoteSummary>;
    activeTabId: string;
    refreshing: boolean;
    onSelectWatchlist: (id: string) => void;
    onCreateWatchlist: (name: string) => Promise<boolean>;
    onRenameWatchlist: (id: string, name: string) => Promise<boolean>;
    onDeleteWatchlist: (id: string) => Promise<void>;
    onOpenAsset: (asset: Asset) => void;
    onAddWatchSymbol: (symbol: string) => Promise<void>;
    onRemoveWatchAsset: (assetId: string) => Promise<void>;
    onRefreshQuotes: () => void;
  }

  let {
    watchlists,
    activeWatchlistId,
    watchlist,
    positions,
    quotesByAssetId,
    activeTabId,
    refreshing,
    onSelectWatchlist,
    onCreateWatchlist,
    onRenameWatchlist,
    onDeleteWatchlist,
    onOpenAsset,
    onAddWatchSymbol,
    onRemoveWatchAsset,
    onRefreshQuotes,
  }: Props = $props();

  let adding = $state(false);
  let managingLists = $state(false);
  let confirmDeleteList = $state(false);
  let listMode = $state<'create' | 'rename'>('create');
  let listNameInput = $state('');
  let listBusy = $state(false);
  let input = $state('');
  let matches = $state<SearchResult[]>([]);
  let searchingMatches = $state(false);
  let hasSearched = $state(false);
  let busy = $state(false);
  let addInputEl = $state<HTMLInputElement | null>(null);
  let listInputEl = $state<HTMLInputElement | null>(null);
  let railEl = $state<HTMLElement | null>(null);
  let timer: ReturnType<typeof setTimeout> | null = null;
  let searchSeq = 0;

  function clearSearch() {
    searchSeq += 1;
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    matches = [];
    hasSearched = false;
    searchingMatches = false;
  }

  $effect(() => {
    return () => {
      searchSeq += 1;
      if (timer) clearTimeout(timer);
    };
  });

  const activeWatchlist = $derived(
    watchlists.find((w) => w.id === activeWatchlistId) ?? watchlists[0] ?? null,
  );

  async function toggleAdding() {
    adding = !adding;
    managingLists = false;
    confirmDeleteList = false;
    input = '';
    clearSearch();
    if (adding) {
      await tick();
      addInputEl?.focus();
    }
  }

  async function toggleManaging() {
    managingLists = !managingLists;
    adding = false;
    clearSearch();
    confirmDeleteList = false;
    listMode = 'create';
    listNameInput = '';
    if (managingLists) {
      await tick();
      listInputEl?.focus();
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && (adding || managingLists)) {
      adding = false;
      clearSearch();
      managingLists = false;
      confirmDeleteList = false;
    }
  }

  function handleWindowPointerDown(e: PointerEvent) {
    if ((adding || managingLists) && railEl && !railEl.contains(e.target as Node)) {
      adding = false;
      clearSearch();
      managingLists = false;
      confirmDeleteList = false;
    }
  }

  async function submitListForm(e: Event) {
    e.preventDefault();
    const trimmed = listNameInput.trim();
    if (!trimmed) return;
    listBusy = true;
    try {
      let ok = false;
      if (listMode === 'create') {
        ok = await onCreateWatchlist(trimmed);
      } else if (activeWatchlist) {
        ok = await onRenameWatchlist(activeWatchlist.id, trimmed);
      }
      if (ok) {
        listNameInput = '';
        managingLists = false;
      }
    } finally {
      listBusy = false;
    }
  }

  function onInput(value: string) {
    input = value;
    searchSeq += 1;
    const seq = searchSeq;
    if (timer) clearTimeout(timer);
    const trimmed = value.trim();
    if (!trimmed) {
      matches = [];
      searchingMatches = false;
      hasSearched = false;
      return;
    }
    searchingMatches = true;
    timer = setTimeout(async () => {
      try {
        const res = await api.searchAssets(trimmed, 5);
        if (seq !== searchSeq) return;
        matches = res;
        hasSearched = true;
      } catch {
        if (seq !== searchSeq) return;
        matches = [];
        hasSearched = true;
      } finally {
        if (seq === searchSeq) searchingMatches = false;
      }
    }, 220);
  }

  async function pickSymbol(symbol: string) {
    if (!symbol.trim()) return;
    clearSearch();
    busy = true;
    try {
      await onAddWatchSymbol(symbol.trim().toUpperCase());
      input = '';
      adding = false;
    } finally {
      busy = false;
    }
  }

  const watchedIds = $derived(new Set(watchlist.map((w) => w.asset.id)));
  const nonWatchedPositions = $derived(positions.filter((p) => !watchedIds.has(p.asset.id)));
</script>

<svelte:window onkeydown={handleWindowKeydown} onpointerdown={handleWindowPointerDown} />

<aside class="rail" bind:this={railEl} aria-label="Watchlist and holdings">
  <div class="rail-wl-head">
    <select
      class="rail-wl-select"
      value={activeWatchlistId ?? ''}
      onchange={(e) => {
        const nextId = (e.currentTarget as HTMLSelectElement).value;
        confirmDeleteList = false;
        if (managingLists && listMode === 'rename') {
          listNameInput = watchlists.find((w) => w.id === nextId)?.name ?? '';
        }
        onSelectWatchlist(nextId);
      }}
      aria-label="Select watchlist"
    >
      {#each watchlists as wl (wl.id)}
        <option value={wl.id}>{wl.name}</option>
      {/each}
    </select>
    <div class="rail-head-actions">
      <button
        type="button"
        class="icon-btn sm"
        class:active={managingLists}
        onclick={toggleManaging}
        title="Manage watchlists"
        aria-label="Manage watchlists"
      >
        <Icon name="more" size={13} />
      </button>
      <button
        type="button"
        class="icon-btn sm"
        onclick={onRefreshQuotes}
        title="Refresh quotes"
        aria-label="Refresh quotes"
        disabled={refreshing}
      >
        <Icon name="refresh" size={13} class={refreshing ? 'spin' : ''} />
      </button>
      <button
        type="button"
        class="icon-btn sm"
        class:active={adding}
        onclick={toggleAdding}
        title="Add ticker to {activeWatchlist?.name ?? 'Watchlist'}"
        aria-label="Add ticker to watchlist"
      >
        <Icon name="plus" size={13} />
      </button>
    </div>
  </div>

  {#if managingLists}
    <div class="rail-wl-manage">
      <div class="rail-wl-actions">
        <button
          type="button"
          class="btn btn-xs"
          class:btn-primary={listMode === 'create'}
          onclick={() => {
            listMode = 'create';
            listNameInput = '';
            confirmDeleteList = false;
          }}
        >
          New
        </button>
        <button
          type="button"
          class="btn btn-xs"
          class:btn-primary={listMode === 'rename'}
          onclick={() => {
            listMode = 'rename';
            listNameInput = activeWatchlist?.name ?? '';
            confirmDeleteList = false;
          }}
        >
          Rename
        </button>
        {#if watchlists.length > 1 && activeWatchlist}
          {#if confirmDeleteList}
            <button
              type="button"
              class="btn btn-xs btn-danger"
              disabled={listBusy}
              onclick={async () => {
                if (!activeWatchlist) return;
                listBusy = true;
                try {
                  await onDeleteWatchlist(activeWatchlist.id);
                  confirmDeleteList = false;
                  managingLists = false;
                } finally {
                  listBusy = false;
                }
              }}
            >
              Confirm
            </button>
            <button
              type="button"
              class="btn btn-xs"
              disabled={listBusy}
              onclick={() => (confirmDeleteList = false)}
            >
              Cancel
            </button>
          {:else}
            <button
              type="button"
              class="btn btn-xs btn-danger"
              onclick={() => (confirmDeleteList = true)}
            >
              Delete
            </button>
          {/if}
        {/if}
      </div>
      <form onsubmit={submitListForm} class="rail-wl-form">
        <input
          bind:this={listInputEl}
          class="input input-sm"
          bind:value={listNameInput}
          placeholder={listMode === 'create' ? 'New list name…' : 'Rename list…'}
          disabled={listBusy}
        />
        <button type="submit" class="btn btn-xs btn-primary" disabled={listBusy}>
          {listMode === 'create' ? 'Add' : 'Save'}
        </button>
      </form>
    </div>
  {/if}

  {#if adding}
    <div class="rail-add-bar">
      <form
        onsubmit={(e) => {
          e.preventDefault();
          pickSymbol(input);
        }}
      >
        <input
          bind:this={addInputEl}
          class="input input-sm"
          value={input}
          oninput={(e) => onInput((e.currentTarget as HTMLInputElement).value)}
          placeholder="Add symbol (NVDA, VWCE.DE)…"
          disabled={busy}
        />
      </form>
      {#if searchingMatches}
        <div class="rail-add-matches">
          <div class="rail-empty">Searching…</div>
        </div>
      {:else if matches.length > 0}
        <div class="rail-add-matches">
          {#each matches as m (m.symbol)}
            <button
              type="button"
              class="search-item rail-match-item"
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
      {:else if hasSearched && input.trim()}
        <div class="rail-add-matches">
          <div class="rail-empty">
            No matches. Press Enter to pin <strong class="mono">{input.trim().toUpperCase()}</strong>.
          </div>
        </div>
      {/if}
    </div>
  {/if}

  <div class="rail-scroll">
    {#if watchlist.length === 0}
      <div class="rail-empty">
        No pinned tickers yet. Use <strong>+</strong> above to follow intraday quotes.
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
          onkeydown={(e) => {
            if (e.target !== e.currentTarget) return;
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              onOpenAsset(item.asset);
            }
          }}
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
            type="button"
            class="rail-remove"
            title="Remove {assetSymbol(item.asset)} from watchlist"
            aria-label="Remove {assetSymbol(item.asset)} from watchlist"
            onclick={(e) => {
              e.stopPropagation();
              onRemoveWatchAsset(item.asset.id);
            }}
          >
            <Icon name="close" size={11} />
          </button>
        </div>
      {/each}
    {/if}

    {#if nonWatchedPositions.length > 0}
      <div class="rail-section-label">
        <span class="micro-label">Holdings</span>
        <span class="dim mono rail-count">{nonWatchedPositions.length}</span>
      </div>

      {#each nonWatchedPositions as pos (pos.asset.id)}
        {@const q = quotesByAssetId[pos.asset.id] ?? pos.quote}
        <div
          class="rail-row"
          class:active={activeTabId === pos.asset.id}
          role="button"
          tabindex="0"
          onclick={() => onOpenAsset(pos.asset)}
          onkeydown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              onOpenAsset(pos.asset);
            }
          }}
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
