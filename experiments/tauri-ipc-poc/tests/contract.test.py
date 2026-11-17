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
print("Synthetic SQL and static Tauri config contract passed (native build not exercised)")
