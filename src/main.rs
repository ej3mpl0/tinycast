//! Tinycast for Windows: a native, keyboard-first launcher.
//!
//! A port of the macOS app (github.com/abue-ammar/tinycast) to Win32 + egui. The palette is one
//! borderless, transparent, always-on-top window that is shown and hidden rather than recreated,
//! so summoning it costs a `SetWindowPos`, not a window creation.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// egui 0.37 deprecates `Id::new` in favour of salts; plain string ids are what this UI needs.
#![allow(deprecated)]

mod config;
mod extensions;
mod features;
mod i18n;
mod logging;
mod paths;
mod platform;
mod search;
mod state;
mod theme;
mod ui;

use eframe::egui;

fn main() {
    platform::dpi::make_process_dpi_aware();

    let args: Vec<String> = std::env::args().collect();
    let launched_at_login = args.iter().any(|a| a == "--autostart");

    if !platform::instance::acquire() {
        // Another Tinycast is running: ask it to show the palette, then leave.
        platform::instance::signal_existing();
        return;
    }

    logging::init();
    let (config, config_error, first_run) = config::load_or_create();
    i18n::init(&config.general.language);

    let viewport = egui::ViewportBuilder::default()
        .with_title("Tinycast")
        .with_app_id("Tinycast")
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_visible(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_minimize_button(false)
        .with_maximize_button(false)
        .with_close_button(false)
        .with_inner_size([theme::PANEL_WIDTH, theme::COMPACT_HEIGHT])
        .with_icon(ui::brand::window_icon());

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        centered: false,
        persist_window: false,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };

    let result = eframe::run_native(
        "Tinycast",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ui::TinycastApp::new(
                cc,
                config,
                config_error,
                first_run,
                launched_at_login,
            )))
        }),
    );
    if let Err(err) = result {
        logging::error(&format!("eframe exited with an error: {err}"));
        platform::dialogs::error_box("Tinycast", &format!("Tinycast could not start:\n{err}"));
    }
}
