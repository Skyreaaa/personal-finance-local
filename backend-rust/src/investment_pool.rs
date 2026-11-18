//! Aggregate pooled investment dashboard.
//! Capital contributions are *economic ownership weights*, never live broker cash.
use crate::{invalid,lock,ApiError,ApiResult,AppState};
use crate::investment_ledger::personal_account;
use axum::{extract::State,http::StatusCode,Json};
use chrono::{Local,NaiveDate,Utc};
use rusqlite::{params,Connection,OptionalExtension};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};

const LIMIT:i64=1_000_000_000_000;
const LOT_SIZE:i64=100;
pub fn initialize(db:&Connection)->rusqlite::Result<()>{
    db.execute_batch(r#"
        CREATE TABLE IF NOT EXISTS investment_pool_cash_baseline(
          id INTEGER PRIMARY KEY CHECK(id=1),
          amount INTEGER NOT NULL CHECK(amount>=0),
          as_of TEXT NOT NULL, note TEXT NOT NULL DEFAULT '',
          recorded_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS investment_pool_dividends(
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          request_id TEXT NOT NULL UNIQUE,
          ticker TEXT NOT NULL REFERENCES investment_assets(ticker),
          paid_on TEXT NOT NULL,
          amount INTEGER NOT NULL CHECK(amount>0),
          note TEXT NOT NULL DEFAULT '',
          recorded_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS investment_pool_dividend_rights(
          dividend_id INTEGER NOT NULL REFERENCES investment_pool_dividends(id),
          participant_id INTEGER NOT NULL REFERENCES investment_participants(id),
          amount INTEGER NOT NULL CHECK(amount>=0),
          contribution_at_record INTEGER NOT NULL CHECK(contribution_at_record>0),
          PRIMARY KEY(dividend_id,participant_id)
        );
        CREATE TABLE IF NOT EXISTS investment_pool_reinvestments(
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          request_id TEXT NOT NULL UNIQUE,
          ticker TEXT NOT NULL REFERENCES investment_assets(ticker),
          traded_on TEXT NOT NULL,
          lots INTEGER NOT NULL CHECK(lots>0),
          price_per_share INTEGER NOT NULL CHECK(price_per_share>0),
          fee INTEGER NOT NULL CHECK(fee>=0),
          cost INTEGER NOT NULL CHECK(cost>0),
          note TEXT NOT NULL DEFAULT '',
          recorded_at TEXT NOT NULL
        );
        -- Confirmed historical stock purchases already included in
        -- a later opening snapshot. Cash is real, extra shares are not.
        CREATE TABLE IF NOT EXISTS investment_pool_cash_revisions(
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          previous_amount INTEGER NOT NULL CHECK(previous_amount>=0),
          previous_as_of TEXT NOT NULL,
          corrected_amount INTEGER NOT NULL CHECK(corrected_amount>=0),
          corrected_as_of TEXT NOT NULL,
          reason TEXT NOT NULL,
          recorded_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS investment_pool_opening_inclusions(
          reinvestment_id INTEGER PRIMARY KEY
            REFERENCES investment_pool_reinvestments(id),
          opening_id INTEGER NOT NULL
            REFERENCES investment_opening_positions(id),
          confirmed_at TEXT NOT NULL
        );
    "#)
}
fn date(raw:&str)->ApiResult<String>{
    let d=NaiveDate::parse_from_str(raw,"%Y-%m-%d").map_err(|_|invalid("Date must use YYYY-MM-DD"))?;
    if d.to_string()!=raw||d>Local::now().date_naive(){return Err(invalid("Date cannot be in the future"))}
    Ok(raw.into())
}
fn ticker(raw:&str)->ApiResult<String>{
    let t=raw.trim().to_ascii_uppercase();
    if t.len()<2||t.len()>8||!t.bytes().all(|x|x.is_ascii_uppercase()||x.is_ascii_digit()){
        return Err(invalid("Ticker must contain 2-8 letters or digits"))
    }
    Ok(t)
}
fn request_id(raw:&str)->ApiResult<()>{
    if !(8..=128).contains(&raw.len())||
        !raw.bytes().all(|x|x.is_ascii_alphanumeric()||x==b'-'||x==b'_'){
        return Err(invalid("Invalid request identifier"))
    }
    Ok(())
}
fn note(raw:&str)->ApiResult<String>{
    let n=raw.trim();
    if n.chars().count()>200||n.chars().any(char::is_control){
        return Err(invalid("Note cannot exceed 200 characters"))
    }
    Ok(n.into())
}
#[derive(Clone,Debug,Serialize)]
struct Capital {id:i64,name:String,amount:i64}
fn capital(db:&Connection)->ApiResult<Vec<Capital>>{
    let mut stmt=db.prepare(
        "SELECT p.id,p.name,COALESCE(SUM(CASE WHEN c.direction='contribution'
            AND r.cash_event_id IS NULL THEN c.amount ELSE 0 END),0)
         FROM investment_participants p
         LEFT JOIN investment_cash_events c ON c.participant_id=p.id
         LEFT JOIN investment_cash_reversals r ON r.cash_event_id=c.id
         GROUP BY p.id,p.name ORDER BY p.id")?;
    let iter=stmt.query_map([],|r|Ok(Capital{
        id:r.get(0)?,name:r.get(1)?,amount:r.get(2)?
    }))?;
    let rows=iter.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
// Largest-remainder method: every dividend rupiah is allocated exactly once.
// Same policy for signed portfolio P/L, preserving total even with negative values.
fn allocate(amount:i64,capital:&[Capital])->ApiResult<Vec<(i64,i64)>>{
    if capital.is_empty(){return Ok(vec![])}
    let total:i128=capital.iter().map(|p|i128::from(p.amount)).sum();
    if total<=0{return Err(invalid("Record historical investor contributions before allocating returns"))}
    let magnitude=i128::from(amount).abs();
    let mut results=Vec::with_capacity(capital.len());
    let mut assigned=0i128;
    for p in capital{
        let weighted=magnitude*i128::from(p.amount.max(0));
        let quotient=weighted/total;
        let remainder=weighted%total;
        assigned+=quotient;
        results.push((p.id,quotient,remainder));
    }
    let mut remaining=magnitude-assigned;
    let mut priority=(0..results.len()).collect::<Vec<_>>();
    priority.sort_by(|&a,&b|
        results[b].2.cmp(&results[a].2).then_with(||results[a].0.cmp(&results[b].0)));
    for idx in priority{
        if remaining==0{break}
        results[idx].1+=1;remaining-=1;
    }
    results.into_iter().map(|(id,value,_)|
        Ok((id,i64::try_from(if amount<0{-value}else{value})
            .map_err(|_|invalid("Allocation overflow"))?))).collect()
}
#[derive(Serialize)]
struct Position{
    ticker:String,lots:i64,average_buy:f64,cost_basis:i64,
    opening_as_of:Option<String>,
    close:Option<i64>,close_as_of:Option<String>,price_source:Option<String>,
    market_value:Option<i64>,unrealized_pnl:Option<i64>,
}
fn positions(db:&Connection)->ApiResult<Vec<Position>>{
    let mut stmt=db.prepare(
        "SELECT ticker,SUM(shares),SUM(cost_basis)
         FROM investment_opening_positions
         WHERE voided_at IS NULL GROUP BY ticker")?;
    let seed=stmt.query_map([],|r|Ok((
        r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?
    )))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows=BTreeMap::<String,(i64,i64)>::new();
    for(ticker,shares,basis)in seed{rows.insert(ticker,(shares,basis));}
    let mut buys=db.prepare(
        "SELECT r.ticker,r.lots,r.price_per_share,r.fee
         FROM investment_pool_reinvestments r
         LEFT JOIN investment_pool_opening_inclusions i ON i.reinvestment_id=r.id
         WHERE i.reinvestment_id IS NULL ORDER BY r.id")?;
    let items=buys.query_map([],|r|Ok((
        r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?
    )))?;
    for item in items{
        let(ticker,lots,price,fee)=item?;
        let shares=lots.checked_mul(LOT_SIZE).ok_or_else(||invalid("Share overflow"))?;
        let cost=shares.checked_mul(price).and_then(|v|v.checked_add(fee))
            .ok_or_else(||invalid("Reinvestment overflow"))?;
        let item=rows.entry(ticker).or_insert((0,0));
        item.0=item.0.checked_add(shares).ok_or_else(||invalid("Share overflow"))?;
        item.1=item.1.checked_add(cost).ok_or_else(||invalid("Basis overflow"))?;
    }
    let vendor=crate::investment_market::stored_quotes(db)?.into_iter()
        .map(|q|(q.ticker,(q.close,q.date))).collect::<BTreeMap<_,_>>();
    let mut output=Vec::new();
    for(ticker,(shares,basis))in rows{
        if shares<=0{continue}
        let opening_as_of:Option<String>=db.query_row(
            "SELECT MAX(as_of) FROM investment_opening_positions
             WHERE ticker=?1 AND voided_at IS NULL",
            [&ticker],|r|r.get(0))?;
        let manual:Option<(i64,String)>=db.query_row(
            "SELECT price_per_share,price_as_of FROM investment_quotes WHERE ticker=?1",
            [&ticker],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let quote=match(manual,vendor.get(&ticker)){
            (Some((p,d)),Some((_,vd))) if d.as_str()>=vd.as_str() =>Some((p,d,"manual".to_string())),
            (_,Some((v,vd)))=>Some((*v,vd.clone(),"api_co_id".to_string())),
            (Some((p,d)),None)=>Some((p,d,"manual".to_string())),
            _=>None,
        };
        let market=quote.as_ref().map(|(p,_,_)|shares.checked_mul(*p)
            .ok_or_else(||invalid("Market value overflow"))).transpose()?;
        output.push(Position{
            ticker,lots:shares/LOT_SIZE,average_buy:basis as f64/shares as f64,
            cost_basis:basis,opening_as_of,close:quote.as_ref().map(|x|x.0),
            close_as_of:quote.as_ref().map(|x|x.1.clone()),
            price_source:quote.as_ref().map(|x|x.2.clone()),
            market_value:market,unrealized_pnl:market.map(|v|v-basis),
        });
    }
    Ok(output)
}
#[derive(Debug,Serialize)]
struct Cash {
    as_of:Option<String>,initial:Option<i64>,balance:Option<i64>,
    // Without a brokerage snapshot, calculated cash is ONLY a sum of
    // recorded dividends minus recorded reinvestments, not verified RDN.
    status:&'static str,
}
fn cash(db:&Connection)->ApiResult<Cash>{
    let initial:Option<(i64,String)>=db.query_row(
        "SELECT amount,as_of FROM investment_pool_cash_baseline WHERE id=1",
        [],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    // Cash baseline is a verified as-of balance: receipts or purchases on/before
    // that date are ALREADY reflected in it and must not be replayed into RDN.
    let (balance,status)=if let Some((amount,as_of))=initial.as_ref(){
        let dividends:i64=db.query_row(
            "SELECT COALESCE(SUM(amount),0) FROM investment_pool_dividends WHERE paid_on>?1",
            [as_of],|r|r.get(0))?;
        let purchases:i64=db.query_row(
            "SELECT COALESCE(SUM(cost),0) FROM investment_pool_reinvestments WHERE traded_on>?1",
            [as_of],|r|r.get(0))?;
        (Some(amount.checked_add(dividends).and_then(|v|v.checked_sub(purchases))
            .ok_or_else(||invalid("Brokerage cash overflow"))?),"reconciled_baseline")
    }else{
        let activity:i64=db.query_row(
            "SELECT (SELECT COUNT(*) FROM investment_pool_dividends) +
                    (SELECT COUNT(*) FROM investment_pool_reinvestments)",
            [],|r|r.get(0))?;
        if activity==0{(None,"unknown")}
        else{
            // Every registered dividend immediately credits tracked broker
            // cash on its payment date. Reinvestment consumes tracked cash.
            // The result is NOT a verified broker statement balance.
            let received:i64=db.query_row(
                "SELECT COALESCE(SUM(amount),0) FROM investment_pool_dividends",
                [],|r|r.get(0))?;
            let spent:i64=db.query_row(
                "SELECT COALESCE(SUM(cost),0) FROM investment_pool_reinvestments",
                [],|r|r.get(0))?;
            (Some(received.checked_sub(spent)
                .ok_or_else(||invalid("Tracked dividend cash overflow"))?),"dividend_ledger_only")
        }
    };
    Ok(Cash{as_of:initial.as_ref().map(|x|x.1.clone()),
        initial:initial.as_ref().map(|x|x.0),balance,status})
}
fn available_dividend(db:&Connection)->ApiResult<i64>{
    // Track all dividend inflows and reinvestments; RDN snapshots do not erase
    // historical dividend buying power or rights. Actual cash may separately
    // be reconciled to a dated bank/broker statement.
    let received:i64=db.query_row(
        "SELECT COALESCE(SUM(amount),0) FROM investment_pool_dividends",
        [],|r|r.get(0))?;
    let spent:i64=db.query_row(
        "SELECT COALESCE(SUM(cost),0) FROM investment_pool_reinvestments",
        [],|r|r.get(0))?;
    received.checked_sub(spent).ok_or_else(||invalid("Dividend cash total overflow"))
}
fn dividend_available_on(db:&Connection,trade_date:&str)->ApiResult<i64>{
    let received:i64=db.query_row(
        "SELECT COALESCE(SUM(amount),0) FROM investment_pool_dividends
         WHERE paid_on<=?1",[trade_date],|r|r.get(0))?;
    let spent:i64=db.query_row(
        "SELECT COALESCE(SUM(cost),0) FROM investment_pool_reinvestments
         WHERE traded_on<=?1",[trade_date],|r|r.get(0))?;
    received.checked_sub(spent).ok_or_else(||invalid("Dividend funds overflow"))
}
fn reconciled_cash_on(db:&Connection,as_of:&str,trade_date:&str,initial:i64)
    ->ApiResult<i64>{
    let dividends:i64=db.query_row(
        "SELECT COALESCE(SUM(amount),0) FROM investment_pool_dividends
         WHERE paid_on>?1 AND paid_on<=?2",
        params![as_of,trade_date],|r|r.get(0))?;
    let spent:i64=db.query_row(
        "SELECT COALESCE(SUM(cost),0) FROM investment_pool_reinvestments
         WHERE traded_on>?1 AND traded_on<=?2",
        params![as_of,trade_date],|r|r.get(0))?;
    initial.checked_add(dividends).and_then(|v|v.checked_sub(spent))
        .ok_or_else(||invalid("Brokerage cash at trade date overflow"))
}
fn summary(db:&Connection)->ApiResult<Value>{
    personal_account(db)?;
    let investors=capital(db)?;
    let total:i64=investors.iter().try_fold(0i64,|acc,p|
        acc.checked_add(p.amount).ok_or_else(||invalid("Capital contribution total overflow")))?;
    let holdings=positions(db)?;
    let cash_state=cash(db)?;
    let basis=holdings.iter().try_fold(0i64,|a,p|
        a.checked_add(p.cost_basis).ok_or_else(||invalid("Portfolio cost basis overflow")))?;
    let complete=holdings.iter().all(|p|p.market_value.is_some());
    let market=if complete{Some(holdings.iter().try_fold(0i64,|a,p|
        a.checked_add(p.market_value.unwrap_or(0)).ok_or_else(||invalid("Market total overflow")))?)}else{None};
    let pnl=market.map(|v|v-basis);
    let profit_shares=if let Some(value)=pnl{allocate(value,&investors)?}else{Vec::new()};
    let mut rights=BTreeMap::<i64,i64>::new();
    let mut stmt=db.prepare(
        "SELECT participant_id,COALESCE(SUM(amount),0) FROM investment_pool_dividend_rights
         GROUP BY participant_id")?;
    let rights_iter=stmt.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?;
    for row in rights_iter{let(id,value)=row?;rights.insert(id,value);}
    let mut div_stmt=db.prepare(
        "SELECT id,ticker,paid_on,amount,note FROM investment_pool_dividends ORDER BY id DESC")?;
    let dividends=div_stmt.query_map([],|r|Ok(json!({
        "id":r.get::<_,i64>(0)?,"ticker":r.get::<_,String>(1)?,
        "date":r.get::<_,String>(2)?,"amount":r.get::<_,i64>(3)?,
        "note":r.get::<_,String>(4)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut reinvest_stmt=db.prepare(
        "SELECT r.id,r.ticker,r.traded_on,r.lots,r.price_per_share,
                r.fee,r.cost,r.note,
                CASE WHEN i.reinvestment_id IS NOT NULL THEN 1 ELSE 0 END
         FROM investment_pool_reinvestments r
         LEFT JOIN investment_pool_opening_inclusions i ON i.reinvestment_id=r.id
         ORDER BY r.id DESC")?;
    let mut rights_stmt=db.prepare(
        "SELECT p.name,a.amount
         FROM investment_pool_dividend_rights a
         JOIN investment_participants p ON p.id=a.participant_id
         WHERE a.dividend_id=?1 ORDER BY p.id")?;
    let mut dividend_rows=dividends;
    for dividend in &mut dividend_rows{
        let id=dividend["id"].as_i64().unwrap_or(0);
        let portions=rights_stmt.query_map([id],|r|Ok(json!({
            "investor":r.get::<_,String>(0)?,"amount":r.get::<_,i64>(1)?
        })))?.collect::<rusqlite::Result<Vec<_>>>()?;
        dividend["allocations"]=json!(portions);
    }
    let reinvestments=reinvest_stmt.query_map([],|r|Ok(json!({
        "id":r.get::<_,i64>(0)?,"ticker":r.get::<_,String>(1)?,
        "date":r.get::<_,String>(2)?,"lots":r.get::<_,i64>(3)?,
        "price":r.get::<_,i64>(4)?,"fee":r.get::<_,i64>(5)?,
        "cost":r.get::<_,i64>(6)?,"note":r.get::<_,String>(7)?,
        "included_in_opening":r.get::<_,i64>(8)?!=0
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let ownership=investors.iter().map(|p|{
        let contribution=p.amount.max(0);
        let percent=if total>0{contribution as f64/total as f64*100.0}else{0.0};
        let value=pnl.and_then(|_|profit_shares.iter().find(|(id,_)|*id==p.id).map(|(_,v)|*v));
        let equity=if let (Some(v),Some(c))=(market,cash_state.balance){
            allocate(v+c,&investors).ok()
                .and_then(|items|items.into_iter().find(|(id,_)|*id==p.id).map(|(_,v)|v))
        }else{None};
        json!({"id":p.id,"name":p.name,"contribution":contribution,
            "ownership_percent":percent,"unrealized_pnl":value,
            "dividends_received":rights.get(&p.id).copied().unwrap_or(0),
            "estimated_equity":equity})
    }).collect::<Vec<_>>();
    let uncategorized_events:i64=db.query_row(
        "SELECT COUNT(*) FROM investment_trades t WHERE NOT EXISTS
         (SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)",[],
        |r|r.get(0))?;
    let mut revisions_stmt=db.prepare(
        "SELECT previous_amount,previous_as_of,corrected_amount,corrected_as_of,
                reason,recorded_at FROM investment_pool_cash_revisions
         ORDER BY id DESC LIMIT 10")?;
    let cash_revisions=revisions_stmt.query_map([],|r|Ok(json!({
        "previous_amount":r.get::<_,i64>(0)?,
        "previous_as_of":r.get::<_,String>(1)?,
        "corrected_amount":r.get::<_,i64>(2)?,
        "corrected_as_of":r.get::<_,String>(3)?,
        "reason":r.get::<_,String>(4)?,
        "recorded_at":r.get::<_,String>(5)?
    })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let total_equity=match(market,cash_state.balance){
        (Some(m),Some(c))=>m.checked_add(c),_=>None
    };
    Ok(json!({
        "investors":ownership,"contribution_total":total,"positions":holdings,
        "total_cost_basis":basis,"market_value":market,"unrealized_pnl":pnl,
        "cash":cash_state,"cash_revisions":cash_revisions,"total_equity":total_equity,
        "dividend_cash_available":available_dividend(db)?,
        "dividends":dividend_rows,"reinvestments":reinvestments,
        "legacy_trades_unreconciled":uncategorized_events,
        "disclaimer":"Contributions establish internal economic percentages; not liquid broker cash, not legal shareholder records. EOD quotes are dated, never live."
    }))
}
pub async fn get_pool(State(s):State<AppState>)->ApiResult<Json<Value>>{
    let db=lock(&s)?;
    Ok(Json(summary(&db)?))
}
#[derive(Deserialize)]
pub struct CashInput{amount:i64,as_of:String,#[serde(default)]note:String}
fn record_cash(db:&mut Connection,input:&CashInput)->ApiResult<()>{
    personal_account(db)?;
    if !(0..=LIMIT).contains(&input.amount){return Err(invalid("Cash must be a valid whole-rupiah balance"))}
    let when=date(&input.as_of)?;
    let note=note(&input.note)?;
    let previous:Option<(i64,String)>=db.query_row(
        "SELECT amount,as_of FROM investment_pool_cash_baseline WHERE id=1",
        [],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    if previous.as_ref().is_some_and(|(amount,as_of)|
        *amount==input.amount&&as_of==&when){return Ok(())}
    if previous.is_some()&&note.is_empty(){
        return Err(invalid("A reason is required to correct an existing RDN balance"))
    }
    let tx=db.transaction()?;
    tx.execute("INSERT INTO investment_pool_cash_baseline(id,amount,as_of,note,recorded_at)
                VALUES(1,?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET
                amount=excluded.amount,as_of=excluded.as_of,note=excluded.note,
                recorded_at=excluded.recorded_at",
        params![input.amount,when,note,Utc::now().to_rfc3339()])?;
    // Validate all cash movements after the dated snapshot, not just the
    // end balance. Recorded receipts on/before as_of are already in snapshot.
    let mut stmt=tx.prepare(
        "SELECT date,flow,amount FROM (
          SELECT paid_on AS date,0 AS flow,amount
          FROM investment_pool_dividends WHERE paid_on>?1
          UNION ALL
          SELECT traded_on AS date,1 AS flow,cost AS amount
          FROM investment_pool_reinvestments WHERE traded_on>?1
         ) ORDER BY date,flow")?;
    let events=stmt.query_map([&when],|r|Ok((
        r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?
    )))?.collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    let mut balance=input.amount;
    for(_,flow,amount)in events{
        balance=(if flow==0{balance.checked_add(amount)}
            else{balance.checked_sub(amount)})
            .ok_or_else(||invalid("Brokerage cash overflow after reconciliation"))?;
        if balance<0{
            return Err(invalid("Corrected RDN balance would be negative after a recorded reinvestment"))
        }
    }
    if let Some((old_amount,old_date))=previous{
        tx.execute("INSERT INTO investment_pool_cash_revisions(
           previous_amount,previous_as_of,corrected_amount,corrected_as_of,reason,recorded_at)
           VALUES(?1,?2,?3,?4,?5,?6)",
           params![old_amount,old_date,input.amount,when,note,Utc::now().to_rfc3339()])?;
    }
    tx.commit()?;Ok(())
}
pub async fn set_cash(State(s):State<AppState>,Json(input):Json<CashInput>)->ApiResult<Json<Value>>{
    let mut db=lock(&s)?;record_cash(&mut db,&input)?;Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
pub struct DividendInput{
    request_id:String,ticker:String,date:String,amount:i64,
    #[serde(default)]note:String
}
fn record_dividend(db:&mut Connection,input:&DividendInput)->ApiResult<i64>{
    personal_account(db)?;request_id(&input.request_id)?;
    let ticker=ticker(&input.ticker)?;
    let date=date(&input.date)?;let note=note(&input.note)?;
    if !(1..=LIMIT).contains(&input.amount){return Err(invalid("Enter positive net dividend in IDR"))}
    if let Some((id,prior_ticker,prior_date,prior_amount,prior_note))=db.query_row(
        "SELECT id,ticker,paid_on,amount,note
         FROM investment_pool_dividends WHERE request_id=?1",
        [&input.request_id],|r|Ok((
            r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,i64>(3)?,r.get::<_,String>(4)?
        ))).optional()?{
        if prior_ticker==ticker&&prior_date==date&&prior_amount==input.amount&&prior_note==note{
            return Ok(id)
        }
        return Err(ApiError(StatusCode::CONFLICT,
            "Dividend request ID was already used for different data".into()))
    }
    // Historical dividends may predate today's cash snapshot or exist before
    // brokerage cash has been reconciled. They still establish investor rights.
    // A prior receipt must NOT increase a later as-of cash balance again.
    let holdings=positions(db)?;
    if !holdings.iter().any(|p|p.ticker==ticker){
        return Err(invalid("Dividend ticker must be in existing portfolio holdings"))
    }
    let investors=capital(db)?;
    let shares=allocate(input.amount,&investors)?;
    let contribution=investors.iter().map(|p|(p.id,p.amount))
        .collect::<BTreeMap<_,_>>();
    let tx=db.transaction()?;
    tx.execute("INSERT INTO investment_pool_dividends
        (request_id,ticker,paid_on,amount,note,recorded_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![input.request_id,ticker,date,input.amount,note,Utc::now().to_rfc3339()])?;
    let id=tx.last_insert_rowid();
    for (pid,amount)in shares{
        if let Some(weight)=contribution.get(&pid){
            if *weight>0{
                tx.execute("INSERT INTO investment_pool_dividend_rights
                  (dividend_id,participant_id,amount,contribution_at_record)
                  VALUES(?1,?2,?3,?4)",params![id,pid,amount,weight])?;
            }
        }
    }
    tx.commit()?;Ok(id)
}
pub async fn add_dividend(State(s):State<AppState>,Json(input):Json<DividendInput>)
    ->ApiResult<(StatusCode,Json<Value>)>{
    let mut db=lock(&s)?;
    let id=record_dividend(&mut db,&input)?;
    Ok((StatusCode::CREATED,Json(json!({"ok":true,"id":id}))))
}
#[derive(Deserialize)]
pub struct ReinvestInput{
    request_id:String,ticker:String,date:String,lots:i64,price:i64,
    #[serde(default)]fee:i64,#[serde(default)]note:String,
    #[serde(default)]included_in_opening:bool
}
fn reinvest(db:&mut Connection,input:&ReinvestInput)->ApiResult<i64>{
    personal_account(db)?;request_id(&input.request_id)?;
    let ticker=ticker(&input.ticker)?;
    let date=date(&input.date)?;let note=note(&input.note)?;
    if input.lots<=0||input.lots>100_000||input.price<=0||input.price>100_000_000
        ||input.fee<0||input.fee>LIMIT{return Err(invalid("Invalid lots, price or fee"))}
    if let Some((id,old_ticker,old_date,old_lots,old_price,old_fee,old_note,old_included))=db.query_row(
        "SELECT r.id,r.ticker,r.traded_on,r.lots,r.price_per_share,r.fee,
                r.note,CASE WHEN i.reinvestment_id IS NULL THEN 0 ELSE 1 END
         FROM investment_pool_reinvestments r
         LEFT JOIN investment_pool_opening_inclusions i ON i.reinvestment_id=r.id
         WHERE r.request_id=?1",
        [&input.request_id],|r|Ok((
            r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,i64>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?,
            r.get::<_,String>(6)?,r.get::<_,i64>(7)?!=0
        ))).optional()?{
        if old_ticker==ticker&&old_date==date&&old_lots==input.lots&&
            old_price==input.price&&old_fee==input.fee&&old_note==note&&
            old_included==input.included_in_opening{return Ok(id)}
        return Err(ApiError(StatusCode::CONFLICT,
            "Reinvestment request ID was already used for different data".into()))
    }
    let cost=input.lots.checked_mul(LOT_SIZE).and_then(|n|n.checked_mul(input.price))
        .and_then(|n|n.checked_add(input.fee)).ok_or_else(||invalid("Reinvestment amount overflow"))?;
    if cost>LIMIT{return Err(invalid("Reinvestment exceeds supported amount"))}
    if !positions(db)?.iter().any(|p|p.ticker==ticker){
        return Err(invalid("Reinvest only into a ticker already held in the pooled portfolio"))
    }
    let opening:Option<(i64,String)>=db.query_row(
        "SELECT id,as_of FROM investment_opening_positions
         WHERE ticker=?1 AND voided_at IS NULL ORDER BY id DESC LIMIT 1",
        [&ticker],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let already_in_opening=opening.as_ref()
        .is_some_and(|(_,opening_date)|date.as_str()<=opening_date.as_str());
    if already_in_opening&&!input.included_in_opening{
        return Err(invalid("Historical purchase predates opening stock: confirm it is already included in opening lots and cost basis"))
    }
    if !already_in_opening&&input.included_in_opening{
        return Err(invalid("Only historical reinvestments on/before an active opening stock snapshot can be marked included"))
    }
    let latest_reinvest:Option<String>=db.query_row(
        "SELECT MAX(traded_on) FROM investment_pool_reinvestments",[],|r|r.get(0))?;
    if latest_reinvest.as_deref().is_some_and(|d|date.as_str()<d){
        return Err(invalid("Reinvestment date must follow previous reinvestment"))
    }
    let eligible=dividend_available_on(db,&date)?;
    if cost>eligible{return Err(invalid("Reinvestment exceeds dividends received by this trade date"))}
    if cost>available_dividend(db)?{
        return Err(invalid("Reinvestment would overspend recorded dividends after later transactions"))
    }
    // Historical trades dated on/before a later verified RDN snapshot are
    // already reflected in that snapshot; do not subtract them again.
    // Without a snapshot, tracked dividend cash funds the reinvestment.
    // With a snapshot before the trade, require real RDN on the trade date
    // AND after every later recorded event to remain sufficient.
    let rdn=cash(db)?;
    if let (Some(as_of),Some(initial))=(rdn.as_of.as_deref(),rdn.initial){
        if date.as_str()>as_of{
            let at_trade=reconciled_cash_on(db,as_of,&date,initial)?;
            if cost>at_trade{return Err(invalid("Insufficient reconciled RDN cash at trade date"))}
            if cost>rdn.balance.unwrap_or(0){
                return Err(invalid("Reinvestment would exceed current reconciled RDN cash"))
            }
        }
    }
    let tx=db.transaction()?;
    tx.execute("INSERT INTO investment_pool_reinvestments
      (request_id,ticker,traded_on,lots,price_per_share,fee,cost,note,recorded_at)
      VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
      params![input.request_id,ticker,date,input.lots,input.price,input.fee,cost,note,Utc::now().to_rfc3339()])?;
    let id=tx.last_insert_rowid();
    if input.included_in_opening{
        let opening_id=opening.as_ref().map(|(id,_)|*id)
            .ok_or_else(||invalid("Opening stock is required for included historical reinvestment"))?;
        tx.execute(
            "INSERT INTO investment_pool_opening_inclusions
             (reinvestment_id,opening_id,confirmed_at) VALUES(?1,?2,?3)",
            params![id,opening_id,Utc::now().to_rfc3339()])?;
    }
    tx.commit()?;Ok(id)
}
pub async fn add_reinvestment(State(s):State<AppState>,Json(input):Json<ReinvestInput>)
    ->ApiResult<(StatusCode,Json<Value>)>{
    let mut db=lock(&s)?;let id=reinvest(&mut db,&input)?;
    Ok((StatusCode::CREATED,Json(json!({"ok":true,"id":id}))))
}
#[cfg(test)]
mod tests{
    use super::*;
    fn investor(id:i64,amount:i64)->Capital{
        Capital{id,name:format!("Investor {id}"),amount}
    }
    fn fixture()->Connection{
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute(
            "INSERT INTO settings(key,value) VALUES('data_mode','personal')
             ON CONFLICT(key) DO UPDATE SET value='personal'",[]).unwrap();
        db.execute(
            "INSERT INTO investment_accounts(id,broker_code,account_type,updated_at)
             VALUES(1,'XC','personal','2026-11-01')",[]).unwrap();
        for(name,amount)in[
            ("Rianti",4_000_000),("Suastika",15_000_000),
            ("Rafha",3_000_000),("Gilang",2_000_000)
        ]{
            db.execute(
                "INSERT INTO investment_participants(name,created_at) VALUES(?1,'2026-11-01')",
                [name]).unwrap();
            let pid=db.last_insert_rowid();
            db.execute(
                "INSERT INTO investment_cash_events(
                    request_id,participant_id,direction,amount,event_date,note,recorded_at)
                 VALUES(?1,?2,'contribution',?3,'2026-11-01','','2026-11-01')",
                params![format!("contribution-{pid:04}"),pid,amount]).unwrap();
        }
        db.execute(
            "INSERT INTO investment_assets(ticker,exchange,shares_per_lot) VALUES('BMRI','IDX',100)",
            []).unwrap();
        db.execute(
            "INSERT INTO investment_opening_positions(
                request_id,ticker,as_of,shares,average_buy_cents,cost_basis,note,recorded_at)
             VALUES('pooled-opening-2026','BMRI','2025-12-28',1000,432125,4321250,'','2026-11-01')",
            []).unwrap();
        db
    }
    #[test]
    fn confirmed_contributions_are_ownership_not_brokerage_cash(){
        let db=fixture();
        let summary=summary(&db).unwrap();
        assert_eq!(summary["contribution_total"],24_000_000);
        assert_eq!(summary["cash"]["initial"],Value::Null);
        assert_eq!(summary["cash"]["balance"],Value::Null);
        assert_eq!(summary["total_cost_basis"],4_321_250);
        assert_eq!(summary["positions"][0]["lots"],10);
        assert_eq!(summary["legacy_trades_unreconciled"],0);
        let c=capital(&db).unwrap();
        assert_eq!(c.iter().map(|p|p.amount).collect::<Vec<_>>(),
            vec![4_000_000,15_000_000,3_000_000,2_000_000]);
        let weights=summary["investors"].as_array().unwrap();
        assert!((weights[0]["ownership_percent"].as_f64().unwrap()-16.666666667).abs()<0.0001);
        assert_eq!(weights[1]["ownership_percent"].as_f64().unwrap(),62.5);
        assert_eq!(weights[2]["ownership_percent"].as_f64().unwrap(),12.5);
        assert!((weights[3]["ownership_percent"].as_f64().unwrap()-8.333333333).abs()<0.0001);
    }
    #[test]
    fn dividend_and_reinvestment_update_cash_lots_average_and_rights(){
        let mut db=fixture();
        db.execute(
            "INSERT INTO investment_quotes(
                ticker,price_per_share,price_as_of,source,recorded_at)
             VALUES('BMRI',5000,'2026-11-01','manual','2026-11-01')",[]).unwrap();
        record_cash(&mut db,&CashInput{amount:0,as_of:"2026-11-01".into(),
            note:String::new()}).unwrap();
        let div=DividendInput{
            request_id:"pool-dividend-0001".into(),ticker:"BMRI".into(),
            date:"2026-11-02".into(),amount:240_000,note:String::new(),
        };
        let id=record_dividend(&mut db,&div).unwrap();
        assert_eq!(record_dividend(&mut db,&div).unwrap(),id);
        let mut stmt=db.prepare(
            "SELECT amount FROM investment_pool_dividend_rights
             WHERE dividend_id=?1 ORDER BY participant_id").unwrap();
        let parts=stmt.query_map([id],|r|r.get::<_,i64>(0)).unwrap()
            .collect::<rusqlite::Result<Vec<_>>>().unwrap();
        drop(stmt);
        assert_eq!(parts,vec![40_000,150_000,30_000,20_000]);
        assert_eq!(cash(&db).unwrap().balance,Some(240_000));
        assert_eq!(available_dividend(&db).unwrap(),240_000);
        let buy=ReinvestInput{
            request_id:"pool-buy-00000001".into(),ticker:"BMRI".into(),
            date:"2026-11-03".into(),lots:1,price:2_000,fee:500,
            note:String::new(),included_in_opening:false,
        };
        let buy_id=reinvest(&mut db,&buy).unwrap();
        assert_eq!(reinvest(&mut db,&buy).unwrap(),buy_id);
        let portfolio=summary(&db).unwrap();
        assert_eq!(portfolio["positions"][0]["lots"],11);
        assert_eq!(portfolio["total_cost_basis"],4_521_750);
        assert_eq!(portfolio["cash"]["balance"],39_500);
        assert_eq!(portfolio["dividend_cash_available"],39_500);
        assert_eq!(portfolio["market_value"],5_500_000);
        assert_eq!(portfolio["unrealized_pnl"],978_250);
        assert_eq!(portfolio["total_equity"],5_539_500);
        assert_eq!(portfolio["investors"][1]["ownership_percent"],62.5);
        assert_eq!(portfolio["investors"][1]["dividends_received"],150_000);
        let fake_expenses:i64=db.query_row(
            "SELECT COUNT(*) FROM transactions WHERE category='Investment'",[],|r|r.get(0)).unwrap();
        assert_eq!(fake_expenses,0);
    }
    #[test]
    fn reinvestment_cannot_spend_legacy_contributions_or_unreceived_dividends(){
        let mut db=fixture();
        record_cash(&mut db,&CashInput{amount:500_000,as_of:"2026-11-01".into(),
            note:String::new()}).unwrap();
        let buy=ReinvestInput{
            request_id:"pool-buy-unfunded".into(),ticker:"BMRI".into(),
            date:"2026-11-02".into(),lots:1,price:2_000,fee:0,
            note:String::new(),included_in_opening:false,
        };
        assert!(reinvest(&mut db,&buy).is_err()); // RDN alone is not a dividend.
        let bad=DividendInput{
            request_id:"pool-dividend-before".into(),ticker:"BMRI".into(),
            date:"2026-10-30".into(),amount:300_000,note:String::new(),
        };
        // Historic dividends are valid entitlements even if they predate the
        // RDN baseline. The later actual RDN balance already includes them.
        assert!(record_dividend(&mut db,&bad).is_ok());
        assert_eq!(cash(&db).unwrap().balance,Some(500_000));
        // Dividends are available in the recorded dividend ledger even when
        // the verified RDN snapshot already includes their historical cash.
        assert_eq!(available_dividend(&db).unwrap(),300_000);
        assert_eq!(cash(&db).unwrap().status,"reconciled_baseline");
        assert_eq!(summary(&db).unwrap()["investors"][1]["dividends_received"],187_500);
        assert_eq!(summary(&db).unwrap()["contribution_total"],24_000_000);
    }

    #[test]
    fn historical_dividend_credits_tracked_rdn_without_inventing_broker_verification(){
        let mut db=fixture();
        let dividend=DividendInput{
            request_id:"history-dividend-jan-2026".into(),
            ticker:"BMRI".into(),date:"2026-01-14".into(),
            amount:240_000,note:String::new(),
        };
        let id=record_dividend(&mut db,&dividend).unwrap();
        assert_eq!(record_dividend(&mut db,&dividend).unwrap(),id);
        let preview=summary(&db).unwrap();
        assert_eq!(preview["cash"]["balance"],240_000);
        assert_eq!(preview["cash"]["status"],"dividend_ledger_only");
        assert_eq!(preview["dividend_cash_available"],240_000);
        assert_eq!(preview["investors"][0]["dividends_received"],40_000);
        assert_eq!(preview["investors"][1]["dividends_received"],150_000);
        assert_eq!(preview["investors"][2]["dividends_received"],30_000);
        assert_eq!(preview["investors"][3]["dividends_received"],20_000);
        // The later, actual RDN snapshot MUST NOT receive Jan dividends again.
        record_cash(&mut db,&CashInput{
            amount:125_000,as_of:"2026-11-01".into(),
            note:"Verified cash from broker".into(),
        }).unwrap();
        assert_eq!(cash(&db).unwrap().balance,Some(125_000));
        assert_eq!(cash(&db).unwrap().status,"reconciled_baseline");
        assert_eq!(available_dividend(&db).unwrap(),240_000);
        assert_eq!(summary(&db).unwrap()["investors"][1]["dividends_received"],150_000);
    }
    #[test]
    fn historical_dividends_stay_in_pool_but_verified_rdn_still_limits_reinvestment(){
        let mut db=fixture();
        record_dividend(&mut db,&DividendInput{
            request_id:"historical-dividend-001".into(),ticker:"BMRI".into(),
            date:"2026-01-14".into(),amount:240_000,note:String::new(),
        }).unwrap();
        record_cash(&mut db,&CashInput{
            amount:100_000,as_of:"2026-11-01".into(),note:String::new(),
        }).unwrap();
        record_dividend(&mut db,&DividendInput{
            request_id:"new-dividend-after-rdn".into(),ticker:"BMRI".into(),
            date:"2026-11-02".into(),amount:6_000,note:String::new(),
        }).unwrap();
        assert_eq!(available_dividend(&db).unwrap(),246_000);
        assert_eq!(cash(&db).unwrap().balance,Some(106_000));
        let too_large=ReinvestInput{
            request_id:"too-large-reinvest".into(),ticker:"BMRI".into(),
            date:"2026-11-03".into(),lots:2,price:3900,fee:2000,
            note:String::new(),included_in_opening:false,
        };
        assert!(reinvest(&mut db,&too_large).is_err());
        assert_eq!(cash(&db).unwrap().balance,Some(106_000));
        let small=ReinvestInput{
            request_id:"valid-small-reinvest".into(),ticker:"BMRI".into(),
            date:"2026-11-03".into(),lots:1,price:50,fee:0,
            note:String::new(),included_in_opening:false,
        };
        reinvest(&mut db,&small).unwrap();
        assert_eq!(cash(&db).unwrap().balance,Some(101_000));
        assert_eq!(available_dividend(&db).unwrap(),241_000);
        assert_eq!(positions(&db).unwrap()[0].lots,11);
        assert_eq!(summary(&db).unwrap()["investors"][1]["dividends_received"],153_750);
    }

    #[test]
    fn dividend_credits_rdn_and_funds_seven_lots_before_later_cash_reconciliation(){
        let mut db=fixture();
        let receipt=DividendInput{
            request_id:"historical-dividend-fund-7lots".into(),
            ticker:"BMRI".into(),date:"2026-01-14".into(),
            amount:2_897_741,note:String::new(),
        };
        record_dividend(&mut db,&receipt).unwrap();
        assert_eq!(cash(&db).unwrap().balance,Some(2_897_741));
        assert_eq!(cash(&db).unwrap().status,"dividend_ledger_only");
        let buy=ReinvestInput{
            request_id:"reinvest-7lots-oct2026".into(),ticker:"BMRI".into(),
            date:"2026-10-23".into(),lots:7,price:3_860,fee:4_088,
            note:String::new(),included_in_opening:false,
        };
        let id=reinvest(&mut db,&buy).unwrap();
        assert_eq!(reinvest(&mut db,&buy).unwrap(),id);
        let state=summary(&db).unwrap();
        assert_eq!(state["positions"][0]["lots"],17);
        assert_eq!(state["total_cost_basis"],7_027_338);
        assert_eq!(state["dividend_cash_available"],191_653);
        assert_eq!(state["cash"]["balance"],191_653);
        assert_eq!(state["cash"]["status"],"dividend_ledger_only");
        // A zero RDN snapshot in August would contradict the October
        // reinvestment and must not silently make cash negative.
        let impossible_snapshot=record_cash(&mut db,&CashInput{
            amount:0,as_of:"2026-08-01".into(),
            note:"Contradicts later purchase".into(),
        });
        assert!(impossible_snapshot.is_err());
        assert_eq!(cash(&db).unwrap().status,"dividend_ledger_only");
        let cash_total=191_653;
        // Snapshot recorded after October includes this reinvestment already.
        // The same dividends/purchase must not be replayed twice into RDN.
        record_cash(&mut db,&CashInput{
            amount:cash_total,as_of:"2026-11-01".into(),
            note:"Checked against broker cash".into(),
        }).unwrap();
        let reconciled=summary(&db).unwrap();
        assert_eq!(reconciled["cash"]["balance"],cash_total);
        assert_eq!(reconciled["cash"]["status"],"reconciled_baseline");
        assert_eq!(reconciled["positions"][0]["lots"],17);
        assert_eq!(reconciled["dividend_cash_available"],191_653);
    }

    #[test]
    fn later_dividends_cannot_finance_an_earlier_dated_reinvestment(){
        let mut db=fixture();
        record_dividend(&mut db,&DividendInput{
            request_id:"early-dividend-2026".into(),
            ticker:"BMRI".into(),date:"2026-01-14".into(),
            amount:500_000,note:String::new(),
        }).unwrap();
        record_dividend(&mut db,&DividendInput{
            request_id:"later-dividend-2026".into(),
            ticker:"BMRI".into(),date:"2026-11-02".into(),
            amount:2_500_000,note:String::new(),
        }).unwrap();
        let before=summary(&db).unwrap();
        assert_eq!(before["cash"]["balance"],3_000_000);
        let request=ReinvestInput{
            request_id:"too-early-for-later-div".into(),ticker:"BMRI".into(),
            date:"2026-10-23".into(),lots:7,price:3_860,fee:4_088,
            note:String::new(),included_in_opening:false,
        };
        assert!(reinvest(&mut db,&request).is_err());
        assert_eq!(summary(&db).unwrap()["positions"][0]["lots"],10);
        assert_eq!(cash(&db).unwrap().balance,Some(3_000_000));
        // The December 2025 opening lot snapshot also blocks duplicate old buys.
        let duplicate=ReinvestInput{
            request_id:"duplicate-old-stock-buy".into(),ticker:"BMRI".into(),
            date:"2025-12-28".into(),lots:1,price:5_000,fee:0,
            note:String::new(),included_in_opening:false,
        };
        assert!(reinvest(&mut db,&duplicate).is_err());
    }

    #[test]
    fn historical_reinvestment_included_in_67_lot_opening_debits_cash_only(){
        let mut db=fixture();
        db.execute(
            "UPDATE investment_opening_positions SET
             as_of='2026-11-18',shares=6700,
             average_buy_cents=469403,cost_basis=31450001
             WHERE ticker='BMRI' AND voided_at IS NULL",[]).unwrap();
        let dividend=DividendInput{
            request_id:"historical-dividend-before-opening".into(),
            ticker:"BMRI".into(),date:"2026-01-14".into(),
            amount:2_897_741,note:String::new(),
        };
        record_dividend(&mut db,&dividend).unwrap();
        let mut included=ReinvestInput{
            request_id:"historical-7-lot-in-67".into(),
            ticker:"BMRI".into(),date:"2026-10-23".into(),
            lots:7,price:3860,fee:4088,
            note:"Confirmed included in opening shares".into(),
            included_in_opening:false,
        };
        // The same purchase cannot be posted as new shares before the snapshot.
        assert!(reinvest(&mut db,&included).is_err());
        assert_eq!(positions(&db).unwrap()[0].lots,67);
        included.included_in_opening=true;
        let id=reinvest(&mut db,&included).unwrap();
        assert_eq!(id,reinvest(&mut db,&included).unwrap());
        let state=summary(&db).unwrap();
        assert_eq!(state["positions"][0]["lots"],67);
        let avg=state["positions"][0]["average_buy"].as_f64().unwrap();
        assert!((avg-(31_450_001f64/6_700f64)).abs()<0.00001);
        assert_eq!(state["total_cost_basis"],31_450_001);
        assert_eq!(state["cash"]["balance"],191_653);
        assert_eq!(state["cash"]["status"],"dividend_ledger_only");
        assert_eq!(state["dividend_cash_available"],191_653);
        assert_eq!(state["reinvestments"][0]["included_in_opening"],true);
        let link:i64=db.query_row(
            "SELECT opening_id FROM investment_pool_opening_inclusions
             WHERE reinvestment_id=?1",[id],|r|r.get(0)).unwrap();
        assert!(link>0);
        let mut conflicting=ReinvestInput{
            included_in_opening:false,..included
        };
        assert!(reinvest(&mut db,&conflicting).is_err()); // request_id reuse
        conflicting.request_id="false-older-reinvestment".into();
        assert!(reinvest(&mut db,&conflicting).is_err());
        // Later RDN snapshot already reflects the historic cash outflow.
        record_cash(&mut db,&CashInput{
            amount:191_653,as_of:"2026-11-18".into(),
            note:"Confirmed cash statement".into(),
        }).unwrap();
        assert_eq!(summary(&db).unwrap()["cash"]["balance"],191_653);
        assert_eq!(positions(&db).unwrap()[0].lots,67);
    }
    #[test]
    fn included_flag_is_not_allowed_on_future_additional_shares(){
        let mut db=fixture();
        record_dividend(&mut db,&DividendInput{
            request_id:"valid-pool-div-2026".into(),
            ticker:"BMRI".into(),date:"2026-01-14".into(),
            amount:200_000,note:String::new(),
        }).unwrap();
        let buy=ReinvestInput{
            request_id:"not-a-historical-inclusion".into(),
            ticker:"BMRI".into(),date:"2026-11-03".into(),
            lots:1,price:200,fee:0,note:String::new(),
            included_in_opening:true,
        };
        assert!(reinvest(&mut db,&buy).is_err());
        assert_eq!(positions(&db).unwrap()[0].lots,10);
        let valid=ReinvestInput{included_in_opening:false,..buy};
        assert!(reinvest(&mut db,&valid).is_ok());
        assert_eq!(positions(&db).unwrap()[0].lots,11);
    }

    #[test]
    fn cash_snapshot_can_be_corrected_after_dividends_and_reinvestments_with_audit(){
        let mut db=fixture();
        let dividend=DividendInput{
            request_id:"rdn-correction-dividend-2026".into(),ticker:"BMRI".into(),
            date:"2026-01-14".into(),amount:2_897_741,note:String::new(),
        };
        record_dividend(&mut db,&dividend).unwrap();
        let buy=ReinvestInput{
            request_id:"rdn-correction-reinvest-2026".into(),ticker:"BMRI".into(),
            date:"2026-10-23".into(),lots:7,price:3_860,fee:4_088,
            note:String::new(),included_in_opening:false,
        };
        reinvest(&mut db,&buy).unwrap();
        assert_eq!(cash(&db).unwrap().balance,Some(191_653));
        // Correct the initially recorded verified RDN amount after events.
        record_cash(&mut db,&CashInput{
            amount:210_000,as_of:"2026-11-18".into(),note:String::new(),
        }).unwrap();
        record_cash(&mut db,&CashInput{
            amount:191_653,as_of:"2026-11-18".into(),
            note:"Reconciled against brokerage statement".into(),
        }).unwrap();
        assert_eq!(cash(&db).unwrap().balance,Some(191_653));
        assert_eq!(summary(&db).unwrap()["cash_revisions"][0]["previous_amount"],210_000);
        assert_eq!(summary(&db).unwrap()["cash_revisions"][0]["corrected_amount"],191_653);
        let rows:i64=db.query_row(
            "SELECT COUNT(*) FROM investment_pool_cash_revisions",[],|r|r.get(0)).unwrap();
        assert_eq!(rows,1);
        // Duplicate update does not create another audit row.
        record_cash(&mut db,&CashInput{
            amount:191_653,as_of:"2026-11-18".into(),note:String::new(),
        }).unwrap();
        let rows:i64=db.query_row(
            "SELECT COUNT(*) FROM investment_pool_cash_revisions",[],|r|r.get(0)).unwrap();
        assert_eq!(rows,1);
        // Existing cash corrections cannot silently be overwritten with no reason.
        assert!(record_cash(&mut db,&CashInput{
            amount:180_000,as_of:"2026-11-18".into(),note:String::new(),
        }).is_err());
        assert_eq!(cash(&db).unwrap().balance,Some(191_653));
        assert_eq!(positions(&db).unwrap()[0].lots,17);
    }
    #[test]
    fn cash_reconciliation_rejects_intermediate_negative_rdn(){
        let mut db=fixture();
        record_dividend(&mut db,&DividendInput{
            request_id:"cash-intermediate-dividend-2026".into(),ticker:"BMRI".into(),
            date:"2026-11-02".into(),amount:50_000,note:String::new(),
        }).unwrap();
        reinvest(&mut db,&ReinvestInput{
            request_id:"cash-intermediate-buy-2026".into(),ticker:"BMRI".into(),
            date:"2026-11-03".into(),lots:1,price:300,fee:0,
            note:String::new(),included_in_opening:false,
        }).unwrap();
        // 0 RDN on Nov 2 would go negative after Nov 3 buy if dividends
        // on Nov 2 were already included in that as-of balance.
        assert!(record_cash(&mut db,&CashInput{
            amount:0,as_of:"2026-11-02".into(),note:"Incorrect statement".into(),
        }).is_err());
        assert_eq!(cash(&db).unwrap().status,"dividend_ledger_only");
        assert_eq!(summary(&db).unwrap()["cash_revisions"].as_array().unwrap().len(),0);
    }
    #[test]
    fn preserves_exact_ownership_weights_and_dividend_pennies(){
        let c=[investor(1,4_000_000),investor(2,15_000_000),
               investor(3,3_000_000),investor(4,2_000_000)];
        let dividend=allocate(2_400_000,&c).unwrap();
        assert_eq!(dividend,vec![(1,400_000),(2,1_500_000),(3,300_000),(4,200_000)]);
        assert_eq!(allocate(1,&c).unwrap().iter().map(|x|x.1).sum::<i64>(),1);
        assert_eq!(allocate(-241,&c).unwrap().iter().map(|x|x.1).sum::<i64>(),-241);
    }
}
