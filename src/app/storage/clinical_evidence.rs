//! Phase 7C SQLite persistence: `trial_readouts`,
//! `program_translational_matrix`, and `fda_drug_labels`.

use std::collections::HashMap;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, params};
use rust_decimal::Decimal;

use crate::app::storage::{StorageError, Store};
use crate::domain::clinical_evidence::{
    FdaDrugLabel, ReadoutAnalysisPopulation, ReadoutArmResult, ReadoutEndpointType, ReadoutSource,
    TranslationalAssessment, TrialReadout,
};
use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId, FdaLabelId, TrialReadoutId};

fn invalid(err: impl std::fmt::Display) -> StorageError {
    StorageError::InvalidData(err.to_string())
}

fn parse_dt(s: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(invalid)
}

fn parse_opt_date(s: Option<String>) -> Result<Option<NaiveDate>, StorageError> {
    s.filter(|v| !v.trim().is_empty())
        .map(|v| NaiveDate::parse_from_str(&v, "%Y-%m-%d").map_err(invalid))
        .transpose()
}

fn parse_opt_decimal(s: Option<String>) -> Result<Option<Decimal>, StorageError> {
    s.filter(|v| !v.trim().is_empty())
        .map(|v| Decimal::from_str(&v).map_err(invalid))
        .transpose()
}

fn parse_opt_u8(val: Option<i64>) -> Result<Option<u8>, StorageError> {
    val.map(|n| u8::try_from(n).map_err(invalid)).transpose()
}

const SELECT_READOUT_COLS: &str = "id, trial_id, asset_id, program_id, title, readout_date, \
    source, source_url, is_interim, primary_endpoint_name, endpoint_type, analysis_population, \
    effect_size_label, hazard_ratio, ci_lower, ci_upper, p_value, p_value_is_nominal, \
    alpha_threshold, multiplicity_adjusted, primary_endpoint_met, arms_json, raw_notes, \
    created_at, updated_at";

fn parse_readout_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<TrialReadout, StorageError>> {
    let id_str: String = row.get(0)?;
    let trial_id_str: String = row.get(1)?;
    let asset_id_str: String = row.get(2)?;
    let program_id_str: Option<String> = row.get(3)?;
    let title: String = row.get(4)?;
    let readout_date_str: Option<String> = row.get(5)?;
    let source_str: String = row.get(6)?;
    let source_url: Option<String> = row.get(7)?;
    let is_interim: i64 = row.get(8)?;
    let primary_endpoint_name: String = row.get(9)?;
    let endpoint_type_str: String = row.get(10)?;
    let population_str: String = row.get(11)?;
    let effect_size_label: String = row.get(12)?;
    let hr_str: Option<String> = row.get(13)?;
    let ci_lo_str: Option<String> = row.get(14)?;
    let ci_hi_str: Option<String> = row.get(15)?;
    let p_val_str: Option<String> = row.get(16)?;
    let p_nominal: i64 = row.get(17)?;
    let alpha_str: Option<String> = row.get(18)?;
    let mult_adj: i64 = row.get(19)?;
    let ep_met: Option<i64> = row.get(20)?;
    let arms_json: String = row.get(21)?;
    let raw_notes: String = row.get(22)?;
    let created_str: String = row.get(23)?;
    let updated_str: String = row.get(24)?;

    Ok((|| {
        let arms: Vec<ReadoutArmResult> = serde_json::from_str(&arms_json).map_err(invalid)?;
        Ok(TrialReadout {
            id: TrialReadoutId::from_str(&id_str).map_err(invalid)?,
            trial_id: ClinicalTrialId::from_str(&trial_id_str).map_err(invalid)?,
            asset_id: AssetId::from_str(&asset_id_str).map_err(invalid)?,
            program_id: program_id_str
                .filter(|s| !s.trim().is_empty())
                .map(|s| DrugProgramId::from_str(&s).map_err(invalid))
                .transpose()?,
            title,
            readout_date: parse_opt_date(readout_date_str)?,
            source: ReadoutSource::from_str(&source_str).map_err(invalid)?,
            source_url,
            is_interim: is_interim != 0,
            primary_endpoint_name,
            endpoint_type: ReadoutEndpointType::from_str(&endpoint_type_str).map_err(invalid)?,
            analysis_population: ReadoutAnalysisPopulation::from_str(&population_str)
                .map_err(invalid)?,
            effect_size_label,
            hazard_ratio: parse_opt_decimal(hr_str)?,
            ci_lower: parse_opt_decimal(ci_lo_str)?,
            ci_upper: parse_opt_decimal(ci_hi_str)?,
            p_value: parse_opt_decimal(p_val_str)?,
            p_value_is_nominal: p_nominal != 0,
            alpha_threshold: parse_opt_decimal(alpha_str)?,
            multiplicity_adjusted: mult_adj != 0,
            primary_endpoint_met: ep_met.map(|v| v != 0),
            arms,
            raw_notes,
            created_at: parse_dt(&created_str)?,
            updated_at: parse_dt(&updated_str)?,
        })
    })())
}

const SELECT_TRANSLATIONAL_COLS: &str = "program_id, asset_id, \
    species_homology_score, species_homology_notes, \
    pk_pd_engagement_score, pk_pd_engagement_notes, \
    biomarker_bridge_score, biomarker_bridge_notes, \
    human_genetics_score, human_genetics_notes, \
    safety_margin_score, safety_margin_notes, updated_at";

fn parse_translational_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<TranslationalAssessment, StorageError>> {
    let program_id_str: String = row.get(0)?;
    let asset_id_str: String = row.get(1)?;
    let species_score: Option<i64> = row.get(2)?;
    let species_notes: String = row.get(3)?;
    let pk_pd_score: Option<i64> = row.get(4)?;
    let pk_pd_notes: String = row.get(5)?;
    let bio_score: Option<i64> = row.get(6)?;
    let bio_notes: String = row.get(7)?;
    let gen_score: Option<i64> = row.get(8)?;
    let gen_notes: String = row.get(9)?;
    let safety_score: Option<i64> = row.get(10)?;
    let safety_notes: String = row.get(11)?;
    let updated_str: String = row.get(12)?;

    Ok((|| {
        Ok(TranslationalAssessment {
            program_id: DrugProgramId::from_str(&program_id_str).map_err(invalid)?,
            asset_id: AssetId::from_str(&asset_id_str).map_err(invalid)?,
            species_homology_score: parse_opt_u8(species_score)?,
            species_homology_notes: species_notes,
            pk_pd_engagement_score: parse_opt_u8(pk_pd_score)?,
            pk_pd_engagement_notes: pk_pd_notes,
            biomarker_bridge_score: parse_opt_u8(bio_score)?,
            biomarker_bridge_notes: bio_notes,
            human_genetics_score: parse_opt_u8(gen_score)?,
            human_genetics_notes: gen_notes,
            safety_margin_score: parse_opt_u8(safety_score)?,
            safety_margin_notes: safety_notes,
            updated_at: parse_dt(&updated_str)?,
        })
    })())
}

const SELECT_FDA_LABEL_COLS: &str = "id, program_id, asset_id, set_id, brand_name, generic_name, \
    manufacturer, application_number, pharm_class_json, route_json, indications_and_usage, \
    boxed_warning, has_boxed_warning, warnings_and_cautions, adverse_reactions_summary, \
    clinical_pharmacology, clinical_studies, dosage_and_administration, \
    effective_time, is_soc_benchmark, notes, fetched_at, created_at, updated_at";

fn parse_fda_label_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<Result<FdaDrugLabel, StorageError>> {
    let id_str: String = row.get(0)?;
    let program_id_str: String = row.get(1)?;
    let asset_id_str: String = row.get(2)?;
    let set_id: String = row.get(3)?;
    let brand_name: String = row.get(4)?;
    let generic_name: String = row.get(5)?;
    let manufacturer: Option<String> = row.get(6)?;
    let application_number: Option<String> = row.get(7)?;
    let pharm_class_json: String = row.get(8)?;
    let route_json: String = row.get(9)?;
    let indications_and_usage: Option<String> = row.get(10)?;
    let boxed_warning: Option<String> = row.get(11)?;
    let has_boxed_warning: i64 = row.get(12)?;
    let warnings_and_cautions: Option<String> = row.get(13)?;
    let adverse_reactions_summary: Option<String> = row.get(14)?;
    let clinical_pharmacology: Option<String> = row.get(15)?;
    let clinical_studies: Option<String> = row.get(16)?;
    let dosage_and_administration: Option<String> = row.get(17)?;
    let effective_time: Option<String> = row.get(18)?;
    let is_soc_benchmark: i64 = row.get(19)?;
    let notes: String = row.get(20)?;
    let fetched_str: String = row.get(21)?;
    let created_str: String = row.get(22)?;
    let updated_str: String = row.get(23)?;

    Ok((|| {
        let pharm_class: Vec<String> = serde_json::from_str(&pharm_class_json).map_err(invalid)?;
        let route: Vec<String> = serde_json::from_str(&route_json).map_err(invalid)?;
        Ok(FdaDrugLabel {
            id: FdaLabelId::from_str(&id_str).map_err(invalid)?,
            program_id: DrugProgramId::from_str(&program_id_str).map_err(invalid)?,
            asset_id: AssetId::from_str(&asset_id_str).map_err(invalid)?,
            set_id,
            brand_name,
            generic_name,
            manufacturer,
            application_number,
            pharm_class,
            route,
            indications_and_usage,
            boxed_warning,
            has_boxed_warning: has_boxed_warning != 0,
            warnings_and_cautions,
            adverse_reactions_summary,
            clinical_pharmacology,
            clinical_studies,
            dosage_and_administration,
            effective_time,
            is_soc_benchmark: is_soc_benchmark != 0,
            notes,
            fetched_at: parse_dt(&fetched_str)?,
            created_at: parse_dt(&created_str)?,
            updated_at: parse_dt(&updated_str)?,
        })
    })())
}

impl Store {
    // ── Trial Readouts ──────────────────────────────────────────────────────

    pub fn list_trial_readouts(
        &self,
        trial_id: ClinicalTrialId,
    ) -> Result<Vec<TrialReadout>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_READOUT_COLS} FROM trial_readouts \
             WHERE trial_id = ?1 \
             ORDER BY COALESCE(readout_date, substr(created_at, 1, 10)) DESC, created_at DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![trial_id.to_string()], parse_readout_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn list_asset_readouts(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<TrialReadout>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_READOUT_COLS} FROM trial_readouts \
             WHERE asset_id = ?1 \
             ORDER BY COALESCE(readout_date, substr(created_at, 1, 10)) DESC, created_at DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![asset_id.to_string()], parse_readout_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn count_trial_readouts_by_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<ClinicalTrialId, usize>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT trial_id, COUNT(*) FROM trial_readouts WHERE asset_id = ?1 GROUP BY trial_id",
        )?;
        let rows = stmt.query_map(params![asset_id.to_string()], |row| {
            let tid_s: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((tid_s, count))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (tid_s, count) = row?;
            let tid = ClinicalTrialId::from_str(&tid_s).map_err(invalid)?;
            out.insert(tid, count.max(0) as usize);
        }
        Ok(out)
    }

    pub fn list_all_readouts_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<TrialReadout>>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_READOUT_COLS} FROM trial_readouts \
             ORDER BY COALESCE(readout_date, substr(created_at, 1, 10)) DESC, created_at DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], parse_readout_row)?;
        let mut grouped: HashMap<AssetId, Vec<TrialReadout>> = HashMap::new();
        for row in rows {
            let r = row??;
            grouped.entry(r.asset_id).or_default().push(r);
        }
        Ok(grouped)
    }

    pub fn get_trial_readout(
        &self,
        id: TrialReadoutId,
    ) -> Result<Option<TrialReadout>, StorageError> {
        let sql = format!("SELECT {SELECT_READOUT_COLS} FROM trial_readouts WHERE id = ?1");
        self.conn
            .query_row(&sql, params![id.to_string()], parse_readout_row)
            .optional()?
            .transpose()
    }

    pub fn create_trial_readout(&self, r: &TrialReadout) -> Result<(), StorageError> {
        self.ensure_trial_belongs_to_asset(r.asset_id, Some(r.trial_id))?;
        self.ensure_program_belongs_to_asset(r.asset_id, r.program_id)?;
        let arms_json = serde_json::to_string(&r.arms).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO trial_readouts (
                id, trial_id, asset_id, program_id, title, readout_date, source, source_url,
                is_interim, primary_endpoint_name, endpoint_type, analysis_population,
                effect_size_label, hazard_ratio, ci_lower, ci_upper, p_value, p_value_is_nominal,
                alpha_threshold, multiplicity_adjusted, primary_endpoint_met, arms_json,
                raw_notes, created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17, ?18,
                ?19, ?20, ?21, ?22,
                ?23, ?24, ?25
            )",
            params![
                r.id.to_string(),
                r.trial_id.to_string(),
                r.asset_id.to_string(),
                r.program_id.map(|id| id.to_string()),
                r.title,
                r.readout_date.map(|d| d.format("%Y-%m-%d").to_string()),
                r.source.as_str(),
                r.source_url,
                if r.is_interim { 1i64 } else { 0i64 },
                r.primary_endpoint_name,
                r.endpoint_type.as_str(),
                r.analysis_population.as_str(),
                r.effect_size_label,
                r.hazard_ratio.map(|d| d.to_string()),
                r.ci_lower.map(|d| d.to_string()),
                r.ci_upper.map(|d| d.to_string()),
                r.p_value.map(|d| d.to_string()),
                if r.p_value_is_nominal { 1i64 } else { 0i64 },
                r.alpha_threshold.map(|d| d.to_string()),
                if r.multiplicity_adjusted { 1i64 } else { 0i64 },
                r.primary_endpoint_met.map(|b| if b { 1i64 } else { 0i64 }),
                arms_json,
                r.raw_notes,
                r.created_at.to_rfc3339(),
                r.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_trial_readout(&self, r: &TrialReadout) -> Result<bool, StorageError> {
        self.ensure_trial_belongs_to_asset(r.asset_id, Some(r.trial_id))?;
        self.ensure_program_belongs_to_asset(r.asset_id, r.program_id)?;
        let arms_json = serde_json::to_string(&r.arms).map_err(invalid)?;
        let changed = self.conn.execute(
            "UPDATE trial_readouts
             SET program_id = ?2, title = ?3, readout_date = ?4, source = ?5, source_url = ?6,
                 is_interim = ?7, primary_endpoint_name = ?8, endpoint_type = ?9,
                 analysis_population = ?10, effect_size_label = ?11, hazard_ratio = ?12,
                 ci_lower = ?13, ci_upper = ?14, p_value = ?15, p_value_is_nominal = ?16,
                 alpha_threshold = ?17, multiplicity_adjusted = ?18, primary_endpoint_met = ?19,
                 arms_json = ?20, raw_notes = ?21, updated_at = ?22
             WHERE id = ?1",
            params![
                r.id.to_string(),
                r.program_id.map(|id| id.to_string()),
                r.title,
                r.readout_date.map(|d| d.format("%Y-%m-%d").to_string()),
                r.source.as_str(),
                r.source_url,
                if r.is_interim { 1i64 } else { 0i64 },
                r.primary_endpoint_name,
                r.endpoint_type.as_str(),
                r.analysis_population.as_str(),
                r.effect_size_label,
                r.hazard_ratio.map(|d| d.to_string()),
                r.ci_lower.map(|d| d.to_string()),
                r.ci_upper.map(|d| d.to_string()),
                r.p_value.map(|d| d.to_string()),
                if r.p_value_is_nominal { 1i64 } else { 0i64 },
                r.alpha_threshold.map(|d| d.to_string()),
                if r.multiplicity_adjusted { 1i64 } else { 0i64 },
                r.primary_endpoint_met.map(|b| if b { 1i64 } else { 0i64 }),
                arms_json,
                r.raw_notes,
                r.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn delete_trial_readout(&self, id: TrialReadoutId) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "DELETE FROM trial_readouts WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(changed > 0)
    }

    // ── Translational Fidelity Matrix ──────────────────────────────────────

    pub fn get_translational_assessment(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<TranslationalAssessment>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_TRANSLATIONAL_COLS} FROM program_translational_matrix \
             WHERE program_id = ?1"
        );
        self.conn
            .query_row(
                &sql,
                params![program_id.to_string()],
                parse_translational_row,
            )
            .optional()?
            .transpose()
    }

    pub fn list_asset_translational_assessments(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<DrugProgramId, TranslationalAssessment>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_TRANSLATIONAL_COLS} FROM program_translational_matrix \
             WHERE asset_id = ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![asset_id.to_string()], parse_translational_row)?;
        let mut out = HashMap::new();
        for row in rows {
            let a = row??;
            out.insert(a.program_id, a);
        }
        Ok(out)
    }

    pub fn list_all_translational_assessments(
        &self,
    ) -> Result<HashMap<DrugProgramId, TranslationalAssessment>, StorageError> {
        let sql = format!("SELECT {SELECT_TRANSLATIONAL_COLS} FROM program_translational_matrix");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], parse_translational_row)?;
        let mut out = HashMap::new();
        for row in rows {
            let a = row??;
            out.insert(a.program_id, a);
        }
        Ok(out)
    }

    pub fn upsert_translational_assessment(
        &self,
        a: &TranslationalAssessment,
    ) -> Result<(), StorageError> {
        self.ensure_program_belongs_to_asset(a.asset_id, Some(a.program_id))?;
        self.conn.execute(
            "INSERT INTO program_translational_matrix (
                program_id, asset_id,
                species_homology_score, species_homology_notes,
                pk_pd_engagement_score, pk_pd_engagement_notes,
                biomarker_bridge_score, biomarker_bridge_notes,
                human_genetics_score, human_genetics_notes,
                safety_margin_score, safety_margin_notes, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(program_id) DO UPDATE SET
                species_homology_score = excluded.species_homology_score,
                species_homology_notes = excluded.species_homology_notes,
                pk_pd_engagement_score = excluded.pk_pd_engagement_score,
                pk_pd_engagement_notes = excluded.pk_pd_engagement_notes,
                biomarker_bridge_score = excluded.biomarker_bridge_score,
                biomarker_bridge_notes = excluded.biomarker_bridge_notes,
                human_genetics_score = excluded.human_genetics_score,
                human_genetics_notes = excluded.human_genetics_notes,
                safety_margin_score = excluded.safety_margin_score,
                safety_margin_notes = excluded.safety_margin_notes,
                updated_at = excluded.updated_at",
            params![
                a.program_id.to_string(),
                a.asset_id.to_string(),
                a.species_homology_score.map(i64::from),
                a.species_homology_notes,
                a.pk_pd_engagement_score.map(i64::from),
                a.pk_pd_engagement_notes,
                a.biomarker_bridge_score.map(i64::from),
                a.biomarker_bridge_notes,
                a.human_genetics_score.map(i64::from),
                a.human_genetics_notes,
                a.safety_margin_score.map(i64::from),
                a.safety_margin_notes,
                a.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    // ── openFDA Class Safety & Approved SoC Labels ─────────────────────────

    pub fn list_program_fda_labels(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Vec<FdaDrugLabel>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels \
             WHERE program_id = ?1 \
             ORDER BY is_soc_benchmark DESC, has_boxed_warning DESC, brand_name ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![program_id.to_string()], parse_fda_label_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn list_asset_fda_labels(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<FdaDrugLabel>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels \
             WHERE asset_id = ?1 \
             ORDER BY is_soc_benchmark DESC, has_boxed_warning DESC, brand_name ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![asset_id.to_string()], parse_fda_label_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn list_all_fda_labels_grouped(
        &self,
    ) -> Result<HashMap<DrugProgramId, Vec<FdaDrugLabel>>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels \
             ORDER BY is_soc_benchmark DESC, has_boxed_warning DESC, brand_name ASC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], parse_fda_label_row)?;
        let mut out: HashMap<DrugProgramId, Vec<FdaDrugLabel>> = HashMap::new();
        for row in rows {
            let l = row??;
            out.entry(l.program_id).or_default().push(l);
        }
        Ok(out)
    }

    pub fn get_fda_label(&self, id: FdaLabelId) -> Result<Option<FdaDrugLabel>, StorageError> {
        let sql = format!("SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels WHERE id = ?1");
        self.conn
            .query_row(&sql, params![id.to_string()], parse_fda_label_row)
            .optional()?
            .transpose()
    }

    /// Upsert by `(program_id, set_id)` and return the persisted row (preserving original `id` on conflict).
    pub fn upsert_fda_label(&self, l: &FdaDrugLabel) -> Result<FdaDrugLabel, StorageError> {
        self.ensure_program_belongs_to_asset(l.asset_id, Some(l.program_id))?;
        let set_id_norm = l.set_id.trim().to_ascii_lowercase();
        let pharm_json = serde_json::to_string(&l.pharm_class).map_err(invalid)?;
        let route_json = serde_json::to_string(&l.route).map_err(invalid)?;
        self.conn.execute(
            "INSERT INTO fda_drug_labels (
                id, program_id, asset_id, set_id, brand_name, generic_name, manufacturer,
                application_number, pharm_class_json, route_json, indications_and_usage,
                boxed_warning, has_boxed_warning, warnings_and_cautions,
                adverse_reactions_summary, clinical_pharmacology, clinical_studies,
                dosage_and_administration, effective_time, is_soc_benchmark, notes,
                fetched_at, created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11,
                ?12, ?13, ?14,
                ?15, ?16, ?17,
                ?18, ?19, ?20, ?21,
                ?22, ?23, ?24
            )
            ON CONFLICT(program_id, set_id) DO UPDATE SET
                brand_name = excluded.brand_name,
                generic_name = excluded.generic_name,
                manufacturer = excluded.manufacturer,
                application_number = excluded.application_number,
                pharm_class_json = excluded.pharm_class_json,
                route_json = excluded.route_json,
                indications_and_usage = excluded.indications_and_usage,
                boxed_warning = excluded.boxed_warning,
                has_boxed_warning = excluded.has_boxed_warning,
                warnings_and_cautions = excluded.warnings_and_cautions,
                adverse_reactions_summary = excluded.adverse_reactions_summary,
                clinical_pharmacology = COALESCE(excluded.clinical_pharmacology, fda_drug_labels.clinical_pharmacology),
                clinical_studies = COALESCE(excluded.clinical_studies, fda_drug_labels.clinical_studies),
                dosage_and_administration = COALESCE(excluded.dosage_and_administration, fda_drug_labels.dosage_and_administration),
                effective_time = excluded.effective_time,
                is_soc_benchmark = CASE WHEN fda_drug_labels.is_soc_benchmark = 1 OR excluded.is_soc_benchmark = 1 THEN 1 ELSE 0 END,
                notes = CASE WHEN excluded.notes = '' THEN fda_drug_labels.notes ELSE excluded.notes END,
                fetched_at = excluded.fetched_at,
                updated_at = excluded.updated_at",
            params![
                l.id.to_string(),
                l.program_id.to_string(),
                l.asset_id.to_string(),
                set_id_norm,
                l.brand_name,
                l.generic_name,
                l.manufacturer,
                l.application_number,
                pharm_json,
                route_json,
                l.indications_and_usage,
                l.boxed_warning,
                if l.has_boxed_warning { 1i64 } else { 0i64 },
                l.warnings_and_cautions,
                l.adverse_reactions_summary,
                l.clinical_pharmacology,
                l.clinical_studies,
                l.dosage_and_administration,
                l.effective_time,
                if l.is_soc_benchmark { 1i64 } else { 0i64 },
                l.notes,
                l.fetched_at.to_rfc3339(),
                l.created_at.to_rfc3339(),
                l.updated_at.to_rfc3339(),
            ],
        )?;
        let sql = format!(
            "SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels \
             WHERE program_id = ?1 AND set_id = ?2"
        );
        self.conn.query_row(
            &sql,
            params![l.program_id.to_string(), set_id_norm],
            parse_fda_label_row,
        )?
    }

    pub fn update_fda_label_meta(
        &self,
        id: FdaLabelId,
        is_soc_benchmark: bool,
        notes: &str,
        updated_at: DateTime<Utc>,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE fda_drug_labels
             SET is_soc_benchmark = ?2, notes = ?3, updated_at = ?4
             WHERE id = ?1",
            params![
                id.to_string(),
                if is_soc_benchmark { 1i64 } else { 0i64 },
                notes,
                updated_at.to_rfc3339(),
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn delete_fda_label(&self, id: FdaLabelId) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "DELETE FROM fda_drug_labels WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(changed > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::clinical_evidence::TherapeuticArea;
    use crate::domain::research::{ClinicalTrial, DrugModality, DrugProgram, ProgramStage};
    use rust_decimal::dec;

    fn setup_store() -> (Store, AssetId, DrugProgramId, ClinicalTrialId) {
        let store = Store::open_in_memory().expect("in memory store");
        let asset = Asset::new(
            Ticker::new("BTEC"),
            "Biotech Corp",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let asset_id = asset.id();
        store.upsert_asset(&asset).unwrap();

        let now = Utc::now();
        let program_id = DrugProgramId::new();
        store
            .create_drug_program(&DrugProgram {
                id: program_id,
                asset_id,
                name: "BTEC-101".to_string(),
                modality: DrugModality::SmallMolecule,
                mechanism_of_action: "TYK2 inhibitor".to_string(),
                indication: "Psoriasis".to_string(),
                therapeutic_area: Some(TherapeuticArea::Immunology),
                stage: ProgramStage::Phase2,
                is_lead: true,
                partner_name: None,
                peak_sales_usd: Some(dec!(1_500_000_000)),
                probability_of_success: Some(dec!(30)),
                ownership_pct: Some(dec!(100)),
                peak_sales_multiple: Some(dec!(3)),
                source: "manual".to_string(),
                external_id: None,
                notes: String::new(),
                position: 0,
                created_at: now,
                updated_at: now,
            })
            .unwrap();

        let trial_id = ClinicalTrialId::new();
        store
            .create_clinical_trial(&ClinicalTrial {
                id: trial_id,
                asset_id,
                program_id: Some(program_id),
                nct_id: "NCT05000001".to_string(),
                brief_title: "Phase 2 Study".to_string(),
                phase: "PHASE2".to_string(),
                overall_status: "COMPLETED".to_string(),
                conditions: vec!["Psoriasis".to_string()],
                interventions: vec!["BTEC-101".to_string()],
                enrollment: Some(200),
                primary_completion_date: None,
                primary_completion_precision: None,
                completion_date: None,
                prev_status: None,
                prev_primary_completion_date: None,
                protocol: None,
                endpoint_hardness_override: None,
                source: "manual".to_string(),
                external_id: None,
                last_synced_at: None,
                notes: String::new(),
                created_at: now,
                updated_at: now,
            })
            .unwrap();

        (store, asset_id, program_id, trial_id)
    }

    #[test]
    fn readout_translational_and_fda_label_round_trip() {
        let (store, asset_id, program_id, trial_id) = setup_store();
        let now = Utc::now();

        // 1. Readout round-trip
        let readout = TrialReadout {
            id: TrialReadoutId::new(),
            trial_id,
            asset_id,
            program_id: Some(program_id),
            title: "Top-Line PASI75".to_string(),
            readout_date: NaiveDate::from_ymd_opt(2026, 6, 15),
            source: ReadoutSource::PressRelease,
            source_url: Some("https://example.com/pr".to_string()),
            is_interim: false,
            primary_endpoint_name: "PASI75 at Week 16".to_string(),
            endpoint_type: ReadoutEndpointType::Binary,
            analysis_population: ReadoutAnalysisPopulation::Itt,
            effect_size_label: "62% vs 18%".to_string(),
            hazard_ratio: None,
            ci_lower: Some(dec!(30.0)),
            ci_upper: Some(dec!(58.0)),
            p_value: Some(dec!(0.0001)),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(true),
            arms: vec![ReadoutArmResult {
                arm_name: "BTEC-101".to_string(),
                is_control: false,
                enrolled_n: Some(100),
                analyzed_n: Some(98),
                discontinued_n: Some(2),
                responder_n: Some(61),
                response_rate_pct: Some(dec!(62.2)),
                ..Default::default()
            }],
            raw_notes: "Clean primary hit.".to_string(),
            created_at: now,
            updated_at: now,
        };
        store.create_trial_readout(&readout).unwrap();
        let fetched = store.list_trial_readouts(trial_id).unwrap();
        assert_eq!(fetched.len(), 1);
        assert_eq!(fetched[0].title, "Top-Line PASI75");
        assert_eq!(fetched[0].arms.len(), 1);

        // 2. Translational matrix upsert
        let tr = TranslationalAssessment {
            program_id,
            asset_id,
            species_homology_score: Some(4),
            species_homology_notes: "Humanized model".to_string(),
            pk_pd_engagement_score: Some(5),
            pk_pd_engagement_notes: ">90% IC90 coverage".to_string(),
            biomarker_bridge_score: Some(4),
            biomarker_bridge_notes: "pSTAT4 inhibition".to_string(),
            human_genetics_score: Some(5),
            human_genetics_notes: "TYK2 LoF protective".to_string(),
            safety_margin_score: Some(4),
            safety_margin_notes: "15x NOAEL".to_string(),
            updated_at: now,
        };
        store.upsert_translational_assessment(&tr).unwrap();
        let loaded_tr = store
            .get_translational_assessment(program_id)
            .unwrap()
            .unwrap();
        assert_eq!(loaded_tr.pk_pd_engagement_score, Some(5));

        // 3. FDA label upsert + conflict dedupe
        let label = FdaDrugLabel {
            id: FdaLabelId::new(),
            program_id,
            asset_id,
            set_id: "fda-set-999".to_string(),
            brand_name: "Sotyktu".to_string(),
            generic_name: "deucravacitinib".to_string(),
            manufacturer: Some("Bristol Myers Squibb".to_string()),
            application_number: Some("NDA214958".to_string()),
            pharm_class: vec!["Tyrosine Kinase 2 Inhibitor [EPC]".to_string()],
            route: vec!["ORAL".to_string()],
            indications_and_usage: Some("Plaque psoriasis".to_string()),
            boxed_warning: None,
            has_boxed_warning: false,
            warnings_and_cautions: Some("Infections".to_string()),
            adverse_reactions_summary: Some("URI".to_string()),
            clinical_pharmacology: None,
            clinical_studies: None,
            dosage_and_administration: None,
            effective_time: Some("20240901".to_string()),
            is_soc_benchmark: true,
            notes: "Approved TYK2 benchmark".to_string(),
            fetched_at: now,
            created_at: now,
            updated_at: now,
        };
        let saved1 = store.upsert_fda_label(&label).unwrap();
        let mut label2 = label.clone();
        label2.id = FdaLabelId::new();
        label2.notes = String::new();
        let saved2 = store.upsert_fda_label(&label2).unwrap();
        assert_eq!(saved1.id, saved2.id);
        assert_eq!(saved2.notes, "Approved TYK2 benchmark");
        assert_eq!(store.list_program_fda_labels(program_id).unwrap().len(), 1);
    }
}
