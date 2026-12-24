https://github.com/user-attachments/assets/214e61ce-216a-46f3-bc83-5e834202355a

<div align="center">
  <p><img src="icon.png" width="96" alt="MioClip Logo" /></p>
  <h1>MioClip</h1>
  <p><strong>对标 macOS PopClip 的 Windows 原生高性能划词工具条与效率动作中心</strong></p>
  <p>Rust + NSH 原生 Direct2D 渲染 · 无 Electron / WebView · 兼容 PopClip 扩展 · 后台 0% 空闲 CPU · 极低常驻内存</p>

  <p>
    <a href="https://github.com/mioclip/mioclip/releases/latest"><img src="https://img.shields.io/github/v/release/mioclip/mioclip?style=flat-square&logo=github&logoColor=white&label=Release&labelColor=18181b&color=007AFF" alt="Latest Release" /></a>
    <a href="https://github.com/mioclip/mioclip/releases"><img src="https://img.shields.io/github/downloads/mioclip/mioclip/total?style=flat-square&label=Downloads&labelColor=18181b&color=248A3D" alt="Downloads" /></a>
    <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2024%20(1.92+)-ea580c?style=flat-square&logo=rust&logoColor=white&labelColor=18181b" alt="Rust 2024" /></a>
    <a href="https://github.com/longbridge/nsh"><img src="https://img.shields.io/badge/UI-NSH%20Native-6366f1?style=flat-square&labelColor=18181b" alt="UI: NSH Native" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-0ea5e9?style=flat-square&labelColor=18181b" alt="License: GPL-3.0" /></a>
    <a href="https://linux.do"><img src="https://img.shields.io/badge/Community-LINUX%20DO-0066FF?style=flat-square&labelColor=18181b" alt="LINUX DO 社区" /></a>
    <a href="https://rustyard.store/apps/mioclip/"><img src="https://rustyard.store/badge.svg" height="20" alt="Listed on Rustyard" /></a>
  </p>

  <p>
    <a href="./README.md">English</a> ·
    <strong>简体中文</strong> ·
    <a href="https://mioclip.github.io/zh/">官方网站</a> ·
    <a href="#安装与下载">安装与下载</a> ·
    <a href="#界面预览">界面预览</a> ·
    <a href="#核心特性">核心特性</a> ·
    <a href="#ai-skill开发扩展与规则">AI Skill</a> ·
    <a href="#开发与构建">开发与构建</a>
  </p>

  <p>
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/banner-zh-dark.png" />
      <img src="docs/screenshots/banner-zh.png" width="860" alt="MioClip 主界面概览" />
    </picture>
  </p>
</div>

`MioClip` 是专为 Windows 打造的高性能原生划词效率工具条（对标 macOS PopClip 并兼容其扩展生态）：在任意应用程序中选中文本，光标旁即刻浮出轻量工具条，一键完成搜索、翻译、复制、打开链接、格式化或自定义 QuickJS / Shell 工作流。

底层全部采用 **纯 Rust** 与 **NSH (`nsh` 0.11.0)** Direct2D 原生渲染打造，彻底摒弃 Electron 与 WebView 运行时。后台托盘静默常驻时可达 **每秒 0 次唤醒**、**0% 空闲 CPU 占用** 与 **极低常驻内存**。

---

## 三条不可妥协的原则

1. **绝不抢焦点**：弹出工具条时绝不激活或夺取前台窗口焦点，避免源程序选区消失导致动作失效。
2. **绝不打扰**：未选中文本不误弹；全屏游戏、演示模式与远程控制软件中自动静默；用户主动快捷键操作时自动让路。
3. **绝不破坏**：剪贴板取词回退时会备份并完整还原所有格式（包括富文本、图片、图元与自定义剪贴板格式）。

---

## 安装与下载

前往 [MioClip 官网](https://mioclip.github.io/zh/) 或 [GitHub Releases 最新发布页](https://github.com/mioclip/mioclip/releases/latest) 下载：

- **Windows 安装包（`*-setup.exe`）**（推荐）：标准 Inno Setup 安装程序，支持开始菜单快捷方式、`mioclip://` 网页一键安装协议注册、`.mioclipextz` 文件关联与规范卸载。
- **WinGet 包管理器**：在 PowerShell 中执行 `winget install Unifan.MioClip`（包清单 PR 审核中）。
- **免安装便携版（`*-windows-x86_64.zip`）**：解压后保持 `MioClip.exe` 与同级 `nsh/` 目录完整即可直接运行。注意：便携版不写注册表，不支持网页一键安装（请在客户端内使用「发现扩展」商店或「扩展 → 通过链接安装」）。
- **应用内签名热更新**：内置国内镜像优先级切换与签名校验，检查、下载与重启更新一键完成。

配置保存在 `%LOCALAPPDATA%\com.unifan.mioclip\`（根目录存放可同步的 `settings.json`、`rule_subscriptions.json`、`rules\`、`extensions\`；`local\` 子目录隔离仅限本机的 `locals.json`、`secrets.json`、`cloud_sync.json`、`stats.json`、`mioclip.log`、`icon-cache\`、`store_cache\`、`storage\`、`data\`、`rules_cache\`）。

---

## 界面预览

| 概览面板与实时工具条预览 | 扩展中心与拖拽排序 |
| :---: | :---: |
| ![概览与工具条预览](docs/screenshots/readme-overview.png) | ![扩展中心](docs/screenshots/readme-extensions.png) |
| **应用 / 网址规则与官方规则订阅** | **使用统计与近 6 个月趋势分析** |
| ![规则订阅与过滤](docs/screenshots/readme-rules.png) | ![使用统计与趋势分析](docs/screenshots/readme-stats.png) |
| **常用片段与可视化变量选择器** | **本地备份与 WebDAV / S3 云同步** |
| ![常用片段与可视化变量选择器](docs/screenshots/readme-snippets.png) | ![本地备份与 WebDAV / S3 云同步](docs/screenshots/readme-backup.png) |

---

## 核心特性

### ⚡ 极致高性能架构与后台零消耗
- **Rust + NSH Direct2D 原生绘制**：无 Chromium、无 WebView2，矢量图标与窗口渲染轻快顺滑。
- **零轮询事件驱动**：底层鼠标钩子空闲移动直接滤除（`0 Hz` 空闲唤醒），前后端通过 `EventWaiter` 零线程阻塞通信，收起至托盘后自动压缩工作集，实现 **0% 空闲 CPU** 与 **~1.6–4 MB 常驻内存**。

### 🎯 无感划词捕获与智能可编辑探测
- **多阶渐进捕获管线**：Win32 `Edit` / `RichEdit` / WinForms / Delphi 原生直读与 MSAA 角色/密码检测（密码控件 fail-closed 拦截、零剪贴板扰动）→ UI Automation（支持 `TextPattern` / `TextPattern2` 真实选区换行矩形及 Chromium 冷启动唤醒重试）→ 光标悬停树解析 → OLE 无锁剪贴板 → 带冲突防丢保护的 Win32 剪贴板回退。
- **输入区长按/双击粘贴**：精准区分图片查看器、文件列表、富文本输入框、专业编辑器与终端。

### 🛡️ 声明式规则订阅系统 (`mioclip.rules/v1`)
- 默认内置并自动同步 [MioClip 官方规则集](https://github.com/mioclip/mioclip-rules)，支持远程 HTTPS / `mioclip://` 一键订阅与本地 JSON 规则导入。
- 深度覆盖 Office / WPS、Herdr 与 SSH 终端（自动复制 + `Ctrl+Insert`/`Shift+Insert`）、UU 远程静默、浏览器网址规则（`!` 白名单 / 通配符 / `regex:`）；**用户本地手写规则优先级始终高于订阅规则**。

### 🧩 PopClip 扩展生态、应用内商店与内置 QuickJS（v0.5.0）
- **应用内扩展商店（「发现扩展」）与启动更新检测**：虚拟化列表浏览、自定义第三方 HTTPS / 回环商店源、按源 6 小时磁盘缓存与镜像回退；启动时单次检测扩展更新（侧边栏与「更新扩展」按钮柔和角标提示，弹窗支持勾选、全选、反选批量更新）。
- **150+ 款官方扩展**：兼容 `.mioclipextz` / `.popclipextz` 扩展包（YAML / JSON）、URL 模板、模拟组合键、Shell / PowerShell 脚本、JS Module（`module: main.js`）以及内置 **QuickJS** 异步脚本引擎（`mioclip.fetch` 默认 15s 超时、流式 `onChunk` + 默认 10s `idleTimeout`、`XMLHttpRequest` 垫片、`mioclip.showImage` 原生 SVG/WebP/GIF 图片气泡预览与一键复制保留动图、`file`/`folder` 门禁 + `mioclip.openPath`、`mioclip.fs`、`mioclip.storage`、`mioclip.openHtml` 离线 HTML 预览、`capture html` + GFM 表格转 Markdown、点击加载图标协作取消）。
- **升级版结果气泡与加载胶囊**：原生支持轻量 Markdown 渲染、长内容滚动、独立置顶浮窗（`detach` / `alwaysOnTop` / `pinned`）与托盘「显示上次结果」回看；慢动作自动折叠为可取消加载胶囊。
- **单扩展应用过滤、源码查看器与诊断日志**：可视化配置单个扩展的应用黑白名单；升级版源码查看器（支持复制为 Snippet）；上限 `5 MiB` 的有界诊断日志查看器（支持源筛选含 `ext:<id>`、级别过滤、防抖搜索与本机详细日志开关）。
- **Iconify 在线图标、DPAPI 加密与界面缩放**：支持 `iconify:<prefix>:<name>` 在线图标搜索与本地磁盘缓存多镜像回退；`local/secrets.json` 默认启用 Windows DPAPI 加密存储；支持 100%–150% 分设备界面缩放。
- **多层横向子菜单与嵌套文件夹**：最多支持 4 层悬停展开（移到空白处保持展开），支持 `submenu option` 折叠/平铺切换、单子项 `auto unwrap` 自动直出，以及 `preserve-color` / `svg:` / `file:<rel>.svg` / `square` / `circle` / `monospaced` 图标修饰。
- **高效扩展中心**：内置**剪切（Cut）**动作、列表项直接拖拽排序与入组、纯快捷键撤销/重做排序（`Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y`）、空文件夹自动隐藏箭头、新建文件夹/分隔符优先插在选中项后并自动滚入视野、精简文件夹弹窗、创建副本、选项描述可点击链接以及 `mioclip version` 最低版本升级提示。
- **工具条交互打磨**：默认 `40px` 高度并支持四档 **工具条大小**（`紧凑` / `标准` / `舒适` / `特大`，最小文字宽度统一 `32px`）；可配置最大可见动作数并自动溢出折叠（`...`）；独立 **触发与位置** 设置页签（含水平/垂直偏移与按钮提示速度）；HiDPI 自适应翻转定位、键盘输入自动隐藏及动态 AABB 离开 `150 DIP` 自动隐藏。

### 📊 轻量本地用量统计与原生系统托盘
- 按小时/天轻量存储弹出次数、调用转化率与扩展排行，支持 **今天 / 近 7 天 / 近 30 天 / 近 6 个月** 查看并自动低开销滚动清理超过 6 个月的历史记录。
- 集成原生 Windows 托盘菜单（`显示主界面`、`打开扩展中心`、`划词弹出`、`长按粘贴`、`退出`），支持 **静默启动** 并在屏幕底部展示 Apple Design 风格就绪轻提示。

---

## AI Skill：开发扩展与规则

官方提供两个专为 AI 助手（Cursor / Claude Code / Antigravity / Windsurf / Cline / Copilot / ChatGPT）定制的 **Skill**（渐进式披露结构，按需加载规范），一句话即可生成高质量扩展或取词适配规则集。

### 1. 安装官方 Skill

```bash
# 扩展开发 Skill（.mioclipext / # mioclip YAML 代码片段）
npx skills add mioclip/mioclip-extensions

# 规则订阅 Skill（mioclip.rules/v1 JSON 规则集）
npx skills add mioclip/mioclip-rules
```

也可以直接将 `SKILL.md` 原始链接喂给 AI 助手：
- **扩展开发 Skill**：`https://raw.githubusercontent.com/mioclip/mioclip-extensions/main/skills/mioclip-extension-developer/SKILL.md`
- **规则订阅 Skill**：`https://raw.githubusercontent.com/mioclip/mioclip-rules/main/skills/mioclip-rules-developer/SKILL.md`

### 2. 开发扩展

- **划词即装（Snippet）**：让 AI 输出以 `# mioclip` 开头的 YAML 代码块，在屏幕上直接选中该代码块即可弹出 **「安装扩展」** 按钮一键生效。
- **扩展包开发（`.mioclipext`）**：在 `%LOCALAPPDATA%\com.unifan.mioclip\extensions\` 下新建 `MyTool.mioclipext/Config.yaml`（可附带 JS / SVG）进行本地实时调试。
- **校验与收录**：在 [`mioclip/mioclip-extensions`](https://github.com/mioclip/mioclip-extensions) 中运行 `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/validate.ps1` 校验通过后提 PR（加上 `author: { name, url }` 可在官网扩展中心展示可点击作者署名）。
- **相关文档**：[开发文档](https://mioclip.github.io/zh/dev/) · [AI Skill 指南](https://mioclip.github.io/zh/dev/ai-skill/) · [扩展中心](https://mioclip.github.io/zh/extensions/)

### 3. 开发取词规则（`mioclip.rules/v1`）

- 用规则 Skill 生成 JSON 清单，涵盖应用取词策略（完全静默 / 无感取词 / 剪贴板增强）、终端安全快捷键（如 `Ctrl+Shift+C` / `Ctrl+Insert`）、手势抑制、无边框标题栏避让与网址排除规则（`!` 白名单、`*` 通配符、`regex:`）。
- **本地测试**：将 `.json` 文件拖入客户端 **规则 → 订阅** 导入，或通过 HTTPS 链接 / `mioclip://subscribe-rules?url=...` 订阅。
- **贡献规则**：向 [`mioclip/mioclip-rules`](https://github.com/mioclip/mioclip-rules) 提交 PR。完整字段说明见 [规则订阅开发规范](https://mioclip.github.io/zh/dev/rules/)。

---

## 技术栈

- **核心语言**：[Rust 2024 Edition](https://www.rust-lang.org/) (MSRV 1.92+)
- **桌面框架**：[NSH (`nsh` 0.11.0)](https://github.com/longbridge/nsh)（纯 Rust Direct2D 原生界面渲染，无前端 JS UI 运行时）
- **脚本运行时**：内嵌 [QuickJS](https://bellard.org/quickjs/)（`quickjs-jit`，仅用于 PopClip / MioClip 扩展动作脚本）
- **Windows 底层集成**：Win32 鼠标/键盘钩子、UI Automation (`TextPattern2`)、COM/OLE 数据对象、原生托盘与全局热键
- **网络与序列化**：`ureq`（`rustls` + 系统根证书校验）、`serde`、`serde_json`、`yaml_serde`

---

## 开发与构建

需要 **Rust 1.92+** 与 **NSH CLI (`nsh` 0.11.0)**。

```powershell
# 启动开发模式（读取当前 %LOCALAPPDATA%\com.unifan.mioclip 配置）
nsh run

# 检查纯 Rust NSH 应用编译
nsh check

# 运行 NSH 全量测试（cargo test 与无头 UI 集成测试）
nsh test

# 运行全部 Rust 工作区测试与 Clippy 静态检查
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# 快速构建本地调试版 Windows 可执行文件 (target/debug/MioClip.exe)
pwsh -NoProfile -File scripts/build-exe.ps1

# 打包发布版 (.nsh/out/MioClip.zip)
nsh package --target windows
```

诊断探针与工具（位于 [`crates/mioclip-core`](crates/mioclip-core/examples) 与 [`crates/mioclip-ext`](crates/mioclip-ext/examples)）：

```powershell
scripts\dev.bat -Example clipprobe   # 诊断剪贴板占用程序与耗时
scripts\dev.bat -Example spike       # 实测单次划词链路每一层耗时与结果
scripts\dev.bat -Example hooktest    # 底层全局鼠标钩子事件自检
scripts\dev.bat -Example corpus      # 批量解析验证扩展配置语料
python scripts\update_tld.py         # 从 IANA 同步最新顶级域名表
```

---

## 文档导航

- [NSH 桌面架构与配置同步边界](docs/NSH.md)
- [产品需求与行为定义](docs/REQUIREMENTS.md)
- [选区捕获与弹出逻辑设计](docs/POPUP_LOGIC.md)
- [应用/网址过滤与规则订阅规范](docs/RULES.md)
- [扩展开发与 QuickJS API 指南](docs/EXTENSIONS.md)
- [工程工具](docs/TOOLS.md) · [图标规范](docs/ICONS.md) · [演进路线图](docs/ROADMAP.md)

---

## 致谢与开源许可

遵循 [GPL-3.0](LICENSE) 开源许可协议。

选区捕获启发与部分 Win32 适配逻辑移植自 [selection-hook](https://github.com/0xfullex/selection-hook)（MIT），详情见 [NOTICE](NOTICE)；扩展配置语义参考并兼容 [PopClip](https://www.popclip.app)。

社区交流与开源推广感谢 [LINUX DO](https://linux.do) 社区支持。
