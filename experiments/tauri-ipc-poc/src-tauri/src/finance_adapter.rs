//! Stage-2 finance IPC boundary, deliberately SYNTHETIC ONLY.
//!
//! DTO fields align with existing Pennyglide MoneyState, Totals and
//! Transaction API types. This is not the real money_state business logic:
//! production opening/current balance anchor semantics remain unmodified.
//! Extract the finance engine into a shared crate before connecting real data.
use crate::store;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use std::{error::Error, path::Path};

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct MoneyPreview {
    pub bank_balance: i64,
    pub estimated_balance: i64,
    pub net_change: i64,
    pub balance_mode: &'static str,
    pub anchor_date: Option<String>,
    pub reserved: i64,
    pub available: i64,
    pub unfunded: i64,
    pub last_verified: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct TotalsPreview {
    pub income: i64,
    pub expense: i64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct FinanceOverviewPreview {
    pub source: &'static str,
    pub data_mode: &'static str,
    pub balance: MoneyPreview,
    pub totals: TotalsPreview,
    pub transaction_count: i64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct TransactionPreview {
    pub id: i64,
    pub kind: String,
    pub amount: i64,
}

/// No request parameters, user-selected paths, credentials, SQL strings,
/// writes, or arbitrary filesystem access. Synthetic opening mode ONLY.
pub fn overview(db_path: &Path) -> Result<FinanceOverviewPreview, Box<dyn Error>> {
    let data = store::read_snapshot(db_path)?;
    let net_change = data.income_idr
        .checked_sub(data.expenses_idr)
        .ok_or("Synthetic cashflow overflow")?;
    Ok(FinanceOverviewPreview {
        source: data.source,
        data_mode: "synthetic",
        balance: MoneyPreview {
            bank_balance: data.opening_balance_idr,
            estimated_balance: data.balance_idr,
            net_change,
            balance_mode: "opening",
            anchor_date: None,
            reserved: 0,
            available: data.balance_idr.max(0),
            unfunded: 0,
            last_verified: None,
        },
        totals: TotalsPreview {
            income: data.income_idr,
            expense: data.expenses_idr,
        },
        transaction_count: data.transaction_count,
    })
}

pub fn recent_transactions(db_path: &Path) -> Result<Vec<TransactionPreview>, Box<dyn Error>> {
    // Explicitly verify the synthetic marker before querying.
    store::verify_synthetic_fixture(db_path)?;
    let db = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = db.prepare(
        "SELECT id, kind, amount_idr FROM poc_transactions
         ORDER BY id DESC LIMIT 10",
    )?;
    let rows = statement.query_map([], |row| Ok(TransactionPreview {
        id: row.get(0)?,
        kind: row.get(1)?,
        amount: row.get(2)?,
    }))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

    fn temp_dir() -> PathBuf {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("pennyglide-finance-contract-{}-{nonce}",std::process::id()))
    }

    #[test]
    fn overview_uses_existing_synthetic_balance_and_money_state_keys() {
        let directory=temp_dir();
        let file=store::prepare_synthetic_db(&directory).unwrap();
        let result=overview(&file).unwrap();
        assert_eq!(result.source,"synthetic-only");
        assert_eq!(result.data_mode,"synthetic");
        assert_eq!(result.balance.balance_mode,"opening");
        assert_eq!(result.balance.bank_balance,1_000_000);
        assert_eq!(result.balance.net_change,375_000);
        assert_eq!(result.balance.estimated_balance,1_375_000);
        assert_eq!(result.balance.available,1_375_000);
        assert_eq!(result.totals.income,500_000);
        assert_eq!(result.totals.expense,125_000);
        assert_eq!(result.transaction_count,3);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn list_is_bounded_read_only_and_never_accepts_a_user_path() {
        let directory=temp_dir();
        let file=store::prepare_synthetic_db(&directory).unwrap();
        let rows=recent_transactions(&file).unwrap();
        assert_eq!(rows.len(),3);
        assert_eq!(rows.iter().map(|row|row.amount).sum::<i64>(),625_000);
        assert_eq!(rows[0].id,3);
        assert_eq!(rows[0].kind,"expense");
        assert_eq!(rows[2].kind,"income");
        fs::remove_dir_all(directory).unwrap();
    }
}
