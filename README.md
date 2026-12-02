# Folio Press

**A native Markdown typesetting studio for Windows.** Write Markdown; get a print-ready PDF with formulas, tables, images, and Mermaid flowcharts.

Folio Press is built with [CPUI](https://cpui.io) for the immediate-mode native interface and [Typst](https://typst.app) for the print engine. No Electron, no browser, no cloud: one `.exe`, offline typesetting, and a preview that is produced from the same paginated document as the exported PDF.

![Folio Press](assets/screenshot.png)

## Why it exists

Markdown is good at structure and bad at paper. It has no answer for where a paragraph should break, how wide a twelve-column table should be on A4, whether a heading will be orphaned at the bottom of a page, or how a tall diagram should move to the next page. Folio Press turns those decisions into a small, predictable set of typesetting rules:

- **Formulas** — inline math shares the body baseline; display math stays in one unbreakable block.
- **Tables** — column widths are weighted by content and the table is scaled until it fits the text block. Nothing overflows the page.
- **Images** — fitted by natural aspect ratio, text width, and page height; captions stay with their figure.
- **Mermaid** — flowcharts are parsed and laid out locally, then emitted as SVG and placed by Typst. No browser screenshot.
- **Pagination** — a heading, its lead paragraph, and a following short code block stay together; a short code block never leaves two orphan lines on the next page.
- **Paper** — A4 / A5 / Letter, three margin presets, serif or sans body, five print accents, optional cover, contents, running header, and page numbers.

## Interface

The UI is a dark studio, intentionally quiet around the paper: charcoal panels, a copper accent, and a light preview page. The PDF and the preview are the same document.

| | |
| --- | --- |
| Split | source viewer + live preview |
| Preview | full-width page inspection |
| Source | full-width Markdown viewer/editor |

The source pane is a read-only, line-numbered view by default; press **Edit** to switch to the editor. The editor opens at the top of the document.

## Features

- GFM tables, task lists, strikethrough, autolinks, footnotes, definition lists, GitHub alerts
- YAML front matter: `title`, `subtitle`, `author`, `date`, `description`
- `$...$` and `$$...$$` LaTeX math, converted through MiTeX
- Local, `data:`, and HTTP(S) images; PNG, JPEG, GIF, WebP, SVG
- Mermaid `flowchart` / `graph` with `TD`, `TB`, `BT`, `LR`, `RL`, chained edges, edge labels, dashed/thick links, common node shapes, `classDef`/`style`, and `subgraph`
- PDF export and per-page PNG export
- Open, save, save-as, drag-free file dialogs, keyboard shortcuts
- Settings persisted to `%APPDATA%\Folio Press\settings.json`

## Download

Portable Windows x64 build: see the **Releases** page of this repository. Unzip and run `Folio.exe`.

The binary is unsigned, so Windows SmartScreen may ask for confirmation.

## Build

Requires Rust stable with the MSVC toolchain on Windows 10/11.

```powershell
cargo build --release --bin folio
```

The executable is `target\release\folio.exe`. The `assets` directory may be shipped next to it; the built-in sample also falls back to images embedded in the binary.

```powershell
# Render the bundled sample to out/sample.pdf and page PNGs
cargo run --bin render_sample

# Render any Markdown file
cargo run --bin render_sample -- examples/stress.md

# Render the UI headlessly for design review
cargo run --bin snapshot -- 1280 800
```

Tests:

```powershell
cargo test --lib
```

## Architecture

```
src/
  app.rs            CPUI interface, state, file dialogs, export
  worker.rs         background typesetting thread and debounce
  markdown.rs       Markdown AST -> Typst source
  typst_engine.rs   Typst World, PagedDocument, PDF, preview raster
  mermaid.rs        Mermaid flowchart parser, layout, SVG emitter
  images.rs         image loading, dimensions, cache
  settings.rs       page/typography settings and persistence
```

The pipeline:

```
Markdown ──Comrak──▶ AST ──markdown.rs──▶ Typst source
                                             │
                                      Typst compiler
                                             │
                                   PagedDocument
                                    ├── typst-pdf ──▶ PDF
                                    └── typst-render ──▶ preview bitmap
```

The preview is not an HTML approximation. It is a raster of the same `PagedDocument` that `typst-pdf` writes, so page breaks, table widths, image positions, and footnotes are identical.

## Known limits

- Mermaid support is limited to flowcharts. Sequence, class, state, and Gantt diagrams fall back to a readable source block with a warning.
- Export formats are PDF and PNG. HTML and DOCX are not implemented.
- Twelve-column tables are compressed to a small but readable size; for very wide data, split the table or make it the subject of its own page.
- Large figures move as a whole to the next page. The remaining whitespace is deliberate; the figure is never cropped.
- Remote images require network access. A failed download becomes an inline placeholder and does not abort the rest of the document.

## Contributing

Issues and pull requests are welcome. Keep changes focused, run `cargo test --lib`, and include a sample Markdown file when changing layout behavior. For typesetting changes, attach before/after PDF pages rather than screenshots only.

## License

MIT. Third-party notices are in [THIRD_PARTY.md](THIRD_PARTY.md).
