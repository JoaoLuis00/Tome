use std::sync::Arc;

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use rust_decimal::{Decimal, dec};
use serde_json::json;

use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::clinical_evidence::{
    ReadoutAnalysisPopulation, ReadoutArmResult, ReadoutEndpointType, ReadoutSource, TrialReadout,
};
use crate::domain::research::{
    BiotechFinancials, Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial,
    DatePrecision, DrugModality, DrugProgram, FilingCategory, ProgramStage, SecFiling,
    TrialAmendment, TrialAmendmentKind, TrialAmendmentSeverity, TrialRevision,
};
use crate::domain::target_biology::{
    BiologicalTarget, ProgramTargetLink, TargetActionType, TargetBiologyProfile,
    TargetDiseaseAssociation,
};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::{
    BiologicalTargetId, CatalystId, ClinicalTrialId, DrugProgramId, TrialReadoutId, TrialRevisionId,
};
use crate::market_data::{AssetFundamentals, MockProvider, QuoteSummary};
use crate::research_data::{ClinicalTrialsProvider, MockResearchProvider};

use super::{AppState, get_json, patch_json, post_json, put_json, router};

#[tokio::test]
async fn phase_8a_endpoints_catalyst_risk_moa_exposure_forensics_rubric_and_blindspots() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let (now, today) = (Utc::now(), Utc::now().date_naive());

    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "NASDAQ",
        "Viking",
        Currency::Usd,
        AssetType::Stock,
    );
    let rival = Asset::new(
        Ticker::new("GPCR"),
        "NASDAQ",
        "Structure",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store.upsert_asset(&rival).unwrap();

    let tx = Transaction::new(
        portfolio.id(),
        vktx.id(),
        today - Duration::days(30),
        TransactionType::Buy {
            quantity: dec!(1000),
            price: dec!(50),
            fee: Decimal::ZERO,
        },
        None,
    )
    .unwrap();
    store.upsert_transaction(&tx).unwrap();
    store
        .upsert_cached_quote("VKTX", &QuoteSummary::from_price("VKTX", dec!(50), now))
        .unwrap();
    store
        .upsert_cached_fundamentals(
            "VKTX",
            &AssetFundamentals {
                symbol: "VKTX".into(),
                as_of: now,
                market_cap: Some(1_000_000_000),
                ..AssetFundamentals::empty("VKTX", now)
            },
        )
        .unwrap();

    let mut fin = BiotechFinancials::empty(vktx.id(), "USD");
    fin.cash_and_equivalents = Some(dec!(300_000_000));
    fin.total_debt = Some(Decimal::ZERO);
    fin.quarterly_operating_burn = Some(dec!(15_000_000));
    fin.period_end_date = Some(today);
    store.upsert_biotech_financials(&fin).unwrap();

    let disease = |id: &str, name: &str, overall, gen_score, drug| TargetDiseaseAssociation {
        disease_id: id.into(),
        disease_name: name.into(),
        overall_score: overall,
        genetic_association: Some(gen_score),
        somatic_mutation: None,
        known_drug: drug,
        animal_model: None,
        literature: None,
        affected_pathway: None,
    };
    let target = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: "GLP1R".into(),
        name: "Glucagon-like peptide 1 receptor".into(),
        ensembl_id: Some("ENSG00000112164".into()),
        uniprot_id: None,
        biotype: None,
        pathway: Some("Incretin Signaling".into()),
        biology_summary: String::new(),
        directionality_verified: None,
        open_targets_profile: Some(TargetBiologyProfile {
            ensembl_id: "ENSG00000112164".into(),
            approved_symbol: "GLP1R".into(),
            approved_name: "GLP1R".into(),
            biotype: None,
            uniprot_id: None,
            function_descriptions: Vec::new(),
            pathways: Vec::new(),
            associated_diseases: vec![
                disease("EFO_1", "obesity", dec!(0.85), dec!(0.78), Some(dec!(1.0))),
                disease("EFO_2", "acne", dec!(0.10), dec!(0.05), None),
            ],
            tractability: Vec::new(),
            baseline_expressions: Vec::new(),
            safety_liabilities: Vec::new(),
            subcellular_locations: Vec::new(),
            genetic_constraint: None,
            depmap_essentiality: Vec::new(),
            interactions: Vec::new(),
            known_drugs: Vec::new(),
            fetched_at: now,
        }),
        synced_at: Some(now),
        created_at: now,
        updated_at: now,
    };
    store.create_biological_target(&target).unwrap();

    let mk_prog = |asset_id, name: &str, modality, moa: &str, ind: &str, sales, pos| DrugProgram {
        id: DrugProgramId::new(),
        asset_id,
        name: name.into(),
        modality,
        mechanism_of_action: moa.into(),
        indication: ind.into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(sales),
        probability_of_success: Some(pos),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(4)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    let prog_vktx = mk_prog(
        vktx.id(),
        "VK2735",
        DrugModality::Bispecific,
        "Dual agonist",
        "Obesity",
        dec!(1_000_000_000),
        dec!(45),
    );
    let prog_rival = mk_prog(
        rival.id(),
        "GSBR-1290",
        DrugModality::SmallMolecule,
        "Oral agonist",
        "Acne",
        dec!(800_000_000),
        dec!(30),
    );
    store.create_drug_program(&prog_vktx).unwrap();
    store.create_drug_program(&prog_rival).unwrap();
    for pid in [prog_vktx.id, prog_rival.id] {
        store
            .upsert_program_target_link(&ProgramTargetLink {
                program_id: pid,
                target_id: target.id,
                action_type: TargetActionType::Agonist,
                notes: String::new(),
                created_at: now,
            })
            .unwrap();
    }

    let trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog_vktx.id),
        nct_id: "NCT06068946".into(),
        brief_title: "VANQUISH".into(),
        phase: "PHASE2".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(200),
        primary_completion_date: Some(today + Duration::days(15)),
        primary_completion_precision: Some(DatePrecision::Exact),
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "clinicaltrials_gov".into(),
        external_id: None,
        last_synced_at: Some(now),
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&trial).unwrap();
    store
        .insert_trial_revisions(&[TrialRevision {
            id: TrialRevisionId::new(),
            trial_id: trial.id,
            nct_id: trial.nct_id.clone(),
            detected_at: now,
            summary: "Enrollment cut 250 -> 200".into(),
            amendments: vec![TrialAmendment {
                kind: TrialAmendmentKind::EnrollmentChanged,
                field: "enrollment".into(),
                old_value: Some("250".into()),
                new_value: Some("200".into()),
                severity: TrialAmendmentSeverity::Critical,
                summary: "Enrollment cut".into(),
            }],
        }])
        .unwrap();
    store
        .upsert_sec_filings_batch(&[SecFiling {
            asset_id: vktx.id(),
            accession_number: "0001607678-26-000502".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: today - Duration::days(5),
            report_date: None,
            primary_document: Some("f8k.htm".into()),
            description: Some("Officer departure".into()),
            sec_url: "https://www.sec.gov/f8k".into(),
            source: "sec_edgar".into(),
            items: vec!["5.02".into()],
        }])
        .unwrap();

    let mk_cat = |asset_id, program_id, trial_id, title: &str, days| Catalyst {
        id: CatalystId::new(),
        asset_id,
        program_id,
        trial_id,
        title: title.into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Exact,
        target_date: today + Duration::days(days),
        date_label: (today + Duration::days(days)).to_string(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    let cat = mk_cat(
        vktx.id(),
        Some(prog_vktx.id),
        Some(trial.id),
        "Ph2b Obesity Readout",
        15,
    );
    store.create_catalyst(&cat).unwrap();

    let mock_research =
        Arc::new(MockResearchProvider::new().with_trial_search("glp1r", Vec::new()));
    let state = AppState::new(store, MockProvider::new(), Duration::minutes(15))
        .with_research_services(ResearchServices {
            clinical_trials: Arc::clone(&mock_research) as Arc<dyn ClinicalTrialsProvider>,
            ..ResearchServices::default()
        });
    let app = router(state.clone());

    let (status, target_detail) = get_json(&app, &format!("/api/targets/{}", target.id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        target_detail["biology_summary"]["matched_disease"],
        "obesity"
    );

    let (status, landscape) =
        get_json(&app, &format!("/api/programs/{}/landscape", prog_vktx.id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(landscape["query"]["terms"], "GLP1R");

    let (status, br_default) = get_json(&app, "/api/settings/binary-risk").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(br_default["post_miss_cash_haircut_pct"], "65");

    let (status, br_updated) = put_json(
        &app,
        "/api/settings/binary-risk",
        json!({ "post_miss_cash_haircut_pct": "60", "max_binary_loss_pct": "2.5" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(br_updated["post_miss_cash_haircut_pct"], "60");

    let (status, cat_risk) =
        get_json(&app, &format!("/api/assets/{}/catalyst-risk", vktx.id())).await;
    assert_eq!(status, StatusCode::OK);
    assert!(cat_risk["implied_valuation"]["base_implied_pos_pct"].is_string());
    assert_eq!(cat_risk["catalyst_payoffs"].as_array().unwrap().len(), 1);

    let (status, matrix) = get_json(&app, "/api/research/matrix").await;
    assert_eq!(status, StatusCode::OK);
    let vktx_row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["ticker"] == "VKTX")
        .expect("VKTX row");
    assert_eq!(vktx_row["targets"], json!(["GLP1R"]));
    assert_eq!(vktx_row["lead_modality"], "bispecific");
    assert_eq!(vktx_row["operational_distress_level"], "high");

    let (status, exp) = get_json(
        &app,
        &format!("/api/portfolios/{}/moa-exposure", portfolio.id()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(exp["by_target"][0]["key"], "GLP1R");
    assert_eq!(exp["effective_independent_bets"], "1.00");

    let (status, shock) = post_json(
        &app,
        &format!("/api/portfolios/{}/moa-stress-test", portfolio.id()),
        json!({ "kind": "target_failure", "key": "GLP1R" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shock["affected_holdings"].as_array().unwrap().len(), 1);

    let rival_cat = mk_cat(
        rival.id(),
        Some(prog_rival.id),
        None,
        "Rival Ph2 readout",
        20,
    );
    state
        .lock_store()
        .unwrap()
        .create_catalyst(&rival_cat)
        .unwrap();
    let (status, rival_shock) = post_json(
        &app,
        &format!("/api/portfolios/{}/moa-stress-test", portfolio.id()),
        json!({ "kind": "rival_readout_miss", "key": rival_cat.id.to_string() }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        rival_shock["affected_holdings"].as_array().unwrap().len(),
        1
    );
    assert!(
        rival_shock["shock_label"]
            .as_str()
            .unwrap()
            .contains("GLP1R")
    );

    let (status, trade_check) = post_json(
        &app,
        &format!("/api/portfolios/{}/trade-moa-check", portfolio.id()),
        json!({ "symbol": "GPCR", "notional_usd": "20000" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(trade_check["has_warning"], true);
    assert_eq!(trade_check["overlapping_targets"], json!(["GLP1R"]));

    let (status, forensics) = get_json(&app, &format!("/api/assets/{}/forensics", vktx.id())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(forensics["distress_level"], "high");
    assert_eq!(forensics["clusters"][0]["kind"], "governance_trial_drift");

    let (status, locked) = post_json(
        &app,
        &format!("/api/catalysts/{}/rubric", cat.id),
        json!({
            "max_hr": "0.75",
            "max_p_value": "0.05",
            "require_itt": true,
            "action_on_hit": "Hold",
            "action_on_kill": "Exit"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(locked["evaluation"]["verdict"], "pending");

    let (status, softened) = patch_json(
        &app,
        &format!("/api/catalysts/{}/rubric", cat.id),
        json!({ "max_hr": "0.80" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(softened["revisions"].as_array().unwrap().len(), 1);
    assert_eq!(softened["evaluation"]["goalpost_drift_detected"], true);

    let arm = |name: &str, is_control| ReadoutArmResult {
        arm_name: name.into(),
        is_control,
        enrolled_n: Some(100),
        analyzed_n: Some(100),
        ..Default::default()
    };
    state
        .lock_store()
        .unwrap()
        .create_trial_readout(&TrialReadout {
            id: TrialReadoutId::new(),
            trial_id: trial.id,
            asset_id: vktx.id(),
            program_id: Some(prog_vktx.id),
            title: "Topline".into(),
            readout_date: Some(today),
            source: ReadoutSource::PressRelease,
            source_url: None,
            is_interim: false,
            primary_endpoint_name: "OS".into(),
            endpoint_type: ReadoutEndpointType::TimeToEvent,
            analysis_population: ReadoutAnalysisPopulation::Itt,
            effect_size_label: "HR 0.88".into(),
            hazard_ratio: Some(dec!(0.88)),
            ci_lower: Some(dec!(0.74)),
            ci_upper: Some(dec!(1.04)),
            p_value: Some(dec!(0.09)),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(false),
            arms: vec![arm("VK2735", false), arm("Placebo", true)],
            raw_notes: String::new(),
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    let (status, evaluated) = get_json(&app, &format!("/api/catalysts/{}/rubric", cat.id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(evaluated["evaluation"]["verdict"], "kill_switch_tripped");
}
