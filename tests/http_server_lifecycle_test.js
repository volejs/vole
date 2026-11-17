import { serve } from "vole:http";
import { test } from "vole:test";

function url(server, path = "/") {
  return `http://127.0.0.1:${server.port}${path}`;
}

test("HTTP imports do not expose a global dispatcher", () => {
  if (Object.getOwnPropertyNames(globalThis).includes("__vole_http_dispatcher")) {
    throw new Error("HTTP dispatcher leaked to globalThis");
  }
});

test("HTTP servers retain independent handlers and support restart", async () => {
  const first = serve(async request => new Response(await request.text(), {
    status: 201, headers: { "x-server": "first" },
  }), { hostname: "127.0.0.1", port: 0 });
  const second = serve(() => new Response("second"), { hostname: "127.0.0.1", port: 0 });
  try {
    await Promise.all([first.listen(), second.listen()]);
    const response = await fetch(url(first), { method: "POST", body: "first body" });
    if (response.status !== 201 || response.headers.get("x-server") !== "first" ||
        await response.text() !== "first body") throw new Error("first handler received incorrect data");
    if (await (await fetch(url(second))).text() !== "second") throw new Error("wrong second handler");
    await first.shutdown();
    if (await (await fetch(url(second))).text() !== "second") throw new Error("closing first stopped second");
    await first.listen();
    const restarted = await fetch(url(first), { method: "POST", body: "restarted" });
    if (await restarted.text() !== "restarted") throw new Error("restart lost handler");
  } finally {
    await Promise.all([first.shutdown(), second.shutdown()]);
  }
});

test("HTTP failed startup can be closed and retried after the port is released", async () => {
  const owner = serve(() => new Response("owner"), { hostname: "127.0.0.1", port: 0 });
  let retry;
  try {
    await owner.listen();
    retry = serve(() => new Response("retry"), { hostname: "127.0.0.1", port: owner.port });
    let rejected = false;
    try { await retry.listen(); } catch { rejected = true; }
    if (!rejected) throw new Error("binding an occupied port succeeded");
    await retry.shutdown();
    await owner.shutdown();
    await retry.listen();
    if (await (await fetch(url(retry))).text() !== "retry") throw new Error("retry failed");
  } finally {
    if (retry) await retry.shutdown();
    await owner.shutdown();
  }
});

test("HTTP concurrent startup and shutdown calls do not leave duplicate servers", async () => {
  const server = serve(() => new Response("ok"), { hostname: "127.0.0.1", port: 0 });
  let rebound;
  try {
    await Promise.all([server.listen(), server.listen()]);
    await Promise.all([server.shutdown(), server.shutdown()]);
    rebound = serve(() => new Response("rebound"), { hostname: "127.0.0.1", port: server.port });
    await rebound.listen();
    if (await (await fetch(url(rebound))).text() !== "rebound") throw new Error("old listener survived shutdown");
  } finally {
    await server.shutdown();
    if (rebound) await rebound.shutdown();
  }
});

test("HTTP shutdown during startup waits for resources and allows restart", async () => {
  const server = serve(() => new Response("ok"), { hostname: "127.0.0.1", port: 0 });
  try {
    const starting = server.listen();
    const stopping = server.shutdown();
    await Promise.all([starting, stopping]);
    for (let i = 0; i < 3; i++) {
      await server.listen();
      if (await (await fetch(url(server))).text() !== "ok") throw new Error("handler lost during restart");
      await server.shutdown();
    }
  } finally {
    await server.shutdown();
  }
});

test("HTTP handler errors return 500 without poisoning later requests", async () => {
  const server = serve(request => {
    const path = new URL(request.url).pathname;
    if (path === "/throw") throw new Error("expected synchronous handler failure");
    if (path === "/reject") return Promise.reject(new Error("expected asynchronous handler failure"));
    return new Response("still healthy");
  }, { hostname: "127.0.0.1", port: 0 });
  try {
    await server.listen();
    for (const path of ["/throw", "/reject"]) {
      const response = await fetch(url(server, path));
      if (response.status !== 500) throw new Error("handler failure did not return 500");
      await response.text();
      if (await (await fetch(url(server))).text() !== "still healthy") throw new Error("handler failure contaminated context");
    }
  } finally {
    await server.shutdown();
  }
});
