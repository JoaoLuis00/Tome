<script lang="ts">
  import { api } from '../lib/api';
  import type { Currency, Portfolio } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    portfolios: Portfolio[];
    activePortfolioId: string | null;
    onClose: () => void;
    onCreated: (portfolio: Portfolio) => Promise<void>;
    onDeleted: (id: string) => Promise<void>;
  }

  let { portfolios, activePortfolioId, onClose, onCreated, onDeleted }: Props = $props();

  const CURRENCIES: Currency[] = ['USD', 'EUR', 'GBP', 'CHF', 'JPY'];

  let name = $state('');
  let currency = $state<Currency>('USD');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let confirmDeleteId = $state<string | null>(null);

  async function handleCreate(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    const trimmed = name.trim();
    if (!trimmed) {
      error = 'Portfolio name is required.';
      return;
    }
    busy = true;
    try {
      const created = await api.createPortfolio(trimmed, currency);
      name = '';
      await onCreated(created);
      onClose();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to create portfolio';
    } finally {
      busy = false;
    }
  }

  async function executeDelete(p: Portfolio) {
    if (portfolios.length <= 1) return;
    error = null;
    busy = true;
    try {
      await api.deletePortfolio(p.id);
      await onDeleted(p.id);
      confirmDeleteId = null;
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to delete portfolio';
    } finally {
      busy = false;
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
    aria-label="Manage portfolios"
    onclick={(e) => e.stopPropagation()}
  >
    <div class="modal-head">
      <span class="pane-title">Portfolios</span>
      <button type="button" class="icon-btn sm" onclick={onClose} aria-label="Close modal">
        <Icon name="close" size={14} />
      </button>
    </div>

    <form onsubmit={handleCreate}>
      <div class="modal-body">
        {#if error}
          <div class="error-banner">{error}</div>
        {/if}

        <div class="field-row">
          <div class="field">
            <label for="pf-name">New portfolio name</label>
            <input
              id="pf-name"
              class="input"
              bind:value={name}
              placeholder="e.g. EU ETFs, Biotech"
            />
          </div>
          <div class="field">
            <label for="pf-ccy">Base currency</label>
            <select id="pf-ccy" class="input mono" bind:value={currency}>
              {#each CURRENCIES as c (c)}
                <option value={c}>{c}</option>
              {/each}
            </select>
          </div>
        </div>

        <div style="display:flex;justify-content:flex-end">
          <button type="submit" class="btn btn-primary" disabled={busy}>
            <Icon name="plus" size={13} />
            <span>{busy ? 'Creating…' : 'Create portfolio'}</span>
          </button>
        </div>

        <div style="border-top:1px solid var(--border);padding-top:12px">
          <div class="pane-head-left" style="margin-bottom:8px">
            <span class="micro-label">Existing portfolios</span>
            <span class="count-pill mono">{portfolios.length}</span>
          </div>
          <div
            style="display:flex;flex-direction:column;border:1px solid var(--border);border-radius:var(--radius-sm);overflow:hidden"
          >
            {#each portfolios as p (p.id)}
              <div
                style="display:flex;align-items:center;justify-content:space-between;padding:8px 11px;border-bottom:1px solid var(--border-subtle)"
              >
                <div style="display:flex;align-items:center;gap:8px">
                  <span style="font-weight:{p.id === activePortfolioId ? '600' : '400'}">
                    {p.name}
                  </span>
                  <span class="ccy-tag mono">{p.base_currency}</span>
                </div>
                {#if portfolios.length > 1}
                  {#if confirmDeleteId === p.id}
                    <span class="inline-confirm">
                      <button
                        type="button"
                        class="btn btn-xs btn-danger"
                        disabled={busy}
                        onclick={() => executeDelete(p)}
                      >
                        Confirm delete
                      </button>
                      <button
                        type="button"
                        class="btn btn-xs"
                        disabled={busy}
                        onclick={() => (confirmDeleteId = null)}
                      >
                        Cancel
                      </button>
                    </span>
                  {:else}
                    <button
                      type="button"
                      class="btn btn-xs btn-danger"
                      disabled={busy}
                      onclick={() => (confirmDeleteId = p.id)}
                    >
                      Delete
                    </button>
                  {/if}
                {:else}
                  <span class="dim" style="font-size:12px">Primary</span>
                {/if}
              </div>
            {/each}
          </div>
        </div>
      </div>

      <div class="modal-foot">
        <button type="button" class="btn" onclick={onClose}>Done</button>
      </div>
    </form>
  </div>
</div>
