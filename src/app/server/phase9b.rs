//! Phase 9B Translational & Modality-Fit Forensics REST handlers:
//! - Modality PK/PD Window Simulator:
//!   `POST /api/research/pkpd/simulate`
//!   `GET/PUT /api/research/programs/{id}/pkpd-spec`
//! - Surrogate Biomarker Registry & 4-Link Translational Chain Auditor:
//!   `GET /api/research/surrogates`
//!   `POST /api/research/surrogacy/evaluate`
//!   `GET/PUT /api/research/programs/{id}/translational-chain`
//! - Preclinical Study Trap Rubric:
//!   `GET/PUT /api/research/programs/{id}/preclinical-audit`
//! - Modality-Fit Kill-Switch & Oncology Escape-Pathway Stress Tester:
//!   `POST /api/research/modality-fit/evaluate`
//!   `GET/PUT /api/research/programs/{id}/modality-audit`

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

use super::{ApiError, AppState};

const PATHWAY_CACHE_TTL_HOURS: i64 = 24;
const PATHWAY_FETCH_LIMIT: usize = 50;

pub(super) fn routes<P>() -> Router<AppState<P>>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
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

// ---------------------------------------------------------------------------
// 1. Modality PK/PD Simulator
// ---------------------------------------------------------------------------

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
    let result = simulate_modality_pk_pd(&spec).map_err(ApiError::BadRequest)?;
    Ok(Json(result))
}

async fn get_program_pkpd_spec<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramPkPdSpecResponse>, ApiError> {
    let saved = {
        let store = state.lock_store()?;
        store.get_program_pkpd_spec(&program_id)?
    };
    let Some(saved) = saved else {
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
    let saved = {
        let store = state.lock_store()?;
        store.upsert_program_pkpd_spec(
            &program_id,
            &body.spec,
            body.pubchem.as_ref(),
            body.chembl_split.as_ref(),
        )?
    };
    Ok(Json(ProgramPkPdSpecResponse {
        program_id: saved.program_id,
        spec: Some(saved.spec),
        pubchem: saved.pubchem,
        chembl_split: saved.chembl_split,
        simulation: Some(simulation),
        updated_at: Some(saved.updated_at),
    }))
}

// ---------------------------------------------------------------------------
// 2. Surrogate Registry & 4-Link Translational Chain Auditor
// ---------------------------------------------------------------------------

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
    let ta_filter = query
        .ta
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(parse_surrogate_ta)
        .transpose()?;
    let q_filter = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let surrogates: Vec<SurrogateCalibrationEntry> = seeded_surrogate_registry()
        .into_iter()
        .filter(|entry| ta_filter.is_none_or(|ta| entry.therapeutic_area == ta))
        .filter(|entry| {
            let Some(ref needle) = q_filter else {
                return true;
            };
            entry.id.to_ascii_lowercase().contains(needle)
                || entry.biomarker_name.to_ascii_lowercase().contains(needle)
                || entry
                    .aliases
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(needle))
                || entry
                    .indication_context
                    .to_ascii_lowercase()
                    .contains(needle)
                || entry
                    .clinical_endpoint
                    .to_ascii_lowercase()
                    .contains(needle)
                || entry.rationale.to_ascii_lowercase().contains(needle)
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

#[derive(Debug, Serialize)]
struct ProgramTranslationalChainResponse {
    program_id: String,
    input: Option<TranslationalChainInput>,
    audit: Option<TranslationalChainAudit>,
    updated_at: Option<DateTime<Utc>>,
}

async fn get_program_translational_chain<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramTranslationalChainResponse>, ApiError> {
    let saved = {
        let store = state.lock_store()?;
        store.get_program_translational_chain(&program_id)?
    };
    let Some(saved) = saved else {
        return Ok(Json(ProgramTranslationalChainResponse {
            program_id,
            input: None,
            audit: None,
            updated_at: None,
        }));
    };
    let audit = evaluate_translational_chain(&saved.input);
    Ok(Json(ProgramTranslationalChainResponse {
        program_id: saved.program_id,
        input: Some(saved.input),
        audit: Some(audit),
        updated_at: Some(saved.updated_at),
    }))
}

async fn put_program_translational_chain<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
    Json(input): Json<TranslationalChainInput>,
) -> Result<Json<ProgramTranslationalChainResponse>, ApiError> {
    let audit = evaluate_translational_chain(&input);
    let saved = {
        let store = state.lock_store()?;
        store.upsert_program_translational_chain(&program_id, &input)?
    };
    Ok(Json(ProgramTranslationalChainResponse {
        program_id: saved.program_id,
        input: Some(saved.input),
        audit: Some(audit),
        updated_at: Some(saved.updated_at),
    }))
}

// ---------------------------------------------------------------------------
// 3. Preclinical Study Trap Rubric
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct ProgramPreclinicalAuditResponse {
    program_id: String,
    input: Option<PreclinicalStudyInput>,
    audit: Option<PreclinicalTrapAudit>,
    updated_at: Option<DateTime<Utc>>,
}

async fn get_program_preclinical_audit<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramPreclinicalAuditResponse>, ApiError> {
    let saved = {
        let store = state.lock_store()?;
        store.get_preclinical_study_audit(&program_id)?
    };
    let Some(saved) = saved else {
        return Ok(Json(ProgramPreclinicalAuditResponse {
            program_id,
            input: None,
            audit: None,
            updated_at: None,
        }));
    };
    let audit = audit_preclinical_study(&saved.input);
    Ok(Json(ProgramPreclinicalAuditResponse {
        program_id: saved.program_id,
        input: Some(saved.input),
        audit: Some(audit),
        updated_at: Some(saved.updated_at),
    }))
}

async fn put_program_preclinical_audit<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
    Json(input): Json<PreclinicalStudyInput>,
) -> Result<Json<ProgramPreclinicalAuditResponse>, ApiError> {
    let audit = audit_preclinical_study(&input);
    let saved = {
        let store = state.lock_store()?;
        store.upsert_preclinical_study_audit(&program_id, &input)?
    };
    Ok(Json(ProgramPreclinicalAuditResponse {
        program_id: saved.program_id,
        input: Some(saved.input),
        audit: Some(audit),
        updated_at: Some(saved.updated_at),
    }))
}

// ---------------------------------------------------------------------------
// 4. Modality-Fit Kill-Switch & Oncology Escape-Pathway Stress Tester
// ---------------------------------------------------------------------------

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

/// Resolves pathway edges for an escape stress test when the caller did not supply
/// explicit edges: checks `target_pathway_edges_cache` first (24h TTL), then falls
/// back to `state.research.pathway_provider` without holding the store mutex across `.await`.
async fn resolve_escape_edges<P: MarketDataProvider>(
    state: &AppState<P>,
    mut input: EscapeStressTestInput,
) -> Result<EscapeStressTestInput, ApiError> {
    let symbol = input.target_symbol.trim().to_ascii_uppercase();
    if !input.edges.is_empty() || symbol.is_empty() {
        return Ok(input);
    }

    let cached: Option<Vec<PathwayInteractionEdge>> = {
        let store = state.lock_store()?;
        store
            .get_target_pathway_edges_cache(&symbol)?
            .filter(|entry| {
                Utc::now() - entry.fetched_at < Duration::hours(PATHWAY_CACHE_TTL_HOURS)
            })
            .map(|entry| entry.edges)
    };

    if let Some(edges) = cached {
        input.edges = edges;
        return Ok(input);
    }

    let provider = state.research.pathway_provider.clone();
    if let Ok(fetched) = provider
        .fetch_pathway_interactions(&symbol, PATHWAY_FETCH_LIMIT)
        .await
        && !fetched.is_empty()
    {
        let store = state.lock_store()?;
        let _ = store.upsert_target_pathway_edges_cache(&symbol, &fetched);
        input.edges = fetched;
    }

    Ok(input)
}

async fn evaluate_modality_fit_inline<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(body): Json<EvaluateModalityFitRequest>,
) -> Result<Json<EvaluateModalityFitResponse>, ApiError> {
    let assessment = evaluate_modality_fit(&body.modality_fit);
    let escape_stress_test = match body.escape_stress_test {
        Some(escape_input) => {
            let resolved = resolve_escape_edges(&state, escape_input).await?;
            Some(stress_test_escape_pathways(&resolved))
        }
        None => None,
    };
    Ok(Json(EvaluateModalityFitResponse {
        assessment,
        escape_stress_test,
    }))
}

async fn get_program_modality_audit<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramModalityAuditResponse>, ApiError> {
    let saved = {
        let store = state.lock_store()?;
        store.get_program_modality_audit(&program_id)?
    };
    let Some(saved) = saved else {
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
    let escape_stress_test = match saved.escape_input.clone() {
        Some(escape_input) => {
            let resolved = resolve_escape_edges(&state, escape_input).await?;
            Some(stress_test_escape_pathways(&resolved))
        }
        None => None,
    };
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
    let saved = {
        let store = state.lock_store()?;
        store.upsert_program_modality_audit(
            &program_id,
            &body.modality_fit,
            body.escape_stress_test.as_ref(),
        )?
    };
    let assessment = evaluate_modality_fit(&saved.input);
    let escape_stress_test = match saved.escape_input.clone() {
        Some(escape_input) => {
            let resolved = resolve_escape_edges(&state, escape_input).await?;
            Some(stress_test_escape_pathways(&resolved))
        }
        None => None,
    };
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

    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request, StatusCode};
    use chrono::Duration;
    use rust_decimal::dec;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::app::server::{AppState, ResearchServices, router};
    use crate::app::storage::Store;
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
    use crate::market_data::MockProvider;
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

    fn test_state() -> AppState<MockProvider> {
        let store = Store::open_in_memory().unwrap();
        AppState::new(store, MockProvider::new(), Duration::seconds(60))
    }

    async fn send_json(
        app: &axum::Router,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let builder = Request::builder().method(method).uri(uri);
        let req = match body {
            Some(v) => builder
                .header("content-type", "application/json")
                .body(Body::from(v.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json)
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

        // Stateless simulation
        let (status, sim) = send_json(
            &app,
            Method::POST,
            "/api/research/pkpd/simulate",
            Some(serde_json::to_value(&spec).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(sim["modality"], "small_molecule");
        assert!(sim["curve"].as_array().unwrap().len() >= 10);

        // GET before PUT returns null fields
        let (status, empty) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-1/pkpd-spec",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(empty["spec"].is_null());
        assert!(empty["simulation"].is_null());

        // PUT persists and returns live simulation
        let (status, saved) = send_json(
            &app,
            Method::PUT,
            "/api/research/programs/prog-1/pkpd-spec",
            Some(json!({ "spec": spec })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["program_id"], "prog-1");
        assert_eq!(saved["simulation"]["modality"], "small_molecule");

        // GET reloads persisted spec + live simulation
        let (status, loaded) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-1/pkpd-spec",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(loaded["spec"]["modality"], "small_molecule");
        assert_eq!(loaded["simulation"]["modality"], "small_molecule");
    }

    #[tokio::test]
    async fn surrogates_list_filter_and_translational_chain_roundtrip() {
        let app = router(test_state());

        // Unfiltered list
        let (status, all) = send_json(&app, Method::GET, "/api/research/surrogates", None).await;
        assert_eq!(status, StatusCode::OK);
        let total = all["count"].as_u64().unwrap();
        assert!(total >= 15);

        // Filter by TA + query
        let (status, filtered) = send_json(
            &app,
            Method::GET,
            "/api/research/surrogates?ta=oncology&q=pfs",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(filtered["count"].as_u64().unwrap() >= 1);
        for item in filtered["surrogates"].as_array().unwrap() {
            assert_eq!(item["therapeutic_area"], "oncology");
        }

        // Invalid TA -> 400
        let (status, _) = send_json(
            &app,
            Method::GET,
            "/api/research/surrogates?ta=invalid_ta",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Stateless evaluate + program PUT/GET
        let chain = TranslationalChainInput {
            program_name: "PROG-SURR".into(),
            link1_exposure: Link1ExposureInput::default(),
            link2_target_engagement: Link2TargetEngagementInput::default(),
            link3_pd_biomarker: Link3PdBiomarkerInput::default(),
            link4_surrogacy: Link4SurrogacyInput::default(),
        };

        let (status, eval) = send_json(
            &app,
            Method::POST,
            "/api/research/surrogacy/evaluate",
            Some(serde_json::to_value(&chain).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(eval["program_name"], "PROG-SURR");
        assert_eq!(eval["links"].as_array().unwrap().len(), 4);

        let (status, saved) = send_json(
            &app,
            Method::PUT,
            "/api/research/programs/prog-2/translational-chain",
            Some(serde_json::to_value(&chain).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["audit"]["program_name"], "PROG-SURR");

        let (status, loaded) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-2/translational-chain",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(loaded["input"]["program_name"], "PROG-SURR");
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

        let (status, saved) = send_json(
            &app,
            Method::PUT,
            "/api/research/programs/prog-3/preclinical-audit",
            Some(serde_json::to_value(&preclin).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["audit"]["translatability_tier"], "high_trap_risk");
        assert!(!saved["audit"]["red_flags"].as_array().unwrap().is_empty());

        let (status, loaded) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-3/preclinical-audit",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(loaded["input"]["study_label"], "Prophylactic xenograft");
        assert_eq!(loaded["audit"]["translatability_tier"], "high_trap_risk");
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

        let state = test_state().with_research_services(ResearchServices {
            pathway_provider: provider,
            ..ResearchServices::default()
        });
        let app = router(state);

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

        // First call: cache miss -> calls provider once & populates SQLite cache
        let (status, resp1) = send_json(
            &app,
            Method::POST,
            "/api/research/modality-fit/evaluate",
            Some(json!({
                "modality_fit": modality_fit,
                "escape_stress_test": escape_input,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(resp1["assessment"]["target_symbol"], "EGFR");
        assert_eq!(resp1["escape_stress_test"]["status"], "evaluated");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Second call via PUT + GET on program: should hit SQLite cache (provider still called once)
        let (status, saved) = send_json(
            &app,
            Method::PUT,
            "/api/research/programs/prog-4/modality-audit",
            Some(json!({
                "modality_fit": modality_fit,
                "escape_stress_test": escape_input,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["escape_stress_test"]["status"], "evaluated");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let (status, loaded) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-4/modality-audit",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(loaded["modality_fit"]["target_symbol"], "EGFR");
        assert_eq!(loaded["escape_stress_test"]["status"], "evaluated");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
