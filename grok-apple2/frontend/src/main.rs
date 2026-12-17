mod app;
mod audio;
mod binary;
mod cli;
mod debug_ui;
mod debugger;
mod gui;
mod input;
mod remote;
mod serial;
mod video;

use app::App;
use clap::Parser;
use cli::Cli;
use eframe::egui;
use grok_apple2_core::settings;

const TITLE: &str = "Apple ][ - Grok the Planet!";
/// Extra window height for the top toolbar, above the emulated display.
const TOOLBAR_HEIGHT: f32 = 28.0;

fn main() -> eframe::Result {
    let cli = Cli::parse();
    let debug = cli.debug_server().unwrap_or_else(|error| error.exit());
    let (slots, serial) = cli.peripherals().unwrap_or_else(|error| error.exit());
    let binary = cli
        .read_binary()
        .map_err(|error| eframe::Error::AppCreation(error.into()))?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([
                (settings::DISP_WIDTH * settings::DISP_SCALE) as f32,
                (settings::DISP_HEIGHT * settings::DISP_SCALE) as f32 + TOOLBAR_HEIGHT,
            ]),
        ..Default::default()
    };

    eframe::run_native(
        TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, binary, slots, serial, debug)?))),
    )
}
