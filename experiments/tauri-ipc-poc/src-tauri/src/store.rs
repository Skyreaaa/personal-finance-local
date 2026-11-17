//! This is deliberately separate from backend-rust and real Pennyglide data.
//! The database path is fixed under this experimental Tauri app's local-data
//! directory. The only IPC command performs a read-only query.
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use std::{
    error::Error,
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
};

const DB_FILENAME: &str = "pennyglide-ipc-poc-synthetic-only.sqlite3";
const FIXTURE_MARKER: &str = "pennyglide-ipc-poc/synthetic/v1";

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct DemoSnapshot {
    pub source: &'static str,
    pub opening_balance_idr: i64,
    pub income_idr: i64,
    pub expenses_idr: i64,
    pub balance_idr: i64,
    pub transaction_count: i64,
}

pub(crate) fn verify_synthetic_fixture(path: &Path) -> Result<(), Box<dyn Error>> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let marker: String = connection.query_row(
        "SELECT value FROM poc_metadata WHERE key = 'fixture_kind'",
        [],
        |row| row.get(0),
    )?;
    if marker != FIXTURE_MARKER {
        return Err("Refusing a file without the expected synthetic-only marker".into());
    }
    Ok(())
}

/// Create a distinct, deterministic SYNTHETIC fixture on first launch.
/// Never open or mutate the personal Pennyglide database.
pub fn prepare_synthetic_db(app_local_data_dir: &Path) -> Result<PathBuf, Box<dyn Error>> {
    fs::create_dir_all(app_local_data_dir)?;
    let path = app_local_data_dir.join(DB_FILENAME);
    if path.exists() {
        verify_synthetic_fixture(&path)?;
        return Ok(path);
    }

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let new_file = options.open(&path)?;
    drop(new_file);

    let created = (|| -> Result<(), Box<dyn Error>> {
        let connection = Connection::open(&path)?;
        connection.execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE poc_metadata (
                 key TEXT PRIMARY KEY NOT NULL,
                 value TEXT NOT NULL
             );
             CREATE TABLE poc_transactions (
                 id INTEGER PRIMARY KEY NOT NULL,
                 kind TEXT NOT NULL CHECK(kind IN ('income', 'expense')),
                 amount_idr INTEGER NOT NULL CHECK(amount_idr >= 0)
             );
             INSERT INTO poc_metadata(key, value)
                 VALUES('fixture_kind', 'pennyglide-ipc-poc/synthetic/v1'),
                       ('opening_balance_idr', '1000000');
             INSERT INTO poc_transactions(id, kind, amount_idr) VALUES
                 (1, 'income', 500000),
                 (2, 'expense', 100000),
                 (3, 'expense', 25000);
             COMMIT;",
        )?;
        verify_synthetic_fixture(&path)?;
        Ok(())
    })();

    if let Err(error) = created {
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

pub fn read_snapshot(path: &Path) -> Result<DemoSnapshot, Box<dyn Error>> {
    verify_synthetic_fixture(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let opening: i64 = db.query_row(
        "SELECT CAST(value AS INTEGER) FROM poc_metadata
         WHERE key = 'opening_balance_idr'",
        [],
        |row| row.get(0),
    )?;
    let (income, expenses, count): (i64, i64, i64) = db.query_row(
        "SELECT COALESCE(SUM(CASE WHEN kind='income' THEN amount_idr ELSE 0 END),0),
                COALESCE(SUM(CASE WHEN kind='expense' THEN amount_idr ELSE 0 END),0),
                COUNT(*) FROM poc_transactions",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let balance = opening.checked_add(income)
        .and_then(|value| value.checked_sub(expenses))
        .ok_or("Synthetic balance overflow")?;
    Ok(DemoSnapshot {
        source: "synthetic-only",
        opening_balance_idr: opening,
        income_idr: income,
        expenses_idr: expenses,
        balance_idr: balance,
        transaction_count: count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("pennyglide-ipc-poc-{}-{nonce}", std::process::id()))
    }

    #[test]
    fn synthetic_balance_is_correct_and_reopen_is_read_only() {
        let dir = temp_dir();
        let file = prepare_synthetic_db(&dir).unwrap();
        let snapshot = read_snapshot(&file).unwrap();
        assert_eq!(snapshot.source, "synthetic-only");
        assert_eq!(snapshot.transaction_count, 3);
        assert_eq!(snapshot.income_idr, 500_000);
        assert_eq!(snapshot.expenses_idr, 125_000);
        assert_eq!(snapshot.balance_idr, 1_375_000);
        assert_eq!(file, prepare_synthetic_db(&dir).unwrap());
        assert_eq!(read_snapshot(&file).unwrap(), snapshot);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn foreign_database_is_not_rewritten_or_deleted() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(DB_FILENAME);
        let unrelated = b"THIS IS AN UNRELATED DATABASE";
        fs::write(&file, unrelated).unwrap();
        assert!(prepare_synthetic_db(&dir).is_err());
        assert_eq!(fs::read(&file).unwrap(), unrelated);
        fs::remove_dir_all(dir).unwrap();
    }
}
