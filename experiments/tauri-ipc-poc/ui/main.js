// No fetch(), XMLHttpRequest, localStorage or remote dependency.
// Tauri injects __TAURI__ in this bundled-only experimental webview.
const button = document.querySelector("#read-button");
const status = document.querySelector("#status");
const feedback = document.querySelector("#feedback");
const balance = document.querySelector("#balance");
const income = document.querySelector("#income");
const expenses = document.querySelector("#expenses");
const transactionCount = document.querySelector("#transaction-count");
const money = (value) => "Rp " + new Intl.NumberFormat("id-ID").format(value);

button.addEventListener("click", async () => {
  const invoke = window.__TAURI__?.core?.invoke;
  if (typeof invoke !== "function") {
    status.textContent = "Unavailable";
    feedback.textContent = "Open this screen using the Tauri desktop shell. " +
      "A regular browser cannot call native Rust IPC.";
    return;
  }
  button.disabled = true;
  status.textContent = "Reading";
  feedback.textContent = "Requesting a read-only synthetic SQLite snapshot...";
  try {
    const snapshot = await invoke("get_demo_snapshot");
    if (snapshot?.source !== "synthetic-only") {
      throw new Error("Unexpected data source; refusing to display values");
    }
    balance.textContent = money(snapshot.balance_idr);
    income.textContent = money(snapshot.income_idr);
    expenses.textContent = money(snapshot.expenses_idr);
    transactionCount.textContent = String(snapshot.transaction_count);
    status.textContent = "Ready";
    feedback.textContent = "Rust IPC returned synthetic SQLite data without HTTP.";
  } catch (error) {
    status.textContent = "Failed";
    feedback.textContent = "Read failed. No real financial data was accessed.";
  } finally {
    button.disabled = false;
  }
});
