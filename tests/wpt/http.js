import { readFileSync } from "vole:fs";
import { serve } from "vole:http";

const nativeFetch = globalThis.fetch;
const root = "third_party/wpt";
const contentTypes = {
  css: "text/css", html: "text/html", js: "application/javascript",
  json: "application/json", svg: "image/svg+xml", txt: "text/plain",
  wasm: "application/wasm", xml: "application/xml",
};

function fixtureResponse(request) {
  if (request.method !== "GET" && request.method !== "HEAD") {
    return new Response("Method not allowed", { status: 405, headers: { Allow: "GET, HEAD" } });
  }
  let pathname;
  try {
    pathname = decodeURIComponent(new URL(request.url).pathname);
  } catch {
    return new Response("Invalid fixture path", { status: 400 });
  }
  if (pathname.includes("\\") || pathname.includes("\0") ||
      pathname.split("/").some(segment => segment === ".." || segment === ".")) {
    return new Response("Forbidden fixture path", { status: 403 });
  }
  if (/\.(?:py|asis)$/.test(pathname) || pathname.includes(".sub.")) {
    return new Response("Dynamic WPT handlers are not supported", { status: 501 });
  }
  let bytes;
  try {
    bytes = readFileSync(`${root}${pathname}`);
  } catch {
    return new Response("Fixture not found", { status: 404 });
  }
  const extension = pathname.slice(pathname.lastIndexOf(".") + 1);
  return new Response(request.method === "HEAD" ? null : bytes, {
    headers: {
      "Content-Type": contentTypes[extension] || "application/octet-stream",
      "Cache-Control": "no-store",
    },
  });
}

export async function startWptHttpServer() {
  const server = serve(fixtureResponse, { hostname: "127.0.0.1", port: 0 });
  await server.listen();
  return {
    origin: `http://127.0.0.1:${server.port}`,
    close: () => server.shutdown(),
  };
}

export function createWptHttpEnvironment(relativePath, origin) {
  const location = new URL(relativePath, `${origin}/`);
  return {
    location,
    fetch(input, init) {
      // Only the test's lexical fetch resolves relative strings. Request
      // objects and all runtime-global APIs retain their normal behavior.
      try {
        const target = typeof input === "string" ? new URL(input, location.href).href : input;
        return nativeFetch(target, init);
      } catch (error) {
        return Promise.reject(error);
      }
    },
  };
}
