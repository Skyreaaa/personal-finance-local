import pytest
from datetime import date
from fastapi.testclient import TestClient
from app.main import app, month_totals, projected_monthly_capacity, wellness_for_month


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
    assert result["scenarios"][1]["months"] is None
