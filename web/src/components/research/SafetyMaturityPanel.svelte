<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    phase9aApi,
    type AeOriginTag,
    type TrialSafetyMaturityResponse,
  } from '../../lib/phase9aApi';

  interface Props {
    nctId: string;
    onToast?: (msg: string) => void;
  }

  let { nctId, onToast }: Props = $props();

  let expanded = $state(false);
  let loadedNct = $state<string | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);

  let data = $state<TrialSafetyMaturityResponse | null>(null);

  // Query controls
  let drugClass = $state('');
  let targetGene = $state('');
  let followUpMonths = $state('');
  let aeTerms = $state('');

  let immatureAssessments = $derived(
    (data?.maturity_assessments ?? []).filter((m) => m.is_immature),
  );

  let classOptions = $derived(
    Array.from(new Set((data?.available_class_benchmarks ?? []).map((b) => b.drug_class))),
  );

  let loadSeq = 0;

  function resetDefaults() {
    drugClass = '';
    targetGene = '';
    followUpMonths = '';
    aeTerms = '';
  }

  $effect(() => {
    const id = nctId;
    if (loadedNct && loadedNct !== id) {
      loadedNct = null;
      data = null;
      error = null;
      resetDefaults();
    }
    if (expanded && id && loadedNct !== id) {
      void runAnalysis(id, false);
    }
  });

  async function runAnalysis(id = nctId, notify = true) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await phase9aApi.getTrialSafetyMaturity(id, {
        drug_class: drugClass,
        target_gene: targetGene,
        median_follow_up_months: followUpMonths,
        ae_terms: aeTerms,
      });
      if (seq !== loadSeq || id !== nctId) return;
      data = res;
      loadedNct = id;
      if (notify) {
        onToast?.('Safety maturity & organ-origin analysis updated');
      }
    } catch (e) {
      if (seq !== loadSeq || id !== nctId) return;
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      if (seq === loadSeq && id === nctId) loading = false;
    }
  }

  function fmtDec(val: string | null | undefined, digits = 2): string {
    if (val == null || val === '') return '—';
    const n = Number(val);
    if (!Number.isFinite(n)) return val;
    return n.toFixed(digits);
  }

  function riskClass(tier: string): string {
    if (tier === 'high') return 'down';
    if (tier === 'moderate') return 'warn';
    return 'up';
  }

  function originPillClass(tag: AeOriginTag): string {
    if (tag === 'on_target_class_ceiling') return 'down';
    if (tag === 'off_target_chemical_liability') return 'accent';
    return '';
  }

  function originLabel(tag: AeOriginTag): string {
    if (tag === 'on_target_class_ceiling') return 'On-Target Class Ceiling';
    if (tag === 'off_target_chemical_liability') return 'Off-Target Chemical Liability';
    return 'Indeterminate';
  }
</script>

<section class="p9a-section">
  <button
    type="button"
    class="p9a-disclosure-btn"
    aria-expanded={expanded}
    onclick={() => (expanded = !expanded)}
  >
    <div class="p9a-disclosure-left">
      <span class="p9a-chevron">{expanded ? '▾' : '▸'}</span>
      <div>
        <div class="p9a-disclosure-title">Safety Maturity &amp; Organ-Origin Deconvolution</div>
        <div class="p9a-disclosure-sub">
          Patient-Year Tolerability · Class Onset Maturity · On-Target vs. Off-Target AE Attribution
        </div>
      </div>
    </div>
    <div class="p9a-disclosure-right">
      {#if loadedNct === nctId && data}
        {#if immatureAssessments.length > 0}
          <span class="p9a-pill down">Immature Window</span>
        {:else if data.exposure_normalized.length > 0}
          <span class="p9a-pill mono">{data.exposure_normalized.length} arms</span>
        {/if}
      {:else}
        <span class="p9a-pill">Expand</span>
      {/if}
    </div>
  </button>

  {#if expanded}
    <div class="p9a-body">
      {#if error}
        <div class="p9a-banner critical">{error}</div>
      {/if}

      <form
        class="p9a-card"
        onsubmit={(e) => {
          e.preventDefault();
          void runAnalysis(nctId, true);
        }}
      >
        <div class="p9a-form-grid">
          <div class="p9a-field">
            <label for="sm-class">Drug Class Benchmark</label>
            <select id="sm-class" class="input" bind:value={drugClass}>
              <option value="">All / Auto-match</option>
              {#each classOptions as cls (cls)}
                <option value={cls}>{cls}</option>
              {/each}
            </select>
          </div>
          <div class="p9a-field">
            <label for="sm-gene">Target Gene (GTEx/HPA)</label>
            <input
              id="sm-gene"
              class="input"
              placeholder="e.g. ERBB2, EGFR, BTK"
              bind:value={targetGene}
            />
          </div>
          <div class="p9a-field">
            <label for="sm-fu">Follow-up Override (mo)</label>
            <input
              id="sm-fu"
              class="input"
              placeholder={data?.effective_median_follow_up_months ?? 'Auto from profile'}
              bind:value={followUpMonths}
            />
          </div>
          <div class="p9a-field">
            <label for="sm-aes">AE Terms (comma-sep)</label>
            <input
              id="sm-aes"
              class="input"
              placeholder="Auto from SAE terms (e.g. ILD, colitis)"
              bind:value={aeTerms}
            />
          </div>
        </div>
        <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap">
          <span class="p9a-muted">
            Effective follow-up:
            <strong class="p9a-mono">
              {data?.effective_median_follow_up_months
                ? `${fmtDec(data.effective_median_follow_up_months, 1)} mo`
                : 'Not recorded'}
            </strong>
          </span>
          <button type="submit" class="btn primary sm" disabled={loading}>
            {loading ? 'Analyzing…' : 'Analyze Safety Maturity'}
          </button>
        </div>
      </form>

      {#if data}
        <!-- Immature Safety Window Banner(s) -->
        {#if immatureAssessments.length > 0}
          {#each immatureAssessments as m (m.drug_class + m.sentinel_toxicity)}
            {@const severe = Number(m.maturity_ratio) < 0.75}
            <div class="p9a-banner {severe ? 'critical' : ''}">
              <div class="p9a-banner-title">
                <span>Immature Safety Window — {m.drug_class} ({m.sentinel_toxicity})</span>
                <span class="p9a-pill mono {severe ? 'down' : 'warn'}">
                  {fmtDec(m.observed_median_follow_up_months, 1)} mo / {fmtDec(
                    m.recommended_maturity_months,
                    1,
                  )} mo rec (onset {fmtDec(m.benchmark_onset_months, 1)} mo)
                </span>
              </div>
              <span>{m.summary}</span>
            </div>
          {/each}
        {:else if data.maturity_assessments.length > 0}
          <div class="p9a-banner positive">
            <div class="p9a-banner-title">
              <span>Follow-Up Maturity Adequate</span>
              <span class="p9a-pill up">
                {data.maturity_assessments.length} class benchmark{data.maturity_assessments
                  .length === 1
                  ? ''
                  : 's'} cleared
              </span>
            </div>
            <span>
              Observed follow-up ({fmtDec(data.effective_median_follow_up_months, 1)} mo) meets
              selected class onset benchmarks.
            </span>
          </div>
        {/if}

        <!-- Exposure-Normalized Tolerability Table -->
        <div class="p9a-card">
          <div class="p9a-card-head">
            <span class="p9a-card-title">Exposure-Normalized Tolerability (Per Patient-Year)</span>
            <span class="p9a-pill mono">{data.arm_count} arm{data.arm_count === 1 ? '' : 's'}</span>
          </div>
          {#if data.exposure_normalized.length === 0}
            <div class="p9a-muted">
              No arm-level safety slices or follow-up duration found for {nctId}. Provide a
              follow-up override above or record a safety readout to compute patient-year rates.
            </div>
          {:else}
            <div class="p9a-table-wrap">
              <table class="p9a-table">
                <thead>
                  <tr>
                    <th>Arm</th>
                    <th class="num">N</th>
                    <th class="num">F/U (mo)</th>
                    <th class="num">Pt-Yrs</th>
                    <th class="num">Events / PY</th>
                    <th class="num">Disc+W/D / PY</th>
                    <th class="num">Raw Comp %</th>
                    <th>Tier</th>
                  </tr>
                </thead>
                <tbody>
                  {#each data.exposure_normalized as row (row.arm_name)}
                    <tr>
                      <td><strong>{row.arm_name}</strong></td>
                      <td class="num">{row.started_n}</td>
                      <td class="num">{fmtDec(row.median_follow_up_months, 1)}</td>
                      <td class="num">{fmtDec(row.patient_years_exposure, 1)}</td>
                      <td class="num">{fmtDec(row.events_per_patient_year, 2)}</td>
                      <td class="num">{fmtDec(row.discontinuation_plus_withdrawal_per_py, 2)}</td>
                      <td class="num">{fmtDec(row.raw_composite_rate_pct, 1)}%</td>
                      <td>
                        <span class="p9a-pill {riskClass(row.risk_tier)}">{row.risk_tier}</span>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
        </div>

        <!-- On-Target / Off-Target AE Organ-Origin Attribution -->
        {#if data.ae_organ_deconvolutions.length > 0}
          <div class="p9a-card">
            <div class="p9a-card-head">
              <span class="p9a-card-title">
                AE Organ-Origin Attribution
                {#if data.target_gene}
                  <span class="p9a-pill accent" style="margin-left:4px">{data.target_gene}</span>
                {/if}
              </span>
            </div>
            <div style="display:flex;flex-direction:column;gap:8px">
              {#each data.ae_organ_deconvolutions as ae (ae.ae_term)}
                <div
                  style="display:flex;flex-direction:column;gap:4px;padding-bottom:8px;border-bottom:1px solid var(--border-subtle)"
                >
                  <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap">
                    <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                      <strong style="font-size:12.5px">{ae.ae_term}</strong>
                      {#each ae.mapped_organs as org (org)}
                        <span class="p9a-pill">{org}</span>
                      {/each}
                    </div>
                    <span class="p9a-pill {originPillClass(ae.origin_tag)}">
                      {originLabel(ae.origin_tag)}
                    </span>
                  </div>
                  <div class="p9a-muted">{ae.rationale}</div>
                  {#if ae.matched_knockout_phenotypes.length > 0}
                    <div class="p9a-muted">
                      <strong>Knockout phenotypes:</strong>
                      {ae.matched_knockout_phenotypes.join(', ')}
                    </div>
                  {/if}
                </div>
              {/each}
            </div>
          </div>
        {:else if data.target_gene}
          <div class="p9a-muted">
            No AE terms available for organ-origin deconvolution on {data.target_gene}. Enter
            comma-separated AE terms above (e.g. <code>ILD, diarrhea, rash</code>).
          </div>
        {/if}
      {/if}
    </div>
  {/if}
</section>
