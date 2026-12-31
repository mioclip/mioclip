# 更新日志

本文件记录 MioClip 的所有重要变更。

格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循[语义化版本规范](https://semver.org/lang/zh-CN/)。

## [0.9.0] - 2026-12-31

### 新增
- **Linux 桌面完整适配与便携打包**：补齐 Linux（X11 / GTK 4）桌面端能力，包括剪贴板监听、快捷工具条触发、截图与 OCR 集成、带屏幕缩放与坐标校验的 AT-SPI2 选区捕获、复用浮层窗口与 X11 tooltip 提示，以及 Linux 便携包构建工作流。
- **原生 Diff 差异对比气泡与组件（`mioclip.showDiff` / `ui.diff`）**：新增纯 Rust 中英文词/字级 Diff 引擎（超长文本自动回退行级对比）与声明式 `UiNode::Diff` 原语，支持 **行内（Inline）**、**分栏（Split）** 与 **结果（Result）** 一键切换、流式 `patchNode` 实时更新、删增字符统计，并在扩展未显式指定 `mode` 时自动记住本次运行期间用户上次选择的行内/分栏视图（#24）。
- **静默启动三档模式**：将「设置 → 启动与系统 → 静默启动」升级为三档——**关闭**（正常显示主窗口）、**卡片提示**（不弹主窗口、显示启动就绪提示卡）与**完全静默**（直接进托盘/菜单栏，不弹主窗口与 Startup HUD），完整兼容旧版布尔配置无需迁移（#23）。
- **Windows UAC 提权自更新**：支持安装于受保护目录时的 Windows UAC 提权自动更新安装流程。
- **服务/命令流式 UI、原生加载胶囊与自适应多行输入**：跨扩展服务调用与命令支持实时流式输出 `showUI` / `showText`；无打开窗口时独立 `mioclip.toast(..., "loading")` 自动复用原生悬浮状态胶囊动画；多行 `input` 支持按 `style.maxHeight` 自动增高并在配置 `on.submit` 时支持 `Enter` 提交、`Shift+Enter` / `Alt(Option)+Enter` 换行。

### 变更
- **设置项去重**：移除「常规设置」中重复的「新手引导」入口（统一保留在「关于」页）。
- **Linux 系统包自更新保护**：在通过系统包管理器安装的 Linux 环境下禁用应用内自更新，避免权限冲突。

### 修复
- **Windows 结果气泡中文粗细混排修复**：为 Windows 显式配置语言感知的字体回退栈（`Segoe UI` → `Microsoft YaHei UI` / `Microsoft JhengHei UI` / `Yu Gothic UI`）并将结果气泡纯文本正文统一为标准 `Regular (400)` 字重，修复英文系统/界面下中文字形与粗细不一的问题（#21）。
- **Linux X11/GTK4 焦点、定位与引导交互修复**：保留浮层窗口标题、拦截 16ms 抢焦误关闭、稳定 X11 避让定位，并修复 Linux 下动作点击与新手引导手势交互。
- **动作条生命周期、右键菜单切换与下载隔离修复**：为 `trigger_actions` 记录 `bar_shown_at` 与浮层关闭保护、支持右键菜单一键切换、为 `mioclip.download` 隔离独立 HTTP Agent 并设置 10s 空闲超时，同时修复设置重载代际竞争问题。

## [0.8.0] - 2026-12-30

### 新增
- **竖向子菜单布局与动作条/工具条尺寸独立配置**：动作条与快捷工具条支持配置竖向子菜单布局，内置防出屏越界裁剪、超长自动缩高、向左级联连贯展开及主页实时预览；工具条尺寸（`tools_bar_size`）与动作条尺寸拆分为独立配置项。
- **通用 Rust 拼音搜索**：基于 `ib-matcher` 为内置搜索框接入简繁中文全拼与首字母搜索，并向 JS 扩展暴露 `mioclip.text.pinyinFilter(items, query)`。
- **UI 引擎新增 `contextMenu`、`fileDrop`、`on.paste` 与 `Slider`**：支持行/节点原生右键菜单 `contextMenu`、拖入文件与文件夹（`on.fileDrop`）、窗口级 `on.paste`（`Ctrl/Cmd+V` 粘贴图片/文件/文本，不干扰输入框编辑），以及原生滑块控件 `slider`（`UiNode::Slider` / `mioclip.ui.slider`）。
- **离线二维码与一维条形码识别（`mioclip.image.scanCodes`）**：纯 Rust 离线支持 `QR_CODE`、`CODE_128`、`EAN_13`、`EAN_8`、`UPC_A`、`CODE_39`，含 Otsu/自适应多通道二值化、静区补白、透明底 RGBA 合成白底、反白码与 90° 旋转识别。
- **文件、回收站、流式多算法哈希与本地图片处理 API**：新增 `mioclip.fs.{mkdir, rename, trash}`（跨平台回收站，含安全边界校验）、支持递归的 `mioclip.fs.readDir`（`recursive`、`maxDepth`、`maxEntries`、`extensions`、`includeDirs`、`relativePath`）、单遍读盘多算法流式 `mioclip.crypto.hashFile`（固定 `256 KiB` 内存、上限 `8 GiB`、`60s` 超时且支持取消），以及 `mioclip.image.{info, process}`（裁剪、旋转、翻转、缩放、灰度与 PNG/JPEG/WebP/GIF 转码）。
- **运行上下文、命令默认开关与旧选项迁移**：新增响应式 `mioclip.context.theme`（`"light"`/`"dark"`）与缓存系统常用目录（`homeDir`、`desktopDir`、`downloadsDir`、`tempDir`）；清单命令支持 `defaultEnabled` 默认启用开关与 `enabled_commands` 覆盖；`populate` 暴露只读 `mioclip.storage`，并新增作用域隔离的 `mioclip.legacyOptions` 迁移辅助接口。
- **诊断日志增强**：将 `tracing` 的警告与错误桥接至诊断日志查看器，重启时保留上一次会话日志，并补齐关键失败路径日志埋点。

### 变更
- **基于系统证书校验的依赖瘦身**：`ureq` 切换为 `rustls-no-provider` + `platform-verifier`（继续保留轻量 `ring`，移除两份内置 `webpki-roots` 根证书表），并将 `base64` 统一收敛至 `0.23`。
- **作用域密钥回退与诊断优化**：简化系统加密不可用时的作用域密钥回退策略，并在 Windows DPAPI 失败日志中补充系统错误描述。

### 修复
- **128×128 高清应用图标提取**：修复 Windows 与 macOS 上应用图标发糊的问题，改为提取完整的 `128×128` 高清图标。
- **代理镜像分片下载兼容修复**：在 `mioclip.download` 中对代理镜像 URL 禁用 HTTP Range 分片并发请求，避免镜像源兼容性失败。
- **归档权限与设置页重载修复**：`mioclip.archive.unzip` 解压时恢复安全的 Unix 文件权限；清理扩展缓存或本地数据后自动重载当前打开的自定义 `settingsUI`。

## [0.7.0] - 2026-12-29

### 新增
- **跨扩展能力协议（`provides` / `services`）与松耦合调用**：扩展清单支持声明标准化能力列表 `provides`（如 `translate.text`、`ocr.image`、`text.edit`、`ai.ask`、`tts.speak`），模块可导出 `services[capability]` 入口（经典 YAML 动作扩展亦支持 `provides` 自动映射）；新增 `mioclip.extensions.list({ provides? })`（含 `version`）、弹窗型 `mioclip.extensions.invoke(id, { service, payload })` 及异步请求-响应型 `await mioclip.extensions.call(id, { service, payload, timeout? })`（统一返回 `{ ok, data?, reason?, error? }`），严格校验 `provides` 声明，注入 `context.{callerExtensionId, serviceMode}`，并支持递归文件夹查找、结果气泡/流式 UI 透传与调用深度防循环保护。
- **交互式区域截图与原生系统 OCR**：新增跨平台选区截图与系统原生 OCR 接口（`mioclip.screen.captureRegion`、`mioclip.ocr.recognize`，Windows WinRT OCR 含暗色背景反色预处理，macOS 13+ Apple Vision 框架），并处理截图/重截时的窗口层级（Z-order）与最小化恢复防误弹主界面。
- **音频播放、TTS 宿主 API 与二进制 `fetch`**：向扩展 JS 暴露 `mioclip.audio.{play, playBase64, speak, stop, isPlaying}`（支持播放本地音频文件且不删除原文件、`http(s)` 链接、base64/data-URI 音频，上限 `16 MiB`，以及系统原生 TTS）；`mioclip.fetch` 新增 `responseType: "base64"`（上限 `16 MiB`），方便社区扩展接入 OpenAI / Azure / 火山 / 硅基流动等 TTS 服务。
- **原生 WebSocket 客户端 API**：新增异步 `mioclip.net.wsConnect(url, { headers?, timeout? })`（支持 `ws://` / `wss://`，复用宿主现有 `tungstenite` + `rustls` 系统证书校验），提供 `send(text)`、`sendBase64(b64)`、`recv(timeoutMs?)`、`close()`、自动 Ping/Pong 处理与脚本退出自动清理（上限 `8` 连接、单消息 `16 MiB`），便于纯 JS 扩展接入 Edge TTS、实时语音等流式服务。
- **OS 原生文本分词与路径行号解析**：新增 `mioclip.text.segment(text, { lang, granularity, detailed, keepPunctuation })`（Windows 常驻 MTA 线程缓存 `WordsSegmenter`、macOS `CFStringTokenizer`、内置零依赖扩展字素簇 `grapheme` 切分与回退引擎，返回 `isWordLike` 字段）；`path`/`file` 触发条件与 `mioclip.openPath` 原生支持剥离行号/行列位置后缀（`:47`、`:47-53`、`:47:12`、`#L47-L53`、`(47,12)`）。
- **剪贴板文件列表、归档压缩与加密 API**：剪贴板监听与读写新增文件列表支持（`mioclip.clipboard.readFiles`/`writeFiles`，Windows `CF_HDROP` / macOS `public.file-url`，`clipboard.change` 推送 `files` 事件）；新增 `mioclip.archive`（`zip`/`unzip`/`list`）、`mioclip.fs.{stat, readDir, copyFile}` 及 `mioclip.crypto`（`md5`/`sha1`/`sha256`/`sha512`/`hmac` 含 `keyEncoding` 支持二进制密钥、`uuid`/`randomBytes`）。
- **镜像感知多线程下载与扩展安装生命周期事件**：`mioclip.download` 支持镜像源自动回退（复用设置中的下载镜像配置与 `mioclip.net.resolveMirrorUrls`）、HTTP Range 多线程并发下载（上限 `64 MiB`，默认 `4` 线程）与节流 `onProgress` 回调（`150ms`）；新增 `extension.installed` 生命周期事件（区分首次安装与升级），便于扩展弹出首次依赖引导向导。
- **可搜索下拉框组件（`combobox`）**：扩展声明式 UI 引擎 `select` 节点支持 `searchable`、`clearable`、`emptyText`、分组与关键词匹配，并新增 `mioclip.ui.combobox` 快捷构造器与宿主 `apple_combobox` 控件。
- **Linux 纯 Rust AT-SPI2 划词捕获层**：新增基于 `zbus` 的 AT-SPI2 选区监听、密码框严格拦截（不调用 `GetText`）、真实可编辑态探测及 GTK 4 懒加载树支持。
- **商店本地扩展「切换至云端」主按钮**：扩展商店中对已本地覆盖安装的扩展提供一键切换回云端商店源按钮。

### 变更
- **macOS 最低系统版本调整为 macOS 13.0+（Ventura）**：统一打包基线（`LSMinimumSystemVersion=13.0`）与 README 说明，对齐原生 Apple Vision OCR 能力。
- **设置页关闭态命令支持手动运行/打开**：禁用快捷工具条开关的扩展命令仍可在设置页点击「打开/运行」，由扩展按需处理。

### 修复
- **Windows 重命名/编辑框拖出选区可编辑态保留**：修复资源管理器重命名或输入框内拖拽超出控件边缘时丢失可编辑态判断的问题。
- **多级子菜单展开方向锁定与向上空间预留**：按最大嵌套深度锁定子菜单方向，避免窄屏/贴边翻转抖动。
- **UI 引擎与交互体验修复**：修复多行 `Input` 写入长文本后自动滚到底部及无法 `flex` 撑满容器的问题；修复 `mioclip.triggerActions` 唤出的动作条生命周期异常导致一闪而过的问题。
- **macOS 权限恢复、中键长按与暗屏截图修复**：覆盖安装后辅助功能/录屏权限统一收口为单按钮重置并主线程重新注册 TCC；macOS 长按中键监听改为后台自动重试，授权后无需重启即可生效；基于原生 AppKit `ClassBuilder` 补齐全屏冻结暗屏选区 OCR 截图（避免额外引入 `NSView`/`NSWindow` feature 带来的包体膨胀）。
- **多屏截图体验与兼容性修复（Windows & macOS）**：Windows 端改用持久离屏缓冲与脏矩形重绘消除双 4K 等高分多屏拖动卡顿，移除初始 `WS_VISIBLE` 消除闪白，拦截 `WM_DPICHANGED` 并显式 `SetWindowPos` 校准定位，且按显示器 DPI 缩放选框线宽与尺寸角标；macOS 端覆写 `constrainFrameRect:toScreen:` 防止菜单栏挤偏窗口、绑定目标 `NSScreen`、改为紧贴 `-R<x,y,w,h>` 传参避免负坐标解析问题，并支持单屏失败容错跳过。

## [0.6.0] - 2026-12-28

### 新增
- **声明式 UI 引擎**：纯 Rust `UiModel` / `UiSession` keyed 增量协调，提供 **19 个正交原语**（新增 `progress` 与带 `shortcut` 提示的 `menu`）、`UiDoc.help` 问号提示、三态 `hidden`（`false`/`true`/`"collapse"`/`"keepSpace"`）、原子 `patchUI(ops[])`（16 种 `UiOp`）、`setUIState`、`toast`、`ViewStack`（`pushUI`/`popUI(doc?)`/`closeUI`）、`scroll`（`filterBy`/`keyboardNav`/`virtualized`/`autoScrollBottom`）、`row`（`on.press`/`hoverBg`）、`col.reorderable`、无边框可缩放窗口（`window.resizable`/`minWidth`/`minHeight`）及 `positionMode`（`cursor`/`remember`/`perScreen`）+ `lockPositionMode`。
- **独立快捷工具条（Tools Bar）与扩展命令**：支持清单 `commands`（`id`/`title`/`mode: panel|silent`/`icon`）、嵌套文件夹与分隔符、独立「工具命令」页签、单命令图标与全局快捷键，并通过沙盒 `populateCommand` 提供动态子菜单（`onCommand` / `commands[id]`）。
- **自定义设置页与常驻事件 VM**：支持 `settings ui: true`（`settingsUI` / `onSettingsAction`）；支持常驻后台事件 VM（`events` + `entitlements`、`onStart`/`onEvent`/`onStop`）及 `mioclip.notifyUI(payload)`（`hostNotify`）向已打开窗口推送实时更新。
- **异步 QuickJS 事件循环、文件对话框与多级存储**：为 `fetch`（流式 `onChunk`）、`download`（`20 MiB` 上限）、`downloadAll`（最多 `32` 任务）、`globalThis.sleep` 与跨平台 `mioclip.dialog.{openFile, openFolder, saveFile}`（单飞锁、30 分钟超时暂停）提供 `async/await` 事件循环；新增 `mioclip.storage.sync`、系统加密 `mioclip.storage.secret`、`keys()`、`mioclip.context.cacheDir`、`mioclip.fs.remove`（文本上限 `4 MiB`、目录配额 `200 MiB`）、`mioclip.clipboard.writeImage` 与 `mioclip.triggerActions`。
- **宿主托管定时器、系统通知与二进制媒体上传链路**：支持窗口级 `UiDoc.timers` / `setMeta.timers`（每视图最多 8 个、`250ms–1h`、压栈自动暂停、关窗自动清理）及零空闲 CPU 的后台 `events: ["timer.minute"]`；支持跨平台 `mioclip.notify`（Windows WinRT Toast、macOS `osascript`、Linux `notify-send`，5 秒 5 条防刷屏限流）；新增按需 `mioclip.clipboard.readImage()`、`mioclip.fs.readBase64` / `writeBase64`（`8 MiB` 上限）及磁盘直传 `mioclip.fetch` 上传（`bodyFile` 与 RFC 7578 `multipart`，`20 MiB` 上限）。
- **原生应用图标提取与图文并显**：支持跨平台 `appicon:<path>`（Windows 解析 `.lnk`/`.exe` 且去除快捷方式角标、macOS `.app`、Linux `.desktop`）与 LRU 缓存响应式泵，新增 `labeled:<icon>` 前缀支持工具条图标+文字并显。
- **防游戏误触中键长按与独立剪贴板热键**：支持中键长按呼出工具条（`300ms`、80ms 滚轮宽限、严格 `6` / 标准 `10` / 宽松 `16 DIP` 灵敏度）、Windows 4 层全屏抑制与 macOS `AXFullScreen` 抑制、按应用工具条规则（`tools_rules`），以及独立「处理剪贴板」快捷键（`clipboard_hotkey`）。
- **交互式首次引导与 macOS 打包**：新增首次使用交互式引导（支持 macOS 辅助功能引导、划词/长按或双击粘贴/工具条 3 步虚拟沙盒演练，并可在「常规设置」与「关于」页随时重开）、macOS Apple Silicon (`arm64`) DMG 构建流程、Windows/macOS `.mioclipextz` 与 `.miocliprules` 文件关联及本地扩展覆盖安装。
- **多语言体系与外置语言包**：采用按需单槽加载的 JSON 本地化架构，内置 **5 种语言**（简体中文 `zh-CN`、繁体中文 `zh-TW`、英语 `en`、德语 `de`、日语 `ja`），支持 Windows / macOS / Linux 自动识别系统语言；支持 `<config_dir>/languages/*.json` 外置语言包覆盖与扩展，并在设置页提供「导出语言模板」与「打开语言目录」快捷按钮（支持第三方文件管理器）（#14）。
- **剪贴板与工具条快捷键独立开关**：「处理剪贴板快捷键」与「工具条快捷键」新增独立启用/停用开关，关闭时保留已录入的快捷键组合。

### 变更
- 升级至 NSH `0.11.1` 与 `resvg` `0.51.0`；引入 `populate`/`populateCommand` LRU VM 缓存（24 槽）、事件 VM 周期性 GC（每 16 次事件）、macOS 闲置内存回收与剪贴板轮询退避、HTTP 连接池、`window_positions` 防抖落盘及流式 UI 原地更新快路径。
- 统一动作条、工具条、扩展中心与 UI 引擎的图标渲染路径，并将内部 `showTitle` 收敛为 `labeled:` 前缀。
- 次要默认快捷键调整为空（`""`）。

### 修复
- 修复 Windows 下悬停带 `appicon:` 图标子菜单时的闪烁问题：按路径前缀 keyed 渲染子菜单面板并 `computed` 隔离单条图标缓存订阅。
- 修复 macOS `mioclip.spawn` 启动 `.app` 应用失败（改用 `open -a`）、`strip_exe_suffix` UTF-8 切片 panic 以及 `window_positions` 防抖刷盘边界问题。
- 修复 `populateCommand` 清洗时丢失 `showTitle` 的问题，并避免动态图标按钮出现双高亮。
- 修复在主窗口上方呼出快捷工具条或自动收起面板时偶发不稳定或误关闭的问题。
- 分段页签升级为逐项测宽自适应，修复德语、英语、日语等长文案重叠及 `760×500` 窄窗裁切问题（#14）。
- 修复非中文环境下动态 JS 扩展动作标题回退顺序，未命中当前语言时优先回退至英文而非中文。
- 补全快捷工具条弹出与全局命令快捷键的使用统计记录，并增加应用退出前的同步刷盘。

## [0.5.1] - 2026-12-24

### 新增
- 扩展批量更新体验升级：将更新提示红点移至「检查更新」按钮并采用更柔和的 Apple 风格圆点，点击可打开支持勾选的批量更新弹窗。

### 变更
- 升级长文本划选与滚轮拖拽机制：改为 **5 秒基础窗口 + 4 秒连续活跃续期**（普通拖拽封顶 15 秒，滚轮或 `I-Beam` 文本光标拖拽封顶 30 秒，中途停滞超 4 秒锁死不可复活）；按住左键滚轮不再清空拖拽状态且自动取消长按误触，并放行首次切入未聚焦窗口且拖出边缘的合法选区（拖标题栏移动/缩放仍严格拦截）。
- 内置官方规则升级至 `v1.3.2`：Herdr 终端 `autoCopyMs` 放宽至 `350ms`，并为 Windows Terminal 补充 `custom` 光标支持、移除受 XAML Islands `WM_NCHITTEST` 影响的 `clientAreaOnly`，修复长按粘贴无法弹出的问题。

### 修复
- 修复 Windows 混合 DPI 多屏环境（如 100% 主屏 + 150% 副屏）下动作条与鼠标位置出现固定偏移的问题，物理坐标与逻辑屏幕坐标换算现与 NSH 多屏布局完全对齐（#9）。
- 修复久置后 Chromium UIA 休眠树首次取词漏弹（有界冷启动重试）以及 Herdr 终端冷唤醒选长文本漏弹（`uia: "skip"` 自动复制快路径提前至跨进程 Win32 探测前，并增加冷唤醒首采保底）。
- 修复短文案按钮 Tooltip 意外竖排换行的问题。

## [0.5.0] - 2026-12-23

### 新增
- 应用内扩展商店（「发现」页签）：支持虚拟化列表浏览、自定义第三方 HTTPS / 本地回环商店源、按源统一的 6 小时磁盘缓存以及镜像自动回退。
- 启动时一次性扩展更新检测：侧边栏红点提示、扩展页顶部可忽略横幅（自动过滤需要更高主程序版本的扩展），并在「设置 → 常规 → 系统与快捷键」提供「启动时检查扩展更新」开关（默认开启）。
- 结果气泡升级：支持 Markdown 渲染、长内容滚动、独立窗口分离/置顶以及快捷召回。
- 工具条溢出折叠（支持最大显示数量设置与屏幕宽度兜底）；慢操作自动折叠为可取消的加载胶囊，并内置网络请求保底超时与流式 10 秒无数据空闲超时。
- 支持按扩展配置生效/排除应用过滤，并升级扩展源码查看器体验。
- 诊断日志查看器（单文件上限 `5 MiB`，每次启动自动重置）：支持实时刷新、可搜索来源下拉筛选、日志级别过滤，以及按设备保存的详细日志开关。
- 新增 WinGet 自动提交工作流与 `ManifestVersion 1.28.0` 初始清单生成脚本。

### 变更
- 捕获链路新增 Win32 `Edit` / `RichEdit` / WinForms / Delphi 选区与可编辑性直读及 MSAA 角色/密码回退，采用失败即阻止（fail-closed）密码保护、严格目标归属校验与超时隔离，在不碰剪贴板的前提下避免 UIA 长阻塞。
- 升级核心框架至 NSH `0.11.0` 与 `quickjs-jit` `0.15.3`。
- 诊断日志搜索增加 `150ms` 防抖并在关闭时清理状态；弹出条与独立气泡关闭后延迟回收闲置工作集内存。

### 修复
- 修复英文界面设置页签文字超框与重叠、最小窗口（`760×500`）下诊断日志弹窗裁切，以及 NSH `hover`/`active` 样式未使用响应式背景闭包的问题。
- 改进 macOS 更新器可执行文件路径记录，并在关闭到托盘时隐藏 Dock 图标。

## [0.4.0] - 2026-12-22

### 新增
- 原生图片与 SVG 气泡预览（`mioclip.showImage`）：支持 SVG、本地图片文件与 Base64（PNG / JPEG / WebP / GIF），预览框最大支持 `640×640`，支持一键复制渲染图片（GIF 自动走 `CF_HDROP` 保留动图）。
- 流式网络请求与实时输出气泡（`mioclip.fetch(..., { onChunk })`）：AI 等扩展可边生成边实时刷新结果气泡，关闭气泡或点击复制时自动取消后台流。
- 本地文件与文件夹路径触发条件（`file` / `folder`）及统一路径打开接口 `mioclip.openPath(path, { reveal })`。
- 扩展文件系统、本地存储与上下文 API：新增 `mioclip.fs`、`mioclip.storage`、`mioclip.context.extensionDir`、按需懒创建的独立数据目录 `mioclip.context.dataDir`，以及 `platform` / `language` / `version` 上下文；`mioclip.run` / `mioclip.spawn` 支持 `cwd`。
- 扩展、动作与选项支持 `platforms` 跨平台声明，扩展中心自动识别并过滤不兼容平台的扩展。

### 变更
- `local/secrets.json` 改用 Windows DPAPI 加密落盘，自动无感兼容旧版明文密钥升级，导出便携备份时自动还原为明文。
- 优化 `showImage` 性能与内存占用：本地图片直读绕过 Base64 编解码、限制最大解码分辨率为 `4096×4096`，并将图片写入剪贴板改为异步执行。
- `show-result` 返回空内容时不再弹出空白结果气泡。

### 修复
- 修复 Windows Terminal（含 TUI 工具如 `pi`、Claude Code）在 UIA 取词失败后虽触发终端自动复制但工具条未弹出的问题，并内置 `windows-terminal` 官方规则（规则集 `v1.2.3`）。

## [0.3.1] - 2026-12-21

### 变更
- 移除主界面快照构建中的 `serde_json::Value` 往返序列化（扩展描述提速约 17–20×），避免主壳层全量快照克隆，并在冷启动完成与界面缩放调小后自动回收闲置工作集内存。
- 重构扩展中心大数据量性能：引入 `Memo` 隔离与 keyed `each` 节点复用、搜索 50ms 防抖（清空立即恢复）、拖拽与弹窗 `HashMap` O(1) 索引，并合并为单一浮动拖拽指示条。
- 应用内更新卡片改为将操作按钮（检查更新、下载更新、取消下载、安装并重启）及下载进度条固定在更新日志上方，并将更新日志放入独立圆角内嵌卡片中。
- 将文件夹图标统一收口到 `ExtensionFolder` 上存储，并提供旧配置自动迁移。

### 修复
- 修复扩展拖动排序时下方“未启用”区域同步出现多余高亮横线的问题（#6），并屏蔽非可拖行响应拖拽目标高亮。
- 修复拖拽目标偏移问题：按行中心点、真实 `1px` 间距与 `26px` 分隔线高度计算，保留 `claim_touches` 捕获前位移，并按 `ui_scale` 换算拖拽距离。

## [0.3.0] - 2026-12-21

### 新增
- 支持 Iconify 在线图标搜索与 `iconify:<prefix>:<name>` 图标格式，内置本地磁盘缓存与多镜像自动回退。
- 在通用设置中新增整体界面缩放下拉菜单（`100%`–`150%`，按设备本地存储），并新增 `48px` 超大工具条尺寸档位。
- 新增中英双语 GitHub Issue 模板（问题反馈、功能建议、应用兼容性、扩展制作请求、扩展收录申请）。

### 变更
- 将工具条大小与位置偏移（`bar size`、`bar offset`、`bar offset x`）迁移到按设备保存的本地配置（`local/locals.json`），并自动从 `v0.2.0` 及更早版本一次性迁移。

### 修复
- 修复未显式声明 `requirements` 的纯子菜单容器（如常用片段）在空白可编辑输入框中无法显示的问题。
- 异步脚本与模块动作执行时新增加载指示器，并修复长文本结果气泡底部圆角被截断的问题。
- 修复在线图标选择器切换图标库查询失败后后续搜索卡死的问题。
- 修复终端自动复制捕获（`read_auto_copy`）在分段写入剪贴板时提前退出导致的偶发漏弹问题。
- 修复 JavaScript 扩展中 `mioclip.sleep()` 从脚本启动而非调用时刻开始计时的问题。

## [0.2.0] - 2026-12-20

### 新增
- 对齐 PopClip 核心工作流：支持静态/动态子菜单（折叠、自动展开、平铺三种模式）、嵌套扩展文件夹、`CF_HTML` 读取、片段安装器、内置剪切动作，以及点击反馈与提示速度预设。
- 新增工具条显示尺寸预设、子菜单悬停保持展开、鼠标移出 150 DIP 自动收起、按键自动关闭，以及独立的“触发与位置”设置页签。

### 变更
- 升级至 NSH `0.10.1`，简化新建文件夹/分隔符流程（就近插入并支持键盘撤销/重做排序），并将结果气泡字号调整至 14px。
