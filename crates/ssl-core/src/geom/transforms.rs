//! Geometry operations on one or more shapes treated as a whole: resizing
//! to an exact rect, mirroring, rotating, aligning, distributing.
//!
//! Shapes carry no transform beyond `pos`; everything else is baked into
//! their geometry, so all of this computes new page-space geometry and
//! maps it back into each shape's local coordinates.

use kurbo::{Affine, Point, Rect, Vec2};

use crate::document::Document;
use crate::shape::{Geometry, Shape, ShapeId};

/// Union of several shapes' true (pen-width-free) bounds.
pub fn group_scene_rect<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> Option<Rect> {
    shapes
        .into_iter()
        .map(Shape::scene_bounds)
        .reduce(|a, b| a.union(b))
}

pub fn ids_rect(document: &Document, ids: &[ShapeId]) -> Option<Rect> {
    group_scene_rect(ids.iter().filter_map(|id| document.get(*id)))
}

/// Map one shape's rect from the old group box into the new one: size and
/// position within the group scale together, so resizing a multi-selection
/// also moves its members apart/together.
pub fn scale_rect_into_group(old_item: Rect, old_group: Rect, new_group: Rect) -> Rect {
    let sx = if old_group.width() != 0.0 {
        new_group.width() / old_group.width()
    } else {
        1.0
    };
    let sy = if old_group.height() != 0.0 {
        new_group.height() / old_group.height()
    } else {
        1.0
    };
    let left = new_group.x0 + (old_item.x0 - old_group.x0) * sx;
    let top = new_group.y0 + (old_item.y0 - old_group.y0) * sy;
    Rect::from_origin_size((left, top), (old_item.width() * sx, old_item.height() * sy))
}

/// Move/resize shapes so their combined bounding box becomes `new_group`.
pub fn set_group_rect(document: &mut Document, ids: &[ShapeId], new_group: Rect) {
    let Some(old_group) = ids_rect(document, ids) else {
        return;
    };
    for id in ids {
        if let Some(shape) = document.get_mut(*id) {
            let target = scale_rect_into_group(shape.scene_bounds(), old_group, new_group);
            shape.set_scene_rect(target);
        }
    }
}

/// `transform`, applied around `center` instead of the page origin.
pub fn about_center(center: Point, transform: Affine) -> Affine {
    Affine::translate(center.to_vec2()) * transform * Affine::translate(-center.to_vec2())
}

fn keeps_axis_aligned(transform: Affine) -> bool {
    const TOLERANCE: f64 = 1e-9;
    let [a, b, c, d, _, _] = transform.as_coeffs();
    let no_shear = b.abs() < TOLERANCE && c.abs() < TOLERANCE;
    let quarter_turn = a.abs() < TOLERANCE && d.abs() < TOLERANCE;
    no_shear || quarter_turn
}

/// Apply a page-space affine transform to each shape's geometry, in place
/// (ids and stacking positions stay). Rects/ellipses stay rects/ellipses
/// when the transform keeps them axis-aligned (mirroring, quarter turns);
/// otherwise they become paths.
pub fn transform_shapes(document: &mut Document, ids: &[ShapeId], transform: Affine) {
    let aligned = keeps_axis_aligned(transform);
    for id in ids {
        let Some(shape) = document.get_mut(*id) else {
            continue;
        };
        let is_box = matches!(
            shape.geometry,
            Geometry::Rect { .. } | Geometry::Ellipse { .. }
        );
        if is_box && aligned {
            let target = transform.transform_rect_bbox(shape.scene_bounds());
            shape.set_scene_rect(target);
            continue;
        }
        if is_box {
            let converted = shape.clone().into_plain_path();
            *shape = converted;
        }
        // Local = page - pos; text remembers the transform, so editing it
        // keeps the flip/rotation.
        let local = Affine::translate(-shape.pos) * transform * Affine::translate(shape.pos);
        shape.apply_local_transform(local);
    }
}

pub fn flip(document: &mut Document, ids: &[ShapeId], horizontal: bool) {
    let Some(rect) = ids_rect(document, ids) else {
        return;
    };
    let mirror = if horizontal {
        Affine::scale_non_uniform(-1.0, 1.0)
    } else {
        Affine::scale_non_uniform(1.0, -1.0)
    };
    transform_shapes(document, ids, about_center(rect.center(), mirror));
}

/// Rotate about the shapes' common center; positive is clockwise on
/// screen (page y points down).
pub fn rotate(document: &mut Document, ids: &[ShapeId], degrees: f64) {
    let Some(rect) = ids_rect(document, ids) else {
        return;
    };
    let degrees = degrees.rem_euclid(360.0);
    // Exact quarter turns, so rects stay rects without float noise.
    let rotation = match degrees {
        90.0 => Affine::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]),
        180.0 => Affine::new([-1.0, 0.0, 0.0, -1.0, 0.0, 0.0]),
        270.0 => Affine::new([0.0, -1.0, 1.0, 0.0, 0.0, 0.0]),
        _ => Affine::rotate(degrees.to_radians()),
    };
    transform_shapes(document, ids, about_center(rect.center(), rotation));
}

pub fn move_shapes(document: &mut Document, ids: &[ShapeId], delta: Vec2) {
    for id in ids {
        if let Some(shape) = document.get_mut(*id) {
            shape.pos += delta;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

impl Alignment {
    pub const ALL: [Alignment; 6] = [
        Alignment::Left,
        Alignment::HCenter,
        Alignment::Right,
        Alignment::Top,
        Alignment::VCenter,
        Alignment::Bottom,
    ];
}

/// Move each unit (shapes that move as one) so the chosen edge/center
/// lines up with `reference`.
pub fn align_units(
    document: &mut Document,
    units: &[Vec<ShapeId>],
    alignment: Alignment,
    reference: Rect,
) {
    for unit in units {
        let Some(rect) = ids_rect(document, unit) else {
            continue;
        };
        let dx = match alignment {
            Alignment::Left => reference.x0 - rect.x0,
            Alignment::HCenter => reference.center().x - rect.center().x,
            Alignment::Right => reference.x1 - rect.x1,
            _ => 0.0,
        };
        let dy = match alignment {
            Alignment::Top => reference.y0 - rect.y0,
            Alignment::VCenter => reference.center().y - rect.center().y,
            Alignment::Bottom => reference.y1 - rect.y1,
            _ => 0.0,
        };
        move_shapes(document, unit, Vec2::new(dx, dy));
    }
}

/// Equal gaps between neighbouring units; the outermost two stay put.
/// Gaps rather than evenly spaced centers, since what matters when nesting
/// shapes on material is the spacing between them.
pub fn distribute_units(document: &mut Document, units: &[Vec<ShapeId>], horizontal: bool) {
    if units.len() < 3 {
        return;
    }
    let start = |r: &Rect| if horizontal { r.x0 } else { r.y0 };
    let size = |r: &Rect| if horizontal { r.width() } else { r.height() };
    let mut ordered: Vec<(&Vec<ShapeId>, Rect)> = units
        .iter()
        .filter_map(|u| ids_rect(document, u).map(|r| (u, r)))
        .collect();
    ordered.sort_by(|a, b| start(&a.1).total_cmp(&start(&b.1)));
    let (first, last) = (ordered[0].1, ordered[ordered.len() - 1].1);
    let span = start(&last) + size(&last) - start(&first);
    let gap =
        (span - ordered.iter().map(|(_, r)| size(r)).sum::<f64>()) / (ordered.len() - 1) as f64;
    let mut position = start(&first);
    for (unit, rect) in ordered {
        let delta = position - start(&rect);
        let offset = if horizontal {
            Vec2::new(delta, 0.0)
        } else {
            Vec2::new(0.0, delta)
        };
        move_shapes(document, unit, offset);
        position += size(&rect) + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LineType;
    use crate::geom::path;
    use kurbo::BezPath;

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::from_origin_size((x, y), (w, h))
    }

    fn close(a: Rect, b: Rect) -> bool {
        (a.x0 - b.x0).abs() < 1e-9
            && (a.y0 - b.y0).abs() < 1e-9
            && (a.x1 - b.x1).abs() < 1e-9
            && (a.y1 - b.y1).abs() < 1e-9
    }

    #[test]
    fn flip_horizontal_mirrors_group_about_its_center() {
        let mut doc = Document::new();
        let a = doc.add(Shape::rect(r(0.0, 0.0, 10.0, 10.0), LineType::Cut));
        let b = doc.add(Shape::rect(r(30.0, 0.0, 20.0, 10.0), LineType::Cut));
        flip(&mut doc, &[a, b], true);
        assert!(close(
            doc.get(a).unwrap().scene_bounds(),
            r(40.0, 0.0, 10.0, 10.0)
        ));
        assert!(close(
            doc.get(b).unwrap().scene_bounds(),
            r(0.0, 0.0, 20.0, 10.0)
        ));
        assert!(matches!(
            doc.get(a).unwrap().geometry,
            Geometry::Rect { .. }
        ));
    }

    #[test]
    fn flip_mirrors_asymmetric_path() {
        let mut tri = BezPath::new();
        tri.move_to((0.0, 0.0));
        tri.line_to((10.0, 0.0));
        tri.line_to((0.0, 10.0));
        tri.close_path();
        let mut doc = Document::new();
        let mut shape = Shape::path(tri, LineType::Cut);
        shape.pos = Vec2::new(5.0, 5.0);
        let id = doc.add(shape);
        flip(&mut doc, &[id], true);
        let p = doc.get(id).unwrap().scene_path();
        // The right angle is now on the right.
        assert_eq!(p.elements()[0].end_point(), Some(Point::new(15.0, 5.0)));
        assert!(close(path::bounds(&p).unwrap(), r(5.0, 5.0, 10.0, 10.0)));
    }

    #[test]
    fn rotate_90_keeps_rect_type_and_center_and_is_clockwise() {
        let mut doc = Document::new();
        let id = doc.add(Shape::rect(r(0.0, 0.0, 40.0, 20.0), LineType::Cut));
        rotate(&mut doc, &[id], 90.0);
        let shape = doc.get(id).unwrap();
        assert!(matches!(shape.geometry, Geometry::Rect { .. }));
        assert!(close(shape.scene_bounds(), r(10.0, -10.0, 20.0, 40.0)));

        let mut line = BezPath::new();
        line.move_to((0.0, 0.0));
        line.line_to((10.0, 0.0));
        let l = doc.add(Shape::path(line, LineType::Cut));
        rotate(&mut doc, &[l], 90.0);
        // Clockwise on screen: the end that pointed right now points down.
        let p = doc.get(l).unwrap().scene_path();
        let (start, end) = (
            p.elements()[0].end_point().unwrap(),
            p.elements()[1].end_point().unwrap(),
        );
        assert!((end.y - start.y - 10.0).abs() < 1e-9);
    }

    #[test]
    fn four_quarter_turns_return_to_start() {
        let mut doc = Document::new();
        let id = doc.add(Shape::ellipse(r(3.0, 7.0, 40.0, 20.0), LineType::Cut));
        for _ in 0..4 {
            rotate(&mut doc, &[id], 90.0);
        }
        assert!(close(
            doc.get(id).unwrap().scene_bounds(),
            r(3.0, 7.0, 40.0, 20.0)
        ));
    }

    #[test]
    fn odd_angle_converts_rect_to_path_in_place() {
        let mut doc = Document::new();
        let below = doc.add(Shape::rect(r(0.0, 0.0, 5.0, 5.0), LineType::Cut));
        let id = doc.add(Shape::rect(r(0.0, 0.0, 40.0, 20.0), LineType::Score));
        let above = doc.add(Shape::rect(r(0.0, 0.0, 5.0, 5.0), LineType::Cut));
        rotate(&mut doc, &[id], 45.0);
        assert_eq!(
            doc.shapes.iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![below, id, above]
        );
        let shape = doc.get(id).unwrap();
        assert!(matches!(shape.geometry, Geometry::Path { .. }));
        assert_eq!(shape.line_type, LineType::Score);
        assert!((shape.scene_bounds().center() - Point::new(20.0, 10.0)).hypot() < 1e-9);
    }

    #[test]
    fn group_resize_scales_positions_too() {
        let mut doc = Document::new();
        let a = doc.add(Shape::rect(r(0.0, 0.0, 10.0, 10.0), LineType::Cut));
        let b = doc.add(Shape::rect(r(20.0, 0.0, 10.0, 10.0), LineType::Cut));
        set_group_rect(&mut doc, &[a, b], r(0.0, 0.0, 60.0, 20.0));
        assert!(close(
            doc.get(b).unwrap().scene_bounds(),
            r(40.0, 0.0, 20.0, 20.0)
        ));
    }

    #[test]
    fn align_left_and_bottom() {
        let mut doc = Document::new();
        let a = doc.add(Shape::rect(r(10.0, 10.0, 10.0, 10.0), LineType::Cut));
        let b = doc.add(Shape::rect(r(30.0, 40.0, 20.0, 20.0), LineType::Cut));
        let units = vec![vec![a], vec![b]];
        let reference = ids_rect(&doc, &[a, b]).unwrap();
        align_units(&mut doc, &units, Alignment::Left, reference);
        align_units(&mut doc, &units, Alignment::Bottom, reference);
        assert!(close(
            doc.get(a).unwrap().scene_bounds(),
            r(10.0, 50.0, 10.0, 10.0)
        ));
        assert!(close(
            doc.get(b).unwrap().scene_bounds(),
            r(10.0, 40.0, 20.0, 20.0)
        ));
    }

    #[test]
    fn distribute_horizontally_equalizes_gaps() {
        let mut doc = Document::new();
        let a = doc.add(Shape::rect(r(0.0, 0.0, 10.0, 10.0), LineType::Cut));
        let b = doc.add(Shape::rect(r(15.0, 0.0, 20.0, 10.0), LineType::Cut));
        let c = doc.add(Shape::rect(r(90.0, 0.0, 10.0, 10.0), LineType::Cut));
        distribute_units(&mut doc, &[vec![c], vec![a], vec![b]], true);
        // span 100, sizes 40 -> gaps of 30
        assert!(close(
            doc.get(b).unwrap().scene_bounds(),
            r(40.0, 0.0, 20.0, 10.0)
        ));
        assert!(close(
            doc.get(c).unwrap().scene_bounds(),
            r(90.0, 0.0, 10.0, 10.0)
        ));
    }
}
