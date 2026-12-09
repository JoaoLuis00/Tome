//! SQLite persistence for Phase 6C drug programs, ClinicalTrials.gov tracked trials,
//! and exact/fuzzy catalysts.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter};

use super::{StorageError, Store, invalid, parse_optional_decimal};
use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, DatePrecision,
    DrugModality, DrugProgram, EndpointHardness, ProgramStage, TrialAmendment,
    TrialProtocolDetails, TrialRevision,
};
use crate::ids::{AssetId, CatalystId, ClinicalTrialId, DrugProgramId, TrialRevisionId};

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

fn parse_dt(raw: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|d| d.with_timezone(&Utc))
        .map_err(invalid)
}

fn parse_opt_dt(raw: Option<String>) -> Result<Option<DateTime<Utc>>, StorageError> {
    raw.map(|s| parse_dt(&s)).transpose()
}

fn parse_date(raw: &str) -> Result<NaiveDate, StorageError> {
    NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(invalid)
}

fn parse_opt_date(raw: Option<String>) -> Result<Option<NaiveDate>, StorageError> {
    raw.map(|s| parse_date(&s)).transpose()
}

fn parse_string_vec(raw: &str) -> Result<Vec<String>, StorageError> {
    serde_json::from_str::<Vec<String>>(raw).map_err(invalid)
}

fn parse_drug_program_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<DrugProgram, StorageError>> {
    let id_str: String = row.get(0)?;
    let asset_id_str: String = row.get(1)?;
    let name: String = row.get(2)?;
    let modality_str: String = row.get(3)?;
    let mechanism_of_action: String = row.get(4)?;
    let indication: String = row.get(5)?;
    let stage_str: String = row.get(6)?;
    let is_lead_int: i64 = row.get(7)?;
    let partner_name: Option<String> = row.get(8)?;
    let peak_sales_str: Option<String> = row.get(9)?;
    let pos_str: Option<String> = row.get(10)?;
    let ownership_str: Option<String> = row.get(11)?;
    let multiple_str: Option<String> = row.get(12)?;
    let source: String = row.get(13)?;
    let external_id: Option<String> = row.get(14)?;
    let notes: String = row.get(15)?;
    let position: i64 = row.get(16)?;
    let created_str: String = row.get(17)?;
    let updated_str: String = row.get(18)?;
    let ta_str: Option<String> = row.get(19)?;

    Ok((|| {
        let therapeutic_area = ta_str
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| TherapeuticArea::from_str(s).map_err(invalid))
            .transpose()?;
        Ok(DrugProgram {
            id: DrugProgramId::from_str(&id_str).map_err(invalid)?,
            asset_id: AssetId::from_str(&asset_id_str).map_err(invalid)?,
            name,
            modality: DrugModality::from_str(&modality_str).map_err(invalid)?,
            mechanism_of_action,
            indication,
            therapeutic_area,
            stage: ProgramStage::from_str(&stage_str).map_err(invalid)?,
            is_lead: is_lead_int != 0,
            partner_name,
            peak_sales_usd: parse_optional_decimal(peak_sales_str)?,
            probability_of_success: parse_optional_decimal(pos_str)?,
            ownership_pct: parse_optional_decimal(ownership_str)?,
            peak_sales_multiple: parse_optional_decimal(multiple_str)?,
            source,
            external_id,
            notes,
            position,
            created_at: parse_dt(&created_str)?,
            updated_at: parse_dt(&updated_str)?,
        })
    })())
}

fn parse_clinical_trial_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<ClinicalTrial, StorageError>> {
    let id_str: String = row.get(0)?;
    let asset_id_str: String = row.get(1)?;
    let program_id_str: Option<String> = row.get(2)?;
    let nct_id: String = row.get(3)?;
    let brief_title: String = row.get(4)?;
    let phase: String = row.get(5)?;
    let overall_status: String = row.get(6)?;
    let conditions_json: String = row.get(7)?;
    let interventions_json: String = row.get(8)?;
    let enrollment: Option<i64> = row.get(9)?;
    let pcd_str: Option<String> = row.get(10)?;
    let pcd_prec_str: Option<String> = row.get(11)?;
    let cd_str: Option<String> = row.get(12)?;
    let prev_status: Option<String> = row.get(13)?;
    let prev_pcd_str: Option<String> = row.get(14)?;
    let protocol_json: Option<String> = row.get(15)?;
    let endpoint_override_str: Option<String> = row.get(16)?;
    let source: String = row.get(17)?;
    let external_id: Option<String> = row.get(18)?;
    let last_synced_str: Option<String> = row.get(19)?;
    let notes: String = row.get(20)?;
    let created_str: String = row.get(21)?;
    let updated_str: String = row.get(22)?;

    Ok((|| {
        let protocol = protocol_json
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| serde_json::from_str::<TrialProtocolDetails>(s).map_err(invalid))
            .transpose()?;
        let endpoint_hardness_override = endpoint_override_str
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| EndpointHardness::from_str(s).map_err(invalid))
            .transpose()?;
        Ok(ClinicalTrial {
            id: ClinicalTrialId::from_str(&id_str).map_err(invalid)?,
            asset_id: AssetId::from_str(&asset_id_str).map_err(invalid)?,
            program_id: program_id_str
                .map(|s| DrugProgramId::from_str(&s).map_err(invalid))
                .transpose()?,
            nct_id,
            brief_title,
            phase,
            overall_status,
            conditions: parse_string_vec(&conditions_json)?,
            interventions: parse_string_vec(&interventions_json)?,
            enrollment,
            primary_completion_date: parse_opt_date(pcd_str)?,
            primary_completion_precision: pcd_prec_str
                .map(|s| DatePrecision::from_str(&s).map_err(invalid))
                .transpose()?,
            completion_date: parse_opt_date(cd_str)?,
            prev_status,
            prev_primary_completion_date: parse_opt_date(prev_pcd_str)?,
            protocol,
            endpoint_hardness_override,
            source,
            external_id,
            last_synced_at: parse_opt_dt(last_synced_str)?,
            notes,
            created_at: parse_dt(&created_str)?,
            updated_at: parse_dt(&updated_str)?,
        })
    })())
}

fn parse_catalyst_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<Catalyst, StorageError>> {
    let id_str: String = row.get(0)?;
    let asset_id_str: String = row.get(1)?;
    let program_id_str: Option<String> = row.get(2)?;
    let trial_id_str: Option<String> = row.get(3)?;
    let title: String = row.get(4)?;
    let cat_type_str: String = row.get(5)?;
    let prec_str: String = row.get(6)?;
    let target_date_str: String = row.get(7)?;
    let date_label: String = row.get(8)?;
    let impact_str: String = row.get(9)?;
    let outcome_str: String = row.get(10)?;
    let outcome_notes: String = row.get(11)?;
    let source: String = row.get(12)?;
    let external_id: Option<String> = row.get(13)?;
    let notes: String = row.get(14)?;
    let created_str: String = row.get(15)?;
    let updated_str: String = row.get(16)?;

    Ok((|| {
        Ok(Catalyst {
            id: CatalystId::from_str(&id_str).map_err(invalid)?,
            asset_id: AssetId::from_str(&asset_id_str).map_err(invalid)?,
            program_id: program_id_str
                .map(|s| DrugProgramId::from_str(&s).map_err(invalid))
                .transpose()?,
            trial_id: trial_id_str
                .map(|s| ClinicalTrialId::from_str(&s).map_err(invalid))
                .transpose()?,
            title,
            catalyst_type: CatalystType::from_str(&cat_type_str).map_err(invalid)?,
            date_precision: DatePrecision::from_str(&prec_str).map_err(invalid)?,
            target_date: parse_date(&target_date_str)?,
            date_label,
            impact: CatalystImpact::from_str(&impact_str).map_err(invalid)?,
            outcome: CatalystOutcome::from_str(&outcome_str).map_err(invalid)?,
            outcome_notes,
            source,
            external_id,
            notes,
            created_at: parse_dt(&created_str)?,
            updated_at: parse_dt(&updated_str)?,
        })
    })())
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
    // -----------------------------------------------------------------------
    // Drug Programs
    // -----------------------------------------------------------------------

    pub fn list_drug_programs(&self, asset_id: AssetId) -> Result<Vec<DrugProgram>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_DRUG_PROGRAM_COLS} FROM drug_programs \
             WHERE asset_id = ?1 \
             ORDER BY is_lead DESC, position ASC, created_at ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![asset_id.to_string()], parse_drug_program_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn get_drug_program(&self, id: DrugProgramId) -> Result<Option<DrugProgram>, StorageError> {
        let sql = format!("SELECT {SELECT_DRUG_PROGRAM_COLS} FROM drug_programs WHERE id = ?1");
        self.conn
            .query_row(&sql, params![id.to_string()], parse_drug_program_row)
            .optional()?
            .transpose()
    }

    pub fn create_drug_program(&self, p: &DrugProgram) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO drug_programs (
                id, asset_id, name, modality, mechanism_of_action, indication, stage,
                is_lead, partner_name, peak_sales_usd, probability_of_success, ownership_pct,
                peak_sales_multiple, source, external_id, notes, position, created_at, updated_at,
                therapeutic_area
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20
             )",
            params![
                p.id.to_string(),
                p.asset_id.to_string(),
                p.name,
                p.modality.as_str(),
                p.mechanism_of_action,
                p.indication,
                p.stage.as_str(),
                if p.is_lead { 1i64 } else { 0i64 },
                p.partner_name,
                p.peak_sales_usd.map(|d| d.to_string()),
                p.probability_of_success.map(|d| d.to_string()),
                p.ownership_pct.map(|d| d.to_string()),
                p.peak_sales_multiple.map(|d| d.to_string()),
                p.source,
                p.external_id,
                p.notes,
                p.position,
                p.created_at.to_rfc3339(),
                p.updated_at.to_rfc3339(),
                p.therapeutic_area.map(|t| t.as_str().to_string()),
            ],
        )?;
        Ok(())
    }

    pub fn update_drug_program(&self, p: &DrugProgram) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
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
                if p.is_lead { 1i64 } else { 0i64 },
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
        )?;
        Ok(changed > 0)
    }

    pub fn delete_drug_program(&self, id: DrugProgramId) -> Result<bool, StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let id_str = id.to_string();
        tx.execute(
            "UPDATE research_notes SET program_id = NULL WHERE program_id = ?1",
            params![id_str],
        )?;
        // Before ON DELETE SET NULL clears literature_papers.program_id, merge rigor checklists
        // and remove rows that would collide with an existing program_id IS NULL row.
        tx.execute(
            "UPDATE literature_papers
                SET preclinical_rigor_json = COALESCE(
                        preclinical_rigor_json,
                        (SELECT src.preclinical_rigor_json
                           FROM literature_papers src
                          WHERE src.program_id = ?1
                            AND LOWER(src.external_key) = LOWER(literature_papers.external_key)
                            AND COALESCE(src.asset_id, '') = COALESCE(literature_papers.asset_id, '')
                            AND COALESCE(src.target_id, '') = COALESCE(literature_papers.target_id, '')
                            AND src.preclinical_rigor_json IS NOT NULL
                          LIMIT 1)
                    )
              WHERE program_id IS NULL
                AND preclinical_rigor_json IS NULL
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
            "SELECT {SELECT_DRUG_PROGRAM_COLS} FROM drug_programs \
             ORDER BY is_lead DESC, position ASC, created_at ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], parse_drug_program_row)?;
        let mut grouped: HashMap<AssetId, Vec<DrugProgram>> = HashMap::new();
        for row in rows {
            let p = row??;
            grouped.entry(p.asset_id).or_default().push(p);
        }
        Ok(grouped)
    }

    // -----------------------------------------------------------------------
    // Clinical Trials
    // -----------------------------------------------------------------------

    pub fn list_clinical_trials(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<ClinicalTrial>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_CLINICAL_TRIAL_COLS} FROM clinical_trials \
             WHERE asset_id = ?1 \
             ORDER BY CASE WHEN primary_completion_date IS NULL THEN 1 ELSE 0 END, \
                      primary_completion_date ASC, nct_id ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![asset_id.to_string()], parse_clinical_trial_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn get_clinical_trial(
        &self,
        id: ClinicalTrialId,
    ) -> Result<Option<ClinicalTrial>, StorageError> {
        let sql = format!("SELECT {SELECT_CLINICAL_TRIAL_COLS} FROM clinical_trials WHERE id = ?1");
        self.conn
            .query_row(&sql, params![id.to_string()], parse_clinical_trial_row)
            .optional()?
            .transpose()
    }

    pub fn get_clinical_trial_by_nct(
        &self,
        asset_id: AssetId,
        nct_id: &str,
    ) -> Result<Option<ClinicalTrial>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_CLINICAL_TRIAL_COLS} FROM clinical_trials \
             WHERE asset_id = ?1 AND nct_id = ?2"
        );
        self.conn
            .query_row(
                &sql,
                params![asset_id.to_string(), nct_id],
                parse_clinical_trial_row,
            )
            .optional()?
            .transpose()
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
        let cond_json = serde_json::to_string(&t.conditions).map_err(invalid)?;
        let int_json = serde_json::to_string(&t.interventions).map_err(invalid)?;
        let proto_json = t
            .protocol
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO clinical_trials (
                id, asset_id, program_id, nct_id, brief_title, phase, overall_status,
                conditions_json, interventions_json, enrollment, primary_completion_date,
                primary_completion_precision, completion_date, prev_status,
                prev_primary_completion_date, protocol_json, endpoint_hardness_override,
                source, external_id, last_synced_at, notes, created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11,
                ?12, ?13, ?14,
                ?15, ?16, ?17,
                ?18, ?19, ?20, ?21, ?22, ?23
             )",
            params![
                t.id.to_string(),
                t.asset_id.to_string(),
                t.program_id.map(|id| id.to_string()),
                t.nct_id,
                t.brief_title,
                t.phase,
                t.overall_status,
                cond_json,
                int_json,
                t.enrollment,
                t.primary_completion_date
                    .map(|d| d.format("%Y-%m-%d").to_string()),
                t.primary_completion_precision
                    .map(|p| p.as_str().to_string()),
                t.completion_date.map(|d| d.format("%Y-%m-%d").to_string()),
                t.prev_status,
                t.prev_primary_completion_date
                    .map(|d| d.format("%Y-%m-%d").to_string()),
                proto_json,
                t.endpoint_hardness_override.map(|e| e.as_str().to_string()),
                t.source,
                t.external_id,
                t.last_synced_at.map(|d| d.to_rfc3339()),
                t.notes,
                t.created_at.to_rfc3339(),
                t.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_clinical_trial(&self, t: &ClinicalTrial) -> Result<bool, StorageError> {
        self.ensure_program_belongs_to_asset(t.asset_id, t.program_id)?;
        let cond_json = serde_json::to_string(&t.conditions).map_err(invalid)?;
        let int_json = serde_json::to_string(&t.interventions).map_err(invalid)?;
        let proto_json = t
            .protocol
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(invalid)?;
        let tx = self.conn.unchecked_transaction()?;
        let trial_id_str = t.id.to_string();
        let prog_id_str = t.program_id.map(|id| id.to_string());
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
                t.primary_completion_date
                    .map(|d| d.format("%Y-%m-%d").to_string()),
                t.primary_completion_precision
                    .map(|p| p.as_str().to_string()),
                t.completion_date.map(|d| d.format("%Y-%m-%d").to_string()),
                t.prev_status,
                t.prev_primary_completion_date
                    .map(|d| d.format("%Y-%m-%d").to_string()),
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

    /// Batch-updates provider-managed clinical trial metadata after a ClinicalTrials.gov sync,
    /// intentionally leaving user-managed `program_id`, `notes`, and `endpoint_hardness_override`
    /// untouched to prevent TOCTOU overwrites or FK conflicts from concurrent edits.
    /// Returns the IDs of surviving rows updated.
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
                 SET brief_title = ?2, phase = ?3, overall_status = ?4,
                     conditions_json = ?5, interventions_json = ?6, enrollment = ?7,
                     primary_completion_date = ?8, primary_completion_precision = ?9,
                     completion_date = ?10, prev_status = ?11, prev_primary_completion_date = ?12,
                     protocol_json = ?13, last_synced_at = ?14, updated_at = ?15
                 WHERE id = ?1",
            )?;
            for t in trials {
                let cond_json = serde_json::to_string(&t.conditions).map_err(invalid)?;
                let int_json = serde_json::to_string(&t.interventions).map_err(invalid)?;
                let proto_json = t
                    .protocol
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(invalid)?;
                let n = stmt.execute(params![
                    t.id.to_string(),
                    t.brief_title,
                    t.phase,
                    t.overall_status,
                    cond_json,
                    int_json,
                    t.enrollment,
                    t.primary_completion_date
                        .map(|d| d.format("%Y-%m-%d").to_string()),
                    t.primary_completion_precision
                        .map(|p| p.as_str().to_string()),
                    t.completion_date.map(|d| d.format("%Y-%m-%d").to_string()),
                    t.prev_status,
                    t.prev_primary_completion_date
                        .map(|d| d.format("%Y-%m-%d").to_string()),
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

    /// Bulk-loads all clinical trials grouped by `asset_id` for zero-N+1 matrix rigor rollups.
    pub fn list_all_clinical_trials_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<ClinicalTrial>>, StorageError> {
        let sql =
            format!("SELECT {SELECT_CLINICAL_TRIAL_COLS} FROM clinical_trials ORDER BY nct_id ASC");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], parse_clinical_trial_row)?;
        let mut map: HashMap<AssetId, Vec<ClinicalTrial>> = HashMap::new();
        for row in rows {
            let trial = row??;
            map.entry(trial.asset_id).or_default().push(trial);
        }
        Ok(map)
    }

    pub fn insert_trial_revisions(&self, revisions: &[TrialRevision]) -> Result<(), StorageError> {
        if revisions.is_empty() {
            return Ok(());
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO clinical_trial_revisions (
                    id, trial_id, nct_id, detected_at, summary, amendments_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for rev in revisions {
                let amendments_json = serde_json::to_string(&rev.amendments).map_err(invalid)?;
                stmt.execute(params![
                    rev.id.to_string(),
                    rev.trial_id.to_string(),
                    rev.nct_id,
                    rev.detected_at.to_rfc3339(),
                    rev.summary,
                    amendments_json,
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
        let mut stmt = self.conn.prepare(
            "SELECT id, trial_id, nct_id, detected_at, summary, amendments_json
             FROM clinical_trial_revisions
             WHERE trial_id = ?1
             ORDER BY detected_at DESC, id DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![trial_id.to_string(), lim], |row| {
            let id_s: String = row.get(0)?;
            let tid_s: String = row.get(1)?;
            let nct_id: String = row.get(2)?;
            let dt_s: String = row.get(3)?;
            let summary: String = row.get(4)?;
            let amends_s: String = row.get(5)?;
            Ok((id_s, tid_s, nct_id, dt_s, summary, amends_s))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id_s, tid_s, nct_id, dt_s, summary, amends_s) = row?;
            out.push(TrialRevision {
                id: TrialRevisionId::from_str(&id_s).map_err(invalid)?,
                trial_id: ClinicalTrialId::from_str(&tid_s).map_err(invalid)?,
                nct_id,
                detected_at: parse_dt(&dt_s)?,
                summary,
                amendments: serde_json::from_str::<Vec<TrialAmendment>>(&amends_s)
                    .map_err(invalid)?,
            });
        }
        Ok(out)
    }

    pub fn list_trial_revisions_for_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<TrialRevision>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT r.id, r.trial_id, r.nct_id, r.detected_at, r.summary, r.amendments_json
             FROM clinical_trial_revisions r
             INNER JOIN clinical_trials t ON t.id = r.trial_id
             WHERE t.asset_id = ?1
             ORDER BY r.detected_at DESC, r.id DESC",
        )?;
        let rows = stmt.query_map(params![asset_id.to_string()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id_s, tid_s, nct_id, dt_s, summary, amends_s) = row?;
            out.push(TrialRevision {
                id: TrialRevisionId::from_str(&id_s).map_err(invalid)?,
                trial_id: ClinicalTrialId::from_str(&tid_s).map_err(invalid)?,
                nct_id,
                detected_at: parse_dt(&dt_s)?,
                summary,
                amendments: serde_json::from_str::<Vec<TrialAmendment>>(&amends_s)
                    .map_err(invalid)?,
            });
        }
        Ok(out)
    }

    pub fn list_all_trial_revisions_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<TrialRevision>>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.asset_id, r.id, r.trial_id, r.nct_id, r.detected_at, r.summary, r.amendments_json
             FROM clinical_trial_revisions r
             INNER JOIN clinical_trials t ON t.id = r.trial_id
             ORDER BY r.detected_at DESC, r.id DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?;
        let mut map: HashMap<AssetId, Vec<TrialRevision>> = HashMap::new();
        for row in rows {
            let (aid_s, id_s, tid_s, nct_id, dt_s, summary, amends_s) = row?;
            let aid = AssetId::from_str(&aid_s).map_err(invalid)?;
            map.entry(aid).or_default().push(TrialRevision {
                id: TrialRevisionId::from_str(&id_s).map_err(invalid)?,
                trial_id: ClinicalTrialId::from_str(&tid_s).map_err(invalid)?,
                nct_id,
                detected_at: parse_dt(&dt_s)?,
                summary,
                amendments: serde_json::from_str::<Vec<TrialAmendment>>(&amends_s)
                    .map_err(invalid)?,
            });
        }
        Ok(map)
    }

    pub fn count_trial_revisions_by_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<ClinicalTrialId, usize>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT r.trial_id, COUNT(*)
             FROM clinical_trial_revisions r
             INNER JOIN clinical_trials t ON t.id = r.trial_id
             WHERE t.asset_id = ?1
             GROUP BY r.trial_id",
        )?;
        let rows = stmt.query_map(params![asset_id.to_string()], |row| {
            let tid_s: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((tid_s, count))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (tid_s, count) = row?;
            let id = ClinicalTrialId::from_str(&tid_s).map_err(invalid)?;
            map.insert(id, count.max(0) as usize);
        }
        Ok(map)
    }

    /// Bulk-loads `trial_id -> nct_id` for zero-N+1 joins on cross-portfolio catalyst queries.
    pub fn list_all_trial_ncts(&self) -> Result<HashMap<ClinicalTrialId, String>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, nct_id FROM clinical_trials")?;
        let rows = stmt.query_map([], |row| {
            let id_s: String = row.get(0)?;
            let nct: String = row.get(1)?;
            Ok((id_s, nct))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (id_s, nct) = row?;
            let id = ClinicalTrialId::from_str(&id_s).map_err(invalid)?;
            map.insert(id, nct);
        }
        Ok(map)
    }

    /// Bulk-loads `asset_id -> Vec<nct_id>` for zero-N+1 search indexing in the command palette.
    pub fn list_trial_ncts_by_asset(&self) -> Result<HashMap<AssetId, Vec<String>>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT asset_id, nct_id FROM clinical_trials ORDER BY nct_id ASC")?;
        let rows = stmt.query_map([], |row| {
            let asset_s: String = row.get(0)?;
            let nct: String = row.get(1)?;
            Ok((asset_s, nct))
        })?;
        let mut map: HashMap<AssetId, Vec<String>> = HashMap::new();
        for row in rows {
            let (asset_s, nct) = row?;
            let asset_id = AssetId::from_str(&asset_s).map_err(invalid)?;
            map.entry(asset_id).or_default().push(nct);
        }
        Ok(map)
    }

    pub fn delete_clinical_trial(&self, id: ClinicalTrialId) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "DELETE FROM clinical_trials WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(changed > 0)
    }

    pub fn count_clinical_trials_by_asset(&self) -> Result<HashMap<AssetId, usize>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT asset_id, COUNT(*) FROM clinical_trials GROUP BY asset_id")?;
        let rows = stmt.query_map([], |row| {
            let id_str: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((id_str, count))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (id_str, count) = row?;
            let id = AssetId::from_str(&id_str).map_err(invalid)?;
            map.insert(id, count.max(0) as usize);
        }
        Ok(map)
    }

    // -----------------------------------------------------------------------
    // Catalysts
    // -----------------------------------------------------------------------

    pub fn list_asset_catalysts(&self, asset_id: AssetId) -> Result<Vec<Catalyst>, StorageError> {
        self.list_catalysts(&CatalystFilter {
            asset_id: Some(asset_id),
            ..Default::default()
        })
    }

    pub fn list_catalysts(&self, filter: &CatalystFilter) -> Result<Vec<Catalyst>, StorageError> {
        let mut sql = format!("SELECT {SELECT_CATALYST_COLS} FROM catalysts WHERE 1=1");
        let mut bind_vals: Vec<String> = Vec::new();

        if let Some(asset_id) = filter.asset_id {
            bind_vals.push(asset_id.to_string());
            sql.push_str(&format!(" AND asset_id = ?{}", bind_vals.len()));
        }
        if let Some(ct) = filter.catalyst_type {
            bind_vals.push(ct.as_str().to_string());
            sql.push_str(&format!(" AND catalyst_type = ?{}", bind_vals.len()));
        }
        if let Some(impact) = filter.impact {
            bind_vals.push(impact.as_str().to_string());
            sql.push_str(&format!(" AND impact = ?{}", bind_vals.len()));
        }
        if let Some(outcome) = filter.outcome {
            bind_vals.push(outcome.as_str().to_string());
            sql.push_str(&format!(" AND outcome = ?{}", bind_vals.len()));
        }
        if let Some(from) = filter.from_date {
            bind_vals.push(from.format("%Y-%m-%d").to_string());
            sql.push_str(&format!(" AND target_date >= ?{}", bind_vals.len()));
        }
        if let Some(to) = filter.to_date {
            bind_vals.push(to.format("%Y-%m-%d").to_string());
            sql.push_str(&format!(" AND target_date <= ?{}", bind_vals.len()));
        }

        sql.push_str(" ORDER BY target_date ASC, created_at ASC");

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(bind_vals.iter()), parse_catalyst_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn get_catalyst(&self, id: CatalystId) -> Result<Option<Catalyst>, StorageError> {
        let sql = format!("SELECT {SELECT_CATALYST_COLS} FROM catalysts WHERE id = ?1");
        self.conn
            .query_row(&sql, params![id.to_string()], parse_catalyst_row)
            .optional()?
            .transpose()
    }

    pub fn create_catalyst(&self, c: &Catalyst) -> Result<(), StorageError> {
        self.ensure_program_belongs_to_asset(c.asset_id, c.program_id)?;
        self.ensure_trial_belongs_to_asset(c.asset_id, c.trial_id)?;
        self.conn.execute(
            "INSERT INTO catalysts (
                id, asset_id, program_id, trial_id, title, catalyst_type, date_precision,
                target_date, date_label, impact, outcome, outcome_notes, source, external_id,
                notes, created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                ?15, ?16, ?17
             )",
            params![
                c.id.to_string(),
                c.asset_id.to_string(),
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
                c.source,
                c.external_id,
                c.notes,
                c.created_at.to_rfc3339(),
                c.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_catalyst(&self, c: &Catalyst) -> Result<bool, StorageError> {
        self.ensure_program_belongs_to_asset(c.asset_id, c.program_id)?;
        self.ensure_trial_belongs_to_asset(c.asset_id, c.trial_id)?;
        let changed = self.conn.execute(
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
        )?;
        Ok(changed > 0)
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

    /// Returns `(next_catalyst_by_asset, overdue_count_by_asset)` for `upcoming` catalysts.
    /// Prefers the earliest `target_date >= today` so an un-resolved overdue catalyst never
    /// shadows a future upcoming catalyst; falls back to the most recent overdue catalyst
    /// only when an asset has no future upcoming catalysts.
    pub fn list_next_upcoming_catalysts_by_asset(
        &self,
        today: NaiveDate,
    ) -> Result<NextCatalystRollup, StorageError> {
        let sql = format!(
            "SELECT {SELECT_CATALYST_COLS} FROM catalysts \
             WHERE outcome = 'upcoming' \
             ORDER BY target_date ASC, created_at ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], parse_catalyst_row)?;
        let mut next_future: HashMap<AssetId, Catalyst> = HashMap::new();
        let mut fallback_overdue: HashMap<AssetId, Catalyst> = HashMap::new();
        let mut overdue_counts: HashMap<AssetId, usize> = HashMap::new();
        for row in rows {
            let c = row??;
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
