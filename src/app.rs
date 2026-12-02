use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cpui::{
    Align, App, Bitmap, Color, FileDialog, FontWeight, IconName, Rect, Shortcut, Style,
    ToastPosition, Ui, Window,
};

use crate::markdown::{Meta, OutlineEntry, Stats};
use crate::settings::{Accent, AppSettings, FontFamily, MarginPreset, PageSize, Settings};
use crate::typst_engine::PreviewPage;
use crate::worker::{CompileJob, RenderOutput, WorkerEvent, schedule_with_debounce, start_worker};

const CANVAS: u32 = 0x0b0c0f;
const PAPER: u32 = 0xf7f2e8;
const SAGE: u32 = 0x9fbc9c;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Split,
    Preview,
    Source,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportKind {
    Pdf,
    Png,
}

struct Preview {
    pages: Vec<PreviewPage>,
    pdf: Vec<u8>,
    bitmaps: HashMap<usize, Bitmap>,
}

impl Preview {
    fn bitmap(&mut self, index: usize) -> Option<Bitmap> {
        if let Some(bitmap) = self.bitmaps.get(&index) {
            return Some(bitmap.clone());
        }
        let page = self.pages.get(index)?;
        let bitmap = Bitmap::from_rgba(page.width, page.height, page.rgba.clone())?;
        self.bitmaps.insert(index, bitmap.clone());
        Some(bitmap)
    }
}

pub struct FolioApp {
    markdown: String,
    path: Option<PathBuf>,
    base_dir: PathBuf,
    file_stem: Option<String>,
    settings: Settings,
    app_settings: AppSettings,
    job_tx: std::sync::mpsc::Sender<CompileJob>,
    event_rx: std::sync::mpsc::Receiver<WorkerEvent>,
    revision: Arc<AtomicU64>,
    current_revision: u64,
    compiled_revision: u64,
    pending: bool,
    compile_error: Option<String>,
    warnings: Vec<String>,
    preview: Option<Preview>,
    outline: Vec<OutlineEntry>,
    meta: Meta,
    stats: Stats,
    page: usize,
    zoom: f32,
    view: ViewMode,
    dirty: bool,
    saved_markdown: String,
    last_compile_ms: u128,
    request_open: bool,
    request_save: bool,
    request_export_pdf: bool,
    request_export_png: bool,
    export_after_compile: Option<ExportKind>,
    first_frame: bool,
    editor_editing: bool,
    edit_warmup: bool,
}

impl FolioApp {
    pub fn new() -> Self {
        let app_settings = AppSettings::load();
        let settings = app_settings.typeset.clone();
        let (markdown, path, base_dir, file_stem) = initial_document();
        let (job_tx, event_rx) = start_worker();
        Self {
            saved_markdown: markdown.clone(),
            markdown,
            path,
            base_dir,
            file_stem,
            settings,
            app_settings,
            job_tx,
            event_rx,
            revision: Arc::new(AtomicU64::new(0)),
            current_revision: 0,
            compiled_revision: 0,
            pending: false,
            compile_error: None,
            warnings: Vec::new(),
            preview: None,
            outline: Vec::new(),
            meta: Meta::default(),
            stats: Stats::default(),
            page: 0,
            zoom: 1.0,
            view: ViewMode::Split,
            dirty: false,
            last_compile_ms: 0,
            request_open: false,
            request_save: false,
            request_export_pdf: false,
            request_export_png: false,
            export_after_compile: None,
            first_frame: true,
            editor_editing: false,
            edit_warmup: false,
        }
    }

    pub fn begin_edit(&mut self) {
        self.editor_editing = true;
        self.edit_warmup = true;
    }

    pub fn show_source(&mut self) {
        self.view = ViewMode::Source;
    }

    fn schedule(&mut self, ui: &mut Ui<'_>, delay_ms: u64) {
        let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        self.current_revision = revision;
        self.pending = true;
        self.compile_error = None;
        let job = CompileJob {
            revision,
            markdown: self.markdown.clone(),
            base_dir: self.base_dir.clone(),
            file_stem: self.file_stem.clone(),
            settings: self.settings.clone(),
            pixels_per_pt: 1.55,
            waker: ui.waker(),
        };
        schedule_with_debounce(
            job,
            Duration::from_millis(delay_ms),
            self.revision.clone(),
            self.job_tx.clone(),
        );
    }

    fn drain_events(&mut self) {
        while let Ok(event) = self.event_rx.try_recv() {
            match event {
                WorkerEvent::Done(output) => self.accept_output(*output),
                WorkerEvent::Failed {
                    revision,
                    error,
                    warnings,
                    compile_ms,
                } => {
                    if revision >= self.current_revision {
                        self.pending = false;
                        self.compile_error = Some(error);
                        self.warnings = warnings;
                        self.last_compile_ms = compile_ms;
                        self.export_after_compile = None;
                    }
                }
            }
        }
    }

    fn accept_output(&mut self, output: RenderOutput) {
        if output.revision < self.current_revision {
            return;
        }
        self.preview = Some(Preview {
            pages: output.compiled.pages,
            pdf: output.compiled.pdf,
            bitmaps: HashMap::new(),
        });
        self.compiled_revision = output.revision;
        self.pending = false;
        self.compile_error = None;
        self.warnings = output
            .compiled
            .warnings
            .iter()
            .chain(output.warnings.iter())
            .cloned()
            .collect();
        self.outline = output.outline;
        self.meta = output.meta;
        self.stats = output.stats;
        self.last_compile_ms = output.compiled.elapsed_ms;
        if self.page >= self.preview.as_ref().map_or(0, |p| p.pages.len()) {
            self.page = 0;
        }
        match self.export_after_compile.take() {
            Some(ExportKind::Png) => self.request_export_png = true,
            Some(ExportKind::Pdf) => self.request_export_pdf = true,
            None => {}
        }
    }

    fn open_file(&mut self, path: PathBuf, ui: &mut Ui<'_>) {
        match std::fs::read_to_string(&path) {
            Ok(mut text) => {
                if text.starts_with('\u{feff}') {
                    text.remove(0);
                }
                self.markdown = text;
                self.saved_markdown = self.markdown.clone();
                self.path = Some(path.clone());
                self.base_dir = path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."));
                self.file_stem = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned);
                self.dirty = false;
                self.page = 0;
                self.editor_editing = false;
                self.app_settings.remember(&path);
                self.app_settings.typeset = self.settings.clone();
                self.app_settings.save();
                self.schedule(ui, 40);
            }
            Err(err) => {
                ui.toast("无法打开文件")
                    .description(format!("{err}"))
                    .danger();
            }
        }
    }

    fn save(&mut self, ui: &mut Ui<'_>) {
        if !self.dirty && self.path.is_some() {
            ui.toast("没有需要保存的修改");
            return;
        }
        if let Some(path) = self.path.clone() {
            match std::fs::write(&path, &self.markdown) {
                Ok(()) => {
                    self.saved_markdown = self.markdown.clone();
                    self.dirty = false;
                    self.app_settings.save();
                    ui.toast("已保存").description(path.display().to_string());
                }
                Err(err) => {
                    ui.toast("保存失败").description(format!("{err}")).danger();
                }
            }
        } else {
            self.request_save = true;
        }
    }

    fn on_style_change(&mut self, ui: &mut Ui<'_>) {
        self.app_settings.typeset = self.settings.clone();
        self.app_settings.save();
        self.schedule(ui, 80);
    }

    fn maybe_compile(&mut self, ui: &mut Ui<'_>) {
        if self.first_frame {
            self.first_frame = false;
            self.schedule(ui, 40);
        }
    }

    fn handle_shortcuts(&mut self, ui: &mut Ui<'_>) {
        if ui.shortcut_pressed(Shortcut::command('o')) {
            self.request_open = true;
        }
        if ui.shortcut_pressed(Shortcut::command('s').shift()) {
            self.request_save = true;
        } else if ui.shortcut_pressed(Shortcut::command('s')) {
            self.save(ui);
        }
        if ui.shortcut_pressed(Shortcut::command('e')) {
            if self.preview.is_some() && self.compiled_revision == self.current_revision {
                self.request_export_pdf = true;
            } else {
                self.export_after_compile = Some(ExportKind::Pdf);
                self.schedule(ui, 30);
                ui.toast("正在完成排版")
                    .description("完成后会打开 PDF 保存窗口");
            }
        }
    }

    fn dialogs(&mut self, ui: &mut Ui<'_>) {
        if self.request_open {
            self.request_open = false;
            let mut dialog = FileDialog::open_file()
                .title("打开 Markdown")
                .filter("Markdown", &["md", "markdown", "mdown", "mkd", "txt"]);
            if let Some(dir) = &self.app_settings.last_dir {
                dialog = dialog.directory(dir);
            }
            ui.show_file_dialog("open-md", dialog);
        }
        if self.request_save {
            self.request_save = false;
            let name = self
                .file_stem
                .clone()
                .map(|s| format!("{s}.md"))
                .unwrap_or_else(|| "untitled.md".into());
            ui.show_file_dialog(
                "save-md",
                FileDialog::save_file()
                    .title("保存 Markdown")
                    .file_name(name)
                    .filter("Markdown", &["md", "markdown"]),
            );
        }
        if self.request_export_pdf {
            self.request_export_pdf = false;
            let name = format!(
                "{}.pdf",
                export_stem(&self.meta.title, self.file_stem.as_deref())
            );
            let mut dialog = FileDialog::save_file()
                .title("导出 PDF")
                .file_name(name)
                .filter("PDF 文档", &["pdf"]);
            if let Some(dir) = &self.app_settings.last_dir {
                dialog = dialog.directory(dir);
            }
            ui.show_file_dialog("export-pdf", dialog);
        }
        if self.request_export_png {
            self.request_export_png = false;
            let mut dialog = FileDialog::open_folder().title("选择 PNG 页面保存文件夹");
            if let Some(dir) = &self.app_settings.last_dir {
                dialog = dialog.directory(dir);
            }
            ui.show_file_dialog("export-png", dialog);
        }

        if let Some([path]) = ui.file_dialog_result("open-md") {
            self.open_file(path.clone(), ui);
        }
        if let Some([path]) = ui.file_dialog_result("save-md") {
            let mut path = path.clone();
            if path.extension().is_none() {
                path.set_extension("md");
            }
            match std::fs::write(&path, &self.markdown) {
                Ok(()) => {
                    self.path = Some(path.clone());
                    self.base_dir = path
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| PathBuf::from("."));
                    self.file_stem = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned);
                    self.saved_markdown = self.markdown.clone();
                    self.dirty = false;
                    self.app_settings.remember(&path);
                    self.app_settings.save();
                    ui.toast("已保存").description(path.display().to_string());
                }
                Err(err) => {
                    ui.toast("保存失败").description(format!("{err}")).danger();
                }
            }
        }
        if let Some([path]) = ui.file_dialog_result("export-pdf") {
            let mut path = path.clone();
            if path.extension().is_none() {
                path.set_extension("pdf");
            }
            let Some(preview) = &self.preview else {
                ui.toast("还没有可导出的页面").danger();
                return;
            };
            match std::fs::write(&path, &preview.pdf) {
                Ok(()) => {
                    self.app_settings.last_dir = path.parent().map(Path::to_path_buf);
                    self.app_settings.save();
                    ui.toast("PDF 已导出")
                        .description(path.display().to_string())
                        .success();
                }
                Err(err) => {
                    ui.toast("PDF 写入失败")
                        .description(format!("{err}"))
                        .danger();
                }
            }
        }
        if let Some([folder]) = ui.file_dialog_result("export-png") {
            let folder = folder.clone();
            let Some(preview) = &self.preview else {
                ui.toast("还没有可导出的页面").danger();
                return;
            };
            let target = folder.join(export_stem(&self.meta.title, self.file_stem.as_deref()));
            if let Err(err) = std::fs::create_dir_all(&target) {
                ui.toast("无法创建文件夹")
                    .description(format!("{err}"))
                    .danger();
                return;
            }
            let mut count = 0;
            for (i, page) in preview.pages.iter().enumerate() {
                let path = target.join(format!("page-{:02}.png", i + 1));
                let Ok(file) = std::fs::File::create(&path) else {
                    continue;
                };
                let mut encoder =
                    png::Encoder::new(std::io::BufWriter::new(file), page.width, page.height);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                if let Ok(mut writer) = encoder.write_header() {
                    if writer.write_image_data(&page.rgba).is_ok() {
                        count += 1;
                    }
                }
            }
            self.app_settings.last_dir = Some(folder);
            self.app_settings.save();
            ui.toast("PNG 页面已导出")
                .description(format!("{} 页 · {}", count, target.display()))
                .success();
        }
    }

    fn header(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.container(
            Style::row()
                .w_fill()
                .h(64)
                .px(22)
                .items_center()
                .justify_between()
                .bg(theme.surface),
        )
        .children(|ui| {
            ui.row().items_center().gap(12).children(|ui| {
                ui.canvas(32, 32).paint(|p| {
                    let accent = p.theme().accent;
                    p.rounded(Rect::new(0.0, 0.0, 32.0, 32.0), 8.0, accent);
                    p.rounded(Rect::new(8.0, 6.0, 16.0, 20.0), 2.0, Color::hex(PAPER));
                    for i in 0..3 {
                        p.rounded(
                            Rect::new(12.0, 11.0 + i as f32 * 4.0, 8.0 - i as f32 * 1.5, 1.2),
                            0.6,
                            accent.alpha(0.65),
                        );
                    }
                });
                ui.column().gap(1).children(|ui| {
                    ui.text("Folio Press")
                        .text_size(17.5)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground);
                    ui.text("MARKDOWN TYPESETTING STUDIO")
                        .text_size(7.0)
                        .text_color(theme.muted_foreground);
                });
            });

            ui.container(Style::row().gap(2).p(3).rounded(9).bg(theme.muted))
                .children(|ui| {
                    for (mode, label) in [
                        (ViewMode::Split, "分栏"),
                        (ViewMode::Preview, "预览"),
                        (ViewMode::Source, "源码"),
                    ] {
                        let selected = self.view == mode;
                        let button = if selected {
                            ui.button(label).small().w(54).outline()
                        } else {
                            ui.button(label).small().w(54).ghost()
                        };
                        if button.clicked() && self.view != mode {
                            self.view = mode;
                        }
                    }
                });

            ui.row().items_center().gap(8).children(|ui| {
                let (dot, label) = if self.compile_error.is_some() {
                    (theme.danger, "排版错误".to_owned())
                } else if self.pending {
                    (theme.warning, "排版中".to_owned())
                } else if self.preview.is_some() {
                    (theme.success, "已排版".to_owned())
                } else {
                    (theme.muted_foreground, "准备中".to_owned())
                };
                ui.row().items_center().gap(6).children(|ui| {
                    ui.canvas(8, 8).paint(|p| {
                        let c = dot;
                        p.rounded(Rect::new(0.8, 0.8, 6.4, 6.4), 3.2, c);
                    });
                    ui.text(label)
                        .text_size(10.0)
                        .text_color(theme.muted_foreground);
                });
                if ui
                    .button("打开")
                    .small()
                    .outline()
                    .icon(IconName::FolderOpen)
                    .clicked()
                {
                    self.request_open = true;
                }
                if ui
                    .button("导出 PDF")
                    .small()
                    .primary()
                    .icon(IconName::Download)
                    .clicked()
                {
                    if self.preview.is_some() && self.compiled_revision == self.current_revision {
                        self.request_export_pdf = true;
                    } else {
                        self.export_after_compile = Some(ExportKind::Pdf);
                        self.schedule(ui, 30);
                    }
                }
            });
        });
    }

    fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let outline_h = ((ui.window_size().1 - 618.0).max(70.0)).min(220.0);
        ui.container(
            Style::column()
                .w(264)
                .h_fill()
                .p(18)
                .gap(14)
                .bg(theme.background),
        )
        .children(|ui| {
            eyebrow(ui, "DOCUMENT");
            ui.container(
                Style::column()
                    .w_fill()
                    .p(12)
                    .gap(5)
                    .bg(theme.surface)
                    .rounded(9)
                    .border(1, theme.border),
            )
            .children(|ui| {
                let fallback_name = if self.meta.title.trim().is_empty() {
                    "未命名文稿.md".to_owned()
                } else {
                    format!("{}.md", self.meta.title)
                };
                let name = self
                    .path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    .map(str::to_owned)
                    .unwrap_or(fallback_name);
                ui.text(name)
                    .w_fill()
                    .truncate()
                    .text_size(13.0)
                    .font_weight(FontWeight::SEMIBOLD);
                let location = self
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "从示例开始".into());
                ui.text(location)
                    .w_fill()
                    .truncate()
                    .text_size(8.5)
                    .text_color(theme.muted_foreground);
                ui.text(format!(
                    "{} 字 · {} 页 · {} 分钟阅读",
                    self.stats.chars,
                    self.preview.as_ref().map_or(0, |p| p.pages.len()),
                    self.stats.reading_minutes.max(1)
                ))
                .text_size(9.0)
                .text_color(theme.muted_foreground);
                ui.row().items_center().gap(6).children(|ui| {
                    if ui
                        .button("保存")
                        .small()
                        .ghost()
                        .icon(IconName::Save)
                        .disabled(!self.dirty)
                        .clicked()
                    {
                        self.save(ui);
                    }
                    if ui.button("另存为").small().ghost().clicked() {
                        self.request_save = true;
                    }
                    ui.spacer();
                    if self.dirty {
                        ui.text("● 未保存").text_size(8.0).text_color(theme.warning);
                    }
                });
            });

            eyebrow(ui, "PAPER");
            ui.container(
                Style::column()
                    .w_fill()
                    .p(12)
                    .gap(9)
                    .bg(theme.surface)
                    .rounded(9)
                    .border(1, theme.border),
            )
            .children(|ui| {
                ui.row().gap(3).children(|ui| {
                    for page in [PageSize::A4, PageSize::A5, PageSize::Letter] {
                        let on = self.settings.page == page;
                        if style_button(ui, page.label(), on) && !on {
                            self.settings.page = page;
                            self.on_style_change(ui);
                        }
                    }
                });
                ui.row().gap(3).children(|ui| {
                    for m in [
                        MarginPreset::Narrow,
                        MarginPreset::Balanced,
                        MarginPreset::Wide,
                    ] {
                        let on = self.settings.margin == m;
                        if style_button(ui, m.label(), on) && !on {
                            self.settings.margin = m;
                            self.on_style_change(ui);
                        }
                    }
                });
                ui.row().gap(3).children(|ui| {
                    for f in [FontFamily::Serif, FontFamily::Sans] {
                        let on = self.settings.font == f;
                        let label = if f.serif() { "衬线" } else { "无衬线" };
                        if style_button(ui, label, on) && !on {
                            self.settings.font = f;
                            self.on_style_change(ui);
                        }
                    }
                });
                ui.row().items_center().gap(8).children(|ui| {
                    ui.text("主色")
                        .text_size(8.5)
                        .text_color(theme.muted_foreground);
                    for accent in [
                        Accent::Vermilion,
                        Accent::Pine,
                        Accent::Indigo,
                        Accent::Amber,
                        Accent::Ink,
                    ] {
                        let on = self.settings.accent == accent;
                        let ring = theme.foreground;
                        let color = Color::hex(accent.hex());
                        let resp = ui.canvas(17, 17).paint(|p| {
                            p.rounded(
                                Rect::new(0.5, 0.5, 16.0, 16.0),
                                8.0,
                                if on { ring } else { theme.border },
                            );
                            p.rounded(Rect::new(2.4, 2.4, 12.2, 12.2), 6.1, color);
                        });
                        if resp.clicked() && !on {
                            self.settings.accent = accent;
                            self.on_style_change(ui);
                        }
                    }
                });
                let mut changed = false;
                ui.row().w_fill().gap(12).children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        changed |= ui.switch(&mut self.settings.cover, "封面").changed();
                        changed |= ui.switch(&mut self.settings.toc, "目录").changed();
                    });
                    ui.column().w_fill().gap(4).children(|ui| {
                        changed |= ui
                            .switch(&mut self.settings.running_header, "页眉")
                            .changed();
                        changed |= ui.switch(&mut self.settings.page_numbers, "页码").changed();
                    });
                });
                if changed {
                    self.on_style_change(ui);
                }
                ui.row().items_center().gap(6).children(|ui| {
                    if ui
                        .button("PNG 页面")
                        .small()
                        .ghost()
                        .icon(IconName::Image)
                        .disabled(self.preview.is_none())
                        .clicked()
                    {
                        if self.pending {
                            self.export_after_compile = Some(ExportKind::Png);
                        } else {
                            self.request_export_png = true;
                        }
                    }
                    ui.spacer();
                    if ui
                        .button("重排")
                        .small()
                        .ghost()
                        .icon(IconName::Loader)
                        .clicked()
                    {
                        self.schedule(ui, 0);
                    }
                });
            });

            eyebrow(ui, "OUTLINE");
            ui.scroll()
                .style(Style::column().w_fill().h(outline_h))
                .children(|ui| {
                    ui.column().w_fill().gap(1).children(|ui| {
                        if self.outline.is_empty() {
                            ui.text("标题会出现在这里")
                                .text_size(9.0)
                                .text_color(theme.muted_foreground);
                        }
                        for entry in &self.outline {
                            let pad = 2.0 + (entry.level.saturating_sub(1) as f32) * 10.0;
                            ui.container(
                                Style::row()
                                    .w_fill()
                                    .pl(pad)
                                    .py(3)
                                    .items_center()
                                    .rounded(4),
                            )
                            .children(|ui| {
                                ui.text(entry.text.clone())
                                    .w_fill()
                                    .truncate()
                                    .text_size(if entry.level == 1 { 10.5 } else { 9.5 })
                                    .font_weight(if entry.level == 1 {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if entry.level == 1 {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    });
                            });
                        }
                    });
                });
        });
    }

    fn workspace(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        if self.view == ViewMode::Source {
            self.editor(ui, &theme);
            return;
        }
        ui.row().w_fill().h_fill().children(|ui| {
            if self.view == ViewMode::Split {
                self.editor(ui, &theme);
            }
            self.preview(ui, &theme);
        });
    }

    fn editor(&mut self, ui: &mut Ui<'_>, theme: &cpui::Theme) {
        let (window_w, h) = ui.window_size();
        let editor_w = editor_width(window_w);
        let rows = (((h - 190.0).max(200.0)) / 20.0).clamp(10.0, 42.0) as u32;
        let mut column = Style::column().h_fill().p(16).gap(10).bg(theme.surface);
        column = if self.view == ViewMode::Source {
            column.w_fill()
        } else {
            column.w(editor_w)
        };
        ui.container(column)
        .children(|ui| {
            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.row().items_center().gap(7).children(|ui| {
                    ui.icon(IconName::Markdown).size(14).text_color(theme.accent);
                    ui.text("MARKDOWN")
                        .text_size(8.0)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground);
                });
                ui.row().items_center().gap(8).children(|ui| {
                    ui.text(format!("{} 字符", self.markdown.chars().count()))
                        .text_size(8.0)
                        .text_color(theme.muted_foreground);
                    if ui
                        .button(if self.editor_editing { "完成" } else { "编辑" })
                        .small()
                        .outline()
                        .icon(if self.editor_editing {
                            IconName::Check
                        } else {
                            IconName::Edit
                        })
                        .clicked()
                    {
                        self.editor_editing = !self.editor_editing;
                        if self.editor_editing {
                            // The text input starts its caret at the end. Let it
                            // initialize once with an empty value so the next
                            // frame opens at line one instead of scrolled to the
                            // bottom of the document.
                            self.edit_warmup = true;
                            ui.waker().wake();
                        }
                    }
                    if ui
                        .button("保存")
                        .small()
                        .ghost()
                        .icon(IconName::Save)
                        .clicked()
                    {
                        self.save(ui);
                    }
                });
            });
            if self.editor_editing {
                if self.edit_warmup {
                    self.edit_warmup = false;
                    let mut seed = String::new();
                    ui.text_input(&mut seed).w(1);
                } else {
                    let input = ui
                        .textarea(&mut self.markdown)
                        .multiline(rows)
                        .placeholder("在这里写下 Markdown…\n\n# 标题\n公式 $E=mc^2$、表格、图片与 Mermaid 流程图都会出现在右侧。");
                    if input.changed() {
                        self.dirty = self.markdown != self.saved_markdown;
                        self.schedule(ui, 300);
                    }
                }
            } else {
                self.source_view(ui, theme);
            }
            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.text(if self.editor_editing {
                    "编辑时 Ctrl+Home 回到开头 · Ctrl+S 保存"
                } else {
                    "只读源码视图 · 点“编辑”开始修改"
                })
                .text_size(8.0)
                .text_color(theme.muted_foreground);
                ui.text(format!("{} 行", self.markdown.lines().count()))
                    .text_size(8.0)
                    .text_color(theme.muted_foreground);
            });
        });
    }

    fn source_view(&mut self, ui: &mut Ui<'_>, theme: &cpui::Theme) {
        let lines: Vec<String> = self.markdown.lines().map(str::to_owned).collect();
        ui.container(
            Style::column()
                .w_fill()
                .h_fill()
                .rounded(7)
                .border(1, theme.border)
                .bg(theme.background),
        )
        .children(|ui| {
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.container(Style::column().w_fill().p(10).gap(1))
                    .children(|ui| {
                        for (i, line) in lines.iter().enumerate() {
                            let trimmed = line.trim_start();
                            let (color, weight, size) = if trimmed.starts_with('#') {
                                (theme.accent, FontWeight::SEMIBOLD, 10.4)
                            } else if trimmed.starts_with("```") {
                                (Color::hex(SAGE), FontWeight::MEDIUM, 9.3)
                            } else if trimmed.starts_with('>') {
                                (theme.muted_foreground, FontWeight::NORMAL, 9.3)
                            } else if trimmed.starts_with('|') {
                                (theme.muted_foreground, FontWeight::NORMAL, 9.2)
                            } else {
                                (theme.foreground.alpha(0.92), FontWeight::NORMAL, 9.4)
                            };
                            ui.row().w_fill().items_start().gap(8).children(|ui| {
                                ui.text(format!("{:>3}", i + 1))
                                    .mono()
                                    .text_size(7.6)
                                    .text_color(theme.muted_foreground.alpha(0.55))
                                    .w(24)
                                    .text_align(Align::End);
                                ui.text(line.clone())
                                    .mono()
                                    .text_size(size)
                                    .font_weight(weight)
                                    .text_color(color)
                                    .w_fill();
                            });
                        }
                    });
            });
        });
    }

    fn preview(&mut self, ui: &mut Ui<'_>, theme: &cpui::Theme) {
        ui.container(
            Style::column()
                .w_fill()
                .h_fill()
                .bg(Color::hex(CANVAS))
                .gap(0),
        )
        .children(|ui| {
            self.preview_toolbar(ui, theme);
            ui.separator();
            if let Some(error) = self.compile_error.clone() {
                self.error_page(ui, theme, &error);
                return;
            }
            let (window_w, window_h) = ui.window_size();
            let panel_w = if self.view == ViewMode::Preview {
                window_w - 264.0
            } else {
                window_w - 264.0 - editor_width(window_w)
            }
            .max(240.0);
            let panel_h = (window_h - 64.0 - 32.0 - 46.0).max(200.0);
            let Some(preview) = self.preview.as_mut() else {
                self.loading_page(ui, theme);
                return;
            };
            if preview.pages.is_empty() {
                self.loading_page(ui, theme);
                return;
            }
            let page_index = self.page.min(preview.pages.len() - 1);
            let page_pt_w = preview.pages[page_index].width_pt;
            let page_pt_h = preview.pages[page_index].height_pt;
            let page_count = preview.pages.len();
            let fit = ((panel_w - 76.0) / page_pt_w)
                .min((panel_h - 70.0) / page_pt_h)
                .clamp(0.25, 2.5);
            let display_w = page_pt_w * fit * self.zoom;
            let display_h = page_pt_h * fit * self.zoom;
            let bitmap = preview.bitmap(page_index);
            let pending = self.pending;
            let warnings = self.warnings.len();
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.container(Style::column().w_fill().py(26).gap(10).items_center())
                    .children(|ui| {
                        if pending {
                            ui.container(
                                Style::row()
                                    .items_center()
                                    .gap(6)
                                    .px(9)
                                    .py(3)
                                    .rounded(9999)
                                    .bg(theme.muted),
                            )
                            .children(|ui| {
                                ui.spinner();
                                ui.text("正在重新排版")
                                    .text_size(8.5)
                                    .text_color(theme.muted_foreground);
                            });
                        }
                        if let Some(bitmap) = bitmap {
                            ui.container(
                                Style::column().bg(Color::hex(0xffffff)).rounded(1).shadow(
                                    16,
                                    4,
                                    theme.shadow,
                                ),
                            )
                            .children(|ui| {
                                ui.image(&bitmap).w(display_w).h(display_h);
                            });
                        } else {
                            ui.spinner();
                        }
                        ui.row().items_center().gap(10).children(|ui| {
                            ui.text(format!("第 {} / {} 页", page_index + 1, page_count))
                                .text_size(8.5)
                                .text_color(theme.muted_foreground);
                            ui.canvas(3, 3).paint(|p| {
                                p.rounded(
                                    Rect::new(0.0, 0.0, 3.0, 3.0),
                                    1.5,
                                    theme.muted_foreground.alpha(0.5),
                                )
                            });
                            ui.text(format!(
                                "{} × {} mm",
                                (page_pt_w / 72.0 * 25.4).round(),
                                (page_pt_h / 72.0 * 25.4).round()
                            ))
                            .text_size(8.5)
                            .text_color(theme.muted_foreground);
                            if warnings > 0 {
                                ui.text(format!("{warnings} 条提醒"))
                                    .text_size(8.5)
                                    .text_color(theme.warning);
                            }
                        });
                    });
            });
            let _ = theme;
        });
    }

    fn preview_toolbar(&mut self, ui: &mut Ui<'_>, theme: &cpui::Theme) {
        let pages = self.preview.as_ref().map_or(0, |p| p.pages.len());
        ui.container(
            Style::row()
                .w_fill()
                .h(46)
                .px(16)
                .items_center()
                .justify_between()
                .bg(theme.surface),
        )
        .children(|ui| {
            ui.row().items_center().gap(4).children(|ui| {
                if ui
                    .button("‹")
                    .small()
                    .ghost()
                    .disabled(self.page == 0)
                    .clicked()
                {
                    self.page = self.page.saturating_sub(1);
                }
                ui.text(if pages == 0 {
                    "— / —".to_owned()
                } else {
                    format!("{} / {}", self.page + 1, pages)
                })
                .text_size(10.5)
                .font_weight(FontWeight::SEMIBOLD)
                .w(54)
                .text_align(Align::Center);
                if ui
                    .button("›")
                    .small()
                    .ghost()
                    .disabled(pages == 0 || self.page + 1 >= pages)
                    .clicked()
                {
                    self.page = (self.page + 1).min(pages.saturating_sub(1));
                }
                ui.canvas(1, 18).paint(|p| {
                    p.rect(Rect::new(0.0, 0.0, 1.0, 18.0), theme.border);
                });
                ui.text(if self.pending {
                    "排版中…"
                } else {
                    "所见即所得 · 与 PDF 一致"
                })
                .text_size(8.5)
                .text_color(theme.muted_foreground);
            });
            ui.row().items_center().gap(3).children(|ui| {
                if ui.button("−").small().ghost().clicked() {
                    self.zoom = (self.zoom - 0.1).max(0.5);
                }
                ui.text(format!("{}%", (self.zoom * 100.0).round() as i32))
                    .text_size(9.0)
                    .w(42)
                    .text_align(Align::Center)
                    .text_color(theme.muted_foreground);
                if ui.button("＋").small().ghost().clicked() {
                    self.zoom = (self.zoom + 0.1).min(1.8);
                }
                if ui.button("适宽").small().outline().clicked() {
                    self.zoom = 1.0;
                }
            });
        });
    }

    fn loading_page(&mut self, ui: &mut Ui<'_>, theme: &cpui::Theme) {
        let _ = theme;
        ui.container(Style::column().w_fill().h_fill().center().gap(12))
            .children(|ui| {
                ui.spinner();
                ui.text("正在排版第一版…")
                    .text_size(12.0)
                    .text_color(theme.muted_foreground);
                ui.text("公式、表格、图片和 Mermaid 都在本地渲染")
                    .text_size(8.5)
                    .text_color(theme.muted_foreground.alpha(0.75));
            });
    }

    fn error_page(&mut self, ui: &mut Ui<'_>, theme: &cpui::Theme, error: &str) {
        let _ = theme;
        ui.container(
            Style::column()
                .w_fill()
                .h_fill()
                .p(28)
                .items_center()
                .justify_center(),
        )
        .children(|ui| {
            ui.container(
                Style::column()
                    .w(560)
                    .max_w(560)
                    .p(18)
                    .gap(10)
                    .rounded(10)
                    .bg(Color::hex(0x241a17))
                    .border(1, Color::hex(0x5b3a30)),
            )
            .children(|ui| {
                ui.row().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Warning).size(16).text_color(theme.accent);
                    ui.text("排版遇到问题")
                        .text_size(13.0)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Color::hex(0xf0c8bb));
                });
                ui.text("右侧是 Typst 的具体错误位置。修正源码后会自动重新排版。")
                    .text_size(9.0)
                    .text_color(theme.muted_foreground);
                ui.container(
                    Style::column()
                        .w_fill()
                        .max_w(560)
                        .p(11)
                        .rounded(6)
                        .bg(Color::hex(0x171a1f))
                        .border(1, Color::hex(0x3d2a24)),
                )
                .children(|ui| {
                    ui.text(error.to_owned())
                        .w_fill()
                        .text_size(9.0)
                        .text_color(Color::hex(0xe6c9c0));
                });
                if ui.button("重新排版").small().primary().clicked() {
                    self.schedule(ui, 0);
                }
            });
        });
    }

    fn statusbar(&mut self, ui: &mut Ui<'_>, theme: &cpui::Theme) {
        ui.container(
            Style::row()
                .w_fill()
                .h(32)
                .px(18)
                .items_center()
                .justify_between()
                .bg(theme.surface),
        )
        .children(|ui| {
            ui.row().items_center().gap(9).children(|ui| {
                let color = if self.compile_error.is_some() {
                    theme.danger
                } else if self.pending {
                    theme.warning
                } else {
                    theme.success
                };
                ui.canvas(6, 6).paint(|p| {
                    p.rounded(Rect::new(0.6, 0.6, 4.8, 4.8), 2.4, color);
                });
                ui.text(if let Some(err) = &self.compile_error {
                    let first = err.lines().next().unwrap_or("排版错误");
                    format!("排版错误 · {}", truncate(first, 80))
                } else if self.pending {
                    "排版中 · 修改会在停下输入后自动应用".to_owned()
                } else {
                    format!(
                        "{} · {} 页 · {} ms",
                        self.settings.page.label(),
                        self.preview.as_ref().map_or(0, |p| p.pages.len()),
                        self.last_compile_ms
                    )
                })
                .text_size(8.5)
                .text_color(theme.muted_foreground);
            });
            ui.row().items_center().gap(12).children(|ui| {
                ui.text(format!(
                    "{} mm 边距 · {} pt · {}",
                    match self.settings.margin {
                        MarginPreset::Narrow => 16,
                        MarginPreset::Balanced => 22,
                        MarginPreset::Wide => 28,
                    },
                    self.settings.body_size,
                    if self.settings.font.serif() {
                        "衬线"
                    } else {
                        "无衬线"
                    }
                ))
                .text_size(8.5)
                .text_color(theme.muted_foreground);
                ui.text("Ctrl+O 打开 · Ctrl+S 保存")
                    .text_size(8.0)
                    .text_color(theme.muted_foreground.alpha(0.8));
            });
        });
    }

    fn close_save(&mut self) {
        if self.dirty {
            if let Some(path) = &self.path {
                let _ = std::fs::write(path, &self.markdown);
            }
        }
        self.app_settings.typeset = self.settings.clone();
        self.app_settings.save();
    }
}

impl App for FolioApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_toast_position(ToastPosition::BottomRight);
        self.drain_events();
        self.maybe_compile(ui);
        self.handle_shortcuts(ui);
        self.dialogs(ui);
        let theme = ui.theme();

        self.header(ui);
        ui.separator();
        ui.row().w_fill().h_fill().children(|ui| {
            self.sidebar(ui);
            self.workspace(ui);
        });
        ui.separator();
        self.statusbar(ui, &theme);
    }

    fn close_requested(&mut self, _window: Window) -> bool {
        self.close_save();
        true
    }
}

fn eyebrow(ui: &mut Ui<'_>, text: &str) {
    let theme = ui.theme();
    ui.text(text)
        .text_size(7.6)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground);
}

fn style_button(ui: &mut Ui<'_>, label: &str, selected: bool) -> bool {
    let button = if selected {
        ui.button(label).small().primary()
    } else {
        ui.button(label).small().w(54).outline()
    };
    button.clicked()
}

fn editor_width(window_w: f32) -> f32 {
    if window_w < 1300.0 { 380.0 } else { 418.0 }
}

fn truncate(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

fn export_stem(title: &str, file_stem: Option<&str>) -> String {
    let source = if title.trim().is_empty() {
        file_stem.unwrap_or("folio-press-export")
    } else {
        title
    };
    let mut out: String = source
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    out = out.trim().trim_matches('.').to_owned();
    if out.is_empty() {
        "folio-press-export".into()
    } else {
        out
    }
}

fn initial_document() -> (String, Option<PathBuf>, PathBuf, Option<String>) {
    let args: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect();
    if let Some(path) = args.first() {
        if let Ok(mut text) = std::fs::read_to_string(path) {
            if text.starts_with('\u{feff}') {
                text.remove(0);
            }
            let base = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            let stem = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned);
            return (text, Some(path.clone()), base, stem);
        }
    }
    let base = sample_assets();
    (
        include_str!("../assets/sample.md").to_owned(),
        None,
        base,
        Some("纸上的秩序".into()),
    )
}

fn sample_assets() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("assets");
            if candidate.join("sample-hero.png").exists() {
                return candidate;
            }
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    if manifest.join("sample-hero.png").exists() {
        return manifest;
    }
    let dir = std::env::temp_dir().join("folio-sample-assets");
    let _ = std::fs::create_dir_all(&dir);
    for (name, bytes) in [
        (
            "sample-hero.png",
            include_bytes!("../assets/sample-hero.png").as_slice(),
        ),
        (
            "sample-figure.png",
            include_bytes!("../assets/sample-figure.png").as_slice(),
        ),
    ] {
        let path = dir.join(name);
        if !path.exists() {
            let _ = std::fs::write(path, bytes);
        }
    }
    dir
}

pub fn folio_theme() -> cpui::Theme {
    let accent = Color::hex(0xe08a5d);
    let mut theme = cpui::Theme::dark();
    theme.background = Color::hex(0x0f1115);
    theme.surface = Color::hex(0x171a1f);
    theme.muted = Color::hex(0x20242b);
    theme.foreground = Color::hex(0xe8e6df);
    theme.muted_foreground = Color::hex(0x8a8f99);
    theme.border = Color::hex(0x2a2e36);
    theme.border_strong = Color::hex(0x3b414b);
    theme.accent = accent;
    theme.accent_hover = Color::hex(0xeda078);
    theme.accent_active = Color::hex(0xcc774b);
    theme.accent_foreground = Color::hex(0x1a100b);
    theme.secondary = Color::hex(0x252932);
    theme.secondary_foreground = Color::hex(0xe8e6df);
    theme.danger = Color::hex(0xe06c5c);
    theme.warning = Color::hex(0xd9a45b);
    theme.success = Color::hex(0x7fae8b);
    theme.ring = accent.alpha(0.55);
    theme.shadow = Color::hex(0x000000).alpha(0.55);
    theme.scrim = Color::hex(0x000000).alpha(0.62);
    theme.tooltip = Color::hex(0x242830);
    theme.tooltip_foreground = Color::hex(0xeeeae2);
    theme.selection = accent.alpha(0.25);
    theme.radius = 7.0;
    theme.radius_lg = 12.0;
    theme.radius_sm = 5.0;
    theme.font_size = 13.0;
    theme.font_size_sm = 10.5;
    theme.font_size_heading = 17.0;
    theme.font_size_title = 22.0;
    theme.spacing = 8.0;
    theme.motion = 0.12;
    theme
}
