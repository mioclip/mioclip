//! Media validation and resolution for `mioclip.showImage(src, opts)`.
//!
//! Supports:
//! - Inline SVG markup (`<svg ...>...</svg>`, up to 128 KiB, sanitized against scripts/handlers)
//! - Base64 `data:image/...;base64,...` data URIs (`png`, `jpeg`, `webp`, `gif`, `svg+xml`)
//! - Local image files (`.svg`, `.png`, `.jpg`, `.jpeg`, `.webp`, `.gif`, with `~`/env expansion)

use std::collections::VecDeque;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use base64::Engine as _;

pub const MAX_SHOW_SVG_BYTES: usize = 128 * 1024;
pub const MAX_SHOW_IMAGE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_SHOW_IMAGE_DIMENSION: u32 = 4096;
const REMOTE_IMG_CACHE_MAX_ENTRIES: usize = 64;
const REMOTE_IMG_CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;
const REMOTE_IMG_TIMEOUT_SECS: u64 = 8;

/// Returns `true` when `raw` is a permitted remote image URL (`https://`, or loopback `http://`).
/// Rejects userinfo (`@`), backslashes, whitespace/control chars, and non-loopback `http://`.
pub fn is_remote_image_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    let (is_https, rest) = if let Some(r) = low.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = low.strip_prefix("http://") {
        (false, r)
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port_opt) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = after_open.split_once(']') else {
            return false;
        };
        let port = if tail.is_empty() {
            None
        } else if let Some(p) = tail.strip_prefix(':') {
            Some(p)
        } else {
            return false;
        };
        (format!("[{ipv6}]"), port)
    } else if let Some((h, p)) = authority.split_once(':') {
        (h.to_owned(), Some(p))
    } else {
        (authority.to_owned(), None)
    };
    if host.is_empty() {
        return false;
    }
    if let Some(port) = port_opt
        && (port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().is_err())
    {
        return false;
    }
    if is_https {
        true
    } else {
        matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]")
    }
}

#[derive(Default)]
struct RemoteImageCache {
    entries: VecDeque<(String, ResolvedImage, usize)>,
    total_bytes: usize,
}

impl RemoteImageCache {
    fn peek(&mut self, url: &str) -> Option<ResolvedImage> {
        let idx = self.entries.iter().position(|(k, _, _)| k == url)?;
        let (k, img, bytes) = self.entries.remove(idx)?;
        if let ResolvedImage::FilePath(ref p) = img
            && !Path::new(p).is_file()
        {
            self.total_bytes = self.total_bytes.saturating_sub(bytes);
            return None;
        }
        let cloned = img.clone();
        self.entries.push_back((k, img, bytes));
        Some(cloned)
    }

    fn insert(&mut self, url: String, img: ResolvedImage, bytes: usize) {
        if let Some(idx) = self.entries.iter().position(|(k, _, _)| k == &url)
            && let Some((_, _, old_bytes)) = self.entries.remove(idx)
        {
            self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.push_back((url, img, bytes));
        while self.entries.len() > REMOTE_IMG_CACHE_MAX_ENTRIES
            || (self.total_bytes > REMOTE_IMG_CACHE_MAX_BYTES && self.entries.len() > 1)
        {
            if let Some((_, _, evicted_bytes)) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted_bytes);
            }
        }
    }
}

fn remote_image_cache() -> &'static Mutex<RemoteImageCache> {
    static CACHE: OnceLock<Mutex<RemoteImageCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(RemoteImageCache::default()))
}

fn fnv1a_64_pair(url: &str, bytes: &[u8]) -> (u64, u64) {
    let mut h1: u64 = 0xcbf29ce484222325;
    for b in url.as_bytes() {
        h1 ^= *b as u64;
        h1 = h1.wrapping_mul(0x100000001b3);
    }
    let mut h2: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h2 ^= *b as u64;
        h2 = h2.wrapping_mul(0x100000001b3);
    }
    (h1, h2)
}

/// Non-blocking cache lookup for a previously downloaded remote card image.
pub fn peek_cached_remote_image(url: &str) -> Option<ResolvedImage> {
    let key = url.trim();
    if key.is_empty() {
        return None;
    }
    remote_image_cache().lock().ok()?.peek(key)
}

/// Downloads, validates, persists (for raster images), and LRU-caches a remote card image.
pub fn fetch_and_cache_remote_image(url: &str) -> Result<ResolvedImage, String> {
    let trimmed = url.trim();
    if !is_remote_image_url(trimmed) {
        return Err("only https:// (or loopback http://) image URLs are allowed".into());
    }
    if let Some(hit) = peek_cached_remote_image(trimmed) {
        return Ok(hit);
    }
    let is_https = trimmed
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"));
    let agent = if is_https {
        crate::http::https_agent(Duration::from_secs(REMOTE_IMG_TIMEOUT_SECS), false)
    } else {
        crate::http::loopback_http_agent(Duration::from_secs(REMOTE_IMG_TIMEOUT_SECS), false)
    };
    let resp = agent
        .get(trimmed)
        .call()
        .map_err(|e| format!("failed to fetch remote image: {e}"))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("remote image returned HTTP {status}"));
    }
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut body = Vec::new();
    resp.into_body()
        .into_reader()
        .take((MAX_SHOW_IMAGE_BYTES as u64) + 1)
        .read_to_end(&mut body)
        .map_err(|e| format!("failed to read remote image body: {e}"))?;
    if body.is_empty() {
        return Err("remote image body is empty".into());
    }
    if body.len() > MAX_SHOW_IMAGE_BYTES {
        return Err(format!(
            "remote image exceeds {MAX_SHOW_IMAGE_BYTES} bytes limit"
        ));
    }

    let looks_svg = content_type.contains("svg")
        || body
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .is_some_and(|i| {
                body[i..]
                    .get(..4)
                    .is_some_and(|p| p.eq_ignore_ascii_case(b"<svg"))
            });

    let resolved = if looks_svg {
        let text = String::from_utf8(body.clone())
            .map_err(|_| "remote SVG is not valid UTF-8".to_string())?;
        ResolvedImage::Svg(validate_safe_svg(&text)?)
    } else {
        let ext = sniff_mime(&body, Path::new("")).ok_or_else(|| {
            if !content_type.is_empty() {
                format!("unsupported remote image content-type: {content_type}")
            } else {
                "unsupported remote image format".to_owned()
            }
        })?;
        if let Some((w, h)) = parse_image_dimensions(&body) {
            validate_dimensions(w, h)?;
        }
        let cache_dir = std::env::temp_dir().join("mioclip-card-img-cache");
        std::fs::create_dir_all(&cache_dir)
            .map_err(|e| format!("failed to create image cache dir: {e}"))?;
        let (h1, h2) = fnv1a_64_pair(trimmed, &body);
        let file_path = cache_dir.join(format!("{h1:016x}-{h2:016x}.{ext}"));
        if !file_path.is_file() {
            std::fs::write(&file_path, &body)
                .map_err(|e| format!("failed to write cached image: {e}"))?;
        }
        ResolvedImage::FilePath(file_path.to_string_lossy().into_owned())
    };

    if let Ok(mut cache) = remote_image_cache().lock() {
        cache.insert(trimmed.to_owned(), resolved.clone(), body.len());
    }
    Ok(resolved)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedImage {
    Svg(String),
    DataUri(String),
    FilePath(String),
}

fn has_inline_event_handler(tag_low: &str) -> bool {
    tag_low
        .split_whitespace()
        .skip(1)
        .any(|tok| tok.starts_with("on") && tok.contains('='))
}

/// Validates inline SVG markup for safe native display (no scripts, foreignObject, external refs, or event handlers).
pub fn validate_safe_svg(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("SVG markup is empty".into());
    }
    if trimmed.len() > MAX_SHOW_SVG_BYTES {
        return Err(format!(
            "SVG exceeds {MAX_SHOW_SVG_BYTES} bytes limit ({} bytes)",
            trimmed.len()
        ));
    }
    let low = trimmed.to_ascii_lowercase();
    if !low.starts_with("<svg") || !low.contains("</svg>") {
        return Err("invalid SVG markup".into());
    }
    for forbidden in ["<script", "<foreignobject", "<image", "<use", "javascript:"] {
        if low.contains(forbidden) {
            return Err(format!("SVG contains forbidden construct: {forbidden}"));
        }
    }
    let bytes = low.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some(gt_rel) = low[i + 1..].find('>')
        {
            let tag_body = &low[i + 1..i + 1 + gt_rel];
            if !tag_body.starts_with('/')
                && !tag_body.starts_with('!')
                && has_inline_event_handler(tag_body)
            {
                return Err("SVG contains forbidden inline event handler".into());
            }
            i = i + 1 + gt_rel + 1;
            continue;
        }
        i += 1;
    }
    Ok(trimmed.to_string())
}

fn validate_dimensions(w: u32, h: u32) -> Result<(), String> {
    if w == 0 || h == 0 {
        return Err(format!("invalid image dimensions: {w}x{h}"));
    }
    if w > MAX_SHOW_IMAGE_DIMENSION || h > MAX_SHOW_IMAGE_DIMENSION {
        return Err(format!(
            "image dimensions {w}x{h} exceed {MAX_SHOW_IMAGE_DIMENSION}x{MAX_SHOW_IMAGE_DIMENSION} limit"
        ));
    }
    Ok(())
}

fn is_jpeg_sof_marker(marker: u8) -> bool {
    matches!(
        marker,
        0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
    )
}

fn parse_jpeg_dimensions_from_slice(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    let mut markers = 0usize;
    while i < bytes.len() && markers < 1024 {
        markers += 1;
        while i < bytes.len() && bytes[i] != 0xFF {
            i += 1;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0x00 || marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            break;
        }
        if is_jpeg_sof_marker(marker) {
            if seg_len < 7 {
                return None;
            }
            let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            return Some((w, h));
        }
        i += seg_len;
    }
    None
}

fn read_jpeg_dimensions(file: &mut std::fs::File) -> Option<(u32, u32)> {
    file.seek(SeekFrom::Start(2)).ok()?;
    let mut byte = [0u8; 1];
    let mut len_buf = [0u8; 2];
    let mut sof_buf = [0u8; 5];
    for _ in 0..1024 {
        loop {
            if file.read(&mut byte).ok()? == 0 {
                return None;
            }
            if byte[0] == 0xFF {
                break;
            }
        }
        loop {
            if file.read(&mut byte).ok()? == 0 {
                return None;
            }
            if byte[0] != 0xFF {
                break;
            }
        }
        let marker = byte[0];
        if marker == 0x00 || marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        file.read_exact(&mut len_buf).ok()?;
        let seg_len = u16::from_be_bytes(len_buf) as i64;
        if seg_len < 2 {
            return None;
        }
        if is_jpeg_sof_marker(marker) {
            if seg_len < 7 {
                return None;
            }
            file.read_exact(&mut sof_buf).ok()?;
            let h = u16::from_be_bytes([sof_buf[1], sof_buf[2]]) as u32;
            let w = u16::from_be_bytes([sof_buf[3], sof_buf[4]]) as u32;
            return Some((w, h));
        }
        file.seek(SeekFrom::Current(seg_len - 2)).ok()?;
    }
    None
}

/// Parses image width/height from PNG, GIF, WebP, or JPEG headers without decoding pixels.
pub fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG: 8-byte signature + 4-byte length + "IHDR" + width (BE u32) + height (BE u32)
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some((w, h));
    }
    // GIF: "GIF87a" / "GIF89a" + width (LE u16) + height (LE u16)
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        return Some((w, h));
    }
    // WebP: RIFF....WEBP + chunk tag at 12..16
    if bytes.len() >= 25 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return match &bytes[12..16] {
            b"VP8X" if bytes.len() >= 30 => {
                let w =
                    1 + (bytes[24] as u32 | ((bytes[25] as u32) << 8) | ((bytes[26] as u32) << 16));
                let h =
                    1 + (bytes[27] as u32 | ((bytes[28] as u32) << 8) | ((bytes[29] as u32) << 16));
                Some((w, h))
            }
            b"VP8 " if bytes.len() >= 30 && bytes[23..26] == [0x9D, 0x01, 0x2A] => {
                let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
                let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
                Some((w, h))
            }
            b"VP8L" if bytes[20] == 0x2F => {
                let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                let w = (bits & 0x3FFF) + 1;
                let h = ((bits >> 14) & 0x3FFF) + 1;
                Some((w, h))
            }
            _ => None,
        };
    }
    // JPEG: FF D8 ... SOF marker
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return parse_jpeg_dimensions_from_slice(bytes);
    }
    None
}

type FileHeaderInfo = (Option<&'static str>, Option<(u32, u32)>);

fn read_file_header_and_dimensions(path: &Path) -> Result<FileHeaderInfo, String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("failed to read image file: {e}"))?;
    let mut header = [0u8; 32];
    let mut read_total = 0usize;
    while read_total < header.len() {
        let n = file
            .read(&mut header[read_total..])
            .map_err(|e| format!("failed to read image file: {e}"))?;
        if n == 0 {
            break;
        }
        read_total += n;
    }
    let slice = &header[..read_total];
    let mime = sniff_mime(slice, path);
    let dims = if slice.len() >= 2 && slice[0] == 0xFF && slice[1] == 0xD8 {
        read_jpeg_dimensions(&mut file)
    } else {
        parse_image_dimensions(slice)
    };
    Ok((mime, dims))
}

fn sniff_mime(bytes: &[u8], path: &Path) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Some("png"),
        Some("jpg") | Some("jpeg") => Some("jpeg"),
        Some("webp") => Some("webp"),
        Some("gif") => Some("gif"),
        _ => None,
    }
}

/// Resolves inline SVG, `data:image/...;base64,...`, or a local image file into a validated [`ResolvedImage`].
pub fn resolve_image_source(src: &str) -> Result<ResolvedImage, String> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return Err("image source must not be empty".into());
    }
    if trimmed.contains('\0') {
        return Err("image source must not contain NUL bytes".into());
    }

    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("<svg") {
        return validate_safe_svg(trimmed).map(ResolvedImage::Svg);
    }

    if low.starts_with("data:image/") {
        let Some((header, payload)) = trimmed.split_once(',') else {
            return Err("invalid data URI".into());
        };
        let header_low = header.to_ascii_lowercase();
        let Some(rest) = header_low.strip_prefix("data:image/") else {
            return Err("unsupported data URI MIME type".into());
        };
        let Some(subtype) = rest.strip_suffix(";base64") else {
            return Err("only base64 image data URIs are supported".into());
        };
        let clean_b64: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        let max_b64_len = (MAX_SHOW_IMAGE_BYTES / 3 + 2) * 4;
        if clean_b64.len() > max_b64_len {
            return Err(format!(
                "image exceeds {MAX_SHOW_IMAGE_BYTES} bytes limit (base64 length {})",
                clean_b64.len()
            ));
        }
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&clean_b64)
            .map_err(|e| format!("invalid base64 image payload: {e}"))?;
        if decoded.len() > MAX_SHOW_IMAGE_BYTES {
            return Err(format!(
                "image exceeds {MAX_SHOW_IMAGE_BYTES} bytes limit ({} bytes)",
                decoded.len()
            ));
        }
        return match subtype {
            "svg+xml" => {
                let text = String::from_utf8(decoded)
                    .map_err(|_| "base64 SVG data is not valid UTF-8".to_string())?;
                validate_safe_svg(&text).map(ResolvedImage::Svg)
            }
            "png" | "jpeg" | "jpg" | "webp" | "gif" => {
                if let Some((w, h)) = parse_image_dimensions(&decoded) {
                    validate_dimensions(w, h)?;
                }
                let mime = if subtype == "jpg" { "jpeg" } else { subtype };
                Ok(ResolvedImage::DataUri(format!(
                    "data:image/{mime};base64,{clean_b64}"
                )))
            }
            other => Err(format!("unsupported image subtype: {other}")),
        };
    }

    let expanded = mioclip_core::detect::expand_env_vars(trimmed);
    let path = Path::new(&expanded);
    let meta = std::fs::metadata(path).map_err(|e| format!("failed to access image file: {e}"))?;
    if !meta.is_file() {
        return Err("image path is not a regular file".into());
    }
    let is_svg = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if is_svg {
        if meta.len() > MAX_SHOW_SVG_BYTES as u64 {
            return Err(format!("SVG file exceeds {MAX_SHOW_SVG_BYTES} bytes limit"));
        }
        let svg_text =
            std::fs::read_to_string(path).map_err(|e| format!("failed to read SVG file: {e}"))?;
        return validate_safe_svg(&svg_text).map(ResolvedImage::Svg);
    }
    if meta.len() > MAX_SHOW_IMAGE_BYTES as u64 {
        return Err(format!(
            "image file exceeds {MAX_SHOW_IMAGE_BYTES} bytes limit"
        ));
    }
    let (mime, dims) = read_file_header_and_dimensions(path)?;
    if mime.is_none() {
        return Err("unsupported image format (expected svg, png, jpg, webp, or gif)".into());
    }
    if let Some((w, h)) = dims {
        validate_dimensions(w, h)?;
    }
    let abs_path =
        std::path::absolute(path).map_err(|e| format!("failed to normalize image path: {e}"))?;
    Ok(ResolvedImage::FilePath(
        abs_path.to_string_lossy().into_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89,
    ];

    #[test]
    fn validates_inline_svg_and_rejects_unsafe_markup() {
        let safe = r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/></svg>"##;
        assert_eq!(
            resolve_image_source(safe).unwrap(),
            ResolvedImage::Svg(safe.into())
        );
        assert!(resolve_image_source(r#"<svg><script>alert(1)</script></svg>"#).is_err());
        assert!(resolve_image_source(r#"<svg onclick="x()"></svg>"#).is_err());
        assert!(resolve_image_source(r#"<svg><a href="javascript:alert(1)"></a></svg>"#).is_err());
        assert!(resolve_image_source(r#"<svg><foreignObject/></svg>"#).is_err());
    }

    #[test]
    fn resolves_data_uris_and_local_files() {
        let b64 = base64::engine::general_purpose::STANDARD.encode(TINY_PNG);
        let uri = format!("data:image/png;base64,{b64}");
        assert_eq!(
            resolve_image_source(&uri).unwrap(),
            ResolvedImage::DataUri(uri.clone())
        );

        let svg = r#"<svg viewBox="0 0 4 4"><rect width="4" height="4"/></svg>"#;
        let svg_b64 = base64::engine::general_purpose::STANDARD.encode(svg.as_bytes());
        assert_eq!(
            resolve_image_source(&format!("data:image/svg+xml;base64,{svg_b64}")).unwrap(),
            ResolvedImage::Svg(svg.into())
        );

        let dir = std::env::temp_dir().join(format!("mioclip_media_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png_path = dir.join("tiny.png");
        std::fs::write(&png_path, TINY_PNG).unwrap();
        let abs_png = std::path::absolute(&png_path).unwrap();
        assert_eq!(
            resolve_image_source(&png_path.to_string_lossy()).unwrap(),
            ResolvedImage::FilePath(abs_png.to_string_lossy().into_owned())
        );
        let svg_path = dir.join("icon.svg");
        std::fs::write(&svg_path, svg).unwrap();
        assert_eq!(
            resolve_image_source(&svg_path.to_string_lossy()).unwrap(),
            ResolvedImage::Svg(svg.into())
        );
        assert!(resolve_image_source(&dir.join("missing.png").to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn make_png_header(w: u32, h: u32) -> Vec<u8> {
        let mut buf = Vec::with_capacity(24);
        buf.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        buf.extend_from_slice(&13u32.to_be_bytes());
        buf.extend_from_slice(b"IHDR");
        buf.extend_from_slice(&w.to_be_bytes());
        buf.extend_from_slice(&h.to_be_bytes());
        buf
    }

    fn make_gif_header(w: u16, h: u16) -> Vec<u8> {
        let mut buf = Vec::with_capacity(10);
        buf.extend_from_slice(b"GIF89a");
        buf.extend_from_slice(&w.to_le_bytes());
        buf.extend_from_slice(&h.to_le_bytes());
        buf
    }

    fn make_jpeg_with_app1(w: u16, h: u16) -> Vec<u8> {
        let mut buf = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x06, 1, 2, 3, 4];
        buf.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 8]);
        buf.extend_from_slice(&h.to_be_bytes());
        buf.extend_from_slice(&w.to_be_bytes());
        buf.extend_from_slice(&[1, 1, 0x11, 0]);
        buf
    }

    fn make_webp_vp8x(w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0u8; 30];
        buf[0..4].copy_from_slice(b"RIFF");
        buf[8..12].copy_from_slice(b"WEBP");
        buf[12..16].copy_from_slice(b"VP8X");
        let wm = w - 1;
        let hm = h - 1;
        buf[24] = (wm & 0xFF) as u8;
        buf[25] = ((wm >> 8) & 0xFF) as u8;
        buf[26] = ((wm >> 16) & 0xFF) as u8;
        buf[27] = (hm & 0xFF) as u8;
        buf[28] = ((hm >> 8) & 0xFF) as u8;
        buf[29] = ((hm >> 16) & 0xFF) as u8;
        buf
    }

    fn make_webp_vp8l(w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0u8; 25];
        buf[0..4].copy_from_slice(b"RIFF");
        buf[8..12].copy_from_slice(b"WEBP");
        buf[12..16].copy_from_slice(b"VP8L");
        buf[20] = 0x2F;
        let bits = (w - 1) | ((h - 1) << 14);
        buf[21..25].copy_from_slice(&bits.to_le_bytes());
        buf
    }

    #[test]
    fn enforces_4096_dimension_limit_across_formats() {
        let png_ok = make_png_header(4096, 4096);
        let png_big = make_png_header(4097, 100);
        let gif_ok = make_gif_header(4096, 2048);
        let gif_big = make_gif_header(5000, 100);
        let jpg_ok = make_jpeg_with_app1(4096, 4096);
        let jpg_big = make_jpeg_with_app1(100, 4097);
        let vp8x_ok = make_webp_vp8x(4096, 4096);
        let vp8x_big = make_webp_vp8x(4097, 4096);
        let vp8l_ok = make_webp_vp8l(4096, 1024);
        let vp8l_big = make_webp_vp8l(4096, 4097);

        assert_eq!(parse_image_dimensions(&png_ok), Some((4096, 4096)));
        assert_eq!(parse_image_dimensions(&png_big), Some((4097, 100)));
        assert_eq!(parse_image_dimensions(&gif_ok), Some((4096, 2048)));
        assert_eq!(parse_image_dimensions(&gif_big), Some((5000, 100)));
        assert_eq!(parse_image_dimensions(&jpg_ok), Some((4096, 4096)));
        assert_eq!(parse_image_dimensions(&jpg_big), Some((100, 4097)));
        assert_eq!(parse_image_dimensions(&vp8x_ok), Some((4096, 4096)));
        assert_eq!(parse_image_dimensions(&vp8x_big), Some((4097, 4096)));
        assert_eq!(parse_image_dimensions(&vp8l_ok), Some((4096, 1024)));
        assert_eq!(parse_image_dimensions(&vp8l_big), Some((4096, 4097)));

        let b64 = base64::engine::general_purpose::STANDARD;
        assert!(
            resolve_image_source(&format!("data:image/png;base64,{}", b64.encode(&png_ok))).is_ok()
        );
        assert!(
            resolve_image_source(&format!("data:image/png;base64,{}", b64.encode(&png_big)))
                .is_err()
        );
        assert!(
            resolve_image_source(&format!("data:image/gif;base64,{}", b64.encode(&gif_big)))
                .is_err()
        );
        assert!(
            resolve_image_source(&format!("data:image/jpeg;base64,{}", b64.encode(&jpg_big)))
                .is_err()
        );
        assert!(
            resolve_image_source(&format!("data:image/webp;base64,{}", b64.encode(&vp8x_big)))
                .is_err()
        );
        assert!(
            resolve_image_source(&format!("data:image/webp;base64,{}", b64.encode(&vp8l_big)))
                .is_err()
        );

        let dir = std::env::temp_dir().join(format!("mioclip_media_dims_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok_png = dir.join("ok.png");
        let big_png = dir.join("big.png");
        let ok_jpg = dir.join("ok.jpg");
        let big_jpg = dir.join("big.jpg");
        std::fs::write(&ok_png, &png_ok).unwrap();
        std::fs::write(&big_png, &png_big).unwrap();
        std::fs::write(&ok_jpg, &jpg_ok).unwrap();
        std::fs::write(&big_jpg, &jpg_big).unwrap();
        assert!(matches!(
            resolve_image_source(&ok_png.to_string_lossy()),
            Ok(ResolvedImage::FilePath(_))
        ));
        assert!(resolve_image_source(&big_png.to_string_lossy()).is_err());
        assert!(matches!(
            resolve_image_source(&ok_jpg.to_string_lossy()),
            Ok(ResolvedImage::FilePath(_))
        ));
        assert!(resolve_image_source(&big_jpg.to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_image_fetch_uses_lru_cache() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        assert!(is_remote_image_url("https://example.com/a.png"));
        assert!(is_remote_image_url("http://127.0.0.1:8080/a.png"));
        assert!(is_remote_image_url("http://localhost/a.png"));
        assert!(is_remote_image_url("http://[::1]:8080/a.png"));
        assert!(!is_remote_image_url("http://example.com/a.png"));
        assert!(!is_remote_image_url("file:///tmp/a.png"));
        assert!(!is_remote_image_url(
            "http://localhost:80@169.254.169.254/a.png"
        ));
        assert!(!is_remote_image_url("http://127.0.0.1:x@evil.com/a.png"));
        assert!(!is_remote_image_url("http://[::1]:x@evil.com/a.png"));
        assert!(!is_remote_image_url("https://user:pass@example.com/a.png"));
        assert!(!is_remote_image_url("http://127.0.0.1.evil.com/a.png"));

        let png = make_png_header(16, 16);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let png_srv = png.clone();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 512];
                let _ = stream.read(&mut req_buf);
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    png_srv.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&png_srv);
                let _ = stream.flush();
            }
        });

        let url = format!("http://127.0.0.1:{}/cached-test.png", addr.port());
        let first = fetch_and_cache_remote_image(&url).expect("first remote fetch");
        assert!(matches!(first, ResolvedImage::FilePath(_)));
        let second = fetch_and_cache_remote_image(&url).expect("second fetch from cache");
        assert_eq!(first, second);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(peek_cached_remote_image(&url), Some(first));
        let _ = server.join();
    }
}
