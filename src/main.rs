#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod gpu;
mod icons;
mod library_view;
mod settings_view;
mod text_view;
mod ui_kit;

use eframe::egui;

fn main() -> eframe::Result {
    let started = std::time::Instant::now();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let initial = std::env::args_os().nth(1).map(std::path::PathBuf::from);

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title("Manga Readers Room")
            .with_inner_size([1280.0, 900.0])
            .with_min_inner_size([400.0, 300.0])
            .with_drag_and_drop(true)
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!(
                    "../packaging/icons/icon-256.png"
                ))
                .unwrap_or_default(),
            ),
        ..Default::default()
    };
    eframe::run_native(
        // internal id (window class, eframe storage): keep it, the title above is what shows
        "MangaReadersRoom",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, initial, started)?))),
    )
}
