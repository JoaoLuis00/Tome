<script lang="ts">
  import { ApiClientError } from '../../lib/api';
  import { PK_PD_TIER_LABELS } from '../../lib/forensicsTypes';
  import {
    PKPD_MODALITY_LABELS,
    translationalModalityApi,
    type ModalityPkPdSpec,
    type PkPdModalityKey,
    type PkPdSimulationResult,
  } from '../../lib/translationalModalityApi';
  import type { DrugModality } from '../../lib/researchTypes';

  let {
    programId,
    programModality,
    onToast,
  }: {
    programId: string;
    programModality?: DrugModality;
    onToast?: (msg: string) => void;
  } = $props();

  const ALL_MODALITIES: PkPdModalityKey[] = [
    'small_molecule',
    'monoclonal_antibody',
    'adc',
    'oligonucleotide',
  ];

  function inferPkPdModality(m?: DrugModality): PkPdModalityKey {
    if (m === 'adc') return 'adc';
    if (m === 'antibody' || m === 'bispecific') return 'monoclonal_antibody';
    if (m === 'rnai' || m === 'aso' || m === 'mrna') return 'oligonucleotide';
    return 'small_molecule';
  }

  let loading = $state(false);
  let simulating = $state(false);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let updatedAt = $state<string | null>(null);
  let simulation = $state<PkPdSimulationResult | null>(null);

  // Core shared parameters
  let modality = $state<PkPdModalityKey>('small_molecule');
  let fuPlasma = $state(0.05);
  let kpuu = $state(0.6);
  let dosingIntervalHours = $state('24');
  let cmaxTotalNm = $state('800');
  let cminTotalNm = $state('220');
  let biochemicalIc50Nm = $state('1.5');
  let cellularIc50Nm = $state('12');
  let hillN = $state('1.0');
  let freeNoaelNm = $state('150');
  let hergIc50Nm = $state('400');

  // Modality-specific parameters
  let halfLifeHours = $state('12');
  let fcrnHalfLifeDays = $state('18');
  let tmddThresholdNm = $state('');
  let dar = $state('4');
  let payloadFreeIc50Nm = $state('1.2');
  let tissueHalfLifeDays = $state('28');
  let hepaticUptakeRatio = $state('6');

  let loadSeq = 0;
  let simSeq = 0;
  let lastProgramId: string | null = null;
  let simTimer: ReturnType<typeof setTimeout> | null = null;

  function applyModalityDefaults(next: PkPdModalityKey) {
    modality = next;
    if (next === 'small_molecule') {
      fuPlasma = 0.05;
      kpuu = 0.6;
      halfLifeHours = '12';
      dosingIntervalHours = '24';
      cmaxTotalNm = '800';
      cminTotalNm = '220';
      biochemicalIc50Nm = '1.5';
      cellularIc50Nm = '12';
      hillN = '1.0';
      freeNoaelNm = '150';
      hergIc50Nm = '400';
    } else if (next === 'monoclonal_antibody') {
      fuPlasma = 1.0;
      kpuu = 0.15;
      fcrnHalfLifeDays = '18';
      dosingIntervalHours = '336';
      cmaxTotalNm = '900';
      cminTotalNm = '420';
      tmddThresholdNm = '40';
      biochemicalIc50Nm = '0.8';
      cellularIc50Nm = '6';
      hillN = '1.0';
      freeNoaelNm = '800';
    } else if (next === 'adc') {
      fuPlasma = 0.25;
      kpuu = 0.4;
      halfLifeHours = '96';
      dosingIntervalHours = '504';
      cmaxTotalNm = '120';
      cminTotalNm = '25';
      dar = '4';
      payloadFreeIc50Nm = '1.5';
      biochemicalIc50Nm = '0.5';
      hillN = '1.0';
      freeNoaelNm = '40';
      hergIc50Nm = '';
    } else {
      fuPlasma = 0.15;
      kpuu = 0.35;
      tissueHalfLifeDays = '28';
      hepaticUptakeRatio = '6';
      dosingIntervalHours = '720';
      cmaxTotalNm = '300';
      cminTotalNm = '80';
      biochemicalIc50Nm = '2';
      cellularIc50Nm = '10';
      hillN = '1.0';
      freeNoaelNm = '250';
    }
  }

  function hydrateFromSpec(spec: ModalityPkPdSpec) {
    modality = spec.modality;
    fuPlasma = clamp(Number(spec.fu_plasma) || 0.05, 0.001, 1);
    kpuu = clamp(Number(spec.kpuu) || 1, 0.01, 2);
    dosingIntervalHours = spec.dosing_interval_hours;
    cmaxTotalNm = spec.cmax_total_nm;
    cminTotalNm = spec.cmin_total_nm;
    biochemicalIc50Nm = spec.biochemical_ic50_nm;
    hillN = spec.hill_n ?? '1.0';
    freeNoaelNm = spec.free_noael_nm ?? '';

    if (spec.modality === 'small_molecule') {
      halfLifeHours = spec.half_life_hours;
      cellularIc50Nm = spec.cellular_ic50_nm;
      hergIc50Nm = spec.herg_ic50_nm ?? '';
    } else if (spec.modality === 'monoclonal_antibody') {
      fcrnHalfLifeDays = spec.fcrn_half_life_days;
      tmddThresholdNm = spec.tmdd_threshold_nm ?? '';
      cellularIc50Nm = spec.cellular_ic50_nm;
    } else if (spec.modality === 'adc') {
      halfLifeHours = spec.half_life_hours;
      dar = spec.dar;
      payloadFreeIc50Nm = spec.payload_free_ic50_nm;
      hergIc50Nm = spec.herg_ic50_nm ?? '';
    } else {
      tissueHalfLifeDays = spec.tissue_half_life_days;
      hepaticUptakeRatio = spec.hepatic_uptake_ratio;
      cellularIc50Nm = spec.cellular_ic50_nm;
    }
  }

  function buildSpec(): ModalityPkPdSpec {
    const fu = fuPlasma.toFixed(3);
    const kp = kpuu.toFixed(2);
    const opt = (v: string): string | null => (v.trim() ? v.trim() : null);

    if (modality === 'small_molecule') {
      return {
        modality: 'small_molecule',
        fu_plasma: fu,
        kpuu: kp,
        half_life_hours: halfLifeHours.trim() || '12',
        dosing_interval_hours: dosingIntervalHours.trim() || '24',
        cmax_total_nm: cmaxTotalNm.trim() || '500',
        cmin_total_nm: cminTotalNm.trim() || '150',
        biochemical_ic50_nm: biochemicalIc50Nm.trim() || '1',
        cellular_ic50_nm: cellularIc50Nm.trim() || '10',
        hill_n: hillN.trim() || '1.0',
        free_noael_nm: opt(freeNoaelNm),
        herg_ic50_nm: opt(hergIc50Nm),
      };
    }
    if (modality === 'monoclonal_antibody') {
      return {
        modality: 'monoclonal_antibody',
        fu_plasma: fu,
        kpuu: kp,
        fcrn_half_life_days: fcrnHalfLifeDays.trim() || '18',
        dosing_interval_hours: dosingIntervalHours.trim() || '336',
        cmax_total_nm: cmaxTotalNm.trim() || '900',
        cmin_total_nm: cminTotalNm.trim() || '400',
        tmdd_threshold_nm: opt(tmddThresholdNm),
        biochemical_ic50_nm: biochemicalIc50Nm.trim() || '1',
        cellular_ic50_nm: cellularIc50Nm.trim() || '6',
        hill_n: hillN.trim() || '1.0',
        free_noael_nm: opt(freeNoaelNm),
      };
    }
    if (modality === 'adc') {
      return {
        modality: 'adc',
        fu_plasma: fu,
        kpuu: kp,
        half_life_hours: halfLifeHours.trim() || '96',
        dosing_interval_hours: dosingIntervalHours.trim() || '504',
        cmax_total_nm: cmaxTotalNm.trim() || '120',
        cmin_total_nm: cminTotalNm.trim() || '25',
        dar: dar.trim() || '4',
        payload_free_ic50_nm: payloadFreeIc50Nm.trim() || '1.5',
        biochemical_ic50_nm: biochemicalIc50Nm.trim() || '0.5',
        hill_n: hillN.trim() || '1.0',
        free_noael_nm: opt(freeNoaelNm),
        herg_ic50_nm: opt(hergIc50Nm),
      };
    }
    return {
      modality: 'oligonucleotide',
      fu_plasma: fu,
      kpuu: kp,
      tissue_half_life_days: tissueHalfLifeDays.trim() || '28',
      hepatic_uptake_ratio: hepaticUptakeRatio.trim() || '6',
      dosing_interval_hours: dosingIntervalHours.trim() || '720',
      cmax_total_nm: cmaxTotalNm.trim() || '300',
      cmin_total_nm: cminTotalNm.trim() || '80',
      biochemical_ic50_nm: biochemicalIc50Nm.trim() || '2',
      cellular_ic50_nm: cellularIc50Nm.trim() || '10',
      hill_n: hillN.trim() || '1.0',
      free_noael_nm: opt(freeNoaelNm),
    };
  }

  function clamp(v: number, min: number, max: number): number {
    return Math.min(max, Math.max(min, v));
  }

  async function runSimulation() {
    const seq = ++simSeq;
    simulating = true;
    error = null;
    try {
      const res = await translationalModalityApi.simulatePkPd(buildSpec());
      if (seq !== simSeq) return;
      simulation = res;
    } catch (e) {
      if (seq !== simSeq) return;
      error = e instanceof ApiClientError ? e.message : 'Simulation failed';
    } finally {
      if (seq === simSeq) simulating = false;
    }
  }

  function scheduleSimulate() {
    if (simTimer) clearTimeout(simTimer);
    simTimer = setTimeout(() => {
      void runSimulation();
    }, 80);
  }

  async function loadSaved(id: string) {
    const seq = ++loadSeq;
    loading = true;
    error = null;
    try {
      const res = await translationalModalityApi.getProgramPkPdSpec(id);
      if (seq !== loadSeq || id !== programId) return;
      updatedAt = res.updated_at;
      if (res.spec) {
        hydrateFromSpec(res.spec);
        simulation = res.simulation;
      } else {
        applyModalityDefaults(inferPkPdModality(programModality));
        await runSimulation();
      }
    } catch (e) {
      if (seq !== loadSeq || id !== programId) return;
      error = e instanceof ApiClientError ? e.message : 'Failed to load PK/PD spec';
    } finally {
      if (seq === loadSeq && id === programId) loading = false;
    }
  }

  async function handleSave() {
    saving = true;
    error = null;
    try {
      const res = await translationalModalityApi.putProgramPkPdSpec(programId, {
        spec: buildSpec(),
      });
      simulation = res.simulation;
      updatedAt = res.updated_at;
      onToast?.('PK/PD window spec saved');
    } catch (e) {
      error = e instanceof ApiClientError ? e.message : 'Failed to save PK/PD spec';
    } finally {
      saving = false;
    }
  }

  function handleModalitySwitch(next: PkPdModalityKey) {
    applyModalityDefaults(next);
    void runSimulation();
  }

  $effect(() => {
    const id = programId;
    if (id !== lastProgramId) {
      lastProgramId = id;
      void loadSaved(id);
    }
  });

  // SVG chart geometry (viewBox 560x185)
  const SVG_W = 560;
  const SVG_H = 185;
  const PAD = { top: 14, right: 16, bottom: 26, left: 48 };
  const PLOT_W = SVG_W - PAD.left - PAD.right;
  const PLOT_H = SVG_H - PAD.top - PAD.bottom;

  let activeIc50 = $derived(
    Number(modality === 'adc' ? payloadFreeIc50Nm : cellularIc50Nm) || 0,
  );

  let chartGeometry = $derived.by(() => {
    const pts = simulation?.curve ?? [];
    if (pts.length === 0) return null;
    const vals = pts.map((p) => Number(p.unbound_compartment_nm) || 0);
    const maxTime = Number(pts[pts.length - 1]?.time_hours) || 24;
    const maxY = Math.max(...vals, activeIc50 * 1.15, 1);

    const xOf = (t: number) => PAD.left + (t / Math.max(maxTime, 0.0001)) * PLOT_W;
    const yOf = (v: number) => PAD.top + PLOT_H - (clamp(v, 0, maxY) / maxY) * PLOT_H;

    const lineCoords = pts.map((p) => {
      const t = Number(p.time_hours) || 0;
      const v = Number(p.unbound_compartment_nm) || 0;
      return `${xOf(t).toFixed(1)},${yOf(v).toFixed(1)}`;
    });
    const polyline = lineCoords.join(' ');
    const areaPath = `M ${PAD.left},${PAD.top + PLOT_H} L ${lineCoords.join(' L ')} L ${(PAD.left + PLOT_W).toFixed(1)},${PAD.top + PLOT_H} Z`;
    const ic50Y = activeIc50 > 0 ? yOf(activeIc50) : null;

    return {
      polyline,
      areaPath,
      ic50Y,
      maxTime,
      maxY,
      midY: maxY / 2,
      midTime: maxTime / 2,
      peakPoint: { x: xOf(Number(pts[0].time_hours) || 0), y: yOf(vals[0]) },
      troughPoint: {
        x: xOf(Number(pts[pts.length - 1].time_hours) || maxTime),
        y: yOf(vals[vals.length - 1]),
      },
    };
  });

  function fmtNum(raw?: string | null, digits = 1): string {
    if (!raw) return '—';
    const n = Number(raw);
    if (!Number.isFinite(n)) return raw;
    return n.toFixed(digits);
  }

  function tierPillClass(tier?: string): string {
    if (tier === 'robust') return 'up';
    if (tier === 'marginal') return 'warn';
    if (tier === 'sub_therapeutic') return 'down';
    return '';
  }

  function roTone(raw?: string): string {
    const n = Number(raw);
    if (!Number.isFinite(n)) return '';
    if (n >= 80) return 'up';
    if (n >= 50) return 'warn';
    return 'down';
  }

  function tiTone(raw?: string | null): string {
    if (!raw) return '';
    const n = Number(raw);
    if (!Number.isFinite(n)) return '';
    if (n >= 10) return 'up';
    if (n >= 3) return 'warn';
    return 'down';
  }
</script>

<div class="p9b-panel">
  <div class="p9b-header-bar">
    <div class="p9b-title-group">
      <h4 class="p9b-title">Modality PK/PD Window Simulator</h4>
      {#if simulation}
        <span class="p9b-pill {tierPillClass(simulation.coverage_tier)}">
          {PK_PD_TIER_LABELS[simulation.coverage_tier] ?? simulation.coverage_tier}
        </span>
      {/if}
      {#if simulating}
        <span class="p9b-pill accent">Simulating…</span>
      {/if}
    </div>
    <div class="p9b-actions">
      {#if updatedAt}
        <span class="p9b-subtitle">Saved {updatedAt.slice(0, 10)}</span>
      {/if}
      <button type="button" class="btn sm primary" disabled={saving || loading} onclick={handleSave}>
        {saving ? 'Saving…' : 'Save PK/PD Spec'}
      </button>
    </div>
  </div>

  {#if error}
    <div class="p9b-banner critical">
      <div class="p9b-banner-body">{error}</div>
    </div>
  {/if}

  <!-- Modality Selector -->
  <div class="mode-seg compact" style="align-self: flex-start;">
    {#each ALL_MODALITIES as key (key)}
      <button
        type="button"
        class="mode-seg-btn"
        class:active={modality === key}
        onclick={() => handleModalitySwitch(key)}
      >
        {PKPD_MODALITY_LABELS[key]}
      </button>
    {/each}
  </div>

  <!-- Interactive Sliders: fu_plasma & kpuu -->
  <div class="p9b-slider-grid">
    <div class="p9b-slider-row">
      <div class="p9b-slider-head">
        <label class="p9b-slider-label" for="p9b-fu-slider">Unbound Plasma Fraction (f<sub>u,p</sub>)</label>
        <span class="p9b-slider-val">{(fuPlasma * 100).toFixed(1)}% ({fuPlasma.toFixed(3)})</span>
      </div>
      <input
        id="p9b-fu-slider"
        class="p9b-range"
        type="range"
        min="0.002"
        max="1.0"
        step="0.002"
        bind:value={fuPlasma}
        oninput={scheduleSimulate}
      />
    </div>

    <div class="p9b-slider-row">
      <div class="p9b-slider-head">
        <label class="p9b-slider-label" for="p9b-kpuu-slider">Compartment Partition (K<sub>p,uu</sub>)</label>
        <span class="p9b-slider-val">{kpuu.toFixed(2)}×</span>
      </div>
      <input
        id="p9b-kpuu-slider"
        class="p9b-range"
        type="range"
        min="0.02"
        max="1.5"
        step="0.01"
        bind:value={kpuu}
        oninput={scheduleSimulate}
      />
    </div>
  </div>

  <!-- PPB / Compartment Mirage Alert Banner -->
  {#if simulation?.ppb_compartment_mirage}
    <div class="p9b-banner critical">
      <div class="p9b-banner-title">PPB / Compartment Mirage Detected</div>
      <div class="p9b-banner-body">
        Total plasma exposure exceeds potency, but unbound compartment trough
        ({fmtNum(simulation.cmin_unbound_compartment_nm, 2)} nM) collapses below target IC50
        (C<sub>min,u</sub>/IC50 = {fmtNum(simulation.cmin_u_over_cellular_ic50, 2)}×).
      </div>
    </div>
  {/if}

  <!-- KPI Strip -->
  {#if simulation}
    <div class="p9b-kpi-grid">
      <div class="p9b-kpi">
        <span class="p9b-kpi-label">Peak / Trough Hill RO</span>
        <span class="p9b-kpi-val {roTone(simulation.ro_trough_pct)}">
          {fmtNum(simulation.ro_peak_pct, 1)}% / {fmtNum(simulation.ro_trough_pct, 1)}%
        </span>
        <span class="p9b-kpi-sub">Cmin,u/IC50: {fmtNum(simulation.cmin_u_over_cellular_ic50, 2)}×</span>
      </div>

      <div class="p9b-kpi">
        <span class="p9b-kpi-label">Free NOAEL TI</span>
        <span class="p9b-kpi-val {tiTone(simulation.ti_free_noael)}">
          {simulation.ti_free_noael ? `${fmtNum(simulation.ti_free_noael, 1)}×` : '—'}
        </span>
        <span class="p9b-kpi-sub">Min TI: {simulation.ti_free_min ? `${fmtNum(simulation.ti_free_min, 1)}×` : '—'}</span>
      </div>

      <div class="p9b-kpi">
        <span class="p9b-kpi-label">Free hERG TI</span>
        <span class="p9b-kpi-val {tiTone(simulation.ti_free_herg)}">
          {simulation.ti_free_herg ? `${fmtNum(simulation.ti_free_herg, 1)}×` : '—'}
        </span>
        <span class="p9b-kpi-sub">Biochem→Cell shift: {fmtNum(simulation.biochemical_to_cellular_shift, 1)}×</span>
      </div>

      <div class="p9b-kpi">
        <span class="p9b-kpi-label">Eff. t½ / Accum.</span>
        <span class="p9b-kpi-val">
          {fmtNum(simulation.effective_half_life_hours, 1)}h
        </span>
        <span class="p9b-kpi-sub">R_acc: {fmtNum(simulation.accumulation_ratio, 2)}× · τ={fmtNum(simulation.dosing_interval_hours, 0)}h</span>
      </div>
    </div>
  {/if}

  <!-- Lightweight Inline SVG Curve (24-point unbound compartment conc vs cellular IC50) -->
  {#if chartGeometry}
    <div class="p9b-svg-wrap">
      <div class="p9b-svg-legend">
        <span>Steady-State Unbound Compartment Curve ({simulation?.curve.length ?? 0} pts over τ)</span>
        <div class="p9b-legend-items">
          <span class="p9b-legend-item">
            <span class="p9b-swatch" style="background: var(--accent);"></span>
            Unbound Compartment (nM)
          </span>
          <span class="p9b-legend-item">
            <span class="p9b-swatch dashed"></span>
            {modality === 'adc' ? 'Payload Free IC50' : 'Cellular IC50'} ({activeIc50} nM)
          </span>
        </div>
      </div>

      <svg class="p9b-svg" viewBox="0 0 {SVG_W} {SVG_H}" role="img" aria-label="PK/PD unbound compartment concentration curve">
        <!-- Horizontal grid lines -->
        <line x1={PAD.left} y1={PAD.top} x2={SVG_W - PAD.right} y2={PAD.top} stroke="var(--border-subtle)" stroke-width="1" />
        <line x1={PAD.left} y1={PAD.top + PLOT_H / 2} x2={SVG_W - PAD.right} y2={PAD.top + PLOT_H / 2} stroke="var(--border-subtle)" stroke-width="1" stroke-dasharray="2 3" />
        <line x1={PAD.left} y1={PAD.top + PLOT_H} x2={SVG_W - PAD.right} y2={PAD.top + PLOT_H} stroke="var(--border-subtle)" stroke-width="1" />

        <!-- Area fill under curve -->
        <path d={chartGeometry.areaPath} fill="var(--accent-soft)" opacity="0.55" />

        <!-- IC50 threshold dashed line -->
        {#if chartGeometry.ic50Y !== null}
          <line
            x1={PAD.left}
            y1={chartGeometry.ic50Y}
            x2={SVG_W - PAD.right}
            y2={chartGeometry.ic50Y}
            stroke="var(--warn)"
            stroke-width="1.5"
            stroke-dasharray="5 4"
          />
        {/if}

        <!-- Concentration curve -->
        <polyline
          fill="none"
          stroke="var(--accent)"
          stroke-width="2"
          stroke-linejoin="round"
          stroke-linecap="round"
          points={chartGeometry.polyline}
        />

        <!-- Peak & Trough markers -->
        <circle cx={chartGeometry.peakPoint.x} cy={chartGeometry.peakPoint.y} r="3" fill="var(--accent)" />
        <circle cx={chartGeometry.troughPoint.x} cy={chartGeometry.troughPoint.y} r="3" fill="var(--accent)" />

        <!-- Y-axis labels -->
        <text class="p9b-svg-axis-label" x={PAD.left - 6} y={PAD.top + 3} text-anchor="end">
          {chartGeometry.maxY.toFixed(1)}
        </text>
        <text class="p9b-svg-axis-label" x={PAD.left - 6} y={PAD.top + PLOT_H / 2 + 3} text-anchor="end">
          {chartGeometry.midY.toFixed(1)}
        </text>
        <text class="p9b-svg-axis-label" x={PAD.left - 6} y={PAD.top + PLOT_H + 3} text-anchor="end">
          0
        </text>

        <!-- X-axis labels -->
        <text class="p9b-svg-axis-label" x={PAD.left} y={SVG_H - 6} text-anchor="start">0h</text>
        <text class="p9b-svg-axis-label" x={PAD.left + PLOT_W / 2} y={SVG_H - 6} text-anchor="middle">
          {chartGeometry.midTime.toFixed(0)}h
        </text>
        <text class="p9b-svg-axis-label" x={SVG_W - PAD.right} y={SVG_H - 6} text-anchor="end">
          {chartGeometry.maxTime.toFixed(0)}h
        </text>
      </svg>
    </div>
  {/if}

  <!-- Additional Deterministic Alerts -->
  {#if simulation && simulation.alerts.length > 0}
    <div class="p9b-list">
      {#each simulation.alerts as alert (alert.code)}
        <div class="p9b-banner {alert.severity === 'critical' ? 'critical' : alert.severity === 'info' ? 'info' : ''}">
          <div class="p9b-banner-title">{alert.title}</div>
          <div class="p9b-banner-body">{alert.message}</div>
        </div>
      {/each}
    </div>
  {/if}

  <!-- Compact Parameter Form -->
  <div class="p9b-card">
    <div class="p9b-card-head">
      <span class="p9b-card-title">PK / Potency &amp; Safety Margin Inputs</span>
      <button type="button" class="btn sm" disabled={simulating} onclick={() => void runSimulation()}>
        Re-simulate
      </button>
    </div>

    <div class="p9b-form-grid">
      <div class="p9b-field">
        <label for="p9b-cmax">Cmax Total (nM)</label>
        <input id="p9b-cmax" class="mono" type="text" bind:value={cmaxTotalNm} onchange={scheduleSimulate} />
      </div>
      <div class="p9b-field">
        <label for="p9b-cmin">Cmin Total (nM)</label>
        <input id="p9b-cmin" class="mono" type="text" bind:value={cminTotalNm} onchange={scheduleSimulate} />
      </div>
      <div class="p9b-field">
        <label for="p9b-tau">Dosing Interval τ (h)</label>
        <input id="p9b-tau" class="mono" type="text" bind:value={dosingIntervalHours} onchange={scheduleSimulate} />
      </div>
      <div class="p9b-field">
        <label for="p9b-bio-ic50">Biochem IC50 (nM)</label>
        <input id="p9b-bio-ic50" class="mono" type="text" bind:value={biochemicalIc50Nm} onchange={scheduleSimulate} />
      </div>

      {#if modality === 'adc'}
        <div class="p9b-field">
          <label for="p9b-payload-ic50">Payload Free IC50 (nM)</label>
          <input id="p9b-payload-ic50" class="mono" type="text" bind:value={payloadFreeIc50Nm} onchange={scheduleSimulate} />
        </div>
        <div class="p9b-field">
          <label for="p9b-dar">DAR</label>
          <input id="p9b-dar" class="mono" type="text" bind:value={dar} onchange={scheduleSimulate} />
        </div>
        <div class="p9b-field">
          <label for="p9b-t12">Half-Life (h)</label>
          <input id="p9b-t12" class="mono" type="text" bind:value={halfLifeHours} onchange={scheduleSimulate} />
        </div>
      {:else if modality === 'monoclonal_antibody'}
        <div class="p9b-field">
          <label for="p9b-cell-ic50">Cellular IC50 (nM)</label>
          <input id="p9b-cell-ic50" class="mono" type="text" bind:value={cellularIc50Nm} onchange={scheduleSimulate} />
        </div>
        <div class="p9b-field">
          <label for="p9b-fcrn">FcRn Half-Life (d)</label>
          <input id="p9b-fcrn" class="mono" type="text" bind:value={fcrnHalfLifeDays} onchange={scheduleSimulate} />
        </div>
        <div class="p9b-field">
          <label for="p9b-tmdd">TMDD Threshold (nM)</label>
          <input id="p9b-tmdd" class="mono" type="text" placeholder="Optional" bind:value={tmddThresholdNm} onchange={scheduleSimulate} />
        </div>
      {:else if modality === 'oligonucleotide'}
        <div class="p9b-field">
          <label for="p9b-cell-ic50">Cellular IC50 (nM)</label>
          <input id="p9b-cell-ic50" class="mono" type="text" bind:value={cellularIc50Nm} onchange={scheduleSimulate} />
        </div>
        <div class="p9b-field">
          <label for="p9b-tissue-t12">Tissue Half-Life (d)</label>
          <input id="p9b-tissue-t12" class="mono" type="text" bind:value={tissueHalfLifeDays} onchange={scheduleSimulate} />
        </div>
        <div class="p9b-field">
          <label for="p9b-hep-ratio">Hepatic Uptake Ratio</label>
          <input id="p9b-hep-ratio" class="mono" type="text" bind:value={hepaticUptakeRatio} onchange={scheduleSimulate} />
        </div>
      {:else}
        <div class="p9b-field">
          <label for="p9b-cell-ic50">Cellular IC50 (nM)</label>
          <input id="p9b-cell-ic50" class="mono" type="text" bind:value={cellularIc50Nm} onchange={scheduleSimulate} />
        </div>
        <div class="p9b-field">
          <label for="p9b-t12">Half-Life (h)</label>
          <input id="p9b-t12" class="mono" type="text" bind:value={halfLifeHours} onchange={scheduleSimulate} />
        </div>
      {/if}

      <div class="p9b-field">
        <label for="p9b-hill">Hill Slope (n)</label>
        <input id="p9b-hill" class="mono" type="text" bind:value={hillN} onchange={scheduleSimulate} />
      </div>
      <div class="p9b-field">
        <label for="p9b-noael">Free NOAEL (nM)</label>
        <input id="p9b-noael" class="mono" type="text" placeholder="Optional" bind:value={freeNoaelNm} onchange={scheduleSimulate} />
      </div>
      {#if modality === 'small_molecule' || modality === 'adc'}
        <div class="p9b-field">
          <label for="p9b-herg">hERG IC50 (nM)</label>
          <input id="p9b-herg" class="mono" type="text" placeholder="Optional" bind:value={hergIc50Nm} onchange={scheduleSimulate} />
        </div>
      {/if}
    </div>
  </div>
</div>
