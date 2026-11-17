import { test } from "vole:test";

function expectBytes(actual, expected) {
  if (Array.from(actual).join(",") !== expected.join(",")) {
    throw new Error(`unexpected bytes: ${Array.from(actual)}`);
  }
}

test("byte tee preserves BYOB data and gives each branch its own buffer", async () => {
  const [left, right] = new ReadableStream({
    type: "bytes",
    start(controller) {
      controller.enqueue(new Uint8Array([1, 2, 3]));
      controller.close();
    },
  }).tee();
  const a = left.getReader({ mode: "byob" });
  const b = right.getReader();
  const [first, second] = await Promise.all([a.read(new Uint8Array(4)), b.read()]);
  expectBytes(first.value, [1, 2, 3]);
  expectBytes(second.value, [1, 2, 3]);
  if (first.value.buffer === second.value.buffer) throw new Error("branches share a buffer");
  const done = await Promise.all([a.read(new Uint8Array(4)), b.read()]);
  if (!done.every(result => result.done)) throw new Error("branches did not close");
});

test("byte tee can switch between BYOB and default readers", async () => {
  let value = 0;
  const [left, right] = new ReadableStream({
    type: "bytes",
    pull(controller) {
      controller.enqueue(new Uint8Array([++value]));
      if (value === 3) controller.close();
    },
  }).tee();
  const b = right.getReader();
  for (let value = 1; value <= 3; value++) {
    const byob = value % 2 === 1;
    const a = byob ? left.getReader({ mode: "byob" }) : left.getReader();
    const reads = [byob ? a.read(new Uint8Array(2)) : a.read(), b.read()];
    const [first, second] = await Promise.all(reads);
    expectBytes(first.value, [value]);
    expectBytes(second.value, [value]);
    a.releaseLock();
  }
});

test("tee cancellation preserves both branch reasons", async () => {
  for (const type of [undefined, "bytes"]) {
    let reason;
    const [left, right] = new ReadableStream({ type, cancel(value) { reason = value; } }).tee();
    await Promise.all([left.cancel("left"), right.cancel("right")]);
    if (!Array.isArray(reason) || reason.join(",") !== "left,right") {
      throw new Error("incorrect composite cancel reason");
    }
  }
});

test("byte tee propagates the original source error to both branches", async () => {
  let controller;
  const [left, right] = new ReadableStream({ type: "bytes", start(value) { controller = value; } }).tee();
  const results = Promise.allSettled([
    left.getReader({ mode: "byob" }).read(new Uint8Array(4)),
    right.getReader().read(),
  ]);
  const error = new Error("source failure");
  controller.error(error);
  if (!(await results).every(result => result.status === "rejected" && result.reason === error)) {
    throw new Error("source error identity was lost");
  }
});
