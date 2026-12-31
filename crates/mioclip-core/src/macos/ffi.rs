//! Low-level CoreFoundation, CoreGraphics, ApplicationServices, and Cocoa FFI helpers.

#![allow(dead_code)]

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_long, c_void};
use std::ptr;

use objc2::msg_send;
use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyClass, AnyObject};

pub type CFAllocatorRef = *const c_void;
pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFBooleanRef = *const c_void;
pub type CFNumberRef = *const c_void;
pub type CFRunLoopRef = *mut c_void;
pub type CFRunLoopSourceRef = *mut c_void;
pub type CFMachPortRef = *mut c_void;
pub type CFTypeID = usize;
pub type CFIndex = isize;
pub type CFStringEncoding = u32;

pub type CGEventRef = *mut c_void;
pub type CGEventSourceRef = *const c_void;
pub type CGEventTapProxy = *mut c_void;
pub type CGEventTapLocation = u32;
pub type CGEventTapPlacement = u32;
pub type CGEventTapOptions = u32;
pub type CGEventType = u32;
pub type CGEventMask = u64;
pub type CGEventFlags = u64;
pub type CGEventField = u32;
pub type CGEventSourceStateID = i32;
pub type CGKeyCode = u16;
pub type CGWindowListOption = u32;
pub type CGWindowID = u32;

pub type AXUIElementRef = *mut c_void;
pub type AXValueRef = *const c_void;
pub type AXValueType = u32;
pub type AXError = i32;
pub type AXTextMarkerRef = *const c_void;
pub type AXTextMarkerRangeRef = *const c_void;

pub type CGEventTapCallBack = Option<
    unsafe extern "C" fn(
        proxy: CGEventTapProxy,
        event_type: CGEventType,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef,
>;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGPoint {
    pub x: c_double,
    pub y: c_double,
}

unsafe impl objc2::encode::Encode for CGPoint {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGPoint", &[c_double::ENCODING, c_double::ENCODING]);
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGSize {
    pub width: c_double,
    pub height: c_double,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CFRange {
    pub location: CFIndex,
    pub length: CFIndex,
}

pub const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;
pub const K_CF_NUMBER_SINT32_TYPE: i32 = 3;
pub const K_CF_NUMBER_SINT64_TYPE: i32 = 4;
pub const K_CF_NUMBER_FLOAT64_TYPE: i32 = 6;

pub const K_CG_SESSION_EVENT_TAP: CGEventTapLocation = 1;
pub const K_CG_HID_EVENT_TAP: CGEventTapLocation = 0;
pub const K_CG_HEAD_INSERT_EVENT_TAP: CGEventTapPlacement = 0;
pub const K_CG_EVENT_TAP_OPTION_LISTEN_ONLY: CGEventTapOptions = 1;
pub const K_CG_EVENT_SOURCE_STATE_PRIVATE: CGEventSourceStateID = -1;
pub const K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION_STATE: CGEventSourceStateID = 0;

pub const K_CG_EVENT_LEFT_MOUSE_DOWN: CGEventType = 1;
pub const K_CG_EVENT_LEFT_MOUSE_UP: CGEventType = 2;
pub const K_CG_EVENT_RIGHT_MOUSE_DOWN: CGEventType = 3;
pub const K_CG_EVENT_LEFT_MOUSE_DRAGGED: CGEventType = 6;
pub const K_CG_EVENT_KEY_DOWN: CGEventType = 10;
pub const K_CG_EVENT_SCROLL_WHEEL: CGEventType = 22;
pub const K_CG_EVENT_OTHER_MOUSE_DOWN: CGEventType = 25;
pub const K_CG_EVENT_OTHER_MOUSE_UP: CGEventType = 26;
pub const K_CG_EVENT_OTHER_MOUSE_DRAGGED: CGEventType = 27;
pub const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: CGEventType = 0xFFFF_FFFE;
pub const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: CGEventType = 0xFFFF_FFFF;

pub const K_CG_EVENT_FLAG_MASK_SHIFT: CGEventFlags = 0x0002_0000;
pub const K_CG_EVENT_FLAG_MASK_CONTROL: CGEventFlags = 0x0004_0000;
pub const K_CG_EVENT_FLAG_MASK_ALTERNATE: CGEventFlags = 0x0008_0000;
pub const K_CG_EVENT_FLAG_MASK_COMMAND: CGEventFlags = 0x0010_0000;

pub const K_CG_MOUSE_EVENT_BUTTON_NUMBER: CGEventField = 3;
pub const K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS1: CGEventField = 11;
pub const K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS2: CGEventField = 12;
pub const K_CG_SCROLL_WHEEL_EVENT_IS_CONTINUOUS: CGEventField = 88;
pub const K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS1: CGEventField = 96;
pub const K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS2: CGEventField = 97;
pub const K_CG_SCROLL_WHEEL_EVENT_MOMENTUM_PHASE: CGEventField = 123;
pub const K_CG_KEYBOARD_EVENT_KEYCODE: CGEventField = 9;
pub const K_CG_EVENT_SOURCE_USER_DATA: CGEventField = 42;
pub const MIOCLIP_SYNTHETIC_EVENT_TAG: i64 = 0x4D49_4F43_4C49_5001;
pub const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: CGWindowListOption = 1 << 0;
pub const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: CGWindowListOption = 1 << 4;
pub const K_CG_NULL_WINDOW_ID: CGWindowID = 0;

pub const K_AX_VALUE_CGPOINT_TYPE: AXValueType = 1;
pub const K_AX_VALUE_CGSIZE_TYPE: AXValueType = 2;
pub const K_AX_VALUE_CGRECT_TYPE: AXValueType = 3;
pub const K_AX_VALUE_CFRANGE_TYPE: AXValueType = 4;

pub const K_AX_ERROR_SUCCESS: AXError = 0;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFRunLoopCommonModes: CFStringRef;
    pub static kCFBooleanTrue: CFBooleanRef;
    pub static kCFTypeDictionaryKeyCallBacks: c_void;
    pub static kCFTypeDictionaryValueCallBacks: c_void;

    pub fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: CFStringEncoding,
        is_external_representation: u8,
    ) -> CFStringRef;
    pub fn CFStringCreateWithSubstring(
        alloc: CFAllocatorRef,
        str: CFStringRef,
        range: CFRange,
    ) -> CFStringRef;
    pub fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
    pub fn CFStringGetMaximumSizeForEncoding(
        length: CFIndex,
        encoding: CFStringEncoding,
    ) -> CFIndex;
    pub fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: CFStringEncoding,
    ) -> u8;

    pub fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
    pub fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> CFTypeRef;

    pub fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    pub fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;

    pub fn CFNumberGetValue(number: CFNumberRef, the_type: i32, value_ptr: *mut c_void) -> u8;
    pub fn CFNumberIsFloatType(number: CFNumberRef) -> u8;
    pub fn CFBooleanGetValue(boolean: CFBooleanRef) -> u8;

    pub fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    pub fn CFStringGetTypeID() -> CFTypeID;
    pub fn CFURLGetTypeID() -> CFTypeID;
    pub fn CFURLGetString(an_url: CFTypeRef) -> CFStringRef;
    pub fn CFArrayGetTypeID() -> CFTypeID;
    pub fn CFNumberGetTypeID() -> CFTypeID;
    pub fn CFDictionaryGetTypeID() -> CFTypeID;
    pub fn CFBooleanGetTypeID() -> CFTypeID;

    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;

    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRun();
    pub fn CFRunLoopStop(rl: CFRunLoopRef);
    pub fn CFRunLoopWakeUp(rl: CFRunLoopRef);
    pub fn CFMachPortCreateRunLoopSource(
        allocator: CFAllocatorRef,
        port: CFMachPortRef,
        order: CFIndex,
    ) -> CFRunLoopSourceRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGEventTapCreate(
        tap: CGEventTapLocation,
        place: CGEventTapPlacement,
        options: CGEventTapOptions,
        events_of_interest: CGEventMask,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    pub fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    pub fn CGEventGetFlags(event: CGEventRef) -> CGEventFlags;
    pub fn CGEventGetIntegerValueField(event: CGEventRef, field: CGEventField) -> i64;
    pub fn CGEventSetIntegerValueField(event: CGEventRef, field: CGEventField, value: i64);
    pub fn CGEventCreate(source: CGEventSourceRef) -> CGEventRef;
    pub fn CGEventSourceCreate(state_id: CGEventSourceStateID) -> CGEventSourceRef;
    pub fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: CGKeyCode,
        key_down: bool,
    ) -> CGEventRef;
    pub fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    pub fn CGEventKeyboardSetUnicodeString(
        event: CGEventRef,
        string_length: c_long,
        unicode_string: *const u16,
    );
    pub fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    pub fn CGEventPostToPid(pid: c_int, event: CGEventRef);
    pub fn CGEventSourceFlagsState(state_id: CGEventSourceStateID) -> CGEventFlags;
    pub fn CGWindowListCopyWindowInfo(
        option: CGWindowListOption,
        relative_to_window: CGWindowID,
    ) -> CFArrayRef;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    pub fn IsSecureEventInputEnabled() -> bool;
}

unsafe extern "C" {
    pub fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub static kAXTrustedCheckOptionPrompt: CFStringRef;

    pub fn AXIsProcessTrusted() -> bool;
    pub fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    pub fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    pub fn AXUIElementCreateApplication(pid: c_int) -> AXUIElementRef;
    pub fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementCopyParameterizedAttributeValue(
        element: AXUIElementRef,
        parameterized_attribute: CFStringRef,
        parameter: CFTypeRef,
        result: *mut CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementIsAttributeSettable(
        element: AXUIElementRef,
        attribute: CFStringRef,
        settable: *mut bool,
    ) -> AXError;
    pub fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    pub fn AXValueCreate(the_type: AXValueType, value_ptr: *const c_void) -> AXValueRef;
    pub fn AXValueGetValue(
        value: AXValueRef,
        the_type: AXValueType,
        value_ptr: *mut c_void,
    ) -> bool;
    pub fn AXTextMarkerRangeCreate(
        allocator: CFAllocatorRef,
        start_marker: AXTextMarkerRef,
        end_marker: AXTextMarkerRef,
    ) -> AXTextMarkerRangeRef;
    pub fn AXTextMarkerRangeCopyStartMarker(
        text_marker_range: AXTextMarkerRangeRef,
    ) -> AXTextMarkerRef;
    pub fn AXTextMarkerRangeCopyEndMarker(
        text_marker_range: AXTextMarkerRangeRef,
    ) -> AXTextMarkerRef;
}

/// RAII wrapper for owned CoreFoundation references.
pub struct CfGuard(pub CFTypeRef);

impl CfGuard {
    pub fn new(ptr: CFTypeRef) -> Option<Self> {
        (!ptr.is_null()).then_some(Self(ptr))
    }

    pub fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for CfGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CFRelease(self.0);
            }
        }
    }
}

pub fn cf_string(s: &str) -> Option<CfGuard> {
    let raw = unsafe {
        CFStringCreateWithBytes(
            ptr::null(),
            s.as_ptr(),
            s.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    };
    CfGuard::new(raw)
}

pub fn cf_to_string(ptr: CFTypeRef) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe {
        if CFGetTypeID(ptr) != CFStringGetTypeID() {
            return None;
        }
        let len = CFStringGetLength(ptr);
        if len == 0 {
            return Some(String::new());
        }
        let cap = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
        let mut buf = vec![0u8; cap.max(1) as usize];
        if CFStringGetCString(
            ptr,
            buf.as_mut_ptr().cast::<c_char>(),
            buf.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
        ) == 0
        {
            return None;
        }
        let cstr = CStr::from_ptr(buf.as_ptr().cast::<c_char>());
        Some(cstr.to_string_lossy().into_owned())
    }
}

pub fn cf_to_url_string(ptr: CFTypeRef) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe {
        let tid = CFGetTypeID(ptr);
        if tid == CFStringGetTypeID() {
            return cf_to_string(ptr);
        }
        if tid == CFURLGetTypeID() {
            let s = CFURLGetString(ptr);
            return cf_to_string(s);
        }
    }
    None
}

pub fn cf_to_string_or_number(ptr: CFTypeRef) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe {
        let tid = CFGetTypeID(ptr);
        if tid == CFStringGetTypeID() {
            return cf_to_string(ptr);
        }
        if tid == CFNumberGetTypeID() {
            if CFNumberIsFloatType(ptr) != 0 {
                let mut val: f64 = 0.0;
                if CFNumberGetValue(ptr, K_CF_NUMBER_FLOAT64_TYPE, (&mut val as *mut f64).cast())
                    != 0
                {
                    return Some(val.to_string());
                }
            } else {
                let mut val: i64 = 0;
                if CFNumberGetValue(ptr, K_CF_NUMBER_SINT64_TYPE, (&mut val as *mut i64).cast())
                    != 0
                {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

pub fn cf_dict_i32(dict: CFDictionaryRef, key: &str) -> Option<i32> {
    let key_cf = cf_string(key)?;
    let val = unsafe { CFDictionaryGetValue(dict, key_cf.as_ptr()) };
    if val.is_null() {
        return None;
    }
    unsafe {
        if CFGetTypeID(val) != CFNumberGetTypeID() {
            return None;
        }
        let mut out: i32 = 0;
        (CFNumberGetValue(val, K_CF_NUMBER_SINT32_TYPE, (&mut out as *mut i32).cast()) != 0)
            .then_some(out)
    }
}

pub fn cf_dict_f64(dict: CFDictionaryRef, key: &str) -> Option<f64> {
    let key_cf = cf_string(key)?;
    let val = unsafe { CFDictionaryGetValue(dict, key_cf.as_ptr()) };
    if val.is_null() {
        return None;
    }
    unsafe {
        if CFGetTypeID(val) != CFNumberGetTypeID() {
            return None;
        }
        let mut out: f64 = 0.0;
        (CFNumberGetValue(val, K_CF_NUMBER_FLOAT64_TYPE, (&mut out as *mut f64).cast()) != 0)
            .then_some(out)
    }
}

pub fn ns_string(s: &str) -> *mut AnyObject {
    let Some(cls) = AnyClass::get(c"NSString") else {
        return ptr::null_mut();
    };
    let Ok(cstr) = CString::new(s) else {
        return ptr::null_mut();
    };
    unsafe { msg_send![cls, stringWithUTF8String: cstr.as_ptr()] }
}

pub fn ns_to_string(obj: *mut AnyObject) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    unsafe {
        let ptr: *const c_char = msg_send![obj, UTF8String];
        if ptr.is_null() {
            return None;
        }
        Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
    }
}

pub fn ax_copy_attr(el: AXUIElementRef, attr: &str) -> Option<CfGuard> {
    if el.is_null() {
        return None;
    }
    let attr_cf = cf_string(attr)?;
    let mut out: CFTypeRef = ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(el, attr_cf.as_ptr(), &mut out) };
    if err != K_AX_ERROR_SUCCESS {
        return None;
    }
    CfGuard::new(out)
}

pub fn ax_copy_string(el: AXUIElementRef, attr: &str) -> Option<String> {
    let val = ax_copy_attr(el, attr)?;
    cf_to_string(val.as_ptr())
}

pub fn ax_copy_bool(el: AXUIElementRef, attr: &str) -> Option<bool> {
    let val = ax_copy_attr(el, attr)?;
    unsafe {
        if CFGetTypeID(val.as_ptr()) != CFBooleanGetTypeID() {
            return None;
        }
        Some(CFBooleanGetValue(val.as_ptr()) != 0)
    }
}

pub fn ax_copy_i32(el: AXUIElementRef, attr: &str) -> Option<i32> {
    let val = ax_copy_attr(el, attr)?;
    unsafe {
        if CFGetTypeID(val.as_ptr()) != CFNumberGetTypeID() {
            return None;
        }
        let mut out: i32 = 0;
        (CFNumberGetValue(
            val.as_ptr(),
            K_CF_NUMBER_SINT32_TYPE,
            (&mut out as *mut i32).cast(),
        ) != 0)
            .then_some(out)
    }
}

pub fn ax_perform_action(el: AXUIElementRef, action: &str) -> bool {
    if el.is_null() {
        return false;
    }
    let Some(action_cf) = cf_string(action) else {
        return false;
    };
    unsafe { AXUIElementPerformAction(el, action_cf.as_ptr()) == K_AX_ERROR_SUCCESS }
}

pub fn ax_copy_rect(el: AXUIElementRef) -> Option<CGRect> {
    let pos_val = ax_copy_attr(el, "AXPosition")?;
    let size_val = ax_copy_attr(el, "AXSize")?;
    let mut origin = CGPoint::default();
    let mut size = CGSize::default();
    let ok_pos = unsafe {
        AXValueGetValue(
            pos_val.as_ptr(),
            K_AX_VALUE_CGPOINT_TYPE,
            (&mut origin as *mut CGPoint).cast(),
        )
    };
    let ok_size = unsafe {
        AXValueGetValue(
            size_val.as_ptr(),
            K_AX_VALUE_CGSIZE_TYPE,
            (&mut size as *mut CGSize).cast(),
        )
    };
    (ok_pos && ok_size).then_some(CGRect { origin, size })
}

pub fn preferred_language() -> Option<String> {
    autoreleasepool(|_| {
        let cls = AnyClass::get(c"NSLocale")?;
        let langs: *mut AnyObject = unsafe { msg_send![cls, preferredLanguages] };
        if langs.is_null() {
            return None;
        }
        let first: *mut AnyObject = unsafe { msg_send![langs, firstObject] };
        let raw = ns_to_string(first)?;
        let normalized = raw.trim().replace('_', "-").to_ascii_lowercase();
        (!normalized.is_empty()).then_some(normalized)
    })
}

pub fn preferred_language_is_chinese() -> bool {
    preferred_language()
        .map(|s| s.starts_with("zh"))
        .unwrap_or(false)
}

pub fn apple_interface_is_dark() -> bool {
    autoreleasepool(|_| {
        let Some(cls) = AnyClass::get(c"NSUserDefaults") else {
            return false;
        };
        let defaults: *mut AnyObject = unsafe { msg_send![cls, standardUserDefaults] };
        if defaults.is_null() {
            return false;
        }
        let key = ns_string("AppleInterfaceStyle");
        if key.is_null() {
            return false;
        }
        let style: *mut AnyObject = unsafe { msg_send![defaults, stringForKey: key] };
        ns_to_string(style)
            .map(|s| s.eq_ignore_ascii_case("dark"))
            .unwrap_or(false)
    })
}
