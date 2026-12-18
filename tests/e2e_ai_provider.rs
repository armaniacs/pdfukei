//! End-to-end CLI tests for PBI-11: user-selected OpenAI-compatible provider.
//!
//! A minimal in-test HTTP mock stands in for the endpoint (no network beyond
//! loopback). Assertions pin: explicit-selection-only communication, stderr
//! indicators (even with `--quiet`), masked 7-day JSONL logging with purge,
//! `auto` never touching the network, and usage errors.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

fn pdfukei_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pdfukei"))
}

/// Recorded HTTP request: (request line, headers, body).
#[cfg(test)]
type SeenRequests = Arc<Mutex<Vec<(String, Vec<(String, String)>, String)>>>;

/// Serve `count` canned chat-completion responses, recording requests.
fn serve_canned(
    count: usize,
    status: u16,
    payload: String,
) -> (String, SeenRequests, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_thread = Arc::clone(&seen);
    let handle = std::thread::spawn(move || {
        listener.set_nonblocking(false).ok();
        for _ in 0..count {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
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
            let mut headers = Vec::new();
            let mut content_length = 0usize;
            for line in lines {
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        content_length = value.trim().parse().unwrap_or(0);
                    }
                    headers.push((name.trim().to_string(), value.trim().to_string()));
                }
            }
            let mut body = raw[header_end..].to_vec();
            while body.len() < content_length {
                let n = stream.read(&mut buf).unwrap();
                body.extend_from_slice(&buf[..n]);
            }
            seen_thread.lock().unwrap().push((
                request_line,
                headers,
                String::from_utf8_lossy(&body).into_owned(),
            ));
            let reason = if status == 200 { "OK" } else { "Error" };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });
    (base_url, seen, handle)
}

fn suggestion_payload(filename: &str, category: &str, summary: &str) -> String {
    let inner = serde_json::json!({
        "suggested_filename": filename,
        "category": category,
        "summary": summary,
    })
    .to_string();
    serde_json::json!({
        "choices": [{"message": {"content": inner}}],
    })
    .to_string()
}

fn write_text_pdf(path: &Path, lines: &[&str]) {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut ops = vec![Operation::new("BT", vec![])];
    for (i, line) in lines.iter().enumerate() {
        ops.push(Operation::new(
            "Tj",
            vec![Object::String(
                line.as_bytes().to_vec(),
                lopdf::StringFormat::Literal,
            )],
        ));
        if i + 1 < lines.len() {
            ops.push(Operation::new(
                "Td",
                vec![Object::Integer(0), Object::Integer(-30)],
            ));
        }
    }
    ops.push(Operation::new("ET", vec![]));
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    std::fs::write(path, buf).unwrap();
}

static ENV_LOCK: Mutex<()> = Mutex::new(());
const KEY_VAR: &str = "PDFUKEI_TEST_P11_E2E_KEY";
const BASE_VAR: &str = "PDFUKEI_AI_BASE_URL";
const MODEL_VAR: &str = "PDFUKEI_AI_MODEL";

#[test]
fn e2e_openai_compat_success_logs_masked_record_and_shows_indicator() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scan001.pdf");
    write_text_pdf(&input, &["Seikyu-sho", "2026-12-09"]);
    let log_path = dir.path().join("ai-comm.jsonl");
    // Pre-seed an 8-day-old record plus an unrelated line; single-file mode
    // must compact the stale record on write.
    std::fs::write(
        &log_path,
        "{\"timestamp\": \"2026-11-01T00:00:00Z\", \"stale\": true}\n",
    )
    .unwrap();

    let (base_url, seen, handle) = serve_canned(
        1,
        200,
        suggestion_payload("2026-12-09_Seikyu-sho", "会計・経理", "要約文"),
    );
    unsafe {
        std::env::set_var(KEY_VAR, "sk-e2e-secret");
        std::env::remove_var(BASE_VAR);
        std::env::remove_var(MODEL_VAR);
    }

    let out = Command::new(pdfukei_bin())
        .env(KEY_VAR, "sk-e2e-secret")
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "openai-compat",
            "--ai-base-url",
            &base_url,
            "--ai-model",
            "e2e-model",
            "--ai-api-key-env",
            KEY_VAR,
            "--ai-comm-log",
            log_path.to_str().unwrap(),
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    handle.join().unwrap();
    unsafe {
        std::env::remove_var(KEY_VAR);
    }
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        stderr.contains(&format!(
            "[AI] Communicating with {base_url} (model=e2e-model)..."
        )),
        "stderr must show the live indicator, got: {stderr}"
    );
    assert!(
        stderr.contains("[AI] Finished (200,"),
        "stderr must show completion with status, got: {stderr}"
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let meta = json.get("metadata").expect("metadata object");
    assert_eq!(meta["provider_used"], "openai-compat");
    assert_eq!(meta["suggested_filename"], "2026-12-09_Seikyu-sho");
    assert_eq!(meta["category"], "会計・経理");
    assert_eq!(meta.get("fallback_reason"), Some(&serde_json::Value::Null));

    let recorded = seen.lock().unwrap();
    assert_eq!(recorded.len(), 1, "exactly one HTTP request");
    assert!(
        recorded[0].0.starts_with("POST /") && recorded[0].0.contains("/chat/completions"),
        "got: {}",
        recorded[0].0
    );
    let auth = recorded[0]
        .1
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    assert_eq!(auth, "Bearer sk-e2e-secret");

    let log = std::fs::read_to_string(&log_path).unwrap();
    assert!(!log.contains("sk-e2e-secret"), "API key must be masked");
    assert!(log.contains("Bearer [REDACTED]"), "masked auth header");
    assert!(log.contains("\"response_status\":200"));
    assert!(log.contains("\"model\":\"e2e-model\""));
    assert!(log.contains("scan001.pdf"));
    assert!(
        !log.contains("\"stale\": true"),
        "8-day-old record compacted"
    );
}

#[test]
fn e2e_openai_compat_indicator_shown_even_when_quiet() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("q.pdf");
    write_text_pdf(&input, &["hello"]);
    let log_path = dir.path().join("q.jsonl");
    let (base_url, _seen, handle) =
        serve_canned(1, 200, suggestion_payload("hello", "その他", "summary"));

    let out = Command::new(pdfukei_bin())
        .env(KEY_VAR, "sk-e2e-secret")
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "openai-compat",
            "--ai-base-url",
            &base_url,
            "--ai-model",
            "m",
            "--ai-api-key-env",
            KEY_VAR,
            "--ai-comm-log",
            log_path.to_str().unwrap(),
            "--quiet",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    handle.join().unwrap();
    assert!(out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        stderr.contains("[AI] Communicating with"),
        "indicator must bypass --quiet, got: {stderr}"
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(json.get("metadata").is_some(), "stdout stays pure JSON");
}

#[test]
fn e2e_auto_never_touches_the_network() {
    if std::env::var("PDFUKEI_TEST_REAL_APPLE").as_deref() != Ok("1") {
        eprintln!("skipping real Apple Intelligence E2E; set PDFUKEI_TEST_REAL_APPLE=1");
        return;
    }
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("a.pdf");
    write_text_pdf(&input, &["hello 2026-12-09"]);
    unsafe {
        // Point at a port where nothing listens: any attempted connection
        // would fail, so success proves zero requests.
        std::env::set_var(BASE_VAR, "http://127.0.0.1:1");
        std::env::set_var(MODEL_VAR, "m");
        std::env::set_var(KEY_VAR, "sk-unused");
    }
    let out = Command::new(pdfukei_bin())
        .args([
            "--suggest-metadata",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    unsafe {
        std::env::remove_var(BASE_VAR);
        std::env::remove_var(MODEL_VAR);
        std::env::remove_var(KEY_VAR);
    }
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // Apple Intelligence is genuinely available on some machines (including
    // this one) — either on-device backend is fine. What matters: success
    // against an unreachable URL proves zero HTTP attempts.
    let provider = json["metadata"]["provider_used"].as_str().unwrap();
    assert!(
        provider == "heuristic" || provider == "apple",
        "unexpected provider: {provider}"
    );
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("[AI] Communicating with"),
        "auto must not show network indicators"
    );
}

#[test]
fn e2e_openai_compat_rejects_bad_config() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("b.pdf");
    write_text_pdf(&input, &["hello"]);
    // Unknown scheme.
    let out = Command::new(pdfukei_bin())
        .env(KEY_VAR, "sk-x")
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "openai-compat",
            "--ai-base-url",
            "unix:///tmp/sock",
            "--ai-model",
            "m",
            "--ai-api-key-env",
            KEY_VAR,
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("http:// or https://"),
        "got: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Missing key.
    unsafe {
        std::env::remove_var("PDFUKEI_TEST_P11_MISSING_KEY");
    }
    let out = Command::new(pdfukei_bin())
        .env_remove("PDFUKEI_TEST_P11_MISSING_KEY")
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "openai-compat",
            "--ai-base-url",
            "http://127.0.0.1:9",
            "--ai-model",
            "m",
            "--ai-api-key-env",
            "PDFUKEI_TEST_P11_MISSING_KEY",
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("PDFUKEI_TEST_P11_MISSING_KEY"),
        "error must name the key variable, got: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn e2e_ai_heuristic_refinement_runs_by_default_and_can_be_disabled() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("exam.pdf");
    // UTF-16BE BOM text so extract_document_text reads Japanese directly without OCR.
    let mut utf16 = vec![0xFE, 0xFF];
    for u in "国語試問解答用紙\n平成三十一年度".encode_utf16() {
        utf16.extend_from_slice(&u.to_be_bytes());
    }
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new(
            "Tj",
            vec![Object::String(utf16, lopdf::StringFormat::Hexadecimal)],
        ),
        Operation::new("ET", vec![]),
    ];
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
        "Contents" => content_id,
        "Resources" => dictionary! {},
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    std::fs::write(&input, buf).unwrap();

    let log_path = dir.path().join("comm.jsonl");
    let (base_url, _, handle) = serve_canned(
        2,
        200,
        suggestion_payload(
            "平成三十一年_国語試問解答用紙",
            "試験・評価",
            "平成三十一年の国語試験の解答用紙です。",
        ),
    );
    unsafe {
        std::env::set_var(KEY_VAR, "sk-e2e-secret");
        std::env::remove_var(BASE_VAR);
        std::env::remove_var(MODEL_VAR);
    }

    // Default: heuristic refinement converts 平成三十一年 -> 平成31年度 (matching cover 年度) and summary era.
    let out_default = Command::new(pdfukei_bin())
        .env(KEY_VAR, "sk-e2e-secret")
        .args([
            "--suggest-metadata",
            "--ai-provider",
            "openai-compat",
            "--ai-base-url",
            &base_url,
            "--ai-model",
            "e2e-model",
            "--ai-api-key-env",
            KEY_VAR,
            "--ai-comm-log",
            log_path.to_str().unwrap(),
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei default");
    assert!(
        out_default.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_default.stderr)
    );
    let json_default: serde_json::Value = serde_json::from_slice(&out_default.stdout).unwrap();
    assert_eq!(
        json_default["metadata"]["suggested_filename"],
        "平成31年度_国語試問解答用紙"
    );
    assert_eq!(
        json_default["metadata"]["summary"],
        "平成31年の国語試験の解答用紙です。"
    );

    // Opt-out via --no-ai-heuristic: preserves raw model output untouched.
    let out_raw = Command::new(pdfukei_bin())
        .env(KEY_VAR, "sk-e2e-secret")
        .args([
            "--suggest-metadata",
            "--no-ai-heuristic",
            "--ai-provider",
            "openai-compat",
            "--ai-base-url",
            &base_url,
            "--ai-model",
            "e2e-model",
            "--ai-api-key-env",
            KEY_VAR,
            "--ai-comm-log",
            log_path.to_str().unwrap(),
            "--dry-run",
            "--format",
            "json",
            input.to_str().unwrap(),
        ])
        .output()
        .expect("run pdfukei --no-ai-heuristic");
    handle.join().unwrap();
    unsafe {
        std::env::remove_var(KEY_VAR);
    }
    assert!(
        out_raw.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_raw.stderr)
    );
    let json_raw: serde_json::Value = serde_json::from_slice(&out_raw.stdout).unwrap();
    assert_eq!(
        json_raw["metadata"]["suggested_filename"],
        "平成三十一年_国語試問解答用紙"
    );
    assert_eq!(
        json_raw["metadata"]["summary"],
        "平成三十一年の国語試験の解答用紙です。"
    );
}
