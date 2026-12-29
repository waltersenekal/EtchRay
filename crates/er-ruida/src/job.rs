//! Encodes a Ruida job as a command stream.
//!
//! Structure follows the open-source MeerK40t `rdjob` writer: file header with
//! bounds, per-layer settings table, then per-layer bodies of travel and cut
//! moves, and a footer with the file checksum. The output is a list of
//! individual commands (unscrambled), so the transport can split packets on
//! command boundaries.
//!
//! Layers flagged [`RdLayer::scan`] are written as Ruida scan layers (work mode 2),
//! the way LightBurn writes plain horizontal fill layers: the controller runs the
//! scan acceleration itself, so stock overscan is not needed. The byte sequence
//! follows KizamuBeam's LightBurn-compared Ruida scan-layer writer
//! (GPL-3.0-or-later; see NOTICE).

use crate::codec::{encode14, encode35, encode_color, encode_coord, encode_power, encode_speed};

/// One layer of a job, already in machine coordinates (µm from the machine origin).
#[derive(Debug, Clone, PartialEq)]
pub struct RdLayer {
    /// Head speed in mm/s.
    pub speed: f64,
    /// Power in percent (laser 1).
    pub min_power: f64,
    pub max_power: f64,
    pub color: [u8; 3],
    pub air_assist: bool,
    /// Plain horizontal scan fill: write as a Ruida scan layer (work mode 2).
    pub scan: bool,
    /// Polylines in order. Closed shapes must repeat their first point at the end.
    pub paths: Vec<RdPath>,
}

/// A polyline, cut with the laser on, or traversed with it off (e.g. overscan run-ups).
#[derive(Debug, Clone, PartialEq)]
pub struct RdPath {
    pub points: Vec<(i64, i64)>,
    pub laser: bool,
}

impl RdPath {
    pub fn cut(points: Vec<(i64, i64)>) -> Self {
        Self { points, laser: true }
    }
}

/// Largest relative move, in µm. Larger moves use absolute coordinates.
const MAX_RELATIVE: i64 = 8191;

#[derive(Default)]
struct Writer {
    cmds: Vec<Vec<u8>>,
    pos: Option<(i64, i64)>,
    /// Total laser-on path length in µm (for the scan-layer footer).
    cut_len: f64,
}

impl Writer {
    fn cmd(&mut self, parts: &[&[u8]]) {
        self.cmds.push(parts.concat());
    }

    fn xy(&mut self, op_abs: u8, op_rel: u8, op_rel_x: u8, op_rel_y: u8, to: (i64, i64), laser: bool) {
        let (dx, dy) = match self.pos {
            Some((x, y)) => (to.0 - x, to.1 - y),
            None => (i64::MAX, i64::MAX),
        };
        if dx == 0 && dy == 0 {
            return;
        }
        if laser && self.pos.is_some() {
            self.cut_len += (dx as f64).hypot(dy as f64);
        }
        if dx.abs() > MAX_RELATIVE || dy.abs() > MAX_RELATIVE {
            self.cmd(&[&[op_abs], &encode_coord(to.0), &encode_coord(to.1)]);
        } else if dy == 0 {
            self.cmd(&[&[op_rel_x], &encode14(dx)]);
        } else if dx == 0 {
            self.cmd(&[&[op_rel_y], &encode14(dy)]);
        } else {
            self.cmd(&[&[op_rel], &encode14(dx), &encode14(dy)]);
        }
        self.pos = Some(to);
    }

    fn travel(&mut self, to: (i64, i64)) {
        self.xy(0x88, 0x89, 0x8A, 0x8B, to, false);
    }

    fn cut(&mut self, to: (i64, i64)) {
        self.xy(0xA8, 0xA9, 0xAA, 0xAB, to, true);
    }

    /// Scan-layer travel: plain relative move (0x89), or absolute when forced or too far.
    fn scan_travel(&mut self, to: (i64, i64), force_abs: &mut bool) {
        let (dx, dy) = match self.pos {
            Some((x, y)) => (to.0 - x, to.1 - y),
            None => (i64::MAX, i64::MAX),
        };
        if dx == 0 && dy == 0 {
            return;
        }
        if *force_abs || dx.abs() > MAX_RELATIVE || dy.abs() > MAX_RELATIVE {
            self.cmd(&[&[0x88], &encode_coord(to.0), &encode_coord(to.1)]);
        } else {
            self.cmd(&[&[0x89], &encode14(dx), &encode14(dy)]);
        }
        self.pos = Some(to);
        *force_abs = false;
    }

    /// Scan-layer cut: every scan line is one absolute cut (0xA8).
    fn scan_cut(&mut self, to: (i64, i64)) {
        let (dx, dy) = match self.pos {
            Some((x, y)) => (to.0 - x, to.1 - y),
            None => (i64::MAX, i64::MAX),
        };
        if dx == 0 && dy == 0 {
            return;
        }
        if self.pos.is_some() {
            self.cut_len += (dx as f64).hypot(dy as f64);
        }
        self.cmd(&[&[0xA8], &encode_coord(to.0), &encode_coord(to.1)]);
        self.pos = Some(to);
    }

    fn layer_end(&mut self) {
        self.cmd(&[&[0xE7, 0x00]]);
        self.cmd(&[&[0xCA, 0x01, 0x00]]);
        self.cmd(&[&[0xCA, 0x01, 0x30]]);
    }
}

type Bounds = ((i64, i64), (i64, i64));

fn bounds<'a>(points: impl Iterator<Item = &'a (i64, i64)>) -> Option<Bounds> {
    points.fold(None, |acc, &(x, y)| match acc {
        None => Some(((x, y), (x, y))),
        Some(((x0, y0), (x1, y1))) => Some(((x0.min(x), y0.min(y)), (x1.max(x), y1.max(y)))),
    })
}

/// Whether a layer can safely be written as a scan layer: only straight horizontal laser spans.
fn can_be_scan(layer: &RdLayer) -> bool {
    layer.scan
        && layer.paths.iter().any(|p| p.laser && p.points.len() >= 2)
        && layer.paths.iter().all(|p| p.points.len() < 2 || !p.laser || (p.points.len() == 2 && p.points[0].1 == p.points[1].1))
}

/// Builds the command stream for `layers`. Returns `None` if there is nothing to cut.
pub fn encode_job(layers: &[RdLayer]) -> Option<Vec<Vec<u8>>> {
    let layers: Vec<&RdLayer> = layers.iter().filter(|l| l.paths.iter().any(|p| p.laser && p.points.len() >= 2)).collect();
    let ((min_x, min_y), (max_x, max_y)) = bounds(layers.iter().flat_map(|l| l.paths.iter().flat_map(|p| &p.points)))?;
    let scan_flags: Vec<bool> = layers.iter().map(|l| can_be_scan(l)).collect();
    let any_scan = scan_flags.iter().any(|&s| s);
    let mut w = Writer::default();
    let pair = |a: i64, b: i64| [encode_coord(a), encode_coord(b)].concat();

    // --- File header.
    w.cmd(&[&[0xD8, 0x10]]); // reference point mode (as written by MeerK40t)
    w.cmd(&[&[0xE6, 0x01]]); // set absolute
    w.cmd(&[&[0xF0]]); // reference point set
    w.cmd(&[&[0xF1, 0x02, 0x00]]); // block cutting off
    w.cmd(&[&[0xD8, 0x00]]); // start process
    w.cmd(&[&[0xE7, 0x06], &pair(0, 0)]); // feed repeat
    w.cmd(&[&[0xE7, 0x38, 0x00]]); // feed auto-pause off
    // Job extents. Corner order matches MeerK40t's writer (X reversed relative to the design view).
    w.cmd(&[&[0xE7, 0x03], &pair(max_x, min_y)]); // process top-left
    w.cmd(&[&[0xE7, 0x07], &pair(min_x, max_y)]); // process bottom-right
    w.cmd(&[&[0xE7, 0x50], &pair(max_x, min_y)]); // document min point
    w.cmd(&[&[0xE7, 0x51], &pair(min_x, max_y)]); // document max point
    w.cmd(&[&[0xE7, 0x04], &[1, 1, 0, 0, 0, 0, 0].map(encode14).concat()]); // process repeat: once
    w.cmd(&[&[0xE7, 0x05, 0x00]]); // array direction

    // --- Layer settings table.
    for (part, layer) in layers.iter().enumerate() {
        let p = part as u8;
        let ((lx0, ly0), (lx1, ly1)) = bounds(layer.paths.iter().flat_map(|p| &p.points)).expect("non-empty layer");
        w.cmd(&[&[0xC9, 0x04, p], &encode_speed(layer.speed)]);
        w.cmd(&[&[0xC6, 0x31, p], &encode_power(layer.min_power)]);
        w.cmd(&[&[0xC6, 0x32, p], &encode_power(layer.max_power)]);
        w.cmd(&[&[0xC6, 0x41, p], &encode_power(0.0)]);
        w.cmd(&[&[0xC6, 0x42, p], &encode_power(0.0)]);
        w.cmd(&[&[0xCA, 0x06, p], &encode_color(layer.color)]);
        w.cmd(&[&[0xCA, 0x41, p, if scan_flags[part] { 0x02 } else { 0x00 }]]); // work mode: vector / scan
        w.cmd(&[&[0xE7, 0x52, p], &pair(lx0, ly0)]);
        w.cmd(&[&[0xE7, 0x53, p], &pair(lx1, ly1)]);
        w.cmd(&[&[0xE7, 0x61, p], &pair(lx0, ly0)]);
        w.cmd(&[&[0xE7, 0x62, p], &pair(lx1, ly1)]);
    }
    w.cmd(&[&[0xCA, 0x22, (layers.len() - 1) as u8]]); // highest layer index
    for axis in [0u8, 1] {
        w.cmd(&[&[0xE7, 0x54, axis], &encode_coord(0)]); // pen offset
    }
    for axis in [0u8, 1] {
        w.cmd(&[&[0xE7, 0x55, axis], &encode_coord(0)]); // layer offset
    }
    w.cmd(&[&[0xF1, 0x03], &pair(0, 0)]); // display offset
    w.cmd(&[&[0xE7, 0x0A], &encode_coord(0)]); // feed info

    // --- Single-element array wrapper.
    w.cmd(&[&[0xEA, 0x00]]);
    w.cmd(&[&[0xE7, 0x60, 0x00]]);
    w.cmd(&[&[0xE7, 0x0B, 0x00]]);
    w.cmd(&[&[0xE7, 0x13], &pair(min_x, min_y)]);
    w.cmd(&[&[0xE7, 0x17], &pair(max_x, max_y)]);
    w.cmd(&[&[0xE7, 0x23], &pair(0, 0)]);
    w.cmd(&[&[0xE7, 0x24, 0x00]]);
    // Array repeat: one element. The trailing values are copied from MeerK40t's known-working output.
    w.cmd(&[&[0xE7, 0x08], &[1, 1, 0, 1123, -3328, 4, 3480].map(encode14).concat()]);

    // --- Layer bodies.
    for (part, layer) in layers.iter().enumerate() {
        if part > 0 {
            // A scan layer is closed differently from a vector layer.
            let prev_scan = scan_flags[part - 1];
            let next_scan = scan_flags[part];
            if prev_scan && next_scan {
                w.cmd(&[&[0xE7, 0x00]]);
            } else {
                w.layer_end();
            }
        }
        if scan_flags[part] {
            let idx = part as u8;
            w.cmd(&[&[0xCA, 0x01, 0x01]]);
            w.cmd(&[&[0xCA, 0x02, idx]]);
            w.cmd(&[&[0xCA, 0x01, 0x30]]);
            w.cmd(&[&[0xCA, 0x01, 0x10]]); // laser device 0
            w.cmd(&[&[0xCA, 0x01, if layer.air_assist { 0x13 } else { 0x12 }]]);
            w.cmd(&[&[0xC9, 0x02], &encode_speed(layer.speed)]);
            w.cmd(&[&[0xC6, 0x01], &encode_power(layer.min_power)]);
            w.cmd(&[&[0xC6, 0x02], &encode_power(layer.max_power)]);
            w.cmd(&[&[0xC6, 0x12], &encode35(0)]); // laser on delay
            w.cmd(&[&[0xC6, 0x13], &encode35(0)]); // laser off delay
            w.cmd(&[&[0xCA, 0x03, 0x01]]); // enable laser tube
            let mut force_abs = true;
            for path in layer.paths.iter().filter(|p| p.points.len() >= 2) {
                w.scan_travel(path.points[0], &mut force_abs);
                for &pt in &path.points[1..] {
                    if path.laser {
                        w.scan_cut(pt);
                    } else {
                        w.scan_travel(pt, &mut force_abs);
                    }
                }
            }
        } else {
            w.cmd(&[&[0xCA, 0x02, part as u8]]); // layer number
            w.cmd(&[&[0xCA, 0x01, 0x10]]); // laser device 0
            w.cmd(&[&[0xCA, 0x01, if layer.air_assist { 0x13 } else { 0x12 }]]);
            w.cmd(&[&[0xC9, 0x02], &encode_speed(layer.speed)]);
            w.cmd(&[&[0xC6, 0x12], &encode35(0)]); // laser on delay
            w.cmd(&[&[0xC6, 0x13], &encode35(0)]); // laser off delay
            w.cmd(&[&[0xC6, 0x01], &encode_power(layer.min_power)]);
            w.cmd(&[&[0xC6, 0x02], &encode_power(layer.max_power)]);
            w.cmd(&[&[0xC6, 0x21], &encode_power(0.0)]);
            w.cmd(&[&[0xC6, 0x22], &encode_power(0.0)]);
            w.cmd(&[&[0xCA, 0x03, 0x01]]); // enable laser tube
            for path in layer.paths.iter().filter(|p| p.points.len() >= 2) {
                w.travel(path.points[0]);
                for &pt in &path.points[1..] {
                    if path.laser {
                        w.cut(pt);
                    } else {
                        w.travel(pt);
                    }
                }
            }
        }
    }

    // --- Footer: layer end, optional scan totals, file checksum (including the EOF byte), EOF.
    if scan_flags.last() == Some(&true) {
        w.cmd(&[&[0xE7, 0x00]]);
    } else {
        w.layer_end();
    }
    if any_scan {
        let len = encode35((w.cut_len / 1000.0).round() as i64);
        w.cmd(&[&[0xEB, 0xE7, 0x00, 0xDA, 0x01, 0x06, 0x20], &len, &len]);
    }
    let sum: i64 = w.cmds.iter().flatten().map(|&b| b as i64).sum::<i64>() + 0xD7;
    w.cmd(&[&[0xE5, 0x05], &encode35(sum)]);
    w.cmd(&[&[0xD7]]);
    Some(w.cmds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(cmds: &[Vec<u8>]) -> Vec<u8> {
        cmds.iter().flatten().copied().collect()
    }

    #[test]
    fn scan_layers_use_work_mode_2_and_absolute_cuts() {
        let scan = RdLayer {
            speed: 100.0,
            min_power: 20.0,
            max_power: 20.0,
            color: [255, 0, 0],
            air_assist: false,
            scan: true,
            paths: vec![
                RdPath { points: vec![(0, 0), (10000, 0)], laser: false },
                RdPath::cut(vec![(0, 0), (10000, 0)]),
                RdPath { points: vec![(10000, 0), (10000, 1000)], laser: false },
                RdPath::cut(vec![(10000, 1000), (0, 1000)]),
            ],
        };
        let cmds = encode_job(&[scan]).expect("job");
        let bytes = flat(&cmds);
        assert!(bytes.windows(4).any(|w| w == [0xCA, 0x41, 0x00, 0x02]), "scan work mode");
        // Layer start sequence for a scan layer.
        assert!(bytes.windows(5).any(|w| w == [0xCA, 0x01, 0x01, 0xCA, 0x02]), "scan layer start");
        // Every laser cut is an absolute A8 command; two scan lines.
        let cuts = cmds.iter().filter(|c| c.first() == Some(&0xA8)).count();
        assert_eq!(cuts, 2);
        // Relative travel between the lines (0x89), not a vector axis-only move.
        assert!(cmds.iter().any(|c| c.first() == Some(&0x89)), "relative travel");
        // Scan footer carries the total laser-on length (2 × 10 mm = 20 mm).
        assert!(bytes.windows(7).any(|w| w == [0xEB, 0xE7, 0x00, 0xDA, 0x01, 0x06, 0x20]), "scan footer");
        let footer = &cmds[cmds.len() - 3];
        assert_eq!(footer.len(), 17);
        assert_eq!(crate::codec::decode35(footer[7..12].try_into().unwrap()), 20);
        assert_eq!(cmds.last().unwrap(), &vec![0xD7]);
    }

    #[test]
    fn non_horizontal_or_vector_layers_stay_vector() {
        let layer = RdLayer {
            speed: 100.0,
            min_power: 20.0,
            max_power: 20.0,
            color: [255, 0, 0],
            air_assist: false,
            scan: true,
            paths: vec![RdPath::cut(vec![(0, 0), (10000, 1000)])],
        };
        assert!(!can_be_scan(&layer));
        let bytes = flat(&encode_job(&[layer]).unwrap());
        assert!(bytes.windows(4).any(|w| w == [0xCA, 0x41, 0x00, 0x00]));
        assert!(!bytes.windows(7).any(|w| w == [0xEB, 0xE7, 0x00, 0xDA, 0x01, 0x06, 0x20]));
    }
}
