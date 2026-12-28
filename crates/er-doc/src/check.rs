//! Design Check: problems in a design that would spoil the job, found before it's sent.

use crate::{Document, LayerMode, ShapeKind};
use er_geom::{Point, Vec2};
use std::collections::{BTreeSet, HashMap};

pub type Selection = BTreeSet<u64>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Problem {
    /// The same shape twice on the same layer: it's cut twice.
    Duplicate,
    /// Lines of different shapes on top of each other (shared edges): cut twice.
    Overlap,
    /// Shapes too small to see (under 0.1 mm), often left over from editing.
    Tiny,
    /// Shapes that are partly or wholly outside the work area.
    Outside,
    /// Holes too small for the layer's kerf compensation (they close up when cut).
    Kerf,
}

impl Problem {
    pub fn describe(self) -> &'static str {
        match self {
            Problem::Duplicate => "shape(s) with an exact copy on the same layer: they'd be cut twice",
            Problem::Overlap => "shape(s) with lines on top of another shape's (shared edges): those lines are cut twice",
            Problem::Tiny => "tiny shape(s), smaller than 0.1 mm: usually left over from editing",
            Problem::Outside => "shape(s) outside the work area",
            Problem::Kerf => "shape(s) with holes narrower than twice the layer's kerf compensation: those holes will close up when cut",
        }
    }
}

/// One kind of problem and the shapes that have it.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub problem: Problem,
    pub shapes: Selection,
}

/// Everything a Design Check finds.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// Problems that belong to a set of shapes, listed once each.
    pub findings: Vec<Finding>,
    /// Outlines that won't close, one at a time, each with the spot to show and how to repair it.
    pub outlines: Vec<crate::outline::Issue>,
}

/// The stable key used to ignore one Design Check finding for a project.
pub fn finding_key(problem: Problem, shapes: &Selection) -> String {
    let ids: Vec<String> = shapes.iter().map(u64::to_string).collect();
    format!("check:{problem:?}:{}", ids.join(","))
}

/// Lines closer than this (mm) count as on top of each other.
const OVERLAP_DISTANCE: f64 = 0.02;
/// Shared runs shorter than this (mm) are ignored (shapes touching at a corner, say).
const OVERLAP_LENGTH: f64 = 0.5;
/// Beyond this many line segments, the overlap check is skipped (it would be slow).
const MAX_SEGMENTS: usize = 60_000;

/// Checks the shapes that will be output (layers with Output on, not the tool layers).
pub fn check(doc: &Document, bed: (f64, f64)) -> Report {
    let output: Vec<_> = doc.shapes.iter().filter(|s| !crate::is_tool_layer(s.layer) && doc.layers.get(s.layer).is_some_and(|l| l.output)).collect();
    let mut found: Vec<(Problem, Selection)> = Vec::new();
    let mut add = |p: Problem, id: u64| match found.iter_mut().find(|(q, _)| *q == p) {
        Some((_, ids)) => {
            ids.insert(id);
        }
        None => found.push((p, Selection::from([id]))),
    };
    for s in &output {
        let image = matches!(s.kind, ShapeKind::Image { .. });
        if let Some(b) = s.bounds() {
            if !image && b.width().max(b.height()) < 0.1 {
                add(Problem::Tiny, s.id);
            }
            if b.x0 < -1e-6 || b.y0 < -1e-6 || b.x1 > bed.0 + 1e-6 || b.y1 > bed.1 + 1e-6 {
                add(Problem::Outside, s.id);
            }
        }
    }
    let output_ids: Selection = output.iter().map(|s| s.id).collect();
    for id in crate::edit::find_duplicates(doc) {
        if output_ids.contains(&id) {
            add(Problem::Duplicate, id);
        }
    }
    for id in overlapping(doc, &output_ids) {
        add(Problem::Overlap, id);
    }
    for id in kerf_losses(doc, &output_ids) {
        add(Problem::Kerf, id);
    }
    found.sort_by_key(|(p, _)| *p);
    // Open and broken outlines are reported one at a time, so the interface can show each spot.
    let findings = found
        .into_iter()
        .map(|(problem, shapes)| Finding { problem, shapes })
        .filter(|finding| !doc.is_issue_ignored(&finding_key(finding.problem, &finding.shapes)))
        .collect();
    Report { findings, outlines: crate::outline::issues(doc) }
}


/// Shapes with a hole subpath narrower than twice the layer's kerf compensation. A positive
/// kerf offset grows the part and pulls every hole in by `kerf` on each side, so a hole whose
/// smallest dimension is at most `2 × kerf` disappears.
fn kerf_losses(doc: &Document, ids: &Selection) -> Selection {
    let mut out = Selection::new();
    for s in doc.shapes.iter().filter(|s| ids.contains(&s.id) && !matches!(s.kind, ShapeKind::Image { .. })) {
        let layer = &doc.layers[s.layer];
        if layer.kerf <= 1e-9 || !matches!(layer.mode, LayerMode::Line | LayerMode::FillThenLine) || !s.is_closed() {
            continue;
        }
        let rings: Vec<(Vec<Point>, er_geom::Rect)> = er_geom::flatten(&s.world_path(), 0.05)
            .into_iter()
            .filter(|l| l.closed && l.points.len() >= 3)
            .filter_map(|l| {
                let b = er_geom::bounds(&er_geom::polyline_path(&l.points, true))?;
                Some((l.points, b))
            })
            .collect();
        if rings.len() < 2 {
            continue;
        }
        let paths: Vec<er_geom::BezPath> = rings.iter().map(|(p, _)| er_geom::polyline_path(p, true)).collect();
        for (i, (pts, b)) in rings.iter().enumerate() {
            // Depth by containment among the shape's rings; odd depth is a hole in the even-odd fill.
            let probe = pts[0];
            let depth = rings.iter().enumerate().filter(|(j, (_, other))| *j != i && other.width() * other.height() > b.width() * b.height() && er_geom::contains(&paths[*j], probe)).count();
            if depth % 2 == 1 && b.width().min(b.height()) <= 2.0 * layer.kerf + 1e-9 {
                out.insert(s.id);
                break;
            }
        }
    }
    out
}

/// Shapes (among `ids`, on cutting layers) with a line on top of a line of another shape on the
/// same layer. Exact duplicates are left to the duplicate check.
fn overlapping(doc: &Document, ids: &Selection) -> Selection {
    let dupes = crate::edit::find_duplicates(doc);
    let mut segments: Vec<(u64, usize, Point, Point)> = Vec::new();
    for s in doc.shapes.iter().filter(|s| ids.contains(&s.id) && !dupes.contains(&s.id)) {
        if !matches!(doc.layers[s.layer].mode, LayerMode::Line | LayerMode::FillThenLine) || matches!(s.kind, ShapeKind::Image { .. }) {
            continue;
        }
        for line in er_geom::flatten(&s.world_path(), 0.05) {
            let mut pts = line.points;
            if line.closed && let Some(&first) = pts.first() {
                pts.push(first);
            }
            for w in pts.windows(2) {
                if w[0].distance(w[1]) > 1e-6 {
                    segments.push((s.id, s.layer, w[0], w[1]));
                }
            }
        }
        if segments.len() > MAX_SEGMENTS {
            return Selection::new();
        }
    }
    // Segments by the 5 mm grid cells their bounding boxes touch.
    const CELL: f64 = 5.0;
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, (_, _, a, b)) in segments.iter().enumerate() {
        let (x0, x1) = ((a.x.min(b.x) / CELL).floor() as i64, (a.x.max(b.x) / CELL).floor() as i64);
        let (y0, y1) = ((a.y.min(b.y) / CELL).floor() as i64, (a.y.max(b.y) / CELL).floor() as i64);
        for x in x0..=x1 {
            for y in y0..=y1 {
                grid.entry((x, y)).or_default().push(i);
            }
        }
    }
    let mut out = Selection::new();
    for cell in grid.values() {
        for (k, &i) in cell.iter().enumerate() {
            for &j in &cell[k + 1..] {
                let (si, li, a, b) = segments[i];
                let (sj, lj, c, d) = segments[j];
                if si != sj && li == lj && !(out.contains(&si) && out.contains(&sj)) && shared_run(a, b, c, d) > OVERLAP_LENGTH {
                    out.insert(si);
                    out.insert(sj);
                }
            }
        }
    }
    out
}

/// How long (mm) segments a–b and c–d run on top of each other.
fn shared_run(a: Point, b: Point, c: Point, d: Point) -> f64 {
    let len = a.distance(b);
    let dir: Vec2 = (b - a) / len;
    let off = |p: Point| (p - a).cross(dir).abs();
    if off(c) > OVERLAP_DISTANCE || off(d) > OVERLAP_DISTANCE {
        return 0.0;
    }
    let along = |p: Point| (p - a).dot(dir);
    let (t0, t1) = (along(c).min(along(d)), along(c).max(along(d)));
    (t1.min(len) - t0.max(0.0)).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShapeKind;
    use er_geom::{Affine, polyline_path};

    fn lines(doc: &mut Document, corners: &[(f64, f64)]) {
        for w in corners.windows(2) {
            let pts = [Point::new(w[0].0, w[0].1), Point::new(w[1].0, w[1].1)];
            doc.add_shape(ShapeKind::Path(polyline_path(&pts, false)), Affine::IDENTITY, 0);
        }
    }

    #[test]
    fn an_outline_of_separate_lines_is_reported_once_with_its_spot() {
        let mut doc = Document::default();
        lines(&mut doc, &[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0), (0.0, 0.0)]);
        let report = check(&doc, doc.bed_size);
        assert!(report.findings.is_empty(), "the open lines are not a count of shapes: {:?}", report.findings);
        assert_eq!(report.outlines.len(), 1);
        assert_eq!(report.outlines[0].shapes.len(), 4);
        assert_eq!(report.outlines[0].fix_label().as_deref(), Some("Join 4 lines"));
        assert!(report.outlines[0].focus.width() >= 20.0);
    }

    #[test]
    fn a_closed_design_has_nothing_to_report() {
        let mut doc = Document::default();
        let pts = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)];
        doc.add_shape(ShapeKind::Path(polyline_path(&pts, true)), Affine::IDENTITY, 0);
        let report = check(&doc, doc.bed_size);
        assert!(report.findings.is_empty());
        assert!(report.outlines.is_empty());
    }

    #[test]
    fn ignored_findings_are_hidden_and_survive_the_project() {
        let mut doc = Document::default();
        let pts = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)];
        doc.add_shape(ShapeKind::Path(polyline_path(&pts, true)), Affine::IDENTITY, 0);
        doc.add_shape(ShapeKind::Path(polyline_path(&pts, true)), Affine::IDENTITY, 0);
        let report = check(&doc, doc.bed_size);
        let key = finding_key(report.findings[0].problem, &report.findings[0].shapes);
        doc.ignore_issue(&key);
        let after = check(&doc, doc.bed_size);
        assert!(after.findings.is_empty());
        let loaded = Document::from_json(&doc.to_json().unwrap()).unwrap();
        assert!(check(&loaded, loaded.bed_size).findings.is_empty());
    }

    #[test]
    fn holes_narrower_than_twice_the_kerf_are_reported() {
        let mut doc = Document::default();
        doc.layers[0].kerf = 0.15;
        let outer = [Point::new(0.0, 0.0), Point::new(30.0, 0.0), Point::new(30.0, 30.0), Point::new(0.0, 30.0)];
        let small = [Point::new(10.0, 10.0), Point::new(10.2, 10.0), Point::new(10.2, 10.2), Point::new(10.0, 10.2)];
        let mut compound = polyline_path(&outer, true);
        compound.extend(polyline_path(&small, true).elements().iter().copied());
        doc.add_shape(ShapeKind::Path(compound), Affine::IDENTITY, 0);
        let report = check(&doc, doc.bed_size);
        assert!(report.findings.iter().any(|f| f.problem == Problem::Kerf), "{:?}", report.findings);

        // A hole wider than 2 × kerf is fine.
        let mut doc = Document::default();
        doc.layers[0].kerf = 0.15;
        let wide = [Point::new(10.0, 10.0), Point::new(12.0, 10.0), Point::new(12.0, 12.0), Point::new(10.0, 12.0)];
        let mut compound = polyline_path(&outer, true);
        compound.extend(polyline_path(&wide, true).elements().iter().copied());
        doc.add_shape(ShapeKind::Path(compound), Affine::IDENTITY, 0);
        let report = check(&doc, doc.bed_size);
        assert!(!report.findings.iter().any(|f| f.problem == Problem::Kerf), "{:?}", report.findings);
    }

    #[test]
    fn duplicates_are_still_counted() {
        let mut doc = Document::default();
        let pts = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)];
        doc.add_shape(ShapeKind::Path(polyline_path(&pts, true)), Affine::IDENTITY, 0);
        doc.add_shape(ShapeKind::Path(polyline_path(&pts, true)), Affine::IDENTITY, 0);
        let report = check(&doc, doc.bed_size);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].problem, Problem::Duplicate);
        assert_eq!(report.findings[0].shapes.len(), 1, "the later copy is the duplicate");
        assert!(report.outlines.is_empty());
    }
}
