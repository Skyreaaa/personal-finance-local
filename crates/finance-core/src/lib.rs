//! Pure shared finance projections for Pennyglide Axum and Tauri.
//!
//! No SQLite, HTTP, filesystem, credentials or OS APIs.
//! Current/opening transaction inclusion rules and database aggregation
//! remain in the existing SQL adapter until parity tests are native-tested.

use serde::Serialize;

/// Existing JSON contract of the Axum /api/dashboard.balance response.
/// Keep field names and integer rupiah representation unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MoneyState {
    pub bank_balance: i64,
    pub estimated_balance: i64,
    pub net_change: i64,
    pub balance_mode: String,
    pub anchor_date: Option<String>,
    pub reserved: i64,
    pub available: i64,
    pub unfunded: i64,
    pub last_verified: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub income: i64,
    pub expense: i64,
}

/// Trusted ledger-specific SQL adapters resolve these six fields.
/// In current mode the backend SQL omits rows at/before the anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BalanceParts {
    pub bank_balance: i64,
    pub net_change: i64,
    pub balance_mode: String,
    pub anchor_date: Option<String>,
    pub reserved: i64,
    pub last_verified: Option<String>,
}

/// Preserve the existing application's saturating arithmetic exactly.
pub fn compose_money_state(parts: BalanceParts) -> MoneyState {
    let estimated = parts.bank_balance.saturating_add(parts.net_change);
    MoneyState {
        bank_balance: parts.bank_balance,
        estimated_balance: estimated,
        net_change: parts.net_change,
        balance_mode: parts.balance_mode,
        anchor_date: parts.anchor_date,
        reserved: parts.reserved,
        available: estimated.saturating_sub(parts.reserved).max(0),
        unfunded: parts.reserved.saturating_sub(estimated.max(0)).max(0),
        last_verified: parts.last_verified,
    }
}

/// Shared totals: only literal income and expense kinds count.
/// Integer rupiah only: no currency conversion or floating point.
pub fn transaction_totals<'a>(
    rows: impl IntoIterator<Item = (&'a str, i64)>,
) -> Totals {
    let mut income = 0_i64;
    let mut expense = 0_i64;
    for (kind, amount) in rows {
        match kind {
            "income" => income += amount,
            "expense" => expense += amount,
            _ => {}
        }
    }
    Totals { income, expense }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(bank_balance: i64, net_change: i64, reserved: i64) -> BalanceParts {
        BalanceParts {
            bank_balance,
            net_change,
            balance_mode: "opening".into(),
            anchor_date: None,
            reserved,
            last_verified: None,
        }
    }

    #[test]
    fn opening_balance_and_goal_reservation_match_backend_semantics() {
        let output = compose_money_state(parts(1_000_000, 375_000, 300_000));
        assert_eq!(output.estimated_balance, 1_375_000);
        assert_eq!(output.available, 1_075_000);
        assert_eq!(output.unfunded, 0);
    }

    #[test]
    fn unfunded_goals_do_not_create_negative_available() {
        let output = compose_money_state(parts(20_000, -35_000, 100_000));
        assert_eq!(output.estimated_balance, -15_000);
        assert_eq!(output.available, 0);
        assert_eq!(output.unfunded, 100_000);
    }

    #[test]
    fn saturating_arithmetic_preserves_old_overflow_behavior() {
        let high = compose_money_state(parts(i64::MAX - 1, 10, 5));
        assert_eq!(high.estimated_balance, i64::MAX);
        assert_eq!(high.available, i64::MAX - 5);
        let low = compose_money_state(parts(i64::MIN + 1, -10, 0));
        assert_eq!(low.estimated_balance, i64::MIN);
        assert_eq!(low.available, 0);
    }

    #[test]
    fn anchor_fields_and_verified_date_are_carried_unchanged() {
        let mut input = parts(100_000, -30_000, 10_000);
        input.balance_mode = "current".into();
        input.anchor_date = Some("2026-11-17".into());
        input.last_verified = Some("2026-11-17T12:00:00Z".into());
        let output = compose_money_state(input);
        assert_eq!(output.balance_mode, "current");
        assert_eq!(output.anchor_date.as_deref(), Some("2026-11-17"));
        assert_eq!(output.last_verified.as_deref(), Some("2026-11-17T12:00:00Z"));
        assert_eq!(output.estimated_balance, 70_000);
    }

    #[test]
    fn only_known_transaction_kinds_contribute_to_totals() {
        let result = transaction_totals([
            ("income", 500_000), ("expense", 100_000),
            ("expense", 25_000), ("pending", 500_000),
        ]);
        assert_eq!(result, Totals { income: 500_000, expense: 125_000 });
    }

    #[test]
    fn empty_cashflow_preserves_zero_totals() {
        let result = transaction_totals(std::iter::empty());
        assert_eq!(result, Totals { income: 0, expense: 0 });
    }
}
