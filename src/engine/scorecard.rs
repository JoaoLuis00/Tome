//! Automated 7-Rule Biotech Investment Scorecard evaluation engine.
//!
//! Pure, deterministic, zero-I/O, and strictly `Decimal`-based.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::app::storage::CompetitiveMatrixSet;
use crate::domain::asset::Asset;
use crate::domain::catalyst_valuation::FinancingTrapFlag;
use crate::domain::clinical_evidence::TrialReadout;
use crate::domain::commercial_ip::{CommercialModel, IpExclusivityProfile};
use crate::domain::conviction::{CausalFactorKey, ConvictionTreeResponse};
use crate::domain::funds::{FundCategory, FundPositionAction, PutCall, TickerFundOwnershipSummary};
use crate::domain::research::{
    BiotechFinancials, Catalyst, CatalystImpact, CatalystOutcome, DrugModality, DrugProgram,
    IpoStatus, ProgramStage, RunwayStatus, RunwaySummary, SecFiling,
};
use crate::domain::scorecard::{
    InvestmentScorecard, RuleStatus, ScorecardRuleKey, ScorecardRuleOverride, ScorecardRuleResult,
};
use crate::ids::DrugProgramId;
use crate::market_data::{AssetFundamentals, QuoteSummary};

/// All cached research inputs required to evaluate the 7-Rule Biotech Scorecard.
pub struct ScorecardInputs<'a> {
    pub asset: &'a Asset,
    pub today: NaiveDate,
    pub evaluated_at: DateTime<Utc>,
    pub quote: Option<&'a QuoteSummary>,
    pub fundamentals: Option<&'a AssetFundamentals>,
    pub financials: Option<&'a BiotechFinancials>,
    pub runway: Option<&'a RunwaySummary>,
    pub programs: &'a [DrugProgram],
    pub catalysts: &'a [Catalyst],
    pub filings: &'a [SecFiling],
    pub readouts: &'a [TrialReadout],
    pub competitive_matrices: &'a [CompetitiveMatrixSet],
    pub commercial_models: &'a HashMap<DrugProgramId, CommercialModel>,
    pub ip_profiles: &'a HashMap<DrugProgramId, IpExclusivityProfile>,
    pub lead_conviction: Option<&'a ConvictionTreeResponse>,
    pub fund_ownership: Option<&'a TickerFundOwnershipSummary>,
    pub enterprise_value_usd: Option<Decimal>,
    pub up_down_skew: Option<Decimal>,
    pub financing_flags: &'a [FinancingTrapFlag],
    pub landscape_p23_competitor_count: Option<usize>,
    pub overrides: &'a HashMap<ScorecardRuleKey, ScorecardRuleOverride>,
    pub ipo_status: Option<&'a IpoStatus>,
}

/// Evaluates all 7 biotech investment rules deterministically and applies any
/// manual overrides/rationales persisted by the user.
pub fn evaluate_investment_scorecard(inputs: &ScorecardInputs<'_>) -> InvestmentScorecard {
    let lead_prog = select_lead_program(inputs.programs);
    let max_peak_sales_usd = compute_max_peak_sales(inputs.programs, inputs.commercial_models);

    let rules = vec![
        eval_rule_1(inputs, lead_prog),
        eval_rule_2(inputs),
        eval_rule_3(inputs),
        eval_rule_4(inputs),
        eval_rule_5(inputs, lead_prog, max_peak_sales_usd),
        eval_rule_6(inputs, lead_prog),
        eval_rule_7(inputs, max_peak_sales_usd),
    ];

    let mut pass_count = 0usize;
    let mut watch_count = 0usize;
    let mut fail_count = 0usize;
    let mut needs_data_count = 0usize;

    for r in &rules {
        match r.effective_status {
            RuleStatus::Pass => pass_count += 1,
            RuleStatus::Watch => watch_count += 1,
            RuleStatus::Fail => fail_count += 1,
            RuleStatus::NeedsData => needs_data_count += 1,
        }
    }

    let evaluated_count = pass_count + watch_count + fail_count;
    let overall_score_pct = if evaluated_count > 0 {
        let weighted = Decimal::from(pass_count * 2 + watch_count);
        let denom = Decimal::from(evaluated_count * 2);
        Some(((weighted / denom) * dec!(100)).round_dp(1))
    } else {
        None
    };

    let overall_grade = if evaluated_count < 3 {
        "—".to_string()
    } else if let Some(score) = overall_score_pct {
        if score >= dec!(80) {
            "A".to_string()
        } else if score >= dec!(65) {
            "B".to_string()
        } else if score >= dec!(50) {
            "C".to_string()
        } else if score >= dec!(35) {
            "D".to_string()
        } else {
            "F".to_string()
        }
    } else {
        "—".to_string()
    };

    let summary_verdict = if evaluated_count < 3 {
        format!(
            "Insufficient data ({evaluated_count}/7 rules evaluated) — sync filings, XBRL, 13F, and pipeline models"
        )
    } else if fail_count >= 2 {
        format!(
            "Elevated risk: {fail_count} fail(s), {pass_count} pass(es) across {evaluated_count} evaluated rules"
        )
    } else if pass_count >= 4 && fail_count == 0 {
        format!("Strong setup: {pass_count}/7 passing, {watch_count} watch, 0 fails")
    } else {
        format!(
            "{pass_count} pass, {watch_count} watch, {fail_count} fail ({needs_data_count} needs data)"
        )
    };

    InvestmentScorecard {
        asset_id: inputs.asset.id(),
        ticker: inputs.asset.ticker().as_str().to_string(),
        evaluated_at: inputs.evaluated_at,
        rules,
        pass_count,
        watch_count,
        fail_count,
        needs_data_count,
        evaluated_count,
        overall_score_pct,
        overall_grade,
        summary_verdict,
        ipo_status: inputs.ipo_status.cloned(),
    }
}

use crate::engine::math::select_lead_program;

fn compute_max_peak_sales(
    programs: &[DrugProgram],
    commercial_models: &HashMap<DrugProgramId, CommercialModel>,
) -> Option<Decimal> {
    let mut best: Option<Decimal> = None;
    for p in programs {
        if p.stage == ProgramStage::Discontinued {
            continue;
        }
        if let Some(ps) = p.peak_sales_usd.filter(|v| *v > Decimal::ZERO) {
            best = Some(best.map_or(ps, |cur| cur.max(ps)));
        }
        if let Some(cm) = commercial_models.get(&p.id)
            && cm.peak_sales_usd > Decimal::ZERO
        {
            best = Some(best.map_or(cm.peak_sales_usd, |cur| cur.max(cm.peak_sales_usd)));
        }
    }
    best
}

fn apply_override(
    key: ScorecardRuleKey,
    auto_status: RuleStatus,
    mut evidence: String,
    flags: Vec<String>,
    ov: Option<&ScorecardRuleOverride>,
) -> ScorecardRuleResult {
    let effective_status = ov.and_then(|o| o.status_override).unwrap_or(auto_status);
    let is_overridden = ov.and_then(|o| o.status_override).is_some();

    if let Some(o) = ov {
        let mut extra_notes = Vec::new();
        if let Some(nc) = o
            .named_competitors
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            extra_notes.push(format!("Competitors: {}", nc.trim()));
        }
        if let Some(cm) = o.cross_moa_note.as_deref().filter(|s| !s.trim().is_empty()) {
            extra_notes.push(format!("Cross-MoA: {}", cm.trim()));
        }
        if let Some(af) = o
            .acquirer_fit_note
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            extra_notes.push(format!("Acquirer fit: {}", af.trim()));
        }
        if !o.rationale.trim().is_empty() {
            extra_notes.push(format!("Note: {}", o.rationale.trim()));
        }
        if !extra_notes.is_empty() {
            if evidence.is_empty() {
                evidence = extra_notes.join(" · ");
            } else {
                evidence = format!("{evidence} · {}", extra_notes.join(" · "));
            }
        }
    }

    ScorecardRuleResult {
        rule_key: key,
        rule_number: key.number(),
        title: key.title().to_string(),
        automation: key.automation(),
        auto_status,
        effective_status,
        is_overridden,
        evidence,
        flags,
        manual_override: ov.cloned(),
    }
}

fn eval_rule_1(
    inputs: &ScorecardInputs<'_>,
    lead_prog: Option<&DrugProgram>,
) -> ScorecardRuleResult {
    let key = ScorecardRuleKey::Rule1Dominance;
    let ov = inputs.overrides.get(&key);

    let h_drug = inputs.lead_conviction.and_then(|ct| {
        ct.factors
            .iter()
            .find(|f| f.factor_key == CausalFactorKey::HDrug)
            .map(|f| f.probability)
    });
    let h_trial = inputs.lead_conviction.and_then(|ct| {
        ct.factors
            .iter()
            .find(|f| f.factor_key == CausalFactorKey::HTrial)
            .map(|f| f.probability)
    });

    let lead_readouts: Vec<&TrialReadout> = inputs
        .readouts
        .iter()
        .filter(|r| lead_prog.is_none_or(|lp| r.program_id.is_none_or(|pid| pid == lp.id)))
        .collect();
    let met_count = lead_readouts
        .iter()
        .filter(|r| r.primary_endpoint_met == Some(true))
        .count();
    let missed_count = lead_readouts
        .iter()
        .filter(|r| r.primary_endpoint_met == Some(false))
        .count();

    let matching_matrices = find_matching_matrices(inputs, lead_prog);
    let mut parts = Vec::new();
    let mut flags = Vec::new();

    if let Some(lp) = lead_prog {
        parts.push(format!("Lead: {} ({})", lp.name, lp.stage.as_str()));
    }
    if let (Some(hd), Some(ht)) = (h_drug, h_trial) {
        parts.push(format!(
            "H_drug {}% · H_trial {}%",
            (hd * dec!(100)).round_dp(0),
            (ht * dec!(100)).round_dp(0)
        ));
    }
    if met_count > 0 || missed_count > 0 {
        parts.push(format!("Readouts: {met_count} met / {missed_count} missed"));
    }
    if !matching_matrices.is_empty() {
        let rival_entries: usize = matching_matrices
            .iter()
            .map(|m| m.entries.len().saturating_sub(1))
            .sum();
        parts.push(format!(
            "{} competitive matrix set(s) ({rival_entries} rivals)",
            matching_matrices.len()
        ));
    }

    let auto_status = if missed_count > 0 && met_count == 0 {
        flags.push("LEAD_READOUT_MISSED".to_string());
        RuleStatus::Fail
    } else if let Some(hd) = h_drug
        && hd < dec!(0.40)
    {
        flags.push("WEAK_H_DRUG".to_string());
        RuleStatus::Fail
    } else if met_count > 0 && missed_count == 0 && h_drug.is_none_or(|hd| hd >= dec!(0.60)) {
        RuleStatus::Pass
    } else if let (Some(hd), Some(ht)) = (h_drug, h_trial) {
        if hd >= dec!(0.70) && ht >= dec!(0.65) {
            RuleStatus::Pass
        } else {
            RuleStatus::Watch
        }
    } else if !matching_matrices.is_empty() {
        RuleStatus::Watch
    } else {
        RuleStatus::NeedsData
    };

    let evidence = if parts.is_empty() {
        "No conviction tree, trial readout, or competitive matrix data cached yet".to_string()
    } else {
        parts.join(" · ")
    };

    apply_override(key, auto_status, evidence, flags, ov)
}

fn eval_rule_2(inputs: &ScorecardInputs<'_>) -> ScorecardRuleResult {
    let key = ScorecardRuleKey::Rule2AcquirerValue;
    let ov = inputs.overrides.get(&key);

    let active_programs: Vec<&DrugProgram> = inputs
        .programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
        .collect();
    let partners: Vec<&str> = active_programs
        .iter()
        .filter_map(|p| {
            p.partner_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .collect();

    let mut loe_years: BTreeSet<i32> = BTreeSet::new();
    for p in &active_programs {
        if let Some(ip) = inputs.ip_profiles.get(&p.id) {
            for dt in [
                ip.latest_composition_expiry,
                ip.fda_exclusivity_end,
                ip.earliest_patent_expiry,
            ]
            .into_iter()
            .flatten()
            {
                loe_years.insert(chrono::Datelike::year(&dt));
            }
        }
        if let Some(cm) = inputs.commercial_models.get(&p.id) {
            loe_years.insert(cm.loe_year);
        }
    }

    let mut parts = Vec::new();
    let mut flags = Vec::new();
    if active_programs.len() >= 2 {
        parts.push(format!(
            "Platform ({} active programs)",
            active_programs.len()
        ));
        flags.push("PLATFORM_OPTIONALITY".to_string());
    } else if active_programs.len() == 1 {
        parts.push(format!("Single-asset ({})", active_programs[0].name));
    } else {
        parts.push("No active programs logged".to_string());
    }

    if !partners.is_empty() {
        parts.push(format!("Partnered: {}", partners.join(", ")));
    } else if !active_programs.is_empty() {
        parts.push("Unpartnered (100% strategic optionality)".to_string());
    }

    if let Some(max_loe) = loe_years.iter().next_back() {
        parts.push(format!("LOE horizon {max_loe}"));
    }

    if ov.and_then(|o| o.status_override).is_none() {
        parts.push("Needs manual acquirer-fit review".to_string());
    }

    apply_override(key, RuleStatus::NeedsData, parts.join(" · "), flags, ov)
}

fn eval_rule_3(inputs: &ScorecardInputs<'_>) -> ScorecardRuleResult {
    let key = ScorecardRuleKey::Rule3SpecialistFunds;
    let ov = inputs.overrides.get(&key);

    let Some(ownership) = inputs.fund_ownership else {
        return apply_override(
            key,
            RuleStatus::NeedsData,
            "No 13F specialist fund holdings cached — sync Funds 13F".to_string(),
            Vec::new(),
            ov,
        );
    };

    let spec_rows: Vec<_> = ownership
        .rows
        .iter()
        .filter(|r| r.fund_category == FundCategory::BiotechSpecialist)
        .collect();

    if spec_rows.is_empty() {
        return apply_override(
            key,
            RuleStatus::NeedsData,
            "Zero tracked biotech-specialist 13F rows for this ticker".to_string(),
            Vec::new(),
            ov,
        );
    }

    let is_ipo_debut_quarter = inputs.ipo_status.is_some_and(|s| s.is_ipo_debut_quarter);

    let mut active_holders = 0usize;
    let mut new_count = 0usize;
    let mut added_only_count = 0usize;
    let mut trimmed_count = 0usize;
    let mut exited_count = 0usize;
    let mut put_holders = 0usize;
    let mut max_weight = Decimal::ZERO;
    let mut total_pct_so = Decimal::ZERO;
    let mut has_pct_so = false;

    for r in &spec_rows {
        if r.put_call == PutCall::Put {
            if r.shares > Decimal::ZERO && r.action != FundPositionAction::Exited {
                put_holders += 1;
            }
            continue;
        }
        if r.put_call == PutCall::Equity {
            if r.action == FundPositionAction::Exited {
                exited_count += 1;
                continue;
            }
            if r.shares > Decimal::ZERO {
                active_holders += 1;
                if r.portfolio_weight_pct > max_weight {
                    max_weight = r.portfolio_weight_pct;
                }
                if let Some(pct) = r.pct_of_shares_outstanding {
                    total_pct_so += pct;
                    has_pct_so = true;
                }
                match r.action {
                    FundPositionAction::New => new_count += 1,
                    FundPositionAction::Added => added_only_count += 1,
                    FundPositionAction::Trimmed => trimmed_count += 1,
                    FundPositionAction::Unchanged | FundPositionAction::Exited => {}
                }
            }
        }
    }

    // In the IPO debut quarter, pre-IPO specialist VCs appear on 13F as `NEW` for the first time;
    // do not misclassify those debut conversions as open-market cluster adds.
    let open_market_adds = if is_ipo_debut_quarter {
        added_only_count
    } else {
        new_count + added_only_count
    };

    let mut flags = Vec::new();
    if put_holders > 0 {
        flags.push("PUT_RED_FLAG".to_string());
    }
    if is_ipo_debut_quarter && new_count > 0 {
        flags.push("RECENT_IPO_13F_DEBUT".to_string());
    }
    if open_market_adds >= 2 {
        flags.push("SPECIALIST_CLUSTER_ADD".to_string());
    }

    let net_flow = open_market_adds as isize - (trimmed_count + exited_count) as isize;
    let auto_status = if (put_holders > 0 && put_holders >= active_holders)
        || (active_holders == 0 && exited_count >= 1)
    {
        RuleStatus::Fail
    } else if (active_holders >= 2 || max_weight >= dec!(2.0) || total_pct_so >= dec!(5.0))
        && put_holders == 0
        && net_flow >= 0
    {
        RuleStatus::Pass
    } else if active_holders >= 1 {
        RuleStatus::Watch
    } else {
        RuleStatus::NeedsData
    };

    let mut parts = vec![format!("{active_holders} specialist holder(s)")];
    if has_pct_so {
        parts.push(format!("{total_pct_so:.1}% of shares"));
    }
    if max_weight > Decimal::ZERO {
        parts.push(format!("max fund wt {max_weight:.1}%"));
    }
    if is_ipo_debut_quarter && new_count > 0 {
        parts.push(format!(
            "IPO debut 13F ({new_count} pre-IPO/IPO position(s), not QoQ adds)"
        ));
    } else {
        parts.push(format!(
            "QoQ +{open_market_adds} / -{trimmed_count} trim / -{exited_count} exit"
        ));
    }
    if put_holders > 0 {
        parts.push(format!("{put_holders} Put position(s) flagged"));
    }

    apply_override(key, auto_status, parts.join(" · "), flags, ov)
}

fn eval_rule_4(inputs: &ScorecardInputs<'_>) -> ScorecardRuleResult {
    let key = ScorecardRuleKey::Rule4CashRunway;
    let ov = inputs.overrides.get(&key);

    let Some(runway) = inputs.runway else {
        return apply_override(
            key,
            RuleStatus::NeedsData,
            "No XBRL cash/burn or pro-forma runway overrides cached".to_string(),
            Vec::new(),
            ov,
        );
    };

    let next_major_cat = inputs
        .catalysts
        .iter()
        .filter(|c| {
            c.outcome == CatalystOutcome::Upcoming
                && c.target_date >= inputs.today
                && matches!(c.impact, CatalystImpact::Binary | CatalystImpact::High)
        })
        .min_by_key(|c| c.target_date);

    let shelf_cutoff = inputs.today - chrono::Duration::days(365);
    let recent_shelf = inputs.filings.iter().any(|f| {
        f.filing_date >= shelf_cutoff
            && matches!(
                f.form_type.trim().to_ascii_uppercase().as_str(),
                "S-3" | "S-3ASR" | "424B5" | "F-3" | "F-3ASR"
            )
    });
    let has_funding_cliff = inputs
        .financing_flags
        .contains(&FinancingTrapFlag::PreCatalystDilutionCliff);

    let is_recent_ipo = inputs.ipo_status.is_some_and(|s| s.is_recent_ipo);
    let ipo_date = inputs.ipo_status.and_then(|s| s.ipo_date);
    let has_post_ipo_follow_on = ipo_date.is_some_and(|d| {
        inputs.filings.iter().any(|f| {
            f.filing_date > d + chrono::Duration::days(30)
                && matches!(
                    f.form_type.trim().to_ascii_uppercase().as_str(),
                    "S-3" | "S-3ASR" | "424B5" | "424B4" | "F-3" | "F-3ASR"
                )
        })
    });

    let mut flags = Vec::new();
    if recent_shelf {
        flags.push("SHELF_ACTIVE".to_string());
    }
    if has_funding_cliff {
        flags.push("FUNDING_CLIFF".to_string());
    }
    let mut ipo_conversion_note: Option<String> = None;
    if let Some(d1) = runway.dilution_1y_pct
        && d1 >= dec!(25)
    {
        if is_recent_ipo && !has_post_ipo_follow_on {
            flags.push("IPO_SHARE_CONVERSION".to_string());
            let date_suffix = ipo_date.map(|d| format!(" (IPO {d})")).unwrap_or_default();
            ipo_conversion_note = Some(format!(
                "1Y share jump (+{d1:.0}%) reflects IPO preferred-to-common conversion{date_suffix}"
            ));
        } else {
            flags.push("HIGH_DILUTION_1Y".to_string());
        }
    }

    let mut parts = Vec::new();
    if runway.status == RunwayStatus::CashFlowPositive {
        parts.push("Cash-flow positive".to_string());
        if let Some(cash) = runway.total_cash {
            parts.push(format!("Cash {}", fmt_usd_compact(cash)));
        }
        if let Some(note) = ipo_conversion_note {
            parts.push(note);
        }
        return apply_override(key, RuleStatus::Pass, parts.join(" · "), flags, ov);
    }

    let Some(months) = runway.runway_months else {
        if let Some(note) = ipo_conversion_note {
            parts.push(note);
        }
        return apply_override(
            key,
            RuleStatus::NeedsData,
            if parts.is_empty() {
                "Runway unknown (missing cash or quarterly burn)".to_string()
            } else {
                format!(
                    "Runway unknown (missing cash or quarterly burn) · {}",
                    parts.join(" · ")
                )
            },
            flags,
            ov,
        );
    };

    parts.push(format!("{months}m runway"));
    if let Some(cash_out) = runway.cash_out_date {
        parts.push(format!("cash-out {cash_out}"));
    }
    if let Some(note) = ipo_conversion_note {
        parts.push(note);
    }

    let headroom_months = match (runway.cash_out_date, next_major_cat) {
        (Some(cash_out), Some(cat)) => {
            let days = (cash_out - cat.target_date).num_days();
            let hm = (Decimal::from(days) / dec!(30.44)).round_dp(1);
            parts.push(format!(
                "vs {} ({}): {:+.1}m headroom",
                cat.title, cat.target_date, hm
            ));
            Some(hm)
        }
        _ => None,
    };

    if let Some(debt) = runway.total_debt
        && debt > Decimal::ZERO
    {
        parts.push(format!("Debt {}", fmt_usd_compact(debt)));
    }
    if let Some(d1) = runway.dilution_1y_pct {
        parts.push(format!("1Y dil {d1:+}%"));
    }

    let auto_status = if months < dec!(12)
        || has_funding_cliff
        || headroom_months.is_some_and(|hm| hm < Decimal::ZERO)
    {
        RuleStatus::Fail
    } else if months >= dec!(18) && headroom_months.is_none_or(|hm| hm >= dec!(6)) {
        RuleStatus::Pass
    } else {
        RuleStatus::Watch
    };

    apply_override(key, auto_status, parts.join(" · "), flags, ov)
}

fn eval_rule_5(
    inputs: &ScorecardInputs<'_>,
    lead_prog: Option<&DrugProgram>,
    max_peak_sales_usd: Option<Decimal>,
) -> ScorecardRuleResult {
    let key = ScorecardRuleKey::Rule5TamOver1b;
    let ov = inputs.overrides.get(&key);

    let mut flags = Vec::new();
    let mut parts = Vec::new();

    if let Some(lp) = lead_prog {
        let ira_flag = match lp.modality {
            DrugModality::SmallMolecule | DrugModality::Peptide | DrugModality::Degrader => {
                Some(("IRA_9YR_SMALL_MOLECULE", "IRA 9Y small-molecule cap"))
            }
            DrugModality::Antibody
            | DrugModality::Bispecific
            | DrugModality::Adc
            | DrugModality::GeneTherapy
            | DrugModality::GeneEditing
            | DrugModality::CellTherapy
            | DrugModality::Mrna
            | DrugModality::Rnai
            | DrugModality::Aso
            | DrugModality::Radioligand => {
                Some(("IRA_13YR_BIOLOGIC", "IRA 13Y biologic exclusivity"))
            }
            DrugModality::Other => None,
        };
        if let Some((code, label)) = ira_flag {
            flags.push(code.to_string());
            parts.push(label.to_string());
        }
    }

    let auto_status = match max_peak_sales_usd {
        Some(ps) => {
            parts.insert(0, format!("Lead peak sales {}", fmt_usd_compact(ps)));
            if ps >= dec!(1_000_000_000) {
                RuleStatus::Pass
            } else if ps >= dec!(500_000_000) {
                RuleStatus::Watch
            } else {
                RuleStatus::Fail
            }
        }
        None => {
            parts.insert(
                0,
                "No peak sales / commercial model entered on active programs".to_string(),
            );
            RuleStatus::NeedsData
        }
    };

    apply_override(key, auto_status, parts.join(" · "), flags, ov)
}

fn eval_rule_6(
    inputs: &ScorecardInputs<'_>,
    lead_prog: Option<&DrugProgram>,
) -> ScorecardRuleResult {
    let key = ScorecardRuleKey::Rule6MinimalCompetition;
    let ov = inputs.overrides.get(&key);

    let competing_count = inputs
        .landscape_p23_competitor_count
        .or_else(|| ov.and_then(|o| o.competing_p23_trial_count.map(|c| c as usize)));

    let matching_matrices = find_matching_matrices(inputs, lead_prog);
    let matrix_rivals: usize = matching_matrices
        .iter()
        .map(|m| m.entries.len().saturating_sub(1))
        .sum();

    let mut parts = Vec::new();
    let mut flags = Vec::new();

    if let Some(count) = competing_count {
        parts.push(format!(
            "{count} active Phase 2/3 competing trials (CT.gov)"
        ));
    }
    if matrix_rivals > 0 {
        parts.push(format!("{matrix_rivals} rival(s) in Competitive Matrix"));
    }

    let auto_status = if let Some(count) = competing_count {
        if count <= 3 {
            RuleStatus::Pass
        } else if count <= 8 {
            RuleStatus::Watch
        } else {
            flags.push("CROWDED_FIELD".to_string());
            RuleStatus::Fail
        }
    } else if matrix_rivals > 0 {
        if matrix_rivals <= 3 {
            RuleStatus::Pass
        } else if matrix_rivals <= 8 {
            RuleStatus::Watch
        } else {
            flags.push("CROWDED_FIELD".to_string());
            RuleStatus::Fail
        }
    } else {
        parts.push("Sync Competition (CT.gov) or enter competing trial count".to_string());
        RuleStatus::NeedsData
    };

    apply_override(key, auto_status, parts.join(" · "), flags, ov)
}

fn eval_rule_7(
    inputs: &ScorecardInputs<'_>,
    max_peak_sales_usd: Option<Decimal>,
) -> ScorecardRuleResult {
    let key = ScorecardRuleKey::Rule7ValuationAsymmetry;
    let ov = inputs.overrides.get(&key);

    let price = inputs.quote.map(|q| q.price).filter(|p| *p > Decimal::ZERO);
    let pt_upside_pct = match (
        price,
        inputs
            .fundamentals
            .and_then(|f| f.target_mean)
            .filter(|t| *t > Decimal::ZERO),
    ) {
        (Some(px), Some(mean)) => Some((((mean - px) / px) * dec!(100)).round_dp(1)),
        _ => None,
    };

    let range_52w_pos_pct = match (
        price,
        inputs.quote.and_then(|q| q.fifty_two_week_low),
        inputs.quote.and_then(|q| q.fifty_two_week_high),
    ) {
        (Some(px), Some(lo), Some(hi)) if hi > lo => {
            Some((((px - lo) / (hi - lo)) * dec!(100)).round_dp(0))
        }
        _ => None,
    };

    let ev_to_peak = match (inputs.enterprise_value_usd, max_peak_sales_usd) {
        (Some(ev), Some(ps)) if ps > Decimal::ZERO => Some((ev / ps).round_dp(2)),
        _ => None,
    };

    let mut attractive_signals = 0usize;
    let mut stretched_signals = 0usize;
    let mut signal_count = 0usize;
    let mut parts = Vec::new();
    let mut flags = Vec::new();

    if let Some(ev) = inputs.enterprise_value_usd {
        parts.push(format!("EV {}", fmt_usd_compact(ev)));
        if ev <= Decimal::ZERO {
            signal_count += 1;
            attractive_signals += 1;
            flags.push("NEGATIVE_EV".to_string());
        }
    }
    if let Some(up) = pt_upside_pct {
        signal_count += 1;
        parts.push(format!("PT upside {up:+}%"));
        if up >= dec!(35) {
            attractive_signals += 1;
        } else if up < dec!(10) {
            stretched_signals += 1;
        }
    }
    if let Some(pos) = range_52w_pos_pct {
        signal_count += 1;
        parts.push(format!("52w pos {pos}%"));
        if pos <= dec!(45) {
            attractive_signals += 1;
        } else if pos >= dec!(90) {
            stretched_signals += 1;
        }
    }
    if let Some(mult) = ev_to_peak {
        parts.push(format!("EV/Peak {mult}x"));
        // Avoid double-counting NEGATIVE_EV as a second independent attractive signal.
        if inputs
            .enterprise_value_usd
            .is_some_and(|ev| ev > Decimal::ZERO)
        {
            signal_count += 1;
            if mult <= dec!(1.5) {
                attractive_signals += 1;
            } else if mult > dec!(4.0) {
                stretched_signals += 1;
            }
        }
    }
    if let Some(skew) = inputs.up_down_skew {
        signal_count += 1;
        parts.push(format!("Catalyst skew {skew:.2}x"));
        if skew >= dec!(1.8) {
            attractive_signals += 1;
        } else if skew < dec!(0.8) {
            stretched_signals += 1;
        }
    }

    let auto_status = if signal_count == 0 {
        parts.push("Sync quote & fundamentals to evaluate valuation asymmetry".to_string());
        RuleStatus::NeedsData
    } else if stretched_signals >= 2
        || (ev_to_peak.is_some_and(|m| m > dec!(4.0))
            && pt_upside_pct.is_some_and(|u| u < dec!(10)))
        || inputs.up_down_skew.is_some_and(|s| s < dec!(0.8))
    {
        RuleStatus::Fail
    } else if attractive_signals >= 2 && stretched_signals == 0 {
        RuleStatus::Pass
    } else {
        RuleStatus::Watch
    };

    apply_override(key, auto_status, parts.join(" · "), flags, ov)
}

fn find_matching_matrices<'a>(
    inputs: &'a ScorecardInputs<'_>,
    lead_prog: Option<&DrugProgram>,
) -> Vec<&'a CompetitiveMatrixSet> {
    let ticker = inputs.asset.ticker().as_str().trim().to_ascii_uppercase();
    let ind_lower = lead_prog
        .map(|p| p.indication.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let moa_lower = lead_prog
        .map(|p| p.mechanism_of_action.trim().to_ascii_lowercase())
        .unwrap_or_default();

    inputs
        .competitive_matrices
        .iter()
        .filter(|m| {
            let entry_match = m
                .entries
                .iter()
                .any(|e| e.sponsor.trim().eq_ignore_ascii_case(&ticker));
            let topic = m.target_or_indication.trim().to_ascii_lowercase();
            let topic_match = !topic.is_empty()
                && ((!ind_lower.is_empty()
                    && (ind_lower.contains(&topic) || topic.contains(&ind_lower)))
                    || (!moa_lower.is_empty()
                        && (moa_lower.contains(&topic) || topic.contains(&moa_lower))));
            entry_match || topic_match
        })
        .collect()
}

fn fmt_usd_compact(v: Decimal) -> String {
    let abs = v.abs();
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if abs >= dec!(1_000_000_000) {
        format!("{sign}${:.2}B", (abs / dec!(1_000_000_000)).round_dp(2))
    } else if abs >= dec!(1_000_000) {
        format!("{sign}${:.1}M", (abs / dec!(1_000_000)).round_dp(1))
    } else if abs >= dec!(1_000) {
        format!("{sign}${:.1}K", (abs / dec!(1_000)).round_dp(1))
    } else {
        format!("{sign}${abs}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::conviction::CausalFactorNode;
    use crate::domain::funds::TickerFundOwnershipRow;
    use crate::domain::research::{CatalystType, RunwayTier};
    use crate::engine::test_fixtures::{asset as mk_asset, catalyst, program, ymd};
    use crate::ids::{AssetId, MoaHypothesisId, TrackedFundId};

    fn base_program(asset_id: AssetId) -> DrugProgram {
        DrugProgram {
            modality: DrugModality::Peptide,
            mechanism_of_action: "GLP-1/GIP".into(),
            indication: "Obesity".into(),
            peak_sales_usd: Some(dec!(3_500_000_000)),
            probability_of_success: Some(dec!(45)),
            ..program(asset_id, "VK2735", ProgramStage::Phase2)
        }
    }

    #[test]
    fn evaluates_all_7_rules_put_red_flag_ira_and_override() {
        let today = ymd(2026, 12, 15);
        let now = Utc::now();
        let asset = mk_asset("VKTX");
        let prog = base_program(asset.id());

        let node = |factor_key, label: &str, p: Decimal, pct: Decimal| CausalFactorNode {
            factor_key,
            label: label.into(),
            probability: p,
            probability_pct: pct,
            evidence_delta_log_odds: Decimal::ZERO,
            bottleneck_rnpv_sensitivity: Decimal::ZERO,
            is_top_bottleneck: false,
            is_shared_biology: false,
            evidence_notes: vec![],
        };
        let conviction = ConvictionTreeResponse {
            program_id: prog.id,
            hypothesis_id: MoaHypothesisId::new(),
            composite_pos_pct: dec!(42),
            evidence_pos_pct: dec!(45),
            manual_pos_pct: None,
            top_bottleneck: CausalFactorKey::HReg,
            top_bottleneck_summary: "CMC".into(),
            factors: vec![
                node(CausalFactorKey::HDrug, "Drug", dec!(0.75), dec!(75)),
                node(CausalFactorKey::HTrial, "Trial", dec!(0.70), dec!(70)),
            ],
            recent_updates: vec![],
        };

        let row = |name: &str, put_call, shares, val, wt, pct_so, delta, delta_pct, action| {
            TickerFundOwnershipRow {
                fund_id: TrackedFundId::new(),
                fund_name: name.into(),
                fund_short_name: name.into(),
                fund_category: FundCategory::BiotechSpecialist,
                period_of_report: today,
                filing_date: today,
                cusip: "92686J106".into(),
                put_call,
                shares,
                value_usd: val,
                portfolio_weight_pct: wt,
                pct_of_shares_outstanding: pct_so,
                share_delta: delta,
                share_delta_pct: delta_pct,
                action,
            }
        };
        let ownership = TickerFundOwnershipSummary {
            holders_count: 1,
            added_or_new_count: 0,
            trimmed_or_exited_count: 0,
            total_tracked_shares: dec!(1000000),
            total_tracked_value_usd: dec!(50000000),
            total_pct_of_shares_outstanding: Some(dec!(3.2)),
            ipo_status: None,
            rows: vec![
                row(
                    "RA Capital",
                    PutCall::Equity,
                    dec!(1000000),
                    dec!(50000000),
                    dec!(4.0),
                    Some(dec!(3.2)),
                    dec!(100000),
                    Some(dec!(11)),
                    FundPositionAction::Added,
                ),
                row(
                    "Bear Biotech Fund",
                    PutCall::Put,
                    dec!(500000),
                    dec!(25000000),
                    dec!(2.0),
                    None,
                    dec!(500000),
                    None,
                    FundPositionAction::New,
                ),
            ],
        };

        let runway = RunwaySummary {
            reporting_currency: "USD".into(),
            total_cash: Some(dec!(900_000_000)),
            cash_is_override: false,
            total_debt: Some(Decimal::ZERO),
            debt_is_override: false,
            net_cash: Some(dec!(900_000_000)),
            effective_quarterly_burn: Some(dec!(40_000_000)),
            burn_is_override: false,
            monthly_burn: Some(dec!(13_333_333)),
            runway_months: Some(dec!(67.5)),
            reported_runway_months: Some(dec!(67.5)),
            anchor_date: Some(today),
            elapsed_months: Some(Decimal::ZERO),
            cash_out_date: Some(ymd(2032, 7, 1)),
            status: RunwayStatus::Burning,
            tier: RunwayTier::Healthy,
            dilution_1y_pct: Some(dec!(5.0)),
            dilution_3y_pct: Some(dec!(18.0)),
            rd_expense_ttm: None,
            shares_outstanding: Some(dec!(110_000_000)),
            period_end_date: Some(today),
            ..RunwaySummary::default()
        };
        let cat = Catalyst {
            program_id: Some(prog.id),
            catalyst_type: CatalystType::Phase3Readout,
            ..catalyst(asset.id(), "Phase 3 Readout", ymd(2027, 6, 1))
        };
        let mut quote = QuoteSummary::from_price("VKTX", dec!(40), now);
        quote.fifty_two_week_low = Some(dec!(30));
        quote.fifty_two_week_high = Some(dec!(80));
        let mut fund = AssetFundamentals::empty("VKTX", now);
        fund.target_mean = Some(dec!(95));

        let overrides = HashMap::from([(
            ScorecardRuleKey::Rule2AcquirerValue,
            ScorecardRuleOverride {
                asset_id: asset.id(),
                rule_key: ScorecardRuleKey::Rule2AcquirerValue,
                status_override: Some(RuleStatus::Pass),
                rationale: "Fits big-pharma cardiometabolic bolt-on".into(),
                named_competitors: None,
                cross_moa_note: None,
                acquirer_fit_note: Some("LLY / NVO / PFE adjacency".into()),
                competing_p23_trial_count: None,
                updated_at: now,
            },
        )]);

        let sc = evaluate_investment_scorecard(&ScorecardInputs {
            asset: &asset,
            today,
            evaluated_at: now,
            quote: Some(&quote),
            fundamentals: Some(&fund),
            financials: None,
            runway: Some(&runway),
            programs: &[prog],
            catalysts: &[cat],
            filings: &[],
            readouts: &[],
            competitive_matrices: &[],
            commercial_models: &HashMap::new(),
            ip_profiles: &HashMap::new(),
            lead_conviction: Some(&conviction),
            fund_ownership: Some(&ownership),
            enterprise_value_usd: Some(dec!(3_500_000_000)),
            up_down_skew: Some(dec!(2.4)),
            financing_flags: &[],
            landscape_p23_competitor_count: Some(3),
            overrides: &overrides,
            ipo_status: None,
        });

        assert_eq!(sc.rules.len(), 7);
        assert_eq!(sc.rules[0].effective_status, RuleStatus::Pass);
        assert_eq!(sc.rules[1].auto_status, RuleStatus::NeedsData);
        assert_eq!(sc.rules[1].effective_status, RuleStatus::Pass);
        assert!(sc.rules[1].is_overridden);
        assert_eq!(sc.rules[2].effective_status, RuleStatus::Fail);
        assert!(sc.rules[2].flags.contains(&"PUT_RED_FLAG".to_string()));
        assert_eq!(sc.rules[3].effective_status, RuleStatus::Pass);
        assert_eq!(sc.rules[4].effective_status, RuleStatus::Pass);
        assert!(
            sc.rules[4]
                .flags
                .contains(&"IRA_9YR_SMALL_MOLECULE".to_string())
        );
        assert_eq!(sc.rules[5].effective_status, RuleStatus::Pass);
        assert_eq!(sc.rules[6].effective_status, RuleStatus::Pass);
        assert_eq!(
            (sc.pass_count, sc.fail_count, sc.overall_grade.as_str()),
            (6, 1, "A")
        );
    }

    #[test]
    fn rule_7_negative_ev_not_double_counted_and_empty_positive_ev_needs_data() {
        let now = Utc::now();
        let today = now.date_naive();
        let asset = mk_asset("NEGEV");
        let prog = base_program(asset.id());
        let (empty_cm, empty_ip, overrides) = (HashMap::new(), HashMap::new(), HashMap::new());
        let base_in = |programs, ev| ScorecardInputs {
            asset: &asset,
            today,
            evaluated_at: now,
            quote: None,
            fundamentals: None,
            financials: None,
            runway: None,
            programs,
            catalysts: &[],
            filings: &[],
            readouts: &[],
            competitive_matrices: &[],
            commercial_models: &empty_cm,
            ip_profiles: &empty_ip,
            lead_conviction: None,
            fund_ownership: None,
            enterprise_value_usd: Some(ev),
            up_down_skew: None,
            financing_flags: &[],
            landscape_p23_competitor_count: None,
            overrides: &overrides,
            ipo_status: None,
        };
        assert_eq!(
            evaluate_investment_scorecard(&base_in(std::slice::from_ref(&prog), dec!(-50_000_000)))
                .rules[6]
                .auto_status,
            RuleStatus::Watch
        );
        assert_eq!(
            evaluate_investment_scorecard(&base_in(&[], dec!(200_000_000))).rules[6].auto_status,
            RuleStatus::NeedsData
        );
        assert_eq!(fmt_usd_compact(dec!(-500)), "-$500");
    }

    #[test]
    fn recent_ipo_qualifies_rule3_debut_13f_and_rule4_share_conversion_but_flags_post_ipo_offering()
    {
        use crate::domain::funds::TickerFundOwnershipRow;
        use crate::domain::research::{FilingCategory, IpoConfidence, IpoSignalSource};
        use crate::ids::TrackedFundId;

        let now = Utc::now();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let ipo_date = chrono::NaiveDate::from_ymd_opt(2026, 9, 20).unwrap();
        let q3 = chrono::NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
        let asset = mk_asset("ADRX");
        let (empty_cm, empty_ip, overrides) = (HashMap::new(), HashMap::new(), HashMap::new());

        let mk_row = |short: &str| TickerFundOwnershipRow {
            fund_id: TrackedFundId::new(),
            fund_name: short.into(),
            fund_short_name: short.into(),
            fund_category: FundCategory::BiotechSpecialist,
            period_of_report: q3,
            filing_date: chrono::NaiveDate::from_ymd_opt(2026, 11, 14).unwrap(),
            cusip: "000000001".into(),
            put_call: PutCall::Equity,
            shares: dec!(1_000_000),
            value_usd: dec!(25_000_000),
            portfolio_weight_pct: dec!(2.5),
            pct_of_shares_outstanding: Some(dec!(4.0)),
            share_delta: dec!(1_000_000),
            share_delta_pct: None,
            action: FundPositionAction::New,
        };

        let ownership = TickerFundOwnershipSummary {
            holders_count: 2,
            added_or_new_count: 2,
            trimmed_or_exited_count: 0,
            total_tracked_shares: dec!(2_000_000),
            total_tracked_value_usd: dec!(50_000_000),
            total_pct_of_shares_outstanding: Some(dec!(8.0)),
            ipo_status: None,
            rows: vec![mk_row("OrbiMed"), mk_row("RA Capital")],
        };

        let runway = RunwaySummary {
            reporting_currency: "USD".into(),
            total_cash: Some(dec!(400_000_000)),
            cash_is_override: false,
            total_debt: Some(Decimal::ZERO),
            debt_is_override: false,
            net_cash: Some(dec!(400_000_000)),
            effective_quarterly_burn: Some(dec!(30_000_000)),
            burn_is_override: false,
            monthly_burn: Some(dec!(10_000_000)),
            runway_months: Some(dec!(36.0)),
            reported_runway_months: Some(dec!(40.0)),
            anchor_date: Some(q3),
            elapsed_months: Some(dec!(4.0)),
            cash_out_date: Some(chrono::NaiveDate::from_ymd_opt(2029, 12, 23).unwrap()),
            tier: crate::domain::research::RunwayTier::Healthy,
            status: RunwayStatus::Burning,
            shares_outstanding: Some(dec!(40_200_000)),
            dilution_1y_pct: Some(dec!(24500.0)),
            dilution_3y_pct: None,
            rd_expense_ttm: None,
            period_end_date: Some(q3),
            ..RunwaySummary::default()
        };

        let ipo_status = IpoStatus {
            ipo_date: Some(ipo_date),
            days_since_ipo: Some(94),
            is_recent_ipo: true,
            is_ipo_debut_quarter: true,
            confidence: IpoConfidence::Confirmed,
            source: IpoSignalSource::SecIpoFiling,
            label: "Recent IPO (2026-09-20)".into(),
        };

        let sc = evaluate_investment_scorecard(&ScorecardInputs {
            asset: &asset,
            today,
            evaluated_at: now,
            quote: None,
            fundamentals: None,
            financials: None,
            runway: Some(&runway),
            programs: &[],
            catalysts: &[],
            filings: &[],
            readouts: &[],
            competitive_matrices: &[],
            commercial_models: &empty_cm,
            ip_profiles: &empty_ip,
            lead_conviction: None,
            fund_ownership: Some(&ownership),
            enterprise_value_usd: None,
            up_down_skew: None,
            financing_flags: &[],
            landscape_p23_competitor_count: None,
            overrides: &overrides,
            ipo_status: Some(&ipo_status),
        });

        // Rule 3: still Pass on specialist backing, but qualifies debut 13F instead of SPECIALIST_CLUSTER_ADD
        assert_eq!(sc.rules[2].auto_status, RuleStatus::Pass);
        assert!(
            !sc.rules[2]
                .flags
                .contains(&"SPECIALIST_CLUSTER_ADD".to_string())
        );
        assert!(
            sc.rules[2]
                .flags
                .contains(&"RECENT_IPO_13F_DEBUT".to_string())
        );
        assert!(sc.rules[2].evidence.contains("IPO debut 13F"));

        // Rule 4: replaces HIGH_DILUTION_1Y with IPO_SHARE_CONVERSION
        assert!(!sc.rules[3].flags.contains(&"HIGH_DILUTION_1Y".to_string()));
        assert!(
            sc.rules[3]
                .flags
                .contains(&"IPO_SHARE_CONVERSION".to_string())
        );
        assert!(
            sc.rules[3]
                .evidence
                .contains("IPO preferred-to-common conversion")
        );

        // If a genuine post-IPO secondary offering (>30d after IPO) is filed, HIGH_DILUTION_1Y fires
        let follow_on = SecFiling {
            asset_id: asset.id(),
            accession_number: "0001-26-0009".into(),
            form_type: "424B4".into(),
            category: FilingCategory::Dilution,
            filing_date: chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(),
            report_date: None,
            primary_document: None,
            description: None,
            sec_url: "https://sec.test".into(),
            source: "sec_edgar".into(),
            items: Vec::new(),
        };
        let sc_post_offering = evaluate_investment_scorecard(&ScorecardInputs {
            asset: &asset,
            today,
            evaluated_at: now,
            quote: None,
            fundamentals: None,
            financials: None,
            runway: Some(&runway),
            programs: &[],
            catalysts: &[],
            filings: &[follow_on],
            readouts: &[],
            competitive_matrices: &[],
            commercial_models: &empty_cm,
            ip_profiles: &empty_ip,
            lead_conviction: None,
            fund_ownership: Some(&ownership),
            enterprise_value_usd: None,
            up_down_skew: None,
            financing_flags: &[],
            landscape_p23_competitor_count: None,
            overrides: &overrides,
            ipo_status: Some(&ipo_status),
        });
        assert!(
            sc_post_offering.rules[3]
                .flags
                .contains(&"HIGH_DILUTION_1Y".to_string())
        );
    }
}
