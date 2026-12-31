use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use nsh_core::access::parse_url;
use nsh_core::platform::{HttpBody, HttpRequest};
use nsh_core::prelude::HttpResponse;
use serde::Serialize;

use crate::client::{DEFAULT_TIMEOUT_MS, Timed};
use crate::error::Error;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkEvent {
    pub id: String,
    pub method: String,
    pub url: String,
    pub host: String,
    pub path: String,
    pub status: Option<u16>,
    pub started_at_ms: u64,
    pub duration_ms: u64,
    pub ttfb_ms: Option<u64>,
    pub request_bytes: Option<u64>,
    pub response_bytes: Option<u64>,
    pub error: Option<String>,
    pub initiator: Option<String>,
}

pub type Observer = Arc<dyn Fn(&NetworkEvent) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sampling {
    All,
    Every(u32),
    Rate(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub count: u64,
    pub errors: u64,
    pub error_rate: f64,
    pub p50_ms: Option<u64>,
    pub p95_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct MonitorBuilder {
    capacity: usize,
    sampling: Sampling,
    redact: bool,
}

impl MonitorBuilder {
    #[must_use]
    pub fn capacity(mut self, capacity: usize) -> Self {
        self.capacity = capacity;
        self
    }

    #[must_use]
    pub fn sampling(mut self, sampling: Sampling) -> Self {
        self.sampling = sampling;
        self
    }

    #[must_use]
    pub fn redact(mut self, redact: bool) -> Self {
        self.redact = redact;
        self
    }

    #[must_use]
    pub fn build(self) -> Monitor {
        Monitor {
            core: Mutex::new(Core {
                capacity: self.capacity,
                redact: self.redact,
                ring: VecDeque::with_capacity(self.capacity.min(1024)),
                sampler: Sampler::new(self.sampling),
            })
            .into(),
        }
    }
}

#[derive(Debug)]
struct Core {
    capacity: usize,
    redact: bool,
    ring: VecDeque<NetworkEvent>,
    sampler: Sampler,
}

#[derive(Clone, Debug)]
pub struct Monitor {
    core: Arc<Mutex<Core>>,
}

const DEFAULT_CAPACITY: usize = 200;

impl Default for Monitor {
    fn default() -> Self {
        Self::builder().build()
    }
}

impl Monitor {
    pub fn builder() -> MonitorBuilder {
        MonitorBuilder {
            capacity: DEFAULT_CAPACITY,
            sampling: Sampling::All,
            redact: true,
        }
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn observer(&self) -> Observer {
        let core = self.core.clone();
        Arc::new(move |event| Self::admit(&core, event))
    }

    pub fn record(&self, event: &NetworkEvent) {
        Self::admit(&self.core, event);
    }

    pub fn events(&self) -> Vec<NetworkEvent> {
        self.lock().ring.iter().cloned().collect()
    }

    pub fn host_stats(&self) -> BTreeMap<String, Stats> {
        self.grouped(|event| &event.host)
    }

    pub fn path_stats(&self) -> BTreeMap<String, Stats> {
        self.grouped(|event| &event.path)
    }

    pub async fn fetch(&self, request: impl Into<HttpRequest>) -> Result<HttpResponse, Error> {
        let request = request.into();
        let started_at_ms = nsh_core::time::unix_ms();
        let t0 = nsh_core::time::now();
        let limit = Duration::from_millis(DEFAULT_TIMEOUT_MS);
        let fetch = Box::pin(nsh_core::prelude::fetch(request.clone()));
        let Ok(outcome) = Timed::new(fetch, Some(limit)).await else {
            let expired = Err("timeout".to_owned());
            self.record(&fetch_event(&request, &expired, started_at_ms, t0));
            return Err(Error::Timeout);
        };
        self.record(&fetch_event(&request, &outcome, started_at_ms, t0));
        outcome.map_err(Error::classify)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Core> {
        self.core
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn admit(core: &Mutex<Core>, event: &NetworkEvent) {
        let mut core = core
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !core.sampler.admits() {
            return;
        }
        let mut event = event.clone();
        if core.redact {
            redact_event(&mut event);
        }
        core.ring.push_back(event);
        while core.ring.len() > core.capacity {
            core.ring.pop_front();
        }
    }

    fn grouped(&self, key: impl Fn(&NetworkEvent) -> &str) -> BTreeMap<String, Stats> {
        let core = self.lock();
        let mut groups: BTreeMap<String, (u64, u64, Vec<u64>)> = BTreeMap::new();
        for event in &core.ring {
            let group = groups.entry(key(event).to_owned()).or_default();
            group.0 += 1;
            if event.error.is_some() {
                group.1 += 1;
            }
            group.2.push(event.duration_ms);
        }
        groups
            .into_iter()
            .map(|(name, (count, errors, mut durations))| {
                durations.sort_unstable();
                (
                    name,
                    Stats {
                        count,
                        errors,
                        error_rate: errors as f64 / count as f64,
                        p50_ms: nearest_rank(&durations, 50.0),
                        p95_ms: nearest_rank(&durations, 95.0),
                    },
                )
            })
            .collect()
    }
}

fn nearest_rank(sorted: &[u64], pct: f64) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (pct / 100.0 * sorted.len() as f64)
        .ceil()
        .clamp(1.0, sorted.len() as f64) as usize;
    Some(sorted[rank - 1])
}

#[derive(Debug)]
struct Sampler {
    policy: Sampling,
    seen: u64,
    noise: u64,
}

impl Sampler {
    fn new(policy: Sampling) -> Self {
        Self {
            policy,
            seen: 0,
            noise: 0x9e37_79b9_7f4a_7c15,
        }
    }

    fn admits(&mut self) -> bool {
        self.seen += 1;
        match self.policy {
            Sampling::All => true,
            Sampling::Every(n) => (self.seen - 1).is_multiple_of(u64::from(n.max(1))),
            Sampling::Rate(rate) => self.draw() < rate.clamp(0.0, 1.0),
        }
    }

    fn draw(&mut self) -> f64 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 7;
        self.noise ^= self.noise << 17;
        ((self.noise >> 11) as f64) / ((1_u64 << 53) as f64)
    }
}

static NEXT_MONITOR_ID: AtomicU64 = AtomicU64::new(1);

fn fetch_event(
    request: &HttpRequest,
    outcome: &Result<HttpResponse, String>,
    started_at_ms: f64,
    t0: nsh_core::time::Instant,
) -> NetworkEvent {
    let (host, path) = host_and_path(&request.url);
    NetworkEvent {
        id: format!(
            "nsh-monitor-{}",
            NEXT_MONITOR_ID.fetch_add(1, Ordering::Relaxed)
        ),
        method: request.method.clone(),
        url: request.url.clone(),
        host,
        path,
        status: outcome.as_ref().ok().map(|response| response.status()),
        started_at_ms: started_at_ms.max(0.0) as u64,
        duration_ms: nsh_core::time::now().duration_since(t0).as_millis() as u64,
        ttfb_ms: None,
        request_bytes: Some(request_bytes_of(request)),
        response_bytes: outcome
            .as_ref()
            .ok()
            .map(|response| response.body.len() as u64),
        error: match outcome {
            Ok(response) if response.status() >= 400 => Some(format!("http {}", response.status())),
            Ok(_) => None,
            Err(message) => Some(Error::classify(message.clone()).to_string()),
        },
        initiator: None,
    }
}

fn host_and_path(url: &str) -> (String, String) {
    parse_url(url).map_or_else(
        || (url.to_owned(), "/".to_owned()),
        |parts| {
            (
                parts.host.clone(),
                parts.path.split('?').next().unwrap_or("/").to_owned(),
            )
        },
    )
}

fn request_bytes_of(request: &HttpRequest) -> u64 {
    match &request.body {
        HttpBody::Empty | HttpBody::Stream => 0,
        HttpBody::Bytes(bytes) => bytes.len() as u64,
        HttpBody::Shared(data) => data.bytes().len() as u64,
    }
}

const REDACTED: &str = "[redacted]";

const SECRET_QUERY_KEYS: [&str; 21] = [
    "token",
    "accesstoken",
    "refreshtoken",
    "idtoken",
    "authtoken",
    "auth",
    "authorization",
    "apikey",
    "key",
    "secret",
    "clientsecret",
    "password",
    "passwd",
    "pwd",
    "session",
    "sessionid",
    "jwt",
    "signature",
    "sig",
    "credential",
    "privatekey",
];

const SECRET_HEADER_NAMES: [&str; 19] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "api-key",
    "x-api-key",
    "auth-token",
    "x-auth-token",
    "access-token",
    "x-access-token",
    "csrf-token",
    "x-csrf-token",
    "refresh-token",
    "id-token",
    "session-token",
    "x-session-token",
    "token",
    "password",
    "secret",
];

fn redact_event(event: &mut NetworkEvent) {
    event.url = mask_headers(&mask_query(&event.url));
    for field in [&mut event.error, &mut event.initiator] {
        if let Some(text) = field.as_ref() {
            let masked = mask_headers(&mask_query(text));
            if &masked != text {
                *field = Some(masked);
            }
        }
    }
}

fn normalize_name(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn mask_query(text: &str) -> String {
    let Some((base, query)) = text.split_once('?') else {
        return text.to_owned();
    };
    let pairs: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, _)) if SECRET_QUERY_KEYS.contains(&normalize_name(name).as_str()) => {
                format!("{name}={REDACTED}")
            }
            _ => pair.to_owned(),
        })
        .collect();
    format!("{base}?{}", pairs.join("&"))
}

fn mask_headers(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let is_name_char = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for name in SECRET_HEADER_NAMES {
        let mut from = 0;
        while let Some(at) = lower[from..].find(name) {
            let start = from + at;
            let end = start + name.len();
            from = end;
            let bounded = (start == 0 || !is_name_char(bytes[start - 1]))
                && (end == bytes.len() || !is_name_char(bytes[end]));
            if !bounded {
                continue;
            }
            let mut cursor = end;
            let quoted_name = matches!(bytes.get(cursor), Some(b'"' | b'\''));
            if quoted_name {
                cursor += 1;
            }
            while matches!(bytes.get(cursor), Some(b' ' | b'\t')) {
                cursor += 1;
            }
            let separator = bytes.get(cursor).copied();
            let separates =
                matches!(separator, Some(b':' | b'=')) || (quoted_name && separator == Some(b','));
            if !separates {
                continue;
            }
            cursor += 1;
            while matches!(bytes.get(cursor), Some(b' ' | b'\t')) {
                cursor += 1;
            }
            let opener = bytes
                .get(cursor)
                .copied()
                .filter(|b| matches!(b, b'"' | b'\'' | b'`'));
            if opener.is_some() {
                cursor += 1;
            }
            let value = cursor;
            while !matches!(
                bytes.get(cursor),
                None | Some(b'\n' | b'\r' | b'"' | b'\'' | b'`' | b',' | b';' | b'&')
            ) {
                cursor += 1;
            }
            if let Some(quote) = opener
                && let Some(closing) = lower[value..].find(quote as char)
            {
                cursor = value + closing;
            }
            if cursor > value {
                spans.push((value, cursor));
            }
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut out = text.to_owned();
    for (start, end) in merged.iter().rev() {
        out.replace_range(*start..*end, REDACTED);
    }
    out
}
