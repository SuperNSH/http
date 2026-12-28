use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Poll, Waker};
use std::time::Duration;

use nsh_core::prelude::timer;

use crate::client::{CallOptions, HttpClient};
use crate::error::Error;
use crate::retry::RetryPolicy;

const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(45);
const BYTE_ORDER_MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub id: Option<String>,
    pub event: String,
    pub data: String,
    pub retry: Option<Duration>,
}

#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    data: Vec<String>,
    event: Option<String>,
    retry: Option<Duration>,
    server_retry: Option<Duration>,
    pending_id: Option<String>,
    last_id: Option<String>,
    started: bool,
    skip_line_feed: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn resume(last_id: Option<String>) -> Self {
        Self {
            pending_id: last_id.clone(),
            last_id,
            ..Self::default()
        }
    }

    pub fn last_id(&self) -> Option<&str> {
        self.last_id.as_deref()
    }

    pub fn server_retry(&self) -> Option<Duration> {
        self.server_retry
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        self.buffer.extend_from_slice(bytes);
        if !self.started {
            if self.buffer.len() < BYTE_ORDER_MARK.len()
                && BYTE_ORDER_MARK.starts_with(&self.buffer)
            {
                return Vec::new();
            }
            if self.buffer.starts_with(&BYTE_ORDER_MARK) {
                self.buffer.drain(..BYTE_ORDER_MARK.len());
            }
            self.started = true;
        }
        let mut events = Vec::new();
        loop {
            if self.skip_line_feed && !self.buffer.is_empty() {
                if self.buffer[0] == b'\n' {
                    self.buffer.drain(..1);
                }
                self.skip_line_feed = false;
            }
            let Some((line_end, consumed)) = next_line(&self.buffer) else {
                break;
            };
            self.skip_line_feed =
                self.buffer[line_end] == b'\r' && line_end + 1 == self.buffer.len();
            let line = self.buffer[..line_end].to_vec();
            self.buffer.drain(..consumed);
            if let Some(event) = self.process(&line) {
                events.push(event);
            }
        }
        events
    }

    fn process(&mut self, line: &[u8]) -> Option<SseEvent> {
        let line = String::from_utf8_lossy(line).into_owned();
        if line.is_empty() {
            return self.dispatch();
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (&line[..], ""),
        };
        match field {
            "event" => self.event = Some(value.to_owned()),
            "data" => self.data.push(value.to_owned()),
            "id" if !value.contains('\0') => self.pending_id = Some(value.to_owned()),
            "retry" if value.bytes().all(|byte| byte.is_ascii_digit()) => {
                if let Ok(ms) = value.parse::<u64>() {
                    self.retry = Some(Duration::from_millis(ms));
                    self.server_retry = self.retry;
                }
            }
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<SseEvent> {
        self.last_id.clone_from(&self.pending_id);
        let data = self.data.join("\n");
        let event = (!data.is_empty()).then(|| SseEvent {
            id: self.last_id.clone(),
            event: self.event.take().unwrap_or_else(|| "message".to_owned()),
            data,
            retry: self.retry.take(),
        });
        self.data.clear();
        self.event = None;
        self.retry = None;
        event
    }
}

fn next_line(buffer: &[u8]) -> Option<(usize, usize)> {
    let end = buffer
        .iter()
        .position(|byte| *byte == b'\n' || *byte == b'\r')?;
    let skip = if buffer[end] == b'\r' && buffer.get(end + 1) == Some(&b'\n') {
        2
    } else {
        1
    };
    Some((end, end + skip))
}

#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<CancelState>);

#[derive(Debug, Default)]
struct CancelState {
    cancelled: AtomicBool,
    next_waiter: AtomicU64,
    waiters: Mutex<Vec<(u64, Waker)>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        let waiters = std::mem::take(&mut *self.waiters());
        for (_, waker) in waiters {
            waker.wake();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub fn wait(&self) -> Cancelled<'_> {
        Cancelled {
            token: self,
            id: self.0.next_waiter.fetch_add(1, Ordering::Relaxed),
        }
    }

    fn waiters(&self) -> MutexGuard<'_, Vec<(u64, Waker)>> {
        self.0
            .waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub struct Cancelled<'a> {
    token: &'a CancelToken,
    id: u64,
}

impl Future for Cancelled<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<()> {
        let mut waiters = self.token.waiters();
        if self.token.is_cancelled() {
            return Poll::Ready(());
        }
        waiters.retain(|(id, _)| *id != self.id);
        waiters.push((self.id, cx.waker().clone()));
        Poll::Pending
    }
}

impl Drop for Cancelled<'_> {
    fn drop(&mut self) {
        self.token.waiters().retain(|(id, _)| *id != self.id);
    }
}

struct Race<'a, F: Future> {
    fut: Pin<Box<F>>,
    cancelled: Cancelled<'a>,
}

impl<F: Future> Future for Race<'_, F> {
    type Output = Option<F::Output>;

    fn poll(self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        let this = Pin::into_inner(self);
        if this.cancelled.token.is_cancelled() {
            return Poll::Ready(None);
        }
        if let Poll::Ready(out) = this.fut.as_mut().poll(cx) {
            return Poll::Ready(Some(out));
        }
        if Poll::Ready(()) == Pin::new(&mut this.cancelled).poll(cx) {
            return Poll::Ready(None);
        }
        Poll::Pending
    }
}

fn until_cancelled<'a, F: Future>(fut: F, token: &'a CancelToken) -> Race<'a, F> {
    Race {
        fut: Box::pin(fut),
        cancelled: token.wait(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SseBackoff {
    initial: Duration,
    max: Duration,
    factor: f64,
}

impl Default for SseBackoff {
    fn default() -> Self {
        Self {
            initial: Duration::from_millis(1_000),
            max: Duration::from_millis(30_000),
            factor: 2.0,
        }
    }
}

impl SseBackoff {
    pub fn new(initial: Duration) -> Self {
        Self {
            initial,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_max(mut self, max: Duration) -> Self {
        self.max = max;
        self
    }

    #[must_use]
    pub fn with_factor(mut self, factor: f64) -> Self {
        self.factor = factor;
        self
    }

    fn delay(&self, failure: u32, server_retry: Option<Duration>) -> Duration {
        if let Some(retry) = server_retry {
            return retry;
        }
        let grown = self
            .initial
            .mul_f64(self.factor.powi(failure.saturating_sub(1) as i32));
        grown.min(self.max)
    }
}

pub struct EventSource {
    client: HttpClient,
    path: String,
    headers: Vec<(String, String)>,
    token: CancelToken,
    backoff: SseBackoff,
    max_attempts: u32,
    idle_timeout: Duration,
}

impl EventSource {
    pub fn new(client: HttpClient, path: impl Into<String>) -> Self {
        Self {
            client,
            path: path.into(),
            headers: Vec::new(),
            token: CancelToken::new(),
            backoff: SseBackoff::default(),
            max_attempts: u32::MAX,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
        }
    }

    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    #[must_use]
    pub fn with_token(mut self, token: CancelToken) -> Self {
        self.token = token;
        self
    }

    #[must_use]
    pub fn with_backoff(mut self, backoff: SseBackoff) -> Self {
        self.backoff = backoff;
        self
    }

    #[must_use]
    pub fn with_max_attempts(mut self, max_attempts: u32) -> Self {
        self.max_attempts = max_attempts;
        self
    }

    #[must_use]
    pub fn with_idle_timeout(mut self, idle_timeout: Duration) -> Self {
        self.idle_timeout = idle_timeout;
        self
    }

    pub fn token(&self) -> CancelToken {
        self.token.clone()
    }

    fn unfinished(&self) -> Error {
        Error::Network {
            message: format!(
                "the event stream did not finish within {:?}: the Rust client reads a \
                 Server-Sent Events response only after the server closes it, so it cannot \
                 follow a live stream. Use connectEventSource in TSX, or raise \
                 EventSource::with_idle_timeout for a server that closes later (Apple and \
                 Android give up after 60 s without data, whatever this is set to).",
                self.idle_timeout
            ),
        }
    }

    pub async fn listen(self, mut on_event: impl FnMut(SseEvent)) -> Result<(), Error> {
        let mut last_id: Option<String> = None;
        let mut server_retry: Option<Duration> = None;
        let mut failures = 0_u32;
        loop {
            if self.token.is_cancelled() {
                return Ok(());
            }
            let idle_ms = u64::try_from(self.idle_timeout.as_millis()).unwrap_or(u64::MAX);
            let mut options = CallOptions::new()
                .retry(RetryPolicy::off())
                .timeout_ms(idle_ms);
            for (name, value) in &self.headers {
                options = options.header(name, value);
            }
            if let Some(id) = last_id.as_ref().filter(|id| !id.is_empty()) {
                options = options.header("last-event-id", id);
            }
            let asked_at = nsh_core::time::now();
            let outcome = until_cancelled(
                self.client.execute("GET", &self.path, &options),
                &self.token,
            )
            .await;
            let response = match outcome {
                None => return Ok(()),
                Some(Err(status @ Error::HttpStatus { .. })) => return Err(status),
                Some(Err(Error::Timeout))
                    if !self.idle_timeout.is_zero()
                        && nsh_core::time::now().duration_since(asked_at) >= self.idle_timeout =>
                {
                    return Err(self.unfinished());
                }
                Some(Err(error)) if !error.is_retryable() => return Err(error),
                Some(Err(error)) => {
                    failures += 1;
                    if failures >= self.max_attempts {
                        return Err(error);
                    }
                    let delay = self.backoff.delay(failures, server_retry);
                    if until_cancelled(timer(delay), &self.token).await.is_none() {
                        return Ok(());
                    }
                    continue;
                }
                Some(Ok(response)) => response,
            };
            if !response
                .header("content-type")
                .is_some_and(|value| value.contains("text/event-stream"))
            {
                return Err(Error::Network {
                    message: format!(
                        "the SSE connect answered {} without a text/event-stream body",
                        response.status()
                    ),
                });
            }
            failures = 0;
            let mut parser = SseParser::resume(last_id.take());
            for event in parser.feed(&response.body) {
                if self.token.is_cancelled() {
                    return Ok(());
                }
                on_event(event);
            }
            last_id = parser.last_id().map(str::to_owned);
            server_retry = parser.server_retry().or(server_retry);
            let delay = self.backoff.delay(1, server_retry);
            if until_cancelled(timer(delay), &self.token).await.is_none() {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_event_data_and_retry_lines_build_events() {
        let mut parser = SseParser::new();
        let events = parser.feed(b"id: 7\nevent: tick\ndata: one\ndata: two\nretry: 2500\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id.as_deref(), Some("7"));
        assert_eq!(events[0].event, "tick");
        assert_eq!(events[0].data, "one\ntwo");
        assert_eq!(events[0].retry, Some(Duration::from_millis(2_500)));
        assert_eq!(parser.last_id(), Some("7"));
        let later = parser.feed(b"data: next\n\n");
        assert_eq!(later[0].id.as_deref(), Some("7"), "the id persists");
        assert_eq!(later[0].event, "message", "the type resets per event");
        assert_eq!(later[0].retry, None, "retry resets per event");
    }

    #[test]
    fn crlf_and_cr_line_endings_all_parse() {
        let mut parser = SseParser::new();
        let events = parser.feed(b"data: a\r\ndata: b\rdata: c\r\n\r\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "a\nb\nc");
    }

    #[test]
    fn comments_unknown_fields_and_empty_events_stay_out() {
        let mut parser = SseParser::new();
        assert!(parser.feed(b": keep-alive\nfoo: bar\n\n").is_empty());
        assert!(parser.feed(b"data: real\n\n").len() == 1);
        assert!(parser.feed(b"data:\n\n").is_empty());
    }

    #[test]
    fn chunk_splits_inside_lines_and_utf8_scalars_are_safe() {
        let full = "data: héllo 👋\n\n".as_bytes();
        let mut parser = SseParser::new();
        assert!(parser.feed(&full[..5]).is_empty());
        assert!(
            parser.feed(&full[5..12]).is_empty(),
            "mid-scalar feeds buffer"
        );
        let events = parser.feed(&full[12..]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "héllo 👋");
    }

    #[test]
    fn a_bom_is_dropped_and_an_invalid_retry_is_ignored() {
        let mut parser = SseParser::new();
        let events = parser.feed(b"\xEF\xBB\xBFdata: x\nretry: soon\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].retry, None);
        assert_eq!(events[0].data, "x");
    }

    #[test]
    fn an_id_with_a_nul_is_ignored() {
        let mut parser = SseParser::new();
        parser.feed(b"id: bad\0id\ndata: x\n\n");
        assert_eq!(parser.last_id(), None);
    }

    #[test]
    fn an_unterminated_line_waits_for_its_newline() {
        let mut parser = SseParser::new();
        assert!(parser.feed(b"data: lost").is_empty());
        let events = parser.feed(b"\n\n");
        assert_eq!(events.len(), 1, "the line completed by a later feed");
        assert_eq!(events[0].data, "lost");
    }

    #[test]
    fn backoff_grows_to_its_cap_and_the_server_retry_overrides_it() {
        let backoff = SseBackoff::new(Duration::from_millis(100))
            .with_max(Duration::from_millis(1_000))
            .with_factor(3.0);
        assert_eq!(backoff.delay(1, None), Duration::from_millis(100));
        assert_eq!(backoff.delay(2, None), Duration::from_millis(300));
        assert_eq!(backoff.delay(3, None), Duration::from_millis(900));
        assert_eq!(
            backoff.delay(4, None),
            Duration::from_millis(1_000),
            "capped"
        );
        assert_eq!(
            backoff.delay(9, Some(Duration::from_millis(40))),
            Duration::from_millis(40),
            "the server's retry wins"
        );
    }
}
