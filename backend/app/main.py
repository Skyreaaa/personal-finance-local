"""Pennyglide local API. It binds to 127.0.0.1 by default via the run instructions."""
from collections import defaultdict
from contextlib import asynccontextmanager
from datetime import date, datetime, timezone
from math import ceil
from typing import Literal

from fastapi import FastAPI, HTTPException, Query
from fastapi.middleware.cors import CORSMiddleware
from pydantic import BaseModel, Field

from .parser import parse_transaction
from .storage import connect, initialize

@asynccontextmanager
async def lifespan(_app: FastAPI):
    initialize()
    yield

app = FastAPI(title="Pennyglide Local API", version="0.1.0", lifespan=lifespan)
app.add_middleware(CORSMiddleware, allow_origins=["http://localhost:5173", "http://127.0.0.1:5173"],
                   allow_methods=["GET", "POST", "PATCH"], allow_headers=["Content-Type"])


class CategoryUpdate(BaseModel):
    category: str = Field(min_length=2, max_length=60)
    remember_merchant: bool = True


class GoalCreate(BaseModel):
    name: str = Field(min_length=2, max_length=100)
    target: int = Field(gt=0, le=1_000_000_000_000)


class AllocationCreate(BaseModel):
    amount: int = Field(gt=0, le=1_000_000_000_000)


class BalanceUpdate(BaseModel):
    balance: int = Field(ge=0, le=1_000_000_000_000)


class SampleNotification(BaseModel):
    source_id: str = Field(min_length=3, max_length=200)
    subject: str = Field(min_length=1, max_length=300)
    body: str = Field(min_length=1, max_length=10000)
    date: str | None = None


def settings(db):
    return {r["key"]: r["value"] for r in db.execute("SELECT key,value FROM settings")}


def money_state(db):
    balance = int(settings(db)["account_balance"])
    reserved = int(db.execute("SELECT COALESCE(SUM(allocated),0) AS n FROM goals").fetchone()["n"])
    return {"bank_balance": balance, "reserved": reserved,
            "available": max(0, balance - reserved), "unfunded": max(0, reserved - balance),
            "last_verified": settings(db).get("balance_check_date")}


def goal_rows(db):
    balance = money_state(db)["bank_balance"]
    rows = [dict(r) for r in db.execute("SELECT * FROM goals ORDER BY id")]
    covered_remaining = balance
    for r in rows:
        r["funded"] = min(r["allocated"], covered_remaining)
        covered_remaining = max(0, covered_remaining - r["funded"])
        r["progress"] = round(r["funded"] / r["target"] * 100, 1)
    return rows


def transactions(db):
    return [dict(r) for r in db.execute("SELECT * FROM transactions ORDER BY date DESC, id DESC")]


def totals(db):
    rows = [dict(r) for r in db.execute("SELECT kind, COALESCE(SUM(amount),0) AS total FROM transactions GROUP BY kind")]
    t = {"income": 0, "expense": 0}
    for r in rows:
        t[r["kind"]] = r["total"]
    return t


def streak(db):
    # Count consecutive ISO weeks with an actual allocation. Seeded goal amounts are not events.
    weeks = set()
    for r in db.execute("SELECT timestamp FROM allocations"):
        d = datetime.fromisoformat(r["timestamp"].replace("Z", "+00:00")).date()
        weeks.add((d.isocalendar().year, d.isocalendar().week))
    current = date.today()
    count = 0
    for _ in range(260):
        week = (current.isocalendar().year, current.isocalendar().week)
        if week not in weeks:
            if count == 0:
                current = date.fromordinal(current.toordinal() - 7)
                if (current.isocalendar().year, current.isocalendar().week) not in weeks:
                    break
            else:
                break
        if week in weeks:
            count += 1
            current = date.fromordinal(current.toordinal() - 7)
    return count


@app.get("/api/health")
def health():
    return {"ok": True, "mode": "local-demo"}


@app.get("/api/dashboard")
def dashboard():
    with connect() as db:
        state = money_state(db)
        t = totals(db)
        all_tx = transactions(db)
        categories = defaultdict(int)
        methods = defaultdict(int)
        for r in all_tx:
            if r["kind"] == "expense":
                categories[r["category"]] += r["amount"]
                methods[r["method"]] += r["amount"]
        # Internal, illustrative wellness metric. NOT a credit score.
        surplus = t["income"] - t["expense"]
        savings_ratio = max(0, surplus / t["income"]) if t["income"] else 0
        score = min(100, round(40 + min(1, savings_ratio) * 65)) if t["income"] else None
        return {"balance": state, "totals": t, "score": score, "score_disclaimer": "Internal estimate, not a credit score",
                "goals": goal_rows(db), "streak_weeks": streak(db), "review_count": sum(x["needs_review"] for x in all_tx),
                "transactions": all_tx[:8], "categories": dict(categories), "methods": dict(methods),
                "sync": {"enabled": False, "mode": "demo", "interval_minutes": 3,
                         "message": "Gmail OAuth is not configured. No emails were accessed."}}


@app.get("/api/transactions")
def get_transactions():
    with connect() as db:
        return transactions(db)


@app.patch("/api/transactions/{transaction_id}/category")
def correct_category(transaction_id: int, update: CategoryUpdate):
    category = update.category.strip()
    if not category:
        raise HTTPException(status_code=422, detail="Category cannot be empty")
    with connect() as db:
        row = db.execute("SELECT * FROM transactions WHERE id=?", (transaction_id,)).fetchone()
        if row is None:
            raise HTTPException(status_code=404, detail="Transaction not found")
        db.execute("UPDATE transactions SET category=?, needs_review=0 WHERE id=?", (category, transaction_id))
        if update.remember_merchant and row["merchant"] != "Unknown recipient":
            db.execute("INSERT INTO merchant_rules(merchant,category) VALUES (?,?) ON CONFLICT(merchant) DO UPDATE SET category=excluded.category",
                       (row["merchant"], category))
    return {"ok": True, "id": transaction_id, "category": category}


@app.get("/api/goals")
def get_goals():
    with connect() as db:
        return goal_rows(db)


@app.post("/api/goals", status_code=201)
def create_goal(payload: GoalCreate):
    with connect() as db:
        cur = db.execute("INSERT INTO goals(name,target) VALUES (?,?)", (payload.name.strip(), payload.target))
        return {"id": cur.lastrowid, "name": payload.name.strip(), "target": payload.target, "allocated": 0}


@app.post("/api/goals/{goal_id}/allocate")
def allocate(goal_id: int, payload: AllocationCreate):
    with connect() as db:
        goal = db.execute("SELECT * FROM goals WHERE id=?", (goal_id,)).fetchone()
        if not goal:
            raise HTTPException(status_code=404, detail="Goal not found")
        state = money_state(db)
        if payload.amount > state["available"]:
            raise HTTPException(status_code=400, detail="Allocation exceeds unreserved balance")
        db.execute("UPDATE goals SET allocated=allocated+? WHERE id=?", (payload.amount, goal_id))
        db.execute("INSERT INTO allocations(goal_id, amount, timestamp) VALUES (?,?,?)",
                   (goal_id, payload.amount, datetime.now(timezone.utc).isoformat()))
        return {"ok": True, "goal_id": goal_id, "allocated": goal["allocated"] + payload.amount,
                "available": state["available"] - payload.amount}


@app.post("/api/balance/reconcile")
def reconcile(payload: BalanceUpdate):
    with connect() as db:
        today = date.today().isoformat()
        db.execute("INSERT INTO settings(key,value) VALUES ('account_balance', ?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                   (str(payload.balance),))
        db.execute("INSERT INTO settings(key,value) VALUES ('balance_check_date', ?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                   (today,))
        db.execute("INSERT INTO balance_checks(balance,timestamp) VALUES (?,?)", (payload.balance, datetime.now(timezone.utc).isoformat()))
        return money_state(db)


@app.get("/api/simulator")
def simulator(price: int = Query(gt=0, le=1_000_000_000_000), saved: int = Query(default=0, ge=0),
              monthly: int | None = Query(default=None, ge=0)):
    with connect() as db:
        t = totals(db)
        realistic = max(0, t["income"] - t["expense"]) if monthly is None else monthly
    needed = max(0, price - saved)
    def scenario(label, rate):
        months = ceil(needed / rate) if rate > 0 else None
        return {"label": label, "monthly": rate, "months": months}
    return {"price": price, "saved": saved, "needed": needed, "monthly_capacity": realistic,
            "scenarios": [scenario("Conservative", int(realistic * .7)), scenario("Realistic", realistic),
                          scenario("Optimistic", int(realistic * 1.2))],
            "disclaimer": "Illustrative only; incomplete emails or irregular income can invalidate projections."}


@app.get("/api/reports")
def reports():
    with connect() as db:
        categories = defaultdict(int)
        months = defaultdict(lambda: {"income": 0, "expense": 0})
        for r in transactions(db):
            months[r["date"][:7]][r["kind"]] += r["amount"]
            if r["kind"] == "expense":
                categories[r["category"]] += r["amount"]
        return {"months": [{"month": k, **v} for k, v in sorted(months.items())],
                "categories": dict(categories), "totals": totals(db)}


@app.post("/api/notifications/demo", status_code=201)
def import_demo_notification(payload: SampleNotification):
    parsed = parse_transaction(payload.subject, payload.body)
    if not parsed:
        raise HTTPException(status_code=422, detail="Could not confidently parse a transaction")
    try:
        posted = date.fromisoformat(payload.date) if payload.date else date.today()
    except ValueError:
        raise HTTPException(status_code=422, detail="Use YYYY-MM-DD date") from None
    with connect() as db:
        rule = db.execute("SELECT category FROM merchant_rules WHERE merchant=? COLLATE NOCASE", (parsed["merchant"],)).fetchone()
        if rule and parsed["kind"] == "expense":
            parsed["category"], parsed["needs_review"] = rule["category"], False
        try:
            cur = db.execute("""INSERT INTO transactions(source_id,date,merchant,amount,kind,method,category,needs_review,description)
                VALUES(?,?,?,?,?,?,?,?,?)""", (payload.source_id, posted.isoformat(), parsed["merchant"], parsed["amount"],
                                               parsed["kind"], parsed["method"], parsed["category"], int(parsed["needs_review"]), parsed["description"]))
        except Exception as exc:
            if db.execute("SELECT 1 FROM transactions WHERE source_id=?", (payload.source_id,)).fetchone():
                raise HTTPException(status_code=409, detail="Source ID already imported") from None
            raise exc
        return {"id": cur.lastrowid, **parsed}
