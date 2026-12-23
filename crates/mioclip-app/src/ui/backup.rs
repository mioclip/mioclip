//! Apple HIG Backup & Cloud Sync settings section (Local `.zip` + WebDAV + S3 SigV4).

use std::rc::Rc;

use nsh_base::{button, theme};
use nsh_core::{
    element::{file_dialog, input},
    prelude::*,
};

use crate::{
    backend::{
        AppBackend, BackupPreview, CloudSyncPublicConfig, SaveCloudSyncInput,
        backup::archive::{default_backup_filename, format_utc_timestamps},
    },
    i18n::{t_owned, tr},
    ui::{
        controls::{SegmentedOption, apple_segmented, apple_switch, modal_dialog},
        icons::IconName,
        surface::{apple_card_spaced, style_input_surface, text_muted, text_primary},
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusBanner {
    is_error: bool,
    message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingRestore {
    preview: BackupPreview,
    local_path: Option<String>,
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn format_sync_time(ms: u64) -> String {
    if ms == 0 {
        return t_owned("未同步").to_string();
    }
    let (iso, _) = format_utc_timestamps(ms);
    iso.replace('T', " ").trim_end_matches('Z').to_owned()
}

pub fn backup_sync_section(
    backend: Rc<dyn AppBackend>,
    on_refresh_snapshot: Rc<dyn Fn()>,
    initial_provider: u8,
    on_change: crate::ui::ChangeCallback,
) -> impl IntoElement {
    let initial: CloudSyncPublicConfig = backend.load_cloud_sync_config();
    let owner = Owner::current();

    // Local backup state
    let local_include_secrets = signal(false);
    let local_busy = signal(false);
    let local_status = signal(None::<StatusBanner>);

    // Cloud sync state (persisted as integer enum in local/locals.json)
    let provider = signal(SharedString::from(
        mioclip_runtime::settings::CloudProvider::from_u8(initial_provider)
            .unwrap_or_default()
            .as_str(),
    ));
    let cloud_busy = signal(false);
    let cloud_status = signal(None::<StatusBanner>);

    // WebDAV fields
    let wd_url = signal(initial.webdav.server_url);
    let wd_dir = signal(initial.webdav.remote_dir);
    let wd_user = signal(initial.webdav.username);
    let wd_pass = signal(String::new());
    let wd_has_pass = signal(initial.webdav.has_password);
    let wd_include_secrets = signal(initial.webdav.include_secrets);
    let wd_last_sync = signal(initial.webdav.last_synced_at_ms);
    let wd_last_bytes = signal(initial.webdav.last_remote_bytes);

    // S3 fields
    let s3_endpoint = signal(initial.s3.endpoint);
    let s3_region = signal(initial.s3.region);
    let s3_bucket = signal(initial.s3.bucket);
    let s3_prefix = signal(initial.s3.prefix);
    let s3_ak = signal(initial.s3.access_key_id);
    let s3_sk = signal(String::new());
    let s3_has_sk = signal(initial.s3.has_secret_key);
    let s3_path_style = signal(initial.s3.path_style);
    let s3_include_secrets = signal(initial.s3.include_secrets);
    let s3_last_sync = signal(initial.s3.last_synced_at_ms);
    let s3_last_bytes = signal(initial.s3.last_remote_bytes);

    // Confirmation modals
    let pending_restore = signal(None::<PendingRestore>);
    let restore_running = signal(false);
    let clear_modal_open = signal(false);
    let clear_running = signal(false);

    let build_input = move || SaveCloudSyncInput {
        active_provider: provider.get_untracked().to_string(),
        webdav_server_url: wd_url.get_untracked(),
        webdav_remote_dir: wd_dir.get_untracked(),
        webdav_username: wd_user.get_untracked(),
        webdav_password: wd_pass.get_untracked(),
        webdav_include_secrets: wd_include_secrets.get_untracked(),
        s3_endpoint: s3_endpoint.get_untracked(),
        s3_region: s3_region.get_untracked(),
        s3_bucket: s3_bucket.get_untracked(),
        s3_prefix: s3_prefix.get_untracked(),
        s3_access_key_id: s3_ak.get_untracked(),
        s3_secret_access_key: s3_sk.get_untracked(),
        s3_path_style: s3_path_style.get_untracked(),
        s3_include_secrets: s3_include_secrets.get_untracked(),
    };

    let apply_public_cfg = move |cfg: CloudSyncPublicConfig| {
        let _ = wd_dir.try_set(cfg.webdav.remote_dir);
        let _ = wd_has_pass.try_set(cfg.webdav.has_password);
        let _ = wd_pass.try_set(String::new());
        let _ = wd_last_sync.try_set(cfg.webdav.last_synced_at_ms);
        let _ = wd_last_bytes.try_set(cfg.webdav.last_remote_bytes);
        let _ = s3_region.try_set(cfg.s3.region);
        let _ = s3_prefix.try_set(cfg.s3.prefix);
        let _ = s3_has_sk.try_set(cfg.s3.has_secret_key);
        let _ = s3_sk.try_set(String::new());
        let _ = s3_last_sync.try_set(cfg.s3.last_synced_at_ms);
        let _ = s3_last_bytes.try_set(cfg.s3.last_remote_bytes);
    };

    // Local export action (native folder picker; falls back to save path in headless tests)
    let b_export = backend.clone();
    let on_export = Rc::new(move || {
        if local_busy.get_untracked() {
            return;
        }
        let b = b_export.clone();
        let include = local_include_secrets.get_untracked();
        local_busy.set(true);
        local_status.set(None);
        owner.run(|| {
            spawn(async move {
                let fname = default_backup_filename();
                let target = match file_dialog().open_folder().await {
                    Ok(Some(dir)) => dir.join(&fname).to_string_lossy().into_owned(),
                    Ok(None) => {
                        let _ = local_busy.try_set(false);
                        return;
                    }
                    Err(_) => b.pick_save_backup_path(fname).await,
                };
                if target.trim().is_empty() {
                    let _ = local_busy.try_set(false);
                    return;
                }
                match b.export_local_backup(target, include).await {
                    Ok(summary) => {
                        let saved_name = summary
                            .saved_path
                            .as_deref()
                            .and_then(|p| std::path::Path::new(p).file_name())
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let msg = if saved_name.is_empty() {
                            format!(
                                "{} · {}",
                                tr("备份已导出", "Backup exported"),
                                format_bytes(summary.bytes),
                            )
                        } else {
                            format!(
                                "{} · {} ({})",
                                tr("备份已导出", "Backup exported"),
                                saved_name,
                                format_bytes(summary.bytes),
                            )
                        };
                        let _ = local_status.try_set(Some(StatusBanner {
                            is_error: false,
                            message: msg,
                        }));
                    }
                    Err(e) => {
                        let _ = local_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                    }
                }
                let _ = local_busy.try_set(false);
            });
        });
    });

    // Local import (pick + inspect -> open confirm dialog)
    let b_import = backend.clone();
    let on_import = Rc::new(move || {
        if local_busy.get_untracked() {
            return;
        }
        let b = b_import.clone();
        local_busy.set(true);
        local_status.set(None);
        owner.run(|| {
            spawn(async move {
                let path = b.pick_file_path("[\"zip\"]".to_owned()).await;
                if path.trim().is_empty() {
                    let _ = local_busy.try_set(false);
                    return;
                }
                match b.inspect_local_backup(path.clone()).await {
                    Ok(preview) => {
                        let _ = pending_restore.try_set(Some(PendingRestore {
                            preview,
                            local_path: Some(path),
                        }));
                    }
                    Err(e) => {
                        let _ = local_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                    }
                }
                let _ = local_busy.try_set(false);
            });
        });
    });

    // Open data folder in default file manager (detached thread, non-blocking)
    let b_open_dir = backend.clone();
    let on_open_dir = Rc::new(move || {
        if let Err(e) = b_open_dir.open_data_dir() {
            let _ = local_status.try_set(Some(StatusBanner {
                is_error: true,
                message: e,
            }));
        }
    });

    // Cloud save helper
    let b_save = backend.clone();
    let on_save_cloud = Rc::new(move || {
        if cloud_busy.get_untracked() {
            return;
        }
        let b = b_save.clone();
        let input = build_input();
        cloud_busy.set(true);
        cloud_status.set(None);
        owner.run(|| {
            spawn(async move {
                match b.save_cloud_sync_config(input).await {
                    Ok(cfg) => {
                        apply_public_cfg(cfg);
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: false,
                            message: t_owned("配置已保存").to_string(),
                        }));
                    }
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                    }
                }
                let _ = cloud_busy.try_set(false);
            });
        });
    });

    // Cloud test (auto-saves draft first)
    let b_test = backend.clone();
    let on_test_cloud = Rc::new(move || {
        if cloud_busy.get_untracked() {
            return;
        }
        let b = b_test.clone();
        let input = build_input();
        let prov = input.active_provider.clone();
        cloud_busy.set(true);
        cloud_status.set(None);
        owner.run(|| {
            spawn(async move {
                match b.save_cloud_sync_config(input).await {
                    Ok(cfg) => apply_public_cfg(cfg),
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                        let _ = cloud_busy.try_set(false);
                        return;
                    }
                }
                match b.test_cloud_sync(prov.clone()).await {
                    Ok(report) => {
                        if let Some(bytes) = report.remote_bytes {
                            if prov == "s3" {
                                let _ = s3_last_bytes.try_set(Some(bytes));
                            } else {
                                let _ = wd_last_bytes.try_set(Some(bytes));
                            }
                        } else if !report.remote_exists {
                            if prov == "s3" {
                                let _ = s3_last_bytes.try_set(None);
                            } else {
                                let _ = wd_last_bytes.try_set(None);
                            }
                        }
                        let msg = if let Some(bytes) = report.remote_bytes {
                            format!("{} ({})", report.message, format_bytes(bytes))
                        } else {
                            report.message
                        };
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: false,
                            message: msg,
                        }));
                    }
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                    }
                }
                let _ = cloud_busy.try_set(false);
            });
        });
    });

    // Cloud upload (auto-saves draft first)
    let b_upload = backend.clone();
    let on_upload_cloud = Rc::new(move || {
        if cloud_busy.get_untracked() {
            return;
        }
        let b = b_upload.clone();
        let input = build_input();
        let prov = input.active_provider.clone();
        cloud_busy.set(true);
        cloud_status.set(None);
        owner.run(|| {
            spawn(async move {
                match b.save_cloud_sync_config(input).await {
                    Ok(cfg) => apply_public_cfg(cfg),
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                        let _ = cloud_busy.try_set(false);
                        return;
                    }
                }
                match b.upload_cloud_sync(prov.clone()).await {
                    Ok(rep) => {
                        if prov == "s3" {
                            let _ = s3_last_sync.try_set(rep.synced_at_ms);
                            let _ = s3_last_bytes.try_set(Some(rep.summary.bytes));
                        } else {
                            let _ = wd_last_sync.try_set(rep.synced_at_ms);
                            let _ = wd_last_bytes.try_set(Some(rep.summary.bytes));
                        }
                        let msg = format!(
                            "{} · {} ({} {}, {} {})",
                            tr("已上传至云端", "Uploaded to cloud"),
                            format_bytes(rep.summary.bytes),
                            rep.summary.extension_count,
                            tr("扩展", "extensions"),
                            rep.summary.rule_count,
                            tr("规则", "rules"),
                        );
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: false,
                            message: msg,
                        }));
                    }
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                    }
                }
                let _ = cloud_busy.try_set(false);
            });
        });
    });

    // Cloud inspect -> open confirm dialog
    let b_restore_open = backend.clone();
    let on_inspect_cloud = Rc::new(move || {
        if cloud_busy.get_untracked() {
            return;
        }
        let b = b_restore_open.clone();
        let input = build_input();
        let prov = input.active_provider.clone();
        cloud_busy.set(true);
        cloud_status.set(None);
        owner.run(|| {
            spawn(async move {
                match b.save_cloud_sync_config(input).await {
                    Ok(cfg) => apply_public_cfg(cfg),
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                        let _ = cloud_busy.try_set(false);
                        return;
                    }
                }
                match b.inspect_cloud_sync(prov).await {
                    Ok(preview) => {
                        let _ = pending_restore.try_set(Some(PendingRestore {
                            preview,
                            local_path: None,
                        }));
                    }
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                    }
                }
                let _ = cloud_busy.try_set(false);
            });
        });
    });

    // Confirm restore (local or cloud)
    let b_confirm_restore = backend.clone();
    let refresh_after_restore = on_refresh_snapshot;
    let on_confirm_restore = Rc::new(move || {
        if restore_running.get_untracked() {
            return;
        }
        let Some(pending) = pending_restore.get_untracked() else {
            return;
        };
        let b = b_confirm_restore.clone();
        let refresh = refresh_after_restore.clone();
        restore_running.set(true);
        owner.run(|| {
            spawn(async move {
                let res = match pending.local_path {
                    Some(path) => b.restore_local_backup(path).await,
                    None => b.restore_cloud_sync(pending.preview.source.clone()).await,
                };
                match res {
                    Ok(rep) => {
                        refresh();
                        let b_sync = b.clone();
                        let refresh_sync = refresh.clone();
                        owner.run(|| {
                            spawn(async move {
                                if let Ok(done) =
                                    b_sync.sync_subscriptions(String::new(), false).await
                                    && done.changed
                                {
                                    refresh_sync();
                                }
                            });
                        });
                        let banner = StatusBanner {
                            is_error: false,
                            message: format!(
                                "{} ({} {}, {} {}, {} {})",
                                tr("恢复成功，配置已实时生效", "Restored and applied"),
                                rep.extension_count,
                                tr("扩展", "extensions"),
                                rep.rule_count,
                                tr("规则", "rules"),
                                rep.subscription_count,
                                tr("订阅", "subscriptions"),
                            ),
                        };
                        if pending.preview.source == "local" {
                            let _ = local_status.try_set(Some(banner));
                        } else {
                            let _ = cloud_status.try_set(Some(banner));
                        }
                        let _ = pending_restore.try_set(None);
                    }
                    Err(e) => {
                        let banner = StatusBanner {
                            is_error: true,
                            message: e,
                        };
                        if pending.preview.source == "local" {
                            let _ = local_status.try_set(Some(banner));
                        } else {
                            let _ = cloud_status.try_set(Some(banner));
                        }
                        let _ = pending_restore.try_set(None);
                    }
                }
                let _ = restore_running.try_set(false);
            });
        });
    });

    // Confirm clear remote backup
    let b_clear = backend;
    let on_confirm_clear = Rc::new(move || {
        if clear_running.get_untracked() {
            return;
        }
        let b = b_clear.clone();
        let input = build_input();
        let prov = input.active_provider.clone();
        clear_running.set(true);
        owner.run(|| {
            spawn(async move {
                match b.save_cloud_sync_config(input).await {
                    Ok(cfg) => apply_public_cfg(cfg),
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                        let _ = clear_running.try_set(false);
                        let _ = clear_modal_open.try_set(false);
                        return;
                    }
                }
                match b.clear_cloud_sync(prov.clone()).await {
                    Ok(()) => {
                        if prov == "s3" {
                            let _ = s3_last_bytes.try_set(None);
                        } else {
                            let _ = wd_last_bytes.try_set(None);
                        }
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: false,
                            message: tr("云端备份已清空", "Remote backup cleared").to_owned(),
                        }));
                    }
                    Err(e) => {
                        let _ = cloud_status.try_set(Some(StatusBanner {
                            is_error: true,
                            message: e,
                        }));
                    }
                }
                let _ = clear_running.try_set(false);
                let _ = clear_modal_open.try_set(false);
            });
        });
    });

    let ch_provider_seg = on_change.clone();
    let provider_seg = dynamic(move || {
        let _ = crate::i18n::language();
        let ch_prov = ch_provider_seg.clone();
        untracked(move || {
            apple_segmented(
                true,
                Some(164.0),
                vec![
                    SegmentedOption::new("webdav", "WebDAV"),
                    SegmentedOption::new("s3", "S3"),
                ],
                move || provider.get(),
                || false,
                move |next| {
                    let mode = mioclip_runtime::settings::CloudProvider::parse_str(next)
                        .unwrap_or_default();
                    provider.set(SharedString::from(mode.as_str()));
                    cloud_status.set(None);
                    ch_prov("cloudProvider", &mode.as_u8().to_string(), true);
                },
            )
        })
    })
    .into_element();

    let on_export_btn = on_export.clone();
    let on_import_btn = on_import.clone();
    let on_open_dir_btn = on_open_dir.clone();
    let on_upload_btn = on_upload_cloud.clone();
    let on_restore_btn = on_inspect_cloud.clone();
    let on_test_btn = on_test_cloud.clone();
    let on_save_btn = on_save_cloud.clone();
    let on_confirm_restore_btn = on_confirm_restore.clone();
    let on_confirm_clear_btn = on_confirm_clear.clone();

    view()
        .gap(px(10.0))
        // 1. Local Backup & Restore card
        .child(apple_card_spaced(
            move || t_owned("本地备份与恢复"),
            None::<SharedString>,
            Some(IconName::Archive),
            None,
            None,
            Some(8.0),
            view()
                .gap(px(8.0))
                .child(compact_toggle_row(
                    move || t_owned("包含扩展密钥（API Key）"),
                    move || local_include_secrets.get(),
                    move |next| local_include_secrets.set(next),
                ))
                .child(hairline_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(secondary_action_btn(
                            "backup-export-btn",
                            move || t_owned("导出备份"),
                            move || local_busy.get(),
                            move || on_export_btn(),
                        ))
                        .child(secondary_action_btn(
                            "backup-import-btn",
                            move || t_owned("导入备份"),
                            move || local_busy.get(),
                            move || on_import_btn(),
                        ))
                        .child(secondary_action_btn(
                            "backup-open-dir-btn",
                            move || t_owned("打开数据目录"),
                            || false,
                            move || on_open_dir_btn(),
                        )),
                )
                .child(status_banner(local_status)),
        ))
        // 2. Cloud Sync card (WebDAV / S3 SigV4)
        .child(apple_card_spaced(
            move || t_owned("云端同步"),
            None::<SharedString>,
            Some(IconName::Cloud),
            None,
            Some(provider_seg),
            Some(8.0),
            view()
                .gap(px(8.0))
                .child(when(
                    move || provider.get() == "webdav",
                    move || {
                        view()
                            .gap(px(8.0))
                            .child(
                                view()
                                    .flex_row()
                                    .gap(px(10.0))
                                    .child(form_field(
                                        move || t_owned("服务器地址"),
                                        1.0,
                                        text_input(
                                            "webdav-url-input",
                                            "https://dav.jianguoyun.com/dav/",
                                            false,
                                            move || wd_url.get(),
                                            move |v| wd_url.set(v),
                                        ),
                                    ))
                                    .child(form_field(
                                        move || t_owned("远程目录"),
                                        1.0,
                                        text_input(
                                            "webdav-dir-input",
                                            "/MioClip",
                                            false,
                                            move || wd_dir.get(),
                                            move |v| wd_dir.set(v),
                                        ),
                                    )),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .gap(px(10.0))
                                    .child(form_field(
                                        move || t_owned("用户名"),
                                        1.0,
                                        text_input(
                                            "webdav-user-input",
                                            "you@example.com",
                                            false,
                                            move || wd_user.get(),
                                            move |v| wd_user.set(v),
                                        ),
                                    ))
                                    .child(form_field(
                                        move || t_owned("密码 / 应用专用密码"),
                                        1.0,
                                        secret_input(
                                            "webdav-pass-input",
                                            move || wd_has_pass.get(),
                                            move || wd_pass.get(),
                                            move |v| wd_pass.set(v),
                                        ),
                                    )),
                            )
                            .child(hairline_divider())
                            .child(compact_toggle_row(
                                move || t_owned("同步扩展密钥（API Key）"),
                                move || wd_include_secrets.get(),
                                move |next| wd_include_secrets.set(next),
                            ))
                    },
                ))
                .child(when(
                    move || provider.get() == "s3",
                    move || {
                        view()
                            .gap(px(8.0))
                            .child(
                                view()
                                    .flex_row()
                                    .gap(px(10.0))
                                    .child(form_field(
                                        move || t_owned("服务端点"),
                                        1.0,
                                        text_input(
                                            "s3-endpoint-input",
                                            "https://<account>.r2.cloudflarestorage.com",
                                            false,
                                            move || s3_endpoint.get(),
                                            move |v| s3_endpoint.set(v),
                                        ),
                                    ))
                                    .child(form_field(
                                        move || t_owned("区域"),
                                        1.0,
                                        text_input(
                                            "s3-region-input",
                                            "auto",
                                            false,
                                            move || s3_region.get(),
                                            move |v| s3_region.set(v),
                                        ),
                                    )),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .gap(px(10.0))
                                    .child(form_field(
                                        move || t_owned("存储桶"),
                                        1.0,
                                        text_input(
                                            "s3-bucket-input",
                                            "my-backup-bucket",
                                            false,
                                            move || s3_bucket.get(),
                                            move |v| s3_bucket.set(v),
                                        ),
                                    ))
                                    .child(form_field(
                                        move || t_owned("路径前缀"),
                                        1.0,
                                        text_input(
                                            "s3-prefix-input",
                                            "mioclip",
                                            false,
                                            move || s3_prefix.get(),
                                            move |v| s3_prefix.set(v),
                                        ),
                                    )),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .gap(px(10.0))
                                    .child(form_field(
                                        || SharedString::from("Access Key"),
                                        1.0,
                                        text_input(
                                            "s3-ak-input",
                                            "AKIA...",
                                            false,
                                            move || s3_ak.get(),
                                            move |v| s3_ak.set(v),
                                        ),
                                    ))
                                    .child(form_field(
                                        || SharedString::from("Secret Key"),
                                        1.0,
                                        secret_input(
                                            "s3-sk-input",
                                            move || s3_has_sk.get(),
                                            move || s3_sk.get(),
                                            move |v| s3_sk.set(v),
                                        ),
                                    )),
                            )
                            .child(hairline_divider())
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(20.0))
                                    .child(
                                        view().flex_grow(1.0).basis(px(0.0)).child(
                                            compact_toggle_row(
                                                move || t_owned("Path-Style 访问"),
                                                move || s3_path_style.get(),
                                                move |next| s3_path_style.set(next),
                                            ),
                                        ),
                                    )
                                    .child(
                                        view().flex_grow(1.0).basis(px(0.0)).child(
                                            compact_toggle_row(
                                                move || t_owned("同步扩展密钥（API Key）"),
                                                move || s3_include_secrets.get(),
                                                move |next| s3_include_secrets.set(next),
                                            ),
                                        ),
                                    ),
                            )
                    },
                ))
                .child(hairline_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .flex_wrap()
                                .child(primary_action_btn(
                                    "cloud-upload-btn",
                                    move || t_owned("上传到云端"),
                                    move || cloud_busy.get(),
                                    move || on_upload_btn(),
                                ))
                                .child(secondary_action_btn(
                                    "cloud-restore-btn",
                                    move || t_owned("从云端恢复"),
                                    move || cloud_busy.get(),
                                    move || on_restore_btn(),
                                ))
                                .child(secondary_action_btn(
                                    "cloud-test-btn",
                                    move || t_owned("测试连接"),
                                    move || cloud_busy.get(),
                                    move || on_test_btn(),
                                ))
                                .child(secondary_action_btn(
                                    "cloud-save-btn",
                                    move || t_owned("保存配置"),
                                    move || cloud_busy.get(),
                                    move || on_save_btn(),
                                )),
                        )
                        .child(
                            button()
                                .test_id("cloud-clear-btn")
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .h(px(30.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(AdaptiveColor::new(
                                    rgb(0xFF3B30).opacity(0.22),
                                    rgb(0xFF453A).opacity(0.30),
                                ))
                                .disabled(move || cloud_busy.get())
                                .disabled_style(|s| s.opacity(0.4))
                                .hover(|s| {
                                    s.bg(AdaptiveColor::new(
                                        rgb(0xFF3B30).opacity(0.08),
                                        rgb(0xFF453A).opacity(0.14),
                                    ))
                                })
                                .active(|s| s.opacity(0.7))
                                .on_press(move || clear_modal_open.set(true))
                                .child(
                                    text(|| t_owned("清空云端"))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .number_of_lines(1)
                                        .text_color(move || theme().destructive),
                                ),
                        ),
                )
                .child(status_banner(cloud_status))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(move || {
                                let ts = if provider.get() == "s3" {
                                    s3_last_sync.get()
                                } else {
                                    wd_last_sync.get()
                                };
                                SharedString::from(format!(
                                    "{}: {}",
                                    t_owned("上次同步"),
                                    format_sync_time(ts)
                                ))
                            })
                            .text_size(px(11.5))
                            .text_color(|| AdaptiveColor::rgb(0x5F5F66, 0x9E9EA6)),
                        )
                        .child(
                            text(move || {
                                let sz = if provider.get() == "s3" {
                                    s3_last_bytes.get()
                                } else {
                                    wd_last_bytes.get()
                                };
                                match sz {
                                    Some(b) => SharedString::from(format!(
                                        "{}: mioclip-sync.zip ({})",
                                        t_owned("云端文件"),
                                        format_bytes(b)
                                    )),
                                    None => SharedString::from("mioclip-sync.zip"),
                                }
                            })
                            .text_size(px(11.5))
                            .text_color(|| AdaptiveColor::rgb(0x5F5F66, 0x9E9EA6)),
                        ),
                ),
        ))
        // 3. Restore confirmation modal
        .child(modal_dialog(
            move || pending_restore.get().is_some(),
            move || {
                if !restore_running.get_untracked() {
                    pending_restore.set(None);
                }
            },
            move || {
                let on_confirm = on_confirm_restore_btn.clone();
                view()
                    .w(px(420.0))
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.10),
                        rgb(0xFFFFFF).opacity(0.14),
                    ))
                    .bg(AdaptiveColor::rgb(0xFFFFFF, 0x262629))
                    .p(px(20.0))
                    .gap(px(12.0))
                    .shadow_lg()
                    .child(
                        text(|| t_owned("确认恢复备份"))
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary),
                    )
                    .child(
                        text(|| {
                            t_owned("恢复将覆盖共享设置、扩展目录、扩展选项、应用/网站规则与规则订阅，但保留本机热键、启动项与云端凭据。")
                        })
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(text_muted),
                    )
                    .child(when(
                        move || pending_restore.get().is_some(),
                        move || {
                            let info = pending_restore.get().unwrap().preview;
                            let source_label = match info.source.as_str() {
                                "s3" => "S3".to_owned(),
                                "webdav" => "WebDAV".to_owned(),
                                _ => tr("本地文件", "Local file").to_owned(),
                            };
                            let exported = info.created_at.replace('T', " ").trim_end_matches('Z').to_owned();
                            let secrets_lbl = if info.includes_secrets {
                                t_owned("已包含密钥")
                            } else {
                                t_owned("不含密钥（保留本机密钥）")
                            };
                            view()
                                .rounded(px(10.0))
                                .border_1()
                                .border_color(AdaptiveColor::new(
                                    rgb(0x000000).opacity(0.06),
                                    rgb(0xFFFFFF).opacity(0.09),
                                ))
                                .bg(AdaptiveColor::new(
                                    rgb(0x000000).opacity(0.03),
                                    rgb(0xFFFFFF).opacity(0.05),
                                ))
                                .p(px(12.0))
                                .gap(px(6.0))
                                .child(meta_row(t_owned("来源"), SharedString::from(source_label)))
                                .child(meta_row(t_owned("导出时间"), SharedString::from(exported)))
                                .child(meta_row(
                                    t_owned("来源设备"),
                                    SharedString::from(if info.device_name.is_empty() {
                                        "-".into()
                                    } else {
                                        info.device_name
                                    }),
                                ))
                                .child(meta_row(
                                    t_owned("扩展"),
                                    SharedString::from(format!(
                                        "{} · {} {} · {} {}",
                                        info.extension_count,
                                        info.rule_count,
                                        t_owned("规则"),
                                        info.subscription_count,
                                        t_owned("订阅"),
                                    )),
                                ))
                                .child(meta_row(
                                    t_owned("包体积"),
                                    SharedString::from(format_bytes(info.bytes)),
                                ))
                                .child(
                                    text(secrets_lbl)
                                        .text_size(px(11.5))
                                        .text_color(text_muted)
                                        .pt(px(2.0)),
                                )
                        },
                    ))
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .pt(px(4.0))
                            .child(secondary_action_btn(
                                "restore-cancel-btn",
                                move || SharedString::from(tr("取消", "Cancel")),
                                move || restore_running.get(),
                                move || pending_restore.set(None),
                            ))
                            .child(primary_action_btn(
                                "restore-confirm-btn",
                                move || {
                                    if restore_running.get() {
                                        t_owned("正在处理…")
                                    } else {
                                        t_owned("确认恢复")
                                    }
                                },
                                move || restore_running.get(),
                                move || on_confirm(),
                            )),
                    )
            },
        ))
        // 4. Clear remote confirmation modal
        .child(modal_dialog(
            move || clear_modal_open.get(),
            move || {
                if !clear_running.get_untracked() {
                    clear_modal_open.set(false);
                }
            },
            move || {
                let on_clear = on_confirm_clear_btn.clone();
                view()
                    .w(px(380.0))
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.10),
                        rgb(0xFFFFFF).opacity(0.14),
                    ))
                    .bg(AdaptiveColor::rgb(0xFFFFFF, 0x262629))
                    .p(px(20.0))
                    .gap(px(12.0))
                    .shadow_lg()
                    .child(
                        text(|| t_owned("确认清空云端备份"))
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary),
                    )
                    .child(
                        text(|| {
                            t_owned("将删除云端存储中的 mioclip-sync.zip 文件，不影响本机当前数据。")
                        })
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(text_muted),
                    )
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .pt(px(4.0))
                            .child(secondary_action_btn(
                                "clear-cancel-btn",
                                move || SharedString::from(tr("取消", "Cancel")),
                                move || clear_running.get(),
                                move || clear_modal_open.set(false),
                            ))
                            .child(
                                button()
                                    .test_id("clear-confirm-btn")
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .h(px(30.0))
                                    .px(px(14.0))
                                    .rounded(px(8.0))
                                    .bg(move || theme().destructive)
                                    .disabled(move || clear_running.get())
                                    .disabled_style(|s| s.opacity(0.45))
                                    .hover(|s| s.opacity(0.9))
                                    .active(|s| s.opacity(0.75))
                                    .on_press(move || on_clear())
                                    .child(
                                        text(move || {
                                            if clear_running.get() {
                                                t_owned("正在处理…")
                                            } else {
                                                t_owned("确认清空")
                                            }
                                        })
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .number_of_lines(1)
                                        .text_color(rgb(0xFFFFFF)),
                                    ),
                            ),
                    )
            },
        ))
}

fn form_field(label: impl IntoReactive<SharedString>, grow: f32, field: impl IntoElement) -> View {
    view()
        .flex_grow(grow)
        .basis(px(0.0))
        .min_w(px(140.0))
        .gap(px(5.0))
        .child(
            text(label)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_muted),
        )
        .child(field)
}

fn compact_toggle_row(
    label: impl IntoReactive<SharedString>,
    checked: impl IntoReactive<bool>,
    on_change: impl Fn(bool) + 'static,
) -> View {
    let label_rx = label.into_reactive();
    let label_a11y = label_rx.clone();
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .py(px(3.0))
        .child(
            text(label_rx)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
        .child(apple_switch(false, label_a11y, checked, false, on_change))
}

fn text_input(
    test_id: &str,
    placeholder: &'static str,
    masked: bool,
    value: impl Fn() -> String + 'static,
    on_change: impl Fn(String) + 'static,
) -> impl IntoElement {
    let inp = style_input_surface(input())
        .test_id(test_id)
        .w_full()
        .h(px(30.0))
        .px(px(10.0))
        .text_size(px(12.5))
        .text_color(text_primary)
        .placeholder_color(Hsla::from(rgb(0x76767C)))
        .placeholder(placeholder)
        .value(value)
        .on_change(move |v: &str| on_change(v.to_owned()));
    if masked { inp.masked(true) } else { inp }
}

fn secret_input(
    test_id: &str,
    has_saved: impl Fn() -> bool + 'static,
    value: impl Fn() -> String + 'static,
    on_change: impl Fn(String) + 'static,
) -> impl IntoElement {
    let ph = move || {
        if has_saved() {
            t_owned("已保存（留空保持不变）").to_string()
        } else {
            "••••••••".to_owned()
        }
    };
    style_input_surface(input())
        .test_id(test_id)
        .w_full()
        .h(px(30.0))
        .px(px(10.0))
        .text_size(px(12.5))
        .text_color(text_primary)
        .placeholder_color(Hsla::from(rgb(0x76767C)))
        .placeholder(ph)
        .masked(true)
        .value(value)
        .on_change(move |v: &str| on_change(v.to_owned()))
}

fn primary_action_btn(
    test_id: &str,
    label: impl IntoReactive<SharedString>,
    disabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(test_id)
        .flex_row()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(30.0))
        .px(px(14.0))
        .rounded(px(8.0))
        .bg(move || theme().primary)
        .disabled(disabled)
        .disabled_style(|s| s.opacity(0.45))
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.78))
        .focus_visible(|s| s.border_1().border_color(move || theme().foreground))
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .text_color(move || theme().primary_foreground),
        )
}

fn secondary_action_btn(
    test_id: &str,
    label: impl IntoReactive<SharedString>,
    disabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(test_id)
        .flex_row()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(30.0))
        .px(px(12.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.14),
            rgb(0xFFFFFF).opacity(0.18),
        ))
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF),
            rgb(0xFFFFFF).opacity(0.08),
        ))
        .disabled(disabled)
        .disabled_style(|s| s.opacity(0.4))
        .hover(|s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.04),
                rgb(0xFFFFFF).opacity(0.13),
            ))
        })
        .active(|s| s.opacity(0.75))
        .focus_visible(|s| s.border_color(move || theme().primary))
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .text_color(text_primary),
        )
}

fn hairline_divider() -> View {
    view().w_full().h(px(1.0)).bg(AdaptiveColor::new(
        rgb(0x000000).opacity(0.08),
        rgb(0xFFFFFF).opacity(0.11),
    ))
}

fn meta_row(label: SharedString, value: SharedString) -> View {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .child(text(label).text_size(px(12.0)).text_color(text_muted))
        .child(
            text(value)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_primary),
        )
}

fn status_banner(status: Signal<Option<StatusBanner>>) -> impl IntoElement {
    when(
        move || status.get().is_some(),
        move || {
            let is_err = move || status.get().is_some_and(|s| s.is_error);
            let msg =
                move || SharedString::from(status.get().map(|s| s.message).unwrap_or_default());
            view()
                .rounded(px(8.0))
                .px(px(10.0))
                .py(px(7.0))
                .border_1()
                .style_with(move |s| {
                    if is_err() {
                        s.border_color(AdaptiveColor::new(
                            rgb(0xFF3B30).opacity(0.24),
                            rgb(0xFF453A).opacity(0.32),
                        ))
                        .bg(AdaptiveColor::new(
                            rgb(0xFF3B30).opacity(0.08),
                            rgb(0xFF453A).opacity(0.14),
                        ))
                    } else {
                        s.border_color(AdaptiveColor::new(
                            rgb(0x007AFF).opacity(0.18),
                            rgb(0x0A84FF).opacity(0.28),
                        ))
                        .bg(AdaptiveColor::new(
                            rgb(0x007AFF).opacity(0.07),
                            rgb(0x0A84FF).opacity(0.14),
                        ))
                    }
                })
                .child(text(msg).text_size(px(12.0)).style_with(move |s| {
                    if is_err() {
                        s.text_color(theme().destructive)
                    } else {
                        s.text_color(theme().foreground)
                    }
                }))
        },
    )
}
