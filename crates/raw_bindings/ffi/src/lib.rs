use libffi::middle::{Arg, Cif, CodePtr, Type as FfiType};
use libloading::Library;
use rquickjs::{
    ArrayBuffer, BigInt, Class, Coerced, Ctx, Exception, FromJs, Function, Result, Value,
    module::{Declarations, Exports, ModuleDef},
    qjs,
};

mod callback;
mod callback_queue;
mod memory;
mod structure;
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
    ptr,
    sync::{Arc, Mutex},
};

static LIBRARIES: Mutex<Option<HashMap<u64, Arc<Library>>>> = Mutex::new(None);
static NEXT_HANDLE: Mutex<u64> = Mutex::new(1);

fn get_libraries() -> std::sync::MutexGuard<'static, Option<HashMap<u64, Arc<Library>>>> {
    let mut guard = LIBRARIES.lock().unwrap();
    if guard.is_none() {
        *guard = Some(HashMap::new());
    }
    guard
}

fn next_handle() -> u64 {
    let mut next = NEXT_HANDLE.lock().unwrap();
    let handle = *next;
    *next += 1;
    handle
}

#[derive(Clone)]
enum NativeType {
    Void,
    Bool,
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Usize,
    Isize,
    Pointer,
    String,
    Struct(Arc<structure::StructSpec>),
}

impl NativeType {
    fn parse<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<Self> {
        if let Ok(ty) = Class::<structure::StructType>::from_value(value) {
            return Ok(Self::Struct(ty.try_borrow()?.spec.clone()));
        }
        let name = value
            .as_string()
            .ok_or_else(|| Exception::throw_type(ctx, "FFI type must be a string or StructType"))?
            .to_string()?;
        Ok(match name.as_str() {
            "void" => Self::Void,
            "bool" => Self::Bool,
            "i8" => Self::I8,
            "i16" => Self::I16,
            "i32" => Self::I32,
            "i64" => Self::I64,
            "u8" => Self::U8,
            "u16" => Self::U16,
            "u32" => Self::U32,
            "u64" => Self::U64,
            "f32" => Self::F32,
            "f64" => Self::F64,
            "usize" => Self::Usize,
            "isize" => Self::Isize,
            "pointer" => Self::Pointer,
            "string" | "cstring" => Self::String,
            _ => {
                return Err(Exception::throw_type(
                    ctx,
                    &format!("Unknown FFI type: {name}"),
                ));
            }
        })
    }

    fn ffi_type(&self) -> FfiType {
        match self {
            Self::Void => FfiType::void(),
            Self::Bool | Self::U8 => FfiType::u8(),
            Self::I8 => FfiType::i8(),
            Self::I16 => FfiType::i16(),
            Self::I32 => FfiType::i32(),
            Self::I64 => FfiType::i64(),
            Self::U16 => FfiType::u16(),
            Self::U32 => FfiType::u32(),
            Self::U64 => FfiType::u64(),
            Self::F32 => FfiType::f32(),
            Self::F64 => FfiType::f64(),
            Self::Usize => FfiType::usize(),
            Self::Isize => FfiType::isize(),
            Self::Pointer | Self::String => FfiType::pointer(),
            Self::Struct(spec) => spec.ffi_type(),
        }
    }
}

// Values remain in this vector until the native function and result conversion
// finish. Each field has the alignment required by its declared C type.
enum Argument<'js> {
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    F32(f32),
    F64(f64),
    Usize(usize),
    Isize(isize),
    Pointer(*mut c_void),
    MemoryView {
        ptr: *mut c_void,
        owner: memory::AllocationOwner,
    },
    Callback {
        ptr: *mut c_void,
        callback: Class<'js, callback::Callback<'js>>,
    },
    Struct {
        owner: memory::AllocationOwner,
        bytes: structure::StructBytes,
    },
    String {
        ptr: *const c_char,
        _value: CString,
    },
    Buffer {
        ptr: *mut c_void,
        value: Value<'js>,
        buffer: Option<ArrayBuffer<'js>>,
    },
}

impl Argument<'_> {
    fn as_ffi_arg(&self) -> Arg<'_> {
        match self {
            Self::I8(v) => Arg::new(v),
            Self::I16(v) => Arg::new(v),
            Self::I32(v) => Arg::new(v),
            Self::I64(v) => Arg::new(v),
            Self::U8(v) => Arg::new(v),
            Self::U16(v) => Arg::new(v),
            Self::U32(v) => Arg::new(v),
            Self::U64(v) => Arg::new(v),
            Self::F32(v) => Arg::new(v),
            Self::F64(v) => Arg::new(v),
            Self::Usize(v) => Arg::new(v),
            Self::Isize(v) => Arg::new(v),
            Self::Pointer(v) => Arg::new(v),
            Self::MemoryView { ptr, .. } => Arg::new(ptr),
            Self::Callback { ptr, .. } => Arg::new(ptr),
            Self::Struct { bytes, .. } => bytes.as_arg(),
            Self::String { ptr, .. } => Arg::new(ptr),
            Self::Buffer { ptr, .. } => Arg::new(ptr),
        }
    }
}

fn integer<'js>(ctx: &Ctx<'js>, value: &Value<'js>, min: i128, max: i128) -> Result<i128> {
    let number = if value.is_big_int() {
        let text = Coerced::<String>::from_js(ctx, value.clone())?.0;
        text.parse::<i128>()
            .map_err(|_| Exception::throw_range(ctx, "FFI integer is out of range"))?
    } else if let Some(number) = value.as_number() {
        const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
        if !number.is_finite() || number.fract() != 0.0 || number.abs() > MAX_SAFE_INTEGER {
            return Err(Exception::throw_range(
                ctx,
                "FFI integer must be a safe integer or BigInt",
            ));
        }
        number as i128
    } else {
        return Err(Exception::throw_type(
            ctx,
            "FFI integer must be a number or BigInt",
        ));
    };
    if number < min || number > max {
        return Err(Exception::throw_range(ctx, "FFI integer is out of range"));
    }
    Ok(number)
}

fn argument<'js>(ctx: &Ctx<'js>, value: Value<'js>, ty: &NativeType) -> Result<Argument<'js>> {
    macro_rules! int_arg {
        ($variant:ident, $ty:ty) => {
            Argument::$variant(integer(ctx, &value, <$ty>::MIN as i128, <$ty>::MAX as i128)? as $ty)
        };
    }
    Ok(match ty {
        NativeType::Void => {
            return Err(Exception::throw_type(
                ctx,
                "void is not a valid FFI parameter type",
            ));
        }
        NativeType::Bool => Argument::U8(
            value
                .as_bool()
                .ok_or_else(|| Exception::throw_type(ctx, "FFI bool must be a boolean"))?
                as u8,
        ),
        NativeType::I8 => int_arg!(I8, i8),
        NativeType::I16 => int_arg!(I16, i16),
        NativeType::I32 => int_arg!(I32, i32),
        NativeType::I64 => int_arg!(I64, i64),
        NativeType::U8 => int_arg!(U8, u8),
        NativeType::U16 => int_arg!(U16, u16),
        NativeType::U32 => int_arg!(U32, u32),
        NativeType::U64 => int_arg!(U64, u64),
        NativeType::Usize => int_arg!(Usize, usize),
        NativeType::Isize => int_arg!(Isize, isize),
        NativeType::F32 | NativeType::F64 => {
            let number = value
                .as_number()
                .ok_or_else(|| Exception::throw_type(ctx, "FFI float must be a number"))?;
            if matches!(ty, NativeType::F32) {
                if number.is_finite() && number.abs() > f32::MAX as f64 {
                    return Err(Exception::throw_range(ctx, "FFI f32 is out of range"));
                }
                Argument::F32(number as f32)
            } else {
                Argument::F64(number)
            }
        }
        NativeType::String => {
            let text = value
                .as_string()
                .ok_or_else(|| Exception::throw_type(ctx, "FFI string must be a string"))?
                .to_string()?;
            let text = CString::new(text)
                .map_err(|_| Exception::throw_type(ctx, "FFI string contains a NUL byte"))?;
            Argument::String {
                ptr: text.as_ptr(),
                _value: text,
            }
        }
        NativeType::Pointer => {
            if value.is_null() || value.is_undefined() {
                Argument::Pointer(ptr::null_mut())
            } else if let Ok(callback) = Class::<callback::PersistentCallback>::from_value(&value) {
                Argument::Pointer(callback.try_borrow()?.code(ctx)?)
            } else if let Ok(callback) = Class::<callback::Callback>::from_value(&value) {
                Argument::Callback {
                    ptr: ptr::null_mut(),
                    callback,
                }
            } else if let Ok(pointer) = Class::<memory::Pointer>::from_value(&value) {
                let owner = pointer.try_borrow()?.owner.clone();
                Argument::MemoryView {
                    ptr: ptr::null_mut(),
                    owner,
                }
            } else if let Ok(pointer) = Class::<memory::UnsafePointer>::from_value(&value) {
                let owner = pointer.try_borrow()?.owner.clone();
                Argument::MemoryView {
                    ptr: ptr::null_mut(),
                    owner,
                }
            } else if unsafe {
                qjs::JS_IsArrayBuffer(value.as_raw())
                    || qjs::JS_GetTypedArrayType(value.as_raw()) >= 0
            } {
                Argument::Buffer {
                    ptr: ptr::null_mut(),
                    value,
                    buffer: None,
                }
            } else {
                let address = integer(ctx, &value, 0, usize::MAX as i128)? as usize;
                Argument::Pointer(address as *mut c_void)
            }
        }
        NativeType::Struct(spec) => {
            let owner = if let Ok(pointer) = Class::<memory::Pointer>::from_value(&value) {
                pointer.try_borrow()?.owner.clone()
            } else if let Ok(pointer) = Class::<memory::UnsafePointer>::from_value(&value) {
                pointer.try_borrow()?.owner.clone()
            } else {
                return Err(Exception::throw_type(
                    ctx,
                    "FFI struct argument requires a Pointer or UnsafePointer",
                ));
            };
            Argument::Struct {
                owner,
                bytes: structure::StructBytes::new(ctx, spec.size)?,
            }
        }
    })
}

// Resolve buffers only after all conversions and symbol lookup. From this point
// until the native call returns, no JavaScript may run or detach/resize them.
fn resolve_buffer<'js>(ctx: &Ctx<'js>, arg: &mut Argument<'js>) -> Result<()> {
    let Argument::Buffer { ptr, value, buffer } = arg else {
        return Ok(());
    };
    let mut offset = 0 as qjs::size_t;
    let buffer_value = if unsafe { qjs::JS_IsArrayBuffer(value.as_raw()) } {
        value.clone()
    } else {
        // JS_GetTypedArrayBuffer validates detached and out-of-bounds views.
        let raw = unsafe {
            qjs::JS_GetTypedArrayBuffer(
                ctx.as_raw().as_ptr(),
                value.as_raw(),
                &mut offset,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if unsafe { qjs::JS_IsException(raw) } {
            let _ = ctx.catch();
            return Err(Exception::throw_type(
                ctx,
                "FFI buffer is detached or out of bounds",
            ));
        }
        // Safety: the QuickJS function returned an owned reference from this context.
        unsafe { Value::from_raw(ctx.clone(), raw) }
    };
    if !unsafe { qjs::JS_IsArrayBuffer(buffer_value.as_raw()) } {
        return Err(Exception::throw_type(
            ctx,
            "FFI does not accept SharedArrayBuffer",
        ));
    }
    if unsafe { qjs::JS_IsImmutableArrayBuffer(buffer_value.as_raw()) } != 0 {
        return Err(Exception::throw_type(
            ctx,
            "FFI does not accept immutable ArrayBuffer",
        ));
    }
    let Some(backing) = ArrayBuffer::from_value(buffer_value) else {
        let _ = ctx.catch();
        return Err(Exception::throw_type(ctx, "FFI buffer is detached"));
    };
    let Some(raw) = backing.as_raw() else {
        let _ = ctx.catch();
        return Err(Exception::throw_type(ctx, "FFI buffer is detached"));
    };
    let offset = usize::try_from(offset)
        .map_err(|_| Exception::throw_range(ctx, "FFI buffer offset is out of range"))?;
    if offset > raw.len() {
        return Err(Exception::throw_type(ctx, "FFI buffer is out of bounds"));
    }
    // Safety: offset was validated against the live backing buffer. Its JS
    // object is rooted in `buffer` until after the synchronous native call.
    *ptr = unsafe { raw.cast::<u8>().as_ptr().add(offset).cast() };
    *buffer = Some(backing);
    Ok(())
}

// libffi may write a full ffi_arg for small integer results. The initialized
// slot is large and aligned enough for every scalar type supported here.
#[repr(C, align(16))]
struct ReturnSlot([u8; 16]);

unsafe fn read_result<'js>(
    ctx: &Ctx<'js>,
    slot: &ReturnSlot,
    ty: &NativeType,
) -> Result<Value<'js>> {
    let addr = slot.0.as_ptr();
    let word = || unsafe { addr.cast::<usize>().read() };
    let bigint_signed = |n| BigInt::from_i64(ctx.clone(), n).map(Value::from_big_int);
    let bigint_unsigned = |n| BigInt::from_u64(ctx.clone(), n).map(Value::from_big_int);
    match ty {
        NativeType::Void => Ok(Value::new_undefined(ctx.clone())),
        NativeType::Bool => Ok(Value::new_bool(ctx.clone(), word() as u8 != 0)),
        NativeType::I8 => Ok(Value::new_int(ctx.clone(), word() as i8 as i32)),
        NativeType::I16 => Ok(Value::new_int(ctx.clone(), word() as i16 as i32)),
        NativeType::I32 => Ok(Value::new_int(ctx.clone(), word() as i32)),
        NativeType::U8 => Ok(Value::new_int(ctx.clone(), word() as u8 as i32)),
        NativeType::U16 => Ok(Value::new_int(ctx.clone(), word() as u16 as i32)),
        NativeType::U32 => Ok(Value::new_float(ctx.clone(), word() as u32 as f64)),
        NativeType::I64 => bigint_signed(unsafe { addr.cast::<i64>().read() }),
        NativeType::U64 => bigint_unsigned(unsafe { addr.cast::<u64>().read() }),
        NativeType::F32 => Ok(Value::new_float(
            ctx.clone(),
            unsafe { addr.cast::<f32>().read() } as f64,
        )),
        NativeType::F64 => Ok(Value::new_float(ctx.clone(), unsafe {
            addr.cast::<f64>().read()
        })),
        NativeType::Usize => bigint_unsigned(unsafe { addr.cast::<usize>().read() } as u64),
        NativeType::Isize => bigint_signed(unsafe { addr.cast::<isize>().read() } as i64),
        NativeType::Pointer => {
            let ptr = unsafe { addr.cast::<*mut c_void>().read() };
            if ptr.is_null() {
                Ok(Value::new_null(ctx.clone()))
            } else {
                bigint_unsigned(ptr as usize as u64)
            }
        }
        NativeType::String => {
            let ptr = unsafe { addr.cast::<*const c_char>().read() };
            if ptr.is_null() {
                return Ok(Value::new_null(ctx.clone()));
            }
            // The caller must ensure returned pointers name valid NUL-terminated strings.
            let text = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
            Ok(Value::from_string(rquickjs::String::from_str(
                ctx.clone(),
                &text,
            )?))
        }
        NativeType::Struct(_) => unreachable!("struct results use separate storage"),
    }
}

fn ffi_open<'js>(ctx: Ctx<'js>, path: String) -> Result<Value<'js>> {
    let lib = unsafe {
        Library::new(path).map_err(|error| {
            Exception::throw_type(&ctx, &format!("Cannot open FFI library: {error}"))
        })?
    };
    let handle = next_handle();
    get_libraries()
        .as_mut()
        .unwrap()
        .insert(handle, Arc::new(lib));
    Ok(Value::new_float(ctx, handle as f64))
}

fn ffi_close(_ctx: Ctx, handle: f64) -> Result<()> {
    let library = get_libraries().as_mut().unwrap().remove(&(handle as u64));
    // Unloading can run native destructors, so release the registry lock first.
    drop(library);
    Ok(())
}

fn ffi_call<'js>(
    ctx: Ctx<'js>,
    handle: f64,
    symbol: String,
    arg_types: Vec<Value<'js>>,
    ret_type: Value<'js>,
    args: Vec<Value<'js>>,
) -> Result<Value<'js>> {
    if arg_types.len() != args.len() {
        return Err(Exception::throw_type(
            &ctx,
            "FFI argument count does not match parameter types",
        ));
    }
    let types = arg_types
        .iter()
        .map(|name| NativeType::parse(&ctx, name))
        .collect::<Result<Vec<_>>>()?;
    if types.iter().any(|ty| matches!(ty, NativeType::Void)) {
        return Err(Exception::throw_type(
            &ctx,
            "void is not a valid FFI parameter type",
        ));
    }
    let ret_type = NativeType::parse(&ctx, &ret_type)?;
    let mut values = args
        .into_iter()
        .zip(types.iter())
        .map(|(value, ty)| argument(&ctx, value, ty))
        .collect::<Result<Vec<_>>>()?;
    let lib = get_libraries()
        .as_ref()
        .unwrap()
        .get(&(handle as u64))
        .cloned()
        .ok_or_else(|| Exception::throw_type(&ctx, "Invalid FFI library handle"))?;
    let code: *mut c_void = unsafe {
        *lib.get::<*mut c_void>(symbol.as_bytes()).map_err(|error| {
            Exception::throw_type(&ctx, &format!("Cannot find FFI symbol: {error}"))
        })?
    };
    let persistent = callback::PersistentCalls::snapshot(&ctx)?;
    let has_callback = values
        .iter()
        .any(|value| matches!(value, Argument::Callback { .. }));
    if (has_callback || !persistent.is_empty() || callback::inside_callback_call())
        && values
            .iter()
            .any(|value| matches!(value, Argument::Buffer { .. }))
    {
        return Err(Exception::throw_type(
            &ctx,
            "FFI callbacks cannot be combined with JavaScript buffers",
        ));
    }
    let mut callbacks = Vec::new();
    for value in &mut values {
        if let Argument::Callback { ptr, callback } = value {
            let active = callback::ActiveCallback::new(&ctx, callback)?;
            *ptr = active.code();
            callbacks.push(active);
        }
    }
    // Lock each distinct view once so close/free/read/write on that view do not
    // race the native call. Independently created foreign aliases are not
    // synchronized; unsafeView's caller is responsible for those. try_lock
    // avoids a deadlock if unsupported reentrant callbacks access a busy view.
    let mut owners: Vec<memory::AllocationOwner> = Vec::new();
    for value in &values {
        if let Argument::MemoryView { owner, .. } | Argument::Struct { owner, .. } = value {
            if !owners.iter().any(|existing| Arc::ptr_eq(existing, owner)) {
                owners.push(owner.clone());
            }
        }
    }
    let mut locks = owners
        .iter()
        .map(|owner| memory::try_lock(&ctx, owner))
        .collect::<Result<Vec<_>>>()?;
    for value in &mut values {
        if let Argument::MemoryView { ptr, owner } = value {
            let index = owners
                .iter()
                .position(|existing| Arc::ptr_eq(existing, owner))
                .expect("managed owner was collected");
            let allocation = locks[index]
                .as_mut()
                .ok_or_else(|| Exception::throw_type(&ctx, "Pointer is closed or freed"))?;
            *ptr = allocation.as_mut_ptr().cast();
        } else if let Argument::Struct { owner, bytes } = value {
            let index = owners
                .iter()
                .position(|existing| Arc::ptr_eq(existing, owner))
                .expect("struct owner was collected");
            let allocation = locks[index]
                .as_mut()
                .ok_or_else(|| Exception::throw_type(&ctx, "Pointer is closed or freed"))?;
            if allocation.len() < bytes.size() {
                return Err(Exception::throw_range(
                    &ctx,
                    "Pointer is too small for FFI struct",
                ));
            }
            // Both regions are valid for the struct size and have distinct storage.
            unsafe {
                ptr::copy_nonoverlapping(allocation.as_mut_ptr(), bytes.as_mut_ptr(), bytes.size())
            };
        } else {
            resolve_buffer(&ctx, value)?;
        }
    }
    let _callback_guard = callback::CallbackCallGuard::new(has_callback || !persistent.is_empty());
    let _persistent_guard = persistent.enter(&ctx);
    let cif = Cif::new(types.iter().map(|ty| ty.ffi_type()), ret_type.ffi_type());
    let ffi_args: Vec<Arg> = values.iter().map(Argument::as_ffi_arg).collect();
    let mut output = ReturnSlot([0; 16]);
    let mut struct_output = match &ret_type {
        NativeType::Struct(spec) => Some(structure::StructBytes::new(&ctx, spec.size)?),
        _ => None,
    };
    let out_ptr = if let Some(bytes) = &mut struct_output {
        bytes.as_mut_ptr().cast()
    } else if matches!(ret_type, NativeType::Void) {
        ptr::null_mut()
    } else {
        output.0.as_mut_ptr().cast()
    };
    // Safety: validated argument storage and return slot match the declared CIF.
    // As with any FFI, the caller must supply the real symbol signature and
    // valid raw pointers. Callback-bearing calls reject JS buffers, which could
    // otherwise be detached or resized while native code holds their addresses.
    unsafe {
        libffi::raw::ffi_call(
            cif.as_raw_ptr(),
            Some(*CodePtr(code).as_safe_fun()),
            out_ptr,
            ffi_args.as_ptr().cast::<*mut c_void>() as *mut *mut c_void,
        );
    }
    let mut first_exception = None;
    for callback in &callbacks {
        callback::collect_error(&ctx, &mut first_exception, callback.check(&ctx));
    }
    persistent.collect_errors(&ctx, &mut first_exception);
    if let Some(exception) = first_exception {
        return Err(ctx.throw(exception));
    }
    if let (Some(bytes), NativeType::Struct(spec)) = (struct_output, &ret_type) {
        drop(locks);
        unsafe { memory::from_struct(&ctx, spec, bytes.as_ptr()) }
    } else {
        unsafe { read_result(&ctx, &output, &ret_type) }
    }
}

pub struct FfiRawModule;

impl ModuleDef for FfiRawModule {
    fn declare<'js>(decl: &Declarations<'js>) -> Result<()> {
        decl.declare("__ffi_open")?;
        decl.declare("__ffi_close")?;
        decl.declare("__ffi_call")?;
        decl.declare("__ffi_alloc")?;
        decl.declare("__ffi_unsafe_view")?;
        decl.declare("__ffi_struct_type")?;
        decl.declare("__ffi_callback")?;
        decl.declare("__ffi_persistent_callback")?;
        Ok(())
    }

    fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> Result<()> {
        memory::init(ctx)?;
        exports.export("__ffi_open", Function::new(ctx.clone(), ffi_open))?;
        exports.export("__ffi_close", Function::new(ctx.clone(), ffi_close))?;
        exports.export("__ffi_call", Function::new(ctx.clone(), ffi_call))?;
        exports.export("__ffi_alloc", Function::new(ctx.clone(), memory::alloc))?;
        exports.export(
            "__ffi_callback",
            Function::new(ctx.clone(), callback::define),
        )?;
        exports.export(
            "__ffi_persistent_callback",
            Function::new(ctx.clone(), callback::persistent),
        )?;
        exports.export(
            "__ffi_struct_type",
            Function::new(ctx.clone(), structure::define),
        )?;
        exports.export(
            "__ffi_unsafe_view",
            Function::new(ctx.clone(), memory::unsafe_view),
        )?;
        Ok(())
    }
}

pub fn init(ctx: &Ctx) -> Result<()> {
    memory::init(ctx)?;
    callback::init(ctx)
}

/// Enables asynchronous callback delivery for an rquickjs AsyncRuntime.
pub async fn enable_async_callbacks(ctx: &rquickjs::AsyncContext) -> Result<()> {
    ctx.with(|ctx| callback::enable_async(&ctx)).await
}

/// Whether automatically dispatched FFI callbacks keep this runtime active.
pub fn has_automatic_callbacks(ctx: &Ctx<'_>) -> bool {
    callback::has_auto_callbacks(ctx)
}
