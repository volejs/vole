# WPT adapter

`third_party/wpt` is a git submodule pointing at Web Platform Tests. The files in this directory are vole-specific adapters and suite definitions; do not edit upstream WPT files in place.

## Scope

The adapter runs self-contained tests and tests backed by static HTTP fixtures.
Each suite starts a local `vole:http` server on `127.0.0.1` with an automatically
allocated port and closes it in the suite's `afterAll` hook. Await
`registerWptSuite(name)` when defining a suite.

Each upstream file receives a lexical `location` and `fetch`; relative fetch URLs
resolve against that file's URL. Runtime-global `fetch` is unchanged and still
requires absolute URLs. Fixtures are served from `third_party/wpt` with content
types and GET/HEAD support. Missing files return 404, decoded traversal paths
return 403, and unsupported dynamic handlers (`.py`, `.asis`, `.sub.*`) return
501. This is not a replacement for the complete upstream WPT server: Python
handlers, template substitution, `.headers` sidecars, HTTPS, CORS/browser
security state, DOM, and navigation remain outside this adapter's scope.

Current suites:

```sh
vole test tests/wpt/suites/fetch-headers_test.js
vole test tests/wpt/suites/fetch-request-response_test.js
vole test tests/wpt/suites/url_test.js
vole test tests/wpt/suites/streams_test.js
```

## Files

- `harness.js` provides a small `testharness.js` compatibility layer on top of `vole:test`.
- `runner.js` loads WPT files listed by a suite and registers their tests with `vole:test`.
- `http.js` provides the local static-fixture server and per-file HTTP environment.
- `suites/*.txt` are allowlists of upstream WPT files, relative to `third_party/wpt`.
- `expected-failures.txt` lists known failures without modifying upstream WPT files.

## Excluded tests

The Streams suite includes complete upstream files covering BYOB construction
and buffer validation, default/byte tee cancellation and cloning, and all
current `.any.js` files under `streams/piping/`: pipe options, pipeThrough,
backpressure, forward/backward error and close propagation, abort behavior,
multiple propagation, asynchronous write ordering and then-interception.
It does not claim complete Streams conformance.

Readable/Writable coverage also includes constructor and strategy validation,
default-reader release and replacement, cancellation, writes and closes,
aborting, startup, and reentrant size algorithms. TransformStream coverage
includes startup errors, backpressure, flush errors, cancellation and abort
reentrancy, termination, strategy coercion, and reentrant size algorithms.
Pending controller callbacks (including Transform start, transform, flush,
cancel and backpressured writes) and reader-release behavior have native Rust
GC regressions as well.

Two evaluated byte-stream files remain outside this suite because they require
`structuredClone(value, { transfer: [...] })`, which the runtime explicitly does
not support yet: `enqueue-with-detached-buffer.any.js` and `read-min.any.js`.
They are listed as blocked in `streams.txt`, not marked as expected failures or
partially loaded to discard failing cases. Other Streams files are not yet
included in this suite. Complete upstream files must pass assertions and
runtime teardown before being added to the stable suite.

Do not add browser-only tests to stable suites. This includes tests that need
`document`, `iframe`, navigation, service workers, XMLHttpRequest, or dynamic WPT
server behavior not supported by the static-fixture adapter.

An excluded stream test must not be re-enabled solely because its assertions
pass: also check process shutdown for GC/lifetime failures. A process abort must
not be represented as an expected assertion failure.

## Expected failures

Use one exact test per line:

```txt
fetch/api/headers/headers-basic.any.js: Create headers with null should throw
```

Or mark a whole file as expected failure:

```txt
fetch/api/headers/headers-record.any.js: *
```

An expected failure passes only if it still fails. If it unexpectedly passes, the adapter reports that so the xfail entry can be removed.

## Submodule update

```sh
git submodule update --init --depth 1 third_party/wpt
```

When updating WPT, update the suite allowlists and expected failures in the same change.
