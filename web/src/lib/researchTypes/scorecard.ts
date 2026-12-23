import type { FinancingTrapFlag, MispricingSignal } from '../forensicsTypes';
import type { Asset, AssetFundamentals, QuoteSummary } from '../types';
import type { AssetThesis } from './core';
import type { BiotechFinancials, RunwaySummary } from './filings';
import type { Catalyst, CatalystImpact, CatalystType, DatePrecision, DrugModality, ProgramStage } from './pipeline';

export type ResearchSubTab = 'thesis' | 'scorecard' | 'pipeline' | 'catalysts' | 'filings';

export type RuleStatus = 'pass' | 'watch' | 'fail' | 'needs_data';
export type RuleAutomation = 'auto' | 'semi_auto' | 'qualitative';
import type { IpoStatus } from './core';

export type ScorecardRuleKey =
  | 'rule_1_dominance'
  | 'rule_2_acquirer_value'
  | 'rule_3_specialist_funds'
  | 'rule_4_cash_runway'
  | 'rule_5_tam_over_1b'
  | 'rule_6_minimal_competition'
  | 'rule_7_valuation_asymmetry';

export interface ScorecardRuleOverride {
  asset_id: string;
  rule_key: ScorecardRuleKey;
  status_override?: RuleStatus | null;
  rationale: string;
  named_competitors?: string | null;
  cross_moa_note?: string | null;
  acquirer_fit_note?: string | null;
  competing_p23_trial_count?: number | null;
  updated_at: string;
}

export interface ScorecardRuleResult {
  rule_key: ScorecardRuleKey;
  rule_number: number;
  title: string;
  automation: RuleAutomation;
  auto_status: RuleStatus;
  effective_status: RuleStatus;
  is_overridden: boolean;
  evidence: string;
  flags: string[];
  manual_override?: ScorecardRuleOverride | null;
}

export interface InvestmentScorecard {
  asset_id: string;
  ticker: string;
  evaluated_at: string;
  rules: ScorecardRuleResult[];
  pass_count: number;
  watch_count: number;
  fail_count: number;
  needs_data_count: number;
  evaluated_count: number;
  overall_score_pct?: string | null;
  overall_grade: string;
  summary_verdict: string;
  ipo_status?: IpoStatus | null;
}

export interface ScorecardCompactSummary {
  pass_count: number;
  watch_count: number;
  fail_count: number;
  needs_data_count: number;
  overall_score_pct?: string | null;
  overall_grade: string;
  rule_statuses: RuleStatus[];
}

export interface UpsertScorecardOverrideRequest {
  status_override?: RuleStatus | null;
  rationale?: string;
  named_competitors?: string | null;
  cross_moa_note?: string | null;
  acquirer_fit_note?: string | null;
  competing_p23_trial_count?: number | null;
}

export interface TickerNavTarget {
  viewMode?: 'chart' | 'research';
  researchSubTab?: ResearchSubTab;
}

export interface CatalystDraft {
  title: string;
  catalyst_type: CatalystType;
  date_precision: DatePrecision;
  target_date?: string | null;
  date_label?: string | null;
  impact?: CatalystImpact;
  program_id?: string | null;
  trial_id?: string | null;
  notes?: string;
}

export interface BiotechMatrixRow {
  asset: Asset;
  is_held: boolean;
  is_watchlisted: boolean;
  cik?: string | null;
  thesis: AssetThesis | null;
  quote: QuoteSummary | null;
  fundamentals: AssetFundamentals | null;
  financials: BiotechFinancials | null;
  runway: RunwaySummary | null;
  filing_count: number;
  latest_filing_date?: string | null;
  note_count: number;
  analyst_rating_count: number;
  lead_stage?: ProgramStage | null;
  program_count: number;
  trial_count: number;
  lead_trial_rigor_score?: string | null;
  lead_trial_rigor_grade?: string | null;
  lead_manual_pos_pct?: string | null;
  lead_evidence_pos_pct?: string | null;
  lead_translational_grade?: string | null;
  readout_count?: number;
  fda_boxed_warning_count?: number;
  total_pipeline_value_usd?: string | null;
  evidence_pipeline_value_usd?: string | null;
  enterprise_value_usd?: string | null;
  pipeline_to_ev_ratio?: string | null;
  evidence_pipeline_to_ev_ratio?: string | null;
  next_catalyst?: Catalyst | null;
  next_catalyst_days?: number | null;
  overdue_catalyst_count?: number;
  tracked_funds_count: number;
  tracked_funds_added_count: number;
  targets?: string[];
  lead_modality?: DrugModality | null;
  implied_pos_bear_pct?: string | null;
  implied_pos_base_pct?: string | null;
  implied_pos_bull_pct?: string | null;
  pos_edge_pp?: string | null;
  up_down_skew?: string | null;
  financing_flags?: FinancingTrapFlag[];
  mispricing_signals?: MispricingSignal[];
  smart_money_filing_age_days?: number | null;
  operational_distress_level?: 'high' | 'medium' | null;
  scorecard?: ScorecardCompactSummary;
}
