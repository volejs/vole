import { test } from "vole:test";

test("unconsumed body readers can be collected during runtime teardown", () => {
  for (const body of ["hello", new Uint8Array([1, 2]), new Blob(["hello"])]) {
    const request = new Request("https://example.com", { method: "POST", body });
    request.body.getReader();
    new Response(body).body.getReader();
    let threw = false;
    try {
      new Request(request);
    } catch (error) {
      if (!(error instanceof TypeError)) throw error;
      threw = true;
    }
    if (!threw) throw new Error("a locked body must not be reused");
    new Request(request, { body: "replacement" });
  }
});
