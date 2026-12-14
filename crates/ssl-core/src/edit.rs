//! Editing the document as the user does: a selection, the operations on
//! it, the clipboard and the undo history. The canvas and menus call these;
//! each operation records its own undo step.

use kurbo::{Affine, BezPath, Point, Rect, Vec2};

use crate::color::Rgba;
use crate::document::{Document, Selection, clone_shapes};
use crate::geom::boolean::{self, BooleanOp, Region};
use crate::geom::smoothing::smooth_path;
use crate::geom::transforms::{self, Alignment};
use crate::i18n::tr_noop;
use crate::line_type::LineType;
use crate::shape::{
    DEFAULT_FILL_COLOR, DEFAULT_LINE_COLOR, Geometry, Shape, ShapeId, TextStyle, new_group_id,
};
use crate::undo::UndoHistory;

/// How far apart (mm) successive duplicates or pastes land, so they don't
/// stack exactly on top of the original and go unnoticed.
pub const DUPLICATE_OFFSET_MM: f64 = 10.0;
pub const NUDGE_MM: f64 = 1.0;
pub const NUDGE_SHIFT_MM: f64 = 10.0;

/// What new shapes get.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeDefaults {
    pub line_type: LineType,
    pub line_color: Rgba,
    pub fill_color: Rgba,
}

impl Default for ShapeDefaults {
    fn default() -> Self {
        ShapeDefaults {
            line_type: LineType::Cut,
            line_color: DEFAULT_LINE_COLOR,
            fill_color: DEFAULT_FILL_COLOR,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BooleanOutcome {
    pub applied: bool,
    /// Some input had open subpaths, which were treated as closed.
    pub closed_open_paths: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportOutcome {
    pub ids: Vec<ShapeId>,
    pub scaled_down: bool,
    pub fits_on_media: bool,
}

pub struct Editor {
    pub document: Document,
    /// Always whole groups (see `select`).
    pub selection: Selection,
    pub history: UndoHistory,
    pub defaults: ShapeDefaults,
    /// New text starts in the last style used.
    pub last_text_style: Option<TextStyle>,
    clipboard: Vec<Shape>,
    paste_count: u32,
}

impl Default for Editor {
    fn default() -> Self {
        Editor::new(Document::new())
    }
}

impl Editor {
    pub fn new(document: Document) -> Self {
        let history = UndoHistory::new(&document.shapes);
        Editor {
            document,
            selection: Selection::new(),
            history,
            defaults: ShapeDefaults::default(),
            last_text_style: None,
            clipboard: Vec::new(),
            paste_count: 0,
        }
    }

    /// Start over with `document` (new or opened project): no selection,
    /// no history. The clipboard survives.
    pub fn load(&mut self, document: Document) {
        self.history.reset(&document.shapes);
        self.document = document;
        self.selection.clear();
    }

    pub fn record(&mut self, label: &str) -> bool {
        self.history.record(label, false, &self.document.shapes)
    }

    pub fn record_merged(&mut self, label: &str) -> bool {
        self.history.record(label, true, &self.document.shapes)
    }

    pub fn undo(&mut self) -> bool {
        match self.history.undo() {
            Some(shapes) => {
                self.restore(shapes);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.history.redo() {
            Some(shapes) => {
                self.restore(shapes);
                true
            }
            None => false,
        }
    }

    fn restore(&mut self, shapes: Vec<Shape>) {
        self.document.shapes = shapes;
        let document = &self.document;
        self.selection.retain(|id| document.get(*id).is_some());
    }

    // -- selection -------------------------------------------------------------------

    /// Set the selection, keeping groups selected or deselected as a whole.
    pub fn select(&mut self, wanted: Selection) {
        self.selection = self.document.expand_selection(&self.selection, &wanted);
    }

    pub fn select_only(&mut self, ids: impl IntoIterator<Item = ShapeId>) {
        self.selection = ids.into_iter().collect();
    }

    pub fn select_all(&mut self) {
        self.selection = self.document.shapes.iter().map(|s| s.id).collect();
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// Selected ids, bottom-most first.
    pub fn selected_ids(&self) -> Vec<ShapeId> {
        self.document.ids_in_order(&self.selection)
    }

    pub fn selected_shapes(&self) -> impl Iterator<Item = &Shape> {
        self.document.shapes_in(&self.selection)
    }

    pub fn has_selection(&self) -> bool {
        !self.selection.is_empty()
    }

    pub fn selection_rect(&self) -> Option<Rect> {
        transforms::group_scene_rect(self.selected_shapes())
    }

    /// The topmost shape at `point` (scene mm), within `tolerance` mm of
    /// its outline, or inside it when it is filled (text: anywhere in its
    /// box, so a click between letters still hits).
    pub fn shape_at(&self, point: Point, tolerance: f64) -> Option<ShapeId> {
        self.document
            .shapes
            .iter()
            .rev()
            .find(|shape| hit_test(shape, point, tolerance))
            .map(|s| s.id)
    }

    /// Shapes whose outline lies within `rect`... or touches it, as Qt's
    /// rubber band does (IntersectsItemShape).
    pub fn shapes_in_rect(&self, rect: Rect) -> Selection {
        self.document
            .shapes
            .iter()
            .filter(|s| intersects_rect(s, rect))
            .map(|s| s.id)
            .collect()
    }

    // -- adding shapes ----------------------------------------------------------------

    /// A new shape in the default line type and colors.
    pub fn styled(&self, geometry: Geometry) -> Shape {
        let mut shape = Shape::new(geometry, self.defaults.line_type);
        shape.line_color = self.defaults.line_color;
        shape.fill_color = self.defaults.fill_color;
        shape
    }

    /// Add on top, select it alone and record `label`.
    pub fn add_shape(&mut self, shape: Shape, label: &str) -> ShapeId {
        let id = self.document.add(shape);
        self.select_only([id]);
        self.record(label);
        id
    }

    pub fn add_text(&mut self, origin: Point, text: &str, style: TextStyle) -> ShapeId {
        self.last_text_style = Some(style.clone());
        let mut shape = crate::text::text_shape(text, style, origin, self.defaults.line_type);
        shape.line_color = self.defaults.line_color;
        shape.fill_color = self.defaults.fill_color;
        self.add_shape(shape, tr_noop("Add text"))
    }

    /// New text and style for a text shape, keeping its size changes,
    /// mirroring and rotation. Returns whether it changed.
    pub fn set_text(&mut self, id: ShapeId, text: &str, style: TextStyle) -> bool {
        let Some(shape) = self.document.get_mut(id) else {
            return false;
        };
        if !crate::text::set_text(shape, text, &style) {
            return false;
        }
        self.last_text_style = Some(style);
        self.record(tr_noop("Edit text"))
    }

    /// Replace the selected text with plain paths of the same outline.
    /// Returns how many were converted.
    pub fn convert_text_to_outlines(&mut self) -> usize {
        let mut converted = 0;
        for shape in self
            .document
            .shapes
            .iter_mut()
            .filter(|s| self.selection.contains(&s.id) && s.is_text())
        {
            *shape = shape.clone().into_plain_path();
            converted += 1;
        }
        if converted > 0 {
            self.record(tr_noop("Convert to outlines"));
        }
        converted
    }

    /// Add imported paths (mm) as one unit, centered on the media; several
    /// are grouped so the drawing moves as a whole. `scale_to_fit` shrinks
    /// anything larger than 90% of the media -- right for a traced image,
    /// whose size is only a guess from its dpi, wrong for a DXF, whose
    /// dimensions are exact.
    pub fn add_imported_paths(
        &mut self,
        paths: &[BezPath],
        label: &str,
        scale_to_fit: bool,
    ) -> ImportOutcome {
        let Some(bounds) = paths
            .iter()
            .filter_map(crate::geom::path::bounds)
            .reduce(|a, b| a.union(b))
        else {
            return ImportOutcome {
                ids: Vec::new(),
                scaled_down: false,
                fits_on_media: true,
            };
        };
        let (media_w, media_h) = (self.document.media.width_mm, self.document.media.height_mm);
        let mut scale: f64 = 1.0;
        if scale_to_fit {
            scale = scale
                .min(0.9 * media_w / bounds.width().max(1e-9))
                .min(0.9 * media_h / bounds.height().max(1e-9));
        }
        let placement = Affine::translate((media_w / 2.0, media_h / 2.0))
            * Affine::scale(scale)
            * Affine::translate(-bounds.center().to_vec2());
        let group_path = if paths.len() > 1 {
            vec![new_group_id()]
        } else {
            Vec::new()
        };
        let mut ids = Vec::new();
        for path in paths {
            let mut shape = self.styled(Geometry::Path {
                path: crate::geom::path::transformed(path, placement),
                fill_rule: crate::geom::FillRule::EvenOdd,
            });
            shape.group_path = group_path.clone();
            ids.push(self.document.add(shape));
        }
        self.select_only(ids.iter().copied());
        self.record(label);
        let fits_on_media = bounds.width() * scale <= media_w && bounds.height() * scale <= media_h;
        ImportOutcome {
            ids,
            scaled_down: scale < 1.0,
            fits_on_media,
        }
    }

    // -- clipboard -----------------------------------------------------------------------

    pub fn copy(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.clipboard = self.document.clone_shapes(&self.selection);
        self.paste_count = 0;
    }

    pub fn can_paste(&self) -> bool {
        !self.clipboard.is_empty()
    }

    pub fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        self.paste_count += 1;
        let offset = Vec2::new(DUPLICATE_OFFSET_MM, DUPLICATE_OFFSET_MM) * self.paste_count as f64;
        // Fresh group ids for every paste.
        let pasted = clone_shapes(&self.clipboard);
        self.add_clones(pasted, offset, tr_noop("Paste"));
    }

    pub fn duplicate(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let duplicates = self.document.clone_shapes(&self.selection);
        self.add_clones(
            duplicates,
            Vec2::new(DUPLICATE_OFFSET_MM, DUPLICATE_OFFSET_MM),
            tr_noop("Duplicate"),
        );
    }

    fn add_clones(&mut self, clones: Vec<Shape>, offset: Vec2, label: &str) {
        let mut ids = Vec::new();
        for mut clone in clones {
            clone.pos += offset;
            ids.push(self.document.add(clone));
        }
        self.select_only(ids);
        self.record(label);
    }

    pub fn delete(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        self.document.remove(&self.selection);
        self.selection.clear();
        self.record(tr_noop("Delete"));
    }

    // -- groups ----------------------------------------------------------------------------

    /// Wrap the selection in a new outermost group; selected groups become
    /// nested groups.
    pub fn group(&mut self) {
        if self.selection.len() < 2 {
            return;
        }
        let group_id = new_group_id();
        for shape in self
            .document
            .shapes
            .iter_mut()
            .filter(|s| self.selection.contains(&s.id))
        {
            shape.group_path.insert(0, group_id.clone());
        }
        self.record(tr_noop("Group"));
    }

    /// Remove one level of grouping; nested groups come back out as groups.
    pub fn ungroup(&mut self) {
        for shape in self
            .document
            .shapes
            .iter_mut()
            .filter(|s| self.selection.contains(&s.id))
        {
            if !shape.group_path.is_empty() {
                shape.group_path.remove(0);
            }
        }
        self.record(tr_noop("Ungroup"));
    }

    // -- stacking order ------------------------------------------------------------------

    fn restack(&mut self, order: Vec<Shape>) {
        if order
            .iter()
            .map(|s| s.id)
            .eq(self.document.shapes.iter().map(|s| s.id))
        {
            return;
        }
        self.document.shapes = order;
        self.record(tr_noop("Arrange"));
    }

    fn partitioned(&self) -> (Vec<Shape>, Vec<Shape>) {
        self.document
            .shapes
            .iter()
            .cloned()
            .partition(|s| self.selection.contains(&s.id))
    }

    pub fn bring_to_front(&mut self) {
        let (selected, mut rest) = self.partitioned();
        rest.extend(selected);
        self.restack(rest);
    }

    pub fn send_to_back(&mut self) {
        let (mut selected, rest) = self.partitioned();
        selected.extend(rest);
        self.restack(selected);
    }

    pub fn bring_forward(&mut self) {
        let mut order = self.document.shapes.clone();
        for i in (0..order.len().saturating_sub(1)).rev() {
            if self.selection.contains(&order[i].id) && !self.selection.contains(&order[i + 1].id) {
                order.swap(i, i + 1);
            }
        }
        self.restack(order);
    }

    pub fn send_backward(&mut self) {
        let mut order = self.document.shapes.clone();
        for i in 1..order.len() {
            if self.selection.contains(&order[i].id) && !self.selection.contains(&order[i - 1].id) {
                order.swap(i, i - 1);
            }
        }
        self.restack(order);
    }

    // -- line type and colors --------------------------------------------------------------

    pub fn set_line_type(&mut self, line_type: LineType) {
        self.defaults.line_type = line_type;
        self.for_selected(|s| s.line_type = line_type);
        self.record(tr_noop("Change line type"));
    }

    pub fn set_line_color(&mut self, color: Rgba) {
        self.defaults.line_color = color;
        self.for_selected(|s| s.line_color = color);
        // A color picker reports every step of a drag: one undo step.
        self.record_merged(tr_noop("Change line color"));
    }

    pub fn set_fill_color(&mut self, color: Rgba) {
        self.defaults.fill_color = color;
        self.for_selected(|s| s.fill_color = color);
        self.record_merged(tr_noop("Change fill color"));
    }

    /// Corner radius of the selected rectangles; false if none is selected.
    pub fn set_corner_radius(&mut self, radius: f64) -> bool {
        let mut any = false;
        self.for_selected(|s| {
            if let Geometry::Rect { corner_radius, .. } = &mut s.geometry {
                *corner_radius = radius;
                any = true;
            }
        });
        if any {
            self.record_merged(tr_noop("Corner radius"));
        }
        any
    }

    fn for_selected(&mut self, mut change: impl FnMut(&mut Shape)) {
        for shape in self
            .document
            .shapes
            .iter_mut()
            .filter(|s| self.selection.contains(&s.id))
        {
            change(shape);
        }
    }

    // -- move / resize / flip / rotate / align ---------------------------------------------

    pub fn move_selection(&mut self, delta: Vec2) {
        self.move_selection_as(delta, tr_noop("Move"), false);
    }

    /// Arrow keys: steps merge into one undo step.
    pub fn nudge(&mut self, delta: Vec2) {
        self.move_selection_as(delta, tr_noop("Nudge"), true);
    }

    fn move_selection_as(&mut self, delta: Vec2, label: &str, merge: bool) {
        if self.selection.is_empty() {
            return;
        }
        let ids = self.selected_ids();
        transforms::move_shapes(&mut self.document, &ids, delta);
        self.history.record(label, merge, &self.document.shapes);
    }

    /// Move/resize so the selection's bounding box is exactly `rect` (typed
    /// in or dragged in the transform panel: consecutive edits merge).
    pub fn set_selection_rect(&mut self, rect: Rect) {
        if self.selection.is_empty() {
            return;
        }
        let ids = self.selected_ids();
        transforms::set_group_rect(&mut self.document, &ids, rect);
        self.record_merged(tr_noop("Transform"));
    }

    pub fn align(&mut self, alignment: Alignment) {
        let units = self.document.units(&self.selection);
        if units.is_empty() {
            return;
        }
        // One unit aligns to the media: how a design gets centered on it.
        let reference = if units.len() == 1 {
            self.document.media.rect()
        } else {
            match self.selection_rect() {
                Some(rect) => rect,
                None => return,
            }
        };
        transforms::align_units(&mut self.document, &units, alignment, reference);
        self.record(tr_noop("Align"));
    }

    pub fn distribute(&mut self, horizontal: bool) {
        let units = self.document.units(&self.selection);
        transforms::distribute_units(&mut self.document, &units, horizontal);
        self.record(tr_noop("Distribute"));
    }

    pub fn flip(&mut self, horizontal: bool) {
        if self.selection.is_empty() {
            return;
        }
        let ids = self.selected_ids();
        transforms::flip(&mut self.document, &ids, horizontal);
        self.record(tr_noop("Flip"));
    }

    /// Positive is clockwise on screen.
    pub fn rotate(&mut self, degrees: f64) {
        if self.selection.is_empty() {
            return;
        }
        let ids = self.selected_ids();
        transforms::rotate(&mut self.document, &ids, degrees);
        self.record(tr_noop("Rotate"));
    }

    // -- combining shapes ----------------------------------------------------------------

    fn selected_regions(&self) -> (Vec<Shape>, Vec<BezPath>, bool) {
        let shapes: Vec<Shape> = self.selected_shapes().cloned().collect();
        let paths: Vec<BezPath> = shapes.iter().map(Shape::scene_path).collect();
        let open = paths.iter().any(boolean::has_open_subpath);
        (shapes, paths, open)
    }

    /// Replace the selection with one combined path, styled like the
    /// bottom-most shape (the base the others are welded onto or cut from).
    pub fn apply_boolean(&mut self, operation: BooleanOp) -> BooleanOutcome {
        if self.selection.len() < 2 {
            return BooleanOutcome {
                applied: false,
                closed_open_paths: false,
            };
        }
        let (shapes, paths, closed_open_paths) = self.selected_regions();
        let regions: Vec<Region> = shapes
            .iter()
            .zip(&paths)
            .map(|(s, p)| Region::new(p, s.fill_rule()))
            .collect();
        let result = boolean::combine(&regions, operation);
        if crate::geom::path::is_empty(&result) {
            return BooleanOutcome {
                applied: false,
                closed_open_paths,
            };
        }
        let base = &shapes[0];
        let combined =
            Shape::path(result, base.line_type).with_colors(base.line_color, base.fill_color);
        self.document.remove(&self.selection);
        let id = self.document.add(combined);
        self.select_only([id]);
        self.record(operation.english_label());
        BooleanOutcome {
            applied: true,
            closed_open_paths,
        }
    }

    /// Replace the selection with every separate piece its overlaps form,
    /// each styled like the topmost shape covering it.
    pub fn apply_fragment(&mut self) -> BooleanOutcome {
        if self.selection.len() < 2 {
            return BooleanOutcome {
                applied: false,
                closed_open_paths: false,
            };
        }
        let (shapes, paths, closed_open_paths) = self.selected_regions();
        let regions: Vec<Region> = shapes
            .iter()
            .zip(&paths)
            .map(|(s, p)| Region::new(p, s.fill_rule()))
            .collect();
        let pieces = boolean::fragment(&regions);
        if pieces.is_empty() {
            return BooleanOutcome {
                applied: false,
                closed_open_paths,
            };
        }
        self.document.remove(&self.selection);
        let mut ids = Vec::new();
        for (path, owner) in pieces {
            let source = &shapes[owner];
            ids.push(
                self.document.add(
                    Shape::path(path, source.line_type)
                        .with_colors(source.line_color, source.fill_color),
                ),
            );
        }
        self.select_only(ids);
        self.record(tr_noop("Fragment"));
        BooleanOutcome {
            applied: true,
            closed_open_paths,
        }
    }

    /// One new shape outlining the selection offset by `distance` mm
    /// (positive = outward). The originals stay; an outward offset goes
    /// directly beneath the selection (a border or backing), an inward one
    /// directly above it. None if nothing is left.
    pub fn add_offset(&mut self, distance: f64, round_corners: bool) -> Option<ShapeId> {
        if self.selection.is_empty() || distance == 0.0 {
            return None;
        }
        let (shapes, paths, _) = self.selected_regions();
        let regions: Vec<Region> = shapes
            .iter()
            .zip(&paths)
            .map(|(s, p)| Region::new(p, s.fill_rule()))
            .collect();
        let outline = boolean::offset_paths(&regions, distance, round_corners);
        if crate::geom::path::is_empty(&outline) {
            return None;
        }
        let shape = self.styled(Geometry::Path {
            path: outline,
            fill_rule: crate::geom::FillRule::EvenOdd,
        });
        let id = shape.id;
        let index = if distance > 0.0 {
            self.document.index_of(shapes[0].id)?
        } else {
            self.document.index_of(shapes[shapes.len() - 1].id)? + 1
        };
        self.document.shapes.insert(index, shape);
        self.select_only([id]);
        self.record(tr_noop("Offset"));
        Some(id)
    }

    /// Refit the selected paths with smooth curves within `tolerance` mm.
    /// Rectangles, ellipses and text are already smooth and stay. Returns
    /// how many shapes changed.
    pub fn smooth_selection(&mut self, tolerance: f64) -> usize {
        let mut changed = 0;
        for shape in self
            .document
            .shapes
            .iter_mut()
            .filter(|s| self.selection.contains(&s.id))
        {
            let Geometry::Path { path, .. } = &mut shape.geometry else {
                continue;
            };
            let smoothed = smooth_path(path, tolerance);
            if crate::geom::path::is_empty(&smoothed) {
                continue;
            }
            *path = smoothed;
            changed += 1;
        }
        if changed > 0 {
            self.record(tr_noop("Smooth"));
        }
        changed
    }
}

/// Whether `point` (scene mm) hits `shape`: near its outline, or inside it
/// when filled. Text counts its whole box.
pub fn hit_test(shape: &Shape, point: Point, tolerance: f64) -> bool {
    let bounds = shape.scene_bounds();
    if !bounds.inflate(tolerance, tolerance).contains(point) {
        return false;
    }
    if shape.is_text() {
        return true;
    }
    let path = shape.scene_path();
    let polylines = crate::geom::path::flatten(&path, tolerance.min(0.1) * 0.5);
    let near_outline = polylines.iter().any(|(points, closed)| {
        let count = points.len();
        let segments = if *closed {
            count
        } else {
            count.saturating_sub(1)
        };
        (0..segments)
            .any(|i| distance_to_segment(point, points[i], points[(i + 1) % count]) <= tolerance)
            || (count == 1 && (points[0] - point).hypot() <= tolerance)
    });
    if near_outline {
        return true;
    }
    if shape.fill_color.a == 0 {
        return false;
    }
    inside(&polylines, point, shape.fill_rule())
}

fn inside(
    polylines: &[(Vec<Point>, bool)],
    point: Point,
    fill_rule: crate::geom::FillRule,
) -> bool {
    let mut winding = 0i32;
    for (points, _) in polylines {
        let count = points.len();
        for i in 0..count {
            let (a, b) = (points[i], points[(i + 1) % count]);
            if (a.y <= point.y) != (b.y <= point.y) {
                let x = a.x + (point.y - a.y) / (b.y - a.y) * (b.x - a.x);
                if x > point.x {
                    winding += if b.y > a.y { 1 } else { -1 };
                }
            }
        }
    }
    match fill_rule {
        crate::geom::FillRule::NonZero => winding != 0,
        crate::geom::FillRule::EvenOdd => winding % 2 != 0,
    }
}

pub fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let length_sq = ab.hypot2();
    if length_sq == 0.0 {
        return (p - a).hypot();
    }
    let t = ((p - a).dot(ab) / length_sq).clamp(0.0, 1.0);
    (p - (a + ab * t)).hypot()
}

/// Whether the shape's outline (or, filled, its area) touches `rect`.
fn intersects_rect(shape: &Shape, rect: Rect) -> bool {
    let bounds = shape.scene_bounds();
    if bounds.intersect(rect).is_zero_area()
        && !(rect.contains(bounds.origin()) || bounds.contains(rect.origin()))
    {
        // Degenerate (a straight line) bounds can still overlap.
        if bounds.x1 < rect.x0 || bounds.x0 > rect.x1 || bounds.y1 < rect.y0 || bounds.y0 > rect.y1
        {
            return false;
        }
    }
    if rect.contains(bounds.origin()) && rect.contains(Point::new(bounds.x1, bounds.y1)) {
        return true;
    }
    if shape.is_text() {
        return true;
    }
    let polylines = crate::geom::path::flatten(&shape.scene_path(), 0.05);
    for (points, closed) in &polylines {
        let count = points.len();
        if points.iter().any(|p| rect.contains(*p)) {
            return true;
        }
        let segments = if *closed {
            count
        } else {
            count.saturating_sub(1)
        };
        for i in 0..segments {
            if segment_crosses_rect(points[i], points[(i + 1) % count], rect) {
                return true;
            }
        }
    }
    shape.fill_color.a != 0 && inside(&polylines, rect.center(), shape.fill_rule())
}

fn segment_crosses_rect(a: Point, b: Point, rect: Rect) -> bool {
    let corners = [
        Point::new(rect.x0, rect.y0),
        Point::new(rect.x1, rect.y0),
        Point::new(rect.x1, rect.y1),
        Point::new(rect.x0, rect.y1),
    ];
    (0..4).any(|i| segments_intersect(a, b, corners[i], corners[(i + 1) % 4]))
}

fn segments_intersect(p1: Point, p2: Point, q1: Point, q2: Point) -> bool {
    let cross = |o: Point, a: Point, b: Point| (a - o).cross(b - o);
    let d1 = cross(q1, q2, p1);
    let d2 = cross(q1, q2, p2);
    let d3 = cross(p1, p2, q1);
    let d4 = cross(p1, p2, q2);
    ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, size: f64) -> Shape {
        Shape::rect(Rect::new(x, y, x + size, y + size), LineType::Cut)
    }

    fn editor_with(shapes: Vec<Shape>) -> (Editor, Vec<ShapeId>) {
        let ids = shapes.iter().map(|s| s.id).collect();
        let mut document = Document::new();
        document.shapes = shapes;
        (Editor::new(document), ids)
    }

    #[test]
    fn duplicate_and_paste_offset_and_undo() {
        let (mut editor, ids) = editor_with(vec![square(0.0, 0.0, 10.0)]);
        editor.select_only([ids[0]]);
        editor.duplicate();
        assert_eq!(editor.document.shapes.len(), 2);
        assert_eq!(
            editor.selection_rect().unwrap().origin(),
            Point::new(10.0, 10.0)
        );
        editor.copy();
        editor.paste();
        editor.paste();
        assert_eq!(editor.document.shapes.len(), 4);
        assert_eq!(
            editor.selection_rect().unwrap().origin(),
            Point::new(30.0, 30.0)
        );
        editor.undo();
        editor.undo();
        editor.undo();
        assert_eq!(editor.document.shapes.len(), 1);
        assert!(editor.selection.is_empty());
    }

    #[test]
    fn groups_select_and_nest() {
        let (mut editor, ids) = editor_with(vec![
            square(0.0, 0.0, 10.0),
            square(20.0, 0.0, 10.0),
            square(40.0, 0.0, 10.0),
        ]);
        editor.select_only([ids[0], ids[1]]);
        editor.group();
        editor.clear_selection();
        editor.select([ids[0]].into());
        assert_eq!(editor.selection.len(), 2);
        // Deselecting one member deselects its whole group.
        editor.select([ids[0], ids[2]].into());
        assert_eq!(editor.selection, [ids[2]].into());
        editor.clear_selection();
        editor.select([ids[0], ids[2]].into());
        assert_eq!(editor.selection.len(), 3);
        editor.group();
        assert_eq!(editor.document.get(ids[0]).unwrap().group_path.len(), 2);
        editor.ungroup();
        assert_eq!(editor.document.get(ids[0]).unwrap().group_path.len(), 1);
        assert!(editor.document.get(ids[2]).unwrap().group_path.is_empty());
    }

    #[test]
    fn stacking_order() {
        let (mut editor, ids) = editor_with((0..4).map(|i| square(i as f64, 0.0, 5.0)).collect());
        editor.select_only([ids[0]]);
        editor.bring_forward();
        assert_eq!(
            editor.document.ids_in_order(&ids.iter().copied().collect()),
            vec![ids[1], ids[0], ids[2], ids[3]]
        );
        editor.bring_to_front();
        assert_eq!(editor.document.shapes.last().unwrap().id, ids[0]);
        editor.send_to_back();
        assert_eq!(editor.document.shapes[0].id, ids[0]);
        // Already at the back: nothing recorded.
        let can_undo_before = editor.history.undo_label().map(String::from);
        editor.send_backward();
        assert_eq!(
            editor.history.undo_label().map(String::from),
            can_undo_before
        );
    }

    #[test]
    fn weld_takes_the_bottom_style_and_subtract_cuts() {
        let mut bottom = square(0.0, 0.0, 10.0);
        bottom.line_color = Rgba::rgb(255, 0, 0);
        let (mut editor, ids) = editor_with(vec![bottom, square(5.0, 0.0, 10.0)]);
        editor.select_only(ids.clone());
        assert!(editor.apply_boolean(BooleanOp::Weld).applied);
        assert_eq!(editor.document.shapes.len(), 1);
        let welded = &editor.document.shapes[0];
        assert_eq!(welded.line_color, Rgba::rgb(255, 0, 0));
        assert!((welded.scene_bounds().width() - 15.0).abs() < 1e-6);

        let (mut editor, ids) = editor_with(vec![square(0.0, 0.0, 10.0), square(50.0, 0.0, 10.0)]);
        editor.select_only(ids);
        assert!(!editor.apply_boolean(BooleanOp::Intersect).applied);
        assert_eq!(editor.document.shapes.len(), 2);
    }

    #[test]
    fn fragment_and_offset_placement() {
        let (mut editor, ids) = editor_with(vec![square(0.0, 0.0, 10.0), square(5.0, 0.0, 10.0)]);
        editor.select_only(ids.clone());
        assert!(editor.apply_fragment().applied);
        assert_eq!(editor.document.shapes.len(), 3);

        let (mut editor, ids) = editor_with(vec![square(0.0, 0.0, 10.0), square(20.0, 0.0, 10.0)]);
        editor.select_only([ids[1]]);
        let outward = editor.add_offset(2.0, true).unwrap();
        assert_eq!(editor.document.index_of(outward), Some(1));
        editor.select_only([ids[0]]);
        let inward = editor.add_offset(-2.0, false).unwrap();
        assert_eq!(editor.document.index_of(inward), Some(1));
        editor.select_only([ids[0]]);
        assert!(editor.add_offset(-20.0, false).is_none());
    }

    #[test]
    fn import_is_centered_grouped_and_scaled_only_when_asked() {
        let mut big = BezPath::new();
        big.move_to((0.0, 0.0));
        big.line_to((1000.0, 0.0));
        big.line_to((1000.0, 500.0));
        big.close_path();
        let small = crate::geom::path::rect_path(Rect::new(0.0, 0.0, 10.0, 10.0));
        let mut editor = Editor::default();
        let outcome = editor.add_imported_paths(&[big.clone(), small], "Import DXF", false);
        assert!(!outcome.fits_on_media && !outcome.scaled_down);
        assert!(
            editor
                .document
                .get(outcome.ids[0])
                .unwrap()
                .group_path
                .len()
                == 1
        );
        let center = editor.selection_rect().unwrap().center();
        let media = editor.document.media.rect().center();
        assert!((center - media).hypot() < 1e-6);

        let outcome = editor.add_imported_paths(&[big], "Import image", true);
        assert!(outcome.scaled_down && outcome.fits_on_media);
        assert!(
            editor
                .document
                .get(outcome.ids[0])
                .unwrap()
                .group_path
                .is_empty()
        );
    }

    #[test]
    fn nudges_merge_into_one_undo_step() {
        let (mut editor, ids) = editor_with(vec![square(0.0, 0.0, 10.0)]);
        editor.select_only([ids[0]]);
        for _ in 0..5 {
            editor.nudge(Vec2::new(NUDGE_MM, 0.0));
        }
        assert_eq!(editor.selection_rect().unwrap().x0, 5.0);
        editor.undo();
        assert_eq!(editor.selection_rect().unwrap().x0, 0.0);
        assert!(!editor.history.can_undo());
    }

    #[test]
    fn color_changes_set_defaults_and_selection() {
        let (mut editor, ids) = editor_with(vec![square(0.0, 0.0, 10.0)]);
        editor.set_fill_color(Rgba::rgb(0, 0, 255));
        assert_eq!(editor.defaults.fill_color, Rgba::rgb(0, 0, 255));
        assert_eq!(editor.document.shapes[0].fill_color, DEFAULT_FILL_COLOR);
        assert!(!editor.history.can_undo());
        editor.select_only([ids[0]]);
        editor.set_line_type(LineType::Score);
        assert_eq!(editor.document.shapes[0].line_type, LineType::Score);
        editor.undo();
        assert_eq!(editor.document.shapes[0].line_type, LineType::Cut);
    }

    #[test]
    fn hit_testing_outline_fill_and_rubber_band() {
        let mut filled = square(20.0, 0.0, 10.0);
        filled.fill_color = Rgba::rgb(0, 255, 0);
        let (editor, ids) = editor_with(vec![square(0.0, 0.0, 10.0), filled]);
        assert_eq!(editor.shape_at(Point::new(0.2, 5.0), 0.5), Some(ids[0]));
        assert_eq!(editor.shape_at(Point::new(5.0, 5.0), 0.5), None);
        assert_eq!(editor.shape_at(Point::new(25.0, 5.0), 0.5), Some(ids[1]));
        assert_eq!(
            editor.shapes_in_rect(Rect::new(-1.0, -1.0, 11.0, 11.0)),
            [ids[0]].into()
        );
        assert_eq!(
            editor.shapes_in_rect(Rect::new(2.0, 2.0, 8.0, 8.0)),
            Selection::new()
        );
        assert_eq!(
            editor.shapes_in_rect(Rect::new(5.0, 2.0, 22.0, 8.0)),
            [ids[0], ids[1]].into()
        );
    }

    #[test]
    fn text_edits_keep_their_transform_and_convert() {
        let mut editor = Editor::default();
        let style = TextStyle {
            family: "Sans".into(),
            height_mm: 10.0,
            bold: false,
            italic: false,
        };
        let id = editor.add_text(Point::new(50.0, 50.0), "Hi", style.clone());
        editor.flip(true);
        let flipped = editor.document.get(id).unwrap().text().unwrap().transform;
        assert!(editor.set_text(id, "Hello", style.clone()));
        assert!(!editor.set_text(id, "Hello", style));
        assert_eq!(
            editor.document.get(id).unwrap().text().unwrap().transform,
            flipped
        );
        assert_eq!(editor.convert_text_to_outlines(), 1);
        assert!(!editor.document.get(id).unwrap().is_text());
    }
}
