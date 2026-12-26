//! Reading the clipboard through OLE instead of the Win32 clipboard API.
//!
//! # Why a second way to read the clipboard exists
//!
//! `OpenClipboard` + `GetClipboardData` holds the global clipboard lock for the
//! whole read. If the source app put its data on the clipboard *for delayed
//! rendering* — a promise rather than the bytes — that fetch makes the app
//! render it, and the app is asked to do so while we are still holding the
//! lock. An app whose render handler calls `OpenClipboard` (which the
//! documentation forbids, and which plenty of apps do anyway) then blocks
//! against us until it gives up.
//!
//! Measured in Fork, a git client: every first fetch took ~980 ms, regardless
//! of the format asked for and regardless of whether four characters were
//! selected or forty-six. A constant that does not vary with the work is a
//! timeout, not the work.
//!
//! `OleGetClipboard` hands back an `IDataObject` and the transfer happens
//! through it, so the Win32 lock is not held across the render. Same data, no
//! standoff. This is the path WPF's `Clipboard.GetDataObject` takes, and the
//! reason other selection tools do not have this problem.
//!
//! # Why a thread, and why it stays alive
//!
//! OLE requires the calling thread to be in a single-threaded apartment. The
//! capture thread is already multi-threaded — `uiautomation` initialises it
//! that way — and a thread's apartment cannot be changed once chosen.
//!
//! The thread is created once and kept, rather than spawned per read, because
//! reading the clipboard is a race. The instant the copying app lets go, every
//! clipboard manager on the desktop is reaching for the same lock, and whoever
//! gets there first decides what the wait costs everybody — measured here as
//! the difference between 20 ms and 990 ms. Spawning a thread and initialising
//! OLE before the first attempt is a few milliseconds of handicap in a contest
//! settled in microseconds. A resident thread starts asking immediately.
//!
//! # This blocks
//!
//! Reading takes as long as the lock is held by whoever else wants it, which on
//! a desktop running a clipboard-syncing tool is about a second. Never call it
//! from a UI thread.

use std::sync::mpsc;
use std::time::Duration;

use windows::Win32::Foundation::{CLIPBRD_E_CANT_OPEN, HGLOBAL, HWND};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_UNICODETEXT, OleGetClipboard, OleInitialize, OleUninitialize, ReleaseStgMedium,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

/// How long to wait for the OLE read before giving up on it.
///
/// Generous: the whole point is to survive an app that is slow to render. Short
/// enough that a wedged app falls back to the Win32 path rather than hanging
/// the capture thread indefinitely.
const TIMEOUT: Duration = Duration::from_secs(3);

/// How long to keep asking for the clipboard when something else holds it.
///
/// `OleGetClipboard` takes the same global lock as `OpenClipboard` and fails
/// outright when it is busy, with no retry of its own. Giving up on the first
/// refusal throws away the fast path exactly when it is needed — a clipboard
/// watcher holding the lock for a second is precisely the situation this
/// module exists to get through.
const BUSY_BUDGET: Duration = Duration::from_millis(1500);
/// How long to spin rather than sleep while waiting for the lock.
///
/// The moment the writing app closes the clipboard is a race. Every clipboard
/// manager on the desktop has just been woken by the same change and is
/// reaching for the same lock, and whoever wins is the one that makes a
/// delayed-rendering app render. If they do it the old way — holding the lock
/// across the render — everybody behind them waits out that app's internal
/// timeout, measured at ~970 ms. Losing the race by a millisecond therefore
/// costs a second, and `sleep` cannot be trusted to a millisecond on Windows.
/// Thirty milliseconds of one core is a cheap way to be there at the instant it
/// frees; past that the contention is not a hand-off any more, and sleeping is
/// the polite thing to do.
const SPIN_FOR: Duration = Duration::from_millis(30);
/// Cap on the holders named in the log line. The count is reported separately,
/// so a pathological ping-pong is still visible without an unbounded list.
const MAX_HOLDERS: usize = 6;
/// A fetch slower than this is the owning app rendering, not a memory read.
const SLOW_FETCH_MS: u64 = 50;

/// How often the resident thread stops waiting for work to pump its messages.
///
/// `OleInitialize` creates hidden windows on the thread, and a window that
/// never answers is a hazard to the whole desktop: a broadcast sent with
/// `SendMessageTimeout` stalls its sender until it times out on us. Four
/// wake-ups a second is nothing, and it keeps the apartment well-behaved
/// without a message loop that would complicate the read itself.
const PUMP_INTERVAL: Duration = Duration::from_millis(250);

/// Where a caller wants its answer sent.
type Request = mpsc::Sender<Option<String>>;

/// The resident reader's inbox, started on first use.
///
/// `None` once and for all if the thread could not be started or OLE is
/// unavailable; the caller then falls back to the Win32 path, which is what it
/// would have done anyway.
fn reader() -> Option<&'static mpsc::Sender<Request>> {
    static READER: std::sync::OnceLock<Option<mpsc::Sender<Request>>> = std::sync::OnceLock::new();
    READER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Request>();
            std::thread::Builder::new()
                .name("mioclip-ole-clipboard".into())
                .spawn(move || run_reader(rx))
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

/// Start the reader before anything needs it.
///
/// Worth doing at startup: the first read would otherwise pay for the thread
/// and for `OleInitialize`, and the first read is just as much a race as every
/// one after it.
pub fn warm_up() {
    reader();
}

/// The resident thread. Owns the apartment for the life of the process.
fn run_reader(rx: mpsc::Receiver<Request>) {
    // SAFETY: initialises OLE for this thread, which owns nothing else.
    if let Err(e) = unsafe { OleInitialize(None) } {
        tracing::debug!("OleInitialize failed: {e}");
        return;
    }

    loop {
        match rx.recv_timeout(PUMP_INTERVAL) {
            // A failed send means the caller timed out and moved on; the result
            // is simply dropped.
            Ok(respond) => {
                let _ = respond.send(with_ole());
                pump();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => pump(),
            // Only when the sender is dropped, which is to say at exit.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    // SAFETY: balances the successful OleInitialize above.
    unsafe { OleUninitialize() };
}

/// Answer anything queued for this apartment's hidden windows.
fn pump() {
    let mut message = MSG::default();
    // SAFETY: PeekMessageW fills the message and reports whether it did.
    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Read the clipboard as text without going through the Win32 clipboard API.
///
/// `None` means the OLE path did not work — no text on the clipboard, OLE
/// unavailable, or the owner never answered. The caller should fall back.
pub fn read_text() -> Option<String> {
    let reader = reader()?;
    let (tx, rx) = mpsc::channel();
    if reader.send(tx).is_err() {
        tracing::warn!("the OLE clipboard thread is gone");
        return None;
    }

    match rx.recv_timeout(TIMEOUT) {
        Ok(text) => text,
        Err(_) => {
            tracing::warn!("the OLE clipboard read did not return in time");
            None
        }
    }
}

fn with_ole() -> Option<String> {
    let object = clipboard_object()?;

    let format = FORMATETC {
        cfFormat: CF_UNICODETEXT.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };

    // SAFETY: a well-formed FORMATETC asking for the one format and medium we
    // know how to read. This is the call that makes the owner render.
    //
    // Timed separately from taking the data object above. The two are different
    // problems wearing the same total: waiting for the object is queueing
    // behind whoever holds the lock, whereas waiting here is the owning app
    // rendering its text — possibly while blocked on somebody else's lock. A
    // combined number cannot tell them apart, and guessing which one it was has
    // already cost a round of debugging.
    let fetch = std::time::Instant::now();
    let mut medium = match unsafe { object.GetData(&format) } {
        Ok(medium) => medium,
        Err(e) => {
            tracing::debug!(
                waited_ms = fetch.elapsed().as_millis() as u64,
                "IDataObject::GetData failed: {e}"
            );
            return None;
        }
    };
    let fetch_ms = fetch.elapsed().as_millis() as u64;
    if fetch_ms > SLOW_FETCH_MS {
        // Deliberately without naming a holder. By the time this returns the
        // lock has been let go, so sampling it here reports whoever has it
        // *now* — which is nobody, every time. A slow fetch is the owner
        // rendering; who was blocking that render cannot be seen from here.
        tracing::debug!(fetch_ms, "the data object was slow to hand over the text");
    }

    // Verify the returned medium is actually an HGLOBAL before touching the union.
    let text = if medium.tymed == TYMED_HGLOBAL.0 as u32 {
        unsafe { read_hglobal(medium.u.hGlobal) }
    } else {
        tracing::debug!(
            tymed = medium.tymed,
            "OLE IDataObject::GetData returned unexpected tymed"
        );
        None
    };

    // SAFETY: frees the medium exactly once, on every path.
    unsafe { ReleaseStgMedium(&mut medium) };
    text
}

/// Take the clipboard's data object, waiting out whoever is holding the lock.
///
/// Every hand-off is recorded, in order. "The clipboard was busy" is not
/// actionable on its own, and neither is a single name sampled once: one holder
/// for the whole wait is a slow app, whereas a chain of them is a queue we
/// joined too late. Those want opposite fixes, and telling them apart by
/// guesswork has cost more time than anything else in this module.
fn clipboard_object() -> Option<IDataObject> {
    let started = std::time::Instant::now();
    let mut attempt = 0u32;
    let mut holder: Option<HWND> = None;
    let mut chain: Vec<String> = Vec::new();
    let mut handoffs = 0u32;

    loop {
        // SAFETY: returns the clipboard's data object, or an error.
        match unsafe { OleGetClipboard() } {
            Ok(object) => {
                if handoffs > 0 {
                    let waited_ms = started.elapsed().as_millis() as u64;
                    tracing::debug!(
                        waited_ms,
                        attempts = attempt,
                        handoffs,
                        held_by = %chain.join(" then "),
                        "clipboard was busy; got the data object on a retry"
                    );
                    // One program holding it the whole time is a different
                    // problem from a queue of them, and only the first is
                    // something the user can act on.
                    if handoffs == 1
                        && let Some(holder) = chain.first()
                    {
                        super::clipboard::note_slow_holder(waited_ms, holder);
                    }
                }
                return Some(object);
            }
            // The only failure worth waiting out: someone else has the lock.
            Err(e) if e.code() == CLIPBRD_E_CANT_OPEN => {
                // Asking for the window is a cheap call, so it happens on every
                // attempt; resolving the process behind it is not, so that only
                // happens when the lock actually changes hands.
                let now = super::clipboard::holder_window();
                if handoffs == 0 || now != holder {
                    holder = now;
                    handoffs += 1;
                    if chain.len() < MAX_HOLDERS {
                        chain.push(super::clipboard::holder_name());
                    }
                }

                if started.elapsed() >= BUSY_BUDGET {
                    tracing::debug!(
                        waited_ms = started.elapsed().as_millis() as u64,
                        attempts = attempt,
                        handoffs,
                        held_by = %chain.join(" then "),
                        "gave up waiting for the clipboard data object"
                    );
                    return None;
                }
                if started.elapsed() < SPIN_FOR {
                    std::thread::yield_now();
                } else {
                    std::thread::sleep(Duration::from_millis(2));
                }
                attempt += 1;
            }
            Err(e) => {
                tracing::debug!("OleGetClipboard failed: {e}");
                return None;
            }
        }
    }
}

/// Copy a NUL-terminated UTF-16 string out of a global memory block.
///
/// # Safety
///
/// `handle` must be an `HGLOBAL` holding NUL-terminated UTF-16, which is what
/// `CF_UNICODETEXT` on `TYMED_HGLOBAL` contractually is.
unsafe fn read_hglobal(handle: HGLOBAL) -> Option<String> {
    if handle.is_invalid() {
        return None;
    }
    const MAX_OLE_TEXT_BYTES: usize = 32 * 1024 * 1024;
    let size_bytes = unsafe { GlobalSize(handle) };
    let max_units = size_bytes.min(MAX_OLE_TEXT_BYTES) / std::mem::size_of::<u16>();
    if max_units == 0 {
        return None;
    }
    let ptr = unsafe { GlobalLock(handle) } as *const u16;
    if ptr.is_null() {
        return None;
    }

    let text = if (ptr as usize).is_multiple_of(std::mem::align_of::<u16>()) {
        // SAFETY: bounded by GlobalSize(handle) and alignment verified above.
        let slice = unsafe { std::slice::from_raw_parts(ptr, max_units) };
        let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..len]))
    } else {
        None
    };

    let _ = unsafe { GlobalUnlock(handle) };
    text
}
