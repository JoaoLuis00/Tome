<script lang="ts">
  import { fmtMoney, fmtQty, num } from '../lib/format';
  import type { TransactionEntry } from '../lib/types';

  interface Props {
    transactions: TransactionEntry[];
    loading: boolean;
    initialFilter?: string;
    onDelete: (txId: string) => Promise<void>;
    onOpenTrade: () => void;
    onOpenTickerById: (assetId: string) => void;
  }

  let {
    transactions,
    loading,
    initialFilter = '',
    onDelete,
    onOpenTrade,
    onOpenTickerById,
  }: Props = $props();

  let filterText = $state('');
  let filterKind = $state<'all' | 'buy' | 'sell' | 'dividend' | 'split'>('all');

  $effect(() => {
    if (initialFilter) {
      filterText = initialFilter;
    }
  });

  function getKind(tx: TransactionEntry): 'buy' | 'sell' | 'dividend' | 'split' {
    if ('Buy' in tx.transaction_type) return 'buy';
    if ('Sell' in tx.transaction_type) return 'sell';
    if ('Dividend' in tx.transaction_type) return 'dividend';
    return 'split';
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
    if ('Buy' in t) {
      const total = num(t.Buy.quantity) * num(t.Buy.price) + num(t.Buy.fee);
      return {
        label: 'BUY',
        cls: 'type-buy',
        qty: fmtQty(t.Buy.quantity),
        price: fmtMoney(t.Buy.price, tx.asset_currency),
        fee: fmtMoney(t.Buy.fee, tx.asset_currency),
        total: fmtMoney(total, tx.asset_currency),
      };
    }
    if ('Sell' in t) {
      const total = num(t.Sell.quantity) * num(t.Sell.price) - num(t.Sell.fee);
      return {
        label: 'SELL',
        cls: 'type-sell',
        qty: fmtQty(t.Sell.quantity),
        price: fmtMoney(t.Sell.price, tx.asset_currency),
        fee: fmtMoney(t.Sell.fee, tx.asset_currency),
        total: fmtMoney(total, tx.asset_currency),
      };
    }
    if ('Dividend' in t) {
      const net = num(t.Dividend.amount) - num(t.Dividend.tax);
      return {
        label: 'DIV',
        cls: 'type-dividend',
        qty: '—',
        price: fmtMoney(t.Dividend.amount, tx.asset_currency),
        fee: fmtMoney(t.Dividend.tax, tx.asset_currency),
        total: fmtMoney(net, tx.asset_currency, { signed: true }),
      };
    }
    return {
      label: 'SPLIT',
      cls: 'type-split',
      qty: `${t.Split.ratio}:1`,
      price: '—',
      fee: '—',
      total: '—',
    };
  }
</script>

<div class="view-scroll">
  <div class="pane-header" style="height:46px;min-height:46px">
    <div style="display:flex;align-items:center;gap:12px">
      <span class="micro-label">Transaction Ledger ({filtered.length})</span>
      <input
        class="input"
        style="width:210px;height:30px;font-size:13px"
        placeholder="Filter ticker or notes…"
        bind:value={filterText}
      />
      <div class="tf-group">
        {#each ['all', 'buy', 'sell', 'dividend', 'split'] as k (k)}
          <button
            class="tf-btn"
            style="text-transform:uppercase"
            class:active={filterKind === k}
            onclick={() => (filterKind = k as typeof filterKind)}
          >
            {k}
          </button>
        {/each}
      </div>
    </div>
    <button class="btn btn-primary" onclick={onOpenTrade}>+ Log Trade</button>
  </div>

  {#if loading && transactions.length === 0}
    <div class="empty-state mono">Loading transactions…</div>
  {:else if filtered.length === 0}
    <div class="empty-state">
      <span>No transactions match the current filter.</span>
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
                  class="btn"
                  style="border:none;padding:0;height:auto;font-weight:600;color:var(--fg)"
                  onclick={() => onOpenTickerById(tx.asset_id)}
                >
                  <span class="mono">{tx.asset_ticker}</span>
                </button>
              </td>
              <td><span class="type-badge mono {r.cls}">{r.label}</span></td>
              <td class="right mono">{r.qty}</td>
              <td class="right mono">{r.price}</td>
              <td class="right mono muted">{r.fee}</td>
              <td class="right mono">{r.total}</td>
              <td class="right mono muted">{tx.fx_rate ?? '—'}</td>
              <td class="muted" style="max-width:220px;overflow:hidden;text-overflow:ellipsis">
                {tx.notes ?? '—'}
              </td>
              <td class="right">
                <button
                  class="icon-btn sm"
                  title="Delete transaction"
                  onclick={() => onDelete(tx.id)}
                >
                  ✕
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>
