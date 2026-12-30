#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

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
