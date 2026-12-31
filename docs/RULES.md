# MioClip 规则系统与声明式订阅架构规范 (`mioclip.rules/v1`)

> 在特定应用程序或网站中精准定制取词、输入区粘贴、快捷键、手势与静默策略；全局热键始终可手动唤起。

---

## 1. 概述与设计理念

MioClip 的核心原则是 **「绝不打扰」**。但在不同桌面软件与网页环境中，往往需要精细化策略：
- **Office / WPS 办公套件**：自带原生浮动格式栏与多阶段剪贴板，需要纯 UIA 读取并调整工具条锚点位置；
- **终端与 Agent CLI 工具**（如 Herdr、Windows Terminal、Git Bash / mintty、PuTTY）：需要读取划词自动复制或改用 `Ctrl+Insert` / `Shift+Insert`，禁止注入 `Ctrl+C` 中断进程；
- **远程控制与专业设计软件**（如 UU 远程、Photoshop、AutoCAD、全屏游戏）：需要完全静默或仅禁用特定触发手势；
- **重度 Web 应用与特定网页路径**（如 Figma、Google Docs、GitHub 编辑页 `github.com/*/edit/*`）：需要按域名/路径/标题或 `!` 白名单精准过滤。

为此，MioClip 构建了 **「本地规则优先 + 声明式订阅规则 (`mioclip.rules/v1`)」** 的双层规则架构，代码实现位于 [`crates/mioclip-core/src/manifest/`](../crates/mioclip-core/src/manifest/mod.rs)、[`crates/mioclip-core/src/rules.rs`](../crates/mioclip-core/src/rules.rs) 与 [`crates/mioclip-runtime/src/subscriptions/`](../crates/mioclip-runtime/src/subscriptions/mod.rs)。

> [!NOTE]
> **热键始终有效**：在被静默的应用或网站中，MioClip 仅拦截自动触发弹窗。用户随时可通过全局快捷键（默认 `Ctrl + Alt + Q`）手动唤起工具条。

---

## 2. 本地应用规则与策略系统（Rules → Apps）

### 2.1 三档抓词策略（`AppCaptureMode`）

| 策略档位 | 标识 / JSON 值 | UI 文案 | 行为说明 | 典型适用场景 |
| :--- | :--- | :--- | :--- | :--- |
| **无感取词** | `PureUia` (`pure_uia`) | 无感取词 | 选词正常弹窗，**严格禁止自动注入复制按键**；UIA 读不到时延迟至点击动作再抓词。 | **MS Office & WPS** 等自带原生浮动格式栏的应用。 |
| **完全静默** | `Disabled` (`disabled`) | 完全静默 | 在该应用中**彻底不自动弹窗**（全局热键仍可手动呼出）。 | 远程控制、全屏游戏、专业设计软件等。 |
| **剪贴板增强** | `Aggressive` (`aggressive`) | 剪贴板增强 | 划选/点击时强制启用剪贴板快捷键抓取回退。 | 极少数无 UIA 支持的传统自绘程序。 |

### 2.2 进程匹配与界面交互
- **大小写不敏感与 `.exe` 自适应**：`Code.exe`、`code.exe`、`code` 均等价匹配。
- **通配符模糊匹配**：支持 `*` 与 `?`，例如 `mobaxterm_personal*.exe` 或 `*game*`。
- 在主界面 **「规则管理 → 应用规则」** 中支持手动输入、点击切换策略、**从运行中的应用选择**（异步扫描桌面窗口并支持过滤后台进程）及浏览 `.exe` 添加。
- **跨平台隔离**：`settings.json` 中的 `app rules` 按系统分桶保存（`windows` / `macos` / `linux`），跨系统同步或恢复备份时各端仅读写自己的桶并保留其他平台规则；网址规则 `excluded urls` 保持跨平台通用。
- **工具条应用规则（`tools rules`，v0.6.0+）**：在「规则管理 → 工具条」中可独立配置在哪些应用中屏蔽中键长按呼出 **Tools Bar**（同样按系统分桶同步，保留其他平台规则）；macOS 上还支持 `uia: "skip"` 与 `autoCopyMs` 适配规则及 `.miocliprules` 双击关联导入。

---

## 3. 网站与网址排除规则（Rules → Websites）

### 3.1 规则语法一览

| 规则语法 | 示例 | 匹配目标 | 说明 |
| :--- | :--- | :--- | :--- |
| **精确域名** | `figma.com` | `https://figma.com`<br>`https://figma.com/file/123` | **仅匹配主域名**，不会误拦截 `docs.figma.com` |
| **子域名通配符** | `*.github.com` | `https://github.com`<br>`https://gist.github.com` | 匹配该域名及其**所有子域名** |
| **路径通配符** | `github.com/*/edit/*` | `https://github.com/org/repo/edit/main/file.rs` | 仅在代码编辑页面静默，浏览仓库时依然正常弹窗 |
| **白名单例外 (`!`)** | `!docs.figma.com` | `https://docs.figma.com/guide` | **优先级最高**。即使被通配符排除，白名单地址依然正常弹窗 |
| **正则表达式 (`regex:`)** | `regex:.*notion\\.site/p/.*` | `https://workspace.notion.site/p/doc123` | 全局 `REGEX_CACHE` 自动缓存编译结果（上限 256 条，防无限增长） |

### 3.2 典型示例
- **排除设计器主站但保留文档**：添加 `figma.com`，`docs.figma.com` 仍可正常划词。
- **仅在 Release 页面放行**：添加 `*.github.com` 与 `!github.com/*/releases/*`。

---

## 4. 声明式规则订阅与深度适配系统 (`mioclip.rules/v1`)

为避免在主程序代码中硬编码特定第三方软件的绕行逻辑，MioClip 将应用/网站规则与深度适配原语统一下沉为可订阅、可版本演进的声明式 JSON 清单格式 `mioclip.rules/v1`。

- **官方规则仓库**：[mioclip/mioclip-rules](https://github.com/mioclip/mioclip-rules)（内置离线初始副本 [`seed_official.json`](../crates/mioclip-runtime/src/subscriptions/seed_official.json)，并在后台自动通过 ETag 与镜像故障转移保持最新）
- **JSON Schema**：[`mioclip.rules.v1.schema.json`](https://github.com/mioclip/mioclip-rules/blob/main/schema/mioclip.rules.v1.schema.json)
- **官网制作指南**：[mioclip.github.io/zh/dev/rules](https://mioclip.github.io/zh/dev/rules)
- **AI 规则开发 Skill**：运行 `npx skills add mioclip/mioclip-rules` 安装完整 Skill 目录（渐进式披露：`SKILL.md` + `references/`），或浏览 [`mioclip-rules/skills/mioclip-rules-developer/`](https://github.com/mioclip/mioclip-rules/tree/main/skills/mioclip-rules-developer)

### 4.1 优先级覆盖模型
1. **用户手动规则永远最高优先**：用户在本地「规则管理 → 应用规则 / 网址规则」中添加的条目，始终覆盖一切订阅规则（例如用户手动将 `winword.exe` 设为「完全静默」，立即覆盖订阅中的 Word 适配）。
2. **订阅规则 `priority` 排序**：多条启用的订阅规则同时命中窗口时，编译期按整数字段 `priority`（默认 `0`）**从大到小**排序；同优先级保留清单顺序，最先定义某一适配字段的高优先级规则生效。

### 4.2 清单结构、平台隔离与前向兼容
- **顶层字段**：`schema`（固定 `"mioclip.rules/v1"`）、`id`、`name`（`string | { zh?, en? }`）、`description`、`author`、`homepage`、`version`、`updatedAt`、`minAppVersion`、`ttlSec`、`platforms`、`rules[]`。
- **平台隔离 (`platforms`)**：支持顶层与单条规则两级声明（`["windows", "macos", "linux"]`），优先级为单条规则 → 顶层 → 默认（`website` 默认全平台，`app`/`adapter` 默认 `["windows"]`）；不匹配当前系统的规则在加载与编译时自动跳过。
- **存储位置**：本地导入的规则包保存在根目录 `rules/`（随备份同步与镜像清理）；在线 URL 订阅的规则正文缓存在 `local/rules_cache/`（缺失缓存时自动忽略 ETag/TTL 强制全量拉取）。
- **前向兼容隔离**：
  - 顶层 `schema` 主版本大于当前支持上限或顶层 `minAppVersion` 高于当前版本时，整份清单返回 `UPGRADE_REQUIRED` 错误；
  - 单条规则若用到更高版本的 `apiVersion`、`minAppVersion`、未知 `kind` 或未知适配字段值，仅该条目被标记为 `upgrade_required` 并保留提示，**其余兼容条目与旧缓存继续正常工作**；
  - 远端同步遇到错误或校验失败时，保留本地最后一份健康缓存不丢失。

### 4.3 规则类型（`kind`）
- **`website`**：通过 `patterns: string[]` 批量引入网址屏蔽/白名单规则。
- **`app`**：通过 `match` + `mode`（`disabled` / `pure_uia` / `aggressive`）定义应用级捕获策略。
- **`adapter`**：通过 `match` + `adapter: { ... }` 下发精细化深度适配原语。

### 4.4 窗口匹配语法（`match`）
`match` 支持传入单个子句对象或由多个子句组成的 OR 数组。单个子句内所有非空正向条件必须同时满足（AND），所有非空 `exclude*` 条件必须均不命中；**每个子句必须至少包含一个正向条件**：

| 字段 | 匹配目标 | 语法说明 |
| :--- | :--- | :--- |
| `process` | 进程可执行文件名（小写，`.exe` 可选） | 精确或 `*` / `?` 通配符，如 `["mintty.exe", "mobaxterm_personal*.exe"]` |
| `windowClass` | Win32 窗口类名或顶层 `GA_ROOT` 根窗口类名 | 精确或通配符，如 `["chrome_widgetwin_*"]` |
| `windowTitle` | 窗口标题（子窗口无标题时回退根窗口标题） | 精确或通配符，如 `["图片查看器", "*Visual Studio Code*"]` |
| `excludeProcess` | 反向排除指定进程 | 命中即否决该子句 |
| `excludeWindowClass` | 反向排除指定窗口类名 | 命中即否决该子句 |
| `excludeWindowTitle` | 反向排除指定窗口标题 | 如 `["*Password*"]` |

### 4.5 深度适配原语清单（`adapter`）

| 字段 | 类型 | 默认值 | 作用说明 |
| :--- | :--- | :--- | :--- |
| `mode` | `"disabled" \| "pure_uia" \| "aggressive"` | — | 可选捕获策略模式覆盖 |
| `uia` | `"default" \| "skip"` | `"default"` | `"skip"` 完全跳过 UIA 查询（适用于自绘 GPU 终端/画布） |
| `editable` | `"default" \| "always" \| "never" \| "win32_edit_only" \| "client_cursors"` | `"default"` | 控制长按/双击粘贴时的可编辑区探测方式；`"never"` 同时覆盖悬停子预览窗 |
| `editableCursors` | `("ibeam" \| "arrow" \| "hidden" \| "custom")[]` | `[]` | 当 `editable: "client_cursors"` 时允许触发粘贴的光标形状列表 |
| `clientAreaOnly` | `boolean` | `false` | 要求命中 `WM_NCHITTEST == HTCLIENT`，排除标题栏与窗口缩放边框 |
| `clientInsets` | `{ top?, right?, bottom?, left? }` | `{0,0,0,0}` | 96-DPI 逻辑内边距（自动按 `GetDpiForWindow` 缩放，不可为负数）；屏蔽自绘无边框标题栏误触并保留真 `I-Beam` 输入框 |
| `disableTriggers` | `("drag" \| "double_click" \| "shift_click" \| "hold")[]` | `[]` | 按触发手势类型精准禁用（例如画布类工具禁用 `hold`） |
| `suppressNonIbeam` | `boolean` | `false` | 非文本光标拖拽时静默（覆盖起止与触发窗口，防止文件/表格框选误弹） |
| `cursorExempt` | `boolean` | `false` | 豁免应用自绘非标准光标的剪贴板/延迟取词限制（如 PDF 阅读器、WPS） |
| `allowCtrlC` | `boolean` | `true` | 设为 `false` 禁止在剪贴板回退或点击时注入自动复制快捷键 |
| `copyShortcut` | `"ctrl+c" \| "ctrl+insert" \| "ctrl+shift+c" \| "none"` | `"ctrl+c"` | 指定剪贴板抓词及扩展 `before: copy` 注入的复制快捷键 |
| `pasteShortcut` | `"ctrl+v" \| "shift+insert" \| "ctrl+shift+v"` | `"ctrl+v"` | 指定内置粘贴、`after: paste-result`/`paste-plain` 与 `mioclip.paste()` 的粘贴快捷键 |
| `pasteSettleMs` | `integer` (`10..2000`) | `150` | 注入粘贴按键后等待目标程序读取剪贴板再还原原剪贴板的毫秒数 |
| `allowDeferred` | `boolean` | `true` | 设为 `false` 时，未取到有效文本不弹出延迟工具条 |
| `autoCopyMs` | `integer` | — | 鼠标松开后监听目标窗口自动写入剪贴板的时间窗口（毫秒），无需发按键 |
| `stagedWriteMs` | `integer` | — | 检测到剪贴板序号变化后额外等待多阶段写入完成的毫秒数 |
| `preferPlace` | `"auto" \| "below" \| "above"` | `"auto"` | 工具条相对选区的优先锚点方位（Word / WPS 可设为 `"below"`） |
| `isBrowser` | `boolean` | `false` | 将匹配窗口标记为浏览器以启用网址规则检测 |
| `addressBarIds` | `string[]` | `[]` | 浏览器地址栏的 UIA `AutomationId` 列表 |
| `titleSuffixes` | `string[]` | `[]` | 浏览器标题兜底识别时剥离的品牌后缀 |

### 4.6 订阅清单示例

```json
{
  "schema": "mioclip.rules/v1",
  "id": "custom-terminal-pack",
  "name": { "zh": "终端与画布增强规则", "en": "Terminal & Canvas Rules" },
  "version": "1.0.0",
  "minAppVersion": "0.1.0",
  "ttlSec": 43200,
  "rules": [
    {
      "id": "ssh-terminal-base",
      "name": { "zh": "SSH 终端快捷方式适配", "en": "SSH Terminal Adapter" },
      "kind": "adapter",
      "priority": 10,
      "match": {
        "process": ["mintty.exe", "windowsterminal.exe"],
        "excludeWindowTitle": ["*Password*"]
      },
      "adapter": {
        "autoCopyMs": 100,
        "copyShortcut": "ctrl+insert",
        "pasteShortcut": "shift+insert",
        "pasteSettleMs": 200,
        "disableTriggers": ["hold"],
        "clientAreaOnly": true,
        "clientInsets": { "top": 40 }
      }
    }
  ]
}
```

### 4.7 订阅同步与导入机制
- **支持来源**：HTTPS 订阅链接、`mioclip://subscribe-rules?url=...` 深链唤起、以及本地 `.json` 文件浏览或拖拽导入（限 2 MB）。
- **刷新时机**：软件启动后台静默增量同步 + 窗口获焦按各清单 `ttlSec`（默认 12 小时）限流同步 + UI「全部同步」强制刷新。
- **GitHub 镜像容错**：`github.com` / `raw.githubusercontent.com` 自动按用户设置的更新优先级轮询 `gh-proxy.com`、`gh-proxy.org` 与官方直连。

---

## 5. 浏览器识别与 URL 提取架构

MioClip 针对现代浏览器环境构建了轻量无卡顿的系统级适配，支持将 `web-browsers` 规则提供的 `addressBarIds` 与 `titleSuffixes` 动态注入取词链路：

```mermaid
flowchart TD
    A[选中文本事件] --> B{命中带 isBrowser 的规则或浏览器窗口?}
    B -- 否 --> C[检查选中文本是否显式 URL]
    B -- 是 --> D{检查 窗口标题 + 10s TTL 缓存}
    D -- 命中 标题未变 --> E[0ms 得到网页 URL]
    D -- 未命中/新网页 --> F[ToolBar 顶层工具栏范围限定查找]
    F -- 成功 --> G[写入 HWND Title 缓存] --> E
    F -- 失败/无权限 --> H[剥离规则 titleSuffixes 后提取窗口标题]
    E --> I[合并本地与订阅 website 规则双遍匹配: 1.白名单 2.黑名单]
    H --> I
    C --> I
    I -- 匹配排除 --> J[静默当前划词]
    I -- 未匹配 --> K[正常弹出动作条]
```

### 核心性能保障
1. **“窗口标题 + 10s TTL”双重智能缓存**：按 `(HWND, WindowTitle)` 维护槽位；未发生导航跳转时 0ms 直接命中返回。
2. **ToolBar 顶层工具栏范围限定**：优先在顶层 `ToolBar` 内查找输入框，完全隔离上万个 DOM 节点的网页正文树。
3. **LRU 自动淘汰**：最多维护 16 个活跃浏览器窗口缓存，防止内存增长。
4. **零内存分配切片解析**：URL 域名/路径拆解基于切片原地匹配。

---

## 6. 性能基准测试（Benchmarks）

规则匹配核心经过 Criterion 基准压测验证（[`crates/mioclip-core/benches/core_benchmarks.rs`](../crates/mioclip-core/benches/core_benchmarks.rs)）：

| 压测项目 | 场景 | 实测均值耗时 | 吞吐量 |
| :--- | :--- | :--- | :--- |
| **`exact_app_match`** | 进程名精确匹配 | **`35.61 ns`** | ~2800 万次/秒 |
| **`ascii_glob_match`** | ASCII 域名通配符匹配 | **`39.59 ns`** | ~2520 万次/秒 |
| **`whitelist_exception`** | 白名单例外优先命中 | **`142.27 ns`** | ~702 万次/秒 |
| **`exact_domain_match`** | 精确域名切片匹配 | **`232.30 ns`** | ~430 万次/秒 |
| **`regex_cached_match`** | 正则规则带 `Arc<Regex>` 缓存匹配 | **`681.86 ns`** | ~146 万次/秒 |
| **`large_100_rules_hit`** | 100 条复杂规则全量扫描 | **`23.74 µs`**（0.02ms） | ~4.2 万次/秒 |

本地运行基准测试：
```powershell
cargo bench -p mioclip-core
```
