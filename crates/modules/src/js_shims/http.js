import {
  __std_http_serve,
  __std_http_server_shutdown,
} from "vole:raw:http";

export async function request(url, options) {
  return fetch(url, options);
}

export async function fetch(input, init) {
  return globalThis.fetch(input, init);
}

// Convert the native transport protocol without exposing a global entry point.
async function dispatchRequest(handler, method, url, headersArray, bodyBuf) {
  const headers = new Headers();
  if (Array.isArray(headersArray)) {
    for (const pair of headersArray) {
      if (Array.isArray(pair) && pair.length >= 2) {
        headers.append(pair[0], pair[1]);
      }
    }
  }

  const init = { method, headers };
  if (bodyBuf && bodyBuf.length > 0) {
    init.body = bodyBuf;
  }

  const host = headers.get("host") || "localhost";
  const requestUrl = /^[a-zA-Z][a-zA-Z\d+\-.]*:/.test(url)
    ? url
    : `http://${host}${url.startsWith("/") ? url : `/${url}`}`;
  const request = new Request(requestUrl, init);
  const handlerResult = await handler(request);
  const response = handlerResult instanceof Response ? handlerResult : new Response(handlerResult);

  const respHeaders = [];
  if (response.headers) {
    response.headers.forEach((value, name) => {
      respHeaders.push([name, value]);
    });
  }

  const respBodyBuf = response.body === null
    ? new Uint8Array(0)
    : new Uint8Array(await response.arrayBuffer());

  return {
    status: response.status || 200,
    headers: respHeaders,
    body: respBodyBuf,
  };
}

function createDispatcher(handler) {
  // Capture only the handler, not the Server instance or a global registry.
  return (...args) => dispatchRequest(handler, ...args);
}

export class Server {
  constructor(handler, options) {
    if (typeof handler !== "function") {
      throw new TypeError("vole:http.Server handler must be a function");
    }
    this.handler = handler;
    this.port = options?.port ?? 8080;
    this.hostname = options?.hostname ?? "0.0.0.0";
    this.shutdownTimeout = options?.shutdownTimeout ?? 5000;
    if (!Number.isInteger(this.shutdownTimeout) || this.shutdownTimeout < 0 || this.shutdownTimeout > 4294967295) {
      throw new RangeError("shutdownTimeout must be an integer between 0 and 4294967295 milliseconds");
    }
    this._id = null;
    this._listening = null;
    this._closing = null;
  }

  async listen() {
    if (this._closing !== null) await this._closing;
    if (this._id !== null) return;
    if (this._listening !== null) return this._listening;

    const listening = __std_http_serve(this.hostname, this.port, createDispatcher(this.handler), this.shutdownTimeout)
      .then(info => {
        this._id = info._id;
        this.port = info.port;
      });
    this._listening = listening;
    try {
      await listening;
    } finally {
      this._listening = null;
    }
  }

  shutdown() {
    if (this._closing !== null) return this._closing;
    const closing = (async () => {
      if (this._listening !== null) {
        try {
          await this._listening;
        } catch {
          return; // A failed start owns no native server resources.
        }
      }
      if (this._id !== null) {
        await __std_http_server_shutdown(this._id);
        this._id = null;
      }
    })();
    this._closing = closing.finally(() => { this._closing = null; });
    return this._closing;
  }
}

export function serve(handler, options) {
  return new Server(handler, options);
}

export default { request, fetch, Server, serve };
