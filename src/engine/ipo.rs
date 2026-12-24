use chrono::{Duration, NaiveDate};
use rust_decimal::{Decimal, dec};

use crate::domain::research::{
    IpoConfidence::*,
    IpoSignalSource::{self, *},
    IpoStatus, SecFiling,
};
use crate::engine::math::pick;

pub const RECENT_IPO_WINDOW_DAYS: i64 = 365;
pub const IPO_DEBUT_QUARTER_MAX_DAYS: i64 = 105;
pub const MIN_PRIOR_13F_QUARTERS_FOR_HEURISTIC: usize = 2;

#[derive(Debug, Default)]
pub struct IpoDetectionInput<'a> {
    pub today: NaiveDate,
    pub filings: &'a [SecFiling],
    pub market_first_trade_date: Option<NaiveDate>,
    pub earliest_daily_price_date: Option<NaiveDate>,
    pub latest_13f_period: Option<NaiveDate>,
    pub earliest_13f_period: Option<NaiveDate>,
    pub prior_13f_quarters_synced: usize,
    pub new_specialist_count: usize,
    pub continuing_specialist_count: usize,
    pub dilution_1y_pct: Option<Decimal>,
}

/// Detects whether an issuer is a recent IPO (<= 365d) or recent reverse merger.
pub fn detect_ipo_status(inp: &IpoDetectionInput<'_>) -> Option<IpoStatus> {
    let (td, ws) = (
        inp.today,
        inp.today - Duration::days(RECENT_IPO_WINDOW_DAYS),
    );
    let ep_sec = inp
        .filings
        .iter()
        .filter(|f| {
            matches!(
                nf(&f.form_type),
                "10-K" | "10-Q" | "20-F" | "40-F" | "10-KT" | "10-QT"
            )
        })
        .map(|f| f.filing_date)
        .min();
    let old = ep_sec.is_some_and(|d| d < ws)
        || inp.earliest_13f_period.is_some_and(|p| p < ws)
        || inp.market_first_trade_date.is_some_and(|d| d < ws)
        || inp.earliest_daily_price_date.is_some_and(|d| d < ws);
    let (lp, ep) = (inp.latest_13f_period, inp.earliest_13f_period);

    if !old
        && let Some(d) = sec_ipo_date(inp.filings, ws, td, inp)
        && ep_sec.is_none_or(|p| p >= d - Duration::days(30))
        && ep.is_none_or(|p| p >= d - Duration::days(5))
        && inp
            .market_first_trade_date
            .is_none_or(|m| m >= d - Duration::days(45))
    {
        return Some(confirmed(d, td, lp, ep, SecIpoFiling));
    }
    if let Some(ft) = inp.market_first_trade_date
        && (0..=RECENT_IPO_WINDOW_DAYS).contains(&(td - ft).num_days())
        && ep_sec.is_none_or(|d| d >= ws)
        && ep.is_none_or(|p| p >= ws)
        && inp.earliest_daily_price_date.is_none_or(|d| d >= ws)
        && ep.is_none_or(|p| p >= ft - Duration::days(5))
    {
        return Some(confirmed(ft, td, lp, ep, MarketFirstTrade));
    }
    if let Some(md) = rev_merger_date(inp, ws) {
        return Some(confirmed(md, td, lp, ep, SecReverseMerger));
    }
    if !old
        && inp.market_first_trade_date.is_none()
        && inp.prior_13f_quarters_synced >= MIN_PRIOR_13F_QUARTERS_FOR_HEURISTIC
        && let Some(lpd) = lp
        && ep == Some(lpd)
        && inp.new_specialist_count >= 2
        && inp.continuing_specialist_count == 0
    {
        return Some(IpoStatus {
            ipo_date: None,
            days_since_ipo: None,
            is_recent_ipo: true,
            is_ipo_debut_quarter: true,
            confidence: Heuristic,
            source: First13fSyndicate,
            label: "First 13F Qtr".into(),
        });
    }
    None
}

/// Returns `true` when `latest_13f_period` is the issuer's first 13F quarter on or after `ipo_date`.
pub fn is_ipo_debut_quarter(
    ipo_date: NaiveDate,
    latest_13f_period: Option<NaiveDate>,
    earliest_13f_period: Option<NaiveDate>,
) -> bool {
    let Some(lp) = latest_13f_period else {
        return false;
    };
    earliest_13f_period.is_none_or(|ep| ep >= lp)
        && (-5..=IPO_DEBUT_QUARTER_MAX_DAYS).contains(&(lp - ipo_date).num_days())
}

fn confirmed(
    d: NaiveDate,
    today: NaiveDate,
    lp: Option<NaiveDate>,
    ep: Option<NaiveDate>,
    src: IpoSignalSource,
) -> IpoStatus {
    IpoStatus {
        ipo_date: Some(d),
        days_since_ipo: Some((today - d).num_days().max(0)),
        is_recent_ipo: true,
        is_ipo_debut_quarter: is_ipo_debut_quarter(d, lp, ep),
        confidence: Confirmed,
        source: src,
        label: pick(
            src == SecReverseMerger,
            format!("Recent Reverse Merger ({d})"),
            format!("Recent IPO ({d})"),
        ),
    }
}

fn nf(f: &str) -> &str {
    let t = f.trim();
    t.strip_suffix("/A")
        .or_else(|| t.strip_suffix("/a"))
        .unwrap_or(t)
}
fn eqf(f: &str, p: &str) -> bool {
    nf(f).eq_ignore_ascii_case(p)
}

fn sec_ipo_date(
    fs: &[SecFiling],
    ws: NaiveDate,
    today: NaiveDate,
    inp: &IpoDetectionInput<'_>,
) -> Option<NaiveDate> {
    if fs.is_empty() {
        return None;
    }
    let l_rw = fs
        .iter()
        .filter(|f| eqf(&f.form_type, "RW"))
        .map(|f| f.filing_date)
        .max();
    let in_w = |f: &&SecFiling| f.filing_date >= ws && f.filing_date <= today;
    if let Some(d) = fs
        .iter()
        .filter(in_w)
        .filter(|f| {
            matches!(
                nf(&f.form_type).to_ascii_uppercase().as_str(),
                "8-A12B" | "424B4" | "10-12B"
            )
        })
        .map(|f| f.filing_date)
        .min()
    {
        return l_rw.is_none_or(|rw| rw <= d).then_some(d);
    }
    let rd = fs
        .iter()
        .filter(in_w)
        .filter(|f| {
            matches!(
                nf(&f.form_type).to_ascii_uppercase().as_str(),
                "S-1" | "F-1" | "S-1MEF" | "F-1MEF"
            )
        })
        .map(|f| f.filing_date)
        .min()?;
    if l_rw.is_some_and(|rw| rw >= rd) {
        return None;
    }
    if let Some(ef) = fs
        .iter()
        .filter(|f| f.filing_date >= rd && f.filing_date <= today && eqf(&f.form_type, "EFFECT"))
        .map(|f| f.filing_date)
        .min()
    {
        return Some(ef);
    }
    (inp.latest_13f_period.is_some() || inp.market_first_trade_date.is_some()).then_some(rd)
}

fn rev_merger_date(inp: &IpoDetectionInput<'_>, ws: NaiveDate) -> Option<NaiveDate> {
    let md = inp
        .filings
        .iter()
        .filter(|f| {
            f.filing_date >= ws
                && f.filing_date <= inp.today
                && eqf(&f.form_type, "8-K")
                && f.items.iter().any(|i| i.trim() == "5.01")
        })
        .map(|f| f.filing_date)
        .max()?;
    let s4 = inp.filings.iter().any(|f| {
        matches!(
            nf(&f.form_type).to_ascii_uppercase().as_str(),
            "S-4" | "F-4"
        ) && (f.filing_date - md).num_days().abs() <= 180
    });
    let deb = inp.prior_13f_quarters_synced >= MIN_PRIOR_13F_QUARTERS_FOR_HEURISTIC
        && inp.latest_13f_period.is_some()
        && inp.earliest_13f_period == inp.latest_13f_period
        && inp.new_specialist_count >= 2;
    (s4 || inp.dilution_1y_pct.is_some_and(|d| d >= dec!(500)) || deb).then_some(md)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::FilingCategory;
    use crate::engine::test_fixtures::ymd;
    use crate::ids::AssetId;

    fn mk_f(form: &str, d: NaiveDate, items: &[&str]) -> SecFiling {
        SecFiling {
            asset_id: AssetId::new(),
            accession_number: format!("000000-{form}-{d}"),
            form_type: form.into(),
            category: FilingCategory::from_form_type(form),
            filing_date: d,
            report_date: None,
            primary_document: None,
            description: None,
            sec_url: "https://sec.test".into(),
            source: "sec_edgar".into(),
            items: items.iter().map(|s| (*s).into()).collect(),
        }
    }

    #[test]
    fn detects_confirmed_sec_ipo_and_debut_vs_subsequent_quarter() {
        let (today, ipo_d, q3, q4) = (
            ymd(2026, 12, 23),
            ymd(2026, 9, 28),
            ymd(2026, 9, 30),
            ymd(2026, 12, 31),
        );
        let fs = vec![
            mk_f("S-1", ymd(2026, 8, 10), &[]),
            mk_f("8-A12B", ipo_d, &[]),
            mk_f("424B4", ymd(2026, 9, 29), &[]),
            mk_f("10-Q", ymd(2026, 11, 12), &[]),
        ];
        let s3 = detect_ipo_status(&IpoDetectionInput {
            today,
            filings: &fs,
            latest_13f_period: Some(q3),
            earliest_13f_period: Some(q3),
            ..Default::default()
        })
        .unwrap();
        let s4 = detect_ipo_status(&IpoDetectionInput {
            today: ymd(2027, 2, 15),
            filings: &fs,
            latest_13f_period: Some(q4),
            earliest_13f_period: Some(q3),
            ..Default::default()
        })
        .unwrap();
        let s4d = detect_ipo_status(&IpoDetectionInput {
            today: ymd(2027, 2, 15),
            filings: &fs,
            latest_13f_period: Some(q4),
            earliest_13f_period: Some(q4),
            ..Default::default()
        })
        .unwrap();
        assert!(
            (
                s3.ipo_date,
                s3.is_recent_ipo,
                s3.is_ipo_debut_quarter,
                s3.confidence,
                s3.source
            ) == (Some(ipo_d), true, true, Confirmed, SecIpoFiling)
        );
        assert!(s4.is_recent_ipo && !s4.is_ipo_debut_quarter && s4d.is_ipo_debut_quarter);
    }

    #[test]
    fn ignores_follow_on_s1_or_424b4_or_poison_pill_8a12b_for_mature_public_biotech() {
        let fs = vec![
            mk_f("10-Q", ymd(2026, 5, 10), &[]),
            mk_f("S-1", ymd(2026, 9, 1), &[]),
            mk_f("424B4", ymd(2026, 9, 15), &[]),
            mk_f("8-A12B", ymd(2026, 10, 1), &[]),
        ];
        assert!(
            detect_ipo_status(&IpoDetectionInput {
                today: ymd(2026, 12, 23),
                filings: &fs,
                ..Default::default()
            })
            .is_none()
        );
    }

    #[test]
    fn ignores_withdrawn_s1_ipo() {
        let fs = vec![
            mk_f("S-1", ymd(2026, 6, 1), &[]),
            mk_f("RW", ymd(2026, 7, 15), &[]),
        ];
        assert!(
            detect_ipo_status(&IpoDetectionInput {
                today: ymd(2026, 12, 23),
                filings: &fs,
                latest_13f_period: Some(ymd(2026, 9, 30)),
                ..Default::default()
            })
            .is_none()
        );
    }

    #[test]
    fn market_first_trade_confirms_recent_ipo_and_blocks_false_heuristic_on_mature_stock() {
        let (today, q3) = (ymd(2026, 12, 23), ymd(2026, 9, 30));
        let rec = detect_ipo_status(&IpoDetectionInput {
            today,
            market_first_trade_date: Some(ymd(2026, 7, 18)),
            latest_13f_period: Some(q3),
            earliest_13f_period: Some(q3),
            prior_13f_quarters_synced: 3,
            new_specialist_count: 4,
            ..Default::default()
        })
        .unwrap();
        assert!(
            (rec.confidence, rec.source, rec.is_ipo_debut_quarter)
                == (Confirmed, MarketFirstTrade, true)
        );
        assert!(
            detect_ipo_status(&IpoDetectionInput {
                today,
                market_first_trade_date: Some(ymd(2019, 5, 10)),
                latest_13f_period: Some(q3),
                earliest_13f_period: Some(q3),
                prior_13f_quarters_synced: 4,
                new_specialist_count: 3,
                ..Default::default()
            })
            .is_none()
        );
    }

    #[test]
    fn first_13f_syndicate_heuristic_requires_prior_quarters_and_all_new_specialists() {
        let (today, q3) = (ymd(2026, 12, 23), ymd(2026, 9, 30));
        assert!(
            detect_ipo_status(&IpoDetectionInput {
                today,
                latest_13f_period: Some(q3),
                earliest_13f_period: Some(q3),
                prior_13f_quarters_synced: 1,
                new_specialist_count: 3,
                ..Default::default()
            })
            .is_none()
        );
        let h = detect_ipo_status(&IpoDetectionInput {
            today,
            latest_13f_period: Some(q3),
            earliest_13f_period: Some(q3),
            prior_13f_quarters_synced: 3,
            new_specialist_count: 3,
            ..Default::default()
        })
        .unwrap();
        assert!(
            (h.confidence, h.source, h.is_ipo_debut_quarter)
                == (Heuristic, First13fSyndicate, true)
        );
    }

    #[test]
    fn detects_recent_reverse_merger_despite_old_shell_10k() {
        let (m, q3) = (ymd(2026, 8, 15), ymd(2026, 9, 30));
        let fs = vec![
            mk_f("10-K", ymd(2024, 3, 20), &[]),
            mk_f("S-4", ymd(2026, 5, 10), &[]),
            mk_f("8-K", m, &["5.01", "8.01"]),
        ];
        let rm = detect_ipo_status(&IpoDetectionInput {
            today: ymd(2026, 12, 23),
            filings: &fs,
            market_first_trade_date: Some(ymd(2018, 1, 10)),
            latest_13f_period: Some(q3),
            earliest_13f_period: Some(q3),
            dilution_1y_pct: Some(dec!(1200)),
            ..Default::default()
        })
        .unwrap();
        assert!(
            (rm.source, rm.ipo_date, rm.is_ipo_debut_quarter) == (SecReverseMerger, Some(m), true)
        );
    }
}
