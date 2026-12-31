use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
    mem,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, ThreadId},
};

use libffi::middle::Cif;
use rquickjs::{
    BigInt, Class, Ctx, Exception, Function, Result, Value,
    class::{Trace, Tracer},
    function::Args,
    qjs,
};

use super::{Argument, NativeType, argument, callback_queue::CallbackQueue, memory, structure};

thread_local! { static ACTIVE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
thread_local! { static ACTIVE_RUNTIME: Cell<*mut qjs::JSRuntime> = const { Cell::new(ptr::null_mut()) }; }

const MAX_PERSISTENT_CALLBACKS: usize = 256;

#[derive(rquickjs::JsLifetime)]
struct PersistentRegistry<'js> {
    callbacks: RefCell<HashMap<usize, Class<'js, PersistentCallback<'js>>>>,
    active_calls: Rc<Cell<usize>>,
    async_enabled: Cell<bool>,
}

pub(super) fn init(ctx: &Ctx<'_>) -> Result<()> {
    if ctx.userdata::<PersistentRegistry>().is_none() {
        ctx.store_userdata(PersistentRegistry {
            callbacks: RefCell::new(HashMap::new()),
            active_calls: Rc::new(Cell::new(0)),
            async_enabled: Cell::new(false),
        })
        .map_err(|_| Exception::throw_type(ctx, "Could not initialize FFI callback registry"))?;
    }
    Ok(())
}

pub(super) fn enable_async(ctx: &Ctx<'_>) -> Result<()> {
    init(ctx)?;
    ctx.userdata::<PersistentRegistry>()
        .expect("callback registry initialized")
        .async_enabled
        .set(true);
    Ok(())
}

pub(super) fn has_auto_callbacks(ctx: &Ctx<'_>) -> bool {
    ctx.userdata::<PersistentRegistry>()
        .is_some_and(|registry| {
            registry.callbacks.borrow().values().any(|callback| {
                callback
                    .try_borrow()
                    .map_or(true, |callback| callback.auto_dispatch)
            })
        })
}

pub(super) struct PersistentCalls<'js> {
    callbacks: Vec<Class<'js, PersistentCallback<'js>>>,
    active_calls: Rc<Cell<usize>>,
}

pub(super) fn collect_error<'js>(
    ctx: &Ctx<'js>,
    first: &mut Option<Value<'js>>,
    result: Result<()>,
) {
    if let Err(error) = result {
        if !matches!(error, rquickjs::Error::Exception) {
            Exception::throw_type(ctx, &format!("FFI callback failed: {error}"));
        }
        let exception = ctx.catch();
        if first.is_none() {
            *first = Some(exception);
        }
    }
}

impl<'js> PersistentCalls<'js> {
    pub(super) fn snapshot(ctx: &Ctx<'js>) -> Result<Self> {
        init(ctx)?;
        let registry = ctx
            .userdata::<PersistentRegistry>()
            .expect("callback registry initialized");
        let callbacks: Vec<_> = registry.callbacks.borrow().values().cloned().collect();
        let active_calls = registry.active_calls.clone();
        drop(registry);
        let mut first = None;
        for callback in &callbacks {
            let outcome = callback.try_borrow().and_then(|callback| {
                if let Some(active) = &callback.active {
                    let outcome = active.check(ctx);
                    // Results are valid through the outermost native call only.
                    if active_calls.get() == 0 {
                        active.data.strings.borrow_mut().clear();
                    }
                    outcome
                } else {
                    Ok(())
                }
            });
            collect_error(ctx, &mut first, outcome);
        }
        if let Some(exception) = first {
            return Err(ctx.throw(exception));
        }
        Ok(Self {
            callbacks,
            active_calls,
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.callbacks.is_empty()
    }

    pub(super) fn collect_errors(&self, ctx: &Ctx<'js>, first: &mut Option<Value<'js>>) {
        // A JS callback may register another persistent callback while the
        // native call is active, so check the current registry, not only the
        // roots captured at entry.
        let callbacks: Vec<_> = ctx
            .userdata::<PersistentRegistry>()
            .map(|registry| registry.callbacks.borrow().values().cloned().collect())
            .unwrap_or_default();
        for callback in &callbacks {
            let outcome = callback.try_borrow().and_then(|callback| {
                if let Some(active) = &callback.active {
                    active.check(ctx)
                } else {
                    Ok(())
                }
            });
            collect_error(ctx, first, outcome);
        }
    }

    pub(super) fn enter(&self, ctx: &Ctx<'js>) -> PersistentCallGuard {
        self.active_calls.set(self.active_calls.get() + 1);
        let runtime = unsafe { qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) };
        let previous = ACTIVE_RUNTIME.with(|active| active.replace(runtime));
        PersistentCallGuard {
            previous,
            active_calls: self.active_calls.clone(),
        }
    }
}

pub(super) struct PersistentCallGuard {
    previous: *mut qjs::JSRuntime,
    active_calls: Rc<Cell<usize>>,
}

impl Drop for PersistentCallGuard {
    fn drop(&mut self) {
        ACTIVE_RUNTIME.with(|active| active.set(self.previous));
        self.active_calls.set(self.active_calls.get() - 1);
    }
}

pub(super) fn inside_callback_call() -> bool {
    ACTIVE_CALLS.with(|depth| depth.get() != 0)
}

pub(super) struct CallbackCallGuard(bool);
impl CallbackCallGuard {
    pub(super) fn new(active: bool) -> Self {
        if active {
            ACTIVE_CALLS.with(|depth| depth.set(depth.get() + 1));
        }
        Self(active)
    }
}
impl Drop for CallbackCallGuard {
    fn drop(&mut self) {
        if self.0 {
            ACTIVE_CALLS.with(|depth| depth.set(depth.get() - 1));
        }
    }
}

#[rquickjs::class]
#[derive(Trace, rquickjs::JsLifetime)]
pub(super) struct Callback<'js> {
    function: Function<'js>,
    #[qjs(skip_trace)]
    parameters: Vec<NativeType>,
    #[qjs(skip_trace)]
    result: NativeType,
}

pub(super) fn define<'js>(
    ctx: Ctx<'js>,
    function: Function<'js>,
    parameters: Vec<Value<'js>>,
    result: Value<'js>,
) -> Result<Class<'js, Callback<'js>>> {
    if parameters.len() > 64 {
        return Err(Exception::throw_range(
            &ctx,
            "FFI callback supports at most 64 parameters",
        ));
    }
    let parameters = parameters
        .iter()
        .map(|v| NativeType::parse(&ctx, v))
        .collect::<Result<Vec<_>>>()?;
    let result = NativeType::parse(&ctx, &result)?;
    if parameters.iter().any(|t| matches!(t, NativeType::Void)) {
        return Err(Exception::throw_type(
            &ctx,
            "void is not a valid FFI callback parameter type",
        ));
    }
    Class::instance(
        ctx,
        Callback {
            function,
            parameters,
            result,
        },
    )
}

#[rquickjs::class]
#[derive(rquickjs::JsLifetime)]
pub(super) struct PersistentCallback<'js> {
    active: Option<ActiveCallback<'js>>,
    active_calls: Rc<Cell<usize>>,
    auto_dispatch: bool,
}

impl<'js> Trace<'js> for PersistentCallback<'js> {
    fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
        if let Some(active) = &self.active {
            active.data.ctx.trace(tracer);
            active.data.function.trace(tracer);
            active.data.exception.borrow().trace(tracer);
        }
    }
}

#[rquickjs::methods]
impl<'js> PersistentCallback<'js> {
    #[qjs(get)]
    fn pointer(&self, ctx: Ctx<'js>) -> Result<BigInt<'js>> {
        BigInt::from_u64(ctx.clone(), self.code(&ctx)? as usize as u64)
    }

    #[qjs(get)]
    fn pending(&self, ctx: Ctx<'js>) -> Result<usize> {
        self.queue(&ctx)?.pending(&ctx)
    }

    #[qjs(get)]
    fn dropped(&self, ctx: Ctx<'js>) -> Result<f64> {
        Ok((self.queue(&ctx)?.dropped() as u64).min(9_007_199_254_740_991u64) as f64)
    }

    #[qjs(rename = "dispatchNext")]
    fn dispatch_next(&self, ctx: Ctx<'js>) -> Result<rquickjs::Promise<'js>> {
        if self.auto_dispatch {
            return Err(Exception::throw_type(
                &ctx,
                "Automatic callback dispatch is enabled",
            ));
        }
        let active = self
            .active
            .as_ref()
            .ok_or_else(|| Exception::throw_type(&ctx, "Persistent callback is closed"))?;
        let queue = self.queue(&ctx)?.clone();
        queue.dispatch_next(ctx, active.data.function.clone())
    }

    fn close(&mut self, ctx: Ctx<'js>) -> Result<()> {
        if self.active.is_none() {
            return Ok(());
        }
        if self.active_calls.get() != 0 {
            return Err(Exception::throw_type(
                &ctx,
                "Cannot close a persistent callback during an FFI call",
            ));
        }
        let active = self.active.take().expect("checked above");
        if let Some(queue) = &active.data.queue {
            queue.close();
        }
        let code = active.code() as usize;
        if let Some(registry) = ctx.userdata::<PersistentRegistry>() {
            registry.callbacks.borrow_mut().remove(&code);
        }
        drop(active);
        Ok(())
    }
}

impl PersistentCallback<'_> {
    pub(super) fn code(&self, ctx: &Ctx<'_>) -> Result<*mut c_void> {
        self.active
            .as_ref()
            .map(ActiveCallback::code)
            .ok_or_else(|| Exception::throw_type(ctx, "Persistent callback is closed"))
    }

    fn queue(&self, ctx: &Ctx<'_>) -> Result<&std::sync::Arc<CallbackQueue>> {
        self.active
            .as_ref()
            .and_then(|active| active.data.queue.as_ref())
            .ok_or_else(|| Exception::throw_type(ctx, "Callback is closed or not thread-safe"))
    }
}

impl Drop for PersistentCallback<'_> {
    fn drop(&mut self) {
        if let Some(active) = &self.active {
            if let Some(queue) = &active.data.queue {
                queue.close();
            }
        }
    }
}

pub(super) fn persistent<'js>(
    ctx: Ctx<'js>,
    function: Function<'js>,
    parameters: Vec<Value<'js>>,
    result: Value<'js>,
    threadsafe: bool,
    auto_dispatch: bool,
) -> Result<Class<'js, PersistentCallback<'js>>> {
    if auto_dispatch && !threadsafe {
        return Err(Exception::throw_type(
            &ctx,
            "Automatic dispatch requires a thread-safe callback",
        ));
    }
    init(&ctx)?;
    let registry = ctx
        .userdata::<PersistentRegistry>()
        .expect("callback registry initialized");
    if registry.callbacks.borrow().len() >= MAX_PERSISTENT_CALLBACKS {
        return Err(Exception::throw_range(
            &ctx,
            "Too many persistent FFI callbacks",
        ));
    }
    if threadsafe && !registry.async_enabled.get() {
        return Err(Exception::throw_type(
            &ctx,
            "Thread-safe callbacks require an async runtime",
        ));
    }
    let active_calls = registry.active_calls.clone();
    drop(registry);
    let descriptor = define(ctx.clone(), function, parameters, result)?;
    let queue = if threadsafe {
        let descriptor = descriptor.try_borrow()?;
        Some(CallbackQueue::new(
            &ctx,
            &descriptor.parameters,
            &descriptor.result,
        )?)
    } else {
        None
    };
    let mut active = ActiveCallback::new(&ctx, &descriptor)?;
    active.data.persistent = true;
    active.data.queue = queue;
    let code = active.code() as usize;
    let callback = Class::instance(
        ctx.clone(),
        PersistentCallback {
            active: Some(active),
            active_calls,
            auto_dispatch,
        },
    )?;
    let registry = ctx
        .userdata::<PersistentRegistry>()
        .expect("callback registry initialized");
    registry
        .callbacks
        .borrow_mut()
        .insert(code, callback.clone());
    drop(registry);
    if auto_dispatch {
        let callback_ref = callback.try_borrow()?;
        let active = callback_ref
            .active
            .as_ref()
            .expect("new callback is active");
        let queue = active
            .data
            .queue
            .as_ref()
            .expect("automatic callback has a queue")
            .clone();
        let function = active.data.function.clone();
        let task_ctx = ctx.clone();
        drop(callback_ref);
        ctx.spawn(async move {
            loop {
                match queue.process_next(&task_ctx, &function).await {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => {
                        if !matches!(error, rquickjs::Error::Exception) {
                            Exception::throw_type(
                                &task_ctx,
                                &format!("FFI callback failed: {error}"),
                            );
                        }
                        let value = task_ctx.catch();
                        if let Ok(report) = task_ctx.globals().get::<_, Function>("reportError") {
                            if report.call::<_, ()>((value,)).is_err() {
                                let _ = task_ctx.catch();
                            }
                        }
                    }
                }
                tokio::task::yield_now().await;
            }
        });
    }
    Ok(callback)
}

struct CallbackData<'js> {
    thread: ThreadId,
    wrong_thread: AtomicBool,
    panicked: AtomicBool,
    outside_call: AtomicBool,
    persistent: bool,
    runtime: *mut qjs::JSRuntime,
    queue: Option<std::sync::Arc<CallbackQueue>>,
    ctx: Ctx<'js>,
    function: Function<'js>,
    parameters: Vec<NativeType>,
    result: NativeType,
    exception: RefCell<Option<Value<'js>>>,
    strings: RefCell<Vec<CString>>,
}

pub(super) struct ActiveCallback<'js> {
    closure: *mut libffi::raw::ffi_closure,
    code: *mut c_void,
    _cif: Box<Cif>,
    data: Box<CallbackData<'js>>,
}

// All JS-lifetime-bearing fields are confined to CallbackData<'js>.
unsafe impl<'js> rquickjs::JsLifetime<'js> for ActiveCallback<'js> {
    type Changed<'to> = ActiveCallback<'to>;
}

impl<'js> ActiveCallback<'js> {
    pub(super) fn new(ctx: &Ctx<'js>, callback: &Class<'js, Callback<'js>>) -> Result<Self> {
        let callback = callback.try_borrow()?;
        let mut data = Box::new(CallbackData {
            thread: thread::current().id(),
            wrong_thread: AtomicBool::new(false),
            panicked: AtomicBool::new(false),
            outside_call: AtomicBool::new(false),
            persistent: false,
            runtime: unsafe { qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) },
            queue: None,
            ctx: ctx.clone(),
            function: callback.function.clone(),
            parameters: callback.parameters.clone(),
            result: callback.result.clone(),
            exception: RefCell::new(None),
            strings: RefCell::new(Vec::new()),
        });
        let cif = Box::new(Cif::new(
            data.parameters.iter().map(|t| t.ffi_type()),
            data.result.ffi_type(),
        ));
        let mut code = ptr::null_mut();
        let closure = unsafe {
            libffi::raw::ffi_closure_alloc(mem::size_of::<libffi::raw::ffi_closure>(), &mut code)
        }
        .cast::<libffi::raw::ffi_closure>();
        if closure.is_null() || code.is_null() {
            if !closure.is_null() {
                unsafe { libffi::raw::ffi_closure_free(closure.cast()) };
            }
            return Err(Exception::throw_type(
                ctx,
                "Could not allocate FFI callback",
            ));
        }
        let status = unsafe {
            libffi::raw::ffi_prep_closure_loc(
                closure,
                cif.as_raw_ptr(),
                Some(invoke),
                (&mut *data as *mut CallbackData<'js>).cast(),
                code,
            )
        };
        if status != libffi::raw::ffi_status_FFI_OK {
            unsafe { libffi::raw::ffi_closure_free(closure.cast()) };
            return Err(Exception::throw_type(ctx, "Could not prepare FFI callback"));
        }
        Ok(Self {
            closure,
            code,
            _cif: cif,
            data,
        })
    }

    pub(super) fn code(&self) -> *mut c_void {
        self.code
    }

    pub(super) fn check(&self, ctx: &Ctx<'js>) -> Result<()> {
        let exception = self.data.exception.borrow_mut().take();
        let wrong_thread = self.data.wrong_thread.swap(false, Ordering::AcqRel);
        let outside_call = self.data.outside_call.swap(false, Ordering::AcqRel);
        let panicked = self.data.panicked.swap(false, Ordering::AcqRel);
        if let Some(exception) = exception {
            return Err(ctx.throw(exception));
        }
        if wrong_thread {
            return Err(Exception::throw_type(
                ctx,
                "FFI callback invoked on a different thread",
            ));
        }
        if outside_call {
            return Err(Exception::throw_type(
                ctx,
                "Persistent FFI callback invoked outside its runtime's FFI call",
            ));
        }
        if panicked {
            return Err(Exception::throw_type(ctx, "FFI callback failed"));
        }
        Ok(())
    }
}

impl Drop for ActiveCallback<'_> {
    fn drop(&mut self) {
        unsafe { libffi::raw::ffi_closure_free(self.closure.cast()) };
    }
}

// Small integer results use libffi's ffi_arg promotion, but structs do not.
unsafe fn zero_result(cif: *mut libffi::raw::ffi_cif, result: *mut c_void) {
    let ty = unsafe { (*cif).rtype };
    if unsafe { (*ty).type_ } == libffi::raw::FFI_TYPE_VOID as u16 {
        return;
    }
    let mut size = unsafe { (*ty).size };
    let kind = unsafe { (*ty).type_ };
    if kind != libffi::raw::FFI_TYPE_FLOAT
        && kind != libffi::raw::FFI_TYPE_DOUBLE
        && kind != libffi::raw::FFI_TYPE_STRUCT
    {
        size = size.max(mem::size_of::<libffi::raw::ffi_arg>());
    }
    unsafe { ptr::write_bytes(result.cast::<u8>(), 0, size) };
}

unsafe extern "C" fn invoke(
    cif: *mut libffi::raw::ffi_cif,
    result: *mut c_void,
    args: *mut *mut c_void,
    userdata: *mut c_void,
) {
    let data = userdata.cast::<CallbackData<'_>>();
    // Only this immutable, thread-safe queue is accessed from foreign threads.
    let queue = unsafe { &*ptr::addr_of!((*data).queue) };
    if let Some(queue) = queue {
        if catch_unwind(AssertUnwindSafe(|| unsafe { queue.enqueue(args) })).is_err() {
            queue.drop_call();
        }
        return;
    }
    // Inspect only thread-safe fields before accessing any QuickJS state.
    if unsafe { *ptr::addr_of!((*data).thread) } != thread::current().id() {
        unsafe { zero_result(cif, result) };
        unsafe { &*ptr::addr_of!((*data).wrong_thread) }.store(true, Ordering::Release);
        return;
    }
    if unsafe { (*data).persistent }
        && ACTIVE_RUNTIME.with(|active| active.get() != unsafe { (*data).runtime })
    {
        unsafe { zero_result(cif, result) };
        unsafe { &*ptr::addr_of!((*data).outside_call) }.store(true, Ordering::Release);
        return;
    }
    let data = unsafe { &*data };
    if data.exception.borrow().is_some() || data.panicked.load(Ordering::Acquire) {
        unsafe { zero_result(cif, result) };
        return;
    }
    let run = catch_unwind(AssertUnwindSafe(|| unsafe {
        invoke_js(data, result, args)
    }));
    match run {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            unsafe { zero_result(cif, result) };
            let exception = if matches!(error, rquickjs::Error::Exception) {
                data.ctx.catch()
            } else {
                Exception::throw_type(&data.ctx, &format!("FFI callback failed: {error}"));
                data.ctx.catch()
            };
            if let Ok(mut slot) = data.exception.try_borrow_mut() {
                if slot.is_none() {
                    *slot = Some(exception);
                }
            }
        }
        Err(_) => {
            unsafe { zero_result(cif, result) };
            data.panicked.store(true, Ordering::Release);
        }
    }
}

unsafe fn invoke_js<'js>(
    data: &CallbackData<'js>,
    result: *mut c_void,
    args: *mut *mut c_void,
) -> Result<()> {
    let ctx = &data.ctx;
    let mut js_args = Args::new(ctx.clone(), data.parameters.len());
    for (i, ty) in data.parameters.iter().enumerate() {
        let p = unsafe { *args.add(i) };
        macro_rules! read {
            ($t:ty) => {
                unsafe { p.cast::<$t>().read() }
            };
        }
        let v = match ty {
            NativeType::Bool => Value::new_bool(ctx.clone(), read!(u8) != 0),
            NativeType::I8 => Value::new_int(ctx.clone(), read!(i8) as i32),
            NativeType::I16 => Value::new_int(ctx.clone(), read!(i16) as i32),
            NativeType::I32 => Value::new_int(ctx.clone(), read!(i32)),
            NativeType::U8 => Value::new_int(ctx.clone(), read!(u8) as i32),
            NativeType::U16 => Value::new_int(ctx.clone(), read!(u16) as i32),
            NativeType::U32 => Value::new_float(ctx.clone(), read!(u32) as f64),
            NativeType::I64 => {
                Value::from_big_int(rquickjs::BigInt::from_i64(ctx.clone(), read!(i64))?)
            }
            NativeType::U64 => {
                Value::from_big_int(rquickjs::BigInt::from_u64(ctx.clone(), read!(u64))?)
            }
            NativeType::Isize => Value::from_big_int(rquickjs::BigInt::from_i64(
                ctx.clone(),
                read!(isize) as i64,
            )?),
            NativeType::Usize => Value::from_big_int(rquickjs::BigInt::from_u64(
                ctx.clone(),
                read!(usize) as u64,
            )?),
            NativeType::F32 => Value::new_float(ctx.clone(), read!(f32) as f64),
            NativeType::F64 => Value::new_float(ctx.clone(), read!(f64)),
            NativeType::Pointer => {
                let p = read!(*mut c_void);
                if p.is_null() {
                    Value::new_null(ctx.clone())
                } else {
                    Value::from_big_int(rquickjs::BigInt::from_u64(ctx.clone(), p as usize as u64)?)
                }
            }
            NativeType::String => {
                let ptr = read!(*const c_char);
                if ptr.is_null() {
                    Value::new_null(ctx.clone())
                } else {
                    // The native caller must supply a valid NUL-terminated string.
                    let text = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
                    Value::from_string(rquickjs::String::from_str(ctx.clone(), &text)?)
                }
            }
            NativeType::Struct(spec) => unsafe { memory::from_struct(ctx, spec, p.cast())? },
            NativeType::Void => unreachable!(),
        };
        js_args.push_arg(v)?;
    }
    let value: Value = data.function.call_arg(js_args)?;
    if matches!(data.result, NativeType::Void) {
        return Ok(());
    }
    if let NativeType::Struct(spec) = &data.result {
        let owner = if let Ok(pointer) = Class::<memory::Pointer>::from_value(&value) {
            pointer.try_borrow()?.owner.clone()
        } else if let Ok(pointer) = Class::<memory::UnsafePointer>::from_value(&value) {
            pointer.try_borrow()?.owner.clone()
        } else {
            return Err(Exception::throw_type(
                ctx,
                "Callback struct result requires a Pointer or UnsafePointer",
            ));
        };
        let mut snapshot = structure::StructBytes::new(ctx, spec.size)?;
        let mut guard = memory::try_lock(ctx, &owner)?;
        let source = guard
            .as_mut()
            .ok_or_else(|| Exception::throw_type(ctx, "Pointer is closed or freed"))?;
        if source.len() < spec.size {
            return Err(Exception::throw_range(
                ctx,
                "Pointer is too small for callback struct result",
            ));
        }
        // The initialized snapshot is independent of both source and native result.
        unsafe {
            spec.copy_fields(source.as_mut_ptr(), snapshot.as_mut_ptr());
            ptr::write_bytes(result.cast::<u8>(), 0, spec.size);
            spec.copy_fields(snapshot.as_ptr(), result.cast());
        }
        return Ok(());
    }
    if matches!(data.result, NativeType::String) && value.is_null() {
        unsafe { result.cast::<*const c_char>().write(ptr::null()) };
        return Ok(());
    }
    let value = argument(ctx, value, &data.result)?;
    macro_rules! write {
        ($t:ty, $v:expr) => {
            unsafe { result.cast::<$t>().write($v) }
        };
    }
    match value {
        Argument::I8(v) => write!(isize, v as isize),
        Argument::I16(v) => write!(isize, v as isize),
        Argument::I32(v) => write!(isize, v as isize),
        Argument::I64(v) => write!(i64, v),
        Argument::U8(v) => write!(usize, v as usize),
        Argument::U16(v) => write!(usize, v as usize),
        Argument::U32(v) => write!(usize, v as usize),
        Argument::U64(v) => write!(u64, v),
        Argument::Usize(v) => write!(usize, v),
        Argument::Isize(v) => write!(isize, v),
        Argument::F32(v) => write!(f32, v),
        Argument::F64(v) => write!(f64, v),
        Argument::Pointer(v) => write!(*mut c_void, v),
        Argument::String { ptr, _value } => {
            let mut strings = data.strings.borrow_mut();
            strings
                .try_reserve(1)
                .map_err(|_| Exception::throw_range(ctx, "Callback string allocation failed"))?;
            strings.push(_value);
            write!(*const c_char, ptr);
        }
        _ => {
            return Err(Exception::throw_type(
                ctx,
                "Callback pointer result must be a raw address or null",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistent_callbacks_are_rooted_and_released_with_the_runtime() {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            init(&ctx).unwrap();
            let function: Function = ctx.eval("() => globalThis.callbackCycle").unwrap();
            let result =
                Value::from_string(rquickjs::String::from_str(ctx.clone(), "void").unwrap());
            let callback = persistent(ctx.clone(), function, vec![], result, false, false).unwrap();
            ctx.globals()
                .set("callbackCycle", callback.clone())
                .unwrap();
            drop(callback);
            ctx.run_gc();
            assert_eq!(
                ctx.userdata::<PersistentRegistry>()
                    .unwrap()
                    .callbacks
                    .borrow()
                    .len(),
                1
            );
        });
        // Dropping the runtime must release the registry and its JS roots,
        // including a callback closure that refers back to the global object.
        drop(context);
        drop(runtime);
    }

    #[test]
    fn persistent_callbacks_require_an_active_call_on_their_own_runtime() {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        let other_runtime = rquickjs::Runtime::new().unwrap();
        let other_context = rquickjs::Context::full(&other_runtime).unwrap();
        context.with(|ctx| {
            let function: Function = ctx.eval("() => 17").unwrap();
            let result =
                Value::from_string(rquickjs::String::from_str(ctx.clone(), "i32").unwrap());
            let callback = persistent(ctx.clone(), function, vec![], result, false, false).unwrap();
            let code = callback.try_borrow().unwrap().code(&ctx).unwrap();
            // The closure remains rooted in this runtime's userdata.
            let invoke: unsafe extern "C" fn() -> i32 = unsafe { std::mem::transmute(code) };

            assert_eq!(unsafe { invoke() }, 0);
            assert!(PersistentCalls::snapshot(&ctx).is_err());
            let _ = ctx.catch();

            other_context.with(|other_ctx| {
                let other = PersistentCalls::snapshot(&other_ctx).unwrap();
                let _guard = other.enter(&other_ctx);
                assert_eq!(unsafe { invoke() }, 0);
            });
            assert!(PersistentCalls::snapshot(&ctx).is_err());
            let _ = ctx.catch();

            let calls = PersistentCalls::snapshot(&ctx).unwrap();
            {
                let _guard = calls.enter(&ctx);
                assert_eq!(unsafe { invoke() }, 17);
            }
            let mut exception = None;
            calls.collect_errors(&ctx, &mut exception);
            assert!(exception.is_none());
            callback
                .try_borrow_mut()
                .unwrap()
                .close(ctx.clone())
                .unwrap();
        });
    }

    #[test]
    fn thread_safe_callbacks_require_an_async_runtime() {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        context.with(|ctx| {
            let function: Function = ctx.eval("() => {}").unwrap();
            let result =
                Value::from_string(rquickjs::String::from_str(ctx.clone(), "void").unwrap());
            assert!(persistent(ctx.clone(), function, vec![], result, true, false).is_err());
            let _ = ctx.catch();
        });
    }

    #[tokio::test(flavor = "current_thread")]
    async fn runtime_teardown_cancels_pending_thread_safe_dispatch() {
        let runtime = rquickjs::AsyncRuntime::new().unwrap();
        let context = rquickjs::AsyncContext::full(&runtime).await.unwrap();
        context
            .with(|ctx| {
                enable_async(&ctx).unwrap();
                let function: Function = ctx.eval("() => globalThis.callbackCycle").unwrap();
                let result =
                    Value::from_string(rquickjs::String::from_str(ctx.clone(), "void").unwrap());
                let callback =
                    persistent(ctx.clone(), function, vec![], result, true, false).unwrap();
                ctx.globals()
                    .set("callbackCycle", callback.clone())
                    .unwrap();
                let promise = callback
                    .try_borrow()
                    .unwrap()
                    .dispatch_next(ctx.clone())
                    .unwrap();
                drop(promise);
                ctx.run_gc();
            })
            .await;
        // Poll once so the dispatch is actually parked on the native queue.
        let _ = runtime.execute_pending_job().await.unwrap();
        drop(context);
        drop(runtime);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn runtime_teardown_cancels_automatic_dispatch() {
        let runtime = rquickjs::AsyncRuntime::new().unwrap();
        let context = rquickjs::AsyncContext::full(&runtime).await.unwrap();
        context
            .with(|ctx| {
                enable_async(&ctx).unwrap();
                let function: Function = ctx.eval("() => globalThis.callbackCycle").unwrap();
                let result =
                    Value::from_string(rquickjs::String::from_str(ctx.clone(), "void").unwrap());
                let callback =
                    persistent(ctx.clone(), function, vec![], result, true, true).unwrap();
                ctx.globals().set("callbackCycle", callback).unwrap();
                ctx.run_gc();
            })
            .await;
        let _ = runtime.execute_pending_job().await.unwrap();
        drop(context);
        drop(runtime);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn thread_safe_dispatch_works_across_contexts_of_one_runtime() {
        let runtime = rquickjs::AsyncRuntime::new().unwrap();
        let first = rquickjs::AsyncContext::full(&runtime).await.unwrap();
        let second = rquickjs::AsyncContext::full(&runtime).await.unwrap();
        let code = first
            .with(|ctx| {
                enable_async(&ctx).unwrap();
                let function: Function = ctx
                    .eval("globalThis.received = 0; value => { globalThis.received = value; }")
                    .unwrap();
                let parameter =
                    Value::from_string(rquickjs::String::from_str(ctx.clone(), "i32").unwrap());
                let result =
                    Value::from_string(rquickjs::String::from_str(ctx.clone(), "void").unwrap());
                let callback =
                    persistent(ctx.clone(), function, vec![parameter], result, true, false)
                        .unwrap();
                let code = callback.try_borrow().unwrap().code(&ctx).unwrap() as usize;
                code
            })
            .await;
        second
            .async_with(async |ctx| {
                let callback = ctx
                    .userdata::<PersistentRegistry>()
                    .unwrap()
                    .callbacks
                    .borrow()
                    .values()
                    .next()
                    .unwrap()
                    .clone();
                let promise = callback
                    .try_borrow()
                    .unwrap()
                    .dispatch_next(ctx.clone())
                    .unwrap();
                let invoke: unsafe extern "C" fn(i32) = unsafe { std::mem::transmute(code) };
                unsafe { invoke(42) };
                promise.into_future::<()>().await.unwrap();
                callback.try_borrow_mut().unwrap().close(ctx).unwrap();
            })
            .await;
        first
            .with(|ctx| assert_eq!(ctx.globals().get::<_, i32>("received").unwrap(), 42))
            .await;
    }
}
