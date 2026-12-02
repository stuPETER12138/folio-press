use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;

#[derive(Clone, Debug)]
pub struct ImageAsset {
    pub bytes: Arc<Vec<u8>>,
    pub format: &'static str,
    pub width_px: f32,
    pub height_px: f32,
    pub source: String,
}

impl ImageAsset {
    /// The natural size in points, assuming the common 96 DPI convention for
    /// markdown images.
    pub fn natural_pt(&self) -> (f32, f32) {
        (self.width_px * 0.75, self.height_px * 0.75)
    }

    pub fn aspect(&self) -> f32 {
        if self.height_px <= 0.0 {
            1.0
        } else {
            self.width_px / self.height_px
        }
    }
}

#[derive(Default)]
pub struct ImageCache {
    entries: Mutex<HashMap<String, Arc<ImageAsset>>>,
}

impl ImageCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn load(&self, source: &str, base_dir: &Path) -> Result<Arc<ImageAsset>, String> {
        let source = source.trim();
        if source.is_empty() {
            return Err("图片地址为空".into());
        }
        let key = cache_key(source, base_dir);
        if let Some(hit) = self.entries.lock().ok().and_then(|m| m.get(&key).cloned()) {
            return Ok(hit);
        }
        let bytes = read_source(source, base_dir)?;
        if bytes.len() > 48 * 1024 * 1024 {
            return Err(format!(
                "图片过大（{:.1} MB）",
                bytes.len() as f32 / 1_048_576.0
            ));
        }
        let (format, width_px, height_px) = inspect(&bytes)?;
        let asset = Arc::new(ImageAsset {
            bytes: Arc::new(bytes),
            format,
            width_px,
            height_px,
            source: source.to_string(),
        });
        if let Ok(mut map) = self.entries.lock() {
            map.insert(key, asset.clone());
        }
        Ok(asset)
    }
}

fn cache_key(source: &str, base_dir: &Path) -> String {
    if source.starts_with("http://") || source.starts_with("https://") {
        return source.to_string();
    }
    if source.starts_with("data:") {
        return format!("data:{}", &source[..source.len().min(80)]);
    }
    let path = local_path(source, base_dir);
    let modified = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{}#{}", path.display(), modified)
}

fn local_path(source: &str, base_dir: &Path) -> PathBuf {
    let mut s = source;
    if let Some(rest) = s.strip_prefix("file://") {
        s = rest.trim_start_matches('/');
    }
    let decoded = percent_decode(s);
    let path = Path::new(&decoded);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_dir.join(path)
    }
}

fn read_source(source: &str, base_dir: &Path) -> Result<Vec<u8>, String> {
    if source.starts_with("data:") {
        return decode_data_uri(source);
    }
    if source.starts_with("http://") || source.starts_with("https://") {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(15))
            .timeout_write(Duration::from_secs(8))
            .user_agent("FolioPress/0.1 (Markdown typesetting studio)")
            .build();
        let response = agent
            .get(source)
            .call()
            .map_err(|e| format!("无法下载图片：{e}"))?;
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(48 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("读取图片失败：{e}"))?;
        if bytes.is_empty() {
            return Err("下载到的图片为空".into());
        }
        return Ok(bytes);
    }
    let path = local_path(source, base_dir);
    std::fs::read(&path).map_err(|e| format!("找不到图片 {}：{e}", path.display()))
}

fn decode_data_uri(uri: &str) -> Result<Vec<u8>, String> {
    let Some(comma) = uri.find(',') else {
        return Err("无效的 data URI".into());
    };
    let meta = &uri[5..comma];
    let data = &uri[comma + 1..];
    if meta.contains("base64") {
        base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|e| format!("无效的 base64 图片：{e}"))
    } else {
        Ok(percent_decode_bytes(data))
    }
}

fn inspect(bytes: &[u8]) -> Result<(&'static str, f32, f32), String> {
    if bytes.len() < 16 {
        return Err("图片文件不完整".into());
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let dims = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .into_dimensions()
            .map_err(|e| e.to_string())?;
        return Ok(("png", dims.0 as f32, dims.1 as f32));
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        let dims = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .into_dimensions()
            .map_err(|e| e.to_string())?;
        return Ok(("jpg", dims.0 as f32, dims.1 as f32));
    }
    if bytes.starts_with(b"GIF8") {
        let dims = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .into_dimensions()
            .map_err(|e| e.to_string())?;
        return Ok(("gif", dims.0 as f32, dims.1 as f32));
    }
    if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let dims = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .into_dimensions()
            .map_err(|e| e.to_string())?;
        return Ok(("webp", dims.0 as f32, dims.1 as f32));
    }
    if looks_like_svg(bytes) {
        let text = String::from_utf8_lossy(bytes);
        let (w, h) = svg_dimensions(&text);
        return Ok(("svg", w, h));
    }
    if bytes.starts_with(b"%PDF") {
        return Err("暂不支持把 PDF 作为插图，请先转换为 SVG 或 PNG".into());
    }
    Err("不支持的图片格式（支持 PNG、JPEG、GIF、WebP、SVG）".into())
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head);
    text.contains("<svg") || (text.trim_start().starts_with("<?xml") && text.contains("svg"))
}

fn svg_dimensions(text: &str) -> (f32, f32) {
    let tag_end = text.find('>').unwrap_or(text.len());
    let tag = &text[..tag_end];
    let width = attr_number(tag, "width");
    let height = attr_number(tag, "height");
    if let (Some(w), Some(h)) = (width, height) {
        if w > 0.0 && h > 0.0 {
            return (w, h);
        }
    }
    if let Some(viewbox) = attr_value(tag, "viewBox") {
        let nums: Vec<f32> = viewbox
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|s| s.parse().ok())
            .collect();
        if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
            return (nums[2], nums[3]);
        }
    }
    (800.0, 600.0)
}

fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut search = tag;
    while let Some(ix) = search.find(name) {
        let before = search[..ix].chars().next_back();
        if before.is_none_or(|c| c.is_whitespace()) {
            let after = &search[ix + name.len()..];
            let after = after.trim_start();
            if let Some(after) = after.strip_prefix('=') {
                let after = after.trim_start();
                if let Some(quote) = after.chars().next() {
                    if quote == '"' || quote == '\'' {
                        let rest = &after[quote.len_utf8()..];
                        if let Some(end) = rest.find(quote) {
                            return Some(&rest[..end]);
                        }
                    }
                }
            }
        }
        search = &search[ix + name.len()..];
    }
    None
}

fn attr_number(tag: &str, name: &str) -> Option<f32> {
    let raw = attr_value(tag, name)?;
    let cleaned = raw.trim().trim_end_matches("px").trim_end_matches("pt");
    let value: f32 = cleaned.parse().ok()?;
    if raw.trim().ends_with("pt") {
        Some(value * 96.0 / 72.0)
    } else if raw.trim().ends_with("mm") {
        Some(value * 96.0 / 25.4)
    } else if raw.trim().ends_with("cm") {
        Some(value * 96.0 / 2.54)
    } else if raw.trim().ends_with("in") {
        Some(value * 96.0)
    } else {
        Some(value)
    }
}

fn percent_decode(s: &str) -> String {
    String::from_utf8_lossy(&percent_decode_bytes(s)).into_owned()
}

fn percent_decode_bytes(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(a * 16 + b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_uri_roundtrip() {
        let png = include_bytes!("../assets/test.png");
        let uri = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        );
        let bytes = decode_data_uri(&uri).unwrap();
        assert_eq!(bytes, png);
    }

    #[test]
    fn svg_size() {
        let (w, h) = svg_dimensions(r#"<svg width="120" height="60" viewBox="0 0 120 60"></svg>"#);
        assert_eq!((w, h), (120.0, 60.0));
    }
}
