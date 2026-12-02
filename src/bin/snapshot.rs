use std::time::Duration;

use cpui::{Context, Offscreen};
use folio_press::app::{FolioApp, folio_theme};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let width: f32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1440.0);
    let height: f32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(900.0);
    let mut app = FolioApp::new();
    if args.iter().any(|a| a == "edit") {
        app.begin_edit();
    }
    if args.iter().any(|a| a == "source") {
        app.show_source();
    }
    let mut target = Offscreen::new(width, height, 1.0).expect("offscreen");
    let mut ctx = Context::new(folio_theme());
    for frame in 0..260 {
        ctx.frame(&mut target, &mut app);
        if frame % 20 == 0 {
            eprintln!("frame {frame}");
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let snapshot = target.snapshot();
    let mut rgba = Vec::with_capacity(snapshot.pixels.len() * 4);
    for pixel in &snapshot.pixels {
        let a = (pixel >> 24) as u8;
        let r = (pixel >> 16) as u8;
        let g = (pixel >> 8) as u8;
        let b = *pixel as u8;
        rgba.extend_from_slice(&[r, g, b, a]);
    }
    std::fs::create_dir_all("out").expect("out dir");
    let file = std::fs::File::create("out/ui-snapshot.png").expect("create");
    let mut encoder = png::Encoder::new(
        std::io::BufWriter::new(file),
        snapshot.width,
        snapshot.height,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&rgba)
        .unwrap();
    println!(
        "wrote out/ui-snapshot.png {}x{}",
        snapshot.width, snapshot.height
    );
}
