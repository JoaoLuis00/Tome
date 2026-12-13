import { request } from './api';
import type { ForensicsRiskTier, SafetyForensicsFlag } from './forensicsTypes';
import type { ReadoutAuditFlag } from './researchTypes';

// ============================================================================
// 1. Adversarial Stat & Multi-Endpoint Forensics
// ============================================================================

export type EndpointHierarchy =
  | 'primary'
  | 'co_primary'
  | 'key_secondary'
  | 'biomarker_subgroup';

export type EndpointType = 'binary' | 'time_to_event' | 'continuous';

export interface ReadoutEndpoint {
  id: string;
  readout_id: string;
  endpoint_name: string;
  hierarchy: EndpointHierarchy;
  endpoint_type: EndpointType;
  subgroup_label: string | null;
  higher_is_better: boolean;
  drug_n: number | null;
  drug_events: number | null;
  ctrl_n: number | null;
  ctrl_events: number | null;
  drug_censored: number | null;
  ctrl_censored: number | null;
  hazard_ratio: string | null;
  ci_low: string | null;
  ci_high: string | null;
  p_value: string | null;
  effect_size: string | null;
  standard_error: string | null;
  alpha_threshold: string | null;
  planned_phase3_n: number | null;
  planned_phase3_alpha: string | null;
  notes: string;
}

export interface StoredReadoutEndpoint extends ReadoutEndpoint {
  nct_id: string;
  program_id: string | null;
  created_at: string;
  updated_at: string;
}

export interface UpsertReadoutEndpointPayload {
  id?: string;
  readout_id?: string;
  program_id?: string | null;
  endpoint_name: string;
  hierarchy: EndpointHierarchy;
  endpoint_type: EndpointType;
  subgroup_label?: string | null;
  higher_is_better?: boolean;
  drug_n?: number | null;
  drug_events?: number | null;
  ctrl_n?: number | null;
  ctrl_events?: number | null;
  drug_censored?: number | null;
  ctrl_censored?: number | null;
  hazard_ratio?: string | null;
  ci_low?: string | null;
  ci_high?: string | null;
  p_value?: string | null;
  effect_size?: string | null;
  standard_error?: string | null;
  alpha_threshold?: string | null;
  planned_phase3_n?: number | null;
  planned_phase3_alpha?: string | null;
  notes?: string;
}

export interface FragilityResult {
  fragility_index: number;
  fragility_quotient: string;
  baseline_p_value: string;
  perturbed_p_value: string;
  total_n: number;
  unstable_signal: boolean;
  exceeds_censored_flag: boolean;
  note: string;
}

export interface CensoringScenario {
  excess_event_assumption_pct: string;
  imputed_drug_events: number;
  adjusted_p_value: string;
  adjusted_hazard_ratio: string | null;
  significance_broken: boolean;
}

export interface CensoringTippingPointCell {
  drug_assumption_pct: string;
  ctrl_assumption_pct: string;
  imputed_drug_events: number;
  imputed_ctrl_events: number;
  adjusted_p_value: string;
  adjusted_hazard_ratio: string | null;
  significance_broken: boolean;
}

export interface CensoringTippingPoint {
  drug_censored: number;
  ctrl_censored: number;
  differential_censored: number;
  excess_scenarios: CensoringScenario[];
  grid: CensoringTippingPointCell[];
  tipping_point_reached: boolean;
  min_breaking_excess_pct: string | null;
  note: string;
}

export interface WinnersCurseShrinkage {
  effect_metric: string;
  observed_effect_size: string;
  debiased_effect_size: string;
  shrinkage_factor: string;
  observed_z_score: string;
  true_required_phase3_n_80: number;
  true_required_phase3_n_90: number;
  planned_phase3_n: number | null;
  implied_phase3_power: string | null;
  underpowered_phase3_flag: boolean;
  note: string;
}

export interface StatForensicsReport {
  endpoint_id: string;
  readout_id: string;
  endpoint_name: string;
  hierarchy: EndpointHierarchy;
  endpoint_type: EndpointType;
  subgroup_label: string | null;
  fragility: FragilityResult | null;
  censoring_tipping_point: CensoringTippingPoint | null;
  winners_curse: WinnersCurseShrinkage | null;
  flags: ReadoutAuditFlag[];
  overall_risk_grade: string;
}

export interface TrialStatForensicsResponse {
  nct_id: string;
  endpoint_count: number;
  reports: StatForensicsReport[];
}

// ============================================================================
// 2. Exposure-Normalized Safety Maturity & Organ-Origin Deconvolution
// ============================================================================

export type ExpressionLevel = 'none' | 'low' | 'medium' | 'high';

export type AeOriginTag =
  | 'on_target_class_ceiling'
  | 'off_target_chemical_liability'
  | 'indeterminate';

export interface ExposureNormalizedTolerability {
  arm_name: string;
  started_n: number;
  median_follow_up_months: string;
  patient_years_exposure: string;
  dose_reductions_n: number;
  dose_interruptions_n: number;
  ae_discontinuations_n: number;
  non_pd_consent_withdrawals_n: number;
  total_tolerability_events: number;
  events_per_patient_year: string;
  discontinuation_plus_withdrawal_per_py: string;
  raw_composite_rate_pct: string;
  risk_tier: ForensicsRiskTier;
  summary: string;
}

export interface DrugClassOnsetBenchmark {
  drug_class: string;
  sentinel_toxicity: string;
  median_time_to_onset_months: string;
  recommended_maturity_months: string;
}

export interface FollowUpMaturityAssessment {
  drug_class: string;
  sentinel_toxicity: string;
  observed_median_follow_up_months: string;
  benchmark_onset_months: string;
  recommended_maturity_months: string;
  maturity_ratio: string;
  is_immature: boolean;
  flag: SafetyForensicsFlag | null;
  summary: string;
}

export interface NormalTissueExpression {
  gene_symbol: string;
  organ: string;
  tissue_name: string;
  rna_tpm: string | null;
  protein_level: ExpressionLevel | null;
  source: string;
}

export interface AeOrganDeconvolution {
  ae_term: string;
  mapped_organs: string[];
  matched_tissues: NormalTissueExpression[];
  matched_knockout_phenotypes: string[];
  origin_tag: AeOriginTag;
  rationale: string;
}

export interface TrialSafetyMaturityResponse {
  nct_id: string;
  drug_class: string | null;
  target_gene: string | null;
  effective_median_follow_up_months: string | null;
  arm_count: number;
  exposure_normalized: ExposureNormalizedTolerability[];
  maturity_assessments: FollowUpMaturityAssessment[];
  available_class_benchmarks: DrugClassOnsetBenchmark[];
  normal_tissue_expression: NormalTissueExpression[];
  ae_organ_deconvolutions: AeOrganDeconvolution[];
}

export interface SafetyMaturityParams {
  drug_class?: string;
  target_gene?: string;
  median_follow_up_months?: string;
  ae_terms?: string;
}

// ============================================================================
// 3. Head-to-Head Competitive Matrix & Cross-Trial De-Biaser
// ============================================================================

export type AssessmentMethod = 'inv' | 'bicr' | 'mixed' | 'unknown';
export type StudyDesignType =
  | 'single_arm'
  | 'randomized_open_label'
  | 'randomized_double_blind'
  | 'unknown';
export type GeographyMix =
  | 'global'
  | 'us_eu_majority'
  | 'asia_majority'
  | 'single_region'
  | 'unknown';
export type TherapeuticAreaWeighting = 'oncology' | 'immunology' | 'cns_general';
export type ConfounderTilt = 'favors_candidate' | 'neutral' | 'favors_comparator';

export interface TrialBaselineVector {
  median_prior_lines: string | null;
  ecog_0_pct: string | null;
  liver_mets_pct: string | null;
  brain_mets_pct: string | null;
  biologic_naive_pct: string | null;
  baseline_severity_score: string | null;
  assessment_method: AssessmentMethod;
  study_design: StudyDesignType;
  geography_mix: GeographyMix;
  biomarker_cutoff: string | null;
}

export interface CompetitiveProgramEntry {
  program_name: string;
  sponsor: string;
  trial_name: string;
  phase: string;
  is_candidate: boolean;
  endpoint_name: string;
  efficacy_value: string;
  efficacy_unit: string;
  higher_is_better: boolean;
  sample_size_n: number;
  grade3_plus_ae_pct: string | null;
  ae_discontinuation_pct: string | null;
  dosing_schedule: string;
  dosing_convenience_score: string | null;
  estimated_launch_year: number | null;
  baseline: TrialBaselineVector;
}

export interface CompetitiveMatrixSet {
  id: string;
  name: string;
  target_or_indication: string;
  therapeutic_area: TherapeuticAreaWeighting;
  entries: CompetitiveProgramEntry[];
  created_at: string;
  updated_at: string;
}

export interface UpsertCompetitiveMatrixPayload {
  id?: string;
  name: string;
  target_or_indication?: string;
  therapeutic_area?: TherapeuticAreaWeighting;
  entries: CompetitiveProgramEntry[];
}

export interface ConfounderLedgerItem {
  dimension: string;
  candidate_value: string;
  comparator_value: string;
  weight: string;
  tilt: ConfounderTilt;
  estimated_bias_pts: string;
  rationale: string;
}

export interface TranslationHaircut {
  label: string;
  low_pts: string;
  mid_pts: string;
  high_pts: string;
  rationale: string;
}

export interface DebiasedComparisonResult {
  candidate_name: string;
  comparator_name: string;
  therapeutic_area: TherapeuticAreaWeighting;
  endpoint_name: string;
  candidate_headline_efficacy: string;
  comparator_headline_efficacy: string;
  headline_delta: string;
  debiased_delta_low: string;
  debiased_delta_mid: string;
  debiased_delta_high: string;
  cherry_pick_index: string;
  overall_tilt: ConfounderTilt;
  confounder_ledger: ConfounderLedgerItem[];
  applied_haircuts: TranslationHaircut[];
  advantage_survives_debiasing: boolean;
  verdict: string;
}

export interface CompetitiveMatrixRow {
  program_name: string;
  sponsor: string;
  trial_name: string;
  phase: string;
  is_candidate: boolean;
  endpoint_name: string;
  efficacy_value: string;
  efficacy_unit: string;
  sample_size_n: number;
  grade3_plus_ae_pct: string | null;
  ae_discontinuation_pct: string | null;
  dosing_schedule: string;
  dosing_convenience_score: string;
  estimated_launch_year: number | null;
  study_design: StudyDesignType;
  assessment_method: AssessmentMethod;
}

export interface CompetitiveMatrixReport {
  therapeutic_area: TherapeuticAreaWeighting;
  candidate_name: string;
  matrix_rows: CompetitiveMatrixRow[];
  pairwise_comparisons: DebiasedComparisonResult[];
  summary: string;
}

// ============================================================================
// 4. Commercial Model, IP/LOE Cliff, Decimal rNPV & Regulatory Compression
// ============================================================================

export type RampCurve = 's_curve' | 'linear';
export type ExclusivityType = 'nce' | 'biologic_12yr' | 'orphan_7yr' | 'pediatric_6mo';
export type FdaReviewDivision =
  | 'oncology'
  | 'neurology'
  | 'rare_disease'
  | 'cardio_renal'
  | 'immunology'
  | 'infectious';
export type ExpeditedDesignation = 'btd' | 'rmat' | 'orphan' | 'rpdd' | 'fast_track';

export interface RoyaltyTier {
  up_to_sales_usd: string | null;
  rate_pct: string;
}

export interface AnnualRdSpend {
  year: number;
  spend_usd: string;
}

export interface CommercialModel {
  launch_year: number;
  peak_sales_usd: string;
  years_to_peak: number;
  loe_year: number;
  post_loe_erosion_pct: string;
  operating_margin_pct: string;
  wacc_pct: string;
  tax_rate_pct: string;
  ownership_pct: string;
  royalty_tiers: RoyaltyTier[];
  rd_spend_schedule: AnnualRdSpend[];
  pos_pct: string;
  ramp_curve: RampCurve;
}

export interface IpExclusivityProfile {
  earliest_patent_expiry: string | null;
  latest_composition_expiry: string | null;
  fda_exclusivity_end: string | null;
  exclusivity_type: ExclusivityType | null;
  orange_purple_book_source: string | null;
}

export interface YearlyCashFlow {
  year: number;
  gross_sales_usd: string;
  royalty_expense_usd: string;
  operating_profit_usd: string;
  tax_usd: string;
  nopat_usd: string;
  rd_spend_usd: string;
  unrisked_fcf_usd: string;
  discount_factor: string;
  pv_unrisked_fcf_usd: string;
  pv_commercial_cf_usd: string;
  pv_rd_cost_usd: string;
  is_post_loe: boolean;
}

export interface RnpvValuation {
  valuation_year: number;
  unrisked_npv: string;
  risk_adjusted_npv: string;
  pv_rd_costs: string;
  effective_loe_year: number;
  yearly_cash_flows: YearlyCashFlow[];
  sensitivity_wacc_low: string;
  sensitivity_wacc_high: string;
}

export interface FdaDivisionPrecedent {
  drug_name: string;
  indication: string;
  division: FdaReviewDivision;
  approval_year: number;
  single_arm: boolean;
  enrollment_n: number;
  surrogate_endpoint: string;
  expedited_designations: ExpeditedDesignation[];
  notes: string;
}

export interface RegulatoryCompressionInput {
  division: FdaReviewDivision;
  trial_phase: string;
  single_arm: boolean;
  enrollment_n: number;
  surrogate_endpoint: string | null;
  expedited_designations: ExpeditedDesignation[];
  enterprise_value_usd: string | null;
  prv_estimated_value_usd: string | null;
  projected_approval_date: string | null;
  rpdd_granted_before_sunset: boolean | null;
}

export interface RegulatoryCompressionReport {
  stealth_registrational_score: number;
  matched_precedents: FdaDivisionPrecedent[];
  prv_eligible: boolean;
  prv_estimated_value_usd: string | null;
  prv_to_ev_ratio: string | null;
  prv_floor_flag: boolean;
  rpdd_sunset_warning: string | null;
  rationale: string[];
}

export interface ProgramCommercialIpResponse {
  program_id: string;
  commercial_model: CommercialModel | null;
  ip_profile: IpExclusivityProfile | null;
  updated_at: string | null;
}

export interface PutProgramCommercialIpPayload {
  commercial_model?: CommercialModel | null;
  ip_profile?: IpExclusivityProfile | null;
}

export interface PostRnpvRegulatoryPayload {
  commercial_model?: CommercialModel | null;
  ip_profile?: IpExclusivityProfile | null;
  valuation_year?: number | null;
  regulatory_input?: RegulatoryCompressionInput | null;
}

export interface ProgramRnpvRegulatoryResponse {
  program_id: string;
  used_default_model: boolean;
  rnpv: RnpvValuation;
  regulatory: RegulatoryCompressionReport | null;
}

// ============================================================================
// API Client
// ============================================================================

export const phase9aApi = {
  // 1. Stat Forensics
  listTrialEndpoints: (nctId: string) =>
    request<StoredReadoutEndpoint[]>(
      `/api/research/trials/${encodeURIComponent(nctId)}/endpoints`,
    ),

  upsertTrialEndpoint: (nctId: string, payload: UpsertReadoutEndpointPayload) =>
    request<StoredReadoutEndpoint>(
      `/api/research/trials/${encodeURIComponent(nctId)}/endpoints`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),

  deleteTrialEndpoint: (nctId: string, endpointId: string) =>
    request<void>(
      `/api/research/trials/${encodeURIComponent(nctId)}/endpoints/${encodeURIComponent(endpointId)}`,
      { method: 'DELETE' },
    ),

  getTrialStatForensics: (nctId: string) =>
    request<TrialStatForensicsResponse>(
      `/api/research/trials/${encodeURIComponent(nctId)}/stat-forensics`,
    ),

  // 2. Safety Maturity & Organ-Origin Deconvolution
  getTrialSafetyMaturity: (nctId: string, params?: SafetyMaturityParams) => {
    const qs = new URLSearchParams();
    if (params?.drug_class?.trim()) qs.set('drug_class', params.drug_class.trim());
    if (params?.target_gene?.trim()) qs.set('target_gene', params.target_gene.trim());
    if (params?.median_follow_up_months?.trim()) {
      qs.set('median_follow_up_months', params.median_follow_up_months.trim());
    }
    if (params?.ae_terms?.trim()) qs.set('ae_terms', params.ae_terms.trim());
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<TrialSafetyMaturityResponse>(
      `/api/research/trials/${encodeURIComponent(nctId)}/safety-maturity${suffix}`,
    );
  },

  // 3. Competitive Matrix & Cross-Trial De-Biaser
  listCompetitiveMatrices: () =>
    request<CompetitiveMatrixSet[]>('/api/research/competitive-matrices'),

  upsertCompetitiveMatrix: (payload: UpsertCompetitiveMatrixPayload) =>
    request<CompetitiveMatrixSet>('/api/research/competitive-matrices', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  deleteCompetitiveMatrix: (id: string) =>
    request<void>(`/api/research/competitive-matrices/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  compareCompetitiveMatrixInline: (payload: {
    therapeutic_area?: TherapeuticAreaWeighting;
    entries: CompetitiveProgramEntry[];
  }) =>
    request<CompetitiveMatrixReport>('/api/research/competitive-matrices/compare', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  compareSavedCompetitiveMatrix: (id: string) =>
    request<CompetitiveMatrixReport>(
      `/api/research/competitive-matrices/${encodeURIComponent(id)}/compare`,
    ),

  // 4. Commercial Model, IP/LOE, rNPV & Regulatory Compression
  getProgramCommercialIp: (programId: string) =>
    request<ProgramCommercialIpResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/commercial-ip`,
    ),

  putProgramCommercialIp: (programId: string, payload: PutProgramCommercialIpPayload) =>
    request<ProgramCommercialIpResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/commercial-ip`,
      {
        method: 'PUT',
        body: JSON.stringify(payload),
      },
    ),

  getProgramRnpvRegulatory: (programId: string) =>
    request<ProgramRnpvRegulatoryResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/rnpv-regulatory`,
    ),

  postProgramRnpvRegulatory: (programId: string, payload: PostRnpvRegulatoryPayload) =>
    request<ProgramRnpvRegulatoryResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/rnpv-regulatory`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),
};
