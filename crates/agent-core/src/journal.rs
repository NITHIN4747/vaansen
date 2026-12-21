use std::path::{Path, PathBuf};

use agent_types::LatencyMetrics;
use rusqlite::{Connection, params};
use thiserror::Error;

const SEVEN_DAYS_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Error)]
pub enum JournalError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("background task join error: {0}")]
    Join(#[from] tokio::task::JoinError),
}

#[derive(Clone, Debug)]
pub struct AuditRecord {
    pub timestamp_ms: i64,
    pub wm_class: String,
    pub action_kind: String,
    pub verdict: String,
    pub metrics: LatencyMetrics,
}

#[derive(Clone, Debug)]
pub struct AuditJournal {
    db_path: PathBuf,
}

impl AuditJournal {
    pub fn open_in_dir(dir: &Path) -> Result<Self, JournalError> {
        let db_path = dir.join("vaansen_audit.db");
        let conn = Connection::open(&db_path)?;
        init_schema(&conn)?;
        Ok(Self { db_path })
    }

    pub async fn record(&self, entry: AuditRecord) -> Result<(), JournalError> {
        let db_path = self.db_path.clone();
        tokio::task::spawn_blocking(move || {
            let conn = Connection::open(&db_path)?;
            insert_and_prune(&conn, &entry)
        })
        .await??;
        Ok(())
    }

    pub fn count_records_sync(&self) -> Result<i64, JournalError> {
        let conn = Connection::open(&self.db_path)?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get(0))?;
        Ok(count)
    }
}

fn init_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        CREATE TABLE IF NOT EXISTS audit_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            timestamp_ms INTEGER NOT NULL,
            wm_class TEXT NOT NULL,
            action_kind TEXT NOT NULL,
            verdict TEXT NOT NULL,
            vad_ms INTEGER NOT NULL,
            stt_ms INTEGER NOT NULL,
            route_ms INTEGER NOT NULL,
            llm_ttft_ms INTEGER NOT NULL,
            tts_first_audio_ms INTEGER NOT NULL,
            action_ms INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_audit_ts ON audit_log(timestamp_ms);
        ",
    )
}

fn insert_and_prune(conn: &Connection, entry: &AuditRecord) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT INTO audit_log (
            timestamp_ms, wm_class, action_kind, verdict,
            vad_ms, stt_ms, route_ms, llm_ttft_ms, tts_first_audio_ms, action_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            entry.timestamp_ms,
            entry.wm_class,
            entry.action_kind,
            entry.verdict,
            entry.metrics.vad_ms,
            entry.metrics.stt_ms,
            entry.metrics.route_ms,
            entry.metrics.llm_ttft_ms,
            entry.metrics.tts_first_audio_ms,
            entry.metrics.action_ms,
        ],
    )?;
    let cutoff = entry.timestamp_ms.saturating_sub(SEVEN_DAYS_MS);
    conn.execute(
        "DELETE FROM audit_log WHERE timestamp_ms < ?1",
        params![cutoff],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wal_journal_inserts_and_prunes_old_records() {
        let dir = std::env::temp_dir().join(format!("vaansen_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let journal = AuditJournal::open_in_dir(&dir).expect("open journal");

        journal
            .record(AuditRecord {
                timestamp_ms: 1_000,
                wm_class: "code".to_owned(),
                action_kind: "click".to_owned(),
                verdict: "allow".to_owned(),
                metrics: LatencyMetrics::default(),
            })
            .await
            .expect("insert old");

        journal
            .record(AuditRecord {
                timestamp_ms: 1_000 + SEVEN_DAYS_MS + 500,
                wm_class: "firefox".to_owned(),
                action_kind: "annotate".to_owned(),
                verdict: "allow".to_owned(),
                metrics: LatencyMetrics::default(),
            })
            .await
            .expect("insert new");

        assert_eq!(journal.count_records_sync().expect("count"), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
