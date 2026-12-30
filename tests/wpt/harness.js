import { test as registerTest } from "vole:test";

let currentFile = "<unknown>";
let expectedFailures = new Set();

globalThis.self = globalThis;
globalThis.GLOBAL = globalThis.GLOBAL || {
  isWindow: () => false,
  isWorker: () => true,
  isServiceWorker: () => false,
  isShadowRealm: () => false,
};
self.GLOBAL = globalThis.GLOBAL;

export function setWptCurrentFile(file) {
  currentFile = file;
}

export function setWptExpectedFailures(entries) {
  expectedFailures = new Set(entries);
}

function fullTestName(name) {
  return `${currentFile}: ${name || "<unnamed>"}`;
}

function isExpectedFailure(name) {
  return expectedFailures.has(name) || expectedFailures.has(`${currentFile}: *`);
}

export async function runWptTest(fn, providedContext) {
  const t = providedContext || makeTestContext();
  let failed = false;
  let failure;
  try {
    await Promise.race([Promise.resolve().then(() => fn(t)), t.stepFailure]);
  } catch (error) {
    failed = true;
    failure = error;
  }
  try {
    await t.cleanup();
  } catch (error) {
    if (failed) throw new AggregateError([failure, error], "WPT test and cleanup failed");
    throw error;
  }
  if (failed) throw failure;
}

function registerWptTest(name, fn, providedContext) {
  const fullName = fullTestName(name);
  if (isExpectedFailure(fullName)) {
    registerTest(`${fullName} [expected failure]`, async () => {
      try {
        await runWptTest(fn, providedContext);
      } catch (_) {
        return;
      }
      throw new Error("Expected WPT failure passed");
    });
    return;
  }
  registerTest(fullName, async () => {
    await runWptTest(fn, providedContext);
  });
}

function makeTestContext(resolve, reject) {
  const cleanups = [];
  let rejectStep;
  const stepFailure = new Promise((_, reject) => { rejectStep = reject; });
  // async_test can execute steps before the registered test starts running.
  stepFailure.catch(() => {});
  return {
    stepFailure,
    add_cleanup(fn) {
      cleanups.push(fn);
    },
    cleanup() {
      const results = [];
      for (const cleanup of cleanups.splice(0)) {
        try {
          results.push(cleanup());
        } catch (error) {
          results.push(Promise.reject(error));
        }
      }
      return Promise.all(results);
    },
    step(fn) {
      try {
        return fn();
      } catch (err) {
        rejectStep(err);
        if (reject) reject(err);
        throw err;
      }
    },
    step_func(fn) {
      return (...args) => {
        try {
          return fn(...args);
        } catch (err) {
          rejectStep(err);
          if (reject) reject(err);
          throw err;
        }
      };
    },
    step_timeout(fn, delay = 0, ...args) {
      const step = this.step_func(fn);
      const id = step_timeout((...values) => {
        try { step(...values); } catch (_) { /* already reported to this test */ }
      }, delay, ...args);
      cleanups.push(() => clearTimeout(id));
      return id;
    },
    step_func_done(fn = () => {}) {
      return (...args) => {
        try {
          const value = fn(...args);
          if (resolve) resolve(value);
          return value;
        } catch (err) {
          rejectStep(err);
          if (reject) reject(err);
          throw err;
        }
      };
    },
    unreached_func(message = "Reached unreachable code") {
      return () => {
        const err = new Error(message);
        rejectStep(err);
        if (reject) reject(err);
        throw err;
      };
    },
    done() {
      if (resolve) resolve();
    },
  };
}

globalThis.setup = function setup(fn) {
  if (typeof fn === "function") {
    fn();
  }
};
globalThis.done = function done() {};

globalThis.step_timeout = function step_timeout(callback, delay = 0, ...args) {
  return setTimeout(callback, delay, ...args);
};

globalThis.test = function test(fn, name) {
  const t = makeTestContext();
  let failed = false;
  let error;
  // WPT synchronous tests must run before subsequent top-level side effects.
  try {
    fn.call(t, t);
  } catch (err) {
    failed = true;
    error = err;
  }
  const cleanup = t.cleanup();
  cleanup.catch(() => {});
  registerWptTest(name, async () => {
    await cleanup;
    if (failed) throw error;
  }, t);
};

globalThis.promise_test = function promise_test(fn, name) {
  registerWptTest(name, async (t) => fn.call(t, t));
};

globalThis.async_test = function async_test(fn, name) {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  const t = makeTestContext(resolve, reject);
  registerWptTest(name || "async_test", async () => promise, t);
  if (typeof fn === "function") {
    t.step(() => fn.call(t, t));
  }
  return t;
};

function formatMessage(message) {
  return message ? `: ${message}` : "";
}

function fail(message) {
  throw new Error(message);
}

globalThis.assert_true = function assert_true(actual, message) {
  if (actual !== true) fail(`assert_true failed${formatMessage(message)}; got ${actual}`);
};

globalThis.assert_false = function assert_false(actual, message) {
  if (actual !== false) fail(`assert_false failed${formatMessage(message)}; got ${actual}`);
};

globalThis.assert_greater_than = function assert_greater_than(actual, expected, message) {
  if (!(actual > expected)) {
    fail(`assert_greater_than failed${formatMessage(message)}; expected ${actual} > ${expected}`);
  }
};

globalThis.assert_equals = function assert_equals(actual, expected, message) {
  if (!Object.is(actual, expected)) {
    fail(`assert_equals failed${formatMessage(message)}; expected ${String(expected)}, got ${String(actual)}`);
  }
};

globalThis.assert_not_equals = function assert_not_equals(actual, expected, message) {
  if (Object.is(actual, expected)) {
    fail(`assert_not_equals failed${formatMessage(message)}; both were ${String(actual)}`);
  }
};

globalThis.assert_array_equals = function assert_array_equals(actual, expected, message) {
  if (!actual || actual.length !== expected.length) {
    fail(`assert_array_equals length failed${formatMessage(message)}`);
  }
  for (let i = 0; i < expected.length; i++) {
    if (!Object.is(actual[i], expected[i])) {
      fail(`assert_array_equals failed at index ${i}${formatMessage(message)}; expected ${String(expected[i])}, got ${String(actual[i])}`);
    }
  }
};

globalThis.assert_object_equals = function assert_object_equals(actual, expected, message) {
  const stack = [];
  const compare = (actual, expected) => {
    assert_true(typeof actual === "object" && actual !== null, message);
    assert_true(typeof expected === "object" && expected !== null, message);
    stack.push(actual);
    for (const key in actual) {
      assert_true(Object.prototype.hasOwnProperty.call(expected, key), message);
      if (typeof actual[key] === "object" && actual[key] !== null) {
        if (!stack.includes(actual[key])) compare(actual[key], expected[key]);
      } else {
        assert_equals(actual[key], expected[key], message);
      }
    }
    for (const key in expected) {
      assert_true(Object.prototype.hasOwnProperty.call(actual, key), message);
    }
    stack.pop();
  };
  compare(actual, expected);
};

globalThis.assert_typed_array_equals = function assert_typed_array_equals(actual, expected, message) {
  assert_true(ArrayBuffer.isView(actual) && !(actual instanceof DataView), message);
  assert_true(ArrayBuffer.isView(expected) && !(expected instanceof DataView), message);
  assert_equals(Object.prototype.toString.call(actual), Object.prototype.toString.call(expected), message);
  assert_array_equals(actual, expected, message);
};

globalThis.assert_nested_array_equals = globalThis.assert_array_equals;

globalThis.assert_throws_exactly = function assert_throws_exactly(expected, callback, message) {
  try {
    callback();
  } catch (actual) {
    assert_equals(actual, expected, message);
    return;
  }
  fail(`assert_throws_exactly failed${formatMessage(message)}; function did not throw`);
};

globalThis.assert_throws_js = function assert_throws_js(errorConstructor, fn, message) {
  try {
    fn();
  } catch (err) {
    if (err instanceof errorConstructor) return;
    fail(`assert_throws_js failed${formatMessage(message)}; got ${err && err.constructor && err.constructor.name}`);
  }
  fail(`assert_throws_js failed${formatMessage(message)}; function did not throw`);
};

globalThis.assert_throws_dom = function assert_throws_dom(name, fn, message) {
  try {
    fn();
  } catch (err) {
    if (err && (err.name === name || err.constructor?.name === name)) return;
    fail(`assert_throws_dom failed${formatMessage(message)}; got ${err && err.name}`);
  }
  fail(`assert_throws_dom failed${formatMessage(message)}; function did not throw`);
};

globalThis.assert_unreached = function assert_unreached(message = "Reached unreachable code") {
  fail(message);
};

globalThis.promise_rejects_js = async function promise_rejects_js(_t, errorConstructor, promise, message) {
  try {
    await promise;
  } catch (err) {
    if (err instanceof errorConstructor) return;
    fail(`promise_rejects_js failed${formatMessage(message)}; got ${err && err.constructor && err.constructor.name}`);
  }
  fail(`promise_rejects_js failed${formatMessage(message)}; promise resolved`);
};

globalThis.promise_rejects_exactly = async function promise_rejects_exactly(_t, expected, promise, message) {
  try {
    await promise;
  } catch (actual) {
    assert_equals(actual, expected, message);
    return;
  }
  fail(`promise_rejects_exactly failed${formatMessage(message)}; promise resolved`);
};

globalThis.promise_rejects_dom = async function promise_rejects_dom(_t, expected, promise, message) {
  try {
    await promise;
  } catch (error) {
    assert_true(error instanceof DOMException, message);
    if (typeof expected === "number") assert_equals(error.code, expected, message);
    else assert_equals(error.name, expected, message);
    return;
  }
  fail(`promise_rejects_dom failed${formatMessage(message)}; promise resolved`);
};
