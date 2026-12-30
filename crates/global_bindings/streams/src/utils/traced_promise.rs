use rquickjs::{
    Class, Ctx, Exception, FromJs, Function, IntoJs, JsLifetime, Promise, Result, Value,
    class::Trace,
    prelude::{OnceFn, This},
};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use vole_core::{primordials::Primordial, promise::PromisePrimordials};

// Native promise closures must not own untraced JS references. A JS closure
// retains CallbackRoots; native closures hold only Weak pointers to its payload.
#[rquickjs::class]
struct CallbackRoots<'js> {
    state: Box<dyn Trace<'js> + 'js>,
}
unsafe impl<'js> JsLifetime<'js> for CallbackRoots<'js> {
    type Changed<'to> = CallbackRoots<'to>;
}
impl<'js> Trace<'js> for CallbackRoots<'js> {
    fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
        self.state.trace(tracer);
    }
}
struct CallbackPayload<T> {
    state: RefCell<Option<T>>,
}
struct PayloadRoot<T>(Rc<CallbackPayload<T>>);
impl<'js, T: Trace<'js>> Trace<'js> for PayloadRoot<T> {
    fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
        self.0.state.borrow().trace(tracer);
    }
}
pub(crate) struct CallbackAction<'js, T, I, O> {
    pub(crate) state: T,
    pub(crate) action: fn(Ctx<'js>, T, I) -> Result<O>,
}
impl<'js, T: Trace<'js>, I, O> Trace<'js> for CallbackAction<'js, T, I, O> {
    fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
        self.state.trace(tracer);
    }
}
fn callback_roots<'js, T: Trace<'js> + 'js>(
    ctx: &Ctx<'js>,
    state: T,
) -> Result<(Class<'js, CallbackRoots<'js>>, Rc<CallbackPayload<T>>)> {
    let payload = Rc::new(CallbackPayload {
        state: RefCell::new(Some(state)),
    });
    let roots = Class::instance(
        ctx.clone(),
        CallbackRoots {
            state: Box::new(PayloadRoot(payload.clone())),
        },
    )?;
    Ok((roots, payload))
}
fn bind_callback<'js, T: 'js, I: FromJs<'js> + 'js, O: IntoJs<'js> + 'js>(
    ctx: &Ctx<'js>,
    roots: Class<'js, CallbackRoots<'js>>,
    payload: Weak<CallbackPayload<T>>,
    action: fn(Ctx<'js>, T, I) -> Result<O>,
) -> Result<Function<'js>> {
    let invoke = Function::new(
        ctx.clone(),
        OnceFn::new(
            move |ctx: Ctx<'js>, _roots: Class<'js, CallbackRoots<'js>>, input: I| {
                let payload = payload.upgrade().ok_or_else(|| {
                    Exception::throw_internal(&ctx, "Missing pipe callback state")
                })?;
                let state = payload.state.borrow_mut().take().ok_or_else(|| {
                    Exception::throw_internal(&ctx, "Pipe callback invoked twice")
                })?;
                action(ctx, state, input)
            },
        ),
    )?;
    let bind: Function = ctx.eval("(callback, roots) => value => callback(roots, value)")?;
    bind.call((invoke, roots))
}
pub(crate) fn traced_callback<
    'js,
    T: Trace<'js> + 'js,
    I: FromJs<'js> + 'js,
    O: IntoJs<'js> + 'js,
>(
    ctx: &Ctx<'js>,
    state: T,
    action: fn(Ctx<'js>, T, I) -> Result<O>,
) -> Result<Function<'js>> {
    let (roots, payload) = callback_roots(ctx, state)?;
    bind_callback(ctx, roots, Rc::downgrade(&payload), action)
}
pub(crate) fn upon_promise<'js, T: Trace<'js> + 'js, I: FromJs<'js> + 'js, O: IntoJs<'js> + 'js>(
    ctx: Ctx<'js>,
    promise: Promise<'js>,
    state: T,
    action: fn(Ctx<'js>, T, std::result::Result<I, Value<'js>>) -> Result<O>,
) -> Result<Promise<'js>> {
    let (roots, payload) = callback_roots(&ctx, CallbackAction { state, action })?;
    let fulfilled = bind_callback(
        &ctx,
        roots.clone(),
        Rc::downgrade(&payload),
        |ctx, callback, input: I| (callback.action)(ctx, callback.state, Ok(input)),
    )?;
    let rejected = bind_callback(
        &ctx,
        roots,
        Rc::downgrade(&payload),
        |ctx, callback, error: Value<'js>| (callback.action)(ctx, callback.state, Err(error)),
    )?;
    let primordials = PromisePrimordials::get(&ctx)?;
    primordials
        .promise_prototype_then
        .call((This(promise), fulfilled, rejected))
}
pub(crate) fn upon_promise_fulfilment<
    'js,
    T: Trace<'js> + 'js,
    I: FromJs<'js> + 'js,
    O: IntoJs<'js> + 'js,
>(
    ctx: Ctx<'js>,
    promise: Promise<'js>,
    state: T,
    action: fn(Ctx<'js>, T, I) -> Result<O>,
) -> Result<Promise<'js>> {
    let fulfilled = traced_callback(&ctx, state, action)?;
    let primordials = PromisePrimordials::get(&ctx)?;
    primordials
        .promise_prototype_then
        .call((This(promise), fulfilled))
}
