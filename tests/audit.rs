#[path = "common/scenario.rs"]
mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nsh_core::platform::{HttpCache, HttpHead, HttpRequest};
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_http::multipart::MultipartForm;
use nsh_http::sse::{CancelToken, EventSource, SseParser};
use nsh_http::{
    BoxFuture, CallOptions, ConditionalGet, Error, HttpClient, RetryPolicy, TokenProvider,
    Transport, parse_retry_after, streaming,
};
use nsh_testing::{Headless, StubNetwork, StubRoute};

struct Scripted<F>(F);

impl<F> Transport for Scripted<F>
where
    F: Fn(HttpRequest) -> BoxFuture<Result<HttpResponse, String>> + Send + Sync + 'static,
{
    fn fetch(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, String>> {
        (self.0)(request)
    }
}

fn answer(status: u16, headers: &[(&str, &str)], body: &str) -> HttpResponse {
    HttpResponse {
        head: HttpHead {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            ..HttpHead::default()
        },
        body: body.as_bytes().to_vec(),
    }
}

fn ready(response: HttpResponse) -> BoxFuture<Result<HttpResponse, String>> {
    Box::pin(async move { Ok(response) })
}

fn silent() -> BoxFuture<Result<HttpResponse, String>> {
    Box::pin(std::future::pending())
}

fn scripted<F>(handler: F) -> nsh_http::HttpClientBuilder
where
    F: Fn(HttpRequest) -> BoxFuture<Result<HttpResponse, String>> + Send + Sync + 'static,
{
    HttpClient::builder()
        .base_url(common::TEST_BASE)
        .transport(Arc::new(Scripted(handler)))
}

fn start(root: Root) -> Headless {
    let mut config = EngineConfig::new(root);
    config.clock = common::manual_clock();
    config.network = Some(Arc::new(
        StubNetwork::new(Vec::<(String, StubRoute)>::new()),
    ));
    Headless::start(config).unwrap()
}

fn texts(app: &Headless) -> Vec<String> {
    app.screen()
        .texts()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn finished(app: &mut Headless, within: Duration) -> Vec<String> {
    assert!(
        app.settle(),
        "the app did not settle before the clock moved"
    );
    app.fast_forward(within).unwrap();
    app.wait_for("text:done").unwrap();
    texts(app)
}

fn line(texts: &[String], wanted: &str) {
    assert!(
        texts.iter().any(|text| text == wanted),
        "no line {wanted:?} in {texts:?}"
    );
}

fn run_through(app: &mut Headless, time: Duration) -> Vec<String> {
    app.run_for(time).unwrap();
    app.wait_for("text:done").unwrap();
    texts(app)
}

macro_rules! scenario {
    ($name:ident, |$lines:ident| $body:block) => {
        #[component]
        fn $name() -> impl IntoElement {
            let scenario = common::scenario();
            let done = scenario.done;
            let $lines = scenario.lines;
            spawn(async move {
                {
                    $body
                }
                done.set(true);
            });
            scenario.view()
        }
    };
}

fn say(lines: Signal<Vec<String>>, text: impl Into<String>) {
    let text = text.into();
    lines.update(|all| all.push(text));
}

struct CountingTokens(Arc<AtomicUsize>);

impl TokenProvider for CountingTokens {
    fn token(&self) -> BoxFuture<Result<String, String>> {
        let generation = self.0.load(Ordering::SeqCst);
        Box::pin(async move { Ok(format!("token-{generation}")) })
    }

    fn refresh(&self, _expired: &str) -> BoxFuture<Result<String, String>> {
        let generation = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        Box::pin(async move { Ok(format!("token-{generation}")) })
    }
}

scenario!(LateUnauthorized, |lines| {
    let refreshes = Arc::new(AtomicUsize::new(0));
    let client = scripted(|request: HttpRequest| {
        let stale = request
            .headers
            .iter()
            .any(|(_, value)| value == "Bearer token-0");
        let slow = request.url.ends_with("/slow");
        Box::pin(async move {
            if stale {
                timer(Duration::from_millis(if slow { 100 } else { 10 })).await;
            }
            Ok(answer(if stale { 401 } else { 200 }, &[], "null"))
        })
    })
    .token_provider(Arc::new(CountingTokens(refreshes.clone())))
    .build();
    let slow = client.clone();
    let slow = spawn(async move { slow.delete::<()>("/slow").await.is_ok() });
    let fast = client.delete::<()>("/fast").await.is_ok();
    let slow = slow.await;
    say(lines, format!("ok {fast} {slow}"));
    say(
        lines,
        format!("refreshes {}", refreshes.load(Ordering::SeqCst)),
    );
});

#[test]
fn a_401_that_arrives_after_the_refresh_replays_without_refreshing_again() {
    let mut app = start(Root::of::<LateUnauthorized>());
    let texts = finished(&mut app, Duration::from_secs(1));
    line(&texts, "ok true true");
    line(&texts, "refreshes 1");
}

scenario!(SilentStream, |lines| {
    let client = scripted(|_| silent()).without_timeout().build();
    let outcome = EventSource::new(client, "/sse").listen(|_| {}).await;
    say(lines, format!("ended {}", outcome.is_err()));
});

#[test]
fn an_event_stream_that_never_completes_ends_with_an_error() {
    let mut app = start(Root::of::<SilentStream>());
    let texts = finished(&mut app, Duration::from_secs(120));
    line(&texts, "ended true");
}

scenario!(IdleOff, |lines| {
    let client = scripted(|_| silent()).without_timeout().build();
    let source = EventSource::new(client, "/sse").with_idle_timeout(Duration::ZERO);
    let token = source.token();
    let listening = spawn(source.listen(|_| {}));
    timer(Duration::from_secs(600)).await;
    token.cancel();
    say(
        lines,
        format!("open until closed {}", listening.await.is_ok()),
    );
});

#[test]
fn a_zero_idle_timeout_leaves_a_silent_stream_open() {
    let mut app = start(Root::of::<IdleOff>());
    let texts = finished(&mut app, Duration::from_secs(601));
    line(&texts, "open until closed true");
}

scenario!(SharedToken, |lines| {
    let token = CancelToken::new();
    let client = scripted(|_| silent()).without_timeout().build();
    let first = EventSource::new(client.clone(), "/one").with_token(token.clone());
    let second = EventSource::new(client, "/two").with_token(token.clone());
    let first = spawn(async move { first.listen(|_| {}).await.is_ok() });
    let second = spawn(async move { second.listen(|_| {}).await.is_ok() });
    timer(Duration::from_millis(10)).await;
    token.cancel();
    let first = first.await;
    let second = second.await;
    say(lines, format!("stopped {first} {second}"));
});

#[test]
fn one_token_stops_every_source_that_shares_it() {
    let mut app = start(Root::of::<SharedToken>());
    let texts = finished(&mut app, Duration::from_secs(1));
    line(&texts, "stopped true true");
}

scenario!(RefusedStream, |lines| {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let client = scripted(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err("this host is not granted by capabilities.network".to_owned()) })
    })
    .build();
    let outcome = EventSource::new(client, "/sse").listen(|_| {}).await;
    say(
        lines,
        format!(
            "refused {}",
            matches!(outcome, Err(Error::RefusedByCapability { .. }))
        ),
    );
    say(lines, format!("calls {}", calls.load(Ordering::SeqCst)));
});

#[test]
fn a_refused_event_stream_returns_instead_of_reconnecting_forever() {
    let mut app = start(Root::of::<RefusedStream>());
    let texts = finished(&mut app, Duration::from_secs(5));
    line(&texts, "refused true");
    line(&texts, "calls 1");
}

scenario!(RetryLineAlone, |lines| {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let client = scripted(move |_| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            ready(answer(
                200,
                &[("content-type", "text/event-stream")],
                "retry: 4000\n\n",
            ))
        } else {
            silent()
        }
    })
    .build();
    let source = EventSource::new(client, "/sse");
    let token = source.token();
    let listening = spawn(source.listen(|_| {}));
    timer(Duration::from_millis(3_000)).await;
    say(lines, format!("early {}", calls.load(Ordering::SeqCst)));
    timer(Duration::from_millis(1_500)).await;
    say(lines, format!("late {}", calls.load(Ordering::SeqCst)));
    token.cancel();
    let _ = listening.await;
});

#[test]
fn a_retry_line_in_a_block_without_data_sets_the_reconnect_delay() {
    let mut app = start(Root::of::<RetryLineAlone>());
    app.run_for(Duration::from_secs(5)).unwrap();
    app.wait_for("text:done").unwrap();
    let texts = texts(&app);
    line(&texts, "early 1");
    line(&texts, "late 2");
}

#[test]
fn a_crlf_cut_across_two_chunks_is_one_line_end() {
    let mut parser = SseParser::new();
    assert!(parser.feed(b"data: a\r").is_empty());
    let events = parser.feed(b"\ndata: b\r\n\r\n");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].data, "a\nb");
}

#[test]
fn an_aborted_connection_is_a_network_failure_and_is_retried() {
    for message in [
        "Software caused connection abort",
        "io: An established connection was aborted by the software in your host machine. (os error 10053)",
    ] {
        let error = Error::classify(message.to_owned());
        assert!(matches!(error, Error::Network { .. }), "{error:?}");
        assert!(error.is_retryable());
    }
}

#[test]
fn a_platform_timeout_is_a_timeout() {
    for message in [
        "The request timed out.",
        "timeout",
        "timeout: recv response",
        "Read timed out",
        "io: Connection timed out (os error 110)",
    ] {
        assert_eq!(
            Error::classify(message.to_owned()),
            Error::Timeout,
            "{message}"
        );
    }
}

scenario!(DefaultTimeout, |lines| {
    let client = scripted(|_| silent()).retry(RetryPolicy::off()).build();
    let outcome = client.get::<()>("/hang").await;
    say(lines, format!("timeout {}", outcome == Err(Error::Timeout)));
});

#[test]
fn a_client_with_no_timeout_set_still_gives_up() {
    let mut app = start(Root::of::<DefaultTimeout>());
    let texts = finished(&mut app, Duration::from_secs(301));
    line(&texts, "timeout true");
}

scenario!(EmptyBody, |lines| {
    let client = scripted(|_| ready(answer(204, &[], ""))).build();
    let outcome = client.delete::<()>("/items/1").await;
    say(lines, format!("deleted {}", outcome.is_ok()));
});

#[test]
fn an_empty_success_body_decodes_as_null() {
    let mut app = start(Root::of::<EmptyBody>());
    let texts = finished(&mut app, Duration::from_millis(10));
    line(&texts, "deleted true");
}

static SENT: Mutex<Vec<HttpRequest>> = Mutex::new(Vec::new());

scenario!(RawRequests, |lines| {
    let client = scripted(|request: HttpRequest| {
        SENT.lock().unwrap().push(request);
        ready(answer(200, &[], "null"))
    })
    .build();
    let mut raw = HttpRequest::new("POST", "/raw").body(vec![0_u8, 1, 2]);
    raw.follow_redirects = false;
    raw.cache = HttpCache::NoStore;
    let _ = client.send_request(raw).await;
    let _ = client
        .execute(
            "GET",
            "/a/:identifier/:id",
            &CallOptions::new()
                .param("id", "../x")
                .param("identifier", "7"),
        )
        .await;
    say(lines, "sent");
});

#[test]
fn raw_requests_and_path_params_are_sent_as_given() {
    let mut app = start(Root::of::<RawRequests>());
    finished(&mut app, Duration::from_millis(10));
    let sent = SENT.lock().unwrap();
    assert_eq!(sent[0].url, format!("{}/raw", common::TEST_BASE));
    assert!(!sent[0].follow_redirects);
    assert_eq!(sent[0].cache, HttpCache::NoStore);
    assert!(
        !sent[0]
            .headers
            .iter()
            .any(|(_, value)| value == "application/json"),
        "{:?}",
        sent[0].headers
    );
    assert_eq!(sent[1].url, format!("{}/a/7/..%2Fx", common::TEST_BASE));
}

scenario!(StatusEvent, |lines| {
    let client = scripted(|_| ready(answer(404, &[], "gone")))
        .observe(Arc::new(move |event: &nsh_http::NetworkEvent| {
            say(
                lines,
                format!("error {}", event.error.clone().unwrap_or_default()),
            );
        }))
        .build();
    let _ = client.get::<()>("/missing").await;
});

#[test]
fn an_error_status_marks_the_network_event() {
    let mut app = start(Root::of::<StatusEvent>());
    let texts = finished(&mut app, Duration::from_millis(10));
    line(&texts, "error http 404");
}

#[test]
fn a_huge_year_in_retry_after_does_not_overflow() {
    for year in ["9223372036854775807", "-9223372036854775808"] {
        let value = format!("Wed, 01 Jan {year} 00:00:00 GMT");
        assert_eq!(parse_retry_after(&value, 0.0), None, "{value}");
    }
}

#[test]
fn a_no_store_response_is_not_remembered() {
    let mut cache = ConditionalGet::new();
    cache.observe(&answer(200, &[("etag", "\"a\"")], "{}"));
    assert_eq!(cache.etag(), Some("\"a\""));
    cache.observe(&answer(
        200,
        &[("etag", "\"b\""), ("cache-control", "no-store")],
        "{}",
    ));
    assert_eq!(cache.etag(), None);
}

struct SlowRefresh {
    current: Arc<Mutex<String>>,
    refreshes: Arc<AtomicUsize>,
    first_hangs: bool,
}

impl SlowRefresh {
    fn new(first_hangs: bool) -> (Arc<Self>, Arc<AtomicUsize>) {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let provider = Arc::new(Self {
            current: Arc::new(Mutex::new("stale".to_owned())),
            refreshes: refreshes.clone(),
            first_hangs,
        });
        (provider, refreshes)
    }
}

impl TokenProvider for SlowRefresh {
    fn token(&self) -> BoxFuture<Result<String, String>> {
        let current = self.current.lock().unwrap().clone();
        Box::pin(async move { Ok(current) })
    }

    fn refresh(&self, _expired: &str) -> BoxFuture<Result<String, String>> {
        let current = self.current.clone();
        let hangs = self.refreshes.fetch_add(1, Ordering::SeqCst) == 0 && self.first_hangs;
        Box::pin(async move {
            if hangs {
                std::future::pending::<()>().await;
            }
            timer(Duration::from_secs(3)).await;
            *current.lock().unwrap() = "fresh".to_owned();
            Ok("fresh".to_owned())
        })
    }
}

fn guarded(provider: Arc<SlowRefresh>) -> HttpClient {
    scripted(|request: HttpRequest| {
        let fresh = request
            .headers
            .iter()
            .any(|(_, value)| value == "Bearer fresh");
        ready(answer(if fresh { 200 } else { 401 }, &[], "null"))
    })
    .token_provider(provider)
    .retry(RetryPolicy::off())
    .without_timeout()
    .build()
}

scenario!(ImpatientLead, |lines| {
    let (provider, refreshes) = SlowRefresh::new(false);
    let client = guarded(provider);
    let impatient = client.clone();
    let impatient = spawn(async move {
        impatient
            .execute("GET", "/private", &CallOptions::new().timeout_ms(1_000))
            .await
    });
    timer(Duration::from_millis(1_500)).await;
    let patient = client.execute("GET", "/private", &CallOptions::new()).await;
    say(
        lines,
        format!("first {}", matches!(impatient.await, Err(Error::Timeout))),
    );
    say(lines, format!("second {}", patient.is_ok()));
    say(
        lines,
        format!("refreshes {}", refreshes.load(Ordering::SeqCst)),
    );
});

#[test]
fn a_caller_that_times_out_leaves_the_refresh_running_for_the_next_401() {
    let mut app = start(Root::of::<ImpatientLead>());
    let texts = run_through(&mut app, Duration::from_secs(5));
    line(&texts, "first true");
    line(&texts, "second true");
    line(&texts, "refreshes 1");
}

scenario!(HungRefresh, |lines| {
    let (provider, refreshes) = SlowRefresh::new(true);
    let client = guarded(provider);
    let first = client.execute("GET", "/private", &CallOptions::new()).await;
    say(
        lines,
        format!("first {}", matches!(first, Err(Error::Timeout))),
    );
    let second = client.execute("GET", "/private", &CallOptions::new()).await;
    say(lines, format!("second {}", second.is_ok()));
    say(
        lines,
        format!("refreshes {}", refreshes.load(Ordering::SeqCst)),
    );
});

#[test]
fn a_hung_refresh_ends_at_its_own_limit_and_the_next_401_refreshes_again() {
    let mut app = start(Root::of::<HungRefresh>());
    let texts = run_through(&mut app, Duration::from_secs(70));
    line(&texts, "first true");
    line(&texts, "second true");
    line(&texts, "refreshes 2");
}

fn slow_server() -> nsh_http::HttpClientBuilder {
    scripted(|_| {
        Box::pin(async {
            timer(Duration::from_secs(400)).await;
            Ok(answer(200, &[], "null"))
        })
    })
    .retry(RetryPolicy::off())
}

async fn transfers(client: HttpClient, options: CallOptions) -> [Result<(), Error>; 3] {
    let downloader = client.clone();
    let download_options = options.clone();
    let downloading = spawn(async move {
        streaming::download(&downloader, "/file", &download_options, None)
            .await
            .map(drop)
    });
    let uploader = client.clone();
    let upload_options = options.clone();
    let uploading = spawn(async move {
        streaming::upload_with(
            &uploader,
            "/file",
            "PUT",
            None,
            vec![1, 2, 3],
            &upload_options,
            None,
        )
        .await
        .map(drop)
    });
    let form = MultipartForm::new()
        .text("note", "hello")
        .send_with(&client, "/form", &options)
        .await
        .map(drop);
    [downloading.await, uploading.await, form]
}

scenario!(LongTransfers, |lines| {
    let client = slow_server().build();
    let plain = client.clone();
    let plain = spawn(async move {
        streaming::upload(&plain, "/file", "PUT", None, vec![1], None)
            .await
            .is_ok()
    });
    let form = client.clone();
    let form = spawn(async move { MultipartForm::new().send(&form, "/form").await.is_ok() });
    let all = transfers(client, CallOptions::new()).await;
    say(lines, format!("finished {}", all.iter().all(Result::is_ok)));
    say(lines, format!("plain {} {}", plain.await, form.await));
});

#[test]
fn the_default_time_limit_does_not_end_a_transfer() {
    let mut app = start(Root::of::<LongTransfers>());
    assert!(
        app.settle(),
        "the app did not settle before the clock moved"
    );
    app.fast_forward(Duration::from_secs(301)).unwrap();
    let texts = finished(&mut app, Duration::from_secs(100));
    line(&texts, "finished true");
    line(&texts, "plain true true");
}

scenario!(LimitedByTheClient, |lines| {
    let client = slow_server().timeout_ms(1_000).build();
    let all = transfers(client, CallOptions::new()).await;
    say(
        lines,
        format!(
            "ended {}",
            all.iter().all(|one| *one == Err(Error::Timeout))
        ),
    );
});

scenario!(LimitedByTheCall, |lines| {
    let client = slow_server().build();
    let all = transfers(client, CallOptions::new().timeout_ms(1_000)).await;
    say(
        lines,
        format!(
            "ended {}",
            all.iter().all(|one| *one == Err(Error::Timeout))
        ),
    );
});

#[test]
fn a_time_limit_the_app_sets_on_the_client_still_ends_a_transfer() {
    let mut app = start(Root::of::<LimitedByTheClient>());
    let texts = finished(&mut app, Duration::from_secs(5));
    line(&texts, "ended true");
}

#[test]
fn a_time_limit_the_app_sets_on_a_call_still_ends_a_transfer() {
    let mut app = start(Root::of::<LimitedByTheCall>());
    let texts = finished(&mut app, Duration::from_secs(5));
    line(&texts, "ended true");
}
