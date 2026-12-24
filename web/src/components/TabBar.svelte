<script lang="ts">
  import { assetSymbol, fmtPct, signClass } from '../lib/format';
  import type { TrackedFundSummary } from '../lib/researchTypes';
  import type { Asset, QuoteSummary } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    openAssets: Asset[];
    openFunds?: TrackedFundSummary[];
    activeTab: string;
    quotesByAssetId: Record<string, QuoteSummary>;
    unreadAlerts?: number;
    asOfLabel?: string | null;
    onSelectTab: (tabId: string) => void;
    onCloseTab: (assetId: string) => void;
    onCloseFundTab?: (fundId: string) => void;
  }

  let {
    openAssets,
    openFunds = [],
    activeTab,
    quotesByAssetId,
    unreadAlerts = 0,
    asOfLabel = null,
    onSelectTab,
    onCloseTab,
    onCloseFundTab,
  }: Props = $props();
</script>

<nav class="tabbar" aria-label="Workspace navigation">
  <div class="tabs-left" role="tablist">
    {#each [{ id: 'OVERVIEW', label: 'Overview' }, { id: 'TRANSACTIONS', label: 'Ledger' }, { id: 'RESEARCH', label: 'Research Hub' }] as dest (dest.id)}
      <button
        type="button"
        class="tab tab-pinned"
        class:active={activeTab === dest.id}
        role="tab"
        aria-selected={activeTab === dest.id}
        onclick={() => onSelectTab(dest.id)}
      >
        <span>{dest.label}</span>
        {#if dest.id === 'RESEARCH' && unreadAlerts > 0}
          <span class="unread-badge mono" title="{unreadAlerts} unread alert(s)">{unreadAlerts}</span>
        {/if}
      </button>
    {/each}

    {#if openAssets.length > 0 || openFunds.length > 0}
      <span class="tab-divider" aria-hidden="true"></span>
    {/if}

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

    {#each openFunds as fund (fund.id)}
      {@const tabKey = `FUND:${fund.id}`}
      <div
        class="tab-wrap"
        class:active={activeTab === tabKey}
        role="presentation"
        onmousedown={(e) => {
          if (e.button === 1) e.preventDefault();
        }}
        onauxclick={(e) => {
          if (e.button === 1) {
            e.preventDefault();
            onCloseFundTab?.(fund.id);
          }
        }}
      >
        <button
          type="button"
          class="tab tab-fund"
          class:active={activeTab === tabKey}
          role="tab"
          aria-selected={activeTab === tabKey}
          onclick={() => onSelectTab(tabKey)}
        >
          <Icon name="bank" size={12} />
          <span class="tab-fund-name">{fund.short_name}</span>
        </button>
        <button
          type="button"
          class="tab-close"
          title="Close {fund.short_name} tab (middle-click)"
          aria-label="Close {fund.short_name} tab"
          onclick={() => onCloseFundTab?.(fund.id)}
        >
          <Icon name="close" size={11} />
        </button>
      </div>
    {/each}
  </div>

  {#if asOfLabel}
    <div class="tabbar-asof mono">{asOfLabel}</div>
  {/if}
</nav>
