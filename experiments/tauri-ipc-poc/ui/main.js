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


// Separate Stage-2 read contract. Never passes caller-controlled paths or SQL.
const financeButton = document.querySelector("#finance-read-button");
const financeStatus = document.querySelector("#finance-status");
const financeFeedback = document.querySelector("#finance-feedback");
const financeOpening = document.querySelector("#finance-opening");
const financeEstimated = document.querySelector("#finance-estimated");
const financeNet = document.querySelector("#finance-net");
const financeMode = document.querySelector("#finance-mode");
const financeTransactions = document.querySelector("#finance-transactions");
const safeAmount = (value) => Number.isSafeInteger(value) && value >= 0;
const validTransaction = (row) =>
  row && Number.isSafeInteger(row.id) && row.id >= 1 &&
  safeAmount(row.amount) && ["income", "expense"].includes(row.kind);

financeButton.addEventListener("click", async () => {
  const invoke = window.__TAURI__?.core?.invoke;
  if (typeof invoke !== "function") {
    financeStatus.textContent = "Unavailable";
    financeFeedback.textContent = "Only the bundled desktop shell exposes Rust IPC.";
    return;
  }
  financeButton.disabled = true;
  financeStatus.textContent = "Reading";
  financeFeedback.textContent = "Reading synthetic finance DTOs through native IPC...";
  try {
    const overview = await invoke("get_finance_overview_preview");
    if (overview?.source !== "synthetic-only" || overview?.data_mode !== "synthetic" ||
        overview?.balance?.balance_mode !== "opening" ||
        !safeAmount(overview.balance.bank_balance) ||
        !safeAmount(overview.balance.estimated_balance) ||
        !Number.isSafeInteger(overview.balance.net_change) ||
        !safeAmount(overview.totals?.income) ||
        !safeAmount(overview.totals?.expense)) {
      throw new Error("Finance overview was not a synthetic-only contract");
    }
    const transactions = await invoke("get_finance_transactions_preview");
    if (!Array.isArray(transactions) || transactions.length > 10 ||
        !transactions.every(validTransaction)) {
      throw new Error("Transaction preview failed contract validation");
    }
    const count = transactions.length;
    if (overview.transaction_count !== count) {
      // This fixture contains only three records. A production application
      // needs explicit pagination; this command is intentionally bounded.
      throw new Error("Synthetic count mismatch");
    }
    financeOpening.textContent = money(overview.balance.bank_balance);
    financeEstimated.textContent = money(overview.balance.estimated_balance);
    financeNet.textContent = money(overview.balance.net_change);
    financeMode.textContent = "opening · synthetic";
    financeTransactions.textContent = count === 0 ? "No synthetic records" :
      transactions.map(row =>
        "#" + row.id + " · " + row.kind + " · " + money(row.amount)
      ).join(" | ");
    financeStatus.textContent = "Ready";
    financeFeedback.textContent = "Two read-only Rust commands returned synthetic data.";
  } catch {
    financeOpening.textContent = "—";
    financeEstimated.textContent = "—";
    financeNet.textContent = "—";
    financeMode.textContent = "—";
    financeTransactions.textContent = "Unavailable";
    financeStatus.textContent = "Failed";
    financeFeedback.textContent = "Finance preview failed safely. No personal data was accessed.";
  } finally {
    financeButton.disabled = false;
  }
});
