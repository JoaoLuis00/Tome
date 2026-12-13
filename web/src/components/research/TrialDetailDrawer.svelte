<script lang="ts">
  import type {
    ClinicalTrial,
    EndpointHardness,
    TrialAmendmentKind,
    TrialRevision,
  } from '../../lib/researchTypes';
  import { researchApi } from '../../lib/researchApi';
  import TrialCrossExamTab from './TrialCrossExamTab.svelte';
  import TrialReadoutsPanel from './TrialReadoutsPanel.svelte';
  import StatForensicsPanel from './StatForensicsPanel.svelte';
  import SafetyMaturityPanel from './SafetyMaturityPanel.svelte';

  type DrawerTab = 'protocol' | 'outcomes' | 'readouts' | 'cross_exam' | 'revisions';

  interface Props {
    trial: ClinicalTrial;
    initialTab?: DrawerTab;
    onClose: () => void;
    onTrialUpdated?: (updated: ClinicalTrial) => void;
    onReadoutsChanged?: () => void;
    onToast?: (msg: string) => void;
  }

  let {
    trial,
    initialTab = 'protocol',
    onClose,
    onTrialUpdated,
    onReadoutsChanged,
    onToast,
  }: Props = $props();

  const ENDPOINT_OPTIONS: { value: '' | EndpointHardness; label: string }[] = [
    { value: '', label: 'Auto-classified' },
    { value: 'hard_clinical', label: 'Hard Clinical (25 pts)' },
    { value: 'validated_surrogate', label: 'Validated Surrogate (18 pts)' },
    { value: 'safety_pk', label: 'Safety / PK' },
    { value: 'exploratory_biomarker', label: 'Exploratory / Biomarker (8 pts)' },
    { value: 'unknown', label: 'Unknown (10 pts)' },
  ];

  const AMENDMENT_KIND_LABELS: Record<TrialAmendmentKind, string> = {
    status_changed: 'Status',
    primary_completion_changed: 'Primary completion',
    enrollment_changed: 'Enrollment',
    primary_endpoint_changed: 'Primary endpoint',
    arms_changed: 'Arms',
    results_posted: 'Results',
    why_stopped_added: 'Stopped',
    eligibility_changed: 'Eligibility',
    outcome_timeframe_changed: 'Timeframe',
    site_footprint_shrunk: 'Site footprint',
    secondary_outcome_changed: 'Secondary endpoint',
  };

  function amendmentKindLabel(kind: TrialAmendmentKind): string {
    return AMENDMENT_KIND_LABELS[kind] ?? fmtEnum(kind);
  }

  function showAmendmentDiff(kind: TrialAmendmentKind, field: string): boolean {
    return (
      field === 'primary_outcomes' ||
      kind === 'eligibility_changed' ||
      kind === 'outcome_timeframe_changed' ||
      kind === 'site_footprint_shrunk' ||
      kind === 'secondary_outcome_changed'
    );
  }

  function fmtPct1(raw: string | null | undefined): string {
    if (raw === null || raw === undefined || raw === '') return '—';
    const n = Number(raw);
    return Number.isFinite(n) ? `${n.toFixed(0)}%` : '—';
  }

  let activeTab = $state<DrawerTab>('protocol');
  let readoutCount = $state<number>(0);
  $effect(() => {
    readoutCount = trial.readout_count ?? 0;
  });
  let lastTrialId = $state<string | null>(null);
  let revisions = $state<TrialRevision[]>([]);
  let loadingRevs = $state(false);
  let revsLoadedKey = $state<string | null>(null);
  let savingOverride = $state(false);
  let showCriteria = $state(false);

  const proto = $derived(trial.protocol ?? null);
  const rigor = $derived(trial.rigor ?? null);

  function gradeClass(grade: string | undefined): string {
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

  function pctWidth(score: string, max: string): number {
    const s = Number(score);
    const m = Number(max);
    if (!Number.isFinite(s) || !Number.isFinite(m) || m <= 0) return 0;
    return Math.max(0, Math.min(100, Math.round((s / m) * 100)));
  }

  function fmtEnum(raw: string | null | undefined): string {
    if (!raw) return '—';
    return raw
      .toLowerCase()
      .split('_')
      .map((w) => (w ? w[0].toUpperCase() + w.slice(1) : ''))
      .join(' ');
  }

  $effect(() => {
    const id = trial.id;
    const initTab = initialTab;
    if (lastTrialId !== id) {
      lastTrialId = id;
      activeTab = initTab;
      revisions = [];
      revsLoadedKey = null;
      showCriteria = false;
    }
  });

  $effect(() => {
    const id = trial.id;
    const revCount = trial.revision_count ?? 0;
    const tab = activeTab;
    const key = `${id}:${revCount}`;
    if (tab !== 'revisions' || revsLoadedKey === key) return;

    let cancelled = false;
    loadingRevs = true;
    researchApi
      .listTrialRevisions(id, 50)
      .then((rows) => {
        if (!cancelled) {
          revisions = rows;
          revsLoadedKey = key;
        }
      })
      .catch((err) => {
        if (!cancelled) {
          onToast?.(err instanceof Error ? err.message : 'Failed to load protocol history');
        }
      })
      .finally(() => {
        if (!cancelled) {
          loadingRevs = false;
        }
      });

    return () => {
      cancelled = true;
    };
  });

  async function handleEndpointOverrideChange(val: string) {
    savingOverride = true;
    try {
      const updated = await researchApi.updateTrial(trial.id, {
        endpoint_hardness_override: (val || null) as EndpointHardness | null,
      });
      onTrialUpdated?.(updated);
      onToast?.(`Updated endpoint classification for ${trial.nct_id}`);
    } catch (err) {
      onToast?.(err instanceof Error ? err.message : 'Failed to save override');
    } finally {
      savingOverride = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      onClose();
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="modal-backdrop" role="presentation" onclick={onClose}>
  <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions -->
  <div class="modal ti-modal-wide" tabindex="-1" onclick={(e) => e.stopPropagation()} role="dialog" aria-modal="true" aria-label={`Protocol details for ${trial.nct_id}`}>
    <div class="modal-head">
      <div>
        <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
          <strong class="mono" style="font-size:15px">{trial.nct_id}</strong>
          {#if proto?.acronym}
            <span class="pf-tag">{proto.acronym}</span>
          {/if}
          <span class="trial-meta-chip">{trial.phase || 'N/A'}</span>
          <span class="trial-meta-chip">{trial.overall_status || 'UNKNOWN'}</span>
          {#if proto?.has_results}
            <span class="trial-meta-chip results">Results Posted</span>
          {/if}
          {#if rigor}
            <button
              type="button"
              class="rigor-pill {gradeClass(rigor.grade)}"
              title="Jump to Trial Design Rigor Scorecard"
              onclick={() => (activeTab = 'protocol')}
            >
              Rigor {rigor.grade} · {Number(rigor.total).toFixed(0)}/100
            </button>
          {/if}
          <a
            class="mono filing-link"
            style="font-size:12px"
            href={`https://clinicaltrials.gov/study/${trial.nct_id}`}
            target="_blank"
            rel="noopener noreferrer"
          >
            CT.gov ↗
          </a>
        </div>
        <div style="font-size:13px;color:var(--fg-secondary);margin-top:4px">
          {trial.brief_title || 'Untitled study'}
        </div>
      </div>
      <button type="button" class="icon-btn" aria-label="Close" onclick={onClose}>×</button>
    </div>

    <div class="ti-modal-body">
      {#if proto?.why_stopped}
        <div class="ti-stop-banner">
          <strong>Why Stopped:</strong> {proto.why_stopped}
        </div>
      {/if}

      <div class="mode-seg compact" style="align-self:flex-start">
        <button
          type="button"
          class="mode-seg-btn"
          class:active={activeTab === 'protocol'}
          onclick={() => (activeTab = 'protocol')}
        >
          Design &amp; Eligibility
        </button>
        <button
          type="button"
          class="mode-seg-btn"
          class:active={activeTab === 'outcomes'}
          onclick={() => (activeTab = 'outcomes')}
        >
          Arms ({proto?.arm_groups.length ?? 0}) &amp; Endpoints ({(proto?.primary_outcomes.length ?? 0) + (proto?.secondary_outcomes.length ?? 0)})
        </button>
        <button
          type="button"
          class="mode-seg-btn"
          class:active={activeTab === 'readouts'}
          onclick={() => (activeTab = 'readouts')}
        >
          Readouts &amp; Stats ({readoutCount})
        </button>
        <button
          type="button"
          class="mode-seg-btn"
          class:active={activeTab === 'cross_exam'}
          onclick={() => (activeTab = 'cross_exam')}
        >
          Cross-exam
        </button>
        <button
          type="button"
          class="mode-seg-btn"
          class:active={activeTab === 'revisions'}
          onclick={() => (activeTab = 'revisions')}
        >
          Protocol Changelog ({trial.revision_count ?? 0})
        </button>
      </div>

      {#if activeTab === 'protocol'}
        {#if rigor}
          <div class="ti-score-header">
            <div class="ti-grade-box">
              <span class="ti-grade-letter rigor-pill {gradeClass(rigor.grade)}" style="border:none;background:transparent;padding:0">
                {rigor.grade}
              </span>
              <span class="ti-grade-pts mono">{Number(rigor.total).toFixed(0)}/100</span>
            </div>
            <div>
              <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap;margin-bottom:8px">
                <strong style="font-size:13px">Trial Design Rigor Scorecard</strong>
                <label style="display:flex;align-items:center;gap:6px;font-size:11.5px;color:var(--fg-muted)">
                  <span>Primary Endpoint:</span>
                  <select
                    class="input"
                    style="padding:3px 6px;font-size:11.5px;width:auto"
                    value={trial.endpoint_hardness_override ?? ''}
                    disabled={savingOverride}
                    onchange={(e) => handleEndpointOverrideChange((e.currentTarget as HTMLSelectElement).value)}
                  >
                    {#each ENDPOINT_OPTIONS as opt}
                      <option value={opt.value}>{opt.label}</option>
                    {/each}
                  </select>
                </label>
              </div>
              <div class="ti-dim-list">
                {#each rigor.dimensions as d (d.key)}
                  <div class="ti-dim-row">
                    <div class="ti-dim-top">
                      <span>{d.label}</span>
                      <span class="mono">{Number(d.score).toFixed(0)}/{Number(d.max_score).toFixed(0)}</span>
                    </div>
                    <div class="ti-dim-bar">
                      <div class="ti-dim-fill" style={`width:${pctWidth(d.score, d.max_score)}%`}></div>
                    </div>
                    <div class="field-hint" style="font-size:11px">{d.detail}</div>
                  </div>
                {/each}
              </div>
              {#if rigor.flags.length > 0}
                <div class="ti-flag-row">
                  {#each rigor.flags as flag}
                    <span class="ti-flag-pill">{flag}</span>
                  {/each}
                </div>
              {/if}
            </div>
          </div>
        {:else}
          <div class="ti-notice-banner">
            Deep protocol metadata has not been synced for <span class="mono">{trial.nct_id}</span> yet. Click
            <strong>Sync Trials</strong> to fetch study design, masking, arms, endpoints, and rigor score.
          </div>
        {/if}

        {#if proto}
          <div class="ti-kv-grid">
            <div>
              <div class="ti-kv-label">Sponsor</div>
              <div class="ti-kv-val">
                {proto.sponsor || '—'}
                {#if proto.sponsor_class}
                  <span class="field-hint">({fmtEnum(proto.sponsor_class)})</span>
                {/if}
              </div>
            </div>
            <div>
              <div class="ti-kv-label">Study Type / Purpose</div>
              <div class="ti-kv-val">
                {fmtEnum(proto.study_type)}
                {#if proto.primary_purpose} · {fmtEnum(proto.primary_purpose)}{/if}
              </div>
            </div>
            <div>
              <div class="ti-kv-label">Allocation / Model</div>
              <div class="ti-kv-val">
                {fmtEnum(proto.allocation)} · {fmtEnum(proto.intervention_model)}
              </div>
            </div>
            <div>
              <div class="ti-kv-label">Masking</div>
              <div class="ti-kv-val">
                {fmtEnum(proto.masking)}
                {#if proto.masked_roles.length > 0}
                  <span class="field-hint">({proto.masked_roles.map(fmtEnum).join(', ')})</span>
                {/if}
              </div>
            </div>
            <div>
              <div class="ti-kv-label">Enrollment</div>
              <div class="ti-kv-val mono">
                {trial.enrollment ? trial.enrollment.toLocaleString() : '—'}
                {#if proto.enrollment_type}
                  <span class="field-hint">({fmtEnum(proto.enrollment_type)})</span>
                {/if}
              </div>
            </div>
            <div>
              <div class="ti-kv-label">Sites &amp; Countries</div>
              <div class="ti-kv-val">
                {proto.site_count != null && proto.site_count > 0
                  ? `${proto.site_count} ${proto.site_count === 1 ? 'site' : 'sites'}`
                  : '—'}
                {#if proto.recruiting_site_count != null}
                  <span class="field-hint fr-num"> ({proto.recruiting_site_count} recruiting)</span>
                {/if}
                {#if proto.us_eu_site_share_pct != null}
                  <span class="field-hint fr-num"> · US+EU {fmtPct1(proto.us_eu_site_share_pct)}</span>
                {/if}
                {#if proto.countries.length > 0}
                  <span class="field-hint">
                    · {proto.countries.slice(0, 4).join(', ')}{proto.countries.length > 4 ? ` +${proto.countries.length - 4}` : ''}
                  </span>
                {/if}
              </div>
            </div>
            {#if proto.has_dmc !== null && proto.has_dmc !== undefined}
              <div>
                <div class="ti-kv-label">Data Monitoring (DMC)</div>
                <div class="ti-kv-val fr-num">{proto.has_dmc ? 'Yes' : 'No'}</div>
              </div>
            {/if}
            <div>
              <div class="ti-kv-label">Start / Last CT.gov Update</div>
              <div class="ti-kv-val mono">
                {proto.start_date ?? '—'} / {proto.last_update_post_date ?? '—'}
              </div>
            </div>
            <div>
              <div class="ti-kv-label">Eligibility Snapshot</div>
              <div class="ti-kv-val">
                {fmtEnum(proto.eligibility_sex)} · {proto.eligibility_min_age ?? 'Any'} – {proto.eligibility_max_age ?? 'Any'}
                {#if proto.healthy_volunteers !== null && proto.healthy_volunteers !== undefined}
                  · {proto.healthy_volunteers ? 'Accepts healthy' : 'Patients only'}
                {/if}
              </div>
            </div>
          </div>

          {#if proto.collaborators.length > 0}
            <div>
              <div class="ti-section-title">Collaborators / Partners</div>
              <div style="font-size:12.5px">{proto.collaborators.join(', ')}</div>
            </div>
          {/if}

          {#if proto.eligibility_criteria}
            <div>
              <div style="display:flex;align-items:center;justify-content:space-between">
                <div class="ti-section-title">Inclusion / Exclusion Criteria</div>
                <button
                  type="button"
                  class="btn sm"
                  onclick={() => (showCriteria = !showCriteria)}
                >
                  {showCriteria ? 'Hide criteria' : 'Show criteria'}
                </button>
              </div>
              {#if showCriteria}
                <pre style="white-space:pre-wrap;font-size:11.5px;background:var(--bg-subtle);padding:10px;border:1px solid var(--border);border-radius:var(--radius-sm);max-height:240px;overflow-y:auto">{proto.eligibility_criteria}</pre>
              {/if}
            </div>
          {/if}
        {:else if rigor}
          <div class="field-hint">
            No protocol metadata synced yet. Run Sync Trials to populate study design and eligibility.
          </div>
        {/if}
      {:else if activeTab === 'outcomes'}
        {#if !proto}
          <div class="ti-notice-banner">
            Deep protocol metadata has not been synced for <span class="mono">{trial.nct_id}</span> yet. Click
            <strong>Sync Trials</strong> to fetch arm groups and primary/secondary endpoints.
          </div>
        {:else}
        <div>
          <div class="ti-section-title">Primary Outcomes ({proto.primary_outcomes.length})</div>
          {#if proto.primary_outcomes.length > 0}
            <div class="ti-table-wrap">
              <table class="data-table">
                <thead>
                  <tr>
                    <th>Measure</th>
                    <th style="width:160px">Timeframe</th>
                  </tr>
                </thead>
                <tbody>
                  {#each proto.primary_outcomes as o}
                    <tr>
                      <td>
                        <div style="font-weight:500">{o.measure}</div>
                        {#if o.description}
                          <div class="field-hint" style="margin-top:2px">{o.description}</div>
                        {/if}
                      </td>
                      <td class="mono" style="font-size:12px">{o.time_frame ?? '—'}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {:else}
            <div class="field-hint">No primary outcomes recorded.</div>
          {/if}
        </div>

        <div>
          <div class="ti-section-title">Arm Groups ({proto.arm_groups.length})</div>
          {#if proto.arm_groups.length > 0}
            <div class="ti-table-wrap">
              <table class="data-table">
                <thead>
                  <tr>
                    <th>Arm</th>
                    <th>Type</th>
                    <th>Interventions / Description</th>
                  </tr>
                </thead>
                <tbody>
                  {#each proto.arm_groups as a}
                    <tr>
                      <td style="font-weight:500">{a.label}</td>
                      <td style="white-space:nowrap">{fmtEnum(a.arm_type)}</td>
                      <td>
                        {#if a.intervention_names.length > 0}
                          <div style="font-size:12px">{a.intervention_names.join(', ')}</div>
                        {/if}
                        {#if a.description}
                          <div class="field-hint">{a.description}</div>
                        {/if}
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {:else}
            <div class="field-hint">No arm groups recorded.</div>
          {/if}
        </div>

        {#if proto.secondary_outcomes.length > 0}
          <div>
            <div class="ti-section-title">Secondary Outcomes ({proto.secondary_outcomes.length})</div>
            <div class="ti-table-wrap">
              <table class="data-table">
                <thead>
                  <tr>
                    <th>Measure</th>
                    <th style="width:160px">Timeframe</th>
                  </tr>
                </thead>
                <tbody>
                  {#each proto.secondary_outcomes.slice(0, 12) as o}
                    <tr>
                      <td>{o.measure}</td>
                      <td class="mono" style="font-size:12px">{o.time_frame ?? '—'}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
            {#if proto.secondary_outcomes.length > 12}
              <div class="field-hint" style="margin-top:4px">
                Showing 12 of {proto.secondary_outcomes.length} secondary outcomes — see CT.gov for full list.
              </div>
            {/if}
          </div>
        {/if}
        {/if}
      {:else if activeTab === 'readouts'}
        <TrialReadoutsPanel
          {trial}
          onReadoutsChanged={(cnt) => {
            readoutCount = cnt;
            onTrialUpdated?.({ ...trial, readout_count: cnt });
            onReadoutsChanged?.();
          }}
          {onToast}
        />
        <StatForensicsPanel nctId={trial.nct_id} programId={trial.program_id} {onToast} />
        <SafetyMaturityPanel nctId={trial.nct_id} {onToast} />
      {:else if activeTab === 'cross_exam'}
        <TrialCrossExamTab {trial} {onToast} />
      {:else if activeTab === 'revisions'}
        {#if loadingRevs}
          <div class="field-hint">Loading protocol revision history…</div>
        {:else if revisions.length === 0}
          <div class="empty-state" style="padding:16px">
            No protocol amendments or status shifts recorded for {trial.nct_id} yet. Revisions are
            captured automatically whenever a sync detects status, date, enrollment, endpoint, arm,
            or results changes.
          </div>
        {:else}
          <div style="display:flex;flex-direction:column;gap:8px">
            {#each revisions as rev (rev.id)}
              <div class="ti-rev-card">
                <div style="display:flex;justify-content:space-between;align-items:center;gap:8px">
                  <strong style="font-size:12.5px">{rev.summary}</strong>
                  <span class="field-hint mono">{rev.detected_at.slice(0, 10)}</span>
                </div>
                {#each rev.amendments as a}
                  <div class="ti-amend-row">
                    <span class="ti-sev-pill {a.severity}">{a.severity}</span>
                    <span class="fr-amend-kind">{amendmentKindLabel(a.kind)}</span>
                    <span>{a.summary}</span>
                    {#if a.old_value && a.new_value && showAmendmentDiff(a.kind, a.field)}
                      <div class="field-hint" style="width:100%">
                        <strong>Was:</strong> {a.old_value}<br />
                        <strong>Now:</strong> {a.new_value}
                      </div>
                    {/if}
                  </div>
                {/each}
              </div>
            {/each}
          </div>
        {/if}
      {/if}
    </div>
  </div>
</div>
