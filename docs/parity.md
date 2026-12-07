# Parity between Rust and TypeScript

Both clients wrap the platform's fetch and cover the same behavior rows, except the TSX-only
`nsh-query` integration ([behavior.md](behavior.md)). The public surfaces map as below.

| Capability | Rust | TypeScript |
|---|---|---|
| Client | `HttpClient::builder()`, `HttpClient` | `createClient()`, `HttpClient` |
| Typed decode | `get`/`get_with`, `post`, `put`, `patch`, `delete` with serde | `get`, `post`, `put`, `patch`, `delete` with generic JSON |
| Query and path params | `CallOptions::new().query(..).path(..)` | `{ query, path }` |
| Timeouts | per-client `timeout_ms`, per-call `CallOptions::timeout` | `timeoutMs` on the client and the call |
| Cancellation | drop the task | `AbortSignal` |
| Errors | `nsh_http::Error` | `HttpError.kind` |
| Retries | `RetryPolicy` | `RetryPolicy` |
| Middleware | `Middleware` over `Request`/`Response` | `Middleware` over `HttpRequest`/`Response` |
| Token refresh | `TokenProvider` | `TokenProvider` |
| Mock transport | `MockTransport` | `mockTransport` |
| ETag / Cache-Control | `ConditionalGet`, `etag_of`, `max_age_ms` | `createEtagFetcher`, `EtagStore`, `cacheControl` |
| Observer and monitor | `Observer`, `Monitor`, `NetworkEvent` | `Observer`, `Monitor`, `NetworkEvent` |
| Multipart and whole-body uploads | `multipart`, `streaming::upload` | `encodeMultipart`, `uploadMultipart` |
| SSE over a completed body, with reconnect | `sse::EventSource` | `connectEventSource` |
| Response streaming, incremental download progress, live SSE | not offered: the Rust transport resolves with the whole body | `download`, `connectEventSource` |
| Download progress | one report after the whole body | incremental |
| Streamed request body | refused with a coded error | `streamRequest` (`duplex: "half"`) |

## Deliberate differences

- **Live streaming is TSX-only.** `nsh_core::prelude::fetch` resolves once, with the whole body, so
  Rust has no incremental response body, no incremental download progress and no live SSE. Rust's
  `streaming::download`/`upload` report once after the body, and `sse::EventSource` parses a
  completed body before reconnecting. Rust events record `ttfbMs: null`; TypeScript records the
  time to response headers.
- **A POST never retries by default.** Both sides allow an explicit policy; neither replays a request
  whose body stream has started.
- **Capability refusal is a distinct error.** A host outside `capabilities.network` is
  `refused`, never `network`, on direct calls and redirect hops.

## Platform support

The library is platform-independent Rust plus TSX; the platform behavior is NSH's. CI compiles the
crate for macOS, iOS, the iOS simulator, Android and wasm32, and packages the TSX demo for macOS
(arm64 and x86_64), Linux (x86_64 and arm64), Windows (x86_64 and arm64), the iOS simulator, Android
(arm64) and web. [STATUS.md](STATUS.md) records what ran on a real target and what did not.
