//! Minimal geometry and toolpath types for the K40/Lihuiyu driver.
//!
//! Adapted from Tlaku (<https://github.com/jahziel1/tlaku>) by the Tlaku contributors,
//! MIT licensed (see LICENSE). The original crate carries much more of Tlaku's document
//! model; this copy keeps only the point and toolpath types the Lihuiyu encoder needs.

pub mod toolpath;

/// A point in millimetres (origin bottom-left, Y up inside the toolpath).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn dist(self, other: Point) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}
