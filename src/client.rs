use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_core::access::parse_url;
use nsh_core::platform::{HttpBody, HttpCache, HttpHead, HttpRequest};
use nsh_core::prelude::{HttpResponse, Owner, spawn};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::auth::{Flight, LeadGuard, REFRESH_TIMEOUT, SingleFlight, TokenProvider};
use crate::error::Error;
use crate::middleware::{BoxFuture, Middleware, Request, Response, chain};
use crate::monitor::{NetworkEvent, Observer};
use crate::retry::{RetryPolicy, parse_retry_after};

pub trait Transport: Send + Sync + 'static {
    fn fetch(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, String>>;
}

pub struct NshTransport;

impl Transport for NshTransport {
    fn fetch(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, String>> {
        Box::pin(nsh_core::prelude::fetch(request))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallOptions {
    pub query: Vec<(String, String)>,
    pub params: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub timeout_ms: Option<u64>,
    pub retry: Option<RetryPolicy>,
    pub initiator: Option<String>,
}

pub const DEFAULT_TIMEOUT_MS: u64 = 300_000;

impl CallOptions {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn query(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.query.push((name.into(), value.into()));
        self
    }

    #[must_use]
    pub fn param(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.params.push((name.into(), value.into()));
        self
    }

    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    #[must_use]
    pub fn timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    #[must_use]
    pub fn without_timeout(mut self) -> Self {
        self.timeout_ms = Some(0);
        self
    }

    #[must_use]
    pub fn retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = Some(retry);
        self
    }

    #[must_use]
    pub fn initiator(mut self, initiator: impl Into<String>) -> Self {
        self.initiator = Some(initiator.into());
        self
    }
}

#[derive(Debug, Clone, Copy)]
struct Wire {
    follow_redirects: bool,
    cache: HttpCache,
    transfer: bool,
}

impl Default for Wire {
    fn default() -> Self {
        Self {
            follow_redirects: true,
            cache: HttpCache::Default,
            transfer: false,
        }
    }
}

impl Wire {
    fn transfer() -> Self {
        Self {
            transfer: true,
            ..Self::default()
        }
    }

    fn accepts(self, status: u16) -> bool {
        (200..300).contains(&status)
            || status == 304
            || (!self.follow_redirects && (300..400).contains(&status))
    }
}

static NEXT_EVENT_ID: AtomicU64 = AtomicU64::new(1);

struct Inner {
    base_url: String,
    headers: Vec<(String, String)>,
    timeout: Option<Duration>,
    transfer_timeout: Option<Duration>,
    retry: RetryPolicy,
    middleware: Vec<Arc<dyn Middleware>>,
    observer: Option<Observer>,
    token: Option<Arc<dyn TokenProvider>>,
    transport: Arc<dyn Transport>,
    initiator: Option<String>,
    refresh: Arc<SingleFlight>,
    noise: Mutex<u64>,
}

#[derive(Clone)]
pub struct HttpClient(Arc<Inner>);

impl Default for HttpClient {
    fn default() -> Self {
        Self::builder().build()
    }
}

impl HttpClient {
    pub fn builder() -> HttpClientBuilder {
        HttpClientBuilder {
            base_url: String::new(),
            headers: Vec::new(),
            timeout_ms: None,
            retry: RetryPolicy::default(),
            middleware: Vec::new(),
            observer: None,
            token: None,
            transport: Arc::new(NshTransport),
            initiator: None,
        }
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        self.get_with(path, &CallOptions::new()).await
    }

    pub async fn get_with<T: DeserializeOwned>(
        &self,
        path: &str,
        options: &CallOptions,
    ) -> Result<T, Error> {
        self.decode(self.execute("GET", path, options).await?)
    }

    pub async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, Error> {
        self.method_with_body("POST", path, body, &CallOptions::new())
            .await
    }

    pub async fn post_with<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        options: &CallOptions,
    ) -> Result<T, Error> {
        self.method_with_body("POST", path, body, options).await
    }

    pub async fn put<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, Error> {
        self.method_with_body("PUT", path, body, &CallOptions::new())
            .await
    }

    pub async fn put_with<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        options: &CallOptions,
    ) -> Result<T, Error> {
        self.method_with_body("PUT", path, body, options).await
    }

    pub async fn patch<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, Error> {
        self.method_with_body("PATCH", path, body, &CallOptions::new())
            .await
    }

    pub async fn patch_with<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        options: &CallOptions,
    ) -> Result<T, Error> {
        self.method_with_body("PATCH", path, body, options).await
    }

    pub async fn delete<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        self.decode(self.execute("DELETE", path, &CallOptions::new()).await?)
    }

    pub async fn delete_with<T: DeserializeOwned>(
        &self,
        path: &str,
        options: &CallOptions,
    ) -> Result<T, Error> {
        self.decode(self.execute("DELETE", path, options).await?)
    }

    pub async fn execute(
        &self,
        method: &str,
        path: &str,
        options: &CallOptions,
    ) -> Result<HttpResponse, Error> {
        self.run(method, path, None, options, Wire::default()).await
    }

    pub(crate) async fn transfer(
        &self,
        method: &str,
        url: &str,
        body: Option<Vec<u8>>,
        options: &CallOptions,
    ) -> Result<HttpResponse, Error> {
        let body = body.map(|bytes| {
            let content_type = sniffed_content_type(&bytes);
            (bytes, content_type)
        });
        self.run(method, url, body, options, Wire::transfer()).await
    }

    async fn method_with_body<B: Serialize, T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: &B,
        options: &CallOptions,
    ) -> Result<T, Error> {
        let bytes = serde_json::to_vec(body).map_err(|e| Error::Decode {
            message: e.to_string(),
            body: String::new(),
        })?;
        let body = Some((bytes, "application/json"));
        let response = self
            .run(method, path, body, options, Wire::default())
            .await?;
        self.decode(response)
    }

    async fn run(
        &self,
        method: &str,
        path: &str,
        body: Option<(Vec<u8>, &str)>,
        options: &CallOptions,
        wire: Wire,
    ) -> Result<HttpResponse, Error> {
        if let Some((name, _)) = options
            .params
            .iter()
            .find(|(_, value)| value == "." || value == "..")
        {
            return Err(Error::Network {
                message: format!("the path param `{name}` cannot be \".\" or \"..\""),
            });
        }
        let url = self.resolve(path, &options.params, &options.query)?;
        let body = body.map(|(bytes, content_type)| (bytes, content_type.to_owned()));
        self.run_url(method, &url, body, options, wire, None).await
    }

    fn resolve(
        &self,
        path: &str,
        params: &[(String, String)],
        query: &[(String, String)],
    ) -> Result<String, Error> {
        let base = &self.0.base_url;
        if base.is_empty() && !is_absolute(path) {
            return Err(Error::Network {
                message: "no base url is set on this client (HttpClient::builder().base_url(..))"
                    .to_owned(),
            });
        }
        Ok(build_url(base, path, params, query))
    }

    pub async fn send_request(&self, request: HttpRequest) -> Result<HttpResponse, Error> {
        let HttpRequest {
            method,
            url,
            headers,
            body,
            follow_redirects,
            cache,
        } = request;
        let body = match body {
            HttpBody::Empty => None,
            HttpBody::Bytes(bytes) => {
                let content_type = sniffed_content_type(&bytes).to_owned();
                Some((bytes, content_type))
            }
            HttpBody::Shared(data) => {
                let bytes = data.bytes().to_vec();
                let content_type = sniffed_content_type(&bytes).to_owned();
                Some((bytes, content_type))
            }
            HttpBody::Stream => return Err(stream_unsupported()),
        };
        let url = if is_absolute(&url) {
            url
        } else {
            self.resolve(&url, &[], &[])?
        };
        let options = CallOptions {
            headers,
            ..CallOptions::default()
        };
        let wire = Wire {
            follow_redirects,
            cache,
            transfer: false,
        };
        self.run_url(&method, &url, body, &options, wire, None)
            .await
    }

    async fn run_url(
        &self,
        method: &str,
        url: &str,
        body: Option<(Vec<u8>, String)>,
        options: &CallOptions,
        wire: Wire,
        forced_token: Option<String>,
    ) -> Result<HttpResponse, Error> {
        let client = &self.0;
        let replayed = forced_token.is_some();
        let retry = options
            .retry
            .clone()
            .unwrap_or_else(|| client.retry.clone());
        let timeout = match options.timeout_ms {
            Some(0) => None,
            Some(ms) => Some(Duration::from_millis(ms)),
            None if wire.transfer => client.transfer_timeout,
            None => client.timeout,
        };
        let mut attempts_done = 0_u32;
        loop {
            let refreshes_seen = client.refresh.refreshes();
            let (outcome, sent_token) = self
                .attempt(
                    method,
                    url,
                    body.as_ref(),
                    options,
                    wire,
                    timeout,
                    forced_token.clone(),
                )
                .await;
            attempts_done += 1;
            let outcome = outcome.and_then(|response| {
                if wire.accepts(response.status) {
                    Ok(response)
                } else {
                    Err(Error::HttpStatus {
                        status: response.status,
                        body: String::from_utf8_lossy(&response.body).into_owned(),
                        headers: response.headers,
                    })
                }
            });
            match outcome {
                Ok(response) => {
                    return Ok(HttpResponse {
                        head: HttpHead {
                            status: response.status,
                            headers: response.headers,
                            ..HttpHead::default()
                        },
                        body: response.body,
                    });
                }
                Err(error) => {
                    if retry.should_retry(method, &error, false, attempts_done) {
                        let after = retry_after_of(&error);
                        let delay = {
                            let mut noise = client
                                .noise
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            retry.delay_ms(attempts_done, after, &mut noise)
                        };
                        nsh_core::prelude::timer(Duration::from_millis(delay)).await;
                        continue;
                    }
                    if let (
                        Error::HttpStatus { status: 401, .. },
                        true,
                        Some(provider),
                        Some(expired),
                    ) = (
                        &error,
                        !replayed,
                        client.token.as_ref(),
                        sent_token.as_deref(),
                    ) {
                        let joined = match client.refresh.begin(refreshes_seen) {
                            Flight::Fresh(token) => Ok(Ok(token)),
                            Flight::Follow => Timed::new(client.refresh.wait(), timeout).await,
                            Flight::Lead(guard) => {
                                start_refresh(guard, provider.clone(), expired.to_owned());
                                Timed::new(client.refresh.wait(), timeout).await
                            }
                        };
                        match joined {
                            Ok(Ok(fresh)) => {
                                return Box::pin(self.run_url(
                                    method,
                                    url,
                                    body,
                                    options,
                                    wire,
                                    Some(fresh),
                                ))
                                .await;
                            }
                            Ok(Err(refused)) => return Err(refused),
                            Err(()) => return Err(Error::Timeout),
                        }
                    }
                    return Err(error);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn attempt(
        &self,
        method: &str,
        url: &str,
        body: Option<&(Vec<u8>, String)>,
        options: &CallOptions,
        wire: Wire,
        timeout: Option<Duration>,
        forced_token: Option<String>,
    ) -> (Result<Response, Error>, Option<String>) {
        let client = &self.0;
        let mut headers = client.headers.clone();
        for (name, value) in &options.headers {
            set_header(&mut headers, name, value);
        }
        let token_limit = if wire.transfer {
            timeout.or(client.timeout)
        } else {
            timeout
        };
        let token = match &client.token {
            Some(provider) if !has_header(&headers, "authorization") => match forced_token {
                Some(token) => Some(token),
                None => match Timed::new(provider.token(), token_limit).await {
                    Ok(Ok(token)) => Some(token),
                    Ok(Err(message)) => return (Err(Error::Network { message }), None),
                    Err(()) => return (Err(Error::Timeout), None),
                },
            },
            _ => None,
        };
        if let Some((bytes, content_type)) = body
            && !bytes.is_empty()
            && !has_header(&headers, "content-type")
        {
            set_header(&mut headers, "content-type", content_type);
        }
        if let Some(token) = &token {
            set_header(&mut headers, "authorization", &format!("Bearer {token}"));
        }
        let request = HttpRequest {
            method: method.to_owned(),
            url: url.to_owned(),
            headers,
            body: body.map_or(HttpBody::Empty, |(bytes, _)| HttpBody::Bytes(bytes.clone())),
            follow_redirects: wire.follow_redirects,
            cache: wire.cache,
        };

        let started_at_ms = nsh_core::time::unix_ms();
        let t0 = nsh_core::time::now();
        let id = format!("nsh-http-{}", NEXT_EVENT_ID.fetch_add(1, Ordering::Relaxed));

        let transport = client.transport.clone();
        let middleware = client.middleware.clone();
        let outcome = send(&middleware, transport, request.clone(), wire, timeout).await;

        if let Some(observer) = &client.observer {
            let mut event = network_event(&id, &request, &outcome, started_at_ms, t0);
            if let Ok(response) = &outcome
                && !wire.accepts(response.status)
            {
                event.error = Some(format!("http {}", response.status));
            }
            event.initiator = options
                .initiator
                .clone()
                .or_else(|| client.initiator.clone());
            observer(&event);
        }
        (outcome, token)
    }

    fn decode<T: DeserializeOwned>(&self, response: HttpResponse) -> Result<T, Error> {
        if response.status() == 304 {
            return Err(Error::HttpStatus {
                status: 304,
                body: String::new(),
                headers: response.head.headers,
            });
        }
        let body = if response.body.is_empty() {
            b"null".as_slice()
        } else {
            &response.body
        };
        serde_json::from_slice::<T>(body).map_err(|message| Error::Decode {
            message: message.to_string(),
            body: String::from_utf8_lossy(&response.body).into_owned(),
        })
    }
}

async fn send(
    middleware: &[Arc<dyn Middleware>],
    transport: Arc<dyn Transport>,
    request: HttpRequest,
    wire: Wire,
    timeout: Option<Duration>,
) -> Result<Response, Error> {
    let terminal = Box::new(
        move |request: Request| -> BoxFuture<Result<Response, Error>> {
            Box::pin(async move {
                let http = HttpRequest {
                    method: request.method,
                    url: request.url,
                    headers: request.headers,
                    body: if request.body.is_empty() {
                        HttpBody::Empty
                    } else {
                        HttpBody::Bytes(request.body)
                    },
                    follow_redirects: wire.follow_redirects,
                    cache: wire.cache,
                };
                match Timed::new(transport.fetch(http), timeout).await {
                    Ok(Ok(response)) => Ok(Response {
                        status: response.status(),
                        headers: response.head.headers,
                        body: response.body,
                    }),
                    Ok(Err(message)) => Err(Error::classify(message)),
                    Err(()) => Err(Error::Timeout),
                }
            })
        },
    );
    let whole = chain(middleware, terminal);
    let request = Request {
        method: request.method,
        url: request.url,
        headers: request.headers,
        body: match request.body {
            HttpBody::Empty | HttpBody::Stream => Vec::new(),
            HttpBody::Bytes(bytes) => bytes,
            HttpBody::Shared(data) => data.bytes().to_vec(),
        },
    };
    whole(request).await
}

pub(crate) struct Timed<F> {
    fut: F,
    delay: Option<nsh_core::prelude::Delay>,
}

impl<F> Timed<F>
where
    F: Future + Unpin,
{
    pub(crate) fn new(fut: F, timeout: Option<Duration>) -> Self {
        Self {
            fut,
            delay: timeout.map(nsh_core::prelude::timer),
        }
    }
}

impl<F: Future + Unpin> Future for Timed<F> {
    type Output = Result<F::Output, ()>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        use std::task::Poll;
        if let Poll::Ready(value) = Pin::new(&mut self.fut).poll(cx) {
            return Poll::Ready(Ok(value));
        }
        if let Some(delay) = &mut self.delay
            && let Poll::Ready(()) = Pin::new(delay).poll(cx)
        {
            return Poll::Ready(Err(()));
        }
        Poll::Pending
    }
}

fn stream_unsupported() -> Error {
    Error::Network {
        message: "the Rust transport cannot stream a request body (docs/decisions.md, experiment 2): send bytes instead".to_owned(),
    }
}

fn start_refresh(guard: LeadGuard, provider: Arc<dyn TokenProvider>, expired: String) {
    Owner::detached().run(|| {
        spawn(async move {
            let refresh = provider.refresh(&expired);
            let result = match Timed::new(refresh, Some(REFRESH_TIMEOUT)).await {
                Ok(answer) => answer.map_err(|message| Error::Network { message }),
                Err(()) => Err(Error::Timeout),
            };
            guard.finish(result);
        });
    });
}

fn sniffed_content_type(bytes: &[u8]) -> &'static str {
    if serde_json::from_slice::<serde::de::IgnoredAny>(bytes).is_ok() {
        "application/json"
    } else {
        "application/octet-stream"
    }
}

fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn build_url(
    base: &str,
    path: &str,
    params: &[(String, String)],
    query: &[(String, String)],
) -> String {
    let path = fill_params(path, params);
    let base = base.trim_end_matches('/');
    let mut url = if is_absolute(&path) {
        path
    } else if base.is_empty() {
        format!("/{}", path.trim_start_matches('/'))
    } else {
        format!("{base}/{}", path.trim_start_matches('/'))
    };
    if !query.is_empty() {
        let pairs: Vec<String> = query
            .iter()
            .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
            .collect();
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&pairs.join("&"));
    }
    url
}

fn fill_params(path: &str, params: &[(String, String)]) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(at) = rest.find(':') {
        let after = &rest[at + 1..];
        let named = params
            .iter()
            .filter(|(name, _)| {
                after.strip_prefix(name.as_str()).is_some_and(|tail| {
                    !tail.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                })
            })
            .max_by_key(|(name, _)| name.len());
        out.push_str(&rest[..at]);
        match named {
            Some((name, value)) => {
                out.push_str(&encode(value));
                rest = &after[name.len()..];
            }
            None => {
                out.push(':');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_absolute(path: &str) -> bool {
    path.split_once("://").is_some_and(|(scheme, _)| {
        scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

fn set_header(headers: &mut Vec<(String, String)>, name: &str, value: &str) {
    if let Some(existing) = headers
        .iter_mut()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
    {
        existing.1 = value.to_owned();
    } else {
        headers.push((name.to_owned(), value.to_owned()));
    }
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
    headers
        .iter()
        .any(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
}

fn retry_after_of(error: &Error) -> Option<Duration> {
    let value = error
        .status_headers()
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
        .map(|(_, value)| value.clone())?;
    parse_retry_after(&value, nsh_core::time::unix_ms())
}

fn network_event(
    id: &str,
    request: &HttpRequest,
    outcome: &Result<Response, Error>,
    started_at_ms: f64,
    t0: nsh_core::time::Instant,
) -> NetworkEvent {
    let (host, path) = parse_url(&request.url).map_or_else(
        || (request.url.clone(), "/".to_owned()),
        |parts| {
            (
                parts.host.clone(),
                parts.path.split('?').next().unwrap_or("/").to_owned(),
            )
        },
    );
    NetworkEvent {
        id: id.to_owned(),
        method: request.method.clone(),
        url: request.url.clone(),
        host,
        path,
        status: outcome.as_ref().ok().map(|response| response.status),
        started_at_ms: started_at_ms.max(0.0) as u64,
        duration_ms: nsh_core::time::now().duration_since(t0).as_millis() as u64,
        ttfb_ms: None,
        request_bytes: Some(request_bytes_of(request) as u64),
        response_bytes: outcome
            .as_ref()
            .ok()
            .map(|response| response.body.len() as u64),
        error: outcome.as_ref().err().map(|error| error.to_string()),
        initiator: None,
    }
}

fn request_bytes_of(request: &HttpRequest) -> usize {
    match &request.body {
        HttpBody::Empty | HttpBody::Stream => 0,
        HttpBody::Bytes(bytes) => bytes.len(),
        HttpBody::Shared(data) => data.bytes().len(),
    }
}

pub struct HttpClientBuilder {
    base_url: String,
    headers: Vec<(String, String)>,
    timeout_ms: Option<u64>,
    retry: RetryPolicy,
    middleware: Vec<Arc<dyn Middleware>>,
    observer: Option<Observer>,
    token: Option<Arc<dyn TokenProvider>>,
    transport: Arc<dyn Transport>,
    initiator: Option<String>,
}

impl HttpClientBuilder {
    #[must_use]
    pub fn initiator(mut self, initiator: impl Into<String>) -> Self {
        self.initiator = Some(initiator.into());
        self
    }

    #[must_use]
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let (name, value) = (name.into(), value.into());
        set_header(&mut self.headers, &name, &value);
        self
    }

    #[must_use]
    pub fn timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    #[must_use]
    pub fn without_timeout(mut self) -> Self {
        self.timeout_ms = Some(0);
        self
    }

    #[must_use]
    pub fn retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    #[must_use]
    pub fn middleware(mut self, middleware: Arc<dyn Middleware>) -> Self {
        self.middleware.push(middleware);
        self
    }

    #[must_use]
    pub fn observe(mut self, observer: Observer) -> Self {
        self.observer = Some(observer);
        self
    }

    #[must_use]
    pub fn token_provider(mut self, token: Arc<dyn TokenProvider>) -> Self {
        self.token = Some(token);
        self
    }

    #[must_use]
    pub fn transport(mut self, transport: Arc<dyn Transport>) -> Self {
        self.transport = transport;
        self
    }

    #[must_use]
    pub fn build(self) -> HttpClient {
        HttpClient(Arc::new(Inner {
            base_url: self.base_url,
            headers: self.headers,
            timeout: Some(self.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS))
                .filter(|ms| *ms > 0)
                .map(Duration::from_millis),
            transfer_timeout: self
                .timeout_ms
                .filter(|ms| *ms > 0)
                .map(Duration::from_millis),
            retry: self.retry,
            middleware: self.middleware,
            observer: self.observer,
            token: self.token,
            transport: self.transport,
            initiator: self.initiator,
            refresh: Arc::default(),
            noise: Mutex::new(0x853c_49e6_748f_ea9b),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::build_url;

    #[test]
    fn an_absolute_path_ignores_the_base_and_query_joins_with_the_right_separator() {
        let query = [("a".to_owned(), "1".to_owned())];
        assert_eq!(
            build_url("http://base/", "http://other/x", &[], &[]),
            "http://other/x"
        );
        assert_eq!(
            build_url("http://base/", "/x", &[], &query),
            "http://base/x?a=1"
        );
        assert_eq!(
            build_url("http://base", "x?b=2", &[], &query),
            "http://base/x?b=2&a=1"
        );
    }
}
