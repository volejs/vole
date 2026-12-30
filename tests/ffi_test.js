import { beforeAll, afterAll, describe, test } from "vole:test";
import { open, close, call, define } from "vole:ffi";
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
