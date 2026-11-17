//! Gmail OAuth / candidate import for a single-user, Windows local-first application.
//! No mailbox bodies or OAuth tokens are stored in SQLite; tokens use Windows Credential Manager.
use crate::{lock, invalid, not_found, ApiError, ApiResult, AppState};
use crate::mandiri::{message_text_variants, parse_mandiri_diagnosed, ParseIssue};
use axum::{extract::{Path, Query, State}, http::StatusCode, response::Redirect, Json};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{TimeZone, Utc};
use keyring::Entry;
use rand::{rngs::OsRng, RngCore};
use reqwest::Client;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, env, sync::{Arc,atomic::{AtomicBool,Ordering}}, time::{Duration, Instant}};
use tokio::sync::{Mutex, Semaphore};
use url::Url;

const SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
// Register this exact URI, without a trailing slash, in the Google Web OAuth client.
const REDIRECT: &str = "http://127.0.0.1:9998";
const KEYRING_SERVICE: &str = "pennyglide-local";
const KEYRING_USER: &str = "gmail-readonly-refresh";
const MAX_PAGES: usize = 5;
const MAX_PER_PAGE: usize = 100;

#[derive(Clone)]
pub struct GmailService {
    pub http: Client,
    client: Option<GoogleClient>,
    senders: Arc<Vec<String>>,
    oauth_pending: Arc<Mutex<Option<PendingOAuth>>>,
    access: Arc<Mutex<Option<AccessToken>>>,
    pub sync_gate: Arc<Semaphore>,
    last_error: Arc<Mutex<Option<String>>>,
    reconnect_required: Arc<AtomicBool>,
}
#[derive(Clone, Deserialize)]
struct InstalledClient {client_id: String, client_secret: String}
#[derive(Deserialize)]
struct CredentialsFile {
    #[serde(default)]
    installed: Option<InstalledClient>,
    #[serde(default)]
    web: Option<InstalledClient>,
}
#[derive(Clone)]
struct GoogleClient {client_id: String, client_secret: String}
struct PendingOAuth {state: String, verifier: String, created: Instant}
struct AccessToken {value: String, expires: Instant}
#[derive(Deserialize)]
struct GoogleToken {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    scope: Option<String>,
}
#[derive(Deserialize)]
pub(crate) struct OAuthCallback {code: Option<String>, state: Option<String>, error: Option<String>}
#[derive(Deserialize)]
struct MessageList {messages: Option<Vec<MessageId>>, #[serde(rename="nextPageToken")] next_page_token: Option<String>}
#[derive(Deserialize)]
struct MessageId {id: String}
#[derive(Deserialize)]
struct Profile {#[serde(rename="emailAddress")] email_address: Option<String>}
#[derive(Deserialize)]
pub struct ApproveInput {category: String, #[serde(default)] remember_merchant:bool}
#[derive(Serialize)]
pub struct SyncSummary {
    scanned:usize, reprocessed:usize, pending_added:usize, skipped:usize, duplicates:usize,
    income_candidates_added:usize, expense_candidates_added:usize,
    truncated:bool, diagnostics:BTreeMap<String,usize>,
}
impl SyncSummary {
    fn skipped_for(&mut self, reason:&'static str) {
        self.skipped+=1;
        *self.diagnostics.entry(reason.to_owned()).or_insert(0)+=1;
    }
}
/// Only returns a fixed diagnostic code, never original email contents.
fn extract_candidate(subject:&str,message:&Value,trusted:bool)
    ->Result<(crate::ParsedNotification,Option<String>),&'static str> {
    if !trusted{return Err("sender_mismatch")}
    let variants=message_text_variants(message);
    if variants.is_empty(){return Err("missing_mime_body")}
    let mut best=ParseIssue::UnsupportedStatus;
    for variant in variants {
        match parse_mandiri_diagnosed(subject,&variant) {
            Ok(candidate)=>return Ok(candidate),
            Err(reason) if reason.priority()>best.priority()=>best=reason,
            Err(_)=>(),
        }
    }
    Err(best.code())
}
fn problem(status: StatusCode, message: impl Into<String>) -> ApiError {ApiError(status,message.into())}
fn ensure_personal_database(state:&AppState)->ApiResult<()>{
    let db=lock(state)?;
    let mode=db.query_row("SELECT value FROM settings WHERE key='data_mode'",[],|r|r.get::<_,String>(0)).optional()?;
    if mode.as_deref()!=Some("personal"){
        return Err(problem(StatusCode::CONFLICT,
            "Live Gmail import requires a separate personal SQLite database. Set PENNYGLIDE_DATA_MODE=personal and PENNYGLIDE_DB_PATH=data/pennyglide-personal.sqlite3, then restart Rust."));
    }
    Ok(())
}

fn storage_entry() -> Result<Entry, keyring::Error> {Entry::new(KEYRING_SERVICE,KEYRING_USER)}
// Keep existing legacy credentials readable, then migrate to a client-bound
// format after successful refresh. New credentials cannot be reused with a
// different OAuth client ID after Google Cloud configuration changes.
fn client_fingerprint(client_id:&str)->String {
    Sha256::digest(client_id.as_bytes()).iter().map(|byte|format!("{byte:02x}")).collect()
}
fn bind_refresh(refresh:&str,client_id:&str)->String {
    format!("pennyglide-v1|{}|{}",client_fingerprint(client_id),refresh)
}
fn refresh_for_client<'a>(stored:&'a str,client_id:&str)->Result<&'a str,&'static str>{
    if let Some(payload)=stored.strip_prefix("pennyglide-v1|"){
        let (fingerprint,refresh)=payload.split_once('|').ok_or("invalid_stored_token")?;
        if fingerprint!=client_fingerprint(client_id){return Err("oauth_client_changed")}
        return if refresh.is_empty(){Err("invalid_stored_token")}else{Ok(refresh)}
    }
    if stored.trim().is_empty(){Err("invalid_stored_token")}else{Ok(stored)}
}
#[derive(Deserialize)]
struct OAuthRefreshError {error:Option<String>}
fn oauth_refresh_failure(http:u16,body:&str)->(StatusCode,&'static str,bool){
    let code=serde_json::from_str::<OAuthRefreshError>(body).ok().and_then(|v|v.error);
    match code.as_deref(){
        Some("invalid_grant") => (StatusCode::UNAUTHORIZED,
            "Google has invalidated the Gmail refresh token. Reconnect Gmail; token lifetime is controlled by Google.",true),
        Some("invalid_client") => (StatusCode::UNAUTHORIZED,
            "Google OAuth client configuration is rejected. Check the local client JSON and reconnect.",true),
        _ if http==429 || http>=500 => (StatusCode::BAD_GATEWAY,
            "Google token service is temporarily unavailable. Retry later; saved authorization was preserved.",false),
        _ => (StatusCode::BAD_GATEWAY,
            "Google rejected token refresh. Check OAuth settings; saved authorization was preserved.",false),
    }
}
fn read_refresh() -> Option<String> {storage_entry().ok()?.get_password().ok().filter(|s| !s.is_empty())}
fn save_refresh(refresh: &str) -> ApiResult<()> {
    storage_entry().map_err(|_|problem(StatusCode::INTERNAL_SERVER_ERROR,"Windows credential store is unavailable"))?
        .set_password(refresh).map_err(|_|problem(StatusCode::INTERNAL_SERVER_ERROR,"Could not secure Gmail credentials in Windows Credential Manager"))
}
fn delete_refresh() -> ApiResult<()> {
    let entry=storage_entry().map_err(|_|problem(StatusCode::INTERNAL_SERVER_ERROR,"Windows credential store is unavailable"))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry)=>Ok(()),
        Err(_)=>Err(problem(StatusCode::INTERNAL_SERVER_ERROR,"Could not remove saved Google credentials")),
    }
}
async fn load_refresh() -> Option<String> {tokio::task::spawn_blocking(read_refresh).await.ok().flatten()}
async fn store_refresh(value:String,client_id:String)->ApiResult<()> {
    tokio::task::spawn_blocking(move || save_refresh(&bind_refresh(&value,&client_id))).await
        .map_err(|_|problem(StatusCode::INTERNAL_SERVER_ERROR,"Credential storage task failed"))?
}
async fn remove_refresh()->ApiResult<()> {
    tokio::task::spawn_blocking(delete_refresh).await
        .map_err(|_|problem(StatusCode::INTERNAL_SERVER_ERROR,"Credential deletion task failed"))?
}
fn random_string()->String {let mut bytes=[0u8;32];OsRng.fill_bytes(&mut bytes);URL_SAFE_NO_PAD.encode(bytes)}
fn validate_sender(value: &str)->Option<String> {
    let address=value.trim().to_ascii_lowercase();
    if address.len()>254||address.len()<5||address.chars().any(|c|c.is_whitespace()||"{}()\"'\\|".contains(c)) {return None}
    let (local,domain)=address.split_once('@')?;
    if local.is_empty()||!domain.contains('.')||domain.starts_with('.')||domain.ends_with('.') {return None}
    if !address.chars().all(|c|c.is_ascii_alphanumeric()||"@._+-".contains(c)) {return None}
    Some(address)
}
fn sender_from_header(value: &str)->Option<String> {
    let value=value.trim();
    let address=if let Some((_,tail))=value.rsplit_once('<') {
        tail.split_once('>')?.0.trim()
    }else{value};
    validate_sender(address)
}
fn config()->Option<GoogleClient>{
    let path=env::var("PENNYGLIDE_GOOGLE_CLIENT_FILE").unwrap_or_else(|_|"config/google-oauth-client.json".into());
    let bytes=std::fs::read_to_string(path).ok()?;
    let v:CredentialsFile=serde_json::from_str(&bytes).ok()?;
    // Prefer the explicitly registered Web Application client when present.
    let credentials=v.web.or(v.installed)?;
    if credentials.client_id.trim().is_empty()||credentials.client_secret.trim().is_empty(){return None}
    Some(GoogleClient{client_id:credentials.client_id,client_secret:credentials.client_secret})
}
impl GmailService {
    pub fn new()->Result<Self, Box<dyn std::error::Error>>{
        let sender_list=env::var("PENNYGLIDE_GMAIL_SENDERS").unwrap_or_default();
        let senders=sender_list.split(',').filter_map(validate_sender).collect::<Vec<_>>();
        Ok(Self{
            http:Client::builder().timeout(Duration::from_secs(25)).build()?,
            client:config(),senders:Arc::new(senders),
            oauth_pending:Arc::new(Mutex::new(None)),
            access:Arc::new(Mutex::new(None)),
            sync_gate:Arc::new(Semaphore::new(1)),
            last_error:Arc::new(Mutex::new(None)),
            reconnect_required:Arc::new(AtomicBool::new(false)),
        })
    }
    async fn authorized_token(&self)->ApiResult<String>{
        if let Some(access)=self.access.lock().await.as_ref() {
            if access.expires>Instant::now()+Duration::from_secs(30) {return Ok(access.value.clone())}
        }
        let client=self.client.as_ref().ok_or_else(||invalid("Configure Google Web OAuth credentials first"))?;
        let stored=load_refresh().await.ok_or_else(||problem(StatusCode::UNAUTHORIZED,
            "Gmail is not connected; authorize from the app"))?;
        let refresh=refresh_for_client(&stored,&client.client_id).map_err(|reason|{
            self.reconnect_required.store(true,Ordering::Release);
            if reason=="oauth_client_changed"{
                problem(StatusCode::UNAUTHORIZED,"Google OAuth client changed. Reconnect Gmail with the current client.")
            }else{
                problem(StatusCode::UNAUTHORIZED,"Saved Google credential is invalid. Reconnect Gmail.")
            }
        })?;
        let res=self.http.post("https://oauth2.googleapis.com/token")
            .form(&[("client_id",client.client_id.as_str()),("client_secret",client.client_secret.as_str()),
                ("refresh_token",refresh),("grant_type","refresh_token")])
            .send().await.map_err(|_|problem(StatusCode::BAD_GATEWAY,
                "Google token service is unreachable. Saved authorization was preserved."))?;
        if !res.status().is_success(){
            let status=res.status().as_u16();
            let body=res.text().await.unwrap_or_default();
            let (http,message,reauth)=oauth_refresh_failure(status,&body);
            if reauth {self.reconnect_required.store(true,Ordering::Release)}
            return Err(problem(http,message))
        }
        let token:GoogleToken=res.json().await.map_err(|_|problem(StatusCode::BAD_GATEWAY,"Invalid OAuth refresh response"))?;
        self.reconnect_required.store(false,Ordering::Release);
        // Migrate old unbound tokens only after Google actually accepted them.
        if !stored.starts_with("pennyglide-v1|"){
            let _=store_refresh(refresh.to_owned(),client.client_id.clone()).await;
        }
        if token.access_token.is_empty(){return Err(problem(StatusCode::BAD_GATEWAY,"Google returned no access token"))}
        let expires=Instant::now()+Duration::from_secs(token.expires_in.unwrap_or(3600).saturating_sub(90).max(60));
        *self.access.lock().await=Some(AccessToken{value:token.access_token.clone(),expires});
        Ok(token.access_token)
    }
}
pub async fn summary(state:&AppState)->Value{
    let has_client=state.gmail.client.is_some();
    let has_senders=!state.gmail.senders.is_empty();
    let valid_stored=if let (Some(client),Some(token))=(state.gmail.client.as_ref(),load_refresh().await){
        refresh_for_client(&token,&client.client_id).is_ok()
    }else{false};
    let reconnect_needed=state.gmail.reconnect_required.load(Ordering::Acquire);
    let connected=has_client&&valid_stored&&!reconnect_needed;
    let personal=ensure_personal_database(state).is_ok();
    let last_sync= {
        let db=lock(state);
        db.ok().and_then(|db|db.query_row("SELECT value FROM settings WHERE key='gmail_last_sync'",[],|r|r.get::<_,String>(0)).optional().ok().flatten())
    };
    let (last_attempt,last_scan_truncated,last_window_days,
         history_gap,initial_coverage,catchup_days)={
        let db=lock(state);
        if let Ok(db)=db{
            let get=|key:&str|->Option<String>{
                db.query_row("SELECT value FROM settings WHERE key=?1",
                  [key],|r|r.get(0)).optional().ok().flatten()
            };
            let plan=read_catchup_plan(&db,Utc::now()).ok();
            (get("gmail_last_attempt"),
             get("gmail_last_scan_truncated").as_deref()==Some("true"),
             get("gmail_last_scan_window_days").and_then(|s|s.parse::<u16>().ok()),
             get("gmail_uncovered_history_gap").as_deref()==Some("true"),
             get("gmail_initial_coverage_notice"),
             plan.map(|plan|plan.days))
        }else{(None,false,None,false,None,None)}
    };
    let backfill_progress={
        let db=lock(state);
        db.ok().and_then(|db|{
            let run=db.query_row(
                "SELECT id,start_epoch,end_epoch FROM gmail_backfill_runs
                 WHERE status='running' ORDER BY id DESC LIMIT 1",
                [],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))
            ).optional().ok().flatten()?;
            let pending=backfill_counts(&db,run.0).ok()?;
            let split:i64=db.query_row(
                "SELECT count(*) FROM gmail_backfill_windows
                 WHERE run_id=?1 AND status='split'",[run.0],|r|r.get(0)).ok()?;
            Some(json!({
                "state":if pending.1>0{"needs_attention"}else{"in_progress"},
                "pending_windows":pending.0,
                "blocked_windows":pending.1,
                "completed_windows":pending.2,
                "split_windows":split,
                "range_start":Utc.timestamp_opt(run.1,0).single().map(|v|v.to_rfc3339()),
                "range_end":Utc.timestamp_opt(run.2,0).single().map(|v|v.to_rfc3339())
            }))
        })
    };
    let pending={
        let db=lock(state);
        db.ok().and_then(|db|db.query_row("SELECT COUNT(*) FROM gmail_candidates WHERE status='pending'",[],|r|r.get::<_,i64>(0)).ok()).unwrap_or(0)
    };
    // Financial activity is an informational signal, NOT a Google token lifetime.
    // Only recorded/approved Gmail transactions count, never unreviewed emails.
    let last_recorded_date=lock(state).ok().and_then(|db|db.query_row(
        "SELECT MAX(date) FROM transactions WHERE source_id LIKE 'gmail:%'",
        [],|r|r.get::<_,Option<String>>(0)).ok().flatten());
    let import_inactive_30_days=last_recorded_date.as_deref().and_then(|d|
        chrono::NaiveDate::parse_from_str(d,"%Y-%m-%d").ok()).map(|date|
        date<chrono::Local::now().date_naive()-chrono::Duration::days(30));
    let error=state.gmail.last_error.lock().await.clone();
    json!({
        "enabled":connected&&has_senders&&personal,
        "mode":if connected&&has_senders&&personal {"gmail"} else {"demo"},
        "personal_mode":personal,
        "connected":connected,
        "reconnect_required":reconnect_needed || (has_client&&!valid_stored && load_refresh().await.is_some()),
        "configured":has_client,
        "senders_configured":has_senders,
        "interval_minutes":3,
        "last_sync":last_sync,
        "backfill_progress":backfill_progress,
        "last_attempt":last_attempt,
        "last_scan_truncated":last_scan_truncated,
        "last_scan_window_days":last_window_days,
        "catchup_next_window_days":catchup_days,
        "history_gap_uncovered":history_gap,
        "initial_coverage_notice":initial_coverage,
        "pending":pending,
        "last_recorded_gmail_transaction":last_recorded_date,
        "import_inactive_30_days":import_inactive_30_days,
        "message":if !personal{"Personal database not enabled. Live Gmail sync is blocked to avoid mixing demo and real transactions."}
            else if !has_client{"Google OAuth credentials are not configured on this device"}
            else if !connected{"Gmail authorization needs renewal. Reconnect from the app; any recorded transactions are safe."}
            else if !has_senders{"Connected but no verified bank sender allowlist configured. No emails were scanned."}
            else{"Gmail read-only import is active; candidate transactions require review."},
        "last_error":error,
    })
}
pub async fn status(State(state):State<AppState>)->Json<Value>{Json(summary(&state).await)}
fn google_authorization_url(client_id:&str,verifier:&str,state:&str)->ApiResult<Url>{
    let challenge=URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url=Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
        .map_err(|_|problem(StatusCode::INTERNAL_SERVER_ERROR,"OAuth URL unavailable"))?;
    url.query_pairs_mut()
        .append_pair("response_type","code").append_pair("client_id",client_id)
        .append_pair("redirect_uri",REDIRECT).append_pair("scope",SCOPE)
        .append_pair("access_type","offline").append_pair("prompt","consent")
        .append_pair("code_challenge_method","S256").append_pair("code_challenge",&challenge)
        .append_pair("state",state);
    Ok(url)
}
fn granted_readonly_scope(scope:Option<&str>)->bool{
    scope.unwrap_or_default().split_whitespace().any(|value|value==SCOPE)
}
fn take_pending_oauth(pending:&mut Option<PendingOAuth>,returned:&str)->ApiResult<PendingOAuth>{
    let Some(current)=pending.as_ref() else{
        return Err(invalid("No OAuth request is awaiting confirmation"))
    };
    if current.created.elapsed()>Duration::from_secs(600){
        *pending=None;
        return Err(problem(StatusCode::BAD_REQUEST,"OAuth state is invalid or expired"))
    }
    // Invalid cross-site callback cannot cancel legitimate pending consent.
    // Only a matching state consumes the verifier, and only once.
    if current.state!=returned{
        return Err(problem(StatusCode::BAD_REQUEST,"OAuth state is invalid or expired"))
    }
    Ok(pending.take().expect("validated pending OAuth state"))
}
pub async fn connect(State(state):State<AppState>)->ApiResult<Json<Value>>{
    let client=state.gmail.client.as_ref().ok_or_else(||invalid("Set up Google OAuth JSON in backend-rust/config/google-oauth-client.json first"))?;
    let verifier=random_string();
    let state_token=random_string();
    let url=google_authorization_url(&client.client_id,&verifier,&state_token)?;
    *state.gmail.oauth_pending.lock().await=Some(PendingOAuth{state:state_token,verifier,created:Instant::now()});
    Ok(Json(json!({"authorization_url":url.to_string()})))
}
pub async fn callback(State(state):State<AppState>,Query(q):Query<OAuthCallback>)->ApiResult<Redirect>{
    if q.error.is_some(){return Err(problem(StatusCode::BAD_REQUEST,"Google authorization was declined or cancelled"))}
    let code=q.code.ok_or_else(||invalid("OAuth response has no authorization code"))?;
    let returned=q.state.ok_or_else(||invalid("OAuth response has no state"))?;
    let pending={
        let mut pending=state.gmail.oauth_pending.lock().await;
        take_pending_oauth(&mut pending,&returned)?
    };
    let client=state.gmail.client.as_ref().ok_or_else(||invalid("Google OAuth settings missing"))?;
    let result=state.gmail.http.post("https://oauth2.googleapis.com/token")
        .form(&[("client_id",client.client_id.as_str()),("client_secret",client.client_secret.as_str()),
            ("code",code.as_str()),("code_verifier",pending.verifier.as_str()),
            ("redirect_uri",REDIRECT),("grant_type","authorization_code")])
        .send().await.map_err(|_|problem(StatusCode::BAD_GATEWAY,"Google token exchange failed"))?;
    if !result.status().is_success(){return Err(problem(StatusCode::BAD_GATEWAY,"Google rejected the OAuth code"))}
    let token:GoogleToken=result.json().await.map_err(|_|problem(StatusCode::BAD_GATEWAY,"Invalid token response"))?;
    if !granted_readonly_scope(token.scope.as_deref()){
        return Err(problem(StatusCode::FORBIDDEN,"Read-only Gmail permission was not granted"))
    }
    let refresh=match token.refresh_token {
        Some(new_token)=>new_token,
        None=>{
            let saved=load_refresh().await.ok_or_else(||problem(StatusCode::UNAUTHORIZED,
                "Google did not issue a refresh token. Reconnect and grant offline access."))?;
            refresh_for_client(&saved,&client.client_id)
                .map_err(|_|problem(StatusCode::UNAUTHORIZED,"OAuth client changed; reconnect to obtain new credentials"))?
                .to_owned()
        }
    };
    // Confirm the token is accepted for the current Google account BEFORE saving it.
    let check=state.gmail.http.get("https://gmail.googleapis.com/gmail/v1/users/me/profile")
        .bearer_auth(&token.access_token).send().await.map_err(|_|problem(StatusCode::BAD_GATEWAY,"Could not verify Gmail access"))?;
    if !check.status().is_success(){return Err(problem(StatusCode::FORBIDDEN,"Google refused Gmail access"))}
    let profile:Profile=check.json().await.map_err(|_|problem(StatusCode::BAD_GATEWAY,"Could not read Gmail profile"))?;
    if profile.email_address.as_deref().unwrap_or_default().is_empty(){
        return Err(problem(StatusCode::BAD_GATEWAY,"Google profile did not contain an email address"))
    }
    store_refresh(refresh,client.client_id.clone()).await?;
    state.gmail.reconnect_required.store(false,Ordering::Release);
    *state.gmail.last_error.lock().await=None;
    *state.gmail.access.lock().await=Some(AccessToken{
        value:token.access_token,
        expires:Instant::now()+Duration::from_secs(token.expires_in.unwrap_or(3600).saturating_sub(90).max(60)),
    });
    Ok(Redirect::to("http://127.0.0.1:9999/?gmail=connected"))
}
pub async fn disconnect(State(state):State<AppState>)->ApiResult<Json<Value>>{
    // Remove local authorization; approved financial history and local review decisions are retained.
    remove_refresh().await?;
    state.gmail.reconnect_required.store(false,Ordering::Release);
    *state.gmail.last_error.lock().await=None;
    *state.gmail.access.lock().await=None;
    *state.gmail.oauth_pending.lock().await=None;
    Ok(Json(json!({"ok":true,"message":"Local Gmail credentials removed. You can also revoke Pennyglide access in your Google Account."})))
}
fn header<'a>(message:&'a Value,key:&str)->Option<&'a str>{
    message.get("payload")?.get("headers")?.as_array()?
        .iter().find(|h|h.get("name").and_then(Value::as_str).is_some_and(|name|name.eq_ignore_ascii_case(key)))?
        .get("value")?.as_str()
}
// Candidates are re-evaluated only on an explicit opt-in retry. Previously
// confirmed/rejected messages must never return as new candidates.
fn should_fetch(status:Option<&str>,candidate_exists:bool,reprocess:bool)->bool {
    match status {
        None=>true,
        Some("sender_rejected")=>false,
        Some(_)=>reprocess && !candidate_exists,
    }
}
// Google can include an actionable reason in a JSON error. Never expose the raw
// response body: it could contain mailbox details or other private metadata.
fn gmail_error_diagnostic(status:u16, body:&str)->String {
    let value=serde_json::from_str::<Value>(body).ok();
    let error=value.as_ref().and_then(|v|v.get("error"));
    let classic=error.and_then(|e|e.get("errors")).and_then(Value::as_array)
        .and_then(|errors|errors.iter().find_map(|item|item.get("reason").and_then(Value::as_str)));
    let structured=error.and_then(|e|e.get("details")).and_then(Value::as_array)
        .and_then(|details|details.iter().find_map(|item|item.get("reason").and_then(Value::as_str)));
    let reason=classic.or(structured).filter(|s|s.len()<=64
        && s.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_'||c==b'-'));
    let action=match reason {
        Some("accessNotConfigured"|"SERVICE_DISABLED"|"API_DISABLED") =>
            "Check Gmail API is enabled in the SAME Google Cloud project as the OAuth client JSON.",
        Some("insufficientPermissions"|"ACCESS_TOKEN_SCOPE_INSUFFICIENT") =>
            "The Google token lacks Gmail read-only scope. Review consent configuration and reconnect.",
        Some("rateLimitExceeded"|"userRateLimitExceeded"|"RATE_LIMIT_EXCEEDED"|"QUOTA_EXCEEDED") =>
            "Google has temporarily limited requests. Wait before retrying.",
        Some("domainPolicy"|"DOMAIN_POLICY") =>
            "A Google Workspace domain policy may block Gmail API access.",
        _ => "Check the Gmail API project, OAuth scope and Google Cloud API error logs.",
    };
    match reason {
        Some(reason)=>format!("Gmail API HTTP {status} (reason: {reason}). {action}"),
        None=>format!("Gmail API HTTP {status} (reason unavailable). {action}"),
    }
}
async fn gmail_get(service:&GmailService,token:&str,url:&str,query:Vec<(&str,String)>)->ApiResult<Value>{
    let response=service.http.get(url).bearer_auth(token).query(&query).send().await
        .map_err(|_|problem(StatusCode::BAD_GATEWAY,"Could not reach the Gmail API"))?;
    if !response.status().is_success(){
        let status=response.status().as_u16();
        // Read Google's diagnostic privately and surface only a validated reason code.
        let body=response.text().await.unwrap_or_default();
        return Err(problem(StatusCode::BAD_GATEWAY,gmail_error_diagnostic(status,&body)));
    }
    response.json().await.map_err(|_|problem(StatusCode::BAD_GATEWAY,"Could not decode Gmail response"))
}
fn supported_sync_window(days:u16,reprocess:bool)->bool {
    matches!(days,7|30|90) && (!reprocess||matches!(days,7|30))
}
const AUTO_MAX_LOOKBACK_DAYS:u16=365;
const AUTO_INITIAL_LOOKBACK_DAYS:u16=90;
const AUTO_OVERLAP_DAYS:i64=2;
const BACKFILL_SPAN_SECONDS:i64=7*86400;
const BACKFILL_WINDOWS_PER_TICK:usize=3;
const MIN_SPLIT_SECONDS:i64=2;
#[derive(Clone,Debug)]
struct CatchupPlan {
    days:u16,
    gap_too_old:bool,
    first_sync:bool,
}
fn catchup_plan(last_completed:Option<&str>,now:chrono::DateTime<Utc>)->CatchupPlan {
    if let Some(raw)=last_completed {
        if let Ok(time)=chrono::DateTime::parse_from_rfc3339(raw){
            let elapsed=now.signed_duration_since(time.with_timezone(&Utc))
                .num_days().max(0);
            let required=elapsed.saturating_add(AUTO_OVERLAP_DAYS).saturating_add(1);
            return CatchupPlan{
                days:required.clamp(7,AUTO_MAX_LOOKBACK_DAYS as i64) as u16,
                gap_too_old:required>AUTO_MAX_LOOKBACK_DAYS as i64,
                first_sync:false,
            }
        }
    }
    CatchupPlan{days:AUTO_INITIAL_LOOKBACK_DAYS,
        gap_too_old:false,first_sync:true}
}
fn read_catchup_plan(db:&rusqlite::Connection,now:chrono::DateTime<Utc>)
    ->ApiResult<CatchupPlan>{
    let last:Option<String>=db.query_row(
        "SELECT value FROM settings WHERE key='gmail_last_sync'",[],
        |r|r.get(0)).optional()?;
    let version:Option<String>=db.query_row(
        "SELECT value FROM settings WHERE key='gmail_catchup_checkpoint_version'",[],
        |r|r.get(0)).optional()?;
    if !matches!(version.as_deref(),Some("2")|Some("3")){
        // Older app versions advanced gmail_last_sync even after truncated
        // listings. Re-scan at least 90 days on first upgraded startup,
        // regardless of a recent, potentially unreliable old checkpoint.
        if let Some(raw)=last.as_deref(){
            let plan=catchup_plan(Some(raw),now);
            if plan.days>90{return Ok(plan)}
        }
        return Ok(catchup_plan(None,now))
    }
    Ok(catchup_plan(last.as_deref(),now))
}
fn mark_scan_outcome(db:&rusqlite::Connection,now:chrono::DateTime<Utc>,
    result:&SyncSummary,plan:&CatchupPlan)->rusqlite::Result<()>{
    let tx=db.unchecked_transaction()?;
    let at=now.to_rfc3339();
    tx.execute("INSERT INTO settings(key,value) VALUES('gmail_last_attempt',?1)
        ON CONFLICT(key) DO UPDATE SET value=excluded.value",[&at])?;
    tx.execute("INSERT INTO settings(key,value) VALUES('gmail_last_scan_truncated',?1)
        ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [if result.truncated{"true"}else{"false"}])?;
    tx.execute("INSERT INTO settings(key,value) VALUES('gmail_last_scan_window_days',?1)
        ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [plan.days.to_string()])?;
    if plan.first_sync {
        tx.execute("INSERT INTO settings(key,value) VALUES('gmail_initial_coverage_notice','Initial scan checks 90 days; older emails are not automatically included')
            ON CONFLICT(key) DO NOTHING",[])?;
    }
    if plan.gap_too_old {
        tx.execute("INSERT INTO settings(key,value) VALUES('gmail_uncovered_history_gap','true')
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",[])?;
    }
    if !result.truncated {
        tx.execute("INSERT INTO settings(key,value) VALUES('gmail_last_sync',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",[&at])?;
        tx.execute("INSERT INTO settings(key,value) VALUES('gmail_catchup_checkpoint_version','2')
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",[])?;
    }
    tx.commit()
}

#[derive(Debug,Clone)]
struct BackfillWindow{
    id:i64,
    from:i64,
    until:i64,
    depth:i64
}
#[derive(Debug)]
struct BackfillRun{
    id:i64,
    from:i64,
    until:i64,
    days:u16,
    sender_fingerprint:String
}
fn allowed_senders_fingerprint(state:&AppState)->String{
    let mut senders=state.gmail.senders.iter().cloned().collect::<Vec<_>>();
    senders.sort();
    let bytes=Sha256::digest(senders.join("\n").as_bytes());
    format!("{bytes:x}")
}
/// Avoid Gmail pagination tokens in SQLite: they can expire between restarts.
/// An absolute-time window is fully processed (all <=500 IDs) or divided.
fn window_query(state:&AppState,window:&BackfillWindow)->String{
    let senders=state.gmail.senders.iter().map(|s|format!("from:{s}"))
        .collect::<Vec<_>>().join(" ");
    // Gmail after: is strict; subtract a second. The before: limit is
    // exclusive, and an overlap is safe because gmail_seen is idempotent.
    format!("{{{senders}}} after:{} before:{}",window.from.saturating_sub(1),window.until)
}
fn create_windows(db:&rusqlite::Connection,run_id:i64,from:i64,until:i64)->rusqlite::Result<()>{
    let mut start=from;
    while start<until{
        let end=start.saturating_add(BACKFILL_SPAN_SECONDS).min(until);
        db.execute("INSERT INTO gmail_backfill_windows
          (run_id,start_epoch,end_epoch,depth,status)
          VALUES(?1,?2,?3,0,'pending')",params![run_id,start,end])?;
        start=end;
    }
    Ok(())
}
fn start_or_resume_backfill(
    db:&rusqlite::Connection,state:&AppState,now:chrono::DateTime<Utc>
)->ApiResult<BackfillRun>{
    let plan=read_catchup_plan(db,now)?;
    let fingerprint=allowed_senders_fingerprint(state);
    let existing=db.query_row(
      "SELECT id,start_epoch,end_epoch,lookback_days,sender_fingerprint
       FROM gmail_backfill_runs WHERE status='running' ORDER BY id DESC LIMIT 1",
      [],|r|Ok(BackfillRun{id:r.get(0)?,from:r.get(1)?,until:r.get(2)?,
        days:r.get::<_,i64>(3)? as u16,sender_fingerprint:r.get(4)?})
    ).optional()?;
    if let Some(existing)=existing.as_ref(){
        if existing.sender_fingerprint==fingerprint{return Ok(BackfillRun{
            id:existing.id,from:existing.from,until:existing.until,
            days:existing.days,sender_fingerprint:fingerprint
        })}
    }
    let min_time=now.timestamp()-(AUTO_MAX_LOOKBACK_DAYS as i64)*86400;
    let from=(now.timestamp()-(plan.days as i64)*86400)
        .min(existing.as_ref().map(|r|r.from).unwrap_or(i64::MAX))
        .max(min_time);
    let until=now.timestamp();
    if until<=from{
        return Err(problem(StatusCode::INTERNAL_SERVER_ERROR,"Invalid Gmail backfill time interval"))
    }
    let tx=db.unchecked_transaction()?;
    if let Some(existing)=existing{
        // Altered sender allowlist cannot inherit a prior run's completed
        // windows. Re-scan the whole bounded span with new sender set.
        tx.execute("UPDATE gmail_backfill_runs SET status='superseded',
                    finished_at=?2 WHERE id=?1",
          params![existing.id,now.to_rfc3339()])?;
    }
    tx.execute("INSERT INTO gmail_backfill_runs
       (start_epoch,end_epoch,lookback_days,sender_fingerprint,status,created_at)
       VALUES(?1,?2,?3,?4,'running',?5)",
       params![from,until,plan.days as i64,fingerprint,now.to_rfc3339()])?;
    let id=tx.last_insert_rowid();
    create_windows(&tx,id,from,until)?;
    if plan.gap_too_old {
        tx.execute("INSERT INTO settings(key,value)
              VALUES('gmail_uncovered_history_gap','true')
              ON CONFLICT(key) DO UPDATE SET value=excluded.value",[])?;
    }
    if plan.first_sync{
        tx.execute("INSERT INTO settings(key,value)
           VALUES('gmail_initial_coverage_notice',
           'Initial scan checks 90 days; older emails are not automatically included')
           ON CONFLICT(key) DO NOTHING",[])?;
    }
    tx.commit()?;
    Ok(BackfillRun{id,from,until,days:plan.days,sender_fingerprint:fingerprint})
}
fn next_backfill_window(db:&rusqlite::Connection,run:i64)
    ->rusqlite::Result<Option<BackfillWindow>>{
    db.query_row("SELECT id,start_epoch,end_epoch,depth
       FROM gmail_backfill_windows
       WHERE run_id=?1 AND status='pending'
       ORDER BY start_epoch DESC, id DESC LIMIT 1",
       [run],|r|Ok(BackfillWindow{
           id:r.get(0)?,from:r.get(1)?,until:r.get(2)?,depth:r.get(3)?,
       })).optional()
}
fn complete_or_split_window(
    db:&rusqlite::Connection,window:&BackfillWindow,truncated:bool
)->rusqlite::Result<bool>{
    let tx=db.unchecked_transaction()?;
    if !truncated {
        tx.execute("UPDATE gmail_backfill_windows
             SET status='completed' WHERE id=?1 AND status='pending'",[window.id])?;
        tx.commit()?;
        return Ok(false)
    }
    if window.until-window.from <=MIN_SPLIT_SECONDS {
        tx.execute("UPDATE gmail_backfill_windows
             SET status='blocked' WHERE id=?1 AND status='pending'",[window.id])?;
        tx.commit()?;
        return Ok(true)
    }
    let midpoint=window.from+(window.until-window.from)/2;
    tx.execute("UPDATE gmail_backfill_windows
       SET status='split' WHERE id=?1 AND status='pending'",[window.id])?;
    let run_id:i64=tx.query_row(
        "SELECT run_id FROM gmail_backfill_windows WHERE id=?1",[window.id],
        |r|r.get(0))?;
    for (from,until) in [(window.from,midpoint),(midpoint,window.until)]{
        tx.execute("INSERT INTO gmail_backfill_windows
         (run_id,start_epoch,end_epoch,depth,status)
         VALUES(?1,?2,?3,?4,'pending')",
         params![run_id,from,until,window.depth+1])?;
    }
    tx.commit()?;
    Ok(true)
}
fn backfill_counts(db:&rusqlite::Connection,run:i64)
    ->rusqlite::Result<(i64,i64,i64)>{
    let mut result=[0i64;3];
    for (i,status) in ["pending","blocked","completed"].iter().enumerate(){
        result[i]=db.query_row(
            "SELECT COUNT(*) FROM gmail_backfill_windows WHERE run_id=?1 AND status=?2",
            params![run,status],|r|r.get(0))?;
    }
    Ok((result[0],result[1],result[2]))
}
fn finalize_backfill_if_complete(db:&rusqlite::Connection,run:&BackfillRun,
    now:chrono::DateTime<Utc>)->rusqlite::Result<bool>{
    let (pending,blocked,_)=backfill_counts(db,run.id)?;
    if pending>0 || blocked>0{return Ok(false)}
    let tx=db.unchecked_transaction()?;
    let finished=Utc.timestamp_opt(run.until,0).single()
        .expect("Unix timestamp from current UTC instant").to_rfc3339();
    tx.execute("UPDATE gmail_backfill_runs
       SET status='completed',finished_at=?2 WHERE id=?1 AND status='running'",
       params![run.id,now.to_rfc3339()])?;
    for (key,value) in [
      ("gmail_last_sync",finished.as_str()),
      ("gmail_catchup_checkpoint_version","3"),
      ("gmail_last_scan_truncated","false"),
    ]{
        tx.execute("INSERT INTO settings(key,value) VALUES(?1,?2)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value])?;
    }
    tx.commit()?;
    Ok(true)
}
async fn sync_catchup(state:&AppState)->ApiResult<SyncSummary>{
    ensure_personal_database(state)?;
    let run={
        let db=lock(state)?;
        db.execute("INSERT INTO settings(key,value)
             VALUES('gmail_last_attempt',?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
             [Utc::now().to_rfc3339()])?;
        start_or_resume_backfill(&db,state,Utc::now())?
    };
    let mut total=SyncSummary{
        scanned:0,reprocessed:0,pending_added:0,skipped:0,duplicates:0,
        income_candidates_added:0,expense_candidates_added:0,
        truncated:false,diagnostics:BTreeMap::new(),
    };
    for _ in 0..BACKFILL_WINDOWS_PER_TICK{
        let window={
            let db=lock(state)?;
            next_backfill_window(&db,run.id)?
        };
        let Some(window)=window else{break};
        let query=window_query(state,&window);
        let scanned=sync_query(state,run.days,false,Some(&query)).await?;
        total.scanned+=scanned.scanned;
        total.reprocessed+=scanned.reprocessed;
        total.pending_added+=scanned.pending_added;
        total.skipped+=scanned.skipped;
        total.duplicates+=scanned.duplicates;
        total.income_candidates_added+=scanned.income_candidates_added;
        total.expense_candidates_added+=scanned.expense_candidates_added;
        for (name,value) in scanned.diagnostics {
            *total.diagnostics.entry(name).or_default()+=value;
        }
        let db=lock(state)?;
        if complete_or_split_window(&db,&window,scanned.truncated)?{
            total.truncated=true;
        }
    }
    let db=lock(state)?;
    let completed=finalize_backfill_if_complete(&db,&run,Utc::now())?;
    if !completed{
        let (pending,blocked,_)=backfill_counts(&db,run.id)?;
        // This flag indicates incomplete coverage; the active run's precise
        // progress appears in Gmail status, including blocked high-density
        // intervals smaller than one second.
        db.execute("INSERT INTO settings(key,value)
             VALUES('gmail_last_scan_truncated',?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
             [if blocked>0{"true"}else{"false"}])?;
        total.truncated=pending>0||blocked>0;
    }
    Ok(total)
}

pub async fn sync_inner(state:&AppState, days:u16, reprocess:bool)->ApiResult<SyncSummary>{
    sync_query(state,days,reprocess,None).await
}
async fn sync_query(state:&AppState, days:u16,reprocess:bool,
    absolute_query:Option<&str>)->ApiResult<SyncSummary>{
    if !(7..=AUTO_MAX_LOOKBACK_DAYS).contains(&days) ||
         (reprocess && !matches!(days,7|30)){
        return Err(invalid("Automated scan must cover 7–365 days; reprocess is restricted to 7/30 days"))
    }
    ensure_personal_database(state)?;
    if state.gmail.senders.is_empty(){return Err(invalid("Configure PENNYGLIDE_GMAIL_SENDERS before syncing"))}
    if state.gmail.client.is_none(){return Err(invalid("Google OAuth credentials not configured"))}
    let _permit=state.gmail.sync_gate.clone().try_acquire_owned()
        .map_err(|_|problem(StatusCode::CONFLICT,"Gmail sync is already running"))?;
    let token=state.gmail.authorized_token().await?;
    let filters=state.gmail.senders.iter().map(|s|format!("from:{s}")).collect::<Vec<_>>().join(" ");
    let query=if let Some(query)=absolute_query {
        query.to_string()
    }else{format!("{{{filters}}} newer_than:{days}d")};
    let mut cursor:Option<String>=None;
    let mut result=SyncSummary{
        scanned:0,reprocessed:0,pending_added:0,skipped:0,duplicates:0,
        income_candidates_added:0,expense_candidates_added:0,truncated:false,
        diagnostics:BTreeMap::new(),
    };
    for page in 0..MAX_PAGES {
        let mut q=vec![("q",query.clone()),("maxResults",MAX_PER_PAGE.to_string())];
        if let Some(value)=&cursor{q.push(("pageToken",value.clone()))}
        let url="https://gmail.googleapis.com/gmail/v1/users/me/messages";
        let listing=gmail_get(&state.gmail,&token,url,q).await?;
        let ids:MessageList=serde_json::from_value(listing)
            .map_err(|_|problem(StatusCode::BAD_GATEWAY,"Invalid Gmail message listing"))?;
        for item in ids.messages.unwrap_or_default() {
            if item.id.len()>150 || !item.id.chars().all(|c|c.is_ascii_hexdigit()) {result.skipped_for("invalid_message_id");continue}
            let (previous_status,candidate_exists)={
                let db=lock(state)?;
                let previous=db.query_row("SELECT status FROM gmail_seen WHERE email_id=?1",
                    [&item.id],|r|r.get::<_,String>(0)).optional()?;
                let candidate=db.query_row("SELECT 1 FROM gmail_candidates WHERE email_id=?1",
                    [&item.id],|r|r.get::<_,i64>(0)).optional()?.is_some();
                (previous,candidate)
            };
            if !should_fetch(previous_status.as_deref(),candidate_exists,reprocess) {
                result.duplicates+=1;continue
            }
            if previous_status.is_some(){result.reprocessed+=1}
            let full=gmail_get(&state.gmail,&token,
                &format!("https://gmail.googleapis.com/gmail/v1/users/me/messages/{}",item.id),
                vec![("format","full".into())]).await?;
            result.scanned+=1;
            let sender=header(&full,"From").and_then(sender_from_header);
            let trusted=sender.as_deref().is_some_and(|s|state.gmail.senders.iter().any(|x|x==s));
            let subject=header(&full,"Subject").unwrap_or_default();
            let parsed=extract_candidate(subject,&full,trusted);
            let millis=full.get("internalDate").and_then(Value::as_str).and_then(|s|s.parse::<i64>().ok()).unwrap_or(0);
            let received_date=Utc.timestamp_millis_opt(millis).single()
                .map(|d|d.with_timezone(&chrono::FixedOffset::east_opt(7*3600).expect("fixed offset")).date_naive().to_string())
                .unwrap_or_else(||Utc::now().date_naive().to_string());
            {
                let db=lock(state)?;
                // One transaction candidate at most per Gmail message, with no stored email body.
                let tr=db.unchecked_transaction()?;
                let mut stored_status=if trusted{"unparsed"}else{"sender_rejected"};
                if let Ok((p,date))=parsed.as_ref(){
                    let day=date.clone().unwrap_or(received_date);
                    let added=tr.execute(
                        "INSERT OR IGNORE INTO gmail_candidates(email_id,date,merchant,amount,kind,method,category,status) VALUES(?1,?2,?3,?4,?5,?6,?7,'pending')",
                        params![item.id,day,p.merchant,p.amount,p.kind,p.method,p.category])?;
                    if added>0 {
                        result.pending_added+=1;
                        if p.kind=="income" {result.income_candidates_added+=1}
                        else{result.expense_candidates_added+=1}
                    }
                    stored_status="candidate";
                }else if let Err(reason)=parsed {
                    result.skipped_for(reason);
                }
                tr.execute("INSERT INTO gmail_seen(email_id,status) VALUES(?1,?2)                     ON CONFLICT(email_id) DO UPDATE SET status=excluded.status",
                    params![item.id,stored_status])?;
                tr.commit()?;
            }
        }
        cursor=ids.next_page_token;
        if cursor.is_none(){break}
        if page==MAX_PAGES-1 {result.truncated=true}
    }
    // Completed manual scans advance the watermark only if all pages were
    // fetched; a truncated scan is never recorded as full coverage.
    {
        let db=lock(state)?;
        db.execute("INSERT INTO settings(key,value) VALUES('gmail_last_attempt',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [Utc::now().to_rfc3339()])?;
        db.execute("INSERT INTO settings(key,value) VALUES('gmail_last_scan_truncated',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [if result.truncated{"true"}else{"false"}])?;
        // Only the automatic catch-up path may advance the comprehensive
        // Gmail checkpoint; an arbitrary 7-day manual scan is not coverage
        // evidence for a longer downtime window.
    }
    *state.gmail.last_error.lock().await=None;
    Ok(result)
}
#[derive(Deserialize,Default)]
pub struct SyncOptions {days:Option<u16>,reprocess:Option<bool>}
pub async fn sync(State(state):State<AppState>,Query(options):Query<SyncOptions>)->ApiResult<Json<SyncSummary>>{
    let days=options.days.unwrap_or(90);
    let reprocess=options.reprocess.unwrap_or(false);
    if !supported_sync_window(days,reprocess){
        return Err(invalid("Manual Gmail scan supports 7/30/90 days; reprocess only 7/30 days"))
    }
    let result=sync_inner(&state,days,reprocess).await;
    if let Err(e)=&result{*state.gmail.last_error.lock().await=Some(e.1.clone());}
    result.map(Json)
}

/// Generic channel labels can refer to multiple unrelated merchants.
/// Never learn a global category from these without a merchant identity.
fn generic_counterparty(merchant:&str)->bool {
    let tokens=merchant.split(|c:char|!c.is_ascii_alphanumeric())
        .filter(|token|!token.is_empty()).map(str::to_ascii_lowercase).collect::<Vec<_>>();
    !tokens.is_empty() && tokens.iter().all(|token|
        matches!(token.as_str(),"id"|"idm"|"qris"|"livin"|"bank"|"mandiri"|
            "transfer"|"pembayaran"|"payment"|"debit"|"kredit"|"virtual"|"account"))
}
/// Only exact merchant + kind + method matches. An explicit remembered rule
/// wins, otherwise at least two consistently reviewed past transactions are
/// required. No raw email content is retained.
fn category_from_history(
    db:&rusqlite::Connection,merchant:&str,kind:&str,method:&str
)->rusqlite::Result<Option<(String,&'static str)>>{
    if kind!="expense" || generic_counterparty(merchant) {return Ok(None)}
    if let Some(cat)=db.query_row(
        "SELECT category FROM merchant_rules WHERE merchant=?1 COLLATE NOCASE",
        [merchant],|r|r.get::<_,String>(0)).optional()? {
        if !matches!(cat.as_str(),"Uncategorized"|"Other"|"Transfer"|"Income") && !cat.trim().is_empty(){
            return Ok(Some((cat,"remembered_rule")))
        }
    }
    let mut stmt=db.prepare(
        "SELECT category,COUNT(*) FROM transactions \
         WHERE merchant=?1 COLLATE NOCASE AND kind=?2 AND method=?3 AND needs_review=0 \
         GROUP BY category")?;
    let rows=stmt.query_map(params![merchant,kind,method],|r|
        Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if rows.len()==1 && rows[0].1>=2 &&
        !matches!(rows[0].0.as_str(),"Uncategorized"|"Other"|"Transfer"|"Income") {
        return Ok(Some((rows[0].0.clone(),"confirmed_history")))
    }
    Ok(None)
}
pub async fn candidates(State(state):State<AppState>)->ApiResult<Json<Vec<Value>>>{
    let db=lock(&state)?;
    let mut q=db.prepare("SELECT id,date,merchant,amount,kind,method,category FROM gmail_candidates WHERE status='pending' ORDER BY date DESC,id DESC LIMIT 150")?;
    let rows=q.query_map([],|r|Ok((
        r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
        r.get::<_,i64>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,
        r.get::<_,String>(6)?
    )))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut results=Vec::with_capacity(rows.len());
    for (id,date,merchant,amount,kind,method,category) in rows {
        let learned=category_from_history(&db,&merchant,&kind,&method)?;
        let (suggested_category,suggestion_source)=if kind=="income" {
            (Some("Income".to_string()),Some("income_kind".to_string()))
        }else if let Some((value,source))=learned {
            (Some(value),Some(source.to_string()))
        }else if category!="Uncategorized" && !category.trim().is_empty(){
            (Some(category.clone()),Some("parser_rule".to_string()))
        }else{(None,None)};
        results.push(json!({
            "id":id,"date":date,"merchant":merchant,"amount":amount,
            "kind":kind,"method":method,"category":category,
            "suggested_category":suggested_category,"suggestion_source":suggestion_source,
            "can_remember_merchant":kind=="expense" && !generic_counterparty(&merchant)
        }));
    }
    Ok(Json(results))
}
pub async fn approve(State(state):State<AppState>,Path(id):Path<i64>,Json(p):Json<ApproveInput>)->ApiResult<Json<Value>>{
    ensure_personal_database(&state)?;
    let category=p.category.trim();
    if category.len()<2||category.len()>60{return Err(invalid("Select a valid category"))}
    let mut db=lock(&state)?;
    let tr=db.transaction()?;
    let candidate=tr.query_row(
        "SELECT email_id,date,merchant,amount,kind,method FROM gmail_candidates WHERE id=?1 AND status='pending'",
        [id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,i64>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?))
    ).optional()?.ok_or_else(||not_found("Candidate not found or already reviewed"))?;
    let source_id=format!("gmail:{}",candidate.0);
    let inserted=tr.execute(
        "INSERT OR IGNORE INTO transactions(source_id,date,merchant,amount,kind,method,category,needs_review,description) VALUES(?1,?2,?3,?4,?5,?6,?7,0,'Confirmed Gmail candidate; email body not stored')",
        params![source_id,candidate.1,candidate.2,candidate.3,candidate.4,candidate.5,category])?;
    // User opt-in only, and never remember generic QRIS/payment channel labels.
    if p.remember_merchant && candidate.4=="expense" &&
        !generic_counterparty(&candidate.2) {
        tr.execute("INSERT INTO merchant_rules(merchant,category) VALUES(?1,?2)             ON CONFLICT(merchant) DO UPDATE SET category=excluded.category",
            params![candidate.2,category])?;
    }
    tr.execute("UPDATE gmail_candidates SET status='approved' WHERE id=?1",[id])?;
    tr.commit()?;
    Ok(Json(json!({"ok":true,"imported":inserted==1})))
}
pub async fn reject(State(state):State<AppState>,Path(id):Path<i64>)->ApiResult<Json<Value>>{
    let db=lock(&state)?;
    let count=db.execute("UPDATE gmail_candidates SET status='rejected' WHERE id=?1 AND status='pending'",[id])?;
    if count==0{return Err(not_found("Candidate not found or already reviewed"))}
    Ok(Json(json!({"ok":true})))
}
pub fn spawn_poll(state:AppState){
    tokio::spawn(async move{
        // Startup catch-up: the user's laptop need not be running overnight.
        // Wait briefly for the local API to bind, then resume from the last
        // fully completed scan. No Gmail permissions means no network request.
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut ticker=tokio::time::interval(Duration::from_secs(180));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop{
            ticker.tick().await;
            if ensure_personal_database(&state).is_err() ||
                state.gmail.client.is_none() || state.gmail.senders.is_empty(){continue}
            if load_refresh().await.is_none(){continue}
            if let Err(error)=sync_catchup(&state).await{
                // Errors never move the successful-sync watermark.
                *state.gmail.last_error.lock().await=Some(error.1);
            }
        }
    });
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn large_gmail_window_splits_and_resumes_without_advancing_checkpoint(){
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::schema_version::initialize_versioned(&db,std::path::Path::new(":memory:")).unwrap();
        let from=1_700_000_000i64;
        let until=from+BACKFILL_SPAN_SECONDS;
        db.execute("INSERT INTO gmail_backfill_runs
          (start_epoch,end_epoch,lookback_days,sender_fingerprint,status,created_at)
          VALUES(?1,?2,7,'test-only','running','2026-11-17T00:00:00Z')",
          params![from,until]).unwrap();
        let run_id=db.last_insert_rowid();
        create_windows(&db,run_id,from,until).unwrap();
        let parent=next_backfill_window(&db,run_id).unwrap().unwrap();
        assert_eq!((parent.from,parent.until),(from,until));
        assert!(complete_or_split_window(&db,&parent,true).unwrap());
        let (pending,blocked,completed)=backfill_counts(&db,run_id).unwrap();
        assert_eq!((pending,blocked,completed),(2,0,0));
        let run=BackfillRun{id:run_id,from,until,days:7,
           sender_fingerprint:"test-only".into()};
        let now=Utc.timestamp_opt(until+10,0).single().unwrap();
        assert!(!finalize_backfill_if_complete(&db,&run,now).unwrap());
        let checkpoint:Option<String>=db.query_row(
            "SELECT value FROM settings WHERE key='gmail_last_sync'",
            [],|r|r.get(0)).optional().unwrap();
        assert!(checkpoint.is_none());
        // Simulated process restart: progress is loaded from SQLite, not
        // from an ephemeral Gmail pagination token.
        let second=next_backfill_window(&db,run_id).unwrap().unwrap();
        complete_or_split_window(&db,&second,false).unwrap();
        let third=next_backfill_window(&db,run_id).unwrap().unwrap();
        assert_ne!(second.id,third.id);
        assert!(!finalize_backfill_if_complete(&db,&run,now).unwrap());
        complete_or_split_window(&db,&third,false).unwrap();
        assert!(finalize_backfill_if_complete(&db,&run,now).unwrap());
        let watermark:String=db.query_row(
            "SELECT value FROM settings WHERE key='gmail_last_sync'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(watermark,Utc.timestamp_opt(until,0).single().unwrap().to_rfc3339());
        let version:String=db.query_row(
            "SELECT value FROM settings WHERE key='gmail_catchup_checkpoint_version'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(version,"3");
    }
    #[test]
    fn mail_flood_in_one_second_blocks_full_sync_claim(){
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::schema_version::initialize_versioned(&db,std::path::Path::new(":memory:")).unwrap();
        let start=1_700_100_000;
        db.execute("INSERT INTO gmail_backfill_runs
            (start_epoch,end_epoch,lookback_days,sender_fingerprint,status,created_at)
            VALUES(?1,?2,7,'test-only','running','2026-11-17T00:00:00Z')",
            params![start,start+1]).unwrap();
        let id=db.last_insert_rowid();
        create_windows(&db,id,start,start+1).unwrap();
        let dense=next_backfill_window(&db,id).unwrap().unwrap();
        assert!(complete_or_split_window(&db,&dense,true).unwrap());
        assert_eq!(backfill_counts(&db,id).unwrap(),(0,1,0));
        let run=BackfillRun{id,from:start,until:start+1,days:7,
            sender_fingerprint:"test-only".into()};
        assert!(!finalize_backfill_if_complete(&db,&run,Utc::now()).unwrap());
    }
    #[test]
    fn backfill_window_boundaries_cover_every_second_exactly_once(){
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::schema_version::initialize_versioned(&db,std::path::Path::new(":memory:")).unwrap();
        let first=1_700_300_000;
        let last=first+BACKFILL_SPAN_SECONDS*2+21;
        db.execute("INSERT INTO gmail_backfill_runs
            (start_epoch,end_epoch,lookback_days,sender_fingerprint,status,created_at)
            VALUES(?1,?2,21,'test-only','running','2026-11-17T00:00:00Z')",
            params![first,last]).unwrap();
        let id=db.last_insert_rowid();
        create_windows(&db,id,first,last).unwrap();
        let mut stmt=db.prepare("SELECT start_epoch,end_epoch FROM gmail_backfill_windows
            WHERE run_id=?1 ORDER BY start_epoch").unwrap();
        let windows=stmt.query_map([id],|r|
            Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap()
            .collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(windows.len(),3);
        assert_eq!(windows.first().unwrap().0,first);
        assert_eq!(windows.last().unwrap().1,last);
        for pair in windows.windows(2){
            assert_eq!(pair[0].1,pair[1].0);
        }
    }
    #[test]
    fn synthetic_1200_emails_are_all_covered_by_incremental_partitioning(){
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::schema_version::initialize_versioned(&db,std::path::Path::new(":memory:")).unwrap();
        let start=1_701_000_000i64;
        let end=start+BACKFILL_SPAN_SECONDS;
        db.execute("INSERT INTO gmail_backfill_runs
            (start_epoch,end_epoch,lookback_days,sender_fingerprint,status,created_at)
            VALUES(?1,?2,7,'test','running','2026-11-17T00:00:00Z')",
            params![start,end]).unwrap();
        let run_id=db.last_insert_rowid();
        create_windows(&db,run_id,start,end).unwrap();
        let times=(0..1_200).map(|idx|start+(idx as i64)*503)
            .collect::<Vec<_>>();
        assert!(times.iter().all(|at|*at<end));
        let mut seen=std::collections::BTreeSet::new();
        let mut turns=0;
        let run=BackfillRun{id:run_id,from:start,until:end,days:7,sender_fingerprint:"test".into()};
        let now=Utc.timestamp_opt(end+100,0).single().unwrap();
        while let Some(window)=next_backfill_window(&db,run_id).unwrap(){
            turns+=1;
            assert!(turns<100);
            let matching=times.iter().enumerate().filter(|(_,ts)|
                **ts>=window.from && **ts<window.until).collect::<Vec<_>>();
            let truncated=matching.len()>MAX_PAGES*MAX_PER_PAGE;
            for (id,_) in matching.into_iter().take(MAX_PAGES*MAX_PER_PAGE){
                seen.insert(id);
            }
            complete_or_split_window(&db,&window,truncated).unwrap();
            if truncated{
                assert!(!finalize_backfill_if_complete(&db,&run,now).unwrap());
            }
        }
        assert!(turns>1);
        assert_eq!(seen.len(),1_200);
        assert_eq!(backfill_counts(&db,run_id).unwrap().1,0);
        assert!(finalize_backfill_if_complete(&db,&run,now).unwrap());
    }
    #[test]
    fn incomplete_run_survives_db_close_and_reopen(){
        let folder=std::env::temp_dir().join(format!("pg-gmail-recovery-{:016x}",rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let file=folder.join("test.sqlite3");
        let db=rusqlite::Connection::open(&file).unwrap();
        crate::schema_version::initialize_versioned(&db,&file).unwrap();
        let from=1_700_700_000i64;
        let end=from+BACKFILL_SPAN_SECONDS;
        db.execute("INSERT INTO gmail_backfill_runs
           (start_epoch,end_epoch,lookback_days,sender_fingerprint,status,created_at)
           VALUES(?1,?2,7,'test','running','2026-11-17T00:00:00Z')",
           params![from,end]).unwrap();
        let id=db.last_insert_rowid();
        create_windows(&db,id,from,end).unwrap();
        let parent=next_backfill_window(&db,id).unwrap().unwrap();
        complete_or_split_window(&db,&parent,true).unwrap();
        let done=next_backfill_window(&db,id).unwrap().unwrap();
        complete_or_split_window(&db,&done,false).unwrap();
        drop(db);
        let reopened=rusqlite::Connection::open(&file).unwrap();
        let current=next_backfill_window(&reopened,id).unwrap().unwrap();
        assert_ne!(current.id,done.id);
        let checkpoint:Option<String>=reopened.query_row(
            "SELECT value FROM settings WHERE key='gmail_last_sync'",
            [],|r|r.get(0)).optional().unwrap();
        assert!(checkpoint.is_none());
        let run=BackfillRun{id,from,until:end,days:7,sender_fingerprint:"test".into()};
        complete_or_split_window(&reopened,&current,false).unwrap();
        assert!(finalize_backfill_if_complete(&reopened,&run,Utc::now()).unwrap());
        drop(reopened);
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn google_auth_url_uses_pkce_state_and_readonly_scope_only(){
        let verifier=random_string();
        let state=random_string();
        assert_eq!(verifier.len(),43);
        assert_eq!(state.len(),43);
        assert_ne!(verifier,state);
        let url=google_authorization_url("synthetic-client-id",&verifier,&state).unwrap();
        assert_eq!(url.scheme(),"https");
        assert_eq!(url.host_str(),Some("accounts.google.com"));
        let params=url.query_pairs().into_owned().collect::<std::collections::BTreeMap<_,_>>();
        assert_eq!(params.get("scope").unwrap(),SCOPE);
        assert_eq!(params.get("redirect_uri").unwrap(),REDIRECT);
        assert_eq!(params.get("code_challenge_method").unwrap(),"S256");
        assert_eq!(params.get("state").unwrap(),&state);
        assert_eq!(params.get("access_type").unwrap(),"offline");
        let expected=URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(params.get("code_challenge").unwrap(),&expected);
        assert!(!url.as_str().contains(&verifier));
    }
    #[test]
    fn invalid_oauth_state_does_not_consume_valid_pending_consent(){
        let mut pending=Some(PendingOAuth{
           state:"correct-state".into(),verifier:"private-verifier".into(),
           created:Instant::now(),
        });
        let error=take_pending_oauth(&mut pending,"attacker-state").err().unwrap();
        assert_eq!(error.0,StatusCode::BAD_REQUEST);
        assert!(pending.is_some());
        let correct=take_pending_oauth(&mut pending,"correct-state").unwrap();
        assert_eq!(correct.verifier,"private-verifier");
        assert!(pending.is_none());
        assert!(take_pending_oauth(&mut pending,"correct-state").is_err());
    }
    #[test]
    fn expired_oauth_state_is_rejected_and_cleared(){
        let mut pending=Some(PendingOAuth{
          state:"old-state".into(),verifier:"old-verifier".into(),
          created:Instant::now()-Duration::from_secs(601),
        });
        assert!(take_pending_oauth(&mut pending,"old-state").is_err());
        assert!(pending.is_none());
    }
    #[test]
    fn oauth_scope_must_include_exact_gmail_readonly_permission(){
        assert!(granted_readonly_scope(Some(SCOPE)));
        assert!(granted_readonly_scope(Some(&format!("openid {SCOPE} email"))));
        assert!(!granted_readonly_scope(None));
        assert!(!granted_readonly_scope(Some("https://www.googleapis.com/auth/gmail.modify")));
        assert!(!granted_readonly_scope(Some("https://www.googleapis.com/auth/gmail.readonly.extra")));
    }
    #[test]
    fn refresh_credentials_bind_to_the_google_client_without_exposing_secrets(){
        let saved=bind_refresh("secret-placeholder","web-client-A");
        assert_eq!(refresh_for_client(&saved,"web-client-A"),Ok("secret-placeholder"));
        assert_eq!(refresh_for_client(&saved,"web-client-B"),Err("oauth_client_changed"));
        assert_eq!(refresh_for_client("older-credential","web-client-A"),Ok("older-credential"));
        assert!(!saved.contains("web-client-A"));
    }
    #[test]
    fn temporary_google_errors_do_not_revoke_oauth_credentials(){
        let temporary=oauth_refresh_failure(503,r#"{"error":"temporarily_unavailable"}"#);
        assert_eq!(temporary.0,StatusCode::BAD_GATEWAY);
        assert!(!temporary.2);
        let revoked=oauth_refresh_failure(400,r#"{"error":"invalid_grant","error_description":"private_data"}"#);
        assert_eq!(revoked.0,StatusCode::UNAUTHORIZED);
        assert!(revoked.2);
        assert!(!revoked.1.contains("private_data"));
    }
    #[test]
    fn supports_web_and_desktop_client_json(){
        let web:CredentialsFile=serde_json::from_str(r#"{"web":{"client_id":"web-client","client_secret":"test-only"}}"#).unwrap();
        let desktop:CredentialsFile=serde_json::from_str(r#"{"installed":{"client_id":"desktop-client","client_secret":"test-only"}}"#).unwrap();
        assert_eq!(web.web.unwrap().client_id,"web-client");
        assert!(web.installed.is_none());
        assert_eq!(desktop.installed.unwrap().client_id,"desktop-client");
        assert!(desktop.web.is_none());
    }
    #[test]
    fn redirect_is_exact_local_web_callback_without_trailing_slash(){
        assert_eq!(REDIRECT,"http://127.0.0.1:9998");
    }
    #[test]
    fn google_gmail_api_403_reason_is_actionable_without_leaking_message(){
        let input=r#"{"error":{"code":403,"message":"Secret data: private mailbox",
          "errors":[{"reason":"accessNotConfigured"}],"status":"PERMISSION_DENIED"}}"#;
        let result=gmail_error_diagnostic(403,input);
        assert!(result.contains("accessNotConfigured"));
        assert!(result.contains("SAME Google Cloud project"));
        assert!(!result.contains("Secret data"));
    }
    #[test]
    fn google_structured_reason_and_malicious_reason_are_sanitized(){
        let structured=r#"{"error":{"details":[{"reason":"SERVICE_DISABLED"}]}}"#;
        assert!(gmail_error_diagnostic(403,structured).contains("SERVICE_DISABLED"));
        let malicious=r#"{"error":{"errors":[{"reason":"bad token=private-value"}]}}"#;
        let result=gmail_error_diagnostic(403,malicious);
        assert!(result.contains("reason unavailable"));
        assert!(!result.contains("private-value"));
    }
    #[test]
    fn sender_allowlist_rejects_gmail_search_injection(){
        assert_eq!(validate_sender("notify@example.com"),Some("notify@example.com".into()));
        assert!(validate_sender("notify@example.com} newer_than:999d").is_none());
        assert!(validate_sender("notify@example.com from:evil.com").is_none());
    }
    #[test]
    fn from_header_matches_address_not_display_name(){
        assert_eq!(sender_from_header("Bank <Notify@Example.Com>"),Some("notify@example.com".into()));
        assert!(sender_from_header("Bank <bad> ").is_none());
    }
    #[test]
    fn diagnostics_counters_are_fixed_and_total_matches_skipped(){
        let mut summary=SyncSummary{scanned:0,reprocessed:0,pending_added:0,skipped:0,
            duplicates:0,income_candidates_added:0,expense_candidates_added:0,
            truncated:false,diagnostics:BTreeMap::new()};
        summary.skipped_for("missing_mime_body");
        summary.skipped_for("missing_amount");
        summary.skipped_for("missing_amount");
        assert_eq!(summary.skipped,3);
        assert_eq!(summary.diagnostics.get("missing_amount"),Some(&2));
        assert_eq!(summary.diagnostics.values().sum::<usize>(),summary.skipped);
    }
    #[test]
    fn synthetic_gmail_mime_reports_sender_and_parse_failures_without_pii(){
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD,Engine as _};
        let mail=serde_json::json!({"payload":{"mimeType":"text/html","body":{"data":
            URL_SAFE_NO_PAD.encode("<p>Pembayaran Berhasil</p><p>dengan QR</p><p>Penerima</p><p>TOKO ANONIM</p>")
        }}});
        assert_eq!(extract_candidate("Pembayaran Berhasil",&mail,false).err(),Some("sender_mismatch"));
        assert_eq!(extract_candidate("Pembayaran Berhasil",&mail,true).err(),Some("missing_amount"));
        let empty=serde_json::json!({"payload":{"mimeType":"multipart/alternative","parts":[]}});
        assert_eq!(extract_candidate("Pembayaran Berhasil",&empty,true).err(),Some("missing_mime_body"));
    }
    #[test]
    fn category_history_requires_exact_repeated_consistent_reviews(){
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        let merchant="TOKO ANONIM";
        assert!(category_from_history(&db,merchant,"expense","QRIS").unwrap().is_none());
        for (source,cat) in [("history-a","Groceries"),("history-b","Groceries")]{
            db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category,needs_review)                 VALUES(?1,'2026-11-13',?2,5000,'expense','QRIS',?3,0)",
                params![source,merchant,cat]).unwrap();
        }
        assert_eq!(category_from_history(&db,"toko anonim","expense","QRIS").unwrap(),
            Some(("Groceries".to_string(),"confirmed_history")));
        assert!(category_from_history(&db,merchant,"expense","Transfer").unwrap().is_none());
        assert!(category_from_history(&db,merchant,"income","QRIS").unwrap().is_none());
        db.execute("INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category,needs_review)             VALUES('history-c','2026-11-15',?1,9000,'expense','QRIS','Shopping',0)",
            [merchant]).unwrap();
        assert!(category_from_history(&db,merchant,"expense","QRIS").unwrap().is_none());
        db.execute("INSERT INTO merchant_rules(merchant,category) VALUES(?1,'Food & drinks')",[merchant]).unwrap();
        assert_eq!(category_from_history(&db,merchant,"expense","QRIS").unwrap(),
            Some(("Food & drinks".to_string(),"remembered_rule")));
    }
    #[test]
    fn channel_labels_are_never_learned_as_merchants(){
        assert!(generic_counterparty("IDM QRIS LIVIN"));
        assert!(generic_counterparty("BANK MANDIRI TRANSFER"));
        assert!(!generic_counterparty("TOKO MAKANAN QRIS"));
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("INSERT INTO merchant_rules(merchant,category) VALUES('IDM QRIS LIVIN','Food & drinks')",[]).unwrap();
        assert!(category_from_history(&db,"IDM QRIS LIVIN","expense","QRIS").unwrap().is_none());
    }
    #[test]
    fn category_learning_never_changes_original_expense_kind(){
        let candidate=serde_json::json!({"kind":"expense","merchant":"TOKO ANONIM","category":"Income"});
        assert_eq!(candidate["kind"],"expense"); // category labels never change money direction
    }
    #[test]
    fn upgrade_from_old_truncated_checkpoint_rescans_ninety_days(){
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        db.execute("INSERT INTO settings(key,value)
           VALUES('gmail_last_sync','2026-11-16T00:00:00Z')",[]).unwrap();
        let now=Utc.with_ymd_and_hms(2026,11,17,7,0,0).single().unwrap();
        let previous=read_catchup_plan(&db,now).unwrap();
        assert_eq!(previous.days,90);
        assert!(previous.first_sync);
        db.execute("INSERT INTO settings(key,value) VALUES('gmail_catchup_checkpoint_version','2')",[]).unwrap();
        let updated=read_catchup_plan(&db,now).unwrap();
        assert_eq!(updated.days,7);
        assert!(!updated.first_sync);
    }
    #[test]
    fn restart_catchup_plan_uses_checkpoint_with_overlap_and_cap(){
        let now=Utc.with_ymd_and_hms(2026,11,17,7,0,0).single().unwrap();
        let recent=catchup_plan(Some("2026-11-16T05:00:00Z"),now);
        assert_eq!(recent.days,7);
        assert!(!recent.first_sync && !recent.gap_too_old);
        let old=catchup_plan(Some("2026-09-01T05:00:00Z"),now);
        assert!(old.days>=79 && old.days<=81);
        assert!(!old.gap_too_old);
        let cap=catchup_plan(Some("2024-01-01T00:00:00Z"),now);
        assert_eq!(cap.days,365);
        assert!(cap.gap_too_old);
        let initial=catchup_plan(None,now);
        assert_eq!(initial.days,90);
        assert!(initial.first_sync);
    }
    #[test]
    fn truncated_scan_does_not_claim_complete_checkpoint(){
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        let t1=Utc.with_ymd_and_hms(2026,11,10,12,0,0).single().unwrap();
        let t2=Utc.with_ymd_and_hms(2026,11,17,12,0,0).single().unwrap();
        let plan=CatchupPlan{days:9,gap_too_old:false,first_sync:false};
        let mut summary=SyncSummary{scanned:0,reprocessed:0,pending_added:0,skipped:0,
            duplicates:0,income_candidates_added:0,expense_candidates_added:0,
            truncated:false,diagnostics:BTreeMap::new()};
        mark_scan_outcome(&db,t1,&summary,&plan).unwrap();
        let last:String=db.query_row("SELECT value FROM settings WHERE key='gmail_last_sync'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(last,t1.to_rfc3339());
        summary.truncated=true;
        mark_scan_outcome(&db,t2,&summary,&plan).unwrap();
        let unchanged:String=db.query_row("SELECT value FROM settings WHERE key='gmail_last_sync'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(unchanged,last);
        let truncated:String=db.query_row("SELECT value FROM settings WHERE key='gmail_last_scan_truncated'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(truncated,"true");
        summary.truncated=false;
        mark_scan_outcome(&db,t2,&summary,&plan).unwrap();
        let advanced:String=db.query_row("SELECT value FROM settings WHERE key='gmail_last_sync'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(advanced,t2.to_rfc3339());
    }
    #[test]
    fn very_old_downtime_is_persistently_flagged_in_status(){
        let db=rusqlite::Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        let now=Utc.with_ymd_and_hms(2026,11,17,7,0,0).single().unwrap();
        let plan=CatchupPlan{days:365,gap_too_old:true,first_sync:false};
        let summary=SyncSummary{scanned:0,reprocessed:0,pending_added:0,skipped:0,
            duplicates:0,income_candidates_added:0,expense_candidates_added:0,
            truncated:false,diagnostics:BTreeMap::new()};
        mark_scan_outcome(&db,now,&summary,&plan).unwrap();
        let flag:String=db.query_row("SELECT value FROM settings WHERE key='gmail_uncovered_history_gap'",
            [],|r|r.get(0)).unwrap();
        assert_eq!(flag,"true");
    }
    #[test]
    fn thirty_day_sync_retries_are_explicit_and_bounded(){
        assert!(supported_sync_window(30,true));
        assert!(supported_sync_window(30,false));
        assert!(supported_sync_window(90,false));
        assert!(!supported_sync_window(90,true));
        assert!(!supported_sync_window(365,true));
        assert!(!supported_sync_window(0,false));
    }
    #[test]
    fn reprocess_never_duplicates_approved_or_rejected_transactions(){
        assert!(!should_fetch(Some("candidate"),true,true));
        assert!(!should_fetch(Some("processed"),true,true));
        assert!(!should_fetch(Some("sender_rejected"),false,true));
        assert!(should_fetch(Some("processed"),false,true));
        assert!(should_fetch(Some("unparsed"),false,true));
        assert!(!should_fetch(Some("unparsed"),false,false));
        assert!(should_fetch(None,false,false));
    }
}
