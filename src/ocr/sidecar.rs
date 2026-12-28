//! Structured Markdown / HTML OCR sidecar formatting and non-destructive writing.
//!
//! Sidecars are supplementary text derived only from the existing OCR line
//! result. They never modify the source PDF, image XObjects, or OCR JSON.
//! Low-confidence lines, table-like numeric grids, and math/garbled ASCII
//! lines are conservatively omitted with a visible warning instead of being
//! normalized into authoritative-looking text.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::safe_fs::{OutputBackup, StagedFile};
use crate::{PdfukeiError, Result};

use super::{OcrDocumentResult, OcrPageResult, OcrTextLine};

/// Minimum confidence for prose lines in the sidecar.
pub const SIDECAR_MIN_CONFIDENCE: f64 = 0.85;
/// Pure numeric equations at or above this confidence are kept as text.
pub const SIDECAR_NUMERIC_EQUATION_MIN_CONFIDENCE: f64 = 0.95;

const SIDECAR_NOTE: &str = "注記: この sidecar は原本 PDF の OCR 補助テキストです。ルビ・色・図版・レイアウト装飾は含みません。正式な表示は原本 PDF を確認してください。";

/// Shared suffix of the Markdown/HTML warnings for omitted uncertain lines.
fn uncertain_lines_notice(uncertain: usize) -> String {
    format!(
        "表・数式・低信頼度など不確実な OCR 行 {uncertain} 件を省略しました（原本画像を確認してください）。"
    )
}

/// Rendered sidecar text for one OCR document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrSidecar {
    pub markdown: String,
    pub html: String,
    pub kept_lines: usize,
    pub uncertain_lines: usize,
}

/// Pair of sidecar output paths for one input PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarPaths {
    pub directory: PathBuf,
    pub markdown: PathBuf,
    pub html: PathBuf,
}

#[derive(Debug, Clone, Copy)]
struct BBox {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl BBox {
    fn height(self) -> f64 {
        (self.max_y - self.min_y).max(0.0)
    }
    fn center_x(self) -> f64 {
        0.5 * (self.min_x + self.max_x)
    }
    fn center_y(self) -> f64 {
        0.5 * (self.min_y + self.max_y)
    }
}

#[derive(Debug, Clone)]
struct EvaluatedLine {
    text: String,
    vertical: bool,
    bbox: Option<BBox>,
    short_numeric_cell: bool,
    uncertain: bool,
}

#[derive(Debug, Clone)]
struct ParagraphLine {
    text: String,
    bbox: Option<BBox>,
}

#[derive(Debug, Clone)]
enum Block {
    Heading(String),
    Paragraph {
        lines: Vec<ParagraphLine>,
        vertical: bool,
    },
}

fn finite_bbox(line: &OcrTextLine) -> Option<BBox> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for [x, y] in line.quad {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return None;
    }
    Some(BBox {
        min_x,
        min_y,
        max_x,
        max_y,
    })
}

fn normalize_line_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        match ch {
            '\r' | '\n' => out.push(' '),
            c if c.is_control() && c != '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out.trim().to_string()
}

fn has_japanese(text: &str) -> bool {
    text.chars().any(|c| {
        let cp = c as u32;
        (0x3040..=0x30ff).contains(&cp)
            || (0x3400..=0x4dbf).contains(&cp)
            || (0x4e00..=0x9fff).contains(&cp)
            || (0xff66..=0xff9d).contains(&cp)
    })
}

fn is_short_numeric_cell(text: &str) -> bool {
    let mut count = 0usize;
    for ch in text.chars() {
        if !ch.is_ascii_digit() {
            return false;
        }
        count += 1;
        if count > 3 {
            return false;
        }
    }
    count > 0
}

fn is_numeric_equation(text: &str) -> bool {
    let mut has_digit = false;
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            has_digit = true;
        } else if !matches!(ch, '+' | '-' | '*' | '/' | '=' | '(' | ')' | '.' | ' ') {
            return false;
        }
    }
    has_digit
}

fn has_math_risk(text: &str) -> bool {
    if text.contains('\\') {
        return true;
    }
    if has_japanese(text) {
        return false;
    }
    // Lines carrying HTML-special characters are kept so the formatter can
    // escape and display them instead of silently dropping the source text.
    if text.contains(['<', '>', '&']) {
        return false;
    }
    text.chars().any(|c| {
        c.is_ascii_alphabetic()
            || matches!(
                c,
                '=' | '+'
                    | '-'
                    | '*'
                    | '/'
                    | '^'
                    | '<'
                    | '>'
                    | '{'
                    | '}'
                    | '['
                    | ']'
                    | '('
                    | ')'
                    | '_'
                    | '~'
                    | '$'
                    | '%'
                    | '#'
                    | '&'
                    | '|'
                    | ':'
            )
    })
}

fn cluster_count(mut values: Vec<f64>, tolerance: f64) -> usize {
    if values.is_empty() {
        return 0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut count = 1usize;
    let mut last = values[0];
    for value in values.into_iter().skip(1) {
        if value - last > tolerance {
            count += 1;
            last = value;
        }
    }
    count
}

fn is_numeric_grid(page: &OcrPageResult, lines: &[EvaluatedLine]) -> bool {
    let cells: Vec<(f64, f64)> = lines
        .iter()
        .filter(|line| line.short_numeric_cell)
        .filter_map(|line| line.bbox.map(|b| (b.center_x(), b.center_y())))
        .collect();
    if cells.len() < 6 {
        return false;
    }
    let page_w = f64::from(page.image_width_px);
    let page_h = f64::from(page.image_height_px);
    // When page pixel dimensions are known, normalize cell centers by them and
    // use a fixed normalized tolerance; otherwise keep raw coordinates and scale
    // the tolerance by the largest absolute coordinate.
    let normalized = page_w > 0.0 && page_h > 0.0;
    let (sx, sy) = if normalized {
        (page_w, page_h)
    } else {
        (1.0, 1.0)
    };
    let xs: Vec<f64> = cells.iter().map(|(x, _)| x / sx).collect();
    let ys: Vec<f64> = cells.iter().map(|(_, y)| y / sy).collect();
    let tolerance = if normalized {
        0.025
    } else {
        let max_span = xs
            .iter()
            .chain(ys.iter())
            .map(|v| v.abs())
            .fold(1.0_f64, f64::max);
        max_span * 0.025
    };
    let rows = cluster_count(ys, tolerance);
    let cols = cluster_count(xs, tolerance);
    rows >= 3 && cols >= 3
}

fn evaluate_page(page: &OcrPageResult) -> Vec<EvaluatedLine> {
    let mut lines: Vec<EvaluatedLine> = page
        .lines
        .iter()
        .filter_map(|line| {
            let text = normalize_line_text(&line.text);
            if text.is_empty() {
                return None;
            }
            let confidence = line.confidence;
            let low_conf = !confidence.is_finite() || confidence < SIDECAR_MIN_CONFIDENCE;
            let numeric_cell = is_short_numeric_cell(&text);
            let numeric_safe = is_numeric_equation(&text)
                && confidence.is_finite()
                && confidence >= SIDECAR_NUMERIC_EQUATION_MIN_CONFIDENCE;
            let math_risk = has_math_risk(&text) && !numeric_safe;
            Some(EvaluatedLine {
                uncertain: low_conf || math_risk,
                text,
                vertical: line.vertical,
                bbox: finite_bbox(line),
                short_numeric_cell: numeric_cell,
            })
        })
        .collect();
    if is_numeric_grid(page, &lines) {
        for line in &mut lines {
            if line.short_numeric_cell {
                line.uncertain = true;
            }
        }
    }
    lines
}

/// Escape the characters shared by HTML and Markdown output.
/// Returns `true` when `ch` was a shared escapable character.
fn push_common_escape(out: &mut String, ch: char) -> bool {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        _ => return false,
    }
    true
}

/// Neutralise URL-looking text so sidecars never render external links or
/// absolute local URLs as clickable/autolink targets.
fn neutralize_url_scheme(escaped: String) -> String {
    escaped.replace("://", "&#58;//")
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if push_common_escape(&mut out, ch) {
            continue;
        }
        match ch {
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    neutralize_url_scheme(out)
}

fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if push_common_escape(&mut out, ch) {
            continue;
        }
        match ch {
            '\\' => out.push_str("\\\\"),
            '`' => out.push_str("\\`"),
            '*' => out.push_str("\\*"),
            '_' => out.push_str("\\_"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '#' => out.push_str("\\#"),
            '|' => out.push_str("\\|"),
            '~' => out.push_str("\\~"),
            '$' => out.push_str("\\$"),
            '!' => out.push_str("\\!"),
            _ => out.push(ch),
        }
    }
    neutralize_url_scheme(out)
}

fn median_height(lines: &[EvaluatedLine]) -> f64 {
    let mut heights: Vec<f64> = lines
        .iter()
        .filter_map(|line| line.bbox.map(BBox::height))
        .filter(|h| h.is_finite() && *h > 0.0)
        .collect();
    if heights.is_empty() {
        return 0.0;
    }
    heights.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    heights[heights.len() / 2]
}

fn heading_index(page: &OcrPageResult, kept: &[EvaluatedLine], median_h: f64) -> Option<usize> {
    let line = kept.first()?;
    if line.vertical || median_h <= 0.0 {
        return None;
    }
    let bbox = line.bbox?;
    if bbox.height() <= median_h * 1.15 {
        return None;
    }
    let page_h = f64::from(page.image_height_px);
    let near_top = page_h <= 0.0 || bbox.min_y <= page_h * 0.15;
    near_top.then_some(0)
}

fn can_join(previous: &Block, line: &EvaluatedLine, median_h: f64) -> bool {
    let Block::Paragraph { lines, vertical } = previous else {
        return false;
    };
    if *vertical != line.vertical {
        return false;
    }
    if line.vertical {
        return true;
    }
    let (Some(prev), Some(bbox)) = (lines.last().and_then(|l| l.bbox), line.bbox) else {
        return false;
    };
    if median_h <= 0.0 {
        return true;
    }
    bbox.min_y - prev.max_y <= median_h * 0.9
}

fn build_blocks(page: &OcrPageResult, kept: &[EvaluatedLine]) -> Vec<Block> {
    let median_h = median_height(kept);
    let heading_idx = heading_index(page, kept, median_h);
    let mut blocks: Vec<Block> = Vec::new();
    for (idx, line) in kept.iter().enumerate() {
        if Some(idx) == heading_idx {
            blocks.push(Block::Heading(line.text.clone()));
            continue;
        }
        let join = blocks
            .last()
            .is_some_and(|prev| can_join(prev, line, median_h));
        if join {
            if let Some(Block::Paragraph { lines, .. }) = blocks.last_mut() {
                lines.push(ParagraphLine {
                    text: line.text.clone(),
                    bbox: line.bbox,
                });
            }
        } else {
            blocks.push(Block::Paragraph {
                lines: vec![ParagraphLine {
                    text: line.text.clone(),
                    bbox: line.bbox,
                }],
                vertical: line.vertical,
            });
        }
    }
    blocks
}

fn has_vertical_block(blocks: &[Block]) -> bool {
    blocks
        .iter()
        .any(|block| matches!(block, Block::Paragraph { vertical: true, .. }))
}

fn markdown_paragraph_lines(lines: &[ParagraphLine]) -> String {
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push_str("  \n");
        }
        out.push_str(&escape_markdown(&line.text));
    }
    out
}

fn format_page_markdown(
    page: &OcrPageResult,
    blocks: &[Block],
    uncertain: usize,
    out: &mut String,
) {
    let _ = writeln!(
        out,
        "<!-- output page {} (source input page {}) -->",
        page.output_page_number, page.source_input_page
    );
    let wrap_vertical = page.vertical_layout && !has_vertical_block(blocks);
    if wrap_vertical {
        let _ = writeln!(
            out,
            "<div data-layout=\"vertical\" data-writing-mode=\"vertical-rl\">"
        );
    }
    for block in blocks {
        match block {
            Block::Heading(text) => {
                let _ = writeln!(out, "# {}", escape_markdown(text));
                let _ = writeln!(out);
            }
            Block::Paragraph { lines, vertical } if *vertical => {
                let _ = writeln!(out, "<div data-writing-mode=\"vertical-rl\">");
                let _ = writeln!(out, "{}", markdown_paragraph_lines(lines));
                let _ = writeln!(out, "</div>");
                let _ = writeln!(out);
            }
            Block::Paragraph { lines, .. } => {
                let _ = writeln!(out, "{}", markdown_paragraph_lines(lines));
                let _ = writeln!(out);
            }
        }
    }
    if wrap_vertical {
        let _ = writeln!(out, "</div>");
        let _ = writeln!(out);
    }
    if uncertain > 0 {
        let _ = writeln!(out, "> **⚠ 要確認**: {}", uncertain_lines_notice(uncertain));
        let _ = writeln!(out);
    }
}

fn html_paragraph(lines: &[ParagraphLine]) -> String {
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push_str("<br>\n");
        }
        out.push_str(&escape_html(&line.text));
    }
    out
}

fn format_page_html(page: &OcrPageResult, blocks: &[Block], uncertain: usize, out: &mut String) {
    let layout = if page.vertical_layout {
        "vertical"
    } else {
        "horizontal"
    };
    let _ = write!(
        out,
        "<article lang=\"ja\" data-layout=\"{layout}\" data-sidecar=\"supplementary\" data-output-page=\"{}\" data-source-page=\"{}\"",
        page.output_page_number, page.source_input_page
    );
    if page.vertical_layout {
        let _ = write!(out, " data-writing-mode=\"vertical-rl\"");
    }
    let _ = writeln!(out, ">");
    for block in blocks {
        match block {
            Block::Heading(text) => {
                let _ = writeln!(out, "<h1>{}</h1>", escape_html(text));
            }
            Block::Paragraph { lines, vertical } if *vertical => {
                let _ = writeln!(
                    out,
                    "<div class=\"ocr-vertical\" data-writing-mode=\"vertical-rl\">"
                );
                for line in lines {
                    let _ = writeln!(
                        out,
                        "<p class=\"ocr-vertical-column\">{}</p>",
                        escape_html(&line.text)
                    );
                }
                let _ = writeln!(out, "</div>");
            }
            Block::Paragraph { lines, .. } => {
                let _ = writeln!(out, "<p>{}</p>", html_paragraph(lines));
            }
        }
    }
    if uncertain > 0 {
        let _ = writeln!(
            out,
            "<aside class=\"ocr-uncertain\" role=\"note\">{}</aside>",
            uncertain_lines_notice(uncertain)
        );
    }
    let _ = writeln!(out, "</article>");
}

/// Render deterministic Markdown and HTML sidecars from an OCR document result.
pub fn format_ocr_sidecar(ocr: &OcrDocumentResult) -> OcrSidecar {
    let mut markdown = String::new();
    let _ = writeln!(
        markdown,
        "<!-- pdfukei OCR sidecar: supplementary to the original PDF (not authoritative) -->"
    );
    let _ = writeln!(markdown, "> {SIDECAR_NOTE}");
    let _ = writeln!(markdown);

    let mut html = String::new();
    html.push_str("<!doctype html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>OCR補助テキスト</title>\n</head>\n<body>\n");
    let _ = writeln!(
        html,
        "<aside class=\"ocr-note\" role=\"note\">{}</aside>",
        escape_html(SIDECAR_NOTE)
    );
    html.push_str("<main>\n");

    let mut kept_total = 0usize;
    let mut uncertain_total = 0usize;
    for page in &ocr.pages {
        let evaluated = evaluate_page(page);
        let uncertain = evaluated.iter().filter(|line| line.uncertain).count();
        let kept: Vec<EvaluatedLine> = evaluated
            .into_iter()
            .filter(|line| !line.uncertain)
            .collect();
        kept_total += kept.len();
        uncertain_total += uncertain;
        let blocks = build_blocks(page, &kept);
        format_page_markdown(page, &blocks, uncertain, &mut markdown);
        format_page_html(page, &blocks, uncertain, &mut html);
    }
    html.push_str("</main>\n</body>\n</html>\n");
    OcrSidecar {
        markdown,
        html,
        kept_lines: kept_total,
        uncertain_lines: uncertain_total,
    }
}

/// Resolve `<dir>/<input-stem>.md` and `<dir>/<input-stem>.html`.
pub fn sidecar_paths(input: &Path, dir: &Path) -> SidecarPaths {
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "output".to_string());
    SidecarPaths {
        directory: dir.to_path_buf(),
        markdown: dir.join(format!("{stem}.md")),
        html: dir.join(format!("{stem}.html")),
    }
}

/// Enforce the sidecar output policy without creating files or directories.
///
/// Shared by preflight validation, staging, and commit so every public path
/// applies the same checks and error precedence: destination directory shape,
/// `path == input` (`OutputSameAsInput`), directory targets, then overwrite.
pub fn validate_sidecar_targets(
    input: Option<&Path>,
    paths: &SidecarPaths,
    force: bool,
) -> Result<()> {
    if paths.directory.as_os_str().is_empty() {
        return Err(PdfukeiError::Sidecar(
            "sidecar output directory must not be empty".to_string(),
        ));
    }
    if paths.directory.exists() && !paths.directory.is_dir() {
        return Err(PdfukeiError::Sidecar(format!(
            "sidecar output path '{}' is not a directory",
            paths.directory.display()
        )));
    }
    for path in [&paths.markdown, &paths.html] {
        if input.is_some_and(|input| path == input) {
            return Err(PdfukeiError::OutputSameAsInput { path: path.clone() });
        }
        if path.exists() {
            if path.is_dir() {
                return Err(PdfukeiError::Sidecar(format!(
                    "sidecar output path '{}' is a directory",
                    path.display()
                )));
            }
            if !force {
                return Err(PdfukeiError::OutputExists { path: path.clone() });
            }
        }
    }
    Ok(())
}

/// Validate the sidecar destination before any PDF is written.
///
/// Pure check: creates no directories or files. Existing sidecars are refused
/// unless `force` is set, matching the normal output overwrite policy.
pub fn validate_sidecar_output(input: &Path, dir: &Path, force: bool) -> Result<SidecarPaths> {
    let paths = sidecar_paths(input, dir);
    validate_sidecar_targets(Some(input), &paths, force)?;
    Ok(paths)
}

/// Sidecar files staged as private temp files before the PDF commit.
///
/// Dropping an uncommitted staging removes all temp files; call [`commit`]
/// only after the PDF save succeeds so a failed save leaves no sidecars.
#[derive(Debug)]
pub struct StagedSidecar {
    input: Option<PathBuf>,
    paths: SidecarPaths,
    markdown: StagedFile,
    html: StagedFile,
}

impl StagedSidecar {
    /// Write both sidecar payloads to hidden temp files in the destination dir.
    pub fn stage(
        input: Option<&Path>,
        paths: &SidecarPaths,
        content: &OcrSidecar,
        force: bool,
    ) -> Result<Self> {
        validate_sidecar_targets(input, paths, force)?;
        std::fs::create_dir_all(&paths.directory).map_err(|source| {
            PdfukeiError::Sidecar(format!(
                "failed to create sidecar directory '{}': {source}",
                paths.directory.display()
            ))
        })?;
        let markdown = write_temp_payload(&paths.markdown, &content.markdown)?;
        let html = write_temp_payload(&paths.html, &content.html)?;
        Ok(Self {
            input: input.map(Path::to_path_buf),
            paths: paths.clone(),
            markdown,
            html,
        })
    }

    /// Atomically publish both staged sidecars to their final paths.
    ///
    /// Existing sidecars are backed up first so a failure while publishing the
    /// second file restores the first instead of leaving a mixed pair.
    pub fn commit(self, force: bool) -> Result<()> {
        validate_sidecar_targets(self.input.as_deref(), &self.paths, force)?;
        let md_backup = OutputBackup::capture(&self.paths.markdown)
            .map_err(|source| PdfukeiError::Sidecar(source.to_string()))?;
        let html_backup = OutputBackup::capture(&self.paths.html)
            .map_err(|source| PdfukeiError::Sidecar(source.to_string()))?;
        let StagedSidecar {
            paths,
            markdown,
            html,
            ..
        } = self;
        let mut publish_error = None;
        for (target, staged) in [(&paths.markdown, markdown), (&paths.html, html)] {
            if let Err(source) = staged.commit() {
                publish_error = Some((target, source));
                break;
            }
        }
        if let Some((target, source)) = publish_error {
            // Dropping the backups restores any already-published first file.
            drop(md_backup);
            drop(html_backup);
            return Err(PdfukeiError::Sidecar(format!(
                "failed to publish sidecar '{}': {source}",
                target.display()
            )));
        }
        md_backup.discard();
        html_backup.discard();
        Ok(())
    }
}

fn write_temp_payload(target: &Path, content: &str) -> Result<StagedFile> {
    let (staged, mut file) = StagedFile::create(target, "tmp-sidecar").map_err(|source| {
        PdfukeiError::Sidecar(format!(
            "failed to create sidecar temp file for '{}': {source}",
            target.display()
        ))
    })?;
    let write_result = StagedFile::write_all_and_flush(&mut file, content.as_bytes());
    drop(file);
    if let Err(source) = write_result {
        return Err(PdfukeiError::Sidecar(format!(
            "failed to write sidecar temp file for '{}': {source}",
            target.display()
        )));
    }
    Ok(staged)
}

/// Convenience helper: stage and immediately commit both sidecar files.
pub fn write_sidecar_files(
    input: Option<&Path>,
    paths: &SidecarPaths,
    content: &OcrSidecar,
    force: bool,
) -> Result<()> {
    StagedSidecar::stage(input, paths, content, force)?.commit(force)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::PdfRect;
    use crate::ocr::model_store::OcrModelSource;

    fn line(
        text: &str,
        confidence: f64,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        vertical: bool,
    ) -> OcrTextLine {
        OcrTextLine {
            text: text.to_string(),
            confidence,
            vertical,
            quad: [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
            polygon: vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
        }
    }

    fn page(lines: Vec<OcrTextLine>, vertical_layout: bool) -> OcrPageResult {
        OcrPageResult {
            output_page_number: 1,
            source_input_page: 1,
            image_width_px: 1000,
            image_height_px: 1000,
            crop_box: PdfRect::new(0.0, 0.0, 1000.0, 1000.0),
            rotation_degrees: 0,
            vertical_layout,
            lines,
        }
    }

    fn doc(pages: Vec<OcrPageResult>) -> OcrDocumentResult {
        OcrDocumentResult {
            engine: "orono-tiny".to_string(),
            model: "tiny".to_string(),
            model_source: OcrModelSource::ExplicitDir,
            min_score: 0.5,
            total_lines: pages.iter().map(|p| p.lines.len()).sum(),
            pages,
        }
    }

    #[test]
    fn renders_heading_paragraph_order_and_vertical_layout_markers() {
        let d = doc(vec![
            page(
                vec![
                    line(
                        "ぼやけたスキャンのOCR評価",
                        0.99,
                        100.0,
                        20.0,
                        800.0,
                        80.0,
                        false,
                    ),
                    line("あおいそらのしたに", 0.99, 100.0, 150.0, 500.0, 40.0, false),
                    line("しろいくもがうかぶ", 0.99, 100.0, 195.0, 500.0, 40.0, false),
                    line("あかいもじです", 0.99, 100.0, 700.0, 300.0, 40.0, false),
                ],
                false,
            ),
            page(
                vec![
                    line("ぼやけたもじを", 0.99, 800.0, 50.0, 50.0, 300.0, true),
                    line("たてがきでよむ", 0.98, 700.0, 50.0, 50.0, 300.0, true),
                ],
                true,
            ),
        ]);
        let out = format_ocr_sidecar(&d);
        assert_eq!(out.kept_lines, 6);
        assert_eq!(out.uncertain_lines, 0);
        assert!(out.markdown.contains("# ぼやけたスキャンのOCR評価"));
        assert!(out.markdown.contains("> 注記:"));
        let p1 = out.markdown.find("あおいそらのしたに").unwrap();
        let p2 = out.markdown.find("しろいくもがうかぶ").unwrap();
        let p3 = out.markdown.find("あかいもじです").unwrap();
        assert!(p1 < p2 && p2 < p3);
        assert!(
            out.markdown
                .contains("<div data-writing-mode=\"vertical-rl\">")
        );
        // Paragraph break: lines 2 and 3 join, line 4 starts a new paragraph.
        assert!(
            out.markdown
                .contains("あおいそらのしたに  \nしろいくもがうかぶ\n\nあかいもじです")
        );
        assert!(out.html.contains("data-layout=\"horizontal\""));
        assert!(out.html.contains("data-layout=\"vertical\""));
        assert!(out.html.contains("data-writing-mode=\"vertical-rl\""));
        assert!(out.html.contains("<h1>ぼやけたスキャンのOCR評価</h1>"));
        assert!(
            out.html
                .contains("<p>あおいそらのしたに<br>\nしろいくもがうかぶ</p>")
        );
        assert!(out.html.contains("<p class=\"ocr-vertical-column\">ぼやけたもじを</p>\n<p class=\"ocr-vertical-column\">たてがきでよむ</p>"));
    }

    #[test]
    fn vertical_layout_without_vertical_line_flags_still_marks_vertical() {
        let out = format_ocr_sidecar(&doc(vec![page(
            vec![line(
                "よこむきと判定された行",
                0.99,
                100.0,
                100.0,
                300.0,
                40.0,
                false,
            )],
            true,
        )]));
        assert!(out.markdown.contains("data-layout=\"vertical\""));
        assert!(out.markdown.contains("data-writing-mode=\"vertical-rl\""));
        assert!(out.html.contains("data-layout=\"vertical\""));
        assert!(out.html.contains("data-writing-mode=\"vertical-rl\""));
    }

    #[test]
    fn omits_low_confidence_grid_and_math_with_warning_but_keeps_numeric_equation() {
        let mut lines = Vec::new();
        for r in 0..3 {
            for c in 0..3 {
                lines.push(line(
                    &format!("{}{}", r + 1, c + 1),
                    1.0,
                    50.0 + c as f64 * 220.0,
                    50.0 + r as f64 * 110.0,
                    160.0,
                    50.0,
                    false,
                ));
            }
        }
        lines.push(line("x+y=10", 0.99, 50.0, 500.0, 300.0, 40.0, false));
        lines.push(line("a/b+c", 0.98, 50.0, 560.0, 300.0, 40.0, false));
        lines.push(line("\\frac{a}{b}", 0.99, 50.0, 620.0, 300.0, 40.0, false));
        lines.push(line(
            "123 + 456 = 579",
            0.99,
            50.0,
            700.0,
            500.0,
            40.0,
            false,
        ));
        lines.push(line(
            "123 + 456 = 580",
            0.94,
            50.0,
            740.0,
            500.0,
            40.0,
            false,
        ));
        lines.push(line("みにくい", 0.60, 50.0, 780.0, 300.0, 40.0, false));
        lines.push(line("ふつうの本文", 0.99, 50.0, 850.0, 300.0, 40.0, false));
        let out = format_ocr_sidecar(&doc(vec![page(lines, false)]));
        assert!(out.markdown.contains("ふつうの本文"));
        assert!(out.markdown.contains("123 + 456 = 579"));
        assert!(!out.markdown.contains("x+y=10"));
        assert!(!out.markdown.contains("a/b+c"));
        assert!(!out.markdown.contains("frac"));
        assert!(!out.markdown.contains("みにくい"));
        assert!(!out.markdown.contains("580"));
        assert!(!out.markdown.contains("11"));
        assert!(out.markdown.contains("不確実な OCR 行 14 件を省略"));
        assert!(
            out.html
                .contains("<aside class=\"ocr-uncertain\" role=\"note\">")
        );
        assert!(out.markdown.contains("原本 PDF"));
        assert!(out.html.contains("原本 PDF"));
    }

    #[test]
    fn escapes_html_and_neutralises_links_and_scripts() {
        let out = format_ocr_sidecar(&doc(vec![page(
            vec![
                line(
                    "本文<script>alert('x')</script>&\"",
                    0.99,
                    50.0,
                    50.0,
                    800.0,
                    40.0,
                    false,
                ),
                line(
                    "参考 https://example.com/a?b=1 と file:///Users/x",
                    0.99,
                    50.0,
                    120.0,
                    800.0,
                    40.0,
                    false,
                ),
                line(
                    "<script>alert(1)</script>",
                    0.99,
                    50.0,
                    190.0,
                    800.0,
                    40.0,
                    false,
                ),
            ],
            false,
        )]));
        assert!(!out.html.contains("<script"));
        assert!(out.html.contains("&lt;script&gt;"));
        assert!(out.html.contains("&amp;"));
        assert!(!out.html.contains("https://"));
        assert!(!out.html.contains("file:///"));
        assert!(!out.markdown.contains("<script"));
        assert!(!out.markdown.contains("https://"));
        assert!(!out.markdown.contains("file:///"));
        assert!(out.html.contains("&#58;//"));
    }

    #[test]
    fn handles_empty_nan_nonfinite_and_huge_inputs_safely() {
        let out0 = format_ocr_sidecar(&doc(vec![]));
        assert!(out0.markdown.contains("> 注記:"));
        assert!(out0.html.contains("<main>"));
        assert_eq!(out0.kept_lines, 0);
        assert_eq!(out0.uncertain_lines, 0);

        let mut bad = line("ふつう", f64::NAN, 1.0, 1.0, 100.0, 20.0, false);
        let mut huge = line("おおきい", 0.99, 1e300, 1e300, 1e300, 1e300, false);
        huge.quad[0][0] = f64::NAN;
        bad.confidence = f64::INFINITY;
        let out = format_ocr_sidecar(&doc(vec![page(
            vec![bad, huge, line("", 0.99, 0.0, 0.0, 1.0, 1.0, false)],
            false,
        )]));
        assert_eq!(out.kept_lines, 1);
        assert_eq!(out.uncertain_lines, 1);
        assert!(out.markdown.contains("不確実な OCR 行 1 件を省略"));
    }

    #[test]
    fn line_breaks_in_ocr_text_are_normalised_and_do_not_inject_structure() {
        let out = format_ocr_sidecar(&doc(vec![page(
            vec![line(
                "一行目\n# 見出し\n二行目",
                0.99,
                50.0,
                50.0,
                300.0,
                40.0,
                false,
            )],
            false,
        )]));
        assert!(!out.markdown.contains("\n# 見出し"));
        assert!(out.markdown.contains("一行目 \\# 見出し 二行目"));
        assert!(!out.html.contains("\n<h1>"));
    }

    #[test]
    fn deterministic_and_writes_sidecar_pair_atomically_with_force_guard() {
        let d = doc(vec![page(
            vec![line("本文テスト", 0.99, 50.0, 50.0, 300.0, 40.0, false)],
            false,
        )]);
        let a = format_ocr_sidecar(&d);
        let b = format_ocr_sidecar(&d);
        assert_eq!(a, b);
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"%PDF-1.7 original").unwrap();
        let before = std::fs::read(&input).unwrap();
        let side_dir = dir.path().join("sidecars");
        let paths = validate_sidecar_output(&input, &side_dir, false).unwrap();
        assert_eq!(paths.markdown, side_dir.join("scan.md"));
        assert_eq!(paths.html, side_dir.join("scan.html"));
        write_sidecar_files(Some(&input), &paths, &a, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(&paths.markdown).unwrap(),
            a.markdown
        );
        assert_eq!(std::fs::read_to_string(&paths.html).unwrap(), a.html);
        assert_eq!(std::fs::read(&input).unwrap(), before);
        // Existing sidecars are refused unless force is set.
        assert!(matches!(
            validate_sidecar_output(&input, &side_dir, false),
            Err(PdfukeiError::OutputExists { .. })
        ));
        assert!(matches!(
            write_sidecar_files(Some(&input), &paths, &a, false),
            Err(PdfukeiError::OutputExists { .. })
        ));
        write_sidecar_files(Some(&input), &paths, &a, true).unwrap();
        // Invalid destination (a file) is rejected without touching it.
        let bogus = dir.path().join("not-a-dir");
        std::fs::write(&bogus, b"keep").unwrap();
        assert!(matches!(
            validate_sidecar_output(&input, &bogus, true),
            Err(PdfukeiError::Sidecar(_))
        ));
        assert_eq!(std::fs::read(&bogus).unwrap(), b"keep");
    }

    #[test]
    fn staged_sidecar_leaves_no_files_until_commit_and_drop_cleans_temps() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"%PDF").unwrap();
        let side_dir = dir.path().join("sidecars");
        let paths = validate_sidecar_output(&input, &side_dir, false).unwrap();
        let content = OcrSidecar {
            markdown: "md\n".to_string(),
            html: "html\n".to_string(),
            kept_lines: 1,
            uncertain_lines: 0,
        };
        {
            let staged = StagedSidecar::stage(Some(&input), &paths, &content, false).unwrap();
            let entries: Vec<String> = std::fs::read_dir(&side_dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert!(
                entries.iter().all(|name| name.starts_with('.')),
                "{entries:?}"
            );
            assert!(!paths.markdown.exists());
            assert!(!paths.html.exists());
            drop(staged);
            let remaining = std::fs::read_dir(&side_dir).unwrap().count();
            assert_eq!(remaining, 0, "uncommitted staging must remove temp files");
        }
        let staged = StagedSidecar::stage(Some(&input), &paths, &content, false).unwrap();
        staged.commit(false).unwrap();
        assert_eq!(std::fs::read_to_string(&paths.markdown).unwrap(), "md\n");
        assert_eq!(std::fs::read_to_string(&paths.html).unwrap(), "html\n");
        let names: Vec<String> = std::fs::read_dir(&side_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "no temp/backup files may remain: {names:?}");
    }

    #[test]
    fn staged_sidecar_commit_failure_rolls_back_first_published_file() {
        let dir = tempfile::tempdir().unwrap();
        let md_dir = dir.path().join("md");
        let html_dir = dir.path().join("html");
        std::fs::create_dir_all(&md_dir).unwrap();
        std::fs::create_dir_all(&html_dir).unwrap();
        let paths = SidecarPaths {
            directory: md_dir.clone(),
            markdown: md_dir.join("scan.md"),
            html: html_dir.join("scan.html"),
        };
        std::fs::write(&paths.markdown, "old md\n").unwrap();
        let content = OcrSidecar {
            markdown: "new md\n".to_string(),
            html: "new html\n".to_string(),
            kept_lines: 1,
            uncertain_lines: 0,
        };
        let staged = StagedSidecar::stage(None, &paths, &content, true).unwrap();
        // Remove the HTML destination directory after staging so the second
        // rename fails after the Markdown file has already been published.
        std::fs::remove_dir_all(&html_dir).unwrap();
        let err = staged.commit(true).unwrap_err();
        assert!(
            matches!(err, PdfukeiError::Sidecar(ref msg) if msg.contains("failed to publish sidecar")),
            "unexpected error: {err:?}"
        );
        assert_eq!(
            std::fs::read_to_string(&paths.markdown).unwrap(),
            "old md\n",
            "existing markdown must be restored after second-file failure"
        );
        let names: Vec<String> = std::fs::read_dir(&md_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["scan.md"],
            "no temp/backup leftovers: {names:?}"
        );
    }

    fn sample_sidecar_content() -> OcrSidecar {
        OcrSidecar {
            markdown: "new md\n".to_string(),
            html: "new html\n".to_string(),
            kept_lines: 1,
            uncertain_lines: 0,
        }
    }

    fn sidecar_error_message(err: PdfukeiError) -> String {
        match err {
            PdfukeiError::Sidecar(message) => message,
            other => panic!("expected Sidecar error, got {other:?}"),
        }
    }

    fn dir_entry_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn sidecar_input_collision_rejected_on_all_public_paths_without_touching_input() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.md");
        let original = b"--- original markdown-named input ---\n";
        std::fs::write(&input, original).unwrap();
        let before_mtime = std::fs::metadata(&input).unwrap().modified().unwrap();
        let content = sample_sidecar_content();

        for force in [false, true] {
            let err = validate_sidecar_output(&input, dir.path(), force).unwrap_err();
            assert!(
                matches!(&err, PdfukeiError::OutputSameAsInput { path } if path == &input),
                "force={force}: {err:?}"
            );
        }

        let paths = sidecar_paths(&input, dir.path());
        assert_eq!(paths.markdown, input);
        assert_eq!(paths.html, dir.path().join("scan.html"));

        for force in [false, true] {
            let err = StagedSidecar::stage(Some(&input), &paths, &content, force).unwrap_err();
            assert!(
                matches!(&err, PdfukeiError::OutputSameAsInput { path } if path == &input),
                "stage force={force}: {err:?}"
            );
            let err = write_sidecar_files(Some(&input), &paths, &content, force).unwrap_err();
            assert!(
                matches!(&err, PdfukeiError::OutputSameAsInput { path } if path == &input),
                "write force={force}: {err:?}"
            );
        }

        // Commit re-validates with the input retained by staging.
        let mut staged = StagedSidecar::stage(None, &paths, &content, true).unwrap();
        staged.input = Some(input.clone());
        let err = staged.commit(true).unwrap_err();
        assert!(
            matches!(&err, PdfukeiError::OutputSameAsInput { path } if path == &input),
            "{err:?}"
        );

        assert_eq!(std::fs::read(&input).unwrap(), original);
        assert_eq!(
            std::fs::metadata(&input).unwrap().modified().unwrap(),
            before_mtime,
            "input mtime must not change"
        );
        assert!(!paths.html.exists(), "no sidecar pair may be published");
        assert_eq!(dir_entry_names(dir.path()), vec!["scan.md"]);
    }

    #[test]
    fn sidecar_validation_is_pure_and_stage_creates_directory_after_validation() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"%PDF input").unwrap();
        let new_dir = dir.path().join("new-sidecars");
        let content = sample_sidecar_content();

        let paths = validate_sidecar_output(&input, &new_dir, false).unwrap();
        assert!(
            !new_dir.exists(),
            "pure preflight must not create the destination directory"
        );

        // A colliding target must fail before `stage` creates the directory.
        let colliding = SidecarPaths {
            directory: new_dir.clone(),
            markdown: input.clone(),
            html: new_dir.join("scan.html"),
        };
        let err = StagedSidecar::stage(Some(&input), &colliding, &content, true).unwrap_err();
        assert!(
            matches!(&err, PdfukeiError::OutputSameAsInput { path } if path == &input),
            "{err:?}"
        );
        assert!(
            !new_dir.exists(),
            "failed validation must not create the destination directory"
        );
        assert_eq!(std::fs::read(&input).unwrap(), b"%PDF input");

        // Successful validation followed by staging creates the directory lazily.
        let staged = StagedSidecar::stage(Some(&input), &paths, &content, false).unwrap();
        assert!(new_dir.is_dir());
        drop(staged);
        assert_eq!(dir_entry_names(&new_dir), Vec::<String>::new());
    }

    #[test]
    fn sidecar_output_policy_error_precedence_matches_across_public_paths() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("scan.pdf");
        std::fs::write(&input, b"%PDF input").unwrap();
        let content = sample_sidecar_content();

        // Destination directory is a regular file: same Sidecar wording everywhere.
        let dest_file = dir.path().join("not-a-directory");
        std::fs::write(&dest_file, b"keep").unwrap();
        let not_dir_msg = format!(
            "sidecar output path '{}' is not a directory",
            dest_file.display()
        );
        let err = validate_sidecar_output(&input, &dest_file, true).unwrap_err();
        assert_eq!(sidecar_error_message(err), not_dir_msg);
        let bad_paths = sidecar_paths(&input, &dest_file);
        for force in [false, true] {
            let err = StagedSidecar::stage(Some(&input), &bad_paths, &content, force).unwrap_err();
            assert_eq!(sidecar_error_message(err), not_dir_msg);
            let err = write_sidecar_files(Some(&input), &bad_paths, &content, force).unwrap_err();
            assert_eq!(sidecar_error_message(err), not_dir_msg);
        }
        assert_eq!(std::fs::read(&dest_file).unwrap(), b"keep");

        // Empty destination directory keeps the preflight wording.
        let err = validate_sidecar_output(&input, std::path::Path::new(""), true).unwrap_err();
        assert_eq!(
            sidecar_error_message(err),
            "sidecar output directory must not be empty"
        );

        // The directory-shape check still precedes input-collision detection.
        let precedence_paths = SidecarPaths {
            directory: dest_file.clone(),
            markdown: input.clone(),
            html: dir.path().join("unused.html"),
        };
        let err = validate_sidecar_targets(Some(&input), &precedence_paths, true).unwrap_err();
        assert_eq!(sidecar_error_message(err), not_dir_msg);

        // Output path is a directory: Sidecar error beats OutputExists for either force.
        let side_dir = dir.path().join("sidecars-dir-target");
        std::fs::create_dir(&side_dir).unwrap();
        let md_dir = side_dir.join("scan.md");
        std::fs::create_dir(&md_dir).unwrap();
        let md_dir_msg = format!("sidecar output path '{}' is a directory", md_dir.display());
        let paths = sidecar_paths(&input, &side_dir);
        for force in [false, true] {
            let err = validate_sidecar_output(&input, &side_dir, force).unwrap_err();
            assert_eq!(sidecar_error_message(err), md_dir_msg);
            let err = StagedSidecar::stage(Some(&input), &paths, &content, force).unwrap_err();
            assert_eq!(sidecar_error_message(err), md_dir_msg);
            let err = write_sidecar_files(Some(&input), &paths, &content, force).unwrap_err();
            assert_eq!(sidecar_error_message(err), md_dir_msg);
        }
        assert_eq!(dir_entry_names(&side_dir), vec!["scan.md"]);

        // Existing sidecars: OutputExists without force, atomic replacement with force.
        let side_dir = dir.path().join("sidecars-existing");
        std::fs::create_dir(&side_dir).unwrap();
        let paths = sidecar_paths(&input, &side_dir);
        std::fs::write(&paths.markdown, "old md\n").unwrap();
        std::fs::write(&paths.html, "old html\n").unwrap();
        let err = validate_sidecar_output(&input, &side_dir, false).unwrap_err();
        assert!(
            matches!(&err, PdfukeiError::OutputExists { path } if path == &paths.markdown),
            "{err:?}"
        );
        let err = StagedSidecar::stage(Some(&input), &paths, &content, false).unwrap_err();
        assert!(
            matches!(&err, PdfukeiError::OutputExists { path } if path == &paths.markdown),
            "{err:?}"
        );
        let err = write_sidecar_files(Some(&input), &paths, &content, false).unwrap_err();
        assert!(
            matches!(&err, PdfukeiError::OutputExists { path } if path == &paths.markdown),
            "{err:?}"
        );
        assert_eq!(
            std::fs::read_to_string(&paths.markdown).unwrap(),
            "old md\n"
        );
        assert_eq!(std::fs::read_to_string(&paths.html).unwrap(), "old html\n");

        // stage(force=true) keeps existing files untouched until commit.
        let staged = StagedSidecar::stage(Some(&input), &paths, &content, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&paths.markdown).unwrap(),
            "old md\n"
        );
        assert_eq!(std::fs::read_to_string(&paths.html).unwrap(), "old html\n");
        // commit re-checks force and leaves the old pair intact on refusal.
        let err = staged.commit(false).unwrap_err();
        assert!(
            matches!(&err, PdfukeiError::OutputExists { path } if path == &paths.markdown),
            "{err:?}"
        );
        assert_eq!(
            std::fs::read_to_string(&paths.markdown).unwrap(),
            "old md\n"
        );
        assert_eq!(std::fs::read_to_string(&paths.html).unwrap(), "old html\n");
        assert_eq!(dir_entry_names(&side_dir), vec!["scan.html", "scan.md"]);

        // Force commit atomically replaces both files.
        let staged = StagedSidecar::stage(Some(&input), &paths, &content, true).unwrap();
        staged.commit(true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&paths.markdown).unwrap(),
            content.markdown
        );
        assert_eq!(std::fs::read_to_string(&paths.html).unwrap(), content.html);
        assert_eq!(dir_entry_names(&side_dir), vec!["scan.html", "scan.md"]);
    }

    #[test]
    fn shared_escape_helpers_preserve_html_and_markdown_escaping_order() {
        assert_eq!(
            escape_html("a&b<c>d\"e'f https://x/y"),
            "a&amp;b&lt;c&gt;d&quot;e&#39;f https&#58;//x/y"
        );
        assert_eq!(
            escape_markdown("a&b<c>d*_ [x](y) https://x/y"),
            "a&amp;b&lt;c&gt;d\\*\\_ \\[x\\]\\(y\\) https&#58;//x/y"
        );
        // URL neutralisation happens after character escaping in both formats.
        assert_eq!(neutralize_url_scheme("a://b".to_string()), "a&#58;//b");
    }

    #[test]
    fn uncertain_lines_notice_is_shared_by_markdown_and_html_outputs() {
        assert_eq!(
            uncertain_lines_notice(3),
            "表・数式・低信頼度など不確実な OCR 行 3 件を省略しました（原本画像を確認してください）。"
        );
        let d = doc(vec![page(
            vec![line("みにくい", 0.60, 50.0, 50.0, 300.0, 40.0, false)],
            false,
        )]);
        let out = format_ocr_sidecar(&d);
        let notice = uncertain_lines_notice(1);
        assert!(out.markdown.contains(&format!("> **⚠ 要確認**: {notice}")));
        assert!(out.html.contains(&format!(
            "<aside class=\"ocr-uncertain\" role=\"note\">{notice}</aside>"
        )));
    }

    fn grid_lines() -> Vec<EvaluatedLine> {
        let mut lines = Vec::new();
        for r in 0..3 {
            for c in 0..3 {
                let x = 50.0 + c as f64 * 220.0;
                let y = 50.0 + r as f64 * 110.0;
                lines.push(EvaluatedLine {
                    text: format!("{}{}", r + 1, c + 1),
                    vertical: false,
                    bbox: Some(BBox {
                        min_x: x,
                        min_y: y,
                        max_x: x + 160.0,
                        max_y: y + 50.0,
                    }),
                    short_numeric_cell: true,
                    uncertain: false,
                });
            }
        }
        lines
    }

    #[test]
    fn numeric_grid_detection_handles_normalized_and_unnormalized_coordinates() {
        let lines = grid_lines();
        let mut normalized_page = page(Vec::new(), false);
        normalized_page.image_width_px = 1000;
        normalized_page.image_height_px = 1000;
        assert!(is_numeric_grid(&normalized_page, &lines));

        // Zero page dimensions fall back to raw coordinates with a scaled tolerance.
        let mut raw_page = page(Vec::new(), false);
        raw_page.image_width_px = 0;
        raw_page.image_height_px = 0;
        assert!(is_numeric_grid(&raw_page, &lines));

        // Fewer than three rows is never a grid in either coordinate space.
        let two_rows: Vec<EvaluatedLine> = lines.into_iter().take(6).collect();
        assert!(!is_numeric_grid(&normalized_page, &two_rows));
        assert!(!is_numeric_grid(&raw_page, &two_rows));
    }

    #[test]
    fn short_sample_c_error_rate_helper_tracks_ocr_alignment() {
        // Small-sample alignment sanity used by the PBI evaluation harness;
        // kept local to the formatter tests so the crate exposes no extra API.
        fn levenshtein(a: &str, b: &str) -> usize {
            let a: Vec<char> = a.chars().collect();
            let b: Vec<char> = b.chars().collect();
            let mut prev: Vec<usize> = (0..=b.len()).collect();
            for (i, ca) in a.iter().enumerate() {
                let mut cur = vec![i + 1];
                for (j, cb) in b.iter().enumerate() {
                    cur.push(
                        (prev[j + 1] + 1)
                            .min(cur[j] + 1)
                            .min(prev[j] + usize::from(ca != cb)),
                    );
                }
                prev = cur;
            }
            prev[b.len()]
        }
        assert_eq!(levenshtein("ぼやけ", "ぼやけ"), 0);
        assert_eq!(levenshtein("ぼやけ", "ぼやげ"), 1);
        assert_eq!(levenshtein("OCR", "OCR評価") as f64 / 5.0, 0.4);
    }
}
