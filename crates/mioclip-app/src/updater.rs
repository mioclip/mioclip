//! Self-update check, download, signature verification, and install controller (`nsh-updater`).

use std::{
    future::Future,
    io::{Read, Write},
    path::PathBuf,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use nsh_core::prelude::*;
use nsh_updater::{Available, Config, Download, install::Installation};

use crate::i18n::english;

pub const GITHUB_MANIFEST_URL: &str =
    "https://github.com/mioclip/mioclip/releases/latest/download/latest.json";
pub const PUBLIC_KEY: &str = "gqSbIm+MHIIOBrOFN09NC7nxMlDWd8Zua9l8+ORRoRg=";

const MIRROR_PREFIXES: &[(&str, &str)] = &[
    ("gh-proxy.com", "https://gh-proxy.com/"),
    ("gh-proxy.org", "https://gh-proxy.org/"),
    ("GitHub", ""),
];

pub type UpdateFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePriority {
    Mirror,
    Official,
}

impl UpdatePriority {
    pub fn from_str_value(s: &str) -> Self {
        if s == "official" {
            Self::Official
        } else {
            Self::Mirror
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mirror => "mirror",
            Self::Official => "official",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePhase {
    Development,
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Ready,
    Installing,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UpdateProgress {
    pub received: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellInfo {
    pub version: Option<String>,
    pub nsh_version: String,
    pub packages: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUpdateInfo {
    pub version: String,
    pub can_install: bool,
    pub url: String,
    pub notes: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

pub trait UpdateDriver: Send + Sync + 'static {
    fn shell_info(&self) -> ShellInfo;
    fn check_for_update<'a>(
        &'a self,
        url: String,
        locale: String,
    ) -> UpdateFuture<'a, Result<Option<AppUpdateInfo>, String>>;
    fn download_update<'a>(
        &'a self,
        update: AppUpdateInfo,
        on_progress: Rc<dyn Fn(UpdateProgress)>,
        aborted: Arc<AtomicBool>,
    ) -> UpdateFuture<'a, Result<(), String>>;
    fn install_and_restart<'a>(&'a self) -> UpdateFuture<'a, Result<(), String>>;
}

pub fn app_updater_config(manifest_url: &str) -> Config {
    let mut cfg = Config::default();
    cfg.id = "com.unifan.mioclip".to_owned();
    cfg.version = env!("CARGO_PKG_VERSION").to_owned();
    cfg.name = Some("MioClip".to_owned());
    cfg.url = Some(manifest_url.to_owned());
    cfg.public_key = Some(PUBLIC_KEY.to_owned());
    cfg
}

pub fn ordered_routes(priority: UpdatePriority) -> Vec<(&'static str, String)> {
    let order: &[usize] = match priority {
        UpdatePriority::Official => &[2, 0, 1],
        UpdatePriority::Mirror => &[0, 1, 2],
    };
    order
        .iter()
        .map(|&idx| {
            let (name, prefix) = MIRROR_PREFIXES[idx];
            (name, format!("{prefix}{GITHUB_MANIFEST_URL}"))
        })
        .collect()
}

fn fetch_bytes(url: &str) -> anyhow::Result<Vec<u8>> {
    let mut resp = ureq::get(url).call()?;
    let mut buf = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(4 * 1024 * 1024)
        .read_to_end(&mut buf)?;
    Ok(buf)
}

#[derive(Default)]
struct PendingInstall {
    archive_path: Option<PathBuf>,
    temp_dir: Option<tempfile::TempDir>,
}

/// Real `nsh-updater` + `ureq` + Ed25519 verification driver.
pub struct NshUpdaterDriver {
    packaged_version: Option<String>,
    pending: Arc<Mutex<PendingInstall>>,
}

fn installation_root_for_exe(exe: &std::path::Path, is_macos: bool) -> Option<&std::path::Path> {
    if is_macos {
        let bundle = exe.parent()?.parent()?.parent()?;
        bundle
            .extension()
            .is_some_and(|e| e == "app")
            .then_some(bundle)
    } else {
        exe.parent()
    }
}

fn standalone_installation() -> Option<Installation> {
    if cfg!(debug_assertions) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let root = installation_root_for_exe(&exe, cfg!(target_os = "macos"))?;
    Installation::directory(root, &exe)
}

impl Default for NshUpdaterDriver {
    fn default() -> Self {
        let inst = standalone_installation().or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| Installation::of(&exe, "com.unifan.mioclip", &[]))
        });
        let packaged_version = inst.map(|inst| {
            inst.remove_leftovers();
            env!("CARGO_PKG_VERSION").to_owned()
        });
        Self {
            packaged_version,
            pending: Arc::new(Mutex::new(PendingInstall::default())),
        }
    }
}

impl UpdateDriver for NshUpdaterDriver {
    fn shell_info(&self) -> ShellInfo {
        ShellInfo {
            version: self.packaged_version.clone(),
            nsh_version: "0.11.0".to_owned(),
            packages: self.packaged_version.is_some(),
        }
    }

    fn check_for_update<'a>(
        &'a self,
        url: String,
        locale: String,
    ) -> UpdateFuture<'a, Result<Option<AppUpdateInfo>, String>> {
        Box::pin(async move {
            blocking(move || {
                let cfg = app_updater_config(&url);
                let sig_url = cfg.signature_url();
                let manifest = fetch_bytes(&url).map_err(|e| e.to_string())?;
                let sig = sig_url
                    .as_deref()
                    .map(fetch_bytes)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let platform = nsh_updater::platform();
                let avail: Option<Available> = cfg
                    .check(&manifest, sig.as_deref(), &platform)
                    .map_err(|e| e.to_string())?;
                let Some(avail) = avail else {
                    return Ok(None);
                };
                let localized =
                    nsh_updater::notes_for(&avail.localized_notes, &locale).and_then(|file| {
                        fetch_bytes(&file.url)
                            .ok()
                            .and_then(|bytes| nsh_updater::open_notes(file, bytes).ok())
                    });
                let notes = localized.or(avail.notes).filter(|s| !s.is_empty());
                let can_install = standalone_installation()
                    .or_else(|| Installation::current("com.unifan.mioclip", &[]))
                    .is_some_and(|inst| inst.can_install());
                Ok(Some(AppUpdateInfo {
                    version: avail.version,
                    can_install,
                    url: avail.url,
                    notes,
                    sha256: avail.sha256,
                    size: avail.size,
                }))
            })
            .await
            .map_err(|e| e.to_string())?
        })
    }

    fn download_update<'a>(
        &'a self,
        update: AppUpdateInfo,
        on_progress: Rc<dyn Fn(UpdateProgress)>,
        aborted: Arc<AtomicBool>,
    ) -> UpdateFuture<'a, Result<(), String>> {
        let pending = Arc::clone(&self.pending);
        Box::pin(async move {
            let (tx, rx) = async_channel::unbounded::<UpdateProgress>();
            let pump = spawn(async move {
                while let Ok(p) = rx.recv().await {
                    on_progress(p);
                }
            });
            let aborted_worker = Arc::clone(&aborted);
            let res: Result<(tempfile::TempDir, PathBuf), String> = blocking(move || {
                let sha = update
                    .sha256
                    .as_deref()
                    .ok_or_else(|| "missing sha256 in release manifest".to_owned())?;
                let mut resp = ureq::get(&update.url).call().map_err(|e| e.to_string())?;
                let total_size = update.size.or_else(|| {
                    resp.headers()
                        .get("content-length")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<u64>().ok())
                        .filter(|&n| n > 0)
                });
                let mut dl = Download::new(sha, total_size);
                let temp_dir = tempfile::tempdir().map_err(|e| e.to_string())?;
                let archive_path = temp_dir.path().join("update.zip");
                let mut file = std::fs::File::create(&archive_path).map_err(|e| e.to_string())?;
                let mut reader = resp.body_mut().as_reader();
                let mut buf = [0u8; 32 * 1024];
                loop {
                    if aborted_worker.load(Ordering::Acquire) {
                        return Err("aborted".to_owned());
                    }
                    let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                    let received = dl.update(&buf[..n]).map_err(|e| e.to_string())?;
                    let _ = tx.try_send(UpdateProgress {
                        received,
                        total: total_size,
                    });
                }
                dl.finish().map_err(|e| e.to_string())?;
                Ok((temp_dir, archive_path))
            })
            .await
            .map_err(|e| e.to_string())?;
            drop(pump);
            let (temp_dir, archive_path) = res?;
            let mut guard = pending.lock().unwrap();
            guard.temp_dir = Some(temp_dir);
            guard.archive_path = Some(archive_path);
            Ok(())
        })
    }

    fn install_and_restart<'a>(&'a self) -> UpdateFuture<'a, Result<(), String>> {
        let pending = Arc::clone(&self.pending);
        Box::pin(async move {
            let archive = {
                pending
                    .lock()
                    .unwrap()
                    .archive_path
                    .clone()
                    .ok_or_else(|| "nothing is downloaded: call downloadUpdate first".to_owned())?
            };
            blocking(move || {
                let inst = standalone_installation()
                    .or_else(|| Installation::current("com.unifan.mioclip", &[]))
                    .ok_or_else(|| "invalid installation layout".to_owned())?;
                nsh_core::restart::remember_program();
                let _program = inst.install(&archive).map_err(|e| e.to_string())?;
                let _ = std::fs::remove_file(&archive);
                Ok::<(), String>(())
            })
            .await
            .map_err(|e| e.to_string())??;
            nsh_core::element::desktop::restart();
            Ok(())
        })
    }
}

pub fn wall_clock_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Default)]
struct ControllerRuntime {
    bound_source: Option<&'static str>,
    abort: Option<Arc<AtomicBool>>,
    disposed: bool,
    checking_in_flight: bool,
    downloading_in_flight: bool,
}

struct InFlightReset {
    rt: Stored<ControllerRuntime>,
    download: bool,
}

impl Drop for InFlightReset {
    fn drop(&mut self) {
        let _ = self.rt.try_with(|r| {
            if self.download {
                r.abort = None;
                r.downloading_in_flight = false;
            } else {
                r.checking_in_flight = false;
            }
        });
    }
}

#[derive(Clone, Copy)]
pub struct UpdaterController {
    pub info: Stored<ShellInfo>,
    pub phase: Signal<UpdatePhase>,
    pub available: Signal<Option<AppUpdateInfo>>,
    pub progress: Signal<UpdateProgress>,
    pub source: Signal<SharedString>,
    pub last_check: Signal<Option<u64>>,
    pub error: Signal<SharedString>,
    owner: Owner,
    driver: Stored<Arc<dyn UpdateDriver>>,
    now_fn: Stored<Rc<dyn Fn() -> u64>>,
    priority_fn: Stored<Rc<dyn Fn() -> UpdatePriority>>,
    rt: Stored<ControllerRuntime>,
}

impl UpdaterController {
    pub fn new(
        driver: Arc<dyn UpdateDriver>,
        now_fn: impl Fn() -> u64 + 'static,
        priority_fn: impl Fn() -> UpdatePriority + 'static,
    ) -> Self {
        let info_val = driver.shell_info();
        let initial_phase = if info_val.version.is_some() {
            UpdatePhase::Idle
        } else {
            UpdatePhase::Development
        };
        Self {
            info: stored(info_val),
            phase: signal(initial_phase),
            available: signal(None),
            progress: signal(UpdateProgress::default()),
            source: signal(SharedString::default()),
            last_check: signal(None),
            error: signal(SharedString::default()),
            owner: Owner::current(),
            driver: stored(driver),
            now_fn: stored(Rc::new(now_fn)),
            priority_fn: stored(Rc::new(priority_fn)),
            rt: stored(ControllerRuntime::default()),
        }
    }

    pub fn version_text(&self) -> String {
        self.info
            .try_with(|info| info.version.clone())
            .flatten()
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned())
    }

    pub fn check_in_background(&self, manual: bool) {
        let this = *self;
        self.owner.run(|| {
            spawn(async move {
                this.check(manual).await;
            });
        });
    }

    pub async fn check(&self, manual: bool) {
        let has_version = self.info.try_with(|i| i.version.is_some()).unwrap_or(false);
        if self
            .rt
            .try_with(|r| r.disposed || r.checking_in_flight)
            .unwrap_or(true)
            || !has_version
        {
            return;
        }
        let Some(current_phase) = untracked(|| self.phase.try_get()) else {
            return;
        };
        if !matches!(
            current_phase,
            UpdatePhase::Idle | UpdatePhase::Failed | UpdatePhase::Current | UpdatePhase::Available
        ) {
            return;
        }
        let Some(now) = self.now_fn.try_with(|f| f()) else {
            return;
        };
        if !manual
            && let Some(last) = untracked(|| self.last_check.try_get()).flatten()
            && now >= last
            && now - last < 3_600_000
        {
            return;
        }
        if self
            .rt
            .try_with(|r| {
                r.checking_in_flight = true;
                r.bound_source = None;
            })
            .is_none()
        {
            return;
        }
        let _check_guard = InFlightReset {
            rt: self.rt,
            download: false,
        };
        let _ = self.phase.try_set(UpdatePhase::Checking);
        let _ = self.error.try_set(SharedString::default());

        let Some(priority) = self.priority_fn.try_with(|f| f()) else {
            let _ = self.rt.try_with(|r| r.checking_in_flight = false);
            return;
        };
        let feeds = ordered_routes(priority);
        let loc = if english() { "en" } else { "zh-CN" }.to_owned();
        let Some(driver) = self.driver.try_with(|d| Arc::clone(d)) else {
            let _ = self.rt.try_with(|r| r.checking_in_flight = false);
            return;
        };

        let total_feeds = feeds.len();
        for (i, (name, url)) in feeds.into_iter().enumerate() {
            let _ = self.source.try_set(SharedString::from(name));
            match driver.check_for_update(url, loc.clone()).await {
                Ok(found) => {
                    if self.rt.try_with(|r| r.disposed).unwrap_or(true) {
                        let _ = self.rt.try_with(|r| r.checking_in_flight = false);
                        return;
                    }
                    let next_phase = if found.is_some() {
                        UpdatePhase::Available
                    } else {
                        UpdatePhase::Current
                    };
                    let _ = self.rt.try_with(|r| {
                        r.bound_source = found.as_ref().map(|_| name);
                        r.checking_in_flight = false;
                    });
                    let _ = self.available.try_set(found);
                    if let Some(ts) = self.now_fn.try_with(|f| f()) {
                        let _ = self.last_check.try_set(Some(ts));
                    }
                    let _ = self.phase.try_set(next_phase);
                    return;
                }
                Err(err) => {
                    if self.rt.try_with(|r| r.disposed).unwrap_or(true) {
                        let _ = self.rt.try_with(|r| r.checking_in_flight = false);
                        return;
                    }
                    if i + 1 == total_feeds {
                        let _ = self.error.try_set(SharedString::from(err));
                    }
                }
            }
        }
        let _ = self.rt.try_with(|r| r.checking_in_flight = false);
        if let Some(ts) = self.now_fn.try_with(|f| f()) {
            let _ = self.last_check.try_set(Some(ts));
        }
        let _ = self.phase.try_set(UpdatePhase::Failed);
    }

    pub fn download_in_background(&self) {
        let this = *self;
        self.owner.run(|| {
            spawn(async move {
                this.download().await;
            });
        });
    }

    pub async fn download(&self) {
        let Some(update) = untracked(|| self.available.try_get()).flatten() else {
            return;
        };
        if self
            .rt
            .try_with(|r| r.disposed || r.downloading_in_flight)
            .unwrap_or(true)
            || !update.can_install
            || untracked(|| self.phase.try_get()) != Some(UpdatePhase::Available)
        {
            return;
        }
        let abort = Arc::new(AtomicBool::new(false));
        if self
            .rt
            .try_with(|r| {
                r.downloading_in_flight = true;
                r.abort = Some(Arc::clone(&abort));
            })
            .is_none()
        {
            return;
        }
        let _download_guard = InFlightReset {
            rt: self.rt,
            download: true,
        };
        let _ = self.error.try_set(SharedString::default());
        let _ = self.progress.try_set(UpdateProgress {
            received: 0,
            total: update.size,
        });
        let _ = self.phase.try_set(UpdatePhase::Downloading);

        let Some(priority) = self.priority_fn.try_with(|f| f()) else {
            let _ = self.rt.try_with(|r| {
                r.abort = None;
                r.downloading_in_flight = false;
            });
            return;
        };
        let feeds = ordered_routes(priority);
        let loc = if english() { "en" } else { "zh-CN" }.to_owned();
        let Some(driver) = self.driver.try_with(|d| Arc::clone(d)) else {
            let _ = self.rt.try_with(|r| {
                r.abort = None;
                r.downloading_in_flight = false;
            });
            return;
        };
        let total_feeds = feeds.len();

        for (i, (name, url)) in feeds.into_iter().enumerate() {
            let _ = self.source.try_set(SharedString::from(name));
            let _ = self.progress.try_set(UpdateProgress {
                received: 0,
                total: update.size,
            });
            let mut active_update = update.clone();
            let bound_matches = self
                .rt
                .try_with(|r| r.bound_source == Some(name))
                .unwrap_or(false);
            if !bound_matches {
                match driver.check_for_update(url, loc.clone()).await {
                    Ok(Some(candidate))
                        if candidate.can_install && candidate.version == update.version =>
                    {
                        if abort.load(Ordering::Acquire) {
                            break;
                        }
                        active_update = candidate;
                        let _ = self.progress.try_set(UpdateProgress {
                            received: 0,
                            total: active_update.size,
                        });
                    }
                    Ok(_) => {
                        let _ = self.rt.try_with(|r| r.bound_source = None);
                        if abort.load(Ordering::Acquire) {
                            break;
                        }
                        if i + 1 == total_feeds {
                            let _ = self.error.try_set(SharedString::from("Release changed"));
                        }
                        continue;
                    }
                    Err(e) => {
                        let _ = self.rt.try_with(|r| r.bound_source = None);
                        if abort.load(Ordering::Acquire) {
                            break;
                        }
                        if i + 1 == total_feeds {
                            let _ = self.error.try_set(SharedString::from(e));
                        }
                        continue;
                    }
                }
            }
            let _ = self.rt.try_with(|r| r.bound_source = None);
            let progress_sig = self.progress;
            let abort_progress = Arc::clone(&abort);
            let known_total = active_update.size;
            let on_progress: Rc<dyn Fn(UpdateProgress)> = Rc::new(move |mut p| {
                if !abort_progress.load(Ordering::Acquire) {
                    if p.total.is_none() {
                        p.total = known_total;
                    }
                    let _ = progress_sig.try_set(p);
                }
            });
            match driver
                .download_update(active_update, on_progress, Arc::clone(&abort))
                .await
            {
                Ok(()) => {
                    if abort.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = self.rt.try_with(|r| {
                        r.abort = None;
                        r.downloading_in_flight = false;
                    });
                    let _ = self.phase.try_set(UpdatePhase::Ready);
                    return;
                }
                Err(e) => {
                    let _ = self.rt.try_with(|r| r.bound_source = None);
                    if abort.load(Ordering::Acquire) {
                        break;
                    }
                    if i + 1 == total_feeds {
                        let _ = self.error.try_set(SharedString::from(e));
                    }
                }
            }
        }

        let disposed = self
            .rt
            .try_with(|r| {
                r.abort = None;
                r.downloading_in_flight = false;
                r.disposed
            })
            .unwrap_or(true);
        if !disposed {
            let _ = self.progress.try_set(UpdateProgress::default());
            let _ = self.phase.try_set(UpdatePhase::Available);
        }
    }

    pub fn install_in_background(&self) {
        let this = *self;
        self.owner.run(|| {
            spawn(async move {
                this.install().await;
            });
        });
    }

    pub async fn install(&self) {
        if self.rt.try_with(|r| r.disposed).unwrap_or(true)
            || untracked(|| self.phase.try_get()) != Some(UpdatePhase::Ready)
        {
            return;
        }
        let _ = self.error.try_set(SharedString::default());
        let _ = self.phase.try_set(UpdatePhase::Installing);
        let Some(driver) = self.driver.try_with(|d| Arc::clone(d)) else {
            return;
        };
        if let Err(err) = driver.install_and_restart().await {
            let _ = self.error.try_set(SharedString::from(err));
            let _ = self.phase.try_set(UpdatePhase::Ready);
        }
    }

    pub fn cancel(&self) {
        let _ = self.rt.try_with(|r| {
            if let Some(abort) = &r.abort {
                abort.store(true, Ordering::Release);
            }
        });
    }

    pub fn dispose(&self) {
        let _ = self.rt.try_with(|r| {
            r.disposed = true;
            if let Some(abort) = &r.abort {
                abort.store(true, Ordering::Release);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::geometry::{Points, Size};
    use nsh_engine::{EngineConfig, Root};
    use nsh_testing::Headless;
    use std::cell::{Cell, RefCell};

    type DownloadHandler = Rc<dyn Fn(&Rc<dyn Fn(UpdateProgress)>) -> Result<(), String>>;

    struct TestMockDriver {
        on_check: Rc<dyn Fn(String) -> Result<Option<AppUpdateInfo>, String>>,
        on_download: DownloadHandler,
        on_install: Rc<dyn Fn() -> Result<(), String>>,
    }

    // Tests only run `TestMockDriver` on the single-threaded engine thread via `Headless::start`.
    unsafe impl Send for TestMockDriver {}
    unsafe impl Sync for TestMockDriver {}

    impl UpdateDriver for TestMockDriver {
        fn shell_info(&self) -> ShellInfo {
            ShellInfo {
                version: Some("0.1.0".into()),
                nsh_version: "0.11.0".into(),
                packages: false,
            }
        }

        fn check_for_update<'a>(
            &'a self,
            url: String,
            _locale: String,
        ) -> UpdateFuture<'a, Result<Option<AppUpdateInfo>, String>> {
            let res = (self.on_check)(url);
            Box::pin(async move { res })
        }

        fn download_update<'a>(
            &'a self,
            _update: AppUpdateInfo,
            on_progress: Rc<dyn Fn(UpdateProgress)>,
            _aborted: Arc<AtomicBool>,
        ) -> UpdateFuture<'a, Result<(), String>> {
            let res = (self.on_download)(&on_progress);
            Box::pin(async move { res })
        }

        fn install_and_restart<'a>(&'a self) -> UpdateFuture<'a, Result<(), String>> {
            let res = (self.on_install)();
            Box::pin(async move { res })
        }
    }

    fn release(ver: &str) -> AppUpdateInfo {
        AppUpdateInfo {
            version: ver.into(),
            can_install: true,
            url: "https://example.org/update.zip".into(),
            notes: None,
            sha256: Some("abc".into()),
            size: Some(100),
        }
    }

    fn run_with_engine(body: impl FnOnce() + 'static) {
        thread_local! {
            static RUNNER: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
        }
        RUNNER.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(body));
        });

        #[component]
        fn Runner() -> impl IntoElement {
            let done = signal(false);
            spawn(async move {
                RUNNER.with(|slot| {
                    if let Some(f) = slot.borrow_mut().take() {
                        f();
                    }
                });
                done.set(true);
            });
            view().child(text(move || if done.get() { "DONE" } else { "WAIT" }))
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(200.0), Points(100.0)),
            ..EngineConfig::new(Root::of::<Runner>())
        })
        .expect("start updater runner");
        app.wait_for("DONE").expect("updater test completed");
    }

    #[test]
    fn updater_config_validates_with_ed25519_key() {
        let cfg = app_updater_config(GITHUB_MANIFEST_URL);
        cfg.validate().expect("updater config must be valid");
        assert_eq!(cfg.id, "com.unifan.mioclip");
    }

    #[test]
    fn mirror_routes_order_correctly() {
        let mirror_first = ordered_routes(UpdatePriority::Mirror);
        assert_eq!(mirror_first[0].0, "gh-proxy.com");
        assert_eq!(mirror_first[2].0, "GitHub");

        let official_first = ordered_routes(UpdatePriority::Official);
        assert_eq!(official_first[0].0, "GitHub");
    }

    #[test]
    fn startup_foreground_cooldown_and_manual_bypass() {
        let time = Rc::new(Cell::new(0_u64));
        let calls = Rc::new(Cell::new(0_usize));
        let calls_ref = calls.clone();
        let driver: Arc<dyn UpdateDriver> = Arc::new(TestMockDriver {
            on_check: Rc::new(move |_| {
                calls_ref.set(calls_ref.get() + 1);
                Ok(None)
            }),
            on_download: Rc::new(|_| Ok(())),
            on_install: Rc::new(|| Ok(())),
        });
        run_with_engine(move || {
            let t = time.clone();
            let u = UpdaterController::new(driver, move || t.get(), || UpdatePriority::Mirror);
            spawn(async move {
                u.check(false).await;
                u.check(false).await;
                assert_eq!(calls.get(), 1);
                time.set(3_599_999);
                u.check(false).await;
                assert_eq!(calls.get(), 1);
                time.set(time.get() + 1);
                u.check(false).await;
                assert_eq!(calls.get(), 2);
                u.check(true).await;
                assert_eq!(calls.get(), 3);
                assert_eq!(u.phase.get_untracked(), UpdatePhase::Current);
            });
        });
    }

    #[test]
    fn mirror_priority_direct_fallback_and_failures_retain_notice() {
        let urls = Rc::new(RefCell::new(Vec::<String>::new()));
        let urls_ref = urls.clone();
        let driver: Arc<dyn UpdateDriver> = Arc::new(TestMockDriver {
            on_check: Rc::new(move |url| {
                let mut v = urls_ref.borrow_mut();
                v.push(url);
                if v.len() != 3 {
                    Err("offline".into())
                } else {
                    Ok(Some(release("0.2.0")))
                }
            }),
            on_download: Rc::new(|_| Ok(())),
            on_install: Rc::new(|| Ok(())),
        });
        run_with_engine(move || {
            let u = UpdaterController::new(driver, || 0, || UpdatePriority::Mirror);
            spawn(async move {
                u.check(false).await;
                let expected: Vec<String> = ordered_routes(UpdatePriority::Mirror)
                    .into_iter()
                    .map(|(_, u)| u)
                    .collect();
                assert_eq!(*urls.borrow(), expected);
                assert_eq!(u.phase.get_untracked(), UpdatePhase::Available);
                u.check(true).await;
                assert_eq!(u.phase.get_untracked(), UpdatePhase::Failed);
                assert_eq!(
                    u.available.get_untracked().map(|a| a.version),
                    Some("0.2.0".into())
                );
            });
        });
    }

    #[test]
    fn recheck_version_on_download_fallback_and_restart_only_on_confirm() {
        let attempts = Rc::new(Cell::new(0_usize));
        let restarts = Rc::new(Cell::new(0_usize));
        let mirrors = ordered_routes(UpdatePriority::Mirror);
        let m1 = mirrors[1].1.clone();
        let a_ref = attempts.clone();
        let r_ref = restarts.clone();
        let driver: Arc<dyn UpdateDriver> = Arc::new(TestMockDriver {
            on_check: Rc::new(move |url| {
                if url == m1 {
                    Ok(Some(release("0.3.0")))
                } else {
                    Ok(Some(release("0.2.0")))
                }
            }),
            on_download: Rc::new(move |progress| {
                let n = a_ref.get() + 1;
                a_ref.set(n);
                if n == 1 {
                    Err("mirror offline".into())
                } else {
                    progress(UpdateProgress {
                        received: 50,
                        total: Some(100),
                    });
                    Ok(())
                }
            }),
            on_install: Rc::new(move || {
                r_ref.set(r_ref.get() + 1);
                Ok(())
            }),
        });
        run_with_engine(move || {
            let u = UpdaterController::new(driver, || 0, || UpdatePriority::Mirror);
            spawn(async move {
                u.check(false).await;
                u.install().await;
                assert_eq!(restarts.get(), 0);
                u.download().await;
                assert_eq!(u.source.get_untracked().as_ref(), "GitHub");
                assert_eq!(attempts.get(), 2);
                assert_eq!(u.progress.get_untracked().received, 50);
                assert_eq!(u.phase.get_untracked(), UpdatePhase::Ready);
                assert_eq!(restarts.get(), 0);
                u.install().await;
                assert_eq!(restarts.get(), 1);
            });
        });
    }

    #[test]
    fn cancel_stops_failover_and_priority_switch_rebinds() {
        let attempts = Rc::new(Cell::new(0_usize));
        let a_ref = attempts.clone();
        let controller_slot: Rc<Cell<Option<UpdaterController>>> = Rc::new(Cell::new(None));
        let cs = controller_slot.clone();
        let driver1: Arc<dyn UpdateDriver> = Arc::new(TestMockDriver {
            on_check: Rc::new(|_| Ok(Some(release("0.2.0")))),
            on_download: Rc::new(move |_| {
                a_ref.set(a_ref.get() + 1);
                if let Some(c) = cs.get() {
                    c.cancel();
                }
                Err("aborted".into())
            }),
            on_install: Rc::new(|| Ok(())),
        });
        run_with_engine(move || {
            let u = UpdaterController::new(driver1, || 0, || UpdatePriority::Mirror);
            controller_slot.set(Some(u));
            spawn(async move {
                u.check(false).await;
                u.download().await;
                assert_eq!(attempts.get(), 1);
                assert_eq!(u.phase.get_untracked(), UpdatePhase::Available);
            });
        });

        let official = Rc::new(Cell::new(false));
        let requests = Rc::new(RefCell::new(Vec::<String>::new()));
        let req_ref = requests.clone();
        let off_ref = official.clone();
        let driver2: Arc<dyn UpdateDriver> = Arc::new(TestMockDriver {
            on_check: Rc::new(move |url| {
                req_ref.borrow_mut().push(url);
                Ok(Some(release("0.2.0")))
            }),
            on_download: Rc::new(|_| Ok(())),
            on_install: Rc::new(|| Ok(())),
        });
        run_with_engine(move || {
            let u = UpdaterController::new(
                driver2,
                || 0,
                move || {
                    if off_ref.get() {
                        UpdatePriority::Official
                    } else {
                        UpdatePriority::Mirror
                    }
                },
            );
            spawn(async move {
                u.check(false).await;
                official.set(true);
                u.download().await;
                let routes = ordered_routes(UpdatePriority::Mirror);
                assert_eq!(
                    *requests.borrow(),
                    vec![routes[0].1.clone(), routes[2].1.clone()]
                );
                assert_eq!(u.phase.get_untracked(), UpdatePhase::Ready);
            });
        });
    }

    #[cfg(windows)]
    #[test]
    fn legacy_nsh_install_upgrades_seamlessly_to_slim_archive() {
        let dir = tempfile::tempdir().unwrap();
        let old_root = dir.path().join("MioClip");
        let old_assets = old_root.join("nsh/assets");
        std::fs::create_dir_all(&old_assets).unwrap();

        let old_exe = old_root.join("MioClip.exe");
        std::fs::write(&old_exe, b"legacy-29mb-exe").unwrap();
        std::fs::write(old_root.join("dxcompiler.dll"), b"legacy-dxcompiler").unwrap();
        std::fs::write(
            old_root.join("nsh/app.json"),
            br#"{"name":"MioClip","id":"com.unifan.mioclip","version":"0.1.3","appearance":"system","singleInstance":true}"#,
        )
        .unwrap();
        let old_cfg = br#"{"id":"com.unifan.mioclip","version":"0.1.3","name":"MioClip","url":"https://github.com/mioclip/mioclip/releases/latest/download/latest.json","source":"runtime","publicKey":"gqSbIm+MHIIOBrOFN09NC7nxMlDWd8Zua9l8+ORRoRg=","build":4}"#;
        std::fs::write(old_assets.join("nsh-updater.json"), old_cfg).unwrap();

        // Build a slim pure-Rust update archive (no dxcompiler.dll) matching scripts/package-windows.ps1.
        let zip_path = dir.path().join("MioClip-0.1.4-windows-x86_64.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("MioClip/MioClip.exe", opts).unwrap();
            zip.write_all(b"slim-12mb-exe").unwrap();
            zip.start_file("MioClip/nsh/app.json", opts).unwrap();
            zip.write_all(
                br#"{"name":"MioClip","id":"com.unifan.mioclip","version":"0.1.4","appearance":"system","singleInstance":true}"#,
            )
            .unwrap();
            zip.start_file("MioClip/nsh/assets/nsh-updater.json", opts)
                .unwrap();
            zip.write_all(
                br#"{"id":"com.unifan.mioclip","version":"0.1.4","name":"MioClip","url":"https://github.com/mioclip/mioclip/releases/latest/download/latest.json","source":"runtime","publicKey":"gqSbIm+MHIIOBrOFN09NC7nxMlDWd8Zua9l8+ORRoRg=","build":5}"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }

        let inst = Installation::of(&old_exe, "com.unifan.mioclip", old_cfg)
            .expect("legacy install recognized by id + nsh-updater.json");
        let new_exe = inst
            .install(&zip_path)
            .expect("slim archive installs cleanly");
        inst.remove_leftovers();

        assert_eq!(new_exe, old_exe);
        assert_eq!(std::fs::read(&old_exe).unwrap(), b"slim-12mb-exe");
        assert!(!old_root.join("dxcompiler.dll").exists());
        let updated_meta =
            std::fs::read_to_string(old_root.join("nsh/assets/nsh-updater.json")).unwrap();
        assert!(updated_meta.contains(r#""version":"0.1.4""#));
    }

    #[test]
    fn download_starts_at_zero_with_known_total_and_resets_after_cancel() {
        let mut expected = release("0.2.0");
        expected.size = Some(10_000_000);
        let expected_ret = expected.clone();
        let ctrl_slot: Rc<RefCell<Option<UpdaterController>>> = Rc::new(RefCell::new(None));
        let ctrl_ref = ctrl_slot.clone();
        let checked_progress = Rc::new(Cell::new(false));
        let checked_ref = checked_progress.clone();
        let driver: Arc<dyn UpdateDriver> = Arc::new(TestMockDriver {
            on_check: Rc::new(move |_| Ok(Some(expected_ret.clone()))),
            on_download: Rc::new(move |progress| {
                let ctrl = ctrl_ref
                    .borrow()
                    .expect("controller stored before download");
                assert_eq!(
                    ctrl.progress.get_untracked(),
                    UpdateProgress {
                        received: 0,
                        total: Some(10_000_000),
                    }
                );
                progress(UpdateProgress {
                    received: 32_768,
                    total: None,
                });
                assert_eq!(
                    ctrl.progress.get_untracked(),
                    UpdateProgress {
                        received: 32_768,
                        total: Some(10_000_000),
                    }
                );
                checked_ref.set(true);
                Err("cancelled".into())
            }),
            on_install: Rc::new(|| Ok(())),
        });
        run_with_engine(move || {
            let u = UpdaterController::new(driver, || 0, || UpdatePriority::Official);
            *ctrl_slot.borrow_mut() = Some(u);
            spawn(async move {
                u.check(false).await;
                u.download().await;
                assert!(checked_progress.get());
                assert_eq!(u.phase.get_untracked(), UpdatePhase::Available);
                assert_eq!(u.progress.get_untracked(), UpdateProgress::default());
            });
        });
    }

    #[test]
    fn installation_root_resolves_macos_app_bundle() {
        use std::path::Path;
        assert_eq!(
            installation_root_for_exe(
                Path::new("/Applications/MioClip.app/Contents/MacOS/MioClip"),
                true
            ),
            Some(Path::new("/Applications/MioClip.app"))
        );
        assert_eq!(
            installation_root_for_exe(Path::new("/usr/local/bin/MioClip"), true),
            None
        );
        assert_eq!(
            installation_root_for_exe(Path::new("/opt/mioclip/MioClip"), false),
            Some(Path::new("/opt/mioclip"))
        );
    }
}
