import { beforeAll, afterAll, describe, test } from "vole:test";
import { alloc, unsafeView, open, close, call, define } from "vole:ffi";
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
        : `cc -shared -fPIC -o "${LIB_PATH}" "${src}"`];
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
