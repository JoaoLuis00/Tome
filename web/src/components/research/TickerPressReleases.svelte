<script lang="ts">
  import { researchApi } from '../../lib/researchApi';
  import type { AssetPressReleasesResponse } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';

  interface Props {
    asset: Asset;
    onToast?: (msg: string) => void;
  }

  let { asset, onToast }: Props = $props();

  let data = $state<AssetPressReleasesResponse | null>(null);
  let loading = $state(true);
  let syncing = $state(false);
  let error = $state<string | null>(null);
  let materialOnly = $state(false);

  let editingFeed = $state(false);
  let feedDraft = $state('');
  let savingFeed = $state(false);

  async function load(id: string) {
    loading = true;
    error = null;
    try {
      const res = await researchApi.listPressReleases(id, 50);
      data = res;
      feedDraft = res.ir_rss_url ?? '';
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to load press releases';
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    const id = asset.id;
    editingFeed = false;
    void load(id);
  });

  const visiblePrs = $derived.by(() => {
    const list = data?.press_releases ?? [];
    return materialOnly ? list.filter((p) => p.is_material_pr) : list;
  });

  async function handleSync() {
    syncing = true;
    error = null;
    try {
      const report = await researchApi.syncPressReleases(asset.id);
      await load(asset.id);
      const baseNote = report.was_first_sync ? ' (silent baseline)' : '';
      onToast?.(
        `PR sync: ${report.fetched_count} fetched, ${report.inserted_count} new${baseNote}`,
      );
    } catch (err) {
      error = err instanceof Error ? err.message : 'Press release sync failed';
    } finally {
      syncing = false;
    }
  }

  async function handleSaveFeed() {
    savingFeed = true;
    error = null;
    try {
      const cleaned = feedDraft.trim();
      const updated = await researchApi.putAssetFeed(asset.id, cleaned ? cleaned : null);
      if (data) {
        data = { ...data, ir_rss_url: updated.ir_rss_url };
      }
      editingFeed = false;
      onToast?.(updated.ir_rss_url ? 'Company IR RSS URL saved' : 'Company IR RSS URL cleared');
    } catch (err) {
      error = err instanceof Error ? err.message : 'Invalid RSS URL';
    } finally {
      savingFeed = false;
    }
  }
</script>

<section class="res-card">
  <div class="res-card-head">
    <div>
      <span class="micro-label">Wire-Filtered Press Releases &amp; Company IR RSS</span>
      {#if data?.last_pr_synced_at}
        <span class="dim mono" style="font-size:11px;margin-left:8px">
          Synced {data.last_pr_synced_at.replace('T', ' ').slice(0, 16)} UTC
        </span>
      {/if}
    </div>
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <label class="alerts-check-lbl" style="font-size:12px">
        <input type="checkbox" bind:checked={materialOnly} />
        <span>Material only</span>
      </label>
      <button type="button" class="btn sm" onclick={() => (editingFeed = !editingFeed)}>
        {data?.ir_rss_url ? 'Edit IR RSS' : '+ Company IR RSS'}
      </button>
      <button type="button" class="btn btn-primary sm" disabled={syncing} onclick={handleSync}>
        {syncing ? 'Syncing…' : 'Sync PRs'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="form-error">{error}</div>
  {/if}

  {#if editingFeed}
    <div class="ir-feed-editor">
      <input
        class="input mono"
        type="url"
        bind:value={feedDraft}
        placeholder="https://ir.company.com/rss/news-releases.xml"
        aria-label="Company IR RSS URL"
      />
      <button type="button" class="btn btn-primary sm" disabled={savingFeed} onclick={handleSaveFeed}>
        {savingFeed ? 'Saving…' : 'Save'}
      </button>
      <button type="button" class="btn sm" onclick={() => (editingFeed = false)}>Cancel</button>
    </div>
  {:else if data?.ir_rss_url}
    <div class="dim mono" style="font-size:11.5px;margin-bottom:8px;word-break:break-all">
      IR Feed: {data.ir_rss_url}
    </div>
  {/if}

  {#if loading}
    <div class="muted" style="font-size:12.5px">Loading press releases…</div>
  {:else if visiblePrs.length === 0}
    <div class="empty-state" style="padding:18px;font-size:12.5px">
      {data?.press_releases.length
        ? 'No press releases match the material keyword filter.'
        : 'No press releases cached yet. Click Sync PRs to pull official newswire releases (GlobeNewswire, Business Wire, PR Newswire) or add a direct Company IR RSS feed.'}
    </div>
  {:else}
    <div style="overflow-x:auto">
      <table class="data-table">
        <thead>
          <tr>
            <th>Published</th>
            <th>Source</th>
            <th>Headline</th>
            <th class="num">Link</th>
          </tr>
        </thead>
        <tbody>
          {#each visiblePrs as pr (pr.guid)}
            <tr>
              <td class="mono muted" style="white-space:nowrap">
                {pr.published_at.slice(0, 10)}
              </td>
              <td style="white-space:nowrap">
                <span class="ccy-tag mono">{pr.source}</span>
                {#if pr.is_material_pr}
                  <span class="pr-material-pill">MATERIAL</span>
                {/if}
              </td>
              <td style="color:var(--fg)">{pr.title}</td>
              <td class="num" style="white-space:nowrap">
                {#if pr.url}
                  <a
                    class="insp-link mono"
                    href={pr.url}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    Open ↗
                  </a>
                {:else}
                  <span class="dim">—</span>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>
