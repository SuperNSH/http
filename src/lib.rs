use nsh_core::prelude::{Registry, native_module};

mod auth;
mod client;
mod error;
mod etag;
mod middleware;
mod mock;
mod retry;

pub mod monitor;
pub mod multipart;
pub mod sse;
pub mod streaming;

pub mod prelude {
    pub use crate::client::{CallOptions, HttpClient, NshTransport};
    pub use crate::error::Error;
    pub use crate::etag::{ConditionalGet, etag_of, max_age_ms};
    pub use crate::middleware::{Middleware, Next, Request, Response};
    pub use crate::mock::MockTransport;
    pub use crate::monitor::{Monitor, MonitorBuilder, NetworkEvent, Observer, Sampling, Stats};
    pub use crate::retry::{RetryPolicy, parse_retry_after};
    pub use crate::{TokenProvider, Transport};
}

pub use crate::auth::TokenProvider;
pub use crate::client::{
    CallOptions, DEFAULT_TIMEOUT_MS, HttpClient, HttpClientBuilder, NshTransport, Transport,
};
pub use crate::error::Error;
pub use crate::etag::{ConditionalGet, etag_of, max_age_ms};
pub use crate::middleware::{BoxFuture, Middleware, Next, Request, Response};
pub use crate::mock::MockTransport;
pub use crate::monitor::{Monitor, MonitorBuilder, NetworkEvent, Observer, Sampling, Stats};
pub use crate::retry::{
    RetryPolicy, format_http_date, is_idempotent, parse_http_date, parse_retry_after,
};

// why: an nsh module needs a #[native_module] item, even one that registers nothing.
#[native_module("nsh-http/native")]
fn native(_registry: &mut Registry) {}
