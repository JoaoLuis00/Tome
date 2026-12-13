<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api';
  import { forensicsApi } from '../lib/forensicsApi';
  import type { TradeMoaOverlapCheck } from '../lib/forensicsTypes';
  import { assetSymbol, fmtMoney, fmtQty, num, todayIso } from '../lib/format';
  import type {
    CreateTransactionPayload,
    SearchResult,
    SnapshotPositionEntry,
  } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    portfolioId: string;
    portfolioName: string;
    positions?: SnapshotPositionEntry[];
    initialSymbol?: string;
    initialKind?: 'buy' | 'sell' | 'dividend' | 'split';
    initialPrice?: string;
    onClose: () => void;
    onSaved: () => Promise<void>;
  }

  let {
    portfolioId,
    portfolioName,
    positions = [],
    initialSymbol = '',
    initialKind = 'buy',
    initialPrice = '',
    onClose,
    onSaved,
  }: Props = $props();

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

  let symbolInputEl = $state<HTMLInputElement | null>(null);
  let qtyInputEl = $state<HTMLInputElement | null>(null);

  $effect(() => {
    kind = initialKind;
    symbol = initialSymbol;
    price = initialPrice;
  });

  onMount(() => {
    if (initialSymbol && (initialKind === 'buy' || initialKind === 'sell')) {
      qtyInputEl?.focus();
    } else {
      symbolInputEl?.focus();
    }
  });

  let searchResults = $state<SearchResult[]>([]);
  let showSuggest = $state(false);
  let submitting = $state(false);
  let error = $state<string | null>(null);
  let symbolFieldEl = $state<HTMLDivElement | null>(null);
  let timer: ReturnType<typeof setTimeout> | null = null;
  let searchSeq = 0;

  let moaOverlap = $state<TradeMoaOverlapCheck | null>(null);
  let moaCheckSeq = 0;

  $effect(() => {
    const pid = portfolioId;
    const k = kind;
    const sym = symbol.trim().toUpperCase();
    const q = parseFloat(quantity);
    const p = parseFloat(price);
    const assetId = heldMatch?.asset.id;

    if (k !== 'buy' || !pid || !sym || !Number.isFinite(q) || !Number.isFinite(p) || q <= 0 || p <= 0) {
      moaOverlap = null;
      return;
    }

    const notional = (q * p).toFixed(2);
    const seq = ++moaCheckSeq;
    const handle = setTimeout(() => {
      void forensicsApi
        .checkTradeMoaOverlap(pid, {
          ...(assetId ? { asset_id: assetId } : {}),
          symbol: sym,
          notional_usd: notional,
        })
        .then((res) => {
          if (seq === moaCheckSeq) moaOverlap = res;
        })
        .catch(() => {
          if (seq === moaCheckSeq) moaOverlap = null;
        });
    }, 300);

    return () => {
      clearTimeout(handle);
    };
  });

  function dismissSuggest() {
    searchSeq += 1;
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    showSuggest = false;
  }

  $effect(() => {
    return () => {
      searchSeq += 1;
      if (timer) clearTimeout(timer);
    };
  });

  const heldMatch = $derived.by(() => {
    const sym = symbol.trim().toUpperCase();
    if (!sym) return null;
    return (
      positions.find(
        (p) =>
          assetSymbol(p.asset).toUpperCase() === sym || p.asset.ticker.toUpperCase() === sym,
      ) ?? null
    );
  });

  const liveSummary = $derived.by(() => {
    const ccy = heldMatch?.asset.currency;
    if (kind === 'buy' || kind === 'sell') {
      const q = parseFloat(quantity);
      const p = parseFloat(price);
      const f = parseFloat(fee) || 0;
      if (!Number.isFinite(q) || !Number.isFinite(p) || q <= 0 || p < 0) return null;
      const total = kind === 'buy' ? q * p + f : q * p - f;
      return {
        label: kind === 'buy' ? 'Estimated cost' : 'Estimated proceeds',
        value: ccy ? fmtMoney(total, ccy) : total.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 }),
      };
    }
    if (kind === 'dividend') {
      const a = parseFloat(amount);
      const t = parseFloat(tax) || 0;
      if (!Number.isFinite(a) || a <= 0) return null;
      const net = a - t;
      return {
        label: 'Net dividend',
        value: ccy ? fmtMoney(net, ccy) : net.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 }),
      };
    }
    return null;
  });

  function switchKind(next: 'buy' | 'sell' | 'dividend' | 'split') {
    kind = next;
    error = null;
    dismissSuggest();
  }

  function onSymbolInput(val: string) {
    symbol = val;
    searchSeq += 1;
    const seq = searchSeq;
    if (timer) clearTimeout(timer);
    const trimmed = val.trim();
    if (!trimmed) {
      searchResults = [];
      showSuggest = false;
      return;
    }
    timer = setTimeout(async () => {
      try {
        const res = await api.searchAssets(trimmed, 6);
        if (seq !== searchSeq) return;
        searchResults = res;
        showSuggest = searchResults.length > 0;
      } catch {
        if (seq !== searchSeq) return;
        searchResults = [];
        showSuggest = false;
      }
    }, 220);
  }

  function pickResult(r: SearchResult) {
    symbol = r.symbol;
    dismissSuggest();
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
    if (e.key === 'Escape') {
      if (showSuggest) {
        e.preventDefault();
        showSuggest = false;
        return;
      }
      onClose();
    }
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
              onclick={() => switchKind(k as typeof kind)}
            >
              {k}
            </button>
          {/each}
        </div>

        {#if error}
          <div class="error-banner">{error}</div>
        {/if}

        <div
          class="field"
          style="position:relative"
          bind:this={symbolFieldEl}
          onfocusout={(e) => {
            if (!symbolFieldEl?.contains(e.relatedTarget as Node | null)) {
              dismissSuggest();
            }
          }}
        >
          <label for="tx-symbol">Ticker / Yahoo symbol</label>
          <input
            bind:this={symbolInputEl}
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
                  style="width:100%;border:none;border-bottom:1px solid var(--border-subtle);background:transparent;text-align:left"
                  onmousedown={(e) => e.preventDefault()}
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
              <div class="field-label-row">
                <label for="tx-qty">Shares</label>
                {#if kind === 'sell' && heldMatch}
                  <span class="held-helper mono">
                    Held {fmtQty(heldMatch.valuation.position.quantity)}
                    <button
                      type="button"
                      class="max-btn"
                      onclick={() => (quantity = heldMatch.valuation.position.quantity)}
                    >
                      Max
                    </button>
                  </span>
                {/if}
              </div>
              <input
                bind:this={qtyInputEl}
                id="tx-qty"
                class="input mono"
                inputmode="decimal"
                bind:value={quantity}
                placeholder="10"
              />
            </div>
            <div class="field">
              <label for="tx-price">
                Price {heldMatch ? `(${heldMatch.asset.currency})` : '(asset currency)'}
              </label>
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
              <label for="tx-amt">Gross amount</label>
              <input
                id="tx-amt"
                class="input mono"
                inputmode="decimal"
                bind:value={amount}
                placeholder="45.00"
              />
            </div>
            <div class="field">
              <label for="tx-tax">Withholding tax</label>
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
              <label for="tx-ratio">Split ratio (e.g. 4 or 0.5)</label>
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
              <label for="tx-fx">FX rate to base (optional)</label>
              <input
                id="tx-fx"
                class="input mono"
                inputmode="decimal"
                bind:value={fxRate}
                placeholder="Auto spot FX"
              />
            </div>
            <div class="field">
              <label for="tx-notes">Notes (optional)</label>
              <input id="tx-notes" class="input" bind:value={notes} placeholder="Entry thesis…" />
            </div>
          </div>
        {:else}
          <div class="field">
            <label for="tx-notes-sp">Notes (optional)</label>
            <input id="tx-notes-sp" class="input" bind:value={notes} placeholder="4-for-1 split" />
          </div>
        {/if}

        {#if liveSummary}
          <div class="trade-summary-bar">
            <span class="muted">{liveSummary.label}</span>
            <strong class="mono">{liveSummary.value}</strong>
          </div>
        {/if}

        {#if kind === 'buy' && moaOverlap?.has_warning}
          <div class="trade-moa-strip" role="status">
            <div class="trade-moa-strip-main">
              <span class="trade-moa-strip-label">MoA overlap</span>
              <span>
                {#if moaOverlap.overlapping_targets.length > 0}
                  {moaOverlap.overlapping_targets.join(', ')}
                {:else if moaOverlap.overlapping_pathways.length > 0}
                  {moaOverlap.overlapping_pathways.join(', ')}
                {:else}
                  {moaOverlap.warning_summary || 'Shared biological exposure'}
                {/if}
              </span>
            </div>
            <span class="trade-moa-strip-metric">
              {#if moaOverlap.projected_target_nav_pct}
                → {moaOverlap.projected_target_nav_pct}% NAV
              {:else}
                +{moaOverlap.proposed_weight_pct}% wt
              {/if}
              {#if moaOverlap.projected_effective_bets}
                · N_eff {moaOverlap.projected_effective_bets}
              {/if}
            </span>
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
