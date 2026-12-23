# nsh-http

An HTTP client and network monitor for [Native Shell](https://nsh.dev) apps, in Rust and in TSX.
Both clients wrap the transport NSH already has and cover one behavior list: base URLs, typed JSON
decoding, a six-case error taxonomy, timeouts composed with the caller's cancellation, retries that
honor `Retry-After`, ordered middleware, single-flight token refresh, multipart and streaming, SSE,
and an observer that records which calls took what time.

What it does:

- Sends typed `GET`, `POST`, `PUT`, `PATCH` and `DELETE` requests with query and path parameters,
  decoding JSON with serde in Rust and generics in TSX.
- Reports every failure as one of `network`, `timeout`, `cancelled`, `refused`, `http-status` or
  `decode`. A host outside `capabilities.network` is `refused`, never `network`.
- Composes per-client and per-call timeouts with the caller's cancel; cancelling wins over the
  timeout.
- Retries idempotent methods with backoff and jitter on NSH's clock, honors `Retry-After` in seconds
  or as an HTTP-date, and never retries a POST or a request whose body stream started.
- Refreshes an expired token once for any number of parallel 401s and replays them all.
- Monitors attempts with a ring buffer, per-host and per-path aggregates, secret redaction, sampling
  and a frozen `NetworkEvent` shape.
- Streams response bodies, download progress, streamed request bodies and SSE from TSX as they
  arrive. The Rust transport resolves with the whole body: its download and upload helpers report
  once at the end, and its SSE reader reconnects only after a response completes. Rust records
  `ttfbMs: null`.

[docs/behavior.md](docs/behavior.md) is the canonical list, one row per behavior with the Rust and
TypeScript test that covers it. [docs/parity.md](docs/parity.md) maps the two APIs.

## Install

In a Rust app:

```sh
cargo add nsh-http
```

In a TSX app:

```sh
nsh add nsh-http
```

Both need NSH 0.11.0 or later. `nsh add` installs the crate as an nshm, so a TSX app builds
its Rust module too. The TSX imports are `nsh-http`; there are no subpath exports.

## Try the demo

The demo in `examples/demo` shows the Echo, Query and Auth screens against the local echo server.
Open it on the web at https://supernsh.github.io/http/, or download the latest `master` build:

| Platform | Download |
|---|---|
| macOS (Apple silicon) | [http-demo-macos-arm64.zip](https://github.com/SuperNSH/http/releases/latest/download/http-demo-macos-arm64.zip) |
| macOS (Intel) | [http-demo-macos-x86_64.zip](https://github.com/SuperNSH/http/releases/latest/download/http-demo-macos-x86_64.zip) |
| Linux x86_64 | [http-demo-linux-x86_64.tar.gz](https://github.com/SuperNSH/http/releases/latest/download/http-demo-linux-x86_64.tar.gz) |
| Linux arm64 | [http-demo-linux-arm64.tar.gz](https://github.com/SuperNSH/http/releases/latest/download/http-demo-linux-arm64.tar.gz) |
| Windows x86_64 | [http-demo-windows-x86_64.zip](https://github.com/SuperNSH/http/releases/latest/download/http-demo-windows-x86_64.zip) |
| Windows arm64 | [http-demo-windows-arm64.zip](https://github.com/SuperNSH/http/releases/latest/download/http-demo-windows-arm64.zip) |
| iOS simulator | [http-demo-ios-simulator.zip](https://github.com/SuperNSH/http/releases/latest/download/http-demo-ios-simulator.zip) |
| Android (arm64) | [http-demo-android.apk](https://github.com/SuperNSH/http/releases/latest/download/http-demo-android.apk) |
| Web (static site) | [http-demo-web.tar.gz](https://github.com/SuperNSH/http/releases/latest/download/http-demo-web.tar.gz) |

- **macOS:** the app is signed ad hoc, not notarized, and needs macOS 14 or later. Clear the browser
  quarantine before opening it: `xattr -dr com.apple.quarantine <the unzipped .app>`.
- **iOS simulator:** an arm64 simulator build. Unzip and install it on a booted simulator with
  `xcrun simctl install booted <the unzipped .app>`, or drag the `.app` onto the simulator window.

The demo needs the local echo server (`tools/echo-server`); its port contract is in
[the echo server README](tools/echo-server/README.md). The Query screen also imports
[`nsh-query`](https://github.com/SuperNSH/query), which CI clones beside the checkout.

## Install and use it in Rust

```toml
[dependencies]
nsh-http = "0.3"
```

```rust
use nsh_core::prelude::*;
use nsh_http::{CallOptions, HttpClient, RetryPolicy};

#[derive(serde::Deserialize)]
struct Todo {
    title: String,
}

#[component]
pub fn Todos() -> impl IntoElement {
    let titles = signal(Vec::<String>::new());
    let client = HttpClient::builder()
        .base_url("https://api.example.com")
        .timeout_ms(10_000)
        .retry(RetryPolicy::new(2))
        .build();
    spawn({
        let titles = titles.clone();
        async move {
            match client
                .get_with::<Vec<Todo>>("/todos", &CallOptions::new().query("done", "false"))
                .await
            {
                Ok(todos) => titles.set(todos.into_iter().map(|todo| todo.title).collect()),
                Err(error) => titles.set(vec![error.to_string()]),
            }
        }
    });
    view().child(each(
        titles,
        |title| title.clone(),
        |title, _| text(move || title.get()),
    ))
}
```

Calls are async: await them in a task (`spawn`), and cancel by dropping the task. Errors are one
`nsh_http::Error`.

## Install and use it in TSX

After `nsh add nsh-http`, import it by name:

```tsx
import { signal, Text, View } from "nsh";
import { createClient } from "nsh-http";

const client = createClient({ baseUrl: "https://api.example.com", timeoutMs: 10_000 });

export function Todos() {
  const titles = signal<string[]>([]);
  client.get<{ title: string }[]>("/todos", { query: { done: "false" } }).then(
    (todos) => titles.set(todos.map((todo) => todo.title)),
    (error) => titles.set([String(error)]),
  );
  return (
    <View class="gap-2">
      <Each of={titles()}>{(title) => <Text>{title()}</Text>}</Each>
    </View>
  );
}
```

A rejection is an `HttpError` with `kind` set to one of the six cases, plus `status` and the decoded
`body` on an HTTP status.

From a checkout instead, add a path dependency in the app's `nsh.json`:

```json
{
  "dependencies": {
    "nsh-http": { "path": "path/to/http" }
  }
}
```

## Platform support

| Capability | Rust | TSX |
|---|---|---|
| Requests, decode, errors, retries, middleware, auth, mocks | yes | yes |
| Timeouts and cancellation | yes | yes |
| ETag and Cache-Control helpers | yes | yes |
| Observer and monitor | yes | yes |
| Multipart and whole-body uploads | yes | yes |
| SSE parsing and reconnect over a completed body | yes | yes |
| Response streaming, streamed request bodies, live SSE | no | yes |
| Download progress | one report at the end | incremental |
| `ttfbMs` in monitor events | `null` | measured at response headers |

The crate compiles for macOS, iOS, the iOS simulator, Android and wasm32 in CI; the demo packages for
macOS (arm64 and x86_64), Linux (x86_64 and arm64), Windows (x86_64 and arm64), the iOS simulator,
Android and web.

## Docs

- [docs/behavior.md](docs/behavior.md): every behavior and the tests that cover it.
- [docs/parity.md](docs/parity.md): the Rust and TypeScript APIs side by side.
- [docs/decisions.md](docs/decisions.md): the transport choice and its measurements.
- [docs/brief.md](docs/brief.md), [docs/goals.md](docs/goals.md): the brief and the acceptance
  criteria.
- [docs/STATUS.md](docs/STATUS.md): what was verified, and what was not.
- [docs/upstream-issues.md](docs/upstream-issues.md): NSH limitations found while building this.

## Development

Nothing builds on a developer's machine. CI compiles, tests and packages everything; read the results
with `gh run`. `cargo fmt` is the only local command the repo expects.

## License

MIT, as in [LICENSE](LICENSE).
