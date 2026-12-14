//! DXF import.
//!
//! Unlike a traced image, a DXF carries exact dimensions, so it's imported
//! at 1:1 in the file's own units -- never scaled to fit. Three things the
//! raw file needs before it's useful for cutting:
//!
//! - Loose segments are joined: CAD drawings often build a rectangle from
//!   four separate LINEs. Joined, it's one closed outline that can be
//!   filled, welded, and cut in one pass.
//! - Closed outlines nested inside each other become one shape with holes
//!   (a flange with its drill holes).
//! - DXF's y axis points up; ours points down.
//!
//! Block references (and dimensions' blocks) are exploded; entities that
//! aren't geometry (TEXT, POINT, ...) are skipped and reported.
//!
//! A small reader of the ASCII format, tolerant of the slightly malformed
//! files many CAD exporters write: it only needs the HEADER units, the
//! BLOCKS and the ENTITIES.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::{PI, TAU};
use std::path::Path as FilePath;

use kurbo::{Affine, Arc, BezPath, PathEl, Point, Shape as _, SvgArc, Vec2};

use crate::geom::boolean::split_components;
use crate::geom::smoothing::fit_curves;

/// Endpoints closer than this (mm) are treated as connected when joining.
pub const JOIN_TOLERANCE_MM: f64 = 0.01;
/// Splines are sampled and refitted to within this many drawing units.
const SPLINE_TOLERANCE: f64 = 0.001;
const MAX_BLOCK_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub struct DxfReadError(pub String);

impl std::fmt::Display for DxfReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DxfReadError {}

#[derive(Debug, Clone)]
pub struct DxfDrawing {
    /// In mm, y pointing down, one per resulting shape (closed ones even-odd).
    pub paths: Vec<BezPath>,
    /// DXF entity type -> how many were skipped.
    pub skipped: BTreeMap<String, usize>,
    pub unit_name: String,
}

/// $INSUNITS code -> (millimetres per unit, display name)
fn units(code: i64) -> Option<(f64, &'static str)> {
    Some(match code {
        1 => (25.4, "inches"),
        2 => (304.8, "feet"),
        4 => (1.0, "mm"),
        5 => (10.0, "cm"),
        6 => (1000.0, "m"),
        9 => (0.0254, "mils"),
        10 => (914.4, "yards"),
        14 => (100.0, "dm"),
        _ => return None,
    })
}

pub fn read_dxf(file_path: impl AsRef<FilePath>) -> Result<DxfDrawing, DxfReadError> {
    let bytes = std::fs::read(file_path).map_err(|e| DxfReadError(e.to_string()))?;
    parse_dxf(&String::from_utf8_lossy(&bytes))
}

pub fn parse_dxf(text: &str) -> Result<DxfDrawing, DxfReadError> {
    if text.starts_with("AutoCAD Binary DXF") {
        return Err(DxfReadError(
            "binary DXF files are not supported; save it as ASCII DXF".into(),
        ));
    }
    let pairs = tokenize(text)?;
    let file = DxfFile::parse(&pairs)?;
    let (mm_per_unit, unit_name) = file
        .units
        .and_then(units)
        .unwrap_or((1.0, "none given, assumed mm"));

    let mut reader = Reader {
        blocks: &file.blocks,
        skipped: BTreeMap::new(),
        paths: Vec::new(),
    };
    let to_mm = Affine::scale_non_uniform(mm_per_unit, -mm_per_unit);
    for entity in &file.entities {
        reader.entity(entity, to_mm, 0);
    }
    let (closed, open_chains) = join(reader.paths, JOIN_TOLERANCE_MM);

    let mut paths = Vec::new();
    if !closed.is_empty() {
        let mut outlines = BezPath::new();
        for chain in &closed {
            outlines.extend(chain.to_bez().iter());
        }
        paths = split_components(&outlines);
    }
    paths.extend(open_chains.iter().map(Chain::to_bez));
    Ok(DxfDrawing {
        paths,
        skipped: reader.skipped,
        unit_name: unit_name.to_string(),
    })
}

// -- the file ---------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Pair {
    code: i32,
    value: String,
}

fn tokenize(text: &str) -> Result<Vec<Pair>, DxfReadError> {
    let lines: Vec<&str> = text.lines().collect();
    let mut pairs = Vec::with_capacity(lines.len() / 2);
    for chunk in lines.chunks(2) {
        let [code, value] = chunk else { break };
        let Ok(code) = code.trim().parse::<i32>() else {
            // Past the end of a file with trailing junk is fine; garbage
            // from the start is not a DXF at all.
            if pairs.is_empty() {
                return Err(DxfReadError("not a DXF file".into()));
            }
            break;
        };
        pairs.push(Pair {
            code,
            value: value.trim().to_string(),
        });
    }
    if !pairs.iter().any(|p| p.code == 0 && p.value == "SECTION") {
        return Err(DxfReadError("not a DXF file (no sections found)".into()));
    }
    Ok(pairs)
}

#[derive(Debug, Clone, Default)]
struct Entity {
    kind: String,
    pairs: Vec<Pair>,
    /// VERTEX entities of a POLYLINE.
    vertices: Vec<Entity>,
}

impl Entity {
    fn f(&self, code: i32) -> Option<f64> {
        self.pairs
            .iter()
            .find(|p| p.code == code)
            .and_then(|p| p.value.parse().ok())
    }

    fn f_or(&self, code: i32, default: f64) -> f64 {
        self.f(code).unwrap_or(default)
    }

    fn i(&self, code: i32) -> i64 {
        self.pairs
            .iter()
            .find(|p| p.code == code)
            .and_then(|p| p.value.parse().ok())
            .unwrap_or(0)
    }

    fn s(&self, code: i32) -> Option<&str> {
        self.pairs
            .iter()
            .find(|p| p.code == code)
            .map(|p| p.value.as_str())
    }

    fn point(&self, x_code: i32) -> Point {
        Point::new(self.f_or(x_code, 0.0), self.f_or(x_code + 10, 0.0))
    }

    /// Entities in the object coordinate system with a negative extrusion
    /// direction are mirrored in x.
    fn ocs(&self) -> Affine {
        if self.f_or(230, 1.0) < 0.0 {
            Affine::scale_non_uniform(-1.0, 1.0)
        } else {
            Affine::IDENTITY
        }
    }
}

struct Block {
    base: Point,
    entities: Vec<Entity>,
}

struct DxfFile {
    units: Option<i64>,
    blocks: HashMap<String, Block>,
    entities: Vec<Entity>,
}

impl DxfFile {
    fn parse(pairs: &[Pair]) -> Result<Self, DxfReadError> {
        let mut file = DxfFile {
            units: None,
            blocks: HashMap::new(),
            entities: Vec::new(),
        };
        let mut i = 0;
        while i < pairs.len() {
            if !(pairs[i].code == 0 && pairs[i].value == "SECTION") {
                i += 1;
                continue;
            }
            let name = pairs
                .get(i + 1)
                .filter(|p| p.code == 2)
                .map(|p| p.value.clone())
                .unwrap_or_default();
            let end = (i..pairs.len())
                .find(|&k| pairs[k].code == 0 && pairs[k].value == "ENDSEC")
                .unwrap_or(pairs.len());
            let body = &pairs[(i + 2).min(end)..end];
            match name.as_str() {
                "HEADER" => file.units = header_units(body),
                "BLOCKS" => file.parse_blocks(body),
                "ENTITIES" => file.entities = entities(body),
                _ => {}
            }
            i = end + 1;
        }
        Ok(file)
    }

    fn parse_blocks(&mut self, body: &[Pair]) {
        let mut i = 0;
        while i < body.len() {
            if !(body[i].code == 0 && body[i].value == "BLOCK") {
                i += 1;
                continue;
            }
            let header_end = (i + 1..body.len())
                .find(|&k| body[k].code == 0)
                .unwrap_or(body.len());
            let header = Entity {
                kind: "BLOCK".into(),
                pairs: body[i + 1..header_end].to_vec(),
                vertices: Vec::new(),
            };
            let end = (header_end..body.len())
                .find(|&k| body[k].code == 0 && body[k].value == "ENDBLK")
                .unwrap_or(body.len());
            let name = header.s(2).unwrap_or("").to_string();
            self.blocks.insert(
                name,
                Block {
                    base: header.point(10),
                    entities: entities(&body[header_end..end]),
                },
            );
            i = end + 1;
        }
    }
}

fn header_units(body: &[Pair]) -> Option<i64> {
    let at = body
        .iter()
        .position(|p| p.code == 9 && p.value == "$INSUNITS")?;
    body[at + 1..]
        .iter()
        .take_while(|p| p.code != 9)
        .find(|p| p.code == 70)?
        .value
        .parse()
        .ok()
}

/// Entities from `code 0` to `code 0`; a POLYLINE collects its VERTEXes up
/// to SEQEND, an INSERT's ATTRIBs are dropped.
fn entities(body: &[Pair]) -> Vec<Entity> {
    let mut raw: Vec<Entity> = Vec::new();
    for pair in body {
        if pair.code == 0 {
            raw.push(Entity {
                kind: pair.value.clone(),
                ..Default::default()
            });
        } else if let Some(entity) = raw.last_mut() {
            entity.pairs.push(pair.clone());
        }
    }
    let mut result: Vec<Entity> = Vec::new();
    let mut in_polyline = false;
    for entity in raw {
        match entity.kind.as_str() {
            "VERTEX" if in_polyline => result.last_mut().unwrap().vertices.push(entity),
            "SEQEND" => in_polyline = false,
            "ATTRIB" | "VERTEX" => {}
            kind => {
                in_polyline = kind == "POLYLINE";
                result.push(entity);
            }
        }
    }
    result
}

// -- geometry ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Segment {
    Line(Point),
    Cubic(Point, Point, Point),
}

impl Segment {
    fn end(&self) -> Point {
        match *self {
            Segment::Line(p) | Segment::Cubic(_, _, p) => p,
        }
    }
}

/// One continuous path while joining: a start point and segments.
#[derive(Clone, Debug)]
struct Chain {
    start: Point,
    segments: Vec<Segment>,
    closed: bool,
}

impl Chain {
    fn end(&self) -> Point {
        self.segments.last().map_or(self.start, Segment::end)
    }

    fn from_bez(path: &BezPath, closed_hint: bool) -> Vec<Chain> {
        let mut chains: Vec<Chain> = Vec::new();
        let mut last = Point::ZERO;
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => chains.push(Chain {
                    start: p,
                    segments: Vec::new(),
                    closed: false,
                }),
                PathEl::LineTo(p) => current(&mut chains, last).segments.push(Segment::Line(p)),
                PathEl::QuadTo(c, p) => {
                    let (c1, c2) = (last + (c - last) * (2.0 / 3.0), p + (c - p) * (2.0 / 3.0));
                    current(&mut chains, last)
                        .segments
                        .push(Segment::Cubic(c1, c2, p));
                }
                PathEl::CurveTo(c1, c2, p) => current(&mut chains, last)
                    .segments
                    .push(Segment::Cubic(c1, c2, p)),
                PathEl::ClosePath => {
                    if let Some(chain) = chains.last_mut() {
                        if chain.end() != chain.start {
                            chain.segments.push(Segment::Line(chain.start));
                        }
                        chain.closed = true;
                    }
                }
            }
            if let Some(p) = el.end_point() {
                last = p;
            }
        }
        if closed_hint {
            for chain in &mut chains {
                chain.closed = true;
            }
        }
        chains.retain(|c| !c.segments.is_empty());
        chains
    }

    fn reversed(&self) -> Chain {
        let mut points = vec![self.start];
        points.extend(self.segments.iter().map(Segment::end));
        let mut segments = Vec::with_capacity(self.segments.len());
        for (index, segment) in self.segments.iter().enumerate().rev() {
            let target = points[index];
            segments.push(match *segment {
                Segment::Line(_) => Segment::Line(target),
                Segment::Cubic(c1, c2, _) => Segment::Cubic(c2, c1, target),
            });
        }
        Chain {
            start: self.end(),
            segments,
            closed: self.closed,
        }
    }

    fn transformed(mut self, t: Affine) -> Chain {
        self.start = t * self.start;
        for segment in &mut self.segments {
            *segment = match *segment {
                Segment::Line(p) => Segment::Line(t * p),
                Segment::Cubic(a, b, p) => Segment::Cubic(t * a, t * b, t * p),
            };
        }
        self
    }

    fn to_bez(&self) -> BezPath {
        let mut bez = BezPath::new();
        bez.move_to(self.start);
        for segment in &self.segments {
            match *segment {
                Segment::Line(p) => bez.line_to(p),
                Segment::Cubic(a, b, p) => bez.curve_to(a, b, p),
            }
        }
        if self.closed {
            bez.close_path();
        }
        bez
    }
}

fn current(chains: &mut Vec<Chain>, last: Point) -> &mut Chain {
    if chains.is_empty() {
        chains.push(Chain {
            start: last,
            segments: Vec::new(),
            closed: false,
        });
    }
    chains.last_mut().unwrap()
}

struct Reader<'a> {
    blocks: &'a HashMap<String, Block>,
    skipped: BTreeMap<String, usize>,
    paths: Vec<Chain>,
}

impl Reader<'_> {
    fn add(&mut self, bez: BezPath, closed: bool, transform: Affine) {
        self.paths.extend(
            Chain::from_bez(&bez, closed)
                .into_iter()
                .map(|c| c.transformed(transform)),
        );
    }

    fn entity(&mut self, e: &Entity, transform: Affine, depth: usize) {
        let ocs = transform * e.ocs();
        match e.kind.as_str() {
            "LINE" => {
                let mut bez = BezPath::new();
                bez.move_to(e.point(10));
                bez.line_to(e.point(11));
                self.add(bez, false, transform);
            }
            "CIRCLE" => {
                let arc = Arc::new(e.point(10), Vec2::splat(e.f_or(40, 0.0)), 0.0, TAU, 0.0);
                self.add(arc.to_path(0.1), true, ocs);
            }
            "ARC" => {
                let (start, end) = (e.f_or(50, 0.0), e.f_or(51, 360.0));
                let sweep = positive_sweep((end - start).to_radians());
                let arc = Arc::new(
                    e.point(10),
                    Vec2::splat(e.f_or(40, 0.0)),
                    start.to_radians(),
                    sweep,
                    0.0,
                );
                self.add(arc.to_path(0.1), false, ocs);
            }
            "ELLIPSE" => {
                let (start, end) = (e.f_or(41, 0.0), e.f_or(42, TAU));
                let sweep = positive_sweep(end - start);
                let full = (sweep - TAU).abs() < 1e-9;
                self.add(
                    ellipse_arc(
                        e.point(10),
                        e.point(11).to_vec2(),
                        e.f_or(40, 1.0),
                        start,
                        sweep,
                    ),
                    full,
                    transform,
                );
            }
            "LWPOLYLINE" => {
                let vertices = lwpolyline_vertices(e);
                self.add(polyline(&vertices, e.i(70) & 1 != 0), e.i(70) & 1 != 0, ocs);
            }
            "POLYLINE" => {
                let flags = e.i(70);
                if flags & (16 | 64) != 0 {
                    *self.skipped.entry("POLYLINE (mesh)".into()).or_default() += 1;
                    return;
                }
                // Spline frame control points (vertex flag 16) aren't on the line.
                let vertices: Vec<(Point, f64)> = e
                    .vertices
                    .iter()
                    .filter(|v| v.i(70) & 16 == 0)
                    .map(|v| (v.point(10), v.f_or(42, 0.0)))
                    .collect();
                let t = if flags & 8 != 0 { transform } else { ocs };
                self.add(polyline(&vertices, flags & 1 != 0), flags & 1 != 0, t);
            }
            "SPLINE" => match spline_entity(e) {
                Some((bez, closed)) => self.add(bez, closed, transform),
                None => *self.skipped.entry(e.kind.clone()).or_default() += 1,
            },
            "SOLID" | "TRACE" | "3DFACE" => {
                let corners = [e.point(10), e.point(11), e.point(13), e.point(12)];
                let vertices: Vec<(Point, f64)> = corners.iter().map(|p| (*p, 0.0)).collect();
                let t = if e.kind == "3DFACE" { transform } else { ocs };
                self.add(polyline(&vertices, true), true, t);
            }
            "HATCH" => {
                for (bez, closed) in hatch_boundaries(e) {
                    self.add(bez, closed, ocs);
                }
            }
            "INSERT" => self.insert(e, ocs, depth),
            "DIMENSION" => match e.s(2).and_then(|name| self.blocks.get(name)) {
                // A dimension's own block, already in drawing coordinates.
                Some(block) if depth < MAX_BLOCK_DEPTH => {
                    for inner in &block.entities {
                        self.entity(inner, transform, depth + 1);
                    }
                }
                _ => *self.skipped.entry(e.kind.clone()).or_default() += 1,
            },
            "VIEWPORT" => {}
            kind => *self.skipped.entry(kind.to_string()).or_default() += 1,
        }
    }

    fn insert(&mut self, e: &Entity, ocs: Affine, depth: usize) {
        let Some(block) = e.s(2).and_then(|name| self.blocks.get(name)) else {
            return;
        };
        if depth >= MAX_BLOCK_DEPTH {
            return;
        }
        let rotation = Affine::rotate(e.f_or(50, 0.0).to_radians());
        let scale = Affine::scale_non_uniform(e.f_or(41, 1.0), e.f_or(42, 1.0));
        let (columns, rows) = (e.i(70).max(1), e.i(71).max(1));
        for column in 0..columns {
            for row in 0..rows {
                let offset = rotation
                    * Point::new(
                        column as f64 * e.f_or(44, 0.0),
                        row as f64 * e.f_or(45, 0.0),
                    );
                let placement = ocs
                    * Affine::translate(e.point(10).to_vec2() + offset.to_vec2())
                    * rotation
                    * scale
                    * Affine::translate(-block.base.to_vec2());
                for inner in &block.entities {
                    self.entity(inner, placement, depth + 1);
                }
            }
        }
    }
}

fn positive_sweep(sweep: f64) -> f64 {
    let s = sweep.rem_euclid(TAU);
    if s < 1e-12 { TAU } else { s }
}

fn ellipse_arc(center: Point, major: Vec2, ratio: f64, start: f64, sweep: f64) -> BezPath {
    let radius = major.hypot();
    let arc = Arc::new(
        center,
        Vec2::new(radius, radius * ratio),
        start,
        sweep,
        major.atan2(),
    );
    arc.to_path(0.1)
}

fn lwpolyline_vertices(e: &Entity) -> Vec<(Point, f64)> {
    let mut vertices: Vec<(Point, f64)> = Vec::new();
    for pair in &e.pairs {
        let value: f64 = pair.value.parse().unwrap_or(0.0);
        match pair.code {
            10 => vertices.push((Point::new(value, 0.0), 0.0)),
            20 => {
                if let Some(v) = vertices.last_mut() {
                    v.0.y = value;
                }
            }
            42 => {
                if let Some(v) = vertices.last_mut() {
                    v.1 = value;
                }
            }
            _ => {}
        }
    }
    vertices
}

/// Vertices with bulges (tan of a quarter of the arc's angle, positive =
/// counter-clockwise) for the segment that starts at them.
fn polyline(vertices: &[(Point, f64)], closed: bool) -> BezPath {
    let mut bez = BezPath::new();
    let Some(first) = vertices.first() else {
        return bez;
    };
    bez.move_to(first.0);
    let mut segment = |from: (Point, f64), to: Point| {
        let bulge = from.1;
        if bulge.abs() < 1e-12 || from.0 == to {
            bez.line_to(to);
            return;
        }
        let angle = 4.0 * bulge.atan();
        let radius = (to - from.0).hypot() / (2.0 * (angle / 2.0).sin()).abs();
        let svg = SvgArc {
            from: from.0,
            to,
            radii: Vec2::splat(radius),
            x_rotation: 0.0,
            large_arc: angle.abs() > PI,
            sweep: bulge > 0.0,
        };
        match Arc::from_svg_arc(&svg) {
            Some(arc) => arc.to_cubic_beziers(0.1, |a, b, p| bez.curve_to(a, b, p)),
            None => bez.line_to(to),
        }
    };
    for pair in vertices.windows(2) {
        segment(pair[0], pair[1].0);
    }
    if closed && vertices.len() > 1 {
        segment(*vertices.last().unwrap(), first.0);
        bez.close_path();
    }
    bez
}

// -- splines ----------------------------------------------------------------------

fn spline_entity(e: &Entity) -> Option<(BezPath, bool)> {
    let degree = e.i(71).max(1) as usize;
    let knots: Vec<f64> = e
        .pairs
        .iter()
        .filter(|p| p.code == 40)
        .filter_map(|p| p.value.parse().ok())
        .collect();
    let weights: Vec<f64> = e
        .pairs
        .iter()
        .filter(|p| p.code == 41)
        .filter_map(|p| p.value.parse().ok())
        .collect();
    let control = points_with_code(&e.pairs, 10);
    let fit = points_with_code(&e.pairs, 11);
    let tangent = |code: i32| e.f(code).map(|x| Vec2::new(x, e.f_or(code + 10, 0.0)));
    if control.is_empty() && fit.len() >= 2 {
        return Some(through_points(
            &fit,
            tangent(12),
            tangent(13),
            e.i(70) & 1 != 0,
        ));
    }
    spline_path(degree, &knots, &control, &weights, e.i(70) & 1 != 0)
}

fn points_with_code(pairs: &[Pair], x_code: i32) -> Vec<Point> {
    let mut points: Vec<Point> = Vec::new();
    for pair in pairs {
        let value: f64 = pair.value.parse().unwrap_or(0.0);
        if pair.code == x_code {
            points.push(Point::new(value, 0.0));
        } else if pair.code == x_code + 10
            && let Some(p) = points.last_mut()
        {
            p.y = value;
        }
    }
    points
}

/// A B-spline (or NURBS) as cubics: sampled densely and refitted to within
/// SPLINE_TOLERANCE, corners kept.
fn spline_path(
    degree: usize,
    knots: &[f64],
    control: &[Point],
    weights: &[f64],
    closed: bool,
) -> Option<(BezPath, bool)> {
    let points: Vec<Point> = if control.len() > degree && knots.len() == control.len() + degree + 1
    {
        let weights: Vec<f64> = if weights.len() == control.len() {
            weights.to_vec()
        } else {
            vec![1.0; control.len()]
        };
        let (low, high) = (knots[degree], knots[control.len()]);
        if high <= low {
            return None;
        }
        let mut samples = Vec::new();
        for span in degree..control.len() {
            let (a, b) = (knots[span], knots[span + 1]);
            if b <= a {
                continue;
            }
            for k in 0..64 {
                samples.push(de_boor(
                    degree,
                    knots,
                    control,
                    &weights,
                    a + (b - a) * k as f64 / 64.0,
                ));
            }
        }
        samples.push(de_boor(degree, knots, control, &weights, high));
        samples
    } else {
        return None;
    };
    let closed = closed || (points[0] - *points.last().unwrap()).hypot() < 1e-9;
    let mut bez = BezPath::new();
    let curves = fit_curves(&points, SPLINE_TOLERANCE, closed);
    bez.move_to(points[0]);
    for [_, a, b, p] in curves {
        bez.curve_to(a, b, p);
    }
    if closed {
        bez.close_path();
    }
    Some((bez, closed))
}

/// Point at parameter u (homogeneous, so weights work).
fn de_boor(degree: usize, knots: &[f64], control: &[Point], weights: &[f64], u: f64) -> Point {
    let n = control.len();
    let mut span = degree;
    while span < n - 1 && u >= knots[span + 1] {
        span += 1;
    }
    let mut d: Vec<(f64, f64, f64)> = (0..=degree)
        .map(|j| {
            let i = span - degree + j;
            let w = weights[i];
            (control[i].x * w, control[i].y * w, w)
        })
        .collect();
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let i = span - degree + j;
            let denominator = knots[i + degree - r + 1] - knots[i];
            let alpha = if denominator.abs() < 1e-15 {
                0.0
            } else {
                (u - knots[i]) / denominator
            };
            d[j] = (
                (1.0 - alpha) * d[j - 1].0 + alpha * d[j].0,
                (1.0 - alpha) * d[j - 1].1 + alpha * d[j].1,
                (1.0 - alpha) * d[j - 1].2 + alpha * d[j].2,
            );
        }
    }
    let (x, y, w) = d[degree];
    Point::new(x / w, y / w)
}

/// The curve CAD programs draw through a spline's fit points: the C2
/// cubic interpolant with chord-length parameters (AutoCAD/BricsCAD's
/// global interpolation, as ezdxf reproduces it), with zero curvature at
/// the ends unless end tangents are given.
fn through_points(
    points: &[Point],
    start_tangent: Option<Vec2>,
    end_tangent: Option<Vec2>,
    closed: bool,
) -> (BezPath, bool) {
    let mut points: Vec<Point> = points.to_vec();
    points.dedup();
    let mut bez = BezPath::new();
    bez.move_to(points[0]);
    let n = points.len() - 1;
    if n == 0 {
        return (bez, false);
    }
    let h: Vec<f64> = points.windows(2).map(|w| (w[1] - w[0]).hypot()).collect();
    let unit = |v: Vec2| if v.hypot() > 0.0 { v / v.hypot() } else { v };
    let xs: Vec<f64> = points.iter().map(|p| p.x).collect();
    let ys: Vec<f64> = points.iter().map(|p| p.y).collect();
    let mx = second_derivatives(
        &xs,
        &h,
        start_tangent.map(|t| unit(t).x),
        end_tangent.map(|t| unit(t).x),
    );
    let my = second_derivatives(
        &ys,
        &h,
        start_tangent.map(|t| unit(t).y),
        end_tangent.map(|t| unit(t).y),
    );
    for i in 0..n {
        let d = |v: &[f64], m: &[f64]| {
            let slope = (v[i + 1] - v[i]) / h[i];
            (
                slope - h[i] * (2.0 * m[i] + m[i + 1]) / 6.0,
                slope + h[i] * (m[i] + 2.0 * m[i + 1]) / 6.0,
            )
        };
        let ((dx0, dx1), (dy0, dy1)) = (d(&xs, &mx), d(&ys, &my));
        let third = h[i] / 3.0;
        bez.curve_to(
            points[i] + Vec2::new(dx0, dy0) * third,
            points[i + 1] - Vec2::new(dx1, dy1) * third,
            points[i + 1],
        );
    }
    if closed {
        bez.close_path();
    }
    (bez, closed)
}

/// Second derivatives of the cubic spline through `v` at chord-length
/// spacing `h`: natural ends (zero), or clamped to a first derivative.
fn second_derivatives(v: &[f64], h: &[f64], start: Option<f64>, end: Option<f64>) -> Vec<f64> {
    let n = v.len() - 1;
    // Tridiagonal system: a[i] m[i-1] + b[i] m[i] + c[i] m[i+1] = r[i]
    let (mut a, mut b, mut c, mut r) = (
        vec![0.0; n + 1],
        vec![0.0; n + 1],
        vec![0.0; n + 1],
        vec![0.0; n + 1],
    );
    match start {
        Some(d0) => {
            b[0] = 2.0 * h[0];
            c[0] = h[0];
            r[0] = 6.0 * ((v[1] - v[0]) / h[0] - d0);
        }
        None => b[0] = 1.0,
    }
    for i in 1..n {
        a[i] = h[i - 1];
        b[i] = 2.0 * (h[i - 1] + h[i]);
        c[i] = h[i];
        r[i] = 6.0 * ((v[i + 1] - v[i]) / h[i] - (v[i] - v[i - 1]) / h[i - 1]);
    }
    match end {
        Some(dn) => {
            a[n] = h[n - 1];
            b[n] = 2.0 * h[n - 1];
            r[n] = 6.0 * (dn - (v[n] - v[n - 1]) / h[n - 1]);
        }
        None => b[n] = 1.0,
    }
    // Thomas algorithm.
    for i in 1..=n {
        let w = a[i] / b[i - 1];
        b[i] -= w * c[i - 1];
        r[i] -= w * r[i - 1];
    }
    let mut m = vec![0.0; n + 1];
    m[n] = r[n] / b[n];
    for i in (0..n).rev() {
        m[i] = (r[i] - c[i] * m[i + 1]) / b[i];
    }
    m
}

// -- hatches ------------------------------------------------------------------------

struct Cursor<'a> {
    pairs: &'a [Pair],
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<i32> {
        self.pairs.get(self.at).map(|p| p.code)
    }

    /// The next pair's value if it has `code`.
    fn take(&mut self, code: i32) -> Option<f64> {
        let pair = self.pairs.get(self.at).filter(|p| p.code == code)?;
        self.at += 1;
        Some(pair.value.parse().unwrap_or(0.0))
    }

    fn take_or(&mut self, code: i32, default: f64) -> f64 {
        self.take(code).unwrap_or(default)
    }

    fn point(&mut self, x_code: i32) -> Point {
        Point::new(self.take_or(x_code, 0.0), self.take_or(x_code + 10, 0.0))
    }

    fn skip_sources(&mut self) {
        if let Some(count) = self.take(97) {
            for _ in 0..count as usize {
                self.take(330);
            }
        }
    }
}

/// Every boundary path of a HATCH, as (path, closed).
fn hatch_boundaries(e: &Entity) -> Vec<(BezPath, bool)> {
    let Some(start) = e.pairs.iter().position(|p| p.code == 91) else {
        return Vec::new();
    };
    let count = e.pairs[start].value.parse::<usize>().unwrap_or(0);
    let mut cursor = Cursor {
        pairs: &e.pairs,
        at: start + 1,
    };
    let mut result = Vec::new();
    for _ in 0..count {
        let Some(flags) = cursor.take(92) else { break };
        let flags = flags as i64;
        if flags & 2 != 0 {
            let has_bulge = cursor.take_or(72, 0.0) != 0.0;
            let closed = cursor.take_or(73, 1.0) != 0.0;
            let n = cursor.take_or(93, 0.0) as usize;
            let vertices: Vec<(Point, f64)> = (0..n)
                .map(|_| {
                    let p = cursor.point(10);
                    let bulge = if has_bulge {
                        cursor.take_or(42, 0.0)
                    } else {
                        0.0
                    };
                    (p, bulge)
                })
                .collect();
            // Hatch boundaries are areas: always closed.
            let _ = closed;
            result.push((polyline(&vertices, true), true));
        } else {
            let edges = cursor.take_or(93, 0.0) as usize;
            let mut bez = BezPath::new();
            for _ in 0..edges {
                let Some(kind) = cursor.take(72) else { break };
                let piece = hatch_edge(&mut cursor, kind as i64);
                append_connected(&mut bez, &piece);
            }
            if !bez.elements().is_empty() {
                bez.close_path();
                result.push((bez, true));
            }
        }
        cursor.skip_sources();
    }
    result
}

fn hatch_edge(cursor: &mut Cursor, kind: i64) -> BezPath {
    match kind {
        1 => {
            let (a, b) = (cursor.point(10), cursor.point(11));
            let mut bez = BezPath::new();
            bez.move_to(a);
            bez.line_to(b);
            bez
        }
        2 => {
            let center = cursor.point(10);
            let radius = cursor.take_or(40, 0.0);
            let (start, end) = (cursor.take_or(50, 0.0), cursor.take_or(51, 360.0));
            let ccw = cursor.take_or(73, 1.0) != 0.0;
            let arc = if ccw {
                Arc::new(
                    center,
                    Vec2::splat(radius),
                    start.to_radians(),
                    positive_sweep((end - start).to_radians()),
                    0.0,
                )
            } else {
                // Clockwise edges store their angles mirrored.
                Arc::new(
                    center,
                    Vec2::splat(radius),
                    (-start).to_radians(),
                    -positive_sweep((end - start).to_radians()),
                    0.0,
                )
            };
            arc.to_path(0.1)
        }
        3 => {
            let center = cursor.point(10);
            let major = cursor.point(11).to_vec2();
            let ratio = cursor.take_or(40, 1.0);
            let (start, end) = (
                cursor.take_or(50, 0.0).to_radians(),
                cursor.take_or(51, 360.0).to_radians(),
            );
            let ccw = cursor.take_or(73, 1.0) != 0.0;
            if ccw {
                ellipse_arc(center, major, ratio, start, positive_sweep(end - start))
            } else {
                ellipse_arc(center, major, ratio, -start, -positive_sweep(end - start))
            }
        }
        4 => {
            let degree = cursor.take_or(94, 3.0) as usize;
            let rational = cursor.take_or(73, 0.0) != 0.0;
            let _periodic = cursor.take_or(74, 0.0);
            let knot_count = cursor.take_or(95, 0.0) as usize;
            let control_count = cursor.take_or(96, 0.0) as usize;
            let knots: Vec<f64> = (0..knot_count).map(|_| cursor.take_or(40, 0.0)).collect();
            let mut control = Vec::new();
            let mut weights = Vec::new();
            for _ in 0..control_count {
                control.push(cursor.point(10));
                if rational {
                    weights.push(cursor.take_or(42, 1.0));
                }
            }
            // Optional fit data (newer files): a count followed by points.
            if cursor.peek() == Some(97)
                && cursor
                    .pairs
                    .get(cursor.at + 1)
                    .is_some_and(|p| p.code == 11)
            {
                let fit_count = cursor.take_or(97, 0.0) as usize;
                for _ in 0..fit_count {
                    cursor.point(11);
                }
                cursor.take(12);
                cursor.take(22);
                cursor.take(13);
                cursor.take(23);
            }
            spline_path(degree, &knots, &control, &weights, false)
                .map(|(b, _)| b)
                .unwrap_or_default()
        }
        _ => BezPath::new(),
    }
}

/// Add `piece` to `bez`, continuing the current subpath when it starts
/// where the last one ended.
fn append_connected(bez: &mut BezPath, piece: &BezPath) {
    let mut elements = piece.elements().iter();
    match (
        bez.elements().last().and_then(|e| e.end_point()),
        elements.next(),
    ) {
        (Some(end), Some(PathEl::MoveTo(start))) if (end - *start).hypot() < 1e-9 => {}
        (_, Some(first)) => bez.push(*first),
        _ => return,
    }
    for el in elements {
        bez.push(*el);
    }
}

// -- joining ------------------------------------------------------------------------

fn near(a: Point, b: Point, tolerance: f64) -> bool {
    (a.x - b.x).abs() <= tolerance && (a.y - b.y).abs() <= tolerance
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum End {
    Start,
    End,
}

/// Chain open paths whose endpoints meet into longer ones, closing any
/// chain that ends where it starts. Returns (closed, still_open).
/// Endpoints are bucketed on a tolerance-sized grid, so this stays linear
/// even for drawings made of thousands of loose LINEs.
fn join(paths: Vec<Chain>, tolerance: f64) -> (Vec<Chain>, Vec<Chain>) {
    let mut closed = Vec::new();
    let mut pending: BTreeMap<usize, Chain> = BTreeMap::new();
    for path in paths {
        if path.closed || (path.segments.len() > 1 && near(path.start, path.end(), tolerance)) {
            closed.push(path);
        } else {
            let index = pending.len();
            pending.insert(index, path);
        }
    }
    let cell = |p: Point| {
        (
            (p.x / tolerance).round() as i64,
            (p.y / tolerance).round() as i64,
        )
    };
    let mut buckets: HashMap<(i64, i64), HashSet<(usize, End)>> = HashMap::new();
    for (index, path) in &pending {
        buckets
            .entry(cell(path.start))
            .or_default()
            .insert((*index, End::Start));
        buckets
            .entry(cell(path.end()))
            .or_default()
            .insert((*index, End::End));
    }
    let take = |index: usize,
                pending: &mut BTreeMap<usize, Chain>,
                buckets: &mut HashMap<(i64, i64), HashSet<(usize, End)>>| {
        let path = pending.remove(&index).unwrap();
        if let Some(b) = buckets.get_mut(&cell(path.start)) {
            b.remove(&(index, End::Start));
        }
        if let Some(b) = buckets.get_mut(&cell(path.end())) {
            b.remove(&(index, End::End));
        }
        path
    };
    let find = |point: Point,
                pending: &BTreeMap<usize, Chain>,
                buckets: &HashMap<(i64, i64), HashSet<(usize, End)>>| {
        let (cx, cy) = cell(point);
        let mut hits: Vec<(usize, End)> = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(bucket) = buckets.get(&(cx + dx, cy + dy)) {
                    for &(index, end) in bucket {
                        let path = &pending[&index];
                        let endpoint = if end == End::Start {
                            path.start
                        } else {
                            path.end()
                        };
                        if near(point, endpoint, tolerance) {
                            hits.push((index, end));
                        }
                    }
                }
            }
        }
        // Deterministic choice among several candidates.
        hits.into_iter()
            .min_by_key(|(index, end)| (*index, *end == End::End))
    };

    let mut still_open = Vec::new();
    while let Some(&first) = pending.keys().next() {
        let mut chain = take(first, &mut pending, &mut buckets);
        while let Some((index, end)) = find(chain.end(), &pending, &buckets) {
            let piece = take(index, &mut pending, &mut buckets);
            let piece = if end == End::Start {
                piece
            } else {
                piece.reversed()
            };
            chain.segments.extend(piece.segments);
        }
        while let Some((index, end)) = find(chain.start, &pending, &buckets) {
            let piece = take(index, &mut pending, &mut buckets);
            let mut piece = if end == End::End {
                piece
            } else {
                piece.reversed()
            };
            piece.segments.extend(chain.segments);
            chain = piece;
        }
        if chain.segments.len() > 1 && near(chain.start, chain.end(), tolerance) {
            chain.closed = true;
            closed.push(chain);
        } else {
            still_open.push(chain);
        }
    }
    (closed, still_open)
}
