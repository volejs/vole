#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#if !defined(_WIN32)
#include <pthread.h>
#include <time.h>
#endif

#if defined(_WIN32)
#define FFI_EXPORT __declspec(dllexport)
#else
#define FFI_EXPORT
#endif

FFI_EXPORT int32_t add_ints(int32_t a, int32_t b) { return a + b; }

FFI_EXPORT double add_doubles(double a, double b) { return a + b; }

FFI_EXPORT int32_t strlen_c(const char *s) { return (int32_t)strlen(s); }

FFI_EXPORT const char *greet(const char *name) {
  static char buf[256];
  snprintf(buf, sizeof(buf), "Hello, %s!", name);
  return buf;
}

FFI_EXPORT int8_t echo_i8(int8_t value) { return value; }
FFI_EXPORT int16_t echo_i16(int16_t value) { return value; }
FFI_EXPORT int32_t echo_i32(int32_t value) { return value; }
FFI_EXPORT int64_t echo_i64(int64_t value) { return value; }
FFI_EXPORT uint8_t echo_u8(uint8_t value) { return value; }
FFI_EXPORT uint16_t echo_u16(uint16_t value) { return value; }
FFI_EXPORT uint32_t echo_u32(uint32_t value) { return value; }
FFI_EXPORT uint64_t echo_u64(uint64_t value) { return value; }
FFI_EXPORT intptr_t echo_isize(intptr_t value) { return value; }
FFI_EXPORT uintptr_t echo_usize(uintptr_t value) { return value; }
FFI_EXPORT float echo_f32(float value) { return value; }
FFI_EXPORT double echo_f64(double value) { return value; }
FFI_EXPORT double mixed_values(int8_t a, double b, uint16_t c, float d) {
  return (double)a + b + (double)c + (double)d;
}
FFI_EXPORT uint64_t constant_u64(void) { return UINT64_C(18446744073709551615); }
FFI_EXPORT void no_op(void) {}
FFI_EXPORT uint8_t invert_bool(uint8_t value) { return !value; }
FFI_EXPORT const char *echo_string(const char *value) { return value; }
FFI_EXPORT void *echo_pointer(void *value) { return value; }
FFI_EXPORT uint8_t is_null_pointer(void *value) { return value == NULL; }
FFI_EXPORT uint8_t is_aligned_16(void *value) { return ((uintptr_t)value % 16) == 0; }
FFI_EXPORT void *allocate_test_memory(uint32_t size) { return calloc(size ? size : 1, 1); }
FFI_EXPORT void release_test_memory(void *value) { free(value); }
FFI_EXPORT void increment_bytes(uint8_t *data, uint32_t length) {
  for (uint32_t i = 0; i < length; ++i) ++data[i];
}
FFI_EXPORT void alias_bytes(uint8_t *first, uint8_t *second) {
  first[1] = 40;
  second[0] += 2;
}

typedef struct { int32_t x; int32_t y; } FfiPoint;
typedef struct { uint8_t value; } FfiTiny;
typedef struct { uint16_t code; uint8_t flag; } FfiInner;
typedef struct { uint8_t tag; FfiInner inner; double value; uint64_t stamp; } FfiOuter;
typedef struct { char byte; FfiOuter value; } FfiAlignedOuter;
FFI_EXPORT uint32_t outer_size(void) { return (uint32_t)sizeof(FfiOuter); }
FFI_EXPORT uint32_t outer_alignment(void) { return (uint32_t)offsetof(FfiAlignedOuter, value); }
FFI_EXPORT uint32_t outer_inner_offset(void) { return (uint32_t)offsetof(FfiOuter, inner); }
FFI_EXPORT uint32_t outer_value_offset(void) { return (uint32_t)offsetof(FfiOuter, value); }
FFI_EXPORT FfiPoint make_point(int32_t x, int32_t y) { FfiPoint p = {x, y}; return p; }
FFI_EXPORT FfiPoint shift_point(FfiPoint p, int32_t dx) { p.x += dx; return p; }
FFI_EXPORT FfiTiny echo_tiny(FfiTiny value) { value.value += 1; return value; }
FFI_EXPORT FfiOuter make_outer(uint8_t tag, uint16_t code, uint8_t flag, double value) {
  FfiOuter result = {tag, {code, flag}, value, UINT64_C(1234567890123)}; return result;
}
FFI_EXPORT FfiOuter update_outer(FfiOuter value) {
  value.tag += 1; value.inner.code += 2; value.inner.flag += 3; value.value *= 2; value.stamp += 5; return value;
}

FFI_EXPORT int32_t invoke_i32(int32_t (*fn)(int32_t, int32_t), int32_t a, int32_t b) { return fn(a, b); }
FFI_EXPORT int8_t invoke_i8(int8_t (*fn)(int8_t), int8_t value) { return fn(value); }
FFI_EXPORT uint8_t invoke_u8(uint8_t (*fn)(uint8_t), uint8_t value) { return fn(value); }
FFI_EXPORT uint64_t invoke_u64(uint64_t (*fn)(uint64_t), uint64_t value) { return fn(value); }
FFI_EXPORT float invoke_float(float (*fn)(float), float value) { return fn(value); }
FFI_EXPORT double invoke_double(double (*fn)(double), double value) { return fn(value); }
FFI_EXPORT void *invoke_pointer(void *(*fn)(void *), void *value) { return fn(value); }
FFI_EXPORT void invoke_void(void (*fn)(void)) { fn(); }
FFI_EXPORT void invoke_queued_callback(void (*fn)(int32_t, uint64_t), int32_t value, uint64_t wide) { fn(value, wide); }
FFI_EXPORT int32_t invoke_twice(int32_t (*fn)(int32_t, int32_t)) { return fn(1, 2) + fn(3, 4); }
FFI_EXPORT int32_t callback_with_memory(int32_t (*fn)(int32_t, int32_t), uint8_t *memory) { return fn(memory[0], 2); }
static int32_t (*stored_callback)(int32_t, int32_t) = NULL;
FFI_EXPORT void store_callback(int32_t (*fn)(int32_t, int32_t)) { stored_callback = fn; }
FFI_EXPORT int32_t invoke_stored_callback(int32_t a, int32_t b) { return stored_callback ? stored_callback(a, b) : -1; }
FFI_EXPORT void clear_stored_callback(void) { stored_callback = NULL; }
FFI_EXPORT int32_t register_then_invoke(int32_t (*register_fn)(int32_t, int32_t)) {
  register_fn(1, 2);
  return stored_callback ? stored_callback(3, 4) : -1;
}
FFI_EXPORT int32_t invoke_two_callbacks(int32_t (*first)(int32_t, int32_t), int32_t (*second)(int32_t, int32_t)) {
  int32_t a = first(1, 2); int32_t b = second(3, 4); return a + b;
}
static const char *(*stored_string_callback)(const char *) = NULL;
FFI_EXPORT void store_string_callback(const char *(*fn)(const char *)) { stored_string_callback = fn; }
FFI_EXPORT int32_t verify_stored_strings(void) {
  const char *first = stored_string_callback("first");
  const char *second = stored_string_callback("second");
  return first && second && !strcmp(first, "first!") && !strcmp(second, "second!");
}
FFI_EXPORT void clear_stored_string_callback(void) { stored_string_callback = NULL; }
FFI_EXPORT FfiPoint invoke_point(FfiPoint (*fn)(FfiPoint), FfiPoint value) { return fn(value); }
FFI_EXPORT FfiOuter invoke_outer(FfiOuter (*fn)(FfiOuter), FfiOuter value) { return fn(value); }
static FfiOuter (*stored_outer_callback)(FfiOuter) = NULL;
FFI_EXPORT void store_outer_callback(FfiOuter (*fn)(FfiOuter)) { stored_outer_callback = fn; }
FFI_EXPORT FfiOuter invoke_stored_outer(FfiOuter value) { return stored_outer_callback(value); }
FFI_EXPORT void clear_stored_outer_callback(void) { stored_outer_callback = NULL; }
FFI_EXPORT FfiTiny invoke_tiny(FfiTiny (*fn)(FfiTiny), FfiTiny value) { return fn(value); }
static int32_t tiny_callback_result = -1;
FFI_EXPORT void observe_tiny_callback(FfiTiny (*fn)(FfiTiny)) { FfiTiny value = {7}; tiny_callback_result = fn(value).value; }
FFI_EXPORT int32_t get_tiny_callback_result(void) { return tiny_callback_result; }
FFI_EXPORT const char *invoke_string(const char *(*fn)(const char *), const char *value) { return fn(value); }
FFI_EXPORT int32_t verify_callback_strings(const char *(*fn)(const char *)) {
  const char *first = fn("first");
  const char *second = fn("second");
  return first && second && !strcmp(first, "first!") && !strcmp(second, "second!");
}
#if !defined(_WIN32)
typedef struct { int32_t (*fn)(int32_t, int32_t); int32_t result; } FfiThreadArgs;
static void *invoke_on_thread(void *data) { FfiThreadArgs *args = (FfiThreadArgs *)data; args->result = args->fn(1, 2); return NULL; }
FFI_EXPORT int32_t invoke_other_thread(int32_t (*fn)(int32_t, int32_t)) {
  pthread_t thread;
  FfiThreadArgs args = {fn, -1};
  if (pthread_create(&thread, NULL, invoke_on_thread, &args)) return -1;
  pthread_join(thread, NULL);
  return args.result;
}
FFI_EXPORT int32_t invoke_stored_other_thread(void) { return stored_callback ? invoke_other_thread(stored_callback) : -1; }
typedef struct { void (*fn)(int32_t, uint64_t); uint32_t count; int delayed; } FfiAsyncArgs;
static pthread_t async_thread;
static FfiAsyncArgs async_args;
static int async_running = 0;
static void *invoke_async_worker(void *data) {
  FfiAsyncArgs *args = (FfiAsyncArgs *)data;
  if (args->delayed) { struct timespec delay = {0, 20000000}; nanosleep(&delay, NULL); }
  for (uint32_t i = 0; i < args->count; ++i) args->fn((int32_t)i, UINT64_C(9007199254740993) + i);
  return NULL;
}
FFI_EXPORT int32_t start_async_callback(void (*fn)(int32_t, uint64_t), uint32_t count) {
  if (async_running) return -1;
  async_args.fn = fn; async_args.count = count; async_args.delayed = 0;
  if (pthread_create(&async_thread, NULL, invoke_async_worker, &async_args)) return -1;
  async_running = 1;
  return 0;
}
FFI_EXPORT int32_t start_delayed_async_callback(void (*fn)(int32_t, uint64_t)) {
  if (async_running) return -1;
  async_args.fn = fn; async_args.count = 1; async_args.delayed = 1;
  if (pthread_create(&async_thread, NULL, invoke_async_worker, &async_args)) return -1;
  async_running = 1;
  return 0;
}
FFI_EXPORT int32_t join_async_callback(void) {
  if (!async_running) return -1;
  if (pthread_join(async_thread, NULL)) return -1;
  async_running = 0;
  return 0;
}
#endif

/* Exercises signatures with more than 64 arguments. */
FFI_EXPORT int32_t sum_65(
  int32_t value0, int32_t value1, int32_t value2, int32_t value3, int32_t value4,
  int32_t value5, int32_t value6, int32_t value7, int32_t value8, int32_t value9,
  int32_t value10, int32_t value11, int32_t value12, int32_t value13, int32_t value14,
  int32_t value15, int32_t value16, int32_t value17, int32_t value18, int32_t value19,
  int32_t value20, int32_t value21, int32_t value22, int32_t value23, int32_t value24,
  int32_t value25, int32_t value26, int32_t value27, int32_t value28, int32_t value29,
  int32_t value30, int32_t value31, int32_t value32, int32_t value33, int32_t value34,
  int32_t value35, int32_t value36, int32_t value37, int32_t value38, int32_t value39,
  int32_t value40, int32_t value41, int32_t value42, int32_t value43, int32_t value44,
  int32_t value45, int32_t value46, int32_t value47, int32_t value48, int32_t value49,
  int32_t value50, int32_t value51, int32_t value52, int32_t value53, int32_t value54,
  int32_t value55, int32_t value56, int32_t value57, int32_t value58, int32_t value59,
  int32_t value60, int32_t value61, int32_t value62, int32_t value63, int32_t value64) {
  return value0 + value64;
}
