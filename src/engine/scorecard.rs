//! Automated 7-Rule Biotech Investment Scorecard evaluation engine.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::app::storage::CompetitiveMatrixSet;
use crate::domain::asset::Asset;
use crate::domain::catalyst_valuation::FinancingTrapFlag;
use crate::domain::clinical_evidence::TrialReadout;
use crate::domain::commercial_ip::{CommercialModel, IpExclusivityProfile};
use crate::domain::conviction::{CausalFactorKey, ConvictionTreeResponse};
use crate::domain::funds::{
    FundCategory, FundPositionAction as FPA, PutCall, TickerFundOwnershipSummary,
};
use crate::domain::research::{
    BiotechFinancials, Catalyst, CatalystImpact as CI, CatalystOutcome as CO, DrugModality as DM,
    DrugProgram, IpoStatus, ProgramStage, RunwayStatus, RunwaySummary, SecFiling,
};
use crate::domain::scorecard::{
    InvestmentScorecard,
    RuleStatus::{self, *},
    ScorecardRuleKey::{self, *},
    ScorecardRuleOverride, ScorecardRuleResult,
};
use crate::engine::math::{pick, score_to_grade, select_lead_program};
use crate::ids::DrugProgramId;
use crate::market_data::{AssetFundamentals, QuoteSummary};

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

pub fn evaluate_investment_scorecard(inputs: &ScorecardInputs<'_>) -> InvestmentScorecard {
    let lead_prog = select_lead_program(inputs.programs);
    let max_peak = inputs
        .programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
        .flat_map(|p| {
            [
                p.peak_sales_usd,
                inputs
                    .commercial_models
                    .get(&p.id)
                    .map(|cm| cm.peak_sales_usd),
            ]
        })
        .flatten()
        .filter(|&v| v > Decimal::ZERO)
        .max();

    let rules = vec![
        eval_rule_1(inputs, lead_prog),
        eval_rule_2(inputs),
        eval_rule_3(inputs),
        eval_rule_4(inputs),
        eval_rule_5(inputs, lead_prog, max_peak),
        eval_rule_6(inputs, lead_prog),
        eval_rule_7(inputs, max_peak),
    ];

    let cnt = |st| rules.iter().filter(|r| r.effective_status == st).count();
    let (pass, watch, fail, needs) = (cnt(Pass), cnt(Watch), cnt(Fail), cnt(NeedsData));
    let ec = pass + watch + fail;
    let sc_pct = (ec > 0).then(|| {
        ((Decimal::from(pass * 2 + watch) / Decimal::from(ec * 2)) * dec!(100)).round_dp(1)
    });
    let grade = if ec < 3 {
        "—".into()
    } else {
        sc_pct.map_or_else(|| "—".into(), score_to_grade)
    };
    let verdict = if ec < 3 {
        format!(
            "Insufficient data ({ec}/7 rules evaluated) — sync filings, XBRL, 13F, and pipeline models"
        )
    } else if fail >= 2 {
        format!("Elevated risk: {fail} fail(s), {pass} pass(es) across {ec} evaluated rules")
    } else if pass >= 4 && fail == 0 {
        format!("Strong setup: {pass}/7 passing, {watch} watch, 0 fails")
    } else {
        format!("{pass} pass, {watch} watch, {fail} fail ({needs} needs data)")
    };

    InvestmentScorecard {
        asset_id: inputs.asset.id(),
        ticker: inputs.asset.ticker().as_str().into(),
        evaluated_at: inputs.evaluated_at,
        rules,
        pass_count: pass,
        watch_count: watch,
        fail_count: fail,
        needs_data_count: needs,
        evaluated_count: ec,
        overall_score_pct: sc_pct,
        overall_grade: grade,
        summary_verdict: verdict,
        ipo_status: inputs.ipo_status.cloned(),
    }
}

fn apply_ov(
    key: ScorecardRuleKey,
    auto_st: RuleStatus,
    mut ev: String,
    flags: Vec<String>,
    ov: Option<&ScorecardRuleOverride>,
) -> ScorecardRuleResult {
    let eff = ov.and_then(|o| o.status_override).unwrap_or(auto_st);
    if let Some(o) = ov {
        let mut notes = Vec::new();
        for (lbl, opt) in [
            ("Competitors", o.named_competitors.as_deref()),
            ("Cross-MoA", o.cross_moa_note.as_deref()),
            ("Acquirer fit", o.acquirer_fit_note.as_deref()),
        ] {
            if let Some(v) = opt.map(str::trim).filter(|s| !s.is_empty()) {
                notes.push(format!("{lbl}: {v}"));
            }
        }
        if !o.rationale.trim().is_empty() {
            let r = o.rationale.trim();
            notes.push(format!("Note: {r}"));
        }
        if !notes.is_empty() {
            let j = notes.join(" · ");
            ev = if ev.is_empty() {
                j
            } else {
                format!("{ev} · {j}")
            };
        }
    }
    ScorecardRuleResult {
        rule_key: key,
        rule_number: key.number(),
        title: key.title().into(),
        automation: key.automation(),
        auto_status: auto_st,
        effective_status: eff,
        is_overridden: ov.and_then(|o| o.status_override).is_some(),
        evidence: ev,
        flags,
        manual_override: ov.cloned(),
    }
}

fn eval_rule_1(inputs: &ScorecardInputs<'_>, lp: Option<&DrugProgram>) -> ScorecardRuleResult {
    let fp = |fk| {
        inputs.lead_conviction.and_then(|ct| {
            ct.factors
                .iter()
                .find(|f| f.factor_key == fk)
                .map(|f| f.probability)
        })
    };
    let (h_d, h_t) = (fp(CausalFactorKey::HDrug), fp(CausalFactorKey::HTrial));
    let lr: Vec<_> = inputs
        .readouts
        .iter()
        .filter(|r| lp.is_none_or(|p| r.program_id.is_none_or(|pid| pid == p.id)))
        .collect();
    let (met, miss) = (
        lr.iter()
            .filter(|r| r.primary_endpoint_met == Some(true))
            .count(),
        lr.iter()
            .filter(|r| r.primary_endpoint_met == Some(false))
            .count(),
    );
    let mats = find_matching_matrices(inputs, lp);

    let (mut parts, mut flags) = (Vec::new(), Vec::new());
    if let Some(p) = lp {
        let (nm, st) = (&p.name, p.stage.as_str());
        parts.push(format!("Lead: {nm} ({st})"));
    }
    if let (Some(hd), Some(ht)) = (h_d, h_t) {
        let (hdp, htp) = ((hd * dec!(100)).round_dp(0), (ht * dec!(100)).round_dp(0));
        parts.push(format!("H_drug {hdp}% · H_trial {htp}%"));
    }
    if met > 0 || miss > 0 {
        parts.push(format!("Readouts: {met} met / {miss} missed"));
    }
    if !mats.is_empty() {
        let (ml, rv) = (
            mats.len(),
            mats.iter()
                .map(|m| m.entries.len().saturating_sub(1))
                .sum::<usize>(),
        );
        parts.push(format!("{ml} competitive matrix set(s) ({rv} rivals)"));
    }

    let st = if miss > 0 && met == 0 {
        flags.push("LEAD_READOUT_MISSED".into());
        Fail
    } else if h_d.is_some_and(|hd| hd < dec!(0.40)) {
        flags.push("WEAK_H_DRUG".into());
        Fail
    } else if met > 0 && miss == 0 && h_d.is_none_or(|hd| hd >= dec!(0.60)) {
        Pass
    } else if let (Some(hd), Some(ht)) = (h_d, h_t) {
        pick(hd >= dec!(0.70) && ht >= dec!(0.65), Pass, Watch)
    } else {
        pick(!mats.is_empty(), Watch, NeedsData)
    };
    let ev = if parts.is_empty() {
        "No conviction tree, trial readout, or competitive matrix data cached yet".into()
    } else {
        parts.join(" · ")
    };
    apply_ov(
        Rule1Dominance,
        st,
        ev,
        flags,
        inputs.overrides.get(&Rule1Dominance),
    )
}

fn eval_rule_2(inputs: &ScorecardInputs<'_>) -> ScorecardRuleResult {
    let ov = inputs.overrides.get(&Rule2AcquirerValue);
    let act: Vec<_> = inputs
        .programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
        .collect();
    let partners: Vec<_> = act
        .iter()
        .filter_map(|p| {
            p.partner_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .collect();
    let loe: BTreeSet<i32> = act
        .iter()
        .flat_map(|p| {
            inputs
                .ip_profiles
                .get(&p.id)
                .into_iter()
                .flat_map(|ip| {
                    [
                        ip.latest_composition_expiry,
                        ip.fda_exclusivity_end,
                        ip.earliest_patent_expiry,
                    ]
                    .into_iter()
                    .flatten()
                    .map(|dt| dt.year())
                })
                .chain(inputs.commercial_models.get(&p.id).map(|cm| cm.loe_year))
        })
        .collect();

    let (mut parts, mut flags) = (Vec::new(), Vec::new());
    if act.len() >= 2 {
        let n = act.len();
        parts.push(format!("Platform ({n} active programs)"));
        flags.push("PLATFORM_OPTIONALITY".into());
    } else if act.len() == 1 {
        let nm = &act[0].name;
        parts.push(format!("Single-asset ({nm})"));
    } else {
        parts.push("No active programs logged".into());
    }
    if !partners.is_empty() {
        parts.push(format!("Partnered: {}", partners.join(", ")));
    } else if !act.is_empty() {
        parts.push("Unpartnered (100% strategic optionality)".into());
    }
    if let Some(y) = loe.iter().next_back() {
        parts.push(format!("LOE horizon {y}"));
    }
    if ov.and_then(|o| o.status_override).is_none() {
        parts.push("Needs manual acquirer-fit review".into());
    }
    apply_ov(Rule2AcquirerValue, NeedsData, parts.join(" · "), flags, ov)
}

fn eval_rule_3(inputs: &ScorecardInputs<'_>) -> ScorecardRuleResult {
    let ov = inputs.overrides.get(&Rule3SpecialistFunds);
    let Some(own) = inputs.fund_ownership else {
        return apply_ov(
            Rule3SpecialistFunds,
            NeedsData,
            "No 13F specialist fund holdings cached — sync Funds 13F".into(),
            Vec::new(),
            ov,
        );
    };
    let spec: Vec<_> = own
        .rows
        .iter()
        .filter(|r| r.fund_category == FundCategory::BiotechSpecialist)
        .collect();
    if spec.is_empty() {
        return apply_ov(
            Rule3SpecialistFunds,
            NeedsData,
            "Zero tracked biotech-specialist 13F rows for this ticker".into(),
            Vec::new(),
            ov,
        );
    }
    let debut = inputs.ipo_status.is_some_and(|s| s.is_ipo_debut_quarter);
    let (mut act, mut new_c, mut add_c, mut trim_c, mut exit_c, mut put_c) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut max_wt, mut tot_so, mut has_so) = (Decimal::ZERO, Decimal::ZERO, false);

    for r in spec {
        if r.put_call == PutCall::Put {
            if r.shares > Decimal::ZERO && r.action != FPA::Exited {
                put_c += 1;
            }
        } else if r.put_call == PutCall::Equity {
            if r.action == FPA::Exited {
                exit_c += 1;
                continue;
            }
            if r.shares > Decimal::ZERO {
                act += 1;
                max_wt = max_wt.max(r.portfolio_weight_pct);
                if let Some(p) = r.pct_of_shares_outstanding {
                    tot_so += p;
                    has_so = true;
                }
                match r.action {
                    FPA::New => new_c += 1,
                    FPA::Added => add_c += 1,
                    FPA::Trimmed => trim_c += 1,
                    _ => {}
                }
            }
        }
    }
    let om_a = pick(debut, add_c, new_c + add_c);
    let mut flags = Vec::new();
    if put_c > 0 {
        flags.push("PUT_RED_FLAG".into());
    }
    if debut && new_c > 0 {
        flags.push("RECENT_IPO_13F_DEBUT".into());
    }
    if om_a >= 2 {
        flags.push("SPECIALIST_CLUSTER_ADD".into());
    }

    let net_f = om_a as isize - (trim_c + exit_c) as isize;
    let st = if (put_c > 0 && put_c >= act) || (act == 0 && exit_c >= 1) {
        Fail
    } else if (act >= 2 || max_wt >= dec!(2.0) || tot_so >= dec!(5.0)) && put_c == 0 && net_f >= 0 {
        Pass
    } else {
        pick(act >= 1, Watch, NeedsData)
    };

    let mut parts = vec![format!("{act} specialist holder(s)")];
    if has_so {
        parts.push(format!("{tot_so:.1}% of shares"));
    }
    if max_wt > Decimal::ZERO {
        parts.push(format!("max fund wt {max_wt:.1}%"));
    }
    parts.push(if debut && new_c > 0 {
        format!("IPO debut 13F ({new_c} pre-IPO/IPO position(s), not QoQ adds)")
    } else {
        format!("QoQ +{om_a} / -{trim_c} trim / -{exit_c} exit")
    });
    if put_c > 0 {
        parts.push(format!("{put_c} Put position(s) flagged"));
    }
    apply_ov(Rule3SpecialistFunds, st, parts.join(" · "), flags, ov)
}

fn eval_rule_4(inputs: &ScorecardInputs<'_>) -> ScorecardRuleResult {
    let ov = inputs.overrides.get(&Rule4CashRunway);
    let Some(r) = inputs.runway else {
        return apply_ov(
            Rule4CashRunway,
            NeedsData,
            "No XBRL cash/burn or pro-forma runway overrides cached".into(),
            Vec::new(),
            ov,
        );
    };
    let nxt_c = inputs
        .catalysts
        .iter()
        .filter(|c| {
            c.outcome == CO::Upcoming
                && c.target_date >= inputs.today
                && matches!(c.impact, CI::Binary | CI::High)
        })
        .min_by_key(|c| c.target_date);
    let is_sh = |f: &SecFiling| {
        matches!(
            f.form_type.trim().to_ascii_uppercase().as_str(),
            "S-3" | "S-3ASR" | "424B5" | "F-3" | "F-3ASR"
        )
    };
    let recent_sh = inputs
        .filings
        .iter()
        .any(|f| f.filing_date >= inputs.today - Duration::days(365) && is_sh(f));
    let cliff = inputs
        .financing_flags
        .contains(&FinancingTrapFlag::PreCatalystDilutionCliff);
    let (rec_ipo, ipo_dt) = (
        inputs.ipo_status.is_some_and(|s| s.is_recent_ipo),
        inputs.ipo_status.and_then(|s| s.ipo_date),
    );
    let post_ipo_off = ipo_dt.is_some_and(|d| {
        inputs.filings.iter().any(|f| {
            f.filing_date > d + Duration::days(30)
                && (is_sh(f) || f.form_type.trim().eq_ignore_ascii_case("424B4"))
        })
    });

    let mut flags = Vec::new();
    if recent_sh {
        flags.push("SHELF_ACTIVE".into());
    }
    if cliff {
        flags.push("FUNDING_CLIFF".into());
    }
    let mut ipo_note = None;
    if let Some(d1) = r.dilution_1y_pct.filter(|&d| d >= dec!(25)) {
        if rec_ipo && !post_ipo_off {
            flags.push("IPO_SHARE_CONVERSION".into());
            let dt_s = ipo_dt.map_or_else(String::new, |d| format!(" (IPO {d})"));
            ipo_note = Some(format!(
                "1Y share jump (+{d1:.0}%) reflects IPO preferred-to-common conversion{dt_s}"
            ));
        } else {
            flags.push("HIGH_DILUTION_1Y".into());
        }
    }

    let mut parts = Vec::new();
    if r.status == RunwayStatus::CashFlowPositive {
        parts.push("Cash-flow positive".into());
        if let Some(c) = r.total_cash {
            parts.push(format!("Cash {}", fmt_usd_compact(c)));
        }
        if let Some(n) = ipo_note {
            parts.push(n);
        }
        return apply_ov(Rule4CashRunway, Pass, parts.join(" · "), flags, ov);
    }
    let Some(mo) = r.runway_months else {
        let msg = ipo_note.map_or_else(
            || "Runway unknown (missing cash or quarterly burn)".into(),
            |n| format!("Runway unknown (missing cash or quarterly burn) · {n}"),
        );
        return apply_ov(Rule4CashRunway, NeedsData, msg, flags, ov);
    };
    parts.push(format!("{mo}m runway"));
    if let Some(co) = r.cash_out_date {
        parts.push(format!("cash-out {co}"));
    }
    if let Some(n) = ipo_note {
        parts.push(n);
    }
    let hdm = r.cash_out_date.zip(nxt_c).map(|(co, cat)| {
        let hm = (Decimal::from((co - cat.target_date).num_days()) / dec!(30.44)).round_dp(1);
        let (ct, cd) = (&cat.title, cat.target_date);
        parts.push(format!("vs {ct} ({cd}): {hm:+}m headroom"));
        hm
    });
    if let Some(d) = r.total_debt.filter(|&d| d > Decimal::ZERO) {
        parts.push(format!("Debt {}", fmt_usd_compact(d)));
    }
    if let Some(d1) = r.dilution_1y_pct {
        parts.push(format!("1Y dil {d1:+}%"));
    }
    let st = if mo < dec!(12) || cliff || hdm.is_some_and(|h| h < Decimal::ZERO) {
        Fail
    } else {
        pick(
            mo >= dec!(18) && hdm.is_none_or(|h| h >= dec!(6)),
            Pass,
            Watch,
        )
    };
    apply_ov(Rule4CashRunway, st, parts.join(" · "), flags, ov)
}

fn eval_rule_5(
    inputs: &ScorecardInputs<'_>,
    lp: Option<&DrugProgram>,
    max_peak: Option<Decimal>,
) -> ScorecardRuleResult {
    let (mut flags, mut parts) = (Vec::new(), Vec::new());
    if let Some(p) = lp {
        let ira = match p.modality {
            DM::SmallMolecule | DM::Peptide | DM::Degrader => {
                Some(("IRA_9YR_SMALL_MOLECULE", "IRA 9Y small-molecule cap"))
            }
            DM::Other => None,
            _ => Some(("IRA_13YR_BIOLOGIC", "IRA 13Y biologic exclusivity")),
        };
        if let Some((c, l)) = ira {
            flags.push(c.into());
            parts.push(l.into());
        }
    }
    let st = match max_peak {
        Some(ps) => {
            parts.insert(0, format!("Lead peak sales {}", fmt_usd_compact(ps)));
            if ps >= dec!(1_000_000_000) {
                Pass
            } else {
                pick(ps >= dec!(500_000_000), Watch, Fail)
            }
        }
        None => {
            parts.insert(
                0,
                "No peak sales / commercial model entered on active programs".into(),
            );
            NeedsData
        }
    };
    apply_ov(
        Rule5TamOver1b,
        st,
        parts.join(" · "),
        flags,
        inputs.overrides.get(&Rule5TamOver1b),
    )
}

fn eval_rule_6(inputs: &ScorecardInputs<'_>, lp: Option<&DrugProgram>) -> ScorecardRuleResult {
    let ov = inputs.overrides.get(&Rule6MinimalCompetition);
    let comp_cnt = inputs
        .landscape_p23_competitor_count
        .or_else(|| ov.and_then(|o| o.competing_p23_trial_count.map(|c| c as usize)));
    let rivals: usize = find_matching_matrices(inputs, lp)
        .iter()
        .map(|m| m.entries.len().saturating_sub(1))
        .sum();
    let (mut parts, mut flags) = (Vec::new(), Vec::new());
    if let Some(c) = comp_cnt {
        parts.push(format!("{c} active Phase 2/3 competing trials (CT.gov)"));
    }
    if rivals > 0 {
        parts.push(format!("{rivals} rival(s) in Competitive Matrix"));
    }

    let st = if let Some(c) = comp_cnt.or_else(|| (rivals > 0).then_some(rivals)) {
        if c <= 3 {
            Pass
        } else if c <= 8 {
            Watch
        } else {
            flags.push("CROWDED_FIELD".into());
            Fail
        }
    } else {
        parts.push("Sync Competition (CT.gov) or enter competing trial count".into());
        NeedsData
    };
    apply_ov(Rule6MinimalCompetition, st, parts.join(" · "), flags, ov)
}

fn eval_rule_7(inputs: &ScorecardInputs<'_>, max_peak: Option<Decimal>) -> ScorecardRuleResult {
    let px = inputs.quote.map(|q| q.price).filter(|&p| p > Decimal::ZERO);
    let up_pct = px
        .zip(
            inputs
                .fundamentals
                .and_then(|f| f.target_mean)
                .filter(|&t| t > Decimal::ZERO),
        )
        .map(|(p, m)| (((m - p) / p) * dec!(100)).round_dp(1));
    let pos_52w = match (
        px,
        inputs.quote.and_then(|q| q.fifty_two_week_low),
        inputs.quote.and_then(|q| q.fifty_two_week_high),
    ) {
        (Some(p), Some(lo), Some(hi)) if hi > lo => {
            Some((((p - lo) / (hi - lo)) * dec!(100)).round_dp(0))
        }
        _ => None,
    };
    let ev_pk = inputs
        .enterprise_value_usd
        .zip(max_peak.filter(|&ps| ps > Decimal::ZERO))
        .map(|(ev, ps)| (ev / ps).round_dp(2));

    let (mut attr, mut strch, mut sigs, mut parts, mut flags) =
        (0usize, 0usize, 0usize, Vec::new(), Vec::new());
    if let Some(ev) = inputs.enterprise_value_usd {
        parts.push(format!("EV {}", fmt_usd_compact(ev)));
        if ev <= Decimal::ZERO {
            sigs += 1;
            attr += 1;
            flags.push("NEGATIVE_EV".into());
        }
    }
    if let Some(up) = up_pct {
        sigs += 1;
        parts.push(format!("PT upside {up:+}%"));
        if up >= dec!(35) {
            attr += 1;
        } else if up < dec!(10) {
            strch += 1;
        }
    }
    if let Some(pos) = pos_52w {
        sigs += 1;
        parts.push(format!("52w pos {pos}%"));
        if pos <= dec!(45) {
            attr += 1;
        } else if pos >= dec!(90) {
            strch += 1;
        }
    }
    if let Some(m) = ev_pk {
        parts.push(format!("EV/Peak {m}x"));
        if inputs
            .enterprise_value_usd
            .is_some_and(|ev| ev > Decimal::ZERO)
        {
            sigs += 1;
            if m <= dec!(1.5) {
                attr += 1;
            } else if m > dec!(4.0) {
                strch += 1;
            }
        }
    }
    if let Some(sk) = inputs.up_down_skew {
        sigs += 1;
        parts.push(format!("Catalyst skew {sk:.2}x"));
        if sk >= dec!(1.8) {
            attr += 1;
        } else if sk < dec!(0.8) {
            strch += 1;
        }
    }

    let st = if sigs == 0 {
        parts.push("Sync quote & fundamentals to evaluate valuation asymmetry".into());
        NeedsData
    } else if strch >= 2
        || (ev_pk.is_some_and(|m| m > dec!(4.0)) && up_pct.is_some_and(|u| u < dec!(10)))
        || inputs.up_down_skew.is_some_and(|s| s < dec!(0.8))
    {
        Fail
    } else {
        pick(attr >= 2 && strch == 0, Pass, Watch)
    };
    apply_ov(
        Rule7ValuationAsymmetry,
        st,
        parts.join(" · "),
        flags,
        inputs.overrides.get(&Rule7ValuationAsymmetry),
    )
}

fn find_matching_matrices<'a>(
    inputs: &'a ScorecardInputs<'_>,
    lp: Option<&DrugProgram>,
) -> Vec<&'a CompetitiveMatrixSet> {
    let tk = inputs.asset.ticker().as_str().trim().to_ascii_uppercase();
    let (ind, moa) = lp.map_or((String::new(), String::new()), |p| {
        (
            p.indication.trim().to_ascii_lowercase(),
            p.mechanism_of_action.trim().to_ascii_lowercase(),
        )
    });
    inputs
        .competitive_matrices
        .iter()
        .filter(|m| {
            let top = m.target_or_indication.trim().to_ascii_lowercase();
            m.entries
                .iter()
                .any(|e| e.sponsor.trim().eq_ignore_ascii_case(&tk))
                || (!top.is_empty()
                    && ((!ind.is_empty() && (ind.contains(&top) || top.contains(&ind)))
                        || (!moa.is_empty() && (moa.contains(&top) || top.contains(&moa)))))
        })
        .collect()
}

fn fmt_usd_compact(v: Decimal) -> String {
    let (abs, sg) = (v.abs(), pick(v.is_sign_negative(), "-", ""));
    if abs >= dec!(1_000_000_000) {
        let d = (abs / dec!(1_000_000_000)).round_dp(2);
        format!("{sg}${d:.2}B")
    } else if abs >= dec!(1_000_000) {
        let d = (abs / dec!(1_000_000)).round_dp(1);
        format!("{sg}${d:.1}M")
    } else if abs >= dec!(1_000) {
        let d = (abs / dec!(1_000)).round_dp(1);
        format!("{sg}${d:.1}K")
    } else {
        format!("{sg}${abs}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::conviction::CausalFactorNode;
    use crate::domain::funds::TickerFundOwnershipRow;
    use crate::domain::research::{
        CatalystType, FilingCategory, IpoConfidence, IpoSignalSource, RunwayTier,
    };
    use crate::engine::test_fixtures::{asset as mk_asset, catalyst, program, ymd};
    use crate::ids::{AssetId, MoaHypothesisId, TrackedFundId};

    fn bp(aid: AssetId) -> DrugProgram {
        DrugProgram {
            modality: DM::Peptide,
            mechanism_of_action: "GLP-1/GIP".into(),
            indication: "Obesity".into(),
            peak_sales_usd: Some(dec!(3_500_000_000)),
            probability_of_success: Some(dec!(45)),
            ..program(aid, "VK2735", ProgramStage::Phase2)
        }
    }

    fn frow(
        nm: &str,
        pc: PutCall,
        (sh, val, wt): (Decimal, Decimal, Decimal),
        pct_so: Option<Decimal>,
        (dl, dp): (Decimal, Option<Decimal>),
        act: FPA,
        d: NaiveDate,
    ) -> TickerFundOwnershipRow {
        TickerFundOwnershipRow {
            fund_id: TrackedFundId::new(),
            fund_name: nm.into(),
            fund_short_name: nm.into(),
            fund_category: FundCategory::BiotechSpecialist,
            period_of_report: d,
            filing_date: d,
            cusip: "92686J106".into(),
            put_call: pc,
            shares: sh,
            value_usd: val,
            portfolio_weight_pct: wt,
            pct_of_shares_outstanding: pct_so,
            share_delta: dl,
            share_delta_pct: dp,
            action: act,
        }
    }

    #[test]
    fn evaluates_all_7_rules_put_red_flag_ira_and_override() {
        let (today, now, asset) = (ymd(2026, 12, 15), Utc::now(), mk_asset("VKTX"));
        let prog = bp(asset.id());
        let nd = |fk, lbl: &str, p, pct| CausalFactorNode {
            factor_key: fk,
            label: lbl.into(),
            probability: p,
            probability_pct: pct,
            evidence_delta_log_odds: Decimal::ZERO,
            bottleneck_rnpv_sensitivity: Decimal::ZERO,
            is_top_bottleneck: false,
            is_shared_biology: false,
            evidence_notes: vec![],
        };
        let conv = ConvictionTreeResponse {
            program_id: prog.id,
            hypothesis_id: MoaHypothesisId::new(),
            composite_pos_pct: dec!(42),
            evidence_pos_pct: dec!(45),
            manual_pos_pct: None,
            top_bottleneck: CausalFactorKey::HReg,
            top_bottleneck_summary: "CMC".into(),
            factors: vec![
                nd(CausalFactorKey::HDrug, "Drug", dec!(0.75), dec!(75)),
                nd(CausalFactorKey::HTrial, "Trial", dec!(0.70), dec!(70)),
            ],
            recent_updates: vec![],
        };
        let own = TickerFundOwnershipSummary {
            holders_count: 1,
            added_or_new_count: 0,
            trimmed_or_exited_count: 0,
            total_tracked_shares: dec!(1000000),
            total_tracked_value_usd: dec!(50000000),
            total_pct_of_shares_outstanding: Some(dec!(3.2)),
            ipo_status: None,
            rows: vec![
                frow(
                    "RA Capital",
                    PutCall::Equity,
                    (dec!(1000000), dec!(50000000), dec!(4.0)),
                    Some(dec!(3.2)),
                    (dec!(100000), Some(dec!(11))),
                    FPA::Added,
                    today,
                ),
                frow(
                    "Bear Biotech Fund",
                    PutCall::Put,
                    (dec!(500000), dec!(25000000), dec!(2.0)),
                    None,
                    (dec!(500000), None),
                    FPA::New,
                    today,
                ),
            ],
        };
        let rw = RunwaySummary {
            reporting_currency: "USD".into(),
            total_cash: Some(dec!(900_000_000)),
            total_debt: Some(Decimal::ZERO),
            net_cash: Some(dec!(900_000_000)),
            effective_quarterly_burn: Some(dec!(40_000_000)),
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
            shares_outstanding: Some(dec!(110_000_000)),
            period_end_date: Some(today),
            ..RunwaySummary::default()
        };
        let cat = Catalyst {
            program_id: Some(prog.id),
            catalyst_type: CatalystType::Phase3Readout,
            ..catalyst(asset.id(), "Phase 3 Readout", ymd(2027, 6, 1))
        };
        let mut q = QuoteSummary::from_price("VKTX", dec!(40), now);
        (q.fifty_two_week_low, q.fifty_two_week_high) = (Some(dec!(30)), Some(dec!(80)));
        let mut fd = AssetFundamentals::empty("VKTX", now);
        fd.target_mean = Some(dec!(95));
        let ovs = HashMap::from([(
            Rule2AcquirerValue,
            ScorecardRuleOverride {
                asset_id: asset.id(),
                rule_key: Rule2AcquirerValue,
                status_override: Some(Pass),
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
            quote: Some(&q),
            fundamentals: Some(&fd),
            financials: None,
            runway: Some(&rw),
            programs: &[prog],
            catalysts: &[cat],
            filings: &[],
            readouts: &[],
            competitive_matrices: &[],
            commercial_models: &HashMap::new(),
            ip_profiles: &HashMap::new(),
            lead_conviction: Some(&conv),
            fund_ownership: Some(&own),
            enterprise_value_usd: Some(dec!(3_500_000_000)),
            up_down_skew: Some(dec!(2.4)),
            financing_flags: &[],
            landscape_p23_competitor_count: Some(3),
            overrides: &ovs,
            ipo_status: None,
        });
        assert!(
            sc.rules.len() == 7
                && sc.rules[0].effective_status == Pass
                && sc.rules[1].auto_status == NeedsData
                && sc.rules[1].effective_status == Pass
                && sc.rules[1].is_overridden
                && sc.rules[2].effective_status == Fail
        );
        assert!(
            sc.rules[2].flags.contains(&"PUT_RED_FLAG".into())
                && sc.rules[4].flags.contains(&"IRA_9YR_SMALL_MOLECULE".into())
        );
        assert!(
            sc.rules[3].effective_status == Pass
                && sc.rules[4].effective_status == Pass
                && sc.rules[5].effective_status == Pass
                && sc.rules[6].effective_status == Pass
        );
        assert!(sc.pass_count == 6 && sc.fail_count == 1 && sc.overall_grade == "A");
    }

    #[test]
    fn rule_7_negative_ev_not_double_counted_and_empty_positive_ev_needs_data() {
        let (now, asset) = (Utc::now(), mk_asset("NEGEV"));
        let (prog, cm, ip, ov) = (
            bp(asset.id()),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        );
        let eval_ev = |programs, ev| {
            evaluate_investment_scorecard(&ScorecardInputs {
                asset: &asset,
                today: now.date_naive(),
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
                commercial_models: &cm,
                ip_profiles: &ip,
                lead_conviction: None,
                fund_ownership: None,
                enterprise_value_usd: Some(ev),
                up_down_skew: None,
                financing_flags: &[],
                landscape_p23_competitor_count: None,
                overrides: &ov,
                ipo_status: None,
            })
            .rules[6]
                .auto_status
        };
        assert_eq!(
            eval_ev(std::slice::from_ref(&prog), dec!(-50_000_000)),
            Watch
        );
        assert_eq!(eval_ev(&[], dec!(200_000_000)), NeedsData);
        assert_eq!(fmt_usd_compact(dec!(-500)), "-$500");
    }

    #[test]
    fn recent_ipo_qualifies_rule3_debut_13f_and_rule4_share_conversion_but_flags_post_ipo_offering()
    {
        let (now, today, ipo_date, q3, asset) = (
            Utc::now(),
            ymd(2026, 12, 23),
            ymd(2026, 9, 20),
            ymd(2026, 9, 30),
            mk_asset("ADRX"),
        );
        let (cm, ip, ov) = (HashMap::new(), HashMap::new(), HashMap::new());
        let own = TickerFundOwnershipSummary {
            holders_count: 2,
            added_or_new_count: 2,
            trimmed_or_exited_count: 0,
            total_tracked_shares: dec!(2_000_000),
            total_tracked_value_usd: dec!(50_000_000),
            total_pct_of_shares_outstanding: Some(dec!(8.0)),
            ipo_status: None,
            rows: vec![
                frow(
                    "OrbiMed",
                    PutCall::Equity,
                    (dec!(1_000_000), dec!(25_000_000), dec!(2.5)),
                    Some(dec!(4.0)),
                    (dec!(1_000_000), None),
                    FPA::New,
                    ymd(2026, 11, 14),
                ),
                frow(
                    "RA Capital",
                    PutCall::Equity,
                    (dec!(1_000_000), dec!(25_000_000), dec!(2.5)),
                    Some(dec!(4.0)),
                    (dec!(1_000_000), None),
                    FPA::New,
                    ymd(2026, 11, 14),
                ),
            ],
        };
        let rw = RunwaySummary {
            reporting_currency: "USD".into(),
            total_cash: Some(dec!(400_000_000)),
            total_debt: Some(Decimal::ZERO),
            net_cash: Some(dec!(400_000_000)),
            effective_quarterly_burn: Some(dec!(30_000_000)),
            monthly_burn: Some(dec!(10_000_000)),
            runway_months: Some(dec!(36.0)),
            reported_runway_months: Some(dec!(40.0)),
            anchor_date: Some(q3),
            elapsed_months: Some(dec!(4.0)),
            cash_out_date: Some(ymd(2029, 12, 23)),
            tier: RunwayTier::Healthy,
            status: RunwayStatus::Burning,
            shares_outstanding: Some(dec!(40_200_000)),
            dilution_1y_pct: Some(dec!(24500.0)),
            period_end_date: Some(q3),
            ..RunwaySummary::default()
        };
        let ipo_s = IpoStatus {
            ipo_date: Some(ipo_date),
            days_since_ipo: Some(94),
            is_recent_ipo: true,
            is_ipo_debut_quarter: true,
            confidence: IpoConfidence::Confirmed,
            source: IpoSignalSource::SecIpoFiling,
            label: "Recent IPO (2026-09-20)".into(),
        };
        let run = |filings| {
            evaluate_investment_scorecard(&ScorecardInputs {
                asset: &asset,
                today,
                evaluated_at: now,
                quote: None,
                fundamentals: None,
                financials: None,
                runway: Some(&rw),
                programs: &[],
                catalysts: &[],
                filings,
                readouts: &[],
                competitive_matrices: &[],
                commercial_models: &cm,
                ip_profiles: &ip,
                lead_conviction: None,
                fund_ownership: Some(&own),
                enterprise_value_usd: None,
                up_down_skew: None,
                financing_flags: &[],
                landscape_p23_competitor_count: None,
                overrides: &ov,
                ipo_status: Some(&ipo_s),
            })
        };
        let sc = run(&[]);
        assert!(
            sc.rules[2].auto_status == Pass
                && !sc.rules[2].flags.contains(&"SPECIALIST_CLUSTER_ADD".into())
                && sc.rules[2].flags.contains(&"RECENT_IPO_13F_DEBUT".into())
                && sc.rules[2].evidence.contains("IPO debut 13F")
        );
        assert!(
            !sc.rules[3].flags.contains(&"HIGH_DILUTION_1Y".into())
                && sc.rules[3].flags.contains(&"IPO_SHARE_CONVERSION".into())
                && sc.rules[3]
                    .evidence
                    .contains("IPO preferred-to-common conversion")
        );
        let follow = SecFiling {
            asset_id: asset.id(),
            accession_number: "0001-26-0009".into(),
            form_type: "424B4".into(),
            category: FilingCategory::Dilution,
            filing_date: ymd(2026, 11, 20),
            report_date: None,
            primary_document: None,
            description: None,
            sec_url: "https://sec.test".into(),
            source: "sec_edgar".into(),
            items: Vec::new(),
        };
        assert!(
            run(&[follow]).rules[3]
                .flags
                .contains(&"HIGH_DILUTION_1Y".into())
        );
    }
}
