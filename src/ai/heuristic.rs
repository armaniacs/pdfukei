//! Rule-based metadata engine: headings, dates, categories, summaries.
//!
//! Pure functions with zero I/O and zero network access, used directly for
//! `--ai-provider heuristic` and as the `auto` fallback. All Japanese
//! handling is dependency-free.

use super::{MetadataAdvisor, MetadataSuggestion};
use crate::Result;

/// Maximum sampled context length (chars) fed to heuristic and OpenAI-compat providers.
pub const MAX_CONTEXT_CHARS: usize = 1500;
/// Maximum distilled context length (chars) fed to on-device Apple Intelligence.
pub const APPLE_MAX_CONTEXT_CHARS: usize = 900;
/// Maximum suggested filename length (chars, pre-extension).
pub const MAX_FILENAME_CHARS: usize = 100;
/// Maximum summary length (chars).
pub const MAX_SUMMARY_CHARS: usize = 200;

/// Backend id for [`HeuristicAdvisor`].
pub const PROVIDER_NAME: &str = "heuristic";

/// Fallback category when no specific category matches.
pub const DEFAULT_CATEGORY: &str = "その他・一時保管";

/// Category definition shared across all providers (Apple Intelligence, OpenAI-compat, Heuristic).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategorySpec {
    pub name: &'static str,
    pub description: &'static str,
}

/// Shared 12-category taxonomy with short Japanese descriptions for LLM prompts.
pub const CATEGORY_SPECS: [CategorySpec; 12] = [
    CategorySpec {
        name: "試験・評価",
        description: "入試・過去問・模試・定期テスト・解答用紙・採点結果",
    },
    CategorySpec {
        name: "教材・学習資料",
        description: "問題集・テキスト・プリント・講義資料・ノート",
    },
    CategorySpec {
        name: "契約・法務",
        description: "契約書・規約・同意書・覚書",
    },
    CategorySpec {
        name: "会計・経理",
        description: "請求書・領収書・納品書・見積書・経費精算",
    },
    CategorySpec {
        name: "公的・行政・手続き",
        description: "通知書・証明書・申請書・確定申告・保険・年金",
    },
    CategorySpec {
        name: "業務・企画・会議",
        description: "議事録・提案書・企画書・報告書・プレゼンスライド",
    },
    CategorySpec {
        name: "マニュアル・仕様書・手順書",
        description: "業務マニュアル・製品説明書・仕様書・手順書",
    },
    CategorySpec {
        name: "論文・調査レポート",
        description: "学術論文・紀要・白書・調査データ",
    },
    CategorySpec {
        name: "一般書籍",
        description: "小説・ビジネス書・エッセイ・新書・図鑑（技術書・漫画以外）",
    },
    CategorySpec {
        name: "技術書",
        description: "プログラミング・インフラ・設計・数学/統計・専門書",
    },
    CategorySpec {
        name: "漫画・コミック",
        description: "単行本・雑誌・同人・イラスト集",
    },
    CategorySpec {
        name: "その他・一時保管",
        description: "チケット・パンフレット・DM・仕分け待ち",
    },
];

/// Category vocabulary shared with Apple Intelligence and OpenAI-compatible prompts.
pub const CATEGORIES: [&str; 12] = [
    "試験・評価",
    "教材・学習資料",
    "契約・法務",
    "会計・経理",
    "公的・行政・手続き",
    "業務・企画・会議",
    "マニュアル・仕様書・手順書",
    "論文・調査レポート",
    "一般書籍",
    "技術書",
    "漫画・コミック",
    "その他・一時保管",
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
            category: DEFAULT_CATEGORY.to_string(),
            summary: String::new(),
            provider_used: PROVIDER_NAME.to_string(),
            fallback_reason: None,
        };
    }
    let sections = parse_page_sections(context);
    let category = classify_category(context).to_string();
    let period = extract_document_period(&sections);
    let cover_parts = extract_cover_parts(&sections, period.as_deref());
    let filename = compose_filename(period.as_deref(), &cover_parts, &category);
    let summary = synthesize_summary(context, period.as_deref(), &cover_parts, &category);
    MetadataSuggestion {
        suggested_filename: sanitize_filename(&filename),
        category,
        summary,
        provider_used: PROVIDER_NAME.to_string(),
        fallback_reason: None,
    }
}

/// Join per-page texts preserving page structure with `[ページ i/N]` headers.
///
/// For documents with more than 5 pages, samples the opening pages (1..=3, ~65%
/// of budget) and the closing pages (N-1..=N, remaining budget) so cover pages,
/// answer-sheet headers, and book colophons are preserved within [`MAX_CONTEXT_CHARS`].
pub fn sample_context(page_texts: &[&str]) -> String {
    sample_context_with_limit(page_texts, MAX_CONTEXT_CHARS)
}

/// 0-based page indices sampled by metadata context builders for a
/// `total`-page document: all pages when `total <= 5`, otherwise the
/// opening 3 pages and closing 2 pages (`0, 1, 2, total - 2, total - 1`).
pub fn sampled_page_indices(total: usize) -> Vec<usize> {
    if total <= 5 {
        (0..total).collect()
    } else {
        vec![0, 1, 2, total - 2, total - 1]
    }
}

fn sample_context_with_limit(page_texts: &[&str], max_chars: usize) -> String {
    let total = page_texts.len();
    if total == 0 || max_chars == 0 {
        return String::new();
    }

    let sampled = sampled_page_indices(total);
    let (front_indices, tail_indices): (&[usize], &[usize]) = if total <= 5 {
        (&sampled, &[])
    } else {
        sampled.split_at(3)
    };

    if tail_indices.is_empty() {
        return format_page_zone(page_texts, front_indices, total, max_chars);
    }

    // Reserve ~35% for the closing pages; if the opening zone uses less than its
    // 65% share, pass the leftover budget to the closing zone.
    let front_budget = (max_chars * 65) / 100;
    let front = format_page_zone(page_texts, front_indices, total, front_budget);
    let front_chars = front.chars().count();
    let separator_cost = usize::from(!front.is_empty());
    let tail_budget = max_chars.saturating_sub(front_chars + separator_cost);
    let tail = format_page_zone(page_texts, tail_indices, total, tail_budget);

    match (front.is_empty(), tail.is_empty()) {
        (true, true) => String::new(),
        (false, true) => front,
        (true, false) => tail,
        (false, false) => format!("{front}\n{tail}"),
    }
}

/// Build a distilled, noise-filtered context for on-device Apple Intelligence
/// directly from per-page texts, keeping opening and closing sections within
/// [`APPLE_MAX_CONTEXT_CHARS`] along line boundaries.
pub fn sample_apple_context(page_texts: &[&str]) -> String {
    let total = page_texts.len();
    if total == 0 {
        return String::new();
    }
    let blocks: Vec<(Option<String>, Vec<&str>)> = sampled_page_indices(total)
        .into_iter()
        .filter_map(|idx| {
            let page = page_texts.get(idx)?;
            let lines: Vec<&str> = page
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            if lines.is_empty() {
                None
            } else {
                Some((Some(format!("[ページ {}/{total}]", idx + 1)), lines))
            }
        })
        .collect();
    format_distilled_blocks(&blocks, APPLE_MAX_CONTEXT_CHARS)
}

/// Distill an already-sampled (possibly `[ページ i/N]`-marked) context string
/// for on-device Apple Intelligence by dropping low-signal noise lines first,
/// preserving opening/closing sections (65:35) and breaking only on line
/// boundaries unless a single block's first line exceeds its budget.
pub fn distill_apple_context(context: &str, max_chars: usize) -> String {
    let trimmed = context.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return String::new();
    }
    let mut blocks: Vec<(Option<String>, Vec<&str>)> = Vec::new();
    let mut current_header: Option<String> = None;
    let mut current_lines: Vec<&str> = Vec::new();
    let mut saw_marker = false;

    for raw in trimmed.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if is_page_marker(line) {
            if !current_lines.is_empty() {
                blocks.push((current_header.take(), current_lines));
                current_lines = Vec::new();
            }
            current_header = Some(line.to_string());
            saw_marker = true;
            continue;
        }
        current_lines.push(line);
    }
    if !current_lines.is_empty() {
        blocks.push((
            if saw_marker { current_header } else { None },
            current_lines,
        ));
    }
    if blocks.is_empty() {
        return String::new();
    }
    format_distilled_blocks(&blocks, max_chars)
}

fn filter_noise_or_keep_raw<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let kept: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !is_noise_line(l))
        .collect();
    if kept.is_empty() {
        lines.to_vec()
    } else {
        kept
    }
}

fn format_distilled_blocks(blocks: &[(Option<String>, Vec<&str>)], max_chars: usize) -> String {
    if blocks.is_empty() || max_chars == 0 {
        return String::new();
    }
    let distilled: Vec<(Option<&str>, Vec<&str>)> = blocks
        .iter()
        .map(|(header, lines)| (header.as_deref(), filter_noise_or_keep_raw(lines)))
        .filter(|(_, lines)| !lines.is_empty())
        .collect();
    if distilled.is_empty() {
        return String::new();
    }
    let n = distilled.len();
    let (front_indices, tail_indices): (Vec<usize>, Vec<usize>) = if n > 5 {
        (vec![0, 1, 2], vec![n - 2, n - 1])
    } else if n >= 4 {
        ((0..n - 2).collect(), vec![n - 2, n - 1])
    } else {
        ((0..n).collect(), Vec::new())
    };
    if tail_indices.is_empty() {
        return format_distilled_zone(&distilled, &front_indices, max_chars);
    }
    let front_budget = (max_chars * 65) / 100;
    let front = format_distilled_zone(&distilled, &front_indices, front_budget);
    let front_chars = front.chars().count();
    let sep_cost = usize::from(!front.is_empty());
    let tail_budget = max_chars.saturating_sub(front_chars + sep_cost);
    let tail = format_distilled_zone(&distilled, &tail_indices, tail_budget);

    match (front.is_empty(), tail.is_empty()) {
        (true, true) => String::new(),
        (false, true) => front,
        (true, false) => tail,
        (false, false) => format!("{front}\n{tail}"),
    }
}

fn format_distilled_zone(
    blocks: &[(Option<&str>, Vec<&str>)],
    indices: &[usize],
    zone_budget: usize,
) -> String {
    if indices.is_empty() || zone_budget == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0usize;

    for (pos, &idx) in indices.iter().enumerate() {
        let Some((header, lines)) = blocks.get(idx) else {
            continue;
        };
        if lines.is_empty() {
            continue;
        }
        let remaining_blocks = indices.len() - pos;
        let remaining_budget = zone_budget.saturating_sub(used);
        if remaining_budget == 0 {
            break;
        }
        let sep = usize::from(!out.is_empty());
        let avail_for_block = remaining_budget.saturating_sub(sep);
        if avail_for_block == 0 {
            break;
        }
        let page_cap = (avail_for_block / remaining_blocks).max(1);
        let mut block_buf = String::new();
        let mut block_used = 0usize;
        if let Some(h) = header {
            let h_chars = h.chars().count();
            if h_chars + 2 > avail_for_block {
                break;
            }
            block_buf.push_str(h);
            block_used = h_chars;
        }

        let mut added_content = false;
        for line in lines {
            let line_chars = line.chars().count();
            let line_sep = usize::from(!block_buf.is_empty());
            if block_used + line_sep + line_chars <= page_cap {
                if line_sep > 0 {
                    block_buf.push('\n');
                }
                block_buf.push_str(line);
                block_used += line_sep + line_chars;
                added_content = true;
            } else {
                // Only truncate when the block has no content lines yet; otherwise stop cleanly on a line boundary.
                if !added_content {
                    let room = page_cap.saturating_sub(block_used + line_sep);
                    let fallback_room = if room >= 2 {
                        room
                    } else {
                        avail_for_block.saturating_sub(block_used + line_sep)
                    };
                    if fallback_room >= 2 {
                        if line_sep > 0 {
                            block_buf.push('\n');
                        }
                        let clipped: String = line.chars().take(fallback_room).collect();
                        block_used += line_sep + clipped.chars().count();
                        block_buf.push_str(&clipped);
                        added_content = true;
                    }
                }
                break;
            }
        }

        if !added_content {
            continue;
        }
        if sep > 0 {
            out.push('\n');
        }
        out.push_str(&block_buf);
        used += sep + block_used;
    }

    out
}

fn format_page_zone(
    page_texts: &[&str],
    indices: &[usize],
    total: usize,
    zone_budget: usize,
) -> String {
    let non_empty: Vec<(usize, Vec<&str>)> = indices
        .iter()
        .filter_map(|&idx| {
            let lines: Vec<&str> = page_texts
                .get(idx)?
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            if lines.is_empty() {
                None
            } else {
                Some((idx, lines))
            }
        })
        .collect();

    if non_empty.is_empty() || zone_budget == 0 {
        return String::new();
    }

    let mut out = String::new();
    let mut used = 0usize;

    for (pos, (idx, lines)) in non_empty.iter().enumerate() {
        let remaining_pages = non_empty.len() - pos;
        let remaining_budget = zone_budget.saturating_sub(used);
        if remaining_budget == 0 {
            break;
        }
        // Fair share per remaining page so an early verbose page cannot starve
        // a cover or final-page colophon/answer-sheet header.
        let page_cap = (remaining_budget / remaining_pages).max(1);
        let header = format!("[ページ {}/{total}]", idx + 1);
        let sep = usize::from(!out.is_empty());
        let header_chars = header.chars().count();
        if sep + header_chars + 2 > remaining_budget {
            break;
        }
        let mut page_buf = String::new();
        page_buf.push_str(&header);
        let mut page_used = header_chars;

        for line in lines {
            let line_chars = line.chars().count();
            if page_used + 1 + line_chars <= page_cap {
                page_buf.push('\n');
                page_buf.push_str(line);
                page_used += 1 + line_chars;
            } else {
                let avail = page_cap.saturating_sub(page_used + 1);
                if avail >= 16 {
                    page_buf.push('\n');
                    let clipped: String = line.chars().take(avail).collect();
                    page_used += 1 + clipped.chars().count();
                    page_buf.push_str(&clipped);
                }
                break;
            }
        }

        if page_used == header_chars {
            // Header alone without any content isn't useful; still allow at least
            // the first line truncated to remaining_budget if feasible.
            if let Some(first) = lines.first() {
                let avail = remaining_budget.saturating_sub(sep + header_chars + 1);
                if avail >= 2 {
                    page_buf.push('\n');
                    let clipped: String = first.chars().take(avail).collect();
                    page_used += 1 + clipped.chars().count();
                    page_buf.push_str(&clipped);
                } else {
                    break;
                }
            }
        }

        if sep > 0 {
            out.push('\n');
        }
        out.push_str(&page_buf);
        used += sep + page_used;
    }

    out
}

/// One page block parsed from `[ページ i/N]`-marked or plain text.
struct PageSection<'a> {
    lines: Vec<&'a str>,
}

fn is_page_marker(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("[ページ ") && trimmed.ends_with(']')
}

fn parse_page_sections(context: &str) -> Vec<PageSection<'_>> {
    let mut sections: Vec<PageSection<'_>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for raw in context.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if is_page_marker(line) {
            if !current.is_empty() {
                sections.push(PageSection { lines: current });
                current = Vec::new();
            }
            continue;
        }
        current.push(line);
    }
    if !current.is_empty() {
        sections.push(PageSection { lines: current });
    }
    sections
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

/// Japanese era names with the western year base for era year 1 (`令和元年` = 2019).
const JAPANESE_ERAS: [(&str, i32); 3] = [("令和", 2018), ("平成", 1988), ("昭和", 1925)];

/// Map a single kanji digit (`〇`/`零`..`九`) to its numeric value.
///
/// Shared by [`parse_kanji_number`] and [`parse_four_kanji_year`]; the latter
/// additionally accepts the positional-year circle `○` (U+25CB).
fn kanji_digit(ch: char) -> Option<u32> {
    match ch {
        '〇' | '零' => Some(0),
        '一' => Some(1),
        '二' => Some(2),
        '三' => Some(3),
        '四' => Some(4),
        '五' => Some(5),
        '六' => Some(6),
        '七' => Some(7),
        '八' => Some(8),
        '九' => Some(9),
        _ => None,
    }
}

/// Parse a positive Japanese kanji numeral (1..=99), e.g. `五` -> 5, `三十一` -> 31, `十` -> 10.
fn parse_kanji_number(text: &str) -> Option<(u32, usize)> {
    let mut bytes_used = 0usize;
    let mut total = 0u32;
    let mut current = 0u32;
    let mut saw_any = false;
    let mut saw_ten = false;

    for ch in text.chars() {
        let digit = kanji_digit(ch);
        if let Some(d) = digit {
            saw_any = true;
            if saw_ten {
                total += d;
                bytes_used += ch.len_utf8();
                return Some((total, bytes_used));
            }
            current = current * 10 + d;
            bytes_used += ch.len_utf8();
        } else if ch == '十' && !saw_ten {
            saw_any = true;
            saw_ten = true;
            let tens = if current == 0 { 1 } else { current };
            total += tens * 10;
            current = 0;
            bytes_used += ch.len_utf8();
        } else {
            break;
        }
    }

    if !saw_any {
        return None;
    }
    let val = total + current;
    if (1..=99).contains(&val) {
        Some((val, bytes_used))
    } else {
        None
    }
}

/// 4 ASCII digits at `k` not preceded by another digit, parsed as a year in
/// 1900..=2100. Returns the year or `None`.
fn western_year_at(idx: &[(usize, char)], text: &str, k: usize) -> Option<i32> {
    let n = idx.len();
    if k + 4 <= n
        && idx[k..k + 4].iter().all(|(_, c)| c.is_ascii_digit())
        && (k == 0 || !idx[k - 1].1.is_ascii_digit())
    {
        let tail = &text[idx[k].0..];
        if let Ok(year) = tail[..4].parse::<i32>()
            && (1900..=2100).contains(&year)
        {
            return Some(year);
        }
    }
    None
}

/// Extract a fiscal/academic year label such as `2023年度`, `令和5年度`, `平成31年度`,
/// or kanji-numeral forms like `平成三十一年度` -> `平成31年度`.
pub fn extract_fiscal_year(text: &str) -> Option<String> {
    let normalized = normalize_digits(text);
    let idx: Vec<(usize, char)> = normalized.char_indices().collect();
    let n = idx.len();
    let mut k = 0;
    while k < n {
        let tail = &normalized[idx[k].0..];
        // Japanese era fiscal year: 令和/平成/昭和 + (元 | digits | kanji) + 年度.
        for (era, _) in JAPANESE_ERAS {
            if let Some(rest) = tail.strip_prefix(era) {
                if rest.starts_with("元年度") {
                    return Some(format!("{era}元年度"));
                }
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !digits.is_empty()
                    && rest[digits.len()..].starts_with("年度")
                    && let Ok(num) = digits.parse::<u32>()
                    && (1..=99).contains(&num)
                {
                    return Some(format!("{era}{num}年度"));
                }
                if let Some((num, consumed)) = parse_kanji_number(rest)
                    && rest[consumed..].starts_with("年度")
                {
                    return Some(format!("{era}{num}年度"));
                }
            }
        }
        // Western fiscal year: 4 digits + 年度.
        if let Some(year) = western_year_at(&idx, &normalized, k)
            && tail[4..].starts_with("年度")
        {
            return Some(format!("{year:04}年度"));
        }
        k += 1;
    }
    None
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
        for (era, base) in JAPANESE_ERAS {
            if let Some(rest) = tail.strip_prefix(era)
                && let Some((year, year_len)) = parse_era_year(rest, base)
                && let Some((month, day)) = parse_month_day(&rest[year_len..])
            {
                return Some(format!("{year:04}-{month:02}-{day:02}"));
            }
        }
        // Western year: 4 ASCII digits not preceded by another digit.
        if let Some(year) = western_year_at(&idx, &normalized, k)
            && let Some((month, day)) = parse_month_day(&tail[4..])
        {
            return Some(format!("{year:04}-{month:02}-{day:02}"));
        }
        k += 1;
    }
    None
}

fn parse_era_year(rest: &str, base: i32) -> Option<(i32, usize)> {
    if rest.starts_with("元年") {
        return Some((base + 1, "元年".len()));
    }
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && rest[digits.len()..].starts_with('年') {
        let year: i32 = digits.parse().ok()?;
        return Some((base + year, digits.len() + "年".len()));
    }
    if let Some((num, consumed)) = parse_kanji_number(rest)
        && rest[consumed..].starts_with('年')
    {
        return Some((base + num as i32, consumed + "年".len()));
    }
    None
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

/// Pick the best document-level date or fiscal year, prioritizing cover/header
/// lines over mid-document body prose (e.g., exam questions quoting historical dates).
fn extract_document_period(sections: &[PageSection<'_>]) -> Option<String> {
    // Pass 1: inspect short, non-prose lines per section in order (cover first).
    // Within the same section, if an early title line has a fiscal year (e.g.
    // `令和8年度 住民税決定通知書` or `2023年度 入学試験問題`), prefer it;
    // otherwise take a full date (`YYYY-MM-DD`).
    for section in sections {
        let mut section_fy: Option<(usize, String)> = None;
        let mut section_date: Option<(usize, String)> = None;
        for (line_idx, line) in section.lines.iter().enumerate() {
            if line.chars().count() > 60 || is_body_sentence(line) {
                continue;
            }
            if section_fy.is_none()
                && let Some(fy) = extract_fiscal_year(line)
            {
                section_fy = Some((line_idx, fy));
            }
            if section_date.is_none()
                && let Some(d) = extract_date(line)
            {
                section_date = Some((line_idx, d));
            }
        }
        match (section_fy, section_date) {
            (Some((fi, fy)), Some((di, d))) => {
                return Some(if fi <= di { fy } else { d });
            }
            (Some((_, fy)), None) => return Some(fy),
            (None, Some((_, d))) => return Some(d),
            (None, None) => {}
        }
    }

    // Pass 2: fallback to any line in section order.
    for section in sections {
        for line in &section.lines {
            if let Some(fy) = extract_fiscal_year(line) {
                return Some(fy);
            }
            if let Some(d) = extract_date(line) {
                return Some(d);
            }
        }
    }
    None
}

/// Keyword table for the 12-category classifier, ordered by specificity for tie-breaking.
const CATEGORY_RULES: [(&str, &[&str]); 11] = [
    (
        "試験・評価",
        &[
            "入学試験",
            "試験問題",
            "過去問",
            "解答用紙",
            "答案用紙",
            "受験番号",
            "試問",
            "模擬試験",
            "模試",
            "定期テスト",
            "期末試験",
            "中間試験",
            "学力テスト",
            "入試",
            "試験時間",
            "採点結果",
            "成績表",
            "答案",
        ],
    ),
    (
        "会計・経理",
        &[
            "請求書",
            "御請求",
            "ご請求",
            "領収書",
            "領収証",
            "領収",
            "納品書",
            "見積書",
            "御見積",
            "経費精算",
            "適格請求書",
            "インボイス",
            "お支払期限",
            "振込先",
        ],
    ),
    (
        "契約・法務",
        &[
            "契約書",
            "業務委託契約",
            "売買契約",
            "秘密保持契約",
            "NDA",
            "覚書",
            "同意書",
            "利用規約",
            "約款",
            "誓約書",
            "合意書",
        ],
    ),
    (
        "公的・行政・手続き",
        &[
            "決定通知書",
            "納税通知書",
            "住民税",
            "特別区民税",
            "確定申告",
            "源泉徴収票",
            "住民票",
            "戸籍",
            "年金",
            "健康保険",
            "社会保険",
            "申請書",
            "届出書",
            "証明書",
            "市役所",
            "区役所",
            "税務署",
            "区長",
            "市長",
            "知事",
            "マイナンバー",
        ],
    ),
    (
        "マニュアル・仕様書・手順書",
        &[
            "マニュアル",
            "取扱説明書",
            "操作説明書",
            "製品説明書",
            "仕様書",
            "設計書",
            "手順書",
            "運用手順",
            "要件定義書",
            "ユーザーガイド",
            "API仕様",
        ],
    ),
    (
        "業務・企画・会議",
        &[
            "議事録",
            "会議資料",
            "定例会",
            "提案書",
            "企画書",
            "報告書",
            "進捗報告",
            "アジェンダ",
            "プレゼン",
            "稟議書",
            "事業計画",
        ],
    ),
    (
        "論文・調査レポート",
        &[
            "論文",
            "学会",
            "紀要",
            "ジャーナル",
            "Abstract",
            "参考文献",
            "白書",
            "調査レポート",
            "調査報告",
            "実態調査",
            "研究報告",
        ],
    ),
    (
        "漫画・コミック",
        &[
            "コミック",
            "漫画",
            "マンガ",
            "COMICS",
            "COMIC",
            "同人誌",
            "イラスト集",
            "画集",
            "第1話",
            "第2話",
        ],
    ),
    (
        "技術書",
        &[
            "プログラミング",
            "アルゴリズム",
            "インフラ",
            "アーキテクチャ",
            "データベース",
            "Kubernetes",
            "Docker",
            "Linux",
            "Python",
            "Rust",
            "TypeScript",
            "JavaScript",
            "機械学習",
            "ディープラーニング",
            "統計学",
            "線形代数",
            "ソフトウェア設計",
            "オライリー",
            "技術評論社",
            "翔泳社",
        ],
    ),
    (
        "教材・学習資料",
        &[
            "問題集",
            "参考書",
            "教材",
            "教科書",
            "ワークブック",
            "演習問題",
            "練習問題",
            "講義資料",
            "授業プリント",
            "シラバス",
            "学習ノート",
            "ドリル",
        ],
    ),
    (
        "一般書籍",
        &[
            "書籍",
            "単行本",
            "文庫",
            "新書",
            "小説",
            "エッセイ",
            "図鑑",
            "奥付",
            "ISBN",
            "第1刷",
            "初版",
            "発行所",
        ],
    ),
];

/// Classify into the shared 12-category vocabulary using cover-weighted keyword scoring.
pub fn classify_category(text: &str) -> &'static str {
    // Pre-classify each non-empty content line once instead of re-evaluating
    // `chars().count()` and `is_body_sentence()` for every keyword probe.
    let lines: Vec<(&str, bool)> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !is_page_marker(line))
        .map(|line| (line, line.chars().count() <= 60 && !is_body_sentence(line)))
        .collect();

    let mut best_cat = DEFAULT_CATEGORY;
    let mut best_score = 0u32;

    for (cat, keywords) in CATEGORY_RULES {
        let mut score = 0u32;
        for &kw in keywords {
            let mut matched_header = false;
            let mut matched_body = false;
            for &(line, is_header) in &lines {
                if line.contains(kw) {
                    if is_header {
                        matched_header = true;
                        break;
                    } else {
                        matched_body = true;
                    }
                }
            }
            if matched_header {
                score += 3;
            } else if matched_body {
                score += 1;
            }
        }
        if score > best_score {
            best_score = score;
            best_cat = cat;
        }
    }

    best_cat
}

fn non_marker_lines(context: &str) -> Vec<&str> {
    context
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !is_page_marker(l))
        .collect()
}

/// First short non-date line (2–60 chars) as a heading candidate.
pub fn extract_heading(context: &str) -> Option<String> {
    let sections = parse_page_sections(context);
    let period = extract_document_period(&sections);
    let parts = extract_cover_parts(&sections, period.as_deref());
    if !parts.is_empty() {
        return Some(parts.join("_"));
    }
    for line in non_marker_lines(context) {
        let len = line.chars().count();
        if (2..=60).contains(&len) && !is_date_only_line(line) && !is_noise_line(line) {
            return Some(line.to_string());
        }
    }
    // Fallback: first 30 chars of whitespace-collapsed non-marker text.
    let collapsed = non_marker_lines(context).join(" ");
    let fallback: String = collapsed.chars().take(30).collect();
    if fallback.chars().count() >= 2 {
        return Some(fallback);
    }
    None
}

const STRONG_TITLE_HINTS: &[&str] = &[
    "試験問題",
    "入学試験",
    "解答用紙",
    "答案用紙",
    "試問",
    "過去問",
    "請求書",
    "領収書",
    "領収証",
    "納品書",
    "見積書",
    "契約書",
    "覚書",
    "同意書",
    "通知書",
    "証明書",
    "申請書",
    "議事録",
    "提案書",
    "企画書",
    "報告書",
    "仕様書",
    "設計書",
    "手順書",
    "マニュアル",
    "説明書",
    "中学校",
    "高等学校",
    "高校",
    "大学",
    "株式会社",
    "有限会社",
    "合同会社",
    "御中",
    "問題集",
    "教科書",
    "論文",
    "コミック",
];

const FORM_LABEL_EXACT: &[&str] = &[
    "氏名",
    "受験番号",
    "評点",
    "号室",
    "満点",
    "注意",
    "受験上の注意",
    "解答欄",
    "得点",
    "合計",
    "小計",
    "回試",
    "《語群》",
    "語群",
    "社会・理科",
    "以上",
];

fn is_body_sentence(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.ends_with(['。', '？', '?']) {
        return true;
    }
    for prefix in [
        "次の",
        "以下の",
        "上記",
        "※",
        "注1",
        "注2",
        "注3",
        "1．",
        "2．",
        "3．",
        "4．",
        "5．",
        "6．",
        "1.",
        "2.",
        "3.",
        "4.",
        "5.",
        "6.",
        "①",
        "②",
        "③",
        "④",
        "⑤",
        "受験番号は",
        "印らんには",
        "下書き用",
        "以上よろしく",
    ] {
        if trimmed.starts_with(prefix) {
            return true;
        }
    }
    for phrase in [
        "答えなさい",
        "記入しなさい",
        "開けてはいけません",
        "禁止します",
        "かまいません",
        "待ちなさい",
        "読み、",
        "読んで、",
        "当てはまる",
    ] {
        if trimmed.contains(phrase) {
            return true;
        }
    }
    false
}

fn is_noise_line(line: &str) -> bool {
    let trimmed = line.trim();
    let len = trimmed.chars().count();
    if !(2..=50).contains(&len) {
        return true;
    }
    if FORM_LABEL_EXACT.contains(&trimmed) {
        return true;
    }
    if is_date_only_line(trimmed) || is_body_sentence(trimmed) {
        return true;
    }
    // Purely numbers, punctuation, circled numbers, or short question markers (`問1`, `問三`, `50点`, `60分`, `4X 4Y`).
    let normalized = normalize_digits(trimmed);
    let non_punct: String = normalized
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '-' | '—'
                    | '―'
                    | '_'
                    | '.'
                    | '・'
                    | '•'
                    | '/'
                    | '／'
                    | '('
                    | ')'
                    | '（'
                    | '）'
                    | ' '
                    | '\u{3000}'
            )
        })
        .collect();
    if non_punct.is_empty() {
        return true;
    }
    if non_punct
        .chars()
        .all(|c| c.is_ascii_digit() || ('①'..='⑳').contains(&c))
    {
        return true;
    }
    if non_punct.starts_with('問') && non_punct.chars().count() <= 4 {
        return true;
    }
    if (non_punct.ends_with('点') || non_punct.ends_with('分') || non_punct.ends_with('円'))
        && non_punct
            .chars()
            .take(non_punct.chars().count().saturating_sub(1))
            .all(|c| c.is_ascii_digit() || c == ',')
    {
        return true;
    }
    if trimmed.starts_with("試験時間")
        || trimmed.starts_with("合計金額")
        || trimmed.starts_with("ご請求金額")
        || trimmed.starts_with("お支払期限")
        || trimmed.starts_with("発行日")
        || trimmed.starts_with("通知日")
        || trimmed.starts_with("Gokei ")
    {
        return true;
    }
    // Grid / choice labels like `3A 3B`, `4X 4Y 4Z`.
    if non_punct
        .chars()
        .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
        && non_punct.chars().any(|c| c.is_ascii_digit())
    {
        return true;
    }
    // Pure short katakana/hiragana fill-in-the-blank choices (<= 4 chars, e.g., `エン`, `カン`, `チョウ`).
    if len <= 4
        && trimmed
            .chars()
            .all(|c| ('\u{3041}'..='\u{30FF}').contains(&c))
    {
        return true;
    }
    false
}

fn tidy_cover_part(text: &str) -> String {
    let collapse_spaces = |input: &str| -> String {
        let mut out = String::with_capacity(input.len());
        let mut prev_space = false;
        for ch in input.chars() {
            if ch == ' ' || ch == '\u{3000}' {
                if !prev_space && !out.is_empty() {
                    out.push(' ');
                }
                prev_space = true;
            } else {
                out.push(ch);
                prev_space = false;
            }
        }
        out.trim().to_string()
    };

    let mut s = collapse_spaces(text);
    loop {
        let next = s
            .replace("()", " ")
            .replace("（）", " ")
            .replace("( )", " ")
            .replace("（ ）", " ");
        let tidied = collapse_spaces(&next);
        if tidied == s {
            break;
        }
        s = tidied;
    }
    s
}

fn compact_cover_key(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, ' ' | '\u{3000}'))
        .collect()
}

fn strip_period_from_line(line: &str, period: Option<&str>) -> String {
    let mut s = line.trim().to_string();
    if let Some(p) = period {
        if s.contains(p) {
            s = s.replace(p, " ");
        } else {
            let era_norm = normalize_era_kanji(&s);
            if era_norm.contains(p) {
                s = era_norm.replace(p, " ");
            }
        }
    }
    // Also strip normalized full-width / kanji period prefix if present at start.
    if let Some(fy) = extract_fiscal_year(&s)
        && let Some(rest) = s.strip_prefix(&fy)
    {
        s = rest.to_string();
    }
    tidy_cover_part(&s)
}

fn section_cover_score(section: &PageSection<'_>) -> i32 {
    let mut score = 0i32;
    let mut good_lines = 0i32;
    for line in section.lines.iter().take(15) {
        if is_noise_line(line) {
            continue;
        }
        good_lines += 1;
        for hint in STRONG_TITLE_HINTS {
            if line.contains(hint) {
                score += 10;
            }
        }
        if extract_fiscal_year(line).is_some() {
            score += 4;
        }
    }
    score + good_lines.min(3)
}

fn is_org_or_school(part: &str) -> bool {
    [
        "中学校",
        "高等学校",
        "高校",
        "大学",
        "株式会社",
        "有限会社",
        "合同会社",
        "御中",
        "役所",
        "区長",
        "市長",
        "知事",
        "協会",
        "学会",
    ]
    .iter()
    .any(|k| part.contains(k))
}

fn is_generic_doc_type_only(part: &str) -> bool {
    matches!(
        part,
        "請求書"
            | "御請求書"
            | "ご請求書"
            | "領収書"
            | "領収証"
            | "納品書"
            | "見積書"
            | "契約書"
            | "議事録"
            | "報告書"
            | "仕様書"
            | "通知書"
    )
}

/// Extract up to 3 clean cover/title components (e.g. school + exam title + subject,
/// or organization + document type) from the highest-scoring cover/header section.
fn extract_cover_parts(sections: &[PageSection<'_>], period: Option<&str>) -> Vec<String> {
    if sections.is_empty() {
        return Vec::new();
    }

    // Pick the section with the strongest cover/title signal (earlier wins ties).
    let best_idx = sections
        .iter()
        .enumerate()
        .max_by(|(ia, a), (ib, b)| {
            section_cover_score(a)
                .cmp(&section_cover_score(b))
                .then_with(|| ib.cmp(ia))
        })
        .map(|(i, _)| i)
        .unwrap_or(0);

    let mut parts: Vec<String> = Vec::new();
    for &raw_line in sections[best_idx].lines.iter().take(15) {
        if is_noise_line(raw_line) {
            continue;
        }
        let cleaned = strip_period_from_line(raw_line, period);
        if cleaned.chars().count() < 2 || is_noise_line(&cleaned) {
            continue;
        }
        // Clean trailing "発行元: " prefix if present, tidy spaces/empty parens,
        // and deduplicate parts that match after whitespace normalization.
        let cleaned = cleaned
            .strip_prefix("発行元:")
            .or_else(|| cleaned.strip_prefix("発行元："))
            .map(str::trim)
            .unwrap_or(&cleaned);
        let cleaned = tidy_cover_part(cleaned);
        let key = compact_cover_key(&cleaned);
        if cleaned.is_empty() || parts.iter().any(|p| compact_cover_key(p) == key) {
            continue;
        }
        parts.push(cleaned);
        if parts.len() >= 3 {
            break;
        }
    }

    // Prefer `発行元/学校名_文書種別` ordering when a bare doc type precedes an org name
    // (e.g., `["請求書", "株式会社テスト御中"]` -> `["株式会社テスト御中", "請求書"]`).
    if parts.len() >= 2 && is_generic_doc_type_only(&parts[0]) && is_org_or_school(&parts[1]) {
        parts.swap(0, 1);
    }

    parts
}

fn is_date_only_line(line: &str) -> bool {
    let stripped: String = line
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '0'..='9'
                    | '／'
                    | '/'
                    | '-'
                    | '年'
                    | '月'
                    | '日'
                    | '度'
                    | ' '
                    | '\u{3000}'
                    | '\u{FF10}'..='\u{FF19}'
                    | '元'
                    | '一'
                    | '二'
                    | '三'
                    | '四'
                    | '五'
                    | '六'
                    | '七'
                    | '八'
                    | '九'
                    | '十'
                    | '〇'
            )
        })
        .collect();
    stripped.is_empty() || JAPANESE_ERAS.iter().any(|(era, _)| stripped == *era)
}

fn has_specific_doc_noun(parts: &[String]) -> bool {
    let joined = parts.join(" ");
    STRONG_TITLE_HINTS.iter().any(|h| joined.contains(h))
        || CATEGORIES.iter().any(|c| joined.contains(c))
}

fn compose_filename(period: Option<&str>, cover_parts: &[String], category: &str) -> String {
    let stem = if !cover_parts.is_empty() {
        let joined = cover_parts.join("_");
        if has_specific_doc_noun(cover_parts) || category == DEFAULT_CATEGORY {
            joined
        } else {
            format!("{category}_{joined}")
        }
    } else {
        category.to_string()
    };
    match period {
        Some(p) => format!("{p}_{stem}"),
        None => stem,
    }
}

/// Synthesize a concise Japanese document-level summary from cover metadata,
/// falling back to [`make_summary`] when no cover headings were extracted.
fn synthesize_summary(
    context: &str,
    period: Option<&str>,
    cover_parts: &[String],
    category: &str,
) -> String {
    if !cover_parts.is_empty() {
        let title = cover_parts.join(" ");
        let raw = match (period, category == DEFAULT_CATEGORY) {
            (Some(p), false) => format!("{p}の「{title}」（{category}）の文書です。"),
            (Some(p), true) => format!("{p}の「{title}」に関する文書です。"),
            (None, false) => format!("「{title}」（{category}）の文書です。"),
            (None, true) => format!("「{title}」に関する文書です。"),
        };
        return truncate_chars(&raw, MAX_SUMMARY_CHARS);
    }
    make_summary(context)
}

/// First sentence-ish fragment (split at 。！？ or newline), max 200 chars.
pub fn make_summary(context: &str) -> String {
    for fragment in context
        .split_inclusive(['。', '！', '？', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_page_marker(s))
    {
        let cleaned = fragment.trim_end_matches(['。', '！', '？']).trim();
        if cleaned.chars().count() >= 4 {
            return truncate_chars(cleaned, MAX_SUMMARY_CHARS);
        }
    }
    let fallback = non_marker_lines(context).join(" ");
    truncate_chars(&fallback, MAX_SUMMARY_CHARS)
}

pub(crate) fn truncate_chars(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max {
        return trimmed.to_string();
    }
    trimmed.chars().take(max).collect()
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

/// Convert kanji-numeral Japanese eras (e.g. `平成三十一年度` -> `平成31年度`,
/// `平成三十一年` -> `平成31年`, `令和五年` -> `令和5年`), 4-digit kanji years
/// (`二〇二三年度` -> `2023年度`), full-width digits, and duplicated `年年度`
/// into clean Arabic-digit Japanese notation.
pub fn normalize_era_kanji(text: &str) -> String {
    let normalized = normalize_digits(text);
    let mut out = String::with_capacity(normalized.len());
    let chars: Vec<(usize, char)> = normalized.char_indices().collect();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        let tail = &normalized[chars[i].0..];

        // 1. Japanese era + (元 | digits | kanji numeral) + 年[年]度 / 年.
        let mut matched_era = false;
        for (era, _) in JAPANESE_ERAS {
            if let Some(rest) = tail.strip_prefix(era) {
                if rest.starts_with("元年年度")
                    && let Some(next) = emit_era_year(
                        &mut out,
                        &chars,
                        i,
                        &format!("{era}元"),
                        era.len() + "元".len(),
                        &rest["元".len()..],
                    )
                {
                    i = next;
                    matched_era = true;
                    break;
                }
                if let Some((num, num_bytes)) = parse_kanji_number(rest)
                    && let Some(next) = emit_era_year(
                        &mut out,
                        &chars,
                        i,
                        &format!("{era}{num}"),
                        era.len() + num_bytes,
                        &rest[num_bytes..],
                    )
                {
                    i = next;
                    matched_era = true;
                    break;
                }
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !digits.is_empty()
                    && rest[digits.len()..].starts_with("年年度")
                    && let Some(next) = emit_era_year(
                        &mut out,
                        &chars,
                        i,
                        &format!("{era}{digits}"),
                        era.len() + digits.len(),
                        &rest[digits.len()..],
                    )
                {
                    i = next;
                    matched_era = true;
                    break;
                }
            }
        }
        if matched_era {
            continue;
        }

        // 2. 4-character positional kanji Western year followed by 年 / 年度 (e.g. 二〇二三年度).
        if i + 4 < n
            && let Some(year) = parse_four_kanji_year(&chars[i..i + 4])
            && let Some(next) = emit_era_year(
                &mut out,
                &chars,
                i,
                &format!("{year:04}"),
                chars[i + 4].0 - chars[i].0,
                &normalized[chars[i + 4].0..],
            )
        {
            i = next;
            continue;
        }

        // 3. Fix duplicated `年年度` after ASCII Western years (e.g. `2023年年度`).
        if tail.starts_with("年年度") {
            out.push_str("年度");
            i = advance_char_index(&chars, i, "年年度".len());
            continue;
        }

        out.push(chars[i].1);
        i += 1;
    }

    out
}

/// Suffixes recognized after an era/kanji year, longest first, mapped to the
/// normalized suffix (`年年度` collapses the duplicated 年).
const ERA_YEAR_SUFFIXES: [(&str, &str); 3] = [("年年度", "年度"), ("年度", "年度"), ("年", "年")];

/// Append `prefix` plus the normalized suffix matching `after_year`, and return
/// the next char index after consuming `prefix_bytes + suffix.len()` bytes.
fn emit_era_year(
    out: &mut String,
    chars: &[(usize, char)],
    start: usize,
    prefix: &str,
    prefix_bytes: usize,
    after_year: &str,
) -> Option<usize> {
    let (suffix, normalized) = ERA_YEAR_SUFFIXES
        .iter()
        .find(|(suffix, _)| after_year.starts_with(suffix))?;
    out.push_str(prefix);
    out.push_str(normalized);
    Some(advance_char_index(
        chars,
        start,
        prefix_bytes + suffix.len(),
    ))
}

fn advance_char_index(chars: &[(usize, char)], start: usize, bytes: usize) -> usize {
    let target = chars[start].0 + bytes;
    let mut k = start;
    while k < chars.len() && chars[k].0 < target {
        k += 1;
    }
    k
}

fn parse_four_kanji_year(slice: &[(usize, char)]) -> Option<u32> {
    if slice.len() != 4 {
        return None;
    }
    let mut val = 0u32;
    for &(_, ch) in slice {
        let d = kanji_digit(ch).or_else(|| (ch == '○').then_some(0))?;
        val = val * 10 + d;
    }
    (1900..=2100).contains(&val).then_some(val)
}

fn is_generic_filename(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    let stem = lower.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_' || c == '-');
    matches!(
        stem,
        "" | "untitled" | "document" | "doc" | "scan" | "scanned" | "file" | "output" | "pdf"
    )
}

fn contains_year_or_date_token(text: &str) -> bool {
    if extract_date(text).is_some() || extract_fiscal_year(text).is_some() {
        return true;
    }
    let norm = normalize_digits(text);
    // Match `YYYY年`, `令和N年`, `平成N年`, `昭和N年`, or standalone 4-digit year 1900..=2100.
    for (era, _) in JAPANESE_ERAS {
        if let Some(idx) = norm.find(era) {
            let rest = &norm[idx + era.len()..];
            if rest.starts_with("元年")
                || rest.chars().take_while(|c| c.is_ascii_digit()).count() > 0
                    && rest
                        .trim_start_matches(|c: char| c.is_ascii_digit())
                        .starts_with('年')
            {
                return true;
            }
        }
    }
    let bytes = norm.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        if bytes[i..i + 4].iter().all(u8::is_ascii_digit)
            && (i == 0 || !bytes[i - 1].is_ascii_digit())
            && (i + 4 == bytes.len() || !bytes[i + 4].is_ascii_digit())
            && let Ok(y) = norm[i..i + 4].parse::<u32>()
            && (1900..=2100).contains(&y)
        {
            return true;
        }
    }
    false
}

fn collapse_underscores(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_sep = false;
    for ch in name.trim().chars() {
        if ch == '_' {
            if !prev_sep && !out.is_empty() {
                out.push('_');
            }
            prev_sep = true;
        } else {
            out.push(ch);
            prev_sep = false;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

/// Apply heuristic normalization and complement rules on top of an AI provider's
/// metadata suggestion (`apple` or `openai-compat`):
///
/// 1. Converts kanji-numeral Japanese eras (`平成三十一年` -> `平成31年`,
///    `平成三十一年度` -> `平成31年度`), kanji Western years, full-width digits,
///    and `年年度` typos in both `suggested_filename` and `summary`.
/// 2. Upgrades `平成31年` -> `平成31年度` (or `2023年` -> `2023年度`) in the
///    filename when the document cover/header specifies a fiscal year (`年度`).
/// 3. Prepends the cover/header period (`YYYY年度` / `YYYY-MM-DD`) when the AI
///    filename omitted any date or year.
/// 4. Rescues generic placeholder filenames (e.g. `document_01`, `untitled`)
///    with the heuristic filename when the cover yields a concrete title.
pub fn refine_with_heuristic(
    mut suggestion: MetadataSuggestion,
    context: &str,
) -> MetadataSuggestion {
    if context.trim().is_empty() {
        return suggestion;
    }

    let sections = parse_page_sections(context);
    let period = extract_document_period(&sections);

    // 1. Normalize filename numerals/eras and tidy underscores.
    let mut filename = normalize_era_kanji(&suggestion.suggested_filename);
    filename = collapse_underscores(&filename);

    // 2. If cover period is a fiscal year (`X年度`) and filename only has `X年`
    //    (not `X年度`), upgrade `X年` -> `X年度` so it matches the document.
    if let Some(ref p) = period
        && let Some(year_stem) = p.strip_suffix('度')
        && !filename.contains(p.as_str())
        && filename.contains(year_stem)
    {
        filename = filename.replacen(year_stem, p, 1);
    }

    // 3. Rescue placeholder names or prepend missing period.
    if is_generic_filename(&filename) {
        let fallback = suggest_for_text(context);
        if !is_generic_filename(&fallback.suggested_filename) {
            filename = fallback.suggested_filename;
        }
    } else if let Some(ref p) = period
        && !contains_year_or_date_token(&filename)
    {
        filename = format!("{p}_{filename}");
    }

    suggestion.suggested_filename = sanitize_filename(&filename);

    // 4. Normalize kanji-numeral eras in summary too.
    let refined_summary = normalize_era_kanji(&suggestion.summary);
    suggestion.summary = truncate_chars(&refined_summary, MAX_SUMMARY_CHARS);
    suggestion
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
    fn extracts_fiscal_years_including_kanji_numerals() {
        assert_eq!(
            extract_fiscal_year("2023年度 入学試験問題"),
            Some("2023年度".to_string())
        );
        assert_eq!(
            extract_fiscal_year("２０２５年度 予定表"),
            Some("2025年度".to_string())
        );
        assert_eq!(
            extract_fiscal_year("令和8年度 住民税決定通知書"),
            Some("令和8年度".to_string())
        );
        assert_eq!(
            extract_fiscal_year("令和元年度 報告書"),
            Some("令和元年度".to_string())
        );
        assert_eq!(
            extract_fiscal_year("平成三十一年度"),
            Some("平成31年度".to_string())
        );
        assert_eq!(
            extract_fiscal_year("令和五年度 予算"),
            Some("令和5年度".to_string())
        );
        assert_eq!(extract_fiscal_year("年度なし"), None);
    }

    #[test]
    fn classifies_into_12_categories() {
        assert_eq!(classify_category("ご請求書 在中"), "会計・経理");
        assert_eq!(classify_category("領収証"), "会計・経理");
        assert_eq!(classify_category("売買契約書"), "契約・法務");
        assert_eq!(
            classify_category("2023年度 入学試験問題 解答用紙"),
            "試験・評価"
        );
        assert_eq!(
            classify_category("中学理科 問題集 ドリル"),
            "教材・学習資料"
        );
        assert_eq!(
            classify_category("令和8年度 住民税決定通知書 東京都渋谷区長"),
            "公的・行政・手続き"
        );
        assert_eq!(classify_category("週次定例会 議事録"), "業務・企画・会議");
        assert_eq!(
            classify_category("API仕様書 操作説明書 マニュアル"),
            "マニュアル・仕様書・手順書"
        );
        assert_eq!(classify_category("学会論文 参考文献"), "論文・調査レポート");
        assert_eq!(
            classify_category("Rustプログラミング入門 オライリー ISBN 978-4"),
            "技術書"
        );
        assert_eq!(
            classify_category("冒険コミック 第1話 単行本 ISBN 978-4"),
            "漫画・コミック"
        );
        assert_eq!(classify_category("単行本 小説 ISBN"), "一般書籍");
        assert_eq!(classify_category("散歩メモ"), "その他・一時保管");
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
    fn samples_front_and_tail_pages_preserving_order() {
        let long_body = "あ".repeat(1500);
        let pages = [
            "16",
            "〇〇中学校\n2023年度 入学試験問題\n社会",
            long_body.as_str(),
            "令和3年10月1日現在、設問本文の途中行です。",
            "設問ページ5",
            "設問ページ6",
            "〇〇中学校 社会 解答用紙",
            "最終ページ奥付",
        ];
        let ctx = sample_context(&pages);
        assert!(ctx.chars().count() <= MAX_CONTEXT_CHARS);
        let p2_pos = ctx.find("[ページ 2/8]").expect("cover page included");
        let p3_pos = ctx.find("[ページ 3/8]").expect("page 3 included");
        let p7_pos = ctx.find("[ページ 7/8]").expect("penultimate page included");
        let p8_pos = ctx.find("[ページ 8/8]").expect("last page included");
        assert!(p2_pos < p3_pos && p3_pos < p7_pos && p7_pos < p8_pos);
        // Mid-document page 4 date must NOT be hoisted above page 2 cover.
        assert!(!ctx.contains("設問本文の途中行"));
    }

    #[test]
    fn exam_cover_beats_body_date_and_composes_japanese_filename() {
        let pages = [
            "16",
            "〇〇学園中学校\n2023年度 入学試験問題（第1回）\n社会\n満点\n50点\n注意\n1．試験開始の指示があるまで問題用紙を開けてはいけません。",
            "次の文章を読んで、以下の問いに答えなさい。\n令和3年10月1日現在、秋田県にいる10~14歳の男女の人数を合計すると、4万人を超えている。",
        ];
        let ctx = sample_context(&pages);
        let s = suggest_for_text(&ctx);
        assert_eq!(s.category, "試験・評価");
        assert_eq!(
            s.suggested_filename,
            "2023年度_〇〇学園中学校_入学試験問題（第1回）_社会"
        );
        assert!(s.summary.contains("2023年度"), "got {}", s.summary);
        assert!(s.summary.contains("試験・評価"), "got {}", s.summary);
    }

    #[test]
    fn tail_answer_sheet_drives_metadata_when_front_has_no_cover() {
        let pages = [
            "次の①～⑤の\n①夏も終わり\nに当てはまる言葉を語群から選び、漢字で答えなさい。\n-1-",
            "三 次の文章は、国際連合の活動後にまとめた手記の一部である。\n長い本文が続く。",
            "本文3",
            "本文4",
            "下書き用（使っても使わなくてもかまいません）\n-15-",
            "四\n②\n国語試問解答用紙\n平成三十一年度\n受験番号は解答用紙の右のらんにも記入しなさい。\n氏名\n受験番号",
        ];
        let ctx = sample_context(&pages);
        let s = suggest_for_text(&ctx);
        assert_eq!(s.category, "試験・評価");
        assert_eq!(s.suggested_filename, "平成31年度_国語試問解答用紙");
    }

    #[test]
    fn normalizes_kanji_eras_and_year_typos() {
        assert_eq!(normalize_era_kanji("平成三十一年度"), "平成31年度");
        assert_eq!(normalize_era_kanji("平成三十一年年度"), "平成31年度");
        assert_eq!(normalize_era_kanji("平成三十一年"), "平成31年");
        assert_eq!(normalize_era_kanji("令和五年度_予算"), "令和5年度_予算");
        assert_eq!(normalize_era_kanji("昭和六十四年"), "昭和64年");
        assert_eq!(normalize_era_kanji("二〇二三年度_入試"), "2023年度_入試");
        assert_eq!(normalize_era_kanji("２０２５年度"), "2025年度");
    }

    #[test]
    fn refine_with_heuristic_normalizes_apple_kanji_era_and_upgrades_nendo() {
        let context = "[ページ 1/16]\n次の①～⑤\n[ページ 16/16]\n国語試問解答用紙\n平成三十一年度";
        let raw = MetadataSuggestion {
            suggested_filename: "平成三十一年_国語試問解答用紙_入学試験問題".to_string(),
            category: "試験・評価".to_string(),
            summary: "平成三十一年に行われた入学試験の国語解答用紙です。".to_string(),
            provider_used: "apple".to_string(),
            fallback_reason: None,
        };
        let refined = refine_with_heuristic(raw, context);
        assert_eq!(
            refined.suggested_filename,
            "平成31年度_国語試問解答用紙_入学試験問題"
        );
        assert_eq!(
            refined.summary,
            "平成31年に行われた入学試験の国語解答用紙です。"
        );
        assert_eq!(refined.provider_used, "apple");
    }

    #[test]
    fn refine_with_heuristic_prepends_missing_period_and_rescues_generic_names() {
        let invoice_ctx = "[ページ 1/1]\n請求書\n株式会社テスト御中\n2026年12月9日";
        let missing_date = MetadataSuggestion {
            suggested_filename: "株式会社テスト_請求書".to_string(),
            category: "会計・経理".to_string(),
            summary: "請求書です。".to_string(),
            provider_used: "apple".to_string(),
            fallback_reason: None,
        };
        let refined = refine_with_heuristic(missing_date, invoice_ctx);
        assert_eq!(
            refined.suggested_filename,
            "2026-12-09_株式会社テスト_請求書"
        );

        let generic = MetadataSuggestion {
            suggested_filename: "document_01".to_string(),
            category: "会計・経理".to_string(),
            summary: "請求書です。".to_string(),
            provider_used: "apple".to_string(),
            fallback_reason: None,
        };
        let rescued = refine_with_heuristic(generic, invoice_ctx);
        assert_eq!(
            rescued.suggested_filename,
            "2026-12-09_株式会社テスト御中_請求書"
        );
    }

    #[test]
    fn end_to_end_invoice_suggestion() {
        let text = "請求書\n株式会社テスト御中\n2026年12月9日\n合計金額 55000円\n以上よろしくお願いします。";
        let s = suggest_for_text(text);
        assert_eq!(s.category, "会計・経理");
        assert_eq!(s.suggested_filename, "2026-12-09_株式会社テスト御中_請求書");
        assert!(!s.summary.is_empty());
        assert_eq!(s.provider_used, "heuristic");
    }

    #[test]
    fn kanji_digit_accepts_only_canonical_kanji_digits() {
        assert_eq!(kanji_digit('〇'), Some(0));
        assert_eq!(kanji_digit('零'), Some(0));
        for (ch, expected) in [
            ('一', 1),
            ('二', 2),
            ('三', 3),
            ('四', 4),
            ('五', 5),
            ('六', 6),
            ('七', 7),
            ('八', 8),
            ('九', 9),
        ] {
            assert_eq!(kanji_digit(ch), Some(expected), "{ch}");
        }
        for ch in ['○', '十', '百', '0', 'あ', '元'] {
            assert_eq!(kanji_digit(ch), None, "{ch}");
        }
    }

    #[test]
    fn parse_kanji_number_handles_all_digits_and_tens() {
        assert_eq!(parse_kanji_number("一"), Some((1, 3)));
        assert_eq!(parse_kanji_number("九"), Some((9, 3)));
        assert_eq!(parse_kanji_number("十"), Some((10, 3)));
        assert_eq!(parse_kanji_number("十一"), Some((11, 6)));
        assert_eq!(parse_kanji_number("二十"), Some((20, 6)));
        assert_eq!(parse_kanji_number("二十三"), Some((23, 9)));
        assert_eq!(parse_kanji_number("三十一"), Some((31, 9)));
        assert_eq!(parse_kanji_number("九十九"), Some((99, 9)));
        assert_eq!(parse_kanji_number("一〇"), Some((10, 6)));
        assert_eq!(parse_kanji_number("零"), None);
        assert_eq!(parse_kanji_number("百"), None);
        assert_eq!(parse_kanji_number("○"), None);
        assert_eq!(parse_kanji_number("10"), None);
    }

    #[test]
    fn parse_four_kanji_year_accepts_three_zero_forms_and_range_checks() {
        let parse = |text: &str| {
            let chars: Vec<(usize, char)> = text.char_indices().collect();
            parse_four_kanji_year(&chars)
        };
        assert_eq!(parse("一九〇〇"), Some(1900));
        assert_eq!(parse("一九八〇"), Some(1980));
        assert_eq!(parse("二〇二六"), Some(2026));
        assert_eq!(parse("二○二六"), Some(2026));
        assert_eq!(parse("二〇二五"), Some(2025));
        assert_eq!(parse("一八九九"), None);
        assert_eq!(parse("二一〇一"), None);
        assert_eq!(parse("二二二二"), None);
        assert_eq!(parse("二〇二"), None);
        assert_eq!(parse("二〇二六年"), None);
        assert_eq!(parse("二千二六"), None);
        assert_eq!(parse("二〇2六"), None);
    }

    #[test]
    fn normalize_era_kanji_matrix_and_golden_strings() {
        for (era, _) in JAPANESE_ERAS {
            assert_eq!(
                normalize_era_kanji(&format!("{era}元年年度")),
                format!("{era}元年度")
            );
            assert_eq!(
                normalize_era_kanji(&format!("{era}元年")),
                format!("{era}元年")
            );
            assert_eq!(
                normalize_era_kanji(&format!("{era}5年年度")),
                format!("{era}5年度")
            );
            assert_eq!(
                normalize_era_kanji(&format!("{era}5年度")),
                format!("{era}5年度")
            );
            assert_eq!(
                normalize_era_kanji(&format!("{era}5年")),
                format!("{era}5年")
            );
            assert_eq!(
                normalize_era_kanji(&format!("{era}五年年度")),
                format!("{era}5年度")
            );
            assert_eq!(
                normalize_era_kanji(&format!("{era}五年度")),
                format!("{era}5年度")
            );
            assert_eq!(
                normalize_era_kanji(&format!("{era}五年")),
                format!("{era}5年")
            );
        }
        assert_eq!(normalize_era_kanji("二〇二三年度"), "2023年度");
        assert_eq!(normalize_era_kanji("二〇二三年年度"), "2023年度");
        assert_eq!(normalize_era_kanji("二〇二三年"), "2023年");
        assert_eq!(normalize_era_kanji("二○二三年度"), "2023年度");
        assert_eq!(normalize_era_kanji("2023年年度"), "2023年度");
        assert_eq!(normalize_era_kanji("年年度"), "年度");
        assert_eq!(normalize_era_kanji("２０２５年度"), "2025年度");
        assert_eq!(
            normalize_era_kanji("平成三十一年度_令和五年_二〇二五年年度_2023年年度"),
            "平成31年度_令和5年_2025年度_2023年度"
        );
        assert_eq!(normalize_era_kanji("二〇二"), "二〇二");
        assert_eq!(normalize_era_kanji("一八九九年"), "一八九九年");
    }

    fn classify_category_reference(text: &str) -> &'static str {
        let mut best_cat = DEFAULT_CATEGORY;
        let mut best_score = 0u32;
        for (cat, keywords) in CATEGORY_RULES {
            let mut score = 0u32;
            for &kw in keywords {
                let mut matched_header = false;
                let mut matched_body = false;
                for raw in text.lines() {
                    let line = raw.trim();
                    if line.is_empty() || is_page_marker(line) {
                        continue;
                    }
                    if line.contains(kw) {
                        if line.chars().count() <= 60 && !is_body_sentence(line) {
                            matched_header = true;
                            break;
                        } else {
                            matched_body = true;
                        }
                    }
                }
                if matched_header {
                    score += 3;
                } else if matched_body {
                    score += 1;
                }
            }
            if score > best_score {
                best_score = score;
                best_cat = cat;
            }
        }
        best_cat
    }

    #[test]
    fn classify_category_precomputation_matches_header_body_boundaries() {
        let header_60 = format!(
            "売買契約書{}",
            "あ".repeat(60 - "売買契約書".chars().count())
        );
        assert_eq!(header_60.chars().count(), 60);
        let body_61 = format!(
            "売買契約書{}",
            "い".repeat(61 - "売買契約書".chars().count())
        );
        assert_eq!(body_61.chars().count(), 61);
        let body_sentence = "売買契約書について。";

        let invoice_header = "請求書";
        // At 60 chars the two 契約 keywords are headers (6 pts > 会計 3 pts).
        assert_eq!(
            classify_category(&format!("{header_60}\n{invoice_header}")),
            "契約・法務"
        );
        // At 61 chars they are body matches (2 pts < 会計 3 pts).
        assert_eq!(
            classify_category(&format!("{body_61}\n{invoice_header}")),
            "会計・経理"
        );
        // A sentence-ending body line is classified as body even when short.
        assert_eq!(
            classify_category(&format!("{body_sentence}\n{invoice_header}")),
            "会計・経理"
        );

        let samples = [
            format!("{header_60}\n{invoice_header}\n[ページ 1/2]"),
            format!("{body_61}\n{invoice_header}"),
            format!("{body_sentence}\n{invoice_header}"),
            "2023年度 入学試験問題 解答用紙\n次の文章を読んで答えなさい。".to_string(),
            "請求書\n株式会社テスト御中\n2026年12月9日".to_string(),
            "   \n[ページ 1/1]\n\nRustプログラミング入門 オライリー".to_string(),
        ];
        for sample in samples {
            assert_eq!(
                classify_category(&sample),
                classify_category_reference(&sample),
                "{sample}"
            );
        }
    }

    #[test]
    fn apple_context_drops_noise_and_keeps_cover_and_tail_within_limit() {
        let body = "次の文章を読んで、以下の問いに答えなさい。".repeat(30);
        let pages = [
            "16",
            "江戸川学園取手中学校\n2026年度 入学試験問題（第1回）\n社会\n氏名\n受験番号\n問1\n1．試験開始の指示があるまで問題用紙を開けてはいけません。",
            body.as_str(),
            "問2\n氏名\n評点\n4X 4Y",
            body.as_str(),
            "江戸川学園取手中学校 2026年度 入学試験（第1回）\n社会 解答用紙\n氏名\n受験番号\n評点",
        ];
        let sampled = sample_apple_context(&pages);
        assert!(sampled.chars().count() <= APPLE_MAX_CONTEXT_CHARS);
        assert!(sampled.contains("江戸川学園取手中学校"));
        assert!(sampled.contains("社会 解答用紙"));
        assert!(!sampled.contains("\n氏名\n"));
        assert!(!sampled.contains("\n受験番号"));
        assert!(!sampled.contains("\n問1"));
        assert!(!sampled.contains("開けてはいけません"));

        let from_sampled = distill_apple_context(&sample_context(&pages), APPLE_MAX_CONTEXT_CHARS);
        assert!(from_sampled.chars().count() <= APPLE_MAX_CONTEXT_CHARS);
        assert!(from_sampled.contains("江戸川学園取手中学校"));
        assert!(from_sampled.contains("社会 解答用紙"));
    }

    #[test]
    fn apple_context_all_noise_page_falls_back_to_raw_lines() {
        let pages = ["16\n氏名\n受験番号", "請求書\n株式会社テスト"];
        let sampled = sample_apple_context(&pages);
        assert!(sampled.contains("氏名"), "{sampled}");
        assert!(sampled.contains("請求書"), "{sampled}");
    }

    #[test]
    fn apple_context_truncates_on_line_boundaries_and_respects_max_chars() {
        let ctx = "[ページ 1/1]\n見出し一行目\n見出し二行目\nとても長い三行目の本文テキストでここからはみ出る想定です";
        let distilled = distill_apple_context(ctx, 32);
        assert!(distilled.chars().count() <= 32, "{distilled}");
        assert!(distilled.contains("見出し一行目"), "{distilled}");
        assert!(distilled.contains("見出し二行目"), "{distilled}");
        assert!(!distilled.contains("とても長い"), "{distilled}");
        assert!(!distilled.contains("はみ出る"), "{distilled}");
    }

    #[test]
    fn strip_period_from_line_handles_midline_parenthesized_and_kanji_eras() {
        assert_eq!(
            strip_period_from_line(
                "江戸川学園取手中学校 2026年度 入学試験 (第1回)",
                Some("2026年度")
            ),
            "江戸川学園取手中学校 入学試験 (第1回)"
        );
        assert_eq!(
            strip_period_from_line("江戸川学園取手中学校（2026年度）社会", Some("2026年度")),
            "江戸川学園取手中学校 社会"
        );
        assert_eq!(
            strip_period_from_line("国語試問 平成三十一年度 解答用紙", Some("平成31年度")),
            "国語試問 解答用紙"
        );
        assert_eq!(
            strip_period_from_line("江戸川学園取手中学校　２０２６年度　社会", Some("2026年度")),
            "江戸川学園取手中学校 社会"
        );
    }

    #[test]
    fn exam_filename_does_not_duplicate_midline_fiscal_year_or_spaces() {
        let pages = [
            "江戸川学園取手中学校 2026年度 入学試験問題（第1回）\n江戸川学園取手中学校　2026年度　入学試験問題（第1回）\n社会",
        ];
        let ctx = sample_context(&pages);
        let s = suggest_for_text(&ctx);
        assert_eq!(
            s.suggested_filename.matches("2026年度").count(),
            1,
            "fiscal year must appear once: {}",
            s.suggested_filename
        );
        assert_eq!(
            s.suggested_filename,
            "2026年度_江戸川学園取手中学校 入学試験問題（第1回）_社会"
        );
    }

    #[test]
    fn sampled_page_indices_covers_boundaries() {
        assert_eq!(sampled_page_indices(0), Vec::<usize>::new());
        assert_eq!(sampled_page_indices(1), vec![0]);
        assert_eq!(sampled_page_indices(5), vec![0, 1, 2, 3, 4]);
        assert_eq!(sampled_page_indices(6), vec![0, 1, 2, 4, 5]);
        assert_eq!(sampled_page_indices(12), vec![0, 1, 2, 10, 11]);
        assert_eq!(sampled_page_indices(21), vec![0, 1, 2, 19, 20]);
    }

    #[test]
    fn sample_apple_context_matches_sparse_sampled_pages() {
        let full: Vec<&str> = vec![
            "2026年度 テスト中学校 入学試験問題\n社会",
            "試験上の注意",
            "解答方法",
            "中間ページ3の本文",
            "中間ページ4の本文",
            "中間ページ5の本文",
            "中間ページ6の本文",
            "中間ページ7の本文",
            "中間ページ8の本文",
            "中間ページ9の本文",
            "社会 解答用紙（表）",
            "テスト中学校 解答用紙（裏）",
        ];
        let mut sparse = full.clone();
        for slot in &mut sparse[3..10] {
            *slot = "";
        }
        assert_eq!(sample_apple_context(&full), sample_apple_context(&sparse));
        assert!(sample_apple_context(&full).contains("テスト中学校 解答用紙（裏）"));
        assert!(!sample_apple_context(&full).contains("中間ページ"));
    }
}
