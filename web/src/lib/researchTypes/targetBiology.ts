import type { DrugModality, ProgramStage } from './pipeline';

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
  directionality_verified?: import('../forensicsTypes').GeneticDirectionality | null;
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
