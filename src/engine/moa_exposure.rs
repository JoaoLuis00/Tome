use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::moa_exposure::{
    BiologicalOverlapPair, BiologicalShockKind::*, BiologicalShockResult, BiologicalShockSpec,
    CatalystExposureWindows, CatalystWindowEvent, CatalystWindowSummary, MoaExposureBucket,
    PortfolioMoaExposure, ShockAffectedHolding, TradeMoaOverlapCheck,
};
use crate::domain::research::{
    Catalyst, CatalystOutcome::Upcoming, DrugModality, ProgramStage, ProgramStage::Discontinued,
};
use crate::domain::target_biology::TargetActionType::{self, *};
use crate::engine::math::pick;
use crate::ids::{AssetId, DrugProgramId, PortfolioId};

const Z: Decimal = Decimal::ZERO;

#[derive(Debug, Clone)]
pub struct ProgramTargetExposureInput {
    pub hgnc_symbol: String,
    pub target_name: String,
    pub action_type: TargetActionType,
    pub pathways: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ProgramExposureInput {
    pub program_id: DrugProgramId,
    pub name: String,
    pub modality: DrugModality,
    pub therapeutic_area: TherapeuticArea,
    pub stage: ProgramStage,
    pub is_lead: bool,
    pub estimated_value_usd: Option<Decimal>,
    pub targets: Vec<ProgramTargetExposureInput>,
}

#[derive(Debug, Clone)]
pub struct HoldingMoaInput {
    pub asset_id: AssetId,
    pub ticker: String,
    pub market_value_usd: Decimal,
    pub cash_to_mcap_ratio: Option<Decimal>,
    pub programs: Vec<ProgramExposureInput>,
    pub upcoming_catalysts: Vec<Catalyst>,
}

#[derive(Debug, Clone)]
pub struct RivalCatalystInput {
    pub catalyst: Catalyst,
    pub asset_id: AssetId,
    pub ticker: String,
    pub shared_targets: Vec<String>,
}

pub fn is_opposite_action(a: TargetActionType, b: TargetActionType) -> bool {
    let sup = |x| {
        matches!(
            x,
            Antagonist | Inhibitor | Degrader | GeneSilencer | Antibody
        )
    };
    (a == Agonist && sup(b)) || (sup(a) && b == Agonist)
}

fn active_prog_w(progs: &[ProgramExposureInput]) -> Vec<(&ProgramExposureInput, Decimal)> {
    let act: Vec<_> = progs.iter().filter(|p| p.stage != Discontinued).collect();
    if act.is_empty() {
        return Vec::new();
    }
    let vs: Decimal = act
        .iter()
        .filter_map(|p| p.estimated_value_usd.filter(|v| *v > Z))
        .sum();
    if vs > Z {
        return act
            .iter()
            .filter_map(|p| {
                p.estimated_value_usd
                    .filter(|v| *v > Z)
                    .map(|v| (*p, v / vs))
            })
            .collect();
    }
    if let Some(ld) = act
        .iter()
        .copied()
        .filter(|p| p.is_lead)
        .max_by_key(|p| p.stage.rank())
    {
        return vec![(ld, Decimal::ONE)];
    }
    let eq = Decimal::ONE / Decimal::from(act.len() as i64);
    act.into_iter().map(|p| (p, eq)).collect()
}

type HSig = (
    HashMap<String, Vec<TargetActionType>>,
    BTreeSet<String>,
    HashSet<(DrugModality, TherapeuticArea)>,
);

fn collect_sigs(h: &HoldingMoaInput) -> HSig {
    let (mut tgts, mut pws, mut mt): HSig = Default::default();
    for p in h.programs.iter().filter(|p| p.stage != Discontinued) {
        mt.insert((p.modality, p.therapeutic_area));
        for t in &p.targets {
            let sym = t.hgnc_symbol.trim().to_ascii_uppercase();
            if !sym.is_empty() {
                tgts.entry(sym).or_default().push(t.action_type);
            }
            pws.extend(
                t.pathways
                    .iter()
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            );
        }
    }
    (tgts, pws, mt)
}

/// Compute pairwise Structural Biological Overlap (`0.00`–`0.85`) between two holdings.
pub fn compute_structural_biological_overlap(
    a: &HoldingMoaInput,
    b: &HoldingMoaInput,
) -> Option<BiologicalOverlapPair> {
    let ((ta, pa, mta), (tb, pb, mtb)) = (collect_sigs(a), collect_sigs(b));
    let (mut st, mut best, mut non_opp, mut opp) = (Vec::new(), Z, false, false);
    for (sym, aal) in &ta {
        if let Some(abl) = tb.get(sym) {
            st.push(sym.clone());
            for &aa in aal {
                for &ab in abl {
                    if is_opposite_action(aa, ab) {
                        opp = true;
                    } else {
                        non_opp = true;
                        best = best.max(pick(aa == ab, dec!(0.85), dec!(0.50)));
                    }
                }
            }
        }
    }
    st.sort();
    let spw: Vec<_> = pa.intersection(&pb).cloned().collect();
    let smt = mta.intersection(&mtb).next().is_some();
    let (score, lbl, opp_f) = if !st.is_empty() && !non_opp && opp {
        (
            dec!(0.00),
            "Opposite MoA on shared target (neutralized)",
            true,
        )
    } else if best >= dec!(0.85) {
        (dec!(0.85), "Shared target & action", false)
    } else if best >= dec!(0.50) {
        (dec!(0.50), "Shared target (different action)", false)
    } else if !spw.is_empty() {
        (dec!(0.30), "Shared biological pathway", false)
    } else if smt {
        (dec!(0.20), "Same modality & therapeutic area", false)
    } else {
        return None;
    };

    Some(BiologicalOverlapPair {
        asset_a_id: a.asset_id,
        ticker_a: a.ticker.clone(),
        asset_b_id: b.asset_id,
        ticker_b: b.ticker.clone(),
        overlap_score: score,
        reason: lbl.into(),
        shared_targets: st,
        shared_pathways: spw,
        opposite_action_neutralized: opp_f,
    })
}

fn pct1(num: Decimal, den: Decimal) -> Decimal {
    if den > Z {
        (num * dec!(100) / den).round_dp(1)
    } else {
        Z
    }
}

type BMap = BTreeMap<String, (String, Decimal, BTreeSet<AssetId>, BTreeSet<String>)>;

fn add_bkt(
    map: &mut BMap,
    key: String,
    lbl: impl FnOnce() -> String,
    val: Decimal,
    h: &HoldingMoaInput,
) {
    let e = map
        .entry(key)
        .or_insert_with(|| (lbl(), Z, BTreeSet::new(), BTreeSet::new()));
    e.1 += val;
    e.2.insert(h.asset_id);
    e.3.insert(h.ticker.clone());
}

fn fin_bkts(map: BMap, tot_nav: Decimal) -> Vec<MoaExposureBucket> {
    let mut out: Vec<_> = map
        .into_iter()
        .map(|(key, (label, nav_usd, aids, tks))| MoaExposureBucket {
            key,
            label,
            nav_usd: nav_usd.round_dp(2),
            nav_pct: pct1(nav_usd, tot_nav),
            asset_ids: aids.into_iter().collect(),
            tickers: tks.into_iter().collect(),
        })
        .collect();
    out.sort_by(|a, b| b.nav_usd.cmp(&a.nav_usd).then_with(|| a.key.cmp(&b.key)));
    out
}

fn build_cat_win(
    hd: i64,
    today: NaiveDate,
    tot_nav: Decimal,
    holdings: &[HoldingMoaInput],
    rivals: &[RivalCatalystInput],
    t2h: &HashMap<String, Vec<(AssetId, Decimal)>>,
) -> CatalystWindowSummary {
    let cut = today + chrono::Duration::days(hd);
    let (mut evs, mut da, mut ia) = (Vec::new(), HashMap::new(), HashMap::new());
    let act_c =
        |c: &Catalyst| c.outcome == Upcoming && c.target_date >= today && c.target_date <= cut;
    let mk_e = |c: &Catalyst, aid, t: &str, riv, tgts, risk| CatalystWindowEvent {
        catalyst_id: c.id,
        asset_id: aid,
        ticker: t.into(),
        title: c.title.clone(),
        target_date: c.target_date,
        days_until: (c.target_date - today).num_days(),
        date_label: c.date_label.clone(),
        is_rival_indirect: riv,
        shared_targets: tgts,
        nav_at_risk_pct: pct1(risk, tot_nav),
    };
    for h in holdings.iter().filter(|h| h.market_value_usd > Z) {
        for c in h.upcoming_catalysts.iter().filter(|c| act_c(c)) {
            da.insert(h.asset_id, h.market_value_usd);
            let tgts: BTreeSet<_> = h
                .programs
                .iter()
                .filter(|p| c.program_id.is_none_or(|pid| pid == p.program_id))
                .flat_map(|p| p.targets.iter().map(|t| t.hgnc_symbol.clone()))
                .collect();
            evs.push(mk_e(
                c,
                h.asset_id,
                &h.ticker,
                false,
                tgts.into_iter().collect(),
                h.market_value_usd,
            ));
        }
    }
    for r in rivals.iter().filter(|r| act_c(&r.catalyst)) {
        let mut exp = HashMap::new();
        for sym in &r.shared_targets {
            if let Some(ls) = t2h.get(&sym.to_ascii_uppercase()) {
                for &(aid, val) in ls {
                    exp.insert(aid, val);
                    ia.insert(aid, val);
                }
            }
        }
        let ex_u: Decimal = exp.values().copied().sum();
        if ex_u > Z {
            evs.push(mk_e(
                &r.catalyst,
                r.asset_id,
                &r.ticker,
                true,
                r.shared_targets.clone(),
                ex_u,
            ));
        }
    }
    evs.sort_by(|a, b| {
        a.target_date
            .cmp(&b.target_date)
            .then_with(|| a.ticker.cmp(&b.ticker))
    });
    CatalystWindowSummary {
        horizon_days: hd,
        direct_nav_pct: pct1(da.values().copied().sum(), tot_nav),
        indirect_rival_nav_pct: pct1(ia.values().copied().sum(), tot_nav),
        events: evs,
    }
}

/// Compute full portfolio MoA concentration, effective independent bets, and catalyst windows.
pub fn compute_portfolio_moa_exposure(
    portfolio_id: PortfolioId,
    total_nav_usd: Decimal,
    holdings: &[HoldingMoaInput],
    rivals: &[RivalCatalystInput],
    today: NaiveDate,
) -> PortfolioMoaExposure {
    let (mut bt, mut bp, mut bm, mut bta) = (BMap::new(), BMap::new(), BMap::new(), BMap::new());
    let (mut t2h, mut bio_h, mut bio_nav): (HashMap<_, Vec<_>>, _, _) =
        (HashMap::new(), Vec::new(), Z);

    for h in holdings.iter().filter(|h| h.market_value_usd > Z) {
        let ws = active_prog_w(&h.programs);
        if ws.is_empty() {
            continue;
        }
        bio_nav += h.market_value_usd;
        bio_h.push(h);
        let mut seen = HashSet::new();
        for (p, w) in ws {
            let attr = h.market_value_usd * w;
            add_bkt(
                &mut bm,
                p.modality.as_str().into(),
                || p.modality.label().into(),
                attr,
                h,
            );
            add_bkt(
                &mut bta,
                p.therapeutic_area.as_str().into(),
                || p.therapeutic_area.label().into(),
                attr,
                h,
            );
            if p.targets.is_empty() {
                continue;
            }
            let (per_t, mut pws) = (
                attr / Decimal::from(p.targets.len() as i64),
                BTreeSet::new(),
            );
            for t in &p.targets {
                let sym = t.hgnc_symbol.trim().to_ascii_uppercase();
                if sym.is_empty() {
                    continue;
                }
                let tnm = t.target_name.trim();
                add_bkt(
                    &mut bt,
                    sym.clone(),
                    || pick(tnm.is_empty(), sym.clone(), format!("{sym} — {tnm}")),
                    per_t,
                    h,
                );
                if seen.insert(sym.clone()) {
                    t2h.entry(sym)
                        .or_default()
                        .push((h.asset_id, h.market_value_usd));
                }
                pws.extend(
                    t.pathways
                        .iter()
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
            }
            if !pws.is_empty() {
                let per_p = attr / Decimal::from(pws.len() as i64);
                for pw in pws {
                    add_bkt(&mut bp, pw.clone(), || pw.clone(), per_p, h);
                }
            }
        }
    }

    let (mut ovs, mut ps) = (Vec::new(), HashMap::new());
    for i in 0..bio_h.len() {
        for j in (i + 1)..bio_h.len() {
            if let Some(pr) = compute_structural_biological_overlap(bio_h[i], bio_h[j]) {
                ps.insert((pr.asset_a_id, pr.asset_b_id), pr.overlap_score);
                ovs.push(pr);
            }
        }
    }
    ovs.sort_by(|a, b| {
        b.overlap_score
            .cmp(&a.overlap_score)
            .then_with(|| a.ticker_a.cmp(&b.ticker_a))
    });

    let n_eff = if bio_h.is_empty() || bio_nav <= Z {
        Z
    } else {
        let ws: Vec<_> = bio_h
            .iter()
            .map(|h| (h.asset_id, h.market_value_usd / bio_nav))
            .collect();
        let denom: Decimal = ws
            .iter()
            .enumerate()
            .flat_map(|(i, &(ii, wi))| {
                let ps_r = &ps;
                ws.iter().enumerate().map(move |(j, &(ij, wj))| {
                    wi * wj
                        * pick(
                            i == j,
                            Decimal::ONE,
                            ps_r.get(&(ii, ij))
                                .or_else(|| ps_r.get(&(ij, ii)))
                                .copied()
                                .unwrap_or(Z),
                        )
                })
            })
            .sum();
        if denom > Z {
            let mut v = (Decimal::ONE / denom).round_dp(2);
            v.rescale(2);
            v
        } else {
            dec!(0.00)
        }
    };
    let bw = |d| build_cat_win(d, today, total_nav_usd, holdings, rivals, &t2h);
    PortfolioMoaExposure {
        portfolio_id,
        total_nav_usd: total_nav_usd.round_dp(2),
        biotech_nav_usd: bio_nav.round_dp(2),
        biotech_nav_pct: pct1(bio_nav, total_nav_usd),
        effective_independent_bets: n_eff,
        nominal_biotech_count: bio_h.len(),
        by_target: fin_bkts(bt, total_nav_usd),
        by_pathway: fin_bkts(bp, total_nav_usd),
        by_modality: fin_bkts(bm, total_nav_usd),
        by_ta: fin_bkts(bta, total_nav_usd),
        catalyst_windows: CatalystExposureWindows {
            days_30: bw(30),
            days_90: bw(90),
            days_180: bw(180),
        },
        overlap_pairs: ovs,
    }
}

/// Deterministic biological shock stress test against portfolio holdings.
pub fn simulate_biological_shock(
    total_nav_usd: Decimal,
    holdings: &[HoldingMoaInput],
    spec: &BiologicalShockSpec,
    post_miss_cash_haircut_pct: Decimal,
) -> BiologicalShockResult {
    let (ku, kl, hc) = (
        spec.key.trim().to_ascii_uppercase(),
        spec.key.trim().to_ascii_lowercase(),
        (post_miss_cash_haircut_pct / dec!(100)).clamp(Z, Decimal::ONE),
    );
    let tks: Vec<_> = ku
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let (lbl, mult, pre, suf) = match spec.kind {
        TargetFailure => (
            format!("Target biology failure ({ku})"),
            dec!(0.75),
            format!("Exposed to target {ku}"),
            "",
        ),
        ModalityWarning => (
            format!("Modality FDA warning ({kl})"),
            dec!(0.30),
            format!("Exposed to modality {kl}"),
            "; 30% class overhang",
        ),
        RivalReadoutMiss => (
            format!("Rival readout miss ({ku})"),
            dec!(0.40),
            format!("Class read-through on {ku}"),
            "; 40% read-through haircut",
        ),
    };
    let (mut aff, mut tot_dd) = (Vec::new(), Z);
    for h in holdings.iter().filter(|h| h.market_value_usd > Z) {
        let hit: Decimal = active_prog_w(&h.programs)
            .iter()
            .filter(|(p, _)| match spec.kind {
                TargetFailure => p
                    .targets
                    .iter()
                    .any(|t| t.hgnc_symbol.eq_ignore_ascii_case(&ku)),
                ModalityWarning => {
                    p.modality.as_str().eq_ignore_ascii_case(&kl)
                        || p.modality.label().eq_ignore_ascii_case(&kl)
                }
                RivalReadoutMiss => p
                    .targets
                    .iter()
                    .any(|t| tks.iter().any(|k| t.hgnc_symbol.eq_ignore_ascii_case(k))),
            })
            .map(|(_, w)| *w)
            .sum::<Decimal>()
            .min(Decimal::ONE);
        if hit <= Z {
            continue;
        }
        let base_dd = h.market_value_usd * hit * mult;
        let dd = match h.cash_to_mcap_ratio {
            Some(r) => base_dd
                .min(
                    (h.market_value_usd
                        - (h.market_value_usd * r.clamp(Z, Decimal::ONE) * hc)
                            .min(h.market_value_usd))
                    .max(Z),
                )
                .round_dp(2),
            None => base_dd.round_dp(2),
        };
        if dd <= Z {
            continue;
        }
        tot_dd += dd;
        let pct_w = hit * dec!(100);
        aff.push(ShockAffectedHolding {
            asset_id: h.asset_id,
            ticker: h.ticker.clone(),
            current_value_usd: h.market_value_usd.round_dp(2),
            drawdown_usd: dd,
            drawdown_pct: pct1(dd, h.market_value_usd),
            reason: format!("{pre} ({pct_w:.0}% pipeline weight{suf})"),
        });
    }
    aff.sort_by_key(|a| std::cmp::Reverse(a.drawdown_usd));
    let tot_dd_p = if total_nav_usd > Z {
        (tot_dd * dec!(100) / total_nav_usd).round_dp(2)
    } else {
        Z
    };
    BiologicalShockResult {
        shock_label: lbl,
        total_drawdown_usd: tot_dd.round_dp(2),
        total_drawdown_pct: tot_dd_p,
        affected_holdings: aff,
    }
}

/// Evaluate pre-trade biological overlap when adding `notional_usd` to `candidate`.
pub fn evaluate_trade_moa_impact(
    portfolio_id: PortfolioId,
    total_nav_usd: Decimal,
    existing: &[HoldingMoaInput],
    cand: &HoldingMoaInput,
    notional_usd: Decimal,
    today: NaiveDate,
) -> TradeMoaOverlapCheck {
    let added = notional_usd.max(Z);
    let (proj_nav, prop_w, mut ovt, mut ovp) = (
        total_nav_usd + added,
        pct1(added, total_nav_usd + added),
        BTreeSet::new(),
        BTreeSet::new(),
    );
    for h in existing
        .iter()
        .filter(|h| h.asset_id != cand.asset_id && h.market_value_usd > Z)
    {
        if let Some(pr) = compute_structural_biological_overlap(h, cand)
            && !pr.opposite_action_neutralized
            && pr.overlap_score >= dec!(0.30)
        {
            ovt.extend(pr.shared_targets);
            ovp.extend(pr.shared_pathways);
        }
    }
    let mut proj = existing.to_vec();
    if let Some(ex) = proj.iter_mut().find(|h| h.asset_id == cand.asset_id) {
        ex.market_value_usd += added;
    } else {
        let mut a = cand.clone();
        a.market_value_usd = added;
        proj.push(a);
    }
    let pexp = compute_portfolio_moa_exposure(portfolio_id, proj_nav, &proj, &[], today);
    let ct: BTreeSet<_> = cand
        .programs
        .iter()
        .filter(|p| p.stage != Discontinued)
        .flat_map(|p| p.targets.iter().map(|t| t.hgnc_symbol.to_ascii_uppercase()))
        .collect();
    let ptp = pexp
        .by_target
        .iter()
        .filter(|b| ct.contains(&b.key))
        .map(|b| b.nav_pct)
        .max();
    let (ov_targets, ov_pathways): (Vec<_>, Vec<_>) =
        (ovt.into_iter().collect(), ovp.into_iter().collect());
    let hi_c = ptp.is_some_and(|p| p >= dec!(12));
    let has_warn = !ov_targets.is_empty() || (!ov_pathways.is_empty() && prop_w >= dec!(3)) || hi_c;
    let n_eff = pexp.effective_independent_bets;
    let warn = if !ov_targets.is_empty() {
        let (ts, ps) = (
            ov_targets.join(", "),
            ptp.map(|p| format!(" -> {p}% NAV")).unwrap_or_default(),
        );
        Some(format!(
            "Shares target {ts} with existing holding(s){ps} (N_eff {n_eff})."
        ))
    } else if hi_c {
        Some(format!(
            "Concentrates single target to {}% NAV (N_eff {n_eff}).",
            ptp.unwrap_or(Z)
        ))
    } else if !ov_pathways.is_empty() && has_warn {
        Some(format!(
            "Shares pathway {} with existing holding(s) (N_eff {n_eff}).",
            ov_pathways.join(", ")
        ))
    } else {
        None
    };
    TradeMoaOverlapCheck {
        asset_id: cand.asset_id,
        symbol: cand.ticker.clone(),
        proposed_weight_pct: prop_w,
        has_warning: has_warn,
        warning_summary: warn,
        overlapping_targets: ov_targets,
        overlapping_pathways: ov_pathways,
        projected_target_nav_pct: ptp,
        projected_effective_bets: n_eff,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_fixtures::ymd;

    fn mk_h(t: &str, v: i64, tgt: &str, act: TargetActionType, pw: &str) -> HoldingMoaInput {
        HoldingMoaInput {
            asset_id: AssetId::new(),
            ticker: t.into(),
            market_value_usd: Decimal::from(v),
            cash_to_mcap_ratio: Some(dec!(0.30)),
            programs: vec![ProgramExposureInput {
                program_id: DrugProgramId::new(),
                name: format!("{t}-101"),
                modality: DrugModality::SmallMolecule,
                therapeutic_area: TherapeuticArea::Cardiometabolic,
                stage: ProgramStage::Phase2,
                is_lead: true,
                estimated_value_usd: Some(dec!(500_000_000)),
                targets: vec![ProgramTargetExposureInput {
                    hgnc_symbol: tgt.into(),
                    target_name: tgt.into(),
                    action_type: act,
                    pathways: vec![pw.into()],
                }],
            }],
            upcoming_catalysts: Vec::new(),
        }
    }

    #[test]
    fn opposite_target_actions_yield_zero_structural_overlap() {
        let (ag, ant) = (
            mk_h("AG", 50_000, "GLP1R", Agonist, "Incretin"),
            mk_h("ANT", 50_000, "GLP1R", Antagonist, "Incretin"),
        );
        let pair = compute_structural_biological_overlap(&ag, &ant).unwrap();
        let exp = compute_portfolio_moa_exposure(
            PortfolioId::new(),
            dec!(100_000),
            &[ag, ant],
            &[],
            ymd(2026, 1, 1),
        );
        assert!(
            pair.overlap_score == dec!(0.00)
                && pair.opposite_action_neutralized
                && exp.effective_independent_bets == dec!(2.00)
        );
    }

    #[test]
    fn same_target_same_action_reduces_effective_bets_and_triggers_trade_warning() {
        let (a, b, today, pid) = (
            mk_h("VKTX", 50_000, "GLP1R", Agonist, "Incretin"),
            mk_h("GPCR", 50_000, "GLP1R", Agonist, "Incretin"),
            ymd(2026, 1, 1),
            PortfolioId::new(),
        );
        let exp =
            compute_portfolio_moa_exposure(pid, dec!(100_000), &[a.clone(), b.clone()], &[], today);
        let chk = evaluate_trade_moa_impact(pid, dec!(50_000), &[a], &b, dec!(25_000), today);
        assert!(
            exp.effective_independent_bets == dec!(1.08)
                && chk.has_warning
                && chk.overlapping_targets == vec!["GLP1R"]
        );
    }

    #[test]
    fn biological_shock_computes_drawdown() {
        let (a, b) = (
            mk_h("VKTX", 60_000, "GLP1R", Agonist, "Incretin"),
            mk_h("VRTX", 40_000, "CFTR", Modulator, "IonChannel"),
        );
        let r = simulate_biological_shock(
            dec!(100_000),
            &[a, b],
            &BiologicalShockSpec {
                kind: TargetFailure,
                key: "GLP1R".into(),
            },
            dec!(65),
        );
        assert!(
            (
                r.affected_holdings.len(),
                r.affected_holdings[0].ticker.as_str(),
                r.affected_holdings[0].drawdown_usd,
                r.affected_holdings[0].drawdown_pct,
                r.total_drawdown_usd,
                r.total_drawdown_pct
            ) == (
                1,
                "VKTX",
                dec!(45_000.00),
                dec!(75.0),
                dec!(45_000.00),
                dec!(45.00)
            )
        );
    }
}
