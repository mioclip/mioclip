//! Clipboard image staging, GIF decoding, and SVG/image rasterization helpers.

pub(crate) fn decode_gif_data_uri(data_uri: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let (header, payload) = data_uri.trim().split_once(',')?;
    if !header.to_ascii_lowercase().starts_with("data:image/gif") {
        return None;
    }
    let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .ok()?;
    if raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a") {
        Some(raw)
    } else {
        None
    }
}

pub(crate) fn stage_gif_for_clipboard(gif_bytes: &[u8]) -> Option<std::path::PathBuf> {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(gif_bytes);
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    let dir = std::env::temp_dir().join("mioclip-clipboard");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("mioclip-{hex}.gif"));
    let needs_write = std::fs::metadata(&path)
        .map(|m| m.len() != gif_bytes.len() as u64)
        .unwrap_or(true);
    if needs_write {
        std::fs::write(&path, gif_bytes).ok()?;
    }

    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut gifs: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("gif"))
                {
                    let mtime = e
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    Some((mtime, p))
                } else {
                    None
                }
            })
            .collect();
        const MAX_STAGED_GIFS: usize = 16;
        if gifs.len() > MAX_STAGED_GIFS {
            gifs.sort_by_key(|(mtime, _)| *mtime);
            let remove_count = gifs.len() - MAX_STAGED_GIFS;
            for (_, old_path) in gifs.into_iter().take(remove_count) {
                if old_path != path {
                    let _ = std::fs::remove_file(old_path);
                }
            }
        }
    }

    Some(path)
}

pub(super) fn is_gif_file(path: &std::path::Path) -> bool {
    use std::io::Read as _;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 6];
    if file.read_exact(&mut header).is_err() {
        return false;
    }
    &header == b"GIF87a" || &header == b"GIF89a"
}

pub(crate) type RasterizedImage = (Vec<u8>, u32, u32, Option<Vec<u8>>);

pub(crate) fn rasterize_image_for_clipboard(
    svg: Option<&str>,
    data_uri: Option<&str>,
    file_path: Option<&str>,
    size: Option<(f32, f32)>,
) -> Option<RasterizedImage> {
    if let Some(markup) = svg.filter(|s| !s.trim().is_empty()) {
        let tree = resvg::usvg::Tree::from_str(markup, &resvg::usvg::Options::default()).ok()?;
        let svg_size = tree.size();
        if svg_size.width() <= 0.0 || svg_size.height() <= 0.0 {
            return None;
        }
        let (req_w, req_h) = size.unwrap_or((220.0, 220.0));
        // Render at 2x for crisp QR codes and vector graphics in chat/docs apps.
        let target_w = (req_w * 2.0).round().clamp(256.0, 1280.0);
        let target_h = (req_h * 2.0).round().clamp(256.0, 1280.0);
        let scale = (target_w / svg_size.width()).min(target_h / svg_size.height());
        let out_w = (svg_size.width() * scale).round().clamp(1.0, 1280.0) as u32;
        let out_h = (svg_size.height() * scale).round().clamp(1.0, 1280.0) as u32;
        let mut pixmap = tiny_skia::Pixmap::new(out_w, out_h)?;
        pixmap.fill(tiny_skia::Color::WHITE);
        let tx = ((out_w as f32 - svg_size.width() * scale) * 0.5).max(0.0);
        let ty = ((out_h as f32 - svg_size.height() * scale) * 0.5).max(0.0);
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        let png = pixmap.encode_png().ok();
        return Some((pixmap.take(), out_w, out_h, png));
    }

    let raw = if let Some(path) = file_path.filter(|s| !s.trim().is_empty()) {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > mioclip_exec::media::MAX_SHOW_IMAGE_BYTES as u64 {
            return None;
        }
        std::fs::read(path).ok()?
    } else {
        let uri = data_uri.filter(|s| !s.trim().is_empty())?;
        use base64::Engine as _;
        let (_, payload) = uri.split_once(',')?;
        let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean)
            .ok()?
    };

    let is_png = raw.starts_with(b"\x89PNG\r\n\x1a\n");
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(mioclip_exec::media::MAX_SHOW_IMAGE_DIMENSION);
    limits.max_image_height = Some(mioclip_exec::media::MAX_SHOW_IMAGE_DIMENSION);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&raw))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let png = if is_png {
        Some(raw)
    } else {
        use image::ImageEncoder as _;
        let mut buf = Vec::new();
        image::codecs::png::PngEncoder::new(&mut buf)
            .write_image(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8)
            .ok()
            .map(|()| buf)
    };
    Some((rgba.into_raw(), w, h, png))
}
