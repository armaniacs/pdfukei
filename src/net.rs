//! Shared HTTP agent construction for explicit opt-in network paths.
//!
//! Both on-demand OCR model downloads and the OpenAI-compatible provider go
//! through [`build_http_agent`] so TLS configuration (`rustls` + `ring`),
//! timeouts, and ureq's default root certificate verification stay consistent.

use std::sync::Arc;
use std::time::Duration;

/// Build a Pure Rust `ureq::Agent` backed by `rustls` + `ring` (avoiding `aws-lc-rs`
/// CMake/NASM build dependencies across Linux, macOS, and Windows).
///
/// `http_status_as_error` keeps ureq's default (`true`) for model downloads; the
/// OpenAI-compatible provider passes `false` so it can classify non-2xx responses
/// itself and log their bodies.
#[allow(deprecated)]
pub(crate) fn build_http_agent(timeout: Duration, http_status_as_error: bool) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(timeout))
        .http_status_as_error(http_status_as_error)
        .build();
    ureq::Agent::new_with_config(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    #[allow(deprecated)]
    fn builder_applies_ring_provider_timeout_and_status_policy() {
        let timeout = Duration::from_secs(17);
        for status_as_error in [true, false] {
            let agent = build_http_agent(timeout, status_as_error);
            let config = agent.config();
            assert_eq!(config.timeouts().global, Some(timeout));
            assert_eq!(config.http_status_as_error(), status_as_error);
            let tls = config.tls_config();
            assert!(
                tls.unversioned_rustls_crypto_provider().is_some(),
                "ring CryptoProvider must be configured explicitly"
            );
            assert!(
                !tls.disable_verification(),
                "TLS verification stays enabled"
            );
        }
    }

    #[test]
    fn https_request_without_valid_server_returns_error_without_panicking() {
        use std::io::Write;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                // Answer the TLS ClientHello with garbage so the handshake fails.
                let _ = stream.write_all(b"not tls");
            }
        });
        let agent = build_http_agent(Duration::from_secs(2), false);
        let result = agent
            .get(&format!("https://{addr}/v1/chat/completions"))
            .call();
        assert!(result.is_err());
        handle.join().unwrap();
    }

    #[test]
    fn network_clients_build_agents_only_through_shared_builder() {
        for (name, source) in [
            ("openai_compat", include_str!("ai/openai_compat.rs")),
            ("model_store", include_str!("ocr/model_store.rs")),
        ] {
            assert!(
                !source.contains("Agent::new_with_config"),
                "{name} must build its HTTP agent via crate::net::build_http_agent"
            );
            assert!(
                !source.contains("Agent::config_builder"),
                "{name} must not construct ureq agent configs directly"
            );
            assert!(
                source.contains("build_http_agent("),
                "{name} must call crate::net::build_http_agent"
            );
        }
    }
}
