use std::path::PathBuf;

use app::App;
use backend::ReaderBackend;

pub mod app;
pub mod backend;
mod panels;
mod theme;
mod worker;

pub use backend::create_reader;
use rospeek_core::RosPeekResult;

const ICON: &[u8] = include_bytes!("../assets/icon.png");

/// Spawns the GUI application.
///
/// # Arguments
/// * `bag` - Optional path to the bag file to open at startup.
pub fn spawn_app(bag: Option<PathBuf>) -> RosPeekResult<()> {
    let native_options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_title("rospeek")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([720.0, 480.0])
            .with_icon(eframe::icon_data::from_png_bytes(ICON)?),
        ..Default::default()
    };

    eframe::run_native(
        "rospeek-app",
        native_options,
        Box::new(|cc| {
            let mut app = App::<ReaderBackend>::new(&cc.egui_ctx);
            if let Some(bag) = bag {
                app.open(&cc.egui_ctx, bag);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI error: {e}"))
}
