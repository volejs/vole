use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use rquickjs::{
    Array, ArrayBuffer, BigInt, Class, Ctx, Exception, Function, Result, TypedArray, Value,
    class::Trace, qjs,
};

use super::integer;

#[derive(rquickjs::JsLifetime)]
struct BufferIntrinsics<'js> {
    view_info: Function<'js>,
}

pub(super) fn init(ctx: &Ctx<'_>) -> Result<()> {
    if ctx.userdata::<BufferIntrinsics>().is_none() {
        let view_info = ctx.eval(
            r#"(() => {
          const apply = Reflect.apply;
          const proto = Object.getPrototypeOf(Uint8Array.prototype);
          const offset = Object.getOwnPropertyDescriptor(proto, 'byteOffset').get;
          const length = Object.getOwnPropertyDescriptor(proto, 'byteLength').get;
          return view => [apply(offset, view, []), apply(length, view, [])];
        })()"#,
        )?;
        ctx.store_userdata(BufferIntrinsics { view_info })
            .map_err(|_| Exception::throw_type(ctx, "Could not initialize Pointer intrinsics"))?;
    }
    Ok(())
}

// A fixed alignment suitable for the scalar C types currently supported by
// vole:ffi. Over-aligned C types require a future explicit alignment API.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct AlignedBytes([u8; 16]);

pub(super) struct Allocation {
    storage: Storage,
    length: usize,
}

enum Storage {
    Owned(Box<[AlignedBytes]>),
    // The caller guarantees this address stays valid for the view's lifetime.
    Borrowed(usize),
}

impl Allocation {
    pub(super) fn len(&self) -> usize {
        self.length
    }

    fn as_ptr(&self) -> *const u8 {
        match &self.storage {
            Storage::Owned(bytes) => bytes.as_ptr().cast::<u8>(),
            Storage::Borrowed(address) => *address as *const u8,
        }
    }

    pub(super) fn as_mut_ptr(&mut self) -> *mut u8 {
        match &mut self.storage {
            Storage::Owned(bytes) => bytes.as_mut_ptr().cast::<u8>(),
            Storage::Borrowed(address) => *address as *mut u8,
        }
    }
}

pub(super) type AllocationOwner = Arc<Mutex<Option<Allocation>>>;

#[rquickjs::class]
#[derive(Trace, rquickjs::JsLifetime)]
pub(super) struct Pointer {
    #[qjs(skip_trace)]
    pub(super) owner: AllocationOwner,
}

#[rquickjs::class]
#[derive(Trace, rquickjs::JsLifetime)]
pub(super) struct UnsafePointer {
    #[qjs(skip_trace)]
    pub(super) owner: AllocationOwner,
}

fn lock<'a>(
    ctx: &Ctx<'_>,
    owner: &'a AllocationOwner,
) -> Result<MutexGuard<'a, Option<Allocation>>> {
    match owner.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::WouldBlock) => Err(Exception::throw_type(ctx, "Pointer is in use")),
        Err(TryLockError::Poisoned(_)) => {
            Err(Exception::throw_type(ctx, "Pointer state is unavailable"))
        }
    }
}

pub(super) fn try_lock<'a>(
    ctx: &Ctx<'_>,
    owner: &'a AllocationOwner,
) -> Result<MutexGuard<'a, Option<Allocation>>> {
    lock(ctx, owner)
}

fn index<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<usize> {
    const MAX_SAFE_INTEGER: i128 = 9_007_199_254_740_991;
    Ok(integer(ctx, value, 0, (isize::MAX as i128).min(MAX_SAFE_INTEGER))? as usize)
}

pub(super) fn alloc<'js>(ctx: Ctx<'js>, size: Value<'js>) -> Result<Class<'js, Pointer>> {
    init(&ctx)?;
    let length = index(&ctx, &size)?;
    let blocks = length
        .max(1)
        .checked_add(15)
        .ok_or_else(|| Exception::throw_range(&ctx, "Pointer allocation size is too large"))?
        / 16;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(blocks)
        .map_err(|_| Exception::throw_range(&ctx, "Pointer allocation failed"))?;
    bytes.resize(blocks, AlignedBytes([0; 16]));
    Class::instance(
        ctx,
        Pointer {
            owner: Arc::new(Mutex::new(Some(Allocation {
                storage: Storage::Owned(bytes.into_boxed_slice()),
                length,
            }))),
        },
    )
}

// The source must contain valid initialized fields for the provided C layout.
pub(super) unsafe fn from_struct<'js>(
    ctx: &Ctx<'js>,
    spec: &super::structure::StructSpec,
    source: *const u8,
) -> Result<Value<'js>> {
    let pointer = alloc(ctx.clone(), Value::new_float(ctx.clone(), spec.size as f64))?;
    let owner = pointer.try_borrow()?.owner.clone();
    {
        let mut guard = lock(ctx, &owner)?;
        let allocation = guard.as_mut().expect("new pointer is allocated");
        // The newly allocated destination is distinct and initially zeroed.
        unsafe { spec.copy_fields(source, allocation.as_mut_ptr()) };
    }
    Ok(pointer.into_value())
}

pub(super) fn unsafe_view<'js>(
    ctx: Ctx<'js>,
    address: Value<'js>,
    size: Value<'js>,
) -> Result<Class<'js, UnsafePointer>> {
    init(&ctx)?;
    if !address.is_big_int() {
        return Err(Exception::throw_type(
            &ctx,
            "Unsafe pointer address must be a BigInt",
        ));
    }
    let address = integer(&ctx, &address, 1, usize::MAX as i128)? as usize;
    let length = index(&ctx, &size)?;
    address.checked_add(length).ok_or_else(|| {
        Exception::throw_range(&ctx, "Unsafe pointer range overflows the address space")
    })?;
    Class::instance(
        ctx,
        UnsafePointer {
            owner: Arc::new(Mutex::new(Some(Allocation {
                storage: Storage::Borrowed(address),
                length,
            }))),
        },
    )
}

macro_rules! memory_methods {
    ($kind:ident, $release:ident) => {
        impl $kind {
            fn read<'js, const N: usize>(
                &self,
                ctx: &Ctx<'js>,
                offset: &Value<'js>,
            ) -> Result<[u8; N]> {
                let offset = index(ctx, offset)?;
                let guard = lock(ctx, &self.owner)?;
                let block = guard
                    .as_ref()
                    .ok_or_else(|| Exception::throw_type(ctx, "Pointer is closed or freed"))?;
                let end = offset.checked_add(N).ok_or_else(|| {
                    Exception::throw_range(ctx, "Pointer access is out of bounds")
                })?;
                if end > block.length {
                    return Err(Exception::throw_range(
                        ctx,
                        "Pointer access is out of bounds",
                    ));
                }
                let mut bytes = [0; N];
                // Safety: the range is in bounds and the view is locked. For
                // borrowed storage, the caller guarantees valid initialized
                // memory with no concurrent access.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        block.as_ptr().add(offset),
                        bytes.as_mut_ptr(),
                        N,
                    );
                }
                Ok(bytes)
            }

            fn write<'js>(&self, ctx: &Ctx<'js>, offset: &Value<'js>, bytes: &[u8]) -> Result<()> {
                let offset = index(ctx, offset)?;
                let mut guard = lock(ctx, &self.owner)?;
                let block = guard
                    .as_mut()
                    .ok_or_else(|| Exception::throw_type(ctx, "Pointer is closed or freed"))?;
                let end = offset.checked_add(bytes.len()).ok_or_else(|| {
                    Exception::throw_range(ctx, "Pointer access is out of bounds")
                })?;
                if end > block.length {
                    return Err(Exception::throw_range(
                        ctx,
                        "Pointer access is out of bounds",
                    ));
                }
                if bytes.is_empty() {
                    return Ok(());
                }
                // Safety: source is independent and the range is locked and in
                // bounds. Borrowed storage must be writable and not concurrently
                // accessed, as required by unsafeView's contract.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        bytes.as_ptr(),
                        block.as_mut_ptr().add(offset),
                        bytes.len(),
                    );
                }
                Ok(())
            }
        }

        #[rquickjs::methods(rename_all = "camelCase")]
        impl<'js> $kind {
            #[qjs(get)]
            fn byte_length(&self, ctx: Ctx<'js>) -> Result<usize> {
                let guard = lock(&ctx, &self.owner)?;
                Ok(guard
                    .as_ref()
                    .ok_or_else(|| Exception::throw_type(&ctx, "Pointer is closed or freed"))?
                    .length)
            }

            fn $release(&self, ctx: Ctx<'js>) -> Result<()> {
                lock(&ctx, &self.owner)?.take();
                Ok(())
            }

            fn read_u8(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<u8> {
                Ok(u8::from_ne_bytes(self.read(&ctx, &offset)?))
            }
            fn read_i8(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<i8> {
                Ok(i8::from_ne_bytes(self.read(&ctx, &offset)?))
            }
            fn read_u16(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<u16> {
                Ok(u16::from_ne_bytes(self.read(&ctx, &offset)?))
            }
            fn read_i16(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<i16> {
                Ok(i16::from_ne_bytes(self.read(&ctx, &offset)?))
            }
            fn read_u32(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<f64> {
                Ok(u32::from_ne_bytes(self.read(&ctx, &offset)?) as f64)
            }
            fn read_i32(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<i32> {
                Ok(i32::from_ne_bytes(self.read(&ctx, &offset)?))
            }
            fn read_u64(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<BigInt<'js>> {
                BigInt::from_u64(ctx.clone(), u64::from_ne_bytes(self.read(&ctx, &offset)?))
            }
            fn read_i64(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<BigInt<'js>> {
                BigInt::from_i64(ctx.clone(), i64::from_ne_bytes(self.read(&ctx, &offset)?))
            }
            fn read_f32(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<f64> {
                Ok(f32::from_ne_bytes(self.read(&ctx, &offset)?) as f64)
            }
            fn read_f64(&self, ctx: Ctx<'js>, offset: Value<'js>) -> Result<f64> {
                Ok(f64::from_ne_bytes(self.read(&ctx, &offset)?))
            }

            fn write_u8(&self, ctx: Ctx<'js>, offset: Value<'js>, value: Value<'js>) -> Result<()> {
                self.write(
                    &ctx,
                    &offset,
                    &(integer(&ctx, &value, 0, u8::MAX as i128)? as u8).to_ne_bytes(),
                )
            }
            fn write_i8(&self, ctx: Ctx<'js>, offset: Value<'js>, value: Value<'js>) -> Result<()> {
                self.write(
                    &ctx,
                    &offset,
                    &(integer(&ctx, &value, i8::MIN as i128, i8::MAX as i128)? as i8).to_ne_bytes(),
                )
            }
            fn write_u16(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                self.write(
                    &ctx,
                    &offset,
                    &(integer(&ctx, &value, 0, u16::MAX as i128)? as u16).to_ne_bytes(),
                )
            }
            fn write_i16(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                self.write(
                    &ctx,
                    &offset,
                    &(integer(&ctx, &value, i16::MIN as i128, i16::MAX as i128)? as i16)
                        .to_ne_bytes(),
                )
            }
            fn write_u32(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                self.write(
                    &ctx,
                    &offset,
                    &(integer(&ctx, &value, 0, u32::MAX as i128)? as u32).to_ne_bytes(),
                )
            }
            fn write_i32(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                self.write(
                    &ctx,
                    &offset,
                    &(integer(&ctx, &value, i32::MIN as i128, i32::MAX as i128)? as i32)
                        .to_ne_bytes(),
                )
            }
            fn write_u64(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                self.write(
                    &ctx,
                    &offset,
                    &(integer(&ctx, &value, 0, u64::MAX as i128)? as u64).to_ne_bytes(),
                )
            }
            fn write_i64(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                self.write(
                    &ctx,
                    &offset,
                    &(integer(&ctx, &value, i64::MIN as i128, i64::MAX as i128)? as i64)
                        .to_ne_bytes(),
                )
            }
            fn write_f32(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                let n = value
                    .as_number()
                    .ok_or_else(|| Exception::throw_type(&ctx, "Pointer float must be a number"))?;
                if n.is_finite() && n.abs() > f32::MAX as f64 {
                    return Err(Exception::throw_range(&ctx, "Pointer f32 is out of range"));
                }
                self.write(&ctx, &offset, &(n as f32).to_ne_bytes())
            }
            fn write_f64(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                let n = value
                    .as_number()
                    .ok_or_else(|| Exception::throw_type(&ctx, "Pointer float must be a number"))?;
                self.write(&ctx, &offset, &n.to_ne_bytes())
            }

            fn read_bytes(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                length: Value<'js>,
            ) -> Result<TypedArray<'js, u8>> {
                let offset = index(&ctx, &offset)?;
                let length = index(&ctx, &length)?;
                let bytes = {
                    let guard = lock(&ctx, &self.owner)?;
                    let block = guard
                        .as_ref()
                        .ok_or_else(|| Exception::throw_type(&ctx, "Pointer is closed or freed"))?;
                    let end = offset.checked_add(length).ok_or_else(|| {
                        Exception::throw_range(&ctx, "Pointer access is out of bounds")
                    })?;
                    if end > block.length {
                        return Err(Exception::throw_range(
                            &ctx,
                            "Pointer access is out of bounds",
                        ));
                    }
                    if length == 0 {
                        Vec::new()
                    } else {
                        // For foreign views the caller guarantees valid, initialized
                        // memory with no concurrent access.
                        unsafe { std::slice::from_raw_parts(block.as_ptr().add(offset), length) }
                            .to_vec()
                    }
                };
                TypedArray::new_copy(ctx, bytes)
            }

            fn write_bytes(
                &self,
                ctx: Ctx<'js>,
                offset: Value<'js>,
                value: Value<'js>,
            ) -> Result<()> {
                let buffer = if unsafe { qjs::JS_IsArrayBuffer(value.as_raw()) } {
                    ArrayBuffer::from_value(value).ok_or_else(|| {
                        let _ = ctx.catch();
                        Exception::throw_type(&ctx, "Source buffer is detached")
                    })?
                } else {
                    let view = TypedArray::<u8>::from_value(value).map_err(|_| {
                        Exception::throw_type(&ctx, "Expected an ArrayBuffer or Uint8Array")
                    })?;
                    let backing = view.arraybuffer().map_err(|_| {
                        let _ = ctx.catch();
                        Exception::throw_type(&ctx, "Source view is detached or out of bounds")
                    })?;
                    if !unsafe { qjs::JS_IsArrayBuffer(backing.as_value().as_raw()) } {
                        return Err(Exception::throw_type(
                            &ctx,
                            "SharedArrayBuffer is not supported",
                        ));
                    }
                    let view_info = ctx
                        .userdata::<BufferIntrinsics>()
                        .ok_or_else(|| {
                            Exception::throw_type(&ctx, "Pointer intrinsics are unavailable")
                        })?
                        .view_info
                        .clone();
                    let info: Array = view_info.call((view,))?;
                    let start: usize = info.get(0)?;
                    let length: usize = info.get(1)?;
                    // The native backing pointer is used only after all JS calls complete.
                    // JS_GetTypedArrayBuffer's stored length can be stale for resizable buffers,
                    // so use the captured intrinsic getters for the current view bounds.
                    let raw = backing.as_raw().ok_or_else(|| {
                        let _ = ctx.catch();
                        Exception::throw_type(&ctx, "Source buffer is detached")
                    })?;
                    let end = start.checked_add(length).ok_or_else(|| {
                        Exception::throw_range(&ctx, "Source view is out of bounds")
                    })?;
                    if end > raw.len() {
                        return Err(Exception::throw_type(&ctx, "Source view is out of bounds"));
                    }
                    // Safety: backing is rooted, the current bounds were checked, and JS
                    // does not run before these bytes have been copied.
                    let bytes = unsafe {
                        std::slice::from_raw_parts(raw.cast::<u8>().as_ptr().add(start), length)
                    }
                    .to_vec();
                    return self.write(&ctx, &offset, &bytes);
                };
                let bytes = unsafe { buffer.as_bytes() }
                    .ok_or_else(|| {
                        let _ = ctx.catch();
                        Exception::throw_type(&ctx, "Source buffer is detached")
                    })?
                    .to_vec();
                self.write(&ctx, &offset, &bytes)
            }
        }
    };
}

memory_methods!(Pointer, free);
memory_methods!(UnsafePointer, close);

#[cfg(test)]
mod tests {
    use super::*;
    use rquickjs::{Context, Runtime};

    #[test]
    fn pointer_allocation_is_released_when_js_owner_is_collected() {
        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        let weak = context.with(|ctx| {
            let pointer = alloc(ctx.clone(), Value::new_int(ctx, 17)).unwrap();
            let owner = pointer.borrow().owner.clone();
            let weak = Arc::downgrade(&owner);
            {
                let mut guard = owner.lock().unwrap();
                let block = guard.as_mut().unwrap();
                assert_eq!((block.as_mut_ptr() as usize) % 16, 0);
            }
            weak
        });
        runtime.run_gc();
        assert!(
            weak.upgrade().is_none(),
            "unreachable pointer retained its allocation"
        );
    }

    #[test]
    fn a_busy_allocation_rejects_free_instead_of_deadlocking() {
        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            let pointer = alloc(ctx.clone(), Value::new_int(ctx.clone(), 4)).unwrap();
            let owner = pointer.borrow().owner.clone();
            let guard = owner.lock().unwrap();
            assert!(pointer.borrow().free(ctx.clone()).is_err());
            let _ = ctx.catch();
            assert!(guard.is_some());
            drop(guard);
            pointer.borrow().free(ctx).unwrap();
            assert!(owner.lock().unwrap().is_none());
        });
    }
}
