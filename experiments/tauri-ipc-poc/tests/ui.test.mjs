import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

const script = readFileSync(new URL("../ui/main.js", import.meta.url), "utf8");
const names = ["read-button", "status", "feedback", "balance",
  "income", "expenses", "transaction-count",
  "finance-read-button", "finance-status", "finance-feedback",
  "finance-opening", "finance-estimated", "finance-net", "finance-mode",
  "finance-transactions"];
async function runScenario(invoke, which = "read-button") {
  const elements = Object.fromEntries(names.map(name => [name, {
    textContent: "",
    disabled: false,
    addEventListener(event, listener) {
      assert.equal(event, "click");
      this.onClick = listener;
    },
  }]));
  const context = {
    document: { querySelector(selector) {
      const name = selector.replace("#", "");
      assert.ok(elements[name]);
      return elements[name];
    }},
    window: invoke === undefined ? {} : { __TAURI__: { core: { invoke } } },
    Intl, String, Error,
  };
  runInNewContext(script, context, { timeout: 1000 });
  await elements[which].onClick();
  return elements;
}

const unsupported = await runScenario();
assert.equal(unsupported.status.textContent, "Unavailable");
assert.match(unsupported.feedback.textContent, /regular browser/);

let command;
const success = await runScenario(async name => {
  command = name;
  return {
    source: "synthetic-only",
    opening_balance_idr: 1000000,
    income_idr: 500000,
    expenses_idr: 125000,
    balance_idr: 1375000,
    transaction_count: 3,
  };
});
assert.equal(command, "get_demo_snapshot");
assert.equal(success.status.textContent, "Ready");
assert.match(success.balance.textContent, /1[.]375[.]000/);
assert.equal(success["transaction-count"].textContent, "3");
assert.equal(success["read-button"].disabled, false);

const refused = await runScenario(async () => ({ source: "unknown", balance_idr: 9999999 }));
assert.equal(refused.status.textContent, "Failed");
assert.equal(refused["read-button"].disabled, false);
assert.equal(refused.balance.textContent, "");

const rejected = await runScenario(async () => { throw Error("synthetic IPC failure"); });
assert.equal(rejected.status.textContent, "Failed");
assert.equal(rejected["read-button"].disabled, false);
assert.match(rejected.feedback.textContent, /No real financial data/);
const noFinanceIPC = await runScenario(undefined, "finance-read-button");
assert.equal(noFinanceIPC["finance-status"].textContent, "Unavailable");

const successfulCommands = [];
const financeSuccess = await runScenario(async (command, ...args) => {
  assert.equal(args.length, 0, "No user-supplied path/SQL arguments allowed");
  successfulCommands.push(command);
  if (command === "get_finance_overview_preview") {
    return {
      source: "synthetic-only", data_mode: "synthetic",
      balance: {
        bank_balance: 1000000, estimated_balance: 1375000,
        net_change: 375000, balance_mode: "opening",
      },
      totals: { income: 500000, expense: 125000 },
      transaction_count: 3,
    };
  }
  if (command === "get_finance_transactions_preview") {
    return [
      { id: 3, kind: "expense", amount: 25000 },
      { id: 2, kind: "expense", amount: 100000 },
      { id: 1, kind: "income", amount: 500000 },
    ];
  }
  throw Error("Unexpected command");
}, "finance-read-button");
assert.deepEqual(successfulCommands, [
  "get_finance_overview_preview", "get_finance_transactions_preview",
]);
assert.equal(financeSuccess["finance-status"].textContent, "Ready");
assert.match(financeSuccess["finance-estimated"].textContent, /1[.]375[.]000/);
assert.match(financeSuccess["finance-transactions"].textContent, /#3/);
assert.equal(financeSuccess["finance-read-button"].disabled, false);

const malicious = await runScenario(async () => ({
  source: "personal", data_mode: "personal",
  balance: { bank_balance: 900000, estimated_balance: 900000, net_change: 0, balance_mode: "opening" },
  totals: { income: 0, expense: 0 },
  transaction_count: 0,
}), "finance-read-button");
assert.equal(malicious["finance-status"].textContent, "Failed");
assert.equal(malicious["finance-estimated"].textContent, "—");

const overflow = await runScenario(async (command) => {
  if (command === "get_finance_overview_preview") {
    return {
      source: "synthetic-only", data_mode: "synthetic",
      balance: { bank_balance: 1000000, estimated_balance: 1375000,
        net_change: 375000, balance_mode: "opening" },
      totals: { income: 500000, expense: 125000 },
      transaction_count: 11,
    };
  }
  return Array.from({length: 11}, (_, id) => ({id: id + 1, kind:"expense", amount:100}));
}, "finance-read-button");
assert.equal(overflow["finance-status"].textContent, "Failed");

const failedIPC = await runScenario(async () => { throw Error("Simulated IPC refusal"); },
  "finance-read-button");
assert.equal(failedIPC["finance-status"].textContent, "Failed");
assert.equal(failedIPC["finance-read-button"].disabled, false);

console.log("9/9 static UI behavior checks passed; native IPC not exercised");

