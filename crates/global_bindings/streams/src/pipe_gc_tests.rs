use rquickjs::{Context, Runtime};

#[test]
fn pending_pipe_cycles_are_collectible() {
    for script in [
        "new ReadableStream().pipeTo(new WritableStream());",
        "new ReadableStream().pipeTo(new WritableStream(undefined, {highWaterMark: 0}));",
        "new ReadableStream().pipeThrough({readable: new ReadableStream(), writable: new WritableStream()});",
        "new ReadableStream().pipeThrough(new TransformStream());",
        "const ac = new AbortController(); new ReadableStream().pipeTo(new WritableStream(), {signal: ac.signal});",
        "const ac = new AbortController(); new ReadableStream().pipeTo(new WritableStream(undefined, {highWaterMark: 0}), {signal: ac.signal});",
        "const ac = new AbortController(); ac.abort('stop'); new ReadableStream().pipeTo(new WritableStream(), {signal: ac.signal}).catch(() => {});",
    ] {
        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            vole_global_events::init(&ctx).unwrap();
            super::init(&ctx).unwrap();
            ctx.eval::<(), _>(script).unwrap();
        });
        let mut jobs = 0;
        while runtime.is_job_pending() {
            runtime.execute_pending_job().unwrap();
            jobs += 1;
            assert!(jobs < 1_000, "pipe microtasks did not settle: {script}");
        }
        runtime.run_gc();
        drop(context);
        runtime.run_gc();
        // Unreachable pipes must not leave JS references alive at shutdown.
    }
}
