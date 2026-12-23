<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    APEX_TIER_LABELS,
    CORNERING_TIER_LABELS,
    EXECUTIVE_ROLE_LABELS,
    FINANCING_QUALITY_LABELS,
    asymmetricAlphaApi,
    type ApexSpecialistFund,
    type ApexTier,
    type BlockerCap,
    type CapTableCorneringReport,
    type CapTableForensicsInput,
    type CicRetention8kInput,
    type CorneringTier,
    type ExecutiveRole,
    type FinancingEventInput,
    type FinancingQuality,
    type InsiderBuyInput,
    type SpecialistHoldingInput,
  } from '../../lib/asymmetricAlphaApi';

  interface Props {
    ticker: string;
    onToast?: (msg: string) => void;
  }

  let { ticker, onToast }: Props = $props();

  let expanded = $state(true);
  let loading = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let report = $state<CapTableCorneringReport | null>(null);
  let updatedAt = $state<string | null>(null);

  let editorOpen = $state(false);
  let directoryOpen = $state(false);
  let dirQuery = $state('');
  let dirTier = $state<ApexTier | ''>('');
  let dirLoading = $state(false);
  let specialists = $state<ApexSpecialistFund[]>([]);

  // Draft editor state
  let draftBasicShares = $state('50000000');
  let draftHoldings = $state<
    Array<{
      fund_name: string;
      cik: string;
      reported_form: string;
      common_shares: string;
      pre_funded_warrant_shares: string;
      convertible_preferred_shares: string;
      standard_warrant_shares: string;
      blocker_cap_key: '' | 'cap499' | 'cap999' | 'cap1999';
      custom_blocker_cap: BlockerCap | null;
      reported_beneficial_pct: string;
    }>
  >([]);
  let draftFinancings = $state<
    Array<{
      filing_date: string;
      form_type: string;
      offering_price: string;
      prior_close_price: string;
      warrant_coverage_pct: string;
      pre_funded_warrant_only: boolean;
      participating_funds_csv: string;
    }>
  >([]);
  let draftInsiderBuys = $state<
    Array<{
      filing_date: string;
      insider_name: string;
      role: ExecutiveRole;
      shares_purchased: string;
      price_per_share: string;
      is_10b5_1_plan: boolean;
      is_open_market_purchase: boolean;
    }>
  >([]);
  let draftCicEvents = $state<
    Array<{
      filing_date: string;
      accession_number: string;
      has_item_502: boolean;
      is_cic_or_retention_agreement: boolean;
      accelerated_vesting_on_cic: boolean;
      covered_roles: ExecutiveRole[];
      summary: string;
    }>
  >([]);

  const EXEC_ROLES = Object.keys(EXECUTIVE_ROLE_LABELS) as ExecutiveRole[];
  let loadSeq = 0;
  let dirSeq = 0;

  function tierTone(tier: CorneringTier): string {
    switch (tier) {
      case 'apex_cornered':
        return 'up';
      case 'high_conviction_cluster':
      case 'emerging_specialist_interest':
        return 'accent';
      case 'dilutive_overhang':
        return 'down';
      default:
        return '';
    }
  }

  function financingTone(q: FinancingQuality): string {
    switch (q) {
      case 'apex_zero_warrant_premium_pipe':
        return 'up';
      case 'clean_follow_on':
        return 'accent';
      case 'toxic_warrant_overhang':
        return 'down';
      default:
        return '';
    }
  }

  function blockerToKey(cap: BlockerCap | null | undefined): '' | 'cap499' | 'cap999' | 'cap1999' {
    if (cap === 'cap499' || cap === 'cap999' || cap === 'cap1999') return cap;
    return '';
  }

  function fmtPct(v: string | number | null | undefined): string {
    if (v === null || v === undefined || v === '') return '—';
    const n = Number(v);
    return Number.isFinite(n) ? `${n.toFixed(2)}%` : String(v);
  }

  function fmtShares(v: string | number | null | undefined): string {
    if (v === null || v === undefined || v === '') return '0';
    const n = Number(v);
    if (!Number.isFinite(n)) return String(v);
    if (Math.abs(n) >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
    if (Math.abs(n) >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
    return n.toFixed(0);
  }

  function hydrateDraft(input: CapTableForensicsInput | null) {
    if (!input) {
      draftBasicShares = '50000000';
      draftHoldings = [];
      draftFinancings = [];
      draftInsiderBuys = [];
      draftCicEvents = [];
      return;
    }
    draftBasicShares = input.basic_shares_outstanding;
    draftHoldings = input.holdings.map((h) => ({
      fund_name: h.fund_name,
      cik: h.cik ?? '',
      reported_form: h.reported_form,
      common_shares: h.common_shares,
      pre_funded_warrant_shares: h.pre_funded_warrant_shares ?? '0',
      convertible_preferred_shares: h.convertible_preferred_shares ?? '0',
      standard_warrant_shares: h.standard_warrant_shares ?? '0',
      blocker_cap_key: blockerToKey(h.blocker_cap),
      custom_blocker_cap:
        h.blocker_cap && typeof h.blocker_cap === 'object' ? h.blocker_cap : null,
      reported_beneficial_pct: h.reported_beneficial_pct ?? '',
    }));
    draftFinancings = input.financings.map((f) => ({
      filing_date: f.filing_date,
      form_type: f.form_type,
      offering_price: f.offering_price,
      prior_close_price: f.prior_close_price,
      warrant_coverage_pct: f.warrant_coverage_pct,
      pre_funded_warrant_only: Boolean(f.pre_funded_warrant_only),
      participating_funds_csv: (f.participating_funds ?? []).join(', '),
    }));
    draftInsiderBuys = input.insider_buys.map((b) => ({
      filing_date: b.filing_date,
      insider_name: b.insider_name,
      role: b.role,
      shares_purchased: b.shares_purchased,
      price_per_share: b.price_per_share,
      is_10b5_1_plan: b.is_10b5_1_plan,
      is_open_market_purchase: b.is_open_market_purchase,
    }));
    draftCicEvents = input.cic_8k_events.map((c) => ({
      filing_date: c.filing_date,
      accession_number: c.accession_number,
      has_item_502: c.has_item_502,
      is_cic_or_retention_agreement: c.is_cic_or_retention_agreement,
      accelerated_vesting_on_cic: Boolean(c.accelerated_vesting_on_cic),
      covered_roles: c.covered_roles?.length ? [...c.covered_roles] : ['ceo', 'cmo'],
      summary: c.summary,
    }));
  }

  async function loadForensics(sym: string) {
    if (!sym.trim()) return;
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await asymmetricAlphaApi.getCompanyCapTableForensics(sym);
      if (seq !== loadSeq) return;
      report = res.report;
      updatedAt = res.updated_at;
      hydrateDraft(res.input);
    } catch (e) {
      if (seq !== loadSeq) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load cap-table forensics';
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  async function loadDirectory() {
    const seq = ++dirSeq;
    dirLoading = true;
    try {
      const res = await asymmetricAlphaApi.listApexSpecialists({
        tier: dirTier || undefined,
        q: dirQuery.trim() || undefined,
      });
      if (seq !== dirSeq) return;
      specialists = res.specialists;
    } catch (e) {
      if (seq !== dirSeq) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load Apex specialist directory';
    } finally {
      if (seq === dirSeq) dirLoading = false;
    }
  }

  $effect(() => {
    void loadForensics(ticker);
  });

  $effect(() => {
    if (directoryOpen) {
      void dirQuery;
      void dirTier;
      void loadDirectory();
    }
  });

  function addHolding(prefill?: ApexSpecialistFund) {
    draftHoldings = [
      ...draftHoldings,
      {
        fund_name: prefill ? prefill.name : '',
        cik: prefill ? prefill.cik : '',
        reported_form: 'SC 13G',
        common_shares: '2000000',
        pre_funded_warrant_shares: '0',
        convertible_preferred_shares: '0',
        standard_warrant_shares: '0',
        blocker_cap_key: 'cap499',
        custom_blocker_cap: null,
        reported_beneficial_pct: '',
      },
    ];
    if (!editorOpen) editorOpen = true;
  }

  function addFinancing() {
    draftFinancings = [
      ...draftFinancings,
      {
        filing_date: new Date().toISOString().slice(0, 10),
        form_type: '8-K PIPE',
        offering_price: '12.50',
        prior_close_price: '12.00',
        warrant_coverage_pct: '0',
        pre_funded_warrant_only: false,
        participating_funds_csv: '',
      },
    ];
  }

  function addInsiderBuy() {
    draftInsiderBuys = [
      ...draftInsiderBuys,
      {
        filing_date: new Date().toISOString().slice(0, 10),
        insider_name: '',
        role: 'cmo',
        shares_purchased: '25000',
        price_per_share: '10.00',
        is_10b5_1_plan: false,
        is_open_market_purchase: true,
      },
    ];
  }

  function addCicEvent() {
    draftCicEvents = [
      ...draftCicEvents,
      {
        filing_date: new Date().toISOString().slice(0, 10),
        accession_number: '',
        has_item_502: true,
        is_cic_or_retention_agreement: true,
        accelerated_vesting_on_cic: true,
        covered_roles: ['ceo', 'cmo'],
        summary: '',
      },
    ];
  }

  async function saveCapTable(e: SubmitEvent) {
    e.preventDefault();
    if (saving) return;
    saving = true;
    error = null;
    try {
      const fallbackDate = new Date().toISOString().slice(0, 10);
      const holdings: SpecialistHoldingInput[] = draftHoldings
        .filter((h) => h.fund_name.trim())
        .map((h) => ({
          fund_name: h.fund_name.trim(),
          cik: h.cik.trim() || null,
          reported_form: h.reported_form.trim() || 'SC 13G',
          common_shares: h.common_shares.trim() || '0',
          pre_funded_warrant_shares: h.pre_funded_warrant_shares.trim() || '0',
          convertible_preferred_shares: h.convertible_preferred_shares.trim() || '0',
          standard_warrant_shares: h.standard_warrant_shares.trim() || '0',
          blocker_cap: h.blocker_cap_key || h.custom_blocker_cap || null,
          reported_beneficial_pct: h.reported_beneficial_pct.trim() || null,
        }));

      const financings: FinancingEventInput[] = draftFinancings
        .filter((f) => f.offering_price.trim() && f.prior_close_price.trim())
        .map((f) => ({
          filing_date: f.filing_date.trim() || fallbackDate,
          form_type: f.form_type.trim() || '8-K PIPE',
          offering_price: f.offering_price.trim(),
          prior_close_price: f.prior_close_price.trim(),
          warrant_coverage_pct: f.warrant_coverage_pct.trim() || '0',
          pre_funded_warrant_only: f.pre_funded_warrant_only,
          participating_funds: f.participating_funds_csv
            .split(',')
            .map((s) => s.trim())
            .filter(Boolean),
        }));

      const insider_buys: InsiderBuyInput[] = draftInsiderBuys
        .filter((b) => b.insider_name.trim())
        .map((b) => ({
          filing_date: b.filing_date.trim() || fallbackDate,
          insider_name: b.insider_name.trim(),
          role: b.role,
          shares_purchased: b.shares_purchased.trim() || '0',
          price_per_share: b.price_per_share.trim() || '0',
          is_10b5_1_plan: b.is_10b5_1_plan,
          is_open_market_purchase: b.is_open_market_purchase,
        }));

      const cic_8k_events: CicRetention8kInput[] = draftCicEvents
        .filter((c) => c.summary.trim() || c.accession_number.trim())
        .map((c) => ({
          filing_date: c.filing_date.trim() || fallbackDate,
          accession_number: c.accession_number.trim() || '8-K',
          has_item_502: c.has_item_502,
          is_cic_or_retention_agreement: c.is_cic_or_retention_agreement,
          accelerated_vesting_on_cic: c.accelerated_vesting_on_cic,
          covered_roles: c.covered_roles?.length ? c.covered_roles : ['ceo', 'cmo'],
          summary: c.summary.trim() || 'Item 5.02 CIC / Retention agreement',
        }));

      const payload: CapTableForensicsInput = {
        ticker: ticker.toUpperCase(),
        basic_shares_outstanding: draftBasicShares.trim() || '1',
        holdings,
        financings,
        insider_buys,
        cic_8k_events,
      };
      const res = await asymmetricAlphaApi.putCompanyCapTableForensics(ticker, payload);
      report = res.report;
      updatedAt = res.updated_at;
      hydrateDraft(res.input);
      editorOpen = false;
      onToast?.(`Cap-table forensics saved for ${res.ticker}`);
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to save cap-table forensics';
    } finally {
      saving = false;
    }
  }
</script>

<section class="res-card">
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <button
        type="button"
        class="btn sm"
        onclick={() => (expanded = !expanded)}
        aria-expanded={expanded}
      >
        {expanded ? '▾' : '▸'} Cap-Table Cornering Forensics
      </button>
      {#if report}
        <span class="p9c-pill mono {tierTone(report.tier)}">
          {Number(report.cornering_score).toFixed(1)} / 100 · {CORNERING_TIER_LABELS[report.tier]}
        </span>
        {#if Number(report.total_hidden_overhang_pct) > 0}
          <span class="p9c-pill warn mono">
            +{fmtPct(report.total_hidden_overhang_pct)} Blocker Overhang
          </span>
        {/if}
      {:else if !loading}
        <span class="p9c-subtitle">No cap-table audit yet</span>
      {/if}
    </div>
    <div class="p9c-actions">
      <button
        type="button"
        class="btn sm"
        onclick={() => {
          expanded = true;
          directoryOpen = !directoryOpen;
        }}
      >
        {directoryOpen ? 'Hide Apex Directory' : 'Apex Directory'}
      </button>
      <button
        type="button"
        class="btn sm"
        onclick={() => {
          expanded = true;
          editorOpen = !editorOpen;
        }}
      >
        {editorOpen ? 'Close Editor' : report ? 'Edit Cap Table' : 'Add Cap-Table Data'}
      </button>
    </div>
  </div>

  {#if expanded}
    <div class="p9c-panel" style="margin-top: 10px;">
      {#if error}
        <div class="p9c-error">{error}</div>
      {/if}

      <!-- Searchable Apex Specialist Directory -->
      {#if directoryOpen}
        <div class="p9c-card">
          <div class="p9c-card-head">
            <span class="p9c-card-title">Curated Apex Biotech Specialist Directory ({specialists.length})</span>
            <div class="p9c-actions">
              <input
                class="input"
                style="max-width: 210px;"
                type="text"
                placeholder="Search fund, alias, or CIK…"
                bind:value={dirQuery}
              />
              <select class="input" style="max-width: 155px;" bind:value={dirTier}>
                <option value="">All Tiers</option>
                <option value="tier1_apex">Tier-1 Apex</option>
                <option value="tier2_specialist">Tier-2 Specialist</option>
              </select>
            </div>
          </div>
          {#if dirLoading}
            <div class="p9c-subtitle">Loading specialists…</div>
          {:else}
            <div class="p9c-dir-grid">
              {#each specialists as fund (fund.cik)}
                <div class="p9c-dir-item">
                  <div style="display:flex;justify-content:space-between;align-items:center;gap:6px">
                    <strong style="font-size:11.5px">{fund.short_name}</strong>
                    <span class="p9c-pill {fund.tier === 'tier1_apex' ? 'up' : 'accent'}">
                      {APEX_TIER_LABELS[fund.tier]}
                    </span>
                  </div>
                  <div class="p9c-subtitle" style="font-size:10.5px">{fund.name}</div>
                  <div style="display:flex;justify-content:space-between;align-items:center;margin-top:2px">
                    <span class="p9c-mono p9c-subtitle" style="font-size:10px">CIK {fund.cik}</span>
                    <button type="button" class="btn sm" onclick={() => addHolding(fund)}>
                      + Add
                    </button>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        </div>
      {/if}

      {#if loading && !report}
        <div class="p9c-empty">Loading cap-table cornering forensics…</div>
      {:else if report}
        <div class="p9c-hero-strip">
          <div class="p9c-score-block">
            <span class="p9c-score-num {tierTone(report.tier)}">
              {Number(report.cornering_score).toFixed(1)}
            </span>
            <span class="p9c-score-denom">/ 100</span>
            <span class="p9c-pill {tierTone(report.tier)}">
              {CORNERING_TIER_LABELS[report.tier]}
            </span>
          </div>
          <div class="p9c-kpi-row">
            <div class="p9c-kpi">
              <span class="p9c-kpi-label">Apex Funds</span>
              <span class="p9c-kpi-val">
                {report.apex_fund_count} ({report.tier1_apex_count} T1)
              </span>
            </div>
            <div class="p9c-kpi">
              <span class="p9c-kpi-label">Reported 13G/D</span>
              <span class="p9c-kpi-val">{fmtPct(report.total_reported_apex_pct)}</span>
            </div>
            <div class="p9c-kpi">
              <span class="p9c-kpi-label">True Economic %</span>
              <span class="p9c-kpi-val up">{fmtPct(report.total_true_economic_apex_pct)}</span>
            </div>
            <div class="p9c-kpi">
              <span class="p9c-kpi-label">Hidden Overhang</span>
              <span class="p9c-kpi-val {Number(report.total_hidden_overhang_pct) > 0 ? 'warn' : ''}">
                +{fmtPct(report.total_hidden_overhang_pct)}
              </span>
            </div>
          </div>
        </div>

        <!-- Alerts (CMO/CSO Form 4, CIC 8-K, Blocker Overhang, PIPE) -->
        {#if report.alerts.length > 0}
          <div class="p9c-signal-list">
            {#each report.alerts as alert, idx (idx)}
              <div
                class="p9c-signal-card {alert.kind === 'toxic_warrant_overhang'
                  ? 'bearish'
                  : alert.severity === 'high'
                    ? 'bullish'
                    : 'warn'}"
              >
                <div class="p9c-signal-head">
                  <span class="p9c-signal-title">{alert.title}</span>
                  <span class="p9c-pill {alert.severity === 'high' ? 'up' : 'warn'}">
                    {alert.severity.toUpperCase()}
                  </span>
                </div>
                <p class="p9c-signal-summary">{alert.detail}</p>
              </div>
            {/each}
          </div>
        {/if}

        <!-- True Economic Ownership vs Reported 13G/13D Table -->
        {#if report.ownership_breakdown.length > 0}
          <div class="p9c-table-wrap">
            <table class="p9c-table">
              <thead>
                <tr>
                  <th>Fund / Holder</th>
                  <th>Tier</th>
                  <th class="num">Common</th>
                  <th class="num">Pre-Funded / Pref</th>
                  <th class="num">Reported %</th>
                  <th class="num">True Econ %</th>
                  <th class="num">Blocker Overhang</th>
                </tr>
              </thead>
              <tbody>
                {#each report.ownership_breakdown as row, idx (idx)}
                  <tr class:p9c-row-highlight={row.blocker_cap_detected}>
                    <td>
                      <strong>{row.matched_apex_fund ?? row.fund_name}</strong>
                      {#if row.blocker_cap_pct}
                        <span class="p9c-pill warn mono" style="margin-left:6px">
                          {row.blocker_cap_pct}% cap
                        </span>
                      {/if}
                    </td>
                    <td>
                      {#if row.apex_tier}
                        <span class="p9c-pill {row.apex_tier === 'tier1_apex' ? 'up' : 'accent'}">
                          {APEX_TIER_LABELS[row.apex_tier]}
                        </span>
                      {:else}
                        <span class="p9c-subtitle">Generalist</span>
                      {/if}
                    </td>
                    <td class="num">{fmtShares(row.common_shares)}</td>
                    <td class="num">
                      {fmtShares(
                        Number(row.pre_funded_warrant_shares) +
                          Number(row.convertible_preferred_shares),
                      )}
                    </td>
                    <td class="num">{fmtPct(row.reported_beneficial_pct)}</td>
                    <td class="num"><strong>{fmtPct(row.true_economic_ownership_pct)}</strong></td>
                    <td class="num">
                      {#if row.blocker_cap_detected}
                        <span class="p9c-pill warn mono">+{fmtPct(row.hidden_economic_overhang_pct)}</span>
                      {:else}
                        —
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}

        <!-- PIPE Financing Quality Badges -->
        {#if report.financing_assessments.length > 0}
          <div class="p9c-card">
            <span class="p9c-card-title">Equity Financing &amp; PIPE Quality ({report.financing_assessments.length})</span>
            <div class="p9c-signal-list">
              {#each report.financing_assessments as fin, idx (idx)}
                <div class="p9c-signal-card {fin.quality === 'toxic_warrant_overhang' ? 'bearish' : 'bullish'}">
                  <div class="p9c-signal-head">
                    <span class="p9c-signal-title p9c-mono">
                      {fin.filing_date} · {fin.form_type}
                    </span>
                    <div class="p9c-actions">
                      <span class="p9c-pill {financingTone(fin.quality)}">
                        {FINANCING_QUALITY_LABELS[fin.quality]}
                      </span>
                      <span class="p9c-pill mono">
                        {Number(fin.discount_or_premium_pct) >= 0 ? '+' : ''}{fmtPct(fin.discount_or_premium_pct)} · {fin.warrant_coverage_pct}% wrts
                      </span>
                    </div>
                  </div>
                  <p class="p9c-signal-summary">{fin.rationale}</p>
                </div>
              {/each}
            </div>
          </div>
        {/if}

        <!-- Qualifying CMO/CSO Form 4 & CIC 8-K Summary -->
        {#if report.qualifying_executive_buys.length > 0 || report.qualifying_cic_events.length > 0}
          <div class="p9c-card">
            <span class="p9c-card-title">Insider Form 4 &amp; Item 5.02 CIC Signals</span>
            <div class="p9c-signal-list">
              {#each report.qualifying_executive_buys as buy, idx (idx)}
                <div class="p9c-signal-card bullish">
                  <div class="p9c-signal-head">
                    <span class="p9c-signal-title">
                      {buy.insider_name} ({EXECUTIVE_ROLE_LABELS[buy.role]})
                    </span>
                    <span class="p9c-pill up mono">
                      {buy.filing_date} · {fmtShares(buy.shares_purchased)} sh @ ${buy.price_per_share}
                    </span>
                  </div>
                </div>
              {/each}
              {#each report.qualifying_cic_events as cic, idx (idx)}
                <div class="p9c-signal-card warn">
                  <div class="p9c-signal-head">
                    <span class="p9c-signal-title p9c-mono">8-K Item 5.02 · {cic.filing_date}</span>
                    <span class="p9c-pill warn">
                      {cic.accelerated_vesting_on_cic ? 'Accelerated CIC Vesting' : 'CIC / Retention'}
                    </span>
                  </div>
                  <p class="p9c-signal-summary">{cic.summary}</p>
                </div>
              {/each}
            </div>
          </div>
        {/if}

        {#if updatedAt}
          <div class="p9c-subtitle p9c-mono">Last updated {updatedAt.slice(0, 10)}</div>
        {/if}
      {:else if !editorOpen}
        <div class="p9c-empty">
          No cap-table cornering forensics recorded for <strong>{ticker.toUpperCase()}</strong> yet.
          Use <strong>Apex Directory</strong> or <strong>Add Cap-Table Data</strong> to unpack 4.99%/9.99% blocker
          pre-funded warrants, PIPE quality, CMO/CSO Form 4 buys, and Item 5.02 CIC agreements.
        </div>
      {/if}

      <!-- Compact Editor -->
      {#if editorOpen}
        <form class="p9c-editor" onsubmit={saveCapTable}>
          <div class="p9c-form-grid">
            <label class="p9c-field">
              <span>Basic Shares Outstanding</span>
              <input class="input p9c-mono" type="text" inputmode="numeric" bind:value={draftBasicShares} required />
            </label>
          </div>

          <!-- Holdings -->
          <div class="p9c-sublist">
            <div class="p9c-section-label">
              <span>Specialist Holdings &amp; Blocker Warrants ({draftHoldings.length})</span>
              <button type="button" class="btn sm" onclick={() => addHolding()}>+ Holder</button>
            </div>
            {#each draftHoldings as h, i (i)}
              <div class="p9c-sublist-row">
                <input class="input" type="text" bind:value={h.fund_name} placeholder="Fund name (e.g. Baker Bros)" />
                <input class="input p9c-mono" type="text" bind:value={h.common_shares} placeholder="Common sh" />
                <input class="input p9c-mono" type="text" bind:value={h.pre_funded_warrant_shares} placeholder="Pre-funded wrts" />
                <select class="input" bind:value={h.blocker_cap_key}>
                  <option value="">No blocker</option>
                  <option value="cap499">4.99% cap</option>
                  <option value="cap999">9.99% cap</option>
                  <option value="cap1999">19.99% cap</option>
                </select>
                <input class="input p9c-mono" type="text" bind:value={h.reported_beneficial_pct} placeholder="Rep % (opt)" />
                <button
                  type="button"
                  class="btn sm"
                  onclick={() => (draftHoldings = draftHoldings.filter((_, idx) => idx !== i))}
                >
                  Remove
                </button>
              </div>
            {/each}
          </div>

          <!-- Financings -->
          <div class="p9c-sublist">
            <div class="p9c-section-label">
              <span>PIPE / Equity Financings ({draftFinancings.length})</span>
              <button type="button" class="btn sm" onclick={addFinancing}>+ Financing</button>
            </div>
            {#each draftFinancings as f, i (i)}
              <div class="p9c-sublist-row">
                <input class="input p9c-mono" type="date" required bind:value={f.filing_date} />
                <input class="input p9c-mono" type="text" bind:value={f.offering_price} placeholder="Offer $" />
                <input class="input p9c-mono" type="text" bind:value={f.prior_close_price} placeholder="Prior Close $" />
                <input class="input p9c-mono" type="text" bind:value={f.warrant_coverage_pct} placeholder="Warrant %" />
                <input class="input" type="text" bind:value={f.participating_funds_csv} placeholder="Participating funds (csv)" />
                <button
                  type="button"
                  class="btn sm"
                  onclick={() => (draftFinancings = draftFinancings.filter((_, idx) => idx !== i))}
                >
                  Remove
                </button>
              </div>
            {/each}
          </div>

          <!-- Insider Buys -->
          <div class="p9c-sublist">
            <div class="p9c-section-label">
              <span>Form 4 Executive Open-Market Buys ({draftInsiderBuys.length})</span>
              <button type="button" class="btn sm" onclick={addInsiderBuy}>+ Form 4</button>
            </div>
            {#each draftInsiderBuys as b, i (i)}
              <div class="p9c-sublist-row">
                <input class="input p9c-mono" type="date" required bind:value={b.filing_date} />
                <input class="input" type="text" bind:value={b.insider_name} placeholder="Executive name" />
                <select class="input" bind:value={b.role}>
                  {#each EXEC_ROLES as r}
                    <option value={r}>{EXECUTIVE_ROLE_LABELS[r]}</option>
                  {/each}
                </select>
                <input class="input p9c-mono" type="text" bind:value={b.shares_purchased} placeholder="Shares" />
                <input class="input p9c-mono" type="text" bind:value={b.price_per_share} placeholder="Price $" />
                <label class="p9c-check-row">
                  <input type="checkbox" bind:checked={b.is_10b5_1_plan} />
                  <span>10b5-1</span>
                </label>
                <button
                  type="button"
                  class="btn sm"
                  onclick={() => (draftInsiderBuys = draftInsiderBuys.filter((_, idx) => idx !== i))}
                >
                  Remove
                </button>
              </div>
            {/each}
          </div>

          <!-- CIC 8-K Events -->
          <div class="p9c-sublist">
            <div class="p9c-section-label">
              <span>8-K Item 5.02 CIC / Retention Signals ({draftCicEvents.length})</span>
              <button type="button" class="btn sm" onclick={addCicEvent}>+ 8-K CIC</button>
            </div>
            {#each draftCicEvents as c, i (i)}
              <div class="p9c-sublist-row">
                <input class="input p9c-mono" type="date" required bind:value={c.filing_date} />
                <input class="input p9c-mono" type="text" bind:value={c.accession_number} placeholder="Accession #" />
                <input class="input" type="text" bind:value={c.summary} placeholder="Summary of CIC / retention terms" />
                <label class="p9c-check-row">
                  <input type="checkbox" bind:checked={c.accelerated_vesting_on_cic} />
                  <span>Accel. Vest</span>
                </label>
                <button
                  type="button"
                  class="btn sm"
                  onclick={() => (draftCicEvents = draftCicEvents.filter((_, idx) => idx !== i))}
                >
                  Remove
                </button>
              </div>
            {/each}
          </div>

          <div class="p9c-actions" style="justify-content: flex-end;">
            <button type="button" class="btn sm" onclick={() => (editorOpen = false)}>Cancel</button>
            <button type="submit" class="btn sm btn-primary" disabled={saving}>
              {saving ? 'Saving…' : 'Save & Score Cap Table'}
            </button>
          </div>
        </form>
      {/if}
    </div>
  {/if}
</section>
