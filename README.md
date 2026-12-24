https://github.com/user-attachments/assets/e6093967-b928-4fc1-a837-b2071c18d9e9

<div align="center">
  <p><img src="icon.png" width="96" alt="MioClip Logo" /></p>
  <h1>MioClip</h1>
  <p><strong>The PopClip Experience, Built Natively for Windows — High-Performance Selection Toolbar</strong></p>
  <p>Powered by Rust + <a href="https://github.com/longbridge/nsh"><code>NSH</code></a> Direct2D · Zero Electron / WebView · PopClip-Compatible · 0% Idle CPU · Ultra-Low Tray Memory</p>

  <p>
    <a href="https://github.com/mioclip/mioclip/releases/latest"><img src="https://img.shields.io/github/v/release/mioclip/mioclip?style=flat-square&logo=github&logoColor=white&label=Release&labelColor=18181b&color=007AFF" alt="Latest Release" /></a>
    <a href="https://github.com/mioclip/mioclip/releases"><img src="https://img.shields.io/github/downloads/mioclip/mioclip/total?style=flat-square&label=Downloads&labelColor=18181b&color=248A3D" alt="Downloads" /></a>
    <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2024%20(1.92+)-ea580c?style=flat-square&logo=rust&logoColor=white&labelColor=18181b" alt="Rust 2024" /></a>
    <a href="https://github.com/longbridge/nsh"><img src="https://img.shields.io/badge/UI-NSH%20Native-6366f1?style=flat-square&labelColor=18181b" alt="UI: NSH Native" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-0ea5e9?style=flat-square&labelColor=18181b" alt="License: GPL-3.0" /></a>
    <a href="https://linux.do"><img src="https://img.shields.io/badge/Community-LINUX%20DO-0066FF?style=flat-square&labelColor=18181b" alt="LINUX DO Community" /></a>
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

Built with **pure Rust** and the **NSH (`nsh` 0.11.0)** Direct2D native UI runtime, MioClip eliminates Electron/WebView bloat completely, achieving **0 idle wakeups/sec**, **0% idle CPU**, and **ultra-low memory footprint** in the background tray.

---

## Three Non-Negotiable Principles

1. **Zero Focus Stealing.** Activating the source window must never happen when showing the action bar—otherwise the user's text selection collapses and actions fail.
2. **Zero Intrusion.** Never pop up when nothing is selected; stay silent in full-screen games, presentations, and remote-desktop windows; yield whenever the user presses shortcuts themselves.
3. **Lossless Clipboard Preservation.** When falling back to clipboard capture, MioClip backs up and restores every clipboard format—including rich text, images, metafiles, and custom formats.

---

## Installation

Visit the [Official Website](https://mioclip.github.io/) or [GitHub Releases](https://github.com/mioclip/mioclip/releases/latest) to download:

- **Windows Installer (`*-setup.exe`)** *(recommended)*: Standard Inno Setup installer with start-menu shortcut, `mioclip://` one-click web install protocol registration, `.mioclipextz` file associations, and clean uninstall.
- **WinGet**: Install or upgrade from PowerShell with `winget install Unifan.MioClip` (manifest PR in progress).
- **Portable Archive (`*-windows-x86_64.zip`)**: Extract anywhere and run `MioClip.exe` alongside its `nsh/` resource folder. Note: portable builds do not write to the registry, so use the in-app **Discover** tab or **Extensions → Install from URL** instead of `mioclip://` web one-click install.
- **Built-in Signed Updater**: Automatic update checks with priority mirror switching and signature verification.

User settings are stored under `%LOCALAPPDATA%\com.unifan.mioclip\` (with syncable `settings.json`, `rule_subscriptions.json`, `rules\`, and `extensions\` at the root, and machine-local `locals.json`, `secrets.json`, `cloud_sync.json`, `stats.json`, `mioclip.log`, `icon-cache\`, `store_cache\`, `storage\`, `data\`, and `rules_cache\` isolated under `local\`).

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

### 🧩 PopClip-Compatible Extensions, In-App Store & Embedded QuickJS (v0.5.0)
- **In-App Extension Store (`Discover` Tab) & Updates**: Virtualized browsing, custom third-party HTTPS/loopback store sources, 6-hour per-source disk cache with mirror fallback, and one-shot startup update checks (subtle indicator dot on the sidebar & `Update extensions` button with a selectable batch update modal).
- **150+ Official Extensions**: Supports `.mioclipextz` / `.popclipextz` packages (YAML / JSON configs), URL templates, keystroke sequences, Shell/PowerShell actions, JS Modules (`module: main.js`), and sandboxed QuickJS (`mioclip.fetch` with 15s default timeout, SSE streaming `onChunk` + 10s `idleTimeout`, `XMLHttpRequest`, `mioclip.showImage` native SVG/WebP/GIF preview bubbles with 1-click copy preserving GIF animation, `file`/`folder` requirements + `mioclip.openPath`, `mioclip.fs`, `mioclip.storage`, `mioclip.openHtml`, `capture html` + GFM table Markdown conversion, cooperative spinner-click cancel).
- **Upgraded Result Bubbles & Loading Pill**: Native Markdown rendering, scrollable long content, detach/pin floating windows (`detach` / `alwaysOnTop` / `pinned`), tray recall (**Show Last Result**), and slow actions collapsing into a cancellable loading pill.
- **Per-Extension App Filter, Source Viewer & Diagnostic Log Viewer**: Visual allow/deny app filtering per extension, upgraded source viewer (`Copy as Snippet`), and a bounded `5 MiB` diagnostic log modal (searchable source picker incl. `ext:<id>`, level filters, and per-device verbose logging toggle).
- **Iconify Online Icons, DPAPI Secrets & UI Scale**: `iconify:<prefix>:<name>` online icon search with local disk cache & mirror fallback, Windows DPAPI-encrypted `local/secrets.json`, and 100%–150% per-device interface scaling.
- **Cascading Horizontal Submenus & Nested Folders**: Up to 4 levels deep with hover expansion, single-item `auto unwrap`, user-toggleable `submenu option`, and popclip-style icon modifiers (`preserve-color`, `svg:`, `file:<rel>.svg`, `square`/`circle`/`monospaced`).
- **Streamlined Extension Center**: Built-in **Cut** extension, direct drag-and-drop reordering & nesting, keyboard layout undo/redo (`Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y`), empty folders without disclosure chevrons, smart insert near selection with auto-scroll, duplicate extension, clickable links in option descriptions, and `mioclip version` upgrade prompts.
- **Tuned Floating Bar Ergonomics**: Default `40px` height with size presets (`Compact` / `Standard` / `Large` / `Extra Large`, min `32px` text button width), configurable max visible item count with overflow collapse (`...`), standalone **Trigger & Position** settings tab, HiDPI DIP-consistent placement & edge flipping, synced Tooltip Speed, keyboard input auto-dismiss, and `150 DIP` dynamic AABB away auto-dismiss.

### 📊 Local Usage Analytics & Native System Tray
- Lightweight hourly/daily local usage storage (`today`, `7 days`, `30 days`, `6 months` with automatic rolling retention past 6 months).
- Native Windows System Tray (`Show Main Window`, `Open Extensions`, `Selection Popup`, `Long-Press Paste`, `Quit`) and optional **Silent Startup** with a brief Apple-style status HUD.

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

Or reference the raw `SKILL.md` URLs directly in your AI tool:
- **Extensions Skill**: `https://raw.githubusercontent.com/mioclip/mioclip-extensions/main/skills/mioclip-extension-developer/SKILL.md`
- **Rules Skill**: `https://raw.githubusercontent.com/mioclip/mioclip-rules/main/skills/mioclip-rules-developer/SKILL.md`

### 2. Develop Extensions

- **Instant Snippet Install**: Ask your AI to output a `# mioclip` YAML snippet, then simply select the YAML text on screen — MioClip detects it and pops up an **Install Extension** button.
- **Package Development (`.mioclipext`)**: Place `MyTool.mioclipext/Config.yaml` (plus optional JS/SVG files) under `%LOCALAPPDATA%\com.unifan.mioclip\extensions\` for live debugging.
- **Validate & Contribute**: Run `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/validate.ps1` in [`mioclip/mioclip-extensions`](https://github.com/mioclip/mioclip-extensions) and open a PR (add `author: { name, url }` for clickable creator attribution on the official store).
- **Guides**: [Developer Docs](https://mioclip.github.io/dev/) · [AI Skill Guide](https://mioclip.github.io/dev/ai-skill/) · [Extensions Store](https://mioclip.github.io/extensions/)

### 3. Develop Capture Rules (`mioclip.rules/v1`)

- Use the Rules Skill to generate JSON manifests covering per-app capture modes (`disabled` / `non-invasive` / `clipboard`), terminal-safe shortcuts (e.g. `Ctrl+Shift+C` / `Ctrl+Insert`), gesture suppression, borderless titlebar insets, and URL exclusions (`!` whitelist, `*` wildcards, `regex:`).
- **Test Locally**: Drag and drop your `.json` file into **Rules → Subscriptions** (or subscribe via an HTTPS URL / `mioclip://subscribe-rules?url=...`).
- **Contribute**: Open a PR against [`mioclip/mioclip-rules`](https://github.com/mioclip/mioclip-rules). Full schema: [Rules Authoring Spec](https://mioclip.github.io/dev/rules/).

---

## Tech Stack

- **Language**: [Rust 2024 Edition](https://www.rust-lang.org/) (MSRV 1.92+)
- **UI Runtime**: [NSH (`nsh` 0.11.0)](https://github.com/longbridge/nsh) (Pure Rust Direct2D native UI, zero JavaScript UI VM)
- **Script Engine**: Embedded [QuickJS](https://bellard.org/quickjs/) (`quickjs-jit`) for PopClip/MioClip extension scripts
- **Windows Integration**: Raw Win32 Hooks, UI Automation (`TextPattern2`), COM/OLE DataObject, Native Tray & Global Hotkeys
- **Networking & Serialization**: `ureq` (`rustls` + platform verifier), `serde`, `serde_json`, `yaml_serde`

---

## Development & Build

Requires **Rust 1.92+** and **NSH CLI (`nsh` 0.11.0)**.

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
- [Tools & Maintenance](docs/TOOLS.md) · [Icons](docs/ICONS.md) · [Roadmap](docs/ROADMAP.md)

---

## License & Acknowledgements

Licensed under [GPL-3.0](LICENSE).

Selection-capture heuristics and Win32 edge-case workarounds draw from [selection-hook](https://github.com/0xfullex/selection-hook) (MIT); see [NOTICE](NOTICE). Extension semantics align cleanly with [PopClip](https://www.popclip.app).

Community discussion and open-source promotion on [LINUX DO](https://linux.do).
