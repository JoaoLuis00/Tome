import { request } from './api';
import type {
  ForensicsRiskTier,
  ForensicsSeverity,
  GeneticDirectionality,
  PkPdCoverageTier,
} from './forensicsTypes';
import type {
  DrugModality,
  TargetActionType,
  TargetGeneticConstraint,
  TargetSafetyLiability,
  TherapeuticArea,
} from './researchTypes';

// ============================================================================
// 1. Modality PK/PD Window Simulator
// ============================================================================

export type PkPdModalityKey =
  | 'small_molecule'
  | 'monoclonal_antibody'
  | 'adc'
  | 'oligonucleotide';

export const PKPD_MODALITY_LABELS: Record<PkPdModalityKey, string> = {
  small_molecule: 'Small Molecule',
  monoclonal_antibody: 'Monoclonal Antibody',
  adc: 'ADC',
  oligonucleotide: 'Oligonucleotide',
};

export interface SmallMoleculePkPdSpec {
  modality: 'small_molecule';
  fu_plasma: string;
  kpuu: string;
  half_life_hours: string;
  dosing_interval_hours: string;
  cmax_total_nm: string;
  cmin_total_nm: string;
  biochemical_ic50_nm: string;
  cellular_ic50_nm: string;
  hill_n?: string;
  free_noael_nm?: string | null;
  herg_ic50_nm?: string | null;
}

export interface MonoclonalAntibodyPkPdSpec {
  modality: 'monoclonal_antibody';
  fu_plasma: string;
  kpuu: string;
  fcrn_half_life_days: string;
  dosing_interval_hours: string;
  cmax_total_nm: string;
  cmin_total_nm: string;
  tmdd_threshold_nm?: string | null;
  biochemical_ic50_nm: string;
  cellular_ic50_nm: string;
  hill_n?: string;
  free_noael_nm?: string | null;
}

export interface AdcPkPdSpec {
  modality: 'adc';
  fu_plasma: string;
  kpuu: string;
  half_life_hours: string;
  dosing_interval_hours: string;
  cmax_total_nm: string;
  cmin_total_nm: string;
  dar: string;
  payload_free_ic50_nm: string;
  biochemical_ic50_nm: string;
  hill_n?: string;
  free_noael_nm?: string | null;
  herg_ic50_nm?: string | null;
}

export interface OligonucleotidePkPdSpec {
  modality: 'oligonucleotide';
  fu_plasma: string;
  kpuu: string;
  tissue_half_life_days: string;
  hepatic_uptake_ratio: string;
  dosing_interval_hours: string;
  cmax_total_nm: string;
  cmin_total_nm: string;
  biochemical_ic50_nm: string;
  cellular_ic50_nm: string;
  hill_n?: string;
  free_noael_nm?: string | null;
}

export type ModalityPkPdSpec =
  | SmallMoleculePkPdSpec
  | MonoclonalAntibodyPkPdSpec
  | AdcPkPdSpec
  | OligonucleotidePkPdSpec;

export interface PkPdCurvePoint {
  step_index: number;
  time_hours: string;
  phase_fraction: string;
  total_conc_nm: string;
  unbound_plasma_nm: string;
  unbound_compartment_nm: string;
  receptor_occupancy_pct: string;
}

export type PkPdAlertSeverity = 'info' | 'warning' | 'critical';

export interface PkPdWindowAlert {
  code: string;
  title: string;
  severity: PkPdAlertSeverity;
  message: string;
}

export interface PkPdSimulationResult {
  modality: string;
  effective_half_life_hours: string;
  dosing_interval_hours: string;
  elimination_rate_ke_per_hour: string;
  accumulation_ratio: string;
  cmax_unbound_plasma_nm: string;
  cmin_unbound_plasma_nm: string;
  cmax_unbound_compartment_nm: string;
  cmin_unbound_compartment_nm: string;
  ro_peak_pct: string;
  ro_trough_pct: string;
  cmin_u_over_cellular_ic50: string;
  biochemical_to_cellular_shift: string;
  ti_free_noael: string | null;
  ti_free_herg: string | null;
  ti_free_min: string | null;
  ppb_compartment_mirage: boolean;
  coverage_tier: PkPdCoverageTier;
  alerts: PkPdWindowAlert[];
  curve: PkPdCurvePoint[];
}

export type CnsPermeabilityTier = 'high' | 'moderate' | 'low';

export interface PubChemCompoundProperties {
  cid: number;
  query_name: string;
  molecular_weight_da: string | null;
  xlogp: string | null;
  tpsa: string | null;
  hbond_donor_count: number | null;
  hbond_acceptor_count: number | null;
  canonical_smiles: string | null;
  inchikey: string | null;
  cns_mpo_score: string | null;
  bbb_permeability_tier: CnsPermeabilityTier;
  estimated_kpuu: string;
}

export interface ChEmblAssayPotencySplit {
  target_chembl_id: string | null;
  biochemical_median_ic50_nm: string | null;
  biochemical_best_ic50_nm: string | null;
  biochemical_sample_count: number;
  cellular_median_ic50_nm: string | null;
  cellular_best_ic50_nm: string | null;
  cellular_sample_count: number;
  biochemical_to_cellular_shift: string | null;
}

export interface PutProgramPkPdSpecRequest {
  spec: ModalityPkPdSpec;
  pubchem?: PubChemCompoundProperties | null;
  chembl_split?: ChEmblAssayPotencySplit | null;
}

export interface ProgramPkPdSpecResponse {
  program_id: string;
  spec: ModalityPkPdSpec | null;
  pubchem: PubChemCompoundProperties | null;
  chembl_split: ChEmblAssayPotencySplit | null;
  simulation: PkPdSimulationResult | null;
  updated_at: string | null;
}

// ============================================================================
// 2. Surrogate Biomarker Registry, 4-Link Translational Chain & Preclinical Rubric
// ============================================================================

export type SurrogateTherapeuticArea =
  | 'oncology'
  | 'cns_neurology'
  | 'cardiometabolic'
  | 'immunology'
  | 'rare_disease'
  | 'liver_mash';

export const SURROGATE_TA_LABELS: Record<SurrogateTherapeuticArea, string> = {
  oncology: 'Oncology',
  cns_neurology: 'CNS / Neurology',
  cardiometabolic: 'Cardiometabolic',
  immunology: 'Immunology',
  rare_disease: 'Rare Disease',
  liver_mash: 'Liver / MASH',
};

export type FdaPrecedentStrength =
  | 'validated'
  | 'reasonably_likely'
  | 'exploratory'
  | 'failed_historical';

export const FDA_PRECEDENT_LABELS: Record<FdaPrecedentStrength, string> = {
  validated: 'Validated (Full)',
  reasonably_likely: 'Reasonably Likely (AA)',
  exploratory: 'Exploratory',
  failed_historical: 'Failed Historical',
};

export interface HistoricalClassMiss {
  drug_or_class: string;
  biomarker_outcome: string;
  clinical_outcome: string;
  year?: number | null;
}

export interface SurrogateCalibrationEntry {
  id: string;
  biomarker_name: string;
  aliases: string[];
  therapeutic_area: SurrogateTherapeuticArea;
  indication_context: string;
  clinical_endpoint: string;
  r_squared_to_clinical: string;
  fda_precedent_strength: FdaPrecedentStrength;
  historical_class_misses: HistoricalClassMiss[];
  rationale: string;
}

export interface SurrogatesListResponse {
  count: number;
  surrogates: SurrogateCalibrationEntry[];
}

export type TranslationalLink =
  | 'free_drug_exposure'
  | 'target_engagement'
  | 'pd_biomarker_modulation'
  | 'biomarker_to_clinical_surrogacy';

export const TRANSLATIONAL_LINK_SHORT_LABELS: Record<TranslationalLink, string> = {
  free_drug_exposure: '1. Exposure',
  target_engagement: '2. Disease-Tissue RO',
  pd_biomarker_modulation: '3. PD Biomarker',
  biomarker_to_clinical_surrogacy: '4. Clinical Surrogacy',
};

export type LinkStatus = 'strong' | 'moderate' | 'weak' | 'broken' | 'unverified';

export type TranslationalConfidenceTier = 'high' | 'moderate' | 'low' | 'critical_risk';

export const CONFIDENCE_TIER_LABELS: Record<TranslationalConfidenceTier, string> = {
  high: 'High Confidence',
  moderate: 'Moderate Confidence',
  low: 'Low Confidence',
  critical_risk: 'Critical Risk',
};

export interface Link1ExposureInput {
  cmin_u_over_ic90?: string | null;
  cmin_u_over_ic50?: string | null;
  tissue_kp_uu?: string | null;
  requires_cns_penetration: boolean;
  measured_in_humans: boolean;
  notes: string;
}

export interface Link2TargetEngagementInput {
  receptor_occupancy_pct?: string | null;
  target_threshold_pct?: string | null;
  direct_disease_tissue_assay: boolean;
  measured_in_humans: boolean;
  notes: string;
}

export interface Link3PdBiomarkerInput {
  biomarker_name: string;
  observed_modulation_pct?: string | null;
  meaningful_threshold_pct?: string | null;
  dose_response_confirmed: boolean;
  placebo_adjusted_stat_sig: boolean;
  assay_reproducible: boolean;
  notes: string;
}

export interface Link4SurrogacyInput {
  surrogate_id_or_name?: string | null;
  r_squared_override?: string | null;
  fda_precedent_override?: FdaPrecedentStrength | null;
  prior_class_biomarker_hits_with_clinical_miss: HistoricalClassMiss[];
  genetic_causal_validation: boolean;
  notes: string;
}

export interface TranslationalChainInput {
  program_name: string;
  link1_exposure: Link1ExposureInput;
  link2_target_engagement: Link2TargetEngagementInput;
  link3_pd_biomarker: Link3PdBiomarkerInput;
  link4_surrogacy: Link4SurrogacyInput;
}

export interface TranslationalLinkAssessment {
  link: TranslationalLink;
  score: string;
  status: LinkStatus;
  evidence_summary: string;
  gaps: string[];
}

export type SurrogacyAlertSeverity = 'critical' | 'high' | 'moderate';

export type TranslationalAlertKind =
  | 'prior_biomarker_hit_clinical_miss'
  | 'cns_exposure_mismatch'
  | 'peripheral_only_target_engagement'
  | 'unverified_human_translation'
  | 'weak_surrogate_correlation';

export interface TranslationalAlert {
  kind: TranslationalAlertKind;
  severity: SurrogacyAlertSeverity;
  title: string;
  detail: string;
}

export interface TranslationalChainAudit {
  program_name: string;
  links: TranslationalLinkAssessment[];
  weakest_link: TranslationalLink;
  weakest_link_score: string;
  overall_confidence_score: string;
  overall_tier: TranslationalConfidenceTier;
  resolved_surrogate_id: string | null;
  alerts: TranslationalAlert[];
}

export interface ProgramTranslationalChainResponse {
  program_id: string;
  input: TranslationalChainInput | null;
  audit: TranslationalChainAudit | null;
  updated_at: string | null;
}

export type PreclinicalDosingRegimen =
  | 'therapeutic_established_disease'
  | 'early_intervention'
  | 'prophylactic'
  | 'unknown';

export const PRECLINICAL_DOSING_LABELS: Record<PreclinicalDosingRegimen, string> = {
  therapeutic_established_disease: 'Therapeutic (Established Disease)',
  early_intervention: 'Early Intervention',
  prophylactic: 'Prophylactic (Pre-Disease Trap)',
  unknown: 'Unknown',
};

export type PreclinicalAnimalModel =
  | 'humanized_transgenic'
  | 'pdx'
  | 'syngeneic'
  | 'orthotopic'
  | 'subcutaneous_xenograft'
  | 'chemical_induced'
  | 'in_vitro_only'
  | 'unknown';

export const PRECLINICAL_MODEL_LABELS: Record<PreclinicalAnimalModel, string> = {
  humanized_transgenic: 'Humanized Transgenic',
  pdx: 'Patient-Derived Xenograft (PDX)',
  syngeneic: 'Syngeneic',
  orthotopic: 'Orthotopic',
  subcutaneous_xenograft: 'Subcutaneous Xenograft',
  chemical_induced: 'Chemical-Induced',
  in_vitro_only: 'In Vitro Only',
  unknown: 'Unknown',
};

export interface PreclinicalStudyInput {
  study_label: string;
  dosing_regimen: PreclinicalDosingRegimen;
  mouse_to_human_auc_multiple?: string | null;
  animal_model: PreclinicalAnimalModel;
  species_target_homology_pct?: string | null;
  cross_reactivity_confirmed?: boolean | null;
  blinded?: boolean | null;
  randomized?: boolean | null;
  sample_size_per_arm?: number | null;
  power_calculation_reported?: boolean | null;
  vehicle_or_formulation_artifact: boolean;
  vehicle_notes: string;
}

export type PreclinicalTrapKind =
  | 'prophylactic_dosing'
  | 'excessive_exposure_multiple'
  | 'weak_animal_model'
  | 'species_homology_mismatch'
  | 'experimental_rigor_deficit'
  | 'vehicle_formulation_artifact';

export interface PreclinicalRedFlag {
  kind: PreclinicalTrapKind;
  severity: SurrogacyAlertSeverity;
  title: string;
  detail: string;
}

export interface PreclinicalDomainScore {
  domain_key: string;
  label: string;
  score: string;
  max_score: string;
  assessment: string;
}

export type PreclinicalTranslatabilityTier = 'high' | 'moderate' | 'low' | 'high_trap_risk';

export const PRECLINICAL_TIER_LABELS: Record<PreclinicalTranslatabilityTier, string> = {
  high: 'High Translatability',
  moderate: 'Moderate Translatability',
  low: 'Low Translatability',
  high_trap_risk: 'High Trap Risk',
};

export interface PreclinicalTrapAudit {
  study_label: string;
  rubric_score: string;
  translatability_tier: PreclinicalTranslatabilityTier;
  domain_scores: PreclinicalDomainScore[];
  red_flags: PreclinicalRedFlag[];
}

export interface ProgramPreclinicalAuditResponse {
  program_id: string;
  input: PreclinicalStudyInput | null;
  audit: PreclinicalTrapAudit | null;
  updated_at: string | null;
}

// ============================================================================
// 3. Modality-Fit Kill-Switch Matrix & Oncology Escape-Pathway Stress Tester
// ============================================================================

export type ExpressionLevel = 'none' | 'low' | 'medium' | 'high';

export interface NormalTissueExpression {
  gene_symbol: string;
  organ: string;
  tissue_name: string;
  rna_tpm?: string | null;
  protein_level?: ExpressionLevel | null;
  source: string;
}

export type ModalityFitVerdict =
  | 'strong_fit'
  | 'conditional_fit'
  | 'kill_switch_triggered'
  | 'insufficient_data';

export const MODALITY_FIT_VERDICT_LABELS: Record<ModalityFitVerdict, string> = {
  strong_fit: 'Strong Fit',
  conditional_fit: 'Conditional Fit',
  kill_switch_triggered: 'Kill-Switch Triggered',
  insufficient_data: 'Insufficient Data',
};

export type TargetLocalization =
  | 'cell_surface'
  | 'transmembrane'
  | 'secreted'
  | 'intracellular_cytoplasmic'
  | 'intracellular_nuclear'
  | 'unknown';

export const TARGET_LOCALIZATION_LABELS: Record<TargetLocalization, string> = {
  cell_surface: 'Cell Surface',
  transmembrane: 'Transmembrane',
  secreted: 'Secreted / Soluble',
  intracellular_cytoplasmic: 'Intracellular (Cytoplasmic)',
  intracellular_nuclear: 'Intracellular (Nuclear)',
  unknown: 'Unknown',
};

export type TargetFunctionClass =
  | 'enzymatic'
  | 'scaffolding_non_enzymatic'
  | 'receptor_signaling'
  | 'ion_channel'
  | 'transcription_factor'
  | 'structural'
  | 'unknown';

export const TARGET_FUNCTION_LABELS: Record<TargetFunctionClass, string> = {
  enzymatic: 'Enzymatic / Catalytic',
  scaffolding_non_enzymatic: 'Scaffolding (Non-Enzymatic)',
  receptor_signaling: 'Receptor Signaling',
  ion_channel: 'Ion Channel',
  transcription_factor: 'Transcription Factor',
  structural: 'Structural',
  unknown: 'Unknown',
};

export type AdcPayloadClass =
  | 'topo1_inhibitor'
  | 'microtubule_mmae'
  | 'microtubule_dm1'
  | 'dna_alkylator_pbd'
  | 'immunostimulatory'
  | 'other';

export const ADC_PAYLOAD_LABELS: Record<AdcPayloadClass, string> = {
  topo1_inhibitor: 'Topo1 Inhibitor (DXd / SN-38)',
  microtubule_mmae: 'Microtubule (MMAE)',
  microtubule_dm1: 'Microtubule (DM1 / DM4)',
  dna_alkylator_pbd: 'DNA Alkylator (PBD)',
  immunostimulatory: 'Immunostimulatory',
  other: 'Other Payload',
};

export type E3LigaseClass = 'crbn' | 'vhl' | 'mdm2' | 'iap' | 'other';

export const E3_LIGASE_LABELS: Record<E3LigaseClass, string> = {
  crbn: 'CRBN (Cereblon)',
  vhl: 'VHL (Von Hippel-Lindau)',
  mdm2: 'MDM2',
  iap: 'IAP',
  other: 'Other E3 Ligase',
};

export type DeliveryTissueRoute =
  | 'hepatic_gal_nac'
  | 'cns_intrathecal'
  | 'lung_inhaled'
  | 'muscle_conjugate'
  | 'ocular_intravitreal'
  | 'tumor_systemic'
  | 'systemic_other';

export const DELIVERY_ROUTE_LABELS: Record<DeliveryTissueRoute, string> = {
  hepatic_gal_nac: 'Hepatic (GalNAc)',
  cns_intrathecal: 'CNS (Intrathecal)',
  lung_inhaled: 'Lung (Inhaled)',
  muscle_conjugate: 'Muscle (TfR1/Ab Conjugate)',
  ocular_intravitreal: 'Ocular (Intravitreal)',
  tumor_systemic: 'Tumor (Systemic Extra-Hepatic)',
  systemic_other: 'Systemic (Other Extra-Hepatic)',
};

export type MrnaTurnoverRate = 'fast' | 'moderate' | 'slow' | 'unknown';

export interface TumorVsNormalExpression {
  tumor_rna_tpm?: string | null;
  tumor_protein_level?: ExpressionLevel | null;
  normal_tissues: NormalTissueExpression[];
}

export interface AdcFitParams {
  payload_class?: AdcPayloadClass | null;
  prior_line_payload_classes: AdcPayloadClass[];
  internalization_rate?: ExpressionLevel | null;
  soluble_shedding_present?: boolean | null;
  bystander_effect_expected?: boolean | null;
}

export interface ProtacFitParams {
  e3_ligase?: E3LigaseClass | null;
  e3_ligase_tissue_expression?: ExpressionLevel | null;
  hook_effect_risk?: boolean | null;
  ternary_complex_validated?: boolean | null;
}

export interface OligoFitParams {
  delivery_route?: DeliveryTissueRoute | null;
  target_organ?: string | null;
  mrna_turnover?: MrnaTurnoverRate | null;
  conjugate_or_carrier?: string | null;
}

export interface BiologicFitParams {
  is_t_cell_engager: boolean;
  soluble_decoy_or_shedding?: boolean | null;
  high_circulating_antigen_sink?: boolean | null;
  fc_effector_active?: boolean | null;
}

export type KillSwitchCategory =
  | 'normal_organ_antigen_sink'
  | 'internalization_or_shedding'
  | 'payload_cross_resistance'
  | 'target_localization_mismatch'
  | 'target_function_mismatch'
  | 'e3_ligase_expression_gap'
  | 'hook_effect_or_degradation_constraint'
  | 'delivery_feasibility_barrier'
  | 'mrna_turnover_mismatch'
  | 'cytokine_release_or_off_tumor_sink'
  | 'genetic_directionality_mismatch'
  | 'human_genetics_safety_liability';

export interface ModalityKillSwitchFlag {
  category: KillSwitchCategory;
  severity: ForensicsSeverity;
  is_kill_switch: boolean;
  title: string;
  detail: string;
}

export type DirectionalityConcordance = 'concordant' | 'discordant_kill_switch' | 'unverified';

export interface DirectionalityCheckResult {
  genetic_directionality: GeneticDirectionality;
  action_type: TargetActionType;
  concordance: DirectionalityConcordance;
  rationale: string;
}

export interface PhewasAssociation {
  phenotype: string;
  organ_system: string;
  p_value_neg_log10?: string | null;
  effect_direction?: string | null;
  is_severe_adverse: boolean;
  source: string;
}

export interface PhewasToxSignal {
  organ_system: string;
  phenotype: string;
  severity: ForensicsSeverity;
  evidence_source: string;
  rationale: string;
}

export interface PhewasToxPreview {
  risk_tier: ForensicsRiskTier;
  signals: PhewasToxSignal[];
  high_constraint_warning: boolean;
  summary: string;
}

export interface ModalityFitInput {
  target_symbol: string;
  modality: DrugModality;
  action_type: TargetActionType;
  therapeutic_area: TherapeuticArea;
  localization: TargetLocalization;
  function_class: TargetFunctionClass;
  expression: TumorVsNormalExpression;
  genetic_directionality: GeneticDirectionality;
  genetic_constraint?: TargetGeneticConstraint | null;
  safety_liabilities: TargetSafetyLiability[];
  phewas_associations: PhewasAssociation[];
  adc?: AdcFitParams | null;
  protac?: ProtacFitParams | null;
  oligo?: OligoFitParams | null;
  biologic?: BiologicFitParams | null;
}

export interface ModalityFitAssessment {
  target_symbol: string;
  modality: DrugModality;
  verdict: ModalityFitVerdict;
  fit_score: string;
  risk_tier: ForensicsRiskTier;
  kill_switch_count: number;
  flags: ModalityKillSwitchFlag[];
  directionality_check: DirectionalityCheckResult;
  phewas_tox_preview: PhewasToxPreview;
  summary: string;
}

export type PathwayEdgeKind =
  | 'activates'
  | 'inhibits'
  | 'compensates_parallel'
  | 'feedback_loop'
  | 'complex_member'
  | 'unknown';

export interface PathwayInteractionEdge {
  source_symbol: string;
  target_symbol: string;
  edge_kind: PathwayEdgeKind;
  pathway_id: string;
  pathway_name: string;
  confidence?: string | null;
  source_database: string;
}

export type EscapeRouteCategory =
  | 'parallel_compensatory'
  | 'downstream_reactivation'
  | 'upstream_feedback';

export const ESCAPE_CATEGORY_LABELS: Record<EscapeRouteCategory, string> = {
  parallel_compensatory: 'Parallel Compensatory Bypass',
  downstream_reactivation: 'Downstream Reactivation',
  upstream_feedback: 'Upstream Feedback Relief',
};

export type EscapeDefenseStatus =
  | 'combo_defended'
  | 'biomarker_excluded'
  | 'undefended_escape';

export const ESCAPE_DEFENSE_LABELS: Record<EscapeDefenseStatus, string> = {
  combo_defended: 'ComboDefended',
  biomarker_excluded: 'BiomarkerExcluded',
  undefended_escape: 'UndefendedEscape',
};

export type EscapeStressTestStatus = 'evaluated' | 'insufficient_data';

export interface EscapeRouteRank {
  rank: number;
  category: EscapeRouteCategory;
  node_path: string[];
  escape_gene: string;
  pathway_name: string;
  risk_score: string;
  defense_status: EscapeDefenseStatus;
  defense_rationale: string;
  mechanism_summary: string;
}

export interface EscapeStressTestInput {
  target_symbol: string;
  therapeutic_area: TherapeuticArea;
  edges: PathwayInteractionEdge[];
  combination_targets: string[];
  excluded_biomarkers: string[];
}

export interface EscapePathwayStressTest {
  target_symbol: string;
  therapeutic_area: TherapeuticArea;
  status: EscapeStressTestStatus;
  insufficient_data_reason: string | null;
  top_routes: EscapeRouteRank[];
  overall_risk_tier: ForensicsRiskTier;
  undefended_count: number;
  summary: string;
}

export interface EvaluateModalityFitRequest {
  modality_fit: ModalityFitInput;
  escape_stress_test?: EscapeStressTestInput | null;
}

export interface EvaluateModalityFitResponse {
  assessment: ModalityFitAssessment;
  escape_stress_test: EscapePathwayStressTest | null;
}

export interface ProgramModalityAuditResponse {
  program_id: string;
  modality_fit: ModalityFitInput | null;
  escape_stress_test_input: EscapeStressTestInput | null;
  assessment: ModalityFitAssessment | null;
  escape_stress_test: EscapePathwayStressTest | null;
  updated_at: string | null;
}

// ============================================================================
// Typed API Client
// ============================================================================

export const phase9bApi = {
  simulatePkPd(spec: ModalityPkPdSpec): Promise<PkPdSimulationResult> {
    return request<PkPdSimulationResult>('/api/research/pkpd/simulate', {
      method: 'POST',
      body: JSON.stringify(spec),
    });
  },

  getProgramPkPdSpec(programId: string): Promise<ProgramPkPdSpecResponse> {
    return request<ProgramPkPdSpecResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/pkpd-spec`,
    );
  },

  putProgramPkPdSpec(
    programId: string,
    payload: PutProgramPkPdSpecRequest,
  ): Promise<ProgramPkPdSpecResponse> {
    return request<ProgramPkPdSpecResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/pkpd-spec`,
      {
        method: 'PUT',
        body: JSON.stringify(payload),
      },
    );
  },

  listSurrogates(params?: {
    ta?: SurrogateTherapeuticArea | '';
    q?: string;
  }): Promise<SurrogatesListResponse> {
    const qs = new URLSearchParams();
    if (params?.ta) qs.set('ta', params.ta);
    if (params?.q?.trim()) qs.set('q', params.q.trim());
    const suffix = qs.toString() ? `?${qs.toString()}` : '';
    return request<SurrogatesListResponse>(`/api/research/surrogates${suffix}`);
  },

  evaluateSurrogacy(input: TranslationalChainInput): Promise<TranslationalChainAudit> {
    return request<TranslationalChainAudit>('/api/research/surrogacy/evaluate', {
      method: 'POST',
      body: JSON.stringify(input),
    });
  },

  getProgramTranslationalChain(programId: string): Promise<ProgramTranslationalChainResponse> {
    return request<ProgramTranslationalChainResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/translational-chain`,
    );
  },

  putProgramTranslationalChain(
    programId: string,
    input: TranslationalChainInput,
  ): Promise<ProgramTranslationalChainResponse> {
    return request<ProgramTranslationalChainResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/translational-chain`,
      {
        method: 'PUT',
        body: JSON.stringify(input),
      },
    );
  },

  getProgramPreclinicalAudit(programId: string): Promise<ProgramPreclinicalAuditResponse> {
    return request<ProgramPreclinicalAuditResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/preclinical-audit`,
    );
  },

  putProgramPreclinicalAudit(
    programId: string,
    input: PreclinicalStudyInput,
  ): Promise<ProgramPreclinicalAuditResponse> {
    return request<ProgramPreclinicalAuditResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/preclinical-audit`,
      {
        method: 'PUT',
        body: JSON.stringify(input),
      },
    );
  },

  evaluateModalityFit(payload: EvaluateModalityFitRequest): Promise<EvaluateModalityFitResponse> {
    return request<EvaluateModalityFitResponse>('/api/research/modality-fit/evaluate', {
      method: 'POST',
      body: JSON.stringify(payload),
    });
  },

  getProgramModalityAudit(programId: string): Promise<ProgramModalityAuditResponse> {
    return request<ProgramModalityAuditResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/modality-audit`,
    );
  },

  putProgramModalityAudit(
    programId: string,
    payload: EvaluateModalityFitRequest,
  ): Promise<ProgramModalityAuditResponse> {
    return request<ProgramModalityAuditResponse>(
      `/api/research/programs/${encodeURIComponent(programId)}/modality-audit`,
      {
        method: 'PUT',
        body: JSON.stringify(payload),
      },
    );
  },
};
