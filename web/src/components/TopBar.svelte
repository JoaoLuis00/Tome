<script lang="ts">
  import type { Portfolio } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    portfolios: Portfolio[];
    activePortfolioId: string | null;
    railOpen: boolean;
    offline: boolean;
    theme: 'dark' | 'light';
    refreshing?: boolean;
    onRefreshQuotes?: () => void;
    onToggleRail: () => void;
    onSelectPortfolio: (id: string) => void;
    onOpenPortfolioModal: () => void;
    onToggleOffline: () => void;
    onToggleTheme: () => void;
    onOpenTrade: (symbol?: string) => void;
    onOpenCommandPalette: () => void;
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
    refreshing = false,
    onRefreshQuotes,
    onToggleRail,
    onSelectPortfolio,
    onOpenPortfolioModal,
    onToggleOffline,
    onToggleTheme,
    onOpenTrade,
    onOpenCommandPalette,
    onGoOverview,
    onOpenSettings,
    unreadAlerts = 0,
    onOpenAlerts,
  }: Props = $props();

  const isMac =
    typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/i.test(navigator.userAgent);
  const shortcutLabel = isMac ? '⌘K' : 'Ctrl+K';
</script>

<header class="topbar">
  <div class="topbar-left">
    <button
      type="button"
      class="icon-btn"
      class:active={railOpen}
      onclick={onToggleRail}
      title={railOpen ? 'Hide watchlist rail ([)' : 'Show watchlist rail ([)'}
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
        class="icon-btn hide-sm"
        onclick={onOpenPortfolioModal}
        title="Manage portfolios"
        aria-label="Manage portfolios"
      >
        <Icon name="plus" size={14} />
      </button>
    </div>
  </div>

  <div class="search-wrap">
    <button
      type="button"
      class="search-trigger"
      onclick={onOpenCommandPalette}
      title="Open command palette ({shortcutLabel})"
      aria-label="Open command palette"
      aria-haspopup="dialog"
    >
      <Icon name="search" size={14} class="search-icon" />
      <span class="search-trigger-placeholder">Jump to ticker, action, fund, or catalyst…</span>
      <kbd>{shortcutLabel}</kbd>
    </button>
  </div>

  <div class="topbar-right">
    <button
      type="button"
      class="live-toggle"
      class:is-offline={offline}
      onclick={onToggleOffline}
      title={offline
        ? 'Using local SQLite cache only — click for live quotes'
        : 'Fetching live quotes — click for offline cache mode'}
    >
      <span class="live-dot" class:offline></span>
      <span>{offline ? 'Offline' : 'Live'}</span>
    </button>

    <div class="topbar-utility">
      <button
        type="button"
        class="icon-btn mobile-search-trigger"
        onclick={onOpenCommandPalette}
        title="Open command palette ({shortcutLabel})"
        aria-label="Open command palette"
      >
        <Icon name="search" size={15} />
      </button>

      {#if onRefreshQuotes}
        <button
          type="button"
          class="icon-btn hide-sm"
          onclick={onRefreshQuotes}
          disabled={refreshing}
          title="Refresh quotes & portfolio data (R)"
          aria-label="Refresh quotes"
        >
          <Icon name="refresh" size={14} class={refreshing ? 'spin' : ''} />
        </button>
      {/if}

      <button
        type="button"
        class="icon-btn hide-sm"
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

    <button
      type="button"
      class="btn btn-primary topbar-trade"
      onclick={() => onOpenTrade()}
      title="Log trade (T)"
      aria-label="Log trade"
    >
      <Icon name="plus" size={13} />
      <span class="btn-label">Log trade</span>
    </button>
  </div>
</header>
