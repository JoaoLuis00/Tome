<script lang="ts">
  import { assetSymbol, fmtPct, signClass } from '../lib/format';
  import type { Asset, QuoteSummary } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    openAssets: Asset[];
    activeTab: string;
    quotesByAssetId: Record<string, QuoteSummary>;
    unreadAlerts?: number;
    onSelectTab: (tabId: string) => void;
    onCloseTab: (assetId: string) => void;
  }

  let {
    openAssets,
    activeTab,
    quotesByAssetId,
    unreadAlerts = 0,
    onSelectTab,
    onCloseTab,
  }: Props = $props();
</script>

<nav class="tabbar" aria-label="Workspace navigation">
  <div class="tabs-left" role="tablist">
    <button
      type="button"
      class="tab"
      class:active={activeTab === 'OVERVIEW'}
      role="tab"
      aria-selected={activeTab === 'OVERVIEW'}
      onclick={() => onSelectTab('OVERVIEW')}
    >
      <span>Overview</span>
    </button>

    {#each openAssets as asset (asset.id)}
      {@const q = quotesByAssetId[asset.id]}
      <div
        class="tab-wrap"
        class:active={activeTab === asset.id}
        role="presentation"
        onmousedown={(e) => {
          if (e.button === 1) e.preventDefault();
        }}
        onauxclick={(e) => {
          if (e.button === 1) {
            e.preventDefault();
            onCloseTab(asset.id);
          }
        }}
      >
        <button
          type="button"
          class="tab tab-ticker"
          class:active={activeTab === asset.id}
          role="tab"
          aria-selected={activeTab === asset.id}
          onclick={() => onSelectTab(asset.id)}
        >
          <span class="mono tab-sym">{assetSymbol(asset)}</span>
          {#if q?.day_change_pct != null}
            <span class="tab-pct mono {signClass(q.day_change_pct)}">
              {fmtPct(q.day_change_pct)}
            </span>
          {/if}
        </button>
        <button
          type="button"
          class="tab-close"
          title="Close {assetSymbol(asset)} tab (middle-click)"
          aria-label="Close {assetSymbol(asset)} tab"
          onclick={() => onCloseTab(asset.id)}
        >
          <Icon name="close" size={11} />
        </button>
      </div>
    {/each}
  </div>

  <div class="tabs-right">
    <button
      type="button"
      class="tab-link"
      class:active={activeTab === 'RESEARCH'}
      onclick={() => onSelectTab('RESEARCH')}
    >
      <span>Research Hub</span>
      {#if unreadAlerts > 0}
        <span class="unread-badge mono">{unreadAlerts}</span>
      {/if}
    </button>
    <button
      type="button"
      class="tab-link"
      class:active={activeTab === 'TRANSACTIONS'}
      onclick={() => onSelectTab('TRANSACTIONS')}
    >
      <span>Ledger</span>
    </button>
  </div>
</nav>
