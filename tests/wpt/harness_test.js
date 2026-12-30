import { test as registerTest } from "vole:test";
import { runWptTest } from "./harness.js";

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

registerTest("WPT exact throw assertions accept undefined but reject a different object", () => {
  assert_throws_exactly(undefined, () => { throw undefined; });
  const error = new Error("expected");
  assert_throws_exactly(error, () => { throw error; });
  assert_throws_js(Error, () => assert_throws_exactly(error, () => { throw new Error("expected"); }));
  assert_throws_js(Error, () => assert_throws_exactly(undefined, () => {}));
});

registerTest("WPT object assertions compare nested properties and reject missing data", () => {
  assert_object_equals({ value: { bytes: [1, 2] }, done: false }, { value: { bytes: [1, 2] }, done: false });
  assert_throws_js(Error, () => assert_object_equals({ done: false }, { value: undefined, done: false }));
  assert_throws_js(Error, () => assert_object_equals({ value: [1, 3] }, { value: [1, 2] }));
});

registerTest("WPT typed array assertions check elements and element type", () => {
  assert_typed_array_equals(new Uint8Array([1, 2]), new Uint8Array([1, 2]));
  assert_throws_js(Error, () => assert_typed_array_equals(new Uint8Array([1]), new Uint16Array([1])));
  assert_throws_js(Error, () => assert_typed_array_equals(new Uint8Array([1]), new Uint8Array([2])));
});

registerTest("WPT step_timeout defers callbacks and forwards arguments", async () => {
  let synchronous = true;
  const finished = new Promise(resolve => {
    step_timeout(value => resolve({ value, synchronous }), 0, "argument");
  });
  synchronous = false;
  const result = await finished;
  if (result.synchronous || result.value !== "argument") throw new Error("incorrect step_timeout behavior");
});

globalThis.promise_test(async t => {
  const result = await new Promise(resolve => t.step_timeout(resolve, 0, "context argument"));
  assert_equals(result, "context argument");
}, "WPT test-context step_timeout forwards callback arguments");

let cleanedTimerFired = false;
globalThis.test(t => {
  t.step_timeout(() => { cleanedTimerFired = true; }, 0);
}, "WPT context timer cleanup fixture");

registerTest("WPT test-context timers are canceled during cleanup", async () => {
  await new Promise(resolve => step_timeout(resolve, 0));
  if (cleanedTimerFired) throw new Error("a completed test's timer still fired");
});

registerTest("WPT asynchronous step failures fail their owning test", async () => {
  for (const neverResolve of [false, true]) {
    const failure = new Error("step failed");
    let cleaned = false;
    const result = runWptTest(t => {
      t.add_cleanup(() => { cleaned = true; });
      t.step_timeout(() => { throw failure; }, 0);
      return new Promise(resolve => {
        if (!neverResolve) setTimeout(resolve, 20);
      });
    });
    await promise_rejects_exactly(null, failure, result);
    if (!cleaned) throw new Error("cleanup did not run after step failure");
  }
});

registerTest("WPT step callbacks rethrow to their caller", async () => {
  const failure = new Error("step failed");
  await promise_rejects_exactly(null, failure, runWptTest(t => {
    assert_throws_exactly(failure, () => t.step_func(() => { throw failure; })());
    return new Promise(() => {});
  }));
});

registerTest("WPT cleanup failures fail their owning test", async () => {
  const failure = new Error("cleanup failed");
  await promise_rejects_exactly(null, failure, runWptTest(t => {
    t.add_cleanup(() => { throw failure; });
  }));
});

registerTest("WPT reports both test and cleanup failures", async () => {
  const failure = new Error("step failed");
  const cleanupFailure = new Error("cleanup failed");
  try {
    await runWptTest(t => {
      t.add_cleanup(() => { throw cleanupFailure; });
      t.step_timeout(() => { throw failure; });
      return new Promise(() => {});
    });
    throw new Error("test unexpectedly succeeded");
  } catch (error) {
    if (!(error instanceof AggregateError) || error.errors[0] !== failure || error.errors[1] !== cleanupFailure) {
      throw error;
    }
  }
});

registerTest("WPT DOM rejection assertions validate both exception type and name", async () => {
  const error = new DOMException("stop", "AbortError");
  await promise_rejects_dom(null, "AbortError", Promise.reject(error));
  await promise_rejects_dom(null, 20, Promise.reject(error));
  const fake = Object.assign(new Error("stop"), { name: "AbortError" });
  await promise_rejects_js(null, Error, promise_rejects_dom(null, "AbortError", Promise.reject(fake)));
  await promise_rejects_js(null, Error, promise_rejects_dom(null, "TimeoutError", Promise.reject(error)));
});
