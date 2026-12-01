<script lang="ts">
  import { api } from '../lib/api';
  import type { Currency, Portfolio } from '../lib/types';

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

  async function handleDelete(p: Portfolio) {
    if (portfolios.length <= 1) return;
    if (!confirm(`Delete portfolio "${p.name}" and all of its transactions?`)) return;
    error = null;
    busy = true;
    try {
      await api.deletePortfolio(p.id);
      await onDeleted(p.id);
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to delete portfolio';
    } finally {
      busy = false;
    }
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="modal-backdrop" onclick={onClose}>
  <div class="modal" onclick={(e) => e.stopPropagation()}>
    <div class="modal-head">
      <span class="micro-label">Portfolios</span>
      <button class="icon-btn sm" onclick={onClose}>✕</button>
    </div>

    <form onsubmit={handleCreate}>
      <div class="modal-body">
        {#if error}
          <div class="error-banner">{error}</div>
        {/if}

        <div class="field-row">
          <div class="field">
            <label for="pf-name">New Portfolio Name</label>
            <input
              id="pf-name"
              class="input"
              bind:value={name}
              placeholder="e.g. EU ETFs, Biotech"
            />
          </div>
          <div class="field">
            <label for="pf-ccy">Base Currency</label>
            <select id="pf-ccy" class="input mono" bind:value={currency}>
              {#each CURRENCIES as c (c)}
                <option value={c}>{c}</option>
              {/each}
            </select>
          </div>
        </div>

        <div style="display:flex;justify-content:flex-end">
          <button type="submit" class="btn btn-primary" disabled={busy}>
            {busy ? 'Creating…' : '+ Create Portfolio'}
          </button>
        </div>

        <div style="border-top:1px solid var(--border);padding-top:10px">
          <span class="micro-label">Existing Portfolios ({portfolios.length})</span>
          <div style="margin-top:8px;display:flex;flex-direction:column;border:1px solid var(--border)">
            {#each portfolios as p (p.id)}
              <div
                style="display:flex;align-items:center;justify-content:space-between;padding:7px 10px;border-bottom:1px solid var(--border)"
              >
                <div style="display:flex;align-items:center;gap:8px">
                  <span style="font-weight:{p.id === activePortfolioId ? '600' : '400'}">
                    {p.name}
                  </span>
                  <span class="ccy-tag mono">{p.base_currency}</span>
                </div>
                {#if portfolios.length > 1}
                  <button
                    type="button"
                    class="btn btn-danger"
                    style="height:22px;font-size:11px"
                    disabled={busy}
                    onclick={() => handleDelete(p)}
                  >
                    Delete
                  </button>
                {:else}
                  <span class="dim" style="font-size:11px">Primary</span>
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
