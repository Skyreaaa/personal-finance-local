//! Read-only broker catalogue and local personal-account selection.
//! A broker selector does not grant trading access or legal permission to pool funds.
use crate::{invalid,lock,setting,ApiError,ApiResult,AppState};
use axum::{extract::State,http::StatusCode,Json};
use rusqlite::{params,Connection,OptionalExtension};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};

const OJK_DIRECTORY:&str="https://ojk.go.id/id/kanal/pasar-modal/data-dan-statistik/data-perusahaan-efek/default.aspx";
const IDX_REFERENCE:&str="https://www.idx.co.id/Media/i2zln2nc/ds_261102.pdf";
// Selected brokerage companies named in OJK and IDX publications. This is
// a curated snapshot, not a live licence verification or a complete directory.
#[derive(Clone,Copy,Serialize)]
struct Broker {
    code:&'static str,
    name:&'static str,
    legal_name:&'static str,
}
const BROKERS:&[Broker]=&[
    Broker{code:"XC",name:"Ajaib",legal_name:"PT Ajaib Sekuritas Asia"},
    Broker{code:"XL",name:"Stockbit",legal_name:"PT Stockbit Sekuritas Digital"},
    Broker{code:"CC",name:"Mandiri Sekuritas",legal_name:"PT Mandiri Sekuritas"},
    Broker{code:"YP",name:"Mirae Asset",legal_name:"PT Mirae Asset Sekuritas Indonesia"},
    Broker{code:"PD",name:"Indo Premier",legal_name:"PT Indo Premier Sekuritas"},
    Broker{code:"SQ",name:"BCA Sekuritas",legal_name:"PT BCA Sekuritas"},
    Broker{code:"NI",name:"BNI Sekuritas",legal_name:"PT BNI Sekuritas"},
    Broker{code:"OD",name:"BRI Danareksa",legal_name:"PT BRI Danareksa Sekuritas"},
    Broker{code:"YU",name:"CGS International",legal_name:"PT CGS International Sekuritas Indonesia"},
    Broker{code:"ZP",name:"Maybank Sekuritas",legal_name:"PT Maybank Sekuritas Indonesia"},
    Broker{code:"DH",name:"Sinarmas Sekuritas",legal_name:"PT Sinarmas Sekuritas"},
    Broker{code:"KK",name:"Phillip Sekuritas",legal_name:"PT Phillip Sekuritas Indonesia"},
];
fn broker_by_code(code:&str)->Option<Broker>{
    BROKERS.iter().copied().find(|broker|broker.code==code)
}
fn has_investment_records(db:&Connection)->ApiResult<bool>{
    let count:i64=db.query_row(
        "SELECT (SELECT COUNT(*) FROM investment_trades) +
                (SELECT COUNT(*) FROM investment_cash_events) +
                (SELECT COUNT(*) FROM investment_opening_positions) +
                (SELECT COUNT(*) FROM investment_opening_cash) +
                (SELECT COUNT(*) FROM investment_pool_cash_baseline) +
                (SELECT COUNT(*) FROM investment_pool_dividends) +
                (SELECT COUNT(*) FROM investment_pool_reinvestments)",
        [],|r|r.get(0))?;
    Ok(count>0)
}
fn selection(db:&Connection)->ApiResult<Value>{
    let saved=db.query_row(
        "SELECT broker_code FROM investment_accounts WHERE id=1",
        [],|row|row.get::<_,String>(0)).optional()?;
    let code=saved.as_deref().unwrap_or("XC");
    let broker=broker_by_code(code).ok_or_else(||ApiError(
        StatusCode::CONFLICT,"Saved broker no longer appears in the curated catalogue. Contact support.".into()
    ))?;
    let personal=setting(db,"data_mode")?.as_deref()==Some("personal");
    let editable=personal&&!has_investment_records(db)?;
    Ok(json!({
        "broker_code":broker.code,"broker_name":broker.name,
        "legal_name":broker.legal_name,"selected_by_user":saved.is_some(),
        "editable":editable,"account_type":"personal",
        "connection_status":"not_connected",
        "has_live_broker_connection":false,
    }))
}
pub async fn list_brokers()->Json<Value>{
    Json(json!({
        "brokers":BROKERS,
        "default_broker_code":"XC",
        "curated_as_of":"2026-11-02",
        "sources":[OJK_DIRECTORY,IDX_REFERENCE],
        "disclaimer":"Curated from public OJK/IDX records, not a live licence check. Confirm current status and broker terms before using real money.",
    }))
}
pub async fn get_account(State(s):State<AppState>)->ApiResult<Json<Value>>{
    let db=lock(&s)?;Ok(Json(selection(&db)?))
}
#[derive(Deserialize)]
pub struct BrokerChoice{broker_code:String}
fn choose_broker(db:&Connection,code:&str)->ApiResult<Value>{
    let broker=broker_by_code(code).ok_or_else(||invalid("Select a brokerage listed in the catalogue"))?;
    if setting(db,"data_mode")?.as_deref()!=Some("personal"){
        return Err(ApiError(StatusCode::CONFLICT,"Broker selection can only be saved in personal mode.".into()))
    }
    let selected=selection(db)?;
    if selected["broker_code"]==broker.code && selected["selected_by_user"]==true {
        return Ok(selected)
    }
    if has_investment_records(db)?{
        return Err(ApiError(StatusCode::CONFLICT,
            "Broker cannot be changed after recorded trades or opening positions/cash. Reconcile or use a separate account.".into()))
    }
    db.execute(
        "INSERT INTO investment_accounts(id,broker_code,account_type,updated_at) \
         VALUES(1,?1,'personal',?2) \
         ON CONFLICT(id) DO UPDATE SET broker_code=excluded.broker_code,updated_at=excluded.updated_at",
        params![broker.code,chrono::Utc::now().to_rfc3339()]
    )?;
    selection(db)
}
pub async fn save_account(State(s):State<AppState>,Json(choice):Json<BrokerChoice>)->ApiResult<Json<Value>>{
    let db=lock(&s)?;Ok(Json(choose_broker(&db,&choice.broker_code)?))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn curated_broker_codes_are_unique_and_default_to_ajaib(){
        let mut seen=std::collections::BTreeSet::new();
        for broker in BROKERS {assert!(seen.insert(broker.code));}
        let ajaib=broker_by_code("XC").unwrap();
        assert_eq!(ajaib.legal_name,"PT Ajaib Sekuritas Asia");
        assert!(broker_by_code("UNKNOWN").is_none());
    }
    #[test]
    fn personal_selection_is_persisted_without_credentials_or_orders(){
        let db=Connection::open_in_memory().unwrap();crate::initialize(&db).unwrap();
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        assert_eq!(selection(&db).unwrap()["broker_code"],"XC");
        assert_eq!(selection(&db).unwrap()["selected_by_user"],false);
        let stored=choose_broker(&db,"PD").unwrap();
        assert_eq!(stored["broker_code"],"PD");
        assert_eq!(stored["selected_by_user"],true);
        assert_eq!(stored["connection_status"],"not_connected");
        assert_eq!(selection(&db).unwrap()["broker_code"],"PD");
        assert!(choose_broker(&db,"unlisted").is_err());
        assert_eq!(selection(&db).unwrap()["broker_code"],"PD");
        // Brokerage preference must not create, erase or edit any personal
        // transactions. Demo fixture contains pre-seeded transactions.
        let ledger_rows:i64=db.query_row("SELECT COUNT(*) FROM transactions",[],|r|r.get(0)).unwrap();
        assert_eq!(ledger_rows,13);
    }

    #[test]
    fn broker_is_locked_after_an_opening_snapshot_without_any_trades(){
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        choose_broker(&db,"XC").unwrap();
        db.execute(
            "INSERT INTO investment_participants(name,created_at)
             VALUES('Investor A','2026-11-01T00:00:00Z')",[]).unwrap();
        db.execute(
            "INSERT INTO investment_opening_cash
             (request_id,participant_id,as_of,amount,note,recorded_at)
             VALUES('opening-test-cash-1',1,'2026-11-01',100000,'','2026-11-01T00:00:00Z')",
            []).unwrap();
        assert_eq!(selection(&db).unwrap()["editable"],false);
        assert!(choose_broker(&db,"PD").is_err());
        assert_eq!(selection(&db).unwrap()["broker_code"],"XC");
    }
    #[test]
    fn demo_cannot_save_personal_brokerage_selection(){
        let db=Connection::open_in_memory().unwrap();crate::initialize(&db).unwrap();
        assert!(choose_broker(&db,"XC").is_err());
    }
}
