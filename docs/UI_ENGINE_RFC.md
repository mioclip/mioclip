# MioClip 声明式 UI 引擎架构设计文档（RFC v2.3 · Frozen）

| 元信息 | 内容 |
| :--- | :--- |
| **状态** | Frozen — Ready for M0（核心协议与范围已冻结，不再扩增新原语，待进入 M0 验证） |
| **目标版本** | MioClip `0.6.x+` |
| **基线提交** | `feat/result-cards` @ `cb3d232` |
| **兼容性契约** | 对 V1 JSON 结构、默认值、回调参数、事件顺序与单节点 `patchUI` 容错语义保持向后兼容（详见 §1.3） |
| **核心定位** | **高频交互由宿主管理，低频业务逻辑交给无状态短生命周期 JS 扩展** |

---

## 1. 架构原则、兼容性契约与非目标

### 1.1 架构原则（替代模糊口号）
1. **无常驻 JS VM**：脚本执行完立即销毁 QuickJS；本质是事件驱动的本地原生 Server-Driven UI（Server 为短生命周期扩展脚本）。
2. **高频交互归宿主，低频业务归脚本**：列表过滤、键盘导航、表单编辑态、折叠、确认弹窗、快捷键、滚动、Toast 与视图返回均在 Rust 宿主原生处理。
3. **正交可扩展边界**：
   - 新增节点类型不修改传输层；
   - 新增宿主副作用动作不修改渲染树；
   - 替换原生渲染实现（当前为 NSH）不修改扩展 JSON 协议。
4. **单一权威来源**：启用实时更新通道时，UI 运行时是唯一权威状态持有者，杜绝“实时流 + 最终快照”双重提交。
5. **业务 `id` 与内部句柄分离**：扩展作者永远只操作声明式 JSON 与业务 `id`，不接触 Rust 生命周期、`NodeKey`、`Signal` 或组件挂载概念。

### 1.2 显式非目标（红线）
- 不引入常驻 JS VM、Node.js Worker、React Reconciler 或进程内 WebView（复杂网页继续走 `mioclip.openHtml`）。
- 不引入后台 `setInterval` / 轮询定时器。
- 不引入完整 CSS / DOM 盒子模型（仅保留类型化 `NodeStyle` 安全白名单与限幅）。
- 不允许隐藏、禁用或拦截宿主右上角 **`×` 关闭按钮**。
- 暂不引入 `doc.version`（继续依赖扩展清单 `mioclipVersion`）。

### 1.3 兼容性契约与协议演进规则
1. **兼容范围**：现有 V1 扩展的 JSON 文档、字段默认值、`onUIAction(ev, opts, ctx)` 参数结构、事件触发顺序、`mioclip.patchUI(id, patch)` 单节点缺失 `id` 忽略并告警语义均保持兼容。
2. **未知能力分级处理**：

| 未知类型 | 处理策略 |
| :--- | :--- |
| 未知展示节点 `type` | 降级为 `CardNode::Unknown`（安全忽略，不崩溃） |
| 未知可选属性字段 | 忽略并记录 `debug/warn` 日志 |
| 未知或不支持的事务 `UiOp` | **显式拒绝**（绝不静默视为成功） |

---

## 2. 业界方案横评与取舍

| 参考框架 | 核心范式 | 吸收的精华 | 明确放弃 |
| :--- | :--- | :--- | :--- |
| **AutoHotkey v2 (`Gui`)** | 命令式句柄（`Add`/`OnEvent`/`Submit`） | 心智直观、表单一键收集（`ev.values`）、清晰窗口事件 | 常驻进程 + 闭包引用（改用 `id` + `UiOp`） |
| **Unity OnGUI** | `GUILayout` + `GUI(Rect)` + `GUIStyle` | 高自由度混排（多栏、折叠、页签、画布叠加、命名样式） | 每帧重跑脚本 |
| **Raycast / Vicinae** | React + Node Worker 发原子树指令给原生宿主 | 原子变更协议、原生 `Toast`/`ConfirmAlert`、键盘流、页面导航栈 | Node.js/npm 构建链、几十 MB 常驻内存、僵硬页面模板 |
| **Adaptive Cards / Block Kit** | 无状态纯 JSON + 数据模板分离 | `UI` 与 `State` 解耦、Zero Code-Behind、插值模板（`{{values.*}}`/`{{state.*}}`） | 仅适合弱交互消息卡片 |
| **Hammerspoon (`hs.chooser`)** | 原生极速过滤选择器 | **零 JS 60fps 本地列表筛选** | 进程内 `WKWebView` |
| **PopClip** | 划词微上下文 + 单文件零构建 | 划词瞬弹、单文件零门槛 | 仅限单行图标动作条 |

---

## 3. 现状瓶颈诊断（基于 `cb3d232`）

对照现有源码（[card.rs](../crates/mioclip-exec/src/card.rs)、[javascript/mod.rs](../crates/mioclip-exec/src/javascript/mod.rs)、[card_view.rs](../crates/mioclip-app/src/ui/card_view.rs)、[shell/mod.rs](../crates/mioclip-app/src/ui/shell/mod.rs)、[backend/mod.rs](../crates/mioclip-app/src/backend/mod.rs)），存在 5 个根问题：

1. **顶层 block 粗粒度重绘**：[card_view.rs](../crates/mioclip-app/src/ui/card_view.rs) 使用 `Signal<ResultCardDoc>` 与顶层 `block_memo`。若 `scroll` 中第 100 条消息变化，整个顶层 `scroll` 均会失效并重建子树，破坏滚动态与焦点。
2. **双重提交风险**：[javascript/mod.rs](../crates/mioclip-exec/src/javascript/mod.rs) 在 `showUI`/`patchUI` 中既实时 `emit_live_card(...)`，又在本地维护 `show_card` 并在脚本结束通过 `Effect::ShowCard` 返回最终快照。新增 `appendChildren`/`appendText`/`pushUI`/`toast` 等非幂等操作后会造成重复提交或覆盖用户编辑态。
3. **割裂的双传输通道**：首次执行走 `pending_card_patches` JSON 字符串队列，`onUIAction` 走 `CardStreamEvent` channel，增加新宿主指令需双份维护。
4. **缺少动态 CRUD、事务原子性、根 `state` 更新与异步归属信封**：没有 `UiEnvelope`（`window_id`/`view_id`/`generation`/`execution_id`/`sequence`），在引入 `ViewStack` 后无法防止过期请求污染新页面。
5. **单文件膨胀与桌面交互缺口**：`card.rs`（2,477 行）与 `card_view.rs`（2,363 行）重复声明节点通用字段；缺少 `progress`、`toast`、`confirm`、`shortcuts`、`pushUI`/`popUI`、`window.resizable` 与零 JS `filterBy`。

> **已核实的现有能力**：
> - 网络流式分片 **已在 [javascript/mod.rs](../crates/mioclip-exec/src/javascript/mod.rs) 实现** `mioclip.fetch(url, { onChunk })`（`__mioclip_native_fetch_stream`），AI 流式场景可直接复用，无需新增网络流 API。
> - `nsh-core-0.11.0` 原生已提供 keyed `each(items, key, row)`（在 `src/element/flow.rs` 中保留未变更项的节点与绑定）以及 `ElementRef::{focus, blur, scroll_to, scroll_to_end}`。

---

## 4. 目标分层架构

统一架构图与正文职责编号：

```mermaid
flowchart LR
    JS["扩展 JS 脚本\nshowUI / patchUI / onUIAction"] --> ADP["JS API Adapter\n快捷糖归一化\n返回 accepted 语义"]
    ADP --> L1["Layer 1 · UI Protocol\nmioclip-exec::ui (纯 Rust)\nDocument / NodeCommon / UiOp"]
    L1 --> L2["Layer 2 · UI Runtime\nUiSession / UiEnvelope\nExecutionRegistry / 事务 / 背压"]
    L2 --> L3["Layer 3 · UI Model (纯 Rust)\nNodeStore / FormState / ViewStack\nInteractionState / 配额 / GC"]
    L3 --> L4["Layer 4 · Native UI (NSH)\nui_engine/ + keyed each()\nElementRef / IME 优先级"]
    L4 --> HOST["Desktop Host\nWindow / Clipboard / Audio / URL"]
    L4 -.->|"业务事件"| L2
    L2 -.->|"无状态重入"| JS
```

### 4.1 各层职责与模块拆分
- **Layer 1 · UI Protocol（`crates/mioclip-exec/src/ui/`，不依赖 NSH）**
  - `mod.rs`：导出与内部重导出；
  - `schema.rs`：`ResultCardDoc`、`NodeCommon`（`#[serde(flatten)]` 收敛 `id`/`hidden`/`rect`/`style`）、18 原语（现有 17 + `progress`）、`WindowOpts`、`ActionSpec`、`NodeStyle`；
  - `ops.rs`：`UiUpdate`、`UiOp`、`PatchField<T>` 三态字段、`ToastSpec`、`ConfirmSpec`；
  - `sanitize.rs`：静态安全校验、尺寸限幅、SVG/媒体/输入校验；
  - `normalize.rs`：将 JS 快捷写法归一化为内部无冲突原子 `UiOp`。
- **Layer 2 · UI Runtime（纯 Rust 运行时内核）**
  - `UiSession`、`UiEnvelope`、`ExecutionRegistry`（取消与顺序保证）；
  - 统一更新通道（消除 `pending_card_patches` JSON 队列与双重提交）；
  - 事务预校验器（Atomic `Batch` 与显式 `bestEffort`）；
  - 帧调度器与背压合并（`Frame Scheduler`）。
- **Layer 3 · UI Model（纯 Rust 状态模型，不绑定 NSH `Signal`）**
  - `NodeStore`（扁平节点表、父子索引、`id` 唯一性索引、子树 GC）；
  - `FormState`、`InteractionState`、`ViewState`、`ViewMeta`、`ViewStack`；
  - 总量资源预算核算器。
- **Layer 4 · Native UI & Interaction（`crates/mioclip-app/src/ui/ui_engine/`）**
  - `mod.rs`：渲染入口、窗口与 `ViewStack` 挂载；
  - `style.rs` / `containers.rs` / `display.rs` / `controls.rs` / `interaction.rs`：通过 keyed `each()` 与 `ElementRef` 驱动 NSH 原生控件、快捷键/IME 优先级、`toast`/`confirm`/`filterBy`。

> 暂不拆分新 crate，先以清晰模块边界落地；协议语义与事务规则保持纯 Rust，便于离线单测及未来渲染层演进。

### 4.2 原语总览、双模式隐藏、列表体系与样式定位系统

#### 18 个正交原语总览
- **布局容器（6）**：`row`、`col`、`canvas`、`scroll`、`group`、`tabs`
- **展示元素（8）**：`text`、`markdown`、`icon`、`image`、`listItem`、`progress`（新增）、`divider`、`spacer`
- **交互控件（4）**：`button`、`select`、`toggle`、`input`

其中 `NodeCommon` 统一承载 `id`、`hidden`、`rect`、`style`，并通过 `#[serde(flatten)]` 保持 V1 JSON 键名不变。

> **原语克制原则**：可以通过已有原语组合完成的功能，优先提供 JS 组合函数（如未来 SDK 封装 `ui.form`、`ui.card`、`ui.searchList`、`ui.chatMessage`）；只有需要特殊原生渲染、性能优化或交互能力时，才新增底层 `CardNode` 变体。

#### 双模式隐藏语义（`NodeVisibility`，单字段三态无冲突）
经核实，`nsh-core-0.11.0/src/element/style.rs` 原生同时支持 `.hidden()`（`taffy::Display::None`）与 `.invisible()`（`StyleKey::Visibility`）。为避免多个布尔字段互相冲突，统一扩展既有 `hidden` 字段为三态（**兼容 V1 `boolean`**，不再引入独立的 `visible`/`invisible`/`display` 属性）：

- `hidden: false`（默认）→ `Visible`
- `hidden: true` 或 `"collapse"` → `Collapse`（映射 `.hidden()` / `Display::None`）
- `hidden: "keepSpace"` → `KeepSpace`（映射 `.invisible()` / `Visibility`）

**核心原则：隐藏是呈现状态，不是数据删除，也不是安全隔离。** 宿主业务语义矩阵如下：

| 行为 | `Visible` | `Collapse` | `KeepSpace` |
| :--- | :---: | :---: | :---: |
| 占用布局与 `gap` | 是 | **否** | **是** |
| 鼠标交互（点击/悬停） | 是 | 否 | 否 |
| Tab 键盘导航 | 是 | 否 | 否 |
| 用户直接选择并复制节点文本 | 是 | 否 | 否 |
| 自动收集可见文本 | 是 | 否 | 否 |
| 保留节点与表单值 | 是 | 是 | 是 |
| `ev.values` 返回 | 是 | 是 | 是 |
| 显式模板引用（`{{values.*}}`） | 是 | 是 | 是 |
| 显式根级 `copyText` | 不受影响 | 不受影响 | 不受影响 |
| 按 ID 执行 `patchUI` | 是 | 是 | 是 |

- **`keepSpace` 边界说明**：仅保证**隐藏期间节点仍参与布局计算**；若隐藏后又改动了文本导致自然宽度变化，仍可能引发布局移动。需要绝对不抖动时应显式设置 `style: { width: ... }`。
- **隐藏当前聚焦控件**：隐藏节点及其子树后不允许继续持有活动键盘焦点，由宿主执行焦点退出/转移并保留已提交表单值；重新显示时**不自动抢回焦点**（需聚焦时显式调用 `Focus`）。明确区分：**更新兄弟节点不打断中文 IME；主动隐藏正在输入的控件允许退出焦点。**
- `patchUI(id, { hidden: false | true | "keepSpace" })` 支持三态动态切换；与 `RemoveNode` 的区别是后者彻底销毁并回收子树。

#### 列表体系（`listItem` 与组合模式）
- **`listItem` 完整字段契约**：`id`、`icon`、`title`、`subtitle`、`trailing`、`selected`、`disabled`、`hidden`（三态）、`searchText`（可选过滤索引文本，未填默认匹配 `title + " " + subtitle`）、快捷动作（`copy`/`paste`/`speak`/`lang`/`audioUrl`/`openUrl`/`close`/`action`/`payload`）及 `on: { press, rightClick }`。
- **4 种组合模式**：
  1. **普通滚动列表**：`scroll` + `listItem`；
  2. **分组折叠列表**：`group`（可折叠、懒渲染）+ `listItem`；
  3. **搜索键盘列表**：容器设置 `filterBy: "<input_id>"` + `keyboardNav: true`（**第一版仅作用于直接子级 `listItem`**，不泛化到任意容器子树）；JS 调用口径：搜索过滤 **0 次 JS**、方向键导航 **0 次 JS**、`Enter` 执行原生动作 **0 次 JS**、`Enter` 执行自定义 `action` 按需启动 JS；
  4. **动态增删列表**：配合 `AppendChildren` / `PrependChildren` / `InsertChildren` / `RemoveNode`（如历史记录、待办、聊天消息）。
- **`selected` 与键盘高亮 `activeKey` 职责分离**：

| 状态 | 所有者 | 含义 |
| :--- | :--- | :--- |
| `selected` | 扩展 / 节点模型 | 业务已选中状态（如勾选标记） |
| `activeKey` | `InteractionState` | 当前键盘导航高亮目标 |
| `hovered` | 原生 View | 鼠标悬停 |
| `focused` | 原生 View | 键盘焦点 |

  - 导航规则：方向键仅修改 `activeKey`（不自动修改 `selected`）；`Enter` 执行 `activeKey` 对应项的 `on.press`；自动跳过禁用、隐藏或被过滤项；当前高亮项被删除后自动移至下一条可用项；搜索结果为空时清空 `activeKey`。
- **超长列表边界**：普通 `listItem` 列表受单视图 `512` 节点上限约束；未来千级以上列表通过增量新增数据驱动的 **`virtualList`** 原语（对接 NSH 原生 `list` 虚拟化）扩展，不破坏 V1 协议。

#### 样式与定位系统（`NodeStyle`、`CardColor`、`CardRect`）
| 类别 | 支持字段 | 安全限幅 / 规则 |
| :--- | :--- | :--- |
| **排版** | `fontSize`、`fontWeight`、`mono`、`align`、`wrap`、`maxLines`、`color` | `fontSize: 10..=48`、`fontWeight: normal\|medium\|semibold\|bold`、`maxLines: 1..=200` |
| **盒模型** | `bg`、`borderColor`、`borderWidth`、`radius`、`padding` | `borderWidth: 0..=2`、`radius: 0..=24`、`padding`: 单值 / `[v, h]` / `[t, r, b, l]`（每项 `0..=48`） |
| **尺寸与弹性** | `width`、`height`、`minWidth`、`maxWidth`、`minHeight`、`maxHeight`、`flex`、`opacity` | 尺寸 `0..=1200`、`flex: 0..=12`、`opacity: 0..=1` |
| **颜色 (`CardColor`)** | 语义令牌 / 自适应双色对象 / Hex | 令牌：`default`/`foreground`/`muted`/`primary`/`accent`/`success`/`ok`/`warning`/`warn`/`danger`/`error`/`surface`；双色：`{ light, dark }`；Hex：`#RGB`/`#RRGGBB`/`#RRGGBBAA` |
| **绝对叠加 (`CardRect`)** | `canvas` 子节点 `rect: { x?, y?, w?, h?, right?, bottom? }` | 位置 `-200..=1200`、宽高 `0..=1200`（用于角标、悬浮按钮叠加） |

- **样式覆盖优先级**（由低到高）：宿主主题默认值 → 节点类型默认值 → 节点快捷属性（`tone`、`weight`、`size` 等）→ 命名样式或内联 `style` → 运行时显式更新后的样式 → 宿主安全限制与交互约束。
- **命名复用与更新语义**：文档根级 `styles: Record<string, NodeStyle>`，子节点传 `style: "样式名"` 或内联对象；`patchUI(id, { style: { ... } })` 采用**整体替换语义**（非浅合并），`{ style: null }` 清除覆盖并回退到快捷属性与默认值。

---

## 5. 核心运行时契约（解决全部 P0）

### 5.1 协议定义与三态字段（修复 `serde` 命名与结构变更冲突）

内部所有结构变更拆分为独立 `UiOp` 变体，避免同一对象里同时出现 `remove` / `appendChildren` / `children` / `replace` 的优先级歧义；JS 侧仍可传简写对象，由 JS Adapter 归一化：

```rust
/// 三态补丁字段：区分“不修改 / 显式清除为 null / 显式设置值”。
/// 注意：必须提供自定义 `Serialize` / `Deserialize`，不可直接派生默认 enum Serde 表达。
#[derive(Debug, Clone, Default, PartialEq)]
pub enum PatchField<T> {
    #[default]
    Absent,
    Clear,
    Set(T),
}

// 字段使用示例：
// #[serde(default, skip_serializing_if = "PatchField::is_absent")]
// pub value: PatchField<PatchValue>,
//
// 固定 JSON 协议契约：
// - {}               -> PatchField::Absent（省略字段，不修改）
// - {"value": null}  -> PatchField::Clear（显式清除/恢复默认）
// - {"value": 0.5}   -> PatchField::Set(0.5)（显式设置）

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UiUpdate {
    Replace(Box<ResultCardDoc>),
    Batch {
        ops: Vec<UiOp>,
        #[serde(default)]
        mode: BatchMode, // Atomic (默认) | BestEffort
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BatchMode {
    #[default]
    Atomic,
    BestEffort,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UiOp {
    PatchNode { id: String, patch: Box<NodePropsPatch> },
    AppendChildren { id: String, children: Vec<CardNode> },
    PrependChildren { id: String, children: Vec<CardNode> },
    InsertChildren { id: String, index: usize, children: Vec<CardNode> },
    RemoveNode { id: String },
    ReplaceNode { id: String, node: Box<CardNode> },
    ReplaceChildren { id: String, children: Vec<CardNode> },
    SetState { value: Value, #[serde(default = "default_true")] merge: bool },
    SetMeta {
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        title: PatchField<String>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        source: PatchField<String>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        copy_text: PatchField<String>,
    },
    Toast {
        message: String,
        tone: Option<String>,       // info | success | warning | error | loading
        duration_ms: Option<u32>,   // 800..=10_000，默认 1800
    },
    Focus { id: String },
    ScrollTo { id: String, to: String }, // "top" | "bottom"
    PushView(Box<ResultCardDoc>),
    PopView,
    Close,
}
```

- **`rename_all_fields = "camelCase"`**：确保 `copy_text` ↔ `copyText`、`duration_ms` ↔ `durationMs` 双向一致，并配齐协议 golden tests。
- **生命周期命令事务限制**：`PushView`、`PopView`、`Close` 默认作为独立生命周期命令；若允许放入 `Batch`，**最多包含 1 条且必须位于末尾**，前面的数据 op 仍只作用于原视图，生命周期切换在数据事务成功提交后执行。
- **`progress` 字段统一**：创建与更新均使用 `value`（`0.0..=1.0` 为确定进度，`null` 清除为不定态滚动条），不单独发明 `progress` patch 字段。
- **JS API 返回值语义**：明确区分 `accepted`（协议有效、已入队）≠ `committed`（状态已提交）≠ `rendered`（原生 UI 已刷新）。同步 JS 调用返回 `boolean` 只表达 **`accepted`**。

### 5.2 原子事务语义（P0-1）
`patchUI(ops[])` 默认执行 **`BatchMode::Atomic`**：
1. 解析并完成所有 `UiOp` 归一化；
2. 在只读视图/增量变更集上按顺序**预校验全部操作**（目标 `id` 存在性、节点类型兼容性、唯一 ID、嵌套深度、节点数/文本/state 配额、未知 `UiOp` 拒绝）；
3. 全部通过 → **一次性提交**；任一步失败 → **整体拒绝**并返回错误日志，绝不留下“消息没追加进去但输入框已清空、state 已推进”的半完成状态；
4. **副作用延后**：`Toast`、`Focus`、`ScrollTo`、`Close` 仅在事务成功提交后执行。

| 场景 | 默认策略 |
| :--- | :--- |
| 单节点 `patchUI(id, patch)` 目标不存在 | 忽略并告警（兼容 V1） |
| `Batch` 中任一目标不存在 | 拒绝整个 `Batch` |
| `Batch` 超过 `128` 条 `ops` | 拒绝整个 `Batch`（**不截断**） |
| 新节点/文本/`state` 超出配额 | 拒绝整个 `Batch` |
| 显式 `{ mode: "bestEffort" }` | 跳过单条失败 op，提交其余合法 op |
| 已失效的异步更新信封 | 整体丢弃 |

### 5.3 异步归属与更新信封 `UiEnvelope`（P0-2）
核心规则：**更新必须绑定到产生它的视图实例，而不是消息到达时恰好处于栈顶的视图。**

```rust
pub struct UiEnvelope {
    pub window_id: WindowId,
    pub view_id: ViewId,
    pub generation: u64,
    pub execution_id: ExecutionId,
    pub sequence: u64,
    pub update: UiUpdate,
}
```

| 动作 | 对标识与在途请求的影响 |
| :--- | :--- |
| `Replace`（`showUI`） | `generation += 1`，取消该 `view_id` 上旧 `execution_id` 的所有回调，丢弃旧 `generation` 迟到更新 |
| `PushView`（`pushUI`） | 分配新 `ViewId` 入栈；父视图保持原 `ViewId` 不变（后续异步隔离互不串台） |
| `PopView`（`popUI`） | 销毁栈顶 `ViewId` 并取消其所有在途执行 |
| `Close` | 销毁 `WindowId` 及下属全部视图，后续迟到消息全部丢弃 |
| 同次执行多次输出 | 按 `sequence` 严格保序消费 |
| 新交互触发 | 取消同一 `view_id` 上冲突的旧 `execution_id` |

#### 代际切换协议（Generation Handoff）
`generation` 不仅是用于过滤过期消息的数字，更是一次文档所有权切换。核心规则：**`Replace` 创建新文档代际时，发起该次 `Replace` 的执行实例必须获得新代际的后续更新权限；其他旧执行实例失效；`Replace` 预校验失败时不推进已提交 `generation`。**

| 操作序列 | 预期结果 |
| :--- | :--- |
| `showUI → patchUI`（同次执行） | `patchUI` 生效 |
| `showUI → patchUI → patchUI`（同次执行） | 全部按 `sequence` 顺序生效 |
| `showUI(A) → showUI(B) → patchUI`（同次执行） | `patchUI` 作用于 `B` |
| 旧执行异步 `patch` → 新执行 `showUI` → 旧结果返回 | 旧结果丢弃 |
| `Replace` 预校验失败 | 不推进已提交 `generation` |
| 已关闭窗口的同次执行继续发送 | 全部丢弃 |

（具体实现可采用预分配目标 `generation` 或由 Runtime 在消费时维护执行实例与当前代际的绑定。）

#### `ExecutionRegistry` 默认冲突策略（第一版）
暂不公开复杂的并发配置 API，默认保持简单保守：

| 情况 | 策略 |
| :--- | :--- |
| 原生交互（复制/折叠/过滤/切换 Tab） | 不取消 JS 执行 |
| 同一回调来源重复触发 | 默认 `latest-wins` |
| 同一次执行内 `fetchAll` | 允许并行 |
| `Replace` | 取消旧文档执行 |
| `PopView` | 取消被销毁视图的执行 |
| `Close` | 取消窗口全部执行 |

### 5.4 单一权威路径，消除双重提交（P0-3）
- **在线模式（存在实时通道）**：所有 `showUI` / `patchUI` / `setUIState` / `toast` / `pushUI` / `popUI` 仅通过 `UiEnvelope` 通道下发；脚本退出只发送 `Done` 或 `Error`，**不再重复提交 `Effect::ShowCard` 文档快照**。
- **离线/单测模式（无实时通道）**：使用内存 `UiUpdate` 收集器，复用同一套纯 Rust 事务引擎应用。

### 5.5 重复 ID 策略（P0-5）
| 场景 | 策略 |
| :--- | :--- |
| 匿名节点（无 `id`） | 自动分配唯一内部 `NodeKey` |
| 同一视图新增/替换时 `id` 重复 | **拒绝该操作**（不再使用后注册覆盖） |
| 同一 `Batch` 先 `RemoveNode(id)` 再新建同 `id` | 允许，并分配**全新 `NodeKey`**（不继承旧状态） |
| 不同视图 / 不同窗口使用相同 `id` | 允许 |
| `tab.id` 与普通节点 `id` | 共享同一视图 ID 唯一命名空间，防止 `patchUI` 歧义 |
| 历史 V1 静态文档若含重复 `id` | 首次加载时 `warn` 并保留首次命中项语义（不静默改为后者覆盖） |

### 5.6 Render Identity & Reconciliation（P0-4）
数据层 `NodeKey` 稳定 **≠** 原生控件实例稳定。渲染层约定如下：
- **容器子节点**：统一使用 `nsh-core-0.11.0` 的 keyed `each(children_keys, |k| *k, render_child)`，禁止在容器更新时用 `dynamic(|| build_all_children())` 整块重建。
- **新增 / 前插 / 删除**：`AppendChildren` 仅挂载新增 `NodeKey`；`PrependChildren` 复用已有 `NodeKey` 对应的原生 View；`RemoveNode` 仅卸载目标子树。
- **属性更新**：节点属性经由单节点绑定更新，不重建子节点列表。
- **隐藏 vs 卸载**：
  - `hidden: true`（`Collapse`）映射 NSH `.hidden()`（`Display::None`，不渲染且不占布局/`gap`）；
  - `hidden: "keepSpace"`（`KeepSpace`）映射 NSH `.invisible()`（保留布局占位防抖动，自动屏蔽点击/悬停/Tab 聚焦/复制）；
  - 以上两种隐藏均**保留** `NodeStore` 与 `FormState`/`InteractionState` 中的状态；`RemoveNode` 则彻底销毁并回收子树。
- **滚动 / 焦点 / IME**：原生控件不重建以保护光标、选区与中文 IME 组合态；焦点与滚动命令通过 `ElementRef::{focus, scroll_to, scroll_to_end}` 投递。
- **前置验证门禁**：在全面重写渲染器前，必须先通过 **M0 真实 NSH 窗口原型** 实测以上行为（详见 §8）。

---

## 6. 状态所有权、背压合并与资源预算

### 6.1 性能表述修正
不再承诺“整体 $O(1)$ 刷新”。准确目标为：**平均 $O(1)$ 节点寻址、属性更新不遍历无关子树、结构变更仅影响目标容器及相关布局范围，不重建无关原生控件。**

| 操作 | 预期复杂度 |
| :--- | :--- |
| 按业务 `id` 定位节点 | 平均 $O(1)$ |
| 简单属性更新（不含渲染） | 接近 $O(1)$ |
| `appendText` / Markdown 重解析 | $O(\text{新增长度})$ / $O(\text{总文本长度})$ |
| `AppendChildren` | $O(\text{新增节点数})$ |
| `PrependChildren` / `InsertChildren` | $O(\text{后续兄弟数})$ |
| `RemoveNode` | $O(\text{子树规模} + \text{兄弟移动})$ |
| `filterBy` 本地过滤 | $O(\text{待匹配文本总量})$ |

> 高频状态细粒度拆分（如 `HashMap<String, Signal<Value>>`）不在 M1 过度设计，待基准实测出现瓶颈时按需下沉。

### 6.2 状态所有权与生命周期矩阵

| 状态 | 唯一所有者 | 生命周期 |
| :--- | :--- | :--- |
| 节点声明属性 | `NodeStore` | 节点 |
| 表单实时值 | `FormState` | 视图 |
| 折叠态 / 当前 Tab | `InteractionState` | 节点 |
| 键盘高亮项 | `InteractionState` | 容器 |
| 滚动位置 | Native View / 恢复快照 | 节点 |
| 光标 / 选区 / IME 组合态 | Native View | 控件 |
| 业务 `state` | `ViewState` | 视图 |
| 标题 / 源文本 / `copyText` | `ViewMeta` | 视图 |
| 窗口位置 / 尺寸 | `WindowState` | 窗口 |
| 导航栈 | `UiSession` | 窗口 |
| 异步执行与取消 | `ExecutionRegistry` | 执行实例 |

**交互状态转移规则**：
- 普通属性更新（样式、文案、`disabled`、`hidden: true | "keepSpace"`）：**保留**用户交互状态；
- **统一子树生命周期操作（`attach_subtree` / `detach_subtree`）**：所有引入子树的路径（`AppendChildren`、`PrependChildren`、`InsertChildren`、`ReplaceNode`、`ReplaceChildren`、`Replace`、`PushView`）统一执行 `attach_subtree`（分配 `NodeKey` → 注册 ID 索引 → 注册父子关系 → 注册默认 `FormState` → 注册默认 `InteractionState` → 更新资源预算）；所有销毁子树的路径（`RemoveNode`、`ReplaceNode`、`ReplaceChildren`、`Replace`、`PopView`、`Close`）统一执行 `detach_subtree` 反向清理，不在各 `UiOp` 分支里分散维护；
- 显式 `value`/`checked`/`collapsed` patch：**覆盖**当前交互状态；
- `RemoveNode`：**销毁**该节点及子树的所有状态；删除后再建同 `id` 不继承旧状态；
- `ReplaceNode`：默认销毁旧节点交互状态（如需保留由显式新值指定）；
- `showUI`（`Replace` 文档）：默认重置当前视图状态；
- `setUIState`：`merge: true`（默认）仅接受**对象 ↔ 对象**浅合并（嵌套对象整体覆盖，数组不拼接，`null` 表示实际 JSON `null`）；**若当前 `state` 未初始化 / 为 `null` 且传入对象并开启 `merge: true`，将当前状态视为空对象 `{}`**（兼容 V1 默认 `state: Value::Null`）；`merge: false` 可替换为任意合法 JSON 值；`ev.state` 始终是事件触发瞬间的**已提交快照**。

### 6.3 `ViewStack` 会话结构
```rust
pub struct UiSession {
    pub window: WindowState,
    pub stack: Vec<ViewInstance>, // 上限 4 层
    pub executions: ExecutionRegistry,
}

pub struct ViewInstance {
    pub id: ViewId,
    pub generation: u64,
    pub store: UiModel,
    pub interaction: InteractionState,
}
```
> 栈深上限仅 4 层，M3 优先验证“保留挂载 + 隐藏并暂停非栈顶交互”，若 NSH 内存/焦点表现不理想再切换为快照恢复策略。

### 6.4 帧调度、渲染合并与背压
移除无界 channel（`unbounded()`）和“满 256 直接丢最旧”策略。初期采用 **“先按序提交模型，再按帧合并渲染”** 的稳妥管线：

```text
接收 UiEnvelope → 检查执行归属与有效性 → 按序验证并提交 UiModel（事务边界） → 累积 Dirty Nodes → 每帧统一刷新 NSH
```

**合并安全不变量**（后续若引入模型操作合并，也必须严格遵守）：
1. 不跨原子事务（`Batch`）边界提取或合并操作（避免失败 Batch 污染后续 `appendText`）；
2. 不跨不同 `ViewId`、`generation` 合并；
3. 不跨节点删除、替换、重新创建（不同 `NodeKey`）合并；
4. 不改变配额校验与失败结果；
5. 不改变可观察的事件顺序；
6. 仅在语义严格等价时合并（`Replace`/`PushView`/`PopView`/`Close` 为严格顺序屏障，`Toast`/`Confirm` 不随意合并）。

**队列满时的背压策略**：
- 工作线程生产更新时允许**可取消的等待**（窗口关闭或执行取消时立即唤醒）；
- **UI 线程绝不阻塞等待自身消费**；
- 超过单包 JSON 上限的更新直接拒绝；
- 严格区分：**队列压力不允许静默丢字，但业务配额超限允许显式拒绝**。

### 6.5 总量资源预算（防组合放大）

| 配额项 | 建议初始值 |
| :--- | :--- |
| 单视图活动节点数 | `512`（注：含复杂结构的聊天气泡约 ~60 条，**不等同虚拟列表**；架构不阻碍后续加虚拟化） |
| 单视图嵌套深度 | `8` 层 |
| 单节点文本长度上限 | `32,000` 字符（延续基线 `card.rs:15` `MAX_TEXT_CHARS`；AI 超长回答溢出策略于 M2 确定：截断提示 / 拒绝追加 / 拆分节点） |
| 单视图全部文本 UTF-8 总量 | `2 MiB` |
| 单视图 `state` 体积 | `256 KiB` |
| 单次更新 JSON 原始大小（解析前校验） | `512 KiB` |
| 单次 `Batch` 操作数 | `128` 条（超限整体拒绝） |
| 单窗 `ViewStack` 深度 | `4` 层 |
| 同时独立窗口数 / 保留上下文数 | `8` / `16` |
| 单窗待处理更新队列 | 按**条数与字节数**双重限制 |
| 单窗图片解码内存 / 全局 UI 资源 | 独立预算（M2 基准后固化） |

---

## 7. 零 JS 交互引擎、键盘优先级与 JS 示例

### 7.1 事件与快捷键优先级（防中文 IME 误触）
从高到低依次拦截：
1. **IME 组合输入**（组词期间 `Enter` / 方向键绝不触发提交或列表操作）；
2. **Modal / `Confirm` 确认弹框**；
3. **系统与宿主保留快捷键**（`Escape`、`mod+c/v/x/a/z` 在聚焦输入框内）；
4. **当前聚焦的原生控件**；
5. **局部列表键盘导航**（`keyboardNav: true`）；
6. **文档级 `shortcuts`**（`mod` 映射 macOS `Cmd` / Win & Linux `Ctrl`）；
7. **默认返回 / 关窗行为**（有栈先 `PopView`，栈底再关窗）。

### 7.2 零 JS 扩展特性
- `ActionSpec` 新增：`toast`、`confirm: { title, message, confirmLabel?, cancelLabel?, destructive? }`、`pop`、`focus`、`scrollTo`。
- 模板插值：保留 `{{values.<id>}}`，新增只读安全路径 `{{state.<dot.path>}}`（支持对象键与非负整数下标，最大深度 4，不支持任何表达式）。
- 列表过滤：`filterBy: "<input_id>"`（大小写不敏感子串 + 空格分词 AND 匹配，匹配 `searchText || title + " " + subtitle`）。
- 窗体缩放：`window.resizable?: boolean`（仅对可移动面板/独立窗口生效，开启时隐含 `movable: true`，`rememberPosition` 同步记忆宽高）。

### 7.3 动态 UI 能力全景与公开 JS API 契约

扩展作者只需使用单文件 JS 与简单调用，JS Adapter 自动将快捷糖归一化为 §5.1 中的无冲突原子 `UiOp`（同步返回值仅代表 **`accepted`**）：

| JS API | 典型用法 | 归一化后的内部 `UiOp` |
| :--- | :--- | :--- |
| `mioclip.showUI(doc)` | 展示或整窗替换当前视图（重置交互态并推进 `generation`） | `UiUpdate::Replace(doc)` |
| `mioclip.patchUI(id, patch)` | 单节点更新属性、文本、进度 `value`、`hidden`（三态）、`style`（含 `null` 清除）、下拉 `options` | `UiOp::PatchNode` |
| `mioclip.patchUI(id, { appendChildren })` | 末尾动态追加控件/列表项/消息（自动注册新表单默认值） | `UiOp::AppendChildren` |
| `mioclip.patchUI(id, { prependChildren })` | 头部前插控件/消息（已有节点复用原生实例） | `UiOp::PrependChildren` |
| `mioclip.patchUI(id, { insertAt: { index, children } })` | 指定索引插入节点 | `UiOp::InsertChildren` |
| `mioclip.patchUI(id, { remove: true })` | 彻底删除节点及其子树并 GC 状态/索引 | `UiOp::RemoveNode` |
| `mioclip.patchUI(id, { replace: node })` | 整体替换指定节点 | `UiOp::ReplaceNode` |
| `mioclip.patchUI(id, { children })` | 整体替换容器子节点（或 `tab.id` 子节点） | `UiOp::ReplaceChildren` |
| `mioclip.patchUI(ops[], opts?)` | 批量原子事务（默认 `mode: "atomic"`，可选 `"bestEffort"`） | `UiUpdate::Batch { ops, mode }` |
| `mioclip.setUIState(value, opts?)` | 更新当前视图根 `state`（默认 `{ merge: true }` 浅合并；`null` 视为空对象） | `UiOp::SetState` |
| `mioclip.toast(msg, tone?, durationMs?)` | 触发宿主原生轻提示 | `UiOp::Toast` |
| `mioclip.pushUI(doc)` / `mioclip.popUI()` | 导航栈压入/弹出子页面（上限 4 层，自动显示返回栏） | `UiOp::PushView` / `UiOp::PopView` |
| `mioclip.ui.progress(opts?)` | 构造确定/不定态进度条（`value: 0..1` 或省略） | `CardNode::Progress` |

#### V1 混合属性与结构 Patch 归一化规则（兼容性必守）
现有 V1 扩展（如多引擎翻译测试 `javascript.rs:4070`）会在同一次 `patchUI` 中同时修改属性与子节点，例如 `{ status: "ok", collapsed: false, children: [...] }`。JS Adapter 必须将其**原子展开为多条内部 `UiOp`**（如 `[PatchNode, ReplaceChildren]`）作为不可分割的更新单元提交，同时保留单节点兼容入口原有的“目标 `id` 缺失时告警忽略”语义：

| JS Patch 字段组合 | 归一化策略 |
| :--- | :--- |
| 普通属性 + `children` | 允许，原子展开为 `[PatchNode, ReplaceChildren]` |
| 普通属性 + `appendChildren` | 允许，原子展开为 `[PatchNode, AppendChildren]` |
| 普通属性 + `prependChildren` | 允许，原子展开为 `[PatchNode, PrependChildren]` |
| 普通属性 + `insertAt` | 允许，原子展开为 `[PatchNode, InsertChildren]` |
| `children` + `appendChildren` | **拒绝**（结构操作冲突） |
| `remove` + 任意其他修改 | **拒绝** |
| `replace` + 普通属性 | V1 单节点兼容入口保留原有 `replace` 优先语义 |
| 多个互斥结构操作同时出现 | **拒绝** |

**进阶动态边界与未来无破坏性演进位**：
- **条件显隐联动**：故意不在 JSON 中引入表达式语言（如 `visibleWhen`）；勾选开关联动其他控件时，通过 `toggle.on.change` 无状态重入 QuickJS 下发 `patchUI(id, { hidden: true | "keepSpace" | false })`。
- **节点移动/重排**：当前支持通过 `RemoveNode + InsertChildren` 重建并调整顺序，但**不保证保留交互状态**；未来通过 `UiOp::MoveNode` 支持同父容器内稳定身份的节点移动（跨父容器迁移原生控件实例另作评估）。
- **超长列表与时间展示**：未来可按需增量新增数据驱动的 `virtualList` 原语（对接 NSH `list`）以及**纯原生时间型展示组件**（如 `countdown` / `relativeTime`，随视图可见性自动暂停与回收），**绝不提供任意周期性 JS 回调**。

### 7.4 实战伪代码示例

#### 示例 A：AI 流式对话（**伪代码示意**，复用现有 `mioclip.fetch(..., { onChunk })`）
```javascript
// 伪代码：演示 API 组合方式，省略样式表、错误处理与导出壳
const ui = mioclip.ui;

function openChat() {
  mioclip.showUI({
    title: "AI 助手",
    window: { movable: true, resizable: true, rememberPosition: "ai_chat" },
    state: { turn: 0 },
    shortcuts: { "mod+enter": "send" },
    actions: { send: { action: "send" } },
    blocks: [ui.scroll([], { id: "chat", autoScrollBottom: true, style: { flex: 1 } })],
    footer: ui.row([
      ui.input("prompt", "", { multiline: true, rows: 2, placeholder: "Ctrl/Cmd+Enter 发送…" }),
      ui.button({ label: "发送", variant: "primary", on: { press: "send" } })
    ], { gap: "xs", align: "end" })
  });
}

function handleSend(ev, opts) {
  const prompt = String(ev.values.prompt || "").trim();
  if (!prompt) return;
  const turn = (ev.state.turn || 0) + 1;
  const msgId = "ai_" + turn;

  // 默认原子 Batch：要么全部成功，要么输入框与 state 都不变
  mioclip.patchUI([
    { op: "appendChildren", id: "chat", children: [ui.text(prompt), ui.markdown("", { id: msgId })] },
    { op: "patchNode", id: "prompt", patch: { value: "" } },
    { op: "setState", value: { turn }, merge: true }
  ]);

  // 复用现有已实现的流式 fetch(..., { onChunk })
  mioclip.fetch(opts.endpoint, {
    method: "POST",
    body: JSON.stringify({ prompt }),
    onChunk: (chunk) => {
      mioclip.patchUI(msgId, { appendText: chunk });
    }
  });
}
```

#### 示例 B：动态表单增减行 + 固定宽占位隐藏（`hidden: "keepSpace"`）+ 确认删除
```javascript
// 伪代码：演示动态表单增删、默认值自动注册、占位隐藏与原生确认框
const ui = mioclip.ui;

function openHeadersEditor() {
  mioclip.showUI({
    title: "请求头编辑",
    state: { nextRow: 1 },
    header: ui.row([
      ui.text("已修改", {
        id: "dirty_hint",
        tone: "warning",
        hidden: "keepSpace",
        style: { width: 64 } // 显式固定宽度，避免文字变化导致旁边按钮跳动
      }),
      ui.spacer(),
      ui.button({ label: "新增一行", variant: "secondary", action: "addRow" })
    ], { gap: "xs" }),
    blocks: [
      ui.scroll([], { id: "rows", maxHeight: 360 })
    ]
  });
}

function onAddRow(ev) {
  const n = ev.state.nextRow || 1;
  mioclip.patchUI([
    {
      op: "appendChildren",
      id: "rows",
      children: [
        ui.row([
          ui.input("k_" + n, "", { placeholder: "Header 名" }),
          ui.input("v_" + n, "", { placeholder: "值" }),
          ui.button({
            icon: "trash",
            on: {
              press: {
                confirm: { title: "删除行", message: "确认移除该请求头？", destructive: true },
                action: "delRow",
                payload: "row_" + n
              }
            }
          })
        ], { id: "row_" + n, gap: "xs" })
      ]
    },
    { op: "patchNode", id: "dirty_hint", patch: { hidden: false } },
    { op: "setState", value: { nextRow: n + 1 }, merge: true }
  ]);
}

function onDelRow(ev) {
  mioclip.patchUI([
    { op: "removeNode", id: ev.payload },
    { op: "toast", message: "已删除", tone: "success" }
  ]);
}
```

#### 示例 C：生词本搜索列表（`listItem` + `filterBy` + `keyboardNav` + `pushUI`/`popUI` 详情栈）
```javascript
// 伪代码：演示第一版仅作用于直接子级 listItem 的零 JS 筛选与详情导航栈
const ui = mioclip.ui;

function openVocabList(words) {
  mioclip.showUI({
    title: "生词本",
    header: ui.input("search", "", { placeholder: "筛选生词（零 JS）…", autoFocus: true }),
    blocks: [
      ui.scroll(
        words.map((w) =>
          ui.listItem({
            id: "word_" + w.id,
            title: w.word,
            subtitle: w.meaning,
            searchText: w.word + " " + w.meaning,
            on: {
              press: { action: "openDetail", payload: w.id }
            }
          })
        ),
        { id: "vocab_scroll", filterBy: "search", keyboardNav: true, maxHeight: 360 }
      )
    ]
  });
}

function onOpenDetail(word) {
  // 压入详情页，宿主自动显示返回按钮且 Esc 优先退栈
  mioclip.pushUI({
    title: word.word,
    blocks: [ui.markdown(word.detail)]
  });
}
```

---

## 8. 务实 4 里程碑路线图（M0–M3）与验收不变量

为避免过细拆分产生过多临时适配层，收敛为 4 个独立可验收里程碑：

| 里程碑 | 交付范围 | 核心验收门禁 |
| :--- | :--- | :--- |
| **M0 · 原型与基线** | 1. 独立真实 NSH 原型验证 keyed `each()`（`R01–R10` + 节点挂载计数）<br>2. 协议 Golden Tests（`G01–G14`）<br>3. 建立可对照性能基线（耗时、挂载数、长跑资源变化） | 真实窗口实测通过：追加/前插/删除不丢焦点与光标、中文 IME 组词不中断、滚到中间不被拉回底部，且 `PatchField` 三态与 `UiOp` camelCase 序列化全部锁定 |
| **M1 · 核心底座** | 1. 拆分 `card.rs` → `mioclip-exec/src/ui/*` 并抽出 `NodeCommon`<br>2. 拆分 `card_view.rs` → `ui/card_view/*`<br>3. `UiEnvelope`（含代际切换）+ 统一更新通道（消除双重提交）<br>4. 纯 Rust `UiModel` + keyed `each()` 渲染 | 全工作区 `fmt`/`clippy -D warnings` 零警告；现有 8 个 UI 测试全过；无过期请求污染与重复提交 |
| **M2 · 原子事务与预算** | 1. `Atomic` `Batch` + 显式 `bestEffort`<br>2. 独立结构 `UiOp`（CRUD + 子树 GC + 严格重复 ID 拒绝）<br>3. `SetState`/`SetMeta` + `PatchField` 三态 + 生命周期命令限末位<br>4. 按帧渲染合并 + 可取消背压 + 总量资源预算（含单节点 32,000 字符策略） | Batch 失败不留半状态；删除/替换回收资源；连续 `appendText` 不丢字、不重复、保序 |
| **M3 · 桌面交互与规模** | 1. `progress` / `toast` / `confirm` / `Focus` / `ScrollTo` / `autoScrollBottom`<br>2. `shortcuts`（含 IME 7 级优先级）<br>3. `ViewStack`（`pushUI`/`popUI`）<br>4. `window.resizable`（记忆尺寸）+ `filterBy` + `keyboardNav` | 200 条 `listItem` 本地过滤 + 上下键流畅（0 次 JS 回调）；IME 组词不误触发；`Esc` 优先退栈 |

### 8.1 M0 细化清单与边界
> **执行环境要求**：由于声明式 UI 基线在 `feat/result-cards @ cb3d232`，正式启动 M0 时应从该基线切独立实验分支起步，**不重写正式 `card.rs` / `card_view.rs`、不删除 `pending_card_patches` / `CardStreamEvent`、不实现完整 `UiRuntime`/`ViewStack`/CRUD**。

- **M0-A 原生渲染身份验证（`R01–R10`，附节点挂载/卸载计数）**：
  - 自动化验证：`R01` 末尾追加不重挂、`R02` 头部插入保身份、`R03` 删除前方兄弟（及隐藏兄弟）输入框保焦点、`R04` 更新 Markdown 不重建 Scroll、`R05` 选区保留（及隐藏再显示后保留已提交表单值）、`R07` 滚到中间追加不强拉回底、`R08` 删除重建同业务 ID 分配新 `NodeKey`、`R09` 持续增删清理绑定、`R10` `ElementRef` 焦点与滚动指令生效，以及同一已挂载控件连续动态切换 **`Visible → KeepSpace → Collapse → Visible`** 并正确恢复原布局属性；
  - 手动真实窗口验证：**`R06` 中文输入法组词过程持续追加不打断输入**（无头测试无法驱动系统真实 IME）。
- **M0-B 协议 Golden Tests（`G01–G14`）**：
  - 直接锚定 V1 `card.rs`：`G01–G04`（完整文档、17 变体、默认值/省略字段、未知节点降级）、`G13–G14`（现有多引擎翻译文档及 **`status + children` 混合 Patch**、事件 Payload 及**隐藏表单字段出现在事件快照中的固定预期语义**）；
  - 独立最小协议实验模块（不改正式 `card.rs`）：`G05–G12`（`NodeCommon` flatten、**`hidden: false / true / "collapse" / "keepSpace"` 解析与规范化**、`copyText`/`durationMs` camelCase、`PatchField` 省略/显式 `null`/显式值、`BatchMode` 默认 `Atomic`、`bestEffort` 往返、未知 `UiOp` 拒绝）。
- **M0-C 性能基线记录**：初始窗口显示耗时、100 节点创建耗时、单节点属性更新耗时、Markdown 连续追加耗时、挂载/新增/删除节点数及长跑资源变化。

### 8.2 必测架构不变量清单
- **状态一致性**：手改输入后显式 patch 回初始值生效；`hidden` 恢复后保留输入；删除重建同 `id` 不继承旧状态；`Batch` 失败零副作用；删除容器彻底清理索引与监听。
- **异步与生命周期**：旧搜索晚到不覆盖新结果；关窗/退栈/`showUI` 替换后迟到更新丢弃；无实时与快照双提交；流式 `appendText` 顺序与完整性正确。
- **渲染与性能初步目标（待 M0/M2 实测校准）**：本地简单 UI 首次弹出 P95 ≤ `50ms`；200 条本地列表过滤 P95 ≤ `16ms`；流式更新每帧最多提交一次合并结果；无脚本交互 0 次 QuickJS 启动；反复大量增删后内存无持续增长。

---

## 9. 首轮评审结论汇总（已合入）

| 原开放问题 | 最终结论 |
| :--- | :--- |
| `MAX_NODES` 256 还是 512 | **`512`**，并配套 §6.5 总量资源预算 |
| `Batch` 内 `id` 不存在 | **默认整体拒绝（`Atomic`）**；显式 `{ mode: "bestEffort" }` 才跳过失败项 |
| 是否允许跨页面 Patch | 公开 API 仅作用于当前视图，**内部强制绑定 `ViewId`** |
| `filterBy` 匹配算法 | 大小写不敏感子串 + 空格分词 AND |
| `{{state.*}}` 下标访问 | 支持对象键与非负整数下标（最多 4 层，无表达式） |
| `window.resizable` 作用域 | 仅可移动面板或独立窗口生效 |
