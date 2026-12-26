use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetOpenClipboardWindow, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_TEXT, CF_UNICODETEXT};

use super::{OPEN_ATTEMPTS, OPEN_RETRY_MS, OPEN_SPIN_ATTEMPTS, sleep_ms};

/// Holds the clipboard open for as long as it lives.
///
/// The clipboard is a global lock; leaving it open blocks every other app on
/// the desktop, so this exists to make the close unmissable.
pub(super) struct ClipboardSession;

impl ClipboardSession {
    /// Take the clipboard, waiting for whoever has it.
    ///
    /// The retry is the whole point. Without it a single unlucky moment — the
    /// app we just told to copy still holding its own write open, or a
    /// clipboard manager reading what it wrote — makes a restore fail, and a
    /// failed restore leaves the user with an *empty* clipboard, because
    /// [`ClipboardBackup::capture`] emptied it on the way in. That is the one
    /// outcome this module exists to prevent.
    pub(super) fn open() -> Option<Self> {
        Self::open_with(OPEN_ATTEMPTS)
    }

    pub(super) fn open_with(attempts: u32) -> Option<Self> {
        let started = std::time::Instant::now();
        // Sampled on the first failure, while whoever it is still has it. Asking
        // afterwards is useless — by then the holder is us.
        let mut blocked_by: Option<String> = None;

        for attempt in 0..attempts {
            // SAFETY: opens the clipboard for this thread; the RAII guard below
            // is what closes it.
            if unsafe { OpenClipboard(None) }.is_ok() {
                if let Some(holder) = &blocked_by {
                    tracing::debug!(
                        attempt,
                        waited_ms = started.elapsed().as_millis() as u64,
                        %holder,
                        "clipboard was busy, got it on a retry"
                    );
                }
                return Some(Self);
            }
            if blocked_by.is_none() {
                blocked_by = Some(holder_name());
            }
            if attempt < OPEN_SPIN_ATTEMPTS {
                // Hands the rest of this timeslice to whoever holds it, which
                // is exactly who we are waiting for.
                std::thread::yield_now();
            } else {
                // Jitter: 1, 2 or 3 ms, cycling. Enough to drift out of phase
                // with anything polling on a fixed timer of its own.
                sleep_ms(OPEN_RETRY_MS + (attempt as u64 % 3) - 1);
            }
        }
        tracing::debug!(
            waited_ms = started.elapsed().as_millis() as u64,
            holder = %blocked_by.unwrap_or_else(holder_name),
            "gave up waiting for the clipboard"
        );
        None
    }
}

/// The window currently holding the clipboard open, if any.
///
/// A bare handle, because this is cheap enough to ask on every failed attempt
/// whereas resolving the process behind it is not. `None` covers both "nobody
/// has it" and "whoever has it opened the clipboard with a null window", which
/// is legal and which this module itself does.
pub(crate) fn holder_window() -> Option<windows::Win32::Foundation::HWND> {
    // SAFETY: returns the window holding the clipboard, or null.
    match unsafe { GetOpenClipboardWindow() } {
        Ok(hwnd) if !hwnd.is_invalid() => Some(hwnd),
        _ => None,
    }
}

/// Who currently owns the clipboard, for diagnostics.
///
/// Worth the extra call: "the clipboard is busy" is not actionable, whereas
/// naming the program holding it points straight at the culprit — usually a
/// clipboard manager the user forgot was running.
pub(crate) fn holder_name() -> String {
    match holder_window() {
        Some(hwnd) => {
            crate::win::process_name(hwnd).unwrap_or_else(|| format!("hwnd {:?}", hwnd.0))
        }
        None => "unknown".into(),
    }
}

/// Whether the advice below has already been given this session.
static WARNED_ABOUT_HOLDER: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// A wait long enough to be a policy rather than bad luck, in milliseconds.
const SLOW_HOLD_MS: u64 = 300;

/// Say, once, when another program's clipboard handling is what makes a
/// selection slow.
///
/// Narrower than it looks. The usual cause of a one-second read is the
/// delayed-rendering standoff described on [`coax_owner_to_render`], which is
/// ours to avoid and no longer worth complaining about. What is left is a
/// program that gets to the clipboard before we do and keeps it for the whole
/// of its own read: we cannot render around that, because the owner's callback
/// is blocked on *their* lock, not on anything we hold.
///
/// Once per session, because it is advice and not an event: repeating it on
/// every selection would bury the log it exists to explain.
pub(crate) fn note_slow_holder(waited_ms: u64, holder: &str) {
    if waited_ms < SLOW_HOLD_MS || holder == "unknown" {
        return;
    }
    if WARNED_ABOUT_HOLDER.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    tracing::warn!(
        waited_ms,
        holder,
        "{holder} took the clipboard first and kept it for {waited_ms} ms. Actions in apps \
         that have no accessible text will take about that long to run until its clipboard \
         sharing or history feature is turned off — while it holds the lock, the app that \
         owns the text cannot hand it over."
    );
}

impl Drop for ClipboardSession {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

/// Read the clipboard as text, preferring Unicode and falling back to ANSI.
pub fn read_text() -> Option<String> {
    let _session = ClipboardSession::open()?;
    read_text_locked()
}

/// The same, for a caller that already holds the clipboard.
///
/// Split out because `OpenClipboard` is not documented as re-entrant, and the
/// RAII guard would close the caller's session on the way out.
///
/// ## Why this is timed
///
/// `GetClipboardData` is not a memory read. If the owning app put the format on
/// the clipboard *for delayed rendering* — a promise rather than the data — this
/// call sends `WM_RENDERFORMAT` to that app and blocks until it answers, with
/// the clipboard held open the whole time. Some apps answer by calling
/// `OpenClipboard`, which the documentation forbids and which then blocks
/// against the very lock we are holding; they retry for about a second, give
/// up, and answer anyway.
///
/// `super::ole` sidesteps that entirely and is tried first. This is the
/// fallback, so the timing stays: if it is ever slow, this says so.
pub(super) fn read_text_locked() -> Option<String> {
    let started = std::time::Instant::now();
    let text = read_text_inner();
    let elapsed = started.elapsed().as_millis() as u64;
    if elapsed > 50 {
        tracing::warn!(
            took_ms = elapsed,
            "the app took this long to hand over the copied text (delayed rendering)"
        );
    }
    text
}

const MAX_CLIPBOARD_TEXT_BYTES: usize = 32 * 1024 * 1024;

fn read_text_inner() -> Option<String> {
    // Unicode first, ANSI only if it is absent. Which of the two is asked for
    // makes no difference to the cost: against an app that renders on demand,
    // whichever is requested *first* pays for the render and the other is then
    // free. Measured while this was still the primary path — CF_TEXT first cost
    // 982 ms and CF_UNICODETEXT 0 ms, and swapping the order swapped the
    // numbers exactly.
    if let Ok(handle) = unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) } {
        let hglobal = HGLOBAL(handle.0);
        let size_bytes = unsafe { GlobalSize(hglobal) };
        let max_units = size_bytes.min(MAX_CLIPBOARD_TEXT_BYTES) / std::mem::size_of::<u16>();
        if max_units > 0 {
            let ptr = unsafe { GlobalLock(hglobal) } as *const u16;
            if !ptr.is_null() {
                let text = if (ptr as usize).is_multiple_of(std::mem::align_of::<u16>()) {
                    // SAFETY: bounded by GlobalSize(hglobal) and alignment verified above.
                    let slice = unsafe { std::slice::from_raw_parts(ptr, max_units) };
                    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                    Some(String::from_utf16_lossy(&slice[..len]))
                } else {
                    None
                };
                let _ = unsafe { GlobalUnlock(hglobal) };
                if text.is_some() {
                    return text;
                }
            }
        }
    }

    let handle = unsafe { GetClipboardData(CF_TEXT.0 as u32) }.ok()?;
    let hglobal = HGLOBAL(handle.0);
    let max_bytes = unsafe { GlobalSize(hglobal) }.min(MAX_CLIPBOARD_TEXT_BYTES);
    if max_bytes == 0 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
    if ptr.is_null() {
        return None;
    }
    // SAFETY: bounded by GlobalSize(hglobal).
    let raw = unsafe { std::slice::from_raw_parts(ptr, max_bytes) };
    let len = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let bytes = &raw[..len];
    let wide_len = unsafe { MultiByteToWideChar(CP_ACP, Default::default(), bytes, None) };
    let text = if wide_len > 0 {
        let mut buf = vec![0u16; wide_len as usize];
        unsafe { MultiByteToWideChar(CP_ACP, Default::default(), bytes, Some(&mut buf)) };
        Some(String::from_utf16_lossy(&buf))
    } else {
        None
    };
    let _ = unsafe { GlobalUnlock(hglobal) };
    text
}

/// Put plain text on the clipboard.
///
/// Writes only `CF_UNICODETEXT`; Windows synthesises the ANSI and OEM variants
/// from it, which is why those are on the skip list when backing up.
pub fn write_text(text: &str) -> bool {
    let Some(_session) = ClipboardSession::open() else {
        return false;
    };
    let _ = unsafe { EmptyClipboard() };

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let Ok(hglobal) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) }) else {
        return false;
    };
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return false;
    }
    // SAFETY: just allocated for exactly this many UTF-16 units.
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
        let _ = GlobalUnlock(hglobal);
    }

    // The system takes ownership on success, so the handle is only ours to free
    // when the call fails.
    if unsafe { SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hglobal.0))) }.is_err() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return false;
    }
    true
}

/// Put transient plain text on the clipboard (delegates to [`write_text`] on Windows).
pub fn write_transient_text(text: &str) -> bool {
    write_text(text)
}

/// Builds a Windows `CF_DIB` payload (`BITMAPINFOHEADER` + bottom-up BGRA pixels)
/// alpha-composited onto `#FFFFFF` so transparent images paste cleanly everywhere.
pub(crate) fn build_cf_dib(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let pixel_bytes = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    let mut out = Vec::with_capacity(40 + pixel_bytes);
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(width as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(height as i32).to_le_bytes()); // biHeight (bottom-up)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression (BI_RGB)
    out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    let row_stride = (width as usize).saturating_mul(4);
    for y in (0..height as usize).rev() {
        let row_start = y * row_stride;
        if row_start + row_stride > rgba.len() {
            out.resize(out.len() + row_stride, 0xFF);
            continue;
        }
        let row = &rgba[row_start..row_start + row_stride];
        for px in row.as_chunks::<4>().0 {
            let a = px[3] as u32;
            let inv_a = 255 - a;
            let r = ((px[0] as u32 * a + 255 * inv_a) / 255) as u8;
            let g = ((px[1] as u32 * a + 255 * inv_a) / 255) as u8;
            let b = ((px[2] as u32 * a + 255 * inv_a) / 255) as u8;
            out.extend_from_slice(&[b, g, r, 0xFF]);
        }
    }
    out
}

fn write_clipboard_bytes(format: u32, bytes: &[u8]) -> bool {
    let Ok(hglobal) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }) else {
        return false;
    };
    let ptr = unsafe { GlobalLock(hglobal) } as *mut u8;
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hglobal);
    }
    if unsafe { SetClipboardData(format, Some(HANDLE(hglobal.0))) }.is_err() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return false;
    }
    true
}

/// Writes an RGBA image to the Windows clipboard as `CF_DIB`, plus optional `"PNG"` format.
pub fn write_image(rgba: &[u8], width: u32, height: u32, png_bytes: Option<&[u8]>) -> bool {
    if width == 0 || height == 0 || i32::try_from(width).is_err() || i32::try_from(height).is_err()
    {
        return false;
    }
    let Some(pixel_bytes) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return false;
    };
    if u32::try_from(pixel_bytes).is_err()
        || pixel_bytes.checked_add(40).is_none()
        || rgba.len() < pixel_bytes
    {
        return false;
    }
    let dib = build_cf_dib(rgba, width, height);
    let Some(_session) = ClipboardSession::open() else {
        return false;
    };
    let _ = unsafe { EmptyClipboard() };
    if !write_clipboard_bytes(CF_DIB.0 as u32, &dib) {
        return false;
    }
    if let Some(png) = png_bytes.filter(|b| !b.is_empty()) {
        use std::sync::OnceLock;
        use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
        static PNG_FMT: OnceLock<u32> = OnceLock::new();
        let fmt =
            *PNG_FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) });
        if fmt != 0 {
            let _ = write_clipboard_bytes(fmt, png);
        }
    }
    true
}

fn normalize_hdrop_path(path: &std::path::Path) -> Option<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt as _;
    let units: Vec<u16> = if let Some(s) = path.to_str() {
        let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else if let Some(rest) = s.strip_prefix(r"\\?\") {
            rest.to_owned()
        } else {
            s.to_owned()
        };
        stripped.replace('/', r"\").encode_utf16().collect()
    } else {
        path.as_os_str()
            .encode_wide()
            .map(|u| if u == b'/' as u16 { b'\\' as u16 } else { u })
            .collect()
    };
    if units.is_empty() || units.contains(&0) {
        return None;
    }
    Some(units)
}

/// Builds a Win32 `CF_HDROP` (`DROPFILES` + UTF-16LE NUL-separated list + trailing NUL) payload.
pub(crate) fn build_cf_hdrop(paths: &[&std::path::Path]) -> Option<Vec<u8>> {
    if paths.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(20 + paths.len() * 64);
    // DROPFILES struct: pFiles = 20, pt = (0, 0), fNC = 0, fWide = 1.
    out.extend_from_slice(&20u32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    for path in paths {
        let units = normalize_hdrop_path(path)?;
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(&[0u8, 0u8]);
    }
    out.extend_from_slice(&[0u8, 0u8]);
    Some(out)
}

/// Writes file paths to the Windows clipboard as pure `CF_HDROP` + `"Preferred DropEffect"` (`DROPEFFECT_COPY`).
///
/// Deliberately omits `CF_DIB`/`"PNG"` so Chromium, Electron, and chat apps preserve animated GIFs.
pub fn write_file_drop(paths: &[&std::path::Path]) -> bool {
    let hdrop = match build_cf_hdrop(paths) {
        Some(buf) => buf,
        None => return false,
    };
    let Some(_session) = ClipboardSession::open() else {
        return false;
    };
    let _ = unsafe { EmptyClipboard() };
    if !write_clipboard_bytes(CF_HDROP.0 as u32, &hdrop) {
        return false;
    }
    use std::sync::OnceLock;
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    static DROP_EFFECT_FMT: OnceLock<u32> = OnceLock::new();
    let fmt = *DROP_EFFECT_FMT.get_or_init(|| unsafe {
        RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"))
    });
    if fmt != 0 {
        const DROPEFFECT_COPY: u32 = 1;
        let _ = write_clipboard_bytes(fmt, &DROPEFFECT_COPY.to_le_bytes());
    }
    true
}

/// Read the Windows `"HTML Format"` (`CF_HTML`) fragment from the clipboard, if present.
pub fn read_html() -> Option<String> {
    let _session = ClipboardSession::open()?;
    read_html_locked()
}

/// Read `"HTML Format"` while the caller already holds the clipboard lock.
pub(super) fn read_html_locked() -> Option<String> {
    use std::sync::OnceLock;
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    static HTML_FMT: OnceLock<u32> = OnceLock::new();
    let fmt = *HTML_FMT
        .get_or_init(|| unsafe { RegisterClipboardFormatW(windows::core::w!("HTML Format")) });
    if fmt == 0 {
        return None;
    }
    let handle = unsafe { GetClipboardData(fmt) }.ok()?;
    let hglobal = HGLOBAL(handle.0);
    let size = unsafe { windows::Win32::System::Memory::GlobalSize(hglobal) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
    if ptr.is_null() {
        return None;
    }
    // SAFETY: GlobalSize bounds the readable buffer while locked.
    let raw = unsafe { std::slice::from_raw_parts(ptr, size) };
    let frag = extract_cf_html_fragment(raw);
    let _ = unsafe { GlobalUnlock(hglobal) };
    frag
}

/// Extracts the UTF-8 HTML fragment from a Windows `CF_HTML` clipboard payload.
pub fn extract_cf_html_fragment(raw: &[u8]) -> Option<String> {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let slice = &raw[..end];
    if slice.is_empty() {
        return None;
    }
    let text = std::str::from_utf8(slice).ok()?;
    let parse_offset = |key: &str| -> Option<usize> {
        let idx = text.find(key)?;
        let rest = &text[idx + key.len()..];
        let digits: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse::<usize>().ok()
    };
    if let (Some(sf), Some(ef)) = (parse_offset("StartFragment:"), parse_offset("EndFragment:"))
        && sf < ef
        && ef <= slice.len()
        && let Ok(frag) = std::str::from_utf8(&slice[sf..ef])
    {
        let trimmed = frag.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    const START_MARK: &str = "<!--StartFragment-->";
    const END_MARK: &str = "<!--EndFragment-->";
    if let (Some(s), Some(e)) = (text.find(START_MARK), text.find(END_MARK))
        && s + START_MARK.len() < e
    {
        let trimmed = text[s + START_MARK.len()..e].trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    if let (Some(sh), Some(eh)) = (parse_offset("StartHTML:"), parse_offset("EndHTML:"))
        && sh < eh
        && eh <= slice.len()
        && let Ok(body) = std::str::from_utf8(&slice[sh..eh])
    {
        let trimmed = body.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod html_tests {
    use super::extract_cf_html_fragment;

    #[test]
    fn extracts_fragment_from_cf_html_markers() {
        let payload = concat!(
            "Version:0.9\r\n",
            "StartHTML:00000097\r\n",
            "EndHTML:00000173\r\n",
            "StartFragment:00000129\r\n",
            "EndFragment:00000141\r\n",
            "<html><body><!--StartFragment--><b>Hello</b><!--EndFragment--></body></html>"
        );
        let got = extract_cf_html_fragment(payload.as_bytes()).unwrap();
        assert_eq!(got, "<b>Hello</b>");
    }

    #[test]
    #[ignore = "touches real system clipboard"]
    fn real_windows_cf_html_clipboard_round_trip() {
        use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
        use windows::core::w;

        let backup = super::super::backup::ClipboardBackup::snapshot();
        struct RestoreGuard(Option<super::super::backup::ClipboardBackup>);
        impl Drop for RestoreGuard {
            fn drop(&mut self) {
                if let Some(b) = self.0.take() {
                    b.restore(None);
                }
            }
        }
        let _guard = RestoreGuard(backup);

        let frag = r#"<h2>Title</h2><p>Hello <b>World</b> &amp; <a href="https://example.com">link</a></p>"#;
        let prefix = "<html><body><!--StartFragment-->";
        let suffix = "<!--EndFragment--></body></html>";
        let body = format!("{prefix}{frag}{suffix}");
        let header_len = format!(
            "Version:0.9\r\nStartHTML:{:08}\r\nEndHTML:{:08}\r\nStartFragment:{:08}\r\nEndFragment:{:08}\r\n",
            0, 0, 0, 0
        )
        .len();
        let start_html = header_len;
        let end_html = header_len + body.len();
        let start_frag = header_len + prefix.len();
        let end_frag = start_frag + frag.len();
        let payload = format!(
            "Version:0.9\r\nStartHTML:{start_html:08}\r\nEndHTML:{end_html:08}\r\nStartFragment:{start_frag:08}\r\nEndFragment:{end_frag:08}\r\n{body}\0"
        );

        let fmt = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
        assert_ne!(fmt, 0, "RegisterClipboardFormatW(HTML Format) failed");

        {
            let _session = super::ClipboardSession::open_with(200).unwrap_or_else(|| {
                panic!(
                    "open clipboard failed (holder: {}, err: {})",
                    super::holder_name(),
                    std::io::Error::last_os_error()
                )
            });
            unsafe {
                let _ = super::EmptyClipboard();
                let bytes = payload.as_bytes();
                let hglobal = super::GlobalAlloc(super::GMEM_MOVEABLE, bytes.len())
                    .expect("GlobalAlloc failed");
                let ptr = super::GlobalLock(hglobal) as *mut u8;
                assert!(!ptr.is_null());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
                let _ = super::GlobalUnlock(hglobal);
                super::SetClipboardData(fmt, Some(super::HANDLE(hglobal.0)))
                    .expect("SetClipboardData(HTML Format) failed");
            }
        }

        let read = super::read_html().expect("read_html returned None");
        assert_eq!(read, frag);
        assert_eq!(
            crate::html_to_markdown(&read),
            "## Title\n\nHello **World** & [link](https://example.com)"
        );
    }

    #[test]
    fn build_cf_dib_is_bottom_up_bgra_over_white() {
        // 1x2 image: top row red (opaque), bottom row transparent blue (alpha=0 -> white)
        let rgba = [
            255, 0, 0, 255, // top row
            0, 0, 255, 0, // bottom row
        ];
        let dib = super::build_cf_dib(&rgba, 1, 2);
        assert_eq!(dib.len(), 40 + 8);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 1);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        // First pixel in bottom-up DIB is bottom row (alpha 0 -> white)
        assert_eq!(&dib[40..44], &[255, 255, 255, 255]);
        // Second pixel is top row (red -> BGRA)
        assert_eq!(&dib[44..48], &[0, 0, 255, 255]);
    }

    #[test]
    fn build_cf_hdrop_encodes_dropfiles_header_and_utf16_list() {
        assert!(super::build_cf_hdrop(&[]).is_none());

        let p1 = std::path::Path::new(r"\\?\C:/temp/anim.gif");
        let p2 = std::path::Path::new(r"\\?\UNC\server\share/clip.gif");
        let payload = super::build_cf_hdrop(&[p1, p2]).expect("build_cf_hdrop");

        assert_eq!(u32::from_le_bytes(payload[0..4].try_into().unwrap()), 20);
        assert_eq!(i32::from_le_bytes(payload[4..8].try_into().unwrap()), 0);
        assert_eq!(i32::from_le_bytes(payload[8..12].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(payload[12..16].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(payload[16..20].try_into().unwrap()), 1);

        let mut expected = Vec::new();
        for s in [r"C:\temp\anim.gif", r"\\server\share\clip.gif"] {
            for u in s.encode_utf16() {
                expected.extend_from_slice(&u.to_le_bytes());
            }
            expected.extend_from_slice(&[0u8, 0u8]);
        }
        expected.extend_from_slice(&[0u8, 0u8]);
        assert_eq!(&payload[20..], expected.as_slice());
    }

    #[test]
    fn write_image_rejects_overflowing_dimensions() {
        assert!(!super::write_image(&[], u32::MAX, u32::MAX, None));
        assert!(!super::write_image(&[], 0, 10, None));
        assert!(!super::write_image(&[], 10, 0, None));
    }
}
