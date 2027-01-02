https://github.com/user-attachments/assets/40259823-f27c-41a0-af01-b7a18a439f9d

<div align="center">
  <p><img src="icon.png" width="96" alt="MioClip Logo" /></p>
  <h1>MioClip</h1>
  <p><strong>The PopClip Experience, Built Natively for Windows &amp; macOS — High-Performance Selection &amp; Tools Bar</strong></p>
  <p>Powered by Rust + <a href="https://github.com/longbridge/nsh"><code>NSH</code></a> Direct2D / Metal · Zero Electron / WebView · PopClip-Compatible · 0% Idle CPU · Ultra-Low Tray Memory</p>

  <p>
    <a href="https://github.com/mioclip/mioclip/releases/latest"><img src="https://img.shields.io/github/v/release/mioclip/mioclip?style=flat-square&logo=github&logoColor=white&label=Release&labelColor=18181b&color=007AFF" alt="Latest Release" /></a>
    <a href="https://github.com/mioclip/mioclip/releases"><img src="https://img.shields.io/github/downloads/mioclip/mioclip/total?style=flat-square&label=Downloads&labelColor=18181b&color=248A3D" alt="Downloads" /></a>
    <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2024%20(1.92+)-ea580c?style=flat-square&logo=rust&logoColor=white&labelColor=18181b" alt="Rust 2024" /></a>
    <a href="https://github.com/longbridge/nsh"><img src="https://img.shields.io/badge/UI-NSH%20Native-6366f1?style=flat-square&labelColor=18181b" alt="UI: NSH Native" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-0ea5e9?style=flat-square&labelColor=18181b" alt="License: GPL-3.0" /></a>
    <a href="https://linux.do"><img src="https://img.shields.io/badge/Community-LINUX%20DO-0066FF?style=flat-square&labelColor=18181b" alt="LINUX DO Community" /></a>
    <a href="https://qm.qq.com/q/7HQbCOH2mY"><img src="https://img.shields.io/badge/QQ%20Group-Join-12B7F5?style=flat-square&logo=tencentqq&logoColor=white&labelColor=18181b" alt="QQ Group" /></a>
    <a href="https://rustyard.store/apps/mioclip/"><img src="https://rustyard.store/badge.svg" height="20" alt="Listed on Rustyard" /></a>
  </p>

  <p>
    <strong>English</strong> ·
    <a href="./README_ZH.md">简体中文</a> ·
    <a href="https://mioclip.github.io/">Website</a> ·
    <a href="#installation">Installation</a> ·
    <a href="#screenshots">Screenshots</a> ·
    <a href="#key-features">Key Features</a> ·
    <a href="#ai-skills-develop-extensions--rules">AI Skills</a> ·
    <a href="#development--build">Development</a>
  </p>

  <p>
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/banner-en-dark.png" />
      <img src="docs/screenshots/banner-en.png" width="860" alt="MioClip overview" />
    </picture>
  </p>
</div>

`MioClip` brings the PopClip workflow natively to Windows: select text in any application and a lightweight action bar appears beside your cursor—ready to search, translate, copy, open links, format code, or trigger your own QuickJS / shell scripts.

Built with **pure Rust** and the **NSH (`nsh` 0.11.1)** native UI runtime, MioClip eliminates Electron/WebView bloat completely, achieving **0 idle wakeups/sec**, **0% idle CPU**, and **ultra-low memory footprint** in the background tray.

---

## Three Non-Negotiable Principles

1. **Zero Focus Stealing.** Activating the source window must never happen when showing the action bar—otherwise the user's text selection collapses and actions fail.
2. **Zero Intrusion.** Never pop up when nothing is selected; stay silent in full-screen games, presentations, and remote-desktop windows; yield whenever the user presses shortcuts themselves.
3. **Lossless Clipboard Preservation.** When falling back to clipboard capture, MioClip backs up and restores every clipboard format—including rich text, images, metafiles, and custom formats.

---

## Installation

Visit the [Official Website](https://mioclip.github.io/) or [GitHub Releases](https://github.com/mioclip/mioclip/releases/latest) to download:

- **Windows Installer (`*-setup.exe`)** *(recommended)*: Standard Inno Setup installer with start-menu shortcut, `mioclip://` one-click web install protocol registration, `.mioclipextz` / `.miocliprules` file associations, and clean uninstall.
- **No-Installer Zip (`*-windows-x86_64.zip`)**: Extract anywhere and run `MioClip.exe` alongside its `nsh/` resource folder. Note: the no-installer build does not write to the registry, so use the in-app **Discover** tab or **Extensions → Install from URL** instead of `mioclip://` web one-click install.
- **macOS Disk Image (`*-macos-arm64.dmg`)**: Drag `MioClip.app` into **Applications** (Apple Silicon `arm64`). Registers `.mioclipextz` / `.miocliprules` file associations and the `mioclip://` URL scheme (`x86_64` supported via source/custom build).
- **Built-in Signed Updater**: Automatic update checks with priority mirror switching and signature verification.

### System Requirements

- **Windows**: Windows 10 1809+ / Windows 11 (64-bit).
- **macOS**: macOS 13.0+ (Apple Silicon `arm64`); requires **Accessibility** permission (**System Settings → Privacy & Security → Accessibility**).

---

## Screenshots

| Overview & Live Toolbar Preview | Extension Center & Drag Reorder |
| :---: | :---: |
| ![Overview & Live Toolbar Preview](docs/screenshots/readme-overview.png) | ![Extension Center & Drag Reorder](docs/screenshots/readme-extensions.png) |
| **App / Site Rules & Rule Subscriptions** | **Usage Statistics & 6-Month Analytics** |
| ![App / Site Rules & Subscriptions](docs/screenshots/readme-rules.png) | ![Usage Statistics & Analytics](docs/screenshots/readme-stats.png) |
| **Snippets & Visual Variable Picker** | **Local Backup & WebDAV / S3 Cloud Sync** |
| ![Snippets & Visual Variable Picker](docs/screenshots/readme-snippets.png) | ![Local Backup & WebDAV / S3 Cloud Sync](docs/screenshots/readme-backup.png) |

---

## Key Features

### ⚡ Extreme Native Performance & Zero-Idle Architecture
- **Rust + NSH Direct2D UI**: No Chromium, no WebView2, no Electron runtime overhead.
- **Event-Driven Hook & Zero Polling**: Low-level Windows mouse hook ignores idle motion (`0 Hz` when buttons are up), uses `WaitEvent` synchronization on the UI side, and reclaims working-set pages automatically when minimized to the tray (`~1.6–4 MB` RSS, `0%` idle CPU).

### 🎯 Non-Invasive Selection Capture Pipeline
- **Multi-Stage Capture Chain**: Win32 `Edit` / `RichEdit` / WinForms / Delphi direct selection & editability reads with MSAA role/password fallback (fail-closed password checks, zero clipboard churn) → UI Automation (`TextPattern` / `TextPattern2` with real selection line bounds and Chromium cold-start wakeup retry) → cursor-point accessibility → OLE clipboard → lossless Win32 clipboard fallback with format-complete backup and background contention restore.
- **Smart Input-Field Detection**: Long-press or double-click inside editable inputs offers one-click Paste; image viewers, file managers, and terminals are accurately distinguished.

### 🛡️ Declarative Rule Subscriptions (`mioclip.rules/v1`)
- Subscribe to the [Official MioClip Ruleset](https://github.com/mioclip/mioclip-rules) or third-party HTTP/local `.json` manifests for per-app strategies (Pure UIA, Clipboard Fallback, Disabled), Office/WPS adapters, terminal auto-copy adapters (`Ctrl+Insert` / `Shift+Insert`), browser URL filters (`!` whitelist, `*` wildcards, `regex:`), and automatic mirror failover.
- User-defined local rules always override subscribed rules cleanly.

### 🧩 PopClip-Compatible Extensions, Tools Bar, Declarative UI Engine &amp; QuickJS (v0.9.0)
- **Native Diff Bubble, 3-Mode Silent Startup, Linux Parity &amp; Live Streaming UI (v0.9.0)**: Added pure-Rust CJK + English Diff comparison bubble (`mioclip.showDiff` / `ui.diff`, now **21 orthogonal primitives**) with **Inline / Split / Result** views, streaming updates, and in-memory view preference; **three-mode Silent Startup** (`Off` / `Card prompt` / `Fully silent`); full **Linux X11 / GTK 4** desktop support &amp; portable packaging workflow; **Windows UAC elevated self-update**; live streaming service/command UI &amp; native loading pill for standalone `mioclip.toast(..., "loading")`; auto-growing multiline `input` (`Enter` submit, `Shift+Enter` / `Alt(Option)+Enter` newline); and Windows CJK font fallback fix.
- **Vertical Submenus, Pinyin Search, Offline Scan, Slider &amp; File/Image APIs (v0.8.0)**: Configurable **vertical submenu layout** with screen-bounds clamping and independent **Tools Bar size**; shared Rust **Simplified/Traditional pinyin search** (`mioclip.text.pinyinFilter`); UI Engine **native `contextMenu`**, **file &amp; folder `on.fileDrop`**, **document-level `on.paste`**, and **`slider`**; pure-Rust **offline QR &amp; 1D barcode scanning** (`mioclip.image.scanCodes`, incl. transparent PNG/inverted/rotated); **`mioclip.fs.{mkdir, rename, trash}`** &amp; recursive **`readDir`**; single-pass multi-algo streaming **`mioclip.crypto.hashFile`** (`256 KiB` RAM, up to `8 GiB`, `60s` cap); **`mioclip.image.{info, process}`**; reactive **`mioclip.context.theme`** &amp; cached OS dirs (`homeDir`/`desktopDir`/`downloadsDir`/`tempDir`); command `defaultEnabled`, `populate` read-only `storage`, scoped `mioclip.legacyOptions`, enhanced diagnostic logging, `128×128` high-DPI app icons, and binary slimming (no `webpki-roots`).
- **Cross-Extension `provides` / `services`, Native OCR &amp; Text Segmentation (v0.7.0)**: Standardized `provides`/`services` capability discovery and loose-coupled `mioclip.extensions.invoke` / `await mioclip.extensions.call`; interactive region capture &amp; OS-native OCR (Windows WinRT w/ dark-mode preprocessing, macOS 13+ Apple Vision); `mioclip.audio.{play, playBase64, speak, stop, isPlaying}` &amp; `fetch({ responseType: "base64" })`; native `mioclip.net.wsConnect` WebSocket client (`ws://`/`wss://`); OS-native `mioclip.text.segment` (`word`/`sentence`/`grapheme`, `keepPunctuation`, `isWordLike`) and path line-location parsing (`:47-53`, `#L47-L53`, `(47,12)`); clipboard file lists (`CF_HDROP`/`public.file-url`); `mioclip.archive` (ZIP), `mioclip.crypto` (MD5/SHA/HMAC/UUID), mirror-aware multi-thread `download` (`64 MiB`), `extension.installed` lifecycle event, searchable `combobox`, and pure-Rust Linux AT-SPI2 capture.
- **Independent Tools Bar &amp; Extension Commands**: Declare zero-selection `commands` in extensions, organize them into nested folders/separators with per-command icons and global hotkeys, and power dynamic submenus via `populateCommand`. Open the Tools Bar via hotkey or the game-safe **middle-button hold** trigger (`300ms`, wheel grace, configurable DIP sensitivity, and 4-layer fullscreen suppression) with per-app Tools Bar rules.
- **Declarative UI Engine &amp; Custom Settings UI**: Build native, resizable, frameless-ready panels with **21 orthogonal primitives** (incl. `diff`, `slider`, `menu` with shortcut hints, `progress`, `tabs`, `group`, `scroll` w/ `virtualized`/`filterBy`/`keyboardNav`, `row` w/ `press`/`hoverBg`/`contextMenu`, `col.reorderable`), `on.fileDrop`, `on.paste`, `UiDoc.help`, 3-state `hidden`, atomic `patchUI(ops[])`, `ViewStack` (`pushUI`/`popUI`/`closeUI`), `settings ui: true` custom settings panels, and stateful background event VMs (`onStart`/`onEvent`/`onStop` + `notifyUI`).
- **Async QuickJS, Dialogs, Storage &amp; Icons**: `async/await` event loop for `fetch` (streaming `onChunk`), `download`/`downloadAll`, `sleep`, and native cross-platform `mioclip.dialog.{openFile, openFolder, saveFile}`. Three KV stores (`storage`, cloud-synced `storage.sync`, OS-encrypted `storage.secret`), `mioclip.fs` (`4 MiB` cap, `remove`), `mioclip.clipboard.writeImage`, `appicon:<path>` native app icon extraction, and `labeled:<icon>` Icon + Title bar display.
- **In-App Extension Store (`Discover` Tab) &amp; Updates**: Virtualized browsing, custom third-party HTTPS/loopback store sources, 6-hour per-source disk cache with mirror fallback, and one-shot startup update checks with a selectable batch update modal.
- **142 Official Extensions**: Supports `.mioclipextz` / `.popclipextz` packages (YAML / JSON configs), URL templates, keystroke sequences, Shell/PowerShell actions, JS Modules (`module: main.js`), and sandboxed QuickJS with `mioclip.showImage` native SVG/WebP/GIF preview bubbles and cooperative spinner-click cancel.
- **Standalone Process-Clipboard Shortcut &amp; First-Run Onboarding**: Trigger the selection bar directly on current clipboard content via hotkey, plus an interactive 4–5 step onboarding wizard with virtual sandbox exercises and macOS Accessibility guidance.
- **Per-Extension App Filter, Source Viewer &amp; Diagnostic Log Viewer**: Visual allow/deny app filtering per extension, upgraded source viewer (`Copy as Snippet`), and a bounded `5 MiB` diagnostic log modal (searchable source picker incl. `ext:<id>`, level filters, and per-device verbose logging toggle).
- **Iconify Online Icons, DPAPI/Keychain Secrets &amp; UI Scale**: `iconify:<prefix>:<name>` online icon search with local disk cache &amp; mirror fallback, OS-encrypted `local/secrets.json` &amp; `local/secret_storage/`, and 100%–150% per-device interface scaling.
- **Cascading Horizontal Submenus &amp; Nested Folders**: Up to 4 levels deep with hover expansion, single-item `auto unwrap`, user-toggleable `submenu option`, and popclip-style icon modifiers (`preserve-color`, `svg:`, `file:<rel>.svg`, `square`/`circle`/`monospaced`).
- **Streamlined Extension Center &amp; Tuned Bar Ergonomics**: Built-in **Cut** extension, direct drag-and-drop reordering &amp; nesting, undo/redo sorting, `40px` default height with size presets, configurable overflow collapse (`...`), HiDPI DIP-consistent placement, and `150 DIP` dynamic AABB away auto-dismiss.

### 📊 Local Usage Analytics & Native System Tray
- Lightweight hourly/daily local usage storage (`today`, `7 days`, `30 days`, `6 months` with automatic rolling retention past 6 months).
- Native System Tray / macOS Menu Bar (`Show Main Window`, `Open Extensions`, `Selection Popup`, `Long-Press Paste`, `Quit`) and optional **Silent Startup** with a brief Apple-style status HUD.

---

## AI Skills: Develop Extensions & Rules

MioClip provides two official AI Skills (Cursor, Claude Code, Antigravity, Windsurf, Cline, Copilot, ChatGPT) with progressive disclosure references so you can generate production-ready extensions and capture rules in one prompt.

### 1. Install Official Skills

```bash
# Extension developer skill (.mioclipext / # mioclip YAML snippets)
npx skills add mioclip/mioclip-extensions

# Capture rules developer skill (mioclip.rules/v1 JSON packs)
npx skills add mioclip/mioclip-rules
```

Both skills use progressive disclosure (`SKILL.md` + `references/`), so install the full skill directory via `npx skills add` rather than pasting `SKILL.md` alone. For web chats without CLI access, download the folder directly:
- **Extensions Skill**: [`skills/mioclip-extension-developer/`](https://github.com/mioclip/mioclip-extensions/tree/main/skills/mioclip-extension-developer)
- **Rules Skill**: [`skills/mioclip-rules-developer/`](https://github.com/mioclip/mioclip-rules/tree/main/skills/mioclip-rules-developer)

### 2. Develop Extensions

- **Instant Snippet Install**: Ask your AI to output a `# mioclip` YAML snippet, then simply select the YAML text on screen — MioClip detects it and pops up an **Install Extension** button.
- **Package Development (`.mioclipext`)**: Place `MyTool.mioclipext/Config.yaml` (plus optional JS/SVG files) under `%LOCALAPPDATA%\com.unifan.mioclip\extensions\` for live debugging.
- **Validate & Contribute**: Keep extensions in your own repo via an **External Registry PR** (`registry/<identifier>.yaml` in [`mioclip/mioclip-extensions`](https://github.com/mioclip/mioclip-extensions), with an official `submit-registry-pr` Action that auto-opens PRs on every Release), or submit lightweight extensions directly under `extensions/` (add `author: { name, url }` for clickable attribution).
- **Guides**: [Developer Docs](https://mioclip.github.io/dev/) · [Submit & Publish](https://mioclip.github.io/dev/submit/) · [AI Skill Guide](https://mioclip.github.io/dev/ai-skill/) · [Extensions Store](https://mioclip.github.io/extensions/)

### 3. Develop Capture Rules (`mioclip.rules/v1`)

- Use the Rules Skill to generate JSON manifests covering per-app capture modes (`disabled` / `non-invasive` / `clipboard`), terminal-safe shortcuts (e.g. `Ctrl+Shift+C` / `Ctrl+Insert`), gesture suppression, borderless titlebar insets, and URL exclusions (`!` whitelist, `*` wildcards, `regex:`).
- **Test Locally**: Drag and drop your `.json` file into **Rules → Subscriptions** (or subscribe via an HTTPS URL / `mioclip://subscribe-rules?url=...`).
- **Contribute**: Open a PR against [`mioclip/mioclip-rules`](https://github.com/mioclip/mioclip-rules). Full schema: [Rules Authoring Spec](https://mioclip.github.io/dev/rules/).

---

## Tech Stack

- **Language**: [Rust 2024 Edition](https://www.rust-lang.org/) (MSRV 1.92+)
- **UI Runtime**: [NSH (`nsh` 0.11.1)](https://github.com/longbridge/nsh) (Pure Rust Direct2D / Metal native UI, zero JavaScript UI VM)
- **Script Engine**: Embedded [QuickJS](https://bellard.org/quickjs/) (`quickjs-jit`) for PopClip/MioClip extension scripts
- **Windows Integration**: Raw Win32 Hooks, UI Automation (`TextPattern2`), COM/OLE DataObject, Native Tray & Global Hotkeys
- **Networking & Serialization**: `ureq` (`rustls` + platform verifier), `serde`, `serde_json`, `yaml_serde`

---

## Development & Build

Requires **Rust 1.92+** and **NSH CLI (`nsh` 0.11.1)**.

```powershell
# Launch MioClip in development mode (uses real %LOCALAPPDATA%\com.unifan.mioclip config)
nsh run

# Check pure-Rust NSH app compilation
nsh check

# Run NSH test suite (cargo test + headless UI tests)
nsh test

# Run all Rust workspace tests and clippy checks
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Build fast local dev Windows executable (target/debug/MioClip.exe)
pwsh -NoProfile -File scripts/build-exe.ps1

# Build release package (.nsh/out/MioClip.zip)
nsh package --target windows
```

Diagnostic probes in [`crates/mioclip-core`](crates/mioclip-core/examples) & [`crates/mioclip-ext`](crates/mioclip-ext/examples):

```powershell
scripts\dev.bat -Example clipprobe   # Inspect clipboard contention & lock holder
scripts\dev.bat -Example spike       # Trace each tier of a live selection capture
scripts\dev.bat -Example hooktest    # Verify low-level global mouse hook latency
scripts\dev.bat -Example corpus      # Batch-validate extension manifests
python scripts\update_tld.py         # Sync IANA top-level domain table
```

---

## Documentation

- [NSH Desktop Architecture & Sync Boundaries](docs/NSH.md)
- [Product Requirements & Behavior](docs/REQUIREMENTS.md)
- [Selection Capture & Popup Logic](docs/POPUP_LOGIC.md)
- [App / URL Rules & Subscriptions](docs/RULES.md)
- [Extensions & QuickJS API Guide](docs/EXTENSIONS.md)
- [UI Extensions & Result Cards Guide](docs/RESULT_CARDS.md)
- [Tools & Maintenance](docs/TOOLS.md) · [Icons](docs/ICONS.md) · [Roadmap](docs/ROADMAP.md)

---

## License & Acknowledgements

Licensed under [GPL-3.0](LICENSE).

Selection-capture heuristics and Win32 edge-case workarounds draw from [selection-hook](https://github.com/0xfullex/selection-hook) (MIT); see [NOTICE](NOTICE). Extension semantics align cleanly with [PopClip](https://www.popclip.app).

Community discussion and feedback: [QQ Group](https://qm.qq.com/q/7HQbCOH2mY) · [LINUX DO](https://linux.do).
