use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use nsh_core::prelude::HttpResponse;

use crate::client::{CallOptions, HttpClient};
use crate::error::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultipartError {
    InvalidBoundary(String),
    BoundaryCollision,
}

impl fmt::Display for MultipartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBoundary(reason) => write!(f, "invalid boundary: {reason}"),
            Self::BoundaryCollision => {
                write!(f, "the boundary occurs inside a part's content")
            }
        }
    }
}

impl std::error::Error for MultipartError {}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct MultipartForm {
    boundary: String,
    generated: bool,
    parts: Vec<Part>,
}

impl Default for MultipartForm {
    fn default() -> Self {
        Self::new()
    }
}

impl MultipartForm {
    pub fn new() -> Self {
        Self {
            boundary: generate_boundary(),
            generated: true,
            parts: Vec::new(),
        }
    }

    pub fn with_boundary(boundary: impl Into<String>) -> Result<Self, MultipartError> {
        let boundary = boundary.into();
        let reason = boundary_error(&boundary);
        if let Some(reason) = reason {
            return Err(MultipartError::InvalidBoundary(reason));
        }
        Ok(Self {
            boundary,
            generated: false,
            parts: Vec::new(),
        })
    }

    #[must_use]
    pub fn text(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let value: String = value.into();
        self.parts.push(Part {
            name: name.into(),
            filename: None,
            content_type: None,
            bytes: value.into_bytes(),
        });
        self
    }

    #[must_use]
    pub fn file(
        mut self,
        name: impl Into<String>,
        filename: impl Into<String>,
        content_type: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Self {
        self.parts.push(Part {
            name: name.into(),
            filename: Some(filename.into()),
            content_type: Some(content_type.into()),
            bytes,
        });
        self
    }

    pub fn boundary(&self) -> &str {
        &self.boundary
    }

    pub fn content_type(&self) -> String {
        content_type_of(&self.boundary)
    }

    pub fn encode(&self) -> Result<Vec<u8>, MultipartError> {
        Ok(self.encoded()?.1)
    }

    fn encoded(&self) -> Result<(String, Vec<u8>), MultipartError> {
        let mut boundary = self.boundary.clone();
        for _ in 0..8 {
            if parts_contain(&self.parts, &boundary) {
                if !self.generated {
                    return Err(MultipartError::BoundaryCollision);
                }
                boundary = generate_boundary();
                continue;
            }
            let body = encode_with(&self.parts, &boundary);
            return Ok((content_type_of(&boundary), body));
        }
        Err(MultipartError::BoundaryCollision)
    }

    pub async fn send(
        self,
        client: &HttpClient,
        url: impl AsRef<str>,
    ) -> Result<HttpResponse, Error> {
        self.send_with(client, url, &CallOptions::new()).await
    }

    pub async fn send_with(
        self,
        client: &HttpClient,
        url: impl AsRef<str>,
        options: &CallOptions,
    ) -> Result<HttpResponse, Error> {
        let (content_type, body) = self.encoded().map_err(|error| Error::Network {
            message: error.to_string(),
        })?;
        let options = options.clone().header("content-type", content_type);
        client
            .transfer("POST", url.as_ref(), Some(body), &options)
            .await
    }
}

fn content_type_of(boundary: &str) -> String {
    format!("multipart/form-data; boundary={boundary}")
}

fn boundary_error(boundary: &str) -> Option<String> {
    let len = boundary.len();
    if len == 0 || len > 70 {
        return Some(format!("must be 1-70 characters, got {len}"));
    }
    if !boundary.is_ascii() {
        return Some("must be ASCII".to_owned());
    }
    for (index, character) in boundary.char_indices() {
        let allowed = character.is_ascii_alphanumeric()
            || matches!(
                character,
                '\'' | '(' | ')' | '+' | '_' | ',' | '-' | '.' | '/' | ':' | '=' | '?'
            )
            || (character == ' ' && index + 1 != len);
        if !allowed {
            return Some(format!("{character:?} is outside the RFC 2046 set"));
        }
    }
    None
}

static NEXT_BOUNDARY: AtomicU64 = AtomicU64::new(1);

fn generate_boundary() -> String {
    let counter = NEXT_BOUNDARY.fetch_add(1, Ordering::Relaxed);
    let at = nsh_core::time::unix_ms() as u64;
    format!("nsh-http-{at:x}-{counter:x}")
}

fn parts_contain(parts: &[Part], boundary: &str) -> bool {
    let needle = boundary.as_bytes();
    parts.iter().any(|part| {
        contains(part.name.as_bytes(), needle)
            || part
                .filename
                .as_ref()
                .is_some_and(|name| contains(name.as_bytes(), needle))
            || contains(&part.bytes, needle)
    })
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn encode_with(parts: &[Part], boundary: &str) -> Vec<u8> {
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        let mut disposition = format!(
            "Content-Disposition: form-data; name=\"{}\"",
            escape(&part.name)
        );
        if let Some(filename) = &part.filename {
            disposition.push_str(&format!("; filename=\"{}\"", escape(filename)));
        }
        body.extend_from_slice(disposition.as_bytes());
        body.extend_from_slice(b"\r\n");
        if let Some(content_type) = &part.content_type {
            body.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
        } else {
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(&part.bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '"' => out.push_str("%22"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> MultipartForm {
        MultipartForm::with_boundary("nsh-test-boundary")
            .unwrap()
            .text("note", "hello")
            .file("doc", "doc.txt", "text/plain", b"file body".to_vec())
    }

    #[test]
    fn the_wire_format_is_exact_parts_in_order_with_a_close() {
        let body = String::from_utf8(form().encode().unwrap()).unwrap();
        assert_eq!(
            body,
            "--nsh-test-boundary\r\n\
             Content-Disposition: form-data; name=\"note\"\r\n\
             \r\n\
             hello\r\n\
             --nsh-test-boundary\r\n\
             Content-Disposition: form-data; name=\"doc\"; filename=\"doc.txt\"\r\n\
             Content-Type: text/plain\r\n\
             \r\n\
             file body\r\n\
             --nsh-test-boundary--\r\n"
        );
    }

    #[test]
    fn only_file_parts_carry_a_content_type() {
        let body = String::from_utf8(form().encode().unwrap()).unwrap();
        assert_eq!(body.matches("Content-Type:").count(), 1);
        assert!(body.contains("Content-Type: text/plain"));
    }

    #[test]
    fn names_and_filenames_are_escaped() {
        let form = MultipartForm::with_boundary("b1")
            .unwrap()
            .text("quo\"te\r\nx", "value");
        let body = String::from_utf8(form.encode().unwrap()).unwrap();
        assert!(body.contains("name=\"quo%22te%0D%0Ax\""), "{body}");
    }

    #[test]
    fn the_content_type_names_the_boundary() {
        assert_eq!(
            form().content_type(),
            "multipart/form-data; boundary=nsh-test-boundary"
        );
    }

    #[test]
    fn boundaries_outside_the_rfc_set_are_rejected() {
        assert!(MultipartForm::with_boundary("").is_err());
        assert!(MultipartForm::with_boundary("x".repeat(71)).is_err());
        assert!(MultipartForm::with_boundary("bad!exclaim").is_err());
        assert!(MultipartForm::with_boundary("trailing ").is_err());
        assert!(MultipartForm::with_boundary("a b=c:d.e?f(g)h'i+j,k/l_m-n").is_ok());
    }

    #[test]
    fn boundary_collisions_fail_fixed_and_reroll_generated() {
        let fixed = MultipartForm::with_boundary("X")
            .unwrap()
            .text("a", "X marks");
        assert_eq!(fixed.encode(), Err(MultipartError::BoundaryCollision));
        let generated = MultipartForm::new().text("a", MultipartForm::new().boundary().to_owned());
        let body = generated.encode().unwrap();
        assert!(body.starts_with(b"--"), "re-rolled into a parseable body");
        assert!(!generated.boundary().is_empty());
    }

    #[test]
    fn a_rerolled_boundary_is_the_one_the_header_names() {
        let form = MultipartForm::new();
        let boundary = form.boundary().to_owned();
        let form = form.text("a", boundary.clone());
        let (content_type, body) = form.encoded().unwrap();
        let named = content_type.rsplit('=').next().unwrap().to_owned();
        assert_ne!(named, boundary);
        assert!(body.starts_with(format!("--{named}\r\n").as_bytes()));
    }

    #[test]
    fn generated_boundaries_are_legal_and_distinct() {
        let first = MultipartForm::new();
        let second = MultipartForm::new();
        assert_ne!(first.boundary(), second.boundary());
        assert_eq!(boundary_error(first.boundary()), None);
    }
}
