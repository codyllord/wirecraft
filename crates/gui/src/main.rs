//! antenna-studio: desktop app. Usage: antenna-studio [project.toml]

mod app;
mod budget_view;
mod compare;
mod edit;
mod editor;
mod files;
mod form;
mod history;
mod loads;
mod optimise;
mod polar;
mod preview;
mod results;
mod smith;
mod station;
mod sweep_view;
mod worker;

fn main() -> eframe::Result {
    let file = std::env::args().nth(1);
    if matches!(file.as_deref(), Some("-h" | "--help")) {
        println!("usage: antenna-studio [project.toml | deck.nec]");
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("antenna-studio")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([1000.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "antenna-studio",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx, file)))),
    )
}
