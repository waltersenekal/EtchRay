//! Camera fine tuning and portable camera calibration profiles.
//!
//! The fine-tune layer corrects residual offset, scale and rotation after the four-point
//! alignment, without repeating the alignment. Profiles carry the homography and fine tuning
//! between computers; only these known, validated calibration fields are stored.
//! Adapted from KizamuBeam's camera profile/fine-tuning approach (GPL-3.0-or-later, see NOTICE).

use crate::Homography;
use serde::{Deserialize, Serialize};

pub const PROFILE_SCHEMA: &str = "etchray.camera-profile";
pub const PROFILE_VERSION: u32 = 1;
/// Largest accepted camera profile file, in bytes.
pub const MAX_PROFILE_BYTES: usize = 256 * 1024;

/// Residual correction in bed millimetres, applied after the camera homography.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FineTune {
    pub offset_x: f64,
    pub offset_y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    /// Rotation about the bed centre in degrees; positive turns clockwise on screen (Y points down).
    pub rotation: f64,
}

impl Default for FineTune {
    fn default() -> Self {
        Self { offset_x: 0.0, offset_y: 0.0, scale_x: 1.0, scale_y: 1.0, rotation: 0.0 }
    }
}

impl FineTune {
    pub fn is_identity(&self) -> bool {
        self == &Self::default()
    }

    /// Clamps loaded values into the supported ranges; non-finite values fall back to identity.
    pub fn sanitized(&self) -> Self {
        let clamp = |v: f64, lo: f64, hi: f64, default: f64| if v.is_finite() { v.clamp(lo, hi) } else { default };
        Self {
            offset_x: clamp(self.offset_x, -10_000.0, 10_000.0, 0.0),
            offset_y: clamp(self.offset_y, -10_000.0, 10_000.0, 0.0),
            scale_x: clamp(self.scale_x, 0.1, 10.0, 1.0),
            scale_y: clamp(self.scale_y, 0.1, 10.0, 1.0),
            rotation: clamp(self.rotation, -180.0, 180.0, 0.0),
        }
    }

    /// Strict range and finiteness check for imported profiles.
    pub fn validate(&self) -> Result<(), String> {
        let ok = |v: f64, lo: f64, hi: f64| v.is_finite() && (lo..=hi).contains(&v);
        if !ok(self.offset_x, -10_000.0, 10_000.0) || !ok(self.offset_y, -10_000.0, 10_000.0) {
            return Err("fine tuning offset is outside ±10000 mm".into());
        }
        if !ok(self.scale_x, 0.1, 10.0) || !ok(self.scale_y, 0.1, 10.0) {
            return Err("fine tuning scale is outside 0.1–10".into());
        }
        if !ok(self.rotation, -180.0, 180.0) {
            return Err("fine tuning rotation is outside ±180°".into());
        }
        Ok(())
    }

    /// Applies scale about the bed centre, then rotation, then offset.
    pub fn point(&self, (x, y): (f64, f64), bed: (f64, f64)) -> (f64, f64) {
        let (cx, cy) = (bed.0 / 2.0, bed.1 / 2.0);
        let (sx, sy) = ((x - cx) * self.scale_x, (y - cy) * self.scale_y);
        let a = self.rotation.to_radians();
        let (sa, ca) = a.sin_cos();
        (cx + sx * ca - sy * sa + self.offset_x, cy + sx * sa + sy * ca + self.offset_y)
    }

    /// Row-major 3×3 homogeneous matrix of [`FineTune::point`].
    pub fn matrix(&self, bed: (f64, f64)) -> [f64; 9] {
        let (cx, cy) = (bed.0 / 2.0, bed.1 / 2.0);
        let a = self.rotation.to_radians();
        let (sa, ca) = a.sin_cos();
        let (sx, sy) = (self.scale_x, self.scale_y);
        let (a00, a01) = (sx * ca, -sy * sa);
        let (a10, a11) = (sx * sa, sy * ca);
        [a00, a01, cx - a00 * cx - a01 * cy + self.offset_x, a10, a11, cy - a10 * cx - a11 * cy + self.offset_y, 0.0, 0.0, 1.0]
    }
}

impl Homography {
    /// Builds a homography from a finite row-major 3×3 matrix with a non-zero last element.
    pub fn from_matrix(m: [f64; 9]) -> Option<Self> {
        if !m.iter().all(|v| v.is_finite()) || m[8].abs() < 1e-15 {
            return None;
        }
        Some(Self(m.map(|v| v / m[8])))
    }

    /// Composes two transforms: applies `self`, then `after`.
    pub fn then(&self, after: &Self) -> Self {
        let (a, b) = (&self.0, &after.0);
        let mut m = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                m[r * 3 + c] = b[r * 3] * a[c] + b[r * 3 + 1] * a[3 + c] + b[r * 3 + 2] * a[6 + c];
            }
        }
        Self(m)
    }
}

/// Portable calibration profile: camera alignment and residual fine tuning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraProfile {
    pub schema: String,
    pub version: u32,
    pub alignment: Option<Homography>,
    pub fine_tune: FineTune,
}

impl CameraProfile {
    pub fn new(alignment: Option<Homography>, fine_tune: FineTune) -> Self {
        Self { schema: PROFILE_SCHEMA.into(), version: PROFILE_VERSION, alignment, fine_tune }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema != PROFILE_SCHEMA || self.version != PROFILE_VERSION {
            return Err("this is not a supported EtchRay camera profile".into());
        }
        self.fine_tune.validate()?;
        if let Some(h) = &self.alignment {
            if !h.0.iter().all(|v| v.is_finite()) {
                return Err("alignment matrix contains a non-finite value".into());
            }
            let m = &h.0;
            let det = m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6]);
            if !det.is_finite() || det.abs() < 1e-15 {
                return Err("alignment matrix is singular".into());
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        if text.len() > MAX_PROFILE_BYTES {
            return Err("camera profile is too large".into());
        }
        Ok(text)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() > MAX_PROFILE_BYTES {
            return Err("camera profile file is larger than 256 KiB".into());
        }
        let profile: Self = serde_json::from_str(text).map_err(|e| format!("invalid camera profile: {e}"))?;
        profile.validate()?;
        Ok(profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fine_tune_scales_rotates_then_offsets_about_bed_centre() {
        let ft = FineTune { offset_x: 2.0, offset_y: -1.0, scale_x: 2.0, scale_y: 1.0, rotation: 90.0 };
        let (x, y) = ft.point((110.0, 100.0), (200.0, 100.0));
        // centre (100,50): delta (10,50) -> scaled (20,50) -> rotated 90° (-50,20) -> +(100,50) + offset
        assert!((x - 52.0).abs() < 1e-9, "{x}");
        assert!((y - 69.0).abs() < 1e-9, "{y}");
        let m = ft.matrix((200.0, 100.0));
        let w = m[6] * 110.0 + m[7] * 100.0 + m[8];
        let (mx, my) = ((m[0] * 110.0 + m[1] * 100.0 + m[2]) / w, (m[3] * 110.0 + m[4] * 100.0 + m[5]) / w);
        assert!((mx - x).abs() < 1e-9 && (my - y).abs() < 1e-9);
    }

    #[test]
    fn profile_round_trips_and_rejects_invalid_files() {
        let h = Homography::from_points([(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], [(0.0, 0.0), (200.0, 0.0), (200.0, 100.0), (0.0, 100.0)]).unwrap();
        let ft = FineTune { offset_x: 0.5, ..FineTune::default() };
        let p = CameraProfile::new(Some(h), ft);
        let text = p.to_json().unwrap();
        assert_eq!(CameraProfile::from_json(&text).unwrap(), p);
        assert!(CameraProfile::from_json("not json").is_err());
        let bad_version = text.replace("\"version\": 1", "\"version\": 99");
        assert!(CameraProfile::from_json(&bad_version).is_err());
        let mut bad = p.clone();
        bad.fine_tune.scale_x = 0.0;
        assert!(bad.to_json().is_err());
        let mut bad_alignment = p.clone();
        bad_alignment.alignment = Some(Homography([f64::NAN; 9]));
        assert!(bad_alignment.to_json().is_err());
        let oversized = format!("{}\"{}\": 0}}", &text[..text.len() - 1], "x".repeat(MAX_PROFILE_BYTES));
        assert!(CameraProfile::from_json(&oversized).is_err());
    }

    #[test]
    fn homography_then_composes_in_application_order() {
        let h = Homography([2.0, 0.0, 10.0, 0.0, 2.0, 20.0, 0.0, 0.0, 1.0]);
        let ft = FineTune { offset_x: 1.0, ..FineTune::default() };
        let fine = Homography::from_matrix(ft.matrix((0.0, 0.0))).unwrap();
        let both = h.then(&fine);
        assert_eq!(both.apply((5.0, 5.0)), (21.0, 30.0));
    }
}
