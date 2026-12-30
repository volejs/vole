use std::{
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

use rquickjs::{
    Class, Coerced, Ctx, Error, Exception, FromJs, Function, JsLifetime, Promise, Result, Value,
    class::{OwnedBorrow, Trace},
    prelude::This,
};
use vole_core::{
    option::Undefined,
    promise::{PromisePrimordials, ResolveablePromise, promise_resolved_with},
};

use crate::{
    readable::{
        controller::ReadableStreamControllerOwned,
        default_reader::{
            ReadableStreamDefaultReader, ReadableStreamDefaultReaderOwned,
            ReadableStreamReadRequest,
        },
        objects::{
            ReadableStreamClassObjects, ReadableStreamDefaultReaderObjects, ReadableStreamObjects,
        },
        reader::ReadableStreamReaderClass,
        stream::{ReadableStream, ReadableStreamOwned, ReadableStreamState},
    },
    utils::ValueOrUndefined,
    writable::{
        WritableStream, WritableStreamClassObjects, WritableStreamDefaultWriter,
        WritableStreamDefaultWriterOwned, WritableStreamObjects, WritableStreamOwned,
        WritableStreamState,
    },
};
use vole_global_events::AbortSignalRef as AbortSignal;

use crate::utils::traced_promise::{
    CallbackAction, traced_callback, upon_promise, upon_promise_fulfilment,
};

struct ShutdownAction<'js, T> {
    state: T,
    action: fn(Ctx<'js>, T) -> Result<Promise<'js>>,
}
impl<'js, T: Trace<'js>> Trace<'js> for ShutdownAction<'js, T> {
    fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
        self.state.trace(tracer);
    }
}

#[rquickjs::class]
#[derive(Trace, JsLifetime)]
struct CurrentWriteState<'js> {
    promise: Promise<'js>,
}
#[derive(Clone, JsLifetime)]
struct CurrentWrite<'js>(Class<'js, CurrentWriteState<'js>>);
impl<'js> Trace<'js> for CurrentWrite<'js> {
    fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
        self.0.trace(tracer);
    }
}
impl<'js> CurrentWrite<'js> {
    fn get(&self) -> Promise<'js> {
        self.0.borrow().promise.clone()
    }
    fn replace(&self, promise: Promise<'js>) {
        self.0.borrow_mut().promise = promise;
    }
}
#[rquickjs::class]
#[derive(Trace, JsLifetime)]
struct AbortCallbackSlot<'js> {
    function: Option<Function<'js>>,
}
impl<'js> Trace<'js> for PipeTo<'js> {
    fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
        self.source_objects.trace(tracer);
        self.dest_objects.trace(tracer);
        self.current_write.trace(tracer);
        self.signal.trace(tracer);
        self.abort_callback.trace(tracer);
        self.promise.trace(tracer);
        self.promise_primordials.trace(tracer);
    }
}

impl<'js> ReadableStream<'js> {
    pub(super) fn readable_stream_pipe_to(
        ctx: Ctx<'js>,
        source: ReadableStreamOwned<'js>,
        dest: WritableStreamOwned<'js>,
        prevent_close: bool,
        prevent_abort: bool,
        prevent_cancel: bool,
        signal: Option<AbortSignal<'js>>,
    ) -> Result<Promise<'js>> {
        let (source_error, source_closed) = match source.state {
            ReadableStreamState::Errored(ref error) => (Some(error.clone()), false),
            ReadableStreamState::Closed => (None, true),
            _ => (None, false),
        };
        let dest_error = dest.stored_error();
        let dest_closing = dest.writable_stream_close_queued_or_in_flight()
            || matches!(dest.state, WritableStreamState::Closed);
        let source_controller = source.controller.clone();
        let dest_controller = dest
            .controller
            .clone()
            .expect("pipeTo destination has a controller");
        let (mut source, reader) =
            ReadableStreamReaderClass::acquire_readable_stream_default_reader(ctx.clone(), source)?;
        let source_closed_promise = reader.borrow().generic.closed_promise.promise.clone();
        let (dest, writer) =
            WritableStreamDefaultWriter::acquire_writable_stream_default_writer(&ctx, dest)?;
        let dest_closed_promise = writer.borrow().closed_promise.promise.clone();
        source.disturbed = true;
        let primordials = source.promise_primordials.clone();
        let type_error = source.constructor_type_error.clone();
        let current_write = CurrentWrite(Class::instance(
            ctx.clone(),
            CurrentWriteState {
                promise: primordials.promise_resolved_with_undefined.clone(),
            },
        )?);
        let pipe_to = PipeTo {
            source_objects: ReadableStreamClassObjects {
                stream: source.into_inner(),
                controller: source_controller,
                reader,
            },
            dest_objects: WritableStreamClassObjects {
                stream: dest.into_inner(),
                controller: dest_controller,
                writer,
            },
            current_write,
            shutting_down: Rc::new(AtomicBool::new(false)),
            signal,
            abort_callback: Class::instance(ctx.clone(), AbortCallbackSlot { function: None })?,
            promise: ResolveablePromise::new(&ctx)?,
            prevent_close,
            promise_primordials: primordials,
        };

        if let Some(signal) = &pipe_to.signal {
            let callback = traced_callback(
                &ctx,
                (
                    pipe_to.clone(),
                    signal.clone(),
                    prevent_abort,
                    prevent_cancel,
                ),
                |ctx, (pipe_to, signal, prevent_abort, prevent_cancel), _: Value<'js>| {
                    let error = signal.reason(&ctx)?;
                    pipe_to.shutdown_with_action(
                        ctx,
                        (
                            pipe_to.clone(),
                            error.clone(),
                            prevent_abort,
                            prevent_cancel,
                        ),
                        |ctx, (pipe_to, error, prevent_abort, prevent_cancel)| {
                            let mut actions = Vec::new();
                            if !prevent_abort {
                                let dest =
                                    WritableStreamObjects::from_class(pipe_to.dest_objects.clone());
                                let promise =
                                    if matches!(dest.stream.state, WritableStreamState::Writable) {
                                        WritableStream::writable_stream_abort(
                                            ctx.clone(),
                                            dest,
                                            Some(error.clone()),
                                        )?
                                        .0
                                    } else {
                                        dest.stream
                                            .promise_primordials
                                            .promise_resolved_with_undefined
                                            .clone()
                                    };
                                actions.push(promise);
                            }
                            if !prevent_cancel {
                                let source = ReadableStreamObjects::from_class(
                                    pipe_to.source_objects.clone(),
                                );
                                let promise =
                                    if matches!(source.stream.state, ReadableStreamState::Readable)
                                    {
                                        ReadableStream::readable_stream_cancel(
                                            ctx.clone(),
                                            source,
                                            error,
                                        )?
                                        .0
                                    } else {
                                        source
                                            .stream
                                            .promise_primordials
                                            .promise_resolved_with_undefined
                                            .clone()
                                    };
                                actions.push(promise);
                            }
                            pipe_to.promise_primordials.promise_all.call((
                                This(pipe_to.promise_primordials.promise_constructor.clone()),
                                actions,
                            ))
                        },
                        Some(error),
                    )
                },
            )?;
            if signal.aborted()? {
                callback.call::<_, ()>((Value::new_undefined(ctx.clone()),))?;
                return Ok(pipe_to.promise.promise);
            }
            pipe_to.abort_callback.borrow_mut().function = Some(callback.clone());
            signal.add_abort_listener(callback)?;
        }

        PipeTo::is_or_becomes_errored(
            ctx.clone(),
            source_error,
            source_closed_promise.clone(),
            (pipe_to.clone(), prevent_abort),
            |ctx, (pipe_to, prevent_abort), error| {
                if prevent_abort {
                    return pipe_to.shutdown(ctx, Some(error));
                }
                pipe_to.shutdown_with_action(
                    ctx,
                    (pipe_to.clone(), error.clone()),
                    |ctx, (pipe_to, error)| {
                        let dest = WritableStreamObjects::from_class(pipe_to.dest_objects);
                        Ok(WritableStream::writable_stream_abort(ctx, dest, Some(error))?.0)
                    },
                    Some(error),
                )
            },
        )?;
        PipeTo::is_or_becomes_errored(
            ctx.clone(),
            dest_error,
            dest_closed_promise,
            (pipe_to.clone(), prevent_cancel),
            |ctx, (pipe_to, prevent_cancel), error| {
                if prevent_cancel {
                    return pipe_to.shutdown(ctx, Some(error));
                }
                pipe_to.shutdown_with_action(
                    ctx,
                    (pipe_to.clone(), error.clone()),
                    |ctx, (pipe_to, error)| {
                        let source = ReadableStreamObjects::from_class(pipe_to.source_objects);
                        Ok(ReadableStream::readable_stream_cancel(ctx, source, error)?.0)
                    },
                    Some(error),
                )
            },
        )?;
        PipeTo::is_or_becomes_closed(
            ctx.clone(),
            source_closed,
            source_closed_promise,
            (pipe_to.clone(), prevent_close),
            |ctx, (pipe_to, prevent_close), ()| {
                if prevent_close {
                    return pipe_to.shutdown(ctx, None);
                }
                pipe_to.shutdown_with_action(ctx, pipe_to.clone(), |ctx, pipe_to| {
                    let dest = WritableStreamObjects::from_class(pipe_to.dest_objects);
                    WritableStreamDefaultWriter::writable_stream_default_writer_close_with_error_propagation(ctx, dest)
                }, None)
            },
        )?;
        if dest_closing {
            let error: Value = type_error.call((
                "the destination writable stream closed before all data could be piped to it",
            ))?;
            if prevent_cancel {
                pipe_to.shutdown(ctx.clone(), Some(error))?;
            } else {
                pipe_to.shutdown_with_action(
                    ctx.clone(),
                    (pipe_to.clone(), error.clone()),
                    |ctx, (pipe_to, error)| {
                        let source = ReadableStreamObjects::from_class(pipe_to.source_objects);
                        Ok(ReadableStream::readable_stream_cancel(ctx, source, error)?.0)
                    },
                    Some(error),
                )?;
            }
        }
        let promise = pipe_to.promise.promise.clone();
        pipe_to.pipe_loop(ctx)?.set_is_handled()?;
        Ok(promise)
    }
}

#[derive(Clone)]
struct PipeTo<'js> {
    source_objects: ReadableStreamClassObjects<
        'js,
        ReadableStreamControllerOwned<'js>,
        ReadableStreamDefaultReaderOwned<'js>,
    >,
    dest_objects: WritableStreamClassObjects<'js, WritableStreamDefaultWriterOwned<'js>>,
    current_write: CurrentWrite<'js>,
    shutting_down: Rc<AtomicBool>,
    signal: Option<AbortSignal<'js>>,
    abort_callback: Class<'js, AbortCallbackSlot<'js>>,
    promise: ResolveablePromise<'js>,
    prevent_close: bool,
    promise_primordials: PromisePrimordials<'js>,
}

impl<'js> PipeTo<'js> {
    fn pipe_loop(self, ctx: Ctx<'js>) -> Result<ResolveablePromise<'js>> {
        let promise = ResolveablePromise::new(&ctx)?;
        self.next(ctx, false, promise.clone())?;
        Ok(promise)
    }

    fn next(&self, ctx: Ctx<'js>, done: bool, promise: ResolveablePromise<'js>) -> Result<()> {
        if done {
            if !self.shutting_down.load(Ordering::Acquire) {
                if self.prevent_close {
                    self.shutdown(ctx.clone(), None)?;
                } else {
                    self.shutdown_with_action(ctx.clone(), self.clone(), |ctx, pipe_to| {
                        let dest = WritableStreamObjects::from_class(pipe_to.dest_objects);
                        WritableStreamDefaultWriter::writable_stream_default_writer_close_with_error_propagation(ctx, dest)
                    }, None)?;
                }
            }
            promise.resolve_undefined()?;
        } else {
            let step = self.pipe_step(ctx.clone())?;
            upon_promise(
                ctx,
                step,
                (self.clone(), promise),
                |ctx, (pipe_to, promise), result| match result {
                    Ok(done) => pipe_to.next(ctx, done, promise),
                    Err(error) => promise.reject(error),
                },
            )?;
        }
        Ok(())
    }

    fn pipe_step(&self, ctx: Ctx<'js>) -> Result<Promise<'js>> {
        if self.shutting_down.load(Ordering::Acquire) {
            return promise_resolved_with(
                &ctx,
                &self.promise_primordials,
                Ok(Value::new_bool(ctx.clone(), true)),
            );
        }
        let ready = self
            .dest_objects
            .writer
            .borrow()
            .ready_promise
            .promise
            .clone();
        upon_promise_fulfilment(
            ctx,
            ready,
            (
                self.current_write.clone(),
                self.source_objects.clone(),
                self.dest_objects.clone(),
            ),
            |ctx, (current_write, source_objects, dest_objects), ()| {
                let read_promise = ResolveablePromise::new(&ctx)?;
                struct ReadRequest<'js> {
                    dest_objects:
                        WritableStreamClassObjects<'js, WritableStreamDefaultWriterOwned<'js>>,
                    current_write: CurrentWrite<'js>,
                    read_promise: ResolveablePromise<'js>,
                }
                impl<'js> Trace<'js> for ReadRequest<'js> {
                    fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
                        self.dest_objects.trace(tracer);
                        self.current_write.trace(tracer);
                        self.read_promise.trace(tracer);
                    }
                }
                impl<'js> ReadableStreamReadRequest<'js> for ReadRequest<'js> {
                    fn chunk_steps(
                        &self,
                        objects: ReadableStreamDefaultReaderObjects<'js>,
                        chunk: Value<'js>,
                    ) -> Result<ReadableStreamDefaultReaderObjects<'js>> {
                        let ctx = chunk.ctx().clone();
                        let source = objects.into_inner();
                        let ready = self
                            .dest_objects
                            .stream
                            .borrow()
                            .promise_primordials
                            .promise_resolved_with_undefined
                            .clone();
                        // Enqueue must not synchronously execute the sink's write
                        // algorithm. Keep all deferred captures visible to GC.
                        upon_promise_fulfilment(
                            ctx,
                            ready,
                            (
                                self.dest_objects.clone(),
                                self.current_write.clone(),
                                self.read_promise.clone(),
                                chunk,
                            ),
                            |ctx, (dest, current_write, read_promise, chunk), ()| {
                                let dest = WritableStreamObjects::from_class(dest);
                                let write = WritableStreamDefaultWriter::writable_stream_default_writer_write(
                                    ctx.clone(), dest, chunk,
                                )?;
                                let write: Promise = write.catch()?.call((
                                    This(write.clone()),
                                    Function::new(ctx.clone(), || {})?,
                                ))?;
                                current_write.replace(write);
                                read_promise.resolve(Value::new_bool(ctx, false))
                            },
                        )?;
                        Ok(ReadableStreamObjects::from_class(source))
                    }
                    fn close_steps(
                        &self,
                        ctx: &Ctx<'js>,
                        objects: ReadableStreamDefaultReaderObjects<'js>,
                    ) -> Result<ReadableStreamDefaultReaderObjects<'js>> {
                        self.read_promise
                            .resolve(Value::new_bool(ctx.clone(), true))?;
                        Ok(objects)
                    }
                    fn error_steps(
                        &self,
                        objects: ReadableStreamDefaultReaderObjects<'js>,
                        reason: Value<'js>,
                    ) -> Result<ReadableStreamDefaultReaderObjects<'js>> {
                        self.read_promise.reject(reason)?;
                        Ok(objects)
                    }
                }
                let result = read_promise.promise.clone();
                ReadableStreamDefaultReader::readable_stream_default_reader_read(
                    &ctx,
                    ReadableStreamObjects::from_class(source_objects),
                    ReadRequest {
                        current_write,
                        dest_objects,
                        read_promise,
                    },
                )?;
                Ok(result)
            },
        )
    }

    fn is_or_becomes_errored<T: Trace<'js> + 'js>(
        ctx: Ctx<'js>,
        error: Option<Value<'js>>,
        promise: Promise<'js>,
        state: T,
        action: fn(Ctx<'js>, T, Value<'js>) -> Result<()>,
    ) -> Result<()> {
        if let Some(error) = error {
            return action(ctx, state, error);
        }
        upon_promise(
            ctx,
            promise,
            CallbackAction { state, action },
            |ctx, callback, result: std::result::Result<(), Value<'js>>| match result {
                Ok(()) => Ok(()),
                Err(error) => (callback.action)(ctx, callback.state, error),
            },
        )?;
        Ok(())
    }

    fn is_or_becomes_closed<T: Trace<'js> + 'js>(
        ctx: Ctx<'js>,
        closed: bool,
        promise: Promise<'js>,
        state: T,
        action: fn(Ctx<'js>, T, ()) -> Result<()>,
    ) -> Result<()> {
        if closed {
            action(ctx, state, ())?;
        } else {
            upon_promise_fulfilment(ctx, promise, state, action)?;
        }
        Ok(())
    }

    fn shutdown_with_action<T: Trace<'js> + 'js>(
        &self,
        ctx: Ctx<'js>,
        state: T,
        action: fn(Ctx<'js>, T) -> Result<Promise<'js>>,
        error: Option<Value<'js>>,
    ) -> Result<()> {
        if self.shutting_down.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let writable = {
            let dest = OwnedBorrow::from_class(self.dest_objects.stream.clone());
            matches!(dest.state, WritableStreamState::Writable)
                && !dest.writable_stream_close_queued_or_in_flight()
        };
        let state = (self.clone(), ShutdownAction { state, action }, error);
        if writable {
            let waiting = Self::wait_for_writes_to_finish(ctx.clone(), self.current_write.clone())?;
            upon_promise_fulfilment(ctx, waiting, state, |ctx, (pipe_to, action, error), ()| {
                Self::perform_shutdown_action(ctx, pipe_to, action, error)
            })?;
        } else {
            Self::perform_shutdown_action(ctx, state.0, state.1, state.2)?;
        }
        Ok(())
    }

    fn perform_shutdown_action<T: Trace<'js> + 'js>(
        ctx: Ctx<'js>,
        pipe_to: Self,
        action: ShutdownAction<'js, T>,
        error: Option<Value<'js>>,
    ) -> Result<()> {
        let promise = (action.action)(ctx.clone(), action.state)?;
        upon_promise(
            ctx,
            promise,
            (pipe_to, error),
            |ctx, (pipe_to, error), result: std::result::Result<(), Value<'js>>| match result {
                Ok(()) => pipe_to.finalize(ctx, error),
                Err(error) => pipe_to.finalize(ctx, Some(error)),
            },
        )?;
        Ok(())
    }

    fn shutdown(&self, ctx: Ctx<'js>, error: Option<Value<'js>>) -> Result<()> {
        if self.shutting_down.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let writable = {
            let dest = OwnedBorrow::from_class(self.dest_objects.stream.clone());
            matches!(dest.state, WritableStreamState::Writable)
                && !dest.writable_stream_close_queued_or_in_flight()
        };
        if writable {
            let waiting = Self::wait_for_writes_to_finish(ctx.clone(), self.current_write.clone())?;
            upon_promise_fulfilment(
                ctx,
                waiting,
                (self.clone(), error),
                |ctx, (pipe_to, error), ()| pipe_to.finalize(ctx, error),
            )?;
        } else {
            self.finalize(ctx, error)?;
        }
        Ok(())
    }

    fn wait_for_writes_to_finish(
        ctx: Ctx<'js>,
        current_write: CurrentWrite<'js>,
    ) -> Result<Promise<'js>> {
        let old = current_write.get();
        upon_promise_fulfilment(
            ctx,
            old.clone(),
            (old, current_write),
            |ctx, (old, current), ()| {
                if !old.eq(&current.get()) {
                    Ok(Undefined(Some(Self::wait_for_writes_to_finish(
                        ctx, current,
                    )?)))
                } else {
                    Ok(Undefined(None))
                }
            },
        )
    }

    fn finalize(&self, _ctx: Ctx<'js>, error: Option<Value<'js>>) -> Result<()> {
        let source = ReadableStreamObjects::from_class(self.source_objects.clone());
        let dest = WritableStreamObjects::from_class(self.dest_objects.clone());
        WritableStreamDefaultWriter::writable_stream_default_writer_release(dest)?;
        ReadableStreamDefaultReader::readable_stream_default_reader_release(source)?;
        let callback = self.abort_callback.borrow_mut().function.take();
        if let (Some(signal), Some(callback)) = (&self.signal, callback) {
            signal.remove_abort_listener(callback)?;
        }
        if let Some(error) = error {
            self.promise.reject(error)
        } else {
            self.promise.resolve_undefined()
        }
    }
}

#[derive(Default)]
pub struct StreamPipeOptions<'js> {
    pub prevent_close: bool,
    pub prevent_abort: bool,
    pub prevent_cancel: bool,
    pub signal: Option<AbortSignal<'js>>,
}

impl<'js> FromJs<'js> for StreamPipeOptions<'js> {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
        let ty_name = value.type_name();
        let obj = value
            .as_object()
            .ok_or(Error::new_from_js(ty_name, "Object"))?;

        let get_bool = |key| {
            Result::Ok(
                obj.get_value_or_undefined::<_, Coerced<bool>>(key)?
                    .map(|b| b.0)
                    .unwrap_or(false),
            ) // missing is treated as false
        };

        let prevent_abort = get_bool("preventAbort")?;
        let prevent_cancel = get_bool("preventCancel")?;
        let prevent_close = get_bool("preventClose")?;

        let signal = match obj.get_value_or_undefined::<_, Value<'js>>("signal")? {
            Some(signal) => {
                // StreamPipeOptions requires an AbortSignal's native slots,
                // not an object that merely inherits its prototype.
                if signal
                    .as_object()
                    .and_then(Class::<vole_global_events::AbortSignal>::from_object)
                    .is_none()
                {
                    return Err(Exception::throw_type(ctx, "signal must be an AbortSignal"));
                }
                Some(AbortSignal::from_value(ctx, signal)?)
            }
            None => None,
        };

        Ok(Self {
            prevent_close,
            prevent_abort,
            prevent_cancel,
            signal,
        })
    }
}
