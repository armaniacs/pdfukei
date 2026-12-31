//! User-selected OpenAI-compatible provider (`--ai-provider openai-compat`).
//!
//! Operates **only** on explicit selection: `auto` / `apple` / `heuristic`
//! never construct this advisor and therefore never touch the network, even
//! when endpoint environment variables are set. Every attempt (success,
//! HTTP error, timeout, connection failure) emits [`AiNetworkEvent`]s for
//! live indicators and appends a masked [`CommRecord`] to the 7-day JSONL
//! communication log.

#[cfg(test)]
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

pub use super::comm_log::{
    AiCommLogger, CommLogTarget, CommRecord, LOG_RETENTION_DAYS, SINGLE_FILE_MAX_BYTES,
    SINGLE_FILE_QUARANTINE_SUFFIX, default_comm_log_dir, mask_secrets,
};
use super::comm_log::{masked_headers, sanitize_url_for_log};
use super::heuristic::{MAX_SUMMARY_CHARS, sanitize_filename, truncate_chars};
use super::{
    MetadataAdvisor, MetadataSuggestion, build_metadata_instructions, normalize_category,
    parse_model_json,
};
use crate::net::build_http_agent;
use crate::{PdfukeiError, Result};

/// Backend id for [`OpenAiCompatAdvisor`].
pub const PROVIDER_NAME: &str = "openai-compat";

/// Environment variable overrides (CLI flags take precedence).
pub const ENV_BASE_URL: &str = "PDFUKEI_AI_BASE_URL";
pub const ENV_MODEL: &str = "PDFUKEI_AI_MODEL";
/// Default environment variable holding the API key (configurable).
pub const DEFAULT_API_KEY_ENV: &str = "PDFUKEI_AI_API_KEY";
/// Default end-to-end request timeout in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// Live network indicator event (stderr in the CLI, Tauri event in the GUI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiNetworkEvent {
    /// Request started; shown immediately, even under `--quiet`.
    Started {
        base_url: String,
        host: String,
        model: String,
    },
    /// Request finished (HTTP status when a response arrived).
    Finished {
        status_code: Option<u16>,
        elapsed_ms: u64,
    },
}

/// Progress sink shared with future GUI wiring (`pdfukei://ai-network-status`).
pub type NetworkReporter = Arc<dyn Fn(AiNetworkEvent) + Send + Sync>;

/// Resolved connection settings (the API key itself never leaves this struct
/// except inside the `Authorization` header and masked log records).
#[derive(Clone)]
pub struct OpenAiCompatConfig {
    /// Display/origin base URL as configured (no trailing slash).
    pub base_url: String,
    /// Host portion for compact indicators.
    pub host: String,
    /// Full `.../chat/completions` endpoint URL actually requested.
    pub endpoint_url: String,
    pub model: String,
    /// Environment variable name the key was read from.
    pub api_key_env: String,
    api_key: String,
    pub timeout: Duration,
    pub comm_log: CommLogTarget,
    clock: fn() -> SystemTime,
}

impl std::fmt::Debug for OpenAiCompatConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatConfig")
            .field("base_url", &sanitize_url_for_log(&self.base_url))
            .field("host", &self.host)
            .field("endpoint_url", &sanitize_url_for_log(&self.endpoint_url))
            .field("model", &self.model)
            .field("api_key_env", &self.api_key_env)
            .field("api_key", &"[REDACTED]")
            .field("timeout", &self.timeout)
            .field("comm_log", &self.comm_log)
            .finish()
    }
}

impl OpenAiCompatConfig {
    /// Resolve from CLI flags with environment fallback.
    ///
    /// The API key always comes from the environment (never a CLI flag, so it
    /// cannot leak through `ps` or shell history).
    pub fn resolve(
        base_url_flag: Option<String>,
        model_flag: Option<String>,
        api_key_env: &str,
        timeout_secs: u64,
        comm_log_flag: Option<PathBuf>,
    ) -> Result<Self> {
        Self::resolve_with_env(
            base_url_flag,
            model_flag,
            api_key_env,
            None,
            timeout_secs,
            comm_log_flag,
            &|name| std::env::var(name).ok(),
        )
    }

    /// Resolve with a session-memory API key (GUI use only).
    ///
    /// The key is held in memory for this call and never persisted; prefer
    /// [`Self::resolve`] with an environment variable name when possible.
    pub fn resolve_with_key(
        base_url_flag: Option<String>,
        model_flag: Option<String>,
        api_key: &str,
        timeout_secs: u64,
        comm_log_flag: Option<PathBuf>,
    ) -> Result<Self> {
        Self::resolve_with_env(
            base_url_flag,
            model_flag,
            "session-memory",
            Some(api_key.to_string()),
            timeout_secs,
            comm_log_flag,
            &|_| None,
        )
    }

    fn resolve_with_env(
        base_url_flag: Option<String>,
        model_flag: Option<String>,
        api_key_env: &str,
        api_key_direct: Option<String>,
        timeout_secs: u64,
        comm_log_flag: Option<PathBuf>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        if api_key_env.is_empty() || api_key_env.contains('=') {
            return Err(PdfukeiError::AiMetadata(format!(
                "invalid --ai-api-key-env value {api_key_env:?}"
            )));
        }
        if timeout_secs == 0 {
            return Err(PdfukeiError::AiMetadata(
                "--ai-timeout-secs must be at least 1".to_string(),
            ));
        }
        let base_url = base_url_flag
            .or_else(|| env(ENV_BASE_URL))
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                PdfukeiError::AiMetadata(format!(
                    "missing endpoint: pass --ai-base-url or set {ENV_BASE_URL}"
                ))
            })?;
        let model = model_flag
            .or_else(|| env(ENV_MODEL))
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                PdfukeiError::AiMetadata(format!(
                    "missing model: pass --ai-model or set {ENV_MODEL}"
                ))
            })?;
        let api_key = match api_key_direct.filter(|s| !s.is_empty()) {
            Some(key) => key,
            None => env(api_key_env).filter(|s| !s.is_empty()).ok_or_else(|| {
                PdfukeiError::AiMetadata(format!(
                    "missing API key: export {api_key_env} (the key itself is never a CLI flag)"
                ))
            })?,
        };
        let (clean_base, endpoint_url, host) = normalize_base_url(&base_url)?;
        let comm_log = match comm_log_flag {
            Some(path) => CommLogTarget::SingleFile(path),
            None => CommLogTarget::DailyDir(default_comm_log_dir().ok_or_else(|| {
                PdfukeiError::AiMetadata(
                    "cannot locate the OS data directory (pass --ai-comm-log explicitly)"
                        .to_string(),
                )
            })?),
        };
        Ok(Self {
            base_url: clean_base,
            host,
            endpoint_url,
            model,
            api_key_env: api_key_env.to_string(),
            api_key,
            timeout: Duration::from_secs(timeout_secs),
            comm_log,
            clock: SystemTime::now,
        })
    }
}

/// Host portion of an authority (`host[:port]` or `[ipv6][:port]`) without
/// port or IPv6 brackets, normalized to lowercase.
fn authority_hostname(authority: &str) -> Option<String> {
    if authority.is_empty() {
        return None;
    }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        let end = stripped.find(']')?;
        let remainder = &stripped[end + 1..];
        if !remainder.is_empty() && !remainder.starts_with(':') {
            return None;
        }
        &stripped[..end]
    } else {
        authority.split(':').next().unwrap_or(authority)
    };
    if host.is_empty() {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn is_loopback_host(hostname: &str) -> bool {
    matches!(hostname, "localhost" | "127.0.0.1" | "::1")
}

/// Validate the scheme (`http`/`https` only), reject userinfo/query/fragment,
/// require `https` for non-loopback hosts, trim trailing slashes, and join
/// `/chat/completions` unless already present. Returns
/// `(base_url, endpoint_url, host)`.
///
/// Error messages intentionally never echo `raw` so rejected credentials or
/// query parameters cannot leak into logs or stderr.
pub fn normalize_base_url(raw: &str) -> Result<(String, String, String)> {
    let trimmed = raw.trim();
    let (scheme, rest) = trimmed.split_once("://").ok_or_else(|| {
        PdfukeiError::AiMetadata("endpoint URL must start with http:// or https://".to_string())
    })?;
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != "http" && scheme_lower != "https" {
        return Err(PdfukeiError::AiMetadata(
            "endpoint URL scheme must be http:// or https://".to_string(),
        ));
    }
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return Err(PdfukeiError::AiMetadata(
            "endpoint URL has no host".to_string(),
        ));
    }
    if trimmed.contains('?') || trimmed.contains('#') {
        return Err(PdfukeiError::AiMetadata(
            "endpoint URL must not include a query or fragment".to_string(),
        ));
    }
    let authority = rest.split('/').next().unwrap_or(rest);
    if authority.contains('@') {
        return Err(PdfukeiError::AiMetadata(
            "endpoint URL must not include userinfo (credentials) in the authority".to_string(),
        ));
    }
    let hostname = authority_hostname(authority)
        .ok_or_else(|| PdfukeiError::AiMetadata("endpoint URL has no host".to_string()))?;
    let host = authority.trim_end_matches(':').to_string();
    if host.is_empty() {
        return Err(PdfukeiError::AiMetadata(
            "endpoint URL has no host".to_string(),
        ));
    }
    if scheme_lower == "http" && !is_loopback_host(&hostname) {
        return Err(PdfukeiError::AiMetadata(
            "endpoint URL must use https:// (plain http:// is only allowed for loopback hosts)"
                .to_string(),
        ));
    }
    let base = format!("{scheme_lower}://{}", rest.trim_end_matches('/'));
    let endpoint = if base.ends_with("/chat/completions") {
        base.clone()
    } else {
        format!("{base}/chat/completions")
    };
    Ok((base, endpoint, host))
}

fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Metadata advisor over an explicit OpenAI-compatible endpoint.
pub struct OpenAiCompatAdvisor {
    config: OpenAiCompatConfig,
    input_filename: Option<String>,
    reporter: NetworkReporter,
}

impl OpenAiCompatAdvisor {
    pub fn new(
        config: OpenAiCompatConfig,
        input_filename: Option<String>,
        reporter: NetworkReporter,
    ) -> Self {
        Self {
            config,
            input_filename,
            reporter,
        }
    }

    fn http_agent(&self) -> ureq::Agent {
        build_http_agent(self.config.timeout, false)
    }

    /// Mask the API key (raw and URL-encoded), configured URLs, and any
    /// userinfo embedded in them from text destined for logs or errors.
    fn mask_config_secrets(&self, text: &str) -> String {
        let mut terms: Vec<String> = Vec::new();
        let push_unique = |terms: &mut Vec<String>, value: &str| {
            if !value.is_empty() && !terms.iter().any(|t| t == value) {
                terms.push(value.to_string());
            }
        };
        push_unique(&mut terms, &self.config.api_key);
        let encoded_key = url_encode_component(&self.config.api_key);
        if encoded_key != self.config.api_key {
            push_unique(&mut terms, &encoded_key);
        }
        for url in [&self.config.base_url, &self.config.endpoint_url] {
            push_unique(&mut terms, url);
            if let Some((_, rest)) = url.split_once("://") {
                let authority = rest.split('/').next().unwrap_or(rest);
                if let Some((userinfo, _)) = authority.rsplit_once('@') {
                    push_unique(&mut terms, userinfo);
                }
            }
        }
        let refs: Vec<&str> = terms.iter().map(String::as_str).collect();
        mask_secrets(text, &refs)
    }

    fn masked_ai_error(&self, msg: impl std::fmt::Display) -> PdfukeiError {
        PdfukeiError::AiMetadata(self.mask_config_secrets(&format!("{msg}")))
    }

    fn system_prompt() -> String {
        format!(
            "{}\n\n\
             出力形式: マークダウンや前置きは一切書かず、次の3つの文字列キーのみを持つ JSON オブジェクトだけを返してください:\n\
             {{\"suggested_filename\": \"...\", \"category\": \"...\", \"summary\": \"...\"}}",
            build_metadata_instructions()
        )
    }

    /// Build the single request body shared by the send path and the audit
    /// log, so the logged `request_body` always matches what is transmitted.
    fn request_body(&self, context: &str) -> serde_json::Value {
        serde_json::json!({
            "model": self.config.model,
            "messages": [
                {"role": "system", "content": Self::system_prompt()},
                {"role": "user", "content": context},
            ],
        })
    }

    /// Parse a successful response body into a suggestion, masking any parse
    /// error once at this boundary.
    fn parse_success_text(&self, text: &str) -> Result<MetadataSuggestion> {
        let (filename, category, summary) =
            extract_suggestion(text).map_err(|e| self.masked_ai_error(format!("{e:#}")))?;
        Ok(MetadataSuggestion {
            suggested_filename: sanitize_filename(&filename),
            category: normalize_category(&category),
            summary: truncate_chars(&summary, MAX_SUMMARY_CHARS),
            provider_used: PROVIDER_NAME.to_string(),
            fallback_reason: None,
        })
    }

    fn call_once(&self, body: &serde_json::Value) -> CallOutcome {
        let auth = format!("Bearer {}", self.config.api_key);
        let agent = self.http_agent();
        let response = agent
            .post(&self.config.endpoint_url)
            .header("Authorization", &auth)
            .send_json(body);
        let mut resp = match response {
            Ok(resp) => resp,
            Err(e) => {
                return CallOutcome {
                    status: None,
                    outcome: Err(self.masked_ai_error(format!("model request failed: {e}"))),
                };
            }
        };
        let status = resp.status().as_u16();
        let text = match resp
            .body_mut()
            .with_config()
            .limit(1_000_000)
            .read_to_string()
        {
            Ok(text) => text,
            Err(e) => {
                return CallOutcome {
                    status: Some(status),
                    outcome: Err(self.masked_ai_error(format!("cannot read model response: {e}"))),
                };
            }
        };
        if !(200..300).contains(&status) {
            return CallOutcome {
                status: Some(status),
                outcome: Err(
                    self.masked_ai_error(format!("model endpoint returned HTTP {status}: {text}"))
                ),
            };
        }
        let outcome = match self.parse_success_text(&text) {
            Ok(suggestion) => Ok((suggestion, Some(text))),
            Err(e) => Err(e),
        };
        CallOutcome {
            status: Some(status),
            outcome,
        }
    }
}

/// Result of one HTTP attempt: the response status when a response arrived,
/// and either the parsed suggestion with the raw response body or a masked
/// error.
struct CallOutcome {
    status: Option<u16>,
    outcome: Result<(MetadataSuggestion, Option<String>)>,
}

impl MetadataAdvisor for OpenAiCompatAdvisor {
    fn provider_name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn suggest(&self, context: &str) -> Result<MetadataSuggestion> {
        if context.trim().is_empty() {
            return Err(PdfukeiError::AiMetadata(
                "empty document context".to_string(),
            ));
        }
        let logger = AiCommLogger::new(self.config.comm_log.clone(), self.config.clock);
        (self.reporter)(AiNetworkEvent::Started {
            base_url: sanitize_url_for_log(&self.config.base_url),
            host: self.config.host.clone(),
            model: self.config.model.clone(),
        });
        let started = std::time::Instant::now();
        let request_body = self.request_body(context);
        let call = self.call_once(&request_body);
        let status = call.status;
        let elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let (response_body, error) = match &call.outcome {
            Ok((_, text)) => (text.clone().map(|t| self.mask_config_secrets(&t)), None),
            // `call_once` already masks every error it returns; masking again
            // here would re-process `[REDACTED]` markers.
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        (self.reporter)(AiNetworkEvent::Finished {
            status_code: status,
            elapsed_ms,
        });
        let record = CommRecord {
            timestamp: logger.now_rfc3339(),
            request_id: logger.next_request_id(),
            endpoint_url: sanitize_url_for_log(&self.config.endpoint_url),
            model: self.config.model.clone(),
            input_filename: self.input_filename.clone(),
            request_headers_masked: masked_headers(
                &[
                    ("Content-Type", "application/json"),
                    ("Authorization", &format!("Bearer {}", self.config.api_key)),
                ],
                &[&self.config.api_key],
            ),
            request_body,
            response_status: status,
            response_body,
            elapsed_ms,
            error,
        };
        // Audit logging is best-effort: it must never discard or mask the
        // primary suggestion outcome, including when the log path is
        // unwritable or purge fails.
        if logger.log(&record).is_err() {
            // Keep the diagnostic static: interpolating the logger error into
            // stderr can be flagged as cleartext logging of config-derived data
            // and may include a filesystem path. The primary outcome still wins.
            eprintln!("warning: failed to write communication log");
        }
        call.outcome.map(|(suggestion, _)| suggestion)
    }
}

/// Extract the suggestion object from an OpenAI-compatible chat completion
/// envelope (`choices[0].message.content`), then parse the three contract keys.
fn extract_suggestion(text: &str) -> Result<(String, String, String)> {
    let envelope: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| PdfukeiError::AiMetadata(format!("model response is not JSON: {e}")))?;
    let content = envelope
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            PdfukeiError::AiMetadata("model response lacks choices[0].message.content".to_string())
        })?;
    parse_model_json(content)
}

/// Read one line-oriented HTTP request from `stream` (test helper).
#[cfg(test)]
fn read_http_request(
    stream: &mut std::net::TcpStream,
) -> (String, std::collections::BTreeMap<String, String>, String) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).unwrap();
        raw.extend_from_slice(&buf[..n]);
        if raw.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
        .unwrap();
    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("").to_string();
    let mut headers = std::collections::BTreeMap::new();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_string(), value.trim().to_string());
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = raw[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut buf).unwrap();
        body.extend_from_slice(&buf[..n]);
    }
    (
        request_line,
        headers,
        String::from_utf8_lossy(&body).into_owned(),
    )
}

/// Serve exactly `count` canned responses on an ephemeral port (test helper).
/// Recorded HTTP request: (request line, headers, body).
#[cfg(test)]
type SeenRequests =
    Arc<std::sync::Mutex<Vec<(String, std::collections::BTreeMap<String, String>, String)>>>;

#[cfg(test)]
fn serve_canned(
    count: usize,
    responder: fn(&str, &std::collections::BTreeMap<String, String>) -> (u16, String),
) -> (String, SeenRequests, crate::net::test_server::TestTcpServer) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_thread = Arc::clone(&seen);
    let server = crate::net::test_server::TestTcpServer::spawn(count, move |mut stream| {
        let (request_line, headers, body) = read_http_request(&mut stream);
        seen_thread
            .lock()
            .unwrap()
            .push((request_line, headers, body));
        let seen_now = seen_thread.lock().unwrap();
        let (status, payload) = responder(&seen_now.last().unwrap().2, &seen_now.last().unwrap().1);
        drop(seen_now);
        let reason = if status == 200 { "OK" } else { "Error" };
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
    });
    let base_url = format!("http://{}", server.addr());
    (base_url, seen, server)
}

#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

    use super::*;

    fn test_clock() -> SystemTime {
        // 2026-12-09T00:00:00Z
        UNIX_EPOCH + Duration::from_secs(1796851200)
    }

    fn test_config(target: CommLogTarget) -> OpenAiCompatConfig {
        OpenAiCompatConfig {
            base_url: "http://127.0.0.1:9".to_string(),
            host: "127.0.0.1:9".to_string(),
            endpoint_url: "http://127.0.0.1:9/v1/chat/completions".to_string(),
            model: "test-model".to_string(),
            api_key_env: "PDFUKEI_TEST_KEY".to_string(),
            api_key: "sk-test-secret".to_string(),
            timeout: Duration::from_secs(5),
            comm_log: target,
            clock: test_clock,
        }
    }

    #[test]
    fn normalizes_endpoint_urls() {
        let (base, endpoint, host) = normalize_base_url("https://example.com/v1/").unwrap();
        assert_eq!(base, "https://example.com/v1");
        assert_eq!(endpoint, "https://example.com/v1/chat/completions");
        assert_eq!(host, "example.com");
        let (_, endpoint2, _) =
            normalize_base_url("https://example.com/v1/chat/completions").unwrap();
        assert_eq!(endpoint2, "https://example.com/v1/chat/completions");
        assert!(normalize_base_url("ftp://example.com/v1").is_err());
        assert!(normalize_base_url("example.com/v1").is_err());
        assert!(normalize_base_url("https:///").is_err());
        assert!(normalize_base_url("  ").is_err());
    }

    #[test]
    fn normalize_base_url_rejects_userinfo_query_and_fragment() {
        for raw in [
            "https://user:pass@api.example.com/v1",
            "http://user@localhost:8080/v1",
            "https://api.example.com/v1?token=secret",
            "https://api.example.com/v1#fragment",
            "http://127.0.0.1:8080/v1?api_key=sk-test",
        ] {
            let err = normalize_base_url(raw).unwrap_err();
            let msg = format!("{err:#}");
            assert!(!msg.contains("pass@"), "error leaked credentials");
            assert!(!msg.contains("secret"), "error leaked query");
            assert!(!msg.contains("sk-test"), "error leaked query key");
        }
        // `@` in the path is not userinfo and stays valid.
        let (base, endpoint, _) = normalize_base_url("https://api.example.com/v1/@team").unwrap();
        assert_eq!(base, "https://api.example.com/v1/@team");
        assert_eq!(
            endpoint,
            "https://api.example.com/v1/@team/chat/completions"
        );
    }

    #[test]
    fn normalize_base_url_allows_loopback_http_and_requires_https_otherwise() {
        for raw in [
            "http://api.example.com/v1",
            "http://example.com/v1",
            "http://10.0.0.1/v1",
            "http://[2001:db8::1]/v1",
        ] {
            let err = normalize_base_url(raw).unwrap_err();
            let msg = format!("{err:#}");
            assert!(
                msg.to_ascii_lowercase().contains("https"),
                "expected https guidance"
            );
        }
        for (raw, expected_host) in [
            ("http://127.0.0.1:8080/v1", "127.0.0.1:8080"),
            ("http://localhost:8080/v1", "localhost:8080"),
            ("http://localhost/v1", "localhost"),
            ("http://[::1]:8080/v1", "[::1]:8080"),
            ("http://[::1]/v1", "[::1]"),
        ] {
            let (base, endpoint, host) = normalize_base_url(raw).unwrap();
            assert_eq!(base, raw.trim_end_matches('/'));
            assert_eq!(endpoint, format!("{base}/chat/completions"));
            assert_eq!(host, expected_host);
        }
        // Malformed bracketed IPv6 authorities with trailing junk are rejected.
        assert!(normalize_base_url("http://[::1].evil.example/v1").is_err());
        // HTTPS remains valid for arbitrary hosts and loopback.
        assert!(normalize_base_url("https://api.example.com/v1").is_ok());
        assert!(normalize_base_url("https://127.0.0.1:8443/v1").is_ok());
        assert!(normalize_base_url("https://[::1]:8443/v1").is_ok());
    }

    #[test]
    fn debug_output_redacts_api_key() {
        let config = test_config(CommLogTarget::SingleFile(PathBuf::from("/tmp/comm.jsonl")));
        let debug = format!("{config:?}");
        assert!(!debug.contains("sk-test-secret"), "Debug leaked key");
        assert!(debug.contains("[REDACTED]"), "Debug missing redaction");
        assert!(debug.contains("test-model"));
    }

    #[test]
    fn resolve_rejects_unsafe_urls_without_echoing_secrets_or_logging() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("comm.jsonl");
        let err = OpenAiCompatConfig::resolve_with_key(
            Some("https://user:pass@api.example.com/v1".to_string()),
            Some("m1".to_string()),
            "sk-test-secret",
            5,
            Some(log_path.clone()),
        )
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(!msg.contains("pass"), "error leaked credentials");
        assert!(!log_path.exists(), "rejected URL must not create logs");

        let err = OpenAiCompatConfig::resolve_with_key(
            Some("https://api.example.com/v1?api_key=sk-test-secret".to_string()),
            Some("m1".to_string()),
            "sk-test-secret",
            5,
            Some(log_path.clone()),
        )
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(!msg.contains("sk-test-secret"), "error leaked query");
        assert!(!log_path.exists());

        let err = OpenAiCompatConfig::resolve_with_key(
            Some("http://api.example.com/v1".to_string()),
            Some("m1".to_string()),
            "sk-test-secret",
            5,
            Some(log_path.clone()),
        )
        .unwrap_err();
        assert!(format!("{err:#}").to_ascii_lowercase().contains("https"));
        assert!(!log_path.exists());
    }

    #[test]
    fn resolve_with_key_over_loopback_logs_clean_endpoint_url() {
        let (base_url, _, handle) = serve_canned(1, |_, _| {
            (
                200,
                r#"{"choices": [{"message": {"content": "{\"suggested_filename\": \"a\", \"category\": \"その他\", \"summary\": \"s\"}"}}]}"#.to_string(),
            )
        });
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("comm.jsonl");
        let config = OpenAiCompatConfig::resolve_with_key(
            Some(format!("{base_url}/v1")),
            Some("m1".to_string()),
            "sk-test-secret",
            5,
            Some(log_path.clone()),
        )
        .unwrap();
        assert_eq!(
            config.endpoint_url,
            format!("{base_url}/v1/chat/completions")
        );
        let advisor = OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}));
        advisor.suggest("本文").unwrap();
        handle.join().unwrap();
        let log = std::fs::read_to_string(&log_path).unwrap();
        assert!(!log.contains("sk-test-secret"));
        let line: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
        let endpoint = line["endpoint_url"].as_str().unwrap();
        assert_eq!(endpoint, format!("{base_url}/v1/chat/completions"));
        assert!(!endpoint.contains('@'));
        assert!(!endpoint.contains('?'));
        assert!(!endpoint.contains('#'));
    }

    #[test]
    fn mask_config_secrets_hides_api_key_encodings_and_url_credentials() {
        let mut config = test_config(CommLogTarget::SingleFile(PathBuf::from("/tmp/comm.jsonl")));
        config.api_key = "sk+test/secret".to_string();
        config.base_url = "https://alice:pass123@api.example.com/v1".to_string();
        config.endpoint_url =
            "https://alice:pass123@api.example.com/v1/chat/completions".to_string();
        let advisor = OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}));
        let masked = advisor.mask_config_secrets(
            "failed https://alice:pass123@api.example.com/v1 key=sk+test/secret enc=sk%2Btest%2Fsecret",
        );
        assert!(!masked.contains("pass123"));
        assert!(!masked.contains("alice:pass"));
        assert!(!masked.contains("sk+test/secret"));
        assert!(!masked.contains("sk%2Btest%2Fsecret"));
        assert!(masked.contains("[REDACTED]"));
    }

    #[test]
    fn config_resolution_prefers_flags_and_requires_key_from_env() {
        let log_dir = tempfile::tempdir().unwrap();
        let log_path = log_dir.path().join("comm.jsonl");
        let cfg = OpenAiCompatConfig::resolve_with_env(
            Some("http://127.0.0.1:9/v1/".to_string()),
            Some("m1".to_string()),
            "PDFUKEI_TEST_P11_KEY",
            None,
            10,
            Some(log_path.clone()),
            &|name| (name == "PDFUKEI_TEST_P11_KEY").then(|| "k123".to_string()),
        )
        .unwrap();
        assert_eq!(cfg.endpoint_url, "http://127.0.0.1:9/v1/chat/completions");
        assert_eq!(cfg.model, "m1");
        let missing = OpenAiCompatConfig::resolve_with_env(
            Some("http://127.0.0.1:9/v1".to_string()),
            Some("m1".to_string()),
            "PDFUKEI_TEST_P11_KEY",
            None,
            10,
            Some(log_path),
            &|_| None,
        );
        assert!(missing.is_err());
    }
    #[test]
    fn request_body_contains_model_messages_and_system_prompt() {
        let config = test_config(CommLogTarget::SingleFile(PathBuf::from("/tmp/comm.jsonl")));
        let advisor = OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}));
        let body = advisor.request_body("請求書 本文");
        let object = body.as_object().unwrap();
        assert_eq!(object.len(), 2);
        assert_eq!(body["model"], "test-model");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "system");
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("suggested_filename")
        );
        assert_eq!(messages[1]["role"], "user");
        assert_eq!(messages[1]["content"], "請求書 本文");
    }

    #[test]
    fn logged_request_body_matches_body_received_by_server() {
        let (base_url, seen, handle) = serve_canned(1, |_, _| {
            (
                200,
                r#"{"choices": [{"message": {"content": "{\"suggested_filename\": \"a\", \"category\": \"その他\", \"summary\": \"s\"}"}}]}"#.to_string(),
            )
        });
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("comm.jsonl");
        let mut config = test_config(CommLogTarget::SingleFile(log_path.clone()));
        config.base_url = base_url.clone();
        config.endpoint_url = format!("{base_url}/v1/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        let advisor = OpenAiCompatAdvisor::new(
            config,
            Some("scan.pdf".to_string()),
            Arc::new(|_: AiNetworkEvent| {}),
        );
        advisor.suggest("請求書 2026年12月9日").unwrap();
        handle.join().unwrap();

        let received: serde_json::Value = {
            let recorded = seen.lock().unwrap();
            assert_eq!(recorded.len(), 1);
            serde_json::from_str(&recorded[0].2).unwrap()
        };
        let log = std::fs::read_to_string(&log_path).unwrap();
        let line: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
        assert_eq!(
            line["request_body"], received,
            "logged request_body must match the JSON received by the server"
        );
        assert_eq!(received["model"], "test-model");
    }

    #[test]
    fn success_path_reports_events_and_masks_key_in_log() {
        let (base_url, seen, handle) = serve_canned(1, |_, headers| {
            let auth = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.as_str());
            assert_eq!(auth, Some("Bearer sk-test-secret"));
            (
                200,
                r#"{"choices": [{"message": {"content": "{\"suggested_filename\": \"2026-12-09_請求書\", \"category\": \"会計・経理\", \"summary\": \"要約文\"}"}}]}"#.to_string(),
            )
        });
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("comm.jsonl");
        let mut config = test_config(CommLogTarget::SingleFile(log_path.clone()));
        config.base_url = base_url.clone();
        config.endpoint_url = format!("{base_url}/v1/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);
        let advisor = OpenAiCompatAdvisor::new(
            config,
            Some("scan.pdf".to_string()),
            Arc::new(move |e| events_cb.lock().unwrap().push(e)),
        );
        let suggestion = advisor.suggest("請求書 2026年12月9日").unwrap();
        assert_eq!(suggestion.provider_used, "openai-compat");
        assert_eq!(suggestion.category, "会計・経理");
        assert_eq!(suggestion.suggested_filename, "2026-12-09_請求書");
        handle.join().unwrap();

        let recorded = seen.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].0.starts_with("POST /v1/chat/completions"));

        let evts = events.lock().unwrap();
        assert!(matches!(evts[0], AiNetworkEvent::Started { .. }));
        assert!(matches!(
            evts[1],
            AiNetworkEvent::Finished {
                status_code: Some(200),
                ..
            }
        ));

        let log = std::fs::read_to_string(&log_path).unwrap();
        assert!(!log.contains("sk-test-secret"), "key must be masked");
        assert!(log.contains("[REDACTED]"));
        assert!(log.contains("\"response_status\":200"));
        assert!(log.contains("scan.pdf"));
    }

    #[test]
    #[allow(deprecated)]
    fn https_endpoint_connects_with_ring_provider_and_returns_error_instead_of_panicking() {
        let handle = crate::net::test_server::TestTcpServer::spawn(1, |mut stream| {
            // Close immediately after the TLS ClientHello so the handshake fails.
            let _ = stream.write_all(b"not tls");
        });
        let addr = handle.addr();
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("comm.jsonl");
        let mut config = test_config(CommLogTarget::SingleFile(log_path));
        config.base_url = format!("https://{addr}");
        config.host = addr.to_string();
        config.endpoint_url = format!("https://{addr}/v1/chat/completions");
        config.timeout = Duration::from_secs(2);
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);
        let advisor = OpenAiCompatAdvisor::new(
            config,
            None,
            Arc::new(move |e| events_cb.lock().unwrap().push(e)),
        );
        let agent = advisor.http_agent();
        let agent_config = agent.config();
        assert_eq!(
            agent_config.timeouts().global,
            Some(Duration::from_secs(2)),
            "config.timeout must be carried into the shared agent"
        );
        assert!(!agent_config.http_status_as_error());
        assert!(
            agent_config
                .tls_config()
                .unversioned_rustls_crypto_provider()
                .is_some(),
            "ring CryptoProvider must be configured"
        );
        let err = advisor.suggest("本文").unwrap_err();
        handle.join().unwrap();
        assert!(format!("{err:#}").contains("model request failed"));
        let evts = events.lock().unwrap();
        assert_eq!(evts.len(), 2);
        assert!(matches!(
            evts[1],
            AiNetworkEvent::Finished {
                status_code: None,
                ..
            }
        ));
    }

    #[test]
    fn http_error_is_logged_and_reported_without_key_leak() {
        let (base_url, _, handle) =
            serve_canned(1, |_, _| (500, r#"{"error": "boom"}"#.to_string()));
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("comm.jsonl");
        let mut config = test_config(CommLogTarget::SingleFile(log_path.clone()));
        config.base_url = base_url.clone();
        config.endpoint_url = format!("{base_url}/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let events_cb = Arc::clone(&events);
        let advisor = OpenAiCompatAdvisor::new(
            config,
            None,
            Arc::new(move |e| events_cb.lock().unwrap().push(e)),
        );
        let err = advisor.suggest("本文").unwrap_err();
        assert!(format!("{err:#}").contains("500"));
        handle.join().unwrap();
        let evts = events.lock().unwrap();
        assert_eq!(evts.len(), 2);
        assert!(matches!(
            evts[1],
            AiNetworkEvent::Finished {
                status_code: Some(500),
                ..
            }
        ));
        let log = std::fs::read_to_string(&log_path).unwrap();
        assert!(!log.contains("sk-test-secret"));
        assert!(log.contains("\"response_status\":500"));
    }

    #[test]
    fn logging_failure_does_not_fail_successful_suggestion() {
        let (base_url, _, handle) = serve_canned(1, |_, _| {
            (
                200,
                r#"{"choices": [{"message": {"content": "{\"suggested_filename\": \"ok\", \"category\": \"その他\", \"summary\": \"s\"}"}}]}"#.to_string(),
            )
        });
        let dir = tempfile::tempdir().unwrap();
        // A directory at the log path makes every read/write fail.
        let log_path = dir.path().join("broken.jsonl");
        std::fs::create_dir(&log_path).unwrap();
        let mut config = test_config(CommLogTarget::SingleFile(log_path));
        config.base_url = base_url.clone();
        config.endpoint_url = format!("{base_url}/v1/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        let advisor = OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}));
        let suggestion = advisor
            .suggest("本文")
            .expect("log write failure must not fail a successful suggestion");
        assert_eq!(suggestion.suggested_filename, "ok");
        handle.join().unwrap();
    }

    #[test]
    fn logging_failure_keeps_primary_api_error() {
        let (base_url, _, handle) =
            serve_canned(1, |_, _| (500, r#"{"error": "boom"}"#.to_string()));
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("broken.jsonl");
        std::fs::create_dir(&log_path).unwrap();
        let mut config = test_config(CommLogTarget::SingleFile(log_path));
        config.base_url = base_url.clone();
        config.endpoint_url = format!("{base_url}/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        let advisor = OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}));
        let err = advisor
            .suggest("本文")
            .expect_err("API error must still be returned");
        let msg = format!("{err:#}");
        assert!(msg.contains("500"), "primary API error must survive: {msg}");
        assert!(
            !msg.contains("cannot read log file"),
            "log failure must not mask the primary error: {msg}"
        );
        handle.join().unwrap();
    }

    #[test]
    fn daily_dir_logging_failure_does_not_fail_successful_suggestion() {
        let (base_url, _, handle) = serve_canned(1, |_, _| {
            (
                200,
                r#"{"choices": [{"message": {"content": "{\"suggested_filename\": \"daily-ok\", \"category\": \"その他\", \"summary\": \"s\"}"}}]}"#.to_string(),
            )
        });
        let dir = tempfile::tempdir().unwrap();
        // A regular file where the daily log directory should be makes every
        // daily log write fail.
        let blocked_dir = dir.path().join("blocked-logs");
        std::fs::write(&blocked_dir, b"not a directory").unwrap();
        let mut config = test_config(CommLogTarget::DailyDir(blocked_dir));
        config.base_url = base_url.clone();
        config.endpoint_url = format!("{base_url}/v1/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        let advisor = OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}));
        let suggestion = advisor
            .suggest("本文")
            .expect("daily log failure must not fail a successful suggestion");
        assert_eq!(suggestion.suggested_filename, "daily-ok");
        handle.join().unwrap();
    }

    #[test]
    fn authority_hostname_parses_host_port_and_ipv6_authority() {
        assert_eq!(
            authority_hostname("example.com:443"),
            Some("example.com".to_string())
        );
        assert_eq!(
            authority_hostname("Example.COM"),
            Some("example.com".to_string())
        );
        assert_eq!(
            authority_hostname("[2001:DB8::1]:443"),
            Some("2001:db8::1".to_string())
        );
        assert_eq!(authority_hostname("[::1]"), Some("::1".to_string()));
        assert_eq!(authority_hostname(""), None);
        assert_eq!(authority_hostname(":443"), None);
        assert_eq!(authority_hostname("[::1]junk"), None);
        assert_eq!(authority_hostname("[::1"), None);
    }

    #[test]
    fn normalize_base_url_preserves_paths_ports_and_ipv6_authority() {
        assert_eq!(
            normalize_base_url("https://api.example.com:8443/v1/").unwrap(),
            (
                "https://api.example.com:8443/v1".to_string(),
                "https://api.example.com:8443/v1/chat/completions".to_string(),
                "api.example.com:8443".to_string(),
            )
        );
        assert_eq!(
            normalize_base_url("https://api.example.com/v1/chat/completions/").unwrap(),
            (
                "https://api.example.com/v1/chat/completions".to_string(),
                "https://api.example.com/v1/chat/completions".to_string(),
                "api.example.com".to_string(),
            )
        );
        assert_eq!(
            normalize_base_url("https://[2001:db8::1]:8443/v1/").unwrap(),
            (
                "https://[2001:db8::1]:8443/v1".to_string(),
                "https://[2001:db8::1]:8443/v1/chat/completions".to_string(),
                "[2001:db8::1]:8443".to_string(),
            )
        );
        assert_eq!(
            normalize_base_url("HTTPS://Example.COM/v1/").unwrap(),
            (
                "https://Example.COM/v1".to_string(),
                "https://Example.COM/v1/chat/completions".to_string(),
                "Example.COM".to_string(),
            )
        );
    }

    fn call_once_advisor(base_url: &str) -> OpenAiCompatAdvisor {
        let mut config = test_config(CommLogTarget::SingleFile(PathBuf::from("/tmp/comm.jsonl")));
        config.base_url = base_url.to_string();
        config.endpoint_url = format!("{base_url}/v1/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}))
    }

    #[test]
    fn call_once_returns_structured_success_and_errors() {
        let (base_url, _, handle) = serve_canned(1, |_, _| {
            (
                200,
                r#"{"choices": [{"message": {"content": "{\"suggested_filename\": \"2026-12-09_請求書\", \"category\": \"会計・経理\", \"summary\": \"要約文\"}"}}]}"#.to_string(),
            )
        });
        let advisor = call_once_advisor(&base_url);
        let body = advisor.request_body("請求書");
        let call = advisor.call_once(&body);
        assert_eq!(call.status, Some(200));
        let (suggestion, raw_body) = call.outcome.unwrap();
        assert_eq!(suggestion.suggested_filename, "2026-12-09_請求書");
        assert_eq!(suggestion.category, "会計・経理");
        assert_eq!(suggestion.summary, "要約文");
        assert_eq!(suggestion.provider_used, "openai-compat");
        assert!(raw_body.unwrap().contains("choices"));
        handle.join().unwrap();

        let (base_url, _, handle) =
            serve_canned(1, |_, _| (500, r#"{"error": "boom"}"#.to_string()));
        let advisor = call_once_advisor(&base_url);
        let call = advisor.call_once(&advisor.request_body("請求書"));
        assert_eq!(call.status, Some(500));
        let err = call.outcome.unwrap_err();
        assert!(format!("{err:#}").contains("HTTP 500"));
        handle.join().unwrap();

        let (base_url, _, handle) = serve_canned(1, |_, _| (200, "not-json".to_string()));
        let advisor = call_once_advisor(&base_url);
        let call = advisor.call_once(&advisor.request_body("請求書"));
        assert_eq!(call.status, Some(200));
        let err = call.outcome.unwrap_err();
        assert!(
            format!("{err:#}").contains("model response is not JSON"),
            "{err:#}"
        );
        handle.join().unwrap();

        let (base_url, _, handle) = serve_canned(1, |_, _| (200, r#"{"choices": []}"#.to_string()));
        let advisor = call_once_advisor(&base_url);
        let call = advisor.call_once(&advisor.request_body("請求書"));
        assert_eq!(call.status, Some(200));
        let err = call.outcome.unwrap_err();
        assert!(
            format!("{err:#}").contains("model response lacks choices[0].message.content"),
            "{err:#}"
        );
        handle.join().unwrap();
    }

    #[test]
    fn config_secret_masking_is_applied_exactly_once_in_errors_and_logs() {
        // An API key literally equal to "REDACTED" exposes double masking as
        // "[[REDACTED]]": each pass rewrites the marker emitted by the previous.
        let (base_url, _, handle) = serve_canned(1, |_, _| (500, "REDACTED".to_string()));
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("comm.jsonl");
        let mut config = test_config(CommLogTarget::SingleFile(log_path.clone()));
        config.api_key = "REDACTED".to_string();
        config.base_url = base_url.clone();
        config.endpoint_url = format!("{base_url}/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        let advisor = OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}));
        let err = advisor.suggest("本文").unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("HTTP 500: [REDACTED]"), "{msg}");
        assert!(!msg.contains("[[REDACTED]]"), "error masked twice: {msg}");
        handle.join().unwrap();

        let log = std::fs::read_to_string(&log_path).unwrap();
        let line: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
        let logged_error = line["error"].as_str().unwrap();
        assert!(
            logged_error.contains("HTTP 500: [REDACTED]"),
            "{logged_error}"
        );
        assert!(
            !logged_error.contains("[[REDACTED]]"),
            "log error masked twice: {logged_error}"
        );
    }

    #[test]
    fn response_body_secret_masking_is_applied_exactly_once() {
        let (base_url, _, handle) = serve_canned(1, |_, _| {
            (
                200,
                r#"{"choices": [{"message": {"content": "{\"suggested_filename\": \"ok\", \"category\": \"その他\", \"summary\": \"s\"}"}}], "echo": "REDACTED"}"#.to_string(),
            )
        });
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("comm.jsonl");
        let mut config = test_config(CommLogTarget::SingleFile(log_path.clone()));
        config.api_key = "REDACTED".to_string();
        config.base_url = base_url.clone();
        config.endpoint_url = format!("{base_url}/chat/completions");
        config.host = base_url.trim_start_matches("http://").to_string();
        let advisor = OpenAiCompatAdvisor::new(config, None, Arc::new(|_: AiNetworkEvent| {}));
        advisor.suggest("本文").unwrap();
        handle.join().unwrap();

        let log = std::fs::read_to_string(&log_path).unwrap();
        let line: serde_json::Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
        let response_body = line["response_body"].as_str().unwrap();
        assert!(
            response_body.contains("\"echo\": \"[REDACTED]\""),
            "{response_body}"
        );
        assert!(!response_body.contains("[[REDACTED]]"), "{response_body}");
    }
}
