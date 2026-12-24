//! Free RSS press-release provider: Company IR RSS/Atom, Google News wire RSS, and Yahoo RSS.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use quick_xml::Reader;
use quick_xml::events::{BytesText, Event};
use reqwest::StatusCode;
use tokio::sync::Mutex;

use super::http::fetch_err;
use crate::domain::alerts::{PressRelease, validate_http_url, validate_public_http_url};
use crate::domain::asset::Asset;
use crate::domain::discovery::DiscoveryPdufaEvent;
use crate::domain::market_calendar::DiscoveryConferenceEvent;
use crate::domain::research::{DatePrecision, month_end};
use crate::ids::AssetId;
use crate::research_data::{BoxFuture, PressReleaseProvider, ResearchDataError};

const PROVIDER_KEY: &str = "rss";
const USER_AGENT: &str = "TomeResearchBot/1.0 (https://github.com/JoaoLuis00/Tome)";
const GOOGLE_NEWS_MIN_INTERVAL: Duration = Duration::from_millis(700);
const DEFAULT_RETRY_BACKOFF: Duration = Duration::from_millis(1500);
const MAX_RETRY_AFTER_SECS: u64 = 5;

const WIRE_SITE_FILTER: &str = "(site:globenewswire.com OR site:businesswire.com OR site:prnewswire.com OR site:accesswire.com OR site:newsfilecorp.com OR site:cision.com OR site:eqs-news.com)";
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
        let resp = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| fetch_err(PROVIDER_KEY, format!("request to {url} failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(fetch_err(PROVIDER_KEY, format!("HTTP {status} from {url}")));
        }
        resp.text().await.map_err(|e| {
            fetch_err(
                PROVIDER_KEY,
                format!("failed reading response body from {url}: {e}"),
            )
        })
    }

    async fn fetch_google_news_xml(&self, url: &str) -> Result<String, ResearchDataError> {
        for attempt in 0..2 {
            self.pace_google_news().await;
            let resp =
                self.client.get(url).send().await.map_err(|e| {
                    fetch_err(PROVIDER_KEY, format!("request to {url} failed: {e}"))
                })?;
            let status = resp.status();
            if status.is_success() {
                return resp.text().await.map_err(|e| {
                    fetch_err(
                        PROVIDER_KEY,
                        format!("failed reading response body from {url}: {e}"),
                    )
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
                    .map(|s| Duration::from_secs(s.clamp(1, MAX_RETRY_AFTER_SECS)))
                    .unwrap_or(DEFAULT_RETRY_BACKOFF);
                tokio::time::sleep(wait).await;
                continue;
            }
            return Err(fetch_err(PROVIDER_KEY, format!("HTTP {status} from {url}")));
        }
        Err(fetch_err(
            PROVIDER_KEY,
            format!("retry exhausted for {url}"),
        ))
    }

    async fn fetch_google_news_events<T>(
        &self,
        queries: &[String],
        key_fn: impl Fn(&T) -> &str,
        parse_fn: impl Fn(&str) -> Result<Vec<T>, ResearchDataError>,
    ) -> Result<Vec<T>, ResearchDataError> {
        let (mut by_key, mut last_err, mut succeeded) = (HashMap::new(), None, false);
        for q in queries {
            let url = format!(
                "https://news.google.com/rss/search?q={}&hl=en-US&gl=US&ceid=US:en",
                url_encode_query(q)
            );
            match self
                .fetch_google_news_xml(&url)
                .await
                .and_then(|xml| parse_fn(&xml))
            {
                Ok(events) => {
                    succeeded = true;
                    for ev in events {
                        by_key.entry(key_fn(&ev).to_string()).or_insert(ev);
                    }
                }
                Err(e) if last_err.is_none() => last_err = Some(e),
                Err(_) => {}
            }
        }
        if !succeeded && let Some(err) = last_err {
            return Err(err);
        }
        Ok(by_key.into_values().collect())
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
        let (asset_id, ticker, company_name) = (
            asset.id(),
            asset.ticker().as_str().to_string(),
            asset.name().to_string(),
        );
        let symbol = asset
            .yahoo_symbol()
            .unwrap_or_else(|| asset.ticker().as_str())
            .to_string();
        let ir_url = ir_rss_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let kw = keywords.to_vec();

        Box::pin(async move {
            let now = Utc::now();
            let (mut results, mut seen_guids, mut seen_titles) =
                (Vec::new(), HashSet::new(), HashSet::new());
            let (mut last_err, mut succeeded_any) = (None, false);
            let mut record = |res: Result<Vec<PressRelease>, ResearchDataError>,
                              overwrite_err: bool| match res {
                Ok(parsed) => {
                    succeeded_any = true;
                    for pr in parsed {
                        let key = normalize_title_key(&pr.title);
                        if seen_guids.insert(pr.guid.clone())
                            && (key.is_empty() || seen_titles.insert(key))
                        {
                            results.push(pr);
                        }
                    }
                }
                Err(e) if overwrite_err || last_err.is_none() => last_err = Some(e),
                Err(_) => {}
            };

            if let Some(ref url) = ir_url {
                let res = match validate_public_http_url(url) {
                    Ok(safe_url) => self.fetch_feed_xml(&safe_url).await.and_then(|x| {
                        parse_feed_items_checked(&x, asset_id, true, "Company IR", &kw, now)
                    }),
                    Err(r) => Err(fetch_err(PROVIDER_KEY, format!("invalid IR RSS URL: {r}"))),
                };
                record(res, true);
            }
            if let Some(gnews_url) = build_google_news_wire_url(&company_name, &ticker, &symbol) {
                let res = self.fetch_google_news_xml(&gnews_url).await.and_then(|x| {
                    parse_google_news_wire_items(&x, asset_id, &company_name, &ticker, &kw, now)
                });
                record(res, false);
            }
            let yahoo_url = format!(
                "https://feeds.finance.yahoo.com/rss/2.0/headline?s={}&region=US&lang=en-US",
                url_encode_query(&symbol)
            );
            let res = self
                .fetch_feed_xml(&yahoo_url)
                .await
                .and_then(|x| parse_feed_items_checked(&x, asset_id, false, "Yahoo RSS", &kw, now));
            record(res, false);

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
            let mut out = self
                .fetch_google_news_events(
                    &queries,
                    |e: &DiscoveryPdufaEvent| &e.event_key,
                    |xml| parse_pdufa_wire_items(xml, today, now),
                )
                .await?;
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
            let mut out = self
                .fetch_google_news_events(
                    &queries,
                    |e: &DiscoveryConferenceEvent| &e.event_key,
                    |xml| parse_conference_wire_items(xml, today, now),
                )
                .await?;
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
    fn published_at(&self) -> DateTime<Utc> {
        parse_feed_timestamp(&self.published_raw)
            .or_else(|| parse_feed_timestamp(&self.updated_raw))
            .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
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

fn prepare_wire_headline(item: &RawFeedItem) -> Option<(String, String)> {
    let raw_title = collapse_whitespace(&item.title);
    if raw_title.is_empty() {
        return None;
    }
    let source = detect_wire_from_source(&item.source, item.source_url.as_deref())?;
    let title = strip_trailing_source_suffix(&raw_title, &item.source, Some(&source));
    (!title.is_empty() && !is_lawsuit_solicitation_spam(&title)).then_some((title, source))
}

pub fn parse_pdufa_wire_items(
    xml: &str,
    today: NaiveDate,
    fetched_at: DateTime<Utc>,
) -> Result<Vec<DiscoveryPdufaEvent>, ResearchDataError> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for item in extract_raw_items(xml)? {
        let Some((title, source)) = prepare_wire_headline(&item) else {
            continue;
        };
        let Some(pdufa_date) = extract_upcoming_pdufa_date(&title, today) else {
            continue;
        };
        let Some(company_name) = extract_pdufa_company_name(&title) else {
            continue;
        };
        let event_key = format!("pdufa:{}:{pdufa_date}", normalize_title_key(&company_name));
        if seen.insert(event_key.clone()) {
            out.push(DiscoveryPdufaEvent {
                event_key,
                company_name,
                ticker: extract_exchange_ticker(&title),
                drug_name: None,
                application_type: detect_fda_application_type(&title).map(str::to_string),
                pdufa_date,
                headline: title,
                source,
                source_url: item.resolved_link().and_then(|r| validate_http_url(r).ok()),
                published_at: item.published_at(),
                fetched_at,
            });
        }
    }
    Ok(out)
}

pub fn extract_upcoming_pdufa_date(title: &str, today: NaiveDate) -> Option<NaiveDate> {
    let lower = title.to_ascii_lowercase();
    let cue_pos = ["pdufa", "target action date", "action date", "goal date"]
        .iter()
        .filter_map(|c| lower.find(c))
        .min()?;
    let max_date = today + chrono::Duration::days(540);
    let mut token_spans = Vec::new();
    let mut byte_idx = 0;
    for part in title.split_whitespace() {
        if let Some(rel) = title[byte_idx..].find(part) {
            let start = byte_idx + rel;
            token_spans.push((start, part));
            byte_idx = start + part.len();
        }
    }
    let (mut after_cue, mut fallback) = (None, None::<NaiveDate>);
    for i in 0..token_spans.len().saturating_sub(2) {
        let (tok_pos, m_raw) = token_spans[i];
        let Some(month) = parse_english_month(
            &m_raw
                .trim_matches(|c: char| !c.is_ascii_alphabetic())
                .to_ascii_lowercase(),
        ) else {
            continue;
        };
        let (Ok(day), Ok(year)) = (
            token_spans[i + 1]
                .1
                .trim_matches(|c: char| !c.is_ascii_digit())
                .parse::<u32>(),
            token_spans[i + 2]
                .1
                .trim_matches(|c: char| !c.is_ascii_digit())
                .parse::<i32>(),
        ) else {
            continue;
        };
        if (2020..=2040).contains(&year)
            && let Some(d) =
                NaiveDate::from_ymd_opt(year, month, day).filter(|&d| d >= today && d <= max_date)
        {
            if tok_pos >= cue_pos {
                after_cue.get_or_insert(d);
            } else {
                fallback = Some(fallback.map_or(d, |prev| prev.min(d)));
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
        Some("sBLA")
    } else if contains_word_bounded(&l, "snda", false) || l.contains("supplemental new drug") {
        Some("sNDA")
    } else if contains_word_bounded(&l, "bla", false) || l.contains("biologics license application")
    {
        Some("BLA")
    } else if contains_word_bounded(&l, "nda", false) || l.contains("new drug application") {
        Some("NDA")
    } else {
        None
    }
}

fn extract_pdufa_company_name(title: &str) -> Option<String> {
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
        let prefix = strip_exchange_ticker_parenthetical(title[..pos].trim())
            .trim()
            .trim_matches(|c: char| matches!(c, ':' | '-' | ' '))
            .to_string();
        if (3..=72).contains(&prefix.len()) && !prefix.to_ascii_lowercase().starts_with("fda") {
            return Some(prefix);
        }
    }
    for marker in [" priority review to ", " review of ", " accepts "] {
        if let Some(idx) = lower.find(marker) {
            let after = title[idx + marker.len()..].trim();
            if let Some((poss, _)) = after.split_once("'s").or_else(|| after.split_once("’s")) {
                let candidate = strip_exchange_ticker_parenthetical(poss.trim());
                if (3..=64).contains(&candidate.len()) {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

pub fn extract_exchange_ticker(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'('
            && let Some(rel_close) = text[i + 1..].find(')')
        {
            let lower = text[i + 1..i + 1 + rel_close].trim().to_ascii_lowercase();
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
    let (mut out, mut cursor) = (String::with_capacity(text.len()), 0);
    while let Some(rel_open) = text[cursor..].find('(') {
        let open = cursor + rel_open;
        let Some(rel_close) = text[open + 1..].find(')') else {
            break;
        };
        let close = open + 1 + rel_close;
        let inner = text[open + 1..close].to_ascii_lowercase();
        if ["nasdaq", "nyse", "amex", "tsx"]
            .iter()
            .any(|k| inner.contains(k))
        {
            out.push_str(&text[cursor..open]);
        } else {
            out.push_str(&text[cursor..=close]);
        }
        cursor = close + 1;
    }
    out.push_str(&text[cursor..]);
    collapse_whitespace(&out)
}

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

pub fn detect_medical_conference(title: &str) -> Option<&'static str> {
    let lower = title.to_ascii_lowercase();
    MAJOR_MEDICAL_CONFERENCES
        .iter()
        .find(|&&(needle, _)| {
            if needle.len() <= 5 && !needle.contains(' ') {
                contains_word_bounded(&lower, needle, true)
            } else {
                lower.contains(needle)
            }
        })
        .map(|&(_, canonical)| canonical)
}

fn detect_conference_presentation_type(title: &str) -> Option<&'static str> {
    let l = title.to_ascii_lowercase();
    if l.contains("late-breaking")
        || l.contains("late breaking")
        || contains_word_bounded(&l, "lba", false)
    {
        return Some(if l.contains("oral") {
            "Late-Breaking Oral"
        } else {
            "Late-Breaking"
        });
    }
    if l.contains("plenary") {
        Some("Plenary")
    } else if l.contains("mini-oral") || l.contains("mini oral") {
        Some("Mini-Oral")
    } else if [
        "oral presentation",
        "oral session",
        "oral abstract",
        "proffered paper",
    ]
    .iter()
    .any(|k| l.contains(k))
    {
        Some("Oral Presentation")
    } else if l.contains("poster") {
        Some("Poster")
    } else if l.contains("symposium") {
        Some("Symposium")
    } else if l.contains("abstract") {
        Some("Abstract")
    } else {
        None
    }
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
    .any(|c| l.contains(c))
}

fn extract_conference_company_name(title: &str) -> Option<String> {
    if let Some(name) = extract_pdufa_company_name(title) {
        return Some(name);
    }
    const VERBS: &[&str] = &[
        " to present ",
        " will present ",
        " presents ",
        " selected for ",
        " highlights ",
        " unveils ",
        " showcases ",
    ];
    let lower = title.to_ascii_lowercase();
    let pos = VERBS.iter().filter_map(|v| lower.find(v)).min()?;
    let prefix = strip_exchange_ticker_parenthetical(title[..pos].trim())
        .trim()
        .trim_matches(|c: char| matches!(c, ':' | '-' | ' '))
        .to_string();
    (3..=72).contains(&prefix.len()).then_some(prefix)
}

const SHORT_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub fn extract_upcoming_conference_date(
    title: &str,
    conference_name: &str,
    today: NaiveDate,
) -> Option<(NaiveDate, DatePrecision, String)> {
    let max_date = today + chrono::Duration::days(540);
    let tokens: Vec<_> = title.split_whitespace().collect();
    let month_at = |tok: &str| {
        parse_english_month(
            &tok.trim_matches(|c: char| !c.is_ascii_alphabetic())
                .to_ascii_lowercase(),
        )
    };

    for i in 0..tokens.len().saturating_sub(2) {
        let Some(month) = month_at(tokens[i]) else {
            continue;
        };
        let day_str = tokens[i + 1]
            .trim_matches(|c: char| !c.is_ascii_digit() && c != '-' && c != '–')
            .split(['-', '–'])
            .next()
            .unwrap_or("")
            .trim_matches(|c: char| !c.is_ascii_digit());
        let year_str = tokens[i + 2].trim_matches(|c: char| !c.is_ascii_digit());
        if let (Ok(day), Ok(year)) = (day_str.parse::<u32>(), year_str.parse::<i32>())
            && (2020..=2040).contains(&year)
            && let Some(d) =
                NaiveDate::from_ymd_opt(year, month, day).filter(|&d| d >= today && d <= max_date)
        {
            return Some((d, DatePrecision::Exact, d.to_string()));
        }
    }
    for i in 0..tokens.len().saturating_sub(1) {
        let Some(month) = month_at(tokens[i]) else {
            continue;
        };
        if let Ok(year) = tokens[i + 1]
            .trim_matches(|c: char| !c.is_ascii_digit())
            .parse::<i32>()
            && (2020..=2040).contains(&year)
            && let Some(eom) = month_end(year, month).filter(|&d| d >= today && d <= max_date)
        {
            return Some((
                eom,
                DatePrecision::Month,
                format!("{} {year}", SHORT_MONTHS[month as usize - 1]),
            ));
        }
    }
    if let Some(month) = conference_default_month(conference_name) {
        for tok in &tokens {
            let digits = tok.trim_matches(|c: char| !c.is_ascii_digit());
            if digits.len() == 4
                && let Ok(year) = digits.parse::<i32>()
                && (2024..=2040).contains(&year)
                && let Some(eom) = month_end(year, month).filter(|&d| d >= today && d <= max_date)
            {
                return Some((
                    eom,
                    DatePrecision::Month,
                    format!("{} {year}", SHORT_MONTHS[month as usize - 1]),
                ));
            }
        }
    }
    None
}

pub fn parse_conference_wire_items(
    xml: &str,
    today: NaiveDate,
    fetched_at: DateTime<Utc>,
) -> Result<Vec<DiscoveryConferenceEvent>, ResearchDataError> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for item in extract_raw_items(xml)? {
        let Some((title, source)) = prepare_wire_headline(&item) else {
            continue;
        };
        let Some(conference_name) =
            detect_medical_conference(&title).filter(|_| has_conference_presentation_cue(&title))
        else {
            continue;
        };
        let Some((event_date, date_precision, date_label)) =
            extract_upcoming_conference_date(&title, conference_name, today)
        else {
            continue;
        };
        let Some(company_name) = extract_conference_company_name(&title) else {
            continue;
        };
        let event_key = format!(
            "conf:{}:{}:{event_date}",
            normalize_title_key(&company_name),
            normalize_title_key(conference_name)
        );
        if seen.insert(event_key.clone()) {
            out.push(DiscoveryConferenceEvent {
                event_key,
                company_name,
                ticker: extract_exchange_ticker(&title),
                conference_name: conference_name.into(),
                presentation_type: detect_conference_presentation_type(&title).map(str::to_string),
                drug_name: None,
                event_date,
                date_precision,
                date_label,
                headline: title,
                source,
                source_url: item.resolved_link().and_then(|r| validate_http_url(r).ok()),
                published_at: item.published_at(),
                fetched_at,
            });
        }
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
    let mut out = Vec::new();
    for item in extract_raw_items(xml)? {
        let raw_title = collapse_whitespace(&item.title);
        if raw_title.is_empty() {
            continue;
        }
        let safe_link = item.resolved_link().and_then(|r| validate_http_url(r).ok());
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
                    default_source.into()
                }
            }
            FeedMode::YahooWire => {
                let Some(wire) = detected_wire.clone() else {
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
        if title.is_empty()
            || (!matches!(mode, FeedMode::DirectIr) && is_lawsuit_solicitation_spam(&title))
        {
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
        let desc = if matches!(mode, FeedMode::GoogleNewsWire { .. }) {
            ""
        } else {
            &item.description
        };
        out.push(PressRelease {
            asset_id,
            guid,
            source,
            is_material_pr: matches_material_keywords(&title, desc, keywords),
            title,
            url: safe_link,
            published_at: item.published_at(),
            fetched_at,
        });
    }
    Ok(out)
}

fn extract_raw_items(xml: &str) -> Result<Vec<RawFeedItem>, ResearchDataError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let (mut buf, mut items, mut current, mut stack, mut saw_root) = (
        Vec::new(),
        Vec::new(),
        None::<RawFeedItem>,
        Vec::<(Option<String>, String)>::new(),
        false,
    );

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let (prefix, local) = split_tag_name(e.name().as_ref());
                if current.is_none() {
                    if matches!(local.as_str(), "rss" | "feed" | "rdf" | "channel") {
                        saw_root = true;
                    }
                    if local == "item" || local == "entry" {
                        saw_root = true;
                        current = Some(RawFeedItem::default());
                        stack.clear();
                    }
                } else if let Some(ref mut item) = current {
                    if stack.is_empty() && local == "link" {
                        record_link_attr(item, e, prefix.as_deref());
                    } else if stack.is_empty() && local == "source" && item.source_url.is_none() {
                        item.source_url = extract_attr(e, b"url")
                            .map(|u| u.trim().to_string())
                            .filter(|u| !u.is_empty());
                    }
                    stack.push((prefix, local));
                }
            }
            Ok(Event::Empty(ref e)) => {
                let (prefix, local) = split_tag_name(e.name().as_ref());
                if current.is_none() && matches!(local.as_str(), "rss" | "feed" | "rdf") {
                    saw_root = true;
                } else if let Some(ref mut item) = current
                    && stack.is_empty()
                    && local == "link"
                {
                    record_link_attr(item, e, prefix.as_deref());
                }
            }
            Ok(Event::Text(ref e)) => {
                if let Some(ref mut item) = current {
                    let text = decode_xml_text(e);
                    if !text.is_empty() {
                        append_tag_text(item, &stack, &text);
                    }
                }
            }
            Ok(Event::CData(ref e)) => {
                if let Some(ref mut item) = current
                    && let Ok(text) = std::str::from_utf8(e.as_ref())
                {
                    append_tag_text(item, &stack, text);
                }
            }
            Ok(Event::End(ref e)) => {
                let (_, local) = split_tag_name(e.name().as_ref());
                if current.is_some() && stack.is_empty() && (local == "item" || local == "entry") {
                    items.push(current.take().unwrap());
                } else if current.is_some()
                    && let Some(pos) = stack.iter().rposition(|(_, n)| n == &local)
                {
                    stack.truncate(pos);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                if items.is_empty() {
                    return Err(fetch_err(PROVIDER_KEY, format!("invalid feed XML: {e}")));
                }
                break;
            }
            _ => {}
        }
        buf.clear();
    }
    if !saw_root {
        return Err(fetch_err(
            PROVIDER_KEY,
            "response is not a valid RSS or Atom feed",
        ));
    }
    Ok(items)
}

fn record_link_attr(
    item: &mut RawFeedItem,
    e: &quick_xml::events::BytesStart<'_>,
    prefix: Option<&str>,
) {
    let Some(trimmed) = extract_attr(e, b"href")
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
    else {
        return;
    };
    let rel = extract_attr(e, b"rel").map(|r| r.trim().to_ascii_lowercase());
    let is_alt = match rel.as_deref() {
        Some("alternate") => true,
        None => prefix.is_none(),
        _ => false,
    };
    if is_alt {
        item.alternate_link.get_or_insert(trimmed);
    } else if !matches!(
        rel.as_deref(),
        Some("self" | "enclosure" | "replies" | "hub")
    ) {
        item.fallback_link.get_or_insert(trimmed);
    }
}

fn append_tag_text(item: &mut RawFeedItem, stack: &[(Option<String>, String)], text: &str) {
    let push_sp = |buf: &mut String| {
        if !buf.is_empty() {
            buf.push(' ');
        }
        buf.push_str(text);
    };
    match stack {
        [(prefix, tag)] if prefix.as_deref() != Some("media") => match tag.as_str() {
            "guid" | "id" => item.guid.push_str(text),
            "title" => push_sp(&mut item.title),
            "link" if item.alternate_link.is_none() && !text.trim().is_empty() => {
                item.alternate_link = Some(text.trim().to_string())
            }
            "description" | "summary" | "content" => push_sp(&mut item.description),
            "source" | "creator" | "author" => push_sp(&mut item.source),
            "pubdate" | "published" | "date" if item.published_raw.is_empty() => {
                item.published_raw.push_str(text)
            }
            "updated" if item.updated_raw.is_empty() => item.updated_raw.push_str(text),
            _ => {}
        },
        [(_, parent), (_, child)] if parent == "author" && child == "name" => {
            push_sp(&mut item.source)
        }
        _ => {}
    }
}

fn decode_xml_text(e: &BytesText<'_>) -> String {
    e.unescape()
        .map(|u| u.into_owned())
        .unwrap_or_else(|_| decode_html_entities(&String::from_utf8_lossy(e.as_ref())))
}

fn decode_html_entities(raw: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(raw.len()), raw);
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&i| (1..=10).contains(&i))
            && let Some(decoded) = resolve_html_entity(&after[..semi])
        {
            out.push_str(&decoded);
            rest = &after[semi + 1..];
            continue;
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
        return u32::from_str_radix(num, 16)
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string());
    }
    if let Some(num) = entity.strip_prefix('#') {
        return num
            .parse()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string());
    }
    Some(
        match entity {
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
        }
        .into(),
    )
}

fn split_tag_name(raw: &[u8]) -> (Option<String>, String) {
    let s = std::str::from_utf8(raw).unwrap_or("");
    match s.split_once(':') {
        Some((p, l)) => (Some(p.to_ascii_lowercase()), l.to_ascii_lowercase()),
        None => (None, s.to_ascii_lowercase()),
    }
}

fn extract_attr(e: &quick_xml::events::BytesStart<'_>, attr_name: &[u8]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref().eq_ignore_ascii_case(attr_name))
        .and_then(|a| a.unescape_value().ok())
        .map(|v| v.into_owned())
}

fn detect_wire_from_source(source: &str, source_url: Option<&str>) -> Option<String> {
    let (src_l, url_l) = (
        source.to_ascii_lowercase(),
        source_url.unwrap_or("").to_ascii_lowercase(),
    );
    PRESS_RELEASE_WIRES
        .iter()
        .find(|&&w| wire_matches(&src_l, w) || (w != "rns" && wire_matches(&url_l, w)))
        .map(|&w| canonical_wire_name(w).into())
}

fn detect_wire(
    source: &str,
    source_url: Option<&str>,
    title: &str,
    description: &str,
    link: Option<&str>,
) -> Option<String> {
    detect_wire_from_source(source, source_url).or_else(|| {
        let (tl, dl, ll) = (
            title.to_ascii_lowercase(),
            description.to_ascii_lowercase(),
            link.unwrap_or("").to_ascii_lowercase(),
        );
        PRESS_RELEASE_WIRES
            .iter()
            .find(|&&w| {
                wire_matches(&tl, w) || wire_matches(&dl, w) || (w != "rns" && wire_matches(&ll, w))
            })
            .map(|&w| canonical_wire_name(w).into())
    })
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

pub(crate) fn normalize_title_key(title: &str) -> String {
    let (mut out, mut last_space) = (String::with_capacity(title.len()), true);
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            ch.to_lowercase().for_each(|lc| out.push(lc));
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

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
    while let Some(open_idx) = sanitized
        .trim_end()
        .strip_suffix(')')
        .and_then(|s| s.rfind('('))
    {
        let prefix = sanitized.trim_end()[..open_idx].trim_end();
        if prefix.len() < 2 {
            break;
        }
        sanitized = prefix.to_string();
    }
    let mut tokens: Vec<_> = sanitized.split_whitespace().collect();
    while tokens.len() >= 2 {
        let norm = |s: &str| {
            s.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':'))
                .to_ascii_lowercase()
        };
        if matches!(
            norm(tokens[tokens.len() - 2]).as_str(),
            "and" | "&" | "of" | "the"
        ) || !SUFFIXES.contains(&norm(tokens[tokens.len() - 1]).as_str())
        {
            break;
        }
        tokens.pop();
    }
    tokens
        .join(" ")
        .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '-' | ' '))
        .to_string()
}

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
    let use_name = cleaned.len() >= 3
        && ![ticker, yahoo_symbol, &base_ticker]
            .iter()
            .any(|s| cleaned.eq_ignore_ascii_case(s.trim()));
    let query = if use_name {
        format!("\"{cleaned}\" {WIRE_SITE_FILTER} when:1y")
    } else if !base_ticker.is_empty() {
        if ticker.contains('.') || yahoo_symbol.contains('.') {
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
    let Some((head, tail)) = title
        .rsplit_once(" - ")
        .map(|(h, t)| (h.trim(), t.trim().to_ascii_lowercase()))
    else {
        return title.into();
    };
    if !head.is_empty()
        && !tail.is_empty()
        && ((!raw_source.is_empty() && tail == raw_source.trim().to_ascii_lowercase())
            || detected_wire.is_some_and(|w| tail == w.to_ascii_lowercase())
            || PRESS_RELEASE_WIRES.iter().any(|&w| w != "rns" && tail == w))
    {
        head.into()
    } else {
        title.into()
    }
}

fn is_company_ir_source(source: &str, source_url: Option<&str>, company_name: &str) -> bool {
    let (source_l, url_l) = (
        source.to_ascii_lowercase(),
        source_url.unwrap_or("").to_ascii_lowercase(),
    );
    if !["investor", "newsroom"]
        .iter()
        .any(|k| source_l.contains(k))
        && !["://ir.", "investors.", "investor."]
            .iter()
            .any(|k| url_l.contains(k))
    {
        return false;
    }
    let cleaned = clean_company_name(company_name).to_ascii_lowercase();
    let compact: String = cleaned
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if cleaned.len() >= 3
        && (source_l.contains(&cleaned) || (compact.len() >= 4 && url_l.contains(&compact)))
    {
        return true;
    }
    distinctive_company_stem(company_name)
        .is_some_and(|stem| contains_word_bounded(&source_l, &stem, false) || url_l.contains(&stem))
}

fn distinctive_company_stem(company_name: &str) -> Option<String> {
    const GENERIC: &[&str] = &[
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
        "technologies",
        "technology",
        "therapeutics",
        "united",
        "universal",
        "ventures",
        "wave",
    ];
    let cleaned = clean_company_name(company_name);
    let words: Vec<_> = cleaned.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    words
        .into_iter()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_lowercase()
        })
        .find(|t| t.len() >= 5 && !GENERIC.contains(&t.as_str()))
}

pub fn is_lawsuit_solicitation_spam(title: &str) -> bool {
    let t = title.to_ascii_lowercase();
    const EXPLICIT: &[&str] = &[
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
    const FIRMS: &[&str] = &[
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
    if EXPLICIT.iter().any(|p| t.contains(p)) || FIRMS.iter().any(|f| t.contains(f)) {
        return true;
    }
    let has_alert = [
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
    let has_law = t.contains("law firm")
        || t.contains("law offices")
        || contains_word_bounded(&t, "llp", false);
    if has_alert
        && (has_law
            || [
                "investigates",
                "investigation",
                "class action",
                "shareholders",
                "investors",
                "losses",
            ]
            .iter()
            .any(|c| t.contains(c)))
    {
        return true;
    }
    has_law
        && [
            "investigates",
            "announces investigation",
            "files lawsuit",
            "alerts ",
        ]
        .iter()
        .any(|c| t.contains(c))
}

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
    let matches_cleaned = cleaned.len() >= 3
        && if cleaned.len() <= 5 {
            contains_word_bounded(&t, &cleaned, false)
        } else {
            t.contains(&cleaned)
        };
    let mentions = matches_cleaned
        || distinctive_company_stem(company_name)
            .is_some_and(|s| contains_word_bounded(&t, &s, false))
        || (!base_ticker.is_empty()
            && if base_ticker.len() >= 4 {
                contains_word_bounded(&t, &base_ticker, false)
            } else {
                [
                    format!("nasdaq: {base_ticker}"),
                    format!("nasdaq:{base_ticker}"),
                    format!("nyse: {base_ticker}"),
                    format!("nyse:{base_ticker}"),
                    format!("amex: {base_ticker}"),
                    format!("${base_ticker}"),
                ]
                .iter()
                .any(|p| t.contains(p))
            })
        || is_company_ir_source(source, source_url, company_name);
    if mentions {
        return true;
    }
    const REPORT_SPAM: &[&str] = &[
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
    if REPORT_SPAM.iter().any(|p| t.contains(p)) {
        return false;
    }
    const OTHER_VERBS: &[&str] = &[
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
    !OTHER_VERBS.iter().any(|v| t.contains(v))
}

pub fn matches_material_keywords(title: &str, description: &str, keywords: &[String]) -> bool {
    let cleaned: Vec<_> = keywords
        .iter()
        .map(|k| k.trim().to_ascii_lowercase())
        .filter(|k| !k.is_empty())
        .collect();
    if cleaned.is_empty() {
        return true;
    }
    let (tl, dl) = (title.to_ascii_lowercase(), description.to_ascii_lowercase());
    cleaned
        .iter()
        .any(|kw| contains_keyword(&tl, kw) || contains_keyword(&dl, kw))
}

fn contains_keyword(haystack_lower: &str, kw_lower: &str) -> bool {
    if kw_lower.chars().all(|c| c.is_ascii_alphanumeric()) {
        if kw_lower.len() <= 4 {
            return contains_word_bounded(haystack_lower, kw_lower, false);
        }
        if kw_lower.len() <= 6 {
            return contains_word_bounded(haystack_lower, kw_lower, true);
        }
    }
    haystack_lower.contains(kw_lower)
}

fn contains_word_bounded(haystack_lower: &str, needle: &str, allow_plural_s: bool) -> bool {
    let is_alnum = |s: &str, front: bool| {
        (if front {
            s.chars().next()
        } else {
            s.chars().next_back()
        })
        .is_some_and(|c| c.is_ascii_alphanumeric())
    };
    haystack_lower.match_indices(needle).any(|(idx, _)| {
        if is_alnum(&haystack_lower[..idx], false) {
            return false;
        }
        let rest = &haystack_lower[idx + needle.len()..];
        !is_alnum(rest, true)
            || (allow_plural_s && rest.strip_prefix('s').is_some_and(|r| !is_alnum(r, true)))
    })
}

fn parse_feed_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) =
        DateTime::parse_from_rfc2822(trimmed).or_else(|_| DateTime::parse_from_rfc3339(trimmed))
    {
        return Some(dt.with_timezone(&Utc));
    }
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
    if let Some((_, rest)) = trimmed.split_once(',').map(|(a, b)| (a, b.trim())) {
        if let Ok(dt) = DateTime::parse_from_str(rest, "%d %b %Y %H:%M:%S %z") {
            return Some(dt.with_timezone(&Utc));
        }
        for fmt in ["%d %b %Y %H:%M:%S GMT", "%d %b %Y %H:%M:%S UTC"] {
            if let Ok(ndt) = NaiveDateTime::parse_from_str(rest, fmt) {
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
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss_filters_non_wires_and_tags_material_keywords() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel>
            <item><guid>pr-1</guid><title>Viking Announces Positive Phase 2 Topline Data for VK2735</title><link>https://finance.yahoo.com/news/viking-pr-1</link><source>GlobeNewswire</source><pubDate>Thu, 03 Dec 2026 12:00:00 +0000</pubDate></item>
            <item><guid>blog-1</guid><title>3 Biotech Stocks to Buy Before FDA Approval</title><link>https://finance.yahoo.com/news/motley-fool</link><source>Motley Fool</source><pubDate>Thu, 03 Dec 2026 11:00:00 +0000</pubDate></item>
            <item><guid>pr-2</guid><title>Viking Appoints New VP of Investor Relations</title><link>https://finance.yahoo.com/news/viking-pr-2</link><source>Business Wire</source><pubDate>Thu, 03 Dec 2026 10:00:00 +0000</pubDate></item>
        </channel></rss>"#;
        let items = parse_feed_items(
            xml,
            AssetId::new(),
            false,
            "Yahoo RSS",
            &[
                "FDA".into(),
                "Phase".into(),
                "topline".into(),
                "hold".into(),
            ],
            Utc::now(),
        );
        assert_eq!(items.len(), 2);
        assert_eq!(
            (
                items[0].guid.as_str(),
                items[0].source.as_str(),
                items[0].is_material_pr
            ),
            ("pr-1", "GlobeNewswire", true)
        );
        assert_eq!(
            (
                items[1].guid.as_str(),
                items[1].source.as_str(),
                items[1].is_material_pr
            ),
            ("pr-2", "Business Wire", false)
        );
    }

    #[test]
    fn direct_ir_atom_feed_keeps_all_items_and_uses_word_boundaries() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><feed xmlns="http://www.w3.org/2005/Atom">
            <entry><id>ir-1</id><title>Company Reports Shareholder Meeting Results</title><link href="https://ir.example.com/pr/1" /><updated>2026-12-04T09:30:00Z</updated></entry>
            <entry><id>ir-2</id><title>FDA Lifts Clinical Hold on Phase 1 Trial</title><link href="https://ir.example.com/pr/2" /><updated>2026-12-04T10:30:00Z</updated></entry>
        </feed>"#;
        let items = parse_feed_items(
            xml,
            AssetId::new(),
            true,
            "Company IR",
            &["FDA".into(), "hold".into()],
            Utc::now(),
        );
        assert_eq!(items.len(), 2);
        assert!(!items[0].is_material_pr && items[1].is_material_pr);
        assert_eq!(items[0].url.as_deref(), Some("https://ir.example.com/pr/1"));
    }

    #[test]
    fn parser_hardening_rns_entities_atom_links_media_xss_and_dates() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/"><channel>
            <item><guid>blog-returns</guid><title>Why This Biotech Stock Returns Concerns Investors</title><link>https://example.com/blog</link><source>Motley Fool</source><pubDate>Thu, 03 Dec 2026 11:00:00 +0000</pubDate></item>
            <item><guid>pr-entities</guid><title>Acme Reports R&amp;D Update &mdash; Phase 2 Trial</title><link>javascript:alert(1)</link><source>RNS</source><media:content><media:title>Photo Caption</media:title></media:content><pubDate>not-a-valid-date</pubDate></item>
        </channel></rss>"#;
        let (asset_id, keywords, now) = (AssetId::new(), vec!["trial".into()], Utc::now());
        let items = parse_feed_items_checked(xml, asset_id, false, "Yahoo RSS", &keywords, now)
            .expect("valid RSS");
        assert_eq!(items.len(), 1);
        assert_eq!(
            (
                items[0].guid.as_str(),
                items[0].source.as_str(),
                items[0].title.as_str(),
                items[0].url.as_deref()
            ),
            (
                "pr-entities",
                "RNS",
                "Acme Reports R&D Update — Phase 2 Trial",
                None
            )
        );
        assert_eq!(
            (items[0].published_at, items[0].is_material_pr),
            (DateTime::<Utc>::UNIX_EPOCH, true)
        );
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

        let atom = r#"<?xml version="1.0" encoding="UTF-8"?><feed xmlns="http://www.w3.org/2005/Atom"><entry>
            <id>atom-1</id><title>Direct IR Announcement</title><author><name>GlobeNewswire</name></author>
            <link rel="self" href="https://ir.example.com/self" /><link rel="alternate" href="https://ir.example.com/article" />
            <updated>2026-12-04T10:00:00Z</updated><published>2026-01-15T08:00:00Z</published>
        </entry></feed>"#;
        let atom_items =
            parse_feed_items_checked(atom, asset_id, false, "Yahoo RSS", &[], now).expect("atom");
        assert_eq!(
            (
                atom_items.len(),
                atom_items[0].source.as_str(),
                atom_items[0].url.as_deref()
            ),
            (1, "GlobeNewswire", Some("https://ir.example.com/article"))
        );
        assert_eq!(
            atom_items[0].published_at.format("%Y-%m-%d").to_string(),
            "2026-01-15"
        );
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
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel>
            <item><guid isPermaLink="false">gnews-1</guid><title>Late-Breaking Cretostimogene Data at ASCO GI Reinforces Clinical Benefit - GlobeNewswire</title><link>https://news.google.com/rss/articles/abc1</link><pubDate>Fri, 04 Dec 2026 08:00:00 GMT</pubDate><description>&lt;a href="https://news.google.com/rss/articles/abc1"&gt;Late-Breaking...&lt;/a&gt; GlobeNewswire</description><source url="https://www.globenewswire.com">GlobeNewswire</source></item>
            <item><guid isPermaLink="false">gnews-2</guid><title>CG Oncology Receives FDA Fast Track and Orphan Drug Designations - Business Wire</title><link>https://news.google.com/rss/articles/abc2</link><pubDate>Thu, 03 Dec 2026 12:00:00 GMT</pubDate><source url="https://www.businesswire.com">Business Wire</source></item>
            <item><guid isPermaLink="false">gnews-3</guid><title>CGON Stock Alert: Halper Sadeh LLC Investigates CG Oncology, Inc. for Potential Breaches - Business Wire</title><link>https://news.google.com/rss/articles/abc3</link><pubDate>Wed, 02 Dec 2026 12:00:00 GMT</pubDate><source url="https://www.businesswire.com">Business Wire</source></item>
            <item><guid isPermaLink="false">gnews-4</guid><title>Schrodinger Reports Third Quarter 2026 Financial Results - Business Wire</title><link>https://news.google.com/rss/articles/abc4</link><pubDate>Tue, 01 Dec 2026 12:00:00 GMT</pubDate><source url="https://www.businesswire.com">Business Wire</source></item>
            <item><guid isPermaLink="false">gnews-5</guid><title>Global Bladder Cancer Drugs Market Size to Reach $18 Billion by 2032 - GlobeNewswire</title><link>https://news.google.com/rss/articles/abc5</link><pubDate>Mon, 30 Nov 2026 12:00:00 GMT</pubDate><source url="https://www.globenewswire.com">GlobeNewswire</source></item>
            <item><guid isPermaLink="false">gnews-6</guid><title>CG Oncology to Present Interim Poster Update at ESMO Congress - CG Oncology Investors</title><link>https://news.google.com/rss/articles/abc6</link><pubDate>Sun, 29 Nov 2026 12:00:00 GMT</pubDate><source url="https://investors.cgoncology.com">CG Oncology Investors</source></item>
            <item><guid isPermaLink="false">gnews-7</guid><title>CG Oncology Announces Patent Litigation Settlement with Rival - PR Newswire</title><link>https://news.google.com/rss/articles/abc7</link><pubDate>Sat, 28 Nov 2026 12:00:00 GMT</pubDate><source url="https://www.prnewswire.com">PR Newswire</source></item>
            <item><guid isPermaLink="false">gnews-8</guid><title>CG Oncology Stock Is Up 5% Today via Business Wire Commentary - Motley Fool</title><link>https://news.google.com/rss/articles/abc8</link><pubDate>Fri, 27 Nov 2026 12:00:00 GMT</pubDate><source url="https://www.fool.com">Motley Fool</source></item>
            <item><guid isPermaLink="false">gnews-9</guid><title>Cretostimogene Update Accepted for Oral Presentation - Investor Relations</title><link>https://news.google.com/rss/articles/abc9</link><pubDate>Thu, 26 Nov 2026 12:00:00 GMT</pubDate><source url="https://ir.cgoncology.com">Investor Relations</source></item>
        </channel></rss>"#;
        let keywords =
            crate::engine::alerts::parse_pr_keywords(crate::domain::alerts::DEFAULT_PR_KEYWORDS);
        let items = parse_google_news_wire_items(
            xml,
            AssetId::new(),
            "CG Oncology, Inc.",
            "CGON",
            &keywords,
            Utc::now(),
        )
        .expect("valid Google News RSS");
        let guids: Vec<_> = items.iter().map(|i| i.guid.as_str()).collect();
        assert_eq!(
            guids,
            vec!["gnews-1", "gnews-2", "gnews-6", "gnews-7", "gnews-9"]
        );
        assert_eq!(
            (
                items[0].title.as_str(),
                items[0].source.as_str(),
                items[0].is_material_pr
            ),
            (
                "Late-Breaking Cretostimogene Data at ASCO GI Reinforces Clinical Benefit",
                "GlobeNewswire",
                true
            )
        );
        assert_eq!(
            (
                items[1].title.as_str(),
                items[1].source.as_str(),
                items[1].is_material_pr
            ),
            (
                "CG Oncology Receives FDA Fast Track and Orphan Drug Designations",
                "Business Wire",
                true
            )
        );
        assert_eq!(
            (
                items[2].title.as_str(),
                items[2].source.as_str(),
                items[2].is_material_pr
            ),
            (
                "CG Oncology to Present Interim Poster Update at ESMO Congress",
                "CG Oncology Investors",
                true
            )
        );
        assert_eq!(
            (items[3].title.as_str(), items[3].is_material_pr),
            (
                "CG Oncology Announces Patent Litigation Settlement with Rival",
                false
            )
        );
    }

    #[test]
    fn company_name_cleaning_query_builder_and_keyword_boundaries() {
        for (raw, expected) in [
            ("Enliven Therapeutics, Inc.", "Enliven Therapeutics"),
            ("argenx SE", "argenx"),
            ("Genmab A/S", "Genmab"),
            ("Novo Nordisk A/S (ADR)", "Novo Nordisk"),
            ("Alphabet Inc. (Class A)", "Alphabet"),
            ("Eli Lilly and Company", "Eli Lilly and Company"),
        ] {
            assert_eq!(clean_company_name(raw), expected);
        }
        let named_url = build_google_news_wire_url("Nuvalent, Inc.", "NUVL", "NUVL").unwrap();
        assert!(
            named_url.contains("news.google.com/rss/search?q=")
                && named_url.contains("%22Nuvalent%22")
                && named_url.contains("globenewswire.com")
        );
        let stub_url = build_google_news_wire_url("CAT", "CAT", "CAT").unwrap();
        assert!(stub_url.contains("%22CAT%22") && stub_url.contains("NASDAQ"));
        let non_us = build_google_news_wire_url("AZN.L", "AZN.L", "AZN.L").unwrap();
        assert!(non_us.contains("%22AZN%22") && !non_us.contains("NASDAQ"));
        assert_eq!(
            normalize_title_key("Schrödinger Announces Q3 Results!"),
            "schrödinger announces q3 results"
        );

        let kw =
            crate::engine::alerts::parse_pr_keywords(crate::domain::alerts::DEFAULT_PR_KEYWORDS);
        assert!(!matches_material_keywords(
            "Company Reports Strong Cash Balance and Email Update",
            "",
            &kw
        ));
        assert!(!matches_material_keywords(
            "Imposter Syndrome Workshop for Commercial Staff",
            "",
            &kw
        ));
        assert!(matches_material_keywords(
            "Oral Presentation Accepted for ASH 2026 Annual Meeting",
            "",
            &kw
        ));
        assert!(matches_material_keywords(
            "EMA CHMP Issues Positive Opinion and RMAT Update",
            "",
            &kw
        ));

        assert!(is_relevant_to_company(
            "Vertex to Acquire Crinetics Pharmaceuticals",
            "Business Wire",
            None,
            "Crinetics Pharmaceuticals, Inc.",
            "CRNX"
        ));
        assert!(is_relevant_to_company(
            "Lilly Announces Positive Phase 3 Tirzepatide Results",
            "PR Newswire",
            None,
            "Eli Lilly and Company",
            "LLY"
        ));
        assert!(!is_relevant_to_company(
            "Acme Pharma Reports Third Quarter Financial Results",
            "Business Wire",
            None,
            "Arm Holdings plc",
            "ARM"
        ));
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
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel>
            <item><guid>pdufa-1</guid><title>Agios Announces New PDUFA Goal Date of February 1, 2027, for Mitapivat Sickle Cell Disease sNDA - GlobeNewswire</title><link>https://news.google.com/rss/articles/p1</link><pubDate>Fri, 30 Oct 2026 12:00:00 GMT</pubDate><source url="https://www.globenewswire.com">GlobeNewswire</source></item>
            <item><guid>pdufa-2</guid><title>FDA Grants Priority Review to Insmed's sNDA for ARIKAYCE with PDUFA Target Action Date of January 28, 2027 - Business Wire</title><link>https://news.google.com/rss/articles/p2</link><pubDate>Mon, 21 Sep 2026 12:00:00 GMT</pubDate><source url="https://www.businesswire.com">Business Wire</source></item>
            <item><guid>pdufa-past</guid><title>Scholar Rock Announces FDA Review of BLA with PDUFA Date of September 30, 2026 - Business Wire</title><link>https://news.google.com/rss/articles/p3</link><pubDate>Fri, 07 Aug 2026 12:00:00 GMT</pubDate><source url="https://www.businesswire.com">Business Wire</source></item>
            <item><guid>pdufa-blog</guid><title>3 Biotech Stocks Ahead of February 1, 2027 PDUFA Date - Motley Fool</title><link>https://news.google.com/rss/articles/p4</link><pubDate>Fri, 30 Oct 2026 12:00:00 GMT</pubDate><source url="https://www.fool.com">Motley Fool</source></item>
        </channel></rss>"#;
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let events = parse_pdufa_wire_items(xml, today, Utc::now()).expect("valid RSS");
        assert_eq!(events.len(), 2);
        assert_eq!(
            (
                events[0].company_name.as_str(),
                events[0].pdufa_date,
                events[0].application_type.as_deref()
            ),
            (
                "Agios",
                NaiveDate::from_ymd_opt(2027, 2, 1).unwrap(),
                Some("sNDA")
            )
        );
        assert_eq!(
            (
                events[1].company_name.as_str(),
                events[1].pdufa_date,
                events[1].application_type.as_deref()
            ),
            (
                "Insmed",
                NaiveDate::from_ymd_opt(2027, 1, 28).unwrap(),
                Some("sNDA")
            )
        );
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
        assert_eq!(
            extract_exchange_ticker(
                "Nuvalent (NASDAQ: NUVL) Announces Late-Breaking Oral at ASCO 2027"
            ),
            Some("NUVL".into())
        );
        assert_eq!(
            extract_exchange_ticker("Eli Lilly (NYSE: LLY) to Present Phase 3 Data"),
            Some("LLY".into())
        );
        assert_eq!(
            extract_exchange_ticker("Private Bio (Series B) Announces Data"),
            None
        );

        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel>
          <item><title>Nuvalent (NASDAQ: NUVL) Announces Late-Breaking Oral Presentation at ASCO 2027 on June 2, 2027 - GlobeNewswire</title><link>https://www.globenewswire.com/news-release/nuvl-asco-2027</link><pubDate>Thu, 24 Dec 2026 12:00:00 GMT</pubDate><source url="https://www.globenewswire.com">GlobeNewswire</source></item>
          <item><title>Celldex Therapeutics to Present Phase 2 Clinical Data at ESMO 2027 - Business Wire</title><link>https://www.businesswire.com/news/cldx-esmo-2027</link><pubDate>Thu, 24 Dec 2026 11:00:00 GMT</pubDate><source url="https://www.businesswire.com">Business Wire</source></item>
          <item><title>Shareholder Alert: Law Firm Investigates ASCO Presentation Claims - PR Newswire</title><link>https://www.prnewswire.com/news/spam</link><pubDate>Thu, 24 Dec 2026 10:00:00 GMT</pubDate><source url="https://www.prnewswire.com">PR Newswire</source></item>
          <item><title>OldCo to Present Poster at ASCO 2025 on June 1, 2025 - GlobeNewswire</title><link>https://www.globenewswire.com/news-release/old</link><pubDate>Thu, 24 Dec 2026 09:00:00 GMT</pubDate><source url="https://www.globenewswire.com">GlobeNewswire</source></item>
        </channel></rss>"#;
        let events = parse_conference_wire_items(xml, today, Utc::now()).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(
            (
                events[0].company_name.as_str(),
                events[0].ticker.as_deref(),
                events[0].conference_name.as_str(),
                events[0].presentation_type.as_deref()
            ),
            ("Nuvalent", Some("NUVL"), "ASCO", Some("Late-Breaking Oral"))
        );
        assert_eq!(
            (events[0].event_date, events[0].date_precision),
            (
                NaiveDate::from_ymd_opt(2027, 6, 2).unwrap(),
                DatePrecision::Exact
            )
        );
        assert_eq!(
            (
                events[1].company_name.as_str(),
                events[1].ticker.as_deref(),
                events[1].conference_name.as_str(),
                events[1].date_precision,
                events[1].date_label.as_str()
            ),
            (
                "Celldex Therapeutics",
                None,
                "ESMO",
                DatePrecision::Month,
                "Sep 2027"
            )
        );
        assert_eq!(
            events[1].event_date,
            NaiveDate::from_ymd_opt(2027, 9, 30).unwrap()
        );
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
