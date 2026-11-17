//! Privacy-preserving, consistent SQLite backup and non-destructive recovery.
//! Backups contain private financial records: they are plaintext and the user
//! must store them securely. OAuth refresh tokens in OS keyring are NOT included.
use rand::random;
use rusqlite::{backup::{Backup,StepResult},Connection,OpenFlags};
use serde::Serialize;
use std::{
    fmt::{Display,Formatter},
    fs::{self,OpenOptions},
    path::{Path,PathBuf},
    time::{Duration,Instant}
};

#[derive(Debug)]
pub struct BackupError(String);
impl Display for BackupError{
    fn fmt(&self,f:&mut Formatter<'_>)->std::fmt::Result{write!(f,"{}",self.0)}
}
impl std::error::Error for BackupError{}
impl From<std::io::Error> for BackupError{
    fn from(err:std::io::Error)->Self{Self(format!("File operation failed: {err}"))}
}
impl From<rusqlite::Error> for BackupError{
    fn from(err:rusqlite::Error)->Self{Self(format!("SQLite operation failed: {err}"))}
}
type Result<T>=std::result::Result<T,BackupError>;

#[derive(Debug,Serialize)]
pub struct BackupSummary{
    pub mode:String,
    pub transaction_count:i64,
    pub goal_count:i64,
    pub investor_count:i64,
    pub recorded_trade_count:i64,
}
struct RemoveOnDrop(Option<PathBuf>);
fn remove_sqlite_sidecars(path:&Path){
    for suffix in ["-wal","-shm","-journal"]{
        let mut name=path.as_os_str().to_os_string();
        name.push(suffix);
        let _=fs::remove_file(PathBuf::from(name));
    }
}
impl Drop for RemoveOnDrop{
    fn drop(&mut self){
        if let Some(path)=self.0.take(){
            let _=fs::remove_file(&path);
            remove_sqlite_sidecars(&path);
        }
    }
}
fn create_private_file(parent:&Path,prefix:&str)->Result<PathBuf>{
    fs::create_dir_all(parent)?;
    for _ in 0..8{
        let path=parent.join(format!(".{prefix}-{:016x}.sqlite3",random::<u64>()));
        let mut opts=OpenOptions::new();opts.write(true).create_new(true);
        #[cfg(unix)]{
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path){
            Ok(file)=>{drop(file);return Ok(path)},
            Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
            Err(e)=>return Err(e.into())
        }
    }
    Err(BackupError("Could not reserve unique backup file".into()))
}
fn copy_consistent(source:&Connection,destination:&Path)->Result<()>{
    let mut target=Connection::open(destination)?;
    {
        let backup=Backup::new(source,&mut target)?;
        let start=Instant::now();
        loop{
            // Avoid holding the app's database mutex forever if another
            // process locks the database or the disk stalls.
            if start.elapsed()>Duration::from_secs(45){
                return Err(BackupError("Backup timed out while reading SQLite pages".into()))
            }
            match backup.step(128)?{
                StepResult::Done=>break,
                StepResult::More=>(),
                StepResult::Busy|StepResult::Locked=>
                    std::thread::sleep(Duration::from_millis(10)),
                _=>std::thread::sleep(Duration::from_millis(5))
            }
        }
    }
    // The snapshot must be one portable SQLite file, without any WAL
    // sidecars that a downloaded .sqlite3 file would silently omit.
    target.pragma_update(None,"journal_mode","DELETE")?;
    target.close().map_err(|(_,error)|BackupError(format!("Could not close snapshot: {error}")))?;
    Ok(())
}
pub fn verify_sqlite_integrity(path:&Path)->Result<()>{
    if !path.is_file(){return Err(BackupError("Backup file does not exist".into()))}
    let db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let integrity:String=db.query_row("PRAGMA integrity_check",[],|r|r.get(0))?;
    if integrity!="ok"{return Err(BackupError("SQLite integrity check failed".into()))}
    let mut statement=db.prepare("PRAGMA foreign_key_check")?;
    if statement.query([])?.next()?.is_some(){
        return Err(BackupError("Snapshot contains invalid foreign keys".into()))
    }
    Ok(())
}
pub fn verify_backup(path:&Path)->Result<BackupSummary>{
    verify_sqlite_integrity(path)?;
    let db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tables:i64=db.query_row(
      "SELECT COUNT(*) FROM sqlite_master WHERE type='table'
       AND name IN ('settings','transactions','goals','investment_participants','investment_trades')",
      [],|r|r.get(0))?;
    if tables!=5{
        return Err(BackupError("Not a supported Pennyglide database snapshot".into()))
    }
    let mode:String=db.query_row("SELECT value FROM settings WHERE key='data_mode'",
       [],|r|r.get(0))?;
    if mode!="personal" && mode!="demo"{
        return Err(BackupError("Backup has an unsupported workspace mode".into()))
    }
    let count=|table:&str|->Result<i64>{
        // Only internal compile-time table identifiers are ever used.
        let sql=match table {
            "transactions"=>"SELECT COUNT(*) FROM transactions",
            "goals"=>"SELECT COUNT(*) FROM goals",
            "investment_participants"=>"SELECT COUNT(*) FROM investment_participants",
            "investment_trades"=>"SELECT COUNT(*) FROM investment_trades",
            _=>return Err(BackupError("Unknown summary category".into()))
        };
        Ok(db.query_row(sql,[],|r|r.get(0))?)
    };
    Ok(BackupSummary{
        mode,transaction_count:count("transactions")?,goal_count:count("goals")?,
        investor_count:count("investment_participants")?,
        recorded_trade_count:count("investment_trades")?
    })
}
/// Used only for pre-migration recovery of older Rust database layouts.
pub fn snapshot_legacy_bytes(source:&Connection)->Result<Vec<u8>>{
    snapshot_bytes_inner(source,false)
}
/// Consistent online snapshot; the temporary private file is ALWAYS removed.
pub fn snapshot_bytes(source:&Connection)->Result<Vec<u8>>{
    snapshot_bytes_inner(source,true)
}
fn snapshot_bytes_inner(source:&Connection,require_current_schema:bool)->Result<Vec<u8>>{
    let location:String=source.query_row(
        "SELECT file FROM pragma_database_list WHERE name='main'",
        [],|r|r.get(0)).unwrap_or_default();
    let parent=Path::new(&location).parent()
        .filter(|p|!location.is_empty()&&!p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let path=create_private_file(&parent,"pennyglide-export")?;
    let _cleanup=RemoveOnDrop(Some(path.clone()));
    copy_consistent(source,&path)?;
    if require_current_schema{verify_backup(&path)?;}
    else{verify_sqlite_integrity(&path)?;}
    let data=fs::read(&path)?;
    // Guard against accidentally loading a huge SQLite file into RAM.
    if data.len()>200*1024*1024{
        return Err(BackupError("Backup is larger than the 200 MB browser download limit".into()))
    }
    Ok(data)
}
/// Restore into a NEW path, never overwrite a running or existing database.
pub fn restore_to_new_file(source:&Path,destination:&Path)->Result<BackupSummary>{
    verify_backup(source)?;
    if destination.exists(){
        return Err(BackupError("Refusing to overwrite an existing database file".into()))
    }
    let parent=destination.parent().filter(|p|!p.as_os_str().is_empty())
        .unwrap_or_else(||Path::new("."));
    fs::create_dir_all(parent)?;
    let mut file_options=OpenOptions::new();
    file_options.write(true).create_new(true);
    #[cfg(unix)]{
        use std::os::unix::fs::OpenOptionsExt;
        file_options.mode(0o600);
    }
    let _reserved=file_options.open(destination)?;
    drop(_reserved);
    let mut cleanup=RemoveOnDrop(Some(destination.to_path_buf()));
    let source_db=Connection::open_with_flags(source,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    copy_consistent(&source_db,destination)?;
    let report=verify_backup(destination)?;
    cleanup.0=None; // verified restored copy is retained
    Ok(report)
}
