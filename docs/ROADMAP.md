# mioclip 开发计划与进度

> 状态口径：**已完成** = 代码合入 + 测试通过 + 发布或实机验证；**进行中/部分完成** = 核心代码已就绪但仍有明确缺口；**已规划** = 方向已确认，待逐项确认设计后实施。
> 最后更新：2026-12-31（当前版本：`v0.9.0`）

---

## 架构与里程碑总览（截至 v0.9.0）

当前技术栈为纯 Rust（edition 2024，`resolver = "3"`）+ **NSH (`0.11.1`)** + **`resvg` (`0.51.0`)** + **`quickjs-jit`**，工作区采用 5-crate 单向分层：

- `mioclip-app` —— 桌面主界面、动作条、工具条、声明式 UI 引擎、托盘、设置、安装器、同步与更新（NSH）
- `mioclip-runtime` —— 配置读写、规则订阅、同步边界与运行时状态协调
- `mioclip-core` —— 选区捕获引擎（钩子、手势、Win32/MSAA 直读、UIA / `ElementFromPoint` / OLE 剪贴板兜底）
- `mioclip-ext` —— 扩展配置解析、匹配管线、URL 模板、按键翻译（纯函数）
- `mioclip-exec` —— 动作执行、UI 引擎协议与事务模型、异步 QuickJS / 对话框 / 存储 / 事件 VM 宿主

| 领域 | 现状 | 说明 |
|---|---|---|
| **选区引擎（Windows / Linux）** | ✅ 已完成 | Windows：Win32 `Edit`/`RichEdit`/WinForms/Delphi 直读 + MSAA 角色/密码检测（fail-closed）→ UIA（含 Chromium 冷启动唤醒重试）→ `ElementFromPoint` → OLE/Win32 剪贴板兜底；Linux：纯 Rust `zbus` AT-SPI2 监听（密码框严格拦截、真实可编辑态探测、GTK 4 懒加载树） |
| **桌面界面、工具条与引导** | ✅ 已完成 | NSH 主窗口 + 动作条（支持竖向子菜单与防出屏）+ 独立 **Tools Bar**（独立尺寸、中键长按防游戏误触、热键、`tools_rules`）、独立剪贴板热键、简繁拼音搜索、交互式首次使用引导、UI 缩放、5 语言 i18n 与外置语言包 |
| **声明式 UI 引擎与扩展生态** | ✅ 已完成 | 21 个原语（含 `diff` / `slider` / `menu` / `progress` / 可搜索 `combobox`）、`mioclip.showDiff`、`contextMenu`、`on.fileDrop`、文档级 `on.paste`、自适应多行 `input`（`Enter` 提交）、独立 `toast("loading")` 胶囊、服务/命令流式 UI、原子 `patchUI(ops[])`、`ViewStack`、可缩放无边框窗口、`positionMode`、`settings ui: true`、`commands`（含 `defaultEnabled`）+ `populateCommand`、`provides`/`services` 跨扩展调用（`list`/`invoke`/`call`）、`legacyOptions`、`extension.installed`、常驻事件 VM + `notifyUI`、异步 `fetch`（含 `responseType: "base64"`）/`download`（镜像感知多线程 `64 MiB`，代理镜像自动退回单流）/`dialog`、原生 `wsConnect` WebSocket、`mioclip.audio`、`screen.captureRegion`/`ocr.recognize`、`image.{info, process, scanCodes}`、`text.{segment, pinyinFilter}`、`archive`/`crypto.hashFile`（`8 GiB` 单遍多算法）、`fs.{mkdir, rename, trash, readDir recursive}`、`context.{theme, homeDir, desktopDir, downloadsDir, tempDir}`、`storage.sync`/`secret`、`appicon:`（128×128 高清）/ `labeled:`、应用内商店与批量更新 |
| **官方旗舰扩展（0.9.0）** | ✅ 已完成 | `TextDiff`（v1.0.0）、`CertDecoder`（v1.0.0）、`ImageToolkit`（v1.0.0）、`AIRewrite`（v2.2.1，含 Diff 对比预览与思考等级）、`MultiTranslate`（v1.1.1）、`ScreenOCR`（v2.0.2）、`ScanCode`（v1.0.0）、`FileHash`（v1.0.0）、`ClipboardHistory`（v1.2.0）及 140+ 官方扩展 |
| **诊断日志与可观测性** | ✅ 已完成 | 有界 `5 MiB` 诊断日志查看器（异步写入、panic 崩溃日志、源筛选含 `ext:<id>`、防抖搜索、详细日志开关） |
| **规则与订阅** | ✅ 已完成 | 应用/网址/工具条规则、600ms LRU 缓存、规则订阅管理（`.miocliprules` 文件关联） |
| **安全与同步** | ✅ 已完成 | `secrets.json` 与 `secret_storage/` 系统加密（Windows DPAPI / macOS Keychain）、WebDAV / S3 云同步与备份 |
| **分发与跨平台打包** | ✅ 已完成 | Windows 安装包 / 免安装版（含 UAC 提权自更新）+ macOS Apple Silicon (`arm64`) DMG、Linux 便携打包测试工作流、签名自更新、`.mioclipextz`/`.miocliprules` 文件关联与 `mioclip://` 协议 |
| **Linux 桌面支持与发行打包** | 🟡 进行中 | X11 / GTK 4 剪贴板监听、工具条触发、截图 OCR、AT-SPI2 捕获与便携打包工作流已完成，待真机回归并纳入正式 Release 产物 |

---

## 下一阶段路线图（v0.7.x+）

1. **Linux 桌面打包与多平台验收** —— 完善 `.AppImage` / `.deb` 打包与多平台 `latest.json` 分发。
2. **更多社区 `provides` 扩展生态** —— 扩展 `tts.speak`、`ocr.image`、`translate.text`、`ai.ask` 等标准能力生态与第三方服务适配。

### 暂不计划

- **键盘触发选区与动作条键盘导航**（`WH_KEYBOARD_LL`、Shift+方向键 / Ctrl+A 触发及键盘选按钮）—— 当前版本明确暂不做。

---

## 已验证的工程经验（踩坑沉淀）

### 1. OLE 剪贴板读取避开延迟渲染死锁（1050ms → 60ms）

部分应用（如 Fork）使用剪贴板延迟渲染，并在 `WM_RENDERFORMAT` 回调内违规调用 `OpenClipboard`。若我方长期持有 Win32 剪贴板全局锁再调 `GetClipboardData`，会卡住对方约 1 秒直至超时。

**解法**：经由短命 STA 线程（<1ms）使用 `OleGetClipboard` → `IDataObject::GetData` 读取，避免攥住 Win32 锁；仅在 OLE 拿不到时退回 Win32 路径。

### 2. 剪贴板兜底防破坏与内容比对还原

- **不主动清空剪贴板**：清空会触发 `WM_CLIPBOARDUPDATE` 唤醒剪贴板管理器抢锁；仅通过序列号判断是否发生复制。
- **读与还合并为一次获取**：避免赢了读取却输掉还原。
- **放弃覆盖判断必须比内容而非序列号**：镜像型监视器会持续刷新序列号导致误判。
- **记录自身写入序列号**：避免把我方的 restore 误判成用户下一次主动复制。
- **连续失败自动停用**：保护用户剪贴板优先于捕获覆盖率，并在界面明示。

### 3. 按时间戳否决过期的消失事件

捕获阻塞期间用户可能已经点击鼠标；若用“队列里是否有点击”否决新选区，会导致高延迟下死循环丢词。

**解法**：动作条显示时记录 `GetTickCount`，以 `wrapping` 方式比较事件发生时刻与显示时刻，早于显示时刻的点击不触发关闭（兼容 49.7 天回绕）。

### 4. NSH 状态样式闭包陷阱（`FnOnce` 信号快照）

NSH 的 `.hover` / `.active` / `.focus` / `.focus_visible` / `.disabled_style` 仅接收 `FnOnce`，在闭包外层按信号分支会导致状态切换后颜色冻结（如浅色模式白字白底）。

**解法**：一律在 `s.bg(move || ...)` 等响应式属性闭包内读取信号，并在 `Headless` 测试中覆盖浅色模式（`snapshot.appearance = 2`）；详见 [`AGENTS.md`](../AGENTS.md)。

---

## 已知风险

| 风险 | 影响 | 现状与对策 |
|---|---|---|
| 提权窗口读不到选区 | 任务管理器、注册表编辑器等失效 | 普通权限下受 UIPI 限制；长期依赖签名后的 `uiAccess` 或用户主动提权 |
| `windows` / `uiautomation` 依赖漂移 | 裸 COM 穿透失败 | 升级相关 crate 前必须核对底层 `windows` 版本对齐 |
| 跨平台无障碍权限与打包差异 | macOS / Linux 行为不一致、CI 队列波动 | 随第 6 项推进真机验收与多平台发布流水线 |
| QuickJS 标准库差异 | 部分 `toLocaleString` / `Intl` 选项在 Windows 不可靠 | 扩展脚本优先使用确定性纯 JS 实现 |
