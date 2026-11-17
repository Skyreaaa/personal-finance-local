import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

const script = readFileSync(new URL("../ui/main.js", import.meta.url), "utf8");
const names = ["read-button", "status", "feedback", "balance",
  "income", "expenses", "transaction-count"];
async function runScenario(invoke) {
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
  await elements["read-button"].onClick();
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
console.log("4/4 static UI behavior checks passed; native IPC not exercised");
