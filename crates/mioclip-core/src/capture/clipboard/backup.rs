use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DeleteEnhMetaFile, GetEnhMetaFileBits, HENHMETAFILE, SetEnhMetaFileBits,
};
use windows::Win32::System::DataExchange::{
    CountClipboardFormats, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardOwner, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    CF_BITMAP, CF_DSPBITMAP, CF_DSPENHMETAFILE, CF_DSPMETAFILEPICT, CF_DSPTEXT, CF_ENHMETAFILE,
    CF_GDIOBJFIRST, CF_GDIOBJLAST, CF_LOCALE, CF_METAFILEPICT, CF_OEMTEXT, CF_OWNERDISPLAY,
    CF_PALETTE, CF_PRIVATEFIRST, CF_PRIVATELAST, CF_TEXT, CF_UNICODETEXT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_RENDERFORMAT,
};

use super::session::{ClipboardSession, read_html_locked, read_text_locked};
use super::{
    LOST_RESTORES, MAX_LOST_RESTORES, OPEN_ATTEMPTS, RESTORE_INTERVAL_MS, RESTORE_ROUND_ATTEMPTS,
    RESTORE_ROUNDS, TAKE_RESULT_ATTEMPTS, holder_name, sleep_ms,
};

#[derive(Clone)]
struct FormatEntry {
    format: u32,
    data: Vec<u8>,
}

/// Ask the clipboard's owner to turn its promise into bytes, holding no lock.
///
/// # The whole delayed-rendering problem, and why this is the fix
///
/// An app may put a format on the clipboard as a *promise* rather than as data.
/// The bytes are produced when somebody asks: `GetClipboardData` sends
/// `WM_RENDERFORMAT` to the owner and blocks until it answers — with the
/// clipboard held open by the asker for the whole exchange, because that is
/// what `GetClipboardData` requires.
///
/// The documentation tells the owner not to call `OpenClipboard` in that
/// handler. Plenty of apps do it anyway, Fork among them. Their call cannot
/// succeed, because the asker is holding the very lock they want, so they spin
/// on it — measured at ~985 ms — give up, and only then hand the text over.
///
/// The cost therefore falls on whoever asks *first*, and it falls once: after
/// the render the format holds real bytes and every later read is free. That is
/// why the same selection took 20 ms or 990 ms with nothing else changing, and
/// why blaming whichever program happened to hold the lock kept leading
/// nowhere — winning that race only moves the second from "waiting for them" to
/// "waiting inside our own fetch".
///
/// Sending the message ourselves, before anyone opens the clipboard, breaks the
/// standoff at its root: the owner's `OpenClipboard` succeeds immediately,
/// because there is nothing to conflict with.
///
/// Harmless where it is not needed. An owner that promised nothing ignores the
/// message; one that follows the documentation calls `SetClipboardData` without
/// opening the clipboard, which fails, leaving the promise exactly as it was
/// for the ordinary path to render the slow way. The only app it changes
/// anything for is the one that would otherwise cost a second.
fn coax_owner_to_render() {
    // SAFETY: returns the window that last set the clipboard, or null.
    let Ok(owner) = (unsafe { GetClipboardOwner() }) else {
        return;
    };
    if owner.is_invalid() {
        return;
    }

    let started = std::time::Instant::now();
    let mut ignored = 0usize;
    // SAFETY: a documented message to a window that has, by definition, just
    // set the clipboard. `ABORTIFHUNG` and the timeout are what keep a wedged
    // app from becoming our problem — this runs on the capture thread, and the
    // whole point is to be quick.
    unsafe {
        SendMessageTimeoutW(
            owner,
            WM_RENDERFORMAT,
            WPARAM(CF_UNICODETEXT.0 as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            RENDER_TIMEOUT_MS,
            Some(&mut ignored),
        )
    };

    let took_ms = started.elapsed().as_millis() as u64;
    if took_ms > 1 {
        tracing::debug!(took_ms, "asked the clipboard owner to render its text");
    }
}

/// How long to give the owner to render before going ahead without it.
///
/// Short, because the answer is all-or-nothing. An app that is free to render
/// does it in single-digit milliseconds; an app that cannot — because its
/// message loop is already blocked serving somebody else's read — will not
/// manage it in any timeout worth waiting for. Measured against Fork with a
/// clipboard-syncing tool running: 400 ms produced a timeout every single
/// time. Waiting longer buys nothing and delays the fallback.
const RENDER_TIMEOUT_MS: u32 = 150;

/// A snapshot of every restorable clipboard format.
pub struct ClipboardBackup {
    formats: Vec<FormatEntry>,
}

const MAX_BACKUP_FORMAT_BYTES: usize = 8 * 1024 * 1024;
const MAX_BACKUP_TOTAL_BYTES: usize = 16 * 1024 * 1024;

impl ClipboardBackup {
    /// Snapshot every restorable format, leaving the clipboard untouched.
    ///
    /// Read-only on purpose; see the note on clearing in the module docs. The
    /// caller decides whether anything was actually overwritten, and only then
    /// is a [`restore`](Self::restore) owed.
    ///
    /// Public because `restore pasteboard` wants the same guarantee: put the
    /// user's data back exactly, images and custom formats included, once we
    /// are done borrowing the clipboard.
    pub fn snapshot() -> Option<Self> {
        let _session = ClipboardSession::open()?;

        let mut formats = Vec::new();
        let mut total_bytes = 0usize;
        if unsafe { CountClipboardFormats() } > 0 {
            let mut format = 0u32;
            loop {
                format = unsafe { EnumClipboardFormats(format) };
                if format == 0 {
                    break;
                }
                if is_skipped_format(format) {
                    continue;
                }
                let limit = MAX_BACKUP_TOTAL_BYTES
                    .saturating_sub(total_bytes)
                    .min(MAX_BACKUP_FORMAT_BYTES);
                if limit == 0 {
                    tracing::debug!(
                        total_bytes,
                        "clipboard backup reached total size cap; skipping remaining formats"
                    );
                    break;
                }
                if let Some(entry) = read_format(format, limit) {
                    total_bytes = total_bytes.saturating_add(entry.data.len());
                    formats.push(entry);
                }
            }
        }

        Some(Self { formats })
    }

    /// Put the user's data back.
    ///
    /// Only owed once something has actually overwritten the clipboard. Tries
    /// inline first, so the common case is done before the bar appears; if the
    /// lock is held, the snapshot goes to a background thread rather than being
    /// dropped on the floor. Losing the user's clipboard is the one outcome
    /// this module must never produce, and a restore that lands a second late
    /// beats one that never lands.
    /// Read what the app copied and give the user their clipboard back, under a
    /// single acquisition.
    ///
    /// Taking the lock once rather than twice halves the exposure to whatever
    /// else on the desktop wants it, and welds the two outcomes together: if
    /// the text came back, the clipboard is already restored. Two separate
    /// acquisitions could — and on a desktop with a clipboard manager running,
    /// did — win the first and lose the second.
    pub fn read_result_and_restore(&self) -> Option<String> {
        // Before anyone takes the lock: if the app answered our copy key with a
        // promise rather than with bytes, this is where that promise becomes
        // bytes, cheaply. Doing it after opening the clipboard is what costs a
        // second. See `coax_owner_to_render`.
        coax_owner_to_render();

        // Read through OLE first, holding no lock. An app that renders its text
        // on demand may want the clipboard itself to do that, and holding it
        // while asking is what turns a read into a second-long standoff. See
        // `super::ole`.
        let started = std::time::Instant::now();
        let via_ole = crate::capture::ole::read_text();
        tracing::debug!(
            took_ms = started.elapsed().as_millis() as u64,
            got_text = via_ole.is_some(),
            "OLE clipboard read"
        );
        if via_ole.is_some() {
            if let Some(_s) = ClipboardSession::open_with(1) {
                super::set_last_captured_html(read_html_locked());
            } else {
                super::set_last_captured_html(None);
            }
            self.restore(via_ole.as_deref());
            return via_ole;
        }

        // OLE had nothing to offer. Fall back to the Win32 path, which is
        // slower against a delayed-rendering app but works where OLE is not
        // available at all.
        let started = std::time::Instant::now();
        if let Some(_session) = ClipboardSession::open_with(TAKE_RESULT_ATTEMPTS) {
            tracing::debug!(
                waited_ms = started.elapsed().as_millis() as u64,
                "acquired the clipboard to read the result"
            );
            let text = read_text_locked();
            super::set_last_captured_html(read_html_locked());
            tracing::debug!(
                chars = text.as_ref().map_or(0, |t| t.chars().count()),
                "read back what the app copied"
            );
            // Whatever is here is what we just provoked, so there is nothing to
            // check it against; put the user's data back over the top.
            if !self.formats.is_empty() {
                // `EmptyClipboard` is not free. It sends `WM_DESTROYCLIPBOARD`
                // to whichever app currently owns the clipboard and waits for
                // it — the same round trip, to the same app, that makes
                // delayed rendering slow. Timed separately so a slow restore is
                // never again mistaken for a slow read.
                let emptied = std::time::Instant::now();
                // SAFETY: the clipboard is open and ours.
                let _ = unsafe { EmptyClipboard() };
                let empty_ms = emptied.elapsed().as_millis() as u64;

                let writing = std::time::Instant::now();
                for entry in &self.formats {
                    if entry.format == CF_ENHMETAFILE.0 as u32 {
                        restore_metafile(entry);
                    } else {
                        restore_global(entry);
                    }
                }
                tracing::debug!(
                    empty_ms,
                    write_ms = writing.elapsed().as_millis() as u64,
                    formats = self.formats.len(),
                    "restored the clipboard"
                );
            }
            LOST_RESTORES.store(0, std::sync::atomic::Ordering::Relaxed);
            return text;
        }

        // Never got in. No text to show, and the clipboard still holds the copy
        // we provoked, so the restore is still owed.
        tracing::warn!(
            holder = %holder_name(),
            "could not read the copied text; restoring the clipboard in the background"
        );
        self.restore_later(None);
        None
    }

    pub fn restore(&self, provoked: Option<&str>) {
        if self.formats.is_empty() {
            return;
        }
        match write_back(&self.formats, provoked, OPEN_ATTEMPTS) {
            Restored::Done => {
                LOST_RESTORES.store(0, std::sync::atomic::Ordering::Relaxed);
                return;
            }
            Restored::Superseded => {
                tracing::info!("the clipboard has been set by someone else; leaving it alone");
                return;
            }
            Restored::Busy => {}
        }

        tracing::warn!(
            holder = %holder_name(),
            "clipboard is busy; retrying the restore in the background"
        );
        self.restore_later(provoked);
    }

    /// Hand the snapshot to a thread that keeps trying.
    fn restore_later(&self, provoked: Option<&str>) {
        let formats = self.formats.clone();
        let provoked = provoked.map(str::to_owned);
        let spawned = std::thread::Builder::new()
            .name("mioclip-clipboard-restore".into())
            .spawn(move || background_restore(formats, provoked));
        if spawned.is_err() {
            tracing::error!("could not start the restore thread; the clipboard is not ours to fix");
            note_lost_restore();
        }
    }
}

/// How a restore attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restored {
    Done,
    /// Could not take the clipboard in the time allowed.
    Busy,
    /// The clipboard no longer holds what we put there, so someone has set it
    /// deliberately since. Not ours to overwrite.
    Superseded,
}

/// Take the clipboard and write every backed-up format into it.
///
/// `provoked` is the text we expect to find — what the app copied on our
/// prompting. Finding something else means a human chose it, and their choice
/// outranks the stale snapshot we are holding.
///
/// Best-effort per format: one that fails is skipped rather than aborting the
/// rest, since a partial restore still beats none.
fn write_back(formats: &[FormatEntry], provoked: Option<&str>, attempts: u32) -> Restored {
    let Some(_session) = ClipboardSession::open_with(attempts) else {
        return Restored::Busy;
    };

    // Checked under the lock we already hold, and by content rather than by
    // sequence number. A clipboard manager that mirrors every change bumps the
    // sequence constantly, so counting changes cannot tell "the user copied
    // something" apart from "another program echoed what we did".
    if let Some(expected) = provoked
        && let Some(current) = read_text_locked()
        && current != expected
    {
        return Restored::Superseded;
    }

    // SAFETY: the clipboard is open and ours; SetClipboardData requires it to
    // have been emptied first.
    let _ = unsafe { EmptyClipboard() };

    for entry in formats {
        if entry.format == CF_ENHMETAFILE.0 as u32 {
            restore_metafile(entry);
        } else {
            restore_global(entry);
        }
    }
    Restored::Done
}

/// Keep trying to give the user their clipboard back.
///
/// Stops if the clipboard comes to hold something other than the copy we
/// provoked: that is a deliberate choice by someone, and ours is now stale.
/// Same rule as the pre-copy intent check -- whatever the user chose wins.
fn background_restore(formats: Vec<FormatEntry>, provoked: Option<String>) {
    let started = std::time::Instant::now();
    for _ in 0..RESTORE_ROUNDS {
        sleep_ms(RESTORE_INTERVAL_MS);

        match write_back(&formats, provoked.as_deref(), RESTORE_ROUND_ATTEMPTS) {
            Restored::Done => {
                tracing::info!(
                    after_ms = started.elapsed().as_millis() as u64,
                    "clipboard restored"
                );
                LOST_RESTORES.store(0, std::sync::atomic::Ordering::Relaxed);
                return;
            }
            Restored::Superseded => {
                tracing::info!("the clipboard has been set by someone else; leaving it alone");
                return;
            }
            Restored::Busy => {}
        }
    }
    tracing::error!(
        formats = formats.len(),
        holder = %holder_name(),
        "gave up restoring the clipboard; it still holds what we made the app copy"
    );
    note_lost_restore();
}

/// Record a clipboard we could not give back, and stand the tier down once that
/// has happened often enough to be a pattern rather than bad luck.
fn note_lost_restore() {
    let lost = LOST_RESTORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if lost == MAX_LOST_RESTORES {
        tracing::error!(
            holder = %holder_name(),
            "could not return the clipboard {lost} times; the clipboard fallback is now off \
             for this session. Something on this desktop is holding the clipboard open. \
             Selections will still work wherever UI Automation can read them."
        );
    }
}

fn read_format(format: u32, max_bytes: usize) -> Option<FormatEntry> {
    // Enhanced metafiles are a GDI handle, not an HGLOBAL, so GlobalSize would
    // report 0 and GlobalLock would be undefined behaviour.
    if format == CF_ENHMETAFILE.0 as u32 {
        let handle = unsafe { GetClipboardData(format) }.ok()?;
        let emf = HENHMETAFILE(handle.0);
        let size = unsafe { GetEnhMetaFileBits(emf, None) } as usize;
        if size == 0 || size > max_bytes {
            return None;
        }
        let mut data = vec![0u8; size];
        unsafe { GetEnhMetaFileBits(emf, Some(&mut data)) };
        return Some(FormatEntry { format, data });
    }

    let handle = unsafe { GetClipboardData(format) }.ok()?;
    let hglobal = HGLOBAL(handle.0);
    // A non-HGLOBAL handle reports 0 here, which is the safe way to detect one.
    let size = unsafe { GlobalSize(hglobal) };
    if size == 0 || size > max_bytes {
        return None;
    }

    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: GlobalSize reported this many readable bytes behind the lock.
    let data = unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec();
    let _ = unsafe { GlobalUnlock(hglobal) };

    Some(FormatEntry { format, data })
}

fn restore_global(entry: &FormatEntry) {
    let Ok(hglobal) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, entry.data.len()) }) else {
        return;
    };
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return;
    }
    // SAFETY: just allocated with exactly this length.
    unsafe {
        std::ptr::copy_nonoverlapping(entry.data.as_ptr(), ptr as *mut u8, entry.data.len());
        let _ = GlobalUnlock(hglobal);
    }

    // On success the system takes ownership; on failure it is still ours.
    if unsafe { SetClipboardData(entry.format, Some(HANDLE(hglobal.0))) }.is_err() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
    }
}

fn restore_metafile(entry: &FormatEntry) {
    let emf = unsafe { SetEnhMetaFileBits(&entry.data) };
    if emf.is_invalid() {
        return;
    }
    if unsafe { SetClipboardData(entry.format, Some(HANDLE(emf.0))) }.is_err() {
        // A GDI handle: DeleteEnhMetaFile, never GlobalFree.
        let _ = unsafe { DeleteEnhMetaFile(Some(emf)) };
    }
}

/// Formats that must not be backed up.
///
/// Three separate reasons, all of which would corrupt a restore: Windows
/// synthesises some formats from others and will regenerate them; some have
/// handles that are never HGLOBAL; and private/GDI ranges have
/// application-defined handle types that cannot safely be locked.
pub(super) fn is_skipped_format(format: u32) -> bool {
    let f = format as u16;
    const CF_TEXT_VAL: u16 = CF_TEXT.0;
    const CF_OEMTEXT_VAL: u16 = CF_OEMTEXT.0;
    const CF_LOCALE_VAL: u16 = CF_LOCALE.0;
    const CF_BITMAP_VAL: u16 = CF_BITMAP.0;
    const CF_PALETTE_VAL: u16 = CF_PALETTE.0;
    const CF_METAFILEPICT_VAL: u16 = CF_METAFILEPICT.0;
    const CF_OWNERDISPLAY_VAL: u16 = CF_OWNERDISPLAY.0;
    const CF_DSPTEXT_VAL: u16 = CF_DSPTEXT.0;
    const CF_DSPBITMAP_VAL: u16 = CF_DSPBITMAP.0;
    const CF_DSPMETAFILEPICT_VAL: u16 = CF_DSPMETAFILEPICT.0;
    const CF_DSPENHMETAFILE_VAL: u16 = CF_DSPENHMETAFILE.0;

    match f {
        CF_TEXT_VAL
        | CF_OEMTEXT_VAL
        | CF_LOCALE_VAL
        | CF_BITMAP_VAL
        | CF_PALETTE_VAL
        | CF_METAFILEPICT_VAL
        | CF_OWNERDISPLAY_VAL
        | CF_DSPTEXT_VAL
        | CF_DSPBITMAP_VAL
        | CF_DSPMETAFILEPICT_VAL
        | CF_DSPENHMETAFILE_VAL => true,
        _ => match format {
            f if (CF_PRIVATEFIRST.0 as u32..=CF_PRIVATELAST.0 as u32).contains(&f) => true,
            f if (CF_GDIOBJFIRST.0 as u32..=CF_GDIOBJLAST.0 as u32).contains(&f) => true,
            _ => false,
        },
    }
}
