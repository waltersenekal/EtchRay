//! Intermediate toolpath types, adapted from Tlaku (MIT; see LICENSE).

use crate::Point;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Move {
    /// Rapid move with the laser off.
    Travel { to: Point },
    /// Move at the block's speed with the laser at `power_pct` (0-100).
    Cut { to: Point, power_pct: f64 },
    /// Dwell at `to` for `ms` milliseconds (skipped with a warning on M2 Nano).
    Dwell { to: Point, ms: f64, power_pct: f64 },
}

impl Move {
    pub fn to(&self) -> Point {
        match *self {
            Move::Travel { to } | Move::Cut { to, .. } | Move::Dwell { to, .. } => to,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerMode {
    #[default]
    Dynamic,
    Constant,
}

/// Moves sharing a speed and settings, normally one layer or pass.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolpathBlock {
    pub label: String,
    pub speed_mm_min: f64,
    pub air_assist: bool,
    pub power_mode: PowerMode,
    pub moves: Vec<Move>,
    pub z_mm: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Toolpath {
    pub blocks: Vec<ToolpathBlock>,
}
