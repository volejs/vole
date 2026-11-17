import { test } from "vole:test";

test("getRandomValues accepts Uint8ClampedArray and preserves its view", () => {
  const backing = new Uint8Array(48).fill(123);
  const view = new Uint8ClampedArray(backing.buffer, 8, 32);
  if (crypto.getRandomValues(view) !== view) throw new Error("expected the original view");
  if (backing.slice(0, 8).some(value => value !== 123) ||
      backing.slice(40).some(value => value !== 123)) {
    throw new Error("random fill modified bytes outside the view");
  }
});

test("getRandomValues respects offsets for every integer element width", () => {
  for (const Type of [Uint8Array, Int8Array, Uint16Array, Int16Array,
    Uint32Array, Int32Array, BigUint64Array, BigInt64Array]) {
    const backing = new Uint8Array(48).fill(123);
    const view = new Type(backing.buffer, 8, 32 / Type.BYTES_PER_ELEMENT);
    if (crypto.getRandomValues(view) !== view) throw new Error(`wrong view: ${Type.name}`);
    if (backing.slice(0, 8).some(value => value !== 123) ||
        backing.slice(40).some(value => value !== 123)) {
      throw new Error(`out-of-bounds random fill: ${Type.name}`);
    }
  }
});
