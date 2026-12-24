use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::domain::modality_fit::{
    EscapePathwayStressTest, EscapeStressTestInput, ModalityFitAssessment, ModalityFitInput,
    PathwayInteractionEdge,
};
use crate::domain::surrogacy::{
    PreclinicalStudyInput, PreclinicalTrapAudit, SurrogateCalibrationEntry,
    SurrogateTherapeuticArea, TranslationalChainAudit, TranslationalChainInput,
};
use crate::domain::translational_forensics::{
    ChEmblAssayPotencySplit, ModalityPkPdSpec, PkPdSimulationResult, PubChemCompoundProperties,
};
use crate::engine::modality_fit::{evaluate_modality_fit, stress_test_escape_pathways};
use crate::engine::surrogacy::{
    audit_preclinical_study, evaluate_translational_chain, seeded_surrogate_registry,
};
use crate::engine::translational_forensics::simulate_modality_pk_pd;
use crate::market_data::MarketDataProvider;

use super::{ApiError, AppState, opt_trimmed};

const PATHWAY_CACHE_TTL_HOURS: i64 = 24;
const PATHWAY_FETCH_LIMIT: usize = 50;

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
    Router::new()
        .route("/api/research/pkpd/simulate", post(simulate_pkpd_inline))
        .route(
            "/api/research/programs/{id}/pkpd-spec",
            get(get_program_pkpd_spec::<P>).put(put_program_pkpd_spec::<P>),
        )
        .route("/api/research/surrogates", get(list_surrogates))
        .route(
            "/api/research/surrogacy/evaluate",
            post(evaluate_surrogacy_inline),
        )
        .route(
            "/api/research/programs/{id}/translational-chain",
            get(get_program_translational_chain::<P>).put(put_program_translational_chain::<P>),
        )
        .route(
            "/api/research/programs/{id}/preclinical-audit",
            get(get_program_preclinical_audit::<P>).put(put_program_preclinical_audit::<P>),
        )
        .route(
            "/api/research/modality-fit/evaluate",
            post(evaluate_modality_fit_inline::<P>),
        )
        .route(
            "/api/research/programs/{id}/modality-audit",
            get(get_program_modality_audit::<P>).put(put_program_modality_audit::<P>),
        )
}

#[derive(Debug, Deserialize)]
struct PutProgramPkPdSpecRequest {
    spec: ModalityPkPdSpec,
    #[serde(default)]
    pubchem: Option<PubChemCompoundProperties>,
    #[serde(default)]
    chembl_split: Option<ChEmblAssayPotencySplit>,
}

#[derive(Debug, Serialize)]
struct ProgramPkPdSpecResponse {
    program_id: String,
    spec: Option<ModalityPkPdSpec>,
    pubchem: Option<PubChemCompoundProperties>,
    chembl_split: Option<ChEmblAssayPotencySplit>,
    simulation: Option<PkPdSimulationResult>,
    updated_at: Option<DateTime<Utc>>,
}

async fn simulate_pkpd_inline(
    Json(spec): Json<ModalityPkPdSpec>,
) -> Result<Json<PkPdSimulationResult>, ApiError> {
    Ok(Json(
        simulate_modality_pk_pd(&spec).map_err(ApiError::BadRequest)?,
    ))
}

async fn get_program_pkpd_spec<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramPkPdSpecResponse>, ApiError> {
    let Some(saved) = state.with_store(|s| Ok(s.get_program_pkpd_spec(&program_id)?))? else {
        return Ok(Json(ProgramPkPdSpecResponse {
            program_id,
            spec: None,
            pubchem: None,
            chembl_split: None,
            simulation: None,
            updated_at: None,
        }));
    };
    let simulation = simulate_modality_pk_pd(&saved.spec).ok();
    Ok(Json(ProgramPkPdSpecResponse {
        program_id: saved.program_id,
        spec: Some(saved.spec),
        pubchem: saved.pubchem,
        chembl_split: saved.chembl_split,
        simulation,
        updated_at: Some(saved.updated_at),
    }))
}

async fn put_program_pkpd_spec<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
    Json(body): Json<PutProgramPkPdSpecRequest>,
) -> Result<Json<ProgramPkPdSpecResponse>, ApiError> {
    let simulation = simulate_modality_pk_pd(&body.spec).map_err(ApiError::BadRequest)?;
    let saved = state.with_store(|s| {
        Ok(s.upsert_program_pkpd_spec(
            &program_id,
            &body.spec,
            body.pubchem.as_ref(),
            body.chembl_split.as_ref(),
        )?)
    })?;
    Ok(Json(ProgramPkPdSpecResponse {
        program_id: saved.program_id,
        spec: Some(saved.spec),
        pubchem: saved.pubchem,
        chembl_split: saved.chembl_split,
        simulation: Some(simulation),
        updated_at: Some(saved.updated_at),
    }))
}

#[derive(Debug, Default, Deserialize)]
struct SurrogatesQuery {
    #[serde(default)]
    ta: Option<String>,
    #[serde(default)]
    q: Option<String>,
}

#[derive(Debug, Serialize)]
struct SurrogatesListResponse {
    count: usize,
    surrogates: Vec<SurrogateCalibrationEntry>,
}

fn parse_surrogate_ta(raw: &str) -> Result<SurrogateTherapeuticArea, ApiError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "oncology" => Ok(SurrogateTherapeuticArea::Oncology),
        "cns_neurology" | "cns" | "neurology" => Ok(SurrogateTherapeuticArea::CnsNeurology),
        "cardiometabolic" | "cardiovascular" | "metabolic" => {
            Ok(SurrogateTherapeuticArea::Cardiometabolic)
        }
        "immunology" => Ok(SurrogateTherapeuticArea::Immunology),
        "rare_disease" | "rare" => Ok(SurrogateTherapeuticArea::RareDisease),
        "liver_mash" | "liver" | "mash" | "nash" => Ok(SurrogateTherapeuticArea::LiverMash),
        other => Err(ApiError::BadRequest(format!(
            "unknown therapeutic area '{other}'; expected one of: oncology, cns_neurology, cardiometabolic, immunology, rare_disease, liver_mash"
        ))),
    }
}

async fn list_surrogates(
    Query(query): Query<SurrogatesQuery>,
) -> Result<Json<SurrogatesListResponse>, ApiError> {
    let ta_filter = opt_trimmed(query.ta.as_deref())
        .map(|s| parse_surrogate_ta(&s))
        .transpose()?;
    let q_filter = opt_trimmed(query.q.as_deref()).map(|s| s.to_ascii_lowercase());
    let surrogates: Vec<_> = seeded_surrogate_registry()
        .into_iter()
        .filter(|e| ta_filter.is_none_or(|ta| e.therapeutic_area == ta))
        .filter(|e| {
            q_filter.as_ref().is_none_or(|needle| {
                [
                    &e.id,
                    &e.biomarker_name,
                    &e.indication_context,
                    &e.clinical_endpoint,
                    &e.rationale,
                ]
                .into_iter()
                .any(|s| s.to_ascii_lowercase().contains(needle))
                    || e.aliases
                        .iter()
                        .any(|a| a.to_ascii_lowercase().contains(needle))
            })
        })
        .collect();
    Ok(Json(SurrogatesListResponse {
        count: surrogates.len(),
        surrogates,
    }))
}

async fn evaluate_surrogacy_inline(
    Json(input): Json<TranslationalChainInput>,
) -> Result<Json<TranslationalChainAudit>, ApiError> {
    Ok(Json(evaluate_translational_chain(&input)))
}

eval_saved_handlers! {
    resp: ProgramTranslationalChainResponse,
    key: program_id,
    upper_key: false,
    out: audit,
    input: TranslationalChainInput,
    output: TranslationalChainAudit,
    get_fn: get_program_translational_chain,
    put_fn: put_program_translational_chain,
    store_get: get_program_translational_chain,
    store_put: upsert_program_translational_chain,
    eval: evaluate_translational_chain,
}

eval_saved_handlers! {
    resp: ProgramPreclinicalAuditResponse,
    key: program_id,
    upper_key: false,
    out: audit,
    input: PreclinicalStudyInput,
    output: PreclinicalTrapAudit,
    get_fn: get_program_preclinical_audit,
    put_fn: put_program_preclinical_audit,
    store_get: get_preclinical_study_audit,
    store_put: upsert_preclinical_study_audit,
    eval: audit_preclinical_study,
}

#[derive(Debug, Deserialize)]
struct EvaluateModalityFitRequest {
    modality_fit: ModalityFitInput,
    #[serde(default)]
    escape_stress_test: Option<EscapeStressTestInput>,
}

#[derive(Debug, Serialize)]
struct EvaluateModalityFitResponse {
    assessment: ModalityFitAssessment,
    escape_stress_test: Option<EscapePathwayStressTest>,
}

#[derive(Debug, Serialize)]
struct ProgramModalityAuditResponse {
    program_id: String,
    modality_fit: Option<ModalityFitInput>,
    escape_stress_test_input: Option<EscapeStressTestInput>,
    assessment: Option<ModalityFitAssessment>,
    escape_stress_test: Option<EscapePathwayStressTest>,
    updated_at: Option<DateTime<Utc>>,
}

async fn resolve_escape_edges<P: MarketDataProvider>(
    state: &AppState<P>,
    mut input: EscapeStressTestInput,
) -> Result<EscapeStressTestInput, ApiError> {
    let symbol = input.target_symbol.trim().to_ascii_uppercase();
    if !input.edges.is_empty() || symbol.is_empty() {
        return Ok(input);
    }
    let cached: Option<Vec<PathwayInteractionEdge>> = state.with_store(|store| {
        Ok(store
            .get_target_pathway_edges_cache(&symbol)?
            .filter(|e| Utc::now() - e.fetched_at < Duration::hours(PATHWAY_CACHE_TTL_HOURS))
            .map(|e| e.edges))
    })?;
    if let Some(edges) = cached {
        input.edges = edges;
        return Ok(input);
    }
    if let Ok(fetched) = state
        .research
        .pathway_provider
        .fetch_pathway_interactions(&symbol, PATHWAY_FETCH_LIMIT)
        .await
        && !fetched.is_empty()
    {
        let _ = state.with_store(|s| Ok(s.upsert_target_pathway_edges_cache(&symbol, &fetched)?));
        input.edges = fetched;
    }
    Ok(input)
}

async fn eval_escape<P: MarketDataProvider>(
    state: &AppState<P>,
    escape: Option<EscapeStressTestInput>,
) -> Result<Option<EscapePathwayStressTest>, ApiError> {
    match escape {
        Some(e) => Ok(Some(stress_test_escape_pathways(
            &resolve_escape_edges(state, e).await?,
        ))),
        None => Ok(None),
    }
}

async fn evaluate_modality_fit_inline<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(body): Json<EvaluateModalityFitRequest>,
) -> Result<Json<EvaluateModalityFitResponse>, ApiError> {
    Ok(Json(EvaluateModalityFitResponse {
        assessment: evaluate_modality_fit(&body.modality_fit),
        escape_stress_test: eval_escape(&state, body.escape_stress_test).await?,
    }))
}

async fn get_program_modality_audit<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramModalityAuditResponse>, ApiError> {
    let Some(saved) = state.with_store(|s| Ok(s.get_program_modality_audit(&program_id)?))? else {
        return Ok(Json(ProgramModalityAuditResponse {
            program_id,
            modality_fit: None,
            escape_stress_test_input: None,
            assessment: None,
            escape_stress_test: None,
            updated_at: None,
        }));
    };
    let assessment = evaluate_modality_fit(&saved.input);
    let escape_stress_test = eval_escape(&state, saved.escape_input.clone()).await?;
    Ok(Json(ProgramModalityAuditResponse {
        program_id: saved.program_id,
        modality_fit: Some(saved.input),
        escape_stress_test_input: saved.escape_input,
        assessment: Some(assessment),
        escape_stress_test,
        updated_at: Some(saved.updated_at),
    }))
}

async fn put_program_modality_audit<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
    Json(body): Json<EvaluateModalityFitRequest>,
) -> Result<Json<ProgramModalityAuditResponse>, ApiError> {
    let saved = state.with_store(|s| {
        Ok(s.upsert_program_modality_audit(
            &program_id,
            &body.modality_fit,
            body.escape_stress_test.as_ref(),
        )?)
    })?;
    let assessment = evaluate_modality_fit(&saved.input);
    let escape_stress_test = eval_escape(&state, saved.escape_input.clone()).await?;
    Ok(Json(ProgramModalityAuditResponse {
        program_id: saved.program_id,
        modality_fit: Some(saved.input),
        escape_stress_test_input: saved.escape_input,
        assessment: Some(assessment),
        escape_stress_test,
        updated_at: Some(saved.updated_at),
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::http::StatusCode;
    use rust_decimal::dec;
    use serde_json::json;

    use crate::app::server::test_support::{get_json, post_json, put_json, test_state};
    use crate::app::server::{ResearchServices, router};
    use crate::domain::clinical_evidence::TherapeuticArea;
    use crate::domain::modality_fit::{
        EscapeStressTestInput, ModalityFitInput, PathwayEdgeKind, PathwayInteractionEdge,
        TargetFunctionClass, TargetLocalization, TumorVsNormalExpression,
    };
    use crate::domain::research::DrugModality;
    use crate::domain::surrogacy::{
        Link1ExposureInput, Link2TargetEngagementInput, Link3PdBiomarkerInput, Link4SurrogacyInput,
        PreclinicalAnimalModel, PreclinicalDosingRegimen, PreclinicalStudyInput,
        TranslationalChainInput,
    };
    use crate::domain::target_biology::{GeneticDirectionality, TargetActionType};
    use crate::domain::translational_forensics::ModalityPkPdSpec;
    use crate::research_data::{BoxFuture, PathwayInteractionProvider, ResearchDataError};

    struct CountingMockPathwayProvider {
        calls: Arc<AtomicUsize>,
        edges: Vec<PathwayInteractionEdge>,
    }

    impl PathwayInteractionProvider for CountingMockPathwayProvider {
        fn provider_key(&self) -> &'static str {
            "mock_reactome"
        }

        fn fetch_pathway_interactions<'a>(
            &'a self,
            _gene_symbol: &'a str,
            _limit: usize,
        ) -> BoxFuture<'a, Result<Vec<PathwayInteractionEdge>, ResearchDataError>> {
            let calls = Arc::clone(&self.calls);
            let edges = self.edges.clone();
            Box::pin(async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(edges)
            })
        }
    }

    #[tokio::test]
    async fn pkpd_simulate_and_program_spec_roundtrip() {
        let app = router(test_state());
        let spec = ModalityPkPdSpec::SmallMolecule {
            fu_plasma: dec!(0.05),
            kpuu: dec!(1.0),
            half_life_hours: dec!(12),
            dosing_interval_hours: dec!(24),
            cmax_total_nm: dec!(1000),
            cmin_total_nm: dec!(250),
            biochemical_ic50_nm: dec!(2),
            cellular_ic50_nm: dec!(10),
            hill_n: dec!(1),
            free_noael_nm: Some(dec!(500)),
            herg_ic50_nm: Some(dec!(2000)),
        };

        let (st, sim) = post_json(
            &app,
            "/api/research/pkpd/simulate",
            serde_json::to_value(&spec).unwrap(),
        )
        .await;
        assert_eq!(
            (st, sim["modality"].as_str()),
            (StatusCode::OK, Some("small_molecule"))
        );
        assert!(sim["curve"].as_array().unwrap().len() >= 10);

        let (st, empty) = get_json(&app, "/api/research/programs/prog-1/pkpd-spec").await;
        assert_eq!(st, StatusCode::OK);
        assert!(empty["spec"].is_null() && empty["simulation"].is_null());

        let (st, saved) = put_json(
            &app,
            "/api/research/programs/prog-1/pkpd-spec",
            json!({ "spec": spec }),
        )
        .await;
        assert_eq!(
            (
                st,
                saved["program_id"].as_str(),
                saved["simulation"]["modality"].as_str()
            ),
            (StatusCode::OK, Some("prog-1"), Some("small_molecule"))
        );

        let (st, loaded) = get_json(&app, "/api/research/programs/prog-1/pkpd-spec").await;
        assert_eq!(
            (
                st,
                loaded["spec"]["modality"].as_str(),
                loaded["simulation"]["modality"].as_str()
            ),
            (
                StatusCode::OK,
                Some("small_molecule"),
                Some("small_molecule")
            )
        );
    }

    #[tokio::test]
    async fn surrogates_list_filter_and_translational_chain_roundtrip() {
        let app = router(test_state());
        let (st, all) = get_json(&app, "/api/research/surrogates").await;
        assert_eq!(st, StatusCode::OK);
        assert!(all["count"].as_u64().unwrap() >= 15);

        let (st, filtered) = get_json(&app, "/api/research/surrogates?ta=oncology&q=pfs").await;
        assert_eq!(st, StatusCode::OK);
        assert!(filtered["count"].as_u64().unwrap() >= 1);
        for item in filtered["surrogates"].as_array().unwrap() {
            assert_eq!(item["therapeutic_area"], "oncology");
        }
        assert_eq!(
            get_json(&app, "/api/research/surrogates?ta=invalid_ta")
                .await
                .0,
            StatusCode::BAD_REQUEST
        );

        let chain = TranslationalChainInput {
            program_name: "PROG-SURR".into(),
            link1_exposure: Link1ExposureInput::default(),
            link2_target_engagement: Link2TargetEngagementInput::default(),
            link3_pd_biomarker: Link3PdBiomarkerInput::default(),
            link4_surrogacy: Link4SurrogacyInput::default(),
        };
        let (st, eval) = post_json(
            &app,
            "/api/research/surrogacy/evaluate",
            serde_json::to_value(&chain).unwrap(),
        )
        .await;
        assert_eq!(
            (
                st,
                eval["program_name"].as_str(),
                eval["links"].as_array().unwrap().len()
            ),
            (StatusCode::OK, Some("PROG-SURR"), 4)
        );

        let (st, saved) = put_json(
            &app,
            "/api/research/programs/prog-2/translational-chain",
            serde_json::to_value(&chain).unwrap(),
        )
        .await;
        assert_eq!(
            (st, saved["audit"]["program_name"].as_str()),
            (StatusCode::OK, Some("PROG-SURR"))
        );

        let (st, loaded) =
            get_json(&app, "/api/research/programs/prog-2/translational-chain").await;
        assert_eq!(
            (st, loaded["input"]["program_name"].as_str()),
            (StatusCode::OK, Some("PROG-SURR"))
        );
    }

    #[tokio::test]
    async fn preclinical_audit_roundtrip() {
        let app = router(test_state());
        let preclin = PreclinicalStudyInput {
            study_label: "Prophylactic xenograft".into(),
            dosing_regimen: PreclinicalDosingRegimen::Prophylactic,
            mouse_to_human_auc_multiple: Some(dec!(12)),
            animal_model: PreclinicalAnimalModel::SubcutaneousXenograft,
            species_target_homology_pct: Some(dec!(70)),
            cross_reactivity_confirmed: Some(false),
            blinded: Some(false),
            randomized: Some(false),
            sample_size_per_arm: Some(4),
            power_calculation_reported: Some(false),
            vehicle_or_formulation_artifact: true,
            vehicle_notes: "DMSO 50%".into(),
        };
        let (st, saved) = put_json(
            &app,
            "/api/research/programs/prog-3/preclinical-audit",
            serde_json::to_value(&preclin).unwrap(),
        )
        .await;
        assert_eq!(
            (st, saved["audit"]["translatability_tier"].as_str()),
            (StatusCode::OK, Some("high_trap_risk"))
        );
        assert!(!saved["audit"]["red_flags"].as_array().unwrap().is_empty());

        let (st, loaded) = get_json(&app, "/api/research/programs/prog-3/preclinical-audit").await;
        assert_eq!(
            (
                st,
                loaded["input"]["study_label"].as_str(),
                loaded["audit"]["translatability_tier"].as_str()
            ),
            (
                StatusCode::OK,
                Some("Prophylactic xenograft"),
                Some("high_trap_risk")
            )
        );
    }

    #[tokio::test]
    async fn modality_fit_evaluate_fetches_and_caches_pathway_edges_and_program_roundtrip() {
        let calls = Arc::new(AtomicUsize::new(0));
        let provider = Arc::new(CountingMockPathwayProvider {
            calls: Arc::clone(&calls),
            edges: vec![
                PathwayInteractionEdge {
                    source_symbol: "EGFR".into(),
                    target_symbol: "MET".into(),
                    edge_kind: PathwayEdgeKind::CompensatesParallel,
                    pathway_id: "R-HSA-177929".into(),
                    pathway_name: "Signaling by EGFR".into(),
                    confidence: Some(dec!(0.92)),
                    source_database: "Reactome".into(),
                },
                PathwayInteractionEdge {
                    source_symbol: "EGFR".into(),
                    target_symbol: "KRAS".into(),
                    edge_kind: PathwayEdgeKind::Activates,
                    pathway_id: "R-HSA-177929".into(),
                    pathway_name: "Signaling by EGFR".into(),
                    confidence: Some(dec!(0.95)),
                    source_database: "Reactome".into(),
                },
            ],
        });
        let app = router(test_state().with_research_services(ResearchServices {
            pathway_provider: provider,
            ..ResearchServices::default()
        }));
        let modality_fit = ModalityFitInput {
            target_symbol: "EGFR".into(),
            modality: DrugModality::SmallMolecule,
            action_type: TargetActionType::Inhibitor,
            therapeutic_area: TherapeuticArea::Oncology,
            localization: TargetLocalization::Transmembrane,
            function_class: TargetFunctionClass::Enzymatic,
            expression: TumorVsNormalExpression::default(),
            genetic_directionality: GeneticDirectionality::default(),
            genetic_constraint: None,
            safety_liabilities: vec![],
            phewas_associations: vec![],
            adc: None,
            protac: None,
            oligo: None,
            biologic: None,
        };
        let escape_input = EscapeStressTestInput {
            target_symbol: "EGFR".into(),
            therapeutic_area: TherapeuticArea::Oncology,
            edges: vec![],
            combination_targets: vec!["MET".into()],
            excluded_biomarkers: vec![],
        };
        let body = json!({ "modality_fit": modality_fit, "escape_stress_test": escape_input });

        let (st, r1) = post_json(&app, "/api/research/modality-fit/evaluate", body.clone()).await;
        assert_eq!(
            (
                st,
                r1["assessment"]["target_symbol"].as_str(),
                r1["escape_stress_test"]["status"].as_str(),
                calls.load(Ordering::SeqCst)
            ),
            (StatusCode::OK, Some("EGFR"), Some("evaluated"), 1)
        );

        let (st, saved) =
            put_json(&app, "/api/research/programs/prog-4/modality-audit", body).await;
        assert_eq!(
            (
                st,
                saved["escape_stress_test"]["status"].as_str(),
                calls.load(Ordering::SeqCst)
            ),
            (StatusCode::OK, Some("evaluated"), 1)
        );

        let (st, loaded) = get_json(&app, "/api/research/programs/prog-4/modality-audit").await;
        assert_eq!(
            (
                st,
                loaded["modality_fit"]["target_symbol"].as_str(),
                loaded["escape_stress_test"]["status"].as_str(),
                calls.load(Ordering::SeqCst)
            ),
            (StatusCode::OK, Some("EGFR"), Some("evaluated"), 1)
        );
    }
}
