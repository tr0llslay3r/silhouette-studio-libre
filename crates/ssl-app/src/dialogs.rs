//! Modal dialogs: text, offset, smooth, rotate, image import (with a live
//! trace preview), questions and messages.

use egui::{Color32, Id, Key, Modal, Pos2, Rect, Sense, Stroke, TextureHandle, Ui, Vec2};
use kurbo::BezPath;
use ssl_core::i18n::tr;
use ssl_core::shape::TextStyle;
use ssl_core::tracing::{
    MAX_TRACE_SIDE_PX, SourceImage, TraceOptions, has_transparency, trace_image,
};

use crate::render::{ViewTransform, stroke_path};

pub enum Outcome<T> {
    Open,
    Accept(T),
    Cancel,
}

/// OK/Cancel at the bottom of a dialog; Enter and Escape work too (unless
/// `enter_ok` is false, e.g. in a multi-line text field).
fn buttons(
    ui: &mut Ui,
    ok_enabled: bool,
    ok_tooltip: Option<String>,
    enter_ok: bool,
) -> Option<bool> {
    let mut result = None;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let ok = ui.add_enabled(
            ok_enabled,
            egui::Button::new(tr("OK")).min_size(Vec2::new(80.0, 0.0)),
        );
        let ok = match ok_tooltip {
            Some(tip) if !ok_enabled => ok.on_disabled_hover_text(tip),
            _ => ok,
        };
        if ok.clicked() {
            result = Some(true);
        }
        if ui
            .add(egui::Button::new(tr("Cancel")).min_size(Vec2::new(80.0, 0.0)))
            .clicked()
        {
            result = Some(false);
        }
    });
    let (enter, escape) = ui.input(|i| {
        (
            i.key_pressed(Key::Enter) && (enter_ok || i.modifiers.command),
            i.key_pressed(Key::Escape),
        )
    });
    if enter && ok_enabled {
        result = Some(true);
    }
    if escape {
        result = Some(false);
    }
    result
}

fn outcome<T>(choice: Option<bool>, value: impl FnOnce() -> T) -> Outcome<T> {
    match choice {
        Some(true) => Outcome::Accept(value()),
        Some(false) => Outcome::Cancel,
        None => Outcome::Open,
    }
}

// -- text --------------------------------------------------------------------------------

pub const DEFAULT_TEXT_HEIGHT_MM: f64 = 20.0;

/// Text entry and editing: content (several lines allowed), font, height
/// in mm, bold/italic.
pub struct TextDialog {
    editing: bool,
    pub text: String,
    family: String,
    height_mm: f64,
    bold: bool,
    italic: bool,
    families: Vec<String>,
    focused: bool,
}

impl TextDialog {
    pub fn new(text: &str, style: Option<&TextStyle>) -> Self {
        let families = ssl_core::text::families();
        let family = style.map_or_else(
            || ssl_core::text::resolved_family(ssl_core::text::DEFAULT_FAMILY),
            |s| s.family.clone(),
        );
        TextDialog {
            editing: !text.is_empty(),
            text: text.to_string(),
            family,
            height_mm: style.map_or(DEFAULT_TEXT_HEIGHT_MM, |s| s.height_mm),
            bold: style.is_some_and(|s| s.bold),
            italic: style.is_some_and(|s| s.italic),
            families,
            focused: false,
        }
    }

    /// (text, style) once accepted with some text.
    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<(String, TextStyle)> {
        let response = Modal::new(Id::new("text-dialog")).show(ctx, |ui| {
            ui.heading(if self.editing {
                tr("Edit text")
            } else {
                tr("Add text")
            });
            ui.add_space(6.0);
            egui::Grid::new("text-form")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label(tr("Text"));
                    let edit = ui.add(
                        egui::TextEdit::multiline(&mut self.text)
                            .desired_rows(4)
                            .desired_width(320.0),
                    );
                    if !self.focused {
                        edit.request_focus();
                        self.focused = true;
                    }
                    ui.end_row();
                    ui.label(tr("Font"));
                    egui::ComboBox::from_id_salt("text-font")
                        .width(320.0)
                        .selected_text(&self.family)
                        .height(400.0)
                        .show_ui(ui, |ui| {
                            for family in &self.families {
                                ui.selectable_value(&mut self.family, family.clone(), family);
                            }
                        });
                    ui.end_row();
                    ui.label(tr("Height"));
                    ui.add(
                        egui::DragValue::new(&mut self.height_mm)
                            .range(1.0..=1000.0)
                            .speed(0.1)
                            .suffix(" mm")
                            .max_decimals(2),
                    );
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.bold, tr("Bold"));
                        ui.checkbox(&mut self.italic, tr("Italic"));
                    });
                    ui.end_row();
                });
            buttons(ui, true, None, false)
        });
        let choice = response.inner;
        if matches!(choice, Some(true)) && self.text.trim().is_empty() {
            return Outcome::Cancel;
        }
        outcome(choice, || {
            (
                self.text.clone(),
                TextStyle {
                    family: self.family.clone(),
                    height_mm: self.height_mm,
                    bold: self.bold,
                    italic: self.italic,
                },
            )
        })
    }
}

// -- offset / smooth / rotate ---------------------------------------------------------------

pub struct OffsetDialog {
    distance: f64,
    outward: bool,
    round: bool,
}

impl Default for OffsetDialog {
    fn default() -> Self {
        OffsetDialog {
            distance: 3.0,
            outward: true,
            round: true,
        }
    }
}

impl OffsetDialog {
    /// (signed distance, round corners).
    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<(f64, bool)> {
        let choice = Modal::new(Id::new("offset-dialog"))
            .show(ctx, |ui| {
                ui.heading(tr("Offset"));
                ui.add_space(6.0);
                egui::Grid::new("offset-form")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(tr("Distance"));
                        ui.add(
                            egui::DragValue::new(&mut self.distance)
                                .range(0.1..=200.0)
                                .speed(0.1)
                                .fixed_decimals(1)
                                .suffix(" mm"),
                        );
                        ui.end_row();
                        ui.label(tr("Direction"));
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.outward, true, tr("Outward"));
                            ui.selectable_value(&mut self.outward, false, tr("Inward"));
                        });
                        ui.end_row();
                        ui.label(tr("Corners"));
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.round, true, tr("Round"));
                            ui.selectable_value(&mut self.round, false, tr("Sharp"));
                        });
                        ui.end_row();
                    });
                buttons(ui, true, None, true)
            })
            .inner;
        outcome(choice, || {
            (
                if self.outward {
                    self.distance
                } else {
                    -self.distance
                },
                self.round,
            )
        })
    }
}

pub struct SmoothDialog {
    tolerance: f64,
}

impl Default for SmoothDialog {
    fn default() -> Self {
        SmoothDialog { tolerance: 0.3 }
    }
}

impl SmoothDialog {
    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<f64> {
        let choice = Modal::new(Id::new("smooth-dialog"))
            .show(ctx, |ui| {
                ui.heading(tr("Smooth"));
                ui.add_space(6.0);
                ui.label(tr("How far the smooth curve may stray from the current outline.\nLarger = smoother, fewer nodes."));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Tolerance"));
                    ui.add(egui::DragValue::new(&mut self.tolerance).range(0.01..=10.0).speed(0.01).fixed_decimals(2).suffix(" mm"));
                });
                buttons(ui, true, None, true)
            })
            .inner;
        outcome(choice, || self.tolerance)
    }
}

pub struct RotateDialog {
    degrees: f64,
}

impl Default for RotateDialog {
    fn default() -> Self {
        RotateDialog { degrees: 15.0 }
    }
}

impl RotateDialog {
    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<f64> {
        let choice = Modal::new(Id::new("rotate-dialog"))
            .show(ctx, |ui| {
                ui.heading(tr("Rotate"));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(tr("Angle (degrees, clockwise):"));
                    ui.add(
                        egui::DragValue::new(&mut self.degrees)
                            .range(-360.0..=360.0)
                            .speed(0.5)
                            .max_decimals(2),
                    );
                });
                buttons(ui, true, None, true)
            })
            .inner;
        outcome(choice, || self.degrees)
    }
}

// -- image import ------------------------------------------------------------------------------

const PREVIEW_SIDE_PX: u32 = 420;
const CHECKER_PX: f32 = 10.0;
const CONTOUR_COLOR: Color32 = Color32::from_rgb(0xe7, 0x4c, 0x3c);

/// Trace options with a live preview of the resulting cut contour. The
/// preview traces a scaled-down copy so the controls stay responsive; the
/// real trace runs on the full image once accepted.
pub struct ImportImageDialog {
    pub image: SourceImage,
    preview: image::RgbaImage,
    transparent: bool,
    options: TraceOptions,
    traced_with: Option<TraceOptions>,
    contour: BezPath,
    texture: Option<TextureHandle>,
}

impl ImportImageDialog {
    pub fn new(image: SourceImage) -> Self {
        let (w, h) = image.pixels.dimensions();
        let preview = if w.max(h) > PREVIEW_SIDE_PX {
            let scale = PREVIEW_SIDE_PX as f64 / w.max(h) as f64;
            image::imageops::resize(
                &image.pixels,
                ((w as f64 * scale).round() as u32).max(1),
                ((h as f64 * scale).round() as u32).max(1),
                image::imageops::FilterType::Triangle,
            )
        } else {
            image.pixels.clone()
        };
        ImportImageDialog {
            transparent: has_transparency(&image.pixels),
            image,
            preview,
            options: TraceOptions::default(),
            traced_with: None,
            contour: BezPath::new(),
            texture: None,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Outcome<TraceOptions> {
        if self.traced_with != Some(self.options) {
            // Speck size is in full-image pixels; scaled to the preview copy.
            let scale = self.preview.width() as f64 / self.image.pixels.width() as f64;
            let mut options = self.options;
            options.speck_area_px = (options.speck_area_px as f64 * scale * scale).round() as u32;
            self.contour = trace_image(&self.preview, &options, MAX_TRACE_SIDE_PX);
            self.traced_with = Some(self.options);
        }
        let texture = self
            .texture
            .get_or_insert_with(|| {
                let size = [
                    self.preview.width() as usize,
                    self.preview.height() as usize,
                ];
                let pixels = egui::ColorImage::from_rgba_unmultiplied(size, self.preview.as_raw());
                ctx.load_texture("import-preview", pixels, egui::TextureOptions::LINEAR)
            })
            .clone();
        let empty = ssl_core::geom::path::is_empty(&self.contour);
        let choice = Modal::new(Id::new("import-image-dialog"))
            .show(ctx, |ui| {
                ui.heading(tr("Import image"));
                ui.add_space(6.0);
                ui.label(if self.transparent {
                    tr("Transparency detected: tracing the outline of the visible part.")
                } else {
                    tr("No transparency: tracing the dark areas. Adjust the threshold if needed.")
                });
                ui.add_space(6.0);
                let size = Vec2::new(self.preview.width() as f32, self.preview.height() as f32);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let painter = ui.painter_at(rect);
                if self.transparent {
                    paint_checkerboard(&painter, rect);
                } else {
                    painter.rect_filled(rect, 0.0, Color32::WHITE);
                }
                painter.image(
                    texture.id(),
                    rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                let mut shapes = Vec::new();
                let view = ViewTransform {
                    origin: rect.min,
                    pixels_per_mm: 1.0,
                };
                stroke_path(
                    &mut shapes,
                    &self.contour,
                    &view,
                    Stroke::new(2.0, CONTOUR_COLOR),
                    None,
                );
                painter.extend(shapes);
                ui.add_space(6.0);
                egui::Grid::new("import-form")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(if self.transparent {
                            tr("Opacity threshold")
                        } else {
                            tr("Brightness threshold")
                        });
                        ui.add(egui::Slider::new(&mut self.options.threshold, 1..=254));
                        ui.end_row();
                        if !self.transparent {
                            ui.label("");
                            ui.checkbox(&mut self.options.invert, tr("Trace light areas instead"));
                            ui.end_row();
                        }
                        ui.label("");
                        ui.checkbox(
                            &mut self.options.outer_edge_only,
                            tr("Outer edge only (no inner holes or details)"),
                        );
                        ui.end_row();
                        ui.label(tr("Ignore specks below"));
                        ui.add(
                            egui::DragValue::new(&mut self.options.speck_area_px)
                                .range(0..=10000)
                                .suffix(" px"),
                        );
                        ui.end_row();
                    });
                buttons(
                    ui,
                    !empty,
                    Some(tr("Nothing to trace with these settings")),
                    true,
                )
            })
            .inner;
        outcome(choice, || self.options)
    }
}

fn paint_checkerboard(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect, 0.0, Color32::WHITE);
    let dark = Color32::from_gray(220);
    let (cols, rows) = (
        (rect.width() / CHECKER_PX).ceil() as i32,
        (rect.height() / CHECKER_PX).ceil() as i32,
    );
    for row in 0..rows {
        for col in 0..cols {
            if (row + col) % 2 == 1 {
                let min = rect.min + Vec2::new(col as f32 * CHECKER_PX, row as f32 * CHECKER_PX);
                painter.rect_filled(
                    Rect::from_min_size(min, Vec2::splat(CHECKER_PX)).intersect(rect),
                    0.0,
                    dark,
                );
            }
        }
    }
}

// -- questions and messages ---------------------------------------------------------------------

/// A message with up to three buttons; returns the index of the one
/// clicked (Escape: the last one).
pub fn question(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    text: &str,
    choices: &[String],
) -> Option<usize> {
    Modal::new(Id::new(id))
        .show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading(title);
            ui.add_space(6.0);
            ui.label(text);
            ui.add_space(10.0);
            let mut chosen = None;
            ui.horizontal(|ui| {
                for (index, choice) in choices.iter().enumerate() {
                    let button = ui.add(egui::Button::new(choice).min_size(Vec2::new(80.0, 0.0)));
                    if index == 0 && !ui.ctx().memory(|m| m.focused().is_some()) {
                        button.request_focus();
                    }
                    if button.clicked() {
                        chosen = Some(index);
                    }
                }
            });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                chosen = Some(choices.len() - 1);
            }
            chosen
        })
        .inner
}

pub fn message(ctx: &egui::Context, id: &str, title: &str, text: &str) -> bool {
    question(ctx, id, title, text, &[tr("OK")]).is_some()
}
