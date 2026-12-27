//! Trim (delete the piece of an outline between crossings) and knife (split shapes along a line).
//!
//! Outlines are worked on as fine polylines, so curved pieces that are trimmed or cut come out as
//! short straight segments (0.02 mm), which is far below what a laser resolves.

use crate::ops::{region, region_to_path};
use crate::{flatten, polyline_path, BezPath, Point, Vec2};
use geo::BooleanOps;

const TOLERANCE: f64 = 0.02;
/// Two outlines this close (mm) are touching for trimming: snapped/drawn lines often end a hair
/// short of an outline or meet it tangentially, which has no exact segment crossing.
const CONTACT_TOL: f64 = 0.02;

/// Splits a path into its subpaths (each starting with a move-to).
fn split_subpaths(path: &BezPath) -> Vec<BezPath> {
    let mut out: Vec<BezPath> = Vec::new();
    for el in path.elements() {
        if matches!(el, crate::PathEl::MoveTo(_)) || out.is_empty() {
            out.push(BezPath::new());
        }
        out.last_mut().unwrap().push(*el);
    }
    out
}

/// Where segment a0→a1 crosses b0→b1, as a fraction along a (0..=1).
fn crossing(a0: Point, a1: Point, b0: Point, b1: Point) -> Option<f64> {
    let (r, s) = (a1 - a0, b1 - b0);
    let denom = r.cross(s);
    if denom.abs() < 1e-12 {
        return None;
    }
    let q = b0 - a0;
    let t = q.cross(s) / denom;
    let u = q.cross(r) / denom;
    ((-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u)).then_some(t.clamp(0.0, 1.0))
}

/// A polyline with its cumulative lengths.
struct Poly {
    pts: Vec<Point>,
    len: Vec<f64>,
    closed: bool,
}

impl Poly {
    fn new(mut pts: Vec<Point>, closed: bool) -> Self {
        if closed && pts.len() > 1 && pts.first() != pts.last() {
            pts.push(pts[0]);
        }
        let mut len = vec![0.0];
        for w in pts.windows(2) {
            len.push(len.last().unwrap() + w[0].distance(w[1]));
        }
        Self { pts, len, closed }
    }

    fn total(&self) -> f64 {
        *self.len.last().unwrap_or(&0.0)
    }

    fn at(&self, s: f64) -> Point {
        let i = self.len.partition_point(|&l| l <= s).clamp(1, self.pts.len() - 1);
        let seg = (self.len[i] - self.len[i - 1]).max(1e-12);
        self.pts[i - 1].lerp(self.pts[i], ((s - self.len[i - 1]) / seg).clamp(0.0, 1.0))
    }

    /// The part between distances `a` and `b` (a < b), as points.
    fn piece(&self, a: f64, b: f64) -> Vec<Point> {
        let mut out = vec![self.at(a)];
        for (p, &l) in self.pts.iter().zip(&self.len) {
            if l > a + 1e-9 && l < b - 1e-9 {
                out.push(*p);
            }
        }
        out.push(self.at(b));
        out
    }

    /// The part of a closed loop from distance `a` to `b` along increasing distance, wrapping past
    /// the start when needed. Distances may lie outside `0..total`.
    fn arc(&self, a: f64, b: f64) -> Vec<Point> {
        let total = self.total();
        if !self.closed || total <= 0.0 {
            return Vec::new();
        }
        let start = a.rem_euclid(total);
        let span = (b - a).clamp(0.0, total);
        let end = start + span;
        if end <= total {
            self.piece(start, end)
        } else {
            let mut pts = self.piece(start, total);
            let mut tail = self.piece(0.0, end - total);
            if !tail.is_empty() {
                tail.remove(0);
            }
            pts.extend(tail);
            pts
        }
    }

    /// Nearest distance along the polyline to `p`, and how far `p` is from it.
    fn project(&self, p: Point) -> (f64, f64) {
        let mut best = (0.0, f64::MAX);
        for (i, w) in self.pts.windows(2).enumerate() {
            let d = w[1] - w[0];
            let t = if d.hypot2() > 0.0 { ((p - w[0]).dot(d) / d.hypot2()).clamp(0.0, 1.0) } else { 0.0 };
            let dist = p.distance(w[0] + d * t);
            if dist < best.1 {
                best = (self.len[i] + t * d.hypot(), dist);
            }
        }
        best
    }

    /// Distances along this polyline where it crosses `other`, or where `other`'s endpoints come
    /// within `contact_tol` of it (tangent touches and tiny gaps), excluding touching neighbours of
    /// itself when `same`.
    fn crossings_with(&self, other: &Poly, same: bool, contact_tol: f64) -> Vec<f64> {
        let mut out = Vec::new();
        for (i, a) in self.pts.windows(2).enumerate() {
            for (j, b) in other.pts.windows(2).enumerate() {
                if same {
                    // Skip a segment against itself and its neighbours (they share end points).
                    let n = self.pts.len() - 1;
                    let adjacent = i == j || i + 1 == j || j + 1 == i || (self.closed && ((i == 0 && j == n - 1) || (j == 0 && i == n - 1)));
                    if adjacent {
                        continue;
                    }
                }
                if let Some(t) = crossing(a[0], a[1], b[0], b[1]) {
                    out.push(self.len[i] + t * (self.len[i + 1] - self.len[i]));
                }
                if contact_tol > 0.0 {
                    let d = a[1] - a[0];
                    let len2 = d.hypot2();
                    if len2 > 1e-18 {
                        for p in [b[0], b[1]] {
                            let u = ((p - a[0]).dot(d) / len2).clamp(0.0, 1.0);
                            if p.distance(a[0] + d * u) <= contact_tol {
                                out.push(self.len[i] + u * (self.len[i + 1] - self.len[i]));
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

fn polys(path: &BezPath) -> Vec<Poly> {
    flatten(path, TOLERANCE).into_iter().filter(|l| l.points.len() >= 2).map(|l| Poly::new(l.points, l.closed)).collect()
}

/// Works out what trimming `target` at `at` does: the new outline and the piece that is removed.
/// `None` when nothing is under `at` or a closed outline has no crossings to trim between.
fn trim_parts(target: &BezPath, cutters: &[BezPath], at: Point, tol: f64) -> Option<(BezPath, Vec<Point>)> {
    let subs = split_subpaths(target);
    // Which subpath is under the click.
    let (hit, poly, s_click) = subs
        .iter()
        .enumerate()
        .filter_map(|(i, sp)| {
            let p = polys(sp).into_iter().next()?;
            let (s, d) = p.project(at);
            (d <= tol).then_some((i, p, s, d))
        })
        .min_by(|a, b| a.3.total_cmp(&b.3))
        .map(|(i, p, s, _)| (i, p, s))?;
    let mut cuts: Vec<f64> = Vec::new();
    for (i, sp) in subs.iter().enumerate() {
        for other in polys(sp) {
            cuts.extend(poly.crossings_with(&other, i == hit, CONTACT_TOL));
        }
    }
    for c in cutters {
        for other in polys(c) {
            cuts.extend(poly.crossings_with(&other, false, CONTACT_TOL));
        }
    }
    let total = poly.total();
    let eps = 1e-6;
    cuts.retain(|s| *s > eps && *s < total - eps || poly.closed);
    cuts.sort_by(|a, b| a.total_cmp(b));
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let below = cuts.iter().copied().rev().find(|&s| s < s_click - eps);
    let above = cuts.iter().copied().find(|&s| s > s_click + eps);
    let mut kept: Vec<(Vec<Point>, bool)> = Vec::new();
    let removed;
    if poly.closed {
        // Keep the rest of the loop: from the crossing after the click, round to the one before it.
        let (lo, hi) = match (below, above) {
            (Some(lo), Some(hi)) => (lo, hi),
            // Only crossings on one side: wrap around the loop to find the other.
            (None, Some(hi)) if cuts.len() >= 2 => (*cuts.last().unwrap() - total, hi),
            (Some(lo), None) if cuts.len() >= 2 => (lo, cuts[0] + total),
            _ => return None,
        };
        removed = poly.arc(lo, hi);
        let mut pts = if hi <= total { poly.piece(hi, total) } else { Vec::new() };
        let wrap_end = if lo < 0.0 { lo + total } else { lo };
        let start = if hi > total { hi - total } else { 0.0 };
        let mut tail = poly.piece(start, wrap_end);
        if !pts.is_empty() {
            tail.remove(0);
        }
        pts.extend(tail);
        kept.push((pts, false));
    } else {
        let lo = below.unwrap_or(0.0);
        let hi = above.unwrap_or(total);
        removed = poly.piece(lo, hi);
        if lo > eps {
            kept.push((poly.piece(0.0, lo), false));
        }
        if hi < total - eps {
            kept.push((poly.piece(hi, total), false));
        }
    }
    let mut out = BezPath::new();
    for (i, sp) in subs.iter().enumerate() {
        if i == hit {
            for (pts, closed) in &kept {
                if pts.len() >= 2 {
                    out.extend(polyline_path(pts, *closed));
                }
            }
        } else {
            out.extend(sp.iter());
        }
    }
    Some((out, removed))
}

/// Removes the piece of `target`'s outline under `at` (within `tol`), between its nearest crossings
/// with `cutters` (and with itself) on either side. Open outlines are trimmed back to their ends if
/// there's no crossing that way. Returns the new outline (possibly empty), or `None` if nothing was
/// under `at` or a closed outline has no crossings to trim between.
pub fn trim(target: &BezPath, cutters: &[BezPath], at: Point, tol: f64) -> Option<BezPath> {
    trim_parts(target, cutters, at, tol).map(|(trimmed, _)| trimmed)
}

/// The piece of `target`'s outline that [`trim`] would remove at `at`, as an open path (for a
/// hover preview). `None` when [`trim`] would do nothing.
pub fn trim_removed(target: &BezPath, cutters: &[BezPath], at: Point, tol: f64) -> Option<BezPath> {
    let (_, removed) = trim_parts(target, cutters, at, tol)?;
    (removed.len() >= 2).then(|| polyline_path(&removed, false))
}

/// Where the ray from `origin` along `dir` meets segment `a`→`b`, as the positive distance from
/// `origin`, or `None` when parallel or behind the ray.
fn ray_hit(origin: Point, dir: Vec2, a: Point, b: Point) -> Option<f64> {
    let s = b - a;
    let denom = dir.cross(s);
    if denom.abs() < 1e-12 {
        return None;
    }
    let q = a - origin;
    let t = q.cross(s) / denom;
    let u = q.cross(dir) / denom;
    (t > 1e-6 && (-1e-9..=1.0 + 1e-9).contains(&u)).then_some(t)
}

/// Extends the open end of `target` nearest `at` (within `tol`) along its last segment until it
/// meets `cutters` (or another subpath of the same path). Returns the new outline, or `None` if
/// nothing is under `at`, the end is closed, or there is no outline ahead of it.
pub fn extend(target: &BezPath, cutters: &[BezPath], at: Point, tol: f64) -> Option<BezPath> {
    let subs = split_subpaths(target);
    let (hit, poly, s_click) = subs
        .iter()
        .enumerate()
        .filter_map(|(i, sp)| {
            let p = polys(sp).into_iter().next()?;
            let (s, d) = p.project(at);
            (d <= tol).then_some((i, p, s, d))
        })
        .min_by(|a, b| a.3.total_cmp(&b.3))
        .map(|(i, p, s, _)| (i, p, s))?;
    if poly.closed || poly.pts.len() < 2 {
        return None;
    }
    let total = poly.total();
    if total <= 1e-9 {
        return None;
    }
    let extend_start = s_click <= total * 0.5;
    let last = poly.pts.len() - 1;
    let (origin, prev) = if extend_start { (poly.pts[0], poly.pts[1]) } else { (poly.pts[last], poly.pts[last - 1]) };
    let d = origin - prev;
    if d.hypot() <= 1e-9 {
        return None;
    }
    let dir = d.normalize();
    let mut best: Option<f64> = None;
    let mut consider = |sp: &BezPath| {
        for other in polys(sp) {
            for w in other.pts.windows(2) {
                if let Some(t) = ray_hit(origin, dir, w[0], w[1])
                    && best.is_none_or(|b| t < b)
                {
                    best = Some(t);
                }
            }
        }
    };
    for (i, sp) in subs.iter().enumerate() {
        if i != hit {
            consider(sp);
        }
    }
    for c in cutters {
        consider(c);
    }
    let tip = origin + dir * best?;
    let mut pts = poly.pts.clone();
    if extend_start {
        pts[0] = tip;
    } else {
        *pts.last_mut().expect("checked above") = tip;
    }
    let mut out = BezPath::new();
    for (i, sp) in subs.iter().enumerate() {
        if i == hit {
            out.extend(polyline_path(&pts, false));
        } else {
            out.extend(sp.iter());
        }
    }
    Some(out)
}

/// Splits `path` along the line through `a` and `b`: closed regions it fully crosses become two
/// shapes (one on each side); open lines it crosses are cut at the crossings. Returns the pieces, or
/// `None` if the knife misses.
pub fn knife(path: &BezPath, a: Point, b: Point) -> Option<Vec<BezPath>> {
    let d = b - a;
    if d.hypot() < 1e-9 {
        return None;
    }
    let knife_line = Poly::new(vec![a, b], false);
    let lines = polys(path);
    let crosses: usize = lines.iter().map(|l| knife_line.crossings_with(l, false, 0.0).len()).sum();
    if crosses == 0 {
        return None;
    }
    let closed = lines.iter().all(|l| l.closed);
    if closed {
        // A closed shape must be crossed right through (in and out) by the drawn line.
        if crosses < 2 {
            return None;
        }
        let dir = d.normalize();
        let n = Vec2::new(-dir.y, dir.x);
        let far = 1e5;
        let side = |s: f64| {
            let pts = [a - dir * far, a + dir * far, a + dir * far + n * (far * s), a - dir * far + n * (far * s)];
            region(&polyline_path(&pts, true))
        };
        let shape = region(path);
        let pieces: Vec<BezPath> = [side(1.0), side(-1.0)].iter().map(|h| region_to_path(&shape.intersection(h))).filter(|p| !p.elements().is_empty()).collect();
        return (pieces.len() == 2).then_some(pieces);
    }
    // Open lines: cut at each crossing.
    let mut out = Vec::new();
    for l in &lines {
        let mut cuts = l.crossings_with(&knife_line, false, 0.0);
        cuts.sort_by(|x, y| x.total_cmp(y));
        let mut start = 0.0;
        for c in cuts.into_iter().chain([l.total()]) {
            if c - start > 1e-6 {
                out.push(polyline_path(&l.piece(start, c), false));
            }
            start = c;
        }
    }
    Some(out)
}
