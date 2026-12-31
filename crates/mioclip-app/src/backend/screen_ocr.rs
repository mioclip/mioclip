//! Cross-platform interactive region screenshot capture and OS-native offline OCR.
//!
//! - **Windows**: borderless Win32 virtual-screen overlay (double-buffered, dimmed backdrop,
//!   crisp selection border + dimensions badge) and WinRT `Windows.Media.Ocr`.
//! - **macOS**: `/usr/sbin/screencapture -i -x` and Apple `Vision` (`VNRecognizeTextRequest`).
//! - **Linux**: system region screenshot CLI (`grim`+`slurp`, `maim`, `scrot`, `spectacle`,
//!   `gnome-screenshot`, `xfce4-screenshooter`, `flameshot`, `import`) and optional `tesseract` OCR.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use mioclip_exec::{ClipboardImageInfo, OcrResult};

const MAX_OCR_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
static CAPTURE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct CaptureGuard;
impl Drop for CaptureGuard {
    fn drop(&mut self) {
        CAPTURE_IN_FLIGHT.store(false, Ordering::Release);
    }
}

fn acquire_capture_guard() -> Result<CaptureGuard, String> {
    CAPTURE_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map(|_| CaptureGuard)
        .map_err(|_| "another screen capture is already active".to_owned())
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(any(windows, test))]
fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x303F | 0x3040..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF
    )
}

#[cfg(any(target_os = "macos", test))]
fn macos_temp_capture_filename(stamp: u64, idx: usize) -> String {
    format!("tmp_cap_{stamp}_{idx}.png")
}

#[cfg(any(target_os = "macos", test))]
fn macos_cocoa_to_cg_rect(
    primary_h: f64,
    origin_x: f64,
    origin_y: f64,
    width: f64,
    height: f64,
) -> (i32, i32, i32, i32) {
    let cg_x = origin_x.round() as i32;
    let cg_y = (primary_h - (origin_y + height)).round() as i32;
    let cg_w = width.round() as i32;
    let cg_h = height.round() as i32;
    (cg_x, cg_y, cg_w, cg_h)
}

#[cfg(any(target_os = "macos", test))]
fn macos_screencapture_rect_arg(cg_x: i32, cg_y: i32, cg_w: i32, cg_h: i32) -> String {
    format!("-R{cg_x},{cg_y},{cg_w},{cg_h}")
}

#[cfg(any(windows, test))]
fn copy_bgra_rect(
    dst: &mut [u8],
    src: &[u8],
    full_w: i32,
    full_h: i32,
    rect: (i32, i32, i32, i32),
) {
    if full_w <= 0 || full_h <= 0 {
        return;
    }
    let expected = (full_w as usize)
        .saturating_mul(full_h as usize)
        .saturating_mul(4);
    if dst.len() < expected || src.len() < expected {
        return;
    }
    let x0 = rect.0.clamp(0, full_w) as usize;
    let y0 = rect.1.clamp(0, full_h) as usize;
    let x1 = rect.2.clamp(0, full_w) as usize;
    let y1 = rect.3.clamp(0, full_h) as usize;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let stride = (full_w as usize) * 4;
    let row_len = (x1 - x0) * 4;
    for y in y0..y1 {
        let start = y * stride + x0 * 4;
        let end = start + row_len;
        dst[start..end].copy_from_slice(&src[start..end]);
    }
}

/// Removes spurious ASCII spaces inserted by Windows WinRT OCR between adjacent CJK characters
/// while preserving spaces around Latin/numeric tokens and keeping newlines intact.
#[cfg(any(windows, test))]
pub(crate) fn clean_cjk_ocr_spaces(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == ' '
            && let Some(prev) = out.chars().next_back()
            && is_cjk_char(prev)
        {
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            if j < chars.len() && is_cjk_char(chars[j]) {
                i = j;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// Preprocesses screenshots for Windows WinRT OCR: auto-inverts dark backgrounds with a gentle
/// contrast boost and 2× upscales small images (clamped to 4096 px) before PNG encoding.
#[cfg(any(windows, test))]
pub(crate) fn preprocess_image_for_winrt_ocr(raw: &[u8]) -> Result<Vec<u8>, String> {
    use image::ImageEncoder as _;

    let img =
        image::load_from_memory(raw).map_err(|e| format!("failed to decode image for OCR: {e}"))?;
    let mut rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return Err("OCR image has zero dimension".into());
    }

    let pixel_count = (w as usize).saturating_mul(h as usize);
    let mut luma_sum: f64 = 0.0;
    for px in rgb.pixels() {
        luma_sum += 0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2]);
    }
    let avg_luma = luma_sum / (pixel_count.max(1) as f64);
    if avg_luma < 128.0 {
        for ch in rgb.as_mut() {
            let inv = 255.0 - f32::from(*ch);
            *ch = ((inv - 128.0) * 1.15 + 128.0).clamp(0.0, 255.0) as u8;
        }
    }

    let final_rgb = if w.max(h) < 2200 {
        let nw = (w.saturating_mul(2)).min(4096);
        let nh = (h.saturating_mul(2)).min(4096);
        image::imageops::resize(&rgb, nw, nh, image::imageops::FilterType::CatmullRom)
    } else {
        rgb
    };

    let (fw, fh) = final_rgb.dimensions();
    let mut buf = Vec::new();
    image::codecs::png::PngEncoder::new(&mut buf)
        .write_image(final_rgb.as_raw(), fw, fh, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("failed to encode preprocessed PNG for OCR: {e}"))?;
    Ok(buf)
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::fs;
    use std::path::Path;
    use std::sync::OnceLock;

    use image::ImageEncoder as _;
    use mioclip_exec::{ClipboardImageInfo, OcrLine, OcrResult};
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapDecoder, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
    use windows::Win32::Foundation::{
        COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, S_FALSE, S_OK, SIZE, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
        CreateFontW, CreatePen, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject,
        FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FillRect, GetDC,
        GetStockObject, GetTextExtentPoint32W, HBITMAP, HDC, HGDIOBJ, HOLLOW_BRUSH, InvalidateRect,
        MONITOR_DEFAULTTONEAREST, MonitorFromPoint, PAINTSTRUCT, PS_SOLID, Rectangle, ReleaseDC,
        SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GW_HWNDPREV,
        GWLP_USERDATA, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindow,
        GetWindowLongPtrW, GetWindowThreadProcessId, HWND_BOTTOM, HWND_TOPMOST, IDC_CROSS,
        IsIconic, IsWindow, IsWindowVisible, LoadCursorW, MSG, PostQuitMessage, RegisterClassW,
        SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
        SW_SHOW, SW_SHOWNA, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
        ShowWindowAsync, TranslateMessage, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
        WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
        WM_RBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };
    use windows::core::{BOOL, HSTRING, w};

    use super::{MAX_OCR_IMAGE_BYTES, now_millis};

    const VK_ESCAPE_CODE: usize = 0x1B;

    fn create_dib_top_down(hdc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u8)> {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbm =
            unsafe { CreateDIBSection(Some(hdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
        if bits.is_null() {
            let _ = unsafe { DeleteObject(HGDIOBJ(hbm.0)) };
            return None;
        }
        Some((hbm, bits.cast::<u8>()))
    }

    struct OverlayCanvas {
        mem_dc: HDC,
        frame_bm: HBITMAP,
        old_bm: HGDIOBJ,
        frame_ptr: *mut u8,
        total_bytes: usize,
    }

    impl Drop for OverlayCanvas {
        fn drop(&mut self) {
            unsafe {
                let _ = SelectObject(self.mem_dc, self.old_bm);
                let _ = DeleteObject(HGDIOBJ(self.frame_bm.0));
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }

    struct OverlayState {
        vx: i32,
        vy: i32,
        width: i32,
        height: i32,
        orig_bgra: Vec<u8>,
        dim_bgra: Vec<u8>,
        canvas: OverlayCanvas,
        prev_dirty: Option<RECT>,
        dragging: bool,
        start_x: i32,
        start_y: i32,
        cur_x: i32,
        cur_y: i32,
        selected: Option<(i32, i32, i32, i32)>,
        cancelled: bool,
    }

    impl OverlayState {
        fn sel_rect(&self) -> Option<(i32, i32, i32, i32)> {
            if !self.dragging {
                return None;
            }
            let x0 = self.start_x.min(self.cur_x).clamp(0, self.width);
            let y0 = self.start_y.min(self.cur_y).clamp(0, self.height);
            let x1 = self.start_x.max(self.cur_x).clamp(0, self.width);
            let y1 = self.start_y.max(self.cur_y).clamp(0, self.height);
            Some((x0, y0, x1, y1))
        }
    }

    fn monitor_scale_at(vx: i32, vy: i32, x: i32, y: i32) -> f32 {
        let mon = unsafe {
            MonitorFromPoint(
                POINT {
                    x: vx + x,
                    y: vy + y,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        };
        let mut dpi_x = 96_u32;
        let mut dpi_y = 96_u32;
        if unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok()
            && dpi_x > 0
        {
            (dpi_x.max(96) as f32 / 96.0).clamp(1.0, 3.0)
        } else {
            1.0
        }
    }

    fn selection_invalidate_rect(state: &OverlayState) -> Option<RECT> {
        let (x0, y0, x1, y1) = state.sel_rect()?;
        let scale = monitor_scale_at(state.vx, state.vy, x0, y0);
        let pad_side = (20.0 * scale).ceil() as i32;
        let pad_vert = (56.0 * scale).ceil() as i32;
        let pad_right = (240.0 * scale).ceil() as i32;
        Some(RECT {
            left: (x0 - pad_side).clamp(0, state.width),
            top: (y0 - pad_vert).clamp(0, state.height),
            right: (x1 + pad_right).clamp(0, state.width),
            bottom: (y1 + pad_vert).clamp(0, state.height),
        })
    }

    fn invalidate_selection_change(hwnd: HWND, prev: Option<RECT>, next: Option<RECT>) {
        if let Some(r) = prev {
            let _ = unsafe { InvalidateRect(Some(hwnd), Some(&r), false) };
        }
        if let Some(r) = next {
            let _ = unsafe { InvalidateRect(Some(hwnd), Some(&r), false) };
        }
    }

    fn loword_i32(lp: LPARAM) -> i32 {
        (lp.0 & 0xffff) as i16 as i32
    }

    fn hiword_i32(lp: LPARAM) -> i32 {
        ((lp.0 >> 16) & 0xffff) as i16 as i32
    }

    unsafe fn paint_overlay(hwnd: HWND, state: &mut OverlayState) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = unsafe { windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps) };
        if hdc.is_invalid() {
            return;
        }

        let w = state.width;
        let h = state.height;
        let mem_dc = state.canvas.mem_dc;
        {
            // SAFETY: frame_ptr is valid for total_bytes = w * h * 4 bytes and no GDI calls touch it inside this block.
            let frame = unsafe {
                std::slice::from_raw_parts_mut(state.canvas.frame_ptr, state.canvas.total_bytes)
            };
            if let Some(old) = state.prev_dirty.take() {
                super::copy_bgra_rect(
                    frame,
                    &state.dim_bgra,
                    w,
                    h,
                    (old.left, old.top, old.right, old.bottom),
                );
            }
            if let Some((x0, y0, x1, y1)) = state.sel_rect()
                && x1 > x0
                && y1 > y0
            {
                super::copy_bgra_rect(frame, &state.orig_bgra, w, h, (x0, y0, x1, y1));
            }
        }

        if let Some((x0, y0, x1, y1)) = state.sel_rect()
            && x1 > x0
            && y1 > y0
        {
            let scale = monitor_scale_at(state.vx, state.vy, x0, y0);
            let pen_w = (2.0 * scale).round().max(1.0) as i32;
            let pen = unsafe { CreatePen(PS_SOLID, pen_w, COLORREF(0x00FF_7A00)) };
            let old_pen = unsafe { SelectObject(mem_dc, HGDIOBJ(pen.0)) };
            let hollow = unsafe { GetStockObject(HOLLOW_BRUSH) };
            let old_brush = unsafe { SelectObject(mem_dc, hollow) };
            let _ = unsafe { Rectangle(mem_dc, x0, y0, x1, y1) };
            let _ = unsafe { SelectObject(mem_dc, old_brush) };
            let _ = unsafe { SelectObject(mem_dc, old_pen) };
            let _ = unsafe { DeleteObject(HGDIOBJ(pen.0)) };

            let label = format!("{} × {}", x1 - x0, y1 - y0);
            let wide: Vec<u16> = label.encode_utf16().collect();
            let font_h = -(13.0 * scale).round().max(12.0) as i32;
            let font = unsafe {
                CreateFontW(
                    font_h,
                    0,
                    0,
                    0,
                    500,
                    0,
                    0,
                    0,
                    FONT_CHARSET(1),
                    FONT_OUTPUT_PRECISION(0),
                    FONT_CLIP_PRECISION(0),
                    FONT_QUALITY(5),
                    0,
                    w!("Segoe UI"),
                )
            };
            let old_font = if !font.0.is_null() {
                Some(unsafe { SelectObject(mem_dc, HGDIOBJ(font.0)) })
            } else {
                None
            };

            let mut text_sz = SIZE::default();
            let measured = unsafe { GetTextExtentPoint32W(mem_dc, &wide, &mut text_sz) }.as_bool();
            let pad_x = (8.0 * scale).round() as i32;
            let pad_y = (4.0 * scale).round() as i32;
            let gap = (6.0 * scale).round() as i32;
            let (tw, th) = if measured && text_sz.cx > 0 && text_sz.cy > 0 {
                (text_sz.cx, text_sz.cy)
            } else {
                (
                    (label.len() as i32) * (8.0 * scale).round() as i32,
                    (16.0 * scale).round() as i32,
                )
            };
            let badge_w = tw + pad_x * 2;
            let badge_h = th + pad_y * 2;
            let bx = x0.clamp(0, (w - badge_w).max(0));
            let by = if y0 >= badge_h + gap {
                y0 - badge_h - gap
            } else {
                (y0 + gap).min((h - badge_h).max(0))
            };
            let badge_rect = RECT {
                left: bx,
                top: by,
                right: bx + badge_w,
                bottom: by + badge_h,
            };
            let bg = unsafe { CreateSolidBrush(COLORREF(0x0024_2424)) };
            let _ = unsafe { FillRect(mem_dc, &badge_rect, bg) };
            let _ = unsafe { DeleteObject(HGDIOBJ(bg.0)) };
            let _ = unsafe { SetBkMode(mem_dc, TRANSPARENT) };
            let _ = unsafe { SetTextColor(mem_dc, COLORREF(0x00FF_FFFF)) };
            let _ = unsafe { TextOutW(mem_dc, bx + pad_x, by + pad_y, &wide) };

            if let Some(prev_f) = old_font {
                let _ = unsafe { SelectObject(mem_dc, prev_f) };
            }
            if !font.0.is_null() {
                let _ = unsafe { DeleteObject(HGDIOBJ(font.0)) };
            }

            let margin = pen_w + 2;
            let dirty_left = (x0 - margin).min(badge_rect.left - 2).clamp(0, w);
            let dirty_top = (y0 - margin).min(badge_rect.top - 2).clamp(0, h);
            let dirty_right = (x1 + margin).max(badge_rect.right + 2).clamp(0, w);
            let dirty_bottom = (y1 + margin).max(badge_rect.bottom + 2).clamp(0, h);
            state.prev_dirty = Some(RECT {
                left: dirty_left,
                top: dirty_top,
                right: dirty_right,
                bottom: dirty_bottom,
            });
        }

        let bx = ps.rcPaint.left.clamp(0, w);
        let by = ps.rcPaint.top.clamp(0, h);
        let bw = ps.rcPaint.right.clamp(0, w) - bx;
        let bh = ps.rcPaint.bottom.clamp(0, h) - by;
        if bw > 0 && bh > 0 {
            let _ = unsafe { BitBlt(hdc, bx, by, bw, bh, Some(mem_dc), bx, by, SRCCOPY) };
        }
        let _ = unsafe { windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps) };
    }

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut OverlayState;
        if ptr.is_null() {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        let state = unsafe { &mut *ptr };
        match msg {
            WM_DPICHANGED => LRESULT(0),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                unsafe { paint_overlay(hwnd, state) };
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let prev = state.prev_dirty;
                state.dragging = true;
                let x = loword_i32(lparam);
                let y = hiword_i32(lparam);
                state.start_x = x;
                state.start_y = y;
                state.cur_x = x;
                state.cur_y = y;
                unsafe { SetCapture(hwnd) };
                invalidate_selection_change(hwnd, prev, selection_invalidate_rect(state));
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if state.dragging {
                    let prev = state.prev_dirty;
                    state.cur_x = loword_i32(lparam);
                    state.cur_y = hiword_i32(lparam);
                    invalidate_selection_change(hwnd, prev, selection_invalidate_rect(state));
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if state.dragging {
                    state.cur_x = loword_i32(lparam);
                    state.cur_y = hiword_i32(lparam);
                    if let Some((x0, y0, x1, y1)) = state.sel_rect()
                        && (x1 - x0) >= 4
                        && (y1 - y0) >= 4
                    {
                        state.selected = Some((x0, y0, x1, y1));
                    } else {
                        state.cancelled = true;
                    }
                    state.dragging = false;
                    let _ = unsafe { ReleaseCapture() };
                    let _ = unsafe { DestroyWindow(hwnd) };
                }
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                state.cancelled = true;
                state.dragging = false;
                let _ = unsafe { ReleaseCapture() };
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if wparam.0 == VK_ESCAPE_CODE {
                    state.cancelled = true;
                    state.dragging = false;
                    let _ = unsafe { ReleaseCapture() };
                    let _ = unsafe { DestroyWindow(hwnd) };
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                if state.dragging && state.selected.is_none() {
                    state.cancelled = true;
                    state.dragging = false;
                    let _ = unsafe { DestroyWindow(hwnd) };
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                state.cancelled = true;
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    struct HiddenOwnWindow {
        hwnd: HWND,
        /// Nearest visible external top-level window directly above `hwnd` in Z-order before hiding.
        /// `None` means `hwnd` had no visible external window above it (i.e., it was already on top).
        insert_after: Option<HWND>,
    }

    struct OwnWindowsHideGuard {
        hidden: Vec<HiddenOwnWindow>,
        prev_foreground: Option<HWND>,
    }

    impl OwnWindowsHideGuard {
        fn find_external_prev(hwnd: HWND, own_pid: u32) -> Option<HWND> {
            let mut cur = hwnd;
            for _ in 0..256 {
                let Ok(prev) = (unsafe { GetWindow(cur, GW_HWNDPREV) }) else {
                    return None;
                };
                if prev.0.is_null() {
                    return None;
                }
                let mut prev_pid: u32 = 0;
                unsafe { GetWindowThreadProcessId(prev, Some(&mut prev_pid)) };
                if prev_pid != own_pid
                    && unsafe { IsWindowVisible(prev) }.as_bool()
                    && !unsafe { IsIconic(prev) }.as_bool()
                {
                    return Some(prev);
                }
                cur = prev;
            }
            None
        }

        fn hide_all() -> Self {
            struct EnumCtx {
                pid: u32,
                hidden: Vec<HiddenOwnWindow>,
            }
            unsafe extern "system" fn collect_own_visible_windows(
                hwnd: HWND,
                lparam: LPARAM,
            ) -> BOOL {
                let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
                let mut win_pid: u32 = 0;
                unsafe { GetWindowThreadProcessId(hwnd, Some(&mut win_pid)) };
                if win_pid == ctx.pid
                    && unsafe { IsWindowVisible(hwnd) }.as_bool()
                    && !unsafe { IsIconic(hwnd) }.as_bool()
                {
                    let insert_after = OwnWindowsHideGuard::find_external_prev(hwnd, ctx.pid);
                    ctx.hidden.push(HiddenOwnWindow { hwnd, insert_after });
                }
                BOOL(1)
            }

            let own_pid = std::process::id();
            let fg = unsafe { GetForegroundWindow() };
            let prev_foreground = if !fg.0.is_null() && !unsafe { IsIconic(fg) }.as_bool() {
                let mut fg_pid: u32 = 0;
                unsafe { GetWindowThreadProcessId(fg, Some(&mut fg_pid)) };
                (fg_pid != own_pid).then_some(fg)
            } else {
                None
            };

            let mut ctx = EnumCtx {
                pid: own_pid,
                hidden: Vec::new(),
            };
            let _ = unsafe {
                EnumWindows(
                    Some(collect_own_visible_windows),
                    LPARAM((&mut ctx as *mut EnumCtx) as isize),
                )
            };
            for item in &ctx.hidden {
                let _ = unsafe { ShowWindowAsync(item.hwnd, SW_HIDE) };
            }
            // Give hidden windows and any just-closed Tools Bar time to composite out of DWM.
            std::thread::sleep(std::time::Duration::from_millis(80));
            Self {
                hidden: ctx.hidden,
                prev_foreground,
            }
        }
    }

    impl Drop for OwnWindowsHideGuard {
        fn drop(&mut self) {
            if let Some(fg) = self.prev_foreground
                && unsafe { IsWindow(Some(fg)) }.as_bool()
                && !unsafe { IsIconic(fg) }.as_bool()
            {
                let _ = unsafe { SetForegroundWindow(fg) };
            }
            for item in self.hidden.iter().rev() {
                if let Some(anchor) = item.insert_after {
                    let target_anchor = if unsafe { IsWindow(Some(anchor)) }.as_bool() {
                        anchor
                    } else {
                        HWND_BOTTOM
                    };
                    let _ = unsafe {
                        SetWindowPos(
                            item.hwnd,
                            Some(target_anchor),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE
                                | SWP_NOSIZE
                                | SWP_NOACTIVATE
                                | SWP_SHOWWINDOW
                                | SWP_ASYNCWINDOWPOS,
                        )
                    };
                } else {
                    let _ = unsafe { ShowWindowAsync(item.hwnd, SW_SHOWNA) };
                }
            }
        }
    }

    pub(super) fn capture_screen_region(
        dest_dir: &Path,
    ) -> Result<Option<ClipboardImageInfo>, String> {
        let _hide_guard = OwnWindowsHideGuard::hide_all();

        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        if vw <= 0 || vh <= 0 {
            return Err("invalid virtual screen dimensions".into());
        }

        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.is_invalid() {
            return Err("failed to acquire screen DC".into());
        }
        let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        let dib = create_dib_top_down(mem_dc, vw, vh);
        let Some((hbm, bits_ptr)) = dib else {
            let _ = unsafe { DeleteDC(mem_dc) };
            let _ = unsafe { ReleaseDC(None, screen_dc) };
            return Err("failed to create screen capture bitmap".into());
        };
        let old_bm = unsafe { SelectObject(mem_dc, HGDIOBJ(hbm.0)) };
        let blt_ok =
            unsafe { BitBlt(mem_dc, 0, 0, vw, vh, Some(screen_dc), vx, vy, SRCCOPY) }.is_ok();
        let total_bytes = (vw as usize) * (vh as usize) * 4;
        let orig_bgra = if blt_ok {
            unsafe { std::slice::from_raw_parts(bits_ptr, total_bytes) }.to_vec()
        } else {
            Vec::new()
        };
        let _ = unsafe { SelectObject(mem_dc, old_bm) };
        let _ = unsafe { DeleteObject(HGDIOBJ(hbm.0)) };
        let _ = unsafe { DeleteDC(mem_dc) };

        if !blt_ok || orig_bgra.is_empty() {
            let _ = unsafe { ReleaseDC(None, screen_dc) };
            return Err("screen BitBlt capture failed".into());
        }

        let mut dim_bgra = orig_bgra.clone();
        for px in dim_bgra.as_chunks_mut::<4>().0 {
            px[0] /= 2;
            px[1] /= 2;
            px[2] /= 2;
            px[3] = 255;
        }

        let canvas_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        let canvas_dib = if !canvas_dc.is_invalid() {
            create_dib_top_down(canvas_dc, vw, vh)
        } else {
            None
        };
        let _ = unsafe { ReleaseDC(None, screen_dc) };
        let Some((frame_bm, frame_ptr)) = canvas_dib else {
            if !canvas_dc.is_invalid() {
                let _ = unsafe { DeleteDC(canvas_dc) };
            }
            return Err("failed to create capture overlay backbuffer".into());
        };
        let canvas_old_bm = unsafe { SelectObject(canvas_dc, HGDIOBJ(frame_bm.0)) };
        unsafe {
            std::slice::from_raw_parts_mut(frame_ptr, total_bytes).copy_from_slice(&dim_bgra);
        }
        let canvas = OverlayCanvas {
            mem_dc: canvas_dc,
            frame_bm,
            old_bm: canvas_old_bm,
            frame_ptr,
            total_bytes,
        };

        static CLASS_INIT: OnceLock<Result<(), String>> = OnceLock::new();
        let class_name = w!("MioClipScreenCaptureOverlay");
        let reg = CLASS_INIT.get_or_init(|| {
            let cursor = unsafe { LoadCursorW(None, IDC_CROSS) }.unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(overlay_wnd_proc),
                lpszClassName: class_name,
                hCursor: cursor,
                ..Default::default()
            };
            let atom = unsafe { RegisterClassW(&wc) };
            if atom == 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() != Some(1410) {
                    return Err(format!("RegisterClassW failed: {err}"));
                }
            }
            Ok(())
        });
        if let Err(e) = reg {
            return Err(e.clone());
        }

        let mut state = Box::new(OverlayState {
            vx,
            vy,
            width: vw,
            height: vh,
            orig_bgra,
            dim_bgra,
            canvas,
            prev_dirty: None,
            dragging: false,
            start_x: 0,
            start_y: 0,
            cur_x: 0,
            cur_y: 0,
            selected: None,
            cancelled: false,
        });
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class_name,
                w!("MioClip Capture"),
                WS_POPUP,
                vx,
                vy,
                vw,
                vh,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|e| format!("failed to create capture overlay: {e}"))?;

        let state_ptr: *mut OverlayState = &mut *state;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };
        let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), vx, vy, vw, vh, SWP_SHOWWINDOW) };
        let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
        let _ = unsafe { SetForegroundWindow(hwnd) };
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };

        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            let _ = unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        }

        let Some((x0, y0, x1, y1)) = state.selected else {
            return Ok(None);
        };
        if state.cancelled {
            return Ok(None);
        }

        let crop_w = (x1 - x0) as u32;
        let crop_h = (y1 - y0) as u32;
        let mut rgba = Vec::with_capacity((crop_w as usize) * (crop_h as usize) * 4);
        let stride = (vw as usize) * 4;
        for y in y0 as usize..y1 as usize {
            for x in x0 as usize..x1 as usize {
                let off = y * stride + x * 4;
                rgba.push(state.orig_bgra[off + 2]);
                rgba.push(state.orig_bgra[off + 1]);
                rgba.push(state.orig_bgra[off]);
                rgba.push(255);
            }
        }

        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&rgba, crop_w, crop_h, image::ExtendedColorType::Rgba8)
            .map_err(|e| format!("failed to encode screenshot PNG: {e}"))?;

        fs::create_dir_all(dest_dir)
            .map_err(|e| format!("failed to create screenshot directory: {e}"))?;
        let out_path = dest_dir.join(format!("cap_{}.png", now_millis()));
        let tmp_path = out_path.with_extension("tmp");
        fs::write(&tmp_path, &png).map_err(|e| format!("failed to write screenshot: {e}"))?;
        if let Err(e) = fs::rename(&tmp_path, &out_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("failed to finalize screenshot: {e}"));
        }

        Ok(Some(ClipboardImageInfo {
            path: out_path.to_string_lossy().into_owned(),
            width: crop_w,
            height: crop_h,
            bytes: png.len() as u64,
        }))
    }

    struct ComInitGuard(bool);
    impl Drop for ComInitGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn normalize_image_bytes_for_winrt(raw: &[u8]) -> Result<Vec<u8>, String> {
        super::preprocess_image_for_winrt_ocr(raw)
    }

    pub(super) fn recognize_ocr(
        image_path: &Path,
        language: Option<&str>,
    ) -> Result<OcrResult, String> {
        let meta = fs::metadata(image_path).map_err(|e| format!("failed to stat image: {e}"))?;
        if !meta.is_file() {
            return Err("OCR target is not a regular file".into());
        }
        if meta.len() == 0 || meta.len() > MAX_OCR_IMAGE_BYTES {
            return Err(format!(
                "OCR image size out of range (max {MAX_OCR_IMAGE_BYTES} bytes)"
            ));
        }
        let raw = fs::read(image_path).map_err(|e| format!("failed to read image: {e}"))?;
        let bytes = normalize_image_bytes_for_winrt(&raw)?;

        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _com_guard = ComInitGuard(hr == S_OK || hr == S_FALSE);

        let stream = InMemoryRandomAccessStream::new()
            .map_err(|e| format!("failed to create WinRT stream: {e}"))?;
        let writer = DataWriter::CreateDataWriter(&stream)
            .map_err(|e| format!("failed to create DataWriter: {e}"))?;
        writer
            .WriteBytes(&bytes)
            .map_err(|e| format!("failed to buffer OCR image bytes: {e}"))?;
        writer
            .StoreAsync()
            .map_err(|e| format!("DataWriter::StoreAsync failed: {e}"))?
            .join()
            .map_err(|e| format!("DataWriter::StoreAsync join failed: {e}"))?;
        writer
            .DetachStream()
            .map_err(|e| format!("DataWriter::DetachStream failed: {e}"))?;
        stream
            .Seek(0)
            .map_err(|e| format!("InMemoryRandomAccessStream::Seek failed: {e}"))?;

        let decoder = BitmapDecoder::CreateAsync(&stream)
            .map_err(|e| format!("BitmapDecoder::CreateAsync failed: {e}"))?
            .join()
            .map_err(|e| format!("BitmapDecoder decode failed: {e}"))?;
        let bitmap: SoftwareBitmap = decoder
            .GetSoftwareBitmapAsync()
            .map_err(|e| format!("GetSoftwareBitmapAsync failed: {e}"))?
            .join()
            .map_err(|e| format!("GetSoftwareBitmapAsync join failed: {e}"))?;

        let engine = language
            .and_then(|tag| Language::CreateLanguage(&HSTRING::from(tag)).ok())
            .and_then(|lang| OcrEngine::TryCreateFromLanguage(&lang).ok())
            .or_else(|| OcrEngine::TryCreateFromUserProfileLanguages().ok())
            .ok_or_else(|| {
                "Windows OCR engine unavailable for the requested or system language".to_owned()
            })?;

        let active_lang = engine
            .RecognizerLanguage()
            .and_then(|l| l.LanguageTag())
            .map(|h| h.to_string_lossy())
            .unwrap_or_default();

        let result = engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| format!("OcrEngine::RecognizeAsync failed: {e}"))?
            .join()
            .map_err(|e| format!("OcrEngine recognition failed: {e}"))?;

        let mut lines = Vec::new();
        if let Ok(win_lines) = result.Lines() {
            for line in win_lines {
                if let Ok(txt) = line.Text() {
                    let s = super::clean_cjk_ocr_spaces(&txt.to_string_lossy());
                    if !s.is_empty() {
                        lines.push(OcrLine { text: s });
                    }
                }
            }
        }
        let text = if !lines.is_empty() {
            lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            super::clean_cjk_ocr_spaces(
                &result
                    .Text()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default(),
            )
        };

        Ok(OcrResult {
            text,
            lines,
            language: active_lang,
        })
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::cell::RefCell;
    use std::ffi::{CString, c_void};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::ptr;
    use std::sync::{OnceLock, mpsc};

    use mioclip_exec::{ClipboardImageInfo, OcrLine, OcrResult};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
    use objc2::{msg_send, sel};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    use super::{MAX_OCR_IMAGE_BYTES, now_millis};

    #[link(name = "Vision", kind = "framework")]
    unsafe extern "C" {}

    unsafe extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    #[derive(Clone)]
    struct ScreenInfo {
        cocoa_x: f64,
        cocoa_y: f64,
        cocoa_w: f64,
        cocoa_h: f64,
        cg_x: i32,
        cg_y: i32,
        cg_w: i32,
        cg_h: i32,
        tmp_path: PathBuf,
        img_w: u32,
        img_h: u32,
    }

    struct OverlaySelection {
        screen_idx: usize,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        view_w: f64,
        view_h: f64,
    }

    struct OverlayEntry {
        screen_idx: usize,
        view_ptr: usize,
        win_ptr: usize,
        image_ptr: usize,
        view_w: f64,
        view_h: f64,
        img_w: u32,
        img_h: u32,
    }

    struct OverlaySession {
        entries: Vec<OverlayEntry>,
        active_screen: Option<usize>,
        start_pt: NSPoint,
        cur_pt: NSPoint,
        dragging: bool,
        tx: mpsc::Sender<Option<OverlaySelection>>,
    }

    thread_local! {
        static ACTIVE_OVERLAY: RefCell<Option<OverlaySession>> = const { RefCell::new(None) };
    }

    struct OverlayLaunchPayload {
        screens: Vec<ScreenInfo>,
        tx: mpsc::Sender<Option<OverlaySelection>>,
    }

    fn run_on_main<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (tx, rx) = mpsc::channel();
        let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(move || {
            let _ = tx.send(f());
        }));
        extern "C" fn trampoline(ctx: *mut c_void) {
            let job = unsafe { Box::from_raw(ctx.cast::<Box<dyn FnOnce() + Send>>()) };
            job();
        }
        unsafe {
            dispatch_async_f(
                ptr::addr_of!(_dispatch_main_q),
                Box::into_raw(boxed).cast::<c_void>(),
                trampoline,
            );
        }
        rx.recv().ok()
    }

    fn dispatch_main(f: impl FnOnce() + Send + 'static) {
        let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
        extern "C" fn trampoline(ctx: *mut c_void) {
            let job = unsafe { Box::from_raw(ctx.cast::<Box<dyn FnOnce() + Send>>()) };
            job();
        }
        unsafe {
            dispatch_async_f(
                ptr::addr_of!(_dispatch_main_q),
                Box::into_raw(boxed).cast::<c_void>(),
                trampoline,
            );
        }
    }

    fn ns_string(s: &str) -> *mut AnyObject {
        let Some(cls) = AnyClass::get(c"NSString") else {
            return ptr::null_mut();
        };
        let Ok(cstr) = CString::new(s) else {
            return ptr::null_mut();
        };
        unsafe { msg_send![cls, stringWithUTF8String: cstr.as_ptr()] }
    }

    fn ns_to_string(obj: *mut AnyObject) -> Option<String> {
        if obj.is_null() {
            return None;
        }
        let ptr_c: *const std::ffi::c_char = unsafe { msg_send![obj, UTF8String] };
        if ptr_c.is_null() {
            return None;
        }
        Some(
            unsafe { std::ffi::CStr::from_ptr(ptr_c) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    fn normalized_rect(a: NSPoint, b: NSPoint, max_w: f64, max_h: f64) -> (f64, f64, f64, f64) {
        let x1 = a.x.clamp(0.0, max_w);
        let y1 = a.y.clamp(0.0, max_h);
        let x2 = b.x.clamp(0.0, max_w);
        let y2 = b.y.clamp(0.0, max_h);
        let rx = x1.min(x2);
        let ry = y1.min(y2);
        let rw = (x2 - x1).abs();
        let rh = (y2 - y1).abs();
        (rx, ry, rw, rh)
    }

    fn fill_rect_color(rect: NSRect, r: f64, g: f64, b: f64, a: f64) {
        let Some(color_cls) = AnyClass::get(c"NSColor") else {
            return;
        };
        let Some(path_cls) = AnyClass::get(c"NSBezierPath") else {
            return;
        };
        unsafe {
            let color: *mut AnyObject =
                msg_send![color_cls, colorWithSRGBRed: r, green: g, blue: b, alpha: a];
            if !color.is_null() {
                let _: () = msg_send![color, setFill];
                let _: () = msg_send![path_cls, fillRect: rect];
            }
        }
    }

    fn stroke_rect_color(rect: NSRect, width: f64, r: f64, g: f64, b: f64, a: f64) {
        let Some(color_cls) = AnyClass::get(c"NSColor") else {
            return;
        };
        let Some(path_cls) = AnyClass::get(c"NSBezierPath") else {
            return;
        };
        unsafe {
            let color: *mut AnyObject =
                msg_send![color_cls, colorWithSRGBRed: r, green: g, blue: b, alpha: a];
            let bp: *mut AnyObject = msg_send![path_cls, bezierPathWithRect: rect];
            if !color.is_null() && !bp.is_null() {
                let _: () = msg_send![color, setStroke];
                let _: () = msg_send![bp, setLineWidth: width];
                let _: () = msg_send![bp, stroke];
            }
        }
    }

    fn draw_size_pill(label: &str, rx: f64, ry: f64, rh: f64, view_w: f64, view_h: f64) {
        let (Some(color_cls), Some(path_cls), Some(font_cls), Some(dict_cls)) = (
            AnyClass::get(c"NSColor"),
            AnyClass::get(c"NSBezierPath"),
            AnyClass::get(c"NSFont"),
            AnyClass::get(c"NSDictionary"),
        ) else {
            return;
        };
        let ns_lbl = ns_string(label);
        if ns_lbl.is_null() {
            return;
        }
        let font_key = ns_string("NSFont");
        let color_key = ns_string("NSColor");
        if font_key.is_null() || color_key.is_null() {
            return;
        }
        unsafe {
            let font: *mut AnyObject =
                msg_send![font_cls, monospacedDigitSystemFontOfSize: 12.0f64, weight: 0.23f64];
            let fg: *mut AnyObject = msg_send![color_cls, colorWithSRGBRed: 1.0f64, green: 1.0f64, blue: 1.0f64, alpha: 0.96f64];
            if font.is_null() || fg.is_null() {
                return;
            }
            let keys = [font_key, color_key];
            let vals = [font, fg];
            let attrs: *mut AnyObject = msg_send![
                dict_cls,
                dictionaryWithObjects: vals.as_ptr(),
                forKeys: keys.as_ptr(),
                count: 2usize
            ];
            if attrs.is_null() {
                return;
            }
            let text_sz: NSSize = msg_send![ns_lbl, sizeWithAttributes: attrs];
            let pad_x = 8.0f64;
            let pad_y = 4.0f64;
            let pill_w = text_sz.width + pad_x * 2.0;
            let pill_h = text_sz.height + pad_y * 2.0;
            let px = rx.clamp(6.0, (view_w - pill_w - 6.0).max(6.0));
            let py = if ry >= pill_h + 10.0 {
                ry - pill_h - 6.0
            } else if ry + rh + pill_h + 10.0 <= view_h {
                ry + rh + 6.0
            } else {
                (ry + 6.0).min((view_h - pill_h - 6.0).max(6.0))
            };
            let pill_rect = NSRect::new(NSPoint::new(px, py), NSSize::new(pill_w, pill_h));
            let bg: *mut AnyObject = msg_send![color_cls, colorWithSRGBRed: 0.08f64, green: 0.09f64, blue: 0.11f64, alpha: 0.84f64];
            let bp: *mut AnyObject = msg_send![
                path_cls,
                bezierPathWithRoundedRect: pill_rect,
                xRadius: 6.0f64,
                yRadius: 6.0f64
            ];
            if !bg.is_null() && !bp.is_null() {
                let _: () = msg_send![bg, setFill];
                let _: () = msg_send![bp, fill];
            }
            let _: () = msg_send![
                ns_lbl,
                drawAtPoint: NSPoint::new(px + pad_x, py + pad_y),
                withAttributes: attrs
            ];
        }
    }

    extern "C" fn release_overlay_objects_on_main(ctx: *mut c_void) {
        let objs = unsafe { Box::from_raw(ctx.cast::<Vec<(usize, usize, usize)>>()) };
        autoreleasepool(|_| {
            for (win_ptr, view_ptr, img_ptr) in *objs {
                unsafe {
                    if win_ptr != 0 {
                        let _: () = msg_send![win_ptr as *mut AnyObject, release];
                    }
                    if view_ptr != 0 {
                        let _: () = msg_send![view_ptr as *mut AnyObject, release];
                    }
                    if img_ptr != 0 {
                        let _: () = msg_send![img_ptr as *mut AnyObject, release];
                    }
                }
            }
        });
        mioclip_core::win::trim_working_set();
    }

    fn finish_overlay(selection: Option<OverlaySelection>) {
        let taken = ACTIVE_OVERLAY.with(|slot| slot.borrow_mut().take());
        let Some(session) = taken else {
            return;
        };
        let mut to_release = Vec::with_capacity(session.entries.len());
        autoreleasepool(|_| {
            let tiny = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
            for entry in session.entries {
                unsafe {
                    let win = entry.win_ptr as *mut AnyObject;
                    let view = entry.view_ptr as *mut AnyObject;
                    if !win.is_null() {
                        let _: () = msg_send![win, orderOut: ptr::null_mut::<AnyObject>()];
                        let _: () = msg_send![win, setContentView: ptr::null_mut::<AnyObject>()];
                    }
                    if !view.is_null() {
                        let _: () = msg_send![view, removeFromSuperview];
                    }
                    if !win.is_null() {
                        // Shrink before closing so CoreAnimation drops the fullscreen IOSurface immediately.
                        let _: () = msg_send![win, setFrame: tiny, display: Bool::NO];
                        let _: () = msg_send![win, close];
                    }
                }
                to_release.push((entry.win_ptr, entry.view_ptr, entry.image_ptr));
            }
            if let Some(cat_cls) = AnyClass::get(c"CATransaction") {
                unsafe {
                    let _: () = msg_send![cat_cls, flush];
                }
            }
        });
        // Defer final release to the next main-queue turn so active mouseUp:/keyDown:
        // stack frames finish unwinding cleanly before deallocating the window & view.
        let boxed = Box::new(to_release);
        unsafe {
            dispatch_async_f(
                ptr::addr_of!(_dispatch_main_q),
                Box::into_raw(boxed).cast::<c_void>(),
                release_overlay_objects_on_main,
            );
        }
        let _ = session.tx.send(selection);
    }

    fn redraw_all_overlay_views() {
        ACTIVE_OVERLAY.with(|slot| {
            let borrow = slot.borrow();
            let Some(session) = borrow.as_ref() else {
                return;
            };
            for entry in &session.entries {
                let view = entry.view_ptr as *mut AnyObject;
                if !view.is_null() {
                    unsafe {
                        let _: () = msg_send![view, setNeedsDisplay: Bool::YES];
                    }
                }
            }
        });
    }

    fn event_point_in_view(view: *mut AnyObject, event: *mut AnyObject) -> NSPoint {
        unsafe {
            let loc: NSPoint = msg_send![event, locationInWindow];
            msg_send![view, convertPoint: loc, fromView: ptr::null_mut::<AnyObject>()]
        }
    }

    extern "C-unwind" fn win_can_become_key(_this: *mut AnyObject, _sel: Sel) -> Bool {
        Bool::YES
    }

    extern "C-unwind" fn win_can_become_main(_this: *mut AnyObject, _sel: Sel) -> Bool {
        Bool::YES
    }

    extern "C-unwind" fn win_constrain_frame_rect(
        _this: *mut AnyObject,
        _sel: Sel,
        frame_rect: NSRect,
        _screen: *mut AnyObject,
    ) -> NSRect {
        frame_rect
    }

    extern "C-unwind" fn view_is_flipped(_this: *mut AnyObject, _sel: Sel) -> Bool {
        Bool::YES
    }

    extern "C-unwind" fn view_accepts_first_responder(_this: *mut AnyObject, _sel: Sel) -> Bool {
        Bool::YES
    }

    extern "C-unwind" fn view_accepts_first_mouse(
        _this: *mut AnyObject,
        _sel: Sel,
        _event: *mut AnyObject,
    ) -> Bool {
        Bool::YES
    }

    extern "C-unwind" fn view_reset_cursor_rects(this: *mut AnyObject, _sel: Sel) {
        if this.is_null() {
            return;
        }
        let Some(cursor_cls) = AnyClass::get(c"NSCursor") else {
            return;
        };
        unsafe {
            let bounds: NSRect = msg_send![this, bounds];
            let cursor: *mut AnyObject = msg_send![cursor_cls, crosshairCursor];
            if !cursor.is_null() {
                let _: () = msg_send![this, addCursorRect: bounds, cursor: cursor];
            }
        }
    }

    extern "C-unwind" fn view_draw_rect(this: *mut AnyObject, _sel: Sel, _dirty: NSRect) {
        let self_addr = this as usize;
        let snapshot = ACTIVE_OVERLAY.with(|slot| {
            let borrow = slot.borrow();
            let session = borrow.as_ref()?;
            let entry = session.entries.iter().find(|e| e.view_ptr == self_addr)?;
            let sel = if session.dragging && session.active_screen == Some(entry.screen_idx) {
                Some(normalized_rect(
                    session.start_pt,
                    session.cur_pt,
                    entry.view_w,
                    entry.view_h,
                ))
            } else {
                None
            };
            Some((
                entry.image_ptr,
                entry.view_w,
                entry.view_h,
                entry.img_w,
                entry.img_h,
                sel,
            ))
        });
        let Some((image_ptr, view_w, view_h, img_w, img_h, sel)) = snapshot else {
            return;
        };
        let full_rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(view_w, view_h));
        let img = image_ptr as *mut AnyObject;
        if !img.is_null() {
            unsafe {
                let _: () = msg_send![
                    img,
                    drawInRect: full_rect,
                    fromRect: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
                    operation: 2usize,
                    fraction: 1.0f64,
                    respectFlipped: Bool::YES,
                    hints: ptr::null_mut::<AnyObject>()
                ];
            }
        }
        if let Some((rx, ry, rw, rh)) = sel
            && rw >= 2.0
            && rh >= 2.0
        {
            if ry > 0.0 {
                fill_rect_color(
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(view_w, ry)),
                    0.0,
                    0.0,
                    0.0,
                    0.45,
                );
            }
            let bottom_y = ry + rh;
            if bottom_y < view_h {
                fill_rect_color(
                    NSRect::new(
                        NSPoint::new(0.0, bottom_y),
                        NSSize::new(view_w, view_h - bottom_y),
                    ),
                    0.0,
                    0.0,
                    0.0,
                    0.45,
                );
            }
            if rx > 0.0 {
                fill_rect_color(
                    NSRect::new(NSPoint::new(0.0, ry), NSSize::new(rx, rh)),
                    0.0,
                    0.0,
                    0.0,
                    0.45,
                );
            }
            let right_x = rx + rw;
            if right_x < view_w {
                fill_rect_color(
                    NSRect::new(NSPoint::new(right_x, ry), NSSize::new(view_w - right_x, rh)),
                    0.0,
                    0.0,
                    0.0,
                    0.45,
                );
            }
            let sel_rect = NSRect::new(NSPoint::new(rx, ry), NSSize::new(rw, rh));
            stroke_rect_color(sel_rect, 2.0, 1.0, 1.0, 1.0, 0.90);
            stroke_rect_color(sel_rect, 1.0, 0.039, 0.518, 1.0, 1.0);
            let px_w = (rw * (img_w as f64 / view_w.max(1.0))).round() as u32;
            let px_h = (rh * (img_h as f64 / view_h.max(1.0))).round() as u32;
            let label = format!("{px_w} × {px_h}");
            draw_size_pill(&label, rx, ry, rh, view_w, view_h);
        } else {
            fill_rect_color(full_rect, 0.0, 0.0, 0.0, 0.45);
        }
    }

    extern "C-unwind" fn view_mouse_down(this: *mut AnyObject, _sel: Sel, event: *mut AnyObject) {
        let self_addr = this as usize;
        let pt = event_point_in_view(this, event);
        ACTIVE_OVERLAY.with(|slot| {
            let mut borrow = slot.borrow_mut();
            let Some(session) = borrow.as_mut() else {
                return;
            };
            if let Some(entry) = session.entries.iter().find(|e| e.view_ptr == self_addr) {
                session.active_screen = Some(entry.screen_idx);
                session.start_pt = pt;
                session.cur_pt = pt;
                session.dragging = true;
            }
        });
        redraw_all_overlay_views();
    }

    extern "C-unwind" fn view_mouse_dragged(
        this: *mut AnyObject,
        _sel: Sel,
        event: *mut AnyObject,
    ) {
        let self_addr = this as usize;
        let pt = event_point_in_view(this, event);
        let mut changed = false;
        ACTIVE_OVERLAY.with(|slot| {
            let mut borrow = slot.borrow_mut();
            let Some(session) = borrow.as_mut() else {
                return;
            };
            if session.dragging
                && let Some(entry) = session.entries.iter().find(|e| e.view_ptr == self_addr)
                && session.active_screen == Some(entry.screen_idx)
            {
                session.cur_pt = pt;
                changed = true;
            }
        });
        if changed {
            redraw_all_overlay_views();
        }
    }

    extern "C-unwind" fn view_mouse_up(this: *mut AnyObject, _sel: Sel, event: *mut AnyObject) {
        let self_addr = this as usize;
        let pt = event_point_in_view(this, event);
        let outcome = ACTIVE_OVERLAY.with(|slot| {
            let mut borrow = slot.borrow_mut();
            let session = borrow.as_mut()?;
            let entry = session.entries.iter().find(|e| e.view_ptr == self_addr)?;
            if !session.dragging || session.active_screen != Some(entry.screen_idx) {
                return None;
            }
            let (rx, ry, rw, rh) =
                normalized_rect(session.start_pt, pt, entry.view_w, entry.view_h);
            session.dragging = false;
            session.active_screen = None;
            if rw >= 4.0 && rh >= 4.0 {
                Some(OverlaySelection {
                    screen_idx: entry.screen_idx,
                    x: rx,
                    y: ry,
                    w: rw,
                    h: rh,
                    view_w: entry.view_w,
                    view_h: entry.view_h,
                })
            } else {
                None
            }
        });
        if let Some(sel) = outcome {
            finish_overlay(Some(sel));
        } else {
            redraw_all_overlay_views();
        }
    }

    extern "C-unwind" fn view_right_mouse_down(
        _this: *mut AnyObject,
        _sel: Sel,
        _event: *mut AnyObject,
    ) {
        finish_overlay(None);
    }

    extern "C-unwind" fn view_key_down(_this: *mut AnyObject, _sel: Sel, event: *mut AnyObject) {
        if event.is_null() {
            return;
        }
        let key_code: u16 = unsafe { msg_send![event, keyCode] };
        if key_code == 53 {
            finish_overlay(None);
        }
    }

    fn capture_window_class() -> Option<&'static AnyClass> {
        static CLS: OnceLock<&'static AnyClass> = OnceLock::new();
        if let Some(c) = CLS.get() {
            return Some(*c);
        }
        if let Some(existing) = AnyClass::get(c"MioClipCaptureWindow") {
            return Some(*CLS.get_or_init(|| existing));
        }
        let super_cls = AnyClass::get(c"NSWindow")?;
        let mut builder = ClassBuilder::new(c"MioClipCaptureWindow", super_cls)?;
        unsafe {
            builder.add_method(
                sel!(canBecomeKeyWindow),
                win_can_become_key as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
            );
            builder.add_method(
                sel!(canBecomeMainWindow),
                win_can_become_main as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
            );
            builder.add_method(
                sel!(constrainFrameRect:toScreen:),
                win_constrain_frame_rect
                    as extern "C-unwind" fn(*mut AnyObject, Sel, NSRect, *mut AnyObject) -> NSRect,
            );
        }
        let reg = builder.register();
        Some(*CLS.get_or_init(|| reg))
    }

    fn capture_view_class() -> Option<&'static AnyClass> {
        static CLS: OnceLock<&'static AnyClass> = OnceLock::new();
        if let Some(c) = CLS.get() {
            return Some(*c);
        }
        if let Some(existing) = AnyClass::get(c"MioClipCaptureView") {
            return Some(*CLS.get_or_init(|| existing));
        }
        let super_cls = AnyClass::get(c"NSView")?;
        let mut builder = ClassBuilder::new(c"MioClipCaptureView", super_cls)?;
        unsafe {
            builder.add_method(
                sel!(isFlipped),
                view_is_flipped as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
            );
            builder.add_method(
                sel!(acceptsFirstResponder),
                view_accepts_first_responder as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
            );
            builder.add_method(
                sel!(acceptsFirstMouse:),
                view_accepts_first_mouse
                    as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool,
            );
            builder.add_method(
                sel!(resetCursorRects),
                view_reset_cursor_rects as extern "C-unwind" fn(*mut AnyObject, Sel),
            );
            builder.add_method(
                sel!(drawRect:),
                view_draw_rect as extern "C-unwind" fn(*mut AnyObject, Sel, NSRect),
            );
            builder.add_method(
                sel!(mouseDown:),
                view_mouse_down as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(mouseDragged:),
                view_mouse_dragged as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(mouseUp:),
                view_mouse_up as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(rightMouseDown:),
                view_right_mouse_down as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
            );
            builder.add_method(
                sel!(keyDown:),
                view_key_down as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
            );
        }
        let reg = builder.register();
        Some(*CLS.get_or_init(|| reg))
    }

    fn show_dim_overlay_on_main(payload: OverlayLaunchPayload) {
        finish_overlay(None);
        autoreleasepool(|_| {
            let (Some(img_cls), Some(event_cls), Some(app_cls), Some(cursor_cls)) = (
                AnyClass::get(c"NSImage"),
                AnyClass::get(c"NSEvent"),
                AnyClass::get(c"NSApplication"),
                AnyClass::get(c"NSCursor"),
            ) else {
                let _ = payload.tx.send(None);
                return;
            };

            let (Some(win_cls), Some(view_cls)) = (capture_window_class(), capture_view_class())
            else {
                let _ = payload.tx.send(None);
                return;
            };
            let mouse_loc: NSPoint = unsafe { msg_send![event_cls, mouseLocation] };
            let ns_screens: *mut AnyObject = AnyClass::get(c"NSScreen")
                .map(|cls| unsafe { msg_send![cls, screens] })
                .unwrap_or(ptr::null_mut());
            let ns_screen_count: usize = if !ns_screens.is_null() {
                unsafe { msg_send![ns_screens, count] }
            } else {
                0
            };
            let mut entries = Vec::with_capacity(payload.screens.len());
            let mut key_win_idx = 0usize;

            for (idx, scr) in payload.screens.iter().enumerate() {
                if mouse_loc.x >= scr.cocoa_x
                    && mouse_loc.x <= scr.cocoa_x + scr.cocoa_w
                    && mouse_loc.y >= scr.cocoa_y
                    && mouse_loc.y <= scr.cocoa_y + scr.cocoa_h
                {
                    key_win_idx = idx;
                }
                let Some(path_str) = scr.tmp_path.to_str() else {
                    continue;
                };
                let ns_path = ns_string(path_str);
                if ns_path.is_null() {
                    continue;
                }
                let raw_img: *mut AnyObject = unsafe { msg_send![img_cls, alloc] };
                let img: *mut AnyObject =
                    unsafe { msg_send![raw_img, initWithContentsOfFile: ns_path] };
                if img.is_null() {
                    continue;
                }
                let mut target_screen: *mut AnyObject = ptr::null_mut();
                for s_idx in 0..ns_screen_count {
                    let candidate: *mut AnyObject =
                        unsafe { msg_send![ns_screens, objectAtIndex: s_idx] };
                    if candidate.is_null() {
                        continue;
                    }
                    let frame: NSRect = unsafe { msg_send![candidate, frame] };
                    if (frame.origin.x - scr.cocoa_x).abs() < 1.5
                        && (frame.origin.y - scr.cocoa_y).abs() < 1.5
                        && (frame.size.width - scr.cocoa_w).abs() < 1.5
                        && (frame.size.height - scr.cocoa_h).abs() < 1.5
                    {
                        target_screen = candidate;
                        break;
                    }
                }
                let content_rect = NSRect::new(
                    NSPoint::new(scr.cocoa_x, scr.cocoa_y),
                    NSSize::new(scr.cocoa_w, scr.cocoa_h),
                );
                let raw_win: *mut AnyObject = unsafe { msg_send![win_cls, alloc] };
                let win: *mut AnyObject = if !target_screen.is_null() {
                    let local_rect = NSRect::new(
                        NSPoint::new(0.0, 0.0),
                        NSSize::new(scr.cocoa_w, scr.cocoa_h),
                    );
                    unsafe {
                        msg_send![
                            raw_win,
                            initWithContentRect: local_rect,
                            styleMask: 0usize,
                            backing: 2usize,
                            defer: Bool::NO,
                            screen: target_screen
                        ]
                    }
                } else {
                    unsafe {
                        msg_send![
                            raw_win,
                            initWithContentRect: content_rect,
                            styleMask: 0usize,
                            backing: 2usize,
                            defer: Bool::NO
                        ]
                    }
                };
                if win.is_null() {
                    unsafe {
                        let _: () = msg_send![img, release];
                    }
                    continue;
                }
                let view_rect = NSRect::new(
                    NSPoint::new(0.0, 0.0),
                    NSSize::new(scr.cocoa_w, scr.cocoa_h),
                );
                let raw_view: *mut AnyObject = unsafe { msg_send![view_cls, alloc] };
                let view: *mut AnyObject = unsafe { msg_send![raw_view, initWithFrame: view_rect] };
                if view.is_null() {
                    unsafe {
                        let _: () = msg_send![win, release];
                        let _: () = msg_send![img, release];
                    }
                    continue;
                }
                unsafe {
                    let _: () = msg_send![win, setReleasedWhenClosed: Bool::NO];
                    // Force 8-bit sRGB backing store so macOS does not retain a 16-bit
                    // half-float HDR (RGhA, ~43 MB) fullscreen IOSurface drawable.
                    if let Some(cs_cls) = AnyClass::get(c"NSColorSpace") {
                        let srgb: *mut AnyObject = msg_send![cs_cls, sRGBColorSpace];
                        if !srgb.is_null() {
                            let _: () = msg_send![win, setColorSpace: srgb];
                        }
                    }
                    let _: () = msg_send![win, setHidesOnDeactivate: Bool::NO];
                    let _: () = msg_send![win, setCanHide: Bool::NO];
                    let _: () = msg_send![win, setLevel: 1000isize];
                    // CanJoinAllSpaces | Stationary | FullScreenAuxiliary
                    let _: () = msg_send![win, setCollectionBehavior: (1usize << 0) | (1usize << 4) | (1usize << 8)];
                    let _: () = msg_send![win, setOpaque: Bool::YES];
                    let _: () = msg_send![win, setHasShadow: Bool::NO];
                    let _: () = msg_send![win, setAcceptsMouseMovedEvents: Bool::YES];
                    let _: () = msg_send![win, setFrame: content_rect, display: Bool::YES];
                    let _: () = msg_send![win, setContentView: view];
                }
                entries.push(OverlayEntry {
                    screen_idx: idx,
                    view_ptr: view as usize,
                    win_ptr: win as usize,
                    image_ptr: img as usize,
                    view_w: scr.cocoa_w,
                    view_h: scr.cocoa_h,
                    img_w: scr.img_w,
                    img_h: scr.img_h,
                });
            }

            if entries.is_empty() {
                let _ = payload.tx.send(None);
                return;
            }

            let key_pos = entries
                .iter()
                .position(|e| e.screen_idx == key_win_idx)
                .unwrap_or(0);
            let key_win = entries[key_pos].win_ptr as *mut AnyObject;
            let key_view = entries[key_pos].view_ptr as *mut AnyObject;

            ACTIVE_OVERLAY.with(|slot| {
                *slot.borrow_mut() = Some(OverlaySession {
                    entries,
                    active_screen: None,
                    start_pt: NSPoint::new(0.0, 0.0),
                    cur_pt: NSPoint::new(0.0, 0.0),
                    dragging: false,
                    tx: payload.tx,
                });
            });

            ACTIVE_OVERLAY.with(|slot| {
                let borrow = slot.borrow();
                if let Some(session) = borrow.as_ref() {
                    for entry in &session.entries {
                        let win = entry.win_ptr as *mut AnyObject;
                        let view = entry.view_ptr as *mut AnyObject;
                        unsafe {
                            let _: () = msg_send![win, orderFrontRegardless];
                            let _: () = msg_send![view, setNeedsDisplay: Bool::YES];
                            let _: () = msg_send![win, displayIfNeeded];
                            let _: () = msg_send![win, invalidateCursorRectsForView: view];
                        }
                    }
                }
            });

            unsafe {
                let app: *mut AnyObject = msg_send![app_cls, sharedApplication];
                if !app.is_null() {
                    let _: () = msg_send![app, activateIgnoringOtherApps: Bool::YES];
                }
                let _: () = msg_send![key_win, makeKeyAndOrderFront: ptr::null_mut::<AnyObject>()];
                let _: Bool = msg_send![key_win, makeFirstResponder: key_view];
                let cursor: *mut AnyObject = msg_send![cursor_cls, crosshairCursor];
                if !cursor.is_null() {
                    let _: () = msg_send![cursor, set];
                }
            }
        });
    }

    fn capture_via_screencapture_cli(
        dest_dir: &Path,
    ) -> Result<Option<ClipboardImageInfo>, String> {
        fs::create_dir_all(dest_dir)
            .map_err(|e| format!("failed to create screenshot directory: {e}"))?;
        let out_path = dest_dir.join(format!("cap_{}.png", now_millis()));
        let status = Command::new("/usr/sbin/screencapture")
            .args(["-i", "-x"])
            .arg(&out_path)
            .status()
            .map_err(|e| format!("failed to run screencapture: {e}"))?;
        if !status.success() || !out_path.is_file() {
            let _ = fs::remove_file(&out_path);
            return Ok(None);
        }
        let meta =
            fs::metadata(&out_path).map_err(|e| format!("failed to stat screenshot: {e}"))?;
        if meta.len() == 0 {
            let _ = fs::remove_file(&out_path);
            return Ok(None);
        }
        let (width, height) = image::image_dimensions(&out_path)
            .map_err(|e| format!("failed to read screenshot dimensions: {e}"))?;
        Ok(Some(ClipboardImageInfo {
            path: out_path.to_string_lossy().into_owned(),
            width,
            height,
            bytes: meta.len(),
        }))
    }

    fn capture_with_dim_overlay(dest_dir: &Path) -> Result<Option<ClipboardImageInfo>, String> {
        fs::create_dir_all(dest_dir)
            .map_err(|e| format!("failed to create screenshot directory: {e}"))?;
        let stamp = now_millis();
        let dest_owned = dest_dir.to_path_buf();

        let screens_opt = run_on_main(move || {
            autoreleasepool(|_| {
                let screen_cls = AnyClass::get(c"NSScreen")?;
                let screens: *mut AnyObject = unsafe { msg_send![screen_cls, screens] };
                if screens.is_null() {
                    return None;
                }
                let count: usize = unsafe { msg_send![screens, count] };
                if count == 0 {
                    return None;
                }
                let mut raw = Vec::with_capacity(count);
                for i in 0..count {
                    let s: *mut AnyObject = unsafe { msg_send![screens, objectAtIndex: i] };
                    if s.is_null() {
                        continue;
                    }
                    let frame: NSRect = unsafe { msg_send![s, frame] };
                    raw.push(frame);
                }
                let primary_h = raw.first()?.size.height;
                let mut out = Vec::with_capacity(raw.len());
                for (i, frame) in raw.into_iter().enumerate() {
                    let (cg_x, cg_y, cg_w, cg_h) = super::macos_cocoa_to_cg_rect(
                        primary_h,
                        frame.origin.x,
                        frame.origin.y,
                        frame.size.width,
                        frame.size.height,
                    );
                    if cg_w <= 0 || cg_h <= 0 {
                        continue;
                    }
                    out.push(ScreenInfo {
                        cocoa_x: frame.origin.x,
                        cocoa_y: frame.origin.y,
                        cocoa_w: frame.size.width,
                        cocoa_h: frame.size.height,
                        cg_x,
                        cg_y,
                        cg_w,
                        cg_h,
                        tmp_path: dest_owned.join(super::macos_temp_capture_filename(stamp, i)),
                        img_w: 0,
                        img_h: 0,
                    });
                }
                (!out.is_empty()).then_some(out)
            })
        })
        .flatten();

        let Some(mut screens) = screens_opt else {
            return Err("no active displays found".into());
        };

        let (ok_count, first_err) = std::thread::scope(|scope| {
            let handles: Vec<_> = screens
                .iter()
                .map(|scr| {
                    let rect_arg =
                        super::macos_screencapture_rect_arg(scr.cg_x, scr.cg_y, scr.cg_w, scr.cg_h);
                    let path = scr.tmp_path.clone();
                    scope.spawn(move || -> Result<(u32, u32), String> {
                        let out = Command::new("/usr/sbin/screencapture")
                            .args(["-x", "-t", "png", &rect_arg])
                            .arg(&path)
                            .output()
                            .map_err(|e| format!("failed to spawn screencapture: {e}"))?;
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                        if !out.status.success() {
                            return Err(if stderr.is_empty() {
                                format!("screencapture exited with {}", out.status)
                            } else {
                                stderr
                            });
                        }
                        let meta = fs::metadata(&path).map_err(|_| {
                            if stderr.is_empty() {
                                "screencapture did not create output file".to_owned()
                            } else {
                                stderr
                            }
                        })?;
                        if meta.len() == 0 {
                            return Err("screencapture wrote an empty file".to_owned());
                        }
                        image::image_dimensions(&path)
                            .map_err(|e| format!("failed to read snapshot dimensions: {e}"))
                    })
                })
                .collect();
            let mut ok_count = 0usize;
            let mut first_err: Option<String> = None;
            for (scr, h) in screens.iter_mut().zip(handles) {
                match h.join() {
                    Ok(Ok((w, hh))) => {
                        scr.img_w = w;
                        scr.img_h = hh;
                        ok_count += 1;
                    }
                    Ok(Err(e)) => {
                        mioclip_core::diag_log::warn(
                            "ocr",
                            &format!(
                                "display capture failed for {}x{}+{}+{}: {e}",
                                scr.cg_w, scr.cg_h, scr.cg_x, scr.cg_y
                            ),
                        );
                        tracing::warn!(
                            diag_logged = true,
                            x = scr.cg_x,
                            y = scr.cg_y,
                            w = scr.cg_w,
                            h = scr.cg_h,
                            error = %e,
                            "display capture failed; skipping screen"
                        );
                        let _ = fs::remove_file(&scr.tmp_path);
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                    Err(_) => {
                        let _ = fs::remove_file(&scr.tmp_path);
                        if first_err.is_none() {
                            first_err = Some("screencapture worker thread panicked".to_owned());
                        }
                    }
                }
            }
            (ok_count, first_err)
        });

        let cleanup_temps = |items: &[ScreenInfo]| {
            for s in items {
                let _ = fs::remove_file(&s.tmp_path);
            }
        };

        if ok_count == 0 {
            cleanup_temps(&screens);
            let err = first_err.unwrap_or_else(|| "no displays could be captured".to_owned());
            return Err(format!("failed to capture display snapshots: {err}"));
        }
        screens.retain(|s| s.img_w > 0 && s.img_h > 0);

        let (tx, rx) = mpsc::channel();
        let launch_screens = screens.clone();
        dispatch_main(move || {
            show_dim_overlay_on_main(OverlayLaunchPayload {
                screens: launch_screens,
                tx,
            });
        });

        let sel_opt = rx.recv().unwrap_or(None);
        let result = match sel_opt {
            None => Ok(None),
            Some(sel) => {
                let scr = &screens[sel.screen_idx];
                let crop_res = (|| -> Result<ClipboardImageInfo, String> {
                    let file = fs::File::open(&scr.tmp_path)
                        .map_err(|e| format!("failed to open display capture: {e}"))?;
                    let img = image::ImageReader::with_format(
                        std::io::BufReader::new(file),
                        image::ImageFormat::Png,
                    )
                    .decode()
                    .map_err(|e| format!("failed to decode display capture: {e}"))?;
                    let iw = img.width();
                    let ih = img.height();
                    let sx = iw as f64 / sel.view_w.max(1.0);
                    let sy = ih as f64 / sel.view_h.max(1.0);
                    let px = (sel.x * sx).round().clamp(0.0, iw.saturating_sub(1) as f64) as u32;
                    let py = (sel.y * sy).round().clamp(0.0, ih.saturating_sub(1) as f64) as u32;
                    let pw = ((sel.w * sx).round() as u32).max(1).min(iw - px);
                    let ph = ((sel.h * sy).round() as u32).max(1).min(ih - py);
                    let cropped = img.crop_imm(px, py, pw, ph);
                    let out_path = dest_dir.join(format!("cap_{}.png", now_millis()));
                    cropped
                        .save_with_format(&out_path, image::ImageFormat::Png)
                        .map_err(|e| format!("failed to save cropped screenshot: {e}"))?;
                    let bytes = fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
                    Ok(ClipboardImageInfo {
                        path: out_path.to_string_lossy().into_owned(),
                        width: pw,
                        height: ph,
                        bytes,
                    })
                })();
                crop_res.map(Some)
            }
        };
        cleanup_temps(&screens);
        mioclip_core::win::trim_working_set();
        result
    }

    pub(super) fn capture_screen_region(
        dest_dir: &Path,
    ) -> Result<Option<ClipboardImageInfo>, String> {
        if !mioclip_core::win::screen_capture_trusted() {
            let granted = mioclip_core::win::reset_and_request_screen_capture_permission();
            if !granted {
                return Err(
                    "需要屏幕录制权限：请在「系统设置 → 隐私与安全性 → 录屏与系统录音」中开启 MioClip（若列表未自动出现可点「+」手动添加），开启后重启应用再试。"
                        .into(),
                );
            }
        }
        // Give any just-closed Tools Bar or result window time to fade out before capture.
        std::thread::sleep(std::time::Duration::from_millis(80));
        match capture_with_dim_overlay(dest_dir) {
            Ok(res) => Ok(res),
            Err(err) => {
                mioclip_core::diag_log::warn(
                    "ocr",
                    &format!("dim-overlay capture failed, falling back to screencapture -i: {err}"),
                );
                tracing::warn!(diag_logged = true, error = %err, "dim-overlay capture failed, falling back to screencapture -i");
                capture_via_screencapture_cli(dest_dir)
            }
        }
    }

    pub(super) const INTERNAL_OCR_WORKER_FLAG: &str = "--mioclip-internal-ocr";

    pub(super) fn recognize_ocr(
        image_path: &Path,
        language: Option<&str>,
    ) -> Result<OcrResult, String> {
        let meta = fs::metadata(image_path).map_err(|e| format!("failed to stat image: {e}"))?;
        if !meta.is_file() {
            return Err("OCR target is not a regular file".into());
        }
        if meta.len() == 0 || meta.len() > MAX_OCR_IMAGE_BYTES {
            return Err(format!(
                "OCR image size out of range (max {MAX_OCR_IMAGE_BYTES} bytes)"
            ));
        }
        let path_str = image_path
            .to_str()
            .ok_or_else(|| "invalid UTF-8 image path".to_owned())?;

        #[cfg(not(test))]
        {
            // Run Apple Vision OCR in a short-lived headless subprocess so the OS
            // immediately reclaims ~25-30 MB of Espresso/CoreML buffers on exit instead
            // of keeping them resident in the background menu-bar process forever.
            let spawn_res = std::env::current_exe().and_then(|exe| {
                let mut cmd = Command::new(exe);
                cmd.arg(INTERNAL_OCR_WORKER_FLAG).arg(path_str);
                if let Some(lang) = language.map(str::trim).filter(|s| !s.is_empty()) {
                    cmd.arg(lang);
                }
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .output()
            });
            match spawn_res {
                Ok(out) if out.status.success() => {
                    return serde_json::from_slice::<OcrResult>(&out.stdout)
                        .map_err(|e| format!("failed to decode OCR worker output: {e}"));
                }
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                    return Err(if stderr.is_empty() {
                        format!("OCR worker exited with {}", out.status)
                    } else {
                        stderr
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "failed to spawn headless OCR worker, falling back to in-process Vision OCR"
                    );
                }
            }
        }
        #[cfg(test)]
        let _ = (Stdio::null, path_str);

        recognize_ocr_in_process(image_path, language)
    }

    pub(super) fn recognize_ocr_in_process(
        image_path: &Path,
        language: Option<&str>,
    ) -> Result<OcrResult, String> {
        let meta = fs::metadata(image_path).map_err(|e| format!("failed to stat image: {e}"))?;
        if !meta.is_file() {
            return Err("OCR target is not a regular file".into());
        }
        if meta.len() == 0 || meta.len() > MAX_OCR_IMAGE_BYTES {
            return Err(format!(
                "OCR image size out of range (max {MAX_OCR_IMAGE_BYTES} bytes)"
            ));
        }
        let path_str = image_path
            .to_str()
            .ok_or_else(|| "invalid UTF-8 image path".to_owned())?;

        autoreleasepool(|_| {
            let url_cls = AnyClass::get(c"NSURL").ok_or("NSURL unavailable")?;
            let dict_cls = AnyClass::get(c"NSDictionary").ok_or("NSDictionary unavailable")?;
            let arr_cls = AnyClass::get(c"NSArray").ok_or("NSArray unavailable")?;
            let handler_cls = AnyClass::get(c"VNImageRequestHandler")
                .ok_or("Vision framework VNImageRequestHandler unavailable")?;
            let req_cls = AnyClass::get(c"VNRecognizeTextRequest")
                .ok_or("Vision framework VNRecognizeTextRequest unavailable")?;

            let ns_path = ns_string(path_str);
            if ns_path.is_null() {
                return Err("failed to create NSString path".into());
            }
            let url: *mut AnyObject = unsafe { msg_send![url_cls, fileURLWithPath: ns_path] };
            let empty_dict: *mut AnyObject = unsafe { msg_send![dict_cls, dictionary] };
            if url.is_null() || empty_dict.is_null() {
                return Err("failed to initialize Vision inputs".into());
            }

            let raw_req: *mut AnyObject = unsafe { msg_send![req_cls, alloc] };
            let req: *mut AnyObject = unsafe { msg_send![raw_req, init] };
            if req.is_null() {
                return Err("failed to allocate VNRecognizeTextRequest".into());
            }

            // 0 = VNRequestTextRecognitionLevelAccurate
            unsafe {
                let _: () = msg_send![req, setRecognitionLevel: 0isize];
                let _: () = msg_send![req, setUsesLanguageCorrection: Bool::YES];
            }

            let active_lang = if let Some(lang_tag) = language.filter(|s| !s.trim().is_empty()) {
                let ns_lang = ns_string(lang_tag);
                if !ns_lang.is_null() {
                    let lang_arr: *mut AnyObject =
                        unsafe { msg_send![arr_cls, arrayWithObject: ns_lang] };
                    if !lang_arr.is_null() {
                        unsafe {
                            let _: () = msg_send![req, setRecognitionLanguages: lang_arr];
                        }
                    }
                }
                lang_tag.to_owned()
            } else {
                let sel = Sel::register(c"setAutomaticallyDetectsLanguage:");
                let responds: Bool = unsafe { msg_send![req, respondsToSelector: sel] };
                if responds.as_bool() {
                    unsafe {
                        let _: () = msg_send![req, setAutomaticallyDetectsLanguage: Bool::YES];
                    }
                }
                "auto".to_owned()
            };

            let reqs: *mut AnyObject = unsafe { msg_send![arr_cls, arrayWithObject: req] };
            let raw_handler: *mut AnyObject = unsafe { msg_send![handler_cls, alloc] };
            let handler: *mut AnyObject =
                unsafe { msg_send![raw_handler, initWithURL: url, options: empty_dict] };
            if handler.is_null() {
                unsafe {
                    let _: () = msg_send![req, release];
                }
                return Err("failed to initialize VNImageRequestHandler".into());
            }

            let mut err: *mut AnyObject = ptr::null_mut();
            let ok: Bool = unsafe { msg_send![handler, performRequests: reqs, error: &mut err] };
            if !ok.as_bool() {
                let msg = if !err.is_null() {
                    let desc: *mut AnyObject = unsafe { msg_send![err, localizedDescription] };
                    ns_to_string(desc).unwrap_or_else(|| "Vision OCR failed".into())
                } else {
                    "Vision OCR failed".into()
                };
                unsafe {
                    let _: () = msg_send![handler, release];
                    let _: () = msg_send![req, release];
                }
                return Err(msg);
            }

            let results: *mut AnyObject = unsafe { msg_send![req, results] };
            let mut lines = Vec::new();
            if !results.is_null() {
                let count: usize = unsafe { msg_send![results, count] };
                for i in 0..count {
                    let obs: *mut AnyObject = unsafe { msg_send![results, objectAtIndex: i] };
                    if obs.is_null() {
                        continue;
                    }
                    let cands: *mut AnyObject = unsafe { msg_send![obs, topCandidates: 1usize] };
                    if cands.is_null() {
                        continue;
                    }
                    let first: *mut AnyObject = unsafe { msg_send![cands, firstObject] };
                    if first.is_null() {
                        continue;
                    }
                    let ns_txt: *mut AnyObject = unsafe { msg_send![first, string] };
                    if let Some(s) = ns_to_string(ns_txt)
                        && !s.is_empty()
                    {
                        lines.push(OcrLine { text: s });
                    }
                }
            }

            unsafe {
                let _: () = msg_send![handler, release];
                let _: () = msg_send![req, release];
            }

            let text = lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            Ok(OcrResult {
                text,
                lines,
                language: active_lang,
            })
        })
    }
}

#[cfg(any(target_os = "linux", test))]
fn map_tesseract_lang(hint: Option<&str>, available_langs: &[String]) -> String {
    let raw = hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let requested: Vec<&str> = match raw.as_deref() {
        None | Some("auto") => {
            if available_langs.iter().any(|l| l == "chi_sim") {
                vec!["chi_sim", "eng"]
            } else {
                vec!["eng"]
            }
        }
        Some(tag)
            if tag.starts_with("zh-tw") || tag.starts_with("zh-hk") || tag.contains("hant") =>
        {
            vec!["chi_tra", "eng"]
        }
        Some(tag) if tag.starts_with("zh") || tag.contains("hans") => vec!["chi_sim", "eng"],
        Some(tag) if tag.starts_with("ja") => vec!["jpn", "eng"],
        Some(tag) if tag.starts_with("ko") => vec!["kor", "eng"],
        Some(tag) if tag.starts_with("de") => vec!["deu", "eng"],
        Some(tag) if tag.starts_with("fr") => vec!["fra", "eng"],
        Some(tag) if tag.starts_with("es") => vec!["spa", "eng"],
        Some(tag) if tag.starts_with("en") => vec!["eng"],
        Some(other) => return other.to_owned(),
    };
    if available_langs.is_empty() {
        return requested.join("+");
    }
    let matched: Vec<&str> = requested
        .into_iter()
        .filter(|code| available_langs.iter().any(|avail| avail == code))
        .collect();
    if !matched.is_empty() {
        return matched.join("+");
    }
    if available_langs.iter().any(|avail| avail == "eng") {
        "eng".to_owned()
    } else {
        available_langs[0].clone()
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;
    use std::process::Command;

    use mioclip_exec::{ClipboardImageInfo, OcrLine, OcrResult};

    fn find_in_path(bin: &str) -> bool {
        let Some(path_var) = std::env::var_os("PATH") else {
            return false;
        };
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if let Ok(meta) = fs::metadata(&candidate)
                && meta.is_file()
                && (meta.permissions().mode() & 0o111 != 0)
            {
                return true;
            }
        }
        false
    }

    fn finish_png_file(path: &Path) -> Result<Option<ClipboardImageInfo>, String> {
        let Ok(meta) = fs::metadata(path) else {
            return Ok(None);
        };
        if !meta.is_file() || meta.len() == 0 {
            let _ = fs::remove_file(path);
            return Ok(None);
        }
        let (width, height) = image::image_dimensions(path).unwrap_or((0, 0));
        if width == 0 || height == 0 {
            let _ = fs::remove_file(path);
            return Ok(None);
        }
        Ok(Some(ClipboardImageInfo {
            path: path.to_string_lossy().into_owned(),
            width,
            height,
            bytes: meta.len(),
        }))
    }

    fn run_grim_slurp(out_path: &Path) -> Result<Option<ClipboardImageInfo>, String> {
        let sel = Command::new("slurp")
            .output()
            .map_err(|e| format!("failed to start slurp: {e}"))?;
        if !sel.status.success() {
            return Ok(None);
        }
        let region = String::from_utf8_lossy(&sel.stdout).trim().to_owned();
        if region.is_empty() {
            return Ok(None);
        }
        let out = Command::new("grim")
            .args(["-g", &region])
            .arg(out_path)
            .output()
            .map_err(|e| format!("failed to start grim: {e}"))?;
        if !out.status.success() {
            let _ = fs::remove_file(out_path);
            return Ok(None);
        }
        finish_png_file(out_path)
    }

    fn run_flameshot_raw(out_path: &Path) -> Result<Option<ClipboardImageInfo>, String> {
        let out = Command::new("flameshot")
            .args(["gui", "--raw"])
            .output()
            .map_err(|e| format!("failed to start flameshot: {e}"))?;
        if !out.status.success() || out.stdout.len() < 8 || &out.stdout[..8] != b"\x89PNG\r\n\x1a\n"
        {
            return Ok(None);
        }
        fs::write(out_path, &out.stdout).map_err(|e| format!("failed to save screenshot: {e}"))?;
        finish_png_file(out_path)
    }

    fn run_region_cmd(
        program: &str,
        args: &[&str],
        out_path: &Path,
    ) -> Result<Option<ClipboardImageInfo>, String> {
        let status = Command::new(program)
            .args(args)
            .arg(out_path)
            .status()
            .map_err(|e| format!("failed to start {program}: {e}"))?;
        if !status.success() {
            let _ = fs::remove_file(out_path);
            return Ok(None);
        }
        finish_png_file(out_path)
    }

    pub(super) fn capture_screen_region(
        dest_dir: &Path,
    ) -> Result<Option<ClipboardImageInfo>, String> {
        fs::create_dir_all(dest_dir).map_err(|e| format!("failed to create capture dir: {e}"))?;
        let out_path = dest_dir.join(format!("screen_{}.png", super::now_millis()));
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();

        if is_wayland {
            if find_in_path("grim") && find_in_path("slurp") {
                return run_grim_slurp(&out_path);
            }
            if find_in_path("spectacle") {
                return run_region_cmd("spectacle", &["-r", "-b", "-n", "-o"], &out_path);
            }
            if find_in_path("gnome-screenshot") {
                return run_region_cmd("gnome-screenshot", &["-a", "-f"], &out_path);
            }
            if find_in_path("xfce4-screenshooter") {
                return run_region_cmd("xfce4-screenshooter", &["-r", "-s"], &out_path);
            }
            if find_in_path("flameshot") {
                return run_flameshot_raw(&out_path);
            }
        } else {
            if find_in_path("maim") {
                return run_region_cmd("maim", &["-s"], &out_path);
            }
            if find_in_path("scrot") {
                return run_region_cmd("scrot", &["-s"], &out_path);
            }
            if find_in_path("spectacle") {
                return run_region_cmd("spectacle", &["-r", "-b", "-n", "-o"], &out_path);
            }
            if find_in_path("gnome-screenshot") {
                return run_region_cmd("gnome-screenshot", &["-a", "-f"], &out_path);
            }
            if find_in_path("xfce4-screenshooter") {
                return run_region_cmd("xfce4-screenshooter", &["-r", "-s"], &out_path);
            }
            if find_in_path("flameshot") {
                return run_flameshot_raw(&out_path);
            }
            if find_in_path("import") {
                return run_region_cmd("import", &[], &out_path);
            }
        }

        Err(
            "No supported Linux region screenshot tool found. Install grim + slurp (Wayland), maim or scrot (X11), spectacle, gnome-screenshot, or flameshot."
                .into(),
        )
    }

    fn installed_tesseract_langs() -> Vec<String> {
        let Ok(out) = Command::new("tesseract").arg("--list-langs").output() else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .collect()
    }

    pub(super) fn recognize_ocr(
        image_path: &Path,
        language: Option<&str>,
    ) -> Result<OcrResult, String> {
        let meta =
            fs::metadata(image_path).map_err(|e| format!("cannot read OCR image file: {e}"))?;
        if meta.len() > super::MAX_OCR_IMAGE_BYTES {
            return Err("image is too large for OCR (max 16 MiB)".into());
        }
        if !find_in_path("tesseract") {
            return Err(
                "Tesseract OCR is not installed (install tesseract-ocr / tesseract-ocr-chi-sim to enable offline OCR on Linux)"
                    .into(),
            );
        }
        let installed = installed_tesseract_langs();
        let lang = super::map_tesseract_lang(language, &installed);
        let out = Command::new("tesseract")
            .arg(image_path)
            .arg("stdout")
            .args(["-l", &lang, "--psm", "6"])
            .output()
            .map_err(|e| format!("failed to run tesseract: {e}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            return Err(if stderr.is_empty() {
                format!("tesseract exited with {}", out.status)
            } else {
                format!("tesseract failed: {stderr}")
            });
        }
        let raw_text = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<OcrLine> = raw_text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| OcrLine { text: l.to_owned() })
            .collect();
        let text = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Ok(OcrResult {
            text,
            lines,
            language: lang,
        })
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod platform {
    use std::path::Path;

    use mioclip_exec::{ClipboardImageInfo, OcrResult};

    pub(super) fn capture_screen_region(
        _dest_dir: &Path,
    ) -> Result<Option<ClipboardImageInfo>, String> {
        Err("Region screen capture is currently supported on Windows and macOS".into())
    }

    pub(super) fn recognize_ocr(
        _image_path: &Path,
        _language: Option<&str>,
    ) -> Result<OcrResult, String> {
        let _ = super::MAX_OCR_IMAGE_BYTES;
        Err("System offline OCR is currently supported on Windows and macOS".into())
    }
}

pub(crate) fn capture_screen_region(dest_dir: &Path) -> Result<Option<ClipboardImageInfo>, String> {
    let _guard = acquire_capture_guard().inspect_err(|e| {
        tracing::warn!(error = %e, "screen region capture failed");
    })?;
    platform::capture_screen_region(dest_dir).inspect_err(|e| {
        tracing::warn!(error = %e, "screen region capture failed");
    })
}

pub(crate) fn recognize_ocr(
    image_path: &Path,
    language: Option<&str>,
) -> Result<OcrResult, String> {
    platform::recognize_ocr(image_path, language).inspect_err(|e| {
        tracing::warn!(
            path = %image_path.display(),
            language = ?language,
            error = %e,
            "OCR recognition failed"
        );
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn try_run_internal_ocr_worker() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    let flag = args.next()?;
    if flag != platform::INTERNAL_OCR_WORKER_FLAG {
        return None;
    }
    let Some(path_os) = args.next() else {
        eprintln!(
            "missing image path for {}",
            platform::INTERNAL_OCR_WORKER_FLAG
        );
        return Some(2);
    };
    let path = std::path::PathBuf::from(path_os);
    let lang = args
        .next()
        .and_then(|s| s.into_string().ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    match platform::recognize_ocr_in_process(&path, lang.as_deref()) {
        Ok(res) => {
            if let Err(err) = serde_json::to_writer(std::io::stdout().lock(), &res) {
                eprintln!("failed to write OCR worker JSON: {err}");
                Some(1)
            } else {
                Some(0)
            }
        }
        Err(msg) => {
            eprintln!("{msg}");
            Some(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_cjk_ocr_spaces_strips_cjk_gaps_and_keeps_latin_spaces() {
        assert_eq!(clean_cjk_ocr_spaces("今 天 下 午"), "今天下午");
        assert_eq!(
            clean_cjk_ocr_spaces("使 用 MioClip v0.7.0 进 行 识 别"),
            "使用 MioClip v0.7.0 进行识别"
        );
        assert_eq!(clean_cjk_ocr_spaces("第 一 行\n第 二 行"), "第一行\n第二行");
        assert_eq!(clean_cjk_ocr_spaces("Hello World"), "Hello World");
        assert_eq!(clean_cjk_ocr_spaces("你 好 ， 世 界 ！"), "你好，世界！");
    }

    #[test]
    fn preprocess_dark_small_image_inverts_and_upscales() {
        use image::{ImageEncoder as _, Rgb, RgbImage};
        let mut img = RgbImage::from_pixel(40, 20, Rgb([16, 16, 16]));
        img.put_pixel(10, 10, Rgb([240, 240, 240]));
        let mut raw = Vec::new();
        image::codecs::png::PngEncoder::new(&mut raw)
            .write_image(img.as_raw(), 40, 20, image::ExtendedColorType::Rgb8)
            .unwrap();

        let processed = preprocess_image_for_winrt_ocr(&raw).unwrap();
        let out = image::load_from_memory(&processed).unwrap().to_rgb8();
        assert_eq!(out.dimensions(), (80, 40));
        // Dark background [16,16,16] should be inverted to bright light background.
        let bg = out.get_pixel(0, 0);
        assert!(bg[0] > 200 && bg[1] > 200 && bg[2] > 200);
    }

    #[test]
    fn macos_temp_capture_filename_avoids_leading_dot() {
        let name = macos_temp_capture_filename(123456, 0);
        assert!(!name.starts_with('.'));
        assert!(name.ends_with(".png"));
    }

    #[test]
    fn macos_cocoa_to_cg_rect_handles_left_top_bottom_and_right_secondary_displays() {
        let primary_h = 1080.0;
        assert_eq!(
            macos_cocoa_to_cg_rect(primary_h, 0.0, 0.0, 1920.0, 1080.0),
            (0, 0, 1920, 1080)
        );
        // Secondary monitor to the left of primary (negative x).
        assert_eq!(
            macos_cocoa_to_cg_rect(primary_h, -1920.0, 0.0, 1920.0, 1080.0),
            (-1920, 0, 1920, 1080)
        );
        // Secondary monitor above primary (negative CG y).
        assert_eq!(
            macos_cocoa_to_cg_rect(primary_h, 0.0, 1080.0, 2560.0, 1440.0),
            (0, -1440, 2560, 1440)
        );
        // Secondary monitor below primary (positive CG y).
        assert_eq!(
            macos_cocoa_to_cg_rect(primary_h, 0.0, -720.0, 1280.0, 720.0),
            (0, 1080, 1280, 720)
        );
        // Secondary monitor to the right of primary.
        assert_eq!(
            macos_cocoa_to_cg_rect(primary_h, 1920.0, 0.0, 2560.0, 1440.0),
            (1920, -360, 2560, 1440)
        );
    }

    #[test]
    fn macos_screencapture_rect_arg_attaches_negative_coordinates_to_flag() {
        assert_eq!(
            macos_screencapture_rect_arg(-1920, -180, 1920, 1080),
            "-R-1920,-180,1920,1080"
        );
    }

    #[test]
    fn copy_bgra_rect_copies_only_target_region_and_clamps_bounds() {
        let w = 4_i32;
        let h = 3_i32;
        let mut dst = vec![10_u8; (w * h * 4) as usize];
        let src: Vec<u8> = (0..(w * h * 4) as usize).map(|i| (i + 100) as u8).collect();

        // Copy rect [1..3, 1..2] and also test out-of-bounds clamping via [-2..3, 1..2] vs [1..6, 1..5].
        copy_bgra_rect(&mut dst, &src, w, h, (1, 1, 3, 2));
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                if (1..3).contains(&x) && y == 1 {
                    assert_eq!(&dst[off..off + 4], &src[off..off + 4]);
                } else {
                    assert_eq!(&dst[off..off + 4], &[10, 10, 10, 10]);
                }
            }
        }

        // Clamping beyond bounds must not panic and must copy the overlapping intersection.
        copy_bgra_rect(&mut dst, &src, w, h, (-5, 2, 2, 9));
        for x in 0..2 {
            let off = ((2 * w + x) * 4) as usize;
            assert_eq!(&dst[off..off + 4], &src[off..off + 4]);
        }
        for x in 2..w {
            let off = ((2 * w + x) * 4) as usize;
            assert_eq!(&dst[off..off + 4], &[10, 10, 10, 10]);
        }
    }

    #[test]
    fn maps_linux_tesseract_languages_with_installed_fallback() {
        let with_zh = vec!["chi_sim".to_owned(), "eng".to_owned(), "osd".to_owned()];
        assert_eq!(map_tesseract_lang(None, &with_zh), "chi_sim+eng");
        assert_eq!(map_tesseract_lang(Some("auto"), &with_zh), "chi_sim+eng");
        assert_eq!(map_tesseract_lang(Some("zh-CN"), &with_zh), "chi_sim+eng");
        assert_eq!(map_tesseract_lang(Some("en"), &with_zh), "eng");
        assert_eq!(map_tesseract_lang(Some("ja"), &with_zh), "eng");

        let eng_only = vec!["eng".to_owned()];
        assert_eq!(map_tesseract_lang(None, &eng_only), "eng");
        assert_eq!(map_tesseract_lang(Some("zh-TW"), &eng_only), "eng");

        assert_eq!(map_tesseract_lang(Some("zh-TW"), &[]), "chi_tra+eng");
        assert_eq!(map_tesseract_lang(Some("deu"), &with_zh), "eng");
        assert_eq!(map_tesseract_lang(Some("rus"), &with_zh), "rus");
    }
}
