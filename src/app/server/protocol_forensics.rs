//! Phase 8B Features #5 & #6 REST handlers:
//! - Phase-to-Phase Protocol Cross-Examiner (`POST /api/trials/cross-examine`, `GET /api/trials/{id}/cross-exams`)
//! - Intra-Trial Safety Forensics & Curated Control Stress Tester (`GET /api/trials/{id}/safety-forensics`)
//! - Curated Control Benchmarks CRUD (`GET/POST/DELETE /api/programs/{id}/control-benchmarks`)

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

use super::{ApiError, AppState};

pub(super) fn routes<P>() -> Router<AppState<P>>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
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
    let early = store
        .get_clinical_trial(body.early_trial_id)?
        .ok_or_else(|| {
            ApiError::NotFound(format!("early trial {} not found", body.early_trial_id))
        })?;
    let pivotal = store
        .get_clinical_trial(body.pivotal_trial_id)?
        .ok_or_else(|| {
            ApiError::NotFound(format!("pivotal trial {} not found", body.pivotal_trial_id))
        })?;

    let mut result = cross_examine_protocols(&early, &pivotal, Utc::now());
    if body.persist.unwrap_or(true) {
        let id = store.insert_protocol_comparison(&result)?;
        result.id = Some(id);
    }
    Ok(Json(result))
}

async fn get_trial_cross_exams<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(trial_id): Path<ClinicalTrialId>,
) -> Result<Json<TrialCrossExamsResponse>, ApiError> {
    let store = state.lock_store()?;
    let trial = store
        .get_clinical_trial(trial_id)?
        .ok_or_else(|| ApiError::NotFound(format!("clinical trial {trial_id} not found")))?;

    let comparisons = store.list_protocol_comparisons_for_trial(trial_id)?;

    // Gather candidate comparator trials: same asset trials first, plus peer trials sharing targets
    let mut seen_ids: HashSet<ClinicalTrialId> = HashSet::new();
    seen_ids.insert(trial_id);
    let mut candidate_trials: Vec<ProtocolCrossExamCandidate> = Vec::new();

    for t in store.list_clinical_trials(trial.asset_id)? {
        if seen_ids.insert(t.id) {
            candidate_trials.push(ProtocolCrossExamCandidate {
                id: t.id,
                nct_id: t.nct_id,
                title: t.brief_title,
                phase: t.phase,
                enrollment: t.enrollment,
            });
        }
    }

    if let Some(pid) = trial.program_id {
        let peers = store.list_peer_programs_sharing_targets(pid)?;
        for (_shared_target, peer_prog) in peers {
            for t in store.list_clinical_trials(peer_prog.asset_id)? {
                if t.program_id == Some(peer_prog.id) && seen_ids.insert(t.id) {
                    candidate_trials.push(ProtocolCrossExamCandidate {
                        id: t.id,
                        nct_id: t.nct_id,
                        title: t.brief_title,
                        phase: t.phase,
                        enrollment: t.enrollment,
                    });
                }
            }
        }
    }

    Ok(Json(TrialCrossExamsResponse {
        comparisons,
        candidate_trials,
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
    let trial = store
        .get_clinical_trial(trial_id)?
        .ok_or_else(|| ApiError::NotFound(format!("clinical trial {trial_id} not found")))?;
    let safety_profile = store.get_trial_safety_profile(trial_id)?;
    let readouts = store.list_trial_readouts(trial_id)?;

    let mut target_liabilities: Vec<TargetSafetyLiability> = Vec::new();
    let mut curated_benchmarks: Vec<CuratedControlBenchmark> = Vec::new();
    let mut faers_lookup_name: Option<String> = None;

    if let Some(pid) = trial.program_id {
        curated_benchmarks = store.list_curated_control_benchmarks(pid)?;

        // Target safety liabilities from Open Targets profiles linked to this program
        let linked_badges = store.list_targets_for_program(pid)?;
        for badge in linked_badges {
            if let Some(target) = store.get_biological_target(badge.target_id)?
                && let Some(prof) = target.open_targets_profile
            {
                target_liabilities.extend(prof.safety_liabilities);
            }
        }

        // Prefer a pinned FDA label generic name for lightweight FAERS class lookup
        let labels = store.list_program_fda_labels(pid)?;
        faers_lookup_name = labels
            .iter()
            .find_map(|l| {
                let g = l.generic_name.trim();
                if !g.is_empty() {
                    Some(g.to_string())
                } else {
                    let b = l.brand_name.trim();
                    (!b.is_empty()).then(|| b.to_string())
                }
            })
            .or_else(|| {
                store
                    .get_drug_program(pid)
                    .ok()
                    .flatten()
                    .map(|p| p.name)
                    .filter(|s| !s.trim().is_empty())
            });
    } else if let Some(first_int) = trial.interventions.first() {
        let trimmed = first_int.trim();
        if !trimmed.is_empty() {
            faers_lookup_name = Some(trimmed.to_string());
        }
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
            let chosen_readout = inputs
                .readouts
                .iter()
                .find(|r| {
                    let r_ep = r.primary_endpoint_name.to_ascii_lowercase();
                    !bench_ep.is_empty() && (r_ep.contains(&bench_ep) || bench_ep.contains(&r_ep))
                })
                .or(latest_readout);
            if let Some(ro) = chosen_readout {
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

/// Offline-safe safety forensics builder shared by CLI (`tome research safety`).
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
    // Load DB inputs synchronously and release mutex before optional openFDA FAERS HTTP call.
    let inputs = {
        let store = state.lock_store()?;
        load_safety_forensics_inputs(&store, trial_id)?
    };

    let faers_top_reactions = match inputs.faers_lookup_name.as_deref() {
        Some(name) => state
            .research
            .open_fda
            .fetch_faers_top_reactions(name, 25)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };

    Ok(Json(assemble_safety_forensics_response(
        inputs,
        faers_top_reactions,
    )))
}

async fn list_control_benchmarks<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<DrugProgramId>,
) -> Result<Json<Vec<CuratedControlBenchmark>>, ApiError> {
    let store = state.lock_store()?;
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }
    let rows = store.list_curated_control_benchmarks(program_id)?;
    Ok(Json(rows))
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
    let label = body.label.trim().to_string();
    let endpoint_name = body.endpoint_name.trim().to_string();
    if label.is_empty() {
        return Err(ApiError::BadRequest("label cannot be empty".into()));
    }
    if endpoint_name.is_empty() {
        return Err(ApiError::BadRequest("endpoint_name cannot be empty".into()));
    }
    if body.control_n <= 0 {
        return Err(ApiError::BadRequest("control_n must be positive".into()));
    }
    if body.is_binary_rate
        && (body.control_rate_or_mean < Decimal::ZERO || body.control_rate_or_mean > dec!(100))
    {
        return Err(ApiError::BadRequest(
            "binary control_rate_or_mean must be between 0 and 100".into(),
        ));
    }
    if let Some(sd) = body.control_sd
        && sd < Decimal::ZERO
    {
        return Err(ApiError::BadRequest("control_sd cannot be negative".into()));
    }

    let store = state.lock_store()?;
    if store.get_drug_program(program_id)?.is_none() {
        return Err(ApiError::NotFound(format!(
            "drug program {program_id} not found"
        )));
    }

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
    let deleted = store.delete_curated_control_benchmark(program_id, benchmark_id)?;
    if !deleted {
        return Err(ApiError::NotFound(format!(
            "control benchmark {benchmark_id} not found for program {program_id}"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use chrono::Duration;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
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

    async fn read_json(resp: axum::response::Response) -> Value {
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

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

        let early = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: asset.id(),
            program_id: Some(prog.id),
            nct_id: "NCT07000001".into(),
            brief_title: "Phase 2 Single-Arm WRN-101".into(),
            phase: "Phase 2".into(),
            overall_status: "COMPLETED".into(),
            conditions: vec!["MSI-H Colorectal Cancer".into()],
            interventions: vec!["WRN-101".into()],
            enrollment: Some(40),
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: Some(TrialProtocolDetails {
                eligibility_criteria: Some(
                    "Inclusion Criteria:\n- MSI-H confirmed\n- ECOG 0-1\nExclusion Criteria:\n- Brain mets".into(),
                ),
                primary_outcomes: vec![TrialOutcome {
                    measure: "Objective Response Rate (ORR)".into(),
                    time_frame: Some("24 weeks".into()),
                    description: None,
                }],
                arm_groups: vec![TrialArmGroup {
                    label: "WRN-101".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                }],
                countries: vec!["United States".into()],
                us_eu_site_share_pct: Some(dec!(100.0)),
                has_dmc: Some(false),
                ..Default::default()
            }),
            endpoint_hardness_override: None,
            source: "manual".into(),
            external_id: None,
            last_synced_at: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };
        let pivotal = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: asset.id(),
            program_id: Some(prog.id),
            nct_id: "NCT07000002".into(),
            brief_title: "Phase 3 Randomized WRN-101 vs SoC".into(),
            phase: "Phase 3".into(),
            overall_status: "RECRUITING".into(),
            conditions: vec!["Colorectal Cancer".into()],
            interventions: vec!["WRN-101".into(), "Standard of Care".into()],
            enrollment: Some(400),
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: Some(TrialProtocolDetails {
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
            }),
            endpoint_hardness_override: None,
            source: "manual".into(),
            external_id: None,
            last_synced_at: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };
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
        let state = AppState::new(store, MockProvider::new(), Duration::minutes(5))
            .with_research_services(services);
        let app = router(state);

        // 1. GET /api/targets/radar?ta=oncology&refresh_crowding=true
        let resp = app
            .clone()
            .oneshot(
                Request::get("/api/targets/radar?ta=oncology&refresh_crowding=true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let radar_json = read_json(resp).await;
        assert_eq!(radar_json["points"].as_array().unwrap().len(), 1);
        let pt = &radar_json["points"][0];
        assert_eq!(pt["hgnc_symbol"], "WRN");
        assert!(pt["directionality_warning"].is_string());
        assert_eq!(pt["depmap_gated_out"], false);
        assert_eq!(pt["haploinsufficiency_flag"], true);
        assert_eq!(pt["crowding_source"], "ctgov_industry_live");
        assert_eq!(pt["industry_active_programs"], 1);

        // 2. PATCH /api/targets/{id}/directionality
        let resp = app
            .clone()
            .oneshot(
                Request::patch(format!("/api/targets/{}/directionality", target.id))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"directionality_verified": "gain_of_function_inhibit"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let patch_json = read_json(resp).await;
        assert_eq!(
            patch_json["directionality_verified"],
            "gain_of_function_inhibit"
        );

        // Re-check radar: warning cleared
        let resp = app
            .clone()
            .oneshot(
                Request::get("/api/targets/radar?ta=oncology")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let radar_after = read_json(resp).await;
        assert!(radar_after["points"][0]["directionality_warning"].is_null());

        // 3. POST /api/trials/cross-examine + GET /api/trials/{id}/cross-exams
        let resp = app
            .clone()
            .oneshot(
                Request::post("/api/trials/cross-examine")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "early_trial_id": early.id,
                            "pivotal_trial_id": pivotal.id,
                            "persist": true
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let xexam = read_json(resp).await;
        assert_eq!(xexam["risk_tier"], "high");
        assert!(xexam["id"].is_string());

        let resp = app
            .clone()
            .oneshot(
                Request::get(format!("/api/trials/{}/cross-exams", pivotal.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let xexams = read_json(resp).await;
        assert_eq!(xexams["comparisons"].as_array().unwrap().len(), 1);
        assert_eq!(xexams["candidate_trials"].as_array().unwrap().len(), 1);

        // 4. Import CT.gov readouts (persists TrialSafetyProfile) + pin CuratedControlBenchmark
        let resp = app
            .clone()
            .oneshot(
                Request::post(format!("/api/trials/{}/readouts/import-ctgov", early.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = app
            .clone()
            .oneshot(
                Request::post(format!("/api/programs/{}/control-benchmarks", prog.id))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "label": "Historical SoC ORR",
                            "source_citation": "FDA Label",
                            "endpoint_name": "Objective Response Rate (ORR)",
                            "timepoint_weeks": "24",
                            "line_of_therapy": null,
                            "control_rate_or_mean": "38.0",
                            "control_n": 100,
                            "is_binary_rate": true,
                            "higher_is_better": true
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);
        let bench_json = read_json(resp).await;
        let bench_id = bench_json["id"].as_str().unwrap().to_string();

        // 5. GET /api/trials/{id}/safety-forensics -> toxicity cliff, organ overlap, control stress test
        let resp = app
            .clone()
            .oneshot(
                Request::get(format!("/api/trials/{}/safety-forensics", early.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let safety_json = read_json(resp).await;
        assert_eq!(safety_json["has_structured_safety"], true);
        assert_eq!(safety_json["overall_risk_tier"], "high");
        assert!(
            safety_json["overlapping_organs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o == "Hepatic")
        );
        assert_eq!(
            safety_json["control_stress_tests"][0]["verdict"],
            "flips_negative"
        );

        // 6. DELETE /api/programs/{id}/control-benchmarks/{benchmark_id}
        let resp = app
            .clone()
            .oneshot(
                Request::delete(format!(
                    "/api/programs/{}/control-benchmarks/{}",
                    prog.id, bench_id
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    }
}
