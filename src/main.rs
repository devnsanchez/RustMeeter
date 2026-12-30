#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod app_audio;
mod audio;
mod dsp;
mod endpoints;
mod instance;
mod midi;
mod overlay;
mod profile;
mod rustpilot;
mod startup;
mod tray;
mod ui;
mod updates;
mod verify;
mod windows_audio;

const APP_VERSION: &str = concat!("RustMeeter ", env!("CARGO_PKG_VERSION"));

fn main() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    // The isolated MIDI port must never start another mixer or touch a profile.
    if args.get(1).is_some_and(|arg| arg == midi::relay::RELAY_ARG) {
        std::process::exit(i32::from(midi::relay::serve().is_err()));
    }
    if let Some(code) = updates::install::run_helper(&args) {
        std::process::exit(code);
    }
    let _midi_runtime = midi::keep_runtime();
    if args.len() == 4 && args[1] == "--verify" {
        if let Err(e) = verify::check(args[2].as_ref(), args[3].as_ref()) {
            let _ = std::fs::write(&args[3], e);
            std::process::exit(1)
        }
        return Ok(());
    }
    // Restoring a hidden window after an update is not a Windows sign-in.
    let autostart = args.len() == 2 && args[1] == "--autostart";
    let resume_hidden = args.len() == 2 && args[1] == updates::install::RESUME_HIDDEN;
    let Some(_instance) = instance::Instance::acquire(autostart || resume_hidden) else {
        return Ok(());
    };
    // --verify only inspects an existing session. The console owns the
    // driver and shuts down its streams before withdrawing the endpoints.
    let driver = ondes_pilote::Driver::start();
    if autostart
        && driver
            .as_ref()
            .is_err_and(|e| e == ondes_pilote::ALREADY_RUNNING)
    {
        return Ok(());
    }
    #[cfg(feature = "screenshots")]
    if driver.is_ok() {
        let started = std::time::Instant::now();
        while started.elapsed().as_secs() < 3
            && !audio::devices().is_ok_and(|d| d.inventory.complete())
        {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    let settings = ui::Settings::load();
    let hidden = resume_hidden || settings.starts_hidden(autostart);
    let opts = eframe::NativeOptions {
        viewport: settings.viewport(
            eframe::egui::ViewportBuilder::default()
                .with_inner_size([1376., 814.])
                .with_min_inner_size([990., 655.])
                .with_icon(
                    eframe::icon_data::from_png_bytes(include_bytes!("../assets/RustMeeter.png"))
                        .expect("Icône RustMeeter"),
                ),
            hidden,
        ),
        ..Default::default()
    };
    eframe::run_native(
        "RustMeeter",
        opts,
        Box::new(move |cc| {
            Ok(Box::new(ui::Console::new(
                cc, driver, autostart, hidden, settings,
            )))
        }),
    )
}
