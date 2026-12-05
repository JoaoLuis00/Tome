<script lang="ts">
  import { api } from '../lib/api';
  import type { Portfolio, SearchResult } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    portfolios: Portfolio[];
    activePortfolioId: string | null;
    railOpen: boolean;
    offline: boolean;
    theme: 'dark' | 'light';
    onToggleRail: () => void;
    onSelectPortfolio: (id: string) => void;
    onOpenPortfolioModal: () => void;
    onToggleOffline: () => void;
    onToggleTheme: () => void;
    onOpenTrade: (symbol?: string) => void;
    onOpenSymbolTab: (symbol: string) => void;
    onWatchSymbol: (symbol: string) => void;
    onGoOverview: () => void;
    onOpenSettings: () => void;
    unreadAlerts?: number;
    onOpenAlerts?: () => void;
  }

  let {
    portfolios,
    activePortfolioId,
    railOpen,
    offline,
    theme,
    onToggleRail,
    onSelectPortfolio,
    onOpenPortfolioModal,
    onToggleOffline,
    onToggleTheme,
    onOpenTrade,
    onOpenSymbolTab,
    onWatchSymbol,
    onGoOverview,
    onOpenSettings,
    unreadAlerts = 0,
    onOpenAlerts,
  }: Props = $props();

  let query = $state('');
  let results = $state<SearchResult[]>([]);
  let searching = $state(false);
  let open = $state(false);
  let searchInput = $state<HTMLInputElement | null>(null);
  let searchWrap = $state<HTMLDivElement | null>(null);
  let debounceTimer: ReturnType<typeof setTimeout> | null = null;
  const isMac =
    typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/i.test(navigator.userAgent);
  const shortcutLabel = isMac ? '⌘K' : 'Ctrl+K';

  function handleSearchInput(value: string) {
    query = value;
    if (debounceTimer) clearTimeout(debounceTimer);
    const trimmed = value.trim();
    if (!trimmed) {
      results = [];
      open = false;
      searching = false;
      return;
    }
    open = true;
    searching = true;
    debounceTimer = setTimeout(async () => {
      try {
        results = await api.searchAssets(trimmed, 8);
      } catch {
        results = [];
      } finally {
        searching = false;
      }
    }, 220);
  }

  function closeDropdown() {
    open = false;
    query = '';
    results = [];
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      searchInput?.focus();
    } else if (e.key === 'Escape' && open) {
      closeDropdown();
      searchInput?.blur();
    }
  }

  function handleWindowPointerDown(e: PointerEvent) {
    if (open && searchWrap && !searchWrap.contains(e.target as Node)) {
      open = false;
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} onpointerdown={handleWindowPointerDown} />

<header class="topbar">
  <div class="topbar-left">
    <button
      type="button"
      class="icon-btn"
      class:active={railOpen}
      onclick={onToggleRail}
      title={railOpen ? 'Hide watchlist rail' : 'Show watchlist rail'}
      aria-label="Toggle watchlist rail"
      aria-pressed={railOpen}
    >
      <Icon name="sidebar" size={15} />
    </button>

    <button type="button" class="brand" onclick={onGoOverview} title="Go to portfolio overview">
      <svg viewBox="0 0 64 64" aria-hidden="true">
        <rect x="14" y="15" width="36" height="5" rx="1.5" fill="currentColor" />
        <rect x="29.5" y="19" width="5" height="30" rx="1.5" fill="currentColor" />
        <path
          d="M16.5 27 V45.5 H24.5 M47.5 27 V45.5 H39.5"
          fill="none"
          stroke="var(--accent)"
          stroke-width="3.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      <span class="brand-word">Tome</span>
    </button>

    <div class="portfolio-cluster">
      <select
        class="portfolio-select"
        value={activePortfolioId ?? ''}
        onchange={(e) => onSelectPortfolio((e.currentTarget as HTMLSelectElement).value)}
        aria-label="Active portfolio"
      >
        {#each portfolios as p (p.id)}
          <option value={p.id}>{p.name} ({p.base_currency})</option>
        {/each}
      </select>

      <button
        type="button"
        class="icon-btn"
        onclick={onOpenPortfolioModal}
        title="Manage portfolios"
        aria-label="Manage portfolios"
      >
        <Icon name="plus" size={14} />
      </button>
    </div>
  </div>

  <div class="search-wrap" bind:this={searchWrap}>
    <div class="search-box">
      <Icon name="search" size={14} class="search-icon" />
      <input
        bind:this={searchInput}
        type="text"
        value={query}
        oninput={(e) => handleSearchInput((e.currentTarget as HTMLInputElement).value)}
        onfocus={() => query.trim() && (open = true)}
        placeholder="Search ticker, ETF, or ISIN…"
        aria-label="Search ticker, ETF, or ISIN"
      />
      <kbd>{shortcutLabel}</kbd>
    </div>

    {#if open}
      <div class="search-dropdown">
        {#if searching}
          <div class="rail-empty">Searching Yahoo Finance…</div>
        {:else if results.length === 0}
          <div class="rail-empty">
            No matches for "{query.trim()}".
            <button
              type="button"
              class="btn btn-xs"
              style="margin-left:8px"
              onclick={() => {
                const sym = query.trim().toUpperCase();
                closeDropdown();
                onOpenSymbolTab(sym);
              }}
            >
              Open {query.trim().toUpperCase()}
            </button>
          </div>
        {:else}
          {#each results as r (r.symbol)}
            <div
              class="search-item"
              role="button"
              tabindex="0"
              onclick={() => {
                const sym = r.symbol;
                closeDropdown();
                onOpenSymbolTab(sym);
              }}
              onkeydown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  const sym = r.symbol;
                  closeDropdown();
                  onOpenSymbolTab(sym);
                }
              }}
            >
              <div class="search-item-main">
                <div class="search-item-meta">
                  <span class="search-item-sym mono">{r.symbol}</span>
                  <span class="ccy-tag mono">{r.exchange}</span>
                  <span class="dim search-item-type">{r.quote_type}</span>
                </div>
                <span class="search-item-name">{r.name}</span>
              </div>
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div class="search-item-actions" onclick={(e) => e.stopPropagation()}>
                <button
                  type="button"
                  class="btn btn-xs"
                  title="Pin to watchlist"
                  onclick={() => {
                    const sym = r.symbol;
                    closeDropdown();
                    onWatchSymbol(sym);
                  }}
                >
                  Watch
                </button>
                <button
                  type="button"
                  class="btn btn-xs btn-buy"
                  title="Log buy trade"
                  onclick={() => {
                    const sym = r.symbol;
                    closeDropdown();
                    onOpenTrade(sym);
                  }}
                >
                  Buy
                </button>
              </div>
            </div>
          {/each}
        {/if}
      </div>
    {/if}
  </div>

  <div class="topbar-right">
    <button
      type="button"
      class="live-toggle"
      class:is-offline={offline}
      onclick={onToggleOffline}
      title={offline ? 'Using local SQLite cache only — click for live quotes' : 'Fetching live quotes — click for offline cache mode'}
    >
      <span class="live-dot" class:offline></span>
      <span>{offline ? 'Offline' : 'Live'}</span>
    </button>

    <div class="topbar-utility">
      <button
        type="button"
        class="icon-btn"
        onclick={onToggleTheme}
        title={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
        aria-label="Toggle color theme"
      >
        <Icon name={theme === 'dark' ? 'sun' : 'moon'} size={15} />
      </button>

      <button
        type="button"
        class="icon-btn alerts-bell-btn"
        onclick={() => onOpenAlerts?.()}
        title={unreadAlerts > 0 ? `${unreadAlerts} unread research alert(s)` : 'Research alerts inbox'}
        aria-label="Research alerts"
      >
        <Icon name="bell" size={15} />
        {#if unreadAlerts > 0}
          <span class="bell-badge mono">{unreadAlerts > 99 ? '99+' : unreadAlerts}</span>
        {/if}
      </button>

      <button
        type="button"
        class="icon-btn"
        onclick={onOpenSettings}
        title="Research & app settings"
        aria-label="Settings"
      >
        <Icon name="settings" size={15} />
      </button>
    </div>

    <button type="button" class="btn btn-primary" onclick={() => onOpenTrade()}>
      <Icon name="plus" size={13} />
      <span>Log trade</span>
    </button>
  </div>
</header>
