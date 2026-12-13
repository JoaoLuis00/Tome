//! Free Europe PMC REST API provider
//! (`https://www.ebi.ac.uk/europepmc/webservices/rest/search`) for searching
//! and syncing PubMed, PMC, bioRxiv, and medRxiv papers by drug, target, or NCT ID.

use std::time::{Duration, Instant};

use chrono::NaiveDate;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::domain::target_biology::{LiteratureSearchHit, PublicationSource};
use crate::domain::translational_forensics::MethodsHint;
use crate::research_data::{BoxFuture, LiteratureProvider, ResearchDataError};

const EUROPE_PMC_SEARCH_URL: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest/search";
const EUROPE_PMC_REST_BASE: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest";
const MIN_REQUEST_INTERVAL: Duration = Duration::from_millis(200);
const DEFAULT_USER_AGENT: &str = "Tome/0.1 (+https://github.com/JoaoLuis00/Tome)";
const MAX_ABSTRACT_CHARS: usize = 3_000;

/// Rate-limited Europe PMC REST client implementing [`LiteratureProvider`].
pub struct EuropePmcProvider {
    client: reqwest::Client,
    endpoint: String,
    last_request: Mutex<Option<Instant>>,
}

impl Default for EuropePmcProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl EuropePmcProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("failed to construct reqwest HTTP client");
        Self {
            client,
            endpoint: EUROPE_PMC_SEARCH_URL.to_string(),
            last_request: Mutex::new(None),
        }
    }

    async fn wait_rate_limit(&self) {
        let mut last = self.last_request.lock().await;
        if let Some(prev) = *last {
            let elapsed = prev.elapsed();
            if elapsed < MIN_REQUEST_INTERVAL {
                tokio::time::sleep(MIN_REQUEST_INTERVAL - elapsed).await;
            }
        }
        *last = Some(Instant::now());
    }

    fn default_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_USER_AGENT));
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers
    }
}

impl LiteratureProvider for EuropePmcProvider {
    fn provider_key(&self) -> &'static str {
        "europe_pmc"
    }

    fn search_papers<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<LiteratureSearchHit>, ResearchDataError>> {
        let q = query.trim().to_string();
        let page_size = limit.clamp(1, 50);
        Box::pin(async move {
            if q.is_empty() {
                return Ok(Vec::new());
            }
            self.wait_rate_limit().await;

            let url = reqwest::Url::parse_with_params(
                &self.endpoint,
                &[
                    ("query", q.as_str()),
                    ("resultType", "core"),
                    ("format", "json"),
                    ("pageSize", &page_size.to_string()),
                    ("sort", "P_PDATE_D desc"),
                ],
            )
            .map_err(|e| ResearchDataError::FetchFailed {
                provider: "europe_pmc".into(),
                reason: format!("invalid query URL: {e}"),
            })?;

            let resp = self
                .client
                .get(url)
                .headers(Self::default_headers())
                .send()
                .await
                .map_err(|e| ResearchDataError::FetchFailed {
                    provider: "europe_pmc".into(),
                    reason: format!("request failed: {e}"),
                })?;

            let status = resp.status();
            if status.as_u16() == 429 {
                return Err(ResearchDataError::ProviderUnavailable(
                    "europe_pmc rate limited (HTTP 429)".into(),
                ));
            }
            if !status.is_success() {
                let body = resp.text().await.unwrap_or_default();
                return Err(ResearchDataError::FetchFailed {
                    provider: "europe_pmc".into(),
                    reason: format!("HTTP {}: {}", status.as_u16(), truncate(&body, 240)),
                });
            }

            let body: Value = resp
                .json()
                .await
                .map_err(|e| ResearchDataError::FetchFailed {
                    provider: "europe_pmc".into(),
                    reason: format!("invalid JSON: {e}"),
                })?;

            parse_europe_pmc_response(&body)
        })
    }

    fn fetch_oa_methods_hints<'a>(
        &'a self,
        pmcid: Option<&'a str>,
        fallback_abstract: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(String, Vec<MethodsHint>), ResearchDataError>> {
        let pmcid_opt = pmcid
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_uppercase());
        let abstract_opt = fallback_abstract
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        Box::pin(async move {
            if let Some(ref cid) = pmcid_opt {
                self.wait_rate_limit().await;
                let url = format!("{EUROPE_PMC_REST_BASE}/{cid}/fullTextXML");
                if let Ok(resp) = self
                    .client
                    .get(&url)
                    .header(USER_AGENT, HeaderValue::from_static(DEFAULT_USER_AGENT))
                    .header(
                        ACCEPT,
                        HeaderValue::from_static("application/xml, text/xml"),
                    )
                    .send()
                    .await
                    && resp.status().is_success()
                    && let Ok(xml) = resp.text().await
                {
                    let hints = extract_methods_hints_from_xml(&xml);
                    if !hints.is_empty() {
                        return Ok(("full_text_xml".to_string(), hints));
                    }
                }
            }

            if let Some(ref abs) = abstract_opt {
                let hints = extract_methods_hints_from_text(abs);
                if !hints.is_empty() {
                    return Ok(("abstract_fallback".to_string(), hints));
                }
            }

            Ok(("unavailable".to_string(), Vec::new()))
        })
    }
}

/// Extract randomization, blinding, sample-size, and PK/PD method sentences from
/// a Europe PMC open-access `fullTextXML` payload.
pub fn extract_methods_hints_from_xml(xml: &str) -> Vec<MethodsHint> {
    let lower = xml.to_ascii_lowercase();
    // Prefer the <sec ...methods...> slice when present, otherwise fall back to entire body.
    let slice = if let Some(idx) = lower.find("methods") {
        let start = idx.saturating_sub(80);
        let end = (idx + 24_000).min(xml.len());
        let mut s = start;
        while s < xml.len() && !xml.is_char_boundary(s) {
            s += 1;
        }
        let mut e = end;
        while e > s && !xml.is_char_boundary(e) {
            e -= 1;
        }
        &xml[s..e]
    } else {
        xml
    };

    let plain = strip_inline_html(slice);
    extract_methods_hints_from_text(&plain)
}

/// Pure sentence-level extractor for randomization, blinding, sample-size, and PK methods hints.
pub fn extract_methods_hints_from_text(text: &str) -> Vec<MethodsHint> {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return Vec::new();
    }

    let rules: [(&str, &[&str]); 4] = [
        (
            "randomization",
            &["randomiz", "randomis", "randomly assigned", "1:1", "2:1"],
        ),
        (
            "blinding",
            &[
                "blinded",
                "double-blind",
                "masked",
                "placebo-controlled",
                "sham-controlled",
            ],
        ),
        (
            "sample_size",
            &[
                "sample size",
                "power",
                "80% power",
                "90% power",
                "n =",
                "n=",
                "mice per group",
                "patients were enrolled",
            ],
        ),
        (
            "pk_pd",
            &[
                "pharmacokinetic",
                "cmin",
                "cmax",
                "ic50",
                "ic90",
                "half-life",
                "trough",
                "unbound",
                "auc",
                "target engagement",
            ],
        ),
    ];

    let mut out: Vec<MethodsHint> = Vec::new();
    let mut seen_categories = std::collections::HashSet::new();

    for sentence in normalized.split(['.', ';']) {
        let s = sentence.trim();
        if s.len() < 20 {
            continue;
        }
        let lower = s.to_ascii_lowercase();
        for (cat, keywords) in &rules {
            if seen_categories.contains(*cat) {
                continue;
            }
            if keywords.iter().any(|kw| lower.contains(kw)) {
                seen_categories.insert(*cat);
                out.push(MethodsHint {
                    category: (*cat).to_string(),
                    excerpt: truncate(s, 260),
                });
                break;
            }
        }
        if out.len() >= 4 {
            break;
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Pure JSON Parser (unit-tested offline)
// ---------------------------------------------------------------------------

pub(crate) fn parse_europe_pmc_response(
    body: &Value,
) -> Result<Vec<LiteratureSearchHit>, ResearchDataError> {
    let Some(results) = body.pointer("/resultList/result").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };

    let mut out = Vec::new();
    for item in results {
        let raw_title = item
            .get("title")
            .and_then(Value::as_str)
            .map(strip_inline_html)
            .unwrap_or_default();
        if raw_title.is_empty() {
            continue;
        }

        let raw_source = item
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let raw_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        let pmid = non_empty_str(item.get("pmid"));
        let pmcid = non_empty_str(item.get("pmcid"));
        let doi = non_empty_str(item.get("doi"));

        let publisher = non_empty_str(item.pointer("/bookOrReportDetails/publisher"))
            .or_else(|| non_empty_str(item.pointer("/journalInfo/journal/title")))
            .or_else(|| non_empty_str(item.pointer("/journalInfo/journal/medlineAbbreviation")));

        let source = classify_source(item, raw_source, publisher.as_deref(), doi.as_deref());
        let is_preprint = source.is_preprint();

        let external_key = if let Some(ref p) = pmid {
            format!("pmid:{p}")
        } else if let Some(ref d) = doi {
            format!("doi:{}", d.to_ascii_lowercase())
        } else if let Some(ref c) = pmcid {
            format!("pmcid:{}", c.to_ascii_uppercase())
        } else if !raw_source.is_empty() && !raw_id.is_empty() {
            format!(
                "epmc:{}:{}",
                raw_source.to_ascii_lowercase(),
                raw_id.to_ascii_lowercase()
            )
        } else {
            continue;
        };

        let authors = item
            .get("authorString")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();

        let pub_year = item.get("pubYear").and_then(|v| {
            v.as_str()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .or_else(|| v.as_i64().and_then(|n| i32::try_from(n).ok()))
        });

        let published_date = parse_epmc_date(item.get("firstPublicationDate"))
            .or_else(|| parse_epmc_date(item.get("electronicPublicationDate")));

        let abstract_text = item
            .get("abstractText")
            .and_then(Value::as_str)
            .map(strip_inline_html)
            .filter(|s| !s.is_empty())
            .map(|s| truncate(&s, MAX_ABSTRACT_CHARS));

        let cited_by_count = item
            .get("citedByCount")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0);

        let is_open_access = item
            .get("isOpenAccess")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("Y"));

        let url = pick_paper_url(
            item,
            pmid.as_deref(),
            pmcid.as_deref(),
            doi.as_deref(),
            raw_source,
            raw_id,
        );

        out.push(LiteratureSearchHit {
            external_key,
            pmid,
            pmcid,
            doi,
            source,
            title: raw_title,
            authors,
            journal: publisher,
            pub_year,
            published_date,
            abstract_text,
            cited_by_count,
            is_open_access,
            is_preprint,
            url,
        });
    }

    Ok(out)
}

fn parse_epmc_date(val: Option<&Value>) -> Option<NaiveDate> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
}

fn classify_source(
    item: &Value,
    raw_source: &str,
    publisher: Option<&str>,
    _doi: Option<&str>,
) -> PublicationSource {
    let pub_lower = publisher.unwrap_or_default().to_ascii_lowercase();

    if pub_lower.contains("biorxiv") {
        return PublicationSource::BioRxiv;
    }
    if pub_lower.contains("medrxiv") {
        return PublicationSource::MedRxiv;
    }
    if let Some(urls) = item
        .pointer("/fullTextUrlList/fullTextUrl")
        .and_then(Value::as_array)
    {
        for u in urls {
            if let Some(url) = u.get("url").and_then(Value::as_str) {
                let lower = url.to_ascii_lowercase();
                if lower.contains("biorxiv.org") {
                    return PublicationSource::BioRxiv;
                }
                if lower.contains("medrxiv.org") {
                    return PublicationSource::MedRxiv;
                }
            }
        }
    }
    if raw_source.eq_ignore_ascii_case("PPR") {
        return PublicationSource::Preprint;
    }
    match raw_source.to_ascii_uppercase().as_str() {
        "MED" => PublicationSource::PubMed,
        "PMC" => PublicationSource::Pmc,
        _ => PublicationSource::Other,
    }
}

fn pick_paper_url(
    item: &Value,
    pmid: Option<&str>,
    pmcid: Option<&str>,
    doi: Option<&str>,
    raw_source: &str,
    raw_id: &str,
) -> Option<String> {
    if let Some(urls) = item
        .pointer("/fullTextUrlList/fullTextUrl")
        .and_then(Value::as_array)
    {
        if let Some(open_url) = urls.iter().find_map(|u| {
            let code = u
                .get("availabilityCode")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if code.eq_ignore_ascii_case("OA") || code.eq_ignore_ascii_case("F") {
                non_empty_str(u.get("url"))
            } else {
                None
            }
        }) {
            return Some(open_url);
        }
        if let Some(first_url) = urls.iter().find_map(|u| non_empty_str(u.get("url"))) {
            return Some(first_url);
        }
    }
    if let Some(d) = doi {
        return Some(format!("https://doi.org/{d}"));
    }
    if let Some(p) = pmid {
        return Some(format!("https://pubmed.ncbi.nlm.nih.gov/{p}/"));
    }
    if let Some(c) = pmcid {
        return Some(format!("https://europepmc.org/article/PMC/{c}"));
    }
    if !raw_source.is_empty() && !raw_id.is_empty() {
        return Some(format!(
            "https://europepmc.org/article/{raw_source}/{raw_id}"
        ));
    }
    None
}

fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Strip inline HTML tags Europe PMC occasionally returns in titles/abstracts
/// (e.g. `<i>`, `<sub>`, `<h4>`) while preserving scientific `<` / `>` inequalities
/// such as `p < 0.001` or `IC50 < 10 nM and > 90%`.
fn strip_inline_html(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            let after_lt = i + 1;
            let starts_tag = if after_lt < bytes.len() {
                if bytes[after_lt] == b'/' {
                    after_lt + 1 < bytes.len() && bytes[after_lt + 1].is_ascii_alphabetic()
                } else {
                    bytes[after_lt].is_ascii_alphabetic()
                }
            } else {
                false
            };

            if starts_tag && let Some(rel_end) = raw[after_lt..].find('>') {
                let tag_body = &raw[after_lt..after_lt + rel_end];
                // Make sure this looks like a real tag (no nested '<' before '>')
                if !tag_body.contains('<') {
                    let tag_name = tag_body
                        .trim_start_matches('/')
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if matches!(
                        tag_name.as_str(),
                        "h1" | "h2"
                            | "h3"
                            | "h4"
                            | "h5"
                            | "h6"
                            | "p"
                            | "br"
                            | "div"
                            | "li"
                            | "tr"
                            | "td"
                            | "th"
                            | "sec"
                            | "title"
                    ) {
                        out.push(' ');
                    }
                    i = after_lt + rel_end + 1;
                    continue;
                }
            }
        }

        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    let decoded = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_pubmed_and_preprint_results_offline() {
        let payload = json!({
            "resultList": {
                "result": [
                    {
                        "id": "43003982",
                        "source": "MED",
                        "pmid": "43003982",
                        "doi": "10.1038/s41571-026-01233-z",
                        "title": "Divarasib outperforms first-generation <i>KRAS</i>-G12C inhibitors.",
                        "authorString": "Romero D.",
                        "journalInfo": {
                            "journal": {
                                "title": "Nature Reviews Clinical Oncology"
                            }
                        },
                        "pubYear": "2026",
                        "firstPublicationDate": "2026-11-09",
                        "abstractText": "<h4>Background</h4> Strong ORR in NSCLC.",
                        "citedByCount": 14,
                        "isOpenAccess": "N",
                        "fullTextUrlList": {
                            "fullTextUrl": [
                                {"availabilityCode": "S", "url": "https://doi.org/10.1038/s41571-026-01233-z"}
                            ]
                        }
                    },
                    {
                        "id": "PPR900123",
                        "source": "PPR",
                        "doi": "10.1101/2026.04.01.123456",
                        "title": "Preclinical characterization of novel KRAS degrader",
                        "authorString": "Lee K, Patel R.",
                        "bookOrReportDetails": {"publisher": "bioRxiv"},
                        "pubYear": "2026",
                        "citedByCount": 2,
                        "isOpenAccess": "Y"
                    }
                ]
            }
        });

        let hits = parse_europe_pmc_response(&payload).unwrap();
        assert_eq!(hits.len(), 2);

        assert_eq!(hits[0].external_key, "pmid:43003982");
        assert_eq!(hits[0].source, PublicationSource::PubMed);
        assert!(!hits[0].is_preprint);
        assert_eq!(
            hits[0].title,
            "Divarasib outperforms first-generation KRAS-G12C inhibitors."
        );
        assert_eq!(
            hits[0].abstract_text.as_deref(),
            Some("Background Strong ORR in NSCLC.")
        );
        assert_eq!(hits[0].cited_by_count, 14);

        assert_eq!(hits[1].external_key, "doi:10.1101/2026.04.01.123456");
        assert_eq!(hits[1].source, PublicationSource::BioRxiv);
        assert!(hits[1].is_preprint);
        assert!(hits[1].is_open_access);
        assert_eq!(
            hits[1].url.as_deref(),
            Some("https://doi.org/10.1101/2026.04.01.123456")
        );
    }

    #[test]
    fn strip_inline_html_preserves_inequalities_and_spacing() {
        assert_eq!(
            strip_inline_html("<h4>Background</h4>Significant PFS gain (p < 0.001, HR 0.42)."),
            "Background Significant PFS gain (p < 0.001, HR 0.42)."
        );
        assert_eq!(
            strip_inline_html("Potency <i>IC<sub>50</sub></i> < 10 nM &amp; > 90% inhibition."),
            "Potency IC50 < 10 nM & > 90% inhibition."
        );
        assert_eq!(
            strip_inline_html("p &lt; 0.05 &gt; baseline"),
            "p < 0.05 > baseline"
        );
    }

    #[test]
    fn parses_date_and_publisher_fallbacks_when_primary_blank() {
        let payload = json!({
            "resultList": {
                "result": [
                    {
                        "id": "PPR999",
                        "source": "PPR",
                        "doi": "10.1101/2026.05.05.000001",
                        "title": "Fallback test",
                        "bookOrReportDetails": {"publisher": "  "},
                        "journalInfo": {"journal": {"title": "Journal of Testing"}},
                        "firstPublicationDate": "",
                        "electronicPublicationDate": "2026-05-06",
                        "fullTextUrlList": {
                            "fullTextUrl": [
                                {"availabilityCode": "OA", "url": "https://www.medrxiv.org/content/10.1101/2026.05.05.000001"}
                            ]
                        }
                    }
                ]
            }
        });
        let hits = parse_europe_pmc_response(&payload).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].journal.as_deref(), Some("Journal of Testing"));
        assert_eq!(hits[0].published_date, NaiveDate::from_ymd_opt(2026, 5, 6));
        assert_eq!(hits[0].source, PublicationSource::MedRxiv);
    }

    #[test]
    fn extracts_oa_methods_hints_from_xml_and_degrades_gracefully() {
        let xml = r#"<article><body><sec sec-type="methods"><title>Methods</title>
            <p>Subjects were randomly assigned 1:1 to active or placebo in a double-blind design.
            Sample size of n = 120 provided 90% power for the primary endpoint.
            Unbound trough Cmin exceeded cellular IC90 across the dosing interval.</p>
            </sec></body></article>"#;
        let hints = extract_methods_hints_from_xml(xml);
        let cats: Vec<&str> = hints.iter().map(|h| h.category.as_str()).collect();
        assert!(cats.contains(&"randomization"));
        assert!(cats.contains(&"sample_size"));
        assert!(cats.contains(&"pk_pd"));

        let empty = extract_methods_hints_from_text("Short text.");
        assert!(empty.is_empty());
    }

    #[tokio::test]
    #[ignore = "live network test against ebi.ac.uk Europe PMC REST API"]
    async fn live_europe_pmc_kras_search() {
        let provider = EuropePmcProvider::new();
        let hits = provider.search_papers("KRAS G12C", 5).await.unwrap();
        assert!(!hits.is_empty());
        assert!(!hits[0].title.is_empty());
    }
}
