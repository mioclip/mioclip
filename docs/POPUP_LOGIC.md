# MioClip 选区捕获与核心弹出机制深度设计文档 (POPUP_LOGIC.md)

本文档系统阐述 **MioClip** 的完整底层非界面核心引擎：从 Windows 底层鼠标钩子事件分发、防抖动与手势状态机、四阶抓词流水线、智能可编辑性判定、全自动浏览器 URL 提取与歧义消解、动作匹配与文本收窄，到几何避让与多屏翻转算法。

---

## 目录索引

1. [系统整体架构与分层设计](#1-系统整体架构与分层设计)
2. [底层钩子与手势状态机 (Gesture Detector)](#2-底层钩子与手势状态机-gesture-detector)
   - 2.1 物理事件与时间回环安全 (Tick Rollover & Injected Filter)
   - 2.2 防误触与抖动过滤 (Jitter, Drag Tolerance & Titlebar Avoidance)
   - 2.3 四类手势判定状态机 (Drag, Click, Hold, Hotkey)
   - 2.4 历史点击时序保护 (Stale Click Dismissal)
   - 2.5 跨线程事件投递与 Win32 消息循环瞬时唤醒 (`WM_NULL` Wake-up)
   - 2.6 非文本拖拽与特殊系统区域抑制体系 (Non-Text Drag & System Zone Suppression)
3. [四阶文本捕获体系与历史排坑 (Capture Hierarchy)](#3-四阶文本捕获体系与历史排坑-capture-hierarchy)
   - 3.1 Tier 1: UI Automation (UIA) 元素级抓词
   - 3.2 UIA 历史疑难杂症与深度排坑 (TextPattern2, DOM Nesting, SAFEARRAY)
   - 3.3 Tier 2: 延迟抓词机制 (Deferred Selection / Lazy Evaluation)
     - 3.3.1 延迟选词的严格门禁与空选区防误弹
   - 3.4 Tier 3: 剪贴板无损降级与并发争抢保护 (Clipboard Fallback)
4. [智能可编辑性探测与长按精准弹出 (Smart Editability & Hold)](#4-智能可编辑性探测与长按精准弹出-smart-editability--hold)
   - 4.1 为什么必须进行细粒度可编辑性判定？
   - 4.2 四梯队超快短路判定网络 (Short-Circuit Editability Evaluation)
   - 4.3 为什么 IM / 聊天软件（微信、飞书等）严禁整体加入 `EDITABLE_PROCS`？
   - 4.4 元素级四阶判定算法 (`is_element_editable`)
   - 4.5 鼠标落点像素反查与安全祖先爬树 (`is_point_editable`)
   - 4.6 场景判定与动作过滤矩阵
5. [活动浏览器真实 URL 提取引擎 (Browser URL Extraction)](#5-活动浏览器真实-url-提取引擎-browser-url-extraction)
   - 5.1 Chromium 无障碍休眠唤醒
   - 5.2 四阶段地址栏查找流水线 (FastPath 0 ~ Path 3)
   - 5.3 1400+ IANA TLD 与 100+ 代码文件后缀歧义消解
   - 5.4 600ms TTL 窗口级 LRU 缓存架构
6. [动作匹配引擎与文本自动收窄 (Matcher & Text Narrowing)](#6-动作匹配引擎与文本自动收窄-matcher--text-narrowing)
   - 6.1 Requirements 条件评估流
   - 6.2 文本收窄技术 (Narrowing Pipeline)
7. [几何避让与多显示器自适应布局 (Anchor & Layout Engine)](#7-几何避让与多显示器自适应布局-anchor--layout-engine)
   - 7.1 几何避让带计算 (Avoid Band)
   - 7.2 顺向与逆向拖拽停靠决策
   - 7.3 多屏幕负坐标系与边缘翻转算法 (Flip Logic)

---

## 1. 系统整体架构与分层设计

MioClip 采用纯异步、非阻塞、高容错的流水线架构。为了确保在 Windows 各种高负载与复杂窗口环境下实现 **120 FPS 零卡顿**，系统对各层级执行严格的线程隔离：

```mermaid
graph TD
    subgraph HookThread [Win32 钩子独立线程]
        A[WH_MOUSE_LL 鼠标钩子回调] -->|极速快照 <0.1ms| B[无锁 Channel 投递 RawMouseEvent]
    end

    subgraph WorkerThread [后台捕获与决策工作线程 Engine]
        B --> C[GestureDetector 手势状态机]
        C -->|Trigger::Drag / Click / Hold / Hotkey| D[Engine::capture 选区捕获引擎]
        
        subgraph CaptureDecision [选区抓取与可编辑性决策]
            D --> E{手势类型}
            E -->|Hold 长按| F[is_point_editable 鼠标落点像素探针]
            E -->|Drag/Click 划词| G[UIA TextPattern 元素抓词]
            
            F -->|可编辑输入框| H[空文本选区 is_editable=true]
            F -->|只读区域/桌面| I[return None 彻底静默]
            
            G -->|UIA 成功| J[文本 + 屏幕像素包围盒 SelFull]
            G -->|UIA 仅文本| K[文本 + 鼠标坐标 MouseSingle]
            G -->|UIA 失败| L[延迟抓词 / 剪贴板降级]
        end
        
        H --> M[Rules 规则引擎过滤: 全屏游戏/排除应用/网址]
        J --> M
        K --> M
        L --> M
        
        M -->|命中排除规则| N[丢弃拦截]
        M -->|放行| O[Matcher 动作匹配与 Requirements 过滤]
        O -->|计算 requirements/can_cut/can_paste| P{是否有匹配动作?}
        P -->|无匹配| Q[放弃弹出]
        P -->|匹配成功| R[Anchor 几何避让与多屏翻转计算]
    end

    subgraph UIThread [GPUI 界面渲染主线程]
        R -->|投递 Message::Show| S[GPUI 渲染 Action Bar 悬浮窗]
        S -->|用户点击动作按钮| T[后台 ActionRunner 异步执行]
    end
```

---

## 2. 底层钩子与手势状态机 (Gesture Detector)

### 2.1 物理事件与时间回环安全 (Tick Rollover & Injected Filter)
* **钩子超时规避 (`LowLevelHooksTimeout`)**：Windows 系统在低级鼠标钩子（`WH_MOUSE_LL`）处理超时（默认 300ms）时会静默注销该钩子。因此，MioClip 的钩子回调函数**绝不执行任何耗时查询、IPC 或 COM 调用**，仅在微秒内读取 `MSLLHOOKSTRUCT` 快照并通过轻量 Channel 投递给状态机。
* **时钟回环安全性 (`time_ms` Rollover)**：Windows 开机时间计时器每 ~49.7 天发生一次 `u32` 整数溢出回环。状态机内部的所有时间差值计算必须强制使用 `wrapping_sub`，确保在回环前后手势识别依然精准无误。
* **程序合成事件过滤 (`LLMHF_INJECTED`)**：过滤掉由 MioClip 自身或自动化脚本生成的模拟鼠标事件，防止自激死循环。

### 2.2 防误触与抖动过滤 (Jitter, Drag Tolerance & Titlebar Avoidance)
* **最小移动阈值 (`MIN_DRAG_DISTANCE = 8px`)**：用户点按鼠标时的手部生理抖动（$\sqrt{\Delta x^2 + \Delta y^2} < 8\text{px}$）不会被误判为划词。
* **拖拽时间上限（基础 `BASE_DRAG_TIME_MS = 5000ms` + 连续活跃续期 `DRAG_RENEWAL_IDLE_MS = 4000ms`）**：按下左键前 5 秒免检；超过 5 秒后需每 4 秒内持续有鼠标明显移动（`≥ 8px`）或滚轮滚动才能续期，一旦中途停滞超过 4 秒立即失效（防临松手抖动复活）。普通拖拽总封顶 **15 秒**（`MAX_DRAG_TIME_MS = 15000ms`），滚轮拖拽与 `I-Beam` 文本光标拖拽总封顶 **30 秒**（`MAX_EXTENDED_DRAG_TIME_MS = 30000ms`）。
* **滚轮辅助拖选与钩子节流活跃追踪**：按住左键期间滚动滚轮（Windows `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL`、Linux 按钮 `4..=7`、macOS `kCGEventScrollWheel`）不会清空拖拽状态，而是标记 `drag_scrolled = true` 并刷新活跃时间戳（同时取消长按 `Hold`），从而允许起止指针位移 `< 8px` 的长文本滚动选区触发。拖拽期间的鼠标移动续期信号在钩子内按 **`500ms` 节流 + 相对上次采样点位移 `≥ 8px`** 才转发，保持热路径开销趋近于零。
* **窗口移动避让 (`WINDOW_MOVE_TOLERANCE`)**：
  * 在鼠标按下与释放时分别比对目标窗口的 `Rect`；
  * 若窗口自身发生了位移或尺寸变化（例如拖动标题栏移动窗口、拖动右下角调整大小），状态机判定为窗口管理行为，放弃选区生成；
  * **未聚焦窗口直接拖选激活放行**：若按下时 `WH_MOUSE_LL` 捕获到的前台窗口仍是上一个应用、而松手时目标窗口已切为前台，只要窗口矩形未超出 `WINDOW_MOVE_TOLERANCE` 位移，即使松手越过窗口边缘也仍判定为合法拖选（拖标题栏移动/缩放依然严格拦截）。

### 2.3 四类手势判定状态机 (Drag, Click, Hold, Hotkey)
1. **划选选择 (`TriggerKind::Drag`)**：
   * 状态迁移：`LeftDown` $\to$ `Move`（位移 $\ge 8\text{px}$ 或按住期间触发过滚轮）且满足时间上限（基础 5s 免检，超 5s 后每 4s 内持续有移动或滚轮续期；普通封顶 15s，滚轮或 `I-Beam` 封顶 30s，停滞超 4s 锁死不可复活）且窗口未移动 $\to$ `LeftUp`。
2. **多击选择 (`TriggerKind::DoubleClick` / `TripleClick`)**：
   * 状态迁移：两次 `LeftDown`/`LeftUp` 间隔小于系统双击时间（`GetDoubleClickTime()`，通常 500ms），且坐标距离 $\le 3\text{px}$。
3. **长按手势 (`TriggerKind::Hold`)**：
   * 状态迁移：鼠标按下处于 `button_down` 状态，期间最大位移平方 $\le 9\text{px}^2$。
   * 由后台轮询时钟 `detector.tick(tick_count(), hold_ms)` 驱动触发；一旦触发后标记 `hold_fired = true`，松开按键时不再重复触发划词。
4. **Shift-Click 范围扩展 (`TriggerKind::ShiftClick`)**：
   * 维护 2 层释放历史位置：从上一次释放坐标 `prev_up_pos` 到本次点击坐标 `point` 构造跨步选区。

### 2.4 历史点击时序保护 (Stale Click Dismissal)
在 UIA 抓词或系统卡顿时，用户在动作条出现之前产生的排队点击，若直接被当作“关闭动作条”的点击处理，会导致动作条**闪现即逝（秒关）**。
MioClip 记录动作条渲染生效的时间戳 `bar_shown_at`：
$$\text{Event.time\_ms} - \text{bar\_shown\_at} < 0 \implies \text{判定为过期点击，自动忽略关闭请求}$$

### 2.5 跨线程事件投递与 Win32 消息循环瞬时唤醒 (`WM_NULL` Wake-up)
* **250ms 延迟隐形杀手**：当 Action Bar 悬浮窗处于隐藏状态时，GPUI 框架的 UI 主线程会调用 Win32 `GetMessageW` / `MsgWaitForMultipleObjects` 进入深休眠；
* **Rust Async Channel 的局限**：后台抓词线程仅通过 Rust `async_channel` 投递事件只能唤醒 Rust 异步任务 Waker，**无法向 Windows 系统的原生 Win32 消息队列注入信号**。UI 线程会被迫在 `GetMessageW` 中死等，直到 Windows 底层的 ~250ms 定时器周期性触发才被动醒来；
* **瞬时唤醒解决方案**：
  ```rust
  // 在 app::types::post(event) 中
  if bar_hwnd != 0 {
      PostMessageW(Some(bar_hwnd), WM_NULL, WPARAM(0), LPARAM(0));
  } else if main_thread_id != 0 {
      PostThreadMessageW(main_thread_id, WM_NULL, WPARAM(0), LPARAM(0));
  }
  ```
  通过向 UI 线程消息队列投递无副作用的 `WM_NULL` 空消息，**在 0.001ms 内瞬时打断 Win32 消息循环休眠**，彻底抹平了 250ms 的事件分发延迟。

### 2.6 非文本拖拽与特殊系统区域抑制体系 (Non-Text Drag & System Zone Suppression)

用户在日常使用 Windows 时，存在大量**位移显著但完全不属于文本选区**的鼠标拖拽行为（如桌面框选图标、文件移动、拖拽滚动条/进度条等）。若不对这些场景进行精确过滤，会导致浮动动作条频繁误弹。MioClip 构建了三重非文本拖拽抑制防线：

#### 2.6.1 桌面壁纸与任务栏抑制 (`is_desktop_or_taskbar_window` / `is_point_desktop_or_taskbar`)
* **痛点场景**：用户在 Windows 桌面空白处拖拽框选图标（Lasso Selection）、双击空白处、长按桌面，或在任务栏区域点击/拖拽；
* **识别原理**：
  * 检测目标 HWND 本身及其顶层根容器（`GA_ROOT`）的 Win32 类名：`Progman`、`WorkerW`、`Shell_TrayWnd`、`Shell_SecondaryTrayWnd`；
  * 对 Windows 11 桌面内部的多层子窗口（如 `DirectUIHWND`、`DUIViewWndClassName`、`SysListView32`、`MSTaskListWClass`、`TrayNotifyWnd`）均能沿祖先链追溯并精准确认为桌面/任务栏环境；
* **拦截策略**：只要起止落点、前台窗口或触发窗口归属上述区域且光标为非工字光标（`!is_ibeam`），在捕获流水线首个判定点直接返回 `None`，彻底杜绝误弹。

#### 2.6.2 文件管理器抑制 (`is_file_manager_process` / `is_file_manager_window`)
* **痛点场景**：在资源管理器或第三方文件管理工具中框选文件列表、拖拽文件、双击/长按文件列表空白背景等；
* **覆盖工具**：Windows Explorer (`explorer.exe`)、Total Commander (`totalcmd64.exe`)、Directory Opus (`dopus.exe`)、Double Commander (`doublecmd.exe`)、XYplorer (`xyplorer.exe`)、Clover (`clover.exe`)、OneCommander 等；
* **拦截策略**：
  1. 检查当前前台进程、起止落点窗口及触发窗口（`trigger.hwnd`）是否为文件管理器；
  2. 若光标为非工字光标（`!is_ibeam`），代表正在进行文件/目录壳层交互而非文本选区，立即返回 `None` 拦截；
  3. 当且仅当用户处于重命名框或地址栏（光标切换为 `IDC_IBEAM` 且命中实际 `Edit` 控件）时，才允许进入选区/可编辑捕获。

#### 2.6.3 滚动条、进度条、滑块与 UI 控件拖拽抑制 (Scrollbar & Slider Suppression)
* **痛点场景**：用户在微信、飞书、浏览器、PDF 阅读器或视频播放器中拖动右侧滚动条滑块浏览内容，或拖动音频/视频进度条；
* **识别与拦截机制**：
  1. **光标形态初筛**：拖拽控件时的系统光标为标准箭头 `IDC_ARROW`、手型 `IDC_HAND` 或调整尺寸箭头 `IDC_SIZENS` / `IDC_SIZEWE`，绝非工字光标（`IDC_IBEAM`）；
  2. **UIA 控件类型精准排除**：
     ```rust
     let is_drag_on_scrollbar_or_control = matches!(
         attempt.control_type,
         Some(
             ControlType::ScrollBar
                 | ControlType::Slider
                 | ControlType::ProgressBar
                 | ControlType::Thumb
                 | ControlType::Button
                 | ControlType::Header
                 | ControlType::HeaderItem
                 | ControlType::TabItem
                 | ControlType::Separator
         )
     );
     ```
  3. **铁律：拖拽未选中文本严禁弹出**：若 UIA 和剪贴板均未提取到有效文本，且不满足 I-Beam 延迟抓词条件，状态机坚决返回 `None`，彻底终结滚动条/进度条拖动误弹。

---

## 3. 四阶文本捕获体系与历史排坑 (Capture Hierarchy)

MioClip 坚决摈弃无脑合成按键复制的落后做法，构建了多梯队渐进式抓词流水线：

```mermaid
graph TD
    Start[触发抓词请求] --> Tier1{Tier 1: UIA TextPattern}
    Tier1 -->|成功获取文本与包围盒| Success1[返回 SelFull 精确选区]
    Tier1 -->|失败| Tier2{Tier 2: UIA 祖先链爬取}
    Tier2 -->|向上 10 层命中宿主 Document| Success2[返回 SelFull 精确选区]
    Tier2 -->|失败| Tier3{Tier 3: 延迟抓词 Deferred}
    Tier3 -->|窗口支持延迟手势| Success3[以鼠标坐标返回 Deferred 选区]
    Tier3 -->|失败| Tier4{Tier 4: 剪贴板兜底}
    Tier4 -->|允许降级| Success4[合成 Ctrl+C 抓词并无损恢复]
    Tier4 -->|关闭降级| Fail[放弃抓词]
```

### 3.1 Tier 1: UI Automation (UIA) 元素级抓词
直接向目标控件查询 `IUIAutomationTextPattern` 接口：
1. 优先调用 `pattern.GetSelection()` 获取当前选区集合；
2. 解析 SAFEARRAY 结构，提取屏幕绝对像素包围盒（`BoundingRectangles`）；
3. 文本与几何坐标一次性获得，耗时 $< 1\text{ms}$，**对用户剪贴板与当前前台进程零干扰**。

### 3.2 UIA 历史疑难杂症与深度排坑

#### 排坑 1：COM 套间初始化冲突
* Windows 线程若已加入不同模型的 COM 套间（如 STA/MTA），直接调用 `UIAutomation::new()` 会因为 `CoInitializeEx` 返回错误而崩溃。
* **解决方案**：捕获失败时无缝自动重试 `UIAutomation::new_direct()`，复用当前线程已有套间。

#### 排坑 2：Fork / 现代 XAML 应用 `TextPattern2` 丢失 Bug
* 许多现代应用（如 Git 客户端 Fork、WinUI3 应用）中的文本控件仅注册了 `IUIAutomationTextPattern2`（ID `10024`），未注册旧版 `TextPattern`（ID `10014`）。
* 旧版 UIA 库请求 `10014` 会返回空指针并引发降级，导致 1 秒的剪贴板卡顿。
* **解决方案**：显式同时查询 Pattern ID `10024` 与 `10014`，彻底打通所有现代 XAML/WPF 客户端的选区直读。

#### 排坑 3：Chromium / Edge 嵌套容器断层 (`MAX_ANCESTOR_WALK = 10`)
* 在 Chrome/Edge 网页中，带有 `tabindex` 的 `<div>` 容器会抢夺 UIA 键盘焦点，但该容器本身并不挂载 `TextPattern`（挂载在其父级 `Document` 节点上）。
* **解决方案**：若焦点元素无 `TextPattern`，沿 UIA 控件视图树向上爬取最多 10 层父容器，成功命中宿主 `Document`，彻底根治网页抓词丢失问题。

#### 排坑 4：焦点游离与光标落点偏差 (`element_from_point`)
* 在包含多个子控件的界面（如邮件列表、只读卡片），用户划选文字时键盘焦点可能停留在另一个按钮上。
* **解决方案**：若在焦点元素未找到选区，自动以手势释放坐标 `mouse_end` 执行 `element_from_point`，从鼠标正下方的物理控件重新检索。

#### 排坑 5：DocumentRange 边界泄露防护
* 若无法读取选区范围，严禁无脑调用 `DocumentRange.GetText()`。因为当用户在长篇网页（如几十万字的维基百科）仅仅点了一下鼠标时，若调用全文范围，会瞬间拉取数十万字符导致主进程卡死。
* **解决方案**：只有在确认存在活动选区（`IsSelectionActive`）时才允许在局部控件范围退化回退。

#### 排坑 6：多显示器与 SAFEARRAY 解析保护
* 解析 `GetBoundingRectangles()` 返回的 `VT_R8` 数组：
  1. 过滤宽度 $< 1.0\text{px}$ 的折叠光标（Caret）；
  2. 过滤高度 $\ge 100.0\text{px}$ 的异常全屏视口伪包围盒；
  3. 坐标截断时支持负数坐标（适配放置在主屏左侧/上方的副显示器）。

### 3.3 Tier 2: 延迟抓词机制 (Deferred Selection / Lazy Evaluation)
对于部分无法直接通过 UIA 抓取文本但手势明确的窗口：
* **核心哲学**：90% 的用户划词行为只是随手划选阅读，并不一定会点击动作。
* **实现**：立即利用鼠标手势坐标弹出动作条（`deferred: true`），完全不读取文本；只有当用户**主动点击了动作条上的某个按钮**时，才在后台线程执行抓词并校验 Matcher 条件。
* **收益**：彻底消除了无意义的剪贴板争抢与性能损耗。

#### 3.3.1 延迟选词的严格门禁与空选区防误弹
延迟选词虽然带来了极高的性能与流畅度，但若缺少门禁，会将非文本拖拽误判为延迟选区：
1. **工字光标绝对门禁**：只有在 `is_cursor_ibeam(down_cursor) || is_cursor_ibeam(up_cursor)` 成立时，才表明用户在文本段落上完成了划选；
2. **UI 控件拖拽排除**：即使在延迟模式下，若检测到命中 `ScrollBar`、`Slider`、`ProgressBar` 等控件，直接返回 `None`；
3. **空选区禁止生成 Paste 栏**：拖拽手势未捕获到文本时，坚决返回 `None`。空选区唤起 Paste 栏的特权仅保留给双击（`DoubleClick`）与长按（`Hold`）。

### 3.4 Tier 3: 剪贴板无损降级与并发争抢保护 (Clipboard Fallback)
在极少数不支持 UIA 的传统 Win32 程序中：
1. **绝不清空剪贴板**：清空剪贴板会发出全局 `WM_CLIPBOARDUPDATE`，唤醒桌面上所有剪贴板管理工具抢锁。
2. **序列号追踪**：通过 `GetClipboardSequenceNumber()` 监测写入。
3. **极速自旋锁 (`RESPONSE_SPIN = 30ms`)**：在发送 `Ctrl + Insert` / `Ctrl + C` 后以 2ms 细粒度自旋轮询，避免 Windows 线程调度进入深度睡眠而错失锁竞争。
4. **阶段性写入延迟 (`STAGED_WRITE_SETTLE_MS = 135ms`)**：针对 Adobe Acrobat 先写纯文本再覆盖 RTF 的特性进行时序对齐，防止读取撕裂。
5. **无损还原**：执行完毕后自动将用户原有的剪贴板格式（文本、位图、文件列表、自定义 OLE 格式）完整写回。
6. **终端自动复制快路径与冷唤醒首采保底 (`read_auto_copy`)**：对于配置了 `uia: "skip"` + `autoCopyMs` 的自动复制终端适配器（如官方规则 `v1.3.1` 中的 Herdr，`autoCopyMs: 350`），跳过前置跨进程 `resolve_win32_target_probe` 直接进入剪贴板序号轮询（严格校验 `GetClipboardSequenceNumber()` 递增与 `GetClipboardOwner()` 归属 PID 一致），避免探测耗时挤占窗口；若进程长期空闲被 `trim_working_set()` 换出导致唤醒后已超过 `autoCopyMs`，只要仍在 2 秒内且前台窗口未变，仍保底执行 1 次首采读取。

---

## 4. 智能可编辑性探测与长按精准弹出 (Smart Editability & Hold)

### 4.1 为什么必须进行细粒度可编辑性判定？
* **划词场景**：在 Wikipedia、GitHub 只读代码页、PDF 中划词，用户不可能“剪切”正文，也不可能将剪贴板内容“粘贴替换”网页文本；此时若弹出【剪切】和【粘贴】，是严重的视觉污染与误导。
* **长按场景**：长按手势（Hold）的核心价值是“在光标处一键粘贴”。如果在桌面壁纸、网页非输入框的正文空白处长按，由于没有可输入焦点，弹出【粘贴】点下去毫无反应，属于无效误触。
* **微信等 DirectUI 软件的特殊困境**：微信 Windows 版（WeChat 3.x / 4.x）采用腾讯自研 DirectUI 自绘引擎，**完全没有接入 Windows UIA 辅助功能树**。若仅依赖 UIA，微信输入框会被误判为不可编辑，导致长按无法唤起粘贴。

### 4.2 四梯队超快短路判定网络 (Short-Circuit Editability Evaluation)
在长按触发时，MioClip 按照**耗时从微秒级到毫秒级渐进短路求值**，在 0.0001ms ~ 1ms 内精准确定是否可输入：

```
                          ┌──────────────────────────┐
                          │ 鼠标长按 500ms 触发 Hold │
                          └─────────────┬────────────┘
                                        │
        ┌───────────────────────────────┴───────────────────────────────┐
        ▼                                                               ▼
【梯队 1：工字光标探针 is_ibeam】 (0.0001ms)              【梯队 2：纯文本编辑器白名单 is_window_editable】 (0.001ms)
Hook 采样 trigger.down/up_cursor == IDC_IBEAM           Notepad, VS Code, JetBrains, CLion, Typora, Obsidian 等
(彻底解决微信、钉钉、Telegram 等 DirectUI 自绘输入框)       (主工作区天然为可编辑文档)
        │                                                               │
        └───────────────────────────────┬───────────────────────────────┘
                                        │ (均未命中时短路向下)
        ┌───────────────────────────────┴───────────────────────────────┐
        ▼                                                               ▼
【梯队 3：Win32 子窗口穿透 is_point_window_editable】      【梯队 4：UIA 祖先树深度探针 is_point_editable】 (0.5~2ms)
WindowFromPoint -> Edit / RichEdit 样式判定              element_from_point -> 向上爬取 10 层 (QQ NT, Chrome 输入框)
        │                                                               │
        └───────────────────────────────┬───────────────────────────────┘
                                        │
                                ┌───────┴───────┐
                                │ 判定是否可编辑│
                                └───────────────┘
```

#### 为什么“IDC_IBEAM 工字型光标形态检测”是桌面级划词工具的终极基石？
1. **跨自绘框架通用性**：任何软件（无论是微信 DirectUI、Flutter、Qt、自研游戏聊天框还是各类旧版 Win32 控件），为了契合 Windows 交互规范，鼠标悬停在输入框上方时，其窗口过程必然响应 `WM_SETCURSOR` 将系统光标置为 `IDC_IBEAM`（工字型光标）；
2. **天然防误触**：在微信聊天记录文字区、头像或侧边栏长按时，光标为普通箭头（`IDC_ARROW`），`is_ibeam` 返回 `false`，从而保持静默绝不误弹。

### 4.3 为什么 IM / 聊天软件（微信、飞书等）严禁整体加入 `EDITABLE_PROCS`？
* **历史教训**：早期版本曾将 `wechat`、`weixin`、`feishu`、`lark`、`qq` 等应用进程名直接放入 `is_window_editable` 白名单；
* **带来的严重副作用**：
  1. 导致微信和飞书的**整个主窗口**（包括聊天历史记录、会话列表、通讯录侧边栏、滚动条、视频播放器进度条）都被一刀切判定为“可编辑区”；
  2. 用户在聊天记录区划选文字时，浮动条会错误出现【剪切】按钮（实际上无法剪切对方发的消息）；
  3. 用户在拖动消息列表的滚动条或聊天视频进度条时，抓词失败后会因为 `is_editable=true` 误触发空白 Paste 栏弹出。
* **架构解耦准则**：
  * **仅限主工作区天然为纯文本 / 代码编辑器的应用**（如 VS Code, Notepad++, Notepad--, EmEditor, Sublime Text, CLion 等）；
  * 混合型 UI 软件（聊天软件、浏览器、邮件客户端）的输入框，一律通过【梯队 1：工字光标探针】和【梯队 4：UIA 元素探针】实现局部像素级精准判定。

### 4.4 元素级四阶判定算法 (`is_element_editable`)
对任意 UIA 元素进行严格的层级判定：

```rust
pub fn is_element_editable(element: &UIElement) -> bool {
    let Ok(ct) = element.get_control_type() else {
        return false;
    };
    // 1. 纯文本 Text 绝对不可编辑
    if ct == ControlType::Text {
        return false;
    }
    // 2. 标准输入控件
    if ct == ControlType::Edit || ct == ControlType::ComboBox {
        return true;
    }

    // 3. Document (Word, WPS, 富文本) 与 Custom 自定义输入控件：检查 ValuePattern
    // 注意：ListItem、Pane、Group 等壳层容器常挂有 ValuePattern 但并非输入框，一律不予放行
    if matches!(ct, ControlType::Document | ControlType::Custom) {
        if let Ok(val_pattern) = element.get_pattern::<uiautomation::patterns::UIValuePattern>()
            && let Ok(is_ro) = val_pattern.is_readonly()
        {
            return !is_ro;
        }
    }

    false
}
```

> [!NOTE]
> **排坑说明**：早先为了防止浏览器页面全文卡顿曾对 `ControlType::Document` 一刀切返回 `false`，导致 Word、WPS 等以 `Document` 为正文编辑区的软件长按失效。现改为统一仅对 `Document` 和 `Custom` 控件通过 `val_pattern.is_readonly()` 检验，既兼顾了 Office 与富文本输入组件，又彻底杜绝了桌面 `ListItem` / 资源管理器 `Pane` 挂载 `ValuePattern` 造成的误判。

### 4.4 鼠标落点像素反查与安全祖先爬树 (`is_point_editable`)
当长按手势（Hold）触发且前序梯队未命中时：
1. 调用 `element_from_point(mouse_pos)` 获取光标下的元素；
2. 若光标命中输入框内部的文字子节点（`ControlType::Text`），沿父级链向上检索最多 `MAX_ANCESTOR_WALK = 10` 层；
3. **顶层容器中断保护**：遇到 `ControlType::Window` 时立即中止，防止无意义越界。

### 4.5 场景判定与动作过滤矩阵

| 操作场景 | 选区文本 | `can_cut` | `can_paste` | 最终弹出的动作组合 |
| :--- | :--- | :--- | :--- | :--- |
| **只读网页/PDF 划选文字** | 非空文本 | `false` | `false` | ✅ **复制、搜索、翻译、大小写转换等**（剪切/粘贴自动隐藏） |
| **输入框/编辑器划选文字** | 非空文本 | `true` | `true` | ✅ **剪切、复制、粘贴、搜索、翻译等全部可用** |
| **微信/QQ/Word 输入框长按 (Hold)** | 空字符串 | `false` | `true` | ✅ **单个【粘贴】按钮**（一按即贴，顺畅丝滑） |
| **桌面/只读网页空白长按** | 空字符串 | `false` | `false` | 🚫 **完全静默，不弹窗、不打扰** |

---

## 5. 活动浏览器真实 URL 提取引擎 (Browser URL Extraction)

MioClip 拥有 Windows 平台上最完善的无干扰活动浏览器 URL 提取引擎，用于驱动精确的网址排除规则（如 `*.github.com`）：

```mermaid
graph TD
    Start[检测到浏览器窗口] --> Cache{检查 窗口标题 + 10s TTL 缓存}
    Cache -->|命中有效缓存 标题未变| Return[0ms 直接返回 URL]
    Cache -->|未命中/新页面/已过期| Wake[IAccessible OBJID_CLIENT 唤醒 Chromium 无障碍引擎]
    
    Wake --> TB{ToolBar 顶层工具栏范围限定}
    TB -->|在仅含 ~20 个控件的 ToolBar 内找 Edit| FastMatch[< 1ms 瞬间提取 Omnibox URL]
    
    TB -->|未命中| Targeted{浏览器定向 AutomationId}
    Targeted -->|Edge: addressEditBox| Clean[URL 清洗与规范化]
    Targeted -->|Firefox: urlbar-input| Clean
    Targeted -->|Chrome: view_1020| Clean
    
    Targeted -->|未命中| Names{中英文地址栏 Name 匹配}
    Names -->|地址和搜索栏 / Address and search| Clean
    
    FastMatch --> Clean
    Clean --> TLD{1400+ IANA TLD & 代码后缀消解}
    TLD -->|有效 URL| Store[写入 (HWND, Title) 缓存并返回]
    TLD -->|代码文件/无效| None[返回 None]
```

### 5.1 Chromium 无障碍休眠唤醒
Chromium 内核浏览器为了节能，在后台或无辅助工具接入时会关闭内部 UIA 树。
MioClip 在查询前向窗口根句柄发送 `AccessibleObjectFromWindow(OBJID_CLIENT)` 探测指令，强制唤醒 Chromium 的无障碍提供程序。

### 5.2 核心性能突破：冷启动全网页 DOM 深度遍历的排坑与解决 (ToolBar-Scoped Search)

#### 历史严重性能陷阱
早期实现中，当用户打开一个新网页导致缓存失效时，代码在根窗口执行了全量 `find_first(TreeScope::Descendants)`：
* 在 Chrome / 360 / 夸克中，由于没有 Edge 的 `addressEditBox`，`find_first` 必须**遍历整个 Chromium 窗口及网页正文里所有上万个 DOM 节点才能确认“找不到”**，单次失败耗时 **~100ms**；
* 连续多次失败查找（找 Edge ID $\to$ 找 Firefox ID $\to$ 找英文 Name）累加了 **300ms ~ 400ms 的严重阻塞**，导致“新页面第一次划词卡顿，第二次变快”。

#### 架构重构与根治方案
1. **ToolBar 顶层工具栏范围限定（核心提速点）**：
   * 地址栏永远位于浏览器顶层的 `ControlType::ToolBar` 中，**绝对不在网页内容 `ControlType::Document` 里**；
   * 代码优先在顶层 `ToolBar`（仅含 ~20 个按钮）内检索 `ControlType::Edit` 控件；
   * **彻底隔离了网页上万个 DOM 节点，将冷启动耗时从 400ms 直接压缩到 < 1ms**。
2. **浏览器进程精准直达**：
   * 识别当前进程名（Edge 只查 `addressEditBox`，Firefox 只查 `urlbar-input`，Chrome 只查 `view_1020` / Name）；
   * 杜绝跨浏览器盲目试错遍历。
3. **“窗口标题 + 10s TTL”双重智能缓存**：
   * 浏览器标签页只要未发生导航跳转，Win32 窗口标题是绝对恒定的；
   * 划词前先比对窗口标题（0.001ms Win32 本地调用），标题未变直接 0ms 瞬间命中返回，杜绝 99% 的 UIA IPC。

### 5.3 1400+ IANA TLD 与 100+ 代码文件后缀歧义消解
当从地址栏或文本中提取 URL 时，必须区分**真正的主机域名**与**编程文件路径**（例如在代码编辑器中划选 `example.rs`、`README.md`、`config.toml`）：

* **二分查找 IANA TLD 表**：基于全球 1400+ 顶级域名单进行 $O(\log N)$ 二分检索；
* **代码/文件后缀拦截表**：`.rs`, `.md`, `.py`, `.go`, `.cpp`, `.json`, `.yaml`, `.toml`, `.lock`, `.ts`, `.js` 等 100+ 常见扩展名；
* **消解规则**：
  $$\text{纯单词（如 } \texttt{example.rs} \text{）} \land \text{无协议头 } \texttt{https://} \land \text{无路径斜杠 } \texttt{/} \implies \text{判定为代码文件名，拒绝识别为 URL}$$
  $$\text{带路径（如 } \texttt{example.rs/docs} \text{）} \lor \text{带协议（如 } \texttt{https://example.rs} \text{）} \implies \text{正确识别为有效网址}$$

---

## 6. 动作匹配引擎与文本自动收窄 (Matcher & Text Narrowing)

选区构建完毕后，[`Matcher`](file:///D:/program/my/mioclip-ext/src/matching.rs) 依据每个扩展的规则声明对候选动作进行过滤与文本收窄（Narrowing）：

```mermaid
graph LR
    RawText[原始选中文本] --> Filter1{进程过滤 app_allows}
    Filter1 -->|进程匹配| Filter2{Requirements 过滤}
    Filter2 -->|通过要求| Narrow[文本自动收窄 Narrowing]
    Narrow --> Filter3{Regex 正则匹配}
    Filter3 -->|匹配成功| Offer[生成动作按钮并展示]
```

### 6.1 Requirements 条件评估流
* `Requirement::Text`：文本去空后非空，且非 Hold 手势。
* `Requirement::Cut`：文本非空且 `ctx.can_cut == true`。
* `Requirement::Paste`：`ctx.can_paste == true`（支持空选区长按）。
* `Requirement::Url` / `IsUrl`：选区内包含有效 URL 或严格由单个 URL 构成。
* `Requirement::Email`：选区内提取到有效电子邮件。
* `Requirement::Path`：选区文本对应本地实际存在的文件或目录路径。

### 6.2 文本收窄技术 (Narrowing Pipeline)
在将选中文本传递给动作执行器（JavaScript / URL 模板）前，引擎会自动完成精细提取：
* **URL 提取与补齐**：从 `请访问 github.com/mioclip 获取代码` 中精准截取 `github.com/mioclip` 并自动补齐为 `https://github.com/mioclip`。
* **路径环境变量展开**：自动展开 `%APPDATA%` 或 `~`，并解析为绝对规范化路径。
* **用户配置过滤 (`option-<id>=<val>`)**：依据用户在设置面板中的扩展个性化选项进行动态显隐。

---

## 7. 几何避让与多显示器自适应布局 (Anchor & Layout Engine)

动作条必须精准呈现于用户目光聚焦处，同时**绝不遮挡选中文本本身**：

### 7.1 几何避让带计算 (Avoid Band)
对于 `PosLevel::SelFull` 级别（拥有 UIA 像素包围盒）的选区：
* **避让带顶部**：$\text{avoid\_top} = \min(\text{start\_top.y}, \text{end\_top.y}) - \text{BAR\_GAP\_TEXT} - \text{extra\_gap}$
* **避让带底部**：$\text{avoid\_bottom} = \max(\text{start\_bottom.y}, \text{end\_bottom.y}) + \text{BAR\_GAP\_TEXT} + \text{extra\_gap}$

### 7.2 顺向与逆向拖拽停靠决策
* **顺向拖拽（从左上向右下）**：用户视线和光标最终落在文本末尾，动作条默认悬浮在下方（`Place::Below`），水平居中对齐 `end_bottom.x`；
* **逆向拖拽（从右下向左上）**：用户视线和光标落在文本开头，动作条默认悬浮在上方（`Place::Above`），水平居中对齐 `start_top.x`。

### 7.3 多屏幕负坐标系与边缘翻转算法 (Flip Logic)
MioClip 完整适配跨显示器虚拟桌面（包括主屏左侧/上方的负坐标显示器）：
1. **工作区边界裁剪 (Clamping)**：读取当前坐标所在的显示器 `MONITORINFO::rcWork` 工作区（排除 Windows 任务栏占据的区域）；
2. **垂直翻转逻辑**：
   * 若计算出的下方停靠位置 `avoid_bottom + bar_height > rcWork.bottom`，自动翻转至上方 `Place::Above`；
   * 若上方停靠位置 `avoid_top - bar_height < rcWork.top`，自动翻转至下方 `Place::Below`；
3. **水平居中与边缘吸附**：动作条水平居中对齐锚点 $x$，并在左右两端保留至少 `8px` 的安全边距，绝不超出屏幕显示边界。
