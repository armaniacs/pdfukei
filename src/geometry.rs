//! PDF display-space rectangle and `/Rotate` coordinate math.

/// Axis-aligned rectangle in PDF user-space coordinates (`[x0, y0, x1, y1]`).
/// Origin is at the bottom-left; `+X` points right and `+Y` points up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfRect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl PdfRect {
    /// Construct a normalized rectangle ensuring `x0 <= x1` and `y0 <= y1`.
    ///
    /// ```
    /// use pdfukei::geometry::PdfRect;
    ///
    /// let r = PdfRect::new(100.0, 200.0, 10.0, 20.0);
    /// assert_eq!(r.width(), 90.0);
    /// assert_eq!(r.height(), 180.0);
    /// ```
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self {
            x0: x0.min(x1),
            y0: y0.min(y1),
            x1: x0.max(x1),
            y1: y0.max(y1),
        }
    }

    /// Rectangle width in PDF user-space points.
    pub fn width(self) -> f64 {
        self.x1 - self.x0
    }

    /// Rectangle height in PDF user-space points.
    pub fn height(self) -> f64 {
        self.y1 - self.y0
    }

    /// Display `(width, height)` after applying clockwise `/Rotate`.
    pub fn display_size(self, rotation: Rotation) -> (f64, f64) {
        match rotation {
            Rotation::Deg0 | Rotation::Deg180 => (self.width(), self.height()),
            Rotation::Deg90 | Rotation::Deg270 => (self.height(), self.width()),
        }
    }

    /// Display aspect ratio (`display_width / display_height`).
    pub fn display_aspect_ratio(self, rotation: Rotation) -> f64 {
        let (w, h) = self.display_size(rotation);
        if h <= 0.0 { 0.0 } else { w / h }
    }

    /// Split this rectangle into visual `(left_page, right_page)` CropBoxes,
    /// accounting for clockwise `/Rotate` and center `overlap` (fraction of full display width).
    ///
    /// ```
    /// use pdfukei::geometry::{PdfRect, Rotation};
    ///
    /// let rect = PdfRect::new(0.0, 0.0, 1000.0, 700.0);
    /// let (left, right) = rect.split_visual_left_right(Rotation::Deg0, 0.02);
    /// assert_eq!(left, PdfRect::new(0.0, 0.0, 520.0, 700.0));
    /// assert_eq!(right, PdfRect::new(480.0, 0.0, 1000.0, 700.0));
    /// ```
    pub fn split_visual_left_right(self, rotation: Rotation, overlap: f64) -> (PdfRect, PdfRect) {
        self.split_visual_left_right_at(rotation, 0.5, overlap)
    }

    /// Split this rectangle into visual `(left_page, right_page)` CropBoxes at
    /// `split_frac` (measured from the visual left edge, clamped to `[0.001, 0.999]`),
    /// accounting for clockwise `/Rotate` and center `overlap`.
    pub fn split_visual_left_right_at(
        self,
        rotation: Rotation,
        split_frac: f64,
        overlap: f64,
    ) -> (PdfRect, PdfRect) {
        let split_frac = if split_frac.is_finite() {
            split_frac.clamp(0.001, 0.999)
        } else {
            0.5
        };
        let overlap = overlap.clamp(0.0, 0.499);
        match rotation {
            Rotation::Deg0 => {
                let w = self.width();
                let cut = self.x0 + w * split_frac;
                let ov = w * overlap;
                let left = PdfRect::new(self.x0, self.y0, (cut + ov).min(self.x1), self.y1);
                let right = PdfRect::new((cut - ov).max(self.x0), self.y0, self.x1, self.y1);
                (left, right)
            }
            Rotation::Deg180 => {
                // Rotated 180 deg: user-space +X is visual left, -X is visual right.
                let w = self.width();
                let cut = self.x1 - w * split_frac;
                let ov = w * overlap;
                let left = PdfRect::new((cut - ov).max(self.x0), self.y0, self.x1, self.y1);
                let right = PdfRect::new(self.x0, self.y0, (cut + ov).min(self.x1), self.y1);
                (left, right)
            }
            Rotation::Deg90 => {
                // Rotated 90 deg clockwise: user-space +Y maps to visual right,
                // so smaller Y is visual left and larger Y is visual right.
                let h = self.height();
                let cut = self.y0 + h * split_frac;
                let ov = h * overlap;
                let left = PdfRect::new(self.x0, self.y0, self.x1, (cut + ov).min(self.y1));
                let right = PdfRect::new(self.x0, (cut - ov).max(self.y0), self.x1, self.y1);
                (left, right)
            }
            Rotation::Deg270 => {
                // Rotated 270 deg clockwise (90 deg CCW): user-space +Y maps to visual left,
                // so larger Y is visual left and smaller Y is visual right.
                let h = self.height();
                let cut = self.y1 - h * split_frac;
                let ov = h * overlap;
                let left = PdfRect::new(self.x0, (cut - ov).max(self.y0), self.x1, self.y1);
                let right = PdfRect::new(self.x0, self.y0, self.x1, (cut + ov).min(self.y1));
                (left, right)
            }
        }
    }
}

impl PdfRect {
    /// Split into visual `(top_page, bottom_page)` CropBoxes with center `overlap`
    /// (fraction of full display height).
    pub fn split_visual_top_bottom(self, rotation: Rotation, overlap: f64) -> (PdfRect, PdfRect) {
        self.split_visual_top_bottom_at(rotation, 0.5, overlap)
    }

    /// Split into visual `(top_page, bottom_page)` CropBoxes at `split_frac`
    /// (measured from the visual top edge).
    ///
    /// A top/bottom split of a page rotated by `r` is a left/right split of the
    /// same page rotated by `r - 90 deg`, so the left/right math is reused.
    pub fn split_visual_top_bottom_at(
        self,
        rotation: Rotation,
        split_frac: f64,
        overlap: f64,
    ) -> (PdfRect, PdfRect) {
        self.split_visual_left_right_at(
            Rotation::from_degrees(rotation.degrees() - 90),
            split_frac,
            overlap,
        )
    }
}

/// Axis along which a spread is divided into pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitAxis {
    #[default]
    LeftRight,
    TopBottom,
}

/// Normalized clockwise page rotation from PDF `/Rotate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Rotation {
    /// Normalize an arbitrary integer degree value (multiples of 90, including negative).
    ///
    /// ```
    /// use pdfukei::geometry::Rotation;
    ///
    /// assert_eq!(Rotation::from_degrees(-90), Rotation::Deg270);
    /// assert_eq!(Rotation::from_degrees(450), Rotation::Deg90);
    /// ```
    pub fn from_degrees(deg: i64) -> Self {
        match deg.rem_euclid(360) {
            90 => Self::Deg90,
            180 => Self::Deg180,
            270 => Self::Deg270,
            _ => Self::Deg0,
        }
    }

    /// Return rotation angle in degrees (`0`, `90`, `180`, or `270`).
    pub fn degrees(self) -> i64 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_bottom_equals_left_right_rotated_minus_90() {
        let r = PdfRect::new(10.0, 20.0, 610.0, 1220.0);
        for rot in [
            Rotation::Deg0,
            Rotation::Deg90,
            Rotation::Deg180,
            Rotation::Deg270,
        ] {
            for (f, ov) in [
                (0.5, 0.0),
                (0.37, 0.02),
                (0.8, 0.1),
                (f64::NAN, 0.0),
                (-1.0, 0.9),
            ] {
                let minus90 = Rotation::from_degrees(rot.degrees() - 90);
                assert_eq!(
                    r.split_visual_top_bottom_at(rot, f, ov),
                    r.split_visual_left_right_at(minus90, f, ov)
                );
            }
        }
    }

    #[test]
    fn top_bottom_deg0_top_is_larger_y() {
        let r = PdfRect::new(0.0, 0.0, 100.0, 200.0);
        let (top, bottom) = r.split_visual_top_bottom(Rotation::Deg0, 0.0);
        assert_eq!(top, PdfRect::new(0.0, 100.0, 100.0, 200.0));
        assert_eq!(bottom, PdfRect::new(0.0, 0.0, 100.0, 100.0));
    }

    #[test]
    fn split_deg0_no_overlap() {
        let r = PdfRect::new(0.0, 0.0, 1000.0, 700.0);
        let (left, right) = r.split_visual_left_right(Rotation::Deg0, 0.0);
        assert_eq!(left, PdfRect::new(0.0, 0.0, 500.0, 700.0));
        assert_eq!(right, PdfRect::new(500.0, 0.0, 1000.0, 700.0));
    }

    #[test]
    fn split_deg0_with_overlap() {
        let r = PdfRect::new(0.0, 0.0, 1000.0, 700.0);
        let (left, right) = r.split_visual_left_right(Rotation::Deg0, 0.02);
        assert_eq!(left, PdfRect::new(0.0, 0.0, 520.0, 700.0));
        assert_eq!(right, PdfRect::new(480.0, 0.0, 1000.0, 700.0));
    }

    #[test]
    fn split_deg90_and_display_size() {
        // User-space portrait 700x1000 rotated 90 deg CW -> visually 1000x700 landscape.
        let r = PdfRect::new(0.0, 0.0, 700.0, 1000.0);
        assert_eq!(r.display_size(Rotation::Deg90), (1000.0, 700.0));
        let (left, right) = r.split_visual_left_right(Rotation::Deg90, 0.0);
        assert_eq!(left, PdfRect::new(0.0, 0.0, 700.0, 500.0));
        assert_eq!(right, PdfRect::new(0.0, 500.0, 700.0, 1000.0));
    }

    #[test]
    fn split_deg180_and_deg270() {
        let r = PdfRect::new(10.0, 20.0, 1010.0, 720.0);
        let (left180, right180) = r.split_visual_left_right(Rotation::Deg180, 0.0);
        assert_eq!(left180, PdfRect::new(510.0, 20.0, 1010.0, 720.0));
        assert_eq!(right180, PdfRect::new(10.0, 20.0, 510.0, 720.0));

        let r2 = PdfRect::new(0.0, 0.0, 700.0, 1000.0);
        let (left270, right270) = r2.split_visual_left_right(Rotation::Deg270, 0.0);
        assert_eq!(left270, PdfRect::new(0.0, 500.0, 700.0, 1000.0));
        assert_eq!(right270, PdfRect::new(0.0, 0.0, 700.0, 500.0));
    }

    #[test]
    fn split_clamps_overlap_and_preserves_nonzero_origin() {
        let r = PdfRect::new(10.0, 20.0, 1010.0, 720.0);
        let (l_neg, r_neg) = r.split_visual_left_right(Rotation::Deg0, -0.5);
        assert_eq!(l_neg, PdfRect::new(10.0, 20.0, 510.0, 720.0));
        assert_eq!(r_neg, PdfRect::new(510.0, 20.0, 1010.0, 720.0));

        let (l_big, r_big) = r.split_visual_left_right(Rotation::Deg270, 0.9);
        // height = 700, mid = 370, clamped ov = 700 * 0.499 = 349.3
        assert!((l_big.y0 - (370.0 - 349.3)).abs() < 1e-6);
        assert!((r_big.y1 - (370.0 + 349.3)).abs() < 1e-6);
    }

    #[test]
    fn rotation_normalization() {
        assert_eq!(Rotation::from_degrees(-90), Rotation::Deg270);
        assert_eq!(Rotation::from_degrees(450), Rotation::Deg90);
        assert_eq!(Rotation::from_degrees(360), Rotation::Deg0);
    }

    #[test]
    fn split_at_asymmetric_frac_all_rotations_with_nonzero_origin_and_overlap() {
        let landscape = PdfRect::new(10.0, 20.0, 1010.0, 720.0);
        let portrait = PdfRect::new(10.0, 20.0, 710.0, 1020.0);

        // Deg0: visual width = 1000, split at 0.47 => x = 10 + 470 = 480
        let (l0, r0) = landscape.split_visual_left_right_at(Rotation::Deg0, 0.47, 0.0);
        assert_eq!(l0, PdfRect::new(10.0, 20.0, 480.0, 720.0));
        assert_eq!(r0, PdfRect::new(480.0, 20.0, 1010.0, 720.0));
        assert!((l0.display_size(Rotation::Deg0).0 - 470.0).abs() < 1e-6);

        let (l0_ov, r0_ov) = landscape.split_visual_left_right_at(Rotation::Deg0, 0.47, 0.02);
        assert_eq!(l0_ov, PdfRect::new(10.0, 20.0, 500.0, 720.0));
        assert_eq!(r0_ov, PdfRect::new(460.0, 20.0, 1010.0, 720.0));

        // Deg180: +X is visual left -> cut = 1010 - 470 = 540
        let (l180, r180) = landscape.split_visual_left_right_at(Rotation::Deg180, 0.47, 0.0);
        assert_eq!(l180, PdfRect::new(540.0, 20.0, 1010.0, 720.0));
        assert_eq!(r180, PdfRect::new(10.0, 20.0, 540.0, 720.0));
        assert!((l180.display_size(Rotation::Deg180).0 - 470.0).abs() < 1e-6);

        let (l180_ov, r180_ov) = landscape.split_visual_left_right_at(Rotation::Deg180, 0.47, 0.02);
        assert_eq!(l180_ov, PdfRect::new(520.0, 20.0, 1010.0, 720.0));
        assert_eq!(r180_ov, PdfRect::new(10.0, 20.0, 560.0, 720.0));

        // Deg90: smaller Y is visual left -> cut = 20 + 530 = 550
        let (l90, r90) = portrait.split_visual_left_right_at(Rotation::Deg90, 0.53, 0.0);
        assert_eq!(l90, PdfRect::new(10.0, 20.0, 710.0, 550.0));
        assert_eq!(r90, PdfRect::new(10.0, 550.0, 710.0, 1020.0));
        assert!((l90.display_size(Rotation::Deg90).0 - 530.0).abs() < 1e-6);

        let (l90_ov, r90_ov) = portrait.split_visual_left_right_at(Rotation::Deg90, 0.53, 0.02);
        assert_eq!(l90_ov, PdfRect::new(10.0, 20.0, 710.0, 570.0));
        assert_eq!(r90_ov, PdfRect::new(10.0, 530.0, 710.0, 1020.0));

        // Deg270: larger Y is visual left -> cut = 1020 - 530 = 490
        let (l270, r270) = portrait.split_visual_left_right_at(Rotation::Deg270, 0.53, 0.0);
        assert_eq!(l270, PdfRect::new(10.0, 490.0, 710.0, 1020.0));
        assert_eq!(r270, PdfRect::new(10.0, 20.0, 710.0, 490.0));
        assert!((l270.display_size(Rotation::Deg270).0 - 530.0).abs() < 1e-6);

        let (l270_ov, r270_ov) = portrait.split_visual_left_right_at(Rotation::Deg270, 0.53, 0.02);
        assert_eq!(l270_ov, PdfRect::new(10.0, 470.0, 710.0, 1020.0));
        assert_eq!(r270_ov, PdfRect::new(10.0, 20.0, 710.0, 510.0));

        // NaN split_frac falls back to 0.5 and out-of-range values clamp safely.
        assert_eq!(
            landscape.split_visual_left_right_at(Rotation::Deg0, f64::NAN, 0.0),
            landscape.split_visual_left_right(Rotation::Deg0, 0.0)
        );
        let (l_clamp, r_clamp) = landscape.split_visual_left_right_at(Rotation::Deg0, 0.0, 0.0);
        assert_eq!(l_clamp, PdfRect::new(10.0, 20.0, 11.0, 720.0));
        assert_eq!(r_clamp, PdfRect::new(11.0, 20.0, 1010.0, 720.0));
    }
}
