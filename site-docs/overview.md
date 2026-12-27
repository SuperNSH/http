---
title: Overview & Installation
summary: A typed HTTP client and network monitor for Native Shell apps in Rust and TSX.
---

## What it is

`nsh-http` is a client over the fetch that Native Shell already provides. It adds base URLs, typed JSON, one error type with six cases, timeouts, retries, middleware, token refresh, SSE, multipart uploads and a network monitor. Rust and TSX each have their own implementation of the same ideas, with a few differences listed below.

## Install

```bash
cargo add nsh-http && cargo add serde --features derive
```

```bash
nsh add nsh-http
```

Use `cargo add` in a Rust app and `nsh add` in a TSX app. The NSH release it needs is named in [nsh.json](https://github.com/SuperNSH/http/blob/master/nsh.json).

If your app's `nsh.json` has a `capabilities` block, list every host you call in it. A host that is not listed fails with the `refused` error. Without the block, HTTP is not restricted. Adding the block also turns off other things it does not list, such as opening URLs.

```json
{
  "capabilities": {
    "network": { "hosts": ["api.example.com"] }
  }
}
```

## Quick start

```tsx
import { signal, Text, View } from "nsh";
import { createClient } from "nsh-http";

const client = createClient({ baseUrl: "https://api.example.com", timeoutMs: 10_000 });

export function Todos() {
  const titles = signal<string[]>([]);
  client.get<{ title: string }[]>("/todos", { query: { done: false } }).then(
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

```rust
use nsh_core::prelude::*;
use nsh_http::{CallOptions, HttpClient};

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
        .build();
    spawn(async move {
        let options = CallOptions::new().query("done", "false");
        match client.get_with::<Vec<Todo>>("/todos", &options).await {
            Ok(todos) => titles.set(todos.into_iter().map(|todo| todo.title).collect()),
            Err(error) => titles.set(vec![error.to_string()]),
        }
    });
    view().child(each(
        titles,
        |title| title.clone(),
        |title, _| text(move || title.get()),
    ))
}
```

The Rust sample also needs `serde` with the `derive` feature in your crate.

## Platform support

The library has no platform code of its own; networking is NSH's. It targets macOS, iOS, Android, Windows, Linux and web. CI compiles the crate for macOS, iOS, Android and wasm32 and packages the TSX demo for all six.

## Limits

| Area | Rust | TSX |
|---|---|---|
| Response streaming and live SSE | no, the whole body arrives at once | yes |
| Download progress | one report at the end | per chunk |
| Streamed request bodies | refused with a `network` error | `streamRequest` |
| Time to first byte in monitor events | always empty | measured |
| Retries when you configure nothing | two | none |

Upload progress is not per chunk on either side. On the headless test runner, cancelling a request does not abort it on the server.

Next: [Requests, errors and retries](/http/latest/docs/guides/requests-and-errors/).
