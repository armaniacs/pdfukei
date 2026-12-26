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
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
/// Communication log retention (7 days, in hours for file-name math).
pub const LOG_RETENTION_DAYS: i64 = 7;
/// Maximum total size of a [`CommLogTarget::SingleFile`] log in bytes.
///
/// Every append compacts the file: records older than [`LOG_RETENTION_DAYS`]
/// are removed, then the oldest fresh records are dropped until the rewritten
/// file fits this budget. The newest record is always retained.
pub const SINGLE_FILE_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Sibling suffix used to quarantine unparseable lines from a single-file log.
pub const SINGLE_FILE_QUARANTINE_SUFFIX: &str = ".corrupt";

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

/// Where communication records go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommLogTarget {
    /// OS data dir, one `ai-comm-YYYY-MM-DD.jsonl` per UTC day + 7-day purge.
    DailyDir(PathBuf),
    /// Explicit single file with 7-day record compaction on every write.
    SingleFile(PathBuf),
}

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

/// Strip URL userinfo, query, and fragment before a URL is shown in logs or
/// error messages. Valid endpoints never contain them, so this is a
/// defense-in-depth helper for manually constructed configs.
fn sanitize_url_for_log(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_string();
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);
    let tail = &rest[authority_end..];
    let path = tail.split(['?', '#']).next().unwrap_or("");
    format!("{scheme}://{host}{path}")
}

/// Host portion of a `scheme://host[:port]/...` string without port or IPv6
/// brackets, normalized to lowercase.
fn authority_hostname(rest: &str) -> Option<String> {
    let authority = rest.split('/').next().unwrap_or(rest);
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
    let hostname = authority_hostname(rest)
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

/// OS-standard `<data-dir>/pdfukei/logs` directory.
pub fn default_comm_log_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support/pdfukei/logs"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(|base| PathBuf::from(base).join("pdfukei/logs"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
            Some(PathBuf::from(dir).join("pdfukei/logs"))
        } else {
            std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".local/share/pdfukei/logs"))
        }
    }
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

/// Replace every occurrence of each secret with `[REDACTED]`.
pub fn mask_secrets(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_string();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        out = out.replace(secret, "[REDACTED]");
    }
    out
}

fn is_sensitive_header_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("authoriz")
        || lower.contains("api-key")
        || lower.contains("apikey")
        || lower.contains("token")
        || lower.contains("secret")
}

/// Serialize request headers with sensitive values masked.
fn masked_headers(pairs: &[(&str, &str)], secrets: &[&str]) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (name, value) in pairs {
        // Keep the auth scheme (`Bearer`) for audit readability, mask the credential.
        let shown = if name.eq_ignore_ascii_case("authorization") {
            match value.split_once(' ') {
                Some((scheme, credential)) if !credential.trim().is_empty() => {
                    format!("{scheme} [REDACTED]")
                }
                _ => "[REDACTED]".to_string(),
            }
        } else if is_sensitive_header_name(name) {
            "[REDACTED]".to_string()
        } else {
            mask_secrets(value, secrets)
        };
        map.insert((*name).to_string(), serde_json::Value::String(shown));
    }
    serde_json::Value::Object(map)
}

/// One communication attempt for the JSONL audit log.
#[derive(Debug, Clone)]
pub struct CommRecord {
    pub timestamp: String,
    pub request_id: String,
    pub endpoint_url: String,
    pub model: String,
    pub input_filename: Option<String>,
    pub request_headers_masked: serde_json::Value,
    pub request_body: serde_json::Value,
    pub response_status: Option<u16>,
    pub response_body: Option<String>,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

impl CommRecord {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "timestamp": self.timestamp,
            "request_id": self.request_id,
            "endpoint_url": self.endpoint_url,
            "model": self.model,
            "input_filename": self.input_filename,
            "request_headers_masked": self.request_headers_masked,
            "request_body": self.request_body,
            "response_status": self.response_status,
            "response_body": self.response_body,
            "elapsed_ms": self.elapsed_ms,
            "error": self.error,
        })
    }
}

/// Days since the Unix epoch for a UTC calendar date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let mp = ((month + 9) % 12) as u64;
    let doy = (153 * mp + 2) / 5 + (day as u64 - 1);
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

fn days_since_epoch(now: SystemTime) -> i64 {
    now.duration_since(UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86400) as i64)
        .unwrap_or(0)
}

/// `YYYY-MM-DD` (UTC) for `days` since the epoch, or `None` when out of range.
fn date_stamp(days: i64) -> Option<(i64, u32, u32)> {
    if !(0..=3652058).contains(&days) {
        return None;
    }
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    Some((if m <= 2 { y + 1 } else { y }, m, d))
}

fn rfc3339_utc(now: SystemTime) -> String {
    let duration = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let days = (duration.as_secs() / 86400) as i64;
    let secs_of_day = duration.as_secs() % 86400;
    let (y, m, d) = date_stamp(days).unwrap_or((1970, 1, 1));
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60,
    )
}

/// Parse our own `YYYY-MM-DDTHH:MM:SSZ` timestamps back to epoch days.
fn parse_record_days(timestamp: &str) -> Option<i64> {
    let date = timestamp.split('T').next()?;
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// Append-only JSONL communication logger with 7-day retention.
pub struct AiCommLogger {
    target: CommLogTarget,
    clock: fn() -> SystemTime,
    request_counter: std::sync::atomic::AtomicU64,
    max_single_file_bytes: usize,
}

impl AiCommLogger {
    pub fn new(target: CommLogTarget, clock: fn() -> SystemTime) -> Self {
        Self {
            target,
            clock,
            request_counter: std::sync::atomic::AtomicU64::new(0),
            max_single_file_bytes: SINGLE_FILE_MAX_BYTES,
        }
    }

    /// Clock timestamp for "now" (injectable for deterministic tests).
    pub fn now_rfc3339(&self) -> String {
        rfc3339_utc((self.clock)())
    }

    /// Unique-ish request id without extra dependencies.
    pub fn next_request_id(&self) -> String {
        let n = self
            .request_counter
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = (self.clock)()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("p{}-{}n{n}", std::process::id(), nanos)
    }

    /// Append `record` and enforce 7-day retention (purge or compaction).
    pub fn log(&self, record: &CommRecord) -> Result<()> {
        match &self.target {
            CommLogTarget::DailyDir(dir) => self.log_daily(dir, record),
            CommLogTarget::SingleFile(path) => self.log_single(path, record),
        }
    }

    /// Enforce 7-day retention without appending a record.
    ///
    /// Used by the GUI "open communication log" flow: purge first, then
    /// reveal the folder.
    pub fn purge(&self) -> Result<()> {
        match &self.target {
            CommLogTarget::DailyDir(dir) => self.purge_daily_dir(dir, self.today_days()),
            CommLogTarget::SingleFile(path) => self.compact_single_file(path),
        }
    }

    fn write_jsonl_line(&self, path: &Path, line: &str) -> Result<()> {
        use std::io::Write;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            crate::safe_fs::create_private_dir_all(parent).map_err(|source| {
                PdfukeiError::AiMetadata(format!(
                    "cannot create log dir {}: {source}",
                    parent.display()
                ))
            })?;
        }
        let mut file = crate::safe_fs::open_private_append(path).map_err(|source| {
            PdfukeiError::AiMetadata(format!("cannot open log file {}: {source}", path.display()))
        })?;
        file.write_all(line.as_bytes()).map_err(|source| {
            PdfukeiError::AiMetadata(format!(
                "cannot write log file {}: {source}",
                path.display()
            ))
        })?;
        file.write_all(b"\n").map_err(|source| {
            PdfukeiError::AiMetadata(format!(
                "cannot write log file {}: {source}",
                path.display()
            ))
        })?;
        Ok(())
    }

    fn today_days(&self) -> i64 {
        days_since_epoch((self.clock)())
    }

    fn log_daily(&self, dir: &Path, record: &CommRecord) -> Result<()> {
        let today = self.today_days();
        let (y, m, d) = date_stamp(today).unwrap_or((1970, 1, 1));
        let path = dir.join(format!("ai-comm-{y:04}-{m:02}-{d:02}.jsonl"));
        self.write_jsonl_line(&path, &record.to_json().to_string())?;
        self.purge_daily_dir(dir, today)?;
        Ok(())
    }

    /// Delete `ai-comm-YYYY-MM-DD.jsonl` files older than 7 days.
    /// Only exact-name matches are touched; unrelated files are never deleted.
    fn purge_daily_dir(&self, dir: &Path, today: i64) -> Result<()> {
        if !dir.exists() {
            crate::safe_fs::create_private_dir_all(dir).map_err(|source| {
                PdfukeiError::AiMetadata(format!(
                    "cannot create log dir {}: {source}",
                    dir.display()
                ))
            })?;
            return Ok(());
        }
        let entries = std::fs::read_dir(dir).map_err(|source| {
            PdfukeiError::AiMetadata(format!("cannot list log dir {}: {source}", dir.display()))
        })?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(days) = parse_daily_filename(&name)
                && today - days > LOG_RETENTION_DAYS
            {
                std::fs::remove_file(entry.path()).map_err(|source| {
                    PdfukeiError::AiMetadata(format!(
                        "cannot purge old log {}: {source}",
                        entry.path().display()
                    ))
                })?;
            }
        }
        Ok(())
    }

    fn log_single(&self, path: &Path, record: &CommRecord) -> Result<()> {
        let (mut kept, corrupt) = self.read_fresh_records(path, self.today_days())?;
        if !corrupt.is_empty() {
            self.quarantine_corrupt_lines(path, &corrupt)?;
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            crate::safe_fs::create_private_dir_all(parent).map_err(|source| {
                PdfukeiError::AiMetadata(format!(
                    "cannot create log dir {}: {source}",
                    parent.display()
                ))
            })?;
        }
        kept.push(record.to_json().to_string());
        let kept = trim_single_file_records(kept, self.max_single_file_bytes);
        self.write_single_file(path, &kept)
    }

    /// Read single-file records, returning `(fresh_records, unparseable_lines)`.
    ///
    /// Fresh records are those parsed with a timestamp within 7 days. Lines
    /// with an invalid timestamp are treated as unparseable and returned for
    /// quarantine instead of being silently discarded; valid but expired
    /// records are dropped by the retention policy.
    fn read_fresh_records(&self, path: &Path, today: i64) -> Result<(Vec<String>, Vec<String>)> {
        let mut kept = Vec::new();
        let mut corrupt = Vec::new();
        if path.exists() {
            let content = std::fs::read_to_string(path).map_err(|source| {
                PdfukeiError::AiMetadata(format!(
                    "cannot read log file {}: {source}",
                    path.display()
                ))
            })?;
            for line in content.lines().filter(|l| !l.trim().is_empty()) {
                let days = serde_json::from_str::<serde_json::Value>(line)
                    .ok()
                    .and_then(|value| {
                        value
                            .get("timestamp")
                            .and_then(|t| t.as_str())
                            .and_then(parse_record_days)
                    });
                match days {
                    Some(days) if today - days <= LOG_RETENTION_DAYS => {
                        kept.push(line.to_string());
                    }
                    Some(_) => {}
                    None => corrupt.push(line.to_string()),
                }
            }
        }
        Ok((kept, corrupt))
    }

    fn quarantine_corrupt_lines(&self, path: &Path, lines: &[String]) -> Result<()> {
        let quarantine = single_file_quarantine_path(path);
        for line in lines {
            self.write_jsonl_line(&quarantine, line)?;
        }
        Ok(())
    }

    /// Atomically rewrite the single-file log (compaction helper).
    fn write_single_file(&self, path: &Path, lines: &[String]) -> Result<()> {
        use std::io::Write;
        let mut payload = lines.join("\n");
        payload.push('\n');
        crate::safe_fs::write_atomic(path, "tmp-pdfukei", |file| {
            file.write_all(payload.as_bytes())
        })
        .map_err(|source| {
            PdfukeiError::AiMetadata(format!(
                "cannot write log file {}: {source}",
                path.display()
            ))
        })
    }

    /// Rewrite the single-file log keeping only in-retention records,
    /// quarantining unparseable lines and enforcing the size budget.
    fn compact_single_file(&self, path: &Path) -> Result<()> {
        if !path.exists() {
            return Ok(());
        }
        let (kept, corrupt) = self.read_fresh_records(path, self.today_days())?;
        if !corrupt.is_empty() {
            self.quarantine_corrupt_lines(path, &corrupt)?;
        }
        let kept = trim_single_file_records(kept, self.max_single_file_bytes);
        self.write_single_file(path, &kept)
    }
}

fn single_file_quarantine_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(SINGLE_FILE_QUARANTINE_SUFFIX);
    PathBuf::from(name)
}

/// Drop the oldest lines until the rewritten JSONL payload fits `max_bytes`.
///
/// Each retained line is counted with its trailing newline. The newest line
/// is always kept so the current attempt remains auditable even if it alone
/// exceeds the budget.
fn trim_single_file_records(lines: Vec<String>, max_bytes: usize) -> Vec<String> {
    let mut total: usize = lines.iter().map(|line| line.len() + 1).sum();
    let mut start = 0;
    while total > max_bytes && lines.len().saturating_sub(start) > 1 {
        total -= lines[start].len() + 1;
        start += 1;
    }
    lines[start..].to_vec()
}

/// Parse `ai-comm-YYYY-MM-DD.jsonl` to epoch days (`None` for anything else,
/// so user files in the same folder are never touched).
fn parse_daily_filename(name: &str) -> Option<i64> {
    let stem = name.strip_prefix("ai-comm-")?.strip_suffix(".jsonl")?;
    let mut parts = stem.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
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

    fn call_once(
        &self,
        context: &str,
    ) -> (Option<u16>, Result<(MetadataSuggestion, Option<String>)>) {
        let body = self.request_body(context);
        let auth = format!("Bearer {}", self.config.api_key);
        let agent = self.http_agent();
        let response = agent
            .post(&self.config.endpoint_url)
            .header("Authorization", &auth)
            .send_json(&body);
        match response {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let text = match resp
                    .body_mut()
                    .with_config()
                    .limit(1_000_000)
                    .read_to_string()
                {
                    Ok(text) => text,
                    Err(e) => {
                        return (
                            Some(status),
                            Err(PdfukeiError::AiMetadata(self.mask_config_secrets(
                                &format!("cannot read model response: {e}"),
                            ))),
                        );
                    }
                };
                if !(200..300).contains(&status) {
                    return (
                        Some(status),
                        Err(PdfukeiError::AiMetadata(self.mask_config_secrets(
                            &format!("model endpoint returned HTTP {status}: {text}"),
                        ))),
                    );
                }
                match extract_suggestion(&text).map_err(|e| {
                    PdfukeiError::AiMetadata(self.mask_config_secrets(&format!("{e:#}")))
                }) {
                    Ok((filename, category, summary)) => (
                        Some(status),
                        Ok((
                            MetadataSuggestion {
                                suggested_filename: sanitize_filename(&filename),
                                category: normalize_category(&category),
                                summary: truncate_chars(&summary, MAX_SUMMARY_CHARS),
                                provider_used: PROVIDER_NAME.to_string(),
                                fallback_reason: None,
                            },
                            Some(text),
                        )),
                    ),
                    Err(e) => (Some(status), Err(e)),
                }
            }
            Err(e) => (
                None,
                Err(PdfukeiError::AiMetadata(
                    self.mask_config_secrets(&format!("model request failed: {e}")),
                )),
            ),
        }
    }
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
        let (status, outcome) = self.call_once(context);
        let elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let (response_body, error) = match &outcome {
            Ok((_, text)) => (text.clone().map(|t| self.mask_config_secrets(&t)), None),
            Err(e) => (None, Some(self.mask_config_secrets(&format!("{e:#}")))),
        };
        (self.reporter)(AiNetworkEvent::Finished {
            status_code: status,
            elapsed_ms,
        });
        let request_body = self.request_body(context);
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
        match outcome {
            Ok((suggestion, _)) => Ok(suggestion),
            Err(e) => Err(e),
        }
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
    fn civil_date_math_round_trips() {
        // Epoch-day anchors verified against the proleptic Gregorian calendar.
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 12, 9), 20796);
        assert_eq!(days_from_civil(2026, 12, 1), 20788);
        assert_eq!(days_from_civil(2026, 12, 2), 20789);
        assert_eq!(days_from_civil(2026, 11, 1), 20758);
        for (y, m, d) in [
            (2026, 12, 9),
            (2026, 1, 1),
            (2025, 2, 28),
            (2024, 2, 29),
            (2000, 1, 1),
        ] {
            let days = days_from_civil(y, m, d);
            assert_eq!(date_stamp(days), Some((y, m, d)));
            assert_eq!(
                parse_daily_filename(&format!("ai-comm-{y:04}-{m:02}-{d:02}.jsonl")),
                Some(days)
            );
        }
        assert_eq!(parse_record_days("2026-12-08T00:00:00Z"), Some(20795));
        assert_eq!(parse_daily_filename("notes.txt"), None);
        assert_eq!(parse_daily_filename("ai-comm-2026-12-01.jsonl.bak"), None);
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
    fn sanitize_url_for_log_strips_userinfo_query_and_fragment() {
        assert_eq!(
            sanitize_url_for_log(
                "https://user:pass@api.example.com/v1/chat/completions?key=sk#frag"
            ),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(
            sanitize_url_for_log("http://127.0.0.1:8080/v1/chat/completions"),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
    }

    #[test]
    fn masks_secrets_everywhere() {
        assert_eq!(
            mask_secrets("Bearer sk-test-secret here", &["sk-test-secret"]),
            "Bearer [REDACTED] here"
        );
        let headers = masked_headers(
            &[
                ("Content-Type", "application/json"),
                ("Authorization", "Bearer sk-test-secret"),
                ("X-Key", "sk-test-secret"),
            ],
            &["sk-test-secret"],
        );
        assert_eq!(headers["Authorization"], "Bearer [REDACTED]");
        // Non-sensitive names keep values, but embedded secrets still scrubbed.
        assert_eq!(headers["Content-Type"], "application/json");
        assert_eq!(headers["X-Key"], "[REDACTED]");
    }

    #[test]
    fn daily_log_purges_only_expired_ai_comm_files() {
        let dir = tempfile::tempdir().unwrap();
        // 8 days old (2026-12-01), exactly 7 days old (2026-12-02), and today.
        for name in [
            "ai-comm-2026-12-01.jsonl",
            "ai-comm-2026-12-02.jsonl",
            "notes.txt",
            "ai-comm-2026-12-01.jsonl.bak",
        ] {
            std::fs::write(dir.path().join(name), "old\n").unwrap();
        }
        let logger = AiCommLogger::new(
            CommLogTarget::DailyDir(dir.path().to_path_buf()),
            test_clock,
        );
        logger
            .purge_daily_dir(dir.path(), days_since_epoch(test_clock()))
            .unwrap();
        assert!(
            !dir.path().join("ai-comm-2026-12-01.jsonl").exists(),
            "8 days old purged"
        );
        assert!(
            dir.path().join("ai-comm-2026-12-02.jsonl").exists(),
            "exactly 7 days kept"
        );
        assert!(dir.path().join("notes.txt").exists(), "unrelated file kept");
        assert!(
            dir.path().join("ai-comm-2026-12-01.jsonl.bak").exists(),
            "suffixed file kept"
        );
    }

    #[test]
    fn single_file_log_compacts_expired_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("custom.jsonl");
        let old = serde_json::json!({"timestamp": "2026-11-01T00:00:00Z", "v": 1});
        let fresh = serde_json::json!({"timestamp": "2026-12-08T00:00:00Z", "v": 2});
        std::fs::write(&path, format!("{old}\n{fresh}\n")).unwrap();
        let logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        let record = CommRecord {
            timestamp: logger.now_rfc3339(),
            request_id: "r1".to_string(),
            endpoint_url: "http://x/v1/chat/completions".to_string(),
            model: "m".to_string(),
            input_filename: None,
            request_headers_masked: serde_json::json!({}),
            request_body: serde_json::json!({}),
            response_status: Some(200),
            response_body: Some("{}".to_string()),
            elapsed_ms: 3,
            error: None,
        };
        logger.log(&record).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(!content.contains("\"v\":1"), "38-day-old record compacted");
        assert!(content.contains("\"v\":2"), "1-day-old record kept");
        assert!(content.contains("r1"), "new record appended");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn daily_log_is_created_private_with_private_dir() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let log_dir = root.path().join("ai-logs");
        let logger = AiCommLogger::new(CommLogTarget::DailyDir(log_dir.clone()), test_clock);
        let record = CommRecord {
            timestamp: logger.now_rfc3339(),
            request_id: "r-private".to_string(),
            endpoint_url: "http://x/v1/chat/completions".to_string(),
            model: "m".to_string(),
            input_filename: None,
            request_headers_masked: serde_json::json!({}),
            request_body: serde_json::json!({}),
            response_status: Some(200),
            response_body: Some("{}".to_string()),
            elapsed_ms: 1,
            error: None,
        };
        logger.log(&record).unwrap();

        let today = logger.today_days();
        let (y, m, d) = date_stamp(today).unwrap();
        let path = log_dir.join(format!("ai-comm-{y:04}-{m:02}-{d:02}.jsonl"));
        assert!(path.is_file(), "daily log must exist");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600,
            "new daily log must be created with 0600 from the start"
        );
        assert_eq!(
            std::fs::metadata(&log_dir).unwrap().permissions().mode() & 0o777,
            0o700,
            "new log directory must be created with 0700"
        );
    }

    #[cfg(unix)]
    #[test]
    fn single_file_log_ignores_legacy_fixed_temp_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("custom.jsonl");
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"untouched").unwrap();
        // Old implementation used this exact fixed temp name; an attacker can
        // pre-create it as a symlink.
        let legacy_tmp = dir.path().join("custom.jsonl.tmp-pdfukei");
        symlink(&victim, &legacy_tmp).unwrap();

        let logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        let record = CommRecord {
            timestamp: logger.now_rfc3339(),
            request_id: "r-symlink".to_string(),
            endpoint_url: "http://x/v1/chat/completions".to_string(),
            model: "m".to_string(),
            input_filename: None,
            request_headers_masked: serde_json::json!({}),
            request_body: serde_json::json!({}),
            response_status: Some(200),
            response_body: Some("{}".to_string()),
            elapsed_ms: 1,
            error: None,
        };
        logger.log(&record).unwrap();

        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"untouched",
            "single-file log rewrite must not follow a fixed-name symlink"
        );
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("r-symlink"), "record must be persisted");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600,
            "single-file log must be 0600 after atomic rename"
        );
        assert!(
            std::fs::symlink_metadata(&legacy_tmp)
                .unwrap()
                .file_type()
                .is_symlink(),
            "legacy temp symlink must be left untouched"
        );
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

    fn test_record(logger: &AiCommLogger, request_id: &str) -> CommRecord {
        CommRecord {
            timestamp: logger.now_rfc3339(),
            request_id: request_id.to_string(),
            endpoint_url: "http://x/v1/chat/completions".to_string(),
            model: "m".to_string(),
            input_filename: None,
            request_headers_masked: serde_json::json!({}),
            request_body: serde_json::json!({}),
            response_status: Some(200),
            response_body: Some("{}".to_string()),
            elapsed_ms: 1,
            error: None,
        }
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
    fn single_file_log_caps_size_and_drops_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("comm.jsonl");
        let mut logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);

        let mut template = test_record(&logger, "r0");
        template.response_body = Some("x".repeat(200));
        let line_bytes = template.to_json().to_string().len() + 1;
        // Room for exactly two records; every add must evict the oldest.
        let cap = line_bytes * 2 + 1;
        logger.max_single_file_bytes = cap;

        for i in 1..=7 {
            let mut record = template.clone();
            record.request_id = format!("r{i}");
            logger.log(&record).unwrap();
            assert!(
                std::fs::metadata(&path).unwrap().len() as usize <= cap,
                "log must stay within the size cap"
            );
        }

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.len() <= cap);
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2, "only the newest records fit");
        assert!(
            lines
                .iter()
                .all(|line| serde_json::from_str::<serde_json::Value>(line).is_ok())
        );
        assert!(content.contains("\"r6\""), "newest-1 record kept");
        assert!(content.contains("\"r7\""), "newest record kept");
        assert!(!content.contains("\"r1\""), "oldest record evicted");
    }

    #[test]
    fn unparseable_single_file_lines_are_quarantined_and_valid_records_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("comm.jsonl");
        std::fs::write(
            &path,
            concat!(
                "not-json-garbage\n",
                "{\"timestamp\":\"2026-11-01T00:00:00Z\",\"v\":1}\n",
                "{\"timestamp\":\"2026-12-09T00:00:00Z\",\"v\":2}\n",
                "{\"timestamp\":\"bogus\",\"v\":3}\n",
            ),
        )
        .unwrap();
        let logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        let record = test_record(&logger, "r-new");
        logger.log(&record).unwrap();

        let main = std::fs::read_to_string(&path).unwrap();
        assert!(main.contains("\"v\":2"), "valid fresh record preserved");
        assert!(main.contains("r-new"), "new record appended");
        assert!(!main.contains("not-json-garbage"));
        assert!(!main.contains("\"v\":3"));
        assert!(!main.contains("\"v\":1"), "expired valid record dropped");

        let quarantine = std::fs::read_to_string(single_file_quarantine_path(&path)).unwrap();
        assert!(quarantine.contains("not-json-garbage"));
        assert!(quarantine.contains("\"v\":3"));
        assert!(!quarantine.contains("\"v\":2"));
    }
}
