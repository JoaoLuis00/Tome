import { request } from './api';
import type { DrugModality, ProgramStage } from './researchTypes';

// ============================================================================
// 1. Feature #8 — Silent Conviction & Buildout Engine
// ============================================================================

export type ConvictionTier =
  | 'breakout_buildout'
  | 'quiet_accumulation'
  | 'neutral'
  | 'retrenchment_warning';

export const CONVICTION_TIER_LABELS: Record<ConvictionTier, string> = {
  breakout_buildout: 'Breakout Buildout',
  quiet_accumulation: 'Quiet Accumulation',
  neutral: 'Neutral',
  retrenchment_warning: 'Retrenchment Warning',
};

export type SignalDirection = 'bullish' | 'neutral' | 'bearish';

export type SignalCategory =
  | 'ole_eap_spawn'
  | 'pull_in_upsize_divergence'
  | 'academic_iit_velocity'
  | 'commercial_cmc_hiring'
  | 'polymorph_formulation_patent';

export const SIGNAL_CATEGORY_LABELS: Record<SignalCategory, string> = {
  ole_eap_spawn: 'Mid-Trial OLE / EAP Spawn',
  pull_in_upsize_divergence: 'Pull-In + Upsize Divergence',
  academic_iit_velocity: 'Academic IIT & Tier-1 Velocity',
  commercial_cmc_hiring: 'Commercial / CMC Hiring',
  polymorph_formulation_patent: 'Polymorph / Formulation Patents',
};

export interface SignalProvenance {
  source: string;
  reference_id: string | null;
  url: string | null;
  observed_date: string | null;
  detail: string;
}

export interface ConvictionSignalCard {
  category: SignalCategory;
  direction: SignalDirection;
  title: string;
  summary: string;
  sub_score: string;
  weight: string;
  score_delta: string;
  evidence_count: number;
  provenance: SignalProvenance[];
}

export type ExtensionProgramKind =
  | 'open_label_extension'
  | 'expanded_access_program'
  | 'rollover_study';

export interface TrialRegistryRecord {
  nct_id: string;
  title: string;
  sponsor: string;
  phase: string | null;
  status: string | null;
  study_type: string | null;
  start_date: string | null;
  first_posted_date: string | null;
  primary_completion_date: string | null;
  enrollment: number | null;
  is_investigator_initiated: boolean;
  lead_institutions: string[];
  linked_parent_nct_id: string | null;
}

export interface OleEapSpawnEvent {
  nct_id: string;
  kind: ExtensionProgramKind;
  parent_nct_id: string | null;
  spawn_date: string | null;
  parent_primary_completion_date: string | null;
  days_before_readout: number | null;
  rationale: string;
}

export interface OleEapAssessment {
  spawn_detected: boolean;
  pre_readout_spawn_count: number;
  total_extension_count: number;
  events: OleEapSpawnEvent[];
  sub_score: string;
}

export interface TrialTrajectoryDelta {
  nct_id: string;
  title: string;
  previous_phase: string | null;
  current_phase: string | null;
  previous_primary_completion: string | null;
  current_primary_completion: string | null;
  previous_enrollment: number | null;
  current_enrollment: number | null;
  amended_date: string | null;
}

export type DivergenceClassification =
  | 'bullish_pull_in_upsize'
  | 'bullish_phase_expansion'
  | 'bullish_single_signal'
  | 'neutral'
  | 'mixed_signal'
  | 'bearish_single_signal'
  | 'bearish_push_out_downsize';

export const DIVERGENCE_LABELS: Record<DivergenceClassification, string> = {
  bullish_pull_in_upsize: 'Bullish Pull-In + Upsize',
  bullish_phase_expansion: 'Bullish Phase Expansion',
  bullish_single_signal: 'Bullish Single Signal',
  neutral: 'Neutral',
  mixed_signal: 'Mixed Signal',
  bearish_single_signal: 'Bearish Single Signal',
  bearish_push_out_downsize: 'Bearish Push-Out + Downsize',
};

export interface TrialDivergenceFinding {
  nct_id: string;
  date_shift_days: number | null;
  enrollment_delta: number | null;
  enrollment_delta_pct: string | null;
  phase_expanded: boolean;
  classification: DivergenceClassification;
  rationale: string;
}

export interface PullInUpsizeAssessment {
  overall_classification: DivergenceClassification;
  bullish_divergences: number;
  bearish_divergences: number;
  findings: TrialDivergenceFinding[];
  sub_score: string;
}

export interface AcademicWorkRecord {
  work_id: string;
  title: string;
  publication_date: string | null;
  publication_year: number | null;
  cited_by_count: number;
  institutions: string[];
  source_url: string | null;
  is_clinical_or_translational: boolean;
}

export interface Tier1CenterHit {
  canonical_center: string;
  iit_trial_count: number;
  academic_work_count: number;
}

export interface AcademicVelocityAssessment {
  iit_trial_count: number;
  recent_works_12m: number;
  prior_works_12m: number;
  velocity_ratio: string | null;
  distinct_tier1_centers: number;
  tier1_hits: Tier1CenterHit[];
  sub_score: string;
}

export type AtsProvider = 'greenhouse' | 'lever' | 'ashby' | 'manual';

export type JobFunctionCategory =
  | 'commercial_launch'
  | 'cmc_manufacturing'
  | 'regulatory_medical_affairs'
  | 'research_development'
  | 'general_admin';

export const JOB_FUNCTION_LABELS: Record<JobFunctionCategory, string> = {
  commercial_launch: 'Commercial Launch',
  cmc_manufacturing: 'CMC / Manufacturing',
  regulatory_medical_affairs: 'Regulatory / Med Affairs',
  research_development: 'R&D',
  general_admin: 'General & Admin',
};

export interface JobPostingRecord {
  external_id: string;
  title: string;
  department: string | null;
  location: string | null;
  posted_date: string | null;
  url: string | null;
  ats: AtsProvider;
  category: JobFunctionCategory;
}

export interface HiringBuildoutAssessment {
  total_open_roles: number;
  commercial_launch_roles: number;
  cmc_manufacturing_roles: number;
  regulatory_med_affairs_roles: number;
  rd_roles: number;
  commercial_cmc_share_pct: string;
  recent_90d_commercial_cmc_roles: number;
  days_to_pivotal_readout: number | null;
  is_pre_readout_window: boolean;
  sub_score: string;
}

export type PatentSignalKind =
  | 'polymorph_crystalline'
  | 'formulation_dosing'
  | 'salt_cocrystal'
  | 'process_chemistry_cmc'
  | 'composition_of_matter'
  | 'other';

export const PATENT_SIGNAL_LABELS: Record<PatentSignalKind, string> = {
  polymorph_crystalline: 'Polymorph / Crystalline',
  formulation_dosing: 'Formulation / Dosing',
  salt_cocrystal: 'Salt / Co-Crystal',
  process_chemistry_cmc: 'Process Chemistry / CMC',
  composition_of_matter: 'Composition of Matter',
  other: 'Other',
};

export interface PatentFilingRecord {
  patent_number: string;
  title: string;
  abstract_text: string | null;
  assignee: string | null;
  filing_date: string | null;
  grant_date: string | null;
  kind: PatentSignalKind;
  url: string | null;
}

export interface PatentLockInAssessment {
  total_patents_reviewed: number;
  polymorph_crystalline_count: number;
  formulation_dosing_count: number;
  salt_cocrystal_count: number;
  process_cmc_count: number;
  recent_24m_cmc_lockin_count: number;
  sub_score: string;
}

export interface SilentConvictionInput {
  program_name: string;
  sponsor_name: string;
  as_of_date: string;
  pivotal_readout_date: string | null;
  trials: TrialRegistryRecord[];
  trial_deltas: TrialTrajectoryDelta[];
  academic_works: AcademicWorkRecord[];
  job_postings: JobPostingRecord[];
  patents: PatentFilingRecord[];
}

export interface SilentConvictionReport {
  program_name: string;
  sponsor_name: string;
  as_of_date: string;
  conviction_score: string;
  tier: ConvictionTier;
  bullish_signal_count: number;
  bearish_signal_count: number;
  ole_eap_detection: OleEapAssessment;
  divergence_assessment: PullInUpsizeAssessment;
  academic_velocity: AcademicVelocityAssessment;
  hiring_buildout: HiringBuildoutAssessment;
  patent_lockin: PatentLockInAssessment;
  signal_cards: ConvictionSignalCard[];
  summary: string;
}

export interface ProgramSilentConvictionResponse {
  program_id: string;
  input: SilentConvictionInput | null;
  report: SilentConvictionReport | null;
  updated_at: string | null;
}

// ============================================================================
// 2. Feature #9 — Apex Specialist Cap-Table Cornering Forensics
// ============================================================================

export type ApexTier = 'tier1_apex' | 'tier2_specialist';

export const APEX_TIER_LABELS: Record<ApexTier, string> = {
  tier1_apex: 'Tier-1 Apex',
  tier2_specialist: 'Tier-2 Specialist',
};

export interface ApexSpecialistFund {
  cik: string;
  name: string;
  short_name: string;
  tier: ApexTier;
  weight: string;
  aliases: string[];
}

export interface ApexSpecialistsListResponse {
  count: number;
  specialists: ApexSpecialistFund[];
}

export type BlockerCap = 'cap499' | 'cap999' | 'cap1999' | { custom: string };

export interface SpecialistHoldingInput {
  fund_name: string;
  cik?: string | null;
  reported_form: string;
  filing_date?: string | null;
  common_shares: string;
  pre_funded_warrant_shares?: string;
  convertible_preferred_shares?: string;
  standard_warrant_shares?: string;
  blocker_cap?: BlockerCap | null;
  reported_beneficial_pct?: string | null;
}

export interface TrueEconomicOwnership {
  fund_name: string;
  matched_apex_fund: string | null;
  apex_tier: ApexTier | null;
  apex_weight: string;
  common_shares: string;
  pre_funded_warrant_shares: string;
  convertible_preferred_shares: string;
  standard_warrant_shares: string;
  total_economic_shares: string;
  fully_diluted_economic_shares: string;
  blocker_cap_pct: string | null;
  reported_beneficial_pct: string;
  true_economic_ownership_pct: string;
  hidden_economic_overhang_pct: string;
  blocker_cap_detected: boolean;
}

export type FinancingQuality =
  | 'apex_zero_warrant_premium_pipe'
  | 'clean_follow_on'
  | 'neutral_offering'
  | 'toxic_warrant_overhang';

export const FINANCING_QUALITY_LABELS: Record<FinancingQuality, string> = {
  apex_zero_warrant_premium_pipe: 'Apex Zero-Warrant Premium PIPE',
  clean_follow_on: 'Clean Follow-On',
  neutral_offering: 'Neutral Offering',
  toxic_warrant_overhang: 'Toxic Warrant Overhang',
};

export interface FinancingEventInput {
  filing_date: string;
  form_type: string;
  offering_price: string;
  prior_close_price: string;
  gross_proceeds_usd?: string | null;
  warrant_coverage_pct: string;
  pre_funded_warrant_only?: boolean;
  participating_funds?: string[];
  accession_number?: string | null;
}

export interface FinancingQualityAssessment {
  filing_date: string;
  form_type: string;
  quality: FinancingQuality;
  discount_or_premium_pct: string;
  warrant_coverage_pct: string;
  apex_participants: string[];
  apex_participant_count: number;
  score_delta: string;
  rationale: string;
}

export type ExecutiveRole =
  | 'ceo'
  | 'cmo'
  | 'cso'
  | 'cfo'
  | 'board_director'
  | 'other_officer';

export const EXECUTIVE_ROLE_LABELS: Record<ExecutiveRole, string> = {
  ceo: 'CEO',
  cmo: 'CMO',
  cso: 'CSO',
  cfo: 'CFO',
  board_director: 'Board Director',
  other_officer: 'Officer',
};

export interface InsiderBuyInput {
  filing_date: string;
  insider_name: string;
  role: ExecutiveRole;
  shares_purchased: string;
  price_per_share: string;
  total_value_usd?: string;
  is_10b5_1_plan: boolean;
  is_open_market_purchase: boolean;
  accession_number?: string | null;
}

export interface CicRetention8kInput {
  filing_date: string;
  accession_number: string;
  has_item_502: boolean;
  is_cic_or_retention_agreement: boolean;
  accelerated_vesting_on_cic?: boolean;
  covered_roles?: ExecutiveRole[];
  summary: string;
}

export type CorneringTier =
  | 'dilutive_overhang'
  | 'neutral'
  | 'emerging_specialist_interest'
  | 'high_conviction_cluster'
  | 'apex_cornered';

export const CORNERING_TIER_LABELS: Record<CorneringTier, string> = {
  apex_cornered: 'Apex Cornered',
  high_conviction_cluster: 'High-Conviction Cluster',
  emerging_specialist_interest: 'Emerging Specialist Interest',
  neutral: 'Neutral',
  dilutive_overhang: 'Dilutive Overhang',
};

export type CorneringAlertSeverity = 'info' | 'medium' | 'high';

export type CorneringAlertKind =
  | 'multi_apex_cluster'
  | 'hidden_blocker_overhang'
  | 'apex_zero_warrant_premium_pipe'
  | 'toxic_warrant_overhang'
  | 'non10b51_executive_open_market_buy'
  | 'cic_retention8k_signal';

export interface CorneringAlert {
  kind: CorneringAlertKind;
  severity: CorneringAlertSeverity;
  title: string;
  detail: string;
}

export interface CorneringScoreComponents {
  cluster_score: string;
  economic_float_score: string;
  blocker_overhang_bonus: string;
  financing_score_delta: string;
  executive_buy_bonus: string;
  cic_8k_bonus: string;
}

export interface CapTableForensicsInput {
  ticker: string;
  basic_shares_outstanding: string;
  holdings: SpecialistHoldingInput[];
  financings: FinancingEventInput[];
  insider_buys: InsiderBuyInput[];
  cic_8k_events: CicRetention8kInput[];
}

export interface CapTableCorneringReport {
  ticker: string;
  cornering_score: string;
  tier: CorneringTier;
  apex_fund_count: number;
  tier1_apex_count: number;
  total_reported_apex_pct: string;
  total_true_economic_apex_pct: string;
  total_hidden_overhang_pct: string;
  ownership_breakdown: TrueEconomicOwnership[];
  financing_assessments: FinancingQualityAssessment[];
  qualifying_executive_buys: InsiderBuyInput[];
  qualifying_cic_events: CicRetention8kInput[];
  alerts: CorneringAlert[];
  score_components: CorneringScoreComponents;
}

export interface CompanyCapTableForensicsResponse {
  ticker: string;
  input: CapTableForensicsInput | null;
  report: CapTableCorneringReport | null;
  updated_at: string | null;
}

// ============================================================================
// 3. Feature #10A — Event-Driven Shockwave Hunter
// ============================================================================

export type ReadoutOutcome =
  | 'positive_efficacy'
  | 'efficacy_failure'
  | 'on_target_safety_blowup'
  | 'off_target_safety_blowup'
  | 'pk_formulation_failure';

export const READOUT_OUTCOME_LABELS: Record<ReadoutOutcome, string> = {
  positive_efficacy: 'Positive Efficacy',
  efficacy_failure: 'Efficacy Failure',
  on_target_safety_blowup: 'On-Target Safety Blowup',
  off_target_safety_blowup: 'Off-Target Safety Blowup',
  pk_formulation_failure: 'PK / Formulation Failure',
};

export type DeliveryPkProfile =
  | 'oral_systemic'
  | 'oral_cns_penetrant'
  | 'oral_gut_restricted'
  | 'iv_systemic'
  | 'subcutaneous_depot'
  | 'intrathecal_cns'
  | 'inhaled_local'
  | 'targeted_adc_conjugate'
  | 'lipid_nanoparticle'
  | 'other';

export const DELIVERY_PK_LABELS: Record<DeliveryPkProfile, string> = {
  oral_systemic: 'Oral Systemic',
  oral_cns_penetrant: 'Oral CNS-Penetrant',
  oral_gut_restricted: 'Oral Gut-Restricted',
  iv_systemic: 'IV Systemic',
  subcutaneous_depot: 'Subcutaneous Depot',
  intrathecal_cns: 'Intrathecal CNS',
  inhaled_local: 'Inhaled Local',
  targeted_adc_conjugate: 'Targeted ADC Conjugate',
  lipid_nanoparticle: 'Lipid Nanoparticle',
  other: 'Other',
};

export type TargetPathwayOverlap =
  | 'exact_target'
  | 'same_target_distinct_binding'
  | 'same_pathway_upstream_downstream'
  | 'related_indication_distinct_target';

export const TARGET_OVERLAP_LABELS: Record<TargetPathwayOverlap, string> = {
  exact_target: 'Exact Target',
  same_target_distinct_binding: 'Same Target (Distinct Binding)',
  same_pathway_upstream_downstream: 'Same Pathway (Up/Downstream)',
  related_indication_distinct_target: 'Related Indication (Distinct Target)',
};

export type ShockwavePeerClassification =
  | 'sympathy_crash_opportunity'
  | 'validation_tailwind'
  | 'read_through_risk'
  | 'neutral_peer';

export const SHOCKWAVE_CLASS_LABELS: Record<ShockwavePeerClassification, string> = {
  sympathy_crash_opportunity: 'Sympathy-Crash Opportunity',
  validation_tailwind: 'Validation Tailwind',
  read_through_risk: 'Read-Through Risk',
  neutral_peer: 'Neutral Peer',
};

export interface ShockwavePeerInput {
  ticker: string;
  company_name: string;
  program_name: string;
  target: string;
  pathway: string;
  indication: string;
  modality: DrugModality;
  delivery_pk: DeliveryPkProfile;
  target_overlap: TargetPathwayOverlap;
  stock_drawdown_pct: string;
  selectivity_ratio?: string | null;
  differentiation_notes?: string[];
}

export interface ShockwaveEventInput {
  event_ticker: string;
  event_program: string;
  target: string;
  pathway: string;
  indication: string;
  outcome: ReadoutOutcome;
  event_modality: DrugModality;
  event_delivery_pk: DeliveryPkProfile;
  event_selectivity_ratio?: string | null;
  failure_mechanism_notes?: string | null;
  peers: ShockwavePeerInput[];
}

export interface ShockwavePeerAssessment {
  ticker: string;
  company_name: string;
  program_name: string;
  classification: ShockwavePeerClassification;
  stock_drawdown_pct: string;
  selectivity_mismatch_score: string;
  shockwave_alpha_score: string;
  mechanistic_rationale: string[];
}

export interface ShockwaveScanReport {
  event_ticker: string;
  event_program: string;
  target: string;
  pathway: string;
  indication: string;
  outcome: ReadoutOutcome;
  sympathy_crash_count: number;
  validation_tailwind_count: number;
  read_through_risk_count: number;
  neutral_peer_count: number;
  top_alpha_opportunity: string | null;
  assessments: ShockwavePeerAssessment[];
}

export interface SavedShockwaveScanResponse {
  id: string;
  label: string;
  input: ShockwaveEventInput;
  report: ShockwaveScanReport;
  updated_at: string;
}

export interface ShockwaveScansListResponse {
  count: number;
  scans: SavedShockwaveScanResponse[];
}

// ============================================================================
// 4. Feature #10B — Big Pharma Shelf-Arbitrage Provenance Auditor
// ============================================================================

export type ProvenanceSignalSource =
  | 'pubchem_inchikey'
  | 'pubchem_synonym'
  | 'clinical_trials_other_name'
  | 'clinical_trials_prior_sponsor'
  | 'uspto_patent_assignment';

export const PROVENANCE_SOURCE_LABELS: Record<ProvenanceSignalSource, string> = {
  pubchem_inchikey: 'PubChem InChIKey',
  pubchem_synonym: 'PubChem Synonym',
  clinical_trials_other_name: 'CT.gov Other Name',
  clinical_trials_prior_sponsor: 'CT.gov Prior Sponsor',
  uspto_patent_assignment: 'USPTO Patent Assignment',
};

export interface ProvenanceEvidence {
  source: ProvenanceSignalSource;
  matched_sponsor: string;
  canonical_big_pharma: string;
  identifier: string;
  detail: string;
}

export type ShelvingReason =
  | 'non_scientific_shelving'
  | 'scientific_failure'
  | 'unknown';

export const SHELVING_REASON_LABELS: Record<ShelvingReason, string> = {
  non_scientific_shelving: 'Non-Scientific Shelving',
  scientific_failure: 'Scientific Failure',
  unknown: 'Unknown',
};

export type NonScientificDriver =
  | 'merger_portfolio_overlap'
  | 'therapeutic_area_exit'
  | 'ftc_divestiture'
  | 'commercial_sizing_or_patent_life'
  | 'strategic_reprioritization';

export const NON_SCIENTIFIC_DRIVER_LABELS: Record<NonScientificDriver, string> = {
  merger_portfolio_overlap: 'M&A Portfolio Overlap',
  therapeutic_area_exit: 'Therapeutic Area Exit',
  ftc_divestiture: 'FTC Divestiture',
  commercial_sizing_or_patent_life: 'Commercial Sizing / Patent Life',
  strategic_reprioritization: 'Strategic Reprioritization',
};

export interface PatentTransferHop {
  patent_or_application_id: string;
  assignor: string;
  assignee: string;
  recorded_date?: string | null;
  conveyance_text?: string;
}

export interface PriorClinicalTrialRecord {
  nct_id: string;
  lead_sponsor: string;
  collaborators?: string[];
  other_names?: string[];
  max_phase: ProgramStage;
  overall_status?: string;
  why_stopped?: string | null;
}

export interface ShelfProvenanceInput {
  current_ticker: string;
  current_sponsor: string;
  program_name: string;
  inchikey?: string | null;
  synonyms: string[];
  prior_trials: PriorClinicalTrialRecord[];
  patent_transfers: PatentTransferHop[];
  current_stage: ProgramStage;
  highest_derisked_phase_at_shelving?: ProgramStage | null;
  shelving_notes: string[];
  is_focused_biotech_acquirer: boolean;
  upfront_deal_value_usd_m?: string | null;
}

export interface ShelfArbitrageReport {
  current_ticker: string;
  current_sponsor: string;
  program_name: string;
  big_pharma_origin_detected: boolean;
  ancestral_big_pharma: string[];
  matched_evidence: ProvenanceEvidence[];
  shelving_reason: ShelvingReason;
  non_scientific_drivers: NonScientificDriver[];
  highest_derisked_phase: ProgramStage;
  shelf_arbitrage_score: string;
  rationale: string[];
}

export interface ProgramShelfProvenanceResponse {
  program_id: string;
  input: ShelfProvenanceInput | null;
  report: ShelfArbitrageReport | null;
  updated_at: string | null;
}

// ============================================================================
// Typed API Client
// ============================================================================

export const phase9cApi = {
  // Feature #8: Silent Conviction
  evaluateSilentConviction: (input: SilentConvictionInput) =>
    request<SilentConvictionReport>('/api/research/silent-conviction/evaluate', {
      method: 'POST',
      body: JSON.stringify(input),
    }),

  getProgramSilentConviction: (programId: string) =>
    request<ProgramSilentConvictionResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/silent-conviction`,
    ),

  putProgramSilentConviction: (programId: string, input: SilentConvictionInput) =>
    request<ProgramSilentConvictionResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/silent-conviction`,
      {
        method: 'PUT',
        body: JSON.stringify(input),
      },
    ),

  // Feature #9: Apex Specialist Cap-Table Forensics
  listApexSpecialists: (params?: { tier?: ApexTier; q?: string }) => {
    const sp = new URLSearchParams();
    if (params?.tier) sp.set('tier', params.tier);
    if (params?.q?.trim()) sp.set('q', params.q.trim());
    const qs = sp.toString();
    return request<ApexSpecialistsListResponse>(
      `/api/research/captable/apex-specialists${qs ? `?${qs}` : ''}`,
    );
  },

  evaluateCapTable: (input: CapTableForensicsInput) =>
    request<CapTableCorneringReport>('/api/research/captable/evaluate', {
      method: 'POST',
      body: JSON.stringify(input),
    }),

  getCompanyCapTableForensics: (ticker: string) =>
    request<CompanyCapTableForensicsResponse>(
      `/api/research/companies/${encodeURIComponent(ticker)}/captable-forensics`,
    ),

  putCompanyCapTableForensics: (ticker: string, input: CapTableForensicsInput) =>
    request<CompanyCapTableForensicsResponse>(
      `/api/research/companies/${encodeURIComponent(ticker)}/captable-forensics`,
      {
        method: 'PUT',
        body: JSON.stringify(input),
      },
    ),

  // Feature #10A: Event-Driven Shockwave Hunter
  scanShockwave: (input: ShockwaveEventInput) =>
    request<ShockwaveScanReport>('/api/research/shockwave/scan', {
      method: 'POST',
      body: JSON.stringify(input),
    }),

  listShockwaveScans: () =>
    request<ShockwaveScansListResponse>('/api/research/shockwave/scans'),

  saveShockwaveScan: (body: { id?: string; label?: string; input: ShockwaveEventInput }) =>
    request<SavedShockwaveScanResponse>('/api/research/shockwave/scans', {
      method: 'POST',
      body: JSON.stringify(body),
    }),

  deleteShockwaveScan: (id: string) =>
    request<void>(`/api/research/shockwave/scans/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),

  // Feature #10B: Big Pharma Shelf-Arbitrage Provenance
  evaluateShelfArbitrage: (input: ShelfProvenanceInput) =>
    request<ShelfArbitrageReport>('/api/research/shelf-arbitrage/evaluate', {
      method: 'POST',
      body: JSON.stringify(input),
    }),

  getProgramShelfProvenance: (programId: string) =>
    request<ProgramShelfProvenanceResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/shelf-provenance`,
    ),

  putProgramShelfProvenance: (programId: string, input: ShelfProvenanceInput) =>
    request<ProgramShelfProvenanceResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/shelf-provenance`,
      {
        method: 'PUT',
        body: JSON.stringify(input),
      },
    ),
};
