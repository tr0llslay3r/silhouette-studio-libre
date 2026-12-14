//! Combining shapes like cookie cutters: weld, subtract, intersect,
//! exclude, fragment, and offset outlines.
//!
//! Built on i_overlay, which works on polygons: curves are flattened first
//! (to 0.01 mm, far below what a blade can resolve), as Qt's boolean
//! operations did in the Python version. Results are even-odd paths whose
//! outlines and holes are separate closed subpaths.

use i_overlay::core::fill_rule::FillRule as OverlayFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::simplify::SimplifyShape;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::mesh::outline::offset::OutlineOffset;
use i_overlay::mesh::stroke::offset::StrokeOffset;
use i_overlay::mesh::style::{LineCap, LineJoin, OutlineStyle, StrokeStyle};
use kurbo::{BezPath, Point};

use super::FillRule;
use super::path::{self, polygon_area, polygon_contains};
use crate::i18n::tr;

/// Curve flattening for boolean operations, in mm.
pub const FLATTEN_TOLERANCE_MM: f64 = 0.01;
/// Pieces thinner than this are float noise along shared edges, not
/// something anyone would want to cut.
const MIN_FRAGMENT_AREA_MM2: f64 = 0.01;
/// Miter limit 4 (as in the Python version): only very acute corners get
/// beveled. i_overlay takes the minimum sharp angle instead.
const MITER_MIN_ANGLE: f64 = 0.505; // 2 * asin(1/4)
const ROUND_STEP: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BooleanOp {
    Weld,
    Subtract,
    Intersect,
    Exclude,
}

impl BooleanOp {
    pub fn english_label(self) -> &'static str {
        match self {
            BooleanOp::Weld => crate::i18n::tr_noop("Weld"),
            BooleanOp::Subtract => crate::i18n::tr_noop("Subtract"),
            BooleanOp::Intersect => crate::i18n::tr_noop("Intersect"),
            BooleanOp::Exclude => crate::i18n::tr_noop("Exclude"),
        }
    }

    pub fn label(self) -> String {
        tr(self.english_label())
    }
}

type Contour = Vec<[f64; 2]>;
/// Outline first, then its holes.
type Polygon = Vec<Contour>;
type Shapes = Vec<Polygon>;

/// An input to the boolean operations: a path with its fill rule.
#[derive(Clone, Debug)]
pub struct Region<'a> {
    pub path: &'a BezPath,
    pub fill_rule: FillRule,
}

impl<'a> Region<'a> {
    pub fn new(path: &'a BezPath, fill_rule: FillRule) -> Self {
        Region { path, fill_rule }
    }
}

/// The filled area of a path as non-overlapping polygons. Open subpaths
/// are closed implicitly (callers warn about that, see `has_open_subpath`).
fn area_of(region: &Region) -> Shapes {
    let contours: Vec<Contour> = path::flatten(region.path, FLATTEN_TOLERANCE_MM)
        .into_iter()
        .filter(|(points, _)| points.len() >= 3)
        .map(|(points, _)| points.iter().map(|p| [p.x, p.y]).collect())
        .collect();
    if contours.is_empty() {
        return Vec::new();
    }
    let rule = match region.fill_rule {
        FillRule::EvenOdd => OverlayFill::EvenOdd,
        FillRule::NonZero => OverlayFill::NonZero,
    };
    contours.simplify_shape(rule)
}

fn op(a: &Shapes, b: &Shapes, rule: OverlayRule) -> Shapes {
    let a_flat: Vec<Contour> = a.iter().flatten().cloned().collect();
    let b_flat: Vec<Contour> = b.iter().flatten().cloned().collect();
    if a_flat.is_empty() && b_flat.is_empty() {
        return Vec::new();
    }
    a_flat.overlay(&b_flat, rule, OverlayFill::NonZero)
}

fn shapes_to_path(shapes: &Shapes) -> BezPath {
    let mut out = BezPath::new();
    for contour in shapes.iter().flatten() {
        let Some((first, rest)) = contour.split_first() else {
            continue;
        };
        out.move_to((first[0], first[1]));
        rest.iter().for_each(|p| out.line_to((p[0], p[1])));
        out.close_path();
    }
    out
}

/// Combine regions ordered bottom-to-top. For Subtract the bottom-most is
/// the base and everything above it is cut out of it.
pub fn combine(regions: &[Region], operation: BooleanOp) -> BezPath {
    assert!(regions.len() >= 2, "combine() needs at least two paths");
    let areas: Vec<Shapes> = regions.iter().map(area_of).collect();
    let result = match operation {
        BooleanOp::Subtract => {
            let cutters = areas[2..]
                .iter()
                .fold(areas[1].clone(), |acc, a| op(&acc, a, OverlayRule::Union));
            op(&areas[0], &cutters, OverlayRule::Difference)
        }
        _ => {
            let rule = match operation {
                BooleanOp::Weld => OverlayRule::Union,
                BooleanOp::Intersect => OverlayRule::Intersect,
                _ => OverlayRule::Xor,
            };
            areas[1..]
                .iter()
                .fold(areas[0].clone(), |acc, a| op(&acc, a, rule))
        }
    };
    shapes_to_path(&drop_specks(result))
}

fn drop_specks(shapes: Shapes) -> Shapes {
    shapes
        .into_iter()
        .filter(|polygon| polygon_area_mm2(polygon) >= MIN_FRAGMENT_AREA_MM2)
        .collect()
}

fn polygon_area_mm2(polygon: &Polygon) -> f64 {
    let area = |c: &Contour| {
        polygon_area(&c.iter().map(|p| Point::new(p[0], p[1])).collect::<Vec<_>>()).abs()
    };
    let mut contours = polygon.iter();
    let outer = contours.next().map(area).unwrap_or(0.0);
    outer - contours.map(area).sum::<f64>()
}

/// Split overlapping regions (bottom-to-top) into every distinct piece
/// they form. Returns (piece, owner): owner is the index of the topmost
/// region covering that piece -- whose color showed there. Disconnected
/// parts become separate pieces; holes stay with the outline around them.
pub fn fragment(regions: &[Region]) -> Vec<(BezPath, usize)> {
    assert!(regions.len() >= 2, "fragment() needs at least two paths");
    let mut pieces: Vec<(Shapes, usize)> = Vec::new();
    for (index, region) in regions.iter().enumerate() {
        let area = area_of(region);
        let mut updated = Vec::new();
        let mut remainder = area.clone();
        for (piece, owner) in &pieces {
            let overlap = op(piece, &area, OverlayRule::Intersect);
            let outside = op(piece, &area, OverlayRule::Difference);
            if !overlap.is_empty() {
                updated.push((overlap, index));
            }
            if !outside.is_empty() {
                updated.push((outside, *owner));
            }
            remainder = op(&remainder, piece, OverlayRule::Difference);
        }
        if !remainder.is_empty() {
            updated.push((remainder, index));
        }
        pieces = updated;
    }
    pieces
        .into_iter()
        .flat_map(|(shapes, owner)| {
            drop_specks(shapes)
                .into_iter()
                .map(move |polygon| (shapes_to_path(&vec![polygon]), owner))
        })
        .collect()
}

/// A path's separate pieces, each hole kept with the outline around it.
/// A ring's nesting depth (how many other rings contain it) decides its
/// role: even = outline, odd = hole in the containing ring.
pub fn split_components(bez: &BezPath) -> Vec<BezPath> {
    let rings = rings(bez);
    let depths = nesting_depths(&rings);
    let mut components = Vec::new();
    for (i, (ring_path, polygon)) in rings.iter().enumerate() {
        if depths[i] % 2 == 1 {
            continue;
        }
        let holes: Vec<usize> = (0..rings.len())
            .filter(|&j| depths[j] == depths[i] + 1 && polygon_contains(polygon, rings[j].1[0]))
            .collect();
        let area = polygon_area(polygon).abs()
            - holes
                .iter()
                .map(|&j| polygon_area(&rings[j].1).abs())
                .sum::<f64>();
        if area < MIN_FRAGMENT_AREA_MM2 {
            continue;
        }
        let mut component = ring_path.clone();
        for j in holes {
            component.extend(rings[j].0.iter());
        }
        components.push(component);
    }
    components
}

/// Only the outermost rings: holes and anything inside them are dropped
/// (Silhouette's "trace outer edge").
pub fn outer_outline(bez: &BezPath) -> BezPath {
    let rings = rings(bez);
    let depths = nesting_depths(&rings);
    let mut result = BezPath::new();
    for ((ring_path, _), depth) in rings.iter().zip(depths) {
        if depth == 0 {
            result.extend(ring_path.iter());
        }
    }
    result
}

/// Every subpath, closed, with its flattened polygon.
fn rings(bez: &BezPath) -> Vec<(BezPath, Vec<Point>)> {
    path::subpaths(bez)
        .into_iter()
        .filter_map(|mut sub| {
            if !path::is_closed(&sub) {
                sub.close_path();
            }
            let (points, _) = path::flatten(&sub, FLATTEN_TOLERANCE_MM)
                .into_iter()
                .next()?;
            (points.len() >= 2).then_some((sub, points))
        })
        .collect()
}

fn nesting_depths(rings: &[(BezPath, Vec<Point>)]) -> Vec<usize> {
    (0..rings.len())
        .map(|i| {
            (0..rings.len())
                .filter(|&j| j != i && polygon_contains(&rings[j].1, rings[i].1[0]))
                .count()
        })
        .collect()
}

/// One outline offset by `distance` mm around all regions together:
/// positive grows (e.g. a sticker border), negative shrinks.
///
/// Closed shapes are welded first, then offset -- two overlapping shapes
/// shrink as their combined outline. Open paths (freehand strokes) have no
/// area: they get a band around the line, and nothing for an inward offset.
pub fn offset_paths(regions: &[Region], distance: f64, round_corners: bool) -> BezPath {
    let join = if round_corners {
        LineJoin::Round(ROUND_STEP)
    } else {
        LineJoin::Miter(MITER_MIN_ANGLE)
    };
    let (closed, open): (Vec<&Region>, Vec<&Region>) =
        regions.iter().partition(|r| !has_open_subpath(r.path));

    let mut result: Shapes = Vec::new();
    if !closed.is_empty() {
        let welded = closed.iter().skip(1).fold(area_of(closed[0]), |acc, r| {
            op(&acc, &area_of(r), OverlayRule::Union)
        });
        let style = OutlineStyle::new(distance).line_join(join.clone());
        result = welded.outline(&style);
    }
    if distance > 0.0 {
        for region in open {
            let cap = if round_corners {
                LineCap::Round(ROUND_STEP)
            } else {
                LineCap::Square
            };
            let style = StrokeStyle::new(2.0 * distance)
                .line_join(join.clone())
                .start_cap(cap.clone())
                .end_cap(cap);
            for (points, closed) in path::flatten(region.path, FLATTEN_TOLERANCE_MM) {
                let line: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
                let band = line.stroke(style.clone(), closed);
                result = op(&result, &band, OverlayRule::Union);
            }
        }
    }
    shapes_to_path(&drop_specks(result))
}

/// True if any subpath doesn't end where it started (e.g. a freehand
/// stroke). Boolean operations close those implicitly, which the user
/// should be told about rather than be surprised by.
pub fn has_open_subpath(bez: &BezPath) -> bool {
    path::subpaths(bez).iter().any(|sub| {
        if path::is_closed(sub) {
            return false;
        }
        let start = sub.elements().first().and_then(|e| e.end_point());
        let end = sub.elements().last().and_then(|e| e.end_point());
        matches!((start, end), (Some(a), Some(b)) if (a - b).hypot() > 1e-6)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::path::{bounds, ellipse_path, rect_path};
    use kurbo::{Rect, Shape};

    fn square(x: f64, y: f64, size: f64) -> BezPath {
        rect_path(Rect::from_origin_size((x, y), (size, size)))
    }

    fn area(p: &BezPath) -> f64 {
        // Even-odd area: outlines minus holes.
        split_components(p)
            .iter()
            .map(|c| {
                let rings = rings(c);
                polygon_area(&rings[0].1).abs()
                    - rings[1..]
                        .iter()
                        .map(|r| polygon_area(&r.1).abs())
                        .sum::<f64>()
            })
            .sum()
    }

    fn contains(p: &BezPath, x: f64, y: f64) -> bool {
        p.winding(Point::new(x, y)) % 2 != 0
    }

    fn regions(paths: &[BezPath]) -> Vec<Region<'_>> {
        paths
            .iter()
            .map(|p| Region::new(p, FillRule::EvenOdd))
            .collect()
    }

    #[test]
    fn weld_covers_both_shapes() {
        let paths = [square(0.0, 0.0, 20.0), square(10.0, 0.0, 20.0)];
        let result = combine(&regions(&paths), BooleanOp::Weld);
        assert!((area(&result) - 600.0).abs() < 1e-6);
        assert_eq!(bounds(&result), Some(Rect::new(0.0, 0.0, 30.0, 20.0)));
    }

    #[test]
    fn subtract_cuts_upper_shape_out_of_bottom_one() {
        let paths = [square(0.0, 0.0, 20.0), square(10.0, 0.0, 20.0)];
        let result = combine(&regions(&paths), BooleanOp::Subtract);
        assert_eq!(bounds(&result), Some(Rect::new(0.0, 0.0, 10.0, 20.0)));
        let reversed = [paths[1].clone(), paths[0].clone()];
        assert_eq!(
            bounds(&combine(&regions(&reversed), BooleanOp::Subtract)),
            Some(Rect::new(20.0, 0.0, 30.0, 20.0))
        );
    }

    #[test]
    fn subtract_with_several_cutters() {
        let paths = [
            square(0.0, 0.0, 30.0),
            square(0.0, 0.0, 10.0),
            square(20.0, 20.0, 10.0),
        ];
        let result = combine(&regions(&paths), BooleanOp::Subtract);
        assert!((area(&result) - 700.0).abs() < 1e-6);
    }

    #[test]
    fn subtract_fully_inside_leaves_a_hole() {
        let paths = [square(0.0, 0.0, 40.0), square(10.0, 10.0, 20.0)];
        let result = combine(&regions(&paths), BooleanOp::Subtract);
        assert!(contains(&result, 5.0, 5.0) && !contains(&result, 20.0, 20.0));
        assert_eq!(split_components(&result).len(), 1);
    }

    #[test]
    fn intersect_keeps_only_overlap_or_nothing() {
        let paths = [square(0.0, 0.0, 20.0), square(10.0, 0.0, 20.0)];
        assert_eq!(
            bounds(&combine(&regions(&paths), BooleanOp::Intersect)),
            Some(Rect::new(10.0, 0.0, 20.0, 20.0))
        );
        let apart = [square(0.0, 0.0, 10.0), square(50.0, 0.0, 10.0)];
        assert!(path::is_empty(&combine(
            &regions(&apart),
            BooleanOp::Intersect
        )));
    }

    #[test]
    fn exclude_removes_only_the_overlap() {
        let paths = [square(0.0, 0.0, 20.0), square(10.0, 0.0, 20.0)];
        let result = combine(&regions(&paths), BooleanOp::Exclude);
        assert!((area(&result) - 400.0).abs() < 1e-6);
        assert!(!contains(&result, 15.0, 10.0) && contains(&result, 5.0, 10.0));
    }

    #[test]
    fn curves_survive_within_tolerance() {
        let circle = ellipse_path(Rect::new(0.0, 0.0, 50.0, 50.0));
        let far = square(100.0, 0.0, 5.0);
        let result = combine(
            &[
                Region::new(&circle, FillRule::EvenOdd),
                Region::new(&far, FillRule::EvenOdd),
            ],
            BooleanOp::Weld,
        );
        let expected = std::f64::consts::PI * 625.0 + 25.0;
        assert!((area(&result) - expected).abs() < 1.0, "{}", area(&result));
    }

    #[test]
    fn has_open_subpath_detects_strokes() {
        let mut line = BezPath::new();
        line.move_to((0.0, 0.0));
        line.line_to((10.0, 0.0));
        assert!(has_open_subpath(&line));
        assert!(!has_open_subpath(&square(0.0, 0.0, 5.0)));
    }

    #[test]
    fn fragment_two_overlapping_squares_gives_three_pieces() {
        let paths = [square(0.0, 0.0, 20.0), square(10.0, 0.0, 20.0)];
        let mut pieces = fragment(&regions(&paths));
        pieces.sort_by(|a, b| {
            bounds(&a.0)
                .unwrap()
                .x0
                .total_cmp(&bounds(&b.0).unwrap().x0)
        });
        assert_eq!(pieces.len(), 3);
        assert_eq!(
            pieces.iter().map(|p| p.1).collect::<Vec<_>>(),
            vec![0, 1, 1]
        );
        assert_eq!(bounds(&pieces[1].0), Some(Rect::new(10.0, 0.0, 20.0, 20.0)));
    }

    #[test]
    fn fragment_without_overlap_keeps_both_shapes() {
        let paths = [square(0.0, 0.0, 10.0), square(20.0, 0.0, 10.0)];
        assert_eq!(fragment(&regions(&paths)).len(), 2);
    }

    #[test]
    fn fragment_keeps_holes_attached_and_splits_disconnected_parts() {
        let paths = [square(0.0, 0.0, 40.0), square(10.0, 10.0, 20.0)];
        let pieces = fragment(&regions(&paths));
        assert_eq!(pieces.len(), 2);
        let ring = pieces.iter().find(|p| p.1 == 0).unwrap();
        assert_eq!(path::subpaths(&ring.0).len(), 2);
    }

    #[test]
    fn fragment_splits_disconnected_parts_into_separate_pieces() {
        let ring = combine(
            &regions(&[square(0.0, 0.0, 40.0), square(10.0, 10.0, 20.0)]),
            BooleanOp::Subtract,
        );
        let bar = rect_path(Rect::from_origin_size((15.0, -5.0), (10.0, 50.0)));
        let pieces = fragment(&regions(&[ring, bar]));
        // ring minus bar: left + right (2); bar inside ring: top + bottom (2);
        // bar outside ring: above, inside the hole, below (3)
        assert_eq!(pieces.len(), 7);
        for (x, y) in [
            (5.0, 20.0),
            (35.0, 20.0),
            (20.0, 5.0),
            (20.0, 35.0),
            (20.0, -2.0),
            (20.0, 20.0),
            (20.0, 42.0),
        ] {
            assert_eq!(
                pieces.iter().filter(|p| contains(&p.0, x, y)).count(),
                1,
                "({x}, {y})"
            );
        }
    }

    #[test]
    fn outer_outline_drops_holes() {
        let mut ring = square(0.0, 0.0, 40.0);
        ring.extend(square(10.0, 10.0, 20.0).iter());
        assert_eq!(path::subpaths(&outer_outline(&ring)).len(), 1);
    }

    #[test]
    fn outward_offset_grows_by_distance() {
        let s = square(0.0, 0.0, 20.0);
        let result = offset_paths(&[Region::new(&s, FillRule::EvenOdd)], 2.0, true);
        let b = bounds(&result).unwrap();
        assert!(
            (b.x0 + 2.0).abs() < 0.01 && (b.width() - 24.0).abs() < 0.02,
            "{b:?}"
        );
    }

    #[test]
    fn round_vs_sharp_corners() {
        let s = square(0.0, 0.0, 20.0);
        let round = offset_paths(&[Region::new(&s, FillRule::EvenOdd)], 2.0, true);
        let sharp = offset_paths(&[Region::new(&s, FillRule::EvenOdd)], 2.0, false);
        assert!(contains(&sharp, -1.9, -1.9));
        assert!(!contains(&round, -1.9, -1.9));
    }

    #[test]
    fn inward_offset_shrinks_and_can_vanish() {
        let s = square(0.0, 0.0, 20.0);
        let shrunk = offset_paths(&[Region::new(&s, FillRule::EvenOdd)], -2.0, true);
        let b = bounds(&shrunk).unwrap();
        assert!(
            (b.x0 - 2.0).abs() < 0.01 && (b.width() - 16.0).abs() < 0.02,
            "{b:?}"
        );
        assert!(path::is_empty(&offset_paths(
            &[Region::new(&s, FillRule::EvenOdd)],
            -11.0,
            true
        )));
    }

    #[test]
    fn outward_offset_shrinks_holes() {
        let mut ring = square(0.0, 0.0, 40.0);
        ring.extend(square(10.0, 10.0, 20.0).iter());
        let result = offset_paths(&[Region::new(&ring, FillRule::EvenOdd)], 2.0, false);
        assert!(contains(&result, 11.0, 11.0) && !contains(&result, 20.0, 20.0));
    }

    #[test]
    fn several_shapes_become_one_welded_outline() {
        let paths = [square(0.0, 0.0, 20.0), square(15.0, 0.0, 20.0)];
        let result = offset_paths(&regions(&paths), 1.0, true);
        assert_eq!(split_components(&result).len(), 1);
    }

    #[test]
    fn open_line_gets_a_band_not_an_implicit_fill() {
        let mut l = BezPath::new();
        l.move_to((0.0, 0.0));
        l.line_to((20.0, 0.0));
        l.line_to((20.0, 20.0));
        let result = offset_paths(&[Region::new(&l, FillRule::EvenOdd)], 1.0, true);
        assert!(contains(&result, 10.0, 0.5));
        assert!(!contains(&result, 5.0, 15.0));
        assert!(path::is_empty(&offset_paths(
            &[Region::new(&l, FillRule::EvenOdd)],
            -1.0,
            true
        )));
    }
}
