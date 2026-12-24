# mioclip 开发计划与进度

> 状态口径：**已完成** = 代码合入 + 测试通过 + 发布或实机验证；**进行中/部分完成** = 核心代码已就绪但仍有明确缺口；**已规划** = 方向已确认，待逐项确认设计后实施。
> 最后更新：2026-12-24（当前版本：`v0.5.0`）

---

## 架构与里程碑总览（截至 v0.5.0）

当前技术栈为纯 Rust（edition 2024，`resolver = "3"`）+ **NSH (`0.11.0`)** + **`quickjs-jit` (`0.15.3`)**，工作区采用单向分层：

- `mioclip-app` —— 桌面主界面、动作条、托盘、设置、安装器、同步与更新（NSH）
- `mioclip-core` —— 选区捕获引擎（钩子、手势、Win32/MSAA 直读、UIA / `ElementFromPoint` / OLE 剪贴板兜底）
- `mioclip-ext` —— 扩展配置解析、匹配管线、URL 模板、按键翻译（纯函数）
- `mioclip-exec` —— 动作执行、内置动作、PowerShell / QuickJS 宿主

| 领域 | 现状 | 说明 |
|---|---|---|
| **选区引擎（Windows）** | ✅ 已完成 | Win32 `Edit`/`RichEdit`/WinForms/Delphi 直读 + MSAA 角色/密码检测（fail-closed）→ UIA（含 Chromium 冷启动唤醒重试）→ `ElementFromPoint` → OLE/Win32 剪贴板兜底与安全还原 |
| **桌面界面与交互** | ✅ 已完成 | NSH 主窗口 + 不抢焦点动作条、工具条溢出折叠与可取消加载胶囊、Markdown/滚动/独立置顶结果气泡与托盘回看、深浅色主题、UI 缩放、Iconify 在线图标与缓存、中英双语 i18n |
| **扩展引擎、商店与生态** | ✅ 已完成 | QuickJS（`showImage`、`openPath`、`fs`、`storage`、流式 `fetch` `onChunk`/`idleTimeout`、气泡窗口控制参数、`file`/`folder` 需求）、应用内「发现扩展」商店与自定义源、启动更新检测与勾选批量更新、单扩展应用过滤、升级版源码查看器 |
| **诊断日志与可观测性** | ✅ 已完成 | 有界 `5 MiB` 诊断日志查看器（启动重置、实时刷新、源筛选含 `ext:<id>`、级别过滤、防抖搜索、本机详细日志开关） |
| **规则与订阅** | ✅ 已完成 | 应用/域名/路径/白名单/正则过滤、600ms LRU 缓存、规则订阅管理 |
| **安全与同步** | ✅ 已完成 | `secrets.json`（Windows DPAPI 加密）、WebDAV / S3 云同步与备份 |
| **分发与自更新** | ✅ 已完成 | 安装版 / 便携版、签名自更新（`latest.json` + 镜像回退）、`mioclip://` 协议一键安装（安装版）、WinGet 自动提交工作流（`Unifan.MioClip`） |
| **跨平台核心代码** | 🟡 部分完成 | macOS / Linux 核心代码、macOS 关闭窗口隐藏 Dock 驻留菜单栏与更新二进制记录已合入 `main`，待真机验收与多平台发布打包 |

---

## 下一阶段路线图（v0.5.x+，逐项确认设计后实施）

1. **macOS / Linux 真机验收与多平台发布打包** —— 完善 `release.yml` 产出 `.dmg` / `.AppImage` / `.deb` 与多平台 `latest.json`。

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
