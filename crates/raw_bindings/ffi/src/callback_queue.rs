//! Bounded cross-thread delivery for void callbacks with copied scalar arguments.
use std::{
    collections::VecDeque,
    ffi::c_void,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use rquickjs::{BigInt, Ctx, Exception, Function, Promise, Result, Value, function::Args};
use tokio::sync::Notify;

use super::NativeType;

const MAX_QUEUED_CALLS: usize = 1024;

#[derive(Clone, Copy)]
enum ScalarType {
    Bool,
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    Isize,
    Usize,
    F32,
    F64,
}

enum QueuedValue {
    Bool(bool),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F64(f64),
}

pub(super) struct CallbackQueue {
    types: Vec<ScalarType>,
    values: Mutex<VecDeque<Vec<QueuedValue>>>,
    closed: AtomicBool,
    waiting: AtomicBool,
    dropped: AtomicUsize,
    notify: Notify,
}

impl CallbackQueue {
    pub(super) fn new(
        ctx: &Ctx<'_>,
        types: &[NativeType],
        result: &NativeType,
    ) -> Result<Arc<Self>> {
        if !matches!(result, NativeType::Void) {
            return Err(Exception::throw_type(
                ctx,
                "Thread-safe callbacks require a void result",
            ));
        }
        let types = types
            .iter()
            .map(|ty| {
                Ok(match ty {
                    NativeType::Bool => ScalarType::Bool,
                    NativeType::I8 => ScalarType::I8,
                    NativeType::I16 => ScalarType::I16,
                    NativeType::I32 => ScalarType::I32,
                    NativeType::I64 => ScalarType::I64,
                    NativeType::U8 => ScalarType::U8,
                    NativeType::U16 => ScalarType::U16,
                    NativeType::U32 => ScalarType::U32,
                    NativeType::U64 => ScalarType::U64,
                    NativeType::Isize => ScalarType::Isize,
                    NativeType::Usize => ScalarType::Usize,
                    NativeType::F32 => ScalarType::F32,
                    NativeType::F64 => ScalarType::F64,
                    _ => {
                        return Err(Exception::throw_type(
                            ctx,
                            "Thread-safe callback arguments must be scalar values",
                        ));
                    }
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Arc::new(Self {
            types,
            values: Mutex::new(VecDeque::new()),
            closed: AtomicBool::new(false),
            waiting: AtomicBool::new(false),
            dropped: AtomicUsize::new(0),
            notify: Notify::new(),
        }))
    }

    /// Called from arbitrary native threads; never accesses QuickJS.
    pub(super) unsafe fn enqueue(&self, args: *mut *mut c_void) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let mut values = Vec::new();
        if values.try_reserve_exact(self.types.len()).is_err() {
            self.drop_call();
            return;
        }
        for (index, ty) in self.types.iter().enumerate() {
            // The caller must supply the declared C signature and valid argument storage.
            let ptr = unsafe { *args.add(index) };
            macro_rules! read {
                ($ty:ty) => {
                    unsafe { ptr::read_unaligned(ptr.cast::<$ty>()) }
                };
            }
            let value = match ty {
                ScalarType::Bool => QueuedValue::Bool(read!(u8) != 0),
                ScalarType::I8 => QueuedValue::I32(read!(i8) as i32),
                ScalarType::I16 => QueuedValue::I32(read!(i16) as i32),
                ScalarType::I32 => QueuedValue::I32(read!(i32)),
                ScalarType::I64 => QueuedValue::I64(read!(i64)),
                ScalarType::U8 => QueuedValue::U32(read!(u8) as u32),
                ScalarType::U16 => QueuedValue::U32(read!(u16) as u32),
                ScalarType::U32 => QueuedValue::U32(read!(u32)),
                ScalarType::U64 => QueuedValue::U64(read!(u64)),
                ScalarType::Isize => QueuedValue::I64(read!(isize) as i64),
                ScalarType::Usize => QueuedValue::U64(read!(usize) as u64),
                ScalarType::F32 => QueuedValue::F64(read!(f32) as f64),
                ScalarType::F64 => QueuedValue::F64(read!(f64)),
            };
            values.push(value);
        }
        // Queue operations never call JS while holding this lock. Waiting here
        // avoids losing a notification merely because the consumer is polling.
        let Ok(mut queue) = self.values.lock() else {
            self.drop_call();
            return;
        };
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        if queue.len() >= MAX_QUEUED_CALLS || queue.try_reserve(1).is_err() {
            self.drop_call();
            return;
        }
        queue.push_back(values);
        drop(queue);
        self.notify.notify_one();
    }

    pub(super) fn drop_call(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn dropped(&self) -> usize {
        self.dropped.load(Ordering::Relaxed)
    }

    pub(super) fn pending(&self, ctx: &Ctx<'_>) -> Result<usize> {
        Ok(self
            .values
            .lock()
            .map_err(|_| Exception::throw_type(ctx, "Callback queue is unavailable"))?
            .len())
    }

    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if let Ok(mut values) = self.values.lock() {
            values.clear();
        }
        self.notify.notify_one();
    }

    pub(super) async fn process_next<'js>(
        &self,
        ctx: &Ctx<'js>,
        function: &Function<'js>,
    ) -> Result<bool> {
        loop {
            let notified = self.notify.notified();
            let next = self
                .values
                .lock()
                .map_err(|_| Exception::throw_type(ctx, "Callback queue is unavailable"))?
                .pop_front();
            if let Some(values) = next {
                let mut args = Args::new(ctx.clone(), values.len());
                for value in values {
                    let js_value = match value {
                        QueuedValue::Bool(v) => Value::new_bool(ctx.clone(), v),
                        QueuedValue::I32(v) => Value::new_int(ctx.clone(), v),
                        QueuedValue::U32(v) => Value::new_float(ctx.clone(), v as f64),
                        QueuedValue::I64(v) => {
                            Value::from_big_int(BigInt::from_i64(ctx.clone(), v)?)
                        }
                        QueuedValue::U64(v) => {
                            Value::from_big_int(BigInt::from_u64(ctx.clone(), v)?)
                        }
                        QueuedValue::F64(v) => Value::new_float(ctx.clone(), v),
                    };
                    args.push_arg(js_value)?;
                }
                let _: Value = function.call_arg(args)?;
                return Ok(true);
            }
            if self.closed.load(Ordering::Acquire) {
                return Ok(false);
            }
            notified.await;
        }
    }

    pub(super) fn dispatch_next<'js>(
        self: Arc<Self>,
        ctx: Ctx<'js>,
        function: Function<'js>,
    ) -> Result<Promise<'js>> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Exception::throw_type(&ctx, "Persistent callback is closed"));
        }
        if self
            .waiting
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(Exception::throw_type(
                &ctx,
                "A callback dispatch is already pending",
            ));
        }
        let token = WaitToken(self.clone());
        let future_ctx = ctx.clone();
        Promise::wrap_future(&ctx, async move {
            let _token = token;
            if self.process_next(&future_ctx, &function).await? {
                Ok(())
            } else {
                Err(Exception::throw_type(
                    &future_ctx,
                    "Persistent callback is closed",
                ))
            }
        })
    }
}

struct WaitToken(Arc<CallbackQueue>);
impl Drop for WaitToken {
    fn drop(&mut self) {
        self.0.waiting.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_producers_copy_arguments_without_losing_calls() {
        let runtime = rquickjs::Runtime::new().unwrap();
        let context = rquickjs::Context::full(&runtime).unwrap();
        let queue = context.with(|ctx| {
            CallbackQueue::new(&ctx, &[NativeType::I32, NativeType::U64], &NativeType::Void)
                .unwrap()
        });
        let mut workers = Vec::new();
        for worker in 0..4 {
            let queue = queue.clone();
            workers.push(std::thread::spawn(move || {
                for index in 0..200 {
                    let mut value = worker * 200 + index;
                    let mut wide = 9_007_199_254_740_993u64 + value as u64;
                    let mut args = [
                        (&mut value as *mut i32).cast(),
                        (&mut wide as *mut u64).cast(),
                    ];
                    // Each argument is live for the duration of this synchronous enqueue.
                    unsafe { queue.enqueue(args.as_mut_ptr()) };
                }
            }));
        }
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(queue.dropped(), 0);
        let values = queue.values.lock().unwrap();
        assert_eq!(values.len(), 800);
        let mut seen = std::collections::HashSet::new();
        for value in values.iter() {
            let [QueuedValue::I32(value), QueuedValue::U64(wide)] = value.as_slice() else {
                panic!("unexpected queued values");
            };
            assert_eq!(*wide, 9_007_199_254_740_993u64 + *value as u64);
            assert!(seen.insert(*value));
        }
    }
}
