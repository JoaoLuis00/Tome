use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};

use super::{
    StorageError, Store, col_bool, col_dt, col_opt_date, col_opt_dt, col_opt_json, col_opt_parse,
    col_parse, fmt_opt_date, invalid, to_opt_json,
};
use crate::domain::research::DrugProgram;
use crate::domain::target_biology::{
    BiologicalTarget, GeneticDirectionality, LiteraturePaper, PreclinicalRigorChecklist,
    ProgramTargetBadge, ProgramTargetLink, TargetActionType,
};
use crate::ids::{AssetId, BiologicalTargetId, DrugProgramId, LiteraturePaperId};

#[derive(Debug, Clone, Default)]
pub struct LiteratureFilter {
    pub asset_id: Option<AssetId>,
    pub program_id: Option<DrugProgramId>,
    pub target_id: Option<BiologicalTargetId>,
    pub nct_id: Option<String>,
    pub limit: Option<usize>,
}

pub type LinkedAssetTarget = (BiologicalTarget, Vec<(String, TargetActionType)>);

fn row_to_target(r: &Row<'_>) -> Result<BiologicalTarget, StorageError> {
    Ok(BiologicalTarget {
        id: col_parse(r, 0)?,
        hgnc_symbol: r.get(1)?,
        name: r.get(2)?,
        ensembl_id: r.get(3)?,
        uniprot_id: r.get(4)?,
        biotype: r.get(5)?,
        pathway: r.get(6)?,
        biology_summary: r.get(7)?,
        open_targets_profile: col_opt_json(r, 8)?,
        synced_at: col_opt_dt(r, 9)?,
        created_at: col_dt(r, 10)?,
        updated_at: col_dt(r, 11)?,
        directionality_verified: col_opt_parse(r, 12)?,
    })
}

fn row_to_literature(r: &Row<'_>) -> Result<LiteraturePaper, StorageError> {
    Ok(LiteraturePaper {
        id: col_parse(r, 0)?,
        external_key: r.get(1)?,
        asset_id: col_opt_parse(r, 2)?,
        program_id: col_opt_parse(r, 3)?,
        target_id: col_opt_parse(r, 4)?,
        nct_id: r.get(5)?,
        pmid: r.get(6)?,
        pmcid: r.get(7)?,
        doi: r.get(8)?,
        source: col_parse(r, 9)?,
        title: r.get(10)?,
        authors: r.get(11)?,
        journal: r.get(12)?,
        pub_year: r.get(13)?,
        published_date: col_opt_date(r, 14)?,
        abstract_text: r.get(15)?,
        cited_by_count: u32::try_from(r.get::<_, i64>(16)?.max(0)).unwrap_or(0),
        is_open_access: col_bool(r, 17)?,
        is_preprint: col_bool(r, 18)?,
        url: r.get(19)?,
        preclinical_rigor: col_opt_json(r, 20)?,
        query_tag: r.get(21)?,
        created_at: col_dt(r, 22)?,
        updated_at: col_dt(r, 23)?,
    })
}

const TARGET_SELECT: &str = "SELECT id, hgnc_symbol, name, ensembl_id, uniprot_id, biotype,
    pathway, biology_summary, open_targets_json, synced_at, created_at, updated_at,
    directionality_verified FROM biological_targets";

const LITERATURE_SELECT: &str = "SELECT id, external_key, asset_id, program_id, target_id,
    nct_id, pmid, pmcid, doi, source, title, authors, journal, pub_year, published_date,
    abstract_text, cited_by_count, is_open_access, is_preprint, url,
    preclinical_rigor_json, query_tag, created_at, updated_at FROM literature_papers";

impl Store {
    pub fn list_biological_targets(&self) -> Result<Vec<BiologicalTarget>, StorageError> {
        self.query_all(
            &format!("{TARGET_SELECT} ORDER BY UPPER(hgnc_symbol) ASC"),
            [],
            row_to_target,
        )
    }

    pub fn get_biological_target(
        &self,
        id: BiologicalTargetId,
    ) -> Result<Option<BiologicalTarget>, StorageError> {
        self.query_opt(
            &format!("{TARGET_SELECT} WHERE id = ?1"),
            params![id.to_string()],
            row_to_target,
        )
    }

    pub fn get_biological_target_by_symbol(
        &self,
        hgnc_symbol: &str,
    ) -> Result<Option<BiologicalTarget>, StorageError> {
        self.query_opt(
            &format!("{TARGET_SELECT} WHERE UPPER(hgnc_symbol) = UPPER(?1)"),
            params![hgnc_symbol.trim()],
            row_to_target,
        )
    }

    pub fn create_biological_target(&self, target: &BiologicalTarget) -> Result<(), StorageError> {
        let profile_json = to_opt_json(target.open_targets_profile.as_ref())?;
        self.conn.execute(
            "INSERT INTO biological_targets (
                id, hgnc_symbol, name, ensembl_id, uniprot_id, biotype,
                pathway, biology_summary, open_targets_json, synced_at,
                created_at, updated_at, directionality_verified
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                target.id.to_string(),
                target.hgnc_symbol,
                target.name,
                target.ensembl_id,
                target.uniprot_id,
                target.biotype,
                target.pathway,
                target.biology_summary,
                profile_json,
                target.synced_at.map(|d| d.to_rfc3339()),
                target.created_at.to_rfc3339(),
                target.updated_at.to_rfc3339(),
                target.directionality_verified.map(|d| d.as_str()),
            ],
        )?;
        Ok(())
    }

    pub fn update_biological_target(
        &self,
        target: &BiologicalTarget,
    ) -> Result<bool, StorageError> {
        let profile_json = to_opt_json(target.open_targets_profile.as_ref())?;
        let affected = self.conn.execute(
            "UPDATE biological_targets
                SET hgnc_symbol = ?2, name = ?3, ensembl_id = ?4, uniprot_id = ?5,
                    biotype = ?6, pathway = ?7, biology_summary = ?8, open_targets_json = ?9,
                    synced_at = ?10, updated_at = ?11, directionality_verified = ?12
              WHERE id = ?1",
            params![
                target.id.to_string(),
                target.hgnc_symbol,
                target.name,
                target.ensembl_id,
                target.uniprot_id,
                target.biotype,
                target.pathway,
                target.biology_summary,
                profile_json,
                target.synced_at.map(|d| d.to_rfc3339()),
                target.updated_at.to_rfc3339(),
                target.directionality_verified.map(|d| d.as_str()),
            ],
        )?;
        Ok(affected > 0)
    }

    pub fn update_biological_target_directionality(
        &self,
        id: BiologicalTargetId,
        directionality: Option<GeneticDirectionality>,
        now: DateTime<Utc>,
    ) -> Result<bool, StorageError> {
        let affected = self.conn.execute(
            "UPDATE biological_targets SET directionality_verified = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.to_string(), directionality.map(|d| d.as_str()), now.to_rfc3339()],
        )?;
        Ok(affected > 0)
    }

    pub fn delete_biological_target(&self, id: BiologicalTargetId) -> Result<bool, StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let id_str = id.to_string();
        tx.execute("DELETE FROM literature_papers WHERE target_id = ?1 AND asset_id IS NULL AND program_id IS NULL", params![id_str])?;
        tx.execute(
            "UPDATE literature_papers
                SET preclinical_rigor_json = COALESCE(
                        preclinical_rigor_json,
                        (SELECT src.preclinical_rigor_json FROM literature_papers src
                          WHERE src.target_id = ?1
                            AND LOWER(src.external_key) = LOWER(literature_papers.external_key)
                            AND COALESCE(src.asset_id, '') = COALESCE(literature_papers.asset_id, '')
                            AND COALESCE(src.program_id, '') = COALESCE(literature_papers.program_id, '')
                            AND src.preclinical_rigor_json IS NOT NULL
                          LIMIT 1)
                    )
              WHERE target_id IS NULL AND preclinical_rigor_json IS NULL
                AND EXISTS (
                    SELECT 1 FROM literature_papers src
                     WHERE src.target_id = ?1
                       AND LOWER(src.external_key) = LOWER(literature_papers.external_key)
                       AND COALESCE(src.asset_id, '') = COALESCE(literature_papers.asset_id, '')
                       AND COALESCE(src.program_id, '') = COALESCE(literature_papers.program_id, '')
                )",
            params![id_str],
        )?;
        tx.execute(
            "DELETE FROM literature_papers
              WHERE target_id = ?1
                AND EXISTS (
                    SELECT 1 FROM literature_papers dst
                     WHERE dst.target_id IS NULL
                       AND LOWER(dst.external_key) = LOWER(literature_papers.external_key)
                       AND COALESCE(dst.asset_id, '') = COALESCE(literature_papers.asset_id, '')
                       AND COALESCE(dst.program_id, '') = COALESCE(literature_papers.program_id, '')
                )",
            params![id_str],
        )?;
        let affected = tx.execute(
            "DELETE FROM biological_targets WHERE id = ?1",
            params![id_str],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }

    pub fn upsert_program_target_link(&self, link: &ProgramTargetLink) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO drug_program_targets (program_id, target_id, action_type, notes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(program_id, target_id) DO UPDATE SET action_type = excluded.action_type, notes = excluded.notes",
            params![link.program_id.to_string(), link.target_id.to_string(), link.action_type.as_str(), link.notes, link.created_at.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn delete_program_target_link(
        &self,
        program_id: DrugProgramId,
        target_id: BiologicalTargetId,
    ) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "DELETE FROM drug_program_targets WHERE program_id = ?1 AND target_id = ?2",
            params![program_id.to_string(), target_id.to_string()],
        )? > 0)
    }

    pub fn list_targets_for_program(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Vec<ProgramTargetBadge>, StorageError> {
        self.query_all(
            "SELECT t.id, t.hgnc_symbol, t.name, t.ensembl_id, t.uniprot_id, t.pathway, l.action_type, l.notes
               FROM drug_program_targets l JOIN biological_targets t ON t.id = l.target_id
              WHERE l.program_id = ?1 ORDER BY UPPER(t.hgnc_symbol) ASC",
            params![program_id.to_string()],
            |r| Ok(ProgramTargetBadge {
                target_id: col_parse(r, 0)?, hgnc_symbol: r.get(1)?, name: r.get(2)?,
                ensembl_id: r.get(3)?, uniprot_id: r.get(4)?, pathway: r.get(5)?,
                action_type: col_parse(r, 6)?, notes: r.get(7)?,
            }),
        )
    }

    pub fn list_targets_for_asset_programs(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<DrugProgramId, Vec<ProgramTargetBadge>>, StorageError> {
        let pairs = self.query_all(
            "SELECT l.program_id, t.id, t.hgnc_symbol, t.name, t.ensembl_id, t.uniprot_id, t.pathway, l.action_type, l.notes
               FROM drug_program_targets l
               JOIN drug_programs p ON p.id = l.program_id
               JOIN biological_targets t ON t.id = l.target_id
              WHERE p.asset_id = ?1 ORDER BY UPPER(t.hgnc_symbol) ASC",
            params![asset_id.to_string()],
            |r| Ok((col_parse::<DrugProgramId>(r, 0)?, ProgramTargetBadge {
                target_id: col_parse(r, 1)?, hgnc_symbol: r.get(2)?, name: r.get(3)?,
                ensembl_id: r.get(4)?, uniprot_id: r.get(5)?, pathway: r.get(6)?,
                action_type: col_parse(r, 7)?, notes: r.get(8)?,
            })),
        )?;
        let mut map: HashMap<DrugProgramId, Vec<ProgramTargetBadge>> = HashMap::new();
        for (pid, badge) in pairs {
            map.entry(pid).or_default().push(badge);
        }
        Ok(map)
    }

    pub fn list_all_program_target_links(&self) -> Result<Vec<ProgramTargetLink>, StorageError> {
        self.query_all(
            "SELECT program_id, target_id, action_type, notes, created_at
               FROM drug_program_targets ORDER BY created_at ASC, program_id ASC, target_id ASC",
            [],
            |r| {
                Ok(ProgramTargetLink {
                    program_id: col_parse(r, 0)?,
                    target_id: col_parse(r, 1)?,
                    action_type: col_parse(r, 2)?,
                    notes: r.get(3)?,
                    created_at: col_dt(r, 4)?,
                })
            },
        )
    }

    pub fn list_peer_programs_sharing_targets(
        &self,
        source_program_id: DrugProgramId,
    ) -> Result<Vec<(BiologicalTarget, DrugProgram)>, StorageError> {
        let Some(source_prog) = self.get_drug_program(source_program_id)? else {
            return Ok(Vec::new());
        };
        let ids = self.query_all(
            "SELECT DISTINCT l_peer.target_id, l_peer.program_id
               FROM drug_program_targets l_src
               JOIN drug_program_targets l_peer ON l_peer.target_id = l_src.target_id
               JOIN drug_programs p_peer ON p_peer.id = l_peer.program_id
              WHERE l_src.program_id = ?1 AND p_peer.asset_id != ?2
              ORDER BY l_peer.target_id ASC, l_peer.program_id ASC",
            params![
                source_program_id.to_string(),
                source_prog.asset_id.to_string()
            ],
            |r| {
                Ok((
                    col_parse::<BiologicalTargetId>(r, 0)?,
                    col_parse::<DrugProgramId>(r, 1)?,
                ))
            },
        )?;
        let mut pairs = Vec::new();
        for (tgt_id, prog_id) in ids {
            if let (Some(tgt), Some(prog)) = (
                self.get_biological_target(tgt_id)?,
                self.get_drug_program(prog_id)?,
            ) {
                pairs.push((tgt, prog));
            }
        }
        Ok(pairs)
    }

    pub fn list_unscoped_competitor_asset_ids(
        &self,
        scoped_asset_ids: &HashSet<AssetId>,
    ) -> Result<Vec<AssetId>, StorageError> {
        if scoped_asset_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = self.query_all(
            "SELECT DISTINCT p_peer.asset_id, p_src.asset_id
               FROM drug_program_targets l_src
               JOIN drug_programs p_src ON p_src.id = l_src.program_id
               JOIN drug_program_targets l_peer ON l_peer.target_id = l_src.target_id
               JOIN drug_programs p_peer ON p_peer.id = l_peer.program_id
              WHERE p_peer.asset_id != p_src.asset_id ORDER BY p_peer.asset_id ASC",
            [],
            |r| Ok((col_parse::<AssetId>(r, 0)?, col_parse::<AssetId>(r, 1)?)),
        )?;
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (peer_id, src_id) in rows {
            if scoped_asset_ids.contains(&src_id)
                && !scoped_asset_ids.contains(&peer_id)
                && seen.insert(peer_id)
            {
                out.push(peer_id);
            }
        }
        Ok(out)
    }

    pub fn list_targets_linked_to_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<LinkedAssetTarget>, StorageError> {
        let rows = self.query_all(
            "SELECT t.id, p.name, l.action_type
               FROM drug_program_targets l
               JOIN drug_programs p ON p.id = l.program_id
               JOIN biological_targets t ON t.id = l.target_id
              WHERE p.asset_id = ?1 ORDER BY UPPER(t.hgnc_symbol) ASC, p.position ASC, p.name ASC",
            params![asset_id.to_string()],
            |r| {
                Ok((
                    col_parse::<BiologicalTargetId>(r, 0)?,
                    r.get::<_, String>(1)?,
                    col_parse::<TargetActionType>(r, 2)?,
                ))
            },
        )?;
        let mut order = Vec::new();
        let mut grouped: HashMap<BiologicalTargetId, Vec<(String, TargetActionType)>> =
            HashMap::new();
        for (tgt_id, prog_name, action) in rows {
            if !grouped.contains_key(&tgt_id) {
                order.push(tgt_id);
            }
            grouped.entry(tgt_id).or_default().push((prog_name, action));
        }
        let mut out = Vec::new();
        for tgt_id in order {
            if let Some(target) = self.get_biological_target(tgt_id)? {
                out.push((target, grouped.remove(&tgt_id).unwrap_or_default()));
            }
        }
        Ok(out)
    }

    pub fn list_literature_papers(
        &self,
        filter: &LiteratureFilter,
    ) -> Result<Vec<LiteraturePaper>, StorageError> {
        let mut clauses: Vec<String> = Vec::new();
        let mut vals: Vec<String> = Vec::new();
        if let Some(v) = filter.asset_id {
            vals.push(v.to_string());
            clauses.push(format!("asset_id = ?{}", vals.len()));
        }
        if let Some(v) = filter.program_id {
            vals.push(v.to_string());
            clauses.push(format!("program_id = ?{}", vals.len()));
        }
        if let Some(v) = filter.target_id {
            vals.push(v.to_string());
            clauses.push(format!("target_id = ?{}", vals.len()));
        }
        if let Some(ref v) = filter.nct_id {
            vals.push(v.trim().to_ascii_uppercase());
            clauses.push(format!("UPPER(nct_id) = ?{}", vals.len()));
        }

        let mut sql = LITERATURE_SELECT.to_string();
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY COALESCE(published_date, CAST(pub_year AS TEXT) || '-01-01', '') DESC, cited_by_count DESC, created_at DESC, id DESC");
        if let Some(limit) = filter.limit {
            sql.push_str(&format!(" LIMIT {}", limit.clamp(1, 500)));
        }
        self.query_all(
            &sql,
            rusqlite::params_from_iter(vals.iter()),
            row_to_literature,
        )
    }

    pub fn get_literature_paper(
        &self,
        id: LiteraturePaperId,
    ) -> Result<Option<LiteraturePaper>, StorageError> {
        self.query_opt(
            &format!("{LITERATURE_SELECT} WHERE id = ?1"),
            params![id.to_string()],
            row_to_literature,
        )
    }

    pub fn upsert_literature_paper(
        &self,
        paper: &LiteraturePaper,
    ) -> Result<LiteraturePaper, StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let asset_s = paper.asset_id.map(|id| id.to_string());
        let prog_s = paper.program_id.map(|id| id.to_string());
        let tgt_s = paper.target_id.map(|id| id.to_string());
        let norm_key = paper.external_key.trim().to_ascii_lowercase();
        let norm_nct = paper
            .nct_id
            .as_deref()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty());
        let norm_pmid = paper
            .pmid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let norm_pmcid = paper
            .pmcid
            .as_deref()
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty());
        let norm_doi = paper
            .doi
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let effective_preprint = paper.effective_is_preprint();
        let rigor_json = to_opt_json(paper.preclinical_rigor.as_ref())?;

        let existing: Option<(String, String)> = tx.query_row(
            "SELECT id, external_key FROM literature_papers
              WHERE COALESCE(asset_id, '') = COALESCE(?2, '')
                AND COALESCE(program_id, '') = COALESCE(?3, '')
                AND COALESCE(target_id, '') = COALESCE(?4, '')
                AND (LOWER(external_key) = ?1 OR (?5 IS NOT NULL AND pmid = ?5)
                     OR (?6 IS NOT NULL AND UPPER(pmcid) = ?6) OR (?7 IS NOT NULL AND LOWER(doi) = ?7))
              ORDER BY CASE WHEN LOWER(external_key) = ?1 THEN 0 ELSE 1 END, created_at ASC LIMIT 1",
            params![norm_key, asset_s, prog_s, tgt_s, norm_pmid, norm_pmcid, norm_doi],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;

        if let Some((id_str, existing_key)) = existing {
            let id = LiteraturePaperId::from_str(&id_str).map_err(invalid)?;
            let next_key = if !existing_key.eq_ignore_ascii_case(&norm_key)
                && (norm_key.starts_with("pmid:")
                    || (existing_key.starts_with("manual:") && !norm_key.starts_with("manual:")))
            {
                let taken: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM literature_papers WHERE LOWER(external_key) = ?1
                        AND COALESCE(asset_id, '') = COALESCE(?2, '') AND COALESCE(program_id, '') = COALESCE(?3, '')
                        AND COALESCE(target_id, '') = COALESCE(?4, '') AND id != ?5)",
                    params![norm_key, asset_s, prog_s, tgt_s, id_str],
                    |r| r.get(0),
                )?;
                if taken {
                    existing_key
                } else {
                    norm_key.clone()
                }
            } else {
                existing_key
            };
            tx.execute(
                "UPDATE literature_papers
                    SET external_key = ?2, nct_id = COALESCE(?3, nct_id), pmid = COALESCE(?4, pmid),
                        pmcid = COALESCE(?5, pmcid), doi = COALESCE(?6, doi), source = ?7, title = ?8,
                        authors = CASE WHEN ?9 != '' THEN ?9 ELSE authors END,
                        journal = COALESCE(?10, journal), pub_year = COALESCE(?11, pub_year),
                        published_date = COALESCE(?12, published_date), abstract_text = COALESCE(?13, abstract_text),
                        cited_by_count = MAX(cited_by_count, ?14), is_open_access = ?15, is_preprint = ?16,
                        url = COALESCE(?17, url), query_tag = COALESCE(?18, query_tag),
                        preclinical_rigor_json = COALESCE(?19, preclinical_rigor_json), updated_at = ?20
                  WHERE id = ?1",
                params![
                    id_str, next_key, norm_nct, norm_pmid, norm_pmcid, norm_doi, paper.source.as_str(),
                    paper.title, paper.authors, paper.journal, paper.pub_year, fmt_opt_date(paper.published_date),
                    paper.abstract_text, i64::from(paper.cited_by_count), i64::from(paper.is_open_access),
                    i64::from(effective_preprint), paper.url, paper.query_tag, rigor_json, paper.updated_at.to_rfc3339(),
                ],
            )?;
            tx.commit()?;
            return self
                .get_literature_paper(id)?
                .ok_or_else(|| StorageError::InvalidData("missing updated paper".into()));
        }

        tx.execute(
            "INSERT INTO literature_papers (
                id, external_key, asset_id, program_id, target_id, nct_id, pmid, pmcid, doi,
                source, title, authors, journal, pub_year, published_date, abstract_text,
                cited_by_count, is_open_access, is_preprint, url, query_tag,
                preclinical_rigor_json, created_at, updated_at
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24)",
            params![
                paper.id.to_string(), norm_key, asset_s, prog_s, tgt_s, norm_nct, norm_pmid, norm_pmcid, norm_doi,
                paper.source.as_str(), paper.title, paper.authors, paper.journal, paper.pub_year,
                fmt_opt_date(paper.published_date), paper.abstract_text, i64::from(paper.cited_by_count),
                i64::from(paper.is_open_access), i64::from(effective_preprint), paper.url, paper.query_tag,
                rigor_json, paper.created_at.to_rfc3339(), paper.updated_at.to_rfc3339(),
            ],
        )?;
        tx.commit()?;
        self.get_literature_paper(paper.id)?
            .ok_or_else(|| StorageError::InvalidData("missing inserted paper".into()))
    }

    pub fn update_literature_paper_rigor(
        &self,
        id: LiteraturePaperId,
        rigor: Option<&PreclinicalRigorChecklist>,
        updated_at: DateTime<Utc>,
    ) -> Result<bool, StorageError> {
        let rigor_json = to_opt_json(rigor)?;
        Ok(self.conn.execute(
            "UPDATE literature_papers SET preclinical_rigor_json = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.to_string(), rigor_json, updated_at.to_rfc3339()],
        )? > 0)
    }

    pub fn delete_literature_paper(&self, id: LiteraturePaperId) -> Result<bool, StorageError> {
        self.delete_by_key("literature_papers", "id", &id.to_string())
    }

    pub fn count_literature_by_target(
        &self,
    ) -> Result<HashMap<BiologicalTargetId, usize>, StorageError> {
        let mut stmt = self.conn.prepare("SELECT target_id, COUNT(*) FROM literature_papers WHERE target_id IS NOT NULL GROUP BY target_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = HashMap::new();
        for r in rows {
            let (id_s, cnt) = r?;
            if let Ok(id) = BiologicalTargetId::from_str(&id_s) {
                out.insert(id, usize::try_from(cnt.max(0)).unwrap_or(0));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::research::{DrugModality, ProgramStage};
    use crate::domain::target_biology::PublicationSource;
    use chrono::Utc;

    fn mk_prog(
        asset_id: AssetId,
        name: &str,
        modality: DrugModality,
        moa: &str,
        stage: ProgramStage,
    ) -> DrugProgram {
        let now = Utc::now();
        DrugProgram {
            id: DrugProgramId::new(),
            asset_id,
            name: name.into(),
            modality,
            mechanism_of_action: moa.into(),
            indication: "NSCLC".into(),
            therapeutic_area: None,
            stage,
            is_lead: true,
            partner_name: None,
            peak_sales_usd: None,
            probability_of_success: None,
            ownership_pct: None,
            peak_sales_multiple: None,
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        }
    }

    fn mk_target(sym: &str, name: &str, ensg: &str, up: &str) -> BiologicalTarget {
        let now = Utc::now();
        BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: sym.into(),
            name: name.into(),
            ensembl_id: Some(ensg.into()),
            uniprot_id: Some(up.into()),
            biotype: Some("protein_coding".into()),
            pathway: Some("Signal Transduction".into()),
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn targets_many_to_many_and_peer_lookup_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let now = Utc::now();
        let asset_a = Asset::new(
            Ticker::new("ALPH"),
            "Alpha Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let asset_b = Asset::new(
            Ticker::new("BETA"),
            "Beta Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset_a).unwrap();
        store.upsert_asset(&asset_b).unwrap();

        let prog_a = mk_prog(
            asset_a.id(),
            "ALPH-101",
            DrugModality::default(),
            "EGFR x MET bispecific",
            ProgramStage::Phase2,
        );
        let prog_b = mk_prog(
            asset_b.id(),
            "BETA-202",
            DrugModality::SmallMolecule,
            "EGFR TKI",
            ProgramStage::Phase3,
        );
        store.create_drug_program(&prog_a).unwrap();
        store.create_drug_program(&prog_b).unwrap();

        let egfr = mk_target(
            "EGFR",
            "Epidermal growth factor receptor",
            "ENSG00000146648",
            "P00533",
        );
        let met = mk_target("MET", "MET proto-oncogene", "ENSG00000105976", "P08581");
        store.create_biological_target(&egfr).unwrap();
        store.create_biological_target(&met).unwrap();

        for (pid, tid, act, notes) in [
            (prog_a.id, egfr.id, TargetActionType::Binder, "Arm 1"),
            (prog_a.id, met.id, TargetActionType::Binder, "Arm 2"),
            (prog_b.id, egfr.id, TargetActionType::Inhibitor, ""),
        ] {
            store
                .upsert_program_target_link(&ProgramTargetLink {
                    program_id: pid,
                    target_id: tid,
                    action_type: act,
                    notes: notes.into(),
                    created_at: now,
                })
                .unwrap();
        }

        assert_eq!(store.list_targets_for_program(prog_a.id).unwrap().len(), 2);
        let peers = store.list_peer_programs_sharing_targets(prog_b.id).unwrap();
        assert_eq!(
            (peers.len(), peers[0].0.hgnc_symbol.as_str(), peers[0].1.id),
            (1, "EGFR", prog_a.id)
        );

        let paper = LiteraturePaper {
            id: LiteraturePaperId::new(),
            external_key: "pmid:43003982".into(),
            asset_id: Some(asset_a.id()),
            program_id: Some(prog_a.id),
            target_id: Some(egfr.id),
            nct_id: None,
            pmid: Some("43003982".into()),
            pmcid: None,
            doi: Some("10.1038/example".into()),
            source: PublicationSource::PubMed,
            title: "EGFR x MET preclinical study".into(),
            authors: "Smith J".into(),
            journal: Some("Nature".into()),
            pub_year: Some(2026),
            published_date: None,
            abstract_text: None,
            cited_by_count: 5,
            is_open_access: true,
            is_preprint: false,
            url: None,
            query_tag: Some("target:EGFR".into()),
            preclinical_rigor: None,
            created_at: now,
            updated_at: now,
        };
        let saved = store.upsert_literature_paper(&paper).unwrap();
        let checklist = PreclinicalRigorChecklist {
            randomized: Some(true),
            blinded_assessment: Some(true),
            ..Default::default()
        };
        store
            .update_literature_paper_rigor(saved.id, Some(&checklist), now)
            .unwrap();

        let mut resynced = paper.clone();
        resynced.id = LiteraturePaperId::new();
        resynced.cited_by_count = 12;
        let after = store.upsert_literature_paper(&resynced).unwrap();
        assert_eq!(
            (after.id, after.cited_by_count, &after.preclinical_rigor),
            (saved.id, 12, &Some(checklist.clone()))
        );

        let mut doi_first = LiteraturePaper {
            id: LiteraturePaperId::new(),
            external_key: "doi:10.1038/upgrade-test".into(),
            pmid: None,
            doi: Some("10.1038/UPGRADE-TEST".into()),
            program_id: None,
            target_id: None,
            cited_by_count: 9,
            ..paper.clone()
        };
        let saved_doi = store.upsert_literature_paper(&doi_first).unwrap();
        store
            .update_literature_paper_rigor(saved_doi.id, Some(&checklist), now)
            .unwrap();

        doi_first.id = LiteraturePaperId::new();
        doi_first.external_key = "pmid:99887766".into();
        doi_first.pmid = Some("99887766".into());
        doi_first.authors = String::new();
        doi_first.cited_by_count = 2;
        let upgraded = store.upsert_literature_paper(&doi_first).unwrap();
        assert_eq!(
            (
                upgraded.id,
                upgraded.external_key.as_str(),
                upgraded.authors.as_str(),
                upgraded.cited_by_count
            ),
            (saved_doi.id, "pmid:99887766", "Smith J", 9)
        );
        assert_eq!(upgraded.preclinical_rigor, Some(checklist.clone()));

        let mut asset_paper = LiteraturePaper {
            id: LiteraturePaperId::new(),
            program_id: None,
            preclinical_rigor: None,
            ..paper.clone()
        };
        let saved_asset_paper = store.upsert_literature_paper(&asset_paper).unwrap();
        assert!(saved_asset_paper.preclinical_rigor.is_none());

        assert!(store.delete_drug_program(prog_a.id).unwrap());
        assert_eq!(
            store
                .get_literature_paper(saved_asset_paper.id)
                .unwrap()
                .unwrap()
                .preclinical_rigor,
            Some(checklist)
        );

        for tid in [egfr.id, met.id] {
            asset_paper = LiteraturePaper {
                id: LiteraturePaperId::new(),
                external_key: "pmid:77777777".into(),
                asset_id: None,
                program_id: None,
                target_id: Some(tid),
                pmid: Some("77777777".into()),
                doi: None,
                title: "Shared target paper".into(),
                authors: "Lee K".into(),
                journal: None,
                cited_by_count: 1,
                is_open_access: false,
                query_tag: None,
                ..paper.clone()
            };
            store.upsert_literature_paper(&asset_paper).unwrap();
        }
        assert!(store.delete_biological_target(egfr.id).unwrap());
        assert!(store.delete_biological_target(met.id).unwrap());
    }
}
