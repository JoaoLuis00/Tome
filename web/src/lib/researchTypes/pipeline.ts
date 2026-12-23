import type { Asset } from '../types';
import type { PosCalibration, TherapeuticArea, TranslationalScoreSummary } from './clinicalEvidence';
import type { ProgramTargetBadge } from './targetBiology';

export type DrugModality =
  | 'small_molecule'
  | 'antibody'
  | 'adc'
  | 'bispecific'
  | 'degrader'
  | 'radioligand'
  | 'mrna'
  | 'gene_therapy'
  | 'gene_editing'
  | 'cell_therapy'
  | 'peptide'
  | 'rnai'
  | 'aso'
  | 'other';

export type ProgramStage =
  | 'preclinical'
  | 'phase1'
  | 'phase1_2'
  | 'phase2'
  | 'phase2_3'
  | 'phase3'
  | 'filed'
  | 'approved'
  | 'discontinued';

export type DatePrecision = 'exact' | 'month' | 'quarter' | 'half' | 'year';

export type CatalystType =
  | 'pdufa'
  | 'ad_com'
  | 'phase1_readout'
  | 'phase2_readout'
  | 'phase3_readout'
  | 'ind_filing'
  | 'nda_bla_filing'
  | 'conference'
  | 'earnings'
  | 'financing'
  | 'other';

export type CatalystImpact = 'binary' | 'high' | 'medium' | 'low';

export type CatalystOutcome = 'upcoming' | 'hit' | 'mixed' | 'miss' | 'delayed' | 'cancelled';

export interface DrugProgram {
  id: string;
  asset_id: string;
  name: string;
  modality: DrugModality;
  mechanism_of_action: string;
  indication: string;
  therapeutic_area?: TherapeuticArea | null;
  stage: ProgramStage;
  is_lead: boolean;
  partner_name?: string | null;
  peak_sales_usd?: string | null;
  probability_of_success?: string | null;
  ownership_pct?: string | null;
  peak_sales_multiple?: string | null;
  source: string;
  external_id?: string | null;
  notes: string;
  position: number;
  targets?: ProgramTargetBadge[];
  translational_summary?: TranslationalScoreSummary | null;
  fda_label_count?: number;
  boxed_warning_count?: number;
  created_at: string;
  updated_at: string;
}

export interface ProgramValuation {
  program_id: string;
  included_in_total: boolean;
  effective_ownership_pct?: string | null;
  effective_multiple?: string | null;
  risk_adjusted_peak_sales_usd?: string | null;
  estimated_value_usd?: string | null;
  evidence_pos_pct?: string | null;
  evidence_risk_adjusted_peak_sales_usd?: string | null;
  evidence_estimated_value_usd?: string | null;
  pos_calibration?: PosCalibration | null;
}

export interface PipelineValuationSummary {
  active_program_count: number;
  valued_program_count: number;
  lead_stage?: ProgramStage | null;
  total_risk_adjusted_peak_sales_usd?: string | null;
  total_pipeline_value_usd?: string | null;
  evidence_total_risk_adjusted_peak_sales_usd?: string | null;
  evidence_total_pipeline_value_usd?: string | null;
  enterprise_value_usd?: string | null;
  pipeline_to_ev_ratio?: string | null;
  evidence_pipeline_to_ev_ratio?: string | null;
  programs: ProgramValuation[];
}

export interface AssetProgramsResponse {
  asset_id: string;
  programs: DrugProgram[];
  valuation: PipelineValuationSummary;
}

export interface TrialArmGroup {
  label: string;
  arm_type?: string | null;
  description?: string | null;
  intervention_names: string[];
}

export interface TrialOutcome {
  measure: string;
  time_frame?: string | null;
  description?: string | null;
}

export type EndpointHardness =
  | 'hard_clinical'
  | 'validated_surrogate'
  | 'exploratory_biomarker'
  | 'safety_pk'
  | 'unknown';

export interface TrialProtocolDetails {
  acronym?: string | null;
  sponsor?: string | null;
  sponsor_class?: string | null;
  collaborators: string[];
  study_type?: string | null;
  allocation?: string | null;
  intervention_model?: string | null;
  masking?: string | null;
  masked_roles: string[];
  primary_purpose?: string | null;
  enrollment_type?: string | null;
  start_date?: string | null;
  last_update_post_date?: string | null;
  why_stopped?: string | null;
  has_results: boolean;
  site_count?: number | null;
  countries: string[];
  arm_groups: TrialArmGroup[];
  primary_outcomes: TrialOutcome[];
  secondary_outcomes: TrialOutcome[];
  eligibility_sex?: string | null;
  eligibility_min_age?: string | null;
  eligibility_max_age?: string | null;
  healthy_volunteers?: boolean | null;
  eligibility_criteria?: string | null;
  has_dmc?: boolean | null;
  recruiting_site_count?: number | null;
  us_eu_site_share_pct?: string | null;
  intervention_descriptions?: string[];
}

export interface TrialRigorDimension {
  key: string;
  label: string;
  score: string;
  max_score: string;
  detail: string;
}

export interface TrialRigorScore {
  total: string;
  grade: string;
  endpoint_hardness: EndpointHardness;
  endpoint_hardness_is_override: boolean;
  flags: string[];
  dimensions: TrialRigorDimension[];
}

export type TrialAmendmentKind =
  | 'status_changed'
  | 'primary_completion_changed'
  | 'enrollment_changed'
  | 'primary_endpoint_changed'
  | 'arms_changed'
  | 'results_posted'
  | 'why_stopped_added'
  | 'eligibility_changed'
  | 'outcome_timeframe_changed'
  | 'site_footprint_shrunk'
  | 'secondary_outcome_changed';

export type TrialAmendmentSeverity = 'info' | 'warning' | 'critical';

export interface TrialAmendment {
  kind: TrialAmendmentKind;
  field: string;
  old_value?: string | null;
  new_value?: string | null;
  severity: TrialAmendmentSeverity;
  summary: string;
}

export interface TrialRevision {
  id: string;
  trial_id: string;
  nct_id: string;
  detected_at: string;
  summary: string;
  amendments: TrialAmendment[];
}

export interface ClinicalTrial {
  id: string;
  asset_id: string;
  program_id?: string | null;
  nct_id: string;
  brief_title: string;
  phase: string;
  overall_status: string;
  conditions: string[];
  interventions: string[];
  enrollment?: number | null;
  primary_completion_date?: string | null;
  primary_completion_precision?: DatePrecision | null;
  completion_date?: string | null;
  prev_status?: string | null;
  prev_primary_completion_date?: string | null;
  protocol?: TrialProtocolDetails | null;
  endpoint_hardness_override?: EndpointHardness | null;
  rigor?: TrialRigorScore | null;
  revision_count?: number;
  readout_count?: number;
  source: string;
  external_id?: string | null;
  last_synced_at?: string | null;
  notes: string;
  created_at: string;
  updated_at: string;
}

export interface ClinicalTrialSearchHit {
  nct_id: string;
  brief_title: string;
  sponsor: string;
  phase: string;
  overall_status: string;
  conditions: string[];
  interventions: string[];
  enrollment?: number | null;
  primary_completion_date?: string | null;
  primary_completion_precision?: DatePrecision | null;
  completion_date?: string | null;
  protocol?: TrialProtocolDetails | null;
}

export interface TrialDiff {
  trial_id: string;
  nct_id: string;
  status_changed: boolean;
  old_status?: string | null;
  new_status: string;
  primary_completion_changed: boolean;
  old_primary_completion_date?: string | null;
  new_primary_completion_date?: string | null;
  amendments?: TrialAmendment[];
}

export interface LandscapeQuery {
  condition: string;
  terms: string;
  statuses: string[];
  phases: string[];
  limit: number;
}

export type StopReasonCategory =
  | 'efficacy_futility'
  | 'safety_toxicity'
  | 'enrollment_operational'
  | 'business_strategic'
  | 'other';

export interface StopReasonCount {
  category: StopReasonCategory;
  label: string;
  count: number;
}

export interface PhaseCount {
  phase: string;
  count: number;
}

export interface LandscapeSummary {
  total_hits: number;
  active_count: number;
  completed_count: number;
  graveyard_count: number;
  industry_count: number;
  with_results_count: number;
  earliest_active_completion?: string | null;
  by_phase: PhaseCount[];
  stop_reasons: StopReasonCount[];
}

export interface ProgramLandscapeResponse {
  query: LandscapeQuery;
  summary: LandscapeSummary;
  active_rivals: ClinicalTrialSearchHit[];
  graveyard: ClinicalTrialSearchHit[];
  completed: ClinicalTrialSearchHit[];
}

export interface TrialsSyncResponse {
  asset_id: string;
  synced: number;
  changed: number;
  errors: string[];
  diffs: TrialDiff[];
  trials: ClinicalTrial[];
}

export interface Catalyst {
  id: string;
  asset_id: string;
  program_id?: string | null;
  trial_id?: string | null;
  title: string;
  catalyst_type: CatalystType;
  date_precision: DatePrecision;
  target_date: string;
  date_label: string;
  impact: CatalystImpact;
  outcome: CatalystOutcome;
  outcome_notes: string;
  source: string;
  external_id?: string | null;
  notes: string;
  created_at: string;
  updated_at: string;
}

export interface AssetCatalystRow extends Catalyst {
  program_name?: string | null;
  trial_nct_id?: string | null;
  days_until: number;
}

export interface CrossPortfolioCatalystRow {
  catalyst: Catalyst;
  asset: Asset;
  is_held: boolean;
  is_watchlisted: boolean;
  program_name?: string | null;
  trial_nct_id?: string | null;
  days_until: number;
}
