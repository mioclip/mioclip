use crate::Invocation;
use mioclip_ext::keycombo::Modifiers;
use std::collections::HashMap;

pub(super) static TEST_CLIPBOARD_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn test_inv<'a>(
    full: &'a str,
    matched: &'a str,
    options: &'a HashMap<String, String>,
) -> Invocation<'a> {
    Invocation {
        full_text: full,
        matched,
        html: None,
        markdown: None,
        options,
        boolean_options: None,
        number_options: None,
        item: None,
        modifiers: Modifiers::default(),
        can_paste: true,
        can_cut: true,
        app_name: "test",
        process: "test.exe",
        copy_shortcut: Default::default(),
        paste_shortcut: Default::default(),
        paste_settle_ms: None,
    }
}

#[path = "tests_core.rs"]
mod core;
#[path = "tests_net_ui.rs"]
mod net_ui;
