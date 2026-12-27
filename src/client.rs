use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_core::access::parse_url;
use nsh_core::platform::{HttpBody, HttpCache, HttpHead, HttpRequest};
use nsh_core::prelude::HttpResponse;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::auth::{Flight, LeadGuard, SingleFlight, TokenProvider, Waited};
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
}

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
    pub fn retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = Some(retry);
        self
    }
}

static NEXT_EVENT_ID: AtomicU64 = AtomicU64::new(1);

struct Inner {
    base_url: String,
    headers: Vec<(String, String)>,
    timeout: Option<Duration>,
    retry: RetryPolicy,
    middleware: Vec<Arc<dyn Middleware>>,
    observer: Option<Observer>,
    token: Option<Arc<dyn TokenProvider>>,
    transport: Arc<dyn Transport>,
    refresh: SingleFlight,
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
        self.run(method, path, None, options, false, None).await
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
        let response = self
            .run(method, path, Some(bytes), options, false, None)
            .await?;
        self.decode(response)
    }

    async fn run(
        &self,
        method: &str,
        path: &str,
        body: Option<Vec<u8>>,
        options: &CallOptions,
        replayed: bool,
        forced_token: Option<String>,
    ) -> Result<HttpResponse, Error> {
        let client = &self.0;
        if client.base_url.is_empty() && !is_absolute(path) {
            return Err(Error::Network {
                message: "no base url is set on this client (HttpClient::builder().base_url(..))"
                    .to_owned(),
            });
        }
        let url = build_url(&client.base_url, path, &options.params, &options.query);
        let body = body.map_or(HttpBody::Empty, HttpBody::Bytes);
        self.run_url(method, &url, body, options, replayed, forced_token)
            .await
    }

    pub async fn send_request(&self, request: HttpRequest) -> Result<HttpResponse, Error> {
        let HttpRequest {
            method,
            url,
            headers,
            body,
            follow_redirects: _,
            cache: _,
        } = request;
        let options = CallOptions {
            headers,
            ..CallOptions::default()
        };
        self.run_url(&method, &url, body, &options, false, None)
            .await
    }

    async fn run_url(
        &self,
        method: &str,
        url: &str,
        body: HttpBody,
        options: &CallOptions,
        replayed: bool,
        forced_token: Option<String>,
    ) -> Result<HttpResponse, Error> {
        if body == HttpBody::Stream {
            return Err(stream_unsupported());
        }
        let bytes = match body {
            HttpBody::Bytes(bytes) => Some(bytes),
            HttpBody::Empty | HttpBody::Stream => None,
        };
        let client = &self.0;
        let retry = options
            .retry
            .clone()
            .unwrap_or_else(|| client.retry.clone());
        let timeout = options
            .timeout_ms
            .map(Duration::from_millis)
            .or(client.timeout);
        let mut attempts_done = 0_u32;
        loop {
            let refreshes_seen = client.refresh.refreshes();
            let sent = self
                .attempt(
                    method,
                    url,
                    bytes.clone(),
                    options,
                    timeout,
                    forced_token.clone(),
                )
                .await;
            attempts_done += 1;
            let (outcome, sent_token) = sent;
            let outcome = outcome.and_then(|response| {
                if (200..300).contains(&response.status) || response.status == 304 {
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
                        let fresh = match client.refresh.begin(refreshes_seen) {
                            Flight::Fresh(token) => Ok(token),
                            Flight::Lead(guard) => {
                                refresh_and_publish(guard, provider, expired).await
                            }
                            Flight::Follow => {
                                await_refresh(&client.refresh, provider, expired, refreshes_seen)
                                    .await
                            }
                        };
                        match fresh {
                            Ok(fresh) => {
                                return Box::pin(self.run_url(
                                    method,
                                    url,
                                    bytes.map_or(HttpBody::Empty, HttpBody::Bytes),
                                    options,
                                    true,
                                    Some(fresh),
                                ))
                                .await;
                            }
                            Err(message) => return Err(Error::Network { message }),
                        }
                    }
                    return Err(error);
                }
            }
        }
    }

    async fn attempt(
        &self,
        method: &str,
        url: &str,
        body: Option<Vec<u8>>,
        options: &CallOptions,
        timeout: Option<Duration>,
        forced_token: Option<String>,
    ) -> (Result<Response, Error>, Option<String>) {
        let client = &self.0;
        let token = match forced_token {
            Some(token) => Some(token),
            None => match &client.token {
                Some(provider) => match provider.token().await {
                    Ok(token) => Some(token),
                    Err(message) => {
                        let error = Error::Network { message };
                        return (Err(error), None);
                    }
                },
                None => None,
            },
        };

        let mut headers = client.headers.clone();
        for (name, value) in &options.headers {
            set_header(&mut headers, name, value);
        }
        if body.as_ref().is_some_and(|b| !b.is_empty())
            && !headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        {
            set_header(&mut headers, "content-type", "application/json");
        }
        if let Some(token) = &token {
            set_header(&mut headers, "authorization", &format!("Bearer {token}"));
        }
        let request = HttpRequest {
            method: method.to_owned(),
            url: url.to_owned(),
            headers,
            body: body.map_or(HttpBody::Empty, HttpBody::Bytes),
            follow_redirects: true,
            cache: HttpCache::Default,
        };

        let started_at_ms = nsh_core::time::unix_ms();
        let t0 = nsh_core::time::now();
        let id = format!("nsh-http-{}", NEXT_EVENT_ID.fetch_add(1, Ordering::Relaxed));

        let transport = client.transport.clone();
        let middleware = client.middleware.clone();
        let outcome = send(&middleware, transport, request.clone(), timeout).await;

        if let Some(observer) = &client.observer {
            observer(&network_event(&id, &request, &outcome, started_at_ms, t0));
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
        serde_json::from_slice::<T>(&response.body).map_err(|message| Error::Decode {
            message: message.to_string(),
            body: String::from_utf8_lossy(&response.body).into_owned(),
        })
    }
}

async fn send(
    middleware: &[Arc<dyn Middleware>],
    transport: Arc<dyn Transport>,
    request: HttpRequest,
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
                    follow_redirects: true,
                    cache: HttpCache::Default,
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
            HttpBody::Empty => Vec::new(),
            HttpBody::Bytes(bytes) => bytes,
            HttpBody::Stream => Vec::new(),
        },
    };
    whole(request).await
}

struct Timed<F> {
    fut: F,
    delay: Option<nsh_core::prelude::Delay>,
}

impl<F> Timed<F>
where
    F: Future + Unpin,
{
    fn new(fut: F, timeout: Option<Duration>) -> Self {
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

async fn await_refresh(
    flight: &SingleFlight,
    provider: &Arc<dyn TokenProvider>,
    expired: &str,
    seen: u64,
) -> Result<String, String> {
    loop {
        match flight.wait().await {
            Waited::Result(result) => return result,
            Waited::Abandoned => match flight.begin(seen) {
                Flight::Lead(guard) => {
                    return refresh_and_publish(guard, provider, expired).await;
                }
                Flight::Fresh(token) => return Ok(token),
                Flight::Follow => {}
            },
        }
    }
}

async fn refresh_and_publish(
    guard: LeadGuard<'_>,
    provider: &Arc<dyn TokenProvider>,
    expired: &str,
) -> Result<String, String> {
    let result = provider.refresh(expired).await;
    guard.finish(result.clone());
    result
}

fn encode_query(value: &str) -> String {
    encode(value, false)
}

fn encode_param(value: &str) -> String {
    encode(value, true)
}

fn encode(value: &str, allow_slash: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~')
            || (allow_slash && byte == b'/');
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
    let mut path = path.to_owned();
    for (name, value) in params {
        path = path.replace(&format!(":{name}"), &encode_param(value));
    }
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
            .map(|(name, value)| format!("{}={}", encode_query(name), encode_query(value)))
            .collect();
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&pairs.join("&"));
    }
    url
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
}

impl HttpClientBuilder {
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
        self.timeout_ms = None;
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
            timeout: self.timeout_ms.map(Duration::from_millis),
            retry: self.retry,
            middleware: self.middleware,
            observer: self.observer,
            token: self.token,
            transport: self.transport,
            refresh: SingleFlight::default(),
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
