use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{Transaction, TransactionBehavior, params, params_from_iter};

use super::{
    StorageError, Store, col_bool, col_date, col_dt, col_json, col_opt_date, col_opt_dec,
    col_opt_dt, col_opt_json, col_opt_parse, col_parse, fmt_opt_date, to_json, to_opt_json,
};
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, DrugProgram,
    TrialRevision,
};
use crate::ids::{AssetId, CatalystId, ClinicalTrialId, DrugProgramId};

pub type NextCatalystRollup = (HashMap<AssetId, Catalyst>, HashMap<AssetId, usize>);

#[derive(Debug, Default, Clone)]
pub struct CatalystFilter {
    pub asset_id: Option<AssetId>,
    pub catalyst_type: Option<CatalystType>,
    pub impact: Option<CatalystImpact>,
    pub outcome: Option<CatalystOutcome>,
    pub from_date: Option<NaiveDate>,
    pub to_date: Option<NaiveDate>,
}

fn parse_drug_program_row(r: &rusqlite::Row<'_>) -> Result<DrugProgram, StorageError> {
    Ok(DrugProgram {
        id: col_parse(r, 0)?,
        asset_id: col_parse(r, 1)?,
        name: r.get(2)?,
        modality: col_parse(r, 3)?,
        mechanism_of_action: r.get(4)?,
        indication: r.get(5)?,
        stage: col_parse(r, 6)?,
        is_lead: col_bool(r, 7)?,
        partner_name: r.get(8)?,
        peak_sales_usd: col_opt_dec(r, 9)?,
        probability_of_success: col_opt_dec(r, 10)?,
        ownership_pct: col_opt_dec(r, 11)?,
        peak_sales_multiple: col_opt_dec(r, 12)?,
        source: r.get(13)?,
        external_id: r.get(14)?,
        notes: r.get(15)?,
        position: r.get(16)?,
        created_at: col_dt(r, 17)?,
        updated_at: col_dt(r, 18)?,
        therapeutic_area: col_opt_parse(r, 19)?,
    })
}

fn parse_clinical_trial_row(r: &rusqlite::Row<'_>) -> Result<ClinicalTrial, StorageError> {
    Ok(ClinicalTrial {
        id: col_parse(r, 0)?,
        asset_id: col_parse(r, 1)?,
        program_id: col_opt_parse(r, 2)?,
        nct_id: r.get(3)?,
        brief_title: r.get(4)?,
        phase: r.get(5)?,
        overall_status: r.get(6)?,
        conditions: col_json(r, 7)?,
        interventions: col_json(r, 8)?,
        enrollment: r.get(9)?,
        primary_completion_date: col_opt_date(r, 10)?,
        primary_completion_precision: col_opt_parse(r, 11)?,
        completion_date: col_opt_date(r, 12)?,
        prev_status: r.get(13)?,
        prev_primary_completion_date: col_opt_date(r, 14)?,
        protocol: col_opt_json(r, 15)?,
        endpoint_hardness_override: col_opt_parse(r, 16)?,
        source: r.get(17)?,
        external_id: r.get(18)?,
        last_synced_at: col_opt_dt(r, 19)?,
        notes: r.get(20)?,
        created_at: col_dt(r, 21)?,
        updated_at: col_dt(r, 22)?,
    })
}

fn parse_catalyst_row(r: &rusqlite::Row<'_>) -> Result<Catalyst, StorageError> {
    Ok(Catalyst {
        id: col_parse(r, 0)?,
        asset_id: col_parse(r, 1)?,
        program_id: col_opt_parse(r, 2)?,
        trial_id: col_opt_parse(r, 3)?,
        title: r.get(4)?,
        catalyst_type: col_parse(r, 5)?,
        date_precision: col_parse(r, 6)?,
        target_date: col_date(r, 7)?,
        date_label: r.get(8)?,
        impact: col_parse(r, 9)?,
        outcome: col_parse(r, 10)?,
        outcome_notes: r.get(11)?,
        source: r.get(12)?,
        external_id: r.get(13)?,
        notes: r.get(14)?,
        created_at: col_dt(r, 15)?,
        updated_at: col_dt(r, 16)?,
    })
}

fn parse_revision_row(r: &rusqlite::Row<'_>, offset: usize) -> Result<TrialRevision, StorageError> {
    Ok(TrialRevision {
        id: col_parse(r, offset)?,
        trial_id: col_parse(r, offset + 1)?,
        nct_id: r.get(offset + 2)?,
        detected_at: col_dt(r, offset + 3)?,
        summary: r.get(offset + 4)?,
        amendments: col_json(r, offset + 5)?,
    })
}

const SELECT_DRUG_PROGRAM_COLS: &str = "id, asset_id, name, modality, mechanism_of_action, \
    indication, stage, is_lead, partner_name, peak_sales_usd, probability_of_success, \
    ownership_pct, peak_sales_multiple, source, external_id, notes, position, \
    created_at, updated_at, therapeutic_area";

const SELECT_CLINICAL_TRIAL_COLS: &str = "id, asset_id, program_id, nct_id, brief_title, phase, \
    overall_status, conditions_json, interventions_json, enrollment, primary_completion_date, \
    primary_completion_precision, completion_date, prev_status, prev_primary_completion_date, \
    protocol_json, endpoint_hardness_override, source, external_id, last_synced_at, notes, \
    created_at, updated_at";

const SELECT_CATALYST_COLS: &str = "id, asset_id, program_id, trial_id, title, catalyst_type, \
    date_precision, target_date, date_label, impact, outcome, outcome_notes, source, \
    external_id, notes, created_at, updated_at";

impl Store {
    pub fn list_drug_programs(&self, asset_id: AssetId) -> Result<Vec<DrugProgram>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_DRUG_PROGRAM_COLS} FROM drug_programs WHERE asset_id = ?1 ORDER BY is_lead DESC, position ASC, created_at ASC"
        );
        self.query_all(&sql, params![asset_id.to_string()], parse_drug_program_row)
    }

    pub fn get_drug_program(&self, id: DrugProgramId) -> Result<Option<DrugProgram>, StorageError> {
        let sql = format!("SELECT {SELECT_DRUG_PROGRAM_COLS} FROM drug_programs WHERE id = ?1");
        self.query_opt(&sql, params![id.to_string()], parse_drug_program_row)
    }

    pub fn create_drug_program(&self, p: &DrugProgram) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO drug_programs (
                id, asset_id, name, modality, mechanism_of_action, indication, stage,
                is_lead, partner_name, peak_sales_usd, probability_of_success, ownership_pct,
                peak_sales_multiple, source, external_id, notes, position, created_at, updated_at, therapeutic_area
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
            params![
                p.id.to_string(), p.asset_id.to_string(), p.name, p.modality.as_str(),
                p.mechanism_of_action, p.indication, p.stage.as_str(), i64::from(p.is_lead),
                p.partner_name, p.peak_sales_usd.map(|d| d.to_string()), p.probability_of_success.map(|d| d.to_string()),
                p.ownership_pct.map(|d| d.to_string()), p.peak_sales_multiple.map(|d| d.to_string()),
                p.source, p.external_id, p.notes, p.position, p.created_at.to_rfc3339(), p.updated_at.to_rfc3339(),
                p.therapeutic_area.map(|t| t.as_str().to_string()),
            ],
        )?;
        Ok(())
    }

    pub fn update_drug_program(&self, p: &DrugProgram) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "UPDATE drug_programs
             SET name = ?2, modality = ?3, mechanism_of_action = ?4, indication = ?5,
                 stage = ?6, is_lead = ?7, partner_name = ?8, peak_sales_usd = ?9,
                 probability_of_success = ?10, ownership_pct = ?11, peak_sales_multiple = ?12,
                 notes = ?13, position = ?14, updated_at = ?15, therapeutic_area = ?16
             WHERE id = ?1",
            params![
                p.id.to_string(),
                p.name,
                p.modality.as_str(),
                p.mechanism_of_action,
                p.indication,
                p.stage.as_str(),
                i64::from(p.is_lead),
                p.partner_name,
                p.peak_sales_usd.map(|d| d.to_string()),
                p.probability_of_success.map(|d| d.to_string()),
                p.ownership_pct.map(|d| d.to_string()),
                p.peak_sales_multiple.map(|d| d.to_string()),
                p.notes,
                p.position,
                p.updated_at.to_rfc3339(),
                p.therapeutic_area.map(|t| t.as_str().to_string()),
            ],
        )? > 0)
    }

    pub fn delete_drug_program(&self, id: DrugProgramId) -> Result<bool, StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let id_str = id.to_string();
        tx.execute(
            "UPDATE research_notes SET program_id = NULL WHERE program_id = ?1",
            params![id_str],
        )?;
        tx.execute(
            "UPDATE literature_papers
                SET preclinical_rigor_json = COALESCE(
                        preclinical_rigor_json,
                        (SELECT src.preclinical_rigor_json FROM literature_papers src
                          WHERE src.program_id = ?1
                            AND LOWER(src.external_key) = LOWER(literature_papers.external_key)
                            AND COALESCE(src.asset_id, '') = COALESCE(literature_papers.asset_id, '')
                            AND COALESCE(src.target_id, '') = COALESCE(literature_papers.target_id, '')
                            AND src.preclinical_rigor_json IS NOT NULL
                          LIMIT 1)
                    )
              WHERE program_id IS NULL AND preclinical_rigor_json IS NULL
                AND EXISTS (
                    SELECT 1 FROM literature_papers src
                     WHERE src.program_id = ?1
                       AND LOWER(src.external_key) = LOWER(literature_papers.external_key)
                       AND COALESCE(src.asset_id, '') = COALESCE(literature_papers.asset_id, '')
                       AND COALESCE(src.target_id, '') = COALESCE(literature_papers.target_id, '')
                )",
            params![id_str],
        )?;
        tx.execute(
            "DELETE FROM literature_papers
              WHERE program_id = ?1
                AND EXISTS (
                    SELECT 1 FROM literature_papers dst
                     WHERE dst.program_id IS NULL
                       AND LOWER(dst.external_key) = LOWER(literature_papers.external_key)
                       AND COALESCE(dst.asset_id, '') = COALESCE(literature_papers.asset_id, '')
                       AND COALESCE(dst.target_id, '') = COALESCE(literature_papers.target_id, '')
                )",
            params![id_str],
        )?;
        let changed = tx.execute("DELETE FROM drug_programs WHERE id = ?1", params![id_str])?;
        tx.commit()?;
        Ok(changed > 0)
    }

    pub fn list_all_drug_programs_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<DrugProgram>>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_DRUG_PROGRAM_COLS} FROM drug_programs ORDER BY is_lead DESC, position ASC, created_at ASC"
        );
        self.query_grouped(&sql, [], parse_drug_program_row, |p| p.asset_id)
    }

    pub fn list_clinical_trials(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<ClinicalTrial>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_CLINICAL_TRIAL_COLS} FROM clinical_trials WHERE asset_id = ?1 ORDER BY CASE WHEN primary_completion_date IS NULL THEN 1 ELSE 0 END, primary_completion_date ASC, nct_id ASC"
        );
        self.query_all(
            &sql,
            params![asset_id.to_string()],
            parse_clinical_trial_row,
        )
    }

    pub fn get_clinical_trial(
        &self,
        id: ClinicalTrialId,
    ) -> Result<Option<ClinicalTrial>, StorageError> {
        self.query_opt(
            &format!("SELECT {SELECT_CLINICAL_TRIAL_COLS} FROM clinical_trials WHERE id = ?1"),
            params![id.to_string()],
            parse_clinical_trial_row,
        )
    }

    pub fn get_clinical_trial_by_nct(
        &self,
        asset_id: AssetId,
        nct_id: &str,
    ) -> Result<Option<ClinicalTrial>, StorageError> {
        self.query_opt(&format!("SELECT {SELECT_CLINICAL_TRIAL_COLS} FROM clinical_trials WHERE asset_id = ?1 AND nct_id = ?2"), params![asset_id.to_string(), nct_id], parse_clinical_trial_row)
    }

    pub(super) fn ensure_program_belongs_to_asset(
        &self,
        asset_id: AssetId,
        program_id: Option<DrugProgramId>,
    ) -> Result<(), StorageError> {
        if let Some(pid) = program_id
            && let Some(prog) = self.get_drug_program(pid)?
            && prog.asset_id != asset_id
        {
            return Err(StorageError::InvalidData(format!(
                "drug program {pid} belongs to a different asset"
            )));
        }
        Ok(())
    }

    pub(super) fn ensure_trial_belongs_to_asset(
        &self,
        asset_id: AssetId,
        trial_id: Option<ClinicalTrialId>,
    ) -> Result<(), StorageError> {
        if let Some(tid) = trial_id
            && let Some(trial) = self.get_clinical_trial(tid)?
            && trial.asset_id != asset_id
        {
            return Err(StorageError::InvalidData(format!(
                "clinical trial {tid} belongs to a different asset"
            )));
        }
        Ok(())
    }

    pub fn create_clinical_trial(&self, t: &ClinicalTrial) -> Result<(), StorageError> {
        self.ensure_program_belongs_to_asset(t.asset_id, t.program_id)?;
        let (cond_json, int_json, proto_json) = (
            to_json(&t.conditions)?,
            to_json(&t.interventions)?,
            to_opt_json(t.protocol.as_ref())?,
        );
        self.conn.execute(
            "INSERT INTO clinical_trials (
                id, asset_id, program_id, nct_id, brief_title, phase, overall_status,
                conditions_json, interventions_json, enrollment, primary_completion_date,
                primary_completion_precision, completion_date, prev_status,
                prev_primary_completion_date, protocol_json, endpoint_hardness_override,
                source, external_id, last_synced_at, notes, created_at, updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
            params![
                t.id.to_string(), t.asset_id.to_string(), t.program_id.map(|id| id.to_string()), t.nct_id,
                t.brief_title, t.phase, t.overall_status, cond_json, int_json, t.enrollment,
                fmt_opt_date(t.primary_completion_date), t.primary_completion_precision.map(|p| p.as_str().to_string()),
                fmt_opt_date(t.completion_date), t.prev_status, fmt_opt_date(t.prev_primary_completion_date),
                proto_json, t.endpoint_hardness_override.map(|e| e.as_str().to_string()), t.source, t.external_id,
                t.last_synced_at.map(|d| d.to_rfc3339()), t.notes, t.created_at.to_rfc3339(), t.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_clinical_trial(&self, t: &ClinicalTrial) -> Result<bool, StorageError> {
        self.ensure_program_belongs_to_asset(t.asset_id, t.program_id)?;
        let (cond_json, int_json, proto_json) = (
            to_json(&t.conditions)?,
            to_json(&t.interventions)?,
            to_opt_json(t.protocol.as_ref())?,
        );
        let tx = self.conn.unchecked_transaction()?;
        let (trial_id_str, prog_id_str) = (t.id.to_string(), t.program_id.map(|id| id.to_string()));
        let changed = tx.execute(
            "UPDATE clinical_trials
             SET program_id = ?2, brief_title = ?3, phase = ?4, overall_status = ?5,
                 conditions_json = ?6, interventions_json = ?7, enrollment = ?8,
                 primary_completion_date = ?9, primary_completion_precision = ?10,
                 completion_date = ?11, prev_status = ?12, prev_primary_completion_date = ?13,
                 protocol_json = ?14, endpoint_hardness_override = ?15,
                 last_synced_at = ?16, notes = ?17, updated_at = ?18
             WHERE id = ?1",
            params![
                trial_id_str,
                prog_id_str,
                t.brief_title,
                t.phase,
                t.overall_status,
                cond_json,
                int_json,
                t.enrollment,
                fmt_opt_date(t.primary_completion_date),
                t.primary_completion_precision
                    .map(|p| p.as_str().to_string()),
                fmt_opt_date(t.completion_date),
                t.prev_status,
                fmt_opt_date(t.prev_primary_completion_date),
                proto_json,
                t.endpoint_hardness_override.map(|e| e.as_str().to_string()),
                t.last_synced_at.map(|d| d.to_rfc3339()),
                t.notes,
                t.updated_at.to_rfc3339(),
            ],
        )?;
        if changed > 0 {
            tx.execute(
                "UPDATE trial_readouts SET program_id = ?2 WHERE trial_id = ?1",
                params![trial_id_str, prog_id_str],
            )?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    pub fn update_clinical_trials_batch(
        &self,
        trials: &[ClinicalTrial],
    ) -> Result<HashSet<ClinicalTrialId>, StorageError> {
        if trials.is_empty() {
            return Ok(HashSet::new());
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut updated_ids = HashSet::with_capacity(trials.len());
        {
            let mut stmt = tx.prepare(
                "UPDATE clinical_trials
                 SET brief_title = ?2, phase = ?3, overall_status = ?4, conditions_json = ?5, interventions_json = ?6,
                     enrollment = ?7, primary_completion_date = ?8, primary_completion_precision = ?9,
                     completion_date = ?10, prev_status = ?11, prev_primary_completion_date = ?12,
                     protocol_json = ?13, last_synced_at = ?14, updated_at = ?15
                 WHERE id = ?1",
            )?;
            for t in trials {
                let (cond_json, int_json, proto_json) = (
                    to_json(&t.conditions)?,
                    to_json(&t.interventions)?,
                    to_opt_json(t.protocol.as_ref())?,
                );
                let n = stmt.execute(params![
                    t.id.to_string(),
                    t.brief_title,
                    t.phase,
                    t.overall_status,
                    cond_json,
                    int_json,
                    t.enrollment,
                    fmt_opt_date(t.primary_completion_date),
                    t.primary_completion_precision
                        .map(|p| p.as_str().to_string()),
                    fmt_opt_date(t.completion_date),
                    t.prev_status,
                    fmt_opt_date(t.prev_primary_completion_date),
                    proto_json,
                    t.last_synced_at.map(|d| d.to_rfc3339()),
                    t.updated_at.to_rfc3339(),
                ])?;
                if n > 0 {
                    updated_ids.insert(t.id);
                }
            }
        }
        tx.commit()?;
        Ok(updated_ids)
    }

    pub fn list_all_clinical_trials_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<ClinicalTrial>>, StorageError> {
        let sql =
            format!("SELECT {SELECT_CLINICAL_TRIAL_COLS} FROM clinical_trials ORDER BY nct_id ASC");
        self.query_grouped(&sql, [], parse_clinical_trial_row, |t| t.asset_id)
    }

    pub fn insert_trial_revisions(&self, revisions: &[TrialRevision]) -> Result<(), StorageError> {
        if revisions.is_empty() {
            return Ok(());
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO clinical_trial_revisions (id, trial_id, nct_id, detected_at, summary, amendments_json) VALUES (?1,?2,?3,?4,?5,?6)",
            )?;
            for rev in revisions {
                stmt.execute(params![
                    rev.id.to_string(),
                    rev.trial_id.to_string(),
                    rev.nct_id,
                    rev.detected_at.to_rfc3339(),
                    rev.summary,
                    to_json(&rev.amendments)?
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_trial_revisions(
        &self,
        trial_id: ClinicalTrialId,
        limit: usize,
    ) -> Result<Vec<TrialRevision>, StorageError> {
        let lim = if limit == 0 { 50 } else { limit.min(200) } as i64;
        self.query_all(
            "SELECT id, trial_id, nct_id, detected_at, summary, amendments_json
             FROM clinical_trial_revisions WHERE trial_id = ?1 ORDER BY detected_at DESC, id DESC LIMIT ?2",
            params![trial_id.to_string(), lim],
            |r| parse_revision_row(r, 0),
        )
    }

    pub fn list_trial_revisions_for_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<TrialRevision>, StorageError> {
        self.query_all(
            "SELECT r.id, r.trial_id, r.nct_id, r.detected_at, r.summary, r.amendments_json
             FROM clinical_trial_revisions r INNER JOIN clinical_trials t ON t.id = r.trial_id
             WHERE t.asset_id = ?1 ORDER BY r.detected_at DESC, r.id DESC",
            params![asset_id.to_string()],
            |r| parse_revision_row(r, 0),
        )
    }

    pub fn list_all_trial_revisions_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<TrialRevision>>, StorageError> {
        let rows = self.query_all(
            "SELECT t.asset_id, r.id, r.trial_id, r.nct_id, r.detected_at, r.summary, r.amendments_json
             FROM clinical_trial_revisions r INNER JOIN clinical_trials t ON t.id = r.trial_id
             ORDER BY r.detected_at DESC, r.id DESC",
            [],
            |r| Ok((col_parse::<AssetId>(r, 0)?, parse_revision_row(r, 1)?)),
        )?;
        let mut map: HashMap<AssetId, Vec<TrialRevision>> = HashMap::new();
        for (aid, rev) in rows {
            map.entry(aid).or_default().push(rev);
        }
        Ok(map)
    }

    pub fn count_trial_revisions_by_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<ClinicalTrialId, usize>, StorageError> {
        let rows = self.query_all(
            "SELECT r.trial_id, COUNT(*) FROM clinical_trial_revisions r INNER JOIN clinical_trials t ON t.id = r.trial_id
             WHERE t.asset_id = ?1 GROUP BY r.trial_id",
            params![asset_id.to_string()],
            |r| Ok((col_parse::<ClinicalTrialId>(r, 0)?, r.get::<_, i64>(1)?.max(0) as usize)),
        )?;
        Ok(rows.into_iter().collect())
    }

    pub fn list_all_trial_ncts(&self) -> Result<HashMap<ClinicalTrialId, String>, StorageError> {
        let rows = self.query_all("SELECT id, nct_id FROM clinical_trials", [], |r| {
            Ok((col_parse::<ClinicalTrialId>(r, 0)?, r.get::<_, String>(1)?))
        })?;
        Ok(rows.into_iter().collect())
    }

    pub fn list_trial_ncts_by_asset(&self) -> Result<HashMap<AssetId, Vec<String>>, StorageError> {
        let rows = self.query_all(
            "SELECT asset_id, nct_id FROM clinical_trials ORDER BY nct_id ASC",
            [],
            |r| Ok((col_parse::<AssetId>(r, 0)?, r.get::<_, String>(1)?)),
        )?;
        let mut map: HashMap<AssetId, Vec<String>> = HashMap::new();
        for (aid, nct) in rows {
            map.entry(aid).or_default().push(nct);
        }
        Ok(map)
    }

    pub fn delete_clinical_trial(&self, id: ClinicalTrialId) -> Result<bool, StorageError> {
        self.delete_by_key("clinical_trials", "id", &id.to_string())
    }

    pub fn count_clinical_trials_by_asset(&self) -> Result<HashMap<AssetId, usize>, StorageError> {
        let rows = self.query_all(
            "SELECT asset_id, COUNT(*) FROM clinical_trials GROUP BY asset_id",
            [],
            |r| {
                Ok((
                    col_parse::<AssetId>(r, 0)?,
                    r.get::<_, i64>(1)?.max(0) as usize,
                ))
            },
        )?;
        Ok(rows.into_iter().collect())
    }

    pub fn list_asset_catalysts(&self, asset_id: AssetId) -> Result<Vec<Catalyst>, StorageError> {
        self.list_catalysts(&CatalystFilter {
            asset_id: Some(asset_id),
            ..Default::default()
        })
    }

    pub fn list_catalysts(&self, filter: &CatalystFilter) -> Result<Vec<Catalyst>, StorageError> {
        let mut sql = format!("SELECT {SELECT_CATALYST_COLS} FROM catalysts WHERE 1=1");
        let mut vals: Vec<String> = Vec::new();
        if let Some(v) = filter.asset_id {
            vals.push(v.to_string());
            sql.push_str(&format!(" AND asset_id = ?{}", vals.len()));
        }
        if let Some(v) = filter.catalyst_type {
            vals.push(v.as_str().into());
            sql.push_str(&format!(" AND catalyst_type = ?{}", vals.len()));
        }
        if let Some(v) = filter.impact {
            vals.push(v.as_str().into());
            sql.push_str(&format!(" AND impact = ?{}", vals.len()));
        }
        if let Some(v) = filter.outcome {
            vals.push(v.as_str().into());
            sql.push_str(&format!(" AND outcome = ?{}", vals.len()));
        }
        if let Some(v) = filter.from_date {
            vals.push(v.format("%Y-%m-%d").to_string());
            sql.push_str(&format!(" AND target_date >= ?{}", vals.len()));
        }
        if let Some(v) = filter.to_date {
            vals.push(v.format("%Y-%m-%d").to_string());
            sql.push_str(&format!(" AND target_date <= ?{}", vals.len()));
        }
        sql.push_str(" ORDER BY target_date ASC, created_at ASC");
        self.query_all(&sql, params_from_iter(vals.iter()), parse_catalyst_row)
    }

    pub fn get_catalyst(&self, id: CatalystId) -> Result<Option<Catalyst>, StorageError> {
        self.query_opt(
            &format!("SELECT {SELECT_CATALYST_COLS} FROM catalysts WHERE id = ?1"),
            params![id.to_string()],
            parse_catalyst_row,
        )
    }

    pub fn create_catalyst(&self, c: &Catalyst) -> Result<(), StorageError> {
        self.ensure_program_belongs_to_asset(c.asset_id, c.program_id)?;
        self.ensure_trial_belongs_to_asset(c.asset_id, c.trial_id)?;
        self.conn.execute(
            "INSERT INTO catalysts (id, asset_id, program_id, trial_id, title, catalyst_type, date_precision,
                target_date, date_label, impact, outcome, outcome_notes, source, external_id, notes, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![
                c.id.to_string(), c.asset_id.to_string(), c.program_id.map(|id| id.to_string()),
                c.trial_id.map(|id| id.to_string()), c.title, c.catalyst_type.as_str(), c.date_precision.as_str(),
                c.target_date.format("%Y-%m-%d").to_string(), c.date_label, c.impact.as_str(), c.outcome.as_str(),
                c.outcome_notes, c.source, c.external_id, c.notes, c.created_at.to_rfc3339(), c.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_catalyst(&self, c: &Catalyst) -> Result<bool, StorageError> {
        self.ensure_program_belongs_to_asset(c.asset_id, c.program_id)?;
        self.ensure_trial_belongs_to_asset(c.asset_id, c.trial_id)?;
        Ok(self.conn.execute(
            "UPDATE catalysts
             SET program_id = ?2, trial_id = ?3, title = ?4, catalyst_type = ?5,
                 date_precision = ?6, target_date = ?7, date_label = ?8, impact = ?9,
                 outcome = ?10, outcome_notes = ?11, notes = ?12, updated_at = ?13
             WHERE id = ?1",
            params![
                c.id.to_string(),
                c.program_id.map(|id| id.to_string()),
                c.trial_id.map(|id| id.to_string()),
                c.title,
                c.catalyst_type.as_str(),
                c.date_precision.as_str(),
                c.target_date.format("%Y-%m-%d").to_string(),
                c.date_label,
                c.impact.as_str(),
                c.outcome.as_str(),
                c.outcome_notes,
                c.notes,
                c.updated_at.to_rfc3339(),
            ],
        )? > 0)
    }

    pub fn delete_catalyst(&self, id: CatalystId) -> Result<bool, StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let id_str = id.to_string();
        tx.execute(
            "UPDATE research_notes SET catalyst_id = NULL WHERE catalyst_id = ?1",
            params![id_str],
        )?;
        let changed = tx.execute("DELETE FROM catalysts WHERE id = ?1", params![id_str])?;
        tx.commit()?;
        Ok(changed > 0)
    }

    pub fn list_next_upcoming_catalysts_by_asset(
        &self,
        today: NaiveDate,
    ) -> Result<NextCatalystRollup, StorageError> {
        let sql = format!(
            "SELECT {SELECT_CATALYST_COLS} FROM catalysts WHERE outcome = 'upcoming' ORDER BY target_date ASC, created_at ASC"
        );
        let rows = self.query_all(&sql, [], parse_catalyst_row)?;
        let (mut next_future, mut fallback_overdue, mut overdue_counts) =
            (HashMap::new(), HashMap::new(), HashMap::new());
        for c in rows {
            if c.target_date >= today {
                next_future.entry(c.asset_id).or_insert(c);
            } else {
                *overdue_counts.entry(c.asset_id).or_insert(0) += 1;
                fallback_overdue.insert(c.asset_id, c);
            }
        }
        for (aid, overdue) in fallback_overdue {
            next_future.entry(aid).or_insert(overdue);
        }
        Ok((next_future, overdue_counts))
    }
}
