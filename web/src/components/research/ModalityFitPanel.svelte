<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import {
    GENETIC_DIRECTIONALITY_LABELS,
    type GeneticDirectionality,
  } from '../../lib/forensicsTypes';
  import {
    ADC_PAYLOAD_LABELS,
    DELIVERY_ROUTE_LABELS,
    E3_LIGASE_LABELS,
    ESCAPE_CATEGORY_LABELS,
    ESCAPE_DEFENSE_LABELS,
    MODALITY_FIT_VERDICT_LABELS,
    TARGET_FUNCTION_LABELS,
    TARGET_LOCALIZATION_LABELS,
    translationalModalityApi,
    type AdcPayloadClass,
    type DeliveryTissueRoute,
    type DirectionalityConcordance,
    type E3LigaseClass,
    type EscapeDefenseStatus,
    type EscapePathwayStressTest,
    type EscapeStressTestInput,
    type ExpressionLevel,
    type ModalityFitAssessment,
    type ModalityFitInput,
    type ModalityFitVerdict,
    type TargetFunctionClass,
    type TargetLocalization,
  } from '../../lib/translationalModalityApi';
  import {
    TARGET_ACTION_LABELS,
    THERAPEUTIC_AREA_LABELS,
    type DrugModality,
    type TargetActionType,
    type TherapeuticArea,
  } from '../../lib/researchTypes';

  let {
    programId,
    defaultTargetSymbol = '',
    defaultModality = 'adc',
    defaultTa = 'oncology',
    onToast,
  }: {
    programId: string;
    defaultTargetSymbol?: string;
    defaultModality?: DrugModality;
    defaultTa?: TherapeuticArea;
    onToast?: (msg: string) => void;
  } = $props();

  const MODALITY_OPTIONS: { value: DrugModality; label: string }[] = [
    { value: 'adc', label: 'ADC' },
    { value: 'degrader', label: 'PROTAC / Degrader' },
    { value: 'rnai', label: 'siRNA / RNAi' },
    { value: 'aso', label: 'ASO' },
    { value: 'antibody', label: 'mAb' },
    { value: 'bispecific', label: 'Bispecific / TCE' },
    { value: 'small_molecule', label: 'Small Molecule' },
    { value: 'radioligand', label: 'Radioligand' },
    { value: 'mrna', label: 'mRNA' },
    { value: 'gene_therapy', label: 'Gene Therapy' },
    { value: 'gene_editing', label: 'Gene Editing' },
    { value: 'cell_therapy', label: 'Cell Therapy' },
    { value: 'peptide', label: 'Peptide' },
    { value: 'other', label: 'Other' },
  ];

  const ALL_ACTIONS = Object.keys(TARGET_ACTION_LABELS) as TargetActionType[];
  const ALL_TAS = Object.keys(THERAPEUTIC_AREA_LABELS) as TherapeuticArea[];
  const ALL_LOCS = Object.keys(TARGET_LOCALIZATION_LABELS) as TargetLocalization[];
  const ALL_FUNCS = Object.keys(TARGET_FUNCTION_LABELS) as TargetFunctionClass[];
  const ALL_DIRS = Object.keys(GENETIC_DIRECTIONALITY_LABELS) as GeneticDirectionality[];
  const ALL_PAYLOADS = Object.keys(ADC_PAYLOAD_LABELS) as AdcPayloadClass[];
  const ALL_E3 = Object.keys(E3_LIGASE_LABELS) as E3LigaseClass[];
  const ALL_ROUTES = Object.keys(DELIVERY_ROUTE_LABELS) as DeliveryTissueRoute[];
  const EXPR_LEVELS: ExpressionLevel[] = ['none', 'low', 'medium', 'high'];

  let loading = $state(false);
  let evaluating = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let updatedAt = $state<string | null>(null);

  let assessment = $state<ModalityFitAssessment | null>(null);
  let escapeResult = $state<EscapePathwayStressTest | null>(null);

  // Core Modality-Fit Inputs
  let targetSymbol = $state('');
  let modality = $state<DrugModality>('adc');
  let actionType = $state<TargetActionType>('inhibitor');
  let therapeuticArea = $state<TherapeuticArea>('oncology');
  let localization = $state<TargetLocalization>('cell_surface');
  let functionClass = $state<TargetFunctionClass>('receptor_signaling');
  let geneticDirectionality = $state<GeneticDirectionality>('unverified');

  // ADC params
  let adcPayload = $state<AdcPayloadClass>('topo1_inhibitor');
  let adcPriorPayload = $state<AdcPayloadClass | ''>('');
  let adcInternalization = $state<ExpressionLevel>('medium');
  let adcShedding = $state(false);

  // PROTAC params
  let protacE3 = $state<E3LigaseClass>('crbn');
  let protacE3Expr = $state<ExpressionLevel>('medium');
  let protacHookRisk = $state(false);

  // Oligo params
  let oligoRoute = $state<DeliveryTissueRoute>('hepatic_gal_nac');
  let oligoTargetOrgan = $state('Liver');

  // Biologic params
  let biologicIsTce = $state(false);
  let biologicShedding = $state(false);
  let biologicAntigenSink = $state(false);

  // Escape-Pathway Stress Test inputs
  let comboTargetsCsv = $state('');
  let excludedBiomarkersCsv = $state('');

  // Preserved CLI/API-populated fields not directly edited by the compact form
  let preservedExpression = $state<ModalityFitInput['expression']>({
    tumor_rna_tpm: null,
    tumor_protein_level: null,
    normal_tissues: [],
  });
  let preservedGeneticConstraint = $state<ModalityFitInput['genetic_constraint']>(null);
  let preservedSafetyLiabilities = $state<ModalityFitInput['safety_liabilities']>([]);
  let preservedPhewasAssociations = $state<ModalityFitInput['phewas_associations']>([]);
  let preservedEscapeEdges = $state<EscapeStressTestInput['edges']>([]);

  let lastProgramId: string | null = null;
  let loadSeq = 0;

  function resetDefaults() {
    targetSymbol = defaultTargetSymbol;
    modality = defaultModality;
    actionType = 'inhibitor';
    therapeuticArea = defaultTa;
    localization = 'cell_surface';
    functionClass = 'receptor_signaling';
    geneticDirectionality = 'unverified';
    adcPayload = 'topo1_inhibitor';
    adcPriorPayload = '';
    adcInternalization = 'medium';
    adcShedding = false;
    protacE3 = 'crbn';
    protacE3Expr = 'medium';
    protacHookRisk = false;
    oligoRoute = 'hepatic_gal_nac';
    oligoTargetOrgan = 'Liver';
    biologicIsTce = false;
    biologicShedding = false;
    biologicAntigenSink = false;
    comboTargetsCsv = '';
    excludedBiomarkersCsv = '';
    preservedExpression = {
      tumor_rna_tpm: null,
      tumor_protein_level: null,
      normal_tissues: [],
    };
    preservedGeneticConstraint = null;
    preservedSafetyLiabilities = [];
    preservedPhewasAssociations = [];
    preservedEscapeEdges = [];
  }

  function parseCsv(raw: string): string[] {
    return raw
      .split(',')
      .map((s) => s.trim().toUpperCase())
      .filter(Boolean);
  }

  function buildPayload(): {
    modality_fit: ModalityFitInput;
    escape_stress_test: EscapeStressTestInput | null;
  } {
    const sym = targetSymbol.trim().toUpperCase() || 'UNKNOWN';
    const modality_fit: ModalityFitInput = {
      target_symbol: sym,
      modality,
      action_type: actionType,
      therapeutic_area: therapeuticArea,
      localization,
      function_class: functionClass,
      expression: preservedExpression,
      genetic_directionality: geneticDirectionality,
      genetic_constraint: preservedGeneticConstraint,
      safety_liabilities: preservedSafetyLiabilities,
      phewas_associations: preservedPhewasAssociations,
      adc:
        modality === 'adc'
          ? {
              payload_class: adcPayload,
              prior_line_payload_classes: adcPriorPayload ? [adcPriorPayload] : [],
              internalization_rate: adcInternalization,
              soluble_shedding_present: adcShedding,
              bystander_effect_expected: null,
            }
          : null,
      protac:
        modality === 'degrader'
          ? {
              e3_ligase: protacE3,
              e3_ligase_tissue_expression: protacE3Expr,
              hook_effect_risk: protacHookRisk,
              ternary_complex_validated: null,
            }
          : null,
      oligo:
        modality === 'rnai' || modality === 'aso'
          ? {
              delivery_route: oligoRoute,
              target_organ: oligoTargetOrgan.trim() || null,
              mrna_turnover: 'moderate',
              conjugate_or_carrier: null,
            }
          : null,
      biologic:
        modality === 'antibody' || modality === 'bispecific'
          ? {
              is_t_cell_engager: biologicIsTce || modality === 'bispecific',
              soluble_decoy_or_shedding: biologicShedding,
              high_circulating_antigen_sink: biologicAntigenSink,
              fc_effector_active: null,
            }
          : null,
    };

    const escape_stress_test: EscapeStressTestInput | null = targetSymbol.trim()
      ? {
          target_symbol: sym,
          therapeutic_area: therapeuticArea,
          edges: preservedEscapeEdges,
          combination_targets: parseCsv(comboTargetsCsv),
          excluded_biomarkers: parseCsv(excludedBiomarkersCsv),
        }
      : null;

    return { modality_fit, escape_stress_test };
  }

  function hydrate(
    mf: ModalityFitInput,
    esc: EscapeStressTestInput | null,
  ) {
    resetDefaults();
    targetSymbol = mf.target_symbol;
    modality = mf.modality;
    actionType = mf.action_type;
    therapeuticArea = mf.therapeutic_area;
    localization = mf.localization;
    functionClass = mf.function_class;
    geneticDirectionality = mf.genetic_directionality;
    preservedExpression = mf.expression ?? {
      tumor_rna_tpm: null,
      tumor_protein_level: null,
      normal_tissues: [],
    };
    preservedGeneticConstraint = mf.genetic_constraint ?? null;
    preservedSafetyLiabilities = mf.safety_liabilities ?? [];
    preservedPhewasAssociations = mf.phewas_associations ?? [];

    if (mf.adc) {
      adcPayload = mf.adc.payload_class ?? 'topo1_inhibitor';
      adcPriorPayload = mf.adc.prior_line_payload_classes[0] ?? '';
      adcInternalization = mf.adc.internalization_rate ?? 'medium';
      adcShedding = Boolean(mf.adc.soluble_shedding_present);
    }
    if (mf.protac) {
      protacE3 = mf.protac.e3_ligase ?? 'crbn';
      protacE3Expr = mf.protac.e3_ligase_tissue_expression ?? 'medium';
      protacHookRisk = Boolean(mf.protac.hook_effect_risk);
    }
    if (mf.oligo) {
      oligoRoute = mf.oligo.delivery_route ?? 'hepatic_gal_nac';
      oligoTargetOrgan = mf.oligo.target_organ ?? 'Liver';
    }
    if (mf.biologic) {
      biologicIsTce = mf.biologic.is_t_cell_engager;
      biologicShedding = Boolean(mf.biologic.soluble_decoy_or_shedding);
      biologicAntigenSink = Boolean(mf.biologic.high_circulating_antigen_sink);
    }
    if (esc) {
      comboTargetsCsv = esc.combination_targets.join(', ');
      excludedBiomarkersCsv = esc.excluded_biomarkers.join(', ');
      preservedEscapeEdges = esc.edges ?? [];
    }
  }

  async function loadAudit(id: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await translationalModalityApi.getProgramModalityAudit(id);
      if (seq !== loadSeq || id !== programId) return;
      updatedAt = res.updated_at;
      if (res.modality_fit) {
        hydrate(res.modality_fit, res.escape_stress_test_input);
        assessment = res.assessment;
        escapeResult = res.escape_stress_test;
      } else {
        resetDefaults();
        assessment = null;
        escapeResult = null;
        await handleEvaluate();
      }
    } catch (e) {
      if (seq !== loadSeq || id !== programId) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load modality audit';
    } finally {
      if (seq === loadSeq && id === programId) loading = false;
    }
  }

  async function handleEvaluate() {
    evaluating = true;
    error = null;
    try {
      const res = await translationalModalityApi.evaluateModalityFit(buildPayload());
      assessment = res.assessment;
      escapeResult = res.escape_stress_test;
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Modality evaluation failed';
    } finally {
      evaluating = false;
    }
  }

  async function handleSave() {
    saving = true;
    error = null;
    try {
      const res = await translationalModalityApi.putProgramModalityAudit(programId, buildPayload());
      assessment = res.assessment;
      escapeResult = res.escape_stress_test;
      updatedAt = res.updated_at;
      onToast?.('Modality fit & escape-pathway audit saved');
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Failed to save modality audit';
    } finally {
      saving = false;
    }
  }

  $effect(() => {
    const id = programId;
    if (id !== lastProgramId) {
      lastProgramId = id;
      void loadAudit(id);
    }
  });

  function verdictPillClass(v: ModalityFitVerdict): string {
    if (v === 'strong_fit') return 'up';
    if (v === 'conditional_fit') return 'warn';
    if (v === 'kill_switch_triggered') return 'down';
    return '';
  }

  function concordancePillClass(c: DirectionalityConcordance): string {
    if (c === 'concordant') return 'up';
    if (c === 'discordant_kill_switch') return 'down';
    return '';
  }

  function defensePillClass(s: EscapeDefenseStatus): string {
    if (s === 'combo_defended') return 'up';
    if (s === 'biomarker_excluded') return 'accent';
    return 'down';
  }
</script>

<div class="p9b-panel">
  <div class="p9b-header-bar">
    <div class="p9b-title-group">
      <h4 class="p9b-title">Modality-Fit Kill-Switch &amp; Escape Stress Test</h4>
      {#if assessment}
        <span class="p9b-pill {verdictPillClass(assessment.verdict)}">
          {MODALITY_FIT_VERDICT_LABELS[assessment.verdict]}
        </span>
        <span class="p9b-pill mono">Fit {Number(assessment.fit_score).toFixed(0)}/100</span>
        {#if assessment.kill_switch_count > 0}
          <span class="p9b-pill down">
            {assessment.kill_switch_count} Kill-Switch{assessment.kill_switch_count === 1 ? '' : 'es'}
          </span>
        {/if}
      {/if}
    </div>
    <div class="p9b-actions">
      {#if updatedAt}
        <span class="p9b-subtitle">Saved {updatedAt.slice(0, 10)}</span>
      {/if}
      <button type="button" class="btn sm" disabled={evaluating || loading} onclick={handleEvaluate}>
        {evaluating ? 'Evaluating…' : 'Evaluate'}
      </button>
      <button type="button" class="btn sm primary" disabled={saving || loading} onclick={handleSave}>
        {saving ? 'Saving…' : 'Save Audit'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="p9b-banner critical">
      <div class="p9b-banner-body">{error}</div>
    </div>
  {/if}

  <!-- Core Target & Modality Matrix Inputs -->
  <div class="p9b-card">
    <div class="p9b-form-grid">
      <div class="p9b-field">
        <label for="p9b-mf-target">Target Symbol</label>
        <input id="p9b-mf-target" class="mono" type="text" placeholder="e.g. EGFR, HER2, KRAS" bind:value={targetSymbol} />
      </div>
      <div class="p9b-field">
        <label for="p9b-mf-mod">Modality</label>
        <select id="p9b-mf-mod" bind:value={modality}>
          {#each MODALITY_OPTIONS as opt (opt.value)}
            <option value={opt.value}>{opt.label}</option>
          {/each}
        </select>
      </div>
      <div class="p9b-field">
        <label for="p9b-mf-action">Action Polarity</label>
        <select id="p9b-mf-action" bind:value={actionType}>
          {#each ALL_ACTIONS as a (a)}
            <option value={a}>{TARGET_ACTION_LABELS[a]}</option>
          {/each}
        </select>
      </div>
      <div class="p9b-field">
        <label for="p9b-mf-ta">Therapeutic Area</label>
        <select id="p9b-mf-ta" bind:value={therapeuticArea}>
          {#each ALL_TAS as ta (ta)}
            <option value={ta}>{THERAPEUTIC_AREA_LABELS[ta]}</option>
          {/each}
        </select>
      </div>
      <div class="p9b-field">
        <label for="p9b-mf-loc">Localization</label>
        <select id="p9b-mf-loc" bind:value={localization}>
          {#each ALL_LOCS as loc (loc)}
            <option value={loc}>{TARGET_LOCALIZATION_LABELS[loc]}</option>
          {/each}
        </select>
      </div>
      <div class="p9b-field">
        <label for="p9b-mf-func">Function Class</label>
        <select id="p9b-mf-func" bind:value={functionClass}>
          {#each ALL_FUNCS as fn (fn)}
            <option value={fn}>{TARGET_FUNCTION_LABELS[fn]}</option>
          {/each}
        </select>
      </div>
      <div class="p9b-field">
        <label for="p9b-mf-dir">Human Genetics Polarity</label>
        <select id="p9b-mf-dir" bind:value={geneticDirectionality}>
          {#each ALL_DIRS as d (d)}
            <option value={d}>{GENETIC_DIRECTIONALITY_LABELS[d]}</option>
          {/each}
        </select>
      </div>
    </div>

    <!-- Modality-Specific Sub-Parameters -->
    {#if modality === 'adc'}
      <div class="p9b-form-grid">
        <div class="p9b-field">
          <label for="p9b-adc-payload">ADC Payload Class</label>
          <select id="p9b-adc-payload" bind:value={adcPayload}>
            {#each ALL_PAYLOADS as p (p)}
              <option value={p}>{ADC_PAYLOAD_LABELS[p]}</option>
            {/each}
          </select>
        </div>
        <div class="p9b-field">
          <label for="p9b-adc-prior">Prior-Line Payload</label>
          <select id="p9b-adc-prior" bind:value={adcPriorPayload}>
            <option value="">None / Naive</option>
            {#each ALL_PAYLOADS as p (p)}
              <option value={p}>{ADC_PAYLOAD_LABELS[p]}</option>
            {/each}
          </select>
        </div>
        <div class="p9b-field">
          <label for="p9b-adc-int">Internalization Rate</label>
          <select id="p9b-adc-int" bind:value={adcInternalization}>
            {#each EXPR_LEVELS as lvl (lvl)}
              <option value={lvl}>{lvl}</option>
            {/each}
          </select>
        </div>
      </div>
      <label class="p9b-check"><input type="checkbox" bind:checked={adcShedding} /> Soluble receptor shedding present</label>
    {:else if modality === 'degrader'}
      <div class="p9b-form-grid">
        <div class="p9b-field">
          <label for="p9b-protac-e3">E3 Ligase</label>
          <select id="p9b-protac-e3" bind:value={protacE3}>
            {#each ALL_E3 as e3 (e3)}
              <option value={e3}>{E3_LIGASE_LABELS[e3]}</option>
            {/each}
          </select>
        </div>
        <div class="p9b-field">
          <label for="p9b-protac-expr">Disease-Tissue E3 Expression</label>
          <select id="p9b-protac-expr" bind:value={protacE3Expr}>
            {#each EXPR_LEVELS as lvl (lvl)}
              <option value={lvl}>{lvl}</option>
            {/each}
          </select>
        </div>
      </div>
      <label class="p9b-check"><input type="checkbox" bind:checked={protacHookRisk} /> Hook-effect risk flagged</label>
    {:else if modality === 'rnai' || modality === 'aso'}
      <div class="p9b-form-grid">
        <div class="p9b-field">
          <label for="p9b-oligo-route">Delivery Tissue Route</label>
          <select id="p9b-oligo-route" bind:value={oligoRoute}>
            {#each ALL_ROUTES as r (r)}
              <option value={r}>{DELIVERY_ROUTE_LABELS[r]}</option>
            {/each}
          </select>
        </div>
        <div class="p9b-field">
          <label for="p9b-oligo-organ">Target Organ</label>
          <input id="p9b-oligo-organ" type="text" placeholder="e.g. Liver, CNS, Lung" bind:value={oligoTargetOrgan} />
        </div>
      </div>
    {:else if modality === 'antibody' || modality === 'bispecific'}
      <div class="p9b-check-row">
        <label class="p9b-check"><input type="checkbox" bind:checked={biologicIsTce} /> T-cell engager (CD3 bispecific)</label>
        <label class="p9b-check"><input type="checkbox" bind:checked={biologicShedding} /> Soluble decoy / shedding</label>
        <label class="p9b-check"><input type="checkbox" bind:checked={biologicAntigenSink} /> High circulating antigen sink</label>
      </div>
    {/if}
  </div>

  <!-- Kill-Switch Flags & Scorecard -->
  {#if assessment}
    <div class="p9b-card">
      <div class="p9b-card-head">
        <span class="p9b-card-title">Modality Kill-Switch Scorecard</span>
        <span class="p9b-pill {verdictPillClass(assessment.verdict)}">
          {MODALITY_FIT_VERDICT_LABELS[assessment.verdict]}
        </span>
      </div>
      <div class="p9b-muted">{assessment.summary}</div>

      {#if assessment.flags.length > 0}
        <div class="p9b-list">
          {#each assessment.flags as flag, i (i)}
            <div class="p9b-item-card {flag.is_kill_switch ? 'kill-switch' : 'warn-accent'}">
              <div class="p9b-surrogate-row">
                <strong style="font-size: 12px;">{flag.title}</strong>
                <div style="display: flex; gap: 5px;">
                  {#if flag.is_kill_switch}
                    <span class="p9b-pill down">Kill-Switch</span>
                  {/if}
                  <span class="p9b-pill {flag.severity === 'critical' ? 'down' : flag.severity === 'warning' ? 'warn' : ''}">
                    {flag.severity}
                  </span>
                </div>
              </div>
              <div class="p9b-muted">{flag.detail}</div>
            </div>
          {/each}
        </div>
      {/if}
    </div>

    <!-- LoF/GoF Polarity Check & PheWAS On-Target Tox Preview -->
    <div class="p9b-slider-grid">
      <div class="p9b-card">
        <div class="p9b-card-head">
          <span class="p9b-card-title">LoF / GoF Polarity Check</span>
          <span class="p9b-pill {concordancePillClass(assessment.directionality_check.concordance)}">
            {assessment.directionality_check.concordance.replace(/_/g, ' ')}
          </span>
        </div>
        <div class="p9b-muted">{assessment.directionality_check.rationale}</div>
      </div>

      <div class="p9b-card">
        <div class="p9b-card-head">
          <span class="p9b-card-title">PheWAS On-Target Tox Preview</span>
          <div style="display: flex; gap: 5px;">
            <span class="p9b-pill {assessment.phewas_tox_preview.risk_tier === 'high' ? 'down' : assessment.phewas_tox_preview.risk_tier === 'moderate' ? 'warn' : 'up'}">
              {assessment.phewas_tox_preview.risk_tier} risk
            </span>
            {#if assessment.phewas_tox_preview.high_constraint_warning}
              <span class="p9b-pill down">High Constraint</span>
            {/if}
          </div>
        </div>
        <div class="p9b-muted">{assessment.phewas_tox_preview.summary}</div>
        {#if assessment.phewas_tox_preview.signals.length > 0}
          <div class="p9b-list">
            {#each assessment.phewas_tox_preview.signals.slice(0, 3) as sig, i (i)}
              <div class="p9b-item-card">
                <div class="p9b-surrogate-row">
                  <strong style="font-size: 11.5px;">{sig.organ_system}: {sig.phenotype}</strong>
                  <span class="p9b-pill {sig.severity === 'critical' ? 'down' : 'warn'}">{sig.severity}</span>
                </div>
                <div class="p9b-muted">{sig.rationale}</div>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    </div>
  {/if}

  <!-- Oncology Escape-Pathway Stress Test -->
  <div class="p9b-card">
    <div class="p9b-card-head">
      <span class="p9b-card-title">Top-3 Escape-Pathway Stress Test</span>
      {#if escapeResult}
        {#if escapeResult.status === 'insufficient_data'}
          <span class="p9b-pill">InsufficientData</span>
        {:else}
          <span class="p9b-pill {escapeResult.undefended_count > 0 ? 'down' : 'up'}">
            {escapeResult.undefended_count} Undefended
          </span>
        {/if}
      {/if}
    </div>

    <div class="p9b-form-grid">
      <div class="p9b-field">
        <label for="p9b-esc-combo">Combination Targets (comma-separated)</label>
        <input id="p9b-esc-combo" class="mono" type="text" placeholder="e.g. MET, MEK1" bind:value={comboTargetsCsv} />
      </div>
      <div class="p9b-field">
        <label for="p9b-esc-excl">Excluded Biomarkers (comma-separated)</label>
        <input id="p9b-esc-excl" class="mono" type="text" placeholder="e.g. KRAS, PIK3CA" bind:value={excludedBiomarkersCsv} />
      </div>
    </div>

    {#if escapeResult}
      <div class="p9b-muted">{escapeResult.summary}</div>
      {#if escapeResult.status === 'insufficient_data'}
        <div class="p9b-banner info">
          <div class="p9b-banner-title">InsufficientData</div>
          <div class="p9b-banner-body">
            {escapeResult.insufficient_data_reason ?? 'No pathway interaction edges available for this target.'}
          </div>
        </div>
      {:else if escapeResult.top_routes.length > 0}
        <div class="p9b-list">
          {#each escapeResult.top_routes.slice(0, 3) as route (route.rank)}
            <div class="p9b-item-card {route.defense_status === 'undefended_escape' ? 'kill-switch' : 'good-accent'}">
              <div class="p9b-surrogate-row">
                <strong style="font-size: 12px;">
                  #{route.rank} {route.escape_gene} · {ESCAPE_CATEGORY_LABELS[route.category]}
                </strong>
                <div style="display: flex; gap: 5px;">
                  <span class="p9b-pill mono">Risk {Number(route.risk_score).toFixed(0)}</span>
                  <span class="p9b-pill {defensePillClass(route.defense_status)}">
                    {ESCAPE_DEFENSE_LABELS[route.defense_status]}
                  </span>
                </div>
              </div>
              <div class="p9b-node-path">{route.node_path.join(' → ')} ({route.pathway_name})</div>
              <div class="p9b-muted">{route.defense_rationale}</div>
            </div>
          {/each}
        </div>
      {/if}
    {/if}
  </div>
</div>
