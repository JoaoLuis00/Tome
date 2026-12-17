<script lang="ts">
  import { researchApi } from '../../lib/researchApi';
  import type {
    AssetPressReleasesResponse,
    SecFilingDocumentMeta,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';

  interface Props {
    asset: Asset;
    secExhibits?: SecFilingDocumentMeta[];
    onOpenFilingDoc?: (accession: string, docRole?: string) => void;
    onToast?: (msg: string) => void;
  }

  let { asset, secExhibits = [], onOpenFilingDoc, onToast }: Props = $props();

  let data = $state<AssetPressReleasesResponse | null>(null);
  let loading = $state(true);
  let syncing = $state(false);
  let error = $state<string | null>(null);
  let materialOnly = $state(false);

  let editingFeed = $state(false);
  let feedDraft = $state('');
  let savingFeed = $state(false);
  let loadSeq = 0;

  function safeHttpUrl(raw?: string | null): string | null {
    if (!raw) return null;
    try {
      const parsed = new URL(raw);
      return parsed.protocol === 'http:' || parsed.protocol === 'https:' ? parsed.href : null;
    } catch {
      return null;
    }
  }

  async function load(id: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await researchApi.listPressReleases(id, 50);
      if (seq !== loadSeq || asset.id !== id) return;
      data = res;
      feedDraft = res.ir_rss_url ?? '';
    } catch (err) {
      if (seq !== loadSeq || asset.id !== id) return;
      error = err instanceof Error ? err.message : 'Failed to load press releases';
    } finally {
      if (seq === loadSeq && asset.id === id) {
        loading = false;
      }
    }
  }

  $effect(() => {
    const id = asset.id;
    editingFeed = false;
    data = null;
    feedDraft = '';
    void load(id);
    return () => {
      loadSeq += 1;
    };
  });

  const visiblePrs = $derived.by(() => {
    const list = data?.press_releases ?? [];
    return materialOnly ? list.filter((p) => p.is_material_pr) : list;
  });

  type UnifiedPrRow =
    | {
        kind: 'sec';
        key: string;
        date: string;
        sourceLabel: string;
        headline: string;
        url: string | null;
        accession: string;
        docRole: string;
        charCount: number;
      }
    | {
        kind: 'wire';
        key: string;
        date: string;
        sourceLabel: string;
        isMaterial: boolean;
        headline: string;
        url: string | null;
      };

  const combinedRows = $derived.by<UnifiedPrRow[]>(() => {
    const rows: UnifiedPrRow[] = [];
    for (const ex of secExhibits) {
      const date = ex.filing_date ?? ex.fetched_at.slice(0, 10);
      rows.push({
        kind: 'sec',
        key: `sec-${ex.accession_number}-${ex.doc_role}`,
        date,
        sourceLabel: `SEC ${ex.doc_type}`,
        headline: ex.excerpt || ex.description || ex.filename,
        url: safeHttpUrl(ex.sec_url),
        accession: ex.accession_number,
        docRole: ex.doc_role,
        charCount: ex.char_count,
      });
    }
    for (const pr of visiblePrs) {
      rows.push({
        kind: 'wire',
        key: `wire-${pr.guid}`,
        date: pr.published_at.slice(0, 10),
        sourceLabel: pr.source,
        isMaterial: pr.is_material_pr,
        headline: pr.title,
        url: safeHttpUrl(pr.url),
      });
    }
    rows.sort((a, b) => b.date.localeCompare(a.date));
    return rows;
  });

  async function handleSync() {
    const aid = asset.id;
    syncing = true;
    error = null;
    try {
      const report = await researchApi.syncPressReleases(aid);
      if (asset.id !== aid) return;
      await load(aid);
      if (report.alerts_created > 0) {
        window.dispatchEvent(new CustomEvent('tome:alerts-updated'));
      }
      const baseNote = report.was_first_sync ? ' (silent baseline)' : '';
      onToast?.(
        `PR sync: ${report.fetched_count} fetched, ${report.inserted_count} new${baseNote}`,
      );
    } catch (err) {
      if (asset.id !== aid) return;
      error = err instanceof Error ? err.message : 'Press release sync failed';
    } finally {
      if (asset.id === aid) {
        syncing = false;
      }
    }
  }

  async function handleSaveFeed() {
    const aid = asset.id;
    savingFeed = true;
    error = null;
    try {
      const cleaned = feedDraft.trim();
      const updated = await researchApi.putAssetFeed(aid, cleaned ? cleaned : null);
      if (asset.id !== aid) return;
      if (data) {
        data = { ...data, ir_rss_url: updated.ir_rss_url };
      }
      feedDraft = updated.ir_rss_url ?? '';
      editingFeed = false;
      onToast?.(updated.ir_rss_url ? 'Company IR RSS URL saved' : 'Company IR RSS URL cleared');
    } catch (err) {
      if (asset.id !== aid) return;
      error = err instanceof Error ? err.message : 'Invalid RSS URL';
    } finally {
      if (asset.id === aid) {
        savingFeed = false;
      }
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
      <button
        type="button"
        class="btn sm"
        onclick={() => {
          feedDraft = data?.ir_rss_url ?? '';
          editingFeed = !editingFeed;
        }}
      >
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
      <button
        type="button"
        class="btn sm"
        onclick={() => {
          feedDraft = data?.ir_rss_url ?? '';
          editingFeed = false;
        }}
      >
        Cancel
      </button>
    </div>
  {:else if data?.ir_rss_url}
    <div class="dim mono" style="font-size:11.5px;margin-bottom:8px;word-break:break-all">
      IR Feed: {data.ir_rss_url}
    </div>
  {/if}

  {#if loading && secExhibits.length === 0}
    <div class="muted" style="font-size:12.5px">Loading press releases…</div>
  {:else if combinedRows.length === 0}
    <div class="empty-state" style="padding:18px;font-size:12.5px">
      {data?.press_releases.length
        ? 'No press releases match the material keyword filter.'
        : 'No press releases or SEC 8-K/6-K exhibits cached yet. Click Sync SEC All or Sync PRs to pull official releases.'}
    </div>
  {:else}
    <div style="overflow-x:auto">
      <table class="data-table">
        <thead>
          <tr>
            <th>Published</th>
            <th>Source</th>
            <th>Headline / Excerpt</th>
            <th class="num">Actions</th>
          </tr>
        </thead>
        <tbody>
          {#each combinedRows as row (row.key)}
            <tr>
              <td class="mono muted" style="white-space:nowrap">
                {row.date}
              </td>
              <td style="white-space:nowrap">
                <span class="ccy-tag mono">{row.sourceLabel}</span>
                {#if row.kind === 'sec'}
                  <span class="pr-material-pill">8-K/6-K</span>
                {:else if row.isMaterial}
                  <span class="pr-material-pill">MATERIAL</span>
                {/if}
              </td>
              <td style="color:var(--fg)">{row.headline}</td>
              <td class="num" style="white-space:nowrap">
                {#if row.kind === 'sec'}
                  <button
                    type="button"
                    class="btn btn-xs"
                    style="margin-right:6px"
                    onclick={() => onOpenFilingDoc?.(row.accession, row.docRole)}
                  >
                    Read text
                  </button>
                  {#if row.url}
                    <a
                      class="insp-link mono"
                      href={row.url}
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      SEC ↗
                    </a>
                  {/if}
                {:else if row.url}
                  <a
                    class="insp-link mono"
                    href={row.url}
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
