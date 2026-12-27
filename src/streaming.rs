use std::sync::Arc;

use nsh_core::prelude::HttpResponse;

use crate::client::{CallOptions, HttpClient};
use crate::error::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub bytes: u64,
    pub total: Option<u64>,
}

pub type ProgressSink = Arc<dyn Fn(&Progress) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    pub bytes: Vec<u8>,
    pub total: Option<u64>,
}

pub async fn download(
    client: &HttpClient,
    path: &str,
    options: &CallOptions,
    on_progress: Option<ProgressSink>,
) -> Result<Downloaded, Error> {
    let response = client.transfer("GET", path, None, options).await?;
    let total = content_length_of(&response.head.headers);
    if let Some(sink) = &on_progress {
        sink(&Progress {
            bytes: response.body.len() as u64,
            total,
        });
    }
    Ok(Downloaded {
        bytes: response.body,
        total,
    })
}

pub async fn upload(
    client: &HttpClient,
    url: impl AsRef<str>,
    method: &str,
    content_type: Option<&str>,
    bytes: Vec<u8>,
    on_progress: Option<ProgressSink>,
) -> Result<HttpResponse, Error> {
    upload_with(
        client,
        url,
        method,
        content_type,
        bytes,
        &CallOptions::new(),
        on_progress,
    )
    .await
}

pub async fn upload_with(
    client: &HttpClient,
    url: impl AsRef<str>,
    method: &str,
    content_type: Option<&str>,
    bytes: Vec<u8>,
    options: &CallOptions,
    on_progress: Option<ProgressSink>,
) -> Result<HttpResponse, Error> {
    let sent = bytes.len() as u64;
    let mut options = options.clone();
    if let Some(content_type) = content_type {
        options = options.header("content-type", content_type);
    }
    let response = client
        .transfer(method, url.as_ref(), Some(bytes), &options)
        .await?;
    if let Some(sink) = &on_progress {
        sink(&Progress {
            bytes: sent,
            total: Some(sent),
        });
    }
    Ok(response)
}

pub fn content_length_of(headers: &[(String, String)]) -> Option<u64> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<u64>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_length_reads_the_header_case_insensitively_or_not_at_all() {
        let headers = vec![
            ("content-type".to_owned(), "text/plain".to_owned()),
            ("Content-Length".to_owned(), " 42 ".to_owned()),
        ];
        assert_eq!(content_length_of(&headers), Some(42));
        assert_eq!(content_length_of(&[]), None);
        let broken = vec![("content-length".to_owned(), "soon".to_owned())];
        assert_eq!(content_length_of(&broken), None);
    }
}
