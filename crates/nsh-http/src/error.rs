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
        if lowered.contains("cancel") || lowered.contains("abort") {
            return Error::Cancelled;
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
