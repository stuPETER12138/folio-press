use std::path::PathBuf;
use std::time::Instant;

use typst::World;
use typst::diag::{FileError, FileResult, SourceDiagnostic, Warned};
use typst::foundations::{Bytes, Datetime, Dict, Duration, IntoValue};
use typst::syntax::{FileId, Source};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt};
use typst_kit::fonts::{self, FontStore};
use typst_layout::PagedDocument;

use crate::markdown::RenderedDoc;

#[derive(Clone, Debug)]
pub struct PreviewPage {
    pub width: u32,
    pub height: u32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct CompiledDoc {
    pub pages: Vec<PreviewPage>,
    pub pdf: Vec<u8>,
    pub warnings: Vec<String>,
    pub elapsed_ms: u128,
}

pub struct TypstRenderer {
    fonts: FontStore,
}

impl TypstRenderer {
    pub fn new() -> Result<Self, String> {
        let start = Instant::now();
        let mut fonts = FontStore::new();
        fonts.extend(fonts::embedded());
        fonts.extend(fonts::system());
        eprintln!(
            "typst font scan: {} ms, {} faces",
            start.elapsed().as_millis(),
            fonts.book().families().count()
        );
        Ok(Self { fonts })
    }

    pub fn compile(&self, doc: &RenderedDoc, pixels_per_pt: f32) -> Result<CompiledDoc, String> {
        let start = Instant::now();
        let source = Source::detached(&doc.source);
        let mut inputs = Dict::new();
        for asset in &doc.assets {
            inputs.insert(
                asset.name.clone().into(),
                Bytes::new(asset.bytes.clone()).into_value(),
            );
        }
        let library = Library::builder().with_inputs(inputs).build();
        let world = FolioWorld {
            fonts: &self.fonts,
            library: LazyHash::new(library),
            source: source.clone(),
        };

        let Warned { output, warnings } = typst::compile::<PagedDocument>(&world);
        let warnings = warnings
            .iter()
            .map(|diag| format_diagnostic(diag, &source))
            .filter(|warning| !warning.contains("unknown font family"))
            .collect::<Vec<_>>();
        let document = match output {
            Ok(doc) => doc,
            Err(errors) => {
                let messages = errors
                    .iter()
                    .map(|diag| format_diagnostic(diag, &source))
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(if messages.is_empty() {
                    "排版编译失败".to_owned()
                } else {
                    messages
                });
            }
        };

        let pdf = match typst_pdf::pdf(&document, &Default::default()) {
            Ok(pdf) => pdf,
            Err(errors) => {
                let messages = errors
                    .iter()
                    .map(|diag| format_diagnostic(diag, &source))
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(format!("PDF 生成失败：\n{messages}"));
            }
        };

        let mut pages = Vec::with_capacity(document.pages().len());
        for page in document.pages() {
            let size = page.frame.size();
            let width_pt = size.x.to_pt() as f32;
            let height_pt = size.y.to_pt() as f32;
            let scale = pixels_per_pt.clamp(0.25, 4.0);
            let pixmap = typst_render::render(
                page,
                &typst_render::RenderOptions {
                    pixel_per_pt: (scale as f64).into(),
                    render_bleed: false,
                },
            );
            pages.push(PreviewPage {
                width: pixmap.width(),
                height: pixmap.height(),
                width_pt,
                height_pt,
                rgba: pixmap.data().to_vec(),
            });
        }

        Ok(CompiledDoc {
            pages,
            pdf,
            warnings,
            elapsed_ms: start.elapsed().as_millis(),
        })
    }
}

struct FolioWorld<'a> {
    fonts: &'a FontStore,
    library: LazyHash<Library>,
    source: Source,
}

impl World for FolioWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        self.source.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.source.id() {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(PathBuf::from(format!(
                "virtual file {id:?}"
            ))))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        Err(FileError::NotFound(PathBuf::from(format!(
            "virtual file {id:?}"
        ))))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

fn format_diagnostic(diag: &SourceDiagnostic, source: &Source) -> String {
    let mut out = String::new();
    if let Some(range) = source_range(diag, source) {
        let (line, column) = source
            .lines()
            .byte_to_line_column(range.start)
            .map(|(line, column)| (line + 1, column + 1))
            .unwrap_or((1, 1));
        out.push_str(&format!("第 {line} 行，第 {column} 列："));
    }
    out.push_str(diag.message.as_str());
    if let Some(hint) = diag.hints.first() {
        out.push_str(&format!("（提示：{}）", hint.v));
    }
    out
}

fn source_range(diag: &SourceDiagnostic, source: &Source) -> Option<std::ops::Range<usize>> {
    match diag.span.get() {
        typst::syntax::DiagSpanKind::Range { id, range } if id == source.id() => Some(range),
        typst::syntax::DiagSpanKind::Number { id, num, sub_range } if id == source.id() => {
            source.range(num, sub_range)
        }
        _ => None,
    }
}
