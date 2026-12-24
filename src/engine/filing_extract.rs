//! SEC EDGAR HTML-to-text stripper and clinical/corporate signal extractor.

use std::collections::HashSet;
use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::domain::research::{ExtractedFilingSignals, FilingReadoutDraft, SecFilingDocument};
use crate::engine::business_summary::extract_deal_economics_mentions;
use crate::engine::math::{clip_chars, has_pipe, pick, starts_pipe};
use crate::engine::pro_forma::{FilingTextContext, extract_financing_signals};

fn eq_pipe(s: &str, p: &str) -> bool {
    p.split('|').any(|x| x == s)
}

pub fn strip_edgar_html_to_text(html: &str, max_chars: usize) -> String {
    let mut raw = String::with_capacity(html.len().min(32 * 1024));
    let (bytes, len, mut i, mut dep, mut sk) = (
        html.as_bytes(),
        html.len(),
        0usize,
        0usize,
        None::<&'static str>,
    );
    let skip_tags = [
        "script",
        "style",
        "noscript",
        "head",
        "title",
        "svg",
        "ix:header",
        "ix:hidden",
    ];
    let blk = "tr|p|div|h1|h2|h3|h4|h5|h6|li";
    let end_blk = "tr|p|div|h1|h2|h3|h4|h5|h6|li|blockquote|section|article|table|pre";
    while i < len {
        let b = bytes[i];
        if b == b'<' {
            if html[i..].starts_with("<!--") {
                let Some(end) = html[i + 4..].find("-->") else {
                    break;
                };
                i += 7 + end;
                continue;
            }
            let (mut j, mut q) = (i + 1, None::<u8>);
            while j < len {
                let bj = bytes[j];
                if let Some(qc) = q {
                    if bj == qc {
                        q = None;
                    }
                } else if bj == b'"' || bj == b'\'' {
                    q = Some(bj);
                } else if bj == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= len {
                break;
            }
            let inner = html[i + 1..j].trim();
            i = j + 1;
            if inner.is_empty() {
                continue;
            }
            let (cl, sc) = (inner.starts_with('/'), inner.ends_with('/'));
            let tag = inner
                .trim_matches('/')
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(act) = sk {
                if tag == act {
                    if cl {
                        dep = dep.saturating_sub(1);
                        if dep == 0 {
                            sk = None;
                        }
                    } else if !sc {
                        dep += 1;
                    }
                }
                continue;
            }
            if !cl
                && !sc
                && let Some(&s) = skip_tags.iter().find(|&&t| t == tag)
            {
                (sk, dep) = (Some(s), 1);
                continue;
            }
            if cl {
                if eq_pipe(&tag, "td|th") {
                    raw.push_str(" | ");
                } else if eq_pipe(&tag, end_blk) {
                    raw.push('\n');
                }
            } else if eq_pipe(&tag, "br|hr")
                || (eq_pipe(&tag, blk) && !raw.ends_with('\n') && !raw.is_empty())
            {
                raw.push('\n');
            }
            continue;
        }
        if sk.is_some() {
            i += html[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if b == b'&'
            && let Some((dec, used)) = decode_html_entity(&html[i..])
        {
            raw.push_str(&dec);
            i += used;
            continue;
        }
        let ch = html[i..].chars().next().unwrap_or(' ');
        if ch != '\r' {
            raw.push(ch);
        }
        i += ch.len_utf8();
    }
    let norm = normalize_extracted_lines(&raw);
    if max_chars == 0 {
        norm
    } else {
        truncate_with_marker(&norm, max_chars)
    }
}

fn decode_html_entity(slice: &str) -> Option<(String, usize)> {
    let semi = slice[1..].find(';')?;
    if semi == 0 || semi > 16 {
        return None;
    }
    let ent = &slice[1..1 + semi];
    let dec = if let Some(num) = ent.strip_prefix('#') {
        let code = num.strip_prefix(['x', 'X']).map_or_else(
            || num.parse::<u32>().ok(),
            |h| u32::from_str_radix(h, 16).ok(),
        )?;
        pick(code == 160, " ".into(), char::from_u32(code)?.to_string())
    } else {
        let tbl = "nbsp: |amp:&|lt:<|gt:>|quot:\"|apos:'|mdash:—|ndash:–|minus:-|plusmn:±|le:≤|ge:≥|times:×|micro:µ|alpha:α|beta:β|Delta:Δ|ldquo:\"|rdquo:\"|lsquo:'|rsquo:'|bull:•|hellip:...|reg:®|trade:™";
        tbl.split('|')
            .find_map(|p| p.split_once(':').filter(|(k, _)| *k == ent).map(|(_, v)| v))?
            .into()
    };
    Some((dec, semi + 2))
}

fn normalize_extracted_lines(raw: &str) -> String {
    let (mut lines, mut prev_b) = (Vec::<String>::new(), false);
    for rl in raw.lines() {
        let (mut col, mut sp) = (String::with_capacity(rl.len()), true);
        for c in rl
            .chars()
            .map(|c| pick(c == '\u{00a0}' || c == '\t', ' ', c))
        {
            if c == ' ' {
                if !sp {
                    col.push(' ');
                    sp = true;
                }
            } else {
                col.push(c);
                sp = false;
            }
        }
        let tr = col
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        if tr.is_empty() {
            if !prev_b && !lines.is_empty() {
                lines.push(String::new());
                prev_b = true;
            }
        } else {
            lines.push(tr);
            prev_b = false;
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

fn truncate_with_marker(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.into();
    }
    let mk = "\n[... truncated]";
    let cut = text
        .char_indices()
        .nth(max_chars.saturating_sub(mk.chars().count()))
        .map_or(text.len(), |(i, _)| i);
    format!("{}{mk}", text[..cut].trim_end())
}

pub fn build_document_excerpt(plain_text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let (mut picked, mut acc) = (Vec::new(), 0usize);
    for l in plain_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !is_sec_boilerplate_line(l))
    {
        picked.push(l);
        acc += l.chars().count() + 1;
        if acc >= max_chars || picked.len() >= 3 {
            break;
        }
    }
    let j = if picked.is_empty() {
        plain_text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_string()
    } else {
        picked.join(" — ")
    };
    clip_chars(&j, max_chars)
}

pub fn strip_filing_boilerplate(plain_text: &str) -> String {
    let raw: Vec<&str> = plain_text.lines().map(str::trim).collect();
    if raw.is_empty() {
        return String::new();
    }
    let cov = raw.iter().filter(|l| !l.is_empty()).take(40).any(|l| {
        let lo = l.to_ascii_lowercase();
        has_pipe(
            &lo,
            "securities and exchange commission|pursuant to section 13 or 15(d)",
        ) || starts_pipe(&lo, "form 8-k|form 6-k")
    });
    let st = if cov {
        raw.iter()
            .enumerate()
            .take(220)
            .find_map(|(i, l)| (is_sec_item_header(l) && !is_toc_item_row(l)).then_some(i))
            .unwrap_or_else(|| {
                raw.iter()
                    .position(|l| !l.is_empty() && !is_cover_page_line(l))
                    .unwrap_or(raw.len())
            })
    } else {
        raw.iter()
            .position(|l| !l.is_empty() && !is_exhibit_lead_noise(l))
            .unwrap_or(raw.len())
    };
    let (mut kept, mut kc, mut sk, tot) = (Vec::new(), 0usize, false, raw.len());
    for (off, &line) in raw[st..].iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let lo = line.to_ascii_lowercase();
        if kc >= 60 && is_signature_block_start(&lo) {
            break;
        }
        if sk {
            if is_substantive_resume_header(line, &lo) {
                sk = false;
            } else {
                continue;
            }
        }
        if is_forward_looking_start(&lo) {
            if kc >= 180 {
                sk = true;
            }
            continue;
        }
        if kc >= 180
            && (is_about_company_heading(line, &lo, st + off, tot)
                || is_contact_section_heading(&lo))
        {
            sk = true;
            continue;
        }
        if kc < 180 && is_cover_page_line(line) {
            continue;
        }
        kept.push(line);
        kc += line.chars().count();
    }
    if kept.is_empty() {
        plain_text.trim().into()
    } else {
        kept.join("\n")
    }
}

pub fn extract_filing_highlights(plain_text: &str, max_chars: usize) -> String {
    let body = strip_filing_boilerplate(plain_text);
    if body.is_empty() {
        return String::new();
    }
    let lines: Vec<_> = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let (mut picked, mut seen) = (Vec::new(), HashSet::new());
    for &l in lines.iter().take(2).chain(
        lines
            .iter()
            .skip(2)
            .filter(|&&l| is_high_signal_filing_line(l)),
    ) {
        if seen.insert(l) {
            picked.push(l);
        }
    }
    let j = if picked.len() <= 2 && lines.len() > 2 {
        body
    } else {
        picked.join("\n")
    };
    if max_chars == 0 || j.chars().count() <= max_chars {
        j
    } else {
        truncate_with_marker(&j, max_chars)
    }
}

fn is_sec_item_header(line: &str) -> bool {
    line.trim()
        .to_ascii_lowercase()
        .strip_prefix("item ")
        .map(str::trim_start)
        .map(str::as_bytes)
        .is_some_and(|b| {
            b.len() >= 4
                && b[0].is_ascii_digit()
                && b[1] == b'.'
                && b[2].is_ascii_digit()
                && b[3].is_ascii_digit()
        })
}

fn is_toc_item_row(line: &str) -> bool {
    line.contains('|')
        && line
            .rsplit('|')
            .next()
            .map(str::trim)
            .is_some_and(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()))
}

fn is_exhibit_lead_noise(line: &str) -> bool {
    let lo = line.to_ascii_lowercase();
    lo.len() <= 3
        || !line.chars().any(|c| c.is_ascii_alphabetic())
        || (lo.len() <= 40
            && starts_pipe(
                &lo,
                "exhibit 99|ex-99|exhibit 99.|table of contents|for immediate release|press release",
            ))
}

fn is_cover_page_line(line: &str) -> bool {
    is_sec_boilerplate_line(line)
        || has_pipe(
            &line.to_ascii_lowercase(),
            "written communications pursuant to rule 425|soliciting material pursuant to rule 14a-12|pre-commencement communications pursuant to rule 14d-2|pre-commencement communications pursuant to rule 13e-4|securities registered pursuant to section 12(b)|title of each class|trading symbol|name of each exchange on which registered|if an emerging growth company|revised financial accounting standards|state or other jurisdiction of incorporation|address of principal executive offices|former name or former address|not applicable|check mark|form 20-f|form 40-f|indicate by check mark|rule 12b-2 of the exchange act|17 cfr 240.12b-2|17 cfr 230.405",
        )
}

fn is_signature_block_start(lower: &str) -> bool {
    let t = lower.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ' ');
    eq_pipe(t, "signatures|signature")
        || lower.starts_with("pursuant to the requirements of the securities exchange act")
}

fn is_forward_looking_start(lo: &str) -> bool {
    (lo.len() <= 96
        && has_pipe(
            lo,
            "forward-looking statements|forward looking statements|cautionary note regarding forward-looking|cautionary statement regarding forward-looking|note regarding forward-looking|safe harbor statement|safe harbor",
        ))
        || starts_pipe(
            lo,
            "this press release contains forward-looking statements|this press release contains \"forward-looking statements\"|this press release contains “forward-looking statements”|this report contains forward-looking statements|this communication contains forward-looking statements|certain statements contained in this press release|certain statements in this press release|certain statements herein|statements contained in this press release that are not",
        )
        || lo.contains("private securities litigation reform act of 1995")
}

fn is_about_company_heading(line: &str, lo: &str, idx: usize, total: usize) -> bool {
    if line.len() > 75 || !lo.starts_with("about ") {
        return false;
    }
    let aft = line.get(6..).unwrap_or("").trim();
    if aft.is_empty()
        || aft.chars().next().is_some_and(|c| c.is_ascii_digit())
        || starts_pipe(lo, "about the |about to ")
    {
        return false;
    }
    if line.ends_with('.') && !["Inc.", "Ltd.", "Corp."].iter().any(|s| line.ends_with(s)) {
        return false;
    }
    has_pipe(
        lo,
        "inc|corp|ltd|llc|plc|n.v.|a/s|therapeutics|pharmaceuticals|biosciences|biopharma|bio|pharma|oncology|holdings|sciences|technologies|medicines|genetics",
    ) || (total > 0 && idx * 100 >= total * 50)
}

fn is_contact_section_heading(lo: &str) -> bool {
    lo.len() <= 48
        && eq_pipe(
            lo.trim_end_matches(':').trim(),
            "contacts|contact|investor contact|investor contacts|investor relations|investor relations contact|investors|media contact|media contacts|media inquiries|media|company contact|for more information|for further information|contacts:",
        )
}

fn is_substantive_resume_header(line: &str, lo: &str) -> bool {
    is_sec_item_header(line)
        || (lo.len() <= 96
            && has_pipe(
                lo,
                "condensed consolidated|consolidated balance sheet|consolidated statement|selected financial|unaudited financial|financial tables|balance sheet data|statement of operations|statements of operations|exhibit index",
            ))
}

fn is_high_signal_filing_line(line: &str) -> bool {
    if line.len() < 12 || is_cover_page_line(line) {
        return false;
    }
    if is_sec_item_header(line) || !extract_nct_ids(line).is_empty() {
        return true;
    }
    let lo = line.to_ascii_lowercase();
    has_pipe(
        &lo,
        "p <|p=|p =|p-value|hazard ratio|hr =|hr=|95% ci|primary endpoint|secondary endpoint|topline|top-line|interim|overall survival|progression-free survival|complete response|objective response|orr|pfs|pcr|acr20|easi-75|weight loss|clinical remission|placebo-adjusted|statistically significant|adverse event|serious adverse|discontinuation|clinical hold|pdufa|target action date|complete response letter|breakthrough therapy|priority review|fast track|accelerated approval|advisory committee|fda accepted|fda approved|fda granted|fda clearance|nda |bla |snda|sbla|ind |ema |chmp|resigned|resignation|termination|terminated|workforce reduction|restructuring|strategic alternatives|merger agreement|definitive agreement|acquisition of|acquired |collaboration agreement|license agreement|underwritten public offering|at-the-market|atm facility|private placement|registered direct offering|pre-funded warrant|convertible senior notes",
    ) || (line.chars().any(|c| c.is_ascii_digit())
        && has_pipe(
            &lo,
            "cash|runway|fund operations|burn|offering|gross proceeds|net proceeds|milestone|upfront|royalt|revenue|net loss|research and development|r&d|shares|warrant|phase 1|phase 2|phase 3|pivotal|registrational|patients|subjects|enrolled|enrollment|dosed|readout|quarter|2026|2027|2028|2029|2030",
        ))
}

fn is_sec_boilerplate_line(line: &str) -> bool {
    let lo = line.to_ascii_lowercase();
    lo.len() <= 3
        || !line.chars().any(|c| c.is_ascii_alphabetic())
        || starts_pipe(
            &lo,
            "united states|securities and exchange commission|washington, d.c.|form 8-k|form 6-k|current report|pursuant to section|commission file number|irs employer|exact name of registrant|exhibit 99|ex-99|table of contents|check the appropriate box|indicate by check mark|emerging growth company|date of report|registrant's telephone number",
        )
}

pub fn extract_filing_signals(plain_text: &str) -> ExtractedFilingSignals {
    extract_filing_signals_with_context(&FilingTextContext {
        plain_text,
        filing_date: None,
        form_type: None,
        accession_number: None,
        doc_role: "primary",
    })
}

pub fn extract_filing_signals_with_context(ctx: &FilingTextContext<'_>) -> ExtractedFilingSignals {
    let plain = ctx.plain_text;
    let (nct_ids, p_values, hazard_ratios) = (
        extract_nct_ids(plain),
        extract_p_values(plain),
        extract_hazard_ratios(plain),
    );
    let lo = plain.to_ascii_lowercase();
    let endpoint_met = if has_pipe(
        &lo,
        "did not meet its primary endpoint|did not meet the primary endpoint|failed to meet its primary endpoint|failed to meet the primary endpoint|did not achieve statistical significance",
    ) {
        Some(false)
    } else if has_pipe(
        &lo,
        "met its primary endpoint|met the primary endpoint|met all primary endpoints|achieved its primary endpoint|achieved statistical significance|statistically significant improvement|statistically significant reduction|statistically significant increase",
    ) {
        Some(true)
    } else {
        None
    };
    let is_interim = has_pipe(
        &lo,
        "interim analysis|interim readout|interim results|preliminary results|preliminary data|topline|top-line",
    );
    let analysis_population = if has_pipe(
        &lo,
        "modified intent-to-treat|modified intention-to-treat|mitt",
    ) {
        "mitt"
    } else if has_pipe(&lo, "intent-to-treat|intention-to-treat|(itt)| itt ") {
        "itt"
    } else if has_pipe(&lo, "per-protocol|per protocol") {
        "per_protocol"
    } else {
        pick(
            has_pipe(&lo, "post-hoc|post hoc|exploratory subgroup"),
            "post_hoc_subgroup",
            "unknown",
        )
    }
    .into();

    let (mut pdufa_mentions, mut cash_guidance_mentions, mut clinical_highlights) =
        (Vec::new(), Vec::new(), Vec::new());
    for line in plain
        .lines()
        .map(str::trim)
        .filter(|l| l.len() >= 12 && !is_sec_boilerplate_line(l))
    {
        let ll = line.to_ascii_lowercase();
        if pdufa_mentions.len() < 4
            && has_pipe(
                &ll,
                "pdufa|target action date|fda accepted|acceptance of|priority review|breakthrough therapy|complete response letter|snda|sbla|nda |bla |maa |chmp",
            )
        {
            push_unique_clipped(&mut pdufa_mentions, line, 240);
        }
        if cash_guidance_mentions.len() < 4
            && has_pipe(
                &ll,
                "cash runway|cash, cash equivalents|cash and marketable securities|fund operations|expected to fund|sufficient to fund",
            )
        {
            push_unique_clipped(&mut cash_guidance_mentions, line, 240);
        }
        if clinical_highlights.len() < 5
            && (!extract_nct_ids(line).is_empty()
                || has_pipe(
                    &ll,
                    "p <|p=|p =|p-value|hazard ratio|hr =|hr=|primary endpoint|orr|pfs|overall survival|pcr|acr20|easi-75|weight loss|clinical remission|placebo-adjusted",
                ))
        {
            push_unique_clipped(&mut clinical_highlights, line, 260);
        }
    }
    let (financing_events, share_structure) = extract_financing_signals(ctx);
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
        deal_economics_mentions: extract_deal_economics_mentions(plain),
    }
}

pub fn build_readout_draft(
    doc: &SecFilingDocument,
    filing_date: Option<NaiveDate>,
    form_type: Option<&str>,
) -> FilingReadoutDraft {
    let sig = extract_filing_signals(&doc.plain_text);
    let lo = doc.plain_text.to_ascii_lowercase();
    let title_body = if !doc.excerpt.is_empty() {
        clip_chars(&doc.excerpt, 100)
    } else {
        doc.description
            .as_deref()
            .map_or_else(|| doc.filename.clone(), |d| clip_chars(d, 100))
    };
    let (hr, ci_lo, ci_hi) = scan_hr_matches(&doc.plain_text, 1)
        .into_iter()
        .next()
        .map_or((None, None, None), |(_, h, ci)| {
            (Some(h), ci.map(|c| c.0), ci.map(|c| c.1))
        });
    let p_val = extract_p_values(&doc.plain_text)
        .into_iter()
        .find_map(|pv| pv.split_whitespace().last()?.parse().ok());
    let ep_type = if hr.is_some()
        || has_pipe(
            &lo,
            "progression-free survival|overall survival|time-to-event|hazard ratio",
        ) {
        "time_to_event"
    } else if has_pipe(
        &lo,
        "response rate|orr|clinical remission|acr20|easi-75|pcr|responder",
    ) {
        "binary"
    } else {
        pick(
            has_pipe(
                &lo,
                "mean change|weight loss|reduction from baseline|change from baseline|ls mean",
            ),
            "continuous",
            "other",
        )
    }
    .into();
    let eff: Vec<_> = hr
        .map(|h| format!("HR {h}"))
        .into_iter()
        .chain(p_val.map(|p| format!("p={p}")))
        .collect();
    let (dt, fnm, acc) = (&doc.doc_type, &doc.filename, &doc.accession_number);
    let mut notes = vec![format!("Extracted from {dt} ({fnm} / accession {acc})")];
    for (hdr, items) in [
        ("Key clinical lines:", &sig.clinical_highlights),
        ("Regulatory / PDUFA notes:", &sig.pdufa_mentions),
    ] {
        if !items.is_empty() {
            notes.extend([String::new(), hdr.into()]);
            notes.extend(items.iter().map(|i| format!("- {i}")));
        }
    }
    let ft = form_type.unwrap_or(dt);
    FilingReadoutDraft {
        suggested_nct_id: sig.nct_ids.first().cloned(),
        title: format!("{ft} ({dt}): {title_body}"),
        readout_date: filing_date,
        source_url: doc.sec_url.clone(),
        is_interim: sig.is_interim,
        primary_endpoint_name: sig.clinical_highlights.first().map_or_else(
            || "Primary Endpoint (from SEC filing)".into(),
            |s| clip_chars(s, 90),
        ),
        endpoint_type: ep_type,
        analysis_population: sig.analysis_population,
        effect_size_label: if eff.is_empty() {
            sig.p_values
                .first()
                .cloned()
                .unwrap_or_else(|| "See filing text".into())
        } else {
            eff.join(", ")
        },
        hazard_ratio: hr,
        ci_lower: ci_lo,
        ci_upper: ci_hi,
        p_value: p_val,
        p_value_is_nominal: has_pipe(&lo, "nominal p|nominally significant|unadjusted p"),
        primary_endpoint_met: sig.endpoint_met,
        raw_notes: notes.join("\n"),
    }
}

fn push_unique_clipped(out: &mut Vec<String>, line: &str, max_chars: usize) {
    let c = clip_chars(line, max_chars);
    if !out.contains(&c) {
        out.push(c);
    }
}

fn extract_nct_ids(text: &str) -> Vec<String> {
    let (b, mut seen, mut out, mut i) = (text.as_bytes(), HashSet::new(), Vec::new(), 0usize);
    while i + 11 <= b.len() {
        if b[i..i + 3].eq_ignore_ascii_case(b"NCT")
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && b[i + 3..i + 11].iter().all(u8::is_ascii_digit)
            && (i + 11 == b.len() || !b[i + 11].is_ascii_alphanumeric())
        {
            let id = format!("NCT{}", &text[i + 3..i + 11]);
            if seen.insert(id.clone()) {
                out.push(id);
            }
            i += 11;
            continue;
        }
        i += 1;
    }
    out
}

fn extract_p_values(text: &str) -> Vec<String> {
    let (b, lo, lb) = (
        text.as_bytes(),
        text.to_ascii_lowercase(),
        text.to_ascii_lowercase().into_bytes(),
    );
    let (mut seen, mut out, mut i) = (HashSet::new(), Vec::new(), 0usize);
    while i < lb.len() {
        if lb[i] == b'p' && (i == 0 || !lb[i - 1].is_ascii_alphanumeric()) {
            let mut pos = i
                + 1
                + if starts_pipe(&lo[i + 1..], "-value| value") {
                    6
                } else {
                    0
                };
            while pos < lb.len() && lb[pos] == b' ' {
                pos += 1;
            }
            let op = if pos < lb.len() && matches!(lb[pos], b'=' | b'<' | b'>') {
                pos += 1;
                Some((b[pos - 1] as char).to_string())
            } else if lo[pos..].starts_with("of ") {
                pos += 3;
                Some("=".into())
            } else if text[pos..].starts_with('≤') {
                pos += '≤'.len_utf8();
                Some("≤".into())
            } else {
                None
            };
            if let Some(op_s) = op {
                while pos < lb.len() && lb[pos] == b' ' {
                    pos += 1;
                }
                if let Some((num_s, end)) = scan_decimal_token(text, pos) {
                    if let Ok(v) = Decimal::from_str(&num_s)
                        && v > Decimal::ZERO
                        && v <= Decimal::ONE
                    {
                        let tag = format!("p {op_s} {num_s}");
                        if seen.insert(tag.clone()) {
                            out.push(tag);
                            if out.len() >= 8 {
                                break;
                            }
                        }
                    }
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

type HrMatch = (String, Decimal, Option<(Decimal, Decimal)>);

fn scan_hr_matches(text: &str, max_count: usize) -> Vec<HrMatch> {
    let lo = text.to_ascii_lowercase();
    let (mut seen, mut out, mut from) = (HashSet::new(), Vec::new(), 0usize);
    while from < lo.len() {
        let Some((rel, klen)) = find_word_boundary_match(&lo[from..], &["hazard ratio", "hr"])
        else {
            break;
        };
        let idx = from + rel;
        let mut pos = idx + klen;
        while pos < lo.len() && matches!(lo.as_bytes()[pos], b' ' | b':' | b'=' | b',') {
            pos += 1;
        }
        if lo[pos..].starts_with("of ") {
            pos += 3;
        } else if lo[pos..].starts_with("was ") {
            pos += 4;
        }
        while pos < lo.len() && lo.as_bytes()[pos] == b' ' {
            pos += 1;
        }
        if let Some((hs, aft)) = scan_decimal_token(text, pos)
            && let Ok(hv) = Decimal::from_str(&hs)
            && hv > Decimal::ZERO
            && hv < Decimal::from(20)
        {
            let mut te = text.len().min(aft + 64);
            while te > aft && !text.is_char_boundary(te) {
                te -= 1;
            }
            let ci = parse_ci_pair(&text[aft..te]);
            let key = ci.map_or_else(
                || format!("HR {hs}"),
                |(l, h)| format!("HR {hs} (95% CI {l}-{h})"),
            );
            if seen.insert(key) {
                out.push((hs, hv, ci));
                if out.len() >= max_count {
                    break;
                }
            }
            from = aft;
        } else {
            from = idx + klen;
        }
    }
    out
}

fn extract_hazard_ratios(text: &str) -> Vec<String> {
    scan_hr_matches(text, 6)
        .into_iter()
        .map(|(h, _, ci)| {
            ci.map_or_else(
                || format!("HR {h}"),
                |(l, hi)| format!("HR {h} (95% CI {l}-{hi})"),
            )
        })
        .collect()
}

fn find_word_boundary_match(lo: &str, kws: &[&str]) -> Option<(usize, usize)> {
    let b = lo.as_bytes();
    kws.iter()
        .filter_map(|kw| {
            let mut off = 0usize;
            while let Some(rel) = lo[off..].find(kw) {
                let (p, e) = (off + rel, off + rel + kw.len());
                if (p == 0 || !b[p - 1].is_ascii_alphanumeric())
                    && (e == b.len() || !b[e].is_ascii_alphanumeric())
                {
                    return Some((p, kw.len()));
                }
                off = p + kw.len();
            }
            None
        })
        .min_by_key(|x| x.0)
}

fn parse_ci_pair(tail: &str) -> Option<(Decimal, Decimal)> {
    let (idx, len) = find_word_boundary_match(&tail.to_ascii_lowercase(), &["ci"])?;
    let mut pos = idx + len;
    while pos < tail.len()
        && matches!(
            tail.as_bytes()[pos],
            b' ' | b':' | b'=' | b'(' | b'[' | b','
        )
    {
        pos += 1;
    }
    let (lo_s, aft) = scan_decimal_token(tail, pos)?;
    let lo = Decimal::from_str(&lo_s).ok()?;
    let mut p2 = aft;
    while p2 < tail.len() {
        if tail[p2..].starts_with('–') {
            p2 += '–'.len_utf8();
        } else if tail[p2..].starts_with("to ") {
            p2 += 3;
        } else if matches!(tail.as_bytes()[p2], b' ' | b'-' | b',' | b';') {
            p2 += 1;
        } else {
            break;
        }
    }
    let hi = Decimal::from_str(&scan_decimal_token(tail, p2)?.0).ok()?;
    (lo < hi).then_some((lo, hi))
}

fn scan_decimal_token(text: &str, start: usize) -> Option<(String, usize)> {
    let b = text.as_bytes();
    if start >= b.len() {
        return None;
    }
    let mut pos = start;
    if b[pos] == b'.' && b.get(pos + 1).is_some_and(u8::is_ascii_digit) {
        pos += 1;
        while pos < b.len() && b[pos].is_ascii_digit() {
            pos += 1;
        }
        return Some((format!("0{}", &text[start..pos]), pos));
    }
    if !b[pos].is_ascii_digit() {
        return None;
    }
    while pos < b.len() && b[pos].is_ascii_digit() {
        pos += 1;
    }
    if b.get(pos) == Some(&b'.') && b.get(pos + 1).is_some_and(u8::is_ascii_digit) {
        pos += 1;
        while pos < b.len() && b[pos].is_ascii_digit() {
            pos += 1;
        }
    }
    Some((text[start..pos].into(), pos))
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::ids::AssetId;

    fn mk_doc(
        acc: &str,
        role: &str,
        dt: &str,
        fnm: &str,
        desc: Option<&str>,
        plain: &str,
    ) -> SecFilingDocument {
        let ac = acc.replace('-', "");
        SecFilingDocument {
            asset_id: AssetId::new(),
            accession_number: acc.into(),
            doc_role: role.into(),
            doc_type: dt.into(),
            filename: fnm.into(),
            description: desc.map(Into::into),
            sec_url: format!("https://www.sec.gov/Archives/edgar/data/1/{ac}/{fnm}"),
            plain_text: plain.into(),
            char_count: plain.chars().count(),
            excerpt: build_document_excerpt(plain, 220),
            fetched_at: Utc::now(),
        }
    }

    #[test]
    fn strips_html_tables_ixbrl_and_entities() {
        let html = r#"<html><head><title>Exhibit 99.1</title><style>.x{color:red}</style></head><body>
            <ix:header><ix:hidden><ix:nonNumeric>HIDDEN_XBRL</ix:nonNumeric></ix:hidden></ix:header>
            <script>console.log("ignore me");</script>
            <h1>Acme Bio Reports Positive Phase 2b Topline Results</h1>
            <p>Trial NCT06068946 met its primary endpoint (p &lt; 0.0001) with &mdash; clear benefit.</p>
            <table><tr><th>Arm</th><th>Weight Loss</th><th>p-value</th></tr>
            <tr><td>VK2735 15mg</td><td>14.7%</td><td>&le; 0.0001</td></tr><tr><td>Placebo</td><td>1.7%</td><td>&mdash;</td></tr></table>
        </body></html>"#;
        let text = strip_edgar_html_to_text(html, 10_000);
        for s in ["HIDDEN_XBRL", "ignore me", "color:red"] {
            assert!(!text.contains(s));
        }
        for s in [
            "Acme Bio Reports Positive Phase 2b Topline Results",
            "NCT06068946 met its primary endpoint (p < 0.0001)",
            "Arm | Weight Loss | p-value",
            "VK2735 15mg | 14.7% | ≤ 0.0001",
        ] {
            assert!(text.contains(s));
        }
    }

    #[test]
    fn truncates_cleanly_on_utf8_boundary() {
        let text =
            strip_edgar_html_to_text("<p>αβγδεζηθικλμνξοπρστυφχψω — long clinical text</p>", 25);
        assert!(text.ends_with("[... truncated]") && text.chars().count() <= 25);
    }

    #[test]
    fn excerpt_skips_sec_cover_boilerplate() {
        let plain = "UNITED STATES\nSECURITIES AND EXCHANGE COMMISSION\nWashington, D.C. 20549\nFORM 8-K\nCURRENT REPORT\nPURSUANT TO SECTION 13 OR 15(d) OF THE SECURITIES EXCHANGE ACT OF 1934\nCommission File Number: 001-36355\nViking Therapeutics Reports Positive Phase 2b VENTURE Trial Results\nCash and marketable securities of $903M expected to fund operations into 2028.";
        let ex = build_document_excerpt(plain, 220);
        assert!(
            ex.starts_with("Viking Therapeutics Reports Positive Phase 2b")
                && !ex.contains("SECURITIES AND EXCHANGE COMMISSION")
        );
    }

    #[test]
    fn extracts_clinical_pdufa_and_cash_signals_and_draft() {
        let plain = "Exhibit 99.1\nViking Therapeutics Announces Positive Phase 2b Results from NCT06068946\nThe randomized trial met its primary endpoint in the intent-to-treat (ITT) population.\nTreatment achieved hazard ratio of 0.58 (95% CI: 0.41-0.82) and p < 0.0001 vs placebo.\nFDA accepted the NDA under priority review with a PDUFA target action date of December 15, 2027.\nCash, cash equivalents and short-term investments of $903 million are expected to fund operations into 2028.";
        let sig = extract_filing_signals(plain);
        assert!(
            sig.nct_ids == vec!["NCT06068946"]
                && sig.endpoint_met == Some(true)
                && sig.analysis_population == "itt"
        );
        assert!(
            sig.p_values.iter().any(|p| p == "p < 0.0001")
                && sig
                    .hazard_ratios
                    .iter()
                    .any(|h| h == "HR 0.58 (95% CI 0.41-0.82)")
        );
        assert!(
            sig.pdufa_mentions.len() == 1
                && sig.cash_guidance_mentions.len() == 1
                && !sig.clinical_highlights.is_empty()
        );

        let doc = mk_doc(
            "0001564590-26-004999",
            "ex99_1",
            "EX-99.1",
            "ex99-1.htm",
            Some("Press Release"),
            plain,
        );
        let d = build_readout_draft(&doc, NaiveDate::from_ymd_opt(2026, 12, 1), Some("8-K"));
        assert!(
            d.suggested_nct_id.as_deref() == Some("NCT06068946")
                && d.hazard_ratio == Some(dec!(0.58))
                && d.ci_lower == Some(dec!(0.41))
                && d.ci_upper == Some(dec!(0.82))
        );
        assert!(
            d.p_value == Some(dec!(0.0001))
                && d.primary_endpoint_met == Some(true)
                && d.endpoint_type == "time_to_event"
                && d.analysis_population == "itt"
        );
    }

    #[test]
    fn ignores_toxicity_ci_substring_and_nominal_fee_false_positives() {
        let plain = "The agreement includes a nominal fee of $10,000. Safety update: hazard ratio 0.85 showed low toxicity (10-20% incidence).";
        assert!(
            extract_filing_signals(plain)
                .hazard_ratios
                .iter()
                .all(|h| !h.contains("10-20"))
        );
        let d = build_readout_draft(
            &mk_doc(
                "0001564590-26-004000",
                "primary",
                "8-K",
                "f8k.htm",
                None,
                plain,
            ),
            None,
            Some("8-K"),
        );
        assert!(!d.p_value_is_nominal && d.ci_lower.is_none());
    }

    #[test]
    fn strip_filing_boilerplate_removes_8k_cover_safe_harbor_and_signatures() {
        let raw = "UNITED STATES\nSECURITIES AND EXCHANGE COMMISSION\nWashington, D.C. 20549\nFORM 8-K\nCURRENT REPORT\nPursuant to Section 13 or 15(d) of the Securities Exchange Act of 1934\nDate of Report (Date of earliest event reported): December 10, 2026\nCommission File Number: 001-36355\nAcme Bio, Inc.\nCheck the appropriate box below if the Form 8-K filing is intended to simultaneously satisfy the filing obligation:\n[ ] Written communications pursuant to Rule 425 under the Securities Act (17 CFR 230.405)\n[ ] Soliciting material pursuant to Rule 14a-12 under the Exchange Act\nTitle of each class | Trading Symbol(s) | Name of each exchange on which registered\nCommon Stock, $0.001 par value | ACME | Nasdaq Global Market\nIndicate by check mark whether the registrant is an emerging growth company as defined in Rule 405.\nItem 8.01 Other Events.\nOn December 10, 2026, Acme Bio announced positive Phase 2b topline results from NCT06068946.\nCash and marketable securities of $412.5 million are expected to fund operations into 2028.\nForward-Looking Statements\nThis report contains forward-looking statements within the meaning of the Private Securities Litigation Reform Act of 1995.\nActual results may differ materially due to risks and uncertainties.\nSIGNATURES\nPursuant to the requirements of the Securities Exchange Act of 1934, the registrant has duly caused this report to be signed.\nBy: /s/ Jane Doe, Chief Executive Officer";
        let body = strip_filing_boilerplate(raw);
        assert!(body.starts_with("Item 8.01 Other Events."));
        for s in [
            "positive Phase 2b topline results from NCT06068946",
            "$412.5 million",
        ] {
            assert!(body.contains(s));
        }
        for s in [
            "SECURITIES AND EXCHANGE COMMISSION",
            "Rule 425",
            "Private Securities Litigation Reform Act",
            "SIGNATURES",
            "Jane Doe",
        ] {
            assert!(!body.contains(s));
        }
    }

    #[test]
    fn strip_filing_boilerplate_preserves_financial_tables_after_safe_harbor() {
        let raw = "Exhibit 99.1\nFOR IMMEDIATE RELEASE\nAcme Bio Reports Third Quarter 2026 Financial Results\nSAN DIEGO, Nov. 5, 2026 — Cash and investments were $510 million as of September 30, 2026, sufficient to fund operations into 2029.\nThe Phase 3 pivotal trial NCT06123456 completed enrollment of 420 patients ahead of schedule.\nWe appreciate the support of patients, investigators, and our dedicated employees worldwide.\nAbout Acme Bio, Inc.\nAcme Bio is a clinical-stage biopharmaceutical company developing novel therapies.\nForward-Looking Statements\nThis press release contains forward-looking statements regarding future plans and clinical timelines.\nInvestor Contact:\nir@acmebio.com | (555) 123-4567\nCondensed Consolidated Balance Sheets\nCash and cash equivalents | $510,000 | $420,000";
        let body = strip_filing_boilerplate(raw);
        assert!(body.starts_with("Acme Bio Reports Third Quarter 2026 Financial Results"));
        for s in [
            "NCT06123456 completed enrollment",
            "Condensed Consolidated Balance Sheets",
            "$510,000",
        ] {
            assert!(body.contains(s));
        }
        for s in [
            "clinical-stage biopharmaceutical company",
            "forward-looking statements",
            "ir@acmebio.com",
        ] {
            assert!(!body.contains(s));
        }
        let hl = extract_filing_highlights(raw, 2000);
        for s in [
            "Acme Bio Reports Third Quarter 2026 Financial Results",
            "NCT06123456",
            "$510,000",
        ] {
            assert!(hl.contains(s));
        }
        for s in [
            "dedicated employees worldwide",
            "forward-looking statements",
        ] {
            assert!(!hl.contains(s));
        }
    }

    #[test]
    fn hr_extraction_handles_multibyte_utf8_and_early_safe_harbor_preserves_deck_body() {
        let utf8_hr = "Treatment achieved HR = 0.62 (95% CI: 0.45-0.86) ———————————————————————————————— clinically meaningful.";
        assert!(
            extract_filing_signals(utf8_hr)
                .hazard_ratios
                .iter()
                .any(|h| h.contains("0.62"))
        );
        let deck = "Corporate Presentation — December 2026\nForward-Looking Statements\nThis presentation contains forward-looking statements under the Private Securities Litigation Reform Act of 1995.\nPhase 3 VANQUISH Trial Design (NCT06068946)\nPrimary endpoint is percent weight loss at Week 52 across 420 randomized patients.\nAbout VK2735\nVK2735 is a dual GLP-1/GIP receptor agonist dosed once weekly subcutaneously.\nCash balance of $903 million supports operations into 2028.";
        let body = strip_filing_boilerplate(deck);
        for s in [
            "Phase 3 VANQUISH Trial Design",
            "dual GLP-1/GIP receptor agonist",
            "$903 million",
        ] {
            assert!(body.contains(s));
        }
        assert!(!body.contains("Private Securities Litigation Reform Act"));
    }
}
