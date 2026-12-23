use super::{AppState, router, send_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::{MockProvider, QuoteSummary};
use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::{Decimal, dec};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn phase_8a_endpoints_catalyst_risk_moa_exposure_forensics_rubric_and_blindspots() {
    use crate::app::server::ResearchServices;
    use crate::domain::clinical_evidence::{
        ReadoutAnalysisPopulation, ReadoutArmResult, ReadoutEndpointType, ReadoutSource,
        TrialReadout,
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
    use crate::ids::{
        BiologicalTargetId, CatalystId, ClinicalTrialId, DrugProgramId, TrialReadoutId,
        TrialRevisionId,
    };
    use crate::market_data::AssetFundamentals;
    use crate::research_data::{ClinicalTrialsProvider, MockResearchProvider};

    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let now = Utc::now();
    let today = now.date_naive();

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

    // Hold VKTX in portfolio
    let tx = Transaction::new(
        portfolio.id(),
        vktx.id(),
        today - chrono::Duration::days(30),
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

    // Cash = $300M, burn = $15M/qtr ($5M/mo -> 60m runway)
    let mut fin = BiotechFinancials::empty(vktx.id(), "USD");
    fin.cash_and_equivalents = Some(dec!(300_000_000));
    fin.total_debt = Some(Decimal::ZERO);
    fin.quarterly_operating_burn = Some(dec!(15_000_000));
    fin.period_end_date = Some(today);
    store.upsert_biotech_financials(&fin).unwrap();

    // Create target GLP1R with multi-indication profile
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
                TargetDiseaseAssociation {
                    disease_id: "EFO_1".into(),
                    disease_name: "obesity".into(),
                    overall_score: dec!(0.85),
                    genetic_association: Some(dec!(0.78)),
                    somatic_mutation: None,
                    known_drug: Some(dec!(1.0)),
                    animal_model: None,
                    literature: None,
                    affected_pathway: None,
                },
                TargetDiseaseAssociation {
                    disease_id: "EFO_2".into(),
                    disease_name: "acne".into(),
                    overall_score: dec!(0.10),
                    genetic_association: Some(dec!(0.05)),
                    somatic_mutation: None,
                    known_drug: None,
                    animal_model: None,
                    literature: None,
                    affected_pathway: None,
                },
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

    // Create programs using new DrugModality::Bispecific & link to GLP1R
    let prog_vktx = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vktx.id(),
        name: "VK2735".into(),
        modality: DrugModality::Bispecific,
        mechanism_of_action: "Dual agonist".into(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(1_000_000_000)),
        probability_of_success: Some(dec!(45)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(4)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    let prog_rival = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: rival.id(),
        name: "GSBR-1290".into(),
        modality: DrugModality::SmallMolecule,
        mechanism_of_action: "Oral agonist".into(),
        indication: "Acne".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(800_000_000)),
        probability_of_success: Some(dec!(30)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(4)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog_vktx).unwrap();
    store.create_drug_program(&prog_rival).unwrap();
    store
        .upsert_program_target_link(&ProgramTargetLink {
            program_id: prog_vktx.id,
            target_id: target.id,
            action_type: TargetActionType::Agonist,
            notes: String::new(),
            created_at: now,
        })
        .unwrap();
    store
        .upsert_program_target_link(&ProgramTargetLink {
            program_id: prog_rival.id,
            target_id: target.id,
            action_type: TargetActionType::Agonist,
            notes: String::new(),
            created_at: now,
        })
        .unwrap();

    // Add trial, revision, 8-K Item 5.02, and upcoming catalyst (15d out)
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
        primary_completion_date: Some(today + chrono::Duration::days(15)),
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
            filing_date: today - chrono::Duration::days(5),
            report_date: None,
            primary_document: Some("f8k.htm".into()),
            description: Some("Officer departure".into()),
            sec_url: "https://www.sec.gov/f8k".into(),
            source: "sec_edgar".into(),
            items: vec!["5.02".into()],
        }])
        .unwrap();

    let cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog_vktx.id),
        trial_id: Some(trial.id),
        title: "Ph2b Obesity Readout".into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Exact,
        target_date: today + chrono::Duration::days(15),
        date_label: (today + chrono::Duration::days(15)).to_string(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_catalyst(&cat).unwrap();

    let mock_research =
        Arc::new(MockResearchProvider::new().with_trial_search("glp1r", Vec::new()));
    let state = AppState::new(store, MockProvider::new(), Duration::minutes(15))
        .with_research_services(ResearchServices {
            clinical_trials: Arc::clone(&mock_research) as Arc<dyn ClinicalTrialsProvider>,
            ..ResearchServices::default()
        });
    let app = router(state.clone());

    // 1. Multi-indication target detail picks Obesity (0.78) even if Acne program exists
    let (status, target_detail) = send_json(
        &app,
        Method::GET,
        &format!("/api/targets/{}", target.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        target_detail["biology_summary"]["matched_disease"],
        "obesity"
    );

    // 2. Landscape query uses linked HGNC symbol `GLP1R` instead of free-text MoA
    let (status, landscape) = send_json(
        &app,
        Method::GET,
        &format!("/api/programs/{}/landscape", prog_vktx.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(landscape["query"]["terms"], "GLP1R");

    // 3. Binary risk settings GET/PUT + catalyst-risk + BiotechMatrix Phase 8A columns
    let (status, br_default) =
        send_json(&app, Method::GET, "/api/settings/binary-risk", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(br_default["post_miss_cash_haircut_pct"], "65");

    let (status, br_updated) = send_json(
        &app,
        Method::PUT,
        "/api/settings/binary-risk",
        Some(json!({ "post_miss_cash_haircut_pct": "60", "max_binary_loss_pct": "2.5" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(br_updated["post_miss_cash_haircut_pct"], "60");

    let (status, cat_risk) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{}/catalyst-risk", vktx.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cat_risk["implied_valuation"]["base_implied_pos_pct"].is_string());
    assert_eq!(cat_risk["catalyst_payoffs"].as_array().unwrap().len(), 1);

    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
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

    // 4. Portfolio MoA exposure, shock stress test, and pre-trade overlap check
    let (status, exp) = send_json(
        &app,
        Method::GET,
        &format!("/api/portfolios/{}/moa-exposure", portfolio.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(exp["by_target"][0]["key"], "GLP1R");
    assert_eq!(exp["effective_independent_bets"], "1.00");

    let (status, shock) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{}/moa-stress-test", portfolio.id()),
        Some(json!({ "kind": "target_failure", "key": "GLP1R" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shock["affected_holdings"].as_array().unwrap().len(), 1);

    // Rival readout miss accepts a rival catalyst UUID and resolves its linked HGNC target
    let rival_cat = Catalyst {
        id: CatalystId::new(),
        asset_id: rival.id(),
        program_id: Some(prog_rival.id),
        trial_id: None,
        title: "Rival Ph2 readout".into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Exact,
        target_date: today + chrono::Duration::days(20),
        date_label: (today + chrono::Duration::days(20)).to_string(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    state
        .lock_store()
        .unwrap()
        .create_catalyst(&rival_cat)
        .unwrap();
    let (status, rival_shock) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{}/moa-stress-test", portfolio.id()),
        Some(json!({ "kind": "rival_readout_miss", "key": rival_cat.id.to_string() })),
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

    let (status, trade_check) = send_json(
        &app,
        Method::POST,
        &format!("/api/portfolios/{}/trade-moa-check", portfolio.id()),
        Some(json!({ "symbol": "GPCR", "notional_usd": "20000" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(trade_check["has_warning"], true);
    assert_eq!(trade_check["overlapping_targets"], json!(["GLP1R"]));

    // 5. Operational forensics endpoint
    let (status, forensics) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{}/forensics", vktx.id()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(forensics["distress_level"], "high");
    assert_eq!(forensics["clusters"][0]["kind"], "governance_trial_drift");

    // 6. Kill-switch rubric lock, late softening -> goalpost drift, and readout breach -> KillSwitchTripped
    let (status, locked) = send_json(
        &app,
        Method::POST,
        &format!("/api/catalysts/{}/rubric", cat.id),
        Some(json!({
            "max_hr": "0.75",
            "max_p_value": "0.05",
            "require_itt": true,
            "action_on_hit": "Hold",
            "action_on_kill": "Exit"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(locked["evaluation"]["verdict"], "pending");

    let (status, softened) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/catalysts/{}/rubric", cat.id),
        Some(json!({ "max_hr": "0.80" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(softened["revisions"].as_array().unwrap().len(), 1);
    assert_eq!(softened["evaluation"]["goalpost_drift_detected"], true);

    // Add readout that breaches max_hr (0.88 > 0.80)
    {
        let guard = state.lock_store().unwrap();
        guard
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
                arms: vec![
                    ReadoutArmResult {
                        arm_name: "VK2735".into(),
                        is_control: false,
                        enrolled_n: Some(100),
                        analyzed_n: Some(100),
                        ..Default::default()
                    },
                    ReadoutArmResult {
                        arm_name: "Placebo".into(),
                        is_control: true,
                        enrolled_n: Some(100),
                        analyzed_n: Some(100),
                        ..Default::default()
                    },
                ],
                raw_notes: String::new(),
                created_at: now,
                updated_at: now,
            })
            .unwrap();
    }
    let (status, evaluated) = send_json(
        &app,
        Method::GET,
        &format!("/api/catalysts/{}/rubric", cat.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(evaluated["evaluation"]["verdict"], "kill_switch_tripped");
}
