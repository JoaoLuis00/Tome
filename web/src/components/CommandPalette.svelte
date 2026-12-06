<script module lang="ts">
  export type { HubTab, PaletteMode } from '../lib/commandPalette';
</script>

<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { api } from '../lib/api';
  import {
    buildPaletteSections,
    type HubTab,
    type PaletteActions,
    type PaletteMode,
    type PaletteSection,
  } from '../lib/commandPalette';
  import { highlightFuzzy } from '../lib/fuzzy';
  import { researchApi } from '../lib/researchApi';
  import type {
    CommandPaletteIndex,
    PaletteAssetEntry,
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
  import Icon from './Icon.svelte';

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

  function closeAndRestore() {
    onClose();
  }

  function runAndClose(fn: () => void) {
    suppressRestore = true;
    onClose();
    fn();
  }

  function enterMode(next: PaletteMode) {
    mode = next;
    query = '';
    activeIndex = 0;
    void tick().then(() => inputEl?.focus());
  }

  const paletteActions: PaletteActions = {
    enterMode,
    openAsset: (asset, target) => runAndClose(() => onOpenAsset(asset, target)),
    openSymbolTab: (symbol, target) => runAndClose(() => onOpenSymbolTab(symbol, target)),
    openTrade: (symbol) => runAndClose(() => onOpenTrade(symbol)),
    selectPortfolio: (id) => runAndClose(() => onSelectPortfolio(id)),
    openPortfolioModal: () => runAndClose(() => onOpenPortfolioModal()),
    selectWatchlist: (id) => runAndClose(() => onSelectWatchlist(id)),
    toggleTheme: () => runAndClose(() => onToggleTheme()),
    toggleOffline: () => runAndClose(() => onToggleOffline()),
    toggleRail: () => runAndClose(() => onToggleRail()),
    refreshQuotes: () => runAndClose(() => onRefreshQuotes()),
    openSettings: () => runAndClose(() => onOpenSettings()),
    goOverview: () => runAndClose(() => onGoOverview()),
    goTransactions: () => runAndClose(() => onGoTransactions()),
    openHubTab: (tab, opts) => runAndClose(() => onOpenHubTab(tab, opts)),
    checkAlerts: () => runAndClose(() => onCheckAlerts()),
  };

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

  const sections: PaletteSection[] = $derived(
    open
      ? buildPaletteSections(
          {
            mode,
            query,
            portfolios,
            activePortfolioId,
            watchlists,
            activeWatchlistId,
            assetsById,
            quotesByAssetId,
            activeTickerAsset,
            offline,
            theme,
            railOpen,
            unreadAlerts,
            paletteIndex,
            paletteMetaByAssetId,
            positionByAssetId,
            activeWatchSet,
            marketResults,
            marketSearching,
          },
          paletteActions,
        )
      : [],
  );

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
        enterMode('all');
      } else {
        closeAndRestore();
      }
    } else if (e.key === 'Backspace' && e.target === inputEl && query === '' && mode !== 'all') {
      e.preventDefault();
      enterMode('all');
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
            onclick={() => enterMode('all')}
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
