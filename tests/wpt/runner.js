import { readTextFileSync } from "vole:fs";
import { afterAll, describe } from "vole:test";
import { setWptCurrentFile, setWptExpectedFailures } from "./harness.js";
import { createWptHttpEnvironment, startWptHttpServer } from "./http.js";

const WPT_ROOT = "third_party/wpt";
const SUITE_ROOT = "tests/wpt/suites";
const EXPECTED_FAILURES = "tests/wpt/expected-failures.txt";

function readList(path) {
  return readTextFileSync(path)
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith("#"));
}

function loadSource(relativePath, loaded = new Set()) {
  if (loaded.has(relativePath)) return "";
  loaded.add(relativePath);
  const code = readTextFileSync(`${WPT_ROOT}/${relativePath}`);
  const scripts = [];
  for (const match of code.matchAll(/^\s*\/\/\s*META:\s*script=(.+)$/gm)) {
    const url = new URL(match[1].trim(), `https://wpt.invalid/${relativePath}`);
    if (url.origin !== "https://wpt.invalid") {
      throw new Error(`External WPT helper is not supported: ${url.href}`);
    }
    const dependency = url.pathname.slice(1);
    if (dependency === "resources/testharness.js" || dependency === "resources/testharnessreport.js") continue;
    scripts.push(loadSource(dependency, loaded));
  }
  scripts.push(code);
  return scripts.join("\n");
}

export async function registerWptSuite(name) {
  setWptExpectedFailures(readList(EXPECTED_FAILURES));
  const server = await startWptHttpServer();
  try {
    describe(`WPT ${name}`, () => {
      afterAll(() => server.close());
      for (const relativePath of readList(`${SUITE_ROOT}/${name}.txt`)) {
        setWptCurrentFile(relativePath);
        // Helpers and tests share a scope with a file-specific HTTP base URL.
        // Do not change the runtime's global fetch or URL-resolution behavior.
        const environment = createWptHttpEnvironment(relativePath, server.origin);
        const code = loadSource(relativePath);
        const evaluate = new Function("fetch", "location", `${code}\n//# sourceURL=wpt://${relativePath}`);
        evaluate.call(globalThis, environment.fetch, environment.location);
      }
    });
  } catch (error) {
    await server.close();
    throw error;
  }
}
