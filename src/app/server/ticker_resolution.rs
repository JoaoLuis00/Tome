//! Public-issuer ticker resolution across local assets, OpenFIGI CUSIP mappings,
//! SEC EDGAR's cached `company_tickers.json` directory, and well-known pharma/biotech
//! subsidiary aliases (used by Discovery Radar 13D/13G, ClinicalTrials.gov sponsors,
//! and wire PDUFA events).

use std::collections::HashMap;

use chrono::{Duration, Utc};

use crate::app::storage::{StorageError, Store};
use crate::domain::research::normalize_sec_cik;
use crate::research_data::FilingsProvider;

const DIRECTORY_REFRESH_DAYS: i64 = 7;

/// Well-known pharma/biotech operating subsidiaries and ClinicalTrials.gov sponsor names
/// that differ from the parent SEC registrant title.
const KNOWN_SPONSOR_ALIASES: &[(&str, &str)] = &[
    ("janssen", "JNJ"),
    ("janssen research and development", "JNJ"),
    ("janssen research development", "JNJ"),
    ("janssen biotech", "JNJ"),
    ("janssen cilag", "JNJ"),
    ("genentech", "RHHBY"),
    ("hoffmann la roche", "RHHBY"),
    ("f hoffmann la roche", "RHHBY"),
    ("roche", "RHHBY"),
    ("spark therapeutics", "RHHBY"),
    ("merck sharp dohme", "MRK"),
    ("merck sharp and dohme", "MRK"),
    ("merck kgaa", "MKKGY"),
    ("emd serono", "MKKGY"),
    ("modernatx", "MRNA"),
    ("bicycletx", "BCYC"),
    ("celgene", "BMY"),
    ("bristol myers squibb", "BMY"),
    ("allergan", "ABBV"),
    ("pharmacyclics", "ABBV"),
    ("immunogen", "ABBV"),
    ("seagen", "PFE"),
    ("seattle genetics", "PFE"),
    ("wyeth", "PFE"),
    ("arena pharmaceuticals", "PFE"),
    ("biohaven", "BHVN"),
    ("horizon therapeutics", "AMGN"),
    ("alexion", "AZN"),
    ("medimmune", "AZN"),
    ("acerta", "AZN"),
    ("kite pharma", "GILD"),
    ("immunomedics", "GILD"),
    ("glaxosmithkline", "GSK"),
    ("gsk", "GSK"),
    ("viiv healthcare", "GSK"),
    ("eli lilly", "LLY"),
    ("eli lilly and", "LLY"),
    ("loxo oncology", "LLY"),
    ("novo nordisk", "NVO"),
    ("sanofi", "SNY"),
    ("sanofi aventis", "SNY"),
    ("genzyme", "SNY"),
    ("novartis", "NVS"),
    ("astrazeneca", "AZN"),
    ("takeda", "TAK"),
    ("millennium pharmaceuticals", "TAK"),
    ("biontech", "BNTX"),
    ("argenx", "ARGX"),
    ("genmab", "GMAB"),
    ("ascendis pharma", "ASND"),
    ("beigene", "ONC"),
    ("beone medicines", "ONC"),
    ("zai lab", "ZLAB"),
    ("legend biotech", "LEGN"),
    ("immunocore", "IMCR"),
    ("astellas", "ALPMY"),
    ("daiichi sankyo", "DSNKY"),
    ("eisai", "ESALY"),
    ("chugai", "CHGCY"),
    ("otsuka", "OTSKY"),
    ("bayer", "BAYRY"),
    ("ucb", "UCBJY"),
    ("ipsen", "IPSEY"),
    ("lundbeck", "HLUYY"),
    ("jazz pharmaceuticals", "JAZZ"),
    ("alkermes", "ALKS"),
    ("vertex pharmaceuticals", "VRTX"),
    ("regeneron", "REGN"),
    ("gilead sciences", "GILD"),
    ("amgen", "AMGN"),
    ("biogen", "BIIB"),
    ("pfizer", "PFE"),
    ("abbvie", "ABBV"),
];

/// Normalize a corporate or clinical-trial sponsor name by removing punctuation and
/// trailing corporate/biotech legal suffixes while keeping at least one token.
pub(crate) fn normalize_company_name(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let cleaned: String = lower
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    let mut tokens: Vec<&str> = cleaned.split_whitespace().collect();
    while let Some(last) = tokens.last().copied() {
        if matches!(
            last,
            "inc"
                | "incorporated"
                | "corp"
                | "corporation"
                | "ltd"
                | "limited"
                | "plc"
                | "llc"
                | "lp"
                | "sa"
                | "nv"
                | "bv"
                | "ag"
                | "se"
                | "ab"
                | "as"
                | "gmbh"
                | "therapeutics"
                | "pharmaceuticals"
                | "pharmaceutical"
                | "pharma"
                | "biopharmaceuticals"
                | "biopharmaceutical"
                | "biopharma"
                | "biotherapeutics"
                | "biosciences"
                | "bioscience"
                | "bio"
                | "biotech"
                | "biotechnology"
                | "oncology"
                | "medicines"
                | "sciences"
                | "immunotherapeutics"
                | "laboratories"
                | "labs"
                | "research"
                | "development"
                | "global"
                | "usa"
                | "us"
                | "international"
                | "holdings"
                | "holding"
                | "group"
                | "company"
                | "co"
                | "and"
        ) && tokens.len() > 1
        {
            tokens.pop();
        } else {
            break;
        }
    }
    tokens.join(" ")
}

/// Normalizes a company name keeping only corporate legal suffixes stripped
/// (retaining industry words like `therapeutics`/`oncology` for higher-precision exact matching).
pub(crate) fn normalize_legal_name(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let cleaned: String = lower
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    let mut tokens: Vec<&str> = cleaned.split_whitespace().collect();
    while let Some(last) = tokens.last().copied() {
        if matches!(
            last,
            "inc"
                | "incorporated"
                | "corp"
                | "corporation"
                | "ltd"
                | "limited"
                | "plc"
                | "llc"
                | "lp"
                | "sa"
                | "nv"
                | "bv"
                | "ag"
                | "se"
                | "ab"
                | "as"
                | "gmbh"
                | "holdings"
                | "holding"
                | "group"
                | "company"
                | "co"
                | "usa"
                | "us"
        ) && tokens.len() > 1
        {
            tokens.pop();
        } else {
            break;
        }
    }
    tokens.join(" ")
}

/// Multi-layer offline ticker resolver built from SQLite caches.
pub(crate) struct NameTickerLookup {
    by_cik: HashMap<String, String>,
    by_cusip: HashMap<String, String>,
    by_legal_name: HashMap<String, String>,
    by_name: HashMap<String, String>,
    /// Unambiguous stem -> `(cik10, ticker)` from SEC directory (`None` sentinel marks multi-issuer collisions).
    by_sec_stem: HashMap<String, Option<(String, String)>>,
}

/// Prefer primary common equity tickers over hyphenated classes, warrants/units,
/// and longer secondary share-class symbols deterministically.
fn prefer_primary_ticker(existing: &str, candidate: &str) -> bool {
    (candidate.contains('-'), candidate.len(), candidate)
        < (existing.contains('-'), existing.len(), existing)
}

impl NameTickerLookup {
    pub(crate) fn from_store(store: &Store) -> Result<Self, StorageError> {
        let mut by_cik = HashMap::new();
        let mut by_cusip = HashMap::new();
        let mut by_legal_name = HashMap::new();
        let mut by_name = HashMap::new();
        let mut by_sec_stem: HashMap<String, Option<(String, String)>> = HashMap::new();

        // 1. Local portfolio/watchlist assets take highest priority.
        for asset in store.list_assets()? {
            let t = asset.ticker().as_str().trim().to_ascii_uppercase();
            if t.is_empty() {
                continue;
            }
            let legal = normalize_legal_name(asset.name());
            if !legal.is_empty() {
                by_legal_name.entry(legal).or_insert_with(|| t.clone());
            }
            let norm_n = normalize_company_name(asset.name());
            if !norm_n.is_empty() {
                by_name.entry(norm_n).or_insert_with(|| t.clone());
            }
        }

        // 2. Cached OpenFIGI / manual CUSIP mappings.
        for (cusip, mapping) in store.list_all_cusip_mappings()? {
            if let Some(ref t) = mapping.ticker {
                let norm_t = t.trim().to_ascii_uppercase();
                if !norm_t.is_empty() {
                    by_cusip.insert(cusip.to_ascii_uppercase(), norm_t.clone());
                    if let Some(ref n) = mapping.name {
                        let legal = normalize_legal_name(n);
                        if !legal.is_empty() {
                            by_legal_name.entry(legal).or_insert_with(|| norm_t.clone());
                        }
                        let norm_n = normalize_company_name(n);
                        if !norm_n.is_empty() {
                            by_name.entry(norm_n).or_insert_with(|| norm_t.clone());
                        }
                    }
                }
            }
        }

        // 3. Cached SEC EDGAR `company_tickers.json` directory (~10k public issuers).
        for (ticker, cik, title) in store.list_sec_company_directory()? {
            let norm_t = ticker.trim().to_ascii_uppercase();
            if norm_t.is_empty() {
                continue;
            }
            let Ok(cik10) = normalize_sec_cik(&cik) else {
                continue;
            };
            by_cik
                .entry(cik10.clone())
                .and_modify(|existing: &mut String| {
                    if prefer_primary_ticker(existing, &norm_t) {
                        *existing = norm_t.clone();
                    }
                })
                .or_insert_with(|| norm_t.clone());
            let legal = normalize_legal_name(&title);
            if !legal.is_empty() {
                by_legal_name
                    .entry(legal)
                    .and_modify(|existing: &mut String| {
                        if prefer_primary_ticker(existing, &norm_t) {
                            *existing = norm_t.clone();
                        }
                    })
                    .or_insert_with(|| norm_t.clone());
            }
            let stem = normalize_company_name(&title);
            if !stem.is_empty() && stem.len() >= 3 {
                // Only record stems as unambiguous if they map to a single CIK (so same-issuer
                // share classes / warrants like GOOG/GOOGL or XYZ/XYZW do not mark a stem ambiguous).
                by_sec_stem
                    .entry(stem)
                    .and_modify(|slot| match slot {
                        Some((existing_cik, existing_t)) if existing_cik == &cik10 => {
                            if prefer_primary_ticker(existing_t, &norm_t) {
                                *existing_t = norm_t.clone();
                            }
                        }
                        _ => {
                            *slot = None;
                        }
                    })
                    .or_insert_with(|| Some((cik10, norm_t)));
            }
        }

        Ok(Self {
            by_cik,
            by_cusip,
            by_legal_name,
            by_name,
            by_sec_stem,
        })
    }

    pub(crate) fn resolve(&self, cusip: Option<&str>, company_name: &str) -> Option<String> {
        self.resolve_full(None, cusip, company_name)
    }

    pub(crate) fn resolve_full(
        &self,
        cik: Option<&str>,
        cusip: Option<&str>,
        company_name: &str,
    ) -> Option<String> {
        if let Some(raw_cik) = cik.map(str::trim).filter(|s| !s.is_empty())
            && let Ok(cik10) = normalize_sec_cik(raw_cik)
            && let Some(t) = self.by_cik.get(&cik10)
        {
            return Some(t.clone());
        }

        if let Some(c) = cusip.map(str::trim).filter(|s| !s.is_empty())
            && let Some(t) = self.by_cusip.get(&c.to_ascii_uppercase())
        {
            return Some(t.clone());
        }

        let trimmed = company_name.trim();
        if trimmed.is_empty() {
            return None;
        }

        // Exact legal-name match (local assets > CUSIP map > SEC directory > qualified sponsor aliases).
        let legal = normalize_legal_name(trimmed);
        if !legal.is_empty() {
            if let Some(t) = self.by_legal_name.get(&legal) {
                return Some(t.clone());
            }
            if let Some(alias) = lookup_sponsor_alias(&legal) {
                return Some(alias.to_string());
            }
        }

        // Stripped biotech/corporate stem match (local/CUSIP > unambiguous SEC directory > aliases).
        let norm_n = normalize_company_name(trimmed);
        if norm_n.is_empty() {
            return None;
        }
        if let Some(t) = self.by_name.get(&norm_n) {
            return Some(t.clone());
        }
        if let Some(Some((_, t))) = self.by_sec_stem.get(&norm_n) {
            return Some(t.clone());
        }
        if let Some(alias) = lookup_sponsor_alias(&norm_n) {
            return Some(alias.to_string());
        }

        None
    }
}

fn lookup_sponsor_alias(normalized: &str) -> Option<&'static str> {
    for &(alias, ticker) in KNOWN_SPONSOR_ALIASES {
        if normalized == alias {
            return Some(ticker);
        }
    }
    None
}

/// Refresh `sec_company_directory` from `FilingsProvider::fetch_company_directory`
/// if empty or older than 7 days. Never holds a `Store` lock across `.await`.
pub(crate) async fn ensure_sec_company_directory_fresh(
    filings_provider: &dyn FilingsProvider,
    last_updated: Option<chrono::DateTime<Utc>>,
    user_agent: &str,
) -> Result<Option<Vec<(String, String, String, String)>>, String> {
    let now = Utc::now();
    let is_fresh =
        last_updated.is_some_and(|ts| (now - ts) < Duration::days(DIRECTORY_REFRESH_DAYS));
    if is_fresh {
        return Ok(None);
    }

    let raw = filings_provider
        .fetch_company_directory(user_agent)
        .await
        .map_err(|e| e.to_string())?;
    if raw.is_empty() {
        return Ok(None);
    }
    let rows: Vec<(String, String, String, String)> = raw
        .into_iter()
        .filter_map(|(ticker, cik, title)| {
            let t = ticker.trim().to_ascii_uppercase();
            if t.is_empty() {
                return None;
            }
            let cik10 = normalize_sec_cik(&cik).ok()?;
            let norm = normalize_company_name(&title);
            Some((t, cik10, title.trim().to_string(), norm))
        })
        .collect();
    Ok(Some(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_by_cik_alias_sec_directory_and_avoids_ambiguous_stems() {
        let store = Store::open_in_memory().unwrap();
        let now = Utc::now();
        store
            .replace_sec_company_directory(
                &[
                    (
                        "VKTX".into(),
                        "0001607678".into(),
                        "Viking Therapeutics, Inc.".into(),
                        normalize_company_name("Viking Therapeutics, Inc."),
                    ),
                    (
                        "CGON".into(),
                        "0001991792".into(),
                        "CG Oncology, Inc.".into(),
                        normalize_company_name("CG Oncology, Inc."),
                    ),
                    // Same-CIK warrant + primary ticker must deterministically pick primary common
                    (
                        "VKTXW".into(),
                        "0001607678".into(),
                        "Viking Therapeutics, Inc.".into(),
                        normalize_company_name("Viking Therapeutics, Inc."),
                    ),
                    // Non-pharma public issuer must NOT be hijacked by pharma subsidiary aliases
                    (
                        "HZN".into(),
                        "0001655210".into(),
                        "Horizon Global Corporation".into(),
                        normalize_company_name("Horizon Global Corporation"),
                    ),
                    // Two distinct companies sharing bare stem "apex" must NOT collide
                    (
                        "APX1".into(),
                        "0001000001".into(),
                        "Apex Therapeutics, Inc.".into(),
                        normalize_company_name("Apex Therapeutics, Inc."),
                    ),
                    (
                        "APX2".into(),
                        "0001000002".into(),
                        "Apex Biosciences, Inc.".into(),
                        normalize_company_name("Apex Biosciences, Inc."),
                    ),
                ],
                now,
            )
            .unwrap();

        let lookup = NameTickerLookup::from_store(&store).unwrap();

        // Direct CIK match even when company name differs completely
        assert_eq!(
            lookup.resolve_full(Some("1607678"), None, "Unknown Name"),
            Some("VKTX".into())
        );
        // ClinicalTrials.gov sponsor name with extra suffix
        assert_eq!(
            lookup.resolve(None, "CG Oncology, Inc."),
            Some("CGON".into())
        );
        // Known pharma subsidiary aliases
        assert_eq!(
            lookup.resolve(None, "Janssen Research & Development, LLC"),
            Some("JNJ".into())
        );
        assert_eq!(
            lookup.resolve(None, "Merck Sharp & Dohme LLC"),
            Some("MRK".into())
        );
        assert_eq!(lookup.resolve(None, "ModernaTX, Inc."), Some("MRNA".into()));
        assert_eq!(
            lookup.resolve(None, "Genentech, Inc."),
            Some("RHHBY".into())
        );
        // Exact legal name resolves even when stripped stem collides
        assert_eq!(
            lookup.resolve(None, "Apex Therapeutics, Inc."),
            Some("APX1".into())
        );
        assert_eq!(
            lookup.resolve(None, "Apex Biosciences, Inc."),
            Some("APX2".into())
        );
        // Same-CIK warrant ("VKTXW") must never override primary common ("VKTX")
        assert_eq!(
            lookup.resolve(None, "Viking Therapeutics"),
            Some("VKTX".into())
        );
        // Non-pharma SEC issuer "Horizon Global" maps to HZN, not AMGN; pharma subsidiary maps to AMGN
        assert_eq!(
            lookup.resolve(None, "Horizon Global Corporation"),
            Some("HZN".into())
        );
        assert_eq!(
            lookup.resolve(None, "Horizon Therapeutics USA, Inc."),
            Some("AMGN".into())
        );
        // Ambiguous stripped stem "Apex Pharma" does NOT falsely map
        assert_eq!(lookup.resolve(None, "Apex Pharma"), None);
    }
}
