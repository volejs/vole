# vole-runtime 实施路线图

> 按 WinterTC Minimum Common Web Platform API、标准模块、包系统、CLI 四大章节整理。
> 状态：✅ 已实现 | 📋 计划中（按优先级排序） | ➖ 暂不计划

---

## 〇、TC39 ECMAScript 语言特性

> QuickJS 引擎已原生支持 ES2024 及大部分 ES2025 特性。以下列出**可在运行时层补充**的缺口。

### 引擎已原生支持（无需运行时实现）

| 特性                                                   | 说明                                   |
| ------------------------------------------------------ | -------------------------------------- |
| `Promise.withResolvers()`                              | ES2024                                 |
| `Object.groupBy` / `Map.groupBy`                       | ES2024                                 |
| `Array.prototype.toSorted/toReversed/toSpliced/with`   | ES2023/2024                            |
| `RegExp.escape()`                                      | ES2025                                 |
| `using` / `await using`                                | ES2025（Explicit Resource Management） |
| `ArrayBuffer.prototype.transfer`                       | ES2024                                 |
| Iterator Helpers (`Iterator.prototype.map/filter/...`) | ES2024                                 |
| `Atomics.waitAsync`                                    | —                                      |

### 运行时层可补充

| 特性                                             | 状态 | 计划 | 说明                                            |
| ------------------------------------------------ | :--: | :--: | ----------------------------------------------- |
| JSON modules (`import ... with { type: "..." }`) |  ⚠️  |  P3  | 通用配置导入：json/toml/jsonc/json5/ini/yaml 等 |
| `Temporal` API                                   |  ➖  |  —   | QuickJS 未支持，polyfill 工作量过大，暂不计划   |
| `Float16Array`                                   |  ➖  |  —   | 新型 TypedArray，需求低，暂不计划               |

### 依赖引擎支持（无法 polyfill）

| 特性                 | 说明                               |
| -------------------- | ---------------------------------- |
| Decorators           | 语法层，需 QuickJS 升级 — 暂不计划 |
| Source Phase Imports | 语法层 + 模块系统 — 暂不计划       |
| Pattern Matching     | Stage 1，尚不稳定 — 暂不计划       |

---

## 一、WinterTC Minimum Common Web Platform API

> vole 是**纯粹的 ECMAScript 运行时**，不是浏览器。本章所列 API 以 WinterTC 为参考，但会对浏览器、DOM、HTML、CSS 相关概念进行甄别：能用运行时概念替代的予以替代，无法替代的则明确抛弃。因此某些 WinterTC 接口（如 `ErrorEvent`、`PromiseRejectionEvent`、`onerror` 等）不会实现，而由运行时自身的错误/进程机制覆盖。

### 1.1 Fetch and HTTP — ✅ 基础功能已实现

基础功能已实现，标准兼容性持续验证；此状态不代表全部相关标准测试通过。

| API        | 状态 | 说明                                                          |
| ---------- | :--: | ------------------------------------------------------------- |
| `fetch`    |  ✅  | GET/POST/Headers/body                                         |
| `Request`  |  ✅  | 含 mode/credentials/cache/redirect/referrer/integrity/clone()/textStream() |
| `Response` |  ✅  | text/textStream/json/arrayBuffer/blob + error()/redirect() 静态方法 |
| `Headers`  |  ✅  | 大小写不敏感键，含 getSetCookie()                             |
| `FormData` |  ✅  | append/delete/get/getAll/has/set/entries/keys/values/forEach  |

### 1.2 URL — ⚠️ 基本完成

| API               | 状态 | 说明                                   |
| ----------------- | :--: | -------------------------------------- |
| `URL`             |  ✅  | 所有属性 + canParse()/parse()/toJSON() |
| `URLSearchParams` |  ✅  | 完整迭代器 + size/sort                 |
| `URLPattern`      |  ⚠️  | 基于正则的 JS shim，非完整规范         |

### 1.3 Streams — ⚠️ 部分实现

原生字节流与 BYOB 类已实现；标准兼容性仍需持续扩展 WPT 验证。
当前选定的 Streams WPT 覆盖 BYOB buffer 校验、tee、完整 piping 文件组、
Readable/Writable 生命周期，以及 Transform 的启动错误、背压、取消重入、
flush、terminate 和队列策略；pending 回调另有原生 GC 回归。
另覆盖依赖 `structuredClone` transfer-list 的 `read-min` 和 detached-buffer 用例；
不代表全部 Streams 标准测试通过。

| API                                | 状态 | 计划 | 说明                                             |
| ---------------------------------- | :--: | :--: | ------------------------------------------------ |
| `ReadableStream`                   |  ✅  |  —   | 构造函数 + getReader() + locked，async pull 背压 |
| `ReadableStreamDefaultReader`      |  ✅  |  —   | read() Promise + releaseLock() + closed          |
| `ReadableStreamDefaultController`  |  ✅  |  —   | enqueue()/close()/error()/desiredSize            |
| `WritableStream`                   |  ✅  |  —   | 构造函数 + getWriter() + locked                  |
| `WritableStreamDefaultWriter`      |  ✅  |  —   | write()/close()/abort() + releaseLock() + closed |
| `WritableStreamDefaultController`  |  ✅  |  —   | error()/signal                                  |
| `TransformStream`                  |  ✅  |  —   | 构造函数 + readable/writable                     |
| `TransformStreamDefaultController` |  ✅  |  —   | enqueue()/error()/terminate()                    |
| `ByteLengthQueuingStrategy`        |  ✅  |  —   | 简单策略对象                                     |
| `CountQueuingStrategy`             |  ✅  |  —   | 简单策略对象                                     |
| `ReadableByteStreamController`     |  ✅  |  —   | 原生字节流 controller，完整兼容性继续验证          |
| `ReadableStreamBYOBReader`         |  ✅  |  —   | 原生 BYOB reader，含最小读取长度选项               |
| `ReadableStreamBYOBRequest`        |  ✅  |  —   | view/respond()/respondWithNewView()              |

### 1.4 Encoding — ✅ 基本完成

| API                 | 状态 | 说明                            |                           |
| ------------------- | :--: | ------------------------------- | ------------------------- |
| `TextEncoder`       |  ✅  | encode/encodeInto/encoding      |
| `TextDecoder`       |  ✅  | decode/encoding/fatal/ignoreBOM |
| `TextEncoderStream` |  ✅  | —                               | 基于 TransformStream 实现 |
| `TextDecoderStream` |  ✅  | —                               | 基于 TransformStream 实现 |

### 1.5 Compression — ✅ 完成

> `CompressionStream` / `DecompressionStream` 已作为全局对象暴露，底层基于 `TransformStream` + flate2。

| API                   | 状态 | 计划 | 说明                                                    |
| --------------------- | :--: | :--: | ------------------------------------------------------- |
| `CompressionStream`   |  ✅  |  —   | gzip/deflate/deflate-raw，基于 TransformStream + flate2 |
| `DecompressionStream` |  ✅  |  —   | gzip/deflate/deflate-raw，基于 TransformStream + flate2 |

### 1.6 Crypto — ✅ 基本完成

| API                         | 状态 | 计划 | 说明                                                    |
| --------------------------- | :--: | :--: | ------------------------------------------------------- |
| `crypto`（全局对象）        |  ✅  |  —   | getRandomValues/randomUUID + subtle 全套                |
| `Crypto`（构造函数）        |  ✅  |  —   | 空构造函数已暴露                                        |
| `SubtleCrypto`              |  ✅  |  —   | 已暴露为 SubtleCrypto 实例                              |
| `CryptoKey`                 |  ✅  |  —   | key handle 包装，支持 `raw`/`jwk`/`pkcs8`/`spki`        |
| `crypto.getRandomValues`    |  ✅  |  —   | TypedArray<u8>                                          |
| `crypto.randomUUID`         |  ✅  |  —   | UUID v4                                                 |
| `crypto.subtle.digest`      |  ✅  |  —   | SHA-1/256/384/512，支持 TypedArray/ArrayBuffer/DataView |
| `crypto.subtle.importKey`   |  ✅  |  —   | 支持 `raw`/`jwk`/`pkcs8`/`spki`                         |
| `crypto.subtle.exportKey`   |  ✅  |  —   | 支持 `raw`/`jwk`/`pkcs8`/`spki`                         |
| `crypto.subtle.encrypt`     |  ✅  |  —   | AES-CBC / AES-GCM                                       |
| `crypto.subtle.decrypt`     |  ✅  |  —   | AES-CBC / AES-GCM                                       |
| `crypto.subtle.sign`        |  ✅  |  —   | HMAC-SHA1/256/384/512，RSASSA-PKCS1-v1.5，RSA-PSS       |
| `crypto.subtle.verify`      |  ✅  |  —   | HMAC-SHA1/256/384/512，RSASSA-PKCS1-v1.5，RSA-PSS       |
| `crypto.subtle.generateKey` |  ✅  |  —   | AES(128/192/256) / HMAC / RSASSA-PKCS1-v1.5 / RSA-PSS   |

### 1.7 Binary — ⚠️ 部分实现

| API    | 状态 | 说明                                                                      |
| ------ | :--: | ------------------------------------------------------------------------- |
| `Blob` |  ✅  | text/arrayBuffer/slice/bytes/stream；`stream()` 返回真正 `ReadableStream` |
| `File` |  ✅  | 继承 Blob + name/lastModified/webkitRelativePath                          |

### 1.8 Events — ✅ 事件系统已完成

| API                                               | 状态 | 说明                                                                                                     |
| ------------------------------------------------- | :--: | -------------------------------------------------------------------------------------------------------- |
| `Event` / `EventTarget` / `CustomEvent`           |  ✅  | `EventTarget` 为 Rust native 实现；`globalThis` 已挂载为 `EventTarget`                                   |
| `MessageEvent` / `MessageChannel` / `MessagePort` |  ⚠️  | 消息通道（`MessagePort` 仅同 VM 内可用）                                                                 |
| `AbortController` / `AbortSignal`                 |  ✅  | abort/timeout/any/throwIfAborted                                                                         |
| `ErrorEvent`                                      |  ➖  | HTML 错误事件类型；已通过 `globalThis` 的 `"error"` 事件替代                                             |
| `PromiseRejectionEvent`                           |  ➖  | HTML Promise 拒绝事件类型；已通过 `globalThis` 的 `"unhandledrejection"` / `"rejectionhandled"` 事件替代 |

### 1.9 Timers — ✅ 完成

| API                              | 状态 | 说明         |
| -------------------------------- | :--: | ------------ |
| `setTimeout` / `setInterval`     |  ✅  | 含 args 传递 |
| `clearTimeout` / `clearInterval` |  ✅  | —            |
| `queueMicrotask`                 |  ✅  | —            |

### 1.10 Utilities — ⚠️ 部分实现

| API               | 状态 | 说明                                                                                                                                                                              |
| ----------------- | :--: | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `console`         |  ✅  | log/info/warn/error/debug/time/timeEnd/timeLog/assert/table/count/countReset/dir/group/groupEnd/groupCollapsed/trace/clear/memory/profile/profileEnd/timeStamp/dirxml             |
| `performance`     |  ✅  | now/timeOrigin/mark/measure/clearMarks/clearMeasures/getEntries/getEntriesByType/getEntriesByName/toJSON；`Performance` 构造函数已暴露，`performance instanceof Performance` 为真 |
| `structuredClone` |  ⚠️  | 支持基础对象图及 ArrayBuffer transfer；暂不保留可调整缓冲区视图的长度跟踪语义，其他可转移类型及完整标准兼容性尚未覆盖                                                            |
| `atob` / `btoa`   |  ✅  | —                                                                                                                                                                                 |
| `DOMException`    |  ✅  | 含标准 code 映射                                                                                                                                                                  |
| `reportError`     |  ✅  | —                                                                                                                                                                                 |

#### `structuredClone` 待补能力

- **可调整 `ArrayBuffer` 的长度跟踪视图**：克隆或转移后，长度跟踪的
  `TypedArray` / `DataView` 目前会变成固定长度视图；调整目标缓冲区大小时，
  视图长度不会按原语义变化。当前 QuickJS / rquickjs 公开接口无法可靠区分
  固定长度视图与长度跟踪视图。
- **其他可转移类型**：transfer list 目前只支持 `ArrayBuffer`，尚不支持
  `MessagePort` 和可转移 Streams 等其他类型；其适用范围需结合 vole 的运行时能力确认。
- **其他可克隆类型及完整兼容性**：`SharedArrayBuffer` 的共享语义、
  `Blob` / `File` 等运行时对象及其边界行为尚未完整支持和验证。

等待上游 QuickJS / rquickjs 提供原生 `structuredClone` 或足够的公开接口后，
再评估实现上述缺口，并通过针对性回归和 WPT 验证。保持直接升级上游依赖的能力，
不为此维护本地引擎补丁，也不依赖引擎私有内存布局。

### 1.11 WebAssembly — ⚠️ 部分实现

| API                                | 状态 | 说明                                          |
| ---------------------------------- | :--: | --------------------------------------------- |
| `WebAssembly.Module`               |  ✅  | compile/validate                              |
| `WebAssembly.Instance`             |  ✅  | 函数调用 + 内存读写 + import 对象支持 JS 回调 |
| `WebAssembly.Memory`               |  ✅  | 内存读写                                      |
| `WebAssembly.CompileError`         |  ✅  | —                                             |
| `WebAssembly.RuntimeError`         |  ✅  | —                                             |
| `WebAssembly.Global`               |  ❌  | WASM 全局对象                                 |
| `WebAssembly.Table`                |  ❌  | WASM 表                                       |
| `WebAssembly.Tag`                  |  ❌  | 异常标签                                      |
| `WebAssembly.Exception`            |  ❌  | 异常对象                                      |
| `WebAssembly.LinkError`            |  ❌  | 链接错误类型                                  |
| `WebAssembly.compileStreaming`     |  ❌  | —                                             |
| `WebAssembly.instantiateStreaming` |  ❌  | —                                             |
| `WebAssembly.JSTag`                |  ❌  | —                                             |
| `WebAssembly.validate`             |  ❌  | —                                             |

> **WinterTC 对齐小结**：
>
> - 53 个 Common Interfaces 中，40 个已完整实现，8 个缺失，2 个部分实现（URLPattern、MessagePort）。
> - Common Methods/Properties 基本覆盖；WASM streaming API (`compileStreaming`/`instantiateStreaming`/`validate`/`JSTag`) 仍缺失。
> - 下一阶段重点：补齐 Streams 字节流三件套、补齐 WASM 缺失接口。

---

## 二、标准模块 `vole:`

### 2.1 已实现模块

| 模块          | 状态 | 说明                                                                           |
| ------------- | :--: | ------------------------------------------------------------------------------ |
| `vole:os`      |  ✅  | 系统能力聚合入口，提供 `env` / `exec` / `fs` 的默认导出与子能力访问 |
| `vole:path`    |  ✅  | join/resolve/dirname/basename/extname/isAbsolute/relative/parse/format         |
| `vole:env`  |  ✅  | 环境变量读写、查询、批量导出与 `.env` 文件加载 |
| `vole:fs`   |  ✅  | 同步/异步路径操作 + `open()` 统一句柄（文件/目录读写）                        |
| `vole:exec` |  ✅  | 进程执行与子进程 `spawn`                                                      |
| `vole:test`    |  ✅  | test/describe/it/beforeAll/afterAll/beforeEach/afterEach/run + CLI `vole test` |
| `vole:http`    |  ✅  | client: request/fetch；server: serve/Server（axum + JS handler 回调）          |
| `vole:dns`     |  ✅  | native-first DNS resolver；基于 hickory-resolver，支持 lookupHost/lookupIp |

### 2.2 其他模块

| 模块                | 状态 | 计划 | 说明                                                                       |
| ------------------- | :--: | :--: | -------------------------------------------------------------------------- |
| `vole:tcp`           |  ✅  |  —   | `connect()` / `listen()` / `Server` — 用 tokio::net::TcpStream/TcpListener |
| `vole:udp`           |  ✅  |  —   | `createSocket()` — 用 tokio::net::UdpSocket                                |
| `vole:socket` (Unix) |  ✅  |  —   | Unix domain socket — 用 tokio::net::UnixStream（Unix only）                |
| `vole:ffi`           |  ✅  |  —   | C ABI 基础能力已实现；高级能力与跨平台验证见 2.3 |

### 2.3 `vole:ffi` — 基础能力已实现，远期以 Deno FFI 为参考

以 [Deno FFI](https://docs.deno.com/runtime/fundamentals/ffi/) 的能力和生命周期语义为
参考，接口继续使用 `vole:ffi` 自身设计，不承诺 API 兼容。继续使用 `libffi` 和
`libloading`，不依赖 Deno 运行时，也不维护 QuickJS 本地补丁。以下远期项目尚未实现，
不属于当前冲刺；基础能力已实现不代表所有 C ABI 或平台均已验证。

**现状**

- 支持动态库加载、符号调用、整数与浮点数、字符串和指针；支持受管理内存与非拥有
  外部地址视图。普通及嵌套结构体支持默认 C ABI 布局和按值传参、返回。
- 支持同步回调及持久回调；跨线程回调支持手动消费或自动投递的异步通知，当前仅支持
  标量参数和 `void` 返回值。队列最多 1024 条，溢出可能丢弃通知并计入 `dropped`。
- 自动投递的回调会保持入口程序运行直到关闭。关闭前必须先停止所有原生线程对回调
  地址的使用；已有持久回调时，对 JS 缓冲区作为原生指针的传入有额外限制。
- 当前验证以 macOS 为主；Linux 和 Windows 的 FFI 实际运行及跨线程行为尚未验证。
  完整接口、内存所有权和安全限制见 `API.md` 的 `vole:ffi` 章节。

**远期目标（P6+）**

| 能力 | 目标与实现时需明确的边界 |
| ---- | ------------------------ |
| 跨平台验证 | 在 Linux、Windows 和 macOS 的受支持架构上构建并运行 FFI 测试，覆盖动态库、类型转换、结构体 ABI、回调、关闭和线程；核对各平台 libffi 构建方式。 |
| 非阻塞原生调用 | 参考 Deno `nonblocking`，允许在后台线程调用原生函数并返回 Promise；定义参数与缓冲区所有权、动态库和回调生命周期、调用中关闭及异常行为。不能假设已开始的原生调用可以安全取消。 |
| 跨线程同步回调 | 参考 Deno 的跨线程同步返回能力，在 JS 线程执行回调并将结果交回原生线程；明确线程等待、错误与关闭时的行为，处理 JS 与原生线程相互等待造成的死锁。 |
| 回调生命周期控制 | 参考 Deno `ref()` / `unref()`，分别定义事件循环唤醒与进程存活行为；明确关闭、运行时销毁、在途回调和等待者的处理。 |
| 跨线程参数与队列 | 评估指针、字符串及结构体参数的支持方式，明确复制范围和原生内存有效期；定义队列容量、背压、溢出及关闭语义，避免将异步通知的丢弃策略用于需要同步结果的调用。 |
| 原生函数指针 | 参考 Deno `UnsafeFnPointer`，评估通过函数地址定义签名并调用的接口；明确地址有效期、所属动态库与调用约束。 |
| 内存互操作 | 评估在回调和非阻塞调用场景下安全使用 JS 缓冲区的条件，完善所有权、分离、并发访问和释放规则；保留不安全外部地址的明确边界。 |

### 2.4 已注册但未绑定底层函数的模块

> `vole:udp` / `vole:socket` 已实现底层绑定。
> `vole:ffi` 已实现底层绑定。

---

## 三、包系统

> `crates/package` 已实现核心能力，`vole init` / `vole install` 已可用。

| 功能                 | 状态 | 计划 | 说明                                      |
| -------------------- | :--: | :--: | ----------------------------------------- |
| `vole-package` crate |  ✅  |  —   | 包管理核心库（init/install）              |
| `package.json` 解析  |  ✅  |  —   | 依赖/版本解析                             |
| 远程包下载           |  ✅  |  —   | 从 npm registry 拉取 tarball              |
| 本地包缓存           |  ⚠️  |  P4  | 解压到 `node_modules`，暂无独立全局缓存   |
| `import maps` 支持   |  ✅  |  —   | `importmap.json`：精确匹配 + 前缀匹配     |
| 语义版本解析         |  ✅  |  —   | semver 兼容                               |
| CLI `vole init`      |  ✅  |  —   | 初始化项目模板（package.json + 入口文件） |
| CLI `vole install`   |  ✅  |  —   | 安装依赖命令                              |
| CLI `vole publish`   |  ➖  |  —   | 远期                                      |

---

## 四、CLI (`vole`)

### 4.1 已实现

| 命令                         | 状态 | 说明                                    |
| ---------------------------- | :--: | --------------------------------------- |
| `vole <file>`                |  ✅  | 默认执行文件                            |
| `vole eval <code>`           |  ✅  | 直接执行代码                            |
| `vole repl`                  |  ✅  | 交互式 REPL                             |
| `vole -v` / `vole --version` |  ✅  | 打印 vole 版本                          |
| `vole version`               |  ✅  | 打印版本及关键依赖版本                  |
| `vole test [path]`           |  ✅  | 递归运行 `*_test.js` / `*_test.ts` 文件 |
| `vole --watch <file>`        |  ✅  | 文件变更自动重启                        |
| `vole help [command]`        |  ✅  | 打印帮助信息                            |

### 4.2 计划中

| 命令/功能                     | 状态 | 计划 | 说明                                      |
| ----------------------------- | :--: | :--: | ----------------------------------------- |
| `vole run <file>`             |  ✅  |  —   | 显式 `run` 子命令（与默认行为一致）       |
| `vole init`                   |  ✅  |  —   | 初始化项目模板（package.json + 入口文件） |
| `vole install`                |  ✅  |  —   | 安装依赖（依赖包系统）                    |
| `vole fmt`                    |  ➖  |  —   | 代码格式化，远期                          |
| `vole lint`                   |  ➖  |  —   | 代码检查，远期                            |
| `vole bundle`                 |  ➖  |  —   | 打包，远期                                |
| `--inspect` / `--inspect-brk` |  ➖  |  —   | 调试协议，远期                            |
| TypeScript 直接执行           |  ✅  |  —   | `vole run index.ts` — 集成 oxc 转译       |
| `.env` 自动加载               |  ✅  |  —   | 启动时自动加载 `.env` 到 `vole:env`    |
| `--allow-*` 权限标记          |  ➖  |  —   | Deno 风格的权限系统，远期                 |

---

## 五、执行优先级（推荐顺序）

```
P1 (当前冲刺)
  └─ 继续扩展外部测试集（Node/Deno/Bun 通用用例）

P2 (下一冲刺)
  ├─ 包系统增强（独立全局缓存、私有 registry）
  └─ CLI 生态（`vole fmt` / `vole lint` / `vole bundle`）

P3 (基础能力已实现 ✅，不代表全部相关标准测试通过)
  ├─ ReadableStream + fetch Response.body 改造
  ├─ ReadableStreamDefaultReader + Controller
  ├─ WritableStream + WritableStreamDefaultWriter + Controller
  ├─ TransformStream
  ├─ vole:tcp (connect/listen/Server)
  ├─ CryptoKey + importKey/exportKey (raw/jwk/pkcs8/spki)
  ├─ SubtleCrypto 对象暴露
  ├─ JSON modules / 通用配置导入 (`import ... with { type: "..." }`)
  ├─ TypeScript 直接执行（oxc 转译）
  ├─ CLI `.env` 自动加载
  ├─ `vole run` 显式子命令
  └─ `vole:exec` 合并能力

P4 (基础能力已实现 ✅，不代表全部相关标准测试通过)
  ├─ CompressionStream / DecompressionStream
  ├─ vole:udp + vole:socket (Unix)
  ├─ TextEncoderStream / TextDecoderStream
  ├─ ByteLengthQueuingStrategy / CountQueuingStrategy
  ├─ Crypto RSA (`RSASSA-PKCS1-v1.5` / `RSA-PSS`) pkcs8/spki sign/verify
  └─ import maps

P5 (已完成 ✅)
  ├─ WebAssembly 暴露（Module/Instance/Memory/函数调用/内存读写）
  └─ WebAssembly import 对象支持 JS 函数回调

P6+ (远期)
  ├─ CLI fmt/lint/bundle
  ├─ --inspect 调试
  ├─ vole:ffi 对照 Deno 扩展高级能力及跨平台验证（见 2.3）
  └─ structuredClone 未实现能力（等待上游提供所需能力，见 1.10）
```

---

_本路线图随项目迭代持续更新。_
