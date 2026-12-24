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

use super::{ApiError, AppState, deleted_or_404, opt_trimmed, require_row};

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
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
    Ok(Json(store.list_readout_endpoints_by_nct(&nct_id)?))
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
    if store.delete_readout_endpoint(&nct_id, endpoint_id)? {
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
    let stored = state.with_store(|s| Ok(s.list_readout_endpoints_by_nct(&normalized)?))?;
    let endpoints: Vec<ReadoutEndpoint> = stored.into_iter().map(|s| s.endpoint).collect();
    let reports = audit_readout_endpoints(&endpoints);
    Ok(Json(TrialStatForensicsResponse {
        nct_id: normalized,
        endpoint_count: endpoints.len(),
        reports,
    }))
}

#[derive(Debug, Deserialize, Default)]
struct SafetyMaturityQuery {
    #[serde(default)]
    drug_class: Option<String>,
    #[serde(default)]
    target_gene: Option<String>,
    #[serde(default)]
    median_follow_up_months: Option<Decimal>,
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
    let target_gene = opt_trimmed(query.target_gene.as_deref()).map(|s| s.to_ascii_uppercase());
    let drug_class = opt_trimmed(query.drug_class.as_deref());

    let (arms, profile_fu, profile_sae, liabilities) = state.with_store(|store| {
        let (arms, fu, sae) = match store.get_trial_safety_profile_by_nct(&normalized)? {
            Some(p) => {
                let fu = p.effective_median_follow_up_months();
                (p.arms, fu, p.sae_terms)
            }
            None => (
                store
                    .list_trial_readouts_by_nct(&normalized)?
                    .iter()
                    .flat_map(build_safety_slices_from_readout)
                    .collect(),
                None,
                Vec::new(),
            ),
        };
        let liab = match &target_gene {
            Some(sym) => store
                .get_biological_target_by_symbol(sym)?
                .and_then(|t| t.open_targets_profile)
                .map(|p| p.safety_liabilities)
                .unwrap_or_default(),
            None => Vec::new(),
        };
        Ok((arms, fu, sae, liab))
    })?;

    let effective_fu = query.median_follow_up_months.or(profile_fu);
    let exposure_normalized = compute_exposure_normalized_tolerability(&arms, effective_fu);
    let maturity_assessments = match effective_fu {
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
                    .filter_map(|s| opt_trimmed(Some(s)))
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or(profile_sae);
        if !ae_terms.is_empty() {
            ae_organ_deconvolutions =
                deconvolve_ae_organ_origin(&ae_terms, &normal_tissue_expression, &liabilities);
        }
    }

    Ok(Json(TrialSafetyMaturityResponse {
        nct_id: normalized,
        drug_class,
        target_gene,
        effective_median_follow_up_months: effective_fu,
        arm_count: arms.len(),
        exposure_normalized,
        maturity_assessments,
        available_class_benchmarks: curated_class_onset_benchmarks(),
        normal_tissue_expression,
        ae_organ_deconvolutions,
    }))
}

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
    deleted_or_404(
        store.delete_competitive_matrix_set(id)?,
        "competitive matrix set",
        id,
    )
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
    let store = state.lock_store()?;
    let set = require_row(
        store.get_competitive_matrix_set(id)?,
        "competitive matrix set",
        id,
    )?;
    Ok(Json(compare_head_to_head(
        &set.entries,
        set.therapeutic_area,
    )))
}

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

fn default_commercial_model(y: i32) -> CommercialModel {
    CommercialModel {
        launch_year: y + 4,
        peak_sales_usd: dec!(1000000000),
        years_to_peak: 5,
        loe_year: y + 14,
        post_loe_erosion_pct: dec!(80),
        operating_margin_pct: dec!(75),
        wacc_pct: dec!(12),
        tax_rate_pct: dec!(21),
        ownership_pct: dec!(100),
        royalty_tiers: Vec::new(),
        rd_spend_schedule: vec![
            AnnualRdSpend {
                year: y + 1,
                spend_usd: dec!(40000000),
            },
            AnnualRdSpend {
                year: y + 2,
                spend_usd: dec!(60000000),
            },
            AnnualRdSpend {
                year: y + 3,
                spend_usd: dec!(50000000),
            },
        ],
        pos_pct: dec!(35),
        ramp_curve: RampCurve::SCurve,
    }
}

fn read_commercial_ip(
    store: &crate::app::storage::Store,
    program_id: &str,
) -> Result<ProgramCommercialIpResponse, ApiError> {
    let m = store.get_program_commercial_model(program_id)?;
    let ip = store.get_program_ip_exclusivity(program_id)?;
    let updated_at = match (m.as_ref().map(|x| x.1), ip.as_ref().map(|x| x.1)) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    Ok(ProgramCommercialIpResponse {
        program_id: program_id.to_string(),
        commercial_model: m.map(|x| x.0),
        ip_profile: ip.map(|x| x.0),
        updated_at,
    })
}

async fn get_program_commercial_ip<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramCommercialIpResponse>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(read_commercial_ip(&store, &program_id)?))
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
    Ok(Json(read_commercial_ip(&store, &program_id)?))
}

async fn get_program_rnpv_regulatory<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
) -> Result<Json<ProgramRnpvRegulatoryResponse>, ApiError> {
    let y = Utc::now().year();
    let cip = state.with_store(|s| read_commercial_ip(s, &program_id))?;
    let used_default_model = cip.commercial_model.is_none();
    let model = cip
        .commercial_model
        .unwrap_or_else(|| default_commercial_model(y));
    Ok(Json(ProgramRnpvRegulatoryResponse {
        program_id,
        used_default_model,
        rnpv: calculate_rnpv(&model, cip.ip_profile.as_ref(), y),
        regulatory: None,
    }))
}

async fn post_program_rnpv_regulatory<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(program_id): Path<String>,
    Json(body): Json<PostRnpvRegulatoryRequest>,
) -> Result<Json<ProgramRnpvRegulatoryResponse>, ApiError> {
    let y = body.valuation_year.unwrap_or_else(|| Utc::now().year());
    let cip = state.with_store(|s| read_commercial_ip(s, &program_id))?;
    let (model, used_default_model) = match body.commercial_model.or(cip.commercial_model) {
        Some(m) => (m, false),
        None => (default_commercial_model(y), true),
    };
    let ip = body.ip_profile.or(cip.ip_profile);
    Ok(Json(ProgramRnpvRegulatoryResponse {
        program_id,
        used_default_model,
        rnpv: calculate_rnpv(&model, ip.as_ref(), y),
        regulatory: body
            .regulatory_input
            .as_ref()
            .map(evaluate_regulatory_compression),
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::http::StatusCode;
    use chrono::Duration;
    use serde_json::json;

    use crate::app::server::test_support::{delete_json, get_json, post_json, put_json};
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

    #[tokio::test]
    async fn quant_forensics_stat_forensics_endpoints_and_audit_flow() {
        let app = router(AppState::new(
            Store::open_in_memory().unwrap(),
            MockProvider::new(),
            Duration::minutes(5),
        ));
        let (st, created) = post_json(
            &app,
            "/api/research/trials/NCT04917874/endpoints",
            json!({
                "program_id": "prog-adc-1", "endpoint_name": "ORR (BICR)", "hierarchy": "primary",
                "endpoint_type": "binary", "higher_is_better": true,
                "drug_n": 50, "drug_events": 22, "ctrl_n": 50, "ctrl_events": 11,
                "drug_censored": 4, "ctrl_censored": 1, "p_value": "0.049"
            }),
        )
        .await;
        assert_eq!(
            (st, created["nct_id"].as_str()),
            (StatusCode::CREATED, Some("NCT04917874"))
        );
        let ep_id = created["id"].as_str().unwrap().to_string();

        let (st, listed) = get_json(&app, "/api/research/trials/NCT04917874/endpoints").await;
        assert_eq!((st, listed.as_array().unwrap().len()), (StatusCode::OK, 1));

        let (st, audit) = get_json(&app, "/api/research/trials/NCT04917874/stat-forensics").await;
        assert_eq!(
            (
                st,
                audit["endpoint_count"].as_u64(),
                audit["reports"][0]["fragility"]["fragility_index"].as_i64(),
                audit["reports"][0]["fragility"]["unstable_signal"].as_bool()
            ),
            (StatusCode::OK, Some(1), Some(1), Some(true))
        );
        assert_eq!(
            delete_json(
                &app,
                &format!("/api/research/trials/NCT04917874/endpoints/{ep_id}")
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
    }

    #[tokio::test]
    async fn quant_forensics_safety_maturity_and_organ_deconvolution() {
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
        store
            .create_clinical_trial(&ClinicalTrial {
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
            })
            .unwrap();
        store
            .upsert_trial_safety_profile(&TrialSafetyProfile {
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
            })
            .unwrap();

        let services = ResearchServices {
            tissue_expression: Arc::new(MockTissueProvider),
            ..ResearchServices::default()
        };
        let app = router(
            AppState::new(store, MockProvider::new(), Duration::minutes(5))
                .with_research_services(services),
        );
        let (st, body) = get_json(&app, "/api/research/trials/NCT05551234/safety-maturity?drug_class=ADC&target_gene=ERBB2&ae_terms=interstitial%20lung%20disease,hepatotoxicity").await;
        assert_eq!(
            (
                st,
                body["arm_count"].as_u64(),
                body["exposure_normalized"].as_array().unwrap().len()
            ),
            (StatusCode::OK, Some(1), 1)
        );
        assert!(
            body["maturity_assessments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["is_immature"] == true)
        );
        let deconvs = body["ae_organ_deconvolutions"].as_array().unwrap();
        assert_eq!(
            (
                deconvs.len(),
                deconvs[0]["origin_tag"].as_str(),
                deconvs[1]["origin_tag"].as_str()
            ),
            (
                2,
                Some("on_target_class_ceiling"),
                Some("off_target_chemical_liability")
            )
        );
    }

    #[tokio::test]
    async fn quant_forensics_competitive_matrix_crud_and_compare() {
        let app = router(AppState::new(
            Store::open_in_memory().unwrap(),
            MockProvider::new(),
            Duration::minutes(5),
        ));
        let entries = json!([
            { "program_name": "Candidate-TYK2", "sponsor": "BioCo", "trial_name": "TYK-201", "phase": "Phase 2b", "is_candidate": true, "endpoint_name": "PASI-90", "efficacy_value": "55", "efficacy_unit": "%", "higher_is_better": true, "sample_size_n": 120, "dosing_schedule": "PO QD", "baseline": { "biologic_naive_pct": "90", "assessment_method": "inv", "study_design": "single_arm" } },
            { "program_name": "SoC-Biologic", "sponsor": "PharmaCo", "trial_name": "PIVOTAL-3", "phase": "Phase 3", "is_candidate": false, "endpoint_name": "PASI-90", "efficacy_value": "45", "efficacy_unit": "%", "higher_is_better": true, "sample_size_n": 400, "dosing_schedule": "SC Q4W", "baseline": { "biologic_naive_pct": "40", "assessment_method": "bicr", "study_design": "randomized_double_blind" } }
        ]);
        let (st, saved) = post_json(&app, "/api/research/competitive-matrices", json!({ "name": "Psoriasis TYK2 Matrix", "target_or_indication": "Plaque Psoriasis", "therapeutic_area": "immunology", "entries": entries })).await;
        assert_eq!(st, StatusCode::CREATED);
        let id = saved["id"].as_str().unwrap().to_string();

        let (st, report) = get_json(
            &app,
            &format!("/api/research/competitive-matrices/{id}/compare"),
        )
        .await;
        assert_eq!(
            (
                st,
                report["candidate_name"].as_str(),
                report["pairwise_comparisons"].as_array().unwrap().len()
            ),
            (StatusCode::OK, Some("Candidate-TYK2"), 1)
        );
        assert_eq!(
            post_json(
                &app,
                "/api/research/competitive-matrices/compare",
                json!({ "therapeutic_area": "immunology", "entries": entries })
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            delete_json(&app, &format!("/api/research/competitive-matrices/{id}"))
                .await
                .0,
            StatusCode::NO_CONTENT
        );
    }

    #[tokio::test]
    async fn quant_forensics_commercial_ip_and_rnpv_regulatory() {
        let app = router(AppState::new(
            Store::open_in_memory().unwrap(),
            MockProvider::new(),
            Duration::minutes(5),
        ));
        let (st, stored) = put_json(
            &app,
            "/api/research/programs/prog-rare-1/commercial-ip",
            json!({
                "commercial_model": { "launch_year": 2029, "peak_sales_usd": "1200000000", "years_to_peak": 5, "loe_year": 2038, "post_loe_erosion_pct": "80", "operating_margin_pct": "75", "wacc_pct": "12", "tax_rate_pct": "21", "ownership_pct": "100", "royalty_tiers": [], "rd_spend_schedule": [{ "year": 2027, "spend_usd": "50000000" }], "pos_pct": "50", "ramp_curve": "s_curve" },
                "ip_profile": { "latest_composition_expiry": "2041-06-30", "fda_exclusivity_end": "2040-01-01", "exclusivity_type": "biologic_12yr", "orange_purple_book_source": "Purple Book" }
            }),
        )
        .await;
        assert_eq!(
            (
                st,
                stored["program_id"].as_str(),
                stored["commercial_model"]["peak_sales_usd"].as_str()
            ),
            (StatusCode::OK, Some("prog-rare-1"), Some("1200000000"))
        );

        let (st, rnpv) = get_json(&app, "/api/research/programs/prog-rare-1/rnpv-regulatory").await;
        assert_eq!(
            (
                st,
                rnpv["used_default_model"].as_bool(),
                rnpv["rnpv"]["effective_loe_year"].as_i64(),
                rnpv["regulatory"].is_null()
            ),
            (StatusCode::OK, Some(false), Some(2041), true)
        );

        let (st, post_b) = post_json(
            &app,
            "/api/research/programs/prog-rare-1/rnpv-regulatory",
            json!({ "valuation_year": 2026, "regulatory_input": { "division": "rare_disease", "trial_phase": "Phase 1/2", "single_arm": true, "enrollment_n": 36, "surrogate_endpoint": "dystrophin expression", "expedited_designations": ["rmat", "orphan", "rpdd"], "enterprise_value_usd": "120000000", "projected_approval_date": "2026-06-15", "rpdd_granted_before_sunset": true } }),
        )
        .await;
        assert_eq!(
            (
                st,
                post_b["rnpv"]["valuation_year"].as_i64(),
                post_b["regulatory"]["prv_eligible"].as_bool(),
                post_b["regulatory"]["prv_floor_flag"].as_bool()
            ),
            (StatusCode::OK, Some(2026), Some(true), Some(true))
        );
    }
}
