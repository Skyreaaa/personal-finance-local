"""Checks the fixture SQL embedded in Rust and static Tauri 2 contract.

This is NOT a substitute for Rust unit tests or native WebView testing.
"""
import json
import re
import sqlite3
import tomllib
from pathlib import Path

root = Path(__file__).resolve().parents[1]
config = json.loads((root / "src-tauri/tauri.conf.json").read_text())
cap = json.loads((root / "src-tauri/capabilities/main-only.json").read_text())
manifest = tomllib.loads((root / "src-tauri/Cargo.toml").read_text())
native = (root / "src-tauri/src/main.rs").read_text()
store = (root / "src-tauri/src/store.rs").read_text()
adapter = (root / "src-tauri/src/finance_adapter.rs").read_text()
html = (root / "ui/index.html").read_text()

assert config["bundle"]["active"] is False
assert "devUrl" not in config["build"]
assert config["build"]["frontendDist"] == "../ui"
assert config["app"]["security"]["capabilities"] == ["main-only"]
assert cap["windows"] == ["main"]
assert cap["permissions"] == ["core:default"]
assert "ipc: http://ipc.localhost" in config["app"]["security"]["csp"]
assert 'http-equiv="Content-Security-Policy"' not in html
# Tauri app.security.csp supplies nonces/hashes; a duplicate HTML
# meta CSP can accidentally block native JavaScript injection.
assert manifest["dependencies"]["rusqlite"]["version"] == "0.43"
assert "SQLITE_OPEN_READ_ONLY" in store
assert "create_new(true)" in store
assert 'if window.label() != "main"' in native
assert "get_demo_snapshot" in native
for command in ("get_finance_overview_preview", "get_finance_transactions_preview"):
    assert command in native
# Each command must reject invocation from windows other than the main window.
assert native.count('window.label() != "main"') == 3
assert 'mod finance_adapter;' in native
assert 'data_mode: "synthetic"' in adapter
assert 'balance_mode: "opening"' in adapter
assert 'SQLITE_OPEN_READ_ONLY' in adapter
assert 'store::verify_synthetic_fixture(db_path)?;' in adapter
assert 'ORDER BY id DESC LIMIT 10' in adapter
assert "std::fs::write" not in adapter and "INSERT INTO" not in adapter
# Verify the adapter projects recognized existing MoneyState/Totals fields,
# rather than inventing an incompatible response schema.
real_main = (root.parent.parent / "backend-rust/src/main.rs")
real_types = (root.parent.parent / "frontend/src/types.ts")
shared_core = (root.parent.parent / "crates/finance-core/src/lib.rs")
assert real_main.is_file(), "Canonical Rust source must be available during source contract audit"
assert real_types.is_file(), "Canonical React DTO source must be available during source contract audit"
assert shared_core.is_file(), "Pure shared finance-core must exist"
canonical = real_main.read_text()
frontend = real_types.read_text()
shared = shared_core.read_text()
for field in ("bank_balance", "estimated_balance", "net_change",
              "balance_mode", "anchor_date", "reserved", "available",
              "unfunded", "last_verified"):
    assert field in frontend and f"pub {field}:" in shared
assert "pennyglide_finance_core::compose_money_state" in canonical
assert "pennyglide_finance_core::compose_money_state" in adapter
assert "pennyglide_finance_core::transaction_totals" in canonical
assert "pennyglide_finance_core::transaction_totals" in adapter
assert "pub balance: MoneyState" in adapter and "pub totals: Totals" in adapter


sql = re.search(r'"BEGIN IMMEDIATE;(.*?)COMMIT;"', store, flags=re.S)
assert sql, "Synthetic SQLite initializer SQL missing"
db = sqlite3.connect(":memory:")
db.executescript("BEGIN IMMEDIATE;" + sql.group(1) + "COMMIT;")
marker = db.execute(
    "SELECT value FROM poc_metadata WHERE key='fixture_kind'"
).fetchone()[0]
assert marker == "pennyglide-ipc-poc/synthetic/v1"
opening = int(db.execute(
    "SELECT value FROM poc_metadata WHERE key='opening_balance_idr'"
).fetchone()[0])
income, expenses, count = db.execute(
    "SELECT SUM(CASE WHEN kind='income' THEN amount_idr ELSE 0 END), "
    "SUM(CASE WHEN kind='expense' THEN amount_idr ELSE 0 END), "
    "COUNT(*) FROM poc_transactions"
).fetchone()
assert (opening, income, expenses, count) == (1_000_000, 500_000, 125_000, 3)
assert opening + income - expenses == 1_375_000
# Replay the exact adapter SELECT over the fixture; no synthetic-only data
# needs to be assumed from fabricated frontend results.
query = re.search(
    r'"SELECT id, kind, amount_idr FROM poc_transactions(.*?)"', adapter, flags=re.S
)
assert query, "Read-only transaction query missing"
preview_rows = db.execute(
    "SELECT id, kind, amount_idr FROM poc_transactions" + query.group(1)
).fetchall()
assert preview_rows == [(3, "expense", 25000), (2, "expense", 100000),
                        (1, "income", 500000)]
assert all(row[2] > 0 for row in preview_rows)
print("Synthetic SQLite, canonical finance DTO and Tauri IPC boundary contract passed (native build not exercised)")
