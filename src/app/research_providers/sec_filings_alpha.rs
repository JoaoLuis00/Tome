//! Zero-key SEC EDGAR alpha filing parsers and deterministic text extractors.

use std::str::FromStr;

use chrono::NaiveDate;
use quick_xml::Reader;
use quick_xml::events::Event;
use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::http::fetch_err;
use crate::domain::captable_forensics::{
    BlockerCap, CicRetention8kInput, ExecutiveRole, InsiderBuyInput,
};
use crate::domain::research::normalize_sec_cik;
use crate::research_data::ResearchDataError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlphaFilingKind {
    BeneficialOwnership13D,
    BeneficialOwnership13G,
    InsiderForm4,
    Material8kItem502,
    PipeOrShelfOffering,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecAlphaFilingRef {
    pub accession_number: String,
    pub form_type: String,
    pub kind: AlphaFilingKind,
    pub filing_date: NaiveDate,
    #[serde(default)]
    pub report_date: Option<NaiveDate>,
    #[serde(default)]
    pub primary_document: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub items: Vec<String>,
    pub sec_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SecAlphaSubmissionsSummary {
    pub cik: String,
    #[serde(default)]
    pub entity_name: Option<String>,
    #[serde(default)]
    pub beneficial_ownership_filings: Vec<SecAlphaFilingRef>,
    #[serde(default)]
    pub form4_filings: Vec<SecAlphaFilingRef>,
    #[serde(default)]
    pub item_502_8k_filings: Vec<SecAlphaFilingRef>,
    #[serde(default)]
    pub offering_filings: Vec<SecAlphaFilingRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Cic8kTextSignal {
    pub is_cic_or_retention_agreement: bool,
    pub accelerated_vesting_on_cic: bool,
    #[serde(default)]
    pub covered_roles: Vec<ExecutiveRole>,
    #[serde(default)]
    pub matched_phrases: Vec<String>,
}

fn json_str_array(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn json_items_array(val: Option<&Value>) -> Vec<Vec<String>> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| match v {
                    Value::Array(items) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                    Value::String(s) => s
                        .split(',')
                        .map(|p| p.trim().to_string())
                        .filter(|p| !p.is_empty())
                        .collect(),
                    _ => Vec::new(),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_submissions_alpha_filings(
    cik: &str,
    root: &Value,
) -> Result<SecAlphaSubmissionsSummary, ResearchDataError> {
    let norm_cik =
        normalize_sec_cik(cik).map_err(|reason| fetch_err("sec_filings_alpha", reason))?;
    let entity_name = root
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let recent = root
        .pointer("/filings/recent")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            fetch_err(
                "sec_filings_alpha",
                "missing `filings.recent` object in SEC submissions payload",
            )
        })?;

    let (accessions, forms, filing_dates, report_dates, primary_docs, descriptions, items_rows) = (
        json_str_array(recent.get("accessionNumber")),
        json_str_array(recent.get("form")),
        json_str_array(recent.get("filingDate")),
        json_str_array(recent.get("reportDate")),
        json_str_array(recent.get("primaryDocument")),
        json_str_array(recent.get("primaryDocDescription")),
        json_items_array(recent.get("items")),
    );

    let cik_num = norm_cik.trim_start_matches('0');
    let cik_path = if cik_num.is_empty() { "0" } else { cik_num }.to_string();
    let mut summary = SecAlphaSubmissionsSummary {
        cik: norm_cik,
        entity_name,
        ..Default::default()
    };

    let opt_str = |v: &[String], idx: usize| {
        v.get(idx)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    for i in 0..accessions.len().min(forms.len()).min(filing_dates.len()) {
        let (acc, form) = (accessions[i].trim(), forms[i].trim());
        let Ok(filing_date) = NaiveDate::parse_from_str(filing_dates[i].trim(), "%Y-%m-%d") else {
            continue;
        };
        if acc.is_empty() || form.is_empty() {
            continue;
        }
        let report_date =
            opt_str(&report_dates, i).and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok());
        let primary_document = opt_str(&primary_docs, i);
        let description = opt_str(&descriptions, i);
        let items = items_rows.get(i).cloned().unwrap_or_default();
        let acc_nodash = acc.replace('-', "");
        let sec_url = match primary_document.as_deref() {
            Some(doc) => {
                format!("https://www.sec.gov/Archives/edgar/data/{cik_path}/{acc_nodash}/{doc}")
            }
            None => format!(
                "https://www.sec.gov/Archives/edgar/data/{cik_path}/{acc_nodash}/{acc}-index.htm"
            ),
        };

        let make_ref = |kind| SecAlphaFilingRef {
            accession_number: acc.to_string(),
            form_type: form.to_string(),
            kind,
            filing_date,
            report_date,
            primary_document: primary_document.clone(),
            description: description.clone(),
            items: items.clone(),
            sec_url: sec_url.clone(),
        };

        let form_upper = form.to_ascii_uppercase();
        if form_upper.starts_with("SC 13D") || form_upper.starts_with("SCHEDULE 13D") {
            summary
                .beneficial_ownership_filings
                .push(make_ref(AlphaFilingKind::BeneficialOwnership13D));
        } else if form_upper.starts_with("SC 13G") || form_upper.starts_with("SCHEDULE 13G") {
            summary
                .beneficial_ownership_filings
                .push(make_ref(AlphaFilingKind::BeneficialOwnership13G));
        } else if form_upper == "4" || form_upper == "4/A" {
            summary
                .form4_filings
                .push(make_ref(AlphaFilingKind::InsiderForm4));
        } else if form_upper == "8-K" || form_upper == "8-K/A" {
            if items.iter().any(|it| it == "5.02") {
                summary
                    .item_502_8k_filings
                    .push(make_ref(AlphaFilingKind::Material8kItem502));
            }
            if items.iter().any(|it| it == "3.02") {
                summary
                    .offering_filings
                    .push(make_ref(AlphaFilingKind::PipeOrShelfOffering));
            }
        } else if matches!(
            form_upper.as_str(),
            "424B5" | "424B3" | "424B7" | "S-3" | "S-3ASR" | "S-3/A" | "F-3"
        ) {
            summary
                .offering_filings
                .push(make_ref(AlphaFilingKind::PipeOrShelfOffering));
        }
    }
    Ok(summary)
}

fn extract_percentages(text: &str) -> Vec<Decimal> {
    let bytes = text.as_bytes();
    let mut results = Vec::new();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'%' {
            continue;
        }
        let mut start = i;
        while start > 0 && bytes[start - 1] == b' ' {
            start -= 1;
        }
        let num_end = start;
        let mut dot_seen = false;
        while start > 0 {
            let c = bytes[start - 1];
            if c.is_ascii_digit() {
                start -= 1;
            } else if c == b'.' && !dot_seen {
                dot_seen = true;
                start -= 1;
            } else {
                break;
            }
        }
        if start < num_end
            && let Ok(num) = Decimal::from_str(&text[start..num_end])
        {
            results.push(num);
        }
    }
    results
}

pub fn extract_blocker_cap_from_text(text: &str) -> Option<BlockerCap> {
    let lower = text.to_ascii_lowercase();
    const CUES: &[&str] = &[
        "beneficial ownership limitation",
        "beneficial ownership blocker",
        "beneficial ownership cap",
        "maximum percentage",
        "may not exercise",
        "cannot exercise",
        "prohibits the holder from exercising",
        "exceeding",
        "blocker",
    ];
    if !CUES.iter().any(|c| lower.contains(c)) {
        return None;
    }
    let pcts = extract_percentages(&lower);
    for &p in &pcts {
        if p == dec!(4.99) {
            return Some(BlockerCap::Cap499);
        }
        if p == dec!(9.99) {
            return Some(BlockerCap::Cap999);
        }
        if p == dec!(19.99) {
            return Some(BlockerCap::Cap1999);
        }
    }
    pcts.into_iter()
        .find(|&p| p > Decimal::ZERO && p <= dec!(25))
        .map(BlockerCap::Custom)
}

pub fn extract_warrant_coverage_from_text(text: &str) -> Option<Decimal> {
    let lower = text.to_ascii_lowercase();
    if [
        "no warrants",
        "zero warrants",
        "without warrants",
        "without accompanying warrants",
        "no accompanying warrants",
    ]
    .iter()
    .any(|c| lower.contains(c))
    {
        return Some(Decimal::ZERO);
    }
    if let Some(idx) = lower.find("warrant coverage") {
        let slice =
            &lower[idx.saturating_sub(24)..(idx + "warrant coverage".len() + 24).min(lower.len())];
        if let Some(&p) = extract_percentages(slice).first() {
            return Some(p.round_dp(2));
        }
    }
    let frac_rules: &[(&[&str], Decimal)] = &[
        (
            &[
                "one-half of one warrant",
                "half-warrant",
                "half warrant",
                "0.5 warrant",
                "0.50 warrant",
                "warrant to purchase 0.5",
            ],
            dec!(50),
        ),
        (
            &[
                "three-quarters of one warrant",
                "0.75 warrant",
                "warrant to purchase 0.75",
            ],
            dec!(75),
        ),
        (
            &[
                "one-quarter of one warrant",
                "0.25 warrant",
                "warrant to purchase 0.25",
            ],
            dec!(25),
        ),
        (
            &[
                "full warrant",
                "1.0 warrant",
                "one whole warrant",
                "accompanying warrant to purchase one share",
                "accompanying warrant to purchase 1 share",
            ],
            dec!(100),
        ),
    ];
    for (cues, pct) in frac_rules {
        if cues.iter().any(|c| lower.contains(c)) {
            return Some(*pct);
        }
    }
    let mentions_prefunded =
        lower.contains("pre-funded warrant") || lower.contains("prefunded warrant");
    let mentions_kicker = [
        "accompanying warrant",
        "common stock warrant",
        "series a warrant",
        "warrant coverage",
    ]
    .iter()
    .any(|c| lower.contains(c));
    (mentions_prefunded && !mentions_kicker).then_some(Decimal::ZERO)
}

pub fn extract_cic_retention_from_8k_text(text: &str) -> Cic8kTextSignal {
    let lower = text.to_ascii_lowercase();
    let mut matched_phrases = Vec::new();
    for cue in [
        "change in control",
        "change of control",
        "retention agreement",
        "retention bonus",
        "executive severance",
        "double-trigger",
        "single-trigger",
    ] {
        if lower.contains(cue) {
            matched_phrases.push(cue.to_string());
        }
    }
    let is_cic_or_retention_agreement = !matched_phrases.is_empty();

    let mut accelerated_vesting_on_cic = false;
    for cue in [
        "accelerated vesting",
        "100% vesting",
        "full acceleration",
        "immediate vesting",
        "accelerate vesting",
    ] {
        if lower.contains(cue) {
            accelerated_vesting_on_cic = true;
            matched_phrases.push(cue.to_string());
        }
    }

    let role_rules = [
        (
            ExecutiveRole::Ceo,
            &["chief executive officer", " ceo ", "(ceo)"][..],
        ),
        (
            ExecutiveRole::Cmo,
            &["chief medical officer", " cmo ", "(cmo)"][..],
        ),
        (
            ExecutiveRole::Cso,
            &["chief scientific officer", " cso ", "(cso)"][..],
        ),
        (
            ExecutiveRole::Cfo,
            &["chief financial officer", " cfo ", "(cfo)"][..],
        ),
    ];
    let covered_roles = role_rules
        .into_iter()
        .filter_map(|(r, cues)| cues.iter().any(|c| lower.contains(c)).then_some(r))
        .collect();

    Cic8kTextSignal {
        is_cic_or_retention_agreement,
        accelerated_vesting_on_cic,
        covered_roles,
        matched_phrases,
    }
}

pub fn build_cic_8k_input(filing: &SecAlphaFilingRef, text: &str) -> CicRetention8kInput {
    let sig = extract_cic_retention_from_8k_text(text);
    CicRetention8kInput {
        filing_date: filing.filing_date,
        accession_number: filing.accession_number.clone(),
        has_item_502: filing.items.iter().any(|i| i == "5.02"),
        is_cic_or_retention_agreement: sig.is_cic_or_retention_agreement,
        accelerated_vesting_on_cic: sig.accelerated_vesting_on_cic,
        covered_roles: sig.covered_roles,
        summary: if sig.matched_phrases.is_empty() {
            filing
                .description
                .clone()
                .unwrap_or_else(|| "8-K Item 5.02 filing".into())
        } else {
            format!("Detected: {}", sig.matched_phrases.join(", "))
        },
    }
}

fn classify_executive_role(officer_title: &str, is_director: bool) -> ExecutiveRole {
    let lower = officer_title.to_ascii_lowercase();
    if lower.contains("chief medical") || lower == "cmo" || lower.contains(" cmo") {
        ExecutiveRole::Cmo
    } else if lower.contains("chief scientific") || lower == "cso" || lower.contains(" cso") {
        ExecutiveRole::Cso
    } else if lower.contains("chief executive") || lower == "ceo" || lower.contains(" ceo") {
        ExecutiveRole::Ceo
    } else if lower.contains("chief financial") || lower == "cfo" || lower.contains(" cfo") {
        ExecutiveRole::Cfo
    } else if !lower.trim().is_empty() || !is_director {
        ExecutiveRole::OtherOfficer
    } else {
        ExecutiveRole::BoardDirector
    }
}

pub fn parse_form4_xml_open_market_buys(
    xml: &str,
    filing_date: NaiveDate,
    accession_number: Option<String>,
) -> Vec<InsiderBuyInput> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let (mut path, mut owner_name, mut officer_title) =
        (Vec::<String>::new(), String::new(), String::new());
    let (mut is_director, mut aff_10b5_one, mut footnote_10b5_1) = (false, false, false);
    let (mut in_tx, mut tx_code, mut tx_shares, mut tx_price) =
        (false, String::new(), Decimal::ZERO, Decimal::ZERO);
    let mut raw_buys = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "nonDerivativeTransaction" {
                    in_tx = true;
                    tx_code.clear();
                    tx_shares = Decimal::ZERO;
                    tx_price = Decimal::ZERO;
                }
                path.push(tag);
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if tag == "nonDerivativeTransaction" && in_tx {
                    if tx_code.eq_ignore_ascii_case("P") && tx_shares > Decimal::ZERO {
                        raw_buys.push((tx_shares, tx_price));
                    }
                    in_tx = false;
                }
                path.pop();
            }
            Ok(Event::Text(e)) => {
                let text = e.unescape().map(|s| s.into_owned()).unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                let current = path.last().map(String::as_str).unwrap_or("");
                let parent = path
                    .len()
                    .checked_sub(2)
                    .map(|i| path[i].as_str())
                    .unwrap_or("");
                let is_one = text == "1" || text.eq_ignore_ascii_case("true");
                match current {
                    "rptOwnerName" => owner_name = text,
                    "officerTitle" => officer_title = text,
                    "isDirector" => is_director = is_one,
                    "aff10b5One" => aff_10b5_one = is_one,
                    "footnote" if text.to_ascii_lowercase().contains("10b5-1") => {
                        footnote_10b5_1 = true
                    }
                    "transactionCode" if in_tx => tx_code = text,
                    "value" if in_tx && parent == "transactionShares" => {
                        if let Ok(v) = Decimal::from_str(&text) {
                            tx_shares = v;
                        }
                    }
                    "value" if in_tx && parent == "transactionPricePerShare" => {
                        if let Ok(v) = Decimal::from_str(&text) {
                            tx_price = v;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    let role = classify_executive_role(&officer_title, is_director);
    let is_10b5_1_plan = aff_10b5_one || footnote_10b5_1;
    raw_buys
        .into_iter()
        .map(|(shares, price)| InsiderBuyInput {
            filing_date,
            insider_name: owner_name.clone(),
            role,
            shares_purchased: shares,
            price_per_share: price,
            total_value_usd: (shares * price).round_dp(2),
            is_10b5_1_plan,
            is_open_market_purchase: true,
            accession_number: accession_number.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use rust_decimal::dec;
    use serde_json::json;

    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn parse_submissions_alpha_filings_classifies_13d_13g_form4_8k502_and_offerings() {
        let payload = json!({
            "cik": "0001812345",
            "name": "Example Biotech Therapeutics, Inc.",
            "filings": {
                "recent": {
                    "accessionNumber": ["0001193125-26-000001", "0001193125-26-000002", "0001193125-26-000003", "0001193125-26-000004", "0001193125-26-000005", "0001193125-26-000006"],
                    "form": ["SC 13G/A", "SC 13D", "4", "8-K", "424B5", "10-Q"],
                    "filingDate": ["2026-02-14", "2026-02-20", "2026-03-01", "2026-03-05", "2026-03-10", "2026-03-15"],
                    "reportDate": ["", "", "2026-02-28", "2026-03-04", "", "2026-03-31"],
                    "primaryDocument": ["sc13ga.htm", "sc13d.htm", "xslF345X05/form4.xml", "d8k.htm", "d424b5.htm", "d10q.htm"],
                    "primaryDocDescription": ["SCHEDULE 13G/A", "SCHEDULE 13D", "FORM 4", "8-K CIC RETENTION", "PROSPECTUS SUPPLEMENT", "10-Q"],
                    "items": [[], [], [], ["5.02", "3.02"], [], []]
                }
            }
        });
        let s = parse_submissions_alpha_filings("1812345", &payload).unwrap();
        assert_eq!(
            (s.cik.as_str(), s.entity_name.as_deref()),
            ("0001812345", Some("Example Biotech Therapeutics, Inc."))
        );
        assert_eq!(s.beneficial_ownership_filings.len(), 2);
        assert_eq!(
            (
                s.beneficial_ownership_filings[0].kind,
                s.beneficial_ownership_filings[1].kind
            ),
            (
                AlphaFilingKind::BeneficialOwnership13G,
                AlphaFilingKind::BeneficialOwnership13D
            )
        );
        assert_eq!(
            (
                s.form4_filings.len(),
                s.item_502_8k_filings.len(),
                s.offering_filings.len()
            ),
            (1, 1, 2)
        );
        assert_eq!(
            s.offering_filings[1].sec_url,
            "https://www.sec.gov/Archives/edgar/data/1812345/000119312526000005/d424b5.htm"
        );
    }

    #[test]
    fn extract_blocker_cap_detects_499_999_1999_and_ignores_unrelated_pcts() {
        assert_eq!(
            extract_blocker_cap_from_text(
                "Each pre-funded warrant contains a beneficial ownership limitation that prohibits the holder from exercising if the holder would beneficially own in excess of 9.99% of our outstanding common stock."
            ),
            Some(BlockerCap::Cap999)
        );
        assert_eq!(
            extract_blocker_cap_from_text(
                "Subject to a 4.99% beneficial ownership blocker, the holder may not exercise the pre-funded warrants."
            ),
            Some(BlockerCap::Cap499)
        );
        assert_eq!(
            extract_blocker_cap_from_text(
                "The maximum percentage blocker cap on conversion of Series A Preferred Stock is 19.99%."
            ),
            Some(BlockerCap::Cap1999)
        );
        assert_eq!(
            extract_blocker_cap_from_text(
                "Revenue increased 14.5% year-over-year in the fourth quarter."
            ),
            None
        );
    }

    #[test]
    fn extract_warrant_coverage_handles_zero_prefunded_half_and_full_warrants() {
        assert_eq!(
            extract_warrant_coverage_from_text(
                "The private placement consists of common stock and pre-funded warrants in lieu of common stock, with no warrants issued as kickers."
            ),
            Some(Decimal::ZERO)
        );
        assert_eq!(
            extract_warrant_coverage_from_text(
                "Investors purchased shares of common stock and pre-funded warrants in lieu of common shares at $18.00 per share."
            ),
            Some(Decimal::ZERO)
        );
        assert_eq!(
            extract_warrant_coverage_from_text(
                "The offering includes 75% warrant coverage exercisable at $5.50 per share."
            ),
            Some(dec!(75))
        );
        assert_eq!(
            extract_warrant_coverage_from_text(
                "Each share was sold together with one-half of one warrant to purchase common stock."
            ),
            Some(dec!(50))
        );
        assert_eq!(
            extract_warrant_coverage_from_text(
                "Units consist of one share and an accompanying warrant to purchase one share of common stock."
            ),
            Some(dec!(100))
        );
    }

    #[test]
    fn extract_cic_retention_8k_detects_acceleration_and_roles() {
        let sig = extract_cic_retention_from_8k_text(
            "Under Item 5.02, the Board approved an Executive Retention Agreement and Change in Control severance plan for the Chief Executive Officer and Chief Medical Officer providing 100% accelerated vesting upon a double-trigger change in control.",
        );
        assert!(sig.is_cic_or_retention_agreement && sig.accelerated_vesting_on_cic);
        assert!(
            sig.covered_roles.contains(&ExecutiveRole::Ceo)
                && sig.covered_roles.contains(&ExecutiveRole::Cmo)
        );
    }

    #[test]
    fn parse_form4_xml_extracts_non_10b5_1_cmo_buy_and_flags_10b5_1() {
        let xml_discretionary = r#"
        <ownershipDocument><aff10b5One>0</aff10b5One>
            <reportingOwner><reportingOwnerId><rptOwnerName>Vance Elena MD</rptOwnerName></reportingOwnerId>
                <reportingOwnerRelationship><isDirector>0</isDirector><isOfficer>1</isOfficer><officerTitle>Chief Medical Officer</officerTitle></reportingOwnerRelationship></reportingOwner>
            <nonDerivativeTable>
                <nonDerivativeTransaction><transactionCoding><transactionCode>P</transactionCode></transactionCoding>
                    <transactionAmounts><transactionShares><value>12000</value></transactionShares><transactionPricePerShare><value>15.25</value></transactionPricePerShare></transactionAmounts></nonDerivativeTransaction>
                <nonDerivativeTransaction><transactionCoding><transactionCode>S</transactionCode></transactionCoding>
                    <transactionAmounts><transactionShares><value>500</value></transactionShares><transactionPricePerShare><value>16.00</value></transactionPricePerShare></transactionAmounts></nonDerivativeTransaction>
            </nonDerivativeTable></ownershipDocument>"#;
        let buys = parse_form4_xml_open_market_buys(
            xml_discretionary,
            d(2026, 3, 1),
            Some("0001209191-26-000111".into()),
        );
        assert_eq!(buys.len(), 1);
        assert_eq!(
            (
                buys[0].insider_name.as_str(),
                buys[0].role,
                buys[0].shares_purchased,
                buys[0].price_per_share,
                buys[0].total_value_usd
            ),
            (
                "Vance Elena MD",
                ExecutiveRole::Cmo,
                dec!(12000),
                dec!(15.25),
                dec!(183000.00)
            )
        );
        assert!(!buys[0].is_10b5_1_plan && buys[0].is_open_market_purchase);

        let xml_10b5 = r#"<ownershipDocument><aff10b5One>1</aff10b5One>
            <reportingOwner><reportingOwnerId><rptOwnerName>Doe Jane</rptOwnerName></reportingOwnerId>
                <reportingOwnerRelationship><isDirector>1</isDirector><isOfficer>0</isOfficer><officerTitle></officerTitle></reportingOwnerRelationship></reportingOwner>
            <nonDerivativeTable><nonDerivativeTransaction><transactionCoding><transactionCode>P</transactionCode></transactionCoding>
                <transactionAmounts><transactionShares><value>1000</value></transactionShares><transactionPricePerShare><value>10.00</value></transactionPricePerShare></transactionAmounts></nonDerivativeTransaction></nonDerivativeTable></ownershipDocument>"#;
        let buys_10b5 = parse_form4_xml_open_market_buys(xml_10b5, d(2026, 3, 2), None);
        assert_eq!(
            (
                buys_10b5.len(),
                buys_10b5[0].role,
                buys_10b5[0].is_10b5_1_plan
            ),
            (1, ExecutiveRole::BoardDirector, true)
        );

        let xml_footnote = r#"<ownershipDocument>
            <reportingOwner><reportingOwnerId><rptOwnerName>Chief Scientist</rptOwnerName></reportingOwnerId>
                <reportingOwnerRelationship><isDirector>0</isDirector><isOfficer>1</isOfficer><officerTitle>Chief Scientific Officer</officerTitle></reportingOwnerRelationship></reportingOwner>
            <nonDerivativeTable><nonDerivativeTransaction><transactionCoding><transactionCode>P</transactionCode></transactionCoding>
                <transactionAmounts><transactionShares><value>2500</value></transactionShares><transactionPricePerShare><value>12.00</value></transactionPricePerShare></transactionAmounts></nonDerivativeTransaction></nonDerivativeTable>
            <footnotes><footnote id="F1">Purchased pursuant to a Rule 10b5-1 trading plan adopted in 2025.</footnote></footnotes></ownershipDocument>"#;
        let buys_fn = parse_form4_xml_open_market_buys(xml_footnote, d(2026, 3, 3), None);
        assert_eq!(
            (buys_fn.len(), buys_fn[0].role, buys_fn[0].is_10b5_1_plan),
            (1, ExecutiveRole::Cso, true)
        );
    }

    #[test]
    fn build_cic_8k_input_wires_filing_metadata_and_text_signal() {
        let filing = SecAlphaFilingRef {
            accession_number: "0001193125-26-000004".into(),
            form_type: "8-K".into(),
            kind: AlphaFilingKind::Material8kItem502,
            filing_date: d(2026, 3, 5),
            report_date: Some(d(2026, 3, 4)),
            primary_document: Some("d8k.htm".into()),
            description: Some("8-K".into()),
            items: vec!["5.02".into()],
            sec_url: "https://www.sec.gov/Archives/edgar/data/1812345/000119312526000004/d8k.htm"
                .into(),
        };
        let input = build_cic_8k_input(
            &filing,
            "The company adopted a change in control retention bonus plan with immediate vesting for its Chief Scientific Officer.",
        );
        assert!(
            input.has_item_502
                && input.is_cic_or_retention_agreement
                && input.accelerated_vesting_on_cic
        );
        assert_eq!(input.covered_roles, vec![ExecutiveRole::Cso]);
    }
}
