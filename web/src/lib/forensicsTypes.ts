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
