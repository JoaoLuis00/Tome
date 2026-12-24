<script lang="ts">
  import { assetSymbol, currencySymbol, fmtCompact, fmtCompactMoney, fmtPct, num } from '../../lib/format';
  import { forensicsApi } from '../../lib/forensicsApi';
  import {
    MATERIAL_8K_ITEM_LABELS,
    type AssetForensicsResponse,
  } from '../../lib/forensicsTypes';
  import { researchApi } from '../../lib/researchApi';
  import type {
    AssetFilingsResponse,
    AssetRunwayResponse,
    FilingCategory,
    RunwayTier,
    SecFiling,
    SecFilingDocumentMeta,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';
  import CapTableCorneringPanel from './CapTableCorneringPanel.svelte';
  import FilingDocumentDrawer from './FilingDocumentDrawer.svelte';
  import TickerFundOwnership from './TickerFundOwnership.svelte';
  import TickerPressReleases from './TickerPressReleases.svelte';

  interface Props {
    asset: Asset;
    onOpenFund?: (fundId: string) => void;
    onToast?: (msg: string) => void;
  }

  let { asset, onOpenFund, onToast }: Props = $props();

  let filingsData = $state<AssetFilingsResponse | null>(null);
  let runwayData = $state<AssetRunwayResponse | null>(null);
  let forensicsData = $state<AssetForensicsResponse | null>(null);
  let loading = $state(true);

  const ALERT_8K_ITEMS = new Set(['1.02', '2.05', '3.01', '5.02']);
  const MATERIAL_TEXT_8K_ITEMS = new Set(['1.01', '2.02', '2.03', '3.02', '7.01', '8.01']);
  const BUSINESS_SUMMARY_FORMS = new Set(['10-K', '20-F', 'S-1', 'F-1']);
  const PROSPECTUS_TEXT_FORMS = new Set(['424B5', '424B4']);
  let syncError = $state<string | null>(null);
  let syncingFilings = $state(false);
  let syncingRunway = $state(false);
  let activeDocAccession = $state<string | null>(null);
  let activeDocRole = $state<string | null>(null);
  let fetchingAcc = $state<string | null>(null);

  // Category filter & search for filings
  let activeCategory = $state<FilingCategory | 'all'>('all');
  let filingQuery = $state('');

  // CIK inline editor
  let editingCik = $state(false);
  let cikDraft = $state('');
  let savingCik = $state(false);

  // Pro-forma override drawer
  let showOverrides = $state(false);
  let ovCurrency = $state('USD');
  let ovCash = $state('');
  let ovDebt = $state('');
  let ovBurn = $state('');
  let ovRunwayNote = $state('');
  let ovShelfNote = $state('');
  let savingOverrides = $state(false);
  let confirmClearOverrides = $state(false);
  let overrideError = $state<string | null>(null);

  const sym = $derived(assetSymbol(asset));
  const summary = $derived(runwayData?.summary ?? null);
  const financials = $derived(runwayData?.financials ?? null);
  const activeCik = $derived(runwayData?.cik ?? filingsData?.cik ?? null);
  const entityName = $derived(runwayData?.entity_name ?? filingsData?.entity_name ?? null);
  const allFilings = $derived(filingsData?.filings ?? []);
  const docMetas = $derived(filingsData?.document_metas ?? []);

  const docsByAccession = $derived.by(() => {
    const map = new Map<string, SecFilingDocumentMeta[]>();
    for (const m of docMetas) {
      const list = map.get(m.accession_number);
      if (list) list.push(m);
      else map.set(m.accession_number, [m]);
    }
    return map;
  });

  const secPressReleases = $derived.by(() => {
    const out: SecFilingDocumentMeta[] = [];
    for (const docs of docsByAccession.values()) {
      const exhibits = docs.filter((d) => d.doc_role === 'ex99_1' || d.doc_role === 'ex99_2');
      if (exhibits.length > 0) {
        out.push(...exhibits);
      } else {
        const sixK = docs.find(
          (d) =>
            d.doc_role === 'primary' &&
            (d.form_type?.toUpperCase().startsWith('6-K') || d.doc_type.toUpperCase().startsWith('6-K')),
        );
        if (sixK) out.push(sixK);
      }
    }
    return out;
  });

  function isMaterialTextCandidate(f: SecFiling): boolean {
    const form = f.form_type.trim().toUpperCase().replace(/\/A$/, '');
    if (form === '6-K' || PROSPECTUS_TEXT_FORMS.has(form) || BUSINESS_SUMMARY_FORMS.has(form)) {
      return true;
    }
    if (form === '8-K') {
      return Boolean(f.items?.some((it) => MATERIAL_TEXT_8K_ITEMS.has(it.trim())));
    }
    return false;
  }

  function docRoleLabel(m: SecFilingDocumentMeta): string {
    if (m.doc_role === 'ex99_1') return 'EX-99.1';
    if (m.doc_role === 'ex99_2') return 'EX-99.2';
    if (m.doc_role === 'business_summary') return `${m.doc_type} Business & Deals`;
    if (m.doc_role === 'primary') return `${m.doc_type} Text`;
    return m.doc_type;
  }

  function bestDocExcerpt(docs: SecFilingDocumentMeta[]): string | null {
    const picked =
      docs.find((d) => d.doc_role === 'ex99_1') ??
      docs.find((d) => d.doc_role === 'ex99_2') ??
      docs.find((d) => d.doc_role === 'business_summary') ??
      docs[0];
    return picked?.excerpt || null;
  }

  const categoryCounts = $derived.by(() => {
    const counts: Record<FilingCategory | 'all', number> = {
      all: allFilings.length,
      financial: 0,
      material: 0,
      dilution: 0,
      ownership: 0,
      other: 0,
    };
    for (const f of allFilings) {
      counts[f.category] = (counts[f.category] ?? 0) + 1;
    }
    return counts;
  });

  const filteredFilings = $derived.by(() => {
    const q = filingQuery.trim().toLowerCase();
    return allFilings.filter((f) => {
      if (activeCategory !== 'all' && f.category !== activeCategory) return false;
      if (!q) return true;
      const docs = docsByAccession.get(f.accession_number) ?? [];
      return (
        f.form_type.toLowerCase().includes(q) ||
        (f.description?.toLowerCase().includes(q) ?? false) ||
        f.accession_number.toLowerCase().includes(q) ||
        f.filing_date.includes(q) ||
        (f.items?.some((it) => it.toLowerCase().includes(q)) ?? false) ||
        docs.some((d) => d.excerpt.toLowerCase().includes(q) || d.doc_type.toLowerCase().includes(q))
      );
    });
  });

  function populateOverrideDrafts(res: AssetRunwayResponse | null) {
    const fin = res?.financials;
    ovCurrency = fin?.reporting_currency || asset.currency || 'USD';
    ovCash = fin?.override_cash ?? '';
    ovDebt = fin?.override_debt ?? '';
    ovBurn = fin?.override_quarterly_burn ?? '';
    ovRunwayNote = fin?.stated_runway_note ?? '';
    ovShelfNote = fin?.shelf_atm_notes ?? '';
  }

  $effect(() => {
    const id = asset.id;
    let cancelled = false;
    loading = true;
    syncError = null;
    overrideError = null;
    editingCik = false;
    showOverrides = false;
    confirmClearOverrides = false;
    syncingFilings = false;
    syncingRunway = false;
    savingCik = false;
    savingOverrides = false;
    activeCategory = 'all';
    filingQuery = '';
    activeDocAccession = null;
    activeDocRole = null;
    fetchingAcc = null;

    Promise.all([
      researchApi.getFilings(id),
      researchApi.getRunway(id),
      forensicsApi.getAssetForensics(id).catch(() => null),
    ])
      .then(([filings, runway, forensics]) => {
        if (cancelled) return;
        filingsData = filings;
        runwayData = runway;
        forensicsData = forensics;
        cikDraft = runway.cik ?? filings.cik ?? '';
        populateOverrideDrafts(runway);
      })
      .catch((err) => {
        if (cancelled) return;
        syncError = err instanceof Error ? err.message : 'Failed to load SEC filings & runway';
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });

    return () => {
      cancelled = true;
    };
  });

  async function handleSyncFilings(targetAssetId = asset.id): Promise<boolean> {
    const aid = targetAssetId;
    syncingFilings = true;
    syncError = null;
    try {
      const res = await researchApi.syncFilings(aid);
      if (asset.id === aid) {
        filingsData = {
          asset_id: res.asset_id,
          cik: res.cik,
          entity_name: res.entity_name,
          synced_at: new Date().toISOString(),
          filings: res.filings,
          document_metas: res.document_metas ?? filingsData?.document_metas ?? [],
        };
        if (runwayData) {
          runwayData = {
            ...runwayData,
            cik: res.cik,
            entity_name: res.entity_name ?? runwayData.entity_name,
          };
        }
        cikDraft = res.cik;
        void forensicsApi
          .getAssetForensics(aid)
          .then((f) => {
            if (asset.id === aid) forensicsData = f;
          })
          .catch(() => {});
      }
      const docNote = res.docs_cached ? `, ${res.docs_cached} docs cached` : '';
      onToast?.(
        res.new_filings > 0
          ? `Synced ${res.total_filings} SEC filings (${res.new_filings} new${docNote})`
          : `SEC filings up to date (${res.total_filings} cached${docNote})`,
      );
      return true;
    } catch (err) {
      if (asset.id === aid) {
        syncError = err instanceof Error ? err.message : 'SEC filings sync failed';
      }
      return false;
    } finally {
      if (asset.id === aid) {
        syncingFilings = false;
      }
    }
  }

  async function handleCacheFilingText(accession: string) {
    const aid = asset.id;
    fetchingAcc = accession;
    syncError = null;
    try {
      const res = await researchApi.fetchFilingDocuments(aid, accession);
      if (asset.id === aid) {
        const refreshed = await researchApi.getFilings(aid);
        if (asset.id === aid) filingsData = refreshed;
        if (res.documents.length > 0) {
          activeDocAccession = accession;
          activeDocRole = res.documents[0].doc_role;
        }
        onToast?.(
          res.documents.length > 0
            ? `Cached ${res.documents.length} document(s) for ${accession}`
            : `No readable HTML/text exhibits found for ${accession}`,
        );
      }
    } catch (err) {
      if (asset.id === aid) {
        syncError = err instanceof Error ? err.message : 'Failed to fetch SEC document text';
      }
    } finally {
      if (asset.id === aid) fetchingAcc = null;
    }
  }

  async function handleSyncRunway(targetAssetId = asset.id): Promise<boolean> {
    const aid = targetAssetId;
    syncingRunway = true;
    syncError = null;
    try {
      const res = await researchApi.syncRunway(aid);
      if (asset.id === aid) {
        const cikChanged =
          Boolean(filingsData?.cik) && Boolean(res.cik) && filingsData?.cik !== res.cik;
        runwayData = res;
        if (filingsData && res.cik) {
          filingsData = {
            ...filingsData,
            cik: res.cik,
            entity_name: res.entity_name ?? filingsData.entity_name,
            ...(cikChanged ? { filings: [], synced_at: null } : {}),
          };
        }
        if (res.cik) cikDraft = res.cik;
        populateOverrideDrafts(res);
      }
      onToast?.('Synced XBRL financials & runway');
      return true;
    } catch (err) {
      if (asset.id === aid) {
        syncError = err instanceof Error ? err.message : 'XBRL runway sync failed';
      }
      return false;
    } finally {
      if (asset.id === aid) {
        syncingRunway = false;
      }
    }
  }

  async function handleSyncAll() {
    const aid = asset.id;
    syncError = null;
    const filingsOk = await handleSyncFilings(aid);
    if (filingsOk && asset.id === aid) {
      await handleSyncRunway(aid);
    }
  }

  async function handleSaveCik() {
    const aid = asset.id;
    const prevCik = activeCik;
    savingCik = true;
    syncError = null;
    try {
      const cleaned = cikDraft.trim();
      const res = await researchApi.setSecCik(aid, cleaned || null);
      if (asset.id === aid) {
        const changed = prevCik !== res.cik;
        if (filingsData) {
          filingsData = {
            ...filingsData,
            cik: res.cik,
            ...(changed ? { entity_name: null, synced_at: null, filings: [] } : {}),
          };
        }
        if (runwayData) {
          runwayData = {
            ...runwayData,
            cik: res.cik,
            ...(changed ? { entity_name: null } : {}),
          };
        }
        cikDraft = res.cik ?? '';
        editingCik = false;
      }
      onToast?.(res.cik ? `Saved SEC CIK ${res.cik}` : 'Cleared SEC CIK override');
    } catch (err) {
      if (asset.id === aid) {
        syncError = err instanceof Error ? err.message : 'Invalid SEC CIK';
      }
    } finally {
      if (asset.id === aid) {
        savingCik = false;
      }
    }
  }

  async function handleSaveOverrides(e: SubmitEvent) {
    e.preventDefault();
    const aid = asset.id;
    savingOverrides = true;
    overrideError = null;
    try {
      const res = await researchApi.saveRunwayOverrides(aid, {
        reporting_currency: ovCurrency.trim() || null,
        override_cash: ovCash.trim() || null,
        override_debt: ovDebt.trim() || null,
        override_quarterly_burn: ovBurn.trim() || null,
        stated_runway_note: ovRunwayNote.trim() || null,
        shelf_atm_notes: ovShelfNote.trim() || null,
      });
      if (asset.id === aid) {
        runwayData = res;
        populateOverrideDrafts(res);
        showOverrides = false;
        confirmClearOverrides = false;
      }
      onToast?.('Saved pro-forma runway overrides');
    } catch (err) {
      if (asset.id === aid) {
        overrideError = err instanceof Error ? err.message : 'Failed to save overrides';
      }
    } finally {
      if (asset.id === aid) {
        savingOverrides = false;
      }
    }
  }

  async function handleClearOverrides() {
    const aid = asset.id;
    ovCash = '';
    ovDebt = '';
    ovBurn = '';
    ovRunwayNote = '';
    ovShelfNote = '';
    savingOverrides = true;
    overrideError = null;
    try {
      const res = await researchApi.saveRunwayOverrides(aid, {
        reporting_currency: ovCurrency.trim() || null,
        override_cash: null,
        override_debt: null,
        override_quarterly_burn: null,
        stated_runway_note: null,
        shelf_atm_notes: null,
      });
      if (asset.id === aid) {
        runwayData = res;
        populateOverrideDrafts(res);
        showOverrides = false;
        confirmClearOverrides = false;
      }
      onToast?.('Cleared pro-forma overrides');
    } catch (err) {
      if (asset.id === aid) {
        overrideError = err instanceof Error ? err.message : 'Failed to clear overrides';
      }
    } finally {
      if (asset.id === aid) {
        savingOverrides = false;
      }
    }
  }

  function tierLabel(tier: RunwayTier): string {
    switch (tier) {
      case 'critical':
        return 'Critical (<12m)';
      case 'watch':
        return 'Watch (12–18m)';
      case 'healthy':
        return 'Healthy (18m+)';
      case 'cash_flow_positive':
        return 'Cash-Flow Positive';
      default:
        return 'Unknown';
    }
  }

  function categoryLabel(cat: FilingCategory): string {
    switch (cat) {
      case 'financial':
        return '10-K/Q';
      case 'material':
        return '8-K';
      case 'dilution':
        return 'Dilution';
      case 'ownership':
        return 'Ownership';
      default:
        return 'Other';
    }
  }

  function previewAmount(raw: string, ccy: string): string | null {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    const parsed = Number(trimmed);
    if (!Number.isFinite(parsed)) return null;
    return fmtCompactMoney(trimmed, ccy);
  }
</script>

<!-- 1. CASH RUNWAY & DILUTION CARD -->
<section class="res-card">
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <span class="micro-label">Cash Runway &amp; Dilution · {sym}</span>
      {#if activeCik}
        <span class="ccy-tag mono" title={entityName ?? 'SEC EDGAR CIK'}>
          CIK {activeCik}
        </span>
      {/if}
      {#if entityName}
        <span class="dim" style="font-size:12px">{entityName}</span>
      {/if}
    </div>
    <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
      <button
        type="button"
        class="btn btn-ghost"
        onclick={() => {
          editingCik = !editingCik;
          cikDraft = activeCik ?? '';
        }}
      >
        {activeCik ? 'Edit CIK' : 'Set CIK'}
      </button>
      <button
        type="button"
        class="btn btn-ghost"
        onclick={() => {
          showOverrides = !showOverrides;
          confirmClearOverrides = false;
        }}
      >
        {showOverrides ? 'Close Overrides' : 'Pro-Forma Override'}
      </button>
      <button
        type="button"
        class="btn"
        disabled={syncingRunway || syncingFilings}
        onclick={() => void handleSyncRunway()}
      >
        {syncingRunway ? 'Syncing XBRL…' : 'Sync XBRL'}
      </button>
      <button
        type="button"
        class="btn btn-primary"
        disabled={syncingFilings || syncingRunway}
        onclick={handleSyncAll}
      >
        {syncingFilings || syncingRunway ? 'Syncing SEC…' : 'Sync SEC All'}
      </button>
    </div>
  </div>

  {#if editingCik}
    <div class="cik-editor-bar">
      <span class="micro-label" style="font-size:11px">SEC CIK (1–10 digits)</span>
      <input
        class="input mono"
        style="width:160px"
        placeholder="e.g. 0001607678"
        bind:value={cikDraft}
      />
      <button
        type="button"
        class="btn btn-primary"
        disabled={savingCik}
        onclick={handleSaveCik}
      >
        {savingCik ? 'Saving…' : 'Save CIK'}
      </button>
      <button type="button" class="btn" onclick={() => (editingCik = false)}>Cancel</button>
      <span class="field-hint">Leave blank and save to revert to automatic ticker matching.</span>
    </div>
  {/if}

  {#if syncError}
    <div class="form-error">{syncError}</div>
  {/if}

  {#if loading}
    <div class="dim" style="font-size:12.5px;padding:8px 0">Loading cached financials…</div>
  {:else if summary}
    {@const ccy = summary.reporting_currency || asset.currency || 'USD'}
    <div class="runway-kpi-grid">
      <!-- Total Cash -->
      <div class="runway-kpi">
        <div class="runway-kpi-head">
          <span class="micro-label" style="font-size:10.5px">Total Cash</span>
          {#if summary.cash_is_override}
            <span class="pf-tag mono">PRO-FORMA</span>
          {:else if summary.cash_is_pro_forma}
            <span class="pf-tag mono" title="Includes post-quarter SEC financing / debt draw">AUTO PF</span>
          {/if}
        </div>
        <div class="runway-kpi-val mono">
          {fmtCompactMoney(summary.total_cash, ccy)}
        </div>
        <div class="runway-kpi-sub">
          {#if summary.cash_is_pro_forma && summary.pro_forma_cash_delta}
            {#if summary.reported_cash}
              XBRL {fmtCompactMoney(summary.reported_cash, ccy)} +
            {/if}
            {fmtCompactMoney(summary.pro_forma_cash_delta, ccy)} post-Qtr
          {:else if summary.cash_is_override && (financials?.cash_and_equivalents || financials?.marketable_securities)}
            XBRL: {fmtCompactMoney(financials.cash_and_equivalents, ccy)}
            {#if financials.marketable_securities}
              + {fmtCompactMoney(financials.marketable_securities, ccy)} mkt
            {/if}
          {:else if financials?.cash_and_equivalents && financials?.marketable_securities}
            {fmtCompactMoney(financials.cash_and_equivalents, ccy)} cash +
            {fmtCompactMoney(financials.marketable_securities, ccy)} mkt sec
          {:else if summary.period_end_date}
            As of {summary.period_end_date}
          {:else}
            Manual entry
          {/if}
          {#if summary.total_debt}
            · Debt: <span class="mono">{fmtCompactMoney(summary.total_debt, ccy)}</span>
            {#if summary.debt_is_override || summary.debt_is_pro_forma}
              <span class="pf-tag mono" style="margin-left:3px">PF</span>
            {/if}
            {#if summary.net_cash}
              · Net: <span class="mono">{fmtCompactMoney(summary.net_cash, ccy)}</span>
            {/if}
          {/if}
        </div>
      </div>

      <!-- Quarterly Burn -->
      <div class="runway-kpi">
        <div class="runway-kpi-head">
          <span class="micro-label" style="font-size:10.5px">Quarterly Burn</span>
          {#if summary.burn_is_override}
            <span class="pf-tag mono">PRO-FORMA</span>
          {/if}
        </div>
        <div class="runway-kpi-val mono">
          {#if summary.status === 'cash_flow_positive'}
            <span class="up">CF Positive</span>
          {:else}
            {fmtCompactMoney(summary.effective_quarterly_burn, ccy)}
          {/if}
        </div>
        <div class="runway-kpi-sub">
          {#if summary.status === 'cash_flow_positive' && summary.effective_quarterly_burn}
            Gen. {fmtCompactMoney(String(Math.abs(num(summary.effective_quarterly_burn))), ccy)}/Q
          {:else if summary.monthly_burn}
            {fmtCompactMoney(summary.monthly_burn, ccy)} / mo
          {:else}
            —
          {/if}
        </div>
      </div>

      <!-- Runway Months & Tier -->
      <div class="runway-kpi">
        <div class="runway-kpi-head">
          <span class="micro-label" style="font-size:10.5px">Est. Runway</span>
          <span class="runway-pill {summary.tier}">{tierLabel(summary.tier)}</span>
        </div>
        <div
          class="runway-kpi-val mono {summary.status === 'cash_flow_positive' ||
          summary.runway_months
            ? summary.tier
            : ''}"
        >
          {#if summary.status === 'cash_flow_positive'}
            Self-Funded
          {:else if summary.runway_months}
            {summary.runway_months} mo
          {:else}
            —
          {/if}
        </div>
        <div class="runway-kpi-sub mono">
          {#if summary.cash_out_date}
            Est. cash-out {summary.cash_out_date}
            {#if summary.reported_runway_months && summary.reported_runway_months !== summary.runway_months && summary.anchor_date}
              · {summary.reported_runway_months}m as of {summary.anchor_date}
            {/if}
          {:else if summary.period_end_date}
            Period ended {summary.period_end_date}
          {:else}
            —
          {/if}
        </div>
      </div>

      <!-- Dilution & R&D -->
      <div class="runway-kpi">
        <div class="runway-kpi-head">
          <span class="micro-label" style="font-size:10.5px">Share Dilution</span>
          {#if summary.shares_outstanding}
            <span class="dim mono" style="font-size:11px">
              {fmtCompact(num(summary.shares_outstanding))} sh
            </span>
          {/if}
        </div>
        <div class="runway-kpi-val mono" style="font-size:15px">
          <span>
            1Y:
            <strong
              class={summary.dilution_1y_pct
                ? num(summary.dilution_1y_pct) > 15
                  ? 'down'
                  : num(summary.dilution_1y_pct) < 0
                    ? 'up'
                    : ''
                : 'dim'}
            >
              {summary.dilution_1y_pct ? fmtPct(summary.dilution_1y_pct, true, 1) : '—'}
            </strong>
          </span>
          <span class="dim" style="margin:0 5px">·</span>
          <span>
            3Y:
            <strong
              class={summary.dilution_3y_pct
                ? num(summary.dilution_3y_pct) > 35
                  ? 'down'
                  : num(summary.dilution_3y_pct) < 0
                    ? 'up'
                    : ''
                : 'dim'}
            >
              {summary.dilution_3y_pct ? fmtPct(summary.dilution_3y_pct, true, 1) : '—'}
            </strong>
          </span>
        </div>
        <div class="runway-kpi-sub">
          {#if summary.pre_funded_warrant_shares}
            +{fmtCompact(num(summary.pre_funded_warrant_shares))} PFW
            {#if summary.fully_diluted_shares}
              → <span class="mono">{fmtCompact(num(summary.fully_diluted_shares))} FD</span>
            {/if}
          {:else if summary.rd_expense_ttm}
            R&amp;D TTM: <span class="mono">{fmtCompactMoney(summary.rd_expense_ttm, ccy)}</span>
          {:else}
            Sync XBRL for share &amp; R&amp;D history
          {/if}
        </div>
      </div>
    </div>

    {#if (summary.post_quarter_financings?.length ?? 0) > 0 || summary.pre_funded_warrant_shares}
      <div class="runway-notes-bar">
        {#each summary.post_quarter_financings ?? [] as ev, idx (`${ev.kind}-${ev.amount}-${idx}`)}
          <div class="runway-note-chip" title={ev.evidence}>
            <span class="micro-label" style="font-size:10.5px">
              {ev.filing_date ? `${ev.filing_date} · ` : ''}{ev.label}
            </span>
            <span class="mono">
              +{fmtCompactMoney(ev.amount, 'USD')}{ev.is_net_proceeds ? ' net' : ' gross'}{ev.adds_debt ? ' (+debt)' : ''}
            </span>
          </div>
        {/each}
        {#if summary.pre_funded_warrant_shares}
          <div class="runway-note-chip" title={summary.share_structure_note ?? undefined}>
            <span class="micro-label" style="font-size:10.5px">Pre-Funded Warrants</span>
            <span class="mono">
              {fmtCompact(num(summary.pre_funded_warrant_shares))} PFW
              {#if summary.fully_diluted_shares}
                · {fmtCompact(num(summary.fully_diluted_shares))} FD sh (Mkt Cap / EV adjusted)
              {/if}
            </span>
          </div>
        {/if}
      </div>
    {/if}

    {#if financials?.stated_runway_note || financials?.shelf_atm_notes}
      <div class="runway-notes-bar">
        {#if financials.stated_runway_note}
          <div class="runway-note-chip">
            <span class="micro-label" style="font-size:10.5px">Mgmt Guidance</span>
            <span>{financials.stated_runway_note}</span>
          </div>
        {/if}
        {#if financials.shelf_atm_notes}
          <div class="runway-note-chip">
            <span class="micro-label" style="font-size:10.5px">Shelf / ATM</span>
            <span>{financials.shelf_atm_notes}</span>
          </div>
        {/if}
      </div>
    {/if}
  {:else}
    <div class="empty-state" style="padding:18px">
      <div style="color:var(--fg);font-weight:500">No XBRL financials or overrides yet</div>
      <div style="font-size:12.5px">
        Click <strong>Sync SEC All</strong> to pull EDGAR filings &amp; XBRL cash/burn automatically,
        or use <strong>Pro-Forma Override</strong> for non-US biotechs and post-offering cash balances.
      </div>
    </div>
  {/if}

  {#if showOverrides}
    <form class="override-drawer" onsubmit={handleSaveOverrides}>
      <div style="display:flex;align-items:center;justify-content:space-between;gap:8px">
        <span class="micro-label">Pro-Forma Cash, Burn &amp; Financing Notes</span>
        <span class="field-hint">
          Overrides survive XBRL re-syncs. Enter full raw amounts (e.g. 450000000 for $450M).
        </span>
      </div>

      {#if overrideError}
        <div class="form-error">{overrideError}</div>
      {/if}

      <div class="override-grid">
        <div class="res-field">
          <label class="micro-label" for="ov-ccy" style="font-size:11px">Currency (ISO)</label>
          <input
            id="ov-ccy"
            class="input mono"
            maxlength="3"
            placeholder="USD"
            bind:value={ovCurrency}
          />
        </div>
        <div class="res-field">
          <label class="micro-label" for="ov-cash" style="font-size:11px">
            Pro-Forma Total Cash
            {#if previewAmount(ovCash, ovCurrency)}
              <span class="up mono" style="margin-left:6px">({previewAmount(ovCash, ovCurrency)})</span>
            {/if}
          </label>
          <input
            id="ov-cash"
            class="input mono"
            inputmode="decimal"
            placeholder="e.g. 450000000 (blank = use XBRL)"
            bind:value={ovCash}
          />
        </div>
        <div class="res-field">
          <label class="micro-label" for="ov-debt" style="font-size:11px">
            Pro-Forma Total Debt (EV)
            {#if previewAmount(ovDebt, ovCurrency)}
              <span class="muted mono" style="margin-left:6px">
                ({previewAmount(ovDebt, ovCurrency)})
              </span>
            {/if}
          </label>
          <input
            id="ov-debt"
            class="input mono"
            inputmode="decimal"
            placeholder="e.g. 50000000 (blank = use XBRL)"
            bind:value={ovDebt}
          />
        </div>
        <div class="res-field">
          <label class="micro-label" for="ov-burn" style="font-size:11px">
            Pro-Forma Burn / Quarter
            {#if previewAmount(ovBurn, ovCurrency)}
              <span class="muted mono" style="margin-left:6px">
                ({previewAmount(ovBurn, ovCurrency)})
              </span>
            {/if}
          </label>
          <input
            id="ov-burn"
            class="input mono"
            inputmode="decimal"
            placeholder="e.g. 35000000 (<= 0 = CF positive)"
            bind:value={ovBurn}
          />
        </div>
      </div>

      <div class="override-grid-2">
        <div class="res-field">
          <label class="micro-label" for="ov-guide" style="font-size:11px">
            Management Stated Runway Note
          </label>
          <input
            id="ov-guide"
            class="input"
            placeholder="e.g. Guides cash runway into 2H 2028 after April secondary"
            bind:value={ovRunwayNote}
          />
        </div>
        <div class="res-field">
          <label class="micro-label" for="ov-shelf" style="font-size:11px">
            Shelf / ATM / Warrant Notes
          </label>
          <input
            id="ov-shelf"
            class="input"
            placeholder="e.g. $500M S-3ASR shelf; $160M remaining on Jefferies ATM"
            bind:value={ovShelfNote}
          />
        </div>
      </div>

      <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap">
        {#if confirmClearOverrides}
          <span class="inline-confirm">
            <button
              type="button"
              class="btn btn-xs btn-danger"
              disabled={savingOverrides}
              onclick={async () => {
                await handleClearOverrides();
                confirmClearOverrides = false;
              }}
            >
              Confirm clear
            </button>
            <button
              type="button"
              class="btn btn-xs"
              disabled={savingOverrides}
              onclick={() => (confirmClearOverrides = false)}
            >
              Cancel
            </button>
          </span>
        {:else}
          <button
            type="button"
            class="btn btn-danger"
            disabled={savingOverrides}
            onclick={() => (confirmClearOverrides = true)}
          >
            Clear all overrides
          </button>
        {/if}
        <div style="display:flex;gap:8px">
          <button
            type="button"
            class="btn"
            onclick={() => {
              showOverrides = false;
              confirmClearOverrides = false;
            }}
          >
            Cancel
          </button>
          <button type="submit" class="btn btn-primary" disabled={savingOverrides}>
            {savingOverrides ? 'Saving…' : 'Save overrides'}
          </button>
        </div>
      </div>
    </form>
  {/if}
</section>

<TickerPressReleases
  {asset}
  secExhibits={secPressReleases}
  onOpenFilingDoc={(acc, role) => {
    activeDocAccession = acc;
    activeDocRole = role ?? null;
  }}
  {onToast}
/>

<!-- 2. TRACKED SPECIALIST HEDGE FUND OWNERSHIP (13F) & CAP-TABLE FORENSICS -->
<TickerFundOwnership {asset} {onOpenFund} />
<CapTableCorneringPanel ticker={sym} {onToast} />

<!-- 3. FILTERABLE SEC EDGAR FILINGS FEED -->
<section class="res-card">
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <span class="micro-label">SEC EDGAR Filings</span>
      <span class="dim mono" style="font-size:11.5px">
        {filteredFilings.length} of {allFilings.length}
      </span>
      {#if filingsData?.synced_at}
        <span class="dim mono" style="font-size:11px">
          · synced {filingsData.synced_at.slice(0, 10)}
        </span>
      {/if}
    </div>
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <input
        class="input"
        style="width:190px;padding:4px 8px;font-size:12px"
        placeholder="Filter form or description…"
        bind:value={filingQuery}
      />
      <button
        type="button"
        class="btn"
        disabled={syncingFilings || syncingRunway}
        onclick={() => void handleSyncFilings()}
      >
        {syncingFilings ? 'Syncing…' : 'Sync Filings'}
      </button>
      <a
        class="btn"
        href={activeCik
          ? `https://www.sec.gov/edgar/browse/?CIK=${encodeURIComponent(activeCik)}`
          : `https://www.sec.gov/edgar/search/#/q=${encodeURIComponent(asset.ticker)}`}
        target="_blank"
        rel="noopener noreferrer"
        style="text-decoration:none"
      >
        EDGAR ↗
      </a>
    </div>
  </div>

  <div class="chip-bar">
    {#each [
      { key: 'all', label: 'All' },
      { key: 'financial', label: '10-K / 10-Q' },
      { key: 'material', label: '8-K / 6-K' },
      { key: 'dilution', label: 'Dilution (S-3 / 424B5)' },
      { key: 'ownership', label: 'Ownership (Form 4 / 13D)' },
      { key: 'other', label: 'Other' },
    ] as tab (tab.key)}
      <button
        type="button"
        class="chip-btn"
        class:active={activeCategory === tab.key}
        onclick={() => (activeCategory = tab.key as FilingCategory | 'all')}
      >
        {tab.label}
        <span class="mono" style="opacity:0.75;margin-left:4px">
          {categoryCounts[tab.key as FilingCategory | 'all']}
        </span>
      </button>
    {/each}
  </div>

  {#if forensicsData && forensicsData.clusters.length > 0}
    <div class="ops-conv-strip" class:high={forensicsData.distress_level === 'high'} role="status">
      <div class="ops-conv-head">
        <span class="ops-conv-title">
          <span class="moa-dot {forensicsData.distress_level === 'high' ? 'bad' : 'warn'}"></span>
          <span>Operational convergence</span>
          <span class="dim mono" style="font-weight:400;font-size:11px">
            ({forensicsData.clusters.length} cluster{forensicsData.clusters.length === 1 ? '' : 's'})
          </span>
        </span>
        <span class="dim mono" style="font-size:10.5px;text-transform:uppercase">
          {forensicsData.distress_level ?? 'watch'}
        </span>
      </div>
      <div class="ops-conv-list">
        {#each forensicsData.clusters as cl, idx (cl.id ?? `${cl.kind}-${idx}`)}
          <div class="ops-conv-item">
            <strong style="color:var(--fg);white-space:nowrap">{cl.title}:</strong>
            <span>{cl.summary}</span>
          </div>
        {/each}
      </div>
    </div>
  {/if}

  {#if allFilings.length === 0}
    <div class="empty-state" style="padding:20px">
      <div style="color:var(--fg);font-weight:500">No SEC filings cached for {sym}</div>
      <div style="font-size:12.5px">
        Click <strong>Sync Filings</strong> (requires SEC User-Agent in Settings) to pull 10-K/Q,
        8-K, S-3/424B5 dilution, and Form 4/13D filings.
      </div>
    </div>
  {:else if filteredFilings.length === 0}
    <div class="empty-state" style="padding:18px;font-size:12.5px">
      No filings match the current filter.
    </div>
  {:else}
    <div style="overflow-x:auto">
      <table class="data-table">
        <thead>
          <tr>
            <th>Filed</th>
            <th>Form</th>
            <th>Category</th>
            <th>Period</th>
            <th>Description</th>
            <th class="num">SEC</th>
          </tr>
        </thead>
        <tbody>
          {#each filteredFilings as f (f.accession_number)}
            {@const cachedDocs = docsByAccession.get(f.accession_number) ?? []}
            {@const docExcerpt = cachedDocs.length > 0 ? bestDocExcerpt(cachedDocs) : null}
            <tr>
              <td class="mono muted" style="white-space:nowrap">{f.filing_date}</td>
              <td>
                <span class="filing-pill {f.category} mono">{f.form_type}</span>
              </td>
              <td class="muted" style="font-size:12px">{categoryLabel(f.category)}</td>
              <td class="mono dim" style="white-space:nowrap">{f.report_date ?? '—'}</td>
              <td style="max-width:380px">
                <span style="color:var(--fg)">{f.description || f.primary_document || '—'}</span>
                {#if f.items && f.items.length > 0}
                  <span class="sec-item-tags">
                    {#each f.items as code (code)}
                      <span
                        class="sec-item-tag"
                        class:material-alert={ALERT_8K_ITEMS.has(code)}
                        title={MATERIAL_8K_ITEM_LABELS[code]
                          ? `Item ${code}: ${MATERIAL_8K_ITEM_LABELS[code]}`
                          : `Item ${code}`}
                      >
                        {code}
                      </span>
                    {/each}
                  </span>
                {/if}
                {#if docExcerpt}
                  <div class="dim" style="font-size:11.5px;margin-top:3px;line-height:1.35">
                    {docExcerpt}
                  </div>
                {/if}
              </td>
              <td class="num" style="white-space:nowrap">
                {#if cachedDocs.length > 0}
                  <span style="display:inline-flex;gap:4px;margin-right:8px;flex-wrap:wrap;justify-content:flex-end">
                    {#each cachedDocs as dm (dm.doc_role)}
                      <button
                        type="button"
                        class="btn btn-xs"
                        onclick={() => {
                          activeDocAccession = f.accession_number;
                          activeDocRole = dm.doc_role;
                        }}
                      >
                        {docRoleLabel(dm)}
                      </button>
                    {/each}
                  </span>
                {:else if isMaterialTextCandidate(f)}
                  <button
                    type="button"
                    class="btn btn-xs"
                    style="margin-right:8px"
                    disabled={fetchingAcc === f.accession_number}
                    onclick={() => void handleCacheFilingText(f.accession_number)}
                  >
                    {fetchingAcc === f.accession_number ? 'Caching…' : 'Cache text'}
                  </button>
                {/if}
                <a
                  class="insp-link mono"
                  href={f.sec_url}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  Open ↗
                </a>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

{#if activeDocAccession}
  <FilingDocumentDrawer
    assetId={asset.id}
    ticker={sym}
    accession={activeDocAccession}
    initialRole={activeDocRole}
    onClose={() => {
      activeDocAccession = null;
      activeDocRole = null;
    }}
    onUpdated={() => {
      const aid = asset.id;
      void researchApi
        .getFilings(aid)
        .then((res) => {
          if (asset.id === aid) filingsData = res;
        })
        .catch(() => {});
    }}
    {onToast}
  />
{/if}
