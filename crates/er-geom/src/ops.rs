//! Region operations on closed paths: booleans and offsetting.
//!
//! Paths are converted to filled regions with the even-odd rule (so holes in
//! compound paths stay holes), processed with the `geo` crate, and converted
//! back to paths made of closed polylines.

use crate::{flatten, BezPath, Point};
use geo::algorithm::bool_ops::FillRule;
use geo::algorithm::orient::{Direction, Orient};
use geo::{Area, BooleanOps, BoundingRect, Buffer, Contains, Coord, LineString, MultiPolygon, Polygon};
use rayon::prelude::*;

/// Flattening tolerance for region operations, in mm.
const TOLERANCE: f64 = 0.01;

/// Filled region of a path (even-odd). Open subpaths are ignored.
pub fn region(path: &BezPath) -> MultiPolygon<f64> {
    let rings: Vec<LineString<f64>> = flatten(path, TOLERANCE)
        .into_iter()
        .filter(|l| l.closed && l.points.len() >= 3)
        .map(|line| {
            let mut ring: Vec<Coord<f64>> = line.points.iter().map(|p| Coord { x: p.x, y: p.y }).collect();
            if let (Some(first), Some(last)) = (ring.first(), ring.last())
                && first != last
            {
                ring.push(*first);
            }
            LineString::new(ring)
        })
        .collect();
    match rings.len() {
        0 => MultiPolygon::new(vec![]),
        1 => MultiPolygon::new(vec![Polygon::new(rings.into_iter().next().unwrap(), vec![]).orient(Direction::Default)]),
        _ => {
            // One even-odd overlay handles all subpaths at once; a chain of pairwise XORs gets
            // quadratic on crests and ornaments made of hundreds of small contours.
            let subject = MultiPolygon::new(rings.into_iter().map(|r| Polygon::new(r, vec![])).collect());
            subject
                .boolean_op_with_fill_rule(&MultiPolygon::new(vec![]), geo::OpType::Union, FillRule::EvenOdd)
                .orient(Direction::Default)
        }
    }
}

/// Whether a ring is a sliver: average width (2 × area / perimeter) below the flattening tolerance.
/// Booleans leave these where outlines nearly touch; they have no area to cut and, drawn with
/// mitred joins, show up as long spikes.
fn is_sliver(ring: &LineString<f64>) -> bool {
    use geo::{Area, Euclidean, Length};
    let perimeter = Euclidean.length(ring);
    let area = Polygon::new(ring.clone(), vec![]).unsigned_area();
    perimeter <= 0.0 || 2.0 * area / perimeter < TOLERANCE
}

/// Path made of the outer rings and holes of a region (slivers left out).
pub fn region_to_path(region: &MultiPolygon<f64>) -> BezPath {
    let mut path = BezPath::new();
    let mut add_ring = |ring: &LineString<f64>| {
        if is_sliver(ring) {
            return;
        }
        let pts: Vec<Point> = ring.coords().map(|c| Point::new(c.x, c.y)).collect();
        // geo rings repeat the first point at the end.
        let pts = if pts.len() > 1 && pts.first() == pts.last() { &pts[..pts.len() - 1] } else { &pts[..] };
        if pts.len() >= 3 {
            path.move_to(pts[0]);
            for p in &pts[1..] {
                path.line_to(*p);
            }
            path.close_path();
        }
    };
    for poly in region {
        add_ring(poly.exterior());
        for hole in poly.interiors() {
            add_ring(hole);
        }
    }
    path
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BooleanOp {
    Union,
    /// First minus the rest.
    Subtract,
    Intersect,
}

/// Combines the regions of `paths` (in order). Returns `None` if fewer than two closed paths are given.
/// Curves stay curves where possible (see [`crate::curveops`]); shapes that can't be combined
/// that way are combined as polygons.
pub fn boolean(paths: &[BezPath], op: BooleanOp) -> Option<BezPath> {
    crate::curveops::boolean(paths, op).or_else(|| boolean_polygons(paths, op))
}

/// [`boolean`] on the shapes flattened to polygons (always works, but curves become many short lines).
pub fn boolean_polygons(paths: &[BezPath], op: BooleanOp) -> Option<BezPath> {
    let regions: Vec<_> = paths.iter().map(region).filter(|r| !r.0.is_empty()).collect();
    let (first, rest) = regions.split_first()?;
    if rest.is_empty() {
        return None;
    }
    let result = rest.iter().fold(first.clone(), |acc, r| match op {
        BooleanOp::Union => acc.union(r),
        BooleanOp::Subtract => acc.difference(r),
        BooleanOp::Intersect => acc.intersection(r),
    });
    let out = region_to_path(&result);
    crate::valid_closed_path(&out).then_some(out)
}

/// The filled region of a set of closed shapes: their union, except that a shape lying entirely
/// inside an odd number of others is a hole. Outlines are often drawn one inside another (a DXF
/// ring as two separate circles, or the concentric lines of a drawing), and filling means "stop at
/// the next line", not swallowing it. Shapes that only overlap are merged, not cancelled.
pub fn fill_region(paths: &[BezPath]) -> MultiPolygon<f64> {
    let regions: Vec<MultiPolygon<f64>> = paths.par_iter().map(region).filter(|r| !r.0.is_empty()).collect();
    let extents: Vec<Option<(geo::Rect<f64>, f64)>> = regions.iter().map(|r| r.bounding_rect().map(|b| (b, r.unsigned_area()))).collect();
    // Shapes copied exactly (DXF files often repeat an outline per colour or layer) are one
    // boundary, not two: count each distinct region once when working out the nesting.
    let same = |a: usize, b: usize| -> bool {
        let (Some((ba, oa)), Some((bb, ob))) = (extents[a], extents[b]) else { return false };
        if (oa - ob).abs() > oa.abs().max(ob.abs()) * 1e-9 + 1e-12 {
            return false;
        }
        let e = TOLERANCE;
        if (ba.min().x - bb.min().x).abs() > e || (ba.min().y - bb.min().y).abs() > e || (ba.max().x - bb.max().x).abs() > e || (ba.max().y - bb.max().y).abs() > e {
            return false;
        }
        regions[a].difference(&regions[b]).0.is_empty() && regions[b].difference(&regions[a]).0.is_empty()
    };
    let mut canonical: Vec<usize> = Vec::with_capacity(regions.len());
    for i in 0..regions.len() {
        let first = (0..i).find(|&j| canonical[j] == j && same(j, i)).unwrap_or(i);
        canonical.push(first);
    }
    let distinct: Vec<usize> = (0..regions.len()).filter(|&i| canonical[i] == i).collect();
    let inside = |outer: usize, inner: usize| -> bool {
        let (Some((ob, oa)), Some((ib, ia))) = (extents[outer], extents[inner]) else { return false };
        if oa <= ia * (1.0 + 1e-9) {
            return false;
        }
        // Cheap rejection: a shape inside another lies inside its bounding box.
        let e = TOLERANCE;
        if ib.min().x < ob.min().x - e || ib.min().y < ob.min().y - e || ib.max().x > ob.max().x + e || ib.max().y > ob.max().y + e {
            return false;
        }
        // A bounding-box overlap is common for scattered lettering; checking one point of the
        // inner outline against the outer polygon is much cheaper than clipping both to find out
        // they don't nest.
        let sample = regions[inner].0.first().and_then(|p| p.exterior().0.first()).copied();
        if let Some(c) = sample
            && !regions[outer].contains(&geo::Point::new(c.x, c.y))
        {
            return false;
        }
        regions[inner].difference(&regions[outer]).0.is_empty()
    };
    let depth: Vec<usize> = (0..regions.len())
        .map(|i| distinct.iter().filter(|&&j| j != canonical[i] && inside(j, i)).count())
        .collect();
    // Even-odd by nesting: the outermost outlines fill, the ones inside them cut holes, the ones
    // inside those fill again, and so on.
    let max_depth = depth.iter().copied().max().unwrap_or(0);
    let mut filled = MultiPolygon::new(vec![]);
    for d in 0..=max_depth {
        let level_regions: Vec<&MultiPolygon<f64>> = distinct.iter().filter(|&&i| depth[i] == d).map(|&i| &regions[i]).collect();
        let level = geo::unary_union(level_regions);
        filled = match d {
            0 => level,
            d if d % 2 == 1 => filled.difference(&level),
            _ => filled.union(&level),
        };
    }
    filled
}

/// [`fill_region`] as a path of outer rings and holes. `None` if nothing is left to fill.
pub fn fill_path(paths: &[BezPath]) -> Option<BezPath> {
    let out = region_to_path(&fill_region(paths));
    (!out.elements().is_empty() && crate::valid_closed_path(&out)).then_some(out)
}

/// Offsets the closed region of `path` outward (positive) or inward (negative) by `distance` mm, with round corners.
pub fn offset(path: &BezPath, distance: f64) -> Option<BezPath> {
    let r = region(path);
    if r.0.is_empty() {
        return None;
    }
    let out = region_to_path(&r.buffer(distance));
    (!out.elements().is_empty() && crate::valid_closed_path(&out)).then_some(out)
}

/// How much an offset-fill step may simplify the ring it works from, in mm. Below what the laser
/// can show, and enough to drop the tiny slivers where imported outlines nearly coincide.
const OFFSET_FILL_SIMPLIFY: f64 = 0.02;

/// Rings for an offset (contour) fill: the region of `path` offset inward by `interval` mm, then
/// inward again, until nothing is left (or `max_rings`). The first ring is half an interval in,
/// so it does not sit on the outline.
///
/// Each step works from the previous ring, simplified first. Offsetting the original region again
/// for every ring gets slower with every step on outlines that nearly coincide (duplicated DXF
/// layers, say), until it stalls; stepping and simplifying keeps it quick.
pub fn inward_rings(path: &BezPath, interval: f64, max_rings: usize) -> Vec<BezPath> {
    use geo::Simplify;
    let mut out = Vec::new();
    let mut current = region(path);
    let step = interval.max(1e-6);
    let mut distance = step / 2.0;
    for _ in 0..max_rings {
        if current.0.is_empty() {
            break;
        }
        let next = current.simplify(OFFSET_FILL_SIMPLIFY).buffer(-distance);
        if next.0.is_empty() {
            break;
        }
        let ring = region_to_path(&next);
        if ring.elements().is_empty() {
            break;
        }
        out.push(ring);
        current = next;
        distance = step;
    }
    out
}

/// Stencil bridges: wherever the region has a hole (the middle of an O, A or B), cuts a strip
/// `width` mm wide across the shape through the hole's centre, vertically or `horizontal`ly. Cut
/// out of a sheet, the island in the hole then stays attached by two bridges instead of falling
/// out. `None` if the region has no holes.
pub fn stencil_bridges(path: &BezPath, width: f64, horizontal: bool) -> Option<BezPath> {
    use geo::{BoundingRect, Centroid, Rect};
    let r = region(path);
    let half = width.max(0.01) / 2.0;
    let mut strips: Vec<Polygon<f64>> = Vec::new();
    for poly in &r {
        let Some(outer) = poly.exterior().bounding_rect() else { continue };
        for hole in poly.interiors() {
            let Some(c) = Polygon::new(hole.clone(), vec![]).centroid() else { continue };
            let strip = if horizontal {
                Rect::new(Coord { x: outer.min().x - 1.0, y: c.y() - half }, Coord { x: outer.max().x + 1.0, y: c.y() + half })
            } else {
                Rect::new(Coord { x: c.x() - half, y: outer.min().y - 1.0 }, Coord { x: c.x() + half, y: outer.max().y + 1.0 })
            };
            strips.push(strip.to_polygon());
        }
    }
    if strips.is_empty() {
        return None;
    }
    let out = region_to_path(&r.difference(&MultiPolygon::new(strips)));
    crate::valid_closed_path(&out).then_some(out)
}

/// A cut line around everything in `paths` (stickers, magnets, badges): the regions merged, grown
/// by `distance` mm with round corners, and with holes left out so it's one clean outline per
/// separate piece. `None` if nothing is closed.
pub fn contour(paths: &[BezPath], distance: f64) -> Option<BezPath> {
    let merged = paths.iter().map(region).filter(|r| !r.0.is_empty()).reduce(|a, b| a.union(&b))?;
    let grown = if distance > 0.0 { merged.buffer(distance) } else { merged };
    let outer = MultiPolygon::new(grown.0.into_iter().map(|p| Polygon::new(p.exterior().clone(), vec![])).collect());
    // Pieces nested inside another piece's outline are covered by it.
    let outer = outer.0.iter().fold(MultiPolygon::new(vec![]), |acc, p| acc.union(&MultiPolygon::new(vec![p.clone()])));
    let out = region_to_path(&outer);
    (!out.elements().is_empty() && crate::valid_closed_path(&out)).then_some(out)
}

/// The parts of the open (and closed) lines of `path` that lie inside the region of `inside`, as
/// open polylines. For splitting engraved strokes between tiles.
pub fn clip_lines(path: &BezPath, inside: &BezPath) -> BezPath {
    use geo::MultiLineString;
    let lines: Vec<LineString<f64>> = flatten(path, TOLERANCE)
        .into_iter()
        .map(|l| {
            let mut pts: Vec<Coord<f64>> = l.points.iter().map(|p| Coord { x: p.x, y: p.y }).collect();
            if l.closed && let Some(&first) = pts.first() {
                pts.push(first);
            }
            LineString::new(pts)
        })
        .filter(|l| l.0.len() >= 2)
        .collect();
    let clipped = region(inside).clip(&MultiLineString::new(lines), false);
    let mut out = BezPath::new();
    for l in clipped {
        let pts: Vec<Point> = l.coords().map(|c| Point::new(c.x, c.y)).collect();
        if pts.len() >= 2 {
            out.extend(crate::polyline_path(&pts, false));
        }
    }
    out
}

/// Area of the region (mm²).
pub fn area(path: &BezPath) -> f64 {
    use geo::Area;
    region(path).unsigned_area()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(x0: f64, y0: f64, x1: f64, y1: f64) -> BezPath {
        crate::polyline_path(&[Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)], true)
    }

    fn ring_reversed(x0: f64, y0: f64, x1: f64, y1: f64) -> BezPath {
        crate::polyline_path(&[Point::new(x0, y0), Point::new(x0, y1), Point::new(x1, y1), Point::new(x1, y0)], true)
    }

    #[test]
    fn fill_region_keeps_shapes_with_opposite_winding() {
        // Drawing tools export some outlines clockwise and others counter-clockwise. They are
        // separate filled shapes, not a hole, so neither winding may cancel the other.
        let filled = fill_region(&[ring(0.0, 0.0, 10.0, 10.0), ring_reversed(20.0, 0.0, 30.0, 10.0)]);
        assert!((filled.unsigned_area() - 200.0).abs() < 1e-6, "area {}", filled.unsigned_area());
        let filled = fill_region(&[ring_reversed(0.0, 0.0, 10.0, 10.0), ring(20.0, 0.0, 30.0, 10.0)]);
        assert!((filled.unsigned_area() - 200.0).abs() < 1e-6, "area {}", filled.unsigned_area());

        // A shape inside another is still a hole, whichever way its outline runs.
        let donut = fill_region(&[ring(0.0, 0.0, 20.0, 20.0), ring_reversed(5.0, 5.0, 15.0, 15.0)]);
        assert!((donut.unsigned_area() - 300.0).abs() < 1e-6, "area {}", donut.unsigned_area());
    }

    #[test]
    fn inward_rings_step_from_the_outline_to_the_middle() {
        let rings = inward_rings(&ring(0.0, 0.0, 10.0, 10.0), 1.0, 1000);
        // A 10 mm square: rings inset 0.5, 1.5, 2.5, 3.5 and 4.5 mm, then nothing.
        assert_eq!(rings.len(), 5);
        for (i, r) in rings.iter().enumerate() {
            let side = 10.0 - 2.0 * (i as f64 + 0.5);
            assert!((area(r) - side * side).abs() < 0.2, "ring {i}: area {} expected {}", area(r), side * side);
        }
    }

    #[test]
    fn inward_rings_stay_off_the_outline() {
        // The first ring is half an interval in, so it has less area than the shape itself.
        let rings = inward_rings(&ring(0.0, 0.0, 10.0, 10.0), 1.0, 1000);
        assert!(area(&rings[0]) < 100.0);
    }

    #[test]
    fn validation_rejects_malformed_and_nonfinite_paths() {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((10.0, 0.0));
        path.line_to((10.0, 10.0));
        path.close_path();
        assert!(crate::valid_path(&path));
        assert!(crate::valid_closed_path(&path));

        let mut open = BezPath::new();
        open.move_to((0.0, 0.0));
        open.line_to((10.0, 0.0));
        assert!(crate::valid_path(&open));
        assert!(!crate::valid_closed_path(&open));

        let mut nan = BezPath::new();
        nan.move_to((0.0, 0.0));
        nan.line_to((f64::NAN, 0.0));
        assert!(!crate::valid_path(&nan));

        let mut stray = BezPath::new();
        stray.line_to((1.0, 1.0));
        assert!(!crate::valid_path(&stray), "drawing command before MoveTo");
    }

    #[test]
    fn inward_rings_finish_with_almost_coincident_outlines() {
        // Duplicated outlines a hair apart (as in DXF files exported per colour) used to make each
        // step slower than the last, to the point of stalling. They still finish and step to the
        // middle rather than spinning on the sliver between them.
        let mut path = ring(0.0, 0.0, 20.0, 20.0);
        path.extend(ring(0.001, 0.0, 20.001, 20.0).elements().iter().copied());
        let rings = inward_rings(&path, 1.0, 1000);
        assert!(rings.len() < 20, "{} rings", rings.len());
        assert!(rings.iter().all(|r| area(r) < 400.0), "a ring grew instead of shrinking");
    }
}
