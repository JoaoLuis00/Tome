//! Phase 9C SQLite persistence (v20):
//! - `program_silent_conviction`: Silent Conviction Engine inputs per program
//! - `company_captable_forensics`: Apex Specialist Cap-Table Forensics inputs per ticker
//! - `shockwave_event_scans`: Saved Catalyst Readout Shockwave event scans
//! - `program_shelf_provenance`: Big Pharma Shelf-Arbitrage provenance inputs per program

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::domain::captable_forensics::CapTableForensicsInput;
use crate::domain::shockwave_arbitrage::{ShelfProvenanceInput, ShockwaveEventInput};
use crate::domain::silent_conviction::SilentConvictionInput;

use super::{StorageError, Store, from_json, parse_dt, to_json};

/// Persisted silent conviction signal bundle for a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSilentConviction {
    pub program_id: String,
    pub input: SilentConvictionInput,
    pub updated_at: DateTime<Utc>,
}

/// Persisted cap-table forensics input bundle keyed by normalized ticker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredCapTableForensics {
    pub ticker: String,
    pub input: CapTableForensicsInput,
    pub updated_at: DateTime<Utc>,
}

/// Persisted catalyst readout shockwave event scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredShockwaveScan {
    pub id: String,
    pub label: String,
    pub input: ShockwaveEventInput,
    pub updated_at: DateTime<Utc>,
}

/// Persisted Big Pharma shelf-arbitrage provenance input for a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredShelfProvenance {
    pub program_id: String,
    pub input: ShelfProvenanceInput,
    pub updated_at: DateTime<Utc>,
}

fn normalize_ticker(ticker: &str) -> String {
    ticker.trim().to_ascii_uppercase()
}

impl Store {
    // -----------------------------------------------------------------------
    // 1. Program Silent Conviction
    // -----------------------------------------------------------------------

    pub fn upsert_program_silent_conviction(
        &self,
        program_id: &str,
        input: &SilentConvictionInput,
    ) -> Result<StoredSilentConviction, StorageError> {
        let updated_at = self.upsert_json_doc(
            "program_silent_conviction",
            "program_id",
            program_id,
            "input_json",
            "updated_at",
            input,
        )?;
        Ok(StoredSilentConviction {
            program_id: program_id.to_string(),
            input: input.clone(),
            updated_at,
        })
    }

    pub fn get_program_silent_conviction(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredSilentConviction>, StorageError> {
        Ok(self
            .get_json_doc(
                "program_silent_conviction",
                "program_id",
                program_id,
                "input_json",
                "updated_at",
            )?
            .map(|(input, updated_at)| StoredSilentConviction {
                program_id: program_id.to_string(),
                input,
                updated_at,
            }))
    }

    pub fn delete_program_silent_conviction(&self, program_id: &str) -> Result<bool, StorageError> {
        self.delete_by_key("program_silent_conviction", "program_id", program_id)
    }

    // -----------------------------------------------------------------------
    // 2. Company Cap-Table Forensics
    // -----------------------------------------------------------------------

    pub fn upsert_company_captable_forensics(
        &self,
        ticker: &str,
        input: &CapTableForensicsInput,
    ) -> Result<StoredCapTableForensics, StorageError> {
        let norm_ticker = normalize_ticker(ticker);
        let updated_at = self.upsert_json_doc(
            "company_captable_forensics",
            "ticker",
            &norm_ticker,
            "input_json",
            "updated_at",
            input,
        )?;
        Ok(StoredCapTableForensics {
            ticker: norm_ticker,
            input: input.clone(),
            updated_at,
        })
    }

    pub fn get_company_captable_forensics(
        &self,
        ticker: &str,
    ) -> Result<Option<StoredCapTableForensics>, StorageError> {
        let norm_ticker = normalize_ticker(ticker);
        Ok(self
            .get_json_doc(
                "company_captable_forensics",
                "ticker",
                &norm_ticker,
                "input_json",
                "updated_at",
            )?
            .map(|(input, updated_at)| StoredCapTableForensics {
                ticker: norm_ticker,
                input,
                updated_at,
            }))
    }

    pub fn delete_company_captable_forensics(&self, ticker: &str) -> Result<bool, StorageError> {
        self.delete_by_key(
            "company_captable_forensics",
            "ticker",
            &normalize_ticker(ticker),
        )
    }

    // -----------------------------------------------------------------------
    // 3. Shockwave Event Scans
    // -----------------------------------------------------------------------

    pub fn upsert_shockwave_event_scan(
        &self,
        id: &str,
        label: &str,
        input: &ShockwaveEventInput,
    ) -> Result<StoredShockwaveScan, StorageError> {
        let now = Utc::now();
        let input_json = to_json(input)?;

        self.conn.execute(
            "INSERT INTO shockwave_event_scans (id, label, input_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
                label = excluded.label,
                input_json = excluded.input_json,
                updated_at = excluded.updated_at",
            params![id, label, input_json, now.to_rfc3339()],
        )?;

        Ok(StoredShockwaveScan {
            id: id.to_string(),
            label: label.to_string(),
            input: input.clone(),
            updated_at: now,
        })
    }

    pub fn get_shockwave_event_scan(
        &self,
        id: &str,
    ) -> Result<Option<StoredShockwaveScan>, StorageError> {
        let row = self
            .conn
            .query_row(
                "SELECT id, label, input_json, updated_at
                 FROM shockwave_event_scans
                 WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;

        let Some((scan_id, label, input_json, updated_str)) = row else {
            return Ok(None);
        };
        Ok(Some(StoredShockwaveScan {
            id: scan_id,
            label,
            input: from_json(&input_json)?,
            updated_at: parse_dt(&updated_str)?,
        }))
    }

    pub fn list_shockwave_event_scans(&self) -> Result<Vec<StoredShockwaveScan>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, label, input_json, updated_at
             FROM shockwave_event_scans
             ORDER BY updated_at DESC, id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;

        let mut out = Vec::new();
        for row in rows {
            let (id, label, input_json, updated_str) = row?;
            out.push(StoredShockwaveScan {
                id,
                label,
                input: from_json(&input_json)?,
                updated_at: parse_dt(&updated_str)?,
            });
        }
        Ok(out)
    }

    pub fn delete_shockwave_event_scan(&self, id: &str) -> Result<bool, StorageError> {
        self.delete_by_key("shockwave_event_scans", "id", id)
    }

    // -----------------------------------------------------------------------
    // 4. Program Shelf Provenance
    // -----------------------------------------------------------------------

    pub fn upsert_program_shelf_provenance(
        &self,
        program_id: &str,
        input: &ShelfProvenanceInput,
    ) -> Result<StoredShelfProvenance, StorageError> {
        let updated_at = self.upsert_json_doc(
            "program_shelf_provenance",
            "program_id",
            program_id,
            "input_json",
            "updated_at",
            input,
        )?;
        Ok(StoredShelfProvenance {
            program_id: program_id.to_string(),
            input: input.clone(),
            updated_at,
        })
    }

    pub fn get_program_shelf_provenance(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredShelfProvenance>, StorageError> {
        Ok(self
            .get_json_doc(
                "program_shelf_provenance",
                "program_id",
                program_id,
                "input_json",
                "updated_at",
            )?
            .map(|(input, updated_at)| StoredShelfProvenance {
                program_id: program_id.to_string(),
                input,
                updated_at,
            }))
    }

    pub fn delete_program_shelf_provenance(&self, program_id: &str) -> Result<bool, StorageError> {
        self.delete_by_key("program_shelf_provenance", "program_id", program_id)
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use rust_decimal::dec;

    use crate::domain::captable_forensics::CapTableForensicsInput;
    use crate::domain::research::{DrugModality, ProgramStage};
    use crate::domain::shockwave_arbitrage::{
        DeliveryPkProfile, ReadoutOutcome, ShelfProvenanceInput, ShockwaveEventInput,
        ShockwavePeerInput, TargetPathwayOverlap,
    };
    use crate::domain::silent_conviction::SilentConvictionInput;

    use super::*;

    #[test]
    fn asymmetric_alpha_migration_v20_and_crud_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(
            version >= 20,
            "expected schema version >= 20, got {version}"
        );

        // 1. program_silent_conviction
        let pid = "prog-9c-1";
        assert!(store.get_program_silent_conviction(pid).unwrap().is_none());
        let sc_input = SilentConvictionInput {
            program_name: "ALPH-101".into(),
            sponsor_name: "Alpha Bio".into(),
            as_of_date: NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
            pivotal_readout_date: Some(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap()),
            trials: vec![],
            trial_deltas: vec![],
            academic_works: vec![],
            job_postings: vec![],
            patents: vec![],
        };
        store
            .upsert_program_silent_conviction(pid, &sc_input)
            .unwrap();
        let loaded_sc = store.get_program_silent_conviction(pid).unwrap().unwrap();
        assert_eq!(loaded_sc.program_id, pid);
        assert_eq!(loaded_sc.input, sc_input);
        assert!(store.delete_program_silent_conviction(pid).unwrap());
        assert!(!store.delete_program_silent_conviction(pid).unwrap());
        assert!(store.get_program_silent_conviction(pid).unwrap().is_none());

        // 2. company_captable_forensics (normalizes ticker to uppercase)
        assert!(
            store
                .get_company_captable_forensics("bioc")
                .unwrap()
                .is_none()
        );
        let cap_input = CapTableForensicsInput {
            ticker: "BIOC".into(),
            basic_shares_outstanding: dec!(50_000_000),
            holdings: vec![],
            financings: vec![],
            insider_buys: vec![],
            cic_8k_events: vec![],
        };
        store
            .upsert_company_captable_forensics(" bioc ", &cap_input)
            .unwrap();
        let loaded_cap = store
            .get_company_captable_forensics("BIOC")
            .unwrap()
            .unwrap();
        assert_eq!(loaded_cap.ticker, "BIOC");
        assert_eq!(loaded_cap.input, cap_input);
        assert!(store.delete_company_captable_forensics("bioc").unwrap());
        assert!(
            store
                .get_company_captable_forensics("BIOC")
                .unwrap()
                .is_none()
        );

        // 3. shockwave_event_scans
        assert!(store.list_shockwave_event_scans().unwrap().is_empty());
        let sw_input = ShockwaveEventInput {
            event_ticker: "FAIL".into(),
            event_program: "FAIL-1".into(),
            target: "TYK2".into(),
            pathway: "JAK-STAT".into(),
            indication: "Psoriasis".into(),
            outcome: ReadoutOutcome::OffTargetSafetyBlowup,
            event_modality: DrugModality::SmallMolecule,
            event_delivery_pk: DeliveryPkProfile::OralSystemic,
            event_selectivity_ratio: Some(dec!(5)),
            failure_mechanism_notes: Some("JAK2 off-target cytopenia".into()),
            peers: vec![ShockwavePeerInput {
                ticker: "PEER".into(),
                company_name: "Peer Therapeutics".into(),
                program_name: "PEER-2".into(),
                target: "TYK2".into(),
                pathway: "JAK-STAT".into(),
                indication: "Psoriasis".into(),
                modality: DrugModality::SmallMolecule,
                delivery_pk: DeliveryPkProfile::OralSystemic,
                target_overlap: TargetPathwayOverlap::SameTargetDistinctBinding,
                stock_drawdown_pct: dec!(-25),
                selectivity_ratio: Some(dec!(500)),
                differentiation_notes: vec!["Allosteric JH2 binder".into()],
            }],
        };
        store
            .upsert_shockwave_event_scan("scan-1", "TYK2 Safety Shockwave", &sw_input)
            .unwrap();
        store
            .upsert_shockwave_event_scan("scan-2", "TYK2 Update", &sw_input)
            .unwrap();
        let fetched = store.get_shockwave_event_scan("scan-1").unwrap().unwrap();
        assert_eq!(fetched.label, "TYK2 Safety Shockwave");
        assert_eq!(fetched.input, sw_input);
        let listed = store.list_shockwave_event_scans().unwrap();
        assert_eq!(listed.len(), 2);
        assert!(store.delete_shockwave_event_scan("scan-1").unwrap());
        assert!(!store.delete_shockwave_event_scan("scan-1").unwrap());
        assert_eq!(store.list_shockwave_event_scans().unwrap().len(), 1);

        // 4. program_shelf_provenance
        assert!(store.get_program_shelf_provenance(pid).unwrap().is_none());
        let shelf_input = ShelfProvenanceInput {
            current_ticker: "NEWT".into(),
            current_sponsor: "NewCo Bio".into(),
            program_name: "NEWT-400".into(),
            inchikey: Some("BSYNRYMUTXBXSQ-UHFFFAOYSA-N".into()),
            synonyms: vec!["PF-06821497".into()],
            prior_trials: vec![],
            patent_transfers: vec![],
            current_stage: ProgramStage::Phase2,
            highest_derisked_phase_at_shelving: Some(ProgramStage::Phase2),
            shelving_notes: vec!["Strategic reprioritization after merger".into()],
            is_focused_biotech_acquirer: true,
            upfront_deal_value_usd_m: Some(dec!(25)),
        };
        store
            .upsert_program_shelf_provenance(pid, &shelf_input)
            .unwrap();
        let loaded_shelf = store.get_program_shelf_provenance(pid).unwrap().unwrap();
        assert_eq!(loaded_shelf.program_id, pid);
        assert_eq!(loaded_shelf.input, shelf_input);
        assert!(store.delete_program_shelf_provenance(pid).unwrap());
        assert!(store.get_program_shelf_provenance(pid).unwrap().is_none());
    }
}
