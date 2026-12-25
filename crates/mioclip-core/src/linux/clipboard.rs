//! Linux clipboard & PRIMARY selection access (X11 Selection Daemon + XFixes + Wayland `wl-clipboard` fallback).

use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

use x11rb::CURRENT_TIME;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _,
    CreateWindowAux, EventMask, PropMode, Property, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
    SelectionRequestEvent, Window, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;

use crate::linux::is_wayland_session;
use crate::linux::x11::{self, X11Client};
use crate::manifest::CopyShortcut;

const MAX_BACKUP_ITEM_BYTES: usize = 8 * 1024 * 1024;
const INCR_THRESHOLD_BYTES: usize = 200 * 1024;
const INCR_CHUNK_BYTES: usize = 128 * 1024;

static CLIPBOARD_SEQ: AtomicU32 = AtomicU32::new(0);
static PRIMARY_SEQ: AtomicU32 = AtomicU32::new(0);

enum DaemonCmd {
    SetClipboard {
        entries: Vec<(String, Vec<u8>)>,
        reply: Sender<bool>,
    },
}

struct DaemonHandle {
    tx: Sender<DaemonCmd>,
    conn_wake: Mutex<Option<(Window, Atom)>>,
}

static DAEMON: OnceLock<Option<DaemonHandle>> = OnceLock::new();

fn ensure_daemon() -> Option<&'static DaemonHandle> {
    DAEMON
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<DaemonCmd>();
            let (ready_tx, ready_rx) = mpsc::channel::<Option<(Window, Atom)>>();
            let spawned = std::thread::Builder::new()
                .name("mioclip-x11-clipboard".into())
                .stack_size(512 * 1024)
                .spawn(move || selection_daemon(rx, ready_tx));
            if spawned.is_err() {
                return None;
            }
            let wake_info = ready_rx.recv().ok().flatten()?;
            Some(DaemonHandle {
                tx,
                conn_wake: Mutex::new(Some(wake_info)),
            })
        })
        .as_ref()
}

pub fn ensure_selection_watcher() {
    let _ = ensure_daemon();
}

struct IncrTransfer {
    property: Atom,
    data: Vec<u8>,
    offset: usize,
    chunk_size: usize,
}

fn selection_daemon(rx: Receiver<DaemonCmd>, ready_tx: Sender<Option<(Window, Atom)>>) {
    let Some(client) = X11Client::connect() else {
        let _ = ready_tx.send(None);
        return;
    };
    let Some(screen) = client.conn.setup().roots.get(client.screen_num) else {
        let _ = ready_tx.send(None);
        return;
    };
    let Ok(owner_win) = client.conn.generate_id() else {
        let _ = ready_tx.send(None);
        return;
    };
    if client
        .conn
        .create_window(
            0,
            owner_win,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .is_err()
    {
        let _ = ready_tx.send(None);
        return;
    }

    if let Ok(cookie) = client.conn.xfixes_query_version(5, 0) {
        let _ = cookie.reply();
        let mask = SelectionEventMask::SET_SELECTION_OWNER;
        let _ = client
            .conn
            .xfixes_select_selection_input(owner_win, client.atoms.CLIPBOARD, mask);
        let _ = client
            .conn
            .xfixes_select_selection_input(owner_win, client.atoms.PRIMARY, mask);
    }
    let _ = client.conn.flush();

    if ready_tx
        .send(Some((owner_win, client.atoms.MIOCLIP_SEL_PROP)))
        .is_err()
    {
        return;
    }

    let max_chunk = (client.conn.maximum_request_bytes() / 2).clamp(4096, INCR_CHUNK_BYTES);
    let mut owned: Vec<(Atom, Vec<u8>)> = Vec::new();
    let mut owned_timestamp: u32 = CURRENT_TIME;
    let mut incr_transfers: HashMap<Window, IncrTransfer> = HashMap::new();

    loop {
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                DaemonCmd::SetClipboard { entries, reply } => {
                    let mut mapped = Vec::with_capacity(entries.len());
                    for (mime, bytes) in entries {
                        if let Some(atom) = intern_atom_cached(&client, &mime) {
                            mapped.push((atom, bytes));
                        }
                    }
                    owned = mapped;
                    owned_timestamp = CURRENT_TIME;
                    incr_transfers.clear();
                    let ok = client
                        .conn
                        .set_selection_owner(owner_win, client.atoms.CLIPBOARD, CURRENT_TIME)
                        .is_ok()
                        && client.conn.flush().is_ok();
                    if ok {
                        CLIPBOARD_SEQ.fetch_add(1, Ordering::Release);
                    }
                    let _ = reply.send(ok);
                }
            }
        }

        match client.conn.poll_for_event() {
            Ok(Some(Event::XfixesSelectionNotify(ev))) => {
                if ev.selection == client.atoms.CLIPBOARD {
                    CLIPBOARD_SEQ.fetch_add(1, Ordering::Release);
                } else if ev.selection == client.atoms.PRIMARY {
                    PRIMARY_SEQ.fetch_add(1, Ordering::Release);
                }
            }
            Ok(Some(Event::SelectionClear(ev))) => {
                if ev.selection == client.atoms.CLIPBOARD {
                    owned.clear();
                    incr_transfers.clear();
                }
            }
            Ok(Some(Event::SelectionRequest(req))) => {
                handle_selection_request(
                    &client,
                    &owned,
                    owned_timestamp,
                    &req,
                    max_chunk,
                    &mut incr_transfers,
                );
                let _ = client.conn.flush();
            }
            Ok(Some(Event::PropertyNotify(ev))) => {
                if ev.state == Property::DELETE
                    && let Some(xfer) = incr_transfers.get_mut(&ev.window)
                    && xfer.property == ev.atom
                {
                    if xfer.offset >= xfer.data.len() {
                        let _ = client.conn.change_property8(
                            PropMode::REPLACE,
                            ev.window,
                            ev.atom,
                            AtomEnum::STRING,
                            &[],
                        );
                        incr_transfers.remove(&ev.window);
                    } else {
                        let end = (xfer.offset + xfer.chunk_size).min(xfer.data.len());
                        let _ = client.conn.change_property8(
                            PropMode::REPLACE,
                            ev.window,
                            ev.atom,
                            client.atoms.IMAGE_PNG,
                            &xfer.data[xfer.offset..end],
                        );
                        xfer.offset = end;
                    }
                    let _ = client.conn.flush();
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => {
                sleep(Duration::from_millis(8));
            }
            Err(_) => break,
        }
    }
}

fn handle_selection_request(
    client: &X11Client,
    owned: &[(Atom, Vec<u8>)],
    owned_timestamp: u32,
    req: &SelectionRequestEvent,
    max_chunk: usize,
    incr_transfers: &mut HashMap<Window, IncrTransfer>,
) {
    let property = if req.property == 0 {
        req.target
    } else {
        req.property
    };

    let notify_prop = if req.selection != client.atoms.CLIPBOARD || owned.is_empty() {
        0
    } else if req.target == client.atoms.TARGETS {
        let mut targets = Vec::with_capacity(owned.len() + 3);
        targets.push(client.atoms.TARGETS);
        targets.push(client.atoms.TIMESTAMP);
        targets.push(client.atoms.MULTIPLE);
        for (atom, _) in owned {
            if !targets.contains(atom) {
                targets.push(*atom);
            }
        }
        if client
            .conn
            .change_property32(
                PropMode::REPLACE,
                req.requestor,
                property,
                AtomEnum::ATOM,
                &targets,
            )
            .is_ok()
        {
            property
        } else {
            0
        }
    } else if req.target == client.atoms.TIMESTAMP {
        if client
            .conn
            .change_property32(
                PropMode::REPLACE,
                req.requestor,
                property,
                AtomEnum::INTEGER,
                &[owned_timestamp],
            )
            .is_ok()
        {
            property
        } else {
            0
        }
    } else if req.target == client.atoms.MULTIPLE {
        if let Some(pairs) = client.get_property_u32(req.requestor, property) {
            let mut updated = pairs.clone();
            for chunk in updated.as_chunks_mut::<2>().0 {
                let target = chunk[0];
                let prop = chunk[1];
                if prop == 0
                    || !write_single_target(
                        client,
                        owned,
                        req.requestor,
                        prop,
                        target,
                        max_chunk,
                        incr_transfers,
                    )
                {
                    chunk[1] = 0;
                }
            }
            let _ = client.conn.change_property32(
                PropMode::REPLACE,
                req.requestor,
                property,
                AtomEnum::ATOM,
                &updated,
            );
            property
        } else {
            0
        }
    } else if write_single_target(
        client,
        owned,
        req.requestor,
        property,
        req.target,
        max_chunk,
        incr_transfers,
    ) {
        property
    } else {
        0
    };

    let notify = SelectionNotifyEvent {
        response_type: SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: req.time,
        requestor: req.requestor,
        selection: req.selection,
        target: req.target,
        property: notify_prop,
    };
    let _ = client
        .conn
        .send_event(false, req.requestor, EventMask::NO_EVENT, notify);
}

fn write_single_target(
    client: &X11Client,
    owned: &[(Atom, Vec<u8>)],
    requestor: Window,
    property: Atom,
    target: Atom,
    max_chunk: usize,
    incr_transfers: &mut HashMap<Window, IncrTransfer>,
) -> bool {
    let Some((_, bytes)) = owned.iter().find(|(atom, _)| *atom == target) else {
        return false;
    };
    if bytes.len() > INCR_THRESHOLD_BYTES.min(max_chunk) {
        let _ = client.conn.change_window_attributes(
            requestor,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        );
        let size_hint = bytes.len() as u32;
        if client
            .conn
            .change_property32(
                PropMode::REPLACE,
                requestor,
                property,
                client.atoms.INCR,
                &[size_hint],
            )
            .is_ok()
        {
            incr_transfers.insert(
                requestor,
                IncrTransfer {
                    property,
                    data: bytes.clone(),
                    offset: 0,
                    chunk_size: max_chunk,
                },
            );
            return true;
        }
        return false;
    }
    client
        .conn
        .change_property8(PropMode::REPLACE, requestor, property, target, bytes)
        .is_ok()
}

fn intern_atom_cached(client: &X11Client, name: &str) -> Option<Atom> {
    match name {
        "UTF8_STRING" => Some(client.atoms.UTF8_STRING),
        "STRING" => Some(AtomEnum::STRING.into()),
        "text/plain;charset=utf-8" => Some(client.atoms.TEXT_PLAIN_UTF8),
        "text/html" => Some(client.atoms.TEXT_HTML),
        "image/png" => Some(client.atoms.IMAGE_PNG),
        "text/uri-list" => Some(client.atoms.TEXT_URI_LIST),
        "x-special/gnome-copied-files" => Some(client.atoms.GNOME_COPIED_FILES),
        "TARGETS" => Some(client.atoms.TARGETS),
        other => client
            .conn
            .intern_atom(false, other.as_bytes())
            .ok()?
            .reply()
            .ok()
            .map(|r| r.atom),
    }
}

fn wake_daemon() {
    if let Some(daemon) = DAEMON.get().and_then(|o| o.as_ref())
        && let Ok(guard) = daemon.conn_wake.lock()
        && let Some((win, atom)) = *guard
    {
        let _ = x11::with_client(|c| {
            let ev = ClientMessageEvent::new(32, win, atom, [0, 0, 0, 0, 0]);
            let _ = c.conn.send_event(false, win, EventMask::NO_EVENT, ev);
            let _ = c.conn.flush();
            Some(())
        });
    }
}

fn send_clipboard_entries(entries: Vec<(String, Vec<u8>)>) -> bool {
    if let Some(daemon) = ensure_daemon() {
        let (reply_tx, reply_rx) = mpsc::channel();
        if daemon
            .tx
            .send(DaemonCmd::SetClipboard {
                entries,
                reply: reply_tx,
            })
            .is_ok()
        {
            wake_daemon();
            if let Ok(ok) = reply_rx.recv_timeout(Duration::from_millis(500)) {
                return ok;
            }
        }
    }
    false
}

fn x11_convert_selection(selection_name: &str, target_name: &str) -> Option<Vec<u8>> {
    let client = X11Client::connect()?;
    let selection = intern_atom_cached(&client, selection_name)?;
    let target = intern_atom_cached(&client, target_name)?;
    let prop = client.atoms.MIOCLIP_SEL_PROP;
    let screen = client.conn.setup().roots.get(client.screen_num)?;
    let win = client.conn.generate_id().ok()?;
    client
        .conn
        .create_window(
            0,
            win,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .ok()?;
    client
        .conn
        .convert_selection(win, selection, target, prop, CURRENT_TIME)
        .ok()?;
    client.conn.flush().ok()?;

    let deadline = Instant::now() + Duration::from_millis(200);
    let mut incr_mode = false;
    let mut result = Vec::new();
    let mut got_data = false;

    while Instant::now() < deadline {
        match client.conn.poll_for_event() {
            Ok(Some(Event::SelectionNotify(ev))) => {
                if ev.property == 0 {
                    break;
                }
                let Ok(cookie) = client.conn.get_property(
                    true,
                    win,
                    prop,
                    AtomEnum::ANY,
                    0,
                    (MAX_BACKUP_ITEM_BYTES / 4) as u32,
                ) else {
                    break;
                };
                let Ok(reply) = cookie.reply() else {
                    break;
                };
                if reply.type_ == client.atoms.INCR {
                    incr_mode = true;
                    continue;
                }
                if reply.format == 8 || reply.format == 32 {
                    result = reply.value;
                    got_data = true;
                }
                break;
            }
            Ok(Some(Event::PropertyNotify(ev)))
                if incr_mode && ev.atom == prop && ev.state == Property::NEW_VALUE =>
            {
                let Ok(cookie) = client.conn.get_property(
                    true,
                    win,
                    prop,
                    AtomEnum::ANY,
                    0,
                    (MAX_BACKUP_ITEM_BYTES / 4) as u32,
                ) else {
                    break;
                };
                let Ok(reply) = cookie.reply() else {
                    break;
                };
                if reply.value.is_empty() {
                    got_data = true;
                    break;
                }
                if result.len() + reply.value.len() <= MAX_BACKUP_ITEM_BYTES {
                    result.extend_from_slice(&reply.value);
                } else {
                    break;
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => sleep(Duration::from_millis(2)),
            Err(_) => break,
        }
    }

    let _ = client.conn.destroy_window(win);
    let _ = client.conn.flush();
    got_data.then_some(result)
}

fn wl_paste(primary: bool, mime: Option<&str>) -> Option<Vec<u8>> {
    let mut cmd = Command::new("wl-paste");
    cmd.arg("--no-newline");
    if primary {
        cmd.arg("--primary");
    }
    if let Some(m) = mime {
        cmd.args(["--type", m]);
    }
    let output = cmd.stderr(Stdio::null()).output().ok()?;
    output.status.success().then_some(output.stdout)
}

fn wl_copy(mime: Option<&str>, data: &[u8]) -> bool {
    let mut cmd = Command::new("wl-copy");
    if let Some(m) = mime {
        cmd.args(["--type", m]);
    }
    let Ok(mut child) = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(data);
    }
    child.wait().is_ok_and(|s| s.success())
}

fn read_selection_text(selection_name: &str, primary_wayland: bool) -> Option<String> {
    if is_wayland_session()
        && let Some(bytes) = wl_paste(primary_wayland, None)
    {
        return String::from_utf8(bytes).ok();
    }
    for target in ["UTF8_STRING", "text/plain;charset=utf-8", "STRING"] {
        if let Some(bytes) = x11_convert_selection(selection_name, target)
            && !bytes.is_empty()
        {
            return Some(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    if !is_wayland_session()
        && let Some(bytes) = wl_paste(primary_wayland, None)
    {
        return String::from_utf8(bytes).ok();
    }
    None
}

fn read_selection_html(selection_name: &str, primary_wayland: bool) -> Option<String> {
    if is_wayland_session()
        && let Some(bytes) = wl_paste(primary_wayland, Some("text/html"))
    {
        let s = String::from_utf8_lossy(&bytes).into_owned();
        return (!s.trim().is_empty()).then_some(s);
    }
    if let Some(bytes) = x11_convert_selection(selection_name, "text/html") {
        let s = String::from_utf8_lossy(&bytes).into_owned();
        if !s.trim().is_empty() {
            return Some(s);
        }
    }
    None
}

pub fn change_count() -> u32 {
    ensure_selection_watcher();
    CLIPBOARD_SEQ.load(Ordering::Acquire)
}

pub fn primary_change_count() -> u32 {
    ensure_selection_watcher();
    PRIMARY_SEQ.load(Ordering::Acquire)
}

pub(crate) fn bump_primary_seq() -> u32 {
    PRIMARY_SEQ.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
}

pub fn read_text() -> Option<String> {
    read_selection_text("CLIPBOARD", false)
}

pub fn read_html() -> Option<String> {
    read_selection_html("CLIPBOARD", false)
}

pub fn read_primary_text() -> Option<String> {
    read_selection_text("PRIMARY", true)
}

pub fn read_primary_html() -> Option<String> {
    read_selection_html("PRIMARY", true)
}

pub fn write_text(text: &str) -> bool {
    if is_wayland_session() && wl_copy(None, text.as_bytes()) {
        CLIPBOARD_SEQ.fetch_add(1, Ordering::Release);
        return true;
    }
    let bytes = text.as_bytes().to_vec();
    let entries = vec![
        ("UTF8_STRING".to_string(), bytes.clone()),
        ("text/plain;charset=utf-8".to_string(), bytes.clone()),
        ("STRING".to_string(), bytes),
    ];
    if send_clipboard_entries(entries) {
        return true;
    }
    wl_copy(None, text.as_bytes())
}

/// Put transient plain text on the clipboard (delegates to [`write_text`] on Linux).
pub fn write_transient_text(text: &str) -> bool {
    write_text(text)
}

pub fn write_image(_rgba: &[u8], _width: u32, _height: u32, png_bytes: Option<&[u8]>) -> bool {
    let Some(png) = png_bytes.filter(|b| !b.is_empty()) else {
        return false;
    };
    if is_wayland_session() && wl_copy(Some("image/png"), png) {
        CLIPBOARD_SEQ.fetch_add(1, Ordering::Release);
        return true;
    }
    if send_clipboard_entries(vec![("image/png".to_string(), png.to_vec())]) {
        return true;
    }
    wl_copy(Some("image/png"), png)
}

pub fn write_file_drop(paths: &[&Path]) -> bool {
    if paths.is_empty() {
        return false;
    }
    let uri_list = x11::format_uri_list(paths);
    let gnome_files = x11::format_gnome_copied_files(paths);
    if is_wayland_session() && wl_copy(Some("text/uri-list"), uri_list.as_bytes()) {
        CLIPBOARD_SEQ.fetch_add(1, Ordering::Release);
        return true;
    }
    let entries = vec![
        ("text/uri-list".to_string(), uri_list.as_bytes().to_vec()),
        (
            "x-special/gnome-copied-files".to_string(),
            gnome_files.into_bytes(),
        ),
    ];
    if send_clipboard_entries(entries) {
        return true;
    }
    wl_copy(Some("text/uri-list"), uri_list.as_bytes())
}

/// Snapshot of clipboard contents for guarded restore after copy/paste fallback.
pub struct ClipboardBackup {
    entries: Vec<(String, Vec<u8>)>,
}

impl ClipboardBackup {
    pub fn snapshot() -> Option<Self> {
        Self::capture()
    }

    pub fn capture() -> Option<Self> {
        let mut entries = Vec::new();
        for mime in [
            "UTF8_STRING",
            "text/plain;charset=utf-8",
            "text/html",
            "image/png",
            "text/uri-list",
            "x-special/gnome-copied-files",
        ] {
            if let Some(bytes) = if is_wayland_session() {
                let wl_mime = match mime {
                    "UTF8_STRING" => "text/plain;charset=utf-8",
                    other => other,
                };
                wl_paste(false, Some(wl_mime))
            } else {
                x11_convert_selection("CLIPBOARD", mime)
            } && !bytes.is_empty()
                && bytes.len() <= MAX_BACKUP_ITEM_BYTES
            {
                entries.push((mime.to_string(), bytes));
            }
        }
        (!entries.is_empty()).then_some(Self { entries })
    }

    pub fn restore(&self, provoked: Option<&str>) {
        if let Some(expected) = provoked
            && read_text().as_deref() != Some(expected)
        {
            return;
        }
        if is_wayland_session() {
            if let Some((_, bytes)) = self
                .entries
                .iter()
                .find(|(m, _)| m == "UTF8_STRING" || m == "text/plain;charset=utf-8")
            {
                let _ = wl_copy(None, bytes);
                return;
            }
            if let Some((mime, bytes)) = self.entries.first() {
                let _ = wl_copy(Some(mime), bytes);
            }
            return;
        }
        let _ = send_clipboard_entries(self.entries.clone());
    }
}

struct SyntheticGuard;

impl SyntheticGuard {
    fn new() -> Self {
        crate::win::set_synthetic_input(true);
        Self
    }
}

impl Drop for SyntheticGuard {
    fn drop(&mut self) {
        crate::win::set_synthetic_input(false);
    }
}

fn find_keycode_for_keysym(client: &X11Client, target_ks: u32) -> Option<u8> {
    let min_kc = client.conn.setup().min_keycode;
    let max_kc = client.conn.setup().max_keycode;
    let count = max_kc.checked_sub(min_kc)?.checked_add(1)?;
    let reply = client
        .conn
        .get_keyboard_mapping(min_kc, count)
        .ok()?
        .reply()
        .ok()?;
    let per = reply.keysyms_per_keycode as usize;
    if per == 0 {
        return None;
    }
    for (i, chunk) in reply.keysyms.chunks_exact(per).enumerate() {
        if chunk.contains(&target_ks) {
            return Some(min_kc.wrapping_add(i as u8));
        }
    }
    None
}

fn xtest_key(client: &X11Client, keycode: u8, down: bool) {
    use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
    use x11rb::protocol::xtest::ConnectionExt as _;
    let ev_type = if down {
        KEY_PRESS_EVENT
    } else {
        KEY_RELEASE_EVENT
    };
    let _ = client
        .conn
        .xtest_fake_input(ev_type, keycode, 0, 0, 0, 0, 0);
}

pub(crate) fn synthesize_copy(shortcut: CopyShortcut) {
    if matches!(shortcut, CopyShortcut::None | CopyShortcut::Unknown) {
        return;
    }
    let _guard = SyntheticGuard::new();

    // Try X11 XTest first.
    let sent_x11 = x11::with_client(|c| {
        const XK_CONTROL_L: u32 = 0xFFE3;
        const XK_SHIFT_L: u32 = 0xFFE1;
        const XK_C: u32 = 0x0063;
        const XK_INSERT: u32 = 0xFF63;
        let ctrl_kc = find_keycode_for_keysym(c, XK_CONTROL_L)?;
        let (key_kc, shift_kc) = match shortcut {
            CopyShortcut::CtrlC => (find_keycode_for_keysym(c, XK_C)?, None),
            CopyShortcut::CtrlShiftC => (
                find_keycode_for_keysym(c, XK_C)?,
                find_keycode_for_keysym(c, XK_SHIFT_L),
            ),
            CopyShortcut::CtrlInsert => (find_keycode_for_keysym(c, XK_INSERT)?, None),
            CopyShortcut::None | CopyShortcut::Unknown => return None,
        };
        xtest_key(c, ctrl_kc, true);
        if let Some(sk) = shift_kc {
            xtest_key(c, sk, true);
        }
        xtest_key(c, key_kc, true);
        xtest_key(c, key_kc, false);
        if let Some(sk) = shift_kc {
            xtest_key(c, sk, false);
        }
        xtest_key(c, ctrl_kc, false);
        let _ = c.conn.flush();
        Some(())
    })
    .is_some();

    if sent_x11 {
        return;
    }

    // Wayland fallback via `wtype` when available.
    let mut cmd = Command::new("wtype");
    cmd.args(["-M", "ctrl"]);
    if shortcut == CopyShortcut::CtrlShiftC {
        cmd.args(["-M", "shift"]);
    }
    let key_name = match shortcut {
        CopyShortcut::CtrlInsert => "Insert",
        _ => "c",
    };
    cmd.args(["-k", key_name]);
    if shortcut == CopyShortcut::CtrlShiftC {
        cmd.args(["-m", "shift"]);
    }
    cmd.args(["-m", "ctrl"]);
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub(crate) fn capture_via_clipboard(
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
    let before_text = if is_wayland_session() {
        read_text()
    } else {
        None
    };

    synthesize_copy(copy_shortcut);

    let deadline = Instant::now() + Duration::from_millis(220);
    let mut changed = false;
    while Instant::now() < deadline {
        if change_count() != before {
            changed = true;
            break;
        }
        sleep(Duration::from_millis(4));
    }
    if !changed && is_wayland_session() {
        let now_text = read_text();
        if now_text.is_some() && now_text != before_text {
            changed = true;
        }
    }
    if !changed {
        return None;
    }

    let observed_seq = change_count();
    let result = read_text()
        .and_then(|text| crate::capture::text::is_meaningful(&text).then(|| (text, read_html())));

    if result.is_some()
        && change_count() == observed_seq
        && let Some(b) = backup
    {
        b.restore(None);
    }

    result
}
