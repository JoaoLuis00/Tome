//! Deterministic sample dataset seeder for `tome demo`.
//!
//! Populates an isolated [`Store`] with the multi-currency portfolio, biotech
//! pipeline, clinical trial readout, 5-pillar translational matrix, pinned
//! openFDA SoC label, and upcoming catalysts featured in `docs/assets/tome-demo.gif`.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use chrono::{Datelike, Duration, NaiveDate, Utc};
use rust_decimal::dec;

use crate::app::storage::Store;
use crate::app::synthetic_market_data::SyntheticMarketDataProvider;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::clinical_evidence::{
    FdaDrugLabel, ReadoutAnalysisPopulation, ReadoutArmResult, ReadoutEndpointType, ReadoutSource,
    TherapeuticArea, TranslationalAssessment, TrialReadout,
};
use crate::domain::research::{
    AssetThesis, BiotechFinancials, Catalyst, CatalystImpact, CatalystOutcome, CatalystType,
    ClinicalTrial, Conviction, DatePrecision, DrugModality, DrugProgram, EndpointHardness,
    ProgramStage, ThesisStance, TrialArmGroup, TrialOutcome, TrialProtocolDetails,
};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::errors::Error;
use crate::ids::{
    CatalystId, ClinicalTrialId, DrugProgramId, FdaLabelId, PortfolioId, TrialReadoutId,
};
use crate::market_data::MarketDataProvider;

/// Result of opening and optionally seeding a demo [`Store`].
pub struct DemoStoreInit {
    pub store: Store,
    /// `Some` when the store was freshly seeded; `None` when resuming a non-empty persisted DB.
    pub seeded: Option<DemoSummary>,
}

fn lexically_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn normalize_db_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    let normalized = lexically_normalize(&abs);

    // Canonicalize the nearest existing ancestor so symlinked parent dirs match
    // even when the target database file does not exist yet.
    let mut existing = normalized.as_path();
    let mut suffix = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return normalized;
        };
        suffix.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            return normalized;
        };
        existing = parent;
    }
    let Ok(mut base) = std::fs::canonicalize(existing) else {
        return normalized;
    };
    for part in suffix.into_iter().rev() {
        base.push(part);
    }
    base
}

/// Returns `true` if `candidate` appears to refer to the same database file as `default_db`.
pub fn targets_default_db(candidate: &Path, default_db: &Path) -> bool {
    if candidate == default_db {
        return true;
    }
    normalize_db_path(candidate) == normalize_db_path(default_db)
}

fn remove_sqlite_sidecars(path: &Path) -> std::io::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut os = OsString::from(path.as_os_str());
        os.push(suffix);
        match std::fs::remove_file(Path::new(&os)) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// Opens either an in-memory [`Store`] (when `persist` is `None`) or a file-backed
/// SQLite [`Store`] at `persist`, seeding it with the demo dataset if empty or if
/// `reset` is `true`.
pub fn open_demo_store(persist: Option<&Path>, reset: bool) -> Result<DemoStoreInit, Error> {
    match persist {
        None => {
            let store = Store::open_in_memory()?;
            let summary = seed_demo_store(&store)?;
            Ok(DemoStoreInit {
                store,
                seeded: Some(summary),
            })
        }
        Some(path) => {
            if path.as_os_str().is_empty() {
                return Err(crate::app::storage::StorageError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "demo --persist path cannot be empty",
                ))
                .into());
            }
            if path.is_dir() {
                return Err(crate::app::storage::StorageError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "demo --persist path '{}' is a directory; pass a SQLite file path instead",
                        path.display()
                    ),
                ))
                .into());
            }
            if reset {
                remove_sqlite_sidecars(path).map_err(crate::app::storage::StorageError::Io)?;
            }
            let store = Store::open(path)?;
            let seeded = if store.list_assets()?.is_empty() {
                Some(seed_demo_store(&store)?)
            } else {
                None
            };
            Ok(DemoStoreInit { store, seeded })
        }
    }
}

/// Summary of seeded entities returned by [`seed_demo_store`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemoSummary {
    pub portfolio_id: PortfolioId,
    pub assets: usize,
    pub transactions: usize,
    pub programs: usize,
    pub trials: usize,
    pub readouts: usize,
    pub catalysts: usize,
}

fn quarter_label(date: NaiveDate) -> String {
    let q = (date.month() - 1) / 3 + 1;
    format!("Q{q} {}", date.year())
}

/// Seeds a fresh [`Store`] with Tome's interactive demo dataset.
///
/// Dates are computed relative to `Utc::now()` so the 1Y equity curve, recent
/// clinical readout, and upcoming catalyst calendar remain fresh whenever the
/// demo is launched. Transaction prices are calibrated to
/// [`crate::app::synthetic_market_data::SyntheticMarketDataProvider`].
pub fn seed_demo_store(store: &Store) -> Result<DemoSummary, Error> {
    let now = Utc::now();
    let today = now.date_naive();

    let portfolio = store.get_or_create_default_portfolio()?;
    let watchlist = store.get_or_create_default_watchlist()?;

    // 1. Assets + Watchlist
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let vrtx = Asset::new(
        Ticker::new("VRTX"),
        "Vertex Pharmaceuticals Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let argx = Asset::new(
        Ticker::new("ARGX"),
        "argenx SE",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let vwce = Asset::new(
        Ticker::new("VWCE.DE"),
        "Vanguard FTSE All-World UCITS ETF",
        "XETRA",
        Currency::Eur,
        AssetType::Etf,
    );

    let assets = [&vktx, &vrtx, &argx, &vwce];
    for asset in assets {
        store.upsert_asset(asset)?;
        store.add_watchlist_member(watchlist.id, asset.id())?;
    }

    // 2. Multi-currency portfolio transactions matched to synthetic spot levels
    let txs = [
        Transaction::new(
            portfolio.id(),
            vwce.id(),
            today - Duration::days(325),
            TransactionType::buy_with_fee(dec!(140), dec!(62.50), dec!(2.50))?,
            Some("Core global equity ETF anchor".into()),
        )?
        .with_fx_rate(dec!(1.08))?,
        Transaction::new(
            portfolio.id(),
            vrtx.id(),
            today - Duration::days(290),
            TransactionType::buy_with_fee(dec!(190), dec!(55.40), dec!(1.00))?,
            Some("Profitable CF + non-opioid pain core position".into()),
        )?,
        Transaction::new(
            portfolio.id(),
            vktx.id(),
            today - Duration::days(260),
            TransactionType::buy_with_fee(dec!(55), dec!(162.00), dec!(1.00))?,
            Some("Initial obesity GLP-1/GIP thesis entry".into()),
        )?,
        Transaction::new(
            portfolio.id(),
            argx.id(),
            today - Duration::days(205),
            TransactionType::buy_with_fee(dec!(55), dec!(176.00), dec!(1.00))?,
            Some("FcRn autoimmune franchise build".into()),
        )?,
        Transaction::new(
            portfolio.id(),
            vktx.id(),
            today - Duration::days(145),
            TransactionType::buy_with_fee(dec!(25), dec!(178.50), dec!(1.00))?,
            Some("Add on Phase 2 VENTURE execution".into()),
        )?,
    ];
    for tx in &txs {
        store.upsert_transaction(tx)?;
    }

    // 3. Biotech Cash Runway overrides
    let mut vktx_fin = BiotechFinancials::empty(vktx.id(), "USD");
    vktx_fin.override_cash = Some(dec!(890_000_000));
    vktx_fin.override_debt = Some(dec!(0));
    vktx_fin.override_quarterly_burn = Some(dec!(46_000_000));
    vktx_fin.stated_runway_note =
        Some("Cash funds Phase 3 VANQUISH obesity studies into 2029.".into());
    vktx_fin.override_updated_at = Some(now);
    store.upsert_biotech_financials(&vktx_fin)?;

    let mut vrtx_fin = BiotechFinancials::empty(vrtx.id(), "USD");
    vrtx_fin.override_cash = Some(dec!(11_200_000_000));
    vrtx_fin.override_debt = Some(dec!(0));
    vrtx_fin.override_quarterly_burn = Some(dec!(0));
    vrtx_fin.stated_runway_note =
        Some("Profitable CF franchise funding pain & kidney pipeline.".into());
    vrtx_fin.override_updated_at = Some(now);
    store.upsert_biotech_financials(&vrtx_fin)?;

    let mut argx_fin = BiotechFinancials::empty(argx.id(), "USD");
    argx_fin.override_cash = Some(dec!(3_400_000_000));
    argx_fin.override_debt = Some(dec!(0));
    argx_fin.override_quarterly_burn = Some(dec!(95_000_000));
    argx_fin.stated_runway_note =
        Some("Vyvgart commercial ramp approaching cash-flow breakeven.".into());
    argx_fin.override_updated_at = Some(now);
    store.upsert_biotech_financials(&argx_fin)?;

    // 4. Living Theses (fair values calibrated to SyntheticMarketDataProvider spot levels)
    store.upsert_thesis(&AssetThesis {
        asset_id: vktx.id(),
        stance: ThesisStance::Bullish,
        conviction: Conviction::High,
        fair_value: Some(dec!(265.00)),
        body_md: "### Core Thesis\nBest-in-class oral & subcutaneous **GLP-1/GIP dual agonist** (`VK-2735`) with clean tolerability and unencumbered global rights.".into(),
        updated_at: now,
    })?;
    store.upsert_thesis(&AssetThesis {
        asset_id: vrtx.id(),
        stance: ThesisStance::Bullish,
        conviction: Conviction::High,
        fair_value: Some(dec!(82.00)),
        body_md: "Durable CF cash engine + non-opioid NaV1.8 franchise optionality.".into(),
        updated_at: now,
    })?;
    store.upsert_thesis(&AssetThesis {
        asset_id: argx.id(),
        stance: ThesisStance::Bullish,
        conviction: Conviction::Medium,
        fair_value: Some(dec!(260.00)),
        body_md: "FcRn pipeline-in-a-product expanding across autoimmune indications.".into(),
        updated_at: now,
    })?;

    // 5. Drug Programs
    let vk2735 = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vktx.id(),
        name: "VK-2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: "Dual GLP-1 / GIP Receptor Agonist".into(),
        indication: "Obesity / Cardiometabolic".into(),
        therapeutic_area: Some(TherapeuticArea::Cardiometabolic),
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(4_500_000_000)),
        probability_of_success: Some(dec!(42)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.5)),
        source: "manual".into(),
        external_id: None,
        notes: "Oral + weekly SC formulations advancing into Phase 3 VANQUISH.".into(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    let vk2809 = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vktx.id(),
        name: "VK-2809".into(),
        modality: DrugModality::SmallMolecule,
        mechanism_of_action: "Selective THR-beta Agonist".into(),
        indication: "MASH / NASH Fibrosis".into(),
        therapeutic_area: Some(TherapeuticArea::Cardiometabolic),
        stage: ProgramStage::Phase2,
        is_lead: false,
        partner_name: None,
        peak_sales_usd: Some(dec!(1_800_000_000)),
        probability_of_success: Some(dec!(35)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.0)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 1,
        created_at: now,
        updated_at: now,
    };
    let vx548 = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vrtx.id(),
        name: "Suzetrigine (VX-548)".into(),
        modality: DrugModality::SmallMolecule,
        mechanism_of_action: "Selective NaV1.8 Inhibitor".into(),
        indication: "Neuropathic & Acute Pain".into(),
        therapeutic_area: Some(TherapeuticArea::NeurologyCns),
        stage: ProgramStage::Phase3,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(3_200_000_000)),
        probability_of_success: Some(dec!(68)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.5)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    let vyvgart = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: argx.id(),
        name: "Vyvgart (Efgartigimod)".into(),
        modality: DrugModality::Antibody,
        mechanism_of_action: "FcRn Antagonist".into(),
        indication: "Myasthenia Gravis / CIDP".into(),
        therapeutic_area: Some(TherapeuticArea::Immunology),
        stage: ProgramStage::Approved,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(4_200_000_000)),
        probability_of_success: Some(dec!(100)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.5)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    let programs = [&vk2735, &vk2809, &vx548, &vyvgart];
    for p in programs {
        store.create_drug_program(p)?;
    }

    // 6. Clinical Trial on VK-2735
    let venture_trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: vktx.id(),
        program_id: Some(vk2735.id),
        nct_id: "NCT06068946".into(),
        brief_title:
            "VENTURE: Phase 2 Randomized, Double-Blind, Placebo-Controlled Study of VK-2735 in Obesity"
                .into(),
        phase: "PHASE2".into(),
        overall_status: "COMPLETED".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK-2735".into(), "Placebo".into()],
        enrollment: Some(176),
        primary_completion_date: Some(today - Duration::days(115)),
        primary_completion_precision: Some(DatePrecision::Exact),
        completion_date: Some(today - Duration::days(100)),
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: Some(TrialProtocolDetails {
            acronym: Some("VENTURE".into()),
            sponsor: Some("Viking Therapeutics, Inc.".into()),
            sponsor_class: Some("INDUSTRY".into()),
            collaborators: Vec::new(),
            study_type: Some("INTERVENTIONAL".into()),
            allocation: Some("RANDOMIZED".into()),
            intervention_model: Some("PARALLEL".into()),
            masking: Some("QUADRUPLE".into()),
            masked_roles: vec![
                "PARTICIPANT".into(),
                "CARE_PROVIDER".into(),
                "INVESTIGATOR".into(),
                "OUTCOMES_ASSESSOR".into(),
            ],
            primary_purpose: Some("TREATMENT".into()),
            enrollment_type: Some("ACTUAL".into()),
            start_date: Some(today - Duration::days(380)),
            last_update_post_date: Some(today - Duration::days(85)),
            why_stopped: None,
            has_results: true,
            site_count: Some(24),
            countries: vec!["United States".into()],
            arm_groups: vec![
                TrialArmGroup {
                    label: "VK-2735 (Weekly SC)".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    description: Some(
                        "Escalating weekly subcutaneous VK-2735 doses (up to 15 mg QW) for 13 weeks."
                            .into(),
                    ),
                    intervention_names: vec!["Drug: VK-2735".into()],
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    description: Some("Matching weekly subcutaneous placebo for 13 weeks.".into()),
                    intervention_names: vec!["Drug: Placebo".into()],
                },
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Percent change from baseline in body weight and proportion achieving ≥10% weight reduction"
                    .into(),
                time_frame: Some("Week 13".into()),
                description: Some(
                    "Evaluated in the intent-to-treat (ITT) population comparing active VK-2735 arms vs. placebo."
                        .into(),
                ),
            }],
            secondary_outcomes: vec![
                TrialOutcome {
                    measure: "Proportion of participants achieving ≥5% and ≥15% body weight reduction"
                        .into(),
                    time_frame: Some("Week 13".into()),
                    description: None,
                },
                TrialOutcome {
                    measure: "Incidence of treatment-emergent adverse events (TEAEs) and GI tolerability"
                        .into(),
                    time_frame: Some("Up to Week 17".into()),
                    description: None,
                },
            ],
            eligibility_sex: Some("ALL".into()),
            eligibility_min_age: Some("18 Years".into()),
            eligibility_max_age: Some("75 Years".into()),
            healthy_volunteers: Some(false),
            eligibility_criteria: Some(
                "Inclusion Criteria:\n- Adults aged 18–75 with BMI ≥ 30 kg/m² (or ≥ 27 kg/m² with ≥ 1 weight-related comorbidity)\n- Stable body weight (<5% change) for 3 months prior to screening\n\nExclusion Criteria:\n- History of type 1 or type 2 diabetes mellitus\n- Personal or family history of medullary thyroid carcinoma (MTC) or MEN 2"
                    .into(),
            ),
            has_dmc: Some(true),
            recruiting_site_count: Some(0),
            us_eu_site_share_pct: Some(dec!(100.0)),
            intervention_descriptions: Vec::new(),
        }),
        endpoint_hardness_override: Some(EndpointHardness::ValidatedSurrogate),
        source: "manual".into(),
        external_id: None,
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&venture_trial)?;

    // 7. Statistical Readout on VENTURE (Grade A Statistically Robust)
    let readout = TrialReadout {
        id: TrialReadoutId::new(),
        trial_id: venture_trial.id,
        asset_id: vktx.id(),
        program_id: Some(vk2735.id),
        title: "VENTURE Phase 2 Top-Line (13 Weeks)".into(),
        readout_date: Some(today - Duration::days(89)),
        source: ReadoutSource::PressRelease,
        source_url: Some("https://ir.vikingtherapeutics.com/venture-topline".into()),
        is_interim: false,
        primary_endpoint_name: "≥10% Body Weight Reduction at Week 13".into(),
        endpoint_type: ReadoutEndpointType::Binary,
        analysis_population: ReadoutAnalysisPopulation::Itt,
        effect_size_label: "+58.2% vs Placebo (up to 14.7% mean weight loss)".into(),
        hazard_ratio: None,
        ci_lower: Some(dec!(44.5)),
        ci_upper: Some(dec!(71.9)),
        p_value: Some(dec!(0.0001)),
        p_value_is_nominal: false,
        alpha_threshold: Some(dec!(0.05)),
        multiplicity_adjusted: true,
        primary_endpoint_met: Some(true),
        arms: vec![
            ReadoutArmResult {
                arm_name: "VK-2735 15mg QW".into(),
                is_control: false,
                enrolled_n: Some(88),
                analyzed_n: Some(84),
                discontinued_n: Some(4),
                responder_n: Some(64),
                response_rate_pct: Some(dec!(76.2)),
                mean_change: None,
                sd: None,
                median_tte_months: None,
                sae_rate_pct: Some(dec!(1.1)),
                ae_discontinuation_pct: None,
                ..Default::default()
            },
            ReadoutArmResult {
                arm_name: "Placebo".into(),
                is_control: true,
                enrolled_n: Some(88),
                analyzed_n: Some(83),
                discontinued_n: Some(5),
                responder_n: Some(15),
                response_rate_pct: Some(dec!(18.0)),
                mean_change: None,
                sd: None,
                median_tte_months: None,
                sae_rate_pct: Some(dec!(1.2)),
                ae_discontinuation_pct: None,
                ..Default::default()
            },
        ],
        raw_notes:
            "Pre-specified ITT primary endpoint met across all doses with balanced GI tolerability."
                .into(),
        created_at: now,
        updated_at: now,
    };
    store.create_trial_readout(&readout)?;

    // 8. 5-Pillar Translational Matrix on VK-2735 (Grade A)
    store.upsert_translational_assessment(&TranslationalAssessment {
        program_id: vk2735.id,
        asset_id: vktx.id(),
        species_homology_score: Some(5),
        species_homology_notes: "Humanized GLP-1R/GIPR validation + concordant NHP weight loss."
            .into(),
        pk_pd_engagement_score: Some(5),
        pk_pd_engagement_notes: "Clear dose-proportional exposure and trough receptor occupancy."
            .into(),
        biomarker_bridge_score: Some(4),
        biomarker_bridge_notes:
            "HbA1c & fasting weight trajectory directly bridge to Phase 3 outcomes.".into(),
        human_genetics_score: Some(4),
        human_genetics_notes:
            "Validated human incretin receptor pathway with proven class efficacy.".into(),
        safety_margin_score: Some(4),
        safety_margin_notes: "Clean GLP tox; GI-driven tolerability in line with approved class."
            .into(),
        updated_at: now,
    })?;

    // 9. Pinned openFDA Class SoC label with Boxed Warning
    store.upsert_fda_label(&FdaDrugLabel {
        id: FdaLabelId::new(),
        program_id: vk2735.id,
        asset_id: vktx.id(),
        set_id: "spl-mounjaro-demo-001".into(),
        brand_name: "MOUNJARO".into(),
        generic_name: "TIRZEPATIDE".into(),
        manufacturer: Some("Eli Lilly and Company".into()),
        application_number: Some("NDA215866".into()),
        pharm_class: vec![
            "GLP-1 Receptor Agonist [EPC]".into(),
            "GIP Receptor Agonist [EPC]".into(),
        ],
        route: vec!["SUBCUTANEOUS".into()],
        indications_and_usage: Some(
            "Indicated as an adjunct to diet and exercise to improve glycemic control in adults with type 2 diabetes mellitus."
                .into(),
        ),
        boxed_warning: Some(
            "WARNING: RISK OF THYROID C-CELL TUMORS. Tirzepatide causes thyroid C-cell tumors in rats; contraindicated in patients with MTC or MEN 2."
                .into(),
        ),
        has_boxed_warning: true,
        warnings_and_cautions: None,
        adverse_reactions_summary: None,
        clinical_pharmacology: None,
        clinical_studies: None,
        dosage_and_administration: None,
        effective_time: Some("20250901".into()),
        is_soc_benchmark: true,
        notes: "Primary approved dual GLP-1/GIP SoC comparator.".into(),
        fetched_at: now,
        created_at: now,
        updated_at: now,
    })?;

    // 10. Upcoming Catalysts across biotech holdings
    let cat1_date = today + Duration::days(14);
    let cat2_date = today + Duration::days(41);
    let cat3_date = today + Duration::days(64);
    let cat4_date = today + Duration::days(110);

    let catalysts = [
        Catalyst {
            id: CatalystId::new(),
            asset_id: vktx.id(),
            program_id: Some(vk2735.id),
            trial_id: None,
            title: "VK-2735 Phase 3 VANQUISH Trial Initiation".into(),
            catalyst_type: CatalystType::IndFiling,
            date_precision: DatePrecision::Exact,
            target_date: cat1_date,
            date_label: cat1_date.format("%Y-%m-%d").to_string(),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        },
        Catalyst {
            id: CatalystId::new(),
            asset_id: vrtx.id(),
            program_id: Some(vx548.id),
            trial_id: None,
            title: "Suzetrigine (VX-548) Neuropathic Pain Phase 3 Readout".into(),
            catalyst_type: CatalystType::Phase3Readout,
            date_precision: DatePrecision::Exact,
            target_date: cat2_date,
            date_label: cat2_date.format("%Y-%m-%d").to_string(),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        },
        Catalyst {
            id: CatalystId::new(),
            asset_id: argx.id(),
            program_id: Some(vyvgart.id),
            trial_id: None,
            title: "Vyvgart Pre-Filled Syringe FDA PDUFA Action Date".into(),
            catalyst_type: CatalystType::Pdufa,
            date_precision: DatePrecision::Exact,
            target_date: cat3_date,
            date_label: cat3_date.format("%Y-%m-%d").to_string(),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        },
        Catalyst {
            id: CatalystId::new(),
            asset_id: vktx.id(),
            program_id: Some(vk2735.id),
            trial_id: None,
            title: "VK-2735 Oral Phase 2b Top-Line Data".into(),
            catalyst_type: CatalystType::Phase2Readout,
            date_precision: DatePrecision::Quarter,
            target_date: cat4_date,
            date_label: quarter_label(cat4_date),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        },
    ];
    for c in &catalysts {
        store.create_catalyst(c)?;
    }

    Ok(DemoSummary {
        portfolio_id: portfolio.id(),
        assets: assets.len(),
        transactions: txs.len(),
        programs: programs.len(),
        trials: 1,
        readouts: 1,
        catalysts: catalysts.len(),
    })
}

/// Populates cached quotes and fundamentals for all assets in `store` using
/// [`SyntheticMarketDataProvider`] so Research Hub and the Biotech Matrix show
/// full valuation / EV / rNPV metrics immediately on first page load.
pub async fn prime_demo_market_cache(store: &Store) -> Result<(), Error> {
    let provider = SyntheticMarketDataProvider;
    for asset in store.list_assets()? {
        let sym = asset.market_symbol();
        let quote = provider.quote_summary(&asset).await?;
        store.upsert_cached_quote(sym, &quote)?;
        let fundamentals = provider.fundamentals(&asset).await?;
        store.upsert_cached_fundamentals(sym, &fundamentals)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::clinical_evidence::{
        audit_trial_readout, calibrate_program_pos, score_translational_assessment,
    };

    #[test]
    fn seed_demo_store_populates_all_entities_and_evaluates_cleanly() {
        let store = Store::open_in_memory().unwrap();
        let summary = seed_demo_store(&store).unwrap();

        assert_eq!(summary.assets, 4);
        assert_eq!(summary.transactions, 5);
        assert_eq!(summary.programs, 4);
        assert_eq!(summary.trials, 1);
        assert_eq!(summary.readouts, 1);
        assert_eq!(summary.catalysts, 4);

        let assets = store.list_assets().unwrap();
        assert_eq!(assets.len(), 4);

        let vktx = assets
            .iter()
            .find(|a| a.ticker().as_str() == "VKTX")
            .unwrap();
        let programs = store.list_drug_programs(vktx.id()).unwrap();
        assert_eq!(programs.len(), 2);

        let vk2735 = programs.iter().find(|p| p.name == "VK-2735").unwrap();
        let trials = store.list_clinical_trials(vktx.id()).unwrap();
        assert_eq!(trials.len(), 1);
        let readouts = store.list_trial_readouts(trials[0].id).unwrap();
        assert_eq!(readouts.len(), 1);

        let audit = audit_trial_readout(&readouts[0]);
        assert_eq!(audit.grade, "A");
        assert_eq!(audit.statistical_verdict, "Statistically Robust");

        let fda_labels = store.list_program_fda_labels(vk2735.id).unwrap();
        assert_eq!(fda_labels.len(), 1);
        assert!(fda_labels[0].has_boxed_warning);
        assert!(fda_labels[0].is_soc_benchmark);

        let trans = store
            .get_translational_assessment(vk2735.id)
            .unwrap()
            .expect("translational assessment seeded");
        let trans_summary = score_translational_assessment(Some(&trans), &[], &fda_labels);
        assert_eq!(trans_summary.grade.as_deref(), Some("A"));

        let pos = calibrate_program_pos(
            vk2735,
            &trials,
            &[(&readouts[0], &audit)],
            &[],
            &[],
            Some(&trans_summary),
            &fda_labels,
        );
        assert!(pos.evidence_pos_pct > pos.base_rate_pct);
        assert!(pos.evidence_streams_count >= 3);
    }

    #[test]
    fn targets_default_db_blocks_default_and_relative_variants() {
        assert!(targets_default_db(
            Path::new("tome.db"),
            Path::new("tome.db")
        ));
        assert!(targets_default_db(
            Path::new("./tome.db"),
            Path::new("tome.db")
        ));
        assert!(targets_default_db(
            Path::new("./sub/../tome.db"),
            Path::new("tome.db")
        ));
        let non_existent = format!("tome-guard-test-{}.db", uuid::Uuid::now_v7());
        let cwd_abs = std::env::current_dir().unwrap().join(&non_existent);
        assert!(targets_default_db(&cwd_abs, Path::new(&non_existent)));
        assert!(!targets_default_db(
            Path::new("/tmp/tome-demo.db"),
            Path::new("tome.db")
        ));
    }

    #[test]
    fn open_demo_store_rejects_directory_path_as_io_error() {
        let dir = std::env::temp_dir().join(format!("tome-demo-dir-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();

        let err = match open_demo_store(Some(&dir), true) {
            Ok(_) => panic!("expected directory --persist path to fail"),
            Err(err) => err,
        };
        assert!(matches!(
            err,
            Error::Storage(crate::app::storage::StorageError::Io(_))
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_demo_store_persists_resumes_and_resets_cleanly() {
        let dir = std::env::temp_dir().join(format!("tome-demo-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("demo.db");

        // First open seeds the fresh persisted DB.
        let init1 = open_demo_store(Some(&db_path), false).unwrap();
        assert!(init1.seeded.is_some());
        assert_eq!(init1.store.list_assets().unwrap().len(), 4);
        // Add a custom asset to simulate user edits during the demo session.
        let extra = Asset::new(
            Ticker::new("CRSP"),
            "CRISPR Therapeutics AG",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        init1.store.upsert_asset(&extra).unwrap();
        drop(init1);

        // Re-opening without --reset preserves user edits and skips re-seeding.
        let init2 = open_demo_store(Some(&db_path), false).unwrap();
        assert!(init2.seeded.is_none());
        assert_eq!(init2.store.list_assets().unwrap().len(), 5);
        drop(init2);

        // Re-opening with --reset wipes edits and re-seeds cleanly to 4 assets.
        let init3 = open_demo_store(Some(&db_path), true).unwrap();
        assert!(init3.seeded.is_some());
        assert_eq!(init3.store.list_assets().unwrap().len(), 4);
        drop(init3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn prime_demo_market_cache_populates_quotes_and_fundamentals() {
        let init = open_demo_store(None, false).unwrap();
        prime_demo_market_cache(&init.store).await.unwrap();

        let quotes = init
            .store
            .list_cached_quotes_by_symbols(&[
                "VKTX".to_string(),
                "VRTX".to_string(),
                "ARGX".to_string(),
                "VWCE.DE".to_string(),
            ])
            .unwrap();
        assert_eq!(quotes.len(), 4);

        let fundamentals = init
            .store
            .list_cached_fundamentals_by_symbols(&[
                "VKTX".to_string(),
                "VRTX".to_string(),
                "ARGX".to_string(),
            ])
            .unwrap();
        assert_eq!(fundamentals.len(), 3);
        assert!(fundamentals["VKTX"].market_cap.is_some());

        // Every seeded Bullish thesis should imply positive upside vs synthetic spot.
        for asset in init.store.list_assets().unwrap() {
            if let Some(thesis) = init.store.get_thesis(asset.id()).unwrap()
                && thesis.stance == ThesisStance::Bullish
            {
                let fv = thesis.fair_value.expect("bullish demo thesis fair_value");
                let spot = quotes[asset.market_symbol()].price;
                assert!(
                    fv > spot,
                    "{} bullish fair_value ({fv}) should exceed synthetic spot ({spot})",
                    asset.ticker()
                );
            }
        }
    }
}
