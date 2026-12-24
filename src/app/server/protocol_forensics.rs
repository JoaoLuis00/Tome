use std::collections::HashSet;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::Utc;
use rust_decimal::{Decimal, dec};
use serde::Deserialize;

use crate::app::storage::Store;
use crate::domain::clinical_evidence::TrialReadout;
use crate::domain::protocol_forensics::{
    ProtocolCrossExamCandidate, ProtocolCrossExamResult, TrialCrossExamsResponse,
};
use crate::domain::safety_forensics::{
    ControlStressTestResult, CuratedControlBenchmark, FaersReactionCount,
    TrialSafetyForensicsResponse,
};
use crate::domain::target_biology::TargetSafetyLiability;
use crate::engine::protocol_forensics::cross_examine_protocols;
use crate::engine::safety_forensics::{
    audit_intra_trial_safety, build_safety_slices_from_readout, stress_test_against_curated_control,
};
use crate::ids::{ClinicalTrialId, ControlBenchmarkId, DrugProgramId};
use crate::market_data::MarketDataProvider;

use super::{ApiError, AppState, deleted_or_404, opt_trimmed, require_row};

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
    Router::new()
        .route("/api/trials/cross-examine", post(post_cross_examine::<P>))
        .route(
            "/api/trials/{id}/cross-exams",
            get(get_trial_cross_exams::<P>),
        )
        .route(
            "/api/trials/{id}/safety-forensics",
            get(get_trial_safety_forensics::<P>),
        )
        .route(
            "/api/programs/{id}/control-benchmarks",
            get(list_control_benchmarks::<P>).post(create_control_benchmark::<P>),
        )
        .route(
            "/api/programs/{id}/control-benchmarks/{benchmark_id}",
            delete(delete_control_benchmark::<P>),
        )
}

#[derive(Debug, Deserialize)]
struct CrossExamineRequest {
    early_trial_id: ClinicalTrialId,
    pivotal_trial_id: ClinicalTrialId,
    #[serde(default)]
    persist: Option<bool>,
}

async fn post_cross_examine<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(body): Json<CrossExamineRequest>,
) -> Result<Json<ProtocolCrossExamResult>, ApiError> {
    if body.early_trial_id == body.pivotal_trial_id {
        return Err(ApiError::BadRequest(
            "early_trial_id and pivotal_trial_id must be distinct trials".into(),
        ));
    }
    let store = state.lock_store()?;
    let early = require_row(
        store.get_clinical_trial(body.early_trial_id)?,
        "early trial",
        body.early_trial_id,
    )?;
    let pivotal = require_row(
        store.get_clinical_trial(body.pivotal_trial_id)?,
        "pivotal trial",
        body.pivotal_trial_id,
    )?;
    let mut result = cross_examine_protocols(&early, &pivotal, Utc::now());
    if body.persist.unwrap_or(true) {
        result.id = Some(store.insert_protocol_comparison(&result)?);
    }
    Ok(Json(result))
}

async fn get_trial_cross_exams<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
) -> Result<Json<TrialCrossExamsResponse>, ApiError> {
    let store = state.lock_store()?;
    let trial = require_row(
        store.get_clinical_trial(trial_id)?,
        "clinical trial",
        trial_id,
    )?;
    let comparisons = store.list_protocol_comparisons_for_trial(trial_id)?;

    let mut seen: HashSet<ClinicalTrialId> = [trial_id].into_iter().collect();
    let mut candidates = Vec::new();
    let push_trial =
        |t: crate::domain::research::ClinicalTrial, seen: &mut HashSet<_>, out: &mut Vec<_>| {
            if seen.insert(t.id) {
                out.push(ProtocolCrossExamCandidate {
                    id: t.id,
                    nct_id: t.nct_id,
                    title: t.brief_title,
                    phase: t.phase,
                    enrollment: t.enrollment,
                });
            }
        };
    for t in store.list_clinical_trials(trial.asset_id)? {
        push_trial(t, &mut seen, &mut candidates);
    }
    if let Some(pid) = trial.program_id {
        for (_, peer) in store.list_peer_programs_sharing_targets(pid)? {
            for t in store.list_clinical_trials(peer.asset_id)? {
                if t.program_id == Some(peer.id) {
                    push_trial(t, &mut seen, &mut candidates);
                }
            }
        }
    }
    Ok(Json(TrialCrossExamsResponse {
        comparisons,
        candidate_trials: candidates,
    }))
}

struct SafetyForensicsInputs {
    trial_id: ClinicalTrialId,
    nct_id: String,
    program_id: Option<DrugProgramId>,
    safety_profile: Option<crate::domain::safety_forensics::TrialSafetyProfile>,
    readouts: Vec<TrialReadout>,
    target_liabilities: Vec<TargetSafetyLiability>,
    curated_benchmarks: Vec<CuratedControlBenchmark>,
    faers_lookup_name: Option<String>,
}

fn load_safety_forensics_inputs(
    store: &Store,
    trial_id: ClinicalTrialId,
) -> Result<SafetyForensicsInputs, ApiError> {
    let trial = require_row(
        store.get_clinical_trial(trial_id)?,
        "clinical trial",
        trial_id,
    )?;
    let safety_profile = store.get_trial_safety_profile(trial_id)?;
    let readouts = store.list_trial_readouts(trial_id)?;
    let mut target_liabilities = Vec::new();
    let mut curated_benchmarks = Vec::new();
    let mut faers_lookup_name = None;

    if let Some(pid) = trial.program_id {
        curated_benchmarks = store.list_curated_control_benchmarks(pid)?;
        for badge in store.list_targets_for_program(pid)? {
            if let Some(prof) = store
                .get_biological_target(badge.target_id)?
                .and_then(|t| t.open_targets_profile)
            {
                target_liabilities.extend(prof.safety_liabilities);
            }
        }
        let labels = store.list_program_fda_labels(pid)?;
        faers_lookup_name = labels
            .iter()
            .find_map(|l| {
                opt_trimmed(Some(&l.generic_name)).or_else(|| opt_trimmed(Some(&l.brand_name)))
            })
            .or_else(|| {
                store
                    .get_drug_program(pid)
                    .ok()
                    .flatten()
                    .and_then(|p| opt_trimmed(Some(&p.name)))
            });
    } else if let Some(first_int) = trial.interventions.first() {
        faers_lookup_name = opt_trimmed(Some(first_int));
    }

    Ok(SafetyForensicsInputs {
        trial_id,
        nct_id: trial.nct_id,
        program_id: trial.program_id,
        safety_profile,
        readouts,
        target_liabilities,
        curated_benchmarks,
        faers_lookup_name,
    })
}

fn assemble_safety_forensics_response(
    inputs: SafetyForensicsInputs,
    faers_top_reactions: Vec<FaersReactionCount>,
) -> TrialSafetyForensicsResponse {
    let latest_readout = inputs
        .readouts
        .iter()
        .max_by_key(|r| (r.readout_date, r.created_at));
    let (arms, sae_terms, has_structured_safety) = match &inputs.safety_profile {
        Some(prof) => (
            prof.arms.clone(),
            prof.sae_terms.clone(),
            !prof.arms.is_empty(),
        ),
        None => {
            let derived = latest_readout
                .map(build_safety_slices_from_readout)
                .unwrap_or_default();
            let structured = derived.iter().any(|a| {
                a.sae_rate_pct.is_some()
                    || a.ae_dropout_pct.is_some()
                    || a.loe_dropout_pct.is_some()
            });
            (derived, Vec::new(), structured)
        }
    };
    let audit = audit_intra_trial_safety(
        &arms,
        &sae_terms,
        &inputs.target_liabilities,
        &faers_top_reactions,
    );
    let mut control_stress_tests: Vec<ControlStressTestResult> = Vec::new();
    if !inputs.curated_benchmarks.is_empty() && !inputs.readouts.is_empty() {
        for bench in &inputs.curated_benchmarks {
            let bench_ep = bench.endpoint_name.trim().to_ascii_lowercase();
            let chosen = inputs
                .readouts
                .iter()
                .find(|r| {
                    let r_ep = r.primary_endpoint_name.to_ascii_lowercase();
                    !bench_ep.is_empty() && (r_ep.contains(&bench_ep) || bench_ep.contains(&r_ep))
                })
                .or(latest_readout);
            if let Some(ro) = chosen {
                control_stress_tests.push(stress_test_against_curated_control(ro, bench));
            }
        }
    }
    TrialSafetyForensicsResponse {
        trial_id: inputs.trial_id,
        nct_id: inputs.nct_id,
        program_id: inputs.program_id,
        has_structured_safety,
        arms,
        flags: audit.flags,
        faers_top_reactions,
        overlapping_organs: audit.overlapping_organs,
        curated_benchmarks: inputs.curated_benchmarks,
        control_stress_tests,
        overall_risk_tier: audit.overall_risk_tier,
        summary: audit.summary,
    }
}

pub(crate) fn build_offline_trial_safety_forensics(
    store: &Store,
    trial_id: ClinicalTrialId,
) -> Result<TrialSafetyForensicsResponse, ApiError> {
    let inputs = load_safety_forensics_inputs(store, trial_id)?;
    Ok(assemble_safety_forensics_response(inputs, Vec::new()))
}

async fn get_trial_safety_forensics<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
) -> Result<Json<TrialSafetyForensicsResponse>, ApiError> {
    let inputs = state.with_store(|s| load_safety_forensics_inputs(s, trial_id))?;
    let faers = match inputs.faers_lookup_name.as_deref() {
        Some(name) => state
            .research
            .open_fda
            .fetch_faers_top_reactions(name, 25)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    Ok(Json(assemble_safety_forensics_response(inputs, faers)))
}

async fn list_control_benchmarks<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<Vec<CuratedControlBenchmark>>, ApiError> {
    let store = state.lock_store()?;
    require_row(
        store.get_drug_program(program_id)?,
        "drug program",
        program_id,
    )?;
    Ok(Json(store.list_curated_control_benchmarks(program_id)?))
}

#[derive(Debug, Deserialize)]
struct CreateControlBenchmarkRequest {
    label: String,
    #[serde(default)]
    source_citation: Option<String>,
    endpoint_name: String,
    #[serde(default)]
    timepoint_weeks: Option<Decimal>,
    #[serde(default)]
    line_of_therapy: Option<String>,
    control_rate_or_mean: Decimal,
    #[serde(default)]
    control_sd: Option<Decimal>,
    control_n: i64,
    #[serde(default = "default_true")]
    is_binary_rate: bool,
    #[serde(default = "default_true")]
    higher_is_better: bool,
}

fn default_true() -> bool {
    true
}

async fn create_control_benchmark<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
    Json(body): Json<CreateControlBenchmarkRequest>,
) -> Result<(StatusCode, Json<CuratedControlBenchmark>), ApiError> {
    let label = opt_trimmed(Some(&body.label))
        .ok_or_else(|| ApiError::BadRequest("label cannot be empty".into()))?;
    let endpoint_name = opt_trimmed(Some(&body.endpoint_name))
        .ok_or_else(|| ApiError::BadRequest("endpoint_name cannot be empty".into()))?;
    if body.control_n <= 0 {
        return Err(ApiError::BadRequest("control_n must be positive".into()));
    }
    if body.is_binary_rate && !(Decimal::ZERO..=dec!(100)).contains(&body.control_rate_or_mean) {
        return Err(ApiError::BadRequest(
            "binary control_rate_or_mean must be between 0 and 100".into(),
        ));
    }
    if body.control_sd.is_some_and(|sd| sd < Decimal::ZERO) {
        return Err(ApiError::BadRequest("control_sd cannot be negative".into()));
    }
    let store = state.lock_store()?;
    require_row(
        store.get_drug_program(program_id)?,
        "drug program",
        program_id,
    )?;
    let benchmark = CuratedControlBenchmark {
        id: ControlBenchmarkId::new(),
        program_id,
        label,
        source_citation: body.source_citation.unwrap_or_default().trim().to_string(),
        endpoint_name,
        timepoint_weeks: body.timepoint_weeks,
        line_of_therapy: body.line_of_therapy.unwrap_or_default().trim().to_string(),
        control_rate_or_mean: body.control_rate_or_mean,
        control_sd: body.control_sd,
        control_n: body.control_n,
        is_binary_rate: body.is_binary_rate,
        higher_is_better: body.higher_is_better,
        created_at: Utc::now(),
    };
    store.insert_curated_control_benchmark(&benchmark)?;
    Ok((StatusCode::CREATED, Json(benchmark)))
}

async fn delete_control_benchmark<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((program_id, benchmark_id)): Path<(DrugProgramId, ControlBenchmarkId)>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    deleted_or_404(
        store.delete_curated_control_benchmark(program_id, benchmark_id)?,
        "control benchmark",
        format!("{benchmark_id} for program {program_id}"),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::StatusCode;
    use chrono::Duration;
    use serde_json::json;

    use super::*;
    use crate::app::server::test_support::{
        delete_json, get_json, patch_json, post_empty, post_json,
    };
    use crate::app::server::{AppState, ResearchServices, router};
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::clinical_evidence::{
        CtGovResultReadout, ReadoutArmResult, ReadoutEndpointType,
    };
    use crate::domain::research::{
        ClinicalTrial, ClinicalTrialSearchHit, DrugModality, DrugProgram, ProgramStage,
        TrialArmGroup, TrialOutcome, TrialProtocolDetails,
    };
    use crate::domain::safety_forensics::{ArmSafetySlice, FaersReactionCount, TrialSafetyProfile};
    use crate::domain::target_biology::{
        BiologicalTarget, DepMapLineageDependency, ProgramTargetLink, TargetActionType,
        TargetBiologyProfile, TargetDiseaseAssociation, TargetGeneticConstraint,
        TargetSafetyLiability, TargetTractabilityBucket,
    };
    use crate::ids::{BiologicalTargetId, ClinicalTrialId, DrugProgramId};
    use crate::market_data::MockProvider;
    use crate::research_data::MockResearchProvider;

    #[tokio::test]
    async fn phase_8b_end_to_end_radar_cross_exam_safety_and_control_benchmarks() {
        let store = Store::open_in_memory().unwrap();
        let now = Utc::now();
        let asset = Asset::new(
            Ticker::new("WRNX"),
            "WRN Therapeutics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset).unwrap();

        let prog = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: asset.id(),
            name: "WRN-101".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "WRN helicase inhibitor".into(),
            indication: "MSI-H Colorectal Cancer".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: None,
            probability_of_success: None,
            ownership_pct: None,
            peak_sales_multiple: None,
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        };
        store.create_drug_program(&prog).unwrap();

        let target = BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "WRN".into(),
            name: "WRN RecQ Like Helicase".into(),
            ensembl_id: Some("ENSG00000165392".into()),
            uniprot_id: None,
            biotype: Some("protein_coding".into()),
            pathway: Some("DNA Repair".into()),
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: Some(TargetBiologyProfile {
                ensembl_id: "ENSG00000165392".into(),
                approved_symbol: "WRN".into(),
                approved_name: "WRN RecQ Like Helicase".into(),
                biotype: Some("protein_coding".into()),
                uniprot_id: None,
                function_descriptions: vec![],
                pathways: vec![],
                associated_diseases: vec![TargetDiseaseAssociation {
                    disease_id: "EFO_0001".into(),
                    disease_name: "colorectal cancer".into(),
                    overall_score: dec!(0.84),
                    genetic_association: Some(dec!(0.80)),
                    somatic_mutation: None,
                    known_drug: None,
                    animal_model: None,
                    literature: None,
                    affected_pathway: None,
                }],
                tractability: vec![TargetTractabilityBucket {
                    modality: "PR".into(),
                    label: "Literature".into(),
                    value: true,
                }],
                baseline_expressions: vec![],
                safety_liabilities: vec![TargetSafetyLiability {
                    event: "Hepatotoxicity".into(),
                    event_id: None,
                    datasource: Some("Force".into()),
                    literature: None,
                    url: None,
                    effects: vec![],
                    tissues: vec!["liver".into()],
                }],
                subcellular_locations: vec!["Nucleus".into()],
                genetic_constraint: Some(TargetGeneticConstraint {
                    pli: Some(dec!(0.99)),
                    loeuf: Some(dec!(0.28)),
                    oe_lof: Some(dec!(0.15)),
                }),
                depmap_essentiality: vec![DepMapLineageDependency {
                    lineage: "Bowel".into(),
                    gene_effect: Some(dec!(-0.90)),
                    dependent_cell_lines: Some(30),
                    total_cell_lines: Some(70),
                }],
                interactions: vec![],
                known_drugs: vec![],
                fetched_at: now,
            }),
            synced_at: Some(now),
            created_at: now,
            updated_at: now,
        };
        store.create_biological_target(&target).unwrap();
        store
            .upsert_program_target_link(&ProgramTargetLink {
                program_id: prog.id,
                target_id: target.id,
                action_type: TargetActionType::Inhibitor,
                notes: String::new(),
                created_at: now,
            })
            .unwrap();

        let mk_trial =
            |nct: &str, title: &str, phase: &str, status: &str, enroll: i64, protocol| {
                ClinicalTrial {
                    id: ClinicalTrialId::new(),
                    asset_id: asset.id(),
                    program_id: Some(prog.id),
                    nct_id: nct.into(),
                    brief_title: title.into(),
                    phase: phase.into(),
                    overall_status: status.into(),
                    conditions: vec!["MSI-H Colorectal Cancer".into()],
                    interventions: vec!["WRN-101".into()],
                    enrollment: Some(enroll),
                    primary_completion_date: None,
                    primary_completion_precision: None,
                    completion_date: None,
                    prev_status: None,
                    prev_primary_completion_date: None,
                    protocol: Some(protocol),
                    endpoint_hardness_override: None,
                    source: "manual".into(),
                    external_id: None,
                    last_synced_at: None,
                    notes: String::new(),
                    created_at: now,
                    updated_at: now,
                }
            };
        let early = mk_trial(
            "NCT07000001",
            "Phase 2 Single-Arm WRN-101",
            "Phase 2",
            "COMPLETED",
            40,
            TrialProtocolDetails {
                eligibility_criteria: Some("Inclusion Criteria:\n- MSI-H confirmed\n- ECOG 0-1\nExclusion Criteria:\n- Brain mets".into()),
                primary_outcomes: vec![TrialOutcome { measure: "Objective Response Rate (ORR)".into(), time_frame: Some("24 weeks".into()), description: None }],
                arm_groups: vec![TrialArmGroup { label: "WRN-101".into(), arm_type: Some("EXPERIMENTAL".into()), ..Default::default() }],
                countries: vec!["United States".into()],
                us_eu_site_share_pct: Some(dec!(100.0)),
                has_dmc: Some(false),
                ..Default::default()
            },
        );
        let pivotal = mk_trial(
            "NCT07000002",
            "Phase 3 Randomized WRN-101 vs SoC",
            "Phase 3",
            "RECRUITING",
            400,
            TrialProtocolDetails {
                eligibility_criteria: Some(
                    "Inclusion Criteria:\n- ECOG 0-2\nExclusion Criteria:\n- Brain mets".into(),
                ),
                primary_outcomes: vec![TrialOutcome {
                    measure: "Overall Survival (OS)".into(),
                    time_frame: Some("24 months".into()),
                    description: None,
                }],
                arm_groups: vec![
                    TrialArmGroup {
                        label: "WRN-101".into(),
                        arm_type: Some("EXPERIMENTAL".into()),
                        ..Default::default()
                    },
                    TrialArmGroup {
                        label: "SoC".into(),
                        arm_type: Some("ACTIVE_COMPARATOR".into()),
                        ..Default::default()
                    },
                ],
                countries: vec![
                    "United States".into(),
                    "China".into(),
                    "Brazil".into(),
                    "India".into(),
                ],
                us_eu_site_share_pct: Some(dec!(30.0)),
                has_dmc: Some(true),
                ..Default::default()
            },
        );
        store.create_clinical_trial(&early).unwrap();
        store.create_clinical_trial(&pivotal).unwrap();

        let mock_research = Arc::new(
            MockResearchProvider::new()
                .with_trial(ClinicalTrialSearchHit {
                    nct_id: "NCT09990001".into(),
                    brief_title: "Rival WRN Inhibitor".into(),
                    sponsor: "Novartis".into(),
                    phase: "Phase 2".into(),
                    overall_status: "RECRUITING".into(),
                    conditions: vec!["WRN".into()],
                    interventions: vec!["HRO761".into()],
                    enrollment: Some(150),
                    primary_completion_date: None,
                    primary_completion_precision: None,
                    completion_date: None,
                    protocol: Some(TrialProtocolDetails {
                        sponsor_class: Some("INDUSTRY".into()),
                        ..Default::default()
                    }),
                })
                .with_trial_results(
                    "NCT07000001",
                    vec![CtGovResultReadout {
                        title: "CT.gov: ORR".into(),
                        readout_date: None,
                        primary_endpoint_name: "Objective Response Rate (ORR)".into(),
                        endpoint_type: ReadoutEndpointType::Binary,
                        effect_size_label: String::new(),
                        hazard_ratio: None,
                        ci_lower: None,
                        ci_upper: None,
                        p_value: Some(dec!(0.015)),
                        arms: vec![
                            ReadoutArmResult {
                                arm_name: "WRN-101 100 mg".into(),
                                is_control: false,
                                enrolled_n: Some(40),
                                analyzed_n: Some(40),
                                response_rate_pct: Some(dec!(45.0)),
                                sae_rate_pct: Some(dec!(22.5)),
                                ae_discontinuation_pct: Some(dec!(17.5)),
                                ..Default::default()
                            },
                            ReadoutArmResult {
                                arm_name: "Placebo".into(),
                                is_control: true,
                                enrolled_n: Some(40),
                                analyzed_n: Some(40),
                                response_rate_pct: Some(dec!(15.0)),
                                sae_rate_pct: Some(dec!(5.0)),
                                ae_discontinuation_pct: Some(dec!(2.5)),
                                ..Default::default()
                            },
                        ],
                        raw_notes: String::new(),
                    }],
                )
                .with_trial_safety_profile(
                    "NCT07000001",
                    TrialSafetyProfile {
                        trial_id: early.id,
                        nct_id: "NCT07000001".into(),
                        arms: vec![
                            ArmSafetySlice {
                                arm_name: "WRN-101 50 mg".into(),
                                dose_label: Some("50 mg".into()),
                                dose_numeric: Some(dec!(50)),
                                dose_unit: Some("mg".into()),
                                started_n: Some(40),
                                sae_rate_pct: Some(dec!(5.0)),
                                ae_dropout_pct: Some(dec!(5.0)),
                                efficacy_value: Some(dec!(46.0)),
                                ..Default::default()
                            },
                            ArmSafetySlice {
                                arm_name: "WRN-101 100 mg".into(),
                                dose_label: Some("100 mg".into()),
                                dose_numeric: Some(dec!(100)),
                                dose_unit: Some("mg".into()),
                                started_n: Some(40),
                                sae_rate_pct: Some(dec!(25.0)),
                                ae_dropout_pct: Some(dec!(17.5)),
                                efficacy_value: Some(dec!(45.0)),
                                ..Default::default()
                            },
                        ],
                        sae_terms: vec!["Hepatotoxicity".into()],
                        source: "ctgov_results".into(),
                        fetched_at: now,
                    },
                )
                .with_faers_reactions(
                    "WRN-101",
                    vec![FaersReactionCount {
                        term: "HEPATOTOXICITY".into(),
                        count: 180,
                    }],
                ),
        );

        let services = ResearchServices {
            clinical_trials: Arc::clone(&mock_research) as _,
            open_fda: Arc::clone(&mock_research) as _,
            ..ResearchServices::default()
        };
        let app = router(
            AppState::new(store, MockProvider::new(), Duration::minutes(5))
                .with_research_services(services),
        );

        let (st, radar_json) =
            get_json(&app, "/api/targets/radar?ta=oncology&refresh_crowding=true").await;
        assert_eq!(
            (st, radar_json["points"].as_array().unwrap().len()),
            (StatusCode::OK, 1)
        );
        let pt = &radar_json["points"][0];
        assert_eq!(
            (
                pt["hgnc_symbol"].as_str(),
                pt["depmap_gated_out"].as_bool(),
                pt["haploinsufficiency_flag"].as_bool(),
                pt["crowding_source"].as_str(),
                pt["industry_active_programs"].as_u64()
            ),
            (
                Some("WRN"),
                Some(false),
                Some(true),
                Some("ctgov_industry_live"),
                Some(1)
            )
        );
        assert!(pt["directionality_warning"].is_string());

        let (st, patch_json) = patch_json(
            &app,
            &format!("/api/targets/{}/directionality", target.id),
            json!({"directionality_verified": "gain_of_function_inhibit"}),
        )
        .await;
        assert_eq!(
            (st, patch_json["directionality_verified"].as_str()),
            (StatusCode::OK, Some("gain_of_function_inhibit"))
        );
        assert!(get_json(&app, "/api/targets/radar?ta=oncology").await.1["points"][0]["directionality_warning"].is_null());

        let (st, xexam) = post_json(
            &app,
            "/api/trials/cross-examine",
            json!({ "early_trial_id": early.id, "pivotal_trial_id": pivotal.id, "persist": true }),
        )
        .await;
        assert_eq!(
            (st, xexam["risk_tier"].as_str()),
            (StatusCode::OK, Some("high"))
        );
        assert!(xexam["id"].is_string());

        let (st, xexams) = get_json(&app, &format!("/api/trials/{}/cross-exams", pivotal.id)).await;
        assert_eq!(
            (
                st,
                xexams["comparisons"].as_array().unwrap().len(),
                xexams["candidate_trials"].as_array().unwrap().len()
            ),
            (StatusCode::OK, 1, 1)
        );

        assert_eq!(
            post_empty(
                &app,
                &format!("/api/trials/{}/readouts/import-ctgov", early.id)
            )
            .await
            .0,
            StatusCode::OK
        );
        let (st, bench) = post_json(
            &app,
            &format!("/api/programs/{}/control-benchmarks", prog.id),
            json!({ "label": "Historical SoC ORR", "source_citation": "FDA Label", "endpoint_name": "Objective Response Rate (ORR)", "timepoint_weeks": "24", "line_of_therapy": null, "control_rate_or_mean": "38.0", "control_n": 100, "is_binary_rate": true, "higher_is_better": true }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let bench_id = bench["id"].as_str().unwrap().to_string();

        let (st, safety_json) =
            get_json(&app, &format!("/api/trials/{}/safety-forensics", early.id)).await;
        assert_eq!(
            (
                st,
                safety_json["has_structured_safety"].as_bool(),
                safety_json["overall_risk_tier"].as_str(),
                safety_json["control_stress_tests"][0]["verdict"].as_str()
            ),
            (
                StatusCode::OK,
                Some(true),
                Some("high"),
                Some("flips_negative")
            )
        );
        assert!(
            safety_json["overlapping_organs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o == "Hepatic")
        );
        assert_eq!(
            delete_json(
                &app,
                &format!("/api/programs/{}/control-benchmarks/{}", prog.id, bench_id)
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
    }
}
