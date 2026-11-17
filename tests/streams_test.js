import { test } from "vole:test";

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

test("ReadableStream pull is async, not polled", async () => {
  let pullCount = 0;
  const stream = new ReadableStream({
    pull(controller) {
      pullCount++;
      if (pullCount === 1) {
        controller.enqueue("a");
      } else if (pullCount === 2) {
        controller.enqueue("b");
      } else {
        controller.close();
      }
    },
  });

  const reader = stream.getReader();
  const values = [];
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    values.push(value);
  }

  if (values.join(",") !== "a,b") {
    throw new Error("unexpected values: " + values.join(","));
  }
  if (pullCount !== 3) {
    throw new Error("expected 3 pulls, got " + pullCount);
  }
});

test("ReadableStream async pull resolves read", async () => {
  const stream = new ReadableStream({
    async pull(controller) {
      await delay(20);
      controller.enqueue(42);
      controller.close();
    },
  });

  const reader = stream.getReader();
  const { done, value } = await reader.read();
  if (done) throw new Error("unexpected done");
  if (value !== 42) throw new Error("unexpected value: " + value);
  const second = await reader.read();
  if (!second.done) throw new Error("expected done");
});

test("ReadableStream closed resolves reader.closed", async () => {
  const stream = new ReadableStream({
    pull(controller) {
      controller.close();
    },
  });

  const reader = stream.getReader();
  const closedPromise = reader.closed;
  const { done } = await reader.read();
  if (!done) throw new Error("expected done after close");
  await closedPromise;
});

test("TransformStream pipes data", async () => {
  const transform = new TransformStream({
    transform(chunk, controller) {
      controller.enqueue(chunk.toUpperCase());
    },
  });

  const writer = transform.writable.getWriter();
  const reader = transform.readable.getReader();
  const pendingRead = reader.read();
  await writer.write("hello");
  await writer.close();

  const { done, value } = await pendingRead;
  if (done) throw new Error("unexpected done");
  if (value !== "HELLO") throw new Error("unexpected value: " + value);
  const end = await reader.read();
  if (!end.done) throw new Error("expected done");
});

test("WritableStream closed resolves after writer.close", async () => {
  let closedCalled = false;
  const stream = new WritableStream({
    close() {
      closedCalled = true;
    },
  });

  const writer = stream.getWriter();
  const closedPromise = writer.closed;
  await writer.close();
  await closedPromise;
  if (!closedCalled) throw new Error("sink close was not called");
});

test("TextEncoderStream encodes chunks", async () => {
  const encoder = new TextEncoderStream();
  const writer = encoder.writable.getWriter();
  const reader = encoder.readable.getReader();
  const reading = (async () => {
    const chunks = [];
    while (true) {
      const { done, value } = await reader.read();
      if (done) return chunks;
      chunks.push(value);
    }
  })();
  await writer.write("hello");
  await writer.close();
  const chunks = await reading;

  const decoded = new TextDecoder().decode(
    chunks.length === 1 ? chunks[0] : new Uint8Array(0),
  );
  if (decoded !== "hello") {
    throw new Error("unexpected decoded: " + decoded);
  }
});

test("ReadableStream tee splits data", async () => {
  const stream = new ReadableStream({
    start(controller) {
      controller.enqueue("a");
      controller.enqueue("b");
      controller.close();
    },
  });

  const [branch1, branch2] = stream.tee();

  const r1 = branch1.getReader();
  const r2 = branch2.getReader();

  const values1 = [];
  while (true) {
    const { done, value } = await r1.read();
    if (done) break;
    values1.push(value);
  }

  const values2 = [];
  while (true) {
    const { done, value } = await r2.read();
    if (done) break;
    values2.push(value);
  }

  if (values1.join(",") !== "a,b") {
    throw new Error("branch1 unexpected: " + values1.join(","));
  }
  if (values2.join(",") !== "a,b") {
    throw new Error("branch2 unexpected: " + values2.join(","));
  }
});

test("ReadableStream pipeTo copies data", async () => {
  const source = new ReadableStream({
    start(controller) {
      controller.enqueue("x");
      controller.enqueue("y");
      controller.close();
    },
  });

  const chunks = [];
  const dest = new WritableStream({
    write(chunk) {
      chunks.push(chunk);
    },
  });

  await source.pipeTo(dest);

  if (chunks.join(",") !== "x,y") {
    throw new Error("unexpected chunks: " + chunks.join(","));
  }
});

test("ReadableStream pipeTo aborts with signal", async () => {
  let sourceCanceled = false;
  const source = new ReadableStream({
    pull(controller) {
      controller.enqueue("a");
    },
    cancel(reason) {
      sourceCanceled = true;
    },
  });

  const dest = new WritableStream({
    write() {},
  });

  const controller = new AbortController();
  const pipePromise = source.pipeTo(dest, { signal: controller.signal });
  controller.abort("stop pipe");

  let rejected = false;
  try {
    await pipePromise;
  } catch (e) {
    rejected = true;
  }
  if (!rejected) throw new Error("pipeTo should reject on abort");
  if (!sourceCanceled) throw new Error("source should be canceled");
});

test("ReadableStream async iterator yields chunks", async () => {
  const stream = new ReadableStream({
    start(controller) {
      controller.enqueue(1);
      controller.enqueue(2);
      controller.close();
    },
  });

  const values = [];
  for await (const value of stream) {
    values.push(value);
  }

  if (values.join(",") !== "1,2") {
    throw new Error("unexpected values: " + values.join(","));
  }
});

test("WritableStreamDefaultController.signal aborts", async () => {
  let signalReason;
  const stream = new WritableStream({
    start(controller) {
      controller.signal.addEventListener("abort", () => {
        signalReason = controller.signal.reason;
      });
    },
  });

  const writer = stream.getWriter();
  await writer.abort("stop");
  await delay(0);

  if (signalReason !== "stop") {
    throw new Error("signal reason not propagated: " + signalReason);
  }
});
