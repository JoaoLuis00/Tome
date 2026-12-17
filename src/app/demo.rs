//! Deterministic sample dataset seeder for `tome demo`.
//!
//! Populates an isolated [`Store`] with the multi-currency portfolio, biotech
//! pipeline, clinical trial readout, 5-pillar translational matrix, pinned
//! openFDA SoC label, and upcoming catalysts featured in `docs/assets/tome-demo.gif`.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use chrono::{Datelike, Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::app::storage::Store;
use crate::app::synthetic_market_data::SyntheticMarketDataProvider;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::catalyst_rubric::CatalystKillSwitchRubric;
use crate::domain::clinical_evidence::{
    FdaDrugLabel, ReadoutAnalysisPopulation, ReadoutArmResult, ReadoutEndpointType, ReadoutSource,
    TherapeuticArea, TranslationalAssessment, TrialReadout,
};
use crate::domain::discovery::{
    Discovery13dgFiling, DiscoveryTrialInflection, TrialInflectionKind,
};
use crate::domain::funds::{CusipTickerMapping, FundCategory, PutCall, TrackedFund};
use crate::domain::read_through::{EngineeredFixTag, ProgramMoaAttributes};
use crate::domain::research::{
    AssetThesis, BiotechFinancials, Catalyst, CatalystImpact, CatalystOutcome, CatalystType,
    ClinicalTrial, Conviction, DatePrecision, DrugModality, DrugProgram, EndpointHardness,
    FilingCategory, ProgramStage, SecFiling, SecFilingDocument, ThesisStance, TrialArmGroup,
    TrialOutcome, TrialProtocolDetails,
};
use crate::domain::safety_forensics::{
    ArmSafetySlice, CuratedControlBenchmark, TrialSafetyProfile,
};
use crate::domain::scorecard::{RuleStatus, ScorecardRuleKey, ScorecardRuleOverride};
use crate::domain::target_biology::{
    BiologicalTarget, GeneticDirectionality, LiteraturePaper, ProgramTargetLink, PublicationSource,
    TargetActionType, TargetBiologyProfile, TargetDiseaseAssociation, TargetGeneticConstraint,
    TargetKnownDrugRef, TargetSafetyEffect, TargetSafetyLiability, TargetTractabilityBucket,
};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::domain::translational_forensics::{
    CmcItemStatus, ProgramCmcChecklist, ProgramPkPdProfile,
};
use crate::engine::translational_forensics::{
    compute_pk_pd_coverage, default_cmc_checklist_for_modality, score_cmc_checklist,
};
use crate::errors::Error;
use crate::ids::{
    BiologicalTargetId, CatalystId, CatalystRubricId, ClinicalTrialId, ControlBenchmarkId,
    DrugProgramId, FdaLabelId, LiteraturePaperId, PortfolioId, TrackedFundId, TrialReadoutId,
};
use crate::market_data::MarketDataProvider;
use crate::research_data::{Fetched13fFiling, Fetched13fHolding};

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
    let gpcr = Asset::new(
        Ticker::new("GPCR"),
        "Structure Therapeutics Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );

    let assets = [&vktx, &vrtx, &argx, &vwce, &gpcr];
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

    let mut gpcr_fin = BiotechFinancials::empty(gpcr.id(), "USD");
    gpcr_fin.override_cash = Some(dec!(835_000_000));
    gpcr_fin.override_debt = Some(dec!(0));
    gpcr_fin.override_quarterly_burn = Some(dec!(48_000_000));
    gpcr_fin.stated_runway_note =
        Some("Watchlisted oral GLP-1R peer funded through Phase 2b readouts.".into());
    gpcr_fin.override_updated_at = Some(now);
    store.upsert_biotech_financials(&gpcr_fin)?;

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
    let gsbr1290 = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: gpcr.id(),
        name: "Aleniglipron (GSBR-1290)".into(),
        modality: DrugModality::SmallMolecule,
        mechanism_of_action: "Oral Small-Molecule GLP-1R Agonist".into(),
        indication: "Obesity / Cardiometabolic".into(),
        therapeutic_area: Some(TherapeuticArea::Cardiometabolic),
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(3_100_000_000)),
        probability_of_success: Some(dec!(34)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.2)),
        source: "manual".into(),
        external_id: None,
        notes: "Watchlisted oral GLP-1R peer sharing GLP1R target with VK-2735.".into(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    let programs = [&vk2735, &vk2809, &vx548, &vyvgart, &gsbr1290];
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

    // Second trial on VK-2735 (Phase 3 VANQUISH) so Phase-to-Phase Protocol Cross-Exam works out of the box
    let vanquish_trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: vktx.id(),
        program_id: Some(vk2735.id),
        nct_id: "NCT06812345".into(),
        brief_title:
            "VANQUISH-1: Phase 3 Randomized, Double-Blind, Placebo-Controlled Study of VK-2735 in Obesity"
                .into(),
        phase: "PHASE3".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK-2735".into(), "Placebo".into()],
        enrollment: Some(4500),
        primary_completion_date: Some(today + Duration::days(540)),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: Some(today + Duration::days(600)),
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: Some(TrialProtocolDetails {
            acronym: Some("VANQUISH-1".into()),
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
            enrollment_type: Some("ESTIMATED".into()),
            start_date: Some(today - Duration::days(20)),
            last_update_post_date: Some(today - Duration::days(5)),
            why_stopped: None,
            has_results: false,
            site_count: Some(140),
            countries: vec![
                "United States".into(),
                "Germany".into(),
                "United Kingdom".into(),
                "Poland".into(),
                "Brazil".into(),
                "Mexico".into(),
            ],
            arm_groups: vec![
                TrialArmGroup {
                    label: "VK-2735 (Weekly SC Titration)".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    description: Some(
                        "Weekly subcutaneous VK-2735 titrated to maintenance dose for 78 weeks."
                            .into(),
                    ),
                    intervention_names: vec!["Drug: VK-2735".into()],
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    description: Some("Matching weekly subcutaneous placebo for 78 weeks.".into()),
                    intervention_names: vec!["Drug: Placebo".into()],
                },
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Percent change from baseline in body weight and proportion achieving ≥5% weight reduction"
                    .into(),
                time_frame: Some("Week 78".into()),
                description: Some(
                    "Co-primary endpoints in global ITT population at Week 78.".into(),
                ),
            }],
            secondary_outcomes: vec![TrialOutcome {
                measure: "Proportion of participants achieving ≥15% and ≥20% weight reduction"
                    .into(),
                time_frame: Some("Week 78".into()),
                description: None,
            }],
            eligibility_sex: Some("ALL".into()),
            eligibility_min_age: Some("18 Years".into()),
            eligibility_max_age: Some("80 Years".into()),
            healthy_volunteers: Some(false),
            eligibility_criteria: Some(
                "Inclusion Criteria:\n- Adults aged 18–80 with BMI ≥ 30 kg/m² (or ≥ 27 kg/m² with ≥ 1 weight-related comorbidity including prediabetes or dyslipidemia)\n- History of ≥ 1 self-reported unsuccessful dietary effort\n\nExclusion Criteria:\n- History of type 1 diabetes mellitus\n- Personal or family history of medullary thyroid carcinoma (MTC) or MEN 2"
                    .into(),
            ),
            has_dmc: Some(true),
            recruiting_site_count: Some(112),
            us_eu_site_share_pct: Some(dec!(68.0)),
            intervention_descriptions: vec![
                "VK-2735 weekly SC injection with 4-week titration steps".into(),
            ],
        }),
        endpoint_hardness_override: Some(EndpointHardness::ValidatedSurrogate),
        source: "manual".into(),
        external_id: None,
        last_synced_at: None,
        notes: "Global Phase 3 pivotal study expanding geography and extending readout to 78 weeks."
            .into(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&vanquish_trial)?;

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
        clinical_pharmacology: Some(
            "Tirzepatide is a dual GIP and GLP-1 receptor agonist with ~5-day elimination half-life supporting once-weekly SC dosing; >99% bound to plasma albumin."
                .into(),
        ),
        clinical_studies: Some(
            "SURMOUNT-1 (72 weeks, N=2539): 15 mg QW achieved -20.9% mean body weight change vs -3.1% placebo (p<0.001)."
                .into(),
        ),
        dosage_and_administration: Some(
            "Start 2.5 mg SC once weekly for 4 weeks; escalate in 2.5 mg increments every 4 weeks up to 15 mg QW."
                .into(),
        ),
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

    // 11. Phase 8A Fixtures: SEC 8-K items (Operational Convergence) & Locked Kill-Switch TPP Rubric
    store.upsert_sec_filings_batch(&[
        SecFiling {
            asset_id: vktx.id(),
            accession_number: "0001564590-26-004999".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: today - Duration::days(6),
            report_date: Some(today - Duration::days(6)),
            primary_document: Some("vktx-8k-701.htm".into()),
            description: Some("Current Report — Regulation FD & Clinical Update (Ex. 99.1)".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026004999/vktx-8k-701.htm"
                    .into(),
            source: "manual".into(),
            items: vec!["7.01".into(), "8.01".into(), "9.01".into()],
        },
        SecFiling {
            asset_id: vktx.id(),
            accession_number: "0001564590-26-004120".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: today - Duration::days(18),
            report_date: Some(today - Duration::days(19)),
            primary_document: Some("vktx-8k-502.htm".into()),
            description: Some(
                "Current Report — Departure/Appointment of Principal Officers".into(),
            ),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026004120/vktx-8k-502.htm"
                    .into(),
            source: "manual".into(),
            items: vec!["5.02".into(), "9.01".into()],
        },
        SecFiling {
            asset_id: vktx.id(),
            accession_number: "0001564590-26-003810".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: today - Duration::days(42),
            report_date: Some(today - Duration::days(43)),
            primary_document: Some("vktx-8k-102.htm".into()),
            description: Some("Current Report — Manufacturing Supply Agreement Amendment".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026003810/vktx-8k-102.htm"
                    .into(),
            source: "manual".into(),
            items: vec!["1.01".into(), "8.01".into()],
        },
    ])?;

    let vktx_8k_body = "Item 7.01 Regulation FD Disclosure\nOn the date hereof, Viking Therapeutics, Inc. issued a press release announcing Phase 2b oral VK2735 clinical readout and corporate cash guidance.\nA copy of the press release is furnished as Exhibit 99.1 hereto.\n\nItem 8.01 Other Events\nCash, cash equivalents and short-term investments of $903 million are expected to fund operations into 2028.";
    let vktx_ex99_1 = "Viking Therapeutics Announces Positive Phase 2b Oral VK2735 Topline Results from VENTURE Trial (NCT06068946)\n\nSAN DIEGO — Viking Therapeutics, Inc. reported that the randomized, double-blind, placebo-controlled Phase 2b trial (NCT06068946) met its primary endpoint in the intent-to-treat (ITT) population.\n\nDose Arm | Mean Weight Loss | Placebo-Adjusted | p-value\nVK2735 15mg | 14.7% | 13.0% | p < 0.0001\nVK2735 10mg | 12.1% | 10.4% | p < 0.0001\nPlacebo | 1.7% | — | —\n\nCash, cash equivalents and short-term investments of $903 million as of quarter-end are expected to fund operations into 2028 through Phase 3 initiation.";
    store.upsert_sec_filing_documents_batch(&[
        SecFilingDocument {
            asset_id: vktx.id(),
            accession_number: "0001564590-26-004999".into(),
            doc_role: "primary".into(),
            doc_type: "8-K".into(),
            filename: "vktx-8k-701.htm".into(),
            description: Some("Current Report Body".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000156459026004999/vktx-8k-701.htm".into(),
            plain_text: vktx_8k_body.into(),
            char_count: vktx_8k_body.chars().count(),
            excerpt: "Item 7.01 Regulation FD Disclosure — Viking Therapeutics oral VK2735 readout & $903M cash runway into 2028".into(),
            fetched_at: now,
        },
        SecFilingDocument {
            asset_id: vktx.id(),
            accession_number: "0001564590-26-004999".into(),
            doc_role: "ex99_1".into(),
            doc_type: "EX-99.1".into(),
            filename: "ex99-1.htm".into(),
            description: Some("Phase 2b VENTURE Press Release".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000156459026004999/ex99-1.htm".into(),
            plain_text: vktx_ex99_1.into(),
            char_count: vktx_ex99_1.chars().count(),
            excerpt: "Viking Therapeutics Announces Positive Phase 2b Oral VK2735 Topline Results from VENTURE Trial (NCT06068946)".into(),
            fetched_at: now,
        },
    ])?;

    store.insert_catalyst_rubric(&CatalystKillSwitchRubric {
        id: CatalystRubricId::new(),
        catalyst_id: catalysts[3].id,
        asset_id: vktx.id(),
        program_id: Some(vk2735.id),
        trial_id: Some(venture_trial.id),
        min_delta_pp: Some(dec!(10.0)),
        max_hr: None,
        max_p_value: Some(dec!(0.05)),
        require_itt: true,
        max_sae_rate_pct: Some(dec!(5.0)),
        max_ae_discontinuation_pct: Some(dec!(12.0)),
        max_dropout_imbalance_pp: Some(dec!(8.0)),
        action_on_hit: "Hold core position and add on post-readout dip if GI discontinuations < 10%.".into(),
        action_on_mixed: "Trim 40% into strength; await 13-week oral PK/PD durability follow-up.".into(),
        action_on_kill: "Exit full VKTX position immediately if placebo-adjusted weight loss < 10% or AE dropout > 12%.".into(),
        locked_manual_pos_pct: Some(dec!(42.0)),
        locked_evidence_pos_pct: Some(dec!(48.5)),
        notes: "Pre-committed oral Phase 2b TPP locked ahead of top-line readout.".into(),
        locked_at: now - Duration::days(12),
        created_at: now - Duration::days(12),
        updated_at: now - Duration::days(12),
    })?;

    // 12. Phase 8B Fixtures: Biological Targets (Open Targets v4 + Directionality), Safety Profile & Curated Control
    let glp1r = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: "GLP1R".into(),
        name: "Glucagon-like peptide 1 receptor".into(),
        ensembl_id: Some("ENSG00000112164".into()),
        uniprot_id: Some("P43220".into()),
        biotype: Some("protein_coding".into()),
        pathway: Some("Incretin / GPCR Metabolic".into()),
        biology_summary:
            "Class B GPCR mediating glucose-dependent insulin secretion and central satiety.".into(),
        directionality_verified: Some(GeneticDirectionality::GainOfFunctionInhibit),
        open_targets_profile: Some(TargetBiologyProfile {
            ensembl_id: "ENSG00000112164".into(),
            approved_symbol: "GLP1R".into(),
            approved_name: "glucagon like peptide 1 receptor".into(),
            biotype: Some("protein_coding".into()),
            uniprot_id: Some("P43220".into()),
            function_descriptions: vec!["G-protein coupled receptor for GLP-1.".into()],
            pathways: Vec::new(),
            associated_diseases: vec![TargetDiseaseAssociation {
                disease_id: "EFO_0001073".into(),
                disease_name: "obesity".into(),
                overall_score: dec!(0.82),
                genetic_association: Some(dec!(0.78)),
                somatic_mutation: None,
                known_drug: Some(dec!(1.0)),
                animal_model: None,
                literature: Some(dec!(0.85)),
                affected_pathway: None,
            }],
            tractability: vec![
                TargetTractabilityBucket {
                    modality: "SM".into(),
                    label: "Approved Drug".into(),
                    value: true,
                },
                TargetTractabilityBucket {
                    modality: "PR".into(),
                    label: "Clinical Precedence".into(),
                    value: true,
                },
            ],
            baseline_expressions: Vec::new(),
            safety_liabilities: vec![TargetSafetyLiability {
                event: "Gastrointestinal motility / thyroid C-cell".into(),
                event_id: None,
                datasource: Some("OpenTargets".into()),
                literature: None,
                url: None,
                effects: vec![TargetSafetyEffect {
                    direction: Some("Activation".into()),
                    dosing: None,
                }],
                tissues: vec!["Gastrointestinal".into(), "Thyroid".into()],
            }],
            subcellular_locations: vec!["Plasma membrane".into()],
            genetic_constraint: Some(TargetGeneticConstraint {
                pli: Some(dec!(0.02)),
                loeuf: Some(dec!(0.62)),
                oe_lof: Some(dec!(0.41)),
            }),
            depmap_essentiality: Vec::new(),
            interactions: Vec::new(),
            known_drugs: vec![
                TargetKnownDrugRef {
                    drug_id: "CHEMBL2108724".into(),
                    drug_name: "SEMAGLUTIDE".into(),
                    drug_type: Some("Peptide".into()),
                    phase: Some(4),
                    status: Some("Completed".into()),
                    disease_name: Some("obesity".into()),
                    mechanism_of_action: Some("GLP-1R agonist".into()),
                },
                TargetKnownDrugRef {
                    drug_id: "CHEMBL4297761".into(),
                    drug_name: "TIRZEPATIDE".into(),
                    drug_type: Some("Peptide".into()),
                    phase: Some(4),
                    status: Some("Completed".into()),
                    disease_name: Some("obesity".into()),
                    mechanism_of_action: Some("Dual GLP-1R/GIPR agonist".into()),
                },
            ],
            fetched_at: now,
        }),
        synced_at: Some(now),
        created_at: now,
        updated_at: now,
    };

    let thrb = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: "THRB".into(),
        name: "Thyroid hormone receptor beta".into(),
        ensembl_id: Some("ENSG00000151090".into()),
        uniprot_id: Some("P10828".into()),
        biotype: Some("protein_coding".into()),
        pathway: Some("Hepatic Nuclear Receptor".into()),
        biology_summary: "Liver-enriched nuclear receptor regulating lipid metabolism and MASH fibrosis resolution.".into(),
        directionality_verified: Some(GeneticDirectionality::GainOfFunctionInhibit),
        open_targets_profile: Some(TargetBiologyProfile {
            ensembl_id: "ENSG00000151090".into(),
            approved_symbol: "THRB".into(),
            approved_name: "thyroid hormone receptor beta".into(),
            biotype: Some("protein_coding".into()),
            uniprot_id: Some("P10828".into()),
            function_descriptions: vec!["Nuclear hormone receptor mediating hepatic lipid oxidation.".into()],
            pathways: Vec::new(),
            associated_diseases: vec![TargetDiseaseAssociation {
                disease_id: "MONDO_0013209".into(),
                disease_name: "non-alcoholic steatohepatitis".into(),
                overall_score: dec!(0.74),
                genetic_association: Some(dec!(0.69)),
                somatic_mutation: None,
                known_drug: Some(dec!(0.90)),
                animal_model: None,
                literature: Some(dec!(0.72)),
                affected_pathway: None,
            }],
            tractability: vec![TargetTractabilityBucket {
                modality: "SM".into(),
                label: "Approved Drug".into(),
                value: true,
            }],
            baseline_expressions: Vec::new(),
            safety_liabilities: Vec::new(),
            subcellular_locations: vec!["Nucleus".into()],
            genetic_constraint: Some(TargetGeneticConstraint {
                pli: Some(dec!(0.89)),
                loeuf: Some(dec!(0.31)),
                oe_lof: Some(dec!(0.18)),
            }),
            depmap_essentiality: Vec::new(),
            interactions: Vec::new(),
            known_drugs: vec![TargetKnownDrugRef {
                drug_id: "CHEMBL3989921".into(),
                drug_name: "RESMETIROM".into(),
                drug_type: Some("Small molecule".into()),
                phase: Some(4),
                status: Some("Completed".into()),
                disease_name: Some("non-alcoholic steatohepatitis".into()),
                mechanism_of_action: Some("THR-beta agonist".into()),
            }],
            fetched_at: now,
        }),
        synced_at: Some(now),
        created_at: now,
        updated_at: now,
    };

    let scn10a = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: "SCN10A".into(),
        name: "Sodium voltage-gated channel alpha subunit 10 (NaV1.8)".into(),
        ensembl_id: Some("ENSG00000185313".into()),
        uniprot_id: Some("Q9Y5Y9".into()),
        biotype: Some("protein_coding".into()),
        pathway: Some("Peripheral Nociceptor Ion Channel".into()),
        biology_summary: "Peripheral sensory neuron sodium channel with validated human pain genetics and zero CNS abuse liability.".into(),
        directionality_verified: None,
        open_targets_profile: Some(TargetBiologyProfile {
            ensembl_id: "ENSG00000185313".into(),
            approved_symbol: "SCN10A".into(),
            approved_name: "sodium voltage-gated channel alpha subunit 10".into(),
            biotype: Some("protein_coding".into()),
            uniprot_id: Some("Q9Y5Y9".into()),
            function_descriptions: vec!["Peripheral nociceptor voltage-gated sodium channel.".into()],
            pathways: Vec::new(),
            associated_diseases: vec![TargetDiseaseAssociation {
                disease_id: "EFO_0005762".into(),
                disease_name: "neuropathic pain".into(),
                overall_score: dec!(0.79),
                genetic_association: Some(dec!(0.81)),
                somatic_mutation: None,
                known_drug: Some(dec!(0.60)),
                animal_model: None,
                literature: Some(dec!(0.75)),
                affected_pathway: None,
            }],
            tractability: vec![TargetTractabilityBucket {
                modality: "SM".into(),
                label: "Clinical Precedence".into(),
                value: true,
            }],
            baseline_expressions: Vec::new(),
            safety_liabilities: Vec::new(),
            subcellular_locations: vec!["Plasma membrane".into()],
            genetic_constraint: Some(TargetGeneticConstraint {
                pli: Some(dec!(0.01)),
                loeuf: Some(dec!(0.78)),
                oe_lof: Some(dec!(0.65)),
            }),
            depmap_essentiality: Vec::new(),
            interactions: Vec::new(),
            known_drugs: Vec::new(),
            fetched_at: now,
        }),
        synced_at: Some(now),
        created_at: now,
        updated_at: now,
    };

    let fcgrt = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: "FCGRT".into(),
        name: "Fc gamma receptor and transporter (FcRn)".into(),
        ensembl_id: Some("ENSG00000104870".into()),
        uniprot_id: Some("P55899".into()),
        biotype: Some("protein_coding".into()),
        pathway: Some("IgG Recycling / Autoimmunity".into()),
        biology_summary: "Neonatal Fc receptor controlling IgG half-life; blockade clears pathogenic autoantibodies.".into(),
        directionality_verified: Some(GeneticDirectionality::LossOfFunctionProtect),
        open_targets_profile: Some(TargetBiologyProfile {
            ensembl_id: "ENSG00000104870".into(),
            approved_symbol: "FCGRT".into(),
            approved_name: "Fc gamma receptor and transporter".into(),
            biotype: Some("protein_coding".into()),
            uniprot_id: Some("P55899".into()),
            function_descriptions: vec!["Mediates IgG salvage and transcytosis.".into()],
            pathways: Vec::new(),
            associated_diseases: vec![TargetDiseaseAssociation {
                disease_id: "EFO_0000612".into(),
                disease_name: "myasthenia gravis".into(),
                overall_score: dec!(0.86),
                genetic_association: Some(dec!(0.72)),
                somatic_mutation: None,
                known_drug: Some(dec!(1.0)),
                animal_model: None,
                literature: Some(dec!(0.88)),
                affected_pathway: None,
            }],
            tractability: vec![TargetTractabilityBucket {
                modality: "AB".into(),
                label: "Approved Drug".into(),
                value: true,
            }],
            baseline_expressions: Vec::new(),
            safety_liabilities: Vec::new(),
            subcellular_locations: vec!["Endosome".into(), "Plasma membrane".into()],
            genetic_constraint: Some(TargetGeneticConstraint {
                pli: Some(dec!(0.05)),
                loeuf: Some(dec!(0.54)),
                oe_lof: Some(dec!(0.39)),
            }),
            depmap_essentiality: Vec::new(),
            interactions: Vec::new(),
            known_drugs: vec![TargetKnownDrugRef {
                drug_id: "CHEMBL4297951".into(),
                drug_name: "EFGARTIGIMOD ALFA".into(),
                drug_type: Some("Antibody".into()),
                phase: Some(4),
                status: Some("Completed".into()),
                disease_name: Some("myasthenia gravis".into()),
                mechanism_of_action: Some("FcRn antagonist".into()),
            }],
            fetched_at: now,
        }),
        synced_at: Some(now),
        created_at: now,
        updated_at: now,
    };

    for target in [&glp1r, &thrb, &scn10a, &fcgrt] {
        store.create_biological_target(target)?;
    }

    for link in [
        ProgramTargetLink {
            program_id: vk2735.id,
            target_id: glp1r.id,
            action_type: TargetActionType::Agonist,
            notes: "Dual GLP-1R/GIPR peptide agonist".into(),
            created_at: now,
        },
        ProgramTargetLink {
            program_id: gsbr1290.id,
            target_id: glp1r.id,
            action_type: TargetActionType::Agonist,
            notes: "Oral small-molecule GLP-1R agonist peer".into(),
            created_at: now,
        },
        ProgramTargetLink {
            program_id: vk2809.id,
            target_id: thrb.id,
            action_type: TargetActionType::Agonist,
            notes: "Liver-directed THR-beta prodrug agonist".into(),
            created_at: now,
        },
        ProgramTargetLink {
            program_id: vx548.id,
            target_id: scn10a.id,
            action_type: TargetActionType::Inhibitor,
            notes: "Selective peripheral NaV1.8 channel blocker".into(),
            created_at: now,
        },
        ProgramTargetLink {
            program_id: vyvgart.id,
            target_id: fcgrt.id,
            action_type: TargetActionType::Antagonist,
            notes: "Human IgG1 Fc fragment blocking FcRn".into(),
            created_at: now,
        },
    ] {
        store.upsert_program_target_link(&link)?;
    }

    // Structured CT.gov safety/dropout profile on VENTURE (multi-dose arms)
    store.upsert_trial_safety_profile(&TrialSafetyProfile {
        trial_id: venture_trial.id,
        nct_id: venture_trial.nct_id.clone(),
        arms: vec![
            ArmSafetySlice {
                arm_name: "Placebo".into(),
                dose_label: Some("Placebo".into()),
                dose_numeric: Some(Decimal::ZERO),
                dose_unit: Some("mg".into()),
                started_n: Some(35),
                completed_n: Some(30),
                ae_dropout_n: Some(2),
                lack_of_efficacy_dropout_n: Some(2),
                other_dropout_n: Some(1),
                ae_dropout_pct: Some(dec!(5.7)),
                loe_dropout_pct: Some(dec!(5.7)),
                sae_rate_pct: Some(dec!(1.2)),
                other_ae_rate_pct: Some(dec!(42.9)),
                mortality_rate_pct: Some(Decimal::ZERO),
                efficacy_value: Some(dec!(18.0)),
                efficacy_unit: Some("% >=10% WL".into()),
                baseline_age_mean: Some(dec!(49.1)),
                baseline_female_pct: Some(dec!(74.3)),
                ..Default::default()
            },
            ArmSafetySlice {
                arm_name: "VK-2735 5mg QW".into(),
                dose_label: Some("5 mg QW".into()),
                dose_numeric: Some(dec!(5)),
                dose_unit: Some("mg".into()),
                started_n: Some(35),
                completed_n: Some(31),
                ae_dropout_n: Some(3),
                lack_of_efficacy_dropout_n: Some(0),
                other_dropout_n: Some(1),
                ae_dropout_pct: Some(dec!(8.6)),
                loe_dropout_pct: Some(Decimal::ZERO),
                sae_rate_pct: Some(dec!(0.0)),
                other_ae_rate_pct: Some(dec!(62.9)),
                mortality_rate_pct: Some(Decimal::ZERO),
                efficacy_value: Some(dec!(56.0)),
                efficacy_unit: Some("% >=10% WL".into()),
                baseline_age_mean: Some(dec!(48.6)),
                baseline_female_pct: Some(dec!(71.4)),
                ..Default::default()
            },
            ArmSafetySlice {
                arm_name: "VK-2735 15mg QW".into(),
                dose_label: Some("15 mg QW".into()),
                dose_numeric: Some(dec!(15)),
                dose_unit: Some("mg".into()),
                started_n: Some(35),
                completed_n: Some(28),
                ae_dropout_n: Some(5),
                lack_of_efficacy_dropout_n: Some(0),
                other_dropout_n: Some(2),
                ae_dropout_pct: Some(dec!(14.3)),
                loe_dropout_pct: Some(Decimal::ZERO),
                sae_rate_pct: Some(dec!(2.9)),
                other_ae_rate_pct: Some(dec!(77.1)),
                mortality_rate_pct: Some(Decimal::ZERO),
                efficacy_value: Some(dec!(76.2)),
                efficacy_unit: Some("% >=10% WL".into()),
                baseline_age_mean: Some(dec!(49.4)),
                baseline_female_pct: Some(dec!(74.0)),
                ..Default::default()
            },
        ],
        sae_terms: vec!["Dehydration".into(), "Nausea".into()],
        source: "demo_seed".into(),
        fetched_at: now,
    })?;

    // User-pinned historical control benchmark on VK-2735 for Curated Control Stress Test
    store.insert_curated_control_benchmark(&CuratedControlBenchmark {
        id: ControlBenchmarkId::new(),
        program_id: vk2735.id,
        label: "SURMOUNT-1 Placebo ≥10% WL Benchmark".into(),
        source_citation: "NEJM 2022 / FDA Tirzepatide Label".into(),
        endpoint_name: "≥10% Body Weight Reduction at Week 13".into(),
        timepoint_weeks: Some(dec!(13)),
        line_of_therapy: "1L Obesity".into(),
        control_rate_or_mean: dec!(19.5),
        control_sd: None,
        control_n: 643,
        is_binary_rate: true,
        higher_is_better: true,
        created_at: now,
    })?;

    // 13. Phase 8C Fixtures: MoA Differentiation, PK/PD Coverage, CMC Checklist & OA Literature
    store.upsert_program_moa_attributes(&ProgramMoaAttributes {
        program_id: vk2735.id,
        engineered_fix_for: vec![EngineeredFixTag::PoorPkTrough, EngineeredFixTag::DosingSchedule],
        differentiation_notes: "Dual GLP-1R/GIPR agonist supporting both weekly SC and monthly maintenance / oral bridge.".into(),
        updated_at: now,
    })?;

    let pk_pd = compute_pk_pd_coverage(&ProgramPkPdProfile {
        program_id: vk2735.id,
        cmin_total_ng_ml: Some(dec!(185.0)),
        cmax_total_ng_ml: Some(dec!(420.0)),
        fu_plasma: Some(dec!(0.05)),
        mw_da: Some(dec!(4120)),
        ic50_nm: Some(dec!(0.8)),
        ic90_nm: Some(dec!(1.8)),
        notes: "Phase 2 15 mg QW steady-state trough coverage model.".into(),
        cmin_unbound_nm: None,
        cmin_u_over_ic50: None,
        cmin_u_over_ic90: None,
        peak_trough_ratio: None,
        coverage_tier: Default::default(),
        updated_at: now,
    });
    store.upsert_program_pk_pd_profile(&pk_pd)?;

    let mut cmc_items = default_cmc_checklist_for_modality(vk2735.modality);
    for (idx, item) in cmc_items.iter_mut().enumerate() {
        item.status = match idx {
            0 | 1 => CmcItemStatus::Pass,
            2 | 3 => CmcItemStatus::InProgress,
            _ => CmcItemStatus::Unknown,
        };
    }
    let (readiness_score_pct, readiness_tier) = score_cmc_checklist(&cmc_items);
    store.upsert_program_cmc_checklist(&ProgramCmcChecklist {
        program_id: vk2735.id,
        modality: vk2735.modality,
        readiness_score_pct,
        readiness_tier,
        items: cmc_items,
        updated_at: now,
    })?;

    store.upsert_literature_paper(&LiteraturePaper {
        id: LiteraturePaperId::new(),
        external_key: "PMC:PMC11204567".into(),
        asset_id: Some(vktx.id()),
        program_id: Some(vk2735.id),
        target_id: Some(glp1r.id),
        nct_id: Some(venture_trial.nct_id.clone()),
        pmid: Some("39104218".into()),
        pmcid: Some("PMC11204567".into()),
        doi: Some("10.1056/NEJMoa2400123".into()),
        source: PublicationSource::Pmc,
        title: "Dual GLP-1R/GIPR Peptide Agonism in Obesity: Randomized Dose-Ranging Pharmacokinetics and Weight-Loss Efficacy".into(),
        authors: "Lian B, Tran M, et al.".into(),
        journal: Some("Journal of Clinical Endocrinology & Metabolism".into()),
        pub_year: Some(today.year()),
        published_date: Some(today - Duration::days(75)),
        abstract_text: Some(
            "Methods: In this randomized, double-blind, placebo-controlled Phase 2 trial (N=176), participants were randomized 1:1:1:1:1 across weekly subcutaneous doses. Sample size provided 90% power to detect a 7% placebo-adjusted body weight difference at Week 13 (two-sided alpha=0.05). Steady-state trough pharmacokinetic exposure (Cmin) exceeded unbound GLP-1R EC90 across the 10 mg and 15 mg cohorts."
                .into(),
        ),
        cited_by_count: 14,
        is_open_access: true,
        is_preprint: false,
        url: Some("https://europepmc.org/article/PMC/PMC11204567".into()),
        query_tag: Some("GLP1R".into()),
        preclinical_rigor: None,
        created_at: now,
        updated_at: now,
    })?;

    // 14. 7-Rule Biotech Investment Scorecard Demo Overrides (VKTX)
    store.upsert_scorecard_override(&ScorecardRuleOverride {
        asset_id: vktx.id(),
        rule_key: ScorecardRuleKey::Rule2AcquirerValue,
        status_override: Some(RuleStatus::Pass),
        rationale: "Unpartnered dual GLP-1/GIP oral + subQ franchise attractive to big-pharma cardiometabolic acquirers.".into(),
        named_competitors: None,
        cross_moa_note: None,
        acquirer_fit_note: Some("Pfizer / Roche / AstraZeneca obesity pipeline bolt-on".into()),
        competing_p23_trial_count: None,
        updated_at: now,
    })?;
    store.upsert_scorecard_override(&ScorecardRuleOverride {
        asset_id: vktx.id(),
        rule_key: ScorecardRuleKey::Rule6MinimalCompetition,
        status_override: None,
        rationale: "Crowded incretin space but differentiated oral GI tolerability & subQ maintenance durability.".into(),
        named_competitors: Some("LLY orforglipron, NVO oral semaglutide, GPCR GSBR-1290".into()),
        cross_moa_note: Some("Oral GLP-1/GIP dual agonist vs mono-GLP-1 small molecules".into()),
        acquirer_fit_note: None,
        competing_p23_trial_count: Some(4),
        updated_at: now,
    })?;

    // 15. Opportunity Discovery Radar Demo Fixtures (4 High-Signal Feeds)
    let baker_bros = match store.get_tracked_fund_by_cik("0001263508")? {
        Some(existing) => existing,
        None => {
            let f = TrackedFund {
                id: TrackedFundId::new(),
                cik: "0001263508".into(),
                name: "Baker Bros Advisors LP".into(),
                short_name: "Baker Bros".into(),
                category: FundCategory::BiotechSpecialist,
                enabled: true,
                created_at: now,
            };
            store.create_tracked_fund(&f)?;
            f
        }
    };
    let ra_capital = match store.get_tracked_fund_by_cik("0001346824")? {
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
            store.create_tracked_fund(&f)?;
            f
        }
    };

    let cusip_mappings: Vec<CusipTickerMapping> = [
        ("92686J106", "VKTX", "Viking Therapeutics Inc."),
        ("92337R101", "VERA", "Vera Therapeutics Inc."),
        ("86366E106", "GPCR", "Structure Therapeutics Inc."),
    ]
    .into_iter()
    .map(|(cusip, sym, company)| CusipTickerMapping {
        cusip: cusip.into(),
        ticker: Some(sym.into()),
        exchange: Some("NASDAQ".into()),
        figi: None,
        name: Some(company.into()),
        source: "demo".into(),
        updated_at: now,
    })
    .collect();
    store.upsert_cusip_mappings(&cusip_mappings, true)?;
    let cusip_lookup: HashMap<String, CusipTickerMapping> = cusip_mappings
        .into_iter()
        .map(|m| (m.cusip.clone(), m))
        .collect();
    let ticker_to_asset = HashMap::from([
        ("VKTX".to_string(), vktx.id()),
        ("GPCR".to_string(), gpcr.id()),
    ]);

    let q_prior = today - Duration::days(135);
    let q_latest = today - Duration::days(45);

    store.save_fund_13f_filings(
        baker_bros.id,
        &[
            Fetched13fFiling {
                accession_number: "0001263508-26-000101".into(),
                period_of_report: q_prior,
                filing_date: q_prior + Duration::days(40),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![
                    Fetched13fHolding {
                        cusip: "92686J106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Viking Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(900_000),
                        value_usd: dec!(45_000_000),
                    },
                    Fetched13fHolding {
                        cusip: "86366E106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Structure Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(850_000),
                        value_usd: dec!(31_000_000),
                    },
                ],
            },
            Fetched13fFiling {
                accession_number: "0001263508-26-000202".into(),
                period_of_report: q_latest,
                filing_date: q_latest + Duration::days(35),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![
                    Fetched13fHolding {
                        cusip: "92686J106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Viking Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(1_100_000),
                        value_usd: dec!(55_000_000),
                    },
                    Fetched13fHolding {
                        cusip: "86366E106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Structure Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(950_000),
                        value_usd: dec!(31_000_000),
                    },
                    Fetched13fHolding {
                        cusip: "92337R101".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Vera Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(700_000),
                        value_usd: dec!(28_000_000),
                    },
                ],
            },
        ],
        &cusip_lookup,
        &ticker_to_asset,
    )?;

    store.save_fund_13f_filings(
        ra_capital.id,
        &[
            Fetched13fFiling {
                accession_number: "0001346824-26-000101".into(),
                period_of_report: q_prior,
                filing_date: q_prior + Duration::days(40),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![
                    Fetched13fHolding {
                        cusip: "92686J106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Viking Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(750_000),
                        value_usd: dec!(38_000_000),
                    },
                    Fetched13fHolding {
                        cusip: "92337R101".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Vera Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(400_000),
                        value_usd: dec!(16_000_000),
                    },
                ],
            },
            Fetched13fFiling {
                accession_number: "0001346824-26-000202".into(),
                period_of_report: q_latest,
                filing_date: q_latest + Duration::days(35),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![
                    Fetched13fHolding {
                        cusip: "92686J106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Viking Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(850_000),
                        value_usd: dec!(42_000_000),
                    },
                    Fetched13fHolding {
                        cusip: "92337R101".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "Vera Therapeutics Inc.".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(600_000),
                        value_usd: dec!(24_000_000),
                    },
                ],
            },
        ],
        &cusip_lookup,
        &ticker_to_asset,
    )?;

    // Feed 2: Real-time Schedule 13G (>5% stake) on GPCR by RA Capital
    store.upsert_discovery_13dg_batch(&[Discovery13dgFiling {
        accession_number: "0001346824-26-000912".into(),
        fund_id: ra_capital.id,
        fund_short_name: ra_capital.short_name.clone(),
        form_type: "SC 13G".into(),
        filing_date: today - Duration::days(4),
        subject_company: "Structure Therapeutics Inc.".into(),
        cusip: Some("86366E106".into()),
        ticker: Some("GPCR".into()),
        ownership_pct: Some(dec!(7.4)),
        is_activist: false,
        sec_url: "https://www.sec.gov/Archives/edgar/data/1346824/000134682426000912/sc13g.htm"
            .into(),
        fetched_at: now,
    }])?;

    // Feed 3: Public-sponsor ClinicalTrials.gov inflections (VERA pivotal window + GPCR new P2b)
    store.replace_discovery_trial_inflections(&[
        DiscoveryTrialInflection {
            nct_id: "NCT06412345".into(),
            brief_title: "ORIGIN-3: Phase 3 Randomized Study of Atacicept in IgA Nephropathy"
                .into(),
            sponsor_name: "Vera Therapeutics Inc.".into(),
            ticker: Some("VERA".into()),
            phase: "PHASE3".into(),
            overall_status: "ACTIVE_NOT_RECRUITING".into(),
            inflection_kind: TrialInflectionKind::PivotalWindow3To12m,
            conditions: vec!["IgA Nephropathy".into()],
            interventions: vec!["Atacicept".into()],
            enrollment: Some(376),
            start_date: Some(today - Duration::days(420)),
            primary_completion_date: Some(today + Duration::days(180)),
            allocation: Some("RANDOMIZED".into()),
            fetched_at: now,
        },
        DiscoveryTrialInflection {
            nct_id: "NCT06598765".into(),
            brief_title: "ACCESS-2: Randomized Phase 2b Trial of Oral GLP-1 Agonist GSBR-1290"
                .into(),
            sponsor_name: "Structure Therapeutics Inc.".into(),
            ticker: Some("GPCR".into()),
            phase: "PHASE2".into(),
            overall_status: "RECRUITING".into(),
            inflection_kind: TrialInflectionKind::NewRandomizedP2b3,
            conditions: vec!["Obesity".into()],
            interventions: vec!["GSBR-1290".into()],
            enrollment: Some(210),
            start_date: Some(today - Duration::days(42)),
            primary_completion_date: Some(today + Duration::days(460)),
            allocation: Some("RANDOMIZED".into()),
            fetched_at: now,
        },
    ])?;

    // Feed 4: GPCR 90-day dislocation (-34.0% vs SyntheticMarketDataProvider spot) with healthy runway & 0 distress
    let gpcr_spot = SyntheticMarketDataProvider::base_price("GPCR");
    let gpcr_90d_ago = (gpcr_spot / dec!(0.66)).round_dp(2);
    let mut gpcr_prices = BTreeMap::new();
    gpcr_prices.insert(today - Duration::days(90), gpcr_90d_ago);
    gpcr_prices.insert(
        today - Duration::days(60),
        (gpcr_90d_ago * dec!(1.05)).round_dp(2),
    );
    gpcr_prices.insert(
        today - Duration::days(30),
        (gpcr_spot * dec!(1.12)).round_dp(2),
    );
    gpcr_prices.insert(today, gpcr_spot);
    store.upsert_daily_prices(
        gpcr.market_symbol(),
        &gpcr_prices,
        today - Duration::days(90),
        today,
        now,
    )?;

    Ok(DemoSummary {
        portfolio_id: portfolio.id(),
        assets: assets.len(),
        transactions: txs.len(),
        programs: programs.len(),
        trials: 2,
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

        assert_eq!(summary.assets, 5);
        assert_eq!(summary.transactions, 5);
        assert_eq!(summary.programs, 5);
        assert_eq!(summary.trials, 2);
        assert_eq!(summary.readouts, 1);
        assert_eq!(summary.catalysts, 4);

        let assets = store.list_assets().unwrap();
        assert_eq!(assets.len(), 5);

        let vktx = assets
            .iter()
            .find(|a| a.ticker().as_str() == "VKTX")
            .unwrap();
        let programs = store.list_drug_programs(vktx.id()).unwrap();
        assert_eq!(programs.len(), 2);

        let vk2735 = programs.iter().find(|p| p.name == "VK-2735").unwrap();
        let trials = store.list_clinical_trials(vktx.id()).unwrap();
        assert_eq!(trials.len(), 2);
        let venture = trials.iter().find(|t| t.nct_id == "NCT06068946").unwrap();
        let readouts = store.list_trial_readouts(venture.id).unwrap();
        assert_eq!(readouts.len(), 1);

        // Verify Phase 8A/8B/8C demo fixtures are seeded
        assert_eq!(
            store
                .list_sec_filings(vktx.id(), None, Some(10))
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            store
                .list_sec_filing_document_metas(vktx.id())
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            store
                .list_catalyst_rubrics_for_asset(vktx.id())
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.list_biological_targets().unwrap().len(), 4);
        assert!(
            store
                .get_trial_safety_profile(venture.id)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            store
                .list_curated_control_benchmarks(vk2735.id)
                .unwrap()
                .len(),
            1
        );
        assert!(
            store
                .get_program_moa_attributes(vk2735.id)
                .unwrap()
                .is_some()
        );
        assert!(
            store
                .get_program_pk_pd_profile(vk2735.id)
                .unwrap()
                .is_some()
        );
        assert!(
            store
                .get_program_cmc_checklist(vk2735.id)
                .unwrap()
                .is_some()
        );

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

        // Verify Opportunity Discovery Radar fixtures cover all 4 feeds and exclude held VKTX from Feed 1.
        let radar = crate::app::server::build_discovery_radar_from_store(
            &store,
            Utc::now().date_naive(),
            None,
            false,
        )
        .unwrap();
        assert!(radar.counts.conviction_cluster >= 1);
        assert!(radar.counts.schedule_13dg >= 1);
        assert!(radar.counts.trial_inflection >= 1);
        assert!(radar.counts.specialist_dislocation >= 1);
        assert!(
            !radar
                .candidates
                .iter()
                .any(|c| c.ticker.as_deref() == Some("VKTX") && c.conviction_cluster.is_some())
        );
        assert!(
            radar
                .candidates
                .iter()
                .any(|c| c.ticker.as_deref() == Some("VERA") && c.conviction_cluster.is_some())
        );
        assert!(
            radar
                .candidates
                .iter()
                .any(|c| c.ticker.as_deref() == Some("GPCR") && c.dislocation.is_some())
        );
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
        assert_eq!(init1.store.list_assets().unwrap().len(), 5);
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
        assert_eq!(init2.store.list_assets().unwrap().len(), 6);
        drop(init2);

        // Re-opening with --reset wipes edits and re-seeds cleanly to 5 assets.
        let init3 = open_demo_store(Some(&db_path), true).unwrap();
        assert!(init3.seeded.is_some());
        assert_eq!(init3.store.list_assets().unwrap().len(), 5);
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
