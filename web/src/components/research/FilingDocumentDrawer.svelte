<script lang="ts">
  import { researchApi } from '../../lib/researchApi';
  import { fmtCompact, fmtCompactMoney, num, safeHttpUrl } from '../../lib/format';
  import type {
    FilingDocumentDetail,
    FilingDocumentsResponse,
  } from '../../lib/researchTypes';

  interface Props {
    assetId: string;
    ticker: string;
    accession: string;
    initialRole?: string | null;
    onClose: () => void;
    onUpdated?: () => void;
    onToast?: (msg: string) => void;
  }

  let {
    assetId,
    ticker,
    accession,
    initialRole = null,
    onClose,
    onUpdated,
    onToast,
  }: Props = $props();

  let data = $state<FilingDocumentsResponse | null>(null);
  let loading = $state(true);
  let fetching = $state(false);
  let error = $state<string | null>(null);
  let activeRole = $state<string>('');
  let textFilter = $state('');

  // Extract-to-Readout drawer state
  let showExtract = $state(false);
  let selectedTrialId = $state('');
  let draftTitle = $state('');
  let draftDate = $state('');
  let draftEndpointName = $state('');
  let draftEndpointType = $state('other');
  let draftPopulation = $state('unknown');
  let draftEffectLabel = $state('');
  let draftHr = $state('');
  let draftCiLow = $state('');
  let draftCiHigh = $state('');
  let draftPVal = $state('');
  let draftNominal = $state(false);
  let draftMet = $state<'unknown' | 'true' | 'false'>('unknown');
  let draftInterim = $state(false);
  let draftNotes = $state('');
  let createEndpoint = $state(true);
  let savingReadout = $state(false);
  let extractError = $state<string | null>(null);
  let loadSeq = 0;

  const activeDoc = $derived<FilingDocumentDetail | null>(
    data?.documents.find((d) => d.doc_role === activeRole) ?? data?.documents[0] ?? null,
  );
  const safeSecUrl = $derived<string | null>(safeHttpUrl(activeDoc?.sec_url));

  const filteredLines = $derived.by(() => {
    const raw = activeDoc?.plain_text ?? '';
    const q = textFilter.trim().toLowerCase();
    if (!q) return null;
    return raw.split('\n').filter((line) => line.toLowerCase().includes(q));
  });

  function roleLabel(doc: FilingDocumentDetail): string {
    if (doc.doc_role === 'ex99_1') return 'Exhibit 99.1';
    if (doc.doc_role === 'ex99_2') return 'Exhibit 99.2';
    if (doc.doc_role === 'business_summary') return `${doc.doc_type} Business & Deals`;
    if (doc.doc_role === 'primary') return `${doc.doc_type} Body`;
    return doc.doc_type;
  }

  function populateDraft(doc: FilingDocumentDetail | null, res: FilingDocumentsResponse | null) {
    if (!doc) return;
    const d = doc.readout_draft;
    draftTitle = d.title;
    draftDate = d.readout_date ?? '';
    draftEndpointName = d.primary_endpoint_name;
    draftEndpointType = d.endpoint_type || 'other';
    draftPopulation = d.analysis_population || 'unknown';
    draftEffectLabel = d.effect_size_label;
    draftHr = d.hazard_ratio ?? '';
    draftCiLow = d.ci_lower ?? '';
    draftCiHigh = d.ci_upper ?? '';
    draftPVal = d.p_value ?? '';
    draftNominal = d.p_value_is_nominal;
    draftMet =
      d.primary_endpoint_met === true ? 'true' : d.primary_endpoint_met === false ? 'false' : 'unknown';
    draftInterim = d.is_interim;
    draftNotes = d.raw_notes;

    const trials = res?.tracked_trials ?? [];
    const matched = d.suggested_nct_id
      ? trials.find((t) => t.nct_id.toUpperCase() === d.suggested_nct_id?.toUpperCase())
      : undefined;
    selectedTrialId = matched?.id ?? trials[0]?.id ?? '';
    extractError = null;
  }

  async function loadDocs(aid: string, acc: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await researchApi.getFilingDocuments(aid, acc);
      if (seq !== loadSeq || assetId !== aid || accession !== acc) return;
      data = res;
      const wanted =
        initialRole && res.documents.some((d) => d.doc_role === initialRole)
          ? initialRole
          : (res.documents[0]?.doc_role ?? '');
      activeRole = wanted;
      populateDraft(
        res.documents.find((d) => d.doc_role === wanted) ?? res.documents[0] ?? null,
        res,
      );
    } catch (err) {
      if (seq !== loadSeq || assetId !== aid || accession !== acc) return;
      error = err instanceof Error ? err.message : 'Failed to load cached filing text';
    } finally {
      if (seq === loadSeq && assetId === aid && accession === acc) {
        loading = false;
      }
    }
  }

  $effect(() => {
    const aid = assetId;
    const acc = accession;
    showExtract = false;
    textFilter = '';
    fetching = false;
    savingReadout = false;
    void loadDocs(aid, acc);
    return () => {
      loadSeq += 1;
    };
  });

  function selectRole(role: string) {
    activeRole = role;
    const doc = data?.documents.find((d) => d.doc_role === role) ?? null;
    populateDraft(doc, data);
  }

  async function handleFetchNow() {
    const aid = assetId;
    const acc = accession;
    const seq = loadSeq;
    fetching = true;
    error = null;
    try {
      const res = await researchApi.fetchFilingDocuments(aid, acc);
      if (seq !== loadSeq || assetId !== aid || accession !== acc) return;
      data = res;
      const wanted = res.documents[0]?.doc_role ?? '';
      activeRole = wanted;
      populateDraft(res.documents[0] ?? null, res);
      onUpdated?.();
      onToast?.(
        res.documents.length > 0
          ? `Cached ${res.documents.length} SEC document(s)`
          : 'No readable HTML/text documents found in filing',
      );
    } catch (err) {
      if (seq !== loadSeq || assetId !== aid || accession !== acc) return;
      error = err instanceof Error ? err.message : 'Failed to fetch filing text from SEC EDGAR';
    } finally {
      if (seq === loadSeq && assetId === aid && accession === acc) {
        fetching = false;
      }
    }
  }

  async function handleSaveReadout(e: SubmitEvent) {
    e.preventDefault();
    if (!activeDoc) return;
    if (!selectedTrialId) {
      extractError = 'Select a tracked clinical trial first.';
      return;
    }
    const aid = assetId;
    const acc = accession;
    const seq = loadSeq;
    savingReadout = true;
    extractError = null;
    try {
      await researchApi.extractFilingReadout(aid, acc, {
        doc_role: activeDoc.doc_role,
        trial_id: selectedTrialId,
        title: draftTitle.trim() || null,
        readout_date: draftDate.trim() || null,
        primary_endpoint_name: draftEndpointName.trim() || null,
        endpoint_type: draftEndpointType,
        analysis_population: draftPopulation,
        effect_size_label: draftEffectLabel.trim() || null,
        hazard_ratio: draftHr.trim() || null,
        ci_lower: draftCiLow.trim() || null,
        ci_upper: draftCiHigh.trim() || null,
        p_value: draftPVal.trim() || null,
        p_value_is_nominal: draftNominal,
        primary_endpoint_met:
          draftMet === 'true' ? true : draftMet === 'false' ? false : null,
        is_interim: draftInterim,
        raw_notes: draftNotes.trim() || null,
        create_endpoint: createEndpoint,
      });
      if (seq !== loadSeq || assetId !== aid || accession !== acc) return;
      showExtract = false;
      onToast?.('Saved Trial Readout & Stat Forensics endpoint from SEC filing');
    } catch (err) {
      if (seq !== loadSeq || assetId !== aid || accession !== acc) return;
      extractError = err instanceof Error ? err.message : 'Failed to save trial readout';
    } finally {
      if (seq === loadSeq && assetId === aid && accession === acc) {
        savingReadout = false;
      }
    }
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape') onClose();
  }}
/>

<div
  class="modal-backdrop"
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget) onClose();
  }}
>
  <div class="modal ti-modal-wide fdoc-modal" role="dialog" aria-modal="true" aria-label="SEC Filing Text Viewer">
    <div class="modal-head">
      <div style="min-width:0">
        <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
          <span class="filing-pill material mono">{data?.filing?.form_type ?? 'SEC'}</span>
          <strong style="font-size:15px;color:var(--fg)">
            {ticker} · {data?.filing?.filing_date ?? accession}
          </strong>
          <span class="dim mono" style="font-size:11.5px">{accession}</span>
        </div>
        {#if data?.filing?.description}
          <div class="muted" style="font-size:12px;margin-top:4px">{data.filing.description}</div>
        {/if}
      </div>
      <div style="display:flex;align-items:center;gap:8px;flex-shrink:0">
        {#if safeSecUrl}
          <a
            class="btn sm"
            href={safeSecUrl}
            target="_blank"
            rel="noopener noreferrer"
            style="text-decoration:none"
          >
            SEC ↗
          </a>
        {/if}
        <button type="button" class="btn sm" onclick={onClose}>Close</button>
      </div>
    </div>

    <div class="modal-body fdoc-body">
      {#if error}
        <div class="form-error" style="margin-bottom:10px">{error}</div>
      {/if}

      {#if loading}
        <div class="muted" style="padding:24px;text-align:center">Loading cached SEC document text…</div>
      {:else if !data || data.documents.length === 0}
        <div class="empty-state" style="padding:26px">
          <div style="color:var(--fg);font-weight:500">No document text cached yet for {accession}</div>
          <div style="font-size:12.5px;margin-top:4px">
            Fetch the stripped 8-K / 6-K body and Exhibit 99.1 / 99.2 text directly from SEC EDGAR.
          </div>
          <div style="margin-top:12px">
            <button type="button" class="btn btn-primary sm" disabled={fetching} onclick={handleFetchNow}>
              {fetching ? 'Fetching from EDGAR…' : 'Cache 8-K & Exhibit 99 Text'}
            </button>
          </div>
        </div>
      {:else if activeDoc}
        <div class="fdoc-toolbar">
          <div class="chip-bar" style="margin-bottom:0">
            {#each data.documents as doc (doc.doc_role)}
              <button
                type="button"
                class="chip-btn"
                class:active={doc.doc_role === activeDoc.doc_role}
                onclick={() => selectRole(doc.doc_role)}
              >
                {roleLabel(doc)}
                <span class="mono dim" style="margin-left:5px;font-size:10.5px">
                  {Math.round(doc.char_count / 100) / 10}k
                </span>
              </button>
            {/each}
          </div>

          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
            <input
              class="input"
              style="width:190px;padding:4px 8px;font-size:12px"
              placeholder="Filter lines in document…"
              bind:value={textFilter}
            />
            <button
              type="button"
              class="btn btn-primary sm"
              onclick={() => {
                showExtract = !showExtract;
                if (showExtract) populateDraft(activeDoc, data);
              }}
            >
              {showExtract ? 'Hide Readout Form' : 'Extract to Trial Readout'}
            </button>
          </div>
        </div>

        {@const sig = activeDoc.signals}
        {@const finEvents = sig.financing_events ?? []}
        {@const dealMentions = sig.deal_economics_mentions ?? []}
        {@const shareStruct = sig.share_structure ?? null}
        {#if sig.nct_ids.length || sig.p_values.length || sig.hazard_ratios.length || sig.pdufa_mentions.length || sig.cash_guidance_mentions.length || finEvents.length || shareStruct?.pre_funded_warrant_shares || dealMentions.length}
          <div class="fdoc-signals">
            <div class="fdoc-signal-pills">
              {#each sig.nct_ids as nct (nct)}
                <span class="fdoc-sig-pill nct mono">{nct}</span>
              {/each}
              {#each sig.p_values as pv (pv)}
                <span class="fdoc-sig-pill stat mono">{pv}</span>
              {/each}
              {#each sig.hazard_ratios as hr (hr)}
                <span class="fdoc-sig-pill stat mono">{hr}</span>
              {/each}
              {#if sig.endpoint_met === true}
                <span class="fdoc-sig-pill met">Primary Endpoint Met</span>
              {:else if sig.endpoint_met === false}
                <span class="fdoc-sig-pill missed">Primary Endpoint Missed</span>
              {/if}
              {#each finEvents as ev, idx (`${ev.kind}-${ev.amount}-${idx}`)}
                <span class="fdoc-sig-pill met mono" title={ev.evidence}>
                  {ev.label}: {fmtCompactMoney(ev.amount, 'USD')}{ev.adds_debt ? ' (+debt)' : ''}
                </span>
              {/each}
              {#if shareStruct?.pre_funded_warrant_shares}
                <span class="fdoc-sig-pill stat mono" title={shareStruct.evidence}>
                  PFW: {fmtCompact(num(shareStruct.pre_funded_warrant_shares))} sh
                </span>
              {/if}
            </div>
            {#each sig.pdufa_mentions as pdufa (pdufa)}
              <div class="fdoc-signal-line">
                <strong class="mono" style="color:var(--accent)">REG/PDUFA:</strong> {pdufa}
              </div>
            {/each}
            {#each sig.cash_guidance_mentions as cash (cash)}
              <div class="fdoc-signal-line">
                <strong class="mono" style="color:var(--up)">CASH:</strong> {cash}
              </div>
            {/each}
            {#each dealMentions as deal (deal)}
              <div class="fdoc-signal-line">
                <strong class="mono" style="color:var(--warn)">DEALS:</strong> {deal}
              </div>
            {/each}
          </div>
        {/if}

        {#if showExtract}
          <form class="fdoc-extract-form" onsubmit={handleSaveReadout}>
            <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap">
              <span class="micro-label">Extract Structured Trial Readout ({roleLabel(activeDoc)})</span>
              <span class="dim mono" style="font-size:11px">
                Saves to Trial Readouts + Stat Forensics
              </span>
            </div>

            {#if extractError}
              <div class="form-error">{extractError}</div>
            {/if}

            {#if data.tracked_trials.length === 0}
              <div class="dim" style="font-size:12px">
                No tracked NCT trials on {ticker} yet. Link a trial in Pipeline first to attach this readout.
              </div>
            {:else}
              <div class="fdoc-extract-grid">
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Target Trial</span>
                  <select class="input" bind:value={selectedTrialId}>
                    {#each data.tracked_trials as tr (tr.id)}
                      <option value={tr.id}>{tr.nct_id} — {tr.title.slice(0, 60)}</option>
                    {/each}
                  </select>
                </label>
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Readout Title</span>
                  <input class="input" bind:value={draftTitle} required />
                </label>
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Primary Endpoint</span>
                  <input class="input" bind:value={draftEndpointName} />
                </label>
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Readout Date</span>
                  <input class="input mono" type="date" bind:value={draftDate} />
                </label>
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Endpoint Type</span>
                  <select class="input" bind:value={draftEndpointType}>
                    <option value="binary">Binary / Response %</option>
                    <option value="continuous">Continuous / Mean</option>
                    <option value="time_to_event">Time-to-Event (HR)</option>
                    <option value="other">Other</option>
                  </select>
                </label>
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Analysis Population</span>
                  <select class="input" bind:value={draftPopulation}>
                    <option value="itt">ITT</option>
                    <option value="mitt">mITT</option>
                    <option value="per_protocol">Per-Protocol</option>
                    <option value="post_hoc_subgroup">Post-Hoc Subgroup</option>
                    <option value="unknown">Unknown</option>
                  </select>
                </label>
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">p-value</span>
                  <input class="input mono" placeholder="e.g. 0.0001" bind:value={draftPVal} />
                </label>
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Hazard Ratio</span>
                  <input class="input mono" placeholder="e.g. 0.58" bind:value={draftHr} />
                </label>
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Primary Met?</span>
                  <select class="input" bind:value={draftMet}>
                    <option value="unknown">Unknown</option>
                    <option value="true">Yes — Met</option>
                    <option value="false">No — Missed</option>
                  </select>
                </label>
              </div>

              <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap;margin-top:8px">
                <div style="display:flex;align-items:center;gap:14px;flex-wrap:wrap;font-size:12px">
                  <label class="alerts-check-lbl">
                    <input type="checkbox" bind:checked={createEndpoint} />
                    <span>Also add Stat Forensics endpoint</span>
                  </label>
                  <label class="alerts-check-lbl">
                    <input type="checkbox" bind:checked={draftInterim} />
                    <span>Interim</span>
                  </label>
                  <label class="alerts-check-lbl">
                    <input type="checkbox" bind:checked={draftNominal} />
                    <span>Nominal p</span>
                  </label>
                </div>
                <div style="display:flex;gap:8px">
                  <button type="button" class="btn sm" onclick={() => (showExtract = false)}>Cancel</button>
                  <button type="submit" class="btn btn-primary sm" disabled={savingReadout}>
                    {savingReadout ? 'Saving…' : 'Save Trial Readout'}
                  </button>
                </div>
              </div>
            {/if}
          </form>
        {/if}

        <div class="fdoc-text-meta mono dim">
          <span>{activeDoc.filename}</span>
          <span>·</span>
          <span>{activeDoc.char_count.toLocaleString()} chars</span>
          <span>·</span>
          <span>cached {activeDoc.fetched_at.slice(0, 10)}</span>
          {#if filteredLines}
            <span>· {filteredLines.length} matching line(s)</span>
          {/if}
        </div>

        <pre class="fdoc-pre">{filteredLines ? (filteredLines.join('\n') || 'No matching lines.') : activeDoc.plain_text}</pre>
      {/if}
    </div>
  </div>
</div>

<style>
  .fdoc-modal {
    width: min(980px, 95vw);
    max-width: min(980px, 95vw);
  }
  .fdoc-body {
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow: hidden;
  }
  .fdoc-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }
  .fdoc-signals {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 9px 11px;
    border-radius: var(--radius-sm);
    background: var(--bg-subtle);
    border: 1px solid var(--border);
  }
  .fdoc-signal-pills {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .fdoc-sig-pill {
    font-size: 11px;
    font-weight: 600;
    padding: 2px 7px;
    border-radius: 3px;
    background: var(--tag-bg);
    color: var(--fg-secondary);
  }
  .fdoc-sig-pill.nct {
    background: var(--accent-container);
    color: var(--on-accent-container);
  }
  .fdoc-sig-pill.stat {
    background: var(--purple-soft);
    color: var(--purple);
  }
  .fdoc-sig-pill.met {
    background: var(--up-container);
    color: var(--on-up-container);
  }
  .fdoc-sig-pill.missed {
    background: var(--down-container);
    color: var(--on-down-container);
  }
  .fdoc-signal-line {
    font-size: 12px;
    color: var(--fg-secondary);
    line-height: 1.4;
  }
  .fdoc-extract-form {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--bg-low);
    border: 1px solid var(--border-strong);
  }
  .fdoc-extract-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
  }
  .fdoc-text-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
  }
  .fdoc-pre {
    margin: 0;
    padding: 12px 14px;
    border-radius: var(--radius-sm);
    background: var(--bg);
    border: 1px solid var(--border);
    color: var(--fg);
    font-family: var(--font-mono, 'Source Code Pro', monospace);
    font-size: 12px;
    line-height: 1.55;
    white-space: pre-wrap;
    word-break: break-word;
    overflow-y: auto;
    max-height: 46vh;
  }
  @media (max-width: 720px) {
    .fdoc-extract-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
