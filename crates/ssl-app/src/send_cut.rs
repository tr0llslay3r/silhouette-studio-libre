//! Send to Cutter: finds the cutter, shows whether it is ready and which
//! tools it holds, sets force/speed/depth/passes per line type, and runs
//! the job with a progress bar and a Stop button.
//!
//! Until a job starts, a background thread looks at the cutter every two
//! seconds (opening and closing it each time, so other programs aren't
//! locked out). It is stopped before a job opens the cutter: the kernel
//! lets only one program have it open. After a job it stays stopped until
//! asked, so the cutter's own buttons are free for unloading and feeding.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use egui::{Color32, Id, Modal, RichText, Ui};
use kurbo::Point;
use serde_json::json;
use ssl_core::LineType;
use ssl_core::cut::plan::{CutPlan, LINE_TYPE_ORDER, plan_cut};
use ssl_core::device::commands::mat_code;
use ssl_core::device::usb::Link;
use ssl_core::device::{
    Cutter, CutterInfo, DeviceError, JobHandle, JobPhase, JobSettings, Model, Status, Tool,
    build_job, find_cutters,
};
use ssl_core::document::Document;
use ssl_core::i18n::{tr, tr_args};
use ssl_core::materials::MaterialPreset;
use ssl_core::user_data::Settings;

use crate::cut_preview::format_duration;

const MONITOR_INTERVAL: Duration = Duration::from_secs(2);
/// Settings keys: whether to feed roll media on after the job, and how far.
const FEED_KEY: &str = "feed_after_cut";
const FEED_MM_KEY: &str = "feed_after_cut_mm";
const DEFAULT_FEED_MM: f64 = 100.0;
const RED: Color32 = Color32::from_rgb(0xd6, 0x28, 0x28);
const GREEN: Color32 = Color32::from_rgb(0x2a, 0x9d, 0x48);
const AMBER: Color32 = Color32::from_rgb(0xd0, 0x8a, 0x00);

/// What the monitor last saw.
#[derive(Clone, Debug, Default)]
enum Seen {
    #[default]
    Looking,
    NotFound,
    /// Found but can't be opened, or stopped answering.
    Error(CutterInfo, String),
    Found {
        info: CutterInfo,
        firmware: String,
        status: Status,
        tools: Vec<Tool>,
    },
}

struct Monitor {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Monitor {
    fn start(ctx: egui::Context, seen: Arc<Mutex<Seen>>) -> Monitor {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("cutter-monitor".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let previous = seen.lock().unwrap().clone();
                        let now = look(&previous);
                        *seen.lock().unwrap() = now;
                        ctx.request_repaint();
                        // Sleep in small steps so stopping is quick.
                        for _ in 0..20 {
                            if stop.load(Ordering::Relaxed) {
                                return;
                            }
                            std::thread::sleep(MONITOR_INTERVAL / 20);
                        }
                    }
                })
                .expect("starting the cutter monitor")
        };
        Monitor { stop, thread }
    }

    fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.thread.join();
    }
}

/// The first supported cutter, else the first one found.
fn pick(cutters: Vec<CutterInfo>) -> Option<CutterInfo> {
    let supported = cutters
        .iter()
        .position(|c| c.model().is_some_and(|m| m.modern))
        .unwrap_or(0);
    cutters.into_iter().nth(supported)
}

/// The cutter's state now; the firmware version is asked only once.
fn look(previous: &Seen) -> Seen {
    let Some(info) = pick(find_cutters()) else {
        return Seen::NotFound;
    };
    let known_firmware = match previous {
        Seen::Found {
            info: seen,
            firmware,
            ..
        } if seen.path == info.path => Some(firmware.clone()),
        _ => None,
    };
    let result = (|| -> Result<Seen, DeviceError> {
        let mut cutter = Cutter::open(&info)?;
        let firmware = match known_firmware {
            Some(firmware) => firmware,
            None => cutter.version()?,
        };
        let status = cutter.status()?;
        let modern = info.model().is_some_and(|m| m.modern);
        let tools = if modern {
            cutter.tools().unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok(Seen::Found {
            info: info.clone(),
            firmware,
            status,
            tools,
        })
    })();
    result.unwrap_or_else(|e| Seen::Error(info, describe_error(&e)))
}

fn describe_error(error: &DeviceError) -> String {
    match error {
        DeviceError::Permission(path) => tr_args(
            "No permission to use {path}. Install the udev rule (70-silhouette-cutters.rules) and plug the cutter in again.",
            &[("path", &path.display().to_string())],
        ),
        DeviceError::Busy(_) => tr("The cutter is in use by another program."),
        DeviceError::Gone => tr("The cutter was disconnected."),
        DeviceError::Timeout => tr("The cutter does not answer. Is it switched on?"),
        DeviceError::Io(e) => e.to_string(),
    }
}

pub struct SendToCutter {
    plan: CutPlan,
    settings: JobSettings,
    preset: usize,
    seen: Arc<Mutex<Seen>>,
    monitor: Option<Monitor>,
    job: Option<JobHandle>,
    /// How the last job ended.
    result: Option<JobPhase>,
    error: Option<String>,
    /// Roll media: feed on after the job, so it can be cut off.
    feed: bool,
    feed_mm: f64,
}

impl SendToCutter {
    pub fn new(
        ctx: &egui::Context,
        document: &Document,
        presets: &[MaterialPreset],
        preset: usize,
    ) -> Self {
        let plan = plan_cut(&document.shapes, Some(document.media.rect()), Point::ZERO);
        let preset = preset.min(presets.len().saturating_sub(1));
        let fallback = MaterialPreset {
            name: String::new(),
            blade_depth: 3,
            force: 10,
            speed: 5,
            passes: 1,
        };
        let settings = JobSettings::new(
            document.media.clone(),
            presets.get(preset).unwrap_or(&fallback),
        );
        let seen = Arc::new(Mutex::new(Seen::Looking));
        let stored = Settings::default();
        let feed = stored
            .get(FEED_KEY)
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let feed_mm = stored
            .get(FEED_MM_KEY)
            .and_then(|v| v.as_f64())
            .unwrap_or(DEFAULT_FEED_MM);
        SendToCutter {
            plan,
            settings,
            preset,
            monitor: Some(Monitor::start(ctx.clone(), seen.clone())),
            seen,
            job: None,
            result: None,
            error: None,
            feed,
            feed_mm,
        }
    }

    fn is_roll(&self) -> bool {
        mat_code(&self.settings.media) == 0
    }

    /// Look at the cutter again (after a job, when asked).
    fn watch(&mut self, ctx: &egui::Context) {
        if self.monitor.is_none() {
            *self.seen.lock().unwrap() = Seen::Looking;
            self.monitor = Some(Monitor::start(ctx.clone(), self.seen.clone()));
        }
    }

    fn running(&self) -> bool {
        self.job.is_some()
    }

    fn line_types(&self) -> Vec<LineType> {
        LINE_TYPE_ORDER
            .into_iter()
            .filter(|t| self.plan.strokes.iter().any(|s| s.line_type == *t))
            .collect()
    }

    fn use_preset(&mut self, presets: &[MaterialPreset]) {
        if let Some(preset) = presets.get(self.preset) {
            let fresh = JobSettings::new(self.settings.media.clone(), preset);
            let draw = self.settings.draw.clone();
            self.settings = JobSettings { draw, ..fresh };
        }
    }

    fn start(&mut self, ctx: &egui::Context, info: CutterInfo, model: &'static Model) {
        self.result = None;
        self.error = None;
        if let Some(monitor) = self.monitor.take() {
            monitor.stop();
        }
        self.settings.feed_mm = (self.feed && self.is_roll()).then_some(self.feed_mm);
        let stored = Settings::default();
        let _ = stored.set(FEED_KEY, json!(self.feed));
        let _ = stored.set(FEED_MM_KEY, json!(self.feed_mm));
        match Cutter::open(&info) {
            Ok(cutter) => {
                let job = build_job(&self.plan, &self.settings, model);
                let ctx = ctx.clone();
                self.job = Some(JobHandle::start(cutter, job, move || ctx.request_repaint()));
            }
            Err(e) => {
                self.error = Some(describe_error(&e));
                self.monitor = Some(Monitor::start(ctx.clone(), self.seen.clone()));
            }
        }
    }

    /// Picks up the end of a job. The cutter is left alone afterwards.
    fn poll_job(&mut self) {
        let over = self
            .job
            .as_ref()
            .map(|j| j.progress().phase)
            .filter(|p| p.is_over());
        if let Some(phase) = over {
            self.job.take().unwrap().join();
            self.result = Some(phase);
        }
    }

    /// Returns whether the dialog stays open.
    pub fn show(&mut self, ctx: &egui::Context, presets: &[MaterialPreset]) -> bool {
        self.poll_job();
        let seen = self.seen.lock().unwrap().clone();
        let response = Modal::new(Id::new("send-to-cutter")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(tr("Send to Cutter"));
            ui.add_space(8.0);
            let ready = if self.monitor.is_none() && !self.running() {
                ui.label(tr("The cutter is left alone now, so its own buttons work: feed or unload the media there."));
                if ui.button(tr("Check the cutter again")).clicked() {
                    self.watch(ctx);
                }
                None
            } else {
                self.device_section(ui, &seen)
            };
            ui.separator();
            self.settings_section(ui, presets, &seen);
            ui.separator();
            let problems = self.problems(&seen);
            for problem in &problems {
                ui.label(RichText::new(problem).color(RED));
            }
            self.progress_section(ui);
            ui.add_space(8.0);
            let mut close = false;
            ui.horizontal(|ui| {
                if let Some(job) = &self.job {
                    let stopping = job.is_cancelled();
                    if ui
                        .add_enabled(!stopping, egui::Button::new(tr("Stop")))
                        .on_hover_text(tr("Stops after the part the cutter is working on, then returns to the start"))
                        .clicked()
                    {
                        job.cancel();
                    }
                } else {
                    let can_start = ready.is_some() && problems.is_empty() && !self.plan.strokes.is_empty();
                    let start = ui.add_enabled(
                        can_start,
                        egui::Button::new(RichText::new(tr("Start")).strong()),
                    );
                    if start.clicked()
                        && let Some((info, model)) = ready
                    {
                        self.start(ctx, info, model);
                    }
                }
                close = ui
                    .add_enabled(!self.running(), egui::Button::new(tr("Close")))
                    .clicked()
                    || (!self.running() && ui.input(|i| i.key_pressed(egui::Key::Escape)));
            });
            close
        });
        let open = !(response.inner || (!self.running() && response.should_close()));
        if !open && let Some(monitor) = self.monitor.take() {
            monitor.stop();
        }
        open
    }

    /// The cutter's state; returns it if a job could start now.
    fn device_section(&self, ui: &mut Ui, seen: &Seen) -> Option<(CutterInfo, &'static Model)> {
        match seen {
            Seen::Looking => {
                ui.label(tr("Looking for the cutter…"));
                None
            }
            Seen::NotFound => {
                ui.label(RichText::new(tr("No cutter found.")).strong());
                ui.label(tr("Connect it with the USB cable and switch it on."));
                None
            }
            Seen::Error(info, message) => {
                ui.label(RichText::new(info.name()).strong());
                ui.label(RichText::new(message).color(RED));
                None
            }
            Seen::Found {
                info,
                firmware,
                status,
                tools,
            } => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(info.name()).strong());
                    ui.label(RichText::new(firmware).small());
                });
                let model = info.model().filter(|m| m.modern);
                if model.is_none() {
                    ui.label(
                        RichText::new(tr("This model isn't supported yet: only the Cameo 4 and newer (and the Portrait 3/4) are."))
                            .color(RED),
                    );
                }
                if !tools.is_empty() {
                    let names: Vec<String> = tools
                        .iter()
                        .enumerate()
                        .map(|(i, tool)| {
                            tr_args(
                                "Holder {number}: {tool}",
                                &[("number", &(i + 1).to_string()), ("tool", &tr(tool.name()))],
                            )
                        })
                        .collect();
                    ui.label(names.join(" · "));
                }
                if self.running() {
                    return None;
                }
                let (text, color) = match status {
                    Status::Ready => (tr("Ready"), GREEN),
                    Status::Moving => (tr("Busy…"), AMBER),
                    Status::Unloaded => (
                        tr("No mat loaded: put the mat in and press the cutter's load button."),
                        AMBER,
                    ),
                    Status::Other(code) => {
                        (tr_args("Unknown state ({code})", &[("code", code)]), AMBER)
                    }
                };
                ui.label(RichText::new(text).color(color).strong());
                (*status == Status::Ready)
                    .then_some(())
                    .and(model)
                    .map(|m| (info.clone(), m))
            }
        }
    }

    fn settings_section(&mut self, ui: &mut Ui, presets: &[MaterialPreset], seen: &Seen) {
        ui.add_enabled_ui(!self.running(), |ui| {
            ui.horizontal(|ui| {
                ui.label(tr("Media"));
                ui.label(RichText::new(self.settings.media.title()).strong());
            });
            if self.is_roll() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.feed, tr("Feed on after cutting"))
                        .on_hover_text(tr("Feeds the roll this far past the lowest line, so the cut part can be cut off behind it; the next job starts there"));
                    ui.add_enabled(
                        self.feed,
                        egui::DragValue::new(&mut self.feed_mm)
                            .range(0.0..=1000.0)
                            .speed(1.0)
                            .suffix(" mm"),
                    );
                });
            }
            ui.horizontal(|ui| {
                ui.label(tr("Material"));
                let name = presets.get(self.preset).map_or(String::new(), |p| p.name.clone());
                let mut chosen = self.preset;
                egui::ComboBox::from_id_salt("send-material")
                    .selected_text(name)
                    .show_ui(ui, |ui| {
                        for (index, preset) in presets.iter().enumerate() {
                            ui.selectable_value(&mut chosen, index, &preset.name);
                        }
                    });
                if chosen != self.preset {
                    self.preset = chosen;
                    self.use_preset(presets);
                }
            });
            ui.add_space(4.0);
            let line_types = self.line_types();
            if line_types.is_empty() {
                ui.label(RichText::new(tr("Nothing to cut.")).strong());
                return;
            }
            let model = match seen {
                Seen::Found { info, .. } | Seen::Error(info, _) => info.model(),
                _ => None,
            };
            let (max_force, max_speed, two_tools) =
                model.map_or((33, 30, true), |m| (m.max_force, m.max_speed, m.two_tools));
            let tools = match seen {
                Seen::Found { tools, .. } => tools.clone(),
                _ => Vec::new(),
            };
            egui::Grid::new("send-tools")
                .num_columns(6)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.label("");
                    for heading in [tr("Holder"), tr("Force"), tr("Speed"), tr("Depth"), tr("Passes")] {
                        ui.label(RichText::new(heading).small());
                    }
                    ui.end_row();
                    for line_type in line_types {
                        let tool = self.settings.tool_mut(line_type);
                        ui.label(line_type.label());
                        if two_tools {
                            egui::ComboBox::from_id_salt(("holder", line_type.as_str()))
                                .width(40.0)
                                .selected_text(tool.holder.to_string())
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut tool.holder, 1, "1");
                                    ui.selectable_value(&mut tool.holder, 2, "2");
                                });
                        } else {
                            tool.holder = 1;
                            ui.label("1");
                        }
                        ui.add(egui::DragValue::new(&mut tool.force).range(1..=max_force));
                        ui.add(egui::DragValue::new(&mut tool.speed).range(1..=max_speed));
                        let autoblade = tool.holder == 1
                            && !tool.pen
                            && tools.first().is_none_or(|t| *t == Tool::AutoBlade);
                        if autoblade {
                            let depth = tool.depth.get_or_insert(3);
                            ui.add(egui::DragValue::new(depth).range(0..=10))
                                .on_hover_text(tr("AutoBlade depth; the cutter sets it before cutting"));
                        } else {
                            ui.label("–");
                        }
                        ui.add(egui::DragValue::new(&mut tool.passes).range(1..=5));
                        ui.end_row();
                    }
                });
        });
        if !self.plan.strokes.is_empty() {
            let cut = &self.settings.cut;
            let estimate = self.plan.estimated_seconds(cut.speed as f64, cut.passes);
            ui.label(tr_args(
                "{count} paths · about {duration}",
                &[
                    ("count", &self.plan.strokes.len().to_string()),
                    ("duration", &format_duration(estimate)),
                ],
            ));
        }
    }

    /// What stops the job from starting, besides the cutter not being ready.
    fn problems(&self, seen: &Seen) -> Vec<String> {
        let mut problems = Vec::new();
        if self.plan.outside_media > 0 {
            problems.push(tr_args(
                "{count} paths extend beyond the mat/roll and can't be cut completely.",
                &[("count", &self.plan.outside_media.to_string())],
            ));
        }
        if let Seen::Found { tools, .. } = seen
            && !tools.is_empty()
        {
            for line_type in self.line_types() {
                let holder = self.settings.tool(line_type).holder;
                if tools.get(holder as usize - 1) == Some(&Tool::Empty) {
                    problems.push(tr_args(
                        "Holder {number} is empty, but the {kind} lines need a tool there.",
                        &[
                            ("number", &holder.to_string()),
                            ("kind", &line_type.label()),
                        ],
                    ));
                }
            }
        }
        if let Some(error) = &self.error {
            problems.push(error.clone());
        }
        problems
    }

    fn progress_section(&self, ui: &mut Ui) {
        if let Some(job) = &self.job {
            let progress = job.progress();
            let percent = format!("{:.0} %", progress.fraction() * 100.0);
            let text = match progress.phase {
                JobPhase::Starting => tr("Starting…"),
                JobPhase::Cutting => tr_args("Cutting… {percent}", &[("percent", &percent)]),
                JobPhase::Stopping => tr("Stopping after the current part…"),
                _ => tr("Returning to the start…"),
            };
            ui.add(egui::ProgressBar::new(progress.fraction()).text(text));
        } else if let Some(phase) = &self.result {
            let (text, color) = match phase {
                JobPhase::Done => (
                    tr("Done. Unload the mat with the cutter's load button."),
                    GREEN,
                ),
                JobPhase::Cancelled => (tr("Stopped."), AMBER),
                JobPhase::Unloaded => (tr("The mat was unloaded: the job stopped."), RED),
                JobPhase::Failed(message) => (
                    tr_args("The job failed: {error}", &[("error", message)]),
                    RED,
                ),
                _ => return,
            };
            ui.label(RichText::new(text).color(color).strong());
        }
    }
}

impl Drop for SendToCutter {
    fn drop(&mut self) {
        if let Some(monitor) = self.monitor.take() {
            monitor.stop();
        }
    }
}
