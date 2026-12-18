# HTTP client: brief

An HTTP client and network monitor for Native Shell (NSH) apps: one behavior list in Rust and in
TSX, wrapping the transport NSH already provides.

## Options

- NSH's own fetch: `nsh_core::prelude::fetch` in Rust, the global `fetch` in TSX. It passes through
  `capabilities.network`, the engine's stub network and the manual test clock.
- A direct HTTP crate (reqwest, ureq): bypasses capabilities and NSH's stubs, and does not compile for
  wasm32.
- An npm client (ky, ofetch, axios): runs on QuickJS but only adds weight over `fetch`; none knows
  about `ERR_ACCESS_DENIED` or NSH's stub network.

## Recommended path

Wrap the platform fetch on both sides: a Rust crate for Rust apps and a TSX module for TSX apps. The
library supplies what the platform lacks: base URLs, typed JSON decoding, one six-case error taxonomy,
timeouts composed with cancellation, retries that honor `Retry-After`, ordered middleware,
single-flight token refresh, multipart, streaming, SSE, and a monitor with honest timings.

The measured comparison is in [decisions.md](decisions.md). Raw runs are under
[docs/evidence/decision/](evidence/decision/).

## Edge cases to design for

- A caller's cancel must win over a timeout, and a refusal by `capabilities.network` must stay
  distinct from a network failure.
- Retries only on idempotent methods by default; a POST never retries; a request that started a body
  stream never retries.
- Ten parallel 401s share one token refresh and all replay with the fresh token.
- The Rust transport resolves with the whole body, so `ttfbMs` is `null` there; TSX measures it at
  response headers. Live streaming and live SSE are TSX-only; Rust's download helper reports once
  at the end and its SSE reader sees a completed body.
- Live tests need the local echo server (`tools/echo-server`) and never an external service.

## Research status

The transport decision was measured on NSH 0.4.0 and re-measured on 0.6.0; the library now requires
NSH 0.10.0. [STATUS.md](STATUS.md) keeps the evidence and the unverified items.
