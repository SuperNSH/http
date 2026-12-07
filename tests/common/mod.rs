use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use nsh_core::prelude::*;
use nsh_engine::{Clock, EngineConfig, Root};
use nsh_http::{HttpClient, HttpClientBuilder, NetworkEvent, Observer};
use nsh_testing::{Headless, StubNetwork, StubResponse, StubRoute};

pub const TEST_BASE: &str = "http://127.0.0.1:8123";

pub const ORIGIN_MS: u64 = 1_767_258_000_000;

#[allow(dead_code)]
pub fn manual_clock() -> Clock {
    Clock::manual(SystemTime::UNIX_EPOCH + Duration::from_millis(ORIGIN_MS))
}

#[allow(dead_code)]
pub fn json(status: u16, body: &str) -> StubResponse {
    let mut response = StubResponse::default();
    response.status = status;
    response.headers = vec![("content-type".to_owned(), "application/json".to_owned())];
    response.body = body.as_bytes().to_vec();
    response
}

#[allow(dead_code)]
pub fn json_with_headers(status: u16, body: &str, headers: &[(&str, &str)]) -> StubResponse {
    let mut response = json(status, body);
    response.headers.extend(
        headers
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned())),
    );
    response
}

#[allow(dead_code)]
pub fn delayed(response: StubResponse, delay: Duration) -> StubResponse {
    let mut response = response;
    response.delay = delay;
    response
}

#[allow(dead_code)]
pub fn failing(message: &str) -> StubResponse {
    let mut response = StubResponse::default();
    response.error = Some(message.to_owned());
    response
}

#[allow(dead_code)]
pub fn route(key: &str, response: StubResponse) -> (String, StubRoute) {
    (key.to_owned(), StubRoute::Response(response))
}

#[allow(dead_code)]
pub fn collector() -> (Arc<Mutex<Vec<NetworkEvent>>>, Observer) {
    let events: Arc<Mutex<Vec<NetworkEvent>>> = Arc::default();
    let sink = events.clone();

    let observer: Observer = Arc::new(move |event| {
        sink.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event.clone());
    });
    (events, observer)
}

pub struct Rig {
    pub app: Headless,
    #[allow(dead_code)]
    pub network: Arc<StubNetwork>,
    #[allow(dead_code)]
    pub events: Arc<Mutex<Vec<NetworkEvent>>>,
}

pub struct Fixture<R> {
    #[allow(dead_code)]
    pub clock: Clock,
    #[allow(dead_code)]
    pub network: Arc<StubNetwork>,
    #[allow(dead_code)]
    pub events: Arc<Mutex<Vec<NetworkEvent>>>,
    pub client: HttpClient,
    #[allow(dead_code)]
    pub extra: R,
}

pub fn fixture<R>(
    routes: Vec<(String, StubRoute)>,
    client: impl FnOnce(HttpClientBuilder) -> HttpClient,
    extra: R,
) -> Fixture<R> {
    let clock = manual_clock();
    let network = Arc::new(StubNetwork::new(routes).with_clock(clock.clone()));
    let (events, observer) = collector();
    let client = client(HttpClient::builder().base_url(TEST_BASE).observe(observer));
    Fixture {
        clock,
        network,
        events,
        client,
        extra,
    }
}

impl<R> Fixture<R> {
    #[allow(dead_code)]
    pub fn start(
        cell: &'static OnceLock<Fixture<R>>,
        routes: Vec<(String, StubRoute)>,
        client: impl FnOnce(HttpClientBuilder) -> HttpClient,
        extra: R,
        make_root: impl FnOnce(&Fixture<R>) -> Root,
    ) -> Rig {
        let fixture = cell.get_or_init(|| fixture(routes, client, extra));
        let mut config = EngineConfig::new(make_root(fixture));
        config.clock = fixture.clock.clone();
        config.network = Some(fixture.network.clone());
        Rig {
            app: Headless::start(config).unwrap(),
            network: fixture.network.clone(),
            events: fixture.events.clone(),
        }
    }
}

pub struct Scenario {
    pub lines: Signal<Vec<String>>,
    pub done: Signal<bool>,
}

#[allow(dead_code)]
pub fn scenario() -> Scenario {
    Scenario {
        lines: signal(Vec::<String>::new()),
        done: signal(false),
    }
}

impl Scenario {
    pub fn view(self) -> impl IntoElement {
        let done = self.done;
        view()
            .child(each(
                self.lines,
                |line| line.clone(),
                |line, _index| text(move || line.get()),
            ))
            .child(text(move || if done.get() { "done" } else { "waiting" }))
    }
}

#[allow(dead_code)]
pub fn shows_containing(app: &Headless, needle: &str) -> bool {
    app.screen()
        .texts()
        .iter()
        .any(|text| text.contains(needle))
}

#[allow(dead_code)]
pub fn as_http(response: &StubResponse) -> nsh_core::prelude::HttpResponse {
    nsh_core::prelude::HttpResponse {
        head: nsh_core::platform::HttpHead {
            status: response.status,
            headers: response.headers.clone(),
            ..nsh_core::platform::HttpHead::default()
        },
        body: response.body.clone(),
    }
}

#[allow(dead_code)]
pub fn start_live<R>(
    cell: &'static OnceLock<Fixture<R>>,
    client: impl FnOnce(HttpClientBuilder) -> HttpClient,
    extra: R,
    make_root: impl FnOnce(&Fixture<R>) -> Root,
) -> Rig {
    let fixture = cell.get_or_init(|| fixture(vec![], client, extra));
    let mut config = EngineConfig::new(make_root(fixture));
    config.clock = Clock::system();
    config.network = Some(Arc::new(nsh_testing::UreqNetwork::new()));
    Rig {
        app: Headless::start(config).unwrap(),
        network: fixture.network.clone(),
        events: fixture.events.clone(),
    }
}
