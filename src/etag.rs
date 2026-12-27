use nsh_core::platform::HttpRequest;
use nsh_core::prelude::HttpResponse;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConditionalGet {
    etag: Option<String>,
}

impl ConditionalGet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }

    pub fn apply_to(&self, request: &mut HttpRequest) {
        if let Some(etag) = &self.etag {
            if let Some(existing) = request
                .headers
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case("if-none-match"))
            {
                existing.1 = etag.clone();
            } else {
                request
                    .headers
                    .push(("if-none-match".to_owned(), etag.clone()));
            }
        }
    }

    pub fn observe(&mut self, response: &HttpResponse) {
        if !(200..300).contains(&response.status()) {
            return;
        }
        if header_of(&response.head.headers, "cache-control").is_some_and(forbids_storing) {
            self.etag = None;
        } else if let Some(etag) = header_of(&response.head.headers, "etag") {
            self.etag = Some(etag.to_owned());
        }
    }

    pub fn was_not_modified(&self, response: &HttpResponse) -> bool {
        response.status() == 304
    }
}

fn header_of<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

pub fn etag_of(response: &HttpResponse) -> Option<&str> {
    header_of(&response.head.headers, "etag")
}

fn forbids_storing(cache_control: &str) -> bool {
    cache_control
        .split(',')
        .any(|directive| directive.trim().eq_ignore_ascii_case("no-store"))
}

pub fn max_age_ms(cache_control: &str) -> Option<u64> {
    let lowered = cache_control.to_ascii_lowercase();
    if lowered.split(',').any(|directive| {
        let directive = directive.trim();
        directive == "no-store" || directive == "no-cache"
    }) {
        return None;
    }
    lowered.split(',').find_map(|directive| {
        let directive = directive.trim();
        for name in ["max-age", "s-maxage"] {
            if let Some(value) = directive
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('='))
            {
                return value
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .map(|seconds| seconds * 1000);
            }
        }
        None
    })
}
