import type { DrugModality } from './researchTypes';

export type FinancingTrapFlag =
  | 'pre_catalyst_dilution_cliff'
  | 'fake_below_cash_mirage'
  | 'multi_asset_attribution_ambiguity';

export type MispricingSignal = 'free_option_moa' | 'silent_smart_money_accumulation';

export const FINANCING_TRAP_LABELS: Record<FinancingTrapFlag, string> = {
  pre_catalyst_dilution_cliff: 'Pre-catalyst dilution cliff',
  fake_below_cash_mirage: 'Below-cash burn mirage',
  multi_asset_attribution_ambiguity: 'Multi-asset EV attribution',
};

export const MISPRICING_SIGNAL_LABELS: Record<MispricingSignal, string> = {
  free_option_moa: 'Free option MoA',
  silent_smart_money_accumulation: 'Smart money accumulation',
};

export interface BinaryRiskSettings {
  post_miss_cash_haircut_pct: string;
  fractional_kelly: string;
  max_binary_loss_pct: string;
}

export interface ImpliedMoaValuation {
  bear_implied_pos_pct?: string | null;
  base_implied_pos_pct?: string | null;
  bull_implied_pos_pct?: string | null;
  implied_peak_sales_usd?: string | null;
  evidence_pos_pct?: string | null;
  pos_edge_pp?: string | null;
  lead_rnpv_share_pct?: string | null;
  multi_asset_ambiguity?: boolean;
  projected_pre_catalyst_burn_usd?: string | null;
  effective_runway_months?: string | null;
  slippage_days_applied?: number;
  financing_flags?: FinancingTrapFlag[];
}

export interface CatalystPayoffProfile {
  catalyst_id: string;
  program_id?: string | null;
  program_name?: string | null;
  hit_ev_usd?: string | null;
  miss_floor_ev_usd?: string | null;
  hit_upside_pct?: string | null;
  miss_downside_pct?: string | null;
  expected_value_pct?: string | null;
  up_down_skew?: string | null;
  raw_kelly_pct?: string | null;
  recommended_max_weight_pct?: string | null;
  dilution_adjusted?: boolean;
  financing_flags?: FinancingTrapFlag[];
}

export interface AssetCatalystRiskResponse {
  asset_id: string;
  settings: BinaryRiskSettings;
  implied_valuation: ImpliedMoaValuation | null;
  catalyst_payoffs: CatalystPayoffProfile[];
  mispricing_signals: MispricingSignal[];
  smart_money_filing_age_days?: number | null;
}

export interface MoaExposureBucket {
  key: string;
  label: string;
  nav_usd: string;
  nav_pct: string;
  asset_ids: string[];
  tickers?: string[];
}

export interface CatalystWindowEvent {
  catalyst_id: string;
  asset_id: string;
  ticker: string;
  title: string;
  target_date?: string;
  days_until?: number;
  is_rival_indirect?: boolean;
  shared_targets?: string[];
  nav_at_risk_pct?: string;
}

export interface CatalystWindowBucket {
  direct_nav_pct: string;
  indirect_rival_nav_pct: string;
  total_nav_pct?: string;
  events?: CatalystWindowEvent[];
}

export interface MoaOverlapPair {
  asset_a_id: string;
  ticker_a: string;
  asset_b_id: string;
  ticker_b: string;
  overlap_score: string;
  shared_targets?: string[];
  shared_pathways?: string[];
  reason?: string;
}

export interface PortfolioMoaExposure {
  portfolio_id: string;
  total_nav_usd: string;
  biotech_nav_usd: string;
  biotech_nav_pct: string;
  effective_independent_bets: string;
  nominal_biotech_count: number;
  by_target: MoaExposureBucket[];
  by_pathway: MoaExposureBucket[];
  by_modality: MoaExposureBucket[];
  by_ta: MoaExposureBucket[];
  catalyst_windows: {
    days_30: CatalystWindowBucket;
    days_90: CatalystWindowBucket;
    days_180: CatalystWindowBucket;
  };
  overlap_pairs: MoaOverlapPair[];
}

export type BiologicalShockKind = 'target_failure' | 'modality_warning' | 'rival_readout_miss';

export interface BiologicalShockRequest {
  kind: BiologicalShockKind;
  key: string;
}

export interface ShockAffectedHolding {
  asset_id: string;
  ticker: string;
  current_value_usd?: string;
  drawdown_usd: string;
  drawdown_pct: string;
  reason?: string;
}

export interface BiologicalShockResult {
  shock_label: string;
  total_drawdown_usd: string;
  total_drawdown_pct: string;
  affected_holdings: ShockAffectedHolding[];
}

export interface TradeMoaOverlapRequest {
  asset_id?: string;
  symbol?: string;
  notional_usd: string;
}

export interface TradeMoaOverlapCheck {
  asset_id?: string | null;
  symbol: string;
  proposed_weight_pct: string;
  has_warning: boolean;
  warning_summary?: string | null;
  overlapping_targets: string[];
  overlapping_pathways: string[];
  projected_target_nav_pct?: string | null;
  projected_effective_bets?: string | null;
}

export type OperationalClusterKind =
  | 'governance_trial_drift'
  | 'serial_slippage_shelf'
  | 'smart_money_flight_weak_trial';

export interface OperationalConvergenceCluster {
  id?: string;
  kind: OperationalClusterKind;
  severity: 'high' | 'medium';
  title: string;
  summary: string;
  detected_at?: string;
  window_days?: number;
  evidence?: string[];
}

export interface RecentMaterial8kItem {
  accession_number: string;
  filing_date: string;
  item_code: string;
  item_label?: string;
  description?: string | null;
  sec_url?: string;
}

export interface AssetForensicsResponse {
  asset_id: string;
  distress_level: 'high' | 'medium' | null;
  clusters: OperationalConvergenceCluster[];
  recent_material_8k_items: RecentMaterial8kItem[];
}

export type RubricVerdict =
  | 'thesis_confirmed'
  | 'mixed_boundary'
  | 'kill_switch_tripped'
  | 'pending';

export interface CatalystKillSwitchRubric {
  id: string;
  catalyst_id: string;
  asset_id?: string;
  program_id?: string | null;
  trial_id?: string | null;
  min_delta_pp?: string | null;
  max_hr?: string | null;
  max_p_value?: string | null;
  require_itt: boolean;
  max_sae_rate_pct?: string | null;
  max_ae_discontinuation_pct?: string | null;
  max_dropout_imbalance_pp?: string | null;
  action_on_hit: string;
  action_on_mixed: string;
  action_on_kill: string;
  locked_manual_pos_pct?: string | null;
  locked_evidence_pos_pct?: string | null;
  notes?: string;
  locked_at: string;
  updated_at: string;
}

export interface RubricRevision {
  id: string;
  rubric_id: string;
  changed_at: string;
  summary: string;
  is_softening: boolean;
  reason?: string;
}

export interface RubricBreach {
  metric: string;
  threshold: string;
  observed: string;
  detail?: string;
}

export interface RubricEvaluation {
  verdict: RubricVerdict;
  breaches: RubricBreach[];
  goalpost_drift_detected: boolean;
  drift_reasons: string[];
}

export interface CatalystRubricResponse {
  rubric: CatalystKillSwitchRubric | null;
  revisions: RubricRevision[];
  evaluation: RubricEvaluation | null;
}

export interface SaveCatalystRubricPayload {
  min_delta_pp?: string | null;
  max_hr?: string | null;
  max_p_value?: string | null;
  require_itt?: boolean;
  max_sae_rate_pct?: string | null;
  max_ae_discontinuation_pct?: string | null;
  max_dropout_imbalance_pp?: string | null;
  action_on_hit?: string;
  action_on_mixed?: string;
  action_on_kill?: string;
  notes?: string;
  reason?: string;
}

export const MODALITY_SHORT_LABELS: Record<DrugModality, string> = {
  small_molecule: 'SM',
  antibody: 'mAb',
  adc: 'ADC',
  bispecific: 'BsAb',
  degrader: 'PROTAC',
  radioligand: 'RLT',
  peptide: 'Peptide',
  mrna: 'mRNA',
  rnai: 'RNAi',
  aso: 'ASO',
  gene_therapy: 'Gene Tx',
  gene_editing: 'Gene Edit',
  cell_therapy: 'Cell Tx',
  other: 'Other',
};

export const MATERIAL_8K_ITEM_LABELS: Record<string, string> = {
  '1.01': 'Material agreement',
  '1.02': 'Agreement terminated',
  '2.02': 'Results of operations',
  '2.05': 'Restructuring / exit',
  '3.01': 'Delisting notice',
  '3.02': 'Unregistered equity',
  '5.02': 'Exec / board change',
  '7.01': 'Reg FD disclosure',
  '8.01': 'Other events',
};

// ============================================================================
// Phase 8B — MoA Radar, Protocol Cross-Exam, Safety & Control Stress Tests
// ============================================================================

export type GeneticDirectionality =
  | 'gain_of_function_inhibit'
  | 'loss_of_function_protect'
  | 'loss_of_function_disease'
  | 'unverified';

export const GENETIC_DIRECTIONALITY_LABELS: Record<GeneticDirectionality, string> = {
  unverified: 'Unverified',
  gain_of_function_inhibit: 'GoF Inhibit',
  loss_of_function_protect: 'LoF Protect',
  loss_of_function_disease: 'LoF Disease',
};

export type MoaArchetype =
  | 'validated_white_space'
  | 'modality_unlock_inflection'
  | 'best_in_class_fast_follower'
  | 'crowded_me_too';

export const MOA_ARCHETYPE_LABELS: Record<MoaArchetype, string> = {
  validated_white_space: 'White space',
  modality_unlock_inflection: 'Modality unlock',
  best_in_class_fast_follower: 'Fast follower',
  crowded_me_too: 'Crowded',
};

export type CrowdingSource =
  | 'ctgov_industry_live'
  | 'open_targets_fallback'
  | 'local_tracked';

export const CROWDING_SOURCE_LABELS: Record<CrowdingSource, string> = {
  ctgov_industry_live: 'CT.gov live',
  open_targets_fallback: 'Open Targets',
  local_tracked: 'Tracked only',
};

export interface TargetRadarPoint {
  target_id: string;
  hgnc_symbol: string;
  name: string;
  pathway: string | null;
  directionality_verified: GeneticDirectionality | null;
  directionality_warning: string | null;
  causal_biology_score: string;
  crowding_score: string;
  white_space_score: string;
  modality_unlock_score: string;
  archetype: MoaArchetype;
  industry_active_programs: number;
  crowding_source: CrowdingSource;
  top_disease_name: string | null;
  top_genetics_score: string | null;
  depmap_min_effect: string | null;
  depmap_gated_out: boolean;
  gnomad_loeuf: string | null;
  haploinsufficiency_flag: boolean;
  subcellular_locations: string[];
  tractable_modalities: string[];
  unlock_modalities: string[];
  tracked_program_count: number;
  linked_tickers: string[];
  rationale: string[];
}

export interface TargetRadarResponse {
  computed_at: string;
  therapeutic_area: string | null;
  points: TargetRadarPoint[];
}

export interface UpdateDirectionalityResponse {
  target_id: string;
  hgnc_symbol: string;
  directionality_verified: GeneticDirectionality | null;
}

export type ForensicsRiskTier = 'low' | 'moderate' | 'high';
export type ForensicsSeverity = 'info' | 'warning' | 'critical';

export interface ProtocolFingerprint {
  trial_id: string;
  nct_id: string;
  phase: string;
  enrollment: number | null;
  inclusion_clauses: string[];
  exclusion_clauses: string[];
  min_age_years: string | null;
  max_age_years: string | null;
  ecog_max: number | null;
  prior_lines_min: number | null;
  prior_lines_max: number | null;
  biomarker_tokens: string[];
  lab_thresholds: string[];
  primary_endpoint: string | null;
  primary_timeframe_weeks: string | null;
  endpoint_hardness: string;
  comparator_type: string;
  us_eu_site_share_pct: string | null;
  recruiting_site_count: number | null;
  country_count: number;
  has_dmc: boolean | null;
}

export interface ProtocolPredicateDiff {
  dimension: string;
  early_value: string;
  pivotal_value: string;
  shift_label: string;
  severity: ForensicsSeverity;
}

export type ProtocolDriftFlagKind =
  | 'eligibility_broadening'
  | 'eligibility_narrowing'
  | 'endpoint_hardness_jump'
  | 'timeframe_extension'
  | 'geo_mix_dilution'
  | 'comparator_upgrade'
  | 'biomarker_enrichment_shift'
  | 'small_n_overfitting_risk';

export interface ProtocolDriftFlag {
  kind: ProtocolDriftFlagKind;
  severity: ForensicsSeverity;
  title: string;
  detail: string;
}

export interface ProtocolCrossExamResult {
  id: string | null;
  early_trial_id: string;
  pivotal_trial_id: string;
  early: ProtocolFingerprint;
  pivotal: ProtocolFingerprint;
  translation_risk_score: string;
  risk_tier: ForensicsRiskTier;
  predicate_diffs: ProtocolPredicateDiff[];
  flags: ProtocolDriftFlag[];
  summary: string;
  created_at: string;
}

export interface CrossExamCandidateTrial {
  id: string;
  nct_id: string;
  title: string;
  phase: string;
  enrollment: number | null;
}

export interface TrialCrossExamsResponse {
  comparisons: ProtocolCrossExamResult[];
  candidate_trials: CrossExamCandidateTrial[];
}

export interface CrossExamineTrialsPayload {
  early_trial_id: string;
  pivotal_trial_id: string;
  persist?: boolean;
}

export interface ArmSafetySlice {
  arm_name: string;
  dose_label: string | null;
  dose_numeric: string | null;
  dose_unit: string | null;
  started_n: number | null;
  completed_n: number | null;
  ae_dropout_n: number | null;
  lack_of_efficacy_dropout_n: number | null;
  other_dropout_n: number | null;
  ae_dropout_pct: string | null;
  loe_dropout_pct: string | null;
  sae_rate_pct: string | null;
  other_ae_rate_pct: string | null;
  mortality_rate_pct: string | null;
  efficacy_value: string | null;
  efficacy_unit: string | null;
  baseline_age_mean: string | null;
  baseline_female_pct: string | null;
}

export type SafetyForensicsFlagKind =
  | 'toxicity_cliff'
  | 'non_monotonic_dose_response'
  | 'ae_dropout_asymmetry'
  | 'loe_dropout_surge'
  | 'baseline_arm_imbalance'
  | 'target_organ_overlap';

export interface SafetyForensicsFlag {
  kind: SafetyForensicsFlagKind;
  severity: ForensicsSeverity;
  title: string;
  detail: string;
}

export interface FaersTopReaction {
  term: string;
  count: number;
}

export interface CuratedControlBenchmark {
  id: string;
  program_id: string;
  label: string;
  source_citation: string;
  endpoint_name: string;
  timepoint_weeks: number | null;
  line_of_therapy: string | null;
  control_rate_or_mean: string;
  control_sd: string | null;
  control_n: number;
  is_binary_rate: boolean;
  higher_is_better: boolean;
  created_at: string;
}

export interface CreateControlBenchmarkPayload {
  label: string;
  source_citation: string;
  endpoint_name: string;
  timepoint_weeks?: number | null;
  line_of_therapy?: string | null;
  control_rate_or_mean: string;
  control_sd?: string | null;
  control_n: number;
  is_binary_rate: boolean;
  higher_is_better: boolean;
}

export type ControlStressTestMethod =
  | 'two_proportion_z'
  | 'welch_t'
  | 'insufficient_data';

export type ControlStressTestVerdict =
  | 'holds'
  | 'weakens'
  | 'flips_negative'
  | 'insufficient_data';

export interface ControlStressTestResult {
  benchmark_id: string;
  benchmark_label: string;
  readout_id: string;
  endpoint_name: string;
  active_arm_name: string;
  active_value: string;
  active_n: number;
  trial_control_value: string | null;
  curated_control_value: string;
  delta_vs_curated: string;
  recomputed_p_value: string | null;
  test_method: ControlStressTestMethod;
  flips_significance: boolean;
  verdict: ControlStressTestVerdict;
  summary: string;
}

export interface TrialSafetyForensicsResponse {
  trial_id: string;
  nct_id: string;
  program_id: string | null;
  has_structured_safety: boolean;
  arms: ArmSafetySlice[];
  flags: SafetyForensicsFlag[];
  faers_top_reactions: FaersTopReaction[];
  overlapping_organs: string[];
  curated_benchmarks: CuratedControlBenchmark[];
  control_stress_tests: ControlStressTestResult[];
  overall_risk_tier: ForensicsRiskTier;
  summary: string;
}

// ============================================================================
// Phase 8C — Signed Class Read-Through, 4-Factor Conviction, PK/PD, CMC & OA Methods
// ============================================================================

export type EngineeredFixTag =
  | 'narrow_therapeutic_index'
  | 'off_target_toxicity'
  | 'poor_pk_trough'
  | 'immunogenicity_ada'
  | 'suboptimal_delivery_cns'
  | 'payload_linker_instability'
  | 'biomarker_selection'
  | 'dosing_schedule';

export const ENGINEERED_FIX_LABELS: Record<EngineeredFixTag, string> = {
  narrow_therapeutic_index: 'Therapeutic index',
  off_target_toxicity: 'Off-target tox',
  poor_pk_trough: 'PK trough',
  immunogenicity_ada: 'ADA / immuno',
  suboptimal_delivery_cns: 'CNS delivery',
  payload_linker_instability: 'Linker stability',
  biomarker_selection: 'Biomarker',
  dosing_schedule: 'Dosing schedule',
};

export const ALL_ENGINEERED_FIX_TAGS: EngineeredFixTag[] = [
  'narrow_therapeutic_index',
  'off_target_toxicity',
  'poor_pk_trough',
  'immunogenicity_ada',
  'suboptimal_delivery_cns',
  'payload_linker_instability',
  'biomarker_selection',
  'dosing_schedule',
];

export type RivalFailureAttribution =
  | 'biology_refuted'
  | 'fixable_modality_or_safety_flaw'
  | 'trial_design_flaw'
  | 'indeterminate';

export const RIVAL_ATTRIBUTION_LABELS: Record<RivalFailureAttribution, string> = {
  biology_refuted: 'Biology refuted',
  fixable_modality_or_safety_flaw: 'Fixable modality / safety',
  trial_design_flaw: 'Trial design flaw',
  indeterminate: 'Indeterminate',
};

export type SignedReadThroughKind =
  | 'validation_tailwind'
  | 'competitive_clearance'
  | 'contagion_risk'
  | 'orthogonal_neutral';

export const SIGNED_READ_THROUGH_LABELS: Record<SignedReadThroughKind, string> = {
  validation_tailwind: 'Tailwind',
  competitive_clearance: 'Clearance',
  contagion_risk: 'Contagion',
  orthogonal_neutral: 'Orthogonal',
};

export type ReadThroughEventKind =
  | 'rival_safety_hold'
  | 'rival_trial_halt'
  | 'rival_failure'
  | 'rival_positive_readout';

export const READ_THROUGH_EVENT_LABELS: Record<ReadThroughEventKind, string> = {
  rival_safety_hold: 'Safety hold',
  rival_trial_halt: 'Trial halt',
  rival_failure: 'Efficacy failure',
  rival_positive_readout: 'Positive readout',
};

export interface ProgramMoaAttributes {
  program_id: string;
  engineered_fix_for: EngineeredFixTag[];
  differentiation_notes: string | null;
  updated_at: string | null;
}

export interface SaveProgramMoaAttributesPayload {
  engineered_fix_for: EngineeredFixTag[];
  differentiation_notes?: string | null;
}

export interface SignedReadThroughAssessment {
  peer_program_id: string;
  peer_program_name: string;
  peer_asset_ticker: string | null;
  target_symbol: string | null;
  hop_distance: number;
  attribution: RivalFailureAttribution;
  outcome: SignedReadThroughKind;
  confidence_weight: string;
  rationale: string;
  clearance_guard_triggered: boolean;
}

export interface ReadThroughSimResponse {
  program_id: string;
  event_kind: ReadThroughEventKind;
  assessments: SignedReadThroughAssessment[];
}

// Causal 4-Factor Conviction PoS & Coarse Brier Calibration
export type CausalFactorKey = 'h_bio' | 'h_drug' | 'h_trial' | 'h_reg';

export const CAUSAL_FACTOR_SHORT_LABELS: Record<CausalFactorKey, string> = {
  h_bio: 'H_bio',
  h_drug: 'H_drug',
  h_trial: 'H_trial',
  h_reg: 'H_reg',
};

export interface CausalFactorNode {
  factor_key: CausalFactorKey;
  label: string;
  probability_pct: string;
  base_probability_pct: string;
  evidence_delta_log_odds: string;
  bottleneck_rnpv_sensitivity: string | null;
  is_top_bottleneck: boolean;
  is_shared_biology: boolean;
  evidence_notes: string[];
}

export interface HypothesisUpdateRecord {
  id: string;
  hypothesis_id: string;
  factor_key: CausalFactorKey;
  event_label: string;
  delta_log_odds: string;
  prior_prob: string;
  posterior_prob: string;
  rationale: string;
  created_at: string;
}

export interface ConvictionTreeResponse {
  program_id: string;
  hypothesis_id: string;
  composite_pos_pct: string;
  evidence_pos_pct: string | null;
  manual_pos_pct: string | null;
  top_bottleneck: CausalFactorKey | null;
  top_bottleneck_summary: string | null;
  factors: CausalFactorNode[];
  recent_updates: HypothesisUpdateRecord[];
}

export interface HypothesisWhatIfPayload {
  factor_key: CausalFactorKey;
  delta_log_odds: string;
  event_label?: string | null;
  persist?: boolean;
}

export interface HypothesisWhatIfResponse {
  hypothesis_id: string;
  before_pos_pct: string;
  after_pos_pct: string;
  delta_pp: string;
  factors: CausalFactorNode[];
  persisted_update: HypothesisUpdateRecord | null;
}

export interface CalibrationBucket {
  bucket: string;
  label: string;
  resolved_count: number;
  manual_brier: string | null;
  evidence_brier: string | null;
  skill_delta: string | null;
  hit_rate_pct?: string | null;
  is_unlocked: boolean;
}

export interface CalibrationScorecardResponse {
  min_required_n: number;
  total_resolved: number;
  is_unlocked: boolean;
  buckets: CalibrationBucket[];
}

// Unbound Cmin,u / IC90 PK/PD Bridge, Modality CMC Checklist & OA Methods Hints
export type PkPdCoverageTier = 'sub_therapeutic' | 'marginal' | 'robust' | 'incomplete';

export const PK_PD_TIER_LABELS: Record<PkPdCoverageTier, string> = {
  robust: 'Robust',
  marginal: 'Marginal',
  sub_therapeutic: 'Sub-therapeutic',
  incomplete: 'Incomplete',
};

export interface ProgramPkPdProfile {
  program_id: string;
  cmin_total_ng_ml: string | null;
  cmax_total_ng_ml: string | null;
  fu_plasma: string | null;
  ic50_nm: string | null;
  ic90_nm: string | null;
  mw_da: string | null;
  cmin_unbound_nm: string | null;
  cmin_u_over_ic50: string | null;
  cmin_u_over_ic90: string | null;
  peak_trough_ratio: string | null;
  coverage_tier: PkPdCoverageTier;
  notes: string | null;
  rationale: string | null;
  updated_at: string | null;
}

export interface SaveProgramPkPdPayload {
  cmin_total_ng_ml?: string | null;
  cmax_total_ng_ml?: string | null;
  fu_plasma?: string | null;
  ic50_nm?: string | null;
  ic90_nm?: string | null;
  mw_da?: string | null;
  notes?: string | null;
}

export type CmcItemStatus = 'unknown' | 'in_progress' | 'pass' | 'risk' | 'not_applicable';

export const ALL_CMC_STATUSES: CmcItemStatus[] = [
  'unknown',
  'in_progress',
  'pass',
  'risk',
  'not_applicable',
];

export const CMC_STATUS_LABELS: Record<CmcItemStatus, string> = {
  unknown: 'Unassessed',
  in_progress: 'In progress',
  pass: 'Pass',
  risk: 'Risk',
  not_applicable: 'N/A',
};

export interface ProgramCmcItem {
  key: string;
  label: string;
  category?: string;
  weight?: string;
  weight_pct?: string;
  status: CmcItemStatus | string;
  notes: string | null;
}

export interface ProgramCmcChecklist {
  program_id: string;
  modality: string;
  readiness_score_pct: string | null;
  risk_tier?: ForensicsRiskTier;
  readiness_tier?: string;
  items: ProgramCmcItem[];
  updated_at: string | null;
}

export interface SaveProgramCmcChecklistPayload {
  items: Array<{
    key: string;
    status: string;
    notes?: string | null;
  }>;
}

export type LiteratureMethodsSource = 'full_text_xml' | 'abstract_fallback' | 'unavailable';

export interface LiteratureMethodHint {
  category: string;
  excerpt: string;
}

export interface LiteratureMethodsHintsResponse {
  paper_id: string;
  pmcid: string | null;
  is_open_access: boolean;
  source: LiteratureMethodsSource;
  hints: LiteratureMethodHint[];
}
