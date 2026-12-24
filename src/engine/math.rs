//! Shared numerical, statistical, hashing, text-matching, and domain selection helpers.

use rust_decimal::prelude::FromPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::research::{DrugProgram, ProgramStage};

fn horner(x: f64, coeffs: &[f64]) -> f64 {
    coeffs.iter().fold(0.0, |acc, &c| acc * x + c)
}

pub(crate) fn norm_cdf(x: f64) -> f64 {
    if x.is_nan() {
        return 0.5;
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.3275911 * z);
    let poly = t * horner(
        t,
        &[
            1.061405429,
            -1.453152027,
            1.421413741,
            -0.284496736,
            0.254829592,
        ],
    );
    0.5 * (1.0 + sign * (1.0 - poly * (-z * z).exp()))
}

pub(crate) fn norm_inv(p: f64) -> f64 {
    let p = p.clamp(1e-12, 1.0 - 1e-12);
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 6] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
        1.0,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 5] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
        1.0,
    ];
    const P_LOW: f64 = 0.02425;
    if !(P_LOW..=1.0 - P_LOW).contains(&p) {
        let sign = if p < P_LOW { 1.0 } else { -1.0 };
        let q = (-2.0 * p.min(1.0 - p).ln()).sqrt();
        return sign * horner(q, &C) / horner(q, &D);
    }
    let q = p - 0.5;
    horner(q * q, &A) * q / horner(q * q, &B)
}

pub(crate) fn ln_gamma(z: f64) -> f64 {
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
        return std::f64::consts::PI.ln()
            - (std::f64::consts::PI * z).sin().ln()
            - ln_gamma(1.0 - z);
    }
    let z = z - 1.0;
    let x = COEFFS[0]
        + COEFFS[1..]
            .iter()
            .enumerate()
            .map(|(i, &c)| c / (z + (i + 1) as f64))
            .sum::<f64>();
    let t = z + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + x.ln()
}

fn beta_cf(a: f64, b: f64, x: f64) -> f64 {
    const FPMIN: f64 = 1e-30;
    let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
    let mut c = 1.0;
    let mut d = (1.0 - qab * x / qap)
        .abs()
        .max(FPMIN)
        .copysign(1.0 - qab * x / qap);
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=200 {
        let m_f = m as f64;
        let m2 = 2.0 * m_f;
        for aa in [
            m_f * (b - m_f) * x / ((qam + m2) * (a + m2)),
            -(a + m_f) * (qab + m_f) * x / ((a + m2) * (qap + m2)),
        ] {
            let dv = 1.0 + aa * d;
            d = 1.0 / (if dv.abs() < FPMIN { FPMIN } else { dv });
            let cv = 1.0 + aa / c;
            c = if cv.abs() < FPMIN { FPMIN } else { cv };
            let del = d * c;
            h *= del;
            if (del - 1.0).abs() < 3e-12 {
                return h;
            }
        }
    }
    h
}

pub(crate) fn regularized_incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let bt = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln()).exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        (bt * beta_cf(a, b, x) / a).clamp(0.0, 1.0)
    } else {
        (1.0 - bt * beta_cf(b, a, 1.0 - x) / b).clamp(0.0, 1.0)
    }
}

pub(crate) fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right = abs + needle.len();
        if left_ok && (right >= bytes.len() || !bytes[right].is_ascii_alphanumeric()) {
            return true;
        }
        start = abs + 1;
    }
    false
}

pub(crate) fn fnv1a64_hex(input: &str) -> String {
    let hash = input
        .as_bytes()
        .iter()
        .fold(0xcbf29ce484222325_u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x00000100000001b3)
        });
    format!("{hash:016x}")
}

pub(crate) fn clamp_score(value: Decimal) -> Decimal {
    value.clamp(Decimal::ZERO, dec!(100)).round_dp(2)
}

pub(crate) fn dec_from_f64_dp(val: f64, dp: u32) -> Option<Decimal> {
    val.is_finite()
        .then(|| Decimal::from_f64(val).map(|d| d.round_dp(dp)))
        .flatten()
}

pub(crate) fn checked_pct_dp(num: Decimal, den: Decimal, dp: u32) -> Option<Decimal> {
    if den <= Decimal::ZERO {
        return None;
    }
    num.checked_div(den)?
        .checked_mul(dec!(100))
        .map(|v| v.round_dp(dp))
}

pub(crate) fn score_to_grade(score: Decimal) -> String {
    if score >= dec!(80) {
        "A"
    } else if score >= dec!(65) {
        "B"
    } else if score >= dec!(50) {
        "C"
    } else if score >= dec!(35) {
        "D"
    } else {
        "F"
    }
    .to_string()
}

pub(crate) fn is_control_arm_name(lower: &str) -> bool {
    has_pipe(lower, "placebo|control|standard of care") || contains_word(lower, "soc")
}

pub(crate) fn select_lead_program(programs: &[DrugProgram]) -> Option<&DrugProgram> {
    let active = |lead_only: bool| {
        programs
            .iter()
            .filter(move |p| p.stage != ProgramStage::Discontinued && (!lead_only || p.is_lead))
            .max_by_key(|p| p.stage.rank())
    };
    active(true).or_else(|| active(false))
}

pub(crate) fn student_t_two_sided_p(t_abs: f64, df: f64) -> f64 {
    if !t_abs.is_finite() || !df.is_finite() || df <= 0.0 {
        return 1.0;
    }
    regularized_incomplete_beta(df / 2.0, 0.5, df / (df + t_abs * t_abs)).clamp(0.0, 1.0)
}

pub(crate) fn pick<T>(c: bool, t: T, f: T) -> T {
    if c { t } else { f }
}

pub(crate) fn has_pipe(haystack: &str, pipe_list: &str) -> bool {
    pipe_list.split('|').any(|n| haystack.contains(n))
}

pub(crate) fn starts_pipe(haystack: &str, pipe_list: &str) -> bool {
    pipe_list.split('|').any(|n| haystack.starts_with(n))
}

pub(crate) fn has_word_pipe(haystack: &str, pipe_list: &str) -> bool {
    pipe_list.split('|').any(|n| contains_word(haystack, n))
}

pub(crate) fn within_days(
    as_of: chrono::NaiveDate,
    date: chrono::NaiveDate,
    lo: i64,
    hi: i64,
) -> bool {
    (lo..=hi).contains(&(as_of - date).num_days())
}

pub(crate) fn clip_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let cutoff = s
        .char_indices()
        .nth(max_chars.saturating_sub(1))
        .map_or(s.len(), |(idx, _)| idx);
    format!("{}…", s[..cutoff].trim_end())
}
