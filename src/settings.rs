use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const MM_TO_PT: f32 = 72.0 / 25.4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageSize {
    A4,
    A5,
    Letter,
}

impl PageSize {
    pub fn label(self) -> &'static str {
        match self {
            PageSize::A4 => "A4",
            PageSize::A5 => "A5",
            PageSize::Letter => "Letter",
        }
    }

    pub fn dimensions_mm(self) -> (f32, f32) {
        match self {
            PageSize::A4 => (210.0, 297.0),
            PageSize::A5 => (148.0, 210.0),
            PageSize::Letter => (215.9, 279.4),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarginPreset {
    Narrow,
    Balanced,
    Wide,
}

impl MarginPreset {
    pub fn label(self) -> &'static str {
        match self {
            MarginPreset::Narrow => "紧凑",
            MarginPreset::Balanced => "均衡",
            MarginPreset::Wide => "舒展",
        }
    }

    pub fn margins_mm(self) -> (f32, f32, f32, f32) {
        // top, right, bottom, left
        match self {
            MarginPreset::Narrow => (16.0, 17.0, 18.0, 17.0),
            MarginPreset::Balanced => (22.0, 20.0, 23.0, 20.0),
            MarginPreset::Wide => (27.0, 28.0, 28.0, 28.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    Serif,
    Sans,
}

impl FontFamily {
    pub fn label(self) -> &'static str {
        match self {
            FontFamily::Serif => "衬线 · 书卷",
            FontFamily::Sans => "无衬线 · 现代",
        }
    }

    pub fn serif(self) -> bool {
        matches!(self, FontFamily::Serif)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    Vermilion,
    Pine,
    Indigo,
    Amber,
    Ink,
}

impl Accent {
    pub fn label(self) -> &'static str {
        match self {
            Accent::Vermilion => "朱砂",
            Accent::Pine => "松绿",
            Accent::Indigo => "靛青",
            Accent::Amber => "琥珀",
            Accent::Ink => "墨黑",
        }
    }

    pub fn hex(self) -> u32 {
        match self {
            Accent::Vermilion => 0xb33a2b,
            Accent::Pine => 0x2f5d50,
            Accent::Indigo => 0x3d4f78,
            Accent::Amber => 0x9a6728,
            Accent::Ink => 0x24211d,
        }
    }

    pub fn css(self) -> &'static str {
        match self {
            Accent::Vermilion => "#b33a2b",
            Accent::Pine => "#2f5d50",
            Accent::Indigo => "#3d4f78",
            Accent::Amber => "#9a6728",
            Accent::Ink => "#24211d",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub page: PageSize,
    pub margin: MarginPreset,
    pub font: FontFamily,
    pub body_size: f32,
    pub leading: f32,
    pub accent: Accent,
    pub cover: bool,
    pub toc: bool,
    pub running_header: bool,
    pub page_numbers: bool,
    pub justify: bool,
    pub hyphenate: bool,
    pub image_max_height: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            page: PageSize::A4,
            margin: MarginPreset::Balanced,
            font: FontFamily::Serif,
            body_size: 10.5,
            leading: 0.74,
            accent: Accent::Vermilion,
            cover: true,
            toc: true,
            running_header: true,
            page_numbers: true,
            justify: true,
            hyphenate: true,
            image_max_height: 0.56,
        }
    }
}

impl Settings {
    pub fn page_mm(&self) -> (f32, f32) {
        self.page.dimensions_mm()
    }

    pub fn margins_mm(&self) -> (f32, f32, f32, f32) {
        self.margin.margins_mm()
    }

    pub fn content_width_pt(&self) -> f32 {
        let (w, _) = self.page_mm();
        let (_, right, _, left) = self.margins_mm();
        (w - left - right).max(60.0) * MM_TO_PT
    }

    pub fn content_height_pt(&self) -> f32 {
        let (_, h) = self.page_mm();
        let (top, _, bottom, _) = self.margins_mm();
        (h - top - bottom).max(60.0) * MM_TO_PT
    }

    pub fn paper_typst(&self) -> &'static str {
        match self.page {
            PageSize::A4 => "a4",
            PageSize::A5 => "a5",
            PageSize::Letter => "us-letter",
        }
    }

    pub fn body_fonts(&self) -> Vec<&'static str> {
        match self.font {
            FontFamily::Serif => vec![
                "Noto Serif",
                "Noto Serif SC",
                "Source Han Serif SC",
                "Songti SC",
                "SimSun",
            ],
            FontFamily::Sans => vec![
                "Source Sans Pro",
                "Noto Sans",
                "Noto Sans SC",
                "Microsoft YaHei",
                "PingFang SC",
                "Segoe UI",
            ],
        }
    }

    pub fn display_fonts(&self) -> Vec<&'static str> {
        match self.font {
            FontFamily::Serif => vec!["Noto Serif", "Noto Serif SC", "Songti SC", "SimSun"],
            FontFamily::Sans => vec![
                "Source Sans Pro",
                "Noto Sans",
                "Noto Sans SC",
                "Microsoft YaHei",
            ],
        }
    }

    pub fn sans_fonts() -> Vec<&'static str> {
        vec![
            "Source Sans Pro",
            "Noto Sans",
            "Noto Sans SC",
            "Microsoft YaHei",
            "Segoe UI",
        ]
    }

    pub fn mono_fonts() -> Vec<&'static str> {
        vec!["Consolas", "DejaVu Sans Mono", "Courier New"]
    }

    pub fn accent_hex(&self) -> String {
        format!("#{:06x}", self.accent.hex())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub typeset: Settings,
    pub last_dir: Option<PathBuf>,
}

impl AppSettings {
    pub fn load() -> Self {
        let Some(path) = config_path() else {
            return Self::default();
        };
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = config_path() else { return };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn remember(&mut self, path: &std::path::Path) {
        self.last_dir = path.parent().map(std::path::Path::to_path_buf);
    }
}

pub fn config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("Folio Press").join("settings.json"))
}
