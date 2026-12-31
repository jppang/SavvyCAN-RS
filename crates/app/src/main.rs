// SavvyCAN-RS: a Rust/egui CAN bus analyzer speaking the GVRET serial/TCP protocol.

mod app;
mod transport;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 560.0])
            .with_title("SavvyCAN-RS - GVRET CAN Analyzer"),
        ..Default::default()
    };
    eframe::run_native(
        "SavvyCAN-RS",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
