//! Shared `#[cfg(test)]` fixture builders for `src/engine/` unit tests.

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use rust_decimal::Decimal;

use crate::domain::alerts::AssetDossier;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::clinical_evidence::FdaDrugLabel;
use crate::domain::funds::{FundCategory, TrackedFund};
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, ClinicalTrialSearchHit,
    DatePrecision, DrugModality, DrugProgram, ProgramStage, TrialArmGroup, TrialOutcome,
    TrialProtocolDetails,
};
use crate::domain::target_biology::TargetBiologyProfile;
use crate::ids::{AssetId, CatalystId, ClinicalTrialId, DrugProgramId, FdaLabelId, TrackedFundId};

pub fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
}

pub fn utc(y: i32, m: u32, d: u32, h: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap()
}

pub fn asset(sym: &str) -> Asset {
    asset_ccy(sym, Currency::Usd)
}

pub fn asset_ccy(sym: &str, ccy: Currency) -> Asset {
    Asset::new(
        Ticker::new(sym),
        format!("{sym} Therapeutics"),
        "NASDAQ",
        ccy,
        AssetType::Stock,
    )
}

pub fn program(asset_id: AssetId, name: &str, stage: ProgramStage) -> DrugProgram {
    let now = Utc::now();
    DrugProgram {
        id: DrugProgramId::new(),
        asset_id,
        name: name.into(),
        modality: DrugModality::SmallMolecule,
        mechanism_of_action: String::new(),
        indication: String::new(),
        therapeutic_area: None,
        stage,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: None,
        probability_of_success: None,
        ownership_pct: Some(Decimal::from(100)),
        peak_sales_multiple: None,
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    }
}

pub fn arm(label: &str, arm_type: &str) -> TrialArmGroup {
    TrialArmGroup {
        label: label.into(),
        arm_type: Some(arm_type.into()),
        ..Default::default()
    }
}

pub fn outcome(measure: &str, tf: &str) -> TrialOutcome {
    TrialOutcome {
        measure: measure.into(),
        time_frame: (!tf.is_empty()).then(|| tf.into()),
        description: None,
    }
}

pub fn trial(asset_id: AssetId, nct: &str, phase: &str, status: &str) -> ClinicalTrial {
    let now = Utc::now();
    ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id,
        program_id: None,
        nct_id: nct.into(),
        brief_title: format!("{phase} Study"),
        phase: phase.into(),
        overall_status: status.into(),
        conditions: Vec::new(),
        interventions: Vec::new(),
        enrollment: None,
        primary_completion_date: None,
        primary_completion_precision: None,
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "clinicaltrials_gov".into(),
        external_id: Some(nct.into()),
        last_synced_at: Some(now),
        notes: String::new(),
        created_at: now,
        updated_at: now,
    }
}

pub fn trial_hit(nct: &str, phase: &str, status: &str) -> ClinicalTrialSearchHit {
    ClinicalTrialSearchHit {
        nct_id: nct.into(),
        brief_title: format!("{phase} Study"),
        sponsor: "Sponsor Inc.".into(),
        phase: phase.into(),
        overall_status: status.into(),
        conditions: Vec::new(),
        interventions: Vec::new(),
        enrollment: None,
        primary_completion_date: None,
        primary_completion_precision: None,
        completion_date: None,
        protocol: None,
    }
}

pub fn catalyst(asset_id: AssetId, title: &str, date: NaiveDate) -> Catalyst {
    let now = Utc::now();
    Catalyst {
        id: CatalystId::new(),
        asset_id,
        program_id: None,
        trial_id: None,
        title: title.into(),
        catalyst_type: CatalystType::Phase3Readout,
        date_precision: DatePrecision::Exact,
        target_date: date,
        date_label: date.to_string(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    }
}

pub fn tracked_fund(name: &str, category: FundCategory) -> TrackedFund {
    TrackedFund {
        id: TrackedFundId::new(),
        cik: "0001234567".into(),
        name: name.into(),
        short_name: name.into(),
        category,
        enabled: true,
        created_at: Utc::now(),
    }
}

pub fn fda_label(asset_id: AssetId, program_id: DrugProgramId, brand: &str) -> FdaDrugLabel {
    let now = Utc::now();
    FdaDrugLabel {
        id: FdaLabelId::new(),
        program_id,
        asset_id,
        set_id: "set-1".into(),
        brand_name: brand.into(),
        generic_name: brand.to_ascii_lowercase(),
        manufacturer: None,
        application_number: None,
        pharm_class: Vec::new(),
        route: Vec::new(),
        indications_and_usage: None,
        boxed_warning: None,
        has_boxed_warning: false,
        warnings_and_cautions: None,
        adverse_reactions_summary: None,
        clinical_pharmacology: None,
        clinical_studies: None,
        dosage_and_administration: None,
        effective_time: None,
        is_soc_benchmark: false,
        notes: String::new(),
        fetched_at: now,
        created_at: now,
        updated_at: now,
    }
}

pub fn target_profile(symbol: &str) -> TargetBiologyProfile {
    TargetBiologyProfile {
        ensembl_id: format!("ENSG_{symbol}"),
        approved_symbol: symbol.into(),
        approved_name: format!("{symbol} protein"),
        biotype: None,
        uniprot_id: None,
        function_descriptions: Vec::new(),
        pathways: Vec::new(),
        associated_diseases: Vec::new(),
        tractability: Vec::new(),
        baseline_expressions: Vec::new(),
        safety_liabilities: Vec::new(),
        subcellular_locations: Vec::new(),
        genetic_constraint: None,
        depmap_essentiality: Vec::new(),
        interactions: Vec::new(),
        known_drugs: Vec::new(),
        fetched_at: Utc::now(),
    }
}

pub fn proto_randomized(primary: &str, arms: Vec<TrialArmGroup>) -> TrialProtocolDetails {
    TrialProtocolDetails {
        allocation: Some("RANDOMIZED".into()),
        intervention_model: Some("PARALLEL".into()),
        masking: Some("DOUBLE".into()),
        arm_groups: arms,
        primary_outcomes: vec![outcome(primary, "Up to 24 weeks")],
        ..Default::default()
    }
}

pub fn base_dossier(asset: Asset, generated_at: DateTime<Utc>) -> AssetDossier {
    AssetDossier {
        generated_at,
        asset,
        sec_cik: None,
        ir_rss_url: None,
        market: None,
        thesis: None,
        notes: Vec::new(),
        analyst_ratings: Vec::new(),
        biotech_financials: None,
        runway: None,
        programs: Vec::new(),
        pipeline_valuation: None,
        trials: Vec::new(),
        catalysts: Vec::new(),
        fund_ownership: None,
        filings: Vec::new(),
        press_releases: Vec::new(),
        targets: Vec::new(),
        literature: Vec::new(),
        readouts: Vec::new(),
        translational_assessments: Vec::new(),
        fda_labels: Vec::new(),
        catalyst_rubrics: Vec::new(),
        operational_convergence: Vec::new(),
    }
}
