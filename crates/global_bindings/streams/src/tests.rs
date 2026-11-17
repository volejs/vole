use rquickjs::{Context, Runtime};

#[test]
fn tee_cycles_are_collectible() {
    for script in [
        "new ReadableStream().tee();",
        "new ReadableStream({type: 'bytes'}).tee();",
        "new ReadableStream().tee()[0].getReader().read();",
        "new ReadableStream({type: 'bytes'}).tee()[0].getReader().read();",
        "new ReadableStream({type: 'bytes'}).tee()[0].getReader({mode: 'byob'}).read(new Uint8Array(8));",
        "const [a, b] = new ReadableStream({type: 'bytes'}).tee(); a.cancel('a'); b.cancel('b');",
        "new ReadableStream({type: 'bytes', start(c) {c.enqueue(new Uint8Array([1, 2]));}}).tee()[0].getReader().read();",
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
            assert!(jobs < 1_000, "tee microtasks did not settle: {script}");
        }
        runtime.run_gc();
        drop(context);
        runtime.run_gc();
        // Runtime destruction asserts if an untraced JS cycle survives.
    }
}
