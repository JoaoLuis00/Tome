//! SQLite persistence for `BiologicalTarget`, many-to-many `drug_program_targets`,
//! and `LiteraturePaper` records (Phase 7B).

use std::collections::HashMap;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};

use super::{StorageError, Store, invalid};
use crate::domain::research::DrugProgram;
use crate::domain::target_biology::{
    BiologicalTarget, GeneticDirectionality, LiteraturePaper, PreclinicalRigorChecklist,
    ProgramTargetBadge, ProgramTargetLink, PublicationSource, TargetActionType,
    TargetBiologyProfile,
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

/// A biological target linked to an asset's pipeline along with the `(program_name, action_type)`
/// pairs referencing it.
pub type LinkedAssetTarget = (BiologicalTarget, Vec<(String, TargetActionType)>);

fn parse_dt(raw: String) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(&raw)
        .map(|d| d.with_timezone(&Utc))
        .map_err(invalid)
}

fn parse_opt_dt(raw: Option<String>) -> Result<Option<DateTime<Utc>>, StorageError> {
    raw.map(parse_dt).transpose()
}

fn parse_opt_date(raw: Option<String>) -> Result<Option<NaiveDate>, StorageError> {
    raw.map(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(invalid))
        .transpose()
}

fn row_to_target(row: &Row<'_>) -> Result<BiologicalTarget, StorageError> {
    let id = BiologicalTargetId::from_str(&row.get::<_, String>(0)?).map_err(invalid)?;
    let profile_json: Option<String> = row.get(8)?;
    let open_targets_profile: Option<TargetBiologyProfile> = profile_json
        .map(|raw| serde_json::from_str(&raw).map_err(invalid))
        .transpose()?;
    let directionality_raw: Option<String> = row.get(12)?;
    let directionality_verified = directionality_raw
        .map(|s| GeneticDirectionality::from_str(&s).map_err(invalid))
        .transpose()?;

    Ok(BiologicalTarget {
        id,
        hgnc_symbol: row.get(1)?,
        name: row.get(2)?,
        ensembl_id: row.get(3)?,
        uniprot_id: row.get(4)?,
        biotype: row.get(5)?,
        pathway: row.get(6)?,
        biology_summary: row.get(7)?,
        directionality_verified,
        open_targets_profile,
        synced_at: parse_opt_dt(row.get(9)?)?,
        created_at: parse_dt(row.get(10)?)?,
        updated_at: parse_dt(row.get(11)?)?,
    })
}

fn row_to_literature(row: &Row<'_>) -> Result<LiteraturePaper, StorageError> {
    let id = LiteraturePaperId::from_str(&row.get::<_, String>(0)?).map_err(invalid)?;
    let asset_id = row
        .get::<_, Option<String>>(2)?
        .map(|s| AssetId::from_str(&s).map_err(invalid))
        .transpose()?;
    let program_id = row
        .get::<_, Option<String>>(3)?
        .map(|s| DrugProgramId::from_str(&s).map_err(invalid))
        .transpose()?;
    let target_id = row
        .get::<_, Option<String>>(4)?
        .map(|s| BiologicalTargetId::from_str(&s).map_err(invalid))
        .transpose()?;
    let source = PublicationSource::from_str(&row.get::<_, String>(9)?).map_err(invalid)?;
    let rigor_json: Option<String> = row.get(20)?;
    let preclinical_rigor: Option<PreclinicalRigorChecklist> = rigor_json
        .map(|raw| serde_json::from_str(&raw).map_err(invalid))
        .transpose()?;

    Ok(LiteraturePaper {
        id,
        external_key: row.get(1)?,
        asset_id,
        program_id,
        target_id,
        nct_id: row.get(5)?,
        pmid: row.get(6)?,
        pmcid: row.get(7)?,
        doi: row.get(8)?,
        source,
        title: row.get(10)?,
        authors: row.get(11)?,
        journal: row.get(12)?,
        pub_year: row.get(13)?,
        published_date: parse_opt_date(row.get(14)?)?,
        abstract_text: row.get(15)?,
        cited_by_count: u32::try_from(row.get::<_, i64>(16)?.max(0)).unwrap_or(0),
        is_open_access: row.get::<_, i64>(17)? != 0,
        is_preprint: row.get::<_, i64>(18)? != 0,
        url: row.get(19)?,
        query_tag: row.get(21)?,
        preclinical_rigor,
        created_at: parse_dt(row.get(22)?)?,
        updated_at: parse_dt(row.get(23)?)?,
    })
}

const TARGET_SELECT: &str = "SELECT id, hgnc_symbol, name, ensembl_id, uniprot_id, biotype,
    pathway, biology_summary, open_targets_json, synced_at, created_at, updated_at,
    directionality_verified
    FROM biological_targets";

const LITERATURE_SELECT: &str = "SELECT id, external_key, asset_id, program_id, target_id,
    nct_id, pmid, pmcid, doi, source, title, authors, journal, pub_year, published_date,
    abstract_text, cited_by_count, is_open_access, is_preprint, url,
    preclinical_rigor_json, query_tag, created_at, updated_at
    FROM literature_papers";

impl Store {
    // -----------------------------------------------------------------------
    // Biological Targets
    // -----------------------------------------------------------------------

    pub fn list_biological_targets(&self) -> Result<Vec<BiologicalTarget>, StorageError> {
        let sql = format!("{TARGET_SELECT} ORDER BY UPPER(hgnc_symbol) ASC");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| Ok(row_to_target(row)))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn get_biological_target(
        &self,
        id: BiologicalTargetId,
    ) -> Result<Option<BiologicalTarget>, StorageError> {
        let sql = format!("{TARGET_SELECT} WHERE id = ?1");
        let row = self
            .conn
            .query_row(&sql, params![id.to_string()], |r| Ok(row_to_target(r)))
            .optional()?;
        row.transpose()
    }

    pub fn get_biological_target_by_symbol(
        &self,
        hgnc_symbol: &str,
    ) -> Result<Option<BiologicalTarget>, StorageError> {
        let sql = format!("{TARGET_SELECT} WHERE UPPER(hgnc_symbol) = UPPER(?1)");
        let row = self
            .conn
            .query_row(&sql, params![hgnc_symbol.trim()], |r| Ok(row_to_target(r)))
            .optional()?;
        row.transpose()
    }

    pub fn create_biological_target(&self, target: &BiologicalTarget) -> Result<(), StorageError> {
        let profile_json = target
            .open_targets_profile
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;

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
        let profile_json = target
            .open_targets_profile
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;

        let affected = self.conn.execute(
            "UPDATE biological_targets
                SET hgnc_symbol = ?2,
                    name = ?3,
                    ensembl_id = ?4,
                    uniprot_id = ?5,
                    biotype = ?6,
                    pathway = ?7,
                    biology_summary = ?8,
                    open_targets_json = ?9,
                    synced_at = ?10,
                    updated_at = ?11,
                    directionality_verified = ?12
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
            "UPDATE biological_targets
                SET directionality_verified = ?2,
                    updated_at = ?3
              WHERE id = ?1",
            params![
                id.to_string(),
                directionality.map(|d| d.as_str()),
                now.to_rfc3339(),
            ],
        )?;
        Ok(affected > 0)
    }

    pub fn delete_biological_target(&self, id: BiologicalTargetId) -> Result<bool, StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let id_str = id.to_string();

        // Remove papers scoped solely to this target so they don't become unlinked orphans
        // (and collide on idx_literature_scope_ext when another target is deleted later).
        tx.execute(
            "DELETE FROM literature_papers
              WHERE target_id = ?1
                AND asset_id IS NULL
                AND program_id IS NULL",
            params![id_str],
        )?;

        // If any remaining paper on this target already exists at the same (asset, program)
        // scope with target_id IS NULL, preserve its rigor checklist on the surviving row
        // before removing the duplicate so ON DELETE SET NULL cannot violate the unique index.
        tx.execute(
            "UPDATE literature_papers
                SET preclinical_rigor_json = COALESCE(
                        preclinical_rigor_json,
                        (SELECT src.preclinical_rigor_json
                           FROM literature_papers src
                          WHERE src.target_id = ?1
                            AND LOWER(src.external_key) = LOWER(literature_papers.external_key)
                            AND COALESCE(src.asset_id, '') = COALESCE(literature_papers.asset_id, '')
                            AND COALESCE(src.program_id, '') = COALESCE(literature_papers.program_id, '')
                            AND src.preclinical_rigor_json IS NOT NULL
                          LIMIT 1)
                    )
              WHERE target_id IS NULL
                AND preclinical_rigor_json IS NULL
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

    // -----------------------------------------------------------------------
    // Many-to-Many Program <-> Target Links
    // -----------------------------------------------------------------------

    pub fn upsert_program_target_link(&self, link: &ProgramTargetLink) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO drug_program_targets (program_id, target_id, action_type, notes, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(program_id, target_id) DO UPDATE SET
                 action_type = excluded.action_type,
                 notes = excluded.notes",
            params![
                link.program_id.to_string(),
                link.target_id.to_string(),
                link.action_type.as_str(),
                link.notes,
                link.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_program_target_link(
        &self,
        program_id: DrugProgramId,
        target_id: BiologicalTargetId,
    ) -> Result<bool, StorageError> {
        let affected = self.conn.execute(
            "DELETE FROM drug_program_targets WHERE program_id = ?1 AND target_id = ?2",
            params![program_id.to_string(), target_id.to_string()],
        )?;
        Ok(affected > 0)
    }

    pub fn list_targets_for_program(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Vec<ProgramTargetBadge>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.hgnc_symbol, t.name, t.ensembl_id, t.uniprot_id, t.pathway,
                    l.action_type, l.notes
               FROM drug_program_targets l
               JOIN biological_targets t ON t.id = l.target_id
              WHERE l.program_id = ?1
              ORDER BY UPPER(t.hgnc_symbol) ASC",
        )?;
        let rows = stmt.query_map(params![program_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?;

        let mut out = Vec::new();
        for r in rows {
            let (id_str, hgnc_symbol, name, ensembl_id, uniprot_id, pathway, action_str, notes) =
                r?;
            out.push(ProgramTargetBadge {
                target_id: BiologicalTargetId::from_str(&id_str).map_err(invalid)?,
                hgnc_symbol,
                name,
                ensembl_id,
                uniprot_id,
                pathway,
                action_type: TargetActionType::from_str(&action_str).map_err(invalid)?,
                notes,
            });
        }
        Ok(out)
    }

    pub fn list_targets_for_asset_programs(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<DrugProgramId, Vec<ProgramTargetBadge>>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT l.program_id, t.id, t.hgnc_symbol, t.name, t.ensembl_id, t.uniprot_id,
                    t.pathway, l.action_type, l.notes
               FROM drug_program_targets l
               JOIN drug_programs p ON p.id = l.program_id
               JOIN biological_targets t ON t.id = l.target_id
              WHERE p.asset_id = ?1
              ORDER BY UPPER(t.hgnc_symbol) ASC",
        )?;
        let rows = stmt.query_map(params![asset_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?;

        let mut map: HashMap<DrugProgramId, Vec<ProgramTargetBadge>> = HashMap::new();
        for r in rows {
            let (
                prog_str,
                tgt_str,
                hgnc_symbol,
                name,
                ensembl_id,
                uniprot_id,
                pathway,
                action_str,
                notes,
            ) = r?;
            let prog_id = DrugProgramId::from_str(&prog_str).map_err(invalid)?;
            map.entry(prog_id).or_default().push(ProgramTargetBadge {
                target_id: BiologicalTargetId::from_str(&tgt_str).map_err(invalid)?,
                hgnc_symbol,
                name,
                ensembl_id,
                uniprot_id,
                pathway,
                action_type: TargetActionType::from_str(&action_str).map_err(invalid)?,
                notes,
            });
        }
        Ok(map)
    }

    pub fn list_all_program_target_links(&self) -> Result<Vec<ProgramTargetLink>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT program_id, target_id, action_type, notes, created_at
               FROM drug_program_targets
              ORDER BY created_at ASC, program_id ASC, target_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (prog_s, tgt_s, act_s, notes, created_s) = r?;
            out.push(ProgramTargetLink {
                program_id: DrugProgramId::from_str(&prog_s).map_err(invalid)?,
                target_id: BiologicalTargetId::from_str(&tgt_s).map_err(invalid)?,
                action_type: TargetActionType::from_str(&act_s).map_err(invalid)?,
                notes,
                created_at: parse_dt(created_s)?,
            });
        }
        Ok(out)
    }

    /// Return all `(BiologicalTarget, DrugProgram)` pairs for competitor programs
    /// on OTHER assets that share at least one biological target with `source_program_id`.
    pub fn list_peer_programs_sharing_targets(
        &self,
        source_program_id: DrugProgramId,
    ) -> Result<Vec<(BiologicalTarget, DrugProgram)>, StorageError> {
        let Some(source_prog) = self.get_drug_program(source_program_id)? else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT l_peer.target_id, l_peer.program_id
               FROM drug_program_targets l_src
               JOIN drug_program_targets l_peer ON l_peer.target_id = l_src.target_id
               JOIN drug_programs p_peer ON p_peer.id = l_peer.program_id
              WHERE l_src.program_id = ?1
                AND p_peer.asset_id != ?2
              ORDER BY l_peer.target_id ASC, l_peer.program_id ASC",
        )?;
        let rows = stmt.query_map(
            params![
                source_program_id.to_string(),
                source_prog.asset_id.to_string()
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?;

        let mut pairs = Vec::new();
        for r in rows {
            let (tgt_s, prog_s) = r?;
            let tgt_id = BiologicalTargetId::from_str(&tgt_s).map_err(invalid)?;
            let prog_id = DrugProgramId::from_str(&prog_s).map_err(invalid)?;
            if let (Some(tgt), Some(prog)) = (
                self.get_biological_target(tgt_id)?,
                self.get_drug_program(prog_id)?,
            ) {
                pairs.push((tgt, prog));
            }
        }
        Ok(pairs)
    }

    /// Return distinct asset IDs of competitor programs that share at least one
    /// [`BiologicalTarget`] with any asset in `scoped_asset_ids`, excluding assets
    /// already in `scoped_asset_ids`.
    pub fn list_unscoped_competitor_asset_ids(
        &self,
        scoped_asset_ids: &std::collections::HashSet<AssetId>,
    ) -> Result<Vec<AssetId>, StorageError> {
        if scoped_asset_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT p_peer.asset_id, p_src.asset_id
               FROM drug_program_targets l_src
               JOIN drug_programs p_src ON p_src.id = l_src.program_id
               JOIN drug_program_targets l_peer ON l_peer.target_id = l_src.target_id
               JOIN drug_programs p_peer ON p_peer.id = l_peer.program_id
              WHERE p_peer.asset_id != p_src.asset_id
              ORDER BY p_peer.asset_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for r in rows {
            let (peer_s, src_s) = r?;
            let peer_id = AssetId::from_str(&peer_s).map_err(invalid)?;
            let src_id = AssetId::from_str(&src_s).map_err(invalid)?;
            if scoped_asset_ids.contains(&src_id)
                && !scoped_asset_ids.contains(&peer_id)
                && seen.insert(peer_id)
            {
                out.push(peer_id);
            }
        }
        Ok(out)
    }

    /// Return all distinct [`BiologicalTarget`]s linked to any program of `asset_id`,
    /// along with the names/action types of the programs linking them.
    pub fn list_targets_linked_to_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<LinkedAssetTarget>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, p.name, l.action_type
               FROM drug_program_targets l
               JOIN drug_programs p ON p.id = l.program_id
               JOIN biological_targets t ON t.id = l.target_id
              WHERE p.asset_id = ?1
              ORDER BY UPPER(t.hgnc_symbol) ASC, p.position ASC, p.name ASC",
        )?;
        let rows = stmt.query_map(params![asset_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;

        let mut order: Vec<BiologicalTargetId> = Vec::new();
        let mut grouped: HashMap<BiologicalTargetId, Vec<(String, TargetActionType)>> =
            HashMap::new();
        for r in rows {
            let (tgt_s, prog_name, act_s) = r?;
            let tgt_id = BiologicalTargetId::from_str(&tgt_s).map_err(invalid)?;
            let action = TargetActionType::from_str(&act_s).map_err(invalid)?;
            if !grouped.contains_key(&tgt_id) {
                order.push(tgt_id);
            }
            grouped.entry(tgt_id).or_default().push((prog_name, action));
        }

        let mut out = Vec::new();
        for tgt_id in order {
            if let Some(target) = self.get_biological_target(tgt_id)? {
                let progs = grouped.remove(&tgt_id).unwrap_or_default();
                out.push((target, progs));
            }
        }
        Ok(out)
    }

    // -----------------------------------------------------------------------
    // Literature Papers
    // -----------------------------------------------------------------------

    pub fn list_literature_papers(
        &self,
        filter: &LiteratureFilter,
    ) -> Result<Vec<LiteraturePaper>, StorageError> {
        let mut clauses: Vec<String> = Vec::new();
        let mut bind_vals: Vec<String> = Vec::new();

        if let Some(asset_id) = filter.asset_id {
            bind_vals.push(asset_id.to_string());
            clauses.push(format!("asset_id = ?{}", bind_vals.len()));
        }
        if let Some(program_id) = filter.program_id {
            bind_vals.push(program_id.to_string());
            clauses.push(format!("program_id = ?{}", bind_vals.len()));
        }
        if let Some(target_id) = filter.target_id {
            bind_vals.push(target_id.to_string());
            clauses.push(format!("target_id = ?{}", bind_vals.len()));
        }
        if let Some(ref nct_id) = filter.nct_id {
            bind_vals.push(nct_id.trim().to_ascii_uppercase());
            clauses.push(format!("UPPER(nct_id) = ?{}", bind_vals.len()));
        }

        let mut sql = LITERATURE_SELECT.to_string();
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(
            " ORDER BY COALESCE(published_date, CAST(pub_year AS TEXT) || '-01-01', '') DESC, cited_by_count DESC, created_at DESC, id DESC",
        );
        if let Some(limit) = filter.limit {
            sql.push_str(&format!(" LIMIT {}", limit.clamp(1, 500)));
        }

        let mut stmt = self.conn.prepare(&sql)?;
        let params_refs: Vec<&dyn rusqlite::ToSql> = bind_vals
            .iter()
            .map(|v| v as &dyn rusqlite::ToSql)
            .collect();
        let rows = stmt.query_map(params_refs.as_slice(), |row| Ok(row_to_literature(row)))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn get_literature_paper(
        &self,
        id: LiteraturePaperId,
    ) -> Result<Option<LiteraturePaper>, StorageError> {
        let sql = format!("{LITERATURE_SELECT} WHERE id = ?1");
        let row = self
            .conn
            .query_row(&sql, params![id.to_string()], |r| Ok(row_to_literature(r)))
            .optional()?;
        row.transpose()
    }

    /// Upsert a literature paper deduplicated within `(asset_id, program_id, target_id)` by
    /// case-insensitive `external_key` or matching `pmid` / `pmcid` / `doi`.
    /// Preserves any existing `preclinical_rigor` checklist when the incoming paper has `None`.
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

        let existing: Option<(String, String)> = tx
            .query_row(
                "SELECT id, external_key FROM literature_papers
                  WHERE COALESCE(asset_id, '') = COALESCE(?2, '')
                    AND COALESCE(program_id, '') = COALESCE(?3, '')
                    AND COALESCE(target_id, '') = COALESCE(?4, '')
                    AND (
                        LOWER(external_key) = ?1
                        OR (?5 IS NOT NULL AND pmid = ?5)
                        OR (?6 IS NOT NULL AND UPPER(pmcid) = ?6)
                        OR (?7 IS NOT NULL AND LOWER(doi) = ?7)
                    )
                  ORDER BY CASE WHEN LOWER(external_key) = ?1 THEN 0 ELSE 1 END, created_at ASC
                  LIMIT 1",
                params![
                    norm_key, asset_s, prog_s, tgt_s, norm_pmid, norm_pmcid, norm_doi
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let rigor_json = paper
            .preclinical_rigor
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;

        if let Some((id_str, existing_key)) = existing {
            let id = LiteraturePaperId::from_str(&id_str).map_err(invalid)?;
            let next_key = if existing_key.eq_ignore_ascii_case(&norm_key) {
                existing_key
            } else if norm_key.starts_with("pmid:")
                || (existing_key.starts_with("manual:") && !norm_key.starts_with("manual:"))
            {
                let key_taken: bool = tx.query_row(
                    "SELECT EXISTS(
                            SELECT 1 FROM literature_papers
                             WHERE LOWER(external_key) = ?1
                               AND COALESCE(asset_id, '') = COALESCE(?2, '')
                               AND COALESCE(program_id, '') = COALESCE(?3, '')
                               AND COALESCE(target_id, '') = COALESCE(?4, '')
                               AND id != ?5
                        )",
                    params![norm_key, asset_s, prog_s, tgt_s, id_str],
                    |r| r.get(0),
                )?;
                if key_taken {
                    existing_key
                } else {
                    norm_key.clone()
                }
            } else {
                existing_key
            };

            tx.execute(
                "UPDATE literature_papers
                    SET external_key = ?2,
                        nct_id = COALESCE(?3, nct_id),
                        pmid = COALESCE(?4, pmid),
                        pmcid = COALESCE(?5, pmcid),
                        doi = COALESCE(?6, doi),
                        source = ?7,
                        title = ?8,
                        authors = CASE WHEN ?9 != '' THEN ?9 ELSE authors END,
                        journal = COALESCE(?10, journal),
                        pub_year = COALESCE(?11, pub_year),
                        published_date = COALESCE(?12, published_date),
                        abstract_text = COALESCE(?13, abstract_text),
                        cited_by_count = MAX(cited_by_count, ?14),
                        is_open_access = ?15,
                        is_preprint = ?16,
                        url = COALESCE(?17, url),
                        query_tag = COALESCE(?18, query_tag),
                        preclinical_rigor_json = COALESCE(?19, preclinical_rigor_json),
                        updated_at = ?20
                  WHERE id = ?1",
                params![
                    id_str,
                    next_key,
                    norm_nct,
                    norm_pmid,
                    norm_pmcid,
                    norm_doi,
                    paper.source.as_str(),
                    paper.title,
                    paper.authors,
                    paper.journal,
                    paper.pub_year,
                    paper
                        .published_date
                        .map(|d| d.format("%Y-%m-%d").to_string()),
                    paper.abstract_text,
                    i64::from(paper.cited_by_count),
                    if paper.is_open_access { 1i64 } else { 0i64 },
                    if effective_preprint { 1i64 } else { 0i64 },
                    paper.url,
                    paper.query_tag,
                    rigor_json,
                    paper.updated_at.to_rfc3339(),
                ],
            )?;
            tx.commit()?;
            return self
                .get_literature_paper(id)?
                .ok_or_else(|| StorageError::InvalidData("missing updated paper".into()));
        }

        tx.execute(
            "INSERT INTO literature_papers (
                id, external_key, asset_id, program_id, target_id, nct_id,
                pmid, pmcid, doi, source, title, authors, journal, pub_year,
                published_date, abstract_text, cited_by_count, is_open_access,
                is_preprint, url, query_tag, preclinical_rigor_json,
                created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6,
                ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, ?18,
                ?19, ?20, ?21, ?22,
                ?23, ?24
            )",
            params![
                paper.id.to_string(),
                norm_key,
                asset_s,
                prog_s,
                tgt_s,
                norm_nct,
                norm_pmid,
                norm_pmcid,
                norm_doi,
                paper.source.as_str(),
                paper.title,
                paper.authors,
                paper.journal,
                paper.pub_year,
                paper
                    .published_date
                    .map(|d| d.format("%Y-%m-%d").to_string()),
                paper.abstract_text,
                i64::from(paper.cited_by_count),
                if paper.is_open_access { 1i64 } else { 0i64 },
                if effective_preprint { 1i64 } else { 0i64 },
                paper.url,
                paper.query_tag,
                rigor_json,
                paper.created_at.to_rfc3339(),
                paper.updated_at.to_rfc3339(),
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
        let rigor_json = rigor
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;
        let affected = self.conn.execute(
            "UPDATE literature_papers
                SET preclinical_rigor_json = ?2,
                    updated_at = ?3
              WHERE id = ?1",
            params![id.to_string(), rigor_json, updated_at.to_rfc3339()],
        )?;
        Ok(affected > 0)
    }

    pub fn delete_literature_paper(&self, id: LiteraturePaperId) -> Result<bool, StorageError> {
        let affected = self.conn.execute(
            "DELETE FROM literature_papers WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(affected > 0)
    }

    /// Count saved literature papers grouped by `target_id`.
    pub fn count_literature_by_target(
        &self,
    ) -> Result<HashMap<BiologicalTargetId, usize>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT target_id, COUNT(*) FROM literature_papers
              WHERE target_id IS NOT NULL
              GROUP BY target_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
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
    use chrono::Utc;

    use super::*;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::research::{DrugModality, ProgramStage};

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

        let prog_a = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: asset_a.id(),
            name: "ALPH-101".into(),
            modality: DrugModality::default(),
            mechanism_of_action: "EGFR x MET bispecific".into(),
            indication: "NSCLC".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase2,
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
        };
        let prog_b = DrugProgram {
            id: DrugProgramId::new(),
            asset_id: asset_b.id(),
            name: "BETA-202".into(),
            modality: DrugModality::SmallMolecule,
            mechanism_of_action: "EGFR TKI".into(),
            indication: "NSCLC".into(),
            therapeutic_area: None,
            stage: ProgramStage::Phase3,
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
        };
        store.create_drug_program(&prog_a).unwrap();
        store.create_drug_program(&prog_b).unwrap();

        let egfr = BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "EGFR".into(),
            name: "Epidermal growth factor receptor".into(),
            ensembl_id: Some("ENSG00000146648".into()),
            uniprot_id: Some("P00533".into()),
            biotype: Some("protein_coding".into()),
            pathway: Some("Signal Transduction".into()),
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        };
        let met = BiologicalTarget {
            id: BiologicalTargetId::new(),
            hgnc_symbol: "MET".into(),
            name: "MET proto-oncogene".into(),
            ensembl_id: Some("ENSG00000105976".into()),
            uniprot_id: Some("P08581".into()),
            biotype: Some("protein_coding".into()),
            pathway: Some("Signal Transduction".into()),
            biology_summary: String::new(),
            directionality_verified: None,
            open_targets_profile: None,
            synced_at: None,
            created_at: now,
            updated_at: now,
        };
        store.create_biological_target(&egfr).unwrap();
        store.create_biological_target(&met).unwrap();

        // Bispecific program A links to BOTH EGFR and MET
        store
            .upsert_program_target_link(&ProgramTargetLink {
                program_id: prog_a.id,
                target_id: egfr.id,
                action_type: TargetActionType::Binder,
                notes: "Arm 1".into(),
                created_at: now,
            })
            .unwrap();
        store
            .upsert_program_target_link(&ProgramTargetLink {
                program_id: prog_a.id,
                target_id: met.id,
                action_type: TargetActionType::Binder,
                notes: "Arm 2".into(),
                created_at: now,
            })
            .unwrap();
        // Rival program B links to EGFR
        store
            .upsert_program_target_link(&ProgramTargetLink {
                program_id: prog_b.id,
                target_id: egfr.id,
                action_type: TargetActionType::Inhibitor,
                notes: String::new(),
                created_at: now,
            })
            .unwrap();

        let badges = store.list_targets_for_program(prog_a.id).unwrap();
        assert_eq!(badges.len(), 2);

        let peers = store.list_peer_programs_sharing_targets(prog_b.id).unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].0.hgnc_symbol, "EGFR");
        assert_eq!(peers[0].1.id, prog_a.id);

        // Literature upsert dedupes and preserves preclinical rigor checklist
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
        assert_eq!(after.id, saved.id);
        assert_eq!(after.cited_by_count, 12);
        assert_eq!(after.preclinical_rigor, Some(checklist.clone()));

        // DOI -> PMID identity upgrade within same scope deduplicates and preserves rigor + authors + max citations
        let mut doi_first = paper.clone();
        doi_first.id = LiteraturePaperId::new();
        doi_first.external_key = "doi:10.1038/upgrade-test".into();
        doi_first.pmid = None;
        doi_first.doi = Some("10.1038/UPGRADE-TEST".into());
        doi_first.asset_id = Some(asset_a.id());
        doi_first.program_id = None;
        doi_first.target_id = None;
        doi_first.cited_by_count = 9;
        let saved_doi = store.upsert_literature_paper(&doi_first).unwrap();
        store
            .update_literature_paper_rigor(saved_doi.id, Some(&checklist), now)
            .unwrap();

        let mut pmid_upgrade = doi_first.clone();
        pmid_upgrade.id = LiteraturePaperId::new();
        pmid_upgrade.external_key = "pmid:99887766".into();
        pmid_upgrade.pmid = Some("99887766".into());
        pmid_upgrade.authors = String::new();
        pmid_upgrade.cited_by_count = 2;
        let upgraded = store.upsert_literature_paper(&pmid_upgrade).unwrap();
        assert_eq!(upgraded.id, saved_doi.id);
        assert_eq!(upgraded.external_key, "pmid:99887766");
        assert_eq!(upgraded.authors, "Smith J");
        assert_eq!(upgraded.cited_by_count, 9);
        assert_eq!(upgraded.preclinical_rigor, Some(checklist.clone()));

        // Overlapping asset-level and program-level paper: deleting program succeeds & preserves rigor
        let mut asset_paper = paper.clone();
        asset_paper.id = LiteraturePaperId::new();
        asset_paper.program_id = None;
        asset_paper.target_id = Some(egfr.id);
        asset_paper.preclinical_rigor = None;
        let saved_asset_paper = store.upsert_literature_paper(&asset_paper).unwrap();
        assert!(saved_asset_paper.preclinical_rigor.is_none());

        assert!(store.delete_drug_program(prog_a.id).unwrap());
        let surviving = store
            .get_literature_paper(saved_asset_paper.id)
            .unwrap()
            .expect("asset-scoped paper survives");
        assert_eq!(surviving.preclinical_rigor, Some(checklist));

        // Shared paper across two target-only scopes: deleting both targets succeeds without UNIQUE error
        for tid in [egfr.id, met.id] {
            let target_only = LiteraturePaper {
                id: LiteraturePaperId::new(),
                external_key: "pmid:77777777".into(),
                asset_id: None,
                program_id: None,
                target_id: Some(tid),
                nct_id: None,
                pmid: Some("77777777".into()),
                pmcid: None,
                doi: None,
                source: PublicationSource::PubMed,
                title: "Shared target paper".into(),
                authors: "Lee K".into(),
                journal: None,
                pub_year: Some(2026),
                published_date: None,
                abstract_text: None,
                cited_by_count: 1,
                is_open_access: false,
                is_preprint: false,
                url: None,
                query_tag: None,
                preclinical_rigor: None,
                created_at: now,
                updated_at: now,
            };
            store.upsert_literature_paper(&target_only).unwrap();
        }
        assert!(store.delete_biological_target(egfr.id).unwrap());
        assert!(store.delete_biological_target(met.id).unwrap());
    }
}
