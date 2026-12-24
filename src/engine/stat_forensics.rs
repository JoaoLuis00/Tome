use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::{
    CensoringScenario, CensoringTippingPoint, CensoringTippingPointCell, EndpointHierarchy::*,
    EndpointType::*, FragilityResult, ReadoutAuditFlag, ReadoutEndpoint, ReadoutFlagSeverity::*,
    StatForensicsReport, WinnersCurseShrinkage,
};
use crate::engine::math::{dec_from_f64_dp, ln_gamma, norm_cdf, norm_inv, pick};

const DEFAULT_ALPHA: f64 = 0.05;
const EXCESS_PCTS: [i64; 4] = [20, 40, 60, 80];
const CTRL_PCTS: [i64; 4] = [0, 20, 40, 60];
const MAX_FRAGILITY_FLIPS: u32 = 1_000;

fn ln_fact(n: i64) -> f64 {
    if n <= 1 {
        0.0
    } else {
        ln_gamma((n + 1) as f64)
    }
}

fn ln_choose(n: i64, k: i64) -> f64 {
    if k < 0 || k > n {
        f64::NEG_INFINITY
    } else {
        ln_fact(n) - ln_fact(k) - ln_fact(n - k)
    }
}

/// Exact two-sided Fisher's exact test p-value for a 2×2 table (`drug`: a/b, `ctrl`: c/d).
pub fn fisher_exact_two_sided(a: i64, b: i64, c: i64, d: i64) -> f64 {
    if a < 0 || b < 0 || c < 0 || d < 0 {
        return 1.0;
    }
    let (Some(r1), Some(r2), Some(c1)) = (a.checked_add(b), c.checked_add(d), a.checked_add(c))
    else {
        return 1.0;
    };
    let Some(n) = r1.checked_add(r2) else {
        return 1.0;
    };
    if r1 == 0 || r2 == 0 || c1 == 0 || c1 == n {
        return 1.0;
    }
    let ln_den = ln_choose(n, c1);
    let ln_obs = ln_choose(r1, a) + ln_choose(r2, c) - ln_den;
    ((c1 - r2).max(0)..=r1.min(c1))
        .map(|k| ln_choose(r1, k) + ln_choose(r2, c1 - k) - ln_den)
        .filter(|&lp| lp <= ln_obs + 1e-12)
        .map(f64::exp)
        .sum::<f64>()
        .clamp(0.0, 1.0)
}

fn to_dec(val: f64, scale: u32) -> Decimal {
    dec_from_f64_dp(val, scale).unwrap_or(Decimal::ZERO)
}

fn eff_alpha(opt: Option<Decimal>) -> f64 {
    opt.and_then(|d| d.to_f64())
        .filter(|&a| a > 0.0 && a < 1.0)
        .unwrap_or(DEFAULT_ALPHA)
}

fn bin_counts(ep: &ReadoutEndpoint) -> Option<(i64, i64, i64, i64)> {
    let (dn, de, cn, ce) = (ep.drug_n?, ep.drug_events?, ep.ctrl_n?, ep.ctrl_events?);
    (dn > 0 && cn > 0 && (0..=dn).contains(&de) && (0..=cn).contains(&ce))
        .then_some((dn, de, cn, ce))
}

/// Computes exact iterative Fisher's exact test Fragility Index (FI) and Quotient (FQ).
pub fn compute_fragility(ep: &ReadoutEndpoint) -> Option<FragilityResult> {
    if ep.endpoint_type != Binary {
        return None;
    }
    let (dn, de, cn, ce) = bin_counts(ep)?;
    let (tot_n, alpha) = (dn.checked_add(cn)?, eff_alpha(ep.alpha_threshold));
    let (mut a, mut b, mut c, mut d) = (de, dn - de, ce, cn - ce);
    let base_p = fisher_exact_two_sided(a, b, c, d);
    let (mut cur_p, mut flips) = (base_p, 0u32);

    if base_p < alpha {
        let drug_hi = (a as f64 / dn as f64) > (c as f64 / cn as f64);
        while cur_p < alpha {
            let cands = if drug_hi {
                [(a > 0, a - 1, b + 1, c, d), (d > 0, a, b, c + 1, d - 1)]
            } else {
                [(b > 0, a + 1, b - 1, c, d), (c > 0, a, b, c - 1, d + 1)]
            };
            let Some((na, nb, nc, nd, np)) = cands
                .into_iter()
                .filter(|x| x.0)
                .map(|(_, aa, bb, cc, dd)| (aa, bb, cc, dd, fisher_exact_two_sided(aa, bb, cc, dd)))
                .max_by(|x, y| x.4.total_cmp(&y.4))
            else {
                break;
            };
            (a, b, c, d, cur_p) = (na, nb, nc, nd, np);
            flips = flips.saturating_add(1);
            if flips >= MAX_FRAGILITY_FLIPS || flips as i64 >= tot_n {
                break;
            }
        }
    }

    let (fq, dc) = (
        flips as f64 / tot_n as f64,
        ep.drug_censored.unwrap_or(0).max(0),
    );
    let ex_cens = dc > 0 && (flips as i64) < dc;
    let note = if base_p >= alpha {
        format!("Baseline exact Fisher p={base_p:.4} is already >= alpha ({alpha:.3}); FI=0.")
    } else if ex_cens {
        format!(
            "Flipping {flips} patient(s) pushes exact Fisher p from {base_p:.4} to {cur_p:.4} (>= {alpha:.3}), which is fewer than the {dc} drug-arm censored patients."
        )
    } else {
        format!(
            "Requires {flips} patient flip(s) (FQ={fq:.4}) to push exact Fisher p from {base_p:.4} to {cur_p:.4} (>= {alpha:.3})."
        )
    };
    Some(FragilityResult {
        fragility_index: flips,
        fragility_quotient: to_dec(fq, 6),
        baseline_p_value: to_dec(base_p, 6),
        perturbed_p_value: to_dec(cur_p, 6),
        total_n: tot_n,
        unstable_signal: flips <= 3 || ex_cens,
        exceeds_censored_flag: ex_cens,
        note,
    })
}

fn impute_cnt(cens: i64, pct: i64) -> i64 {
    pick(
        cens <= 0 || pct <= 0,
        0,
        ((cens as f64) * (pct as f64) / 100.0).round() as i64,
    )
}

fn z_from_p(p_opt: Option<Decimal>) -> Option<f64> {
    p_opt
        .and_then(|d| d.to_f64())
        .filter(|&p| p > 0.0 && p < 1.0)
        .map(|p| norm_inv(1.0 - p / 2.0).abs().max(1e-6))
}

fn tte_base(ep: &ReadoutEndpoint) -> Option<(f64, f64, f64, f64)> {
    let hr = ep
        .hazard_ratio?
        .to_f64()
        .filter(|&h| h > 0.0 && h.is_finite())?;
    let ln_hr = hr.ln();
    let se_ci = match (
        ep.ci_low.and_then(|d| d.to_f64()),
        ep.ci_high.and_then(|d| d.to_f64()),
    ) {
        (Some(lo), Some(hi)) if lo > 0.0 && hi > lo => {
            Some((hi.ln() - lo.ln()) / (2.0 * 1.959_963_984_540_054))
        }
        _ => None,
    };
    let se_p = z_from_p(ep.p_value)
        .filter(|_| ln_hr.abs() > 1e-9)
        .map(|z| ln_hr.abs() / z);
    let ev_p = match (ep.drug_events, ep.ctrl_events) {
        (Some(ed), Some(ec)) if ed > 0 && ec > 0 => Some((ed as f64, ec as f64)),
        _ => None,
    };
    let se0 = se_ci
        .or(se_p)
        .or_else(|| ev_p.map(|(ed, ec)| (1.0 / ed + 1.0 / ec).sqrt()))?;
    if !se0.is_finite() || se0 <= 0.0 {
        return None;
    }
    let (ed, ec) = ev_p.unwrap_or_else(|| {
        let tot = (4.0 / (se0 * se0)).clamp(10.0, 100_000.0);
        let ratio = match (ep.drug_n, ep.ctrl_n) {
            (Some(dn), Some(cn)) if dn > 0 && cn > 0 => hr * (dn as f64 / cn as f64),
            _ => hr,
        };
        let ece = (tot / (1.0 + ratio)).max(1.0);
        ((tot - ece).max(1.0), ece)
    });
    Some((hr, se0, ed, ec))
}

/// Computes the 2D Informative-Censoring Tipping-Point Matrix for binary and TTE readouts.
pub fn compute_censoring_tipping_point(ep: &ReadoutEndpoint) -> Option<CensoringTippingPoint> {
    if ep.endpoint_type == Continuous {
        return None;
    }
    let (dc, cc) = (
        ep.drug_censored?.max(0),
        ep.ctrl_censored.unwrap_or(0).max(0),
    );
    if dc == 0 && cc == 0 {
        return None;
    }
    let alpha = eff_alpha(ep.alpha_threshold);
    type ImpEval<'a> = Box<dyn Fn(i64, i64) -> (Decimal, Option<Decimal>, bool) + 'a>;
    let eval: ImpEval<'_> = match ep.endpoint_type {
        Binary => {
            let (dn, de, cn, ce) = bin_counts(ep)?;
            let hib = ep.higher_is_better;
            Box::new(move |id, ic| {
                let (aa, ab, ac, ad) = if hib {
                    (de, (dn - de) + id, ce, (cn - ce) + ic)
                } else {
                    (
                        de + id,
                        (dn - de - id).max(0),
                        ce + ic,
                        (cn - ce - ic).max(0),
                    )
                };
                let (p, dr, cr) = (
                    fisher_exact_two_sided(aa, ab, ac, ad),
                    aa as f64 / (aa + ab).max(1) as f64,
                    ac as f64 / (ac + ad).max(1) as f64,
                );
                let ok = pick(hib, dr > cr, dr < cr);
                (to_dec(p, 6), None, p >= alpha || !ok)
            })
        }
        TimeToEvent => {
            let (hr0, se0, ed0, ec0) = tte_base(ep)?;
            Box::new(move |id, ic| {
                let (ed, ec) = (ed0 + id.max(0) as f64, ec0 + ic.max(0) as f64);
                let (ahr, ase) = (
                    hr0 * (ed / ed0) / (ec / ec0),
                    se0 * ((1.0 / ed + 1.0 / ec) / (1.0 / ed0 + 1.0 / ec0)).sqrt(),
                );
                let ap = (2.0 * (1.0 - norm_cdf(ahr.ln().abs() / ase.max(1e-9)))).clamp(0.0, 1.0);
                (
                    to_dec(ap, 6),
                    Some(to_dec(ahr, 4)),
                    ap >= alpha || (hr0 < 1.0 && ahr >= 1.0),
                )
            })
        }
        Continuous => return None,
    };

    let (diff_cens, mut grid) = (dc - cc, Vec::with_capacity(16));
    let excess_pos = diff_cens.max(0);
    let excess_scenarios: Vec<_> = EXCESS_PCTS
        .iter()
        .map(|&pct| {
            let id = impute_cnt(excess_pos, pct);
            let (p, hr, broken) = eval(id, 0);
            CensoringScenario {
                excess_event_assumption_pct: Decimal::from(pct),
                imputed_drug_events: id,
                adjusted_p_value: p,
                adjusted_hazard_ratio: hr,
                significance_broken: broken,
            }
        })
        .collect();
    for &dp in &EXCESS_PCTS {
        let id = impute_cnt(dc, dp);
        for &cp in &CTRL_PCTS {
            let ic = impute_cnt(cc, cp);
            let (p, hr, broken) = eval(id, ic);
            grid.push(CensoringTippingPointCell {
                drug_assumption_pct: Decimal::from(dp),
                ctrl_assumption_pct: Decimal::from(cp),
                imputed_drug_events: id,
                imputed_ctrl_events: ic,
                adjusted_p_value: p,
                adjusted_hazard_ratio: hr,
                significance_broken: broken,
            });
        }
    }
    let min_pct = excess_scenarios
        .iter()
        .find(|s| s.significance_broken)
        .map(|s| s.excess_event_assumption_pct);
    let note = if diff_cens <= 0 {
        format!("No excess drug-arm censoring (drug={dc}, ctrl={cc}, diff={diff_cens}).")
    } else if let Some(m) = min_pct {
        format!(
            "Differential censoring (+{diff_cens} drug vs ctrl) breaks significance once {m}% of excess censored drug patients are imputed as events/progressions."
        )
    } else {
        format!(
            "Signal survives even 80% progression imputation across +{diff_cens} excess drug-arm censored patients."
        )
    };
    Some(CensoringTippingPoint {
        drug_censored: dc,
        ctrl_censored: cc,
        differential_censored: diff_cens,
        excess_scenarios,
        grid,
        tipping_point_reached: min_pct.is_some(),
        min_breaking_excess_pct: min_pct,
        note,
    })
}

fn eb_shrink(z_abs: f64, eff_n: f64) -> f64 {
    let (snr_sq, en) = ((z_abs * z_abs - 1.0).max(0.25), eff_n.max(1.0));
    ((snr_sq / (snr_sq + 1.0)) * (0.75 + 0.25 * (en / (en + 50.0)))).clamp(0.15, 0.98)
}

/// Computes Empirical Bayesian Phase 2→3 Winner's Curse shrinkage and implied Phase 3 power.
pub fn compute_winners_curse(ep: &ReadoutEndpoint) -> Option<WinnersCurseShrinkage> {
    let a3 = eff_alpha(ep.planned_phase3_alpha.or(ep.alpha_threshold));
    let (z_a, z_80, z_90, n3_opt) = (
        norm_inv(1.0 - a3 / 2.0),
        norm_inv(0.80),
        norm_inv(0.90),
        ep.planned_phase3_n.filter(|&n| n >= 4),
    );
    let mk = |m: &str,
              obs_deb_sh_z: (f64, f64, f64, f64),
              r80_90: (i64, i64),
              pwr: Option<Decimal>,
              note: String| WinnersCurseShrinkage {
        effect_metric: m.into(),
        observed_effect_size: to_dec(obs_deb_sh_z.0, 4),
        debiased_effect_size: to_dec(obs_deb_sh_z.1, 4),
        shrinkage_factor: to_dec(obs_deb_sh_z.2, 4),
        observed_z_score: to_dec(obs_deb_sh_z.3, 3),
        true_required_phase3_n_80: r80_90.0,
        true_required_phase3_n_90: r80_90.1,
        planned_phase3_n: ep.planned_phase3_n,
        implied_phase3_power: pwr,
        underpowered_phase3_flag: pwr.is_some_and(|p| p < dec!(0.80)),
        note,
    };

    match ep.endpoint_type {
        Binary => {
            let (dn, de, cn, ce) = bin_counts(ep)?;
            let (pd, pc) = (de as f64 / dn as f64, ce as f64 / cn as f64);
            let raw = pick(ep.higher_is_better, pd - pc, pc - pd);
            let abs = raw.abs();
            if abs < 1e-6 {
                return None;
            }
            let se2 = ((pd * (1.0 - pd)) / dn as f64 + (pc * (1.0 - pc)) / cn as f64)
                .sqrt()
                .max(1e-6);
            let (z_obs, n2) = (abs / se2, (dn + cn) as f64);
            let s = eb_shrink(z_obs, n2);
            let (deb_s, deb_a) = (raw * s, abs * s);
            let (pd_d, pc_c) = (
                pick(ep.higher_is_better, pc + deb_s, pc - deb_s).clamp(0.001, 0.999),
                pc.clamp(0.001, 0.999),
            );
            let (pb, vs) = (
                0.5 * (pc_c + pd_d),
                pc_c * (1.0 - pc_c) + pd_d * (1.0 - pd_d),
            );
            let req = |zb: f64| {
                (2.0 * ((z_a * (2.0 * pb * (1.0 - pb)).sqrt() + zb * vs.sqrt()).powi(2)
                    / (deb_a * deb_a))
                    .ceil())
                .clamp(4.0, 1_000_000.0) as i64
            };
            let pwr = n3_opt.map(|n3| {
                to_dec(
                    norm_cdf(deb_a / (vs / (n3 as f64 / 2.0)).sqrt().max(1e-9) - z_a)
                        .clamp(0.0, 1.0),
                    4,
                )
            });
            let (r80, r90, sp) = (req(z_80), req(z_90), (1.0 - s) * 100.0);
            Some(mk(
                "risk_difference",
                (raw, deb_s, s, z_obs),
                (r80, r90),
                pwr,
                format!(
                    "Observed risk diff {raw:+.3} (z={z_obs:.2}, N={n2:.0}) shrunk by {sp:.1}% to {deb_s:+.3}; requires N={r80} (80% power) / N={r90} (90% power) at alpha={a3:.3}."
                ),
            ))
        }
        TimeToEvent => {
            let (hr0, se0, ed0, ec0) = tte_base(ep)?;
            let ln_hr = hr0.ln();
            if ln_hr.abs() < 1e-6 {
                return None;
            }
            let (z_obs, evs) = (ln_hr.abs() / se0, ed0 + ec0);
            let n2 = match (ep.drug_n, ep.ctrl_n) {
                (Some(dn), Some(cn)) if dn > 0 && cn > 0 => Some((dn + cn) as f64),
                _ => None,
            };
            let s = eb_shrink(z_obs, n2.unwrap_or(evs));
            let (deb_ln, deb_hr) = (ln_hr * s, (ln_hr * s).exp());
            let ef = n2
                .filter(|&n| n > 0.0)
                .map_or(0.65, |n| (evs / n).clamp(0.15, 0.95));
            let req = |zb: f64| {
                (((4.0 * (z_a + zb).powi(2)) / (deb_ln * deb_ln)) / ef)
                    .ceil()
                    .clamp(10.0, 1_000_000.0) as i64
            };
            let pwr = n3_opt.map(|n3| {
                to_dec(
                    norm_cdf(deb_ln.abs() * (n3 as f64 * ef).sqrt() / 2.0 - z_a).clamp(0.0, 1.0),
                    4,
                )
            });
            let (r80, r90, sp, ep_pct) = (req(z_80), req(z_90), (1.0 - s) * 100.0, ef * 100.0);
            Some(mk(
                "hazard_ratio",
                (hr0, deb_hr, s, z_obs),
                (r80, r90),
                pwr,
                format!(
                    "Observed HR={hr0:.3} (z={z_obs:.2}, events={evs:.0}) shrunk by {sp:.1}% to debiased HR={deb_hr:.3}; requires N={r80} (80% power) / N={r90} (90% power) assuming {ep_pct:.0}% event maturity."
                ),
            ))
        }
        Continuous => {
            let (eff, dn, cn) = (
                ep.effect_size?
                    .to_f64()
                    .filter(|e| e.is_finite() && e.abs() >= 1e-6)?,
                ep.drug_n?,
                ep.ctrl_n?,
            );
            if dn <= 0 || cn <= 0 {
                return None;
            }
            let n2 = (dn + cn) as f64;
            let se2 = ep
                .standard_error
                .and_then(|d| d.to_f64())
                .filter(|&s| s > 0.0 && s.is_finite())
                .or_else(|| z_from_p(ep.p_value).map(|z| eff.abs() / z))?;
            let (z_obs, s) = (eff.abs() / se2, eb_shrink(eff.abs() / se2, n2));
            let (deb, fs2) = (eff * s, se2 * se2 * n2);
            let req = |zb: f64| {
                ((fs2 * (z_a + zb).powi(2)) / (deb * deb))
                    .ceil()
                    .clamp(4.0, 1_000_000.0) as i64
            };
            let pwr = n3_opt.map(|n3| {
                to_dec(
                    norm_cdf(deb.abs() / (fs2 / n3 as f64).sqrt().max(1e-9) - z_a).clamp(0.0, 1.0),
                    4,
                )
            });
            let (r80, r90, sp) = (req(z_80), req(z_90), (1.0 - s) * 100.0);
            Some(mk(
                "mean_difference",
                (eff, deb, s, z_obs),
                (r80, r90),
                pwr,
                format!(
                    "Observed continuous effect {eff:+.3} (z={z_obs:.2}, N={n2:.0}) shrunk by {sp:.1}% to {deb:+.3}; requires N={r80} (80% power) / N={r90} (90% power)."
                ),
            ))
        }
    }
}

/// Runs the full adversarial statistical forensics suite on a single `ReadoutEndpoint`.
pub fn audit_readout_endpoint(ep: &ReadoutEndpoint) -> StatForensicsReport {
    let (frag, tp, wc, mut flags) = (
        compute_fragility(ep),
        compute_censoring_tipping_point(ep),
        compute_winners_curse(ep),
        Vec::new(),
    );
    let mut push = |c: &str, sv, t: String, d: String| {
        flags.push(ReadoutAuditFlag {
            code: c.into(),
            severity: sv,
            title: t,
            detail: d,
        })
    };

    if let Some(ref f) = frag {
        let fi = f.fragility_index;
        if fi <= 1 {
            push(
                "FRAGILITY_INDEX_CRITICAL",
                Critical,
                format!("Extreme Fragility (FI={fi})"),
                f.note.clone(),
            );
        } else if fi <= 3 {
            push(
                "FRAGILITY_INDEX_LOW",
                Warning,
                format!("Low Fragility Index (FI={fi})"),
                f.note.clone(),
            );
        }
        if f.exceeds_censored_flag {
            let dc = ep.drug_censored.unwrap_or(0);
            push(
                "CENSORING_EXCEEDS_FRAGILITY",
                Critical,
                "Drug-Arm Censoring Exceeds Fragility Index".into(),
                format!(
                    "FI={fi} is smaller than drug-arm censored/lost-to-follow-up count ({dc}); missing outcomes alone can flip significance."
                ),
            );
        }
    }
    if let Some(ref t) = tp
        && let Some(m) = t.min_breaking_excess_pct
    {
        push(
            "INFORMATIVE_CENSORING_TIPPING_POINT",
            pick(m <= dec!(40), Critical, Warning),
            format!("Censoring Tipping Point Reached at {m}%"),
            t.note.clone(),
        );
    }
    if let Some(ref w) = wc
        && w.underpowered_phase3_flag
        && let Some(pwr) = w.implied_phase3_power
    {
        let (pct, pn, deb, r80) = (
            pwr.to_f64().unwrap_or(0.0) * 100.0,
            w.planned_phase3_n.unwrap_or(0),
            w.debiased_effect_size,
            w.true_required_phase3_n_80,
        );
        push(
            "PHASE3_UNDERPOWERED_POST_SHRINKAGE",
            pick(pwr < dec!(0.60), Critical, Warning),
            format!("Phase 3 Underpowered Post-Shrinkage ({pct:.1}% power)"),
            format!(
                "Planned Phase 3 N={pn} has only {pct:.1}% power for debiased effect {deb}; requires N={r80} for 80% power."
            ),
        );
    }
    if ep.hierarchy == BiomarkerSubgroup {
        let sub = ep.subgroup_label.as_deref().unwrap_or(&ep.endpoint_name);
        push(
            "BIOMARKER_SUBGROUP_WINNERS_CURSE",
            Warning,
            "Biomarker Subgroup Replication Risk".into(),
            format!(
                "Subgroup readout ({sub}) carries elevated multiplicity and Winner's Curse risk unless pre-specified with alpha control."
            ),
        );
    }
    let grade = if frag.is_none() && tp.is_none() && wc.is_none() {
        "InsufficientData"
    } else if flags.iter().any(|f| f.severity == Critical) {
        "Fragile"
    } else if flags.iter().any(|f| f.severity == Warning) {
        "Caution"
    } else {
        "Robust"
    }
    .into();
    StatForensicsReport {
        endpoint_id: ep.id,
        readout_id: ep.readout_id,
        endpoint_name: ep.endpoint_name.clone(),
        hierarchy: ep.hierarchy,
        endpoint_type: ep.endpoint_type,
        subgroup_label: ep.subgroup_label.clone(),
        fragility: frag,
        censoring_tipping_point: tp,
        winners_curse: wc,
        flags,
        overall_risk_grade: grade,
    }
}

/// Runs adversarial statistical forensics across all 1-to-N endpoints of a readout.
pub fn audit_readout_endpoints(endpoints: &[ReadoutEndpoint]) -> Vec<StatForensicsReport> {
    endpoints.iter().map(audit_readout_endpoint).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::TrialReadoutId;

    fn bin_ep(nm: &str, c: (i64, i64, i64, i64)) -> ReadoutEndpoint {
        ReadoutEndpoint {
            readout_id: TrialReadoutId::new(),
            endpoint_name: nm.into(),
            hierarchy: Primary,
            endpoint_type: Binary,
            higher_is_better: true,
            drug_n: Some(c.1),
            drug_events: Some(c.0),
            ctrl_n: Some(c.3),
            ctrl_events: Some(c.2),
            ..Default::default()
        }
    }

    fn tte_ep(
        nm: &str,
        ev: (i64, i64, i64, i64),
        ci: (Decimal, Decimal, Decimal),
    ) -> ReadoutEndpoint {
        ReadoutEndpoint {
            readout_id: TrialReadoutId::new(),
            endpoint_name: nm.into(),
            hierarchy: Primary,
            endpoint_type: TimeToEvent,
            drug_n: Some(ev.0),
            drug_events: Some(ev.1),
            ctrl_n: Some(ev.2),
            ctrl_events: Some(ev.3),
            hazard_ratio: Some(ci.0),
            ci_low: Some(ci.1),
            ci_high: Some(ci.2),
            ..Default::default()
        }
    }

    #[test]
    fn fisher_exact_matches_known_exact_values() {
        for ((a, b, c, d), exp) in [
            ((21, 29, 11, 39), 0.052_825_5),
            ((22, 28, 11, 39), 0.032_654_0),
            ((21, 29, 10, 40), 0.029_744_7),
        ] {
            let p = fisher_exact_two_sided(a, b, c, d);
            assert!((p - exp).abs() < 1e-5, "expected ~{exp}, got {p}");
        }
    }

    #[test]
    fn phase2b_orr_21_50_vs_11_50_fragility_boundary_and_fi_1() {
        let ep_s = bin_ep("ORR (Phase 2b)", (21, 50, 11, 50));
        let fs = compute_fragility(&ep_s).unwrap();
        assert!(fs.fragility_index == 0 && fs.unstable_signal && fs.baseline_p_value > dec!(0.05));

        let ep_p2 = ReadoutEndpoint {
            alpha_threshold: Some(dec!(0.08)),
            ..ep_s
        };
        let fp2 = compute_fragility(&ep_p2).unwrap();
        assert!(
            (fp2.fragility_index, fp2.fragility_quotient) == (1, dec!(0.01))
                && fp2.unstable_signal
                && fp2.perturbed_p_value >= dec!(0.08)
        );

        let f1 = compute_fragility(&bin_ep("ORR (22/50 vs 11/50)", (22, 50, 11, 50))).unwrap();
        assert!(
            (f1.fragility_index, f1.fragility_quotient) == (1, dec!(0.01))
                && f1.unstable_signal
                && f1.baseline_p_value < dec!(0.05)
                && f1.perturbed_p_value >= dec!(0.05)
        );
    }

    #[test]
    fn high_fi_robust_binary_readout() {
        let ep = ReadoutEndpoint {
            drug_censored: Some(4),
            ctrl_censored: Some(3),
            planned_phase3_n: Some(500),
            ..bin_ep("CR Rate (Phase 3)", (160, 250, 80, 250))
        };
        let r = audit_readout_endpoint(&ep);
        let (f, tp) = (r.fragility.unwrap(), r.censoring_tipping_point.unwrap());
        assert!(
            f.fragility_index >= 25
                && !f.unstable_signal
                && !f.exceeds_censored_flag
                && !tp.tipping_point_reached
                && tp.min_breaking_excess_pct.is_none()
                && r.overall_risk_grade == "Robust"
        );
    }

    #[test]
    fn censoring_exceeds_fragility_flags_unstable_even_when_fi_gt_3() {
        let r = audit_readout_endpoint(&ReadoutEndpoint {
            drug_censored: Some(12),
            ctrl_censored: Some(2),
            ..bin_ep("ORR with High LTFU", (45, 100, 25, 100))
        });
        let f = r.fragility.unwrap();
        assert!(
            f.fragility_index > 3
                && f.exceeds_censored_flag
                && f.unstable_signal
                && r.flags
                    .iter()
                    .any(|x| x.code == "CENSORING_EXCEEDS_FRAGILITY")
                && r.overall_risk_grade == "Fragile"
        );
    }

    #[test]
    fn differential_censoring_breaks_tte_significance_in_2d_matrix() {
        let tp = compute_censoring_tipping_point(&ReadoutEndpoint {
            drug_censored: Some(28),
            ctrl_censored: Some(8),
            p_value: Some(dec!(0.028)),
            ..tte_ep(
                "PFS (BICR)",
                (100, 52, 100, 74),
                (dec!(0.68), dec!(0.48), dec!(0.96)),
            )
        })
        .unwrap();
        assert!(
            (
                tp.differential_censored,
                tp.excess_scenarios.len(),
                tp.grid.len()
            ) == (20, 4, 16)
        );
        assert!(
            tp.tipping_point_reached && tp.min_breaking_excess_pct.is_some_and(|p| p <= dec!(40))
        );
        let hrs: Vec<_> = tp
            .excess_scenarios
            .iter()
            .map(|s| s.adjusted_hazard_ratio.unwrap())
            .collect();
        assert!(hrs.windows(2).all(|w| w[1] > w[0]));
        let c0 = tp
            .grid
            .iter()
            .find(|c| c.drug_assumption_pct == dec!(60) && c.ctrl_assumption_pct == dec!(0))
            .unwrap();
        let c60 = tp
            .grid
            .iter()
            .find(|c| c.drug_assumption_pct == dec!(60) && c.ctrl_assumption_pct == dec!(60))
            .unwrap();
        assert!(c60.adjusted_hazard_ratio < c0.adjusted_hazard_ratio);
    }

    #[test]
    fn tte_winners_curse_shrinkage_exposes_underpowered_phase3() {
        let wc = compute_winners_curse(&ReadoutEndpoint {
            planned_phase3_n: Some(240),
            planned_phase3_alpha: Some(dec!(0.05)),
            ..tte_ep(
                "PFS (Phase 2)",
                (60, 40, 60, 58),
                (dec!(0.62), dec!(0.40), dec!(0.96)),
            )
        })
        .unwrap();
        assert!(
            (wc.effect_metric.as_str(), wc.observed_effect_size) == ("hazard_ratio", dec!(0.62))
        );
        assert!(
            wc.debiased_effect_size > dec!(0.62)
                && wc.debiased_effect_size < dec!(1.0)
                && wc.shrinkage_factor > Decimal::ZERO
                && wc.shrinkage_factor < Decimal::ONE
        );
        assert!(
            wc.true_required_phase3_n_90 > wc.true_required_phase3_n_80
                && wc.implied_phase3_power.unwrap() < dec!(0.80)
                && wc.underpowered_phase3_flag
        );
    }

    #[test]
    fn multi_endpoint_audit_handles_hierarchy_and_continuous_endpoints() {
        let rid = TrialReadoutId::new();
        let rs = audit_readout_endpoints(&[
            ReadoutEndpoint {
                readout_id: rid,
                planned_phase3_n: Some(400),
                ..bin_ep("Primary ORR", (66, 120, 36, 120))
            },
            ReadoutEndpoint {
                readout_id: rid,
                endpoint_name: "ADAS-Cog13 Change".into(),
                hierarchy: KeySecondary,
                endpoint_type: Continuous,
                drug_n: Some(120),
                ctrl_n: Some(120),
                effect_size: Some(dec!(-1.8)),
                standard_error: Some(dec!(0.65)),
                planned_phase3_n: Some(600),
                ..Default::default()
            },
            ReadoutEndpoint {
                readout_id: rid,
                hierarchy: BiomarkerSubgroup,
                subgroup_label: Some("PD-L1 TPS >= 50%".into()),
                ..bin_ep("PD-L1 High Subgroup", (16, 30, 7, 30))
            },
        ]);
        assert!(
            rs.len() == 3
                && rs[0].overall_risk_grade == "Robust"
                && rs[1].fragility.is_none()
                && rs[1].winners_curse.is_some()
                && rs[2]
                    .flags
                    .iter()
                    .any(|f| f.code == "BIOMARKER_SUBGROUP_WINNERS_CURSE")
        );
    }

    #[test]
    fn fragility_handles_i64_overflow_and_caps_flip_iterations() {
        assert!(compute_fragility(&bin_ep("Overflow Test", (10, i64::MAX, 1, 10))).is_none());
        assert_eq!(fisher_exact_two_sided(i64::MAX, 1, 1, 1), 1.0);
        assert_eq!(
            compute_fragility(&bin_ep("Large N Cap", (2_800, 3_000, 200, 3_000)))
                .unwrap()
                .fragility_index,
            MAX_FRAGILITY_FLIPS
        );
    }
}
