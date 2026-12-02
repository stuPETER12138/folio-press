//! Markdown to Typst. This is deliberately a one-way compiler: Comrak parses
//! the document, and every node becomes a small piece of Typst markup that the
//! print template can typeset. The same pass collects the outline, the assets,
//! and useful warnings for the preview sidebar.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use comrak::nodes::{AlertType, Node, NodeValue, TableAlignment};
use comrak::{Arena, Options, parse_document};
use serde_yaml::Value as Yaml;

use crate::images::ImageCache;
use crate::settings::Settings;

const MITEX_PRELUDE: &str = include_str!("../assets/mitex_math.typ");
const INK: &str = "#1d1b18";
const MUTED: &str = "#706b62";
const BORDER: &str = "#ddd6c8";
const PAPER: &str = "#fcfaf5";

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub title: String,
    pub subtitle: Option<String>,
    pub author: Option<String>,
    pub date: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug)]
pub struct OutlineEntry {
    pub level: u8,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub words: usize,
    pub chars: usize,
    pub reading_minutes: usize,
}

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct RenderedDoc {
    pub meta: Meta,
    pub source: String,
    pub assets: Vec<Asset>,
    pub outline: Vec<OutlineEntry>,
    pub warnings: Vec<String>,
    pub stats: Stats,
}
pub struct BuildRequest<'a> {
    pub markdown: &'a str,
    pub base_dir: PathBuf,
    pub file_stem: Option<String>,
    pub settings: &'a Settings,
    pub images: &'a ImageCache,
}

pub fn render_markdown(req: BuildRequest<'_>) -> RenderedDoc {
    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    options.extension.footnotes = true;
    options.extension.inline_footnotes = true;
    options.extension.description_lists = true;
    options.extension.front_matter_delimiter = Some("---".to_owned());
    options.extension.math_dollars = true;
    options.extension.math_dollars_block = true;
    options.extension.math_latex = true;
    options.extension.math_code = true;
    options.extension.alerts = true;
    options.extension.superscript = true;
    options.extension.subscript = true;
    options.extension.underline = true;
    options.extension.highlight = true;
    options.extension.insert = true;
    options.extension.spoiler = true;

    let arena = Arena::new();
    let root = parse_document(&arena, req.markdown, &options);

    let mut renderer = Renderer::new(&req);
    renderer.collect_meta_and_outline(root);
    renderer.collect_footnotes(root);
    let body = renderer.render_root(root);
    let meta = renderer.meta.clone();
    let source = compose(&req, &meta, &body, &renderer);
    let mut stats = renderer.stats.clone();
    stats.chars = req.markdown.chars().filter(|c| !c.is_whitespace()).count();
    stats.words = req
        .markdown
        .split_whitespace()
        .map(|word| {
            let cjk = word.chars().filter(|c| is_cjk(*c)).count();
            let latin = word
                .chars()
                .filter(|c| c.is_alphanumeric() && !is_cjk(*c))
                .count();
            cjk + usize::from(latin > 0)
        })
        .sum();
    stats.reading_minutes = ((stats.chars as f32 / 420.0).ceil() as usize).max(1);

    RenderedDoc {
        meta,
        source,
        assets: renderer.assets,
        outline: renderer.outline,
        warnings: renderer.warnings,
        stats,
    }
}

struct Renderer<'a> {
    settings: &'a Settings,
    base_dir: PathBuf,
    images: &'a ImageCache,
    out: String,
    assets: Vec<Asset>,
    asset_index: HashMap<String, usize>,
    warnings: Vec<String>,
    outline: Vec<OutlineEntry>,
    footnotes: HashMap<String, String>,
    meta: Meta,
    stats: Stats,
    first_output: bool,
    heading_no: usize,
    slug_labels: HashMap<String, String>,
    has_cjk: bool,
}

impl<'a> Renderer<'a> {
    fn new(req: &BuildRequest<'a>) -> Self {
        let mut meta = Meta {
            title: req
                .file_stem
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "未命名文稿".to_owned()),
            ..Meta::default()
        };
        meta.title = meta.title.replace(['_', '-'], " ");
        Self {
            settings: req.settings,
            base_dir: req.base_dir.clone(),
            images: req.images,
            out: String::new(),
            assets: Vec::new(),
            asset_index: HashMap::new(),
            warnings: Vec::new(),
            outline: Vec::new(),
            footnotes: HashMap::new(),
            meta,
            stats: Stats::default(),
            first_output: true,
            heading_no: 0,
            slug_labels: HashMap::new(),
            has_cjk: req.markdown.chars().any(is_cjk),
        }
    }

    fn collect_meta_and_outline(&mut self, root: Node<'_>) {
        let mut first_h1: Option<String> = None;
        let mut yaml: Option<Yaml> = None;
        for node in root.children() {
            match &node.data().value {
                NodeValue::FrontMatter(raw) => {
                    yaml = parse_yaml(raw);
                }
                NodeValue::Heading(h) => {
                    let text = plain_text(node);
                    if h.level == 1 && first_h1.is_none() {
                        first_h1 = Some(text.clone());
                    }
                    if h.level <= 3 {}
                }
                NodeValue::Image(_) => {}
                _ => {}
            }
        }

        let yaml_has_title = yaml.as_ref().and_then(|meta| meta.get("title")).is_some();
        if let Some(meta) = yaml.as_ref() {
            apply_yaml_meta(&mut self.meta, meta);
        }
        if !yaml_has_title {
            if let Some(title) = first_h1.clone() {
                self.meta.title = title;
            }
        }
        if self.meta.title.trim().is_empty() {
            self.meta.title = "未命名文稿".into();
        }
        // Outline walk happens after metadata so labels are stable.
        for node in root.children() {
            if let NodeValue::Heading(h) = &node.data().value {
                let text = plain_text(node);
                self.heading_no += 1;
                let label = format!("heading-{}", self.heading_no);
                let slug = slugify(&text);
                self.slug_labels.insert(slug, label.clone());
                if h.level <= 3 {
                    self.outline.push(OutlineEntry {
                        level: h.level,
                        text,
                    });
                }
            }
        }
    }

    fn collect_footnotes(&mut self, root: Node<'_>) {
        for node in root.children() {
            if let NodeValue::FootnoteDefinition(def) = &node.data().value {
                let saved = std::mem::take(&mut self.out);
                for child in node.children() {
                    self.block(child);
                }
                let body = std::mem::replace(&mut self.out, saved);
                self.footnotes
                    .insert(def.name.clone(), body.trim().to_owned());
            }
        }
    }

    fn render_root(&mut self, root: Node<'_>) -> String {
        let children: Vec<Node<'_>> = root.children().collect();
        let mut i = 0;
        while i < children.len() {
            let group = group_len(&children, i);
            if let Some(len) = group {
                self.out
                    .push_str("#block(breakable: false, width: 100%)[\n");
                for &child in &children[i..i + len] {
                    self.block(child);
                }
                self.out.push_str("]\n\n");
                i += len;
                continue;
            }
            self.block(children[i]);
            i += 1;
        }
        std::mem::take(&mut self.out)
    }

    fn capture<F: FnOnce(&mut Self)>(&mut self, f: F) -> String {
        let saved = std::mem::take(&mut self.out);
        f(self);
        std::mem::replace(&mut self.out, saved)
    }

    fn block(&mut self, node: Node<'_>) {
        match &node.data().value {
            NodeValue::Document => {
                for child in node.children() {
                    self.block(child);
                }
            }
            NodeValue::FrontMatter(_) => {}
            NodeValue::Heading(h) => {
                let text = plain_text(node);
                self.heading_no += 1;
                let label = format!("heading-{}", self.heading_no);
                let slug = slugify(&text);
                self.slug_labels
                    .entry(slug)
                    .or_insert_with(|| label.clone());
                let inner = self.inlines(node);
                let marker = "=".repeat(h.level as usize);
                if h.level == 1 {
                    self.out.push_str(&format!(
                        "\n#v(0.15em)\n#line(length: 26pt, stroke: 2pt + rgb(\"{}\"))\n#v(0.75em)\n",
                        self.accent()
                    ));
                } else if h.level == 2 {
                    self.out.push_str("#v(1.35em)\n");
                } else if h.level == 3 {
                    self.out.push_str("#v(1.05em)\n");
                } else if h.level >= 4 {
                    self.out.push_str("#v(0.85em)\n");
                }
                self.out
                    .push_str(&format!("{marker} {inner} <{label}>\n\n"));
                self.first_output = false;
            }
            NodeValue::Paragraph => {
                if self.paragraph_is_single_image(node) {
                    if let Some(img) = first_image(node) {
                        self.block_image(img);
                        self.first_output = false;
                        return;
                    }
                }
                let inline = self.inlines(node);
                if inline.trim().is_empty() {
                    return;
                }
                self.out.push_str(&inline);
                self.out.push_str("\n\n");
                self.first_output = false;
            }
            NodeValue::BlockQuote | NodeValue::MultilineBlockQuote(_) => {
                let inner = self.capture(|r| {
                    for child in node.children() {
                        r.block(child);
                    }
                });
                if inner.trim().is_empty() {
                    return;
                }
                self.out.push_str(&format!(
                    "#block(width: 100%, inset: (left: 15pt, right: 4pt), stroke: (left: 2pt + rgb(\"{}\")), above: 1.05em, below: 1.15em)[\n  #set text(fill: rgb(\"{}\"))\n  #set par(spacing: 0.55em)\n{}\n]\n\n",
                    self.accent(),
                    MUTED,
                    indent(&inner, 2)
                ));
                self.first_output = false;
            }
            NodeValue::Alert(alert) => {
                self.alert(node, alert.alert_type, alert.title.as_deref());
            }
            NodeValue::Callout(_) => {
                let title = "Callout".to_owned();
                self.alert(node, AlertType::Note, Some(&title));
            }
            NodeValue::List(list) => {
                self.list(node, list);
            }
            NodeValue::Item(_) | NodeValue::TaskItem(_) => {
                for child in node.children() {
                    self.block(child);
                }
            }
            NodeValue::CodeBlock(code) => {
                let info = code.info.trim();
                let lang = info.split_whitespace().next().unwrap_or("");
                if lang.eq_ignore_ascii_case("mermaid") {
                    match crate::mermaid::render_svg(
                        &code.literal,
                        self.settings.content_width_pt(),
                        self.settings.content_height_pt() * 0.72,
                        &self.accent(),
                    ) {
                        Ok(diagram) => {
                            let asset = crate::images::ImageAsset {
                                bytes: Arc::new(diagram.svg.into_bytes()),
                                format: "svg",
                                width_px: diagram.width_pt / 0.75,
                                height_px: diagram.height_pt / 0.75,
                                source: "mermaid".to_owned(),
                            };
                            let key = format!("mermaid:{}", code.literal);
                            let name = self.register_asset(&key, &asset);
                            self.out.push_str(&format!(
                                "#figure(placement: none, gap: 9pt, image(sys.inputs.{name}, format: \"svg\", width: {:.2}pt, height: {:.2}pt, fit: \"contain\"))\n\n",
                                diagram.width_pt, diagram.height_pt
                            ));
                        }
                        Err(err) => {
                            self.warnings.push(format!("Mermaid 图渲染失败：{err}"));
                            self.out
                                .push_str(&code_fallback(&code.literal, "mermaid · fallback"));
                            self.out.push_str("\n\n");
                        }
                    }
                    self.first_output = false;
                    return;
                }
                let code_text = typst_string(&code.literal);
                let lang_name = if lang.is_empty() {
                    "text".to_owned()
                } else {
                    lang.to_owned()
                };
                let label = lang_name.to_uppercase();
                let raw_lang = if lang.is_empty() {
                    String::new()
                } else {
                    format!(", lang: {}", typst_string(lang))
                };
                let breakable = code.literal.lines().count() > 22;
                self.out.push_str(&format!(
                    "#block(width: 100%, above: 1.05em, below: 1.15em, breakable: {breakable})[\n  #text(size: 7pt, fill: rgb(\"{MUTED}\"), font: {}, tracking: 0.1em)[{}]\n  #v(4pt)\n  #raw({code_text}, block: true{raw_lang})\n]\n\n",
                    typst_fonts(&Settings::mono_fonts()),
                    escape_markup(&label),
                ));
                self.first_output = false;
            }
            NodeValue::HtmlBlock(html) => {
                self.html_block(&html.literal);
            }
            NodeValue::ThematicBreak(_) => {
                self.out.push_str(&format!(
                    "#v(0.6em)\n#align(center)[#line(length: 30%, stroke: 0.6pt + rgb(\"{BORDER}\"))]\n#v(0.9em)\n\n"
                ));
            }
            NodeValue::FootnoteDefinition(_) => {}
            NodeValue::Table(table) => {
                self.table(node, table.alignments.clone(), table.num_columns);
            }
            NodeValue::MathBlock(math) => {
                self.block_math(&math.literal);
            }
            NodeValue::Math(math) => {
                if math.display_math {
                    self.block_math(&math.literal);
                } else {
                    let inline = self.inline_math(&math.literal);
                    self.out.push_str(&inline);
                }
            }
            NodeValue::DescriptionList => {
                for child in node.children() {
                    match &child.data().value {
                        NodeValue::DescriptionItem(_) => {
                            for part in child.children() {
                                match &part.data().value {
                                    NodeValue::DescriptionTerm => {
                                        let term = self.inlines(part);
                                        self.out.push_str(&format!(
                                            "#block(above: 0.8em, below: 0.15em, sticky: true)[#text(weight: \"bold\")[{}]]\n",
                                            term
                                        ));
                                    }
                                    NodeValue::DescriptionDetails => {
                                        let inner = self.capture(|r| {
                                            for c in part.children() {
                                                r.block(c);
                                            }
                                        });
                                        self.out.push_str(&format!(
                                            "#block(inset: (left: 14pt), above: 0.1em, below: 0.7em)[{}]\n",
                                            inner.trim()
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                }
                self.out.push('\n');
            }
            NodeValue::Subtext => {
                let inner = self.inlines(node);
                self.out.push_str(&format!(
                    "#block(above: 0.4em, below: 0.8em)[#text(size: 8.5pt, fill: rgb(\"{MUTED}\"))[{}]]\n\n",
                    inner
                ));
            }
            NodeValue::BlockDirective(directive) => {
                let kind = directive.info.trim().to_owned();
                let inner = self.capture(|r| {
                    for child in node.children() {
                        r.block(child);
                    }
                });
                let label = if kind.is_empty() {
                    "NOTE".to_owned()
                } else {
                    kind.to_uppercase()
                };
                self.out.push_str(&format!(
                    "#block(width: 100%, fill: rgb(\"#f7f2e8\"), stroke: (left: 2pt + rgb(\"{}\")), inset: (left: 13pt, right: 10pt, top: 9pt, bottom: 9pt), radius: 2pt, above: 1em, below: 1em)[\n#text(size: 7pt, fill: rgb(\"{}\"), font: {}, tracking: 0.12em)[{}]\n#v(3pt)\n{}\n]\n\n",
                    self.accent(),
                    MUTED,
                    typst_fonts(&Settings::sans_fonts()),
                    escape_markup(&label),
                    indent(&inner, 2).trim()
                ));
            }
            _ => {
                // Unknown blocks: recurse so their content survives.
                for child in node.children() {
                    self.block(child);
                }
            }
        }
    }

    fn paragraph_is_single_image(&self, node: Node<'_>) -> bool {
        let mut images = 0;
        for child in node.children() {
            match &child.data().value {
                NodeValue::Image(_) => images += 1,
                NodeValue::Text(t) if t.trim().is_empty() => {}
                NodeValue::SoftBreak | NodeValue::LineBreak => {}
                _ => return false,
            }
        }
        images == 1
    }

    fn block_image(&mut self, image: Node<'_>) {
        let NodeValue::Image(link) = &image.data().value else {
            return;
        };
        let alt = plain_text(image).trim().to_owned();
        match self.load_image(&link.url) {
            Ok(asset) => {
                let (w, h) = fit_image(
                    asset.natural_pt(),
                    self.settings.content_width_pt(),
                    self.settings.content_height_pt() * self.settings.image_max_height,
                );
                let name = self.register_asset(&link.url, &asset);
                let mut extra = String::from("  placement: none,\n");
                if !alt.is_empty() {
                    extra.push_str(&format!("  caption: [{}],\n", escape_markup(&alt)));
                }
                self.out.push_str(&format!(
                    "#figure(\n  image(sys.inputs.{name}, format: \"{}\", width: {w:.2}pt, height: {h:.2}pt, fit: \"contain\"),\n  gap: 9pt,\n{extra})\n\n",
                    asset.format
                ));
            }
            Err(err) => {
                self.warnings.push(err);
                self.image_placeholder(&alt, &link.url);
            }
        }
    }

    fn inline_image(&mut self, image: Node<'_>) -> String {
        let NodeValue::Image(link) = &image.data().value else {
            return String::new();
        };
        let alt = plain_text(image).trim().to_owned();
        match self.load_image(&link.url) {
            Ok(asset) => {
                let name = self.register_asset(&link.url, &asset);
                format!(
                    "#box(baseline: -0.18em, image(sys.inputs.{name}, format: \"{}\", height: 1.15em, fit: \"contain\"))",
                    asset.format
                )
            }
            Err(err) => {
                self.warnings.push(err);
                format!(
                    "#box(fill: rgb(\"#f2ece1\"), inset: 3pt, radius: 2pt)[#text(size: 8pt, fill: rgb(\"{MUTED}\"))[{}]]",
                    escape_markup(if alt.is_empty() { "图片" } else { &alt })
                )
            }
        }
    }

    fn load_image(&self, src: &str) -> Result<crate::images::ImageAsset, String> {
        self.images.load(src, &self.base_dir).map(|a| (*a).clone())
    }

    fn register_asset(&mut self, src: &str, asset: &crate::images::ImageAsset) -> String {
        if let Some(ix) = self.asset_index.get(src) {
            return format!("img{ix}");
        }
        let ix = self.assets.len();
        let name = format!("img{ix}");
        self.assets.push(Asset {
            name: name.clone(),
            bytes: asset.bytes.as_ref().clone(),
        });
        self.asset_index.insert(src.to_owned(), ix);
        name
    }

    fn image_placeholder(&mut self, alt: &str, src: &str) {
        self.out.push_str(&format!(
            "#block(width: 100%, fill: rgb(\"#f7f2e8\"), stroke: 0.6pt + rgb(\"{BORDER}\"), radius: 3pt, inset: 12pt, above: 0.8em, below: 1em)[\n#text(size: 8pt, fill: rgb(\"{MUTED}\"), tracking: 0.08em)[IMAGE UNAVAILABLE]\n#v(3pt)\n#text(size: 9pt, fill: rgb(\"{INK}\"))[{}]\n#v(2pt)\n#text(size: 7.5pt, fill: rgb(\"{MUTED}\"))[{}]\n]\n\n",
            escape_markup(if alt.is_empty() { "无法加载图片" } else { alt }),
            escape_markup(src)
        ));
    }

    fn list(&mut self, node: Node<'_>, list: &comrak::nodes::NodeList) {
        let ordered = matches!(list.list_type, comrak::nodes::ListType::Ordered);
        let task_list = list.is_task_list;
        let mut items: Vec<(Option<bool>, String)> = Vec::new();
        for item in node.children() {
            let task = match &item.data().value {
                NodeValue::TaskItem(task) => Some(task.symbol.is_some()),
                _ => None,
            };
            let content = self.capture(|r| {
                for child in item.children() {
                    match &child.data().value {
                        NodeValue::Paragraph => {
                            let inline = r.inlines(child);
                            if !inline.trim().is_empty() {
                                r.out.push_str(&inline);
                                r.out.push('\n');
                            }
                        }
                        _ => r.block(child),
                    }
                }
            });
            items.push((task, content));
        }
        if task_list {
            self.out.push_str("#stack(spacing: 0.42em,\n");
            for (task, content) in &items {
                let checked = task.unwrap_or(false);
                let mark = if checked { "☑" } else { "☐" };
                self.out.push_str(&format!(
                    "  [#grid(columns: (1.25em, 1fr), column-gutter: 0.15em, align: (left + top, left + top), [#text(size: 11pt, fill: rgb(\"{}\"))[{}]], [{}])],\n",
                    if checked { self.accent() } else { MUTED.to_owned() },
                    mark,
                    content.trim()
                ));
            }
            self.out.push_str(")\n\n");
            return;
        }
        let body: Vec<String> = items
            .into_iter()
            .map(|(_, content)| format!("[{}]", content.trim()))
            .collect();
        if ordered {
            let start = list.start.max(1);
            self.out.push_str(&format!(
                "#enum(start: {start}, tight: {}, {})\n\n",
                list.tight,
                body.join(",\n")
            ));
        } else {
            self.out.push_str(&format!(
                "#list(tight: {}, {})\n\n",
                list.tight,
                body.join(",\n")
            ));
        }
    }

    fn table(&mut self, node: Node<'_>, aligns: Vec<TableAlignment>, num_columns: usize) {
        let mut rows: Vec<(bool, Vec<String>, Vec<String>)> = Vec::new();
        for row in node.children() {
            let header = matches!(&row.data().value, NodeValue::TableRow(r) if r.header);
            let mut cells = Vec::new();
            let mut plains = Vec::new();
            for cell in row.children() {
                cells.push(self.inlines(cell));
                plains.push(plain_text(cell));
            }
            rows.push((header, cells, plains));
        }
        if rows.is_empty() {
            return;
        }
        let cols = num_columns.max(1);
        let mut weights = vec![2.4_f32; cols];
        for (_, _, plains) in &rows {
            for (i, text) in plains.iter().enumerate().take(cols) {
                let units = display_width(text).min(36) as f32;
                weights[i] = weights[i].max(units.max(4.0));
            }
        }
        for (header, _, plains) in &rows {
            if *header {
                for (i, text) in plains.iter().enumerate().take(cols) {
                    let units = display_width(text) as f32;
                    weights[i] = weights[i].max(units + 5.0);
                }
                break;
            }
        }
        let header_weight_bonus = if rows.first().is_some_and(|r| r.0) {
            1.15
        } else {
            1.0
        };
        for (i, (header, _, _)) in rows.iter().enumerate() {
            if *header {
                for w in &mut weights {
                    *w *= header_weight_bonus;
                }
                let _ = i;
                break;
            }
        }
        let estimated_natural = weights
            .iter()
            .map(|w| w.min(30.0) * self.settings.body_size * 0.56 + 18.0)
            .sum::<f32>();
        let mut factor = (self.settings.content_width_pt() / estimated_natural.max(1.0)).min(1.0);
        factor = factor.max(if cols <= 7 { 0.78 } else { 0.66 });
        let table_size = self.settings.body_size * factor;

        let col_spec = weights
            .iter()
            .map(|w| format!("{:.2}fr", (w / 4.0).max(0.7)))
            .collect::<Vec<_>>()
            .join(", ");
        let align_spec = (0..cols)
            .map(
                |i| match aligns.get(i).copied().unwrap_or(TableAlignment::None) {
                    TableAlignment::Center => "center",
                    TableAlignment::Right => "right",
                    _ => "left",
                },
            )
            .collect::<Vec<_>>()
            .join(", ");
        let mut table = String::new();
        table.push_str(&format!(
            "#set text(size: {table_size:.2}pt)\n#table(\n  columns: ({col_spec}),\n  inset: (x: {inset_x:.2}pt, y: {inset_y:.2}pt),\n  align: ({align_spec}),\n  stroke: 0.35pt + rgb(\"{BORDER}\"),\n  fill: (col, row) => if row == 0 {{ rgb(\"{accent}\").lighten(94%) }} else {{ none }},\n",
            inset_x = 6.0 * factor + 1.0,
            inset_y = 4.6 * factor + 0.8,
            accent = self.accent()
        ));
        let mut header_done = false;
        for (header, cells, _) in &rows {
            if *header && !header_done {
                table.push_str("  table.header(repeat: true,\n");
                for cell in cells.iter().take(cols) {
                    table.push_str(&format!(
                        "    [#set text(weight: \"semibold\")\n     {}],\n",
                        cell.trim()
                    ));
                }
                table.push_str("  ),\n");
                header_done = true;
            } else {
                for cell in cells.iter().take(cols) {
                    table.push_str(&format!("  [{}],\n", cell.trim()));
                }
            }
        }
        table.push_str(")\n");
        let block = format!(
            "#block(width: 100%, above: 1.1em, below: 1.2em)[\n{}\n]\n\n",
            indent(&table, 2)
        );
        self.out.push_str(&block);
        self.first_output = false;
    }

    fn alert(&mut self, node: Node<'_>, kind: AlertType, title: Option<&str>) {
        let (label, color) = match kind {
            AlertType::Note => ("NOTE", "#3f628f"),
            AlertType::Tip => ("TIP", "#3f7358"),
            AlertType::Important => ("IMPORTANT", "#67518c"),
            AlertType::Warning => ("WARNING", "#9a6728"),
            AlertType::Caution => ("CAUTION", "#a33a31"),
            _ => ("NOTE", "#3f628f"),
        };
        let title = title.map(str::to_owned).unwrap_or_default();
        let heading = if title.trim().is_empty()
            || title.eq_ignore_ascii_case(label)
            || title.eq_ignore_ascii_case(kind.default_title())
        {
            label.to_owned()
        } else {
            format!("{label} · {}", escape_markup(&title.to_uppercase()))
        };
        let inner = self.capture(|r| {
            for child in node.children() {
                r.block(child);
            }
        });
        self.out.push_str(&format!(
            "#block(width: 100%, fill: rgb(\"{color}\").lighten(94%), stroke: (left: 2.4pt + rgb(\"{color}\")), inset: (left: 14pt, right: 12pt, top: 10pt, bottom: 10pt), radius: 2pt, above: 1.05em, below: 1.15em)[\n  #text(size: 7pt, fill: rgb(\"{color}\"), font: {}, tracking: 0.13em)[{}]\n  #v(3pt)\n{}\n]\n\n",
            typst_fonts(&Settings::sans_fonts()),
            heading,
            indent(&inner, 2).trim()
        ));
        self.first_output = false;
    }

    fn block_math(&mut self, latex: &str) {
        let math = self.convert_math(latex);
        self.out.push_str(&format!(
            "#block(above: 1.15em, below: 1.15em, width: 100%)[\n  #align(center)[$ {math} $]\n]\n\n"
        ));
        self.first_output = false;
    }

    fn inline_math(&mut self, latex: &str) -> String {
        let math = self.convert_math(latex);
        format!("${math}$")
    }

    fn convert_math(&mut self, latex: &str) -> String {
        match mitex::convert_math(latex.trim(), None) {
            Ok(converted) if !converted.trim().is_empty() => {
                retarget_symbols(converted.trim().to_owned())
            }
            Ok(_) => "zws".to_owned(),
            Err(err) => {
                self.warnings
                    .push(format!("公式转换失败：{err}（已回退为源码）"));
                format!("upright({})", typst_string(latex.trim()))
            }
        }
    }

    fn inlines(&mut self, parent: Node<'_>) -> String {
        let mut out = String::new();
        for child in parent.children() {
            out.push_str(&self.inline(child));
        }
        out
    }

    fn inline(&mut self, node: Node<'_>) -> String {
        match &node.data().value {
            NodeValue::Text(text) => escape_markup(text),
            NodeValue::SoftBreak => " ".to_owned(),
            NodeValue::LineBreak => "\\\n".to_owned(),
            NodeValue::Code(code) => format!("#raw({})", typst_string(&code.literal)),
            NodeValue::HtmlInline(html) => self.html_inline(html),
            NodeValue::Emph(_) => format!("_{}_", self.inlines(node)),
            NodeValue::Strong(_) => format!("*{}*", self.inlines(node)),
            NodeValue::Strikethrough(_) => format!("#strike[{}]", self.inlines(node)),
            NodeValue::Highlight => {
                format!("#highlight(fill: rgb(\"#f6e7b1\"))[{}]", self.inlines(node))
            }
            NodeValue::Underline => format!("#underline[{}]", self.inlines(node)),
            NodeValue::Insert => format!("#underline[{}]", self.inlines(node)),
            NodeValue::Superscript => format!("#super[{}]", self.inlines(node)),
            NodeValue::Subscript => format!("#sub[{}]", self.inlines(node)),
            NodeValue::Link(link) => {
                let label = self.inlines(node);
                let label = if label.trim().is_empty() {
                    escape_markup(&link.url)
                } else {
                    label
                };
                if let Some(anchor) = link.url.strip_prefix('#') {
                    let key = slugify(anchor);
                    if let Some(target) = self.slug_labels.get(&key) {
                        return format!("#link(<{target}>)[{}]", label);
                    }
                }
                format!("#link({})[{}]", typst_string(&link.url), label)
            }
            NodeValue::Image(_) => self.inline_image(node),
            NodeValue::FootnoteReference(reference) => {
                if let Some(body) = self.footnotes.get(&reference.name).cloned() {
                    format!("#footnote[{}]", body)
                } else {
                    String::new()
                }
            }
            NodeValue::Math(math) => {
                if math.display_math {
                    format!("#align(center)[$ {} $]", self.convert_math(&math.literal))
                } else {
                    self.inline_math(&math.literal)
                }
            }
            NodeValue::TaskItem(task) => {
                let checked = task.symbol.is_some();
                format!(
                    "#box(width: 1.15em)[#text(size: 10pt, fill: rgb(\"{}\"))[{}]]",
                    if checked {
                        self.accent()
                    } else {
                        MUTED.to_owned()
                    },
                    if checked { "☑" } else { "☐" }
                )
            }
            NodeValue::FootnoteDefinition(def) => {
                let _ = def;
                String::new()
            }
            NodeValue::Escaped => self.inlines(node),
            NodeValue::Raw(raw) => raw.clone(),
            NodeValue::WikiLink(link) => format!(
                "#link({})[{}]",
                typst_string(&link.url),
                escape_markup(&link.url)
            ),
            _ => self.inlines(node),
        }
    }

    fn html_inline(&mut self, html: &str) -> String {
        let lower = html.trim().to_ascii_lowercase();
        if lower.starts_with("<br") {
            return "\\\n".to_owned();
        }
        if lower.starts_with("<img") {
            if let Some(src) = html_attr(html, "src") {
                let _alt = html_attr(html, "alt").unwrap_or_default();
                if let Ok(asset) = self.load_image(&src) {
                    let name = self.register_asset(&src, &asset);
                    return format!(
                        "#box(baseline: -0.15em, image(sys.inputs.{name}, format: \"{}\", height: 1.2em, fit: \"contain\"))",
                        asset.format
                    );
                }
            }
        }
        escape_markup(&html_to_text(html))
    }

    fn html_block(&mut self, html: &str) {
        // A common pattern is a centered image inside a paragraph. Promote it
        // to a proper figure before stripping the rest of the tags.
        if let Some(src) = html_attr(html, "src") {
            if html.trim_start().starts_with("<img") || html.contains("<img") {
                let alt = html_attr(html, "alt").unwrap_or_default();
                if let Ok(asset) = self.load_image(&src) {
                    let name = self.register_asset(&src, &asset);
                    let (w, h) = fit_image(
                        asset.natural_pt(),
                        self.settings.content_width_pt(),
                        self.settings.content_height_pt() * self.settings.image_max_height,
                    );
                    let cap = if alt.trim().is_empty() {
                        String::new()
                    } else {
                        format!(", caption: [{}]", escape_markup(&alt))
                    };
                    self.out.push_str(&format!(
                        "#figure(image(sys.inputs.{name}, format: \"{}\", width: {w:.2}pt, height: {h:.2}pt), gap: 9pt{cap})\n\n",
                        asset.format
                    ));
                    return;
                }
            }
        }
        let text = html_to_text(html);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        for paragraph in text.split("\n\n") {
            let paragraph = paragraph.trim();
            if paragraph.is_empty() {
                continue;
            }
            self.out.push_str(&escape_markup(paragraph));
            self.out.push_str("\n\n");
        }
        self.first_output = false;
    }

    fn accent(&self) -> String {
        self.settings.accent_hex()
    }
}

fn compose(req: &BuildRequest<'_>, meta: &Meta, body: &str, renderer: &Renderer<'_>) -> String {
    let s = req.settings;
    let (_, _, _, _) = s.margins_mm();
    let (top, right, bottom, left) = s.margins_mm();
    let accent = s.accent_hex();
    let body_fonts = typst_fonts(&s.body_fonts());
    let display_fonts = typst_fonts(&s.display_fonts());
    let sans_fonts = typst_fonts(&Settings::sans_fonts());
    let mono_fonts = typst_fonts(&Settings::mono_fonts());
    let lang = if renderer.has_cjk { "zh" } else { "en" };
    let region = if renderer.has_cjk { "cn" } else { "us" };
    let justify = if s.justify { "true" } else { "false" };
    let hyphenate = if s.hyphenate { "true" } else { "false" };
    let numbering = "none";
    let title_literal = typst_string(&meta.title);
    let author_literal = meta
        .author
        .as_ref()
        .map(|a| typst_string(a))
        .unwrap_or_else(|| "\"\"".to_owned());

    let mut src = String::with_capacity(body.len() + 24000);
    src.push_str(MITEX_PRELUDE);
    src.push_str("\n\n");
    src.push_str(&format!(
        r##"#set document(title: {title_literal}, author: {author_literal})
#set page(
  paper: "{paper}",
  margin: (top: {top}mm, right: {right}mm, bottom: {bottom}mm, left: {left}mm),
  header: none,
  footer: none,
)
#set text(
  font: {body_fonts},
  size: {size}pt,
  fill: rgb("{INK}"),
  lang: "{lang}",
  region: "{region}",
  hyphenate: {hyphenate},
)
#set par(
  justify: {justify},
  leading: {leading}em,
  spacing: 1.02em,
  first-line-indent: 0em,
)
#set heading(numbering: {numbering})
#show heading.where(level: 1): set text(size: {h1}pt, weight: "semibold", font: {display_fonts})
#show heading.where(level: 1): set block(above: 2.2em, below: 0.95em)
#show heading.where(level: 2): set text(size: {h2}pt, weight: "semibold", font: {display_fonts})
#show heading.where(level: 2): set block(above: 1.75em, below: 0.65em)
#show heading.where(level: 3): set text(size: {h3}pt, weight: "semibold", font: {display_fonts})
#show heading.where(level: 3): set block(above: 1.4em, below: 0.5em)
#show heading.where(level: 4): set text(size: {h4}pt, weight: "bold", font: {sans_fonts})
#show heading.where(level: 4): set block(above: 1.2em, below: 0.45em)
#show strong: set text(weight: "bold")
#show link: set text(fill: rgb("{accent}"))
#show raw: set text(font: {mono_fonts}, size: 0.88em)
#show raw.where(block: true): it => block(
  width: 100%,
  fill: rgb("#f5f1e8"),
  inset: (x: 13pt, y: 11pt),
  radius: 3pt,
  above: 0.6em,
  below: 0.8em,
  breakable: true,
  it,
)
#show figure.caption: set text(size: 8.4pt, fill: rgb("{MUTED}"))
#show figure.caption: set par(justify: false)
#show footnote.entry: set text(size: 8.3pt, fill: rgb("{MUTED}"))
#show footnote.entry: set block(above: 0.4em, below: 0.4em)
#show outline.entry.where(level: 1): set text(weight: "semibold", size: 10.5pt)
#show outline.entry.where(level: 2): set text(size: 9.5pt)
#show outline.entry.where(level: 3): set text(size: 9pt, fill: rgb("{MUTED}"))
#set outline(indent: 1.2em, depth: 3)
#set list(marker: [–], indent: 1.1em, body-indent: 0.55em, spacing: 0.32em)
#set enum(indent: 1.3em, body-indent: 0.55em, spacing: 0.32em)
#set figure(gap: 9pt)

"##,
        paper = s.paper_typst(),
        size = s.body_size,
        leading = s.leading,
        h1 = s.body_size + 9.5,
        h2 = s.body_size + 3.4,
        h3 = s.body_size + 1.1,
        h4 = s.body_size,
    ));

    if s.cover {
        src.push_str(&cover_page(s, meta, &accent));
    }
    if s.toc && renderer.outline.len() >= 2 {
        src.push_str(&toc_page(s, &accent, &sans_fonts, &display_fonts));
    }
    if s.cover || (s.toc && renderer.outline.len() >= 2) {
        src.push_str("#counter(page).update(1)\n");
    }
    if s.running_header || s.page_numbers {
        let header = if s.running_header {
            format!(
                r#"context {{
  set text(size: 7.3pt, fill: rgb("{MUTED}"), font: {sans_fonts}, tracking: 0.12em)
  grid(columns: (1fr, auto), align: (left, right),
    [#text[{title}]],
    [#text(fill: rgb("{accent}"))[■] FOLIO PRESS],
  )
  v(-3pt)
  line(length: 100%, stroke: 0.3pt + rgb("{BORDER}"))
}}"#,
                title = escape_markup(&meta.title.to_uppercase())
            )
        } else {
            "none".to_owned()
        };
        let footer = if s.page_numbers {
            format!(
                r#"context {{
  set text(size: 8pt, fill: rgb("{MUTED}"), font: {body_fonts})
  align(center)[— #counter(page).display() —]
}}"#
            )
        } else {
            "none".to_owned()
        };
        src.push_str(&format!(
            "#set page(header: {header}, footer: {footer}, header-ascent: 10mm, footer-descent: 10mm)\n"
        ));
    }

    src.push_str(&format!(
        r#"
#show heading.where(level: 1): it => block(
  width: 100%,
  above: 2.1em,
  below: 0.9em,
  sticky: true,
)[
  #text(size: {h1}pt, weight: "semibold", font: {display_fonts}, fill: rgb("{INK}"))[#it.body #it.numbering]
  #v(0.5em)
  #line(length: 100%, stroke: 0.45pt + rgb("{BORDER}"))
]

"#,
        h1 = s.body_size + 9.5,
    ));

    src.push_str(body);
    src.push_str("\n");
    src
}

fn cover_page(s: &Settings, meta: &Meta, accent: &str) -> String {
    let subtitle = meta
        .subtitle
        .as_ref()
        .or(meta.description.as_ref())
        .cloned()
        .unwrap_or_default();
    let author = meta.author.clone().unwrap_or_default();
    let date = meta.date.clone().unwrap_or_default();
    let bottom_right = if date.is_empty() {
        "MARKDOWN EDITION".to_owned()
    } else {
        date
    };
    let title_size = cover_title_size(&meta.title);
    let body_fonts = typst_fonts(&s.body_fonts());
    let display_fonts = typst_fonts(&s.display_fonts());
    let sans_fonts = typst_fonts(&Settings::sans_fonts());
    let mut out = String::new();
    out.push_str(&format!(
        r##"#page(margin: 0pt, header: none, footer: none, fill: rgb("{PAPER}"))[
  #set text(fill: rgb("{INK}"), font: {body_fonts})
  #place(top + left, dx: 24mm, dy: 25mm)[
    #text(size: 8.2pt, tracking: 0.24em, font: {sans_fonts}, fill: rgb("{MUTED}"))[FOLIO PRESS]
    #v(5pt)
    #line(length: 24mm, stroke: 1.4pt + rgb("{accent}"))
  ]
  #place(top + left, dx: 24mm, dy: 70mm, block(width: 156mm)[
    #set par(leading: 0.98em)
    #text(size: {title_size}pt, weight: "semibold", font: {display_fonts})[{title}]
  ])
  #place(top + left, dx: 24mm, dy: 117mm, block(width: 148mm)[
    #set par(leading: 1.35em)
    #text(size: 12.5pt, font: {body_fonts}, fill: rgb("{MUTED}"))[{subtitle}]
  ])
  #place(bottom + left, dx: 24mm, dy: -25mm, block(width: 162mm)[
    #line(length: 100%, stroke: 0.5pt + rgb("{BORDER}"))
    #v(9pt)
    #grid(columns: (1fr, auto), align: (left, right),
      [#text(size: 8.5pt, tracking: 0.08em, font: {sans_fonts}, fill: rgb("{MUTED}"))[{author}]],
      [#text(size: 8pt, tracking: 0.14em, font: {sans_fonts}, fill: rgb("{MUTED}"))[{bottom_right}]],
    )
    #v(7pt)
    #text(size: 7.3pt, tracking: 0.16em, font: {sans_fonts}, fill: rgb("#9c9588"))[TYPESET WITH TYPST · PREPARED IN FOLIO PRESS]
  ])
]
#pagebreak()
"##,
        title = escape_markup(&meta.title),
        subtitle = escape_markup(&subtitle),
        author = escape_markup(&author),
        bottom_right = escape_markup(&bottom_right),
    ));
    out
}

fn cover_title_size(title: &str) -> f32 {
    let len = display_width(title);
    if len <= 8 {
        38.0
    } else if len <= 14 {
        32.0
    } else if len <= 24 {
        27.0
    } else {
        22.0
    }
}

fn toc_page(_s: &Settings, accent: &str, sans_fonts: &str, display_fonts: &str) -> String {
    format!(
        r##"#page(header: none, footer: none)[
  #v(12mm)
  #text(size: 7.5pt, tracking: 0.22em, font: {sans_fonts}, fill: rgb("{accent}"))[CONTENTS]
  #v(5mm)
  #text(size: 24pt, weight: "semibold", font: {display_fonts}, fill: rgb("{INK}"))[目录]
  #v(4mm)
  #line(length: 100%, stroke: 0.45pt + rgb("{BORDER}"))
  #v(7mm)
  #outline(title: none, depth: 3, indent: 1.2em)
]
#pagebreak()
"##,
        accent = accent,
        sans_fonts = sans_fonts,
        display_fonts = display_fonts,
    )
}

fn code_fallback(code: &str, label: &str) -> String {
    format!(
        "#block(width: 100%, fill: rgb(\"#f5f1e8\"), inset: 12pt, radius: 3pt)[\n#text(size: 7pt, fill: rgb(\"{MUTED}\"), tracking: 0.1em)[{}]\n#v(4pt)\n#raw({}, block: true)\n]",
        escape_markup(label),
        typst_string(code)
    )
}

fn parse_yaml(raw: &str) -> Option<Yaml> {
    let mut body = String::new();
    for line in raw.lines() {
        if line.trim() == "---" {
            continue;
        }
        body.push_str(line);
        body.push('\n');
    }
    serde_yaml::from_str::<Yaml>(&body).ok()
}

fn apply_yaml_meta(meta: &mut Meta, yaml: &Yaml) {
    let Some(map) = yaml.as_mapping() else { return };
    let get = |key: &str| map.get(Yaml::String(key.to_owned()));
    if let Some(v) = get("title").and_then(yaml_string) {
        meta.title = v;
    }
    if let Some(v) = get("subtitle").and_then(yaml_string) {
        meta.subtitle = Some(v);
    }
    if let Some(v) = get("author").and_then(yaml_string) {
        meta.author = Some(v);
    }
    if let Some(v) = get("date").and_then(yaml_string) {
        meta.date = Some(v);
    }
    if let Some(v) = get("description").and_then(yaml_string) {
        meta.description = Some(v);
    }
}

fn yaml_string(v: &Yaml) -> Option<String> {
    match v {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn first_image(node: Node<'_>) -> Option<Node<'_>> {
    for child in node.children() {
        if matches!(child.data().value, NodeValue::Image(_)) {
            return Some(child);
        }
    }
    None
}

fn fit_image(natural: (f32, f32), max_w: f32, max_h: f32) -> (f32, f32) {
    let (w, h) = natural;
    if w <= 0.0 || h <= 0.0 {
        return (max_w.min(320.0), 220.0);
    }
    let scale = (max_w / w).min(max_h / h).min(1.0);
    let scale = if scale <= 0.0 { 1.0 } else { scale };
    ((w * scale).max(20.0), (h * scale).max(12.0))
}

fn plain_text(parent: Node<'_>) -> String {
    let mut out = String::new();
    fn walk(node: Node<'_>, out: &mut String) {
        match &node.data().value {
            NodeValue::Text(t) => out.push_str(t),
            NodeValue::Code(c) => out.push_str(&c.literal),
            NodeValue::Math(m) => {
                out.push('$');
                out.push_str(&m.literal);
                out.push('$');
            }
            NodeValue::SoftBreak | NodeValue::LineBreak => out.push(' '),
            NodeValue::Image(link) => {
                let alt = walk_children_string(node);
                if alt.trim().is_empty() {
                    out.push_str(&link.url);
                } else {
                    out.push_str(&alt);
                }
            }
            _ => {
                for child in node.children() {
                    walk(child, out);
                }
            }
        }
    }
    walk(parent, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn walk_children_string(parent: Node<'_>) -> String {
    let mut out = String::new();
    for child in parent.children() {
        match &child.data().value {
            NodeValue::Text(t) => out.push_str(t),
            NodeValue::SoftBreak | NodeValue::LineBreak => out.push(' '),
            _ => out.push_str(&walk_children_string(child)),
        }
    }
    out
}

fn display_width(text: &str) -> usize {
    text.chars()
        .map(|c| if is_cjk(c) { 2 } else { 1 })
        .sum::<usize>()
        .min(200)
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() || is_cjk(c) {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else if c.is_whitespace() || c == '-' || c == '_' {
            dash = true;
        }
    }
    out.trim_matches('-').to_owned()
}

fn html_attr(html: &str, name: &str) -> Option<String> {
    let mut search = html;
    while let Some(ix) = search.find(name) {
        let before = search[..ix].chars().next_back();
        if before.is_none_or(|c| c.is_whitespace()) {
            let after = search[ix + name.len()..].trim_start();
            if let Some(after) = after.strip_prefix('=') {
                let after = after.trim_start();
                if let Some(quote) = after.chars().next() {
                    if quote == '"' || quote == '\'' {
                        let rest = &after[quote.len_utf8()..];
                        if let Some(end) = rest.find(quote) {
                            return Some(decode_entities(&rest[..end]));
                        }
                    }
                }
            }
        }
        search = &search[ix + name.len()..];
    }
    None
}

fn html_to_text(html: &str) -> String {
    let mut out = String::new();
    let bytes = html.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let end = html[i..]
                .find('>')
                .map(|p| i + p + 1)
                .unwrap_or(bytes.len());
            let tag = &html[i..end];
            let lower = tag.to_ascii_lowercase();
            if lower.starts_with("<br") || lower.starts_with("</p") || lower.starts_with("</div") {
                out.push('\n');
            } else if lower.starts_with("</h") || lower.starts_with("</li") {
                out.push('\n');
            } else if lower.starts_with("<li") {
                out.push_str("\n• ");
            }
            i = end;
        } else if bytes[i] == b'&' {
            if let Some(end) = html[i..].find(';').map(|p| i + p + 1) {
                out.push_str(&decode_entities(&html[i..end]));
                i = end;
            } else {
                out.push('&');
                i += 1;
            }
        } else {
            let ch = html[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out.trim().to_owned()
}

fn decode_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
}

fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut line_start = true;
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '#' => out.push_str("\\#"),
            '$' => out.push_str("\\$"),
            '*' => out.push_str("\\*"),
            '_' => out.push_str("\\_"),
            '`' => out.push_str("\\`"),
            '<' => out.push_str("\\<"),
            '>' => out.push_str("\\>"),
            '@' => out.push_str("\\@"),
            '~' => out.push_str("\\~"),
            '=' if line_start => out.push_str("\\="),
            '+' if line_start => out.push_str("\\+"),
            '-' if line_start => out.push_str("\\-"),
            '\n' => out.push(' '),
            '\r' => {}
            '\t' => out.push(' '),
            _ => out.push(c),
        }
        line_start = c == '\n';
    }
    out
}

fn typst_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn typst_fonts(fonts: &[&str]) -> String {
    let list = fonts
        .iter()
        .map(|f| typst_string(f))
        .collect::<Vec<_>>()
        .join(", ");
    format!("({list})")
}

fn indent(text: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    text.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn retarget_symbols(text: String) -> String {
    const RENAMED: &[(&str, &str)] = &[
        ("plus.circle", "plus.o"),
        ("minus.circle", "minus.o"),
        ("times.circle", "times.o"),
        ("dot.circle", "dot.o"),
        ("ast.circle", "ast.o"),
        ("dash.circle", "dash.o"),
        ("angle.l", "chevron.l"),
        ("angle.r", "chevron.r"),
    ];
    let mut out = text;
    for (old, new) in RENAMED {
        out = replace_symbol(&out, old, new);
    }
    out
}

fn replace_symbol(text: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(old) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + old.len()..].chars().next();
        let starts = !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
        let ends = !after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
        out.push_str(&rest[..at]);
        out.push_str(if starts && ends { new } else { old });
        rest = &rest[at + old.len()..];
    }
    out.push_str(rest);
    out
}

fn group_len(nodes: &[Node<'_>], i: usize) -> Option<usize> {
    let heading = nodes
        .get(i)
        .map(|n| matches!(n.data().value, NodeValue::Heading(_)))
        .unwrap_or(false);
    if !heading {
        return None;
    }
    if let Some(second) = nodes.get(i + 1) {
        if is_plain_paragraph(second) {
            if let Some(third) = nodes.get(i + 2) {
                if is_short_code(third) {
                    return Some(3);
                }
            }
        }
        if is_short_code(second) {
            return Some(2);
        }
    }
    None
}

fn is_plain_paragraph(node: &Node<'_>) -> bool {
    if !matches!(node.data().value, NodeValue::Paragraph) {
        return false;
    }
    !node
        .children()
        .any(|child| matches!(child.data().value, NodeValue::Image(_)))
}

fn is_short_code(node: &Node<'_>) -> bool {
    let NodeValue::CodeBlock(code) = &node.data().value else {
        return false;
    };
    let lang = code.info.split_whitespace().next().unwrap_or("");
    !lang.eq_ignore_ascii_case("mermaid") && code.literal.lines().count() <= 22
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_is_stable() {
        assert_eq!(escape_markup("a#b$c"), "a\\#b\\$c");
    }

    #[test]
    fn slug_handles_cjk() {
        assert_eq!(slugify("为什么 Rust?"), "为什么-rust");
    }

    #[test]
    fn math_converts() {
        let rendered = mitex::convert_math(r"\frac{1}{2}", None).unwrap();
        assert!(rendered.contains("frac"));
    }

    #[test]
    fn image_fit_never_upscales() {
        assert_eq!(fit_image((100.0, 80.0), 400.0, 400.0), (100.0, 80.0));
        let (w, h) = fit_image((1000.0, 500.0), 400.0, 300.0);
        assert!(w <= 400.0 && h <= 300.0);
    }
}
