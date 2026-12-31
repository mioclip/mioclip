# MioClip UI 扩展与结果卡片开发专题 (UI Extensions & Declarative UI Engine)

本文档是 MioClip **v0.6.0 / v0.7.0** 声明式原生 UI 引擎、快捷工具条命令（Tools Bar & Commands）、自定义设置页（`settings ui`）与后台事件 VM（`events`）的权威专题指南。开发者可以使用纯 JSON 文档（或 `mioclip.ui.*` 构造器）配合轻量 QuickJS 模块构建原生、可缩放、支持键盘导航、局部事务刷新与动态子菜单的桌面工具面板，无需 Electron / WebView 或前端构建链。

---

## 目录

1. [概览与架构定位](#1-概览与架构定位)
2. [结果气泡与正交窗口选项 (`window`)](#2-结果气泡与正交窗口选项-window)
3. [根文档协议 (`UiDoc`) 与资源预算](#3-根文档协议-uidoc-与资源预算)
4. [20 个基础原语与 `mioclip.ui` 构造器](#4-20-个基础原语与-mioclipui-构造器)
5. [样式系统 (`NodeStyle`、`UiColor`、`UiRect`)](#5-样式系统-nodestyleuicoloruirect)
6. [零 JS 交互、动作规格 (`UiActionSpec`) 与事件回调](#6-零-js-交互动作规格-uiactionspec-与事件回调)
7. [原子事务刷新 (`patchUI`)、`ViewStack` 与并发请求](#7-原子事务刷新-patchui-viewstack-与并发请求)
8. [Tools Bar 扩展命令与动态子菜单 (`populateCommand`)](#8-tools-bar-扩展命令与动态子菜单-populatecommand)
9. [自定义扩展设置页 (`settings ui: true`)](#9-自定义扩展设置页-settings-ui-true)
10. [常驻后台事件 VM 与 `notifyUI`](#10-常驻后台事件-vm-与-notifyui)
11. [完整实战范例](#11-完整实战范例)
12. [内置朗读、安全边界与源码参考](#12-内置朗读安全边界与源码参考)

---

## 1. 概览与架构定位

MioClip 声明式 UI 引擎的核心理念是：**高频交互由 Rust/NSH 宿主原生管理，低频业务逻辑交给短生命周期 QuickJS 扩展脚本**。

| 能力层 | 实现方式 | 优势 |
| :--- | :--- | :--- |
| **流式排版 / 分组 / 页签** | `row` / `col` / `scroll` / `group` / `tabs` / `divider` / `spacer` | 无需像素计算，自动适配深浅色主题与 100%–150% UI 缩放 |
| **自由叠层布局** | `canvas` + 子节点 `rect` | 在预览图或卡片角落自由叠加角标、浮标与操作按钮 |
| **高频零 JS 交互** | `filterBy` / `keyboardNav` / `reorderable` / `shortcuts` / `confirm` / `toast` / `setValues` | 折叠、页签切换、筛选、拖拽排序、滚动与确认弹窗均在 Rust/NSH 侧 60fps 原生响应 |
| **状态与局部刷新** | `UiModel` / `UiSession` keyed `each()` + 原子 `patchUI(ops[])` | 原地修改属性、文本与列表子项，保留焦点、IME 组合态与滚动位置 |
| **多形态入口** | 划词 `showUI` + 工具条 `commands` + 自定义 `settingsUI` + 后台 `events` | 一套原语打通结果弹窗、独立工具面板、设置页与常驻剪贴板/监听类扩展 |

---

## 2. 结果气泡与正交窗口选项 (`window`)

所有调用 `mioclip.showText`、`mioclip.showImage`、`mioclip.showUI` 的扩展都共享统一的 `window` 配置：

- **自动 Markdown 渲染**：`showText` 检测到标题、加粗、列表、引用、代码块、链接或分割线时自动使用 NSH `text_view()` 渲染，支持流式输出与点击打开链接。
- **长内容滚动**：单节点文本安全上限 `32,000` 字符，超出弹窗最大高度后自动滚轮浏览。
- **找回上次结果**：托盘菜单与 macOS Dock 菜单均提供 **「显示上次结果」**。
- **窗口护栏**：最多同时存在 **8 个**独立窗口（超出回收最旧窗口）；右上角 **`×` 关闭按钮始终由宿主强制保留，不可隐藏或拦截**。

### 2.1 `BubbleWindowOpts` 字段表

| 字段 | 类型 | 默认 | 说明 |
| :--- | :--- | :---: | :--- |
| `movable` | `boolean` | `false` | 是否可拖动、可聚焦输入；显式设为 `resizable: true`、`rememberPosition`、`closeOnBlur: false` 或 `alwaysOnTop: true` 时自动视为 `true` |
| `resizable` | `boolean` | `false` | 开启可缩放独立窗口（自动隐含 `movable: true`）；`frameless: true` 时自动提供边缘拖拽缩放手柄 |
| `minWidth` | `number` | — | 最小宽度（DIP），限幅 `220..=1000` |
| `minHeight` | `number` | — | 最小高度（DIP），限幅 `160..=800` |
| `closeOnBlur` | `boolean` | `!alwaysOnTop`（默认 `true`） | 点击外部或按 `Esc` 是否自动关闭；设为 `false` 即独立窗口（点外部不关闭、进任务栏） |
| `alwaysOnTop` | `boolean` | `false` | 是否始终置顶（未显式指定 `closeOnBlur` 时自动为 `false`） |
| `rememberPosition` | `boolean \| string` | `false` | 记忆窗口位置与尺寸到本地 `local/window_positions.json`（传字符串如 `"quick-launcher"` 可区分多个弹窗；向后兼容旧 `[x, y]` 数组） |
| `positionMode` | `"cursor" \| "remember" \| "perScreen"` | — | 弹窗定位模式（优先级：窗口 `lock` > 清单 `lock` > 用户覆盖 > 窗口默认 > 清单默认 > `rememberPosition` 回退 > `cursor`） |
| `lockPositionMode` | `boolean` | `false` | 锁定 `positionMode`，禁止用户在设置中覆盖 |
| `showCopy` | `boolean` | `true` | 控制右上角「复制」按钮显隐 |
| `showPin` | `boolean` | `false`（轻量气泡）<br>`true`（面板/独立窗口） | 控制右上角「钉住/置顶」按钮显隐 |
| `showSettings` | `boolean` | `false` | 控制右上角「设置」齿轮按钮显隐，点击打开当前扩展设置弹窗 |

> 注意：`showText`/`showImage` 的 `opts.window` 转发除 `positionMode`/`lockPositionMode` 外的上述字段；`showUI` 支持完整的 `BubbleWindowOpts`。

```js
// 1. 可拖动、可缩放且记忆位置的独立工具面板
mioclip.showUI({
  title: "快捷启动",
  window: {
    movable: true,
    resizable: true,
    minWidth: 440,
    minHeight: 380,
    closeOnBlur: true,
    showCopy: false,
    showPin: true,
    rememberPosition: "quick-launcher"
  },
  blocks: [...]
});

// 2. 轻量只读结果气泡
mioclip.showText("result", { preview: true, window: { movable: true } });
```

---

## 3. 根文档协议 (`UiDoc`) 与资源预算

通过 `mioclip.showUI(doc)` 提交声明式 UI 文档（同时兼容 `popclip.showUI(doc)`）。

| 字段 | 类型 | 默认 / 限幅 | 说明 |
| :--- | :--- | :---: | :--- |
| `title` | `string` | — | 顶部默认操作栏标题（`frameless: true` 时隐藏） |
| `icon` | `string` | — | 顶部左侧图标（支持内置图标名、`iconify:`、`appicon:`、内联 `<svg>`） |
| `help` | `string` | — | 在顶栏渲染 `?` 帮助图标按钮，悬停展示操作说明 Tooltip |
| `source` | `string` | — | 可选源文本副标题（固定于滚动区上方） |
| `width` | `number` | `420`（`220..=720`） | 弹窗宽度（DIP，受工作区限幅） |
| `maxHeight` | `number` | `500`（`160..=640`） | 弹窗最大高度（DIP；无顶层 `height` 字段） |
| `frameless` | `boolean` | `false` | 隐藏默认标题栏，仅保留极简右上角控制按钮；配合 `resizable: true` 自动提供边框缩放手柄 |
| `window` | `BubbleWindowOpts` | `{}` | 窗口行为与顶栏按钮配置（见 §2.1） |
| `styles` | `Record<string, NodeStyle>` | `{}` | 文档级命名样式表，节点通过 `style: "name"` 复用 |
| `actions` | `Record<string, UiActionSpec>` | `{}` | 文档级命名动作表，事件槽位传字符串即可复用 |
| `shortcuts` | `Record<string, string \| UiActionSpec>` | `{}` | 文档级快捷键映射（如 `"mod+k"`、`"enter"`、`"up"`、`"down"`；`"escape"` 由宿主保留用于退栈/关闭） |
| `timers` | `UiTimerSpec[]` | `[]` | 宿主托管视图级定时器：`{ id, intervalMs, action?, payload?, enabled? }`（每视图最多 `8` 个、周期限幅 `250ms–1h`、单条 `payload ≤ 16 KiB`；仅在栈顶运行时触发，压栈自动暂停、弹栈恢复、关窗或 `setMeta.timers: null` 自动取消） |
| `state` | `any` | `null`（≤ `256 KiB`） | 文档级自定义 JSON 状态，回调通过 `event.state` 原样回传 |
| `header` | `UiNode` | — | 固定头部节点（常放搜索框、语言下拉、标签栏） |
| `blocks` | `UiNode[]` | `[]` | 主体节点列表（滚动区） |
| `footer` | `UiNode` | — | 固定底部节点（常放状态提示或主操作按钮） |
| `copyText` | `string` | — | 宿主顶栏「复制」按钮复制的文本 |

### 全局安全预算

| 指标 | 上限 |
| :--- | :--- |
| 单视图节点数 (`MAX_NODES`) | `8,192` |
| 最大嵌套深度 (`MAX_DEPTH`) | `8` 层 |
| 视图栈深度 (`MAX_VIEW_STACK`) | `4` 层 |
| 单节点文本 (`MAX_TEXT_CHARS`) | `32,000` 字符 |
| 单视图文本总量 (`MAX_VIEW_TEXT_BYTES`) | `2 MiB` |
| 单视图 `state` | `256 KiB` |
| 单次 `patchUI` 批量指令 | `128` ops |
| 原始 JSON 预校验大小 / 嵌套深度 | `2 MiB` / `40` 层 |

> 前向兼容规则：未知节点 `type` 自动降级为 `Unknown` 安全忽略；未知可选字段忽略；未知事务 `UiOp` 显式拒绝。最低版本要求通过清单 `mioclip version: "0.6.0"` 声明。

---

## 4. 20 个基础原语与 `mioclip.ui` 构造器

所有节点（除 `Unknown` 外）均共享 `NodeCommon`：
- `id?: string`：用于局部更新、表单收集、`focus` / `scrollTo` 与测试标识。
- `hidden?: boolean | "collapse" | "keepSpace"`：**三态可见性** — `false`（默认显示）、`true` / `"collapse"`（`Display::None`，不占位且不留 `gap`）、`"keepSpace"`（`Visibility::Hidden`，保留占位并屏蔽点击/焦点/复制）。
- `rect?: { x?, y?, w?, h?, right?, bottom? }`：仅在 `canvas` 内生效（坐标 `-200..=1200`，尺寸 `0..=1200`）。
- `style?: string | NodeStyle`：命名样式引用或内联样式对象。

### 4.1 布局容器（6 个）

| `type` | `mioclip.ui` 构造器 | 关键字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `row` | `ui.row(children, opts?)` | `gap`, `align`, `wrap`, `drag`, `contextMenu`, `on: { press?, rightClick?, fileDrop? }`, `children` | 水平流式布局；支持整行点击、`style.hoverBg`、原生右键菜单 `contextMenu` 与拖入文件/文件夹 `fileDrop`（**v0.8.0+**） |
| `col` | `ui.col(children, opts?)` | `gap`, `align`, `drag`, `filterBy`, `keyboardNav`, `reorderable`, `contextMenu`, `on: { reorder?, fileDrop? }`, `children` | 垂直流式布局；支持零 JS 筛选、上下键导航、拖拽排序、右键菜单与拖入文件/文件夹 |
| `canvas` | `ui.canvas(children, opts?)` | `width` (`40..=1200`), `height` (`24..=1200`), `drag`, `children` | 相对定位画布，配合子节点 `rect` 自由叠层 |
| `scroll` | `ui.scroll(children, opts?)` | `direction` (`vertical`\|`horizontal`), `height`/`maxHeight` (`24..=640`), `gap`, `align`, `scrollbar` (`auto`\|`hidden`), `filterBy`, `keyboardNav`, `reorderable`, `virtualized`, `estimatedItemHeight` (`16..=600`), `autoScrollBottom`, `on: { reorder? }`, `children` | 独立滚动容器；支持大数据虚拟化列表、零 JS 筛选、拖拽排序与流式自动滚底 |
| `group` | `ui.group(id, title, children \| opts, children?)` | `title`, `icon`, `collapsible`, `collapsed`, `status` (`ok`\|`loading`\|`error`), `on: { toggle? }`, `children` | 可折叠懒渲染分组区块 |
| `tabs` | `ui.tabs(id, value, tabs, opts?)` | `value`, `variant` (`"underline"` 或默认分段式), `tabs: [{ id, label, icon?, disabled?, children }]`, `on: { change?, rightClick? }` | 本地 60fps 瞬切页签，支持通过 `tab.id` 局部 patch |

### 4.2 展示元素（9 个）

| `type` | `mioclip.ui` 构造器 | 关键字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `listItem` | `ui.listItem(title \| opts)` | `title`, `subtitle`, `icon`, `trailing`, `searchText`, `selected`, `disabled`, 简写动作, `on: { press?, rightClick? }` | Apple 风格列表行；`searchText` 供 `filterBy` 零 JS 匹配，`selected` 与键盘 `activeKey` 分离 |
| `text` | `ui.text(text, opts?)` | `text`, `tone`, `size` (`xs`\|`sm`\|`md`\|`lg`\|`xl`), `weight`, `mono` | 轻量单/多行文本 |
| `markdown` | `ui.markdown(text, opts?)` | `text` | NSH 原生 `text_view()` 渲染，支持可选中复制、流式闭合与点击打开链接 |
| `diff` | `ui.diff(original, modified, opts?)` | `original`, `modified`, `mode?` (`"inline"`\|`"split"`\|`"result"`), `originalLabel`, `modifiedLabel`, `showModeSwitch`, `mono` | **v0.9.0+** 纯 Rust 中英文词/字级 Diff（超长文本自动回退行级），支持 `patchNode` `{ original, modified, appendText, mode }` 流式更新；省略 `mode` 时自动继承用户本次运行期上次选择的行内/分栏视图 |
| `icon` | `ui.icon(name, opts?)` | `name`, `size` (`10..=64`), `tone` | 支持 125 个内置图标名、`iconify:<prefix>:<name>`、`appicon:<path>` 与内联 `<svg>` |
| `image` | `ui.image(src, opts?)` | `src`, `width`/`height` (`16..=640`), `fit` (`contain`\|`cover`), `on: { press?, rightClick? }` | 支持内联 `<svg>`（≤ `128 KiB`）、data URI、本地路径（≤ `16 MiB`、≤ `4096×4096`）与异步 `https://`/回环远程图片（LRU 缓存） |
| `progress` | `ui.progress(value?, opts?)` | `value` (`0..=1` 确定态；`null`/省略为不定态), `label`, `tone` | 确定/不定态进度条 |
| `divider` | `ui.divider(opts?)` | `vertical` | `1px` 横向或纵向分割线 |
| `spacer` | `ui.spacer(size?, opts?)` | `size` (`0..=240`) | 固定间距或弹性占位弹簧 |

### 4.3 交互控件（6 个）

| `type` | `mioclip.ui` 构造器 | 关键字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `button` | `ui.button(opts)` | `label`, `icon`, `tooltip`, `variant` (`ghost`\|`primary`\|`secondary`\|`danger`\|`destructive`), `disabled`, 简写动作, `on: { press?, rightClick? }` | 图标支持内置名、`iconify:`、`appicon:` 与内联 `<svg>` |
| `menu` | `ui.menu(opts)` | `label`, `icon`, `tooltip`, `variant`, `placement` (`auto`\|`top`\|`bottom`), `align` (`start`\|`center`\|`end`), `width` (`120..=360`), `disabled`, `items` (≤ `32`) | 下拉/上弹菜单按钮；`UiMenuItem` 支持 `id`、`divider`、`label`、`shortcut` (≤ `32` 字符快捷键提示)、`icon`、`tone`、`disabled`、简写动作、`confirm`、`on.press` |
| `select` | `ui.select(id, value, options, opts?)` / `ui.combobox(...)` | `value`, `placeholder`, `variant` (`"ghost"` 或默认), `options` (≤ `256`，支持分组与关键词), `searchable`, `clearable`, `emptyText`, `disabled`, `on: { change?, rightClick? }` | 首次渲染将 `value` 注入 `values[id]`；支持 `patchUI(id, { options, value })`。**v0.7.0+** 新增 `searchable`/`clearable`/`emptyText` 及快捷构造器 `ui.combobox`（底层 `apple_combobox`） |
| `toggle` | `ui.toggle(id, checked, opts?)` | `label`, `checked`, `variant` (`"pill"` 或默认开关), `disabled`, `on: { toggle?, change?, rightClick? }` | 首次渲染将 `checked` 注入 `values[id]` |
| `slider` | `ui.slider(id, value, opts?)` | `min`, `max`, `step`, `value`, `label`, `unit`, `showValue`, `disabled`, `on: { change? }` | **v0.8.0+** 原生连续/步进滑块控件，首次渲染将 `value` 注入 `values[id]`，支持 `patchNode` 实时更新 |
| `input` | `ui.input(id, value, opts?)` | `value`, `placeholder`, `variant` (`"ghost"` 或默认), `inputType` (`text`\|`password`\|`integer`\|`int`\|`number`\|`decimal`), `maxLength` (`1..=4000`), `multiline`, `rows` (`2..=12`), `disabled`, `readOnly`, `autoFocus`, `on: { change?, submit?, blur?, rightClick? }` | 默认单行过滤换行；`multiline: true` 为多行文本域（**v0.9.0+** 仅设 `style.maxHeight` 不设固定 `height` 时随内容自动增高，配 `on.submit` 时 `Enter` 提交、`Shift+Enter`/`Alt(Option)+Enter` 换行）；支持 `debounceMs` 防抖与 IME 保护 |

---

## 5. 样式系统 (`NodeStyle`、`UiColor`、`UiRect`)

- **`UiColor`**：
  - 语义令牌：`primary`/`accent`、`muted`、`danger`/`error`、`success`/`ok`、`warning`/`warn`、`surface`、`default`/`foreground`
  - 自适应对象：`{ light: "#1D1D1F", dark: "#F5F5F7" }`
  - Hex 色值：`#RGB`、`#RRGGBB`、`#RRGGBBAA`
- **`UiPadding`**：`number` | `[vertical, horizontal]` | `[top, right, bottom, left]`（每项 `0..=48`）。
- **`NodeStyle` 支持字段**：
  - 排版：`fontSize` (`10..=48`)、`fontWeight` (`normal`/`medium`/`semibold`/`bold`)、`mono`、`align` (`start`/`center`/`end`)、`wrap`、`maxLines` (`1..=200`)、`color`
  - 盒模型：`bg`、`hoverBg`、`borderColor`、`borderWidth` (`0..=2`)、`radius` (`0..=24`)、`padding`
  - 尺寸与弹性：`width`、`height`、`minWidth`、`maxWidth`、`minHeight`、`maxHeight` (`0..=1200`)、`flex` (`0..=12`)、`opacity` (`0..=1`)

---

## 6. 零 JS 交互、动作规格 (`UiActionSpec`) 与事件回调

### 6.1 `UiActionSpec`

支持在内置动作字符串中使用 `{{values.<id>}}` 与只读 `{{state.<dot.path>}}`（对象键与非负整数下标，最大深度 4）模板插值：

```typescript
interface UiActionSpec {
  // —— 宿主原生执行（零 JS VM 启动）——
  copy?: string;
  paste?: string;
  speak?: string;
  lang?: string;
  audioUrl?: string;
  openUrl?: string;
  toast?: { message: string; tone?: string; durationMs?: number };
  detach?: boolean;
  pin?: boolean;
  close?: boolean;
  pop?: boolean;
  openSettings?: boolean;
  focus?: string; // 节点 id
  scrollTo?: { id: string; to: "top" | "bottom" | "nearest" | "start" | "center" | "end" };
  setValues?: Record<string, any>;

  // —— 确认门禁与 JS 回调 ——
  confirm?: {
    title: string;
    message: string;
    confirmLabel?: string;
    cancelLabel?: string;
    destructive?: boolean;
  };
  action?: string;
  payload?: any;
  debounceMs?: number; // <= 5000ms
}
```

### 6.2 零 JS 本地交互
- **`filterBy`**：在 `col` / `scroll` 上指定搜索框 `input` 的 `id`，对直接子级 `listItem`（优先匹配 `searchText`，其次 `title`/`subtitle`）做大小写不敏感空格分词 AND 筛选。
- **`keyboardNav`**：`↑`/`↓`/`Enter` 导航自动跳过禁用/隐藏/过滤项，高亮 `activeKey` 与业务 `selected` 分离。
- **`reorderable`**：在 `col` / `scroll` 上启用拖拽排序，松手后派发 `event: "reorder"`（`value: { itemId, fromIndex, toIndex, order }`）。
- **7 级键盘/IME 优先级**：中文/日文/韩文输入法组合态（`isComposing`）期间绝不误触发文档级 `shortcuts`。

### 6.3 回调对象 (`UiEventPayload`)
- JS 模块导出 `exports.onUIAction = (ev, options, context) => { ... }`（非模块脚本通过 `mioclip.input.uiEvent` 读取）。
- 字段：`{ event, component, id, action?, payload?, value?, values, state, text, windowPinned? }`。
- `event` 取值：`"press"` | `"rightClick"` | `"change"` | `"toggle"` | `"submit"` | `"blur"` | `"reorder"` | `"shortcut"` | `"fileDrop"` | `"paste"` | `"timer"` | `"hostNotify"`。
- **v0.8.0+ 文档级 `on.fileDrop` 与 `on.paste`**：在 `UiDoc.on`（或节点 `on`）声明 `fileDrop` 可接收拖入的文件与文件夹（`ev.value.items`: `{ path, name, isDir, isFile, size, mimeType }[]`；常用于接收拖入的工具窗口建议同时设置 `window.closeOnBlur: false`）；在 `UiDoc.on` 声明 `paste` 可响应窗口级 `Ctrl/Cmd+V`（`ev.value.kind`: `"image" | "files" | "text"`，聚焦输入框编辑时不会抢占粘贴）。
- 当 `event === "timer"` 时，`component` 为 `"timer"`，`payload` 为 `{ tick, timestamp, data }`，并按 `timer:<id>` 执行 `latest-wins` 去重防止慢回调堆积。
- 后台按 `bubbleId` 隔离执行，同一窗口新事件自动取消该窗口未完成的旧请求。

---

## 7. 原子事务刷新 (`patchUI`)、`ViewStack` 与并发请求

### 7.1 16 种原子 `UiOp`（推荐）
`mioclip.patchUI(ops, { mode?: "atomic" | "bestEffort" })` 默认 `atomic`（预校验全部通过再一次性提交，失败零副作用；单批上限 `128` ops）：

| `op` | 字段 | 说明 |
| :--- | :--- | :--- |
| `patchNode` | `{ op: "patchNode", id, patch }` | 原地更新节点属性（`NodePropsPatch`：`title`, `status*`, `collapsed`, `text`, `appendText`, `label*`, `variant*`, `disabled`, `src`, `style*`, `value*`, `checked`, `hidden`, `options`, `items`, `subtitle*`, `trailing*`, `selected`, `tone*`, `searchText*`；带 `*` 字段传 `null` 可清除） |
| `appendChildren` | `{ op: "appendChildren", id, children }` | 追加子节点 |
| `prependChildren` | `{ op: "prependChildren", id, children }` | 前置插入子节点 |
| `insertChildren` | `{ op: "insertChildren", id, index, children }` | 指定索引插入子节点 |
| `removeNode` | `{ op: "removeNode", id }` | 移除节点 |
| `replaceNode` | `{ op: "replaceNode", id, node }` | 整体替换节点 |
| `replaceChildren` | `{ op: "replaceChildren", id, children }` | 替换全部子节点 |
| `setState` | `{ op: "setState", value, merge? }` | 更新文档根 `state`（默认 `merge: true`） |
| `setMeta` | `{ op: "setMeta", title?, source?, copyText?, timers? }` | 更新顶栏元信息或视图定时器（字段传 `null` 可清除） |
| `toast` | `{ op: "toast", message, tone?, durationMs? }` | 提交后显示原生轻提示 |
| `focus` | `{ op: "focus", id }` | 提交后聚焦指定控件 |
| `scrollTo` | `{ op: "scrollTo", id, to }` | 提交后滚动到目标位置 |
| `pushView` | `{ op: "pushView", doc }` | 压入 `ViewStack` 子视图（上限 4 层） |
| `popView` | `{ op: "popView" }` | 弹出顶层子视图，保留父视图状态 |
| `popAndReplace` | `{ op: "popAndReplace", doc }` | 弹栈并替换新顶层视图文档 |
| `close` | `{ op: "close" }` | 关闭当前弹窗 |

单节点兼容语法 `mioclip.patchUI(id, patch)` 仍保留，支持 `NodePropsPatch` 外加最多 1 个结构键：`children` / `appendChildren` / `prependChildren` / `insertAt: { index, children }` / `remove: true` / `replace`。

### 7.2 便捷 UI 方法与并发 HTTP
- `mioclip.setUIState(value, { merge? })`、`mioclip.toast(message, tone?, durationMs?)`
- `mioclip.pushUI(doc)`、`mioclip.popUI(doc?)`、`mioclip.closeUI()`
- `mioclip.notifyUI(payload)`：向该扩展所有已打开的独立/置顶窗口投递 `hostNotify` 事件。
- `mioclip.triggerActions(text)`：将文本交给划词动作条弹出处理。
- `mioclip.fetchAll(reqs, onEach?)`：多线程并发请求（最多 `16` 路，每路 `2 MiB` 上限），先到先回调。
- `await Promise.all([mioclip.fetch(...), mioclip.download(...)])`：基于 QuickJS `async/await` 事件循环真并发（待处理上限 `64`，底层网络并发上限 `8`）。

---

## 8. Tools Bar 扩展命令与动态子菜单 (`populateCommand`)

无需选中文本即可从独立 **快捷工具条（Tools Bar）** 直接打开扩展面板或执行静默命令。

### 8.1 清单声明 (`Config.yaml`)
```yaml
mioclip version: "0.6.0"
commands:
  - id: open
    title: { en: "Quick Launcher", zh-CN: "快捷启动" }
    mode: panel     # panel（默认，打开 UI 面板）| silent（静默执行）
    icon: rocket
    # defaultEnabled: false  # 可选，默认 true；设为 false 时安装后默认关闭，需用户在设置中开启
```
> 清单中不需要额外声明 `dynamic submenu` 字段——只要 JS 模块导出 `populateCommand`，宿主会自动启用动态子菜单。

### 8.2 模块导出
- `exports.commands = { open: (options, context, itemId) => UiDoc | void }`（或 `exports.onCommand = (cmdId, options, context, itemId) => ...`；若直接返回包含 `blocks`/`header`/`footer` 的 `UiDoc`，宿主会自动调用 `showUI`）。
- `exports.populateCommand = (cmdId, options, context) => DynamicCommandItem[]`：
  - 运行在 LRU 缓存的只读 QuickJS 沙盒中（超时 `200ms`、内存 `16 MiB`、最多 `24` 项、最大嵌套 `4` 层；仅开放 `storage.get/keys` 与 `storage.sync.get/keys` 只读访问，禁用网络、写入、弹窗与 `storage.secret`）。
  - 返回项结构：`{ id, title, icon?, showTitle?, separator?, children? }`。
  - `showTitle: true` 会自动规范化为 `labeled:<icon>`（在工具条显示「图标 + 文字」）。
  - 应用项推荐使用 `icon: "appicon:" + targetPath` 跨平台提取原生应用图标（Windows 解析 `.lnk`/`.exe` 且去除快捷方式角标，macOS `.app`，Linux `.desktop`）。

---

## 9. 自定义扩展设置页 (`settings ui: true`)

当标准 9 种 `options` 类型不足以表达复杂的分组管理、列表排序或导入/导出界面时，可在清单声明 `settings ui: true`：

```yaml
mioclip version: "0.6.0"
settings ui: true
```

然后在 JS 模块中导出：
- `exports.settingsUI = (options, context) => UiDoc | void`：点击扩展设置时调用，返回的 `UiDoc` 直接在设置弹窗内由声明式 UI 引擎原生渲染。
- `exports.onSettingsAction = (ev, options, context) => { ... }`：处理设置页内的按钮、输入、开关与菜单事件（未导出时回退到 `onUIAction`）。

---

## 10. 常驻后台事件 VM 与 `notifyUI`

需要持续监听剪贴板等系统事件的扩展（如剪贴板历史）可声明 `events` 与对应 `entitlements`：

```yaml
mioclip version: "0.6.0"
entitlements: [clipboard]
events: [clipboard.change]
```

JS 模块导出以下三个生命周期钩子（`16 MiB` 内存隔离，每 16 次事件自动 GC）：
- `exports.onStart = (options, context) => { ... }`（超时 `2000ms`）
- `exports.onEvent = (ev, options, context) => { ... }`（超时 `3000ms`）
  - 文本事件：`{ type: "clipboard.change", kind: "text", text, hash, charCount, sourceApp, timestamp }`
  - 图片事件：`{ type: "clipboard.change", kind: "image", imagePath, thumbPath?, width, height, hash, sourceApp, timestamp }`（PNG + 240×180 缩略图保存于扩展 `<dataDir>/clipboard/`）
  - 整分定时事件：`events: [timer.minute]`（无需 `entitlements`，仅在有启用扩展订阅时于整分钟边界派发 `{ type: "timer.minute", timestamp, epochSec }`，0 订阅时 0% 空闲 CPU）
  - 写入本地历史后可调用 `mioclip.notifyUI({ type: "refresh" })`，所有已打开的独立窗口将收到 `event: "hostNotify"` 并原地 `patchUI` 刷新。
- `exports.onStop = (options, context) => { ... }`（超时 `500ms`，停用/卸载/重载/退出时调用）

---

## 11. 完整实战范例

### 范例 A：快捷启动工具条命令 + 动态子菜单 + 原生文件选择
```js
const ui = mioclip.ui;

function loadItems() {
  return mioclip.storage.get("items") || [];
}

exports.populateCommand = (cmdId) => {
  if (cmdId !== "open") return [];
  const items = loadItems();
  const out = items.map((it) => ({
    id: it.id,
    title: it.title,
    icon: it.kind === "app" ? `appicon:${it.target}` : "folder",
    showTitle: it.kind === "folder"
  }));
  out.push({ separator: true });
  out.push({ id: "__manage__", title: "管理启动项…", icon: "settings-2" });
  return out;
};

exports.commands = {
  open(options, context, itemId) {
    if (itemId && itemId !== "__manage__") {
      const hit = loadItems().find((it) => it.id === itemId);
      if (hit) mioclip.openPath(hit.target);
      return;
    }
    const items = loadItems();
    return {
      title: "快捷启动",
      icon: "rocket",
      help: "点击条目打开，↑↓ 键盘选择，Esc 关闭",
      width: 480,
      maxHeight: 540,
      window: { movable: true, resizable: true, minWidth: 400, minHeight: 320, rememberPosition: "quick-launcher" },
      header: ui.row([
        ui.input("q", "", { placeholder: "搜索启动项…", style: { flex: 1 } }),
        ui.menu({
          id: "add",
          label: "添加",
          icon: "plus",
          variant: "primary",
          items: [
            { id: "add-app", label: "选择应用…", icon: "file-plus", on: { press: { action: "pickApp" } } },
            { id: "add-dir", label: "选择文件夹…", icon: "folder", on: { press: { action: "pickFolder" } } }
          ]
        })
      ], { gap: "xs" }),
      blocks: [
        ui.scroll(
          items.map((it) => ui.listItem({
            id: `row-${it.id}`,
            title: it.title,
            subtitle: it.target,
            icon: it.kind === "app" ? `appicon:${it.target}` : "folder",
            on: { press: { action: "launch", payload: it.target } }
          })),
          { id: "list", filterBy: "q", keyboardNav: true, style: { flex: 1 } }
        )
      ]
    };
  }
};

exports.onUIAction = async (ev) => {
  if (ev.action === "launch") {
    mioclip.openPath(ev.payload);
    mioclip.closeUI();
  } else if (ev.action === "pickApp") {
    const file = await mioclip.dialog.openFile({ title: "选择应用" });
    if (file) mioclip.toast(`已选择：${file}`, "success");
  } else if (ev.action === "pickFolder") {
    const dir = await mioclip.dialog.openFolder({ title: "选择文件夹" });
    if (dir) mioclip.toast(`已选择：${dir}`, "success");
  }
};
```

### 范例 B：后台监听 + `notifyUI` 实时刷新窗口
```js
exports.onStart = () => {};
exports.onEvent = (ev) => {
  if (ev.type !== "clipboard.change" || ev.kind !== "text") return;
  const list = mioclip.storage.get("history") || [];
  list.unshift({ id: ev.hash, text: ev.text, ts: ev.timestamp });
  mioclip.storage.set("history", list.slice(0, 50));
  mioclip.notifyUI({ type: "refresh" });
};
exports.onStop = () => {};
```

---

## 12. 内置朗读、安全边界与源码参考

- **`speak`（原生 TTS）**：上限 `4,000` 字符，同时仅播一段，再次点击相同内容停止。Windows 使用隐藏 `System.Speech`（环境变量安全传参），macOS 使用 `say`，Linux 回退 `espeak-ng`/`espeak`/`spd-say`。
- **`audioUrl`（在线音频）**：仅 `http://`/`https://`，超时 `10s`，上限 `5 MiB`（Windows `MediaPlayer` / macOS `afplay` / Linux `ffplay`/`aplay`）。
- **图标安全**：内联 `<svg>` 上限 `4 KiB` / `128` 图元，拒绝 `<script>`、`<foreignObject>`、`<image>`、`<use>`、`javascript:` 与 `on*=`。
- **对话框安全**：`mioclip.dialog.*` 单飞互斥、暂停脚本超时上限 `30` 分钟、在 `populate`/`populateCommand` 沙盒中禁用。
- **源码参考**：
  - UI 协议、模型与事务：`crates/mioclip-exec/src/ui/`（`schema.rs`、`ops.rs`、`sanitize.rs`、`normalize.rs`、`runtime.rs`、`model/`）
  - JS 宿主与模块运行时：`crates/mioclip-exec/src/module_rt.rs`、`crates/mioclip-exec/src/javascript/`、`crates/mioclip-exec/src/dialog.rs`、`crates/mioclip-exec/src/storage.rs`
  - 原生 NSH 渲染器：`crates/mioclip-app/src/ui/ui_engine/`（`mod.rs`、`store.rs`、`style.rs`、`containers.rs`、`display.rs`、`controls.rs`、`interaction.rs`）
  - 图标与 `appicon:`：`crates/mioclip-app/src/ui/icons/`、`crates/mioclip-app/src/backend/app_icon.rs`
