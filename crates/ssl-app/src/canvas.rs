//! The design canvas: pan/zoom, the media with its grid, the shapes, the
//! selection with its resize handles, rubber-band selection, every drawing
//! tool, the node tool, snapping guides and rulers.

use std::collections::BTreeSet;

use egui::{
    Color32, CursorIcon, FontId, Key, Modifiers, PointerButton, Pos2, Rect as ERect, Sense,
    Shape as EShape, Stroke, Ui,
};
use kurbo::{BezPath, Line, Point, Rect, Vec2};
use ssl_core::Shape;
use ssl_core::document::Selection;
use ssl_core::edit::Editor;
use ssl_core::geom::FillRule;
use ssl_core::geom::bezier::{BezierNode, build_path, preview_path};
use ssl_core::geom::node_editing::{EditablePath, Handle, NodeRef, SegmentRef};
use ssl_core::geom::shapes::{
    DEFAULT_INNER_RATIO, DEFAULT_POINTS, DEFAULT_SIDES, constrain_angle, line_path, polygon_path,
    square_rect, star_path,
};
use ssl_core::geom::smoothing::smooth_path;
use ssl_core::geom::snapping::{SnapSettings, Snapper, threshold_mm};
use ssl_core::geom::transforms;
use ssl_core::i18n::tr_noop;
use ssl_core::shape::{Geometry, ShapeId};

use crate::render::{self, ShapeCache, ViewTransform, color32};
use crate::rulers;

pub const ACCENT: Color32 = Color32::from_rgb(0x2a, 0x82, 0xda);
pub const BACKGROUND: Color32 = Color32::from_rgb(45, 45, 48);
const SHADOW: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 70);
const SHADOW_OFFSET_MM: f64 = 2.5;
const MEDIA_BORDER: Color32 = Color32::from_rgb(170, 170, 170);
/// (minor line, major line, label) on light and on dark material, so e.g.
/// black vinyl still has a visible grid.
const GRID_LIGHT: [Color32; 3] = [
    Color32::from_rgb(232, 232, 232),
    Color32::from_rgb(195, 195, 195),
    Color32::from_rgb(140, 140, 140),
];
const GRID_DARK: [Color32; 3] = [
    Color32::from_rgba_premultiplied(50, 50, 50, 50),
    Color32::from_rgba_premultiplied(100, 100, 100, 100),
    Color32::from_rgb(225, 225, 225),
];
/// The same, faint: the grid is there but doesn't compete with the design.
const GRID_LIGHT_SUBTLE: [Color32; 3] = [
    Color32::from_rgb(244, 244, 244),
    Color32::from_rgb(226, 226, 226),
    Color32::from_rgb(195, 195, 195),
];
const GRID_DARK_SUBTLE: [Color32; 3] = [
    Color32::from_rgba_premultiplied(22, 22, 22, 22),
    Color32::from_rgba_premultiplied(45, 45, 45, 45),
    Color32::from_rgb(130, 130, 130),
];
const CUT_BORDER_COLOR: Color32 = Color32::from_rgb(220, 40, 40);
const GRID_STEP_MM: f64 = 10.0;
const GRID_MAJOR_EVERY: i64 = 5;
const GUIDE_COLOR: Color32 = Color32::from_rgb(230, 40, 160);

const HANDLE_PX: f32 = 8.0;
const ANCHORS: [(f64, f64); 8] = [
    (0.0, 0.0),
    (0.5, 0.0),
    (1.0, 0.0),
    (0.0, 0.5),
    (1.0, 0.5),
    (0.0, 1.0),
    (0.5, 1.0),
    (1.0, 1.0),
];
/// Clicks this close (screen px) to an outline hit the shape.
const HIT_PX: f64 = 4.0;
/// Pen tool: how close (px) a click must land to the first node to close
/// the path, and how far a press must drag to make a smooth node.
const CLOSE_SNAP_PX: f32 = 8.0;
const DRAG_THRESHOLD_PX: f32 = 3.0;
/// Freehand strokes are refitted with curves within this many screen px.
const FREEHAND_TOLERANCE_PX: f64 = 1.5;
const NODE_HIT_PX: f32 = 7.0;
const NODE_MARKER_PX: f32 = 7.0;
const OUTLINE_SAMPLES: usize = 40;
const ZOOM_STEP: f64 = 1.15;
const MIN_PIXELS_PER_MM: f64 = 0.05;
const MAX_PIXELS_PER_MM: f64 = 400.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Node,
    Rect,
    Ellipse,
    Line,
    Polygon,
    Star,
    Freehand,
    Bezier,
    Text,
}

impl Tool {
    pub const ALL: [Tool; 10] = [
        Tool::Select,
        Tool::Node,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Line,
        Tool::Polygon,
        Tool::Star,
        Tool::Freehand,
        Tool::Bezier,
        Tool::Text,
    ];

    pub fn english_label(self) -> &'static str {
        match self {
            Tool::Select => tr_noop("Select"),
            Tool::Node => tr_noop("Nodes"),
            Tool::Rect => tr_noop("Rectangle"),
            Tool::Ellipse => tr_noop("Ellipse"),
            Tool::Line => tr_noop("Line"),
            Tool::Polygon => tr_noop("Polygon"),
            Tool::Star => tr_noop("Star"),
            Tool::Freehand => tr_noop("Freehand"),
            Tool::Bezier => tr_noop("Bézier"),
            Tool::Text => tr_noop("Text"),
        }
    }

    /// Gestures nothing on screen would otherwise reveal.
    pub fn english_hint(self) -> Option<&'static str> {
        Some(match self {
            Tool::Node => tr_noop(
                "Click a shape to edit its points. Drag points or handles (Alt: break a smooth point); double-click the outline to add a point, a point to toggle corner/smooth; Delete removes it.",
            ),
            Tool::Bezier => tr_noop(
                "Click: corner point. Drag: smooth point. Click the start point to close; double-click or Enter to finish; Backspace removes the last point; Esc discards.",
            ),
            Tool::Line => tr_noop("Drag to draw a line. Shift: 15° steps."),
            Tool::Rect => {
                tr_noop("Drag to draw a rectangle. Shift: square. Corner radius in the bar above.")
            }
            Tool::Ellipse => tr_noop("Drag to draw an ellipse. Shift: circle."),
            Tool::Text => tr_noop(
                "Click to place text, or click existing text to edit it. Text stays editable (double-click it) until converted to outlines.",
            ),
            Tool::Polygon => tr_noop(
                "Drag to draw a polygon filling the box. Shift: regular. Number of sides in the bar above.",
            ),
            Tool::Star => tr_noop(
                "Drag to draw a star filling the box. Shift: regular. Points and inner radius in the bar above.",
            ),
            Tool::Select | Tool::Freehand => return None,
        })
    }

    fn draws_box(self) -> bool {
        matches!(
            self,
            Tool::Rect | Tool::Ellipse | Tool::Polygon | Tool::Star
        )
    }
}

/// Options for new shapes (the shape-options bar edits these).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolOptions {
    pub corner_radius: f64,
    pub polygon_sides: u32,
    pub star_points: u32,
    pub star_inner_ratio: f64,
}

impl Default for ToolOptions {
    fn default() -> Self {
        ToolOptions {
            corner_radius: 0.0,
            polygon_sides: DEFAULT_SIDES,
            star_points: DEFAULT_POINTS,
            star_inner_ratio: DEFAULT_INNER_RATIO,
        }
    }
}

/// What the canvas needs the window to do.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasRequest {
    AddText(Point),
    EditText(ShapeId),
}

enum Gesture {
    None,
    Move {
        press: Point,
        originals: Vec<Shape>,
        moved: bool,
        clicked: ShapeId,
        was_selected: bool,
        extend: bool,
    },
    Resize {
        anchor: (f64, f64),
        start_rect: Rect,
        originals: Vec<Shape>,
    },
    RubberBand {
        start: Point,
        current: Point,
        base: Selection,
    },
    Draw {
        start: Point,
    },
    NodeDrag {
        kind: NodeHit,
        node: NodeRef,
        keep_smooth: bool,
        grab: Vec2,
    },
    /// Pen tool: dragging out the handle of the node just placed.
    BezierHandle {
        press: Pos2,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NodeHit {
    Anchor,
    Handle(Handle),
}

#[derive(Default)]
struct NodeTool {
    target: Option<ShapeId>,
    model: Option<EditablePath>,
    /// The shape's outline the model was made from (to notice undo).
    source: BezPath,
    selected: Option<NodeRef>,
}

pub struct Canvas {
    pub tool: Tool,
    pub options: ToolOptions,
    pub snap: SnapSettings,
    pub show_rulers: bool,
    pub mat: MatView,
    /// Scene point (mm) at the canvas area's top-left corner.
    scroll: Vec2,
    pixels_per_mm: f64,
    fit_pending: bool,
    cache: ShapeCache,
    gesture: Gesture,
    pan_last: Option<Pos2>,
    guides: Vec<Line>,
    /// Mouse position (mm), for the rulers' marker.
    cursor: Option<Point>,
    draft: Option<Shape>,
    freehand: Option<BezPath>,
    bezier_nodes: Vec<BezierNode>,
    bezier_cursor: Point,
    node: NodeTool,
    /// Set when the tool changed (the window shows its hint).
    pub tool_changed: bool,
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas {
            tool: Tool::Select,
            options: ToolOptions::default(),
            snap: SnapSettings::default(),
            show_rulers: true,
            mat: MatView::default(),
            scroll: Vec2::ZERO,
            pixels_per_mm: 2.0,
            fit_pending: true,
            cache: ShapeCache::default(),
            gesture: Gesture::None,
            pan_last: None,
            guides: Vec::new(),
            cursor: None,
            draft: None,
            freehand: None,
            bezier_nodes: Vec::new(),
            bezier_cursor: Point::ZERO,
            node: NodeTool::default(),
            tool_changed: false,
        }
    }
}

impl Canvas {
    /// Frame the whole media on the next paint.
    pub fn fit_media(&mut self) {
        self.fit_pending = true;
    }

    pub fn set_tool(&mut self, tool: Tool, editor: &mut Editor) {
        if self.tool == Tool::Bezier && tool != Tool::Bezier {
            // Switching away mid-drawing keeps what was drawn so far.
            self.commit_bezier(editor, false);
        }
        if self.tool == Tool::Node && tool != Tool::Node {
            self.node = NodeTool::default();
        }
        if self.tool != tool {
            self.tool_changed = true;
        }
        self.tool = tool;
        self.gesture = Gesture::None;
        self.draft = None;
        self.freehand = None;
    }

    /// Keys the active tool needs ahead of window-wide shortcuts (Backspace
    /// would otherwise delete the selected shapes, not the last pen node).
    pub fn tool_owns_key(&self, key: Key) -> bool {
        match self.tool {
            Tool::Bezier => {
                !self.bezier_nodes.is_empty()
                    && matches!(key, Key::Enter | Key::Escape | Key::Backspace | Key::Delete)
            }
            Tool::Node => match key {
                Key::Escape => self.node.target.is_some(),
                Key::Delete | Key::Backspace => self.node.selected.is_some(),
                _ => false,
            },
            _ => false,
        }
    }

    pub fn tool_key(&mut self, key: Key, editor: &mut Editor) {
        match self.tool {
            Tool::Bezier => match key {
                Key::Enter => self.finish_bezier(editor, false),
                Key::Escape => self.bezier_nodes.clear(),
                _ => {
                    self.bezier_nodes.pop();
                }
            },
            Tool::Node => {
                if key == Key::Escape {
                    self.node = NodeTool::default();
                    return;
                }
                let Some(selected) = self.node.selected else {
                    return;
                };
                self.node_before_edit(editor);
                if self
                    .node
                    .model
                    .as_mut()
                    .is_some_and(|m| m.delete_node(selected))
                {
                    self.node.selected = None;
                    self.node_apply(editor);
                    editor.record(tr_noop("Edit nodes"));
                }
            }
            _ => {}
        }
    }

    // -- the widget ---------------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut Ui, editor: &mut Editor) -> Vec<CanvasRequest> {
        let full = ui.available_rect_before_wrap();
        let area = if self.show_rulers {
            ERect::from_min_max(
                full.min + egui::vec2(rulers::THICKNESS, rulers::THICKNESS),
                full.max,
            )
        } else {
            full
        };
        let response = ui.allocate_rect(area, Sense::click_and_drag());
        if self.fit_pending && area.width() > 10.0 && area.height() > 10.0 {
            self.fit(area, editor);
            self.fit_pending = false;
        }
        self.clamp_scroll(area, editor);

        let mut requests = Vec::new();
        self.sync_node_target(editor);
        self.handle_input(ui, &response, area, editor, &mut requests);
        self.clamp_scroll(area, editor);

        let view = self.view(area);
        let painter = ui.painter_at(area);
        let mut shapes = Vec::new();
        shapes.push(EShape::rect_filled(area, 0.0, BACKGROUND));
        paint_media(&mut shapes, &painter, &editor.document.media, &self.mat, &view);
        self.cache
            .paint(&mut shapes, &editor.document.shapes, &view);
        self.cache.prune();
        if let Some(draft) = &self.draft {
            let mut cache = ShapeCache::default();
            cache.paint(&mut shapes, std::slice::from_ref(draft), &view);
        }
        if let Some(stroke) = &self.freehand {
            render::stroke_path(
                &mut shapes,
                stroke,
                &view,
                Stroke::new(render::LINE_WIDTH_PX, color32(editor.defaults.line_color)),
                None,
            );
        }
        self.paint_selection(&mut shapes, editor, &view);
        self.paint_overlays(&mut shapes, editor, &view);
        painter.extend(shapes);

        if self.show_rulers {
            rulers::paint(
                ui.painter(),
                full,
                area,
                &view,
                editor.document.media.rect(),
                self.cursor,
            );
        }
        requests
    }

    fn view(&self, area: ERect) -> ViewTransform {
        ViewTransform {
            origin: Pos2::new(
                area.min.x - (self.scroll.x * self.pixels_per_mm) as f32,
                area.min.y - (self.scroll.y * self.pixels_per_mm) as f32,
            ),
            pixels_per_mm: self.pixels_per_mm,
        }
    }

    fn fit(&mut self, area: ERect, editor: &Editor) {
        let media = editor.document.media.rect();
        let padding = media.width().max(media.height()) * 0.05;
        let framed = media.inflate(padding, padding);
        let ppm =
            (area.width() as f64 / framed.width()).min(area.height() as f64 / framed.height());
        self.pixels_per_mm = ppm.clamp(MIN_PIXELS_PER_MM, MAX_PIXELS_PER_MM);
        let visible = Vec2::new(area.width() as f64, area.height() as f64) / self.pixels_per_mm;
        self.scroll = media.center().to_vec2() - visible / 2.0;
    }

    /// Generous room around the media, but never so far it gets lost.
    fn clamp_scroll(&mut self, area: ERect, editor: &Editor) {
        let media = editor.document.media.rect();
        let margin = media.width().max(media.height());
        let half = Vec2::new(area.width() as f64, area.height() as f64) / self.pixels_per_mm / 2.0;
        let center = self.scroll + half;
        let clamped = Vec2::new(
            center.x.clamp(media.x0 - margin, media.x1 + margin),
            center.y.clamp(media.y0 - margin, media.y1 + margin),
        );
        self.scroll = clamped - half;
    }

    fn zoom_about(&mut self, factor: f64, screen: Pos2, area: ERect) {
        let view = self.view(area);
        let anchor = view.to_scene(screen);
        self.pixels_per_mm =
            (self.pixels_per_mm * factor).clamp(MIN_PIXELS_PER_MM, MAX_PIXELS_PER_MM);
        let offset = Vec2::new(
            (screen.x - area.min.x) as f64,
            (screen.y - area.min.y) as f64,
        ) / self.pixels_per_mm;
        self.scroll = anchor.to_vec2() - offset;
    }

    // -- input ------------------------------------------------------------------------------

    fn handle_input(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        area: ERect,
        editor: &mut Editor,
        requests: &mut Vec<CanvasRequest>,
    ) {
        let (
            pointer,
            pressed,
            released,
            double,
            middle_pressed,
            middle_released,
            modifiers,
            zoom,
            scroll,
        ) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.button_pressed(PointerButton::Primary),
                i.pointer.button_released(PointerButton::Primary),
                i.pointer.button_double_clicked(PointerButton::Primary),
                i.pointer.button_pressed(PointerButton::Middle),
                i.pointer.button_released(PointerButton::Middle),
                i.modifiers,
                i.zoom_delta(),
                i.smooth_scroll_delta(),
            )
        });
        let hovered = response.hovered() || response.contains_pointer();
        let view = self.view(area);
        self.cursor = pointer
            .filter(|p| area.contains(*p))
            .map(|p| view.to_scene(p));

        // Pan with the middle button, zoom with Ctrl+wheel, scroll with the wheel.
        if middle_pressed && hovered {
            self.pan_last = pointer;
        }
        if let (Some(last), Some(now)) = (self.pan_last, pointer) {
            let delta = now - last;
            self.scroll -= Vec2::new(delta.x as f64, delta.y as f64) / self.pixels_per_mm;
            self.pan_last = Some(now);
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if middle_released {
            self.pan_last = None;
        }
        if hovered {
            if zoom != 1.0 {
                if let Some(p) = pointer {
                    let factor = if zoom > 1.0 {
                        ZOOM_STEP.max(zoom as f64).min(2.0)
                    } else {
                        (1.0 / ZOOM_STEP).min(zoom as f64).max(0.5)
                    };
                    self.zoom_about(factor, p, area);
                }
            } else if scroll != egui::Vec2::ZERO {
                self.scroll -= Vec2::new(scroll.x as f64, scroll.y as f64) / self.pixels_per_mm;
            }
        }
        let view = self.view(area);
        let Some(pointer) = pointer else { return };
        let scene = view.to_scene(pointer);

        if pressed && hovered && self.pan_last.is_none() {
            self.press(pointer, scene, modifiers, &view, editor, requests);
        } else if !matches!(self.gesture, Gesture::None) || self.tool == Tool::Bezier {
            self.drag(pointer, scene, modifiers, &view, editor);
        }
        if released {
            self.release(editor, &view);
        }
        if double && hovered {
            self.double_click(pointer, scene, &view, editor, requests);
        }
        if hovered && matches!(self.gesture, Gesture::None) && self.pan_last.is_none() {
            ui.ctx()
                .set_cursor_icon(self.hover_cursor(pointer, &view, editor));
        }
    }

    fn hover_cursor(&self, pointer: Pos2, view: &ViewTransform, editor: &Editor) -> CursorIcon {
        match self.tool {
            Tool::Select => match self.handle_at(pointer, view, editor) {
                Some((fx, fy)) => match (fx, fy) {
                    (0.5, _) => CursorIcon::ResizeVertical,
                    (_, 0.5) => CursorIcon::ResizeHorizontal,
                    _ if fx == fy => CursorIcon::ResizeNwSe,
                    _ => CursorIcon::ResizeNeSw,
                },
                None => CursorIcon::Default,
            },
            Tool::Node => CursorIcon::Default,
            Tool::Text => CursorIcon::Text,
            _ => CursorIcon::Crosshair,
        }
    }

    fn snap_point(
        &mut self,
        editor: &Editor,
        point: Point,
        modifiers: Modifiers,
        exclude: &Selection,
        axes: (bool, bool),
    ) -> Point {
        if modifiers.alt || !self.snap.enabled() {
            self.guides.clear();
            return point;
        }
        let snapper = Snapper {
            document: &editor.document,
            settings: self.snap,
            exclude,
        };
        let (snapped, result) =
            snapper.snap_point_axes(point, threshold_mm(self.pixels_per_mm), axes.0, axes.1);
        self.guides = result.guides;
        snapped
    }

    fn hit_tolerance(&self) -> f64 {
        HIT_PX / self.pixels_per_mm
    }

    fn press(
        &mut self,
        pointer: Pos2,
        scene: Point,
        modifiers: Modifiers,
        view: &ViewTransform,
        editor: &mut Editor,
        requests: &mut Vec<CanvasRequest>,
    ) {
        let none = Selection::new();
        match self.tool {
            Tool::Select => self.select_press(pointer, scene, modifiers, view, editor),
            Tool::Bezier => {
                let nodes = &self.bezier_nodes;
                if nodes.len() >= 2
                    && manhattan(pointer, view.to_screen(nodes[0].anchor)) <= CLOSE_SNAP_PX
                {
                    self.finish_bezier(editor, true);
                    return;
                }
                // A double-click's second press lands on the node it placed.
                if nodes.last().is_some_and(|n| {
                    manhattan(pointer, view.to_screen(n.anchor)) <= DRAG_THRESHOLD_PX
                }) {
                    return;
                }
                let anchor = self.snap_point(editor, scene, modifiers, &none, (true, true));
                self.bezier_nodes.push(BezierNode::corner(anchor));
                self.bezier_cursor = anchor;
                self.gesture = Gesture::BezierHandle { press: pointer };
            }
            Tool::Node => self.node_press(pointer, scene, modifiers, view, editor),
            Tool::Text => {
                let point = self.snap_point(editor, scene, modifiers, &none, (true, true));
                self.guides.clear();
                let existing = editor
                    .document
                    .shapes
                    .iter()
                    .rev()
                    .find(|s| {
                        s.is_text() && ssl_core::edit::hit_test(s, scene, self.hit_tolerance())
                    })
                    .map(|s| s.id);
                self.set_tool(Tool::Select, editor);
                requests.push(match existing {
                    Some(id) => CanvasRequest::EditText(id),
                    None => CanvasRequest::AddText(point),
                });
            }
            Tool::Freehand => {
                let mut stroke = BezPath::new();
                stroke.move_to(scene);
                self.freehand = Some(stroke);
                self.gesture = Gesture::Draw { start: scene };
            }
            _ => {
                let start = self.snap_point(editor, scene, modifiers, &none, (true, true));
                self.gesture = Gesture::Draw { start };
                self.draft = None;
            }
        }
    }

    fn select_press(
        &mut self,
        pointer: Pos2,
        scene: Point,
        modifiers: Modifiers,
        view: &ViewTransform,
        editor: &mut Editor,
    ) {
        let extend = modifiers.shift || modifiers.command;
        if !extend
            && let (Some(anchor), Some(start_rect)) = (
                self.handle_at(pointer, view, editor),
                editor.selection_rect(),
            )
        {
            self.gesture = Gesture::Resize {
                anchor,
                start_rect,
                originals: editor.selected_shapes().cloned().collect(),
            };
            return;
        }
        match editor.shape_at(scene, self.hit_tolerance()) {
            Some(id) => {
                let was_selected = editor.selection.contains(&id);
                if !was_selected {
                    let mut wanted = if extend {
                        editor.selection.clone()
                    } else {
                        Selection::new()
                    };
                    wanted.insert(id);
                    editor.select(wanted);
                }
                self.gesture = Gesture::Move {
                    press: scene,
                    originals: editor.selected_shapes().cloned().collect(),
                    moved: false,
                    clicked: id,
                    was_selected,
                    extend,
                };
            }
            None => {
                let base = if extend {
                    editor.selection.clone()
                } else {
                    Selection::new()
                };
                if !extend {
                    editor.clear_selection();
                }
                self.gesture = Gesture::RubberBand {
                    start: scene,
                    current: scene,
                    base,
                };
            }
        }
    }

    fn drag(
        &mut self,
        pointer: Pos2,
        scene: Point,
        modifiers: Modifiers,
        view: &ViewTransform,
        editor: &mut Editor,
    ) {
        let gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        self.gesture = match gesture {
            Gesture::None => {
                if self.tool == Tool::Bezier && !self.bezier_nodes.is_empty() {
                    // Where the next node would land.
                    self.bezier_cursor =
                        self.snap_point(editor, scene, modifiers, &Selection::new(), (true, true));
                }
                Gesture::None
            }
            Gesture::Move {
                press,
                originals,
                moved,
                clicked,
                was_selected,
                extend,
            } => {
                let delta = scene - press;
                let moved = moved || delta.hypot() * self.pixels_per_mm >= 1.0;
                if moved {
                    restore(editor, &originals);
                    let ids: Vec<ShapeId> = originals.iter().map(|s| s.id).collect();
                    transforms::move_shapes(&mut editor.document, &ids, delta);
                    self.snap_selection(editor, modifiers);
                }
                Gesture::Move {
                    press,
                    originals,
                    moved,
                    clicked,
                    was_selected,
                    extend,
                }
            }
            Gesture::Resize {
                anchor,
                start_rect,
                originals,
            } => {
                self.resize(editor, anchor, start_rect, &originals, scene, modifiers);
                Gesture::Resize {
                    anchor,
                    start_rect,
                    originals,
                }
            }
            Gesture::RubberBand { start, base, .. } => {
                let band = Rect::from_points(start, scene);
                let mut wanted = base.clone();
                if band.width() * self.pixels_per_mm >= 2.0
                    || band.height() * self.pixels_per_mm >= 2.0
                {
                    wanted.extend(editor.shapes_in_rect(band));
                }
                if wanted != editor.selection {
                    editor.select(wanted);
                }
                Gesture::RubberBand {
                    start,
                    current: scene,
                    base,
                }
            }
            Gesture::Draw { start } => {
                self.update_draft(editor, start, scene, modifiers);
                Gesture::Draw { start }
            }
            Gesture::NodeDrag {
                kind,
                node,
                keep_smooth,
                grab,
            } => {
                self.node_drag(editor, kind, node, keep_smooth, grab, scene, modifiers);
                Gesture::NodeDrag {
                    kind,
                    node,
                    keep_smooth,
                    grab,
                }
            }
            Gesture::BezierHandle { press } => {
                self.bezier_cursor = scene;
                if manhattan(pointer, press) >= DRAG_THRESHOLD_PX
                    && let Some(last) = self.bezier_nodes.last_mut()
                {
                    last.make_smooth(scene);
                }
                let _ = view;
                Gesture::BezierHandle { press }
            }
        };
    }

    fn release(&mut self, editor: &mut Editor, view: &ViewTransform) {
        let gesture = std::mem::replace(&mut self.gesture, Gesture::None);
        self.guides.clear();
        match gesture {
            Gesture::None | Gesture::RubberBand { .. } | Gesture::BezierHandle { .. } => {}
            Gesture::Move {
                moved,
                clicked,
                was_selected,
                extend,
                ..
            } => {
                if moved {
                    editor.record(tr_noop("Move/resize"));
                } else if was_selected && extend {
                    let mut wanted = editor.selection.clone();
                    wanted.remove(&clicked);
                    editor.select(wanted);
                } else if was_selected {
                    editor.select(BTreeSet::from([clicked]));
                }
            }
            Gesture::Resize { .. } => {
                editor.record(tr_noop("Move/resize"));
            }
            Gesture::Draw { .. } => self.finish_draw(editor, view),
            Gesture::NodeDrag { .. } => {
                editor.record(tr_noop("Edit nodes"));
            }
        }
    }

    fn double_click(
        &mut self,
        pointer: Pos2,
        scene: Point,
        view: &ViewTransform,
        editor: &mut Editor,
        requests: &mut Vec<CanvasRequest>,
    ) {
        match self.tool {
            Tool::Bezier => self.finish_bezier(editor, false),
            Tool::Node => self.node_double_click(pointer, view, editor),
            Tool::Select => {
                let text = editor
                    .document
                    .shapes
                    .iter()
                    .rev()
                    .find(|s| {
                        s.is_text() && ssl_core::edit::hit_test(s, scene, self.hit_tolerance())
                    })
                    .map(|s| s.id);
                if let Some(id) = text {
                    requests.push(CanvasRequest::EditText(id));
                }
            }
            _ => {}
        }
    }

    // -- select tool ------------------------------------------------------------------------

    fn handle_at(
        &self,
        pointer: Pos2,
        view: &ViewTransform,
        editor: &Editor,
    ) -> Option<(f64, f64)> {
        let rect = editor.selection_rect()?;
        ANCHORS.into_iter().find(|(fx, fy)| {
            let p = view.to_screen(Point::new(
                rect.x0 + fx * rect.width(),
                rect.y0 + fy * rect.height(),
            ));
            (p.x - pointer.x).abs() <= HANDLE_PX / 2.0 + 1.0
                && (p.y - pointer.y).abs() <= HANDLE_PX / 2.0 + 1.0
        })
    }

    /// After a drag moved the selection, nudge it so its edges/center line
    /// up with something nearby.
    fn snap_selection(&mut self, editor: &mut Editor, modifiers: Modifiers) {
        if modifiers.alt || !self.snap.enabled() {
            self.guides.clear();
            return;
        }
        let Some(rect) = editor.selection_rect() else {
            return;
        };
        let result = Snapper {
            document: &editor.document,
            settings: self.snap,
            exclude: &editor.selection,
        }
        .snap_rect(rect, threshold_mm(self.pixels_per_mm));
        if result.dx != 0.0 || result.dy != 0.0 {
            let ids = editor.selected_ids();
            transforms::move_shapes(&mut editor.document, &ids, Vec2::new(result.dx, result.dy));
        }
        self.guides = result.guides;
    }

    fn resize(
        &mut self,
        editor: &mut Editor,
        (fx, fy): (f64, f64),
        start_rect: Rect,
        originals: &[Shape],
        scene: Point,
        modifiers: Modifiers,
    ) {
        // Only the axes this handle moves, and never onto the shapes resized.
        let pos = self.snap_point(
            editor,
            scene,
            modifiers,
            &editor.selection.clone(),
            (fx != 0.5, fy != 0.5),
        );
        let (mut x0, mut y0, mut x1, mut y1) =
            (start_rect.x0, start_rect.y0, start_rect.x1, start_rect.y1);
        if fx == 0.0 {
            x0 = pos.x;
        } else if fx == 1.0 {
            x1 = pos.x;
        }
        if fy == 0.0 {
            y0 = pos.y;
        } else if fy == 1.0 {
            y1 = pos.y;
        }
        let mut rect = Rect::new(x0, y0, x1, y1).abs();
        if fx != 0.5 && fy != 0.5 && modifiers.shift {
            rect = lock_aspect_ratio(rect, start_rect, fx, fy);
        }
        if rect.width() < 2.0 || rect.height() < 2.0 {
            return;
        }
        restore(editor, originals);
        let ids: Vec<ShapeId> = originals.iter().map(|s| s.id).collect();
        transforms::set_group_rect(&mut editor.document, &ids, rect);
    }

    // -- drawing tools ------------------------------------------------------------------

    fn update_draft(&mut self, editor: &Editor, start: Point, scene: Point, modifiers: Modifiers) {
        if self.tool == Tool::Freehand {
            if let Some(stroke) = &mut self.freehand {
                stroke.line_to(scene);
            }
            return;
        }
        let none = Selection::new();
        let geometry = if self.tool.draws_box() {
            let pos = self.snap_point(editor, scene, modifiers, &none, (true, true));
            let rect = if modifiers.shift {
                square_rect(start, pos)
            } else {
                Rect::from_points(start, pos)
            };
            match self.tool {
                Tool::Rect => Geometry::Rect {
                    rect,
                    corner_radius: self.options.corner_radius,
                },
                Tool::Ellipse => Geometry::Ellipse { rect },
                Tool::Polygon => Geometry::Path {
                    path: polygon_path(rect, self.options.polygon_sides),
                    fill_rule: FillRule::EvenOdd,
                },
                _ => Geometry::Path {
                    path: star_path(
                        rect,
                        self.options.star_points,
                        self.options.star_inner_ratio,
                    ),
                    fill_rule: FillRule::EvenOdd,
                },
            }
        } else {
            // Line. Shift: angle steps rather than snap targets (they'd fight).
            let end = if modifiers.shift {
                self.guides.clear();
                constrain_angle(start, scene, 15.0)
            } else {
                self.snap_point(editor, scene, modifiers, &none, (true, true))
            };
            Geometry::Path {
                path: line_path(start, end),
                fill_rule: FillRule::EvenOdd,
            }
        };
        match &mut self.draft {
            Some(draft) => draft.geometry = geometry,
            None => self.draft = Some(editor.styled(geometry)),
        }
    }

    fn finish_draw(&mut self, editor: &mut Editor, view: &ViewTransform) {
        let mut shape = self.draft.take();
        if let Some(stroke) = self.freehand.take() {
            // The raw stroke (a point per mouse move) refitted with curves.
            let points = stroke.elements().len();
            let length: f64 = stroke
                .segments()
                .map(|s| kurbo::ParamCurveArclen::arclen(&s, 0.01))
                .sum();
            if points >= 2 && length > 0.0 {
                let tolerance = FREEHAND_TOLERANCE_PX / view.pixels_per_mm;
                shape = Some(editor.styled(Geometry::Path {
                    path: smooth_path(&stroke, tolerance),
                    fill_rule: FillRule::EvenOdd,
                }));
            }
        }
        if let Some(shape) = shape.filter(|s| !is_degenerate(s)) {
            editor.add_shape(shape, tr_noop("Add shape"));
        }
        self.set_tool(Tool::Select, editor);
    }

    fn finish_bezier(&mut self, editor: &mut Editor, closed: bool) {
        self.commit_bezier(editor, closed);
        self.set_tool(Tool::Select, editor);
    }

    fn commit_bezier(&mut self, editor: &mut Editor, closed: bool) {
        let nodes = std::mem::take(&mut self.bezier_nodes);
        if nodes.len() >= 2 {
            let shape = editor.styled(Geometry::Path {
                path: build_path(&nodes, closed),
                fill_rule: FillRule::EvenOdd,
            });
            editor.add_shape(shape, tr_noop("Draw path"));
        }
    }

    // -- node tool ----------------------------------------------------------------------

    fn node_target<'a>(&self, editor: &'a Editor) -> Option<&'a Shape> {
        self.node.target.and_then(|id| editor.document.get(id))
    }

    fn set_node_target(&mut self, editor: &mut Editor, target: Option<ShapeId>) {
        self.node = NodeTool::default();
        if let Some(shape) = target.and_then(|id| editor.document.get(id)) {
            let source = shape.local_path();
            self.node = NodeTool {
                target,
                model: Some(EditablePath::from_path(&source, shape.fill_rule())),
                source,
                selected: None,
            };
        }
        // Resize handles would just get in the way here.
        editor.clear_selection();
    }

    /// Undo/redo may have changed or removed the shape being edited.
    fn sync_node_target(&mut self, editor: &Editor) {
        if matches!(self.gesture, Gesture::NodeDrag { .. }) {
            return;
        }
        let Some(id) = self.node.target else { return };
        match editor.document.get(id) {
            None => self.node = NodeTool::default(),
            Some(shape) => {
                let path = shape.local_path();
                if path != self.node.source {
                    let model = EditablePath::from_path(&path, shape.fill_rule());
                    if self.node.selected.is_some_and(|r| {
                        r.0 >= model.subpaths.len() || r.1 >= model.subpaths[r.0].nodes.len()
                    }) {
                        self.node.selected = None;
                    }
                    self.node.model = Some(model);
                    self.node.source = path;
                }
            }
        }
    }

    fn node_to_screen(&self, editor: &Editor, view: &ViewTransform, local: Point) -> Pos2 {
        let offset = self.node_target(editor).map_or(Vec2::ZERO, |s| s.pos);
        view.to_screen(local + offset)
    }

    fn node_hit(
        &self,
        pointer: Pos2,
        view: &ViewTransform,
        editor: &Editor,
    ) -> Option<(NodeHit, NodeRef)> {
        let model = self.node.model.as_ref()?;
        let mut candidates = Vec::new();
        if let Some(selected) = self.node.selected {
            let node = model.node(selected);
            if let Some(h) = node.handle_in {
                candidates.push((NodeHit::Handle(Handle::In), selected, h));
            }
            if let Some(h) = node.handle_out {
                candidates.push((NodeHit::Handle(Handle::Out), selected, h));
            }
        }
        candidates.extend(
            model
                .refs()
                .into_iter()
                .map(|r| (NodeHit::Anchor, r, model.node(r).anchor)),
        );
        let mut best = None;
        let mut best_distance = NODE_HIT_PX;
        for (kind, r, point) in candidates {
            let distance = pointer.distance(self.node_to_screen(editor, view, point));
            if distance <= best_distance {
                best = Some((kind, r));
                best_distance = distance;
            }
        }
        best
    }

    fn node_outline_hit(
        &self,
        pointer: Pos2,
        view: &ViewTransform,
        editor: &Editor,
    ) -> Option<(SegmentRef, f64)> {
        let model = self.node.model.as_ref()?;
        let mut best = None;
        let mut best_distance = NODE_HIT_PX;
        for segment in model.segments() {
            for k in 1..OUTLINE_SAMPLES {
                let t = k as f64 / OUTLINE_SAMPLES as f64;
                let distance = pointer.distance(self.node_to_screen(
                    editor,
                    view,
                    model.segment_point(segment, t),
                ));
                if distance < best_distance {
                    best = Some((segment, t));
                    best_distance = distance;
                }
            }
        }
        best
    }

    fn node_press(
        &mut self,
        pointer: Pos2,
        scene: Point,
        modifiers: Modifiers,
        view: &ViewTransform,
        editor: &mut Editor,
    ) {
        if let Some((kind, r)) = self.node_hit(pointer, view, editor) {
            let model = self.node.model.as_ref().unwrap();
            self.node.selected = Some(r);
            let keep_smooth = kind != NodeHit::Anchor && model.is_smooth(r) && !modifiers.alt;
            let local = scene - self.node_target(editor).map_or(Vec2::ZERO, |s| s.pos);
            // An anchor moves with the mouse without jumping onto it.
            let grab = if kind == NodeHit::Anchor {
                model.node(r).anchor - local
            } else {
                Vec2::ZERO
            };
            self.gesture = Gesture::NodeDrag {
                kind,
                node: r,
                keep_smooth,
                grab,
            };
            return;
        }
        let shape = editor.shape_at(scene, self.hit_tolerance());
        if shape != self.node.target {
            self.set_node_target(editor, shape);
        } else {
            self.node.selected = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn node_drag(
        &mut self,
        editor: &mut Editor,
        kind: NodeHit,
        r: NodeRef,
        keep_smooth: bool,
        grab: Vec2,
        scene: Point,
        modifiers: Modifiers,
    ) {
        let Some(offset) = self.node_target(editor).map(|s| s.pos) else {
            return;
        };
        let local = scene - offset;
        match kind {
            NodeHit::Anchor => {
                // The unsnapped spot the anchor would sit at is what snaps.
                let exclude: Selection = self.node.target.into_iter().collect();
                let wanted = local + grab;
                let snapped =
                    self.snap_point(editor, wanted + offset, modifiers, &exclude, (true, true))
                        - offset;
                let anchor = self.node.model.as_ref().unwrap().node(r).anchor;
                if snapped == anchor {
                    return;
                }
                self.node_before_edit(editor);
                self.node
                    .model
                    .as_mut()
                    .unwrap()
                    .move_anchor(r, snapped - anchor);
            }
            NodeHit::Handle(which) => {
                self.node_before_edit(editor);
                self.node
                    .model
                    .as_mut()
                    .unwrap()
                    .move_handle(r, which, local, keep_smooth);
            }
        }
        self.node_apply(editor);
    }

    fn node_double_click(&mut self, pointer: Pos2, view: &ViewTransform, editor: &mut Editor) {
        if self.node.target.is_none() {
            return;
        }
        if let Some((NodeHit::Anchor, r)) = self.node_hit(pointer, view, editor) {
            self.node_before_edit(editor);
            self.node.model.as_mut().unwrap().toggle_smooth(r);
            self.node.selected = Some(r);
        } else {
            let Some((segment, t)) = self.node_outline_hit(pointer, view, editor) else {
                return;
            };
            self.node_before_edit(editor);
            self.node.selected = Some(self.node.model.as_mut().unwrap().insert_node(segment, t));
        }
        self.node_apply(editor);
        editor.record(tr_noop("Edit nodes"));
    }

    /// A rect, ellipse or text becomes a plain path on its first actual
    /// edit (an edited outline no longer matches its text).
    fn node_before_edit(&mut self, editor: &mut Editor) {
        let Some(id) = self.node.target else { return };
        let Some(shape) = editor.document.get(id) else {
            return;
        };
        if !matches!(shape.geometry, Geometry::Path { .. }) {
            let plain = shape.clone().into_plain_path();
            editor.document.replace(id, plain);
        }
    }

    fn node_apply(&mut self, editor: &mut Editor) {
        let (Some(id), Some(model)) = (self.node.target, &self.node.model) else {
            return;
        };
        if let Some(shape) = editor.document.get_mut(id) {
            shape.set_local_path(model.to_path());
            self.node.source = shape.local_path();
        }
    }

    // -- painting overlays --------------------------------------------------------------

    fn paint_selection(&self, out: &mut Vec<EShape>, editor: &Editor, view: &ViewTransform) {
        let frame = Stroke::new(1.0, ACCENT.gamma_multiply(0.8));
        for shape in editor.selected_shapes() {
            render::dashed_rect(
                out,
                view.rect_to_screen(shape.scene_bounds()).expand(1.5),
                frame,
                3.0,
            );
        }
        if self.tool != Tool::Select {
            return;
        }
        if let Some(rect) = editor.selection_rect() {
            for (fx, fy) in ANCHORS {
                let center = view.to_screen(Point::new(
                    rect.x0 + fx * rect.width(),
                    rect.y0 + fy * rect.height(),
                ));
                let square = ERect::from_center_size(center, egui::vec2(HANDLE_PX, HANDLE_PX));
                out.push(EShape::rect_filled(square, 0.0, ACCENT));
                out.push(EShape::rect_stroke(
                    square,
                    0.0,
                    Stroke::new(1.0, Color32::WHITE),
                    egui::StrokeKind::Inside,
                ));
            }
        }
    }

    fn paint_overlays(&self, out: &mut Vec<EShape>, editor: &Editor, view: &ViewTransform) {
        if let Gesture::RubberBand { start, current, .. } = &self.gesture {
            let band = view.rect_to_screen(Rect::from_points(*start, *current));
            out.push(EShape::rect_filled(band, 0.0, ACCENT.gamma_multiply(0.15)));
            out.push(EShape::rect_stroke(
                band,
                0.0,
                Stroke::new(1.0, ACCENT),
                egui::StrokeKind::Inside,
            ));
        }
        for guide in &self.guides {
            let points = [view.to_screen(guide.p0), view.to_screen(guide.p1)];
            out.extend(EShape::dashed_line(
                &points,
                Stroke::new(1.0, GUIDE_COLOR),
                4.0,
                3.0,
            ));
        }
        self.paint_bezier(out, view);
        self.paint_nodes(out, editor, view);
    }

    fn paint_bezier(&self, out: &mut Vec<EShape>, view: &ViewTransform) {
        let nodes = &self.bezier_nodes;
        let Some(last) = nodes.last() else { return };
        let dragging = matches!(self.gesture, Gesture::BezierHandle { .. });
        // While dragging out a handle the node isn't placed yet: no
        // rubber-band segment to the cursor, just the curve so far.
        let curve = if dragging {
            build_path(nodes, false)
        } else {
            preview_path(nodes, self.bezier_cursor)
        };
        render::stroke_path(out, &curve, view, Stroke::new(1.5, ACCENT), None);
        for handle in [last.handle_in, last.handle_out].into_iter().flatten() {
            let points = [view.to_screen(last.anchor), view.to_screen(handle)];
            out.extend(EShape::dashed_line(
                &points,
                Stroke::new(1.0, ACCENT),
                3.0,
                3.0,
            ));
        }
        let start = view.to_screen(nodes[0].anchor);
        out.push(EShape::circle_filled(start, 5.0, Color32::WHITE));
        out.push(EShape::circle_stroke(start, 5.0, Stroke::new(1.5, ACCENT)));
    }

    fn paint_nodes(&self, out: &mut Vec<EShape>, editor: &Editor, view: &ViewTransform) {
        let (Some(shape), Some(model)) = (self.node_target(editor), &self.node.model) else {
            return;
        };
        let path = ssl_core::geom::path::translated(&model.to_path(), shape.pos);
        render::stroke_path(out, &path, view, Stroke::new(1.5, ACCENT), None);
        let to_screen = |p: Point| view.to_screen(p + shape.pos);
        if let Some(selected) = self.node.selected {
            let node = model.node(selected);
            for handle in [node.handle_in, node.handle_out].into_iter().flatten() {
                let points = [to_screen(node.anchor), to_screen(handle)];
                out.extend(EShape::dashed_line(
                    &points,
                    Stroke::new(1.0, ACCENT),
                    3.0,
                    3.0,
                ));
                out.push(EShape::circle_filled(
                    to_screen(handle),
                    NODE_MARKER_PX / 2.0,
                    ACCENT,
                ));
            }
        }
        for r in model.refs() {
            let square = ERect::from_center_size(
                to_screen(model.node(r).anchor),
                egui::vec2(NODE_MARKER_PX, NODE_MARKER_PX),
            );
            let fill = if Some(r) == self.node.selected {
                ACCENT
            } else {
                Color32::WHITE
            };
            out.push(EShape::rect_filled(square, 0.0, fill));
            out.push(EShape::rect_stroke(
                square,
                0.0,
                Stroke::new(1.0, ACCENT),
                egui::StrokeKind::Inside,
            ));
        }
    }
}

fn manhattan(a: Pos2, b: Pos2) -> f32 {
    (a.x - b.x).abs() + (a.y - b.y).abs()
}

/// Put the shapes back as they were when a drag started (each drag step is
/// applied to the starting state, so nothing accumulates).
fn restore(editor: &mut Editor, originals: &[Shape]) {
    for original in originals {
        editor.document.replace(original.id, original.clone());
    }
}

/// `rect` rescaled proportionally to `start`, keeping the corner opposite
/// the dragged one fixed.
fn lock_aspect_ratio(rect: Rect, start: Rect, fx: f64, fy: f64) -> Rect {
    if start.width() <= 0.0 || start.height() <= 0.0 {
        return rect;
    }
    let scale = (rect.width() / start.width())
        .max(rect.height() / start.height())
        .max(0.01);
    let (w, h) = (start.width() * scale, start.height() * scale);
    let fixed_x = if fx == 1.0 { start.x0 } else { start.x1 };
    let fixed_y = if fy == 1.0 { start.y0 } else { start.y1 };
    let (x0, x1) = if fx == 1.0 {
        (fixed_x, fixed_x + w)
    } else {
        (fixed_x - w, fixed_x)
    };
    let (y0, y1) = if fy == 1.0 {
        (fixed_y, fixed_y + h)
    } else {
        (fixed_y - h, fixed_y)
    };
    Rect::new(x0, y0, x1, y1)
}

/// A click without a drag leaves nothing worth keeping. Open paths (lines,
/// strokes) only need some length; closed shapes need an area.
fn is_degenerate(shape: &Shape) -> bool {
    let rect = shape.scene_bounds();
    let open = matches!(&shape.geometry, Geometry::Path { path, .. } if ssl_core::geom::boolean::has_open_subpath(path));
    if open {
        rect.width() < 1e-6 && rect.height() < 1e-6
    } else {
        rect.width() < 1e-6 || rect.height() < 1e-6
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridStyle {
    Off,
    Subtle,
    Normal,
}

impl GridStyle {
    fn key(self) -> &'static str {
        match self {
            GridStyle::Off => "off",
            GridStyle::Subtle => "subtle",
            GridStyle::Normal => "normal",
        }
    }
}

/// How the media is drawn: grid, its labels, the cut border. Kept in the
/// settings, not in the project.
#[derive(Clone, Debug, PartialEq)]
pub struct MatView {
    pub grid: GridStyle,
    pub labels: bool,
    pub cut_border: bool,
    /// The cut border's distance from the media's edges.
    pub cut_margin_mm: f64,
}

pub const CUT_MARGIN_RANGE_MM: std::ops::RangeInclusive<f64> = 0.0..=30.0;

impl Default for MatView {
    fn default() -> Self {
        MatView {
            grid: GridStyle::Normal,
            labels: true,
            cut_border: true,
            cut_margin_mm: 5.0,
        }
    }
}

impl MatView {
    pub fn load(settings: &ssl_core::user_data::Settings) -> Self {
        let mut view = MatView::default();
        if let Some(value) = settings.get("mat_grid").and_then(|v| v.as_str().map(String::from)) {
            for style in [GridStyle::Off, GridStyle::Subtle, GridStyle::Normal] {
                if style.key() == value {
                    view.grid = style;
                }
            }
        }
        if let Some(value) = settings.get("mat_labels").and_then(|v| v.as_bool()) {
            view.labels = value;
        }
        if let Some(value) = settings.get("cut_border").and_then(|v| v.as_bool()) {
            view.cut_border = value;
        }
        if let Some(value) = settings.get("cut_margin_mm").and_then(|v| v.as_f64()) {
            view.cut_margin_mm = value.clamp(*CUT_MARGIN_RANGE_MM.start(), *CUT_MARGIN_RANGE_MM.end());
        }
        view
    }

    pub fn save(&self, settings: &ssl_core::user_data::Settings) {
        // A view preference isn't worth bothering the user about.
        let _ = settings.set("mat_grid", serde_json::json!(self.grid.key()));
        let _ = settings.set("mat_labels", serde_json::json!(self.labels));
        let _ = settings.set("cut_border", serde_json::json!(self.cut_border));
        let _ = settings.set("cut_margin_mm", serde_json::json!(self.cut_margin_mm));
    }
}

/// The media: shadow, material color, centimetre grid with labels, title,
/// cut border.
pub fn paint_media(
    out: &mut Vec<EShape>,
    painter: &egui::Painter,
    media: &ssl_core::media::Media,
    style: &MatView,
    view: &ViewTransform,
) {
    let rect = media.rect();
    let screen = view.rect_to_screen(rect);
    let shadow = view.rect_to_screen(rect + Vec2::new(SHADOW_OFFSET_MM, SHADOW_OFFSET_MM));
    out.push(EShape::rect_filled(shadow, 0.0, SHADOW));
    out.push(EShape::rect_filled(
        screen,
        0.0,
        color32(media.material_color),
    ));

    let dark = media.material_color.is_dark();
    let [minor, major, label] = match (style.grid, dark) {
        (GridStyle::Normal, true) => GRID_DARK,
        (GridStyle::Normal, false) => GRID_LIGHT,
        (_, true) => GRID_DARK_SUBTLE,
        (_, false) => GRID_LIGHT_SUBTLE,
    };
    let show_grid = style.grid != GridStyle::Off;
    // Labels are 7 pt text in the scene, as before: they zoom with it.
    let font_px = (9.3 * view.pixels_per_mm) as f32;
    let show_labels = style.labels && font_px >= 6.0;
    let font = FontId::proportional(font_px.min(200.0));
    let columns = (rect.width() / GRID_STEP_MM).floor() as i64;
    let skip_minor = GRID_STEP_MM * view.pixels_per_mm < 4.0;
    for i in 0..=columns {
        let x = i as f64 * GRID_STEP_MM;
        let is_major = i % GRID_MAJOR_EVERY == 0;
        if !is_major && skip_minor {
            continue;
        }
        let color = if is_major { major } else { minor };
        if show_grid {
            out.push(EShape::line_segment(
                [
                    view.to_screen(Point::new(x, 0.0)),
                    view.to_screen(Point::new(x, rect.height())),
                ],
                Stroke::new(1.0, color),
            ));
        }
        if is_major && i > 0 && show_labels {
            out.push(text_shape(
                painter,
                view.to_screen(Point::new(x + 2.0, 1.0)),
                egui::Align2::LEFT_TOP,
                i.to_string(),
                font.clone(),
                label,
            ));
        }
    }
    let rows = (rect.height() / GRID_STEP_MM).floor() as i64;
    for i in 0..=rows {
        let y = i as f64 * GRID_STEP_MM;
        let is_major = i % GRID_MAJOR_EVERY == 0;
        if !is_major && skip_minor {
            continue;
        }
        let color = if is_major { major } else { minor };
        if show_grid {
            out.push(EShape::line_segment(
                [
                    view.to_screen(Point::new(0.0, y)),
                    view.to_screen(Point::new(rect.width(), y)),
                ],
                Stroke::new(1.0, color),
            ));
        }
        if is_major && i > 0 && show_labels {
            out.push(text_shape(
                painter,
                view.to_screen(Point::new(2.0, y + 1.0)),
                egui::Align2::LEFT_TOP,
                i.to_string(),
                font.clone(),
                label,
            ));
        }
    }
    if show_labels {
        out.push(text_shape(
            painter,
            view.to_screen(Point::new(2.0, 2.0)),
            egui::Align2::LEFT_TOP,
            "cm",
            font.clone(),
            label,
        ));
        // One row below the labels, so it never collides with them.
        out.push(text_shape(
            painter,
            view.to_screen(Point::new(rect.width() - 4.0, 13.0)),
            egui::Align2::RIGHT_TOP,
            media.title(),
            font,
            label,
        ));
    }
    let margin = style.cut_margin_mm;
    if style.cut_border && margin > 0.0 && rect.width() > 2.0 * margin && rect.height() > 2.0 * margin {
        out.push(EShape::rect_stroke(
            view.rect_to_screen(rect.inset(-margin)),
            0.0,
            Stroke::new(1.0, CUT_BORDER_COLOR),
            egui::StrokeKind::Middle,
        ));
    }
    out.push(EShape::rect_stroke(
        screen,
        0.0,
        Stroke::new(1.0, MEDIA_BORDER),
        egui::StrokeKind::Middle,
    ));
}

/// Text as a shape, so it can go into a batch with everything else.
pub fn text_shape(
    painter: &egui::Painter,
    pos: Pos2,
    align: egui::Align2,
    text: impl ToString,
    font: FontId,
    color: Color32,
) -> EShape {
    let galley = painter.layout_no_wrap(text.to_string(), font, color);
    let rect = align.anchor_size(pos, galley.size());
    EShape::galley(rect.min, galley, color)
}
