# Changelog

## [0.6.2] - 2026-12-31

- Require NSH 0.12.0.
- Handle NSH 0.12's shared request body (`HttpBody::Shared`).

## [0.6.1] - 2026-12-30

- Require NSH 0.12.0.

## [0.6.0] - 2026-12-28

Changed behaviour:

- A request with no timeout set gives up after 300 s. `timeoutMs: 0` or `null`, and `without_timeout()` in Rust, turn it off. Downloads, uploads, multipart forms and `streamRequest` have no default limit. For a long body with TypeScript `send`, pass `timeoutMs: null` or `transfer: true`.
- Event streams reconnect when nothing arrives for 45 s, keep-alives included. `idleTimeoutMs: 0` turns this off. They reconnect with the last `Last-Event-ID` and stop on a refused host.
- Rust: `EventSource::listen` returns an error for a stream that is not finished after 45 s. `with_idle_timeout` raises the limit, but Apple and Android give up after 60 s without data.
- TypeScript: a client with no `retry` retries idempotent requests twice, as the Rust client does. Pass `retry: noRetries` for the old behaviour. Only 408, 429, 500, 502, 503 and 504, timeouts and network failures are retried, and `Retry-After` is honoured.
- One token refresh is shared by all calls and has its own 60 s limit.
- A caller's `authorization` header wins over the token provider. A path parameter of `.` or `..` is rejected, and `/` in a parameter is sent as `%2F`.
- Untyped bytes are sent as `application/octet-stream`, or `application/json` when they are JSON.
- Web: a host outside `capabilities.network` is reported as `refused`.
- A platform timeout message is reported as `timeout`, and an aborted connection as `network` instead of `cancelled`.
- TypeScript: a `304` is no longer recorded as an error, and `no-store` answers are not kept by the ETag fetcher.

Added:

- `initiator`, `without_timeout` and `DEFAULT_TIMEOUT_MS`. `CallOptions` has a new public field, so a struct literal of it needs updating.
- TypeScript: `RetryPolicy.forAllMethods`, `EtagStore.delete`, `UploadOptions.chunkBytes` with a `sending` progress phase (not on web), `SendOptions.transfer` and `SendOptions.replayBody`.
- Rust: `streaming::upload_with` and `MultipartForm::send_with`.

Known limits:

- The Rust client cannot follow a live event stream, stream bodies or report upload progress, as NSH's Rust `fetch` works with whole requests and responses.
- The macOS and iOS live tests passed locally on 2026-12-28 while GitHub's macOS runners were busy.

## [0.5.0] - 2026-12-27

- Require NSH 0.11.1.

## [0.4.0] - 2026-12-24

- Require NSH 0.11.0.

## [0.3.0] - 2026-12-19

- Require NSH 0.10.1.

## [0.2.0] - 2026-12-09

- Unified root layout: the Rust crate is at the repository root, the TypeScript modules are in
  `tsx/`, and the package requires NSH 0.9.0.
- CI run [48341494908](https://github.com/SuperNSH/http/actions/runs/48341494908) passed every Linux, Windows, Android and web job; with GitHub's macOS runners unavailable, the macOS and iOS jobs' commands passed locally on 2026-12-09.

## [0.1.0] - 2026-11-24

- First release on crates.io.
