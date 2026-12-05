//! Free RSS press-release provider: wire-filtered Yahoo Finance ticker RSS
//! plus optional per-asset direct Company IR RSS/Atom feeds.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use quick_xml::Reader;
use quick_xml::events::{BytesText, Event};

use crate::domain::alerts::{PressRelease, validate_http_url, validate_public_http_url};
use crate::domain::asset::Asset;
use crate::ids::AssetId;
use crate::research_data::{BoxFuture, PressReleaseProvider, ResearchDataError};

const PROVIDER_KEY: &str = "rss";
const USER_AGENT: &str = "TomeResearchBot/1.0 (https://github.com/JoaoLuis00/Tome)";

/// Recognized institutional press-release newswires for filtering Yahoo Finance RSS.
const PRESS_RELEASE_WIRES: &[&str] = &[
    "globenewswire",
    "business wire",
    "businesswire",
    "pr newswire",
    "prnewswire",
    "accesswire",
    "cision",
    "eqs news",
    "rns",
    "newsfile",
];

#[derive(Debug, Clone)]
pub struct RssPressReleaseProvider {
    client: reqwest::Client,
}

impl Default for RssPressReleaseProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl RssPressReleaseProvider {
    pub fn new() -> Self {
        let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("too many redirects");
            }
            if validate_public_http_url(attempt.url().as_str()).is_err() {
                return attempt.error("redirect to non-public URL blocked");
            }
            attempt.follow()
        });
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(redirect_policy)
            .user_agent(USER_AGENT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client }
    }

    async fn fetch_feed_xml(&self, url: &str) -> Result<String, ResearchDataError> {
        let resp =
            self.client
                .get(url)
                .send()
                .await
                .map_err(|e| ResearchDataError::FetchFailed {
                    provider: PROVIDER_KEY.into(),
                    reason: format!("request to {url} failed: {e}"),
                })?;
        let status = resp.status();
        if !status.is_success() {
            return Err(ResearchDataError::FetchFailed {
                provider: PROVIDER_KEY.into(),
                reason: format!("HTTP {status} from {url}"),
            });
        }
        resp.text()
            .await
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: PROVIDER_KEY.into(),
                reason: format!("failed reading response body from {url}: {e}"),
            })
    }
}

impl PressReleaseProvider for RssPressReleaseProvider {
    fn provider_key(&self) -> &'static str {
        PROVIDER_KEY
    }

    fn fetch_press_releases<'a>(
        &'a self,
        asset: &'a Asset,
        ir_rss_url: Option<&'a str>,
        keywords: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<PressRelease>, ResearchDataError>> {
        let asset_id = asset.id();
        let symbol = asset
            .yahoo_symbol()
            .unwrap_or_else(|| asset.ticker().as_str())
            .to_string();
        let ir_url = ir_rss_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let kw: Vec<String> = keywords.to_vec();

        Box::pin(async move {
            let now = Utc::now();
            let mut results: Vec<PressRelease> = Vec::new();
            let mut seen_guids: HashSet<String> = HashSet::new();
            let mut seen_titles: HashSet<String> = HashSet::new();
            let mut last_err: Option<ResearchDataError> = None;
            let mut succeeded_any = false;

            // 1. Direct Company IR RSS/Atom feed (if configured) — always official wire.
            if let Some(ref url) = ir_url {
                match validate_public_http_url(url) {
                    Err(reason) => {
                        last_err = Some(ResearchDataError::FetchFailed {
                            provider: PROVIDER_KEY.into(),
                            reason: format!("invalid IR RSS URL: {reason}"),
                        });
                    }
                    Ok(safe_url) => match self.fetch_feed_xml(&safe_url).await {
                        Ok(xml) => match parse_feed_items_checked(
                            &xml,
                            asset_id,
                            true,
                            "Company IR",
                            &kw,
                            now,
                        ) {
                            Ok(parsed) => {
                                succeeded_any = true;
                                for pr in parsed {
                                    let title_key = pr.title.to_ascii_lowercase();
                                    if seen_guids.insert(pr.guid.clone())
                                        && seen_titles.insert(title_key)
                                    {
                                        results.push(pr);
                                    }
                                }
                            }
                            Err(e) => last_err = Some(e),
                        },
                        Err(e) => last_err = Some(e),
                    },
                }
            }

            // 2. Wire-filtered Yahoo Finance ticker RSS.
            let yahoo_url = format!(
                "https://feeds.finance.yahoo.com/rss/2.0/headline?s={}&region=US&lang=en-US",
                url_encode_query(&symbol)
            );
            match self.fetch_feed_xml(&yahoo_url).await {
                Ok(xml) => {
                    match parse_feed_items_checked(&xml, asset_id, false, "Yahoo RSS", &kw, now) {
                        Ok(parsed) => {
                            succeeded_any = true;
                            for pr in parsed {
                                let title_key = pr.title.to_ascii_lowercase();
                                if seen_guids.insert(pr.guid.clone())
                                    && seen_titles.insert(title_key)
                                {
                                    results.push(pr);
                                }
                            }
                        }
                        Err(e) => {
                            if last_err.is_none() {
                                last_err = Some(e);
                            }
                        }
                    }
                }
                Err(e) => {
                    if last_err.is_none() {
                        last_err = Some(e);
                    }
                }
            }

            if !succeeded_any && let Some(err) = last_err {
                return Err(err);
            }

            results.sort_by_key(|a| std::cmp::Reverse(a.published_at));
            Ok(results)
        })
    }
}

#[derive(Debug, Default)]
struct RawFeedItem {
    guid: String,
    title: String,
    alternate_link: Option<String>,
    fallback_link: Option<String>,
    description: String,
    source: String,
    published_raw: String,
    updated_raw: String,
}

impl RawFeedItem {
    fn resolved_link(&self) -> Option<&str> {
        self.alternate_link
            .as_deref()
            .or(self.fallback_link.as_deref())
    }
}

/// Parse RSS 2.0 `<item>` or Atom `<entry>` XML into wire-filtered [`PressRelease`]s.
pub fn parse_feed_items(
    xml: &str,
    asset_id: AssetId,
    is_direct_ir: bool,
    default_source: &str,
    keywords: &[String],
    fetched_at: DateTime<Utc>,
) -> Vec<PressRelease> {
    parse_feed_items_checked(
        xml,
        asset_id,
        is_direct_ir,
        default_source,
        keywords,
        fetched_at,
    )
    .unwrap_or_default()
}

/// Like [`parse_feed_items`], but returns an error when the response is not a valid RSS/Atom feed
/// (e.g. an HTTP 200 HTML error or Cloudflare challenge page).
pub fn parse_feed_items_checked(
    xml: &str,
    asset_id: AssetId,
    is_direct_ir: bool,
    default_source: &str,
    keywords: &[String],
    fetched_at: DateTime<Utc>,
) -> Result<Vec<PressRelease>, ResearchDataError> {
    let raw_items = extract_raw_items(xml)?;
    let mut out = Vec::new();

    for item in raw_items {
        let title = collapse_whitespace(&item.title);
        if title.is_empty() {
            continue;
        }

        let safe_link = item
            .resolved_link()
            .and_then(|raw| validate_http_url(raw).ok());

        let detected_wire = detect_wire(
            &item.source,
            &title,
            &item.description,
            safe_link.as_deref(),
        );
        if !is_direct_ir && detected_wire.is_none() {
            // Skip non-wire commentary / blog articles from Yahoo RSS.
            continue;
        }

        let source = if is_direct_ir {
            let trimmed_source = collapse_whitespace(&item.source);
            if !trimmed_source.is_empty() {
                trimmed_source
            } else {
                default_source.to_string()
            }
        } else {
            detected_wire.unwrap_or_else(|| default_source.to_string())
        };

        let guid = if !item.guid.trim().is_empty() {
            item.guid.trim().to_string()
        } else if let Some(ref link) = safe_link {
            link.clone()
        } else {
            format!("title:{}", title.to_ascii_lowercase())
        };

        // Prefer explicit publication timestamp over `<updated>`, and avoid stamping
        // unparseable timestamps as `fetched_at` (which would falsely fire breaking alerts).
        let published_at = parse_feed_timestamp(&item.published_raw)
            .or_else(|| parse_feed_timestamp(&item.updated_raw))
            .unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
        let is_material_pr = matches_material_keywords(&title, &item.description, keywords);

        out.push(PressRelease {
            asset_id,
            guid,
            source,
            title,
            url: safe_link,
            published_at,
            is_material_pr,
            fetched_at,
        });
    }

    Ok(out)
}

fn extract_raw_items(xml: &str) -> Result<Vec<RawFeedItem>, ResearchDataError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut items = Vec::new();
    let mut current: Option<RawFeedItem> = None;
    let mut tag_stack: Vec<(Option<String>, String)> = Vec::new();
    let mut saw_feed_root = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let (prefix, local) = split_tag_name(e.name().as_ref());
                if current.is_none() {
                    if matches!(local.as_str(), "rss" | "feed" | "rdf" | "channel") {
                        saw_feed_root = true;
                    }
                    if local == "item" || local == "entry" {
                        saw_feed_root = true;
                        current = Some(RawFeedItem::default());
                        tag_stack.clear();
                    }
                } else if let Some(ref mut item) = current {
                    if tag_stack.is_empty() && local == "link" {
                        record_link_attr(item, e, prefix.as_deref());
                    }
                    tag_stack.push((prefix, local));
                }
            }
            Ok(Event::Empty(ref e)) => {
                let (prefix, local) = split_tag_name(e.name().as_ref());
                if current.is_none() && matches!(local.as_str(), "rss" | "feed" | "rdf") {
                    saw_feed_root = true;
                } else if let Some(ref mut item) = current
                    && tag_stack.is_empty()
                    && local == "link"
                {
                    record_link_attr(item, e, prefix.as_deref());
                }
            }
            Ok(Event::Text(ref e)) => {
                if let Some(ref mut item) = current {
                    let text = decode_xml_text(e);
                    if !text.is_empty() {
                        append_tag_text(item, &tag_stack, &text);
                    }
                }
            }
            Ok(Event::CData(ref e)) => {
                if let Some(ref mut item) = current
                    && let Ok(text) = std::str::from_utf8(e.as_ref())
                {
                    append_tag_text(item, &tag_stack, text);
                }
            }
            Ok(Event::End(ref e)) => {
                let (_, local) = split_tag_name(e.name().as_ref());
                if current.is_some()
                    && tag_stack.is_empty()
                    && (local == "item" || local == "entry")
                {
                    if let Some(item) = current.take() {
                        items.push(item);
                    }
                } else if current.is_some()
                    && let Some(pos) = tag_stack.iter().rposition(|(_, n)| n == &local)
                {
                    tag_stack.truncate(pos);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                if items.is_empty() {
                    return Err(ResearchDataError::FetchFailed {
                        provider: PROVIDER_KEY.into(),
                        reason: format!("invalid feed XML: {e}"),
                    });
                }
                break;
            }
            _ => {}
        }
        buf.clear();
    }

    if !saw_feed_root {
        return Err(ResearchDataError::FetchFailed {
            provider: PROVIDER_KEY.into(),
            reason: "response is not a valid RSS or Atom feed".into(),
        });
    }

    Ok(items)
}

fn record_link_attr(
    item: &mut RawFeedItem,
    e: &quick_xml::events::BytesStart<'_>,
    prefix: Option<&str>,
) {
    let Some(href) = extract_attr(e, b"href") else {
        return;
    };
    let trimmed = href.trim();
    if trimmed.is_empty() {
        return;
    }
    let rel = extract_attr(e, b"rel").map(|r| r.trim().to_ascii_lowercase());
    // Ignore `<atom:link rel="self">` or enclosure/replies when preferring the article URL.
    let is_alternate = match rel.as_deref() {
        Some("alternate") => true,
        None => prefix.is_none(),
        _ => false,
    };
    if is_alternate {
        if item.alternate_link.is_none() {
            item.alternate_link = Some(trimmed.to_string());
        }
    } else if !matches!(
        rel.as_deref(),
        Some("self" | "enclosure" | "replies" | "hub")
    ) && item.fallback_link.is_none()
    {
        item.fallback_link = Some(trimmed.to_string());
    }
}

fn append_tag_text(item: &mut RawFeedItem, stack: &[(Option<String>, String)], text: &str) {
    match stack {
        // Direct children of `<item>` / `<entry>` (excluding `media:*` namespace tags)
        [(prefix, tag)] if prefix.as_deref() != Some("media") => match tag.as_str() {
            "guid" | "id" => item.guid.push_str(text),
            "title" => {
                if !item.title.is_empty() {
                    item.title.push(' ');
                }
                item.title.push_str(text);
            }
            "link" if item.alternate_link.is_none() && !text.trim().is_empty() => {
                item.alternate_link = Some(text.trim().to_string());
            }
            "description" | "summary" | "content" => {
                if !item.description.is_empty() {
                    item.description.push(' ');
                }
                item.description.push_str(text);
            }
            "source" | "creator" | "author" => {
                if !item.source.is_empty() {
                    item.source.push(' ');
                }
                item.source.push_str(text);
            }
            "pubdate" | "published" | "date" if item.published_raw.is_empty() => {
                item.published_raw.push_str(text);
            }
            "updated" if item.updated_raw.is_empty() => {
                item.updated_raw.push_str(text);
            }
            _ => {}
        },
        // Atom `<author><name>...</name></author>`
        [(_, parent), (_, child)] if parent == "author" && child == "name" => {
            if !item.source.is_empty() {
                item.source.push(' ');
            }
            item.source.push_str(text);
        }
        _ => {}
    }
}

fn decode_xml_text(e: &BytesText<'_>) -> String {
    if let Ok(unescaped) = e.unescape() {
        return unescaped.into_owned();
    }
    let raw = String::from_utf8_lossy(e.as_ref());
    decode_html_entities(&raw)
}

fn decode_html_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&i| i > 0 && i <= 10) {
            let entity = &after[..semi];
            if let Some(decoded) = resolve_html_entity(entity) {
                out.push_str(&decoded);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn resolve_html_entity(entity: &str) -> Option<String> {
    if let Some(num) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        let code = u32::from_str_radix(num, 16).ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    if let Some(num) = entity.strip_prefix('#') {
        let code = num.parse::<u32>().ok()?;
        return char::from_u32(code).map(|c| c.to_string());
    }
    let s = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" | "rsquo" | "lsquo" => "'",
        "rdquo" | "ldquo" => "\"",
        "nbsp" => " ",
        "mdash" => "—",
        "ndash" => "–",
        "reg" => "®",
        "trade" => "™",
        "copy" => "©",
        "hellip" => "...",
        _ => return None,
    };
    Some(s.to_string())
}

fn split_tag_name(raw: &[u8]) -> (Option<String>, String) {
    let s = std::str::from_utf8(raw).unwrap_or("");
    match s.split_once(':') {
        Some((p, l)) => (Some(p.to_ascii_lowercase()), l.to_ascii_lowercase()),
        None => (None, s.to_ascii_lowercase()),
    }
}

fn extract_attr(e: &quick_xml::events::BytesStart<'_>, attr_name: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref().eq_ignore_ascii_case(attr_name) {
            return attr.unescape_value().ok().map(|v| v.into_owned());
        }
    }
    None
}

fn detect_wire(source: &str, title: &str, description: &str, link: Option<&str>) -> Option<String> {
    let source_l = source.to_ascii_lowercase();
    for wire in PRESS_RELEASE_WIRES {
        if wire_matches(&source_l, wire) {
            return Some(canonical_wire_name(wire).to_string());
        }
    }
    let title_l = title.to_ascii_lowercase();
    let desc_l = description.to_ascii_lowercase();
    let link_l = link.unwrap_or("").to_ascii_lowercase();
    for wire in PRESS_RELEASE_WIRES {
        // Short acronym "rns" must only match with word boundaries in source/title/description
        // (never as a substring of "returns", "concerns", "warns", "earns", etc.).
        if wire_matches(&title_l, wire)
            || wire_matches(&desc_l, wire)
            || (*wire != "rns" && wire_matches(&link_l, wire))
        {
            return Some(canonical_wire_name(wire).to_string());
        }
    }
    None
}

fn wire_matches(haystack_lower: &str, wire: &str) -> bool {
    if wire.len() <= 4 && wire.chars().all(|c| c.is_ascii_alphanumeric()) {
        contains_word_bounded(haystack_lower, wire, false)
    } else {
        haystack_lower.contains(wire)
    }
}

fn canonical_wire_name(wire: &str) -> &'static str {
    match wire {
        "globenewswire" => "GlobeNewswire",
        "business wire" | "businesswire" => "Business Wire",
        "pr newswire" | "prnewswire" => "PR Newswire",
        "accesswire" => "Accesswire",
        "cision" => "Cision",
        "eqs news" => "EQS News",
        "rns" => "RNS",
        "newsfile" => "Newsfile",
        _ => "Newswire",
    }
}

/// Returns true if the headline or summary matches any configured material keyword.
/// If `keywords` is empty, all wire/IR press releases are considered material.
pub fn matches_material_keywords(title: &str, description: &str, keywords: &[String]) -> bool {
    let cleaned: Vec<String> = keywords
        .iter()
        .map(|k| k.trim().to_ascii_lowercase())
        .filter(|k| !k.is_empty())
        .collect();
    if cleaned.is_empty() {
        return true;
    }
    let title_l = title.to_ascii_lowercase();
    let desc_l = description.to_ascii_lowercase();
    cleaned
        .iter()
        .any(|kw| contains_keyword(&title_l, kw) || contains_keyword(&desc_l, kw))
}

fn contains_keyword(haystack_lower: &str, kw_lower: &str) -> bool {
    if kw_lower.chars().all(|c| c.is_ascii_alphanumeric()) {
        if kw_lower.len() <= 4 {
            // Short acronyms ("fda", "crl", "ind", "nda", "bla", "hold") require strict word boundaries.
            return contains_word_bounded(haystack_lower, kw_lower, false);
        }
        if kw_lower.len() <= 6 {
            // Short words like "trial"/"phase"/"pdufa" require word boundaries (allowing plural 's')
            // so "trial" matches "trials" without matching "industrial".
            return contains_word_bounded(haystack_lower, kw_lower, true);
        }
    }
    haystack_lower.contains(kw_lower)
}

fn contains_word_bounded(haystack_lower: &str, needle: &str, allow_plural_s: bool) -> bool {
    for (idx, _) in haystack_lower.match_indices(needle) {
        let before_ok = idx == 0
            || !haystack_lower[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if !before_ok {
            continue;
        }
        let after_idx = idx + needle.len();
        let after_rest = &haystack_lower[after_idx..];
        let after_ok = after_rest.is_empty()
            || !after_rest
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if after_ok {
            return true;
        }
        if allow_plural_s && let Some(after_s) = after_rest.strip_prefix('s') {
            let after_s_ok = after_s.is_empty()
                || !after_s
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
            if after_s_ok {
                return true;
            }
        }
    }
    false
}

fn parse_feed_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    // Common IR feed formats: naive ISO datetime, space-separated datetime, or date-only.
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S%.f",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(ndt.and_utc());
        }
    }
    if let Ok(nd) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        && let Some(ndt) = nd.and_hms_opt(0, 0, 0)
    {
        return Some(ndt.and_utc());
    }
    // Tolerate RFC 2822 with full weekday names ("Monday, 04 Dec 2026 12:00:00 GMT")
    if let Some((_, rest)) = trimmed.split_once(',') {
        let rest = rest.trim();
        for fmt in [
            "%d %b %Y %H:%M:%S %z",
            "%d %b %Y %H:%M:%S GMT",
            "%d %b %Y %H:%M:%S UTC",
        ] {
            if fmt.ends_with("%z") {
                if let Ok(dt) = DateTime::parse_from_str(rest, fmt) {
                    return Some(dt.with_timezone(&Utc));
                }
            } else if let Ok(ndt) = NaiveDateTime::parse_from_str(rest, fmt) {
                return Some(ndt.and_utc());
            }
        }
    }
    None
}

fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss_filters_non_wires_and_tags_material_keywords() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0"><channel>
            <item>
                <guid>pr-1</guid>
                <title>Viking Announces Positive Phase 2 Topline Data for VK2735</title>
                <link>https://finance.yahoo.com/news/viking-pr-1</link>
                <source>GlobeNewswire</source>
                <pubDate>Thu, 03 Dec 2026 12:00:00 +0000</pubDate>
            </item>
            <item>
                <guid>blog-1</guid>
                <title>3 Biotech Stocks to Buy Before FDA Approval</title>
                <link>https://finance.yahoo.com/news/motley-fool</link>
                <source>Motley Fool</source>
                <pubDate>Thu, 03 Dec 2026 11:00:00 +0000</pubDate>
            </item>
            <item>
                <guid>pr-2</guid>
                <title>Viking Appoints New VP of Investor Relations</title>
                <link>https://finance.yahoo.com/news/viking-pr-2</link>
                <source>Business Wire</source>
                <pubDate>Thu, 03 Dec 2026 10:00:00 +0000</pubDate>
            </item>
        </channel></rss>"#;

        let asset_id = AssetId::new();
        let keywords = vec![
            "FDA".into(),
            "Phase".into(),
            "topline".into(),
            "hold".into(),
        ];
        let items = parse_feed_items(xml, asset_id, false, "Yahoo RSS", &keywords, Utc::now());

        // Motley Fool commentary is filtered out; both official newswire PRs are kept.
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].guid, "pr-1");
        assert_eq!(items[0].source, "GlobeNewswire");
        assert!(items[0].is_material_pr);

        assert_eq!(items[1].guid, "pr-2");
        assert_eq!(items[1].source, "Business Wire");
        assert!(!items[1].is_material_pr);
    }

    #[test]
    fn direct_ir_atom_feed_keeps_all_items_and_uses_word_boundaries() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <feed xmlns="http://www.w3.org/2005/Atom">
            <entry>
                <id>ir-1</id>
                <title>Company Reports Shareholder Meeting Results</title>
                <link href="https://ir.example.com/pr/1" />
                <updated>2026-12-04T09:30:00Z</updated>
            </entry>
            <entry>
                <id>ir-2</id>
                <title>FDA Lifts Clinical Hold on Phase 1 Trial</title>
                <link href="https://ir.example.com/pr/2" />
                <updated>2026-12-04T10:30:00Z</updated>
            </entry>
        </feed>"#;

        let asset_id = AssetId::new();
        let keywords = vec!["FDA".into(), "hold".into()];
        let items = parse_feed_items(xml, asset_id, true, "Company IR", &keywords, Utc::now());

        assert_eq!(items.len(), 2);
        // "Shareholder" must NOT match short word "hold"
        assert!(!items[0].is_material_pr);
        assert_eq!(items[0].url.as_deref(), Some("https://ir.example.com/pr/1"));
        // "FDA" and "Hold" match with word boundaries
        assert!(items[1].is_material_pr);
    }

    #[test]
    fn parser_hardening_rns_entities_atom_links_media_xss_and_dates() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/"><channel>
            <item>
                <guid>blog-returns</guid>
                <title>Why This Biotech Stock Returns Concerns Investors</title>
                <link>https://example.com/blog</link>
                <source>Motley Fool</source>
                <pubDate>Thu, 03 Dec 2026 11:00:00 +0000</pubDate>
            </item>
            <item>
                <guid>pr-entities</guid>
                <title>Acme Reports R&amp;D Update &mdash; Phase 2 Trial</title>
                <link>javascript:alert(1)</link>
                <source>RNS</source>
                <media:content><media:title>Photo Caption</media:title></media:content>
                <pubDate>not-a-valid-date</pubDate>
            </item>
        </channel></rss>"#;

        let asset_id = AssetId::new();
        let keywords = vec!["trial".into()];
        let now = Utc::now();
        let items = parse_feed_items_checked(xml, asset_id, false, "Yahoo RSS", &keywords, now)
            .expect("valid RSS");

        // Blog with "returns"/"concerns" must NOT match "rns"; RNS item passes.
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].guid, "pr-entities");
        assert_eq!(items[0].source, "RNS");
        assert_eq!(items[0].title, "Acme Reports R&D Update — Phase 2 Trial");
        // javascript: link stripped
        assert_eq!(items[0].url, None);
        // Unparseable timestamp falls back to UNIX_EPOCH, NOT Utc::now()
        assert_eq!(items[0].published_at, DateTime::<Utc>::UNIX_EPOCH);
        assert!(items[0].is_material_pr);

        // "industrial" must NOT match "trial"
        assert!(!matches_material_keywords(
            "Industrial Supply Agreement",
            "",
            &keywords
        ));
        assert!(matches_material_keywords(
            "Two Pivotal Trials Initiated",
            "",
            &keywords
        ));

        // Atom `<author><name>`, `<link rel="alternate">`, and `<published>` over `<updated>`
        let atom = r#"<?xml version="1.0" encoding="UTF-8"?>
        <feed xmlns="http://www.w3.org/2005/Atom">
            <entry>
                <id>atom-1</id>
                <title>Direct IR Announcement</title>
                <author><name>GlobeNewswire</name></author>
                <link rel="self" href="https://ir.example.com/self" />
                <link rel="alternate" href="https://ir.example.com/article" />
                <updated>2026-12-04T10:00:00Z</updated>
                <published>2026-01-15T08:00:00Z</published>
            </entry>
        </feed>"#;
        let atom_items =
            parse_feed_items_checked(atom, asset_id, false, "Yahoo RSS", &[], now).expect("atom");
        assert_eq!(atom_items.len(), 1);
        assert_eq!(atom_items[0].source, "GlobeNewswire");
        assert_eq!(
            atom_items[0].url.as_deref(),
            Some("https://ir.example.com/article")
        );
        assert_eq!(
            atom_items[0].published_at.format("%Y-%m-%d").to_string(),
            "2026-01-15"
        );

        // Non-XML HTML page returns Err
        assert!(
            parse_feed_items_checked(
                "<html><body>Access Denied</body></html>",
                asset_id,
                true,
                "Company IR",
                &[],
                now
            )
            .is_err()
        );
    }
}
