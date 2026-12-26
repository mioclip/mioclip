use std::collections::HashSet;

use windows::Win32::Foundation::HWND;

use super::window_title;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningApp {
    pub process_name: String,
    pub window_title: String,
}

pub const SYSTEM_PROCESSES: &[&str] = &[
    "",
    "[system process]",
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "dwm.exe",
    "conhost.exe",
    "ctfmon.exe",
    "runtimebroker.exe",
    "searchindexer.exe",
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "textinputhost.exe",
    "securityhealthservice.exe",
    "smartscreen.exe",
    "wmpnetwk.exe",
    "spoolsv.exe",
    "msmpeng.exe",
    "audiodg.exe",
    "dashost.exe",
    "mioclip.exe",
    "dllhost.exe",
    "wmiprvse.exe",
    "systemsettings.exe",
    "applicationframehost.exe",
];

static SYSTEM_PROCESS_SET: std::sync::LazyLock<HashSet<&'static str>> =
    std::sync::LazyLock::new(|| SYSTEM_PROCESSES.iter().copied().collect());

#[inline]
fn is_system_proc(name: &str) -> bool {
    let p = name.trim().to_ascii_lowercase();
    SYSTEM_PROCESS_SET.contains(p.as_str())
}

/// Enumerate running desktop applications using ToolHelp32 process snapshot & window enumeration.
/// If `include_all` is false, only returns applications with visible window titles.
pub fn enumerate_running_gui_apps(include_all: bool) -> Vec<RunningApp> {
    use std::collections::HashMap;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    let mut pid_to_title = HashMap::<u32, String>::new();

    // 1. Gather visible or top-level window titles mapped to PID
    unsafe extern "system" fn enum_win_proc(
        hwnd: HWND,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> windows::core::BOOL {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if lparam.0 == 0 {
                return true.into();
            }
            let map_ref = unsafe { &mut *(lparam.0 as *mut HashMap<u32, String>) };

            let mut pid: u32 = 0;
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                    hwnd,
                    Some(&mut pid),
                );
            };
            if pid == 0 {
                return true.into();
            }

            let title = window_title(hwnd);
            if !title.is_empty()
                && title != "Program Manager"
                && title != "Windows 输入体验"
                && title != "Windows Input Experience"
            {
                // Prefer longer / more informative titles for the same PID
                map_ref
                    .entry(pid)
                    .and_modify(|existing| {
                        if title.len() > existing.len() {
                            *existing = title.clone();
                        }
                    })
                    .or_insert(title);
            }

            true.into()
        }))
        .unwrap_or_else(|_| true.into())
    }

    let _ = unsafe {
        windows::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(enum_win_proc),
            windows::Win32::Foundation::LPARAM(&mut pid_to_title as *mut _ as isize),
        )
    };

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    let mut apps_map = HashMap::<String, RunningApp>::new();

    if let Ok(handle) = snapshot {
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        if unsafe { Process32FirstW(handle, &mut entry) }.is_ok() {
            loop {
                let null_pos = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe_name = String::from_utf16_lossy(&entry.szExeFile[..null_pos])
                    .trim()
                    .to_ascii_lowercase();

                if !is_system_proc(&exe_name) {
                    let title = pid_to_title
                        .remove(&entry.th32ProcessID)
                        .unwrap_or_default();
                    if include_all || !title.is_empty() {
                        apps_map
                            .entry(exe_name.clone())
                            .and_modify(|existing| {
                                if existing.window_title.is_empty() && !title.is_empty() {
                                    existing.window_title = title.clone();
                                }
                            })
                            .or_insert_with(|| RunningApp {
                                process_name: exe_name,
                                window_title: title,
                            });
                    }
                }

                if unsafe { Process32NextW(handle, &mut entry) }.is_err() {
                    break;
                }
            }
        }
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(handle) };
    }

    let mut list: Vec<RunningApp> = apps_map.into_values().collect();
    // Sort: apps with window titles first, then alphabetically
    list.sort_by(|a, b| {
        let a_has_title = !a.window_title.is_empty();
        let b_has_title = !b.window_title.is_empty();
        match (a_has_title, b_has_title) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.process_name.cmp(&b.process_name),
        }
    });

    list
}
