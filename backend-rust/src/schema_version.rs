//! Versioned, all-or-nothing SQLite schema initialization with pre-upgrade recovery.
use crate::{backup_core,initialize};
use chrono::Utc;
use rand::random;
use rusqlite::{Connection,OptionalExtension};
use std::{
    error::Error,
    fs::{self,OpenOptions},
    io::Write,
    path::{Path,PathBuf}
};
pub const LATEST_VERSION:i64=6;

fn initialized_legacy_schema(db:&Connection)->rusqlite::Result<bool>{
    let exists=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='settings')",
        [],|r|r.get::<_,i64>(0))? !=0;
    if !exists{return Ok(false)}
    let ready:Option<String>=db.query_row(
        "SELECT value FROM settings WHERE key='initialized'",
        [],|r|r.get(0)).optional()?;
    Ok(ready.is_some())
}
fn backup_old_database(db:&Connection,path:&Path,old_version:i64)
    ->Result<PathBuf,Box<dyn Error>>{
    let bytes=backup_core::snapshot_legacy_bytes(db)?;
    let parent=path.parent().filter(|p|!p.as_os_str().is_empty())
        .unwrap_or_else(||Path::new("."));
    let dir=parent.join("backups");
    fs::create_dir_all(&dir)?;
    let filename=format!("Pennyglide_PreUpgrade_v{}_{}_{:016x}.sqlite3",
        old_version,Utc::now().format("%Y%m%d_%H%M%S"),random::<u64>());
    let destination=dir.join(filename);
    let mut options=OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]{
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file=options.open(&destination)?;
    if let Err(error)=file.write_all(&bytes).and_then(|_|file.sync_all()){
        drop(file); // Windows cannot delete an open file handle reliably.
        let _=fs::remove_file(&destination);
        return Err(Box::new(error))
    }
    drop(file);
    if let Err(error)=backup_core::verify_sqlite_integrity(&destination){
        let _=fs::remove_file(&destination);
        return Err(Box::new(error))
    }
    Ok(destination)
}
/// Rejects newer schemas before changing anything. Creates a verified
/// private pre-upgrade copy of an existing v0 database, then upgrades atomically.
pub fn initialize_versioned(db:&Connection,path:&Path)->Result<(),Box<dyn Error>>{
    let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0))?;
    if version>LATEST_VERSION{
        return Err(format!(
            "This Pennyglide database uses schema version {version}; app supports up to {LATEST_VERSION}. Upgrade the app instead of opening or modifying this file."
        ).into())
    }
    if version<0{
        return Err("SQLite reported an invalid schema version".into())
    }
    let backup_needed=version<LATEST_VERSION && initialized_legacy_schema(db)?;
    // Never create a backup file of a new empty DB. Existing personal v0
    // databases always require an integrity-checked backup before migrations.
    if backup_needed{
        let backup=backup_old_database(db,path,version)?;
        println!("Pennyglide created a private pre-upgrade recovery snapshot at {}",backup.display());
    }
    db.execute_batch("PRAGMA foreign_keys=ON; BEGIN IMMEDIATE")?;
    let result=(||->rusqlite::Result<()>{
        initialize(db)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations(
               version INTEGER PRIMARY KEY,
               applied_at TEXT NOT NULL,
               description TEXT NOT NULL
             );")?;
        if version<2 {
            db.execute_batch(
               "CREATE TABLE IF NOT EXISTS gmail_backfill_runs(
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  start_epoch INTEGER NOT NULL,
                  end_epoch INTEGER NOT NULL,
                  lookback_days INTEGER NOT NULL,
                  sender_fingerprint TEXT NOT NULL,
                  status TEXT NOT NULL CHECK(status IN ('running','completed','superseded')),
                  created_at TEXT NOT NULL,
                  finished_at TEXT,
                  CHECK(end_epoch>start_epoch)
                );
                CREATE INDEX IF NOT EXISTS ix_gmail_backfill_runs_status
                  ON gmail_backfill_runs(status,id);
                CREATE TABLE IF NOT EXISTS gmail_backfill_windows(
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  run_id INTEGER NOT NULL REFERENCES gmail_backfill_runs(id),
                  start_epoch INTEGER NOT NULL,
                  end_epoch INTEGER NOT NULL,
                  depth INTEGER NOT NULL DEFAULT 0,
                  status TEXT NOT NULL CHECK(status IN ('pending','completed','split','blocked')),
                  CHECK(end_epoch>start_epoch)
                );
                CREATE INDEX IF NOT EXISTS ix_gmail_backfill_windows_pending
                  ON gmail_backfill_windows(run_id,status,start_epoch);"
            )?;
            db.execute("INSERT OR IGNORE INTO schema_migrations(version,applied_at,description)
                 VALUES(2,?1,'Durable partitioned Gmail backfill windows')",
                 [Utc::now().to_rfc3339()])?;
            db.pragma_update(None,"user_version",2)?;
        }
        if version<3 {
            // Opening snapshot tables are created by investment_ledger::initialize
            // inside this all-or-nothing migration transaction. Existing data
            // receives a verified pre-upgrade backup before any schema changes.
            db.execute("INSERT OR IGNORE INTO schema_migrations(version,applied_at,description)
                VALUES(3,?1,'Investment opening stock and brokerage cash snapshots')",
                [Utc::now().to_rfc3339()])?;
            db.pragma_update(None,"user_version",3)?;
        }
        if version<4{
            // Pooled cash must start unknown: historical capital contributions
            // are never migrated into a liquid RDN cash balance.
            db.execute(
                "INSERT OR IGNORE INTO schema_migrations(version,applied_at,description)
                 VALUES(4,?1,'Pooled ownership, independent brokerage cash, dividends and reinvestments')",
                [Utc::now().to_rfc3339()])?;
            db.pragma_update(None,"user_version",4)?;
        }
        if version<5{
            // The inclusion table is created additively by investment_pool::initialize
            // after a verified backup of the pre-upgrade SQLite database.
            db.execute(
                "INSERT OR IGNORE INTO schema_migrations(version,applied_at,description)
                 VALUES(5,?1,'Historical reinvestment included in pooled opening stock snapshot')",
                [Utc::now().to_rfc3339()])?;
            db.pragma_update(None,"user_version",5)?;
        }
        if version<6{
            // Cash corrections are append-audited. Pre-upgrade copy is made
            // by initialize_versioned before creating these new tables.
            db.execute(
                "INSERT OR IGNORE INTO schema_migrations(version,applied_at,description)
                 VALUES(6,?1,'Audited RDN cash snapshot corrections')",
                [Utc::now().to_rfc3339()])?;
            db.pragma_update(None,"user_version",LATEST_VERSION)?;
        }
        Ok(())
    })();
    match result{
        Ok(())=>{db.execute_batch("COMMIT")?;Ok(())},
        Err(error)=>{let _=db.execute_batch("ROLLBACK");Err(Box::new(error))}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn initializes_schema_once_and_reopens_without_duplicate_seed(){
        let folder=std::env::temp_dir().join(format!("pg-migrations-{:016x}",random::<u64>()));
        fs::create_dir_all(&folder).unwrap();
        let file=folder.join("fresh.sqlite3");
        let db=Connection::open(&file).unwrap();
        initialize_versioned(&db,&file).unwrap();
        let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(version,LATEST_VERSION);
        let tx:i64=db.query_row("SELECT COUNT(*) FROM transactions",[],|r|r.get(0)).unwrap();
        initialize_versioned(&db,&file).unwrap();
        let after:i64=db.query_row("SELECT COUNT(*) FROM transactions",[],|r|r.get(0)).unwrap();
        assert_eq!(after,tx);
        drop(db);
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn legacy_v0_upgrade_keeps_data_and_creates_recovery_file(){
        let folder=std::env::temp_dir().join(format!("pg-upgrade-{:016x}",random::<u64>()));
        fs::create_dir_all(&folder).unwrap();
        let file=folder.join("legacy.sqlite3");
        let db=Connection::open(&file).unwrap();
        crate::initialize(&db).unwrap();
        db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category)
            VALUES('prior-user-expense','2026-11-17','Existing expense',25000,'expense','Cash','Other')",[]).unwrap();
        assert_eq!(db.query_row("PRAGMA user_version",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        initialize_versioned(&db,&file).unwrap();
        let backup_files=fs::read_dir(folder.join("backups")).unwrap()
            .filter_map(std::result::Result::ok).collect::<Vec<_>>();
        assert_eq!(backup_files.len(),1);
        let backup=backup_files[0].path();
        let old=Connection::open(&backup).unwrap();
        let old_cost:i64=old.query_row(
            "SELECT amount FROM transactions WHERE source_id='prior-user-expense'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(old_cost,25000);
        let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(version,LATEST_VERSION);
        let kept:i64=db.query_row("SELECT amount FROM transactions WHERE source_id='prior-user-expense'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(kept,25000);
        drop(old);drop(db);
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn pre_investments_legacy_database_is_backed_up_and_upgraded(){
        let folder=std::env::temp_dir().join(format!("pg-older-schema-{:016x}",random::<u64>()));
        fs::create_dir_all(&folder).unwrap();
        let file=folder.join("old.sqlite3");
        let db=Connection::open(&file).unwrap();
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
            INSERT INTO settings(key,value) VALUES
              ('initialized','true'),('data_mode','personal'),('account_balance','25000');").unwrap();
        initialize_versioned(&db,&file).unwrap();
        assert_eq!(db.query_row("PRAGMA user_version",[],|r|r.get::<_,i64>(0)).unwrap(),LATEST_VERSION);
        let transactions_exists:i64=db.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name='transactions'",[],|r|r.get(0)).unwrap();
        assert_eq!(transactions_exists,1);
        let saved=fs::read_dir(folder.join("backups")).unwrap().next().unwrap().unwrap().path();
        backup_core::verify_sqlite_integrity(&saved).unwrap();
        let legacy=Connection::open(&saved).unwrap();
        let old_tables:i64=legacy.query_row("SELECT COUNT(*) FROM sqlite_master
            WHERE name='investment_participants'",[],|r|r.get(0)).unwrap();
        assert_eq!(old_tables,0);
        drop(legacy);drop(db);
        fs::remove_dir_all(folder).unwrap();
    }




    #[test]
    fn v5_to_v6_preserves_rdn_snapshot_and_creates_audit_history_table(){
        let folder=std::env::temp_dir()
            .join(format!("pg-cash-audit-v6-{:016x}",random::<u64>()));
        fs::create_dir_all(&folder).unwrap();
        let path=folder.join("before-v6.sqlite3");
        let db=Connection::open(&path).unwrap();
        crate::initialize(&db).unwrap();
        db.execute(
            "INSERT INTO investment_pool_cash_baseline(id,amount,as_of,note,recorded_at)
             VALUES(1,191653,'2026-11-18','Actual broker balance','2026-11-18')",
            []).unwrap();
        db.execute_batch(
            "DROP TABLE investment_pool_cash_revisions;
             PRAGMA user_version=5;").unwrap();
        initialize_versioned(&db,&path).unwrap();
        let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(version,LATEST_VERSION);
        let actual:i64=db.query_row(
            "SELECT amount FROM investment_pool_cash_baseline WHERE id=1",
            [],|r|r.get(0)).unwrap();
        assert_eq!(actual,191_653);
        let audit_exists:i64=db.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
             AND name='investment_pool_cash_revisions'",[],|r|r.get(0)).unwrap();
        assert_eq!(audit_exists,1);
        let audits:i64=db.query_row(
            "SELECT COUNT(*) FROM investment_pool_cash_revisions",[],|r|r.get(0)).unwrap();
        assert_eq!(audits,0);
        let backups=fs::read_dir(folder.join("backups")).unwrap()
            .filter_map(Result::ok).collect::<Vec<_>>();
        assert_eq!(backups.len(),1);
        let old=Connection::open(backups[0].path()).unwrap();
        let old_version:i64=old.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(old_version,5);
        let missing:i64=old.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name='investment_pool_cash_revisions'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(missing,0);
        drop(old);drop(db);fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn v4_to_v5_preserves_historical_trades_and_creates_inclusion_mapping(){
        let folder=std::env::temp_dir()
            .join(format!("pg-historical-included-v5-{:016x}",random::<u64>()));
        fs::create_dir_all(&folder).unwrap();
        let path=folder.join("v4-before-upgrade.sqlite3");
        let db=Connection::open(&path).unwrap();
        crate::initialize(&db).unwrap();
        db.execute(
            "INSERT INTO investment_assets(ticker,exchange,shares_per_lot)
             VALUES('BMRI','IDX',100)",[]).unwrap();
        db.execute(
            "INSERT INTO investment_opening_positions(
              request_id,ticker,as_of,shares,average_buy_cents,cost_basis,note,recorded_at)
             VALUES('position-v4','BMRI','2026-11-18',6700,469403,31450001,'','2026-11-18')",
            []).unwrap();
        db.execute(
            "INSERT INTO investment_pool_reinvestments(
             request_id,ticker,traded_on,lots,price_per_share,fee,cost,note,recorded_at)
             VALUES('existing-reinvest-v4','BMRI','2026-11-18',2,3900,2000,782000,'','2026-11-18')",
            []).unwrap();
        db.execute_batch(
             "DROP TABLE investment_pool_cash_revisions;
             DROP TABLE investment_pool_opening_inclusions;
             PRAGMA user_version=4;").unwrap();
        initialize_versioned(&db,&path).unwrap();
        let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(version,LATEST_VERSION);
        let old_trade:i64=db.query_row(
            "SELECT cost FROM investment_pool_reinvestments
             WHERE request_id='existing-reinvest-v4'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(old_trade,782_000);
        let table_exists:i64=db.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
             AND name='investment_pool_opening_inclusions'",[],|r|r.get(0)).unwrap();
        assert_eq!(table_exists,1);
        let mapped:i64=db.query_row(
            "SELECT COUNT(*) FROM investment_pool_opening_inclusions",
            [],|r|r.get(0)).unwrap();
        assert_eq!(mapped,0); // no retroactive guess about historic purchase
        let backups=fs::read_dir(folder.join("backups")).unwrap()
            .filter_map(Result::ok).collect::<Vec<_>>();
        assert_eq!(backups.len(),1);
        let old=Connection::open(backups[0].path()).unwrap();
        let old_version:i64=old.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(old_version,4);
        let missing:i64=old.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name='investment_pool_opening_inclusions'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(missing,0);
        drop(old);drop(db);fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn v3_to_v4_keeps_contributions_without_minting_brokerage_cash(){
        let folder=std::env::temp_dir().join(format!("pg-pooled-v4-{:016x}",random::<u64>()));
        fs::create_dir_all(&folder).unwrap();
        let path=folder.join("old-v3.sqlite3");
        let db=Connection::open(&path).unwrap();
        crate::initialize(&db).unwrap();
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        db.execute("INSERT INTO investment_participants(name,created_at)
            VALUES('Rianti','2026-11-01')",[]).unwrap();
        db.execute("INSERT INTO investment_cash_events(
            request_id,participant_id,direction,amount,event_date,note,recorded_at)
            VALUES('legacy-capital-0001',1,'contribution',4000000,'2026-11-01','','2026-11-01')",[]).unwrap();
        db.execute_batch(
             "DROP TABLE investment_pool_cash_revisions;
             DROP TABLE investment_pool_opening_inclusions;
             DROP TABLE investment_pool_dividend_rights;
             DROP TABLE investment_pool_dividends;
             DROP TABLE investment_pool_reinvestments;
             DROP TABLE investment_pool_cash_baseline;
             PRAGMA user_version=3;").unwrap();
        initialize_versioned(&db,&path).unwrap();
        let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(version,LATEST_VERSION);
        let contributed:i64=db.query_row(
            "SELECT SUM(amount) FROM investment_cash_events WHERE direction='contribution'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(contributed,4_000_000);
        let rdn:i64=db.query_row(
            "SELECT COUNT(*) FROM investment_pool_cash_baseline",[],|r|r.get(0)).unwrap();
        assert_eq!(rdn,0);
        let backups=fs::read_dir(folder.join("backups")).unwrap()
            .filter_map(Result::ok).collect::<Vec<_>>();
        assert_eq!(backups.len(),1);
        let old=Connection::open(backups[0].path()).unwrap();
        let prev_version:i64=old.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(prev_version,3);
        let old_capital:i64=old.query_row(
            "SELECT SUM(amount) FROM investment_cash_events",[],|r|r.get(0)).unwrap();
        assert_eq!(old_capital,4_000_000);
        drop(old);drop(db);fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn v2_upgrade_preserves_records_and_adds_opening_tables_after_backup(){
        let folder=std::env::temp_dir().join(format!("pg-open-v3-{:016x}",random::<u64>()));
        fs::create_dir_all(&folder).unwrap();
        let path=folder.join("prior-v2.sqlite3");
        let db=Connection::open(&path).unwrap();
        crate::initialize(&db).unwrap();
        db.execute_batch(
            "DROP TABLE investment_opening_audit;
             DROP TABLE investment_opening_cash;
             DROP TABLE investment_opening_allocations;
             DROP TABLE investment_pool_cash_revisions;
             DROP TABLE investment_pool_opening_inclusions;
             DROP TABLE investment_opening_positions;
             PRAGMA user_version=2;
             UPDATE settings SET value='personal' WHERE key='data_mode';").unwrap();
        db.execute(
            "INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category)
             VALUES('preserved-v2-entry','2026-11-14','Pre-upgrade',25000,'expense','Manual','Other')",
            []).unwrap();
        initialize_versioned(&db,&path).unwrap();
        let version:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(version,LATEST_VERSION);
        let opening_tables:i64=db.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
             AND name IN ('investment_opening_positions','investment_opening_allocations',
                'investment_opening_cash','investment_opening_audit')",
            [],|r|r.get(0)).unwrap();
        assert_eq!(opening_tables,4);
        let saved:i64=db.query_row(
            "SELECT amount FROM transactions WHERE source_id='preserved-v2-entry'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(saved,25000);
        let backups=fs::read_dir(folder.join("backups")).unwrap()
            .filter_map(Result::ok).collect::<Vec<_>>();
        assert_eq!(backups.len(),1);
        let old=Connection::open(backups[0].path()).unwrap();
        let has_open:i64=old.query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE name='investment_opening_positions'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(has_open,0);
        let older:i64=old.query_row(
            "SELECT amount FROM transactions WHERE source_id='preserved-v2-entry'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(older,25000);
        drop(old);drop(db);
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn v1_upgrade_creates_verified_snapshot_and_durable_window_tables(){
        let folder=std::env::temp_dir().join(format!("pg-backfill-v2-{:016x}",random::<u64>()));
        fs::create_dir_all(&folder).unwrap();
        let path=folder.join("before.sqlite3");
        let db=Connection::open(&path).unwrap();
        crate::initialize(&db).unwrap();
        db.pragma_update(None,"user_version",1).unwrap();
        db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category)
          VALUES('old-v1-expense','2026-11-14','Old expense',22000,'expense','Cash','Other')",[]).unwrap();
        initialize_versioned(&db,&path).unwrap();
        let v:i64=db.query_row("PRAGMA user_version",[],|r|r.get(0)).unwrap();
        assert_eq!(v,LATEST_VERSION);
        let windows:i64=db.query_row(
          "SELECT count(*) FROM sqlite_master WHERE name='gmail_backfill_windows'",
          [],|r|r.get(0)).unwrap();
        assert_eq!(windows,1);
        let backup=fs::read_dir(folder.join("backups")).unwrap().next().unwrap().unwrap().path();
        let original=Connection::open(&backup).unwrap();
        let preserved:i64=original.query_row(
          "SELECT amount FROM transactions WHERE source_id='old-v1-expense'",
          [],|r|r.get(0)).unwrap();
        assert_eq!(preserved,22000);
        drop(original);drop(db);
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn future_version_is_read_only_rejected_without_changes(){
        let db=Connection::open_in_memory().unwrap();
        db.pragma_update(None,"user_version",LATEST_VERSION+50).unwrap();
        assert!(initialize_versioned(&db,Path::new(":memory:")).is_err());
        let table_count:i64=db.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",[],|r|r.get(0)).unwrap();
        assert_eq!(table_count,0);
    }
}
