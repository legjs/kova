//! HTTP transport, error classification, and encoding for remote repository
//! browsing. Production uses a blocking `reqwest` client; tests inject a
//! scripted `HttpTransport` so no network is touched.

use std::io::Read;
use std::time::Duration;

/// One request the remote backends need: GET, or POST with form fields for
/// GitLab's OAuth token exchange. `max_bytes` caps the response body so a
/// huge raw file cannot be pulled into memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub form: Option<Vec<(String, String)>>,
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub truncated: bool,
}

/// The transport boundary: backends never construct HTTP clients directly.
pub trait HttpTransport: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String>;
}

/// Real HTTP transport: blocking reqwest, 12s timeout, redirects followed.
#[derive(Debug, Clone)]
pub struct ReqwestTransport {
    pub timeout: Duration,
}

impl ReqwestTransport {
    pub fn new() -> Self {
        Self {
            timeout: Duration::from_secs(12),
        }
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTransport for ReqwestTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(concat!("kova/", env!("CARGO_PKG_VERSION")))
            .timeout(self.timeout)
            .build()
            .map_err(|error| error.to_string())?;
        let mut builder = if let Some(form) = &request.form {
            client.post(&request.url).form(form)
        } else {
            client.get(&request.url)
        };
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        let mut response = builder.send().map_err(|error| error.to_string())?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_ascii_lowercase(),
                    value.to_str().unwrap_or_default().to_string(),
                )
            })
            .collect::<Vec<_>>();
        let mut body = Vec::new();
        let mut truncated = false;
        match request.max_bytes {
            Some(max) => {
                let mut limited = response.take(max as u64 + 1);
                limited
                    .read_to_end(&mut body)
                    .map_err(|error| error.to_string())?;
                if body.len() > max {
                    body.truncate(max);
                    truncated = true;
                }
            }
            None => {
                response
                    .read_to_end(&mut body)
                    .map_err(|error| error.to_string())?;
            }
        }
        Ok(HttpResponse {
            status,
            headers,
            body,
            truncated,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteErrorKind {
    Auth,
    NotFound,
    RateLimit,
    Unsupported,
    Network,
    Protocol,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteError {
    pub kind: RemoteErrorKind,
    pub message: String,
}

impl RemoteError {
    pub fn new(kind: RemoteErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn auth(message: impl Into<String>) -> Self {
        Self::new(RemoteErrorKind::Auth, message)
    }

    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(RemoteErrorKind::Protocol, message)
    }
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RemoteError {}

/// Case-insensitive response header lookup.
pub fn header_value<'a>(response: &'a HttpResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Maps an HTTP status (plus rate-limit headers) to an error class.
pub fn classify_status(status: u16, headers: &[(String, String)]) -> RemoteErrorKind {
    match status {
        401 => RemoteErrorKind::Auth,
        429 => RemoteErrorKind::RateLimit,
        403 => {
            let limited = headers.iter().any(|(name, value)| {
                (name.eq_ignore_ascii_case("x-ratelimit-remaining") && value.trim() == "0")
                    || name.eq_ignore_ascii_case("retry-after")
            });
            if limited {
                RemoteErrorKind::RateLimit
            } else {
                RemoteErrorKind::Auth
            }
        }
        404 => RemoteErrorKind::NotFound,
        _ => RemoteErrorKind::Protocol,
    }
}

/// Replaces every known secret in provider-supplied text before it reaches an
/// error message (R10).
pub fn redact(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "<token>");
        }
    }
    out
}

/// Percent-encodes every byte except RFC 3986 unreserved characters.
pub fn encode_uri_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Encodes `query` pairs into `a=b&c=d` with component encoding.
pub fn encode_query(query: &[(&str, &str)]) -> String {
    query
        .iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                encode_uri_component(key),
                encode_uri_component(value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(status: u16, headers: &[(&str, &str)], body: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            body: body.as_bytes().to_vec(),
            truncated: false,
        }
    }

    #[test]
    fn response_headers_are_case_insensitive_and_rate_limit_is_classified() {
        let limited = response(
            403,
            &[("X-RateLimit-Remaining", "0"), ("Retry-After", "30")],
            "rate limited",
        );
        assert_eq!(header_value(&limited, "x-ratelimit-remaining"), Some("0"));
        assert_eq!(header_value(&limited, "RETRY-AFTER"), Some("30"));
        assert_eq!(header_value(&limited, "missing"), None);
        assert_eq!(
            classify_status(403, &limited.headers),
            RemoteErrorKind::RateLimit
        );
        assert_eq!(classify_status(429, &[]), RemoteErrorKind::RateLimit);
        assert_eq!(classify_status(401, &[]), RemoteErrorKind::Auth);
        assert_eq!(classify_status(403, &[]), RemoteErrorKind::Auth);
        assert_eq!(classify_status(404, &[]), RemoteErrorKind::NotFound);
        assert_eq!(classify_status(500, &[]), RemoteErrorKind::Protocol);

        assert_eq!(
            redact("token gho_secret rejected", &["gho_secret"]),
            "token <token> rejected"
        );
        assert_eq!(
            redact("nothing to hide", &["", "secret"]),
            "nothing to hide"
        );
        assert_eq!(
            encode_query(&[("q", "repo:acme/app needle"), ("per_page", "100")]),
            "q=repo%3Aacme%2Fapp%20needle&per_page=100"
        );
    }
}
