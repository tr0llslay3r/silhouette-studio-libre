//! The bytes of a cut job, built from a `CutPlan`. Pure: nothing here
//! touches the device, so the job can be checked in tests byte for byte.
//!
//! The sequence follows what inkscape-silhouette sends a Cameo 4 (which
//! reproduces Silhouette Studio): initialise, choose the mat and the cutting
//! area, set up each tool before the lines it draws or cuts, then the
//! moves, then return to the origin.

use kurbo::{Point, Rect};

use crate::cut::plan::{CutPlan, LINE_TYPE_ORDER};
use crate::line_type::LineType;
use crate::materials::MaterialPreset;
use crate::media::Media;

use super::Model;

pub const ETX: u8 = 0x03;
pub const ESC: u8 = 0x1b;
/// ESC EOT: initialise.
pub const INITIALIZE: &[u8] = &[ESC, 0x04];
/// ESC ENQ: status ("0" ready, "1" moving, "2" unloaded).
pub const STATUS: &[u8] = &[ESC, 0x05];
/// ESC NAK: which tool is in each holder (Cameo 4).
pub const TOOL_SETUP: &[u8] = &[ESC, 0x15];
/// Firmware version.
pub const VERSION: &[u8] = b"FG\x03";

/// Device units per millimetre.
pub const UNITS_PER_MM: f64 = 20.0;
/// Commands sent to the cutter at a time. Silhouette Studio uses 1 KiB
/// packets; between them the job waits until the cutter is idle again,
/// which is also when it can be cancelled.
pub const CHUNK_BYTES: usize = 1024;
/// The blade's tip sits this far off the holder's axis; the cutter turns
/// corners around it (inkscape-silhouette's default blade diameter).
pub const BLADE_OFFSET_MM: f64 = 0.9;
/// Lead-in/lead-out at corners ("sharpen corners"), tenths of a mm.
const SHARPEN_CORNERS: u32 = 1;

/// How one tool holder draws one line type.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSettings {
    /// 1 (left) or 2 (right).
    pub holder: u8,
    /// 1..=33 (40 on the Cameo 5 Alpha).
    pub force: u32,
    /// 1..=30 on the Cameo 4.
    pub speed: u32,
    /// AutoBlade depth 0..=10; only for an AutoBlade in holder 1.
    pub depth: Option<u32>,
    pub passes: u32,
    /// A pen: no blade offset, no corner sharpening.
    pub pen: bool,
}

impl ToolSettings {
    /// A blade in holder 1 set up from a material preset.
    pub fn blade(preset: &MaterialPreset) -> Self {
        ToolSettings {
            holder: 1,
            force: preset.force,
            speed: preset.speed,
            depth: Some(preset.blade_depth),
            passes: preset.passes.max(1),
            pen: false,
        }
    }

    /// Scoring: the blade, pressing half as hard.
    pub fn score(preset: &MaterialPreset) -> Self {
        ToolSettings {
            force: (preset.force / 2).max(1),
            passes: 1,
            ..Self::blade(preset)
        }
    }

    /// A pen in holder 2.
    pub fn pen() -> Self {
        ToolSettings {
            holder: 2,
            force: 10,
            speed: 10,
            depth: None,
            passes: 1,
            pen: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct JobSettings {
    pub media: Media,
    /// Draw, score and cut, in that order (see `LINE_TYPE_ORDER`).
    pub draw: ToolSettings,
    pub score: ToolSettings,
    pub cut: ToolSettings,
    /// Roll-fed media only: after the job, feed this far past the lowest
    /// line and make that the origin of the next job, so the cut part can
    /// be cut off behind it. Without it (and on a mat) the tool goes back
    /// to where the job started.
    pub feed_mm: Option<f64>,
}

impl JobSettings {
    pub fn new(media: Media, preset: &MaterialPreset) -> Self {
        JobSettings {
            media,
            draw: ToolSettings::pen(),
            score: ToolSettings::score(preset),
            cut: ToolSettings::blade(preset),
            feed_mm: None,
        }
    }

    pub fn tool(&self, line_type: LineType) -> &ToolSettings {
        match line_type {
            LineType::Draw => &self.draw,
            LineType::Score => &self.score,
            _ => &self.cut,
        }
    }

    pub fn tool_mut(&mut self, line_type: LineType) -> &mut ToolSettings {
        match line_type {
            LineType::Draw => &mut self.draw,
            LineType::Score => &mut self.score,
            _ => &mut self.cut,
        }
    }
}

/// A piece of the job sent in one go, and how far the job is once the
/// cutter has worked through it.
#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    pub bytes: Vec<u8>,
    /// Tool-down distance done after this chunk (mm, passes included).
    pub done_mm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CutJob {
    /// Initialisation, mat and cutting area. Sent after ESC EOT.
    pub setup: Vec<u8>,
    pub chunks: Vec<Chunk>,
    /// Lift the tool and go back to the origin, or feed the media on;
    /// also sent on cancel.
    pub trailer: Vec<u8>,
    /// Tool-down distance of the whole job (mm, passes included).
    pub total_mm: f64,
    /// Strokes moved along the edge of the media instead of cut, because
    /// they leave it.
    pub clipped_strokes: usize,
}

impl CutJob {
    /// Everything sent, in order (for tests and for dumping to a file).
    pub fn all_bytes(&self) -> Vec<u8> {
        let mut out = INITIALIZE.to_vec();
        out.extend(&self.setup);
        for chunk in &self.chunks {
            out.extend(&chunk.bytes);
        }
        out.extend(&self.trailer);
        out
    }
}

fn units(mm: f64) -> i64 {
    (mm * UNITS_PER_MM).round() as i64
}

/// TG: which mat is loaded (0 = none, i.e. roll-fed media).
pub fn mat_code(media: &Media) -> u32 {
    match media.mat_preset() {
        Some("Cameo 12x12 in") => 1,
        Some("Cameo 12x24 in") => 2,
        Some("Portrait 8x12 in") => 3,
        _ => 0,
    }
}

struct Commands {
    list: Vec<(String, f64)>,
    done_mm: f64,
}

impl Commands {
    fn push(&mut self, command: impl Into<String>) {
        self.list.push((command.into(), self.done_mm));
    }

    fn move_to(&mut self, p: (i64, i64)) {
        // y (feed direction) first.
        self.push(format!("M{},{}", p.1, p.0));
    }

    fn draw_to(&mut self, p: (i64, i64), length: f64) {
        self.done_mm += length;
        self.push(format!("D{},{}", p.1, p.0));
    }
}

fn tool_setup(c: &mut Commands, tool: &ToolSettings, model: &Model, set_depth: bool) {
    let h = tool.holder;
    let force = tool.force.clamp(1, model.max_force);
    let speed = tool.speed.clamp(1, model.max_speed);
    if model.two_tools {
        c.push(format!("J{h}"));
    }
    // Force, acceleration and blade offset are set twice, as Silhouette
    // Studio does.
    c.push(format!("FX{force},{h}"));
    c.push("TJ0");
    c.push(format!("!{speed},{h}"));
    c.push(format!("FC0,1,{h}"));
    // Don't lift the tool at corners.
    c.push(format!("FE0,{h}"));
    let sharpen = if tool.pen { 0 } else { SHARPEN_CORNERS };
    c.push(format!("FF{sharpen},0,{h}"));
    c.push(format!("FF{sharpen},{sharpen},{h}"));
    c.push(format!("FX{force},{h}"));
    c.push("TJ3");
    let offset = if tool.pen { 0 } else { units(BLADE_OFFSET_MM) };
    c.push(format!("FC{offset},1,{h}"));
    if set_depth && let Some(depth) = tool.depth {
        c.push(format!("TF{},{h}", depth.min(10)));
    }
}

/// The stroke's points in device units, clipped to the media: a stretch
/// outside it becomes a tool-up move along the edge. Returns (point,
/// whether the tool is down on the way there).
/// A point in device units, and whether the tool is down on the way there.
type DevicePoint = ((i64, i64), bool);

fn device_path(points: &[Point], area: Rect) -> (Vec<DevicePoint>, bool) {
    let inside = |p: Point| {
        p.x >= area.x0 - 1e-6
            && p.x <= area.x1 + 1e-6
            && p.y >= area.y0 - 1e-6
            && p.y <= area.y1 + 1e-6
    };
    let clamp = |p: Point| Point::new(p.x.clamp(area.x0, area.x1), p.y.clamp(area.y0, area.y1));
    let mut clipped = false;
    let mut out: Vec<DevicePoint> = Vec::new();
    for (index, p) in points.iter().enumerate() {
        let down = index > 0 && inside(points[index - 1]) && inside(*p);
        if !inside(*p) {
            clipped = true;
        }
        let q = clamp(*p);
        let q = (units(q.x), units(q.y));
        match out.last_mut() {
            // Same device point: keep one, tool down if either was.
            Some(last) if last.0 == q => last.1 |= down,
            _ => out.push((q, down)),
        }
    }
    (out, clipped)
}

fn mm_length(a: (i64, i64), b: (i64, i64)) -> f64 {
    (((b.0 - a.0) as f64).hypot((b.1 - a.1) as f64)) / UNITS_PER_MM
}

/// How far the media is fed after the job (mm from the media's top), if
/// at all: past the lowest line of the plan, clipped to the media.
pub fn feed_to(plan: &CutPlan, settings: &JobSettings) -> Option<f64> {
    let feed = settings.feed_mm.filter(|f| *f > 0.0)?;
    if mat_code(&settings.media) != 0 {
        return None;
    }
    let bottom = plan
        .strokes
        .iter()
        .flat_map(|s| s.points.iter())
        .map(|p| p.y.clamp(0.0, settings.media.height_mm))
        .fold(0.0, f64::max);
    Some(bottom + feed)
}

/// The cut job for `plan` on `model` with `settings`.
pub fn build_job(plan: &CutPlan, settings: &JobSettings, model: &Model) -> CutJob {
    let media = &settings.media;
    let area = media.rect();
    let feed_to = feed_to(plan, settings);
    let mut setup = Commands {
        list: Vec::new(),
        done_mm: 0.0,
    };
    setup.push(format!("TG{}", mat_code(media)));
    setup.push("FN0");
    setup.push("TB50,0");
    setup.push("\\0,0");
    // The cutting area; it must reach as far as the feed goes.
    let length = feed_to.map_or(area.height(), |f| f.max(area.height()));
    setup.push(format!("Z{},{}", units(length), units(area.width())));

    let mut body = Commands {
        list: Vec::new(),
        done_mm: 0.0,
    };
    let mut clipped_strokes = 0;
    let mut depth_set: Option<Option<u32>> = None;
    for line_type in LINE_TYPE_ORDER {
        let strokes: Vec<_> = plan
            .strokes
            .iter()
            .filter(|s| s.line_type == line_type)
            .collect();
        if strokes.is_empty() {
            continue;
        }
        let tool = settings.tool(line_type);
        // The AutoBlade adjusts itself on TF, a trip to the side; only when
        // the depth actually changes.
        let set_depth = tool.holder == 1 && !tool.pen && depth_set != Some(tool.depth);
        if set_depth {
            depth_set = Some(tool.depth);
        }
        tool_setup(&mut body, tool, model, set_depth);
        for stroke in strokes {
            let (path, clipped) = device_path(&stroke.points, area);
            if clipped {
                clipped_strokes += 1;
            }
            if path.len() < 2 {
                continue;
            }
            for pass in 0..tool.passes.max(1) {
                let closes = stroke.closed && path.first().map(|p| p.0) == path.last().map(|p| p.0);
                // A closed stroke goes round again from where it ended; an
                // open one starts over.
                if pass == 0 || !closes {
                    body.move_to(path[0].0);
                }
                for pair in path.windows(2) {
                    let (from, (to, down)) = (pair[0].0, pair[1]);
                    if down {
                        body.draw_to(to, mm_length(from, to));
                    } else {
                        body.move_to(to);
                    }
                }
            }
        }
    }

    let mut trailer = Commands {
        list: Vec::new(),
        done_mm: 0.0,
    };
    match feed_to {
        // As inkscape-silhouette's "below" end position and move_origin.
        Some(y) => {
            trailer.push(format!("M{},0", units(y)));
            trailer.push("SO0");
            trailer.push("J0");
            trailer.push("FN0");
        }
        None => {
            trailer.push("L0");
            trailer.push("\\0,0");
            trailer.push("M0,0");
            trailer.push("J0");
            trailer.push("FN0");
            trailer.push("TB50,0");
        }
    }

    let encode = |list: &[(String, f64)]| {
        list.iter().fold(Vec::new(), |mut out, (command, _)| {
            out.extend(command.as_bytes());
            out.push(ETX);
            out
        })
    };
    let mut chunks: Vec<Chunk> = Vec::new();
    for (command, done_mm) in &body.list {
        let fits = chunks
            .last()
            .is_some_and(|c| c.bytes.len() + command.len() < CHUNK_BYTES);
        if !fits {
            chunks.push(Chunk {
                bytes: Vec::new(),
                done_mm: 0.0,
            });
        }
        let chunk = chunks.last_mut().unwrap();
        chunk.bytes.extend(command.as_bytes());
        chunk.bytes.push(ETX);
        chunk.done_mm = *done_mm;
    }
    CutJob {
        setup: encode(&setup.list),
        chunks,
        trailer: encode(&trailer.list),
        total_mm: body.done_mm,
        clipped_strokes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cut::plan::Stroke;
    use crate::device::model_for;

    fn cameo4() -> &'static Model {
        model_for(0x0b4d, 0x1137).unwrap()
    }

    fn square(x: f64, y: f64, size: f64, line_type: LineType) -> Stroke {
        Stroke {
            points: vec![
                Point::new(x, y),
                Point::new(x + size, y),
                Point::new(x + size, y + size),
                Point::new(x, y + size),
                Point::new(x, y),
            ],
            line_type,
            closed: true,
            order: 1,
        }
    }

    fn preset() -> MaterialPreset {
        MaterialPreset {
            name: "Test".into(),
            blade_depth: 3,
            force: 10,
            speed: 5,
            passes: 1,
        }
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec())
            .unwrap()
            .replace('\x03', "|")
            .replace('\x1b', "<ESC>")
    }

    #[test]
    fn a_square_on_the_12x12_mat() {
        let plan = CutPlan {
            strokes: vec![square(10.0, 20.0, 20.0, LineType::Cut)],
            origin: Point::ZERO,
            outside_media: 0,
        };
        let settings = JobSettings::new(Media::default(), &preset());
        let job = build_job(&plan, &settings, cameo4());
        assert_eq!(text(&job.setup), "TG1|FN0|TB50,0|\\0,0|Z6096,6096|");
        assert_eq!(
            text(&job.chunks.concat_bytes()),
            "J1|FX10,1|TJ0|!5,1|FC0,1,1|FE0,1|FF1,0,1|FF1,1,1|FX10,1|TJ3|FC18,1,1|TF3,1|\
             M400,200|D400,600|D800,600|D800,200|D400,200|"
        );
        assert_eq!(text(&job.trailer), "L0|\\0,0|M0,0|J0|FN0|TB50,0|");
        assert!((job.total_mm - 80.0).abs() < 1e-9);
        assert_eq!(job.clipped_strokes, 0);
        assert!(text(&job.all_bytes()).starts_with("<ESC>\u{4}TG1|"));
    }

    trait Concat {
        fn concat_bytes(&self) -> Vec<u8>;
    }

    impl Concat for Vec<Chunk> {
        fn concat_bytes(&self) -> Vec<u8> {
            self.iter().flat_map(|c| c.bytes.clone()).collect()
        }
    }

    #[test]
    fn draw_then_score_then_cut_each_with_its_tool_and_passes() {
        let plan = CutPlan {
            strokes: vec![
                square(10.0, 10.0, 5.0, LineType::Draw),
                square(30.0, 10.0, 5.0, LineType::Score),
                square(50.0, 10.0, 5.0, LineType::Cut),
            ],
            origin: Point::ZERO,
            outside_media: 0,
        };
        let mut settings = JobSettings::new(Media::default(), &preset());
        settings.cut.passes = 2;
        let job = build_job(&plan, &settings, cameo4());
        let body = text(&job.chunks.concat_bytes());
        let pen = body.find("J2|").unwrap();
        let score = body.find("J1|FX5,1|").unwrap();
        let cut = body.find("J1|FX10,1|").unwrap();
        assert!(pen < score && score < cut);
        // The pen has no blade offset; the depth is set once for holder 1.
        assert!(body[pen..score].contains("FC0,1,2|FE0,2|FF0,0,2|FF0,0,2|FX10,2|TJ3|FC0,1,2|M"));
        assert_eq!(body.matches("TF3,1|").count(), 1);
        // Two passes round the cut square: one move, eight draws.
        let cut_moves = &body[cut..];
        assert_eq!(cut_moves.matches('M').count(), 1);
        assert_eq!(cut_moves.matches('D').count(), 8);
        assert!((job.total_mm - (20.0 + 20.0 + 40.0)).abs() < 1e-9);
    }

    #[test]
    fn strokes_leaving_the_media_are_clipped_to_tool_up_moves() {
        let plan = CutPlan {
            strokes: vec![Stroke {
                points: vec![
                    Point::new(300.0, 10.0),
                    Point::new(310.0, 10.0),
                    Point::new(310.0, 20.0),
                ],
                line_type: LineType::Cut,
                closed: false,
                order: 1,
            }],
            origin: Point::ZERO,
            outside_media: 1,
        };
        let job = build_job(
            &plan,
            &JobSettings::new(Media::default(), &preset()),
            cameo4(),
        );
        let body = text(&job.chunks.concat_bytes());
        assert!(body.ends_with("M200,6000|M200,6096|M400,6096|"), "{body}");
        assert_eq!(job.clipped_strokes, 1);
        assert_eq!(job.total_mm, 0.0);
    }

    #[test]
    fn long_jobs_are_split_into_chunks_of_whole_commands() {
        let strokes = (0..200)
            .map(|i| {
                square(
                    1.0 + (i % 20) as f64 * 15.0,
                    1.0 + (i / 20) as f64 * 15.0,
                    10.0,
                    LineType::Cut,
                )
            })
            .collect();
        let plan = CutPlan {
            strokes,
            origin: Point::ZERO,
            outside_media: 0,
        };
        let job = build_job(
            &plan,
            &JobSettings::new(Media::default(), &preset()),
            cameo4(),
        );
        assert!(job.chunks.len() > 5);
        for chunk in &job.chunks {
            assert!(chunk.bytes.len() <= CHUNK_BYTES);
            assert_eq!(*chunk.bytes.last().unwrap(), ETX);
        }
        let done: Vec<f64> = job.chunks.iter().map(|c| c.done_mm).collect();
        assert!(done.windows(2).all(|w| w[0] <= w[1]));
        assert!((done.last().unwrap() - job.total_mm).abs() < 1e-9);
        assert!((job.total_mm - 200.0 * 40.0).abs() < 1e-6);
    }

    #[test]
    fn roll_media_is_fed_on_past_the_cut_and_mats_are_not() {
        let roll = Media {
            width_mm: 300.0,
            height_mm: 500.0,
            ..Media::default()
        };
        let plan = CutPlan {
            strokes: vec![square(10.0, 20.0, 20.0, LineType::Cut)],
            origin: Point::ZERO,
            outside_media: 0,
        };
        let mut settings = JobSettings::new(roll, &preset());
        settings.feed_mm = Some(100.0);
        let job = build_job(&plan, &settings, cameo4());
        // Lowest line at 40 mm, plus 100 mm.
        assert_eq!(text(&job.trailer), "M2800,0|SO0|J0|FN0|");
        assert_eq!(text(&job.setup), "TG0|FN0|TB50,0|\\0,0|Z10000,6000|");
        // Feeding past the end of the media widens the cutting area.
        settings.feed_mm = Some(480.0);
        let job = build_job(&plan, &settings, cameo4());
        assert!(text(&job.setup).ends_with("Z10400,6000|"));

        settings.media = Media::default();
        let job = build_job(&plan, &settings, cameo4());
        assert_eq!(text(&job.trailer), "L0|\\0,0|M0,0|J0|FN0|TB50,0|");
    }

    #[test]
    fn roll_media_has_no_mat_and_its_own_area() {
        let media = Media {
            width_mm: 300.0,
            height_mm: 1000.0,
            ..Media::default()
        };
        let job = build_job(
            &CutPlan::default(),
            &JobSettings::new(media, &preset()),
            cameo4(),
        );
        assert_eq!(text(&job.setup), "TG0|FN0|TB50,0|\\0,0|Z20000,6000|");
        assert!(job.chunks.is_empty());
    }
}
