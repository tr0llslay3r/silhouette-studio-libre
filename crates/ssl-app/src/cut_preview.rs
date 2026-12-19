//! Cut preview: plays back the cut job on the media -- which line is cut
//! when, in which direction, where the knife travels in between -- with
//! the job's length and an estimated duration.

use std::time::Instant;

use egui::{Color32, FontId, Id, Modal, Pos2, Sense, Shape as EShape, Stroke, Ui, Vec2};
use kurbo::{Point, Rect};
use ssl_core::cut::plan::{CutPlan, LINE_TYPE_ORDER, plan_cut};
use ssl_core::document::Document;
use ssl_core::i18n::{tr, tr_args};
use ssl_core::materials::MaterialPreset;
use ssl_core::media::Media;
use ssl_core::{LineType, Shape};

use crate::canvas::{BACKGROUND, MatView, paint_media, text_shape};
use crate::render::{ViewTransform, color32, stroke_polyline};

pub fn line_type_color(line_type: LineType) -> Color32 {
    match line_type {
        LineType::Cut => Color32::from_rgb(214, 40, 40),
        LineType::Score => Color32::from_rgb(31, 119, 180),
        LineType::Draw => Color32::from_rgb(42, 157, 143),
        LineType::NoCut => Color32::GRAY,
    }
}

const TRAVEL_COLOR: Color32 = Color32::from_rgb(120, 120, 120);
const GHOST_COLOR: Color32 = Color32::from_rgb(160, 160, 160);
const KNIFE_COLOR: Color32 = Color32::from_rgb(255, 170, 0);
/// Above this many strokes, numbering every start point is just noise.
pub const MAX_LABELLED_STROKES: usize = 150;
pub const PLAYBACK_SPEEDS: [u32; 7] = [1, 2, 5, 10, 20, 50, 100];
const DEFAULT_PLAYBACK_SPEED: u32 = 10;

pub fn format_duration(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    let (hours, minutes) = (minutes / 60, minutes % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02} h")
    } else if minutes > 0 {
        format!("{minutes}:{seconds:02} min")
    } else {
        format!("{seconds} s")
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MoveKind {
    Travel,
    Stroke(LineType),
}

/// The whole job as one sequence of moves -- travel, stroke, travel, ...,
/// travel home -- measured along the distance the tool covers, so a
/// position on the timeline is a distance in mm.
pub struct Timeline {
    pub moves: Vec<(MoveKind, Vec<Point>)>,
    /// Distance at which each move begins.
    starts: Vec<f64>,
    /// Cumulative length within each move.
    lengths: Vec<Vec<f64>>,
    pub total: f64,
}

impl Timeline {
    pub fn new(plan: &CutPlan) -> Self {
        let travel = plan.travel_moves();
        let mut moves = Vec::new();
        for (index, stroke) in plan.strokes.iter().enumerate() {
            moves.push((MoveKind::Travel, vec![travel[index].0, travel[index].1]));
            moves.push((MoveKind::Stroke(stroke.line_type), stroke.points.clone()));
        }
        if let Some(home) = travel.last().filter(|_| !plan.strokes.is_empty()) {
            moves.push((MoveKind::Travel, vec![home.0, home.1]));
        }
        let mut starts = Vec::new();
        let mut lengths = Vec::new();
        let mut total = 0.0;
        for (_, points) in &moves {
            starts.push(total);
            let mut cumulative = vec![0.0];
            for pair in points.windows(2) {
                cumulative.push(cumulative.last().unwrap() + (pair[1] - pair[0]).hypot());
            }
            total += cumulative.last().unwrap();
            lengths.push(cumulative);
        }
        Timeline {
            moves,
            starts,
            lengths,
            total,
        }
    }

    /// (index of the move in progress, its points covered so far, tool
    /// position) at `distance` along the job.
    pub fn locate(&self, distance: f64) -> (usize, Vec<Point>, Point) {
        if self.moves.is_empty() {
            return (0, Vec::new(), Point::ZERO);
        }
        let distance = distance.clamp(0.0, self.total);
        let mut index = self
            .starts
            .partition_point(|s| *s <= distance)
            .saturating_sub(1);
        // Skip zero-length moves sitting at this distance.
        while index + 1 < self.moves.len()
            && self.starts[index + 1] <= distance
            && *self.lengths[index].last().unwrap() == 0.0
        {
            index += 1;
        }
        let points = &self.moves[index].1;
        let cumulative = &self.lengths[index];
        let along = distance - self.starts[index];
        let k = cumulative
            .partition_point(|c| *c <= along)
            .saturating_sub(1);
        if k + 1 >= points.len() {
            return (index, points.clone(), *points.last().unwrap());
        }
        let (a, b) = (points[k], points[k + 1]);
        let span = cumulative[k + 1] - cumulative[k];
        let t = if span > 0.0 {
            (along - cumulative[k]) / span
        } else {
            0.0
        };
        let position = a.lerp(b, t);
        let mut partial = points[..=k].to_vec();
        partial.push(position);
        (index, partial, position)
    }
}

pub struct CutPreview {
    plan: CutPlan,
    timeline: Timeline,
    media: Media,
    ghosts: Vec<Shape>,
    frame: Rect,
    distance: f64,
    playing: bool,
    last_tick: Option<Instant>,
    speed: u32,
    preset: usize,
    show_markers: bool,
    mat: MatView,
}

impl CutPreview {
    pub fn new(
        document: &Document,
        presets: &[MaterialPreset],
        preset: usize,
        mat: &MatView,
    ) -> Self {
        let media_rect = document.media.rect();
        let plan = plan_cut(&document.shapes, Some(media_rect), Point::ZERO);
        // The media plus anything sticking out of it.
        let mut frame = media_rect;
        for stroke in &plan.strokes {
            for p in &stroke.points {
                frame = frame.union_pt(*p);
            }
        }
        CutPreview {
            timeline: Timeline::new(&plan),
            plan,
            media: document.media.clone(),
            ghosts: document.shapes.clone(),
            frame,
            distance: 0.0,
            playing: false,
            last_tick: None,
            speed: DEFAULT_PLAYBACK_SPEED,
            preset: preset.min(presets.len().saturating_sub(1)),
            show_markers: true,
            mat: mat.clone(),
        }
    }

    fn speed_and_passes(&self, presets: &[MaterialPreset]) -> (f64, u32) {
        presets
            .get(self.preset)
            .map_or((5.0, 1), |p| (p.speed as f64, p.passes))
    }

    fn estimated_seconds(&self, presets: &[MaterialPreset]) -> f64 {
        let (speed, passes) = self.speed_and_passes(presets);
        self.plan.estimated_seconds(speed, passes)
    }

    fn toggle_play(&mut self) {
        if self.playing {
            self.playing = false;
        } else {
            if self.distance >= self.timeline.total {
                self.distance = 0.0;
            }
            self.playing = true;
            self.last_tick = None;
        }
    }

    /// Returns whether the dialog stays open.
    pub fn show(&mut self, ctx: &egui::Context, presets: &[MaterialPreset]) -> bool {
        if self.playing {
            let now = Instant::now();
            if let Some(last) = self.last_tick {
                // "speed ×" the estimated real time, travel and cutting alike.
                let mm_per_second = self.timeline.total / self.estimated_seconds(presets).max(1e-6)
                    * self.speed as f64;
                self.distance = (self.distance + mm_per_second * (now - last).as_secs_f64())
                    .min(self.timeline.total);
                if self.distance >= self.timeline.total {
                    self.playing = false;
                }
            }
            self.last_tick = Some(now);
            ctx.request_repaint();
        }
        let screen = ctx.content_rect();
        let size = Vec2::new(
            (screen.width() * 0.85).min(1000.0),
            (screen.height() * 0.85).min(720.0),
        );
        let response = Modal::new(Id::new("cut-preview")).show(ctx, |ui| {
            ui.set_width(size.x);
            ui.heading(tr("Cut preview"));
            ui.add_space(6.0);
            let side_width = 260.0;
            let view_size = Vec2::new(size.x - side_width - 16.0, size.y - 110.0);
            ui.horizontal_top(|ui| {
                self.preview(ui, view_size);
                ui.vertical(|ui| {
                    ui.set_width(side_width);
                    self.side(ui, presets);
                });
            });
            ui.add_space(6.0);
            let has_job = !self.plan.strokes.is_empty();
            ui.add_enabled_ui(has_job, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .button(if self.playing {
                            tr("Pause")
                        } else {
                            tr("Play")
                        })
                        .clicked()
                    {
                        self.toggle_play();
                    }
                    if ui.button(tr("Restart")).clicked() {
                        self.distance = 0.0;
                        if !self.playing {
                            self.toggle_play();
                        }
                    }
                    let mut distance = self.distance;
                    ui.spacing_mut().slider_width = (size.x - 300.0).max(100.0);
                    let slider = ui.add(
                        egui::Slider::new(&mut distance, 0.0..=self.timeline.total.max(1e-9))
                            .show_value(false),
                    );
                    if slider.changed() {
                        self.distance = distance;
                    }
                    egui::ComboBox::from_id_salt("playback-speed")
                        .selected_text(format!("{}×", self.speed))
                        .show_ui(ui, |ui| {
                            for speed in PLAYBACK_SPEEDS {
                                ui.selectable_value(&mut self.speed, speed, format!("{speed}×"));
                            }
                        })
                        .response
                        .on_hover_text(tr(
                            "Playback speed, relative to the estimated real cutting time",
                        ));
                });
            });
            ui.add_space(6.0);
            let close =
                ui.button(tr("Close")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            if ui.input(|i| i.key_pressed(egui::Key::Space)) && has_job {
                self.toggle_play();
            }
            close
        });
        !(response.inner || response.should_close())
    }

    fn side(&mut self, ui: &mut Ui, presets: &[MaterialPreset]) {
        ui.horizontal(|ui| {
            ui.label(tr("Material"));
            let name = presets
                .get(self.preset)
                .map_or(String::new(), |p| p.name.clone());
            egui::ComboBox::from_id_salt("preview-material")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (index, preset) in presets.iter().enumerate() {
                        ui.selectable_value(&mut self.preset, index, &preset.name);
                    }
                });
        });
        ui.add_space(6.0);
        let plan = &self.plan;
        if plan.strokes.is_empty() {
            ui.label(egui::RichText::new(tr("Nothing to cut.")).strong());
            ui.label(tr("Shapes set to “No cut” are left out."));
        } else {
            let count = plan.strokes.len().to_string();
            rich_label(
                ui,
                &if plan.strokes.len() == 1 {
                    tr("<b>1</b> path")
                } else {
                    tr_args("<b>{count}</b> paths", &[("count", &count)])
                },
            );
            for (line_type, length) in plan.length_by_type() {
                ui.label(tr_args(
                    "{kind}: {length} cm",
                    &[
                        ("kind", &line_type.label()),
                        ("length", &format!("{:.1}", length / 10.0)),
                    ],
                ));
            }
            ui.label(tr_args(
                "Travel: {length} cm",
                &[("length", &format!("{:.1}", plan.travel_length() / 10.0))],
            ));
            let (speed, passes) = self.speed_and_passes(presets);
            let estimate = format_duration(self.estimated_seconds(presets));
            rich_label(
                ui,
                &tr_args(
                    "Estimated time: <b>about {duration}</b>",
                    &[("duration", &estimate)],
                ),
            );
            let passes_text = if passes > 1 {
                tr_args(", {passes} passes", &[("passes", &passes.to_string())])
            } else {
                String::new()
            };
            let speed_text = presets
                .get(self.preset)
                .map_or("?".to_string(), |_| format!("{speed}"));
            ui.label(
                egui::RichText::new(tr_args(
                    "at speed {speed}{passes}",
                    &[("speed", &speed_text), ("passes", &passes_text)],
                ))
                .small(),
            );
            if plan.outside_media > 0 {
                let warning = if plan.outside_media == 1 {
                    tr("1 path extends beyond the mat/roll and can't be cut completely.")
                } else {
                    tr_args(
                        "{count} paths extend beyond the mat/roll and can't be cut completely.",
                        &[("count", &plan.outside_media.to_string())],
                    )
                };
                ui.label(
                    egui::RichText::new(warning)
                        .strong()
                        .color(Color32::from_rgb(0xd6, 0x28, 0x28)),
                );
            }
        }
        ui.add_space(6.0);
        let labelled =
            !self.plan.strokes.is_empty() && self.plan.strokes.len() <= MAX_LABELLED_STROKES;
        ui.add_enabled(
            labelled,
            egui::Checkbox::new(&mut self.show_markers, tr("Show order and direction")),
        );
        ui.add_space(6.0);
        for line_type in LINE_TYPE_ORDER {
            legend_row(
                ui,
                Stroke::new(2.2, line_type_color(line_type)),
                false,
                &line_type.label(),
            );
        }
        legend_row(
            ui,
            Stroke::new(1.0, TRAVEL_COLOR),
            true,
            &tr("Travel (blade up)"),
        );
        ui.add_space(12.0);
        let (index, _, _) = self.timeline.locate(self.distance);
        let moves = &self.timeline.moves;
        let current_is_stroke = moves
            .get(index)
            .is_some_and(|(kind, _)| matches!(kind, MoveKind::Stroke(_)));
        let mut done = moves[..index.min(moves.len())]
            .iter()
            .filter(|(kind, _)| matches!(kind, MoveKind::Stroke(_)))
            .count();
        if current_is_stroke && self.distance >= self.timeline.total {
            done += 1;
        }
        let current = (done + usize::from(current_is_stroke)).min(self.plan.strokes.len());
        let total_seconds = self.estimated_seconds(presets);
        let elapsed = if self.timeline.total > 0.0 {
            total_seconds * self.distance / self.timeline.total
        } else {
            0.0
        };
        ui.label(tr_args(
            "Path {current} of {count} · {elapsed} of about {total}",
            &[
                ("current", &current.to_string()),
                ("count", &self.plan.strokes.len().to_string()),
                ("elapsed", &format_duration(elapsed)),
                ("total", &format_duration(total_seconds)),
            ],
        ));
    }

    fn preview(&self, ui: &mut Ui, size: Vec2) {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let pad = self.frame.width().max(self.frame.height()) * 0.04;
        let framed = self.frame.inflate(pad, pad);
        let ppm =
            (rect.width() as f64 / framed.width()).min(rect.height() as f64 / framed.height());
        let center = rect.center();
        let view = ViewTransform {
            origin: Pos2::new(
                center.x - (framed.center().x * ppm) as f32,
                center.y - (framed.center().y * ppm) as f32,
            ),
            pixels_per_mm: ppm,
        };
        let painter = ui.painter_at(rect);
        let mut out = vec![EShape::rect_filled(rect, 0.0, BACKGROUND)];
        paint_media(&mut out, &painter, &self.media, &self.mat, &view);
        let tolerance = view.flatten_tolerance_mm();
        let dashed = (vec![4.0], vec![3.0]);
        for shape in &self.ghosts {
            let polylines = ssl_core::geom::path::flatten(&shape.scene_path(), tolerance);
            let fill = shape
                .fill_color
                .with_alpha_f(shape.fill_color.alpha_f() * 0.35);
            if fill.a > 0 {
                let (vertices, indices) = crate::render::tessellate(&polylines, shape.fill_rule());
                out.push(EShape::mesh(crate::render::fill_mesh(
                    &vertices,
                    &indices,
                    kurbo::Vec2::ZERO,
                    &view,
                    color32(fill),
                )));
            }
            for (points, closed) in polylines {
                let screen = points.iter().map(|p| view.to_screen(*p)).collect();
                stroke_polyline(
                    &mut out,
                    screen,
                    closed,
                    Stroke::new(1.0, GHOST_COLOR),
                    Some(&dashed),
                );
            }
        }
        // Everything cut so far, and the travel so far.
        let (index, partial, position) = self.timeline.locate(self.distance);
        let travel_pattern = (vec![4.0], vec![4.0]);
        for (move_index, (kind, points)) in self.timeline.moves.iter().enumerate().take(index + 1) {
            let points = if move_index == index {
                &partial
            } else {
                points
            };
            if points.len() < 2 {
                continue;
            }
            let screen = points.iter().map(|p| view.to_screen(*p)).collect();
            match kind {
                MoveKind::Travel => stroke_polyline(
                    &mut out,
                    screen,
                    false,
                    Stroke::new(1.0, TRAVEL_COLOR),
                    Some(&travel_pattern),
                ),
                MoveKind::Stroke(line_type) => stroke_polyline(
                    &mut out,
                    screen,
                    false,
                    Stroke::new(2.2, line_type_color(*line_type)),
                    None,
                ),
            }
        }
        if self.show_markers && self.plan.strokes.len() <= MAX_LABELLED_STROKES {
            for stroke in &self.plan.strokes {
                self.start_marker(&mut out, &painter, &view, stroke);
            }
        }
        if !self.timeline.moves.is_empty() {
            let knife = view.to_screen(position);
            out.push(EShape::circle_filled(knife, 5.0, KNIFE_COLOR));
            out.push(EShape::circle_stroke(
                knife,
                5.0,
                Stroke::new(1.0, Color32::BLACK),
            ));
        }
        painter.extend(out);
    }

    /// Order number and a direction arrow at the stroke's start.
    fn start_marker(
        &self,
        out: &mut Vec<EShape>,
        painter: &egui::Painter,
        view: &ViewTransform,
        stroke: &ssl_core::cut::plan::Stroke,
    ) {
        let color = line_type_color(stroke.line_type);
        let start = stroke.start();
        let screen = view.to_screen(start);
        out.push(text_shape(
            painter,
            screen,
            egui::Align2::LEFT_TOP,
            stroke.order,
            FontId::proportional(11.0),
            color,
        ));
        // Direction: towards the first point a little way along.
        let mut target = stroke.points.get(1).copied().unwrap_or(start);
        for point in &stroke.points[1.min(stroke.points.len())..] {
            target = *point;
            if (*point - start).hypot() > 1.0 {
                break;
            }
        }
        let angle = (target.y - start.y).atan2(target.x - start.x) as f32;
        let rotate = |x: f32, y: f32| {
            screen
                + Vec2::new(
                    x * angle.cos() - y * angle.sin(),
                    x * angle.sin() + y * angle.cos(),
                )
        };
        out.push(EShape::convex_polygon(
            vec![rotate(9.0, 0.0), rotate(0.0, 4.5), rotate(0.0, -4.5)],
            color,
            Stroke::NONE,
        ));
    }
}

/// A line sample and its meaning.
fn legend_row(ui: &mut Ui, stroke: Stroke, dashed: bool, label: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(28.0, 14.0), Sense::hover());
        let points = [
            Pos2::new(rect.left(), rect.center().y),
            Pos2::new(rect.right(), rect.center().y),
        ];
        if dashed {
            ui.painter()
                .extend(EShape::dashed_line(&points, stroke, 4.0, 3.0));
        } else {
            ui.painter().line_segment(points, stroke);
        }
        ui.label(label);
    });
}

/// Text with <b>…</b> parts emphasised (the translations carry the markup
/// the Qt version rendered as rich text).
fn rich_label(ui: &mut Ui, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (index, part) in text.split("<b>").enumerate() {
            let (bold, rest) = if index == 0 {
                ("", part)
            } else {
                part.split_once("</b>").unwrap_or((part, ""))
            };
            if !bold.is_empty() {
                ui.label(egui::RichText::new(bold).strong());
            }
            if !rest.is_empty() {
                ui.label(rest);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssl_core::shape::Shape;

    #[test]
    fn durations() {
        assert_eq!(format_duration(0.4), "0 s");
        assert_eq!(format_duration(59.6), "1:00 min");
        assert_eq!(format_duration(3725.0), "1:02:05 h");
    }

    #[test]
    fn timeline_locates_along_travel_and_strokes() {
        let mut document = Document::new();
        document.add(Shape::rect(Rect::new(10.0, 0.0, 20.0, 10.0), LineType::Cut));
        let plan = plan_cut(&document.shapes, None, Point::ZERO);
        let timeline = Timeline::new(&plan);
        assert_eq!(timeline.moves.len(), 3);
        let travel = (plan.strokes[0].start() - Point::ZERO).hypot();
        assert!((timeline.total - (2.0 * travel + 40.0)).abs() < 1e-9);
        let (index, partial, position) = timeline.locate(travel / 2.0);
        assert_eq!(index, 0);
        assert_eq!(partial.len(), 2);
        assert!((position - plan.strokes[0].start().midpoint(Point::ZERO)).hypot() < 1e-9);
        let (index, _, _) = timeline.locate(travel + 5.0);
        assert_eq!(index, 1);
        let (index, _, position) = timeline.locate(timeline.total + 10.0);
        assert_eq!(index, 2);
        assert_eq!(position, Point::ZERO);
    }
}
