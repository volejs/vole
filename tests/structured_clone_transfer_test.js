import { test } from "vole:test";

function check(condition, message) {
  if (!condition) throw new Error(message);
}

function throwsName(fn, name) {
  try { fn(); } catch (error) {
    if (error.name === name) return;
    throw error;
  }
  throw new Error(`expected ${name}`);
}

test("structuredClone transfers a buffer and preserves its shared views", () => {
  const buffer = new ArrayBuffer(12);
  const bytes = new Uint8Array(buffer);
  bytes.set([1, 2, 3, 4, 5, 6]);
  const words = new Uint16Array(buffer, 2, 3);
  const view = new DataView(buffer, 3, 4);
  const source = { buffer, again: buffer, bytes, words, view };
  source.self = source;
  const copy = structuredClone(source, { transfer: [buffer] });
  check(buffer.detached && bytes.byteLength === 0, "source was not detached");
  check(copy.self === copy && copy.buffer === copy.again, "object identity was lost");
  check(copy.bytes.buffer === copy.buffer && copy.words.buffer === copy.buffer && copy.view.buffer === copy.buffer, "views do not share their buffer");
  check(copy.words.byteOffset === 2 && copy.words.length === 3 && copy.view.byteOffset === 3 && copy.view.byteLength === 4, "view bounds changed");
  check(copy.bytes[0] === 1 && copy.view.getUint8(0) === 4, "bytes changed");
});

test("structuredClone preserves shared buffer identity without transfer", () => {
  const buffer = new ArrayBuffer(8);
  const copy = structuredClone({ buffer, second: buffer, view: new Uint8Array(buffer, 2, 3), data: new DataView(buffer, 1, 4) });
  check(copy.buffer !== buffer && copy.buffer === copy.second && copy.view.buffer === copy.buffer && copy.data.buffer === copy.buffer, "buffer identity was lost");
  check(copy.view.byteOffset === 2 && copy.data.byteOffset === 1, "view offsets changed");
  check(!buffer.detached, "copy detached its source");
});

test("structuredClone validates transfer lists before detaching", () => {
  const buffer = new ArrayBuffer(1);
  throwsName(() => structuredClone(buffer, { transfer: [buffer, buffer] }), "DataCloneError");
  throwsName(() => structuredClone(buffer, { transfer: [buffer, {}] }), "DataCloneError");
  throwsName(() => structuredClone(buffer, { transfer: [new Uint8Array(buffer)] }), "DataCloneError");
  throwsName(() => structuredClone(buffer, { transfer: null }), "TypeError");
  check(!buffer.detached, "invalid transfer detached source");
  const detached = new ArrayBuffer(0);
  structuredClone(detached, { transfer: [detached] });
  throwsName(() => structuredClone(detached), "DataCloneError");
  throwsName(() => structuredClone(null, { transfer: [detached] }), "DataCloneError");
  const viewBuffer = new ArrayBuffer(4);
  const typed = new Uint8Array(viewBuffer);
  const data = new DataView(viewBuffer);
  viewBuffer.transfer();
  throwsName(() => structuredClone(typed), "DataCloneError");
  throwsName(() => structuredClone(data), "DataCloneError");
});

test("structuredClone handles iterable and unreferenced transferables", () => {
  const buffer = new ArrayBuffer(0);
  check(structuredClone(42, { transfer: new Set([buffer]) }) === 42, "value changed");
  check(buffer.detached, "unreferenced buffer was not detached");
  const error = new Error("transfer getter");
  try { structuredClone(null, { get transfer() { throw error; } }); } catch (actual) {
    check(actual === error, "getter error was replaced");
    return;
  }
  throw new Error("getter did not throw");
});

test("structuredClone does not detach on serialization failure", () => {
  const buffer = new ArrayBuffer(4);
  throwsName(() => structuredClone({ buffer, bad() {} }, { transfer: [buffer] }), "DataCloneError");
  check(!buffer.detached, "failed clone detached buffer");
});

test("structuredClone transfers the buffer contents after object getters run", () => {
  const buffer = new ArrayBuffer(4, { maxByteLength: 8 });
  const original = new Uint8Array(buffer);
  original[0] = 1;
  const copy = structuredClone({ buffer, get later() { original[0] = 9; buffer.resize(6); return true; } }, { transfer: [buffer] });
  check(buffer.detached, "buffer not detached");
  check(copy.buffer.resizable && copy.buffer.maxByteLength === 8 && copy.buffer.byteLength === 6, "resizable buffer properties changed");
  check(new Uint8Array(copy.buffer)[0] === 9, "transfer captured stale bytes");
});

test("structuredClone handles views created after a transferred buffer grows", () => {
  const buffer = new ArrayBuffer(2, { maxByteLength: 8 });
  const source = { buffer, get view() { buffer.resize(6); return new Uint8Array(buffer, 2, 4); } };
  const copy = structuredClone(source, { transfer: [buffer] });
  check(copy.view.buffer === copy.buffer && copy.view.byteOffset === 2 && copy.view.length === 4, "grown view was not preserved");
});

test("structuredClone preserves property getter errors during transfer", () => {
  const buffer = new ArrayBuffer(4);
  const error = new Error("getter");
  try { structuredClone({ get value() { throw error; } }, { transfer: [buffer] }); } catch (actual) {
    check(actual === error && !buffer.detached, "getter failure was not propagated atomically");
    return;
  }
  throw new Error("getter did not throw");
});

test("structuredClone preserves other buffers if a getter detaches one", () => {
  const first = new ArrayBuffer(2);
  const second = new ArrayBuffer(2);
  throwsName(() => structuredClone({ get value() { second.transfer(); return 1; } }, { transfer: [first, second] }), "DataCloneError");
  check(!first.detached && second.detached, "a different buffer was detached after failure");
});

test("structuredClone uses intrinsic view information", () => {
  const buffer = new ArrayBuffer(4);
  const view = new Uint8Array(buffer, 1, 2);
  Object.defineProperty(view, "constructor", { value: null });
  Object.defineProperty(view, "buffer", { value: null });
  Object.defineProperty(view, "byteOffset", { value: 999 });
  const copy = structuredClone({ buffer, view }, { transfer: [buffer] });
  check(copy.view instanceof Uint8Array && copy.view.buffer === copy.buffer && copy.view.byteOffset === 1, "view clone relied on overridden properties");
});

test("structuredClone rejects out-of-bounds views without detaching transfer buffers", () => {
  for (const makeView of [
    b => new Uint8Array(b, 4), b => new Uint8Array(b, 4, 4),
    b => new DataView(b, 4), b => new DataView(b, 4, 4),
  ]) {
    const buffer = new ArrayBuffer(8, { maxByteLength: 16 });
    const view = makeView(buffer);
    buffer.resize(2);
    throwsName(() => structuredClone(view, { transfer: [buffer] }), "DataCloneError");
    check(!buffer.detached && buffer.byteLength === 2, "failed clone detached its source");
  }
});

test("structuredClone copies Float16Array views when available", () => {
  if (typeof Float16Array !== "function") return;
  const buffer = new ArrayBuffer(8);
  const view = new Float16Array(buffer, 2, 2);
  view.set([1.5, -2]);
  const copy = structuredClone({ buffer, view }, { transfer: [buffer] });
  check(copy.view instanceof Float16Array && copy.view.buffer === copy.buffer, "incorrect view type or buffer");
  check(copy.view.byteOffset === 2 && copy.view.length === 2 && copy.view[0] === 1.5 && copy.view[1] === -2,
    "Float16Array contents or bounds changed");
});
