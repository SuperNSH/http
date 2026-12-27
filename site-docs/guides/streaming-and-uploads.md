---
title: SSE, downloads and uploads
summary: Server-sent events, download progress and multipart uploads, and where Rust differs.
---

## Server-sent events

TSX delivers events as they arrive and reconnects with `Last-Event-ID`. Rust cannot read a response in pieces: it parses the events after the response has completed, then reconnects. A Rust client timeout also applies to that request.

```tsx
import { connectEventSource, createClient } from "nsh-http";

const client = createClient({ baseUrl: "https://api.example.com" });

export function watch(onData: (data: string) => void) {
  return connectEventSource(client, "/events", (event) => onData(event.data));
}
```

```rust
use nsh_http::sse::EventSource;
use nsh_http::{Error, HttpClient};

pub async fn watch(client: HttpClient, mut on_data: impl FnMut(String)) -> Result<(), Error> {
    EventSource::new(client, "/events")
        .listen(move |event| on_data(event.data))
        .await
}
```

Call `close()` on the TSX connection to stop. In Rust, take a `token()` before `listen` and call `cancel()`.

## Downloads

```tsx
import { createClient, download } from "nsh-http";

const client = createClient({ baseUrl: "https://api.example.com" });

export async function fetchReport() {
  const result = await download(client, "/report.csv", {
    onProgress: (progress) => console.log(progress.receivedBytes, progress.totalBytes),
  });
  return result.ok ? result.text : null;
}
```

```rust
use nsh_http::streaming::download;
use nsh_http::{CallOptions, Error, HttpClient};

pub async fn fetch_report(client: &HttpClient) -> Result<Vec<u8>, Error> {
    let report = download(client, "/report.csv", &CallOptions::new(), None).await?;
    Ok(report.bytes)
}
```

The TSX `download` does not throw on an error status, so check `ok`. The Rust one does.

## Multipart uploads

```tsx
import { createClient, uploadMultipart } from "nsh-http";

const client = createClient({ baseUrl: "https://api.example.com" });

export function sendNote(note: string) {
  return uploadMultipart(client, "/upload", [{ name: "note", value: note }]);
}
```

```rust
use nsh_http::multipart::MultipartForm;
use nsh_http::{Error, HttpClient};

pub async fn send_note(client: &HttpClient, note: String) -> Result<(), Error> {
    MultipartForm::new()
        .text("note", note)
        .send(client, "https://api.example.com/upload")
        .await?;
    Ok(())
}
```

The Rust `send` and `streaming::upload` take a full URL. They do not add the client's base URL.

## Streamed request bodies

Only TSX has them, through `streamRequest`. A request with a streamed body is not retried or replayed after a token refresh.
