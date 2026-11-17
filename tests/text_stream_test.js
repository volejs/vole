import { test } from "vole:test";

async function readText(stream) {
  const reader = stream.getReader();
  let text = "";
  while (true) {
    const result = await reader.read();
    if (result.done) return text;
    if (typeof result.value !== "string") throw new Error("expected string chunk");
    text += result.value;
  }
}

test("textStream decodes split UTF-8 and BOM, flushing incomplete sequences", async () => {
  for (const make of [body => new Response(body), body => new Request("https://example.com", { method: "POST", body, duplex: "half" })]) {
    const body = new ReadableStream({
      start(controller) {
        for (const bytes of [[0xef], [0xbb], [0xbf, 0xf0, 0x9f], [0x98, 0x80, 0xe2], [0x82, 0xac, 0xe2, 0x82]]) {
          controller.enqueue(new Uint8Array(bytes));
        }
        controller.close();
      },
    });
    const owner = make(body);
    const stream = owner.textStream();
    if (!owner.bodyUsed || !body.locked) throw new Error("body was not immediately consumed");
    if (await readText(stream) !== "\ud83d\ude00\u20ac\ufffd") throw new Error("incorrect incremental UTF-8 decode");
  }
});

test("textStream forwards source errors without changing their identity", async () => {
  const reason = { message: "source failed" };
  const body = new ReadableStream({ start(controller) { controller.error(reason); } });
  try {
    await readText(new Response(body).textStream());
    throw new Error("expected source error");
  } catch (error) {
    if (error !== reason) throw error;
  }
});

test("canceling textStream cancels the source with the same reason", async () => {
  let canceled;
  const done = new Promise(resolve => { canceled = resolve; });
  const body = new ReadableStream({ cancel(reason) { canceled(reason); } });
  const reason = { message: "stop decoding" };
  await new Response(body).textStream().cancel(reason);
  if (await done !== reason) throw new Error("cancel reason was changed");
});

test("textStream rejects repeated consumption and allows repeated null bodies", async () => {
  const response = new Response("hello");
  const stream = response.textStream();
  let threw = false;
  try { response.textStream(); } catch (error) {
    if (!(error instanceof TypeError)) throw error;
    threw = true;
  }
  if (!threw) throw new Error("repeated consumption must throw");
  if (await readText(stream) !== "hello") throw new Error("incorrect text");
  const empty = new Response();
  const first = empty.textStream();
  const second = empty.textStream();
  if (first === second || empty.bodyUsed) throw new Error("null body consumption changed state");
  if (await readText(first) !== "" || await readText(second) !== "") throw new Error("null body produced text");
});
