use cpui::{Appearance, Bitmap, Locale, Options};
use folio_press::app::{FolioApp, folio_theme};

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("Folio Press — Markdown 出版工作台")
        .size(1280, 800)
        .min_size(1100, 720)
        .appearance(Appearance::Dark)
        .locale(Locale::zh_cn())
        .theme(folio_theme())
        .icon(Bitmap::from_png(include_bytes!("../assets/folio-icon-64.png")).expect("app icon"));
    cpui::run(options, FolioApp::new())
}
