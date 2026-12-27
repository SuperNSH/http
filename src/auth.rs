use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard};
use std::task::Waker;

use crate::middleware::BoxFuture;

pub trait TokenProvider: Send + Sync + 'static {
    fn token(&self) -> BoxFuture<Result<String, String>>;
    fn refresh(&self, expired: &str) -> BoxFuture<Result<String, String>>;
}

pub(crate) enum Flight<'a> {
    Lead(LeadGuard<'a>),
    Follow,
    Fresh(String),
}

pub(crate) enum Waited {
    Result(Result<String, String>),
    Abandoned,
}

#[derive(Default)]
struct FlightState {
    running: bool,
    flight: u64,
    result: Option<Result<String, String>>,
    wakers: Vec<Waker>,
    refreshes: u64,
    latest: String,
}

#[derive(Default)]
pub(crate) struct SingleFlight {
    state: Mutex<FlightState>,
}

impl SingleFlight {
    fn state(&self) -> MutexGuard<'_, FlightState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn refreshes(&self) -> u64 {
        self.state().refreshes
    }

    pub fn begin(&self, seen: u64) -> Flight<'_> {
        let mut state = self.state();
        if state.running {
            return Flight::Follow;
        }
        if state.refreshes > seen {
            return Flight::Fresh(state.latest.clone());
        }
        state.running = true;
        state.flight += 1;
        state.result = None;
        Flight::Lead(LeadGuard {
            flight: self,
            id: state.flight,
            finished: false,
        })
    }

    pub fn wait(&self) -> Waiter<'_> {
        Waiter { flight: self }
    }
}

pub(crate) struct LeadGuard<'a> {
    flight: &'a SingleFlight,
    id: u64,
    finished: bool,
}

impl LeadGuard<'_> {
    pub fn finish(mut self, result: Result<String, String>) {
        self.finished = true;
        let mut state = self.flight.state();
        if state.flight != self.id {
            return;
        }
        state.running = false;
        if let Ok(token) = &result {
            state.refreshes += 1;
            state.latest = token.clone();
        }
        state.result = Some(result);
        for waker in state.wakers.drain(..) {
            waker.wake();
        }
    }
}

impl Drop for LeadGuard<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut state = self.flight.state();
        if state.flight != self.id || !state.running {
            return;
        }
        state.running = false;
        for waker in state.wakers.drain(..) {
            waker.wake();
        }
    }
}

pub(crate) struct Waiter<'a> {
    flight: &'a SingleFlight,
}

impl Future for Waiter<'_> {
    type Output = Waited;

    fn poll(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        use std::task::Poll;
        let mut state = self.flight.state();
        if let Some(result) = state.result.clone() {
            return Poll::Ready(Waited::Result(result));
        }
        if !state.running {
            return Poll::Ready(Waited::Abandoned);
        }
        state.wakers.push(cx.waker().clone());
        Poll::Pending
    }
}
