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

/// Non-blocking, timeout-bounded loopback TCP server for unit tests.
///
/// Prevents deadlocks when a client errors or panics before connecting by
/// polling `accept()` with a stop flag and absolute deadline, and setting both
/// read and write timeouts on accepted streams.
#[cfg(test)]
pub(crate) mod test_server {
    use std::io::ErrorKind;
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    const DEFAULT_DEADLINE: Duration = Duration::from_secs(5);
    const POLL_INTERVAL: Duration = Duration::from_millis(2);
    const STREAM_IO_TIMEOUT: Duration = Duration::from_secs(5);

    pub(crate) struct TestTcpServer {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl TestTcpServer {
        pub(crate) fn spawn(
            max_requests: usize,
            on_connection: impl FnMut(TcpStream) + Send + 'static,
        ) -> Self {
            Self::spawn_with_deadline(max_requests, DEFAULT_DEADLINE, on_connection)
        }

        pub(crate) fn spawn_with_deadline(
            max_requests: usize,
            deadline: Duration,
            mut on_connection: impl FnMut(TcpStream) + Send + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback test server");
            listener
                .set_nonblocking(true)
                .expect("set test listener non-blocking");
            let addr = listener.local_addr().expect("read test listener addr");
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = Arc::clone(&stop);
            let expires_at = Instant::now() + deadline;

            let handle = std::thread::spawn(move || {
                let mut handled = 0usize;
                while handled < max_requests
                    && !stop_flag.load(Ordering::Acquire)
                    && Instant::now() < expires_at
                {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(STREAM_IO_TIMEOUT));
                            let _ = stream.set_write_timeout(Some(STREAM_IO_TIMEOUT));
                            on_connection(stream);
                            handled += 1;
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            std::thread::sleep(POLL_INTERVAL);
                        }
                        Err(_) => break,
                    }
                }
            });

            Self {
                addr,
                stop,
                handle: Some(handle),
            }
        }

        pub(crate) fn addr(&self) -> SocketAddr {
            self.addr
        }

        pub(crate) fn join(mut self) -> std::thread::Result<()> {
            self.stop.store(true, Ordering::Release);
            match self.handle.take() {
                Some(handle) => handle.join(),
                None => Ok(()),
            }
        }
    }

    impl Drop for TestTcpServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn test_tcp_server_drops_cleanly_without_client_within_100ms() {
        let start = std::time::Instant::now();
        let server = test_server::TestTcpServer::spawn(1, |_stream| {});
        let _addr = server.addr();
        drop(server);
        assert!(
            start.elapsed() < Duration::from_millis(100),
            "TestTcpServer must exit promptly when dropped with no connecting client (elapsed={:?})",
            start.elapsed()
        );
    }

    #[test]
    fn https_request_without_valid_server_returns_error_without_panicking() {
        use std::io::Write;

        let server = test_server::TestTcpServer::spawn(1, |mut stream| {
            // Answer the TLS ClientHello with garbage so the handshake fails.
            let _ = stream.write_all(b"not tls");
        });
        let addr = server.addr();
        let agent = build_http_agent(Duration::from_secs(2), false);
        let result = agent
            .get(&format!("https://{addr}/v1/chat/completions"))
            .call();
        assert!(result.is_err());
        server.join().unwrap();
    }

    #[test]
    fn network_clients_build_agents_only_through_shared_builder() {
        for (name, source) in [
            ("openai_compat", include_str!("ai/openai_compat.rs")),
            (
                "model_store_download",
                include_str!("ocr/model_store/download.rs"),
            ),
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

        for (name, source) in [
            ("model_store_mod", include_str!("ocr/model_store/mod.rs")),
            (
                "model_store_context",
                include_str!("ocr/model_store/context.rs"),
            ),
            (
                "model_store_manifest",
                include_str!("ocr/model_store/manifest.rs"),
            ),
            (
                "model_store_pinned",
                include_str!("ocr/model_store/pinned.rs"),
            ),
            (
                "model_store_ppocr",
                include_str!("ocr/model_store/ppocr.rs"),
            ),
        ] {
            for forbidden in [
                "Agent::new_with_config",
                "Agent::config_builder",
                "build_http_agent(",
                "ureq::",
            ] {
                assert!(
                    !source.contains(forbidden),
                    "{name} must not reference `{forbidden}`; network access belongs in download.rs"
                );
            }
        }
    }
}
