<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    phase9aApi,
    type CommercialModel,
    type ExclusivityType,
    type ExpeditedDesignation,
    type FdaReviewDivision,
    type IpExclusivityProfile,
    type ProgramRnpvRegulatoryResponse,
    type RampCurve,
    type RegulatoryCompressionInput,
  } from '../../lib/phase9aApi';

  interface Props {
    programId: string;
    programName?: string;
    programStage?: string;
    indication?: string;
    onToast?: (msg: string) => void;
  }

  let { programId, programName = '', programStage = 'Phase 2', indication = '', onToast }: Props =
    $props();

  const NOW_YEAR = new Date().getFullYear();

  let loading = $state(false);
  let saving = $state(false);
  let running = $state(false);
  let error = $state<string | null>(null);
  let loadedProgramId = $state<string | null>(null);

  // Commercial Model editable fields (peak sales & R&D in $M for ergonomic entry)
  let launchYear = $state(NOW_YEAR + 4);
  let peakSalesM = $state('1000');
  let yearsToPeak = $state(5);
  let loeYear = $state(NOW_YEAR + 14);
  let postLoeErosionPct = $state('80');
  let operatingMarginPct = $state('75');
  let waccPct = $state('12');
  let taxRatePct = $state('21');
  let ownershipPct = $state('100');
  let posPct = $state('35');
  let rampCurve = $state<RampCurve>('s_curve');
  let royaltyRatePct = $state('');
  let firstRoyaltyTierCap = $state<string | null>(null);
  let extraRoyaltyTiers = $state<CommercialModel['royalty_tiers']>([]);
  let rdYearsCsv = $state(`${NOW_YEAR + 1}:40, ${NOW_YEAR + 2}:60, ${NOW_YEAR + 3}:50`);

  // IP Exclusivity Profile editable fields
  let earliestPatentExpiry = $state('');
  let latestCompositionExpiry = $state('');
  let fdaExclusivityEnd = $state('');
  let exclusivityType = $state<'' | ExclusivityType>('');
  let orangePurpleSource = $state('');

  // Regulatory Compression & PRV Floor inputs
  let includeRegulatory = $state(true);
  let division = $state<FdaReviewDivision>('oncology');
  let trialPhase = $state('Phase 1/2');
  let singleArm = $state(true);
  let enrollmentN = $state(90);
  let surrogateEndpoint = $state('');
  let expeditedDesignations = $state<ExpeditedDesignation[]>([]);
  let enterpriseValueM = $state('');
  let prvValueM = $state('100');
  let projectedApprovalDate = $state('');
  let rpddGrantedBeforeSunset = $state<'' | 'yes' | 'no'>('');

  // Output state
  let result = $state<ProgramRnpvRegulatoryResponse | null>(null);
  let showCashFlows = $state(false);
  let lastUpdatedAt = $state<string | null>(null);

  const ALL_DESIGNATIONS: { value: ExpeditedDesignation; label: string }[] = [
    { value: 'btd', label: 'BTD' },
    { value: 'rmat', label: 'RMAT' },
    { value: 'orphan', label: 'Orphan' },
    { value: 'rpdd', label: 'RPDD' },
    { value: 'fast_track', label: 'Fast Track' },
  ];

  let loadSeq = 0;

  function resetCommercialDefaults() {
    launchYear = NOW_YEAR + 4;
    peakSalesM = '1000';
    yearsToPeak = 5;
    loeYear = NOW_YEAR + 14;
    postLoeErosionPct = '80';
    operatingMarginPct = '75';
    waccPct = '12';
    taxRatePct = '21';
    ownershipPct = '100';
    posPct = '35';
    rampCurve = 's_curve';
    royaltyRatePct = '';
    firstRoyaltyTierCap = null;
    extraRoyaltyTiers = [];
    rdYearsCsv = `${NOW_YEAR + 1}:40, ${NOW_YEAR + 2}:60, ${NOW_YEAR + 3}:50`;
  }

  function resetIpDefaults() {
    earliestPatentExpiry = '';
    latestCompositionExpiry = '';
    fdaExclusivityEnd = '';
    exclusivityType = '';
    orangePurpleSource = '';
  }

  function resetRegulatoryDefaults() {
    division = 'oncology';
    trialPhase = programStage || 'Phase 1/2';
    singleArm = true;
    enrollmentN = 90;
    surrogateEndpoint = '';
    expeditedDesignations = [];
    enterpriseValueM = '';
    prvValueM = '100';
    projectedApprovalDate = '';
    rpddGrantedBeforeSunset = '';
  }

  $effect(() => {
    const id = programId;
    if (id && loadedProgramId !== id) {
      loadedProgramId = id;
      resetCommercialDefaults();
      resetIpDefaults();
      resetRegulatoryDefaults();
      result = null;
      lastUpdatedAt = null;
      void loadProgramData(id);
    }
  });

  function usdToMillionsStr(usd: string): string {
    const n = Number(usd);
    if (!Number.isFinite(n)) return '0';
    return String(Math.round((n / 1_000_000) * 100) / 100);
  }

  function millionsStrToUsd(mStr: string): string {
    const n = Number(mStr.trim());
    if (!Number.isFinite(n)) return '0';
    return String(Math.round(n * 1_000_000));
  }

  function populateFromCommercial(m: CommercialModel) {
    launchYear = m.launch_year;
    peakSalesM = usdToMillionsStr(m.peak_sales_usd);
    yearsToPeak = m.years_to_peak;
    loeYear = m.loe_year;
    postLoeErosionPct = m.post_loe_erosion_pct;
    operatingMarginPct = m.operating_margin_pct;
    waccPct = m.wacc_pct;
    taxRatePct = m.tax_rate_pct;
    ownershipPct = m.ownership_pct;
    posPct = m.pos_pct;
    rampCurve = m.ramp_curve;
    royaltyRatePct = m.royalty_tiers[0]?.rate_pct ?? '';
    firstRoyaltyTierCap = m.royalty_tiers[0]?.up_to_sales_usd ?? null;
    extraRoyaltyTiers = m.royalty_tiers.slice(1).map((t) => ({ ...t }));
    rdYearsCsv = m.rd_spend_schedule
      .map((r) => `${r.year}:${usdToMillionsStr(r.spend_usd)}`)
      .join(', ');
  }

  function populateFromIp(ip: IpExclusivityProfile) {
    earliestPatentExpiry = ip.earliest_patent_expiry ?? '';
    latestCompositionExpiry = ip.latest_composition_expiry ?? '';
    fdaExclusivityEnd = ip.fda_exclusivity_end ?? '';
    exclusivityType = ip.exclusivity_type ?? '';
    orangePurpleSource = ip.orange_purple_book_source ?? '';
  }

  function buildCommercialModel(): CommercialModel {
    const rd_spend_schedule = rdYearsCsv
      .split(',')
      .map((chunk) => chunk.trim())
      .filter(Boolean)
      .map((chunk) => {
        const [yrRaw, amtRaw] = chunk.split(':').map((s) => s.trim());
        const year = Number.parseInt(yrRaw ?? '', 10);
        const spend_usd = millionsStrToUsd(amtRaw ?? '0');
        return Number.isFinite(year) ? { year, spend_usd } : null;
      })
      .filter((x): x is { year: number; spend_usd: string } => x !== null);

    const royalty_tiers = royaltyRatePct.trim()
      ? [
          { up_to_sales_usd: firstRoyaltyTierCap, rate_pct: royaltyRatePct.trim() },
          ...extraRoyaltyTiers,
        ]
      : [...extraRoyaltyTiers];

    return {
      launch_year: Number(launchYear) || NOW_YEAR + 4,
      peak_sales_usd: millionsStrToUsd(peakSalesM),
      years_to_peak: Math.max(1, Number(yearsToPeak) || 5),
      loe_year: Number(loeYear) || NOW_YEAR + 14,
      post_loe_erosion_pct: postLoeErosionPct.trim() || '80',
      operating_margin_pct: operatingMarginPct.trim() || '75',
      wacc_pct: waccPct.trim() || '12',
      tax_rate_pct: taxRatePct.trim() || '21',
      ownership_pct: ownershipPct.trim() || '100',
      royalty_tiers,
      rd_spend_schedule,
      pos_pct: posPct.trim() || '35',
      ramp_curve: rampCurve,
    };
  }

  function buildIpProfile(): IpExclusivityProfile {
    return {
      earliest_patent_expiry: earliestPatentExpiry.trim() || null,
      latest_composition_expiry: latestCompositionExpiry.trim() || null,
      fda_exclusivity_end: fdaExclusivityEnd.trim() || null,
      exclusivity_type: exclusivityType || null,
      orange_purple_book_source: orangePurpleSource.trim() || null,
    };
  }

  function buildRegulatoryInput(): RegulatoryCompressionInput {
    return {
      division,
      trial_phase: trialPhase.trim() || 'Phase 2',
      single_arm: singleArm,
      enrollment_n: Math.max(1, Number(enrollmentN) || 60),
      surrogate_endpoint: surrogateEndpoint.trim() || null,
      expedited_designations: expeditedDesignations,
      enterprise_value_usd: enterpriseValueM.trim() ? millionsStrToUsd(enterpriseValueM) : null,
      prv_estimated_value_usd: prvValueM.trim() ? millionsStrToUsd(prvValueM) : null,
      projected_approval_date: projectedApprovalDate.trim() || null,
      rpdd_granted_before_sunset:
        rpddGrantedBeforeSunset === 'yes'
          ? true
          : rpddGrantedBeforeSunset === 'no'
            ? false
            : null,
    };
  }

  async function loadProgramData(id: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const [stored, rnpvRes] = await Promise.all([
        phase9aApi.getProgramCommercialIp(id),
        phase9aApi.getProgramRnpvRegulatory(id),
      ]);
      if (seq !== loadSeq || id !== programId) return;
      if (stored.commercial_model) {
        populateFromCommercial(stored.commercial_model);
      } else {
        resetCommercialDefaults();
      }
      if (stored.ip_profile) {
        populateFromIp(stored.ip_profile);
      } else {
        resetIpDefaults();
      }
      lastUpdatedAt = stored.updated_at;
      result = rnpvRes;
    } catch (e) {
      if (seq !== loadSeq || id !== programId) return;
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      if (seq === loadSeq && id === programId) loading = false;
    }
  }

  async function handleSave() {
    saving = true;
    error = null;
    try {
      const commercial_model = buildCommercialModel();
      const ip_profile = buildIpProfile();
      const saved = await phase9aApi.putProgramCommercialIp(programId, {
        commercial_model,
        ip_profile,
      });
      lastUpdatedAt = saved.updated_at;
      onToast?.('Saved commercial model & IP exclusivity profile');
      await handleRunValuation();
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      saving = false;
    }
  }

  async function handleRunValuation() {
    running = true;
    error = null;
    try {
      result = await phase9aApi.postProgramRnpvRegulatory(programId, {
        commercial_model: buildCommercialModel(),
        ip_profile: buildIpProfile(),
        valuation_year: NOW_YEAR,
        regulatory_input: includeRegulatory ? buildRegulatoryInput() : null,
      });
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      running = false;
    }
  }

  function toggleDesignation(d: ExpeditedDesignation) {
    if (expeditedDesignations.includes(d)) {
      expeditedDesignations = expeditedDesignations.filter((x) => x !== d);
    } else {
      expeditedDesignations = [...expeditedDesignations, d];
    }
  }

  function fmtUsdCompact(raw: string | null | undefined): string {
    if (raw == null || raw === '') return '—';
    const n = Number(raw);
    if (!Number.isFinite(n)) return raw;
    const sign = n < 0 ? '-' : '';
    const abs = Math.abs(n);
    if (abs >= 1_000_000_000) return `${sign}$${(abs / 1_000_000_000).toFixed(2)}B`;
    if (abs >= 1_000_000) return `${sign}$${(abs / 1_000_000).toFixed(1)}M`;
    if (abs >= 1_000) return `${sign}$${(abs / 1_000).toFixed(0)}K`;
    return `${sign}$${abs.toFixed(0)}`;
  }

  function fmtRatioPct(raw: string | null | undefined): string {
    if (raw == null || raw === '') return '—';
    const n = Number(raw);
    if (!Number.isFinite(n)) return raw;
    return `${(n * 100).toFixed(1)}%`;
  }
</script>

<div style="display:flex;flex-direction:column;gap:12px">
  {#if error}
    <div class="p9a-banner critical">{error}</div>
  {/if}

  {#if loading && !result}
    <div class="p9a-muted">Loading commercial model &amp; rNPV schedule…</div>
  {/if}

  <!-- Valuation Readout KPIs -->
  {#if result}
    {@const rv = result.rnpv}
    <div class="p9a-card">
      <div class="p9a-card-head">
        <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
          <span class="p9a-card-title">
            Deterministic Decimal rNPV {programName ? `· ${programName}` : ''}
          </span>
          {#if result.used_default_model}
            <span class="p9a-pill warn">Default Template (Unsaved)</span>
          {:else if lastUpdatedAt}
            <span class="p9a-pill mono">Saved {lastUpdatedAt.slice(0, 10)}</span>
          {/if}
        </div>
        <button
          type="button"
          class="btn sm"
          onclick={() => (showCashFlows = !showCashFlows)}
        >
          {showCashFlows ? 'Hide Cash Flows' : `Cash Flows (${rv.yearly_cash_flows.length}y)`}
        </button>
      </div>

      <div class="p9a-kpi-strip">
        <div class="p9a-kpi">
          <span class="p9a-kpi-label">Risk-Adjusted NPV</span>
          <span class="p9a-kpi-val {Number(rv.risk_adjusted_npv) >= 0 ? 'up' : 'down'}">
            {fmtUsdCompact(rv.risk_adjusted_npv)}
          </span>
          <span class="p9a-kpi-sub">Base year {rv.valuation_year}</span>
        </div>
        <div class="p9a-kpi">
          <span class="p9a-kpi-label">Unrisked NPV</span>
          <span class="p9a-kpi-val">{fmtUsdCompact(rv.unrisked_npv)}</span>
          <span class="p9a-kpi-sub">PV R&amp;D: {fmtUsdCompact(rv.pv_rd_costs)}</span>
        </div>
        <div class="p9a-kpi">
          <span class="p9a-kpi-label">Effective LOE Year</span>
          <span class="p9a-kpi-val">{rv.effective_loe_year}</span>
          <span class="p9a-kpi-sub">Patent + Statutory max</span>
        </div>
        <div class="p9a-kpi">
          <span class="p9a-kpi-label">WACC ±2% Sensitivity</span>
          <span class="p9a-kpi-val" style="font-size:13px">
            {fmtUsdCompact(rv.sensitivity_wacc_low)} / {fmtUsdCompact(rv.sensitivity_wacc_high)}
          </span>
          <span class="p9a-kpi-sub">WACC -2% (Bull) · +2% (Bear)</span>
        </div>
      </div>

      {#if showCashFlows && rv.yearly_cash_flows.length > 0}
        <div class="p9a-table-wrap">
          <table class="p9a-table">
            <thead>
              <tr>
                <th>Year</th>
                <th class="num">Gross Sales</th>
                <th class="num">NOPAT</th>
                <th class="num">R&amp;D Spend</th>
                <th class="num">Unrisked FCF</th>
                <th class="num">PV FCF</th>
              </tr>
            </thead>
            <tbody>
              {#each rv.yearly_cash_flows as cf (cf.year)}
                <tr class:post-loe-row={cf.is_post_loe}>
                  <td class="p9a-mono">
                    {cf.year}
                    {#if cf.is_post_loe}
                      <span class="p9a-pill" style="margin-left:4px">Post-LOE</span>
                    {/if}
                  </td>
                  <td class="num">{fmtUsdCompact(cf.gross_sales_usd)}</td>
                  <td class="num">{fmtUsdCompact(cf.nopat_usd)}</td>
                  <td class="num">{fmtUsdCompact(cf.rd_spend_usd)}</td>
                  <td class="num">{fmtUsdCompact(cf.unrisked_fcf_usd)}</td>
                  <td class="num">{fmtUsdCompact(cf.pv_unrisked_fcf_usd)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </div>

    <!-- Regulatory Compression & PRV Floor Report -->
    {#if result.regulatory}
      {@const reg = result.regulatory}
      <div class="p9a-card">
        <div class="p9a-card-head">
          <span class="p9a-card-title">FDA Regulatory Compression &amp; PRV Floor</span>
          <div style="display:flex;gap:6px;flex-wrap:wrap">
            {#if reg.prv_eligible}
              <span class="p9a-pill {reg.prv_floor_flag ? 'up' : 'accent'} mono">
                PRV / EV: {fmtRatioPct(reg.prv_to_ev_ratio)}
                {#if reg.prv_floor_flag} · Floor Active{/if}
              </span>
            {:else}
              <span class="p9a-pill">PRV Ineligible</span>
            {/if}
          </div>
        </div>

        {#if reg.rpdd_sunset_warning}
          <div class="p9a-banner critical">
            <div class="p9a-banner-title">
              <span>RPDD Statutory Sunset Warning</span>
              <span class="p9a-pill down">Sunset Risk</span>
            </div>
            <span>{reg.rpdd_sunset_warning}</span>
          </div>
        {/if}

        <div class="p9a-kpi-strip">
          <div class="p9a-kpi">
            <span class="p9a-kpi-label">Stealth-Registrational Score</span>
            <span
              class="p9a-kpi-val {reg.stealth_registrational_score >= 65
                ? 'up'
                : reg.stealth_registrational_score >= 40
                  ? 'warn'
                  : ''}"
            >
              {reg.stealth_registrational_score} / 100
            </span>
            <div class="p9a-meter-row" style="margin-top:2px">
              <div class="p9a-meter-track">
                <div
                  class="p9a-meter-fill"
                  style="width:{reg.stealth_registrational_score}%;background:{reg.stealth_registrational_score >=
                  65
                    ? 'var(--up)'
                    : reg.stealth_registrational_score >= 40
                      ? 'var(--warn)'
                      : 'var(--accent)'}"
                ></div>
              </div>
            </div>
          </div>
          <div class="p9a-kpi">
            <span class="p9a-kpi-label">PRV Transfer Value</span>
            <span class="p9a-kpi-val">{fmtUsdCompact(reg.prv_estimated_value_usd)}</span>
            <span class="p9a-kpi-sub">
              {reg.prv_floor_flag ? '≥70% EV downside floor' : 'Voucher estimate'}
            </span>
          </div>
          <div class="p9a-kpi">
            <span class="p9a-kpi-label">Matched FDA Precedents</span>
            <span class="p9a-kpi-val">{reg.matched_precedents.length}</span>
            <span class="p9a-kpi-sub">Division accelerated approvals</span>
          </div>
        </div>

        {#if reg.rationale.length > 0}
          <ul style="margin:0;padding-left:16px;font-size:11.5px;color:var(--fg-secondary);line-height:1.5">
            {#each reg.rationale as line, i (i)}
              <li>{line}</li>
            {/each}
          </ul>
        {/if}

        {#if reg.matched_precedents.length > 0}
          <div class="p9a-table-wrap">
            <table class="p9a-table">
              <thead>
                <tr>
                  <th>Precedent Drug</th>
                  <th>Indication</th>
                  <th class="num">Year</th>
                  <th class="num">N</th>
                  <th>Surrogate Endpoint</th>
                </tr>
              </thead>
              <tbody>
                {#each reg.matched_precedents as pr (pr.drug_name + pr.approval_year)}
                  <tr>
                    <td>
                      <strong>{pr.drug_name}</strong>
                      {#if pr.single_arm}
                        <span class="p9a-pill" style="margin-left:4px">Single-Arm</span>
                      {/if}
                    </td>
                    <td class="p9a-muted">{pr.indication}</td>
                    <td class="num">{pr.approval_year}</td>
                    <td class="num">{pr.enrollment_n}</td>
                    <td>{pr.surrogate_endpoint}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </div>
    {/if}
  {/if}

  <!-- Commercial Model & IP Exclusivity Form -->
  <div class="p9a-card">
    <div class="p9a-card-head">
      <span class="p9a-card-title">Commercial Assumptions &amp; IP / LOE Profile</span>
      <div style="display:flex;gap:6px">
        <button type="button" class="btn sm" disabled={saving} onclick={() => void handleSave()}>
          {saving ? 'Saving…' : 'Save Commercial & IP'}
        </button>
        <button
          type="button"
          class="btn primary sm"
          disabled={running}
          onclick={() => void handleRunValuation()}
        >
          {running ? 'Running…' : 'Run rNPV & Regulatory'}
        </button>
      </div>
    </div>

    <div class="p9a-form-grid">
      <div class="p9a-field">
        <span>Launch Year</span>
        <input class="input" type="number" bind:value={launchYear} />
      </div>
      <div class="p9a-field">
        <span>Peak Sales ($M)</span>
        <input class="input" bind:value={peakSalesM} />
      </div>
      <div class="p9a-field">
        <span>Years to Peak</span>
        <input class="input" type="number" bind:value={yearsToPeak} />
      </div>
      <div class="p9a-field">
        <span>Model LOE Year</span>
        <input class="input" type="number" bind:value={loeYear} />
      </div>
      <div class="p9a-field">
        <span>Post-LOE Erosion (%)</span>
        <input class="input" bind:value={postLoeErosionPct} />
      </div>
      <div class="p9a-field">
        <span>Operating Margin (%)</span>
        <input class="input" bind:value={operatingMarginPct} />
      </div>
      <div class="p9a-field">
        <span>WACC (%)</span>
        <input class="input" bind:value={waccPct} />
      </div>
      <div class="p9a-field">
        <span>Tax Rate (%)</span>
        <input class="input" bind:value={taxRatePct} />
      </div>
      <div class="p9a-field">
        <span>Ownership (%)</span>
        <input class="input" bind:value={ownershipPct} />
      </div>
      <div class="p9a-field">
        <span>PoS (%)</span>
        <input class="input" bind:value={posPct} />
      </div>
      <div class="p9a-field">
        <span>Ramp Curve</span>
        <select class="input" bind:value={rampCurve}>
          <option value="s_curve">S-Curve</option>
          <option value="linear">Linear</option>
        </select>
      </div>
      <div class="p9a-field">
        <span>Flat Royalty (%)</span>
        <input class="input" bind:value={royaltyRatePct} placeholder="Optional" />
      </div>
    </div>

    <div class="p9a-field">
      <span>R&amp;D Spend Schedule (year:$M, comma-separated)</span>
      <input class="input p9a-mono" bind:value={rdYearsCsv} placeholder="2027:40, 2028:60" />
    </div>

    <div class="p9a-divider"></div>
    <div class="p9a-muted" style="font-weight:600">IP &amp; Statutory Exclusivity (Orange / Purple Book)</div>
    <div class="p9a-form-grid">
      <div class="p9a-field">
        <span>Earliest Patent Expiry</span>
        <input class="input" type="date" bind:value={earliestPatentExpiry} />
      </div>
      <div class="p9a-field">
        <span>Latest Composition Expiry</span>
        <input class="input" type="date" bind:value={latestCompositionExpiry} />
      </div>
      <div class="p9a-field">
        <span>FDA Exclusivity End</span>
        <input class="input" type="date" bind:value={fdaExclusivityEnd} />
      </div>
      <div class="p9a-field">
        <span>Exclusivity Type</span>
        <select class="input" bind:value={exclusivityType}>
          <option value="">None / Unspecified</option>
          <option value="nce">NCE (5 yr)</option>
          <option value="biologic_12yr">Biologic (12 yr)</option>
          <option value="orphan_7yr">Orphan (7 yr)</option>
          <option value="pediatric_6mo">Pediatric (+6 mo)</option>
        </select>
      </div>
      <div class="p9a-field">
        <span>Source Note</span>
        <input
          class="input"
          bind:value={orangePurpleSource}
          placeholder="Orange Book / 10-K"
        />
      </div>
    </div>

    <div class="p9a-divider"></div>
    <div class="p9a-card-head">
      <label style="display:inline-flex;align-items:center;gap:6px;font-size:12px;font-weight:600;cursor:pointer">
        <input type="checkbox" bind:checked={includeRegulatory} />
        <span>Include Regulatory Compression &amp; PRV Floor Assessment</span>
      </label>
      {#if indication}
        <span class="p9a-muted">{indication}</span>
      {/if}
    </div>

    {#if includeRegulatory}
      <div class="p9a-form-grid">
        <div class="p9a-field">
          <span>FDA Division</span>
          <select class="input" bind:value={division}>
            <option value="oncology">Oncology (OCE)</option>
            <option value="neurology">Neurology</option>
            <option value="rare_disease">Rare Disease</option>
            <option value="cardio_renal">Cardio-Renal</option>
            <option value="immunology">Immunology</option>
            <option value="infectious">Infectious</option>
          </select>
        </div>
        <div class="p9a-field">
          <span>Trial Phase</span>
          <input class="input" bind:value={trialPhase} placeholder="Phase 1/2" />
        </div>
        <div class="p9a-field">
          <span>Enrollment N</span>
          <input class="input" type="number" bind:value={enrollmentN} />
        </div>
        <div class="p9a-field">
          <span>Surrogate Endpoint</span>
          <input
            class="input"
            bind:value={surrogateEndpoint}
            placeholder="e.g. ORR + DOR, NfL"
          />
        </div>
        <div class="p9a-field">
          <span>Company EV ($M)</span>
          <input class="input" bind:value={enterpriseValueM} placeholder="e.g. 120" />
        </div>
        <div class="p9a-field">
          <span>PRV Est. Value ($M)</span>
          <input class="input" bind:value={prvValueM} placeholder="100" />
        </div>
        <div class="p9a-field">
          <span>Projected Approval</span>
          <input class="input" type="date" bind:value={projectedApprovalDate} />
        </div>
        <div class="p9a-field">
          <span>RPDD Pre-Sunset?</span>
          <select class="input" bind:value={rpddGrantedBeforeSunset}>
            <option value="">Unspecified</option>
            <option value="yes">Yes (Pre-Dec 2024)</option>
            <option value="no">No / Post-Sunset</option>
          </select>
        </div>
      </div>

      <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap">
        <div class="p9a-chip-row">
          {#each ALL_DESIGNATIONS as d (d.value)}
            <button
              type="button"
              class="p9a-chip"
              class:active={expeditedDesignations.includes(d.value)}
              onclick={() => toggleDesignation(d.value)}
            >
              {d.label}
            </button>
          {/each}
        </div>
        <label style="display:inline-flex;align-items:center;gap:6px;font-size:12px">
          <input type="checkbox" bind:checked={singleArm} />
          <span>Single-Arm Trial</span>
        </label>
      </div>
    {/if}
  </div>
</div>
