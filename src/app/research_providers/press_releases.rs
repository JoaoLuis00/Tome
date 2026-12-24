//! Free RSS press-release provider: optional per-asset direct Company IR RSS/Atom
//! feeds, wire-filtered Google News RSS (GlobeNewswire, Business Wire, PR Newswire,
//! Accesswire, Newsfile, Cision, EQS News), and legacy Yahoo Finance RSS fallback.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use quick_xml::Reader;
use quick_xml::events::{BytesText, Event};
use reqwest::StatusCode;
use tokio::sync::Mutex;

use crate::domain::alerts::{PressRelease, validate_http_url, validate_public_http_url};
use crate::domain::asset::Asset;
use crate::domain::discovery::DiscoveryPdufaEvent;
use crate::domain::market_calendar::DiscoveryConferenceEvent;
use crate::domain::research::DatePrecision;
use crate::ids::AssetId;
use crate::research_data::{BoxFuture, PressReleaseProvider, ResearchDataError};

const PROVIDER_KEY: &str = "rss";
const USER_AGENT: &str = "TomeResearchBot/1.0 (https://github.com/JoaoLuis00/Tome)";
const GOOGLE_NEWS_MIN_INTERVAL: Duration = Duration::from_millis(700);
const DEFAULT_RETRY_BACKOFF: Duration = Duration::from_millis(1500);
const MAX_RETRY_AFTER_SECS: u64 = 5;

/// Wire domains used for Google News RSS press-release queries.
const WIRE_SITE_FILTER: &str = "(site:globenewswire.com OR site:businesswire.com OR site:prnewswire.com OR site:accesswire.com OR site:newsfilecorp.com OR site:cision.com OR site:eqs-news.com)";

/// Recognized institutional press-release newswires for wire filtering.
const PRESS_RELEASE_WIRES: &[&str] = &[
    "globenewswire",
    "business wire",
    "businesswire",
    "pr newswire",
    "prnewswire",
    "accesswire",
    "cision",
    "eqs news",
    "eqs-news",
    "rns",
    "newsfilecorp",
    "newsfile",
];

#[derive(Debug, Clone)]
pub struct RssPressReleaseProvider {
    client: reqwest::Client,
    google_news_last_req: Arc<Mutex<Option<Instant>>>,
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
        Self {
            client,
            google_news_last_req: Arc::new(Mutex::new(None)),
        }
    }

    async fn pace_google_news(&self) {
        let mut guard = self.google_news_last_req.lock().await;
        if let Some(prev) = *guard {
            let elapsed = prev.elapsed();
            if elapsed < GOOGLE_NEWS_MIN_INTERVAL {
                tokio::time::sleep(GOOGLE_NEWS_MIN_INTERVAL - elapsed).await;
            }
        }
        *guard = Some(Instant::now());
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

    async fn fetch_google_news_xml(&self, url: &str) -> Result<String, ResearchDataError> {
        for attempt in 0..2 {
            self.pace_google_news().await;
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
            if status.is_success() {
                return resp
                    .text()
                    .await
                    .map_err(|e| ResearchDataError::FetchFailed {
                        provider: PROVIDER_KEY.into(),
                        reason: format!("failed reading response body from {url}: {e}"),
                    });
            }
            if attempt == 0
                && matches!(
                    status,
                    StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
                )
            {
                let wait = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .map(|secs| Duration::from_secs(secs.clamp(1, MAX_RETRY_AFTER_SECS)))
                    .unwrap_or(DEFAULT_RETRY_BACKOFF);
                tokio::time::sleep(wait).await;
                continue;
            }
            return Err(ResearchDataError::FetchFailed {
                provider: PROVIDER_KEY.into(),
                reason: format!("HTTP {status} from {url}"),
            });
        }
        Err(ResearchDataError::FetchFailed {
            provider: PROVIDER_KEY.into(),
            reason: format!("retry exhausted for {url}"),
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
        let ticker = asset.ticker().as_str().to_string();
        let company_name = asset.name().to_string();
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

            let mut push_unique = |parsed: Vec<PressRelease>| {
                for pr in parsed {
                    let title_key = normalize_title_key(&pr.title);
                    if seen_guids.insert(pr.guid.clone())
                        && (title_key.is_empty() || seen_titles.insert(title_key))
                    {
                        results.push(pr);
                    }
                }
            };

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
                                push_unique(parsed);
                            }
                            Err(e) => last_err = Some(e),
                        },
                        Err(e) => last_err = Some(e),
                    },
                }
            }

            // 2. Wire-filtered Google News RSS (primary automatic wire coverage).
            if let Some(gnews_url) = build_google_news_wire_url(&company_name, &ticker, &symbol) {
                match self.fetch_google_news_xml(&gnews_url).await {
                    Ok(xml) => match parse_google_news_wire_items(
                        &xml,
                        asset_id,
                        &company_name,
                        &ticker,
                        &kw,
                        now,
                    ) {
                        Ok(parsed) => {
                            succeeded_any = true;
                            push_unique(parsed);
                        }
                        Err(e) => {
                            if last_err.is_none() {
                                last_err = Some(e);
                            }
                        }
                    },
                    Err(e) => {
                        if last_err.is_none() {
                            last_err = Some(e);
                        }
                    }
                }
            }

            // 3. Wire-filtered Yahoo Finance ticker RSS (best-effort supplemental fallback).
            let yahoo_url = format!(
                "https://feeds.finance.yahoo.com/rss/2.0/headline?s={}&region=US&lang=en-US",
                url_encode_query(&symbol)
            );
            match self.fetch_feed_xml(&yahoo_url).await {
                Ok(xml) => {
                    match parse_feed_items_checked(&xml, asset_id, false, "Yahoo RSS", &kw, now) {
                        Ok(parsed) => {
                            succeeded_any = true;
                            push_unique(parsed);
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

    fn fetch_upcoming_pdufa_events<'a>(
        &'a self,
        today: NaiveDate,
    ) -> BoxFuture<'a, Result<Vec<DiscoveryPdufaEvent>, ResearchDataError>> {
        Box::pin(async move {
            let now = Utc::now();
            let queries = [
                format!(
                    "(\"PDUFA\" (\"target action date\" OR \"goal date\" OR \"action date\")) {WIRE_SITE_FILTER} when:1y"
                ),
                format!(
                    "(\"PDUFA\" (\"Priority Review\" OR \"NDA\" OR \"BLA\" OR \"sNDA\" OR \"sBLA\")) {WIRE_SITE_FILTER} when:180d"
                ),
            ];
            let mut by_key: std::collections::HashMap<String, DiscoveryPdufaEvent> =
                std::collections::HashMap::new();
            let mut last_err: Option<ResearchDataError> = None;
            let mut succeeded_any = false;

            for q in queries {
                let url = format!(
                    "https://news.google.com/rss/search?q={}&hl=en-US&gl=US&ceid=US:en",
                    url_encode_query(&q)
                );
                match self.fetch_google_news_xml(&url).await {
                    Ok(xml) => match parse_pdufa_wire_items(&xml, today, now) {
                        Ok(events) => {
                            succeeded_any = true;
                            for ev in events {
                                by_key.entry(ev.event_key.clone()).or_insert(ev);
                            }
                        }
                        Err(e) => {
                            if last_err.is_none() {
                                last_err = Some(e);
                            }
                        }
                    },
                    Err(e) => {
                        if last_err.is_none() {
                            last_err = Some(e);
                        }
                    }
                }
            }

            if !succeeded_any && let Some(err) = last_err {
                return Err(err);
            }

            let mut out: Vec<DiscoveryPdufaEvent> = by_key.into_values().collect();
            out.sort_by(|a, b| {
                a.pdufa_date
                    .cmp(&b.pdufa_date)
                    .then_with(|| a.company_name.cmp(&b.company_name))
            });
            Ok(out)
        })
    }

    fn fetch_upcoming_conference_events<'a>(
        &'a self,
        today: NaiveDate,
    ) -> BoxFuture<'a, Result<Vec<DiscoveryConferenceEvent>, ResearchDataError>> {
        Box::pin(async move {
            let now = Utc::now();
            let queries = [
                format!(
                    "((\"ASCO\" OR \"ESMO\" OR \"ASH\" OR \"AACR\" OR \"SITC\" OR \"SABCS\" OR \"EHA\" OR \"WCLC\") (\"to present\" OR \"oral presentation\" OR \"late-breaking\" OR \"poster presentation\" OR \"accepted for presentation\")) {WIRE_SITE_FILTER} when:180d"
                ),
                format!(
                    "((\"AAN\" OR \"ADA\" OR \"EASD\" OR \"AASLD\" OR \"EASL\" OR \"AHA\" OR \"ACC\" OR \"ESC\" OR \"AAD\" OR \"ACR\" OR \"DDW\" OR \"ECTRIMS\" OR \"ASGCT\") (\"to present\" OR \"oral presentation\" OR \"late-breaking\" OR \"poster presentation\" OR \"clinical data\")) {WIRE_SITE_FILTER} when:180d"
                ),
                format!(
                    "((\"J.P. Morgan Healthcare\" OR \"EULAR\" OR \"ARVO\" OR \"ATS\" OR \"ERS\" OR \"CTAD\" OR \"IDWeek\" OR \"CROI\") (\"to present\" OR \"oral presentation\" OR \"late-breaking\" OR \"presentation\")) {WIRE_SITE_FILTER} when:180d"
                ),
            ];
            let mut by_key: std::collections::HashMap<String, DiscoveryConferenceEvent> =
                std::collections::HashMap::new();
            let mut last_err: Option<ResearchDataError> = None;
            let mut succeeded_any = false;

            for q in queries {
                let url = format!(
                    "https://news.google.com/rss/search?q={}&hl=en-US&gl=US&ceid=US:en",
                    url_encode_query(&q)
                );
                match self.fetch_google_news_xml(&url).await {
                    Ok(xml) => match parse_conference_wire_items(&xml, today, now) {
                        Ok(events) => {
                            succeeded_any = true;
                            for ev in events {
                                by_key.entry(ev.event_key.clone()).or_insert(ev);
                            }
                        }
                        Err(e) => {
                            if last_err.is_none() {
                                last_err = Some(e);
                            }
                        }
                    },
                    Err(e) => {
                        if last_err.is_none() {
                            last_err = Some(e);
                        }
                    }
                }
            }

            if !succeeded_any && let Some(err) = last_err {
                return Err(err);
            }

            let mut out: Vec<DiscoveryConferenceEvent> = by_key.into_values().collect();
            out.sort_by(|a, b| {
                a.event_date
                    .cmp(&b.event_date)
                    .then_with(|| a.company_name.cmp(&b.company_name))
            });
            Ok(out)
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
    source_url: Option<String>,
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

#[derive(Debug, Clone, Copy)]
enum FeedMode<'a> {
    DirectIr,
    YahooWire,
    GoogleNewsWire {
        company_name: &'a str,
        ticker: &'a str,
    },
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
    let mode = if is_direct_ir {
        FeedMode::DirectIr
    } else {
        FeedMode::YahooWire
    };
    parse_feed_items_with_mode(xml, asset_id, mode, default_source, keywords, fetched_at)
}

/// Parse a wire-filtered Google News RSS search feed for a specific company/ticker,
/// stripping trailing publisher suffixes, dropping lawsuit solicitation spam and
/// unrelated-issuer earnings bleed-through, and tagging biotech materiality.
pub fn parse_google_news_wire_items(
    xml: &str,
    asset_id: AssetId,
    company_name: &str,
    ticker: &str,
    keywords: &[String],
    fetched_at: DateTime<Utc>,
) -> Result<Vec<PressRelease>, ResearchDataError> {
    parse_feed_items_with_mode(
        xml,
        asset_id,
        FeedMode::GoogleNewsWire {
            company_name,
            ticker,
        },
        "Newswire",
        keywords,
        fetched_at,
    )
}

/// Parse wire-filtered Google News RSS items for explicit upcoming FDA PDUFA
/// target action dates (`pdufa_date >= today`).
pub fn parse_pdufa_wire_items(
    xml: &str,
    today: NaiveDate,
    fetched_at: DateTime<Utc>,
) -> Result<Vec<DiscoveryPdufaEvent>, ResearchDataError> {
    let raw_items = extract_raw_items(xml)?;
    let mut out = Vec::new();
    let mut seen_keys = HashSet::new();

    for item in raw_items {
        let raw_title = collapse_whitespace(&item.title);
        if raw_title.is_empty() {
            continue;
        }
        let detected_wire = detect_wire_from_source(&item.source, item.source_url.as_deref());
        let Some(source) = detected_wire else {
            continue;
        };
        let title = strip_trailing_source_suffix(&raw_title, &item.source, Some(&source));
        if title.is_empty() || is_lawsuit_solicitation_spam(&title) {
            continue;
        }
        let Some(pdufa_date) = extract_upcoming_pdufa_date(&title, today) else {
            continue;
        };
        let Some(company_name) = extract_pdufa_company_name(&title) else {
            continue;
        };
        let ticker = extract_exchange_ticker(&title);
        let app_type = detect_fda_application_type(&title);
        let safe_link = item
            .resolved_link()
            .and_then(|raw| validate_http_url(raw).ok());
        let published_at = parse_feed_timestamp(&item.published_raw)
            .or_else(|| parse_feed_timestamp(&item.updated_raw))
            .unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
        let event_key = format!(
            "pdufa:{}:{}",
            normalize_title_key(&company_name),
            pdufa_date
        );
        if !seen_keys.insert(event_key.clone()) {
            continue;
        }

        out.push(DiscoveryPdufaEvent {
            event_key,
            company_name,
            ticker,
            drug_name: None,
            application_type: app_type.map(str::to_string),
            pdufa_date,
            headline: title,
            source,
            source_url: safe_link,
            published_at,
            fetched_at,
        });
    }

    Ok(out)
}

/// Extract an explicit upcoming calendar date (`Month DD, YYYY`) tied to a PDUFA /
/// target action date cue in a wire headline.
pub fn extract_upcoming_pdufa_date(title: &str, today: NaiveDate) -> Option<NaiveDate> {
    let lower = title.to_ascii_lowercase();
    let cue_pos = ["pdufa", "target action date", "action date", "goal date"]
        .iter()
        .filter_map(|cue| lower.find(cue))
        .min()?;

    let max_date = today + chrono::Duration::days(540);
    // Collect token byte offsets alongside slices so we can prefer dates right after the PDUFA cue.
    let mut token_spans: Vec<(usize, &str)> = Vec::new();
    let mut byte_idx = 0;
    for part in title.split_whitespace() {
        if let Some(rel) = title[byte_idx..].find(part) {
            let start = byte_idx + rel;
            token_spans.push((start, part));
            byte_idx = start + part.len();
        }
    }

    let mut after_cue: Option<NaiveDate> = None;
    let mut fallback: Option<NaiveDate> = None;

    for i in 0..token_spans.len().saturating_sub(2) {
        let (tok_pos, m_raw) = token_spans[i];
        let month_tok = m_raw
            .trim_matches(|c: char| !c.is_ascii_alphabetic())
            .to_ascii_lowercase();
        let Some(month) = parse_english_month(&month_tok) else {
            continue;
        };
        let day_tok = token_spans[i + 1]
            .1
            .trim_matches(|c: char| !c.is_ascii_digit());
        let year_tok = token_spans[i + 2]
            .1
            .trim_matches(|c: char| !c.is_ascii_digit());
        let (Ok(day), Ok(year)) = (day_tok.parse::<u32>(), year_tok.parse::<i32>()) else {
            continue;
        };
        if !(2020..=2040).contains(&year) {
            continue;
        }
        if let Some(d) = NaiveDate::from_ymd_opt(year, month, day)
            && d >= today
            && d <= max_date
        {
            if tok_pos >= cue_pos {
                if after_cue.is_none() {
                    after_cue = Some(d);
                }
            } else {
                fallback = Some(match fallback {
                    Some(prev) => prev.min(d),
                    None => d,
                });
            }
        }
    }
    after_cue.or(fallback)
}

fn parse_english_month(tok: &str) -> Option<u32> {
    match tok {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

fn detect_fda_application_type(title: &str) -> Option<&'static str> {
    let l = title.to_ascii_lowercase();
    if contains_word_bounded(&l, "sbla", false) || l.contains("supplemental biologics license") {
        return Some("sBLA");
    }
    if contains_word_bounded(&l, "snda", false) || l.contains("supplemental new drug") {
        return Some("sNDA");
    }
    if contains_word_bounded(&l, "bla", false) || l.contains("biologics license application") {
        return Some("BLA");
    }
    if contains_word_bounded(&l, "nda", false) || l.contains("new drug application") {
        return Some("NDA");
    }
    None
}

fn extract_pdufa_company_name(title: &str) -> Option<String> {
    // Pattern 1: "<Company> Announces/Receives/Reports/Submits/Secures/Obtains..."
    const ISSUER_VERBS: &[&str] = &[
        " announces ",
        " receives ",
        " reports ",
        " submits ",
        " secures ",
        " obtains ",
        " granted ",
        " provides ",
        " confirms ",
        " sets ",
        " updates ",
    ];
    let lower = title.to_ascii_lowercase();
    if let Some(pos) = ISSUER_VERBS.iter().filter_map(|v| lower.find(v)).min() {
        let stripped = strip_exchange_ticker_parenthetical(title[..pos].trim());
        let prefix = stripped
            .trim()
            .trim_matches(|c: char| matches!(c, ':' | '-' | ' '));
        if prefix.len() >= 3
            && prefix.len() <= 72
            && !prefix.to_ascii_lowercase().starts_with("fda")
        {
            return Some(prefix.to_string());
        }
    }

    // Pattern 2: "FDA Grants Priority Review to <Company>'s sNDA..."
    for marker in [" priority review to ", " review of ", " accepts "] {
        if let Some(idx) = lower.find(marker) {
            let after = title[idx + marker.len()..].trim();
            if let Some((possessive, _)) = after.split_once("'s").or_else(|| after.split_once("’s"))
            {
                let candidate = strip_exchange_ticker_parenthetical(possessive.trim());
                if candidate.len() >= 3 && candidate.len() <= 64 {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

/// Extract an explicit US exchange ticker parenthetical such as `(NASDAQ: VKTX)`
/// or `(NYSE: ABBV)` from a newswire headline.
pub fn extract_exchange_ticker(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'('
            && let Some(rel_close) = text[i + 1..].find(')')
        {
            let inner = text[i + 1..i + 1 + rel_close].trim();
            let lower = inner.to_ascii_lowercase();
            for prefix in [
                "nasdaq:",
                "nyse:",
                "nyse american:",
                "amex:",
                "tsx:",
                "nasdaq ",
                "nyse ",
            ] {
                if let Some(rest) = lower.strip_prefix(prefix) {
                    let sym = rest
                        .trim()
                        .split([',', ';', ' ', '/'])
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_uppercase();
                    if (1..=6).contains(&sym.len())
                        && sym.chars().all(|c| c.is_ascii_uppercase() || c == '.')
                        && sym.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    {
                        return Some(sym);
                    }
                }
            }
            i += rel_close + 2;
            continue;
        }
        i += 1;
    }
    None
}

fn strip_exchange_ticker_parenthetical(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(rel_open) = text[cursor..].find('(') {
        let open = cursor + rel_open;
        if let Some(rel_close) = text[open + 1..].find(')') {
            let close = open + 1 + rel_close;
            let inner = text[open + 1..close].to_ascii_lowercase();
            let is_exchange = inner.contains("nasdaq")
                || inner.contains("nyse")
                || inner.contains("amex")
                || inner.contains("tsx");
            if is_exchange {
                out.push_str(&text[cursor..open]);
                cursor = close + 1;
                continue;
            }
            out.push_str(&text[cursor..=close]);
            cursor = close + 1;
        } else {
            break;
        }
    }
    out.push_str(&text[cursor..]);
    collapse_whitespace(&out)
}

/// Recognized major medical & biotech conferences (ordered longest/most-specific first).
const MAJOR_MEDICAL_CONFERENCES: &[(&str, &str)] = &[
    ("asco gi", "ASCO GI"),
    ("asco gu", "ASCO GU"),
    ("gastrointestinal cancers symposium", "ASCO GI"),
    ("genitourinary cancers symposium", "ASCO GU"),
    ("esmo breast", "ESMO Breast"),
    ("esmo gi", "ESMO GI"),
    ("esmo immuno-oncology", "ESMO IO"),
    ("j.p. morgan healthcare", "JPM Healthcare"),
    ("jp morgan healthcare", "JPM Healthcare"),
    ("american society of clinical oncology", "ASCO"),
    ("european society for medical oncology", "ESMO"),
    ("american society of hematology", "ASH"),
    ("american association for cancer research", "AACR"),
    ("society for immunotherapy of cancer", "SITC"),
    ("san antonio breast cancer", "SABCS"),
    ("european hematology association", "EHA"),
    ("world conference on lung cancer", "WCLC"),
    ("american academy of neurology", "AAN"),
    ("american diabetes association", "ADA"),
    ("european association for the study of diabetes", "EASD"),
    ("european association for the study of the liver", "EASL"),
    (
        "american association for the study of liver diseases",
        "AASLD",
    ),
    ("american heart association", "AHA"),
    ("american college of cardiology", "ACC"),
    ("european society of cardiology", "ESC"),
    ("american academy of dermatology", "AAD"),
    ("american college of rheumatology", "ACR"),
    ("digestive disease week", "DDW"),
    ("american society of gene & cell therapy", "ASGCT"),
    ("american society of gene and cell therapy", "ASGCT"),
    ("american thoracic society", "ATS"),
    ("european respiratory society", "ERS"),
    ("asco", "ASCO"),
    ("esmo", "ESMO"),
    ("aacr", "AACR"),
    ("sitc", "SITC"),
    ("sabcs", "SABCS"),
    ("wclc", "WCLC"),
    ("easd", "EASD"),
    ("easl", "EASL"),
    ("aasld", "AASLD"),
    ("ectrims", "ECTRIMS"),
    ("asgct", "ASGCT"),
    ("eular", "EULAR"),
    ("arvo", "ARVO"),
    ("ctad", "CTAD"),
    ("idweek", "IDWeek"),
    ("croi", "CROI"),
    ("ash", "ASH"),
    ("eha", "EHA"),
    ("aan", "AAN"),
    ("ada", "ADA"),
    ("aha", "AHA"),
    ("acc", "ACC"),
    ("esc", "ESC"),
    ("aad", "AAD"),
    ("acr", "ACR"),
    ("ddw", "DDW"),
    ("ats", "ATS"),
    ("ers", "ERS"),
];

/// Typical calendar month for recurring flagship medical conferences when a wire
/// headline says e.g. `"at ASCO 2027"` without specifying a day.
fn conference_default_month(conf: &str) -> Option<u32> {
    match conf {
        "JPM Healthcare" | "ASCO GI" => Some(1),
        "ASCO GU" | "CROI" => Some(2),
        "AAD" | "ACC" => Some(3),
        "AACR" | "AAN" => Some(4),
        "ASGCT" | "DDW" | "ATS" | "ARVO" | "ESMO Breast" => Some(5),
        "ASCO" | "EHA" | "ADA" | "EASL" | "EULAR" => Some(6),
        "ESMO GI" => Some(7),
        "ESC" => Some(8),
        "ESMO" | "WCLC" | "EASD" | "ERS" | "ECTRIMS" => Some(9),
        "IDWeek" | "CTAD" => Some(10),
        "SITC" | "AHA" | "ACR" | "AASLD" => Some(11),
        "ASH" | "SABCS" | "ESMO IO" => Some(12),
        _ => None,
    }
}

/// Detect a recognized major medical conference name from a wire headline.
pub fn detect_medical_conference(title: &str) -> Option<&'static str> {
    let lower = title.to_ascii_lowercase();
    for &(needle, canonical) in MAJOR_MEDICAL_CONFERENCES {
        let is_short = needle.len() <= 5 && !needle.contains(' ');
        if is_short {
            if contains_word_bounded(&lower, needle, true) {
                return Some(canonical);
            }
        } else if lower.contains(needle) {
            return Some(canonical);
        }
    }
    None
}

fn detect_conference_presentation_type(title: &str) -> Option<&'static str> {
    let l = title.to_ascii_lowercase();
    if l.contains("late-breaking")
        || l.contains("late breaking")
        || contains_word_bounded(&l, "lba", false)
    {
        if l.contains("oral") {
            return Some("Late-Breaking Oral");
        }
        return Some("Late-Breaking");
    }
    if l.contains("plenary") {
        return Some("Plenary");
    }
    if l.contains("mini-oral") || l.contains("mini oral") {
        return Some("Mini-Oral");
    }
    if l.contains("oral presentation")
        || l.contains("oral session")
        || l.contains("oral abstract")
        || l.contains("proffered paper")
    {
        return Some("Oral Presentation");
    }
    if l.contains("poster") {
        return Some("Poster");
    }
    if l.contains("symposium") {
        return Some("Symposium");
    }
    if l.contains("abstract") {
        return Some("Abstract");
    }
    None
}

fn has_conference_presentation_cue(title: &str) -> bool {
    let l = title.to_ascii_lowercase();
    [
        "to present",
        "will present",
        "scheduled to present",
        "announces presentation",
        "announces oral",
        "announces poster",
        "announces late-breaking",
        "announces data presentation",
        "accepted for presentation",
        "oral presentation",
        "poster presentation",
        "late-breaking",
        "abstract accepted",
        "abstracts accepted",
        "clinical data at",
        "data at ",
        "presentations at ",
        "presentation at ",
    ]
    .iter()
    .any(|cue| l.contains(cue))
}

fn extract_conference_company_name(title: &str) -> Option<String> {
    if let Some(name) = extract_pdufa_company_name(title) {
        return Some(name);
    }
    const EXTRA_VERBS: &[&str] = &[
        " to present ",
        " will present ",
        " presents ",
        " selected for ",
        " highlights ",
        " unveils ",
        " showcases ",
    ];
    let lower = title.to_ascii_lowercase();
    if let Some(pos) = EXTRA_VERBS.iter().filter_map(|v| lower.find(v)).min() {
        let stripped = strip_exchange_ticker_parenthetical(title[..pos].trim());
        let prefix = stripped
            .trim()
            .trim_matches(|c: char| matches!(c, ':' | '-' | ' '));
        if prefix.len() >= 3 && prefix.len() <= 72 {
            return Some(prefix.to_string());
        }
    }
    None
}

fn last_day_of_month(year: i32, month: u32) -> Option<NaiveDate> {
    let (next_y, next_m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_y, next_m, 1)?.pred_opt()
}

fn short_month_name(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "?",
    }
}

/// Extract an upcoming conference presentation date (`Exact` or `Month` window)
/// from a wire headline. Supports `"May 30, 2027"`, `"January 23-25, 2027"`,
/// `"June 2027"`, or `"ASCO 2027"` (mapped to the conference's flagship month).
pub fn extract_upcoming_conference_date(
    title: &str,
    conference_name: &str,
    today: NaiveDate,
) -> Option<(NaiveDate, DatePrecision, String)> {
    let max_date = today + chrono::Duration::days(540);
    let tokens: Vec<&str> = title.split_whitespace().collect();

    // 1. Exact calendar date: "Month DD, YYYY" or "Month DD-DD, YYYY"
    for i in 0..tokens.len().saturating_sub(2) {
        let month_tok = tokens[i]
            .trim_matches(|c: char| !c.is_ascii_alphabetic())
            .to_ascii_lowercase();
        let Some(month) = parse_english_month(&month_tok) else {
            continue;
        };
        let raw_day =
            tokens[i + 1].trim_matches(|c: char| !c.is_ascii_digit() && c != '-' && c != '–');
        let first_day_str = raw_day
            .split(['-', '–'])
            .next()
            .unwrap_or("")
            .trim_matches(|c: char| !c.is_ascii_digit());
        let year_tok = tokens[i + 2].trim_matches(|c: char| !c.is_ascii_digit());
        if let (Ok(day), Ok(year)) = (first_day_str.parse::<u32>(), year_tok.parse::<i32>())
            && (2020..=2040).contains(&year)
            && let Some(d) = NaiveDate::from_ymd_opt(year, month, day)
            && d >= today
            && d <= max_date
        {
            return Some((d, DatePrecision::Exact, d.to_string()));
        }
    }

    // 2. Explicit "Month YYYY" (e.g., "in June 2027")
    for i in 0..tokens.len().saturating_sub(1) {
        let month_tok = tokens[i]
            .trim_matches(|c: char| !c.is_ascii_alphabetic())
            .to_ascii_lowercase();
        let Some(month) = parse_english_month(&month_tok) else {
            continue;
        };
        let year_tok = tokens[i + 1].trim_matches(|c: char| !c.is_ascii_digit());
        if let Ok(year) = year_tok.parse::<i32>()
            && (2020..=2040).contains(&year)
            && let Some(end_of_month) = last_day_of_month(year, month)
            && end_of_month >= today
            && end_of_month <= max_date
        {
            let label = format!("{} {year}", short_month_name(month));
            return Some((end_of_month, DatePrecision::Month, label));
        }
    }

    // 3. Conference + 4-digit year (e.g., "ASCO 2027" or "2027 ESMO Congress")
    if let Some(month) = conference_default_month(conference_name) {
        for tok in &tokens {
            let digits = tok.trim_matches(|c: char| !c.is_ascii_digit());
            if digits.len() == 4
                && let Ok(year) = digits.parse::<i32>()
                && (2024..=2040).contains(&year)
                && let Some(end_of_month) = last_day_of_month(year, month)
                && end_of_month >= today
                && end_of_month <= max_date
            {
                let label = format!("{} {year}", short_month_name(month));
                return Some((end_of_month, DatePrecision::Month, label));
            }
        }
    }

    None
}

/// Parse wire-filtered Google News RSS items for upcoming major medical conference
/// presentations (`event_date >= today`).
pub fn parse_conference_wire_items(
    xml: &str,
    today: NaiveDate,
    fetched_at: DateTime<Utc>,
) -> Result<Vec<DiscoveryConferenceEvent>, ResearchDataError> {
    let raw_items = extract_raw_items(xml)?;
    let mut out = Vec::new();
    let mut seen_keys = HashSet::new();

    for item in raw_items {
        let raw_title = collapse_whitespace(&item.title);
        if raw_title.is_empty() {
            continue;
        }
        let Some(source) = detect_wire_from_source(&item.source, item.source_url.as_deref()) else {
            continue;
        };
        let title = strip_trailing_source_suffix(&raw_title, &item.source, Some(&source));
        if title.is_empty() || is_lawsuit_solicitation_spam(&title) {
            continue;
        }
        let Some(conference_name) = detect_medical_conference(&title) else {
            continue;
        };
        if !has_conference_presentation_cue(&title) {
            continue;
        }
        let Some((event_date, date_precision, date_label)) =
            extract_upcoming_conference_date(&title, conference_name, today)
        else {
            continue;
        };
        let Some(company_name) = extract_conference_company_name(&title) else {
            continue;
        };
        let ticker = extract_exchange_ticker(&title);
        let presentation_type = detect_conference_presentation_type(&title).map(str::to_string);
        let safe_link = item
            .resolved_link()
            .and_then(|raw| validate_http_url(raw).ok());
        let published_at = parse_feed_timestamp(&item.published_raw)
            .or_else(|| parse_feed_timestamp(&item.updated_raw))
            .unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
        let event_key = format!(
            "conf:{}:{}:{}",
            normalize_title_key(&company_name),
            normalize_title_key(conference_name),
            event_date
        );
        if !seen_keys.insert(event_key.clone()) {
            continue;
        }

        out.push(DiscoveryConferenceEvent {
            event_key,
            company_name,
            ticker,
            conference_name: conference_name.to_string(),
            presentation_type,
            drug_name: None,
            event_date,
            date_precision,
            date_label,
            headline: title,
            source,
            source_url: safe_link,
            published_at,
            fetched_at,
        });
    }

    Ok(out)
}

fn parse_feed_items_with_mode(
    xml: &str,
    asset_id: AssetId,
    mode: FeedMode<'_>,
    default_source: &str,
    keywords: &[String],
    fetched_at: DateTime<Utc>,
) -> Result<Vec<PressRelease>, ResearchDataError> {
    let raw_items = extract_raw_items(xml)?;
    let mut out = Vec::new();

    for item in raw_items {
        let raw_title = collapse_whitespace(&item.title);
        if raw_title.is_empty() {
            continue;
        }

        let safe_link = item
            .resolved_link()
            .and_then(|raw| validate_http_url(raw).ok());

        let detected_wire = if matches!(mode, FeedMode::GoogleNewsWire { .. }) {
            detect_wire_from_source(&item.source, item.source_url.as_deref())
        } else {
            detect_wire(
                &item.source,
                item.source_url.as_deref(),
                &raw_title,
                &item.description,
                safe_link.as_deref(),
            )
        };

        let trimmed_source = collapse_whitespace(&item.source);
        let source = match mode {
            FeedMode::DirectIr => {
                if !trimmed_source.is_empty() {
                    trimmed_source.clone()
                } else {
                    default_source.to_string()
                }
            }
            FeedMode::YahooWire => {
                let Some(wire) = detected_wire.clone() else {
                    // Skip non-wire commentary / blog articles from Yahoo RSS.
                    continue;
                };
                wire
            }
            FeedMode::GoogleNewsWire { company_name, .. } => {
                if let Some(wire) = detected_wire.clone() {
                    wire
                } else if is_company_ir_source(
                    &trimmed_source,
                    item.source_url.as_deref(),
                    company_name,
                ) {
                    trimmed_source.clone()
                } else {
                    continue;
                }
            }
        };

        let title = if matches!(mode, FeedMode::GoogleNewsWire { .. }) {
            strip_trailing_source_suffix(&raw_title, &trimmed_source, detected_wire.as_deref())
        } else {
            raw_title
        };
        if title.is_empty() {
            continue;
        }

        if !matches!(mode, FeedMode::DirectIr) && is_lawsuit_solicitation_spam(&title) {
            continue;
        }

        if let FeedMode::GoogleNewsWire {
            company_name,
            ticker,
        } = mode
            && !is_relevant_to_company(
                &title,
                &trimmed_source,
                item.source_url.as_deref(),
                company_name,
                ticker,
            )
        {
            continue;
        }

        let guid = if !item.guid.trim().is_empty() {
            item.guid.trim().to_string()
        } else if let Some(ref link) = safe_link {
            link.clone()
        } else {
            format!("title:{}", normalize_title_key(&title))
        };

        // Prefer explicit publication timestamp over `<updated>`, and avoid stamping
        // unparseable timestamps as `fetched_at` (which would falsely fire breaking alerts).
        let published_at = parse_feed_timestamp(&item.published_raw)
            .or_else(|| parse_feed_timestamp(&item.updated_raw))
            .unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
        let match_desc = if matches!(mode, FeedMode::GoogleNewsWire { .. }) {
            // Google News `<description>` only echoes the anchor link + publisher name.
            ""
        } else {
            &item.description
        };
        let is_material_pr = matches_material_keywords(&title, match_desc, keywords);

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
                    } else if tag_stack.is_empty()
                        && local == "source"
                        && item.source_url.is_none()
                        && let Some(url) = extract_attr(e, b"url")
                    {
                        let trimmed = url.trim();
                        if !trimmed.is_empty() {
                            item.source_url = Some(trimmed.to_string());
                        }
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

fn detect_wire_from_source(source: &str, source_url: Option<&str>) -> Option<String> {
    let source_l = source.to_ascii_lowercase();
    let source_url_l = source_url.unwrap_or("").to_ascii_lowercase();
    for wire in PRESS_RELEASE_WIRES {
        if wire_matches(&source_l, wire) || (*wire != "rns" && wire_matches(&source_url_l, wire)) {
            return Some(canonical_wire_name(wire).to_string());
        }
    }
    None
}

fn detect_wire(
    source: &str,
    source_url: Option<&str>,
    title: &str,
    description: &str,
    link: Option<&str>,
) -> Option<String> {
    if let Some(wire) = detect_wire_from_source(source, source_url) {
        return Some(wire);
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
        "eqs news" | "eqs-news" => "EQS News",
        "rns" => "RNS",
        "newsfile" | "newsfilecorp" => "Newsfile",
        _ => "Newswire",
    }
}

/// Normalize a press-release headline for cross-source deduplication (lowercase,
/// alphanumeric words only, collapsed spaces).
pub(crate) fn normalize_title_key(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut last_was_space = true;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            last_was_space = false;
        } else if !last_was_space {
            out.push(' ');
            last_was_space = true;
        }
    }
    out.trim().to_string()
}

/// Strip trailing corporate suffixes (Inc., Corp., PLC, N.V., SE, Ltd., etc.)
/// and parenthetical share-class qualifiers (`(ADR)`, `(Class A)`) so wire search
/// queries match natural press-release company names.
pub fn clean_company_name(raw_name: &str) -> String {
    const SUFFIXES: &[&str] = &[
        "incorporated",
        "corporation",
        "limited",
        "holdings",
        "holding",
        "company",
        "group",
        "corp",
        "gmbh",
        "inc",
        "ltd",
        "plc",
        "llc",
        "n.v",
        "s.a",
        "a/s",
        "l.p",
        "nv",
        "sa",
        "ab",
        "ag",
        "se",
        "lp",
        "co",
    ];
    let mut sanitized: String = raw_name
        .chars()
        .map(|c| if c == '"' { ' ' } else { c })
        .collect();
    // Strip trailing parenthetical qualifiers like "(ADR)", "(ADS)", "(Class A)".
    loop {
        let trimmed = sanitized.trim_end();
        if let Some(without_close) = trimmed.strip_suffix(')')
            && let Some(open_idx) = without_close.rfind('(')
        {
            let prefix = without_close[..open_idx].trim_end();
            if prefix.len() >= 2 {
                sanitized = prefix.to_string();
                continue;
            }
        }
        break;
    }
    let mut tokens: Vec<&str> = sanitized.split_whitespace().collect();
    while tokens.len() >= 2 {
        let last_norm = tokens
            .last()
            .copied()
            .unwrap_or("")
            .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':'))
            .to_ascii_lowercase();
        let prev_norm = tokens[tokens.len() - 2]
            .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':'))
            .to_ascii_lowercase();
        // Preserve names like "Eli Lilly and Company".
        if matches!(prev_norm.as_str(), "and" | "&" | "of" | "the") {
            break;
        }
        if SUFFIXES.contains(&last_norm.as_str()) {
            tokens.pop();
        } else {
            break;
        }
    }
    tokens
        .join(" ")
        .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '-' | ' '))
        .to_string()
}

/// Build the Google News RSS search URL scoped to institutional press-release wires.
pub fn build_google_news_wire_url(
    company_name: &str,
    ticker: &str,
    yahoo_symbol: &str,
) -> Option<String> {
    let base_ticker = ticker
        .split('.')
        .next()
        .unwrap_or(ticker)
        .trim()
        .to_ascii_uppercase();
    let cleaned = clean_company_name(company_name);
    let use_company_name = cleaned.len() >= 3
        && !cleaned.eq_ignore_ascii_case(ticker.trim())
        && !cleaned.eq_ignore_ascii_case(yahoo_symbol.trim())
        && !cleaned.eq_ignore_ascii_case(&base_ticker);
    let has_non_us_suffix = ticker.contains('.') || yahoo_symbol.contains('.');

    let query = if use_company_name {
        format!("\"{cleaned}\" {WIRE_SITE_FILTER} when:1y")
    } else if !base_ticker.is_empty() {
        if has_non_us_suffix {
            format!("\"{base_ticker}\" {WIRE_SITE_FILTER} when:1y")
        } else {
            format!("\"{base_ticker}\" (NASDAQ OR NYSE OR AMEX) {WIRE_SITE_FILTER} when:1y")
        }
    } else {
        return None;
    };

    Some(format!(
        "https://news.google.com/rss/search?q={}&hl=en-US&gl=US&ceid=US:en",
        url_encode_query(&query)
    ))
}

fn strip_trailing_source_suffix(
    title: &str,
    raw_source: &str,
    detected_wire: Option<&str>,
) -> String {
    let Some((head, tail)) = title.rsplit_once(" - ") else {
        return title.to_string();
    };
    let head = head.trim();
    let tail_l = tail.trim().to_ascii_lowercase();
    if head.is_empty() || tail_l.is_empty() {
        return title.to_string();
    }
    let matches_raw_source =
        !raw_source.is_empty() && tail_l == raw_source.trim().to_ascii_lowercase();
    let matches_wire = detected_wire.is_some_and(|w| tail_l == w.to_ascii_lowercase())
        || PRESS_RELEASE_WIRES
            .iter()
            .any(|w| *w != "rns" && tail_l == *w);
    if matches_raw_source || matches_wire {
        head.to_string()
    } else {
        title.to_string()
    }
}

fn is_company_ir_source(source: &str, source_url: Option<&str>, company_name: &str) -> bool {
    let source_l = source.to_ascii_lowercase();
    let url_l = source_url.unwrap_or("").to_ascii_lowercase();
    let looks_like_ir = source_l.contains("investor")
        || source_l.contains("newsroom")
        || url_l.contains("://ir.")
        || url_l.contains("investors.")
        || url_l.contains("investor.");
    if !looks_like_ir {
        return false;
    }
    let cleaned = clean_company_name(company_name).to_ascii_lowercase();
    let cleaned_compact: String = cleaned
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if cleaned.len() >= 3
        && (source_l.contains(&cleaned)
            || (cleaned_compact.len() >= 4 && url_l.contains(&cleaned_compact)))
    {
        return true;
    }
    if let Some(stem) = distinctive_company_stem(company_name) {
        return contains_word_bounded(&source_l, &stem, false) || url_l.contains(&stem);
    }
    false
}

/// Returns a distinctive single-word stem for multi-word biotech names like
/// `"Viking Therapeutics"` -> `Some("viking")` or `"Eli Lilly and Company"` -> `Some("lilly")`,
/// returning `None` when every token is generic (e.g. `"Structure Therapeutics"`).
fn distinctive_company_stem(company_name: &str) -> Option<String> {
    const GENERIC_WORDS: &[&str] = &[
        "advanced",
        "american",
        "apex",
        "applied",
        "arc",
        "atlas",
        "bio",
        "biopharma",
        "biosciences",
        "biotech",
        "biotechnology",
        "biotherapeutics",
        "bridge",
        "capital",
        "clinical",
        "company",
        "compass",
        "diagnostics",
        "first",
        "frontier",
        "general",
        "genetics",
        "genomics",
        "global",
        "group",
        "health",
        "healthcare",
        "holdings",
        "horizon",
        "international",
        "laboratories",
        "life",
        "medical",
        "medicines",
        "national",
        "new",
        "next",
        "north",
        "oncology",
        "pacific",
        "partners",
        "pharma",
        "pharmaceutical",
        "pharmaceuticals",
        "pioneer",
        "precision",
        "prime",
        "research",
        "science",
        "sciences",
        "solid",
        "solutions",
        "structure",
        "summit",
        "systems",
        "technologies",
        "technology",
        "therapeutics",
        "united",
        "universal",
        "ventures",
        "wave",
    ];
    let cleaned = clean_company_name(company_name);
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    for word in words {
        let token = word
            .trim_matches(|c: char| !c.is_ascii_alphanumeric())
            .to_ascii_lowercase();
        if token.len() >= 5 && !GENERIC_WORDS.contains(&token.as_str()) {
            return Some(token);
        }
    }
    None
}

/// Drop shareholder class-action / securities-litigation solicitation PRs issued
/// by plaintiff law firms across commercial newswires.
pub fn is_lawsuit_solicitation_spam(title: &str) -> bool {
    let t = title.to_ascii_lowercase();

    const EXPLICIT_PHRASES: &[&str] = &[
        "lead plaintiff",
        "securities fraud lawsuit",
        "securities fraud class action",
        "securities class action",
        "shareholder class action",
        "class action lawsuit",
        "class action against",
        "class action filed",
        "opportunity to lead",
        "reminds investors of",
        "encourages investors",
        "urges investors",
        "alerts investors",
        "recovery of losses",
        "contact the firm",
        "breaches of fiduciary",
    ];
    if EXPLICIT_PHRASES.iter().any(|p| t.contains(p)) {
        return true;
    }

    const PLAINTIFF_FIRMS: &[&str] = &[
        "halper sadeh",
        "pomerantz law",
        "pomerantz llp",
        "rosen law firm",
        "kaplan fox",
        "levi & korsinsky",
        "bronstein, gewirtz",
        "glancy prongay",
        "kahn swick",
        "schall law",
        "faruqi & faruqi",
        "portnoy law",
        "hagens berman",
        "gross law firm",
        "djs law group",
        "kirby mcinerney",
        "law offices of frank r. cruz",
        "law offices of howard g. smith",
        "law offices of vincent wong",
        "robbins geller",
        "robbins llp",
        "berger montague",
        "bleichmar fonti",
        "kessler topaz",
        "bragar eagel",
        "bernstein liebhard",
        "block & leviton",
        "wolf haldenstein",
        "gainey mckenna",
        "holzer & holzer",
        "weiss law",
        "rigrodsky law",
        "brodsky & smith",
        "monteverde & associates",
        "lifshitz law",
        "moore kuehn",
        "grabar law",
    ];
    if PLAINTIFF_FIRMS.iter().any(|f| t.contains(f)) {
        return true;
    }

    let has_alert_tag = [
        "shareholder alert",
        "investor alert",
        "stock alert",
        "deadline alert",
        "litigation alert",
        "equity alert",
        "investigation alert",
    ]
    .iter()
    .any(|a| t.contains(a));
    let has_solicitation_cue = [
        "law firm",
        "law offices",
        "investigates",
        "investigation",
        "class action",
        "shareholders",
        "investors",
        "losses",
    ]
    .iter()
    .any(|c| t.contains(c))
        || contains_word_bounded(&t, "llp", false);
    if has_alert_tag && has_solicitation_cue {
        return true;
    }

    let has_law_firm = t.contains("law firm")
        || t.contains("law offices")
        || contains_word_bounded(&t, "llp", false);
    has_law_firm
        && (t.contains("investigates")
            || t.contains("announces investigation")
            || t.contains("files lawsuit")
            || t.contains("alerts "))
}

/// Filter out unrelated-issuer corporate releases and market-research SEO reports
/// while keeping both company-named PRs and drug-/conference-led clinical headlines.
fn is_relevant_to_company(
    title: &str,
    source: &str,
    source_url: Option<&str>,
    company_name: &str,
    ticker: &str,
) -> bool {
    let t = title.to_ascii_lowercase();
    let cleaned = clean_company_name(company_name).to_ascii_lowercase();
    let base_ticker = ticker
        .split('.')
        .next()
        .unwrap_or(ticker)
        .trim()
        .to_ascii_lowercase();

    let matches_cleaned_name = !cleaned.is_empty()
        && cleaned.len() >= 3
        && if cleaned.len() <= 5 {
            contains_word_bounded(&t, &cleaned, false)
        } else {
            t.contains(&cleaned)
        };

    let mentions_company = matches_cleaned_name
        || distinctive_company_stem(company_name)
            .is_some_and(|stem| contains_word_bounded(&t, &stem, false))
        || (!base_ticker.is_empty()
            && if base_ticker.len() >= 4 {
                contains_word_bounded(&t, &base_ticker, false)
            } else {
                t.contains(&format!("nasdaq: {base_ticker}"))
                    || t.contains(&format!("nasdaq:{base_ticker}"))
                    || t.contains(&format!("nyse: {base_ticker}"))
                    || t.contains(&format!("nyse:{base_ticker}"))
                    || t.contains(&format!("amex: {base_ticker}"))
                    || t.contains(&format!("${base_ticker}"))
            })
        || is_company_ir_source(source, source_url, company_name);

    if mentions_company {
        return true;
    }

    // Drop market-research SEO reports that list dozens of public companies in the body.
    const MARKET_REPORT_SPAM: &[&str] = &[
        "market size",
        "market report",
        "market forecast",
        "market analysis",
        "market share",
        "market growth",
        "researchandmarkets",
        "marketresearch",
        "precedence research",
        "grand view research",
        "fortune business insights",
        "mordor intelligence",
        "cagr of",
    ];
    if MARKET_REPORT_SPAM.iter().any(|p| t.contains(p)) {
        return false;
    }

    // Drop routine corporate releases clearly issued by a *different* company
    // (e.g. "Schrödinger Reports Third Quarter 2026 Financial Results" matching a
    // partner mentioned in the body), while preserving drug-/conference-led headlines
    // like "Late-Breaking Cretostimogene Data at SUO Annual Meeting".
    const OTHER_ISSUER_VERBS: &[&str] = &[
        " reports ",
        " announces ",
        " prices ",
        " closes ",
        " appoints ",
        " names ",
        " declares ",
        " schedules ",
        " to host ",
        " to report ",
        " to participate ",
        " to present ",
    ];
    !OTHER_ISSUER_VERBS.iter().any(|v| t.contains(v))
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

    #[test]
    fn google_news_wire_parser_handles_conferences_fda_designations_spam_and_bleedthrough() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0"><channel>
            <item>
                <guid isPermaLink="false">gnews-1</guid>
                <title>Late-Breaking Cretostimogene Data at ASCO GI Reinforces Clinical Benefit - GlobeNewswire</title>
                <link>https://news.google.com/rss/articles/abc1</link>
                <pubDate>Fri, 04 Dec 2026 08:00:00 GMT</pubDate>
                <description>&lt;a href="https://news.google.com/rss/articles/abc1"&gt;Late-Breaking...&lt;/a&gt; GlobeNewswire</description>
                <source url="https://www.globenewswire.com">GlobeNewswire</source>
            </item>
            <item>
                <guid isPermaLink="false">gnews-2</guid>
                <title>CG Oncology Receives FDA Fast Track and Orphan Drug Designations - Business Wire</title>
                <link>https://news.google.com/rss/articles/abc2</link>
                <pubDate>Thu, 03 Dec 2026 12:00:00 GMT</pubDate>
                <source url="https://www.businesswire.com">Business Wire</source>
            </item>
            <item>
                <guid isPermaLink="false">gnews-3</guid>
                <title>CGON Stock Alert: Halper Sadeh LLC Investigates CG Oncology, Inc. for Potential Breaches - Business Wire</title>
                <link>https://news.google.com/rss/articles/abc3</link>
                <pubDate>Wed, 02 Dec 2026 12:00:00 GMT</pubDate>
                <source url="https://www.businesswire.com">Business Wire</source>
            </item>
            <item>
                <guid isPermaLink="false">gnews-4</guid>
                <title>Schrodinger Reports Third Quarter 2026 Financial Results - Business Wire</title>
                <link>https://news.google.com/rss/articles/abc4</link>
                <pubDate>Tue, 01 Dec 2026 12:00:00 GMT</pubDate>
                <source url="https://www.businesswire.com">Business Wire</source>
            </item>
            <item>
                <guid isPermaLink="false">gnews-5</guid>
                <title>Global Bladder Cancer Drugs Market Size to Reach $18 Billion by 2032 - GlobeNewswire</title>
                <link>https://news.google.com/rss/articles/abc5</link>
                <pubDate>Mon, 30 Nov 2026 12:00:00 GMT</pubDate>
                <source url="https://www.globenewswire.com">GlobeNewswire</source>
            </item>
            <item>
                <guid isPermaLink="false">gnews-6</guid>
                <title>CG Oncology to Present Interim Poster Update at ESMO Congress - CG Oncology Investors</title>
                <link>https://news.google.com/rss/articles/abc6</link>
                <pubDate>Sun, 29 Nov 2026 12:00:00 GMT</pubDate>
                <source url="https://investors.cgoncology.com">CG Oncology Investors</source>
            </item>
            <item>
                <guid isPermaLink="false">gnews-7</guid>
                <title>CG Oncology Announces Patent Litigation Settlement with Rival - PR Newswire</title>
                <link>https://news.google.com/rss/articles/abc7</link>
                <pubDate>Sat, 28 Nov 2026 12:00:00 GMT</pubDate>
                <source url="https://www.prnewswire.com">PR Newswire</source>
            </item>
            <item>
                <guid isPermaLink="false">gnews-8</guid>
                <title>CG Oncology Stock Is Up 5% Today via Business Wire Commentary - Motley Fool</title>
                <link>https://news.google.com/rss/articles/abc8</link>
                <pubDate>Fri, 27 Nov 2026 12:00:00 GMT</pubDate>
                <source url="https://www.fool.com">Motley Fool</source>
            </item>
            <item>
                <guid isPermaLink="false">gnews-9</guid>
                <title>Cretostimogene Update Accepted for Oral Presentation - Investor Relations</title>
                <link>https://news.google.com/rss/articles/abc9</link>
                <pubDate>Thu, 26 Nov 2026 12:00:00 GMT</pubDate>
                <source url="https://ir.cgoncology.com">Investor Relations</source>
            </item>
        </channel></rss>"#;

        let asset_id = AssetId::new();
        let keywords =
            crate::engine::alerts::parse_pr_keywords(crate::domain::alerts::DEFAULT_PR_KEYWORDS);
        let items = parse_google_news_wire_items(
            xml,
            asset_id,
            "CG Oncology, Inc.",
            "CGON",
            &keywords,
            Utc::now(),
        )
        .expect("valid Google News RSS");

        let guids: Vec<&str> = items.iter().map(|i| i.guid.as_str()).collect();
        // Kept: gnews-1 (drug-led ASCO GI), gnews-2 (FDA Fast Track/Orphan),
        //       gnews-6 (Company IR poster at ESMO), gnews-7 (genuine patent settlement),
        //       gnews-9 (Company IR matched via source_url ir.cgoncology.com).
        // Dropped: gnews-3 (law firm spam), gnews-4 (other issuer earnings),
        //          gnews-5 (market size report), gnews-8 (Motley Fool blog even mentioning Business Wire).
        assert_eq!(
            guids,
            vec!["gnews-1", "gnews-2", "gnews-6", "gnews-7", "gnews-9"]
        );

        assert_eq!(
            items[0].title,
            "Late-Breaking Cretostimogene Data at ASCO GI Reinforces Clinical Benefit"
        );
        assert_eq!(items[0].source, "GlobeNewswire");
        assert!(items[0].is_material_pr);

        assert_eq!(
            items[1].title,
            "CG Oncology Receives FDA Fast Track and Orphan Drug Designations"
        );
        assert_eq!(items[1].source, "Business Wire");
        assert!(items[1].is_material_pr);

        assert_eq!(
            items[2].title,
            "CG Oncology to Present Interim Poster Update at ESMO Congress"
        );
        assert_eq!(items[2].source, "CG Oncology Investors");
        assert!(items[2].is_material_pr);

        assert_eq!(
            items[3].title,
            "CG Oncology Announces Patent Litigation Settlement with Rival"
        );
        assert!(!items[3].is_material_pr);
    }

    #[test]
    fn company_name_cleaning_query_builder_and_keyword_boundaries() {
        assert_eq!(
            clean_company_name("Enliven Therapeutics, Inc."),
            "Enliven Therapeutics"
        );
        assert_eq!(clean_company_name("argenx SE"), "argenx");
        assert_eq!(clean_company_name("Genmab A/S"), "Genmab");
        assert_eq!(clean_company_name("Novo Nordisk A/S (ADR)"), "Novo Nordisk");
        assert_eq!(clean_company_name("Alphabet Inc. (Class A)"), "Alphabet");
        assert_eq!(
            clean_company_name("Eli Lilly and Company"),
            "Eli Lilly and Company"
        );

        let named_url = build_google_news_wire_url("Nuvalent, Inc.", "NUVL", "NUVL").unwrap();
        assert!(named_url.contains("news.google.com/rss/search?q="));
        assert!(named_url.contains("%22Nuvalent%22"));
        assert!(named_url.contains("globenewswire.com"));

        // Ticker-only fallback avoids bare word collisions on US tickers, omits US exchanges on non-US suffixes.
        let stub_url = build_google_news_wire_url("CAT", "CAT", "CAT").unwrap();
        assert!(stub_url.contains("%22CAT%22"));
        assert!(stub_url.contains("NASDAQ"));
        let non_us_stub = build_google_news_wire_url("AZN.L", "AZN.L", "AZN.L").unwrap();
        assert!(non_us_stub.contains("%22AZN%22"));
        assert!(!non_us_stub.contains("NASDAQ"));

        // Unicode preservation in title dedupe normalization.
        assert_eq!(
            normalize_title_key("Schrödinger Announces Q3 Results!"),
            "schrödinger announces q3 results"
        );

        // Short conference/regulatory acronyms respect word boundaries.
        let keywords =
            crate::engine::alerts::parse_pr_keywords(crate::domain::alerts::DEFAULT_PR_KEYWORDS);
        assert!(!matches_material_keywords(
            "Company Reports Strong Cash Balance and Email Update",
            "",
            &keywords
        ));
        assert!(!matches_material_keywords(
            "Imposter Syndrome Workshop for Commercial Staff",
            "",
            &keywords
        ));
        assert!(matches_material_keywords(
            "Oral Presentation Accepted for ASH 2026 Annual Meeting",
            "",
            &keywords
        ));
        assert!(matches_material_keywords(
            "EMA CHMP Issues Positive Opinion and RMAT Update",
            "",
            &keywords
        ));

        // Cross-company acquisition mentioning target stays relevant.
        assert!(is_relevant_to_company(
            "Vertex to Acquire Crinetics Pharmaceuticals",
            "Business Wire",
            None,
            "Crinetics Pharmaceuticals, Inc.",
            "CRNX"
        ));
        // Shortened well-known second token ("Lilly" from "Eli Lilly and Company") stays relevant.
        assert!(is_relevant_to_company(
            "Lilly Announces Positive Phase 3 Tirzepatide Results",
            "PR Newswire",
            None,
            "Eli Lilly and Company",
            "LLY"
        ));
        // Short 3-char cleaned name ("Arm") uses word boundaries so "Pharma" doesn't falsely match.
        assert!(!is_relevant_to_company(
            "Acme Pharma Reports Third Quarter Financial Results",
            "Business Wire",
            None,
            "Arm Holdings plc",
            "ARM"
        ));
        // Generic first word "Structure" must not falsely match unrelated issuer PRs.
        assert!(!is_relevant_to_company(
            "Schrodinger Reports Third Quarter 2026 Financial Results",
            "Business Wire",
            None,
            "Structure Therapeutics Inc.",
            "GPCR"
        ));
    }

    #[test]
    fn pdufa_wire_parser_extracts_future_dates_companies_and_application_types() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0"><channel>
            <item>
                <guid>pdufa-1</guid>
                <title>Agios Announces New PDUFA Goal Date of February 1, 2027, for Mitapivat Sickle Cell Disease sNDA - GlobeNewswire</title>
                <link>https://news.google.com/rss/articles/p1</link>
                <pubDate>Fri, 30 Oct 2026 12:00:00 GMT</pubDate>
                <source url="https://www.globenewswire.com">GlobeNewswire</source>
            </item>
            <item>
                <guid>pdufa-2</guid>
                <title>FDA Grants Priority Review to Insmed's sNDA for ARIKAYCE with PDUFA Target Action Date of January 28, 2027 - Business Wire</title>
                <link>https://news.google.com/rss/articles/p2</link>
                <pubDate>Mon, 21 Sep 2026 12:00:00 GMT</pubDate>
                <source url="https://www.businesswire.com">Business Wire</source>
            </item>
            <item>
                <guid>pdufa-past</guid>
                <title>Scholar Rock Announces FDA Review of BLA with PDUFA Date of September 30, 2026 - Business Wire</title>
                <link>https://news.google.com/rss/articles/p3</link>
                <pubDate>Fri, 07 Aug 2026 12:00:00 GMT</pubDate>
                <source url="https://www.businesswire.com">Business Wire</source>
            </item>
            <item>
                <guid>pdufa-blog</guid>
                <title>3 Biotech Stocks Ahead of February 1, 2027 PDUFA Date - Motley Fool</title>
                <link>https://news.google.com/rss/articles/p4</link>
                <pubDate>Fri, 30 Oct 2026 12:00:00 GMT</pubDate>
                <source url="https://www.fool.com">Motley Fool</source>
            </item>
        </channel></rss>"#;

        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let events = parse_pdufa_wire_items(xml, today, Utc::now()).expect("valid RSS");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].company_name, "Agios");
        assert_eq!(
            events[0].pdufa_date,
            NaiveDate::from_ymd_opt(2027, 2, 1).unwrap()
        );
        assert_eq!(events[0].application_type.as_deref(), Some("sNDA"));
        assert_eq!(events[1].company_name, "Insmed");
        assert_eq!(
            events[1].pdufa_date,
            NaiveDate::from_ymd_opt(2027, 1, 28).unwrap()
        );
        assert_eq!(events[1].application_type.as_deref(), Some("sNDA"));

        // Non-PDUFA NDA presentation dates must not be misread as PDUFA dates,
        // and when two future dates appear, prefer the date after the PDUFA cue.
        assert_eq!(
            extract_upcoming_pdufa_date(
                "Acme to Present BLA Data at Conference on January 12, 2027",
                today
            ),
            None
        );
        assert_eq!(
            extract_upcoming_pdufa_date(
                "Acme to Host Webcast on January 10, 2027 Ahead of PDUFA Target Action Date of March 28, 2027",
                today
            ),
            NaiveDate::from_ymd_opt(2027, 3, 28)
        );
    }

    #[test]
    fn extracts_exchange_ticker_and_parses_upcoming_conference_wire_items() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let fetched_at = Utc::now();

        assert_eq!(
            extract_exchange_ticker(
                "Nuvalent (NASDAQ: NUVL) Announces Late-Breaking Oral at ASCO 2027"
            ),
            Some("NUVL".to_string())
        );
        assert_eq!(
            extract_exchange_ticker("Eli Lilly (NYSE: LLY) to Present Phase 3 Data"),
            Some("LLY".to_string())
        );
        assert_eq!(
            extract_exchange_ticker("Private Bio (Series B) Announces Data"),
            None
        );

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0"><channel>
          <item>
            <title>Nuvalent (NASDAQ: NUVL) Announces Late-Breaking Oral Presentation at ASCO 2027 on June 2, 2027 - GlobeNewswire</title>
            <link>https://www.globenewswire.com/news-release/nuvl-asco-2027</link>
            <pubDate>Thu, 24 Dec 2026 12:00:00 GMT</pubDate>
            <source url="https://www.globenewswire.com">GlobeNewswire</source>
          </item>
          <item>
            <title>Celldex Therapeutics to Present Phase 2 Clinical Data at ESMO 2027 - Business Wire</title>
            <link>https://www.businesswire.com/news/cldx-esmo-2027</link>
            <pubDate>Thu, 24 Dec 2026 11:00:00 GMT</pubDate>
            <source url="https://www.businesswire.com">Business Wire</source>
          </item>
          <item>
            <title>Shareholder Alert: Law Firm Investigates ASCO Presentation Claims - PR Newswire</title>
            <link>https://www.prnewswire.com/news/spam</link>
            <pubDate>Thu, 24 Dec 2026 10:00:00 GMT</pubDate>
            <source url="https://www.prnewswire.com">PR Newswire</source>
          </item>
          <item>
            <title>OldCo to Present Poster at ASCO 2025 on June 1, 2025 - GlobeNewswire</title>
            <link>https://www.globenewswire.com/news-release/old</link>
            <pubDate>Thu, 24 Dec 2026 09:00:00 GMT</pubDate>
            <source url="https://www.globenewswire.com">GlobeNewswire</source>
          </item>
        </channel></rss>"#;

        let events = parse_conference_wire_items(xml, today, fetched_at).unwrap();
        assert_eq!(events.len(), 2);

        let nuvl = &events[0];
        assert_eq!(nuvl.company_name, "Nuvalent");
        assert_eq!(nuvl.ticker.as_deref(), Some("NUVL"));
        assert_eq!(nuvl.conference_name, "ASCO");
        assert_eq!(
            nuvl.presentation_type.as_deref(),
            Some("Late-Breaking Oral")
        );
        assert_eq!(
            nuvl.event_date,
            NaiveDate::from_ymd_opt(2027, 6, 2).unwrap()
        );
        assert_eq!(nuvl.date_precision, DatePrecision::Exact);

        let cldx = &events[1];
        assert_eq!(cldx.company_name, "Celldex Therapeutics");
        assert_eq!(cldx.ticker, None);
        assert_eq!(cldx.conference_name, "ESMO");
        assert_eq!(
            cldx.event_date,
            NaiveDate::from_ymd_opt(2027, 9, 30).unwrap()
        );
        assert_eq!(cldx.date_precision, DatePrecision::Month);
        assert_eq!(cldx.date_label, "Sep 2027");
    }

    #[tokio::test]
    #[ignore = "live network smoke test against Google News / Yahoo wire RSS"]
    async fn live_wire_smoke_test_small_midcap_biotechs() {
        use crate::domain::asset::{AssetType, Currency, Ticker};

        let provider = RssPressReleaseProvider::new();
        let keywords =
            crate::engine::alerts::parse_pr_keywords(crate::domain::alerts::DEFAULT_PR_KEYWORDS);
        for (sym, name) in [
            ("VKTX", "Viking Therapeutics, Inc."),
            ("CGON", "CG Oncology, Inc."),
        ] {
            let asset = Asset::new(
                Ticker::new(sym),
                name,
                "NASDAQ",
                Currency::Usd,
                AssetType::Stock,
            );
            let prs = provider
                .fetch_press_releases(&asset, None, &keywords)
                .await
                .unwrap_or_else(|e| panic!("failed fetching PRs for {sym}: {e}"));
            assert!(
                !prs.is_empty(),
                "expected non-empty wire press releases for {sym}"
            );
        }
    }
}
