mod app;
mod backend;
mod logging;
mod ui;

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use eframe::egui;

use crate::ui::theme::Theme;

fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("rusticlens {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    logging::init();
    rl_core::ensure_plugins_dir();
    rl_core::write_example_manifest_if_missing();

    let backend = backend::spawn_backend();

    let settings = rl_core::load_settings();
    let size = [
        settings.window_width.unwrap_or(1400.0),
        settings.window_height.unwrap_or(900.0),
    ];
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size(size)
        .with_title("rusticlens");
    if let (Some(x), Some(y)) = (settings.window_x, settings.window_y) {
        viewport = viewport.with_position([x, y]);
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "rusticlens",
        native_options,
        Box::new(|cc| {
            Theme::install_fonts(&cc.egui_ctx);
            Theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::RusticlensApp::new(backend)))
        }),
    )
}
