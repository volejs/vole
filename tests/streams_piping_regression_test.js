import { test } from "vole:test";

test("undefined abort reasons create default AbortError exceptions", () => {
  const omitted = new AbortController();
  omitted.abort();
  const explicit = new AbortController();
  explicit.abort(undefined);
  for (const signal of [omitted.signal, explicit.signal, AbortSignal.abort(), AbortSignal.abort(undefined)]) {
    if (!signal.aborted || !(signal.reason instanceof DOMException) || signal.reason.name !== "AbortError") {
      throw new Error("missing default AbortError");
    }
  }
  const reason = explicit.signal.reason;
  explicit.abort("ignored");
  if (explicit.signal.reason !== reason) throw new Error("repeated abort replaced the original reason");
});

test("pre-aborted pipes preserve custom cancel and abort reason identities", async () => {
  for (const reason of [null, false, 0, "", { message: "stop" }]) {
    const controller = new AbortController();
    controller.abort(reason);
    let canceled, aborted;
    const source = new ReadableStream({ cancel(value) { canceled = value; } });
    const target = new WritableStream({ abort(value) { aborted = value; } });
    let rejected = false;
    try { await source.pipeTo(target, { signal: controller.signal }); } catch (error) {
      rejected = true;
      if (error !== reason) throw new Error("pipe rejection changed reason");
    }
    if (!rejected || canceled !== reason || aborted !== reason || controller.signal.reason !== reason) {
      throw new Error("abort propagation lost a custom reason");
    }
  }
});

test("enqueue does not synchronously execute a pipe destination write", async () => {
  let controller;
  let enqueuing = false;
  const chunks = [];
  const source = new ReadableStream({ start(value) { controller = value; } }, { highWaterMark: 0 });
  const target = new WritableStream({ write(chunk) {
    if (enqueuing) throw new Error("sink write ran during enqueue");
    chunks.push(chunk);
  } });
  const piping = source.pipeTo(target);
  await Promise.resolve();
  enqueuing = true;
  controller.enqueue("chunk");
  if (chunks.length !== 0) throw new Error("enqueue synchronously delivered data");
  enqueuing = false;
  controller.close();
  await piping;
  if (chunks.join(",") !== "chunk") throw new Error("deferred write lost data");
});
