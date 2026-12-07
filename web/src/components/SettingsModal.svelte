<script lang="ts">
  import { onMount } from 'svelte';
  import { researchApi } from '../lib/researchApi';
  import {
    ALERT_KIND_LABELS,
    type AlertDeliveryMode,
    type AlertPolicy,
    type AppSettings,
    type NotificationChannel,
    type NotificationChannelKind,
  } from '../lib/researchTypes';

  interface Props {
    onClose: () => void;
    onSaved: () => void;
    onToast?: (msg: string) => void;
  }

  let { onClose, onSaved, onToast }: Props = $props();

  let tab = $state<'sources' | 'alerts' | 'channels'>('sources');
  let loading = $state(true);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let settings = $state<AppSettings | null>(null);
  let policies = $state<AlertPolicy[]>([]);
  let channels = $state<NotificationChannel[]>([]);

  // Data Sources drafts
  let secUserAgent = $state('');
  let openfigiKey = $state('');
  let clearOpenfigi = $state(false);
  let prKeywords = $state('');

  // Poller & Schedule drafts
  let pollerEnabled = $state('true');
  let intradayMins = $state('20');
  let trialsHours = $state('12');
  let secAutoSyncEnabled = $state('true');
  let secHeldHours = $state('3');
  let secWatchHours = $state('24');
  let fundsAutoSyncEnabled = $state('true');
  let digestDay = $state('monday');
  let digestTime = $state('08:00');
  let digestTz = $state('UTC');
  let digestHorizon = $state('7');
  let catalystLeadDays = $state('7,1');
  let runwayWarnMonths = $state('12');
  let spikeHeldPct = $state('10');
  let spikeWatchPct = $state('15');

  // Add / Edit Channel form
  let showAddChannel = $state(false);
  let editingChannelId = $state<string | null>(null);
  let chName = $state('');
  let chKind = $state<NotificationChannelKind>('ntfy');
  let chNtfyServer = $state('https://ntfy.sh');
  let chNtfyTopic = $state('');
  let chNtfyToken = $state('');
  let chDiscordUrl = $state('');
  let chTgToken = $state('');
  let chTgChatId = $state('');
  let chWebhookUrl = $state('');
  let chWebhookHdrName = $state('');
  let chWebhookHdrVal = $state('');
  let savingChannel = $state(false);
  let testingChannelId = $state<string | null>(null);
  let busyChannelId = $state<string | null>(null);
  let sendingDigest = $state(false);

  const DELIVERY_MODES: { value: AlertDeliveryMode; label: string }[] = [
    { value: 'off', label: 'Off' },
    { value: 'in_app', label: 'In-App' },
    { value: 'weekly_digest', label: 'Weekly Digest' },
    { value: 'instant_push', label: 'Instant Push' },
  ];

  const WEEKDAYS = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday'];

  function validateSecUserAgentClient(raw: string): string | null {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    if (/[\x00-\x1F\x7F]/.test(trimmed)) {
      return 'SEC User-Agent must not contain control characters.';
    }
    if (!trimmed.includes('@') || !trimmed.includes('.')) {
      return "SEC EDGAR requires a contact email in User-Agent (e.g. 'TomeResearch you@example.com').";
    }
    return null;
  }

  const secUaError = $derived(
    settings?.sec_user_agent.env_override ? null : validateSecUserAgentClient(secUserAgent),
  );

  function hydrateSettings(loaded: AppSettings) {
    settings = loaded;
    secUserAgent = loaded.sec_user_agent.value;
    openfigiKey = '';
    clearOpenfigi = false;
    prKeywords = loaded.pr_keywords.value;
    pollerEnabled = loaded.poller_enabled.value;
    intradayMins = loaded.intraday_interval_minutes.value;
    trialsHours = loaded.trials_interval_hours.value;
    secAutoSyncEnabled = loaded.sec_auto_sync_enabled.value;
    secHeldHours = loaded.sec_held_interval_hours.value;
    secWatchHours = loaded.sec_watch_interval_hours.value;
    fundsAutoSyncEnabled = loaded.funds_auto_sync_enabled.value;
    digestDay = loaded.weekly_digest_day.value;
    digestTime = loaded.weekly_digest_time.value;
    digestTz = loaded.weekly_digest_timezone.value;
    digestHorizon = loaded.weekly_digest_horizon_days.value;
    catalystLeadDays = loaded.catalyst_lead_days.value;
    runwayWarnMonths = loaded.runway_warning_months.value;
    spikeHeldPct = loaded.price_spike_held_pct.value;
    spikeWatchPct = loaded.price_spike_watch_pct.value;
  }

  function asSettingStr(val: string | number | null | undefined): string {
    return val === null || val === undefined ? '' : String(val);
  }

  async function refreshChannelsQuietly() {
    try {
      channels = await researchApi.listNotificationChannels();
    } catch {
      // ignore secondary refresh error
    }
  }

  onMount(async () => {
    try {
      const [loadedSettings, polRes, chList] = await Promise.all([
        researchApi.getSettings(),
        researchApi.getAlertPolicies(),
        researchApi.listNotificationChannels(),
      ]);
      hydrateSettings(loadedSettings);
      policies = polRes.policies;
      channels = chList;
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to load settings';
    } finally {
      loading = false;
    }
  });

  async function handleSaveSettings(e: Event) {
    e.preventDefault();
    if (!settings || saving) return;
    if (secUaError) {
      tab = 'sources';
      error = secUaError;
      return;
    }
    saving = true;
    error = null;
    try {
      const payload: Partial<Record<keyof AppSettings, string>> = {};
      if (!settings.sec_user_agent.env_override) payload.sec_user_agent = asSettingStr(secUserAgent);
      if (!settings.openfigi_api_key.env_override) {
        if (clearOpenfigi) {
          payload.openfigi_api_key = '';
        } else if (openfigiKey.trim().length > 0) {
          payload.openfigi_api_key = openfigiKey.trim();
        }
      }
      if (!settings.pr_keywords.env_override) payload.pr_keywords = asSettingStr(prKeywords);
      if (!settings.poller_enabled.env_override) payload.poller_enabled = asSettingStr(pollerEnabled);
      if (!settings.intraday_interval_minutes.env_override)
        payload.intraday_interval_minutes = asSettingStr(intradayMins);
      if (!settings.trials_interval_hours.env_override)
        payload.trials_interval_hours = asSettingStr(trialsHours);
      if (!settings.sec_auto_sync_enabled.env_override)
        payload.sec_auto_sync_enabled = asSettingStr(secAutoSyncEnabled);
      if (!settings.sec_held_interval_hours.env_override)
        payload.sec_held_interval_hours = asSettingStr(secHeldHours);
      if (!settings.sec_watch_interval_hours.env_override)
        payload.sec_watch_interval_hours = asSettingStr(secWatchHours);
      if (!settings.funds_auto_sync_enabled.env_override)
        payload.funds_auto_sync_enabled = asSettingStr(fundsAutoSyncEnabled);
      if (!settings.weekly_digest_day.env_override)
        payload.weekly_digest_day = asSettingStr(digestDay);
      if (!settings.weekly_digest_time.env_override)
        payload.weekly_digest_time = asSettingStr(digestTime);
      if (!settings.weekly_digest_timezone.env_override)
        payload.weekly_digest_timezone = asSettingStr(digestTz);
      if (!settings.weekly_digest_horizon_days.env_override)
        payload.weekly_digest_horizon_days = asSettingStr(digestHorizon);
      if (!settings.catalyst_lead_days.env_override)
        payload.catalyst_lead_days = asSettingStr(catalystLeadDays);
      if (!settings.runway_warning_months.env_override)
        payload.runway_warning_months = asSettingStr(runwayWarnMonths);
      if (!settings.price_spike_held_pct.env_override)
        payload.price_spike_held_pct = asSettingStr(spikeHeldPct);
      if (!settings.price_spike_watch_pct.env_override)
        payload.price_spike_watch_pct = asSettingStr(spikeWatchPct);

      const [settingsRes, policiesRes] = await Promise.allSettled([
        researchApi.saveSettings(payload),
        researchApi.putAlertPolicies(policies),
      ]);

      const errs: string[] = [];
      if (settingsRes.status === 'fulfilled') {
        hydrateSettings(settingsRes.value);
      } else {
        errs.push(
          settingsRes.reason instanceof Error
            ? settingsRes.reason.message
            : 'Failed to save settings',
        );
      }
      if (policiesRes.status === 'fulfilled') {
        policies = policiesRes.value.policies;
      } else {
        errs.push(
          policiesRes.reason instanceof Error
            ? policiesRes.reason.message
            : 'Failed to save alert policies',
        );
      }

      if (errs.length > 0) {
        error = errs.join('; ');
        return;
      }
      onSaved();
      onClose();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to save settings';
    } finally {
      saving = false;
    }
  }

  function buildNewChannelConfigJson(): string {
    if (chKind === 'ntfy') {
      return JSON.stringify({
        server_url: chNtfyServer.trim() || null,
        topic: chNtfyTopic.trim(),
        token: chNtfyToken.trim() || null,
      });
    }
    if (chKind === 'discord') {
      return JSON.stringify({ webhook_url: chDiscordUrl.trim() });
    }
    if (chKind === 'telegram') {
      return JSON.stringify({ bot_token: chTgToken.trim(), chat_id: chTgChatId.trim() });
    }
    return JSON.stringify({
      url: chWebhookUrl.trim(),
      secret_header_name: chWebhookHdrName.trim() || null,
      secret_header_value: chWebhookHdrVal.trim() || null,
    });
  }

  function resetChannelForm() {
    editingChannelId = null;
    chName = '';
    chKind = 'ntfy';
    chNtfyServer = 'https://ntfy.sh';
    chNtfyTopic = '';
    chNtfyToken = '';
    chDiscordUrl = '';
    chTgToken = '';
    chTgChatId = '';
    chWebhookUrl = '';
    chWebhookHdrName = '';
    chWebhookHdrVal = '';
  }

  function startNewChannel() {
    if (showAddChannel && editingChannelId === null) {
      showAddChannel = false;
      resetChannelForm();
      return;
    }
    resetChannelForm();
    showAddChannel = true;
  }

  function startEditChannel(ch: NotificationChannel) {
    resetChannelForm();
    editingChannelId = ch.id;
    chName = ch.name;
    chKind = ch.kind;
    try {
      const cfg = JSON.parse(ch.config_json) as Record<string, unknown>;
      if (ch.kind === 'ntfy') {
        chNtfyServer = typeof cfg.server_url === 'string' && cfg.server_url ? cfg.server_url : 'https://ntfy.sh';
        chNtfyTopic = typeof cfg.topic === 'string' ? cfg.topic : '';
        chNtfyToken = typeof cfg.token === 'string' ? cfg.token : '';
      } else if (ch.kind === 'discord') {
        chDiscordUrl = typeof cfg.webhook_url === 'string' ? cfg.webhook_url : '';
      } else if (ch.kind === 'telegram') {
        chTgToken = typeof cfg.bot_token === 'string' ? cfg.bot_token : '';
        chTgChatId = typeof cfg.chat_id === 'string' ? cfg.chat_id : '';
      } else {
        chWebhookUrl = typeof cfg.url === 'string' ? cfg.url : '';
        chWebhookHdrName = typeof cfg.secret_header_name === 'string' ? cfg.secret_header_name : '';
        chWebhookHdrVal = typeof cfg.secret_header_value === 'string' ? cfg.secret_header_value : '';
      }
    } catch {
      // Leave form fields at defaults if stored JSON cannot be parsed
    }
    showAddChannel = true;
  }

  async function handleSaveChannel() {
    if (savingChannel) return;
    savingChannel = true;
    error = null;
    try {
      const config_json = buildNewChannelConfigJson();
      const name = chName.trim() || `${chKind.toUpperCase()} Channel`;
      if (editingChannelId) {
        const updated = await researchApi.updateNotificationChannel(editingChannelId, {
          name,
          config_json,
        });
        channels = channels.map((c) => (c.id === updated.id ? updated : c));
        showAddChannel = false;
        resetChannelForm();
        onToast?.(`Updated channel "${updated.name}"`);
      } else {
        const created = await researchApi.createNotificationChannel({
          name,
          kind: chKind,
          config_json,
          enabled: true,
        });
        channels = [...channels, created];
        showAddChannel = false;
        resetChannelForm();
        onToast?.(`Added channel "${created.name}"`);
      }
    } catch (err) {
      error =
        err instanceof Error
          ? err.message
          : editingChannelId
            ? 'Failed to update channel'
            : 'Failed to create channel';
    } finally {
      savingChannel = false;
    }
  }

  async function handleToggleChannel(ch: NotificationChannel) {
    if (busyChannelId) return;
    busyChannelId = ch.id;
    error = null;
    try {
      const updated = await researchApi.updateNotificationChannel(ch.id, { enabled: !ch.enabled });
      channels = channels.map((c) => (c.id === ch.id ? updated : c));
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to update channel';
    } finally {
      busyChannelId = null;
    }
  }

  let confirmDeleteChannelId = $state<string | null>(null);

  function formatChannelSummary(ch: NotificationChannel): string {
    try {
      const cfg = JSON.parse(ch.config_json) as Record<string, unknown>;
      if (ch.kind === 'ntfy') {
        const srv =
          typeof cfg.server_url === 'string' && cfg.server_url ? cfg.server_url : 'https://ntfy.sh';
        const topic = typeof cfg.topic === 'string' ? cfg.topic : '';
        return `${srv.replace(/\/$/, '')}/${topic}`;
      }
      if (ch.kind === 'discord') {
        const url = typeof cfg.webhook_url === 'string' ? cfg.webhook_url : '';
        return url || 'Configured endpoint';
      }
      if (ch.kind === 'webhook') {
        const url = typeof cfg.url === 'string' ? cfg.url : '';
        return url || 'Configured endpoint';
      }
      if (ch.kind === 'telegram') {
        const chatId = typeof cfg.chat_id === 'string' ? cfg.chat_id : '';
        return chatId ? `Chat ID ${chatId}` : 'Telegram bot configured';
      }
    } catch {
      // fall through
    }
    return ch.config_json;
  }

  function useBrowserTimezone() {
    try {
      const tz = Intl.DateTimeFormat().resolvedOptions().timeZone;
      if (tz) digestTz = tz;
    } catch {
      // ignore
    }
  }

  async function handleDeleteChannel(ch: NotificationChannel) {
    if (busyChannelId) return;
    busyChannelId = ch.id;
    error = null;
    try {
      await researchApi.deleteNotificationChannel(ch.id);
      channels = channels.filter((c) => c.id !== ch.id);
      confirmDeleteChannelId = null;
      if (editingChannelId === ch.id) {
        showAddChannel = false;
        resetChannelForm();
      }
      onToast?.(`Deleted channel "${ch.name}"`);
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to delete channel';
    } finally {
      busyChannelId = null;
    }
  }

  async function handleTestChannel(ch: NotificationChannel) {
    testingChannelId = ch.id;
    error = null;
    try {
      const res = await researchApi.testNotificationChannel(ch.id);
      onToast?.(res.message);
      await refreshChannelsQuietly();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Test delivery failed';
      await refreshChannelsQuietly();
    } finally {
      testingChannelId = null;
    }
  }

  async function handleSendDigestNow() {
    sendingDigest = true;
    error = null;
    try {
      const res = await researchApi.sendWeeklyDigest();
      if (res.push_errors.length > 0) {
        error = res.push_errors.join('; ');
      } else {
        onToast?.(
          res.dispatched_channels > 0
            ? `Weekly digest sent to ${res.dispatched_channels} channel(s)`
            : 'No enabled channels configured to send digest',
        );
      }
      await refreshChannelsQuietly();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to send weekly digest';
    } finally {
      sendingDigest = false;
    }
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key !== 'Escape') return;
    if (confirmDeleteChannelId) {
      confirmDeleteChannelId = null;
      return;
    }
    if (showAddChannel) {
      showAddChannel = false;
      resetChannelForm();
      return;
    }
    onClose();
  }}
/>

<div
  class="modal-backdrop"
  role="presentation"
  onclick={(e) => e.target === e.currentTarget && onClose()}
>
  <div class="modal modal-wide" role="dialog" aria-modal="true" aria-label="Research Settings">
    <div class="modal-head">
      <div style="display:flex;align-items:center;gap:14px;flex-wrap:wrap">
        <strong>Settings</strong>
        <div class="mode-seg" role="tablist" aria-label="Settings Sections">
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'sources'}
            class="mode-seg-btn"
            class:active={tab === 'sources'}
            onclick={() => (tab = 'sources')}
          >
            Data Sources
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'alerts'}
            class="mode-seg-btn"
            class:active={tab === 'alerts'}
            onclick={() => (tab = 'alerts')}
          >
            Alerts &amp; Schedule
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'channels'}
            class="mode-seg-btn"
            class:active={tab === 'channels'}
            onclick={() => (tab = 'channels')}
          >
            Push Channels ({channels.length})
          </button>
        </div>
      </div>
      <button class="icon-btn sm" onclick={onClose} aria-label="Close">×</button>
    </div>

    <form
      onsubmit={(e) => {
        if (tab === 'channels') {
          e.preventDefault();
          if (showAddChannel) void handleSaveChannel();
          return;
        }
        void handleSaveSettings(e);
      }}
    >
      <div class="modal-body settings-body">
        {#if loading}
          <div class="muted" style="font-size:13px">Loading settings…</div>
        {:else}
          {#if error}
            <div class="form-error">{error}</div>
          {/if}

          {#if tab === 'sources'}
            <div class="res-field">
              <div class="setting-label-row">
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
                aria-invalid={Boolean(secUaError)}
                placeholder="TomeResearch you@example.com"
              />
              {#if secUaError}
                <span class="down" style="font-size:12px">{secUaError}</span>
              {/if}
              <span class="field-hint">
                Required by SEC EDGAR for filings, XBRL, and 13F sync. Env:
                <code class="mono">TOME_SEC_USER_AGENT</code>.
              </span>
            </div>

            <div class="res-field">
              <div class="setting-label-row">
                <label for="openfigi-key">OpenFIGI API Key (Optional)</label>
                <div style="display:flex;align-items:center;gap:6px">
                  {#if settings?.openfigi_api_key.env_override}
                    <span class="env-badge" title="Overridden by TOME_OPENFIGI_API_KEY">Env Override</span>
                  {:else if settings?.openfigi_api_key.is_set}
                    <button
                      type="button"
                      class="btn sm"
                      disabled={saving}
                      onclick={() => {
                        clearOpenfigi = !clearOpenfigi;
                        if (clearOpenfigi) openfigiKey = '';
                      }}
                    >
                      {clearOpenfigi ? 'Keep Key' : 'Clear Key'}
                    </button>
                  {/if}
                </div>
              </div>
              <input
                id="openfigi-key"
                class="input mono"
                type="password"
                bind:value={openfigiKey}
                oninput={() => {
                  if (openfigiKey.length > 0) clearOpenfigi = false;
                }}
                disabled={settings?.openfigi_api_key.env_override || saving || clearOpenfigi}
                placeholder={clearOpenfigi
                  ? 'Key will be cleared on Save'
                  : settings?.openfigi_api_key.is_set
                    ? `Configured (${settings.openfigi_api_key.value}) — enter new key to replace`
                    : 'Optional free key for higher 13F CUSIP batch limits'}
              />
              <span class="field-hint">
                Stored masked (<code class="mono">****1234</code>). Leave blank to keep existing key.
                Env: <code class="mono">TOME_OPENFIGI_API_KEY</code>.
              </span>
            </div>

            <div class="res-field">
              <div class="setting-label-row">
                <label for="pr-kw">Biotech Material Press Release Keywords</label>
                {#if settings?.pr_keywords.env_override}
                  <span class="env-badge">Env Override</span>
                {/if}
              </div>
              <textarea
                id="pr-kw"
                class="input"
                rows="3"
                bind:value={prKeywords}
                disabled={settings?.pr_keywords.env_override || saving}
                placeholder="FDA,PDUFA,Phase,topline,clinical,CRL,approval,offering,hold"
              ></textarea>
              <span class="field-hint">
                Comma-separated keywords used to tag wire/IR press releases as material for breaking
                alerts. Clear to reset to default keywords.
              </span>
            </div>
          {:else if tab === 'alerts'}
            <div class="settings-section-title">Alert Policy Matrix (Held vs Watchlist)</div>
            <div class="policy-table-wrap">
              <table class="data-table policy-table">
                <thead>
                  <tr>
                    <th>Alert Type</th>
                    <th class="policy-col-mode">Portfolio (Held)</th>
                    <th class="policy-col-mode">Watchlist</th>
                  </tr>
                </thead>
                <tbody>
                  {#each policies as policy, idx (policy.alert_kind)}
                    <tr>
                      <td class="policy-kind-cell">
                        {ALERT_KIND_LABELS[policy.alert_kind] ?? policy.alert_kind}
                      </td>
                      <td>
                        <select
                          class="input sm"
                          bind:value={policies[idx].held_mode}
                          disabled={saving}
                          aria-label="Held mode for {policy.alert_kind}"
                        >
                          {#each DELIVERY_MODES as m (m.value)}
                            <option value={m.value}>{m.label}</option>
                          {/each}
                        </select>
                      </td>
                      <td>
                        <select
                          class="input sm"
                          bind:value={policies[idx].watchlist_mode}
                          disabled={saving}
                          aria-label="Watchlist mode for {policy.alert_kind}"
                        >
                          {#each DELIVERY_MODES as m (m.value)}
                            <option value={m.value}>{m.label}</option>
                          {/each}
                        </select>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>

            <div class="settings-section-title" style="margin-top:6px">
              Background Poller, Thresholds &amp; Weekly Digest Schedule
            </div>
            <div class="settings-grid">
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="poller-on">Background Poller</label>
                  {#if settings?.poller_enabled.env_override}
                    <span class="env-badge" title="Overridden by TOME_POLLER_ENABLED">Env</span>
                  {/if}
                </div>
                <select
                  id="poller-on"
                  class="input"
                  bind:value={pollerEnabled}
                  disabled={settings?.poller_enabled.env_override || saving}
                >
                  <option value="true">Enabled</option>
                  <option value="false">Disabled</option>
                </select>
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="intraday-mins">Intraday Check (mins)</label>
                  {#if settings?.intraday_interval_minutes.env_override}
                    <span class="env-badge" title="Overridden by TOME_INTRADAY_INTERVAL_MINUTES">Env</span>
                  {/if}
                </div>
                <input
                  id="intraday-mins"
                  class="input mono"
                  type="number"
                  min="5"
                  max="1440"
                  bind:value={intradayMins}
                  disabled={settings?.intraday_interval_minutes.env_override || saving}
                />
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="trials-hrs">Trials Sync (hours)</label>
                  {#if settings?.trials_interval_hours.env_override}
                    <span class="env-badge" title="Overridden by TOME_TRIALS_INTERVAL_HOURS">Env</span>
                  {/if}
                </div>
                <input
                  id="trials-hrs"
                  class="input mono"
                  type="number"
                  min="1"
                  max="168"
                  bind:value={trialsHours}
                  disabled={settings?.trials_interval_hours.env_override || saving}
                />
              </div>

              <div class="res-field">
                <div class="setting-label-row">
                  <label for="sec-auto-on" title="Checks EDGAR submissions during Mon–Fri 06:00–22:00 ET and triggers XBRL runway refresh only when a new 10-Q/10-K/20-F lands">
                    SEC Event-Driven Sync
                  </label>
                  {#if settings?.sec_auto_sync_enabled.env_override}
                    <span class="env-badge" title="Overridden by TOME_SEC_AUTO_SYNC_ENABLED">Env</span>
                  {/if}
                </div>
                <select
                  id="sec-auto-on"
                  class="input"
                  bind:value={secAutoSyncEnabled}
                  disabled={settings?.sec_auto_sync_enabled.env_override || saving}
                >
                  <option value="true">Enabled (Filing Hours)</option>
                  <option value="false">Manual Only</option>
                </select>
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="sec-held-hrs">SEC Held Interval (hrs)</label>
                  {#if settings?.sec_held_interval_hours.env_override}
                    <span class="env-badge" title="Overridden by TOME_SEC_HELD_INTERVAL_HOURS">Env</span>
                  {/if}
                </div>
                <input
                  id="sec-held-hrs"
                  class="input mono"
                  type="number"
                  min="1"
                  max="24"
                  bind:value={secHeldHours}
                  disabled={settings?.sec_held_interval_hours.env_override || saving}
                />
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="sec-watch-hrs">SEC Watch Interval (hrs)</label>
                  {#if settings?.sec_watch_interval_hours.env_override}
                    <span class="env-badge" title="Overridden by TOME_SEC_WATCH_INTERVAL_HOURS">Env</span>
                  {/if}
                </div>
                <input
                  id="sec-watch-hrs"
                  class="input mono"
                  type="number"
                  min="4"
                  max="168"
                  bind:value={secWatchHours}
                  disabled={settings?.sec_watch_interval_hours.env_override || saving}
                />
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="funds-auto-on" title="Checks once/day only for enabled funds missing the latest completed calendar quarter">
                    13F Quarter-Aware Sync
                  </label>
                  {#if settings?.funds_auto_sync_enabled.env_override}
                    <span class="env-badge" title="Overridden by TOME_FUNDS_AUTO_SYNC_ENABLED">Env</span>
                  {/if}
                </div>
                <select
                  id="funds-auto-on"
                  class="input"
                  bind:value={fundsAutoSyncEnabled}
                  disabled={settings?.funds_auto_sync_enabled.env_override || saving}
                >
                  <option value="true">Enabled (Missing Quarter)</option>
                  <option value="false">Manual Only</option>
                </select>
              </div>

              <div class="res-field">
                <div class="setting-label-row">
                  <label for="digest-day">Weekly Digest Day</label>
                  {#if settings?.weekly_digest_day.env_override}
                    <span class="env-badge" title="Overridden by TOME_WEEKLY_DIGEST_DAY">Env</span>
                  {/if}
                </div>
                <select
                  id="digest-day"
                  class="input"
                  bind:value={digestDay}
                  disabled={settings?.weekly_digest_day.env_override || saving}
                >
                  {#each WEEKDAYS as d (d)}
                    <option value={d}>{d[0].toUpperCase() + d.slice(1)}</option>
                  {/each}
                </select>
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="digest-time">Local Time (HH:MM)</label>
                  {#if settings?.weekly_digest_time.env_override}
                    <span class="env-badge" title="Overridden by TOME_WEEKLY_DIGEST_TIME">Env</span>
                  {/if}
                </div>
                <input
                  id="digest-time"
                  class="input mono"
                  type="text"
                  bind:value={digestTime}
                  disabled={settings?.weekly_digest_time.env_override || saving}
                  placeholder="08:00"
                />
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="digest-tz">IANA Timezone</label>
                  {#if settings?.weekly_digest_timezone.env_override}
                    <span class="env-badge" title="Overridden by TOME_WEEKLY_DIGEST_TIMEZONE">Env</span>
                  {:else}
                    <button
                      type="button"
                      class="max-btn"
                      onclick={useBrowserTimezone}
                      disabled={saving}
                    >
                      Use browser
                    </button>
                  {/if}
                </div>
                <input
                  id="digest-tz"
                  class="input mono"
                  type="text"
                  bind:value={digestTz}
                  disabled={settings?.weekly_digest_timezone.env_override || saving}
                  placeholder="Europe/Lisbon"
                />
              </div>

              <div class="res-field">
                <div class="setting-label-row">
                  <label for="digest-horizon">Digest Lookahead (days)</label>
                  {#if settings?.weekly_digest_horizon_days.env_override}
                    <span class="env-badge" title="Overridden by TOME_WEEKLY_DIGEST_HORIZON_DAYS">Env</span>
                  {/if}
                </div>
                <input
                  id="digest-horizon"
                  class="input mono"
                  type="number"
                  min="1"
                  max="90"
                  bind:value={digestHorizon}
                  disabled={settings?.weekly_digest_horizon_days.env_override || saving}
                />
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="cat-leads">Catalyst Lead Days</label>
                  {#if settings?.catalyst_lead_days.env_override}
                    <span class="env-badge" title="Overridden by TOME_CATALYST_LEAD_DAYS">Env</span>
                  {/if}
                </div>
                <input
                  id="cat-leads"
                  class="input mono"
                  type="text"
                  bind:value={catalystLeadDays}
                  disabled={settings?.catalyst_lead_days.env_override || saving}
                  placeholder="7,1"
                />
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="runway-warn">Low Runway Alert (mo)</label>
                  {#if settings?.runway_warning_months.env_override}
                    <span class="env-badge" title="Overridden by TOME_RUNWAY_WARNING_MONTHS">Env</span>
                  {/if}
                </div>
                <input
                  id="runway-warn"
                  class="input mono"
                  type="number"
                  min="1"
                  max="120"
                  bind:value={runwayWarnMonths}
                  disabled={settings?.runway_warning_months.env_override || saving}
                />
              </div>

              <div class="res-field">
                <div class="setting-label-row">
                  <label for="spike-held">Price Spike Held (±%)</label>
                  {#if settings?.price_spike_held_pct.env_override}
                    <span class="env-badge" title="Overridden by TOME_PRICE_SPIKE_HELD_PCT">Env</span>
                  {/if}
                </div>
                <input
                  id="spike-held"
                  class="input mono"
                  type="number"
                  step="0.5"
                  min="1"
                  bind:value={spikeHeldPct}
                  disabled={settings?.price_spike_held_pct.env_override || saving}
                />
              </div>
              <div class="res-field">
                <div class="setting-label-row">
                  <label for="spike-watch">Price Spike Watchlist (±%)</label>
                  {#if settings?.price_spike_watch_pct.env_override}
                    <span class="env-badge" title="Overridden by TOME_PRICE_SPIKE_WATCH_PCT">Env</span>
                  {/if}
                </div>
                <input
                  id="spike-watch"
                  class="input mono"
                  type="number"
                  step="0.5"
                  min="1"
                  bind:value={spikeWatchPct}
                  disabled={settings?.price_spike_watch_pct.env_override || saving}
                />
              </div>
            </div>
          {:else}
            <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap">
              <span class="settings-section-title">Configured Notification Channels</span>
              <div style="display:flex;gap:8px">
                <button
                  type="button"
                  class="btn sm"
                  disabled={sendingDigest}
                  onclick={handleSendDigestNow}
                >
                  {sendingDigest ? 'Sending…' : 'Send Weekly Digest Now'}
                </button>
                <button
                  type="button"
                  class="btn btn-primary sm"
                  onclick={startNewChannel}
                >
                  {showAddChannel && editingChannelId === null ? 'Cancel' : '+ Add Channel'}
                </button>
              </div>
            </div>

            {#if showAddChannel}
              <div class="channel-form-box">
                {#if editingChannelId}
                  <div class="dim" style="font-size:12px;margin-bottom:8px">
                    Editing channel — existing masked secrets are preserved unless replaced.
                  </div>
                {/if}
                <div class="settings-grid">
                  <div class="res-field">
                    <label for="ch-name">Channel Name</label>
                    <input
                      id="ch-name"
                      class="input"
                      type="text"
                      bind:value={chName}
                      disabled={savingChannel}
                      placeholder="e.g. Phone ntfy"
                    />
                  </div>
                  <div class="res-field">
                    <label for="ch-kind">Provider</label>
                    <select
                      id="ch-kind"
                      class="input"
                      bind:value={chKind}
                      disabled={editingChannelId !== null || savingChannel}
                    >
                      <option value="ntfy">ntfy</option>
                      <option value="discord">Discord Webhook</option>
                      <option value="telegram">Telegram Bot</option>
                      <option value="webhook">Generic Webhook</option>
                    </select>
                  </div>
                </div>

                {#if chKind === 'ntfy'}
                  <div class="settings-grid">
                    <div class="res-field">
                      <label for="ntfy-server">Server URL</label>
                      <input id="ntfy-server" class="input mono" bind:value={chNtfyServer} disabled={savingChannel} />
                    </div>
                    <div class="res-field">
                      <label for="ntfy-topic">Topic</label>
                      <input
                        id="ntfy-topic"
                        class="input mono"
                        bind:value={chNtfyTopic}
                        disabled={savingChannel}
                        placeholder="tome-biotech-alerts"
                      />
                    </div>
                    <div class="res-field">
                      <label for="ntfy-token">Access Token (Optional)</label>
                      <input
                        id="ntfy-token"
                        class="input mono"
                        type="password"
                        bind:value={chNtfyToken}
                        disabled={savingChannel}
                        placeholder="tk_..."
                      />
                    </div>
                  </div>
                {:else if chKind === 'discord'}
                  <div class="res-field">
                    <label for="discord-url">Discord Webhook URL</label>
                    <input
                      id="discord-url"
                      class="input mono"
                      type="password"
                      bind:value={chDiscordUrl}
                      disabled={savingChannel}
                      placeholder="https://discord.com/api/webhooks/..."
                    />
                  </div>
                {:else if chKind === 'telegram'}
                  <div class="settings-grid">
                    <div class="res-field">
                      <label for="tg-token">Bot Token</label>
                      <input
                        id="tg-token"
                        class="input mono"
                        type="password"
                        bind:value={chTgToken}
                        disabled={savingChannel}
                        placeholder="123456:ABC-DEF..."
                      />
                    </div>
                    <div class="res-field">
                      <label for="tg-chat">Chat ID</label>
                      <input
                        id="tg-chat"
                        class="input mono"
                        bind:value={chTgChatId}
                        disabled={savingChannel}
                        placeholder="-100123456789"
                      />
                    </div>
                  </div>
                {:else}
                  <div class="settings-grid">
                    <div class="res-field">
                      <label for="wh-url">Webhook URL</label>
                      <input
                        id="wh-url"
                        class="input mono"
                        bind:value={chWebhookUrl}
                        disabled={savingChannel}
                        placeholder="https://hooks.example.com/tome"
                      />
                    </div>
                    <div class="res-field">
                      <label for="wh-hname">Auth Header Name (Optional)</label>
                      <input
                        id="wh-hname"
                        class="input mono"
                        bind:value={chWebhookHdrName}
                        disabled={savingChannel}
                        placeholder="X-Tome-Secret"
                      />
                    </div>
                    <div class="res-field">
                      <label for="wh-hval">Auth Header Value (Optional)</label>
                      <input
                        id="wh-hval"
                        class="input mono"
                        type="password"
                        bind:value={chWebhookHdrVal}
                        disabled={savingChannel}
                      />
                    </div>
                  </div>
                {/if}

                <div style="display:flex;justify-content:flex-end;gap:8px;margin-top:8px">
                  {#if editingChannelId}
                    <button
                      type="button"
                      class="btn sm"
                      disabled={savingChannel}
                      onclick={() => {
                        showAddChannel = false;
                        resetChannelForm();
                      }}
                    >
                      Cancel
                    </button>
                  {/if}
                  <button
                    type="button"
                    class="btn btn-primary sm"
                    disabled={savingChannel}
                    onclick={handleSaveChannel}
                  >
                    {#if editingChannelId}
                      {savingChannel ? 'Saving…' : 'Save Channel'}
                    {:else}
                      {savingChannel ? 'Adding…' : 'Create Channel'}
                    {/if}
                  </button>
                </div>
              </div>
            {/if}

            {#if channels.length === 0}
              <div class="dim" style="font-size:13px;padding:12px 0">
                No push channels configured yet. Add ntfy, Discord, Telegram, or a custom Webhook to
                receive Instant Push breaking alerts and Weekly Digests.
              </div>
            {:else}
              <div class="channel-list">
                {#each channels as ch (ch.id)}
                  <div class="channel-row">
                    <div class="channel-info">
                      <div style="display:flex;align-items:center;gap:8px">
                        <strong>{ch.name}</strong>
                        <span class="ccy-tag mono">{ch.kind}</span>
                        {#if !ch.enabled}
                          <span class="dim" style="font-size:11.5px">(disabled)</span>
                        {/if}
                      </div>
                      <div class="mono dim" style="font-size:11.5px;word-break:break-all">
                        {formatChannelSummary(ch)}
                      </div>
                      {#if ch.last_error}
                        <div class="down" style="font-size:11.5px">Last error: {ch.last_error}</div>
                      {:else if ch.last_sent_at}
                        <div class="up" style="font-size:11.5px">
                          Last sent: {ch.last_sent_at.replace('T', ' ').slice(0, 16)} UTC
                        </div>
                      {/if}
                    </div>
                    <div class="channel-actions">
                      <button
                        type="button"
                        class="btn sm"
                        disabled={testingChannelId === ch.id || busyChannelId === ch.id}
                        onclick={() => handleTestChannel(ch)}
                      >
                        {testingChannelId === ch.id ? 'Testing…' : 'Send Test'}
                      </button>
                      <button
                        type="button"
                        class="btn sm"
                        disabled={busyChannelId === ch.id}
                        onclick={() => startEditChannel(ch)}
                      >
                        Edit
                      </button>
                      <button
                        type="button"
                        class="btn sm"
                        disabled={busyChannelId === ch.id}
                        onclick={() => handleToggleChannel(ch)}
                      >
                        {ch.enabled ? 'Disable' : 'Enable'}
                      </button>
                      {#if confirmDeleteChannelId === ch.id}
                        <span class="inline-confirm">
                          <button
                            type="button"
                            class="btn btn-xs btn-danger"
                            disabled={busyChannelId === ch.id}
                            onclick={() => handleDeleteChannel(ch)}
                          >
                            Confirm
                          </button>
                          <button
                            type="button"
                            class="btn btn-xs"
                            disabled={busyChannelId === ch.id}
                            onclick={() => (confirmDeleteChannelId = null)}
                          >
                            Cancel
                          </button>
                        </span>
                      {:else}
                        <button
                          type="button"
                          class="btn sm btn-danger"
                          disabled={busyChannelId === ch.id}
                          onclick={() => (confirmDeleteChannelId = ch.id)}
                        >
                          Delete
                        </button>
                      {/if}
                    </div>
                  </div>
                {/each}
              </div>
            {/if}
          {/if}
        {/if}
      </div>

      <div class="modal-foot">
        <button type="button" class="btn" onclick={onClose}>Close</button>
        {#if tab !== 'channels'}
          <button type="submit" class="btn btn-primary" disabled={loading || saving || !settings}>
            {saving ? 'Saving…' : 'Save Settings & Policies'}
          </button>
        {/if}
      </div>
    </form>
  </div>
</div>
