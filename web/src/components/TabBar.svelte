<script lang="ts">
  import { assetSymbol, fmtPct, signClass } from '../lib/format';
  import type { Asset, QuoteSummary } from '../lib/types';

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

<nav class="tabbar" aria-label="Workspace Tabs">
  <div class="tabs-left">
    <div
      class="tab"
      class:active={activeTab === 'OVERVIEW'}
      role="tab"
      tabindex="0"
      aria-selected={activeTab === 'OVERVIEW'}
      onclick={() => onSelectTab('OVERVIEW')}
      onkeydown={(e) => e.key === 'Enter' && onSelectTab('OVERVIEW')}
    >
      <span>Overview</span>
    </div>

    {#each openAssets as asset (asset.id)}
      {@const q = quotesByAssetId[asset.id]}
      <div
        class="tab"
        class:active={activeTab === asset.id}
        role="tab"
        tabindex="0"
        aria-selected={activeTab === asset.id}
        onclick={() => onSelectTab(asset.id)}
        onkeydown={(e) => e.key === 'Enter' && onSelectTab(asset.id)}
      >
        <span class="mono" style="font-weight:600">{assetSymbol(asset)}</span>
        {#if q?.day_change_pct != null}
          <span class="tab-pct mono {signClass(q.day_change_pct)}">
            {fmtPct(q.day_change_pct)}
          </span>
        {/if}
        <button
          class="tab-close"
          title="Close tab"
          onclick={(e) => {
            e.stopPropagation();
            onCloseTab(asset.id);
          }}
        >
          ×
        </button>
      </div>
    {/each}
  </div>

  <div class="tabs-right">
    <button
      class="tab-link"
      class:active={activeTab === 'RESEARCH'}
      onclick={() => onSelectTab('RESEARCH')}
    >
      Research Hub
      {#if unreadAlerts > 0}
        <span class="unread-badge mono">{unreadAlerts}</span>
      {/if}
    </button>
    <button
      class="tab-link"
      class:active={activeTab === 'TRANSACTIONS'}
      onclick={() => onSelectTab('TRANSACTIONS')}
    >
      Transactions
    </button>
  </div>
</nav>
