import type { ProgramStage } from './pipeline';

// ---- Phase 7C: Statistical Readout Auditor, Translational Matrix, openFDA & Evidence PoS ----

export type TherapeuticArea =
  | 'oncology'
  | 'neurology_cns'
  | 'immunology'
  | 'rare_disease'
  | 'cardiometabolic'
  | 'infectious_disease'
  | 'ophthalmology'
  | 'hematology'
  | 'other';

export const THERAPEUTIC_AREA_LABELS: Record<TherapeuticArea, string> = {
  oncology: 'Oncology',
  neurology_cns: 'Neurology / CNS',
  immunology: 'Immunology',
  rare_disease: 'Rare Disease',
  cardiometabolic: 'Cardiometabolic',
  infectious_disease: 'Infectious Disease',
  ophthalmology: 'Ophthalmology',
  hematology: 'Hematology',
  other: 'Other / All-Indication',
};

export const PROGRAM_STAGE_LABELS: Record<ProgramStage, string> = {
  preclinical: 'Preclinical',
  phase1: 'Phase 1',
  phase1_2: 'Phase 1/2',
  phase2: 'Phase 2',
  phase2_3: 'Phase 2/3',
  phase3: 'Phase 3',
  filed: 'Filed (NDA/BLA)',
  approved: 'Approved',
  discontinued: 'Discontinued',
};

export type ReadoutSource =
  | 'ctgov_results'
  | 'press_release'
  | 'conference_poster'
  | 'publication'
  | 'manual';

export type ReadoutEndpointType = 'binary' | 'continuous' | 'time_to_event' | 'other';

export type ReadoutAnalysisPopulation =
  | 'itt'
  | 'mitt'
  | 'per_protocol'
  | 'post_hoc_subgroup'
  | 'unknown';

export interface ReadoutArmResult {
  arm_name: string;
  is_control: boolean;
  enrolled_n?: number | null;
  analyzed_n?: number | null;
  discontinued_n?: number | null;
  responder_n?: number | null;
  response_rate_pct?: string | null;
  mean_change?: string | null;
  sd?: string | null;
  median_tte_months?: string | null;
  sae_rate_pct?: string | null;
  ae_discontinuation_pct?: string | null;
}

export type ReadoutFlagSeverity = 'critical' | 'warning' | 'info';

export interface ReadoutAuditFlag {
  code: string;
  severity: ReadoutFlagSeverity;
  title: string;
  detail: string;
}

export interface StatisticalPowerEstimate {
  method: string;
  treatment_n: number;
  control_n: number;
  observed_effect: string;
  estimated_power_pct?: string | null;
  mde_at_80_power?: string | null;
  recomputed_p_value?: string | null;
  note: string;
}

export interface ReadoutAuditReport {
  credibility_score: string;
  grade: string;
  statistical_verdict: string;
  max_dropout_pct?: string | null;
  dropout_imbalance_pp?: string | null;
  power_estimate?: StatisticalPowerEstimate | null;
  flags: ReadoutAuditFlag[];
}

export interface TrialReadout {
  id: string;
  trial_id: string;
  asset_id: string;
  program_id?: string | null;
  title: string;
  readout_date?: string | null;
  source: ReadoutSource;
  source_url?: string | null;
  is_interim: boolean;
  primary_endpoint_name: string;
  endpoint_type: ReadoutEndpointType;
  analysis_population: ReadoutAnalysisPopulation;
  effect_size_label: string;
  hazard_ratio?: string | null;
  ci_lower?: string | null;
  ci_upper?: string | null;
  p_value?: string | null;
  p_value_is_nominal: boolean;
  alpha_threshold?: string | null;
  multiplicity_adjusted: boolean;
  primary_endpoint_met?: boolean | null;
  arms: ReadoutArmResult[];
  raw_notes: string;
  created_at: string;
  updated_at: string;
  audit: ReadoutAuditReport;
}

export interface TrialReadoutsResponse {
  trial_id: string;
  readouts: TrialReadout[];
}

export interface ImportCtGovReadoutsResponse {
  trial_id: string;
  imported: number;
  readouts: TrialReadout[];
}

export type TranslationalPillarKey =
  | 'species_homology'
  | 'pk_pd_engagement'
  | 'biomarker_bridge'
  | 'human_genetics'
  | 'safety_margin';

export interface TranslationalAssessment {
  program_id: string;
  asset_id: string;
  species_homology_score?: number | null;
  species_homology_notes: string;
  pk_pd_engagement_score?: number | null;
  pk_pd_engagement_notes: string;
  biomarker_bridge_score?: number | null;
  biomarker_bridge_notes: string;
  human_genetics_score?: number | null;
  human_genetics_notes: string;
  safety_margin_score?: number | null;
  safety_margin_notes: string;
  updated_at: string;
}

export interface TranslationalPillarDetail {
  key: TranslationalPillarKey;
  label: string;
  score?: number | null;
  max_score: number;
  weight_pct: number;
  is_auto_suggested: boolean;
  notes: string;
}

export interface TranslationalScoreSummary {
  total_score?: string | null;
  grade?: string | null;
  assessed_pillars: number;
  pillars: TranslationalPillarDetail[];
  flags: string[];
}

export interface ProgramTranslationalResponse {
  program_id: string;
  assessment: TranslationalAssessment | null;
  summary: TranslationalScoreSummary;
}

export interface OpenFdaSearchHit {
  set_id: string;
  brand_name: string;
  generic_name: string;
  manufacturer?: string | null;
  application_number?: string | null;
  pharm_class: string[];
  route: string[];
  indications_and_usage?: string | null;
  boxed_warning?: string | null;
  has_boxed_warning: boolean;
  warnings_and_cautions?: string | null;
  adverse_reactions_summary?: string | null;
  effective_time?: string | null;
}

export interface FdaDrugLabel extends OpenFdaSearchHit {
  id: string;
  program_id: string;
  asset_id: string;
  is_soc_benchmark: boolean;
  notes: string;
  fetched_at: string;
  created_at: string;
  updated_at: string;
}

export interface OpenFdaSearchResponse {
  query: string;
  hits: OpenFdaSearchHit[];
}

export interface ProgramFdaLabelsResponse {
  program_id: string;
  labels: FdaDrugLabel[];
}

export interface PosAdjustment {
  source: string;
  label: string;
  delta_pp: string;
  rationale: string;
}

export interface PosCalibration {
  therapeutic_area: TherapeuticArea;
  therapeutic_area_inferred: boolean;
  stage: ProgramStage;
  base_rate_pct: string;
  evidence_pos_pct: string;
  manual_pos_pct?: string | null;
  delta_vs_manual_pp?: string | null;
  confidence: string;
  evidence_streams_count: number;
  adjustments: PosAdjustment[];
}
