import pytest
from datetime import date
from fastapi.testclient import TestClient
from app.main import app, month_totals, projected_monthly_capacity, wellness_for_month, planning_scenarios


@pytest.fixture
def client(tmp_path, monkeypatch):
    monkeypatch.setenv("PENNYGLIDE_DB_PATH", str(tmp_path / "test.sqlite3"))
    with TestClient(app) as test_client:
        yield test_client


def test_demo_dashboard_money_is_consistent(client):
    r = client.get("/api/dashboard")
    assert r.status_code == 200
    b = r.json()["balance"]
    assert (b["bank_balance"], b["reserved"], b["available"]) == (7_850_000, 1_850_000, 6_000_000)


def test_correct_category_learns_for_repeated_merchant(client):
    tx = client.get("/api/transactions").json()
    item = next(t for t in tx if t["merchant"] == "PT Media Digital")
    r = client.patch(f"/api/transactions/{item['id']}/category", json={"category": "Subscriptions"})
    assert r.status_code == 200
    assert next(t for t in client.get("/api/transactions").json() if t["id"] == item["id"])["needs_review"] == 0
    sample = client.post("/api/notifications/demo", json={"source_id":"new-1", "subject":"Transfer berhasil", "body":"Penerima: PT Media Digital\nNominal: Rp 79.000"})
    assert sample.status_code == 201
    assert sample.json()["category"] == "Subscriptions"
    assert sample.json()["needs_review"] is False
    assert client.post("/api/notifications/demo", json={"source_id":"new-1", "subject":"Transfer berhasil", "body":"Penerima: PT Media Digital\nRp 79.000"}).status_code == 409


def test_savings_are_virtual_and_not_bank_debits(client):
    goal = client.get("/api/goals").json()[0]
    r = client.post(f"/api/goals/{goal['id']}/allocate", json={"amount": 100_000})
    assert r.status_code == 200
    balance = client.get("/api/dashboard").json()["balance"]
    assert balance["bank_balance"] == 7_850_000
    assert balance["reserved"] == 1_950_000
    assert balance["available"] == 5_900_000
    assert client.post(f"/api/goals/{goal['id']}/allocate", json={"amount": 6_000_000}).status_code == 400


def test_balance_reconciliation_marks_unfunded_goals(client):
    r = client.post("/api/balance/reconcile", json={"balance": 500_000})
    assert r.status_code == 200
    assert r.json()["unfunded"] == 1_350_000
    assert r.json()["available"] == 0


def test_purchase_simulation_and_parser_rejects_failed_transaction(client):
    r = client.get("/api/simulator", params={"price": 2_400_000, "monthly": 850_000})
    assert r.status_code == 200
    assert r.json()["scenarios"][1]["months"] == 3
    failed = client.post("/api/notifications/demo", json={"source_id":"test-fail","subject":"Transaksi gagal", "body":"Rp 10.000"})
    assert failed.status_code == 422


def test_november_wellness_uses_only_eligible_recorded_transactions():
    rows = [
        {"date": "2026-11-01", "kind": "income", "amount": 1_760_000, "category": "Income"},
        {"date": "2026-11-17", "kind": "expense", "amount": 4_793_701, "category": "Other"},
        {"date": "2026-11-17", "kind": "expense", "amount": 500_000, "category": "Transfer"},
        {"date": "2026-10-15", "kind": "income", "amount": 10_000_000, "category": "Income"},
    ]
    eligible = month_totals(rows, "2026-11", budget_only=True)
    assert eligible == {"income": 1_760_000, "expense": 4_793_701}
    assert wellness_for_month(eligible) == 40
    assert month_totals(rows, "2026-11")["expense"] == 5_293_701
    assert projected_monthly_capacity(rows, date(2026, 11, 17))[0] == 0


def test_simulator_reports_required_contribution_even_with_zero_capacity(client):
    response = client.get("/api/simulator", params={
        "price": 2_400_000, "saved": 400_000, "monthly": 0, "target_months": 6
    })
    assert response.status_code == 200
    result = response.json()
    assert result["needed"] == 2_000_000
    assert result["required_monthly"] == 333_334
    assert result["monthly_shortfall"] == 333_334
    assert result["monthly_capacity"] >= 0
    assert result["planned_monthly"] == 0
    assert result["plan_supported"] is False
    assert len(result["scenarios"]) == 1
    assert result["scenarios"][0]["months"] is None


def test_planned_scenarios_are_distinct_even_when_recorded_capacity_is_zero(client):
    r = client.get("/api/simulator", params={
        "price": 2_400_000, "saved": 0, "target_months": 24
    })
    assert r.status_code == 200
    data = r.json()
    assert data["required_monthly"] == 100_000
    assert data["planned_monthly"] == 100_000
    assert data["plan_source"] == "target"
    assert [(s["monthly"], s["months"]) for s in data["scenarios"]] == [
        (75_000, 32), (100_000, 24), (125_000, 20)
    ]


def test_custom_contribution_is_separate_from_actual_monthly_capacity(client):
    base = client.get("/api/simulator", params={"price": 2_000_000, "target_months": 6}).json()
    manual = client.get("/api/simulator", params={
        "price": 2_000_000, "target_months": 6, "planned_monthly": 400_000
    })
    assert manual.status_code == 200
    data = manual.json()
    assert data["monthly_capacity"] == base["monthly_capacity"]
    assert data["planned_monthly"] == 400_000
    assert data["plan_source"] == "user"
    assert data["planned_months"] == 5
    assert data["scenarios"][1]["months"] == 5
    assert data["plan_monthly_gap"] == max(0, 400_000 - data["monthly_capacity"])
    assert client.get("/api/simulator", params={"price": 2_000_000,
        "planned_monthly": 0}).status_code == 422


def test_plan_helper_handles_funded_and_tiny_targets():
    assert planning_scenarios(0, 0, False) == []
    assert len(planning_scenarios(1, 1, False)) == 2
    assert [x["monthly"] for x in planning_scenarios(2_400_000, 100_000, False)] == [
        75_000, 100_000, 125_000
    ]
