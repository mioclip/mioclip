//! Pure Rust NSH UI layer matching MioClip's TSX components 1:1.

use std::rc::Rc;

/// Shared callback signature for notifying the backend of setting/rule changes.
pub type ChangeCallback = Rc<dyn Fn(&str, &str, bool)>;

pub mod about;
pub mod action_bar;
pub mod backup;
pub mod card_view;
pub mod controls;
pub mod diagnostic_log_modal;
pub mod extensions;
pub mod icon_picker;
pub mod icons;
pub mod installer;
pub mod overview;
pub mod preferences;
pub mod rule_subscriptions;
pub mod rules;
pub mod shell;
pub mod shortcut_dialog;
pub mod sidebar;
pub mod startup_hud;
pub mod statistics;
pub mod surface;
#[cfg(debug_assertions)]
pub mod test_scenes;
pub mod theme;
pub mod update_card;
