//! Rule-based metadata engine: headings, dates, categories, summaries.
//!
//! Pure functions with zero I/O and zero network access, used directly for
//! `--ai-provider heuristic` and as the `auto` fallback. All Japanese
//! handling is dependency-free.

use super::{MetadataAdvisor, MetadataSuggestion};
use crate::Result;

/// Maximum sampled context length (chars) fed to any provider.
pub const MAX_CONTEXT_CHARS: usize = 4000;
/// Maximum suggested filename length (chars, pre-extension).
pub const MAX_FILENAME_CHARS: usize = 100;
/// Maximum summary length (chars).
pub const MAX_SUMMARY_CHARS: usize = 200;

/// Backend id for [`HeuristicAdvisor`].
pub const PROVIDER_NAME: &str = "heuristic";

/// Category vocabulary shared with the Apple Intelligence prompt.
pub const CATEGORIES: [&str; 7] = [
    "請求書",
    "領収書",
    "契約書",
    "教材",
    "書籍",
    "論文",
    "その他",
];

/// Infallible rule-based advisor (always returns `Ok`).
pub struct HeuristicAdvisor;

impl MetadataAdvisor for HeuristicAdvisor {
    fn provider_name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn suggest(&self, context: &str) -> Result<MetadataSuggestion> {
        Ok(suggest_for_text(context))
    }
}

/// Propose metadata for `context` with pure rules.
pub fn suggest_for_text(context: &str) -> MetadataSuggestion {
    if context.trim().is_empty() {
        return MetadataSuggestion {
            suggested_filename: "untitled".to_string(),
            category: "その他".to_string(),
            summary: String::new(),
            provider_used: PROVIDER_NAME.to_string(),
            fallback_reason: None,
        };
    }
    let category = classify_category(context).to_string();
    let date = extract_date(context);
    let heading = extract_heading(context);
    let filename = compose_filename(date.as_deref(), heading.as_deref(), &category);
    MetadataSuggestion {
        suggested_filename: sanitize_filename(&filename),
        category,
        summary: make_summary(context),
        provider_used: PROVIDER_NAME.to_string(),
        fallback_reason: None,
    }
}

/// Join per-page texts, prioritizing signal lines (dates, amounts, headings),
/// then truncate to [`MAX_CONTEXT_CHARS`] on a char boundary.
pub fn sample_context(page_texts: &[&str]) -> String {
    let mut signal = Vec::new();
    let mut rest = Vec::new();
    for page in page_texts {
        for line in page.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if is_signal_line(line) {
                signal.push(line);
            } else {
                rest.push(line);
            }
        }
    }
    let mut out = String::new();
    for line in signal.into_iter().chain(rest) {
        if out.chars().count() + line.chars().count() + 1 > MAX_CONTEXT_CHARS {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

fn is_signal_line(line: &str) -> bool {
    let chars = line.chars().count();
    if chars == 0 || chars > 120 {
        return false;
    }
    contains_date(line)
        || line.contains("合計")
        || line.contains("金額")
        || line.contains("請求")
        || line.contains("領収")
        || line.contains("契約")
        || line.contains("御中")
        || line.contains("様宛")
}

/// Normalize full-width ASCII digits to ASCII.
fn normalize_digits(text: &str) -> String {
    text.chars()
        .map(|c| {
            if ('\u{FF10}'..='\u{FF19}').contains(&c) {
                (c as u32 - 0xFF10 + u32::from(b'0')) as u8 as char
            } else {
                c
            }
        })
        .collect()
}

/// Extract the first date as `YYYY-MM-DD`, supporting `Y年M月D日`,
/// `YYYY/MM/DD`, `YYYY-MM-DD`, and Japanese eras (令和/平成/昭和, incl.
/// full-width digits and 元年).
pub fn extract_date(text: &str) -> Option<String> {
    let normalized = normalize_digits(text);
    // Char-indexed scan with byte offsets for safe string slicing.
    let idx: Vec<(usize, char)> = normalized.char_indices().collect();
    let n = idx.len();
    let mut k = 0;
    while k < n {
        let tail = &normalized[idx[k].0..];
        // Japanese era: 令和/平成/昭和 + year + 年.
        for (era, base) in [("令和", 2018i32), ("平成", 1988), ("昭和", 1925)] {
            if let Some(rest) = tail.strip_prefix(era)
                && let Some((year, year_len)) = parse_era_year(rest, base)
                && let Some((month, day)) = parse_month_day(&rest[year_len..])
            {
                return Some(format!("{year:04}-{month:02}-{day:02}"));
            }
        }
        // Western year: 4 ASCII digits not preceded by another digit.
        if k + 4 <= n
            && idx[k..k + 4].iter().all(|(_, c)| c.is_ascii_digit())
            && (k == 0 || !idx[k - 1].1.is_ascii_digit())
            && let Ok(year) = tail[..4].parse::<i32>()
            && (1900..=2100).contains(&year)
            && let Some((month, day)) = parse_month_day(&tail[4..])
        {
            return Some(format!("{year:04}-{month:02}-{day:02}"));
        }
        k += 1;
    }
    None
}

fn parse_era_year(rest: &str, base: i32) -> Option<(i32, usize)> {
    if let Some(after) = rest.strip_prefix("元年") {
        let _ = after;
        return Some((base + 1, "元年".len()));
    }
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || !rest[digits.len()..].starts_with('年') {
        return None;
    }
    let year: i32 = digits.parse().ok()?;
    Some((base + year, digits.len() + "年".len()))
}

/// Parse `M月D日` (with or without a leading `年`), or `/M/D` / `-M-D`
/// following a western year.
fn parse_month_day(after: &str) -> Option<(u32, u32)> {
    let body = after.strip_prefix('年').unwrap_or(after);
    if let Some((month, day)) = parse_kanji_md(body) {
        return Some((month, day));
    }
    let sep = body.chars().next()?;
    if !matches!(sep, '/' | '-') {
        return None;
    }
    let month_part = &body[sep.len_utf8()..];
    let month: String = month_part
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if month.is_empty() {
        return None;
    }
    let day_part = month_part[month.len()..].strip_prefix(sep)?;
    let day: String = day_part
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if day.is_empty() {
        return None;
    }
    let (m, d): (u32, u32) = (month.parse().ok()?, day.parse().ok()?);
    if (1..=12).contains(&m) && (1..=31).contains(&d) {
        return Some((m, d));
    }
    None
}

fn parse_kanji_md(body: &str) -> Option<(u32, u32)> {
    let month: String = body.chars().take_while(|c| c.is_ascii_digit()).collect();
    let day_body = body[month.len()..].strip_prefix('月')?;
    let day: String = day_body
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if month.is_empty() || day.is_empty() {
        return None;
    }
    day_body[day.len()..].strip_prefix('日')?;
    let (m, d): (u32, u32) = (month.parse().ok()?, day.parse().ok()?);
    if (1..=12).contains(&m) && (1..=31).contains(&d) {
        return Some((m, d));
    }
    None
}

fn contains_date(text: &str) -> bool {
    extract_date(text).is_some()
}

/// Classify into the shared category vocabulary by keyword priority.
pub fn classify_category(text: &str) -> &'static str {
    if text.contains("請求書") || text.contains("御請求") || text.contains("ご請求") {
        return "請求書";
    }
    if text.contains("領収書") || text.contains("領収証") || text.contains("領収") {
        return "領収書";
    }
    if text.contains("契約書") || text.contains("約款") {
        return "契約書";
    }
    if text.contains("答案")
        || text.contains("試験")
        || text.contains("模試")
        || text.contains("問題集")
        || text.contains("教材")
        || text.contains("教科書")
    {
        return "教材";
    }
    if text.contains("論文") || text.contains("学会") || text.contains("ジャーナル") {
        return "論文";
    }
    if text.contains("書籍") || text.contains("単行本") {
        return "書籍";
    }
    "その他"
}

/// First short non-date line (2–60 chars) as the heading candidate.
pub fn extract_heading(context: &str) -> Option<String> {
    for line in context.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let len = line.chars().count();
        if (2..=60).contains(&len) && !is_date_only_line(line) {
            return Some(line.to_string());
        }
    }
    // Fallback: first 30 chars of whitespace-collapsed text.
    let collapsed: String = context.split_whitespace().collect::<Vec<_>>().join(" ");
    let fallback: String = collapsed.chars().take(30).collect();
    if fallback.chars().count() >= 2 {
        return Some(fallback);
    }
    None
}

fn is_date_only_line(line: &str) -> bool {
    let stripped: String = line
        .chars()
        .filter(|c| !matches!(c, '0'..='9' | '／' | '/' | '-' | '年' | '月' | '日' | ' ' | '\u{FF10}'..='\u{FF19}'))
        .collect();
    stripped.is_empty() || stripped == "令和" || stripped == "平成" || stripped == "昭和"
}

fn compose_filename(date: Option<&str>, heading: Option<&str>, category: &str) -> String {
    let stem = match heading {
        Some(h) if !h.is_empty() => {
            // Prefer a category keyword when the heading lacks one.
            if CATEGORIES.iter().any(|c| h.contains(c)) {
                h.to_string()
            } else if category != "その他" {
                format!("{category}_{h}")
            } else {
                h.to_string()
            }
        }
        _ => category.to_string(),
    };
    match date {
        Some(d) => format!("{d}_{stem}"),
        None => stem,
    }
}

/// First sentence-ish fragment (split at 。！？ or newline), max 200 chars.
pub fn make_summary(context: &str) -> String {
    for fragment in context
        .split_inclusive(['。', '！', '？', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let cleaned = fragment.trim_end_matches(['。', '！', '？']).trim();
        if cleaned.chars().count() >= 4 {
            return truncate_chars(cleaned, MAX_SUMMARY_CHARS);
        }
    }
    truncate_chars(
        context
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
        MAX_SUMMARY_CHARS,
    )
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect()
}

/// Windows-reserved base names (case-insensitive, extensionless here).
fn is_reserved_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str()) {
        return true;
    }
    if upper.len() == 4 {
        let (head, tail) = upper.split_at(3);
        if (head == "COM" || head == "LPT") && tail.chars().all(|c| ('1'..='9').contains(&c)) {
            return true;
        }
    }
    false
}

/// Make `name` a safe single path component: strip separators, control
/// characters, and trailing dots/spaces; guard reserved names and emptiness;
/// truncate to [`MAX_FILENAME_CHARS`].
pub fn sanitize_filename(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    // Trim trailing dots/spaces first (Windows-unfriendly), so purely
    // decorative runs never reach the traversal guard below.
    while out.ends_with(['.', ' ']) {
        out.pop();
    }
    // Collapse `..` to guard path traversal (`..` -> `__`).
    while out.contains("..") {
        out = out.replace("..", "__");
    }
    let out = out.trim().to_string();
    if out.is_empty() || is_reserved_name(&out) {
        return "untitled".to_string();
    }
    truncate_chars(&out, MAX_FILENAME_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_western_and_era_dates() {
        assert_eq!(
            extract_date("発行日 2026年12月9日"),
            Some("2026-12-09".to_string())
        );
        assert_eq!(
            extract_date("date 2026/1/5 ok"),
            Some("2026-01-05".to_string())
        );
        assert_eq!(
            extract_date("2026-11-02 締切"),
            Some("2026-11-02".to_string())
        );
        assert_eq!(
            extract_date("令和8年3月4日"),
            Some("2026-03-04".to_string())
        );
        assert_eq!(
            extract_date("令和元年5月1日"),
            Some("2019-05-01".to_string())
        );
        assert_eq!(
            extract_date("２０２６年１２月９日"),
            Some("2026-12-09".to_string())
        );
        assert_eq!(
            extract_date("平成31年4月30日"),
            Some("2019-04-30".to_string())
        );
        assert_eq!(extract_date("日付なし文書"), None);
        assert_eq!(extract_date("13月99日"), None);
    }

    #[test]
    fn classifies_by_keyword_priority() {
        assert_eq!(classify_category("ご請求書 在中"), "請求書");
        assert_eq!(classify_category("領収証"), "領収書");
        assert_eq!(classify_category("売買契約書"), "契約書");
        assert_eq!(classify_category("期末試験 答案"), "教材");
        assert_eq!(classify_category("学会論文"), "論文");
        assert_eq!(classify_category("単行本"), "書籍");
        assert_eq!(classify_category("散歩メモ"), "その他");
    }

    #[test]
    fn sanitizes_dangerous_names() {
        assert_eq!(
            sanitize_filename("2026/12/09 請求書: 東京"),
            "2026_12_09 請求書_ 東京"
        );
        assert_eq!(sanitize_filename("../../etc"), "______etc");
        assert_eq!(sanitize_filename("報告書...   "), "報告書");
        assert_eq!(sanitize_filename("CON"), "untitled");
        assert_eq!(sanitize_filename("nul"), "untitled");
        assert_eq!(sanitize_filename(""), "untitled");
        assert_eq!(sanitize_filename("a\u{0}b"), "a_b");
        assert_eq!(sanitize_filename(&"あ".repeat(200)).chars().count(), 100);
    }

    #[test]
    fn samples_signal_lines_first_within_budget() {
        let pages = [
            "これは本文の長い行です。あいうえおかきくけこさしすせそたちつてと。",
            "請求書\n2026年12月9日\n合計金額 10000円",
        ];
        let ctx = sample_context(&pages);
        assert!(ctx.chars().count() <= MAX_CONTEXT_CHARS);
        let first: String = ctx.lines().next().unwrap().to_string();
        assert!(
            first.contains("請求書") || first.contains("2026年"),
            "signal first: {first}"
        );
    }

    #[test]
    fn end_to_end_invoice_suggestion() {
        let text = "請求書\n株式会社テスト御中\n2026年12月9日\n合計金額 55000円\n以上よろしくお願いします。";
        let s = suggest_for_text(text);
        assert_eq!(s.category, "請求書");
        assert!(
            s.suggested_filename.starts_with("2026-12-09_"),
            "got {}",
            s.suggested_filename
        );
        assert!(
            s.suggested_filename.contains("請求書"),
            "got {}",
            s.suggested_filename
        );
        assert!(!s.summary.is_empty());
        assert_eq!(s.provider_used, "heuristic");
    }
}
