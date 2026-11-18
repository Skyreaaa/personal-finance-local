//! Internal pooled-investment accounting. Not an order router, client-asset
//! custodian, legal ownership record or verified statement from a broker.
use crate::{invalid,lock,setting,ApiError,ApiResult,AppState};
use axum::{extract::{Path,State},http::StatusCode,Json};
use chrono::{Local,NaiveDate,Utc};
use rusqlite::{params,Connection,OptionalExtension};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};

const MAX_IDR:i64=1_000_000_000_000;
const LOT_SIZE:i64=100;
// Internal display-only bucket for existing holdings with unknown investor split.
// This is NOT a participant and must never receive investor P/L or cash flows.
const UNATTRIBUTED_HOLDER:i64=-1;

pub fn initialize(db:&Connection)->rusqlite::Result<()>{
    db.execute_batch(r#"
    CREATE TABLE IF NOT EXISTS investment_participants(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      name TEXT NOT NULL COLLATE NOCASE UNIQUE,
      created_at TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS investment_assets(
      ticker TEXT PRIMARY KEY,
      exchange TEXT NOT NULL DEFAULT 'IDX',
      shares_per_lot INTEGER NOT NULL DEFAULT 100
        CHECK(shares_per_lot=100)
    );
    CREATE TABLE IF NOT EXISTS investment_cash_events(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      request_id TEXT NOT NULL UNIQUE,
      participant_id INTEGER NOT NULL REFERENCES investment_participants(id),
      direction TEXT NOT NULL CHECK(direction IN ('contribution','withdrawal')),
      amount INTEGER NOT NULL CHECK(amount>0),
      event_date TEXT NOT NULL,
      note TEXT NOT NULL DEFAULT '',
      recorded_at TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS investment_trades(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      request_id TEXT NOT NULL UNIQUE,
      ticker TEXT NOT NULL REFERENCES investment_assets(ticker),
      side TEXT NOT NULL CHECK(side IN ('buy','sell')),
      trade_date TEXT NOT NULL,
      price_per_share INTEGER NOT NULL CHECK(price_per_share>0),
      shares INTEGER NOT NULL CHECK(shares>0 AND shares%100=0),
      fee INTEGER NOT NULL CHECK(fee>=0),
      recorded_at TEXT NOT NULL,
      note TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS idx_investment_trades_date
      ON investment_trades(trade_date,id);
    CREATE TABLE IF NOT EXISTS investment_trade_allocations(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      trade_id INTEGER NOT NULL REFERENCES investment_trades(id),
      participant_id INTEGER NOT NULL REFERENCES investment_participants(id),
      shares INTEGER NOT NULL CHECK(shares>0 AND shares%100=0),
      allocated_fee INTEGER NOT NULL CHECK(allocated_fee>=0),
      released_basis INTEGER NOT NULL DEFAULT 0 CHECK(released_basis>=0),
      realized_pnl INTEGER NOT NULL DEFAULT 0,
      UNIQUE(trade_id,participant_id)
    );
    CREATE TABLE IF NOT EXISTS investment_quote_history(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      ticker TEXT NOT NULL REFERENCES investment_assets(ticker),
      price_per_share INTEGER NOT NULL CHECK(price_per_share>0),
      price_as_of TEXT NOT NULL,
      source TEXT NOT NULL CHECK(source='manual'),
      recorded_at TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_investment_quote_history_ticker
      ON investment_quote_history(ticker,id);
    CREATE TABLE IF NOT EXISTS investment_trade_reversals(
      trade_id INTEGER PRIMARY KEY REFERENCES investment_trades(id),
      reason TEXT NOT NULL,
      reversed_at TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS investment_cash_reversals(
      cash_event_id INTEGER PRIMARY KEY REFERENCES investment_cash_events(id),
      reason TEXT NOT NULL,
      reversed_at TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS investment_audit_events(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      event_type TEXT NOT NULL CHECK(event_type IN ('reverse_trade','reverse_cash')),
      target_id INTEGER NOT NULL,
      recorded_at TEXT NOT NULL,
      reason TEXT NOT NULL,
      original_snapshot TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS investment_quotes(
      ticker TEXT PRIMARY KEY REFERENCES investment_assets(ticker),
      price_per_share INTEGER NOT NULL CHECK(price_per_share>0),
      price_as_of TEXT NOT NULL,
      source TEXT NOT NULL DEFAULT 'manual' CHECK(source='manual'),
      recorded_at TEXT NOT NULL
    );
    -- Opening records represent previously owned holdings and remaining RDN/broker
    -- cash. They are NOT simulated trades, contributions, or personal expenses.
    CREATE TABLE IF NOT EXISTS investment_opening_positions(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      request_id TEXT NOT NULL UNIQUE,
      ticker TEXT NOT NULL REFERENCES investment_assets(ticker),
      as_of TEXT NOT NULL,
      shares INTEGER NOT NULL CHECK(shares>0 AND shares%100=0),
      average_buy_cents INTEGER NOT NULL CHECK(average_buy_cents>0),
      cost_basis INTEGER NOT NULL CHECK(cost_basis>0),
      note TEXT NOT NULL DEFAULT '',
      recorded_at TEXT NOT NULL,
      voided_at TEXT,
      void_reason TEXT
    );
    CREATE UNIQUE INDEX IF NOT EXISTS ix_investment_opening_active_ticker
      ON investment_opening_positions(ticker) WHERE voided_at IS NULL;
    CREATE TABLE IF NOT EXISTS investment_opening_allocations(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      opening_id INTEGER NOT NULL REFERENCES investment_opening_positions(id),
      participant_id INTEGER NOT NULL REFERENCES investment_participants(id),
      shares INTEGER NOT NULL CHECK(shares>0 AND shares%100=0),
      cost_basis INTEGER NOT NULL CHECK(cost_basis>=0),
      UNIQUE(opening_id,participant_id)
    );
    CREATE TABLE IF NOT EXISTS investment_opening_cash(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      request_id TEXT NOT NULL UNIQUE,
      participant_id INTEGER NOT NULL REFERENCES investment_participants(id),
      as_of TEXT NOT NULL,
      amount INTEGER NOT NULL CHECK(amount>=0),
      note TEXT NOT NULL DEFAULT '',
      recorded_at TEXT NOT NULL,
      voided_at TEXT,
      void_reason TEXT
    );
    CREATE UNIQUE INDEX IF NOT EXISTS ix_investment_opening_active_cash
      ON investment_opening_cash(participant_id) WHERE voided_at IS NULL;
    CREATE TABLE IF NOT EXISTS investment_opening_audit(
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      event_type TEXT NOT NULL CHECK(event_type IN ('reverse_opening_position','reverse_opening_cash')),
      target_id INTEGER NOT NULL,
      recorded_at TEXT NOT NULL,
      reason TEXT NOT NULL,
      original_snapshot TEXT NOT NULL
    );
    "#)
}
pub(crate) fn personal_account(db:&Connection)->ApiResult<()>{
    if setting(db,"data_mode")?.as_deref()!=Some("personal"){
        return Err(ApiError(StatusCode::CONFLICT,
            "Investment ledger is only available in personal mode.".into()))
    }
    let exists:Option<i64>=db.query_row("SELECT id FROM investment_accounts WHERE id=1",
        [],|r|r.get(0)).optional()?;
    if exists.is_none(){return Err(ApiError(StatusCode::CONFLICT,
        "Save the brokerage selection before recording simulated investments.".into()))}
    Ok(())
}
fn valid_date(input:&str)->ApiResult<String>{
    let date=NaiveDate::parse_from_str(input,"%Y-%m-%d")
        .map_err(|_|invalid("Use a valid date in YYYY-MM-DD format"))?;
    if date.to_string()!=input || date>Local::now().date_naive(){
        return Err(invalid("Date must be valid and cannot be in the future"))
    }
    Ok(input.into())
}
fn valid_request_id(id:&str)->ApiResult<()>{
    if id.len()<8||id.len()>128||
        !id.chars().all(|c|c.is_ascii_alphanumeric()||c=='-'||c=='_'){
        return Err(invalid("Invalid request id"))
    }
    Ok(())
}
fn valid_note(note:&str)->ApiResult<String>{
    let note=note.trim();
    if note.chars().count()>200||note.chars().any(char::is_control){
        return Err(invalid("Note must be at most 200 characters"))
    }
    Ok(note.to_owned())
}
fn valid_ticker(raw:&str)->ApiResult<String>{
    let ticker=raw.trim().to_ascii_uppercase();
    if ticker.len()<2||ticker.len()>8||
        !ticker.chars().all(|c|c.is_ascii_uppercase()||c.is_ascii_digit()){
        return Err(invalid("Use an Indonesian stock ticker (2–8 letters/numbers)"))
    }
    Ok(ticker)
}
fn mul(a:i64,b:i64)->ApiResult<i64>{
    a.checked_mul(b).ok_or_else(||invalid("Total investment amount exceeds the supported limit"))
}
fn round_fraction(value:i64,part:i64,total:i64)->ApiResult<i64>{
    if value<0||part<0||total<=0||part>total{return Err(invalid("Invalid proportional allocation"))}
    let result=(i128::from(value)*i128::from(part)+i128::from(total/2))/i128::from(total);
    i64::try_from(result).map_err(|_|invalid("Allocated amount exceeds range"))
}
#[derive(Serialize,Clone)]
pub struct Participant {id:i64,name:String}
#[derive(Serialize,Clone)]
pub struct Holding {
    participant_id:i64,participant:String,ticker:String,shares:i64,lots:i64,
    cost_basis:i64,average_price:f64,realized_pnl:i64,
    quote:Option<i64>,quote_date:Option<String>,quote_source:Option<String>,market_value:Option<i64>,
    unrealized_pnl:Option<i64>,
}
#[derive(Serialize,Clone)]
pub struct ParticipantSummary {
    id:i64,name:String,cash_balance:i64,
    remaining_cost_basis:i64,realized_pnl:i64,
    market_value:Option<i64>,unrealized_pnl:Option<i64>,
    total_equity:Option<i64>,
}
#[derive(Serialize)]
pub struct Overview {
    mode:&'static str,disclaimer:&'static str,
    participants:Vec<ParticipantSummary>,
    holdings:Vec<Holding>,
    cash_total:i64,cost_basis_total:i64,
    market_value:Option<i64>,unrealized_pnl:Option<i64>,
    realized_pnl:i64,equity_total:Option<i64>,
    unpriced_tickers:Vec<String>,trade_count:usize,
}
#[derive(Default,Clone)]
struct Slot{shares:i64,basis:i64,realized:i64}
struct Accounting {
    participants:Vec<Participant>,
    cash:BTreeMap<i64,i64>,
    holdings:BTreeMap<(i64,String),Slot>,
    quotes:BTreeMap<String,(i64,String,String)>,
    trade_count:usize,
}
fn accounting(db:&Connection)->ApiResult<Accounting>{
    let participants={
        let mut stmt=db.prepare("SELECT id,name FROM investment_participants ORDER BY id")?;
        let participants=stmt.query_map([],|r|Ok(Participant{id:r.get(0)?,name:r.get(1)?}))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        participants
    };
    let mut cash:BTreeMap<i64,i64>=participants.iter().map(|p|(p.id,0)).collect();
    {
        let mut stmt=db.prepare(
            "SELECT participant_id,amount FROM investment_opening_cash
             WHERE voided_at IS NULL ORDER BY id")?;
        let rows=stmt.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?;
        for row in rows {
            let(pid,amount)=row?;
            let entry=cash.get_mut(&pid).ok_or_else(||invalid("Opening cash has unknown investor"))?;
            *entry=entry.checked_add(amount).ok_or_else(||invalid("Opening cash overflow"))?;
        }
    }
    {
        let mut stmt=db.prepare(
            "SELECT participant_id,direction,amount FROM investment_cash_events c
             WHERE NOT EXISTS(SELECT 1 FROM investment_cash_reversals r WHERE r.cash_event_id=c.id)
             ORDER BY event_date,id")?;
        let rows=stmt.query_map([],|r|
            Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?)))?;
        for row in rows {
            let(pid,dir,amount)=row?;
            let entry=cash.get_mut(&pid).ok_or_else(||invalid("Cash record has unknown investor"))?;
            *entry=if dir=="contribution"{
                entry.checked_add(amount)
            }else{entry.checked_sub(amount)}
              .ok_or_else(||invalid("Cash ledger overflow"))?;
        }
    }
    let mut holdings:BTreeMap<(i64,String),Slot>=BTreeMap::new();
    {
        let mut stmt=db.prepare(
            "SELECT a.participant_id,p.ticker,a.shares,a.cost_basis
             FROM investment_opening_positions p
             JOIN investment_opening_allocations a ON a.opening_id=p.id
             WHERE p.voided_at IS NULL ORDER BY p.as_of,p.id,a.id")?;
        let rows=stmt.query_map([],|r|Ok((
            r.get::<_,i64>(0)?,r.get::<_,String>(1)?,
            r.get::<_,i64>(2)?,r.get::<_,i64>(3)?)))?;
        for row in rows{
            let(pid,ticker,shares,basis)=row?;
            if !cash.contains_key(&pid){return Err(invalid("Opening position references unknown investor"))}
            let slot=holdings.entry((pid,ticker)).or_default();
            slot.shares=slot.shares.checked_add(shares).ok_or_else(||invalid("Opening share overflow"))?;
            slot.basis=slot.basis.checked_add(basis).ok_or_else(||invalid("Opening basis overflow"))?;
        }
    }
    // Existing pooled positions can be recorded from brokerage totals even
    // when historical per-investor lot ownership is not known.
    // Keep them separate from real investor holdings until reconciled.
    {
        let mut stmt=db.prepare(
            "SELECT p.ticker,p.shares,p.cost_basis
             FROM investment_opening_positions p
             WHERE p.voided_at IS NULL AND NOT EXISTS(
               SELECT 1 FROM investment_opening_allocations a WHERE a.opening_id=p.id
             ) ORDER BY p.as_of,p.id")?;
        let rows=stmt.query_map([],|r|Ok((
            r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?
        )))?;
        for row in rows{
            let(ticker,shares,basis)=row?;
            let slot=holdings.entry((UNATTRIBUTED_HOLDER,ticker)).or_default();
            slot.shares=slot.shares.checked_add(shares)
                .ok_or_else(||invalid("Unallocated opening shares overflow"))?;
            slot.basis=slot.basis.checked_add(basis)
                .ok_or_else(||invalid("Unallocated opening basis overflow"))?;
        }
    }
    let mut quote_map:BTreeMap<String,(i64,String,String)>=BTreeMap::new();
    {
        let mut stmt=db.prepare("SELECT ticker,price_per_share,price_as_of FROM investment_quotes")?;
        let rows=stmt.query_map([],|r|Ok(
            (r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?)))?;
        for row in rows{let(t,p,d)=row?;quote_map.insert(t,(p,d,"manual".into()));}
        for quote in crate::investment_market::stored_quotes(db)?{
            if quote_map.get(&quote.ticker).is_none_or(|(_,date,_)| date < &quote.date){
                quote_map.insert(quote.ticker,(quote.close,quote.date,"api_co_id".into()));
            }
        }
    }
    let mut trade_count=0usize;
    {
        let mut stmt=db.prepare(
            "SELECT t.id,t.ticker,t.side,t.price_per_share,a.participant_id,a.shares,\
                    a.allocated_fee,a.released_basis,a.realized_pnl \
             FROM investment_trades t JOIN investment_trade_allocations a ON a.trade_id=t.id \
             WHERE NOT EXISTS(SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)
             ORDER BY t.trade_date,t.id,a.id")?;
        let rows=stmt.query_map([],|r|Ok((
            r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,i64>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?,
            r.get::<_,i64>(6)?,r.get::<_,i64>(7)?,r.get::<_,i64>(8)?)))?;
        let mut last_id=None;
        for row in rows {
            let(id,ticker,side,price,pid,shares,fee,released,realized)=row?;
            if last_id!=Some(id){trade_count+=1;last_id=Some(id)}
            let gross=mul(price,shares)?;
            let slot=holdings.entry((pid,ticker)).or_default();
            let entry=cash.get_mut(&pid).ok_or_else(||invalid("Trade allocation has unknown investor"))?;
            if side=="buy"{
                slot.shares=slot.shares.checked_add(shares).ok_or_else(||invalid("Share overflow"))?;
                slot.basis=slot.basis.checked_add(gross).and_then(|v|v.checked_add(fee))
                    .ok_or_else(||invalid("Cost-basis overflow"))?;
                *entry=entry.checked_sub(gross).and_then(|v|v.checked_sub(fee))
                    .ok_or_else(||invalid("Cash overflow"))?;
            }else{
                if slot.shares<shares||slot.basis<released{
                    return Err(invalid("Recorded sale is inconsistent with ownership"))
                }
                slot.shares-=shares;
                slot.basis-=released;
                slot.realized=slot.realized.checked_add(realized).ok_or_else(||invalid("P/L overflow"))?;
                *entry=entry.checked_add(gross).and_then(|v|v.checked_sub(fee))
                    .ok_or_else(||invalid("Cash overflow"))?;
            }
        }
    }
    Ok(Accounting{participants,cash,holdings,quotes:quote_map,trade_count})
}

pub(crate) fn held_symbols(db:&Connection)->ApiResult<Vec<String>>{
    Ok(overview(db)?.holdings.into_iter()
        .map(|holding|holding.ticker)
        .collect::<BTreeSet<_>>().into_iter().collect())
}
fn overview(db:&Connection)->ApiResult<Overview>{
    let state=accounting(db)?;
    let mut rows=Vec::new();
    let mut summaries=Vec::new();
    let mut total_cash=0i64;
    let mut total_basis=0i64;
    let mut total_realized=0i64;
    let mut total_market=0i64;
    let mut any_unpriced=BTreeSet::<String>::new();
    for participant in &state.participants{
        let pid=participant.id;
        let cash=*state.cash.get(&pid).unwrap_or(&0);
        total_cash=total_cash.checked_add(cash).ok_or_else(||invalid("Cash total overflow"))?;
        let mut personal_basis=0i64;
        let mut personal_realized=0i64;
        let mut personal_market=0i64;
        let mut missing=false;
        for ((holder,ticker),slot) in &state.holdings{
            if *holder!=pid{continue}
            personal_realized=personal_realized.checked_add(slot.realized).ok_or_else(||invalid("Profit overflow"))?;
            if slot.shares==0{continue}
            let quoted=state.quotes.get(ticker);
            let market=if let Some((price,_,_))=quoted{
                Some(mul(slot.shares,*price)?)
            }else{missing=true;any_unpriced.insert(ticker.clone());None};
            let pnl=market.map(|v|v-slot.basis);
            personal_market=personal_market.checked_add(market.unwrap_or(0))
                .ok_or_else(||invalid("Market value overflow"))?;
            personal_basis=personal_basis.checked_add(slot.basis).ok_or_else(||invalid("Basis overflow"))?;
            rows.push(Holding{
                participant_id:pid,participant:participant.name.clone(),
                ticker:ticker.clone(),shares:slot.shares,lots:slot.shares/LOT_SIZE,
                cost_basis:slot.basis,average_price:slot.basis as f64/slot.shares as f64,
                realized_pnl:slot.realized,
                quote:quoted.map(|(v,_,_)|*v),
                quote_date:quoted.map(|(_,d,_)|d.clone()),
                quote_source:quoted.map(|(_,_,source)|source.clone()),
                market_value:market,unrealized_pnl:pnl
            });
        }
        total_basis=total_basis.checked_add(personal_basis).ok_or_else(||invalid("Basis total overflow"))?;
        total_realized=total_realized.checked_add(personal_realized).ok_or_else(||invalid("Realized total overflow"))?;
        total_market=total_market.checked_add(personal_market).ok_or_else(||invalid("Market total overflow"))?;
        summaries.push(ParticipantSummary{
            id:pid,name:participant.name.clone(),cash_balance:cash,
            remaining_cost_basis:personal_basis,realized_pnl:personal_realized,
            market_value:if missing{None}else{Some(personal_market)},
            unrealized_pnl:if missing{None}else{Some(personal_market-personal_basis)},
            total_equity:if missing{None}else{cash.checked_add(personal_market)},
        });
    }
    // Include unattributed stocks in the pooled NAV, while deliberately NOT
    // assigning shares, cost basis or profits to any named investor.
    for ((holder,ticker),slot) in &state.holdings{
        if *holder!=UNATTRIBUTED_HOLDER || slot.shares==0{continue}
        let quoted=state.quotes.get(ticker);
        let market=if let Some((price,_,_))=quoted{
            Some(mul(slot.shares,*price)?)
        }else{any_unpriced.insert(ticker.clone());None};
        total_basis=total_basis.checked_add(slot.basis)
            .ok_or_else(||invalid("Unallocated basis total overflow"))?;
        total_market=total_market.checked_add(market.unwrap_or(0))
            .ok_or_else(||invalid("Unallocated market total overflow"))?;
        rows.push(Holding{
            participant_id:UNATTRIBUTED_HOLDER,
            participant:"Unallocated opening (investor split unknown)".into(),
            ticker:ticker.clone(),shares:slot.shares,lots:slot.shares/LOT_SIZE,
            cost_basis:slot.basis,average_price:slot.basis as f64/slot.shares as f64,
            realized_pnl:0,
            quote:quoted.map(|(v,_,_)|*v),
            quote_date:quoted.map(|(_,d,_)|d.clone()),
            quote_source:quoted.map(|(_,_,source)|source.clone()),
            market_value:market,unrealized_pnl:market.map(|v|v-slot.basis),
        });
    }
    let fully_priced=any_unpriced.is_empty();
    Ok(Overview{
        mode:"manual_internal_recordkeeping",
        disclaimer:"Manual internal allocations, not official ownership, broker statements, or live market data. No funds or trades are executed by Pennyglide.",
        participants:summaries,holdings:rows,
        cash_total:total_cash,cost_basis_total:total_basis,
        market_value:if fully_priced{Some(total_market)}else{None},
        unrealized_pnl:if fully_priced{Some(total_market-total_basis)}else{None},
        realized_pnl:total_realized,
        equity_total:if fully_priced{total_cash.checked_add(total_market)}else{None},
        unpriced_tickers:any_unpriced.into_iter().collect(),
        trade_count:state.trade_count,
    })
}
#[derive(Serialize)]
pub struct CashRow {
    id:i64,participant_id:i64,participant:String,direction:String,amount:i64,
    date:String,note:String,
}
fn cash_rows(db:&Connection)->ApiResult<Vec<CashRow>>{
    let mut stmt=db.prepare(
        "SELECT e.id,e.participant_id,p.name,e.direction,e.amount,e.event_date,e.note \
         FROM investment_cash_events e JOIN investment_participants p ON p.id=e.participant_id \
         WHERE NOT EXISTS(SELECT 1 FROM investment_cash_reversals r WHERE r.cash_event_id=e.id)
         ORDER BY e.event_date DESC,e.id DESC")?;
    let rows=stmt.query_map([],|r|Ok(CashRow{
        id:r.get(0)?,participant_id:r.get(1)?,participant:r.get(2)?,
        direction:r.get(3)?,amount:r.get(4)?,date:r.get(5)?,note:r.get(6)?,
    }))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
#[derive(Serialize)]
pub struct AllocationRow {
    participant_id:i64,participant:String,lots:i64,fee:i64,
    released_basis:i64,realized_pnl:i64,
}
#[derive(Serialize)]
pub struct TradeRow{
    id:i64,date:String,ticker:String,side:String,lots:i64,
    price:i64,fee:i64,note:String,
    allocations:Vec<AllocationRow>
}
fn trade_rows(db:&Connection)->ApiResult<Vec<TradeRow>>{
    let mut stmt=db.prepare(
        "SELECT id,trade_date,ticker,side,shares,price_per_share,fee,note \
         FROM investment_trades t WHERE NOT EXISTS
         (SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)
         ORDER BY trade_date DESC,id DESC")?;
    let rows=stmt.query_map([],|r|Ok((
        r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
        r.get::<_,String>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?,
        r.get::<_,i64>(6)?,r.get::<_,String>(7)?
    )))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut result=Vec::with_capacity(rows.len());
    let mut allocations=db.prepare(
        "SELECT a.participant_id,p.name,a.shares,a.allocated_fee,a.released_basis,a.realized_pnl \
         FROM investment_trade_allocations a JOIN investment_participants p ON p.id=a.participant_id \
         WHERE a.trade_id=?1 ORDER BY a.id")?;
    for (id,date,ticker,side,shares,price,fee,note) in rows{
        let allocations=allocations.query_map([id],|r|Ok(AllocationRow{
            participant_id:r.get(0)?,participant:r.get(1)?,
            lots:r.get::<_,i64>(2)?/LOT_SIZE,fee:r.get(3)?,
            released_basis:r.get(4)?,realized_pnl:r.get(5)?,
        }))?.collect::<rusqlite::Result<Vec<_>>>()?;
        result.push(TradeRow{id,date,ticker,side,lots:shares/LOT_SIZE,price,fee,note,allocations});
    }
    Ok(result)
}

#[derive(Serialize)]
pub struct AuditEntry {
    id:i64,
    event_type:String,
    target_id:i64,
    recorded_at:String,
    reason:String,
}
fn audit_rows(db:&Connection)->ApiResult<Vec<AuditEntry>> {
    let mut stmt=db.prepare(
        "SELECT id,event_type,target_id,recorded_at,reason
         FROM investment_audit_events ORDER BY id DESC")?;
    let rows=stmt.query_map([],|r|Ok(AuditEntry{
        id:r.get(0)?,event_type:r.get(1)?,target_id:r.get(2)?,
        recorded_at:r.get(3)?,reason:r.get(4)?,
    }))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
#[derive(Deserialize)]
pub struct ReverseInput {reason:String}
fn valid_reverse_reason(raw:&str)->ApiResult<String>{
    let reason=raw.trim();
    if reason.chars().count()<8 || reason.chars().count()>240 ||
       reason.chars().any(char::is_control) {
        return Err(invalid("Correction reason must have 8–240 readable characters"))
    }
    Ok(reason.into())
}
/// Correct only the most recent posted trade. Original trade/allocation rows
/// remain immutable. The visible active ledger is recomputed from non-reversed rows.
fn reverse_last_trade(db:&mut Connection,id:i64,reason:&str)->ApiResult<()>{
    personal_account(db)?;
    let reason=valid_reverse_reason(reason)?;
    let latest:Option<i64>=db.query_row(
        "SELECT t.id FROM investment_trades t
         WHERE NOT EXISTS(SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)
         ORDER BY t.trade_date DESC,t.id DESC LIMIT 1",
        [],|r|r.get(0)).optional()?;
    if latest!=Some(id){
        return Err(ApiError(StatusCode::CONFLICT,
            "Only the latest active trade can be reversed. Reverse later trades first.".into()))
    }
    let original=trade_rows(db)?.into_iter().find(|trade|trade.id==id)
        .ok_or_else(||invalid("Trade not found"))?;
    let snapshot=serde_json::to_string(&original)
        .map_err(|_|invalid("Could not snapshot trade before correction"))?;
    let tx=db.transaction()?;
    let at=Utc::now().to_rfc3339();
    tx.execute(
        "INSERT INTO investment_trade_reversals(trade_id,reason,reversed_at) VALUES(?1,?2,?3)",
        params![id,reason,at])?;
    tx.execute(
        "INSERT INTO investment_audit_events(event_type,target_id,recorded_at,reason,original_snapshot)
         VALUES('reverse_trade',?1,?2,?3,?4)",
        params![id,at,reason,snapshot])?;
    let recalculated=accounting(&tx)?;
    if recalculated.cash.values().any(|v|*v<0){
        return Err(ApiError(StatusCode::CONFLICT,
            "Reversing this trade would leave negative investor cash. Correct later cash events first.".into()))
    }
    tx.commit()?;
    Ok(())
}
pub async fn reverse_trade(State(s):State<AppState>,Path(id):Path<i64>,
    Json(input):Json<ReverseInput>)->ApiResult<Json<Value>>{
    let mut db=lock(&s)?;
    reverse_last_trade(&mut db,id,&input.reason)?;
    Ok(Json(json!({"ok":true,"reversed_trade_id":id,
        "message":"Original trade preserved in the audit history; re-enter the corrected trade."})))
}
fn reverse_last_cash(db:&mut Connection,id:i64,reason:&str)->ApiResult<()>{
    personal_account(db)?;
    let reason=valid_reverse_reason(reason)?;
    let latest:Option<i64>=db.query_row(
        "SELECT c.id FROM investment_cash_events c
         WHERE NOT EXISTS(SELECT 1 FROM investment_cash_reversals r WHERE r.cash_event_id=c.id)
         ORDER BY c.id DESC LIMIT 1",
        [],|r|r.get(0)).optional()?;
    if latest!=Some(id){
        return Err(ApiError(StatusCode::CONFLICT,
            "Only the latest active cash movement can be reversed. Reverse later cash records first.".into()))
    }
    let original=cash_rows(db)?.into_iter().find(|event|event.id==id)
        .ok_or_else(||invalid("Cash movement not found"))?;
    let snapshot=serde_json::to_string(&original)
        .map_err(|_|invalid("Could not snapshot cash movement before correction"))?;
    let tx=db.transaction()?;
    let at=Utc::now().to_rfc3339();
    tx.execute(
        "INSERT INTO investment_cash_reversals(cash_event_id,reason,reversed_at)
         VALUES(?1,?2,?3)",params![id,reason,at])?;
    tx.execute(
        "INSERT INTO investment_audit_events(event_type,target_id,recorded_at,reason,original_snapshot)
         VALUES('reverse_cash',?1,?2,?3,?4)",
        params![id,at,reason,snapshot])?;
    let recalculated=accounting(&tx)?;
    if recalculated.cash.values().any(|v|*v<0){
        return Err(ApiError(StatusCode::CONFLICT,
            "Reversing this cash movement would leave insufficient participant virtual cash.".into()))
    }
    tx.commit()?;
    Ok(())
}
pub async fn reverse_cash(State(s):State<AppState>,Path(id):Path<i64>,
    Json(input):Json<ReverseInput>)->ApiResult<Json<Value>>{
    let mut db=lock(&s)?;
    reverse_last_cash(&mut db,id,&input.reason)?;
    Ok(Json(json!({"ok":true,"reversed_cash_event_id":id,
        "message":"Original cash movement preserved in audit; enter a corrected record."})))
}
pub async fn get_ledger(State(s):State<AppState>)->ApiResult<Json<Value>>{
    let db=lock(&s)?;
    personal_account(&db)?;
    Ok(Json(json!({
        "overview":overview(&db)?,
        "cash_events":cash_rows(&db)?,
        "trades":trade_rows(&db)?,
        "opening_positions":opening_position_rows(&db)?,
        "opening_cash":opening_cash_rows(&db)?,
        "opening_audit_events":opening_audit_rows(&db)?,
        "audit_events":audit_rows(&db)?,
    })))
}

#[derive(Serialize,Clone)]
pub struct OpeningAllocationRow{
    participant_id:i64,participant:String,lots:i64,cost_basis:i64,
}
#[derive(Serialize,Clone)]
pub struct OpeningPositionRow{
    id:i64,ticker:String,date:String,lots:i64,
    average_buy:f64,cost_basis:i64,note:String,
    allocations:Vec<OpeningAllocationRow>,
}
#[derive(Serialize,Clone)]
pub struct OpeningCashRow{
    id:i64,participant_id:i64,participant:String,date:String,amount:i64,note:String,
}
#[derive(Serialize)]
pub struct OpeningAuditRow{
    id:i64,event_type:String,target_id:i64,recorded_at:String,reason:String,
}
fn opening_position_rows(db:&Connection)->ApiResult<Vec<OpeningPositionRow>>{
    let mut stmt=db.prepare(
        "SELECT id,ticker,as_of,shares,average_buy_cents,cost_basis,note
         FROM investment_opening_positions WHERE voided_at IS NULL ORDER BY as_of DESC,id DESC")?;
    let openings=stmt.query_map([],|r|Ok((
        r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
        r.get::<_,i64>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?,
        r.get::<_,String>(6)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut allocated=db.prepare(
        "SELECT a.participant_id,p.name,a.shares,a.cost_basis
         FROM investment_opening_allocations a
         JOIN investment_participants p ON p.id=a.participant_id
         WHERE a.opening_id=?1 ORDER BY a.id")?;
    let mut result=Vec::new();
    for(id,ticker,date,shares,average_cents,basis,note)in openings{
        let allocations=allocated.query_map([id],|r|Ok(OpeningAllocationRow{
            participant_id:r.get(0)?,participant:r.get(1)?,
            lots:r.get::<_,i64>(2)?/LOT_SIZE,cost_basis:r.get(3)?,
        }))?.collect::<rusqlite::Result<Vec<_>>>()?;
        result.push(OpeningPositionRow{
            id,ticker,date,lots:shares/LOT_SIZE,
            average_buy:average_cents as f64/100.0,
            cost_basis:basis,note,allocations,
        });
    }
    Ok(result)
}
fn opening_cash_rows(db:&Connection)->ApiResult<Vec<OpeningCashRow>>{
    let mut stmt=db.prepare(
        "SELECT o.id,o.participant_id,p.name,o.as_of,o.amount,o.note
         FROM investment_opening_cash o
         JOIN investment_participants p ON p.id=o.participant_id
         WHERE o.voided_at IS NULL ORDER BY o.as_of DESC,o.id DESC")?;
    let rows=stmt.query_map([],|r|Ok(OpeningCashRow{
        id:r.get(0)?,participant_id:r.get(1)?,participant:r.get(2)?,
        date:r.get(3)?,amount:r.get(4)?,note:r.get(5)?,
    }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
fn opening_audit_rows(db:&Connection)->ApiResult<Vec<OpeningAuditRow>>{
    let mut stmt=db.prepare(
        "SELECT id,event_type,target_id,recorded_at,reason
         FROM investment_opening_audit ORDER BY id DESC")?;
    let rows=stmt.query_map([],|r|Ok(OpeningAuditRow{
        id:r.get(0)?,event_type:r.get(1)?,target_id:r.get(2)?,
        recorded_at:r.get(3)?,reason:r.get(4)?,
    }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
// Parse up to two decimal places in IDR/share without floating-point money.
// e.g., "4321.25" => 432125 cents, then round total basis once to whole IDR.
fn average_buy_cents(raw:&str)->ApiResult<i64>{
    let value=raw.trim();
    let (whole,fraction)=value.split_once('.').unwrap_or((value,""));
    if whole.is_empty() || !whole.bytes().all(|b|b.is_ascii_digit())
        || fraction.len()>2 || !fraction.bytes().all(|b|b.is_ascii_digit()){
        return Err(invalid("Average buy must be a positive IDR price with up to 2 decimals"))
    }
    let whole=whole.parse::<i64>().map_err(|_|invalid("Average buy exceeds numeric range"))?;
    let decimal=match fraction.len(){
        0=>0,
        1=>fraction.parse::<i64>().unwrap_or(0)*10,
        2=>fraction.parse::<i64>().unwrap_or(0),
        _=>return Err(invalid("Use up to two decimals")),
    };
    let cents=whole.checked_mul(100).and_then(|n|n.checked_add(decimal))
        .ok_or_else(||invalid("Average buy exceeds numeric range"))?;
    if cents<=0 || cents>MAX_IDR*100 {
        return Err(invalid("Average buy must be greater than zero and within the supported range"))
    }
    Ok(cents)
}
#[derive(Deserialize)]
pub struct OpeningPositionInput{
    request_id:String,ticker:String,date:String,lots:i64,
    average_buy:String,
    #[serde(default)]allocations:Vec<AllocationInput>,
    #[serde(default)]note:String,
}
fn record_opening_position(db:&mut Connection,input:&OpeningPositionInput)->ApiResult<i64>{
    personal_account(db)?;valid_request_id(&input.request_id)?;
    let ticker=valid_ticker(&input.ticker)?;
    let date=valid_date(&input.date)?;
    let note=valid_note(&input.note)?;
    let avg=average_buy_cents(&input.average_buy)?;
    if !(1..=100_000).contains(&input.lots){
        return Err(invalid("Opening lots must be between 1 and 100000"))
    }
    let shares=mul(input.lots,LOT_SIZE)?;
    let basis128=(i128::from(shares)*i128::from(avg)+50)/100;
    let basis=i64::try_from(basis128).map_err(|_|invalid("Opening cost basis exceeds range"))?;
    if basis<=0||basis>MAX_IDR{return Err(invalid("Opening cost basis exceeds the supported limit"))}
    if input.allocations.len()>100{
        return Err(invalid("Opening position can have at most 100 investor allocations"))
    }
    // Empty allocations are intentional: only pooled lots and pooled
    // average buy survived, so do not invent per-person historical lots.
    let mut unique=BTreeSet::new();
    let mut allocated_lots=0i64;
    for row in &input.allocations{
        if row.lots<=0||!unique.insert(row.participant_id){
            return Err(invalid("Each investor may have one positive opening lot allocation"))
        }
        allocated_lots=allocated_lots.checked_add(row.lots)
            .ok_or_else(||invalid("Opening allocation overflow"))?;
        let exists:Option<i64>=db.query_row(
            "SELECT id FROM investment_participants WHERE id=?1",[row.participant_id],
            |r|r.get(0)).optional()?;
        if exists.is_none(){return Err(invalid("Unknown opening-position investor"))}
    }
    if !input.allocations.is_empty() && allocated_lots!=input.lots{
        return Err(invalid("If supplied, opening allocations must equal total brokerage lots exactly"))
    }
    // A repeated request is idempotent only when its full snapshot matches.
    let existing:Option<(i64,String,String,i64,i64,String)>=db.query_row(
        "SELECT id,ticker,as_of,shares,average_buy_cents,note
         FROM investment_opening_positions WHERE request_id=?1",
        [&input.request_id],|r|Ok((
            r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?;
    if let Some((id,previous_ticker,previous_date,previous_shares,previous_avg,previous_note))=existing{
        let revoked:Option<String>=db.query_row(
            "SELECT voided_at FROM investment_opening_positions WHERE id=?1",[id],|r|r.get(0))?;
        if revoked.is_some(){return Err(ApiError(StatusCode::CONFLICT,
            "Opening request ID belongs to a reversed snapshot; create a new record.".into()))}
        let mut stmt=db.prepare(
            "SELECT participant_id,shares FROM investment_opening_allocations WHERE opening_id=?1")?;
        let previous=stmt.query_map([id],|r|Ok(
            (r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<_,_>>>()?;
        let requested=input.allocations.iter()
            .map(|a|(a.participant_id,a.lots*LOT_SIZE)).collect::<BTreeMap<_,_>>();
        if previous_ticker==ticker && previous_date==date &&
            previous_shares==shares && previous_avg==avg && previous_note==note &&
            previous==requested{return Ok(id)}
        return Err(ApiError(StatusCode::CONFLICT,
            "Request ID already used for different opening-position data.".into()))
    }
    let has_open:Option<i64>=db.query_row(
        "SELECT id FROM investment_opening_positions WHERE ticker=?1 AND voided_at IS NULL",
        [&ticker],|r|r.get(0)).optional()?;
    if has_open.is_some(){return Err(ApiError(StatusCode::CONFLICT,
        "This ticker already has an active opening position. Correct it before re-entering.".into()))}
    // Do not double count stock that is already in the active transaction ledger.
    let has_trade:Option<i64>=db.query_row(
        "SELECT t.id FROM investment_trades t WHERE t.ticker=?1
         AND NOT EXISTS(SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)
         LIMIT 1",[&ticker],|r|r.get(0)).optional()?;
    if has_trade.is_some(){return Err(ApiError(StatusCode::CONFLICT,
        "This ticker already has recorded trades. Reverse dependent trades before setting an opening position.".into()))}
    let mut used=0i64;
    let mut rows=Vec::new();
    for(index,entry)in input.allocations.iter().enumerate(){
        let quantity=mul(entry.lots,LOT_SIZE)?;
        let allocated=if index+1==input.allocations.len(){basis-used}else{
            let part=round_fraction(basis,quantity,shares)?;
            used=used.checked_add(part).ok_or_else(||invalid("Opening allocation basis overflow"))?;
            if used>basis{return Err(invalid("Opening basis allocation exceeded total"))}
            part
        };
        rows.push((entry.participant_id,quantity,allocated));
    }
    let tx=db.transaction()?;
    tx.execute("INSERT OR IGNORE INTO investment_assets(ticker,exchange,shares_per_lot)
               VALUES(?1,'IDX',100)",[&ticker])?;
    tx.execute(
        "INSERT INTO investment_opening_positions
         (request_id,ticker,as_of,shares,average_buy_cents,cost_basis,note,recorded_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![input.request_id,ticker,date,shares,avg,basis,note,Utc::now().to_rfc3339()])?;
    let id=tx.last_insert_rowid();
    for(participant,amount,allocated)in rows{
        tx.execute(
            "INSERT INTO investment_opening_allocations
             (opening_id,participant_id,shares,cost_basis) VALUES(?1,?2,?3,?4)",
            params![id,participant,amount,allocated])?;
    }
    tx.commit()?;
    Ok(id)
}
pub async fn create_opening_position(State(s):State<AppState>,Json(input):Json<OpeningPositionInput>)
    ->ApiResult<(StatusCode,Json<Value>)>{
    let mut db=lock(&s)?;
    let id=record_opening_position(&mut db,&input)?;
    Ok((StatusCode::CREATED,Json(json!({"ok":true,"id":id}))))
}

#[derive(Deserialize)]
pub struct OpeningCashInput{
    request_id:String,participant_id:i64,date:String,amount:i64,
    #[serde(default)]note:String,
}
fn record_opening_cash(db:&mut Connection,input:&OpeningCashInput)->ApiResult<i64>{
    personal_account(db)?;valid_request_id(&input.request_id)?;
    let date=valid_date(&input.date)?;
    let note=valid_note(&input.note)?;
    if !(0..=MAX_IDR).contains(&input.amount){return Err(invalid("Opening cash must be zero or a positive whole-rupiah amount"))}
    let participant:Option<i64>=db.query_row(
        "SELECT id FROM investment_participants WHERE id=?1",[input.participant_id],
        |r|r.get(0)).optional()?;
    if participant.is_none(){return Err(invalid("Unknown investor"))}
    let existing:Option<(i64,i64,String,i64,String,Option<String>)>=db.query_row(
        "SELECT id,participant_id,as_of,amount,note,voided_at
         FROM investment_opening_cash WHERE request_id=?1",
        [&input.request_id],|r|Ok((
            r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?;
    if let Some((id,pid,prior_date,amount,prior_note,voided))=existing{
        if voided.is_some(){return Err(ApiError(StatusCode::CONFLICT,
            "Opening cash request ID was already reversed.".into()))}
        if pid==input.participant_id && prior_date==date && amount==input.amount && prior_note==note{
            return Ok(id)
        }
        return Err(ApiError(StatusCode::CONFLICT,
            "Request ID already used for different opening cash data.".into()))
    }
    let existing_open:Option<i64>=db.query_row(
        "SELECT id FROM investment_opening_cash WHERE participant_id=?1 AND voided_at IS NULL",
        [input.participant_id],|r|r.get(0)).optional()?;
    if existing_open.is_some(){return Err(ApiError(StatusCode::CONFLICT,
        "This investor already has an opening cash snapshot. Reverse it first.".into()))}
    // No retroactive cash adjustments after any active cash movement or trade.
    let active_cash:Option<i64>=db.query_row(
        "SELECT c.id FROM investment_cash_events c WHERE c.participant_id=?1
         AND NOT EXISTS(SELECT 1 FROM investment_cash_reversals r WHERE r.cash_event_id=c.id)
         LIMIT 1",[input.participant_id],|r|r.get(0)).optional()?;
    let active_trade:Option<i64>=db.query_row(
        "SELECT a.id FROM investment_trade_allocations a
         JOIN investment_trades t ON t.id=a.trade_id
         WHERE a.participant_id=?1
         AND NOT EXISTS(SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)
         LIMIT 1",[input.participant_id],|r|r.get(0)).optional()?;
    if active_cash.is_some()||active_trade.is_some(){return Err(ApiError(StatusCode::CONFLICT,
        "This investor already has active capital movements or trades. Reverse dependent records before entering opening cash.".into()))}
    let tx=db.transaction()?;
    tx.execute(
        "INSERT INTO investment_opening_cash
         (request_id,participant_id,as_of,amount,note,recorded_at)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![input.request_id,input.participant_id,date,input.amount,note,Utc::now().to_rfc3339()])?;
    let id=tx.last_insert_rowid();
    tx.commit()?;
    Ok(id)
}
pub async fn create_opening_cash(State(s):State<AppState>,Json(input):Json<OpeningCashInput>)
    ->ApiResult<(StatusCode,Json<Value>)>{
    let mut db=lock(&s)?;
    let id=record_opening_cash(&mut db,&input)?;
    Ok((StatusCode::CREATED,Json(json!({"ok":true,"id":id}))))
}

fn reverse_opening_position(db:&mut Connection,id:i64,reason:&str)->ApiResult<()>{
    personal_account(db)?;
    let reason=valid_reverse_reason(reason)?;
    let ticker:Option<String>=db.query_row(
        "SELECT ticker FROM investment_opening_positions WHERE id=?1 AND voided_at IS NULL",
        [id],|r|r.get(0)).optional()?;
    let ticker=ticker.ok_or_else(||invalid("Opening position not found or already reversed"))?;
    let dependent:Option<i64>=db.query_row(
        "SELECT t.id FROM investment_trades t WHERE t.ticker=?1
         AND NOT EXISTS(SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)
         LIMIT 1",[&ticker],|r|r.get(0)).optional()?;
    if dependent.is_some(){return Err(ApiError(StatusCode::CONFLICT,
        "Reverse active trades for this ticker before correcting its opening position.".into()))}
    let included:Option<i64>=db.query_row(
        "SELECT reinvestment_id FROM investment_pool_opening_inclusions
         WHERE opening_id=?1 LIMIT 1",[id],|r|r.get(0)).optional()?;
    if included.is_some(){return Err(ApiError(StatusCode::CONFLICT,
        "Opening position has confirmed included historical reinvestments; it cannot be reversed without reconciling that history.".into()))}
    let original=opening_position_rows(db)?.into_iter().find(|p|p.id==id)
        .ok_or_else(||invalid("Opening position not found"))?;
    let snapshot=serde_json::to_string(&original)
        .map_err(|_|invalid("Could not preserve opening snapshot"))?;
    let tx=db.transaction()?;
    let at=Utc::now().to_rfc3339();
    tx.execute(
        "UPDATE investment_opening_positions SET voided_at=?1,void_reason=?2
         WHERE id=?3 AND voided_at IS NULL",params![at,reason,id])?;
    tx.execute(
        "INSERT INTO investment_opening_audit
         (event_type,target_id,recorded_at,reason,original_snapshot)
         VALUES('reverse_opening_position',?1,?2,?3,?4)",
        params![id,at,reason,snapshot])?;
    tx.commit()?;
    Ok(())
}
pub async fn reverse_opening_position_route(State(s):State<AppState>,Path(id):Path<i64>,
    Json(input):Json<ReverseInput>)->ApiResult<Json<Value>>{
    let mut db=lock(&s)?;
    reverse_opening_position(&mut db,id,&input.reason)?;
    Ok(Json(json!({"ok":true,"reversed_opening_position_id":id})))
}
fn reverse_opening_cash(db:&mut Connection,id:i64,reason:&str)->ApiResult<()>{
    personal_account(db)?;
    let reason=valid_reverse_reason(reason)?;
    let pid:Option<i64>=db.query_row(
        "SELECT participant_id FROM investment_opening_cash
         WHERE id=?1 AND voided_at IS NULL",[id],|r|r.get(0)).optional()?;
    let pid=pid.ok_or_else(||invalid("Opening cash not found or already reversed"))?;
    let active_cash:Option<i64>=db.query_row(
        "SELECT c.id FROM investment_cash_events c WHERE c.participant_id=?1
         AND NOT EXISTS(SELECT 1 FROM investment_cash_reversals r WHERE r.cash_event_id=c.id)
         LIMIT 1",[pid],|r|r.get(0)).optional()?;
    let active_trade:Option<i64>=db.query_row(
        "SELECT a.id FROM investment_trade_allocations a
         JOIN investment_trades t ON t.id=a.trade_id WHERE a.participant_id=?1
         AND NOT EXISTS(SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)
         LIMIT 1",[pid],|r|r.get(0)).optional()?;
    if active_cash.is_some()||active_trade.is_some(){return Err(ApiError(StatusCode::CONFLICT,
        "Reverse active trades and cash movements for this investor before changing opening cash.".into()))}
    let original=opening_cash_rows(db)?.into_iter().find(|c|c.id==id)
        .ok_or_else(||invalid("Opening cash not found"))?;
    let snapshot=serde_json::to_string(&original)
        .map_err(|_|invalid("Could not preserve opening cash snapshot"))?;
    let tx=db.transaction()?;
    let at=Utc::now().to_rfc3339();
    tx.execute(
        "UPDATE investment_opening_cash SET voided_at=?1,void_reason=?2
         WHERE id=?3 AND voided_at IS NULL",params![at,reason,id])?;
    tx.execute(
        "INSERT INTO investment_opening_audit
         (event_type,target_id,recorded_at,reason,original_snapshot)
         VALUES('reverse_opening_cash',?1,?2,?3,?4)",
        params![id,at,reason,snapshot])?;
    tx.commit()?;
    Ok(())
}
pub async fn reverse_opening_cash_route(State(s):State<AppState>,Path(id):Path<i64>,
    Json(input):Json<ReverseInput>)->ApiResult<Json<Value>>{
    let mut db=lock(&s)?;
    reverse_opening_cash(&mut db,id,&input.reason)?;
    Ok(Json(json!({"ok":true,"reversed_opening_cash_id":id})))
}

#[derive(Deserialize)]
pub struct ParticipantInput{name:String}
fn add_participant(db:&Connection,input:&ParticipantInput)->ApiResult<i64>{
    personal_account(db)?;
    let name=input.name.trim();
    if name.chars().count()<2||name.chars().count()>70||name.chars().any(char::is_control){
        return Err(invalid("Participant alias must have 2–70 readable characters"))
    }
    let exists:Option<i64>=db.query_row("SELECT id FROM investment_participants WHERE name=?1 COLLATE NOCASE",
        [name],|r|r.get(0)).optional()?;
    if exists.is_some(){return Err(ApiError(StatusCode::CONFLICT,"This participant alias is already registered.".into()))}
    db.execute("INSERT INTO investment_participants(name,created_at) VALUES(?1,?2)",
        params![name,Utc::now().to_rfc3339()])?;
    Ok(db.last_insert_rowid())
}
pub async fn create_participant(State(s):State<AppState>,Json(input):Json<ParticipantInput>)
    ->ApiResult<(StatusCode,Json<Value>)>{
    let db=lock(&s)?;
    let id=add_participant(&db,&input)?;
    Ok((StatusCode::CREATED,Json(json!({"id":id,"ok":true}))))
}
#[derive(Deserialize)]
pub struct CashInput {
    request_id:String,participant_id:i64,direction:String,amount:i64,date:String,
    #[serde(default)]note:String
}
fn record_cash(db:&mut Connection,input:&CashInput)->ApiResult<i64>{
    personal_account(db)?;valid_request_id(&input.request_id)?;
    let date=valid_date(&input.date)?;
    let note=valid_note(&input.note)?;
    if !(1..=MAX_IDR).contains(&input.amount){return Err(invalid("Cash amount must be positive IDR"))}
    if !matches!(input.direction.as_str(),"contribution"|"withdrawal"){
        return Err(invalid("Cash direction must be contribution or withdrawal"))
    }
    if let Some(id)=db.query_row(
        "SELECT id FROM investment_cash_events WHERE request_id=?1",
        [&input.request_id],|r|r.get::<_,i64>(0)).optional()?{
        let reversed:Option<i64>=db.query_row(
            "SELECT cash_event_id FROM investment_cash_reversals WHERE cash_event_id=?1",
            [id],|r|r.get(0)).optional()?;
        if reversed.is_some(){return Err(ApiError(StatusCode::CONFLICT,
            "This request ID belongs to a reversed cash movement. Submit a new corrected record.".into()))}
        return Ok(id)
    }
    let state=accounting(db)?;
    let cash=*state.cash.get(&input.participant_id)
        .ok_or_else(||invalid("Unknown participant"))?;
    let opening_date:Option<String>=db.query_row(
        "SELECT as_of FROM investment_opening_cash
         WHERE participant_id=?1 AND voided_at IS NULL",[input.participant_id],
        |r|r.get(0)).optional()?;
    if opening_date.as_deref().is_some_and(|v|date.as_str()<v){
        return Err(invalid("Capital movement cannot predate the investor's opening broker cash snapshot"))
    }
    if input.direction=="withdrawal" {
        if input.amount>cash{return Err(invalid("Withdrawal exceeds participant virtual cash balance"))}
        // Backdating a cash withdrawal could silently invalidate historical
        // purchase funding. The current report is not an event-time bank ledger.
        let latest:Option<String>=db.query_row(
            "SELECT MAX(trade_date) FROM investment_trades t
             WHERE NOT EXISTS(SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)",
             [],|r|r.get(0))?;
        if latest.as_deref().is_some_and(|v|v>date.as_str()){
            return Err(invalid("Withdrawal date predates recorded trades. Use a later date."))
        }
    }
    let tr=db.transaction()?;
    tr.execute(
        "INSERT INTO investment_cash_events(request_id,participant_id,direction,amount,event_date,note,recorded_at) \
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![input.request_id,input.participant_id,input.direction,input.amount,date,note,
            Utc::now().to_rfc3339()])?;
    let id=tr.last_insert_rowid();
    tr.commit()?;
    Ok(id)
}
pub async fn create_cash(State(s):State<AppState>,Json(input):Json<CashInput>)
    ->ApiResult<(StatusCode,Json<Value>)>{
    let mut db=lock(&s)?;
    let id=record_cash(&mut db,&input)?;
    Ok((StatusCode::CREATED,Json(json!({"id":id,"ok":true}))))
}

#[derive(Deserialize)]
pub struct AllocationInput{participant_id:i64,lots:i64}
#[derive(Deserialize)]
pub struct TradeInput{
    request_id:String,side:String,ticker:String,date:String,
    price:i64,lots:i64,fee:i64,
    allocations:Vec<AllocationInput>,
    #[serde(default)]note:String,
}
fn record_trade(db:&mut Connection,input:&TradeInput)->ApiResult<i64>{
    personal_account(db)?;
    valid_request_id(&input.request_id)?;
    let date=valid_date(&input.date)?;
    let ticker=valid_ticker(&input.ticker)?;
    let note=valid_note(&input.note)?;
    if !matches!(input.side.as_str(),"buy"|"sell"){
        return Err(invalid("Trade side must be buy or sell"))
    }
    if input.lots<=0||input.lots>100_000||input.price<=0||input.price>MAX_IDR{
        return Err(invalid("Invalid price or number of lots"))
    }
    let shares=mul(input.lots,LOT_SIZE)?;
    let gross=mul(shares,input.price)?;
    if gross>MAX_IDR || input.fee<0 || input.fee>gross{
        return Err(invalid("Trade amount or broker fee is outside the supported range"))
    }
    if input.allocations.is_empty()||input.allocations.len()>100{
        return Err(invalid("Allocate shares to at least one participant"))
    }
    let mut ids=BTreeSet::new();
    let mut allocated_lots=0i64;
    for entry in &input.allocations{
        if entry.lots<=0||!ids.insert(entry.participant_id){
            return Err(invalid("Each allocation must have unique participant and positive lots"))
        }
        allocated_lots=allocated_lots.checked_add(entry.lots)
            .ok_or_else(||invalid("Allocation quantity overflow"))?;
    }
    if allocated_lots!=input.lots{
        return Err(invalid("Allocated lots must equal the brokerage trade lots"))
    }
    if let Some(id)=db.query_row(
        "SELECT id FROM investment_trades WHERE request_id=?1",[&input.request_id],
        |r|r.get::<_,i64>(0)).optional()?{
        let reversed:Option<i64>=db.query_row(
            "SELECT trade_id FROM investment_trade_reversals WHERE trade_id=?1",
            [id],|r|r.get(0)).optional()?;
        if reversed.is_some(){return Err(ApiError(StatusCode::CONFLICT,
            "This request ID belongs to a reversed trade. Submit a new corrected record.".into()))}
        return Ok(id)
    }
    let opening_trade_date:Option<String>=db.query_row(
        "SELECT as_of FROM investment_opening_positions
         WHERE ticker=?1 AND voided_at IS NULL",[&ticker],
        |r|r.get(0)).optional()?;
    if opening_trade_date.as_deref().is_some_and(|v|date.as_str()<v){
        return Err(invalid("Trade cannot predate the ticker's opening position snapshot"))
    }
    let latest:Option<String>=db.query_row(
        "SELECT MAX(trade_date) FROM investment_trades t
             WHERE NOT EXISTS(SELECT 1 FROM investment_trade_reversals r WHERE r.trade_id=t.id)",
             [],|r|r.get(0))?;
    if latest.as_deref().is_some_and(|v|v>date.as_str()){
        return Err(invalid("Trade date precedes the latest recorded trade. Record trades chronologically."))
    }
    let state=accounting(db)?;
    let future_contributions={
        let mut stmt=db.prepare(
            "SELECT c.participant_id,COALESCE(SUM(CASE WHEN direction='contribution' THEN amount ELSE -amount END),0) \
             FROM investment_cash_events c
             WHERE event_date>?1 AND NOT EXISTS
             (SELECT 1 FROM investment_cash_reversals r WHERE r.cash_event_id=c.id)
             GROUP BY c.participant_id")?;
        let rows=stmt.query_map([&date],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?;
        rows.collect::<rusqlite::Result<BTreeMap<_,_>>>()?
    };
    // Allocate fees pro rata, with all rounding residue in the last row.
    let mut used_fee=0i64;
    let mut rows=Vec::with_capacity(input.allocations.len());
    for (idx,allocation) in input.allocations.iter().enumerate(){
        if !state.cash.contains_key(&allocation.participant_id){
            return Err(invalid("An allocation references an unknown participant"))
        }
        let opening_cash_date:Option<String>=db.query_row(
            "SELECT as_of FROM investment_opening_cash
             WHERE participant_id=?1 AND voided_at IS NULL",[allocation.participant_id],
            |r|r.get(0)).optional()?;
        if opening_cash_date.as_deref().is_some_and(|v|date.as_str()<v){
            return Err(invalid("Trade cannot predate the investor's opening cash snapshot"))
        }
        let part_shares=mul(allocation.lots,LOT_SIZE)?;
        let fee=if idx+1==input.allocations.len(){
            input.fee-used_fee
        }else{
            let value=round_fraction(input.fee,part_shares,shares)?;
            used_fee=used_fee.checked_add(value).ok_or_else(||invalid("Fee allocation overflow"))?;
            if used_fee>input.fee{return Err(invalid("Fee rounding exceeded total fee"))}
            value
        };
        let part_gross=mul(part_shares,input.price)?;
        let slot=state.holdings.get(&(allocation.participant_id,ticker.clone()))
            .cloned().unwrap_or_default();
        let(cash,basis,realized)=if input.side=="buy"{
            let cash=state.cash[&allocation.participant_id];
            let future=*future_contributions.get(&allocation.participant_id).unwrap_or(&0);
            let available=cash.checked_sub(future).ok_or_else(||invalid("Cash overflow"))?;
            let required=part_gross.checked_add(fee).ok_or_else(||invalid("Buy cost overflow"))?;
            if available<required{
                return Err(invalid("A participant has insufficient virtual cash as of the trade date"))
            }
            (required,0,0)
        }else{
            if slot.shares<part_shares||slot.shares<=0{
                return Err(invalid("Sell allocation exceeds participant holdings"))
            }
            let basis=if part_shares==slot.shares {slot.basis}
                else{round_fraction(slot.basis,part_shares,slot.shares)?.min(slot.basis)};
            let net=part_gross.checked_sub(fee)
                .ok_or_else(||invalid("Sell fee exceeds gross proceeds"))?;
            (net,basis,net-basis)
        };
        rows.push((allocation.participant_id,part_shares,fee,basis,realized,cash));
    }
    let tr=db.transaction()?;
    tr.execute("INSERT OR IGNORE INTO investment_assets(ticker,exchange,shares_per_lot) \
                VALUES(?1,'IDX',100)",[&ticker])?;
    tr.execute("INSERT INTO investment_trades(request_id,ticker,side,trade_date,price_per_share,shares,fee,recorded_at,note) \
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",params![
        input.request_id,ticker,input.side,date,input.price,shares,input.fee,
        Utc::now().to_rfc3339(),note
    ])?;
    let id=tr.last_insert_rowid();
    for (participant_id,part_shares,fee,basis,realized,_) in rows{
        tr.execute("INSERT INTO investment_trade_allocations \
            (trade_id,participant_id,shares,allocated_fee,released_basis,realized_pnl) \
            VALUES(?1,?2,?3,?4,?5,?6)",
            params![id,participant_id,part_shares,fee,basis,realized])?;
    }
    tr.commit()?;
    Ok(id)
}
pub async fn create_trade(State(s):State<AppState>,Json(input):Json<TradeInput>)
    ->ApiResult<(StatusCode,Json<Value>)>{
    let mut db=lock(&s)?;
    let id=record_trade(&mut db,&input)?;
    Ok((StatusCode::CREATED,Json(json!({"id":id,"ok":true}))))
}
#[derive(Deserialize)]
pub struct QuoteInput {
    ticker:String,price:i64,as_of:String
}
fn record_quote(db:&Connection,input:&QuoteInput)->ApiResult<()>{
    personal_account(db)?;
    let ticker=valid_ticker(&input.ticker)?;
    let date=valid_date(&input.as_of)?;
    if !(1..=MAX_IDR).contains(&input.price){
        return Err(invalid("Price must be a positive whole rupiah amount"))
    }
    let present:Option<String>=db.query_row(
        "SELECT ticker FROM investment_assets WHERE ticker=?1",[&ticker],
        |r|r.get(0)).optional()?;
    if present.is_none(){return Err(invalid("Record a trade for this IDX ticker first"))}
    let previous:Option<String>=db.query_row(
        "SELECT price_as_of FROM investment_quotes WHERE ticker=?1",
        [&ticker],|r|r.get(0)).optional()?;
    if previous.as_deref().is_some_and(|value|value>date.as_str()){
        return Err(invalid("Price date cannot be older than the last saved quote date"))
    }
    if crate::investment_market::stored_quote(db,&ticker)?
        .is_some_and(|vendor|vendor.date>date){
        return Err(invalid("Manual quote cannot predate the latest cached vendor EOD price"))
    }
    let tx=db.unchecked_transaction()?;
    let at=Utc::now().to_rfc3339();
    tx.execute("INSERT INTO investment_quotes(ticker,price_per_share,price_as_of,source,recorded_at) \
                VALUES(?1,?2,?3,'manual',?4) \
                ON CONFLICT(ticker) DO UPDATE SET \
                  price_per_share=excluded.price_per_share,price_as_of=excluded.price_as_of, \
                  source='manual',recorded_at=excluded.recorded_at",
        params![ticker,input.price,date,at])?;
    tx.execute("INSERT INTO investment_quote_history(ticker,price_per_share,price_as_of,source,recorded_at)
                VALUES(?1,?2,?3,'manual',?4)",params![ticker,input.price,date,at])?;
    tx.commit()?;
    Ok(())
}
/// Market feed capabilities are explicit to avoid misleading real-time labels.
pub async fn create_quote(State(s):State<AppState>,Json(input):Json<QuoteInput>)
    ->ApiResult<Json<Value>>{
    let db=lock(&s)?;
    record_quote(&db,&input)?;
    Ok(Json(json!({"ok":true,"source":"manual","is_live":false})))
}

#[cfg(test)]
mod tests{
    use super::*;
    fn fixture()->(Connection,i64,i64){
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        db.execute("INSERT INTO investment_accounts(id,broker_code,account_type,updated_at) \
            VALUES(1,'XC','personal','2026-11-01T00:00:00Z')",[]).unwrap();
        let a=add_participant(&db,&ParticipantInput{name:"Investor A".into()}).unwrap();
        let b=add_participant(&db,&ParticipantInput{name:"Investor B".into()}).unwrap();
        (db,a,b)
    }
    fn opening_input(a:i64,b:i64)->OpeningPositionInput{
        OpeningPositionInput{
            request_id:"opening-stock-test-001".into(),
            ticker:"BBCA".into(),date:"2026-11-01".into(),lots:10,
            average_buy:"4321.25".into(),note:"Prior broker position".into(),
            allocations:vec![
                AllocationInput{participant_id:a,lots:7},
                AllocationInput{participant_id:b,lots:3},
            ],
        }
    }

    #[test]
    fn pooled_opening_needs_only_total_lots_and_portfolio_average_buy(){
        let(mut db,a,_b)=fixture();
        // The HTTP payload does not even need an allocations field.
        let input:OpeningPositionInput=serde_json::from_value(json!({
            "request_id":"unknown-history-opening-001",
            "ticker":"BMRI",
            "date":"2026-11-01",
            "lots":10,
            "average_buy":"4321.25",
            "note":"Portfolio-wide broker figures only"
        })).unwrap();
        assert!(input.allocations.is_empty());
        let opening_id=record_opening_position(&mut db,&input).unwrap();
        assert_eq!(record_opening_position(&mut db,&input).unwrap(),opening_id);
        let stored=opening_position_rows(&db).unwrap();
        assert_eq!(stored.len(),1);
        assert!(stored[0].allocations.is_empty());
        assert_eq!(stored[0].cost_basis,4_321_250);
        let portfolio=overview(&db).unwrap();
        assert_eq!(portfolio.cash_total,0);
        assert_eq!(portfolio.trade_count,0);
        assert_eq!(portfolio.cost_basis_total,4_321_250);
        assert_eq!(portfolio.holdings.len(),1);
        let pooled=&portfolio.holdings[0];
        assert_eq!(pooled.participant_id,UNATTRIBUTED_HOLDER);
        assert_eq!((pooled.ticker.as_str(),pooled.lots,pooled.shares),("BMRI",10,1000));
        assert_eq!(pooled.cost_basis,4_321_250);
        assert!(pooled.participant.contains("Unallocated"));
        assert!(portfolio.market_value.is_none());
        assert_eq!(held_symbols(&db).unwrap(),vec!["BMRI".to_string()]);
        for person in portfolio.participants{
            assert_eq!(person.remaining_cost_basis,0);
            assert_eq!(person.realized_pnl,0);
        }
        record_quote(&db,&QuoteInput{
            ticker:"BMRI".into(),price:5_000,as_of:"2026-11-02".into()
        }).unwrap();
        let valued=overview(&db).unwrap();
        assert_eq!(valued.market_value,Some(5_000_000));
        assert_eq!(valued.unrealized_pnl,Some(678_750));
        assert_eq!(valued.equity_total,Some(5_000_000));
        let forbidden_sale=record_trade(&mut db,&TradeInput{
            request_id:"sale-unknown-ownership-001".into(),side:"sell".into(),
            ticker:"BMRI".into(),date:"2026-11-03".into(),
            price:5_000,lots:1,fee:0,note:String::new(),
            allocations:vec![AllocationInput{participant_id:a,lots:1}]
        });
        assert!(forbidden_sale.is_err()); // Unknown stock is not anyone's stock.
        assert_eq!(overview(&db).unwrap().cost_basis_total,4_321_250);
        let export=report_bytes(&db).unwrap();
        assert!(export.starts_with(b"PK\x03\x04"));
        reverse_opening_position(&mut db,opening_id,"Historical amount corrected").unwrap();
        assert!(overview(&db).unwrap().holdings.is_empty());
        assert_eq!(opening_audit_rows(&db).unwrap().len(),1);
    }
    #[test]
    fn opening_snapshots_seed_exact_holdings_and_cash_without_false_trades(){
        let(mut db,a,b)=fixture();
        let original_personal_count:i64=db.query_row(
            "SELECT COUNT(*) FROM transactions",[],|r|r.get(0)).unwrap();
        let id=record_opening_position(&mut db,&opening_input(a,b)).unwrap();
        assert_eq!(record_opening_position(&mut db,&opening_input(a,b)).unwrap(),id);
        record_opening_cash(&mut db,&OpeningCashInput{
            request_id:"opening-cash-a-001".into(),participant_id:a,
            date:"2026-11-01".into(),amount:2_000_000,note:String::new(),
        }).unwrap();
        record_opening_cash(&mut db,&OpeningCashInput{
            request_id:"opening-cash-b-001".into(),participant_id:b,
            date:"2026-11-01".into(),amount:500_000,note:String::new(),
        }).unwrap();
        let info=overview(&db).unwrap();
        assert_eq!(held_symbols(&db).unwrap(),vec!["BBCA".to_string()]);
        assert_eq!(info.trade_count,0);
        assert_eq!(info.cash_total,2_500_000);
        assert_eq!(info.cost_basis_total,4_321_250);
        assert_eq!(info.holdings.iter().map(|h|h.lots).sum::<i64>(),10);
        let a_stock=info.holdings.iter().find(|h|h.participant_id==a).unwrap();
        let b_stock=info.holdings.iter().find(|h|h.participant_id==b).unwrap();
        assert_eq!((a_stock.lots,a_stock.cost_basis),(7,3_024_875));
        assert_eq!((b_stock.lots,b_stock.cost_basis),(3,1_296_375));
        assert!(info.market_value.is_none()); // no fabricated live market price
        record_quote(&db,&QuoteInput{
            ticker:"BBCA".into(),price:5_000,as_of:"2026-11-02".into(),
        }).unwrap();
        let valued=overview(&db).unwrap();
        assert_eq!(valued.market_value,Some(5_000_000));
        assert_eq!(valued.unrealized_pnl,Some(678_750));
        assert_eq!(valued.equity_total,Some(7_500_000));
        let current_personal_count:i64=db.query_row(
            "SELECT COUNT(*) FROM transactions",[],|r|r.get(0)).unwrap();
        assert_eq!(current_personal_count,original_personal_count);
        let xlsx=report_bytes(&db).unwrap();
        assert!(xlsx.starts_with(b"PK\x03\x04"));
    }
    #[test]
    fn opening_rejects_double_counts_wrong_allocations_and_request_reuse(){
        let(mut db,a,b)=fixture();
        let input=opening_input(a,b);
        let id=record_opening_position(&mut db,&input).unwrap();
        assert!(id>0);
        assert!(record_opening_position(&mut db,&input).is_ok()); // idempotent
        let mut wrong=opening_input(a,b);
        wrong.average_buy="5000".into();
        assert!(record_opening_position(&mut db,&wrong).is_err());
        wrong.request_id="another-opening-stock-id".into();
        assert!(record_opening_position(&mut db,&wrong).is_err());
        wrong.ticker="TLKM".into();wrong.lots=11;
        assert!(record_opening_position(&mut db,&wrong).is_err()); // 7+3 != 11
        wrong.lots=10;wrong.average_buy="1.001".into();
        assert!(record_opening_position(&mut db,&wrong).is_err());
        assert_eq!(average_buy_cents("4321.25").unwrap(),432125);
        assert!(average_buy_cents("0.00").is_err());
        assert!(average_buy_cents("1,234.56").is_err());
    }

    #[test]
    fn opening_record_cannot_duplicate_existing_trade_or_backdate_after_snapshot(){
        let(mut db,a,b)=fixture();
        funds(&mut db,a,b);
        let buy=trade(&mut db,a,b,"buy","existing-buy-before-open",6,4,5000,0,
            "2026-11-02").unwrap();
        assert!(record_opening_position(&mut db,&opening_input(a,b)).is_err());
        reverse_last_trade(&mut db,buy,"Reverse synthetic historical buy").unwrap();
        let position=record_opening_position(&mut db,&opening_input(a,b)).unwrap();
        assert!(position>0);
        let too_early=record_trade(&mut db,&TradeInput{
            request_id:"backdated-sale-test".into(),side:"sell".into(),
            ticker:"BBCA".into(),date:"2026-10-31".into(),price:5000,lots:1,fee:0,
            note:String::new(),
            allocations:vec![AllocationInput{participant_id:a,lots:1}],
        });
        assert!(too_early.is_err());
        let cash=record_opening_cash(&mut db,&OpeningCashInput{
            request_id:"opening-cash-a-02".into(),participant_id:a,
            date:"2026-11-01".into(),amount:1_000_000,note:String::new(),
        });
        // Active capital contributions must be reversed first.
        assert!(cash.is_err());
    }
    #[test]
    fn opening_correction_requires_reversing_dependent_records_and_retains_audit(){
        let(mut db,a,b)=fixture();
        let id=record_opening_position(&mut db,&opening_input(a,b)).unwrap();
        let cash=record_opening_cash(&mut db,&OpeningCashInput{
            request_id:"opening-cash-a-001".into(),participant_id:a,
            date:"2026-11-01".into(),amount:1_000_000,note:String::new(),
        }).unwrap();
        let sale=record_trade(&mut db,&TradeInput{
            request_id:"sale-after-opening-001".into(),side:"sell".into(),
            ticker:"BBCA".into(),date:"2026-11-02".into(),price:5_000,
            lots:1,fee:0,note:String::new(),
            allocations:vec![AllocationInput{participant_id:a,lots:1}],
        }).unwrap();
        assert!(reverse_opening_position(&mut db,id,"Incorrect historical lots").is_err());
        assert!(reverse_opening_cash(&mut db,cash,"Incorrect brokerage cash").is_err());
        reverse_last_trade(&mut db,sale,"Reverse dependent stock sale").unwrap();
        reverse_opening_position(&mut db,id,"Incorrect historical lots").unwrap();
        reverse_opening_cash(&mut db,cash,"Incorrect brokerage cash").unwrap();
        assert!(overview(&db).unwrap().holdings.is_empty());
        assert_eq!(overview(&db).unwrap().cash_total,0);
        assert_eq!(opening_audit_rows(&db).unwrap().len(),2);
        let preserved:i64=db.query_row(
            "SELECT COUNT(*) FROM investment_opening_positions",[],|r|r.get(0)).unwrap();
        assert_eq!(preserved,1);
        assert!(record_opening_position(&mut db,&opening_input(a,b)).is_err());
        let mut replacement=opening_input(a,b);
        replacement.request_id="corrected-opening-001".into();
        assert!(record_opening_position(&mut db,&replacement).is_ok());
    }
    #[test]
    fn opening_cash_is_a_starting_snapshot_not_a_contribution(){
        let(mut db,a,b)=fixture();
        let amount=record_opening_cash(&mut db,&OpeningCashInput{
            request_id:"opening-cash-zero-01".into(),participant_id:a,
            date:"2026-11-01".into(),amount:0,note:"Checked zero".into(),
        }).unwrap();
        let original=record_opening_cash(&mut db,&OpeningCashInput{
            request_id:"opening-cash-zero-01".into(),participant_id:a,
            date:"2026-11-01".into(),amount:0,note:"Checked zero".into(),
        }).unwrap();
        assert_eq!(amount,original);
        let mut conflicting=OpeningCashInput{
            request_id:"opening-cash-zero-01".into(),participant_id:a,
            date:"2026-11-01".into(),amount:100,note:String::new(),
        };
        assert!(record_opening_cash(&mut db,&conflicting).is_err());
        conflicting.request_id="opening-cash-again-01".into();
        assert!(record_opening_cash(&mut db,&conflicting).is_err());
        let contribution=record_cash(&mut db,&CashInput{
            request_id:"fund-after-snapshot-01".into(),participant_id:a,
            direction:"contribution".into(),amount:100_000,
            date:"2026-11-02".into(),note:String::new(),
        }).unwrap();
        assert_eq!(overview(&db).unwrap().cash_total,100_000);
        assert_eq!(cash_rows(&db).unwrap().len(),1); // no fake deposit
        assert!(reverse_opening_cash(&mut db,amount,"Correct zero broker snapshot").is_err());
        reverse_last_cash(&mut db,contribution,"Reverse dependent contribution").unwrap();
        reverse_opening_cash(&mut db,amount,"Correct zero broker snapshot").unwrap();
        assert_eq!(overview(&db).unwrap().cash_total,0);
        assert!(record_opening_cash(&mut db,&OpeningCashInput{
            request_id:"opening-cash-b-001".into(),participant_id:b,
            date:"2026-11-01".into(),amount:0,note:String::new(),
        }).is_ok());
    }
    fn funds(db:&mut Connection,a:i64,b:i64){
        record_cash(db,&CashInput{request_id:"fund-00000001".into(),participant_id:a,
            direction:"contribution".into(),amount:5_000_000,date:"2026-11-01".into(),
            note:String::new()}).unwrap();
        record_cash(db,&CashInput{request_id:"fund-00000002".into(),participant_id:b,
            direction:"contribution".into(),amount:3_000_000,date:"2026-11-01".into(),
            note:String::new()}).unwrap();
    }
    fn trade(db:&mut Connection,a:i64,b:i64,side:&str,request_id:&str,lots_a:i64,lots_b:i64,
        price:i64,fee:i64,date:&str)->ApiResult<i64>{
        record_trade(db,&TradeInput{
            request_id:request_id.into(),side:side.into(),ticker:"BBCA".into(),
            date:date.into(),price,lots:lots_a+lots_b,fee,note:"Test only".into(),
            allocations:vec![
                AllocationInput{participant_id:a,lots:lots_a},
                AllocationInput{participant_id:b,lots:lots_b}
            ],
        })
    }
    #[test]
    fn weighted_cost_basis_lots_and_realized_profit_are_individual(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        let buy=trade(&mut db,a,b,"buy","trade-buy-000001",6,4,5_000,10_000,"2026-11-02").unwrap();
        assert_eq!(record_trade(&mut db,&TradeInput{
            request_id:"trade-buy-000001".into(),side:"buy".into(),ticker:"BBCA".into(),
            date:"2026-11-02".into(),price:5_000,lots:10,fee:10_000,
            note:"Test only".into(),allocations:vec![AllocationInput{participant_id:a,lots:6},
                AllocationInput{participant_id:b,lots:4}]
        }).unwrap(),buy);
        assert_eq!(trade_rows(&db).unwrap().len(),1);
        assert_eq!(overview(&db).unwrap().cash_total,2_990_000);
        record_quote(&db,&QuoteInput{ticker:"BBCA".into(),price:5_500,as_of:"2026-11-03".into()}).unwrap();
        let initial=overview(&db).unwrap();
        assert_eq!(initial.market_value,Some(5_500_000));
        assert_eq!(initial.unrealized_pnl,Some(490_000));
        assert_eq!(initial.equity_total,Some(8_490_000));
        trade(&mut db,a,b,"sell","trade-sell-00001",2,2,6_000,4_000,"2026-11-04").unwrap();
        let result=overview(&db).unwrap();
        assert_eq!(result.cash_total,5_386_000);
        assert_eq!(result.cost_basis_total,3_006_000);
        assert_eq!(result.realized_pnl,392_000);
        assert_eq!(result.unrealized_pnl,Some(294_000));
        assert_eq!(result.equity_total,Some(8_686_000));
        assert_eq!(result.holdings.len(),2);
        let one=result.holdings.iter().find(|h|h.participant_id==a).unwrap();
        let two=result.holdings.iter().find(|h|h.participant_id==b).unwrap();
        assert_eq!((one.lots,one.cost_basis,one.realized_pnl),(4,2_004_000,196_000));
        assert_eq!((two.lots,two.cost_basis,two.realized_pnl),(2,1_002_000,196_000));
        let sells=trade_rows(&db).unwrap();
        assert_eq!(sells[0].allocations.iter().map(|a|a.lots).sum::<i64>(),4);
        assert_eq!(sells[0].allocations.iter().map(|a|a.fee).sum::<i64>(),4_000);
    }
    #[test]
    fn no_fabricated_market_valuation_without_manual_quote(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        trade(&mut db,a,b,"buy","buy-missing-quote",6,4,5_000,0,"2026-11-02").unwrap();
        let state=overview(&db).unwrap();
        assert!(state.market_value.is_none());
        assert!(state.unrealized_pnl.is_none());
        assert_eq!(state.unpriced_tickers,vec!["BBCA".to_string()]);
        assert_eq!(state.participants[0].total_equity,None);
    }
    #[test]
    fn rejected_over_sell_over_budget_over_allocation_and_old_trade(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        assert!(trade(&mut db,a,b,"buy","overspend-a001",60,40,5_000,0,"2026-11-02").is_err());
        assert!(trade(&mut db,a,b,"sell","sell-none-0001",1,1,5_000,0,"2026-11-02").is_err());
        assert_eq!(trade_rows(&db).unwrap().len(),0);
        trade(&mut db,a,b,"buy","accepted-buy001",6,4,5_000,0,"2026-11-02").unwrap();
        assert!(trade(&mut db,a,b,"sell","oversell-b001",7,1,5_000,0,"2026-11-03").is_err());
        assert!(trade(&mut db,a,b,"buy","backdate-buy001",1,1,5_000,0,"2026-11-01").is_err());
        assert_eq!(trade_rows(&db).unwrap().len(),1);
        assert_eq!(overview(&db).unwrap().holdings.iter().map(|h|h.lots).sum::<i64>(),10);
    }
    #[test]
    fn cash_withdrawal_is_bounded_and_idempotent(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        let request=CashInput{request_id:"withdraw-idem-001".into(),participant_id:a,
            direction:"withdrawal".into(),amount:1_000_000,date:"2026-11-04".into(),
            note:"Test withdrawal".into()};
        let id=record_cash(&mut db,&request).unwrap();
        assert_eq!(id,record_cash(&mut db,&request).unwrap());
        assert_eq!(overview(&db).unwrap().cash_total,7_000_000);
        assert!(record_cash(&mut db,&CashInput{amount:6_000_000,
            request_id:"withdraw-too-much".into(),..request}).is_err());
        assert_eq!(cash_rows(&db).unwrap().len(),3);
    }
    #[test]
    fn reversal_preserves_trade_audit_and_replays_corrected_portfolio(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        let buy=trade(&mut db,a,b,"buy","original-buy-00001",6,4,5000,10000,"2026-11-02").unwrap();
        let sell=trade(&mut db,a,b,"sell","original-sell-0001",2,2,6000,4000,"2026-11-04").unwrap();
        assert!(reverse_last_trade(&mut db,buy,"Correct price and allocation").is_err());
        reverse_last_trade(&mut db,sell,"Correct sell quantity").unwrap();
        let after_sell=overview(&db).unwrap();
        assert_eq!(after_sell.trade_count,1);
        assert_eq!(after_sell.cash_total,2_990_000);
        assert_eq!(after_sell.realized_pnl,0);
        assert_eq!(after_sell.holdings.iter().map(|h|h.lots).sum::<i64>(),10);
        assert!(reverse_last_trade(&mut db,sell,"Try duplicate reversal").is_err());
        reverse_last_trade(&mut db,buy,"Correct original buy price").unwrap();
        let empty=overview(&db).unwrap();
        assert_eq!(empty.trade_count,0);
        assert_eq!(empty.cash_total,8_000_000);
        assert!(empty.holdings.is_empty());
        let actual_count:i64=db.query_row("SELECT COUNT(*) FROM investment_trades",[],|r|r.get(0)).unwrap();
        assert_eq!(actual_count,2); // immutable original rows retained
        assert_eq!(audit_rows(&db).unwrap().len(),2);
        let original_request=TradeInput{
          request_id:"original-buy-00001".into(),side:"buy".into(),ticker:"BBCA".into(),
          date:"2026-11-02".into(),price:5000,lots:10,fee:10000,note:String::new(),
          allocations:vec![AllocationInput{participant_id:a,lots:6},
                           AllocationInput{participant_id:b,lots:4}],
        };
        assert!(record_trade(&mut db,&original_request).is_err());
        trade(&mut db,a,b,"buy","corrected-buy-0001",6,4,5100,10000,"2026-11-02").unwrap();
        assert_eq!(overview(&db).unwrap().cost_basis_total,5_110_000);
    }
    #[test]
    fn eod_quote_overrides_older_manual_quote_but_never_overrides_newer_manual(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        trade(&mut db,a,b,"buy","eod-test-bbca01",6,4,5000,0,"2026-11-02").unwrap();
        record_quote(&db,&QuoteInput{ticker:"BBCA".into(),price:5100,
            as_of:"2026-11-03".into()}).unwrap();
        let initial=overview(&db).unwrap();
        assert_eq!(initial.market_value,Some(5_100_000));
        assert_eq!(initial.holdings[0].quote_source.as_deref(),Some("manual"));
        crate::investment_market::save_quote(&db,&crate::investment_market::EodQuote{
            ticker:"BBCA".into(),close:5500,date:"2026-11-04".into()
        }).unwrap();
        let updated=overview(&db).unwrap();
        assert_eq!(updated.market_value,Some(5_500_000));
        assert_eq!(updated.unrealized_pnl,Some(500_000));
        assert_eq!(updated.holdings[0].quote_source.as_deref(),Some("api_co_id"));
        let export=report_bytes(&db).unwrap();
        assert!(export.starts_with(b"PK\x03\x04"));
        std::fs::write("/tmp/pennyglide_eod_source_report_test.xlsx",&export).unwrap();
        record_quote(&db,&QuoteInput{ticker:"BBCA".into(),price:5600,
            as_of:"2026-11-05".into()}).unwrap();
        let later=overview(&db).unwrap();
        assert_eq!(later.market_value,Some(5_600_000));
        assert_eq!(later.holdings[0].quote_source.as_deref(),Some("manual"));
    }
    #[test]
    fn manual_quote_history_is_append_only_and_rejects_out_of_order_prices(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        trade(&mut db,a,b,"buy","quote-history-buy1",6,4,5_000,0,"2026-11-02").unwrap();
        record_quote(&db,&QuoteInput{ticker:"BBCA".into(),price:5_300,as_of:"2026-11-03".into()}).unwrap();
        record_quote(&db,&QuoteInput{ticker:"BBCA".into(),price:5_500,as_of:"2026-11-04".into()}).unwrap();
        assert!(record_quote(&db,&QuoteInput{ticker:"BBCA".into(),price:5_200,
            as_of:"2026-11-02".into()}).is_err());
        let historical:i64=db.query_row("SELECT COUNT(*) FROM investment_quote_history",[],
            |r|r.get(0)).unwrap();
        assert_eq!(historical,2);
        assert_eq!(overview(&db).unwrap().market_value,Some(5_500_000));
        let market_status:Option<(String,i64)>=db.query_row(
          "SELECT price_as_of,price_per_share FROM investment_quotes WHERE ticker='BBCA'",
          [],|r|Ok((r.get(0)?,r.get(1)?))).optional().unwrap();
        assert_eq!(market_status,Some(("2026-11-04".into(),5_500)));
    }
    #[test]
    fn correction_export_contains_audit_sheet_after_reversal(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        let buy=trade(&mut db,a,b,"buy","audit-export-buy1",6,4,5_000,0,"2026-11-02").unwrap();
        reverse_last_trade(&mut db,buy,"Correct transaction details").unwrap();
        let audit=audit_rows(&db).unwrap();
        assert_eq!(audit.len(),1);
        assert_eq!(audit[0].target_id,buy);
        assert!(db.query_row(
          "SELECT original_snapshot FROM investment_audit_events WHERE id=?1",
          [audit[0].id],|r|r.get::<_,String>(0)).unwrap().contains("Investor A"));
        let bytes=report_bytes(&db).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        std::fs::write("/tmp/pennyglide_investment_corrected_report.xlsx",&bytes).unwrap();
    }
    #[test]
    fn correction_rejects_insufficient_cash_and_remains_atomic(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        trade(&mut db,a,b,"buy","withdraw-test-buy",6,4,5000,0,"2026-11-02").unwrap();
        let last_fund:i64=db.query_row("SELECT MAX(id) FROM investment_cash_events",[],|r|r.get(0)).unwrap();
        assert!(reverse_last_cash(&mut db,last_fund,"Wrong investor funding").is_err());
        assert!(audit_rows(&db).unwrap().is_empty());
        assert_eq!(overview(&db).unwrap().cash_total,3_000_000);
        let last_trade:i64=db.query_row("SELECT MAX(id) FROM investment_trades",[],|r|r.get(0)).unwrap();
        reverse_last_trade(&mut db,last_trade,"Cancel incorrect trade").unwrap();
        reverse_last_cash(&mut db,last_fund,"Correct second investor funding").unwrap();
        assert_eq!(overview(&db).unwrap().cash_total,5_000_000);
        assert_eq!(cash_rows(&db).unwrap().len(),1);
        let reused=CashInput{request_id:"fund-00000002".into(),participant_id:b,
            direction:"contribution".into(),amount:3_000_000,
            date:"2026-11-01".into(),note:String::new()};
        assert!(record_cash(&mut db,&reused).is_err());
        assert_eq!(audit_rows(&db).unwrap().len(),2);
    }
    #[test]
    fn full_sale_removes_basis_and_preserves_realized_pnl(){
        let(mut db,a,b)=fixture();funds(&mut db,a,b);
        trade(&mut db,a,b,"buy","buy-before-sale1",6,4,5_000,0,"2026-11-02").unwrap();
        trade(&mut db,a,b,"sell","sell-entire-pos",6,4,4_000,0,"2026-11-03").unwrap();
        let state=overview(&db).unwrap();
        assert_eq!(state.holdings.len(),0);
        assert_eq!(state.cost_basis_total,0);
        assert_eq!(state.realized_pnl,-1_000_000);
        assert_eq!(state.cash_total,7_000_000);
        assert_eq!(state.market_value,Some(0));
    }
}


#[cfg(test)]
mod xlsx_tests{
    use super::*;
    #[test]
    fn structured_xlsx_snapshot_is_real_zip_and_safe_when_no_positions(){
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        db.execute("INSERT INTO investment_accounts(id,broker_code,account_type,updated_at) \
            VALUES(1,'XC','personal','2026-11-01')",[]).unwrap();
        let bytes=report_bytes(&db).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        assert!(bytes.len()>8000);
        std::fs::write("/tmp/pennyglide_investment_report_test.xlsx",&bytes).unwrap();
    }
}
// Excel snapshot export. The figures derive from the same authoritative
// internal ledger used in the UI. This is NOT a regulated audited statement.
use axum::{body::Body,http::{header,HeaderMap,HeaderValue},response::{IntoResponse,Response}};
use rust_xlsxwriter::{ExcelDateTime,Format,FormatAlign,Workbook,Worksheet,XlsxError};

fn xlsx_error(_:XlsxError)->ApiError{
    ApiError(StatusCode::INTERNAL_SERVER_ERROR,"Could not generate the local Excel report".into())
}
impl From<XlsxError> for ApiError {
    fn from(error:XlsxError)->Self{xlsx_error(error)}
}
pub(crate) fn excel_title(ws:&mut Worksheet,title:&str,subtitle:&str,last_col:u16)->Result<(),XlsxError>{
    let heading=Format::new().set_background_color("#12243C").set_font_color("#FFFFFF")
        .set_font_size(17).set_bold().set_align(FormatAlign::Left);
    let sub=Format::new().set_font_color("#526278").set_font_size(10);
    ws.merge_range(0,0,1,last_col,title,&heading)?;
    ws.merge_range(2,0,2,last_col,subtitle,&sub)?;
    ws.set_row_height(0,24)?;
    ws.set_row_height(1,24)?;
    ws.set_row_height(2,23)?;
    ws.set_zoom(90);
    ws.set_header("&CPENNYGLIDE | LAPORAN INTERNAL");
    ws.set_footer("&LPennyglide - Internal only&RHalaman &P dari &N");
    Ok(())
}
pub(crate) fn excel_headers(ws:&mut Worksheet,row:u32,values:&[&str])->Result<(),XlsxError>{
    let fmt=Format::new().set_background_color("#203D5F").set_font_color("#FFFFFF")
        .set_bold().set_font_size(10).set_text_wrap()
        .set_align(FormatAlign::Center);
    for(col,val)in values.iter().enumerate(){
        ws.write_string_with_format(row,col as u16,*val,&fmt)?;
    }
    ws.set_row_height(row,32)?;
    Ok(())
}
pub(crate) fn excel_text(ws:&mut Worksheet,row:u32,col:u16,value:&str)->Result<(),XlsxError>{
    let fmt=Format::new().set_font_color("#263348").set_font_size(10);
    ws.write_string_with_format(row,col,value,&fmt)?;Ok(())
}
pub(crate) fn excel_money(ws:&mut Worksheet,row:u32,col:u16,amount:i64)->Result<(),XlsxError>{
    let fmt=Format::new().set_num_format(r#""Rp" #,##0;[Red]("Rp" #,##0);"-""#)
        .set_font_color("#263348").set_align(FormatAlign::Right);
    ws.write_number_with_format(row,col,amount as f64,&fmt)?;Ok(())
}
pub(crate) fn excel_integer(ws:&mut Worksheet,row:u32,col:u16,value:i64)->Result<(),XlsxError>{
    let fmt=Format::new().set_num_format("#,##0;[Red](#,##0);-")
        .set_align(FormatAlign::Right);
    ws.write_number_with_format(row,col,value as f64,&fmt)?;Ok(())
}
pub(crate) fn excel_date(ws:&mut Worksheet,row:u32,col:u16,date:&str)->Result<(),XlsxError>{
    let parsed=ExcelDateTime::parse_from_str(date)?;
    let fmt=Format::new().set_num_format("dd mmm yyyy");
    ws.write_datetime_with_format(row,col,&parsed,&fmt)?;Ok(())
}
pub(crate) fn excel_optional_money(ws:&mut Worksheet,row:u32,col:u16,value:Option<i64>)
    ->Result<(),XlsxError>{
    if let Some(amount)=value{excel_money(ws,row,col,amount)}
    else{excel_text(ws,row,col,"N/A — belum ada harga")}
}
fn report_bytes(db:&Connection)->ApiResult<Vec<u8>>{
    personal_account(db)?;
    let overview=overview(db)?;
    let trades=trade_rows(db)?;
    let cash_events=cash_rows(db)?;
    let opening_positions=opening_position_rows(db)?;
    let opening_cash=opening_cash_rows(db)?;
    let opening_audit=opening_audit_rows(db)?;
    let audit=audit_rows(db)?;
    let quote_events={
        let mut stmt=db.prepare(
            "SELECT ticker,price_per_share,price_as_of,'manual' as source,recorded_at
             FROM investment_quote_history
             UNION ALL
             SELECT ticker,price_per_share,price_as_of,'api_co_id' as source,received_at
             FROM investment_eod_quote_history
             ORDER BY recorded_at DESC,price_as_of DESC")?;
        let rows=stmt.query_map([],|r|Ok((
            r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,
            r.get::<_,String>(3)?,r.get::<_,String>(4)?
        )))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let now=Utc::now().format("%d %b %Y · %H:%M UTC").to_string();
    let account:Option<String>=db.query_row(
        "SELECT broker_code FROM investment_accounts WHERE id=1",[],|r|r.get(0)).optional()?;
    let broker=account.unwrap_or_else(||"XC".to_owned());
    let mut wb=Workbook::new();
    let subtitle=format!("Tanggal laporan: {now} | Broker: {broker} | IDR | CATATAN INTERNAL — BELUM DIAUDIT");
    {
        let ws=wb.add_worksheet();ws.set_name("Ringkasan")?;
        excel_title(ws,"LAPORAN POSISI INVESTASI BERSAMA",&subtitle,8)?;
        ws.set_column_width(0,35)?;ws.set_column_width(1,24)?;
        for col in 2..=8{ws.set_column_width(col,16)?;}
        excel_headers(ws,4,&["POSISI AKUN","NILAI / STATUS"])?;
        let notes=[
            ("Jumlah peserta",Some(overview.participants.len() as i64),false),
            ("Jumlah transaksi beli/jual",Some(overview.trade_count as i64),false),
            ("Kas virtual gabungan (IDR)",Some(overview.cash_total),true),
            ("Sisa cost basis saham (IDR)",Some(overview.cost_basis_total),true),
            ("Nilai pasar posisi (IDR)",overview.market_value,true),
            ("P/L belum direalisasi (IDR)",overview.unrealized_pnl,true),
            ("P/L sudah direalisasi (IDR)",Some(overview.realized_pnl),true),
            ("Ekuitas portofolio simulasi (IDR)",overview.equity_total,true),
        ];
        for(i,(label,value,money))in notes.iter().enumerate(){
            let row=5+i as u32;
            excel_text(ws,row,0,label)?;
            if *money{excel_optional_money(ws,row,1,*value)?;}
            else{excel_integer(ws,row,1,value.unwrap_or(0))?;}
            ws.set_row_height(row,23)?;
        }
        let note=Format::new().set_background_color("#ECF2F7")
            .set_font_color("#34445A").set_text_wrap().set_font_size(10);
        ws.merge_range(15,0,17,8,
            "Sumber data: pencatatan internal Pennyglide. Kuotasi pasar berasal dari harga MANUAL atau EOD penyedia yang dikonfigurasi; bukan harga real-time BEI. Nilai pasar/ekuitas ditampilkan N/A apabila ada ticker yang belum memiliki harga. Total aset gabungan bukan otomatis kekayaan pribadi pemegang rekening.",
            &note)?;
        ws.merge_range(19,0,20,8,
            "LAPORAN INTERNAL — bukan laporan audit, konfirmasi resmi sekuritas, bukti kepemilikan efek pihak lain, atau pengesahan pengelolaan dana pihak ketiga.",
            &note)?;
        ws.set_freeze_panes(5,0)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Per Investor")?;
        excel_title(ws,"RINGKASAN POSISI PER INVESTOR",&subtitle,7)?;
        for(col,width)in [12.,28.,22.,23.,23.,25.,24.,23.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["ID","Alias peserta","Kas virtual (IDR)","Cost basis (IDR)",
            "Nilai pasar (IDR)","P/L belum realisasi (IDR)","P/L realisasi (IDR)","Ekuitas (IDR)"])?;
        for(i,person)in overview.participants.iter().enumerate(){
            let row=6+i as u32;
            excel_integer(ws,row,0,person.id)?;
            excel_text(ws,row,1,&person.name)?;
            excel_money(ws,row,2,person.cash_balance)?;
            excel_money(ws,row,3,person.remaining_cost_basis)?;
            excel_optional_money(ws,row,4,person.market_value)?;
            excel_optional_money(ws,row,5,person.unrealized_pnl)?;
            excel_money(ws,row,6,person.realized_pnl)?;
            excel_optional_money(ws,row,7,person.total_equity)?;
        }
        if !overview.participants.is_empty(){
            ws.autofilter(5,0,5+overview.participants.len() as u32,7)?;
        }
        ws.set_freeze_panes(6,2)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Kepemilikan")?;
        excel_title(ws,"RINCIAN LOT DAN POSISI SAHAM",&subtitle,11)?;
        for(col,width)in [27.,14.,12.,15.,22.,22.,21.,23.,25.,23.,21.,21.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["Peserta","Ticker","Lot","Lembar","Cost basis (IDR)",
            "Harga rata-rata (IDR/lembar)","Harga pasar manual (IDR/lembar)",
            "Nilai pasar (IDR)","P/L belum realisasi (IDR)",
            "P/L realisasi ticker (IDR)","Tanggal harga","Sumber harga"])?;
        for(i,h)in overview.holdings.iter().enumerate(){
            let row=6+i as u32;
            excel_text(ws,row,0,&h.participant)?;
            excel_text(ws,row,1,&h.ticker)?;
            excel_integer(ws,row,2,h.lots)?;
            excel_integer(ws,row,3,h.shares)?;
            excel_money(ws,row,4,h.cost_basis)?;
            // A displayed rounded average is informational only. All calculations
            // are carried out from exact integer remaining cost basis.
            let avg=Format::new().set_num_format(r#""Rp" #,##0.00;[Red]("Rp" #,##0.00);"-""#);
            ws.write_number_with_format(row,5,h.average_price,&avg)?;
            excel_optional_money(ws,row,6,h.quote)?;
            excel_optional_money(ws,row,7,h.market_value)?;
            excel_optional_money(ws,row,8,h.unrealized_pnl)?;
            excel_money(ws,row,9,h.realized_pnl)?;
            if let Some(date)=&h.quote_date{excel_date(ws,row,10,date)?;}
            else{excel_text(ws,row,10,"Belum ada")?;}
            excel_text(ws,row,11,h.quote_source.as_deref().unwrap_or("Belum ada"))?;
        }
        if !overview.holdings.is_empty(){ws.autofilter(5,0,5+overview.holdings.len() as u32,11)?;}
        ws.set_freeze_panes(6,2)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Per Ticker")?;
        excel_title(ws,"REKAP KEPEMILIKAN PER PERUSAHAAN",&subtitle,9)?;
        for(col,width)in [17.,17.,19.,20.,26.,26.,26.,23.,21.,20.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["Ticker","Total lot","Total lembar","Jumlah investor",
            "Cost basis (IDR)","Nilai pasar (IDR)","P/L belum realisasi (IDR)",
            "Harga per lembar (IDR)","Tanggal harga","Sumber harga"])?;
        let mut groups:BTreeMap<String,(i64,i64,i64,i64,Option<i64>,Option<i64>,Option<i64>,Option<String>,Option<String>)>
            =BTreeMap::new();
        for h in &overview.holdings{
            let entry=groups.entry(h.ticker.clone()).or_insert(
                (0,0,0,0,Some(0),Some(0),h.quote,h.quote_date.clone(),h.quote_source.clone()));
            entry.0+=h.lots;
            entry.1+=h.shares;
            entry.2+=1;
            entry.3=entry.3.checked_add(h.cost_basis)
                .ok_or_else(||invalid("Group basis overflow"))?;
            entry.4=match(entry.4,h.market_value){
                (Some(a),Some(b))=>a.checked_add(b),
                _=>None,
            };
            entry.5=match(entry.5,h.unrealized_pnl){
                (Some(a),Some(b))=>a.checked_add(b),
                _=>None,
            };
        }
        for(i,(ticker,(lots,shares,owners,basis,market,pnl,price,price_date,price_source)))
            in groups.iter().enumerate(){
            let row=6+i as u32;
            excel_text(ws,row,0,ticker)?;
            excel_integer(ws,row,1,*lots)?;
            excel_integer(ws,row,2,*shares)?;
            excel_integer(ws,row,3,*owners)?;
            excel_money(ws,row,4,*basis)?;
            excel_optional_money(ws,row,5,*market)?;
            excel_optional_money(ws,row,6,*pnl)?;
            excel_optional_money(ws,row,7,*price)?;
            if let Some(date)=price_date{excel_date(ws,row,8,date)?;}
            else{excel_text(ws,row,8,"Belum ada")?;}
            excel_text(ws,row,9,price_source.as_deref().unwrap_or("Belum ada"))?;
        }
        if !groups.is_empty(){ws.autofilter(5,0,5+groups.len() as u32,9)?;}
        ws.set_freeze_panes(6,1)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Riwayat Transaksi")?;
        excel_title(ws,"JURNAL TRANSAKSI SAHAM",&subtitle,9)?;
        for(col,width)in [19.,14.,16.,13.,23.,20.,24.,25.,43.,12.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["Tanggal","Ticker","Sisi","Lot","Harga/lembar (IDR)",
            "Fee (IDR)","Gross (IDR)","Kas termasuk fee (IDR)","Catatan","ID"])?;
        for(i,t)in trades.iter().enumerate(){
            let row=6+i as u32;
            excel_date(ws,row,0,&t.date)?;
            excel_text(ws,row,1,&t.ticker)?;
            excel_text(ws,row,2,if t.side=="buy"{"BELI"}else{"JUAL"})?;
            excel_integer(ws,row,3,t.lots)?;
            excel_money(ws,row,4,t.price)?;
            excel_money(ws,row,5,t.fee)?;
            let gross=mul(mul(t.lots,LOT_SIZE)?,t.price)?;
            excel_money(ws,row,6,gross)?;
            excel_money(ws,row,7,if t.side=="buy"{gross+t.fee}else{gross-t.fee})?;
            excel_text(ws,row,8,&t.note)?;
            excel_integer(ws,row,9,t.id)?;
        }
        if !trades.is_empty(){ws.autofilter(5,0,5+trades.len() as u32,9)?;}
        ws.set_freeze_panes(6,2)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Alokasi Lot")?;
        excel_title(ws,"ALOKASI TRANSAKSI PER PESERTA",&subtitle,9)?;
        for(col,width)in [14.,20.,15.,13.,28.,13.,14.,20.,24.,24.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["ID transaksi","Tanggal","Ticker","Sisi","Peserta",
            "Lot","Lembar","Fee alokasi (IDR)","Basis terjual (IDR)","Realized P/L (IDR)"])?;
        let mut idx=0u32;
        for t in &trades{
            for allocation in &t.allocations{
                let row=6+idx;idx+=1;
                excel_integer(ws,row,0,t.id)?;
                excel_date(ws,row,1,&t.date)?;
                excel_text(ws,row,2,&t.ticker)?;
                excel_text(ws,row,3,if t.side=="buy"{"BELI"}else{"JUAL"})?;
                excel_text(ws,row,4,&allocation.participant)?;
                excel_integer(ws,row,5,allocation.lots)?;
                excel_integer(ws,row,6,allocation.lots*LOT_SIZE)?;
                excel_money(ws,row,7,allocation.fee)?;
                excel_money(ws,row,8,allocation.released_basis)?;
                excel_money(ws,row,9,allocation.realized_pnl)?;
            }
        }
        if idx>0{ws.autofilter(5,0,5+idx,9)?;}
        ws.set_freeze_panes(6,4)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Mutasi Modal")?;
        excel_title(ws,"JURNAL KONTRIBUSI DAN PENARIKAN",&subtitle,5)?;
        for(col,width)in [18.,27.,19.,24.,44.,15.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["Tanggal","Peserta","Jenis","Mutasi kas virtual (IDR)",
            "Catatan","ID"])?;
        for(i,e)in cash_events.iter().enumerate(){
            let row=6+i as u32;
            excel_date(ws,row,0,&e.date)?;
            excel_text(ws,row,1,&e.participant)?;
            excel_text(ws,row,2,if e.direction=="contribution"{"SETORAN"}else{"PENARIKAN"})?;
            excel_money(ws,row,3,if e.direction=="contribution"{e.amount}else{-e.amount})?;
            excel_text(ws,row,4,&e.note)?;
            excel_integer(ws,row,5,e.id)?;
        }
        if !cash_events.is_empty(){
            ws.autofilter(5,0,5+cash_events.len() as u32,5)?;
            let last=6+cash_events.len() as u32;
            let label=Format::new().set_background_color("#DCE8F1").set_bold();
            ws.write_string_with_format(last,2,"TOTAL MUTASI",&label)?;
            let money=Format::new().set_background_color("#DCE8F1").set_bold()
                .set_num_format(r#""Rp" #,##0;[Red]("Rp" #,##0);"-""#);
            ws.write_formula_with_format(last,3,
                rust_xlsxwriter::Formula::new(format!("=SUM(D7:D{})",last)),&money)?;
        }
        ws.set_freeze_panes(6,2)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Riwayat Harga")?;
        excel_title(ws,"RIWAYAT SUMBER HARGA SAHAM",&subtitle,5)?;
        for(col,width)in [16.,22.,27.,20.,20.,32.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["Ticker","Tanggal harga","Harga/lembar IDR",
            "Sumber","Klasifikasi","Diterima (UTC)"])?;
        for(i,(ticker,price,date,source,received))in quote_events.iter().enumerate(){
            let row=6+i as u32;
            excel_text(ws,row,0,ticker)?;
            excel_date(ws,row,1,date)?;
            excel_money(ws,row,2,*price)?;
            excel_text(ws,row,3,source)?;
            excel_text(ws,row,4,if source=="manual"{"Manual"}else{"End of Day"})?;
            excel_text(ws,row,5,received)?;
        }
        if !quote_events.is_empty(){ws.autofilter(5,0,5+quote_events.len() as u32,5)?;}
        ws.set_freeze_panes(6,1)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Posisi Awal")?;
        excel_title(ws,"SALDO AWAL POSISI SAHAM DAN KAS SEKURITAS",&subtitle,7)?;
        for(col,width)in [18.,21.,21.,25.,13.,22.,24.,48.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["Jenis","Tanggal","Ticker / sumber",
            "Investor","Lot","Rata-rata beli (IDR/lembar)",
            "Basis / kas (IDR)","Catatan"])?;
        let fmt=Format::new().set_num_format(r#""Rp" #,##0.00;[Red]("Rp" #,##0.00);"-""#);
        let mut index=0u32;
        for entry in &opening_positions{
            if entry.allocations.is_empty(){
                let row=6+index;index+=1;
                excel_text(ws,row,0,"POSISI SAHAM")?;
                excel_date(ws,row,1,&entry.date)?;
                excel_text(ws,row,2,&entry.ticker)?;
                excel_text(ws,row,3,"BELUM TERALOKASI")?;
                excel_integer(ws,row,4,entry.lots)?;
                ws.write_number_with_format(row,5,entry.average_buy,&fmt)?;
                excel_money(ws,row,6,entry.cost_basis)?;
                excel_text(ws,row,7,&entry.note)?;
            }
            for a in &entry.allocations{
                let row=6+index;index+=1;
                excel_text(ws,row,0,"POSISI SAHAM")?;
                excel_date(ws,row,1,&entry.date)?;
                excel_text(ws,row,2,&entry.ticker)?;
                excel_text(ws,row,3,&a.participant)?;
                excel_integer(ws,row,4,a.lots)?;
                ws.write_number_with_format(row,5,entry.average_buy,&fmt)?;
                excel_money(ws,row,6,a.cost_basis)?;
                excel_text(ws,row,7,&entry.note)?;
            }
        }
        for entry in &opening_cash{
            let row=6+index;index+=1;
            excel_text(ws,row,0,"SALDO RDN")?;
            excel_date(ws,row,1,&entry.date)?;
            excel_text(ws,row,2,"Kas sekuritas")?;
            excel_text(ws,row,3,&entry.participant)?;
            excel_money(ws,row,6,entry.amount)?;
            excel_text(ws,row,7,&entry.note)?;
        }
        if index>0{ws.autofilter(5,0,5+index,7)?;}
        ws.set_freeze_panes(6,4)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Audit Koreksi")?;
        excel_title(ws,"JEJAK AUDIT KOREKSI TRANSAKSI",&subtitle,5)?;
        for (col,width) in [12.,27.,23.,20.,58.,19.].iter().enumerate(){
            ws.set_column_width(col as u16,*width)?;
        }
        excel_headers(ws,5,&["ID Audit","Waktu direkam (UTC)","Jenis koreksi",
            "ID transaksi asal","Alasan operator","Status"])?;
        for(i,event) in audit.iter().enumerate(){
            let row=6+i as u32;
            excel_integer(ws,row,0,event.id)?;
            excel_text(ws,row,1,&event.recorded_at)?;
            excel_text(ws,row,2,if event.event_type=="reverse_trade"{
                "Pembatalan transaksi saham"
            }else{"Pembatalan mutasi modal"})?;
            excel_integer(ws,row,3,event.target_id)?;
            excel_text(ws,row,4,&event.reason)?;
            excel_text(ws,row,5,"DIBATALKAN")?;
        }
        for(i,event)in opening_audit.iter().enumerate(){
            let row=6+audit.len() as u32+i as u32;
            excel_integer(ws,row,0,event.id)?;
            excel_text(ws,row,1,&event.recorded_at)?;
            excel_text(ws,row,2,if event.event_type=="reverse_opening_position"{
                "Pembatalan posisi saham awal"
            }else{"Pembatalan saldo kas awal"})?;
            excel_integer(ws,row,3,event.target_id)?;
            excel_text(ws,row,4,&event.reason)?;
            excel_text(ws,row,5,"DIBATALKAN")?;
        }
        let audit_len=audit.len()+opening_audit.len();
        if audit_len>0{ws.autofilter(5,0,5+audit_len as u32,5)?;}
        ws.set_freeze_panes(6,2)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Catatan Laporan")?;
        excel_title(ws,"CATATAN DAN BATASAN LAPORAN",&subtitle,6)?;
        ws.set_column_width(0,4)?;
        for col in 1..=6{ws.set_column_width(col,20)?;}
        let notes=[
            ("01 · Ruang lingkup","Laporan hanya menggambarkan catatan internal yang dimasukkan secara manual. Tidak ada sinkronisasi login Ajaib, order bursa, pergerakan RDN, atau pemeriksaan otomatis rekening."),
            ("02 · Status kepemilikan","Rekening sekuritas secara legal terdaftar atas nama pemegang akun. Alokasi internal kepada peserta tidak membuktikan hak kepemilikan resmi pada KSEI atau menyatakan pengelolaan dana bersama telah memperoleh persetujuan."),
            ("03 · Pengakuan transaksi","Saldo awal kas sekuritas dan posisi saham merupakan snapshot manual terpisah, bukan setoran, penarikan, atau transaksi BUY. Transaksi berikutnya adalah salinan catatan operator, bukan konfirmasi resmi broker."),
            ("04 · Metode cost basis","Average cost tertimbang per peserta dan ticker. Biaya pembelian dialokasikan ke cost basis, biaya penjualan mengurangi hasil penjualan; jumlah alokasi lot harus tepat sama dengan lot transaksi."),
            ("05 · Harga pasar","Harga dapat berupa MANUAL atau EOD dari penyedia data opsional, semuanya disertai tanggal. Harga EOD hanya diaktifkan setelah API key serta hak penggunaan dikonfirmasi. Jika ticker belum memiliki harga, nilai pasar dan unrealized P/L adalah N/A."),
            ("06 · Rekonsiliasi","Perlu pencocokan periodik ke laporan transaksi, posisi dan kas yang diterbitkan broker. Tidak ada koneksi langsung atau rekonsiliasi otomatis dalam versi ini."),
            ("07 · Sumber dan mata uang","Mata uang IDR. 1 lot saham IDX diasumsikan setara 100 lembar; tidak mendukung corporate action dan dividen pada tahap ini."),
            ("08 · Klasifikasi laporan","Ini laporan manajemen internal, bukan laporan keuangan audited, bukan SAK umum, bukan konfirmasi kustodian, dan tidak boleh digunakan untuk menyatakan nilai investasi pihak lain secara resmi."),
            ("09 · Koreksi dan audit","Pembatalan transaksi aktif terakhir ditulis pada jurnal audit, transaksi asal tidak dihapus. Catatan audit mencakup alasan koreksi. Masukkan ulang data perbaikan sebagai transaksi baru. Audit aplikasi lokal tidak bersifat anti-tamper atau audit eksternal."),
            ("10 · Harga EOD","EOD otomatis opsional hanya dipakai saat key vendor dan hak penggunaan data telah dikonfirmasi. Sumber dan riwayat harga ditampilkan; harga mungkin tertunda atau stale. Tidak ada jaminan feed real-time."),
        ];
        let section=Format::new().set_background_color("#E4EDF4").set_font_color("#19324D").set_bold();
        let body=Format::new().set_text_wrap().set_font_color("#3C4B5F").set_font_size(10);
        for(i,(name,description))in notes.iter().enumerate(){
            let row=5+i as u32*4;
            ws.merge_range(row,1,row,6,name,&section)?;
            ws.merge_range(row+1,1,row+3,6,description,&body)?;
            ws.set_row_height(row,24)?;
            for r in row+1..=row+3{ws.set_row_height(r,24)?;}
        }
        ws.set_freeze_panes(5,0)?;
    }
    wb.save_to_buffer().map_err(xlsx_error)
}
pub async fn export_report(State(s):State<AppState>)->ApiResult<Response>{
    let bytes={
        let db=lock(&s)?;
        report_bytes(&db)?
    };
    let filename=format!("Pennyglide_Laporan_Investasi_{}.xlsx",
        Local::now().format("%Y%m%d"));
    let mut headers=HeaderMap::new();
    headers.insert(header::CONTENT_TYPE,HeaderValue::from_static(
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"));
    headers.insert(header::CONTENT_DISPOSITION,HeaderValue::from_str(&format!(
        "attachment; filename=\"{filename}\"")).map_err(|_|invalid("Invalid export file name"))?);
    headers.insert(header::CACHE_CONTROL,HeaderValue::from_static("no-store"));
    Ok((headers,Body::from(bytes)).into_response())
}
