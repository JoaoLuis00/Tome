<script lang="ts">
  import { assetSymbol } from '../../lib/format';
  import { researchApi } from '../../lib/researchApi';
  import type {
    InvestmentScorecard,
    RuleAutomation,
    RuleStatus,
    ScorecardRuleKey,
    ScorecardRuleResult,
  } from '../../lib/researchTypes';
  import type { Asset } from '../../lib/types';

  interface Props {
    asset: Asset;
    initialScorecard?: InvestmentScorecard | null;
    onToast?: (msg: string) => void;
  }

  let { asset, initialScorecard = null, onToast }: Props = $props();

  let scorecard = $state<InvestmentScorecard | null>(null);
  let loading = $state(true);
  let syncingLandscape = $state(false);
  let error = $state<string | null>(null);

  // Inline override editor state
  let editingRule = $state<ScorecardRuleKey | null>(null);
  let draftStatus = $state<RuleStatus | ''>('');
  let draftRationale = $state('');
  let draftNamedCompetitors = $state('');
  let draftCrossMoa = $state('');
  let draftAcquirerFit = $state('');
  let draftP23Count = $state('');
  let saving = $state(false);
  let loadSeq = 0;

  const sym = $derived(assetSymbol(asset));

  async function load(id: string, syncLandscape = false) {
    const seq = ++loadSeq;
    if (syncLandscape) syncingLandscape = true;
    else loading = true;
    error = null;
    try {
      const res = await researchApi.getScorecard(id, syncLandscape);
      if (seq !== loadSeq || asset.id !== id) return;
      scorecard = res;
      if (syncLandscape) onToast?.('Synced ClinicalTrials.gov competition count');
    } catch (err) {
      if (seq !== loadSeq || asset.id !== id) return;
      error = err instanceof Error ? err.message : 'Failed to load 7-Rule Scorecard';
    } finally {
      if (seq === loadSeq && asset.id === id) {
        loading = false;
        syncingLandscape = false;
      }
    }
  }

  $effect(() => {
    const id = asset.id;
    editingRule = null;
    saving = false;
    syncingLandscape = false;
    if (initialScorecard && initialScorecard.asset_id === id) {
      scorecard = initialScorecard;
      loading = false;
      error = null;
      return () => {
        loadSeq += 1;
      };
    }
    scorecard = null;
    void load(id, false);
    return () => {
      loadSeq += 1;
    };
  });

  function openEditor(rule: ScorecardRuleResult) {
    if (editingRule === rule.rule_key) {
      editingRule = null;
      return;
    }
    const ov = rule.manual_override;
    editingRule = rule.rule_key;
    draftStatus = ov?.status_override ?? '';
    draftRationale = ov?.rationale ?? '';
    draftNamedCompetitors = ov?.named_competitors ?? '';
    draftCrossMoa = ov?.cross_moa_note ?? '';
    draftAcquirerFit = ov?.acquirer_fit_note ?? '';
    draftP23Count =
      ov?.competing_p23_trial_count !== null && ov?.competing_p23_trial_count !== undefined
        ? String(ov.competing_p23_trial_count)
        : '';
  }

  async function handleSaveOverride(e: SubmitEvent, ruleKey: ScorecardRuleKey) {
    e.preventDefault();
    const aid = asset.id;
    saving = true;
    error = null;
    try {
      const parsedCount = draftP23Count.trim() ? Number.parseInt(draftP23Count.trim(), 10) : null;
      const res = await researchApi.putScorecardOverride(aid, ruleKey, {
        status_override: draftStatus || null,
        rationale: draftRationale.trim(),
        named_competitors: draftNamedCompetitors.trim() || null,
        cross_moa_note: draftCrossMoa.trim() || null,
        acquirer_fit_note: draftAcquirerFit.trim() || null,
        competing_p23_trial_count:
          parsedCount !== null && Number.isFinite(parsedCount) && parsedCount >= 0
            ? parsedCount
            : null,
      });
      if (asset.id === aid) {
        scorecard = res;
        editingRule = null;
      }
      onToast?.('Saved scorecard override');
    } catch (err) {
      if (asset.id === aid) {
        error = err instanceof Error ? err.message : 'Failed to save override';
      }
    } finally {
      if (asset.id === aid) saving = false;
    }
  }

  async function handleResetOverride(ruleKey: ScorecardRuleKey) {
    const aid = asset.id;
    saving = true;
    error = null;
    try {
      const res = await researchApi.deleteScorecardOverride(aid, ruleKey);
      if (asset.id === aid) {
        scorecard = res;
        editingRule = null;
      }
      onToast?.('Reset rule to automated evaluation');
    } catch (err) {
      if (asset.id === aid) {
        error = err instanceof Error ? err.message : 'Failed to reset override';
      }
    } finally {
      if (asset.id === aid) saving = false;
    }
  }

  function statusLabel(s: RuleStatus): string {
    if (s === 'pass') return 'Pass';
    if (s === 'watch') return 'Watch';
    if (s === 'fail') return 'Fail';
    return 'Needs Data';
  }

  function autoLabel(a: RuleAutomation): string {
    if (a === 'auto') return 'AUTO';
    if (a === 'semi_auto') return 'SEMI';
    return 'QUAL';
  }

  function flagLabel(code: string): string {
    switch (code) {
      case 'IRA_9YR_SMALL_MOLECULE':
        return 'IRA 9Y Small Mol';
      case 'IRA_13YR_BIOLOGIC':
        return 'IRA 13Y Biologic';
      case 'PUT_RED_FLAG':
        return 'Put Red Flag';
      case 'SPECIALIST_CLUSTER_ADD':
        return 'Specialist Cluster +';
      case 'RECENT_IPO_13F_DEBUT':
        return 'IPO Debut 13F';
      case 'IPO_SHARE_CONVERSION':
        return 'IPO Share Conv.';
      case 'SHELF_ACTIVE':
        return 'Active S-3/424B5';
      case 'FUNDING_CLIFF':
        return 'Pre-Catalyst Cliff';
      case 'HIGH_DILUTION_1Y':
        return 'High 1Y Dilution';
      case 'CROWDED_FIELD':
        return 'Crowded Field';
      case 'NEGATIVE_EV':
        return 'Negative EV';
      case 'PLATFORM_OPTIONALITY':
        return 'Platform';
      case 'LEAD_READOUT_MISSED':
        return 'Lead Missed';
      case 'WEAK_H_DRUG':
        return 'Weak H_drug';
      default:
        return code;
    }
  }
</script>

<section class="res-card">
  <div class="res-card-head">
    <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
      <span class="micro-label">7-Rule Biotech Investment Scorecard · {sym}</span>
      {#if scorecard}
        <span class="sc-grade-badge grade-{scorecard.overall_grade.toLowerCase()} mono">
          Grade {scorecard.overall_grade}
        </span>
        {#if scorecard.ipo_status?.is_recent_ipo}
          <span
            class="ipo-pill"
            class:heuristic={scorecard.ipo_status.confidence === 'heuristic'}
            title={scorecard.ipo_status.is_ipo_debut_quarter
              ? `${scorecard.ipo_status.label} — debut 13F quarter & IPO share conversion context applied`
              : scorecard.ipo_status.label}
          >
            {scorecard.ipo_status.label}
          </span>
        {/if}
        {#if scorecard.overall_score_pct}
          <span class="mono" style="font-size:13px;font-weight:600;color:var(--fg)">
            {scorecard.overall_score_pct}%
          </span>
        {/if}
        <span class="dim mono" style="font-size:11.5px">
          {scorecard.pass_count}P · {scorecard.watch_count}W · {scorecard.fail_count}F · {scorecard.needs_data_count}ND
        </span>
      {/if}
    </div>
    <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
      <button
        type="button"
        class="btn sm"
        disabled={loading || syncingLandscape}
        onclick={() => void load(asset.id, true)}
      >
        {syncingLandscape ? 'Syncing CT.gov…' : 'Sync Competition (CT.gov)'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="form-error">{error}</div>
  {/if}

  {#if loading}
    <div class="empty-state" style="padding:20px">Evaluating 7 investment rules…</div>
  {:else if scorecard}
    <div class="sc-verdict-bar">
      <span>{scorecard.summary_verdict}</span>
      <span class="dim mono" style="font-size:11px">
        Evaluated {scorecard.evaluated_at.slice(0, 10)}
      </span>
    </div>

    <div class="sc-rule-list">
      {#each scorecard.rules as rule (rule.rule_key)}
        <div class="sc-rule-row">
          <div class="sc-rule-main">
            <div class="sc-rule-left">
              <span class="sc-rule-num mono">{rule.rule_number}</span>
              <div style="min-width:0">
                <div style="display:flex;align-items:center;gap:6px;flex-wrap:wrap">
                  <strong style="font-size:13px;color:var(--fg)">{rule.title}</strong>
                  <span class="sc-auto-tag mono">{autoLabel(rule.automation)}</span>
                  {#if rule.is_overridden}
                    <span class="sc-override-tag mono" title="Auto was {statusLabel(rule.auto_status)}">
                      OVERRIDE
                    </span>
                  {/if}
                </div>
                <div class="sc-evidence">{rule.evidence}</div>
                {#if rule.flags.length > 0}
                  <div class="sc-flags">
                    {#each rule.flags as f (f)}
                      <span
                        class="sc-flag-pill mono"
                        class:bad={f === 'PUT_RED_FLAG' || f === 'FUNDING_CLIFF' || f === 'CROWDED_FIELD' || f === 'LEAD_READOUT_MISSED' || f === 'WEAK_H_DRUG'}
                        class:warn={f === 'IRA_9YR_SMALL_MOLECULE' || f === 'SHELF_ACTIVE' || f === 'HIGH_DILUTION_1Y'}
                        class:good={f === 'IRA_13YR_BIOLOGIC' || f === 'SPECIALIST_CLUSTER_ADD' || f === 'NEGATIVE_EV' || f === 'PLATFORM_OPTIONALITY'}
                      >
                        {flagLabel(f)}
                      </span>
                    {/each}
                  </div>
                {/if}
              </div>
            </div>

            <div class="sc-rule-right">
              <span class="sc-status-pill {rule.effective_status}">
                {statusLabel(rule.effective_status)}
              </span>
              <button
                type="button"
                class="btn btn-xs"
                onclick={() => openEditor(rule)}
              >
                {editingRule === rule.rule_key ? 'Close' : 'Review / Override'}
              </button>
            </div>
          </div>

          {#if editingRule === rule.rule_key}
            <form class="sc-editor" onsubmit={(e) => void handleSaveOverride(e, rule.rule_key)}>
              <div class="sc-editor-grid">
                <label class="res-field">
                  <span class="micro-label" style="font-size:10.5px">Manual Status Override</span>
                  <select class="input" bind:value={draftStatus}>
                    <option value="">Auto ({statusLabel(rule.auto_status)})</option>
                    <option value="pass">Pass</option>
                    <option value="watch">Watch</option>
                    <option value="fail">Fail</option>
                    <option value="needs_data">Needs Data</option>
                  </select>
                </label>

                {#if rule.rule_key === 'rule_1_dominance'}
                  <label class="res-field">
                    <span class="micro-label" style="font-size:10.5px">Named Competitors</span>
                    <input
                      class="input"
                      placeholder="e.g. LLY retatrutide, NVO CagriSema"
                      bind:value={draftNamedCompetitors}
                    />
                  </label>
                {:else if rule.rule_key === 'rule_2_acquirer_value'}
                  <label class="res-field">
                    <span class="micro-label" style="font-size:10.5px">Acquirer Fit Notes</span>
                    <input
                      class="input"
                      placeholder="e.g. PFE / AZN cardiometabolic bolt-on"
                      bind:value={draftAcquirerFit}
                    />
                  </label>
                {:else if rule.rule_key === 'rule_6_minimal_competition'}
                  <label class="res-field">
                    <span class="micro-label" style="font-size:10.5px">Phase 2/3 Competing Trials</span>
                    <input
                      class="input mono"
                      inputmode="numeric"
                      placeholder="e.g. 4"
                      bind:value={draftP23Count}
                    />
                  </label>
                  <label class="res-field">
                    <span class="micro-label" style="font-size:10.5px">Cross-MoA Override Note</span>
                    <input
                      class="input"
                      placeholder="e.g. First oral dual-agonist in class"
                      bind:value={draftCrossMoa}
                    />
                  </label>
                {/if}
              </div>

              <label class="res-field">
                <span class="micro-label" style="font-size:10.5px">Diligence Rationale</span>
                <input
                  class="input"
                  placeholder="Concise rationale for override or review notes…"
                  bind:value={draftRationale}
                />
              </label>

              <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap">
                <div>
                  {#if rule.manual_override}
                    <button
                      type="button"
                      class="btn btn-xs btn-danger"
                      disabled={saving}
                      onclick={() => void handleResetOverride(rule.rule_key)}
                    >
                      Reset to Auto
                    </button>
                  {/if}
                </div>
                <div style="display:flex;gap:8px">
                  <button type="button" class="btn btn-xs" onclick={() => (editingRule = null)}>
                    Cancel
                  </button>
                  <button type="submit" class="btn btn-primary btn-xs" disabled={saving}>
                    {saving ? 'Saving…' : 'Save Rule'}
                  </button>
                </div>
              </div>
            </form>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</section>

<style>
  .sc-grade-badge {
    font-size: 11.5px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: var(--radius-xs);
    background: var(--tag-bg);
    color: var(--fg);
  }
  .sc-grade-badge.grade-a {
    background: var(--up-container);
    color: var(--on-up-container);
  }
  .sc-grade-badge.grade-b {
    background: var(--accent-container);
    color: var(--on-accent-container);
  }
  .sc-grade-badge.grade-c {
    background: var(--warn-soft);
    color: var(--warn);
  }
  .sc-grade-badge.grade-d,
  .sc-grade-badge.grade-f {
    background: var(--down-container);
    color: var(--on-down-container);
  }
  .sc-verdict-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding: 8px 10px;
    margin-bottom: 10px;
    border-radius: var(--radius-sm);
    background: var(--bg-subtle);
    font-size: 12.5px;
    color: var(--fg-secondary);
  }
  .sc-rule-list {
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--border-subtle);
  }
  .sc-rule-row {
    border-bottom: 1px solid var(--border-subtle);
    padding: 10px 2px;
  }
  .sc-rule-main {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }
  .sc-rule-left {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    min-width: 0;
  }
  .sc-rule-num {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border-radius: var(--radius-xs);
    background: var(--bg-subtle);
    color: var(--fg-muted);
    font-size: 11px;
    font-weight: 700;
    flex-shrink: 0;
    margin-top: 1px;
  }
  .sc-auto-tag {
    font-size: 10px;
    font-weight: 600;
    padding: 1px 5px;
    border-radius: 3px;
    background: var(--bg-subtle);
    color: var(--fg-muted);
  }
  .sc-override-tag {
    font-size: 10px;
    font-weight: 700;
    padding: 1px 5px;
    border-radius: 3px;
    background: var(--accent-container);
    color: var(--on-accent-container);
  }
  .sc-evidence {
    font-size: 12px;
    color: var(--fg-secondary);
    line-height: 1.45;
    margin-top: 3px;
  }
  .sc-flags {
    display: flex;
    gap: 5px;
    flex-wrap: wrap;
    margin-top: 5px;
  }
  .sc-flag-pill {
    font-size: 10.5px;
    padding: 1px 6px;
    border-radius: 3px;
    background: var(--tag-bg);
    color: var(--fg-muted);
  }
  .sc-flag-pill.good {
    background: var(--up-container);
    color: var(--on-up-container);
  }
  .sc-flag-pill.warn {
    background: var(--warn-soft);
    color: var(--warn);
  }
  .sc-flag-pill.bad {
    background: var(--down-container);
    color: var(--on-down-container);
  }
  .sc-rule-right {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }
  .sc-status-pill {
    font-size: 11px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: var(--radius-xs);
    text-transform: uppercase;
    letter-spacing: 0.03em;
  }
  .sc-status-pill.pass {
    background: var(--up-container);
    color: var(--on-up-container);
  }
  .sc-status-pill.watch {
    background: var(--warn-soft);
    color: var(--warn);
  }
  .sc-status-pill.fail {
    background: var(--down-container);
    color: var(--on-down-container);
  }
  .sc-status-pill.needs_data {
    background: var(--tag-bg);
    color: var(--fg-muted);
  }
  .sc-editor {
    margin-top: 10px;
    margin-left: 32px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--bg-low);
    border: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .sc-editor-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 8px;
  }
</style>
