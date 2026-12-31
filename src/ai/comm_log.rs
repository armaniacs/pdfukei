//! Append-only JSONL audit logging, secret masking, and retention management
//! for OpenAI-compatible AI requests.
//!
//! This module performs no network I/O (enforced by the I7 guard in
//! `tests/guards/architecture_guard.rs`).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{PdfukeiError, Result};

/// Communication log retention (7 days, in hours for file-name math).
pub const LOG_RETENTION_DAYS: i64 = 7;
/// Maximum size of a single communication log file in bytes.
///
/// Shared by [`CommLogTarget::SingleFile`] and each daily file of
/// [`CommLogTarget::DailyDir`]. Records older than [`LOG_RETENTION_DAYS`] are
/// removed, then the oldest fresh records are dropped until the rewritten
/// file fits this budget. The newest record is always retained. Reads of
/// oversized files are bounded to the tail window of this size.
pub const SINGLE_FILE_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Sibling suffix used to quarantine unparseable lines from a single-file log.
pub const SINGLE_FILE_QUARANTINE_SUFFIX: &str = ".corrupt";

/// Where communication records go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommLogTarget {
    /// OS data dir, one `ai-comm-YYYY-MM-DD.jsonl` per UTC day + 7-day purge,
    /// with the same per-file size cap as [`CommLogTarget::SingleFile`].
    DailyDir(PathBuf),
    /// Explicit single file with 7-day record compaction on every write.
    SingleFile(PathBuf),
}

/// Strip URL userinfo, query, and fragment before a URL is shown in logs or
/// error messages. Valid endpoints never contain them, so this is a
/// defense-in-depth helper for manually constructed configs.
pub(super) fn sanitize_url_for_log(url: &str) -> String {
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
pub(super) fn masked_headers(pairs: &[(&str, &str)], secrets: &[&str]) -> serde_json::Value {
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

/// Parse `YYYY-MM-DD` to epoch days, validating numeric shape and ranges.
fn parse_ymd_days(s: &str) -> Option<i64> {
    let mut parts = s.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// Parse our own `YYYY-MM-DDTHH:MM:SSZ` timestamps back to epoch days.
fn parse_record_days(timestamp: &str) -> Option<i64> {
    let date = timestamp.split('T').next()?;
    parse_ymd_days(date)
}

fn ensure_private_log_dir(dir: &Path) -> Result<()> {
    crate::safe_fs::create_private_dir_all(dir).map_err(|source| {
        PdfukeiError::AiMetadata(format!("cannot create log dir {}: {source}", dir.display()))
    })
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

    fn ensure_parent_dir(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            ensure_private_log_dir(parent)?;
        }
        Ok(())
    }

    fn write_jsonl_line(&self, path: &Path, line: &str) -> Result<()> {
        self.ensure_parent_dir(path)?;
        let mut file = crate::safe_fs::open_private_append(path).map_err(|source| {
            PdfukeiError::AiMetadata(format!("cannot open log file {}: {source}", path.display()))
        })?;
        let payload = format!("{line}\n");
        file.write_all(payload.as_bytes()).map_err(|source| {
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
        let len = std::fs::metadata(&path)
            .map_err(|source| {
                PdfukeiError::AiMetadata(format!(
                    "cannot inspect log file {}: {source}",
                    path.display()
                ))
            })?
            .len();
        if len > self.max_single_file_bytes as u64 {
            // Reuse the single-file compaction path (7-day filter, corrupt
            // line quarantine, size trim, atomic 0600 rewrite).
            self.rewrite_single_file(&path, None)?;
        }
        Ok(())
    }

    /// Delete `ai-comm-YYYY-MM-DD.jsonl` files older than 7 days.
    /// Only exact-name matches are touched; unrelated files are never deleted.
    fn purge_daily_dir(&self, dir: &Path, today: i64) -> Result<()> {
        if !dir.exists() {
            ensure_private_log_dir(dir)?;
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

    /// Rewrite the single-file log, optionally appending `push_line` after
    /// retention filtering and before size trimming.
    fn rewrite_single_file(&self, path: &Path, push_line: Option<String>) -> Result<()> {
        let (mut kept, corrupt) = self.read_fresh_records(path, self.today_days())?;
        if !corrupt.is_empty() {
            self.quarantine_corrupt_lines(path, &corrupt)?;
        }
        if let Some(line) = push_line {
            kept.push(line);
        }
        let kept = trim_single_file_records(kept, self.max_single_file_bytes);
        self.ensure_parent_dir(path)?;
        self.write_single_file(path, &kept)
    }

    fn log_single(&self, path: &Path, record: &CommRecord) -> Result<()> {
        self.rewrite_single_file(path, Some(record.to_json().to_string()))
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
        if let Some(content) = self.read_log_content(path)? {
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

    /// Read the log file for parsing, bounded by `max_single_file_bytes`.
    ///
    /// Files within the cap are read whole (unchanged behavior). Oversized
    /// files are never loaded wholesale: only the trailing window of at most
    /// `max_single_file_bytes` bytes is read, dropping the leading partial
    /// line. If that window contains no complete line (a single line exceeds
    /// the cap), an explicit error is returned instead of reading the file.
    fn read_log_content(&self, path: &Path) -> Result<Option<String>> {
        if !path.exists() {
            return Ok(None);
        }
        let read_err = |source: &dyn std::fmt::Display| {
            PdfukeiError::AiMetadata(format!("cannot read log file {}: {source}", path.display()))
        };
        let max = self.max_single_file_bytes;
        let len = std::fs::metadata(path)
            .map_err(|source| read_err(&source))?
            .len();
        if len <= max as u64 {
            let content = std::fs::read_to_string(path).map_err(|source| read_err(&source))?;
            return Ok(Some(content));
        }
        // Read one extra byte before the tail so we can tell whether the tail
        // starts on a line boundary (the preceding byte is '\n').
        let window = max
            .checked_add(1)
            .ok_or_else(|| read_err(&"log size cap overflow"))?;
        let start = len - window as u64;
        let mut file = File::open(path).map_err(|source| read_err(&source))?;
        file.seek(SeekFrom::Start(start))
            .map_err(|source| read_err(&source))?;
        let mut buf = vec![0u8; window];
        file.read_exact(&mut buf)
            .map_err(|source| read_err(&source))?;
        let complete = if buf[0] == b'\n' {
            &buf[1..]
        } else {
            match buf[1..].iter().position(|&b| b == b'\n') {
                Some(pos) => &buf[1 + pos + 1..],
                None => {
                    return Err(PdfukeiError::AiMetadata(format!(
                        "log file {} exceeds the {} byte cap with a single oversized line",
                        path.display(),
                        max
                    )));
                }
            }
        };
        if complete.is_empty() {
            return Err(PdfukeiError::AiMetadata(format!(
                "log file {} exceeds the {} byte cap with a single oversized line",
                path.display(),
                max
            )));
        }
        let content = std::str::from_utf8(complete)
            .map_err(|source| read_err(&source))?
            .to_string();
        Ok(Some(content))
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
        self.rewrite_single_file(path, None)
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
    parse_ymd_days(stem)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn test_clock() -> SystemTime {
        // 2026-12-09T00:00:00Z
        UNIX_EPOCH + Duration::from_secs(1796851200)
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

    #[test]
    fn compact_single_file_preserves_fresh_records_and_quarantines_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("comm.jsonl");
        let expired = "{\"timestamp\":\"2026-11-01T00:00:00Z\",\"v\":1}";
        let fresh_a = "{\"timestamp\":\"2026-12-08T00:00:00Z\",\"v\":2}";
        let fresh_b = "{\"timestamp\":\"2026-12-09T00:00:00Z\",\"v\":4}";
        let corrupt_json = "{\"timestamp\":\"bogus\",\"v\":3}";
        std::fs::write(
            &path,
            format!("not-json-garbage\n{expired}\n{fresh_a}\n{corrupt_json}\n{fresh_b}\n"),
        )
        .unwrap();
        let logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        logger.purge().unwrap();

        let main = std::fs::read_to_string(&path).unwrap();
        assert_eq!(main, format!("{fresh_a}\n{fresh_b}\n"));
        let quarantine = std::fs::read_to_string(single_file_quarantine_path(&path)).unwrap();
        assert_eq!(quarantine, format!("not-json-garbage\n{corrupt_json}\n"));
    }

    #[test]
    fn purge_single_file_missing_path_is_noop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing-dir").join("comm.jsonl");
        let logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        logger.purge().unwrap();
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }

    #[test]
    fn single_file_log_creates_missing_parent_directory() {
        let dir = tempfile::tempdir().unwrap();
        let log_dir = dir.path().join("nested").join("logs");
        let path = log_dir.join("comm.jsonl");
        let logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        logger.log(&test_record(&logger, "r-nested")).unwrap();
        assert!(path.is_file());
        assert!(std::fs::read_to_string(&path).unwrap().contains("r-nested"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&log_dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
    }

    fn daily_path(logger: &AiCommLogger, dir: &Path) -> PathBuf {
        let (y, m, d) = date_stamp(logger.today_days()).unwrap();
        dir.join(format!("ai-comm-{y:04}-{m:02}-{d:02}.jsonl"))
    }

    #[test]
    fn daily_log_below_cap_appends_exact_jsonl_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let logger = AiCommLogger::new(
            CommLogTarget::DailyDir(dir.path().to_path_buf()),
            test_clock,
        );
        let path = daily_path(&logger, dir.path());
        let r1 = test_record(&logger, "r1");
        let r2 = test_record(&logger, "r2");
        logger.log(&r1).unwrap();
        let first = std::fs::read_to_string(&path).unwrap();
        logger.log(&r2).unwrap();
        let second = std::fs::read_to_string(&path).unwrap();
        assert!(
            second.starts_with(&first),
            "existing bytes must be untouched"
        );
        assert_eq!(
            second,
            format!("{}\n{}\n", r1.to_json(), r2.to_json()),
            "under-cap daily log must be appended-only JSONL in order"
        );
        assert!(!single_file_quarantine_path(&path).exists());
    }

    #[test]
    fn daily_log_caps_size_and_drops_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let mut logger = AiCommLogger::new(
            CommLogTarget::DailyDir(dir.path().to_path_buf()),
            test_clock,
        );
        let path = daily_path(&logger, dir.path());
        let mut template = test_record(&logger, "r0");
        template.response_body = Some("x".repeat(200));
        let line_bytes = template.to_json().to_string().len() + 1;
        let cap = line_bytes * 2 + 1;
        logger.max_single_file_bytes = cap;

        for i in 1..=7 {
            let mut record = template.clone();
            record.request_id = format!("r{i}");
            logger.log(&record).unwrap();
            assert!(
                std::fs::metadata(&path).unwrap().len() as usize <= cap,
                "daily log must stay within the size cap"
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600,
                "daily trim rewrite must stay 0600"
            );
        }
    }

    #[test]
    fn daily_log_cap_rewrite_quarantines_corrupt_line() {
        let dir = tempfile::tempdir().unwrap();
        let mut logger = AiCommLogger::new(
            CommLogTarget::DailyDir(dir.path().to_path_buf()),
            test_clock,
        );
        let path = daily_path(&logger, dir.path());
        let base = test_record(&logger, "r-base");
        let line_bytes = base.to_json().to_string().len() + 1;
        let corrupt = "not-json-tail";
        logger.max_single_file_bytes = line_bytes + 64;
        std::fs::write(&path, format!("{}\n{corrupt}\n", base.to_json())).unwrap();
        let next = test_record(&logger, "r-next");
        logger.log(&next).unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("r-next"), "newest record kept");
        assert!(!content.contains("not-json-tail"));
        assert!(std::fs::metadata(&path).unwrap().len() as usize <= logger.max_single_file_bytes);
        let quarantine = std::fs::read_to_string(single_file_quarantine_path(&path)).unwrap();
        assert!(quarantine.contains("not-json-tail"));
    }

    #[test]
    fn oversized_log_is_read_from_bounded_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("comm.jsonl");
        let mut logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        let fresh = test_record(&logger, "r-fresh").to_json().to_string();
        let cap = fresh.len() + 128;
        logger.max_single_file_bytes = cap;

        let expired = "{\"timestamp\":\"2026-11-01T00:00:00Z\",\"old\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}\n";
        let mut body = String::new();
        while body.len() < cap * 10 {
            body.push_str(expired);
        }
        body.push_str("not-json-tail\n");
        body.push_str(&fresh);
        body.push('\n');
        std::fs::write(&path, &body).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() as usize > cap * 10);

        logger.purge().unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(content, format!("{fresh}\n"));
        let quarantine = std::fs::read_to_string(single_file_quarantine_path(&path)).unwrap();
        assert_eq!(quarantine, "not-json-tail\n");
    }

    #[test]
    fn oversized_log_read_drops_partial_leading_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("comm.jsonl");
        let mut logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        let fresh_a = test_record(&logger, "r-a").to_json().to_string();
        let fresh_b = test_record(&logger, "r-b").to_json().to_string();
        // Cap fits one full line (plus a partial line prefix) in the tail.
        let cap = fresh_b.len() + 64;
        logger.max_single_file_bytes = cap;

        let expired = "{\"timestamp\":\"2026-11-01T00:00:00Z\",\"old\":\"yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy\"}\n";
        let mut body = String::new();
        while body.len() < cap * 5 {
            body.push_str(expired);
        }
        body.push_str(&fresh_a);
        body.push('\n');
        body.push_str(&fresh_b);
        body.push('\n');
        std::fs::write(&path, &body).unwrap();

        let (kept, corrupt) = logger
            .read_fresh_records(&path, logger.today_days())
            .unwrap();
        assert!(corrupt.is_empty());
        assert_eq!(kept, vec![fresh_b], "partial leading line is discarded");
    }

    #[test]
    fn read_cap_boundary_exact_is_read_whole_and_one_byte_over_is_bounded_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("comm.jsonl");
        let mut logger = AiCommLogger::new(CommLogTarget::SingleFile(path.clone()), test_clock);
        let cap = 128usize;
        logger.max_single_file_bytes = cap;
        let make_line = |total: usize| {
            let prefix = "{\"timestamp\":\"2026-12-09T00:00:00Z\",\"pad\":\"";
            let suffix = "\"}";
            let pad = total - 1 - prefix.len() - suffix.len();
            format!("{prefix}{}{suffix}\n", "x".repeat(pad))
        };

        let exact = make_line(cap);
        assert_eq!(exact.len(), cap);
        std::fs::write(&path, &exact).unwrap();
        let (kept, corrupt) = logger
            .read_fresh_records(&path, logger.today_days())
            .unwrap();
        assert!(corrupt.is_empty());
        assert_eq!(kept.len(), 1, "file at exactly the cap is read normally");

        let over = make_line(cap + 1);
        assert_eq!(over.len(), cap + 1);
        std::fs::write(&path, &over).unwrap();
        let err = logger.purge().unwrap_err();
        assert!(
            matches!(err, PdfukeiError::AiMetadata(_)),
            "single oversized line must return explicit AiMetadata error"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            over,
            "oversized file must be left untouched on read error"
        );
    }
}
