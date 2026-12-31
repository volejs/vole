import { __ffi_open, __ffi_close, __ffi_call, __ffi_alloc, __ffi_unsafe_view, __ffi_struct_type, __ffi_callback, __ffi_persistent_callback } from "vole:raw:ffi";

const handles = new Map();

export function alloc(size) {
  return __ffi_alloc(size);
}

export function unsafeView(address, size) {
  return __ffi_unsafe_view(address, size);
}

export function structType(fields) {
  return __ffi_struct_type(fields);
}

export function callback(fn, options) {
  return __ffi_callback(fn, (options && options.parameters) || [], (options && options.result) || "void");
}

export function persistentCallback(fn, options) {
  const threadsafe = options == null ? undefined : options.threadsafe;
  const autoDispatch = options == null ? undefined : options.autoDispatch;
  if (threadsafe !== undefined && typeof threadsafe !== "boolean") throw new TypeError("threadsafe must be a boolean");
  if (autoDispatch !== undefined && typeof autoDispatch !== "boolean") throw new TypeError("autoDispatch must be a boolean");
  if (autoDispatch && !threadsafe) throw new TypeError("autoDispatch requires threadsafe: true");
  return __ffi_persistent_callback(fn, (options && options.parameters) || [], (options && options.result) || "void", threadsafe === true, autoDispatch === true);
}

export function open(path) {
  const handle = __ffi_open(path);
  const id = BigInt(handle);
  handles.set(id, true);
  return id;
}

export function close(handle) {
  if (!handles.has(handle)) throw new Error("Invalid FFI library handle");
  handles.delete(handle);
  return __ffi_close(Number(handle));
}

export function call(handle, symbol, args, options) {
  if (!handles.has(handle)) throw new Error("Invalid FFI library handle");
  const parameters = (options && options.parameters) || [];
  const result = (options && options.result) || "void";
  return __ffi_call(Number(handle), symbol, parameters, result, args || []);
}

export function define(handle, symbol, options) {
  if (!handles.has(handle)) throw new Error("Invalid FFI library handle");
  const parameters = (options && options.parameters) || [];
  const result = (options && options.result) || "void";
  return function (...args) {
    return __ffi_call(Number(handle), symbol, parameters, result, args);
  };
}

export default { alloc, unsafeView, structType, callback, persistentCallback, open, close, call, define };
