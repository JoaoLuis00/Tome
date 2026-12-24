use std::collections::HashMap;

use chrono::{Duration, Utc};

use crate::app::storage::{StorageError, Store};
use crate::domain::research::normalize_sec_cik;
use crate::research_data::FilingsProvider;

use super::opt_trimmed;

const DIRECTORY_REFRESH_DAYS: i64 = 7;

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

fn normalize_with_suffixes(raw: &str, suffixes: &[&str]) -> String {
    let cleaned: String = raw
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    let mut tokens: Vec<&str> = cleaned.split_whitespace().collect();
    while tokens.len() > 1 && tokens.last().is_some_and(|t| suffixes.contains(t)) {
        tokens.pop();
    }
    tokens.join(" ")
}

const LEGAL_SUFFIXES: &[&str] = &[
    "inc",
    "incorporated",
    "corp",
    "corporation",
    "ltd",
    "limited",
    "plc",
    "llc",
    "lp",
    "sa",
    "nv",
    "bv",
    "ag",
    "se",
    "ab",
    "as",
    "gmbh",
    "holdings",
    "holding",
    "group",
    "company",
    "co",
    "usa",
    "us",
];

const BIOTECH_SUFFIXES: &[&str] = &[
    "inc",
    "incorporated",
    "corp",
    "corporation",
    "ltd",
    "limited",
    "plc",
    "llc",
    "lp",
    "sa",
    "nv",
    "bv",
    "ag",
    "se",
    "ab",
    "as",
    "gmbh",
    "therapeutics",
    "pharmaceuticals",
    "pharmaceutical",
    "pharma",
    "biopharmaceuticals",
    "biopharmaceutical",
    "biopharma",
    "biotherapeutics",
    "biosciences",
    "bioscience",
    "bio",
    "biotech",
    "biotechnology",
    "oncology",
    "medicines",
    "sciences",
    "immunotherapeutics",
    "laboratories",
    "labs",
    "research",
    "development",
    "global",
    "usa",
    "us",
    "international",
    "holdings",
    "holding",
    "group",
    "company",
    "co",
    "and",
];

pub(crate) fn normalize_company_name(raw: &str) -> String {
    normalize_with_suffixes(raw, BIOTECH_SUFFIXES)
}

pub(crate) fn normalize_legal_name(raw: &str) -> String {
    normalize_with_suffixes(raw, LEGAL_SUFFIXES)
}

pub(crate) struct NameTickerLookup {
    by_cik: HashMap<String, String>,
    by_cusip: HashMap<String, String>,
    by_legal_name: HashMap<String, String>,
    by_name: HashMap<String, String>,
    by_sec_stem: HashMap<String, Option<(String, String)>>,
}

fn prefer_primary_ticker(existing: &str, candidate: &str) -> bool {
    (candidate.contains('-'), candidate.len(), candidate)
        < (existing.contains('-'), existing.len(), existing)
}

impl NameTickerLookup {
    pub(crate) fn from_store(store: &Store) -> Result<Self, StorageError> {
        let mut by_cik: HashMap<String, String> = HashMap::new();
        let mut by_cusip = HashMap::new();
        let mut by_legal_name: HashMap<String, String> = HashMap::new();
        let mut by_name = HashMap::new();
        let mut by_sec_stem: HashMap<String, Option<(String, String)>> = HashMap::new();

        let insert_names = |name: &str,
                            ticker: &str,
                            legal_map: &mut HashMap<String, String>,
                            stem_map: &mut HashMap<String, String>| {
            let legal = normalize_legal_name(name);
            if !legal.is_empty() {
                legal_map.entry(legal).or_insert_with(|| ticker.to_string());
            }
            let stem = normalize_company_name(name);
            if !stem.is_empty() {
                stem_map.entry(stem).or_insert_with(|| ticker.to_string());
            }
        };

        for asset in store.list_assets()? {
            if let Some(t) =
                opt_trimmed(Some(asset.ticker().as_str())).map(|s| s.to_ascii_uppercase())
            {
                insert_names(asset.name(), &t, &mut by_legal_name, &mut by_name);
            }
        }
        for (cusip, m) in store.list_all_cusip_mappings()? {
            if let Some(t) = opt_trimmed(m.ticker.as_deref()).map(|s| s.to_ascii_uppercase()) {
                by_cusip.insert(cusip.to_ascii_uppercase(), t.clone());
                if let Some(ref n) = m.name {
                    insert_names(n, &t, &mut by_legal_name, &mut by_name);
                }
            }
        }
        for (ticker, cik, title) in store.list_sec_company_directory()? {
            let Some(t) = opt_trimmed(Some(&ticker)).map(|s| s.to_ascii_uppercase()) else {
                continue;
            };
            let Ok(cik10) = normalize_sec_cik(&cik) else {
                continue;
            };
            let insert_best = |map: &mut HashMap<String, String>, key: String| {
                map.entry(key)
                    .and_modify(|e| {
                        if prefer_primary_ticker(e, &t) {
                            *e = t.clone();
                        }
                    })
                    .or_insert_with(|| t.clone());
            };
            insert_best(&mut by_cik, cik10.clone());
            let legal = normalize_legal_name(&title);
            if !legal.is_empty() {
                insert_best(&mut by_legal_name, legal);
            }
            let stem = normalize_company_name(&title);
            if stem.len() >= 3 {
                by_sec_stem
                    .entry(stem)
                    .and_modify(|slot| match slot {
                        Some((ex_cik, ex_t)) if ex_cik == &cik10 => {
                            if prefer_primary_ticker(ex_t, &t) {
                                *ex_t = t.clone();
                            }
                        }
                        _ => *slot = None,
                    })
                    .or_insert_with(|| Some((cik10, t)));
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
        if let Some(raw_cik) = opt_trimmed(cik)
            && let Ok(cik10) = normalize_sec_cik(&raw_cik)
            && let Some(t) = self.by_cik.get(&cik10)
        {
            return Some(t.clone());
        }
        if let Some(c) = opt_trimmed(cusip)
            && let Some(t) = self.by_cusip.get(&c.to_ascii_uppercase())
        {
            return Some(t.clone());
        }
        let trimmed = company_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let legal = normalize_legal_name(trimmed);
        if !legal.is_empty() {
            if let Some(t) = self.by_legal_name.get(&legal) {
                return Some(t.clone());
            }
            if let Some(&(_, alias)) = KNOWN_SPONSOR_ALIASES.iter().find(|&&(a, _)| a == legal) {
                return Some(alias.into());
            }
        }
        let stem = normalize_company_name(trimmed);
        if stem.is_empty() {
            return None;
        }
        self.by_name
            .get(&stem)
            .cloned()
            .or_else(|| {
                self.by_sec_stem
                    .get(&stem)
                    .and_then(|s| s.as_ref().map(|(_, t)| t.clone()))
            })
            .or_else(|| {
                KNOWN_SPONSOR_ALIASES
                    .iter()
                    .find(|&&(a, _)| a == stem)
                    .map(|&(_, t)| t.into())
            })
    }
}

pub(crate) async fn ensure_sec_company_directory_fresh(
    filings_provider: &dyn FilingsProvider,
    last_updated: Option<chrono::DateTime<Utc>>,
    user_agent: &str,
) -> Result<Option<Vec<(String, String, String, String)>>, String> {
    if last_updated.is_some_and(|ts| (Utc::now() - ts) < Duration::days(DIRECTORY_REFRESH_DAYS)) {
        return Ok(None);
    }
    let raw = filings_provider
        .fetch_company_directory(user_agent)
        .await
        .map_err(|e| e.to_string())?;
    if raw.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        raw.into_iter()
            .filter_map(|(ticker, cik, title)| {
                let t = opt_trimmed(Some(&ticker))?.to_ascii_uppercase();
                let cik10 = normalize_sec_cik(&cik).ok()?;
                let norm = normalize_company_name(&title);
                Some((t, cik10, title.trim().to_string(), norm))
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_by_cik_alias_sec_directory_and_avoids_ambiguous_stems() {
        let store = Store::open_in_memory().unwrap();
        let row = |t: &str, cik: &str, name: &str| {
            (
                t.into(),
                cik.into(),
                name.into(),
                normalize_company_name(name),
            )
        };
        store
            .replace_sec_company_directory(
                &[
                    row("VKTX", "0001607678", "Viking Therapeutics, Inc."),
                    row("CGON", "0001991792", "CG Oncology, Inc."),
                    row("VKTXW", "0001607678", "Viking Therapeutics, Inc."),
                    row("HZN", "0001655210", "Horizon Global Corporation"),
                    row("APX1", "0001000001", "Apex Therapeutics, Inc."),
                    row("APX2", "0001000002", "Apex Biosciences, Inc."),
                ],
                Utc::now(),
            )
            .unwrap();
        let lookup = NameTickerLookup::from_store(&store).unwrap();
        assert_eq!(
            lookup
                .resolve_full(Some("1607678"), None, "Unknown Name")
                .as_deref(),
            Some("VKTX")
        );
        for (input, expected) in [
            ("CG Oncology, Inc.", Some("CGON")),
            ("Janssen Research & Development, LLC", Some("JNJ")),
            ("Merck Sharp & Dohme LLC", Some("MRK")),
            ("ModernaTX, Inc.", Some("MRNA")),
            ("Genentech, Inc.", Some("RHHBY")),
            ("Apex Therapeutics, Inc.", Some("APX1")),
            ("Apex Biosciences, Inc.", Some("APX2")),
            ("Viking Therapeutics", Some("VKTX")),
            ("Horizon Global Corporation", Some("HZN")),
            ("Horizon Therapeutics USA, Inc.", Some("AMGN")),
            ("Apex Pharma", None),
        ] {
            assert_eq!(lookup.resolve(None, input).as_deref(), expected);
        }
    }
}
