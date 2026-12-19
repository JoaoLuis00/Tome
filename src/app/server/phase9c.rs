//! Phase 9C Asymmetric Biotech Alpha REST handlers:
//! - Silent Conviction Engine (Operational/Academic/Hiring/Patent Exhaust):
//!   `POST /api/research/silent-conviction/evaluate`
//!   `GET/PUT /api/research/programs/{id}/silent-conviction`
//! - Apex Specialist Cap-Table Cornering Forensics:
//!   `GET /api/research/captable/apex-specialists`
//!   `POST /api/research/captable/evaluate`
//!   `GET/PUT /api/research/companies/{ticker}/captable-forensics`
//! - Catalyst Readout Shockwave Scanner:
//!   `POST /api/research/shockwave/scan`
//!   `GET/POST /api/research/shockwave/scans`
//!   `DELETE /api/research/shockwave/scans/{id}`
//! - Big Pharma Shelf-Arbitrage Provenance Auditor:
//!   `POST /api/research/shelf-arbitrage/evaluate`
//!   `GET/PUT /api/research/programs/{id}/shelf-provenance`

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::captable_forensics::{
    ApexSpecialistFund, ApexTier, CapTableCorneringReport, CapTableForensicsInput,
};
use crate::domain::shockwave_arbitrage::{
    ShelfArbitrageReport, ShelfProvenanceInput, ShockwaveEventInput, ShockwaveScanReport,
};
use crate::domain::silent_conviction::{SilentConvictionInput, SilentConvictionReport};
use crate::engine::captable_forensics::{evaluate_captable_cornering, seeded_apex_specialists};
use crate::engine::shockwave_arbitrage::{evaluate_shelf_arbitrage, scan_readout_shockwave};
use crate::engine::silent_conviction::evaluate_silent_conviction;
use crate::market_data::MarketDataProvider;

use super::{ApiError, AppState};

pub(super) fn routes<P>() -> Router<AppState<P>>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    Router::new()
        .route(
            "/api/research/silent-conviction/evaluate",
            post(evaluate_silent_conviction_inline),
        )
        .route(
            "/api/research/programs/{id}/silent-conviction",
            get(get_program_silent_conviction::<P>).put(put_program_silent_conviction::<P>),
        )
        .route(
            "/api/research/captable/apex-specialists",
            get(list_apex_specialists),
        )
        .route(
            "/api/research/captable/evaluate",
            post(evaluate_captable_inline),
        )
        .route(
            "/api/research/companies/{ticker}/captable-forensics",
            get(get_company_captable_forensics::<P>).put(put_company_captable_forensics::<P>),
        )
        .route("/api/research/shockwave/scan", post(scan_shockwave_inline))
        .route(
            "/api/research/shockwave/scans",
            get(list_shockwave_scans::<P>).post(save_shockwave_scan::<P>),
        )
        .route(
            "/api/research/shockwave/scans/{id}",
            delete(delete_shockwave_scan::<P>),
        )
        .route(
            "/api/research/shelf-arbitrage/evaluate",
            post(evaluate_shelf_arbitrage_inline),
        )
        .route(
            "/api/research/programs/{id}/shelf-provenance",
            get(get_program_shelf_provenance::<P>).put(put_program_shelf_provenance::<P>),
        )
}

// ---------------------------------------------------------------------------
// 1. Silent Conviction Engine
// ---------------------------------------------------------------------------

async fn evaluate_silent_conviction_inline(
    Json(input): Json<SilentConvictionInput>,
) -> Result<Json<SilentConvictionReport>, ApiError> {
    Ok(Json(evaluate_silent_conviction(&input)))
}

eval_saved_handlers! {
    resp: ProgramSilentConvictionResponse,
    key: program_id,
    upper_key: false,
    out: report,
    input: SilentConvictionInput,
    output: SilentConvictionReport,
    get_fn: get_program_silent_conviction,
    put_fn: put_program_silent_conviction,
    store_get: get_program_silent_conviction,
    store_put: upsert_program_silent_conviction,
    eval: evaluate_silent_conviction,
}

// ---------------------------------------------------------------------------
// 2. Apex Specialist Cap-Table Cornering Forensics
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
struct ApexSpecialistsQuery {
    #[serde(default)]
    tier: Option<String>,
    #[serde(default)]
    q: Option<String>,
}

#[derive(Debug, Serialize)]
struct ApexSpecialistsListResponse {
    count: usize,
    specialists: Vec<ApexSpecialistFund>,
}

fn parse_apex_tier(raw: &str) -> Result<ApexTier, ApiError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "tier1_apex" | "tier1" | "1" => Ok(ApexTier::Tier1Apex),
        "tier2_specialist" | "tier2" | "2" => Ok(ApexTier::Tier2Specialist),
        other => Err(ApiError::BadRequest(format!(
            "unknown apex tier '{other}'; expected one of: tier1_apex, tier2_specialist"
        ))),
    }
}

async fn list_apex_specialists(
    Query(query): Query<ApexSpecialistsQuery>,
) -> Result<Json<ApexSpecialistsListResponse>, ApiError> {
    let tier_filter = query
        .tier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(parse_apex_tier)
        .transpose()?;
    let q_filter = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let specialists: Vec<ApexSpecialistFund> = seeded_apex_specialists()
        .into_iter()
        .filter(|fund| tier_filter.is_none_or(|t| fund.tier == t))
        .filter(|fund| {
            let Some(ref needle) = q_filter else {
                return true;
            };
            fund.name.to_ascii_lowercase().contains(needle)
                || fund.short_name.to_ascii_lowercase().contains(needle)
                || fund.cik.to_ascii_lowercase().contains(needle)
                || fund
                    .aliases
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(needle))
        })
        .collect();

    Ok(Json(ApexSpecialistsListResponse {
        count: specialists.len(),
        specialists,
    }))
}

async fn evaluate_captable_inline(
    Json(input): Json<CapTableForensicsInput>,
) -> Result<Json<CapTableCorneringReport>, ApiError> {
    Ok(Json(evaluate_captable_cornering(&input)))
}

eval_saved_handlers! {
    resp: CompanyCapTableForensicsResponse,
    key: ticker,
    upper_key: true,
    out: report,
    input: CapTableForensicsInput,
    output: CapTableCorneringReport,
    get_fn: get_company_captable_forensics,
    put_fn: put_company_captable_forensics,
    store_get: get_company_captable_forensics,
    store_put: upsert_company_captable_forensics,
    eval: evaluate_captable_cornering,
}

// ---------------------------------------------------------------------------
// 3. Catalyst Readout Shockwave Scanner
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct SaveShockwaveScanRequest {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    label: Option<String>,
    input: ShockwaveEventInput,
}

#[derive(Debug, Serialize)]
struct SavedShockwaveScanResponse {
    id: String,
    label: String,
    input: ShockwaveEventInput,
    report: ShockwaveScanReport,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
struct ShockwaveScansListResponse {
    count: usize,
    scans: Vec<SavedShockwaveScanResponse>,
}

async fn scan_shockwave_inline(
    Json(input): Json<ShockwaveEventInput>,
) -> Result<Json<ShockwaveScanReport>, ApiError> {
    Ok(Json(scan_readout_shockwave(&input)))
}

async fn list_shockwave_scans<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<ShockwaveScansListResponse>, ApiError> {
    let saved = {
        let store = state.lock_store()?;
        store.list_shockwave_event_scans()?
    };
    let scans: Vec<SavedShockwaveScanResponse> = saved
        .into_iter()
        .map(|row| {
            let report = scan_readout_shockwave(&row.input);
            SavedShockwaveScanResponse {
                id: row.id,
                label: row.label,
                input: row.input,
                report,
                updated_at: row.updated_at,
            }
        })
        .collect();
    Ok(Json(ShockwaveScansListResponse {
        count: scans.len(),
        scans,
    }))
}

async fn save_shockwave_scan<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(body): Json<SaveShockwaveScanRequest>,
) -> Result<Json<SavedShockwaveScanResponse>, ApiError> {
    let id = body
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::now_v7().to_string());
    let label = body
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "{} — {} ({})",
                body.input.event_ticker, body.input.event_program, body.input.target
            )
        });

    let report = scan_readout_shockwave(&body.input);
    let saved = {
        let store = state.lock_store()?;
        store.upsert_shockwave_event_scan(&id, &label, &body.input)?
    };
    Ok(Json(SavedShockwaveScanResponse {
        id: saved.id,
        label: saved.label,
        input: saved.input,
        report,
        updated_at: saved.updated_at,
    }))
}

async fn delete_shockwave_scan<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let deleted = {
        let store = state.lock_store()?;
        store.delete_shockwave_event_scan(&id)?
    };
    if deleted {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound(format!(
            "shockwave event scan '{id}' not found"
        )))
    }
}

// ---------------------------------------------------------------------------
// 4. Big Pharma Shelf-Arbitrage Provenance Auditor
// ---------------------------------------------------------------------------

async fn evaluate_shelf_arbitrage_inline(
    Json(input): Json<ShelfProvenanceInput>,
) -> Result<Json<ShelfArbitrageReport>, ApiError> {
    Ok(Json(evaluate_shelf_arbitrage(&input)))
}

eval_saved_handlers! {
    resp: ProgramShelfProvenanceResponse,
    key: program_id,
    upper_key: false,
    out: report,
    input: ShelfProvenanceInput,
    output: ShelfArbitrageReport,
    get_fn: get_program_shelf_provenance,
    put_fn: put_program_shelf_provenance,
    store_get: get_program_shelf_provenance,
    store_put: upsert_program_shelf_provenance,
    eval: evaluate_shelf_arbitrage,
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode};
    use chrono::NaiveDate;
    use rust_decimal::dec;
    use serde_json::json;

    use crate::app::server::router;
    use crate::domain::captable_forensics::{
        BlockerCap, CapTableForensicsInput, ExecutiveRole, InsiderBuyInput, SpecialistHoldingInput,
    };
    use crate::domain::research::{DrugModality, ProgramStage};
    use crate::domain::shockwave_arbitrage::{
        DeliveryPkProfile, ReadoutOutcome, ShelfProvenanceInput, ShockwaveEventInput,
        ShockwavePeerInput, TargetPathwayOverlap,
    };
    use crate::domain::silent_conviction::SilentConvictionInput;

    use crate::app::server::test_support::{send_json, test_state};

    #[tokio::test]
    async fn silent_conviction_evaluate_and_program_roundtrip() {
        let app = router(test_state());
        let input = SilentConvictionInput {
            program_name: "SIG-202".into(),
            sponsor_name: "Signal Bio".into(),
            as_of_date: NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
            pivotal_readout_date: Some(NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()),
            trials: vec![],
            trial_deltas: vec![],
            academic_works: vec![],
            job_postings: vec![],
            patents: vec![],
        };

        // Stateless evaluate
        let (status, report) = send_json(
            &app,
            Method::POST,
            "/api/research/silent-conviction/evaluate",
            Some(serde_json::to_value(&input).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["program_name"], "SIG-202");

        // GET before PUT returns null fields
        let (status, empty) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-sc-1/silent-conviction",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(empty["input"].is_null());
        assert!(empty["report"].is_null());

        // PUT persists and returns live report
        let (status, saved) = send_json(
            &app,
            Method::PUT,
            "/api/research/programs/prog-sc-1/silent-conviction",
            Some(serde_json::to_value(&input).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["program_id"], "prog-sc-1");
        assert_eq!(saved["report"]["program_name"], "SIG-202");

        // GET reloads persisted input + live report
        let (status, loaded) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-sc-1/silent-conviction",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(loaded["input"]["program_name"], "SIG-202");
        assert_eq!(loaded["report"]["program_name"], "SIG-202");
    }

    #[tokio::test]
    async fn captable_specialists_evaluate_and_company_roundtrip() {
        let app = router(test_state());

        // List apex specialists
        let (status, all) = send_json(
            &app,
            Method::GET,
            "/api/research/captable/apex-specialists",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(all["count"].as_u64().unwrap() >= 10);

        // Filter by tier
        let (status, tier1) = send_json(
            &app,
            Method::GET,
            "/api/research/captable/apex-specialists?tier=tier1_apex",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(tier1["count"].as_u64().unwrap() >= 1);
        for item in tier1["specialists"].as_array().unwrap() {
            assert_eq!(item["tier"], "tier1_apex");
        }

        // Invalid tier -> 400
        let (status, _) = send_json(
            &app,
            Method::GET,
            "/api/research/captable/apex-specialists?tier=invalid",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let input = CapTableForensicsInput {
            ticker: "APEX".into(),
            basic_shares_outstanding: dec!(40_000_000),
            holdings: vec![SpecialistHoldingInput {
                fund_name: "Baker Bros. Advisors LP".into(),
                cik: Some("0001263508".into()),
                reported_form: "SC 13G".into(),
                filing_date: Some(NaiveDate::from_ymd_opt(2026, 5, 10).unwrap()),
                common_shares: dec!(3_800_000),
                pre_funded_warrant_shares: dec!(4_200_000),
                convertible_preferred_shares: dec!(0),
                standard_warrant_shares: dec!(0),
                blocker_cap: Some(BlockerCap::Cap999),
                reported_beneficial_pct: Some(dec!(9.5)),
            }],
            financings: vec![],
            insider_buys: vec![InsiderBuyInput {
                filing_date: NaiveDate::from_ymd_opt(2026, 5, 15).unwrap(),
                insider_name: "Dr. Jane Doe".into(),
                role: ExecutiveRole::Cmo,
                shares_purchased: dec!(25_000),
                price_per_share: dec!(12.0),
                total_value_usd: dec!(300_000),
                is_10b5_1_plan: false,
                is_open_market_purchase: true,
                accession_number: None,
            }],
            cic_8k_events: vec![],
        };

        // Stateless evaluate
        let (status, report) = send_json(
            &app,
            Method::POST,
            "/api/research/captable/evaluate",
            Some(serde_json::to_value(&input).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["ticker"], "APEX");
        assert_eq!(report["tier1_apex_count"], 1);

        // Company PUT/GET (case-insensitive ticker normalization)
        let (status, saved) = send_json(
            &app,
            Method::PUT,
            "/api/research/companies/apex/captable-forensics",
            Some(serde_json::to_value(&input).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["ticker"], "APEX");
        assert_eq!(saved["report"]["tier1_apex_count"], 1);

        let (status, loaded) = send_json(
            &app,
            Method::GET,
            "/api/research/companies/APEX/captable-forensics",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(loaded["input"]["ticker"], "APEX");
        assert_eq!(loaded["report"]["tier1_apex_count"], 1);
    }

    #[tokio::test]
    async fn shockwave_scan_and_saved_scans_crud_roundtrip() {
        let app = router(test_state());
        let input = ShockwaveEventInput {
            event_ticker: "BOOM".into(),
            event_program: "BOOM-1".into(),
            target: "TYK2".into(),
            pathway: "JAK-STAT".into(),
            indication: "Psoriasis".into(),
            outcome: ReadoutOutcome::OffTargetSafetyBlowup,
            event_modality: DrugModality::SmallMolecule,
            event_delivery_pk: DeliveryPkProfile::OralSystemic,
            event_selectivity_ratio: Some(dec!(5)),
            failure_mechanism_notes: Some("Off-target JAK2 tox".into()),
            peers: vec![ShockwavePeerInput {
                ticker: "SHLD".into(),
                company_name: "Shield Bio".into(),
                program_name: "SHLD-9".into(),
                target: "TYK2".into(),
                pathway: "JAK-STAT".into(),
                indication: "Psoriasis".into(),
                modality: DrugModality::SmallMolecule,
                delivery_pk: DeliveryPkProfile::OralSystemic,
                target_overlap: TargetPathwayOverlap::SameTargetDistinctBinding,
                stock_drawdown_pct: dec!(-28),
                selectivity_ratio: Some(dec!(1000)),
                differentiation_notes: vec!["Allosteric JH2 selective".into()],
            }],
        };

        // Stateless scan
        let (status, report) = send_json(
            &app,
            Method::POST,
            "/api/research/shockwave/scan",
            Some(serde_json::to_value(&input).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["event_ticker"], "BOOM");
        assert_eq!(report["sympathy_crash_count"], 1);

        // Save scan (auto-generated id + default label)
        let (status, created) = send_json(
            &app,
            Method::POST,
            "/api/research/shockwave/scans",
            Some(json!({ "input": input })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let scan_id = created["id"].as_str().unwrap().to_string();
        assert!(!scan_id.is_empty());
        assert_eq!(created["report"]["sympathy_crash_count"], 1);

        // List scans
        let (status, listed) =
            send_json(&app, Method::GET, "/api/research/shockwave/scans", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["count"], 1);
        assert_eq!(listed["scans"][0]["id"], scan_id);

        // Delete scan -> 204, second delete -> 404
        let (status, _) = send_json(
            &app,
            Method::DELETE,
            &format!("/api/research/shockwave/scans/{scan_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let (status, _) = send_json(
            &app,
            Method::DELETE,
            &format!("/api/research/shockwave/scans/{scan_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn shelf_arbitrage_evaluate_and_program_roundtrip() {
        let app = router(test_state());
        let input = ShelfProvenanceInput {
            current_ticker: "GEM".into(),
            current_sponsor: "Gemstone Bio".into(),
            program_name: "GEM-77".into(),
            inchikey: None,
            synonyms: vec!["PF-06821497".into()],
            prior_trials: vec![],
            patent_transfers: vec![],
            current_stage: ProgramStage::Phase2,
            highest_derisked_phase_at_shelving: Some(ProgramStage::Phase2),
            shelving_notes: vec!["Portfolio reprioritization post-acquisition".into()],
            is_focused_biotech_acquirer: true,
            upfront_deal_value_usd_m: Some(dec!(30)),
        };

        // Stateless evaluate
        let (status, report) = send_json(
            &app,
            Method::POST,
            "/api/research/shelf-arbitrage/evaluate",
            Some(serde_json::to_value(&input).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(report["big_pharma_origin_detected"], true);

        // GET before PUT returns null fields
        let (status, empty) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-shelf-1/shelf-provenance",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(empty["input"].is_null());
        assert!(empty["report"].is_null());

        // PUT persists and returns live report
        let (status, saved) = send_json(
            &app,
            Method::PUT,
            "/api/research/programs/prog-shelf-1/shelf-provenance",
            Some(serde_json::to_value(&input).unwrap()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(saved["program_id"], "prog-shelf-1");
        assert_eq!(saved["report"]["big_pharma_origin_detected"], true);

        // GET reloads persisted input + live report
        let (status, loaded) = send_json(
            &app,
            Method::GET,
            "/api/research/programs/prog-shelf-1/shelf-provenance",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(loaded["input"]["program_name"], "GEM-77");
        assert_eq!(loaded["report"]["big_pharma_origin_detected"], true);
    }
}
