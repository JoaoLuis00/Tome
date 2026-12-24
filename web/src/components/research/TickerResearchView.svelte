<script lang="ts">
  import { assetSymbol, fmtMoney, fmtPct, num, signClass } from '../../lib/format';
  import { renderSafeMarkdown } from '../../lib/markdown';
  import { researchApi } from '../../lib/researchApi';
  import {
    BIOTECH_THESIS_TEMPLATE,
    type AnalystAction,
    type AnalystRating,
    type AssetCatalystRow,
    type AssetThesis,
    type CatalystDraft,
    type Conviction,
    type DrugProgram,
    type NoteCategory,
    type ResearchNote,
    type SecFiling,
    type ThesisStance,
  } from '../../lib/researchTypes';
  import type { Asset, AssetFundamentals, QuoteSummary } from '../../lib/types';
  import TickerCatalystsView from './TickerCatalystsView.svelte';
  import TickerFilingsRunway from './TickerFilingsRunway.svelte';
  import TickerPipelineView from './TickerPipelineView.svelte';
  import TickerScorecardPanel from './TickerScorecardPanel.svelte';

  type SubTab = 'thesis' | 'scorecard' | 'pipeline' | 'catalysts' | 'filings';

  interface Props {
    asset: Asset;
    quote: QuoteSummary | null;
    fundamentals: AssetFundamentals | null;
    initialSubTab?: SubTab;
    onCatalystsChanged?: () => void;
    onOpenFund?: (fundId: string) => void;
    onToast?: (msg: string) => void;
  }

  let {
    asset,
    quote,
    fundamentals,
    initialSubTab = 'thesis',
    onCatalystsChanged,
    onOpenFund,
    onToast,
  }: Props = $props();

  let subTab = $state<SubTab>('thesis');
  let pendingCatalystDraft = $state<CatalystDraft | null>(null);

  $effect(() => {
    subTab = initialSubTab;
  });

  function handleCreateCatalystFromTrial(draft: CatalystDraft) {
    pendingCatalystDraft = draft;
    subTab = 'catalysts';
  }

  // ---- Living Thesis state ----
  let stance = $state<ThesisStance>('watching');
  let conviction = $state<Conviction>('medium');
  let fairValue = $state('');
  let bodyMd = $state('');
  let thesisUpdatedAt = $state<string | null>(null);
  let thesisLoading = $state(false);
  let thesisSaveState = $state<'idle' | 'dirty' | 'saving' | 'saved' | 'error'>('idle');
  let thesisError = $state<string | null>(null);
  let editorView = $state<'split' | 'edit' | 'preview'>('split');
  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let saveSeq = 0;

  // ---- Research Journal state ----
  let notes = $state<ResearchNote[]>([]);
  let noteFilter = $state<NoteCategory | 'all'>('all');
  let showNoteForm = $state(false);
  let editingNoteId = $state<string | null>(null);
  let noteDate = $state(new Date().toISOString().slice(0, 10));
  let noteCategory = $state<NoteCategory>('general');
  let noteTitle = $state('');
  let noteBody = $state('');
  let noteProgramId = $state('');
  let noteCatalystId = $state('');
  let noteFilingAcc = $state('');
  let noteBusy = $state(false);
  let linkPrograms = $state<DrugProgram[]>([]);
  let linkCatalysts = $state<AssetCatalystRow[]>([]);
  let linkFilings = $state<SecFiling[]>([]);

  // ---- Per-Bank Analyst Ratings state ----
  let ratings = $state<AnalystRating[]>([]);
  let showRatingForm = $state(false);
  let ratingFirm = $state('');
  let ratingLabel = $state('Buy');
  let ratingAction = $state<AnalystAction>('maintained');
  let ratingTarget = $state('');
  let ratingPriorTarget = $state('');
  let ratingDate = $state(new Date().toISOString().slice(0, 10));
  let ratingNotes = $state('');
  let ratingBusy = $state(false);

  const sym = $derived(assetSymbol(asset));
  const currentPrice = $derived(quote ? num(quote.price) : null);

  const personalUpsidePct = $derived.by(() => {
    const fv = Number(fairValue);
    if (!Number.isFinite(fv) || fv <= 0 || !currentPrice || currentPrice <= 0) return null;
    return ((fv - currentPrice) / currentPrice) * 100;
  });

  const consensusUpsidePct = $derived.by(() => {
    if (!fundamentals?.target_mean || !currentPrice || currentPrice <= 0) return null;
    const mean = num(fundamentals.target_mean);
    if (mean <= 0) return null;
    return ((mean - currentPrice) / currentPrice) * 100;
  });

  const renderedThesis = $derived(
    bodyMd.trim()
      ? renderSafeMarkdown(bodyMd)
      : '<p style="color:var(--fg-dim)">No thesis written yet. Start writing on the left or click <strong>Biotech Template</strong>.</p>',
  );

  const filteredNotes = $derived(
    noteFilter === 'all' ? notes : notes.filter((n) => n.category === noteFilter),
  );

  const NOTE_CATEGORIES: { id: NoteCategory; label: string }[] = [
    { id: 'trial_data', label: 'Trial Data' },
    { id: 'filing', label: 'Filing' },
    { id: 'dilution', label: 'Dilution' },
    { id: 'conference', label: 'Conference' },
    { id: 'earnings', label: 'Earnings' },
    { id: 'thesis_update', label: 'Thesis Update' },
    { id: 'general', label: 'General' },
  ];

  function categoryLabel(cat: NoteCategory): string {
    return NOTE_CATEGORIES.find((c) => c.id === cat)?.label ?? cat;
  }

  function recBadge(key?: string | null): { label: string; cls: string } {
    switch (key) {
      case 'strong_buy':
        return { label: 'Strong Buy', cls: 'bullish' };
      case 'buy':
        return { label: 'Buy', cls: 'bullish' };
      case 'hold':
        return { label: 'Hold', cls: 'neutral' };
      case 'underperform':
        return { label: 'Underperform', cls: 'bearish' };
      case 'sell':
        return { label: 'Sell', cls: 'bearish' };
      default:
        return { label: key ? key.replaceAll('_', ' ') : 'No Rating', cls: '' };
    }
  }

  let linkFetchSeq = 0;

  function refreshNoteLinkOptions(aid: string) {
    const seq = ++linkFetchSeq;
    void Promise.all([
      researchApi.listPrograms(aid).catch(() => null),
      researchApi.listAssetCatalysts(aid).catch(() => null),
      researchApi.getFilings(aid, { limit: 40 }).catch(() => null),
    ]).then(([progRes, catRows, filingRes]) => {
      if (seq !== linkFetchSeq || asset.id !== aid) return;
      if (progRes) linkPrograms = progRes.programs;
      if (catRows) linkCatalysts = catRows;
      if (filingRes) linkFilings = filingRes.filings;
    });
  }

  // Refresh link dropdown options whenever returning to Thesis & Journal after editing
  // programs, catalysts, or filings in sibling sub-tabs.
  $effect(() => {
    const aid = asset.id;
    if (subTab === 'thesis') {
      refreshNoteLinkOptions(aid);
    }
  });

  // Load thesis, notes, and bank ratings when asset changes
  $effect(() => {
    const aid = asset.id;
    let cancelled = false;
    saveSeq += 1;
    thesisLoading = true;
    thesisError = null;
    thesisSaveState = 'idle';
    confirmDeleteNoteId = null;
    confirmDeleteRatingId = null;
    linkPrograms = [];
    linkCatalysts = [];
    linkFilings = [];

    Promise.all([
      researchApi.getThesis(aid),
      researchApi.listNotes(aid),
      researchApi.listAnalystRatings(aid),
    ])
      .then(([thesisRes, loadedNotes, loadedRatings]) => {
        if (cancelled) return;
        const t: AssetThesis | null = thesisRes.thesis;
        if (t) {
          stance = t.stance;
          conviction = t.conviction;
          fairValue = t.fair_value ?? '';
          bodyMd = t.body_md;
          thesisUpdatedAt = t.updated_at;
        } else {
          stance = 'watching';
          conviction = 'medium';
          fairValue = '';
          bodyMd = '';
          thesisUpdatedAt = null;
        }
        notes = loadedNotes;
        ratings = loadedRatings;
      })
      .catch((err) => {
        if (!cancelled) {
          thesisError = err instanceof Error ? err.message : 'Failed to load research data';
        }
      })
      .finally(() => {
        if (!cancelled) thesisLoading = false;
      });

    return () => {
      cancelled = true;
      if (saveTimer) {
        clearTimeout(saveTimer);
        saveTimer = null;
        void researchApi
          .saveThesis(aid, {
            stance,
            conviction,
            fair_value: fairValue.trim() ? fairValue.trim() : null,
            body_md: bodyMd,
          })
          .catch((err) => {
            onToast?.(
              err instanceof Error ? `Thesis save failed: ${err.message}` : 'Failed to save thesis',
            );
          });
      }
    };
  });

  async function persistThesis() {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    const aid = asset.id;
    const seq = ++saveSeq;
    thesisSaveState = 'saving';
    thesisError = null;
    try {
      const saved = await researchApi.saveThesis(aid, {
        stance,
        conviction,
        fair_value: fairValue.trim() ? fairValue.trim() : null,
        body_md: bodyMd,
      });
      if (asset.id === aid && seq === saveSeq) {
        thesisUpdatedAt = saved.updated_at;
        thesisSaveState = 'saved';
      }
    } catch (err) {
      if (asset.id === aid && seq === saveSeq) {
        thesisSaveState = 'error';
        thesisError = err instanceof Error ? err.message : 'Failed to save thesis';
      }
    }
  }

  function scheduleThesisSave() {
    saveSeq += 1;
    thesisSaveState = 'dirty';
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      void persistThesis();
    }, 700);
  }

  function applyBiotechTemplate() {
    if (bodyMd.trim() && !confirm('Append the Biotech Thesis template to your current notes?')) {
      return;
    }
    bodyMd = bodyMd.trim() ? `${bodyMd.trimEnd()}\n\n${BIOTECH_THESIS_TEMPLATE}` : BIOTECH_THESIS_TEMPLATE;
    scheduleThesisSave();
  }

  // ---- Journal handlers ----
  function openNewNoteForm() {
    editingNoteId = null;
    noteDate = new Date().toISOString().slice(0, 10);
    noteCategory = 'general';
    noteTitle = '';
    noteBody = '';
    noteProgramId = '';
    noteCatalystId = '';
    noteFilingAcc = '';
    showNoteForm = true;
    refreshNoteLinkOptions(asset.id);
  }

  function startEditNote(note: ResearchNote) {
    editingNoteId = note.id;
    noteDate = note.note_date;
    noteCategory = note.category;
    noteTitle = note.title;
    noteBody = note.body_md;
    noteProgramId = note.program_id ?? '';
    noteCatalystId = note.catalyst_id ?? '';
    noteFilingAcc = note.filing_accession ?? '';
    showNoteForm = true;
    refreshNoteLinkOptions(asset.id);
  }

  function programNameById(id?: string | null): string | null {
    if (!id) return null;
    return linkPrograms.find((p) => p.id === id)?.name ?? 'Program';
  }

  function catalystTitleById(id?: string | null): string | null {
    if (!id) return null;
    const c = linkCatalysts.find((row) => row.id === id);
    return c ? `${c.date_label} · ${c.title}` : 'Catalyst';
  }

  function filingLabelByAcc(acc?: string | null): string | null {
    if (!acc) return null;
    const f = linkFilings.find((row) => row.accession_number === acc);
    return f ? `${f.form_type} (${f.filing_date})` : acc;
  }

  function sortNotes(list: ResearchNote[]): ResearchNote[] {
    return [...list].sort(
      (a, b) => b.note_date.localeCompare(a.note_date) || b.id.localeCompare(a.id),
    );
  }

  async function submitNote(e: Event) {
    e.preventDefault();
    if (!noteTitle.trim()) return;
    noteBusy = true;
    const aid = asset.id;
    try {
      if (editingNoteId) {
        const updated = await researchApi.updateNote(editingNoteId, {
          note_date: noteDate,
          category: noteCategory,
          title: noteTitle.trim(),
          body_md: noteBody,
          program_id: noteProgramId,
          catalyst_id: noteCatalystId,
          filing_accession: noteFilingAcc,
        });
        if (asset.id === aid) {
          notes = sortNotes(notes.map((n) => (n.id === updated.id ? updated : n)));
        }
        onToast?.('Journal entry updated');
      } else {
        const created = await researchApi.createNote(aid, {
          note_date: noteDate,
          category: noteCategory,
          title: noteTitle.trim(),
          body_md: noteBody,
          program_id: noteProgramId || undefined,
          catalyst_id: noteCatalystId || undefined,
          filing_accession: noteFilingAcc || undefined,
        });
        if (asset.id === aid) {
          notes = sortNotes([created, ...notes]);
        }
        onToast?.('Journal entry added');
      }
      showNoteForm = false;
      editingNoteId = null;
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to save journal entry');
    } finally {
      noteBusy = false;
    }
  }

  let confirmDeleteNoteId = $state<string | null>(null);
  let deletingNoteId = $state<string | null>(null);
  let confirmDeleteRatingId = $state<string | null>(null);
  let deletingRatingId = $state<string | null>(null);

  async function removeNote(id: string) {
    if (deletingNoteId) return;
    deletingNoteId = id;
    try {
      await researchApi.deleteNote(id);
      notes = notes.filter((n) => n.id !== id);
      if (confirmDeleteNoteId === id) confirmDeleteNoteId = null;
      onToast?.('Journal entry deleted');
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to delete entry');
    } finally {
      deletingNoteId = null;
    }
  }

  // ---- Analyst Ratings handlers ----
  async function submitRating(e: Event) {
    e.preventDefault();
    if (!ratingFirm.trim() || !ratingLabel.trim()) return;
    ratingBusy = true;
    const aid = asset.id;
    try {
      const created = await researchApi.createAnalystRating(aid, {
        firm: ratingFirm.trim(),
        rating: ratingLabel.trim(),
        action: ratingAction,
        price_target: ratingTarget.trim() || null,
        prior_price_target: ratingPriorTarget.trim() || null,
        rating_date: ratingDate,
        notes: ratingNotes.trim() || undefined,
      });
      if (asset.id === aid) {
        ratings = [created, ...ratings].sort(
          (a, b) => b.rating_date.localeCompare(a.rating_date) || b.id.localeCompare(a.id),
        );
      }
      ratingFirm = '';
      ratingTarget = '';
      ratingPriorTarget = '';
      ratingNotes = '';
      showRatingForm = false;
      onToast?.('Bank price target added');
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to add bank rating');
    } finally {
      ratingBusy = false;
    }
  }

  async function removeRating(id: string) {
    if (deletingRatingId) return;
    deletingRatingId = id;
    try {
      await researchApi.deleteAnalystRating(id);
      ratings = ratings.filter((r) => r.id !== id);
      if (confirmDeleteRatingId === id) confirmDeleteRatingId = null;
      onToast?.('Rating removed');
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to remove rating');
    } finally {
      deletingRatingId = null;
    }
  }
</script>

<div class="res-pane">
  <div class="res-subtabs" role="tablist">
    <button
      type="button"
      class="res-subtab"
      class:active={subTab === 'thesis'}
      onclick={() => (subTab = 'thesis')}
    >
      Thesis &amp; Journal
    </button>
    <button
      type="button"
      class="res-subtab"
      class:active={subTab === 'scorecard'}
      onclick={() => (subTab = 'scorecard')}
    >
      7-Rule Scorecard
    </button>
    <button
      type="button"
      class="res-subtab"
      class:active={subTab === 'pipeline'}
      onclick={() => (subTab = 'pipeline')}
    >
      Pipeline &amp; Trials
    </button>
    <button
      type="button"
      class="res-subtab"
      class:active={subTab === 'catalysts'}
      onclick={() => (subTab = 'catalysts')}
    >
      Catalysts
    </button>
    <button
      type="button"
      class="res-subtab"
      class:active={subTab === 'filings'}
      onclick={() => (subTab = 'filings')}
    >
      Filings &amp; Runway
    </button>
  </div>

  <div class="res-scroll">
    {#if subTab === 'thesis'}
      <!-- 1. LIVING THESIS -->
      <section class="res-card">
        <div class="res-card-head">
          <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
            <span class="micro-label">Living Thesis · {sym}</span>
            {#if thesisLoading}
              <span class="dim" style="font-size:12px">Loading…</span>
            {:else if thesisSaveState === 'saving'}
              <span class="dim" style="font-size:12px">Saving…</span>
            {:else if thesisSaveState === 'dirty'}
              <span class="muted" style="font-size:12px">Unsaved edits…</span>
            {:else if thesisSaveState === 'saved'}
              <span class="up" style="font-size:12px">Saved</span>
            {:else if thesisUpdatedAt}
              <span class="dim mono" style="font-size:11.5px">
                Updated {thesisUpdatedAt.slice(0, 10)}
              </span>
            {/if}
          </div>

          <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
            <div class="mode-seg">
              <button
                type="button"
                class="mode-seg-btn"
                class:active={editorView === 'edit'}
                onclick={() => (editorView = 'edit')}
              >
                Edit
              </button>
              <button
                type="button"
                class="mode-seg-btn"
                class:active={editorView === 'split'}
                onclick={() => (editorView = 'split')}
              >
                Split
              </button>
              <button
                type="button"
                class="mode-seg-btn"
                class:active={editorView === 'preview'}
                onclick={() => (editorView = 'preview')}
              >
                Preview
              </button>
            </div>
            <button type="button" class="btn" onclick={applyBiotechTemplate}>
              Biotech Template
            </button>
            <button
              type="button"
              class="btn btn-primary"
              onclick={() => void persistThesis()}
              disabled={thesisSaveState === 'saving'}
            >
              Save
            </button>
          </div>
        </div>

        {#if thesisError}
          <div class="form-error">{thesisError}</div>
        {/if}

        <div class="res-meta-bar">
          <div class="res-field">
            <label for="thesis-stance">Stance</label>
            <select
              id="thesis-stance"
              class="input"
              bind:value={stance}
              onchange={scheduleThesisSave}
            >
              <option value="bullish">Bullish</option>
              <option value="neutral">Neutral</option>
              <option value="bearish">Bearish</option>
              <option value="watching">Watching</option>
            </select>
          </div>

          <div class="res-field">
            <label for="thesis-conviction">Conviction</label>
            <select
              id="thesis-conviction"
              class="input"
              bind:value={conviction}
              onchange={scheduleThesisSave}
            >
              <option value="high">High</option>
              <option value="medium">Medium</option>
              <option value="low">Low</option>
              <option value="speculative">Speculative</option>
              <option value="pass">Pass</option>
            </select>
          </div>

          <div class="res-field">
            <label for="thesis-fv">Personal Fair Value ({asset.currency})</label>
            <input
              id="thesis-fv"
              class="input mono"
              type="text"
              inputmode="decimal"
              bind:value={fairValue}
              oninput={scheduleThesisSave}
              placeholder="e.g. 95.00"
            />
          </div>

          <div class="res-field">
            <span class="micro-label" style="font-size:11px">Implied Upside vs Wall St.</span>
            <div class="mono" style="font-size:13px;padding:6px 0;display:flex;gap:10px;flex-wrap:wrap">
              <span>
                You:
                {#if personalUpsidePct !== null}
                  <strong class={signClass(personalUpsidePct)}>
                    {fmtPct(personalUpsidePct)}
                  </strong>
                {:else}
                  <span class="dim">—</span>
                {/if}
              </span>
              <span class="dim">·</span>
              <span>
                Street:
                {#if fundamentals?.target_mean}
                  <strong>{fmtMoney(fundamentals.target_mean, asset.currency)}</strong>
                  {#if consensusUpsidePct !== null}
                    <span class={signClass(consensusUpsidePct)}>
                      ({fmtPct(consensusUpsidePct)})
                    </span>
                  {/if}
                {:else}
                  <span class="dim">—</span>
                {/if}
              </span>
            </div>
          </div>
        </div>

        <div class="res-split" class:single={editorView !== 'split'}>
          {#if editorView !== 'preview'}
            <textarea
              class="res-textarea"
              bind:value={bodyMd}
              oninput={scheduleThesisSave}
              placeholder="Write your living investment thesis in Markdown (headings, bullet lists, links, kill criteria)…"
            ></textarea>
          {/if}
          {#if editorView !== 'edit'}
            <!-- Safe: renderSafeMarkdown strictly HTML-escapes all raw input before formatting -->
            <div class="md-preview">
              {@html renderedThesis}
            </div>
          {/if}
        </div>
      </section>

      <!-- 2. WALL STREET CONSENSUS & BANK TARGETS -->
      <section class="res-card">
        <div class="res-card-head">
          <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
            <span class="micro-label">Wall Street Ratings &amp; Bank Price Targets</span>
            {#if fundamentals?.recommendation_key}
              {@const badge = recBadge(fundamentals.recommendation_key)}
              <span class="consensus-pill {badge.cls}">{badge.label}</span>
            {/if}
            {#if fundamentals?.analyst_count}
              <span class="dim mono" style="font-size:12px">
                {fundamentals.analyst_count} analysts
              </span>
            {/if}
          </div>
          <button
            type="button"
            class="btn"
            onclick={() => (showRatingForm = !showRatingForm)}
          >
            {showRatingForm ? 'Cancel' : '+ Add Bank Target'}
          </button>
        </div>

        {#if fundamentals?.target_low || fundamentals?.target_mean || fundamentals?.target_high}
          <div class="res-meta-bar">
            <div class="m-cell">
              <span class="m-k">Low Target</span>
              <span class="m-v mono">
                {fundamentals.target_low ? fmtMoney(fundamentals.target_low, asset.currency) : '—'}
              </span>
            </div>
            <div class="m-cell">
              <span class="m-k">Mean Target</span>
              <span class="m-v mono">
                {fundamentals.target_mean ? fmtMoney(fundamentals.target_mean, asset.currency) : '—'}
              </span>
            </div>
            <div class="m-cell">
              <span class="m-k">Median Target</span>
              <span class="m-v mono">
                {fundamentals.target_median
                  ? fmtMoney(fundamentals.target_median, asset.currency)
                  : '—'}
              </span>
            </div>
            <div class="m-cell">
              <span class="m-k">High Target</span>
              <span class="m-v mono">
                {fundamentals.target_high ? fmtMoney(fundamentals.target_high, asset.currency) : '—'}
              </span>
            </div>
          </div>
        {/if}

        {#if showRatingForm}
          <form
            onsubmit={submitRating}
            style="display:grid;grid-template-columns:repeat(auto-fit,minmax(140px,1fr));gap:8px;padding:10px;border:1px solid var(--border);border-radius:4px;background:var(--bg)"
          >
            <div class="res-field">
              <label for="ar-firm">Bank / Firm</label>
              <input
                id="ar-firm"
                class="input"
                bind:value={ratingFirm}
                placeholder="Leerink Partners"
                required
              />
            </div>
            <div class="res-field">
              <label for="ar-rating">Rating</label>
              <input
                id="ar-rating"
                class="input"
                bind:value={ratingLabel}
                placeholder="Buy / Outperform"
                required
              />
            </div>
            <div class="res-field">
              <label for="ar-action">Action</label>
              <select id="ar-action" class="input" bind:value={ratingAction}>
                <option value="initiated">Initiated</option>
                <option value="upgraded">Upgraded</option>
                <option value="downgraded">Downgraded</option>
                <option value="maintained">Maintained</option>
                <option value="reiterated">Reiterated</option>
              </select>
            </div>
            <div class="res-field">
              <label for="ar-pt">Price Target</label>
              <input
                id="ar-pt"
                class="input mono"
                bind:value={ratingTarget}
                placeholder="95.00"
              />
            </div>
            <div class="res-field">
              <label for="ar-prior">Prior PT</label>
              <input
                id="ar-prior"
                class="input mono"
                bind:value={ratingPriorTarget}
                placeholder="85.00"
              />
            </div>
            <div class="res-field">
              <label for="ar-date">Date</label>
              <input id="ar-date" class="input mono" type="date" bind:value={ratingDate} />
            </div>
            <div class="res-field" style="grid-column:1 / -1">
              <label for="ar-notes">Notes (optional)</label>
              <div style="display:flex;gap:8px">
                <input
                  id="ar-notes"
                  class="input"
                  style="flex:1"
                  bind:value={ratingNotes}
                  placeholder="Key rationale from analyst note…"
                />
                <button type="submit" class="btn btn-primary" disabled={ratingBusy}>
                  {ratingBusy ? 'Adding…' : 'Add'}
                </button>
              </div>
            </div>
          </form>
        {/if}

        {#if ratings.length === 0}
          <div class="dim" style="font-size:13px">
            No per-bank targets recorded yet. Add Wall Street analyst notes manually (or connect a
            paid ratings provider later).
          </div>
        {:else}
          <div style="overflow-x:auto">
            <table class="data-table">
              <thead>
                <tr>
                  <th>Date</th>
                  <th>Firm</th>
                  <th>Action</th>
                  <th>Rating</th>
                  <th class="num">Target</th>
                  <th class="num">Prior</th>
                  <th>Notes</th>
                  <th></th>
                </tr>
              </thead>
              <tbody>
                {#each ratings as r (r.id)}
                  <tr>
                    <td class="mono muted">{r.rating_date}</td>
                    <td style="font-weight:500">{r.firm}</td>
                    <td style="text-transform:capitalize">{r.action}</td>
                    <td>{r.rating}</td>
                    <td class="num mono">
                      {r.price_target ? fmtMoney(r.price_target, asset.currency) : '—'}
                    </td>
                    <td class="num mono muted">
                      {r.prior_price_target ? fmtMoney(r.prior_price_target, asset.currency) : '—'}
                    </td>
                    <td class="muted" style="max-width:260px">{r.notes ?? '—'}</td>
                    <td class="num">
                      {#if confirmDeleteRatingId === r.id}
                        <span class="inline-confirm">
                          <button
                            type="button"
                            class="btn btn-xs btn-danger"
                            disabled={deletingRatingId === r.id}
                            onclick={() => removeRating(r.id)}
                          >
                            {deletingRatingId === r.id ? 'Deleting…' : 'Delete'}
                          </button>
                          <button
                            type="button"
                            class="btn btn-xs"
                            disabled={deletingRatingId === r.id}
                            onclick={() => (confirmDeleteRatingId = null)}
                          >
                            Cancel
                          </button>
                        </span>
                      {:else}
                        <button
                          type="button"
                          class="icon-btn sm"
                          title="Delete rating"
                          onclick={() => (confirmDeleteRatingId = r.id)}
                        >
                          ×
                        </button>
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </section>

      <!-- 3. DATED RESEARCH JOURNAL -->
      <section class="res-card">
        <div class="res-card-head">
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
            <span class="micro-label">Research Journal ({filteredNotes.length})</span>
            <select
              class="input"
              style="height:28px;font-size:12px;width:auto"
              bind:value={noteFilter}
              aria-label="Filter journal by category"
            >
              <option value="all">All Categories</option>
              {#each NOTE_CATEGORIES as c (c.id)}
                <option value={c.id}>{c.label}</option>
              {/each}
            </select>
          </div>
          <button
            type="button"
            class="btn btn-primary"
            onclick={() => (showNoteForm ? (showNoteForm = false) : openNewNoteForm())}
          >
            {showNoteForm ? 'Cancel' : '+ Log Entry'}
          </button>
        </div>

        {#if showNoteForm}
          <form
            onsubmit={submitNote}
            style="display:flex;flex-direction:column;gap:10px;padding:12px;border:1px solid var(--border);border-radius:4px;background:var(--bg)"
          >
            <div style="display:grid;grid-template-columns:150px 160px 1fr;gap:8px">
              <div class="res-field">
                <label for="jn-date">Date</label>
                <input id="jn-date" class="input mono" type="date" bind:value={noteDate} required />
              </div>
              <div class="res-field">
                <label for="jn-cat">Category</label>
                <select id="jn-cat" class="input" bind:value={noteCategory}>
                  {#each NOTE_CATEGORIES as c (c.id)}
                    <option value={c.id}>{c.label}</option>
                  {/each}
                </select>
              </div>
              <div class="res-field">
                <label for="jn-title">Title</label>
                <input
                  id="jn-title"
                  class="input"
                  bind:value={noteTitle}
                  placeholder="e.g. Phase 2b readout takeaways"
                  required
                />
              </div>
            </div>
            <textarea
              class="res-textarea"
              style="min-height:110px"
              bind:value={noteBody}
              placeholder="Markdown details, quotes from call, key figures…"
            ></textarea>
            {#if linkPrograms.length > 0 || linkCatalysts.length > 0 || linkFilings.length > 0 || noteProgramId || noteCatalystId || noteFilingAcc}
              <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:8px">
                {#if linkPrograms.length > 0 || noteProgramId}
                  <div class="res-field">
                    <label for="jn-prog">Linked Program</label>
                    <select id="jn-prog" class="input" bind:value={noteProgramId}>
                      <option value="">None</option>
                      {#if noteProgramId && !linkPrograms.some((p) => p.id === noteProgramId)}
                        <option value={noteProgramId}>Current linked program</option>
                      {/if}
                      {#each linkPrograms as p (p.id)}
                        <option value={p.id}>{p.name} ({p.stage})</option>
                      {/each}
                    </select>
                  </div>
                {/if}
                {#if linkCatalysts.length > 0 || noteCatalystId}
                  <div class="res-field">
                    <label for="jn-cat-link">Linked Catalyst</label>
                    <select id="jn-cat-link" class="input" bind:value={noteCatalystId}>
                      <option value="">None</option>
                      {#if noteCatalystId && !linkCatalysts.some((c) => c.id === noteCatalystId)}
                        <option value={noteCatalystId}>Current linked catalyst</option>
                      {/if}
                      {#each linkCatalysts as c (c.id)}
                        <option value={c.id}>{c.date_label} · {c.title}</option>
                      {/each}
                    </select>
                  </div>
                {/if}
                {#if linkFilings.length > 0 || noteFilingAcc}
                  <div class="res-field">
                    <label for="jn-filing">Linked SEC Filing</label>
                    <select id="jn-filing" class="input" bind:value={noteFilingAcc}>
                      <option value="">None</option>
                      {#if noteFilingAcc && !linkFilings.some((f) => f.accession_number === noteFilingAcc)}
                        <option value={noteFilingAcc}>{noteFilingAcc} (older filing)</option>
                      {/if}
                      {#each linkFilings as f (f.accession_number)}
                        <option value={f.accession_number}>{f.form_type} · {f.filing_date}</option>
                      {/each}
                    </select>
                  </div>
                {/if}
              </div>
            {/if}
            <div style="display:flex;justify-content:flex-end;gap:8px">
              <button type="button" class="btn" onclick={() => (showNoteForm = false)}>
                Cancel
              </button>
              <button type="submit" class="btn btn-primary" disabled={noteBusy}>
                {noteBusy ? 'Saving…' : editingNoteId ? 'Update Entry' : 'Save Entry'}
              </button>
            </div>
          </form>
        {/if}

        {#if filteredNotes.length === 0}
          <div class="dim" style="font-size:13px">
            No journal entries yet. Log trial readouts, earnings calls, filings, or thesis updates.
          </div>
        {:else}
          <div class="journal-list">
            {#each filteredNotes as n (n.id)}
              <article class="journal-item">
                <div class="journal-item-head">
                  <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
                    <span class="mono muted" style="font-size:12px">{n.note_date}</span>
                    <span class="journal-cat">{categoryLabel(n.category)}</span>
                    <strong style="font-size:13.5px">{n.title}</strong>
                  </div>
                  <div style="display:flex;gap:4px">
                    <button
                      type="button"
                      class="btn"
                      style="padding:2px 8px;font-size:11.5px"
                      onclick={() => startEditNote(n)}
                    >
                      Edit
                    </button>
                    {#if confirmDeleteNoteId === n.id}
                      <span class="inline-confirm">
                        <button
                          type="button"
                          class="btn btn-xs btn-danger"
                          disabled={deletingNoteId === n.id}
                          onclick={() => removeNote(n.id)}
                        >
                          {deletingNoteId === n.id ? 'Deleting…' : 'Delete'}
                        </button>
                        <button
                          type="button"
                          class="btn btn-xs"
                          disabled={deletingNoteId === n.id}
                          onclick={() => (confirmDeleteNoteId = null)}
                        >
                          Cancel
                        </button>
                      </span>
                    {:else}
                      <button
                        type="button"
                        class="icon-btn sm"
                        title="Delete entry"
                        onclick={() => (confirmDeleteNoteId = n.id)}
                      >
                        ×
                      </button>
                    {/if}
                  </div>
                </div>
                {#if n.program_id || n.catalyst_id || n.filing_accession}
                  <div style="display:flex;gap:6px;flex-wrap:wrap;margin-top:4px">
                    {#if n.program_id}
                      <button
                        type="button"
                        class="btn btn-xs"
                        onclick={() => (subTab = 'pipeline')}
                      >
                        Program: {programNameById(n.program_id)}
                      </button>
                    {/if}
                    {#if n.catalyst_id}
                      <button
                        type="button"
                        class="btn btn-xs"
                        onclick={() => (subTab = 'catalysts')}
                      >
                        Catalyst: {catalystTitleById(n.catalyst_id)}
                      </button>
                    {/if}
                    {#if n.filing_accession}
                      <button
                        type="button"
                        class="btn btn-xs mono"
                        onclick={() => (subTab = 'filings')}
                      >
                        Filing: {filingLabelByAcc(n.filing_accession)}
                      </button>
                    {/if}
                  </div>
                {/if}
                {#if n.body_md.trim()}
                  <div class="md-preview" style="min-height:0;padding:8px 10px">
                    {@html renderSafeMarkdown(n.body_md)}
                  </div>
                {/if}
              </article>
            {/each}
          </div>
        {/if}
      </section>
    {:else if subTab === 'scorecard'}
      <TickerScorecardPanel {asset} {onToast} />
    {:else if subTab === 'filings'}
      <TickerFilingsRunway {asset} {onOpenFund} {onToast} />
    {:else if subTab === 'pipeline'}
      <TickerPipelineView
        {asset}
        {onToast}
        onCreateCatalystFromTrial={handleCreateCatalystFromTrial}
      />
    {:else}
      <TickerCatalystsView
        {asset}
        draft={pendingCatalystDraft}
        onDraftConsumed={() => (pendingCatalystDraft = null)}
        onChanged={onCatalystsChanged}
        {onToast}
      />
    {/if}
  </div>
</div>
