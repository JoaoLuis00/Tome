<script lang="ts">
  import { api } from '../lib/api';
  import type { Portfolio, SearchResult } from '../lib/types';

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
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<header class="topbar">
  <div class="topbar-left">
    <button
      class="icon-btn"
      class:active={railOpen}
      onclick={onToggleRail}
      title={railOpen ? 'Hide Watchlist Rail' : 'Show Watchlist Rail'}
      aria-label="Toggle Watchlist Rail"
    >
      ☰
    </button>

    <div
      class="brand"
      role="button"
      tabindex="0"
      onclick={onGoOverview}
      onkeydown={(e) => e.key === 'Enter' && onGoOverview()}
    >
      <svg viewBox="0 0 64 64" aria-hidden="true">
        <rect x="14" y="15" width="36" height="5.5" rx="1.5" fill="currentColor" />
        <rect x="29.25" y="19" width="5.5" height="30" rx="1.5" fill="currentColor" />
        <path
          d="M16 26.5 V45.5 H24.5 M48 26.5 V45.5 H39.5"
          fill="none"
          stroke="currentColor"
          stroke-width="3.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      <span>TOME</span>
    </div>

    <select
      class="portfolio-select"
      value={activePortfolioId ?? ''}
      onchange={(e) => onSelectPortfolio((e.currentTarget as HTMLSelectElement).value)}
      aria-label="Active Portfolio"
    >
      {#each portfolios as p (p.id)}
        <option value={p.id}>{p.name} · {p.base_currency}</option>
      {/each}
    </select>

    <button class="btn" onclick={onOpenPortfolioModal} title="Manage portfolios">
      + Portfolio
    </button>
  </div>

  <div class="search-wrap">
    <div class="search-box">
      <span>⌕</span>
      <input
        bind:this={searchInput}
        type="text"
        value={query}
        oninput={(e) => handleSearchInput((e.currentTarget as HTMLInputElement).value)}
        onfocus={() => query.trim() && (open = true)}
        placeholder="Search ticker, ETF, ISIN..."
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
              class="btn"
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
                if (e.key === 'Enter') {
                  const sym = r.symbol;
                  closeDropdown();
                  onOpenSymbolTab(sym);
                }
              }}
            >
              <div class="search-item-main">
                <div style="display:flex;align-items:center;gap:6px">
                  <span class="search-item-sym mono">{r.symbol}</span>
                  <span class="ccy-tag mono">{r.exchange}</span>
                  <span class="dim" style="font-size:11.5px">{r.quote_type}</span>
                </div>
                <span class="search-item-name">{r.name}</span>
              </div>
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <!-- svelte-ignore a11y_no_static_element_interactions -->
              <div class="search-item-actions" onclick={(e) => e.stopPropagation()}>
                <button
                  class="btn"
                  title="Pin to Watchlist"
                  onclick={() => {
                    const sym = r.symbol;
                    closeDropdown();
                    onWatchSymbol(sym);
                  }}
                >
                  + Watch
                </button>
                <button
                  class="btn btn-buy"
                  title="Log Buy Trade"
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
      class="live-toggle mono"
      onclick={onToggleOffline}
      title={offline ? 'Using SQLite cache only (click for Live)' : 'Fetching live quotes (click for Offline)'}
    >
      <span class="live-dot" class:offline></span>
      {offline ? 'OFFLINE' : 'LIVE'}
    </button>

    <button
      class="icon-btn"
      onclick={onToggleTheme}
      title={theme === 'dark' ? 'Switch to Light Mode' : 'Switch to Dark Mode'}
      aria-label="Toggle Theme"
    >
      {theme === 'dark' ? '☀' : '☾'}
    </button>

    <button
      class="icon-btn alerts-bell-btn"
      onclick={() => onOpenAlerts?.()}
      title={unreadAlerts > 0 ? `${unreadAlerts} unread research alert(s)` : 'Research Alerts Inbox'}
      aria-label="Research Alerts"
    >
      🔔
      {#if unreadAlerts > 0}
        <span class="bell-badge mono">{unreadAlerts > 99 ? '99+' : unreadAlerts}</span>
      {/if}
    </button>

    <button
      class="icon-btn"
      onclick={onOpenSettings}
      title="Research & App Settings"
      aria-label="Settings"
    >
      ⚙
    </button>

    <button class="btn btn-primary" onclick={() => onOpenTrade()}>+ Trade</button>
  </div>
</header>
