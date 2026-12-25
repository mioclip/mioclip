# MioClip 结果气泡与声明式 UI 开发指南 (Result Bubbles & Declarative UI)

本文档介绍 MioClip 升级后的结果气泡能力（M1）以及对标 Unity `GUILayout` + `GUI(Rect)` + `GUIStyle` 思想设计的声明式原生 UI 引擎（M2）。开发者可以用极简 JSON 节点树（或 `mioclip.ui.*` 构造器）构建多栏、可折叠分组、页签切换、列表项、多事件交互、支持局部刷新与内置朗读的原生悬浮弹窗，无需常驻 JS 虚拟机或编写 CSS。

---

## 目录

1. [概览与设计理念](#1-概览与设计理念)
2. [基础结果气泡能力（M1）](#2-基础结果气泡能力m1)
3. [声明式 UI 根文档 (`ResultCardDoc`)](#3-声明式-ui-根文档-resultcarddoc)
4. [17 个基础原语与 `mioclip.ui` 构造器](#4-17-个基础原语与-mioclipui-构造器)
5. [样式系统 (`NodeStyle` 与 `styles`)](#5-样式系统-nodestyle-与-styles)
6. [多事件模型与无状态回调 (`on` + `onUIAction`)](#6-多事件模型与无状态回调-on--onuiaction)
7. [局部刷新与并发请求 (`patchUI` 与 `fetchAll`)](#7-局部刷新与并发请求-patchui-与-fetchall)
8. [完整实战范例](#8-完整实战范例)
9. [内置跨平台朗读与音频播放](#9-内置跨平台朗读与音频播放)
10. [安全边界与调试注意事项](#10-安全边界与调试注意事项)

---

## 1. 概览与设计理念

MioClip 的声明式 UI 引擎借鉴了 Unity `OnGUI` 中最实用的三部分，并结合桌面悬浮工具场景做了工程化收敛：

| Unity `OnGUI` 概念 | MioClip 对应实现 | 解决的问题 |
| :--- | :--- | :--- |
| `GUILayout` 流式排版 | `row` / `col` / `group` / `tabs` / `divider` / `spacer` | 不算像素坐标就能快速拼出多栏、分组、可折叠面板与页签 |
| `GUI.xxx(new Rect(...))` | `canvas` + 子节点 `rect` | 脱离流式布局，在角落/图片上自由叠加角标或悬浮按钮 |
| `GUIStyle` / `GUISkin` | 节点 `style` + 根级 `styles` 命名表 | 保留样式定制能力，同时自动适配浅/深色主题与 UI 缩放 |
| **关键差异：不走闭包、不每帧重跑 JS** | 纯 JSON 节点树 + 无状态 `onUIAction` 重入 | 折叠、页签切换、滚动、拖拽、Pin 多窗全部由 Rust/NSH 原生 60fps 渲染，**零常驻 JS VM、无内存泄漏** |

---

## 2. 基础结果气泡能力（M1）

所有继续调用 `mioclip.showText(...)` 或 `mioclip.showImage(...)` 的现有扩展，都会自动获得以下升级：

1. **自动 Markdown 渲染**：检测到标题（`# `）、加粗（`**...**`）、无序/有序列表、引用（`> `）、代码块（```` ``` ````）、行内代码（`` `...` ``）、链接（`[text](https://...)`）或分割线（`---` / `***` / `___`）时，自动使用 NSH 内置 `text_view()` 渲染（零新增依赖、支持流式 AI 边输出边排版、链接可点击打开）。
2. **完整滚轮滚动**：移除旧版 `800` 字符 / `16` 行硬截断（保留 `32,000` 字符安全上限），长结果在气泡最大高度内支持滚轮完整浏览。
3. **顶部统一操作栏**：多行、Markdown、预览或已钉住的气泡统一在顶部展示紧凑栏（粘贴 / 复制 / 钉住 / 关闭）；短单行纯文本仍保持轻巧单行胶囊。
4. **正交窗口选项（`window: { ... }`，所有结果气泡通用）**：
   - 将窗口行为与右上角默认按钮显隐统一收口到嵌套对象 `window` 中，只保留互不重叠的正交原子字段，后续扩展新能力（如 `resizable`）可直接向内追加，不再堆砌组合别名：
   - **安全护栏**：最多同时存在 **8 个** 独立窗口（超出自动回收最旧窗口）；右上角 **`×` 关闭按钮始终由宿主强制自带，不可隐藏**。
   - **切换逻辑**：在可拖动弹窗（`closeOnBlur: true`）中点击右上角「钉住」会原地锁定为置顶不关闭，再点恢复自动关闭；在独立窗口（`closeOnBlur: false`）中点击「钉住」仅切换是否始终置顶。

| 字段 | 类型 | 默认 | 说明 |
| :--- | :--- | :---: | :--- |
| `movable` | `boolean` | `false` | 是否可拖动、可聚焦输入（设为 `false` 时使用轻量非激活悬浮气泡；未显式指定时，若 `closeOnBlur: false`、`alwaysOnTop: true` 或开启 `rememberPosition` 自动视为 `true`） |
| `closeOnBlur` | `boolean` | `!alwaysOnTop`（默认 `true`） | 点击外部空白或按 `Esc` 是否自动关闭；设为 `false` 即为独立窗口（点外部不关闭、进入任务栏） |
| `alwaysOnTop` | `boolean` | `false` | 是否始终置顶（未显式指定 `closeOnBlur` 时自动为 `false`、不进任务栏） |
| `rememberPosition` | `boolean \| string` | `false` | 自动记住上次拖动停稳后的窗口位置（持久化到本地 `local/window_positions.json`；传字符串 key 如 `"dict"` 可区分同一扩展的多个弹窗；开启时默认隐含 `movable: true`） |
| `showCopy` | `boolean` | `true` | 控制右上角默认「复制」按钮显隐 |
| `showPin` | `boolean` | `false`（轻量气泡）<br>`true`（面板/独立窗口） | 轻量气泡默认不显示钉住按钮（需显式传 `showPin: true`）；可拖动弹窗与独立窗口默认显示置顶切换开关（传 `showPin: false` 可隐藏） |
| `showSettings` | `boolean` | `false` | 控制右上角「设置」齿轮按钮显隐，点击直接打开当前扩展的设置弹窗 |
| *（无关闭开关）* | — | 强制 `true` | 右上角 **`×` 关闭按钮不可隐藏或拦截** |

```js
// 1. 翻译/查词弹窗（可拖、可输入、点外部空白关闭）
mioclip.showUI({ window: { movable: true }, blocks: [...] });
mioclip.showText("result", { preview: true, window: { movable: true } });

// 2. 独立普通窗口（点外部不关闭、进任务栏）
mioclip.showUI({ window: { closeOnBlur: false }, blocks: [...] });

// 3. 独立置顶窗口（点外部不关闭、始终置顶）
mioclip.showImage(svg, { window: { alwaysOnTop: true } });
```

5. **找回上次结果**：自动记录最近一次成功结果；托盘右键菜单与 macOS Dock 菜单提供 **「显示上次结果」**（无结果时置灰），点击后在鼠标附近重新弹出，无需重跑 AI 或翻译。

---

## 3. 声明式 UI 根文档 (`ResultCardDoc`)

通过 `mioclip.showUI(doc)` 提交 UI 文档（同时在 `popclip.showUI(doc)` 上镜像可用）。

| 字段 | 类型 | 默认 | 说明与限制 |
| :--- | :--- | :---: | :--- |
| `title` | `string` | 无 | 顶部默认操作栏标题（`frameless: true` 时不显示默认标题） |
| `icon` | `string` | 无 | 顶部栏左侧徽标图标（支持内置图标名或内联 `<svg>`，如翻译工具图标） |
| `source` | `string` | 无 | 可选展示的源文本（例如划词原文 `hello`），固定在滚动区上方，超 2 行自动省略 |
| `width` | `number` | `420` | 卡片宽度（DIP），安全限幅 `220..=720`（并受屏幕工作区限制） |
| `maxHeight` | `number` | `500` | 卡片最大高度（DIP），安全限幅 `160..=640` |
| `frameless` | `boolean` | `false` | 隐藏默认标题栏，仅保留极简右上角设置/Pin/关闭控件，让扩展主导首行控制条 |
| `styles` | `Record<string, NodeStyle>` | `{}` | 卡片级命名样式表（类似 `GUISkin.customStyles`），子节点通过 `style: "样式名"` 复用 |
| `actions` | `Record<string, CardActionSpec>` | `{}` | 卡片级可复用命名动作表，任意组件的事件槽位可传字符串名称（如 `submit: "doSearch"`、`press: "doSearch"`）共用同一份定义 |
| `state` | `any` | `null` | 扩展自存的任意 JSON 状态，交互回调时会原样带回 `event.state` |
| `header` | `CardNode` | 无 | **固定头部节点**（始终停留在滚动区上方；常用于放置无边框 `input` + 语言 `select` + `toggle` + 快捷按钮） |
| `blocks` | `CardNode[]` | `[]` | 主体节点列表（独立滚动区域） |
| `footer` | `CardNode` | 无 | **固定底部节点**（始终停留在滚动区下方；常用于放置状态栏、分页或操作按钮） |
| `copyText` | `string` | 无 | 顶部默认「复制」按钮复制的文本（未传时回退为 `source`） |
| `window` | `object` | `{}` | 正交窗口选项 `{ movable?, closeOnBlur?, alwaysOnTop?, rememberPosition?, showCopy?, showPin?, showSettings? }`（见 §2.4，与 `showText`/`showImage` 的 `opts.window` 默认值完全一致） |

**兼容性与全局安全上限**：
- **前向兼容（不设 `version`）**：通过扩展清单的 `mioclipVersion` 控制最低版本要求；同时解析器对未知未来组件类型（`CardNode::Unknown`）自动安全忽略降级，不会导致整张卡片崩溃。
- 最大嵌套深度：`6` 层
- 最大节点数量：`256` 个
- 单节点文本上限：`32,000` 字符（超出末尾自动追加 `…`）

---

## 4. 17 个基础原语与 `mioclip.ui` 构造器

可直接写 JSON 对象，也可使用内置的 `mioclip.ui`（同样挂载在 `popclip.ui`）简写。**所有节点（除未知回退节点外）均统一支持 `hidden?: boolean`（默认 `false`）**，隐藏节点不会渲染也不会占用父容器的 flex `gap` 间距。

### 4.1 布局容器（6 个）

| 原语 `type` | `mioclip.ui` 构造器 | 关键字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `row` | `ui.row(children, opts?)` | `id`, `gap` (`none`\|`xs`\|`sm`\|`md`\|`lg`), `align` (`start`\|`center`\|`end`), `wrap`, `drag`, `hidden`, `rect`, `style`, `children` | 水平流式容器；内部放多个 `col` 即构成多栏布局 |
| `col` | `ui.col(children, opts?)` | `id`, `gap`, `align` (`start`\|`center`\|`end`), `drag`, `hidden`, `rect`, `style`, `children` | 垂直流式容器 |
| `canvas` | `ui.canvas(children, opts?)` | `id`, `width` (`40..=1200`), `height` (`24..=1200`), `drag`, `hidden`, `rect`, `style`, `children` | 相对定位画布；子节点设置 `rect` 后可脱离流式布局绝对定位叠加 |
| `scroll` | `ui.scroll(children, opts?)` | `id`, `direction` (`vertical`\|`horizontal`), `height` (`24..=640`), `maxHeight` (`24..=640`), `gap`, `align`, `scrollbar` (`auto`\|`hidden`), `hidden`, `rect`, `style`, `children` | 独立滚动容器（对应 Unity `BeginScrollView`）；支持纵向局部滚动或横向滚动条（如标签栏、长列表） |
| `group` | `ui.group(id, title, children \| opts, children?)` | `id`, `title`, `icon`, `collapsible`, `collapsed`, `status` (`ok`\|`loading`\|`error`), `hidden`, `on`, `rect`, `style`, `children` | 可折叠、懒渲染分组区块；支持 `status` 加载/报错标识与 `on.toggle` 回调 |
| `tabs` | `ui.tabs(id, value, tabs, opts?)` | `id`, `value`（默认激活页签 id）, `variant` (`segmented`\|`underline`), `tabs: [{ id, label, icon?, disabled?, children }]`, `hidden`, `on`, `rect`, `style` | Apple 风格分段式/下划线式页签；纯本地 60fps 瞬切 + 懒渲染，支持 `on.change` 与 `patchUI(id, { value })` / `patchUI(tabId, { label, disabled, children })` |

> **`rect` 定位字段**（适用于任意节点在 `canvas` 内）：`{ x?, y?, w?, h?, right?, bottom? }`（位置限幅 `-200..=1200`，宽高限幅 `0..=1200`）。
>
> **`drag: true`**：在 Pin 独立置顶浮窗中，按住标记了 `drag: true` 的 `row`/`col`/`canvas` 即可拖动整个窗口。

### 4.2 展示元素（7 个）

| 原语 `type` | `mioclip.ui` 构造器 | 关键字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `text` | `ui.text(text, opts?)` | `id`, `text`, `tone` (`default`\|`muted`\|`accent`\|`primary`\|`danger`\|`error`\|`success`\|`ok`\|`warning`\|`warn`), `size` (`xs`\|`sm`\|`md`\|`lg`\|`xl`), `weight` (`normal`\|`medium`\|`semibold`\|`bold`), `mono`, `hidden`, `rect`, `style` | 轻量单/多行文本 |
| `markdown` | `ui.markdown(text, opts?)` | `id`, `text`, `hidden`, `rect`, `style` | NSH 原生 `text_view()` 渲染，支持可选中复制、流式闭合、点击打开链接 |
| `icon` | `ui.icon(name, opts?)` | `id`, `name`, `size` (`10..=64`), `tone`, `hidden`, `rect`, `style` | 支持内置图标名（如 `volume2`/`copy`/`refresh`）或**内联 `<svg>`**（复用现有 SVG 安全校验，≤ 4 KB、≤ 128 图元） |
| `image` | `ui.image(src, opts?)` | `id`, `src`, `width` (`16..=640`), `height` (`16..=640`), `fit` (`contain`\|`cover`), `hidden`, `on`, `rect`, `style` | 支持内联 `<svg>`（≤ `128 KiB`）、data URI、**本地路径**（如 `mioclip.context.dataDir + "/pic.png"`、`extensionDir`、`~/`，支持 `.svg`/`.png`/`.jpg`/`.webp`/`.gif`，≤ `2 MiB`、≤ `4096×4096`）及 **异步加载的 `https://` 远程图片**（内置 64 条 / 16 MB 有界 LRU 缓存与 8s 超时，加载前显示骨架占位），支持 `press`/`rightClick` |
| `listItem` | `ui.listItem(title \| opts)` | `id`, `title`, `subtitle`, `icon`, `trailing`, `selected`, `disabled`, `hidden`, 简写动作字段（`copy`/`paste`/`speak`/`lang`/`audioUrl`/`openUrl`/`close`/`action`/`payload`）或 `on`, `rect`, `style` | Apple 风格列表行（自带 hover 高亮、对齐间距、长文本省略），适合历史记录、生词本与搜索结果列表 |
| `divider` | `ui.divider(opts?)` | `id`, `vertical`, `hidden`, `rect`, `style` | `1px` 横向或纵向分割线 |
| `spacer` | `ui.spacer(size?, opts?)` | `id`, `size` (`0..=240`), `hidden` | 不传 `size` 时为弹性弹簧（类似 `GUILayout.FlexibleSpace`）；也支持 `ui.spacer({ id, hidden })` |

### 4.3 交互控件（4 个）

| 原语 `type` | `mioclip.ui` 构造器 | 关键字段与默认值 | 说明 |
| :--- | :--- | :--- | :--- |
| `button` | `ui.button(opts)` | `id`, `label`, `icon`（支持内置名与内联 `<svg>`）, `tooltip`, `variant` (`ghost`\|`secondary`\|`primary`\|`danger`), `disabled`, `hidden`, 简写动作字段或 `on` | 默认简写字段（`copy`/`paste`/`speak`/`lang`/`audioUrl`/`openUrl`/`action`/`payload`）会自动归一化为 `on.press`（若未显式提供 `on.press`） |
| `select` | `ui.select(id, value, options, opts?)` | `id`, **`value`（默认选中项）**, `options: [{ label, value }]`, `placeholder`, `variant` (`default`\|`ghost`), `disabled`, `hidden`, `on` | 首次渲染自动把 `value` 注入 `values[id]`；`ghost` 为紧凑无边框行内下拉（适合工具栏）；切换时更新 `values[id]` 并触发 `change` 事件；支持 `patchUI(id, { options, value })` |
| `toggle` | `ui.toggle(id, checked, opts?)` | `id`, **`checked`（默认开关状态）**, `label`, `variant` (`switch`\|`pill`), `disabled`, `hidden`, `on` | 首次渲染自动把 `checked` 注入 `values[id]`；切换时更新 `values[id]` 并触发 `change` 事件 |
| `input` | `ui.input(id, value, opts?)` | `id`, **`value`（默认文本）**, `placeholder`, `variant` (`default`\|`ghost`), `inputType` (`text`\|`integer`\|`number`\|`password`\|`email`\|`url`), `maxLength` (`1..=4000`), **`multiline` (`boolean`)**, **`rows` (`2..=12`, 默认 `3`)**, `disabled`, `readOnly`, `autoFocus`, `hidden`, `on` | 默认单行输入框（自动过滤换行）；设 `multiline: true` 切换为多行文本域（保留换行，对应 Unity `TextArea`）；`ghost` 为无边框透明样式；支持防抖 `change`、`submit`、`blur`、`rightClick` |

---

## 5. 样式系统 (`NodeStyle` 与 `styles`)

所有带 `style` 字段的节点都支持直接传内联对象，或传 `styles` 中定义好的字符串名称：

```json
{
  "styles": {
    "badge": {
      "bg": { "light": "#007AFF", "dark": "#0A84FF" },
      "color": "#FFFFFF",
      "fontSize": 11,
      "fontWeight": "semibold",
      "radius": 6,
      "padding": [2, 6]
    }
  }
}
```

### 5.1 颜色写法 (`CardColor`)
- **语义令牌**（推荐，自动适配浅/深色）：`"default"` / `"foreground"` / `"muted"` / `"primary"` / `"accent"` / `"success"` / `"ok"` / `"warning"` / `"warn"` / `"danger"` / `"error"` / `"surface"`
- **自适应双色对象**：`{ "light": "#1D1D1F", "dark": "#F5F5F7" }`
- **十六进制色号**：`#RGB`、`#RRGGBB` 或 `#RRGGBBAA`

### 5.2 支持的样式字段与安全限幅

| 类别 | 字段 | 类型 / 限幅 |
| :--- | :--- | :--- |
| 排版 | `fontSize` | `number` (`10..=48`) |
| | `fontWeight` | `"normal" \| "medium" \| "semibold" \| "bold"` |
| | `mono` | `boolean`（等宽字体） |
| | `maxLines` | `number` (`1..=200`) |
| | `color` | `CardColor` |
| 盒模型 | `bg` / `borderColor` | `CardColor` |
| | `borderWidth` | `number` (`0..=2`，`> 0` 时绘制 `1px` 边框) |
| | `radius` | `number` (`0..=24`) |
| | `padding` | `number` 或 `[垂直, 水平]` 或 `[上, 右, 下, 左]`（每项 `0..=48`） |
| 尺寸与弹性 | `width` / `height` / `minWidth` / `maxWidth` / `minHeight` / `maxHeight` | `number` (`0..=1200`) |
| | `flex` | `number` (`0..=12`，`>= 1` 时设为弹性填满剩余空间 `flex_1`) |
| | `opacity` | `number` (`0..=1`) |

---

## 6. 多事件模型与无状态回调 (`on` + `onUIAction`)

### 6.1 `CardActionSpec` 动作定义

每个事件槽位都可以同时组合**内置零回调动作**和**自定义 JS 回调**：

```typescript
interface CardActionSpec {
  // —— 以下内置动作在 Rust/NSH 侧直接执行，不启动 JS VM ——
  copy?: string;      // 复制文本到剪贴板
  paste?: string;     // 直接粘贴到目标应用
  speak?: string;     // 系统原生 TTS 朗读
  lang?: string;      // 朗读语言提示（如 "en-US"、"zh-CN"）
  audioUrl?: string;  // 下载并播放在线 http/https 音频
  openUrl?: string;   // 默认浏览器打开链接
  detach?: boolean;   // 将当前气泡脱离为独立窗口（点击外部不消失、不置顶）
  pin?: boolean;      // 脱离并置顶（已脱离时切换置顶状态）
  close?: boolean;    // 关闭当前气泡或独立窗口
  openSettings?: boolean; // 打开当前扩展的设置弹窗
  setValues?: Record<string, any>; // 纯本地更新表单控件值（不启动 JS VM，如清空按钮 `{ query: "" }`）

  // —— 设置 action 后触发扩展回调（可与内置动作同时生效） ——
  action?: string;
  payload?: any;
  debounceMs?: number; // 仅对 input.on.change 生效（限幅 0..=5000ms），防抖触发回调
}
```

> **动态取值模板 `{{values.<id>}}`**：内置动作字符串（`copy` / `paste` / `speak` / `audioUrl` / `openUrl`）支持读取当前输入框/下拉/开关的实时值，例如 `copy: "{{values.query}}"`，用户改完输入框点复制/朗读**完全不用唤起 JS**。

> **复用命名动作（对应“回车和按钮共用同一逻辑”）**：在根级 `actions` 中定义一次，再在 `input.on.submit` 和 `button.on.press` 里传同名字符串即可；JS 侧同样可以封装共享函数给 `onUIAction` 统一调用：
>
> ```javascript
> mioclip.showUI({
>   actions: {
>     doSearch: { action: "search", payload: { from: "shared" } },
>     copyQuery: { copy: "{{values.query}}" }
>   },
>   header: ui.row([
>     ui.input("query", input.text, {
>       placeholder: "输入关键词…",
>       maxLength: 100,
>       on: {
>         change: { action: "live", debounceMs: 200 },
>         submit: "doSearch"
>       }
>     }),
>     ui.button({ label: "搜索", variant: "primary", on: { press: "doSearch" } }),
>     ui.button({ icon: "copy", on: { press: "copyQuery" } })
>   ], { gap: "xs" })
> });
> ```

### 6.2 单组件绑定多个事件

| 组件 | 支持的事件槽位 |
| :--- | :--- |
| `button` | `on.press`（左键点击）、`on.rightClick`（右键点击） |
| `listItem` | `on.press`（左键点击）、`on.rightClick`（右键点击） |
| `select` | `on.change`（值变化；若未指定则默认触发回调）、`on.rightClick` |
| `toggle` | `on.change`（开关变化；若未指定则默认触发回调）、`on.rightClick` |
| `input` | `on.change`（值变化，支持 `debounceMs`）、`on.submit`（回车）、`on.blur`（失焦）、`on.rightClick` |
| `group` | `on.toggle`（折叠/展开变化，`value` 为 `boolean` 表示是否已折叠） |
| `tabs` | `on.change`（页签切换变化，`value` 为新页签 `id`；未指定时纯本地瞬切）、`on.rightClick` |

示例：一个按钮同时支持 **左键复制** + **右键触发扩展高级动作**：

```javascript
ui.button({
  id: "copy_btn",
  icon: '<svg viewBox="0 0 24 24"><path d="M5 12h14"/></svg>',
  label: "操作",
  variant: "secondary",
  copy: "hello", // 自动归一化为 on.press.copy
  on: {
    rightClick: { action: "copy_as_json", payload: { raw: true } }
  }
});
```

### 6.3 回调事件对象 (`CardEventPayload`) 与隔离机制

当任意控件触发回调时，客户端按 **`bubbleId` 隔离**（后台最多保留最近 **16** 个气泡的执行上下文，支持同时打开多个 Pin 窗口且互不串台；同一 `bubbleId` 的新事件会自动取消该窗口未完成的旧请求）：

- **JS 模块扩展（推荐）**：导出 `exports.onUIAction = (event, options, context) => { ... }`。
- **普通脚本扩展**：从 `mioclip.input.uiEvent`（或 `popclip.input.uiEvent`）读取事件对象。

传入的 `event` 结构：

```json
{
  "event": "press | rightClick | change | toggle | submit | blur",
  "component": "button | listItem | select | toggle | input | group | tabs | image",
  "id": "to",
  "action": "retry",
  "payload": "deepl",
  "value": "en",
  "values": { "from": "auto", "to": "en", "auto_speak": true },
  "state": { "engineGroup": "default" },
  "text": "hello"
}
```

> 回调内可以再次调用 `mioclip.showUI(...)` 整体替换 UI，也可以调用 `mioclip.patchUI(...)` 只刷新单个分组或控件。**用户在界面上手动折叠/展开分组的状态和下拉/开关/页签值会在局部刷新时自动保留。**

---

## 7. 局部刷新与并发请求 (`patchUI` 与 `fetchAll`)

### 7.1 `mioclip.patchUI(id, patch)`

按节点 `id`（或 `tabs` 内部单个页签的 `tab.id`）原地更新 UI（不重挂整个弹窗、不闪烁）：

```typescript
interface CardNodePatch {
  // —— 所有节点通用 ——
  hidden?: boolean;        // 显示/隐藏任意节点（不占位、不留 flex gap）
  style?: StyleRef;        // 更新节点样式
  replace?: CardNode;      // 整体替换该 id 对应的节点

  // —— 容器与页签 ——
  title?: string;          // 更新 group / listItem 标题（或 tab label）
  status?: "ok" | "loading" | "error"; // 更新 group 状态指示
  collapsed?: boolean;     // 强制更新 group 折叠状态（懒渲染，首次展开才构造子节点）
  children?: CardNode[];   // 替换 group / row / col / canvas / scroll / tab 的子节点

  // —— 文本与图片 ——
  text?: string;           // 替换 text / markdown 内容
  appendText?: string;     // 流式追加 text / markdown 内容
  src?: string;            // 替换 image 图片来源（支持本地路径与远程 https:// LRU 缓存）

  // —— 交互控件与列表项 ——
  label?: string;          // 更新 button / toggle 文案（或 tab label）
  disabled?: boolean;      // 更新 button / listItem / input / select / toggle / tab 禁用态
  value?: string;          // 更新 input / select / tabs 当前值
  checked?: boolean;       // 更新 toggle 开关状态
  options?: Array<{ label: string; value: string }>; // 动态替换 select 下拉选项
  subtitle?: string;       // 更新 listItem 副标题
  trailing?: string;       // 更新 listItem 右侧文案
  selected?: boolean;      // 更新 listItem 选中高亮
}
```

### 7.2 `mioclip.fetchAll(requests, onEach?)`

QuickJS 运行时内置真正的多线程并发 HTTP 请求（单次最多 **8** 路并发，每路超时默认 `15000ms`、限幅 `500..=30000ms`），哪个请求先返回就立刻回调 `onEach(index, response)`，非常适合多引擎翻译：

```javascript
const responses = mioclip.fetchAll(
  [
    { url: "https://api-a.example.com/t", method: "POST", body: JSON.stringify({ q: text }) },
    { url: "https://api-b.example.com/t?q=" + encodeURIComponent(text) }
  ],
  (idx, res) => {
    // 谁先回来就先刷新对应卡片！
    const cardId = idx === 0 ? "engine_a" : "engine_b";
    mioclip.patchUI(cardId, {
      status: res.ok ? "ok" : "error",
      children: [ui.markdown(res.ok ? res.json().result : `请求失败 (${res.status})`)]
    });
  }
);
```

---

## 8. 完整实战范例

### 范例 A：STranslate 风格多引擎并发翻译卡片

```javascript
const ui = mioclip.ui;

const LANGS = [
  { label: "自动检测", value: "auto" },
  { label: "中文（简体）", value: "zh-CN" },
  { label: "English", value: "en" },
  { label: "日本語", value: "ja" }
];

function makeInitialCard(text, from, to, autoSpeak) {
  return {
    source: text,
    width: 440,
    maxHeight: 540,
    frameless: true,
    state: { version: 1 },
    header: ui.row([
      ui.select("from", from, LANGS, { on: { change: { action: "retranslate" } } }),
      ui.text("→", { tone: "muted" }),
      ui.select("to", to, LANGS, { on: { change: { action: "retranslate" } } }),
      ui.spacer(),
      ui.toggle("auto_speak", autoSpeak, { label: "朗读", variant: "pill" }),
      ui.button({ icon: "volume2", speak: text, tooltip: "朗读原文" }),
      ui.button({ icon: "copy", copy: text, tooltip: "复制原文" })
    ], { gap: "xs", drag: true }),
    blocks: [
      ui.group("bilibili", "Bilibili", { collapsible: true, status: "loading" }, [
        ui.text("翻译中…", { tone: "muted" })
      ]),
      ui.group("deepl", "DeepL", { collapsible: true, status: "error" }, [
        ui.text("凭证无效，请检查设置", { tone: "danger" }),
        ui.button({ label: "重试", variant: "secondary", action: "retry", payload: "deepl" })
      ]),
      ui.group("youdao", "有道查词与翻译", { collapsible: true, status: "ok" }, [
        ui.markdown(`**${text}**`),
        ui.row([
          ui.text("英 /hə'ləʊ/", { tone: "muted", size: "sm" }),
          ui.button({ icon: "volume2", audioUrl: "https://dict.youdao.com/dictvoice?audio=hello&type=1" }),
          ui.spacer(8),
          ui.text("美 /hə'loʊ/", { tone: "muted", size: "sm" }),
          ui.button({ icon: "volume2", audioUrl: "https://dict.youdao.com/dictvoice?audio=hello&type=2" })
        ], { gap: "xs" }),
        ui.divider(),
        ui.markdown("- *int.* 喂，你好\n- *n.* 招呼，问候\n\n**例句**\n'Oh, hello,' he said, with a smile.")
      ])
    ]
  };
}

function runTranslate(text, from, to, autoSpeak) {
  mioclip.showUI(makeInitialCard(text, from, to, autoSpeak));
  // 真实扩展中在此调用 mioclip.fetchAll([...], (idx, res) => mioclip.patchUI(...))
}

exports.actions = () => [{
  title: "多引擎翻译",
  icon: "translate",
  code: (input) => runTranslate(input.text, "auto", "zh-CN", false)
}];

exports.onUIAction = (ev) => {
  const { from = "auto", to = "zh-CN", auto_speak = false } = ev.values || {};
  if (ev.action === "retranslate") {
    runTranslate(ev.text, from, to, auto_speak);
  } else if (ev.action === "retry") {
    mioclip.patchUI(ev.payload, {
      status: "ok",
      children: [ui.markdown(`重试成功（${from} → ${to}）`)]
    });
  }
};
```

### 范例 B：`canvas` + `rect` 自由浮层 + 双栏对比 + 命名样式

```javascript
const ui = mioclip.ui;

mioclip.showUI({
  title: "对照视图",
  styles: {
    pill: { bg: "#007AFF", color: "#FFFFFF", radius: 6, padding: [2, 6], fontSize: 11 }
  },
  blocks: [
    ui.canvas([
      ui.image("<svg viewBox='0 0 120 60'><rect width='120' height='60' fill='#EEE'/></svg>", { width: 120, height: 60 }),
      ui.text("NEW", { rect: { right: 6, top: 6 }, style: "pill" })
    ], { height: 64 }),
    ui.row([
      ui.col([ui.text("原文", { tone: "muted", size: "xs" }), ui.markdown("Hello")], { style: { flex: 1 } }),
      ui.divider({ vertical: true }),
      ui.col([ui.text("译文", { tone: "muted", size: "xs" }), ui.markdown("**你好**")], { style: { flex: 1 } })
    ], { gap: "md" })
  ]
});
```

---

## 9. 内置跨平台朗读与音频播放

- **`speak`（系统原生 TTS）**：文本上限 `4,000` 字符；在同一时刻仅播放一段音频，**再次点击相同内容会直接停止播放**。
  - **Windows**：隐藏调用 `powershell.exe` + `System.Speech.Synthesis.SpeechSynthesizer`（`CREATE_NO_WINDOW`，文本与 `lang` 均经环境变量安全传递，无黑框闪烁与命令注入风险）。
  - **macOS**：`say`。
  - **Linux**：依次尝试 `espeak-ng`、`espeak`、`spd-say`。
- **`audioUrl`（在线音频）**：仅允许 `http://` / `https://`，超时 `10s`，体积上限 `5 MB`，播放完自动清理临时文件。
  - **Windows**：隐藏调用 `PresentationCore` `MediaPlayer`。
  - **macOS**：`afplay`。
  - **Linux**：依次尝试 `ffplay -nodisp -autoexit`、`aplay`。

---

## 10. 安全边界与调试注意事项

- **内联 `<svg>` 校验**：`icon` 与 `image` 中传入的 `<svg>` 都会经过现有安全校验（大小 ≤ 4 KB、图元 ≤ 128，拒绝脚本与危险标签）。
- **无状态与并发取消**：回调每次都会重新创建轻量 QuickJS 上下文并在完成后立刻释放；如果用户在同一个气泡里连续切换语言，前一次尚未完成的回调会被自动取消。
- **默认值与局部刷新**：`select` 的 `value` 和 `toggle` 的 `checked` 只在控件 `id` 尚未写入 `values` 时作为初始值填入，因此后续 `patchUI` 更新其他卡片时不会把用户已经选好的语言/开关重置。
- **源码参考**：
  - 协议、纯 Rust 状态模型与事务引擎：`crates/mioclip-exec/src/ui/`（`mod.rs`、`schema.rs`、`ops.rs`、`sanitize.rs`、`normalize.rs`、`model/`（`mod.rs`、`patch.rs`、`v1_compat.rs`）、`runtime.rs`、`tests.rs`；保留 `pub use ui as card;` 兼容重导出）
  - 跨平台朗读：`crates/mioclip-exec/src/speak.rs`
  - JS API / `fetchAll` / `onUIAction`：`crates/mioclip-exec/src/javascript/`、`crates/mioclip-exec/src/module_rt.rs`
  - 原生 NSH keyed `each()` 渲染器：`crates/mioclip-app/src/ui/card_view/`（`mod.rs`、`store.rs`、`style.rs`、`containers.rs`、`display.rs`、`controls.rs`、`interaction.rs`）
  - 气泡壳与 Pin 窗口：`crates/mioclip-app/src/ui/action_bar/`、`crates/mioclip-app/src/ui/shell/`

---

## 11. M1–M3 引擎升级特性（RFC v2.3 · Frozen）

1. **三态可见性（`hidden`）**：`false`（默认显示）、`true` / `"collapse"`（`Display::None`，不占布局与 `gap`）、`"keepSpace"`（`Visibility::Hidden`，保留布局占位且屏蔽点击/焦点/复制）。隐藏当前聚焦控件会触发失焦但保留 `FormState`。
2. **第 18 原语 `progress`**：`ui.progress(value?, opts?)`；`value: 0..1` 为确定进度条，省略或 `patchUI(id, { value: null })` 清除为不定态。
3. **原子批量事务与动态 CRUD**：
   - `mioclip.patchUI(ops[], { mode?: "atomic" | "bestEffort" })`：默认 `atomic`（预校验全通过再一次性提交，失败零副作用；`>128` 条或未知 `op` 整体拒绝；`Toast`/`Focus`/`ScrollTo`/`Close` 延后至提交后执行）。
   - 支持 `patchNode`、`appendChildren`、`prependChildren`、`insertChildren`（单节点语法糖 `insertAt: { index, children }`）、`removeNode`（`remove: true`）、`replaceNode`（`replace`）、`replaceChildren`（`children`）、`setState`、`setMeta`（支持 `null` 清除）、`toast`、`focus`、`scrollTo`、`pushView`、`popView`、`close`。
   - V1 混合 `{ status, children }` 单节点补丁自动原子展开为 `[PatchNode, ReplaceChildren]`，并保留单节点缺失 `id` 告警忽略兼容性。
4. **新增 JS API 与单一权威通道**：
   - `mioclip.setUIState(value, opts?)`（默认 `merge: true` 浅合并；当前 `state` 为 `null` 时视为空对象 `{}`；上限 `256 KiB`）。
   - `mioclip.toast(message, tone?, durationMs?)`（原生轻提示，`800..=10000ms`，默认 `1800ms`）。
   - `mioclip.pushUI(doc)` / `mioclip.popUI()`（`ViewStack` 上限 4 层，顶栏自动显示 `←` 返回按钮，`Esc` 优先退栈且保留父视图状态）。
   - 启用实时通道时所有更新仅通过 `UiEnvelope`（`window_id` / `view_id` / `generation` / `execution_id` / `sequence`，含代际切换与有界可取消背压队列）下发，脚本结束不再重复提交 `Effect::ShowCard` 快照。
5. **桌面交互与零 JS 筛选**：
   - `ActionSpec` 新增 `toast`、`confirm`（原生确认弹框）、`pop`、`focus`、`scrollTo`。
   - 模板插值支持 `{{values.<id>}}` 与只读路径 `{{state.<dot.path>}}`（对象键与非负整数下标，最大深度 4）。
   - `scroll` / `col` 支持 `filterBy`（仅作用于直接子级 `listItem`，大小写不敏感空格分词 AND，0 次 JS）与 `keyboardNav`（`activeKey` 与业务 `selected` 分离，跳过禁用/隐藏/过滤项）；`scroll` 支持 `autoScrollBottom`。
   - 文档级 `shortcuts` 配合 7 级键盘/IME 优先级拦截（`isComposing` 期间绝不误触发）。
   - `window.resizable`（配合 `minWidth` / `minHeight`）开启可缩放独立窗口，隐含 `movable: true`，`rememberPosition` 同步记忆 `(x, y, w, h)`（向后兼容旧 `[x, y]` 数组格式）。
6. **资源预算**：单视图 `512` 节点、深度 `8`、单节点 `32,000` 字符、单视图文本 `2 MiB`、单视图 `state` `256 KiB`、单包 JSON 解析前校验 `512 KiB`、单批 `128` ops、`ViewStack` `4` 层。
