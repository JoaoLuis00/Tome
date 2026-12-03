<script lang="ts">
  import { onMount } from 'svelte';
  import { researchApi } from '../lib/researchApi';
  import type { AppSettings } from '../lib/researchTypes';

  interface Props {
    onClose: () => void;
    onSaved: () => void;
  }

  let { onClose, onSaved }: Props = $props();

  let loading = $state(true);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let settings = $state<AppSettings | null>(null);

  let secUserAgent = $state('');
  let openfigiKey = $state('');

  onMount(async () => {
    try {
      const loaded = await researchApi.getSettings();
      settings = loaded;
      secUserAgent = loaded.sec_user_agent.value;
      openfigiKey = loaded.openfigi_api_key.value;
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to load settings';
    } finally {
      loading = false;
    }
  });

  async function handleSubmit(e: Event) {
    e.preventDefault();
    saving = true;
    error = null;
    try {
      const payload: { sec_user_agent?: string; openfigi_api_key?: string } = {};
      if (!settings?.sec_user_agent.env_override) {
        payload.sec_user_agent = secUserAgent;
      }
      if (!settings?.openfigi_api_key.env_override) {
        payload.openfigi_api_key = openfigiKey;
      }
      const updated = await researchApi.saveSettings(payload);
      settings = updated;
      secUserAgent = updated.sec_user_agent.value;
      openfigiKey = updated.openfigi_api_key.value;
      onSaved();
      onClose();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to save settings';
    } finally {
      saving = false;
    }
  }
</script>

<div
  class="modal-backdrop"
  role="presentation"
  onclick={(e) => e.target === e.currentTarget && onClose()}
>
  <div class="modal" role="dialog" aria-modal="true" aria-label="Research Settings">
    <div class="modal-head">
      <strong>Settings</strong>
      <button class="icon-btn sm" onclick={onClose} aria-label="Close">×</button>
    </div>

    <form onsubmit={handleSubmit}>
      <div class="modal-body" style="display:flex;flex-direction:column;gap:14px">
        {#if loading}
          <div class="muted" style="font-size:13px">Loading settings…</div>
        {:else}
          {#if error}
            <div class="form-error">{error}</div>
          {/if}

          <div class="res-field">
            <div style="display:flex;align-items:center;justify-content:space-between;gap:8px">
              <label for="sec-ua">SEC EDGAR User-Agent</label>
              {#if settings?.sec_user_agent.env_override}
                <span class="env-badge" title="Overridden by TOME_SEC_USER_AGENT">Env Override</span>
              {/if}
            </div>
            <input
              id="sec-ua"
              class="input"
              type="text"
              bind:value={secUserAgent}
              disabled={settings?.sec_user_agent.env_override || saving}
              placeholder="TomeResearch you@example.com"
            />
            <span class="field-hint">
              Required by SEC EDGAR for filings &amp; XBRL sync (Milestone 6B). Can also be set via
              <code class="mono">TOME_SEC_USER_AGENT</code>.
            </span>
          </div>

          <div class="res-field">
            <div style="display:flex;align-items:center;justify-content:space-between;gap:8px">
              <label for="openfigi-key">OpenFIGI API Key (Optional)</label>
              {#if settings?.openfigi_api_key.env_override}
                <span class="env-badge" title="Overridden by TOME_OPENFIGI_API_KEY">Env Override</span>
              {/if}
            </div>
            <input
              id="openfigi-key"
              class="input mono"
              type="text"
              bind:value={openfigiKey}
              disabled={settings?.openfigi_api_key.env_override || saving}
              placeholder="Optional free key for higher 13F CUSIP batch limits"
            />
            <span class="field-hint">
              Stored masked (<code class="mono">****1234</code>). Leave unchanged to keep the saved
              key, or clear to remove. Env override: <code class="mono">TOME_OPENFIGI_API_KEY</code>.
            </span>
          </div>

          <div
            style="padding:10px 12px;border:1px dashed var(--border-strong);border-radius:4px;font-size:12px;color:var(--fg-muted)"
          >
            Alert policy matrix, weekly digest schedule, and push notification channels
            (ntfy, Discord, Telegram, Webhook) will plug in here in Milestone 6E.
          </div>
        {/if}
      </div>

      <div class="modal-foot">
        <button type="button" class="btn" onclick={onClose}>Cancel</button>
        <button type="submit" class="btn btn-primary" disabled={loading || saving}>
          {saving ? 'Saving…' : 'Save Settings'}
        </button>
      </div>
    </form>
  </div>
</div>
