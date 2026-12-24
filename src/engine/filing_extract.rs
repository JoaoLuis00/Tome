//! Pure, deterministic SEC EDGAR HTML-to-text stripper and clinical /
//! corporate signal extractor (zero I/O, zero external regex crates).

use std::collections::HashSet;
use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::domain::research::{ExtractedFilingSignals, FilingReadoutDraft, SecFilingDocument};
use crate::engine::business_summary::extract_deal_economics_mentions;
use crate::engine::math::clip_chars;
use crate::engine::pro_forma::{FilingTextContext, extract_financing_signals};

/// Strips SEC EDGAR HTML / inline XBRL into clean, readable plain text while
/// preserving table row/column structure (`|` separators) and decoding entities.
/// Truncates cleanly on a valid UTF-8 boundary at `max_chars` (if `max_chars > 0`).
pub fn strip_edgar_html_to_text(html: &str, max_chars: usize) -> String {
    let mut raw_out = String::with_capacity(html.len().min(32 * 1024));
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut skip_depth: usize = 0;
    let mut skip_tag: Option<&'static str> = None;

    while i < len {
        let b = bytes[i];
        if b == b'<' {
            // Check HTML comment `<!-- ... -->`
            if html[i..].starts_with("<!--") {
                if let Some(end_rel) = html[i + 4..].find("-->") {
                    i += 4 + end_rel + 3;
                    continue;
                } else {
                    break;
                }
            }

            // Find closing `>` respecting quotes inside tag attributes
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < len {
                let bj = bytes[j];
                if let Some(q) = quote {
                    if bj == q {
                        quote = None;
                    }
                } else if bj == b'"' || bj == b'\'' {
                    quote = Some(bj);
                } else if bj == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= len {
                break;
            }

            let tag_inner = html[i + 1..j].trim();
            i = j + 1;
            if tag_inner.is_empty() {
                continue;
            }

            let is_closing = tag_inner.starts_with('/');
            let is_self_closing = tag_inner.ends_with('/');
            let name_slice = tag_inner.trim_start_matches('/').trim_end_matches('/');
            let tag_name = name_slice
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();

            if let Some(active_skip) = skip_tag {
                if tag_name == active_skip {
                    if is_closing {
                        skip_depth = skip_depth.saturating_sub(1);
                        if skip_depth == 0 {
                            skip_tag = None;
                        }
                    } else if !is_self_closing {
                        skip_depth += 1;
                    }
                }
                continue;
            }

            if !is_closing
                && !is_self_closing
                && let Some(skip_name) = match_skip_tag(&tag_name)
            {
                skip_tag = Some(skip_name);
                skip_depth = 1;
                continue;
            }

            if is_closing {
                match tag_name.as_str() {
                    "td" | "th" => raw_out.push_str(" | "),
                    "tr" | "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li"
                    | "blockquote" | "section" | "article" | "table" | "pre" => {
                        raw_out.push('\n');
                    }
                    _ => {}
                }
            } else {
                match tag_name.as_str() {
                    "br" | "hr" => raw_out.push('\n'),
                    "tr" | "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li"
                        if !raw_out.ends_with('\n') && !raw_out.is_empty() =>
                    {
                        raw_out.push('\n');
                    }
                    _ => {}
                }
            }
            continue;
        }

        if skip_tag.is_some() {
            // Advance safely over multi-byte UTF-8 chars
            let ch = html[i..].chars().next().unwrap_or(' ');
            i += ch.len_utf8();
            continue;
        }

        if b == b'&'
            && let Some((decoded, consumed)) = decode_html_entity(&html[i..])
        {
            raw_out.push_str(&decoded);
            i += consumed;
            continue;
        }

        let ch = html[i..].chars().next().unwrap_or(' ');
        if ch == '\r' {
            i += 1;
            continue;
        }
        raw_out.push(ch);
        i += ch.len_utf8();
    }

    let normalized = normalize_extracted_lines(&raw_out);
    if max_chars == 0 {
        return normalized;
    }
    truncate_with_marker(&normalized, max_chars)
}

fn match_skip_tag(tag_name: &str) -> Option<&'static str> {
    #[rustfmt::skip]
    const TAGS: &[&str] = &["script", "style", "noscript", "head", "title", "svg", "ix:header", "ix:hidden"];
    TAGS.iter().copied().find(|&t| t == tag_name)
}

fn decode_html_entity(slice: &str) -> Option<(String, usize)> {
    let semi_idx = slice[1..].find(';')?;
    if semi_idx == 0 || semi_idx > 16 {
        return None;
    }
    let entity = &slice[1..1 + semi_idx];
    let consumed = 1 + semi_idx + 1;
    let decoded = if let Some(num) = entity.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        if code == 160 {
            " ".to_string()
        } else {
            char::from_u32(code)?.to_string()
        }
    } else {
        #[rustfmt::skip]
        let s = match entity {
            "nbsp" => " ", "amp" => "&", "lt" => "<", "gt" => ">", "quot" => "\"", "apos" => "'",
            "mdash" => "—", "ndash" => "–", "minus" => "-", "plusmn" => "±", "le" => "≤", "ge" => "≥",
            "times" => "×", "micro" => "µ", "alpha" => "α", "beta" => "β", "Delta" => "Δ",
            "ldquo" | "rdquo" => "\"", "lsquo" | "rsquo" => "'", "bull" => "•",
            "hellip" => "...", "reg" => "®", "trade" => "™",
            _ => return None,
        };
        s.to_string()
    };
    Some((decoded, consumed))
}

fn normalize_extracted_lines(raw: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut prev_blank = false;

    for raw_line in raw.lines() {
        let mut collapsed = String::with_capacity(raw_line.len());
        let mut last_space = true;
        for ch in raw_line.chars() {
            let mapped = if ch == '\u{00a0}' || ch == '\t' {
                ' '
            } else {
                ch
            };
            if mapped == ' ' {
                if !last_space {
                    collapsed.push(' ');
                    last_space = true;
                }
            } else {
                collapsed.push(mapped);
                last_space = false;
            }
        }
        let trimmed = collapsed
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");

        if trimmed.is_empty() {
            if !prev_blank && !lines.is_empty() {
                lines.push(String::new());
                prev_blank = true;
            }
        } else {
            lines.push(trimmed);
            prev_blank = false;
        }
    }

    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }

    lines.join("\n")
}

fn truncate_with_marker(text: &str, max_chars: usize) -> String {
    let total_chars = text.chars().count();
    if total_chars <= max_chars {
        return text.to_string();
    }
    let marker = "\n[... truncated]";
    let keep = max_chars.saturating_sub(marker.chars().count());
    let cutoff = text
        .char_indices()
        .nth(keep)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let mut out = text[..cutoff].trim_end().to_string();
    out.push_str(marker);
    out
}

/// Builds a concise 1-line excerpt from stripped plain text, skipping common SEC
/// cover-page boilerplate lines so the UI Press Releases and Filings cards
/// immediately surface the headline or lead clinical/corporate statement.
pub fn build_document_excerpt(plain_text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut picked: Vec<&str> = Vec::new();
    let mut acc_len = 0usize;

    for raw_line in plain_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || is_sec_boilerplate_line(line) {
            continue;
        }
        picked.push(line);
        acc_len += line.chars().count() + 1;
        if acc_len >= max_chars || picked.len() >= 3 {
            break;
        }
    }

    let joined = if picked.is_empty() {
        plain_text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_string()
    } else {
        picked.join(" — ")
    };

    crate::engine::math::clip_chars(&joined, max_chars)
}

/// Strips SEC 8-K / 6-K cover-page headers, checkbox tables, Forward-Looking
/// Statements / Safe Harbor boilerplate, trailing `About <Company>` / investor
/// contact blocks, and SEC `SIGNATURES` blocks, returning only substantive body
/// text (including financial tables that may follow boilerplate in earnings PRs).
///
/// Falls back to trimmed `plain_text` if stripping would discard everything.
pub fn strip_filing_boilerplate(plain_text: &str) -> String {
    let raw_lines: Vec<&str> = plain_text.lines().map(str::trim).collect();
    if raw_lines.is_empty() {
        return String::new();
    }

    let looks_like_sec_cover = raw_lines
        .iter()
        .filter(|l| !l.is_empty())
        .take(40)
        .any(|l| {
            let lower = l.to_ascii_lowercase();
            lower.contains("securities and exchange commission")
                || lower.starts_with("form 8-k")
                || lower.starts_with("form 6-k")
                || lower.contains("pursuant to section 13 or 15(d)")
        });

    let mut start_idx = 0usize;
    if looks_like_sec_cover {
        if let Some(item_idx) = raw_lines
            .iter()
            .enumerate()
            .take(220)
            .find_map(|(idx, line)| {
                if is_sec_item_header(line) && !is_toc_item_row(line) {
                    Some(idx)
                } else {
                    None
                }
            })
        {
            start_idx = item_idx;
        } else {
            // Form 6-K or non-standard cover: skip leading cover-page / checkbox lines.
            while start_idx < raw_lines.len() {
                let line = raw_lines[start_idx];
                if line.is_empty() || is_cover_page_line(line) {
                    start_idx += 1;
                } else {
                    break;
                }
            }
        }
    } else {
        // Exhibit 99.x press release: trim leading Exhibit header / divider lines only.
        while start_idx < raw_lines.len() {
            let line = raw_lines[start_idx];
            if line.is_empty() || is_exhibit_lead_noise(line) {
                start_idx += 1;
            } else {
                break;
            }
        }
    }

    let mut kept: Vec<&str> = Vec::new();
    let mut kept_chars = 0usize;
    let mut skipping_tail_section = false;
    let total_lines = raw_lines.len();

    for (offset, &line) in raw_lines[start_idx..].iter().enumerate() {
        let abs_idx = start_idx + offset;
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();

        // SEC signature block always terminates an 8-K / 6-K primary filing.
        if kept_chars >= 60 && is_signature_block_start(&lower) {
            break;
        }

        if skipping_tail_section {
            if is_substantive_resume_header(line, &lower) {
                skipping_tail_section = false;
            } else {
                continue;
            }
        }

        if is_forward_looking_start(&lower) {
            // Only enter persistent tail-skipping once substantive body has been collected;
            // early Safe Harbor notices (e.g. slide 2 of a 6-K deck) skip only that line.
            if kept_chars >= 180 {
                skipping_tail_section = true;
            }
            continue;
        }

        if kept_chars >= 180
            && (is_about_company_heading(line, &lower, abs_idx, total_lines)
                || is_contact_section_heading(&lower))
        {
            skipping_tail_section = true;
            continue;
        }

        // Skip stray SEC cover checkbox lines that survived inside a coverless chunk.
        if kept_chars < 180 && is_cover_page_line(line) {
            continue;
        }

        kept.push(line);
        kept_chars += line.chars().count();
    }

    let result = kept.join("\n");
    if result.trim().is_empty() {
        plain_text.trim().to_string()
    } else {
        result
    }
}

/// Extracts high-signal lines from a cached filing/exhibit after stripping SEC
/// cover pages and Forward-Looking / Safe Harbor boilerplate. Preserves lead
/// context plus clinical, regulatory, financing, runway, and Item headers,
/// bounded by `max_chars` (`0` = unlimited).
pub fn extract_filing_highlights(plain_text: &str, max_chars: usize) -> String {
    let body = strip_filing_boilerplate(plain_text);
    if body.is_empty() {
        return String::new();
    }

    let lines: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let mut picked: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();

    // Always include lead context (up to first 2 substantive lines) so the topic is clear.
    for &line in lines.iter().take(2) {
        if seen.insert(line) {
            picked.push(line);
        }
    }

    for &line in lines.iter().skip(2) {
        if is_high_signal_filing_line(line) && seen.insert(line) {
            picked.push(line);
        }
    }

    // If no body lines matched heuristics beyond lead context, fall back to the stripped body.
    let joined = if picked.len() <= 2 && lines.len() > 2 {
        body
    } else {
        picked.join("\n")
    };

    if max_chars == 0 || joined.chars().count() <= max_chars {
        joined
    } else {
        truncate_with_marker(&joined, max_chars)
    }
}

fn is_sec_item_header(line: &str) -> bool {
    let trimmed = line.trim();
    let lower = trimmed.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("item ") else {
        return false;
    };
    let rest = rest.trim_start();
    let bytes = rest.as_bytes();
    bytes.len() >= 4
        && bytes[0].is_ascii_digit()
        && bytes[1] == b'.'
        && bytes[2].is_ascii_digit()
        && bytes[3].is_ascii_digit()
}

fn is_toc_item_row(line: &str) -> bool {
    if !line.contains('|') {
        return false;
    }
    line.rsplit('|')
        .next()
        .map(str::trim)
        .is_some_and(|tail| !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()))
}

fn is_exhibit_lead_noise(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.len() <= 3 || !line.chars().any(|c| c.is_ascii_alphabetic()) {
        return true;
    }
    const LEAD_NOISE: &[&str] = &[
        "exhibit 99",
        "ex-99",
        "exhibit 99.",
        "table of contents",
        "for immediate release",
        "press release",
    ];
    lower.len() <= 40 && LEAD_NOISE.iter().any(|p| lower.starts_with(p))
}

fn is_cover_page_line(line: &str) -> bool {
    if is_sec_boilerplate_line(line) {
        return true;
    }
    let lower = line.to_ascii_lowercase();
    const COVER_PHRASES: &[&str] = &[
        "written communications pursuant to rule 425",
        "soliciting material pursuant to rule 14a-12",
        "pre-commencement communications pursuant to rule 14d-2",
        "pre-commencement communications pursuant to rule 13e-4",
        "securities registered pursuant to section 12(b)",
        "title of each class",
        "trading symbol",
        "name of each exchange on which registered",
        "if an emerging growth company",
        "revised financial accounting standards",
        "state or other jurisdiction of incorporation",
        "address of principal executive offices",
        "former name or former address",
        "not applicable",
        "check mark",
        "form 20-f",
        "form 40-f",
        "indicate by check mark",
        "rule 12b-2 of the exchange act",
        "17 cfr 240.12b-2",
        "17 cfr 230.405",
    ];
    COVER_PHRASES.iter().any(|p| lower.contains(p))
}

fn is_signature_block_start(lower: &str) -> bool {
    let trimmed = lower.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ' ');
    trimmed == "signatures"
        || trimmed == "signature"
        || lower.starts_with("pursuant to the requirements of the securities exchange act")
}

fn is_forward_looking_start(lower: &str) -> bool {
    const HEADING_PATTERNS: &[&str] = &[
        "forward-looking statements",
        "forward looking statements",
        "cautionary note regarding forward-looking",
        "cautionary statement regarding forward-looking",
        "note regarding forward-looking",
        "safe harbor statement",
        "safe harbor",
    ];
    if lower.len() <= 96 && HEADING_PATTERNS.iter().any(|p| lower.contains(p)) {
        return true;
    }
    const PARA_PREFIXES: &[&str] = &[
        "this press release contains forward-looking statements",
        "this press release contains \"forward-looking statements\"",
        "this press release contains “forward-looking statements”",
        "this report contains forward-looking statements",
        "this communication contains forward-looking statements",
        "certain statements contained in this press release",
        "certain statements in this press release",
        "certain statements herein",
        "statements contained in this press release that are not",
    ];
    PARA_PREFIXES.iter().any(|p| lower.starts_with(p))
        || lower.contains("private securities litigation reform act of 1995")
}

fn is_about_company_heading(line: &str, lower: &str, line_idx: usize, total_lines: usize) -> bool {
    if line.len() > 75 || !lower.starts_with("about ") {
        return false;
    }
    // Avoid false positives on prose like "About 50% of patients..." or "About to initiate..."
    let after = line.get(6..).unwrap_or("").trim();
    if after.is_empty()
        || after.chars().next().is_some_and(|c| c.is_ascii_digit())
        || lower.starts_with("about the ")
        || lower.starts_with("about to ")
    {
        return false;
    }
    if line.ends_with('.')
        && !line.ends_with("Inc.")
        && !line.ends_with("Ltd.")
        && !line.ends_with("Corp.")
    {
        return false;
    }
    // Avoid skipping mid-PR product/disease subheadings like "About VK2735" or "About Obesity":
    // require either a corporate entity token or being in the latter half of the document.
    const CORP_TOKENS: &[&str] = &[
        "inc",
        "corp",
        "ltd",
        "llc",
        "plc",
        "n.v.",
        "a/s",
        "therapeutics",
        "pharmaceuticals",
        "biosciences",
        "biopharma",
        "bio",
        "pharma",
        "oncology",
        "holdings",
        "sciences",
        "technologies",
        "medicines",
        "genetics",
    ];
    let has_corp_token = CORP_TOKENS.iter().any(|t| lower.contains(t));
    has_corp_token || (total_lines > 0 && line_idx * 100 >= total_lines * 50)
}

fn is_contact_section_heading(lower: &str) -> bool {
    if lower.len() > 48 {
        return false;
    }
    let clean = lower.trim_end_matches(':').trim();
    matches!(
        clean,
        "contacts"
            | "contact"
            | "investor contact"
            | "investor contacts"
            | "investor relations"
            | "investor relations contact"
            | "investors"
            | "media contact"
            | "media contacts"
            | "media inquiries"
            | "media"
            | "company contact"
            | "for more information"
            | "for further information"
            | "contacts:"
    )
}

fn is_substantive_resume_header(line: &str, lower: &str) -> bool {
    if is_sec_item_header(line) {
        return true;
    }
    if lower.len() > 96 {
        return false;
    }
    const RESUME_MARKERS: &[&str] = &[
        "condensed consolidated",
        "consolidated balance sheet",
        "consolidated statement",
        "selected financial",
        "unaudited financial",
        "financial tables",
        "balance sheet data",
        "statement of operations",
        "statements of operations",
        "exhibit index",
    ];
    RESUME_MARKERS.iter().any(|m| lower.contains(m))
}

fn is_high_signal_filing_line(line: &str) -> bool {
    if line.len() < 12 || is_cover_page_line(line) {
        return false;
    }
    if is_sec_item_header(line) || contains_nct(line) {
        return true;
    }
    let lower = line.to_ascii_lowercase();
    let has_number = line.chars().any(|c| c.is_ascii_digit());

    const CLINICAL_AND_REG_KEYWORDS: &[&str] = &[
        "p <",
        "p=",
        "p =",
        "p-value",
        "hazard ratio",
        "hr =",
        "hr=",
        "95% ci",
        "primary endpoint",
        "secondary endpoint",
        "topline",
        "top-line",
        "interim",
        "overall survival",
        "progression-free survival",
        "complete response",
        "objective response",
        "orr",
        "pfs",
        "pcr",
        "acr20",
        "easi-75",
        "weight loss",
        "clinical remission",
        "placebo-adjusted",
        "statistically significant",
        "adverse event",
        "serious adverse",
        "discontinuation",
        "clinical hold",
        "pdufa",
        "target action date",
        "complete response letter",
        "breakthrough therapy",
        "priority review",
        "fast track",
        "accelerated approval",
        "advisory committee",
        "fda accepted",
        "fda approved",
        "fda granted",
        "fda clearance",
        "nda ",
        "bla ",
        "snda",
        "sbla",
        "ind ",
        "ema ",
        "chmp",
    ];
    if contains_any(&lower, CLINICAL_AND_REG_KEYWORDS) {
        return true;
    }

    const CORPORATE_EVENT_KEYWORDS: &[&str] = &[
        "resigned",
        "resignation",
        "termination",
        "terminated",
        "workforce reduction",
        "restructuring",
        "strategic alternatives",
        "merger agreement",
        "definitive agreement",
        "acquisition of",
        "acquired ",
        "collaboration agreement",
        "license agreement",
        "underwritten public offering",
        "at-the-market",
        "atm facility",
        "private placement",
        "registered direct offering",
        "pre-funded warrant",
        "convertible senior notes",
    ];
    if contains_any(&lower, CORPORATE_EVENT_KEYWORDS) {
        return true;
    }

    if has_number {
        const NUMERIC_SIGNAL_KEYWORDS: &[&str] = &[
            "cash",
            "runway",
            "fund operations",
            "burn",
            "offering",
            "gross proceeds",
            "net proceeds",
            "milestone",
            "upfront",
            "royalt",
            "revenue",
            "net loss",
            "research and development",
            "r&d",
            "shares",
            "warrant",
            "phase 1",
            "phase 2",
            "phase 3",
            "pivotal",
            "registrational",
            "patients",
            "subjects",
            "enrolled",
            "enrollment",
            "dosed",
            "readout",
            "quarter",
            "2026",
            "2027",
            "2028",
            "2029",
            "2030",
        ];
        if contains_any(&lower, NUMERIC_SIGNAL_KEYWORDS) {
            return true;
        }
    }

    false
}

fn is_sec_boilerplate_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.len() <= 3 {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "united states",
        "securities and exchange commission",
        "washington, d.c.",
        "form 8-k",
        "form 6-k",
        "current report",
        "pursuant to section",
        "commission file number",
        "irs employer",
        "exact name of registrant",
        "exhibit 99",
        "ex-99",
        "table of contents",
        "check the appropriate box",
        "indicate by check mark",
        "emerging growth company",
        "date of report",
        "registrant's telephone number",
    ];
    if PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    // Pure numeric / punctuation / page-number lines
    !line.chars().any(|c| c.is_ascii_alphabetic())
}

/// Deterministically extracts NCT trial IDs, p-values, hazard ratios, endpoint
/// outcomes, PDUFA/regulatory mentions, cash runway guidance, clinical
/// highlights, financing/debt-draw events, pre-funded warrants, and deal
/// economics from stripped SEC filing/exhibit plain text.
pub fn extract_filing_signals(plain_text: &str) -> ExtractedFilingSignals {
    extract_filing_signals_with_context(&FilingTextContext {
        plain_text,
        filing_date: None,
        form_type: None,
        accession_number: None,
        doc_role: "primary",
    })
}

/// Context-aware variant of [`extract_filing_signals`] that attaches filing date,
/// form type, and accession metadata to extracted financing & share-structure signals.
pub fn extract_filing_signals_with_context(ctx: &FilingTextContext<'_>) -> ExtractedFilingSignals {
    let plain_text = ctx.plain_text;
    let nct_ids = extract_nct_ids(plain_text);
    let p_values = extract_p_values(plain_text);
    let hazard_ratios = extract_hazard_ratios(plain_text);

    let lower = plain_text.to_ascii_lowercase();
    let endpoint_met = if contains_any(
        &lower,
        &[
            "did not meet its primary endpoint",
            "did not meet the primary endpoint",
            "failed to meet its primary endpoint",
            "failed to meet the primary endpoint",
            "did not achieve statistical significance",
        ],
    ) {
        Some(false)
    } else if contains_any(
        &lower,
        &[
            "met its primary endpoint",
            "met the primary endpoint",
            "met all primary endpoints",
            "achieved its primary endpoint",
            "achieved statistical significance",
            "statistically significant improvement",
            "statistically significant reduction",
            "statistically significant increase",
        ],
    ) {
        Some(true)
    } else {
        None
    };

    let is_interim = contains_any(
        &lower,
        &[
            "interim analysis",
            "interim readout",
            "interim results",
            "preliminary results",
            "preliminary data",
            "topline",
            "top-line",
        ],
    );

    let analysis_population = if contains_any(
        &lower,
        &[
            "modified intent-to-treat",
            "modified intention-to-treat",
            "mitt",
        ],
    ) {
        "mitt".to_string()
    } else if contains_any(
        &lower,
        &["intent-to-treat", "intention-to-treat", "(itt)", " itt "],
    ) {
        "itt".to_string()
    } else if contains_any(&lower, &["per-protocol", "per protocol"]) {
        "per_protocol".to_string()
    } else if contains_any(&lower, &["post-hoc", "post hoc", "exploratory subgroup"]) {
        "post_hoc_subgroup".to_string()
    } else {
        "unknown".to_string()
    };

    let mut pdufa_mentions = Vec::new();
    let mut cash_guidance_mentions = Vec::new();
    let mut clinical_highlights = Vec::new();

    for raw_line in plain_text.lines() {
        let line = raw_line.trim();
        if line.len() < 12 || is_sec_boilerplate_line(line) {
            continue;
        }
        let line_lower = line.to_ascii_lowercase();

        if pdufa_mentions.len() < 4
            && contains_any(
                &line_lower,
                &[
                    "pdufa",
                    "target action date",
                    "fda accepted",
                    "acceptance of",
                    "priority review",
                    "breakthrough therapy",
                    "complete response letter",
                    "snda",
                    "sbla",
                    "nda ",
                    "bla ",
                    "maa ",
                    "chmp",
                ],
            )
        {
            push_unique_clipped(&mut pdufa_mentions, line, 240);
        }

        if cash_guidance_mentions.len() < 4
            && contains_any(
                &line_lower,
                &[
                    "cash runway",
                    "cash, cash equivalents",
                    "cash and marketable securities",
                    "fund operations",
                    "expected to fund",
                    "sufficient to fund",
                ],
            )
        {
            push_unique_clipped(&mut cash_guidance_mentions, line, 240);
        }

        if clinical_highlights.len() < 5
            && (contains_nct(line)
                || contains_any(
                    &line_lower,
                    &[
                        "p <",
                        "p=",
                        "p =",
                        "p-value",
                        "hazard ratio",
                        "hr =",
                        "hr=",
                        "primary endpoint",
                        "orr",
                        "pfs",
                        "overall survival",
                        "pcr",
                        "acr20",
                        "easi-75",
                        "weight loss",
                        "clinical remission",
                        "placebo-adjusted",
                    ],
                ))
        {
            push_unique_clipped(&mut clinical_highlights, line, 260);
        }
    }

    let (financing_events, share_structure) = extract_financing_signals(ctx);
    let deal_economics_mentions = extract_deal_economics_mentions(plain_text);

    ExtractedFilingSignals {
        nct_ids,
        p_values,
        hazard_ratios,
        endpoint_met,
        is_interim,
        analysis_population,
        pdufa_mentions,
        cash_guidance_mentions,
        clinical_highlights,
        financing_events,
        share_structure,
        deal_economics_mentions,
    }
}

/// Builds a pre-populated `FilingReadoutDraft` from a cached `SecFilingDocument`.
pub fn build_readout_draft(
    doc: &SecFilingDocument,
    filing_date: Option<NaiveDate>,
    form_type: Option<&str>,
) -> FilingReadoutDraft {
    let signals = extract_filing_signals(&doc.plain_text);
    let lower = doc.plain_text.to_ascii_lowercase();

    let suggested_nct_id = signals.nct_ids.first().cloned();
    let title_prefix = form_type.unwrap_or(&doc.doc_type);
    let title_body = if !doc.excerpt.is_empty() {
        clip_chars(&doc.excerpt, 100)
    } else if let Some(desc) = doc.description.as_deref() {
        clip_chars(desc, 100)
    } else {
        doc.filename.clone()
    };
    let title = format!("{title_prefix} ({}): {title_body}", doc.doc_type);

    let (hazard_ratio, ci_lower, ci_upper) = parse_first_hr_and_ci(&doc.plain_text);
    let p_value = parse_first_p_value(&doc.plain_text);
    let p_value_is_nominal = contains_any(
        &lower,
        &["nominal p", "nominally significant", "unadjusted p"],
    );

    let endpoint_type = if hazard_ratio.is_some()
        || contains_any(
            &lower,
            &[
                "progression-free survival",
                "overall survival",
                "time-to-event",
                "hazard ratio",
            ],
        ) {
        "time_to_event".to_string()
    } else if contains_any(
        &lower,
        &[
            "response rate",
            "orr",
            "clinical remission",
            "acr20",
            "easi-75",
            "pcr",
            "responder",
        ],
    ) {
        "binary".to_string()
    } else if contains_any(
        &lower,
        &[
            "mean change",
            "weight loss",
            "reduction from baseline",
            "change from baseline",
            "ls mean",
        ],
    ) {
        "continuous".to_string()
    } else {
        "other".to_string()
    };

    let primary_endpoint_name = signals
        .clinical_highlights
        .first()
        .map(|s| clip_chars(s, 90))
        .unwrap_or_else(|| "Primary Endpoint (from SEC filing)".to_string());

    let mut effect_parts = Vec::new();
    if let Some(hr) = hazard_ratio {
        effect_parts.push(format!("HR {hr}"));
    }
    if let Some(pv) = p_value {
        effect_parts.push(format!("p={pv}"));
    }
    let effect_size_label = if effect_parts.is_empty() {
        signals
            .p_values
            .first()
            .cloned()
            .unwrap_or_else(|| "See filing text".to_string())
    } else {
        effect_parts.join(", ")
    };

    let mut notes = vec![format!(
        "Extracted from {} ({} / accession {})",
        doc.doc_type, doc.filename, doc.accession_number
    )];
    if !signals.clinical_highlights.is_empty() {
        notes.push(String::new());
        notes.push("Key clinical lines:".to_string());
        for hl in &signals.clinical_highlights {
            notes.push(format!("- {hl}"));
        }
    }
    if !signals.pdufa_mentions.is_empty() {
        notes.push(String::new());
        notes.push("Regulatory / PDUFA notes:".to_string());
        for pm in &signals.pdufa_mentions {
            notes.push(format!("- {pm}"));
        }
    }

    FilingReadoutDraft {
        suggested_nct_id,
        title,
        readout_date: filing_date,
        source_url: doc.sec_url.clone(),
        is_interim: signals.is_interim,
        primary_endpoint_name,
        endpoint_type,
        analysis_population: signals.analysis_population,
        effect_size_label,
        hazard_ratio,
        ci_lower,
        ci_upper,
        p_value,
        p_value_is_nominal,
        primary_endpoint_met: signals.endpoint_met,
        raw_notes: notes.join("\n"),
    }
}

fn contains_any(haystack_lower: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack_lower.contains(n))
}

fn contains_nct(line: &str) -> bool {
    !extract_nct_ids(line).is_empty()
}

fn push_unique_clipped(out: &mut Vec<String>, line: &str, max_chars: usize) {
    let clipped = crate::engine::math::clip_chars(line, max_chars);
    if !out.iter().any(|existing| existing == &clipped) {
        out.push(clipped);
    }
}

fn extract_nct_ids(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i + 11 <= bytes.len() {
        let b0 = bytes[i].to_ascii_uppercase();
        let b1 = bytes[i + 1].to_ascii_uppercase();
        let b2 = bytes[i + 2].to_ascii_uppercase();
        if b0 == b'N' && b1 == b'C' && b2 == b'T' {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let digits_ok = bytes[i + 3..i + 11].iter().all(|b| b.is_ascii_digit());
            let next_ok = i + 11 == bytes.len() || !bytes[i + 11].is_ascii_alphanumeric();
            if prev_ok && digits_ok && next_ok {
                let id = format!("NCT{}", &text[i + 3..i + 11]);
                if seen.insert(id.clone()) {
                    out.push(id);
                }
                i += 11;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn extract_p_values(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let lbytes = lower.as_bytes();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < lbytes.len() {
        if lbytes[i] == b'p' {
            let prev_ok = i == 0 || !lbytes[i - 1].is_ascii_alphanumeric();
            if prev_ok {
                let mut pos = i + 1;
                if lower[pos..].starts_with("-value") || lower[pos..].starts_with(" value") {
                    pos += 6;
                }
                while pos < lbytes.len() && lbytes[pos] == b' ' {
                    pos += 1;
                }
                let op = if pos < lbytes.len() && matches!(lbytes[pos], b'=' | b'<' | b'>') {
                    let ch = bytes[pos] as char;
                    pos += 1;
                    Some(ch.to_string())
                } else if lower[pos..].starts_with("of ") {
                    pos += 3;
                    Some("=".to_string())
                } else if text[pos..].starts_with('≤') {
                    pos += '≤'.len_utf8();
                    Some("≤".to_string())
                } else {
                    None
                };

                if let Some(op_str) = op {
                    while pos < lbytes.len() && lbytes[pos] == b' ' {
                        pos += 1;
                    }
                    if let Some((num_str, end_pos)) = scan_decimal_token(text, pos) {
                        if let Ok(val) = Decimal::from_str(&num_str)
                            && val > Decimal::ZERO
                            && val <= Decimal::ONE
                        {
                            let tag = format!("p {op_str} {num_str}");
                            if seen.insert(tag.clone()) {
                                out.push(tag);
                                if out.len() >= 8 {
                                    break;
                                }
                            }
                        }
                        i = end_pos;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

fn parse_first_p_value(text: &str) -> Option<Decimal> {
    for pv in extract_p_values(text) {
        if let Some(num_str) = pv.split_whitespace().last()
            && let Ok(val) = Decimal::from_str(num_str)
        {
            return Some(val);
        }
    }
    None
}

type HrMatch = (String, Decimal, Option<(Decimal, Decimal)>);

fn scan_hr_matches(text: &str, max_count: usize) -> Vec<HrMatch> {
    let lower = text.to_ascii_lowercase();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut search_from = 0usize;

    while search_from < lower.len() {
        let Some((rel, kw_len)) = find_hr_keyword(&lower[search_from..]) else {
            break;
        };
        let idx = search_from + rel;
        let mut pos = idx + kw_len;
        while pos < lower.len() && matches!(lower.as_bytes()[pos], b' ' | b':' | b'=' | b',') {
            pos += 1;
        }
        if lower[pos..].starts_with("of ") {
            pos += 3;
        } else if lower[pos..].starts_with("was ") {
            pos += 4;
        }
        while pos < lower.len() && lower.as_bytes()[pos] == b' ' {
            pos += 1;
        }
        if let Some((hr_str, after_hr)) = scan_decimal_token(text, pos)
            && let Ok(hr_val) = Decimal::from_str(&hr_str)
            && hr_val > Decimal::ZERO
            && hr_val < Decimal::from(20)
        {
            let mut tail_end = text.len().min(after_hr + 64);
            while tail_end > after_hr && !text.is_char_boundary(tail_end) {
                tail_end -= 1;
            }
            let tail = &text[after_hr..tail_end];
            let ci = parse_ci_pair(tail);
            if seen.insert(if let Some((lo, hi)) = ci {
                format!("HR {hr_str} (95% CI {lo}-{hi})")
            } else {
                format!("HR {hr_str}")
            }) {
                out.push((hr_str, hr_val, ci));
                if out.len() >= max_count {
                    break;
                }
            }
            search_from = after_hr;
        } else {
            search_from = idx + kw_len;
        }
    }
    out
}

fn extract_hazard_ratios(text: &str) -> Vec<String> {
    scan_hr_matches(text, 6)
        .into_iter()
        .map(|(hr_str, _, ci)| match ci {
            Some((lo, hi)) => format!("HR {hr_str} (95% CI {lo}-{hi})"),
            None => format!("HR {hr_str}"),
        })
        .collect()
}

fn parse_first_hr_and_ci(text: &str) -> (Option<Decimal>, Option<Decimal>, Option<Decimal>) {
    match scan_hr_matches(text, 1).into_iter().next() {
        Some((_, hr, Some((lo, hi)))) => (Some(hr), Some(lo), Some(hi)),
        Some((_, hr, None)) => (Some(hr), None, None),
        None => (None, None, None),
    }
}

fn find_word_boundary_match(lower_slice: &str, keywords: &[&str]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for kw in keywords {
        let mut offset = 0usize;
        while let Some(rel) = lower_slice[offset..].find(kw) {
            let pos = offset + rel;
            let bytes = lower_slice.as_bytes();
            let prev_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
            let end = pos + kw.len();
            let next_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if prev_ok && next_ok {
                if best.is_none_or(|(b_pos, _)| pos < b_pos) {
                    best = Some((pos, kw.len()));
                }
                break;
            }
            offset = pos + kw.len();
        }
    }
    best
}

fn find_hr_keyword(lower_slice: &str) -> Option<(usize, usize)> {
    find_word_boundary_match(lower_slice, &["hazard ratio", "hr"])
}

fn parse_ci_pair(tail: &str) -> Option<(Decimal, Decimal)> {
    let lower = tail.to_ascii_lowercase();
    let (ci_idx, ci_len) = find_word_boundary_match(&lower, &["ci"])?;
    let mut pos = ci_idx + ci_len;
    while pos < tail.len()
        && matches!(
            tail.as_bytes()[pos],
            b' ' | b':' | b'=' | b'(' | b'[' | b','
        )
    {
        pos += 1;
    }
    let (lo_str, after_lo) = scan_decimal_token(tail, pos)?;
    let lo = Decimal::from_str(&lo_str).ok()?;
    let mut pos2 = after_lo;
    while pos2 < tail.len()
        && (matches!(tail.as_bytes()[pos2], b' ' | b'-' | b',' | b';')
            || tail[pos2..].starts_with('–')
            || tail[pos2..].starts_with("to "))
    {
        if tail[pos2..].starts_with('–') {
            pos2 += '–'.len_utf8();
        } else if tail[pos2..].starts_with("to ") {
            pos2 += 3;
        } else {
            pos2 += 1;
        }
    }
    let (hi_str, _) = scan_decimal_token(tail, pos2)?;
    let hi = Decimal::from_str(&hi_str).ok()?;
    (lo < hi).then_some((lo, hi))
}

fn scan_decimal_token(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if start >= bytes.len() {
        return None;
    }
    let mut pos = start;
    if bytes[pos] == b'.' && pos + 1 < bytes.len() && bytes[pos + 1].is_ascii_digit() {
        // Handle `.001` shorthand -> `0.001`
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        return Some((format!("0{}", &text[start..pos]), pos));
    }
    if !bytes[pos].is_ascii_digit() {
        return None;
    }
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    if pos < bytes.len()
        && bytes[pos] == b'.'
        && pos + 1 < bytes.len()
        && bytes[pos + 1].is_ascii_digit()
    {
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    Some((text[start..pos].to_string(), pos))
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::ids::AssetId;

    #[test]
    fn strips_html_tables_ixbrl_and_entities() {
        let html = r#"
        <html>
          <head><title>Exhibit 99.1</title><style>.x{color:red}</style></head>
          <body>
            <ix:header><ix:hidden><ix:nonNumeric>HIDDEN_XBRL</ix:nonNumeric></ix:hidden></ix:header>
            <script>console.log("ignore me");</script>
            <h1>Acme Bio Reports Positive Phase 2b Topline Results</h1>
            <p>Trial NCT06068946 met its primary endpoint (p &lt; 0.0001) with &mdash; clear benefit.</p>
            <table>
              <tr><th>Arm</th><th>Weight Loss</th><th>p-value</th></tr>
              <tr><td>VK2735 15mg</td><td>14.7%</td><td>&le; 0.0001</td></tr>
              <tr><td>Placebo</td><td>1.7%</td><td>&mdash;</td></tr>
            </table>
          </body>
        </html>
        "#;

        let text = strip_edgar_html_to_text(html, 10_000);
        assert!(!text.contains("HIDDEN_XBRL"));
        assert!(!text.contains("ignore me"));
        assert!(!text.contains("color:red"));
        assert!(text.contains("Acme Bio Reports Positive Phase 2b Topline Results"));
        assert!(text.contains("NCT06068946 met its primary endpoint (p < 0.0001)"));
        assert!(text.contains("Arm | Weight Loss | p-value"));
        assert!(text.contains("VK2735 15mg | 14.7% | ≤ 0.0001"));
    }

    #[test]
    fn truncates_cleanly_on_utf8_boundary() {
        let html = "<p>αβγδεζηθικλμνξοπρστυφχψω — long clinical text</p>";
        let text = strip_edgar_html_to_text(html, 25);
        assert!(text.ends_with("[... truncated]"));
        assert!(text.chars().count() <= 25);
    }

    #[test]
    fn excerpt_skips_sec_cover_boilerplate() {
        let plain = "\
UNITED STATES
SECURITIES AND EXCHANGE COMMISSION
Washington, D.C. 20549
FORM 8-K
CURRENT REPORT
PURSUANT TO SECTION 13 OR 15(d) OF THE SECURITIES EXCHANGE ACT OF 1934
Commission File Number: 001-36355
Viking Therapeutics Reports Positive Phase 2b VENTURE Trial Results
Cash and marketable securities of $903M expected to fund operations into 2028.";

        let excerpt = build_document_excerpt(plain, 220);
        assert!(excerpt.starts_with("Viking Therapeutics Reports Positive Phase 2b"));
        assert!(!excerpt.contains("SECURITIES AND EXCHANGE COMMISSION"));
    }

    #[test]
    fn extracts_clinical_pdufa_and_cash_signals_and_draft() {
        let plain = "\
Exhibit 99.1
Viking Therapeutics Announces Positive Phase 2b Results from NCT06068946
The randomized trial met its primary endpoint in the intent-to-treat (ITT) population.
Treatment achieved hazard ratio of 0.58 (95% CI: 0.41-0.82) and p < 0.0001 vs placebo.
FDA accepted the NDA under priority review with a PDUFA target action date of December 15, 2027.
Cash, cash equivalents and short-term investments of $903 million are expected to fund operations into 2028.";

        let sig = extract_filing_signals(plain);
        assert_eq!(sig.nct_ids, vec!["NCT06068946"]);
        assert_eq!(sig.endpoint_met, Some(true));
        assert_eq!(sig.analysis_population, "itt");
        assert!(sig.p_values.iter().any(|p| p == "p < 0.0001"));
        assert!(
            sig.hazard_ratios
                .iter()
                .any(|h| h == "HR 0.58 (95% CI 0.41-0.82)")
        );
        assert_eq!(sig.pdufa_mentions.len(), 1);
        assert_eq!(sig.cash_guidance_mentions.len(), 1);
        assert!(!sig.clinical_highlights.is_empty());

        let doc = SecFilingDocument {
            asset_id: AssetId::new(),
            accession_number: "0001564590-26-004999".into(),
            doc_role: "ex99_1".into(),
            doc_type: "EX-99.1".into(),
            filename: "ex99-1.htm".into(),
            description: Some("Press Release".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026004999/ex99-1.htm"
                    .into(),
            plain_text: plain.to_string(),
            char_count: plain.chars().count(),
            excerpt: build_document_excerpt(plain, 220),
            fetched_at: Utc::now(),
        };

        let draft = build_readout_draft(&doc, NaiveDate::from_ymd_opt(2026, 12, 1), Some("8-K"));
        assert_eq!(draft.suggested_nct_id.as_deref(), Some("NCT06068946"));
        assert_eq!(draft.hazard_ratio, Some(dec!(0.58)));
        assert_eq!(draft.ci_lower, Some(dec!(0.41)));
        assert_eq!(draft.ci_upper, Some(dec!(0.82)));
        assert_eq!(draft.p_value, Some(dec!(0.0001)));
        assert_eq!(draft.primary_endpoint_met, Some(true));
        assert_eq!(draft.endpoint_type, "time_to_event");
        assert_eq!(draft.analysis_population, "itt");
    }

    #[test]
    fn ignores_toxicity_ci_substring_and_nominal_fee_false_positives() {
        let plain = "\
            The agreement includes a nominal fee of $10,000. \
            Safety update: hazard ratio 0.85 showed low toxicity (10-20% incidence).";
        let sig = extract_filing_signals(plain);
        assert!(sig.hazard_ratios.iter().all(|h| !h.contains("10-20")));

        let doc = SecFilingDocument {
            asset_id: AssetId::new(),
            accession_number: "0001564590-26-004000".into(),
            doc_role: "primary".into(),
            doc_type: "8-K".into(),
            filename: "f8k.htm".into(),
            description: None,
            sec_url: "https://www.sec.gov/Archives/edgar/data/1/000156459026004000/f8k.htm".into(),
            plain_text: plain.to_string(),
            char_count: plain.chars().count(),
            excerpt: build_document_excerpt(plain, 220),
            fetched_at: Utc::now(),
        };
        let draft = build_readout_draft(&doc, None, Some("8-K"));
        assert!(!draft.p_value_is_nominal);
        assert_eq!(draft.ci_lower, None);
    }

    #[test]
    fn strip_filing_boilerplate_removes_8k_cover_safe_harbor_and_signatures() {
        let raw = "\
UNITED STATES
SECURITIES AND EXCHANGE COMMISSION
Washington, D.C. 20549
FORM 8-K
CURRENT REPORT
Pursuant to Section 13 or 15(d) of the Securities Exchange Act of 1934
Date of Report (Date of earliest event reported): December 10, 2026
Commission File Number: 001-36355
Acme Bio, Inc.
Check the appropriate box below if the Form 8-K filing is intended to simultaneously satisfy the filing obligation:
[ ] Written communications pursuant to Rule 425 under the Securities Act (17 CFR 230.405)
[ ] Soliciting material pursuant to Rule 14a-12 under the Exchange Act
Title of each class | Trading Symbol(s) | Name of each exchange on which registered
Common Stock, $0.001 par value | ACME | Nasdaq Global Market
Indicate by check mark whether the registrant is an emerging growth company as defined in Rule 405.
Item 8.01 Other Events.
On December 10, 2026, Acme Bio announced positive Phase 2b topline results from NCT06068946.
Cash and marketable securities of $412.5 million are expected to fund operations into 2028.
Forward-Looking Statements
This report contains forward-looking statements within the meaning of the Private Securities Litigation Reform Act of 1995.
Actual results may differ materially due to risks and uncertainties.
SIGNATURES
Pursuant to the requirements of the Securities Exchange Act of 1934, the registrant has duly caused this report to be signed.
By: /s/ Jane Doe, Chief Executive Officer";

        let body = strip_filing_boilerplate(raw);
        assert!(body.starts_with("Item 8.01 Other Events."));
        assert!(body.contains("positive Phase 2b topline results from NCT06068946"));
        assert!(body.contains("$412.5 million"));
        assert!(!body.contains("SECURITIES AND EXCHANGE COMMISSION"));
        assert!(!body.contains("Rule 425"));
        assert!(!body.contains("Private Securities Litigation Reform Act"));
        assert!(!body.contains("SIGNATURES"));
        assert!(!body.contains("Jane Doe"));
    }

    #[test]
    fn strip_filing_boilerplate_preserves_financial_tables_after_safe_harbor() {
        let raw = "\
Exhibit 99.1
FOR IMMEDIATE RELEASE
Acme Bio Reports Third Quarter 2026 Financial Results
SAN DIEGO, Nov. 5, 2026 — Cash and investments were $510 million as of September 30, 2026, sufficient to fund operations into 2029.
The Phase 3 pivotal trial NCT06123456 completed enrollment of 420 patients ahead of schedule.
We appreciate the support of patients, investigators, and our dedicated employees worldwide.
About Acme Bio, Inc.
Acme Bio is a clinical-stage biopharmaceutical company developing novel therapies.
Forward-Looking Statements
This press release contains forward-looking statements regarding future plans and clinical timelines.
Investor Contact:
ir@acmebio.com | (555) 123-4567
Condensed Consolidated Balance Sheets
Cash and cash equivalents | $510,000 | $420,000";

        let body = strip_filing_boilerplate(raw);
        assert!(body.starts_with("Acme Bio Reports Third Quarter 2026 Financial Results"));
        assert!(body.contains("NCT06123456 completed enrollment"));
        assert!(!body.contains("clinical-stage biopharmaceutical company"));
        assert!(!body.contains("forward-looking statements"));
        assert!(!body.contains("ir@acmebio.com"));
        assert!(body.contains("Condensed Consolidated Balance Sheets"));
        assert!(body.contains("$510,000"));

        let highlights = extract_filing_highlights(raw, 2000);
        assert!(highlights.contains("Acme Bio Reports Third Quarter 2026 Financial Results"));
        assert!(highlights.contains("NCT06123456"));
        assert!(highlights.contains("$510,000"));
        assert!(!highlights.contains("dedicated employees worldwide"));
        assert!(!highlights.contains("forward-looking statements"));
    }

    #[test]
    fn hr_extraction_handles_multibyte_utf8_and_early_safe_harbor_preserves_deck_body() {
        // Multi-byte em-dashes placed across the 64-byte tail boundary after HR value
        let utf8_hr = "Treatment achieved HR = 0.62 (95% CI: 0.45-0.86) ———————————————————————————————— clinically meaningful.";
        let sig = extract_filing_signals(utf8_hr);
        assert!(sig.hazard_ratios.iter().any(|h| h.contains("0.62")));

        // Presentation deck with Slide 2 Safe Harbor + mid-deck "About VK2735" subheading
        let deck = "\
Corporate Presentation — December 2026
Forward-Looking Statements
This presentation contains forward-looking statements under the Private Securities Litigation Reform Act of 1995.
Phase 3 VANQUISH Trial Design (NCT06068946)
Primary endpoint is percent weight loss at Week 52 across 420 randomized patients.
About VK2735
VK2735 is a dual GLP-1/GIP receptor agonist dosed once weekly subcutaneously.
Cash balance of $903 million supports operations into 2028.";
        let body = strip_filing_boilerplate(deck);
        assert!(body.contains("Phase 3 VANQUISH Trial Design"));
        assert!(body.contains("dual GLP-1/GIP receptor agonist"));
        assert!(body.contains("$903 million"));
        assert!(!body.contains("Private Securities Litigation Reform Act"));
    }
}
