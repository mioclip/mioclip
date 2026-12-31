# MioClip 扩展开发规范与参考手册 (Extension Developer Guide)

本文档是 MioClip 扩展生态的完整规范与开发参考手册，详细说明扩展的清单格式、支持的动作类型、JavaScript 运行时 API、多维配置选项（Options）、前置条件与分发协议。

---

## 目录
1. [扩展架构与文件规范](#1-扩展架构与文件规范)
2. [扩展清单元数据 (Manifest Schema)](#2-扩展清单元数据-manifest-schema)
3. [支持的动作类型 (Action Types)](#3-支持的动作类型-action-types)
4. [JavaScript 宿主 API 参考 (Host & Runtime APIs)](#4-javascript-宿主-api-参考-host--runtime-apis)
5. [多维配置选项系统 (Options)](#5-多维配置选项系统-options)
6. [前置条件与正则匹配 (Requirements & Regex)](#6-前置条件与正则匹配-requirements--regex)
7. [动作执行后处理 (After Actions)](#7-动作执行后处理-after-actions)
8. [实战开发范例](#8-实战开发范例)
9. [扩展分发与 `mioclip://` 协议](#9-扩展分发与-mioclip-协议)

---

## 1. 扩展架构与文件规范

MioClip 原生兼容多种扩展组织形式，开发者可根据实际需求选择最便捷的方式：

### 1.1 目录型扩展包（推荐）
适用于包含多个文件、图标或复杂 JS 脚本的扩展：
```
MyExtension.mioclipext/ (或 MyExtension.popclipext/)
├── Config.yaml          # 核心清单文件（也支持 Config.json / extension.yaml）
├── icon.svg             # 扩展自定义图标
└── script.js            # 外置 JavaScript 脚本（可选）
```

### 1.2 单文件 Snippet（免打包快捷分享）
以 `# mioclip` 或 `# popclip` 开头的 YAML 代码段，复制后或通过协议调用可直接识别并安装：
```yaml
# mioclip
name: 百度搜索
icon: 🔍
actions:
  - title: 百度
    url: https://www.baidu.com/s?wd=***
    requirements: [text]
```

### 1.3 扩展安装目录
MioClip 在启动时会自动扫描并加载用户扩展目录：
* **Windows**：`%LOCALAPPDATA%\com.unifan.mioclip\extensions\` (通常为 `C:\Users\<User>\AppData\Local\com.unifan.mioclip\extensions\`)
* **macOS / Linux**：`~/.config/mioclip/extensions/`

---

## 2. 扩展清单元数据 (Manifest Schema)

清单根对象（Top-Level）支持声明以下核心元数据字段：

| 字段 | 类型 | 必填 | 说明 |
| :--- | :--- | :---: | :--- |
| `name` | `string \| i18n` | ✅ | 扩展显示名称（支持 `{ en, zh-CN, ... }`） |
| `identifier` | `string` | 推荐 | 扩展唯一标识符（反向域名规范，如 `com.mioclip.extension.translate`），用于配置持久化与在线更新 |
| `description` | `string \| i18n` | 否 | 扩展的功能描述，在设置页信息弹窗中展示 |
| `icon` | `string` | 否 | 扩展图标。支持 `labeled:<icon>`、`appicon:<path>`（动作条/工具条/UI 卡片）、`iconify:<prefix>:<name>`、内联 `<svg>`（≤ 4 KiB、≤ 128 图元）、125 个内置 Lucide 图标或纯文字（`text` / `text:译`） |
| `version` | `string \| number` | 否 | 扩展版本号（如 `1.0.2`） |
| `mioclip version` | `string` | 否 | 最低 MioClip 主程序版本要求（如 `"0.8.0"`、`"0.9.0"`）；低于该版本时触发升级提示 |
| `author` | `string \| object` | 否 | 作者署名（如 `{ name, url }`），用于扩展商店展示 |
| `platforms` | `list<string>` | 否 | 支持的操作系统平台限制（`windows` / `macos` / `linux`）。未声明则默认全平台激活 |
| `entitlements` | `list<string>` | 否 | 声明所需权限（如 `[clipboard]`，配合 `events: [clipboard.change]`） |
| `events` | `list<string>` | 否 | 声明常驻后台事件订阅（如 `[clipboard.change, timer.minute, extension.installed]`，需导出 `onStart`/`onEvent`/`onStop`；`timer.minute` 与 `extension.installed` 无需 `entitlements`） |
| `commands` | `list<Command>` | 否 | 独立 **Tools Bar** 命令列表：`{ id, title?, mode?: "panel" \| "silent", icon?, defaultEnabled?: boolean }`（`defaultEnabled: false` 时安装后默认关闭，需用户在设置中开启；模块导出 `populateCommand` 即自动启用动态子菜单，无需 YAML 开关） |
| `settings ui` | `boolean` | 否 | 设为 `true` 时使用 JS 模块导出的 `settingsUI` / `onSettingsAction` 渲染自定义设置页 |
| `position mode` | `string` | 否 | 默认弹窗定位模式：`"cursor"` / `"remember"` / `"perScreen"` |
| `lock position mode` | `boolean` | 否 | 是否锁定 `position mode`，禁止用户覆盖 |
| `capture html` | `boolean` | 否 | 是否向动作传入选中内容的 HTML / Markdown（别名 `pass html`） |
| `options` | `list<Option>` | 否 | 扩展声明的用户可配置参数列表（见第 5 节） |
| `actions` | `list<Action>` | 视形态 | 扩展动作列表（纯 Tools Bar 命令扩展可仅声明 `commands`）；支持 `module`、`submenu`、`submenu option`、`auto unwrap`（默认 `true`） |

### 2.1 图标声明与自定义 (`icon`)
详见 [ICONS.md](./ICONS.md)。支持 6 类图标来源：
* **`labeled:<icon>` 图文并显前缀**：在动作条/工具条/子菜单并排显示图标与文字（可与 `iconify:`、`appicon:`、内联 `<svg>` 组合）。
* **`appicon:<path>` 原生应用图标**：跨平台后台异步提取（Windows 解析 `.lnk`/`.exe` 且去除快捷方式角标、macOS `.app`、Linux `.desktop`），仅在动作条/工具条与声明式 UI 卡片启用（扩展管理列表默认禁用）。
* **`iconify:<prefix>:<name>` 在线图标**：支持 Iconify 在线搜索、本地磁盘缓存（`local/icon-cache/`）与多镜像回退，未命中缓存时回退至最接近的内置图标。
* **内联 `<svg>` 与 `file:<rel>.svg`**：上限 **4 KiB（4096 B）**、最多 **128** 个图元，支持 `preserve-color` 修饰符；未指定颜色时自动注入 `fill="currentColor"`。
* **内置矢量图标库（125 个 Lucide 图标）**：例如 `search`、`copy`、`translate`、`sparkles`、`code`、`terminal`、`globe`、`rocket` 等，兼容 `camelCase` / `kebab-case` 与常用别名。
* **纯文字与几何徽章**：`text` / `none` 显示动作标题，`text:<短文本>` 自定义短标签（最多 16 字符），以及 `square`/`circle`/`monospaced` PopClip 几何徽章。
* **界面可视化修改**：用户可在 MioClip「扩展中心」点击任意扩展图标或调色板按钮打开独立外观弹窗，实时预览切换或「恢复默认」。
* **参数隔离**：每个扩展通过 `options` 声明的参数严格按扩展隔离存储与下发。

---

## 3. 支持的动作类型 (Action Types)

在 `actions` 列表中，每个动作支持以下类型之一：

### 3.1 URL 动作 (`url`)
用于打开网页、调用在线搜索引擎或触发第三方应用的 URL Scheme。
* **支持的占位符**：
  * `***`、`{query}`、`{mioclip text}` 或 `{mioclip query}`：当前选中的文本（自动进行 URL 编码）。
  * `{url}`、`{mioclip url}` 或 `{mioclip raw text}`：选中的原始文本或 URL（保持未编码，建议配合 `requirements: [url]` 使用）。
  * `{mioclip option <id>}`：获取用户配置选项的参数值。
* **示例**：
  ```yaml
  actions:
    - title: GitHub 搜索
      url: https://github.com/search?q=***
      requirements: [text]
  ```

### 3.2 JavaScript 动作 (`javascript`)
MioClip 内置极速轻量 QuickJS 引擎，亚毫秒级冷启动，支持现代 ES6+ 语法及 `async/await` 异步调用。
* **支持内联脚本或外置脚本文件**：
  ```yaml
  actions:
    - title: 转换为大写
      javascript: |
        return mioclip.input.text.toUpperCase();
      requirements: [text]
      after: paste-result
  ```
  或者引用外置脚本：
  ```yaml
  actions:
    - title: 数据处理
      script file: script.js
      requirements: [text]
  ```

### 3.3 快捷键动作 (`key combo`)
用于模拟物理按键序列。
* **语法**：修饰键加字符，支持 `ctrl`, `alt`, `shift`, `command`（自动映射）。
* **示例**：
  ```yaml
  actions:
    - title: 查找
      key combo: ctrl f
  ```

### 3.4 Shell 脚本动作 (`shell script`)
用于调用系统原生脚本解释器（Windows PowerShell / POSIX Bash）。建议仅在必须直接调用平台底层特定 API 时作为逃生通道使用。
* **示例**：
  ```yaml
  actions:
    - title: 系统信息 (PowerShell)
      platforms: [windows]
      shell script: |
        Get-Date -Format "yyyy-MM-dd HH:mm:ss"
      after: paste-result
  ```

---

## 4. JavaScript 宿主 API 参考 (Host & Runtime APIs)

在 JavaScript 动作中，系统注入了全局 `mioclip` 命名空间及常用的内置辅助函数：

### 4.1 输入与选项 (`mioclip.*`)

| API 属性/方法 | 类型 | 说明 |
| :--- | :--- | :--- |
| `mioclip.input.text` | `string` | 当前选中文本（经过正则收窄后的文本） |
| `mioclip.input.fullText` | `string` | 原始未收窄的完整选中文本 |
| `mioclip.context` | `object` | `{ appName, appIdentifier, process, platform, language, theme, appVersion, extensionDir, dataDir, cacheDir, homeDir, desktopDir, downloadsDir, tempDir, canPaste, canCut, hasFormatting }`（**v0.8.0+** 新增响应式 `theme` `"light" \| "dark"` 与缓存常用系统目录；首次读取按需创建：`dataDir` 位于 `local/data/<ext_id>/`，用于用户数据且不会被「清除缓存数据」删除；`cacheDir` 位于 `local/cache/<ext_id>/`，用于可重建缓存并可由「清除缓存数据」一键清理） |
| `mioclip.options.<id>` | `string \| boolean \| number` | 获取用户在设置界面配置的对应选项值（`list` 为 JSON 数组字符串） |
| `mioclip.legacyOptions` | `object` | **v0.8.0+** 当前扩展作用域内未在清单声明的旧版 YAML 选项迁移接口：`get(key?)`、`clear(keys?)` |
| `mioclip.item` | `object \| null` | 通过 `from option` 展开的动态列表动作点击时注入当前条目对象（字段已按 schema 归一化为原生类型） |
| `mioclip.fs` | `object` | 跨平台文件 API（文本上限 `4 MiB`、Base64 二进制上限 `8 MiB`，支持 `~` 与环境变量展开、原子写入、`dataDir`/`cacheDir` 均受 `4 GiB` 配额约束，屏蔽密钥存储目录）：`exists(path)`、`stat(path)`、`readDir(path, opts?)`（**v0.8.0+** 支持 `{ recursive?, maxDepth?, maxEntries?, extensions?, includeDirs? }` 并返回 `relativePath`）、`copyFile(src, dst, opts?)`、`mkdir(path)`、`rename(src, dst, opts?)`、`trash(path)`（**v0.8.0+** 跨平台移至回收站，含安全边界校验）、`readText(path)`、`writeText(path, content)`、`appendText(path, content)`、`readBase64(path)`、`writeBase64(path, b64)`（自动剥离 `data:*;base64,` 前缀与空白，返回写入字节数）、`remove(path)`（**仅限删除当前扩展 `dataDir` 或 `cacheDir` 内文件**） |
| `mioclip.storage` | `object` | 按扩展隔离的本机 KV 缓存（存于 `local/storage/`，上限 256 键 / `256 KiB`，支持嵌套 JSON 对象/数组与可选 TTL）：`get(key?)`（不传返回全部对象）、`set(key, val, { ttl? })` / `set(obj, { ttl? })`、`remove(key)`、`clear()`、`keys()` |
| `mioclip.storage.sync` | `object` | 按扩展隔离的**可同步 JSON 存储**（存于 `sync_storage/`，上限 256 键 / `256 KiB`，不支持 TTL，随本地备份与 WebDAV/S3 云同步自动同步；敏感密钥请使用 `Config.yaml` `type: secret` 或 `mioclip.storage.secret`）：`get(key?)`、`set(key, val)` / `set(obj)`、`remove(key)`、`clear()`、`keys()` |
| `mioclip.storage.secret` | `object` | 按扩展严格隔离的**系统加密密钥存储**（存于 `local/secret_storage/`，Windows 使用绑定扩展 ID entropy 的 DPAPI `dpapi-scoped:`、macOS/Linux 使用带扩展命名空间的 Keychain/Secret Service；上限 256 键 / `256 KiB`，不支持 TTL、**默认不进云同步**，仅在备份/云同步勾选「包含/同步扩展密钥」时与 `type: secret` 一并解密打包并在目标设备重新加密恢复，**不会被「清除缓存数据」删除**，`populate` 与 `mioclip.fs.*` / `mioclip.download` 禁止访问）：`get(key?)`、`set(key, val)` / `set(obj)`、`remove(key)`、`clear()`、`keys()` |
| `mioclip.readClipboard()` | `function(): string` | 读取系统剪贴板当前纯文本内容 |
| `mioclip.copy(text)` | `function(text: string)` | 将文本写入系统剪贴板 |
| `mioclip.paste(text?)` | `function(text?: string)` | 写入剪贴板并模拟粘贴快捷键输出到焦点光标处 |
| `mioclip.openUrl(url)` | `function(url: string)` | 调用系统默认浏览器打开指定 URL |
| `mioclip.openPath(path, opts?)` | `function(path, { reveal? })` | 非阻塞打开本地文件/应用/文件夹，或 `reveal: true` 在文件管理器中定位 |
| `mioclip.openHtml(html)` | `function(html: string)` | 将自包含 HTML（上限 `512 KiB`）写入临时预览目录并在浏览器中打开 |
| `mioclip.clipboard.writeImage(path)` | `function(path: string): boolean` | 将本地图片文件写入剪贴板（屏蔽敏感密钥路径） |
| `mioclip.clipboard.readImage()` | `function(): { path, width, height, bytes } \| null` | 按需读取剪贴板图片并以 SHA-256 去重 PNG 落盘到 `<cacheDir>/clipboard/`，无图片时返回 `null` |
| `mioclip.clipboard.readFiles()` / `writeFiles(paths)` | `function` | 读写剪贴板文件列表（Windows `CF_HDROP` / macOS `public.file-url`）；`clipboard.change` 同步推送 `files` 事件 |
| `mioclip.archive` | `object` | ZIP 归档 API：`zip(sources, destPath, opts?)`（支持路径字符串或 `{ path, name? }` 数组）、`unzip(zipPath, destDir, opts?)`、`list(zipPath)` |
| `mioclip.crypto` | `object` | 原生加密与哈希 API：`hash(algo, data, encoding?)`、`hashFile(algoOrAlgos, path, encoding?)`（**v0.8.0+** 固定 `256 KiB` 内存流式计算，单文件上限 `8 GiB`、`60s` 超时且支持取消；传数组如 `["sha256", "md5"]` 可单遍读盘同时返回 `{ sha256, md5 }`）、`hmac(algo, key, data, encodingOrOpts?, keyEncoding?)`（算法支持 `md5`/`sha1`/`sha256`/`sha512`，`keyEncoding` 支持 `"utf8"`/`"hex"`/`"base64"` 二进制密钥）、`uuid()`、`randomBytes(len, encoding?)` |
| `mioclip.image` | `object` | **v0.8.0+** 本地图像处理与离线扫码 API：`info(path)`（尺寸/格式/字节数）、`process(src, dst, { format?, quality?, width?, height?, maxWidth?, maxHeight?, upscale?, crop?, rotate?, flip?, grayscale?, overwrite? })`（PNG/JPEG/WebP/GIF）、`scanCodes(path, { formats?, tryHarder?, multiple? })`（纯 Rust 离线识别 `QR_CODE`/`CODE_128`/`EAN_13`/`EAN_8`/`UPC_A`/`CODE_39`，含 Otsu/自适应多通道、静区补白、透明底白合成、反白与 90° 旋转，返回 `{ text, format, points }[]`） |
| `mioclip.screen.captureRegion(opts?)` | `function(): Promise<{ path, width, height, bytes } \| null>` | **异步 Promise** 跨平台交互式区域截图（Windows / macOS）；取消返回 `null`，自动处理窗口层级防误弹主界面 |
| `mioclip.ocr.recognize(imagePath, opts?)` | `function(path, opts?): Promise<{ text, lines, language }>` | **异步 Promise** 系统原生离线 OCR（Windows WinRT 含暗色背景反色预处理 / macOS 13+ Apple Vision） |
| `mioclip.audio` | `object` | 跨平台音频播放与系统 TTS API：`play(pathOrUrl)`（本地音频文件或 `http(s)` URL，不删调用方文件）、`playBase64(b64, format?)`（支持 `data:...;base64,`）、`speak(text, { lang? } \| lang?)`、`stop()`、`isPlaying()`（上限 `16 MiB`） |
| `mioclip.extensions.list(filter?)` / `invoke(extId, opts?)` / `call(extId, opts?)` | `function` | 跨扩展能力发现与松耦合调用（`list` 返回项含 `version` 与 `provides`；`invoke` 用于打开对方 UI/气泡；`await call(...)` 用于获取服务返回的 JSON/文本数据），详见第 10 节 |
| `mioclip.net.resolveMirrorUrls(url)` | `function(url): string[]` | 按客户端「下载镜像」设置解析候选 URL 列表（镜像优先 + 原始地址保底） |
| `mioclip.net.wsConnect(url, opts?)` | `function(url, { headers?, timeout? }): Promise<WsClient>` | **异步 Promise** 原生 WebSocket 客户端（`ws://` / `wss://`，复用 `rustls` 系统证书校验）；连接对象提供 `send(text)`、`sendBase64(b64)`、`recv(timeoutMs?)`、`close()`、`closed`（最多 `8` 条连接，单条消息上限 `16 MiB`，脚本结束自动关闭） |
| `mioclip.notify(titleOrOpts, body?)` | `function(title \| { title, body }, body?): boolean` | 非阻塞发送跨平台系统通知（别名 `popclip.notify`；`title ≤ 128`、`body ≤ 512`，5 秒最多 5 条防刷屏限流；Windows WinRT Toast / macOS `osascript` / Linux `notify-send`） |
| `mioclip.triggerActions(text)` | `function(text: string): boolean` | 将非空文本交给划词动作条弹出处理 |
| `mioclip.text.segment(text, opts?)` | `function(text, { lang?, granularity?, detailed?, keepPunctuation? } \| lang?)` | 跨平台系统原生分词（Windows `WordsSegmenter` / macOS `CFStringTokenizer`）；`granularity`: `"word"`（默认）/ `"sentence"` / `"grapheme"`（字素簇，安全处理 Emoji 与组合字符）；`keepPunctuation` 默认 `false`（统一过滤标点）；`detailed: true` 返回 `{ text, start, end, isWordLike }[]`（UTF-16 偏移） |
| `mioclip.text.pinyinFilter(items, query)` | `function(string[], string): number[]` | **v0.8.0+** 基于共享 Rust `ib-matcher` 的简繁中文全拼/首字母匹配过滤，返回命中下标数组 |
| `mioclip.dialog` | `object` | **异步 Promise** 原生文件/文件夹对话框（单飞锁、暂停脚本超时至 30 分钟、`populate`/`populateCommand` 中禁用）：`openFile(opts?)`、`openFolder(opts?)`、`saveFile(opts?)` |
| `mioclip.pressKey(combo)` | `function(combo: string)` | 模拟硬件按键（如 `mioclip.pressKey("ctrl c")`） |
| `mioclip.showText(text, opts?)` | `function(text: string, opts?)` | 弹出结果气泡（自动支持 Markdown、滚动；`opts` 支持 `style: "large"`, `preview`, `window: { movable?, resizable?, closeOnBlur?, alwaysOnTop?, rememberPosition?, showCopy?, showPin?, showSettings? }`） |
| `mioclip.showDiff(original, modified, opts?)` | `function(original: string, modified: string, opts?)` | **v0.9.0+** 弹出原生 Diff 差异对比气泡（支持行内 / 分栏 / 结果视图切换、流式 `patchUI` 更新、复制结果与粘贴替换）；省略 `opts.mode` 时自动继承用户本次运行期上次选择的行内/分栏视图（`opts` 支持 `title?`, `icon?`, `mode?`, `originalLabel?`, `modifiedLabel?`, `showModeSwitch?`, `mono?`, `pastable?`, `width?`, `maxHeight?`, `reset?`, `window?`） |
| `mioclip.showImage(src, opts?)` | `function(src: string, opts?)` | 展示安全校验后的 SVG、data URI、本地路径或远程 `https://` 图片（同样支持 `opts.window`） |
| `mioclip.showSettings()` | `function()` | 打开当前扩展的设置弹窗 |
| `mioclip.showUI(doc)` | `function(doc: UiDoc)` | 弹出声明式原生 UI 弹窗（**21 个原语**含 `diff`、`slider`、`progress` 与 `menu`、`contextMenu`、`on.fileDrop`、文档级 `on.paste`、`UiDoc.help`、`shortcuts`、`hidden` 三态、`window.resizable`/`positionMode`/`lockPositionMode`），详见 [UI 扩展专题 RESULT_CARDS.md](./RESULT_CARDS.md) |
| `mioclip.patchUI(idOrOps, patchOrOpts?)` | `function(id, patch) \| function(ops[], opts?)` | 按 `id` 原地局部刷新或提交原子批量事务（16 种 `UiOp`，默认 `mode: "atomic"`，可选 `"bestEffort"`） |
| `mioclip.setUIState(value, opts?)` | `function(value, { merge?: boolean })` | 更新当前视图根 `state`（默认浅合并，`null` 视为空对象 `{}`，上限 `256 KiB`） |
| `mioclip.toast(msg, tone?, durationMs?)` | `function(msg, tone?, ms?)` | 弹出原生非阻塞轻提示（`success`/`warning`/`error`/`loading`/默认深色胶囊，`800..=10000ms`；**v0.9.0+** 无打开窗口时独立 `toast(msg, "loading")` 自动复用原生悬浮状态胶囊动画） |
| `mioclip.pushUI(doc)` / `mioclip.popUI(doc?)` | `function(doc) / function(doc?)` | 压入/弹出 `ViewStack` 子页面（上限 4 层）；`popUI(doc)` 弹栈并替换新顶层文档 |
| `mioclip.closeUI()` | `function()` | 关闭当前 UI 弹窗 |
| `mioclip.notifyUI(payload)` | `function(payload): boolean` | 向该扩展所有已打开的独立/置顶窗口投递 `hostNotify` 事件（常用于后台事件 VM 实时刷新界面） |
| `mioclip.fetchAll(reqs, onEach?)` | `function(reqs[], onEach?)` | 并发发起最多 **16** 路 HTTP 请求（每路 `2 MiB` 上限），先到先回调 |
| `mioclip.download(url, destPath, opts?)` | `function(url, path, opts?)` | 流式下载二进制文件到指定路径（仅 `http://`/`https://`，硬上限 `2 GiB`，原子落盘，支持 `overwrite: false` 缓存复用、`useMirror` 镜像回退、`threads` `1..=8`（默认 `4`，`>= 4 MiB` 自动 HTTP Range 多线程分片下载）、独立下载超时（`timeout` 默认 `120s`、上限 `600s`，`idleTimeout` 默认 `10s`、上限 `45s`，活跃下载最多暂停脚本总超时 `30 分钟`）与节流 `onProgress(loaded, total)`（`150ms`）） |
| `mioclip.downloadAll(tasks, onEach?, opts?)` | `function(tasks[], onEach?, opts?)` | 并发批量下载多个文件（最多 32 个任务，`concurrency` 默认 `4`、范围 `1..=8`，完成即回调） |
| `mioclip.ui` | `object` | 21 个声明式 UI 节点构造器：`row`、`col`、`canvas`、`scroll`、`group`、`tabs`、`listItem`、`text`、`markdown`、`diff`（**v0.9.0+** 原生差异对比）、`icon`、`image`、`progress`、`divider`、`spacer`、`button`、`menu`、`select`、`combobox`（`select` 快捷构造器，默认 `searchable: true`，支持 `clearable`/`emptyText`/分组与关键词匹配）、`toggle`、`slider`（**v0.8.0+** 原生滑块）、`input` |
| `mioclip.showSuccess(text?)` | `function(text?: string)` | 标记成功并展示可选提示文本 |
| `mioclip.showFailure(text?)` | `function(text?: string)` | 中止动作并将失败原因返回/记录到日志 |
| `mioclip.run(cmd, args?, opts?)` | `function` | 同步执行本地命令，返回 `{ stdout, stderr, code }` |
| `mioclip.spawn(cmd, args?, opts?)` | `function` | 异步分离拉起桌面应用或命令行进程，返回 `{ ok, pid, error }` |

### 4.2 外部进程与网络请求

#### `mioclip.run(command, args?, options?)`
派生并同步执行本地命令行子进程，等待其退出并返回结果：
```javascript
const res = mioclip.run("git", ["status", "--short"], { showWindow: false });
// res 对象结构: { stdout: string, stderr: string, code: number }
// options 可选: { showWindow?: boolean, hideWindow?: boolean, stdin?: string, cwd?: string }（支持 UTF-8 stdin 管道；Windows 默认隐藏控制台窗口）
if (res.code === 0) {
  return res.stdout.trim() || "Worktree clean";
}
```

#### `mioclip.spawn(command, args?, options?)`
非阻塞、分离地拉起本地 GUI 桌面程序或独立进程，不等待子进程退出。在 Windows 上会自动执行前台激活交接（`AllowSetForegroundWindow(ASFW_ANY)`），确保单实例桌面工具（如翻译器、编辑器）首次点击即可顺畅弹出窗口：
```javascript
const res = mioclip.spawn(mioclip.options.exe_path, ["--action", "selection-text", mioclip.input.text]);
// res 对象结构: { ok: boolean, pid: number, error: string }
// options 可选: { showWindow?: boolean, hideWindow?: boolean, stdin?: string, cwd?: string }（支持 UTF-8 stdin 管道；默认对启动脚本/CLI 隐藏控制台黑框）
if (!res.ok) {
  mioclip.showFailure(`启动失败: ${res.error}`);
}
```

#### `mioclip.fetch(url, options)`
异步发起 HTTP/HTTPS 网络请求（返回真正的非阻塞 `Promise`，支持 `await Promise.all([...])` / `await Promise.race([...])` 真并发，底层并发上限 8 路；同时支持 `onChunk` 流式响应与取消保护）：
```javascript
const response = await mioclip.fetch("https://api.example.com/v1/translate", {
  method: "POST",
  timeout: 15000, // 可选：一次性请求总超时（默认 15s，上限 60s）
  headers: {
    "Content-Type": "application/json",
    "Authorization": `Bearer ${mioclip.options.api_key}`
  },
  body: JSON.stringify({ q: mioclip.input.text })
});

// response 对象提供: .ok (boolean), .status (number), .text() (async), .json() (async)
if (response.ok) {
  const data = await response.json();
  return data.translated_text;
}
```
流式请求（传入 `onChunk(chunk)` 回调）额外支持分片无数据保底超时：
- `timeout`：限制建连 + 收到响应头的时间（默认 `15,000 ms`，范围 `1 ~ 60,000 ms`）。
- `idleTimeout`（别名 `streamTimeout`）：限制两次收到数据之间的最大静默时长，每次收到新分片自动重置（默认 `10,000 ms`，范围 `1 ~ 45,000 ms`）。
- 整个脚本/流式总墙钟时间硬上限为 `180,000 ms`（3 分钟），取消操作会在约 `80 ms` 内中断请求。

```javascript
// 流式请求示例：结合扩展配置自定义超时
await mioclip.fetch("https://api.example.com/v1/chat/completions", {
  method: "POST",
  timeout: Number(mioclip.options.connectTimeoutMs) || 15000,   // 建连 + 响应头
  idleTimeout: Number(mioclip.options.idleTimeoutMs) || 10000,  // 无数据静默超时
  headers: { "Content-Type": "application/json" },
  body: JSON.stringify({ stream: true, messages: [...] }),
  onChunk: (chunk) => {
    mioclip.showText(chunk, { preview: true });
  }
});
```
使用 `XMLHttpRequest` 时可通过 `xhr.timeout = 20000` 设置请求超时（同样受上限钳制）。

**磁盘直传上传（`bodyFile` / `multipart`，上限 `20 MiB`）**：Rust 侧直接读盘发送并拦截敏感密钥路径，无需在 QuickJS 中缓存大体积 Base64/字节数组：
```javascript
// 1. 读取剪贴板图片并按 RFC 7578 multipart/form-data 直传
const img = mioclip.clipboard.readImage();
if (img) {
  await mioclip.fetch("https://api.example.com/upload", {
    method: "POST",
    multipart: [
      { name: "source", value: "mioclip" },
      { name: "file", filePath: img.path, filename: "clip.png", contentType: "image/png" }
    ]
  });
  // 2. 或直接上传原始文件字节
  await mioclip.fetch("https://api.example.com/raw", {
    method: "POST",
    headers: { "Content-Type": "image/png" },
    bodyFile: img.path
  });
  mioclip.notify("上传完成", `${img.width}×${img.height}`);
}
```

**二进制下载返回 Base64（`responseType: "base64"`，上限 `16 MiB`）**：便于调用 OpenAI / Azure / 火山 / 硅基流动等返回原始 `mp3`/`wav` 的 TTS 接口并直接播放：
```javascript
const res = await mioclip.fetch("https://api.example.com/v1/audio/speech", {
  method: "POST",
  responseType: "base64",
  headers: { "Content-Type": "application/json", "Authorization": `Bearer ${apiKey}` },
  body: JSON.stringify({ model: "tts-1", voice: "alloy", input: text })
});
if (res.ok) {
  mioclip.audio.playBase64(res.text(), "mp3");
}
```

**WebSocket 客户端（`mioclip.net.wsConnect`）**：适用于微软 Edge TTS、语音实时合成等 `wss://` 协议：
```javascript
const ws = await mioclip.net.wsConnect("wss://example.com/ws", {
  headers: { Authorization: `Bearer ${token}` },
  timeout: 15000
});
await ws.send("hello");
const msg = await ws.recv(10000); // { type: "text" | "binary" | "close", data, code? }
if (msg.type === "binary") {
  mioclip.audio.playBase64(msg.data, "mp3");
}
await ws.close();
```

| API | 当前执行语义 |
| :--- | :--- |
| 普通 `mioclip.fetch` | 真正异步 `Promise`（单次执行待处理异步任务上限 `64`，底层网络并发上限 `8`） |
| `mioclip.download` | 真正异步 `Promise`（共享 `64` 待处理任务与 `8` 路网络并发上限） |
| `sleep` / `wait` | 真正异步 `Promise`（共享 `64` 待处理任务上限） |
| `mioclip.fetch` + `onChunk` | 流式消费期间占用当前 JS 执行流（不建议与 `Promise.race` 混用） |
| `mioclip.fetchAll` / `mioclip.downloadAll` | 内部多线程并发，调用方等待整批完成并逐项回调 `onEach` |

#### `mioclip.download(url, destPath, options?)`
异步流式下载远程二进制文件到本地路径（返回真正的 `Promise`，可与 `mioclip.fetch` / `sleep` 一起放进 `await Promise.all([...])` 真并发；仅允许 `http://` / `https://`，单文件硬上限 `2 GiB`，每个扩展 `dataDir` 与 `cacheDir` 均各自执行 `4 GiB` 软配额（用于防止意外占满磁盘，`mioclip.fs.writeText` / `appendText` 同样受限；并发下载瞬间可能略有超出），自动记录 `.mioclip.part` + `.mioclip.part.json`（`state: "downloading"`）实现断网/取消/跨镜像断点续传（默认 `resume: true`，校验 `ETag` / `Last-Modified` / `Content-Length`；远端变更时自动作废重下），下完原子替换目标文件；支持 `overwrite: false` 缓存复用、`useMirror` 镜像源自动回退、`threads` 动态分片池 HTTP Range 并发下载（默认 `4`、`>= 4 MiB` 启用，单片失败最多自动重试 3 次，复用 302 跳转直链）、独立下载超时（`timeout` 默认 `120s` / 上限 `600s`、`idleTimeout` 默认 `10s` / 上限 `45s`，活跃下载期间暂停脚本 `180s` 总超时并最多等待 `30 分钟`）以及节流 `onProgress({ loaded, total, percent, speed, resumed })` 回调；用户可在扩展设置右上角 `...` 菜单中点击 **清除缓存数据** 一键清理 `cacheDir`）：
```javascript
const imgPath = mioclip.context.cacheDir + "/model.onnx";
const res = await mioclip.download("https://github.com/org/repo/releases/download/v1/model.onnx", imgPath, {
  overwrite: false,     // 可选：默认 true；设为 false 且文件已存在且非空时直接复用本地缓存
  resume: true,         // 可选：默认 true；中断后保留 .mioclip.part + .mioclip.part.json 并自动续传
  useMirror: true,      // 可选：复用设置中的下载镜像配置并自动回退原地址
  threads: 4,           // 可选：动态分片并发数（1..=8，默认 4）
  maxBytes: 2 * 1024 * 1024 * 1024, // 可选：单次大小上限（硬上限 2 GiB）
  timeout: 120000,      // 可选：单次下载超时（默认 120s，上限 600s）
  idleTimeout: 10000,   // 可选：无数据空闲超时（默认 10s，上限 45s）
  headers: {},          // 可选：自定义请求头
  onProgress: (p) => { /* { loaded, total, percent, speed, resumed }，约每 150ms 节流回调 */ }
});
// res: { ok, status, statusText, path, bytes, contentType, cached, resumed }
if (res.ok) {
  mioclip.toast("下载完成");
}
```

#### `mioclip.downloadAll(tasks, onEach?, options?)`
并发批量下载多个二进制文件（最多 32 个任务，默认 `concurrency: 4`，可配 `1..=8`；支持每项独立覆盖 `overwrite` / `maxBytes` / `timeout` / `headers`，下完一个立即回调 `onEach(index, res)`）：
```javascript
const dir = mioclip.context.cacheDir;
const results = mioclip.downloadAll(
  [
    { url: "https://example.com/1.png", path: dir + "/1.png" },
    { url: "https://example.com/2.png", path: dir + "/2.png" }
  ],
  (idx, res) => {
    if (res.ok) mioclip.patchUI("img_" + idx, { src: res.path });
  },
  { concurrency: 4, overwrite: false }
);
```

> **数据与缓存存储分工建议**
> - **未完成下载清理**：长期中断（超过 7 天）或孤立/损坏的 `.mioclip.part` 残留会在应用启动与后续下载时自动清理；调用 `mioclip.fs.remove(destPath)` 也会一并删除对应的未完成 `.part` / `.part.json` 文件。
> - **用户数据**（生词本、笔记、历史记录）：写入 `mioclip.context.dataDir`（不会被「清除缓存数据」删除）。
> - **可重建缓存**（下载图片、临时音频、中间产物）：写入 `mioclip.context.cacheDir`（用户可通过「清除缓存数据」一键释放）。
> - **敏感密钥**（API Key、Token）：写入 `mioclip.storage.secret` 或声明 `type: secret` 选项（系统加密隔离、不进同步）。
> - **跨设备偏好/轻量状态**：写入 `mioclip.storage.sync`（随本地备份与云同步自动同步）。

### 4.3 标准内置全局函数（直接调用）

| 函数 | 用法示例 | 说明 |
| :--- | :--- | :--- |
| `sleep(ms)` / `wait(ms)` | `await sleep(200);` | 异步等待指定毫秒数 |
| `btoa(str)` | `const b64 = btoa("hello");` | Base64 编码 |
| `atob(b64)` | `const str = atob("aGVsbG8=");` | Base64 解码 |
| `JSON.parse` / `JSON.stringify` | `JSON.stringify(obj)` | 标准 JSON 序列化与反序列化 |
| `console.log(...)` / `warn` / `error` | `console.log("debug info")` | 输出到有界诊断日志（`local/mioclip.log`，来源 `ext:<id>`，单次运行上限 50 条 / `16 KiB`），可在 **设置 → 关于 → 诊断日志** 中实时筛选查看 |

### 4.4 JS 模块导出钩子（`module: main.js`）

支持 CommonJS（`module.exports` / `exports.*`）、`defineExtension(def)` 及轻量 ESM 导出。完整 UI 扩展范例见 [RESULT_CARDS.md](./RESULT_CARDS.md)。

| 导出钩子 | 说明 |
| :--- | :--- |
| `actions` / `action` | 静态数组或动态 `(input, options, context) => ActionItem[]`（`populate` 沙盒 50ms / 16 MiB / 最多 24 项 / 深度 4，支持 LRU 缓存；**v0.8.0+** 暴露只读 `mioclip.storage` / `storage.sync`） |
| `onUIAction(ev, options, context)` | 响应 `showUI` 弹窗内的控件交互事件 |
| `commands` / `onCommand(cmdId, options, context, itemId?)` | 处理清单 `commands` 触发（若返回 `UiDoc` 自动调用 `showUI`） |
| `populateCommand(cmdId, options, context)` | 为 Tools Bar 命令提供动态子菜单 `{ id, title, icon?, showTitle?, separator?, children? }`（只读沙盒 200ms / 16 MiB / 最多 24 项 / 深度 4，仅可读 `storage`/`storage.sync`） |
| `settingsUI(options, context)` / `onSettingsAction(ev, options, context)` | 清单声明 `settings ui: true` 时提供自定义设置页 |
| `onStart` / `onEvent` / `onStop` | 常驻后台事件 VM 生命周期钩子（配合 `events` + `entitlements`，如 `clipboard.change`；`onStart` 2000ms、`onEvent` 3000ms、`onStop` 500ms） |

---

## 5. 多维配置选项系统 (Options)

扩展可通过声明 `options` 字段，在 MioClip 设置界面自动生成可视化的配置面板：

### 5.1 支持的字段类型

| 类型声明 (`type`) | UI 渲染样式 | 说明 |
| :--- | :--- | :--- |
| `string` | 单行输入框（可选「`+ 插入变量`」弹出菜单） | 用于配置普通文本（如端口号、用户名、域名）；支持可选 `tokens` 声明可插入变量（支持分组、中文/英文标签与示例提示），点击直接插入当前光标位置 |
| `text` | 多行文本框（`string` + `multiline: true`） | 用于配置较长的文本模板或多行规则，同样支持 `tokens` 变量插入菜单 |
| `number` / `integer` | 步进数值框（`− \| 输入框 \| +`） | 用于整数或小数配置；支持可选 `min`、`max`、`step`、`unit` 校验与单位显示，JS 中以原生 `number` 传入 |
| `range`（别名 `slider`） | Apple 风格滑动条 + 可编辑数值框 | 用于有界数值区间调节；左侧滑动条与右侧紧凑数字输入框（带可选 `unit` 后缀）双向联动，支持拖拽、键盘方向键微调及直接键入（失焦/回车自动按 `[min, max]` 校正）；支持 `min`、`max`、`step`、`integer` 与 `unit`（如 `ms`、`%`、`px`），JS 中以原生 `number` 传入 |
| `secret` | 密码掩码输入框 (`•••••`) | **用于 API Key、Token 等敏感凭据**。前端自动掩码渲染，日志自动脱敏防泄露 |
| `multiple` | 下拉选择单选框 | 提供枚举选择列表，需配合 `values` 与 `value labels` |
| `boolean` | 开关切换器 (Toggle) | 布尔值开关，值为 `true` 或 `false` |
| `path` / `file` | 路径输入框 + 原生浏览按钮 | 用于配置可执行文件或文件路径；支持 `%ENV%` 环境变量展开、可选 `filters`（默认不限制后缀，且弹窗始终可选 `All Files (*.*)`），以及声明式 `detect` 自动检测 |
| `list` | Schema 驱动列表编辑器 | 允许用户增删改、开关（内置每条 `enabled` 开关，禁用条目不展开）和调整顺序的动态对象列表（持久化为 JSON 数组）；通过 `fields` 自由组合 `string`（`multiline`）、`number`/`integer`、`range`/`slider`、`multiple`、`boolean`、`path` 与 `icon`（支持 `fallback field` 缺省摘要兜底）子字段，可配合动作的 `from option` 在工具条上展开为多个按钮并注入 `mioclip.item` |

### 5.2 配置项定义语法示例
```yaml
options:
  - identifier: exe_path
    label: 可执行文件路径
    type: path
    filters: [exe]
    default value: "%LOCALAPPDATA%\\Programs\\MyTool\\MyTool.exe"
    detect:
      env: [MYTOOL_EXE]                 # 1. 优先读取环境变量
      app names: [com.example.MyTool]   # 2. 检索注册表 App Paths 与 Uninstall 记录
      executable: MyTool.exe            # (InstallLocation 下拼装或从 DisplayIcon 提取)
      candidates:                       # 3. 按顺序探测展开 %ENV% 后的候选路径
        - "%LOCALAPPDATA%\\Programs\\MyTool\\MyTool.exe"
        - "%PROGRAMFILES%\\MyTool\\MyTool.exe"

  - identifier: api_key
    label: API 密钥
    type: secret
    description: 你的服务访问凭证

  - identifier: model
    label: 选择模型
    type: multiple
    values: [gpt-4o-mini, gpt-4o, claude-3-5-sonnet]
    value labels: [GPT-4o Mini (快速), GPT-4o (全能), Claude 3.5 Sonnet]
    default value: gpt-4o-mini

  - identifier: auto_copy
    label: 自动复制翻译结果
    type: boolean
    default value: true

  - identifier: snippets
    label: 常用片段
    type: list
    item label: 片段
    fields:
      - identifier: icon
        label: 外观
        type: icon
        fallback field: content   # 图标留空时自动取 content 的前几个字
      - identifier: content
        label: 内容
        type: string
        multiline: true
        required: true
        tokens:                     # 可选：在字段右上角渲染「+ 插入变量」Apple 风格弹出菜单
          - token: "{{date}}"
            label: 当前日期
            hint: "YYYY-MM-DD"
            group: 日期与时间
    default value:
      - icon: clock
        content: "{{datetime}}"
```

动作也可通过 `from option: snippets`（以及可选的 `icon field`、`title field`）将该列表展开为工具条上的多个独立按钮，并在 JavaScript 中通过 `mioclip.item` 读取被点击条目。

---

## 6. 前置条件与正则匹配 (Requirements & Regex)

MioClip 仅在满足特定条件时才会激活并显示动作，避免干扰用户正常操作。

### 6.1 `requirements` 条件列表
所有条件均支持 `!` 前缀取反（如 `!paste`、`!url`）：
* `text`（别名 `copy`）：当选中文本非空时匹配（未显式声明时的默认缺省值）。
* `url` / `isurl` / `urls`：文本包含 URL / 整体是 URL / 包含多个 URL（`url`/`isurl` 会自动收窄 `mioclip.input.text`）。
* `email` / `emails`：文本包含邮箱 / 多个邮箱（`email` 会自动收窄）。
* `path` / `file` / `folder`（别名 `dir`/`directory`）：本地存在的路径 / 文件 / 文件夹（均自动收窄）。
* `html`（别名 `markdown`）：捕获到了 HTML 富文本内容。
* `formatting` / `cut` / `paste`：基于当前目标应用的选区格式与剪贴板操作支持情况匹配。
* `option-<id>=<value>`：仅当指定配置选项等于 `<value>` 时显示该动作。

### 6.2 正则收窄 (`regex`)
可使用正则表达式提取选中文本中的特定模式，`mioclip.input.text` 会自动收窄为匹配捕获到的文本：
```yaml
actions:
  - title: 打开 IP 详情
    regex: '\b\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}\b'
    url: https://ipinfo.io/***
```

### 6.3 应用程序过滤 (`required apps` / `excluded apps`)
可限定动作仅在某些特定进程激活或排除：
```yaml
required apps: [code.exe, WindowsTerminal.exe] # 仅在 VS Code 和终端激活
excluded apps: [notepad.exe]                   # 在记事本中忽略
```

---

## 7. 动作执行后处理 (After Actions)

动作执行完成后，可通过 `after` 字段指定对返回值的后置处理行为：

| `after` 选项 | 行为说明 |
| :--- | :--- |
| `paste-result` | 将动作返回的字符串写入剪贴板，并自动模拟粘贴替换当前选中文本 |
| `copy-result` | 将动作返回的字符串静默复制到系统剪贴板 |
| `show-result` | 在悬浮条上方以文本气泡形式展示返回值（约 2 秒后自动消失） |
| `preview-result` | 打开独立的预览弹窗展示较长或富文本格式的内容 |
| `none` (默认) | 不做任何后续自动处理（由脚本内部自行决定） |

---

## 8. 实战开发范例

### 示例 1：中英文驼峰与下划线转换 (纯 JavaScript)
```yaml
name: 命名风格转换
identifier: com.mioclip.extension.naming-style
icon: Aa
actions:
  - title: 转换为 camelCase
    javascript: |
      const text = mioclip.input.text.trim();
      return text.replace(/[-_\s]+(.)?/g, (_, c) => c ? c.toUpperCase() : "");
    requirements: [text]
    after: paste-result

  - title: 转换为 snake_case
    javascript: |
      const text = mioclip.input.text.trim();
      return text.replace(/([a-z])([A-Z])/g, "$1_$2").toLowerCase().replace(/[-\s]+/g, "_");
    requirements: [text]
    after: paste-result
```

---

### 示例 2：大模型润色助手 (带 Secret API Key 与 Model 选项)
```yaml
name: AI 文本润色
identifier: com.mioclip.extension.ai-polish
icon: 🤖
description: 调用大语言模型 API 润色并修正选中的英文或中文文本
options:
  - identifier: api_key
    label: OpenAI API Key
    type: secret
  - identifier: model
    label: 选择模型
    type: multiple
    values: [gpt-4o-mini, gpt-4o]
    value labels: [GPT-4o Mini, GPT-4o]
    default value: gpt-4o-mini

actions:
  - title: AI 润色
    javascript: |
      const apiKey = mioclip.options.api_key;
      if (!apiKey) {
        mioclip.showText("请先在设置中填写 API Key");
        return;
      }
      
      const model = mioclip.options.model || "gpt-4o-mini";
      const text = mioclip.input.text;

      const res = await mioclip.fetch("https://api.openai.com/v1/chat/completions", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Authorization": `Bearer ${apiKey}`
        },
        body: JSON.stringify({
          model: model,
          messages: [
            { role: "system", content: "You are a professional writing assistant. Polish and improve the user's text while preserving the original meaning." },
            { role: "user", content: text }
          ]
        })
      });

      if (!res.ok) {
        mioclip.showText(`API 错误 (${res.status})`);
        return;
      }

      const data = await res.json();
      return data.choices[0].message.content.trim();
    requirements: [text]
    after: paste-result
```

---

### 示例 3：本地 Git 状态与分支检测 (CLI 调用)
```yaml
name: Git 状态速览
identifier: com.mioclip.extension.git-status
icon: 🌿
actions:
  - title: Git 状态
    javascript: |
      const branchRes = mioclip.run("git", ["branch", "--show-current"]);
      if (branchRes.code !== 0) {
        return "当前目录非 Git 仓库";
      }
      const branch = branchRes.stdout.trim();
      const statusRes = mioclip.run("git", ["status", "--short"]);
      const diffCount = statusRes.stdout.trim().split("\n").filter(Boolean).length;
      return `分支: ${branch} (${diffCount} 个修改文件)`;
    requirements: [text]
    after: show-result
```

---

## 9. 扩展分发与 `mioclip://` 协议

MioClip 内置注册了系统级自定义协议 `mioclip://`，支持用户在网页、文档中一键点击安装扩展：

### 9.1 远程 URL 一键安装（自动绑定在线更新源）
```
mioclip://install-extension?url=<ENCODED_URL>&id=<EXT_ID>&name=<EXT_NAME>
```
* **参数说明**：
  * `url`：远程 `.zip` 扩展包或 `Config.yaml` 的直链地址。
  * `id`：扩展唯一标识符（如 `com.mioclip.extension.translator`）。
  * `name`：扩展显示名称。
* **行为**：客户端下载注册扩展后，将 `url` 记录为该扩展的更新源。用户在扩展面板点击 `🔄` 更新按钮时，客户端会自动拉取最新版本进行无感平滑升级。

### 9.2 内联 Snippet 直接安装
```
mioclip://install-extension?name=<NAME>&data=<ENCODED_YAML_SNIPPET>
```
* **参数说明**：
  * `data`：经过 URL 编码的完整 YAML 扩展配置文本。
* **行为**：客户端接收到协议后直接在内存中解析并写入用户扩展目录，提示用户安装成功。

---

## 10. 跨扩展能力声明与服务调用 (`provides` / `services`)

从 0.7.0 起，扩展可通过极简的「能力契约 + 服务入口」规范实现松耦合发现与结构化调用，**不污染划词动作条也不占用快捷工具栏**。

### 10.1 在 `Config.yaml` 中声明能力 (`provides`)
使用小写点分命名（`domain.action`），支持同时声明多项能力：
```yaml
provides:
  - ocr.image
  - translate.text
```
宿主对 `provides` 仅做 trim、小写归一化与去重透传，不硬编码具体业务能力名。

### 10.2 在 `main.js` 中导出 `services`
`provides` 中的每个能力名与 `module.exports.services` 中的函数键 **1 对 1 对应**（与 `commands: { id() {} }` 一致）：
```javascript
module.exports = {
  services: {
    "ocr.image"(payload, options, context) {
      return handleRecognizeFile(payload && payload.imagePath);
    },
    "translate.text"(payload, options, context) {
      return handleTranslate(payload && payload.text, payload && payload.to);
    }
  }
};
```
也支持统一的 `onService(name, payload, options, context)` 兜底入口。对于无 `module.js` 的经典 YAML `actions:` 扩展，只要声明了 `provides`，宿主在收到 `service` 调用时会自动把 `payload.text`（或 `text`）映射到其动作匹配。

### 10.3 发现与调用 API
```javascript
// 1. 精确发现声明了某能力的已启用扩展（每项含 id/name/version/icon/hasActions/provides/commands）
const ocrExts = mioclip.extensions.list({ provides: "ocr.image" });

// 2. 弹窗/气泡型调用（fire-and-forget）：目标需在 Config.yaml 严格声明对应 provides
const res = mioclip.extensions.invoke(targetExtId, {
  service: "ocr.image",
  payload: { imagePath: "/path/to/image.png" }
});

// 3. 数据管道型调用（请求-响应）：获取服务 return 的 JSON/文本结果（Promise，绝不 reject，统一返回 { ok, data?, reason?, error? }）
const out = await mioclip.extensions.call(targetExtId, {
  service: "ocr.image",
  payload: { imagePath: "/path/to/image.png" },
  timeout: 30000 // 可选，默认 30s，上限 60s
});
if (out.ok) {
  console.log(out.data);
}
```
被调方会在 `context` 中收到 `callerExtensionId`（调用方扩展 ID，宿主/外部调用时为 `null`）与 `serviceMode`（`"invoke"` 或 `"call"`），可据此区分弹窗或纯数据返回。`services` 键名匹配大小写不敏感。
常见失败 `reason`：`not_installed`、`disabled`、`service_not_found`、`command_not_found`、`no_matching_action`、`invalid_service`、`cancelled`、`execution_error`、`depth_limit`。

### 10.4 推荐标准能力与 Payload 约定
| 能力名 | 推荐 `payload` | 说明 |
| :--- | :--- | :--- |
| `ocr.image` | `{ imagePath: string, language?: string }` | 识别本地图片文件文字 |
| `translate.text` | `{ text: string, from?: string, to?: string }` | 翻译文本 |
| `text.edit` | `{ text: string }` | 打开文本拆词/编辑工作台 |
| `ai.ask` | `{ text: string, prompt?: string }` | AI 问答 / 润色 |
| `tts.speak` | `{ text: string, lang?: string }` | 文本朗读 |
| `image.upload` | `{ imagePath: string }` | 图床上传 |

### 10.5 生命周期事件：`extension.installed`
扩展在 `Config.yaml` 中订阅 `events: [extension.installed]` 后，宿主会在安装或升级完成后派发 `{ type: "extension.installed", isUpdate: boolean, previousVersion?, version }` 事件，便于首次安装时弹出依赖下载引导向导。
