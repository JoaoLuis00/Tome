<script lang="ts">
  import { api } from '../lib/api';
  import { todayIso } from '../lib/format';
  import type { CreateTransactionPayload, SearchResult } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    portfolioId: string;
    portfolioName: string;
    initialSymbol?: string;
    initialKind?: 'buy' | 'sell' | 'dividend' | 'split';
    initialPrice?: string;
    onClose: () => void;
    onSaved: () => Promise<void>;
  }

  let {
    portfolioId,
    portfolioName,
    initialSymbol = '',
    initialKind = 'buy',
    initialPrice = '',
    onClose,
    onSaved,
  }: Props = $props();

  // Intentionally seeded from initial props when the modal mounts.
  let kind = $state<'buy' | 'sell' | 'dividend' | 'split'>('buy');
  let symbol = $state('');
  let quantity = $state('');
  let price = $state('');
  let fee = $state('0');
  let amount = $state('');
  let tax = $state('0');
  let ratio = $state('');
  let fxRate = $state('');
  let date = $state(todayIso());
  let notes = $state('');

  $effect(() => {
    kind = initialKind;
    symbol = initialSymbol;
    price = initialPrice;
  });

  let searchResults = $state<SearchResult[]>([]);
  let showSuggest = $state(false);
  let submitting = $state(false);
  let error = $state<string | null>(null);
  let timer: ReturnType<typeof setTimeout> | null = null;

  function onSymbolInput(val: string) {
    symbol = val;
    if (timer) clearTimeout(timer);
    const trimmed = val.trim();
    if (!trimmed) {
      searchResults = [];
      showSuggest = false;
      return;
    }
    timer = setTimeout(async () => {
      try {
        searchResults = await api.searchAssets(trimmed, 6);
        showSuggest = searchResults.length > 0;
      } catch {
        searchResults = [];
        showSuggest = false;
      }
    }, 220);
  }

  function pickResult(r: SearchResult) {
    symbol = r.symbol;
    showSuggest = false;
    searchResults = [];
  }

  async function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    const sym = symbol.trim().toUpperCase();
    if (!sym) {
      error = 'Ticker symbol is required.';
      return;
    }

    let payload: CreateTransactionPayload;
    const base = {
      symbol: sym,
      date: date || undefined,
      fx_rate: fxRate.trim() || undefined,
      notes: notes.trim() || undefined,
    };

    if (kind === 'buy' || kind === 'sell') {
      if (!quantity.trim() || !price.trim()) {
        error = 'Quantity and price are required.';
        return;
      }
      payload = {
        ...base,
        kind,
        quantity: quantity.trim(),
        price: price.trim(),
        fee: fee.trim() || '0',
      };
    } else if (kind === 'dividend') {
      if (!amount.trim()) {
        error = 'Gross dividend amount is required.';
        return;
      }
      payload = {
        ...base,
        kind: 'dividend',
        amount: amount.trim(),
        tax: tax.trim() || '0',
      };
    } else {
      if (!ratio.trim()) {
        error = 'Split ratio is required (e.g. 4 for 4-for-1).';
        return;
      }
      payload = {
        symbol: sym,
        date: date || undefined,
        notes: notes.trim() || undefined,
        kind: 'split',
        ratio: ratio.trim(),
      };
    }

    submitting = true;
    try {
      await api.createTransaction(portfolioId, payload);
      await onSaved();
      onClose();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to save transaction';
    } finally {
      submitting = false;
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') onClose();
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-backdrop" onclick={onClose}>
  <div
    class="modal"
    role="dialog"
    tabindex="-1"
    aria-modal="true"
    aria-label="Log transaction"
    onclick={(e) => e.stopPropagation()}
  >
    <div class="modal-head">
      <div class="pane-head-left">
        <span class="pane-title">Log transaction</span>
        <span class="ccy-tag">{portfolioName}</span>
      </div>
      <button type="button" class="icon-btn sm" onclick={onClose} aria-label="Close modal">
        <Icon name="close" size={14} />
      </button>
    </div>

    <form onsubmit={handleSubmit}>
      <div class="modal-body">
        <div class="seg-tabs">
          {#each ['buy', 'sell', 'dividend', 'split'] as k (k)}
            <button
              type="button"
              class="seg-tab"
              style="text-transform:capitalize"
              class:active={kind === k}
              onclick={() => (kind = k as typeof kind)}
            >
              {k}
            </button>
          {/each}
        </div>

        {#if error}
          <div class="error-banner">{error}</div>
        {/if}

        <div class="field" style="position:relative">
          <label for="tx-symbol">Ticker / Yahoo Symbol</label>
          <input
            id="tx-symbol"
            class="input mono"
            value={symbol}
            oninput={(e) => onSymbolInput((e.currentTarget as HTMLInputElement).value)}
            placeholder="e.g. AAPL, NVDA, VWCE.DE"
            autocomplete="off"
          />
          {#if showSuggest}
            <div class="search-dropdown" style="min-width:100%">
              {#each searchResults as r (r.symbol)}
                <button
                  type="button"
                  class="search-item"
                  style="width:100%;border:none;border-bottom:1px solid var(--border);background:transparent;text-align:left"
                  onclick={() => pickResult(r)}
                >
                  <div class="search-item-main">
                    <span class="search-item-sym mono">{r.symbol}</span>
                    <span class="search-item-name">{r.name}</span>
                  </div>
                  <span class="ccy-tag mono">{r.exchange}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>

        {#if kind === 'buy' || kind === 'sell'}
          <div class="field-row">
            <div class="field">
              <label for="tx-qty">Shares</label>
              <input
                id="tx-qty"
                class="input mono"
                inputmode="decimal"
                bind:value={quantity}
                placeholder="10"
              />
            </div>
            <div class="field">
              <label for="tx-price">Price (Asset Currency)</label>
              <input
                id="tx-price"
                class="input mono"
                inputmode="decimal"
                bind:value={price}
                placeholder="228.45"
              />
            </div>
          </div>

          <div class="field-row">
            <div class="field">
              <label for="tx-fee">Fee</label>
              <input
                id="tx-fee"
                class="input mono"
                inputmode="decimal"
                bind:value={fee}
                placeholder="0"
              />
            </div>
            <div class="field">
              <label for="tx-date">Date</label>
              <input id="tx-date" class="input mono" type="date" bind:value={date} />
            </div>
          </div>
        {:else if kind === 'dividend'}
          <div class="field-row">
            <div class="field">
              <label for="tx-amt">Gross Amount</label>
              <input
                id="tx-amt"
                class="input mono"
                inputmode="decimal"
                bind:value={amount}
                placeholder="45.00"
              />
            </div>
            <div class="field">
              <label for="tx-tax">Withholding Tax</label>
              <input
                id="tx-tax"
                class="input mono"
                inputmode="decimal"
                bind:value={tax}
                placeholder="6.75"
              />
            </div>
          </div>
          <div class="field">
            <label for="tx-date-div">Date</label>
            <input id="tx-date-div" class="input mono" type="date" bind:value={date} />
          </div>
        {:else}
          <div class="field-row">
            <div class="field">
              <label for="tx-ratio">Split Ratio (e.g. 4 or 0.5)</label>
              <input
                id="tx-ratio"
                class="input mono"
                inputmode="decimal"
                bind:value={ratio}
                placeholder="4"
              />
            </div>
            <div class="field">
              <label for="tx-date-sp">Date</label>
              <input id="tx-date-sp" class="input mono" type="date" bind:value={date} />
            </div>
          </div>
        {/if}

        {#if kind !== 'split'}
          <div class="field-row">
            <div class="field">
              <label for="tx-fx">FX Rate to Base (Optional)</label>
              <input
                id="tx-fx"
                class="input mono"
                inputmode="decimal"
                bind:value={fxRate}
                placeholder="Auto spot FX"
              />
            </div>
            <div class="field">
              <label for="tx-notes">Notes (Optional)</label>
              <input id="tx-notes" class="input" bind:value={notes} placeholder="Entry thesis…" />
            </div>
          </div>
        {:else}
          <div class="field">
            <label for="tx-notes-sp">Notes (Optional)</label>
            <input id="tx-notes-sp" class="input" bind:value={notes} placeholder="4-for-1 split" />
          </div>
        {/if}
      </div>

      <div class="modal-foot">
        <button type="button" class="btn" onclick={onClose}>Cancel</button>
        <button type="submit" class="btn btn-primary" disabled={submitting}>
          {submitting
            ? 'Saving…'
            : kind === 'buy'
              ? 'Log buy'
              : kind === 'sell'
                ? 'Log sell'
                : kind === 'dividend'
                  ? 'Log dividend'
                  : 'Log split'}
        </button>
      </div>
    </form>
  </div>
</div>
