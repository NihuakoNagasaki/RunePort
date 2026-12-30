#![windows_subsystem = "windows"]
use eframe::egui;
use runeport::{
    app::App,
    platform::{self, Instance},
    storage,
    ui::Desktop,
};
fn run() -> anyhow::Result<()> {
    let Some(instance) = Instance::acquire()? else {
        return Ok(());
    };
    let folder = storage::folder()?;
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|s| s == "--import-electron") {
        let exe = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("Укажите путь к electron.exe."))?;
        let source = folder.with_file_name("RunePort");
        let added = storage::import_electron(std::path::Path::new(&exe), &source, &folder)?;
        platform::message(&format!("Импорт завершён. Добавлено лобби — {added}."));
    }
    let app = App::load(folder)?;
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/runeport.png")).unwrap();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([1100., 760.])
            .with_min_inner_size([880., 640.]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "RunePort",
        options,
        Box::new(move |cc| Ok(Box::new(Desktop::new(cc, app, instance)?))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
fn main() {
    if let Err(e) = run() {
        platform::error(&format!("Не удалось запустить RunePort.\n{e:#}"));
    }
}
