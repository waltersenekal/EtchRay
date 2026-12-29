//! Print and cut: registration marks around a printed design, and fitting the design's mark
//! centres to the positions measured on the bed.
//!
//! A printed sheet rarely lands exactly where the design sits. Measuring the centres of two or
//! three printed marks gives a shift, rotation and scale (and, with three marks, affine distortion)
//! that lays the design onto the print. Adapted from KizamuBeam's Print and Cut core
//! (GPL-3.0-or-later; see NOTICE).

use crate::{Affine, BezPath, Point, Rect};

/// Which degrees of freedom the fit may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitMode {
    /// Shift and rotation only.
    Rigid,
    /// Shift, rotation and uniform scale.
    Similar,
    /// Full affine: scale per axis and shear (needs three marks).
    Affine,
}

impl FitMode {
    pub const ALL: [FitMode; 3] = [FitMode::Rigid, FitMode::Similar, FitMode::Affine];

    pub fn label(self) -> &'static str {
        match self {
            FitMode::Rigid => "Move and rotate",
            FitMode::Similar => "Move, rotate and scale",
            FitMode::Affine => "Affine (3+ marks)",
        }
    }

    pub fn min_marks(self) -> usize {
        match self {
            FitMode::Rigid | FitMode::Similar => 2,
            FitMode::Affine => 3,
        }
    }
}

/// A fitted placement from design coordinates to measured bed coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub transform: Affine,
    /// Root-mean-square residual at the fitted points (mm).
    pub rms: f64,
    /// Largest residual at a mark (mm).
    pub max_err: f64,
    /// Residual at each fitted mark (mm).
    pub errs: Vec<f64>,
    /// Mean linear scale of the fitted transform.
    pub scale: f64,
    /// Rotation in degrees; positive turns clockwise on screen because Y points down.
    pub angle: f64,
    /// With exactly two marks: measured distance ÷ design distance, to catch a scaled print.
    pub dist_ratio: Option<f64>,
}

/// Least-squares transform taking the design points `src` onto the measured points `dst`.
pub fn fit_transform(src: &[Point], dst: &[Point], mode: FitMode) -> Option<Fit> {
    let n = src.len().min(dst.len());
    if n < mode.min_marks() || src[..n].iter().chain(&dst[..n]).any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return None;
    }
    let s = &src[..n];
    let d = &dst[..n];
    let mean = |pts: &[Point]| {
        let (mut x, mut y) = (0.0, 0.0);
        for p in pts {
            x += p.x;
            y += p.y;
        }
        Point::new(x / pts.len() as f64, y / pts.len() as f64)
    };
    let (cs, cd) = (mean(s), mean(d));
    let matrix: [f64; 6] = if mode == FitMode::Affine {
        let (mut sxx, mut sxy, mut syy, mut dxx, mut dxy, mut dyx, mut dyy) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for i in 0..n {
            let (ux, uy) = (s[i].x - cs.x, s[i].y - cs.y);
            let (vx, vy) = (d[i].x - cd.x, d[i].y - cd.y);
            sxx += ux * ux;
            sxy += ux * uy;
            syy += uy * uy;
            dxx += vx * ux;
            dxy += vx * uy;
            dyx += vy * ux;
            dyy += vy * uy;
        }
        let det = sxx * syy - sxy * sxy;
        let span = sxx.max(syy);
        if !(span > 1e-9) || det.abs() < 1e-9 * span * span {
            return None;
        }
        let (i00, i01, i11) = (syy / det, -sxy / det, sxx / det);
        let (a, c) = (dxx * i00 + dxy * i01, dxx * i01 + dxy * i11);
        let (b, dd) = (dyx * i00 + dyy * i01, dyx * i01 + dyy * i11);
        [a, b, c, dd, cd.x - a * cs.x - c * cs.y, cd.y - b * cs.x - dd * cs.y]
    } else {
        let (mut sab, mut scr, mut ss) = (0.0, 0.0, 0.0);
        for i in 0..n {
            let (ux, uy) = (s[i].x - cs.x, s[i].y - cs.y);
            let (vx, vy) = (d[i].x - cd.x, d[i].y - cd.y);
            sab += ux * vx + uy * vy;
            scr += ux * vy - uy * vx;
            ss += ux * ux + uy * uy;
        }
        if !(ss > 1e-9) {
            return None;
        }
        let angle = scr.atan2(sab);
        let k = if mode == FitMode::Similar { sab.hypot(scr) / ss } else { 1.0 };
        let (sin, cos) = angle.sin_cos();
        let (a, b, c, dd) = (cos * k, sin * k, -sin * k, cos * k);
        [a, b, c, dd, cd.x - (a * cs.x + c * cs.y), cd.y - (b * cs.x + dd * cs.y)]
    };
    if !matrix.iter().all(|v| v.is_finite()) {
        return None;
    }
    let transform = Affine::new(matrix);
    let errs: Vec<f64> = s
        .iter()
        .zip(d)
        .map(|(p, q)| {
            let r = transform * *p;
            r.distance(*q)
        })
        .collect();
    let rms = (errs.iter().map(|e| e * e).sum::<f64>() / n as f64).sqrt();
    let max_err = errs.iter().copied().fold(0.0, f64::max);
    let sx = matrix[0].hypot(matrix[1]);
    let sy = matrix[2].hypot(matrix[3]);
    let dist_ratio = (n == 2).then(|| {
        let ds = s[0].distance(s[1]);
        let dm = d[0].distance(d[1]);
        (ds > 1e-9).then_some(dm / ds)
    }).flatten();
    Some(Fit { transform, rms, max_err, errs, scale: (sx + sy) / 2.0, angle: matrix[1].atan2(matrix[0]).to_degrees(), dist_ratio })
}

/// The three registration-mark positions around `design` on a `w × h` bed: top-left, top-right
/// and bottom-left, each `margin + size/2` outside the design, clamped inside the bed.
pub fn mark_places(design: Rect, size: f64, margin: f64, bed: (f64, f64)) -> [Point; 3] {
    let offset = margin + size / 2.0;
    let half = size * 0.7;
    let clamp = |v: f64, hi: f64| v.min(hi - half).max(half);
    let places = [
        (design.x0 - offset, design.y0 - offset),
        (design.x1 + offset, design.y0 - offset),
        (design.x0 - offset, design.y1 + offset),
    ];
    places.map(|(x, y)| Point::new(clamp(x, bed.0), clamp(y, bed.1)))
}

/// A registration mark centred on the origin: a circle with a cross extending slightly past it.
pub fn mark_path(size: f64) -> BezPath {
    let r = size / 2.0;
    let mut path = crate::ellipse_path(r, r);
    let a = r * 1.4;
    path.move_to(Point::new(-a, 0.0));
    path.line_to(Point::new(a, 0.0));
    path.move_to(Point::new(0.0, -a));
    path.line_to(Point::new(0.0, a));
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rigid_and_affine_fits_recover_known_placements() {
        let src = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(0.0, 60.0)];
        let a = 12.0f64.to_radians();
        let rigid = Affine::translate((5.0, -3.0)) * Affine::rotate(a);
        let dst: Vec<Point> = src.iter().map(|p| rigid * *p).collect();
        let fit = fit_transform(&src[..2], &dst[..2], FitMode::Rigid).unwrap();
        assert!(fit.max_err < 1e-9);
        assert!((fit.angle - 12.0).abs() < 1e-9);
        assert!((fit.scale - 1.0).abs() < 1e-9);
        assert!(fit.dist_ratio.is_some_and(|r| (r - 1.0).abs() < 1e-9));

        // Similarity fits uniform scale; affine additionally tolerates a sheared print.
        let scaled: Vec<Point> = src.iter().map(|p| Affine::scale(1.02) * *p).collect();
        let s = fit_transform(&src, &scaled, FitMode::Similar).unwrap();
        assert!((s.scale - 1.02).abs() < 1e-9 && s.max_err < 1e-9);
        assert!(fit_transform(&src[..2], &scaled[..2], FitMode::Affine).is_none(), "affine needs 3 marks");
        let skewed = Affine::new([1.0, 0.02, 0.03, 1.0, 4.0, 5.0]);
        let dst: Vec<Point> = src.iter().map(|p| skewed * *p).collect();
        let f = fit_transform(&src, &dst, FitMode::Affine).unwrap();
        assert!(f.max_err < 1e-9);
        let collinear = [Point::new(0.0, 0.0), Point::new(50.0, 0.0), Point::new(100.0, 0.0)];
        assert!(fit_transform(&collinear, &src, FitMode::Affine).is_none());
    }

    #[test]
    fn marks_sit_outside_the_design_and_stay_on_the_bed() {
        let marks = mark_places(Rect::new(20.0, 20.0, 80.0, 60.0), 6.0, 4.0, (200.0, 150.0));
        assert_eq!(marks, [Point::new(13.0, 13.0), Point::new(87.0, 13.0), Point::new(13.0, 67.0)]);
        let edge = mark_places(Rect::new(-10.0, -10.0, 260.0, 160.0), 6.0, 4.0, (200.0, 150.0));
        assert!(edge.iter().all(|p| p.x >= 4.19 && p.x <= 195.81 && p.y >= 4.19 && p.y <= 145.81));
        assert!(crate::valid_path(&mark_path(6.0)));
    }
}
