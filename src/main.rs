#[macro_use]
mod i18n;
mod app;
mod diff;
mod git;

use eframe::egui;
use std::path::PathBuf;
use std::process::ExitCode;

fn run() -> git::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    match first.as_deref().and_then(|arg| arg.to_str()) {
        Some("--version") => {
            println!("GuIT {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--sequence-editor" | "--message-editor") => {
            let file = args.next().ok_or("Git did not provide an editor file")?;
            let key = if first.as_deref() == Some(git::os("--sequence-editor")) {
                "GUIT_REBASE_PLAN"
            } else {
                "GUIT_REBASE_MESSAGE"
            };
            let text = std::env::var(key).map_err(git::err)?;
            return std::fs::write(file, text).map_err(git::err);
        }
        _ => {}
    }
    let executable = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .unwrap_or(std::env::current_exe().map_err(git::err)?);
    let executable = executable.canonicalize().map_err(git::err)?;
    let root = executable
        .parent()
        .ok_or(tr!("GuIT directory was not found", "Не найдена папка GuIT"))?;
    let (git, lock) = git::Git::load(root)?;
    i18n::set_russian(git.settings.russian);
    if first.as_deref() == Some(git::os("--portable-path")) {
        println!("{}", git.home.display());
        return Ok(());
    }
    let initial = first.map(PathBuf::from);
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../packaging/guit.png"))
        .map_err(git::err)?;
    let wayland = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()));
    let options = eframe::NativeOptions {
        vsync: !wayland,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 800.0])
            .with_min_inner_size([850.0, 570.0])
            .with_app_id("io.guit.GuIT")
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "GuIT",
        options,
        Box::new(move |context| {
            app::style(&context.egui_ctx, git.settings.light);
            Ok(Box::new(app::App::new(git, lock, initial)))
        }),
    )
    .map_err(git::err)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("GuIT: {message}");
            ExitCode::FAILURE
        }
    }
}
