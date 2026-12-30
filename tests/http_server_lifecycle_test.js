import { serve } from "vole:http";
import { connect } from "vole:tcp";
import { test } from "vole:test";

function url(server, path = "/") {
  return `http://127.0.0.1:${server.port}${path}`;
}

async function within(promise, milliseconds = 2000) {
  let timer;
  try {
    return await Promise.race([
      promise,
      new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("operation timed out")), milliseconds); }),
    ]);
  } finally {
    clearTimeout(timer);
  }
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
      const response = await fetch(url(server)).catch(error => {
        throw new Error(`restart ${i} on port ${server.port}: ${error.message}; cause: ${error.cause}`);
      });
      if (await response.text() !== "ok") throw new Error("handler lost during restart");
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

test("HTTP keep-alive requests survive repeated same-port restarts", async () => {
  let generation = 0;
  const server = serve(() => new Response(`generation ${generation}`), {
    hostname: "127.0.0.1", port: 0,
  });
  try {
    await Promise.all([server.listen(), server.shutdown()]);
    const port = server.port;
    for (generation = 0; generation < 256; generation++) {
      await server.listen();
      if (server.port !== port) throw new Error("restart changed the server port");
      const response = await fetch(url(server));
      if (response.status !== 200 || await response.text() !== `generation ${generation}`) {
        throw new Error(`restart ${generation} did not reach the current handler`);
      }
      await server.shutdown();
    }
  } finally {
    await server.shutdown();
  }
});

test("HTTP shutdown drains an accepted asynchronous request before restart", async () => {
  let entered;
  let release;
  const handlerEntered = new Promise(resolve => { entered = resolve; });
  const handlerReleased = new Promise(resolve => { release = resolve; });
  const server = serve(async () => {
    entered();
    await handlerReleased;
    return new Response("completed before shutdown");
  }, { hostname: "127.0.0.1", port: 0 });
  try {
    await server.listen();
    const pending = fetch(url(server));
    await handlerEntered;
    const stopping = server.shutdown();
    release();
    const response = await pending;
    if (response.status !== 200 || await response.text() !== "completed before shutdown") {
      throw new Error("shutdown discarded an accepted request");
    }
    await stopping;
    await server.listen();
    if (await (await fetch(url(server))).text() !== "completed before shutdown") {
      throw new Error("restart after draining lost the handler");
    }
  } finally {
    release();
    await server.shutdown();
  }
});

test("HTTP shutdown forces an incomplete request body closed", async () => {
  const server = serve(() => new Response("ok"), {
    hostname: "127.0.0.1", port: 0, shutdownTimeout: 50,
  });
  let socket;
  try {
    await server.listen();
    socket = await connect("127.0.0.1", server.port);
    await socket.write(new TextEncoder().encode("POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 100\r\n\r\nx"));
    await new Promise(resolve => setTimeout(resolve, 50));
    await within(server.shutdown());
    await server.listen();
    if (await (await fetch(url(server))).text() !== "ok") throw new Error("restart failed");
  } finally {
    if (socket) await socket.close();
    await within(server.shutdown());
  }
});

test("HTTP shutdown cancels a handler that never finishes", async () => {
  let entered;
  const started = new Promise(resolve => { entered = resolve; });
  let hang = true;
  const server = serve(() => {
    if (!hang) return new Response("restarted");
    entered();
    return new Promise(() => {});
  }, { hostname: "127.0.0.1", port: 0, shutdownTimeout: 50 });
  try {
    await server.listen();
    const request = fetch(url(server)).catch(() => null);
    await within(started);
    await within(server.shutdown());
    await within(request);
    hang = false;
    await server.listen();
    if (await (await fetch(url(server))).text() !== "restarted") throw new Error("restart failed");
  } finally {
    await within(server.shutdown());
  }
});

test("HTTP shutdown stops accepting connections while draining", async () => {
  let entered;
  let release;
  const started = new Promise(resolve => { entered = resolve; });
  const blocked = new Promise(resolve => { release = resolve; });
  const server = serve(async () => {
    entered();
    await blocked;
    return new Response("drained");
  }, { hostname: "127.0.0.1", port: 0, shutdownTimeout: 1000 });
  try {
    await server.listen();
    const request = fetch(url(server));
    await within(started);
    const stopping = server.shutdown();
    await new Promise(resolve => setTimeout(resolve, 50));
    let socket;
    try { socket = await connect("127.0.0.1", server.port); } catch {}
    if (socket) {
      await socket.close();
      throw new Error("server accepted a connection while draining");
    }
    release();
    if (await (await within(request)).text() !== "drained") throw new Error("request was not drained");
    await within(stopping);
  } finally {
    release();
    await within(server.shutdown());
  }
});

test("HTTP validates the shutdown timeout", () => {
  for (const value of [-1, 0.5, Infinity, 4294967296]) {
    let rejected = false;
    try { serve(() => new Response(), { shutdownTimeout: value }); } catch (error) { rejected = error instanceof RangeError; }
    if (!rejected) throw new Error(`invalid timeout accepted: ${value}`);
  }
});
