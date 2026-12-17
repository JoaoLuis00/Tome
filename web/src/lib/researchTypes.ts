import type { FinancingTrapFlag, MispricingSignal } from './forensicsTypes';
import type { Asset, AssetFundamentals, QuoteSummary } from './types';

export interface WatchlistSummary {
  id: string;
  name: string;
  position: number;
  created_at: string;
  item_count: number;
}

export type ThesisStance = 'bullish' | 'neutral' | 'bearish' | 'watching';
export type Conviction = 'high' | 'medium' | 'low' | 'speculative' | 'pass';

export interface AssetThesis {
  asset_id: string;
  stance: ThesisStance;
  conviction: Conviction;
  fair_value?: string | null;
  body_md: string;
  updated_at: string;
}

export interface ThesisResponse {
  asset_id: string;
  thesis: AssetThesis | null;
}

export type NoteCategory =
  | 'trial_data'
  | 'filing'
  | 'dilution'
  | 'conference'
  | 'earnings'
  | 'thesis_update'
  | 'general';

export interface ResearchNote {
  id: string;
  asset_id: string;
  note_date: string;
  category: NoteCategory;
  title: string;
  body_md: string;
  filing_accession?: string | null;
  program_id?: string | null;
  catalyst_id?: string | null;
  created_at: string;
  updated_at: string;
}

export type AnalystAction =
  | 'initiated'
  | 'upgraded'
  | 'downgraded'
  | 'maintained'
  | 'reiterated';

export interface AnalystRating {
  id: string;
  asset_id: string;
  firm: string;
  rating: string;
  action: AnalystAction;
  price_target?: string | null;
  prior_price_target?: string | null;
  rating_date: string;
  source: string;
  external_id?: string | null;
  notes?: string | null;
  created_at: string;
}

export interface ResearchOverviewRow {
  asset: Asset;
  thesis: AssetThesis | null;
  note_count: number;
  analyst_rating_count: number;
  quote: QuoteSummary | null;
  fundamentals: AssetFundamentals | null;
}

export interface SettingField {
  value: string;
  env_override: boolean;
  is_set: boolean;
}

export interface AppSettings {
  sec_user_agent: SettingField;
  openfigi_api_key: SettingField;
  poller_enabled: SettingField;
  intraday_interval_minutes: SettingField;
  trials_interval_hours: SettingField;
  sec_auto_sync_enabled: SettingField;
  sec_held_interval_hours: SettingField;
  sec_watch_interval_hours: SettingField;
  funds_auto_sync_enabled: SettingField;
  weekly_digest_day: SettingField;
  weekly_digest_time: SettingField;
  weekly_digest_timezone: SettingField;
  weekly_digest_horizon_days: SettingField;
  catalyst_lead_days: SettingField;
  runway_warning_months: SettingField;
  price_spike_held_pct: SettingField;
  price_spike_watch_pct: SettingField;
  pr_keywords: SettingField;
}

// ---- Phase 6B: SEC EDGAR Filings, Cash Runway & Biotech Matrix ----

export type FilingCategory = 'financial' | 'material' | 'dilution' | 'ownership' | 'other';

export interface SecFiling {
  asset_id: string;
  accession_number: string;
  form_type: string;
  category: FilingCategory;
  filing_date: string;
  report_date?: string | null;
  primary_document?: string | null;
  description?: string | null;
  sec_url: string;
  source: string;
  items?: string[];
}

export interface SecFilingDocumentMeta {
  asset_id: string;
  accession_number: string;
  doc_role: string;
  doc_type: string;
  filename: string;
  description?: string | null;
  sec_url: string;
  char_count: number;
  excerpt: string;
  fetched_at: string;
  filing_date?: string | null;
  form_type?: string | null;
}

export interface SecFilingDocument extends SecFilingDocumentMeta {
  plain_text: string;
}

export interface ExtractedFilingSignals {
  nct_ids: string[];
  p_values: string[];
  hazard_ratios: string[];
  endpoint_met?: boolean | null;
  is_interim: boolean;
  analysis_population: string;
  pdufa_mentions: string[];
  cash_guidance_mentions: string[];
  clinical_highlights: string[];
}

export interface FilingReadoutDraft {
  suggested_nct_id?: string | null;
  title: string;
  readout_date?: string | null;
  source_url: string;
  is_interim: boolean;
  primary_endpoint_name: string;
  endpoint_type: string;
  analysis_population: string;
  effect_size_label: string;
  hazard_ratio?: string | null;
  ci_lower?: string | null;
  ci_upper?: string | null;
  p_value?: string | null;
  p_value_is_nominal: boolean;
  primary_endpoint_met?: boolean | null;
  raw_notes: string;
}

export interface FilingDocumentDetail extends SecFilingDocument {
  signals: ExtractedFilingSignals;
  readout_draft: FilingReadoutDraft;
}

export interface TrackedTrialRef {
  id: string;
  nct_id: string;
  title: string;
  program_id?: string | null;
}

export interface FilingDocumentsResponse {
  asset_id: string;
  accession_number: string;
  filing?: SecFiling | null;
  documents: FilingDocumentDetail[];
  tracked_trials: TrackedTrialRef[];
}

export interface ExtractFilingReadoutRequest {
  doc_role: string;
  trial_id: string;
  title?: string | null;
  readout_date?: string | null;
  primary_endpoint_name?: string | null;
  endpoint_type?: string | null;
  analysis_population?: string | null;
  effect_size_label?: string | null;
  hazard_ratio?: string | null;
  ci_lower?: string | null;
  ci_upper?: string | null;
  p_value?: string | null;
  p_value_is_nominal?: boolean | null;
  primary_endpoint_met?: boolean | null;
  is_interim?: boolean | null;
  raw_notes?: string | null;
  create_endpoint?: boolean;
}

export interface ExtractFilingReadoutResponse {
  readout: TrialReadout;
  endpoint?: unknown;
}

export interface AssetFilingsResponse {
  asset_id: string;
  cik?: string | null;
  entity_name?: string | null;
  synced_at?: string | null;
  filings: SecFiling[];
  document_metas?: SecFilingDocumentMeta[];
}

export interface FilingsSyncResponse {
  asset_id: string;
  cik: string;
  entity_name?: string | null;
  total_filings: number;
  new_filings: number;
  docs_cached?: number;
  filings: SecFiling[];
  document_metas?: SecFilingDocumentMeta[];
}

export interface BiotechFinancials {
  asset_id: string;
  reporting_currency: string;
  cash_and_equivalents?: string | null;
  marketable_securities?: string | null;
  total_debt?: string | null;
  quarterly_operating_burn?: string | null;
  rd_expense_ttm?: string | null;
  shares_outstanding?: string | null;
  shares_1y_ago?: string | null;
  shares_3y_ago?: string | null;
  period_end_date?: string | null;
  xbrl_synced_at?: string | null;
  override_cash?: string | null;
  override_debt?: string | null;
  override_quarterly_burn?: string | null;
  stated_runway_note?: string | null;
  shelf_atm_notes?: string | null;
  override_updated_at?: string | null;
}

export type RunwayStatus = 'burning' | 'cash_flow_positive' | 'unknown';
export type RunwayTier = 'critical' | 'watch' | 'healthy' | 'cash_flow_positive' | 'unknown';

export interface RunwaySummary {
  reporting_currency: string;
  total_cash?: string | null;
  cash_is_override: boolean;
  total_debt?: string | null;
  debt_is_override?: boolean;
  net_cash?: string | null;
  effective_quarterly_burn?: string | null;
  burn_is_override: boolean;
  monthly_burn?: string | null;
  runway_months?: string | null;
  reported_runway_months?: string | null;
  anchor_date?: string | null;
  elapsed_months?: string | null;
  cash_out_date?: string | null;
  status: RunwayStatus;
  tier: RunwayTier;
  dilution_1y_pct?: string | null;
  dilution_3y_pct?: string | null;
  rd_expense_ttm?: string | null;
  shares_outstanding?: string | null;
  period_end_date?: string | null;
}

export interface AssetRunwayResponse {
  asset_id: string;
  cik?: string | null;
  entity_name?: string | null;
  financials: BiotechFinancials | null;
  summary: RunwaySummary | null;
}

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

export type ResearchSubTab = 'thesis' | 'scorecard' | 'pipeline' | 'catalysts' | 'filings';

export type RuleStatus = 'pass' | 'watch' | 'fail' | 'needs_data';
export type RuleAutomation = 'auto' | 'semi_auto' | 'qualitative';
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

// ---- Phase 6D: Specialist Hedge Funds (SEC Form 13F-HR) ----

export type FundCategory =
  | 'biotech_specialist'
  | 'healthcare_generalist'
  | 'generalist'
  | 'activist'
  | 'other';

export type PutCall = 'equity' | 'call' | 'put';

export type AmendmentType = 'restatement' | 'new_holdings';

export type FundPositionAction = 'new' | 'added' | 'unchanged' | 'trimmed' | 'exited';

export interface TrackedFund {
  id: string;
  cik: string;
  name: string;
  short_name: string;
  category: FundCategory;
  enabled: boolean;
  created_at: string;
}

export interface TrackedFundSummary extends TrackedFund {
  filing_count: number;
  quarter_count: number;
  latest_period?: string | null;
  latest_filing_date?: string | null;
  latest_total_value_usd?: string | null;
  latest_position_count: number;
  last_synced_at?: string | null;
}

export interface FundSearchHit {
  cik: string;
  name: string;
}

export interface CusipTickerMapping {
  cusip: string;
  ticker?: string | null;
  exchange?: string | null;
  figi?: string | null;
  name?: string | null;
  source: string;
  updated_at: string;
}

export interface FundSyncResponse {
  fund_id: string;
  cik: string;
  filings_synced: number;
  quarters_synced: number;
  holdings_saved: number;
  cusips_resolved: number;
  unmapped_cusips: number;
  cusip_warning?: string | null;
}

export interface FundHoldingDiff {
  cusip: string;
  put_call: PutCall;
  issuer_name: string;
  title_of_class: string;
  ticker?: string | null;
  exchange?: string | null;
  asset_id?: string | null;
  shares: string;
  prior_shares: string;
  share_delta: string;
  share_delta_pct?: string | null;
  value_usd: string;
  prior_value_usd: string;
  value_delta_usd: string;
  portfolio_weight_pct: string;
  action: FundPositionAction;
}

export interface FundQuarterSummary {
  period_of_report: string;
  filing_date: string;
  prior_period_of_report?: string | null;
  total_value_usd: string;
  prior_total_value_usd?: string | null;
  total_positions: number;
  new_count: number;
  added_count: number;
  unchanged_count: number;
  trimmed_count: number;
  exited_count: number;
  holdings: FundHoldingDiff[];
}

export interface FundHoldingsResponse {
  fund: TrackedFund;
  available_periods: string[];
  summary: FundQuarterSummary | null;
}

export interface ConsensusFundBrief {
  fund_id: string;
  short_name: string;
  action: FundPositionAction;
  value_usd: string;
  portfolio_weight_pct: string;
  share_delta_pct?: string | null;
}

export interface SmartMoneyConsensusRow {
  cusip: string;
  ticker?: string | null;
  issuer_name: string;
  asset_id?: string | null;
  holders_count: number;
  new_count: number;
  added_count: number;
  trimmed_count: number;
  exited_count: number;
  total_shares: string;
  total_value_usd: string;
  net_value_delta_usd: string;
  funds: ConsensusFundBrief[];
}

export interface SmartMoneyConsensusResponse {
  synced_funds_count: number;
  total_enabled_funds: number;
  rows: SmartMoneyConsensusRow[];
}

export interface TickerFundOwnershipRow {
  fund_id: string;
  fund_name: string;
  fund_short_name: string;
  fund_category: FundCategory;
  period_of_report: string;
  filing_date: string;
  cusip: string;
  put_call: PutCall;
  shares: string;
  value_usd: string;
  portfolio_weight_pct: string;
  pct_of_shares_outstanding?: string | null;
  share_delta: string;
  share_delta_pct?: string | null;
  action: FundPositionAction;
}

export interface TickerFundOwnershipSummary {
  holders_count: number;
  added_or_new_count: number;
  trimmed_or_exited_count: number;
  total_tracked_shares: string;
  total_tracked_value_usd: string;
  total_pct_of_shares_outstanding?: string | null;
  rows: TickerFundOwnershipRow[];
}

export const BIOTECH_THESIS_TEMPLATE = `## Overview
- Lead indication & clinical stage:
- Key upcoming catalysts:

## Mechanism of Action
- Target / modality & biological rationale:

## Clinical Data
- Efficacy highlights vs standard of care:
- Safety / tolerability profile:

## Competitive Landscape
- Direct competitors & differentiation:

## Bull Case
- Upside drivers & commercial TAM:

## Bear Case
- Clinical, regulatory, or financing risks:

## Key Risks / Kill Criteria
- What breaks the thesis?
`;

// ---- Phase 6E: Press Releases, Alerts, Weekly Digest & Channels ----

export interface PressRelease {
  asset_id: string;
  guid: string;
  source: string;
  title: string;
  url?: string | null;
  published_at: string;
  is_material_pr: boolean;
  fetched_at: string;
}

export interface AssetFeed {
  asset_id: string;
  ir_rss_url?: string | null;
  last_pr_synced_at?: string | null;
  updated_at: string;
}

export interface AssetPressReleasesResponse {
  asset_id: string;
  ir_rss_url?: string | null;
  last_pr_synced_at?: string | null;
  press_releases: PressRelease[];
}

export interface PressReleaseSyncReport {
  asset_id: string;
  fetched_count: number;
  inserted_count: number;
  was_first_sync: boolean;
  alerts_created: number;
}

export type AlertKind =
  | 'catalyst_upcoming'
  | 'press_release'
  | 'sec_material_8k'
  | 'sec_dilution'
  | 'trial_shift'
  | 'class_read_through'
  | 'operational_convergence'
  | 'price_spike'
  | 'low_runway'
  | 'sec_financial'
  | 'sec_ownership'
  | 'fund_13f_update';

export type AlertDeliveryMode = 'off' | 'in_app' | 'weekly_digest' | 'instant_push';
export type AlertScope = 'held' | 'watchlist' | 'fund';
export type AlertSeverity = 'info' | 'warning' | 'critical';

export interface AlertPolicy {
  alert_kind: AlertKind;
  held_mode: AlertDeliveryMode;
  watchlist_mode: AlertDeliveryMode;
}

export const ALERT_KIND_LABELS: Record<AlertKind, string> = {
  catalyst_upcoming: 'Upcoming Catalyst (Held 1d auto-push)',
  press_release: 'Material Press Release / IR RSS',
  sec_material_8k: 'SEC Material Event (8-K / 6-K)',
  sec_dilution: 'SEC Dilution (S-3 / 424B5 / S-1)',
  trial_shift: 'Clinical Trial Status / Date Shift',
  class_read_through: 'Class Read-Through (Shared Target)',
  operational_convergence: 'Operational Distress Convergence',
  price_spike: 'Intraday Price Spike',
  low_runway: 'Low Cash Runway',
  sec_financial: 'SEC Financial Filing (10-K / 10-Q)',
  sec_ownership: 'SEC Ownership (Form 4 / 13D / 13G)',
  fund_13f_update: 'Tracked Hedge Fund 13F Update',
};

export type NotificationChannelKind = 'ntfy' | 'discord' | 'telegram' | 'webhook';

export interface NotificationChannel {
  id: string;
  name: string;
  kind: NotificationChannelKind;
  config_json: string;
  enabled: boolean;
  last_sent_at?: string | null;
  last_error?: string | null;
  created_at: string;
  updated_at: string;
}

export interface ResearchAlert {
  id: string;
  asset_id?: string | null;
  fund_id?: string | null;
  scope: AlertScope;
  dedupe_key: string;
  kind: AlertKind;
  delivery_mode: AlertDeliveryMode;
  severity: AlertSeverity;
  title: string;
  body: string;
  link_target?: string | null;
  triggered_at: string;
  read_at?: string | null;
  notified_at?: string | null;
  ticker?: string | null;
  fund_name?: string | null;
}

export interface AlertsListResponse {
  unread_count: number;
  alerts: ResearchAlert[];
}

export interface AlertCheckReport {
  checked_assets: number;
  prs_synced: number;
  new_alerts: number;
  pushed_count: number;
  push_errors: string[];
  alerts: ResearchAlert[];
}

export interface DigestCatalystItem {
  asset_id: string;
  ticker: string;
  asset_name: string;
  scope: AlertScope;
  title: string;
  date_label: string;
  target_date: string;
  days_until: number;
  impact: string;
  is_fuzzy_window: boolean;
}

export interface DigestRunwayItem {
  asset_id: string;
  ticker: string;
  asset_name: string;
  scope: AlertScope;
  runway_months: string;
  cash_out_date?: string | null;
}

export interface DigestAlertItem {
  alert_id: string;
  asset_id?: string | null;
  ticker?: string | null;
  scope: AlertScope;
  kind: AlertKind;
  severity: AlertSeverity;
  title: string;
  body: string;
  triggered_at: string;
}

export interface DigestSection {
  catalysts: DigestCatalystItem[];
  low_runway: DigestRunwayItem[];
  alerts: DigestAlertItem[];
}

export interface WeeklyDigest {
  generated_at: string;
  as_of_date: string;
  horizon_days: number;
  held: DigestSection;
  watchlist: DigestSection;
  fund_updates: DigestAlertItem[];
}

export interface WeeklyDigestReport {
  digest: WeeklyDigest;
  markdown: string;
  dispatched_channels: number;
  push_errors: string[];
}

// ---- Command Palette (Ctrl+K) ----

export interface PaletteAssetEntry {
  asset_id: string;
  is_held: boolean;
  is_watchlisted: boolean;
  has_biotech: boolean;
  lead_stage?: ProgramStage | null;
  next_catalyst_type?: CatalystType | null;
  next_catalyst_title?: string | null;
  next_catalyst_date?: string | null;
  program_names: string[];
  trial_nct_ids: string[];
  cached_quote?: QuoteSummary | null;
}

export interface PaletteCatalystEntry {
  id: string;
  asset_id: string;
  symbol: string;
  asset_name: string;
  title: string;
  catalyst_type: CatalystType;
  date_precision: DatePrecision;
  target_date: string;
  date_label: string;
  impact: CatalystImpact;
  program_name?: string | null;
  trial_nct_id?: string | null;
  is_held: boolean;
  is_watchlisted: boolean;
  days_until: number;
}

export interface PaletteFundEntry {
  id: string;
  name: string;
  short_name: string;
  cik: string;
  category: FundCategory;
  enabled: boolean;
}

export interface CommandPaletteIndex {
  assets: PaletteAssetEntry[];
  catalysts: PaletteCatalystEntry[];
  funds: PaletteFundEntry[];
  unread_alerts: number;
}

// ---------------------------------------------------------------------------
// Phase 7B — Target Biology (Open Targets), Literature (Europe PMC) & Rigor
// ---------------------------------------------------------------------------

export type TargetActionType =
  | 'inhibitor'
  | 'agonist'
  | 'antagonist'
  | 'degrader'
  | 'modulator'
  | 'binder'
  | 'antibody'
  | 'gene_silencer'
  | 'other';

export const TARGET_ACTION_LABELS: Record<TargetActionType, string> = {
  inhibitor: 'Inhibitor',
  agonist: 'Agonist',
  antagonist: 'Antagonist',
  degrader: 'Degrader / PROTAC',
  modulator: 'Modulator',
  binder: 'Binder / ADC Target',
  antibody: 'Blocking Antibody',
  gene_silencer: 'Gene Silencer (RNAi/ASO)',
  other: 'Other',
};

export interface ProgramTargetBadge {
  target_id: string;
  hgnc_symbol: string;
  name: string;
  ensembl_id?: string | null;
  uniprot_id?: string | null;
  pathway?: string | null;
  action_type: TargetActionType;
  notes: string;
}

export interface OpenTargetsSearchHit {
  ensembl_id: string;
  approved_symbol: string;
  approved_name: string;
  description?: string | null;
}

export interface TargetPathwayRef {
  pathway_id: string;
  pathway: string;
  top_level_term?: string | null;
}

export interface TargetDiseaseAssociation {
  disease_id: string;
  disease_name: string;
  overall_score: string;
  genetic_association?: string | null;
  somatic_mutation?: string | null;
  known_drug?: string | null;
  animal_model?: string | null;
  literature?: string | null;
  affected_pathway?: string | null;
}

export interface TargetTractabilityBucket {
  modality: string;
  label: string;
  value: boolean;
}

export interface TargetBaselineExpression {
  tissue_id?: string | null;
  tissue_name: string;
  datatype: string;
  datasource: string;
  unit: string;
  median?: string | null;
  max?: string | null;
  specificity_score?: string | null;
}

export interface TargetSafetyEffect {
  direction?: string | null;
  dosing?: string | null;
}

export interface TargetSafetyLiability {
  event: string;
  event_id?: string | null;
  datasource?: string | null;
  literature?: string | null;
  url?: string | null;
  effects: TargetSafetyEffect[];
  tissues: string[];
}

export interface TargetGeneticConstraint {
  pli?: string | null;
  loeuf?: string | null;
  oe_lof?: string | null;
}

export interface DepMapLineageDependency {
  lineage: string;
  gene_effect: string;
  cell_line_count?: number | null;
}

export interface TargetBiologyProfile {
  ensembl_id: string;
  approved_symbol: string;
  approved_name: string;
  biotype?: string | null;
  uniprot_id?: string | null;
  function_descriptions: string[];
  pathways: TargetPathwayRef[];
  associated_diseases: TargetDiseaseAssociation[];
  tractability: TargetTractabilityBucket[];
  baseline_expressions: TargetBaselineExpression[];
  safety_liabilities: TargetSafetyLiability[];
  subcellular_locations?: string[];
  genetic_constraint?: TargetGeneticConstraint | null;
  depmap_essentiality?: DepMapLineageDependency[];
  fetched_at: string;
}

export interface BiologicalTarget {
  id: string;
  hgnc_symbol: string;
  name: string;
  ensembl_id?: string | null;
  uniprot_id?: string | null;
  biotype?: string | null;
  pathway?: string | null;
  biology_summary: string;
  directionality_verified?: import('./forensicsTypes').GeneticDirectionality | null;
  open_targets_profile?: TargetBiologyProfile | null;
  synced_at?: string | null;
  created_at: string;
  updated_at: string;
}

export type GeneticValidationTier = 'strong' | 'moderate' | 'weak' | 'none';

export interface ModalityTractabilitySummary {
  modality: string;
  modality_label: string;
  highest_evidence?: string | null;
  positive_buckets: string[];
  is_tractable: boolean;
}

export interface TargetBiologySummary {
  genetic_validation_score?: string | null;
  genetic_validation_tier: GeneticValidationTier;
  matched_disease?: string | null;
  associated_disease_count: number;
  tractability_summary: ModalityTractabilitySummary[];
  safety_liability_count: number;
  critical_organ_risks: string[];
  flags: string[];
}

export interface TargetLinkedProgramRow {
  program_id: string;
  asset_id: string;
  ticker: string;
  asset_name: string;
  is_held: boolean;
  is_watchlisted: boolean;
  program_name: string;
  modality: DrugModality;
  indication: string;
  stage: ProgramStage;
  is_lead: boolean;
  action_type: TargetActionType;
  link_notes: string;
  lead_trial_rigor_grade?: string | null;
  active_trial_count: number;
  halted_trial_count: number;
}

export interface TargetHubRow {
  target: BiologicalTarget;
  biology_summary?: TargetBiologySummary | null;
  linked_programs: TargetLinkedProgramRow[];
  literature_count: number;
}

export interface TargetHubResponse {
  targets: TargetHubRow[];
  pathways: string[];
  total_programs_linked: number;
  total_papers: number;
}

export type PublicationSource =
  | 'pub_med'
  | 'pmc'
  | 'bio_rxiv'
  | 'med_rxiv'
  | 'preprint'
  | 'other';

export const PUBLICATION_SOURCE_LABELS: Record<PublicationSource, string> = {
  pub_med: 'PubMed',
  pmc: 'PMC',
  bio_rxiv: 'bioRxiv',
  med_rxiv: 'medRxiv',
  preprint: 'Preprint',
  other: 'Journal',
};

export interface PreclinicalRigorChecklist {
  sample_size_justified?: boolean | null;
  randomized?: boolean | null;
  blinded_assessment?: boolean | null;
  independent_replication?: boolean | null;
  human_primary_cells_or_pdx?: boolean | null;
  dose_response_and_pk_pd?: boolean | null;
  peer_reviewed?: boolean | null;
  notes: string;
}

export type PreclinicalRigorGrade = 'A' | 'B' | 'C' | 'D' | 'F';

export interface PreclinicalRigorSummary {
  score: string;
  grade: PreclinicalRigorGrade;
  evaluated_count: number;
  passed_count: number;
  total_criteria: number;
  red_flags: string[];
}

export interface LiteratureSearchHit {
  external_key: string;
  pmid?: string | null;
  pmcid?: string | null;
  doi?: string | null;
  source: PublicationSource;
  title: string;
  authors: string;
  journal?: string | null;
  pub_year?: number | null;
  published_date?: string | null;
  abstract_text?: string | null;
  cited_by_count: number;
  is_open_access: boolean;
  is_preprint: boolean;
  url?: string | null;
}

export interface LiteraturePaper extends LiteratureSearchHit {
  id: string;
  asset_id?: string | null;
  program_id?: string | null;
  target_id?: string | null;
  nct_id?: string | null;
  query_tag?: string | null;
  preclinical_rigor?: PreclinicalRigorChecklist | null;
  rigor_summary?: PreclinicalRigorSummary | null;
  created_at: string;
  updated_at: string;
}

export interface TargetDetailResponse {
  target: BiologicalTarget;
  biology_summary?: TargetBiologySummary | null;
  linked_programs: TargetLinkedProgramRow[];
  literature: LiteraturePaper[];
}

export interface SyncLiteratureResponse {
  synced: number;
  queries_run: string[];
  errors: string[];
  papers: LiteraturePaper[];
}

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

// ---- Opportunity Discovery Radar ----

export type DiscoveryFeedKind =
  | 'conviction_cluster'
  | 'schedule_13dg'
  | 'trial_inflection'
  | 'specialist_dislocation';

export type DiscoveryStateKind = 'dismissed' | 'snoozed';

export type TrialInflectionKind = 'new_randomized_p2b3' | 'pivotal_window_3_to_12m';

export interface DiscoveryCandidateState {
  candidate_key: string;
  ticker: string | null;
  state: DiscoveryStateKind;
  snooze_until: string | null;
  reason: string;
  updated_at: string;
}

export interface Discovery13dgFiling {
  accession_number: string;
  fund_id: string;
  fund_short_name: string;
  form_type: string;
  filing_date: string;
  subject_company: string;
  cusip: string | null;
  ticker: string | null;
  ownership_pct: string | null;
  is_activist: boolean;
  sec_url: string;
  fetched_at: string;
}

export interface DiscoveryTrialInflection {
  nct_id: string;
  brief_title: string;
  sponsor_name: string;
  ticker: string | null;
  phase: string;
  overall_status: string;
  inflection_kind: TrialInflectionKind;
  conditions: string[];
  interventions: string[];
  enrollment: number | null;
  start_date: string | null;
  primary_completion_date: string | null;
  allocation: string | null;
  fetched_at: string;
}

export interface ConvictionClusterDetail {
  cusip: string;
  specialist_holders_count: number;
  new_or_big_add_count: number;
  high_conviction_count: number;
  max_fund_weight_pct: string;
  total_specialist_value_usd: string;
  funds: ConsensusFundBrief[];
}

export interface Schedule13dgDetail {
  filings: Discovery13dgFiling[];
  latest_filing_date: string;
  max_ownership_pct: string | null;
  has_activist_13d: boolean;
  days_since_latest: number;
}

export interface TrialInflectionDetail {
  trials: DiscoveryTrialInflection[];
  nearest_primary_completion: string | null;
  has_new_randomized_p2b3: boolean;
  has_pivotal_window: boolean;
}

export interface DislocationDetail {
  return_90d_pct: string;
  drawdown_from_90d_high_pct: string | null;
  latest_price: string;
  price_90d_ago: string;
  runway_months: string | null;
  is_cash_flow_positive: boolean;
  specialist_holders_count: number;
  max_fund_weight_pct: string;
  forensics_distress: string;
}

export interface DiscoveryCandidate {
  candidate_key: string;
  ticker: string | null;
  cusip: string | null;
  name: string;
  asset_id: string | null;
  is_held: boolean;
  in_watchlist: boolean;
  primary_feed: DiscoveryFeedKind;
  feeds: DiscoveryFeedKind[];
  signal_score: number;
  headline: string;
  conviction_cluster: ConvictionClusterDetail | null;
  schedule_13dg: Schedule13dgDetail | null;
  trial_inflection: TrialInflectionDetail | null;
  dislocation: DislocationDetail | null;
  hidden_state: DiscoveryCandidateState | null;
  scorecard: ScorecardCompactSummary | null;
}

export interface DiscoveryFeedCounts {
  total: number;
  conviction_cluster: number;
  schedule_13dg: number;
  trial_inflection: number;
  specialist_dislocation: number;
  hidden_count: number;
}

export interface DiscoveryRadarResponse {
  as_of: string;
  last_13dg_sync_at: string | null;
  last_trials_sync_at: string | null;
  counts: DiscoveryFeedCounts;
  candidates: DiscoveryCandidate[];
}

export interface DiscoverySyncResponse {
  synced_13dg_count: number;
  synced_trials_count: number;
  warnings: string[];
  radar: DiscoveryRadarResponse;
}

export interface UpsertDiscoveryStateRequest {
  state: DiscoveryStateKind;
  snooze_days?: number;
  snooze_until?: string;
  ticker?: string;
  reason?: string;
}

export interface QuickScreenRequest {
  ticker: string;
  exchange?: string;
  asset_id?: string;
  watchlist_id?: string;
  cik?: string;
  sponsor_name?: string;
  nct_id?: string;
}

export interface QuickScreenSyncSummary {
  quote_synced: boolean;
  fundamentals_synced: boolean;
  filings_count: number;
  filing_docs_cached: number;
  xbrl_synced: boolean;
  trials_tracked: number;
  warnings: string[];
}

export interface QuickScreenResponse {
  asset: Asset;
  watchlist_id: string;
  watchlist_name: string;
  scorecard: InvestmentScorecard;
  sync_summary: QuickScreenSyncSummary;
}
