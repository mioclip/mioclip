//! Abstract controller interface (`AppBackend`) decoupling UI from OS hooks and I/O.

use std::{future::Future, pin::Pin};

use super::{
    AppSnapshot, BackupPreview, BackupRestoreReport, BackupSummary, BatchUpdatePreview,
    BatchUpdateResult, CloudSyncPublicConfig, CloudTestReport, CloudUploadReport,
    ExtensionSourceView, InstallPreview, RememberedWindowBounds, SaveCloudSyncInput, StoreCatalog,
    StoreInstallResult, StoreSourceProbeResult, SubProbePreview, SyncResult, UiStreamEvent,
    UsageReport, types::*,
};

pub type LocalBoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Abstract controller interface separating UI logic from Win32 hooks and filesystem/network state.
pub trait AppBackend: Send + Sync + 'static {
    fn snapshot(&self) -> AppSnapshot;
    fn change(&self, key: &str, value: &str, enabled: bool) -> String;
    fn trigger(&self) -> bool;
    /// Toggles the global-hotkey horizontal Tools Bar at the cursor position.
    fn trigger_tools_bar(&self) -> bool {
        false
    }
    /// Triggers the action bar directly on the current clipboard text at the cursor position.
    fn trigger_clipboard_bar(&self) -> bool {
        false
    }
    fn poll(&self) -> String;
    fn dismiss(&self);
    /// Dismiss the active overlay card unless a newer action-bar `Show` event
    /// is already queued (e.g. `mioclip.triggerActions()` followed by `mioclip.closeUI()`).
    /// Returns `true` when the overlay window should be closed.
    fn dismiss_overlay_card(&self) -> bool {
        self.dismiss();
        true
    }
    /// Close the transient selection bar without cancelling an active streaming result/card.
    fn dismiss_bar_keep_stream(&self, bubble_id: u64) {
        let _ = bubble_id;
        self.dismiss();
    }
    /// Cancel an active card/panel stream and discard its queued patches.
    fn cancel_ui_stream(&self, _bubble_id: u64) {}
    /// Abort the currently running async action, if any.
    fn cancel_running(&self) {}
    /// Current mouse cursor position in the active toolbar's logical DIP space.
    /// Returns `None` in headless tests or unsupported platforms.
    fn cursor_pos_dip(&self) -> Option<(f32, f32)> {
        None
    }
    /// Logical DIP work area `[left, top, right, bottom]` of the monitor containing the cursor.
    fn cursor_work_area_dip(&self) -> Option<[f32; 4]> {
        None
    }
    /// Configure X11 hints and target position on the hidden overlay window before re-showing.
    fn prepare_overlay_show(&self, _x: f32, _y: f32, _w: f32, _h: f32) {}
    /// Position the native floating action bar window (used on Linux X11 where GTK 4 lacks window positioning).
    fn position_overlay(&self, _x: f32, _y: f32, _w: f32, _h: f32) {}
    /// Publish the visible bounding box `[left, top, right, bottom]` (in DIP) of the floating
    /// overlay window so clicks in transparent padding pass through and dismiss the bar.
    fn set_overlay_visual_rect(&self, _rect: Option<[f32; 4]>) {}
    /// Whether macOS Accessibility permission is currently missing (always `false` off macOS).
    fn needs_accessibility_permission(&self) -> bool {
        false
    }
    /// Open OS Accessibility settings (and prompt the system trust dialog on macOS).
    fn open_accessibility_settings(&self) -> bool {
        false
    }
    /// Update the active interactive onboarding wizard stage (virtual sandbox, never mutates prefs).
    fn set_tutorial_stage(&self, _stage: super::TutorialStage) {}
    /// Reset progress and virtual clipboard for a fresh onboarding run.
    fn reset_tutorial_session(&self) {}
    /// Snapshot of interactive onboarding exercise completion progress.
    fn tutorial_progress(&self) -> super::TutorialProgress {
        super::TutorialProgress::default()
    }
    /// Summon the virtual demo Tools Bar immediately (trackpad / keyboard-accessible preview).
    fn trigger_tutorial_tools_bar(&self) -> bool {
        false
    }
    /// Best-effort detection of whether a mouse with a middle button is currently attached.
    fn has_middle_button_mouse(&self) -> bool {
        true
    }
    /// Read manifest and text script files for an extension bundle.
    fn extension_source(&self, _id: &str) -> Result<ExtensionSourceView, String> {
        Err("不支持查看源码".into())
    }
    /// Open a specific non-builtin extension's directory in the OS file manager.
    fn open_extension_folder(&self, _id: &str) -> Result<(), String> {
        Err("不支持打开扩展目录".into())
    }
    /// Path to the active bounded diagnostic log file.
    fn diagnostic_log_path(&self) -> String {
        String::new()
    }
    /// Read a filtered tail window of the diagnostic log file.
    fn read_diagnostic_log(
        &self,
        _max_bytes: usize,
        _min_level: Option<&str>,
        _scope: Option<&str>,
        _query: Option<&str>,
    ) -> Result<mioclip_core::diag_log::DiagnosticLogPage, String> {
        Ok(mioclip_core::diag_log::DiagnosticLogPage {
            path: String::new(),
            total_bytes: 0,
            loaded_bytes: 0,
            start_offset: 0,
            has_more: false,
            truncated_by_line_cap: false,
            lines: Vec::new(),
        })
    }
    /// Clear the diagnostic log file cleanly (closing open handles first).
    fn clear_diagnostic_log(&self) -> Result<(), String> {
        Ok(())
    }
    /// Monotonic revision counter bumped whenever the diagnostic log changes.
    fn diagnostic_log_revision(&self) -> u64 {
        mioclip_core::diag_log::log_revision()
    }
    /// Open the diagnostic log file (or its parent folder) with the system handler.
    fn open_diagnostic_log(&self) -> Result<(), String> {
        Ok(())
    }
    /// Whether a non-empty previous-session rotated diagnostic log exists.
    fn has_previous_diagnostic_log(&self) -> bool {
        false
    }
    /// Read a filtered tail window of the previous-session diagnostic log file.
    fn read_previous_diagnostic_log(
        &self,
        _max_bytes: usize,
        _min_level: Option<&str>,
        _scope: Option<&str>,
        _query: Option<&str>,
    ) -> Result<mioclip_core::diag_log::DiagnosticLogPage, String> {
        Ok(mioclip_core::diag_log::DiagnosticLogPage {
            path: String::new(),
            total_bytes: 0,
            loaded_bytes: 0,
            start_offset: 0,
            has_more: false,
            truncated_by_line_cap: false,
            lines: Vec::new(),
        })
    }
    /// Remove the previous-session diagnostic log file.
    fn clear_previous_diagnostic_log(&self) -> Result<(), String> {
        Ok(())
    }
    /// Open the previous-session diagnostic log file (or its parent folder) with the system handler.
    fn open_previous_diagnostic_log(&self) -> Result<(), String> {
        Ok(())
    }
    /// Statelessly dispatches a declarative card UI event back into its owning extension.
    fn dispatch_ui_event(
        &self,
        _bubble_id: u64,
        _view_id: mioclip_exec::ui::ViewId,
        _generation: u64,
        _source_key: Option<String>,
        _event: mioclip_exec::ui::UiEventPayload,
    ) -> async_channel::Receiver<UiStreamEvent> {
        let (_tx, rx) = async_channel::bounded(1);
        rx
    }
    /// Statelessly opens an extension's custom declarative settings UI (`exports.settingsUI`).
    fn open_extension_settings_ui(
        &self,
        _ext_id: &str,
        _session_id: u64,
    ) -> async_channel::Receiver<UiStreamEvent> {
        let (_tx, rx) = async_channel::bounded(1);
        rx
    }
    /// Statelessly reloads an extension's custom settings UI onto an existing `(view_id, generation)`.
    fn reload_extension_settings_ui(
        &self,
        ext_id: &str,
        session_id: u64,
        _view_id: mioclip_exec::ui::ViewId,
        _generation: u64,
    ) -> async_channel::Receiver<UiStreamEvent> {
        self.open_extension_settings_ui(ext_id, session_id)
    }
    /// Statelessly dispatches an interaction event to an extension's custom settings UI.
    fn dispatch_extension_settings_event(
        &self,
        _ext_id: &str,
        _session_id: u64,
        _view_id: mioclip_exec::ui::ViewId,
        _generation: u64,
        _event: mioclip_exec::ui::UiEventPayload,
    ) -> async_channel::Receiver<UiStreamEvent> {
        let (_tx, rx) = async_channel::bounded(1);
        rx
    }
    /// Drains one queued typed `UiEnvelope` from the bounded live channel (non-blocking).
    fn take_next_ui_envelope(&self) -> Option<mioclip_exec::ui::UiEnvelope> {
        None
    }
    /// Speaks `text` via the OS native TTS engine (toggle off if already playing same clip).
    fn speak_text(&self, _text: &str, _lang: Option<&str>) -> Result<(), String> {
        Ok(())
    }
    /// Downloads and plays an online audio clip (`http`/`https`).
    fn play_audio_url(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
    /// Opens an external URL in the default browser.
    fn open_external_url(&self, _url: &str) -> bool {
        true
    }
    /// Marks a detached/pinned card bubble as alive or closed so live windows are never LRU-evicted.
    fn set_ui_pinned_alive(&self, _bubble_id: u64, _alive: bool) {}
    /// Returns the owning extension ID for an active declarative card bubble.
    fn ui_extension_id(&self, _bubble_id: u64) -> Option<String> {
        None
    }
    /// Resolves the effective popup window position mode for a detached/panel window.
    fn effective_window_position_mode(
        &self,
        _bubble_id: u64,
        window: &mioclip_exec::BubbleWindowOpts,
    ) -> mioclip_ext::WindowPositionMode {
        window.resolve_position_mode(None, false, None)
    }
    /// Returns the last saved visual `(x, y, w?, h?)` DIP bounds for a remembered panel window.
    fn remembered_window_bounds(
        &self,
        _bubble_id: u64,
        _slot_key: &str,
    ) -> Option<RememberedWindowBounds> {
        None
    }
    /// Persists the visual `(x, y, w?, h?)` DIP bounds for a remembered panel window locally.
    fn save_remembered_window_bounds(
        &self,
        _bubble_id: u64,
        _slot_key: &str,
        _bounds: RememberedWindowBounds,
    ) {
    }
    /// Returns the last saved visual top-left `(x, y)` DIP coordinates for a remembered panel window.
    fn remembered_window_pos(&self, bubble_id: u64, slot_key: &str) -> Option<(f32, f32)> {
        self.remembered_window_bounds(bubble_id, slot_key)
            .map(|b| (b.x, b.y))
    }
    /// Persists the visual top-left `(x, y)` DIP coordinates for a remembered panel window locally.
    fn save_remembered_window_pos(&self, bubble_id: u64, slot_key: &str, x: f32, y: f32) {
        self.save_remembered_window_bounds(
            bubble_id,
            slot_key,
            RememberedWindowBounds {
                x,
                y,
                w: None,
                h: None,
            },
        );
    }
    /// Duplicate a non-builtin extension bundle with a new identifier.
    fn duplicate_extension(&self, _id: &str) -> Result<String, String> {
        Err("不支持复制扩展".into())
    }
    fn copy_text(&self, text: &str) -> bool {
        let _ = text;
        true
    }
    fn copy_image(
        &self,
        svg: Option<&str>,
        data_uri: Option<&str>,
        file_path: Option<&str>,
        size: Option<(f32, f32)>,
    ) -> bool {
        let _ = (svg, data_uri, file_path, size);
        false
    }
    fn paste_text(&self, text: &str) -> bool {
        let _ = text;
        true
    }
    fn run(&self, revision: u32, index: u32) -> String;
    fn run_async(&self, revision: u32, index: u32) -> LocalBoxFuture<'static, String> {
        let outcome = self.run(revision, index);
        Box::pin(async move { outcome })
    }
    fn wait_event(&self) -> LocalBoxFuture<'static, Result<String, String>>;
    fn open_folder(&self) -> bool;
    fn running_apps(&self, all: bool) -> Vec<String>;
    fn take_launch_args(&self) -> Vec<String>;
    fn trim_memory(&self);
    fn usage_stats(&self, range: &str) -> UsageReport;
    fn pick_file_path(&self, filters: String) -> LocalBoxFuture<'static, String>;
    fn prepare_install(
        &self,
        kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<InstallPreview, String>>;
    fn finish_install(
        &self,
        ticket: String,
        confirm: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>>;
    fn prepare_update_all(&self) -> LocalBoxFuture<'static, Result<BatchUpdatePreview, String>>;
    fn finish_update_all(
        &self,
        ticket: String,
        confirm: bool,
        selected_ids: Vec<String>,
    ) -> LocalBoxFuture<'static, Result<BatchUpdateResult, String>>;
    fn uninstall_extension(&self, id: String) -> LocalBoxFuture<'static, Result<(), String>>;
    fn fetch_store_catalog(
        &self,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<StoreCatalog, String>> {
        let _ = force;
        Box::pin(async { Ok(StoreCatalog::default()) })
    }
    fn save_store_source(
        &self,
        _id: Option<String>,
        _name: String,
        _url: String,
        _enabled: Option<bool>,
    ) -> Result<String, String> {
        Err("不支持管理商店源".into())
    }
    fn toggle_store_source(&self, _id: String, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
    fn delete_store_source(&self, _id: String) -> Result<(), String> {
        Ok(())
    }
    fn probe_store_source(
        &self,
        _url: String,
    ) -> LocalBoxFuture<'static, Result<StoreSourceProbeResult, String>> {
        Box::pin(async {
            Ok(StoreSourceProbeResult {
                item_count: 0,
                suggested_name: None,
            })
        })
    }
    fn install_store_extension(
        &self,
        download_url: String,
        expected_id: String,
    ) -> LocalBoxFuture<'static, Result<StoreInstallResult, String>> {
        let _ = (download_url, expected_id);
        Box::pin(async { Err("Not supported".into()) })
    }
    fn probe_subscription(
        &self,
        kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<SubProbePreview, String>>;
    fn confirm_subscription(&self, ticket: String, selected_json: String, confirm: bool) -> String;
    fn sync_subscriptions(
        &self,
        id: String,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<SyncResult, String>>;
    fn mutate_subscription(
        &self,
        action: String,
        id: String,
        value: String,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>>;
    fn pick_save_backup_path(&self, default_name: String) -> LocalBoxFuture<'static, String> {
        let _ = default_name;
        Box::pin(async { String::new() })
    }
    fn export_local_backup(
        &self,
        path: String,
        include_secrets: bool,
    ) -> LocalBoxFuture<'static, Result<BackupSummary, String>> {
        let _ = (path, include_secrets);
        Box::pin(async { Err("Not supported".into()) })
    }
    fn inspect_local_backup(
        &self,
        path: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        let _ = path;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn restore_local_backup(
        &self,
        path: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        let _ = path;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn load_cloud_sync_config(&self) -> CloudSyncPublicConfig {
        CloudSyncPublicConfig {
            active_provider: "webdav".into(),
            webdav: WebDavPublicConfig {
                remote_dir: "/MioClip".into(),
                include_secrets: true,
                ..Default::default()
            },
            s3: S3PublicConfig {
                region: "auto".into(),
                prefix: "mioclip".into(),
                path_style: true,
                include_secrets: true,
                ..Default::default()
            },
        }
    }
    fn save_cloud_sync_config(
        &self,
        input: SaveCloudSyncInput,
    ) -> LocalBoxFuture<'static, Result<CloudSyncPublicConfig, String>> {
        let _ = input;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn test_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudTestReport, String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn upload_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudUploadReport, String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn inspect_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn restore_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn clear_cloud_sync(&self, provider: String) -> LocalBoxFuture<'static, Result<(), String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn open_data_dir(&self) -> Result<(), String> {
        Ok(())
    }
    fn extension_data_bytes(&self, id: &str) -> u64 {
        let _ = id;
        0
    }
    fn clear_extension_data(&self, id: &str) -> Result<u64, String> {
        let _ = id;
        Ok(0)
    }
    fn extension_local_data_bytes(&self, id: &str) -> u64 {
        let _ = id;
        0
    }
    fn clear_extension_local_data(&self, id: &str) -> Result<u64, String> {
        let _ = id;
        Ok(0)
    }
    fn foreground_hwnd(&self) -> isize {
        0
    }
    fn run_extension_command(&self, _ext_id: &str, _command_id: &str, _target_hwnd: isize) -> bool {
        false
    }
    fn ui_command_id(&self, _bubble_id: u64) -> Option<String> {
        None
    }
    fn take_next_host_notify(&self) -> Option<(String, serde_json::Value)> {
        None
    }
}
