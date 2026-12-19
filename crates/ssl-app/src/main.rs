//! Silhouette Studio Libre: design and cut for Silhouette cutters,
//! without an account or the cloud.

mod app;
mod canvas;
mod cut_preview;
mod dialogs;
mod render;
mod rulers;
mod send_cut;

use std::path::PathBuf;

use ssl_core::user_data::{Settings, desktop_languages, effective_language};

fn main() -> eframe::Result {
    let language = effective_language(&Settings::default().language(), &desktop_languages());
    ssl_core::i18n::set_language(&language);
    let open = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("silhouette-studio-libre")
            .with_title("Silhouette Studio Libre")
            .with_inner_size([1100.0, 750.0]),
        ..Default::default()
    };
    eframe::run_native(
        "silhouette-studio-libre",
        options,
        Box::new(|_| Ok(Box::new(app::App::new(open)))),
    )
}
