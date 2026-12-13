//! Phase 9A Quantitative & Clinical Forensics REST handlers:
//! - Adversarial Stat & Multi-Endpoint Forensics:
//!   `GET/POST /api/research/trials/{nct_id}/endpoints`,
//!   `DELETE /api/research/trials/{nct_id}/endpoints/{endpoint_id}`,
//!   `GET /api/research/trials/{nct_id}/stat-forensics`
//! - Exposure-Normalized Safety Maturity & Organ-Origin Deconvolution:
//!   `GET /api/research/trials/{nct_id}/safety-maturity`
//! - Head-to-Head Competitive Matrix & Cross-Trial De-Biaser:
//!   `GET/POST /api/research/competitive-matrices`,
//!   `DELETE /api/research/competitive-matrices/{id}`,
//!   `POST /api/research/competitive-matrices/compare`,
//!   `GET /api/research/competitive-matrices/{id}/compare`
//! - Decimal rNPV, IP/LOE Cliff & FDA Regulatory Compression / PRV Floor:
//!   `GET/PUT /api/research/programs/{program_id}/commercial-ip`,
//!   `GET/POST /api/research/programs/{program_id}/rnpv-regulatory`

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Datelike, Utc};
use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app::storage::{CompetitiveMatrixSet, StoredReadoutEndpoint};
use crate::domain::clinical_evidence::{ReadoutEndpoint, StatForensicsReport};
use crate::domain::commercial_ip::{
    AnnualRdSpend, CommercialModel, IpExclusivityProfile, RampCurve, RegulatoryCompressionInput,
    RegulatoryCompressionReport, RnpvValuation,
};
use crate::domain::competitive_matrix::{
    CompetitiveMatrixReport, CompetitiveProgramEntry, TherapeuticAreaWeighting,
};
use crate::domain::safety_forensics::{
    AeOrganDeconvolution, DrugClassOnsetBenchmark, ExposureNormalizedTolerability,
    FollowUpMaturityAssessment, NormalTissueExpression,
};
use crate::engine::competitive_matrix::compare_head_to_head;
use crate::engine::regulatory_forensics::evaluate_regulatory_compression;
use crate::engine::rnpv::calculate_rnpv;
use crate::engine::safety_forensics::{
    build_safety_slices_from_readout, compute_exposure_normalized_tolerability,
    curated_class_onset_benchmarks, deconvolve_ae_organ_origin, evaluate_follow_up_maturity,
};
use crate::engine::stat_forensics::audit_readout_endpoints;
use crate::market_data::MarketDataProvider;

use super::{ApiError, AppState};

pub(super) fn routes<P>() -> Router<AppState<P>>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    Router::new()
        .route(
            "/api/research/trials/{nct_id}/endpoints",
            get(list_trial_endpoints::<P>).post(upsert_trial_endpoint::<P>),
        )
        .route(
            "/api/research/trials/{nct_id}/endpoints/{endpoint_id}",
            delete(delete_trial_endpoint::<P>),
        )
        .route(
            "/api/research/trials/{nct_id}/stat-forensics",
            get(get_trial_stat_forensics::<P>),
        )
        .route(
            "/api/research/trials/{nct_id}/safety-maturity",
            get(get_trial_safety_maturity::<P>),
        )
        .route(
            "/api/research/competitive-matrices",
            get(list_competitive_matrices::<P>).post(upsert_competitive_matrix::<P>),
        )
        .route(
            "/api/research/competitive-matrices/compare",
            post(compare_competitive_matrix_inline),
        )
        .route(
            "/api/research/competitive-matrices/{id}",
            delete(delete_competitive_matrix::<P>),
        )
        .route(
            "/api/research/competitive-matrices/{id}/compare",
            get(compare_saved_competitive_matrix::<P>),
        )
        .route(
            "/api/research/programs/{program_id}/commercial-ip",
            get(get_program_commercial_ip::<P>).put(put_program_commercial_ip::<P>),
        )
        .route(
            "/api/research/programs/{program_id}/rnpv-regulatory",
            get(get_program_rnpv_regulatory::<P>).post(post_program_rnpv_regulatory::<P>),
        )
}

// ---------------------------------------------------------------------------
// 1. Readout Endpoints & Adversarial Stat Forensics
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct UpsertReadoutEndpointRequest {
    #[serde(default)]
    program_id: Option<String>,
    #[serde(flatten)]
    endpoint: ReadoutEndpoint,
}

#[derive(Debug, Serialize)]
struct TrialStatForensicsResponse {
    nct_id: String,
    endpoint_count: usize,
    reports: Vec<StatForensicsReport>,
}

async fn list_trial_endpoints<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(nct_id): Path<String>,
) -> Result<Json<Vec<StoredReadoutEndpoint>>, ApiError> {
    let store = state.lock_store()?;
    let rows = store.list_readout_endpoints_by_nct(&nct_id)?;
    Ok(Json(rows))
}

async fn upsert_trial_endpoint<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(nct_id): Path<String>,
    Json(body): Json<UpsertReadoutEndpointRequest>,
) -> Result<(StatusCode, Json<StoredReadoutEndpoint>), ApiError> {
    if body.endpoint.endpoint_name.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "endpoint_name must not be empty".into(),
        ));
    }
    let store = state.lock_store()?;
    let saved =
        store.upsert_readout_endpoint(&nct_id, body.program_id.as_deref(), &body.endpoint)?;
    Ok((StatusCode::CREATED, Json(saved)))
}

async fn delete_trial_endpoint<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((nct_id, endpoint_id)): Path<(String, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    let deleted = store.delete_readout_endpoint(&nct_id, endpoint_id)?;
    if deleted {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound(format!(
            "readout endpoint {endpoint_id} not found for trial {nct_id}"
        )))
    }
}

async fn get_trial_stat_forensics<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(nct_id): Path<String>,
) -> Result<Json<TrialStatForensicsResponse>, ApiError> {
    let normalized = nct_id.trim().to_ascii_uppercase();
    let stored = {
        let store = state.lock_store()?;
        store.list_readout_endpoints_by_nct(&normalized)?
    };
    let endpoints: Vec<ReadoutEndpoint> = stored.into_iter().map(|s| s.endpoint).collect();
    let reports = audit_readout_endpoints(&endpoints);
    Ok(Json(TrialStatForensicsResponse {
        nct_id: normalized,
        endpoint_count: endpoints.len(),
        reports,
    }))
}

// ---------------------------------------------------------------------------
// 2. Exposure-Normalized Safety Maturity & Organ-Origin Deconvolution
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Default)]
struct SafetyMaturityQuery {
    #[serde(default)]
    drug_class: Option<String>,
    #[serde(default)]
    target_gene: Option<String>,
    #[serde(default)]
    median_follow_up_months: Option<Decimal>,
    /// Optional comma-separated AE terms to deconvolve against GTEx/HPA & knockout liabilities.
    #[serde(default)]
    ae_terms: Option<String>,
}

#[derive(Debug, Serialize)]
struct TrialSafetyMaturityResponse {
    nct_id: String,
    drug_class: Option<String>,
    target_gene: Option<String>,
    #[serde(with = "rust_decimal::serde::str_option")]
    effective_median_follow_up_months: Option<Decimal>,
    arm_count: usize,
    exposure_normalized: Vec<ExposureNormalizedTolerability>,
    maturity_assessments: Vec<FollowUpMaturityAssessment>,
    available_class_benchmarks: Vec<DrugClassOnsetBenchmark>,
    normal_tissue_expression: Vec<NormalTissueExpression>,
    ae_organ_deconvolutions: Vec<AeOrganDeconvolution>,
}

async fn get_trial_safety_maturity<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(nct_id): Path<String>,
    Query(query): Query<SafetyMaturityQuery>,
) -> Result<Json<TrialSafetyMaturityResponse>, ApiError> {
    let normalized = nct_id.trim().to_ascii_uppercase();
    let target_gene = query
        .target_gene
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase);
    let drug_class = query
        .drug_class
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let (arms, profile_follow_up, profile_sae_terms, knockout_liabilities) = {
        let store = state.lock_store()?;
        let (arms, follow_up, sae_terms) =
            if let Some(profile) = store.get_trial_safety_profile_by_nct(&normalized)? {
                let fu = profile.effective_median_follow_up_months();
                (profile.arms, fu, profile.sae_terms)
            } else {
                let readouts = store.list_trial_readouts_by_nct(&normalized)?;
                let slices = readouts
                    .iter()
                    .flat_map(build_safety_slices_from_readout)
                    .collect();
                (slices, None, Vec::new())
            };

        let liabilities = if let Some(ref sym) = target_gene {
            store
                .get_biological_target_by_symbol(sym)?
                .and_then(|t| t.open_targets_profile)
                .map(|p| p.safety_liabilities)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        (arms, follow_up, sae_terms, liabilities)
    };

    let effective_follow_up = query.median_follow_up_months.or(profile_follow_up);
    let exposure_normalized = compute_exposure_normalized_tolerability(&arms, effective_follow_up);

    let maturity_assessments = match effective_follow_up {
        Some(fu) if fu > Decimal::ZERO => {
            evaluate_follow_up_maturity(fu, drug_class.as_deref().unwrap_or(""), None)
        }
        _ => Vec::new(),
    };

    let mut normal_tissue_expression = Vec::new();
    let mut ae_organ_deconvolutions = Vec::new();
    if let Some(ref gene) = target_gene {
        if let Ok(expr) = state
            .research
            .tissue_expression
            .fetch_normal_expression(gene)
            .await
        {
            normal_tissue_expression = expr;
        }
        let ae_terms: Vec<String> = query
            .ae_terms
            .as_deref()
            .map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or(profile_sae_terms);
        if !ae_terms.is_empty() {
            ae_organ_deconvolutions = deconvolve_ae_organ_origin(
                &ae_terms,
                &normal_tissue_expression,
                &knockout_liabilities,
            );
        }
    }

    Ok(Json(TrialSafetyMaturityResponse {
        nct_id: normalized,
        drug_class,
        target_gene,
        effective_median_follow_up_months: effective_follow_up,
        arm_count: arms.len(),
        exposure_normalized,
        maturity_assessments,
        available_class_benchmarks: curated_class_onset_benchmarks(),
        normal_tissue_expression,
        ae_organ_deconvolutions,
    }))
}

// ---------------------------------------------------------------------------
// 3. Competitive Matrix Sets & Cross-Trial De-Biaser
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct UpsertCompetitiveMatrixRequest {
    #[serde(default)]
    id: Option<Uuid>,
    name: String,
    #[serde(default)]
    target_or_indication: String,
    #[serde(default)]
    therapeutic_area: TherapeuticAreaWeighting,
    #[serde(default)]
    entries: Vec<CompetitiveProgramEntry>,
}

#[derive(Debug, Deserialize)]
struct CompareCompetitiveMatrixRequest {
    #[serde(default)]
    therapeutic_area: TherapeuticAreaWeighting,
    entries: Vec<CompetitiveProgramEntry>,
}

async fn list_competitive_matrices<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<CompetitiveMatrixSet>>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(store.list_competitive_matrix_sets()?))
}

async fn upsert_competitive_matrix<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(body): Json<UpsertCompetitiveMatrixRequest>,
) -> Result<(StatusCode, Json<CompetitiveMatrixSet>), ApiError> {
    if body.name.trim().is_empty() {
        return Err(ApiError::BadRequest("name must not be empty".into()));
    }
    let store = state.lock_store()?;
    let saved = store.upsert_competitive_matrix_set(
        body.id,
        body.name.trim(),
        body.target_or_indication.trim(),
        body.therapeutic_area,
        &body.entries,
    )?;
    Ok((StatusCode::CREATED, Json(saved)))
}

async fn delete_competitive_matrix<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if store.delete_competitive_matrix_set(id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound(format!(
            "competitive matrix set {id} not found"
        )))
    }
}

async fn compare_competitive_matrix_inline(
    Json(body): Json<CompareCompetitiveMatrixRequest>,
) -> Result<Json<CompetitiveMatrixReport>, ApiError> {
    Ok(Json(compare_head_to_head(
        &body.entries,
        body.therapeutic_area,
    )))
}

async fn compare_saved_competitive_matrix<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<Uuid>,
) -> Result<Json<CompetitiveMatrixReport>, ApiError> {
    let set = {
        let store = state.lock_store()?;
        store.get_competitive_matrix_set(id)?
    }
    .ok_or_else(|| ApiError::NotFound(format!("competitive matrix set {id} not found")))?;
    Ok(Json(compare_head_to_head(
        &set.entries,
        set.therapeutic_area,
    )))
}

// ---------------------------------------------------------------------------
// 4. Program Commercial Model, IP Exclusivity, Decimal rNPV & Regulatory
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct ProgramCommercialIpResponse {
    program_id: String,
    commercial_model: Option<CommercialModel>,
    ip_profile: Option<IpExclusivityProfile>,
    updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
struct PutProgramCommercialIpRequest {
    #[serde(default)]
    commercial_model: Option<CommercialModel>,
    #[serde(default)]
    ip_profile: Option<IpExclusivityProfile>,
}

#[derive(Debug, Deserialize, Default)]
struct PostRnpvRegulatoryRequest {
    #[serde(default)]
    commercial_model: Option<CommercialModel>,
    #[serde(default)]
    ip_profile: Option<IpExclusivityProfile>,
    #[serde(default)]
    valuation_year: Option<i32>,
    #[serde(default)]
    regulatory_input: Option<RegulatoryCompressionInput>,
}

#[derive(Debug, Serialize)]
struct ProgramRnpvRegulatoryResponse {
    program_id: String,
    used_default_model: bool,
    rnpv: RnpvValuation,
    regulatory: Option<RegulatoryCompressionReport>,
}

fn default_commercial_model(base_year: i32) -> CommercialModel {
    CommercialModel {
        launch_year: base_year + 4,
        peak_sales_usd: dec!(1000000000),
        years_to_peak: 5,
        loe_year: base_year + 14,
        post_loe_erosion_pct: dec!(80),
        operating_margin_pct: dec!(75),
        wacc_pct: dec!(12),
        tax_rate_pct: dec!(21),
        ownership_pct: dec!(100),
        royalty_tiers: Vec::new(),
        rd_spend_schedule: vec![
            AnnualRdSpend {
                year: base_year + 1,
                spend_usd: dec!(40000000),
            },
            AnnualRdSpend {
                year: base_year + 2,
                spend_usd: dec!(60000000),
            },
            AnnualRdSpend {
                year: base_year + 3,
                spend_usd: dec!(50000000),
            },
        ],
        pos_pct: dec!(35),
        ramp_curve: RampCurve::SCurve,
    }
}

async fn get_program_commercial_ip<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramCommercialIpResponse>, ApiError> {
    let store = state.lock_store()?;
    let model_row = store.get_program_commercial_model(&program_id)?;
    let ip_row = store.get_program_ip_exclusivity(&program_id)?;
    let updated_at = match (
        model_row.as_ref().map(|(_, t)| *t),
        ip_row.as_ref().map(|(_, t)| *t),
    ) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    Ok(Json(ProgramCommercialIpResponse {
        program_id,
        commercial_model: model_row.map(|(m, _)| m),
        ip_profile: ip_row.map(|(ip, _)| ip),
        updated_at,
    }))
}

async fn put_program_commercial_ip<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
    Json(body): Json<PutProgramCommercialIpRequest>,
) -> Result<Json<ProgramCommercialIpResponse>, ApiError> {
    if body.commercial_model.is_none() && body.ip_profile.is_none() {
        return Err(ApiError::BadRequest(
            "at least one of commercial_model or ip_profile must be provided".into(),
        ));
    }
    let store = state.lock_store()?;
    if let Some(ref model) = body.commercial_model {
        store.upsert_program_commercial_model(&program_id, model)?;
    }
    if let Some(ref ip) = body.ip_profile {
        store.upsert_program_ip_exclusivity(&program_id, ip)?;
    }
    let model_row = store.get_program_commercial_model(&program_id)?;
    let ip_row = store.get_program_ip_exclusivity(&program_id)?;
    let updated_at = match (
        model_row.as_ref().map(|(_, t)| *t),
        ip_row.as_ref().map(|(_, t)| *t),
    ) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    Ok(Json(ProgramCommercialIpResponse {
        program_id,
        commercial_model: model_row.map(|(m, _)| m),
        ip_profile: ip_row.map(|(ip, _)| ip),
        updated_at,
    }))
}

async fn get_program_rnpv_regulatory<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramRnpvRegulatoryResponse>, ApiError> {
    let valuation_year = Utc::now().year();
    let (stored_model, stored_ip) = {
        let store = state.lock_store()?;
        (
            store
                .get_program_commercial_model(&program_id)?
                .map(|(m, _)| m),
            store
                .get_program_ip_exclusivity(&program_id)?
                .map(|(ip, _)| ip),
        )
    };
    let used_default_model = stored_model.is_none();
    let model = stored_model.unwrap_or_else(|| default_commercial_model(valuation_year));
    let rnpv = calculate_rnpv(&model, stored_ip.as_ref(), valuation_year);

    Ok(Json(ProgramRnpvRegulatoryResponse {
        program_id,
        used_default_model,
        rnpv,
        regulatory: None,
    }))
}

async fn post_program_rnpv_regulatory<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
    Json(body): Json<PostRnpvRegulatoryRequest>,
) -> Result<Json<ProgramRnpvRegulatoryResponse>, ApiError> {
    let valuation_year = body.valuation_year.unwrap_or_else(|| Utc::now().year());
    let (stored_model, stored_ip) = {
        let store = state.lock_store()?;
        (
            store
                .get_program_commercial_model(&program_id)?
                .map(|(m, _)| m),
            store
                .get_program_ip_exclusivity(&program_id)?
                .map(|(ip, _)| ip),
        )
    };

    let (model, used_default_model) = match body.commercial_model.or(stored_model) {
        Some(m) => (m, false),
        None => (default_commercial_model(valuation_year), true),
    };
    let ip = body.ip_profile.or(stored_ip);
    let rnpv = calculate_rnpv(&model, ip.as_ref(), valuation_year);
    let regulatory = body
        .regulatory_input
        .as_ref()
        .map(evaluate_regulatory_compression);

    Ok(Json(ProgramRnpvRegulatoryResponse {
        program_id,
        used_default_model,
        rnpv,
        regulatory,
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use chrono::Duration;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::app::server::{AppState, ResearchServices, router};
    use crate::app::storage::Store;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::research::ClinicalTrial;
    use crate::domain::safety_forensics::{
        ArmSafetySlice, ExpressionLevel, NormalTissueExpression, TrialSafetyProfile,
    };
    use crate::ids::ClinicalTrialId;
    use crate::market_data::MockProvider;
    use crate::research_data::{BoxFuture, ResearchDataError, TissueExpressionProvider};

    use super::*;

    struct MockTissueProvider;

    impl TissueExpressionProvider for MockTissueProvider {
        fn provider_key(&self) -> &'static str {
            "mock_gtex_hpa"
        }

        fn fetch_normal_expression<'a>(
            &'a self,
            gene_symbol: &'a str,
        ) -> BoxFuture<'a, Result<Vec<NormalTissueExpression>, ResearchDataError>> {
            let sym = gene_symbol.to_ascii_uppercase();
            Box::pin(async move {
                Ok(vec![
                    NormalTissueExpression {
                        gene_symbol: sym.clone(),
                        organ: "Pulmonary".into(),
                        tissue_name: "Lung".into(),
                        rna_tpm: Some(dec!(42.5)),
                        protein_level: Some(ExpressionLevel::High),
                        source: "GTEx+HPA".into(),
                    },
                    NormalTissueExpression {
                        gene_symbol: sym,
                        organ: "Hepatic".into(),
                        tissue_name: "Liver".into(),
                        rna_tpm: Some(dec!(0.3)),
                        protein_level: Some(ExpressionLevel::None),
                        source: "GTEx+HPA".into(),
                    },
                ])
            })
        }
    }

    async fn body_json(resp: axum::response::Response) -> Value {
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn phase9a_stat_forensics_endpoints_and_audit_flow() {
        let store = Store::open_in_memory().unwrap();
        let state = AppState::new(store, MockProvider::new(), Duration::minutes(5));
        let app = router(state);

        // POST binary endpoint (21/50 vs 11/50 -> FI = 1, unstable)
        let create_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/research/trials/NCT04917874/endpoints")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "program_id": "prog-adc-1",
                            "endpoint_name": "ORR (BICR)",
                            "hierarchy": "primary",
                            "endpoint_type": "binary",
                            "higher_is_better": true,
                            "drug_n": 50,
                            "drug_events": 22,
                            "ctrl_n": 50,
                            "ctrl_events": 11,
                            "drug_censored": 4,
                            "ctrl_censored": 1,
                            "p_value": "0.049"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_resp.status(), StatusCode::CREATED);
        let created = body_json(create_resp).await;
        let endpoint_id = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["nct_id"], "NCT04917874");

        // GET endpoints list
        let list_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/research/trials/NCT04917874/endpoints")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let listed = body_json(list_resp).await;
        assert_eq!(listed.as_array().unwrap().len(), 1);

        // GET stat-forensics
        let audit_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/research/trials/NCT04917874/stat-forensics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(audit_resp.status(), StatusCode::OK);
        let audit = body_json(audit_resp).await;
        assert_eq!(audit["endpoint_count"], 1);
        assert_eq!(audit["reports"][0]["fragility"]["fragility_index"], 1);
        assert_eq!(audit["reports"][0]["fragility"]["unstable_signal"], true);

        // DELETE endpoint
        let del_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!(
                        "/api/research/trials/NCT04917874/endpoints/{endpoint_id}"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn phase9a_safety_maturity_and_organ_deconvolution() {
        let store = Store::open_in_memory().unwrap();
        let asset = Asset::new(
            Ticker::new("ADCX"),
            "ADC Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset).unwrap();
        let trial_id = ClinicalTrialId::new();
        let now = Utc::now();
        let trial = ClinicalTrial {
            id: trial_id,
            asset_id: asset.id(),
            program_id: None,
            nct_id: "NCT05551234".into(),
            brief_title: "Phase 2 ADC Study".into(),
            phase: "Phase 2".into(),
            overall_status: "ACTIVE_NOT_RECRUITING".into(),
            conditions: vec!["HER2+ Breast Cancer".into()],
            interventions: vec!["ADC-101".into()],
            enrollment: Some(100),
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: None,
            endpoint_hardness_override: None,
            source: "manual".into(),
            external_id: None,
            last_synced_at: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };
        store.create_clinical_trial(&trial).unwrap();

        let profile = TrialSafetyProfile {
            trial_id,
            nct_id: "NCT05551234".into(),
            arms: vec![ArmSafetySlice {
                arm_name: "ADC 5.4 mg/kg".into(),
                started_n: Some(100),
                ae_dropout_n: Some(8),
                median_follow_up_months: Some(dec!(4.0)),
                dose_reductions_n: Some(26),
                dose_interruptions_n: Some(32),
                non_pd_consent_withdrawals_n: Some(9),
                ..Default::default()
            }],
            sae_terms: vec!["interstitial lung disease".into(), "hepatotoxicity".into()],
            source: "manual".into(),
            fetched_at: now,
        };
        store.upsert_trial_safety_profile(&profile).unwrap();

        let services = ResearchServices {
            tissue_expression: Arc::new(MockTissueProvider),
            ..ResearchServices::default()
        };
        let state = AppState::new(store, MockProvider::new(), Duration::minutes(5))
            .with_research_services(services);
        let app = router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/research/trials/NCT05551234/safety-maturity?drug_class=ADC&target_gene=ERBB2&ae_terms=interstitial%20lung%20disease,hepatotoxicity")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp).await;
        assert_eq!(body["arm_count"], 1);
        assert_eq!(body["exposure_normalized"].as_array().unwrap().len(), 1);
        assert!(
            body["maturity_assessments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["is_immature"] == true)
        );
        let deconvs = body["ae_organ_deconvolutions"].as_array().unwrap();
        assert_eq!(deconvs.len(), 2);
        assert_eq!(deconvs[0]["origin_tag"], "on_target_class_ceiling");
        assert_eq!(deconvs[1]["origin_tag"], "off_target_chemical_liability");
    }

    #[tokio::test]
    async fn phase9a_competitive_matrix_crud_and_compare() {
        let store = Store::open_in_memory().unwrap();
        let state = AppState::new(store, MockProvider::new(), Duration::minutes(5));
        let app = router(state);

        let entries = json!([
            {
                "program_name": "Candidate-TYK2",
                "sponsor": "BioCo",
                "trial_name": "TYK-201",
                "phase": "Phase 2b",
                "is_candidate": true,
                "endpoint_name": "PASI-90",
                "efficacy_value": "55",
                "efficacy_unit": "%",
                "higher_is_better": true,
                "sample_size_n": 120,
                "dosing_schedule": "PO QD",
                "baseline": {
                    "biologic_naive_pct": "90",
                    "assessment_method": "inv",
                    "study_design": "single_arm"
                }
            },
            {
                "program_name": "SoC-Biologic",
                "sponsor": "PharmaCo",
                "trial_name": "PIVOTAL-3",
                "phase": "Phase 3",
                "is_candidate": false,
                "endpoint_name": "PASI-90",
                "efficacy_value": "45",
                "efficacy_unit": "%",
                "higher_is_better": true,
                "sample_size_n": 400,
                "dosing_schedule": "SC Q4W",
                "baseline": {
                    "biologic_naive_pct": "40",
                    "assessment_method": "bicr",
                    "study_design": "randomized_double_blind"
                }
            }
        ]);

        // Save matrix set
        let save_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/research/competitive-matrices")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "name": "Psoriasis TYK2 Matrix",
                            "target_or_indication": "Plaque Psoriasis",
                            "therapeutic_area": "immunology",
                            "entries": entries
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(save_resp.status(), StatusCode::CREATED);
        let saved = body_json(save_resp).await;
        let matrix_id = saved["id"].as_str().unwrap().to_string();

        // GET saved compare
        let cmp_saved = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/research/competitive-matrices/{matrix_id}/compare"
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cmp_saved.status(), StatusCode::OK);
        let report = body_json(cmp_saved).await;
        assert_eq!(report["candidate_name"], "Candidate-TYK2");
        assert_eq!(report["pairwise_comparisons"].as_array().unwrap().len(), 1);

        // POST inline compare
        let cmp_inline = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/research/competitive-matrices/compare")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "therapeutic_area": "immunology",
                            "entries": entries
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cmp_inline.status(), StatusCode::OK);

        // DELETE saved matrix
        let del_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/research/competitive-matrices/{matrix_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn phase9a_commercial_ip_and_rnpv_regulatory() {
        let store = Store::open_in_memory().unwrap();
        let state = AppState::new(store, MockProvider::new(), Duration::minutes(5));
        let app = router(state);

        // PUT commercial model + IP profile
        let put_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/research/programs/prog-rare-1/commercial-ip")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "commercial_model": {
                                "launch_year": 2029,
                                "peak_sales_usd": "1200000000",
                                "years_to_peak": 5,
                                "loe_year": 2038,
                                "post_loe_erosion_pct": "80",
                                "operating_margin_pct": "75",
                                "wacc_pct": "12",
                                "tax_rate_pct": "21",
                                "ownership_pct": "100",
                                "royalty_tiers": [],
                                "rd_spend_schedule": [
                                    { "year": 2027, "spend_usd": "50000000" }
                                ],
                                "pos_pct": "50",
                                "ramp_curve": "s_curve"
                            },
                            "ip_profile": {
                                "latest_composition_expiry": "2041-06-30",
                                "fda_exclusivity_end": "2040-01-01",
                                "exclusivity_type": "biologic_12yr",
                                "orange_purple_book_source": "Purple Book"
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_resp.status(), StatusCode::OK);
        let stored = body_json(put_resp).await;
        assert_eq!(stored["program_id"], "prog-rare-1");
        assert_eq!(stored["commercial_model"]["peak_sales_usd"], "1200000000");

        // GET rnpv-regulatory (uses stored model + IP)
        let get_rnpv = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/research/programs/prog-rare-1/rnpv-regulatory")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_rnpv.status(), StatusCode::OK);
        let rnpv_body = body_json(get_rnpv).await;
        assert_eq!(rnpv_body["used_default_model"], false);
        assert_eq!(rnpv_body["rnpv"]["effective_loe_year"], 2041);
        assert!(rnpv_body["regulatory"].is_null());

        // POST rnpv-regulatory with FDA regulatory compression + PRV floor input
        let post_rnpv = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/research/programs/prog-rare-1/rnpv-regulatory")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "valuation_year": 2026,
                            "regulatory_input": {
                                "division": "rare_disease",
                                "trial_phase": "Phase 1/2",
                                "single_arm": true,
                                "enrollment_n": 36,
                                "surrogate_endpoint": "dystrophin expression",
                                "expedited_designations": ["rmat", "orphan", "rpdd"],
                                "enterprise_value_usd": "120000000",
                                "projected_approval_date": "2026-06-15",
                                "rpdd_granted_before_sunset": true
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(post_rnpv.status(), StatusCode::OK);
        let post_body = body_json(post_rnpv).await;
        assert_eq!(post_body["rnpv"]["valuation_year"], 2026);
        assert_eq!(post_body["regulatory"]["prv_eligible"], true);
        assert_eq!(post_body["regulatory"]["prv_floor_flag"], true);
    }
}
