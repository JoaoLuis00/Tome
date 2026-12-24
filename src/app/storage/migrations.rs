use chrono::Utc;
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use crate::domain::alerts::default_alert_policies;
use crate::ids::{TrackedFundId, WatchlistId};

use super::{DEFAULT_WATCHLIST_NAME, StorageError};

pub(super) fn migrate(conn: &Connection) -> Result<(), StorageError> {
    let mut version: i64 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;

    if version < 1 {
        conn.execute_batch(
            "BEGIN IMMEDIATE;

            CREATE TABLE portfolios (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                base_currency TEXT NOT NULL
            );

            CREATE TABLE assets (
                id TEXT PRIMARY KEY,
                ticker TEXT NOT NULL,
                exchange TEXT NOT NULL,
                name TEXT NOT NULL,
                currency TEXT NOT NULL,
                asset_type TEXT NOT NULL,
                yahoo_symbol TEXT,
                isin TEXT,
                sector TEXT,
                industry TEXT,
                country TEXT,
                UNIQUE(ticker, exchange)
            );

            CREATE TABLE transactions (
                id TEXT PRIMARY KEY,
                portfolio_id TEXT NOT NULL REFERENCES portfolios(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE RESTRICT,
                date TEXT NOT NULL,
                kind TEXT NOT NULL,
                quantity TEXT,
                price TEXT,
                notes TEXT
            );

            CREATE INDEX idx_transactions_portfolio_order
                ON transactions(portfolio_id, date, id);
            CREATE INDEX idx_transactions_asset
                ON transactions(asset_id);

            CREATE TABLE price_cache (
                symbol TEXT PRIMARY KEY,
                price TEXT NOT NULL,
                as_of TEXT NOT NULL
            );

            PRAGMA user_version = 1;
            COMMIT;",
        )?;
        version = 1;
    }

    if version < 2 {
        conn.execute_batch(
            "BEGIN IMMEDIATE;

            ALTER TABLE transactions ADD COLUMN fee TEXT;
            ALTER TABLE transactions ADD COLUMN amount TEXT;
            ALTER TABLE transactions ADD COLUMN tax TEXT;
            ALTER TABLE transactions ADD COLUMN split_ratio TEXT;
            ALTER TABLE transactions ADD COLUMN fx_rate TEXT;

            PRAGMA user_version = 2;
            COMMIT;",
        )?;
        version = 2;
    }

    if version < 3 {
        conn.execute_batch(
            "BEGIN IMMEDIATE;

            ALTER TABLE price_cache ADD COLUMN quote_json TEXT;

            CREATE TABLE candle_cache (
                symbol TEXT NOT NULL,
                range_key TEXT NOT NULL,
                candles_json TEXT NOT NULL,
                as_of TEXT NOT NULL,
                PRIMARY KEY (symbol, range_key)
            );

            CREATE TABLE watchlist_items (
                asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
                position INTEGER NOT NULL DEFAULT 0,
                added_at TEXT NOT NULL
            );

            PRAGMA user_version = 3;
            COMMIT;",
        )?;
        version = 3;
    }

    if version < 4 {
        conn.execute_batch(
            "BEGIN IMMEDIATE;

            CREATE TABLE fundamentals_cache (
                symbol TEXT PRIMARY KEY,
                fundamentals_json TEXT NOT NULL,
                as_of TEXT NOT NULL
            );

            PRAGMA user_version = 4;
            COMMIT;",
        )?;
        version = 4;
    }

    if version < 5 {
        conn.execute_batch(
            "BEGIN IMMEDIATE;

            CREATE TABLE daily_price_cache (
                symbol TEXT NOT NULL,
                date TEXT NOT NULL,
                close TEXT NOT NULL,
                PRIMARY KEY (symbol, date)
            );

            CREATE TABLE daily_price_meta (
                symbol TEXT PRIMARY KEY,
                earliest_date TEXT NOT NULL,
                latest_date TEXT NOT NULL,
                as_of TEXT NOT NULL
            );

            PRAGMA user_version = 5;
            COMMIT;",
        )?;
        version = 5;
    }

    if version < 6 {
        let default_wl_id = WatchlistId::new().to_string();
        let now = Utc::now().to_rfc3339();
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE watchlists (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                position INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE watchlist_members (
                watchlist_id TEXT NOT NULL REFERENCES watchlists(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                position INTEGER NOT NULL DEFAULT 0,
                added_at TEXT NOT NULL,
                PRIMARY KEY (watchlist_id, asset_id)
            );

            CREATE TABLE asset_theses (
                asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
                stance TEXT NOT NULL,
                conviction TEXT NOT NULL,
                fair_value TEXT,
                body_md TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE TABLE research_notes (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                note_date TEXT NOT NULL,
                category TEXT NOT NULL,
                title TEXT NOT NULL,
                body_md TEXT NOT NULL DEFAULT '',
                filing_accession TEXT,
                program_id TEXT,
                catalyst_id TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_research_notes_asset_date
                ON research_notes(asset_id, note_date DESC, id DESC);

            CREATE TABLE analyst_ratings (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                firm TEXT NOT NULL,
                rating TEXT NOT NULL,
                action TEXT NOT NULL,
                price_target TEXT,
                prior_price_target TEXT,
                rating_date TEXT NOT NULL,
                source TEXT NOT NULL DEFAULT 'manual',
                external_id TEXT,
                notes TEXT,
                created_at TEXT NOT NULL
            );

            CREATE INDEX idx_analyst_ratings_asset_date
                ON analyst_ratings(asset_id, rating_date DESC, id DESC);

            CREATE UNIQUE INDEX idx_analyst_ratings_external
                ON analyst_ratings(asset_id, source, external_id)
                WHERE external_id IS NOT NULL;

            CREATE TABLE app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )?;

        tx.execute(
            "INSERT INTO watchlists (id, name, position, created_at)
             VALUES (?1, ?2, 0, ?3)",
            params![default_wl_id, DEFAULT_WATCHLIST_NAME, now],
        )?;
        tx.execute(
            "INSERT INTO watchlist_members (watchlist_id, asset_id, position, added_at)
             SELECT ?1, asset_id, position, added_at FROM watchlist_items",
            params![default_wl_id],
        )?;
        tx.execute_batch(
            "DROP TABLE watchlist_items;
            PRAGMA user_version = 6;",
        )?;
        tx.commit()?;
        version = 6;
    }

    if version < 7 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE asset_external_ids (
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                provider TEXT NOT NULL,
                external_id TEXT NOT NULL,
                metadata_json TEXT,
                synced_at TEXT NOT NULL,
                PRIMARY KEY (asset_id, provider)
            );

            CREATE TABLE sec_filings (
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                accession_number TEXT NOT NULL,
                form_type TEXT NOT NULL,
                category TEXT NOT NULL,
                filing_date TEXT NOT NULL,
                report_date TEXT,
                primary_document TEXT,
                description TEXT,
                sec_url TEXT NOT NULL,
                source TEXT NOT NULL DEFAULT 'sec_edgar',
                PRIMARY KEY (asset_id, accession_number)
            );

            CREATE INDEX idx_sec_filings_asset_date
                ON sec_filings(asset_id, filing_date DESC, accession_number DESC);
            CREATE INDEX idx_sec_filings_asset_category
                ON sec_filings(asset_id, category, filing_date DESC);

            CREATE TABLE biotech_financials (
                asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
                reporting_currency TEXT NOT NULL DEFAULT 'USD',
                cash_and_equivalents TEXT,
                marketable_securities TEXT,
                quarterly_operating_burn TEXT,
                rd_expense_ttm TEXT,
                shares_outstanding TEXT,
                shares_1y_ago TEXT,
                shares_3y_ago TEXT,
                period_end_date TEXT,
                xbrl_synced_at TEXT,
                override_cash TEXT,
                override_quarterly_burn TEXT,
                stated_runway_note TEXT,
                shelf_atm_notes TEXT,
                override_updated_at TEXT
            );

            PRAGMA user_version = 7;",
        )?;
        tx.commit()?;
        version = 7;
    }

    if version < 8 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE drug_programs (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                modality TEXT NOT NULL DEFAULT 'other',
                mechanism_of_action TEXT NOT NULL DEFAULT '',
                indication TEXT NOT NULL DEFAULT '',
                stage TEXT NOT NULL DEFAULT 'preclinical',
                is_lead INTEGER NOT NULL DEFAULT 0,
                partner_name TEXT,
                peak_sales_usd TEXT,
                probability_of_success TEXT,
                ownership_pct TEXT,
                peak_sales_multiple TEXT,
                source TEXT NOT NULL DEFAULT 'manual',
                external_id TEXT,
                notes TEXT NOT NULL DEFAULT '',
                position INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_drug_programs_asset
                ON drug_programs(asset_id, position, name);

            CREATE TABLE clinical_trials (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                program_id TEXT REFERENCES drug_programs(id) ON DELETE SET NULL,
                nct_id TEXT NOT NULL,
                brief_title TEXT NOT NULL DEFAULT '',
                phase TEXT NOT NULL DEFAULT '',
                overall_status TEXT NOT NULL DEFAULT '',
                conditions_json TEXT NOT NULL DEFAULT '[]',
                interventions_json TEXT NOT NULL DEFAULT '[]',
                enrollment INTEGER,
                primary_completion_date TEXT,
                primary_completion_precision TEXT,
                completion_date TEXT,
                prev_status TEXT,
                prev_primary_completion_date TEXT,
                source TEXT NOT NULL DEFAULT 'clinicaltrials_gov',
                external_id TEXT,
                last_synced_at TEXT,
                notes TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(asset_id, nct_id)
            );

            CREATE INDEX idx_clinical_trials_program
                ON clinical_trials(program_id);

            CREATE TABLE catalysts (
                id TEXT PRIMARY KEY,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                program_id TEXT REFERENCES drug_programs(id) ON DELETE SET NULL,
                trial_id TEXT REFERENCES clinical_trials(id) ON DELETE SET NULL,
                title TEXT NOT NULL,
                catalyst_type TEXT NOT NULL DEFAULT 'other',
                date_precision TEXT NOT NULL DEFAULT 'exact',
                target_date TEXT NOT NULL,
                date_label TEXT NOT NULL,
                impact TEXT NOT NULL DEFAULT 'medium',
                outcome TEXT NOT NULL DEFAULT 'upcoming',
                outcome_notes TEXT NOT NULL DEFAULT '',
                source TEXT NOT NULL DEFAULT 'manual',
                external_id TEXT,
                notes TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_catalysts_asset_date
                ON catalysts(asset_id, target_date ASC, created_at ASC);
            CREATE INDEX idx_catalysts_target_date
                ON catalysts(target_date ASC);
            CREATE INDEX idx_catalysts_program
                ON catalysts(program_id);
            CREATE INDEX idx_catalysts_trial
                ON catalysts(trial_id);

            PRAGMA user_version = 8;",
        )?;
        tx.commit()?;
        version = 8;
    }

    if version < 9 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE tracked_funds (
                id TEXT PRIMARY KEY,
                cik TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                short_name TEXT NOT NULL,
                category TEXT NOT NULL DEFAULT 'biotech_specialist',
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL
            );

            CREATE TABLE fund_13f_filings (
                id TEXT PRIMARY KEY,
                fund_id TEXT NOT NULL REFERENCES tracked_funds(id) ON DELETE CASCADE,
                accession_number TEXT NOT NULL,
                period_of_report TEXT NOT NULL,
                filing_date TEXT NOT NULL,
                is_amendment INTEGER NOT NULL DEFAULT 0,
                amendment_type TEXT,
                total_value_usd TEXT NOT NULL DEFAULT '0',
                synced_at TEXT NOT NULL,
                UNIQUE(fund_id, accession_number)
            );

            CREATE INDEX idx_fund_13f_filings_fund_period
                ON fund_13f_filings(fund_id, period_of_report DESC, filing_date DESC);

            CREATE TABLE fund_13f_holdings (
                filing_id TEXT NOT NULL REFERENCES fund_13f_filings(id) ON DELETE CASCADE,
                cusip TEXT NOT NULL,
                put_call TEXT NOT NULL DEFAULT 'equity',
                issuer_name TEXT NOT NULL,
                title_of_class TEXT NOT NULL DEFAULT '',
                shares TEXT NOT NULL,
                value_usd TEXT NOT NULL,
                asset_id TEXT REFERENCES assets(id) ON DELETE SET NULL,
                PRIMARY KEY (filing_id, cusip, put_call)
            );

            CREATE INDEX idx_fund_13f_holdings_cusip
                ON fund_13f_holdings(cusip);
            CREATE INDEX idx_fund_13f_holdings_asset
                ON fund_13f_holdings(asset_id);

            CREATE TABLE cusip_ticker_map (
                cusip TEXT PRIMARY KEY,
                ticker TEXT,
                exchange TEXT,
                figi TEXT,
                name TEXT,
                source TEXT NOT NULL DEFAULT 'openfigi',
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_cusip_ticker_map_ticker
                ON cusip_ticker_map(ticker);",
        )?;

        let now = Utc::now().to_rfc3339();
        const SEED_BIOTECH_FUNDS: &[(&str, &str, &str)] = &[
            ("0001263508", "Baker Bros. Advisors LP", "Baker Bros"),
            ("0001346824", "RA Capital Management, L.P.", "RA Capital"),
            ("0001224962", "Perceptive Advisors LLC", "Perceptive"),
            ("0001055951", "OrbiMed Advisors LLC", "OrbiMed"),
            ("0001493215", "RTW Investments, LP", "RTW"),
            (
                "0001009258",
                "Deerfield Management Company, L.P.",
                "Deerfield",
            ),
            ("0001583977", "Cormorant Asset Management, LP", "Cormorant"),
            ("0001587114", "EcoR1 Capital, LLC", "EcoR1"),
            ("0001056807", "BVF Inc.", "BVF"),
        ];
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO tracked_funds
                    (id, cik, name, short_name, category, enabled, created_at)
                 VALUES (?1, ?2, ?3, ?4, 'biotech_specialist', 1, ?5)",
            )?;
            for (cik, name, short_name) in SEED_BIOTECH_FUNDS {
                let id = TrackedFundId::new().to_string();
                stmt.execute(params![id, cik, name, short_name, &now])?;
            }
        }

        tx.execute_batch("PRAGMA user_version = 9;")?;
        tx.commit()?;
        version = 9;
    }

    if version < 10 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE asset_feeds (
                asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
                ir_rss_url TEXT,
                last_pr_synced_at TEXT,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE press_releases (
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                guid TEXT NOT NULL,
                source TEXT NOT NULL,
                title TEXT NOT NULL,
                url TEXT,
                published_at TEXT NOT NULL,
                is_material_pr INTEGER NOT NULL DEFAULT 0,
                fetched_at TEXT NOT NULL,
                PRIMARY KEY (asset_id, guid)
            );

            CREATE INDEX idx_press_releases_asset_published
                ON press_releases(asset_id, published_at DESC);

            CREATE TABLE alert_policies (
                alert_kind TEXT PRIMARY KEY,
                held_mode TEXT NOT NULL,
                watchlist_mode TEXT NOT NULL
            );

            CREATE TABLE notification_channels (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                config_json TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                last_sent_at TEXT,
                last_error TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE research_alerts (
                id TEXT PRIMARY KEY,
                asset_id TEXT REFERENCES assets(id) ON DELETE CASCADE,
                fund_id TEXT REFERENCES tracked_funds(id) ON DELETE CASCADE,
                scope TEXT NOT NULL,
                dedupe_key TEXT NOT NULL UNIQUE,
                kind TEXT NOT NULL,
                delivery_mode TEXT NOT NULL,
                severity TEXT NOT NULL,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                link_target TEXT,
                triggered_at TEXT NOT NULL,
                read_at TEXT,
                notified_at TEXT
            );

            CREATE INDEX idx_research_alerts_triggered
                ON research_alerts(triggered_at DESC);
            CREATE INDEX idx_research_alerts_unread
                ON research_alerts(read_at) WHERE read_at IS NULL;
            CREATE INDEX idx_research_alerts_digest_pending
                ON research_alerts(delivery_mode, notified_at);
            CREATE INDEX idx_research_alerts_asset
                ON research_alerts(asset_id) WHERE asset_id IS NOT NULL;
            CREATE INDEX idx_research_alerts_fund
                ON research_alerts(fund_id) WHERE fund_id IS NOT NULL;",
        )?;

        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO alert_policies (alert_kind, held_mode, watchlist_mode)
                 VALUES (?1, ?2, ?3)",
            )?;
            for policy in default_alert_policies() {
                stmt.execute(params![
                    policy.alert_kind.as_str(),
                    policy.held_mode.as_str(),
                    policy.watchlist_mode.as_str(),
                ])?;
            }
        }

        tx.execute_batch("PRAGMA user_version = 10;")?;
        tx.commit()?;
    }

    if version < 11 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "ALTER TABLE biotech_financials ADD COLUMN total_debt TEXT;
            ALTER TABLE biotech_financials ADD COLUMN override_debt TEXT;

            UPDATE research_notes
               SET program_id = NULL
             WHERE program_id IS NOT NULL
               AND program_id NOT IN (SELECT id FROM drug_programs);

            UPDATE research_notes
               SET catalyst_id = NULL
             WHERE catalyst_id IS NOT NULL
               AND catalyst_id NOT IN (SELECT id FROM catalysts);

            PRAGMA user_version = 11;",
        )?;
        tx.commit()?;
    }

    if version < 12 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "ALTER TABLE clinical_trials ADD COLUMN protocol_json TEXT;
            ALTER TABLE clinical_trials ADD COLUMN endpoint_hardness_override TEXT;

            CREATE TABLE clinical_trial_revisions (
                id TEXT PRIMARY KEY,
                trial_id TEXT NOT NULL REFERENCES clinical_trials(id) ON DELETE CASCADE,
                nct_id TEXT NOT NULL,
                detected_at TEXT NOT NULL,
                summary TEXT NOT NULL,
                amendments_json TEXT NOT NULL
            );

            CREATE INDEX idx_trial_revisions_trial_detected
                ON clinical_trial_revisions(trial_id, detected_at DESC);

            PRAGMA user_version = 12;",
        )?;
        tx.commit()?;
    }

    if version < 13 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE biological_targets (
                id TEXT PRIMARY KEY,
                hgnc_symbol TEXT NOT NULL,
                name TEXT NOT NULL,
                ensembl_id TEXT,
                uniprot_id TEXT,
                biotype TEXT,
                pathway TEXT,
                biology_summary TEXT NOT NULL DEFAULT '',
                open_targets_json TEXT,
                synced_at TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE UNIQUE INDEX idx_biological_targets_hgnc
                ON biological_targets(UPPER(hgnc_symbol));
            CREATE INDEX idx_biological_targets_ensembl
                ON biological_targets(ensembl_id);

            CREATE TABLE drug_program_targets (
                program_id TEXT NOT NULL REFERENCES drug_programs(id) ON DELETE CASCADE,
                target_id TEXT NOT NULL REFERENCES biological_targets(id) ON DELETE CASCADE,
                action_type TEXT NOT NULL DEFAULT 'inhibitor',
                notes TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                PRIMARY KEY (program_id, target_id)
            );

            CREATE INDEX idx_program_targets_target
                ON drug_program_targets(target_id);

            CREATE TABLE literature_papers (
                id TEXT PRIMARY KEY,
                external_key TEXT NOT NULL,
                asset_id TEXT REFERENCES assets(id) ON DELETE CASCADE,
                program_id TEXT REFERENCES drug_programs(id) ON DELETE SET NULL,
                target_id TEXT REFERENCES biological_targets(id) ON DELETE SET NULL,
                nct_id TEXT,
                pmid TEXT,
                pmcid TEXT,
                doi TEXT,
                source TEXT NOT NULL,
                title TEXT NOT NULL,
                authors TEXT NOT NULL DEFAULT '',
                journal TEXT,
                pub_year INTEGER,
                published_date TEXT,
                abstract_text TEXT,
                cited_by_count INTEGER NOT NULL DEFAULT 0,
                is_open_access INTEGER NOT NULL DEFAULT 0,
                is_preprint INTEGER NOT NULL DEFAULT 0,
                url TEXT,
                query_tag TEXT,
                preclinical_rigor_json TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_literature_asset ON literature_papers(asset_id);
            CREATE INDEX idx_literature_program ON literature_papers(program_id);
            CREATE INDEX idx_literature_target ON literature_papers(target_id);
            CREATE INDEX idx_literature_nct ON literature_papers(nct_id);
            CREATE UNIQUE INDEX idx_literature_scope_ext
                ON literature_papers(
                    external_key,
                    COALESCE(asset_id, ''),
                    COALESCE(program_id, ''),
                    COALESCE(target_id, '')
                );

            INSERT OR IGNORE INTO alert_policies (alert_kind, held_mode, watchlist_mode)
                VALUES ('class_read_through', 'instant_push', 'in_app');

            PRAGMA user_version = 13;",
        )?;
        tx.commit()?;
    }

    if version < 14 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "ALTER TABLE drug_programs ADD COLUMN therapeutic_area TEXT;

            CREATE TABLE trial_readouts (
                id TEXT PRIMARY KEY,
                trial_id TEXT NOT NULL REFERENCES clinical_trials(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                program_id TEXT REFERENCES drug_programs(id) ON DELETE SET NULL,
                title TEXT NOT NULL,
                readout_date TEXT,
                source TEXT NOT NULL DEFAULT 'manual',
                source_url TEXT,
                is_interim INTEGER NOT NULL DEFAULT 0,
                primary_endpoint_name TEXT NOT NULL DEFAULT '',
                endpoint_type TEXT NOT NULL DEFAULT 'other',
                analysis_population TEXT NOT NULL DEFAULT 'unknown',
                effect_size_label TEXT NOT NULL DEFAULT '',
                hazard_ratio TEXT,
                ci_lower TEXT,
                ci_upper TEXT,
                p_value TEXT,
                p_value_is_nominal INTEGER NOT NULL DEFAULT 0,
                alpha_threshold TEXT,
                multiplicity_adjusted INTEGER NOT NULL DEFAULT 0,
                primary_endpoint_met INTEGER,
                arms_json TEXT NOT NULL DEFAULT '[]',
                raw_notes TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_trial_readouts_trial ON trial_readouts(trial_id);
            CREATE INDEX idx_trial_readouts_asset ON trial_readouts(asset_id);
            CREATE INDEX idx_trial_readouts_program ON trial_readouts(program_id);

            CREATE TABLE program_translational_matrix (
                program_id TEXT PRIMARY KEY REFERENCES drug_programs(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                species_homology_score INTEGER,
                species_homology_notes TEXT NOT NULL DEFAULT '',
                pk_pd_engagement_score INTEGER,
                pk_pd_engagement_notes TEXT NOT NULL DEFAULT '',
                biomarker_bridge_score INTEGER,
                biomarker_bridge_notes TEXT NOT NULL DEFAULT '',
                human_genetics_score INTEGER,
                human_genetics_notes TEXT NOT NULL DEFAULT '',
                safety_margin_score INTEGER,
                safety_margin_notes TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_translational_asset ON program_translational_matrix(asset_id);

            CREATE TABLE fda_drug_labels (
                id TEXT PRIMARY KEY,
                program_id TEXT NOT NULL REFERENCES drug_programs(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                set_id TEXT NOT NULL,
                brand_name TEXT NOT NULL,
                generic_name TEXT NOT NULL DEFAULT '',
                manufacturer TEXT,
                application_number TEXT,
                pharm_class_json TEXT NOT NULL DEFAULT '[]',
                route_json TEXT NOT NULL DEFAULT '[]',
                indications_and_usage TEXT,
                boxed_warning TEXT,
                has_boxed_warning INTEGER NOT NULL DEFAULT 0,
                warnings_and_cautions TEXT,
                adverse_reactions_summary TEXT,
                effective_time TEXT,
                is_soc_benchmark INTEGER NOT NULL DEFAULT 0,
                notes TEXT NOT NULL DEFAULT '',
                fetched_at TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(program_id, set_id)
            );

            CREATE INDEX idx_fda_labels_program ON fda_drug_labels(program_id);
            CREATE INDEX idx_fda_labels_asset ON fda_drug_labels(asset_id);

            PRAGMA user_version = 14;",
        )?;
        tx.commit()?;
    }

    if version < 15 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "ALTER TABLE sec_filings ADD COLUMN items_json TEXT NOT NULL DEFAULT '[]';

            CREATE TABLE catalyst_rubrics (
                id TEXT PRIMARY KEY,
                catalyst_id TEXT NOT NULL UNIQUE REFERENCES catalysts(id) ON DELETE CASCADE,
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                program_id TEXT REFERENCES drug_programs(id) ON DELETE SET NULL,
                trial_id TEXT REFERENCES clinical_trials(id) ON DELETE SET NULL,
                min_delta_pp TEXT,
                max_hr TEXT,
                max_p_value TEXT,
                require_itt INTEGER NOT NULL DEFAULT 1,
                max_sae_rate_pct TEXT,
                max_ae_discontinuation_pct TEXT,
                max_dropout_imbalance_pp TEXT,
                action_on_hit TEXT NOT NULL DEFAULT '',
                action_on_mixed TEXT NOT NULL DEFAULT '',
                action_on_kill TEXT NOT NULL DEFAULT '',
                locked_manual_pos_pct TEXT,
                locked_evidence_pos_pct TEXT,
                notes TEXT NOT NULL DEFAULT '',
                locked_at TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_catalyst_rubrics_asset ON catalyst_rubrics(asset_id);
            CREATE INDEX idx_catalyst_rubrics_catalyst ON catalyst_rubrics(catalyst_id);

            CREATE TABLE catalyst_rubric_revisions (
                id TEXT PRIMARY KEY,
                rubric_id TEXT NOT NULL REFERENCES catalyst_rubrics(id) ON DELETE CASCADE,
                catalyst_id TEXT NOT NULL REFERENCES catalysts(id) ON DELETE CASCADE,
                changed_at TEXT NOT NULL,
                summary TEXT NOT NULL,
                softened_threshold INTEGER NOT NULL DEFAULT 0,
                days_before_catalyst INTEGER,
                post_readout INTEGER NOT NULL DEFAULT 0,
                diff_json TEXT NOT NULL DEFAULT '[]'
            );

            CREATE INDEX idx_rubric_revisions_rubric
                ON catalyst_rubric_revisions(rubric_id, changed_at DESC);

            INSERT OR IGNORE INTO alert_policies (alert_kind, held_mode, watchlist_mode)
                VALUES ('operational_convergence', 'instant_push', 'in_app');

            PRAGMA user_version = 15;",
        )?;
        tx.commit()?;
    }

    if version < 16 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "ALTER TABLE biological_targets ADD COLUMN directionality_verified TEXT;

            CREATE TABLE protocol_comparisons (
                id TEXT PRIMARY KEY,
                early_trial_id TEXT NOT NULL REFERENCES clinical_trials(id) ON DELETE CASCADE,
                pivotal_trial_id TEXT NOT NULL REFERENCES clinical_trials(id) ON DELETE CASCADE,
                translation_risk_score TEXT NOT NULL,
                risk_tier TEXT NOT NULL,
                result_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE INDEX idx_protocol_comparisons_early
                ON protocol_comparisons(early_trial_id, created_at DESC);
            CREATE INDEX idx_protocol_comparisons_pivotal
                ON protocol_comparisons(pivotal_trial_id, created_at DESC);

            CREATE TABLE trial_safety_profiles (
                trial_id TEXT PRIMARY KEY REFERENCES clinical_trials(id) ON DELETE CASCADE,
                nct_id TEXT NOT NULL,
                profile_json TEXT NOT NULL,
                fetched_at TEXT NOT NULL
            );

            CREATE TABLE curated_control_benchmarks (
                id TEXT PRIMARY KEY,
                program_id TEXT NOT NULL REFERENCES drug_programs(id) ON DELETE CASCADE,
                label TEXT NOT NULL,
                source_citation TEXT NOT NULL DEFAULT '',
                endpoint_name TEXT NOT NULL,
                timepoint_weeks TEXT,
                line_of_therapy TEXT NOT NULL DEFAULT '',
                control_rate_or_mean TEXT NOT NULL,
                control_sd TEXT,
                control_n INTEGER NOT NULL,
                is_binary_rate INTEGER NOT NULL DEFAULT 1,
                higher_is_better INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL
            );

            CREATE INDEX idx_control_benchmarks_program
                ON curated_control_benchmarks(program_id, created_at DESC);

            PRAGMA user_version = 16;",
        )?;
        tx.commit()?;
    }

    if version < 17 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "ALTER TABLE fda_drug_labels ADD COLUMN clinical_pharmacology TEXT;
            ALTER TABLE fda_drug_labels ADD COLUMN clinical_studies TEXT;
            ALTER TABLE fda_drug_labels ADD COLUMN dosage_and_administration TEXT;

            CREATE TABLE program_moa_attributes (
                program_id TEXT PRIMARY KEY REFERENCES drug_programs(id) ON DELETE CASCADE,
                engineered_fix_for_json TEXT NOT NULL DEFAULT '[]',
                differentiation_notes TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE TABLE chembl_target_cache (
                hgnc_symbol TEXT PRIMARY KEY,
                target_chembl_id TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                fetched_at TEXT NOT NULL
            );

            CREATE TABLE moa_hypotheses (
                id TEXT PRIMARY KEY,
                program_id TEXT UNIQUE REFERENCES drug_programs(id) ON DELETE CASCADE,
                target_id TEXT REFERENCES biological_targets(id) ON DELETE SET NULL,
                action_type TEXT,
                disease_cluster TEXT NOT NULL DEFAULT '',
                h_bio_prob TEXT NOT NULL,
                h_drug_prob TEXT NOT NULL,
                h_trial_prob TEXT NOT NULL,
                h_reg_prob TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_moa_hypotheses_shared
                ON moa_hypotheses(target_id, action_type, disease_cluster);

            CREATE TABLE hypothesis_updates (
                id TEXT PRIMARY KEY,
                hypothesis_id TEXT NOT NULL REFERENCES moa_hypotheses(id) ON DELETE CASCADE,
                factor_key TEXT NOT NULL,
                delta_log_odds TEXT NOT NULL,
                prior_prob TEXT NOT NULL,
                posterior_prob TEXT NOT NULL,
                event_label TEXT NOT NULL,
                rationale TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE INDEX idx_hypothesis_updates_hyp
                ON hypothesis_updates(hypothesis_id, created_at DESC);

            CREATE TABLE program_pk_pd_profiles (
                program_id TEXT PRIMARY KEY REFERENCES drug_programs(id) ON DELETE CASCADE,
                cmin_total_ng_ml TEXT,
                cmax_total_ng_ml TEXT,
                fu_plasma TEXT,
                mw_da TEXT,
                ic50_nm TEXT,
                ic90_nm TEXT,
                notes TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE TABLE program_cmc_checklists (
                program_id TEXT PRIMARY KEY REFERENCES drug_programs(id) ON DELETE CASCADE,
                modality TEXT NOT NULL,
                items_json TEXT NOT NULL DEFAULT '[]',
                updated_at TEXT NOT NULL
            );

            PRAGMA user_version = 17;",
        )?;
        tx.commit()?;
    }

    if version < 18 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE readout_endpoints (
                id TEXT PRIMARY KEY,
                nct_id TEXT NOT NULL,
                program_id TEXT,
                endpoint_name TEXT NOT NULL,
                hierarchy TEXT NOT NULL,
                endpoint_type TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_readout_endpoints_nct
                ON readout_endpoints(nct_id, created_at ASC);

            CREATE INDEX idx_readout_endpoints_program
                ON readout_endpoints(program_id);

            CREATE TABLE trial_baseline_vectors (
                nct_id TEXT PRIMARY KEY,
                program_id TEXT,
                label TEXT NOT NULL DEFAULT '',
                vector_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE competitive_matrix_sets (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                target_or_indication TEXT NOT NULL DEFAULT '',
                therapeutic_area TEXT NOT NULL DEFAULT 'oncology',
                entries_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX idx_competitive_matrix_sets_updated
                ON competitive_matrix_sets(updated_at DESC);

            CREATE TABLE program_commercial_models (
                program_id TEXT PRIMARY KEY,
                model_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE program_ip_exclusivity (
                program_id TEXT PRIMARY KEY,
                ip_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            PRAGMA user_version = 18;",
        )?;
        tx.commit()?;
    }

    if version < 19 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE program_pkpd_specs (
                program_id TEXT PRIMARY KEY,
                spec_json TEXT NOT NULL,
                pubchem_json TEXT,
                chembl_split_json TEXT,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE preclinical_study_audits (
                program_id TEXT PRIMARY KEY,
                input_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE program_translational_chains (
                program_id TEXT PRIMARY KEY,
                input_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE program_modality_audits (
                program_id TEXT PRIMARY KEY,
                input_json TEXT NOT NULL,
                escape_input_json TEXT,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE target_pathway_edges_cache (
                target_symbol TEXT PRIMARY KEY,
                edges_json TEXT NOT NULL,
                fetched_at TEXT NOT NULL
            );

            PRAGMA user_version = 19;",
        )?;
        tx.commit()?;
    }

    if version < 20 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE program_silent_conviction (
                program_id TEXT PRIMARY KEY,
                input_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE company_captable_forensics (
                ticker TEXT PRIMARY KEY,
                input_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE shockwave_event_scans (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                input_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE program_shelf_provenance (
                program_id TEXT PRIMARY KEY,
                input_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            PRAGMA user_version = 20;",
        )?;
        tx.commit()?;
    }

    if version < 21 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE sec_filing_documents (
                asset_id         TEXT NOT NULL,
                accession_number TEXT NOT NULL,
                doc_role         TEXT NOT NULL,
                doc_type         TEXT NOT NULL,
                filename         TEXT NOT NULL,
                description      TEXT,
                sec_url          TEXT NOT NULL,
                plain_text       TEXT NOT NULL,
                char_count       INTEGER NOT NULL,
                excerpt          TEXT NOT NULL DEFAULT '',
                fetched_at       TEXT NOT NULL,
                PRIMARY KEY (asset_id, accession_number, doc_role),
                FOREIGN KEY (asset_id, accession_number)
                    REFERENCES sec_filings(asset_id, accession_number)
                    ON DELETE CASCADE
            );

            CREATE INDEX idx_sec_filing_docs_asset
                ON sec_filing_documents(asset_id, fetched_at DESC);

            PRAGMA user_version = 21;",
        )?;
        tx.commit()?;
    }

    if version < 22 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE investment_scorecard_overrides (
                asset_id                TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                rule_key                TEXT NOT NULL,
                status_override         TEXT,
                rationale               TEXT NOT NULL DEFAULT '',
                named_competitors       TEXT,
                cross_moa_note          TEXT,
                acquirer_fit_note       TEXT,
                competing_p23_count     INTEGER,
                updated_at              TEXT NOT NULL,
                PRIMARY KEY (asset_id, rule_key)
            );

            CREATE INDEX idx_scorecard_overrides_asset
                ON investment_scorecard_overrides(asset_id);

            PRAGMA user_version = 22;",
        )?;
        tx.commit()?;
    }

    if version < 23 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE discovery_candidate_states (
                candidate_key TEXT PRIMARY KEY,
                ticker        TEXT,
                state         TEXT NOT NULL,
                snooze_until  TEXT,
                reason        TEXT NOT NULL DEFAULT '',
                updated_at    TEXT NOT NULL
            );

            CREATE TABLE discovery_13dg_cache (
                fund_id          TEXT NOT NULL REFERENCES tracked_funds(id) ON DELETE CASCADE,
                accession_number TEXT NOT NULL,
                fund_short_name  TEXT NOT NULL,
                form_type        TEXT NOT NULL,
                filing_date      TEXT NOT NULL,
                subject_company  TEXT NOT NULL,
                cusip            TEXT,
                ticker           TEXT,
                ownership_pct    TEXT,
                is_activist      INTEGER NOT NULL DEFAULT 0,
                sec_url          TEXT NOT NULL,
                fetched_at       TEXT NOT NULL,
                PRIMARY KEY (fund_id, accession_number)
            );

            CREATE INDEX idx_discovery_13dg_date
                ON discovery_13dg_cache(filing_date DESC);

            CREATE TABLE discovery_trial_inflections_cache (
                nct_id                  TEXT PRIMARY KEY,
                brief_title             TEXT NOT NULL,
                sponsor_name            TEXT NOT NULL,
                ticker                  TEXT,
                phase                   TEXT NOT NULL,
                overall_status          TEXT NOT NULL,
                inflection_kind         TEXT NOT NULL,
                conditions_json         TEXT NOT NULL DEFAULT '[]',
                interventions_json      TEXT NOT NULL DEFAULT '[]',
                enrollment              INTEGER,
                start_date              TEXT,
                primary_completion_date TEXT,
                allocation              TEXT,
                fetched_at              TEXT NOT NULL
            );

            CREATE INDEX idx_discovery_trials_pcd
                ON discovery_trial_inflections_cache(primary_completion_date ASC);

            PRAGMA user_version = 23;",
        )?;
        tx.commit()?;
    }

    if version < 24 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE issuer_ipo_cache (
                lookup_key       TEXT PRIMARY KEY,
                ticker           TEXT,
                cusip            TEXT,
                first_trade_date TEXT,
                source           TEXT NOT NULL,
                checked_at       TEXT NOT NULL
            );

            CREATE INDEX idx_issuer_ipo_ticker ON issuer_ipo_cache(ticker);
            CREATE INDEX idx_issuer_ipo_cusip  ON issuer_ipo_cache(cusip);

            PRAGMA user_version = 24;",
        )?;
        tx.commit()?;
    }

    if version < 25 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "ALTER TABLE discovery_13dg_cache ADD COLUMN subject_cik TEXT;

            CREATE TABLE sec_company_directory (
                ticker          TEXT PRIMARY KEY,
                cik             TEXT NOT NULL,
                title           TEXT NOT NULL,
                normalized_name TEXT NOT NULL,
                updated_at      TEXT NOT NULL
            );

            CREATE INDEX idx_sec_company_directory_cik
                ON sec_company_directory(cik);
            CREATE INDEX idx_sec_company_directory_norm
                ON sec_company_directory(normalized_name);

            CREATE TABLE discovery_pdufa_events (
                event_key        TEXT PRIMARY KEY,
                company_name     TEXT NOT NULL,
                ticker           TEXT,
                drug_name        TEXT,
                application_type TEXT,
                pdufa_date       TEXT NOT NULL,
                headline         TEXT NOT NULL,
                source           TEXT NOT NULL,
                source_url       TEXT,
                published_at     TEXT NOT NULL,
                fetched_at       TEXT NOT NULL
            );

            CREATE INDEX idx_discovery_pdufa_date
                ON discovery_pdufa_events(pdufa_date ASC);

            PRAGMA user_version = 25;",
        )?;
        tx.commit()?;
    }

    if version < 26 {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE discovery_conference_events (
                event_key         TEXT PRIMARY KEY,
                company_name      TEXT NOT NULL,
                ticker            TEXT,
                conference_name   TEXT NOT NULL,
                presentation_type TEXT,
                drug_name         TEXT,
                event_date        TEXT NOT NULL,
                date_precision    TEXT NOT NULL,
                date_label        TEXT NOT NULL,
                headline          TEXT NOT NULL,
                source            TEXT NOT NULL,
                source_url        TEXT,
                published_at      TEXT NOT NULL,
                fetched_at        TEXT NOT NULL
            );

            CREATE INDEX idx_discovery_conference_date
                ON discovery_conference_events(event_date ASC);

            PRAGMA user_version = 26;",
        )?;
        tx.commit()?;
    }

    Ok(())
}
