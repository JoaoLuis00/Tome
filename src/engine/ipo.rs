//! Pure, zero-I/O recent IPO & reverse-merger detection for qualifying
//! debut-quarter 13F specialist appearances and Rule 4 share-conversion dilution.

use chrono::{Duration, NaiveDate};
use rust_decimal::{Decimal, dec};

use crate::domain::research::{IpoConfidence, IpoSignalSource, IpoStatus, SecFiling};

/// Trailing calendar window (in days) within which a newly listed company is labeled `Recent IPO`.
pub const RECENT_IPO_WINDOW_DAYS: i64 = 365;

/// Maximum days between an IPO/listing date and a 13F `period_of_report` for that quarter
/// to count as the issuer's IPO debut quarter (covers 90–92 day quarters + T+1/T+2 settlement).
pub const IPO_DEBUT_QUARTER_MAX_DAYS: i64 = 105;

/// Minimum prior distinct 13F quarters synced across tracked funds before the Tier-2
/// `First13fSyndicate` heuristic can fire for an unverified issuer.
pub const MIN_PRIOR_13F_QUARTERS_FOR_HEURISTIC: usize = 2;

/// Pure inputs for evaluating whether an issuer is a recent IPO or reverse merger.
#[derive(Debug, Default)]
pub struct IpoDetectionInput<'a> {
    pub today: NaiveDate,
    /// Cached SEC EDGAR filings for the asset (empty for unsynced 13F CUSIPs).
    pub filings: &'a [SecFiling],
    /// Verified first public trading date (from Yahoo `firstTradeDate` / `issuer_ipo_cache`).
    pub market_first_trade_date: Option<NaiveDate>,
    /// Earliest cached daily price date (only proves maturity if `> 365d` old; a short window
    /// from a 90d fetch does NOT imply an IPO).
    pub earliest_daily_price_date: Option<NaiveDate>,
    /// Latest 13F `period_of_report` in which tracked funds reported this issuer.
    pub latest_13f_period: Option<NaiveDate>,
    /// Earliest 13F `period_of_report` in which ANY enabled tracked fund ever reported this CUSIP.
    pub earliest_13f_period: Option<NaiveDate>,
    /// Number of distinct historical 13F quarters strictly earlier than `latest_13f_period`
    /// synced across tracked funds.
    pub prior_13f_quarters_synced: usize,
    /// Number of enabled specialist funds appearing as `NEW` in `latest_13f_period`.
    pub new_specialist_count: usize,
    /// Number of enabled specialist funds holding as `UNCHANGED`/`ADDED`/`TRIMMED` in `latest_13f_period`.
    pub continuing_specialist_count: usize,
    /// Optional 1-year share dilution percentage (used only as corroboration for reverse mergers).
    pub dilution_1y_pct: Option<Decimal>,
}

/// Detects whether an issuer is a recent IPO (within 365 days) or recent reverse merger,
/// and whether `latest_13f_period` represents its debut 13F quarter.
pub fn detect_ipo_status(input: &IpoDetectionInput<'_>) -> Option<IpoStatus> {
    let today = input.today;
    let window_start = today - Duration::days(RECENT_IPO_WINDOW_DAYS);

    let earliest_periodic = input
        .filings
        .iter()
        .filter(|f| is_periodic_report_form(&f.form_type))
        .map(|f| f.filing_date)
        .min();

    let has_old_periodic = earliest_periodic.is_some_and(|d| d < window_start);
    let has_old_13f = input.earliest_13f_period.is_some_and(|p| p < window_start);
    let has_old_market = input
        .market_first_trade_date
        .is_some_and(|d| d < window_start);
    let has_old_daily_price = input
        .earliest_daily_price_date
        .is_some_and(|d| d < window_start);

    // Path A: Confirmed Traditional SEC IPO (8-A12B / 424B4 / 10-12B / S-1 / F-1)
    if !has_old_periodic
        && !has_old_13f
        && !has_old_market
        && !has_old_daily_price
        && let Some(ipo_date) = detect_sec_ipo_date(input.filings, window_start, today, input)
    {
        let prior_periodic_exists =
            earliest_periodic.is_some_and(|d| d < ipo_date - Duration::days(30));
        let prior_13f_exists = input
            .earliest_13f_period
            .is_some_and(|p| p < ipo_date - Duration::days(5));
        let prior_market_exists = input
            .market_first_trade_date
            .is_some_and(|d| d < ipo_date - Duration::days(45));

        if !prior_periodic_exists && !prior_13f_exists && !prior_market_exists {
            return Some(build_confirmed_status(
                ipo_date,
                today,
                input.latest_13f_period,
                input.earliest_13f_period,
                IpoSignalSource::SecIpoFiling,
            ));
        }
    }

    // Path B: Confirmed Market First-Trade Date (Yahoo `firstTradeDate` / cached listing date)
    if let Some(first_trade) = input.market_first_trade_date {
        let days = (today - first_trade).num_days();
        if (0..=RECENT_IPO_WINDOW_DAYS).contains(&days)
            && !has_old_periodic
            && !has_old_13f
            && !has_old_daily_price
            && input
                .earliest_13f_period
                .is_none_or(|p| p >= first_trade - Duration::days(5))
        {
            return Some(build_confirmed_status(
                first_trade,
                today,
                input.latest_13f_period,
                input.earliest_13f_period,
                IpoSignalSource::MarketFirstTrade,
            ));
        }
    }

    // Path C: Confirmed SEC Reverse Merger (8-K Item 5.01 Change in Control + S-4 or >=500% share jump)
    if let Some(merger_date) = detect_sec_reverse_merger_date(
        input.filings,
        window_start,
        today,
        input.dilution_1y_pct,
        input.latest_13f_period,
        input.earliest_13f_period,
        input.prior_13f_quarters_synced,
        input.new_specialist_count,
    ) {
        return Some(build_confirmed_status(
            merger_date,
            today,
            input.latest_13f_period,
            input.earliest_13f_period,
            IpoSignalSource::SecReverseMerger,
        ));
    }

    // Path D: Tier-2 Heuristic — First-ever 13F Syndicate Debut (only when unverified &
    // no market/SEC/13F evidence contradicts recent listing).
    let no_contradicting_history = !has_old_periodic
        && !has_old_13f
        && !has_old_market
        && !has_old_daily_price
        && input.market_first_trade_date.is_none();

    if no_contradicting_history
        && input.prior_13f_quarters_synced >= MIN_PRIOR_13F_QUARTERS_FOR_HEURISTIC
        && let Some(latest_p) = input.latest_13f_period
        && input.earliest_13f_period == Some(latest_p)
        && input.new_specialist_count >= 2
        && input.continuing_specialist_count == 0
    {
        return Some(IpoStatus {
            ipo_date: None,
            days_since_ipo: None,
            is_recent_ipo: true,
            is_ipo_debut_quarter: true,
            confidence: IpoConfidence::Heuristic,
            source: IpoSignalSource::First13fSyndicate,
            label: "First 13F Qtr".to_string(),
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
    let Some(latest_p) = latest_13f_period else {
        return false;
    };
    // If any tracked fund already reported this issuer in an earlier quarter, `latest_p` is Q+1 or later.
    if earliest_13f_period.is_some_and(|ep| ep < latest_p) {
        return false;
    }
    // Allow small negative delta (up to -5d) when 424B4 is filed T+1/T+2 right after quarter-end.
    let delta_days = (latest_p - ipo_date).num_days();
    (-5..=IPO_DEBUT_QUARTER_MAX_DAYS).contains(&delta_days)
}

fn build_confirmed_status(
    ipo_date: NaiveDate,
    today: NaiveDate,
    latest_13f_period: Option<NaiveDate>,
    earliest_13f_period: Option<NaiveDate>,
    source: IpoSignalSource,
) -> IpoStatus {
    let days_since = (today - ipo_date).num_days().max(0);
    let debut = is_ipo_debut_quarter(ipo_date, latest_13f_period, earliest_13f_period);
    let label = match source {
        IpoSignalSource::SecReverseMerger => format!("Recent Reverse Merger ({ipo_date})"),
        _ => format!("Recent IPO ({ipo_date})"),
    };
    IpoStatus {
        ipo_date: Some(ipo_date),
        days_since_ipo: Some(days_since),
        is_recent_ipo: true,
        is_ipo_debut_quarter: debut,
        confidence: IpoConfidence::Confirmed,
        source,
        label,
    }
}

fn normalize_form(form: &str) -> String {
    let upper = form.trim().to_ascii_uppercase();
    upper.strip_suffix("/A").unwrap_or(&upper).to_string()
}

fn is_periodic_report_form(form: &str) -> bool {
    matches!(
        normalize_form(form).as_str(),
        "10-K" | "10-Q" | "20-F" | "40-F" | "10-KT" | "10-QT"
    )
}

fn detect_sec_ipo_date(
    filings: &[SecFiling],
    window_start: NaiveDate,
    today: NaiveDate,
    input: &IpoDetectionInput<'_>,
) -> Option<NaiveDate> {
    if filings.is_empty() {
        return None;
    }

    let latest_rw = filings
        .iter()
        .filter(|f| normalize_form(&f.form_type) == "RW")
        .map(|f| f.filing_date)
        .max();

    // Primary IPO completion / exchange-listing forms (earliest within window anchors the IPO,
    // avoiding later follow-on 424B4s).
    let primary_anchor = filings
        .iter()
        .filter(|f| {
            f.filing_date >= window_start
                && f.filing_date <= today
                && matches!(
                    normalize_form(&f.form_type).as_str(),
                    "8-A12B" | "424B4" | "10-12B"
                )
        })
        .map(|f| f.filing_date)
        .min();

    if let Some(date) = primary_anchor {
        if latest_rw.is_some_and(|rw| rw > date) {
            return None;
        }
        return Some(date);
    }

    // Fallback to earliest S-1 / F-1 / EFFECT within the window so a later resale S-1 never
    // masks an earlier EFFECT or shifts the anchor after the debut 13F quarter.
    let reg_anchor = filings
        .iter()
        .filter(|f| {
            f.filing_date >= window_start
                && f.filing_date <= today
                && matches!(
                    normalize_form(&f.form_type).as_str(),
                    "S-1" | "F-1" | "S-1MEF" | "F-1MEF"
                )
        })
        .map(|f| f.filing_date)
        .min();

    let reg_date = reg_anchor?;
    if latest_rw.is_some_and(|rw| rw >= reg_date) {
        return None;
    }

    let effect_date = filings
        .iter()
        .filter(|f| {
            f.filing_date >= reg_date
                && f.filing_date <= today
                && normalize_form(&f.form_type) == "EFFECT"
        })
        .map(|f| f.filing_date)
        .min();

    if let Some(eff) = effect_date {
        return Some(eff);
    }

    // Without 8-A12B/424B4/EFFECT, only anchor to S-1/F-1 if there is public market or 13F evidence.
    if input.latest_13f_period.is_some() || input.market_first_trade_date.is_some() {
        Some(reg_date)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn detect_sec_reverse_merger_date(
    filings: &[SecFiling],
    window_start: NaiveDate,
    today: NaiveDate,
    dilution_1y_pct: Option<Decimal>,
    latest_13f_period: Option<NaiveDate>,
    earliest_13f_period: Option<NaiveDate>,
    prior_13f_quarters_synced: usize,
    new_specialist_count: usize,
) -> Option<NaiveDate> {
    let merger_8k_date = filings
        .iter()
        .filter(|f| {
            f.filing_date >= window_start
                && f.filing_date <= today
                && normalize_form(&f.form_type) == "8-K"
                && f.items.iter().any(|item| item.trim() == "5.01")
        })
        .map(|f| f.filing_date)
        .max()?;

    let has_recent_s4 = filings.iter().any(|f| {
        matches!(normalize_form(&f.form_type).as_str(), "S-4" | "F-4")
            && (f.filing_date - merger_8k_date).num_days().abs() <= 180
    });
    let has_massive_share_conversion = dilution_1y_pct.is_some_and(|d| d >= dec!(500));
    let has_debut_syndicate = prior_13f_quarters_synced >= MIN_PRIOR_13F_QUARTERS_FOR_HEURISTIC
        && latest_13f_period.is_some()
        && earliest_13f_period == latest_13f_period
        && new_specialist_count >= 2;

    if has_recent_s4 || has_massive_share_conversion || has_debut_syndicate {
        Some(merger_8k_date)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::FilingCategory;
    use crate::ids::AssetId;

    fn make_filing(form_type: &str, date: NaiveDate, items: &[&str]) -> SecFiling {
        SecFiling {
            asset_id: AssetId::new(),
            accession_number: format!("000000-{form_type}-{date}"),
            form_type: form_type.to_string(),
            category: FilingCategory::from_form_type(form_type),
            filing_date: date,
            report_date: None,
            primary_document: None,
            description: None,
            sec_url: "https://sec.test".into(),
            source: "sec_edgar".into(),
            items: items.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn detects_confirmed_sec_ipo_and_debut_vs_subsequent_quarter() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let ipo_date = NaiveDate::from_ymd_opt(2026, 9, 28).unwrap();
        let q3 = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
        let q4 = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();

        let filings = vec![
            make_filing("S-1", NaiveDate::from_ymd_opt(2026, 8, 10).unwrap(), &[]),
            make_filing("8-A12B", ipo_date, &[]),
            make_filing("424B4", NaiveDate::from_ymd_opt(2026, 9, 29).unwrap(), &[]),
            make_filing("10-Q", NaiveDate::from_ymd_opt(2026, 11, 12).unwrap(), &[]),
        ];

        // Q3 debut quarter: is_recent_ipo = true, is_ipo_debut_quarter = true
        let q3_status = detect_ipo_status(&IpoDetectionInput {
            today,
            filings: &filings,
            latest_13f_period: Some(q3),
            earliest_13f_period: Some(q3),
            ..Default::default()
        })
        .expect("should detect confirmed SEC IPO");
        assert_eq!(q3_status.ipo_date, Some(ipo_date));
        assert!(q3_status.is_recent_ipo);
        assert!(q3_status.is_ipo_debut_quarter);
        assert_eq!(q3_status.confidence, IpoConfidence::Confirmed);
        assert_eq!(q3_status.source, IpoSignalSource::SecIpoFiling);

        // Q4 (when already held in Q3): still Recent IPO, NOT debut quarter
        let q4_status = detect_ipo_status(&IpoDetectionInput {
            today: NaiveDate::from_ymd_opt(2027, 2, 15).unwrap(),
            filings: &filings,
            latest_13f_period: Some(q4),
            earliest_13f_period: Some(q3),
            ..Default::default()
        })
        .expect("still recent IPO within 365d");
        assert!(q4_status.is_recent_ipo);
        assert!(!q4_status.is_ipo_debut_quarter);

        // T+1 quarter-boundary settlement: IPO Sept 28, first 13F appears in Q4 (94d <= 105d)
        let t_plus_1 = detect_ipo_status(&IpoDetectionInput {
            today: NaiveDate::from_ymd_opt(2027, 2, 15).unwrap(),
            filings: &filings,
            latest_13f_period: Some(q4),
            earliest_13f_period: Some(q4),
            ..Default::default()
        })
        .unwrap();
        assert!(t_plus_1.is_ipo_debut_quarter);
    }

    #[test]
    fn ignores_follow_on_s1_or_424b4_or_poison_pill_8a12b_for_mature_public_biotech() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let filings = vec![
            make_filing("10-Q", NaiveDate::from_ymd_opt(2026, 5, 10).unwrap(), &[]),
            make_filing("S-1", NaiveDate::from_ymd_opt(2026, 9, 1).unwrap(), &[]),
            make_filing("424B4", NaiveDate::from_ymd_opt(2026, 9, 15).unwrap(), &[]),
            make_filing("8-A12B", NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(), &[]),
        ];

        // 10-Q filed 4 months before the 424B4 proves issuer was already public!
        let status = detect_ipo_status(&IpoDetectionInput {
            today,
            filings: &filings,
            ..Default::default()
        });
        assert!(status.is_none());
    }

    #[test]
    fn ignores_withdrawn_s1_ipo() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let filings = vec![
            make_filing("S-1", NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(), &[]),
            make_filing("RW", NaiveDate::from_ymd_opt(2026, 7, 15).unwrap(), &[]),
        ];
        assert!(
            detect_ipo_status(&IpoDetectionInput {
                today,
                filings: &filings,
                latest_13f_period: Some(NaiveDate::from_ymd_opt(2026, 9, 30).unwrap()),
                ..Default::default()
            })
            .is_none()
        );
    }

    #[test]
    fn market_first_trade_confirms_recent_ipo_and_blocks_false_heuristic_on_mature_stock() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let q3 = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();

        // Confirmed recent IPO from Yahoo first_trade_date
        let recent = detect_ipo_status(&IpoDetectionInput {
            today,
            market_first_trade_date: Some(NaiveDate::from_ymd_opt(2026, 7, 18).unwrap()),
            latest_13f_period: Some(q3),
            earliest_13f_period: Some(q3),
            prior_13f_quarters_synced: 3,
            new_specialist_count: 4,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(recent.confidence, IpoConfidence::Confirmed);
        assert_eq!(recent.source, IpoSignalSource::MarketFirstTrade);
        assert!(recent.is_ipo_debut_quarter);

        // Mature stock (listed 2019) that 3 specialists suddenly bought after Phase 2 readout
        // must NOT trigger First13fSyndicate heuristic!
        let mature_breakout = detect_ipo_status(&IpoDetectionInput {
            today,
            market_first_trade_date: Some(NaiveDate::from_ymd_opt(2019, 5, 10).unwrap()),
            latest_13f_period: Some(q3),
            earliest_13f_period: Some(q3),
            prior_13f_quarters_synced: 4,
            new_specialist_count: 3,
            continuing_specialist_count: 0,
            ..Default::default()
        });
        assert!(mature_breakout.is_none());
    }

    #[test]
    fn first_13f_syndicate_heuristic_requires_prior_quarters_and_all_new_specialists() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let q3 = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();

        // Only 1 prior quarter synced -> do NOT fire
        assert!(
            detect_ipo_status(&IpoDetectionInput {
                today,
                latest_13f_period: Some(q3),
                earliest_13f_period: Some(q3),
                prior_13f_quarters_synced: 1,
                new_specialist_count: 3,
                continuing_specialist_count: 0,
                ..Default::default()
            })
            .is_none()
        );

        // >=2 prior quarters synced, zero prior holdings, 3 NEW specialists -> Heuristic debut
        let h = detect_ipo_status(&IpoDetectionInput {
            today,
            latest_13f_period: Some(q3),
            earliest_13f_period: Some(q3),
            prior_13f_quarters_synced: 3,
            new_specialist_count: 3,
            continuing_specialist_count: 0,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(h.confidence, IpoConfidence::Heuristic);
        assert_eq!(h.source, IpoSignalSource::First13fSyndicate);
        assert!(h.is_ipo_debut_quarter);
    }

    #[test]
    fn detects_recent_reverse_merger_despite_old_shell_10k() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let merger = NaiveDate::from_ymd_opt(2026, 8, 15).unwrap();
        let filings = vec![
            make_filing("10-K", NaiveDate::from_ymd_opt(2024, 3, 20).unwrap(), &[]),
            make_filing("S-4", NaiveDate::from_ymd_opt(2026, 5, 10).unwrap(), &[]),
            make_filing("8-K", merger, &["5.01", "8.01"]),
        ];

        let rm = detect_ipo_status(&IpoDetectionInput {
            today,
            filings: &filings,
            market_first_trade_date: Some(NaiveDate::from_ymd_opt(2018, 1, 10).unwrap()),
            latest_13f_period: Some(NaiveDate::from_ymd_opt(2026, 9, 30).unwrap()),
            earliest_13f_period: Some(NaiveDate::from_ymd_opt(2026, 9, 30).unwrap()),
            dilution_1y_pct: Some(dec!(1200)),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(rm.source, IpoSignalSource::SecReverseMerger);
        assert_eq!(rm.ipo_date, Some(merger));
        assert!(rm.is_ipo_debut_quarter);
    }
}
