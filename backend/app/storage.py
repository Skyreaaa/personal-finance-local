"""SQLite storage for Pennyglide. Data never leaves the local machine by default."""
import os
import sqlite3
from contextlib import contextmanager
from pathlib import Path


def database_path() -> Path:
    configured = os.getenv("PENNYGLIDE_DB_PATH")
    if configured:
        return Path(configured).expanduser()
    return Path(__file__).resolve().parents[1] / "data" / "pennyglide.sqlite3"


@contextmanager
def connect():
    path = database_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(str(path), timeout=10)
    con.row_factory = sqlite3.Row
    con.execute("PRAGMA foreign_keys = ON")
    try:
        yield con
        con.commit()
    except Exception:
        con.rollback()
        raise
    finally:
        con.close()


def initialize():
    with connect() as db:
        db.executescript("""
            CREATE TABLE IF NOT EXISTS settings (
              key TEXT PRIMARY KEY, value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS transactions (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              source_id TEXT UNIQUE NOT NULL,
              date TEXT NOT NULL,
              merchant TEXT NOT NULL,
              amount INTEGER NOT NULL CHECK(amount > 0),
              kind TEXT NOT NULL CHECK(kind IN ('income', 'expense')),
              method TEXT NOT NULL,
              category TEXT NOT NULL,
              needs_review INTEGER NOT NULL DEFAULT 0,
              description TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX IF NOT EXISTS ix_tx_date ON transactions(date);
            CREATE TABLE IF NOT EXISTS merchant_rules (
              merchant TEXT PRIMARY KEY COLLATE NOCASE,
              category TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS goals (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              name TEXT NOT NULL, target INTEGER NOT NULL CHECK(target > 0),
              allocated INTEGER NOT NULL DEFAULT 0 CHECK(allocated >= 0)
            );
            CREATE TABLE IF NOT EXISTS allocations (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              goal_id INTEGER NOT NULL REFERENCES goals(id),
              amount INTEGER NOT NULL CHECK(amount > 0),
              timestamp TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS balance_checks (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              balance INTEGER NOT NULL CHECK(balance >= 0),
              timestamp TEXT NOT NULL
            );
        """)
        if db.execute("SELECT 1 FROM settings WHERE key='initialized'").fetchone():
            return
        db.executemany("INSERT INTO settings(key, value) VALUES (?, ?)", [
            ("initialized", "true"), ("account_balance", "7850000"),
            ("balance_check_date", "2026-11-16"), ("data_mode", "demo"),
        ])
        tx = [
            ("demo-001", "2026-11-03", "Monthly allowance", 3500000, "income", "Transfer", "Income", 0, "Monthly incoming transfer"),
            ("demo-002", "2026-11-05", "Groceries", 452000, "expense", "QRIS", "Groceries", 0, "Food groceries"),
            ("demo-003", "2026-11-06", "Gym membership", 325000, "expense", "Transfer", "Membership", 0, "Monthly gym fee"),
            ("demo-004", "2026-11-07", "Spotify Premium", 54990, "expense", "Debit", "Subscriptions", 0, "Recurring payment"),
            ("demo-005", "2026-11-08", "Gas station", 230000, "expense", "QRIS", "Transport", 0, "Fuel"),
            ("demo-006", "2026-11-09", "Coffee Shop", 58000, "expense", "QRIS", "Food & drinks", 0, "Coffee"),
            ("demo-007", "2026-11-10", "Internet bill", 289000, "expense", "Transfer", "Utilities", 0, "Monthly internet"),
            ("demo-008", "2026-11-11", "Lunch", 88000, "expense", "QRIS", "Food & drinks", 0, "Lunch"),
            ("demo-009", "2026-11-12", "Ride hailing", 126000, "expense", "QRIS", "Transport", 0, "Transport"),
            ("demo-010", "2026-11-13", "Unknown recipient", 120000, "expense", "Transfer", "Uncategorized", 1, "Unclear transfer purpose"),
            ("demo-011", "2026-11-14", "PT Media Digital", 79000, "expense", "Transfer", "Uncategorized", 1, "Possibly subscription"),
            ("demo-012", "2026-11-16", "Kopi Tuku", 42000, "expense", "QRIS", "Uncategorized", 1, "Suggested: Food & drinks"),
            ("demo-013", "2026-11-08", "Miscellaneous", 506010, "expense", "Debit", "Other", 0, "Other demo spending"),
        ]
        db.executemany("""INSERT INTO transactions
            (source_id, date, merchant, amount, kind, method, category, needs_review, description)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)""", tx)
        db.executemany("INSERT INTO goals(name,target,allocated) VALUES (?,?,?)", [
            ("New laptop", 12000000, 1100000),
            ("Holiday fund", 5000000, 750000),
        ])
        # Demo streak is not fabricated from allocation history; a streak starts from real recorded allocations.
        db.executemany("INSERT INTO merchant_rules(merchant, category) VALUES (?,?)", [
            ("Spotify Premium", "Subscriptions"),
            ("Gym membership", "Membership"),
            ("Coffee Shop", "Food & drinks"),
        ])
