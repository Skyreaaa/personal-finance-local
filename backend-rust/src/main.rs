//! Pennyglide local-first Rust API.
//! Runs on loopback; Gmail integration is opt-in and requires user OAuth consent.
mod gmail;
mod backup_core;
mod schema_version;
mod local_auth;
mod features;
mod investments;
mod investment_ledger;
mod investment_pool;
mod investment_market;
mod finance_export;
mod mandiri;
use axum::{
    extract::{Path, Query, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self,Next},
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
struct LocalGuardConfig { api_port:u16, token:String }

fn permitted_local_host(host:&str,api_port:u16)->bool{
    let host=host.to_ascii_lowercase();
    ["127.0.0.1","localhost"].iter().any(|name|{
        host==format!("{name}:{api_port}") ||
        host==format!("{name}:9999")
    })
}
fn permitted_local_origin(origin:&str,api_port:u16)->bool{
    ["127.0.0.1","localhost"].iter().any(|name|{
        origin==format!("http://{name}:{api_port}") ||
        origin==format!("http://{name}:9999")
    })
}
fn permitted_local_request(
    request:&Request,api_port:u16
)->bool{
    let headers=request.headers();
    let host=headers.get(header::HOST).and_then(|v|v.to_str().ok())
        .unwrap_or("");
    if !permitted_local_host(host,api_port){return false}
    let origin=headers.get(header::ORIGIN).and_then(|v|v.to_str().ok());
    if origin.is_some_and(|value|!permitted_local_origin(value,api_port)){
        return false
    }
    let cross_site=headers.get("sec-fetch-site").and_then(|v|v.to_str().ok())
        .is_some_and(|value|value.eq_ignore_ascii_case("cross-site"));
    if cross_site{
        // Google OAuth returns through a cross-site browser navigation.
        // Its callback continues to validate the OAuth state independently.
        // This exception is GET-only, with no Origin header.
        return origin.is_none() && request.method()==Method::GET &&
          (request.uri().path()=="/api/gmail/callback" || request.uri().path()=="/");
    }
    true
}
async fn guard_local_browser(
    State(config):State<LocalGuardConfig>,
    request:Request,next:Next
)->Response{
    if !permitted_local_request(&request,config.api_port){
        return (StatusCode::FORBIDDEN,Json(json!({
            "detail":"Pennyglide API is restricted to its local application origin"
        }))).into_response()
    }
    let path=request.uri().path();
    if !local_auth::exempt_path(path,request.method()){
        let supplied=request.headers().get(local_auth::TOKEN_HEADER)
            .and_then(|v|v.to_str().ok());
        if !local_auth::token_matches(&config.token,supplied){
            return (StatusCode::UNAUTHORIZED,Json(json!({
                "detail":"Local API authorization is missing. Use the Pennyglide frontend proxy."
            }))).into_response()
        }
    }
    let mut response=next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"));
    response.headers_mut().insert("x-content-type-options",
        HeaderValue::from_static("nosniff"));
    response.headers_mut().insert("referrer-policy",
        HeaderValue::from_static("no-referrer"));
    response
}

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

async fn download_private_backup(State(s):State<AppState>)->ApiResult<Response>{
    let bytes={
        let db=lock(&s)?;
        if setting(&db,"data_mode")?.as_deref()!=Some("personal"){
            return Err(ApiError(StatusCode::CONFLICT,
                "Save private database backups only from your personal workspace".into()))
        }
        backup_core::snapshot_bytes(&db).map_err(|error|{
            eprintln!("local SQLite snapshot failed: {error}");
            ApiError(StatusCode::INTERNAL_SERVER_ERROR,
                "Could not create a verified SQLite backup".into())
        })?
    };
    let filename=format!("Pennyglide_Private_Backup_{}.sqlite3",
        Utc::now().format("%Y%m%d_%H%M%S"));
    let mut response=(StatusCode::OK,bytes).into_response();
    let headers=response.headers_mut();
    headers.insert(header::CONTENT_TYPE,HeaderValue::from_static("application/vnd.sqlite3"));
    headers.insert(header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
          .map_err(|_|ApiError(StatusCode::INTERNAL_SERVER_ERROR,
              "Could not generate backup filename".into()))?);
    headers.insert(header::CACHE_CONTROL,HeaderValue::from_static("no-store"));
    Ok(response)
}
fn handle_backup_maintenance()->Result<bool,Box<dyn std::error::Error>>{
    let args=std::env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice(){
        [command,path] if command=="--verify-backup"=>{
            let report=backup_core::verify_backup(std::path::Path::new(path))?;
            println!("Verified Pennyglide {} backup: {} transactions, {} goals, {} investors, {} trade records.",
                report.mode,report.transaction_count,report.goal_count,
                report.investor_count,report.recorded_trade_count);
            println!("This file is unencrypted. Keep it in a private, secure location.");
            Ok(true)
        },
        [command,source,destination] if command=="--restore-backup-to-new"=>{
            let restored=backup_core::restore_to_new_file(
                std::path::Path::new(source),std::path::Path::new(destination))?;
            println!("RESTORED a separate {} database at {} ({} transactions, {} investor records).",
                restored.mode,destination,restored.transaction_count,restored.investor_count);
            println!("Your existing Pennyglide database has NOT been modified.");
            Ok(true)
        },
        []=>Ok(false),
        _=>Err("Invalid maintenance argument. Use --verify-backup <file> or --restore-backup-to-new <backup-file> <new-db-file>.".into())
    }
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
    // The entered opening/current snapshot, never a direct bank API balance.
    bank_balance: i64,
    estimated_balance: i64,
    net_change: i64,
    balance_mode: String,
    anchor_date: Option<String>,
    reserved: i64, available: i64, unfunded: i64, last_verified: Option<String>,
}
#[derive(Serialize,Clone,Copy,Default,Debug,PartialEq,Eq)]
struct Totals { income: i64, expense: i64 }

fn setting(db: &Connection, key: &str) -> ApiResult<Option<String>> {
    Ok(db.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional()?)
}
fn money_state(db: &Connection) -> ApiResult<MoneyState> {
    let balance: i64 = setting(db, "account_balance")?.unwrap_or_else(|| "0".into()).parse()
        .map_err(|_| ApiError(StatusCode::INTERNAL_SERVER_ERROR, "Invalid saved bank balance".into()))?;
    let personal=setting(db,"data_mode")?.as_deref()==Some("personal");
    // Existing personal balances were entered as opening amounts. Do not silently
    // reinterpret them as today's verified bank balance during this upgrade.
    let mode=if personal {setting(db,"balance_mode")?.unwrap_or_else(||"opening".into())}
        else{"demo".into()};
    let anchor_date=if mode=="current" {setting(db,"balance_anchor_date")?} else{None};
    let net_change:i64=if mode=="opening" {
        db.query_row("SELECT COALESCE(SUM(CASE WHEN kind='income' THEN amount ELSE -amount END),0) FROM transactions",
            [],|r|r.get(0))?
    }else if mode=="current" {
        let anchor=anchor_date.as_deref().unwrap_or("9999-12-31");
        let cursor:i64=setting(db,"balance_anchor_id")?.unwrap_or_else(||"0".into())
            .parse().map_err(|_|ApiError(StatusCode::INTERNAL_SERVER_ERROR,"Invalid balance anchor".into()))?;
        // Older backfilled transactions are not charged a second time against
        // a current bank snapshot. Same-day newly posted rows follow the cursor.
        db.query_row("SELECT COALESCE(SUM(CASE WHEN kind='income' THEN amount ELSE -amount END),0)             FROM transactions WHERE date>?1 OR (date=?1 AND id>?2)",
            params![anchor,cursor],|r|r.get(0))?
    }else{0};
    let estimated=balance.saturating_add(net_change);
    let reserved: i64 = db.query_row("SELECT COALESCE(SUM(allocated),0) FROM goals", [], |r| r.get(0))?;
    Ok(MoneyState {
        bank_balance:balance,estimated_balance:estimated,net_change,balance_mode:mode,anchor_date,
        reserved,available:estimated.saturating_sub(reserved).max(0),
        unfunded:reserved.saturating_sub(estimated.max(0)).max(0),
        last_verified:setting(db,"balance_check_date")?,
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
    let mut remaining = money_state(db)?.estimated_balance.max(0);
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

// Budget reports are based on recorded transactions, never Gmail suggestions.
// Explicit transfers and investment movements must not masquerade as spending.
fn is_non_budget_category(t:&Transaction)->bool{
    matches!(t.category.trim().to_ascii_lowercase().as_str(),
        "transfer"|"investment"|"investments")
}
fn month_key(day:NaiveDate)->String{
    format!("{:04}-{:02}",day.year(),day.month())
}
fn recorded_month(txs:&[Transaction],month:&str,budget_only:bool)->Totals{
    let prefix=format!("{month}-");
    let mut t=Totals::default();
    for tx in txs.iter().filter(|tx|tx.date.starts_with(prefix.as_str()) && tx.amount>0
        && (!budget_only || !is_non_budget_category(tx))){
        if tx.kind=="income"{t.income=t.income.saturating_add(tx.amount);}
        else if tx.kind=="expense"{t.expense=t.expense.saturating_add(tx.amount);}
    }
    t
}
// Preserve the first-version score formula, but calculate from the current
// month's eligible, recorded income and spending, rather than all-time cashflow.
fn wellness_score(t:Totals)->Option<i64>{
    if t.income<=0{return None}
    let saved_ratio=t.income.saturating_sub(t.expense).max(0) as f64/t.income as f64;
    Some((40.0+saved_ratio.min(1.0)*65.0).round().min(100.0) as i64)
}
// Require at least two prior completed calendar months with recorded income
// and expenses. A month in progress is never annualized or treated as full.
// A current-month deficit overrides any optimistic historical surplus.
fn projected_capacity(txs:&[Transaction],today:NaiveDate)->(i64,&'static str,usize){
    let current=recorded_month(txs,&month_key(today),true);
    if current.expense>current.income{
        return (0,"current_month_deficit",0)
    }
    let mut first=NaiveDate::from_ymd_opt(today.year(),today.month(),1)
        .expect("valid calendar month");
    let mut historical=Vec::<i64>::new();
    for _ in 0..3{
        let previous=first.pred_opt().expect("valid previous day");
        first=NaiveDate::from_ymd_opt(previous.year(),previous.month(),1)
            .expect("valid previous month");
        let month=recorded_month(txs,&month_key(first),true);
        if month.income>0 && month.expense>0{
            historical.push(month.income.saturating_sub(month.expense));
        }
    }
    if historical.len()<2{
        return (0,"insufficient_history",historical.len())
    }
    let net=historical.iter().copied().fold(0i64,i64::saturating_add);
    ((net/historical.len() as i64).max(0),"completed_months_average",historical.len())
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
    let period=month_key(chrono::Local::now().date_naive());
    let current_month=recorded_month(&txs,&period,false);
    let eligible_month=recorded_month(&txs,&period,true);
    let score=wellness_score(eligible_month);
    let period_prefix=format!("{period}-");
    let excluded=txs.iter().filter(|tx|tx.date.starts_with(period_prefix.as_str())
        && is_non_budget_category(tx)).count();
    let score_reason=if eligible_month.income<=0{
        "No recorded eligible income this month"
    }else if eligible_month.expense>eligible_month.income{
        "Spending exceeds recorded income; the current formula floors the score at 40"
    }else{
        "Calculated from current-month recorded surplus"
    };
    let recorded_review_count=txs.iter().filter(|t|t.needs_review!=0).count();
    let (gmail_pending,gmail_income_pending):(i64,i64)=db.query_row(
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN kind='income' THEN 1 ELSE 0 END),0)          FROM gmail_candidates WHERE status='pending'",[],
        |r|Ok((r.get(0)?,r.get(1)?)))?;
    let review_count=recorded_review_count+gmail_pending.max(0) as usize;
    let data_mode=setting(&db,"data_mode")?.unwrap_or_else(||"demo".into());
    Ok(Json(json!({
        "data_mode":data_mode,"balance":money_state(&db)?,"totals":t,
        "month_to_date":current_month,"score":score,
        "score_details":{
            "period":period,"income":eligible_month.income,"expense":eligible_month.expense,
            "net":eligible_month.income.saturating_sub(eligible_month.expense),
            "excluded_transactions":excluded,
            "formula":"min(100, round(40 + 65 * clamp(max(0, net) / income, 0, 1)))",
            "reason":score_reason,
        },
        "score_disclaimer":"Internal estimate from recorded current-month transactions; not a credit score",
        "goals":goals(&db)?,"streak_weeks":streak(&db)?,
        "review_count":review_count,
        "review_breakdown":{"recorded":recorded_review_count,"gmail_pending":gmail_pending,"gmail_income_pending":gmail_income_pending},
        "transactions":txs.iter().take(8).cloned().collect::<Vec<_>>(),
        "categories":categories,"methods":methods,
        "sync":gmail_status
    })))
}
async fn list_transactions(State(s):State<AppState>) -> ApiResult<Json<Vec<Transaction>>> {
    let db=lock(&s)?;Ok(Json(transactions(&db)?))
}
#[derive(Deserialize)]
struct ManualIncomeInput {
    date:String,
    source:String,
    amount:i64,
    #[serde(default)]
    note:String,
}
fn save_manual_income(db:&Connection,p:&ManualIncomeInput)->ApiResult<i64>{
    let mode=setting(db,"data_mode")?.unwrap_or_else(||"demo".into());
    if mode!="personal"{return Err(ApiError(StatusCode::CONFLICT,
        "Manual personal income requires the personal workspace; demo data is separate.".into()))}
    let source=p.source.trim();
    if source.chars().count()<2 || source.chars().count()>100 ||
        source.chars().any(|c|c.is_control()) {
        return Err(invalid("Income source must be 2-100 readable characters"))
    }
    if !(1..=1_000_000_000_000i64).contains(&p.amount) {
        return Err(invalid("Income must be a positive whole rupiah amount"))
    }
    let date=NaiveDate::parse_from_str(&p.date,"%Y-%m-%d")
        .map_err(|_|invalid("Use a valid YYYY-MM-DD date"))?;
    if date.to_string()!=p.date || date>chrono::Local::now().date_naive() {
        return Err(invalid("Income date cannot be in the future"))
    }
    let note=p.note.trim();
    if note.chars().count()>250 || note.chars().any(|c|c.is_control()) {
        return Err(invalid("Income note must be at most 250 readable characters"))
    }
    use rand::{rngs::OsRng,RngCore};
    let mut random=[0u8;16];OsRng.fill_bytes(&mut random);
    let id=format!("manual:income:{}",random.iter()
        .map(|part|format!("{part:02x}")).collect::<String>());
    db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category,needs_review,description)         VALUES(?1,?2,?3,?4,'income','Manual','Income',0,?5)",
        params![id,p.date,source,p.amount,note])?;
    Ok(db.last_insert_rowid())
}
async fn manual_income(
    State(s):State<AppState>,Json(p):Json<ManualIncomeInput>
)->ApiResult<(StatusCode,Json<Value>)>{
    let db=lock(&s)?;
    let id=save_manual_income(&db,&p)?;
    Ok((StatusCode::CREATED,Json(json!({"ok":true,"id":id,
        "message":"Manual income recorded locally; no bank connection was used"}))))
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
struct BalanceUpdate {balance:i64,mode:Option<String>}
async fn reconcile(State(s):State<AppState>,Json(p):Json<BalanceUpdate>) -> ApiResult<Json<MoneyState>> {
    if !(0..=1_000_000_000_000i64).contains(&p.balance) {return Err(invalid("Invalid bank balance"))}
    let mode=p.mode.as_deref().unwrap_or("current");
    if !matches!(mode,"opening"|"current"){return Err(invalid("Balance mode must be opening or current"))}
    let mut db=lock(&s)?;let tr=db.transaction()?;
    let day=chrono::Local::now().date_naive().to_string();
    let last_id:i64=tr.query_row("SELECT COALESCE(MAX(id),0) FROM transactions",[],|r|r.get(0))?;
    let anchor_id=if mode=="current"{last_id}else{0};
    for (key,value) in [
        ("account_balance",p.balance.to_string()),
        ("balance_check_date",day.clone()),
        ("balance_mode",mode.into()),
        ("balance_anchor_id",anchor_id.to_string()),
        ("balance_anchor_date",if mode=="current"{day}else{String::new()}),
    ] {
        tr.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key,value])?;
    }
    tr.execute("INSERT INTO balance_checks(balance,timestamp) VALUES(?1,?2)",params![p.balance,Utc::now().to_rfc3339()])?;
    tr.commit()?;
    Ok(Json(money_state(&db)?))
}
#[derive(Deserialize)]
struct SimulatorQuery {
    price:i64,saved:Option<i64>,monthly:Option<i64>,
    planned_monthly:Option<i64>,target_months:Option<i64>,
}
fn months_needed(needed:i64,monthly:i64)->Option<i64>{
    if needed<=0 {Some(0)} else if monthly<=0 {None} else {Some((needed-1)/monthly+1)}
}
// Scenario contributions are hypothetical plans, never inferred affordability.
// Avoid three identical zero-amount scenarios when actual cash flow is negative.
fn planning_scenarios(needed:i64,monthly:i64,user_plan:bool)->Vec<Value>{
    if needed==0{return Vec::new()}
    if monthly==0{
        return vec![json!({"label":"No contribution","monthly":0,"months":null})]
    }
    let slower=(monthly*3/4).max(1);
    let faster=((monthly*5+3)/4).min(1_000_000_000_000);
    let mut result=Vec::new();
    if slower<monthly{
        result.push(json!({"label":"Slower pace (75%)","monthly":slower,
            "months":months_needed(needed,slower)}));
    }
    let label=if user_plan{"Your plan"}else{"Meet target"};
    result.push(json!({"label":label,"monthly":monthly,
        "months":months_needed(needed,monthly)}));
    if faster>monthly{
        result.push(json!({"label":"Faster pace (125%)","monthly":faster,
            "months":months_needed(needed,faster)}));
    }
    result
}
async fn simulator(State(s):State<AppState>,Query(p):Query<SimulatorQuery>) -> ApiResult<Json<Value>> {
    if p.price<=0 || p.price>1_000_000_000_000 {return Err(invalid("Invalid purchase price"))}
    let saved=p.saved.unwrap_or(0);
    if saved<0||saved>1_000_000_000_000{return Err(invalid("Saved must be between zero and one trillion rupiah"))}
    if p.monthly.is_some_and(|x|x<0||x>1_000_000_000_000){
        return Err(invalid("Legacy monthly plan must be between zero and one trillion rupiah"))
    }
    if p.planned_monthly.is_some_and(|x|x<=0||x>1_000_000_000_000){
        return Err(invalid("Planned monthly contribution must be positive and at most one trillion rupiah"))
    }
    let horizon=p.target_months.unwrap_or(6);
    if !(1..=120).contains(&horizon){return Err(invalid("Target months must be 1 to 120"))}
    let db=lock(&s)?;
    let txs=transactions(&db)?;
    let today=chrono::Local::now().date_naive();
    let current=recorded_month(&txs,&month_key(today),true);
    let (capacity,basis,history_count)=projected_capacity(&txs,today);
    let needed=p.price.saturating_sub(saved).max(0);
    let required=months_needed(needed,horizon).unwrap_or(0);
    // monthly is kept as an alias for older callers, but no manual scenario
    // is permitted to overwrite the actual estimated cash-flow capacity.
    let user_plan=p.planned_monthly.is_some()||p.monthly.is_some();
    let plan=p.planned_monthly.or(p.monthly).unwrap_or(required);
    let plan_source=if user_plan{"user"}else{"target"};
    let explanation=match basis{
        "current_month_deficit"=>"Recorded spending exceeds income this month. Capacity is zero; partial-month activity is not treated as a full-month forecast.",
        "insufficient_history"=>"Fewer than two completed months contain both recorded income and expenses. Capacity is not assumed from the unfinished current month.",
        _=>"Average net cash flow of recorded eligible transactions in two or three completed calendar months. Coverage may still be incomplete.",
    };
    Ok(Json(json!({"price":p.price,"saved":saved,"needed":needed,
      "monthly_capacity":capacity,"capacity_basis":basis,
      "capacity_explanation":explanation,"completed_months_used":history_count,
      "month_to_date":current,
      "target_months":horizon,"required_monthly":required,
      "monthly_shortfall":required.saturating_sub(capacity).max(0),
      "planned_monthly":plan,"planned_months":months_needed(needed,plan),
      "plan_source":plan_source,
      "plan_monthly_gap":plan.saturating_sub(capacity).max(0),
      "plan_supported":needed==0 || (plan>0 && capacity>=plan),
      "scenarios":planning_scenarios(needed,plan,user_plan),
      "disclaimer":"Planning examples, not guaranteed affordability. Actual capacity comes from recorded transactions; hypothetical contributions do not change the budget. No money is moved."})))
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
        CREATE TABLE IF NOT EXISTS investment_accounts(
          id INTEGER PRIMARY KEY CHECK(id=1),
          broker_code TEXT NOT NULL,
          account_type TEXT NOT NULL CHECK(account_type='personal'),
          updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS gmail_seen(
          email_id TEXT PRIMARY KEY, status TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS gmail_candidates(
          id INTEGER PRIMARY KEY AUTOINCREMENT,email_id TEXT NOT NULL UNIQUE,
          date TEXT NOT NULL,merchant TEXT NOT NULL,amount INTEGER NOT NULL CHECK(amount>0),
          kind TEXT NOT NULL CHECK(kind IN ('income','expense')),method TEXT NOT NULL,
          category TEXT NOT NULL,status TEXT NOT NULL CHECK(status IN ('pending','approved','rejected')));
        CREATE INDEX IF NOT EXISTS ix_gmail_candidates_status ON gmail_candidates(status);
    "#)?;
    investment_ledger::initialize(db)?;
    investment_pool::initialize(db)?;
    investment_market::initialize(db)?;
    let initialized:Option<String>=db.query_row("SELECT value FROM settings WHERE key='initialized'",[],|r|r.get(0)).optional()?;
    if initialized.is_some() {return Ok(())}
    // Personal databases are not seeded with fake balances, transactions, or savings goals.
    if std::env::var("PENNYGLIDE_DATA_MODE").unwrap_or_default().eq_ignore_ascii_case("personal") {
        db.execute_batch("SAVEPOINT pennyglide_seed")?;
        let setup=(||->rusqlite::Result<()> {
            for (key,value) in [("initialized","true"),("account_balance","0"),("data_mode","personal")] {
                db.execute("INSERT INTO settings(key,value) VALUES(?1,?2)",params![key,value])?;
            }
            Ok(())
        })();
        return match setup {
            Ok(())=>db.execute_batch("RELEASE pennyglide_seed"),
            Err(err)=>{let _=db.execute_batch("ROLLBACK TO pennyglide_seed; RELEASE pennyglide_seed");Err(err)},
        };
    }
    db.execute_batch("SAVEPOINT pennyglide_seed")?;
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
    match setup {Ok(())=>db.execute_batch("RELEASE pennyglide_seed"),Err(e)=>{let _=db.execute_batch("ROLLBACK TO pennyglide_seed; RELEASE pennyglide_seed");Err(e)}}
}
#[tokio::main]
async fn main() -> Result<(),Box<dyn std::error::Error>> {
    // Local-only .env settings are not tracked by Git.
    dotenvy::dotenv().ok();
    if handle_backup_maintenance()?{return Ok(())}
    let path=std::env::var("PENNYGLIDE_DB_PATH")
        .map(PathBuf::from).unwrap_or_else(|_|PathBuf::from("data/pennyglide.sqlite3"));
    if let Some(parent)=path.parent(){std::fs::create_dir_all(parent)?;}
    let connection=Connection::open(&path)?;
    schema_version::initialize_versioned(&connection,&path)?;
    let state=AppState{conn:Arc::new(Mutex::new(connection)),gmail:gmail::GmailService::new()?};
    let port=std::env::var("PENNYGLIDE_API_PORT").ok()
        .and_then(|value|value.parse::<u16>().ok())
        .filter(|value|*value>=1024).unwrap_or(9998);
    // Bind before rotating token: a second Pennyglide process must never
    // overwrite the credential used by an existing listener.
    let addr=SocketAddr::from(([127,0,0,1],port));
    let listener=tokio::net::TcpListener::bind(addr).await?;
    let server_token=local_auth::rotate_token()?;
    gmail::spawn_poll(state.clone());
    investment_market::spawn_eod_poll(state.clone());
    let cors=CorsLayer::new()
        .allow_origin(["http://127.0.0.1:9999".parse::<axum::http::HeaderValue>()?, "http://localhost:9999".parse::<axum::http::HeaderValue>()?])
        .allow_methods([Method::GET,Method::POST,Method::PATCH])
        .allow_headers([header::CONTENT_TYPE]);
    // Isolated router: disabling Investments protects direct API and XLSX access.
    let investments_router=Router::new()
        .route("/api/investments/brokers",get(investments::list_brokers))
        .route("/api/investments/account",get(investments::get_account).post(investments::save_account))
        .route("/api/investments/pool",get(investment_pool::get_pool))
        .route("/api/investments/pool/cash",post(investment_pool::set_cash))
        .route("/api/investments/pool/dividends",post(investment_pool::add_dividend))
        .route("/api/investments/pool/reinvestments",post(investment_pool::add_reinvestment))
        .route("/api/investments/ledger",get(investment_ledger::get_ledger))
        .route("/api/investments/opening/positions",post(investment_ledger::create_opening_position))
        .route("/api/investments/opening/cash",post(investment_ledger::create_opening_cash))
        .route("/api/investments/opening/positions/{id}/reverse",post(investment_ledger::reverse_opening_position_route))
        .route("/api/investments/opening/cash/{id}/reverse",post(investment_ledger::reverse_opening_cash_route))
        .route("/api/investments/participants",post(investment_ledger::create_participant))
        .route("/api/investments/cash",post(investment_ledger::create_cash))
        .route("/api/investments/trades",post(investment_ledger::create_trade))
        .route("/api/investments/quotes",post(investment_ledger::create_quote))
        .route("/api/investments/market-data/status",get(investment_market::status))
        .route("/api/investments/market-data/refresh",post(investment_market::refresh))
        .route("/api/investments/report.xlsx",get(investment_ledger::export_report))
        .route("/api/investments/trades/{id}/reverse",post(investment_ledger::reverse_trade))
        .route("/api/investments/cash/{id}/reverse",post(investment_ledger::reverse_cash))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),features::guard_investments));
    let router=Router::new()
        .route("/api/health",get(health))
        .route("/api/features/investments",
            get(features::get_investments).post(features::set_investments))
        .route("/api/dashboard",get(dashboard))
        .route("/api/transactions",get(list_transactions))
        .route("/api/transactions/income",post(manual_income))
        .route("/api/transactions/{id}/category",patch(correct_category))
        .route("/api/goals",get(list_goals).post(create_goal))
        .route("/api/goals/{id}/allocate",post(allocate))
        .route("/api/balance/reconcile",post(reconcile))
        .route("/api/simulator",get(simulator))
        .route("/api/reports",get(reports))
        .route("/api/reports/export.xlsx",get(finance_export::export))
        .route("/api/backup/download",get(download_private_backup))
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
        .merge(investments_router)
        .layer(cors)
        .layer(middleware::from_fn_with_state(
            LocalGuardConfig{api_port:port,token:server_token},guard_local_browser))
        .with_state(state);
    println!("Pennyglide Rust API at http://{addr} (local-first; Gmail opt-in; local API handshake enabled)");
    axum::serve(listener,router).await?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_host_guard_rejects_dns_rebinding_and_unknown_origins(){
        assert!(permitted_local_host("127.0.0.1:9998",9998));
        assert!(permitted_local_host("localhost:9999",9998));
        assert!(permitted_local_origin("http://localhost:9999",9998));
        assert!(!permitted_local_host("attacker.example:9998",9998));
        assert!(!permitted_local_host("127.0.0.1.evil.com:9998",9998));
        assert!(!permitted_local_host("0.0.0.0:9998",9998));
        assert!(!permitted_local_origin("https://localhost:9999",9998));
        assert!(!permitted_local_origin("http://evil.example",9998));
    }
    #[test]
    fn local_guard_allows_oauth_redirect_but_blocks_cross_site_api(){
        let local=Request::builder().uri("/api/dashboard")
            .header(header::HOST,"127.0.0.1:9999")
            .header(header::ORIGIN,"http://127.0.0.1:9999")
            .body(axum::body::Body::empty()).unwrap();
        assert!(permitted_local_request(&local,9998));
        let malicious=Request::builder().uri("/api/dashboard")
            .header(header::HOST,"127.0.0.1:9998")
            .header("sec-fetch-site","cross-site")
            .body(axum::body::Body::empty()).unwrap();
        assert!(!permitted_local_request(&malicious,9998));
        let callback=Request::builder().uri("/api/gmail/callback?code=test&state=test")
            .method(Method::GET).header(header::HOST,"127.0.0.1:9998")
            .header("sec-fetch-site","cross-site")
            .body(axum::body::Body::empty()).unwrap();
        assert!(permitted_local_request(&callback,9998));
        let bad_callback=Request::builder().uri("/api/gmail/callback")
            .method(Method::POST).header(header::HOST,"127.0.0.1:9998")
            .header("sec-fetch-site","cross-site")
            .body(axum::body::Body::empty()).unwrap();
        assert!(!permitted_local_request(&bad_callback,9998));
        let forged_origin=Request::builder().uri("/api/investments/ledger")
            .method(Method::POST).header(header::HOST,"localhost:9998")
            .header(header::ORIGIN,"https://evil.example")
            .body(axum::body::Body::empty()).unwrap();
        assert!(!permitted_local_request(&forged_origin,9998));
    }
    #[test]
    fn backup_captures_wal_commits_and_cleans_up_private_temp_files(){
        let dir=std::env::temp_dir().join(format!("pg-wal-test-{:016x}",rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let live_path=dir.join("live.sqlite3");
        let backup_path=dir.join("out.sqlite3");
        let conn=Connection::open(&live_path).unwrap();
        initialize(&conn).unwrap();
        conn.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        conn.pragma_update(None,"journal_mode","WAL").unwrap();
        let writer=Connection::open(&live_path).unwrap();
        writer.execute(
            "INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category,description)
             VALUES('wal-committed-01','2026-11-17','WAL purchase',12345,'expense','Manual','Other','Committed WAL record')",
            []).unwrap();
        let bytes=backup_core::snapshot_bytes(&conn).unwrap();
        let leftover=std::fs::read_dir(&dir).unwrap().filter_map(Result::ok)
            .filter(|entry|entry.file_name().to_string_lossy().contains(".pennyglide-export-"))
            .count();
        assert_eq!(leftover,0,"Online backup should remove its plaintext temporary file");
        std::fs::write(&backup_path,&bytes).unwrap();
        let check=backup_core::verify_backup(&backup_path).unwrap();
        assert_eq!(check.transaction_count,14);
        drop(writer);drop(conn);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn invalid_backup_file_cannot_be_restored(){
        let dir=std::env::temp_dir().join(format!("pg-invalid-test-{:016x}",rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let source=dir.join("malformed.sqlite3");
        let dest=dir.join("must-not-create.sqlite3");
        std::fs::write(&source,b"this is not a valid SQLite database").unwrap();
        assert!(backup_core::verify_backup(&source).is_err());
        assert!(backup_core::restore_to_new_file(&source,&dest).is_err());
        assert!(!dest.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn consistent_sqlite_snapshot_and_offline_restore_are_verified(){
        let db=Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        db.execute("INSERT INTO transactions
            (source_id,date,merchant,amount,kind,method,category,needs_review,description)
            VALUES('private-test-001','2026-11-10','Private data',80000,'expense',
                   'Manual','Other',0,'Must survive backup')",[]).unwrap();
        db.execute("INSERT INTO investment_participants(name,created_at)
                    VALUES('Investor A','2026-11-17')",[]).unwrap();
        let bytes=backup_core::snapshot_bytes(&db).unwrap();
        assert!(bytes.starts_with(b"SQLite format 3"));
        let folder=std::env::temp_dir().join(format!("pg-restore-test-{:016x}",rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let source=folder.join("backup.sqlite3");
        let recovered=folder.join("recovered.sqlite3");
        std::fs::write(&source,&bytes).unwrap();
        let summary=backup_core::verify_backup(&source).unwrap();
        assert_eq!(summary.mode,"personal");
        assert_eq!(summary.investor_count,1);
        assert_eq!(summary.transaction_count,14); // 13 demo fixtures + 1 synthetic row.
        let restored=backup_core::restore_to_new_file(&source,&recovered).unwrap();
        assert_eq!(restored.investor_count,1);
        assert!(backup_core::restore_to_new_file(&source,&recovered).is_err());
        let read=Connection::open(&recovered).unwrap();
        let amount:i64=read.query_row("SELECT amount FROM transactions
            WHERE source_id='private-test-001'",[],|r|r.get(0)).unwrap();
        assert_eq!(amount,80000);
        drop(read);
        std::fs::remove_dir_all(folder).unwrap();
    }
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
    fn empty_personal_ledger()->Connection{
        let db=Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        db.execute("DELETE FROM transactions",[]).unwrap();
        db.execute("DELETE FROM goals",[]).unwrap();
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        db.execute("UPDATE settings SET value='1700000' WHERE key='account_balance'",[]).unwrap();
        db
    }
    #[test]
    fn manual_income_adds_to_personal_ledger_and_opening_balance(){
        let db=empty_personal_ledger();
        let input=ManualIncomeInput{date:"2026-11-10".into(),source:"Contract payment".into(),
            amount:450_000,note:"Freelance project".into()};
        let id=save_manual_income(&db,&input).unwrap();
        let tx=db.query_row("SELECT kind,method,category,needs_review,amount,source_id FROM transactions WHERE id=?1",
            [id],|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,
                row.get::<_,String>(2)?,row.get::<_,i64>(3)?,
                row.get::<_,i64>(4)?,row.get::<_,String>(5)?))).unwrap();
        assert_eq!(tx.0,"income");assert_eq!(tx.1,"Manual");
        assert_eq!(tx.2,"Income");assert_eq!(tx.3,0);
        assert_eq!(tx.4,450_000);assert!(tx.5.starts_with("manual:income:"));
        assert_eq!(money_state(&db).unwrap().available,2_150_000);
    }
    #[test]
    fn manual_income_rejects_invalid_values_and_demo_database(){
        let db=empty_personal_ledger();
        let valid=ManualIncomeInput{date:"2026-11-10".into(),source:"Salary".into(),
            amount:500_000,note:String::new()};
        assert!(save_manual_income(&db,&ManualIncomeInput{amount:-100,..ManualIncomeInput{
            date:valid.date.clone(),source:valid.source.clone(),amount:valid.amount,note:String::new()
        }}).is_err());
        assert!(save_manual_income(&db,&ManualIncomeInput{date:"2026-13-55".into(),
            source:valid.source.clone(),amount:valid.amount,note:String::new()}).is_err());
        assert!(save_manual_income(&db,&ManualIncomeInput{source:" ".into(),
            date:valid.date.clone(),amount:valid.amount,note:String::new()}).is_err());
        db.execute("UPDATE settings SET value='demo' WHERE key='data_mode'",[]).unwrap();
        assert!(save_manual_income(&db,&valid).is_err());
        let count:i64=db.query_row("SELECT COUNT(*) FROM transactions",[],|r|r.get(0)).unwrap();
        assert_eq!(count,0);
    }
    #[test]
    fn opening_balance_adds_income_and_subtracts_spending_and_goals(){
        let db=empty_personal_ledger();
        for (id,date,amount,kind) in [
            ("income-one","2026-11-12",200_000,"income"),
            ("expense-one","2026-11-13",350_000,"expense"),
        ]{
            db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category) VALUES(?1,?2,'SYNTHETIC',?3,?4,'Transfer','Other')",
                params![id,date,amount,kind]).unwrap();
        }
        db.execute("INSERT INTO goals(name,target,allocated) VALUES('Synthetic goal',1000000,100000)",[]).unwrap();
        let state=money_state(&db).unwrap();
        assert_eq!(state.balance_mode,"opening");
        assert_eq!(state.bank_balance,1_700_000);
        assert_eq!(state.net_change,-150_000);
        assert_eq!(state.estimated_balance,1_550_000);
        assert_eq!(state.reserved,100_000);
        assert_eq!(state.available,1_450_000);
        db.execute("INSERT INTO gmail_candidates(email_id,date,merchant,amount,kind,method,category,status) VALUES('unconfirmed','2026-11-15','SYNTHETIC',800000,'expense','QRIS','Other','pending')",[]).unwrap();
        assert_eq!(money_state(&db).unwrap().available,1_450_000);
    }
    #[test]
    fn current_balance_snapshot_ignores_old_backfills(){
        let db=empty_personal_ledger();
        db.execute("UPDATE settings SET value='1200000' WHERE key='account_balance'",[]).unwrap();
        db.execute("INSERT INTO settings(key,value) VALUES('balance_mode','current')",[]).unwrap();
        db.execute("INSERT INTO settings(key,value) VALUES('balance_anchor_date','2026-11-17')",[]).unwrap();
        for (id,date,amount,kind) in [
            ("before","2026-11-10",100_000,"expense"),
            ("current-day-before","2026-11-17",25_000,"expense"),
        ]{
            db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category) VALUES(?1,?2,'SYNTHETIC',?3,?4,'Transfer','Other')",
                params![id,date,amount,kind]).unwrap();
        }
        let anchor_id:i64=db.query_row("SELECT MAX(id) FROM transactions",[],|r|r.get(0)).unwrap();
        db.execute("INSERT INTO settings(key,value) VALUES('balance_anchor_id',?1)",
            [anchor_id.to_string()]).unwrap();
        for (id,date,amount,kind) in [
            ("backfilled-old","2026-11-09",50_000,"expense"),
            ("newer-income","2026-11-18",200_000,"income"),
            ("newer-spending","2026-11-17",30_000,"expense"),
        ]{
            db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category) VALUES(?1,?2,'SYNTHETIC',?3,?4,'Transfer','Other')",
                params![id,date,amount,kind]).unwrap();
        }
        let state=money_state(&db).unwrap();
        assert_eq!(state.balance_mode,"current");
        assert_eq!(state.net_change,170_000);
        assert_eq!(state.estimated_balance,1_370_000);
        assert_eq!(state.available,1_370_000);
    }

    fn sample_finance_tx(day:&str,kind:&str,amount:i64,category:&str)->Transaction{
        Transaction{id:1,source_id:"test".into(),date:day.into(),merchant:"Test".into(),
            amount,kind:kind.into(),method:"Manual".into(),category:category.into(),
            needs_review:0,description:String::new()}
    }
    #[test]
    fn wellness_uses_november_only_and_keeps_audited_floor(){
        let txs=vec![
            sample_finance_tx("2026-11-01","income",1_760_000,"Income"),
            sample_finance_tx("2026-11-17","expense",4_793_701,"Groceries"),
            sample_finance_tx("2026-10-22","income",12_000_000,"Income"),
            sample_finance_tx("2026-11-16","expense",500_000,"Transfer"),
            sample_finance_tx("2026-11-16","expense",200_000,"Investment"),
        ];
        let t=recorded_month(&txs,"2026-11",true);
        assert_eq!(t,Totals{income:1_760_000,expense:4_793_701});
        assert_eq!(wellness_score(t),Some(40));
        assert_eq!(recorded_month(&txs,"2026-11",false).expense,5_493_701);
        assert_eq!(wellness_score(Totals{income:0,expense:42}),None);
    }
    #[test]
    fn simulator_does_not_extrapolate_an_unfinished_month(){
        let current=NaiveDate::from_ymd_opt(2026,11,17).unwrap();
        let mut txs=vec![
            sample_finance_tx("2026-11-01","income",1_760_000,"Income"),
            sample_finance_tx("2026-11-17","expense",4_793_701,"Other"),
            sample_finance_tx("2026-10-01","income",5_000_000,"Income"),
            sample_finance_tx("2026-10-30","expense",3_000_000,"Other"),
            sample_finance_tx("2026-09-01","income",4_000_000,"Income"),
            sample_finance_tx("2026-09-30","expense",3_000_000,"Other"),
        ];
        assert_eq!(projected_capacity(&txs,current).0,0);
        txs.retain(|tx|!tx.date.starts_with("2026-11"));
        assert_eq!(projected_capacity(&txs,current),(1_500_000,"completed_months_average",2));
        assert_eq!(months_needed(3_033_701,0),None);
        assert_eq!(months_needed(3_033_701,6),Some(505_617));
        assert_eq!(months_needed(0,0),Some(0));
    }

    #[test]
    fn hypothetical_purchase_plans_are_distinct_even_if_capacity_zero(){
        let remainder=2_400_000;
        let required=months_needed(remainder,24).unwrap();
        assert_eq!(required,100_000);
        let plans=planning_scenarios(remainder,required,false);
        assert_eq!(plans.len(),3);
        assert_eq!(plans[0]["monthly"],75_000);
        assert_eq!(plans[0]["months"],32);
        assert_eq!(plans[1]["label"],"Meet target");
        assert_eq!(plans[1]["months"],24);
        assert_eq!(plans[2]["monthly"],125_000);
        assert_eq!(plans[2]["months"],20);
        assert_eq!(planning_scenarios(remainder,0,true).len(),1);
        assert!(planning_scenarios(0,0,false).is_empty());
    }
    #[test]
    fn manual_monthly_plan_changes_timing_without_changing_actual_capacity(){
        let txs=vec![
            sample_finance_tx("2026-11-01","income",1_760_000,"Income"),
            sample_finance_tx("2026-11-17","expense",4_793_701,"Other"),
        ];
        let today=NaiveDate::from_ymd_opt(2026,11,17).unwrap();
        let (capacity,_,_)=projected_capacity(&txs,today);
        assert_eq!(capacity,0);
        let scenarios=planning_scenarios(2_000_000,400_000,true);
        assert_eq!(scenarios[1]["label"],"Your plan");
        assert_eq!(scenarios[1]["months"],5);
        assert_eq!(400_000i64.saturating_sub(capacity),400_000);
    }
    #[test]
    fn money_state_never_counts_same_reserved_money_twice(){let db=Connection::open_in_memory().unwrap();initialize(&db).unwrap();let s=money_state(&db).unwrap();assert_eq!(s.bank_balance,7_850_000);assert_eq!(s.reserved,1_850_000);assert_eq!(s.available,6_000_000);}
}
