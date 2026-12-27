use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::Waker;
use std::time::Duration;

use crate::error::Error;
use crate::middleware::BoxFuture;

pub trait TokenProvider: Send + Sync + 'static {
    fn token(&self) -> BoxFuture<Result<String, String>>;
    fn refresh(&self, expired: &str) -> BoxFuture<Result<String, String>>;
}

pub(crate) const REFRESH_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) enum Flight {
    Lead(LeadGuard),
    Follow,
    Fresh(String),
}

#[derive(Default)]
struct FlightState {
    running: bool,
    result: Option<Result<String, Error>>,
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

    pub fn begin(self: &Arc<Self>, seen: u64) -> Flight {
        let mut state = self.state();
        if state.running {
            return Flight::Follow;
        }
        if state.refreshes > seen {
            return Flight::Fresh(state.latest.clone());
        }
        state.running = true;
        state.result = None;
        Flight::Lead(LeadGuard {
            flight: self.clone(),
            finished: false,
        })
    }

    pub fn wait(&self) -> Waiter<'_> {
        Waiter { flight: self }
    }

    fn publish(&self, result: Result<String, Error>) {
        let mut state = self.state();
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

pub(crate) struct LeadGuard {
    flight: Arc<SingleFlight>,
    finished: bool,
}

impl LeadGuard {
    pub fn finish(mut self, result: Result<String, Error>) {
        self.finished = true;
        self.flight.publish(result);
    }
}

impl Drop for LeadGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.flight.publish(Err(Error::Network {
                message: "the token refresh stopped before it answered".to_owned(),
            }));
        }
    }
}

pub(crate) struct Waiter<'a> {
    flight: &'a SingleFlight,
}

impl Future for Waiter<'_> {
    type Output = Result<String, Error>;

    fn poll(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        use std::task::Poll;
        let mut state = self.flight.state();
        if let Some(result) = state.result.clone() {
            return Poll::Ready(result);
        }
        state.wakers.push(cx.waker().clone());
        Poll::Pending
    }
}
