import { test as registerTest } from "vole:test";
import "./harness.js";

const calls = [];
globalThis.test(t => {
  t.add_cleanup(() => { calls.push("first"); });
  t.add_cleanup(() => { calls.push("second"); });
  calls.push("body");
}, "synchronous WPT cleanup fixture");

registerTest("WPT cleanup finishes synchronously in registration order", () => {
  if (calls.join(",") !== "body,first,second") {
    throw new Error(`cleanup was deferred or reordered: ${calls}`);
  }
});

registerTest("WPT exact rejection assertions compare error identity", async () => {
  const error = new Error("expected");
  await promise_rejects_exactly(null, error, Promise.reject(error));
  let rejected = false;
  try {
    await promise_rejects_exactly(null, error, Promise.reject(new Error("expected")));
  } catch {
    rejected = true;
  }
  if (!rejected) throw new Error("different error objects must not compare equal");
});
