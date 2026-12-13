<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    phase9aApi,
    type AssessmentMethod,
    type CompetitiveMatrixReport,
    type CompetitiveMatrixSet,
    type CompetitiveProgramEntry,
    type ConfounderTilt,
    type GeographyMix,
    type StudyDesignType,
    type TherapeuticAreaWeighting,
  } from '../../lib/phase9aApi';

  interface Props {
    defaultTargetOrIndication?: string;
    onToast?: (msg: string) => void;
  }

  let { defaultTargetOrIndication = '', onToast }: Props = $props();

  let loadingSets = $state(false);
  let comparing = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);

  let sets = $state<CompetitiveMatrixSet[]>([]);
  let selectedSetId = $state<string>('');

  // Editable matrix state
  let matrixName = $state('');
  let targetOrIndication = $state('');
  let therapeuticArea = $state<TherapeuticAreaWeighting>('oncology');
  let entries = $state<CompetitiveProgramEntry[]>([]);
  let report = $state<CompetitiveMatrixReport | null>(null);
  let expandedBaselineIdx = $state<number | null>(null);

  function emptyEntry(isCandidate = false): CompetitiveProgramEntry {
    return {
      program_name: isCandidate ? 'Candidate Drug' : 'SoC Comparator',
      sponsor: '',
      trial_name: '',
      phase: isCandidate ? 'Phase 2' : 'Phase 3',
      is_candidate: isCandidate,
      endpoint_name: 'ORR',
      efficacy_value: isCandidate ? '52.0' : '40.0',
      efficacy_unit: '%',
      higher_is_better: true,
      sample_size_n: isCandidate ? 80 : 320,
      grade3_plus_ae_pct: null,
      ae_discontinuation_pct: null,
      dosing_schedule: 'PO QD',
      dosing_convenience_score: null,
      estimated_launch_year: null,
      baseline: {
        median_prior_lines: null,
        ecog_0_pct: null,
        liver_mets_pct: null,
        brain_mets_pct: null,
        biologic_naive_pct: null,
        baseline_severity_score: null,
        assessment_method: isCandidate ? 'inv' : 'bicr',
        study_design: isCandidate ? 'single_arm' : 'randomized_double_blind',
        geography_mix: 'global',
        biomarker_cutoff: null,
      },
    };
  }

  function startNewMatrix() {
    selectedSetId = '';
    matrixName = defaultTargetOrIndication
      ? `${defaultTargetOrIndication} Head-to-Head`
      : 'New Competitive Matrix';
    targetOrIndication = defaultTargetOrIndication;
    therapeuticArea = 'oncology';
    entries = [emptyEntry(true), emptyEntry(false)];
    report = null;
    expandedBaselineIdx = 0;
  }

  let initialized = $state(false);
  $effect(() => {
    if (!initialized) {
      initialized = true;
      void loadSets();
    }
  });

  async function loadSets() {
    loadingSets = true;
    error = null;
    try {
      const list = await phase9aApi.listCompetitiveMatrices();
      sets = list;
      if (list.length > 0 && !selectedSetId) {
        selectSet(list[0]);
      } else if (list.length === 0 && entries.length === 0) {
        startNewMatrix();
      }
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      loadingSets = false;
    }
  }

  function selectSet(s: CompetitiveMatrixSet) {
    selectedSetId = s.id;
    matrixName = s.name;
    targetOrIndication = s.target_or_indication;
    therapeuticArea = s.therapeutic_area;
    entries = structuredClone(s.entries);
    report = null;
    expandedBaselineIdx = null;
    if (s.entries.length >= 2) {
      void runSavedCompare(s.id);
    }
  }

  async function runSavedCompare(id: string) {
    comparing = true;
    error = null;
    try {
      report = await phase9aApi.compareSavedCompetitiveMatrix(id);
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      comparing = false;
    }
  }

  function sanitizeEntries(): CompetitiveProgramEntry[] {
    return entries.map((e) => {
      const rawN = Number(e.sample_size_n);
      const sample_size_n = Number.isFinite(rawN) ? Math.max(0, Math.trunc(rawN)) : 0;
      const efficacy_value = String(e.efficacy_value ?? '').trim() || '0';
      return {
        ...e,
        sample_size_n,
        efficacy_value,
      };
    });
  }

  async function runInlineCompare() {
    if (entries.length < 2) {
      error = 'Enter at least 2 competing programs (1 candidate + 1 comparator) to compare.';
      return;
    }
    comparing = true;
    error = null;
    try {
      report = await phase9aApi.compareCompetitiveMatrixInline({
        therapeutic_area: therapeuticArea,
        entries: sanitizeEntries(),
      });
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      comparing = false;
    }
  }

  async function saveMatrix() {
    if (!matrixName.trim()) {
      error = 'Matrix name is required.';
      return;
    }
    saving = true;
    error = null;
    try {
      const saved = await phase9aApi.upsertCompetitiveMatrix({
        id: selectedSetId || undefined,
        name: matrixName.trim(),
        target_or_indication: targetOrIndication.trim(),
        therapeutic_area: therapeuticArea,
        entries: sanitizeEntries(),
      });
      selectedSetId = saved.id;
      const idx = sets.findIndex((x) => x.id === saved.id);
      if (idx >= 0) {
        sets = sets.map((x) => (x.id === saved.id ? saved : x));
      } else {
        sets = [saved, ...sets];
      }
      onToast?.(`Saved matrix "${saved.name}"`);
      if (entries.length >= 2) {
        await runInlineCompare();
      }
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    } finally {
      saving = false;
    }
  }

  async function deleteCurrentMatrix() {
    if (!selectedSetId) return;
    const target = sets.find((s) => s.id === selectedSetId);
    error = null;
    try {
      await phase9aApi.deleteCompetitiveMatrix(selectedSetId);
      sets = sets.filter((s) => s.id !== selectedSetId);
      onToast?.(`Deleted matrix "${target?.name ?? selectedSetId}"`);
      if (sets.length > 0) {
        selectSet(sets[0]);
      } else {
        startNewMatrix();
      }
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : String(e);
    }
  }

  function setCandidateIndex(idx: number) {
    entries = entries.map((e, i) => ({ ...e, is_candidate: i === idx }));
  }

  function addCompetitor() {
    entries = [...entries, emptyEntry(false)];
    expandedBaselineIdx = entries.length - 1;
  }

  function removeEntry(idx: number) {
    if (entries.length <= 2) return;
    entries = entries.filter((_, i) => i !== idx);
    if (!entries.some((e) => e.is_candidate) && entries.length > 0) {
      entries[0].is_candidate = true;
    }
    if (expandedBaselineIdx === idx) expandedBaselineIdx = null;
  }

  function optStr(v: string): string | null {
    const t = v.trim();
    return t ? t : null;
  }

  function optInt(v: string): number | null {
    const t = v.trim();
    if (!t) return null;
    const n = Number.parseInt(t, 10);
    return Number.isFinite(n) ? n : null;
  }

  function fmtSigned(val: string, unit = ''): string {
    const n = Number(val);
    if (!Number.isFinite(n)) return `${val}${unit}`;
    return `${n > 0 ? '+' : ''}${n.toFixed(1)}${unit}`;
  }

  function tiltPillClass(tilt: ConfounderTilt): string {
    if (tilt === 'favors_candidate') return 'warn';
    if (tilt === 'favors_comparator') return 'up';
    return '';
  }

  function tiltLabel(tilt: ConfounderTilt): string {
    if (tilt === 'favors_candidate') return 'Favors Candidate';
    if (tilt === 'favors_comparator') return 'Favors Comparator';
    return 'Neutral';
  }

  const DESIGN_LABELS: Record<StudyDesignType, string> = {
    single_arm: 'Single-Arm',
    randomized_open_label: 'RCT Open',
    randomized_double_blind: 'RCT Blinded',
    unknown: 'Unknown',
  };

  const ASSESS_LABELS: Record<AssessmentMethod, string> = {
    inv: 'INV',
    bicr: 'BICR',
    mixed: 'Mixed',
    unknown: 'Unknown',
  };

  const GEO_LABELS: Record<GeographyMix, string> = {
    global: 'Global',
    us_eu_majority: 'US/EU Majority',
    asia_majority: 'Asia Majority',
    single_region: 'Single-Region',
    unknown: 'Unknown',
  };
</script>

<div style="display:flex;flex-direction:column;gap:14px">
  {#if error}
    <div class="p9a-banner critical">{error}</div>
  {/if}

  <!-- Saved Set Toolbar -->
  <div class="p9a-card">
    <div class="p9a-toolbar">
      <div class="p9a-toolbar-group" style="flex:1">
        <div class="p9a-field" style="min-width:210px">
          <label for="cm-saved">Saved Matrix Set</label>
          <select
            id="cm-saved"
            class="input"
            value={selectedSetId}
            disabled={loadingSets}
            onchange={(e) => {
              const id = (e.currentTarget as HTMLSelectElement).value;
              const found = sets.find((s) => s.id === id);
              if (found) selectSet(found);
              else startNewMatrix();
            }}
          >
            <option value="">— Unsaved Draft —</option>
            {#each sets as s (s.id)}
              <option value={s.id}>{s.name} ({s.entries.length} progs)</option>
            {/each}
          </select>
        </div>
        <div class="p9a-field" style="min-width:190px">
          <label for="cm-name">Matrix Name</label>
          <input id="cm-name" class="input" bind:value={matrixName} placeholder="e.g. 2L NSCLC EGFR" />
        </div>
        <div class="p9a-field" style="min-width:160px">
          <label for="cm-target">Target / Indication</label>
          <input
            id="cm-target"
            class="input"
            bind:value={targetOrIndication}
            placeholder="e.g. KRAS G12C"
          />
        </div>
        <div class="p9a-field" style="min-width:130px">
          <label for="cm-ta">Confounder Weighting</label>
          <select id="cm-ta" class="input" bind:value={therapeuticArea}>
            <option value="oncology">Oncology</option>
            <option value="immunology">Immunology (I&amp;I)</option>
            <option value="cns_general">CNS / General</option>
          </select>
        </div>
      </div>

      <div class="p9a-toolbar-group">
        <button type="button" class="btn sm" onclick={startNewMatrix}>New</button>
        <button type="button" class="btn sm" disabled={saving} onclick={() => void saveMatrix()}>
          {saving ? 'Saving…' : 'Save Set'}
        </button>
        {#if selectedSetId}
          <button type="button" class="btn sm" onclick={() => void deleteCurrentMatrix()}>
            Delete
          </button>
        {/if}
        <button
          type="button"
          class="btn primary sm"
          disabled={comparing}
          onclick={() => void runInlineCompare()}
        >
          {comparing ? 'De-Biasing…' : 'Run De-Biased Compare'}
        </button>
      </div>
    </div>

    <!-- Competing Program Entries Editor -->
    <div class="p9a-divider"></div>
    <div class="p9a-card-head">
      <span class="p9a-card-title">Competing Programs &amp; Table 1 Baselines ({entries.length})</span>
      <button type="button" class="btn sm" onclick={addCompetitor}>+ Add Competitor</button>
    </div>

    <div style="display:flex;flex-direction:column;gap:8px">
      {#each entries as entry, idx (idx)}
        <div
          style="background:var(--bg-elev);border:1px solid {entry.is_candidate
            ? 'var(--accent-border)'
            : 'var(--border-subtle)'};border-radius:var(--radius-sm);padding:10px;display:flex;flex-direction:column;gap:8px"
        >
          <div class="p9a-card-head">
            <div style="display:flex;align-items:center;gap:8px">
              <label style="display:inline-flex;align-items:center;gap:5px;font-size:11.5px;cursor:pointer">
                <input
                  type="radio"
                  name="cm-candidate"
                  checked={entry.is_candidate}
                  onchange={() => setCandidateIndex(idx)}
                />
                <span class="p9a-pill {entry.is_candidate ? 'accent' : ''}">
                  {entry.is_candidate ? 'Focus Candidate' : 'Comparator'}
                </span>
              </label>
              <strong style="font-size:12.5px">{entry.program_name || `Program ${idx + 1}`}</strong>
            </div>
            <div style="display:flex;gap:6px">
              <button
                type="button"
                class="btn sm"
                onclick={() => (expandedBaselineIdx = expandedBaselineIdx === idx ? null : idx)}
              >
                {expandedBaselineIdx === idx ? 'Hide Table 1' : 'Table 1 Baseline'}
              </button>
              {#if entries.length > 2}
                <button type="button" class="btn sm" onclick={() => removeEntry(idx)}>Remove</button>
              {/if}
            </div>
          </div>

          <div class="p9a-form-grid">
            <div class="p9a-field">
              <span>Program</span>
              <input class="input" bind:value={entry.program_name} />
            </div>
            <div class="p9a-field">
              <span>Sponsor</span>
              <input class="input" bind:value={entry.sponsor} placeholder="e.g. Amgen" />
            </div>
            <div class="p9a-field">
              <span>Trial</span>
              <input class="input" bind:value={entry.trial_name} placeholder="e.g. CodeBreaK 200" />
            </div>
            <div class="p9a-field">
              <span>Phase</span>
              <input class="input" bind:value={entry.phase} placeholder="Phase 2" />
            </div>
            <div class="p9a-field">
              <span>Endpoint</span>
              <input class="input" bind:value={entry.endpoint_name} placeholder="ORR / PASI-90" />
            </div>
            <div class="p9a-field">
              <span>Efficacy Value</span>
              <input class="input" bind:value={entry.efficacy_value} placeholder="48.0" />
            </div>
            <div class="p9a-field">
              <span>Unit</span>
              <input class="input" bind:value={entry.efficacy_unit} placeholder="%" />
            </div>
            <div class="p9a-field">
              <span>Sample N</span>
              <input class="input" type="number" bind:value={entry.sample_size_n} />
            </div>
            <div class="p9a-field">
              <span>Gr3+ AE (%)</span>
              <input
                class="input"
                value={entry.grade3_plus_ae_pct ?? ''}
                oninput={(e) => (entry.grade3_plus_ae_pct = optStr(e.currentTarget.value))}
                placeholder="e.g. 32"
              />
            </div>
            <div class="p9a-field">
              <span>AE Discont (%)</span>
              <input
                class="input"
                value={entry.ae_discontinuation_pct ?? ''}
                oninput={(e) => (entry.ae_discontinuation_pct = optStr(e.currentTarget.value))}
                placeholder="e.g. 8"
              />
            </div>
            <div class="p9a-field">
              <span>Dosing Schedule</span>
              <input class="input" bind:value={entry.dosing_schedule} placeholder="PO QD / IV Q3W" />
            </div>
            <div class="p9a-field">
              <span>Est. Launch Year</span>
              <input
                class="input"
                type="number"
                value={entry.estimated_launch_year ?? ''}
                oninput={(e) => (entry.estimated_launch_year = optInt(e.currentTarget.value))}
                placeholder="2028"
              />
            </div>
          </div>

          {#if expandedBaselineIdx === idx}
            <div class="p9a-divider"></div>
            <div class="p9a-muted" style="font-weight:600">Table 1 Baseline Confounder Vector</div>
            <div class="p9a-form-grid">
              <div class="p9a-field">
                <span>Median Prior Lines</span>
                <input
                  class="input"
                  value={entry.baseline.median_prior_lines ?? ''}
                  oninput={(e) =>
                    (entry.baseline.median_prior_lines = optStr(e.currentTarget.value))}
                  placeholder="e.g. 1.0"
                />
              </div>
              <div class="p9a-field">
                <span>ECOG 0 (%)</span>
                <input
                  class="input"
                  value={entry.baseline.ecog_0_pct ?? ''}
                  oninput={(e) => (entry.baseline.ecog_0_pct = optStr(e.currentTarget.value))}
                  placeholder="e.g. 55"
                />
              </div>
              <div class="p9a-field">
                <span>Biologic-Naive (%)</span>
                <input
                  class="input"
                  value={entry.baseline.biologic_naive_pct ?? ''}
                  oninput={(e) =>
                    (entry.baseline.biologic_naive_pct = optStr(e.currentTarget.value))}
                  placeholder="e.g. 70"
                />
              </div>
              <div class="p9a-field">
                <span>Liver Mets (%)</span>
                <input
                  class="input"
                  value={entry.baseline.liver_mets_pct ?? ''}
                  oninput={(e) => (entry.baseline.liver_mets_pct = optStr(e.currentTarget.value))}
                  placeholder="e.g. 22"
                />
              </div>
              <div class="p9a-field">
                <span>Brain Mets (%)</span>
                <input
                  class="input"
                  value={entry.baseline.brain_mets_pct ?? ''}
                  oninput={(e) => (entry.baseline.brain_mets_pct = optStr(e.currentTarget.value))}
                  placeholder="e.g. 10"
                />
              </div>
              <div class="p9a-field">
                <span>Assessment Method</span>
                <select class="input" bind:value={entry.baseline.assessment_method}>
                  <option value="inv">INV (Investigator)</option>
                  <option value="bicr">BICR (Blinded Central)</option>
                  <option value="mixed">Mixed</option>
                  <option value="unknown">Unknown</option>
                </select>
              </div>
              <div class="p9a-field">
                <span>Study Design</span>
                <select class="input" bind:value={entry.baseline.study_design}>
                  <option value="single_arm">Single-Arm</option>
                  <option value="randomized_open_label">RCT (Open-Label)</option>
                  <option value="randomized_double_blind">RCT (Double-Blind)</option>
                  <option value="unknown">Unknown</option>
                </select>
              </div>
              <div class="p9a-field">
                <span>Geography Mix</span>
                <select class="input" bind:value={entry.baseline.geography_mix}>
                  {#each Object.entries(GEO_LABELS) as [k, lbl] (k)}
                    <option value={k}>{lbl}</option>
                  {/each}
                </select>
              </div>
              <div class="p9a-field">
                <span>Biomarker Cutoff</span>
                <input
                  class="input"
                  value={entry.baseline.biomarker_cutoff ?? ''}
                  oninput={(e) => (entry.baseline.biomarker_cutoff = optStr(e.currentTarget.value))}
                  placeholder="e.g. All-comers"
                />
              </div>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  </div>

  <!-- Ranked Comparison Table & Pairwise Confounder Ledgers -->
  {#if report}
    <div class="p9a-card">
      <div class="p9a-card-head">
        <span class="p9a-card-title">Ranked Head-to-Head Matrix</span>
        <span class="p9a-pill accent">Candidate: {report.candidate_name}</span>
      </div>
      {#if report.summary}
        <div class="p9a-muted">{report.summary}</div>
      {/if}
      <div class="p9a-table-wrap">
        <table class="p9a-table">
          <thead>
            <tr>
              <th>Program / Trial</th>
              <th>Phase</th>
              <th>Endpoint</th>
              <th class="num">Efficacy</th>
              <th class="num">N</th>
              <th class="num">Gr3+ AE</th>
              <th class="num">AE Disc</th>
              <th>Dosing</th>
              <th>Design / Assess</th>
              <th class="num">Launch</th>
            </tr>
          </thead>
          <tbody>
            {#each report.matrix_rows as row, idx (`${row.program_name}|${row.trial_name}|${idx}`)}
              <tr class:candidate-row={row.is_candidate}>
                <td>
                  <strong>{row.program_name}</strong>
                  {#if row.is_candidate}
                    <span class="p9a-pill accent" style="margin-left:4px">Focus</span>
                  {/if}
                  <div class="p9a-muted" style="font-size:10.5px">
                    {row.sponsor}{row.trial_name ? ` · ${row.trial_name}` : ''}
                  </div>
                </td>
                <td>{row.phase}</td>
                <td>{row.endpoint_name}</td>
                <td class="num"><strong>{row.efficacy_value}{row.efficacy_unit}</strong></td>
                <td class="num">{row.sample_size_n}</td>
                <td class="num">
                  {row.grade3_plus_ae_pct != null ? `${row.grade3_plus_ae_pct}%` : '—'}
                </td>
                <td class="num">
                  {row.ae_discontinuation_pct != null ? `${row.ae_discontinuation_pct}%` : '—'}
                </td>
                <td>
                  {row.dosing_schedule || '—'}
                  <span class="p9a-muted p9a-mono"> ({row.dosing_convenience_score})</span>
                </td>
                <td>
                  <span class="p9a-pill">{DESIGN_LABELS[row.study_design]}</span>
                  <span class="p9a-pill">{ASSESS_LABELS[row.assessment_method]}</span>
                </td>
                <td class="num">{row.estimated_launch_year ?? '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </div>

    <!-- Pairwise Cross-Trial De-Biaser Results -->
    {#each report.pairwise_comparisons as pw, idx (`${pw.candidate_name}|${pw.comparator_name}|${idx}`)}
      {@const cpVal = Math.min(100, Math.max(0, Number(pw.cherry_pick_index) || 0))}
      <div class="p9a-card">
        <div class="p9a-card-head">
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
            <span class="p9a-card-title">
              {pw.candidate_name} vs. {pw.comparator_name}
            </span>
            <span class="p9a-pill">{pw.endpoint_name}</span>
            <span class="p9a-pill {pw.advantage_survives_debiasing ? 'up' : 'down'}">
              {pw.advantage_survives_debiasing ? 'Advantage Survives' : 'Advantage Eroded'}
            </span>
          </div>
          <span class="p9a-pill {tiltPillClass(pw.overall_tilt)}">
            {tiltLabel(pw.overall_tilt)}
          </span>
        </div>

        <div class="p9a-kpi-strip">
          <div class="p9a-kpi">
            <span class="p9a-kpi-label">Headline Delta</span>
            <span class="p9a-kpi-val">{fmtSigned(pw.headline_delta)}</span>
            <span class="p9a-kpi-sub">
              {pw.candidate_headline_efficacy} vs {pw.comparator_headline_efficacy}
            </span>
          </div>
          <div class="p9a-kpi">
            <span class="p9a-kpi-label">De-Biased Delta (Mid)</span>
            <span
              class="p9a-kpi-val {Number(pw.debiased_delta_mid) > 0
                ? 'up'
                : Number(pw.debiased_delta_mid) < 0
                  ? 'down'
                  : ''}"
            >
              {fmtSigned(pw.debiased_delta_mid)}
            </span>
            <span class="p9a-kpi-sub">
              Range [{fmtSigned(pw.debiased_delta_low)} .. {fmtSigned(pw.debiased_delta_high)}]
            </span>
          </div>
          <div class="p9a-kpi">
            <span class="p9a-kpi-label">Cherry-Pick Index</span>
            <span class="p9a-kpi-val {cpVal >= 60 ? 'down' : cpVal >= 35 ? 'warn' : 'up'}">
              {cpVal.toFixed(0)} / 100
            </span>
            <div class="p9a-meter-row" style="margin-top:2px">
              <div class="p9a-meter-track">
                <div
                  class="p9a-meter-fill"
                  style="width:{cpVal}%;background:{cpVal >= 60
                    ? 'var(--down)'
                    : cpVal >= 35
                      ? 'var(--warn)'
                      : 'var(--up)'}"
                ></div>
              </div>
            </div>
          </div>
        </div>

        <div class="p9a-muted">{pw.verdict}</div>

        {#if pw.confounder_ledger.length > 0}
          <div class="p9a-table-wrap">
            <table class="p9a-table">
              <thead>
                <tr>
                  <th>Confounder Dimension</th>
                  <th>Candidate</th>
                  <th>Comparator</th>
                  <th>Tilt</th>
                  <th class="num">Est. Bias</th>
                  <th>Rationale</th>
                </tr>
              </thead>
              <tbody>
                {#each pw.confounder_ledger as item (item.dimension)}
                  <tr>
                    <td><strong>{item.dimension}</strong></td>
                    <td class="p9a-mono">{item.candidate_value}</td>
                    <td class="p9a-mono">{item.comparator_value}</td>
                    <td>
                      <span class="p9a-pill {tiltPillClass(item.tilt)}">
                        {tiltLabel(item.tilt)}
                      </span>
                    </td>
                    <td class="num">{fmtSigned(item.estimated_bias_pts)}</td>
                    <td class="p9a-muted">{item.rationale}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}

        {#if pw.applied_haircuts.length > 0}
          <div style="display:flex;flex-wrap:wrap;gap:6px">
            {#each pw.applied_haircuts as hc (hc.label)}
              <span class="p9a-pill warn" title={hc.rationale}>
                {hc.label}: {hc.low_pts}/{hc.mid_pts}/{hc.high_pts} pts
              </span>
            {/each}
          </div>
        {/if}
      </div>
    {/each}
  {/if}
</div>
