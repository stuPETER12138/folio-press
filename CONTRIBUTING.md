# Contributing

Thanks for taking a look at Folio Press. Small, focused changes are easiest to review.

## Setup

```powershell
cargo build
cargo test --lib
```

The app needs a Windows MSVC toolchain. Typst and CPUI are pure Rust dependencies; there is no browser or TeX installation to set up.

## Pull requests

- Keep one concern per PR. Layout changes should include a Markdown fixture or a before/after PDF page.
- Run `cargo test --lib` before opening the PR.
- For visual changes, include a `cargo run --bin snapshot -- 1280 800` screenshot.
- Avoid committing `target/`, `out/`, or `dist/`.

## Reporting layout bugs

Please attach:

1. the smallest Markdown file that reproduces the problem;
2. the generated PDF (or the relevant page images);
3. the page size, margin preset, and font family used in the sidebar.

That is enough to reproduce almost every pagination issue.
