import type { TrialReadout } from './clinicalEvidence';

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

export type FinancingEventKind =
  | 'public_offering'
  | 'greenshoe_exercise'
  | 'private_placement'
  | 'atm_proceeds'
  | 'debt_facility_draw';

export interface FinancingEventSignal {
  kind: FinancingEventKind;
  amount: string;
  is_net_proceeds?: boolean;
  adds_debt?: boolean;
  filing_date?: string | null;
  form_type?: string | null;
  accession_number?: string | null;
  label: string;
  evidence: string;
}

export interface ShareStructureSignal {
  pre_funded_warrant_shares?: string | null;
  reported_common_shares?: string | null;
  fully_diluted_shares?: string | null;
  filing_date?: string | null;
  accession_number?: string | null;
  evidence: string;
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
  financing_events?: FinancingEventSignal[];
  share_structure?: ShareStructureSignal | null;
  deal_economics_mentions?: string[];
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
  cash_is_pro_forma?: boolean;
  reported_cash?: string | null;
  pro_forma_cash_delta?: string | null;
  total_debt?: string | null;
  debt_is_override?: boolean;
  debt_is_pro_forma?: boolean;
  pro_forma_debt_delta?: string | null;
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
  pre_funded_warrant_shares?: string | null;
  fully_diluted_shares?: string | null;
  share_structure_note?: string | null;
  post_quarter_financings?: FinancingEventSignal[];
  period_end_date?: string | null;
}

export interface AssetRunwayResponse {
  asset_id: string;
  cik?: string | null;
  entity_name?: string | null;
  financials: BiotechFinancials | null;
  summary: RunwaySummary | null;
}
