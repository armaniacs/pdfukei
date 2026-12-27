//! Shared test-only helpers for PP-OCRv6, orono-tiny, and super-res model store tests.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::manifest::bytes_to_lower_hex;
use crate::net::test_server::TestTcpServer;

enum TestHttpResponse {
    /// `200 OK` with an optional `Content-Length` header.
    Ok { body: Vec<u8>, content_length: bool },
    /// `404 Not Found` with an empty body.
    NotFound,
}

/// The single localhost HTTP/1.1 test server used by all model store tests.
fn serve_with_handler(
    max_requests: usize,
    handler: impl Fn(&str) -> TestHttpResponse + Send + 'static,
) -> (SocketAddr, TestTcpServer) {
    let server = TestTcpServer::spawn(max_requests, move |mut stream| {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut req_line = String::new();
        if reader.read_line(&mut req_line).is_err() {
            return;
        }
        loop {
            let mut h = String::new();
            if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                break;
            }
        }
        let path = req_line.split_whitespace().nth(1).unwrap_or("/");
        match handler(path) {
            TestHttpResponse::Ok {
                body,
                content_length: true,
            } => {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
            TestHttpResponse::Ok {
                body,
                content_length: false,
            } => {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
                for chunk in body.chunks(4 * 1024) {
                    if stream.write_all(chunk).is_err() {
                        break;
                    }
                }
                let _ = stream.flush();
            }
            TestHttpResponse::NotFound => {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        }
    });
    let addr = server.addr();
    (addr, server)
}

/// Serve an in-memory map of `path without leading '/' -> body`; unknown paths return 404.
pub(crate) fn serve_bodies(
    files: BTreeMap<String, Vec<u8>>,
    max_requests: usize,
) -> (SocketAddr, TestTcpServer) {
    serve_with_handler(max_requests, move |path| {
        let key = path.trim_start_matches('/');
        match files.get(key) {
            Some(body) => TestHttpResponse::Ok {
                body: body.clone(),
                content_length: true,
            },
            None => TestHttpResponse::NotFound,
        }
    })
}

/// Serve files from `<root>/<path without leading '/'>`; missing files return 404.
pub(crate) fn serve_files(root: PathBuf, max_requests: usize) -> (SocketAddr, TestTcpServer) {
    serve_with_handler(max_requests, move |path| {
        let name = path.trim_start_matches('/');
        match std::fs::read(root.join(name)) {
            Ok(body) => TestHttpResponse::Ok {
                body,
                content_length: true,
            },
            Err(_) => TestHttpResponse::NotFound,
        }
    })
}

/// Serve each request body without `Content-Length` and close the connection after the body.
pub(crate) fn serve_without_content_length(
    body: Vec<u8>,
    max_requests: usize,
) -> (SocketAddr, TestTcpServer) {
    serve_with_handler(max_requests, move |_| TestHttpResponse::Ok {
        body: body.clone(),
        content_length: false,
    })
}

pub(crate) fn sha_hex(bytes: &[u8]) -> String {
    bytes_to_lower_hex(&Sha256::digest(bytes))
}

pub(crate) fn assert_no_part_or_target(dir: &Path, target: &Path) {
    assert!(!target.exists(), "target must not be created: {target:?}");
    if dir.exists() {
        let leftover: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            leftover.is_empty(),
            "no .part or final file may remain after failure: {leftover:?}"
        );
    }
}
