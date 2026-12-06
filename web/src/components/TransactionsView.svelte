<script lang="ts">
  import { fmtMoney, fmtQty, num } from '../lib/format';
  import type { TransactionEntry } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    transactions: TransactionEntry[];
    loading: boolean;
    error?: string | null;
    initialFilter?: string;
    filterTick?: number;
    onRetry?: () => void;
    onDelete: (txId: string) => Promise<void>;
    onOpenTrade: () => void;
    onOpenTickerById: (assetId: string) => void;
  }

  let {
    transactions,
    loading,
    error = null,
    initialFilter = '',
    filterTick = 0,
    onRetry,
    onDelete,
    onOpenTrade,
    onOpenTickerById,
  }: Props = $props();

  let filterText = $state('');
  let filterKind = $state<'all' | 'buy' | 'sell' | 'dividend' | 'split'>('all');
  let confirmDeleteId = $state<string | null>(null);
  let deletingId = $state<string | null>(null);

  const KIND_OPTIONS: { id: 'all' | 'buy' | 'sell' | 'dividend' | 'split'; label: string }[] = [
    { id: 'all', label: 'All' },
    { id: 'buy', label: 'Buy' },
    { id: 'sell', label: 'Sell' },
    { id: 'dividend', label: 'Dividend' },
    { id: 'split', label: 'Split' },
  ];

  $effect(() => {
    const _tick = filterTick;
    filterText = initialFilter;
  });

  function getKind(tx: TransactionEntry): 'buy' | 'sell' | 'dividend' | 'split' {
    return tx.transaction_type.kind;
  }

  const filtered = $derived.by(() => {
    const q = filterText.trim().toLowerCase();
    return [...transactions]
      .reverse()
      .filter((tx) => {
        if (filterKind !== 'all' && getKind(tx) !== filterKind) return false;
        if (
          q &&
          !tx.asset_ticker.toLowerCase().includes(q) &&
          !(tx.notes ?? '').toLowerCase().includes(q)
        ) {
          return false;
        }
        return true;
      });
  });

  function formatRow(tx: TransactionEntry) {
    const t = tx.transaction_type;
    if (t.kind === 'buy') {
      const total = num(t.quantity) * num(t.price) + num(t.fee);
      return {
        label: 'Buy',
        cls: 'type-buy',
        qty: fmtQty(t.quantity),
        price: fmtMoney(t.price, tx.asset_currency),
        fee: fmtMoney(t.fee, tx.asset_currency),
        total: fmtMoney(total, tx.asset_currency),
      };
    }
    if (t.kind === 'sell') {
      const total = num(t.quantity) * num(t.price) - num(t.fee);
      return {
        label: 'Sell',
        cls: 'type-sell',
        qty: fmtQty(t.quantity),
        price: fmtMoney(t.price, tx.asset_currency),
        fee: fmtMoney(t.fee, tx.asset_currency),
        total: fmtMoney(total, tx.asset_currency),
      };
    }
    if (t.kind === 'dividend') {
      const net = num(t.amount) - num(t.tax);
      return {
        label: 'Div',
        cls: 'type-dividend',
        qty: '—',
        price: fmtMoney(t.amount, tx.asset_currency),
        fee: fmtMoney(t.tax, tx.asset_currency),
        total: fmtMoney(net, tx.asset_currency, { signed: true }),
      };
    }
    return {
      label: 'Split',
      cls: 'type-split',
      qty: `${t.ratio}:1`,
      price: '—',
      fee: '—',
      total: '—',
    };
  }

  async function executeDelete(txId: string) {
    if (deletingId) return;
    deletingId = txId;
    try {
      await onDelete(txId);
    } finally {
      deletingId = null;
      if (confirmDeleteId === txId) confirmDeleteId = null;
    }
  }
</script>

<div class="view-scroll">
  <div class="pane-header ledger-bar">
    <div class="ledger-bar-left">
      <h1 class="ledger-page-title">Transaction ledger</h1>
      <span class="count-pill mono">{filtered.length}</span>
      <div class="search-field-wrap">
        <Icon name="search" size={13} class="search-field-icon" />
        <input
          class="input input-sm ledger-filter-input"
          placeholder="Filter ticker or notes…"
          bind:value={filterText}
          aria-label="Filter transactions by ticker or notes"
        />
      </div>
      <div class="mode-seg compact" role="group" aria-label="Filter by transaction type">
        {#each KIND_OPTIONS as opt (opt.id)}
          <button
            type="button"
            class="mode-seg-btn"
            class:active={filterKind === opt.id}
            onclick={() => (filterKind = opt.id)}
          >
            {opt.label}
          </button>
        {/each}
      </div>
    </div>
    <button type="button" class="btn btn-sm btn-ghost" onclick={onOpenTrade}>
      <Icon name="plus" size={13} />
      <span>Log trade</span>
    </button>
  </div>

  {#if error}
    <div style="padding:12px 16px 0">
      <div class="error-banner" style="display:flex;justify-content:space-between;align-items:center;gap:12px">
        <span>{error}</span>
        {#if onRetry}
          <button type="button" class="btn btn-xs" onclick={onRetry}>Retry</button>
        {/if}
      </div>
    </div>
  {/if}

  {#if loading && transactions.length === 0}
    <div class="empty-state">Loading transactions…</div>
  {:else if error && transactions.length === 0}
    <div class="empty-state">
      <h2 class="empty-title">Could not load transaction ledger</h2>
      <p class="empty-desc">Check the server connection and try again.</p>
      {#if onRetry}
        <button type="button" class="btn btn-primary" onclick={onRetry}>Retry</button>
      {/if}
    </div>
  {:else if filtered.length === 0}
    <div class="empty-state">
      <h2 class="empty-title">No matching transactions</h2>
      <p class="empty-desc">
        {transactions.length === 0
          ? 'Log your first trade to build an auditable portfolio history.'
          : 'Try clearing your ticker search or switching the type filter back to All.'}
      </p>
      {#if transactions.length === 0}
        <button type="button" class="btn btn-primary" onclick={onOpenTrade}>
          <Icon name="plus" size={13} />
          <span>Log first trade</span>
        </button>
      {/if}
    </div>
  {:else}
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Date</th>
            <th>Ticker</th>
            <th>Type</th>
            <th class="right">Qty</th>
            <th class="right">Price / Gross</th>
            <th class="right">Fee / Tax</th>
            <th class="right">Total</th>
            <th class="right">FX</th>
            <th>Notes</th>
            <th class="right"></th>
          </tr>
        </thead>
        <tbody>
          {#each filtered as tx (tx.id)}
            {@const r = formatRow(tx)}
            <tr>
              <td class="mono muted">{tx.date}</td>
              <td>
                <button
                  type="button"
                  class="ticker-link mono"
                  onclick={() => onOpenTickerById(tx.asset_id)}
                >
                  {tx.asset_ticker}
                </button>
              </td>
              <td><span class="type-badge {r.cls}">{r.label}</span></td>
              <td class="right mono">{r.qty}</td>
              <td class="right mono">{r.price}</td>
              <td class="right mono muted">{r.fee}</td>
              <td class="right mono">{r.total}</td>
              <td class="right mono muted">{tx.fx_rate ?? '—'}</td>
              <td class="muted tx-notes">{tx.notes ?? '—'}</td>
              <td class="right">
                {#if confirmDeleteId === tx.id}
                  <span class="inline-confirm">
                    <button
                      type="button"
                      class="btn btn-xs btn-danger"
                      disabled={deletingId === tx.id}
                      onclick={() => executeDelete(tx.id)}
                    >
                      {deletingId === tx.id ? 'Deleting…' : 'Delete'}
                    </button>
                    <button
                      type="button"
                      class="btn btn-xs"
                      disabled={deletingId === tx.id}
                      onclick={() => (confirmDeleteId = null)}
                    >
                      Cancel
                    </button>
                  </span>
                {:else}
                  <button
                    type="button"
                    class="icon-btn sm row-delete-btn"
                    title="Delete transaction"
                    aria-label="Delete transaction"
                    disabled={deletingId !== null}
                    onclick={() => (confirmDeleteId = tx.id)}
                  >
                    <Icon name="trash" size={13} />
                  </button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
