use std::collections::BTreeSet;

use rust_decimal::{Decimal, dec};

use crate::domain::captable_forensics::{
    ApexSpecialistFund,
    ApexTier::*,
    CapTableCorneringReport, CapTableForensicsInput, CorneringAlert,
    CorneringAlertKind::{self, *},
    CorneringAlertSeverity::*,
    CorneringScoreComponents,
    CorneringTier::*,
    ExecutiveRole, FinancingEventInput,
    FinancingQuality::{self, *},
    FinancingQualityAssessment, SpecialistHoldingInput, TrueEconomicOwnership,
};
use crate::engine::math::{checked_pct_dp, pick};

const HUNDRED: Decimal = dec!(100);
const ZERO: Decimal = Decimal::ZERO;

/// Returns the curated registry of 20 premier biotech specialist funds.
pub fn seeded_apex_specialists() -> Vec<ApexSpecialistFund> {
    const ROWS: &[(
        &str,
        &str,
        &str,
        crate::domain::captable_forensics::ApexTier,
        &str,
    )] = &[
        (
            "0001263508",
            "Baker Bros. Advisors LP",
            "Baker Bros",
            Tier1Apex,
            "baker bros|baker brothers|667, l.p.",
        ),
        (
            "0001346824",
            "RA Capital Management, L.P.",
            "RA Capital",
            Tier1Apex,
            "ra capital|ra capital healthcare",
        ),
        (
            "0001055951",
            "OrbiMed Advisors LLC",
            "OrbiMed",
            Tier1Apex,
            "orbimed",
        ),
        (
            "0001224962",
            "Perceptive Advisors LLC",
            "Perceptive",
            Tier1Apex,
            "perceptive advisors|perceptive life sciences",
        ),
        (
            "0001587114",
            "EcoR1 Capital, LLC",
            "EcoR1",
            Tier1Apex,
            "ecor1",
        ),
        (
            "0001568820",
            "Venrock Healthcare Capital Partners",
            "Venrock Healthcare",
            Tier1Apex,
            "venrock healthcare|vhcp management",
        ),
        (
            "0001633313",
            "Avoro Capital Advisors LLC",
            "Avoro",
            Tier1Apex,
            "avoro|venbio select",
        ),
        (
            "0001493215",
            "RTW Investments, LP",
            "RTW",
            Tier1Apex,
            "rtw investments|rtw master fund",
        ),
        (
            "0001437352",
            "Boxer Capital, LLC",
            "Boxer Capital",
            Tier1Apex,
            "boxer capital|boxer asset management",
        ),
        (
            "0001583977",
            "Cormorant Asset Management, LP",
            "Cormorant",
            Tier1Apex,
            "cormorant",
        ),
        (
            "0001715061",
            "Fairmount Funds Management LLC",
            "Fairmount",
            Tier1Apex,
            "fairmount funds|fairmount healthcare",
        ),
        (
            "0001425738",
            "Redmile Group, LLC",
            "Redmile",
            Tier1Apex,
            "redmile",
        ),
        (
            "0001843230",
            "Deep Track Capital, LP",
            "Deep Track",
            Tier2Specialist,
            "deep track",
        ),
        (
            "0001164833",
            "Tang Capital Management, LLC",
            "Tang Capital",
            Tier2Specialist,
            "tang capital",
        ),
        (
            "0001857463",
            "Paradigm BioCapital Advisors LP",
            "Paradigm BioCapital",
            Tier2Specialist,
            "paradigm biocapital",
        ),
        (
            "0001855497",
            "TCG Crossover Management, LLC",
            "TCG Crossover",
            Tier2Specialist,
            "tcg crossover|tcg x",
        ),
        (
            "0001569349",
            "Foresite Capital Management, LLC",
            "Foresite",
            Tier2Specialist,
            "foresite capital",
        ),
        (
            "0001744019",
            "Samsara BioCapital, LLC",
            "Samsara",
            Tier2Specialist,
            "samsara biocapital|samsara",
        ),
        (
            "0001701470",
            "Bain Capital Life Sciences Investors, LLC",
            "Bain Capital Life Sciences",
            Tier2Specialist,
            "bain capital life sciences|bcls",
        ),
        (
            "0001056807",
            "BVF Inc.",
            "BVF",
            Tier2Specialist,
            "bvf partners|biotechnology value fund",
        ),
    ];
    ROWS.iter()
        .map(|(cik, nm, sh, t, al)| ApexSpecialistFund {
            cik: (*cik).into(),
            name: (*nm).into(),
            short_name: (*sh).into(),
            tier: *t,
            weight: t.default_weight(),
            aliases: al.split('|').map(Into::into).collect(),
        })
        .collect()
}

fn norm_cik(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let s = t.trim_start_matches('0');
    let d = pick(s.is_empty(), "0", s);
    (d.len() <= 10).then(|| format!("{d:0>10}"))
}

/// Matches a fund against the Apex Specialist registry by CIK or case-insensitive name/alias.
pub fn match_apex_specialist(cik: Option<&str>, name: &str) -> Option<ApexSpecialistFund> {
    let reg = seeded_apex_specialists();
    if let Some(f) = cik
        .and_then(norm_cik)
        .or_else(|| norm_cik(name))
        .and_then(|c| reg.iter().find(|f| f.cik == c))
        .cloned()
    {
        return Some(f);
    }
    let ndl = name.trim().to_ascii_lowercase();
    if ndl.is_empty() {
        return None;
    }
    reg.into_iter().find(|f| {
        let (sl, fl) = (
            f.short_name.to_ascii_lowercase(),
            f.name.to_ascii_lowercase(),
        );
        ndl == sl
            || ndl == fl
            || ndl.contains(&sl)
            || f.aliases.iter().any(|a| ndl.contains(a.as_str()))
    })
}

fn checked_pct(num: Decimal, den: Decimal) -> Decimal {
    if num <= ZERO || den <= ZERO {
        ZERO
    } else {
        checked_pct_dp(num, den, 2).unwrap_or(ZERO)
    }
}

/// Computes true economic ownership for a single holder, unpacking blocker caps.
pub fn compute_true_economic_ownership(
    holding: &SpecialistHoldingInput,
    basic_shares: Decimal,
) -> TrueEconomicOwnership {
    let h_iss = holding.pre_funded_warrant_shares.max(ZERO)
        + holding.convertible_preferred_shares.max(ZERO);
    compute_true_economic_ownership_with_total_overhang(holding, basic_shares, h_iss)
}

/// Computes true economic ownership using a shared cap-table-wide issuable overhang denominator.
pub fn compute_true_economic_ownership_with_total_overhang(
    h: &SpecialistHoldingInput,
    basic_shares: Decimal,
    total_issuable_overhang: Decimal,
) -> TrueEconomicOwnership {
    let m = match_apex_specialist(h.cik.as_deref(), &h.fund_name);
    let (com, pfw, conv, std_w) = (
        h.common_shares.max(ZERO),
        h.pre_funded_warrant_shares.max(ZERO),
        h.convertible_preferred_shares.max(ZERO),
        h.standard_warrant_shares.max(ZERO),
    );
    let (tot_econ, h_iss, basic) = (com + pfw + conv, pfw + conv, basic_shares.max(ZERO));
    let true_pct = checked_pct(tot_econ, basic + total_issuable_overhang.max(h_iss));
    let bcap = h.blocker_cap.map(|b| b.pct());

    let rep_pct = if let Some(exp) = h.reported_beneficial_pct {
        exp.max(ZERO).round_dp(2)
    } else if let Some(cap) = bcap {
        let cp = checked_pct(com, basic);
        if cp >= cap {
            cp
        } else {
            checked_pct(tot_econ, basic + h_iss).min(cap).round_dp(2)
        }
    } else {
        true_pct
    };
    let hidden = (true_pct - rep_pct).max(ZERO).round_dp(2);

    TrueEconomicOwnership {
        fund_name: h.fund_name.clone(),
        matched_apex_fund: m.as_ref().map(|f| f.short_name.clone()),
        apex_tier: m.as_ref().map(|f| f.tier),
        apex_weight: m.as_ref().map_or(ZERO, |f| f.weight),
        common_shares: com,
        pre_funded_warrant_shares: pfw,
        convertible_preferred_shares: conv,
        standard_warrant_shares: std_w,
        total_economic_shares: tot_econ,
        fully_diluted_economic_shares: tot_econ + std_w,
        blocker_cap_pct: bcap,
        reported_beneficial_pct: rep_pct,
        true_economic_ownership_pct: true_pct,
        hidden_economic_overhang_pct: hidden,
        blocker_cap_detected: (bcap.is_some() || h_iss > ZERO) && hidden > ZERO,
    }
}

/// Classifies an equity financing into quality tiers with score delta and rationale.
pub fn evaluate_financing_quality(ev: &FinancingEventInput) -> FinancingQualityAssessment {
    let dp = if ev.prior_close_price > ZERO {
        ((ev.offering_price - ev.prior_close_price) / ev.prior_close_price * HUNDRED).round_dp(2)
    } else {
        ZERO
    };
    let wc = if ev.pre_funded_warrant_only && ev.warrant_coverage_pct <= ZERO {
        ZERO
    } else {
        ev.warrant_coverage_pct.max(ZERO).round_dp(2)
    };
    let (mut seen, mut apex_p) = (BTreeSet::new(), Vec::new());
    for raw in &ev.participating_funds {
        if let Some(f) = match_apex_specialist(None, raw)
            && seen.insert(f.cik)
        {
            apex_p.push(f.short_name);
        }
    }
    let cnt = apex_p.len();
    let (q, dl, rat) = if wc >= dec!(50) || (wc > ZERO && dp <= dec!(-15)) || dp <= dec!(-25) {
        (
            FinancingQuality::ToxicWarrantOverhang,
            dec!(-20),
            format!(
                "Toxic/dilutive financing: {dp}% vs prior close with {wc}% kicker warrant coverage"
            ),
        )
    } else if wc == ZERO && dp >= ZERO && cnt >= 1 {
        let ap = apex_p.join(", ");
        (
            FinancingQuality::ApexZeroWarrantPremiumPipe,
            dec!(15),
            format!(
                "Zero-warrant at-market/premium PIPE ({dp}% vs prior close) backed by {cnt} Apex specialist(s): {ap}"
            ),
        )
    } else if wc == ZERO && dp > dec!(-15) {
        (
            CleanFollowOn,
            dec!(6),
            format!("Clean zero-warrant institutional offering ({dp}% vs prior close)"),
        )
    } else {
        (
            NeutralOffering,
            ZERO,
            format!("Neutral offering ({dp}% vs prior close, {wc}% warrant coverage)"),
        )
    };

    FinancingQualityAssessment {
        filing_date: ev.filing_date,
        form_type: ev.form_type.clone(),
        quality: q,
        discount_or_premium_pct: dp,
        warrant_coverage_pct: wc,
        apex_participants: apex_p,
        apex_participant_count: cnt,
        score_delta: dl,
        rationale: rat,
    }
}

/// Evaluates full cap-table cornering across specialist holdings, financings, Form 4s, and CIC 8-Ks.
pub fn evaluate_captable_cornering(inp: &CapTableForensicsInput) -> CapTableCorneringReport {
    let tot_iss: Decimal = inp
        .holdings
        .iter()
        .map(|h| h.pre_funded_warrant_shares.max(ZERO) + h.convertible_preferred_shares.max(ZERO))
        .sum();
    let brk: Vec<_> = inp
        .holdings
        .iter()
        .map(|h| {
            compute_true_economic_ownership_with_total_overhang(
                h,
                inp.basic_shares_outstanding,
                tot_iss,
            )
        })
        .collect();

    let (mut seen, mut acnt, mut t1c) = (BTreeSet::new(), 0usize, 0usize);
    let (mut w_sum, mut rep_p, mut true_p, mut hid_p) = (ZERO, ZERO, ZERO, ZERO);
    for r in &brk {
        if let Some(ref sh) = r.matched_apex_fund
            && r.total_economic_shares > ZERO
        {
            (rep_p, true_p, hid_p) = (
                rep_p + r.reported_beneficial_pct,
                true_p + r.true_economic_ownership_pct,
                hid_p + r.hidden_economic_overhang_pct,
            );
            if seen.insert(sh.clone()) {
                acnt += 1;
                w_sum += r.apex_weight;
                t1c += usize::from(r.apex_tier == Some(Tier1Apex));
            }
        }
    }
    (rep_p, true_p, hid_p) = (
        rep_p.min(HUNDRED).round_dp(2),
        true_p.min(HUNDRED).round_dp(2),
        hid_p.round_dp(2),
    );

    let mut alerts = Vec::new();
    let mut push = |k, sv, ti: String, dt: String| {
        alerts.push(CorneringAlert {
            kind: k,
            severity: sv,
            title: ti,
            detail: dt,
        })
    };

    let c_bon = if t1c >= 3 {
        dec!(8)
    } else {
        pick(acnt >= 3, dec!(4), ZERO)
    };
    let clus_sc = (w_sum * dec!(9) + c_bon).min(dec!(35)).round_dp(2);
    if t1c >= 3 || (acnt >= 3 && true_p >= dec!(25)) {
        push(
            MultiApexCluster,
            High,
            format!("Multi-Apex Cluster: {acnt} specialists ({t1c} Tier-1)"),
            format!(
                "{acnt} Apex biotech specialists hold {true_p}% true economic ownership (reported: {rep_p}%)."
            ),
        );
    }

    let float_sc = true_p.min(dec!(30)).round_dp(2);
    let blk_bon = if hid_p > ZERO {
        (hid_p / dec!(2)).min(dec!(10)).round_dp(2)
    } else {
        ZERO
    };
    if hid_p >= dec!(5) {
        push(
            HiddenBlockerOverhang,
            pick(hid_p >= dec!(10), High, Medium),
            format!("Hidden Blocker Overhang: +{hid_p}%"),
            format!(
                "Pre-funded warrants / convertibles behind beneficial ownership blockers conceal {hid_p}% additional Apex economic ownership."
            ),
        );
    }

    let fin_ass: Vec<_> = inp
        .financings
        .iter()
        .map(evaluate_financing_quality)
        .collect();
    let fin_dl = fin_ass
        .iter()
        .map(|f| f.score_delta)
        .sum::<Decimal>()
        .clamp(dec!(-25), dec!(15))
        .round_dp(2);
    for a in &fin_ass {
        let fd = a.filing_date;
        match a.quality {
            FinancingQuality::ApexZeroWarrantPremiumPipe => push(
                CorneringAlertKind::ApexZeroWarrantPremiumPipe,
                High,
                format!("Apex Zero-Warrant Premium PIPE ({fd})"),
                a.rationale.clone(),
            ),
            FinancingQuality::ToxicWarrantOverhang => push(
                CorneringAlertKind::ToxicWarrantOverhang,
                High,
                format!("Toxic Warrant Overhang ({fd})"),
                a.rationale.clone(),
            ),
            _ => {}
        }
    }

    let (mut ebuys, mut r_ex) = (Vec::new(), ZERO);
    for b in &inp.insider_buys {
        let val = if b.total_value_usd > ZERO {
            b.total_value_usd
        } else {
            (b.shares_purchased.max(ZERO) * b.price_per_share.max(ZERO)).round_dp(2)
        };
        if !b.is_open_market_purchase || b.is_10b5_1_plan || val <= ZERO {
            continue;
        }
        ebuys.push(crate::domain::captable_forensics::InsiderBuyInput {
            total_value_usd: val,
            ..b.clone()
        });
        r_ex += match b.role {
            ExecutiveRole::Cmo | ExecutiveRole::Cso => dec!(8),
            ExecutiveRole::Ceo => dec!(6),
            _ => dec!(3),
        };
    }
    let ex_bon = r_ex.min(dec!(15)).round_dp(2);
    if !ebuys.is_empty() {
        let (sv, tot_u, el) = (
            pick(
                ebuys.iter().any(|b| b.role.is_scientific_or_chief_exec()),
                High,
                Medium,
            ),
            ebuys.iter().map(|b| b.total_value_usd).sum::<Decimal>(),
            ebuys.len(),
        );
        push(
            Non10b51ExecutiveOpenMarketBuy,
            sv,
            format!("{el} Non-10b5-1 Executive Open-Market Buy(s)"),
            format!(
                "Discretionary open-market Form 4 purchases totaling ${tot_u} outside Rule 10b5-1 plans."
            ),
        );
    }

    let cic_evs: Vec<_> = inp
        .cic_8k_events
        .iter()
        .filter(|e| e.has_item_502 && e.is_cic_or_retention_agreement)
        .cloned()
        .collect();
    let cic_ac = cic_evs.iter().any(|e| e.accelerated_vesting_on_cic);
    let cic_bon = if cic_evs.is_empty() {
        ZERO
    } else {
        pick(cic_ac, dec!(10), dec!(6))
    };
    if !cic_evs.is_empty() {
        let det = pick(
            cic_ac,
            "Executive retention / Change-in-Control agreement with accelerated vesting detected in 8-K Item 5.02.",
            "Executive retention / Change-in-Control agreement detected in 8-K Item 5.02.",
        );
        push(
            CicRetention8kSignal,
            pick(cic_ac, High, Medium),
            format!(
                "8-K Item 5.02 CIC / Retention Signal ({} filing(s))",
                cic_evs.len()
            ),
            det.into(),
        );
    }

    let score = (clus_sc + float_sc + blk_bon + fin_dl + ex_bon + cic_bon)
        .clamp(ZERO, HUNDRED)
        .round_dp(2);
    let tier = if score >= dec!(75) {
        ApexCornered
    } else if score >= dec!(55) {
        HighConvictionCluster
    } else if score >= dec!(35) {
        EmergingSpecialistInterest
    } else {
        pick(score >= dec!(15), Neutral, DilutiveOverhang)
    };

    CapTableCorneringReport {
        ticker: inp.ticker.clone(),
        cornering_score: score,
        tier,
        apex_fund_count: acnt,
        tier1_apex_count: t1c,
        total_reported_apex_pct: rep_p,
        total_true_economic_apex_pct: true_p,
        total_hidden_overhang_pct: hid_p,
        ownership_breakdown: brk,
        financing_assessments: fin_ass,
        qualifying_executive_buys: ebuys,
        qualifying_cic_events: cic_evs,
        alerts,
        score_components: CorneringScoreComponents {
            cluster_score: clus_sc,
            economic_float_score: float_sc,
            blocker_overhang_bonus: blk_bon,
            financing_score_delta: fin_dl,
            executive_buy_bonus: ex_bon,
            cic_8k_bonus: cic_bon,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::captable_forensics::{
        BlockerCap, CicRetention8kInput, CorneringAlertKind as CK, InsiderBuyInput,
    };
    use crate::engine::test_fixtures::ymd as d;
    use std::collections::HashSet;

    fn hold(
        nm: &str,
        cik: Option<&str>,
        form: &str,
        com: Decimal,
        pf: Decimal,
        cap: Option<BlockerCap>,
        rep: Option<Decimal>,
    ) -> SpecialistHoldingInput {
        SpecialistHoldingInput {
            fund_name: nm.into(),
            cik: cik.map(Into::into),
            reported_form: form.into(),
            filing_date: Some(d(2026, 2, 14)),
            common_shares: com,
            pre_funded_warrant_shares: pf,
            convertible_preferred_shares: ZERO,
            standard_warrant_shares: ZERO,
            blocker_cap: cap,
            reported_beneficial_pct: rep,
        }
    }

    fn fin(
        day: u32,
        form: &str,
        px: Decimal,
        pri: Decimal,
        pr: Option<Decimal>,
        wp: Decimal,
        pfo: bool,
    ) -> FinancingEventInput {
        FinancingEventInput {
            filing_date: d(2026, 3, day),
            form_type: form.into(),
            offering_price: px,
            prior_close_price: pri,
            gross_proceeds_usd: pr,
            warrant_coverage_pct: wp,
            pre_funded_warrant_only: pfo,
            participating_funds: Vec::new(),
            accession_number: None,
        }
    }

    fn buy(
        day: u32,
        nm: &str,
        role: ExecutiveRole,
        (sh, px, tot): (Decimal, Decimal, Decimal),
        (p10, om): (bool, bool),
    ) -> InsiderBuyInput {
        InsiderBuyInput {
            filing_date: d(2026, 3, day),
            insider_name: nm.into(),
            role,
            shares_purchased: sh,
            price_per_share: px,
            total_value_usd: tot,
            is_10b5_1_plan: p10,
            is_open_market_purchase: om,
            accession_number: None,
        }
    }

    fn cic(
        day: u32,
        acc: &str,
        i502: bool,
        acc_v: bool,
        roles: Vec<ExecutiveRole>,
        sum: &str,
    ) -> CicRetention8kInput {
        CicRetention8kInput {
            filing_date: d(2026, 3, day),
            accession_number: acc.into(),
            has_item_502: i502,
            is_cic_or_retention_agreement: true,
            accelerated_vesting_on_cic: acc_v,
            covered_roles: roles,
            summary: sum.into(),
        }
    }

    #[test]
    fn seeded_apex_registry_has_20_unique_valid_funds() {
        let funds = seeded_apex_specialists();
        assert_eq!(funds.len(), 20);
        let mut ciks = HashSet::new();
        for f in &funds {
            assert!(
                f.cik.len() == 10
                    && f.cik.chars().all(|c| c.is_ascii_digit())
                    && ciks.insert(f.cik.clone())
                    && f.weight > ZERO
            );
        }
        let (baker, bvf) = (
            match_apex_specialist(Some("1263508"), "Unknown Entity").unwrap(),
            match_apex_specialist(None, "Biotechnology Value Fund, L.P.").unwrap(),
        );
        assert!(
            baker.short_name == "Baker Bros"
                && baker.tier == Tier1Apex
                && match_apex_specialist(None, "venBio Select Advisor LLC")
                    .unwrap()
                    .short_name
                    == "Avoro"
        );
        assert!(
            bvf.short_name == "BVF"
                && bvf.tier == Tier2Specialist
                && match_apex_specialist(None, "Generic Index Fund LLC").is_none()
        );
    }

    #[test]
    fn blocker_warrant_math_unpacks_999_and_499_caps() {
        let baker = SpecialistHoldingInput {
            convertible_preferred_shares: dec!(5_000_000),
            standard_warrant_shares: dec!(1_000_000),
            ..hold(
                "Baker Bros. Advisors LP",
                Some("0001263508"),
                "SC 13G/A",
                dec!(5_000_000),
                dec!(10_000_000),
                Some(BlockerCap::Cap999),
                Some(dec!(9.99)),
            )
        };
        let res = compute_true_economic_ownership(&baker, dec!(50_000_000));
        assert!(
            res.matched_apex_fund.as_deref() == Some("Baker Bros")
                && res.total_economic_shares == dec!(20_000_000)
                && res.fully_diluted_economic_shares == dec!(21_000_000)
        );
        assert!(
            res.true_economic_ownership_pct == dec!(30.77)
                && res.reported_beneficial_pct == dec!(9.99)
                && res.hidden_economic_overhang_pct == dec!(20.78)
                && res.blocker_cap_detected
        );

        let ra = compute_true_economic_ownership(
            &hold(
                "RA Capital Management, L.P.",
                None,
                "SC 13G",
                dec!(2_000_000),
                dec!(8_000_000),
                Some(BlockerCap::Cap499),
                None,
            ),
            dec!(50_000_000),
        );
        assert!(
            ra.reported_beneficial_pct == dec!(4.99)
                && ra.true_economic_ownership_pct == dec!(17.24)
                && ra.hidden_economic_overhang_pct == dec!(12.25)
                && ra.blocker_cap_detected
        );
    }

    #[test]
    fn financing_quality_classifies_all_four_regimes() {
        let pipe = evaluate_financing_quality(&FinancingEventInput {
            participating_funds: vec!["RA Capital".into(), "Baker Bros".into()],
            ..fin(
                10,
                "8-K",
                dec!(14.50),
                dec!(13.00),
                Some(dec!(150_000_000)),
                ZERO,
                true,
            )
        });
        assert!(
            pipe.quality == FinancingQuality::ApexZeroWarrantPremiumPipe
                && pipe.discount_or_premium_pct == dec!(11.54)
                && pipe.apex_participant_count == 2
                && pipe.score_delta == dec!(15)
        );
        let clean = evaluate_financing_quality(&fin(
            12,
            "424B5",
            dec!(18.50),
            dec!(20.00),
            Some(dec!(200_000_000)),
            ZERO,
            false,
        ));
        assert!(
            clean.quality == CleanFollowOn
                && clean.discount_or_premium_pct == dec!(-7.50)
                && clean.score_delta == dec!(6)
        );
        let neut = evaluate_financing_quality(&fin(
            15,
            "424B5",
            dec!(9.50),
            dec!(10.00),
            None,
            dec!(25),
            false,
        ));
        assert!(neut.quality == NeutralOffering && neut.score_delta == ZERO);
        let tox = evaluate_financing_quality(&fin(
            20,
            "424B5",
            dec!(4.00),
            dec!(5.00),
            Some(dec!(25_000_000)),
            dec!(100),
            false,
        ));
        assert!(
            tox.quality == FinancingQuality::ToxicWarrantOverhang && tox.score_delta == dec!(-20)
        );
    }

    #[test]
    fn multi_apex_cornering_with_cmo_buy_and_cic_8k_hits_apex_cornered() {
        let input = CapTableForensicsInput {
            ticker: "BIOX".into(),
            basic_shares_outstanding: dec!(40_000_000),
            holdings: vec![
                hold(
                    "Baker Bros. Advisors LP",
                    Some("0001263508"),
                    "SC 13G/A",
                    dec!(3_900_000),
                    dec!(4_100_000),
                    Some(BlockerCap::Cap999),
                    Some(dec!(9.99)),
                ),
                hold(
                    "RA Capital Management, L.P.",
                    Some("0001346824"),
                    "SC 13G",
                    dec!(3_500_000),
                    dec!(3_500_000),
                    Some(BlockerCap::Cap999),
                    Some(dec!(9.99)),
                ),
                hold(
                    "EcoR1 Capital, LLC",
                    Some("0001587114"),
                    "SC 13G",
                    dec!(2_000_000),
                    dec!(2_400_000),
                    Some(BlockerCap::Cap499),
                    Some(dec!(4.99)),
                ),
            ],
            financings: vec![FinancingEventInput {
                filing_date: d(2026, 1, 20),
                participating_funds: vec!["Baker Bros".into(), "EcoR1".into()],
                accession_number: Some("0001193125-26-012345".into()),
                ..fin(
                    20,
                    "8-K",
                    dec!(22.00),
                    dec!(20.00),
                    Some(dec!(180_000_000)),
                    ZERO,
                    true,
                )
            }],
            insider_buys: vec![
                InsiderBuyInput {
                    accession_number: Some("0001209191-26-000111".into()),
                    ..buy(
                        2,
                        "Dr. Elena Vance",
                        ExecutiveRole::Cmo,
                        (dec!(15_000), dec!(21.00), ZERO),
                        (false, true),
                    )
                },
                buy(
                    3,
                    "John Smith",
                    ExecutiveRole::Ceo,
                    (dec!(5_000), dec!(21.50), dec!(107_500)),
                    (true, true),
                ),
            ],
            cic_8k_events: vec![cic(
                18,
                "0001193125-26-099999",
                true,
                true,
                vec![ExecutiveRole::Ceo, ExecutiveRole::Cmo],
                "Amended executive CIC retention agreements.",
            )],
        };
        let r = evaluate_captable_cornering(&input);
        let c = &r.score_components;
        assert!(
            r.apex_fund_count == 3
                && r.tier1_apex_count == 3
                && r.total_true_economic_apex_pct == dec!(38.80)
                && r.total_reported_apex_pct == dec!(24.97)
                && r.total_hidden_overhang_pct == dec!(13.83)
        );
        assert!(
            r.qualifying_executive_buys.len() == 1
                && r.qualifying_executive_buys[0].total_value_usd == dec!(315_000.00)
                && r.qualifying_cic_events.len() == 1
        );
        assert!(
            c.cluster_score == dec!(35)
                && c.economic_float_score == dec!(30)
                && c.blocker_overhang_bonus == dec!(6.92)
                && c.financing_score_delta == dec!(15)
                && c.executive_buy_bonus == dec!(8)
                && c.cic_8k_bonus == dec!(10)
        );
        assert!(r.cornering_score == dec!(100) && r.tier == ApexCornered);
        for k in [
            MultiApexCluster,
            HiddenBlockerOverhang,
            CK::ApexZeroWarrantPremiumPipe,
            Non10b51ExecutiveOpenMarketBuy,
            CicRetention8kSignal,
        ] {
            assert!(r.alerts.iter().any(|a| a.kind == k));
        }
    }

    #[test]
    fn toxic_financing_without_apex_funds_scores_dilutive_overhang() {
        let input = CapTableForensicsInput {
            ticker: "DILU".into(),
            basic_shares_outstanding: dec!(20_000_000),
            holdings: vec![],
            financings: vec![FinancingEventInput {
                participating_funds: vec!["Retail Syndicate".into()],
                ..fin(
                    1,
                    "424B5",
                    dec!(1.50),
                    dec!(2.20),
                    Some(dec!(12_000_000)),
                    dec!(100),
                    false,
                )
            }],
            insider_buys: vec![],
            cic_8k_events: vec![],
        };
        let r = evaluate_captable_cornering(&input);
        assert!(
            r.cornering_score == ZERO
                && r.tier == DilutiveOverhang
                && r.score_components.financing_score_delta == dec!(-20)
        );
        assert!(r.alerts.iter().any(|a| a.kind == CK::ToxicWarrantOverhang));
    }

    #[test]
    fn duplicate_apex_fund_entities_do_not_double_count_cluster_and_edge_cases() {
        let input = CapTableForensicsInput {
            ticker: "EDGE".into(),
            basic_shares_outstanding: dec!(100_000_000),
            holdings: vec![
                hold(
                    "Baker Bros. Advisors LP",
                    Some("0001263508"),
                    "SC 13G",
                    dec!(5_000_000),
                    ZERO,
                    None,
                    Some(dec!(5.00)),
                ),
                hold(
                    "667, L.P.",
                    None,
                    "SC 13G",
                    dec!(3_000_000),
                    ZERO,
                    None,
                    Some(dec!(3.00)),
                ),
            ],
            financings: vec![],
            insider_buys: vec![
                buy(
                    1,
                    "Dr. CSO",
                    ExecutiveRole::Cso,
                    (dec!(50_000), dec!(10.00), dec!(500_000)),
                    (false, false),
                ),
                buy(
                    2,
                    "Dr. CSO",
                    ExecutiveRole::Cso,
                    (dec!(5_000), dec!(10.00), dec!(50_000)),
                    (false, true),
                ),
                buy(
                    3,
                    "Dr. CMO",
                    ExecutiveRole::Cmo,
                    (dec!(5_000), dec!(10.00), dec!(50_000)),
                    (false, true),
                ),
            ],
            cic_8k_events: vec![
                cic(
                    4,
                    "0001193125-26-000010",
                    false,
                    true,
                    vec![ExecutiveRole::Ceo],
                    "Non-5.02",
                ),
                cic(
                    5,
                    "0001193125-26-000011",
                    true,
                    false,
                    vec![ExecutiveRole::Ceo],
                    "Retention bonus",
                ),
            ],
        };
        let r = evaluate_captable_cornering(&input);
        assert!(
            r.apex_fund_count == 1
                && r.tier1_apex_count == 1
                && r.total_true_economic_apex_pct == dec!(8.00)
                && r.qualifying_executive_buys.len() == 2
                && r.score_components.executive_buy_bonus == dec!(15)
                && r.score_components.cic_8k_bonus == dec!(6)
        );
        assert_eq!(
            compute_true_economic_ownership(&input.holdings[0], ZERO).true_economic_ownership_pct,
            ZERO
        );
    }
}
