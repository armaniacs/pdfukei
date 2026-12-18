//! Memory-lean Catmull-Rom bicubic resampler over `u8` RGB page buffers.

use std::sync::atomic::{AtomicBool, Ordering};

use rayon::prelude::*;

use crate::{PdfukeiError, Result};

use super::CylindricalDewarpModel;

const CANCEL_ROW_INTERVAL: usize = 32;

#[inline]
fn catmull_rom_weights(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        0.5 * (-t + 2.0 * t2 - t3),
        0.5 * (2.0 - 5.0 * t2 + 3.0 * t3),
        0.5 * (t + 4.0 * t2 - 3.0 * t3),
        0.5 * (-t2 + t3),
    ]
}

#[inline]
fn sample_catmull_rom_rgb(src: &[u8], sw: usize, sh: usize, x: f64, y: f64, out: &mut [u8]) {
    let x = x.clamp(0.0, (sw - 1) as f64);
    let y = y.clamp(0.0, (sh - 1) as f64);
    let ix = x.floor() as isize;
    let iy = y.floor() as isize;
    let wx = catmull_rom_weights(x - ix as f64);
    let wy = catmull_rom_weights(y - iy as f64);

    let max_x = (sw - 1) as isize;
    let max_y = (sh - 1) as isize;
    let mut acc = [0.0f64; 3];
    for (ky, &wyk) in wy.iter().enumerate() {
        let py = (iy + ky as isize - 1).clamp(0, max_y) as usize;
        let row = py * sw;
        for (kx, &wxk) in wx.iter().enumerate() {
            let px = (ix + kx as isize - 1).clamp(0, max_x) as usize;
            let idx = (row + px) * 3;
            let w = wxk * wyk;
            acc[0] += f64::from(src[idx]) * w;
            acc[1] += f64::from(src[idx + 1]) * w;
            acc[2] += f64::from(src[idx + 2]) * w;
        }
    }
    for (slot, &val) in out.iter_mut().zip(acc.iter()) {
        *slot = val.round().clamp(0.0, 255.0) as u8;
    }
}

/// Resample an RGB8 image (`sw x sh`) to `(dw x dh)` via the inverse cylindrical map
/// using Catmull-Rom bicubic interpolation and cooperative row-level cancellation.
pub fn dewarp_rgb_catmull_rom(
    src: &[u8],
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
    model: &CylindricalDewarpModel,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<u8>> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return Err(PdfukeiError::CleanEncode(
            "dewarp image dimensions must be non-zero".to_string(),
        ));
    }
    let expected_src = sw
        .checked_mul(sh)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| PdfukeiError::CleanEncode("source RGB dimensions overflow".to_string()))?;
    if src.len() != expected_src {
        return Err(PdfukeiError::CleanEncode(format!(
            "source RGB length {} does not match {}x{}x3",
            src.len(),
            sw,
            sh
        )));
    }
    let dst_len = dw
        .checked_mul(dh)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| PdfukeiError::CleanEncode("target RGB dimensions overflow".to_string()))?;

    let mut dst = vec![255u8; dst_len];
    let inv_dw = 1.0 / (dw as f64);
    let inv_dh = 1.0 / (dh as f64);
    let sw_f = sw as f64;
    let sh_f = sh as f64;
    let row_bytes = dw * 3;

    dst.par_chunks_mut(row_bytes)
        .enumerate()
        .try_for_each(|(dy, row_out)| -> Result<()> {
            if dy.is_multiple_of(CANCEL_ROW_INTERVAL)
                && cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
            {
                return Err(PdfukeiError::CleanCancelled);
            }
            let v = (dy as f64 + 0.5) * inv_dh;
            for (dx, px_out) in row_out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let u = (dx as f64 + 0.5) * inv_dw;
                let (sx_norm, sy_norm) = model.map_flat_to_source(u, v);
                if !(0.0..=1.0).contains(&sx_norm) || !(0.0..=1.0).contains(&sy_norm) {
                    px_out.copy_from_slice(&[255, 255, 255]);
                    continue;
                }
                let sx = sx_norm * sw_f - 0.5;
                let sy = sy_norm * sh_f - 0.5;
                sample_catmull_rom_rgb(src, sw, sh, sx, sy, px_out);
            }
            Ok(())
        })?;

    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clean::dewarp::DewarpMesh;

    #[test]
    fn dewarp_rgb_preserves_identity_and_handles_edges_and_cancel() {
        let (w, h) = (64, 80);
        let mut src = vec![240u8; w * h * 3];
        for y in 20..60 {
            for x in 12..52 {
                let i = (y * w + x) * 3;
                src[i] = 20;
                src[i + 1] = 40;
                src[i + 2] = 60;
            }
        }
        let model = CylindricalDewarpModel::new(&DewarpMesh::identity(), w as u32, h as u32)
            .expect("identity model");
        let out = dewarp_rgb_catmull_rom(&src, w, h, w, h, &model, None).unwrap();
        assert_eq!(out, src);

        // Zero dimension and length mismatch fail cleanly.
        assert!(matches!(
            dewarp_rgb_catmull_rom(&src, 0, h, w, h, &model, None),
            Err(PdfukeiError::CleanEncode(_))
        ));
        assert!(matches!(
            dewarp_rgb_catmull_rom(&[0u8; 10], w, h, w, h, &model, None),
            Err(PdfukeiError::CleanEncode(_))
        ));

        // Cancellation returns CleanCancelled.
        let flag = AtomicBool::new(true);
        assert!(matches!(
            dewarp_rgb_catmull_rom(&src, w, h, w, h, &model, Some(&flag)),
            Err(PdfukeiError::CleanCancelled)
        ));
    }
}
