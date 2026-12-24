use std::collections::HashSet;

use crate::engine::math::{clip_chars, has_pipe, pick, starts_pipe};

pub const MAX_BUSINESS_EXCERPT_CHARS: usize = 24_000;

/// Extracts a compact, high-signal structured excerpt from stripped annual/registration text.
pub fn extract_business_and_deals_excerpt(
    plain_text: &str,
    form_type: &str,
    max_chars: usize,
) -> String {
    let budget = pick(max_chars == 0, MAX_BUSINESS_EXCERPT_CHARS, max_chars);
    let lines: Vec<&str> = plain_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let form_u = form_type.trim().to_ascii_uppercase();
    let overview = item1_overview(&lines, &form_u, 9_000);
    let deals = extract_deals(&lines, 8_000);
    let clinical = collect_lines(&lines, 4_000, 35, |lo| {
        has_pipe(
            lo,
            "phase 1|phase 2|phase 3|phase 1/2|phase 2/3|pivotal trial|registrational trial|nct0",
        ) && has_pipe(
            lo,
            "primary endpoint|statistically significant|p <|p =|p=|hazard ratio|overall response rate|objective response rate|orr|progression-free survival|overall survival|complete response|clinical remission|breakthrough therapy|fast track|orphan drug|rmat|accelerated approval|topline|top-line|interim analysis|demonstrated|achieved",
        )
    });
    let shares = collect_lines(&lines, 3_000, 20, |lo| {
        has_pipe(
            lo,
            "pre-funded warrant|prefunded warrant|reverse merger|shares of common stock outstanding|loan and security agreement|hercules|oxford finance|pharmakon|k2 healthventures|term loan facility",
        )
    });
    let secs: Vec<String> = [
        (
            format!("=== ITEM 1: BUSINESS & PIPELINE OVERVIEW ({form_u}) ==="),
            overview,
        ),
        (
            "=== COLLABORATION, LICENSE & DEAL ECONOMICS ===".into(),
            deals,
        ),
        (
            "=== PRIOR CLINICAL MILESTONES & READOUTS ===".into(),
            clinical,
        ),
        (
            "=== SHARE STRUCTURE & PRE-FUNDED WARRANTS ===".into(),
            shares,
        ),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .map(|(h, v)| format!("{h}\n{}", v.join("\n")))
    .collect();

    if secs.is_empty() {
        let mut fb = String::new();
        for &l in lines.iter().filter(|l| l.len() >= 30 && !is_toc(l)) {
            if fb.len() + l.len() + 1 > budget {
                break;
            }
            if !fb.is_empty() {
                fb.push('\n');
            }
            fb.push_str(l);
        }
        return fb;
    }
    let joined = secs.join("\n\n");
    pick(
        joined.chars().count() <= budget,
        joined.clone(),
        format!(
            "{}\n[... truncated]",
            clip_chars(&joined, budget.saturating_sub(24))
        ),
    )
}

/// Extracts concise deal-economics / collaboration / royalty mention lines from cached SEC text.
pub fn extract_deal_economics_mentions(plain_text: &str) -> Vec<String> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for l in plain_text
        .lines()
        .map(str::trim)
        .filter(|l| l.len() >= 24 && !is_toc(l))
    {
        if is_deal_line(&l.to_ascii_lowercase()) {
            let c = clip_chars(l, 260);
            if seen.insert(c.to_ascii_lowercase()) {
                out.push(c);
                if out.len() >= 6 {
                    break;
                }
            }
        }
    }
    out
}

fn collect_lines<'a>(
    lines: &[&'a str],
    max_c: usize,
    min_l: usize,
    pred: impl Fn(&str) -> bool,
) -> Vec<&'a str> {
    let (mut out, mut used, mut seen) = (Vec::new(), 0usize, HashSet::new());
    for &l in lines {
        if l.len() < min_l || is_toc(l) || !pred(&l.to_ascii_lowercase()) || !seen.insert(l) {
            continue;
        }
        if used + l.len() + 1 > max_c {
            break;
        }
        out.push(l);
        used += l.len() + 1;
    }
    out
}

fn item1_overview<'a>(lines: &[&'a str], form_u: &str, max_c: usize) -> Vec<&'a str> {
    let (is_20f, is_reg) = (
        form_u.starts_with("20-F"),
        form_u.starts_with("S-1") || form_u.starts_with("F-1"),
    );
    let start = lines
        .iter()
        .enumerate()
        .find_map(|(i, &l)| {
            if is_toc(l) {
                return None;
            }
            let t_s = l.to_ascii_lowercase();
            let t = t_s.trim();
            let m = if is_20f {
                (t.starts_with("item 4.") || t.starts_with("item 4 "))
                    && t.contains("information on the company")
                    && t.len() <= 100
            } else if is_reg {
                t.len() <= 60
                    && matches!(
                        t,
                        "prospectus summary" | "summary" | "business" | "our business" | "overview"
                    )
            } else {
                (t.starts_with("item 1.") || t.starts_with("item 1 "))
                    && !starts_pipe(t, "item 1a|item 1b|item 1c")
                    && (t.contains("business") || t.len() <= 20)
                    && t.len() <= 90
            };
            (m && lines
                .iter()
                .skip(i + 1)
                .take(12)
                .any(|x| x.len() >= 80 && !is_toc(x)))
            .then_some(i)
        })
        .unwrap_or(0);

    let (mut picked, mut used, mut seen) = (Vec::new(), 0usize, HashSet::new());
    for (off, &l) in lines[start..].iter().enumerate() {
        let lo = l.to_ascii_lowercase();
        if off > 8 && is_item1_end(&lo) {
            break;
        }
        if is_toc(l)
            || starts_pipe(
                &lo,
                "table of contents|united states securities and exchange commission|indicate by check mark|check the appropriate box|commission file number|exact name of registrant|large accelerated filer|emerging growth company",
            )
        {
            continue;
        }
        if l.len() < 20
            && !has_pipe(
                &lo,
                "overview|our pipeline|product candidates|clinical programs|our strategy|lead candidate",
            )
        {
            continue;
        }
        if used > 1_200
            && matches!(
                lo.as_str(),
                "government regulation"
                    | "fda approval process"
                    | "human capital"
                    | "human capital resources"
                    | "employees"
                    | "facilities"
                    | "corporate information"
            )
        {
            break;
        }
        if seen.insert(l) {
            if used + l.len() + 1 > max_c {
                break;
            }
            picked.push(l);
            used += l.len() + 1;
        }
    }
    picked
}

fn extract_deals<'a>(lines: &[&'a str], max_c: usize) -> Vec<&'a str> {
    let (mut picked, mut used, mut seen, mut left) = (Vec::new(), 0usize, HashSet::new(), 0usize);
    for &l in lines {
        if is_toc(l) {
            continue;
        }
        let lo = l.to_ascii_lowercase();
        if l.len() <= 110
            && has_pipe(
                &lo,
                "collaboration and license|license and collaboration|strategic collaborations|license agreements|licensing agreements|collaboration agreements|material agreements|strategic partnerships|option and license agreement",
            )
        {
            left = 18;
            if seen.insert(l) && used + l.len() < max_c {
                picked.push(l);
                used += l.len() + 1;
            }
            continue;
        }
        if left > 0 {
            if is_item1_end(&lo)
                || (l.len() <= 60
                    && matches!(
                        lo.as_str(),
                        "manufacturing"
                            | "competition"
                            | "intellectual property"
                            | "government regulation"
                            | "human capital"
                            | "employees"
                    ))
            {
                left = 0;
            } else if l.len() >= 25 {
                left -= 1;
                if seen.insert(l) {
                    if used + l.len() + 1 > max_c {
                        break;
                    }
                    picked.push(l);
                    used += l.len() + 1;
                    continue;
                }
            }
        }
        if l.len() >= 30 && is_deal_line(&lo) && seen.insert(l) {
            if used + l.len() + 1 > max_c {
                break;
            }
            picked.push(l);
            used += l.len() + 1;
        }
    }
    picked
}

fn is_deal_line(lo: &str) -> bool {
    has_pipe(
        lo,
        "license agreement|collaboration agreement|option agreement|co-development|co-commercialization|sublicens|licensed from|licensed to|strategic collaboration|in-license|out-license|royalty|royalties",
    ) && has_pipe(
        lo,
        "upfront|milestone|royalty|royalties|tiered|single-digit|double-digit|profit share|profit-sharing|opt-in|option exercise fee|net sales|$",
    )
}

fn is_item1_end(lo: &str) -> bool {
    let t = lo.trim();
    t.len() <= 90
        && (starts_pipe(t, "item 1a.|item 1a |item 2.|item 5.|summary risk factors")
            || t == "item 1a"
            || t == "risk factors")
}

fn is_toc(line: &str) -> bool {
    let t = line.trim();
    if t.contains(".....") || t.contains('…') {
        return true;
    }
    if t.contains('|')
        && t.len() <= 100
        && t.trim_end_matches('|')
            .trim()
            .split('|')
            .next_back()
            .map(str::trim)
            .is_some_and(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_digit()))
    {
        return true;
    }
    let lo = t.to_ascii_lowercase();
    t.len() <= 90
        && starts_pipe(&lo, "item |part ")
        && t.split_whitespace()
            .last()
            .is_some_and(|w| !w.is_empty() && w.len() <= 4 && w.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_item1_business_deals_clinical_and_pfw_skipping_toc() {
        let sample = "UNITED STATES SECURITIES AND EXCHANGE COMMISSION\nFORM 10-K\nTABLE OF CONTENTS\nItem 1. | Business | 4 |\nItem 1A. | Risk Factors | 52 |\nItem 7. | Management's Discussion | 90 |\n\nItem 1. Business\nOverview\nAcme Therapeutics is a clinical-stage biopharmaceutical company developing precision small-molecule inhibitors for rare neuromuscular diseases.\nOur lead candidate, ACM-101, targets exon 51 skipping in Duchenne muscular dystrophy (DMD).\nIn our Phase 1/2 trial (NCT05123456), ACM-101 demonstrated statistically significant dystrophin restoration (p < 0.001) and was granted Fast Track and Orphan Drug designations by the FDA.\n\nCollaboration and License Agreements\nBioPartner License Agreement\nIn March 2024, we entered into a collaboration and license agreement with BioPartner AG for ex-U.S. rights to ACM-101. We received a $45.0 million upfront payment and are eligible to receive up to $320.0 million in development and commercial milestone payments plus tiered double-digit royalties on net sales.\n\nHuman Capital\nWe employ 85 full-time employees as of December 31, 2025.\n\nItem 1A. Risk Factors\nInvesting in our common stock involves a high degree of risk.\n\nNote 8. Stockholders' Equity\nAs of December 31, 2025, there were 11,500,000 shares of common stock outstanding and pre-funded warrants to purchase up to 23,700,000 shares of common stock at an exercise price of $0.0001 per share.\n";
        let ex = extract_business_and_deals_excerpt(sample, "10-K", 24_000);
        for s in [
            "=== ITEM 1: BUSINESS & PIPELINE OVERVIEW (10-K) ===",
            "Acme Therapeutics is a clinical-stage biopharmaceutical company",
            "=== COLLABORATION, LICENSE & DEAL ECONOMICS ===",
            "$45.0 million upfront payment",
            "tiered double-digit royalties",
            "=== PRIOR CLINICAL MILESTONES & READOUTS ===",
            "NCT05123456",
            "=== SHARE STRUCTURE & PRE-FUNDED WARRANTS ===",
            "23,700,000 shares of common stock",
        ] {
            assert!(ex.contains(s));
        }
        assert!(
            !ex.contains("Investing in our common stock involves a high degree of risk")
                && !ex.contains("Item 1A. | Risk Factors | 52")
        );
    }

    #[test]
    fn extracts_s1_prospectus_summary_and_deal_mentions() {
        let s1 = "PROSPECTUS SUMMARY\nWe are a clinical-stage immunology biotech advancing oral TYK2 inhibitors.\nIn Phase 2 testing, our lead product candidate achieved clinical remission with p = 0.004 vs placebo.\n\nLicense Agreement with UniTech\nUnder our exclusive in-license agreement with UniTech, we pay mid-single-digit royalties on net sales and up to $40 million in regulatory milestones.\n";
        let (ex, m) = (
            extract_business_and_deals_excerpt(s1, "S-1", 12_000),
            extract_deal_economics_mentions(s1),
        );
        assert!(
            ex.contains("oral TYK2 inhibitors")
                && ex.contains("mid-single-digit royalties")
                && m.len() == 1
                && m[0].contains("mid-single-digit royalties")
        );
    }
}
