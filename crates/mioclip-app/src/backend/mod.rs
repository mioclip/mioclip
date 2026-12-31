//! Pure Rust backend owning selection capture, action execution, settings, stats, and subscriptions.

mod api;
pub mod app_icon;
pub mod backup;
mod clipboard_media;
pub mod event_bus;
pub mod extensions;
pub mod iconify;
pub mod install;
mod live;
mod model;
mod notify;
mod preview_deliver;
pub mod protocol;
pub(crate) mod screen_ocr;
#[cfg(any(windows, test))]
pub(crate) mod screens;
pub mod stats;
pub mod store;
pub mod sub_bridge;
#[cfg(test)]
mod tests;
pub(crate) mod tools_layout;
pub mod tutorial;
mod types;
mod ui_streams;
mod window_positions;

use std::sync::{Arc, atomic::Ordering};

use mioclip_core::{Place, win};
use mioclip_runtime::{
    action_runner,
    capture::{self, Message},
    catalog, settings,
    types::*,
};
use nsh_core::prelude::blocking;

pub use api::{AppBackend, LocalBoxFuture};
use clipboard_media::is_gif_file;
pub(crate) use clipboard_media::{
    decode_gif_data_uri, rasterize_image_for_clipboard, stage_gif_for_clipboard,
};
pub use live::LiveBackend;
#[cfg(debug_assertions)]
pub(crate) use live::ensure_live_host_bridge;
#[cfg(test)]
use live::{macos_choose_file_script, parse_filter_extensions};
#[cfg(test)]
use model::clear_and_cancel;
#[cfg(test)]
use model::parse_silent_start_mode;
pub(crate) use model::{
    BarFrame, LayoutSnapshot, MODEL, Model, PopupAnchor, PreparedAction, init_panic_hook,
    init_tracing,
};
use model::{MAX_PENDING_UI_BYTES, MAX_PENDING_UI_ENVELOPES, UI_QUEUE_CV};
use preview_deliver::*;
pub use tutorial::{TutorialProgress, TutorialStage};
pub use types::*;
pub use ui_streams::UiStreamEvent;
pub(crate) use ui_streams::revoke_extension_uis;
use ui_streams::*;
pub use window_positions::RememberedWindowBounds;
#[cfg(test)]
use window_positions::save_window_positions;
use window_positions::{
    MAX_WINDOW_POSITIONS, enqueue_save_window_positions, load_window_positions,
};
