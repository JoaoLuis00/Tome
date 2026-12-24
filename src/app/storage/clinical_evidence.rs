use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rusqlite::params;

use crate::app::storage::{
    StorageError, Store, col_bool, col_dt, col_json, col_opt_date, col_opt_dec, col_opt_parse,
    col_opt_u8, col_parse, fmt_opt_date, to_json,
};
use crate::domain::clinical_evidence::{FdaDrugLabel, TranslationalAssessment, TrialReadout};
use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId, FdaLabelId, TrialReadoutId};

const SELECT_READOUT_COLS: &str = "id, trial_id, asset_id, program_id, title, readout_date, \
    source, source_url, is_interim, primary_endpoint_name, endpoint_type, analysis_population, \
    effect_size_label, hazard_ratio, ci_lower, ci_upper, p_value, p_value_is_nominal, \
    alpha_threshold, multiplicity_adjusted, primary_endpoint_met, arms_json, raw_notes, \
    created_at, updated_at";

fn parse_readout_row(r: &rusqlite::Row<'_>) -> Result<TrialReadout, StorageError> {
    Ok(TrialReadout {
        id: col_parse(r, 0)?,
        trial_id: col_parse(r, 1)?,
        asset_id: col_parse(r, 2)?,
        program_id: col_opt_parse(r, 3)?,
        title: r.get(4)?,
        readout_date: col_opt_date(r, 5)?,
        source: col_parse(r, 6)?,
        source_url: r.get(7)?,
        is_interim: col_bool(r, 8)?,
        primary_endpoint_name: r.get(9)?,
        endpoint_type: col_parse(r, 10)?,
        analysis_population: col_parse(r, 11)?,
        effect_size_label: r.get(12)?,
        hazard_ratio: col_opt_dec(r, 13)?,
        ci_lower: col_opt_dec(r, 14)?,
        ci_upper: col_opt_dec(r, 15)?,
        p_value: col_opt_dec(r, 16)?,
        p_value_is_nominal: col_bool(r, 17)?,
        alpha_threshold: col_opt_dec(r, 18)?,
        multiplicity_adjusted: col_bool(r, 19)?,
        primary_endpoint_met: r.get::<_, Option<i64>>(20)?.map(|v| v != 0),
        arms: col_json(r, 21)?,
        raw_notes: r.get(22)?,
        created_at: col_dt(r, 23)?,
        updated_at: col_dt(r, 24)?,
    })
}

const SELECT_TRANSLATIONAL_COLS: &str = "program_id, asset_id, \
    species_homology_score, species_homology_notes, \
    pk_pd_engagement_score, pk_pd_engagement_notes, \
    biomarker_bridge_score, biomarker_bridge_notes, \
    human_genetics_score, human_genetics_notes, \
    safety_margin_score, safety_margin_notes, updated_at";

fn parse_translational_row(r: &rusqlite::Row<'_>) -> Result<TranslationalAssessment, StorageError> {
    Ok(TranslationalAssessment {
        program_id: col_parse(r, 0)?,
        asset_id: col_parse(r, 1)?,
        species_homology_score: col_opt_u8(r, 2)?,
        species_homology_notes: r.get(3)?,
        pk_pd_engagement_score: col_opt_u8(r, 4)?,
        pk_pd_engagement_notes: r.get(5)?,
        biomarker_bridge_score: col_opt_u8(r, 6)?,
        biomarker_bridge_notes: r.get(7)?,
        human_genetics_score: col_opt_u8(r, 8)?,
        human_genetics_notes: r.get(9)?,
        safety_margin_score: col_opt_u8(r, 10)?,
        safety_margin_notes: r.get(11)?,
        updated_at: col_dt(r, 12)?,
    })
}

const SELECT_FDA_LABEL_COLS: &str = "id, program_id, asset_id, set_id, brand_name, generic_name, \
    manufacturer, application_number, pharm_class_json, route_json, indications_and_usage, \
    boxed_warning, has_boxed_warning, warnings_and_cautions, adverse_reactions_summary, \
    clinical_pharmacology, clinical_studies, dosage_and_administration, \
    effective_time, is_soc_benchmark, notes, fetched_at, created_at, updated_at";

fn parse_fda_label_row(r: &rusqlite::Row<'_>) -> Result<FdaDrugLabel, StorageError> {
    Ok(FdaDrugLabel {
        id: col_parse(r, 0)?,
        program_id: col_parse(r, 1)?,
        asset_id: col_parse(r, 2)?,
        set_id: r.get(3)?,
        brand_name: r.get(4)?,
        generic_name: r.get(5)?,
        manufacturer: r.get(6)?,
        application_number: r.get(7)?,
        pharm_class: col_json(r, 8)?,
        route: col_json(r, 9)?,
        indications_and_usage: r.get(10)?,
        boxed_warning: r.get(11)?,
        has_boxed_warning: col_bool(r, 12)?,
        warnings_and_cautions: r.get(13)?,
        adverse_reactions_summary: r.get(14)?,
        clinical_pharmacology: r.get(15)?,
        clinical_studies: r.get(16)?,
        dosage_and_administration: r.get(17)?,
        effective_time: r.get(18)?,
        is_soc_benchmark: col_bool(r, 19)?,
        notes: r.get(20)?,
        fetched_at: col_dt(r, 21)?,
        created_at: col_dt(r, 22)?,
        updated_at: col_dt(r, 23)?,
    })
}

const READOUT_ORDER: &str =
    "COALESCE(readout_date, substr(created_at, 1, 10)) DESC, created_at DESC";
const FDA_ORDER: &str = "is_soc_benchmark DESC, has_boxed_warning DESC, brand_name ASC";

impl Store {
    pub fn list_trial_readouts(
        &self,
        trial_id: ClinicalTrialId,
    ) -> Result<Vec<TrialReadout>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_READOUT_COLS} FROM trial_readouts WHERE trial_id = ?1 ORDER BY {READOUT_ORDER}"
        );
        self.query_all(&sql, params![trial_id.to_string()], parse_readout_row)
    }

    pub fn list_asset_readouts(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<TrialReadout>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_READOUT_COLS} FROM trial_readouts WHERE asset_id = ?1 ORDER BY {READOUT_ORDER}"
        );
        self.query_all(&sql, params![asset_id.to_string()], parse_readout_row)
    }

    pub fn count_trial_readouts_by_asset(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<ClinicalTrialId, usize>, StorageError> {
        let rows = self.query_all(
            "SELECT trial_id, COUNT(*) FROM trial_readouts WHERE asset_id = ?1 GROUP BY trial_id",
            params![asset_id.to_string()],
            |r| {
                Ok((
                    col_parse::<ClinicalTrialId>(r, 0)?,
                    r.get::<_, i64>(1)?.max(0) as usize,
                ))
            },
        )?;
        Ok(rows.into_iter().collect())
    }

    pub fn list_all_readouts_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<TrialReadout>>, StorageError> {
        let sql =
            format!("SELECT {SELECT_READOUT_COLS} FROM trial_readouts ORDER BY {READOUT_ORDER}");
        self.query_grouped(&sql, [], parse_readout_row, |r| r.asset_id)
    }

    pub fn get_trial_readout(
        &self,
        id: TrialReadoutId,
    ) -> Result<Option<TrialReadout>, StorageError> {
        self.query_opt(
            &format!("SELECT {SELECT_READOUT_COLS} FROM trial_readouts WHERE id = ?1"),
            params![id.to_string()],
            parse_readout_row,
        )
    }

    pub fn create_trial_readout(&self, r: &TrialReadout) -> Result<(), StorageError> {
        self.ensure_trial_belongs_to_asset(r.asset_id, Some(r.trial_id))?;
        self.ensure_program_belongs_to_asset(r.asset_id, r.program_id)?;
        let arms_json = to_json(&r.arms)?;
        self.conn.execute(
            "INSERT INTO trial_readouts (
                id, trial_id, asset_id, program_id, title, readout_date, source, source_url,
                is_interim, primary_endpoint_name, endpoint_type, analysis_population,
                effect_size_label, hazard_ratio, ci_lower, ci_upper, p_value, p_value_is_nominal,
                alpha_threshold, multiplicity_adjusted, primary_endpoint_met, arms_json,
                raw_notes, created_at, updated_at
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)",
            params![
                r.id.to_string(), r.trial_id.to_string(), r.asset_id.to_string(), r.program_id.map(|id| id.to_string()),
                r.title, fmt_opt_date(r.readout_date), r.source.as_str(), r.source_url, i64::from(r.is_interim),
                r.primary_endpoint_name, r.endpoint_type.as_str(), r.analysis_population.as_str(), r.effect_size_label,
                r.hazard_ratio.map(|d| d.to_string()), r.ci_lower.map(|d| d.to_string()), r.ci_upper.map(|d| d.to_string()),
                r.p_value.map(|d| d.to_string()), i64::from(r.p_value_is_nominal), r.alpha_threshold.map(|d| d.to_string()),
                i64::from(r.multiplicity_adjusted), r.primary_endpoint_met.map(i64::from), arms_json, r.raw_notes,
                r.created_at.to_rfc3339(), r.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_trial_readout(&self, r: &TrialReadout) -> Result<bool, StorageError> {
        self.ensure_trial_belongs_to_asset(r.asset_id, Some(r.trial_id))?;
        self.ensure_program_belongs_to_asset(r.asset_id, r.program_id)?;
        let arms_json = to_json(&r.arms)?;
        Ok(self.conn.execute(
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
                fmt_opt_date(r.readout_date),
                r.source.as_str(),
                r.source_url,
                i64::from(r.is_interim),
                r.primary_endpoint_name,
                r.endpoint_type.as_str(),
                r.analysis_population.as_str(),
                r.effect_size_label,
                r.hazard_ratio.map(|d| d.to_string()),
                r.ci_lower.map(|d| d.to_string()),
                r.ci_upper.map(|d| d.to_string()),
                r.p_value.map(|d| d.to_string()),
                i64::from(r.p_value_is_nominal),
                r.alpha_threshold.map(|d| d.to_string()),
                i64::from(r.multiplicity_adjusted),
                r.primary_endpoint_met.map(i64::from),
                arms_json,
                r.raw_notes,
                r.updated_at.to_rfc3339(),
            ],
        )? > 0)
    }

    pub fn delete_trial_readout(&self, id: TrialReadoutId) -> Result<bool, StorageError> {
        self.delete_by_key("trial_readouts", "id", &id.to_string())
    }

    pub fn get_translational_assessment(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Option<TranslationalAssessment>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_TRANSLATIONAL_COLS} FROM program_translational_matrix WHERE program_id = ?1"
        );
        self.query_opt(
            &sql,
            params![program_id.to_string()],
            parse_translational_row,
        )
    }

    pub fn list_asset_translational_assessments(
        &self,
        asset_id: AssetId,
    ) -> Result<HashMap<DrugProgramId, TranslationalAssessment>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_TRANSLATIONAL_COLS} FROM program_translational_matrix WHERE asset_id = ?1"
        );
        Ok(self
            .query_all(&sql, params![asset_id.to_string()], parse_translational_row)?
            .into_iter()
            .map(|a| (a.program_id, a))
            .collect())
    }

    pub fn list_all_translational_assessments(
        &self,
    ) -> Result<HashMap<DrugProgramId, TranslationalAssessment>, StorageError> {
        let sql = format!("SELECT {SELECT_TRANSLATIONAL_COLS} FROM program_translational_matrix");
        Ok(self
            .query_all(&sql, [], parse_translational_row)?
            .into_iter()
            .map(|a| (a.program_id, a))
            .collect())
    }

    pub fn upsert_translational_assessment(
        &self,
        a: &TranslationalAssessment,
    ) -> Result<(), StorageError> {
        self.ensure_program_belongs_to_asset(a.asset_id, Some(a.program_id))?;
        self.conn.execute(
            "INSERT INTO program_translational_matrix (
                program_id, asset_id, species_homology_score, species_homology_notes,
                pk_pd_engagement_score, pk_pd_engagement_notes, biomarker_bridge_score, biomarker_bridge_notes,
                human_genetics_score, human_genetics_notes, safety_margin_score, safety_margin_notes, updated_at
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
            ON CONFLICT(program_id) DO UPDATE SET
                species_homology_score = excluded.species_homology_score, species_homology_notes = excluded.species_homology_notes,
                pk_pd_engagement_score = excluded.pk_pd_engagement_score, pk_pd_engagement_notes = excluded.pk_pd_engagement_notes,
                biomarker_bridge_score = excluded.biomarker_bridge_score, biomarker_bridge_notes = excluded.biomarker_bridge_notes,
                human_genetics_score = excluded.human_genetics_score, human_genetics_notes = excluded.human_genetics_notes,
                safety_margin_score = excluded.safety_margin_score, safety_margin_notes = excluded.safety_margin_notes,
                updated_at = excluded.updated_at",
            params![
                a.program_id.to_string(), a.asset_id.to_string(),
                a.species_homology_score.map(i64::from), a.species_homology_notes,
                a.pk_pd_engagement_score.map(i64::from), a.pk_pd_engagement_notes,
                a.biomarker_bridge_score.map(i64::from), a.biomarker_bridge_notes,
                a.human_genetics_score.map(i64::from), a.human_genetics_notes,
                a.safety_margin_score.map(i64::from), a.safety_margin_notes, a.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn list_program_fda_labels(
        &self,
        program_id: DrugProgramId,
    ) -> Result<Vec<FdaDrugLabel>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels WHERE program_id = ?1 ORDER BY {FDA_ORDER}"
        );
        self.query_all(&sql, params![program_id.to_string()], parse_fda_label_row)
    }

    pub fn list_asset_fda_labels(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<FdaDrugLabel>, StorageError> {
        let sql = format!(
            "SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels WHERE asset_id = ?1 ORDER BY {FDA_ORDER}"
        );
        self.query_all(&sql, params![asset_id.to_string()], parse_fda_label_row)
    }

    pub fn list_all_fda_labels_grouped(
        &self,
    ) -> Result<HashMap<DrugProgramId, Vec<FdaDrugLabel>>, StorageError> {
        let sql =
            format!("SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels ORDER BY {FDA_ORDER}");
        self.query_grouped(&sql, [], parse_fda_label_row, |l| l.program_id)
    }

    pub fn get_fda_label(&self, id: FdaLabelId) -> Result<Option<FdaDrugLabel>, StorageError> {
        self.query_opt(
            &format!("SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels WHERE id = ?1"),
            params![id.to_string()],
            parse_fda_label_row,
        )
    }

    pub fn upsert_fda_label(&self, l: &FdaDrugLabel) -> Result<FdaDrugLabel, StorageError> {
        self.ensure_program_belongs_to_asset(l.asset_id, Some(l.program_id))?;
        let set_id_norm = l.set_id.trim().to_ascii_lowercase();
        let (pharm_json, route_json) = (to_json(&l.pharm_class)?, to_json(&l.route)?);
        self.conn.execute(
            "INSERT INTO fda_drug_labels (
                id, program_id, asset_id, set_id, brand_name, generic_name, manufacturer,
                application_number, pharm_class_json, route_json, indications_and_usage,
                boxed_warning, has_boxed_warning, warnings_and_cautions, adverse_reactions_summary,
                clinical_pharmacology, clinical_studies, dosage_and_administration,
                effective_time, is_soc_benchmark, notes, fetched_at, created_at, updated_at
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24)
            ON CONFLICT(program_id, set_id) DO UPDATE SET
                brand_name = excluded.brand_name, generic_name = excluded.generic_name,
                manufacturer = excluded.manufacturer, application_number = excluded.application_number,
                pharm_class_json = excluded.pharm_class_json, route_json = excluded.route_json,
                indications_and_usage = excluded.indications_and_usage, boxed_warning = excluded.boxed_warning,
                has_boxed_warning = excluded.has_boxed_warning, warnings_and_cautions = excluded.warnings_and_cautions,
                adverse_reactions_summary = excluded.adverse_reactions_summary,
                clinical_pharmacology = COALESCE(excluded.clinical_pharmacology, fda_drug_labels.clinical_pharmacology),
                clinical_studies = COALESCE(excluded.clinical_studies, fda_drug_labels.clinical_studies),
                dosage_and_administration = COALESCE(excluded.dosage_and_administration, fda_drug_labels.dosage_and_administration),
                effective_time = excluded.effective_time,
                is_soc_benchmark = CASE WHEN fda_drug_labels.is_soc_benchmark = 1 OR excluded.is_soc_benchmark = 1 THEN 1 ELSE 0 END,
                notes = CASE WHEN excluded.notes = '' THEN fda_drug_labels.notes ELSE excluded.notes END,
                fetched_at = excluded.fetched_at, updated_at = excluded.updated_at",
            params![
                l.id.to_string(), l.program_id.to_string(), l.asset_id.to_string(), set_id_norm,
                l.brand_name, l.generic_name, l.manufacturer, l.application_number, pharm_json, route_json,
                l.indications_and_usage, l.boxed_warning, i64::from(l.has_boxed_warning),
                l.warnings_and_cautions, l.adverse_reactions_summary, l.clinical_pharmacology,
                l.clinical_studies, l.dosage_and_administration, l.effective_time, i64::from(l.is_soc_benchmark),
                l.notes, l.fetched_at.to_rfc3339(), l.created_at.to_rfc3339(), l.updated_at.to_rfc3339(),
            ],
        )?;
        let sql = format!(
            "SELECT {SELECT_FDA_LABEL_COLS} FROM fda_drug_labels WHERE program_id = ?1 AND set_id = ?2"
        );
        self.query_opt(
            &sql,
            params![l.program_id.to_string(), set_id_norm],
            parse_fda_label_row,
        )?
        .ok_or_else(|| StorageError::InvalidData("missing upserted fda label".into()))
    }

    pub fn update_fda_label_meta(
        &self,
        id: FdaLabelId,
        is_soc_benchmark: bool,
        notes: &str,
        updated_at: DateTime<Utc>,
    ) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "UPDATE fda_drug_labels SET is_soc_benchmark = ?2, notes = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.to_string(), i64::from(is_soc_benchmark), notes, updated_at.to_rfc3339()],
        )? > 0)
    }

    pub fn delete_fda_label(&self, id: FdaLabelId) -> Result<bool, StorageError> {
        self.delete_by_key("fda_drug_labels", "id", &id.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::clinical_evidence::{
        ReadoutAnalysisPopulation, ReadoutArmResult, ReadoutEndpointType, ReadoutSource,
        TherapeuticArea,
    };
    use crate::domain::research::{ClinicalTrial, DrugModality, DrugProgram, ProgramStage};
    use chrono::NaiveDate;
    use rust_decimal::dec;

    fn setup_store() -> (Store, AssetId, DrugProgramId, ClinicalTrialId) {
        let store = Store::open_in_memory().unwrap();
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
        let (program_id, trial_id) = (DrugProgramId::new(), ClinicalTrialId::new());
        store
            .create_drug_program(&DrugProgram {
                id: program_id,
                asset_id,
                name: "BTEC-101".into(),
                modality: DrugModality::SmallMolecule,
                mechanism_of_action: "TYK2 inhibitor".into(),
                indication: "Psoriasis".into(),
                therapeutic_area: Some(TherapeuticArea::Immunology),
                stage: ProgramStage::Phase2,
                is_lead: true,
                partner_name: None,
                peak_sales_usd: Some(dec!(1_500_000_000)),
                probability_of_success: Some(dec!(30)),
                ownership_pct: Some(dec!(100)),
                peak_sales_multiple: Some(dec!(3)),
                source: "manual".into(),
                external_id: None,
                notes: String::new(),
                position: 0,
                created_at: now,
                updated_at: now,
            })
            .unwrap();
        store
            .create_clinical_trial(&ClinicalTrial {
                id: trial_id,
                asset_id,
                program_id: Some(program_id),
                nct_id: "NCT05000001".into(),
                brief_title: "Phase 2 Study".into(),
                phase: "PHASE2".into(),
                overall_status: "COMPLETED".into(),
                conditions: vec!["Psoriasis".into()],
                interventions: vec!["BTEC-101".into()],
                enrollment: Some(200),
                primary_completion_date: None,
                primary_completion_precision: None,
                completion_date: None,
                prev_status: None,
                prev_primary_completion_date: None,
                protocol: None,
                endpoint_hardness_override: None,
                source: "manual".into(),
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
        let readout = TrialReadout {
            id: TrialReadoutId::new(),
            trial_id,
            asset_id,
            program_id: Some(program_id),
            title: "Top-Line PASI75".into(),
            readout_date: NaiveDate::from_ymd_opt(2026, 6, 15),
            source: ReadoutSource::PressRelease,
            source_url: Some("https://example.com/pr".into()),
            is_interim: false,
            primary_endpoint_name: "PASI75 at Week 16".into(),
            endpoint_type: ReadoutEndpointType::Binary,
            analysis_population: ReadoutAnalysisPopulation::Itt,
            effect_size_label: "62% vs 18%".into(),
            hazard_ratio: None,
            ci_lower: Some(dec!(30.0)),
            ci_upper: Some(dec!(58.0)),
            p_value: Some(dec!(0.0001)),
            p_value_is_nominal: false,
            alpha_threshold: Some(dec!(0.05)),
            multiplicity_adjusted: true,
            primary_endpoint_met: Some(true),
            arms: vec![ReadoutArmResult {
                arm_name: "BTEC-101".into(),
                is_control: false,
                enrolled_n: Some(100),
                analyzed_n: Some(98),
                discontinued_n: Some(2),
                responder_n: Some(61),
                response_rate_pct: Some(dec!(62.2)),
                ..Default::default()
            }],
            raw_notes: "Clean primary hit.".into(),
            created_at: now,
            updated_at: now,
        };
        store.create_trial_readout(&readout).unwrap();
        let fetched = store.list_trial_readouts(trial_id).unwrap();
        assert_eq!(
            (
                fetched.len(),
                fetched[0].title.as_str(),
                fetched[0].arms.len()
            ),
            (1, "Top-Line PASI75", 1)
        );

        store
            .upsert_translational_assessment(&TranslationalAssessment {
                program_id,
                asset_id,
                species_homology_score: Some(4),
                species_homology_notes: "Humanized model".into(),
                pk_pd_engagement_score: Some(5),
                pk_pd_engagement_notes: ">90% IC90 coverage".into(),
                biomarker_bridge_score: Some(4),
                biomarker_bridge_notes: "pSTAT4 inhibition".into(),
                human_genetics_score: Some(5),
                human_genetics_notes: "TYK2 LoF protective".into(),
                safety_margin_score: Some(4),
                safety_margin_notes: "15x NOAEL".into(),
                updated_at: now,
            })
            .unwrap();
        assert_eq!(
            store
                .get_translational_assessment(program_id)
                .unwrap()
                .unwrap()
                .pk_pd_engagement_score,
            Some(5)
        );

        let label = FdaDrugLabel {
            id: FdaLabelId::new(),
            program_id,
            asset_id,
            set_id: "fda-set-999".into(),
            brand_name: "Sotyktu".into(),
            generic_name: "deucravacitinib".into(),
            manufacturer: Some("Bristol Myers Squibb".into()),
            application_number: Some("NDA214958".into()),
            pharm_class: vec!["Tyrosine Kinase 2 Inhibitor [EPC]".into()],
            route: vec!["ORAL".into()],
            indications_and_usage: Some("Plaque psoriasis".into()),
            boxed_warning: None,
            has_boxed_warning: false,
            warnings_and_cautions: Some("Infections".into()),
            adverse_reactions_summary: Some("URI".into()),
            clinical_pharmacology: None,
            clinical_studies: None,
            dosage_and_administration: None,
            effective_time: Some("20240901".into()),
            is_soc_benchmark: true,
            notes: "Approved TYK2 benchmark".into(),
            fetched_at: now,
            created_at: now,
            updated_at: now,
        };
        let saved1 = store.upsert_fda_label(&label).unwrap();
        let mut label2 = label;
        label2.id = FdaLabelId::new();
        label2.notes = String::new();
        let saved2 = store.upsert_fda_label(&label2).unwrap();
        assert_eq!(
            (
                saved1.id,
                saved2.notes.as_str(),
                store.list_program_fda_labels(program_id).unwrap().len()
            ),
            (saved2.id, "Approved TYK2 benchmark", 1)
        );
    }
}
