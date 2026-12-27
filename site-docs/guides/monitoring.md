---
title: Network monitoring
summary: Record request timings with a ring buffer, per-host totals and secret redaction.
---

## Attach a monitor

A `Monitor` keeps the last 200 events by default. It masks secret query values and header text in what it stores.

```tsx
import { createClient, Monitor } from "nsh-http";

export const monitor = new Monitor({ capacity: 100 });

export const client = createClient({
  baseUrl: "https://api.example.com",
  observe: monitor.record,
});

export function slowestHosts() {
  return Object.entries(monitor.byHost()).sort(([, a], [, b]) => b.p95Ms - a.p95Ms);
}
```

```rust
use nsh_http::{HttpClient, Monitor};

pub fn monitored() -> (HttpClient, Monitor) {
    let monitor = Monitor::builder().capacity(100).build();
    let client = HttpClient::builder()
        .base_url("https://api.example.com")
        .observe(monitor.observer())
        .build();
    (client, monitor)
}
```

Read them with `events()`, and group them with `byHost` and `byPath` in TSX, or `host_stats` and `path_stats` in Rust.

## Things to know

- The client reports one event per attempt, so a retried call shows several.
- Redaction happens inside `Monitor`. A custom `observe` callback receives the raw URL.
- In TSX an error status counts as an error. In the Rust client's events, `error` is empty for an HTTP error status, so `errors` in the stats counts only transport failures and timeouts. Check `status` as well.
- Rust never fills `ttfb_ms`.
- For plain `fetch` calls, TSX has `instrumentedFetch` and Rust has `Monitor::fetch`.

Sampling is `sampleRate` in TSX and `Sampling::All`, `Every` or `Rate` in Rust.

The repository has a [monitor screen](https://github.com/SuperNSH/http/blob/master/examples/monitor-app/App.tsx).
