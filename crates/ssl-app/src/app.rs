//! The main window: menus, toolbars, the transform/page/materials panels,
//! the canvas, files (open, save, import, recent files), autosave with
//! crash recovery, and the unsaved-changes prompts.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Key, KeyboardShortcut, Modifiers, Ui};
use kurbo::{Point, Rect, Vec2};
use ssl_core::color::Rgba;
use ssl_core::document::Document;
use ssl_core::dxf_io::read_dxf;
use ssl_core::edit::{BooleanOutcome, Editor, NUDGE_MM, NUDGE_SHIFT_MM};
use ssl_core::geom::boolean::BooleanOp;
use ssl_core::geom::shapes::{MAX_POINTS, MAX_SIDES, MIN_POINTS, MIN_SIDES};
use ssl_core::geom::snapping::GRID_SPACINGS_MM;
use ssl_core::geom::transforms::Alignment;
use ssl_core::i18n::{tr, tr_args, tr_noop};
use ssl_core::materials::{MaterialPreset, default_presets_path, load_presets};
use ssl_core::media::{
    DEFAULT_ROLL_LENGTH_MM, DEFAULT_ROLL_WIDTH_MM, MAT_SIZES_MM, Media, MediaType,
    ROLL_MAX_WIDTH_MM,
};
use ssl_core::shape::{Geometry, ShapeId};
use ssl_core::studio3::read_studio3;
use ssl_core::svg_io::{load_svg, parse_svg, save_svg, to_svg_string};
use ssl_core::tracing::{MAX_TRACE_SIDE_PX, TraceOptions, image_size_mm, load_image, trace_image};
use ssl_core::user_data::{
    LANGUAGE_NAMES, RecentFiles, RecoveryEntry, RecoveryFile, SYSTEM_LANGUAGE, Settings,
    find_orphaned_recoveries,
};
use ssl_core::{LineType, Shape};

use crate::canvas::{CUT_MARGIN_RANGE_MM, Canvas, CanvasRequest, GridStyle, MatView, Tool};
use crate::cut_preview::CutPreview;
use crate::dialogs::{
    self, ImportImageDialog, OffsetDialog, Outcome, RotateDialog, SmoothDialog, TextDialog,
};
use crate::render::color32;
use crate::send_cut::SendToCutter;

/// How often unsaved work is copied for crash recovery.
const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(60);
const STATUS_SHORT: Duration = Duration::from_secs(5);
const STATUS_LONG: Duration = Duration::from_secs(10);
const APP_NAME: &str = "Silhouette Studio Libre";

/// Something that throws away the current project: asks first if there
/// are unsaved changes.
#[derive(Clone, Debug, PartialEq)]
enum Pending {
    New,
    Open,
    OpenPath(PathBuf),
    Quit,
}

enum Dialog {
    Text {
        target: Option<ShapeId>,
        origin: Point,
        dialog: TextDialog,
    },
    Offset(OffsetDialog),
    Smooth(SmoothDialog),
    Rotate(RotateDialog),
    ImportImage(Box<ImportImageDialog>),
    CutPreview(Box<CutPreview>),
    SendToCutter(Box<SendToCutter>),
    SaveChanges(Pending),
    Recovery(RecoveryEntry),
    Message {
        title: String,
        text: String,
    },
}

pub struct App {
    editor: Editor,
    canvas: Canvas,
    file_path: Option<PathBuf>,
    recent: RecentFiles,
    recovery: RecoveryFile,
    settings: Settings,
    /// Restored-from-autosave work counts as unsaved until saved.
    restored_unsaved: bool,
    saved_media: Media,
    last_autosave: Instant,
    presets: Vec<MaterialPreset>,
    active_preset: usize,
    status: Option<(String, Instant)>,
    dialog: Option<Dialog>,
    recoveries: Vec<RecoveryEntry>,
    media_type: MediaType,
    roll_width: f64,
    roll_length: f64,
    keep_proportions: bool,
    quitting: bool,
    title: String,
    /// What was last put on the system clipboard, to recognise our own.
    copied_text: Option<String>,
}

fn shortcut(modifiers: Modifiers, key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(modifiers, key)
}

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..Modifiers::COMMAND
};
const NONE: Modifiers = Modifiers::NONE;

type Action = fn(&mut App);
type MenuItem<'a> = &'a dyn Fn(&mut Ui, String, Option<KeyboardShortcut>, bool) -> bool;

impl App {
    pub fn new(open: Option<PathBuf>) -> Self {
        let presets = load_presets(&default_presets_path());
        let mut app = App {
            editor: Editor::default(),
            canvas: Canvas::default(),
            file_path: None,
            recent: RecentFiles::default(),
            recovery: RecoveryFile::new(None),
            settings: Settings::default(),
            restored_unsaved: false,
            saved_media: Media::default(),
            last_autosave: Instant::now(),
            presets,
            active_preset: 0,
            status: None,
            dialog: None,
            recoveries: find_orphaned_recoveries(None),
            media_type: MediaType::Mat,
            roll_width: DEFAULT_ROLL_WIDTH_MM,
            roll_length: DEFAULT_ROLL_LENGTH_MM,
            keep_proportions: true,
            quitting: false,
            title: String::new(),
            copied_text: None,
        };
        app.canvas.mat = MatView::load(&app.settings);
        if let Some(path) = open {
            app.open_from_command_line(&path);
        }
        app
    }

    // -- state ------------------------------------------------------------------------------

    fn is_modified(&self) -> bool {
        self.restored_unsaved
            || !self.editor.history.is_clean()
            || self.editor.document.media != self.saved_media
    }

    /// The project now matches its file (or is a fresh one): nothing to
    /// recover any more.
    fn mark_saved(&mut self) {
        self.editor.history.set_clean();
        self.saved_media = self.editor.document.media.clone();
        self.restored_unsaved = false;
        self.recovery.discard();
    }

    fn show_status(&mut self, text: String, duration: Duration) {
        self.status = Some((text, Instant::now() + duration));
    }

    fn show_message(&mut self, title: String, text: String) {
        self.dialog = Some(Dialog::Message { title, text });
    }

    /// Copy unsaved work to this window's recovery file (and drop the copy
    /// once there's nothing unsaved). Returns whether it wrote.
    fn autosave(&mut self) -> bool {
        self.last_autosave = Instant::now();
        if !self.is_modified() {
            self.recovery.discard();
            return false;
        }
        let document = &self.editor.document;
        let original = self
            .file_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        match self
            .recovery
            .write(|path| save_svg(path, document), original.as_deref())
        {
            Ok(()) => true,
            Err(error) => {
                self.show_status(
                    tr_args("Autosave failed: {error}", &[("error", &error.to_string())]),
                    Duration::from_secs(8),
                );
                false
            }
        }
    }

    fn window_title(&self) -> String {
        let name = match &self.file_path {
            Some(path) => file_name(path),
            None => tr("Untitled"),
        };
        let modified = if self.is_modified() { "*" } else { "" };
        format!("{name}{modified} — {APP_NAME}")
    }

    // -- files -----------------------------------------------------------------------------

    /// Run `pending` now, or ask about unsaved changes first.
    fn request(&mut self, pending: Pending) {
        if self.is_modified() {
            self.dialog = Some(Dialog::SaveChanges(pending));
        } else {
            self.run(pending);
        }
    }

    fn run(&mut self, pending: Pending) {
        match pending {
            Pending::New => {
                let media = self.editor.document.media.clone();
                self.editor.load(Document {
                    media,
                    shapes: Vec::new(),
                });
                self.canvas.set_tool(Tool::Select, &mut self.editor);
                self.file_path = None;
                self.mark_saved();
            }
            Pending::Open => {
                let picked = rfd::FileDialog::new()
                    .set_title(tr("Open project"))
                    .add_filter(
                        tr("Projects (*.svg, *.studio3)"),
                        &["svg", "SVG", "studio3", "STUDIO3"],
                    )
                    .add_filter(tr("SVG files (*.svg)"), &["svg", "SVG"])
                    .add_filter(
                        tr("Silhouette Studio files (*.studio3)"),
                        &["studio3", "STUDIO3"],
                    )
                    .pick_file();
                if let Some(path) = picked {
                    self.open_project_file(&path);
                }
            }
            Pending::OpenPath(path) => {
                self.open_project_file(&path);
            }
            Pending::Quit => {
                self.quitting = true;
            }
        }
    }

    fn open_project_file(&mut self, path: &Path) -> bool {
        if extension(path) == "studio3" {
            return self.open_studio3_file(path);
        }
        match load_svg(path) {
            Ok(document) => {
                self.load_document(document);
                self.file_path = Some(path.to_path_buf());
                self.mark_saved();
                self.recent.add(path);
                true
            }
            Err(error) => {
                self.show_message(
                    tr("Open project"),
                    tr_args(
                        "Could not open {file}:\n{error}",
                        &[("file", &file_name(path)), ("error", &error.to_string())],
                    ),
                );
                false
            }
        }
    }

    /// A Silhouette Studio file becomes a new, unsaved project: it is never
    /// written back (saving makes an SVG). Only the outlines and the page
    /// size can be read; everything becomes a cut line.
    fn open_studio3_file(&mut self, path: &Path) -> bool {
        let drawing = match read_studio3(path) {
            Ok(drawing) => drawing,
            Err(error) => {
                self.show_message(
                    tr("Open project"),
                    tr_args(
                        "Could not open {file}:\n{error}",
                        &[("file", &file_name(path)), ("error", &error.to_string())],
                    ),
                );
                return false;
            }
        };
        let document = drawing.to_document(&self.editor.document.media);
        let count = document.shapes.len();
        self.load_document(document);
        self.file_path = None;
        self.mark_saved();
        // Unsaved until saved as SVG.
        self.restored_unsaved = true;
        self.recent.add(path);
        self.show_status(
            tr_args(
                "Opened {file}: {count} shapes, all as cut lines (colors, line types and cut settings aren't read). Save it as SVG to keep it.",
                &[("file", &file_name(path)), ("count", &count.to_string())],
            ),
            STATUS_LONG,
        );
        true
    }

    fn load_document(&mut self, document: Document) {
        self.editor.load(document);
        self.canvas.set_tool(Tool::Select, &mut self.editor);
        self.sync_media_controls();
        self.canvas.fit_media();
    }

    /// Make the page controls show the page size just loaded.
    fn sync_media_controls(&mut self) {
        let media = &self.editor.document.media;
        if media.mat_preset().is_some() {
            self.media_type = MediaType::Mat;
        } else {
            self.media_type = MediaType::Roll;
            self.roll_width = media.width_mm.clamp(10.0, ROLL_MAX_WIDTH_MM);
            self.roll_length = media.height_mm.clamp(10.0, 20000.0);
        }
    }

    fn save(&mut self) -> bool {
        match self.file_path.clone() {
            Some(path) => self.write_project(&path),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) -> bool {
        let (directory, name) = match &self.file_path {
            Some(path) => (path.parent().map(Path::to_path_buf), file_name(path)),
            None => (None, "untitled.svg".to_string()),
        };
        let mut dialog = rfd::FileDialog::new()
            .set_title(tr("Save project"))
            .set_file_name(name)
            .add_filter(tr("SVG files (*.svg)"), &["svg", "SVG"]);
        if let Some(directory) = directory {
            dialog = dialog.set_directory(directory);
        }
        match dialog.save_file() {
            Some(mut path) => {
                if path.extension().is_none() {
                    path.set_extension("svg");
                }
                self.write_project(&path)
            }
            None => false,
        }
    }

    fn write_project(&mut self, path: &Path) -> bool {
        match save_svg(path, &self.editor.document) {
            Ok(()) => {
                self.file_path = Some(path.to_path_buf());
                self.mark_saved();
                self.recent.add(path);
                true
            }
            Err(error) => {
                self.show_message(
                    tr("Save failed"),
                    tr_args(
                        "Could not save {file}:\n{error}",
                        &[
                            ("file", &path.to_string_lossy()),
                            ("error", &error.to_string()),
                        ],
                    ),
                );
                false
            }
        }
    }

    fn open_recent(&mut self, path: String) {
        let path_buf = PathBuf::from(&path);
        if !path_buf.exists() {
            self.show_message(
                tr("Open Recent"),
                tr_args(
                    "{path}\nno longer exists; removed from the list.",
                    &[("path", &path)],
                ),
            );
            self.recent.remove(&path);
            return;
        }
        self.request(Pending::OpenPath(path_buf));
    }

    /// What "Open with..." ends up calling: projects (.svg) are opened,
    /// DXF drawings and images are imported.
    fn open_from_command_line(&mut self, path: &Path) {
        match extension(path).as_str() {
            "svg" | "studio3" => {
                self.open_project_file(path);
            }
            "dxf" => {
                self.import_dxf_file(path);
            }
            _ => self.import_image_file(path),
        }
    }

    fn import(&mut self) {
        let images = [
            "png", "jpg", "jpeg", "bmp", "gif", "webp", "PNG", "JPG", "JPEG", "BMP", "GIF", "WEBP",
        ];
        let all: Vec<&str> = images.iter().copied().chain(["dxf", "DXF"]).collect();
        let picked = rfd::FileDialog::new()
            .set_title(tr("Import"))
            .add_filter(tr("Images and DXF drawings"), &all)
            .add_filter(tr("Images"), &images)
            .add_filter(tr("DXF drawings"), &["dxf", "DXF"])
            .pick_file();
        let Some(path) = picked else { return };
        if extension(&path) == "dxf" {
            self.import_dxf_file(&path);
        } else {
            self.import_image_file(&path);
        }
    }

    /// A DXF, 1:1 in its own units, centered on the media and grouped.
    fn import_dxf_file(&mut self, path: &Path) -> bool {
        let drawing = match read_dxf(path) {
            Ok(drawing) => drawing,
            Err(error) => {
                self.show_message(
                    tr("Import DXF"),
                    tr_args(
                        "Could not read {file}:\n{error}",
                        &[("file", &file_name(path)), ("error", &error.to_string())],
                    ),
                );
                return false;
            }
        };
        if drawing.paths.is_empty() {
            self.show_status(
                tr("Import DXF: no cuttable geometry found in the file."),
                Duration::from_secs(8),
            );
            return false;
        }
        let outcome = self
            .editor
            .add_imported_paths(&drawing.paths, tr_noop("Import DXF"), false);
        let size = self.editor.selection_rect().unwrap_or(Rect::ZERO);
        let (width, height) = (
            format!("{:.1}", size.width()),
            format!("{:.1}", size.height()),
        );
        let count = outcome.ids.len().to_string();
        let args = [
            ("count", count.as_str()),
            ("width", &width),
            ("height", &height),
            ("units", &drawing.unit_name),
        ];
        let mut parts = vec![if outcome.ids.len() == 1 {
            tr_args(
                "Imported 1 shape: {width} × {height} mm (units: {units})",
                &args,
            )
        } else {
            tr_args(
                "Imported {count} shapes: {width} × {height} mm (units: {units})",
                &args,
            )
        }];
        if !drawing.skipped.is_empty() {
            let skipped: Vec<String> = drawing
                .skipped
                .iter()
                .map(|(kind, count)| format!("{count}× {kind}"))
                .collect();
            parts.push(tr_args(
                "skipped {entities}",
                &[("entities", &skipped.join(", "))],
            ));
        }
        if !outcome.fits_on_media {
            parts.push(tr("WARNING: larger than the mat/roll"));
        }
        self.show_status(parts.join(" -- "), Duration::from_secs(15));
        true
    }

    fn import_image_file(&mut self, path: &Path) {
        match load_image(path) {
            Ok(image) => {
                self.dialog = Some(Dialog::ImportImage(Box::new(ImportImageDialog::new(image))))
            }
            Err(_) => self.show_message(
                tr("Import image"),
                tr_args(
                    "Could not read {file} as an image.",
                    &[("file", &file_name(path))],
                ),
            ),
        }
    }

    /// Trace and add the contour as one cut shape, sized from the image's
    /// resolution and centered on the media.
    fn import_traced_image(&mut self, dialog: &ImportImageDialog, options: TraceOptions) -> bool {
        let pixels = &dialog.image.pixels;
        let contour = trace_image(pixels, &options, MAX_TRACE_SIDE_PX);
        if ssl_core::geom::path::is_empty(&contour) {
            self.show_status(
                tr("Import image: nothing to trace with these settings."),
                STATUS_SHORT,
            );
            return false;
        }
        let (width_mm, _) =
            image_size_mm(pixels.width(), pixels.height(), dialog.image.dots_per_mm);
        let mm_per_px = width_mm / pixels.width() as f64;
        let contour = ssl_core::geom::path::transformed(&contour, kurbo::Affine::scale(mm_per_px));
        let outcome = self
            .editor
            .add_imported_paths(&[contour], tr_noop("Import image"), true);
        let size = self.editor.selection_rect().unwrap_or(Rect::ZERO);
        let args = [
            ("width", format!("{:.1}", size.width())),
            ("height", format!("{:.1}", size.height())),
        ];
        let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let message = if outcome.scaled_down {
            tr_args(
                "Imported contour: {width} × {height} mm (scaled down to fit the mat)",
                &args,
            )
        } else {
            tr_args("Imported contour: {width} × {height} mm", &args)
        };
        self.show_status(message, Duration::from_secs(8));
        true
    }

    fn restore_recovery(&mut self, entry: RecoveryEntry) -> bool {
        match load_svg(&entry.project_path) {
            Ok(document) => {
                self.load_document(document);
                self.file_path = entry.original_path.as_ref().map(PathBuf::from);
                self.mark_saved();
                self.restored_unsaved = true;
                entry.discard();
                self.autosave(); // it's this session's unsaved work now
                self.show_status(
                    tr("Restored unsaved work. Save it to keep it."),
                    STATUS_LONG,
                );
                true
            }
            Err(error) => {
                self.show_message(
                    tr("Restore"),
                    tr_args(
                        "Could not restore the autosaved work:\n{error}",
                        &[("error", &error.to_string())],
                    ),
                );
                false
            }
        }
    }

    // -- edit operations -------------------------------------------------------------------

    fn copy(&mut self, ctx: &egui::Context) {
        if !self.editor.has_selection() {
            return;
        }
        self.editor.copy();
        // The shapes as SVG on the system clipboard too, for other programs.
        let mut document = Document {
            media: self.editor.document.media.clone(),
            shapes: Vec::new(),
        };
        document.shapes = self.editor.selected_shapes().cloned().collect();
        let text = to_svg_string(&document);
        ctx.copy_text(text.clone());
        self.copied_text = Some(text);
    }

    fn paste(&mut self, text: Option<&str>) {
        let ours = text.is_none() || text == self.copied_text.as_deref();
        if ours || !self.paste_svg(text.unwrap_or_default()) {
            self.editor.paste();
        }
    }

    /// SVG from another program: pasted as shapes, as if imported.
    fn paste_svg(&mut self, text: &str) -> bool {
        if !text.trim_start().starts_with('<') {
            return false;
        }
        let Ok(document) = parse_svg(text) else {
            return false;
        };
        if document.shapes.is_empty() {
            return false;
        }
        let shapes = ssl_core::document::clone_shapes(&document.shapes);
        let mut ids = Vec::new();
        for shape in shapes {
            ids.push(self.editor.document.add(shape));
        }
        self.editor.select_only(ids);
        self.editor.record(tr_noop("Paste"));
        true
    }

    fn report_outcome(&mut self, label: &str, outcome: BooleanOutcome) {
        if !outcome.applied {
            self.show_status(
                tr_args(
                    "{operation}: the result would be empty -- do the shapes overlap?",
                    &[("operation", label)],
                ),
                STATUS_SHORT,
            );
        } else if outcome.closed_open_paths {
            self.show_status(
                tr_args(
                    "{operation}: open paths were treated as closed. Ctrl+Z to undo.",
                    &[("operation", label)],
                ),
                STATUS_SHORT,
            );
        }
    }

    fn selected_texts(&self) -> Vec<ShapeId> {
        self.editor
            .selected_shapes()
            .filter(|s| s.is_text())
            .map(|s| s.id)
            .collect()
    }

    fn edit_text(&mut self, id: ShapeId) {
        let Some(text) = self.editor.document.get(id).and_then(Shape::text) else {
            return;
        };
        self.dialog = Some(Dialog::Text {
            target: Some(id),
            origin: Point::ZERO,
            dialog: TextDialog::new(&text.text, Some(&text.style)),
        });
    }

    fn add_text_at(&mut self, origin: Point) {
        let style = self.editor.last_text_style.clone();
        self.dialog = Some(Dialog::Text {
            target: None,
            origin,
            dialog: TextDialog::new("", style.as_ref()),
        });
    }

    fn rects_selected(&self) -> Vec<f64> {
        self.editor
            .selected_shapes()
            .filter(|&s| matches!(s.geometry, Geometry::Rect { .. }))
            .map(|s| s.corner_radius())
            .collect()
    }

    // -- the frame ---------------------------------------------------------------------------

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() || ctx.egui_wants_keyboard_input() {
            return;
        }
        // Keys the active canvas tool needs come first.
        for key in [Key::Enter, Key::Escape, Key::Backspace, Key::Delete] {
            if self.canvas.tool_owns_key(key) && ctx.input_mut(|i| i.consume_key(NONE, key)) {
                self.canvas.tool_key(key, &mut self.editor);
            }
        }
        let (copy, paste) = ctx.input(|i| {
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let paste = i.events.iter().find_map(|e| match e {
                egui::Event::Paste(text) => Some(text.clone()),
                _ => None,
            });
            (copy, paste)
        });
        if copy {
            self.copy(ctx);
        }
        if let Some(text) = paste {
            self.paste(Some(&text));
        }
        let pressed = |ctx: &egui::Context, modifiers: Modifiers, key: Key| {
            ctx.input_mut(|i| i.consume_shortcut(&shortcut(modifiers, key)))
        };
        // Longest modifier combinations first: consume_shortcut ignores extra Shift.
        if pressed(ctx, CTRL_SHIFT, Key::S) {
            self.save_as();
        }
        if pressed(ctx, CTRL_SHIFT, Key::Z) || pressed(ctx, CTRL, Key::Y) {
            self.editor.redo();
        }
        if pressed(ctx, CTRL_SHIFT, Key::G) {
            self.editor.ungroup();
        }
        if pressed(ctx, CTRL_SHIFT, Key::O) {
            self.editor.convert_text_to_outlines();
        }
        if pressed(ctx, CTRL_SHIFT, Key::R) {
            self.editor.rotate(-90.0);
        }
        if pressed(ctx, CTRL_SHIFT, Key::P) {
            self.open_cut_preview();
        }
        let actions: [(Key, Action); 11] = [
            (Key::N, |a| a.request(Pending::New)),
            (Key::O, |a| a.request(Pending::Open)),
            (Key::I, |a| a.import()),
            (Key::S, |a| {
                a.save();
            }),
            (Key::Q, |a| a.request(Pending::Quit)),
            (Key::Z, |a| {
                a.editor.undo();
            }),
            (Key::A, |a| {
                if a.canvas.tool != Tool::Select {
                    a.canvas.set_tool(Tool::Select, &mut a.editor);
                }
                a.editor.select_all();
            }),
            (Key::D, |a| a.editor.duplicate()),
            (Key::G, |a| a.editor.group()),
            (Key::R, |a| a.editor.rotate(90.0)),
            (Key::V, |a| a.paste(None)), // when the system clipboard holds no text
        ];
        for (key, action) in actions {
            if pressed(ctx, CTRL, key) {
                action(self);
            }
        }
        let plain: [(Key, Action); 8] = [
            (Key::Delete, |a| a.editor.delete()),
            (Key::Backspace, |a| a.editor.delete()),
            (Key::Home, |a| a.editor.bring_to_front()),
            (Key::PageUp, |a| a.editor.bring_forward()),
            (Key::PageDown, |a| a.editor.send_backward()),
            (Key::End, |a| a.editor.send_to_back()),
            (Key::H, |a| a.editor.flip(true)),
            (Key::V, |a| a.editor.flip(false)),
        ];
        for (key, action) in plain {
            if pressed(ctx, NONE, key) {
                action(self);
            }
        }
        if self.canvas.tool == Tool::Select && self.editor.has_selection() {
            for (key, dx, dy) in [
                (Key::ArrowLeft, -1.0, 0.0),
                (Key::ArrowRight, 1.0, 0.0),
                (Key::ArrowUp, 0.0, -1.0),
                (Key::ArrowDown, 0.0, 1.0),
            ] {
                let (plain, shifted) = ctx.input_mut(|i| {
                    (
                        i.consume_key(NONE, key),
                        i.consume_key(Modifiers::SHIFT, key),
                    )
                });
                for (hit, step) in [(plain, NUDGE_MM), (shifted, NUDGE_SHIFT_MM)] {
                    if hit {
                        self.editor.nudge(Vec2::new(dx * step, dy * step));
                    }
                }
            }
        }
    }

    fn open_cut_preview(&mut self) {
        self.dialog = Some(Dialog::CutPreview(Box::new(CutPreview::new(
            &self.editor.document,
            &self.presets,
            self.active_preset,
            &self.canvas.mat,
        ))));
    }

    fn open_send_to_cutter(&mut self, ctx: &egui::Context) {
        self.dialog = Some(Dialog::SendToCutter(Box::new(SendToCutter::new(
            ctx,
            &self.editor.document,
            &self.presets,
            self.active_preset,
        ))));
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let item =
            |ui: &mut Ui, label: String, keys: Option<KeyboardShortcut>, enabled: bool| -> bool {
                let mut button = egui::Button::new(label);
                if let Some(keys) = keys {
                    button = button.shortcut_text(ctx.format_shortcut(&keys));
                }
                ui.add_enabled(enabled, button).clicked()
            };
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr("File"), |ui| {
                if item(ui, tr("New"), Some(shortcut(CTRL, Key::N)), true) {
                    self.request(Pending::New);
                }
                if item(ui, tr("Open..."), Some(shortcut(CTRL, Key::O)), true) {
                    self.request(Pending::Open);
                }
                ui.menu_button(tr("Open Recent"), |ui| {
                    let entries = self.recent.entries();
                    if entries.is_empty() {
                        ui.add_enabled(false, egui::Button::new(tr("No recent files")));
                    }
                    for (number, path) in entries.iter().enumerate() {
                        let p = Path::new(path);
                        let folder = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                        let label = format!("{}  {}  —  {}", (number + 1) % 10, file_name(p), folder);
                        if ui.button(label).on_hover_text(path).clicked() {
                            self.open_recent(path.clone());
                        }
                    }
                    if !entries.is_empty() {
                        ui.separator();
                        if ui.button(tr("Clear List")).clicked() {
                            self.recent.clear();
                        }
                    }
                });
                if item(ui, tr("Import (Image / DXF)..."), Some(shortcut(CTRL, Key::I)), true) {
                    self.import();
                }
                if item(ui, tr("Save"), Some(shortcut(CTRL, Key::S)), true) {
                    self.save();
                }
                if item(ui, tr("Save As..."), Some(shortcut(CTRL_SHIFT, Key::S)), true) {
                    self.save_as();
                }
                ui.separator();
                if item(ui, tr("Quit"), Some(shortcut(CTRL, Key::Q)), true) {
                    self.request(Pending::Quit);
                }
            });
            ui.menu_button(tr("Edit"), |ui| {
                let undo = match self.editor.history.undo_label() {
                    Some(label) => format!("{} {}", tr("Undo"), tr(label)),
                    None => tr("Undo"),
                };
                if item(ui, undo, Some(shortcut(CTRL, Key::Z)), self.editor.history.can_undo()) {
                    self.editor.undo();
                }
                let redo = match self.editor.history.redo_label() {
                    Some(label) => format!("{} {}", tr("Redo"), tr(label)),
                    None => tr("Redo"),
                };
                if item(ui, redo, Some(shortcut(CTRL_SHIFT, Key::Z)), self.editor.history.can_redo()) {
                    self.editor.redo();
                }
                ui.separator();
                if item(ui, tr("Select All"), Some(shortcut(CTRL, Key::A)), true) {
                    self.canvas.set_tool(Tool::Select, &mut self.editor);
                    self.editor.select_all();
                }
                ui.separator();
                let selected = self.editor.has_selection();
                if item(ui, tr("Copy"), Some(shortcut(CTRL, Key::C)), selected) {
                    self.copy(ui.ctx());
                }
                if item(ui, tr("Paste"), Some(shortcut(CTRL, Key::V)), self.editor.can_paste()) {
                    self.editor.paste();
                }
                if item(ui, tr("Duplicate"), Some(shortcut(CTRL, Key::D)), selected) {
                    self.editor.duplicate();
                }
                if item(ui, tr("Delete"), Some(shortcut(NONE, Key::Delete)), selected) {
                    self.editor.delete();
                }
            });
            ui.menu_button(tr("Object"), |ui| self.object_menu(ui, &item));
            ui.menu_button(tr("Shapes"), |ui| {
                let count = self.editor.selection.len();
                for op in [BooleanOp::Weld, BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Exclude] {
                    if item(ui, op.label(), None, count >= 2) {
                        let outcome = self.editor.apply_boolean(op);
                        self.report_outcome(&op.label(), outcome);
                    }
                }
                ui.separator();
                if item(ui, tr("Fragment"), None, count >= 2) {
                    let outcome = self.editor.apply_fragment();
                    self.report_outcome(&tr("Fragment"), outcome);
                }
                ui.separator();
                if item(ui, tr("Offset..."), None, count >= 1) {
                    self.dialog = Some(Dialog::Offset(OffsetDialog::default()));
                }
                let smooth = ui
                    .add_enabled(count >= 1, egui::Button::new(tr("Smooth...")))
                    .on_hover_text(tr("Replace jagged outlines (freehand, traced images, DXF polylines) with smooth curves"));
                if smooth.clicked() {
                    self.dialog = Some(Dialog::Smooth(SmoothDialog::default()));
                }
            });
            ui.menu_button(tr("View"), |ui| {
                ui.checkbox(&mut self.canvas.show_rulers, tr("Rulers"));
                let before = self.canvas.mat.clone();
                let mat = &mut self.canvas.mat;
                ui.menu_button(tr("Mat Grid"), |ui| {
                    ui.radio_value(&mut mat.grid, GridStyle::Normal, tr("Normal"));
                    ui.radio_value(&mut mat.grid, GridStyle::Subtle, tr("Subtle"));
                    ui.radio_value(&mut mat.grid, GridStyle::Off, tr("Off"));
                });
                ui.checkbox(&mut mat.labels, tr("Mat Labels"))
                    .on_hover_text(tr("The centimetre numbers and the mat's name"));
                ui.checkbox(&mut mat.cut_border, tr("Cut Border"))
                    .on_hover_text(tr("A red line this far inside the mat/roll edges: keep the design within it to be safe"));
                ui.add_enabled_ui(mat.cut_border, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(tr("Cut border margin:"));
                        ui.add(
                            egui::DragValue::new(&mut mat.cut_margin_mm)
                                .range(CUT_MARGIN_RANGE_MM)
                                .speed(0.5)
                                .suffix(" mm"),
                        );
                    });
                });
                if self.canvas.mat != before {
                    self.canvas.mat.save(&self.settings);
                }
                ui.separator();
                ui.checkbox(&mut self.canvas.snap.objects, tr("Snap to Objects & Media"))
                    .on_hover_text(tr("Line up with the edges and centres of other shapes and of the mat/roll (hold Alt to not snap)"));
                ui.checkbox(&mut self.canvas.snap.grid, tr("Snap to Grid"))
                    .on_hover_text(tr("Snap to a grid of the chosen spacing (hold Alt to not snap)"));
                ui.menu_button(tr("Grid Spacing"), |ui| {
                    for spacing in GRID_SPACINGS_MM {
                        ui.radio_value(&mut self.canvas.snap.grid_mm, spacing, format!("{spacing} mm"));
                    }
                });
                ui.separator();
                ui.menu_button(tr("Language"), |ui| {
                    let current = self.settings.language();
                    let mut chosen = None;
                    let system = tr("System default");
                    for (code, label) in std::iter::once((SYSTEM_LANGUAGE, system.as_str())).chain(LANGUAGE_NAMES.iter().copied()) {
                        if ui.radio(current == code, label).clicked() && current != code {
                            chosen = Some(code);
                        }
                    }
                    if let Some(code) = chosen {
                        let _ = self.settings.set_language(code);
                        self.show_message(tr("Language"), tr("The new language is used the next time Silhouette Studio Libre starts."));
                        ui.close();
                    }
                });
            });
            ui.menu_button(tr("Cut"), |ui| {
                let preview = ui
                    .add(egui::Button::new(tr("Cut Preview...")).shortcut_text(ui.ctx().format_shortcut(&shortcut(CTRL_SHIFT, Key::P))))
                    .on_hover_text(tr("Play back the cut: order, direction and travel of the blade, with an estimated time"));
                if preview.clicked() {
                    self.open_cut_preview();
                }
                let send = ui
                    .button(tr("Send to Cutter..."))
                    .on_hover_text(tr("Cut, score and draw the design on the connected Silhouette"));
                if send.clicked() {
                    let ctx = ui.ctx().clone();
                    self.open_send_to_cutter(&ctx);
                }
            });
        });
    }

    fn object_menu(&mut self, ui: &mut Ui, item: MenuItem) {
        let selected = self.editor.has_selection();
        for (label, key, action) in [
            (
                tr_noop("Bring to Front"),
                Key::Home,
                Editor::bring_to_front as fn(&mut Editor),
            ),
            (tr_noop("Bring Forward"), Key::PageUp, Editor::bring_forward),
            (
                tr_noop("Send Backward"),
                Key::PageDown,
                Editor::send_backward,
            ),
            (tr_noop("Send to Back"), Key::End, Editor::send_to_back),
        ] {
            if item(ui, tr(label), Some(shortcut(NONE, key)), selected) {
                action(&mut self.editor);
            }
        }
        ui.menu_button(tr("Align & Distribute"), |ui| {
            let tip =
                tr("Aligns to each other -- or to the mat, if only one shape/group is selected");
            for (label, alignment) in [
                (tr_noop("Align Left"), Alignment::Left),
                (tr_noop("Align Center"), Alignment::HCenter),
                (tr_noop("Align Right"), Alignment::Right),
                (tr_noop("Align Top"), Alignment::Top),
                (tr_noop("Align Middle"), Alignment::VCenter),
                (tr_noop("Align Bottom"), Alignment::Bottom),
            ] {
                if ui
                    .add_enabled(selected, egui::Button::new(tr(label)))
                    .on_hover_text(&tip)
                    .clicked()
                {
                    self.editor.align(alignment);
                }
            }
            ui.separator();
            let tip = tr("Equal gaps between three or more shapes/groups");
            for (label, horizontal) in [
                (tr_noop("Distribute Horizontally"), true),
                (tr_noop("Distribute Vertically"), false),
            ] {
                if ui
                    .add_enabled(selected, egui::Button::new(tr(label)))
                    .on_hover_text(&tip)
                    .clicked()
                {
                    self.editor.distribute(horizontal);
                }
            }
        });
        ui.separator();
        if item(
            ui,
            tr("Group"),
            Some(shortcut(CTRL, Key::G)),
            self.editor.selection.len() >= 2,
        ) {
            self.editor.group();
        }
        if item(
            ui,
            tr("Ungroup"),
            Some(shortcut(CTRL_SHIFT, Key::G)),
            selected,
        ) {
            self.editor.ungroup();
        }
        ui.separator();
        let texts = self.selected_texts();
        let edit_text = ui
            .add_enabled(texts.len() == 1, egui::Button::new(tr("Edit Text...")))
            .on_hover_text(tr("Change the selected text (or double-click it)"));
        if edit_text.clicked() {
            self.edit_text(texts[0]);
        }
        let convert = ui
            .add_enabled(
                !texts.is_empty(),
                egui::Button::new(tr("Convert Text to Outlines"))
                    .shortcut_text(ui.ctx().format_shortcut(&shortcut(CTRL_SHIFT, Key::O))),
            )
            .on_hover_text(tr(
                "Turn the selected text into plain paths (no longer editable as text)",
            ));
        if convert.clicked() {
            self.editor.convert_text_to_outlines();
        }
        ui.separator();
        if item(
            ui,
            tr("Flip Horizontal"),
            Some(shortcut(NONE, Key::H)),
            selected,
        ) {
            self.editor.flip(true);
        }
        if item(
            ui,
            tr("Flip Vertical"),
            Some(shortcut(NONE, Key::V)),
            selected,
        ) {
            self.editor.flip(false);
        }
        if item(
            ui,
            tr("Rotate 90° Clockwise"),
            Some(shortcut(CTRL, Key::R)),
            selected,
        ) {
            self.editor.rotate(90.0);
        }
        if item(
            ui,
            tr("Rotate 90° Counter-clockwise"),
            Some(shortcut(CTRL_SHIFT, Key::R)),
            selected,
        ) {
            self.editor.rotate(-90.0);
        }
        if item(ui, tr("Rotate 180°"), None, selected) {
            self.editor.rotate(180.0);
        }
        if item(ui, tr("Rotate..."), None, selected) {
            self.dialog = Some(Dialog::Rotate(RotateDialog::default()));
        }
    }

    fn tool_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for tool in Tool::ALL {
                if ui
                    .selectable_label(self.canvas.tool == tool, tr(tool.english_label()))
                    .clicked()
                {
                    self.canvas.set_tool(tool, &mut self.editor);
                }
            }
            ui.separator();
            // The selected shape's own line type/colors; with nothing
            // selected, what the next new shape gets.
            let first = self.editor.selected_shapes().next().cloned();
            let (mut line_type, line, fill) = match &first {
                Some(shape) => (shape.line_type, shape.line_color, shape.fill_color),
                None => (
                    self.editor.defaults.line_type,
                    self.editor.defaults.line_color,
                    self.editor.defaults.fill_color,
                ),
            };
            ui.label(tr("Line type: "));
            let before = line_type;
            egui::ComboBox::from_id_salt("line-type")
                .selected_text(line_type.label())
                .show_ui(ui, |ui| {
                    for option in [
                        LineType::Cut,
                        LineType::Score,
                        LineType::Draw,
                        LineType::NoCut,
                    ] {
                        ui.selectable_value(&mut line_type, option, option.label());
                    }
                });
            if line_type != before {
                self.editor.set_line_type(line_type);
            }
            ui.separator();
            ui.label(tr("Fill: "));
            if let Some(color) = color_button(ui, fill) {
                self.editor.set_fill_color(color);
            }
            ui.label(tr("Line color: "));
            if let Some(color) = color_button(ui, line) {
                self.editor.set_line_color(color);
            }
            ui.separator();
            let count = self.editor.selection.len();
            let tips = [
                (
                    BooleanOp::Weld,
                    tr_noop("Merge the selected shapes into one"),
                ),
                (
                    BooleanOp::Subtract,
                    tr_noop("Cut every shape above the bottom-most one out of it"),
                ),
                (
                    BooleanOp::Intersect,
                    tr_noop("Keep only the area where all selected shapes overlap"),
                ),
                (
                    BooleanOp::Exclude,
                    tr_noop("Keep everything except where the shapes overlap"),
                ),
            ];
            for (op, tip) in tips {
                if ui
                    .add_enabled(count >= 2, egui::Button::new(op.label()))
                    .on_hover_text(tr(tip))
                    .clicked()
                {
                    let outcome = self.editor.apply_boolean(op);
                    self.report_outcome(&op.label(), outcome);
                }
            }
            let fragment = ui
                .add_enabled(count >= 2, egui::Button::new(tr("Fragment")))
                .on_hover_text(tr(
                    "Split the selected shapes into separate pieces along every overlap",
                ));
            if fragment.clicked() {
                let outcome = self.editor.apply_fragment();
                self.report_outcome(&tr("Fragment"), outcome);
            }
            let offset = ui
                .add_enabled(count >= 1, egui::Button::new(tr("Offset...")))
                .on_hover_text(tr(
                    "Add an outline around (or inside) the selection, e.g. a sticker border",
                ));
            if offset.clicked() {
                self.dialog = Some(Dialog::Offset(OffsetDialog::default()));
            }
        });
    }

    fn shape_options_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let tool = self.canvas.tool;
            let rects = if tool == Tool::Select {
                self.rects_selected()
            } else {
                Vec::new()
            };
            let mut any = false;
            if tool == Tool::Rect || !rects.is_empty() {
                any = true;
                ui.label(tr("Corner radius: "));
                // The selected rectangle's own radius, else the one for new ones.
                let mut value = rects
                    .first()
                    .copied()
                    .unwrap_or(self.canvas.options.corner_radius);
                let response = ui
                    .add(
                        egui::DragValue::new(&mut value)
                            .range(0.0..=500.0)
                            .speed(0.1)
                            .fixed_decimals(1)
                            .suffix(" mm"),
                    )
                    .on_hover_text(tr(
                        "Rounded corners for new rectangles, and for the selected ones",
                    ));
                if response.changed() {
                    if rects.is_empty() {
                        self.canvas.options.corner_radius = value;
                    } else {
                        self.editor.set_corner_radius(value);
                    }
                }
            }
            if tool == Tool::Polygon {
                any = true;
                ui.label(tr("Sides: "));
                ui.add(
                    egui::DragValue::new(&mut self.canvas.options.polygon_sides)
                        .range(MIN_SIDES..=MAX_SIDES),
                );
            }
            if tool == Tool::Star {
                any = true;
                ui.label(tr("Points: "));
                ui.add(
                    egui::DragValue::new(&mut self.canvas.options.star_points)
                        .range(MIN_POINTS..=MAX_POINTS),
                );
                ui.label(tr("Inner radius: "));
                let mut percent = (self.canvas.options.star_inner_ratio * 100.0).round() as i32;
                let response = ui
                    .add(
                        egui::DragValue::new(&mut percent)
                            .range(5..=95)
                            .suffix(" %"),
                    )
                    .on_hover_text(tr(
                        "Inner radius as a share of the outer one: small = spiky, large = blunt",
                    ));
                if response.changed() {
                    self.canvas.options.star_inner_ratio = percent as f64 / 100.0;
                }
            }
            if !any {
                ui.add_enabled(
                    false,
                    egui::Label::new(tr("No options for this tool or selection.")),
                );
            }
        });
    }

    fn side_panel(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading(tr("Transform"));
            self.transform_panel(ui);
            ui.separator();
            ui.heading(tr("Page"));
            self.page_panel(ui);
            ui.separator();
            ui.heading(tr("Materials"));
            for (index, preset) in self.presets.iter().enumerate() {
                let label = tr_args(
                    "{name}  (depth {depth}, force {force}, speed {speed})",
                    &[
                        ("name", &preset.name),
                        ("depth", &preset.blade_depth.to_string()),
                        ("force", &preset.force.to_string()),
                        ("speed", &preset.speed.to_string()),
                    ],
                );
                if ui
                    .selectable_label(self.active_preset == index, label)
                    .clicked()
                {
                    self.active_preset = index;
                }
            }
        });
    }

    fn transform_panel(&mut self, ui: &mut Ui) {
        let rect = self.editor.selection_rect();
        ui.add_enabled_ui(rect.is_some(), |ui| {
            let current = rect.unwrap_or(Rect::ZERO);
            let mut values = [current.x0, current.y0, current.width(), current.height()];
            let mut edited = None;
            egui::Grid::new("transform")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    for (index, label) in
                        ["X".to_string(), "Y".to_string(), tr("Width"), tr("Height")]
                            .into_iter()
                            .enumerate()
                    {
                        ui.label(label);
                        let range = if index < 2 {
                            -10000.0..=10000.0
                        } else {
                            0.0..=10000.0
                        };
                        let response = ui.add(
                            egui::DragValue::new(&mut values[index])
                                .range(range)
                                .speed(0.1)
                                .fixed_decimals(2)
                                .suffix(" mm"),
                        );
                        if response.changed() {
                            edited = Some(index);
                        }
                        ui.end_row();
                    }
                });
            ui.checkbox(&mut self.keep_proportions, tr("Keep proportions"));
            let Some(index) = edited else { return };
            // From the exact current rect, changing only the edited field:
            // reading back all four rounded fields would resize on a move.
            let (mut width, mut height) = (current.width(), current.height());
            let target = match index {
                0 | 1 => Rect::from_origin_size(Point::new(values[0], values[1]), (width, height)),
                _ => {
                    let value = values[index];
                    if value <= 0.0 || width <= 0.0 || height <= 0.0 {
                        return;
                    }
                    if index == 2 {
                        height = if self.keep_proportions {
                            height * value / width
                        } else {
                            height
                        };
                        width = value;
                    } else {
                        width = if self.keep_proportions {
                            width * value / height
                        } else {
                            width
                        };
                        height = value;
                    }
                    Rect::from_origin_size(current.origin(), (width, height))
                }
            };
            self.editor.set_selection_rect(target);
        });
    }

    fn page_panel(&mut self, ui: &mut Ui) {
        let mut changed = false;
        let media_type = self.media_type;
        egui::ComboBox::from_id_salt("media-type")
            .selected_text(if media_type == MediaType::Mat {
                tr("Mat")
            } else {
                tr("Roll")
            })
            .show_ui(ui, |ui| {
                changed |= ui
                    .selectable_value(&mut self.media_type, MediaType::Mat, tr("Mat"))
                    .changed();
                changed |= ui
                    .selectable_value(&mut self.media_type, MediaType::Roll, tr("Roll"))
                    .changed();
            });
        let media = &mut self.editor.document.media;
        match self.media_type {
            MediaType::Mat => {
                let current = media.mat_preset().unwrap_or(MAT_SIZES_MM[0].0);
                let mut chosen = current;
                egui::ComboBox::from_id_salt("mat-preset")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for (name, _, _) in MAT_SIZES_MM {
                            ui.selectable_value(&mut chosen, name, name);
                        }
                    });
                if changed || chosen != current || media.mat_preset().is_none() {
                    let (_, width, height) = MAT_SIZES_MM
                        .iter()
                        .find(|(name, _, _)| *name == chosen)
                        .copied()
                        .unwrap();
                    if (media.width_mm, media.height_mm) != (width, height) {
                        media.width_mm = width;
                        media.height_mm = height;
                        changed = true;
                    }
                }
            }
            MediaType::Roll => {
                egui::Grid::new("roll")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(tr("Width (max 305mm)"));
                        ui.add(
                            egui::DragValue::new(&mut self.roll_width)
                                .range(10.0..=ROLL_MAX_WIDTH_MM)
                                .speed(0.5)
                                .fixed_decimals(2)
                                .suffix(" mm"),
                        );
                        ui.end_row();
                        ui.label(tr("Length"));
                        ui.add(
                            egui::DragValue::new(&mut self.roll_length)
                                .range(10.0..=20000.0)
                                .speed(1.0)
                                .fixed_decimals(2)
                                .suffix(" mm"),
                        );
                        ui.end_row();
                    });
                if (media.width_mm, media.height_mm) != (self.roll_width, self.roll_length) {
                    media.width_mm = self.roll_width;
                    media.height_mm = self.roll_length;
                    changed = true;
                }
            }
        }
        ui.horizontal(|ui| {
            ui.label(tr("Material color"));
            if let Some(color) = color_button(ui, media.material_color) {
                media.material_color = color;
            }
        });
        if changed {
            self.canvas.fit_media();
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let now = Instant::now();
        if self.status.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.status = None;
        }
        let text = match &self.status {
            Some((text, _)) => text.clone(),
            None => self.canvas.tool.english_hint().map(tr).unwrap_or_default(),
        };
        ui.label(text);
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let keep = match &mut dialog {
            Dialog::Text {
                target,
                origin,
                dialog,
            } => match dialog.show(ctx) {
                Outcome::Open => true,
                Outcome::Cancel => false,
                Outcome::Accept((text, style)) => {
                    match target {
                        Some(id) => {
                            self.editor.set_text(*id, &text, style);
                        }
                        None => {
                            self.editor.add_text(*origin, &text, style);
                        }
                    }
                    false
                }
            },
            Dialog::Offset(dialog) => match dialog.show(ctx) {
                Outcome::Open => true,
                Outcome::Cancel => false,
                Outcome::Accept((distance, round)) => {
                    if self.editor.add_offset(distance, round).is_none() {
                        self.show_status(tr("Offset: nothing left -- the inward distance is larger than the shape."), STATUS_SHORT);
                    }
                    false
                }
            },
            Dialog::Smooth(dialog) => match dialog.show(ctx) {
                Outcome::Open => true,
                Outcome::Cancel => false,
                Outcome::Accept(tolerance) => {
                    if self.editor.smooth_selection(tolerance) == 0 {
                        self.show_status(tr("Smooth: only paths can be smoothed -- rectangles and ellipses already are."), STATUS_SHORT);
                    }
                    false
                }
            },
            Dialog::Rotate(dialog) => match dialog.show(ctx) {
                Outcome::Open => true,
                Outcome::Cancel => false,
                Outcome::Accept(degrees) => {
                    self.editor.rotate(degrees);
                    false
                }
            },
            Dialog::ImportImage(dialog) => match dialog.show(ctx) {
                Outcome::Open => true,
                Outcome::Cancel => false,
                Outcome::Accept(options) => {
                    self.import_traced_image(dialog, options);
                    false
                }
            },
            Dialog::CutPreview(preview) => preview.show(ctx, &self.presets),
            Dialog::SendToCutter(dialog) => dialog.show(ctx, &self.presets),
            Dialog::SaveChanges(pending) => {
                let choices = [tr("Save"), tr("Discard"), tr("Cancel")];
                match dialogs::question(
                    ctx,
                    "save-changes",
                    &tr("Unsaved changes"),
                    &tr("This project has unsaved changes. Save them first?"),
                    &choices,
                ) {
                    None => true,
                    Some(choice) => {
                        let pending = pending.clone();
                        self.dialog = None;
                        if choice == 1 || (choice == 0 && self.save()) {
                            self.run(pending);
                        }
                        return self.finish_dialog(None);
                    }
                }
            }
            Dialog::Recovery(entry) => {
                let name = entry
                    .original_path
                    .as_ref()
                    .map_or_else(|| tr("an untitled project"), |p| file_name(Path::new(p)));
                let when = format_time(entry.saved_at);
                let text = tr_args(
                    "Silhouette Studio Libre was not closed properly.\nRestore the unsaved changes to {name} from {when}?",
                    &[("name", &name), ("when", &when)],
                );
                let choices = [tr("Restore"), tr("Discard"), tr("Later")];
                match dialogs::question(
                    ctx,
                    "recovery",
                    &tr("Restore unsaved work?"),
                    &text,
                    &choices,
                ) {
                    None => true,
                    Some(choice) => {
                        let entry = entry.clone();
                        match choice {
                            0 => {
                                if self.restore_recovery(entry) {
                                    self.recoveries.clear();
                                }
                            }
                            1 => entry.discard(),
                            _ => {} // Later: keep it for the next start.
                        }
                        return self.finish_dialog(None);
                    }
                }
            }
            Dialog::Message { title, text } => !dialogs::message(ctx, "message", title, text),
        };
        if keep {
            self.finish_dialog(Some(dialog));
        }
    }

    /// Put a still-open dialog back, unless a new one replaced it.
    fn finish_dialog(&mut self, dialog: Option<Dialog>) {
        if self.dialog.is_none() {
            self.dialog = dialog;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.dialog.is_none()
            && let Some(entry) = self.recoveries.first().cloned()
        {
            self.recoveries.remove(0);
            self.dialog = Some(Dialog::Recovery(entry));
        }
        // Closing the window: ask about unsaved changes first.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request(Pending::Quit);
        }
        if self.quitting {
            // Closed on purpose: whatever wasn't saved was let go.
            self.recovery.discard();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.last_autosave.elapsed() >= AUTOSAVE_INTERVAL {
            self.autosave();
        }
        ctx.request_repaint_after(AUTOSAVE_INTERVAL.saturating_sub(self.last_autosave.elapsed()));

        self.handle_shortcuts(&ctx);

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("tools").show(ui, |ui| self.tool_bar(ui));
        egui::Panel::top("shape-options").show(ui, |ui| self.shape_options_bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        egui::Panel::right("panels")
            .resizable(true)
            .default_size(250.0)
            .show(ui, |ui| self.side_panel(ui));
        let mut requests = Vec::new();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                requests = self.canvas.ui(ui, &mut self.editor);
            });
        for request in requests {
            match request {
                CanvasRequest::AddText(origin) => self.add_text_at(origin),
                CanvasRequest::EditText(id) => self.edit_text(id),
            }
        }
        self.dialogs(&ctx);

        let title = self.window_title();
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn on_exit(&mut self) {
        if self.quitting {
            self.recovery.discard();
        }
    }
}

/// A color swatch that opens a picker with alpha ("no fill" is alpha 0).
/// Returns the new color when it changed.
fn color_button(ui: &mut Ui, color: Rgba) -> Option<Rgba> {
    let mut value = color32(color);
    let response = egui::color_picker::color_edit_button_srgba(
        ui,
        &mut value,
        egui::color_picker::Alpha::OnlyBlend,
    );
    if !response.changed() {
        return None;
    }
    let [r, g, b, a] = value.to_srgba_unmultiplied();
    Some(Rgba { r, g, b, a })
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// "YYYY-MM-DD HH:MM" in local time.
fn format_time(seconds: f64) -> String {
    let secs = seconds as libc_time::TimeT;
    libc_time::local(secs)
}

mod libc_time {
    pub type TimeT = i64;

    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: i64,
        tm_zone: *const std::ffi::c_char,
    }

    unsafe extern "C" {
        fn localtime_r(time: *const TimeT, result: *mut Tm) -> *mut Tm;
    }

    pub fn local(time: TimeT) -> String {
        let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
        // SAFETY: localtime_r only writes to the struct we pass.
        let ok = unsafe { !localtime_r(&time, tm.as_mut_ptr()).is_null() };
        if !ok {
            return String::new();
        }
        // SAFETY: initialised by localtime_r above.
        let tm = unsafe { tm.assume_init() };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min
        )
    }
}
