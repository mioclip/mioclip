//! macOS `NSPasteboard` clipboard access, transient-tagged backup/restore, and `Cmd+C` fallback.

use std::path::Path;
use std::ptr;
use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2::msg_send;
use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyClass, AnyObject, Bool};

use crate::macos::ffi::{
    CGEventCreateKeyboardEvent, CGEventPost, CGEventSetFlags, CGEventSetIntegerValueField,
    CGEventSourceCreate, CfGuard, K_CG_EVENT_FLAG_MASK_COMMAND, K_CG_EVENT_FLAG_MASK_CONTROL,
    K_CG_EVENT_FLAG_MASK_SHIFT, K_CG_EVENT_SOURCE_STATE_PRIVATE, K_CG_EVENT_SOURCE_USER_DATA,
    K_CG_HID_EVENT_TAP, MIOCLIP_SYNTHETIC_EVENT_TAG, ns_string, ns_to_string,
};
use crate::manifest::CopyShortcut;

const UTI_TEXT: &str = "public.utf8-plain-text";
const UTI_HTML: &str = "public.html";
const UTI_PNG: &str = "public.png";
const UTI_TRANSIENT: &str = "org.nspasteboard.TransientType";
const K_VK_ANSI_C: u16 = 0x08;

fn general_pasteboard() -> *mut AnyObject {
    let Some(cls) = AnyClass::get(c"NSPasteboard") else {
        return ptr::null_mut();
    };
    unsafe { msg_send![cls, generalPasteboard] }
}

pub fn change_count() -> u32 {
    autoreleasepool(|_| {
        let pb = general_pasteboard();
        if pb.is_null() {
            return 0;
        }
        let count: isize = unsafe { msg_send![pb, changeCount] };
        count as u32
    })
}

pub fn read_text() -> Option<String> {
    autoreleasepool(|_| {
        let pb = general_pasteboard();
        if pb.is_null() {
            return None;
        }
        let uti = ns_string(UTI_TEXT);
        if uti.is_null() {
            return None;
        }
        let obj: *mut AnyObject = unsafe { msg_send![pb, stringForType: uti] };
        ns_to_string(obj)
    })
}

pub fn read_html() -> Option<String> {
    autoreleasepool(|_| {
        let pb = general_pasteboard();
        if pb.is_null() {
            return None;
        }
        let uti = ns_string(UTI_HTML);
        if uti.is_null() {
            return None;
        }
        let obj: *mut AnyObject = unsafe { msg_send![pb, stringForType: uti] };
        ns_to_string(obj).filter(|s| !s.trim().is_empty())
    })
}

pub fn write_text(text: &str) -> bool {
    autoreleasepool(|_| {
        let pb = general_pasteboard();
        if pb.is_null() {
            return false;
        }
        let uti = ns_string(UTI_TEXT);
        let val = ns_string(text);
        if uti.is_null() || val.is_null() {
            return false;
        }
        unsafe {
            let _: isize = msg_send![pb, clearContents];
            let ok: Bool = msg_send![pb, setString: val, forType: uti];
            ok.as_bool()
        }
    })
}

/// Writes plain text tagged with `org.nspasteboard.TransientType` and scoped to the
/// current Mac so clipboard managers and Universal Clipboard ignore temporary pastes.
pub fn write_transient_text(text: &str) -> bool {
    autoreleasepool(|_| {
        let pb = general_pasteboard();
        let Some(item_cls) = AnyClass::get(c"NSPasteboardItem") else {
            return false;
        };
        let Some(arr_cls) = AnyClass::get(c"NSMutableArray") else {
            return false;
        };
        let Some(data_cls) = AnyClass::get(c"NSData") else {
            return false;
        };
        if pb.is_null() {
            return false;
        }
        let uti = ns_string(UTI_TEXT);
        let val = ns_string(text);
        let transient_uti = ns_string(UTI_TRANSIENT);
        let empty_data: *mut AnyObject = unsafe { msg_send![data_cls, data] };
        if uti.is_null() || val.is_null() || transient_uti.is_null() || empty_data.is_null() {
            return false;
        }
        let raw_item: *mut AnyObject = unsafe { msg_send![item_cls, alloc] };
        if raw_item.is_null() {
            return false;
        }
        let item: *mut AnyObject = unsafe { msg_send![raw_item, init] };
        if item.is_null() {
            return false;
        }
        let list: *mut AnyObject = unsafe { msg_send![arr_cls, array] };
        if list.is_null() {
            unsafe {
                let _: () = msg_send![item, release];
            }
            return false;
        }
        unsafe {
            let _: Bool = msg_send![item, setString: val, forType: uti];
            let _: Bool = msg_send![item, setData: empty_data, forType: transient_uti];
            let _: () = msg_send![list, addObject: item];
            let _: () = msg_send![item, release];
            // NS_PASTEBOARD_CONTENTS_CURRENT_HOST_ONLY = 1
            let _: isize = msg_send![pb, prepareForNewContentsWithOptions: 1usize];
            let ok: Bool = msg_send![pb, writeObjects: list];
            ok.as_bool()
        }
    })
}

/// Writes an image to `NSPasteboard` as `public.png`.
pub fn write_image(_rgba: &[u8], _width: u32, _height: u32, png_bytes: Option<&[u8]>) -> bool {
    let Some(png) = png_bytes.filter(|b| !b.is_empty()) else {
        return false;
    };
    autoreleasepool(|_| {
        let pb = general_pasteboard();
        let Some(data_cls) = AnyClass::get(c"NSData") else {
            return false;
        };
        if pb.is_null() {
            return false;
        }
        let uti = ns_string(UTI_PNG);
        if uti.is_null() {
            return false;
        }
        let data: *mut AnyObject = unsafe {
            msg_send![data_cls, dataWithBytes: png.as_ptr().cast::<std::ffi::c_void>(), length: png.len()]
        };
        if data.is_null() {
            return false;
        }
        unsafe {
            let _: isize = msg_send![pb, clearContents];
            let ok: Bool = msg_send![pb, setData: data, forType: uti];
            ok.as_bool()
        }
    })
}

/// Writes file URLs to `NSPasteboard` (`writeObjects:`) so animated GIFs paste natively.
pub fn write_file_drop(paths: &[&Path]) -> bool {
    if paths.is_empty() {
        return false;
    }
    autoreleasepool(|_| {
        let pb = general_pasteboard();
        let Some(url_cls) = AnyClass::get(c"NSURL") else {
            return false;
        };
        let Some(arr_cls) = AnyClass::get(c"NSMutableArray") else {
            return false;
        };
        if pb.is_null() {
            return false;
        }
        let list: *mut AnyObject = unsafe { msg_send![arr_cls, array] };
        if list.is_null() {
            return false;
        }
        for path in paths {
            let Some(s) = path.to_str() else {
                continue;
            };
            let ns_path = ns_string(s);
            if ns_path.is_null() {
                continue;
            }
            let url: *mut AnyObject = unsafe { msg_send![url_cls, fileURLWithPath: ns_path] };
            if !url.is_null() {
                unsafe {
                    let _: () = msg_send![list, addObject: url];
                }
            }
        }
        let count: usize = unsafe { msg_send![list, count] };
        if count == 0 {
            return false;
        }
        unsafe {
            let _: isize = msg_send![pb, clearContents];
            let ok: Bool = msg_send![pb, writeObjects: list];
            ok.as_bool()
        }
    })
}

#[derive(Clone)]
struct SavedItem {
    entries: Vec<(String, Vec<u8>)>,
}

const MAX_BACKUP_ITEM_BYTES: usize = 8 * 1024 * 1024;

fn ns_data_to_bytes(data: *mut AnyObject, max_bytes: usize) -> Option<Vec<u8>> {
    if data.is_null() {
        return None;
    }
    let len: usize = unsafe { msg_send![data, length] };
    if len == 0 || len > max_bytes {
        return None;
    }
    // `-[NSData bytes]` returns `const void *` (`^v`). Using `*const u8` (`*`) triggers
    // objc2 debug message verification panics.
    let ptr: *const std::ffi::c_void = unsafe { msg_send![data, bytes] };
    if ptr.is_null() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) }.to_vec())
}

fn build_pasteboard_items(items: &[SavedItem]) -> *mut AnyObject {
    let Some(item_cls) = AnyClass::get(c"NSPasteboardItem") else {
        return ptr::null_mut();
    };
    let Some(arr_cls) = AnyClass::get(c"NSMutableArray") else {
        return ptr::null_mut();
    };
    let Some(data_cls) = AnyClass::get(c"NSData") else {
        return ptr::null_mut();
    };
    let list: *mut AnyObject = unsafe { msg_send![arr_cls, array] };
    if list.is_null() {
        return ptr::null_mut();
    }
    for saved in items {
        let raw_item: *mut AnyObject = unsafe { msg_send![item_cls, alloc] };
        if raw_item.is_null() {
            continue;
        }
        let item: *mut AnyObject = unsafe { msg_send![raw_item, init] };
        if item.is_null() {
            continue;
        }
        for (ty, bytes) in &saved.entries {
            let uti = ns_string(ty);
            if uti.is_null() {
                continue;
            }
            let data: *mut AnyObject = unsafe {
                msg_send![
                    data_cls,
                    dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(),
                    length: bytes.len()
                ]
            };
            if !data.is_null() {
                unsafe {
                    let _: Bool = msg_send![item, setData: data, forType: uti];
                }
            }
        }
        // Tag as transient so clipboard managers ignore MioClip's own restore write.
        let transient_uti = ns_string(UTI_TRANSIENT);
        let empty_data: *mut AnyObject = unsafe { msg_send![data_cls, data] };
        if !transient_uti.is_null() && !empty_data.is_null() {
            unsafe {
                let _: Bool = msg_send![item, setData: empty_data, forType: transient_uti];
            }
        }
        unsafe {
            let _: () = msg_send![list, addObject: item];
            let _: () = msg_send![item, release];
        }
    }
    list
}

/// Snapshot of every item and UTI representation on `NSPasteboard.generalPasteboard`.
pub struct ClipboardBackup {
    items: Vec<SavedItem>,
    skipped_large: bool,
}

impl ClipboardBackup {
    pub fn snapshot() -> Option<Self> {
        Self::capture()
    }

    pub fn capture() -> Option<Self> {
        autoreleasepool(|_| {
            let pb = general_pasteboard();
            if pb.is_null() {
                return None;
            }
            let pb_items: *mut AnyObject = unsafe { msg_send![pb, pasteboardItems] };
            if pb_items.is_null() {
                return Some(Self {
                    items: Vec::new(),
                    skipped_large: false,
                });
            }
            let item_count: usize = unsafe { msg_send![pb_items, count] };
            let mut items = Vec::with_capacity(item_count);
            let mut skipped_large = false;
            for i in 0..item_count {
                let item: *mut AnyObject = unsafe { msg_send![pb_items, objectAtIndex: i] };
                if item.is_null() {
                    continue;
                }
                let types: *mut AnyObject = unsafe { msg_send![item, types] };
                if types.is_null() {
                    continue;
                }
                let tcount: usize = unsafe { msg_send![types, count] };
                let mut entries = Vec::with_capacity(tcount);
                for j in 0..tcount {
                    let ty_obj: *mut AnyObject = unsafe { msg_send![types, objectAtIndex: j] };
                    let Some(ty) = ns_to_string(ty_obj) else {
                        continue;
                    };
                    if ty == UTI_TRANSIENT
                        || ty.starts_with("com.apple.pasteboard.promised-")
                        || ty.starts_with("dyn.")
                    {
                        continue;
                    }
                    let data: *mut AnyObject = unsafe { msg_send![item, dataForType: ty_obj] };
                    if !data.is_null() {
                        let len: usize = unsafe { msg_send![data, length] };
                        if len > MAX_BACKUP_ITEM_BYTES {
                            skipped_large = true;
                            continue;
                        }
                    }
                    if let Some(bytes) = ns_data_to_bytes(data, MAX_BACKUP_ITEM_BYTES) {
                        entries.push((ty, bytes));
                    }
                }
                if !entries.is_empty() {
                    items.push(SavedItem { entries });
                }
            }
            Some(Self {
                items,
                skipped_large,
            })
        })
    }

    pub fn restore(&self, provoked: Option<&str>) {
        if self.items.is_empty() && self.skipped_large {
            tracing::debug!("skipping clipboard restore because large original item was skipped");
            return;
        }
        if let Some(expected) = provoked
            && read_text().as_deref() != Some(expected)
        {
            return;
        }
        autoreleasepool(|_| {
            let pb = general_pasteboard();
            if pb.is_null() {
                return;
            }
            let list = build_pasteboard_items(&self.items);
            if list.is_null() {
                return;
            }
            unsafe {
                // Keep restore local to this Mac so it does not trigger Universal Clipboard / Handoff.
                const NS_PASTEBOARD_CONTENTS_CURRENT_HOST_ONLY: usize = 1;
                let _: isize = msg_send![
                    pb,
                    prepareForNewContentsWithOptions: NS_PASTEBOARD_CONTENTS_CURRENT_HOST_ONLY
                ];
                let count: usize = msg_send![list, count];
                if count > 0 {
                    let _: Bool = msg_send![pb, writeObjects: list];
                }
            }
        });
    }
}

pub(crate) fn synthesize_copy(_pid: i32, shortcut: CopyShortcut) {
    let flags = match shortcut {
        CopyShortcut::None | CopyShortcut::Unknown => return,
        CopyShortcut::CtrlShiftC => K_CG_EVENT_FLAG_MASK_CONTROL | K_CG_EVENT_FLAG_MASK_SHIFT,
        CopyShortcut::CtrlC | CopyShortcut::CtrlInsert => K_CG_EVENT_FLAG_MASK_COMMAND,
    };
    // Use a private event source so physically held modifiers (e.g. Shift+click or
    // freshly-released hotkey chords) never leak into our synthetic Cmd+C.
    let src = CfGuard::new(unsafe { CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_PRIVATE) });
    let src_ptr = src.as_ref().map_or(ptr::null(), |s| s.as_ptr());
    let down = unsafe { CGEventCreateKeyboardEvent(src_ptr, K_VK_ANSI_C, true) };
    let up = unsafe { CGEventCreateKeyboardEvent(src_ptr, K_VK_ANSI_C, false) };
    if let (Some(d), Some(u)) = (CfGuard::new(down), CfGuard::new(up)) {
        unsafe {
            CGEventSetFlags(d.as_ptr().cast_mut(), flags);
            CGEventSetFlags(u.as_ptr().cast_mut(), flags);
            CGEventSetIntegerValueField(
                d.as_ptr().cast_mut(),
                K_CG_EVENT_SOURCE_USER_DATA,
                MIOCLIP_SYNTHETIC_EVENT_TAG,
            );
            CGEventSetIntegerValueField(
                u.as_ptr().cast_mut(),
                K_CG_EVENT_SOURCE_USER_DATA,
                MIOCLIP_SYNTHETIC_EVENT_TAG,
            );
            // Post via HID event tap so AppKit/Chromium/Electron process menu key equivalents
            // (direct CGEventPostToPid events are frequently ignored for Cmd+C).
            CGEventPost(K_CG_HID_EVENT_TAP, d.as_ptr().cast_mut());
            sleep(Duration::from_millis(5));
            CGEventPost(K_CG_HID_EVENT_TAP, u.as_ptr().cast_mut());
        }
    }
}

fn is_effectively_empty() -> bool {
    autoreleasepool(|_| {
        let pb = general_pasteboard();
        if pb.is_null() {
            return true;
        }
        let types: *mut AnyObject = unsafe { msg_send![pb, types] };
        if types.is_null() {
            return true;
        }
        let count: usize = unsafe { msg_send![types, count] };
        if count == 0 {
            return true;
        }
        if count == 1 {
            let first: *mut AnyObject = unsafe { msg_send![types, objectAtIndex: 0usize] };
            if ns_to_string(first).as_deref() == Some(UTI_TEXT) {
                return read_text().is_none_or(|s| s.is_empty());
            }
        }
        false
    })
}

pub(crate) fn capture_via_clipboard(
    pid: i32,
    bundle_id: Option<&str>,
    copy_shortcut: CopyShortcut,
    trigger_clipboard_seq: u32,
) -> Option<(String, Option<String>)> {
    if trigger_clipboard_seq != 0 && change_count() != trigger_clipboard_seq {
        let text = read_text()?;
        if crate::capture::text::is_meaningful(&text) {
            return Some((text, read_html()));
        }
    }

    if matches!(copy_shortcut, CopyShortcut::None | CopyShortcut::Unknown) {
        return None;
    }

    let backup = ClipboardBackup::capture();
    let before = change_count();

    // Prefer silent AXPress on the enabled Edit -> Copy menu item (avoids macOS alert beep);
    // fall back to synthesizing Cmd+C / Ctrl+Shift+C when unavailable.
    let pressed_menu = if copy_shortcut == CopyShortcut::CtrlC && pid > 0 {
        crate::win::find_edit_menu_item(pid, crate::win::EditMenuItem::Copy)
            .filter(|(_, enabled)| *enabled)
            .is_some_and(|(item_el, _)| {
                crate::macos::ffi::ax_perform_action(item_el.as_ptr().cast_mut(), "AXPress")
            })
    } else {
        false
    };
    if !pressed_menu {
        synthesize_copy(pid, copy_shortcut);
    }

    // Safari's pasteboard copy path is notably slower than other apps (matches SelectedTextKit).
    let timeout_ms = if bundle_id == Some("com.apple.safari") {
        400
    } else {
        200
    };
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut changed = false;
    while Instant::now() < deadline {
        if change_count() != before {
            changed = true;
            break;
        }
        sleep(Duration::from_millis(4));
    }

    if !changed {
        return None;
    }

    let observed_seq = change_count();
    let result = read_text()
        .and_then(|text| crate::capture::text::is_meaningful(&text).then(|| (text, read_html())));

    // Guarded restore: never clobber a newer copy made by the user or another app.
    let now_seq = change_count();
    let should_restore = (result.is_some() && now_seq == observed_seq)
        || (result.is_none() && now_seq != before && is_effectively_empty());
    if should_restore && let Some(b) = backup {
        b.restore(None);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ns_data_and_pasteboard_item_roundtrip() {
        autoreleasepool(|_| {
            let payload: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF];
            let saved = vec![SavedItem {
                entries: vec![(UTI_PNG.to_string(), payload.clone())],
            }];

            let list = build_pasteboard_items(&saved);
            assert!(!list.is_null());

            let count: usize = unsafe { msg_send![list, count] };
            assert_eq!(count, 1);

            let item: *mut AnyObject = unsafe { msg_send![list, objectAtIndex: 0usize] };
            assert!(!item.is_null());

            let png_uti = ns_string(UTI_PNG);
            assert!(!png_uti.is_null());
            let png_data: *mut AnyObject = unsafe { msg_send![item, dataForType: png_uti] };
            assert!(!png_data.is_null());
            assert_eq!(
                ns_data_to_bytes(png_data, MAX_BACKUP_ITEM_BYTES).as_deref(),
                Some(payload.as_slice())
            );

            // Size limit rejects payloads larger than `max_bytes`.
            assert_eq!(ns_data_to_bytes(png_data, payload.len() - 1), None);

            // Transient marker is attached with empty data.
            let transient_uti = ns_string(UTI_TRANSIENT);
            assert!(!transient_uti.is_null());
            let transient_data: *mut AnyObject =
                unsafe { msg_send![item, dataForType: transient_uti] };
            assert!(!transient_data.is_null());
            let transient_len: usize = unsafe { msg_send![transient_data, length] };
            assert_eq!(transient_len, 0);
            assert_eq!(
                ns_data_to_bytes(transient_data, MAX_BACKUP_ITEM_BYTES),
                None
            );

            // Null NSData returns None cleanly.
            assert_eq!(
                ns_data_to_bytes(ptr::null_mut(), MAX_BACKUP_ITEM_BYTES),
                None
            );
        });
    }
}
