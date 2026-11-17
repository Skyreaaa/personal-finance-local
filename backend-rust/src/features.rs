//! Persisted, opt-in workspace features. Disabled modules retain their data.
use crate::{lock,setting,ApiError,ApiResult,AppState};
use axum::{
    extract::{Request,State},
    http::StatusCode,
    middleware::Next,
    response::Response,
    Json,
};
use rusqlite::{params,Connection,OptionalExtension};
use serde::{Deserialize,Serialize};

pub(crate) const INVESTMENTS_FLAG:&str="investments_enabled";
pub(crate) fn investments_enabled(db:&Connection)->rusqlite::Result<bool>{
    let value:Option<String>=db.query_row(
        "SELECT value FROM settings WHERE key=?1",
        [INVESTMENTS_FLAG],|row|row.get(0)).optional()?;
    // No existing preferences means OFF, even if legacy investment records exist.
    Ok(value.as_deref()==Some("true"))
}
fn personal(db:&Connection)->ApiResult<bool>{
    Ok(setting(db,"data_mode")?.as_deref()==Some("personal"))
}
#[derive(Debug,Serialize)]
pub struct InvestmentFeature {
    enabled:bool,
    can_enable:bool,
    data_preserved_on_disable:bool,
}
fn feature_status(db:&Connection)->ApiResult<InvestmentFeature>{
    Ok(InvestmentFeature{
        enabled:investments_enabled(db)?,
        can_enable:personal(db)?,
        data_preserved_on_disable:true,
    })
}
#[derive(Debug,Deserialize)]
pub struct SetInvestmentFeature {
    enabled:bool,
}
fn save_preference(db:&Connection,enabled:bool)->ApiResult<InvestmentFeature>{
    if enabled && !personal(db)?{
        return Err(ApiError(StatusCode::CONFLICT,
            "Investments can only be enabled in a personal workspace".into()))
    }
    db.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![INVESTMENTS_FLAG,if enabled{"true"}else{"false"}])?;
    feature_status(db)
}
pub async fn get_investments(State(s):State<AppState>)
    ->ApiResult<Json<InvestmentFeature>>{
    let db=lock(&s)?;
    Ok(Json(feature_status(&db)?))
}
pub async fn set_investments(State(s):State<AppState>,
    Json(input):Json<SetInvestmentFeature>)
    ->ApiResult<Json<InvestmentFeature>>{
    let db=lock(&s)?;
    Ok(Json(save_preference(&db,input.enabled)?))
}
/// Entire investment router is feature gated, including downloads,
/// brokerage setup, manual ledger and EOD quote refresh endpoints.
pub async fn guard_investments(State(s):State<AppState>,
    request:Request,next:Next)->ApiResult<Response>{
    {
        let db=lock(&s)?;
        if !investments_enabled(&db)?{
            return Err(ApiError(StatusCode::CONFLICT,
                "Investments is disabled. Enable it from Workspace modules to use investment records.".into()))
        }
    }
    Ok(next.run(request).await)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn investment_module_defaults_off_and_persists_opt_in_and_out(){
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        assert!(!investments_enabled(&db).unwrap());
        assert!(!feature_status(&db).unwrap().can_enable); // seeded demo workspace
        assert!(save_preference(&db,true).is_err());
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        assert!(!investments_enabled(&db).unwrap());
        assert!(save_preference(&db,true).unwrap().enabled);
        assert!(investments_enabled(&db).unwrap());
        assert!(!save_preference(&db,false).unwrap().enabled);
        assert!(!investments_enabled(&db).unwrap());
    }
    #[test]
    fn off_is_non_destructive_and_reenable_recovers_old_investment_records(){
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("UPDATE settings SET value='personal' WHERE key='data_mode'",[]).unwrap();
        save_preference(&db,true).unwrap();
        db.execute("INSERT INTO investment_participants(name,created_at)
             VALUES('Synthetic Investor','2026-11-17T00:00:00Z')",[]).unwrap();
        save_preference(&db,false).unwrap();
        let count:i64=db.query_row("SELECT COUNT(*) FROM investment_participants",
            [],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
        save_preference(&db,true).unwrap();
        let count:i64=db.query_row("SELECT COUNT(*) FROM investment_participants",
            [],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
    }
    #[test]
    fn malformed_settings_cannot_accidentally_enable_investments(){
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("INSERT INTO settings(key,value)
            VALUES('investments_enabled','TRUE')",[]).unwrap();
        assert!(!investments_enabled(&db).unwrap());
    }
}
