use super::{Cli, run_cli_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::market_data::MockProvider;
use chrono::Utc;
use clap::Parser;
use rust_decimal::dec;

#[tokio::test]
async fn phase_8a_cli_risk_moa_exposure_and_forensics_commands_json() {
    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    let risk = run_cli_json(&store, &["tome", "research", "risk", "VKTX", "--json"]).await;
    assert_eq!(risk["asset_id"], vktx.id().to_string());
    assert!(risk["implied_valuation"].is_object());
    assert!(risk["catalyst_payoffs"].is_array());
    assert!(risk["mispricing_signals"].is_array());

    let moa = run_cli_json(&store, &["tome", "research", "moa-exposure", "--json"]).await;
    assert!(moa["portfolio_id"].is_string());
    assert!(moa["effective_independent_bets"].is_string());
    assert!(moa["by_target"].is_array());
    assert!(moa["overlap_pairs"].is_array());

    let forensics =
        run_cli_json(&store, &["tome", "research", "forensics", "VKTX", "--json"]).await;
    assert_eq!(forensics["asset_id"], vktx.id().to_string());
    assert!(forensics["clusters"].is_array());
    assert!(forensics["recent_material_8k_items"].is_array());
}

#[tokio::test]
async fn phase_8b_cli_targets_radar_cross_exam_and_safety_commands_json() {
    use crate::domain::research::{ClinicalTrial, TrialProtocolDetails};
    use crate::domain::target_biology::BiologicalTarget;
    use crate::ids::{BiologicalTargetId, ClinicalTrialId};

    let store = Store::open_in_memory().unwrap();
    let now = Utc::now();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    store
        .create_biological_target(&BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "GLP1R".into(),
            name: "GLP-1 Receptor".into(),
            ensembl_id: None,
            uniprot_id: None,
            biotype: None,
            pathway: Some("Incretin".into()),
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    for (nct, phase, n) in [
        ("NCT08000001", "Phase 2", 45),
        ("NCT08000002", "Phase 3", 300),
    ] {
        store
            .create_clinical_trial(&ClinicalTrial {
                id: ClinicalTrialId::new(),
                asset_id: vktx.id(),
                program_id: None,
                nct_id: nct.into(),
                brief_title: format!("Study {nct}"),
                phase: phase.into(),
                overall_status: "RECRUITING".into(),
                conditions: vec!["Obesity".into()],
                interventions: vec!["VK-2735".into()],
                enrollment: Some(n),
                primary_completion_date: None,
                primary_completion_precision: None,
                completion_date: None,
                prev_status: None,
                prev_primary_completion_date: None,
                protocol: Some(TrialProtocolDetails::default()),
                endpoint_hardness_override: None,
                source: "manual".into(),
                external_id: None,
                last_synced_at: None,
                notes: String::new(),
                created_at: now,
                updated_at: now,
            })
            .unwrap();
    }

    let radar = run_cli_json(&store, &["tome", "research", "targets-radar", "--json"]).await;
    let points = radar["points"].as_array().expect("points array");
    assert!(
        points.iter().any(|p| p["hgnc_symbol"] == "GLP1R"),
        "expected seeded GLP1R target in radar points: {radar}"
    );

    let cross = run_cli_json(
        &store,
        &[
            "tome",
            "research",
            "cross-exam",
            "NCT08000001",
            "NCT08000002",
            "--json",
        ],
    )
    .await;
    assert_eq!(cross["early"]["nct_id"], "NCT08000001");
    assert_eq!(cross["pivotal"]["nct_id"], "NCT08000002");
    assert!(cross["risk_tier"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(cross["predicate_diffs"].is_array());

    let safety = run_cli_json(
        &store,
        &["tome", "research", "safety", "NCT08000001", "--json"],
    )
    .await;
    assert_eq!(safety["nct_id"], "NCT08000001");
    assert!(
        safety["overall_risk_tier"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(safety["arms"].is_array());
}

#[tokio::test]
async fn research_filings_list_read_search_signals_and_json() {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::research::{FilingCategory, SecFiling, SecFilingDocument};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    let now = Utc::now();
    let acc = "0001564590-26-007777";
    store
        .upsert_sec_filings_batch(&[SecFiling {
            asset_id: vktx.id(),
            accession_number: acc.into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: now.date_naive(),
            report_date: None,
            primary_document: Some("vktx-8k.htm".into()),
            description: Some("Item 7.01 FD Disclosure".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026007777/vktx-8k.htm"
                    .into(),
            source: "sec_edgar".into(),
            items: vec!["7.01".into(), "8.01".into()],
        }])
        .unwrap();

    store
        .upsert_sec_filing_documents_batch(&[SecFilingDocument {
            asset_id: vktx.id(),
            accession_number: acc.into(),
            doc_role: "ex99_1".into(),
            doc_type: "EX-99.1".into(),
            filename: "ex99-1.htm".into(),
            description: Some("Press Release".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000156459026007777/ex99-1.htm".into(),
            plain_text: "VKTX Phase 2b NCT06068946 met its primary endpoint (p < 0.0001).\nPDUFA target action date set for December 15, 2027.".into(),
            char_count: 118,
            excerpt: "VKTX Phase 2b NCT06068946 met its primary endpoint".into(),
            fetched_at: now,
        }])
        .unwrap();

    // 1. Default compact list
    let mut list_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "filings", "VKTX"]).unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut list_buf,
    )
    .await
    .unwrap();
    let list_out = String::from_utf8(list_buf).unwrap();
    assert!(list_out.contains("EX-99.1"));
    assert!(list_out.contains("NCT06068946"));

    // 2. --latest --signals
    let mut read_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from([
            "tome",
            "research",
            "filings",
            "VKTX",
            "--latest",
            "--signals",
        ])
        .unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut read_buf,
    )
    .await
    .unwrap();
    let read_out = String::from_utf8(read_buf).unwrap();
    assert!(read_out.contains("Signals — NCT IDs   : NCT06068946"));
    assert!(read_out.contains("PDUFA target action date"));

    // 3. --search --json
    let mut search_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from([
            "tome", "research", "filings", "VKTX", "--search", "PDUFA", "--json",
        ])
        .unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut search_buf,
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&search_buf).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    assert_eq!(parsed[0]["signals"]["nct_ids"][0], "NCT06068946");
}

#[tokio::test]
async fn research_scorecard_cli_prints_table_and_json() {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::research::{DrugModality, DrugProgram, ProgramStage};
    use crate::ids::DrugProgramId;

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let now = Utc::now();
    store
        .create_drug_program(&DrugProgram {
            id: DrugProgramId::new(),
            asset_id: vktx.id(),
            name: "VK2735".into(),
            modality: DrugModality::Peptide,
            mechanism_of_action: "GLP-1/GIP".into(),
            indication: "Obesity".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: Some(dec!(2_000_000_000)),
            probability_of_success: Some(dec!(45)),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: None,
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    let mut text_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "scorecard", "VKTX"]).unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut text_buf,
    )
    .await
    .unwrap();
    let text_out = String::from_utf8(text_buf).unwrap();
    assert!(text_out.contains("7-Rule Biotech Scorecard — VKTX"));
    assert!(text_out.contains("TAM > $1B & IRA Pricing Window"));

    let mut json_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "scorecard", "VKTX", "--json"]).unwrap(),
        &store,
        &MockProvider::new(),
        &ResearchServices::default(),
        &mut json_buf,
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&json_buf).unwrap();
    assert_eq!(parsed["rules"].as_array().unwrap().len(), 7);
}

#[tokio::test]
async fn research_discover_lists_and_syncs_candidates() {
    use crate::app::cli::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::discovery::{Discovery13dgFiling, DiscoveryPdufaEvent};
    use crate::domain::funds::{FundCategory, TrackedFund};
    use crate::domain::research::ClinicalTrialSearchHit;
    use crate::ids::TrackedFundId;
    use crate::research_data::MockResearchProvider;

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeCliTest dev@example.com")
        .unwrap();
    let now = Utc::now();
    let today = now.date_naive();

    let fund = match store.get_tracked_fund_by_cik("0001346824").unwrap() {
        Some(existing) => existing,
        None => {
            let f = TrackedFund {
                id: TrackedFundId::new(),
                cik: "0001346824".into(),
                name: "RA Capital Management LP".into(),
                short_name: "RA Capital".into(),
                category: FundCategory::BiotechSpecialist,
                enabled: true,
                created_at: now,
            };
            store.create_tracked_fund(&f).unwrap();
            f
        }
    };

    let mock = std::sync::Arc::new(
        MockResearchProvider::new()
            .with_company_directory(vec![
                (
                    "GPCR".into(),
                    "0001888888".into(),
                    "Structure Therapeutics Inc.".into(),
                ),
                (
                    "VERA".into(),
                    "0001831828".into(),
                    "Vera Therapeutics, Inc.".into(),
                ),
                (
                    "AGIO".into(),
                    "0001439222".into(),
                    "Agios Pharmaceuticals, Inc.".into(),
                ),
            ])
            .with_beneficial_ownership_filings(
                "0001346824",
                vec![Discovery13dgFiling {
                    accession_number: "0001346824-26-000888".into(),
                    fund_id: fund.id,
                    fund_short_name: fund.short_name.clone(),
                    form_type: "SC 13G".into(),
                    filing_date: today - chrono::Duration::days(3),
                    subject_company: "Structure Therapeutics Inc.".into(),
                    subject_cik: Some("0001888888".into()),
                    cusip: Some("86366E106".into()),
                    ticker: None,
                    ownership_pct: Some(dec!(7.2)),
                    is_activist: false,
                    sec_url: "https://www.sec.gov/13g/gpcr".into(),
                    fetched_at: now,
                }],
            )
            .with_inflection_hits(vec![
                ClinicalTrialSearchHit {
                    nct_id: "NCT07100001".into(),
                    brief_title: "ORIGIN-3 Imminent Readout".into(),
                    sponsor: "Vera Therapeutics, Inc.".into(),
                    phase: "PHASE3".into(),
                    overall_status: "ACTIVE_NOT_RECRUITING".into(),
                    conditions: vec!["IgA Nephropathy".into()],
                    interventions: vec!["Atacicept".into()],
                    enrollment: Some(380),
                    primary_completion_date: Some(today + chrono::Duration::days(45)),
                    primary_completion_precision: Some(
                        crate::domain::research::DatePrecision::Exact,
                    ),
                    completion_date: None,
                    protocol: None,
                },
                ClinicalTrialSearchHit {
                    nct_id: "NCT07100002".into(),
                    brief_title: "Private Biotech Phase 3".into(),
                    sponsor: "Unlisted Stealth Biotech".into(),
                    phase: "PHASE3".into(),
                    overall_status: "ACTIVE_NOT_RECRUITING".into(),
                    conditions: vec!["Oncology".into()],
                    interventions: vec!["Drug X".into()],
                    enrollment: Some(200),
                    primary_completion_date: Some(today + chrono::Duration::days(50)),
                    primary_completion_precision: Some(
                        crate::domain::research::DatePrecision::Exact,
                    ),
                    completion_date: None,
                    protocol: None,
                },
            ])
            .with_pdufa_events(vec![DiscoveryPdufaEvent {
                event_key: "pdufa:agios:imminent".into(),
                company_name: "Agios Pharmaceuticals".into(),
                ticker: None,
                drug_name: Some("Mitapivat".into()),
                application_type: Some("sNDA".into()),
                pdufa_date: today + chrono::Duration::days(35),
                headline: "Agios Announces PDUFA Goal Date".into(),
                source: "GlobeNewswire".into(),
                source_url: None,
                published_at: now,
                fetched_at: now,
            }]),
    );
    let services = ResearchServices {
        filings: mock.clone(),
        institutional_holdings: mock.clone(),
        clinical_trials: mock.clone(),
        press_releases: mock,
        ..ResearchServices::default()
    };

    let mut text_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "discover", "--sync"]).unwrap(),
        &store,
        &MockProvider::new(),
        &services,
        &mut text_buf,
    )
    .await
    .unwrap();
    let text_out = String::from_utf8(text_buf).unwrap();
    assert!(text_out.contains("Opportunity Discovery Radar"));
    assert!(text_out.contains("GPCR"));
    assert!(text_out.contains("VERA"));
    assert!(text_out.contains("AGIO"));

    // Filtered trials feed with --window 90d --public-only and standardized --summary --json fields
    let mut trial_json_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from([
            "tome",
            "research",
            "discover",
            "--feed",
            "trials",
            "--window",
            "90d",
            "--public-only",
            "--summary",
            "--json",
        ])
        .unwrap(),
        &store,
        &MockProvider::new(),
        &services,
        &mut trial_json_buf,
    )
    .await
    .unwrap();
    let trial_parsed: serde_json::Value = serde_json::from_slice(&trial_json_buf).unwrap();
    let cands = trial_parsed["candidates"].as_array().unwrap();
    assert_eq!(cands.len(), 1);
    assert_eq!(cands[0]["ticker"], "VERA");
    assert!(cands[0]["name"].is_string());
    assert!(cands[0]["score"].is_i64());
    assert!(cands[0]["pcd"].is_string());
    assert!(cands[0]["feeds"].is_array());
    assert!(cands[0]["summary"].is_string());

    // Full --json also includes standardized ticker/name/score/pcd/feeds/summary fields
    let mut json_buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(["tome", "research", "discover", "--json"]).unwrap(),
        &store,
        &MockProvider::new(),
        &services,
        &mut json_buf,
    )
    .await
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&json_buf).unwrap();
    assert_eq!(parsed["candidates"].as_array().unwrap().len(), 4);
    assert!(parsed["candidates"][0].get("score").is_some());
    assert!(parsed["candidates"][0].get("pcd").is_some());
    assert!(parsed["candidates"][0].get("summary").is_some());
}
