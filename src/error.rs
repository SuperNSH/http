use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Network {
        message: String,
    },
    Timeout,
    Cancelled,
    RefusedByCapability {
        message: String,
    },
    HttpStatus {
        status: u16,
        body: String,
        headers: Vec<(String, String)>,
    },
    Decode {
        message: String,
        body: String,
    },
}

impl Error {
    pub fn classify(message: String) -> Self {
        let lowered = message.to_ascii_lowercase();
        if lowered.contains("is not granted")
            || lowered.contains("capabilities.network")
            || lowered.contains("err_access_denied")
        {
            return Error::RefusedByCapability { message };
        }
        let detail = lowered
            .strip_prefix("network request failed: ")
            .unwrap_or(&lowered)
            .trim_end_matches('.');
        if is_cancel(detail) {
            return Error::Cancelled;
        }
        if is_timeout(detail) {
            return Error::Timeout;
        }
        Error::Network { message }
    }

    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Network { .. } | Error::Timeout => true,
            Error::HttpStatus { status, .. } => {
                matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
            }
            Error::Cancelled | Error::RefusedByCapability { .. } | Error::Decode { .. } => false,
        }
    }

    pub fn status_headers(&self) -> &[(String, String)] {
        match self {
            Error::HttpStatus { headers, .. } => headers,
            _ => &[],
        }
    }
}

fn is_cancel(detail: &str) -> bool {
    matches!(detail, "cancelled" | "canceled")
        || [
            "aborted by the caller",
            "aborted by the user",
            "user aborted",
            "aborterror",
            "operation was aborted",
        ]
        .iter()
        .any(|phrase| detail.contains(phrase))
}

fn is_timeout(detail: &str) -> bool {
    detail == "timeout"
        || detail.starts_with("timeout: ")
        || detail.contains("timed out")
        || detail.contains("etimedout")
        || detail.contains("os error 10060")
        || (detail.starts_with("failed to connect to ")
            && detail.contains(" after ")
            && detail.ends_with("ms"))
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Network { message } => write!(f, "network: {message}"),
            Error::Timeout => write!(f, "timeout: the request passed its deadline"),
            Error::Cancelled => write!(f, "cancelled: the request was aborted"),
            Error::RefusedByCapability { message } => write!(f, "refused by capability: {message}"),
            Error::HttpStatus { status, body, .. } => write!(f, "http {status}: {body}"),
            Error::Decode { message, .. } => write!(f, "decode: {message}"),
        }
    }
}

impl std::error::Error for Error {}
