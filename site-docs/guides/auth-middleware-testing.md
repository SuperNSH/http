---
title: Auth, middleware and mocks
summary: Refresh an expired token once, wrap requests, and test without a server.
---

## Token refresh

Give the client a token provider. It adds `Authorization: Bearer` to requests. On a 401 it refreshes once, even when many requests fail together, and replays them.

The providers differ. In TSX, `refresh()` must store the new token, because the replay asks `token()` again. In Rust, `refresh` gets the expired token and the replay uses the value it returns.

```tsx
import { createClient, type TokenProvider } from "nsh-http";

let current = "first-token";

const tokens: TokenProvider = {
  token: () => current,
  refresh: async () => {
    const response = await fetch("https://api.example.com/refresh", { method: "POST" });
    current = (await response.json()).token;
    return current;
  },
};

export const client = createClient({ baseUrl: "https://api.example.com", tokenProvider: tokens });
```

```rust
use std::sync::Arc;

use nsh_http::{BoxFuture, HttpClient, TokenProvider};

struct Tokens;

impl TokenProvider for Tokens {
    fn token(&self) -> BoxFuture<Result<String, String>> {
        Box::pin(async { Ok("first-token".to_owned()) })
    }

    fn refresh(&self, _expired: &str) -> BoxFuture<Result<String, String>> {
        Box::pin(async { Ok("second-token".to_owned()) })
    }
}

pub fn client() -> HttpClient {
    HttpClient::builder()
        .base_url("https://api.example.com")
        .token_provider(Arc::new(Tokens))
        .build()
}
```

## Middleware

Middleware sees each attempt and calls the next step. The first one added runs outermost.

```tsx
import { createClient, type Middleware } from "nsh-http";

const version: Middleware = (request, next) =>
  next({ ...request, headers: { ...request.headers, "x-app": "demo" } });

export const client = createClient({ baseUrl: "https://api.example.com", middleware: [version] });
```

```rust
use std::sync::Arc;

use nsh_http::{HttpClient, Next, Request};

pub fn client() -> HttpClient {
    HttpClient::builder()
        .base_url("https://api.example.com")
        .middleware(Arc::new(|mut request: Request, next: Next| {
            request.headers.push(("x-app".to_owned(), "demo".to_owned()));
            next.run(request)
        }))
        .build()
}
```

## Mock transport

A mock replaces the network. TSX routes are keyed by method and full URL, and `*` matches any text. The Rust mock answers every request the same way, or through your own function, and records what it received.

```tsx
import { createClient, mockTransport } from "nsh-http";

export const client = createClient({
  baseUrl: "https://api.example.com",
  transport: mockTransport({
    "GET https://api.example.com/todos": { body: [{ title: "Write docs" }] },
  }),
});
```

```rust
use std::sync::Arc;

use nsh_http::{HttpClient, MockTransport};

pub fn client() -> HttpClient {
    let mock = Arc::new(MockTransport::json(200, r#"[{"title":"Write docs"}]"#));
    HttpClient::builder()
        .base_url("https://api.example.com")
        .transport(mock)
        .build()
}
```
