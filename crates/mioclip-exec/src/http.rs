//! HTTP clients use the same certificate trust as the host operating system.
use std::time::Duration;
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig},
};

pub fn agent(timeout: Duration, status_as_error: bool) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(status_as_error)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

/// Builds an HTTPS-only HTTP agent that refuses redirects downgrading to plaintext `http://`.
pub fn https_agent(timeout: Duration, status_as_error: bool) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(status_as_error)
        .https_only(true)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

/// Builds a loopback HTTP agent with redirects disabled so local endpoints cannot
/// redirect requests to external or link-local plaintext HTTP targets.
pub fn loopback_http_agent(timeout: Duration, status_as_error: bool) -> Agent {
    Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(status_as_error)
        .max_redirects(0)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

/// Builds an HTTP agent for streaming responses.
///
/// `response_timeout` bounds connect, request send, and waiting for response headers;
/// `max_total_timeout` acts as the hard end-to-end ceiling. Per-chunk idle timeouts are
/// enforced separately by the reader loop because `ureq::timeout_recv_body` caps the
/// entire body duration rather than silence between chunks.
pub fn stream_agent(
    response_timeout: Duration,
    max_total_timeout: Duration,
    status_as_error: bool,
) -> Agent {
    Agent::config_builder()
        .timeout_connect(Some(response_timeout))
        .timeout_send_request(Some(response_timeout))
        .timeout_send_body(Some(response_timeout))
        .timeout_recv_response(Some(response_timeout))
        .timeout_global(Some(max_total_timeout))
        .http_status_as_error(status_as_error)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}
