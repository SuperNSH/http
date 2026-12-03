use std::future::Future;
use std::pin::Pin;

use crate::error::Error;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + 'static>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub struct Next(Box<dyn FnOnce(Request) -> BoxFuture<Result<Response, Error>>>);

impl Next {
    pub fn run(self, request: Request) -> BoxFuture<Result<Response, Error>> {
        (self.0)(request)
    }
}

impl std::fmt::Debug for Next {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Next(..)")
    }
}

pub trait Middleware: Send + Sync + 'static {
    fn handle(&self, request: Request, next: Next) -> BoxFuture<Result<Response, Error>>;
}

impl<F> Middleware for F
where
    F: Fn(Request, Next) -> BoxFuture<Result<Response, Error>> + Send + Sync + 'static,
{
    fn handle(&self, request: Request, next: Next) -> BoxFuture<Result<Response, Error>> {
        self(request, next)
    }
}

pub(crate) fn chain(
    middleware: &[std::sync::Arc<dyn Middleware>],
    terminal: Box<dyn FnOnce(Request) -> BoxFuture<Result<Response, Error>>>,
) -> Box<dyn FnOnce(Request) -> BoxFuture<Result<Response, Error>>> {
    let mut next = terminal;
    for step in middleware.iter().rev() {
        let step = step.clone();
        let inner: Box<dyn FnOnce(Request) -> BoxFuture<Result<Response, Error>>> = next;
        next = Box::new(move |request| {
            Box::pin(async move { step.handle(request, Next(Box::new(inner))).await })
        });
    }
    next
}
