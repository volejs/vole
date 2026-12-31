import { beforeAll, afterAll, describe, test } from "vole:test";
import { alloc, unsafeView, structType, callback, persistentCallback, open, close, call, define } from "vole:ffi";
import { execSync } from "vole:exec";
import { mkdirSync, removeSync } from "vole:fs";
import { platform, pid } from "vole:os";

const DIR = "target/vole-ffi-tests";
const EXT = platform === "windows" ? "dll" : platform === "macos" ? "dylib" : "so";
const LIB_PATH = `${DIR}/ffi_test_${pid}.${EXT}`;

function assertEqual(actual, expected, message) {
  if (!Object.is(actual, expected)) {
    throw new Error(message || `expected ${String(expected)} but got ${String(actual)}`);
  }
}

function assertThrows(fn, ctor) {
  try { fn(); } catch (error) {
    if (error instanceof ctor) return;
    throw new Error(`expected ${ctor.name}, got ${error}`);
  }
  throw new Error(`expected ${ctor.name}`);
}

function compileFixture() {
  mkdirSync(DIR, { recursive: true });
  const src = "tests/fixtures/ffi_test.c";
  const commands = platform === "windows"
    ? [
        `cc -shared -o "${LIB_PATH}" "${src}"`,
        `cl /nologo /LD "${src}" /Fo:"${DIR}/ffi_test_${pid}.obj" /Fe:"${LIB_PATH}" /link /IMPLIB:"${DIR}/ffi_test_${pid}.lib"`,
      ]
    : [platform === "macos"
        ? `cc -dynamiclib -o "${LIB_PATH}" "${src}"`
        : `cc -shared -fPIC -pthread -o "${LIB_PATH}" "${src}"`];
  let error = "";
  for (const command of commands) {
    const result = execSync(command, {});
    if (result.status.success) return;
    error += result.stderr;
  }
  throw new Error(`could not build FFI test fixture: ${error}`);
}

function withLibrary(fn) {
  const handle = open(LIB_PATH);
  try { return fn(handle); } finally { close(handle); }
}

function echo(handle, type, value, symbol = `echo_${type}`) {
  return call(handle, symbol, [value], { parameters: [type], result: type });
}

describe("vole:ffi", () => {
  beforeAll(compileFixture);
  afterAll(() => { try { removeSync(LIB_PATH); } catch {} });

  test("opens and closes libraries", () => {
    const handle = open(LIB_PATH);
    assertEqual(typeof handle, "bigint");
    close(handle);
    assertThrows(() => call(handle, "add_ints", [1, 2], { parameters: ["i32", "i32"], result: "i32" }), Error);
  });

  test("calls integer and floating-point functions", () => withLibrary(handle => {
    assertEqual(call(handle, "add_ints", [2, 3], { parameters: ["i32", "i32"], result: "i32" }), 5);
    assertEqual(call(handle, "add_doubles", [2.5, 3.5], { parameters: ["f64", "f64"], result: "f64" }), 6);
    const add = define(handle, "add_ints", { parameters: ["i32", "i32"], result: "i32" });
    assertEqual(add(-5, 5), 0);
    assertEqual(echo(handle, "f32", 1.5), 1.5);
    assertEqual(echo(handle, "f32", 1), 1);
    assertEqual(echo(handle, "f32", -0), -0);
    assertEqual(echo(handle, "f64", -13.25), -13.25);
    assertEqual(Number.isNaN(echo(handle, "f64", NaN)), true);
    assertEqual(echo(handle, "f64", Infinity), Infinity);
    assertEqual(call(handle, "invert_bool", [true], { parameters: ["bool"], result: "bool" }), false);
    assertEqual(call(handle, "invert_bool", [false], { parameters: ["bool"], result: "bool" }), true);
    assertEqual(call(handle, "mixed_values", [-3, 1.25, 9, 0.5], {
      parameters: ["i8", "f64", "u16", "f32"], result: "f64",
    }), 7.75);
    assertEqual(call(handle, "constant_u64", [], { parameters: [], result: "u64" }), 18446744073709551615n);
    assertEqual(call(handle, "no_op", [], { parameters: [], result: "void" }), undefined);
  }));

  test("supports signatures with more than 64 parameters", () => withLibrary(handle => {
    const values = Array.from({ length: 65 }, (_, i) => i);
    assertEqual(call(handle, "sum_65", values, { parameters: Array(65).fill("i32"), result: "i32" }), 64);
  }));

  test("preserves integer boundaries and wide BigInt values", () => withLibrary(handle => {
    for (const [type, values] of [
      ["i8", [-128, 127]], ["i16", [-32768, 32767]],
      ["i32", [-2147483648, 2147483647]], ["u8", [0, 255]],
      ["u16", [0, 65535]], ["u32", [0, 4294967295]],
    ]) for (const value of values) assertEqual(echo(handle, type, value), value);
    for (const value of [-9223372036854775808n, 9223372036854775807n]) assertEqual(echo(handle, "i64", value), value);
    for (const value of [0n, 18446744073709551615n]) assertEqual(echo(handle, "u64", value), value);
    assertEqual(echo(handle, "i64", 42), 42n);
    assertEqual(echo(handle, "usize", 42n), 42n);
    assertEqual(echo(handle, "isize", -42n), -42n);
  }));

  test("keeps C strings alive through the call and result conversion", () => withLibrary(handle => {
    assertEqual(call(handle, "strlen_c", ["hello"], { parameters: ["string"], result: "i32" }), 5);
    assertEqual(call(handle, "greet", ["FFI"], { parameters: ["string"], result: "string" }), "Hello, FFI!");
    for (let i = 0; i < 1000; i++) assertEqual(echo(handle, "string", `value ${i}`), `value ${i}`);
  }));

  test("passes rooted writable buffers without copying and preserves aliases", () => withLibrary(handle => {
    const buffer = new ArrayBuffer(8);
    const bytes = new Uint8Array(buffer);
    bytes.set([1, 2, 3, 4, 5, 6, 7, 8]);
    call(handle, "increment_bytes", [buffer, 2], { parameters: ["pointer", "u32"], result: "void" });
    assertEqual(bytes[0], 2);
    assertEqual(bytes[1], 3);
    const first = new Uint8Array(buffer, 2, 3);
    const second = new Uint16Array(buffer, 2, 2);
    call(handle, "increment_bytes", [second, 2], { parameters: ["pointer", "u32"], result: "void" });
    assertEqual(bytes[2], 4);
    assertEqual(bytes[3], 5);
    call(handle, "alias_bytes", [first, new Uint8Array(buffer, 3, 1)], { parameters: ["pointer", "pointer"], result: "void" });
    assertEqual(bytes[3], 42);
    assertEqual(bytes[1], 3);
    call(handle, "increment_bytes", [new Uint8Array(0), 0], { parameters: ["pointer", "u32"], result: "void" });
  }));

  test("represents returned pointers without losing precision", () => withLibrary(handle => {
    const bytes = new Uint8Array([10, 20]);
    const address = echo(handle, "pointer", bytes);
    assertEqual(typeof address, "bigint");
    call(handle, "increment_bytes", [address, 2], { parameters: ["pointer", "u32"], result: "void" });
    assertEqual(bytes[0], 11);
    assertEqual(bytes[1], 21);
    assertEqual(echo(handle, "pointer", null), null);
    assertEqual(call(handle, "is_null_pointer", [null], { parameters: ["pointer"], result: "bool" }), true);
  }));

  test("managed pointers read and write native-endian scalar values", () => {
    const memory = alloc(24);
    try {
      assertEqual(memory.byteLength, 24);
      assertEqual(memory.readU32(0), 0);
      for (const [write, read, value] of [
        ["writeU8", "readU8", 255], ["writeI8", "readI8", -128],
        ["writeU16", "readU16", 65535], ["writeI16", "readI16", -32768],
        ["writeU32", "readU32", 4294967295], ["writeI32", "readI32", -2147483648],
        ["writeU64", "readU64", 18446744073709551615n],
        ["writeI64", "readI64", -9223372036854775808n],
        ["writeF32", "readF32", -3.5], ["writeF64", "readF64", 1.25],
      ]) {
        memory[write](1, value); // Unaligned accesses are supported.
        assertEqual(memory[read](1), value, `${read} did not round-trip`);
      }
      memory.writeU32(1, 0x12345678);
      const bytes = memory.readBytes(1, 4);
      const littleEndian = new Uint8Array(new Uint16Array([1]).buffer)[0] === 1;
      assertEqual(new DataView(bytes.buffer).getUint32(0, littleEndian), 0x12345678);
      bytes[0] ^= 255;
      assertEqual(memory.readU32(1), 0x12345678, "readBytes exposed the allocation");
      const source = new Uint8Array([10, 20, 30, 40]);
      memory.writeBytes(4, source.subarray(1, 3));
      assertEqual(memory.readU8(4), 20);
      assertEqual(memory.readU8(5), 30);
      memory.writeBytes(6, source.buffer);
      assertEqual(memory.readU8(9), 40);
      const resizable = new ArrayBuffer(2, { maxByteLength: 8 });
      const tracking = new Uint8Array(resizable);
      resizable.resize(4);
      tracking.set([7, 8, 9, 10]);
      Object.defineProperty(tracking, "byteLength", { get() { throw new Error("shadowed getter called"); } });
      memory.writeBytes(10, tracking);
      assertEqual(memory.readU8(13), 10, "grown view was truncated");
      resizable.resize(1);
      memory.writeBytes(14, tracking);
      assertEqual(memory.readU8(14), 7, "shrunk view was rejected or misread");
      if (typeof ArrayBuffer.prototype.transferToImmutable === "function") {
        const immutable = new Uint8Array([99]).buffer.transferToImmutable();
        memory.writeBytes(15, immutable);
        assertEqual(memory.readU8(15), 99);
      }
    } finally { memory.free(); }
  });

  test("managed pointers work as FFI arguments and preserve aliases", () => withLibrary(handle => {
    const memory = alloc(4);
    try {
      memory.writeBytes(0, new Uint8Array([1, 2, 3, 4]));
      call(handle, "increment_bytes", [memory, 4], { parameters: ["pointer", "u32"], result: "void" });
      assertEqual(call(handle, "is_aligned_16", [memory], { parameters: ["pointer"], result: "bool" }), true);
      assertEqual(memory.readU8(0), 2);
      assertEqual(memory.readU8(3), 5);
      call(handle, "alias_bytes", [memory, memory], { parameters: ["pointer", "pointer"], result: "void" });
      assertEqual(memory.readU8(0), 4);
      assertEqual(memory.readU8(1), 40);
      assertEqual(typeof echo(handle, "pointer", memory), "bigint");
      const fake = Object.create(Object.getPrototypeOf(memory));
      assertThrows(() => echo(handle, "pointer", fake), TypeError);
      assertThrows(() => memory.readU8.call(fake, 0), TypeError);
    } finally { memory.free(); }
    assertThrows(() => echo(handle, "pointer", memory), TypeError);
  }));

  test("managed pointers validate allocation, bounds and lifetime", () => {
    for (const size of [-1, 0.5, Infinity, 9007199254740992, 18446744073709551615n]) {
      assertThrows(() => alloc(size), RangeError);
    }
    assertThrows(() => alloc("4"), TypeError);
    const memory = alloc(8n);
    assertEqual(memory.readBytes(8, 0).length, 0);
    assertThrows(() => memory.readU32(5), RangeError);
    assertThrows(() => memory.writeU64(1, 1n), RangeError);
    assertThrows(() => memory.readU8(-1), RangeError);
    assertThrows(() => memory.readBytes(1, 18446744073709551615n), RangeError);
    assertThrows(() => memory.writeU8(0, 256), RangeError);
    assertThrows(() => memory.writeI64(0, 9223372036854775808n), RangeError);
    assertThrows(() => memory.writeF32(0, 1e300), RangeError);
    assertThrows(() => memory.writeF64(0, "1"), TypeError);
    assertThrows(() => memory.writeBytes(0, new Uint16Array(1)), TypeError);
    const detached = new ArrayBuffer(2);
    detached.transfer();
    assertThrows(() => memory.writeBytes(0, detached), TypeError);
    if (typeof SharedArrayBuffer === "function") {
      assertThrows(() => memory.writeBytes(0, new Uint8Array(new SharedArrayBuffer(1))), TypeError);
    }
    memory.free();
    memory.free(); // Idempotent.
    assertThrows(() => memory.byteLength, TypeError);
    assertThrows(() => memory.readU8(0), TypeError);
    assertThrows(() => memory.writeBytes(0, new Uint8Array(0)), TypeError);
    const empty = alloc(0);
    assertEqual(empty.byteLength, 0);
    assertEqual(empty.readBytes(0, 0).length, 0);
    assertThrows(() => empty.readU8(0), RangeError);
    empty.free();
  });

  test("unsafe views access foreign memory without taking ownership", () => withLibrary(handle => {
    const address = call(handle, "allocate_test_memory", [16], { parameters: ["u32"], result: "pointer" });
    if (address === null) throw new Error("native allocation failed");
    const view = unsafeView(address, 16);
    let alias;
    try {
      assertEqual(view.byteLength, 16);
      const empty = unsafeView(address, 0);
      try {
        assertEqual(empty.readBytes(0, 0).length, 0);
        empty.writeBytes(0, new Uint8Array(0));
        assertThrows(() => empty.readU8(0), RangeError);
      } finally { empty.close(); }
      assertEqual(view.readU32(0), 0);
      view.writeU64(1, 18446744073709551615n);
      assertEqual(view.readU64(1), 18446744073709551615n);
      view.writeBytes(0, new Uint8Array([1, 2, 3]));
      call(handle, "increment_bytes", [view, 3], { parameters: ["pointer", "u32"], result: "void" });
      assertEqual(view.readU8(0), 2);
      assertEqual(view.readU8(1), 3);
      alias = unsafeView(address + 1n, 15);
      call(handle, "alias_bytes", [view, alias], { parameters: ["pointer", "pointer"], result: "void" });
      assertEqual(view.readU8(1), 42);
      assertEqual(alias.readU8(0), 42);
      assertThrows(() => view.readU32(13), RangeError);
      assertThrows(() => view.writeBytes(15, new Uint8Array([1, 2])), RangeError);
      assertEqual(view.readBytes(16, 0).length, 0);
      view.writeBytes(16, new Uint8Array(0));
      const fake = Object.create(Object.getPrototypeOf(view));
      assertThrows(() => view.readU8.call(fake, 0), TypeError);
      assertThrows(() => echo(handle, "pointer", fake), TypeError);
      assertEqual(typeof view.free, "undefined");
      view.close();
      view.close();
      assertThrows(() => view.readU8(0), TypeError);
      assertThrows(() => view.byteLength, TypeError);
      assertThrows(() => echo(handle, "pointer", view), TypeError);
      assertEqual(alias.readU8(0), 42, "closing a view released foreign memory");
    } finally {
      view.close();
      if (alias) alias.close();
      call(handle, "release_test_memory", [address], { parameters: ["pointer"], result: "void" });
    }
  }));

  test("unsafe views reject malformed addresses and lengths before access", () => {
    for (const address of [null, undefined, 1, "1", {}]) {
      assertThrows(() => unsafeView(address, 1), TypeError);
    }
    for (const [address, length] of [[0n, 0], [-1n, 1], [1n, -1], [18446744073709551615n, 2]]) {
      assertThrows(() => unsafeView(address, length), RangeError);
    }
  });

  test("lays out nested C structs and passes them by value", () => withLibrary(handle => {
    const point = structType([["x", "i32"], ["y", "i32"]]);
    const tiny = structType([["value", "u8"]]);
    const inner = structType([["code", "u16"], ["flag", "u8"]]);
    const outer = structType([["tag", "u8"], ["inner", inner], ["value", "f64"], ["stamp", "u64"]]);
    const scalar = symbol => call(handle, symbol, [], { result: "u32" });
    assertEqual(outer.size, scalar("outer_size"));
    assertEqual(outer.alignment, scalar("outer_alignment"));
    assertEqual(outer.offsetOf("inner"), scalar("outer_inner_offset"));
    assertEqual(outer.offsetOf("value"), scalar("outer_value_offset"));
    const p = call(handle, "make_point", [10, 20], { parameters: ["i32", "i32"], result: point });
    const shifted = call(handle, "shift_point", [p, 5], { parameters: [point, "i32"], result: point });
    const value = call(handle, "make_outer", [7, 1000, 9, 1.25], {
      parameters: ["u8", "u16", "u8", "f64"], result: outer,
    });
    const updated = call(handle, "update_outer", [value], { parameters: [outer], result: outer });
    const inputTiny = alloc(tiny.size);
    inputTiny.writeU8(0, 41);
    const outputTiny = call(handle, "echo_tiny", [inputTiny], { parameters: [tiny], result: tiny });
    try {
      assertEqual(outputTiny.byteLength, 1);
      assertEqual(outputTiny.readU8(0), 42);
      assertEqual(inputTiny.readU8(0), 41);
      assertEqual(p.byteLength, point.size);
      assertEqual(p.readI32(point.offsetOf("x")), 10);
      assertEqual(shifted.readI32(point.offsetOf("x")), 15);
      assertEqual(shifted.readI32(point.offsetOf("y")), 20);
      assertEqual(value.readU8(outer.offsetOf("tag")), 7);
      assertEqual(updated.readU8(outer.offsetOf("tag")), 8);
      assertEqual(updated.readU16(outer.offsetOf("inner") + inner.offsetOf("code")), 1002);
      assertEqual(updated.readU8(outer.offsetOf("inner") + inner.offsetOf("flag")), 12);
      assertEqual(updated.readF64(outer.offsetOf("value")), 2.5);
      assertEqual(updated.readU64(outer.offsetOf("stamp")), 1234567890128n);
      const address = echo(handle, "pointer", value);
      const view = unsafeView(address, outer.size);
      try {
        const copied = call(handle, "update_outer", [view], { parameters: [outer], result: outer });
        try { assertEqual(copied.readF64(outer.offsetOf("value")), 2.5); } finally { copied.free(); }
      } finally { view.close(); }
    } finally { p.free(); shifted.free(); value.free(); updated.free(); inputTiny.free(); outputTiny.free(); }
  }));

  test("validates struct descriptors and argument storage", () => withLibrary(handle => {
    assertThrows(() => structType([]), RangeError);
    assertThrows(() => structType([["a", "void"]]), TypeError);
    assertThrows(() => structType([["a", "i32"], ["a", "i32"]]), TypeError);
    assertThrows(() => structType([["", "i32"]]), TypeError);
    assertThrows(() => structType([["a"]]), TypeError);
    assertThrows(() => structType([["a", {}]]), TypeError);
    const point = structType([["x", "i32"], ["y", "i32"]]);
    assertThrows(() => point.offsetOf("missing"), TypeError);
    const tiny = alloc(point.size - 1);
    try {
      assertThrows(() => call(handle, "shift_point", [tiny, 1], { parameters: [point, "i32"], result: point }), RangeError);
      assertThrows(() => call(handle, "shift_point", [{}, 1], { parameters: [point, "i32"], result: point }), TypeError);
    } finally { tiny.free(); }
    assertThrows(() => call(handle, "shift_point", [tiny, 1], { parameters: [point, "i32"], result: point }), TypeError);
    let nested = point;
    for (let i = 1; i < 32; i++) nested = structType([["nested", nested]]);
    assertThrows(() => structType([["nested", nested]]), RangeError);
  }));

  test("invokes synchronous callbacks with scalar and pointer signatures", () => withLibrary(handle => {
    const add = callback((a, b) => a + b, { parameters: ["i32", "i32"], result: "i32" });
    assertEqual(call(handle, "invoke_i32", [add, -20, 7], { parameters: ["pointer", "i32", "i32"], result: "i32" }), -13);
    assertEqual(call(handle, "invoke_twice", [add], { parameters: ["pointer"], result: "i32" }), 10);
    const small = callback(value => value - 1, { parameters: ["i8"], result: "i8" });
    assertEqual(call(handle, "invoke_i8", [small, -100], { parameters: ["pointer", "i8"], result: "i8" }), -101);
    const flag = callback(value => !value, { parameters: ["bool"], result: "bool" });
    assertEqual(call(handle, "invoke_u8", [flag, true], { parameters: ["pointer", "bool"], result: "bool" }), false);
    const wide = callback(value => value - 1n, { parameters: ["u64"], result: "u64" });
    assertEqual(call(handle, "invoke_u64", [wide, 18446744073709551615n], { parameters: ["pointer", "u64"], result: "u64" }), 18446744073709551614n);
    const number = callback(value => value * 1.5, { parameters: ["f64"], result: "f64" });
    assertEqual(call(handle, "invoke_double", [number, 2.5], { parameters: ["pointer", "f64"], result: "f64" }), 3.75);
    const float = callback(value => value * 2, { parameters: ["f32"], result: "f32" });
    assertEqual(call(handle, "invoke_float", [float, 1.25], { parameters: ["pointer", "f32"], result: "f32" }), 2.5);
    for (let i = 0; i < 100; i++) {
      assertEqual(call(handle, "invoke_i32", [add, i, 1], { parameters: ["pointer", "i32", "i32"], result: "i32" }), i + 1);
    }
    const pointer = callback(value => value, { parameters: ["pointer"], result: "pointer" });
    assertEqual(call(handle, "invoke_pointer", [pointer, null], { parameters: ["pointer", "pointer"], result: "pointer" }), null);
    const memory = alloc(1);
    try {
      const address = echo(handle, "pointer", memory);
      assertEqual(call(handle, "invoke_pointer", [pointer, address], { parameters: ["pointer", "pointer"], result: "pointer" }), address);
    } finally { memory.free(); }
    const nested = callback((a, b) => call(handle, "add_ints", [a, b], { parameters: ["i32", "i32"], result: "i32" }), { parameters: ["i32", "i32"], result: "i32" });
    assertEqual(call(handle, "invoke_i32", [nested, 2, 3], { parameters: ["pointer", "i32", "i32"], result: "i32" }), 5);
    let called = false;
    call(handle, "invoke_void", [callback(() => { called = true; }, {})], { parameters: ["pointer"], result: "void" });
    assertEqual(called, true);
  }));

  test("propagates callback errors after native code returns", () => withLibrary(handle => {
    const expected = new Error("callback failed");
    let count = 0;
    const failing = callback(() => { count++; throw expected; }, { parameters: ["i32", "i32"], result: "i32" });
    try {
      call(handle, "invoke_twice", [failing], { parameters: ["pointer"], result: "i32" });
      throw new Error("callback error was not propagated");
    } catch (error) { assertEqual(error, expected); }
    assertEqual(count, 1);
    const bad = callback(() => "invalid", { parameters: ["i32", "i32"], result: "i32" });
    assertThrows(() => call(handle, "invoke_twice", [bad], { parameters: ["pointer"], result: "i32" }), TypeError);
    assertThrows(() => callback(() => {}, { parameters: ["void"], result: "void" }), TypeError);
    assertThrows(() => callback(() => {}, { parameters: [], result: "invalid" }), TypeError);
  }));

  test("copies by-value struct arguments and results in callbacks", () => withLibrary(handle => {
    const point = structType([["x", "i32"], ["y", "i32"]]);
    const inner = structType([["code", "u16"], ["flag", "u8"]]);
    const outer = structType([["tag", "u8"], ["inner", inner], ["value", "f64"], ["stamp", "u64"]]);
    const tiny = structType([["value", "u8"]]);
    const make = (type, symbol, args, parameters) => call(handle, symbol, args, { parameters, result: type });
    const original = make(point, "make_point", [3, 4], ["i32", "i32"]);
    let incoming;
    const changePoint = callback(value => {
      incoming = value;
      value.writeI32(point.offsetOf("x"), 99);
      return value;
    }, { parameters: [point], result: point });
    const changed = call(handle, "invoke_point", [changePoint, original], { parameters: ["pointer", point], result: point });
    try {
      assertEqual(original.readI32(point.offsetOf("x")), 3);
      assertEqual(changed.readI32(point.offsetOf("x")), 99);
      assertEqual(changed.readI32(point.offsetOf("y")), 4);
    } finally { original.free(); incoming.free(); changed.free(); }
    const originalOuter = make(outer, "make_outer", [7, 1000, 9, 1.25], ["u8", "u16", "u8", "f64"]);
    let callbackOuter;
    const changeOuter = callback(value => {
      callbackOuter = value;
      value.writeF64(outer.offsetOf("value"), 8.5);
      return value;
    }, { parameters: [outer], result: outer });
    const changedOuter = call(handle, "invoke_outer", [changeOuter, originalOuter], { parameters: ["pointer", outer], result: outer });
    try {
      assertEqual(originalOuter.readF64(outer.offsetOf("value")), 1.25);
      assertEqual(changedOuter.readF64(outer.offsetOf("value")), 8.5);
      assertEqual(changedOuter.readU16(outer.offsetOf("inner") + inner.offsetOf("code")), 1000);
      assertEqual(changedOuter.readU64(outer.offsetOf("stamp")), 1234567890123n);
      const occupied = new Set([outer.offsetOf("tag"), outer.offsetOf("inner") + inner.offsetOf("flag")]);
      for (const [offset, size] of [[outer.offsetOf("inner") + inner.offsetOf("code"), 2], [outer.offsetOf("value"), 8], [outer.offsetOf("stamp"), 8]]) {
        for (let i = 0; i < size; i++) occupied.add(offset + i);
      }
      for (let i = 0; i < outer.size; i++) if (!occupied.has(i)) {
        assertEqual(originalOuter.readU8(i), 0);
        assertEqual(callbackOuter.readU8(i), 0);
        assertEqual(changedOuter.readU8(i), 0);
      }
    } finally { originalOuter.free(); callbackOuter.free(); changedOuter.free(); }
    let callbackTiny;
    const tinyInput = alloc(1);
    tinyInput.writeU8(0, 11);
    const changeTiny = callback(value => { callbackTiny = value; value.writeU8(0, 42); return value; }, { parameters: [tiny], result: tiny });
    const tinyOutput = call(handle, "invoke_tiny", [changeTiny, tinyInput], { parameters: ["pointer", tiny], result: tiny });
    try { assertEqual(tinyOutput.readU8(0), 42); assertEqual(tinyInput.readU8(0), 11); }
    finally { tinyInput.free(); callbackTiny.free(); tinyOutput.free(); }
    const thrown = new Error("struct callback failed");
    const failing = callback(value => { value.free(); throw thrown; }, { parameters: [tiny], result: tiny });
    try { call(handle, "observe_tiny_callback", [failing], { parameters: ["pointer"], result: "void" }); throw new Error("missing error"); }
    catch (error) { assertEqual(error, thrown); }
    assertEqual(call(handle, "get_tiny_callback_result", [], { result: "i32" }), 0);
    const tooSmall = alloc(0);
    try {
      const bad = callback(value => { value.free(); return tooSmall; }, { parameters: [tiny], result: tiny });
      assertThrows(() => call(handle, "observe_tiny_callback", [bad], { parameters: ["pointer"], result: "void" }), RangeError);
      const invalid = callback(value => { value.free(); return {}; }, { parameters: [tiny], result: tiny });
      assertThrows(() => call(handle, "observe_tiny_callback", [invalid], { parameters: ["pointer"], result: "void" }), TypeError);
    } finally { tooSmall.free(); }
    const freed = alloc(1);
    freed.free();
    const closed = callback(value => { value.free(); return freed; }, { parameters: [tiny], result: tiny });
    assertThrows(() => call(handle, "observe_tiny_callback", [closed], { parameters: ["pointer"], result: "void" }), TypeError);
    const foreign = alloc(1);
    foreign.writeU8(0, 55);
    const view = unsafeView(echo(handle, "pointer", foreign), 1);
    try {
      const copyView = callback(value => { value.free(); return view; }, { parameters: [tiny], result: tiny });
      call(handle, "observe_tiny_callback", [copyView], { parameters: ["pointer"], result: "void" });
      assertEqual(call(handle, "get_tiny_callback_result", [], { result: "i32" }), 55);
    } finally { view.close(); foreign.free(); }
  }));

  test("supports callback strings and keeps results alive until the native call returns", () => withLibrary(handle => {
    const suffix = callback(value => value === null ? null : `${value}!`, { parameters: ["cstring"], result: "string" });
    assertEqual(call(handle, "invoke_string", [suffix, "hello"], { parameters: ["pointer", "string"], result: "string" }), "hello!");
    assertEqual(call(handle, "invoke_string", [suffix, null], { parameters: ["pointer", "pointer"], result: "string" }), null);
    assertEqual(call(handle, "verify_callback_strings", [suffix], { parameters: ["pointer"], result: "i32" }), 1);
    for (const value of [42, "bad\0string"]) {
      const bad = callback(() => value, { parameters: ["string"], result: "string" });
      assertThrows(() => call(handle, "invoke_string", [bad, "x"], { parameters: ["pointer", "string"], result: "string" }), TypeError);
    }
  }));

  test("keeps persistent callbacks callable across native calls", () => withLibrary(handle => {
    let count = 0;
    let cb = persistentCallback((a, b) => { count++; return a + b; }, { parameters: ["i32", "i32"], result: "i32" });
    assertEqual(typeof cb.pointer, "bigint");
    try {
      call(handle, "store_callback", [cb], { parameters: ["pointer"], result: "void" });
      assertEqual(call(handle, "invoke_stored_callback", [10, 20], { parameters: ["i32", "i32"], result: "i32" }), 30);
      assertEqual(call(handle, "invoke_stored_callback", [7, 9], { parameters: ["i32", "i32"], result: "i32" }), 16);
      assertEqual(count, 2);
      // Even calls that do not explicitly pass cb may invoke its saved address.
      assertThrows(() => call(handle, "increment_bytes", [new Uint8Array([1]), 1], { parameters: ["pointer", "u32"], result: "void" }), TypeError);
      call(handle, "clear_stored_callback", [], { result: "void" });
    } finally { cb.close(); }
    cb.close();
    assertThrows(() => cb.pointer, TypeError);
    assertThrows(() => call(handle, "store_callback", [cb], { parameters: ["pointer"], result: "void" }), TypeError);
    const bytes = new Uint8Array([1]);
    call(handle, "increment_bytes", [bytes, 1], { parameters: ["pointer", "u32"], result: "void" });
    assertEqual(bytes[0], 2);
  }));

  test("preserves persistent callback errors and prevents closing during a native call", () => withLibrary(handle => {
    const thrown = new Error("persistent callback failed");
    let fail = true;
    let cb;
    cb = persistentCallback((a, b) => {
      assertThrows(() => cb.close(), TypeError);
      if (fail) throw thrown;
      return a * b;
    }, { parameters: ["i32", "i32"], result: "i32" });
    try {
      call(handle, "store_callback", [cb.pointer], { parameters: ["pointer"], result: "void" });
      try { call(handle, "invoke_stored_callback", [2, 3], { parameters: ["i32", "i32"], result: "i32" }); throw new Error("missing callback exception"); }
      catch (error) { assertEqual(error, thrown); }
      fail = false;
      assertEqual(call(handle, "invoke_stored_callback", [2, 3], { parameters: ["i32", "i32"], result: "i32" }), 6);
      call(handle, "clear_stored_callback", [], { result: "void" });
    } finally { cb.close(); }
  }));

  test("clears errors from every callback after a native call", () => withLibrary(handle => {
    const first = new Error("first callback");
    const second = new Error("second callback");
    const one = callback(() => { throw first; }, { parameters: ["i32", "i32"], result: "i32" });
    const two = persistentCallback(() => { throw second; }, { parameters: ["i32", "i32"], result: "i32" });
    try {
      try { call(handle, "invoke_two_callbacks", [one, two], { parameters: ["pointer", "pointer"], result: "i32" }); throw new Error("missing error"); }
      catch (error) { assertEqual(error, first); }
      call(handle, "no_op", [], { result: "void" });
    } finally { two.close(); }
  }));

  test("propagates errors from callbacks registered during a native call", () => withLibrary(handle => {
    const expected = new Error("new callback failed");
    let saved;
    const register = callback(() => {
      saved = persistentCallback(() => { throw expected; }, { parameters: ["i32", "i32"], result: "i32" });
      call(handle, "store_callback", [saved], { parameters: ["pointer"], result: "void" });
      return 0;
    }, { parameters: ["i32", "i32"], result: "i32" });
    try {
      try { call(handle, "register_then_invoke", [register], { parameters: ["pointer"], result: "i32" }); throw new Error("missing callback exception"); }
      catch (error) { assertEqual(error, expected); }
      call(handle, "clear_stored_callback", [], { result: "void" });
    } finally { if (saved) saved.close(); }
  }));

  test("keeps persistent string results alive through nested FFI calls", () => withLibrary(handle => {
    const cb = persistentCallback(value => {
      if (value === "second") call(handle, "no_op", [], { result: "void" });
      return `${value}!`;
    }, { parameters: ["string"], result: "string" });
    try {
      call(handle, "store_string_callback", [cb], { parameters: ["pointer"], result: "void" });
      assertEqual(call(handle, "verify_stored_strings", [], { result: "i32" }), 1);
      call(handle, "clear_stored_string_callback", [], { result: "void" });
    } finally { cb.close(); }
  }));

  test("passes structs by value through persistent callbacks", () => withLibrary(handle => {
    const inner = structType([["code", "u16"], ["flag", "u8"]]);
    const outer = structType([["tag", "u8"], ["inner", inner], ["value", "f64"], ["stamp", "u64"]]);
    let received;
    const cb = persistentCallback(value => {
      received = value;
      value.writeF64(outer.offsetOf("value"), 12.5);
      return value;
    }, { parameters: [outer], result: outer });
    const input = call(handle, "make_outer", [7, 1000, 9, 1.25], {
      parameters: ["u8", "u16", "u8", "f64"], result: outer,
    });
    let output;
    try {
      call(handle, "store_outer_callback", [cb], { parameters: ["pointer"], result: "void" });
      output = call(handle, "invoke_stored_outer", [input], { parameters: [outer], result: outer });
      assertEqual(input.readF64(outer.offsetOf("value")), 1.25);
      assertEqual(output.readF64(outer.offsetOf("value")), 12.5);
      assertEqual(output.readU64(outer.offsetOf("stamp")), 1234567890123n);
      call(handle, "clear_stored_outer_callback", [], { result: "void" });
    } finally { if (output) output.free(); if (received) received.free(); input.free(); cb.close(); }
  }));

  test("keeps a persistent callback across an asynchronous turn", async () => {
    const handle = open(LIB_PATH);
    const cb = persistentCallback((a, b) => a - b, { parameters: ["i32", "i32"], result: "i32" });
    try {
      call(handle, "store_callback", [cb], { parameters: ["pointer"], result: "void" });
      await Promise.resolve();
      assertEqual(call(handle, "invoke_stored_callback", [9, 4], { parameters: ["i32", "i32"], result: "i32" }), 5);
      call(handle, "clear_stored_callback", [], { result: "void" });
    } finally { cb.close(); close(handle); }
  });

  if (platform !== "windows") test("rejects saved callbacks invoked from foreign threads", () => withLibrary(handle => {
    let called = false;
    const cb = persistentCallback(() => { called = true; return 1; }, { parameters: ["i32", "i32"], result: "i32" });
    try {
      call(handle, "store_callback", [cb], { parameters: ["pointer"], result: "void" });
      assertThrows(() => call(handle, "invoke_stored_other_thread", [], { result: "i32" }), TypeError);
      assertEqual(called, false);
      call(handle, "clear_stored_callback", [], { result: "void" });
    } finally { cb.close(); }
  }));

  test("bounds the number of live persistent callbacks", () => {
    const callbacks = [];
    try {
      for (let i = 0; i < 256; i++) callbacks.push(persistentCallback(() => {}, {}));
      assertThrows(() => persistentCallback(() => {}, {}), RangeError);
    } finally { for (const cb of callbacks) cb.close(); }
    const next = persistentCallback(() => {}, {});
    next.close();
  });

  test("queues thread-safe callbacks until asynchronous dispatch", async () => {
    const handle = open(LIB_PATH);
    const seen = [];
    const cb = persistentCallback((value, wide) => { seen.push([value, wide]); }, {
      parameters: ["i32", "u64"], result: "void", threadsafe: true,
    });
    try {
      call(handle, "invoke_queued_callback", [cb, -7, 9007199254740993n], {
        parameters: ["pointer", "i32", "u64"], result: "void",
      });
      assertEqual(seen.length, 0);
      assertEqual(cb.pending, 1);
      await cb.dispatchNext();
      assertEqual(seen.length, 1);
      assertEqual(seen[0][0], -7);
      assertEqual(seen[0][1], 9007199254740993n);
      assertEqual(cb.pending, 0);
      assertEqual(cb.dropped, 0);
      const waiting = cb.dispatchNext();
      assertThrows(() => cb.dispatchNext(), TypeError);
      cb.close();
      let rejected = false;
      try { await waiting; } catch (error) { if (!(error instanceof TypeError)) throw error; rejected = true; }
      assertEqual(rejected, true);
    } finally { cb.close(); close(handle); }
  });

  if (platform !== "windows") test("dispatches callbacks from a native worker thread", async () => {
    const handle = open(LIB_PATH);
    const seen = [];
    const cb = persistentCallback((value, wide) => { seen.push([value, wide]); }, {
      parameters: ["i32", "u64"], result: "void", threadsafe: true,
    });
    let running = false;
    try {
      const waiting = cb.dispatchNext();
      assertEqual(call(handle, "start_async_callback", [cb, 1], { parameters: ["pointer", "u32"], result: "i32" }), 0);
      running = true;
      await waiting;
      assertEqual(seen.length, 1);
      assertEqual(seen[0][0], 0);
      assertEqual(seen[0][1], 9007199254740993n);
      assertEqual(call(handle, "join_async_callback", [], { result: "i32" }), 0);
      running = false;
    } finally {
      if (running) call(handle, "join_async_callback", [], { result: "i32" });
      cb.close(); close(handle);
    }
  });

  if (platform !== "windows") test("wakes a pending asynchronous dispatch from a delayed worker", async () => {
    const handle = open(LIB_PATH);
    let called = false;
    let timer;
    let running = false;
    const cb = persistentCallback(() => { called = true; }, {
      parameters: ["i32", "u64"], result: "void", threadsafe: true,
    });
    try {
      const waiting = cb.dispatchNext();
      assertEqual(call(handle, "start_delayed_async_callback", [cb], { parameters: ["pointer"], result: "i32" }), 0);
      running = true;
      const timeout = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("callback did not wake")), 1000); });
      await Promise.race([waiting, timeout]);
      clearTimeout(timer);
      assertEqual(called, true);
      assertEqual(call(handle, "join_async_callback", [], { result: "i32" }), 0);
      running = false;
    } finally {
      if (timer !== undefined) clearTimeout(timer);
      if (running) call(handle, "join_async_callback", [], { result: "i32" });
      cb.close(); close(handle);
    }
  });

  test("rejects asynchronous dispatch with the callback's exception", async () => {
    const handle = open(LIB_PATH);
    const expected = new Error("queued callback failed");
    let fail = true;
    const cb = persistentCallback(() => { if (fail) throw expected; }, {
      parameters: ["i32", "u64"], result: "void", threadsafe: true,
    });
    try {
      call(handle, "invoke_queued_callback", [cb, 1, 2n], { parameters: ["pointer", "i32", "u64"], result: "void" });
      try { await cb.dispatchNext(); throw new Error("missing callback exception"); }
      catch (error) { assertEqual(error, expected); }
      fail = false;
      call(handle, "invoke_queued_callback", [cb, 1, 2n], { parameters: ["pointer", "i32", "u64"], result: "void" });
      await cb.dispatchNext();
    } finally { cb.close(); close(handle); }
  });

  if (platform !== "windows") test("bounds the thread-safe callback queue", () => withLibrary(handle => {
    const cb = persistentCallback(() => {}, { parameters: ["i32", "u64"], result: "void", threadsafe: true });
    let running = false;
    try {
      assertEqual(call(handle, "start_async_callback", [cb, 1030], { parameters: ["pointer", "u32"], result: "i32" }), 0);
      running = true;
      assertEqual(call(handle, "join_async_callback", [], { result: "i32" }), 0);
      running = false;
      assertEqual(cb.pending, 1024);
      assertEqual(cb.dropped, 6);
    } finally {
      if (running) call(handle, "join_async_callback", [], { result: "i32" });
      cb.close();
    }
  }));

  test("validates thread-safe callback signatures", () => {
    assertThrows(() => persistentCallback(() => {}, { threadsafe: "false" }), TypeError);
    assertThrows(() => persistentCallback(() => {}, { autoDispatch: "true", threadsafe: true }), TypeError);
    assertThrows(() => persistentCallback(() => {}, { autoDispatch: true }), TypeError);
    assertThrows(() => persistentCallback(() => 1, { result: "i32", threadsafe: true }), TypeError);
    for (const type of ["pointer", "string", structType([["x", "i32"]])]) {
      assertThrows(() => persistentCallback(() => {}, { parameters: [type], result: "void", threadsafe: true }), TypeError);
    }
    const cb = persistentCallback(() => {}, {});
    try { assertThrows(() => cb.dispatchNext(), TypeError); } finally { cb.close(); }
  });

  test("automatically dispatches queued callbacks and reports exceptions", async () => {
    const handle = open(LIB_PATH);
    const expected = new Error("automatic callback failed");
    const previousReport = globalThis.reportError;
    const seen = [];
    let resolveDone;
    const done = new Promise(resolve => { resolveDone = resolve; });
    let reported;
    globalThis.reportError = error => { reported = error; };
    const cb = persistentCallback((value, wide) => {
      seen.push([value, wide]);
      if (value === 1) throw expected;
      resolveDone();
    }, { parameters: ["i32", "u64"], result: "void", threadsafe: true, autoDispatch: true });
    let timer;
    try {
      assertThrows(() => cb.dispatchNext(), TypeError);
      call(handle, "invoke_queued_callback", [cb, 1, 2n], { parameters: ["pointer", "i32", "u64"], result: "void" });
      call(handle, "invoke_queued_callback", [cb, 2, 3n], { parameters: ["pointer", "i32", "u64"], result: "void" });
      const timeout = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("automatic callback did not run")), 1000); });
      await Promise.race([done, timeout]);
      assertEqual(reported, expected);
      assertEqual(seen.length, 2);
      assertEqual(seen[0][0], 1);
      assertEqual(seen[1][1], 3n);
      assertEqual(cb.pending, 0);
    } finally {
      if (timer !== undefined) clearTimeout(timer);
      cb.close(); close(handle); globalThis.reportError = previousReport;
    }
  });

  if (platform !== "windows") test("automatically dispatches from a delayed native thread", async () => {
    const handle = open(LIB_PATH);
    let resolveDone;
    const done = new Promise(resolve => { resolveDone = resolve; });
    const cb = persistentCallback((value, wide) => resolveDone([value, wide]), {
      parameters: ["i32", "u64"], result: "void", threadsafe: true, autoDispatch: true,
    });
    let running = false;
    let timer;
    try {
      assertEqual(call(handle, "start_delayed_async_callback", [cb], { parameters: ["pointer"], result: "i32" }), 0);
      running = true;
      const timeout = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("automatic callback did not wake")), 1000); });
      const [value, wide] = await Promise.race([done, timeout]);
      assertEqual(value, 0);
      assertEqual(wide, 9007199254740993n);
      assertEqual(call(handle, "join_async_callback", [], { result: "i32" }), 0);
      running = false;
    } finally {
      if (timer !== undefined) clearTimeout(timer);
      if (running) call(handle, "join_async_callback", [], { result: "i32" });
      cb.close(); close(handle);
    }
  });

  test("closing automatic callbacks discards undelivered notifications", async () => {
    const handle = open(LIB_PATH);
    let seen = 0;
    const cb = persistentCallback(() => { seen++; }, {
      parameters: ["i32", "u64"], result: "void", threadsafe: true, autoDispatch: true,
    });
    try {
      call(handle, "invoke_queued_callback", [cb, 1, 2n], { parameters: ["pointer", "i32", "u64"], result: "void" });
      cb.close();
      await new Promise(resolve => setTimeout(resolve, 10));
      assertEqual(seen, 0);
      assertThrows(() => cb.dispatchNext(), TypeError);
    } finally { cb.close(); close(handle); }
  });

  test("protects buffers and managed memory during callbacks", () => withLibrary(handle => {
    const memory = alloc(1);
    memory.writeU8(0, 7);
    try {
      const cb = callback(() => { memory.free(); return 0; }, { parameters: ["i32", "i32"], result: "i32" });
      assertThrows(() => call(handle, "callback_with_memory", [cb, memory], { parameters: ["pointer", "pointer"], result: "i32" }), TypeError);
      assertEqual(memory.readU8(0), 7);
      assertThrows(() => call(handle, "callback_with_memory", [cb, new Uint8Array([7])], { parameters: ["pointer", "pointer"], result: "i32" }), TypeError);
      const nested = callback(() => {
        call(handle, "increment_bytes", [new Uint8Array([1]), 1], { parameters: ["pointer", "u32"], result: "void" });
      }, { parameters: [], result: "void" });
      assertThrows(() => call(handle, "invoke_void", [nested], { parameters: ["pointer"], result: "void" }), TypeError);
    } finally { memory.free(); }
  }));

  if (platform !== "windows") test("rejects callbacks invoked on another thread", () => withLibrary(handle => {
    let called = false;
    const cb = callback(() => { called = true; return 3; }, { parameters: ["i32", "i32"], result: "i32" });
    assertThrows(() => call(handle, "invoke_other_thread", [cb], { parameters: ["pointer"], result: "i32" }), TypeError);
    assertEqual(called, false);
  }));

  test("rejects invalid signatures, arguments and values", () => withLibrary(handle => {
    const add = { parameters: ["i32", "i32"], result: "i32" };
    assertThrows(() => call(handle, "add_ints", [1], add), TypeError);
    assertThrows(() => call(handle, "add_ints", [1, 2, 3], add), TypeError);
    assertThrows(() => call(handle, "add_ints", [1, 2], { parameters: ["void", "i32"], result: "i32" }), TypeError);
    assertThrows(() => call(handle, "add_ints", [1, 2], { parameters: ["unknown", "i32"], result: "i32" }), TypeError);
    assertThrows(() => call(handle, "add_ints", [1, 2], { parameters: ["i32", "i32"], result: "bad" }), TypeError);
    assertThrows(() => call(handle, "missing_ffi_symbol", [], { parameters: [], result: "void" }), TypeError);
    for (const [type, value] of [["i8", 128], ["u8", -1], ["u32", 4294967296], ["i64", 9223372036854775808n], ["u64", 18446744073709551616n], ["i32", 1.5], ["u64", 9007199254740992], ["f32", 1e300]]) {
      assertThrows(() => echo(handle, type, value), RangeError);
    }
    for (const [type, value] of [["i32", "1"], ["f64", "1"], ["bool", 1], ["string", 1], ["pointer", {}]]) {
      assertThrows(() => echo(handle, type, value), TypeError);
    }
    assertThrows(() => echo(handle, "string", "a\0b"), TypeError);
    const detached = new ArrayBuffer(4);
    detached.transfer();
    assertThrows(() => echo(handle, "pointer", detached), TypeError);
    const rab = new ArrayBuffer(4, { maxByteLength: 8 });
    const view = new Uint8Array(rab, 2, 2);
    rab.resize(1);
    assertThrows(() => echo(handle, "pointer", view), TypeError);
    if (typeof SharedArrayBuffer === "function") {
      assertThrows(() => echo(handle, "pointer", new Uint8Array(new SharedArrayBuffer(4))), TypeError);
    }
    if (typeof ArrayBuffer.prototype.transferToImmutable === "function") {
      const immutable = new ArrayBuffer(4).transferToImmutable();
      assertThrows(() => echo(handle, "pointer", immutable), TypeError);
      assertThrows(() => echo(handle, "pointer", new Uint8Array(immutable)), TypeError);
    }
  }));
});
