# Goals

Give Rust and TSX apps in Native Shell the same HTTP client behavior, and make every behavior
provable in both suites.

## Acceptance criteria

- **One behavior list.** [behavior.md](behavior.md) names every row and the Rust and TypeScript test
  that covers it; the suites stay 1:1.
- **Coded errors only.** Every failure is one of six cases: `network`, `timeout`, `cancelled`,
  `refused` (by `capabilities.network`), `http-status` (carrying the decoded body), `decode`.
  The same case names appear in Rust and TypeScript.
- **Resolve exactly once.** A call ends in a value, a coded failure, or a cancel; timeouts and caller
  cancellation are composed, never raced into a hang.
- **Retries are bounded and honest.** Backoff and jitter run on NSH's clock, `Retry-After` (seconds
  or HTTP-date) wins over the backoff, idempotent methods only by default, and a POST or a streamed
  body is never retried.
- **Auth has one flight.** Parallel 401s share one refresh; every request replays with the new token.
- **The monitor does not invent numbers.** One `NetworkEvent` per attempt; `ttfbMs` is measured in
  TSX at response headers and is `null` from Rust, whose transport resolves with the whole body.
  Secrets in URLs and headers are redacted by default.
- **Both languages tested.** Rust integration tests live in `tests/`; TSX unit and live tests live in
  `examples/tsx-app/tests/`. The `nsh-query` integration is TSX-only. Live tests are opt-in: Rust
  carries `#[ignore]`, TypeScript files skip loudly without the echo server.

## Gates

CI runs, per the standard:

- `cargo fmt --all -- --check`, and the same in `examples/rust-app`.
- `cargo clippy -p nsh-http --all-targets --all-features -- -D warnings` and the library tests with
  `--include-ignored` on Linux, macOS and Windows.
- `cargo clippy --all-targets -- -D warnings` and `cargo test -- --include-ignored` in
  `examples/rust-app`.
- `scripts/publish-crates.sh verify` and `scripts/check-nsh-add.sh`.
- Targeted clippy for `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `aarch64-linux-android` and
  `wasm32-unknown-unknown`.
- `nsh check`, `nsh build` (no warnings) and `nsh test` in `examples/tsx-app`, `examples/demo`
  and `examples/monitor-app`.
- `nsh package` for `examples/demo` on all nine targets.

No claim may describe a platform behavior a CI runner did not show.
