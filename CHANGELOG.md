# Changelog

All notable changes to MioClip will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.1] - 2026-12-24

### Added
- Selectable batch extension update modal triggered from a refined update indicator dot on the "Check for updates" button, allowing users to pick which extensions to upgrade.
- macOS arm64 release packaging (`.dmg` and updater `.tar.gz`), release CI job, `mioclip://` deep links, glass UI parity, and an Accessibility permission banner with a quick Settings shortcut and zero-tray-overhead refresh.

### Changed
- Upgraded long-selection gesture handling to a continuous activity-renewal model: 5s base window with 4s continuous renewal (up to 15s for plain drags, 30s for wheel-assisted or I-Beam text drags, non-resurrectable after stalls), wheel scrolling during drag now preserves selection state and cancels accidental Hold triggers, and direct drags into unfocused windows are allowed on edge overshoot while still blocking title-bar moves.
- Bundled official rules `v1.3.2`: increased Herdr `autoCopyMs` to `350ms` and enabled custom cursor + removed `clientAreaOnly` for Windows Terminal so long-press paste works reliably on XAML Islands.

### Fixed
- Fixed toolbar and cursor coordinate offset on mixed-DPI multi-monitor Windows setups (e.g., 100% primary with a 150% secondary monitor) by aligning physical-to-logical conversion with NSH's per-monitor screen layout (#9).
- Fixed cold-start selection misses in dormant Chromium UIA trees (bounded cold-start retry) and idle Herdr auto-copy terminals (fast path before cross-process Win32 probes plus cold-wakeup initial sample guarantee).
- Fixed macOS live selection capture, clipboard backup, bar positioning, and transparent overlay panel hover lag (avoiding `BoxNone` `pointer_events` on macOS overlays).
- Hardened macOS/Linux path expansion, open/reveal, process spawning, and `PATH` resolution in extension execution.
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
