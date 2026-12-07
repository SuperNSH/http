use std::sync::{Arc, Mutex};

use nsh_core::platform::{HttpHead, HttpRequest};
use nsh_core::prelude::HttpResponse;

use crate::client::Transport;
use crate::middleware::BoxFuture;

pub struct MockTransport {
    handler: Arc<dyn Fn(HttpRequest) -> Result<HttpResponse, String> + Send + Sync>,
    requests: Mutex<Vec<HttpRequest>>,
}

impl MockTransport {
    pub fn new(
        handler: impl Fn(HttpRequest) -> Result<HttpResponse, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            handler: Arc::new(handler),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn json(status: u16, body: impl Into<Vec<u8>>) -> Self {
        let body = body.into();
        Self::new(move |_| {
            Ok(HttpResponse {
                head: HttpHead {
                    status,
                    headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                    ..HttpHead::default()
                },
                body: body.clone(),
            })
        })
    }

    pub fn failing(message: impl Into<String>) -> Self {
        let message = message.into();
        Self::new(move |_| Err(message.clone()))
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Transport for MockTransport {
    fn fetch(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, String>> {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.clone());
        let answer = (self.handler)(request);
        Box::pin(async move { answer })
    }
}
