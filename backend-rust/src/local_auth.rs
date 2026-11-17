//! Per-process local API handshake between Rust and Vite dev proxy.
//! Token is never served in frontend code or JSON; not a defense against
//! malicious code already running as the same OS user.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD,Engine as _};
use rand::{rngs::OsRng,RngCore};
use std::{error::Error,fs::{self,OpenOptions},io::Write,path::{Path,PathBuf}};

pub const TOKEN_HEADER:&str="x-pennyglide-local-token";
pub fn token_path()->PathBuf{
    std::env::var_os("PENNYGLIDE_LOCAL_AUTH_FILE")
        .map(PathBuf::from).unwrap_or_else(||PathBuf::from("data/.local-api-token"))
}
fn private_file(path:&Path)->std::io::Result<std::fs::File>{
    let mut options=OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]{
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
/// Caller must have bound the TCP port first to avoid rotating another
/// running instance's Vite proxy token.
pub fn rotate_token()->Result<String,Box<dyn Error>>{
    let path=token_path();
    if let Some(parent)=path.parent(){fs::create_dir_all(parent)?;}
    let mut secret=[0u8;32];OsRng.fill_bytes(&mut secret);
    let value=URL_SAFE_NO_PAD.encode(secret);
    let mut nonce=[0u8;8];OsRng.fill_bytes(&mut nonce);
    let staging=path.with_extension(format!("new-{}",URL_SAFE_NO_PAD.encode(nonce)));
    let mut file=private_file(&staging)?;
    if let Err(e)=file.write_all(value.as_bytes()).and_then(|_|file.sync_all()){
        drop(file);let _=fs::remove_file(&staging);return Err(Box::new(e))
    }
    drop(file);
    if path.exists(){fs::remove_file(&path)?;}
    if let Err(e)=fs::rename(&staging,&path){
        let _=fs::remove_file(&staging);
        return Err(Box::new(e))
    }
    Ok(value)
}
pub fn valid_token_format(value:&str)->bool{
    value.len()==43&&value.bytes().all(|b|
        b.is_ascii_alphanumeric()||b==b'_'||b==b'-')
}
pub fn token_matches(expected:&str,provided:Option<&str>)->bool{
    let Some(provided)=provided else{return false};
    if !valid_token_format(provided){return false}
    if expected.len()!=provided.len(){return false}
    let mut different=0u8;
    for (a,b) in expected.bytes().zip(provided.bytes()){
        different|=a^b;
    }
    different==0
}
pub fn exempt_path(path:&str,method:&axum::http::Method)->bool{
    *method==axum::http::Method::GET &&
      matches!(path,"/api/health"|"/api/gmail/callback"|"/")
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn local_token_matches_only_exact_random_format(){
        let test="A".repeat(43);
        assert!(token_matches(&test,Some(&test)));
        assert!(!token_matches(&test,None));
        assert!(!token_matches(&test,Some(&"B".repeat(43))));
        assert!(!token_matches(&test,Some("too-short")));
        assert!(exempt_path("/api/gmail/callback",&axum::http::Method::GET));
        assert!(!exempt_path("/api/backup/download",&axum::http::Method::GET));
        assert!(!exempt_path("/api/gmail/callback",&axum::http::Method::POST));
    }
}
