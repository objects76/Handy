use anyhow::{anyhow, Result};
use chrono::{DateTime, Local, Utc};
use log::{debug, error, info, warn};
use rusqlite::{params, Connection};
use rusqlite_migration::{MigrationDefinitionError, Migrations, M};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::fs;
use std::path::PathBuf;
use tauri::AppHandle;
use tauri_specta::Event;

use crate::dictation_state::DictationState;
use crate::language_detection::{LanguageDecision, LanguageSource};
use crate::managers::transcription::Transcription;
use crate::settings::{get_settings, RecordingRetentionPeriod};

/// Database migrations for transcription history.
/// Each migration is applied in order. The library tracks which migrations
/// have been applied using SQLite's user_version pragma.
///
/// Note: For users upgrading from tauri-plugin-sql, migrate_from_tauri_plugin_sql()
/// converts the old _sqlx_migrations table tracking to the user_version pragma,
/// ensuring migrations don't re-run on existing databases.
static MIGRATIONS: &[M] = &[
    M::up(
        "CREATE TABLE IF NOT EXISTS transcription_history (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_name TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            saved BOOLEAN NOT NULL DEFAULT 0,
            title TEXT NOT NULL,
            transcription_text TEXT NOT NULL
        );",
    ),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_processed_text TEXT;"),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_process_prompt TEXT;"),
    M::up("ALTER TABLE transcription_history ADD COLUMN post_process_requested BOOLEAN NOT NULL DEFAULT 0;"),
];

/// Nullable columns added outside [`MIGRATIONS`]; see
/// [`HistoryManager::apply_migrations`].
const ADDED_COLUMNS: &[&str] = &[
    "source_name",
    "language",
    "language_source",
    "raw_text",
    "dictation_state",
];

/// Every column a [`HistoryEntry`] is read from.
const ENTRY_COLUMNS: &str = "id, file_name, timestamp, saved, title, transcription_text, \
    post_processed_text, post_process_prompt, post_process_requested, source_name, language, \
    language_source, raw_text, dictation_state";

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct PaginatedHistory {
    pub entries: Vec<HistoryEntry>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
#[serde(tag = "action")]
pub enum HistoryUpdatePayload {
    #[serde(rename = "added")]
    Added { entry: HistoryEntry },
    #[serde(rename = "updated")]
    Updated { entry: HistoryEntry },
    #[serde(rename = "deleted")]
    Deleted { id: i64 },
    #[serde(rename = "toggled")]
    Toggled { id: i64 },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Type)]
pub struct HistoryEntry {
    pub id: i64,
    pub file_name: String,
    pub timestamp: i64,
    pub saved: bool,
    pub title: String,
    pub transcription_text: String,
    pub post_processed_text: Option<String>,
    pub post_process_prompt: Option<String>,
    pub post_process_requested: bool,
    /// The name of the file this entry was transcribed from; `None` for a
    /// dictation.
    pub source_name: Option<String>,
    /// The language it was transcribed in, when known.
    pub language: Option<String>,
    /// How that language was chosen; `None` before it was recorded.
    pub language_source: Option<LanguageSource>,
    /// What the model returned, before Handy corrected it into
    /// `transcription_text`; `None` before it was recorded.
    pub raw_text: Option<String>,
    /// How it was dictated; `None` for a file, or before it was recorded.
    pub dictation_state: Option<DictationState>,
}

pub struct HistoryManager {
    app_handle: AppHandle,
    recordings_dir: PathBuf,
    db_path: PathBuf,
}

/// A transcription's language as its two columns.
fn split_language(language: Option<LanguageDecision>) -> (Option<String>, Option<LanguageSource>) {
    match language {
        Some(decision) => (decision.language, Some(decision.source)),
        None => (None, None),
    }
}

impl HistoryManager {
    pub fn new(app_handle: &AppHandle) -> Result<Self> {
        // Create recordings directory in app data dir
        let app_data_dir = crate::portable::app_data_dir(app_handle)?;
        let recordings_dir = app_data_dir.join("recordings");
        let db_path = app_data_dir.join("history.db");

        // Ensure recordings directory exists
        if !recordings_dir.exists() {
            fs::create_dir_all(&recordings_dir)?;
            debug!("Created recordings directory: {:?}", recordings_dir);
        }

        let manager = Self {
            app_handle: app_handle.clone(),
            recordings_dir,
            db_path,
        };

        // Initialize database and run migrations synchronously
        manager.init_database()?;

        Ok(manager)
    }

    fn init_database(&self) -> Result<()> {
        info!("Initializing database at {:?}", self.db_path);

        let mut conn = Connection::open(&self.db_path)?;

        // Handle migration from tauri-plugin-sql to rusqlite_migration
        // tauri-plugin-sql used _sqlx_migrations table, rusqlite_migration uses user_version pragma
        self.migrate_from_tauri_plugin_sql(&conn)?;

        // Validate migrations in debug builds
        #[cfg(debug_assertions)]
        Migrations::new(MIGRATIONS.to_vec())
            .validate()
            .expect("Invalid migrations");

        // Get current version before migration
        let version_before: i32 =
            conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        debug!("Database version before migration: {}", version_before);

        Self::apply_migrations(&mut conn)?;

        // Get version after migration
        let version_after: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;

        if version_after > version_before {
            info!(
                "Database migrated from version {} to {}",
                version_before, version_after
            );
        } else {
            debug!("Database already at latest version {}", version_after);
        }

        Ok(())
    }

    /// Bring the schema up to date. A newer Handy's database opens as is:
    /// migrations only add columns, and every query names its columns.
    fn apply_migrations(conn: &mut Connection) -> Result<()> {
        match Migrations::new(MIGRATIONS.to_vec()).to_latest(conn) {
            Err(rusqlite_migration::Error::MigrationDefinition(
                MigrationDefinitionError::DatabaseTooFarAhead,
            )) => {
                warn!("history.db is from a newer version of Handy; opening it without migrating")
            }
            other => other?,
        }

        // Not a migration: a higher user_version makes released builds refuse
        // the database, while an extra nullable column is invisible to them.
        for column in ADDED_COLUMNS {
            if !Self::has_column(conn, column)? {
                conn.execute(
                    &format!("ALTER TABLE transcription_history ADD COLUMN {column} TEXT"),
                    [],
                )?;
                info!("Added the {column} column to transcription history");
            }
        }

        Ok(())
    }

    fn has_column(conn: &Connection, name: &str) -> Result<bool> {
        Ok(conn.query_row(
            "SELECT COUNT(*) > 0 FROM pragma_table_info('transcription_history') WHERE name = ?1",
            [name],
            |row| row.get(0),
        )?)
    }

    /// Migrate from tauri-plugin-sql's migration tracking to rusqlite_migration's.
    /// tauri-plugin-sql used a _sqlx_migrations table, while rusqlite_migration uses
    /// SQLite's user_version pragma. This function checks if the old system was in use
    /// and sets the user_version accordingly so migrations don't re-run.
    fn migrate_from_tauri_plugin_sql(&self, conn: &Connection) -> Result<()> {
        // Check if the old _sqlx_migrations table exists
        let has_sqlx_migrations: bool = conn
            .query_row(
                "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='_sqlx_migrations'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(false);

        if !has_sqlx_migrations {
            return Ok(());
        }

        // Check current user_version
        let current_version: i32 =
            conn.pragma_query_value(None, "user_version", |row| row.get(0))?;

        if current_version > 0 {
            // Already migrated to rusqlite_migration system
            return Ok(());
        }

        // Get the highest version from the old migrations table
        let old_version: i32 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        if old_version > 0 {
            info!(
                "Migrating from tauri-plugin-sql (version {}) to rusqlite_migration",
                old_version
            );

            // Set user_version to match the old migration state
            conn.pragma_update(None, "user_version", old_version)?;

            // Optionally drop the old migrations table (keeping it doesn't hurt)
            // conn.execute("DROP TABLE IF EXISTS _sqlx_migrations", [])?;

            info!(
                "Migration tracking converted: user_version set to {}",
                old_version
            );
        }

        Ok(())
    }

    fn get_connection(&self) -> Result<Connection> {
        Ok(Connection::open(&self.db_path)?)
    }

    fn map_history_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
        Ok(HistoryEntry {
            id: row.get("id")?,
            file_name: row.get("file_name")?,
            timestamp: row.get("timestamp")?,
            saved: row.get("saved")?,
            title: row.get("title")?,
            transcription_text: row.get("transcription_text")?,
            post_processed_text: row.get("post_processed_text")?,
            post_process_prompt: row.get("post_process_prompt")?,
            post_process_requested: row.get("post_process_requested")?,
            source_name: row.get("source_name")?,
            language: row.get("language")?,
            language_source: row
                .get::<_, Option<String>>("language_source")?
                .as_deref()
                .and_then(LanguageSource::parse),
            raw_text: row.get("raw_text")?,
            dictation_state: row
                .get::<_, Option<String>>("dictation_state")?
                .and_then(|state| serde_json::from_str(&state).ok()),
        })
    }

    pub fn recordings_dir(&self) -> &std::path::Path {
        &self.recordings_dir
    }

    /// Save a new history entry to the database.
    /// The WAV file should already have been written to the recordings directory.
    pub fn save_entry(
        &self,
        file_name: String,
        transcription: Transcription,
        dictation_state: DictationState,
        post_process_requested: bool,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
    ) -> Result<HistoryEntry> {
        let (language, language_source) = split_language(transcription.language);
        let entry = self.insert_entry(HistoryEntry {
            file_name,
            transcription_text: transcription.text,
            post_processed_text,
            post_process_prompt,
            post_process_requested,
            language,
            language_source,
            raw_text: transcription.raw_text,
            dictation_state: Some(dictation_state),
            ..Default::default()
        })?;

        self.cleanup_old_entries()?;

        Ok(entry)
    }

    /// Save the entry for a file whose audio is already at `file_name`.
    /// Retention never removes it (only deleting it does); never
    /// post-processed.
    pub fn save_file_entry(&self, file_name: String, source_name: String) -> Result<HistoryEntry> {
        self.insert_entry(HistoryEntry {
            file_name,
            source_name: Some(source_name),
            ..Default::default()
        })
    }

    /// Insert `entry`, filling in its id, time and title, and announce it.
    fn insert_entry(&self, mut entry: HistoryEntry) -> Result<HistoryEntry> {
        entry.timestamp = Utc::now().timestamp();
        entry.title = self.format_timestamp_title(entry.timestamp);
        let dictation_state = entry
            .dictation_state
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;

        let conn = self.get_connection()?;
        conn.execute(
            "INSERT INTO transcription_history (
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested,
                source_name,
                language,
                language_source,
                raw_text,
                dictation_state
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                &entry.file_name,
                entry.timestamp,
                entry.saved,
                &entry.title,
                &entry.transcription_text,
                &entry.post_processed_text,
                &entry.post_process_prompt,
                entry.post_process_requested,
                &entry.source_name,
                &entry.language,
                entry.language_source.map(LanguageSource::as_str),
                &entry.raw_text,
                dictation_state,
            ],
        )?;
        entry.id = conn.last_insert_rowid();

        debug!("Saved history entry with id {}", entry.id);

        // Emit typed event for real-time frontend updates
        self.emit_update(HistoryUpdatePayload::Added {
            entry: entry.clone(),
        });

        Ok(entry)
    }

    /// Update an existing history entry with new transcription results (used by retry).
    pub fn update_transcription(
        &self,
        id: i64,
        transcription: Transcription,
        post_processed_text: Option<String>,
        post_process_prompt: Option<String>,
    ) -> Result<HistoryEntry> {
        let (language, language_source) = split_language(transcription.language);
        let conn = self.get_connection()?;
        conn.execute(
            "UPDATE transcription_history
             SET transcription_text = ?1,
                 post_processed_text = ?2,
                 post_process_prompt = ?3,
                 language = ?4,
                 language_source = ?5,
                 raw_text = ?6
             WHERE id = ?7",
            params![
                transcription.text,
                post_processed_text,
                post_process_prompt,
                language,
                language_source.map(LanguageSource::as_str),
                transcription.raw_text,
                id
            ],
        )?;

        let entry = Self::query_entry(&conn, "WHERE id = ?1", [id])?
            .ok_or_else(|| anyhow!("History entry {} not found", id))?;

        debug!("Updated transcription for history entry {}", id);

        self.emit_update(HistoryUpdatePayload::Updated {
            entry: entry.clone(),
        });

        Ok(entry)
    }

    /// Adds to the state of entry `id` what was only known once it was saved.
    pub fn update_dictation_state(
        &self,
        id: i64,
        change: impl FnOnce(&mut DictationState),
    ) -> Result<()> {
        let conn = self.get_connection()?;
        // `None` if the user has deleted it by now.
        if let Some(entry) = Self::update_dictation_state_with_conn(&conn, id, change)? {
            self.emit_update(HistoryUpdatePayload::Updated { entry });
        }
        Ok(())
    }

    fn update_dictation_state_with_conn(
        conn: &Connection,
        id: i64,
        change: impl FnOnce(&mut DictationState),
    ) -> Result<Option<HistoryEntry>> {
        let Some(mut entry) = Self::query_entry(conn, "WHERE id = ?1", [id])? else {
            return Ok(None);
        };
        let state = entry.dictation_state.get_or_insert_default();
        change(state);
        conn.execute(
            "UPDATE transcription_history SET dictation_state = ?1 WHERE id = ?2",
            params![serde_json::to_string(state)?, id],
        )?;
        Ok(Some(entry))
    }

    pub fn cleanup_old_entries(&self) -> Result<()> {
        const DAY_SECS: i64 = 24 * 60 * 60;

        let settings = get_settings(&self.app_handle);
        let days = match settings.recording_retention_period {
            RecordingRetentionPeriod::Never => return Ok(()),
            RecordingRetentionPeriod::PreserveLimit => {
                return self.delete_old_entries(settings.history_limit, i64::MAX);
            }
            RecordingRetentionPeriod::Days3 => 3,
            RecordingRetentionPeriod::Weeks2 => 14,
            RecordingRetentionPeriod::Months3 => 90, // approximate
        };
        self.delete_old_entries(0, Utc::now().timestamp() - days * DAY_SECS)
    }

    /// How many entries a `history_limit` of `limit` would delete.
    pub fn count_over_limit(&self, limit: usize) -> Result<usize> {
        let settings = get_settings(&self.app_handle);
        if settings.recording_retention_period != RecordingRetentionPeriod::PreserveLimit {
            return Ok(0);
        }
        Ok(Self::old_entries(&self.get_connection()?, limit, i64::MAX)?.len())
    }

    /// The unsaved dictations from before `cutoff`, except the `keep` newest.
    /// Transcribed files are only ever deleted explicitly, and don't count
    /// toward `keep`.
    fn old_entries(conn: &Connection, keep: usize, cutoff: i64) -> Result<Vec<HistoryEntry>> {
        Self::query_entries(
            conn,
            "WHERE saved = 0 AND source_name IS NULL AND timestamp < ?1
             ORDER BY timestamp DESC, id DESC LIMIT -1 OFFSET ?2",
            params![cutoff, keep as i64],
        )
    }

    fn delete_old_entries(&self, keep: usize, cutoff: i64) -> Result<()> {
        let conn = self.get_connection()?;
        let entries = Self::old_entries(&conn, keep, cutoff)?;
        for entry in &entries {
            self.delete_entry_and_file(&conn, entry)?;
        }
        if !entries.is_empty() {
            debug!("Cleaned up {} old history entries", entries.len());
        }
        Ok(())
    }

    fn delete_entry_and_file(&self, conn: &Connection, entry: &HistoryEntry) -> Result<()> {
        conn.execute(
            "DELETE FROM transcription_history WHERE id = ?1",
            params![entry.id],
        )?;
        let path = self.get_audio_file_path(&entry.file_name);
        if path.exists() {
            if let Err(e) = fs::remove_file(&path) {
                error!("Failed to delete audio file {}: {}", entry.file_name, e);
            }
        }
        Ok(())
    }

    /// The entries that `clauses` (everything after FROM) select.
    fn query_entries(
        conn: &Connection,
        clauses: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<HistoryEntry>> {
        let mut stmt = conn.prepare(&format!(
            "SELECT {ENTRY_COLUMNS} FROM transcription_history {clauses}"
        ))?;
        let entries = stmt
            .query_map(params, Self::map_history_entry)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(entries)
    }

    fn query_entry(
        conn: &Connection,
        clauses: &str,
        params: impl rusqlite::Params,
    ) -> Result<Option<HistoryEntry>> {
        Ok(Self::query_entries(conn, clauses, params)?
            .into_iter()
            .next())
    }

    fn emit_update(&self, payload: HistoryUpdatePayload) {
        if let Err(e) = payload.emit(&self.app_handle) {
            error!("Failed to emit history-updated event: {}", e);
        }
    }

    /// Entries newest first, from before the `cursor` id if there is one.
    pub async fn get_history_entries(
        &self,
        cursor: Option<i64>,
        limit: Option<usize>,
    ) -> Result<PaginatedHistory> {
        let conn = self.get_connection()?;
        let limit = limit.map(|l| l.min(100));
        // One more than asked for tells whether there are more.
        let fetch_count = limit.map_or(-1, |limit| limit as i64 + 1);
        let mut entries = Self::query_entries(
            &conn,
            "WHERE id < ?1 ORDER BY id DESC LIMIT ?2",
            params![cursor.unwrap_or(i64::MAX), fetch_count],
        )?;

        let has_more = limit.is_some_and(|limit| entries.len() > limit);
        if has_more {
            entries.pop();
        }

        Ok(PaginatedHistory { entries, has_more })
    }

    #[cfg(test)]
    fn get_latest_entry_with_conn(conn: &Connection) -> Result<Option<HistoryEntry>> {
        Self::query_entry(conn, "ORDER BY timestamp DESC, id DESC LIMIT 1", [])
    }

    /// Get the latest dictation with non-empty transcription text. Files are
    /// left out: a long file's transcript is never the "last transcript".
    pub fn get_latest_completed_entry(&self) -> Result<Option<HistoryEntry>> {
        let conn = self.get_connection()?;
        Self::get_latest_completed_entry_with_conn(&conn)
    }

    fn get_latest_completed_entry_with_conn(conn: &Connection) -> Result<Option<HistoryEntry>> {
        Self::query_entry(
            conn,
            "WHERE transcription_text != '' AND source_name IS NULL
             ORDER BY timestamp DESC, id DESC LIMIT 1",
            [],
        )
    }

    /// The newest `limit` dictations with text from before entry `before`,
    /// newest first.
    pub fn dictations_before(&self, before: i64, limit: usize) -> Result<Vec<HistoryEntry>> {
        Self::dictations_before_with_conn(&self.get_connection()?, before, limit)
    }

    fn dictations_before_with_conn(
        conn: &Connection,
        before: i64,
        limit: usize,
    ) -> Result<Vec<HistoryEntry>> {
        Self::query_entries(
            conn,
            "WHERE id < ?1 AND transcription_text != '' AND source_name IS NULL
             ORDER BY id DESC LIMIT ?2",
            params![before, limit as i64],
        )
    }

    pub async fn toggle_saved_status(&self, id: i64) -> Result<()> {
        let conn = self.get_connection()?;

        // Get current saved status
        let current_saved: bool = conn.query_row(
            "SELECT saved FROM transcription_history WHERE id = ?1",
            params![id],
            |row| row.get("saved"),
        )?;

        let new_saved = !current_saved;

        conn.execute(
            "UPDATE transcription_history SET saved = ?1 WHERE id = ?2",
            params![new_saved, id],
        )?;

        debug!("Toggled saved status for entry {}: {}", id, new_saved);

        // Emit history updated event
        self.emit_update(HistoryUpdatePayload::Toggled { id });

        Ok(())
    }

    pub fn get_audio_file_path(&self, file_name: &str) -> PathBuf {
        self.recordings_dir.join(file_name)
    }

    pub async fn get_entry_by_id(&self, id: i64) -> Result<Option<HistoryEntry>> {
        Self::query_entry(&self.get_connection()?, "WHERE id = ?1", [id])
    }

    pub async fn delete_entry(&self, id: i64) -> Result<()> {
        if let Some(entry) = self.get_entry_by_id(id).await? {
            self.delete_entry_and_file(&self.get_connection()?, &entry)?;
        }

        debug!("Deleted history entry with id: {}", id);
        self.emit_update(HistoryUpdatePayload::Deleted { id });

        Ok(())
    }

    fn format_timestamp_title(&self, timestamp: i64) -> String {
        if let Some(utc_datetime) = DateTime::from_timestamp(timestamp, 0) {
            // Convert UTC to local timezone
            let local_datetime = utc_datetime.with_timezone(&Local);
            local_datetime.format("%B %e, %Y - %l:%M%p").to_string()
        } else {
            format!("Recording {}", timestamp)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictation_state::EndedBy;
    use rusqlite::{params, Connection};

    fn setup_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(
            "CREATE TABLE transcription_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_name TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                saved BOOLEAN NOT NULL DEFAULT 0,
                title TEXT NOT NULL,
                transcription_text TEXT NOT NULL,
                post_processed_text TEXT,
                post_process_prompt TEXT,
                post_process_requested BOOLEAN NOT NULL DEFAULT 0,
                source_name TEXT,
                language TEXT,
                language_source TEXT,
                raw_text TEXT,
                dictation_state TEXT
            );",
        )
        .expect("create transcription_history table");
        conn
    }

    fn insert_entry(conn: &Connection, timestamp: i64, text: &str, post_processed: Option<&str>) {
        conn.execute(
            "INSERT INTO transcription_history (
                file_name,
                timestamp,
                saved,
                title,
                transcription_text,
                post_processed_text,
                post_process_prompt,
                post_process_requested
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                format!("handy-{}.wav", timestamp),
                timestamp,
                false,
                format!("Recording {}", timestamp),
                text,
                post_processed,
                Option::<String>::None,
                false,
            ],
        )
        .expect("insert history entry");
    }

    fn user_version(conn: &Connection) -> i32 {
        conn.pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("read user_version")
    }

    #[test]
    fn migrating_adds_columns_without_raising_the_version() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        HistoryManager::apply_migrations(&mut conn).expect("migrate");
        for column in ADDED_COLUMNS {
            assert!(HistoryManager::has_column(&conn, column).expect("read table info"));
        }
        assert_eq!(user_version(&conn), MIGRATIONS.len() as i32);

        // Opening it again changes nothing.
        HistoryManager::apply_migrations(&mut conn).expect("migrate again");
        assert_eq!(user_version(&conn), MIGRATIONS.len() as i32);
    }

    #[test]
    fn a_database_from_a_newer_handy_still_opens() {
        let mut conn = Connection::open_in_memory().expect("open in-memory db");
        HistoryManager::apply_migrations(&mut conn).expect("migrate");
        conn.execute(
            "ALTER TABLE transcription_history ADD COLUMN from_the_future TEXT",
            [],
        )
        .expect("add newer column");
        conn.pragma_update(None, "user_version", MIGRATIONS.len() as i32 + 3)
            .expect("set newer version");

        HistoryManager::apply_migrations(&mut conn).expect("open newer database");
        insert_entry(&conn, 100, "still works", None);
        let entry = HistoryManager::get_latest_entry_with_conn(&conn)
            .expect("fetch latest entry")
            .expect("entry exists");
        assert_eq!(entry.transcription_text, "still works");
    }

    #[test]
    fn reads_the_language_and_ignores_an_unknown_source() {
        let conn = setup_conn();
        let latest = |source: &str| {
            conn.execute(
                "INSERT INTO transcription_history (file_name, timestamp, title, transcription_text, language, language_source)
                 VALUES ('a.wav', (SELECT COUNT(*) FROM transcription_history), 'a', 'hallo', 'de', ?1)",
                [source],
            )
            .expect("insert entry");
            HistoryManager::get_latest_entry_with_conn(&conn)
                .unwrap()
                .unwrap()
        };
        let entry = latest("detected");
        assert_eq!(entry.language.as_deref(), Some("de"));
        assert_eq!(entry.language_source, Some(LanguageSource::Detected));
        assert_eq!(latest("from_the_future").language_source, None);
    }

    #[test]
    fn reads_the_raw_text_and_entries_from_before_it_was_kept() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "Docker 3개", None);
        let latest = || {
            HistoryManager::get_latest_entry_with_conn(&conn)
                .unwrap()
                .unwrap()
        };
        assert_eq!(latest().raw_text, None);

        conn.execute(
            "UPDATE transcription_history SET raw_text = '도커 세 개'",
            [],
        )
        .expect("set raw text");
        assert_eq!(latest().raw_text.as_deref(), Some("도커 세 개"));
        assert_eq!(latest().transcription_text, "Docker 3개");
    }

    #[test]
    fn the_end_of_a_recording_is_added_to_the_state_of_its_last_part() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "확인해 주세요", None);
        let latest = || {
            HistoryManager::get_latest_entry_with_conn(&conn)
                .unwrap()
                .unwrap()
        };
        assert_eq!(latest().dictation_state, None);

        // A field this version doesn't know is ignored, a missing one is default.
        conn.execute(
            r#"UPDATE transcription_history SET dictation_state =
                '{"typed_at_pause":true,"model":"m","from_the_future":1}'"#,
            [],
        )
        .expect("set state");
        let updated =
            HistoryManager::update_dictation_state_with_conn(&conn, latest().id, |state| {
                state.ended_by = Some(EndedBy::Request)
            })
            .unwrap();
        let expected = DictationState {
            typed_at_pause: true,
            ended_by: Some(EndedBy::Request),
            model: "m".to_string(),
            ..Default::default()
        };
        assert_eq!(updated.unwrap().dictation_state, Some(expected.clone()));
        assert_eq!(latest().dictation_state, Some(expected));

        assert!(
            HistoryManager::update_dictation_state_with_conn(&conn, 99, |_| {})
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn get_latest_entry_returns_none_when_empty() {
        let conn = setup_conn();
        let entry = HistoryManager::get_latest_entry_with_conn(&conn).expect("fetch latest entry");
        assert!(entry.is_none());
    }

    #[test]
    fn get_latest_entry_returns_newest_entry() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "first", None);
        insert_entry(&conn, 200, "second", Some("processed"));

        let entry = HistoryManager::get_latest_entry_with_conn(&conn)
            .expect("fetch latest entry")
            .expect("entry exists");

        assert_eq!(entry.timestamp, 200);
        assert_eq!(entry.transcription_text, "second");
        assert_eq!(entry.post_processed_text.as_deref(), Some("processed"));
    }

    #[test]
    fn get_latest_completed_entry_skips_empty_entries() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "completed", None);
        insert_entry(&conn, 200, "", None);

        let entry = HistoryManager::get_latest_completed_entry_with_conn(&conn)
            .expect("fetch latest completed entry")
            .expect("completed entry exists");

        assert_eq!(entry.timestamp, 100);
        assert_eq!(entry.transcription_text, "completed");
    }

    #[test]
    fn get_latest_completed_entry_skips_files() {
        let conn = setup_conn();
        insert_entry(&conn, 100, "dictated", None);
        conn.execute(
            "INSERT INTO transcription_history (file_name, timestamp, saved, title, transcription_text, source_name)
             VALUES ('handy-file-1.wav', 200, 1, 'file', 'from a file', 'talk.mp3')",
            [],
        )
        .expect("insert file entry");

        let entry = HistoryManager::get_latest_completed_entry_with_conn(&conn)
            .expect("fetch latest completed entry")
            .expect("completed entry exists");

        assert_eq!(entry.transcription_text, "dictated");
    }
    #[test]
    fn dictations_before_an_entry_skip_empty_ones_and_files() {
        let conn = setup_conn();
        for (timestamp, text) in [(1, "one"), (2, ""), (3, "file"), (4, "four"), (5, "five")] {
            insert_entry(&conn, timestamp, text, None);
        }
        conn.execute(
            "UPDATE transcription_history SET source_name = 'talk.mp3' WHERE id = 3",
            [],
        )
        .expect("mark as a file");

        let before = |id, limit| -> Vec<i64> {
            HistoryManager::dictations_before_with_conn(&conn, id, limit)
                .expect("query")
                .iter()
                .map(|entry| entry.id)
                .collect()
        };
        assert_eq!(before(5, 10), [4, 1]);
        assert_eq!(before(i64::MAX, 2), [5, 4]);
    }

    #[test]
    fn old_entries_leave_the_newest_saved_ones_and_files() {
        let conn = setup_conn();
        for timestamp in [100, 200, 300, 400, 500] {
            insert_entry(&conn, timestamp, "text", None);
        }
        conn.execute(
            "UPDATE transcription_history SET saved = 1 WHERE timestamp = 100",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE transcription_history SET source_name = 'talk.mp3' WHERE timestamp = 500",
            [],
        )
        .unwrap();
        let old = |keep, cutoff| -> Vec<i64> {
            HistoryManager::old_entries(&conn, keep, cutoff)
                .unwrap()
                .into_iter()
                .map(|entry| entry.timestamp)
                .collect()
        };

        assert_eq!(old(1, i64::MAX), [300, 200]);
        assert_eq!(old(9, i64::MAX), [0i64; 0]);
        assert_eq!(old(0, 400), [300, 200]);
    }

    #[test]
    fn of_entries_from_the_same_second_the_last_is_the_newest() {
        let conn = setup_conn();
        for text in ["first", "second", "third"] {
            insert_entry(&conn, 100, text, None);
        }

        let latest = HistoryManager::get_latest_entry_with_conn(&conn).unwrap();
        assert_eq!(latest.unwrap().transcription_text, "third");
        let completed = HistoryManager::get_latest_completed_entry_with_conn(&conn).unwrap();
        assert_eq!(completed.unwrap().transcription_text, "third");
        let old = HistoryManager::old_entries(&conn, 1, i64::MAX).unwrap();
        let old: Vec<_> = old.iter().map(|e| e.transcription_text.as_str()).collect();
        assert_eq!(old, ["second", "first"]);
    }
}
