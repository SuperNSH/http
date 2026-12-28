use std::time::{Duration, SystemTime};

use nsh_core::prelude::*;
use nsh_engine::Clock;

pub const TEST_BASE: &str = "http://127.0.0.1:8123";

pub const ORIGIN_MS: u64 = 1_767_258_000_000;

#[allow(dead_code)]
pub fn manual_clock() -> Clock {
    Clock::manual(SystemTime::UNIX_EPOCH + Duration::from_millis(ORIGIN_MS))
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
