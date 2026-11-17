//! Formal-looking but unaudited snapshot of Pennyglide personal cash flow.
//! Deliberately separate from the pooled Investments accounting workbook.
use crate::{goals,lock,money_state,setting,transactions,ApiError,ApiResult,AppState};
use crate::investment_ledger::{excel_date,excel_headers,excel_money,excel_text,excel_title};
use axum::{body::Body,extract::State,http::{header,HeaderMap,HeaderValue,StatusCode},
    response::{IntoResponse,Response}};
use chrono::{Local,Utc};
use rusqlite::Connection;
use rust_xlsxwriter::{Format,FormatAlign,Workbook};
use std::collections::BTreeMap;

fn generate(db:&Connection)->ApiResult<Vec<u8>>{
    let transactions=transactions(db)?;
    let money=money_state(db)?;
    let goals=goals(db)?;
    let mode=setting(db,"data_mode")?.unwrap_or_else(||"demo".into());
    let mut monthly:BTreeMap<String,(i64,i64)>=BTreeMap::new();
    let mut total_income=0i64;
    let mut total_expense=0i64;
    for t in &transactions{
        let month=t.date.chars().take(7).collect::<String>();
        let entry=monthly.entry(month).or_default();
        if t.kind=="income"{entry.0+=t.amount;total_income+=t.amount;}
        else{entry.1+=t.amount;total_expense+=t.amount;}
    }
    let title_date=Utc::now().format("%d %b %Y · %H:%M UTC");
    let subtitle=format!("Dicetak: {title_date} | IDR | {} | LAPORAN INTERNAL — BUKAN AUDIT",
        if mode=="personal"{"DATA PERSONAL"}else{"DATA DEMO"});
    let mut wb=Workbook::new();
    {
        let ws=wb.add_worksheet();ws.set_name("Ringkasan Keuangan")?;
        excel_title(ws,"LAPORAN KEUANGAN PRIBADI",&subtitle,7)?;
        ws.set_column_width(0,38)?;ws.set_column_width(1,27)?;
        for c in 2..=7{ws.set_column_width(c,16)?;}
        excel_headers(ws,4,&["INDIKATOR KEUANGAN","JUMLAH / STATUS"])?;
        let entries=[
            ("Status saldo",if money.balance_mode=="opening"{"Saldo awal"}else{"Checkpoint saldo terkini"}),
        ];
        excel_text(ws,5,0,entries[0].0)?;excel_text(ws,5,1,entries[0].1)?;
        let data=[
            ("Saldo acuan (IDR)",money.bank_balance),
            ("Mutasi kas setelah saldo acuan (IDR)",money.net_change),
            ("Saldo estimasi (IDR)",money.estimated_balance),
            ("Alokasi tujuan (IDR)",money.reserved),
            ("Available to Spend (IDR)",money.available),
            ("Pendapatan tercatat (IDR)",total_income),
            ("Pengeluaran tercatat (IDR)",total_expense),
            ("Net cash flow tercatat (IDR)",total_income-total_expense),
        ];
        for(i,(name,amount))in data.iter().enumerate(){
            let row=6+i as u32;
            excel_text(ws,row,0,name)?;
            excel_money(ws,row,1,*amount)?;
            ws.set_row_height(row,24)?;
        }
        let note=Format::new().set_background_color("#E8F0F6")
            .set_font_color("#37485B").set_text_wrap();
        ws.merge_range(16,0,18,7,
            "Pennyglide adalah ledger pribadi berbasis data manual dan kandidat Gmail yang telah dikonfirmasi. Saldo estimasi bukan saldo bank live. Pembelian investasi dan transfer ke rekening sekuritas tidak boleh dicatat sebagai biaya konsumsi atau pendapatan baru tanpa klasifikasi yang tepat.",
            &note)?;
        ws.merge_range(20,0,21,7,
            "Bukan laporan keuangan yang diaudit atau diverifikasi oleh bank. Data investasi bersama dan klaim pihak ketiga diekspor terpisah dari tab Investments.",
            &note)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Arus Kas Bulanan")?;
        excel_title(ws,"REKAP ARUS KAS BULANAN",&subtitle,4)?;
        for (i,w) in [21.,26.,26.,26.,15.].iter().enumerate(){ws.set_column_width(i as u16,*w)?;}
        excel_headers(ws,5,&["Bulan","Pemasukan (IDR)","Pengeluaran (IDR)","Net cash flow (IDR)","Status"])?;
        for(i,(month,(income,expense))) in monthly.iter().enumerate(){
            let row=6+i as u32;
            excel_text(ws,row,0,month)?;
            excel_money(ws,row,1,*income)?;
            excel_money(ws,row,2,*expense)?;
            ws.write_formula_with_format(row,3,
                rust_xlsxwriter::Formula::new(format!("=B{}-C{}",row+1,row+1)),
                &Format::new().set_num_format(r#""Rp" #,##0;[Red]("Rp" #,##0);"-""#))?;
            excel_text(ws,row,4,"Tercatat")?;
        }
        if !monthly.is_empty(){ws.autofilter(5,0,5+monthly.len() as u32,4)?;}
        ws.set_freeze_panes(6,1)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Buku Transaksi")?;
        excel_title(ws,"BUKU BESAR TRANSAKSI PRIBADI",&subtitle,8)?;
        for(i,w) in [19.,31.,19.,21.,23.,23.,24.,40.,15.].iter().enumerate(){
            ws.set_column_width(i as u16,*w)?;
        }
        excel_headers(ws,5,&["Tanggal","Sumber / merchant","Metode","Kategori",
            "Masuk (IDR)","Keluar (IDR)","Mutasi (IDR)","Keterangan","Status"])?;
        for(i,t)in transactions.iter().enumerate(){
            let row=6+i as u32;
            excel_date(ws,row,0,&t.date)?;
            excel_text(ws,row,1,&t.merchant)?;
            excel_text(ws,row,2,&t.method)?;
            excel_text(ws,row,3,&t.category)?;
            excel_money(ws,row,4,if t.kind=="income"{t.amount}else{0})?;
            excel_money(ws,row,5,if t.kind=="expense"{t.amount}else{0})?;
            excel_money(ws,row,6,if t.kind=="income"{t.amount}else{-t.amount})?;
            excel_text(ws,row,7,&t.description)?;
            excel_text(ws,row,8,if t.needs_review==0{"Terverifikasi pengguna"}else{"Perlu review kategori"})?;
        }
        if !transactions.is_empty(){
            ws.autofilter(5,0,5+transactions.len() as u32,8)?;
        }
        ws.set_freeze_panes(6,2)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Tujuan Tabungan")?;
        excel_title(ws,"ALOKASI TUJUAN TABUNGAN",&subtitle,5)?;
        for(i,w)in [33.,25.,25.,25.,18.,18.].iter().enumerate(){
            ws.set_column_width(i as u16,*w)?;
        }
        excel_headers(ws,5,&["Tujuan","Target (IDR)","Alokasi virtual (IDR)",
            "Dana tertutup (IDR)","Kemajuan (%)","Status"])?;
        for(i,g)in goals.iter().enumerate(){
            let row=6+i as u32;
            excel_text(ws,row,0,&g.name)?;
            excel_money(ws,row,1,g.target)?;
            excel_money(ws,row,2,g.allocated)?;
            excel_money(ws,row,3,g.funded)?;
            ws.write_number_with_format(row,4,g.progress,
                &Format::new().set_num_format("0.0\"%\"")
                    .set_align(FormatAlign::Right))?;
            excel_text(ws,row,5,if g.funded>=g.target{"Tercapai"}else{"Berjalan"})?;
        }
        if !goals.is_empty(){ws.autofilter(5,0,5+goals.len() as u32,5)?;}
        ws.set_freeze_panes(6,1)?;
    }
    {
        let ws=wb.add_worksheet();ws.set_name("Catatan")?;
        excel_title(ws,"CATATAN PENYUSUNAN LAPORAN",&subtitle,5)?;
        for c in 0..=5{ws.set_column_width(c,21)?;}
        let notes=[
            ("Basis laporan","Pencatatan kas personal sesuai transaksi di SQLite; laporan ini tidak mengambil saldo bank langsung atau mengaudit bukti transaksi."),
            ("Saldo","Saldo acuan mungkin saldo awal atau checkpoint terkini. Available to Spend dikurangi virtual goal reserve. Data harus direkonsiliasi dengan rekening bank."),
            ("Klasifikasi","Pemasukan dan pengeluaran hanya transaksi yang telah tercatat. Kandidat Gmail pending tidak masuk buku besar sebelum dikonfirmasi."),
            ("Periode","Ringkasan mencakup seluruh ledger hingga tanggal ekspor; bulanan memakai tanggal transaksi yang dicatat."),
            ("Pembatasan investasi","Investasi gabungan dan hak pihak ketiga tidak otomatis masuk kekayaan pribadi. Gunakan ekspor Investments terpisah."),
            ("Status","Laporan manajemen internal, belum diaudit, bukan konfirmasi resmi bank, dan bukan laporan keuangan sesuai seluruh persyaratan SAK."),
        ];
        let heading=Format::new().set_background_color("#E3EDF4").set_bold().set_font_color("#172C47");
        let detail=Format::new().set_text_wrap().set_font_color("#43546A");
        for(i,(name,note))in notes.iter().enumerate(){
            let row=5+i as u32*4;
            ws.merge_range(row,0,row,5,name,&heading)?;
            ws.merge_range(row+1,0,row+3,5,note,&detail)?;
            ws.set_row_height(row,25)?;
            for r in row+1..=row+3{ws.set_row_height(r,22)?;}
        }
    }
    wb.save_to_buffer().map_err(|_|ApiError(StatusCode::INTERNAL_SERVER_ERROR,
        "Failed to produce personal finance workbook".into()))
}
pub async fn export(State(s):State<AppState>)->ApiResult<Response>{
    let bytes={let db=lock(&s)?;generate(&db)?};
    let filename=format!("Pennyglide_Laporan_Keuangan_{}.xlsx",Local::now().format("%Y%m%d"));
    let mut headers=HeaderMap::new();
    headers.insert(header::CONTENT_TYPE,HeaderValue::from_static(
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"));
    headers.insert(header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .map_err(|_|ApiError(StatusCode::INTERNAL_SERVER_ERROR,"Invalid report name".into()))?);
    headers.insert(header::CACHE_CONTROL,HeaderValue::from_static("no-store"));
    Ok((headers,Body::from(bytes)).into_response())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_cashflow_report_exports_real_xlsx(){
        let db=Connection::open_in_memory().unwrap();
        crate::initialize(&db).unwrap();
        let bytes=generate(&db).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        assert!(bytes.len()>6000);
        std::fs::write("/tmp/pennyglide_personal_finance_report_test.xlsx",&bytes).unwrap();
    }
}
