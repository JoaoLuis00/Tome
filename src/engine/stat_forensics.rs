//! Phase 9A pure engine logic: Adversarial Statistical & Multi-Endpoint Forensics.
//!
//! 1. Exact iterative Fisher's exact test Fragility Index (FI) & Fragility Quotient (FQ)
//!    for binary clinical endpoints.
//! 2. 2D Informative-Censoring Tipping-Point Matrix for binary and time-to-event (TTE)
//!    readouts across differential dropout assumptions (20% / 40% / 60% / 80%).
//! 3. Empirical Bayesian Phase 2→3 Winner's Curse shrinkage estimator and true
//!    Phase 3 power / required sample size (80% & 90% power).
//!
//! Zero I/O. Numerical solvers (Lanczos log-gamma, Fisher's exact hypergeometric tail,
//! normal CDF/inverse) use `f64` internally and convert all API-facing outputs back
//! to `rust_decimal::Decimal`.

use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::{
    CensoringScenario, CensoringTippingPoint, CensoringTippingPointCell, EndpointHierarchy,
    EndpointType, FragilityResult, ReadoutAuditFlag, ReadoutEndpoint, ReadoutFlagSeverity,
    StatForensicsReport, WinnersCurseShrinkage,
};

const DEFAULT_ALPHA: f64 = 0.05;
const EXCESS_ASSUMPTION_PCTS: [i64; 4] = [20, 40, 60, 80];
const CTRL_ASSUMPTION_PCTS: [i64; 4] = [0, 20, 40, 60];
const DEFAULT_TTE_EVENT_FRACTION: f64 = 0.65;

// ── Numerical Primitives (Internal f64 -> Decimal) ─────────────────────────

/// Standard normal CDF Φ(x) via Abramowitz & Stegun 7.1.26.
fn norm_cdf(x: f64) -> f64 {
    if x.is_nan() {
        return 0.5;
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.3275911 * z);
    let poly = t
        * (0.254829592
            + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    let erf = 1.0 - poly * (-z * z).exp();
    0.5 * (1.0 + sign * erf)
}

/// Inverse standard normal CDF Φ⁻¹(p) via Acklam's rational approximation.
fn norm_inv(p: f64) -> f64 {
    let p = p.clamp(1e-12, 1.0 - 1e-12);
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    }
}

/// Log-Gamma via Lanczos approximation (g=7, n=9).
fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if z < 0.5 {
        std::f64::consts::PI.ln() - (std::f64::consts::PI * z).sin().ln() - ln_gamma(1.0 - z)
    } else {
        let z = z - 1.0;
        let mut x = COEFFS[0];
        for (i, &c) in COEFFS.iter().enumerate().skip(1) {
            x += c / (z + i as f64);
        }
        let t = z + 7.5;
        0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + x.ln()
    }
}

fn ln_factorial(n: i64) -> f64 {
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
        ln_factorial(n) - ln_factorial(k) - ln_factorial(n - k)
    }
}

/// Exact two-sided Fisher's exact test p-value for a 2×2 contingency table:
/// - Row 1 (drug): `a` events, `b` non-events
/// - Row 2 (ctrl): `c` events, `d` non-events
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

    let ln_denom = ln_choose(n, c1);
    let ln_p_obs = ln_choose(r1, a) + ln_choose(r2, c) - ln_denom;

    let lo = (c1 - r2).max(0);
    let hi = r1.min(c1);
    let mut sum = 0.0;
    for k in lo..=hi {
        let ln_p = ln_choose(r1, k) + ln_choose(r2, c1 - k) - ln_denom;
        // Include symmetric or equal-probability tails despite 1-ULP rounding.
        if ln_p <= ln_p_obs + 1e-12 {
            sum += ln_p.exp();
        }
    }
    sum.clamp(0.0, 1.0)
}

fn to_dec_rounded(val: f64, scale: u32) -> Decimal {
    if !val.is_finite() {
        return Decimal::ZERO;
    }
    Decimal::from_f64(val)
        .unwrap_or(Decimal::ZERO)
        .round_dp(scale)
}

fn effective_alpha(alpha_opt: Option<Decimal>) -> f64 {
    alpha_opt
        .and_then(|d| d.to_f64())
        .filter(|&a| a > 0.0 && a < 1.0)
        .unwrap_or(DEFAULT_ALPHA)
}

// ── 1. Exact Iterative Fisher's Exact Fragility Index ──────────────────────

const MAX_FRAGILITY_FLIPS: u32 = 1_000;

/// Computes exact iterative Fisher's exact test Fragility Index (FI) and
/// Fragility Quotient (FQ = FI / total_n) for a binary readout endpoint.
pub fn compute_fragility(endpoint: &ReadoutEndpoint) -> Option<FragilityResult> {
    if endpoint.endpoint_type != EndpointType::Binary {
        return None;
    }
    let drug_n = endpoint.drug_n?;
    let drug_events = endpoint.drug_events?;
    let ctrl_n = endpoint.ctrl_n?;
    let ctrl_events = endpoint.ctrl_events?;

    if drug_n <= 0 || ctrl_n <= 0 || drug_events < 0 || ctrl_events < 0 {
        return None;
    }
    if drug_events > drug_n || ctrl_events > ctrl_n {
        return None;
    }

    let total_n = drug_n.checked_add(ctrl_n)?;
    let alpha = effective_alpha(endpoint.alpha_threshold);

    let mut a = drug_events;
    let mut b = drug_n - drug_events;
    let mut c = ctrl_events;
    let mut d = ctrl_n - ctrl_events;

    let baseline_p = fisher_exact_two_sided(a, b, c, d);
    let mut current_p = baseline_p;
    let mut flips: u32 = 0;

    if baseline_p < alpha {
        let drug_rate_higher = (a as f64 / drug_n as f64) > (c as f64 / ctrl_n as f64);

        while current_p < alpha {
            // Evaluate single-patient outcome flips that move arm rates closer together,
            // choosing the minimum-perturbation step that maximizes p-value.
            let mut best_next: Option<(i64, i64, i64, i64, f64)> = None;

            if drug_rate_higher {
                if a > 0 {
                    let p1 = fisher_exact_two_sided(a - 1, b + 1, c, d);
                    best_next = Some((a - 1, b + 1, c, d, p1));
                }
                if d > 0 {
                    let p2 = fisher_exact_two_sided(a, b, c + 1, d - 1);
                    if best_next.is_none_or(|(_, _, _, _, bp)| p2 > bp) {
                        best_next = Some((a, b, c + 1, d - 1, p2));
                    }
                }
            } else {
                if b > 0 {
                    let p1 = fisher_exact_two_sided(a + 1, b - 1, c, d);
                    best_next = Some((a + 1, b - 1, c, d, p1));
                }
                if c > 0 {
                    let p2 = fisher_exact_two_sided(a, b, c - 1, d + 1);
                    if best_next.is_none_or(|(_, _, _, _, bp)| p2 > bp) {
                        best_next = Some((a, b, c - 1, d + 1, p2));
                    }
                }
            }

            let Some((na, nb, nc, nd, np)) = best_next else {
                break;
            };
            a = na;
            b = nb;
            c = nc;
            d = nd;
            current_p = np;
            flips = flips.saturating_add(1);

            if flips >= MAX_FRAGILITY_FLIPS || flips as i64 >= total_n {
                break;
            }
        }
    }

    let fq = flips as f64 / total_n as f64;
    let drug_censored = endpoint.drug_censored.unwrap_or(0).max(0);
    let exceeds_censored_flag = drug_censored > 0 && (flips as i64) < drug_censored;
    let unstable_signal = flips <= 3 || exceeds_censored_flag;

    let note = if baseline_p >= alpha {
        format!("Baseline exact Fisher p={baseline_p:.4} is already >= alpha ({alpha:.3}); FI=0.")
    } else if exceeds_censored_flag {
        format!(
            "Flipping {flips} patient(s) pushes exact Fisher p from {baseline_p:.4} to {current_p:.4} (>= {alpha:.3}), which is fewer than the {drug_censored} drug-arm censored patients."
        )
    } else {
        format!(
            "Requires {flips} patient flip(s) (FQ={fq:.4}) to push exact Fisher p from {baseline_p:.4} to {current_p:.4} (>= {alpha:.3})."
        )
    };

    Some(FragilityResult {
        fragility_index: flips,
        fragility_quotient: to_dec_rounded(fq, 6),
        baseline_p_value: to_dec_rounded(baseline_p, 6),
        perturbed_p_value: to_dec_rounded(current_p, 6),
        total_n,
        unstable_signal,
        exceeds_censored_flag,
        note,
    })
}

// ── 2. 2D Informative-Censoring Tipping-Point Matrix ───────────────────────

fn impute_count(censored: i64, pct: i64) -> i64 {
    if censored <= 0 || pct <= 0 {
        return 0;
    }
    ((censored as f64) * (pct as f64) / 100.0).round() as i64
}

#[derive(Clone, Copy)]
struct BinaryArmCounts {
    drug_n: i64,
    drug_events: i64,
    ctrl_n: i64,
    ctrl_events: i64,
    higher_is_better: bool,
}

/// Evaluates adjusted binary Fisher's exact p-value when `imputed_drug` and `imputed_ctrl`
/// censored patients are imputed as unfavorable outcomes (non-responders if `higher_is_better`,
/// or progressions/events if `!higher_is_better`).
fn evaluate_binary_imputation(
    counts: BinaryArmCounts,
    imputed_drug: i64,
    imputed_ctrl: i64,
    alpha: f64,
) -> (f64, bool) {
    let (adj_a, adj_b, adj_c, adj_d) = if counts.higher_is_better {
        // Response endpoint (e.g., ORR): imputed censored patients are non-responders.
        let a = counts.drug_events;
        let b = (counts.drug_n - counts.drug_events) + imputed_drug;
        let c = counts.ctrl_events;
        let d = (counts.ctrl_n - counts.ctrl_events) + imputed_ctrl;
        (a, b, c, d)
    } else {
        // Event/progression endpoint: imputed censored patients experienced the unfavorable event.
        let a = counts.drug_events + imputed_drug;
        let b = (counts.drug_n - counts.drug_events - imputed_drug).max(0);
        let c = counts.ctrl_events + imputed_ctrl;
        let d = (counts.ctrl_n - counts.ctrl_events - imputed_ctrl).max(0);
        (a, b, c, d)
    };

    let p = fisher_exact_two_sided(adj_a, adj_b, adj_c, adj_d);
    let drug_rate = adj_a as f64 / (adj_a + adj_b).max(1) as f64;
    let ctrl_rate = adj_c as f64 / (adj_c + adj_d).max(1) as f64;
    let favorable_direction = if counts.higher_is_better {
        drug_rate > ctrl_rate
    } else {
        drug_rate < ctrl_rate
    };
    let broken = p >= alpha || !favorable_direction;
    (p, broken)
}

/// Derives baseline `SE(ln HR)` and effective `(drug_events, ctrl_events)` for TTE endpoints.
fn tte_baseline_params(endpoint: &ReadoutEndpoint) -> Option<(f64, f64, f64, f64)> {
    let hr = endpoint.hazard_ratio?.to_f64()?;
    if hr <= 0.0 || !hr.is_finite() {
        return None;
    }
    let ln_hr = hr.ln();

    // Baseline SE(ln HR): prefer 95% CI width, then p-value, then Schoenfeld event counts.
    let se_from_ci = match (
        endpoint.ci_low.and_then(|d| d.to_f64()),
        endpoint.ci_high.and_then(|d| d.to_f64()),
    ) {
        (Some(lo), Some(hi)) if lo > 0.0 && hi > lo => {
            Some((hi.ln() - lo.ln()) / (2.0 * 1.959_963_984_540_054))
        }
        _ => None,
    };

    let se_from_p = endpoint
        .p_value
        .and_then(|d| d.to_f64())
        .filter(|&p| p > 0.0 && p < 1.0 && ln_hr.abs() > 1e-9)
        .map(|p| {
            let z = norm_inv(1.0 - p / 2.0).abs().max(1e-6);
            ln_hr.abs() / z
        });

    let events_pair = match (endpoint.drug_events, endpoint.ctrl_events) {
        (Some(ed), Some(ec)) if ed > 0 && ec > 0 => Some((ed as f64, ec as f64)),
        _ => None,
    };

    let se_from_events = events_pair.map(|(ed, ec)| (1.0 / ed + 1.0 / ec).sqrt());

    let se0 = se_from_ci.or(se_from_p).or(se_from_events)?;
    if !se0.is_finite() || se0 <= 0.0 {
        return None;
    }

    // If explicit event counts weren't supplied, back-solve approximate events from SE0 and HR.
    let (ed, ec) = events_pair.unwrap_or_else(|| {
        let total_events = (4.0 / (se0 * se0)).clamp(10.0, 100_000.0);
        let ratio = match (endpoint.drug_n, endpoint.ctrl_n) {
            (Some(dn), Some(cn)) if dn > 0 && cn > 0 => hr * (dn as f64 / cn as f64),
            _ => hr,
        };
        let ec_est = (total_events / (1.0 + ratio)).max(1.0);
        let ed_est = (total_events - ec_est).max(1.0);
        (ed_est, ec_est)
    });

    Some((hr, se0, ed, ec))
}

fn evaluate_tte_imputation(
    hr0: f64,
    se0: f64,
    ed0: f64,
    ec0: f64,
    imputed_drug: i64,
    imputed_ctrl: i64,
    alpha: f64,
) -> (f64, f64, bool) {
    let ed = ed0 + imputed_drug.max(0) as f64;
    let ec = ec0 + imputed_ctrl.max(0) as f64;

    // Event-ratio adjusted HR holding baseline person-time ratio fixed:
    // HR' = HR0 * (ed / ed0) / (ec / ec0).
    let adj_hr = hr0 * (ed / ed0) / (ec / ec0);

    // Scale baseline SE(ln HR) by Schoenfeld variance ratio.
    let base_var_factor = 1.0 / ed0 + 1.0 / ec0;
    let new_var_factor = 1.0 / ed + 1.0 / ec;
    let adj_se = se0 * (new_var_factor / base_var_factor).sqrt();

    let z = adj_hr.ln().abs() / adj_se.max(1e-9);
    let adj_p = (2.0 * (1.0 - norm_cdf(z))).clamp(0.0, 1.0);
    let broken = adj_p >= alpha || (hr0 < 1.0 && adj_hr >= 1.0);
    (adj_p, adj_hr, broken)
}

/// Computes the 2D Informative-Censoring Tipping-Point Matrix for binary and TTE readouts.
pub fn compute_censoring_tipping_point(
    endpoint: &ReadoutEndpoint,
) -> Option<CensoringTippingPoint> {
    if endpoint.endpoint_type == EndpointType::Continuous {
        return None;
    }

    let drug_censored = endpoint.drug_censored?.max(0);
    let ctrl_censored = endpoint.ctrl_censored.unwrap_or(0).max(0);
    if drug_censored == 0 && ctrl_censored == 0 {
        return None;
    }

    let alpha = effective_alpha(endpoint.alpha_threshold);
    let differential_censored = drug_censored - ctrl_censored;
    let excess_pos = differential_censored.max(0);

    let mut excess_scenarios = Vec::with_capacity(EXCESS_ASSUMPTION_PCTS.len());
    let mut grid = Vec::with_capacity(EXCESS_ASSUMPTION_PCTS.len() * CTRL_ASSUMPTION_PCTS.len());

    match endpoint.endpoint_type {
        EndpointType::Binary => {
            let drug_n = endpoint.drug_n?;
            let drug_events = endpoint.drug_events?;
            let ctrl_n = endpoint.ctrl_n?;
            let ctrl_events = endpoint.ctrl_events?;
            if drug_n <= 0
                || ctrl_n <= 0
                || drug_events < 0
                || ctrl_events < 0
                || drug_events > drug_n
                || ctrl_events > ctrl_n
            {
                return None;
            }

            let counts = BinaryArmCounts {
                drug_n,
                drug_events,
                ctrl_n,
                ctrl_events,
                higher_is_better: endpoint.higher_is_better,
            };

            for &pct in &EXCESS_ASSUMPTION_PCTS {
                let imp_drug = impute_count(excess_pos, pct);
                let (adj_p, broken) = evaluate_binary_imputation(counts, imp_drug, 0, alpha);
                excess_scenarios.push(CensoringScenario {
                    excess_event_assumption_pct: Decimal::from(pct),
                    imputed_drug_events: imp_drug,
                    adjusted_p_value: to_dec_rounded(adj_p, 6),
                    adjusted_hazard_ratio: None,
                    significance_broken: broken,
                });
            }

            for &dpct in &EXCESS_ASSUMPTION_PCTS {
                let imp_drug = impute_count(drug_censored, dpct);
                for &cpct in &CTRL_ASSUMPTION_PCTS {
                    let imp_ctrl = impute_count(ctrl_censored, cpct);
                    let (adj_p, broken) =
                        evaluate_binary_imputation(counts, imp_drug, imp_ctrl, alpha);
                    grid.push(CensoringTippingPointCell {
                        drug_assumption_pct: Decimal::from(dpct),
                        ctrl_assumption_pct: Decimal::from(cpct),
                        imputed_drug_events: imp_drug,
                        imputed_ctrl_events: imp_ctrl,
                        adjusted_p_value: to_dec_rounded(adj_p, 6),
                        adjusted_hazard_ratio: None,
                        significance_broken: broken,
                    });
                }
            }
        }
        EndpointType::TimeToEvent => {
            let (hr0, se0, ed0, ec0) = tte_baseline_params(endpoint)?;

            for &pct in &EXCESS_ASSUMPTION_PCTS {
                let imp_drug = impute_count(excess_pos, pct);
                let (adj_p, adj_hr, broken) =
                    evaluate_tte_imputation(hr0, se0, ed0, ec0, imp_drug, 0, alpha);
                excess_scenarios.push(CensoringScenario {
                    excess_event_assumption_pct: Decimal::from(pct),
                    imputed_drug_events: imp_drug,
                    adjusted_p_value: to_dec_rounded(adj_p, 6),
                    adjusted_hazard_ratio: Some(to_dec_rounded(adj_hr, 4)),
                    significance_broken: broken,
                });
            }

            for &dpct in &EXCESS_ASSUMPTION_PCTS {
                let imp_drug = impute_count(drug_censored, dpct);
                for &cpct in &CTRL_ASSUMPTION_PCTS {
                    let imp_ctrl = impute_count(ctrl_censored, cpct);
                    let (adj_p, adj_hr, broken) =
                        evaluate_tte_imputation(hr0, se0, ed0, ec0, imp_drug, imp_ctrl, alpha);
                    grid.push(CensoringTippingPointCell {
                        drug_assumption_pct: Decimal::from(dpct),
                        ctrl_assumption_pct: Decimal::from(cpct),
                        imputed_drug_events: imp_drug,
                        imputed_ctrl_events: imp_ctrl,
                        adjusted_p_value: to_dec_rounded(adj_p, 6),
                        adjusted_hazard_ratio: Some(to_dec_rounded(adj_hr, 4)),
                        significance_broken: broken,
                    });
                }
            }
        }
        EndpointType::Continuous => return None,
    }

    let min_breaking_excess_pct = excess_scenarios
        .iter()
        .find(|s| s.significance_broken)
        .map(|s| s.excess_event_assumption_pct);
    let tipping_point_reached = min_breaking_excess_pct.is_some();

    let note = if differential_censored <= 0 {
        format!(
            "No excess drug-arm censoring (drug={drug_censored}, ctrl={ctrl_censored}, diff={differential_censored})."
        )
    } else if let Some(min_pct) = min_breaking_excess_pct {
        format!(
            "Differential censoring (+{differential_censored} drug vs ctrl) breaks significance once {min_pct}% of excess censored drug patients are imputed as events/progressions."
        )
    } else {
        format!(
            "Signal survives even 80% progression imputation across +{differential_censored} excess drug-arm censored patients."
        )
    };

    Some(CensoringTippingPoint {
        drug_censored,
        ctrl_censored,
        differential_censored,
        excess_scenarios,
        grid,
        tipping_point_reached,
        min_breaking_excess_pct,
        note,
    })
}

// ── 3. Empirical Bayesian Phase 2→3 Winner's Curse Shrinkage ───────────────

/// Empirical Bayesian shrinkage factor combining Positive-Part James-Stein
/// signal-to-noise shrinkage with a Phase 2 sample-size reliability weight.
fn empirical_bayes_shrinkage_factor(z_abs: f64, effective_n: f64) -> f64 {
    let snr_sq = (z_abs * z_abs - 1.0).max(0.25);
    let s_js = snr_sq / (snr_sq + 1.0);
    let n_pos = effective_n.max(1.0);
    let s_n = 0.75 + 0.25 * (n_pos / (n_pos + 50.0));
    (s_js * s_n).clamp(0.15, 0.98)
}

/// Computes Empirical Bayesian Phase 2→3 Winner's Curse shrinkage and true
/// Phase 3 sample size (80% & 90% power) and implied Phase 3 power.
pub fn compute_winners_curse(endpoint: &ReadoutEndpoint) -> Option<WinnersCurseShrinkage> {
    let alpha3 = effective_alpha(endpoint.planned_phase3_alpha.or(endpoint.alpha_threshold));
    let z_alpha = norm_inv(1.0 - alpha3 / 2.0);
    let z_80 = norm_inv(0.80);
    let z_90 = norm_inv(0.90);

    match endpoint.endpoint_type {
        EndpointType::Binary => {
            let drug_n = endpoint.drug_n?;
            let drug_events = endpoint.drug_events?;
            let ctrl_n = endpoint.ctrl_n?;
            let ctrl_events = endpoint.ctrl_events?;
            if drug_n <= 0
                || ctrl_n <= 0
                || drug_events < 0
                || ctrl_events < 0
                || drug_events > drug_n
                || ctrl_events > ctrl_n
            {
                return None;
            }

            let p_d = drug_events as f64 / drug_n as f64;
            let p_c = ctrl_events as f64 / ctrl_n as f64;
            let raw_diff = if endpoint.higher_is_better {
                p_d - p_c
            } else {
                p_c - p_d
            };
            let abs_diff = raw_diff.abs();
            if abs_diff < 1e-6 {
                return None;
            }

            let se2 = ((p_d * (1.0 - p_d)) / drug_n as f64 + (p_c * (1.0 - p_c)) / ctrl_n as f64)
                .sqrt()
                .max(1e-6);
            let z_obs = abs_diff / se2;
            let total_n2 = (drug_n + ctrl_n) as f64;
            let shrink = empirical_bayes_shrinkage_factor(z_obs, total_n2);
            let deb_abs_diff = abs_diff * shrink;
            let deb_signed = raw_diff * shrink;

            let p_d_deb = if endpoint.higher_is_better {
                (p_c + deb_signed).clamp(0.001, 0.999)
            } else {
                (p_c - deb_signed).clamp(0.001, 0.999)
            };
            let p_c_clamped = p_c.clamp(0.001, 0.999);
            let p_bar = 0.5 * (p_c_clamped + p_d_deb);

            let req_n = |z_beta: f64| -> i64 {
                let num = (z_alpha * (2.0 * p_bar * (1.0 - p_bar)).sqrt()
                    + z_beta
                        * (p_c_clamped * (1.0 - p_c_clamped) + p_d_deb * (1.0 - p_d_deb)).sqrt())
                .powi(2);
                let per_arm = (num / (deb_abs_diff * deb_abs_diff)).ceil();
                (2.0 * per_arm).clamp(4.0, 1_000_000.0) as i64
            };

            let req_80 = req_n(z_80);
            let req_90 = req_n(z_90);

            let implied_power = endpoint.planned_phase3_n.filter(|&n| n >= 4).map(|n3| {
                let per_arm = (n3 as f64) / 2.0;
                let se3 = ((p_c_clamped * (1.0 - p_c_clamped) + p_d_deb * (1.0 - p_d_deb))
                    / per_arm)
                    .sqrt()
                    .max(1e-9);
                let power = norm_cdf(deb_abs_diff / se3 - z_alpha).clamp(0.0, 1.0);
                to_dec_rounded(power, 4)
            });

            let underpowered = implied_power.is_some_and(|p| p < dec!(0.80));
            let note = format!(
                "Observed risk diff {raw_diff:+.3} (z={z_obs:.2}, N={total_n2:.0}) shrunk by {:.1}% to {deb_signed:+.3}; requires N={req_80} (80% power) / N={req_90} (90% power) at alpha={alpha3:.3}.",
                (1.0 - shrink) * 100.0
            );

            Some(WinnersCurseShrinkage {
                effect_metric: "risk_difference".to_string(),
                observed_effect_size: to_dec_rounded(raw_diff, 4),
                debiased_effect_size: to_dec_rounded(deb_signed, 4),
                shrinkage_factor: to_dec_rounded(shrink, 4),
                observed_z_score: to_dec_rounded(z_obs, 3),
                true_required_phase3_n_80: req_80,
                true_required_phase3_n_90: req_90,
                planned_phase3_n: endpoint.planned_phase3_n,
                implied_phase3_power: implied_power,
                underpowered_phase3_flag: underpowered,
                note,
            })
        }
        EndpointType::TimeToEvent => {
            let (hr0, se0, ed0, ec0) = tte_baseline_params(endpoint)?;
            let ln_hr = hr0.ln();
            if ln_hr.abs() < 1e-6 {
                return None;
            }
            let z_obs = ln_hr.abs() / se0;
            let total_events = ed0 + ec0;
            let total_n2 = match (endpoint.drug_n, endpoint.ctrl_n) {
                (Some(dn), Some(cn)) if dn > 0 && cn > 0 => Some((dn + cn) as f64),
                _ => None,
            };
            let eff_n = total_n2.unwrap_or(total_events);
            let shrink = empirical_bayes_shrinkage_factor(z_obs, eff_n);
            let deb_ln_hr = ln_hr * shrink;
            let deb_hr = deb_ln_hr.exp();

            let event_fraction = match total_n2 {
                Some(n2) if n2 > 0.0 => (total_events / n2).clamp(0.15, 0.95),
                _ => DEFAULT_TTE_EVENT_FRACTION,
            };

            let req_n = |z_beta: f64| -> i64 {
                let req_events = (4.0 * (z_alpha + z_beta).powi(2)) / (deb_ln_hr * deb_ln_hr);
                (req_events / event_fraction)
                    .ceil()
                    .clamp(10.0, 1_000_000.0) as i64
            };

            let req_80 = req_n(z_80);
            let req_90 = req_n(z_90);

            let implied_power = endpoint.planned_phase3_n.filter(|&n| n >= 4).map(|n3| {
                let expected_events = (n3 as f64) * event_fraction;
                let power = norm_cdf(deb_ln_hr.abs() * expected_events.sqrt() / 2.0 - z_alpha)
                    .clamp(0.0, 1.0);
                to_dec_rounded(power, 4)
            });

            let underpowered = implied_power.is_some_and(|p| p < dec!(0.80));
            let note = format!(
                "Observed HR={hr0:.3} (z={z_obs:.2}, events={total_events:.0}) shrunk by {:.1}% to debiased HR={deb_hr:.3}; requires N={req_80} (80% power) / N={req_90} (90% power) assuming {:.0}% event maturity.",
                (1.0 - shrink) * 100.0,
                event_fraction * 100.0
            );

            Some(WinnersCurseShrinkage {
                effect_metric: "hazard_ratio".to_string(),
                observed_effect_size: to_dec_rounded(hr0, 4),
                debiased_effect_size: to_dec_rounded(deb_hr, 4),
                shrinkage_factor: to_dec_rounded(shrink, 4),
                observed_z_score: to_dec_rounded(z_obs, 3),
                true_required_phase3_n_80: req_80,
                true_required_phase3_n_90: req_90,
                planned_phase3_n: endpoint.planned_phase3_n,
                implied_phase3_power: implied_power,
                underpowered_phase3_flag: underpowered,
                note,
            })
        }
        EndpointType::Continuous => {
            let eff = endpoint.effect_size?.to_f64()?;
            if !eff.is_finite() || eff.abs() < 1e-6 {
                return None;
            }
            let total_n2 = match (endpoint.drug_n, endpoint.ctrl_n) {
                (Some(dn), Some(cn)) if dn > 0 && cn > 0 => (dn + cn) as f64,
                _ => return None,
            };

            let se2 = endpoint
                .standard_error
                .and_then(|d| d.to_f64())
                .filter(|&s| s > 0.0 && s.is_finite())
                .or_else(|| {
                    endpoint
                        .p_value
                        .and_then(|d| d.to_f64())
                        .filter(|&p| p > 0.0 && p < 1.0)
                        .map(|p| {
                            let z = norm_inv(1.0 - p / 2.0).abs().max(1e-6);
                            eff.abs() / z
                        })
                })?;

            let z_obs = eff.abs() / se2;
            let shrink = empirical_bayes_shrinkage_factor(z_obs, total_n2);
            let deb_eff = eff * shrink;

            // Under 1:1 allocation, SE^2 = 4 * sigma^2 / N  =>  4 * sigma^2 = SE^2 * N.
            let four_sigma_sq = se2 * se2 * total_n2;
            let req_n = |z_beta: f64| -> i64 {
                let n = (four_sigma_sq * (z_alpha + z_beta).powi(2)) / (deb_eff * deb_eff);
                n.ceil().clamp(4.0, 1_000_000.0) as i64
            };

            let req_80 = req_n(z_80);
            let req_90 = req_n(z_90);

            let implied_power = endpoint.planned_phase3_n.filter(|&n| n >= 4).map(|n3| {
                let se3 = (four_sigma_sq / (n3 as f64)).sqrt().max(1e-9);
                let power = norm_cdf(deb_eff.abs() / se3 - z_alpha).clamp(0.0, 1.0);
                to_dec_rounded(power, 4)
            });

            let underpowered = implied_power.is_some_and(|p| p < dec!(0.80));
            let note = format!(
                "Observed continuous effect {eff:+.3} (z={z_obs:.2}, N={total_n2:.0}) shrunk by {:.1}% to {deb_eff:+.3}; requires N={req_80} (80% power) / N={req_90} (90% power).",
                (1.0 - shrink) * 100.0
            );

            Some(WinnersCurseShrinkage {
                effect_metric: "mean_difference".to_string(),
                observed_effect_size: to_dec_rounded(eff, 4),
                debiased_effect_size: to_dec_rounded(deb_eff, 4),
                shrinkage_factor: to_dec_rounded(shrink, 4),
                observed_z_score: to_dec_rounded(z_obs, 3),
                true_required_phase3_n_80: req_80,
                true_required_phase3_n_90: req_90,
                planned_phase3_n: endpoint.planned_phase3_n,
                implied_phase3_power: implied_power,
                underpowered_phase3_flag: underpowered,
                note,
            })
        }
    }
}

// ── 4. Unified Multi-Endpoint Forensics Orchestrator ───────────────────────

/// Runs the full adversarial statistical forensics suite on a single `ReadoutEndpoint`.
pub fn audit_readout_endpoint(endpoint: &ReadoutEndpoint) -> StatForensicsReport {
    let fragility = compute_fragility(endpoint);
    let censoring_tipping_point = compute_censoring_tipping_point(endpoint);
    let winners_curse = compute_winners_curse(endpoint);

    let mut flags = Vec::new();

    if let Some(ref frag) = fragility {
        if frag.fragility_index <= 1 {
            flags.push(ReadoutAuditFlag {
                code: "FRAGILITY_INDEX_CRITICAL".to_string(),
                severity: ReadoutFlagSeverity::Critical,
                title: format!("Extreme Fragility (FI={})", frag.fragility_index),
                detail: frag.note.clone(),
            });
        } else if frag.fragility_index <= 3 {
            flags.push(ReadoutAuditFlag {
                code: "FRAGILITY_INDEX_LOW".to_string(),
                severity: ReadoutFlagSeverity::Warning,
                title: format!("Low Fragility Index (FI={})", frag.fragility_index),
                detail: frag.note.clone(),
            });
        }

        if frag.exceeds_censored_flag {
            flags.push(ReadoutAuditFlag {
                code: "CENSORING_EXCEEDS_FRAGILITY".to_string(),
                severity: ReadoutFlagSeverity::Critical,
                title: "Drug-Arm Censoring Exceeds Fragility Index".to_string(),
                detail: format!(
                    "FI={} is smaller than drug-arm censored/lost-to-follow-up count ({}); missing outcomes alone can flip significance.",
                    frag.fragility_index,
                    endpoint.drug_censored.unwrap_or(0)
                ),
            });
        }
    }

    if let Some(ref tp) = censoring_tipping_point
        && let Some(min_pct) = tp.min_breaking_excess_pct
    {
        let severity = if min_pct <= dec!(40) {
            ReadoutFlagSeverity::Critical
        } else {
            ReadoutFlagSeverity::Warning
        };
        flags.push(ReadoutAuditFlag {
            code: "INFORMATIVE_CENSORING_TIPPING_POINT".to_string(),
            severity,
            title: format!("Censoring Tipping Point Reached at {min_pct}%"),
            detail: tp.note.clone(),
        });
    }

    if let Some(ref wc) = winners_curse
        && wc.underpowered_phase3_flag
        && let Some(power) = wc.implied_phase3_power
    {
        let severity = if power < dec!(0.60) {
            ReadoutFlagSeverity::Critical
        } else {
            ReadoutFlagSeverity::Warning
        };
        flags.push(ReadoutAuditFlag {
            code: "PHASE3_UNDERPOWERED_POST_SHRINKAGE".to_string(),
            severity,
            title: format!(
                "Phase 3 Underpowered Post-Shrinkage ({:.1}% power)",
                power.to_f64().unwrap_or(0.0) * 100.0
            ),
            detail: format!(
                "Planned Phase 3 N={} has only {:.1}% power for debiased effect {}; requires N={} for 80% power.",
                wc.planned_phase3_n.unwrap_or(0),
                power.to_f64().unwrap_or(0.0) * 100.0,
                wc.debiased_effect_size,
                wc.true_required_phase3_n_80
            ),
        });
    }

    if endpoint.hierarchy == EndpointHierarchy::BiomarkerSubgroup {
        flags.push(ReadoutAuditFlag {
            code: "BIOMARKER_SUBGROUP_WINNERS_CURSE".to_string(),
            severity: ReadoutFlagSeverity::Warning,
            title: "Biomarker Subgroup Replication Risk".to_string(),
            detail: format!(
                "Subgroup readout ({}) carries elevated multiplicity and Winner's Curse risk unless pre-specified with alpha control.",
                endpoint
                    .subgroup_label
                    .as_deref()
                    .unwrap_or(&endpoint.endpoint_name)
            ),
        });
    }

    let has_any_metric =
        fragility.is_some() || censoring_tipping_point.is_some() || winners_curse.is_some();
    let has_critical = flags
        .iter()
        .any(|f| f.severity == ReadoutFlagSeverity::Critical);
    let has_warning = flags
        .iter()
        .any(|f| f.severity == ReadoutFlagSeverity::Warning);

    let overall_risk_grade = if !has_any_metric {
        "InsufficientData"
    } else if has_critical {
        "Fragile"
    } else if has_warning {
        "Caution"
    } else {
        "Robust"
    }
    .to_string();

    StatForensicsReport {
        endpoint_id: endpoint.id,
        readout_id: endpoint.readout_id,
        endpoint_name: endpoint.endpoint_name.clone(),
        hierarchy: endpoint.hierarchy,
        endpoint_type: endpoint.endpoint_type,
        subgroup_label: endpoint.subgroup_label.clone(),
        fragility,
        censoring_tipping_point,
        winners_curse,
        flags,
        overall_risk_grade,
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

    fn base_binary_endpoint(
        name: &str,
        drug_events: i64,
        drug_n: i64,
        ctrl_events: i64,
        ctrl_n: i64,
    ) -> ReadoutEndpoint {
        ReadoutEndpoint {
            readout_id: TrialReadoutId::new(),
            endpoint_name: name.to_string(),
            hierarchy: EndpointHierarchy::Primary,
            endpoint_type: EndpointType::Binary,
            higher_is_better: true,
            drug_n: Some(drug_n),
            drug_events: Some(drug_events),
            ctrl_n: Some(ctrl_n),
            ctrl_events: Some(ctrl_events),
            ..Default::default()
        }
    }

    #[test]
    fn fisher_exact_matches_known_exact_values() {
        // 21/50 vs 11/50: exact two-sided Fisher p = 0.0528255...
        let p_21_11 = fisher_exact_two_sided(21, 29, 11, 39);
        assert!(
            (p_21_11 - 0.052_825_5).abs() < 1e-5,
            "expected ~0.052826, got {p_21_11}"
        );

        // 22/50 vs 11/50: exact two-sided Fisher p = 0.0326540...
        let p_22_11 = fisher_exact_two_sided(22, 28, 11, 39);
        assert!(
            (p_22_11 - 0.032_654_0).abs() < 1e-5,
            "expected ~0.032654, got {p_22_11}"
        );

        // 21/50 vs 10/50: exact two-sided Fisher p = 0.0297447...
        let p_21_10 = fisher_exact_two_sided(21, 29, 10, 40);
        assert!(
            (p_21_10 - 0.029_744_7).abs() < 1e-5,
            "expected ~0.029745, got {p_21_10}"
        );
    }

    #[test]
    fn phase2b_orr_21_50_vs_11_50_fragility_boundary_and_fi_1() {
        // At standard two-sided alpha=0.05, 21/50 vs 11/50 has exact Fisher p=0.0528 (>0.05),
        // exposing that a nominal chi-sq p=0.032 already fails exact Fisher (FI=0).
        let ep_strict = base_binary_endpoint("ORR (Phase 2b)", 21, 50, 11, 50);
        let frag_strict = compute_fragility(&ep_strict).expect("binary fragility");
        assert_eq!(frag_strict.fragility_index, 0);
        assert!(frag_strict.unstable_signal);
        assert!(frag_strict.baseline_p_value > dec!(0.05));

        // At relaxed Phase 2b alpha=0.08, 21/50 vs 11/50 (p=0.0528) flips to p=0.0828 on 1 patient -> FI=1.
        let mut ep_ph2_alpha = ep_strict.clone();
        ep_ph2_alpha.alpha_threshold = Some(dec!(0.08));
        let frag_ph2 = compute_fragility(&ep_ph2_alpha).expect("binary fragility at alpha=0.08");
        assert_eq!(frag_ph2.fragility_index, 1);
        assert_eq!(frag_ph2.fragility_quotient, dec!(0.01));
        assert!(frag_ph2.unstable_signal);
        assert!(frag_ph2.perturbed_p_value >= dec!(0.08));

        // Similarly at strict alpha=0.05, 22/50 vs 11/50 (p=0.0327) has exact FI=1 (FQ=0.01).
        let ep_fi1 = base_binary_endpoint("ORR (22/50 vs 11/50)", 22, 50, 11, 50);
        let frag_fi1 = compute_fragility(&ep_fi1).expect("binary fragility");
        assert_eq!(frag_fi1.fragility_index, 1);
        assert_eq!(frag_fi1.fragility_quotient, dec!(0.01));
        assert!(frag_fi1.unstable_signal);
        assert!(frag_fi1.baseline_p_value < dec!(0.05));
        assert!(frag_fi1.perturbed_p_value >= dec!(0.05));
    }

    #[test]
    fn high_fi_robust_binary_readout() {
        // Large Phase 3 readout: 160/250 (64%) vs 80/250 (32%), low censoring (drug_censored=4).
        let mut ep = base_binary_endpoint("CR Rate (Phase 3)", 160, 250, 80, 250);
        ep.drug_censored = Some(4);
        ep.ctrl_censored = Some(3);
        ep.planned_phase3_n = Some(500);

        let report = audit_readout_endpoint(&ep);
        let frag = report.fragility.expect("fragility");
        assert!(
            frag.fragility_index >= 25,
            "expected high FI >= 25, got {}",
            frag.fragility_index
        );
        assert!(!frag.unstable_signal);
        assert!(!frag.exceeds_censored_flag);

        let tp = report
            .censoring_tipping_point
            .expect("censoring tipping point");
        assert!(!tp.tipping_point_reached);
        assert_eq!(tp.min_breaking_excess_pct, None);
        assert_eq!(report.overall_risk_grade, "Robust");
    }

    #[test]
    fn censoring_exceeds_fragility_flags_unstable_even_when_fi_gt_3() {
        // 45/100 vs 25/100 has FI=5 (>3), but 12 drug-arm patients were censored -> unstable!
        let mut ep = base_binary_endpoint("ORR with High LTFU", 45, 100, 25, 100);
        ep.drug_censored = Some(12);
        ep.ctrl_censored = Some(2);

        let report = audit_readout_endpoint(&ep);
        let frag = report.fragility.expect("fragility");
        assert!(frag.fragility_index > 3);
        assert!(frag.exceeds_censored_flag);
        assert!(frag.unstable_signal);
        assert!(
            report
                .flags
                .iter()
                .any(|f| f.code == "CENSORING_EXCEEDS_FRAGILITY")
        );
        assert_eq!(report.overall_risk_grade, "Fragile");
    }

    #[test]
    fn differential_censoring_breaks_tte_significance_in_2d_matrix() {
        // Oncology PFS readout: HR=0.68 (95% CI 0.48–0.96), 52 drug events vs 74 ctrl events,
        // N=100 vs 100, but 28 drug-arm patients censored vs only 8 control-arm (+20 excess).
        let ep = ReadoutEndpoint {
            readout_id: TrialReadoutId::new(),
            endpoint_name: "PFS (BICR)".to_string(),
            hierarchy: EndpointHierarchy::Primary,
            endpoint_type: EndpointType::TimeToEvent,
            drug_n: Some(100),
            drug_events: Some(52),
            ctrl_n: Some(100),
            ctrl_events: Some(74),
            drug_censored: Some(28),
            ctrl_censored: Some(8),
            hazard_ratio: Some(dec!(0.68)),
            ci_low: Some(dec!(0.48)),
            ci_high: Some(dec!(0.96)),
            p_value: Some(dec!(0.028)),
            ..Default::default()
        };

        let tp = compute_censoring_tipping_point(&ep).expect("tte tipping point");
        assert_eq!(tp.differential_censored, 20);
        assert_eq!(tp.excess_scenarios.len(), 4);
        assert_eq!(tp.grid.len(), 16);
        assert!(tp.tipping_point_reached);
        assert!(
            tp.min_breaking_excess_pct
                .is_some_and(|pct| pct <= dec!(40)),
            "expected tipping point <= 40%, got {:?}",
            tp.min_breaking_excess_pct
        );

        // Adjusted HR should increase monotonically across 20% -> 40% -> 60% -> 80% excess assumptions.
        let hrs: Vec<Decimal> = tp
            .excess_scenarios
            .iter()
            .map(|s| s.adjusted_hazard_ratio.expect("adjusted hr"))
            .collect();
        for w in hrs.windows(2) {
            assert!(
                w[1] > w[0],
                "adjusted HR must increase with imputed drug progressions: {hrs:?}"
            );
        }

        // In the 2D grid, ctrl=60% should produce a lower (more favorable) HR than ctrl=0% for the same drug%.
        let cell_d60_c0 = tp
            .grid
            .iter()
            .find(|c| c.drug_assumption_pct == dec!(60) && c.ctrl_assumption_pct == dec!(0))
            .expect("d60 c0");
        let cell_d60_c60 = tp
            .grid
            .iter()
            .find(|c| c.drug_assumption_pct == dec!(60) && c.ctrl_assumption_pct == dec!(60))
            .expect("d60 c60");
        assert!(cell_d60_c60.adjusted_hazard_ratio < cell_d60_c0.adjusted_hazard_ratio);
    }

    #[test]
    fn tte_winners_curse_shrinkage_exposes_underpowered_phase3() {
        // Small Phase 2 TTE readout: HR=0.62 (95% CI 0.40–0.96), 40 drug / 58 ctrl events, N=120 total.
        // Sponsor plans a Phase 3 with N=240 at alpha=0.05.
        let ep = ReadoutEndpoint {
            readout_id: TrialReadoutId::new(),
            endpoint_name: "PFS (Phase 2)".to_string(),
            hierarchy: EndpointHierarchy::Primary,
            endpoint_type: EndpointType::TimeToEvent,
            drug_n: Some(60),
            drug_events: Some(40),
            ctrl_n: Some(60),
            ctrl_events: Some(58),
            hazard_ratio: Some(dec!(0.62)),
            ci_low: Some(dec!(0.40)),
            ci_high: Some(dec!(0.96)),
            planned_phase3_n: Some(240),
            planned_phase3_alpha: Some(dec!(0.05)),
            ..Default::default()
        };

        let wc = compute_winners_curse(&ep).expect("tte shrinkage");
        assert_eq!(wc.effect_metric, "hazard_ratio");
        assert_eq!(wc.observed_effect_size, dec!(0.62));
        // Debiased HR must shrink toward 1.0 (strictly between 0.62 and 1.0).
        assert!(wc.debiased_effect_size > dec!(0.62));
        assert!(wc.debiased_effect_size < dec!(1.0));
        assert!(wc.shrinkage_factor > Decimal::ZERO && wc.shrinkage_factor < Decimal::ONE);
        assert!(wc.true_required_phase3_n_90 > wc.true_required_phase3_n_80);

        // N=240 should be underpowered once Winner's Curse shrinks HR=0.62 toward ~0.71.
        let power = wc.implied_phase3_power.expect("implied power");
        assert!(
            power < dec!(0.80),
            "expected underpowered <0.80, got {power}"
        );
        assert!(wc.underpowered_phase3_flag);
    }

    #[test]
    fn multi_endpoint_audit_handles_hierarchy_and_continuous_endpoints() {
        let readout_id = TrialReadoutId::new();
        let endpoints = vec![
            ReadoutEndpoint {
                readout_id,
                endpoint_name: "Primary ORR".to_string(),
                hierarchy: EndpointHierarchy::Primary,
                endpoint_type: EndpointType::Binary,
                drug_n: Some(120),
                drug_events: Some(66),
                ctrl_n: Some(120),
                ctrl_events: Some(36),
                planned_phase3_n: Some(400),
                ..Default::default()
            },
            ReadoutEndpoint {
                readout_id,
                endpoint_name: "ADAS-Cog13 Change".to_string(),
                hierarchy: EndpointHierarchy::KeySecondary,
                endpoint_type: EndpointType::Continuous,
                drug_n: Some(120),
                ctrl_n: Some(120),
                effect_size: Some(dec!(-1.8)),
                standard_error: Some(dec!(0.65)),
                planned_phase3_n: Some(600),
                ..Default::default()
            },
            ReadoutEndpoint {
                readout_id,
                endpoint_name: "PD-L1 High Subgroup".to_string(),
                hierarchy: EndpointHierarchy::BiomarkerSubgroup,
                endpoint_type: EndpointType::Binary,
                subgroup_label: Some("PD-L1 TPS >= 50%".to_string()),
                drug_n: Some(30),
                drug_events: Some(16),
                ctrl_n: Some(30),
                ctrl_events: Some(7),
                ..Default::default()
            },
        ];

        let reports = audit_readout_endpoints(&endpoints);
        assert_eq!(reports.len(), 3);
        assert_eq!(reports[0].overall_risk_grade, "Robust");
        assert!(reports[1].fragility.is_none());
        assert!(reports[1].winners_curse.is_some());
        assert!(
            reports[2]
                .flags
                .iter()
                .any(|f| f.code == "BIOMARKER_SUBGROUP_WINNERS_CURSE")
        );
    }

    #[test]
    fn fragility_handles_i64_overflow_and_caps_flip_iterations() {
        let overflow_ep = ReadoutEndpoint {
            readout_id: crate::ids::TrialReadoutId::new(),
            endpoint_name: "Overflow Test".into(),
            hierarchy: EndpointHierarchy::Primary,
            endpoint_type: EndpointType::Binary,
            drug_n: Some(i64::MAX),
            drug_events: Some(10),
            ctrl_n: Some(10),
            ctrl_events: Some(1),
            ..Default::default()
        };
        assert!(compute_fragility(&overflow_ep).is_none());
        assert_eq!(fisher_exact_two_sided(i64::MAX, 1, 1, 1), 1.0);

        let large_ep = ReadoutEndpoint {
            readout_id: crate::ids::TrialReadoutId::new(),
            endpoint_name: "Large N Cap".into(),
            hierarchy: EndpointHierarchy::Primary,
            endpoint_type: EndpointType::Binary,
            drug_n: Some(3_000),
            drug_events: Some(2_800),
            ctrl_n: Some(3_000),
            ctrl_events: Some(200),
            ..Default::default()
        };
        let res = compute_fragility(&large_ep).expect("should compute capped fragility");
        assert_eq!(res.fragility_index, MAX_FRAGILITY_FLIPS);
    }
}
