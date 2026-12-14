//! Numbered, checksummed migrations (plan step 21, 23).
//!
//! - Each migration runs in its own `IMMEDIATE` transaction together with its bookkeeping row, so
//!   a failure (constraint, disk full, process kill) leaves the database at the previous version.
//! - Applied migrations are checked against their SHA-256 on every open; an edited migration is
//!   refused instead of silently diverging.
//! - Downgrade policy: none. A database newer than this build is never touched
//!   (`SchemaTooNew`); the user restores a backup or updates the app.
//! - Before upgrading an existing database a copy is written next to it with `VACUUM INTO`
//!   (`<name>.pre-v<N>.sqlite`). The copy doubles as the disk-space check: if it cannot be
//!   written, nothing is migrated. It is kept until the next upgrade replaces it.

use std::path::{Path, PathBuf};

use langualinker_application::{AppError, AppResult};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use super::map_sqlite;

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

impl Migration {
    /// SHA-256 of the SQL with `\n` line ends. A Windows checkout with `core.autocrlf` compiles the
    /// files with `\r\n`; hashing the raw bytes made such a build refuse every collection created
    /// by an Android/macOS/Linux build (and its backups) with "checksum mismatch".
    pub fn checksum(&self) -> String {
        sha256_hex(&self.sql.replace("\r\n", "\n"))
    }

    /// Checksums an existing database may hold for this migration: the current one, and the raw
    /// `\r\n` form written by Windows builds before line ends were normalized.
    fn accepts(&self, stored: &str) -> bool {
        stored == self.checksum()
            || stored == sha256_hex(&self.sql.replace("\r\n", "\n").replace('\n', "\r\n"))
    }
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The production migration list; versions start at 1 and have no gaps.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "initial",
        sql: include_str!("../../migrations/0001_initial.sql"),
    },
    Migration {
        version: 2,
        name: "bundled_content",
        sql: include_str!("../../migrations/0002_bundled_content.sql"),
    },
    Migration {
        version: 3,
        name: "scheduler",
        sql: include_str!("../../migrations/0003_scheduler.sql"),
    },
    Migration {
        version: 4,
        name: "llm_outbox",
        sql: include_str!("../../migrations/0004_llm_outbox.sql"),
    },
    Migration {
        version: 5,
        name: "extended_associations",
        sql: include_str!("../../migrations/0005_extended_associations.sql"),
    },
    Migration {
        version: 6,
        name: "optimizer_runs",
        sql: include_str!("../../migrations/0006_optimizer_runs.sql"),
    },
    Migration {
        version: 7,
        name: "deck_sections",
        sql: include_str!("../../migrations/0007_deck_sections.sql"),
    },
    Migration {
        version: 8,
        name: "deck_in_study",
        sql: include_str!("../../migrations/0008_deck_in_study.sql"),
    },
    Migration {
        version: 9,
        name: "grammar_translations",
        sql: include_str!("../../migrations/0009_grammar_translations.sql"),
    },
    Migration {
        version: 10,
        name: "deck_limit_weight",
        sql: include_str!("../../migrations/0010_deck_limit_weight.sql"),
    },
    Migration {
        version: 11,
        name: "llm_queue",
        sql: include_str!("../../migrations/0011_llm_queue.sql"),
    },
    Migration {
        version: 12,
        name: "deck_study_order",
        sql: include_str!("../../migrations/0012_deck_study_order.sql"),
    },
];

/// Highest schema version this build understands.
pub fn latest_version(migrations: &[Migration]) -> i64 {
    migrations.last().map_or(0, |migration| migration.version)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub from_version: i64,
    pub to_version: i64,
    /// Copy written before an upgrade of an existing database.
    pub safety_copy: Option<PathBuf>,
}

const BOOKKEEPING: &str = "CREATE TABLE IF NOT EXISTS schema_migrations (
    version     INTEGER PRIMARY KEY,
    name        TEXT    NOT NULL,
    checksum    TEXT    NOT NULL,
    applied_at  INTEGER NOT NULL
)";

/// Reads the applied version without changing anything (backups use this too).
pub fn applied_version(conn: &Connection) -> AppResult<i64> {
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations')",
            [],
            |row| row.get(0),
        )
        .map_err(map_sqlite)?;
    if !has_table {
        return Ok(0);
    }
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )
    .map_err(map_sqlite)
}

/// Brings the database to the latest version. `path` is the database file (`None` in memory).
pub fn migrate(
    conn: &mut Connection,
    path: Option<&Path>,
    migrations: &[Migration],
    now_ms: i64,
) -> AppResult<MigrationReport> {
    check_sequence(migrations)?;
    let latest = latest_version(migrations);
    let from_version = applied_version(conn)?;
    if from_version > latest {
        return Err(AppError::SchemaTooNew {
            found: from_version,
            supported: latest,
        });
    }
    verify_checksums(conn, migrations, from_version)?;
    if from_version == latest {
        return Ok(MigrationReport {
            from_version,
            to_version: latest,
            safety_copy: None,
        });
    }

    let safety_copy = match path {
        Some(path) if from_version > 0 => Some(write_safety_copy(conn, path, latest)?),
        _ => None,
    };
    conn.execute(BOOKKEEPING, []).map_err(map_sqlite)?;
    for migration in migrations.iter().filter(|m| m.version > from_version) {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_sqlite)?;
        tx.execute_batch(migration.sql).map_err(map_sqlite)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?1, ?2, ?3, ?4)",
            params![migration.version, migration.name, migration.checksum(), now_ms],
        )
        .map_err(map_sqlite)?;
        tx.pragma_update(None, "user_version", migration.version)
            .map_err(map_sqlite)?;
        tx.commit().map_err(map_sqlite)?;
        tracing::info!(schema_version = migration.version, "migration applied");
    }
    Ok(MigrationReport {
        from_version,
        to_version: latest,
        safety_copy,
    })
}

fn check_sequence(migrations: &[Migration]) -> AppResult<()> {
    let ordered = migrations
        .iter()
        .enumerate()
        .all(|(index, migration)| migration.version == index as i64 + 1);
    if ordered {
        Ok(())
    } else {
        Err(AppError::Internal(
            "migration versions must be 1..N without gaps".into(),
        ))
    }
}

fn verify_checksums(conn: &Connection, migrations: &[Migration], applied: i64) -> AppResult<()> {
    for migration in migrations.iter().filter(|m| m.version <= applied) {
        let stored: Option<String> = conn
            .query_row(
                "SELECT checksum FROM schema_migrations WHERE version = ?1",
                [migration.version],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_sqlite)?;
        if !stored.is_some_and(|stored| migration.accepts(&stored)) {
            return Err(AppError::Internal(format!(
                "migration {} checksum mismatch",
                migration.version
            )));
        }
    }
    Ok(())
}

fn write_safety_copy(conn: &Connection, path: &Path, target: i64) -> AppResult<PathBuf> {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("collection");
    let copy = path.with_file_name(format!("{stem}.pre-v{target}.sqlite"));
    if copy.exists() {
        std::fs::remove_file(&copy).map_err(|error| AppError::Internal(error.to_string()))?;
    }
    let copy_text = copy
        .to_str()
        .ok_or_else(|| AppError::Internal("database path is not UTF-8".into()))?;
    conn.execute("VACUUM INTO ?1", [copy_text])
        .map_err(|error| {
            // A partial copy is useless and wastes the space that was missing.
            let _ = std::fs::remove_file(&copy);
            map_sqlite(error)
        })?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Schema v1 only; the synthetic v2 migrations below build on it.
    const BASE: &[Migration] = &[MIGRATIONS[0]];

    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        conn
    }

    const V2_OK: Migration = Migration {
        version: 2,
        name: "add_column",
        sql: "ALTER TABLE decks ADD COLUMN color TEXT;",
    };

    /// Fails half-way: the first statement succeeds, the second violates a constraint.
    const V2_FAILS: Migration = Migration {
        version: 2,
        name: "broken",
        sql: "UPDATE decks SET name = name || ' (v2)';
              INSERT INTO decks (guid, name, native_language, target_language, config_id, created_at, updated_at)
              VALUES ('dup', 'x', 1, 1, 999, 0, 0);",
    };

    fn insert_deck(conn: &Connection) {
        conn.execute(
            "INSERT INTO decks (guid, name, native_language, target_language, config_id, created_at, updated_at)
             VALUES ('d1', 'Deutsch', 1, 1, 1, 0, 0)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn fresh_database_reaches_the_latest_version() {
        let mut conn = memory();
        let latest = latest_version(MIGRATIONS);
        let report = migrate(&mut conn, None, MIGRATIONS, 1).unwrap();
        assert_eq!((report.from_version, report.to_version), (0, latest));
        assert_eq!(applied_version(&conn).unwrap(), latest);
        let user_version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(user_version, latest);
        // Idempotent: a second run changes nothing.
        let again = migrate(&mut conn, None, MIGRATIONS, 2).unwrap();
        assert_eq!((again.from_version, again.to_version), (latest, latest));
    }

    #[test]
    fn upgrade_keeps_existing_rows() {
        let mut conn = memory();
        migrate(&mut conn, None, BASE, 1).unwrap();
        insert_deck(&conn);
        migrate(&mut conn, None, &[MIGRATIONS[0], V2_OK], 2).unwrap();
        let (name, color): (String, Option<String>) = conn
            .query_row("SELECT name, color FROM decks WHERE guid = 'd1'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((name.as_str(), color), ("Deutsch", None));
    }

    #[test]
    fn failed_migration_rolls_back_to_the_previous_version() {
        let mut conn = memory();
        migrate(&mut conn, None, BASE, 1).unwrap();
        insert_deck(&conn);
        let error = migrate(&mut conn, None, &[MIGRATIONS[0], V2_FAILS], 2).unwrap_err();
        assert!(matches!(error, AppError::Internal(_)), "{error:?}");
        assert_eq!(applied_version(&conn).unwrap(), 1);
        let name: String = conn
            .query_row("SELECT name FROM decks WHERE guid = 'd1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            name, "Deutsch",
            "the first statement of v2 must be rolled back"
        );
    }

    #[test]
    fn newer_database_is_refused_and_untouched() {
        let mut conn = memory();
        migrate(&mut conn, None, &[MIGRATIONS[0], V2_OK], 1).unwrap();
        let error = migrate(&mut conn, None, BASE, 2).unwrap_err();
        assert_eq!(
            error,
            AppError::SchemaTooNew {
                found: 2,
                supported: 1
            }
        );
        assert_eq!(applied_version(&conn).unwrap(), 2);
    }

    #[test]
    fn edited_migration_is_detected() {
        let mut conn = memory();
        migrate(&mut conn, None, BASE, 1).unwrap();
        let edited = Migration {
            sql: "-- edited\nSELECT 1;",
            ..MIGRATIONS[0]
        };
        let error = migrate(&mut conn, None, &[edited], 2).unwrap_err();
        assert!(
            matches!(error, AppError::Internal(ref m) if m.contains("checksum")),
            "{error:?}"
        );
    }

    /// Found on the device run of 2026-11-17: a build from a CRLF checkout refused the phone's
    /// collection. Line ends do not change a migration; databases from either kind of build open.
    #[test]
    fn line_ends_do_not_change_the_checksum() {
        let lf = MIGRATIONS[0];
        let crlf_sql: &'static str = Box::leak(
            lf.sql
                .replace("\r\n", "\n")
                .replace('\n', "\r\n")
                .into_boxed_str(),
        );
        let crlf = Migration {
            sql: crlf_sql,
            ..lf
        };
        assert_eq!(lf.checksum(), crlf.checksum());

        // A collection created by an LF build opens in a CRLF build, and the reverse.
        for (create, open) in [(lf, crlf), (crlf, lf)] {
            let mut conn = memory();
            migrate(&mut conn, None, &[create], 1).unwrap();
            migrate(&mut conn, None, &[open], 2).unwrap();
        }

        // A collection whose row holds the raw CRLF hash (Windows builds up to 0.4.0-beta.1).
        let mut conn = memory();
        migrate(&mut conn, None, &[lf], 1).unwrap();
        conn.execute(
            "UPDATE schema_migrations SET checksum = ?1 WHERE version = 1",
            [sha256_hex(crlf_sql)],
        )
        .unwrap();
        migrate(&mut conn, None, &[lf], 2).unwrap();
    }

    #[test]
    fn gaps_in_the_migration_list_are_rejected() {
        let mut conn = memory();
        let gap = Migration {
            version: 3,
            ..V2_OK
        };
        assert!(migrate(&mut conn, None, &[MIGRATIONS[0], gap], 1).is_err());
        assert_eq!(applied_version(&conn).unwrap(), 0);
    }

    #[test]
    fn upgrade_of_a_file_writes_a_safety_copy_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("collection.sqlite");
        let mut conn = Connection::open(&path).unwrap();
        migrate(&mut conn, Some(&path), BASE, 1).unwrap();
        insert_deck(&conn);
        // A failing upgrade still leaves the original database and the copy intact.
        assert!(migrate(&mut conn, Some(&path), &[MIGRATIONS[0], V2_FAILS], 2).is_err());
        let copy = dir.path().join("collection.pre-v2.sqlite");
        let copied = Connection::open(&copy).unwrap();
        assert_eq!(applied_version(&copied).unwrap(), 1);
        let decks: i64 = copied
            .query_row("SELECT COUNT(*) FROM decks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(decks, 1);
        drop(copied);
        // Retrying with a fixed migration succeeds and replaces the copy.
        let report = migrate(&mut conn, Some(&path), &[MIGRATIONS[0], V2_OK], 3).unwrap();
        assert_eq!(report.safety_copy.as_deref(), Some(copy.as_path()));
        assert_eq!(applied_version(&conn).unwrap(), 2);
    }

    /// Fixture: a v1 collection with a deck, note and card upgrades to v2 without losing rows;
    /// the new provenance table follows its note on delete.
    #[test]
    fn v1_collection_upgrades_to_bundled_content_provenance() {
        let mut conn = memory();
        migrate(&mut conn, None, BASE, 1).unwrap();
        insert_deck(&conn);
        conn.execute_batch(
            "INSERT INTO notes (id, guid, note_type_id, fields, sort_field, created_at, updated_at)
                 VALUES (7, 'n7', 1, '{\"front\":\"Hund\",\"back\":\"pies\"}', 'hund', 0, 0);
             INSERT INTO cards (guid, note_id, deck_id, template_ordinal, created_at, updated_at)
                 SELECT 'c7', 7, id, 0, 0, 0 FROM decks WHERE guid = 'd1';",
        )
        .unwrap();
        let report = migrate(&mut conn, None, &MIGRATIONS[..2], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (1, 2));
        let cards: i64 = conn
            .query_row("SELECT COUNT(*) FROM cards WHERE note_id = 7", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(cards, 1);
        conn.execute(
            "INSERT INTO bundled_notes (note_id, deck_guid, content_version) VALUES (7, 'd1', '2026.11.04')",
            [],
        )
        .unwrap();
        // Archiving by import requires a removal version.
        assert!(
            conn.execute(
                "UPDATE bundled_notes SET archived_by_import = 1 WHERE note_id = 7",
                []
            )
            .is_err()
        );
        conn.execute("DELETE FROM cards WHERE note_id = 7", [])
            .unwrap();
        conn.execute("DELETE FROM notes WHERE id = 7", []).unwrap();
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM bundled_notes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    /// Fixture: a v2 collection with a finished session, a rating and an undo entry in the old
    /// bare-array form upgrades to v3; sessions default to unrestricted and the entry still reads.
    #[test]
    fn v2_collection_upgrades_to_scheduler_sessions() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..2], 1).unwrap();
        insert_deck(&conn);
        conn.execute_batch(
            "INSERT INTO notes (id, guid, note_type_id, fields, sort_field, created_at, updated_at)
                 VALUES (7, 'n7', 1, '{\"front\":\"Hund\",\"back\":\"pies\"}', 'hund', 0, 0);
             INSERT INTO cards (id, guid, note_id, deck_id, template_ordinal, created_at, updated_at)
                 SELECT 9, 'c9', 7, id, 0, 0, 0 FROM decks WHERE guid = 'd1';
             INSERT INTO study_sessions (id, status, started_at, created_at, updated_at)
                 VALUES (3, 'finished', 0, 0, 0);
             INSERT INTO review_logs (id, card_id, session_id, operation_id, rating, kind,
                     reviewed_at, duration_ms, card_before, card_after, fsrs_version, parameters_hash)
                 VALUES (5, 9, 3, 'op', 3, 0, 0, 0, '{}', '{}', 'fsrs-6', 'h');
             INSERT INTO review_undo_entries (session_id, review_log_id, created_at)
                 VALUES (3, 5, 0);",
        )
        .unwrap();
        let report = migrate(&mut conn, None, &MIGRATIONS[..3], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (2, 3));
        let (restricted, changes): (bool, String) = conn
            .query_row(
                "SELECT s.restricted, u.sibling_changes FROM study_sessions s
                 JOIN review_undo_entries u ON u.session_id = s.id WHERE s.id = 3",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(!restricted);
        let decoded = crate::sqlite::codec::undo_changes_from_json(&changes).unwrap();
        assert!(decoded.siblings.is_empty() && decoded.leech_tagged.is_none());
        assert!(
            conn.execute("UPDATE study_sessions SET restricted = 2 WHERE id = 3", [])
                .is_err()
        );
    }

    /// v4 → v5: associations gain an empty `extended` column; existing rows keep their text.
    #[test]
    fn v4_collection_upgrades_to_extended_associations() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..4], 1).unwrap();
        insert_deck(&conn);
        conn.execute_batch(
            "INSERT INTO notes (id, guid, note_type_id, fields, sort_field, created_at, updated_at)
                 VALUES (7, 'n7', 1, '{\"front\":\"Hund\",\"back\":\"pies\"}', 'hund', 0, 0);
             INSERT INTO associations (id, guid, note_id, text, provenance, native_language,
                     target_language, created_at, updated_at)
                 VALUES (4, 'a4', 7, 'Hund — chód', 1, 'pl', 'de', 0, 0);",
        )
        .unwrap();
        let report = migrate(&mut conn, None, &MIGRATIONS[..5], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (4, 5));
        let (text, extended): (String, Option<String>) = conn
            .query_row(
                "SELECT text, extended FROM associations WHERE id = 4",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((text.as_str(), extended), ("Hund — chód", None));
        conn.execute(
            "UPDATE associations SET extended = '## 1.' WHERE id = 4",
            [],
        )
        .unwrap();
    }

    /// v5 → v6 (Phase 18): an empty `optimizer_runs` table; presets and history are untouched
    /// and a run row checks its status and JSON columns.
    #[test]
    fn v5_collection_upgrades_to_optimizer_runs() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..5], 1).unwrap();
        let weights: String = conn
            .query_row(
                "SELECT fsrs_weights FROM deck_config WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let report = migrate(&mut conn, None, &MIGRATIONS[..6], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (5, 6));
        let after: String = conn
            .query_row(
                "SELECT fsrs_weights FROM deck_config WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(after, weights);
        let runs: i64 = conn
            .query_row("SELECT COUNT(*) FROM optimizer_runs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(runs, 0);
        let insert = |status: i64, report: &str| {
            conn.execute(
                "INSERT INTO optimizer_runs (preset_id, status, optimizer_version, fsrs_version,
                     dataset_hash, weights_before, weights_proposed, report, created_at)
                 VALUES (1, ?1, 'v', 'f', 'h', '[]', '[]', ?2, 0)",
                rusqlite::params![status, report],
            )
        };
        assert!(insert(0, "{}").is_ok());
        assert!(insert(3, "{}").is_err());
        assert!(insert(0, "not json").is_err());
    }

    /// v6 → v7: decks gain an empty `level`; chapters are per deck, unique by tag and go away
    /// with their deck.
    #[test]
    fn v6_collection_upgrades_to_deck_sections() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..6], 1).unwrap();
        insert_deck(&conn);
        let report = migrate(&mut conn, None, &MIGRATIONS[..7], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (6, 7));
        let level: Option<String> = conn
            .query_row("SELECT level FROM decks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(level, None);
        let deck: i64 = conn
            .query_row("SELECT id FROM decks", [], |row| row.get(0))
            .unwrap();
        let insert = |tag: &str| {
            conn.execute(
                "INSERT INTO deck_sections (deck_id, tag, title, sort_order) VALUES (?1, ?2, 't', 0)",
                rusqlite::params![deck, tag],
            )
        };
        assert!(insert("lekcja-01").is_ok());
        assert!(
            insert("lekcja-01").is_err(),
            "a tag is listed once per deck"
        );
        conn.execute("DELETE FROM deck_settings", []).unwrap();
        conn.execute("DELETE FROM decks", []).unwrap();
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM deck_sections", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    /// v7 → v8: every existing deck stays in study sessions; the flag is 0 or 1.
    #[test]
    fn v7_collection_upgrades_to_decks_in_study() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..7], 1).unwrap();
        insert_deck(&conn);
        let report = migrate(&mut conn, None, &MIGRATIONS[..8], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (7, 8));
        let in_study: i64 = conn
            .query_row("SELECT in_study FROM decks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(in_study, 1);
        assert!(conn.execute("UPDATE decks SET in_study = 0", []).is_ok());
        assert!(conn.execute("UPDATE decks SET in_study = 2", []).is_err());
    }

    /// v8 → v9: existing chapters get no translations (an empty object) until the next content
    /// update brings them.
    #[test]
    fn v9_collection_upgrades_to_deck_limits_and_weights() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..9], 1).unwrap();
        insert_deck(&conn);
        let report = migrate(&mut conn, None, &MIGRATIONS[..10], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (9, 10));
        let (limit, weight): (Option<i64>, i64) = conn
            .query_row("SELECT daily_limit, weight FROM decks", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!((limit, weight), (None, 5));
        assert!(
            conn.execute("UPDATE decks SET daily_limit = 30, weight = 10", [])
                .is_ok()
        );
        assert!(conn.execute("UPDATE decks SET weight = 0", []).is_err());
        assert!(
            conn.execute("UPDATE decks SET daily_limit = 0", [])
                .is_err()
        );
    }

    /// v11 → v12: existing decks keep the preset's order and no deck opens sessions.
    #[test]
    fn v11_collection_upgrades_to_deck_study_order() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..11], 1).unwrap();
        insert_deck(&conn);
        let report = migrate(&mut conn, None, MIGRATIONS, 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (11, 12));
        let flags: (i64, i64) = conn
            .query_row("SELECT sequential, study_first FROM decks", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!(flags, (0, 0));
        assert!(
            conn.execute("UPDATE decks SET sequential = 1, study_first = 1", [])
                .is_ok()
        );
        assert!(conn.execute("UPDATE decks SET sequential = 2", []).is_err());
        assert!(
            conn.execute("UPDATE decks SET study_first = 2", [])
                .is_err()
        );
    }

    /// v10 → v11: existing outbox rows keep their order (position = id); finished ones leave
    /// the queue screen, open ones stay on it.
    #[test]
    fn v10_collection_upgrades_to_the_generation_queue() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..10], 1).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        for (id, status) in [(3, "queued"), (5, "done"), (7, "failed"), (9, "dismissed")] {
            conn.execute(
                "INSERT INTO llm_requests (id, note_id, operation_id, variant, status,
                     prompt_kind, prompt_version, provider, model, cache_key, source_hash,
                     created_at, updated_at)
                 VALUES (?1, 1, ?1, 0, ?2, 'word', 'v1', 'p', 'm', ?1, 'h', 0, 0)",
                rusqlite::params![id, status],
            )
            .unwrap();
        }
        let report = migrate(&mut conn, None, &MIGRATIONS[..11], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (10, 11));
        let rows: Vec<(i64, i64, i64)> = conn
            .prepare("SELECT id, queue_position, archived FROM llm_requests ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows, [(3, 3, 0), (5, 5, 1), (7, 7, 0), (9, 9, 1)]);
        assert!(
            conn.execute("UPDATE llm_requests SET archived = 2", [])
                .is_err()
        );
    }

    #[test]
    fn v8_collection_upgrades_to_grammar_translations() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..8], 1).unwrap();
        insert_deck(&conn);
        conn.execute(
            "INSERT INTO deck_sections (deck_id, tag, title, sort_order)
             SELECT id, 'lekcja-01', 't', 0 FROM decks",
            [],
        )
        .unwrap();
        let report = migrate(&mut conn, None, &MIGRATIONS[..9], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (8, 9));
        let translations: String = conn
            .query_row("SELECT title_translations FROM deck_sections", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(translations, "{}");
    }

    /// v3 → v4 (Phase 13): the never-written v1 outbox is rebuilt with its new columns and
    /// statuses; associations, the cache and notes are untouched; deleting a note removes its
    /// requests, deleting an association only unlinks them.
    #[test]
    fn v3_collection_upgrades_to_the_llm_outbox() {
        let mut conn = memory();
        migrate(&mut conn, None, &MIGRATIONS[..3], 1).unwrap();
        insert_deck(&conn);
        conn.execute_batch(
            "INSERT INTO notes (id, guid, note_type_id, fields, sort_field, created_at, updated_at)
                 VALUES (7, 'n7', 1, '{\"front\":\"Hund\",\"back\":\"pies\"}', 'hund', 0, 0);
             INSERT INTO associations (id, guid, note_id, text, provenance, native_language,
                     target_language, created_at, updated_at)
                 VALUES (4, 'a4', 7, 'Hund — chód', 1, 'pl', 'de', 0, 0);
             INSERT INTO association_cache (cache_key, text, model, prompt_version, moderation,
                     created_at)
                 VALUES ('k0', 'cached', 'm', 'v1', 1, 0);",
        )
        .unwrap();
        let report = migrate(&mut conn, None, &MIGRATIONS[..4], 2).unwrap();
        assert_eq!((report.from_version, report.to_version), (3, 4));
        conn.execute_batch(
            "INSERT INTO llm_requests (id, note_id, operation_id, variant, status, prompt_kind,
                     prompt_version, provider, model, cache_key, source_hash, association_id,
                     created_at, updated_at)
                 VALUES (1, 7, 'op', 0, 'done', 'wordSubstitution', 'word-substitution-v1',
                     'anthropic', 'm', 'k1', 'h', 4, 0, 0);
             INSERT INTO llm_calls (request_id, started_at, duration_ms, provider, model, outcome)
                 VALUES (1, 0, 900, 'anthropic', 'm', 'ok');",
        )
        .unwrap();
        // Statuses, variants and (operation, variant) are constrained.
        let bad = [
            "INSERT INTO llm_requests (note_id, operation_id, variant, status, prompt_kind,
                 prompt_version, provider, model, cache_key, source_hash, created_at, updated_at)
             VALUES (7, 'op', 0, 'queued', 'k', 'v', 'p', 'm', 'c', 'h', 0, 0)",
            "INSERT INTO llm_requests (note_id, operation_id, variant, status, prompt_kind,
                 prompt_version, provider, model, cache_key, source_hash, created_at, updated_at)
             VALUES (7, 'op2', 3, 'queued', 'k', 'v', 'p', 'm', 'c', 'h', 0, 0)",
            "UPDATE llm_requests SET status = 'lost' WHERE id = 1",
        ];
        for sql in bad {
            assert!(conn.execute(sql, []).is_err(), "{sql}");
        }
        let cached: String = conn
            .query_row(
                "SELECT text FROM association_cache WHERE cache_key = 'k0'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cached, "cached");
        conn.execute("DELETE FROM associations WHERE id = 4", [])
            .unwrap();
        let unlinked: Option<i64> = conn
            .query_row(
                "SELECT association_id FROM llm_requests WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(unlinked, None);
        conn.execute("DELETE FROM notes WHERE id = 7", []).unwrap();
        let (requests, calls): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM llm_requests), (SELECT COUNT(*) FROM llm_calls)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (requests, calls),
            (0, 1),
            "the call log keeps no link to content"
        );
    }
}
