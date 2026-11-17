//! Conservative extraction of Mandiri notification candidates from Gmail MIME.
//! Never persist raw email bodies, account numbers, reference numbers or customer PAN.
use crate::{parse_idr_amount, ParsedNotification};
use chrono::NaiveDate;
use regex::Regex;
use scraper::Html;
use serde_json::Value;

fn decoded_part(part: &Value) -> Option<String> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let encoded=part.get("body")?.get("data")?.as_str()?;
    let decoded=URL_SAFE_NO_PAD.decode(encoded.trim_end_matches('=')).ok()?;
    if decoded.len()>100_000{return None}
    Some(String::from_utf8_lossy(&decoded).chars().take(25_000).collect())
}
fn html_as_text(html:&str)->String{
    let doc=Html::parse_document(html);
    let mut output=String::with_capacity(html.len().min(24_000));
    for node in doc.root_element().descendants() {
        if let Some(element)=node.value().as_element(){
            if matches!(element.name(),"p"|"div"|"br"|"tr"|"td"|"th"|"li"|"h1"|"h2"|"h3"|"section"){
                output.push('\n');
            }
        }
        if let Some(text)=node.value().as_text(){
            if node.ancestors().any(|ancestor|ancestor.value().as_element().is_some_and(
                |el|matches!(el.name(),"style"|"script"|"noscript"|"svg"))){continue}
            // In Mandiri templates adjacent spans can represent a label and its
            // value without a block tag. A separator preserves field boundaries.
            if !output.chars().last().is_none_or(char::is_whitespace)
                && !text.chars().next().is_none_or(char::is_whitespace) {
                output.push(' ');
            }
            output.push_str(text);
        }
    }
    output.lines().map(str::trim).filter(|line|!line.is_empty())
        .collect::<Vec<_>>().join("\n").chars().take(25_000).collect()
}
/// Prefer plain text first, but test HTML too if plain text lacks transaction details.
pub fn message_text_variants(message:&Value)->Vec<String>{
    fn collect(part:&Value,depth:usize,items:&mut Vec<(bool,String)>){
        if depth>8 || items.len()>=10{return}
        let mime=part.get("mimeType").and_then(Value::as_str).unwrap_or("");
        if mime.eq_ignore_ascii_case("text/plain"){
            if let Some(text)=decoded_part(part){items.push((true,text))}
        }else if mime.eq_ignore_ascii_case("text/html"){
            if let Some(text)=decoded_part(part){items.push((false,html_as_text(&text)))}
        }
        if let Some(children)=part.get("parts").and_then(Value::as_array){
            for child in children{collect(child,depth+1,items)}
        }
    }
    let mut parts=Vec::new();
    if let Some(payload)=message.get("payload"){collect(payload,0,&mut parts)}
    parts.sort_by_key(|item|!item.0);
    parts.into_iter().map(|(_,v)|v).filter(|s|!s.trim().is_empty()).collect()
}

fn field(lines:&[&str],names:&[&str])->Option<String>{
    for name in names{
        for (i,line) in lines.iter().enumerate(){
            let line=line.trim();
            if line.eq_ignore_ascii_case(name)||line.eq_ignore_ascii_case(&format!("{name}:")){
                let value=lines.get(i+1)?.trim();
                if !value.is_empty(){return Some(value.to_owned())}
            }
            if line.len()<=name.len() || !line.is_char_boundary(name.len()) {continue}
            let Some(prefix)=line.get(..name.len()) else {continue};
            if !prefix.eq_ignore_ascii_case(name){continue}
            let trailing=&line[name.len()..];
            // Permit HTML templates that render "Penerima TOKO" or
            // "Nominal Transaksi Rp 3.000,00" on one line. Require a clear
            // separator to avoid treating "Penerimaan" as "Penerima".
            if let Some(first)=trailing.chars().next() {
                if first==':' || first=='-' || first.is_whitespace() {
                    let value=trailing.trim_start_matches(|c:char|
                        c==':' || c=='-' || c.is_whitespace()).trim();
                    if !value.is_empty(){return Some(value.to_owned())}
                }
            }
        }
    }
    None
}
fn numeric_rupiah(field_value:&str)->Option<i64>{
    let re=Regex::new(r"(?i)(?:Rp\.?|IDR)\s*([0-9][0-9.,]*)").ok()?;
    let raw=re.captures(field_value)?.get(1)?.as_str();
    parse_idr_amount(raw)
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum ParseIssue {
    UnsupportedStatus,
    UnsupportedFormat,
    UnsupportedPaymentFormat,
    UnsupportedTransferFormat,
    UnsupportedIncomeFormat,
    MissingMerchant,
    InvalidMerchant,
    MissingAmount,
}
impl ParseIssue {
    pub fn code(self)->&'static str {
        match self {
            Self::UnsupportedStatus=>"unsupported_status",
            Self::UnsupportedFormat=>"unsupported_format",
            Self::UnsupportedPaymentFormat=>"unsupported_payment_format",
            Self::UnsupportedTransferFormat=>"unsupported_transfer_format",
            Self::UnsupportedIncomeFormat=>"unsupported_income_format",
            Self::MissingMerchant=>"missing_merchant",
            Self::InvalidMerchant=>"invalid_merchant",
            Self::MissingAmount=>"missing_amount",
        }
    }
    pub fn priority(self)->u8 {
        match self {
            Self::UnsupportedStatus=>1,
            Self::UnsupportedFormat|Self::UnsupportedPaymentFormat|Self::UnsupportedTransferFormat|Self::UnsupportedIncomeFormat=>2,
            Self::MissingMerchant=>3,
            Self::InvalidMerchant=>4,
            Self::MissingAmount=>5,
        }
    }
}
/// Returns only fixed diagnostic codes; no subject, merchant, amount or email body.
pub fn parse_mandiri_diagnosed(subject:&str,text:&str)->Result<(ParsedNotification,Option<String>),ParseIssue>{
    let subj=subject.to_lowercase();
    let normalized=text.replace('\r',"\n").replace('\u{a0}'," ");
    let lines=normalized.lines().map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>();
    let lower=normalized.to_lowercase();
    // Trust is established separately by the verified From-address allowlist.
    // Marketing notices or transfers with ambiguous status must not enter the ledger.
    // Recognize incoming money only when the notice *explicitly* describes an
    // inbound credit and confirms success/receipt. Generic transfers are debits.
    let incoming_subject=["dana masuk","transfer masuk","uang masuk","transfer diterima",
        "penerimaan dana","dana diterima","kredit masuk"]
        .iter().any(|word|subj.contains(word));
    let success=subj.contains("berhasil")||subj.contains("diterima")||
        (incoming_subject&&(lower.contains("berhasil")||lower.contains("telah diterima")));
    if !success {return Err(ParseIssue::UnsupportedStatus)}
    let qris=(subj.contains("pembayaran") && (lower.contains("dengan qr")||lower.contains("qris")))
        ||subj.contains("qris");
    let transfer=!incoming_subject && subj.contains("transfer") && success;
    if !qris&&!transfer&&!incoming_subject {
        return Err(if subj.contains("pembayaran"){
            ParseIssue::UnsupportedPaymentFormat
        }else if subj.contains("transfer"){
            ParseIssue::UnsupportedTransferFormat
        }else if subj.contains("masuk") || subj.contains("diterima") || subj.contains("penerimaan"){
            ParseIssue::UnsupportedIncomeFormat
        }else{
            ParseIssue::UnsupportedFormat
        })
    }
    let merchant=if incoming_subject {
        field(&lines,&["Nama Pengirim","Pengirim","Nama Penyetor",
            "Sumber Dana","Asal Dana","Asal Transfer"])
    }else{
        field(&lines,&["Nama Penerima","Penerima","Nama Merchant","Merchant","Tujuan Transfer"])
    }.ok_or(ParseIssue::MissingMerchant)?;
    let merchant=merchant.trim();
    if !(2..=130).contains(&merchant.chars().count()) ||
        merchant.chars().all(|c|c.is_ascii_digit()) ||
        merchant.to_lowercase().starts_with("no.") ||
        Regex::new(r"[0-9]{8,}").map_err(|_|ParseIssue::InvalidMerchant)?.is_match(merchant){
        return Err(ParseIssue::InvalidMerchant)
    }
    let amount_text=if incoming_subject {
        field(&lines,&["Nominal Dana Masuk","Jumlah Diterima","Nominal Diterima",
            "Total Diterima","Jumlah Penerimaan","Nominal Transaksi",
            "Nominal Transfer","Jumlah Transfer","Nominal","Jumlah"])
    }else{
        field(&lines,&["Nominal Transaksi","Nominal Transfer","Jumlah Transfer",
            "Jumlah Pembayaran","Total Pembayaran","Nominal","Jumlah"])
    }.ok_or(ParseIssue::MissingAmount)?;
    let amount=numeric_rupiah(&amount_text).ok_or(ParseIssue::MissingAmount)?;
    let date=field(&lines,&["Tanggal Transaksi","Tanggal"]).and_then(|text|{
        ["%d %b %Y","%d %B %Y","%d-%m-%Y","%Y-%m-%d"]
            .iter().find_map(|fmt|NaiveDate::parse_from_str(text.trim(),fmt).ok())
            .map(|d|d.to_string())
    });
    let incoming=incoming_subject;
    let category=if incoming{"Income"}
        else if merchant.to_lowercase().contains("parkir"){"Parking"}
        else {"Uncategorized"};
    let parsed=ParsedNotification{
        merchant:merchant.into(),amount,
        kind:if incoming{"income"}else{"expense"}.into(),
        method:if qris{"QRIS"}else{"Transfer"}.into(),
        category:category.into(),
        needs_review:true,
        description:"Unverified Gmail candidate; user confirmation required".into(),
    };
    Ok((parsed,date))
}
pub fn parse_mandiri(subject:&str,text:&str)->Option<(ParsedNotification,Option<String>)>{
    parse_mandiri_diagnosed(subject,text).ok()
}
#[cfg(test)]
mod tests{
    use super::*;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use serde_json::json;
    fn mime(mime:&str,body:&str)->Value{
        json!({"payload":{"mimeType":mime,"body":{"data":URL_SAFE_NO_PAD.encode(body)}}})
    }
    #[test]
    fn parser_reasons_are_fixed_and_never_include_pii(){
        assert_eq!(parse_mandiri_diagnosed("Promo","Penerima\nTOKO\nNominal\nRp 3.000,00").err().expect("synthetic sample should fail"),ParseIssue::UnsupportedStatus);
        assert_eq!(parse_mandiri_diagnosed("Pembayaran Berhasil","Penerima\nTOKO\nNominal\nRp 3.000,00").err().expect("synthetic sample should fail"),ParseIssue::UnsupportedPaymentFormat);
        assert_eq!(parse_mandiri_diagnosed("Pembayaran Berhasil","dengan QR\nNominal Transaksi\nRp 3.000,00").err().expect("synthetic sample should fail"),ParseIssue::MissingMerchant);
        assert_eq!(parse_mandiri_diagnosed("Pembayaran Berhasil","dengan QR\nPenerima\nTOKO\nNominal Transaksi\nRp 3.000,50").err().expect("synthetic sample should fail"),ParseIssue::MissingAmount);
        assert_eq!(ParseIssue::InvalidMerchant.code(),"invalid_merchant");
    }
    #[test]
    fn html_adjacent_spans_and_inline_fields_are_recoverable(){
        let html="<html><body><h2>Pembayaran Berhasil</h2>        <p>detail transaksi Anda dengan QR</p><table>        <tr><td><span>Penerima</span><strong>TOKO ANONIM PARKIR</strong></td></tr>        <tr><td><span>Nominal Transaksi</span><strong>Rp 8.000,00</strong></td></tr>        <tr><td><span>Tanggal</span><strong>12 Nov 2026</strong></td></tr>        </table></body></html>";
        let variants=message_text_variants(&mime("text/html",html));
        let (p,d)=parse_mandiri("Pembayaran Berhasil",&variants[0]).unwrap();
        assert_eq!(p.merchant,"TOKO ANONIM PARKIR");
        assert_eq!(p.amount,8000);
        assert_eq!(d.as_deref(),Some("2026-11-12"));
    }
    #[test]
    fn inline_plaintext_fields_do_not_match_unrelated_prefixes(){
        let text="Berikut detail transaksi dengan QR\n          Penerima TOKO UJI\nNominal Transaksi Rp 12.000,00";
        let (p,_)=parse_mandiri("Pembayaran Berhasil",text).unwrap();
        assert_eq!(p.merchant,"TOKO UJI");
        assert_eq!(p.amount,12000);
        assert!(parse_mandiri_diagnosed("Pembayaran Berhasil",
            "dengan QR\nPenerimaan manfaat\nNominal Transaksi Rp 12.000,00").is_err());
    }
    #[test]
    fn unsupported_payment_format_is_reported_without_unsafe_import(){
        assert_eq!(parse_mandiri_diagnosed("Pembayaran Berhasil",
            "Penerima\nTOKO\nNominal\nRp 3.000,00").err(),
            Some(ParseIssue::UnsupportedPaymentFormat));
    }
    #[test]
    fn qris_html_table_parses_nominal_date_and_parking_suggestion(){
        let html="<html><head><style>p{color:red}</style></head><body><h3>Pembayaran Berhasil</h3>\
          <p>Berikut adalah detail transaksi Anda dengan QR:</p><table>\
          <tr><td>Penerima</td><td>PARKIR PLAZA CONTOH</td></tr>\
          <tr><td>Tanggal</td><td>12 Nov 2026</td></tr>\
          <tr><td>Jam</td><td>10:19:56 WIB</td></tr>\
          <tr><td>Nominal Transaksi</td><td>Rp 3.000,00</td></tr>\
          <tr><td>No. Referensi</td><td>ANONYMIZED</td></tr></table></body></html>";
        let bodies=message_text_variants(&mime("text/html",html));
        assert_eq!(bodies.len(),1);
        assert!(!bodies[0].contains("color:red"));
        let (p,date)=parse_mandiri("Pembayaran Berhasil",&bodies[0]).unwrap();
        assert_eq!(p.amount,3000);
        assert_eq!(p.merchant,"PARKIR PLAZA CONTOH");
        assert_eq!(p.method,"QRIS");
        assert_eq!(p.category,"Parking");
        assert_eq!(p.kind,"expense");
        assert!(p.needs_review);
        assert_eq!(date.as_deref(),Some("2026-11-12"));
        assert!(!p.description.contains("ANONYMIZED"));
    }
    #[test]
    fn incoming_transfer_received_from_named_sender_is_income(){
        let email="Dana telah diterima\nNama Pengirim\nPT SUMBER CONTOH\n            Jumlah Diterima\nRp 850.000,00\nTanggal\n14 Nov 2026";
        let (p,date)=parse_mandiri("Transfer Masuk Berhasil",email).unwrap();
        assert_eq!(p.kind,"income");
        assert_eq!(p.method,"Transfer");
        assert_eq!(p.category,"Income");
        assert_eq!(p.amount,850_000);
        assert_eq!(p.merchant,"PT SUMBER CONTOH");
        assert_eq!(date.as_deref(),Some("2026-11-14"));
        assert!(p.needs_review);
    }
    #[test]
    fn incoming_without_explicit_sender_or_success_is_not_imported(){
        let message="Penerima\nNAMA PENERIMA\nJumlah Diterima\nRp 850.000,00";
        assert_eq!(parse_mandiri_diagnosed("Transfer Masuk Berhasil",message).err(),
            Some(ParseIssue::MissingMerchant));
        assert_eq!(parse_mandiri_diagnosed("Transfer Masuk Gagal",
            "Pengirim\nNAMA UJI\nJumlah Diterima\nRp 850.000,00").err(),
            Some(ParseIssue::UnsupportedStatus));
    }
    #[test]
    fn outgoing_transfer_remains_expense_when_successful(){
        let text="Penerima\nTOKO UJI\nNominal Transfer\nRp 120.000,00";
        let (p,_)=parse_mandiri("Transfer BI Fast Berhasil",text).unwrap();
        assert_eq!(p.kind,"expense");
        assert_eq!(p.amount,120_000);
    }
    #[test]
    fn plain_text_separate_labels_parse_transfer(){
        let text="Transfer dengan BI Fast Berhasil\nPenerima\nPEMILIK CONTOH\n\
                  Tanggal\n16 Nov 2026\nNominal Transaksi\nRp 50.000,00";
        let (p,date)=parse_mandiri("Transfer dengan BI Fast Berhasil",text).unwrap();
        assert_eq!(p.method,"Transfer");assert_eq!(p.amount,50_000);
        assert_eq!(date.as_deref(),Some("2026-11-16"));
    }
    #[test]
    fn reject_malformed_or_ambiguous_financial_emails(){
        assert!(parse_mandiri("Promo Berhasil","Penerima\nTOKO\nNominal Transaksi\nRp 30.000,00").is_none());
        assert!(parse_mandiri("Pembayaran Berhasil","Nominal Transaksi\nRp 30.000,00").is_none());
        assert!(parse_mandiri("Pembayaran Berhasil","Penerima\nTOKO\nNominal Transaksi\nRp 3.000,50\nDengan QR").is_none());
        assert!(parse_mandiri("Transfer Berhasil","Penerima\nTOKO\nNominal Transaksi\nRp 3.00,00").is_none());
        // Do not store a candidate recipient that looks like an account/PAN identifier.
        assert!(parse_mandiri("Transfer Berhasil","Penerima\nNAMA 123456789012\nNominal Transaksi\nRp 3.000,00").is_none());
    }
    #[test]
    fn mime_alternative_tries_html_when_plain_text_is_unusable(){
        let email=json!({"payload":{"mimeType":"multipart/alternative","parts":[
            {"mimeType":"text/plain","body":{"data":URL_SAFE_NO_PAD.encode("Bank notice")}},
            {"mimeType":"text/html","body":{"data":URL_SAFE_NO_PAD.encode(
                "<p>Pembayaran Berhasil</p><p>dengan QR</p><p>Penerima</p><p>TOKO CONTOH</p><p>Nominal Transaksi</p><p>Rp 4.000,00</p>")}}
        ]}});
        let variants=message_text_variants(&email);
        assert_eq!(variants.len(),2);
        assert!(parse_mandiri("Pembayaran Berhasil",&variants[0]).is_none());
        assert_eq!(parse_mandiri("Pembayaran Berhasil",&variants[1]).unwrap().0.amount,4000);
    }
}
