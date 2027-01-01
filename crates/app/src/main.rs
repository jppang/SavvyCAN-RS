// SavvyCAN-RS: a Rust/egui CAN bus analyzer speaking the GVRET serial/TCP protocol.

mod app;
mod transport;

/// Window/taskbar icon embedded in the binary (transparent PNG, 256x256).
/// The .icns for the macOS Dock is produced from the same SVG by
/// `scripts/make-icons.sh` and bundled by `scripts/package-macos.sh`.
const APP_ICON_PNG: &[u8] =
    include_bytes!("../../../assets/icons/png/icon_256x256.png");

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(APP_ICON_PNG)
        .expect("embedded app icon assets/icons/png/icon_256x256.png is invalid");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 560.0])
            .with_title("SavvyCAN-RS - GVRET CAN Analyzer")
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "SavvyCAN-RS",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_icon_is_a_valid_transparent_png() {
        let icon = eframe::icon_data::from_png_bytes(APP_ICON_PNG).unwrap();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        // Top-left corner must be fully transparent (no backing square).
        assert_eq!(icon.rgba[3], 0);
    }
}
