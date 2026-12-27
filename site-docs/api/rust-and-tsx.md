---
title: Rust & TSX API
summary: The public exports of nsh-http.
---

## TSX (`"nsh-http"`)

There are no subpath exports.

- **Client**: `createClient`, `HttpClient` (`get`, `post`, `put`, `patch`, `delete`, `send`, `url`), and the types `ClientOptions`, `RequestOptions`, `SendOptions`, `QueryParams`, `QueryParamValue`.
- **Errors**: `HttpError`, `HttpErrorKind`, `errorFromRejection`.
- **Retries**: `RetryPolicy`, `defaultRetry`, `noRetries`, `retryDelayMs`, `retryAfterMs`.
- **Auth and middleware**: `TokenProvider`, `Middleware`, `HttpRequest`, `composeMiddleware`.
- **Testing**: `mockTransport`, `MockRoute`, `Transport`.
- **Caching helpers**: `createEtagFetcher`, `EtagStore`, `cacheControl`, `EtagEntry`, `EtagFetcherOptions`, `EtagFetcherContext`.
- **Monitoring**: `Monitor`, `instrumentedFetch`, `redactUrl`, `redactPath`, `redactHeaders`, `isSecretName`, `REDACTED`, `DEFAULT_CAPACITY`, `NetworkEvent`, `Observer`, `Aggregate`, `MonitorOptions`, `InstrumentedFetchOptions`.
- **SSE**: `connectEventSource`, `SseConnection`, `SseEvent`, `SseOptions`, `SseReconnect`.
- **Streaming**: `download`, `streamRequest`, `byteStream`, `concatBytes`, `decodeJson`, `DownloadOptions`, `DownloadProgress`, `DownloadResult`, `StreamRequestOptions`.
- **Uploads**: `uploadMultipart`, `uploadBytes`, `encodeMultipart`, `formDataOf`, `MultipartEncoding`, `UploadOptions`, `UploadPart`, `UploadProgress`.

## Rust (`nsh_http`)

- **Client**: `HttpClient`, `HttpClientBuilder`, `CallOptions`, `Transport`, `NshTransport`.
- **Errors**: `Error`, with `classify`, `is_retryable` and `status_headers`.
- **Retries**: `RetryPolicy`, `is_idempotent`, `parse_retry_after`, `parse_http_date`, `format_http_date`.
- **Auth and middleware**: `TokenProvider`, `Middleware`, `Next`, `Request`, `Response`, `BoxFuture`.
- **Testing**: `MockTransport`.
- **Caching helpers**: `ConditionalGet`, `etag_of`, `max_age_ms`.
- **Monitoring** (also in `nsh_http::monitor`): `Monitor`, `MonitorBuilder`, `NetworkEvent`, `Observer`, `Sampling`, `Stats`.
- **`nsh_http::sse`**: `EventSource`, `SseBackoff`, `SseParser`, `SseEvent`, `CancelToken`, `Cancelled`.
- **`nsh_http::multipart`**: `MultipartForm`, `MultipartError`.
- **`nsh_http::streaming`**: `download`, `upload`, `content_length_of`, `Progress`, `ProgressSink`, `Downloaded`.
- **`nsh_http::prelude`**: the common client types.

## Source

[src/lib.rs](https://github.com/SuperNSH/http/blob/master/src/lib.rs), [tsx/index.ts](https://github.com/SuperNSH/http/blob/master/tsx/index.ts), [docs/parity.md](https://github.com/SuperNSH/http/blob/master/docs/parity.md).
