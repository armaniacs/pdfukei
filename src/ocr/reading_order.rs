//! Confidence filtering, Simplified-Chinese-to-Shinjitai normalization,
//! furigana (ruby) filtering, vertical/horizontal text orientation classification,
//! and Japanese-aware reading-order sorting (horizontal multi-column & vertical right-to-left).

use std::cmp::Ordering;

use super::text_normalize::normalize_ocr_text;

/// Raw text region returned by an [`super::OcrBackend`] prior to confidence filtering and sorting.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrRawLine {
    pub text: String,
    pub confidence: f64,
    /// Ordered 4-point quadrilateral `[top-left, top-right, bottom-right, bottom-left]` in image px.
    pub quad: [[f64; 2]; 4],
    /// Exterior polygon vertices in image px (`>= 4` points).
    pub polygon: Vec<[f64; 2]>,
}

/// Filtered and reading-order-sorted OCR text line on a single output page.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrTextLine {
    pub text: String,
    pub confidence: f64,
    /// Ordered 4-point quadrilateral `[top-left, top-right, bottom-right, bottom-left]` in image px.
    pub quad: [[f64; 2]; 4],
    /// Exterior polygon vertices in image px (`>= 4` points).
    pub polygon: Vec<[f64; 2]>,
    /// `true` when this line is oriented vertically (top-to-bottom column).
    pub vertical: bool,
}

#[derive(Debug, Clone)]
struct MeasuredLine {
    line: OcrTextLine,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    cx: f64,
    cy: f64,
    width: f64,
    height: f64,
}

/// Filter out empty / low-confidence lines (`confidence < min_score`), normalize
/// unambiguous Simplified Chinese glyphs to Japanese Shinjitai, remove tiny
/// adjacent furigana (ruby) lines, and sort survivors into natural Japanese
/// reading order.
///
/// Returns `(sorted_lines, page_is_vertical_layout)`.
pub fn filter_and_sort_lines(
    raw_lines: Vec<OcrRawLine>,
    min_score: f64,
) -> (Vec<OcrTextLine>, bool) {
    let surviving: Vec<OcrRawLine> = raw_lines
        .into_iter()
        .filter(|r| {
            !r.text.trim().is_empty() && r.confidence.is_finite() && r.confidence >= min_score
        })
        .collect();

    if surviving.is_empty() {
        return (Vec::new(), false);
    }

    // First pass: classify clearly vertical vs clearly horizontal multi-character boxes.
    let mut vertical_votes = 0usize;
    let mut horizontal_votes = 0usize;
    let prelim: Vec<(OcrRawLine, [f64; 4], Option<bool>)> = surviving
        .into_iter()
        .map(|raw| {
            let bbox = quad_bbox(&raw.quad, &raw.polygon);
            let w = (bbox[2] - bbox[0]).max(1.0);
            let h = (bbox[3] - bbox[1]).max(1.0);
            let char_count = raw.text.chars().filter(|c| !c.is_whitespace()).count();
            let hint = if h > w * 1.45 && (char_count >= 2 || h > w * 1.85) {
                vertical_votes += 1;
                Some(true)
            } else if w > h * 1.35 {
                horizontal_votes += 1;
                Some(false)
            } else {
                None
            };
            (raw, bbox, hint)
        })
        .collect();

    let page_vertical = vertical_votes > horizontal_votes;

    let mut measured: Vec<MeasuredLine> = prelim
        .into_iter()
        .map(|(raw, bbox, hint)| {
            let vertical = hint.unwrap_or(page_vertical);
            let min_x = bbox[0];
            let min_y = bbox[1];
            let max_x = bbox[2];
            let max_y = bbox[3];
            let width = (max_x - min_x).max(1.0);
            let height = (max_y - min_y).max(1.0);
            MeasuredLine {
                line: OcrTextLine {
                    text: normalize_ocr_text(&raw.text),
                    confidence: raw.confidence,
                    quad: raw.quad,
                    polygon: raw.polygon,
                    vertical,
                },
                min_x,
                max_x,
                min_y,
                max_y,
                cx: 0.5 * (min_x + max_x),
                cy: 0.5 * (min_y + max_y),
                width,
                height,
            }
        })
        .collect();

    filter_furigana_lines(&mut measured, page_vertical);

    if page_vertical {
        sort_vertical_layout(&mut measured);
    } else {
        sort_horizontal_layout(&mut measured);
    }

    let sorted = measured.into_iter().map(|m| m.line).collect();
    (sorted, page_vertical)
}

/// Returns `true` when `text` consists strictly of kana characters (hiragana,
/// katakana, prolonged sound mark, middle dot, kana iteration marks) with no
/// kanji, digits, ASCII letters, or sentence punctuation.
fn is_kana_only_ruby_text(text: &str) -> bool {
    let mut non_ws = 0usize;
    for ch in text.chars() {
        if ch.is_whitespace() {
            continue;
        }
        non_ws += 1;
        let is_kana = ('\u{3041}'..='\u{3096}').contains(&ch) // Hiragana
            || ('\u{30A1}'..='\u{30FA}').contains(&ch) // Katakana
            || matches!(ch, '\u{30FC}' | '\u{30FB}' | '\u{309D}' | '\u{309E}' | '\u{30FD}' | '\u{30FE}');
        if !is_kana {
            return false;
        }
    }
    non_ws > 0
}

/// Remove tiny furigana (ruby) lines that satisfy ALL three conservative
/// criteria:
/// 1. Kana-only text (no kanji, digits, ASCII, or sentence punctuation).
/// 2. Font-size axis (`height` for horizontal, `width` for vertical) is
///    `<= 0.68` of the page's median body font size.
/// 3. Immediately adjacent to a larger body-sized line overlapping along the
///    reading axis (directly above in horizontal layouts; directly to the
///    right in vertical layouts).
fn filter_furigana_lines(lines: &mut Vec<MeasuredLine>, page_vertical: bool) {
    if lines.len() < 3 {
        return;
    }

    let font_size = |m: &MeasuredLine| -> f64 { if page_vertical { m.width } else { m.height } };

    // Prefer non-kana-only lines when estimating body font size so a page
    // packed with ruby runs cannot pull the median downward.
    let mut body_sizes: Vec<f64> = lines
        .iter()
        .filter(|m| !is_kana_only_ruby_text(&m.line.text))
        .map(font_size)
        .collect();
    if body_sizes.len() < 2 {
        body_sizes = lines.iter().map(font_size).collect();
    }
    body_sizes.sort_by(|a, b| cmp_f64(*a, *b));
    let median_body = body_sizes[body_sizes.len() / 2];
    if median_body <= 1.0 {
        return;
    }

    let mut drop_flags = vec![false; lines.len()];
    for (i, cand) in lines.iter().enumerate() {
        if !is_kana_only_ruby_text(&cand.line.text) {
            continue;
        }
        let cand_size = font_size(cand);
        if cand_size > median_body * 0.68 {
            continue;
        }

        let has_parent = lines.iter().enumerate().any(|(j, parent)| {
            if i == j {
                return false;
            }
            let parent_size = font_size(parent);
            if parent_size < median_body * 0.75 || parent_size < cand_size * 1.25 {
                return false;
            }
            if page_vertical {
                let overlap_y =
                    (cand.max_y.min(parent.max_y) - cand.min_y.max(parent.min_y)).max(0.0);
                if overlap_y / cand.height < 0.5 {
                    return false;
                }
                // Vertical ruby sits immediately to the RIGHT of its parent column.
                let gap = cand.min_x - parent.max_x;
                gap >= -0.35 * parent.width && gap <= 1.2 * parent.width
            } else {
                let overlap_x =
                    (cand.max_x.min(parent.max_x) - cand.min_x.max(parent.min_x)).max(0.0);
                if overlap_x / cand.width < 0.5 {
                    return false;
                }
                // Horizontal ruby sits immediately ABOVE its parent line.
                let gap = parent.min_y - cand.max_y;
                gap >= -0.35 * parent.height && gap <= 1.2 * parent.height
            }
        });

        if has_parent {
            drop_flags[i] = true;
        }
    }

    let mut idx = 0usize;
    lines.retain(|_| {
        let keep = !drop_flags[idx];
        idx += 1;
        keep
    });
}

fn quad_bbox(quad: &[[f64; 2]; 4], polygon: &[[f64; 2]]) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    let iter = if polygon.is_empty() {
        quad.as_slice()
    } else {
        polygon
    };
    for &[x, y] in iter {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if !min_x.is_finite() {
        return [0.0, 0.0, 0.0, 0.0];
    }
    [min_x, min_y, max_x, max_y]
}

/// Vertical Japanese layout: group lines into vertical columns ordered Right -> Left,
/// and sort lines within each column Top -> Bottom.
fn sort_vertical_layout(lines: &mut Vec<MeasuredLine>) {
    if lines.len() <= 1 {
        return;
    }
    let avg_width = lines.iter().map(|l| l.width).sum::<f64>() / (lines.len() as f64);

    // Seed order by X center descending (rightmost first).
    lines.sort_by(|a, b| cmp_f64(b.cx, a.cx));

    let mut columns: Vec<(f64, Vec<MeasuredLine>)> = Vec::new();
    for item in lines.drain(..) {
        let tol = (0.65 * item.width).max(0.5 * avg_width);
        if let Some((col_cx, col_items)) = columns
            .iter_mut()
            .find(|(col_cx, _)| (*col_cx - item.cx).abs() <= tol)
        {
            let n = col_items.len() as f64;
            *col_cx = (*col_cx * n + item.cx) / (n + 1.0);
            col_items.push(item);
        } else {
            columns.push((item.cx, vec![item]));
        }
    }

    // Columns Right -> Left; within each column Top -> Bottom.
    columns.sort_by(|a, b| cmp_f64(b.0, a.0));
    for (_, mut col_items) in columns {
        col_items.sort_by(|a, b| cmp_f64(a.min_y, b.min_y).then_with(|| cmp_f64(b.cx, a.cx)));
        lines.extend(col_items);
    }
}

/// Horizontal layout: supports full-width headers/footers + multi-column blocks (Left -> Right
/// across disjoint stacked columns, Top -> Bottom within each column, Left -> Right on same row).
fn sort_horizontal_layout(lines: &mut Vec<MeasuredLine>) {
    if lines.len() <= 1 {
        return;
    }

    if let Some(ordered) = try_sort_horizontal_multicolumn(lines) {
        *lines = ordered;
        return;
    }

    sort_horizontal_rows(lines);
}

/// Sort horizontal lines within a single flow: group into horizontal row bands
/// Top -> Bottom using vertical overlap ratio (robust against mixed display
/// headings and body sizes), then Left -> Right within each row band.
fn sort_horizontal_rows(lines: &mut Vec<MeasuredLine>) {
    if lines.len() <= 1 {
        return;
    }
    lines.sort_by(|a, b| cmp_f64(a.cy, b.cy));

    // Each band tracks `(avg_min_y, avg_max_y, items)` so mixed heading+body
    // pages never merge vertically non-overlapping lines.
    let mut rows: Vec<(f64, f64, Vec<MeasuredLine>)> = Vec::new();
    for item in lines.drain(..) {
        if let Some((row_min_y, row_max_y, row_items)) = rows.iter_mut().find(|(ry0, ry1, _)| {
            let overlap = (ry1.min(item.max_y) - ry0.max(item.min_y)).max(0.0);
            let min_h = item.height.min((*ry1 - *ry0).max(1.0));
            overlap / min_h >= 0.45
        }) {
            let n = row_items.len() as f64;
            *row_min_y = (*row_min_y * n + item.min_y) / (n + 1.0);
            *row_max_y = (*row_max_y * n + item.max_y) / (n + 1.0);
            row_items.push(item);
        } else {
            rows.push((item.min_y, item.max_y, vec![item]));
        }
    }

    rows.sort_by(|a, b| cmp_f64(0.5 * (a.0 + a.1), 0.5 * (b.0 + b.1)));
    for (_, _, mut row_items) in rows {
        row_items.sort_by(|a, b| cmp_f64(a.min_x, b.min_x).then_with(|| cmp_f64(a.min_y, b.min_y)));
        lines.extend(row_items);
    }
}

/// Detect clean multi-column horizontal layout (e.g. 2-column paper / magazine) where >= 2
/// horizontally disjoint X-clusters each contain >= 2 vertically stacked lines.
fn try_sort_horizontal_multicolumn(lines: &[MeasuredLine]) -> Option<Vec<MeasuredLine>> {
    if lines.len() < 4 {
        return None;
    }
    let page_min_x = lines.iter().map(|l| l.min_x).fold(f64::INFINITY, f64::min);
    let page_max_x = lines
        .iter()
        .map(|l| l.max_x)
        .fold(f64::NEG_INFINITY, f64::max);
    let total_span = page_max_x - page_min_x;
    let avg_height = lines.iter().map(|l| l.height).sum::<f64>() / (lines.len() as f64);
    if total_span <= avg_height * 4.0 {
        return None;
    }

    // Separate full-width spanning lines (e.g. title/footer > 62% of total X span) from column candidates.
    let mut spanning = Vec::new();
    let mut candidates = Vec::new();
    for l in lines {
        if l.width > total_span * 0.62 {
            spanning.push(l.clone());
        } else {
            candidates.push(l.clone());
        }
    }
    if candidates.len() < 4 {
        return None;
    }

    // Merge overlapping X intervals `[min_x, max_x]` among candidates.
    candidates.sort_by(|a, b| cmp_f64(a.min_x, b.min_x));
    let mut raw_clusters: Vec<(f64, f64, Vec<MeasuredLine>)> = Vec::new();
    let min_col_gap = avg_height * 1.0;

    for item in candidates {
        if let Some(last) = raw_clusters.last_mut()
            && item.min_x <= last.1 + min_col_gap
        {
            last.1 = last.1.max(item.max_x);
            last.2.push(item);
        } else {
            raw_clusters.push((item.min_x, item.max_x, vec![item]));
        }
    }

    // Keep only true multi-row clusters as columns; route isolated single-row
    // margin items (such as bottom-left page numbers) separately so they cannot
    // form a spurious leading column ahead of the main body.
    let mut col_clusters: Vec<(f64, f64, Vec<MeasuredLine>)> = Vec::new();
    let mut orphans: Vec<MeasuredLine> = Vec::new();
    for cluster in raw_clusters {
        if count_distinct_rows(&cluster.2, avg_height) >= 2 {
            col_clusters.push(cluster);
        } else {
            orphans.extend(cluster.2);
        }
    }
    if col_clusters.len() < 2 {
        return None;
    }

    let cols_min_y = col_clusters
        .iter()
        .flat_map(|(_, _, items)| items.iter().map(|i| i.min_y))
        .fold(f64::INFINITY, f64::min);
    let cols_max_y = col_clusters
        .iter()
        .flat_map(|(_, _, items)| items.iter().map(|i| i.max_y))
        .fold(f64::NEG_INFINITY, f64::max);

    let mut headers = Vec::new();
    let mut footers = Vec::new();
    for s in spanning {
        if s.cy <= cols_min_y {
            headers.push(s);
        } else if s.cy >= cols_max_y {
            footers.push(s);
        } else {
            // Mid-page spanning divider breaks clean top-to-bottom column flow; fall back to rows.
            return None;
        }
    }

    for orphan in orphans {
        if orphan.cy <= cols_min_y + avg_height * 0.5 {
            headers.push(orphan);
        } else if orphan.cy >= cols_max_y - avg_height * 0.5 {
            footers.push(orphan);
        } else if let Some((_, _, nearest_items)) = col_clusters.iter_mut().min_by(|a, b| {
            let da = horizontal_interval_distance(orphan.min_x, orphan.max_x, a.0, a.1);
            let db = horizontal_interval_distance(orphan.min_x, orphan.max_x, b.0, b.1);
            cmp_f64(da, db)
        }) {
            nearest_items.push(orphan);
        }
    }

    sort_horizontal_rows(&mut headers);
    sort_horizontal_rows(&mut footers);

    let mut out = Vec::with_capacity(lines.len());
    out.extend(headers);
    for (_, _, mut col_items) in col_clusters {
        sort_horizontal_rows(&mut col_items);
        out.extend(col_items);
    }
    out.extend(footers);
    Some(out)
}

fn horizontal_interval_distance(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    if a1 < b0 {
        b0 - a1
    } else if b1 < a0 {
        a0 - b1
    } else {
        0.0
    }
}

fn count_distinct_rows(items: &[MeasuredLine], avg_height: f64) -> usize {
    let mut ys: Vec<f64> = items.iter().map(|i| i.cy).collect();
    ys.sort_by(|a, b| cmp_f64(*a, *b));
    let mut count = 0usize;
    let mut last_y = f64::NEG_INFINITY;
    for y in ys {
        if (y - last_y).abs() > avg_height * 0.55 {
            count += 1;
            last_y = y;
        }
    }
    count
}

fn cmp_f64(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_box(text: &str, confidence: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> OcrRawLine {
        let quad = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        OcrRawLine {
            text: text.to_string(),
            confidence,
            quad,
            polygon: quad.to_vec(),
        }
    }

    #[test]
    fn confidence_filtering_keeps_exact_boundary_and_drops_below() {
        let lines = vec![
            raw_box("境界一致", 0.5, 10.0, 10.0, 200.0, 40.0),
            raw_box("未満除外", 0.4999, 10.0, 60.0, 200.0, 90.0),
            raw_box("   ", 0.99, 10.0, 110.0, 200.0, 140.0),
            raw_box("高信頼", 0.92, 10.0, 160.0, 200.0, 190.0),
        ];
        let (sorted, vertical) = filter_and_sort_lines(lines, 0.5);
        assert!(!vertical);
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["境界一致", "高信頼"]);
    }

    #[test]
    fn horizontal_same_row_and_multi_row_sort_top_to_bottom_left_to_right() {
        let lines = vec![
            raw_box("2行目", 0.9, 50.0, 120.0, 320.0, 150.0),
            raw_box("1行目右", 0.9, 200.0, 52.0, 340.0, 82.0),
            raw_box("1行目左", 0.9, 50.0, 50.0, 180.0, 80.0),
        ];
        let (sorted, vertical) = filter_and_sort_lines(lines, 0.5);
        assert!(!vertical);
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["1行目左", "1行目右", "2行目"]);
    }

    #[test]
    fn horizontal_mixed_heading_and_body_rows_do_not_merge() {
        // Large display title ("社会", h=140) must not cause two distinct
        // stacked body lines (h=24, gap=8) to merge into one row band.
        let lines = vec![
            raw_box("社会", 1.0, 200.0, 100.0, 460.0, 240.0),
            raw_box("1. 注意事項の一行目", 0.99, 80.0, 300.0, 520.0, 324.0),
            raw_box("2. 注意事項の二行目", 0.99, 70.0, 332.0, 520.0, 356.0),
        ];
        let (sorted, vertical) = filter_and_sort_lines(lines, 0.5);
        assert!(!vertical);
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["社会", "1. 注意事項の一行目", "2. 注意事項の二行目"]
        );
    }

    #[test]
    fn horizontal_two_column_layout_reads_header_then_left_col_then_right_col() {
        let lines = vec![
            raw_box("右段2", 0.9, 320.0, 160.0, 520.0, 185.0),
            raw_box("左段2", 0.9, 40.0, 160.0, 240.0, 185.0),
            raw_box("タイトル見出し", 0.95, 40.0, 40.0, 520.0, 75.0),
            raw_box("右段1", 0.9, 320.0, 110.0, 520.0, 135.0),
            raw_box("左段1", 0.9, 40.0, 110.0, 240.0, 135.0),
        ];
        let (sorted, vertical) = filter_and_sort_lines(lines, 0.5);
        assert!(!vertical);
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["タイトル見出し", "左段1", "左段2", "右段1", "右段2"]
        );
    }

    #[test]
    fn horizontal_multicolumn_does_not_put_bottom_left_page_number_first() {
        let lines = vec![
            raw_box("2", 1.0, 20.0, 520.0, 35.0, 545.0),
            raw_box("左段1行目", 0.98, 100.0, 100.0, 340.0, 125.0),
            raw_box("左段2行目", 0.98, 100.0, 150.0, 340.0, 175.0),
            raw_box("右段1行目", 0.98, 420.0, 100.0, 660.0, 125.0),
            raw_box("右段2行目", 0.98, 420.0, 150.0, 660.0, 175.0),
        ];
        let (sorted, vertical) = filter_and_sort_lines(lines, 0.5);
        assert!(!vertical);
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["左段1行目", "左段2行目", "右段1行目", "右段2行目", "2"]
        );
    }

    #[test]
    fn vertical_japanese_columns_sort_right_to_left_then_top_to_bottom() {
        let lines = vec![
            // Left column (read 3rd)
            raw_box("左列下", 0.9, 80.0, 280.0, 115.0, 480.0),
            raw_box("左列上", 0.9, 82.0, 60.0, 116.0, 240.0),
            // Right column (read 1st)
            raw_box("右列下", 0.9, 420.0, 270.0, 455.0, 470.0),
            raw_box("右列上", 0.9, 422.0, 60.0, 456.0, 240.0),
            // Middle column (read 2nd)
            raw_box("中列全文", 0.9, 250.0, 60.0, 285.0, 460.0),
        ];
        let (sorted, vertical) = filter_and_sort_lines(lines, 0.5);
        assert!(
            vertical,
            "tall multi-char boxes must be classified as vertical layout"
        );
        assert!(sorted.iter().all(|l| l.vertical));
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["右列上", "右列下", "中列全文", "左列上", "左列下"]
        );
    }

    #[test]
    fn filters_horizontal_furigana_but_keeps_short_body_and_punctuation() {
        let lines = vec![
            // Tiny furigana directly above body line (h=14 vs body h=30)
            raw_box("かんとう", 0.97, 160.0, 82.0, 240.0, 96.0),
            raw_box(
                "秋田竿燈まつり（8月3日～6日）",
                0.99,
                100.0,
                100.0,
                600.0,
                130.0,
            ),
            // Normal-size short kana-only tail with punctuation must NEVER be dropped
            raw_box("ひとつです。", 1.0, 100.0, 150.0, 260.0, 180.0),
            // Normal-size kana-only body line must NEVER be dropped
            raw_box("ひらがな本文", 0.99, 100.0, 200.0, 300.0, 230.0),
            // Small annotation containing digit/kanji must NEVER be dropped
            raw_box("注1", 0.85, 100.0, 236.0, 140.0, 252.0),
            raw_box(
                "次の文章を読んで答えなさい。",
                1.0,
                100.0,
                260.0,
                560.0,
                290.0,
            ),
        ];
        let (sorted, vertical) = filter_and_sort_lines(lines, 0.5);
        assert!(!vertical);
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "秋田竿燈まつり（8月3日～6日）",
                "ひとつです。",
                "ひらがな本文",
                "注1",
                "次の文章を読んで答えなさい。",
            ]
        );
    }

    #[test]
    fn filters_vertical_furigana_on_right_side_of_column() {
        let lines = vec![
            // Right column (body w=32) + tiny ruby right beside it (w=15)
            raw_box("しえん", 0.98, 434.0, 120.0, 449.0, 210.0),
            raw_box(
                "国際連合ルワンダ支援団の総司令官だった",
                0.97,
                400.0,
                60.0,
                432.0,
                760.0,
            ),
            // Next column (body w=32) + tiny ruby
            raw_box("かたむ", 0.94, 334.0, 310.0, 349.0, 390.0),
            raw_box(
                "助けを求める声に耳を傾けることができな",
                0.97,
                300.0,
                60.0,
                332.0,
                760.0,
            ),
            // Normal-width kana-only short column must NOT be dropped
            raw_box("かった", 0.96, 200.0, 60.0, 232.0, 170.0),
        ];
        let (sorted, vertical) = filter_and_sort_lines(lines, 0.5);
        assert!(vertical);
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "国際連合ルワンダ支援団の総司令官だった",
                "助けを求める声に耳を傾けることができな",
                "かった",
            ]
        );
    }

    #[test]
    fn normalizes_simplified_chinese_kanji_in_pipeline() {
        let lines = vec![
            raw_box("满点", 0.84, 100.0, 100.0, 200.0, 130.0),
            raw_box("50点", 1.0, 220.0, 100.0, 320.0, 130.0),
        ];
        let (sorted, _) = filter_and_sort_lines(lines, 0.5);
        let texts: Vec<&str> = sorted.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["満点", "50点"]);
    }
}
