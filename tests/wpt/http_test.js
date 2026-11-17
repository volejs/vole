import { afterAll, beforeAll, describe, test } from "vole:test";
import { createWptHttpEnvironment, startWptHttpServer } from "./http.js";

const nativeFetch = globalThis.fetch;

describe("WPT HTTP environment", () => {
  let server;
  let environment;
  beforeAll(async () => {
    server = await startWptHttpServer();
    environment = createWptHttpEnvironment("fetch/api/response/response-headers-guard.any.js", server.origin);
  });
  afterAll(async () => { if (server) await server.close(); });

  test("serves relative fixtures through a real ephemeral HTTP port", async () => {
    if (new URL(server.origin).port === "0") throw new Error("missing bound port");
    const response = await environment.fetch("../resources/data.json");
    if (response.status !== 200 || response.headers.get("content-type") !== "application/json") {
      throw new Error("fixture response metadata is incorrect");
    }
    if ((await response.json()).key !== "value") throw new Error("fixture contents changed");
  });

  test("network response headers are immutable", async () => {
    const response = await environment.fetch("../resources/data.json");
    let threw = false;
    try { response.headers.append("name", "value"); } catch (error) {
      if (!(error instanceof TypeError)) throw error;
      threw = true;
    }
    if (!threw) throw new Error("network headers must be immutable");
    await response.text();
  });

  test("keeps global fetch unchanged and requires its absolute URLs", async () => {
    if (globalThis.fetch !== nativeFetch) throw new Error("global fetch was replaced");
    let rejected = false;
    try { await nativeFetch("../resources/data.json"); } catch (error) {
      if (!(error instanceof TypeError)) throw error;
      rejected = true;
    }
    if (!rejected) throw new Error("relative fetch escaped the test environment");
  });

  test("handles HEAD, missing fixtures, traversal and unsupported handlers", async () => {
    const cases = [
      ["/fetch/api/resources/data.json", { method: "HEAD" }, 200],
      ["/vole-missing-fixture.json", {}, 404],
      ["/%2f..%2fCargo.toml", {}, 403],
      ["/fetch/api/resources/data.json", { method: "POST" }, 405],
      ["/resources/test.py", {}, 501],
    ];
    for (const [path, init, status] of cases) {
      const response = await environment.fetch(path, init);
      if (response.status !== status) throw new Error(`${path}: expected ${status}, got ${response.status}`);
      const body = await response.text();
      if (init.method === "HEAD" && body !== "") throw new Error("HEAD response has a body");
    }
  });
});
