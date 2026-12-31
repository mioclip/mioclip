# Changelog

All notable changes to MioClip will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.9.0] - 2026-12-31

### Added
- **Linux Desktop Support & Portable Packaging**: Completed Linux desktop capabilities across X11 / GTK 4, including clipboard monitoring, Tools Bar trigger, screenshot & OCR integration, AT-SPI2 selection capture with monitor-scale and coordinate validation, overlay window reuse with X11 tooltip hints, and a portable Linux packaging workflow.
- **Native Diff Comparison Bubble & UI Primitive (`mioclip.showDiff` / `ui.diff`)**: Added pure-Rust CJK + English word/character token diffing (with line-level fallback for large texts) and the declarative `UiNode::Diff` component supporting **Inline**, **Split**, and **Result** views, live streaming `patchNode` updates, deletion/addition counts, and process-lifetime memory of the user's last Inline/Split view when extensions omit `mode` (#24).
- **Three-Mode Silent Startup**: Upgraded **Settings → Startup & System → Silent Startup** to three modes — **Off** (show main window), **Card prompt** (hide main window, show Startup HUD), and **Fully silent** (tray/menu bar only, no main window or Startup HUD) — with automatic backward compatibility for existing boolean configs (#23).
- **Windows UAC Elevated Self-Update**: Supported UAC-elevated self-update installation when MioClip is installed in privileged Windows directories.
- **Live Streaming Service/Command UI, Native Loading Pill & Auto-Grow Multiline Input**: Streamed live `showUI` / `showText` updates during cross-extension service calls and commands, routed standalone `mioclip.toast(..., "loading")` to MioClip's native floating status pill animation, and added auto-growing multiline `input` (`style.maxHeight` without fixed `height`) with `Enter` submit and `Shift+Enter` / `Alt(Option)+Enter` newline insertion.

### Changed
- **Preferences Cleanup**: Removed the duplicate **Onboarding Guide** entry from **General** preferences (retained under **About**).
- **Linux System Package Update Guard**: Blocked in-app self-updates when running from system-managed Linux packages to prevent permission conflicts.

### Fixed
- **Windows CJK Mixed Font Weight in Result Bubbles**: Added a locale-aware Windows font fallback stack (`Segoe UI` → `Microsoft YaHei UI` / `Microsoft JhengHei UI` / `Yu Gothic UI`) and standardized result bubble plain text to `Regular (400)` weight, eliminating mixed bold/thin Simplified Chinese glyphs (#21).
- **Linux X11/GTK4 Focus, Positioning & Onboarding Interactions**: Preserved overlay window titles, prevented 16ms focus-steal dismissals, stabilized X11 placement, and fixed action clicks and onboarding gestures on Linux.
- **Action Bar Trigger Lifecycle, Context Menu Switching & Download Isolation**: Stamped `bar_shown_at` on `trigger_actions`, guarded overlay dismissal, enabled one-click context menu switching, isolated `mioclip.download` HTTP agents with a 10s idle timeout, and fixed settings reload generation races.

## [0.8.0] - 2026-12-30

### Added
- **Vertical Submenu Layout & Independent Bar Sizes**: Added configurable vertical submenu layout for Action Bar and Tools Bar with screen-bounds clamping, height shrinking, left-cascade continuity, and live home preview; split Tools Bar size (`tools_bar_size`) from Action Bar size.
- **Shared Rust Pinyin Search**: Added `ib-matcher`-backed Simplified/Traditional Chinese full-pinyin and initials search across built-in search boxes and exposed `mioclip.text.pinyinFilter(items, query)` to JS extensions.
- **UI Engine `contextMenu`, `fileDrop`, `on.paste`, and `Slider`**: Added native row/node right-click `contextMenu`, file & folder drag-and-drop (`on.fileDrop`), document-level `on.paste` (`Ctrl/Cmd+V` for images, files, and text without interfering with focused inputs), and the native `slider` (`UiNode::Slider` / `mioclip.ui.slider`) control.
- **Offline QR & 1D Barcode Scanning (`mioclip.image.scanCodes`)**: Added pure-Rust offline scanning for `QR_CODE`, `CODE_128`, `EAN_13`, `EAN_8`, `UPC_A`, and `CODE_39` with multi-pass Otsu/adaptive thresholding, quiet-zone padding, transparent RGBA-on-white compositing, inverted codes, and 90° rotation support.
- **File, Trash, Streaming Hash & Local Image Processing APIs**: Added `mioclip.fs.{mkdir, rename, trash}` (cross-platform Recycle Bin / Trash with safety guards), recursive `mioclip.fs.readDir` (`recursive`, `maxDepth`, `maxEntries`, `extensions`, `includeDirs`, `relativePath`), streaming single-pass multi-algorithm `mioclip.crypto.hashFile` (256 KiB RAM, up to `8 GiB`, `60s` timeout, cancel-aware), and `mioclip.image.{info, process}` (crop, rotate, flip, resize, grayscale, PNG/JPEG/WebP/GIF).
- **Runtime Context, Command Defaults & Legacy Option Migration**: Added reactive `mioclip.context.theme` (`"light"`/`"dark"`) and cached OS directories (`homeDir`, `desktopDir`, `downloadsDir`, `tempDir`), manifest command `defaultEnabled` flag with `enabled_commands` override, read-only `mioclip.storage` in `populate`, and scoped `mioclip.legacyOptions` migration helpers.
- **Enhanced Diagnostic Logging**: Bridged `tracing` warnings/errors into the diagnostic log viewer, retained the previous session's log file across restarts, and instrumented key failure paths.

### Changed
- **Binary Slimming via OS Certificate Verification**: Switched `ureq` to `rustls-no-provider` + `platform-verifier` (keeping lightweight `ring` and eliminating both bundled `webpki-roots` root-CA tables) and unified `base64` on `0.23`.
- **Scoped Secret Fallback & Diagnostics**: Simplified scoped secret fallback when OS-backed encryption is unavailable and included Windows OS error descriptions in DPAPI failure logs.

### Fixed
- **Crisp 128×128 High-DPI App Icons**: Fixed blurry app icons on Windows and macOS by extracting full `128×128` high-DPI icons.
- **Proxy Mirror Segmented Downloads**: Disabled HTTP Range segmented requests on proxy mirror URLs in `mioclip.download` to prevent mirror compatibility failures.
- **Archive Unix Permissions & Settings Reload**: Restored safe Unix file permissions on `mioclip.archive.unzip`, and reloaded open custom `settingsUI` views after clearing extension cache or local data.

## [0.7.0] - 2026-12-29

### Added
- **Cross-Extension Capability Protocol (`provides` / `services`) & Loose-Coupled Invocation**: Extensions can declare standardized `provides` capabilities (such as `translate.text`, `ocr.image`, `text.edit`, `ai.ask`, `tts.speak`) and export `services[capability]` handlers (classic YAML action extensions with `provides` also map automatically). Added `mioclip.extensions.list({ provides? })` (including `version`), fire-and-forget `mioclip.extensions.invoke(id, { service, payload })`, and async request-response `await mioclip.extensions.call(id, { service, payload, timeout? })` (resolving `{ ok, data?, reason?, error? }`), with strict `provides` enforcement, `context.{callerExtensionId, serviceMode}`, recursive folder lookup, result bubble/UI stream forwarding, and cycle depth protection.
- **Interactive Region Capture & Native OS OCR**: Added cross-platform region screenshot capture and offline OS OCR (`mioclip.screen.captureRegion`, `mioclip.ocr.recognize`) backed by Windows WinRT OCR (with dark-background inversion preprocessing) and macOS 13+ Apple Vision, with Z-order and minimized-window restore guards.
- **Audio Playback, TTS Host API & Binary Fetch**: Exposed `mioclip.audio.{play, playBase64, speak, stop, isPlaying}` (supporting local audio files without deleting caller-owned paths, `http(s)` URLs, base64/data-URI clips up to `16 MiB`, and native OS TTS) plus `responseType: "base64"` on `mioclip.fetch` (`16 MiB` cap) so third-party TTS/audio extensions can play synthesized speech directly.
- **Native WebSocket Client API**: Added async `mioclip.net.wsConnect(url, { headers?, timeout? })` (`ws://` / `wss://` backed by existing `tungstenite` + `rustls` platform verifier) supporting `send(text)`, `sendBase64(b64)`, `recv(timeoutMs?)`, `close()`, transparent Ping/Pong handling, automatic cleanup on script exit, up to `8` concurrent connections, and `16 MiB` message cap.
- **OS-Native Text Segmentation & Path Line-Location Parsing**: Added `mioclip.text.segment(text, { lang, granularity, detailed, keepPunctuation })` using a cached permanent MTA `WordsSegmenter` worker on Windows, CoreFoundation `CFStringTokenizer` on macOS, and a zero-dependency extended grapheme cluster splitter returning `isWordLike`. `path`/`file` requirements and `mioclip.openPath` now strip line/column suffixes (`:47`, `:47-53`, `:47:12`, `#L47-L53`, `(47,12)`).
- **Clipboard File Lists, Archive & Crypto APIs**: Added clipboard file list capture and read/write APIs (`mioclip.clipboard.readFiles` / `writeFiles`, Windows `CF_HDROP` / macOS `public.file-url`, plus `files` `clipboard.change` events). Added `mioclip.archive` (`zip`/`unzip`/`list`), `mioclip.fs.{stat, readDir, copyFile}`, and `mioclip.crypto` (`md5`/`sha1`/`sha256`/`sha512`/`hmac` with `keyEncoding`, `uuid`, `randomBytes`).
- **Mirror-Aware Multi-Thread Downloads & Install Lifecycle Event**: Upgraded `mioclip.download` (hard cap `64 MiB`) with mirror failover (`useMirror` / `mioclip.net.resolveMirrorUrls`), HTTP Range concurrent segmented downloads (`threads` `1..=8`, default `4`), and throttled `onProgress` callbacks (`150ms`). Added the `extension.installed` lifecycle event (`isUpdate`, `previousVersion`, `version`) for first-run dependency onboarding.
- **Searchable Combobox UI Component**: Extended `UiNode::Select` with `searchable`, `clearable`, `emptyText`, groups, and keywords, backed by `mioclip.ui.combobox` and the native `apple_combobox` control.
- **Linux Pure-Rust AT-SPI2 Selection Capture**: Added a `zbus`-based AT-SPI2 selection monitor with strict password-field blocking (without calling `GetText`), real editability detection, and bounded GTK 4 lazy-tree support.
- **Switch to Cloud Action for Local Extensions**: The Extension Store now shows a primary **Switch to Cloud** button for locally overridden extensions.

### Changed
- **Minimum macOS Version Raised to macOS 13.0+ (Ventura)**: Aligned packaging (`LSMinimumSystemVersion=13.0`) and README baseline with native Apple Vision OCR support.
- **Manual Run/Open for Disabled Extension Commands**: Commands toggled off for the Tools Bar can still be triggered manually from Extension Settings.

### Fixed
- **Windows Rename/Edit Box Drag Editability Preservation**: Preserved editability detection when dragging a selection outside Explorer rename or text edit boxes on Windows.
- **Nested Submenu Direction Locking & Upward Headroom**: Locked submenu expansion direction by max nesting depth and reserved upward headroom near screen edges.
- **UI Engine & Trigger Bar Fixes**: Fixed multiline `Input` auto-scrolling to the bottom on long text updates and failing to flex-fill its container; fixed synthetic `mioclip.triggerActions` bars dismissing prematurely.
- **macOS Permissions, Middle-Button Hold & Dim-Overlay OCR Fixes**: Unified Accessibility/Screen Recording recovery into a single button with stale TCC reset and main-thread re-registration on overwrite installs; made the macOS middle-button hold monitor auto-retry in the background without requiring a restart; added a native AppKit fullscreen frozen-screen dim-overlay capture flow without enabling extra `NSView`/`NSWindow` crate features.
- **Multi-Monitor Screenshot Capture (Windows & macOS)**: Replaced per-frame full-virtual-screen DIB allocations on Windows with a persistent backbuffer and dirty-rect `BitBlt`, removed initial `WS_VISIBLE` white flash, handled `WM_DPICHANGED` with explicit `SetWindowPos`, and added per-monitor DPI scaling for the selection border and dimension badge; on macOS, overrode `constrainFrameRect:toScreen:` to prevent menu-bar offset, bound each overlay window to its target `NSScreen`, attached negative coordinates directly to `-R`, and added per-screen capture fault tolerance.

## [0.6.0] - 2026-12-28

### Added
- **Declarative UI Engine**: Pure-Rust `UiModel` / `UiSession` keyed reconciliation with **19 orthogonal primitives** (adding `progress` and `menu` with `UiMenuItem.shortcut` hints), `UiDoc.help` tooltip button, 3-state `hidden` (`false`/`true`/`"collapse"`/`"keepSpace"`), atomic `patchUI(ops[])` (16 `UiOp` variants), `setUIState`, `toast`, `ViewStack` (`pushUI`/`popUI(doc?)`/`closeUI`), `scroll` (`filterBy`, `keyboardNav`, `virtualized`, `autoScrollBottom`), `row` (`on.press`, `hoverBg`), `col.reorderable`, frameless resizable windows (`window.resizable`, `minWidth`/`minHeight`), and `positionMode` (`cursor`/`remember`/`perScreen`) + `lockPositionMode`.
- **Independent Tools Bar & Extension Commands**: Manifest `commands` (`id`, `title`, `mode: panel|silent`, `icon`), nested folders/separators, dedicated **Tools Commands** UI tab, per-command icons & hotkeys, and dynamic submenus via sandboxed `populateCommand` (`onCommand` / `commands[id]`).
- **Custom Settings UI & Stateful Event VMs**: Manifest `settings ui: true` backed by `settingsUI` / `onSettingsAction`; persistent background event VMs (`events` + `entitlements`, `onStart`/`onEvent`/`onStop`) and `mioclip.notifyUI(payload)` (`hostNotify`) to push live updates into open windows.
- **Async QuickJS Event Loop, Dialogs & Storage**: `async/await` event loop for `fetch` (streaming `onChunk`), `download` (`20 MiB` cap), `downloadAll` (up to `32` tasks), `globalThis.sleep`, and native cross-platform `mioclip.dialog.{openFile, openFolder, saveFile}` (single-flight guard, 30-minute timeout pause). Added `mioclip.storage.sync`, OS-encrypted `mioclip.storage.secret`, `keys()`, `mioclip.context.cacheDir`, `mioclip.fs.remove` (`4 MiB` text cap, `200 MiB` directory quota), `mioclip.clipboard.writeImage`, and `mioclip.triggerActions`.
- **Hosted Timers, OS Notifications & Binary Media Pipeline**: Window-scoped `UiDoc.timers` / `setMeta.timers` (max 8/view, `250ms–1h`, auto-paused on `pushUI` & auto-cancelled on close) plus zero-idle-CPU background `events: ["timer.minute"]`; cross-platform `mioclip.notify` (WinRT Toast, macOS `osascript`, Linux `notify-send`; 5/5s burst limit); on-demand `mioclip.clipboard.readImage()`, `mioclip.fs.readBase64` / `writeBase64` (`8 MiB` cap), and disk-streamed `mioclip.fetch` uploads (`bodyFile` & RFC 7578 `multipart`, `20 MiB` cap).
- **Native App Icons & Labeled Bar Display**: Cross-platform `appicon:<path>` extraction (Windows `.lnk`/`.exe` without shortcut arrow, macOS `.app`, Linux `.desktop`) with LRU cache & reactive pump, plus `labeled:<icon>` prefix for side-by-side Icon + Title bar display.
- **Game-Safe Middle-Hold Tools Trigger & Clipboard Shortcut**: Middle-button hold (`300ms`, 80ms wheel grace, Strict `6` / Normal `10` / Relaxed `16 DIP` sensitivity) with 4-layer Windows fullscreen suppression & macOS `AXFullScreen` suppression, per-app `tools_rules`, and standalone `clipboard_hotkey`.
- **Interactive Onboarding & macOS Packaging**: First-run interactive onboarding wizard with macOS Accessibility setup, 3-step virtual sandbox exercises (selection, hold/double-click paste, and middle-hold/preview tools bar), replay entry in **General** and **About**, macOS Apple Silicon (`arm64`) DMG workflow, `.mioclipextz`/`.miocliprules` file associations on Windows & macOS, and local extension overwrite.
- **Multi-Language Support & External Language Packs**: Lazy single-slot JSON localization engine with **5 built-in languages** (`zh-CN`, `zh-TW`, `en`, `de`, `ja`), cross-platform OS locale auto-detection (Windows / macOS / Linux), external pack overrides/additions under `<config_dir>/languages/*.json`, and quick **Export language template** / **Open languages folder** actions (supporting third-party file managers) (#14).
- **Shortcut Toggle Switches**: Independent enable/disable toggles for **Process clipboard** and **Tools bar** shortcuts, preserving saved key combos when switched off.

### Changed
- Upgraded to NSH `0.11.1` and `resvg` `0.51.0`; added `populate`/`populateCommand` LRU VM caches (24 entries), periodic event VM GC (every 16 events), macOS idle malloc reclaim & clipboard polling backoff, pooled HTTP agents, debounced `window_positions` disk writes, and streaming UI in-place fast-path.
- Unified icon rendering across Action Bar, Tools Bar, Extensions Center, and UI Engine; collapsed internal `showTitle` into the `labeled:` prefix.
- Default secondary shortcuts are now empty (`""`).

### Fixed
- Fixed `appicon:` hover flicker on Windows by keying dropdown panels by path prefix via `each` and memoizing per-path icon cache lookups.
- Fixed macOS `.app` launching in `mioclip.spawn` (`open -a <app>`), UTF-8 slicing panic in `strip_exe_suffix`, and `window_positions` debounce flush edge cases.
- Preserved `showTitle` in `populateCommand` item sanitization and prevented duplicate icon selection highlights in dynamic icon controls.
- Fixed Tools Bar and auto-dismiss panels losing stability when opened over the main MioClip window.
- Upgraded segmented tab controls to per-segment content-adaptive widths, preventing text overlap and narrow `760×500` clipping in German, English, and Japanese (#14).
- Fixed dynamic JavaScript action title fallback (`resolveTitle`) to prefer English before Chinese on non-Chinese locales.
- Fixed usage statistics to also record Tools Bar popups and global extension command shortcuts, and flush pending stats synchronously on app exit.

## [0.5.1] - 2026-12-24

### Added
- Selectable batch extension update modal triggered from a refined update indicator dot on the "Check for updates" button, allowing users to pick which extensions to upgrade.

### Changed
- Upgraded long-selection gesture handling to a continuous activity-renewal model: 5s base window with 4s continuous renewal (up to 15s for plain drags, 30s for wheel-assisted or I-Beam text drags, non-resurrectable after stalls), wheel scrolling during drag now preserves selection state and cancels accidental Hold triggers, and direct drags into unfocused windows are allowed on edge overshoot while still blocking title-bar moves.
- Bundled official rules `v1.3.2`: increased Herdr `autoCopyMs` to `350ms` and enabled custom cursor + removed `clientAreaOnly` for Windows Terminal so long-press paste works reliably on XAML Islands.

### Fixed
- Fixed toolbar and cursor coordinate offset on mixed-DPI multi-monitor Windows setups (e.g., 100% primary with a 150% secondary monitor) by aligning physical-to-logical conversion with NSH's per-monitor screen layout (#9).
- Fixed cold-start selection misses in dormant Chromium UIA trees (bounded cold-start retry) and idle Herdr auto-copy terminals (fast path before cross-process Win32 probes plus cold-wakeup initial sample guarantee).
- Fixed vertical wrapping in short button tooltips.

## [0.5.0] - 2026-12-23

### Added
- In-app Extension Store (`Discover` tab) with virtualized browsing, custom third-party HTTPS / loopback store sources, unified per-source 6-hour disk caching, and automatic mirror fallback.
- One-shot startup extension update check with a sidebar red dot, a dismissible inline banner in Extensions (automatically filtering out updates requiring a newer MioClip), and a "Check extension updates on startup" setting in General → System & Shortcuts (enabled by default).
- Upgraded result bubbles with Markdown rendering, long-content scrolling, detach/pin floating windows, and quick recall.
- Toolbar overflow collapse with a configurable maximum visible item count and screen-width fallback; slow actions collapse into a cancellable loading pill with safe default network timeouts and a 10s streaming idle timeout.
- Per-extension application allow/deny filtering and an upgraded extension source viewer.
- Bounded diagnostic log viewer (`5 MiB` cap, reset on launch) with live refresh, searchable source picker, level filters, and a per-device verbose logging toggle.
- WinGet package submission automation workflow and a `ManifestVersion 1.28.0` initial manifest helper.

### Changed
- Added Win32 `Edit` / `RichEdit` / WinForms / Delphi direct selection and editability reads with MSAA role/password fallback, fail-closed password protection, strict target ownership checks, and timeout isolation to eliminate long UIA stalls without touching the clipboard.
- Upgraded the core framework to NSH `0.11.0` and `quickjs-jit` `0.15.3`.
- Debounced diagnostic log search (`150ms`) with cleanup on close and added delayed idle working-set trimming after popup bar and detached bubble dismissal.

### Fixed
- Fixed English Settings segmented tab text overflow and overlap, clamped the diagnostic log modal inside the `760×500` minimum window, and ensured reactive background closures in NSH hover/active styles.
- Improved macOS updater binary tracking and hid the Dock icon when closed to the tray.

## [0.4.0] - 2026-12-22

### Added
- Native image and SVG result bubble preview (`mioclip.showImage`) supporting inline SVG, local image files, and Base64 data URIs (PNG / JPEG / WebP / GIF) up to `640×640`, with one-click image copy (GIFs copy via `CF_HDROP` to preserve animation).
- Streaming network requests and live result bubbles (`mioclip.fetch(..., { onChunk })`), allowing AI and similar extensions to stream output in real time; active streams cancel automatically when dismissing or copying.
- Local file and folder path requirements (`file` / `folder`) and a unified `mioclip.openPath(path, { reveal })` API.
- Extension filesystem, local storage, and context APIs: added `mioclip.fs`, `mioclip.storage`, `mioclip.context.extensionDir`, lazily created per-extension `mioclip.context.dataDir`, and `platform` / `language` / `version` context fields; `mioclip.run` / `mioclip.spawn` now support `cwd`.
- Cross-platform `platforms` declarations on extensions, actions, and options, automatically filtered by the Extensions Center.

### Changed
- Encrypted `local/secrets.json` at rest with Windows DPAPI while seamlessly loading legacy plaintext entries and exporting plaintext in portable backups.
- Optimized `showImage` performance and memory usage by reading local image files directly without Base64 round-trips, capping decoded dimensions at `4096×4096`, and copying images to the clipboard asynchronously.
- `show-result` now skips opening an empty result bubble when no text is returned.

### Fixed
- Fixed Windows Terminal (including TUI agents such as `pi` and Claude Code) failing to show the toolbar after UIA fallback auto-copy, and bundled the `windows-terminal` official rule (`v1.2.3`).

## [0.3.1] - 2026-12-21

### Changed
- Eliminated `serde_json::Value` round-trips when building app snapshots (17–20× faster extension description), avoided full snapshot clones in the shell, and automatically reclaimed idle working-set pages after cold startup and when scaling the UI back down.
- Refactored the Extensions Center for large lists with memoized data isolation, keyed `each` row reuse, 50ms debounced search (instant clear), O(1) ID lookup maps for drag/modal operations, and a single card-level floating drag insertion indicator.
- In-app updater card now pins action buttons (`Check for updates`, `Download update`, `Cancel download`, `Install and restart`) and download progress above an inset rounded release notes card.
- Consolidated folder icon storage directly onto `ExtensionFolder` with automatic legacy migration.

### Fixed
- Fixed drag reordering displaying a duplicate blue insertion indicator in the Disabled extensions section (#6), and guarded non-draggable rows from drag target highlights.
- Fixed drag drop-target alignment by measuring from row centers with exact `1px` gaps and `26px` separator heights, preserving pre-claim pointer deltas, and scaling drag deltas by `ui_scale`.

## [0.3.0] - 2026-12-21

### Added
- Iconify online icon search and `iconify:<prefix>:<name>` icon support with local disk caching and automatic mirror fallback.
- Whole-app UI scale dropdown (`100%`–`150%`) in General settings (stored per device) and a `48px` Extra Large toolbar size preset.
- Bilingual GitHub issue templates for bug reports, feature requests, app compatibility, extension requests, and extension submissions.

### Changed
- Moved toolbar size and position offsets (`bar size`, `bar offset`, `bar offset x`) to per-device local storage (`local/locals.json`), with automatic one-time migration from `v0.2.0` and earlier.

### Fixed
- Pure submenu containers without explicit `requirements` (such as Snippets) now appear properly on empty editable inputs.
- Async script and module actions now display a loading spinner while running, and long-text result bubbles no longer clip bottom rounded corners.
- Fixed online icon picker search stalling after switching collections on a failed lookup.
- Fixed a clipboard polling race in terminal auto-copy capture (`read_auto_copy`) where staged writes could abort early.
- Fixed `mioclip.sleep()` in JavaScript extensions measuring duration from script start instead of the call site.

## [0.2.0] - 2026-12-20

### Added
- PopClip workflow parity: static and dynamic submenus (collapsed, auto-unwrap, and flat modes), nested extension folders, `CF_HTML` support, snippet installer, built-in Cut action, and click feedback and tooltip speed presets.
- Toolbar display size presets, hover-stay submenus, 150 DIP away auto-dismiss, keyboard dismiss, and a dedicated Trigger & Position settings tab.

### Changed
- Upgraded to NSH `0.10.1`, streamlined folder and separator creation near selection with keyboard undo/redo sorting, and increased result bubble font size to 14px.
