//! Pure Rust backend owning selection capture, action execution, settings, stats, and subscriptions.

mod api;
pub mod backup;
mod card_streams;
mod clipboard_media;
pub mod extensions;
pub mod iconify;
pub mod install;
mod live;
mod model;
mod preview_deliver;
pub mod protocol;
#[cfg(any(windows, test))]
pub(crate) mod screens;
pub mod stats;
pub mod store;
pub mod sub_bridge;
#[cfg(test)]
mod tests;
mod types;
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
pub use card_streams::CardStreamEvent;
pub(crate) use card_streams::revoke_extension_cards;
use card_streams::*;
use clipboard_media::is_gif_file;
pub(crate) use clipboard_media::{
    decode_gif_data_uri, rasterize_image_for_clipboard, stage_gif_for_clipboard,
};
pub use live::LiveBackend;
#[cfg(test)]
use live::{macos_choose_file_script, parse_filter_extensions};
#[cfg(test)]
use model::clear_and_cancel;
pub(crate) use model::{
    BarFrame, LayoutSnapshot, MODEL, Model, PopupAnchor, PreparedAction, init_panic_hook,
    init_tracing,
};
use model::{MAX_PENDING_UI_BYTES, MAX_PENDING_UI_ENVELOPES, UI_QUEUE_CV};
use preview_deliver::*;
pub use types::*;
pub use window_positions::RememberedWindowBounds;
use window_positions::{MAX_WINDOW_POSITIONS, load_window_positions, save_window_positions};
