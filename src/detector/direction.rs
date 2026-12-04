use lopdf::{Document, Object};

use super::image::slice_stddev;
use super::{DetectedDirection, OrientationVote};

/// Inspect PDF Catalog `/ViewerPreferences /Direction` and embedded font `/Encoding`
/// for explicit vertical (`-V`) or `/R2L` indicators.
pub(crate) fn detect_direction_from_pdf_metadata(
    doc: &Document,
) -> Option<(DetectedDirection, String)> {
    if let Ok(catalog) = doc.catalog()
        && let Ok(vp_obj) = catalog.get(b"ViewerPreferences")
    {
        let vp_dict = match vp_obj {
            Object::Dictionary(d) => Some(d),
            Object::Reference(id) => doc.get_dictionary(*id).ok(),
            _ => None,
        };
        if let Some(vp) = vp_dict
            && let Ok(dir_obj) = vp.get(b"Direction")
            && let Ok(name) = dir_obj.as_name()
        {
            if name == b"R2L" {
                return Some((
                    DetectedDirection::VerticalRtl,
                    "PDFメタデータ (/ViewerPreferences /R2L) により右開き判定".to_string(),
                ));
            }
            if name == b"L2R" {
                return Some((
                    DetectedDirection::HorizontalLtr,
                    "PDFメタデータ (/ViewerPreferences /L2R) により左開き判定".to_string(),
                ));
            }
        }
    }

    // Check embedded font encodings for Japanese vertical CMap names (e.g. Identity-V, 90ms-RKSJ-V).
    let mut vertical_fonts = 0usize;
    let mut horizontal_cjk_fonts = 0usize;
    for obj in doc.objects.values() {
        if let Object::Dictionary(dict) = obj
            && let Ok(t) = dict.get(b"Type")
            && t.as_name().ok() == Some(b"Font")
            && let Ok(enc) = dict.get(b"Encoding")
            && let Ok(enc_name) = enc.as_name()
        {
            if enc_name.ends_with(b"-V") {
                vertical_fonts += 1;
            } else if enc_name.ends_with(b"-H") {
                horizontal_cjk_fonts += 1;
            }
        }
    }

    if vertical_fonts > 0 && vertical_fonts >= horizontal_cjk_fonts {
        return Some((
            DetectedDirection::VerticalRtl,
            format!(
                "縦書きフォントエンコーディング検出（縦={vertical_fonts}, 横={horizontal_cjk_fonts}）"
            ),
        ));
    }

    None
}

/// Resolve document writing direction from aggregated per-page visual orientation votes.
pub(crate) fn aggregate_direction_votes(
    total_v: f64,
    total_h: f64,
    usable_pages: usize,
) -> (DetectedDirection, String) {
    if usable_pages == 0 {
        (
            DetectedDirection::Unknown,
            "自動判定対象なし（標準: 左開き）".to_string(),
        )
    } else if total_v > total_h * 1.12 {
        (
            DetectedDirection::VerticalRtl,
            format!("縦書き検出（右開き: 右 → 左 / 縦スコア={total_v:.1}, 横スコア={total_h:.1}）"),
        )
    } else if total_h > total_v * 1.12 {
        (
            DetectedDirection::HorizontalLtr,
            format!("横書き検出（左開き: 左 → 右 / 横スコア={total_h:.1}, 縦スコア={total_v:.1}）"),
        )
    } else {
        (
            DetectedDirection::Unknown,
            format!("縦横拮抗のため標準（左開き / 縦={total_v:.1}, 横={total_h:.1}）"),
        )
    }
}

/// Analyze text-line projection anisotropy on a rendered grayscale page to vote for
/// vertical writing (RTL) vs horizontal writing (LTR).
pub fn analyze_writing_direction_vote(
    gray: &[f64],
    width: usize,
    height: usize,
    is_spread: bool,
) -> OrientationVote {
    if width < 40 || height < 40 || gray.len() < width * height {
        return OrientationVote::default();
    }

    let y0 = ((height as f64) * 0.12).round() as usize;
    let y1 = (((height as f64) * 0.88).round() as usize).min(height);
    if y1 <= y0 + 10 {
        return OrientationVote::default();
    }

    // For spread pages, analyze left and right halves separately on the stack to avoid the center gutter.
    let regions_storage: [(usize, usize); 2];
    let regions: &[(usize, usize)] = if is_spread {
        regions_storage = [
            (
                ((width as f64) * 0.06).round() as usize,
                ((width as f64) * 0.45).round() as usize,
            ),
            (
                ((width as f64) * 0.55).round() as usize,
                ((width as f64) * 0.94).round() as usize,
            ),
        ];
        &regions_storage
    } else {
        regions_storage = [
            (
                ((width as f64) * 0.08).round() as usize,
                ((width as f64) * 0.92).round() as usize,
            ),
            (0, 0),
        ];
        &regions_storage[..1]
    };

    const INK_THRESHOLD: f64 = 205.0;
    let mut v_total = 0.0;
    let mut h_total = 0.0;
    let mut any_usable = false;

    for &(x0, x1) in regions {
        if x1 <= x0 + 10 {
            continue;
        }
        let rw = x1 - x0;
        let rh = y1 - y0;

        let mut col_ink = vec![0.0f64; rw];
        let mut row_ink = vec![0.0f64; rh];
        let mut ink_count = 0usize;

        for (ry, y) in (y0..y1).enumerate() {
            let row = &gray[y * width + x0..y * width + x1];
            for (rx, &px) in row.iter().enumerate() {
                if px < INK_THRESHOLD {
                    col_ink[rx] += 1.0;
                    row_ink[ry] += 1.0;
                    ink_count += 1;
                }
            }
        }

        let ink_ratio = (ink_count as f64) / ((rw * rh) as f64);
        if ink_ratio < 0.008 {
            continue;
        }

        for v in &mut col_ink {
            *v /= rh as f64;
        }
        for v in &mut row_ink {
            *v /= rw as f64;
        }

        let v_std = slice_stddev(&col_ink);
        let h_std = slice_stddev(&row_ink);
        let v_trans = count_line_transitions(&col_ink);
        let h_trans = count_line_transitions(&row_ink);
        let v_gap = whitespace_gap_ratio(&col_ink);
        let h_gap = whitespace_gap_ratio(&row_ink);

        // Text lines create strong periodic alternating bands of ink and clean whitespace gaps.
        v_total += v_std * (0.15 + v_gap) * (1.0 + 0.15 * (v_trans as f64));
        h_total += h_std * (0.15 + h_gap) * (1.0 + 0.15 * (h_trans as f64));
        any_usable = true;
    }

    OrientationVote {
        vertical_score: v_total,
        horizontal_score: h_total,
        usable: any_usable,
    }
}

/// Fraction of projection bins that are nearly pure whitespace (inter-line gaps).
fn whitespace_gap_ratio(profile: &[f64]) -> f64 {
    if profile.is_empty() {
        return 0.0;
    }
    let gaps = profile.iter().filter(|&&v| v <= 0.015).count();
    (gaps as f64) / (profile.len() as f64)
}

/// Count transitions between ink-bearing bands and whitespace gaps along a 1D ink projection.
fn count_line_transitions(profile: &[f64]) -> usize {
    let mut in_band = false;
    let mut transitions = 0usize;
    for &v in profile {
        if !in_band && v >= 0.05 {
            in_band = true;
            transitions += 1;
        } else if in_band && v <= 0.015 {
            in_band = false;
        }
    }
    transitions
}

#[cfg(test)]
mod tests {
    use lopdf::{Object, dictionary};

    use super::*;

    #[test]
    fn vertical_and_horizontal_text_direction_votes_work() {
        let w = 400;
        let h = 280;

        // Vertical text: alternating vertical ink columns (staggered glyphs per column) and white gaps
        let mut v_gray = vec![255.0; w * h];
        for col in 0..14 {
            let x0 = 30 + col * 24;
            let phase = (col * 3) % 7;
            for x in x0..(x0 + 8) {
                for y in 40..240 {
                    if ((y + phase) / 7) % 2 == 0 {
                        v_gray[y * w + x] = 30.0;
                    }
                }
            }
        }
        let v_vote = analyze_writing_direction_vote(&v_gray, w, h, false);
        assert!(v_vote.usable);
        assert!(
            v_vote.vertical_score > v_vote.horizontal_score * 1.5,
            "v={} h={}",
            v_vote.vertical_score,
            v_vote.horizontal_score
        );

        // Horizontal text: alternating horizontal ink rows (staggered glyphs per row) and white gaps
        let mut h_gray = vec![255.0; w * h];
        for row in 0..10 {
            let y0 = 35 + row * 21;
            let phase = (row * 3) % 7;
            for y in y0..(y0 + 7) {
                for x in 40..360 {
                    if ((x + phase) / 7) % 2 == 0 {
                        h_gray[y * w + x] = 30.0;
                    }
                }
            }
        }
        let h_vote = analyze_writing_direction_vote(&h_gray, w, h, false);
        assert!(h_vote.usable);
        assert!(
            h_vote.horizontal_score > v_vote.horizontal_score
                && h_vote.horizontal_score > h_vote.vertical_score * 1.5,
            "v={} h={}",
            h_vote.vertical_score,
            h_vote.horizontal_score
        );
    }

    #[test]
    fn metadata_detects_vertical_cmap_font() {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Vec::<Object>::new(),
                "Count" => 0,
            }),
        );
        doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "Encoding" => Object::Name(b"Identity-V".to_vec()),
        });
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let detected = detect_direction_from_pdf_metadata(&doc);
        assert!(matches!(
            detected,
            Some((DetectedDirection::VerticalRtl, _))
        ));
    }
}
