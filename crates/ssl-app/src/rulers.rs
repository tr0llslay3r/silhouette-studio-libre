//! Rulers along the top and left of the canvas, in centimetres from the
//! media's top-left corner (like the mat grid), with tick spacing that
//! follows the zoom and a marker at the mouse position.

use egui::{Color32, FontId, Painter, Pos2, Rect, Stroke};
use kurbo::Point;

use crate::canvas::{ACCENT, text_shape};
use crate::render::ViewTransform;

pub const THICKNESS: f32 = 22.0;
/// Labelled tick spacings (mm); the smallest whose labels are at least
/// MIN_LABEL_SPACING_PX apart is used.
const MAJOR_STEPS_MM: [f64; 12] = [
    1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0,
];
const MIN_LABEL_SPACING_PX: f64 = 60.0;
const MIN_TICK_SPACING_PX: f64 = 5.0;
const BACKGROUND: Color32 = Color32::from_rgb(58, 58, 62);
const TICK: Color32 = Color32::from_rgb(170, 170, 175);
const LABEL: Color32 = Color32::from_rgb(215, 215, 220);
const MEDIA_BAND: Color32 = Color32::from_rgb(80, 80, 86);
const SEPARATOR: Color32 = Color32::from_rgb(30, 30, 32);

/// (labelled step, minor step) in mm for the zoom.
pub fn tick_steps(pixels_per_mm: f64) -> (f64, f64) {
    let major = MAJOR_STEPS_MM
        .into_iter()
        .find(|step| step * pixels_per_mm >= MIN_LABEL_SPACING_PX)
        .unwrap_or(5000.0);
    for divisions in [10.0, 5.0, 2.0, 1.0] {
        if major / divisions * pixels_per_mm >= MIN_TICK_SPACING_PX {
            return (major, major / divisions);
        }
    }
    (major, major)
}

/// mm as centimetres, without trailing zeros ("2.5", "10").
pub fn format_cm(mm: f64) -> String {
    let cm = mm / 10.0;
    let text = format!("{cm:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// Both rulers and the corner, around `canvas` inside `full`.
pub fn paint(
    painter: &Painter,
    full: Rect,
    canvas: Rect,
    view: &ViewTransform,
    media: kurbo::Rect,
    cursor: Option<Point>,
) {
    let font = FontId::proportional(9.5);
    let corner = Rect::from_min_max(full.min, canvas.min);
    painter.rect_filled(corner, 0.0, BACKGROUND);
    painter.add(text_shape(
        painter,
        corner.center(),
        egui::Align2::CENTER_CENTER,
        "cm",
        font.clone(),
        LABEL,
    ));

    let (major, minor) = tick_steps(view.pixels_per_mm);
    let ratio = (major / minor).round() as i64;
    for horizontal in [true, false] {
        let strip = if horizontal {
            Rect::from_min_max(
                Pos2::new(canvas.min.x, full.min.y),
                Pos2::new(canvas.max.x, canvas.min.y),
            )
        } else {
            Rect::from_min_max(
                Pos2::new(full.min.x, canvas.min.y),
                Pos2::new(canvas.min.x, canvas.max.y),
            )
        };
        let painter = painter.with_clip_rect(strip);
        painter.rect_filled(strip, 0.0, BACKGROUND);
        let along = |mm: f64| {
            let p = view.to_screen(Point::new(mm, mm));
            if horizontal { p.x } else { p.y }
        };
        let (start, end) = if horizontal {
            (media.x0, media.x1)
        } else {
            (media.y0, media.y1)
        };
        let (band_start, band_end) = (along(start), along(end));
        painter.rect_filled(
            if horizontal {
                Rect::from_x_y_ranges(band_start..=band_end, strip.y_range())
            } else {
                Rect::from_x_y_ranges(strip.x_range(), band_start..=band_end)
            },
            0.0,
            MEDIA_BAND,
        );
        let first = view.to_scene(strip.min);
        let last = view.to_scene(strip.max);
        let (first, last) = if horizontal {
            (first.x, last.x)
        } else {
            (first.y, last.y)
        };
        let from = (first / minor).floor() as i64 - 1;
        let to = (last / minor).floor() as i64 + 2;
        for i in from..to {
            let mm = i as f64 * minor;
            let pos = along(mm);
            let tick = if i % ratio == 0 {
                THICKNESS
            } else if ratio % 2 == 0 && i % (ratio / 2) == 0 {
                THICKNESS * 0.45
            } else {
                THICKNESS * 0.25
            };
            let stroke = Stroke::new(1.0, TICK);
            if horizontal {
                painter.line_segment(
                    [
                        Pos2::new(pos, strip.max.y - tick),
                        Pos2::new(pos, strip.max.y),
                    ],
                    stroke,
                );
            } else {
                painter.line_segment(
                    [
                        Pos2::new(strip.max.x - tick, pos),
                        Pos2::new(strip.max.x, pos),
                    ],
                    stroke,
                );
            }
            if i % ratio == 0 {
                let label = format_cm(mm);
                if horizontal {
                    painter.add(text_shape(
                        &painter,
                        Pos2::new(pos + 3.0, strip.min.y + 1.0),
                        egui::Align2::LEFT_TOP,
                        label,
                        font.clone(),
                        LABEL,
                    ));
                } else {
                    let galley = painter.layout_no_wrap(label, font.clone(), LABEL);
                    let text = egui::epaint::TextShape::new(
                        Pos2::new(strip.min.x + 13.0, pos + 3.0),
                        galley,
                        LABEL,
                    )
                    .with_angle(std::f32::consts::FRAC_PI_2);
                    painter.add(text);
                }
            }
        }
        if let Some(cursor) = cursor {
            let pos = along(if horizontal { cursor.x } else { cursor.y });
            let stroke = Stroke::new(1.0, ACCENT);
            if horizontal {
                painter.line_segment(
                    [Pos2::new(pos, strip.min.y), Pos2::new(pos, strip.max.y)],
                    stroke,
                );
            } else {
                painter.line_segment(
                    [Pos2::new(strip.min.x, pos), Pos2::new(strip.max.x, pos)],
                    stroke,
                );
            }
        }
        // Separator towards the canvas.
        let stroke = Stroke::new(1.0, SEPARATOR);
        if horizontal {
            painter.line_segment(
                [
                    Pos2::new(strip.min.x, strip.max.y - 0.5),
                    Pos2::new(strip.max.x, strip.max.y - 0.5),
                ],
                stroke,
            );
        } else {
            painter.line_segment(
                [
                    Pos2::new(strip.max.x - 0.5, strip.min.y),
                    Pos2::new(strip.max.x - 0.5, strip.max.y),
                ],
                stroke,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_steps_follow_the_zoom() {
        assert_eq!(tick_steps(1.0), (100.0, 10.0));
        assert_eq!(tick_steps(10.0), (10.0, 1.0));
        assert_eq!(tick_steps(0.01), (5000.0, 500.0));
        assert_eq!(tick_steps(0.001), (5000.0, 5000.0));
    }

    #[test]
    fn centimetre_labels() {
        assert_eq!(format_cm(50.0), "5");
        assert_eq!(format_cm(25.0), "2.5");
        assert_eq!(format_cm(-100.0), "-10");
        assert_eq!(format_cm(0.0), "0");
    }
}
