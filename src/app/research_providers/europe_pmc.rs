//! Free Europe PMC REST API provider for PubMed, PMC, bioRxiv, and medRxiv papers.

use std::collections::HashSet;

use chrono::NaiveDate;
use reqwest::header::{ACCEPT, HeaderValue};
use serde_json::Value;

use super::http::{
    DEFAULT_USER_AGENT, ThrottledClient, non_empty_str, strip_inline_html,
    truncate_ellipsis as truncate, url_with_params,
};
use crate::domain::target_biology::{LiteratureSearchHit, PublicationSource};
use crate::domain::translational_forensics::MethodsHint;
use crate::research_data::{BoxFuture, LiteratureProvider, ResearchDataError};

const EUROPE_PMC_SEARCH_URL: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest/search";
const EUROPE_PMC_REST_BASE: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest";
const MAX_ABSTRACT_CHARS: usize = 3_000;

pub struct EuropePmcProvider {
    http: ThrottledClient,
    endpoint: String,
}

impl Default for EuropePmcProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl EuropePmcProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("europe_pmc", DEFAULT_USER_AGENT, 30, 200),
            endpoint: EUROPE_PMC_SEARCH_URL.to_string(),
        }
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
        let page_str = limit.clamp(1, 50).to_string();
        Box::pin(async move {
            if q.is_empty() {
                return Ok(Vec::new());
            }
            let url = url_with_params(
                "europe_pmc",
                &self.endpoint,
                &[
                    ("query", &q),
                    ("resultType", "core"),
                    ("format", "json"),
                    ("pageSize", &page_str),
                    ("sort", "P_PDATE_D desc"),
                ],
            )?;
            parse_europe_pmc_response(&self.http.get_json(&url).await?)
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
                self.http.throttle().await;
                let url = format!("{EUROPE_PMC_REST_BASE}/{cid}/fullTextXML");
                if let Ok(resp) = self
                    .http
                    .client()
                    .get(&url)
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
                        return Ok(("full_text_xml".into(), hints));
                    }
                }
            }
            if let Some(ref abs) = abstract_opt {
                let hints = extract_methods_hints_from_text(abs);
                if !hints.is_empty() {
                    return Ok(("abstract_fallback".into(), hints));
                }
            }
            Ok(("unavailable".into(), Vec::new()))
        })
    }
}

pub fn extract_methods_hints_from_xml(xml: &str) -> Vec<MethodsHint> {
    let slice = if let Some(idx) = xml.to_ascii_lowercase().find("methods") {
        let mut s = idx.saturating_sub(80);
        while s < xml.len() && !xml.is_char_boundary(s) {
            s += 1;
        }
        let mut e = (idx + 24_000).min(xml.len());
        while e > s && !xml.is_char_boundary(e) {
            e -= 1;
        }
        &xml[s..e]
    } else {
        xml
    };
    extract_methods_hints_from_text(&strip_inline_html(slice))
}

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
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for s in normalized
        .split(['.', ';'])
        .map(str::trim)
        .filter(|s| s.len() >= 20)
    {
        let lower = s.to_ascii_lowercase();
        for (cat, kws) in rules {
            if !seen.contains(cat) && kws.iter().any(|kw| lower.contains(kw)) {
                seen.insert(cat);
                out.push(MethodsHint {
                    category: cat.into(),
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

pub(crate) fn parse_europe_pmc_response(
    body: &Value,
) -> Result<Vec<LiteratureSearchHit>, ResearchDataError> {
    let Some(results) = body.pointer("/resultList/result").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in results {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .map(strip_inline_html)
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        let raw_source = item
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let raw_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        let (pmid, pmcid, doi) = (
            non_empty_str(item.get("pmid")),
            non_empty_str(item.get("pmcid")),
            non_empty_str(item.get("doi")),
        );
        let journal = non_empty_str(item.pointer("/bookOrReportDetails/publisher"))
            .or_else(|| non_empty_str(item.pointer("/journalInfo/journal/title")))
            .or_else(|| non_empty_str(item.pointer("/journalInfo/journal/medlineAbbreviation")));
        let source = classify_source(item, raw_source, journal.as_deref());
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

        out.push(LiteratureSearchHit {
            external_key,
            url: pick_paper_url(
                item,
                pmid.as_deref(),
                pmcid.as_deref(),
                doi.as_deref(),
                raw_source,
                raw_id,
            ),
            pmid,
            pmcid,
            doi,
            source,
            title,
            authors: item
                .get("authorString")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string(),
            journal,
            pub_year: item.get("pubYear").and_then(|v| {
                v.as_str()
                    .and_then(|s| s.trim().parse().ok())
                    .or_else(|| v.as_i64().and_then(|n| i32::try_from(n).ok()))
            }),
            published_date: parse_epmc_date(item.get("firstPublicationDate"))
                .or_else(|| parse_epmc_date(item.get("electronicPublicationDate"))),
            abstract_text: item
                .get("abstractText")
                .and_then(Value::as_str)
                .map(strip_inline_html)
                .filter(|s| !s.is_empty())
                .map(|s| truncate(&s, MAX_ABSTRACT_CHARS)),
            cited_by_count: item
                .get("citedByCount")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            is_open_access: item
                .get("isOpenAccess")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("Y")),
            is_preprint,
        });
    }
    Ok(out)
}

fn parse_epmc_date(val: Option<&Value>) -> Option<NaiveDate> {
    non_empty_str(val).and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok())
}

fn classify_source(item: &Value, raw_source: &str, publisher: Option<&str>) -> PublicationSource {
    let pub_lower = publisher.unwrap_or_default().to_ascii_lowercase();
    if pub_lower.contains("biorxiv") {
        return PublicationSource::BioRxiv;
    }
    if pub_lower.contains("medrxiv") {
        return PublicationSource::MedRxiv;
    }
    for u in item
        .pointer("/fullTextUrlList/fullTextUrl")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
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
    let urls = item
        .pointer("/fullTextUrlList/fullTextUrl")
        .and_then(Value::as_array);
    urls.and_then(|arr| {
        arr.iter()
            .find_map(|u| {
                let code = u
                    .get("availabilityCode")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                (code.eq_ignore_ascii_case("OA") || code.eq_ignore_ascii_case("F"))
                    .then(|| non_empty_str(u.get("url")))
                    .flatten()
            })
            .or_else(|| arr.iter().find_map(|u| non_empty_str(u.get("url"))))
    })
    .or_else(|| doi.map(|d| format!("https://doi.org/{d}")))
    .or_else(|| pmid.map(|p| format!("https://pubmed.ncbi.nlm.nih.gov/{p}/")))
    .or_else(|| pmcid.map(|c| format!("https://europepmc.org/article/PMC/{c}")))
    .or_else(|| {
        (!raw_source.is_empty() && !raw_id.is_empty())
            .then(|| format!("https://europepmc.org/article/{raw_source}/{raw_id}"))
    })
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
                        "journalInfo": { "journal": { "title": "Nature Reviews Clinical Oncology" } },
                        "pubYear": "2026",
                        "firstPublicationDate": "2026-11-09",
                        "abstractText": "<h4>Background</h4> Strong ORR in NSCLC.",
                        "citedByCount": 14,
                        "isOpenAccess": "N",
                        "fullTextUrlList": { "fullTextUrl": [{ "availabilityCode": "S", "url": "https://doi.org/10.1038/s41571-026-01233-z" }] }
                    },
                    {
                        "id": "PPR900123",
                        "source": "PPR",
                        "doi": "10.1101/2026.04.01.123456",
                        "title": "Preclinical characterization of novel KRAS degrader",
                        "authorString": "Lee K, Patel R.",
                        "bookOrReportDetails": { "publisher": "bioRxiv" },
                        "pubYear": "2026",
                        "citedByCount": 2,
                        "isOpenAccess": "Y"
                    }
                ]
            }
        });
        let hits = parse_europe_pmc_response(&payload).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(
            (
                hits[0].external_key.as_str(),
                hits[0].source,
                hits[0].is_preprint
            ),
            ("pmid:43003982", PublicationSource::PubMed, false)
        );
        assert_eq!(
            (
                hits[0].title.as_str(),
                hits[0].abstract_text.as_deref(),
                hits[0].cited_by_count
            ),
            (
                "Divarasib outperforms first-generation KRAS-G12C inhibitors.",
                Some("Background Strong ORR in NSCLC."),
                14
            )
        );
        assert_eq!(
            (
                hits[1].external_key.as_str(),
                hits[1].source,
                hits[1].is_preprint,
                hits[1].is_open_access
            ),
            (
                "doi:10.1101/2026.04.01.123456",
                PublicationSource::BioRxiv,
                true,
                true
            )
        );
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
                "result": [{
                    "id": "PPR999",
                    "source": "PPR",
                    "doi": "10.1101/2026.05.05.000001",
                    "title": "Fallback test",
                    "bookOrReportDetails": { "publisher": "  " },
                    "journalInfo": { "journal": { "title": "Journal of Testing" } },
                    "firstPublicationDate": "",
                    "electronicPublicationDate": "2026-05-06",
                    "fullTextUrlList": { "fullTextUrl": [{ "availabilityCode": "OA", "url": "https://www.medrxiv.org/content/10.1101/2026.05.05.000001" }] }
                }]
            }
        });
        let hits = parse_europe_pmc_response(&payload).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(
            (
                hits[0].journal.as_deref(),
                hits[0].published_date,
                hits[0].source
            ),
            (
                Some("Journal of Testing"),
                NaiveDate::from_ymd_opt(2026, 5, 6),
                PublicationSource::MedRxiv
            )
        );
    }

    #[test]
    fn extracts_oa_methods_hints_from_xml_and_degrades_gracefully() {
        let xml = r#"<article><body><sec sec-type="methods"><title>Methods</title>
            <p>Subjects were randomly assigned 1:1 to active or placebo in a double-blind design.
            Sample size of n = 120 provided 90% power for the primary endpoint.
            Unbound trough Cmin exceeded cellular IC90 across the dosing interval.</p>
            </sec></body></article>"#;
        let cats: Vec<_> = extract_methods_hints_from_xml(xml)
            .into_iter()
            .map(|h| h.category)
            .collect();
        assert!(
            ["randomization", "sample_size", "pk_pd"]
                .iter()
                .all(|c| cats.iter().any(|x| x == c))
        );
        assert!(extract_methods_hints_from_text("Short text.").is_empty());
    }

    #[tokio::test]
    #[ignore = "live network test against ebi.ac.uk Europe PMC REST API"]
    async fn live_europe_pmc_kras_search() {
        let hits = EuropePmcProvider::new()
            .search_papers("KRAS G12C", 5)
            .await
            .unwrap();
        assert!(!hits.is_empty() && !hits[0].title.is_empty());
    }
}
