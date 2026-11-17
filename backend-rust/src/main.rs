//! Pennyglide local-first Rust API.
//! Runs on loopback; Gmail integration is opt-in and requires user OAuth consent.
mod gmail;
mod mandiri;
use axum::{
    extract::{Path, Query, State},
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use chrono::{Datelike, NaiveDate, Utc};
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tower_http::cors::CorsLayer;

#[derive(Clone)]
struct AppState {
    conn: Arc<Mutex<Connection>>,
    gmail: gmail::GmailService,
}

type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"detail": self.1}))).into_response()
    }
}
impl From<rusqlite::Error> for ApiError {
    fn from(err: rusqlite::Error) -> Self {
        eprintln!("database error: {err}");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, "Local database error".into())
    }
}
fn invalid(msg: &str) -> ApiError { ApiError(StatusCode::UNPROCESSABLE_ENTITY, msg.into()) }
fn not_found(msg: &str) -> ApiError { ApiError(StatusCode::NOT_FOUND, msg.into()) }
fn lock(s: &AppState) -> ApiResult<std::sync::MutexGuard<'_, Connection>> {
    s.conn.lock().map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "Database lock poisoned".into()))
}

#[derive(Serialize, Clone)]
struct Transaction {
    id: i64, source_id: String, date: String, merchant: String, amount: i64,
    kind: String, method: String, category: String, needs_review: i64, description: String,
}
#[derive(Serialize, Clone)]
struct Goal {
    id: i64, name: String, target: i64, allocated: i64, funded: i64, progress: f64,
}
#[derive(Serialize)]
struct MoneyState {
    bank_balance: i64, reserved: i64, available: i64, unfunded: i64, last_verified: Option<String>,
}
#[derive(Serialize)]
struct Totals { income: i64, expense: i64 }

fn setting(db: &Connection, key: &str) -> ApiResult<Option<String>> {
    Ok(db.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional()?)
}
fn money_state(db: &Connection) -> ApiResult<MoneyState> {
    let balance: i64 = setting(db, "account_balance")?.unwrap_or_else(|| "0".into()).parse()
        .map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "Invalid saved bank balance".into()))?;
    let reserved: i64 = db.query_row("SELECT COALESCE(SUM(allocated),0) FROM goals", [], |r| r.get(0))?;
    Ok(MoneyState {
        bank_balance: balance, reserved, available: balance.saturating_sub(reserved).max(0),
        unfunded: reserved.saturating_sub(balance).max(0), last_verified: setting(db, "balance_check_date")?,
    })
}
fn transactions(db: &Connection) -> ApiResult<Vec<Transaction>> {
    let mut stmt = db.prepare("SELECT id,source_id,date,merchant,amount,kind,method,category,needs_review,description FROM transactions ORDER BY date DESC,id DESC")?;
    let rows = stmt.query_map([], |r| Ok(Transaction {
        id:r.get(0)?, source_id:r.get(1)?, date:r.get(2)?, merchant:r.get(3)?,
        amount:r.get(4)?, kind:r.get(5)?, method:r.get(6)?, category:r.get(7)?,
        needs_review:r.get(8)?, description:r.get(9)?,
    }))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
fn goals(db: &Connection) -> ApiResult<Vec<Goal>> {
    let mut remaining = money_state(db)?.bank_balance;
    let mut stmt = db.prepare("SELECT id,name,target,allocated FROM goals ORDER BY id")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,i64>(2)?, r.get::<_,i64>(3)?)))?;
    let mut result = Vec::new();
    for row in rows {
        let (id,name,target,allocated) = row?;
        let funded = allocated.min(remaining).max(0);
        remaining = remaining.saturating_sub(funded);
        let progress = if target > 0 { (funded as f64 * 1000.0 / target as f64).round() / 10.0 } else { 0.0 };
        result.push(Goal {id,name,target,allocated,funded,progress});
    }
    Ok(result)
}
fn totals(txs: &[Transaction]) -> Totals {
    Totals {
        income: txs.iter().filter(|t|t.kind=="income").map(|t|t.amount).sum(),
        expense: txs.iter().filter(|t|t.kind=="expense").map(|t|t.amount).sum(),
    }
}
fn streak(db: &Connection) -> ApiResult<i64> {
    let mut stmt = db.prepare("SELECT timestamp FROM allocations")?;
    let recorded = stmt.query_map([], |r| r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut weeks: BTreeSet<(i32,u32)> = BTreeSet::new();
    for item in recorded {
        let day = item.get(..10).and_then(|x|NaiveDate::parse_from_str(x,"%Y-%m-%d").ok());
        if let Some(d) = day { let w=d.iso_week(); weeks.insert((w.year(),w.week())); }
    }
    let mut day=Utc::now().date_naive();
    let mut count=0i64;
    // A missed current week is allowed until it is complete.
    if !weeks.contains(&(day.iso_week().year(),day.iso_week().week())) { day-=chrono::Duration::weeks(1); }
    for _ in 0..260 {
        let w=day.iso_week();
        if !weeks.contains(&(w.year(),w.week())) { break; }
        count+=1;
        day-=chrono::Duration::weeks(1);
    }
    Ok(count)
}
fn breakdown(txs: &[Transaction]) -> (BTreeMap<String,i64>,BTreeMap<String,i64>) {
    let (mut categories,mut methods)=(BTreeMap::new(),BTreeMap::new());
    for t in txs.iter().filter(|t| t.kind=="expense") {
        *categories.entry(t.category.clone()).or_insert(0)+=t.amount;
        *methods.entry(t.method.clone()).or_insert(0)+=t.amount;
    }
    (categories,methods)
}

async fn health(State(s):State<AppState>) -> ApiResult<Json<Value>> {
    let db=lock(&s)?;
    let mode=setting(&db,"data_mode")?.unwrap_or_else(||"demo".into());
    Ok(Json(json!({"ok":true,"mode":format!("local-{mode}"),"backend":"rust"})))
}
async fn dashboard(State(s):State<AppState>) -> ApiResult<Json<Value>> {
    let gmail_status=gmail::summary(&s).await;
    let db=lock(&s)?;
    let txs=transactions(&db)?;
    let t=totals(&txs);
    let (categories,methods)=breakdown(&txs);
    let score=if t.income>0 {
        Some((40.0 + (t.income.saturating_sub(t.expense).max(0) as f64 / t.income as f64).min(1.0)*65.0).round().min(100.0) as i64)
    } else { None };
    let review_count=txs.iter().filter(|t|t.needs_review!=0).count();
    let data_mode=setting(&db,"data_mode")?.unwrap_or_else(||"demo".into());
    Ok(Json(json!({
        "data_mode":data_mode,"balance":money_state(&db)?,"totals":t,"score":score,
        "score_disclaimer":"Internal estimate, not a credit score",
        "goals":goals(&db)?,"streak_weeks":streak(&db)?,
        "review_count":review_count,"transactions":txs.iter().take(8).cloned().collect::<Vec<_>>(),
        "categories":categories,"methods":methods,
        "sync":gmail_status
    })))
}
async fn list_transactions(State(s):State<AppState>) -> ApiResult<Json<Vec<Transaction>>> {
    let db=lock(&s)?;Ok(Json(transactions(&db)?))
}
async fn list_goals(State(s):State<AppState>) -> ApiResult<Json<Vec<Goal>>> {
    let db=lock(&s)?;Ok(Json(goals(&db)?))
}
#[derive(Deserialize)]
struct CategoryUpdate {category:String, remember_merchant:bool}
async fn correct_category(State(s):State<AppState>,Path(id):Path<i64>,Json(payload):Json<CategoryUpdate>) -> ApiResult<Json<Value>> {
    let category=payload.category.trim();
    if category.len()<2 || category.len()>60 {return Err(invalid("Category must be 2–60 characters"));}
    let mut db=lock(&s)?;
    let tr=db.transaction()?;
    let merchant=tr.query_row("SELECT merchant FROM transactions WHERE id=?1",[id],|r|r.get::<_,String>(0)).optional()?
        .ok_or_else(||not_found("Transaction not found"))?;
    tr.execute("UPDATE transactions SET category=?1, needs_review=0 WHERE id=?2",params![category,id])?;
    if payload.remember_merchant && merchant!="Unknown recipient" {
        tr.execute("INSERT INTO merchant_rules(merchant,category) VALUES (?1,?2) ON CONFLICT(merchant) DO UPDATE SET category=excluded.category",
            params![merchant,category])?;
    }
    tr.commit()?;
    Ok(Json(json!({"ok":true,"id":id,"category":category})))
}
#[derive(Deserialize)]
struct GoalCreate {name:String,target:i64}
async fn create_goal(State(s):State<AppState>,Json(payload):Json<GoalCreate>) -> ApiResult<(StatusCode,Json<Value>)> {
    let name=payload.name.trim();
    if name.len()<2 || name.len()>100 || !(1..=1_000_000_000_000i64).contains(&payload.target) {
        return Err(invalid("Goal name or target is invalid"));
    }
    let db=lock(&s)?;
    db.execute("INSERT INTO goals(name,target) VALUES (?1,?2)",params![name,payload.target])?;
    Ok((StatusCode::CREATED,Json(json!({"id":db.last_insert_rowid(),"name":name,"target":payload.target,"allocated":0}))))
}
#[derive(Deserialize)]
struct AllocationCreate {amount:i64}
async fn allocate(State(s):State<AppState>,Path(id):Path<i64>,Json(p):Json<AllocationCreate>) -> ApiResult<Json<Value>> {
    if p.amount<=0 || p.amount>1_000_000_000_000 {return Err(invalid("Invalid allocation amount"))}
    let mut db=lock(&s)?;let tr=db.transaction()?;
    let allocated=tr.query_row("SELECT allocated FROM goals WHERE id=?1",[id],|r|r.get::<_,i64>(0)).optional()?
        .ok_or_else(||not_found("Goal not found"))?;
    let available=money_state(&tr)?.available;
    if p.amount>available {return Err(ApiError(StatusCode::BAD_REQUEST,"Allocation exceeds unreserved balance".into()))}
    tr.execute("UPDATE goals SET allocated=allocated+?1 WHERE id=?2",params![p.amount,id])?;
    tr.execute("INSERT INTO allocations(goal_id,amount,timestamp) VALUES (?1,?2,?3)",params![id,p.amount,Utc::now().to_rfc3339()])?;
    tr.commit()?;
    Ok(Json(json!({"ok":true,"goal_id":id,"allocated":allocated+p.amount,"available":available-p.amount})))
}
#[derive(Deserialize)]
struct BalanceUpdate {balance:i64}
async fn reconcile(State(s):State<AppState>,Json(p):Json<BalanceUpdate>) -> ApiResult<Json<MoneyState>> {
    if !(0..=1_000_000_000_000i64).contains(&p.balance) {return Err(invalid("Invalid bank balance"))}
    let mut db=lock(&s)?;let tr=db.transaction()?;
    let day=Utc::now().date_naive().to_string();
    tr.execute("INSERT INTO settings(key,value) VALUES('account_balance',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[p.balance.to_string()])?;
    tr.execute("INSERT INTO settings(key,value) VALUES('balance_check_date',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[day])?;
    tr.execute("INSERT INTO balance_checks(balance,timestamp) VALUES(?1,?2)",params![p.balance,Utc::now().to_rfc3339()])?;
    tr.commit()?;
    Ok(Json(money_state(&db)?))
}
#[derive(Deserialize)]
struct SimulatorQuery {price:i64,saved:Option<i64>,monthly:Option<i64>}
fn months_needed(needed:i64,monthly:i64)->Option<i64>{
    if needed<=0 {Some(0)} else if monthly<=0 {None} else {Some((needed+monthly-1)/monthly)}
}
async fn simulator(State(s):State<AppState>,Query(p):Query<SimulatorQuery>) -> ApiResult<Json<Value>> {
    if p.price<=0 || p.price>1_000_000_000_000 {return Err(invalid("Invalid purchase price"))}
    let saved=p.saved.unwrap_or(0);
    if saved<0{return Err(invalid("Saved cannot be negative"))}
    if p.monthly.is_some_and(|x|x<0){return Err(invalid("Monthly capacity cannot be negative"))}
    let db=lock(&s)?;let t=totals(&transactions(&db)?);
    let monthly=p.monthly.unwrap_or(t.income.saturating_sub(t.expense).max(0));
    let needed=p.price.saturating_sub(saved).max(0);
    let scenarios=[
        ("Conservative",(monthly as f64 * 0.7) as i64),
        ("Realistic",monthly),
        ("Optimistic",(monthly as f64*1.2) as i64),
    ].into_iter().map(|(label,rate)|json!({"label":label,"monthly":rate,"months":months_needed(needed,rate)})).collect::<Vec<_>>();
    Ok(Json(json!({"price":p.price,"saved":saved,"needed":needed,"monthly_capacity":monthly,
      "scenarios":scenarios,"disclaimer":"Illustrative only; incomplete emails or irregular income can invalidate projections."})))
}
async fn reports(State(s):State<AppState>) -> ApiResult<Json<Value>> {
    let db=lock(&s)?;let txs=transactions(&db)?;
    let mut months:BTreeMap<String,(i64,i64)>=BTreeMap::new();
    for t in &txs {
        let key=t.date.get(..7).unwrap_or(&t.date).to_string();
        let e=months.entry(key).or_insert((0,0));
        if t.kind=="income"{e.0+=t.amount}else{e.1+=t.amount}
    }
    let months=months.into_iter().map(|(month,(income,expense))|json!({"month":month,"income":income,"expense":expense})).collect::<Vec<_>>();
    let (categories,_)=breakdown(&txs);
    Ok(Json(json!({"months":months,"categories":categories,"totals":totals(&txs)})))
}
#[derive(Deserialize)]
struct DemoNotification {source_id:String,subject:String,body:String,date:Option<String>}
#[derive(Serialize)]
struct ParsedNotification {merchant:String,amount:i64,kind:String,method:String,category:String,needs_review:bool,description:String}
fn parse_idr_amount(raw:&str)->Option<i64>{
    let value=raw.trim();
    // Only unambiguous Indonesian grouped rupiah values; optional ,00 cents.
    let whole=if let Some((prefix,decimals))=value.rsplit_once(','){
        if decimals!="00"{return None}
        prefix
    }else{value};
    let parts=whole.split('.').collect::<Vec<_>>();
    if parts.len()>1 {
        if parts[0].is_empty()||parts[0].len()>3||!parts[0].chars().all(|c|c.is_ascii_digit()){return None}
        if parts[1..].iter().any(|p|p.len()!=3||!p.chars().all(|c|c.is_ascii_digit())){return None}
    }else if !whole.chars().all(|c|c.is_ascii_digit()){return None}
    let n=whole.replace('.',"").parse::<i64>().ok()?;
    if !(1..=1_000_000_000_000).contains(&n){return None}
    Some(n)
}
fn parse_notification(subject:&str,body:&str)->Option<ParsedNotification>{
    let joined=format!("{subject}\n{body}");
    let lower=joined.to_lowercase();
    // Demo-only conservative recognizer; do NOT treat arbitrary emails as bank transactions.
    if !(lower.contains("mandiri") && lower.contains("berhasil")) {return None}
    let value=Regex::new(r"(?i)(?:Rp\.?|IDR)\s*([\d.,]+)").ok()?.captures(&joined)?.get(1)?.as_str();
    let amount=parse_idr_amount(value)?;
    let merchant=Regex::new(r"(?im)^(?:Penerima|Merchant)\s*:\s*(.+)$").ok()?
        .captures(&joined)?.get(1)?.as_str().trim().to_string();
    if merchant.len()<2{return None}
    let income=lower.contains("dana masuk")||lower.contains("kredit");
    let method=if lower.contains("qris"){"QRIS"}else if lower.contains("transfer"){"Transfer"}else{"Debit"};
    Some(ParsedNotification{merchant,amount,kind:if income{"income"}else{"expense"}.into(),method:method.into(),
        category:if income{"Income"}else{"Uncategorized"}.into(),needs_review:!income,
        description:"Imported from manually submitted demo notification (not Gmail)".into()})
}
async fn demo_notification(State(s):State<AppState>,Json(p):Json<DemoNotification>) -> ApiResult<(StatusCode,Json<Value>)> {
    if p.source_id.trim().len()<3||p.source_id.len()>200||p.subject.is_empty()||p.body.len()>10000 {
        return Err(invalid("Invalid demo notification"))}
    let mut parsed=parse_notification(&p.subject,&p.body).ok_or_else(||invalid("Could not confidently parse a transaction"))?;
    let posted=match p.date {
        Some(date)=>NaiveDate::parse_from_str(&date,"%Y-%m-%d").map_err(|_|invalid("Use YYYY-MM-DD date"))?.to_string(),
        None=>Utc::now().date_naive().to_string(),
    };
    let db=lock(&s)?;
    if db.query_row("SELECT id FROM transactions WHERE source_id=?1",[&p.source_id],|r|r.get::<_,i64>(0)).optional()?.is_some() {
        return Err(ApiError(StatusCode::CONFLICT,"Source ID already imported".into()))
    }
    if parsed.kind=="expense" {
        if let Some(cat)=db.query_row("SELECT category FROM merchant_rules WHERE merchant=?1 COLLATE NOCASE",[&parsed.merchant],|r|r.get::<_,String>(0)).optional()? {
            parsed.category=cat;parsed.needs_review=false;
        }
    }
    db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category,needs_review,description) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![p.source_id,posted,parsed.merchant,parsed.amount,parsed.kind,parsed.method,parsed.category,parsed.needs_review as i64,parsed.description])?;
    Ok((StatusCode::CREATED,Json(json!({"id":db.last_insert_rowid(),"message":"Demo transaction imported locally; no Gmail access"}))))
}

fn initialize(db:&Connection) -> rusqlite::Result<()> {
    db.execute_batch(r#"
        PRAGMA foreign_keys=ON;
        CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS transactions(
          id INTEGER PRIMARY KEY AUTOINCREMENT,source_id TEXT UNIQUE NOT NULL,date TEXT NOT NULL,
          merchant TEXT NOT NULL,amount INTEGER NOT NULL CHECK(amount>0),kind TEXT NOT NULL CHECK(kind IN ('income','expense')),
          method TEXT NOT NULL,category TEXT NOT NULL,needs_review INTEGER NOT NULL DEFAULT 0,description TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS ix_tx_date ON transactions(date);
        CREATE TABLE IF NOT EXISTS merchant_rules(merchant TEXT PRIMARY KEY COLLATE NOCASE,category TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS goals(id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT NOT NULL,
          target INTEGER NOT NULL CHECK(target>0),allocated INTEGER NOT NULL DEFAULT 0 CHECK(allocated>=0));
        CREATE TABLE IF NOT EXISTS allocations(id INTEGER PRIMARY KEY AUTOINCREMENT,
          goal_id INTEGER NOT NULL REFERENCES goals(id), amount INTEGER NOT NULL CHECK(amount>0), timestamp TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS balance_checks(id INTEGER PRIMARY KEY AUTOINCREMENT,
          balance INTEGER NOT NULL CHECK(balance>=0),timestamp TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS gmail_seen(
          email_id TEXT PRIMARY KEY, status TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS gmail_candidates(
          id INTEGER PRIMARY KEY AUTOINCREMENT,email_id TEXT NOT NULL UNIQUE,
          date TEXT NOT NULL,merchant TEXT NOT NULL,amount INTEGER NOT NULL CHECK(amount>0),
          kind TEXT NOT NULL CHECK(kind IN ('income','expense')),method TEXT NOT NULL,
          category TEXT NOT NULL,status TEXT NOT NULL CHECK(status IN ('pending','approved','rejected')));
        CREATE INDEX IF NOT EXISTS ix_gmail_candidates_status ON gmail_candidates(status);
    "#)?;
    let initialized:Option<String>=db.query_row("SELECT value FROM settings WHERE key='initialized'",[],|r|r.get(0)).optional()?;
    if initialized.is_some() {return Ok(())}
    // Personal databases are not seeded with fake balances, transactions, or savings goals.
    if std::env::var("PENNYGLIDE_DATA_MODE").unwrap_or_default().eq_ignore_ascii_case("personal") {
        db.execute_batch("BEGIN IMMEDIATE")?;
        let setup=(||->rusqlite::Result<()> {
            for (key,value) in [("initialized","true"),("account_balance","0"),("data_mode","personal")] {
                db.execute("INSERT INTO settings(key,value) VALUES(?1,?2)",params![key,value])?;
            }
            Ok(())
        })();
        return match setup {
            Ok(())=>db.execute_batch("COMMIT"),
            Err(err)=>{let _=db.execute_batch("ROLLBACK");Err(err)},
        };
    }
    db.execute_batch("BEGIN IMMEDIATE")?;
    let setup=(||->rusqlite::Result<()>{
        for (k,v) in [("initialized","true"),("account_balance","7850000"),
                      ("balance_check_date","2026-11-16"),("data_mode","demo")] {
            db.execute("INSERT INTO settings(key,value) VALUES (?1,?2)",params![k,v])?;
        }
        let examples=[
            ("demo-001","2026-11-03","Monthly allowance",3500000,"income","Transfer","Income",0,"Monthly incoming transfer"),
            ("demo-002","2026-11-05","Groceries",452000,"expense","QRIS","Groceries",0,"Food groceries"),
            ("demo-003","2026-11-06","Gym membership",325000,"expense","Transfer","Membership",0,"Monthly gym fee"),
            ("demo-004","2026-11-07","Spotify Premium",54990,"expense","Debit","Subscriptions",0,"Recurring payment"),
            ("demo-005","2026-11-08","Gas station",230000,"expense","QRIS","Transport",0,"Fuel"),
            ("demo-006","2026-11-09","Coffee Shop",58000,"expense","QRIS","Food & drinks",0,"Coffee"),
            ("demo-007","2026-11-10","Internet bill",289000,"expense","Transfer","Utilities",0,"Monthly internet"),
            ("demo-008","2026-11-11","Lunch",88000,"expense","QRIS","Food & drinks",0,"Lunch"),
            ("demo-009","2026-11-12","Ride hailing",126000,"expense","QRIS","Transport",0,"Transport"),
            ("demo-010","2026-11-13","Unknown recipient",120000,"expense","Transfer","Uncategorized",1,"Unclear transfer purpose"),
            ("demo-011","2026-11-14","PT Media Digital",79000,"expense","Transfer","Uncategorized",1,"Possibly subscription"),
            ("demo-012","2026-11-16","Kopi Tuku",42000,"expense","QRIS","Uncategorized",1,"Suggested: Food & drinks"),
            ("demo-013","2026-11-08","Miscellaneous",506010,"expense","Debit","Other",0,"Other demo spending"),
        ];
        for (id,day,merchant,amount,kind,method,category,review,description) in examples {
            db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category,needs_review,description) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![id,day,merchant,amount,kind,method,category,review,description])?;
        }
        for (name,target,allocated) in [("New laptop",12000000,1100000),("Holiday fund",5000000,750000)] {
            db.execute("INSERT INTO goals(name,target,allocated) VALUES(?1,?2,?3)",params![name,target,allocated])?;
        }
        for (merchant,category) in [("Spotify Premium","Subscriptions"),("Gym membership","Membership"),("Coffee Shop","Food & drinks")] {
            db.execute("INSERT INTO merchant_rules(merchant,category) VALUES(?1,?2)",params![merchant,category])?;
        }
        Ok(())
    })();
    match setup {Ok(())=>db.execute_batch("COMMIT"),Err(e)=>{let _=db.execute_batch("ROLLBACK");Err(e)}}
}
#[tokio::main]
async fn main() -> Result<(),Box<dyn std::error::Error>> {
    // Local-only .env settings are not tracked by Git.
    dotenvy::dotenv().ok();
    let path=std::env::var("PENNYGLIDE_DB_PATH")
        .map(PathBuf::from).unwrap_or_else(|_|PathBuf::from("data/pennyglide.sqlite3"));
    if let Some(parent)=path.parent(){std::fs::create_dir_all(parent)?;}
    let connection=Connection::open(path)?;
    initialize(&connection)?;
    let state=AppState{conn:Arc::new(Mutex::new(connection)),gmail:gmail::GmailService::new()?};
    gmail::spawn_poll(state.clone());
    let cors=CorsLayer::new()
        .allow_origin(["http://127.0.0.1:9999".parse::<axum::http::HeaderValue>()?, "http://localhost:9999".parse::<axum::http::HeaderValue>()?])
        .allow_methods([Method::GET,Method::POST,Method::PATCH])
        .allow_headers([header::CONTENT_TYPE]);
    let router=Router::new()
        .route("/api/health",get(health))
        .route("/api/dashboard",get(dashboard))
        .route("/api/transactions",get(list_transactions))
        .route("/api/transactions/{id}/category",patch(correct_category))
        .route("/api/goals",get(list_goals).post(create_goal))
        .route("/api/goals/{id}/allocate",post(allocate))
        .route("/api/balance/reconcile",post(reconcile))
        .route("/api/simulator",get(simulator))
        .route("/api/reports",get(reports))
        .route("/api/notifications/demo",post(demo_notification))
        .route("/api/gmail/status",get(gmail::status))
        .route("/api/gmail/connect",post(gmail::connect))
        .route("/api/gmail/callback",get(gmail::callback))
        .route("/",get(gmail::callback))
        .route("/api/gmail/disconnect",post(gmail::disconnect))
        .route("/api/gmail/sync",post(gmail::sync))
        .route("/api/gmail/candidates",get(gmail::candidates))
        .route("/api/gmail/candidates/{id}/approve",post(gmail::approve))
        .route("/api/gmail/candidates/{id}/reject",post(gmail::reject))
        .layer(cors).with_state(state);
    let addr=SocketAddr::from(([127,0,0,1],9998));
    let listener=tokio::net::TcpListener::bind(addr).await?;
    println!("Pennyglide Rust API at http://{addr} (local-first; Gmail opt-in)");
    axum::serve(listener,router).await?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn purchase_projection_handles_zero_surplus(){assert_eq!(months_needed(1200,0),None);assert_eq!(months_needed(1200,400),Some(3));assert_eq!(months_needed(0,0),Some(0));}
    #[test]
    fn conservative_parser_requires_mandiri_and_success(){assert!(parse_notification("Newsletter","Rp 50.000").is_none());assert!(parse_notification("Mandiri info","Penerima: A\\nRp 10.000").is_none());}
    #[test]
    fn rupiah_parser_rejects_ambiguous_amounts(){
        assert_eq!(parse_idr_amount("42.000"),Some(42_000));
        assert_eq!(parse_idr_amount("42.000,00"),Some(42_000));
        assert_eq!(parse_idr_amount("42000"),Some(42_000));
        assert_eq!(parse_idr_amount("42,500"),None);
        assert_eq!(parse_idr_amount("42.00"),None);
        assert_eq!(parse_idr_amount("4.200.000,50"),None);
    }
    #[test]
    fn gmail_staging_tables_exist_without_external_authorization(){
        let db=Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        let count:i64=db.query_row("SELECT COUNT(*) FROM gmail_candidates",[],|r|r.get(0)).unwrap();
        assert_eq!(count,0);
    }
    #[test]
    fn money_state_never_counts_same_reserved_money_twice(){let db=Connection::open_in_memory().unwrap();initialize(&db).unwrap();let s=money_state(&db).unwrap();assert_eq!(s.bank_balance,7_850_000);assert_eq!(s.reserved,1_850_000);assert_eq!(s.available,6_000_000);}
}
