//! Confidence filtering, vertical/horizontal text orientation classification,
//! and Japanese-aware reading-order sorting (horizontal multi-column & vertical right-to-left).

use std::cmp::Ordering;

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
    /// Exterior polygon vertices in image px.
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

/// Filter out empty / low-confidence lines (`confidence < min_score`) and sort the survivors
/// into natural Japanese reading order.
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
                    text: raw.text,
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

    if page_vertical {
        sort_vertical_layout(&mut measured);
    } else {
        sort_horizontal_layout(&mut measured);
    }

    let sorted = measured.into_iter().map(|m| m.line).collect();
    (sorted, page_vertical)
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

/// Sort horizontal lines within a single flow: group into horizontal row bands Top -> Bottom,
/// then Left -> Right within each row band.
fn sort_horizontal_rows(lines: &mut Vec<MeasuredLine>) {
    if lines.len() <= 1 {
        return;
    }
    let avg_height = lines.iter().map(|l| l.height).sum::<f64>() / (lines.len() as f64);
    lines.sort_by(|a, b| cmp_f64(a.cy, b.cy));

    let mut rows: Vec<(f64, Vec<MeasuredLine>)> = Vec::new();
    for item in lines.drain(..) {
        let tol = (0.5 * item.height).max(0.45 * avg_height);
        if let Some((row_cy, row_items)) = rows
            .iter_mut()
            .find(|(row_cy, _)| (*row_cy - item.cy).abs() <= tol)
        {
            let n = row_items.len() as f64;
            *row_cy = (*row_cy * n + item.cy) / (n + 1.0);
            row_items.push(item);
        } else {
            rows.push((item.cy, vec![item]));
        }
    }

    rows.sort_by(|a, b| cmp_f64(a.0, b.0));
    for (_, mut row_items) in rows {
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
    let mut clusters: Vec<(f64, f64, Vec<MeasuredLine>)> = Vec::new();
    let min_col_gap = avg_height * 1.0;

    for item in candidates {
        if let Some(last) = clusters.last_mut()
            && item.min_x <= last.1 + min_col_gap
        {
            last.1 = last.1.max(item.max_x);
            last.2.push(item);
        } else {
            clusters.push((item.min_x, item.max_x, vec![item]));
        }
    }

    // Require at least 2 disjoint column clusters, each having >= 2 distinct vertical rows!
    if clusters.len() < 2 {
        return None;
    }
    let multi_row_clusters = clusters
        .iter()
        .filter(|(_, _, items)| count_distinct_rows(items, avg_height) >= 2)
        .count();
    if multi_row_clusters < 2 {
        return None;
    }

    let cols_min_y = clusters
        .iter()
        .flat_map(|(_, _, items)| items.iter().map(|i| i.min_y))
        .fold(f64::INFINITY, f64::min);
    let cols_max_y = clusters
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

    sort_horizontal_rows(&mut headers);
    sort_horizontal_rows(&mut footers);

    let mut out = Vec::with_capacity(lines.len());
    out.extend(headers);
    for (_, _, mut col_items) in clusters {
        sort_horizontal_rows(&mut col_items);
        out.extend(col_items);
    }
    out.extend(footers);
    Some(out)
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
}
