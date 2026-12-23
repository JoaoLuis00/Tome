<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    CONVICTION_TIER_LABELS,
    DIVERGENCE_LABELS,
    JOB_FUNCTION_LABELS,
    PATENT_SIGNAL_LABELS,
    SIGNAL_CATEGORY_LABELS,
    asymmetricAlphaApi,
    type AcademicWorkRecord,
    type AtsProvider,
    type ConvictionTier,
    type JobFunctionCategory,
    type JobPostingRecord,
    type PatentFilingRecord,
    type PatentSignalKind,
    type SilentConvictionInput,
    type SilentConvictionReport,
    type TrialRegistryRecord,
    type TrialTrajectoryDelta,
  } from '../../lib/asymmetricAlphaApi';

  interface Props {
    programId: string;
    programName: string;
    sponsorName?: string;
    onToast?: (msg: string) => void;
  }

  let { programId, programName, sponsorName = '', onToast }: Props = $props();

  let loading = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let report = $state<SilentConvictionReport | null>(null);
  let updatedAt = $state<string | null>(null);
  let editorOpen = $state(false);

  // Editable draft state
  let draftSponsor = $state('');
  let draftAsOfDate = $state(new Date().toISOString().slice(0, 10));
  let draftReadoutDate = $state('');
  let draftTrials = $state<TrialRegistryRecord[]>([]);
  let draftDeltas = $state<TrialTrajectoryDelta[]>([]);
  let draftWorks = $state<AcademicWorkRecord[]>([]);
  let draftJobs = $state<JobPostingRecord[]>([]);
  let draftPatents = $state<PatentFilingRecord[]>([]);

  let loadSeq = 0;

  const JOB_CATEGORIES = Object.keys(JOB_FUNCTION_LABELS) as JobFunctionCategory[];
  const PATENT_KINDS = Object.keys(PATENT_SIGNAL_LABELS) as PatentSignalKind[];
  const ATS_OPTIONS: AtsProvider[] = ['greenhouse', 'lever', 'ashby', 'manual'];

  function tierTone(tier: ConvictionTier): string {
    switch (tier) {
      case 'breakout_buildout':
        return 'up';
      case 'quiet_accumulation':
        return 'accent';
      case 'retrenchment_warning':
        return 'down';
      default:
        return '';
    }
  }

  function fmtNum(val: string | number | null | undefined, digits = 1): string {
    if (val === null || val === undefined || val === '') return '—';
    const n = Number(val);
    return Number.isFinite(n) ? n.toFixed(digits) : String(val);
  }

  function safeUrl(raw: string | null | undefined): string | null {
    if (!raw) return null;
    try {
      const u = new URL(raw.trim());
      return u.protocol === 'http:' || u.protocol === 'https:' ? u.toString() : null;
    } catch {
      return null;
    }
  }

  function hydrateDraft(input: SilentConvictionInput | null) {
    if (input) {
      draftSponsor = input.sponsor_name;
      draftAsOfDate = input.as_of_date;
      draftReadoutDate = input.pivotal_readout_date ?? '';
      draftTrials = input.trials.map((t) => ({ ...t, lead_institutions: [...t.lead_institutions] }));
      draftDeltas = input.trial_deltas.map((d) => ({ ...d }));
      draftWorks = input.academic_works.map((w) => ({ ...w, institutions: [...w.institutions] }));
      draftJobs = input.job_postings.map((j) => ({ ...j }));
      draftPatents = input.patents.map((p) => ({ ...p }));
    } else {
      draftSponsor = sponsorName || '';
      draftAsOfDate = new Date().toISOString().slice(0, 10);
      draftReadoutDate = '';
      draftTrials = [];
      draftDeltas = [];
      draftWorks = [];
      draftJobs = [];
      draftPatents = [];
    }
  }

  async function loadData(pid: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await asymmetricAlphaApi.getProgramSilentConviction(pid);
      if (seq !== loadSeq) return;
      report = res.report;
      updatedAt = res.updated_at;
      hydrateDraft(res.input);
    } catch (e) {
      if (seq !== loadSeq) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load silent conviction report';
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  $effect(() => {
    void loadData(programId);
  });

  function addTrial() {
    draftTrials = [
      ...draftTrials,
      {
        nct_id: '',
        title: '',
        sponsor: draftSponsor || sponsorName || 'Sponsor',
        phase: 'Phase 2',
        status: 'Recruiting',
        study_type: 'Interventional',
        start_date: draftAsOfDate,
        first_posted_date: draftAsOfDate,
        primary_completion_date: null,
        enrollment: 100,
        is_investigator_initiated: false,
        lead_institutions: [],
        linked_parent_nct_id: null,
      },
    ];
  }

  function addDelta() {
    draftDeltas = [
      ...draftDeltas,
      {
        nct_id: '',
        title: '',
        previous_phase: 'Phase 2',
        current_phase: 'Phase 2/3',
        previous_primary_completion: null,
        current_primary_completion: null,
        previous_enrollment: 120,
        current_enrollment: 180,
        amended_date: draftAsOfDate,
      },
    ];
  }

  function addWork() {
    draftWorks = [
      ...draftWorks,
      {
        work_id: `W-${draftWorks.length + 1}`,
        title: '',
        publication_date: draftAsOfDate,
        publication_year: Number(draftAsOfDate.slice(0, 4)) || 2026,
        cited_by_count: 0,
        institutions: [],
        source_url: null,
        is_clinical_or_translational: true,
      },
    ];
  }

  function addJob() {
    draftJobs = [
      ...draftJobs,
      {
        external_id: `JOB-${draftJobs.length + 1}`,
        title: '',
        department: null,
        location: null,
        posted_date: draftAsOfDate,
        url: null,
        ats: 'greenhouse',
        category: 'commercial_launch',
      },
    ];
  }

  function addPatent() {
    draftPatents = [
      ...draftPatents,
      {
        patent_number: '',
        title: '',
        abstract_text: null,
        assignee: draftSponsor || null,
        filing_date: draftAsOfDate,
        grant_date: null,
        kind: 'polymorph_crystalline',
        url: null,
      },
    ];
  }

  async function saveConviction(e: SubmitEvent) {
    e.preventDefault();
    if (saving) return;
    saving = true;
    error = null;
    try {
      const optDate = (v: string | null | undefined): string | null => v?.trim() || null;
      const payload: SilentConvictionInput = {
        program_name: programName,
        sponsor_name: draftSponsor.trim() || sponsorName || 'Sponsor',
        as_of_date: draftAsOfDate.trim() || new Date().toISOString().slice(0, 10),
        pivotal_readout_date: optDate(draftReadoutDate),
        trials: draftTrials
          .filter((t) => t.nct_id.trim() || t.title.trim())
          .map((t) => ({
            ...t,
            first_posted_date: optDate(t.first_posted_date),
            linked_parent_nct_id: t.linked_parent_nct_id?.trim() || null,
          })),
        trial_deltas: draftDeltas
          .filter((d) => d.nct_id.trim())
          .map((d) => ({
            ...d,
            previous_primary_completion: optDate(d.previous_primary_completion),
            current_primary_completion: optDate(d.current_primary_completion),
          })),
        academic_works: draftWorks
          .filter((w) => w.title.trim())
          .map((w) => ({
            ...w,
            publication_date: optDate(w.publication_date),
          })),
        job_postings: draftJobs
          .filter((j) => j.title.trim())
          .map((j) => ({
            ...j,
            posted_date: optDate(j.posted_date),
          })),
        patents: draftPatents
          .filter((p) => p.patent_number.trim() || p.title.trim())
          .map((p) => ({
            ...p,
            filing_date: optDate(p.filing_date),
            grant_date: optDate(p.grant_date),
          })),
      };
      const res = await asymmetricAlphaApi.putProgramSilentConviction(programId, payload);
      report = res.report;
      updatedAt = res.updated_at;
      hydrateDraft(res.input);
      editorOpen = false;
      onToast?.('Silent conviction exhaust saved');
    } catch (err) {
      error = err instanceof ApiClientError ? err.message : 'Failed to save silent conviction';
    } finally {
      saving = false;
    }
  }
</script>

<div class="p9c-panel">
  <div class="p9c-header">
    <div class="p9c-title-group">
      <h4 class="p9c-title">Silent Conviction &amp; Buildout Engine</h4>
      {#if updatedAt}
        <span class="p9c-subtitle p9c-mono">Updated {updatedAt.slice(0, 10)}</span>
      {/if}
    </div>
    <div class="p9c-actions">
      <button
        type="button"
        class="btn sm"
        onclick={() => (editorOpen = !editorOpen)}
      >
        {editorOpen ? 'Close Editor' : report ? 'Edit Exhaust' : 'Add Exhaust Signals'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="p9c-error">{error}</div>
  {/if}

  {#if loading && !report}
    <div class="p9c-empty">Loading silent conviction signals…</div>
  {:else if report}
    <div class="p9c-hero-strip">
      <div class="p9c-score-block">
        <span class="p9c-score-num {tierTone(report.tier)}">{fmtNum(report.conviction_score, 1)}</span>
        <span class="p9c-score-denom">/ 100</span>
        <span class="p9c-pill {tierTone(report.tier)}">
          {CONVICTION_TIER_LABELS[report.tier]}
        </span>
      </div>
      <div class="p9c-kpi-row">
        <div class="p9c-kpi">
          <span class="p9c-kpi-label">Bullish Pillars</span>
          <span class="p9c-kpi-val up">{report.bullish_signal_count}</span>
        </div>
        <div class="p9c-kpi">
          <span class="p9c-kpi-label">Bearish Pillars</span>
          <span class="p9c-kpi-val {report.bearish_signal_count > 0 ? 'down' : ''}">
            {report.bearish_signal_count}
          </span>
        </div>
        <div class="p9c-kpi">
          <span class="p9c-kpi-label">As Of</span>
          <span class="p9c-kpi-val">{report.as_of_date}</span>
        </div>
      </div>
    </div>

    {#if report.summary}
      <p class="p9c-signal-summary">{report.summary}</p>
    {/if}

    <!-- 5-Pillar Summary Grid -->
    <div class="p9c-pillar-grid">
      <div class="p9c-pillar-tile">
        <span class="p9c-pillar-name">OLE / EAP Spawns</span>
        <div class="p9c-pillar-score">
          <span class="p9c-pillar-num">{fmtNum(report.ole_eap_detection.sub_score, 0)}</span>
          <span class="p9c-pillar-meta p9c-mono">
            {report.ole_eap_detection.pre_readout_spawn_count} pre-readout
          </span>
        </div>
      </div>
      <div class="p9c-pillar-tile">
        <span class="p9c-pillar-name">Pull-In + Upsize</span>
        <div class="p9c-pillar-score">
          <span class="p9c-pillar-num">{fmtNum(report.divergence_assessment.sub_score, 0)}</span>
          <span class="p9c-pillar-meta">
            {DIVERGENCE_LABELS[report.divergence_assessment.overall_classification]}
          </span>
        </div>
      </div>
      <div class="p9c-pillar-tile">
        <span class="p9c-pillar-name">Academic IIT / Tier-1</span>
        <div class="p9c-pillar-score">
          <span class="p9c-pillar-num">{fmtNum(report.academic_velocity.sub_score, 0)}</span>
          <span class="p9c-pillar-meta p9c-mono">
            {report.academic_velocity.iit_trial_count} IIT · {report.academic_velocity.distinct_tier1_centers} Tier-1
          </span>
        </div>
      </div>
      <div class="p9c-pillar-tile">
        <span class="p9c-pillar-name">Commercial / CMC Hiring</span>
        <div class="p9c-pillar-score">
          <span class="p9c-pillar-num">{fmtNum(report.hiring_buildout.sub_score, 0)}</span>
          <span class="p9c-pillar-meta p9c-mono">
            {fmtNum(report.hiring_buildout.commercial_cmc_share_pct, 0)}% ({report.hiring_buildout.total_open_roles} roles)
          </span>
        </div>
      </div>
      <div class="p9c-pillar-tile">
        <span class="p9c-pillar-name">Polymorph Patents</span>
        <div class="p9c-pillar-score">
          <span class="p9c-pillar-num">{fmtNum(report.patent_lockin.sub_score, 0)}</span>
          <span class="p9c-pillar-meta p9c-mono">
            {report.patent_lockin.recent_24m_cmc_lockin_count} CMC / 24m
          </span>
        </div>
      </div>
    </div>

    <!-- Signal Cards with Provenance -->
    {#if report.signal_cards.length > 0}
      <div class="p9c-signal-list">
        {#each report.signal_cards as card (card.category)}
          <div class="p9c-signal-card {card.direction}">
            <div class="p9c-signal-head">
              <span class="p9c-signal-title">
                {card.title || SIGNAL_CATEGORY_LABELS[card.category]}
              </span>
              <div class="p9c-actions">
                <span class="p9c-pill mono {card.direction === 'bullish' ? 'up' : card.direction === 'bearish' ? 'down' : ''}">
                  Sub {fmtNum(card.sub_score, 0)} ({Number(card.score_delta) >= 0 ? '+' : ''}{fmtNum(card.score_delta, 1)})
                </span>
                <span class="p9c-pill mono">{card.evidence_count} ev</span>
              </div>
            </div>
            <p class="p9c-signal-summary">{card.summary}</p>
            {#if card.provenance.length > 0}
              <div class="p9c-prov-list">
                {#each card.provenance as prov, idx (idx)}
                  <div class="p9c-prov-row">
                    <span class="p9c-prov-source">{prov.source}</span>
                    {#if prov.reference_id}
                      {#if safeUrl(prov.url)}
                        <a href={safeUrl(prov.url)} target="_blank" rel="noopener noreferrer" class="p9c-mono">
                          {prov.reference_id}
                        </a>
                      {:else}
                        <span class="p9c-mono">{prov.reference_id}</span>
                      {/if}
                    {/if}
                    {#if prov.observed_date}
                      <span class="p9c-mono">{prov.observed_date}</span>
                    {/if}
                    <span>{prov.detail}</span>
                  </div>
                {/each}
              </div>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  {:else if !editorOpen}
    <div class="p9c-empty">
      No silent conviction exhaust recorded for <strong>{programName}</strong> yet.
      Click <strong>Add Exhaust Signals</strong> to track OLE/EAP spawns, protocol pull-in/upsize deltas,
      Tier-1 IIT velocity, commercial/CMC hiring, and polymorph patent lock-in.
    </div>
  {/if}

  {#if editorOpen}
    <form class="p9c-editor" onsubmit={saveConviction}>
      <div class="p9c-form-grid">
        <label class="p9c-field">
          <span>Sponsor Name</span>
          <input class="input" type="text" bind:value={draftSponsor} placeholder="e.g. Summit Therapeutics" />
        </label>
        <label class="p9c-field">
          <span>As-Of Date</span>
          <input class="input p9c-mono" type="date" bind:value={draftAsOfDate} required />
        </label>
        <label class="p9c-field">
          <span>Pivotal Readout Date (optional)</span>
          <input class="input p9c-mono" type="date" bind:value={draftReadoutDate} />
        </label>
      </div>

      <!-- Trials (OLE/EAP & IIT) -->
      <div class="p9c-sublist">
        <div class="p9c-section-label">
          <span>Registry Trials — OLE/EAP Spawns &amp; IITs ({draftTrials.length})</span>
          <button type="button" class="btn sm" onclick={addTrial}>+ Trial</button>
        </div>
        {#each draftTrials as trial, i (i)}
          <div class="p9c-sublist-row">
            <input class="input p9c-mono" type="text" bind:value={trial.nct_id} placeholder="NCT ID" />
            <input class="input" type="text" bind:value={trial.title} placeholder="Trial title (e.g. Open-Label Extension)" />
            <input class="input p9c-mono" type="text" bind:value={trial.linked_parent_nct_id} placeholder="Parent NCT (opt)" />
            <input class="input p9c-mono" type="date" bind:value={trial.first_posted_date} title="First posted date" />
            <label class="p9c-check-row">
              <input type="checkbox" bind:checked={trial.is_investigator_initiated} />
              <span>IIT</span>
            </label>
            <button
              type="button"
              class="btn sm"
              onclick={() => (draftTrials = draftTrials.filter((_, idx) => idx !== i))}
            >
              Remove
            </button>
          </div>
        {/each}
      </div>

      <!-- Trial Deltas (Pull-In + Upsize) -->
      <div class="p9c-sublist">
        <div class="p9c-section-label">
          <span>Protocol Amendments — Pull-In / Upsize ({draftDeltas.length})</span>
          <button type="button" class="btn sm" onclick={addDelta}>+ Delta</button>
        </div>
        {#each draftDeltas as d, i (i)}
          <div class="p9c-sublist-row">
            <input class="input p9c-mono" type="text" bind:value={d.nct_id} placeholder="NCT ID" />
            <input class="input p9c-mono" type="date" bind:value={d.previous_primary_completion} title="Prev PCD" />
            <input class="input p9c-mono" type="date" bind:value={d.current_primary_completion} title="Curr PCD" />
            <input class="input p9c-mono" type="number" bind:value={d.previous_enrollment} placeholder="Prev N" />
            <input class="input p9c-mono" type="number" bind:value={d.current_enrollment} placeholder="Curr N" />
            <button
              type="button"
              class="btn sm"
              onclick={() => (draftDeltas = draftDeltas.filter((_, idx) => idx !== i))}
            >
              Remove
            </button>
          </div>
        {/each}
      </div>

      <!-- Academic Works -->
      <div class="p9c-sublist">
        <div class="p9c-section-label">
          <span>Academic Works / Tier-1 Publications ({draftWorks.length})</span>
          <button type="button" class="btn sm" onclick={addWork}>+ Work</button>
        </div>
        {#each draftWorks as w, i (i)}
          <div class="p9c-sublist-row">
            <input class="input" type="text" bind:value={w.title} placeholder="Paper title" />
            <input
              class="input"
              type="text"
              value={w.institutions.join(', ')}
              onchange={(e) => {
                w.institutions = (e.currentTarget as HTMLInputElement).value
                  .split(',')
                  .map((s) => s.trim())
                  .filter(Boolean);
              }}
              placeholder="Institutions (comma-sep, e.g. MSKCC, MD Anderson)"
            />
            <input class="input p9c-mono" type="date" bind:value={w.publication_date} />
            <button
              type="button"
              class="btn sm"
              onclick={() => (draftWorks = draftWorks.filter((_, idx) => idx !== i))}
            >
              Remove
            </button>
          </div>
        {/each}
      </div>

      <!-- Commercial / CMC Hiring -->
      <div class="p9c-sublist">
        <div class="p9c-section-label">
          <span>Commercial / CMC Job Requisitions ({draftJobs.length})</span>
          <button type="button" class="btn sm" onclick={addJob}>+ Role</button>
        </div>
        {#each draftJobs as job, i (i)}
          <div class="p9c-sublist-row">
            <input class="input" type="text" bind:value={job.title} placeholder="Role title (e.g. VP Commercial Launch)" />
            <select class="input" bind:value={job.category}>
              {#each JOB_CATEGORIES as cat}
                <option value={cat}>{JOB_FUNCTION_LABELS[cat]}</option>
              {/each}
            </select>
            <select class="input" bind:value={job.ats}>
              {#each ATS_OPTIONS as ats}
                <option value={ats}>{ats}</option>
              {/each}
            </select>
            <input class="input p9c-mono" type="date" bind:value={job.posted_date} />
            <button
              type="button"
              class="btn sm"
              onclick={() => (draftJobs = draftJobs.filter((_, idx) => idx !== i))}
            >
              Remove
            </button>
          </div>
        {/each}
      </div>

      <!-- Polymorph / Formulation Patents -->
      <div class="p9c-sublist">
        <div class="p9c-section-label">
          <span>Polymorph / Formulation Patents ({draftPatents.length})</span>
          <button type="button" class="btn sm" onclick={addPatent}>+ Patent</button>
        </div>
        {#each draftPatents as pat, i (i)}
          <div class="p9c-sublist-row">
            <input class="input p9c-mono" type="text" bind:value={pat.patent_number} placeholder="US11987654B2" />
            <input class="input" type="text" bind:value={pat.title} placeholder="Crystalline Form A Polymorph..." />
            <select class="input" bind:value={pat.kind}>
              {#each PATENT_KINDS as kind}
                <option value={kind}>{PATENT_SIGNAL_LABELS[kind]}</option>
              {/each}
            </select>
            <input class="input p9c-mono" type="date" bind:value={pat.filing_date} />
            <button
              type="button"
              class="btn sm"
              onclick={() => (draftPatents = draftPatents.filter((_, idx) => idx !== i))}
            >
              Remove
            </button>
          </div>
        {/each}
      </div>

      <div class="p9c-actions" style="justify-content: flex-end;">
        <button type="button" class="btn sm" onclick={() => (editorOpen = false)}>Cancel</button>
        <button type="submit" class="btn sm btn-primary" disabled={saving}>
          {saving ? 'Saving…' : 'Save & Score Conviction'}
        </button>
      </div>
    </form>
  {/if}
</div>
