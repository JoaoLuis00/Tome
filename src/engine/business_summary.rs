//! Pure, deterministic 10-K / 20-F / S-1 / F-1 Item 1 Business, Collaboration &
//! License Deal Economics, Prior Clinical Milestones, and Share Structure excerpt
//! extractor (zero I/O, zero external regex crates).

use std::collections::HashSet;

use crate::engine::math::clip_chars;

/// Default maximum stored character length for a compact 10-K / S-1 / 20-F summary.
pub const MAX_BUSINESS_EXCERPT_CHARS: usize = 24_000;

const OVERVIEW_BUDGET_CHARS: usize = 9_000;
const DEALS_BUDGET_CHARS: usize = 8_000;
const CLINICAL_BUDGET_CHARS: usize = 4_000;
const SHARE_BUDGET_CHARS: usize = 3_000;

/// Extracts a compact, high-signal structured excerpt from the stripped plain text
/// of an annual report (`10-K`, `20-F`) or registration statement (`S-1`, `F-1`).
///
/// Captures four sections bounded by `max_chars`:
/// 1. Item 1 Business / Prospectus Summary & Pipeline Overview (skipping TOC entries)
/// 2. Collaboration, License & Deal Economics (upfronts, milestones, royalties, opt-ins)
/// 3. Prior Clinical Milestones & Historical Readouts
/// 4. Share Structure, Pre-Funded Warrants & Debt Facilities
pub fn extract_business_and_deals_excerpt(
    plain_text: &str,
    form_type: &str,
    max_chars: usize,
) -> String {
    let budget = if max_chars == 0 {
        MAX_BUSINESS_EXCERPT_CHARS
    } else {
        max_chars
    };

    let lines: Vec<&str> = plain_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return String::new();
    }

    let form_upper = form_type.trim().to_ascii_uppercase();
    let overview_lines = extract_item1_overview_lines(&lines, &form_upper, OVERVIEW_BUDGET_CHARS);
    let deal_lines = extract_deal_economics_lines(&lines, DEALS_BUDGET_CHARS);
    let clinical_lines = extract_prior_clinical_lines(&lines, CLINICAL_BUDGET_CHARS);
    let share_lines = extract_share_structure_lines(&lines, SHARE_BUDGET_CHARS);

    let mut sections: Vec<String> = Vec::new();
    if !overview_lines.is_empty() {
        sections.push(format!(
            "=== ITEM 1: BUSINESS & PIPELINE OVERVIEW ({form_upper}) ===\n{}",
            overview_lines.join("\n")
        ));
    }
    if !deal_lines.is_empty() {
        sections.push(format!(
            "=== COLLABORATION, LICENSE & DEAL ECONOMICS ===\n{}",
            deal_lines.join("\n")
        ));
    }
    if !clinical_lines.is_empty() {
        sections.push(format!(
            "=== PRIOR CLINICAL MILESTONES & READOUTS ===\n{}",
            clinical_lines.join("\n")
        ));
    }
    if !share_lines.is_empty() {
        sections.push(format!(
            "=== SHARE STRUCTURE & PRE-FUNDED WARRANTS ===\n{}",
            share_lines.join("\n")
        ));
    }

    if sections.is_empty() {
        // Fallback: take substantive lead text after skipping cover/TOC lines.
        let mut fallback = String::new();
        for &line in lines
            .iter()
            .filter(|l| l.len() >= 30 && !is_toc_like_line(l))
        {
            if fallback.len() + line.len() + 1 > budget {
                break;
            }
            if !fallback.is_empty() {
                fallback.push('\n');
            }
            fallback.push_str(line);
        }
        return fallback;
    }

    let joined = sections.join("\n\n");
    if joined.chars().count() <= budget {
        joined
    } else {
        let mut out = clip_chars(&joined, budget.saturating_sub(24));
        out.push_str("\n[... truncated]");
        out
    }
}

/// Extracts concise deal-economics / collaboration / royalty / milestone mention
/// lines from any cached SEC filing plain text (10-K, S-1, 8-K, Ex-99.1).
pub fn extract_deal_economics_mentions(plain_text: &str) -> Vec<String> {
    let mut mentions = Vec::new();
    let mut seen = HashSet::new();

    for raw_line in plain_text.lines() {
        let line = raw_line.trim();
        if line.len() < 24 || is_toc_like_line(line) {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if is_deal_economics_line(&lower) {
            let clipped = clip_chars(line, 260);
            let key = clipped.to_ascii_lowercase();
            if seen.insert(key) {
                mentions.push(clipped);
                if mentions.len() >= 6 {
                    break;
                }
            }
        }
    }

    mentions
}

fn extract_item1_overview_lines<'a>(
    lines: &[&'a str],
    form_upper: &str,
    max_chars: usize,
) -> Vec<&'a str> {
    let start_idx = find_business_section_start(lines, form_upper);
    let mut picked = Vec::new();
    let mut used = 0usize;
    let mut seen = HashSet::new();

    for (offset, &line) in lines[start_idx..].iter().enumerate() {
        let lower = line.to_ascii_lowercase();

        // Stop once we cross out of Item 1 / Business into Item 1A Risk Factors or
        // lengthy regulatory/manufacturing/employee boilerplate (after capturing lead context).
        if offset > 8 && is_item1_end_heading(&lower) {
            break;
        }
        if is_toc_like_line(line) || is_cover_noise_line(&lower) {
            continue;
        }
        if line.len() < 20 && !is_pipeline_subheading(&lower) {
            continue;
        }

        // Skip dense boilerplate subsections inside Item 1 (Government Regulation,
        // Environmental, Human Capital) when we already have lead overview text.
        if used > 1_200
            && (lower == "government regulation"
                || lower == "fda approval process"
                || lower == "human capital"
                || lower == "human capital resources"
                || lower == "employees"
                || lower == "facilities"
                || lower == "corporate information")
        {
            break;
        }

        if seen.insert(line) {
            let add_len = line.len() + 1;
            if used + add_len > max_chars {
                break;
            }
            picked.push(line);
            used += add_len;
        }
    }

    picked
}

fn find_business_section_start(lines: &[&str], form_upper: &str) -> usize {
    let is_20f = form_upper.starts_with("20-F");
    let is_reg = form_upper.starts_with("S-1") || form_upper.starts_with("F-1");

    let mut candidates: Vec<usize> = Vec::new();
    for (idx, &line) in lines.iter().enumerate() {
        if is_toc_like_line(line) {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let trimmed = lower.trim();

        let matched = if is_20f {
            (trimmed.starts_with("item 4.") || trimmed.starts_with("item 4 "))
                && trimmed.contains("information on the company")
                && trimmed.len() <= 100
        } else if is_reg {
            (trimmed == "prospectus summary"
                || trimmed == "summary"
                || trimmed == "business"
                || trimmed == "our business"
                || trimmed == "overview")
                && trimmed.len() <= 60
        } else {
            ((trimmed.starts_with("item 1.") || trimmed.starts_with("item 1 "))
                && !trimmed.starts_with("item 1a")
                && !trimmed.starts_with("item 1b")
                && !trimmed.starts_with("item 1c")
                && (trimmed.contains("business") || trimmed.len() <= 20))
                && trimmed.len() <= 90
        };

        if matched {
            // Confirm this occurrence is followed by real narrative paragraphs (not a TOC list).
            let narrative_lines_ahead = lines
                .iter()
                .skip(idx + 1)
                .take(12)
                .filter(|l| l.len() >= 80 && !is_toc_like_line(l))
                .count();
            if narrative_lines_ahead >= 1 {
                candidates.push(idx);
            }
        }
    }

    // Prefer the first candidate after the opening cover/TOC block (or index 0 if none found).
    candidates.into_iter().next().unwrap_or(0)
}

fn extract_deal_economics_lines<'a>(lines: &[&'a str], max_chars: usize) -> Vec<&'a str> {
    let mut picked = Vec::new();
    let mut used = 0usize;
    let mut seen = HashSet::new();
    let mut in_deal_subsection = false;
    let mut subsection_lines_left = 0usize;

    for &line in lines {
        if is_toc_like_line(line) {
            continue;
        }
        let lower = line.to_ascii_lowercase();

        if is_deal_section_heading(&lower, line.len()) {
            in_deal_subsection = true;
            subsection_lines_left = 18;
            if seen.insert(line) && used + line.len() < max_chars {
                picked.push(line);
                used += line.len() + 1;
            }
            continue;
        }

        if in_deal_subsection {
            if is_item1_end_heading(&lower)
                || (line.len() <= 60
                    && matches!(
                        lower.as_str(),
                        "manufacturing"
                            | "competition"
                            | "intellectual property"
                            | "government regulation"
                            | "human capital"
                            | "employees"
                    ))
            {
                in_deal_subsection = false;
                subsection_lines_left = 0;
            } else if subsection_lines_left > 0 && line.len() >= 25 {
                subsection_lines_left -= 1;
                if seen.insert(line) {
                    if used + line.len() + 1 > max_chars {
                        break;
                    }
                    picked.push(line);
                    used += line.len() + 1;
                    continue;
                }
            }
        }

        if line.len() >= 30 && is_deal_economics_line(&lower) && seen.insert(line) {
            if used + line.len() + 1 > max_chars {
                break;
            }
            picked.push(line);
            used += line.len() + 1;
        }
    }

    picked
}

fn extract_prior_clinical_lines<'a>(lines: &[&'a str], max_chars: usize) -> Vec<&'a str> {
    let mut picked = Vec::new();
    let mut used = 0usize;
    let mut seen = HashSet::new();

    for &line in lines {
        if line.len() < 35 || is_toc_like_line(line) {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let has_trial_cue = contains_any(
            &lower,
            &[
                "phase 1",
                "phase 2",
                "phase 3",
                "phase 1/2",
                "phase 2/3",
                "pivotal trial",
                "registrational trial",
                "nct0",
            ],
        );
        let has_result_or_reg_cue = contains_any(
            &lower,
            &[
                "primary endpoint",
                "statistically significant",
                "p <",
                "p =",
                "p=",
                "hazard ratio",
                "overall response rate",
                "objective response rate",
                "orr",
                "progression-free survival",
                "overall survival",
                "complete response",
                "clinical remission",
                "breakthrough therapy",
                "fast track",
                "orphan drug",
                "rmat",
                "accelerated approval",
                "topline",
                "top-line",
                "interim analysis",
                "demonstrated",
                "achieved",
            ],
        );

        if has_trial_cue && has_result_or_reg_cue && seen.insert(line) {
            if used + line.len() + 1 > max_chars {
                break;
            }
            picked.push(line);
            used += line.len() + 1;
        }
    }

    picked
}

fn extract_share_structure_lines<'a>(lines: &[&'a str], max_chars: usize) -> Vec<&'a str> {
    let mut picked = Vec::new();
    let mut used = 0usize;
    let mut seen = HashSet::new();

    for &line in lines {
        if line.len() < 20 || is_toc_like_line(line) {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let relevant = contains_any(
            &lower,
            &[
                "pre-funded warrant",
                "prefunded warrant",
                "reverse merger",
                "shares of common stock outstanding",
                "loan and security agreement",
                "hercules",
                "oxford finance",
                "pharmakon",
                "k2 healthventures",
                "term loan facility",
            ],
        );
        if relevant && seen.insert(line) {
            if used + line.len() + 1 > max_chars {
                break;
            }
            picked.push(line);
            used += line.len() + 1;
        }
    }

    picked
}

fn is_deal_section_heading(lower: &str, len: usize) -> bool {
    if len > 110 {
        return false;
    }
    contains_any(
        lower,
        &[
            "collaboration and license",
            "license and collaboration",
            "strategic collaborations",
            "license agreements",
            "licensing agreements",
            "collaboration agreements",
            "material agreements",
            "strategic partnerships",
            "option and license agreement",
        ],
    )
}

fn is_deal_economics_line(lower: &str) -> bool {
    let has_agreement_cue = contains_any(
        lower,
        &[
            "license agreement",
            "collaboration agreement",
            "option agreement",
            "co-development",
            "co-commercialization",
            "sublicens",
            "licensed from",
            "licensed to",
            "strategic collaboration",
            "in-license",
            "out-license",
            "royalty",
            "royalties",
        ],
    );
    let has_economic_cue = contains_any(
        lower,
        &[
            "upfront",
            "milestone",
            "royalty",
            "royalties",
            "tiered",
            "single-digit",
            "double-digit",
            "profit share",
            "profit-sharing",
            "opt-in",
            "option exercise fee",
            "net sales",
            "$",
        ],
    );
    has_agreement_cue && has_economic_cue
}

fn is_item1_end_heading(lower: &str) -> bool {
    let trimmed = lower.trim();
    if trimmed.len() > 90 {
        return false;
    }
    trimmed.starts_with("item 1a.")
        || trimmed.starts_with("item 1a ")
        || trimmed == "item 1a"
        || trimmed.starts_with("item 2.")
        || trimmed.starts_with("item 5.")
        || trimmed == "risk factors"
        || trimmed.starts_with("summary risk factors")
}

fn is_pipeline_subheading(lower: &str) -> bool {
    contains_any(
        lower,
        &[
            "overview",
            "our pipeline",
            "product candidates",
            "clinical programs",
            "our strategy",
            "lead candidate",
        ],
    )
}

fn is_toc_like_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.contains(".....") || trimmed.contains("…") {
        return true;
    }
    // Typical TOC table row: `Item 1. | Business | 4` or `Item 1. | Business | 4 |`
    if trimmed.contains('|') {
        let no_trailing_pipe = trimmed.trim_end_matches('|').trim();
        let parts: Vec<&str> = no_trailing_pipe.split('|').map(str::trim).collect();
        if parts.len() >= 2
            && parts
                .last()
                .is_some_and(|last| !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()))
            && trimmed.len() <= 100
        {
            return true;
        }
    }
    // Short line ending in a standalone page number after spaces: `Item 1A. Risk Factors   42`
    if trimmed.len() <= 90 {
        let lower = trimmed.to_ascii_lowercase();
        if (lower.starts_with("item ") || lower.starts_with("part "))
            && trimmed.split_whitespace().last().is_some_and(|w| {
                !w.is_empty() && w.len() <= 4 && w.bytes().all(|b| b.is_ascii_digit())
            })
        {
            return true;
        }
    }
    false
}

fn is_cover_noise_line(lower: &str) -> bool {
    const NOISE: &[&str] = &[
        "table of contents",
        "united states securities and exchange commission",
        "indicate by check mark",
        "check the appropriate box",
        "commission file number",
        "exact name of registrant",
        "large accelerated filer",
        "emerging growth company",
    ];
    NOISE.iter().any(|p| lower.starts_with(p))
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_item1_business_deals_clinical_and_pfw_skipping_toc() {
        let sample_10k = r#"
UNITED STATES SECURITIES AND EXCHANGE COMMISSION
FORM 10-K
TABLE OF CONTENTS
Item 1. | Business | 4 |
Item 1A. | Risk Factors | 52 |
Item 7. | Management's Discussion | 90 |

Item 1. Business
Overview
Acme Therapeutics is a clinical-stage biopharmaceutical company developing precision small-molecule inhibitors for rare neuromuscular diseases.
Our lead candidate, ACM-101, targets exon 51 skipping in Duchenne muscular dystrophy (DMD).
In our Phase 1/2 trial (NCT05123456), ACM-101 demonstrated statistically significant dystrophin restoration (p < 0.001) and was granted Fast Track and Orphan Drug designations by the FDA.

Collaboration and License Agreements
BioPartner License Agreement
In March 2024, we entered into a collaboration and license agreement with BioPartner AG for ex-U.S. rights to ACM-101. We received a $45.0 million upfront payment and are eligible to receive up to $320.0 million in development and commercial milestone payments plus tiered double-digit royalties on net sales.

Human Capital
We employ 85 full-time employees as of December 31, 2025.

Item 1A. Risk Factors
Investing in our common stock involves a high degree of risk.

Note 8. Stockholders' Equity
As of December 31, 2025, there were 11,500,000 shares of common stock outstanding and pre-funded warrants to purchase up to 23,700,000 shares of common stock at an exercise price of $0.0001 per share.
"#;

        let excerpt = extract_business_and_deals_excerpt(sample_10k, "10-K", 24_000);
        assert!(excerpt.contains("=== ITEM 1: BUSINESS & PIPELINE OVERVIEW (10-K) ==="));
        assert!(
            excerpt.contains("Acme Therapeutics is a clinical-stage biopharmaceutical company")
        );
        assert!(!excerpt.contains("Investing in our common stock involves a high degree of risk"));
        assert!(!excerpt.contains("Item 1A. | Risk Factors | 52"));

        assert!(excerpt.contains("=== COLLABORATION, LICENSE & DEAL ECONOMICS ==="));
        assert!(excerpt.contains("$45.0 million upfront payment"));
        assert!(excerpt.contains("tiered double-digit royalties"));

        assert!(excerpt.contains("=== PRIOR CLINICAL MILESTONES & READOUTS ==="));
        assert!(excerpt.contains("NCT05123456"));

        assert!(excerpt.contains("=== SHARE STRUCTURE & PRE-FUNDED WARRANTS ==="));
        assert!(excerpt.contains("23,700,000 shares of common stock"));
    }

    #[test]
    fn extracts_s1_prospectus_summary_and_deal_mentions() {
        let sample_s1 = r#"
PROSPECTUS SUMMARY
We are a clinical-stage immunology biotech advancing oral TYK2 inhibitors.
In Phase 2 testing, our lead product candidate achieved clinical remission with p = 0.004 vs placebo.

License Agreement with UniTech
Under our exclusive in-license agreement with UniTech, we pay mid-single-digit royalties on net sales and up to $40 million in regulatory milestones.
"#;
        let excerpt = extract_business_and_deals_excerpt(sample_s1, "S-1", 12_000);
        assert!(excerpt.contains("oral TYK2 inhibitors"));
        assert!(excerpt.contains("mid-single-digit royalties"));
        let mentions = extract_deal_economics_mentions(sample_s1);
        assert_eq!(mentions.len(), 1);
        assert!(mentions[0].contains("mid-single-digit royalties"));
    }
}
