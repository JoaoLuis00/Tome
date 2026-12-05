<script lang="ts">
  import { tick } from 'svelte';
  import { api } from '../lib/api';
  import type { Currency, Portfolio } from '../lib/types';
  import Icon from './Icon.svelte';

  interface Props {
    portfolios: Portfolio[];
    activePortfolioId: string | null;
    onClose: () => void;
    onCreated: (portfolio: Portfolio) => Promise<void>;
    onRenamed: (portfolio: Portfolio) => void;
    onDeleted: (id: string) => Promise<void>;
  }

  let { portfolios, activePortfolioId, onClose, onCreated, onRenamed, onDeleted }: Props = $props();

  const CURRENCIES: Currency[] = ['USD', 'EUR', 'GBP', 'CHF', 'JPY'];

  let name = $state('');
  let currency = $state<Currency>('USD');
  let busyAction = $state<'create' | 'rename' | 'delete' | null>(null);
  const busy = $derived(busyAction !== null);
  let error = $state<string | null>(null);
  let confirmDeleteId = $state<string | null>(null);
  let editingId = $state<string | null>(null);
  let editName = $state('');
  let editInputEl = $state<HTMLInputElement | null>(null);

  async function handleCreate(e: SubmitEvent) {
    e.preventDefault();
    error = null;
    const trimmed = name.trim();
    if (!trimmed) {
      error = 'Portfolio name is required.';
      return;
    }
    busyAction = 'create';
    try {
      const created = await api.createPortfolio(trimmed, currency);
      name = '';
      await onCreated(created);
      onClose();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to create portfolio';
    } finally {
      busyAction = null;
    }
  }

  async function startRename(p: Portfolio) {
    error = null;
    confirmDeleteId = null;
    editingId = p.id;
    editName = p.name;
    await tick();
    editInputEl?.focus();
    editInputEl?.select();
  }

  function cancelRename() {
    editingId = null;
    editName = '';
  }

  async function submitRename(p: Portfolio) {
    error = null;
    const trimmed = editName.trim();
    if (!trimmed) {
      error = 'Portfolio name cannot be empty.';
      return;
    }
    if (trimmed === p.name) {
      cancelRename();
      return;
    }
    busyAction = 'rename';
    try {
      const updated = await api.renamePortfolio(p.id, trimmed);
      onRenamed(updated);
      cancelRename();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to rename portfolio';
    } finally {
      busyAction = null;
    }
  }

  async function executeDelete(p: Portfolio) {
    if (portfolios.length <= 1) return;
    error = null;
    busyAction = 'delete';
    try {
      await api.deletePortfolio(p.id);
      await onDeleted(p.id);
      confirmDeleteId = null;
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to delete portfolio';
    } finally {
      busyAction = null;
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      if (editingId) {
        e.preventDefault();
        cancelRename();
        return;
      }
      if (confirmDeleteId) {
        e.preventDefault();
        confirmDeleteId = null;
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
    aria-label="Manage portfolios"
    onclick={(e) => e.stopPropagation()}
  >
    <div class="modal-head">
      <span class="pane-title">Portfolios</span>
      <button type="button" class="icon-btn sm" onclick={onClose} aria-label="Close modal">
        <Icon name="close" size={14} />
      </button>
    </div>

    <div class="modal-body">
      {#if error}
        <div class="error-banner">{error}</div>
      {/if}

      <form onsubmit={handleCreate} style="display:flex;flex-direction:column;gap:12px">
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
            <span>{busyAction === 'create' ? 'Creating…' : 'Create portfolio'}</span>
          </button>
        </div>
      </form>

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
              style="display:flex;align-items:center;justify-content:space-between;gap:8px;padding:8px 11px;border-bottom:1px solid var(--border-subtle)"
            >
              {#if editingId === p.id}
                <form
                  onsubmit={(e) => {
                    e.preventDefault();
                    void submitRename(p);
                  }}
                  style="display:flex;align-items:center;gap:6px;flex:1"
                >
                  <input
                    bind:this={editInputEl}
                    class="input input-sm"
                    bind:value={editName}
                    aria-label="Rename portfolio"
                    disabled={busy}
                  />
                  <button type="submit" class="btn btn-xs btn-primary" disabled={busy}>
                    Save
                  </button>
                  <button type="button" class="btn btn-xs" disabled={busy} onclick={cancelRename}>
                    Cancel
                  </button>
                </form>
              {:else}
                <div style="display:flex;align-items:center;gap:8px;min-width:0">
                  <span
                    style="font-weight:{p.id === activePortfolioId ? '600' : '400'};overflow:hidden;text-overflow:ellipsis;white-space:nowrap"
                  >
                    {p.name}
                  </span>
                  <span class="ccy-tag mono">{p.base_currency}</span>
                </div>
                <div style="display:flex;align-items:center;gap:5px;flex-shrink:0">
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
                      class="btn btn-xs"
                      disabled={busy}
                      onclick={() => startRename(p)}
                    >
                      Rename
                    </button>
                    {#if portfolios.length > 1}
                      <button
                        type="button"
                        class="btn btn-xs btn-danger"
                        disabled={busy}
                        onclick={() => {
                          editingId = null;
                          confirmDeleteId = p.id;
                        }}
                      >
                        Delete
                      </button>
                    {:else}
                      <span class="dim" style="font-size:11.5px;padding:0 4px">Primary</span>
                    {/if}
                  {/if}
                </div>
              {/if}
            </div>
          {/each}
        </div>
      </div>
    </div>

    <div class="modal-foot">
      <button type="button" class="btn" onclick={onClose}>Done</button>
    </div>
  </div>
</div>
