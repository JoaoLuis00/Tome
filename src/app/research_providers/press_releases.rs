//! Free RSS press-release provider: wire-filtered Yahoo Finance ticker RSS
//! plus optional per-asset direct Company IR RSS/Atom feeds.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Utc};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::domain::alerts::PressRelease;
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
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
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
            let mut last_err: Option<ResearchDataError> = None;
            let mut succeeded_any = false;

            // 1. Direct Company IR RSS/Atom feed (if configured) — always official wire.
            if let Some(ref url) = ir_url {
                match self.fetch_feed_xml(url).await {
                    Ok(xml) => {
                        succeeded_any = true;
                        let parsed = parse_feed_items(&xml, asset_id, true, "Company IR", &kw, now);
                        for pr in parsed {
                            if seen_guids.insert(pr.guid.clone()) {
                                results.push(pr);
                            }
                        }
                    }
                    Err(e) => last_err = Some(e),
                }
            }

            // 2. Wire-filtered Yahoo Finance ticker RSS.
            let yahoo_url = format!(
                "https://feeds.finance.yahoo.com/rss/2.0/headline?s={}&region=US&lang=en-US",
                url_encode_query(&symbol)
            );
            match self.fetch_feed_xml(&yahoo_url).await {
                Ok(xml) => {
                    succeeded_any = true;
                    let parsed = parse_feed_items(&xml, asset_id, false, "Yahoo RSS", &kw, now);
                    for pr in parsed {
                        if seen_guids.insert(pr.guid.clone()) {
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

            if !succeeded_any && let Some(err) = last_err {
                return Err(err);
            }

            results.sort_by(|a, b| b.published_at.cmp(&a.published_at));
            Ok(results)
        })
    }
}

#[derive(Debug, Default)]
struct RawFeedItem {
    guid: String,
    title: String,
    link: Option<String>,
    description: String,
    source: String,
    published_raw: String,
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
    let raw_items = extract_raw_items(xml);
    let mut out = Vec::new();

    for item in raw_items {
        let title = collapse_whitespace(&item.title);
        if title.is_empty() {
            continue;
        }

        let detected_wire = detect_wire(
            &item.source,
            &title,
            &item.description,
            item.link.as_deref(),
        );
        if !is_direct_ir && detected_wire.is_none() {
            // Skip non-wire commentary / blog articles from Yahoo RSS.
            continue;
        }

        let source = if is_direct_ir {
            if !item.source.trim().is_empty() {
                item.source.trim().to_string()
            } else {
                default_source.to_string()
            }
        } else {
            detected_wire.unwrap_or_else(|| default_source.to_string())
        };

        let guid = if !item.guid.trim().is_empty() {
            item.guid.trim().to_string()
        } else if let Some(ref link) = item.link {
            link.trim().to_string()
        } else {
            format!("title:{}", title.to_ascii_lowercase())
        };

        let published_at = parse_feed_timestamp(&item.published_raw).unwrap_or(fetched_at);
        let is_material_pr = matches_material_keywords(&title, &item.description, keywords);

        out.push(PressRelease {
            asset_id,
            guid,
            source,
            title,
            url: item
                .link
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            published_at,
            is_material_pr,
            fetched_at,
        });
    }

    out
}

fn extract_raw_items(xml: &str) -> Vec<RawFeedItem> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut items = Vec::new();
    let mut current: Option<RawFeedItem> = None;
    let mut current_tag = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = local_tag_name(e.name().as_ref());
                if name == "item" || name == "entry" {
                    current = Some(RawFeedItem::default());
                    current_tag.clear();
                } else if let Some(ref mut item) = current {
                    if name == "link"
                        && let Some(href) = extract_attr(e, b"href")
                        && item.link.is_none()
                    {
                        item.link = Some(href);
                    }
                    current_tag = name;
                }
            }
            Ok(Event::Empty(ref e)) => {
                if let Some(ref mut item) = current {
                    let name = local_tag_name(e.name().as_ref());
                    if name == "link"
                        && let Some(href) = extract_attr(e, b"href")
                        && item.link.is_none()
                    {
                        item.link = Some(href);
                    }
                }
            }
            Ok(Event::Text(ref e)) => {
                if let Some(ref mut item) = current
                    && let Ok(text) = e.unescape()
                {
                    append_tag_text(item, &current_tag, text.as_ref());
                }
            }
            Ok(Event::CData(ref e)) => {
                if let Some(ref mut item) = current
                    && let Ok(text) = std::str::from_utf8(e.as_ref())
                {
                    append_tag_text(item, &current_tag, text);
                }
            }
            Ok(Event::End(ref e)) => {
                let name = local_tag_name(e.name().as_ref());
                if name == "item" || name == "entry" {
                    if let Some(item) = current.take() {
                        items.push(item);
                    }
                    current_tag.clear();
                } else if current_tag == name {
                    current_tag.clear();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    items
}

fn append_tag_text(item: &mut RawFeedItem, tag: &str, text: &str) {
    match tag {
        "guid" | "id" => item.guid.push_str(text),
        "title" => {
            if !item.title.is_empty() {
                item.title.push(' ');
            }
            item.title.push_str(text);
        }
        "link" => {
            if item.link.is_none() && !text.trim().is_empty() {
                item.link = Some(text.trim().to_string());
            }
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
        "pubdate" | "published" | "updated" | "date" => {
            if item.published_raw.is_empty() {
                item.published_raw.push_str(text);
            }
        }
        _ => {}
    }
}

fn local_tag_name(raw: &[u8]) -> String {
    let s = std::str::from_utf8(raw).unwrap_or("");
    let local = s.rsplit(':').next().unwrap_or(s);
    local.to_ascii_lowercase()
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
    let haystacks = [source, title, description, link.unwrap_or("")];
    for wire in PRESS_RELEASE_WIRES {
        for h in haystacks {
            if h.to_ascii_lowercase().contains(wire) {
                return Some(canonical_wire_name(wire).to_string());
            }
        }
    }
    None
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
    // Short acronyms (<= 4 chars, e.g. "fda", "crl", "ind", "nda", "bla", "hold")
    // require word boundaries to avoid matching words like "shoulder" or "standard".
    if kw_lower.len() <= 4 && kw_lower.chars().all(|c| c.is_ascii_alphanumeric()) {
        for (idx, _) in haystack_lower.match_indices(kw_lower) {
            let before_ok = idx == 0
                || !haystack_lower[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
            let after_idx = idx + kw_lower.len();
            let after_ok = after_idx >= haystack_lower.len()
                || !haystack_lower[after_idx..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
            if before_ok && after_ok {
                return true;
            }
        }
        false
    } else {
        haystack_lower.contains(kw_lower)
    }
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
}
