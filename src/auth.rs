use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::Waker;

use crate::middleware::BoxFuture;

pub trait TokenProvider: Send + Sync + 'static {
    fn token(&self) -> BoxFuture<Result<String, String>>;
    fn refresh(&self, expired: &str) -> BoxFuture<Result<String, String>>;
}

pub(crate) enum Flight<'a> {
    Lead(LeadGuard<'a>),
    Follow,
}

pub(crate) enum Waited {
    Result(Result<String, String>),
    Abandoned,
}

struct FlightState {
    running: bool,
    generation: u64,
    result: Option<Result<String, String>>,
    wakers: Vec<Waker>,
}

#[derive(Default)]
pub(crate) struct SingleFlight {
    state: Mutex<Option<FlightState>>,
    next_generation: AtomicU64,
}

impl SingleFlight {
    pub fn begin(&self) -> Flight<'_> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(state.as_ref(), Some(slot) if slot.running) {
            return Flight::Follow;
        }
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        *state = Some(FlightState {
            running: true,
            generation,
            result: None,
            wakers: Vec::new(),
        });
        Flight::Lead(LeadGuard {
            flight: self,
            generation,
            finished: false,
        })
    }

    pub fn wait(&self) -> Waiter<'_> {
        Waiter { flight: self }
    }
}

pub(crate) struct LeadGuard<'a> {
    flight: &'a SingleFlight,
    generation: u64,
    finished: bool,
}

impl LeadGuard<'_> {
    pub fn finish(mut self, result: Result<String, String>) {
        self.finished = true;
        let mut state = self
            .flight
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(slot) = state.as_mut()
            && slot.generation == self.generation
        {
            slot.running = false;
            slot.result = Some(result);
            for waker in slot.wakers.drain(..) {
                waker.wake();
            }
        }
    }
}

impl Drop for LeadGuard<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut state = self
            .flight
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(slot) = state.as_mut()
            && slot.generation == self.generation
            && slot.running
        {
            slot.running = false;
            for waker in slot.wakers.drain(..) {
                waker.wake();
            }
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
        let mut state = self
            .flight
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match state.as_mut() {
            Some(slot) => {
                if let Some(result) = slot.result.clone() {
                    return Poll::Ready(Waited::Result(result));
                }
                if !slot.running {
                    return Poll::Ready(Waited::Abandoned);
                }
                slot.wakers.push(cx.waker().clone());
                Poll::Pending
            }
            None => Poll::Ready(Waited::Abandoned),
        }
    }
}
