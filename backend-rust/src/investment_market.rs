//! Optional IDX end-of-day market-data adapter.
//! No provider connection is made until the operator explicitly supplies a key
//! and confirms vendor authorization. This is NOT a real-time quote feed.
use crate::{lock,AppState,ApiError,ApiResult};
use axum::{extract::State,http::StatusCode,Json};
use chrono::{DateTime,Datelike,FixedOffset,NaiveDate,Timelike,Utc,Weekday};
use rusqlite::{params,Connection,OptionalExtension};
use serde::Serialize;
use serde_json::{json,Value};
use std::{env,time::Duration};

const PROVIDER:&str="api_co_id";
const DAILY_URL:&str="https://use.api.co.id/idx/v2/chart/daily/";
const MAX_TICKERS:usize=10;
const MAX_QUOTE:i64=100_000_000;
const MAX_DAYS_OLD:i64=30;
const RETRY_COOLDOWN_MINUTES:i64=60;
const REFRESH_LIMIT_PER_DAY:i64=2;
const MONTHLY_REQUEST_BUDGET:i64=400;

pub fn initialize(db:&Connection)->rusqlite::Result<()>{
    db.execute_batch(r#"
      CREATE TABLE IF NOT EXISTS investment_eod_quotes(
        ticker TEXT PRIMARY KEY REFERENCES investment_assets(ticker),
        price_per_share INTEGER NOT NULL CHECK(price_per_share>0),
        price_as_of TEXT NOT NULL,
        source TEXT NOT NULL CHECK(source='api_co_id'),
        received_at TEXT NOT NULL
      );
      CREATE TABLE IF NOT EXISTS investment_eod_quote_history(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        ticker TEXT NOT NULL REFERENCES investment_assets(ticker),
        price_per_share INTEGER NOT NULL CHECK(price_per_share>0),
        price_as_of TEXT NOT NULL,
        source TEXT NOT NULL CHECK(source='api_co_id'),
        received_at TEXT NOT NULL
      );
      CREATE INDEX IF NOT EXISTS idx_investment_eod_quote_history
        ON investment_eod_quote_history(ticker,price_as_of);
      CREATE TABLE IF NOT EXISTS investment_eod_refresh_attempts(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        ticker TEXT NOT NULL,
        attempted_at TEXT NOT NULL,
        session_date TEXT NOT NULL,
        result TEXT NOT NULL CHECK(result IN ('started','success','error','rejected')),
        detail_code TEXT NOT NULL DEFAULT ''
      );
      CREATE INDEX IF NOT EXISTS idx_investment_eod_attempts
        ON investment_eod_refresh_attempts(ticker,attempted_at);
    "#)
}
#[derive(Clone,Debug)]
struct Config {
    key:Option<String>,
    entitlement_confirmed:bool,
    auto_refresh:bool
}
impl Config {
    fn from_env()->Self{
        let key=env::var("PENNYGLIDE_EOD_API_CO_ID_KEY").ok()
            .filter(|value|!value.trim().is_empty()&&value.len()<500);
        let entitlement_confirmed=env::var("PENNYGLIDE_EOD_LICENSE_CONFIRMED")
            .ok().as_deref()==Some("true");
        let auto_refresh=env::var("PENNYGLIDE_EOD_AUTO_REFRESH")
            .ok().as_deref()==Some("true");
        Self{key,entitlement_confirmed,auto_refresh}
    }
    fn ready(&self)->bool{self.entitlement_confirmed && self.key.is_some()}
    fn mode(&self)->&'static str{
        if self.ready(){if self.auto_refresh{"daily_eod_catchup"}
            else{"manual_on_demand"}}else{"manual_input_only"}
    }
}
fn wib_now()->DateTime<FixedOffset>{
    Utc::now().with_timezone(&FixedOffset::east_opt(7*3600).expect("constant +7 hours"))
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct EodQuote {
    pub(crate) ticker:String,
    pub(crate) close:i64,
    pub(crate) date:String
}
fn parsed_date(raw:&str)->Option<NaiveDate>{
    let prefix=raw.get(..10)?;
    NaiveDate::parse_from_str(prefix,"%Y-%m-%d").ok()
}
fn valid_price(value:&Value)->Option<i64>{
    if let Some(value)=value.as_i64(){
        return if (1..=MAX_QUOTE).contains(&value){Some(value)}else{None}
    }
    if let Some(text)=value.as_str(){
        // Never accept exponential, locale-separated or fractional quotes
        // where price scale might be ambiguous.
        if text.is_empty()||!text.chars().all(|c|c.is_ascii_digit()){return None}
        let result=text.parse::<i64>().ok()?;
        return if (1..=MAX_QUOTE).contains(&result){Some(result)}else{None}
    }
    if let Some(value)=value.as_f64(){
        if value.fract()!=0.0 || value<=0.0 || value>MAX_QUOTE as f64{return None}
        return Some(value as i64)
    }
    None
}
/// Strict parser for documented EOD/daily bars; fail closed if vendor schema
/// changes. NEVER infer daily close from 'last' intraday price or adjusted close.
fn parse_daily_response(ticker:&str,payload:&Value,today:NaiveDate)->Result<EodQuote,&'static str>{
    if payload.get("is_success").and_then(Value::as_bool)!=Some(true){
        return Err("provider_rejected_request")
    }
    let data=payload.get("data").ok_or("missing_data")?;
    let candidates=[
        data.as_array(),
        data.get("items").and_then(Value::as_array),
        data.get("bars").and_then(Value::as_array),
        data.get("candles").and_then(Value::as_array),
        data.get("records").and_then(Value::as_array),
        data.get("data").and_then(Value::as_array),
    ];
    let rows=candidates.into_iter().flatten().next().ok_or("unsupported_provider_schema")?;
    let mut selected:Option<EodQuote>=None;
    for row in rows{
        let r_ticker=row.get("symbol").or_else(||row.get("ticker"))
            .and_then(Value::as_str);
        if let Some(r_ticker)=r_ticker {
            if r_ticker.trim_end_matches(".JK").to_ascii_uppercase()!=ticker{
                continue
            }
        }
        let Some(date_raw)=row.get("date")
            .or_else(||row.get("trading_date"))
            .or_else(||row.get("timestamp")).and_then(Value::as_str)
            else{continue};
        let Some(date)=parsed_date(date_raw) else{continue};
        if date>today || today.signed_duration_since(date).num_days()>MAX_DAYS_OLD{
            continue
        }
        let Some(price)=row.get("close")
            .or_else(||row.get("closing_price"))
            .or_else(||row.get("close_price")).and_then(valid_price)
            else{continue};
        let quote=EodQuote{ticker:ticker.into(),close:price,date:date.to_string()};
        if selected.as_ref().is_none_or(|prior|prior.date<quote.date){
            selected=Some(quote);
        }
    }
    selected.ok_or("missing_recent_eod_close")
}
pub(crate) fn stored_quote(db:&Connection,ticker:&str)->ApiResult<Option<EodQuote>>{
    let row=db.query_row(
        "SELECT price_per_share,price_as_of FROM investment_eod_quotes WHERE ticker=?1",
        [ticker],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))
    ).optional()?;
    Ok(row.map(|(close,date)|EodQuote{ticker:ticker.into(),close,date}))
}
pub(crate) fn stored_quotes(db:&Connection)->ApiResult<Vec<EodQuote>>{
    let mut stmt=db.prepare("SELECT ticker,price_per_share,price_as_of FROM investment_eod_quotes")?;
    let rows=stmt.query_map([],|r|Ok(EodQuote{
        ticker:r.get(0)?,close:r.get(1)?,date:r.get(2)?,
    }))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
/// Atomic, monotonic quote refresh. Financial transactions are not touched.
pub(crate) fn save_quote(db:&Connection,quote:&EodQuote)->ApiResult<bool>{
    let last=stored_quote(db,&quote.ticker)?;
    if last.as_ref().is_some_and(|old|
        old.date>quote.date || (old.date==quote.date&&old.close==quote.close)){
        return Ok(false)
    }
    let at=Utc::now().to_rfc3339();
    let tx=db.unchecked_transaction()?;
    tx.execute(
       "INSERT INTO investment_eod_quotes(ticker,price_per_share,price_as_of,source,received_at)
        VALUES(?1,?2,?3,'api_co_id',?4)
        ON CONFLICT(ticker) DO UPDATE SET
         price_per_share=excluded.price_per_share,price_as_of=excluded.price_as_of,
         source='api_co_id',received_at=excluded.received_at",
       params![quote.ticker,quote.close,quote.date,at])?;
    tx.execute(
       "INSERT INTO investment_eod_quote_history(ticker,price_per_share,price_as_of,source,received_at)
        VALUES(?1,?2,?3,'api_co_id',?4)",
       params![quote.ticker,quote.close,quote.date,at])?;
    tx.commit()?;
    Ok(true)
}
fn active_symbols(db:&Connection)->ApiResult<Vec<String>>{
    crate::investment_ledger::held_symbols(db)
}
fn most_recent_completed_session(now:DateTime<FixedOffset>)->NaiveDate{
    // Quotes from the current session are only considered completed after
    // 18:00 WIB. Before then use the last weekday. Exchange holidays are
    // not inferred: provider can return the last actual trading session.
    let mut date=if now.hour()>=18{now.date_naive()}
        else{now.date_naive()-chrono::Duration::days(1)};
    while matches!(date.weekday(),Weekday::Sat|Weekday::Sun){
        date-=chrono::Duration::days(1)
    }
    date
}
fn is_auto_window(now:DateTime<FixedOffset>)->bool{
    // When a laptop boots on a weekday morning, catch up on the previous
    // completed close. At/after 18:00 WIB, fetch the current day's close.
    matches!(now.weekday(),Weekday::Mon|Weekday::Tue|Weekday::Wed|Weekday::Thu|Weekday::Fri) &&
        (7..=22).contains(&now.hour())
}
fn can_attempt(db:&Connection,ticker:&str,now:DateTime<FixedOffset>)->ApiResult<bool>{
    let day=now.date_naive().to_string();
    let count:i64=db.query_row(
      "SELECT COUNT(*) FROM investment_eod_refresh_attempts
       WHERE ticker=?1 AND session_date=?2",
      params![ticker,day],|r|r.get(0))?;
    if count>=REFRESH_LIMIT_PER_DAY{return Ok(false)}
    let month=day.get(..7).unwrap_or("");
    let total_month:i64=db.query_row(
      "SELECT COUNT(*) FROM investment_eod_refresh_attempts
       WHERE substr(session_date,1,7)=?1",[month],|r|r.get(0))?;
    if total_month>=MONTHLY_REQUEST_BUDGET{return Ok(false)}
    let last:Option<String>=db.query_row(
      "SELECT attempted_at FROM investment_eod_refresh_attempts
       WHERE ticker=?1 ORDER BY id DESC LIMIT 1",
      [ticker],|r|r.get(0)).optional()?;
    if let Some(last)=last{
        if let Ok(time)=DateTime::parse_from_rfc3339(&last){
            if now.signed_duration_since(time).num_minutes()<RETRY_COOLDOWN_MINUTES{
                return Ok(false)
            }
        }
    }
    // During one session, once we already have a quote with the same market date
    // as today, skip additional fetches. A delayed EOD feed on holiday may
    // return an earlier date; the 60-minute cooldown still applies.
    let last_quote=stored_quote(db,ticker)?;
    let expected=most_recent_completed_session(now).to_string();
    if last_quote.is_some_and(|q|q.date>=expected){return Ok(false)}
    Ok(true)
}
fn record_attempt(db:&Connection,ticker:&str,now:DateTime<FixedOffset>)->ApiResult<i64>{
    db.execute(
      "INSERT INTO investment_eod_refresh_attempts(ticker,attempted_at,session_date,result)
       VALUES(?1,?2,?3,'started')",
       params![ticker,now.to_rfc3339(),now.date_naive().to_string()])?;
    Ok(db.last_insert_rowid())
}
fn finish_attempt(db:&Connection,id:i64,result:&str,detail:&str)->ApiResult<()>{
    db.execute(
      "UPDATE investment_eod_refresh_attempts SET result=?2,detail_code=?3 WHERE id=?1",
      params![id,result,detail])?;
    Ok(())
}
#[derive(Serialize)]
pub struct RefreshResult{
    provider:&'static str,
    data_kind:&'static str,
    attempted:usize,
    updated:usize,
    unchanged:usize,
    skipped:usize,
    rejected:usize,
    failed:usize,
    attempted_tickers:Vec<String>,
    message:String,
}
fn require_config()->ApiResult<Config>{
    let config=Config::from_env();
    if !config.ready(){
        return Err(ApiError(StatusCode::CONFLICT,
            "EOD feed is disabled. Configure a vendor API key and confirm your display/portfolio-valuation data rights first.".into()))
    }
    Ok(config)
}
/// Provider endpoint is fixed; user-provided ticker never becomes a hostname.
async fn fetch_quote(ticker:&str,config:&Config,today:NaiveDate)->Result<EodQuote,&'static str>{
    let client=reqwest::Client::builder().timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build().map_err(|_|"http_client_unavailable")?;
    let response=client.get(format!("{DAILY_URL}{ticker}"))
        .header("x-api-co-id",config.key.as_deref().unwrap_or_default())
        .send().await.map_err(|_|"network_error")?;
    if response.status().as_u16()==429{return Err("provider_rate_limited")}
    if response.status().as_u16()==401||response.status().as_u16()==403{
        return Err("provider_key_or_entitlement_rejected")
    }
    if !response.status().is_success(){return Err("provider_http_error")}
    if response.content_length().is_some_and(|size|size>512_000){
        return Err("response_too_large")
    }
    let body=response.bytes().await.map_err(|_|"response_read_error")?;
    if body.len()>512_000{return Err("response_too_large")}
    let value:Value=serde_json::from_slice(&body).map_err(|_|"invalid_json")?;
    parse_daily_response(ticker,&value,today)
}
async fn refresh_inner(s:&AppState)->ApiResult<RefreshResult>{
    // Background quote polling must not request or change prices when off.
    {
        let db=lock(s)?;
        if !crate::features::investments_enabled(&db)?{
            return Err(ApiError(StatusCode::CONFLICT,
                "Investments is disabled".into()))
        }
    }
    let config=require_config()?;
    let now=wib_now();
    let mut symbols={
        let db=lock(s)?;
        crate::investment_ledger::personal_account(&db)?;
        active_symbols(&db)?
    };
    // Rotate among held symbols: prioritize tickers without a saved EOD quote,
    // then the oldest EOD quote. A 10-ticker budget should not starve ticker 11.
    {
        let db=lock(s)?;
        let dates=stored_quotes(&db)?.into_iter()
            .map(|q|(q.ticker,q.date)).collect::<std::collections::BTreeMap<_,_>>();
        symbols.sort_by(|a,b|
            dates.get(a).cmp(&dates.get(b)).then_with(||a.cmp(b)));
    }
    let mut result=RefreshResult{
        provider:PROVIDER,data_kind:"end_of_day",attempted:0,updated:0,
        unchanged:0,skipped:0,rejected:0,failed:0,
        attempted_tickers:Vec::new(),message:String::new(),
    };
    result.skipped+=symbols.len().saturating_sub(MAX_TICKERS);
    for ticker in symbols.into_iter().take(MAX_TICKERS){
        let attempt={
            let db=lock(s)?;
            // The operator may disable Investments during a refresh.
            // Stop scheduling additional requests as soon as the opt-out
            // has been persisted.
            if !crate::features::investments_enabled(&db)?{
                result.message="Investments disabled during EOD refresh".into();
                break
            }
            if !can_attempt(&db,&ticker,now)?{None}
            else{Some(record_attempt(&db,&ticker,now)?)}
        };
        let Some(attempt_id)=attempt else{result.skipped+=1;continue};
        result.attempted+=1;
        result.attempted_tickers.push(ticker.clone());
        // A still-open trading session must never be treated as a completed
        // closing price even if a vendor emits a provisional daily candle.
        let latest_complete=most_recent_completed_session(now);
        let fetched=fetch_quote(&ticker,&config,latest_complete).await;
        let db=lock(s)?;
        if !crate::features::investments_enabled(&db)?{
            finish_attempt(&db,attempt_id,"rejected","module_disabled")?;
            result.rejected+=1;
            result.message="Investments disabled during EOD refresh".into();
            break
        }
        match fetched {
            Ok(quote)=>{
                if !active_symbols(&db)?.contains(&ticker){
                    finish_attempt(&db,attempt_id,"rejected","no_longer_held")?;
                    result.rejected+=1;continue
                }
                let changed=save_quote(&db,&quote)?;
                finish_attempt(&db,attempt_id,"success","ok")?;
                if changed{result.updated+=1}else{result.unchanged+=1}
            },
            Err(code)=>{
                finish_attempt(&db,attempt_id,"error",code)?;
                result.failed+=1;
            }
        }
    }
    if !result.message.is_empty(){return Ok(result)}
    result.message=if result.attempted==0{
        "No quotes requested (no holdings or still within cooldown).".into()
    }else{
        "EOD refresh finished. Per-ticker prices are updated only when vendor data passes validation; failures leave prior quotes unchanged.".into()
    };
    Ok(result)
}
pub async fn refresh(State(s):State<AppState>)->ApiResult<Json<RefreshResult>>{
    Ok(Json(refresh_inner(&s).await?))
}
/// Auto refresh is opt-in; local SQLite/cache remain untouched when no credentials.
pub fn spawn_eod_poll(state:AppState){
    let config=Config::from_env();
    if !config.ready() || !config.auto_refresh{return}
    tokio::spawn(async move {
        let mut interval=tokio::time::interval(Duration::from_secs(3600));
        // First tick also respects the IDX post-close time and per-ticker cooldown.
        loop{
            interval.tick().await;
            if is_auto_window(wib_now()){
                let _=refresh_inner(&state).await;
            }
        }
    });
}
pub async fn status(State(s):State<AppState>)->ApiResult<Json<Value>>{
    let config=Config::from_env();
    let db=lock(&s)?;
    crate::investment_ledger::personal_account(&db)?;
    let holdings=active_symbols(&db)?;
    let today=wib_now().date_naive();
    let mut symbols=Vec::new();
    for ticker in &holdings{
        let manual:Option<(i64,String)>=db.query_row(
            "SELECT price_per_share,price_as_of FROM investment_quotes WHERE ticker=?1",
            [ticker],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let vendor=stored_quote(&db,ticker)?;
        let effective=match(&manual,&vendor){
            (Some((price,date)),Some(q)) if date>=&q.date=>
                Some((*price,date.clone(),"manual")),
            (_,Some(q))=>Some((q.close,q.date.clone(),PROVIDER)),
            (Some((price,date)),None)=>Some((*price,date.clone(),"manual")),
            (None,None)=>None
        };
        let stale=effective.as_ref().and_then(|(_,date,_)|parsed_date(date))
            .map(|date|today.signed_duration_since(date).num_days()>7);
        let latest_attempt:Option<(String,String,String)>=db.query_row(
            "SELECT attempted_at,result,detail_code FROM investment_eod_refresh_attempts
             WHERE ticker=?1 ORDER BY id DESC LIMIT 1",
            [ticker],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        symbols.push(json!({
            "ticker":ticker,
            "last_provider_attempt":latest_attempt.as_ref().map(|v|v.0.clone()),
            "last_provider_result":latest_attempt.as_ref().map(|v|v.1.clone()),
            "last_provider_error_code":latest_attempt.as_ref()
                .and_then(|v|if v.1=="error"{Some(v.2.clone())}else{None}),
            "quote_as_of":effective.as_ref().map(|(_,d,_)|d),
            "source":effective.as_ref().map(|(_,_,source)|source),
            "data_kind":effective.as_ref().map(|(_,_,source)|
                if *source=="manual"{"manual"}else{"end_of_day"}),
            "stale":stale,
            "real_time":false
        }));
    }
    let total=holdings.len();
    Ok(Json(json!({
        "provider":if config.ready(){PROVIDER}else{"manual"},
        "connection_status":if config.ready(){"configured"}else{"not_connected"},
        "licensed_vendor_entitlement_confirmed":config.entitlement_confirmed,
        "key_configured":config.key.is_some(),
        "live_quotes_enabled":false,
        "refresh_mode":config.mode(),
        "max_symbols_per_refresh":MAX_TICKERS,
        "total_held_symbols":total,
        "symbols":symbols,
        "disclaimer":if config.ready(){
            "Optional vendor EOD feed. Price dates can lag and are never real-time. Check data provider entitlement and freshness."
        }else{
            "No licensed IDX feed configured. All prices are manual unless previously cached EOD prices are present."
        }
    })))
}
#[cfg(test)]
mod tests{
    use super::*;
    use chrono::TimeZone;
    #[test]
    fn parses_last_valid_eod_row_and_rejects_false_prices(){
        let data=json!({"is_success":true,"data":{"bars":[
            {"date":"2026-11-10","close":8100,"symbol":"BBCA"},
            {"date":"2026-11-11","close":8300,"symbol":"BBCA"},
            {"date":"2026-11-12","close":8400,"symbol":"BMRI"}
        ]}});
        let q=parse_daily_response("BBCA",&data,
            NaiveDate::from_ymd_opt(2026,11,13).unwrap()).unwrap();
        assert_eq!((q.ticker.as_str(),q.close,q.date.as_str()),
            ("BBCA",8300,"2026-11-11"));
        assert!(parse_daily_response("BBCA",&json!({"is_success":true,
            "data":{"bars":[{"date":"2026-11-11","close":0}]}}),
            NaiveDate::from_ymd_opt(2026,11,13).unwrap()).is_err());
        assert!(parse_daily_response("BBCA",&json!({"is_success":true,
            "data":{"bars":[{"date":"2026-11-11","last":8300}]}}),
            NaiveDate::from_ymd_opt(2026,11,13).unwrap()).is_err());
        assert!(parse_daily_response("BBCA",&json!({"is_success":false,
            "data":{"bars":[{"date":"2026-11-11","close":8000}]}}),
            NaiveDate::from_ymd_opt(2026,11,13).unwrap()).is_err());
    }
    #[test]
    fn never_overwrites_newer_eod_and_preserves_history(){
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("INSERT INTO investment_assets(ticker) VALUES('BBCA')",[]).unwrap();
        let newer=EodQuote{ticker:"BBCA".into(),close:8300,date:"2026-11-12".into()};
        let older=EodQuote{ticker:"BBCA".into(),close:8200,date:"2026-11-11".into()};
        assert!(save_quote(&db,&newer).unwrap());
        assert!(!save_quote(&db,&older).unwrap());
        assert!(!save_quote(&db,&newer).unwrap());
        assert_eq!(stored_quote(&db,"BBCA").unwrap(),Some(newer));
        let count:i64=db.query_row("SELECT COUNT(*) FROM investment_eod_quote_history",[],
            |r|r.get(0)).unwrap();
        assert_eq!(count,1);
    }
    #[test]
    fn no_entitlement_means_no_connection(){
        let disabled=Config{key:None,entitlement_confirmed:false,auto_refresh:true};
        assert!(!disabled.ready());
        assert_eq!(disabled.mode(),"manual_input_only");
    }
    #[test]
    fn per_ticker_cooldown_and_monthly_budget_are_enforced(){
        use chrono::TimeZone;
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("INSERT INTO investment_assets(ticker) VALUES('BBCA')",[]).unwrap();
        let now=FixedOffset::east_opt(7*3600).unwrap()
            .with_ymd_and_hms(2026,11,17,18,20,0).single().unwrap();
        assert!(can_attempt(&db,"BBCA",now).unwrap());
        record_attempt(&db,"BBCA",now).unwrap();
        assert!(!can_attempt(&db,"BBCA",now).unwrap());
        assert!(can_attempt(&db,"BBCA",now+chrono::Duration::hours(4)).unwrap());
        db.execute(
          "INSERT INTO investment_eod_refresh_attempts
           (ticker,attempted_at,session_date,result)
           SELECT 'BMRI','2026-11-17T08:00:00+07:00','2026-11-' || printf('%02d',(n%29)+1),'success'
           FROM (WITH RECURSIVE nums(n) AS
             (SELECT 0 UNION ALL SELECT n+1 FROM nums WHERE n<398)
             SELECT n FROM nums)",[]
        ).unwrap();
        assert!(!can_attempt(&db,"BMRI",now).unwrap());
        assert!(!can_attempt(&db,"TLKM",now).unwrap()); // monthly global quota
    }
    #[test]
    fn scheduled_poll_never_claims_live(){
        let date=FixedOffset::east_opt(7*3600).unwrap()
            .with_ymd_and_hms(2026,11,17,18,30,0).single().unwrap();
        assert!(is_auto_window(date));
        assert_eq!(most_recent_completed_session(date).to_string(),"2026-11-17");
        let morning=FixedOffset::east_opt(7*3600).unwrap()
            .with_ymd_and_hms(2026,11,16,9,30,0).single().unwrap();
        assert!(is_auto_window(morning));
        assert_eq!(most_recent_completed_session(morning).to_string(),"2026-11-13");
        let weekend=FixedOffset::east_opt(7*3600).unwrap()
            .with_ymd_and_hms(2026,11,21,18,30,0).single().unwrap();
        assert!(!is_auto_window(weekend));
        assert_eq!(most_recent_completed_session(weekend).to_string(),"2026-11-20");
    }
}
