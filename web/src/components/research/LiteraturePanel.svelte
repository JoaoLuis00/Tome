<script lang="ts">
  import { researchApi } from '../../lib/researchApi';
  import { forensicsApi } from '../../lib/forensicsApi';
  import type {
    LiteratureMethodsHintsResponse,
    LiteratureMethodsSource,
  } from '../../lib/forensicsTypes';
  import {
    PUBLICATION_SOURCE_LABELS,
    type LiteraturePaper,
    type LiteratureSearchHit,
    type PreclinicalRigorChecklist,
  } from '../../lib/researchTypes';

  interface Props {
    assetId?: string;
    programId?: string;
    targetId?: string;
    defaultQuery?: string;
    heading?: string;
    initialPapers?: LiteraturePaper[] | null;
    onPapersChanged?: (papers: LiteraturePaper[]) => void;
    onToast?: (msg: string) => void;
  }

  let {
    assetId,
    programId,
    targetId,
    defaultQuery = '',
    heading = 'Literature & Preclinical Rigor (Europe PMC)',
    initialPapers = null,
    onPapersChanged,
    onToast,
  }: Props = $props();

  const RIGOR_FIELDS: { key: keyof Omit<PreclinicalRigorChecklist, 'notes'>; label: string }[] = [
    { key: 'independent_replication', label: 'Independent replication (external lab)' },
    { key: 'randomized', label: 'Randomized preclinical arms' },
    { key: 'blinded_assessment', label: 'Blinded outcome assessment' },
    { key: 'sample_size_justified', label: 'Sample size / power justified' },
    { key: 'human_primary_cells_or_pdx', label: 'Human primary cells / PDX model' },
    { key: 'dose_response_and_pk_pd', label: 'Dose-response & PK/PD bridge' },
    { key: 'peer_reviewed', label: 'Peer-reviewed publication' },
  ];

  let papers = $state<LiteraturePaper[]>([]);
  let loading = $state(false);
  let syncing = $state(false);
  let error = $state<string | null>(null);

  // Live Europe PMC search state
  let searchOpen = $state(false);
  let searchQuery = $state('');
  let searching = $state(false);
  let searchHits = $state<LiteratureSearchHit[]>([]);
  let searchError = $state<string | null>(null);
  let savingKeys = $state<Set<string>>(new Set());
  let searchSeq = 0;

  // Manual paper form state
  let manualOpen = $state(false);
  let manualTitle = $state('');
  let manualAuthors = $state('');
  let manualJournal = $state('');
  let manualYear = $state('');
  let manualDoi = $state('');
  let manualUrl = $state('');
  let manualPreprint = $state(false);
  let savingManual = $state(false);

  // Expanded abstract & rigor checklist editors
  let expandedAbstracts = $state<Record<string, boolean>>({});
  let editingRigorId = $state<string | null>(null);
  let rigorDraft = $state<PreclinicalRigorChecklist>({ notes: '' });
  let savingRigor = $state(false);
  let deletingIds = $state<Set<string>>(new Set());

  // Phase 8C: on-demand OA Methods hints
  let methodsOpen = $state<Record<string, boolean>>({});
  let methodsCache = $state<Record<string, LiteratureMethodsHintsResponse>>({});
  let methodsLoading = $state<Record<string, boolean>>({});
  let methodsError = $state<Record<string, string | null>>({});

  const savedKeys = $derived(new Set(papers.map((p) => p.external_key.toLowerCase())));

  function currentScopeKey(): string {
    return `${assetId ?? ''}|${programId ?? ''}|${targetId ?? ''}`;
  }

  function safeHttpUrl(raw?: string | null): string | null {
    if (!raw) return null;
    const trimmed = raw.trim();
    if (!trimmed) return null;
    try {
      const parsed = new URL(trimmed);
      if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
        return parsed.toString();
      }
      return null;
    } catch {
      return null;
    }
  }

  let lastScopeKey: string | null = null;
  $effect(() => {
    const _a = assetId;
    const _p = programId;
    const _t = targetId;
    const scopeKey = `${_a ?? ''}|${_p ?? ''}|${_t ?? ''}`;

    if (scopeKey !== lastScopeKey) {
      lastScopeKey = scopeKey;
      searchSeq += 1;
      searching = false;
      searchQuery = '';
      searchHits = [];
      searchError = null;
      editingRigorId = null;
      expandedAbstracts = {};
      methodsOpen = {};
      methodsCache = {};
      methodsLoading = {};
      methodsError = {};
      error = null;
    }

    if (initialPapers !== null) {
      papers = initialPapers;
      loading = false;
      return;
    }
    let cancelled = false;
    loading = true;
    error = null;
    researchApi
      .listLiterature({
        asset_id: _a,
        program_id: _p,
        target_id: _t,
        limit: 100,
      })
      .then((rows) => {
        if (!cancelled) papers = rows;
      })
      .catch((err) => {
        if (!cancelled) {
          error = err instanceof Error ? err.message : 'Failed to load literature';
        }
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  function rigorGradeClass(grade?: string | null): string {
    switch ((grade ?? '').toUpperCase()) {
      case 'A':
        return 'grade-a';
      case 'B':
        return 'grade-b';
      case 'C':
        return 'grade-c';
      case 'D':
        return 'grade-d';
      default:
        return 'grade-f';
    }
  }

  async function handleAutoSync() {
    const scopeKey = currentScopeKey();
    syncing = true;
    error = null;
    try {
      const resp = await researchApi.syncLiterature({
        asset_id: assetId,
        program_id: programId,
        target_id: targetId,
        limit: 10,
      });
      if (currentScopeKey() !== scopeKey) return;
      papers = resp.papers;
      onPapersChanged?.(resp.papers);
      if (resp.errors.length > 0 && resp.synced === 0) {
        error = resp.errors[0];
      } else {
        onToast?.(`Synced ${resp.synced} paper${resp.synced === 1 ? '' : 's'} from Europe PMC`);
      }
    } catch (err) {
      if (currentScopeKey() === scopeKey) {
        error = err instanceof Error ? err.message : 'Europe PMC sync failed';
      }
    } finally {
      if (currentScopeKey() === scopeKey) {
        syncing = false;
      }
    }
  }

  async function handleLiveSearch(e?: SubmitEvent) {
    e?.preventDefault();
    const q = searchQuery.trim();
    if (!q) return;
    const seq = ++searchSeq;
    searching = true;
    searchError = null;
    try {
      const hits = await researchApi.searchLiterature(q, 15);
      if (seq !== searchSeq) return;
      searchHits = hits;
    } catch (err) {
      if (seq !== searchSeq) return;
      searchError = err instanceof Error ? err.message : 'Europe PMC search failed';
      searchHits = [];
    } finally {
      if (seq === searchSeq) {
        searching = false;
      }
    }
  }

  async function saveSearchHit(hit: LiteratureSearchHit) {
    const scopeKey = currentScopeKey();
    const nextSaving = new Set(savingKeys);
    nextSaving.add(hit.external_key);
    savingKeys = nextSaving;
    try {
      const saved = await researchApi.saveLiterature({
        ...hit,
        asset_id: assetId ?? null,
        program_id: programId ?? null,
        target_id: targetId ?? null,
        query_tag: 'manual_search',
      });
      if (currentScopeKey() !== scopeKey) return;
      const next = [saved, ...papers.filter((p) => p.id !== saved.id)];
      papers = next;
      onPapersChanged?.(next);
      onToast?.('Saved paper to research library');
    } catch (err) {
      if (currentScopeKey() === scopeKey) {
        error = err instanceof Error ? err.message : 'Failed to save paper';
      }
    } finally {
      const done = new Set(savingKeys);
      done.delete(hit.external_key);
      savingKeys = done;
    }
  }

  async function handleSaveManual(e: SubmitEvent) {
    e.preventDefault();
    if (!manualTitle.trim()) return;
    const scopeKey = currentScopeKey();
    const rawYear = String(manualYear ?? '').trim();
    let parsedYear: number | null = null;
    if (rawYear) {
      const n = Number(rawYear);
      if (!Number.isInteger(n) || n < 1800 || n > 2200) {
        error = 'Publication year must be a valid 4-digit integer (e.g. 2026).';
        return;
      }
      parsedYear = n;
    }
    const rawUrl = manualUrl.trim();
    if (rawUrl && !safeHttpUrl(rawUrl)) {
      error = 'URL must start with http:// or https://';
      return;
    }

    savingManual = true;
    error = null;
    try {
      const saved = await researchApi.saveLiterature({
        asset_id: assetId ?? null,
        program_id: programId ?? null,
        target_id: targetId ?? null,
        title: manualTitle.trim(),
        authors: manualAuthors.trim(),
        journal: manualJournal.trim() || null,
        pub_year: parsedYear,
        doi: manualDoi.trim() || null,
        url: rawUrl || null,
        source: manualPreprint ? 'bio_rxiv' : 'pub_med',
        is_preprint: manualPreprint,
        query_tag: 'manual',
      });
      if (currentScopeKey() !== scopeKey) return;
      const next = [saved, ...papers.filter((p) => p.id !== saved.id)];
      papers = next;
      onPapersChanged?.(next);
      manualTitle = '';
      manualAuthors = '';
      manualJournal = '';
      manualYear = '';
      manualDoi = '';
      manualUrl = '';
      manualPreprint = false;
      manualOpen = false;
      onToast?.('Added paper');
    } catch (err) {
      if (currentScopeKey() === scopeKey) {
        error = err instanceof Error ? err.message : 'Failed to add paper';
      }
    } finally {
      savingManual = false;
    }
  }

  function openRigorEditor(paper: LiteraturePaper) {
    if (editingRigorId === paper.id) {
      editingRigorId = null;
      return;
    }
    editingRigorId = paper.id;
    const hasExisting = paper.preclinical_rigor != null;
    rigorDraft = {
      sample_size_justified: paper.preclinical_rigor?.sample_size_justified ?? null,
      randomized: paper.preclinical_rigor?.randomized ?? null,
      blinded_assessment: paper.preclinical_rigor?.blinded_assessment ?? null,
      independent_replication: paper.preclinical_rigor?.independent_replication ?? null,
      human_primary_cells_or_pdx: paper.preclinical_rigor?.human_primary_cells_or_pdx ?? null,
      dose_response_and_pk_pd: paper.preclinical_rigor?.dose_response_and_pk_pd ?? null,
      peer_reviewed: hasExisting
        ? (paper.preclinical_rigor?.peer_reviewed ?? null)
        : (paper.is_preprint ? false : true),
      notes: paper.preclinical_rigor?.notes ?? '',
    };
  }

  function setRigorField(
    key: keyof Omit<PreclinicalRigorChecklist, 'notes'>,
    val: boolean | null,
  ) {
    rigorDraft = { ...rigorDraft, [key]: val };
  }

  async function saveRigor(paper: LiteraturePaper) {
    const scopeKey = currentScopeKey();
    savingRigor = true;
    try {
      const updated = await researchApi.updateLiteratureRigor(paper.id, rigorDraft);
      if (currentScopeKey() !== scopeKey) return;
      const next = papers.map((p) => (p.id === updated.id ? updated : p));
      papers = next;
      onPapersChanged?.(next);
      if (editingRigorId === paper.id) {
        editingRigorId = null;
      }
      onToast?.('Saved preclinical rigor checklist');
    } catch (err) {
      if (currentScopeKey() === scopeKey) {
        error = err instanceof Error ? err.message : 'Failed to save checklist';
      }
    } finally {
      savingRigor = false;
    }
  }

  async function clearRigor(paper: LiteraturePaper) {
    const scopeKey = currentScopeKey();
    savingRigor = true;
    try {
      const updated = await researchApi.updateLiteratureRigor(paper.id, null);
      if (currentScopeKey() !== scopeKey) return;
      const next = papers.map((p) => (p.id === updated.id ? updated : p));
      papers = next;
      onPapersChanged?.(next);
      if (editingRigorId === paper.id) {
        editingRigorId = null;
      }
    } catch (err) {
      if (currentScopeKey() === scopeKey) {
        error = err instanceof Error ? err.message : 'Failed to clear checklist';
      }
    } finally {
      savingRigor = false;
    }
  }

  async function removePaper(paper: LiteraturePaper) {
    const scopeKey = currentScopeKey();
    const nextDel = new Set(deletingIds);
    nextDel.add(paper.id);
    deletingIds = nextDel;
    try {
      await researchApi.deleteLiterature(paper.id);
      if (currentScopeKey() !== scopeKey) return;
      const next = papers.filter((p) => p.id !== paper.id);
      papers = next;
      onPapersChanged?.(next);
    } catch (err) {
      if (currentScopeKey() === scopeKey) {
        error = err instanceof Error ? err.message : 'Failed to remove paper';
      }
    } finally {
      const done = new Set(deletingIds);
      done.delete(paper.id);
      deletingIds = done;
    }
  }

  function toggleSearch() {
    searchOpen = !searchOpen;
    if (searchOpen && !searchQuery && defaultQuery) {
      searchQuery = defaultQuery;
    }
  }

  function methodsSourceLabel(source: LiteratureMethodsSource): string {
    if (source === 'full_text_xml') return 'fullTextXML';
    if (source === 'abstract_fallback') return 'Abstract fallback';
    return 'Unavailable';
  }

  async function toggleMethods(paper: LiteraturePaper) {
    const id = paper.id;
    const nextOpen = !methodsOpen[id];
    methodsOpen = { ...methodsOpen, [id]: nextOpen };
    if (!nextOpen || methodsCache[id] || methodsLoading[id]) return;

    const scopeKey = currentScopeKey();
    methodsLoading = { ...methodsLoading, [id]: true };
    methodsError = { ...methodsError, [id]: null };
    try {
      const res = await forensicsApi.getLiteratureMethodsHints(id);
      if (currentScopeKey() !== scopeKey) return;
      methodsCache = { ...methodsCache, [id]: res };
    } catch (err) {
      if (currentScopeKey() !== scopeKey) return;
      methodsError = {
        ...methodsError,
        [id]: err instanceof Error ? err.message : 'Failed to load methods hints',
      };
    } finally {
      if (currentScopeKey() === scopeKey) {
        methodsLoading = { ...methodsLoading, [id]: false };
      }
    }
  }
</script>

<div class="lit-stack">
  <div class="tb-toolbar" style="margin-bottom:4px">
    <span class="micro-label">
      {heading} ({papers.length})
    </span>
    <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
      <button type="button" class="btn sm" disabled={syncing} onclick={handleAutoSync}>
        {syncing ? 'Syncing…' : 'Sync Europe PMC'}
      </button>
      <button type="button" class="btn sm" onclick={toggleSearch}>
        {searchOpen ? 'Close Search' : 'Search Europe PMC'}
      </button>
      <button type="button" class="btn sm" onclick={() => (manualOpen = !manualOpen)}>
        {manualOpen ? 'Cancel' : '+ Add Paper'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="form-error">{error}</div>
  {/if}

  {#if searchOpen}
    <form class="target-link-form" onsubmit={handleLiveSearch}>
      <input
        class="input"
        style="flex:1;min-width:200px"
        placeholder="Search PubMed / PMC / bioRxiv / medRxiv (e.g. KRAS G12D, NCT06068946)"
        bind:value={searchQuery}
      />
      <button type="submit" class="btn sm btn-primary" disabled={searching || !searchQuery.trim()}>
        {searching ? 'Searching…' : 'Search'}
      </button>
    </form>
    {#if searchError}
      <div class="form-error">{searchError}</div>
    {/if}
    {#if searchHits.length > 0}
      <div class="ot-search-results">
        {#each searchHits as hit (hit.external_key)}
          {@const already = savedKeys.has(hit.external_key.toLowerCase())}
          {@const isSaving = savingKeys.has(hit.external_key)}
          <div class="ot-hit-row">
            <div style="min-width:0;flex:1">
              <div style="font-weight:600;color:var(--fg)">{hit.title}</div>
              <div class="tb-meta-row" style="margin-top:2px">
                <span class="lit-source-pill" class:preprint={hit.is_preprint}>
                  {PUBLICATION_SOURCE_LABELS[hit.source]}
                </span>
                {#if hit.journal}<span>{hit.journal}</span>{/if}
                {#if hit.pub_year}<span class="mono">{hit.pub_year}</span>{/if}
                <span class="mono">{hit.cited_by_count} cites</span>
              </div>
            </div>
            <button
              type="button"
              class="btn sm"
              disabled={already || isSaving}
              onclick={() => saveSearchHit(hit)}
            >
              {already ? 'Saved' : isSaving ? 'Saving…' : 'Save'}
            </button>
          </div>
        {/each}
      </div>
    {/if}
  {/if}

  {#if manualOpen}
    <form class="override-drawer" onsubmit={handleSaveManual}>
      <div class="override-grid-2">
        <label class="res-field">
          <span class="micro-label">Paper Title *</span>
          <input class="input" placeholder="Preclinical characterization of..." bind:value={manualTitle} required />
        </label>
        <label class="res-field">
          <span class="micro-label">Authors</span>
          <input class="input" placeholder="Smith J, Lee K." bind:value={manualAuthors} />
        </label>
      </div>
      <div class="form-grid-4">
        <label class="res-field">
          <span class="micro-label">Journal / Server</span>
          <input class="input" placeholder="Nature Medicine / bioRxiv" bind:value={manualJournal} />
        </label>
        <label class="res-field">
          <span class="micro-label">Year</span>
          <input class="input mono" type="text" inputmode="numeric" placeholder="2026" bind:value={manualYear} />
        </label>
        <label class="res-field">
          <span class="micro-label">DOI</span>
          <input class="input mono" placeholder="10.1038/..." bind:value={manualDoi} />
        </label>
        <label class="res-field">
          <span class="micro-label">URL</span>
          <input class="input" placeholder="https://..." bind:value={manualUrl} />
        </label>
      </div>
      <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;margin-top:6px">
        <label style="display:inline-flex;align-items:center;gap:6px;font-size:12px">
          <input type="checkbox" bind:checked={manualPreprint} />
          <span>Preprint (bioRxiv / medRxiv — not yet peer reviewed)</span>
        </label>
        <button type="submit" class="btn sm btn-primary" disabled={savingManual || !manualTitle.trim()}>
          {savingManual ? 'Saving…' : 'Save Paper'}
        </button>
      </div>
    </form>
  {/if}

  {#if loading}
    <div class="muted" style="font-size:12.5px">Loading literature…</div>
  {:else if papers.length === 0}
    <div class="dim" style="font-size:12.5px">
      No literature saved yet. Click <strong>Sync Europe PMC</strong> to pull PubMed, PMC, bioRxiv, and medRxiv papers.
    </div>
  {:else}
    {#each papers as paper (paper.id)}
      {@const safeUrl = safeHttpUrl(paper.url)}
      <article class="lit-card">
        <div class="lit-card-head">
          <div style="min-width:0;flex:1">
            <div class="lit-title">
              {#if safeUrl}
                <a href={safeUrl} target="_blank" rel="noopener noreferrer" class="insp-link">
                  {paper.title} ↗
                </a>
              {:else}
                {paper.title}
              {/if}
            </div>
            <div class="tb-meta-row" style="margin-top:4px">
              <span class="lit-source-pill" class:preprint={paper.is_preprint}>
                {PUBLICATION_SOURCE_LABELS[paper.source]}
              </span>
              {#if paper.is_open_access}
                <span class="lit-source-pill oa">OA</span>
              {/if}
              {#if paper.journal}<span>{paper.journal}</span>{/if}
              {#if paper.pub_year}<span class="mono">{paper.pub_year}</span>{/if}
              {#if paper.authors}<span class="muted">{paper.authors}</span>{/if}
              <span class="mono">{paper.cited_by_count} cites</span>
              {#if paper.pmid}<span class="mono">PMID:{paper.pmid}</span>{/if}
              {#if paper.nct_id}<span class="trial-meta-chip mono">{paper.nct_id}</span>{/if}
            </div>
          </div>

          <div style="display:flex;align-items:center;gap:6px;flex-shrink:0">
            {#if paper.rigor_summary}
              <button
                type="button"
                class="rigor-pill {rigorGradeClass(paper.rigor_summary.grade)}"
                title="Preclinical rigor: {paper.rigor_summary.score}/100 ({paper.rigor_summary.passed_count}/{paper.rigor_summary.evaluated_count} passed)"
                onclick={() => openRigorEditor(paper)}
              >
                Rigor {paper.rigor_summary.grade} · {paper.rigor_summary.score}
              </button>
            {:else}
              <button
                type="button"
                class="btn sm"
                onclick={() => openRigorEditor(paper)}
              >
                Rigor Checklist
              </button>
            {/if}
            {#if paper.abstract_text}
              <button
                type="button"
                class="btn sm"
                onclick={() =>
                  (expandedAbstracts = {
                    ...expandedAbstracts,
                    [paper.id]: !expandedAbstracts[paper.id],
                  })}
              >
                {expandedAbstracts[paper.id] ? 'Hide Abstract' : 'Abstract'}
              </button>
            {/if}
            <button
              type="button"
              class="btn btn-ghost sm"
              onclick={() => toggleMethods(paper)}
            >
              {methodsOpen[paper.id] ? 'Hide Methods' : 'Methods'}
            </button>
            <button
              type="button"
              class="icon-btn sm"
              title="Remove paper"
              aria-label="Remove paper"
              disabled={deletingIds.has(paper.id)}
              onclick={() => removePaper(paper)}
            >
              ×
            </button>
          </div>
        </div>

        {#if expandedAbstracts[paper.id] && paper.abstract_text}
          <div class="lit-abstract">{paper.abstract_text}</div>
        {/if}

        {#if methodsOpen[paper.id]}
          {@const mData = methodsCache[paper.id]}
          {@const mBusy = methodsLoading[paper.id]}
          {@const mErr = methodsError[paper.id]}
          <div class="fr-methods-block">
            {#if mBusy}
              <div class="dim">Extracting methods sentences…</div>
            {:else if mErr}
              <div class="down">{mErr}</div>
            {:else if mData}
              <div class="fr-methods-head">
                <span>
                  Source: <strong class="fr-num">{methodsSourceLabel(mData.source)}</strong>
                  {#if mData.pmcid} · <span class="fr-num">{mData.pmcid}</span>{/if}
                </span>
                <span class="fr-num">{mData.hints.length} hint{mData.hints.length === 1 ? '' : 's'}</span>
              </div>
              {#if mData.hints.length === 0}
                <div class="dim">
                  No randomization, blinding, power, or PK/PD method sentences extracted.
                </div>
              {:else}
                {#each mData.hints as hint, idx (`${hint.category}:${idx}`)}
                  <div class="fr-methods-item">
                    <span class="fr-methods-cat">{hint.category}</span>
                    <span class="fr-methods-excerpt">{hint.excerpt}</span>
                  </div>
                {/each}
              {/if}
            {/if}
          </div>
        {/if}

        {#if paper.rigor_summary && paper.rigor_summary.red_flags.length > 0 && editingRigorId !== paper.id}
          <div class="lit-flags">
            {#each paper.rigor_summary.red_flags as flag}
              <span>⚑ {flag}</span>
            {/each}
          </div>
        {/if}

        {#if editingRigorId === paper.id}
          <div class="lit-rigor-drawer">
            <div class="micro-label">Preclinical Rigor Checklist (7 criteria)</div>
            <div class="lit-rigor-grid">
              {#each RIGOR_FIELDS as f (f.key)}
                {@const cur = rigorDraft[f.key] ?? null}
                <div class="lit-rigor-item">
                  <span>{f.label}</span>
                  <div class="lit-tri-group" role="group" aria-label={f.label}>
                    <button
                      type="button"
                      class="lit-tri-btn"
                      class:yes={cur === true}
                      onclick={() => setRigorField(f.key, true)}
                    >
                      Yes
                    </button>
                    <button
                      type="button"
                      class="lit-tri-btn"
                      class:no={cur === false}
                      onclick={() => setRigorField(f.key, false)}
                    >
                      No
                    </button>
                    <button
                      type="button"
                      class="lit-tri-btn"
                      class:unset={cur === null}
                      onclick={() => setRigorField(f.key, null)}
                    >
                      N/A
                    </button>
                  </div>
                </div>
              {/each}
            </div>
            <label class="res-field">
              <span class="micro-label">Checklist Notes</span>
              <input
                class="input"
                placeholder="e.g. Xenograft n=8/arm, sponsor-funded only, no PK/PD biomarker..."
                bind:value={rigorDraft.notes}
              />
            </label>
            <div style="display:flex;align-items:center;justify-content:flex-end;gap:8px">
              {#if paper.preclinical_rigor}
                <button
                  type="button"
                  class="btn sm"
                  disabled={savingRigor}
                  onclick={() => clearRigor(paper)}
                >
                  Clear Checklist
                </button>
              {/if}
              <button type="button" class="btn sm" onclick={() => (editingRigorId = null)}>
                Cancel
              </button>
              <button
                type="button"
                class="btn sm btn-primary"
                disabled={savingRigor}
                onclick={() => saveRigor(paper)}
              >
                {savingRigor ? 'Saving…' : 'Save Checklist'}
              </button>
            </div>
          </div>
        {/if}
      </article>
    {/each}
  {/if}
</div>
