//! Drawing shapes: outlines flattened once per shape and zoom level (cached),
//! fills tessellated with lyon (egui itself only fills convex polygons),
//! strokes one cosmetic pixel wide with the line type's dash pattern.

use std::collections::HashMap;

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, Pos2, Shape as EShape, Stroke};
use kurbo::{BezPath, Point, Vec2};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule as LyonFillRule, FillTessellator, FillVertex,
    VertexBuffers, math::point, path::Path as LyonPath,
};
use ssl_core::geom::FillRule;
use ssl_core::geom::path as geom_path;
use ssl_core::shape::{Geometry, ShapeId};
use ssl_core::{LineType, Rgba, Shape};

/// Shape outlines are drawn this wide, whatever the zoom.
pub const LINE_WIDTH_PX: f32 = 1.2;
/// How far (screen px) a flattened curve may stray from the real one.
const FLATTEN_PX: f64 = 0.2;

pub fn color32(color: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a)
}

/// Maps scene millimetres to screen points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewTransform {
    /// Screen position of the scene origin.
    pub origin: Pos2,
    pub pixels_per_mm: f64,
}

impl ViewTransform {
    pub fn to_screen(self, p: Point) -> Pos2 {
        Pos2::new(
            self.origin.x + (p.x * self.pixels_per_mm) as f32,
            self.origin.y + (p.y * self.pixels_per_mm) as f32,
        )
    }

    pub fn to_scene(self, p: Pos2) -> Point {
        Point::new(
            (p.x - self.origin.x) as f64 / self.pixels_per_mm,
            (p.y - self.origin.y) as f64 / self.pixels_per_mm,
        )
    }

    pub fn rect_to_screen(self, r: kurbo::Rect) -> egui::Rect {
        egui::Rect::from_two_pos(
            self.to_screen(Point::new(r.x0, r.y0)),
            self.to_screen(Point::new(r.x1, r.y1)),
        )
    }

    pub fn flatten_tolerance_mm(self) -> f64 {
        FLATTEN_PX / self.pixels_per_mm
    }
}

/// Dash pattern (dashes, gaps) in pixels for a line type, as Qt drew
/// them for a pen of LINE_WIDTH_PX: solid, dashed, dotted, dash-dot.
pub fn dash_pattern(line_type: LineType) -> Option<(Vec<f32>, Vec<f32>)> {
    let w = LINE_WIDTH_PX;
    match line_type {
        LineType::Cut => None,
        LineType::Score => Some((vec![4.0 * w], vec![2.0 * w])),
        LineType::Draw => Some((vec![1.0 * w], vec![2.0 * w])),
        LineType::NoCut => Some((vec![4.0 * w, 1.0 * w], vec![2.0 * w, 2.0 * w])),
    }
}

/// A polyline in screen space, solid or dashed.
pub fn stroke_polyline(
    out: &mut Vec<EShape>,
    points: Vec<Pos2>,
    closed: bool,
    stroke: Stroke,
    pattern: Option<&(Vec<f32>, Vec<f32>)>,
) {
    if points.len() < 2 {
        return;
    }
    match pattern {
        None if closed => out.push(EShape::closed_line(points, stroke)),
        None => out.push(EShape::line(points, stroke)),
        Some((dashes, gaps)) => {
            let mut points = points;
            if closed {
                points.push(points[0]);
            }
            out.extend(EShape::dashed_line_with_offset(
                &points, stroke, dashes, gaps, 0.0,
            ));
        }
    }
}

/// A dashed rectangle outline (selection frames, rubber band).
pub fn dashed_rect(out: &mut Vec<EShape>, rect: egui::Rect, stroke: Stroke, dash: f32) {
    let points = vec![
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    out.extend(EShape::dashed_line(&points, stroke, dash, dash));
}

/// Triangles covering the filled area of closed polylines (mm).
pub fn tessellate(
    polylines: &[(Vec<Point>, bool)],
    fill_rule: FillRule,
) -> (Vec<[f32; 2]>, Vec<u32>) {
    let mut builder = LyonPath::builder();
    for (points, _) in polylines {
        if points.len() < 3 {
            continue;
        }
        builder.begin(point(points[0].x as f32, points[0].y as f32));
        for p in &points[1..] {
            builder.line_to(point(p.x as f32, p.y as f32));
        }
        builder.end(true);
    }
    let path = builder.build();
    let mut buffers: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
    let rule = match fill_rule {
        FillRule::NonZero => LyonFillRule::NonZero,
        FillRule::EvenOdd => LyonFillRule::EvenOdd,
    };
    let options = FillOptions::default().with_fill_rule(rule);
    let result = FillTessellator::new().tessellate_path(
        &path,
        &options,
        &mut BuffersBuilder::new(&mut buffers, |v: FillVertex| v.position().to_array()),
    );
    if result.is_err() {
        return (Vec::new(), Vec::new());
    }
    (buffers.vertices, buffers.indices)
}

pub fn fill_mesh(
    vertices: &[[f32; 2]],
    indices: &[u32],
    offset: Vec2,
    view: &ViewTransform,
    color: Color32,
) -> Mesh {
    let vertices = vertices
        .iter()
        .map(|v| Vertex {
            pos: view.to_screen(Point::new(v[0] as f64, v[1] as f64) + offset),
            uv: WHITE_UV,
            color,
        })
        .collect();
    Mesh {
        vertices,
        indices: indices.to_vec(),
        ..Default::default()
    }
}

struct CacheEntry {
    geometry: Geometry,
    tolerance: f64,
    /// Local mm.
    polylines: Vec<(Vec<Point>, bool)>,
    fill: Option<(Vec<[f32; 2]>, Vec<u32>)>,
    used: bool,
}

/// Flattened outlines and fill triangles per shape, rebuilt when a shape's
/// geometry changes or the zoom changes a lot.
#[derive(Default)]
pub struct ShapeCache {
    entries: HashMap<ShapeId, CacheEntry>,
}

impl ShapeCache {
    fn entry(&mut self, shape: &Shape, tolerance: f64, want_fill: bool) -> &CacheEntry {
        let stale = match self.entries.get(&shape.id) {
            None => true,
            Some(entry) => {
                entry.geometry != shape.geometry
                    || entry.tolerance > tolerance * 1.5
                    || entry.tolerance < tolerance / 4.0
                    || (want_fill && entry.fill.is_none())
            }
        };
        if stale {
            let polylines = geom_path::flatten(&shape.local_path(), tolerance);
            let fill = want_fill.then(|| tessellate(&polylines, shape.fill_rule()));
            self.entries.insert(
                shape.id,
                CacheEntry {
                    geometry: shape.geometry.clone(),
                    tolerance,
                    polylines,
                    fill,
                    used: true,
                },
            );
        }
        let entry = self.entries.get_mut(&shape.id).unwrap();
        entry.used = true;
        entry
    }

    /// Paint `shapes` (bottom first).
    pub fn paint(&mut self, out: &mut Vec<EShape>, shapes: &[Shape], view: &ViewTransform) {
        let tolerance = view.flatten_tolerance_mm();
        for shape in shapes {
            let fill_color = color32(shape.fill_color);
            let entry = self.entry(shape, tolerance, fill_color.a() > 0);
            if let Some((vertices, indices)) = &entry.fill
                && !indices.is_empty()
            {
                out.push(EShape::mesh(fill_mesh(
                    vertices, indices, shape.pos, view, fill_color,
                )));
            }
            let stroke = Stroke::new(LINE_WIDTH_PX, color32(shape.line_color));
            let pattern = dash_pattern(shape.line_type);
            for (points, closed) in &entry.polylines {
                let screen = points
                    .iter()
                    .map(|p| view.to_screen(*p + shape.pos))
                    .collect();
                stroke_polyline(out, screen, *closed, stroke, pattern.as_ref());
            }
        }
    }

    /// Forget shapes that weren't painted since the last call.
    pub fn prune(&mut self) {
        self.entries
            .retain(|_, entry| std::mem::take(&mut entry.used));
    }
}

/// A path in screen space as polylines (previews and overlays: uncached).
pub fn path_polylines(path: &BezPath, view: &ViewTransform) -> Vec<(Vec<Pos2>, bool)> {
    geom_path::flatten(path, view.flatten_tolerance_mm())
        .into_iter()
        .map(|(points, closed)| {
            (
                points.into_iter().map(|p| view.to_screen(p)).collect(),
                closed,
            )
        })
        .collect()
}

pub fn stroke_path(
    out: &mut Vec<EShape>,
    path: &BezPath,
    view: &ViewTransform,
    stroke: Stroke,
    dashed: Option<f32>,
) {
    let pattern = dashed.map(|d| (vec![d], vec![d]));
    for (points, closed) in path_polylines(path, view) {
        stroke_polyline(out, points, closed, stroke, pattern.as_ref());
    }
}
