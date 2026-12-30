use rquickjs::{Context, Runtime};

fn drain_jobs(runtime: &Runtime) {
    let mut jobs = 0;
    while runtime.is_job_pending() {
        runtime.execute_pending_job().unwrap();
        jobs += 1;
        assert!(jobs < 1_000, "controller microtasks did not settle");
    }
}

#[test]
fn pending_controller_callbacks_are_collectible() {
    for script in [
        "new TransformStream({start() {return new Promise(() => {});}});",
        "new TransformStream().writable.getWriter().write('backpressured');",
        "new TransformStream({transform() {return new Promise(() => {});}}, undefined, {highWaterMark: 1}).writable.getWriter().write('pending');",
        "new TransformStream({flush() {return new Promise(() => {});}}).writable.getWriter().close();",
        "new TransformStream({cancel() {return new Promise(() => {});}}).readable.cancel();",
        "new TransformStream({cancel() {return new Promise(() => {});}}).writable.abort();",
        "try {new TransformStream({start() {throw new Error('start');}});} catch {}",
        "new ReadableStream({start() {return new Promise(() => {});}});",
        "new ReadableStream({pull() {return new Promise(() => {});}});",
        "new WritableStream({start() {return new Promise(() => {});}});",
        "new WritableStream({write() {return new Promise(() => {});}}).getWriter().write('pending');",
        "new WritableStream({close() {return new Promise(() => {});}}).getWriter().close();",
    ] {
        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            vole_global_events::init(&ctx).unwrap();
            super::init(&ctx).unwrap();
            ctx.eval::<(), _>(script).unwrap();
        });
        drain_jobs(&runtime);
        runtime.run_gc();
        drop(context);
        runtime.run_gc();
    }
}

#[test]
fn releasing_a_reader_rejects_reads_before_replacement() {
    let runtime = Runtime::new().unwrap();
    let context = Context::full(&runtime).unwrap();
    context.with(|ctx| {
        vole_global_events::init(&ctx).unwrap();
        super::init(&ctx).unwrap();
        ctx.eval::<(), _>(
            r#"
            let controller;
            let released = false;
            let replacementRead = false;
            const stream = new ReadableStream({start(c) {controller = c;}});
            const first = stream.getReader();
            first.read().catch(error => {released = error instanceof TypeError;});
            first.releaseLock();
            controller.enqueue('replacement');
            const second = stream.getReader();
            second.read().then(result => {replacementRead = result.value === 'replacement' && !result.done;});
            second.releaseLock();
            "#,
        )
        .unwrap();
    });
    drain_jobs(&runtime);
    context.with(|ctx| {
        assert!(ctx.eval::<bool, _>("released && replacementRead").unwrap());
    });
}
