use std::collections::HashMap;

use chrono::NaiveDate;
use rust_decimal::{Decimal, dec};

use crate::domain::catalyst_valuation::{
    BinaryRiskSettings, CatalystPayoffProfile,
    FinancingTrapFlag::{self, *},
    ImpliedMoaValuation,
    MispricingSignal::{self, *},
    SETTING_FRACTIONAL_KELLY, SETTING_MAX_BINARY_LOSS_PCT, SETTING_POST_MISS_CASH_HAIRCUT_PCT,
};
use crate::domain::clinical_evidence::PosCalibration;
use crate::domain::research::{
    Catalyst, CatalystOutcome::Upcoming, DrugProgram, FilingCategory::Dilution, ProgramStage,
    RunwayStatus::Burning, RunwaySummary, SecFiling, TrialAmendmentKind::PrimaryCompletionChanged,
    TrialRevision,
};
use crate::engine::clinical_evidence::{historical_pos_base_rate, infer_therapeutic_area};
use crate::engine::math::{pick, select_lead_program};
use crate::ids::DrugProgramId;

const D_OWN: Decimal = dec!(100);
const D_MULT: Decimal = dec!(3.5);
const D_PER_M: Decimal = dec!(30.4375);
const Z: Decimal = Decimal::ZERO;

/// Resolve persisted `app_settings` key-value pairs into bounded [`BinaryRiskSettings`].
pub fn parse_binary_risk_settings(settings: &HashMap<String, String>) -> BinaryRiskSettings {
    let mut out = BinaryRiskSettings::default();
    let get = |k| {
        settings
            .get(k)
            .and_then(|s| s.trim().parse::<Decimal>().ok())
    };
    if let Some(v) = get(SETTING_POST_MISS_CASH_HAIRCUT_PCT).filter(|v| (Z..=dec!(100)).contains(v))
    {
        out.post_miss_cash_haircut_pct = v.round_dp(1);
    }
    if let Some(v) = get(SETTING_FRACTIONAL_KELLY).filter(|&v| v > Z && v <= Decimal::ONE) {
        out.fractional_kelly = v.round_dp(2);
    }
    if let Some(v) = get(SETTING_MAX_BINARY_LOSS_PCT).filter(|&v| v > Z && v <= dec!(25)) {
        out.max_binary_loss_pct = v.round_dp(2);
    }
    out
}

/// Validate user-supplied [`BinaryRiskSettings`] before persistence.
pub fn validate_binary_risk_settings(s: &BinaryRiskSettings) -> Result<(), String> {
    if !(Z..=dec!(100)).contains(&s.post_miss_cash_haircut_pct) {
        return Err("post_miss_cash_haircut_pct must be between 0 and 100".into());
    }
    if s.fractional_kelly <= Z || s.fractional_kelly > Decimal::ONE {
        return Err("fractional_kelly must be in (0, 1]".into());
    }
    if s.max_binary_loss_pct <= Z || s.max_binary_loss_pct > dec!(25) {
        return Err("max_binary_loss_pct must be in (0, 25]".into());
    }
    Ok(())
}

/// Sum positive primary-completion slippage days across tracked trial revisions.
pub fn compute_cumulative_slippage_days(revs: &[TrialRevision]) -> i64 {
    revs.iter()
        .flat_map(|r| &r.amendments)
        .filter(|a| a.kind == PrimaryCompletionChanged)
        .filter_map(|a| {
            let (od, nd) = (
                NaiveDate::parse_from_str(a.old_value.as_deref()?.trim(), "%Y-%m-%d").ok()?,
                NaiveDate::parse_from_str(a.new_value.as_deref()?.trim(), "%Y-%m-%d").ok()?,
            );
            Some((nd - od).num_days()).filter(|&d| d > 0)
        })
        .fold(0i64, i64::saturating_add)
}

fn prog_denom(p: &DrugProgram) -> Option<Decimal> {
    let (pk, own, mu) = (
        p.peak_sales_usd.filter(|&v| v > Z)?,
        p.ownership_pct.unwrap_or(D_OWN),
        p.peak_sales_multiple.unwrap_or(D_MULT),
    );
    (own > Z && mu > Z)
        .then(|| pk.checked_mul(own)?.checked_div(dec!(100))?.checked_mul(mu))
        .flatten()
}

fn eff_pos(p: &DrugProgram, cals: &HashMap<DrugProgramId, PosCalibration>) -> Option<Decimal> {
    cals.get(&p.id)
        .map(|c| c.evidence_pos_pct)
        .or(p.probability_of_success)
}

fn rnpv_split(
    progs: &[DrugProgram],
    fid: Option<DrugProgramId>,
    cals: &HashMap<DrugProgramId, PosCalibration>,
) -> (Decimal, Decimal, Option<Decimal>, bool) {
    let (mut cnt, mut tot, mut foc, mut nf) = (0usize, Z, Z, Z);
    for p in progs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
    {
        if let Some(v) = prog_denom(p).and_then(|d| {
            eff_pos(p, cals)
                .filter(|ps| (Z..=dec!(100)).contains(ps))
                .and_then(|ps| d.checked_mul(ps)?.checked_div(dec!(100)))
        }) {
            cnt += 1;
            tot += v;
            if fid == Some(p.id) {
                foc = v;
            } else {
                nf += v;
            }
        }
    }
    let sh = (tot > Z && foc > Z).then(|| (foc * dec!(100) / tot).round_dp(1));
    (foc, nf, sh, cnt >= 2 && sh.is_some_and(|s| s < dec!(65)))
}

fn hit_step_up_pos(p: &DrugProgram, cur: Decimal) -> Decimal {
    use ProgramStage::*;
    if matches!(p.stage, Phase3 | Filed | Approved) {
        return dec!(100);
    }
    let next = match p.stage {
        Preclinical => Phase1,
        Phase1 | Phase1_2 => Phase2,
        Phase2 => Phase3,
        Phase2_3 => Filed,
        _ => Approved,
    };
    let ta = p
        .therapeutic_area
        .unwrap_or_else(|| infer_therapeutic_area(&p.indication));
    historical_pos_base_rate(ta, next)
        .max((cur + dec!(25)).min(dec!(90)))
        .min(dec!(95))
}

fn months_to(today: NaiveDate, target: NaiveDate, slip: i64) -> Decimal {
    (Decimal::from(
        (target - today)
            .num_days()
            .max(0)
            .saturating_add(slip.max(0)),
    ) / D_PER_M)
        .round_dp(2)
}

/// Invert live Enterprise Value against active pipeline peak sales.
#[allow(clippy::too_many_arguments)]
pub fn solve_implied_moa_valuation(
    ev_usd: Option<Decimal>,
    runway: Option<&RunwaySummary>,
    progs: &[DrugProgram],
    cals: &HashMap<DrugProgramId, PosCalibration>,
    cats: &[Catalyst],
    revs: &[TrialRevision],
    today: NaiveDate,
    _settings: &BinaryRiskSettings,
) -> ImpliedMoaValuation {
    let (slip, lead) = (
        compute_cumulative_slippage_days(revs),
        select_lead_program(progs),
    );
    let slip_mo = Decimal::from(slip.max(0)) / D_PER_M;
    let eff_rm = runway.and_then(|r| r.runway_months.map(|m| (m - slip_mo).max(Z).round_dp(1)));
    let next_c = lead
        .and_then(|lp| {
            cats.iter()
                .filter(|c| c.outcome == Upcoming && c.program_id == Some(lp.id))
                .min_by_key(|c| c.target_date)
        })
        .or_else(|| {
            cats.iter()
                .filter(|c| c.outcome == Upcoming)
                .min_by_key(|c| c.target_date)
        });
    let pre_burn = runway
        .filter(|r| r.status == Burning)
        .and_then(|r| r.monthly_burn.filter(|b| *b > Z))
        .zip(next_c)
        .map(|(mb, c)| (mb * months_to(today, c.target_date, slip)).round_dp(2));
    let (_, nl_rnpv, lr_sh, amb) = rnpv_split(progs, lead.map(|l| l.id), cals);
    let ev_pos = lead.and_then(|lp| eff_pos(lp, cals));
    let (bear, base, bull, imp_pk) = if let Some(lp) = lead
        && let (Some(ev), Some(den)) = (ev_usd, prog_denom(lp))
    {
        let ev_l = (ev - nl_rnpv).max(Z);
        let solve = |sc: Decimal| {
            den.checked_mul(sc)
                .filter(|&d| d > Z)
                .map(|sd| ((ev_l * dec!(100)) / sd).clamp(Z, dec!(100)).round_dp(1))
        };
        let ip = ev_pos.filter(|p| *p > Z).and_then(|pos| {
            let f = (pos / dec!(100))
                * (lp.ownership_pct.unwrap_or(D_OWN) / dec!(100))
                * lp.peak_sales_multiple.unwrap_or(D_MULT);
            (f > Z).then(|| (ev_l / f).round_dp(2))
        });
        (
            solve(dec!(0.70)),
            solve(Decimal::ONE),
            solve(dec!(1.30)),
            ip,
        )
    } else {
        (None, None, None, None)
    };

    ImpliedMoaValuation {
        bear_implied_pos_pct: bear,
        base_implied_pos_pct: base,
        bull_implied_pos_pct: bull,
        implied_peak_sales_usd: imp_pk,
        evidence_pos_pct: ev_pos,
        pos_edge_pp: ev_pos.zip(base).map(|(e, i)| (e - i).round_dp(1)),
        lead_rnpv_share_pct: lr_sh,
        multi_asset_ambiguity: amb,
        projected_pre_catalyst_burn_usd: pre_burn,
        effective_runway_months: eff_rm,
        slippage_days_applied: slip,
    }
}

/// Evaluate financing traps for a specific upcoming catalyst.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_catalyst_financing_flags(
    cat: &Catalyst,
    ev_usd: Option<Decimal>,
    runway: Option<&RunwaySummary>,
    filings: &[SecFiling],
    slip: i64,
    amb: bool,
    today: NaiveDate,
) -> Vec<FinancingTrapFlag> {
    let (mut flags, mo_cat) = (Vec::new(), months_to(today, cat.target_date, slip));
    if let Some(r) = runway.filter(|r| r.status == Burning) {
        let buf = pick(slip > 0, dec!(9), dec!(6));
        let shelf = filings
            .iter()
            .any(|f| f.category == Dilution && (today - f.filing_date).num_days() <= 180);
        if r.runway_months
            .is_some_and(|rm| rm < mo_cat + buf || (shelf && rm < dec!(12)))
        {
            flags.push(PreCatalystDilutionCliff);
        }
        if let (Some(ev), Some(nc), Some(mb)) = (ev_usd, r.net_cash, r.monthly_burn)
            && ev <= Z
            && nc > Z
            && mb > Z
            && (mb * mo_cat) > nc * dec!(0.40)
        {
            flags.push(FakeBelowCashMirage);
        }
    }
    if amb {
        flags.push(MultiAssetAttributionAmbiguity);
    }
    flags
}

/// Compute asymmetric Hit / Miss payoff, EV, skew, raw Kelly, and loss-capped max position weight.
#[allow(clippy::too_many_arguments)]
pub fn compute_catalyst_payoff(
    cat: &Catalyst,
    progs: &[DrugProgram],
    cals: &HashMap<DrugProgramId, PosCalibration>,
    mcap_usd: Option<Decimal>,
    ev_usd: Option<Decimal>,
    runway: Option<&RunwaySummary>,
    filings: &[SecFiling],
    revs: &[TrialRevision],
    today: NaiveDate,
    settings: &BinaryRiskSettings,
) -> CatalystPayoffProfile {
    let (slip, t_prog) = (
        compute_cumulative_slippage_days(revs),
        cat.program_id
            .and_then(|id| progs.iter().find(|p| p.id == id))
            .or_else(|| select_lead_program(progs)),
    );
    let (_, nt_rnpv, _, amb) = rnpv_split(progs, t_prog.map(|p| p.id), cals);
    let flags = evaluate_catalyst_financing_flags(cat, ev_usd, runway, filings, slip, amb, today);
    let dil_adj = flags.contains(&PreCatalystDilutionCliff);
    let none_p = |pid, pnm: Option<String>, f| CatalystPayoffProfile {
        catalyst_id: cat.id,
        program_id: pid,
        program_name: pnm,
        hit_ev_usd: None,
        miss_floor_ev_usd: None,
        hit_upside_pct: None,
        miss_downside_pct: None,
        expected_value_pct: None,
        up_down_skew: None,
        raw_kelly_pct: None,
        recommended_max_weight_pct: None,
        dilution_adjusted: dil_adj,
        financing_flags: f,
    };
    let Some(prog) = t_prog else {
        return none_p(cat.program_id, None, flags);
    };
    let low_conf = cals
        .get(&prog.id)
        .is_some_and(|c| c.confidence.eq_ignore_ascii_case("low"));
    let (Some(den), Some(pos), Some(mcap)) = (
        prog_denom(prog),
        eff_pos(prog, cals),
        mcap_usd.filter(|m| *m > Z),
    ) else {
        return none_p(Some(prog.id), Some(prog.name.clone()), flags);
    };

    let mo_cat = months_to(today, cat.target_date, slip);
    let pre_b = runway
        .filter(|r| r.status == Burning)
        .and_then(|r| r.monthly_burn.filter(|b| *b > Z))
        .map_or(Z, |mb| mb * mo_cat);
    let res_c = (runway.and_then(|r| r.net_cash).unwrap_or(Z) - pre_b).max(Z);
    let hit_ev = ((den * hit_step_up_pos(prog, pos) / dec!(100)).round_dp(2) + nt_rnpv).round_dp(2);
    let hit_eq = pick(
        dil_adj,
        ((hit_ev + res_c) * dec!(0.80)).round_dp(2),
        hit_ev + res_c,
    );
    let miss_eq = ((res_c * settings.post_miss_cash_haircut_pct / dec!(100)).round_dp(2) + nt_rnpv)
        .round_dp(2);
    let (hit_up, miss_dn) = (
        (((hit_eq - mcap) * dec!(100)) / mcap).round_dp(1),
        (((mcap - miss_eq) * dec!(100)) / mcap)
            .clamp(Z, dec!(99))
            .round_dp(1),
    );
    let p = (pos / dec!(100)).clamp(Z, Decimal::ONE);
    let q = Decimal::ONE - p;
    let skew = if miss_dn > Z {
        Some((hit_up / miss_dn).round_dp(2))
    } else if hit_up > Z {
        Some(dec!(99.99))
    } else {
        None
    };
    let (rk, rec_w) = if hit_up > Z && miss_dn > Z {
        let rk = (((p / (miss_dn / dec!(100))) - (q / (hit_up / dec!(100)))) * dec!(100))
            .max(Z)
            .round_dp(2);
        let fk = rk * settings.fractional_kelly * pick(low_conf, dec!(0.75), Decimal::ONE);
        let lc = (settings.max_binary_loss_pct * dec!(100) / miss_dn).clamp(Z, dec!(25));
        (rk, fk.min(lc).max(Z).round_dp(2))
    } else if hit_up > Z && miss_dn == Z {
        let r = (dec!(100) * settings.fractional_kelly).min(dec!(25))
            * pick(low_conf, dec!(0.75), Decimal::ONE)
            * pick(dil_adj, dec!(0.75), Decimal::ONE);
        (dec!(100), r.max(Z).round_dp(2))
    } else {
        (Z, Z)
    };

    CatalystPayoffProfile {
        catalyst_id: cat.id,
        program_id: Some(prog.id),
        program_name: Some(prog.name.clone()),
        hit_ev_usd: Some(hit_ev),
        miss_floor_ev_usd: Some(nt_rnpv.round_dp(2)),
        hit_upside_pct: Some(hit_up),
        miss_downside_pct: Some(miss_dn),
        expected_value_pct: Some((p * hit_up - q * miss_dn).round_dp(1)),
        up_down_skew: skew,
        raw_kelly_pct: Some(rk),
        recommended_max_weight_pct: Some(rec_w),
        dilution_adjusted: dil_adj,
        financing_flags: flags,
    }
}

/// Detect actionable mispricing signals combining reverse-implied PoS, financing traps, and 13F backing.
pub fn detect_mispricing_signals(
    ev_usd: Option<Decimal>,
    implied: &ImpliedMoaValuation,
    flags: &[FinancingTrapFlag],
    added_cnt: usize,
    age_days: Option<i64>,
) -> Vec<MispricingSignal> {
    let mut sigs = Vec::new();
    let trap = flags
        .iter()
        .any(|f| matches!(f, FakeBelowCashMirage | PreCatalystDilutionCliff));
    if (ev_usd.is_some_and(|e| e <= Z)
        || implied.base_implied_pos_pct.is_some_and(|i| i <= dec!(10)))
        && implied.evidence_pos_pct.is_some_and(|p| p >= dec!(20))
        && !trap
    {
        sigs.push(FreeOptionMoa);
    }
    if implied.pos_edge_pp.is_some_and(|e| e >= dec!(10))
        && added_cnt >= 2
        && age_days.is_none_or(|a| a <= 135)
    {
        sigs.push(SilentSmartMoneyAccumulation);
    }
    sigs
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::clinical_evidence::TherapeuticArea;
    use crate::domain::research::{
        CatalystType, DatePrecision, DrugModality, RunwayTier, TrialAmendment,
        TrialAmendmentSeverity,
    };
    use crate::engine::test_fixtures::{catalyst, program, ymd};
    use crate::ids::{AssetId, ClinicalTrialId, TrialRevisionId};

    fn prog(aid: AssetId, pk_m: i64, pos: i64, lead: bool) -> DrugProgram {
        DrugProgram {
            modality: DrugModality::Peptide,
            mechanism_of_action: "GLP-1/GIP agonist".into(),
            indication: "Obesity".into(),
            therapeutic_area: Some(TherapeuticArea::Cardiometabolic),
            is_lead: lead,
            peak_sales_usd: Some(Decimal::from(pk_m) * dec!(1_000_000)),
            probability_of_success: Some(Decimal::from(pos)),
            peak_sales_multiple: Some(dec!(4)),
            ..program(aid, pick(lead, "VK2735", "VK2809"), ProgramStage::Phase2)
        }
    }

    fn rw(nc_m: i64, mb_m: i64, mo: Decimal) -> RunwaySummary {
        RunwaySummary {
            reporting_currency: "USD".into(),
            total_cash: Some(Decimal::from(nc_m) * dec!(1_000_000)),
            total_debt: Some(Z),
            net_cash: Some(Decimal::from(nc_m) * dec!(1_000_000)),
            effective_quarterly_burn: Some(Decimal::from(mb_m * 3) * dec!(1_000_000)),
            monthly_burn: Some(Decimal::from(mb_m) * dec!(1_000_000)),
            runway_months: Some(mo),
            reported_runway_months: Some(mo),
            status: Burning,
            tier: RunwayTier::Healthy,
            ..Default::default()
        }
    }

    fn cat(aid: AssetId, pid: DrugProgramId, d: NaiveDate) -> Catalyst {
        Catalyst {
            program_id: Some(pid),
            catalyst_type: CatalystType::Phase2Readout,
            date_precision: DatePrecision::Quarter,
            date_label: "Q4 2026".into(),
            ..catalyst(aid, "Phase 2b readout", d)
        }
    }

    #[test]
    fn implied_pos_solves_bear_base_bull_and_edge() {
        let (aid, p) = (AssetId::new(), prog(AssetId::new(), 1000, 40, true));
        let c = cat(aid, p.id, ymd(2026, 7, 1));
        let v = solve_implied_moa_valuation(
            Some(dec!(1_000_000_000)),
            Some(&rw(500, 20, dec!(25))),
            &[p],
            &HashMap::new(),
            &[c],
            &[],
            ymd(2026, 1, 1),
            &BinaryRiskSettings::default(),
        );
        assert!(
            (
                v.base_implied_pos_pct,
                v.bear_implied_pos_pct,
                v.bull_implied_pos_pct,
                v.pos_edge_pp,
                v.multi_asset_ambiguity
            ) == (
                Some(dec!(25.0)),
                Some(dec!(35.7)),
                Some(dec!(19.2)),
                Some(dec!(15.0)),
                false
            )
        );
    }

    #[test]
    fn negative_ev_below_cash_detects_free_option_vs_mirage() {
        let aid = AssetId::new();
        let (p, today, hl) = (
            prog(aid, 500, 35, true),
            ymd(2026, 1, 1),
            rw(300, 5, dec!(60)),
        );
        let c = cat(aid, p.id, ymd(2026, 12, 1));
        let imp = solve_implied_moa_valuation(
            Some(dec!(-50_000_000)),
            Some(&hl),
            std::slice::from_ref(&p),
            &HashMap::new(),
            std::slice::from_ref(&c),
            &[],
            today,
            &BinaryRiskSettings::default(),
        );
        let fh = evaluate_catalyst_financing_flags(
            &c,
            Some(dec!(-50_000_000)),
            Some(&hl),
            &[],
            0,
            false,
            today,
        );
        let sigs = detect_mispricing_signals(Some(dec!(-50_000_000)), &imp, &fh, 2, Some(45));
        assert!(
            imp.base_implied_pos_pct == Some(dec!(0.0))
                && fh.is_empty()
                && sigs.contains(&FreeOptionMoa)
                && sigs.contains(&SilentSmartMoneyAccumulation)
        );
        let fm = evaluate_catalyst_financing_flags(
            &c,
            Some(dec!(-50_000_000)),
            Some(&rw(250, 15, dec!(16.7))),
            &[],
            0,
            false,
            today,
        );
        assert!(
            fm.contains(&FakeBelowCashMirage)
                && fm.contains(&PreCatalystDilutionCliff)
                && !detect_mispricing_signals(Some(dec!(-50_000_000)), &imp, &fm, 0, None)
                    .contains(&FreeOptionMoa)
        );
    }

    #[test]
    fn catalyst_payoff_applies_haircut_and_kelly_loss_cap() {
        let aid = AssetId::new();
        let p = prog(aid, 1000, 45, true);
        let c = cat(aid, p.id, ymd(2026, 6, 1));
        let po = compute_catalyst_payoff(
            &c,
            &[p],
            &HashMap::new(),
            Some(dec!(1_000_000_000)),
            Some(dec!(800_000_000)),
            Some(&rw(200, 5, dec!(40))),
            &[],
            &[],
            ymd(2026, 1, 1),
            &BinaryRiskSettings::default(),
        );
        let rec = po.recommended_max_weight_pct.unwrap();
        assert!(
            po.hit_upside_pct.unwrap() > dec!(100)
                && po.miss_downside_pct.unwrap() > dec!(85)
                && !po.dilution_adjusted
                && rec > Z
                && rec <= dec!(3.6)
        );
    }

    #[test]
    fn cumulative_slippage_days_only_counts_positive_pushes() {
        let mka = |o: &str, n: &str| TrialAmendment {
            kind: PrimaryCompletionChanged,
            field: "primary_completion_date".into(),
            old_value: Some(o.into()),
            new_value: Some(n.into()),
            severity: TrialAmendmentSeverity::Warning,
            summary: String::new(),
        };
        let rev = TrialRevision {
            id: TrialRevisionId::new(),
            trial_id: ClinicalTrialId::new(),
            nct_id: "NCT01234567".into(),
            detected_at: Utc::now(),
            summary: "pushed".into(),
            amendments: vec![
                mka("2026-06-01", "2026-09-01"),
                mka("2026-09-01", "2026-08-01"),
            ],
        };
        assert_eq!(compute_cumulative_slippage_days(&[rev]), 92);
    }

    #[test]
    fn free_option_zero_downside_uses_fractional_kelly_ceiling_and_dilution_discount() {
        let aid = AssetId::new();
        let (p, today, st) = (
            prog(aid, 1000, 45, true),
            ymd(2026, 1, 1),
            BinaryRiskSettings::default(),
        );
        let c = cat(aid, p.id, ymd(2026, 5, 1));
        let po = compute_catalyst_payoff(
            &c,
            std::slice::from_ref(&p),
            &HashMap::new(),
            Some(dec!(300_000_000)),
            Some(dec!(-200_000_000)),
            Some(&rw(500, 2, dec!(250))),
            &[],
            &[],
            today,
            &st,
        );
        assert!(
            (
                po.miss_downside_pct,
                po.up_down_skew,
                po.raw_kelly_pct,
                po.recommended_max_weight_pct,
                po.dilution_adjusted
            ) == (
                Some(dec!(0.0)),
                Some(dec!(99.99)),
                Some(dec!(100)),
                Some(dec!(25.00)),
                false
            )
        );
        let pd = compute_catalyst_payoff(
            &c,
            &[p],
            &HashMap::new(),
            Some(dec!(120_000_000)),
            Some(dec!(-380_000_000)),
            Some(&rw(500, 62, dec!(8))),
            &[],
            &[],
            today,
            &st,
        );
        assert!(
            (
                pd.miss_downside_pct,
                pd.dilution_adjusted,
                pd.raw_kelly_pct,
                pd.recommended_max_weight_pct
            ) == (Some(dec!(0.0)), true, Some(dec!(100)), Some(dec!(18.75)))
        );
    }
}
