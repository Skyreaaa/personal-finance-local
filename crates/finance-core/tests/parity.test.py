"""Non-native parity/syntax-boundary checks for Stage-2 finance extraction.

This exercises original SQL selection and a Python reference of the
pure arithmetic, NOT a compiled Rust crate. Native cargo tests remain
a separate release gate.
"""
from pathlib import Path
import json
import sqlite3
import tomllib

repo = Path(__file__).resolve().parents[3]
backend = (repo / "backend-rust/src/main.rs").read_text()
core = (repo / "crates/finance-core/src/lib.rs").read_text()
frontend = (repo / "frontend/src/types.ts").read_text()
adapter = (repo / "experiments/tauri-ipc-poc/src-tauri/src/finance_adapter.rs").read_text()
old_sql = """SELECT COALESCE(SUM(CASE WHEN kind='income' THEN amount ELSE -amount END),0) FROM transactions"""
current_sql = """SELECT COALESCE(SUM(CASE WHEN kind='income' THEN amount ELSE -amount END),0)             FROM transactions WHERE date>?1 OR (date=?1 AND id>?2)"""
assert old_sql in backend
assert current_sql in backend
assert 'pennyglide_finance_core::compose_money_state' in backend
assert 'pennyglide_finance_core::compose_money_state' in adapter
assert 'pennyglide_finance_core::transaction_totals' in backend
assert 'pennyglide_finance_core::transaction_totals' in adapter
assert 'struct MoneyState {' not in backend  # moved to one shared definition
assert 'struct MoneyPreview {' not in adapter
assert core.count('pub struct MoneyState') == 1
assert 'pub fn compose_money_state' in core

# These are the original public DTO field names expected by React.
for field in (
    "bank_balance", "estimated_balance", "net_change",
    "balance_mode", "anchor_date", "reserved", "available",
    "unfunded", "last_verified",
):
    assert f"pub {field}:" in core
    assert f"{field}:" in frontend

manifest = tomllib.loads((repo / "backend-rust/Cargo.toml").read_text())
native_manifest = tomllib.loads((repo / "experiments/tauri-ipc-poc/src-tauri/Cargo.toml").read_text())
lock = tomllib.loads((repo / "backend-rust/Cargo.lock").read_text())
assert manifest["dependencies"]["pennyglide-finance-core"]["path"] == "../crates/finance-core"
assert native_manifest["dependencies"]["pennyglide-finance-core"]["path"] == "../../../crates/finance-core"
assert any(pkg["name"] == "pennyglide-finance-core" for pkg in lock["package"])
assert "rusqlite" not in tomllib.loads((repo / "crates/finance-core/Cargo.toml").read_text())["dependencies"]


def sat_add(left: int, right: int) -> int:
    return min(max(left + right, -(2**63)), 2**63 - 1)


def sat_sub(left: int, right: int) -> int:
    return sat_add(left, -right)


def project(bank: int, delta: int, reserved: int):
    estimated = sat_add(bank, delta)
    return {
        "estimated_balance": estimated,
        "available": max(sat_sub(estimated, reserved), 0),
        "unfunded": max(sat_sub(reserved, max(estimated, 0)), 0),
    }


def scenario(bank: int, mode: str, anchor_date: str | None,
             anchor_id: int, reserved: int, entries):
    db = sqlite3.connect(":memory:")
    db.execute("CREATE TABLE transactions(id INTEGER PRIMARY KEY, date TEXT, amount INTEGER, kind TEXT)")
    db.executemany(
        "INSERT INTO transactions(id,date,amount,kind) VALUES(?,?,?,?)", entries
    )
    if mode == "opening":
        sql_delta = db.execute(old_sql).fetchone()[0]
    elif mode == "current":
        sql_delta = db.execute(current_sql, (anchor_date or "9999-12-31", anchor_id)).fetchone()[0]
    else:
        sql_delta = 0

    # Independently model original anchor policy for the same rows.
    selected = []
    for ident, date, amount, kind in entries:
        if mode == "opening":
            selected.append((amount, kind))
        elif mode == "current" and (
            date > (anchor_date or "9999-12-31") or
            (date == (anchor_date or "9999-12-31") and ident > anchor_id)
        ):
            selected.append((amount, kind))
    reference_delta = sum(amount if kind == "income" else -amount for amount, kind in selected)
    assert reference_delta == sql_delta, (mode, sql_delta, reference_delta)
    return project(bank, sql_delta, reserved), sql_delta


records = [
    (1, "2026-11-10", 100_000, "expense"),
    (2, "2026-11-17", 25_000, "expense"),
    (3, "2026-11-17", 15_000, "expense"),
    (4, "2026-11-18", 250_000, "income"),
    (5, "2026-11-12", 50_000, "expense"),  # later ID, older backfilled date
]
opening, delta = scenario(1_000_000, "opening", None, 0, 100_000, records)
assert delta == 60_000
assert opening == {
    "estimated_balance": 1_060_000,
    "available": 960_000,
    "unfunded": 0,
}
current, delta = scenario(1_000_000, "current", "2026-11-17", 2, 100_000, records)
assert delta == 235_000
assert current["estimated_balance"] == 1_235_000
assert current["available"] == 1_135_000
other, delta = scenario(20_000, "demo", None, 0, 100_000, records)
assert delta == 0 and other["available"] == 0 and other["unfunded"] == 80_000
no_anchor, delta = scenario(1_000_000, "current", None, 0, 0, records)
assert delta == 0 and no_anchor["estimated_balance"] == 1_000_000
negative, delta = scenario(10_000, "opening", None, 0, 40_000,
                           [(1, "2026-11-17", 30_000, "expense")])
assert delta == -30_000
assert negative == {
    "estimated_balance": -20_000,
    "available": 0,
    "unfunded": 40_000,
}
assert project(2**63 - 2, 10, 5)["estimated_balance"] == 2**63 - 1

# Existing canonical frontend DTO types remain distinct from the synthetic demo.
assert "data_mode?: 'demo' | 'personal'" in frontend
assert 'data_mode: "synthetic"' in adapter

print("Finance-core static contract, original SQL anchor parity and 6 synthetic cases passed (NOT compiled Rust)")
