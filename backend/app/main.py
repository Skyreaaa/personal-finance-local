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
app.add_middleware(CORSMiddleware, allow_origins=["http://localhost:9999", "http://127.0.0.1:9999"],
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



# Cash-flow reports retain all recorded transfers. Only the wellness budget
# excludes explicitly classified transfer or investment movements.
def month_totals(rows, period: str, budget_only: bool = False):
    summary = {"income": 0, "expense": 0}
    for transaction in rows:
        if not transaction["date"].startswith(period + "-"):
            continue
        if budget_only and transaction["category"].strip().lower() in {"transfer", "investment", "investments"}:
            continue
        if transaction["kind"] in summary and transaction["amount"] > 0:
            summary[transaction["kind"]] += transaction["amount"]
    return summary


def wellness_for_month(summary):
    if summary["income"] <= 0:
        return None
    ratio = max(0, summary["income"] - summary["expense"]) / summary["income"]
    return min(100, round(40 + min(1, ratio) * 65))


def projected_monthly_capacity(rows, today):
    period = today.strftime("%Y-%m")
    current = month_totals(rows, period, True)
    if current["expense"] > current["income"]:
        return 0, "current_month_deficit", 0
    year, month = today.year, today.month
    historical = []
    for _ in range(3):
        month -= 1
        if month == 0:
            year, month = year - 1, 12
        prior = month_totals(rows, f"{year:04d}-{month:02d}", True)
        if prior["income"] > 0 and prior["expense"] > 0:
            historical.append(prior["income"] - prior["expense"])
    if len(historical) < 2:
        return 0, "insufficient_history", len(historical)
    return max(0, sum(historical) // len(historical)), "completed_months_average", len(historical)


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
        current_period = date.today().strftime("%Y-%m")
        recorded = month_totals(all_tx, current_period)
        eligible = month_totals(all_tx, current_period, True)
        score = wellness_for_month(eligible)
        excluded = sum(row["date"].startswith(current_period + "-") and
                       row["category"].strip().lower() in {"transfer", "investment", "investments"}
                       for row in all_tx)
        reason = ("No recorded eligible income this month" if eligible["income"] == 0 else
                  "Spending exceeds recorded income; the current formula floors the score at 40"
                  if eligible["expense"] > eligible["income"] else
                  "Calculated from current-month recorded surplus")
        return {"balance": state, "totals": t, "month_to_date": recorded,
                "score": score,
                "score_details": {
                    "period": current_period, "income": eligible["income"], "expense": eligible["expense"],
                    "net": eligible["income"] - eligible["expense"], "excluded_transactions": excluded,
                    "formula": "min(100, round(40 + 65 * clamp(max(0, net) / income, 0, 1)))",
                    "reason": reason,
                },
                "score_disclaimer": "Internal estimate from recorded current-month transactions; not a credit score",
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


def planning_scenarios(needed: int, monthly_plan: int, user_plan: bool):
    """Hypothetical savings schedules; never an affordability forecast."""
    if needed <= 0:
        return []
    if monthly_plan == 0:
        return [{"label": "No contribution", "monthly": 0, "months": None}]

    def item(label, rate):
        return {"label": label, "monthly": rate, "months": (needed + rate - 1) // rate}

    slower = max(1, monthly_plan * 3 // 4)
    faster = min(1_000_000_000_000, (monthly_plan * 5 + 3) // 4)
    choices = []
    if slower < monthly_plan:
        choices.append(item("Slower pace (75%)", slower))
    choices.append(item("Your plan" if user_plan else "Meet target", monthly_plan))
    if faster > monthly_plan:
        choices.append(item("Faster pace (125%)", faster))
    return choices


@app.get("/api/simulator")
def simulator(price: int = Query(gt=0, le=1_000_000_000_000),
              saved: int = Query(default=0, ge=0, le=1_000_000_000_000),
              monthly: int | None = Query(default=None, ge=0, le=1_000_000_000_000),
              planned_monthly: int | None = Query(default=None, gt=0, le=1_000_000_000_000),
              target_months: int = Query(default=6, ge=1, le=120)):
    with connect() as db:
        rows = transactions(db)
        capacity, basis, history_count = projected_monthly_capacity(rows, date.today())
        current = month_totals(rows, date.today().strftime("%Y-%m"), True)
    needed = max(0, price - saved)
    required = (needed + target_months - 1) // target_months
    user_plan = planned_monthly is not None or monthly is not None
    plan = (planned_monthly if planned_monthly is not None
            else monthly if monthly is not None else required)
    explanations = {
        "current_month_deficit": "Recorded spending exceeds income this month. Capacity is zero; partial-month activity is not treated as a full-month forecast.",
        "insufficient_history": "Fewer than two completed months contain both recorded income and expenses. Capacity is not assumed from the unfinished current month.",
        "completed_months_average": "Average net cash flow of recorded eligible transactions in two or three completed calendar months. Coverage may still be incomplete.",
    }
    return {"price": price, "saved": saved, "needed": needed,
            "monthly_capacity": capacity, "capacity_basis": basis,
            "capacity_explanation": explanations[basis],
            "completed_months_used": history_count, "month_to_date": current,
            "target_months": target_months, "required_monthly": required,
            "monthly_shortfall": max(0, required - capacity),
            "planned_monthly": plan,
            "planned_months": ((needed + plan - 1) // plan if plan > 0
                               else 0 if needed == 0 else None),
            "plan_source": "user" if user_plan else "target",
            "plan_monthly_gap": max(0, plan - capacity),
            "plan_supported": needed == 0 or (plan > 0 and capacity >= plan),
            "scenarios": planning_scenarios(needed, plan, user_plan),
            "disclaimer": "Planning examples, not guaranteed affordability. Actual capacity comes from recorded transactions; hypothetical contributions do not change the budget. No money is moved."}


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
