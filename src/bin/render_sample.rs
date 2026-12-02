use std::path::PathBuf;

use folio_press::images::ImageCache;
use folio_press::markdown::{BuildRequest, render_markdown};
use folio_press::settings::Settings;
use folio_press::typst_engine::TypstRenderer;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let arg = std::env::args().nth(1);
    let md_path = arg
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("assets/sample.md"));
    let markdown = std::fs::read_to_string(&md_path).expect("read markdown");
    let base_dir = md_path.parent().unwrap_or(&root).to_path_buf();
    let stem = md_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sample")
        .to_owned();
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();

    let settings = Settings::default();
    let cache = ImageCache::new();
    let doc = render_markdown(BuildRequest {
        markdown: &markdown,
        base_dir,
        file_stem: Some(stem.clone()),
        settings: &settings,
        images: &cache,
    });
    std::fs::write(out.join(format!("{stem}.typ")), &doc.source).unwrap();
    println!(
        "doc: {} chars, {} words, {} min, {} images, {} headings, {} warnings",
        doc.stats.chars,
        doc.stats.words,
        doc.stats.reading_minutes,
        doc.assets.len(),
        doc.outline.len(),
        doc.warnings.len()
    );
    for asset in &doc.assets {
        let ext = asset.name.rsplit('.').next().unwrap_or("bin");
        let _ = std::fs::write(
            out.join(format!("asset-{}.{}", asset.name, ext)),
            &asset.bytes,
        );
    }
    for warning in &doc.warnings {
        println!("warning: {warning}");
    }

    let renderer = TypstRenderer::new().expect("engine");
    let compiled = match renderer.compile(&doc, 1.6) {
        Ok(doc) => doc,
        Err(err) => {
            eprintln!("COMPILE FAILED:\n{err}");
            std::process::exit(1);
        }
    };
    println!(
        "compiled {} pages in {} ms, PDF {} KB",
        compiled.pages.len(),
        compiled.elapsed_ms,
        compiled.pdf.len() / 1024
    );
    for warning in &compiled.warnings {
        println!("typst warning: {warning}");
    }

    std::fs::write(out.join(format!("{stem}.pdf")), &compiled.pdf).unwrap();
    for (i, page) in compiled.pages.iter().enumerate() {
        let path = out.join(format!("{stem}-page-{:02}.png", i + 1));
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), page.width, page.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&page.rgba)
            .unwrap();
        println!("wrote {} ({}x{})", path.display(), page.width, page.height);
    }
}
