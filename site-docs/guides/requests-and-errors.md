---
title: Requests, errors and retries
summary: Send typed requests, handle the six error cases, and control timeouts and retries.
---

## Requests

Query values and path parameters are encoded for you. Path parameters are written `{id}` in TSX and `:id` in Rust.

```tsx
import { createClient } from "nsh-http";

type Post = { id: number; title: string };

const client = createClient({ baseUrl: "https://api.example.com" });

export async function renamePost(id: number, title: string) {
  return client.patch<Post>("/posts/{id}", { path: { id }, json: { title } });
}
```

```rust
use nsh_http::{CallOptions, Error, HttpClient};

#[derive(serde::Deserialize)]
pub struct Post {
    pub id: u64,
    pub title: String,
}

#[derive(serde::Serialize)]
pub struct Rename {
    pub title: String,
}

pub async fn rename_post(client: &HttpClient, id: u64, title: String) -> Result<Post, Error> {
    let options = CallOptions::new().param("id", id.to_string());
    client
        .patch_with("/posts/:id", &Rename { title }, &options)
        .await
}
```

## Errors

| TSX `error.kind` | Rust `Error` variant | When |
|---|---|---|
| `network` | `Network` | The request failed to get an answer |
| `timeout` | `Timeout` | The deadline passed |
| `cancelled` | `Cancelled` | The caller cancelled |
| `refused` | `RefusedByCapability` | The host is not in `capabilities.network` |
| `http-status` | `HttpStatus` | The server answered with an error status |
| `decode` | `Decode` | The body was not the expected JSON |

```tsx
import { createClient, HttpError } from "nsh-http";

const client = createClient({ baseUrl: "https://api.example.com" });

export async function loadName(): Promise<string> {
  try {
    const me = await client.get<{ name: string }>("/me", { timeoutMs: 5_000 });
    return me.name;
  } catch (error) {
    if (error instanceof HttpError && error.kind === "http-status") {
      return "Server said " + error.status;
    }
    return String(error);
  }
}
```

```rust
use nsh_http::{CallOptions, Error, HttpClient};

#[derive(serde::Deserialize)]
struct Me {
    name: String,
}

pub async fn load_name(client: &HttpClient) -> String {
    let options = CallOptions::new().timeout_ms(5_000);
    match client.get_with::<Me>("/me", &options).await {
        Ok(me) => me.name,
        Err(Error::HttpStatus { status, .. }) => format!("Server said {status}"),
        Err(error) => error.to_string(),
    }
}
```

## Cancelling and timeouts

In TSX pass an `AbortSignal` as `signal`. In Rust drop the task that awaits the call. No timeout applies unless you set one on the client or the call. In TSX, `timeoutMs: null` on a call removes the client's timeout.

## Retries

The two sides differ here.

- **Rust** retries twice by default, only for GET, HEAD, PUT, DELETE, OPTIONS and TRACE, on network errors, timeouts and statuses 408, 429, 500, 502, 503 and 504. `Retry-After` is honoured up to the policy's maximum delay, which is 4 seconds by default.
- **TSX** does not retry until you pass a `retry` policy. It then retries the same methods on network errors, 429 and any status from 500 up. Timeouts are not retried. It waits for the longer of its own delay and `Retry-After`.

A POST is not retried by default. In Rust, `for_all_methods` changes that. In TSX there is no option to retry a POST.

```tsx
import { createClient } from "nsh-http";

export const client = createClient({
  baseUrl: "https://api.example.com",
  retry: { maxRetries: 3, delayMs: 500, exponentialBackoff: true },
});
```

```rust
use nsh_http::{HttpClient, RetryPolicy};

pub fn client() -> HttpClient {
    HttpClient::builder()
        .base_url("https://api.example.com")
        .retry(RetryPolicy::new(3).with_base_delay_ms(500))
        .build()
}
```

Without `exponentialBackoff`, a TSX policy waits `delayMs` every time, give or take 10% by default. Set `jitter: 0` for a fixed delay.

More detail: [docs/behavior.md](https://github.com/SuperNSH/http/blob/master/docs/behavior.md).
