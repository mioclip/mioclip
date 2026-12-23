# mioclip 需求与技术方案

> 面向 Windows 的 PopClip：选中文本 → 浮动动作条 → 执行扩展动作。
> 本文描述**做什么**和**怎么做**；进度见 `ROADMAP.md`。
> 最后更新：2026-08-11

---

## 1. 产品定义

一个常驻托盘的工具。用户在任意程序里选中文本，光标附近浮出一条动作按钮；点击执行动作。动作由扩展提供，扩展应当**几分钟就能手写一个**。

三条不可妥协的原则：

1. **绝不抢焦点。** 动作条一旦激活，源程序的选区就没了，依赖选区的动作全部失效。
2. **绝不打扰。** 没选中文本时不出现；全屏游戏、演示模式下彻底静默；用户自己在复制粘贴时让路。
3. **绝不破坏。** 剪贴板兜底必须完整还原用户原有内容——包括图片、RTF、自定义格式。

---

## 2. 术语

| 术语 | 含义 |
|---|---|
| **选区（Selection）** | 一次捕获的结果：文本 + 屏幕坐标 + 来源进程 |
| **触发（Trigger）** | 被识别为"用户想选词"的手势或热键 |
| **动作条（Bar）** | 浮动按钮条 |
| **动作（Action）** | 一个按钮及其行为 |
| **扩展（Extension）** | 一组动作 + 配置 + 资源的打包单元 |
| **收窄（Narrowing）** | `requirements` 对文本的提取与规范化，见 §5.3 |

---

## 3. 选区捕获

### 3.1 触发方式

| 方式 | 判定 |
|---|---|
| 拖拽 | 欧氏距离 ≥ 8px，按住 ≤ 8000ms，起止同一窗口且窗口未移动 |
| 双击 | 两次快速点击、位移 ≤ 3px、上次抬起到本次按下 ≤ `GetDoubleClickTime()` |
| 三击 | 同上，**允许重复触发**——三击在多数编辑器里选中整行，动作条必须跟上 |
| Shift+点击 | 不校验窗口、不受时长限制；范围取上次抬起到本次抬起 |
| 键盘 | Shift+方向键、Ctrl+A（待做） |
| 热键 | 被动模式：关闭自动触发，按热键才取词（待做） |

**抑制条件**：全屏 D3D、演示模式、应用与网站排除规则（见 [`docs/RULES.md`](RULES.md)）、鼠标右/中键按下、滚轮。

### 3.2 捕获链

按保真度降序，第一个成功者胜出：

1. **UI Automation** —— 唯一能拿到文本几何的路径。焦点元素 → `TextPattern` → `GetSelection`；失败则沿 `ControlViewWalker` 上溯 10 层（绕开 Chromium 的 `tabindex` 抢焦点）。焦点元素额外允许 document range 回退，但必须先查 `IsSelectionActive`；祖先节点禁用此回退。
2. **MSAA / IAccessible**（待做）—— 补老程序。若返回**非文本选区**（选中的是图标、表格行），必须就此终止，**不得**继续走剪贴板。
3. **剪贴板兜底** —— 模拟复制。见 §3.4。

### 3.3 定位分级

捕获结果附带 `PosLevel`，调用方**必须**分支处理，不能假定几何字段有效：

| 级别 | 含义 | 动作条锚点 |
|---|---|---|
| `SelFull` | 真实文本矩形 | 顺向拖拽挂选区末行下方，逆向挂首行上方 |
| `MouseDual` | 起止两点 | 抬起点上/下方 16px |
| `MouseSingle` | 单点 | 同上 |
| `None` | 无 | 当前光标位置 |

剪贴板兜底**永远**降级到 Mouse 级——文本从未被定位过，只是被复制了。

### 3.4 剪贴板兜底的约束

这是唯一会扰动全局状态的路径，因此门禁最严：

- **光标形状门禁**：按下/抬起任一为 I-beam → 放行。箭头或手型时看焦点控件类型（Chromium 在普通网页文字上也报箭头，故 `Group`/`Document`/`Text` 放行）。其余仅豁免名单内的应用（自绘光标的 PDF 阅读器）。
- **用户意图轮询**：5 轮 × 40ms。期间若剪贴板序列号变化，说明用户自己复制了东西——**直接采用其内容，绝不覆盖**。
- **复制键降级**：先 `Ctrl+Insert`（冲突更少），失败再 `Ctrl+C`。发送前释放已按下的 Alt/Shift，使用右 Ctrl。
- **全格式备份还原**：跳过合成格式、私有区间、GDI 区间；`CF_ENHMETAFILE` 走独立的 GDI 句柄路径。任何提前返回都必须还原。
- **可关闭**：用户有权拒绝任何程序碰他的剪贴板，宁可损失覆盖率。

**读取走 OLE，不走 `OpenClipboard` + `GetClipboardData`。** 这不是风格问题：
Win32 那条路要求全程持有剪贴板全局锁，而如果源程序的数据是**延迟渲染**的
（剪贴板上挂的是承诺不是数据），读取会触发 `WM_RENDERFORMAT` 让它现场生成——
**它就得在我们攥着锁的时候生成**。文档禁止渲染回调里调 `OpenClipboard`，
但真实程序会调（Fork 就是），于是被我们卡住，重试约一秒才放弃。
`OleGetClipboard` → `IDataObject::GetData` 不长时间持锁，绕开这个僵局。
OLE 要求 STA，而捕获线程是 MTA（`uiautomation` 决定的，不可改），
所以每次读起一个短命 STA 线程。OLE 失败才退回 Win32 路径。

**此路径阻塞可达 500ms，绝不能跑在 UI 线程上。**

---

## 4. 动作条

### 4.1 窗口行为

- `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`，`SW_SHOWNOACTIVATE` 显示，`WM_MOUSEACTIVATE` 返回 `MA_NOACTIVATE`
- 不进任务栏、不进 Alt-Tab
- 按 `PosLevel` 定位，钳制进目标显示器工作区，跨 DPI 时二次校正位置
- 消失条件：点击条外、滚轮、任意按键、失焦

### 4.2 内容

- 图标行，超出宽度折叠为「更多」
- 支持子菜单
- `stay visible` 的动作点击后不关闭
- 结果展示：`show-result` / `preview-result` 类动作需要一个可点击粘贴的结果浮层

---

## 5. 扩展系统

设计目标按优先级：**① 手写一个扩展要容易 ② 能表达 PopClip 那 217 个官方扩展的多数语义 ③ 尽力支持直接导入 `.popclipext`**。

第 ③ 项不强求，但格式设计要为它留路——所以下面几乎全盘沿用 PopClip 的语义，这套东西经过了 217 个扩展的验证，自创一套只会更差。

> 📖 **完整开发者实战指南与扩展规范**：请参阅 [`docs/EXTENSIONS.md`](EXTENSIONS.md)（含动作分类优先级、嵌入式 QuickJS 引擎规范、跨平台调用 CLI / 本地 HTTP 联动（Pot / STranslate）及 WebDAV 多端同步降级规范）。

### 5.1 打包形态

| 形态 | 说明 |
|---|---|
| **片段（Snippet）** | 以 `#popclip` 或 `#mioclip` 开头的纯文本，YAML 1.2。可直接从选中文本安装。不能引用外部文件 |
| **包（Package）** | 名为 `X.mioclipext` 的目录，含配置文件 + 任意资源。保留文件名：`Config[.*]`、`_Signature.plist` |
| **压缩包** | `.mioclipextz` |

配置文件按基名 `Config` 解析（**大小写敏感**），扩展名决定格式：`.yaml` / `.json`（推荐标准）/ `.plist`（已弃用，导入时明确提示转为 Config.yaml）/ `.js` / `.ts`（模块）/ 其他或无扩展名 → 按片段解析。

> ⚠️ PopClip 文档未定义**多个 `Config.*` 并存时的优先级**，官方 217 个扩展里也没有实例。mioclip 明确规定：按上表顺序取第一个存在的，并在加载日志里告警。

### 5.2 键名归一化

三步，与 PopClip 一致：

1. 统一为**小写加空格**：`RequiredApps`、`requiredApps`、`required_apps`、`REQUIRED_APPS` 全部归一为 `required apps`
2. 去掉 `extension` / `option` **词前缀**（按词边界，`options` 本身不受影响）
3. 套用别名表：`id`→`identifier`、`js`/`java script`→`javascript`、`regular expression`→`regex`、`blocked apps`→`excluded apps`、`image file`→`icon`、`pass html`→`capture html`、`params`→`parameters`、`script interpreter`→`interpreter`、`flip horizontal`→`flip x`、`flip vertical`→`flip y` 等

这一步是导入兼容的地基：老 PopClip 扩展里 `Extension Image File` 这种拼法必须能被吃下（→ `extension image file` → `image file` → `icon`）。

### 5.3 匹配管线 ★

**这是整套模型最精妙的地方，必须原样实现：**

```
完整选区文本
  → 应用过滤（required apps / excluded apps）
  → requirements 逐条 AND 校验
      其中 url / isurl / email / path 会「收窄并规范化」工作文本
  → regex 作用于收窄后的文本；不匹配则该动作隐藏
  → matchedText = 正则匹配到的子串
```

收窄的具体行为：

| requirement | 校验 | 收窄副作用 |
|---|---|---|
| `text` | 有非空文本（**省略 requirements 时的默认值**） | — |
| `copy` | `text` 的同义词 | — |
| `cut` | 有选区且源程序支持剪切 | — |
| `paste` | 源程序支持粘贴 | — |
| `url` | 恰好含一个 http(s) 链接 | **仅保留该链接，缺协议时补 `https://`** |
| `isurl` | 整段就是一个链接（除空白外无他） | 同上 |
| `urls` | 含一个或多个链接 | 无 |
| `email` | 恰好含一个邮箱 | **仅保留该邮箱** |
| `emails` | 含一个或多个邮箱 | 无 |
| `path` | 是本地路径**且文件确实存在** | **规范化路径**（Windows 上展开 `%USERPROFILE%`、`..`、盘符大小写） |
| `formatting` | 控件支持富文本 | — |
| `option-<id>=<值>` | 选项等于该字符串（**布尔值映射为 `1` / `0`**） | — |

任一项可加 `!` 前缀取反。空数组 `[]` = 无条件出现。

举例：选中「去看看 apple.com」配 `requirements: [url]`，动作拿到的是 `https://apple.com`；同时脚本仍能通过 `full text` 拿到原文。

> ⚠️ 真实扩展里出现过 `httpurl` / `httpurls` 两个值，**任何官方文档都没有**。导入时按 `url` / `urls` 处理并告警。

### 5.4 动作类型

由**哪个键存在**决定类型：

| 类型 | 判定键 | Windows 可移植性 |
|---|---|---|
| 打开 URL | `url` | ✅ 完全可移植（`clean query`、`spaces as plus`） |
| 按键 | `key combo` / `key combos` | ✅ 具名形式可移植；`0xNN` 与 legacy plist 的 `key code` 是 Mac 虚拟键码，已重映射，见 §5.4.1 |
| 脚本 | `shell script` / `shell script file` + `interpreter` | ⚠️ 需重新设计：默认 PowerShell，`interpreter` 指向可执行文件 |
| JavaScript | `javascript` / `javascript file` | ✅ 最可移植——JS API 本身与平台无关 |
| 内置 | `command`（mioclip 新增） | 复制/剪切/粘贴等 |
| AppleScript | `applescript*` | ❌ 无对应，导入时跳过并报告 |
| 服务 / 快捷指令 | `service name` / `shortcut name` | ❌ 无对应 |

**URL 模板占位符**：`***` 与 `{mioclip text}`（兼容 `{popclip text}`、`{query}`）、`{url}`（兼容 `{mioclip url}`、`{mioclip raw text}` 原生未编码）、`{mioclip option <id>}`（兼容 `{popclip option <id>}`）。
文本自动去首尾空白并 URL 编码；`clean query` 先把换行制表符归一成空格再编码；
`spaces as plus` 把空格编成 `+`（字面的 `+` 仍要编码，否则会被读成空格）。
按住 Alt 点击时文本加双引号，走精确短语搜索。

> **选项值原样插入，不做百分号编码。** 这一条官方文档没定义，是从语料反推的：
> 真实用法里 `{popclip option site}` 是主机名、`{popclip option page}` 是路径段、
> `glosbe.com/{option src}/{option dst}/` 是两级路径——它们都是 URL 的**结构**，
> 编码等于把结构打断。未声明的选项解析成空串，而不是把花括号留在 URL 里。
> 无法识别的 `{...}` 则原样保留：模板是别人写的，不该被我们半途改写。

#### 5.4.1 按键动作的跨平台映射

三种输入形式（具名串、串内 `0xNN`、legacy plist 的 `{key code, modifiers}`）
统一翻译成一个 `Chord`。两处决策：

**修饰键。** ⌘ 是 Mac 的主快捷键修饰键——⌘B 加粗、⌘V 粘贴——它在 Windows 上的
对应角色是 **Ctrl**，不是 Win 键。所以 `command` → Ctrl。这让 Mac 的 ⌃ 无处可去，
只能同样映射到 Ctrl；一条组合里两者同时出现就会塌陷成一个 Ctrl，此时**必须告警**。
语料里确有这种扩展（`Highlight.popclipext` 的 `control command H`）。
mioclip 原生扩展可以直接写 `ctrl` / `alt` / `win` / `shift`，不必绕 Mac 语义。

**键位。** Apple 自己的文档说得很清楚：`kVK_ANSI_*` 标识的是**物理键**，
命名依据是它在 US 键盘上印的字符，换个布局同一个键可能印着别的字。
所以这些键码翻译成"键帽上印的字符"，到发送时才用 `VkKeyScanW` 按**用户当前布局**
解析成虚拟键；只有布局无关的键（功能键、方向键、小键盘）才在翻译期直接定死。
德语布局上 z/y 互换、`+` 是独立键——硬编码一张 US 表会按错键。

Mac 的 `delete` 是退格键（`kVK_Delete`），PC 上的 Delete 是它的 `forward delete`。
`kVK_ANSI_KeypadClear`、`KeypadEquals` 这类 PC 小键盘上根本没有的键，明确报告为不可映射，
不做"差不多就行"的近似——按错一个键比不按更糟。

`wait <毫秒>` 是 `key combos` 数组里的合法一项，用于等目标程序把面板开出来。

**一条组合解析失败会让整个动作失败**，而不是跳过那一步。按键序列是脚本，
`command space` / `wait 50` / `command v` 只有完整执行才是对的；
跳过坏的那步，剩下的就打进了不知道是谁的窗口。

### 5.5 before / after 步骤

`before` 仅接受前四项，`after` 全部接受：

`cut` · `copy` · `paste` · `paste-plain` | `copy-result` · `paste-result` · `preview-result` · `show-result` · `show-status` · `mioclipear` · `copy-selection`

配合 `restore pasteboard` 在 `paste-result` 后还原剪贴板。

> ⚠️ PopClip 的 `popclip.d.ts` 漏掉了 `copy-selection`，但官方 `Swap` 扩展在用。以文档和真实数据为准，不以类型文件为准。

### 5.6 选项

| 字段 | 说明 |
|---|---|
| `identifier` | **必填**。传给脚本时大写（`POPCLIP_OPTION_FOO` 风格） |
| `type` | **必填**：`string` / `boolean` / `multiple` / `secret` / `heading` |
| `label` `description` | 可本地化；description 支持 `[文字](链接)` |
| `default value` | `secret` 类型**不得**有默认值 |
| `values` / `value labels` | `multiple` 必填 / 仅 UI |
| `multiline` | 仅 `string` |
| `allow other` / `allow none` | 仅 `multiple` |
| `icon` | 仅 `boolean` |

`secret` 存 **Windows 凭据管理器**，不落配置文件。

### 5.7 图标 DSL

`<修饰符…> <基础图标>`，最后���个词是基础图标。

**基础形式**：文件路径（PNG/SVG）· `file:<路径>` · 1–3 个字符的文字图标（`text:AB`、emoji）· `iconify:<集合>:<名称>` · `svg:<内联SVG>` · `data:` URI（仅 `image/svg+xml` 和 `image/png`）

**修饰符**：`square` `circle` `search` `strike` `filled` `monospaced` · `flip-x` `flip-y` `move-x=<%>` `move-y=<%>` `scale=<%>` `rotate=<度，逆时针>` · `preserve-color` `preserve-aspect`。任一项可用 `=0` 取反。

**`symbol:<SF Symbol>` 无法直接支持**（Apple 授权字体）。策略：维护一张常用 SF Symbol → Iconify 名称的映射表，导入时自动替换；未命中则降级为文字图标并告警。官方扩展大量使用 `symbol:`，这张表直接决定导入成功率。

### 5.8 脚本变量

环境变量名 `MIOCLIP_*`，**同时注入 `POPCLIP_*` 同名别名**，让导入的扩展无需改动即可运行。

`text`（收窄后）· `full text` · `html` · `raw html` · `markdown` · `urlencoded text` · `urls` · `emails` · `paths` · `modifier flags` · `app name` · `process name`(新增，替代 bundle identifier) · `browser title` · `browser url` · `option <id>` · `extension identifier` · `action identifier`

修饰键位掩码沿用 PopClip 的数值（Shift=131072、Ctrl=262144、Alt=524288、Win=1048576，可叠加），��免导入的脚本判断失效。

### 5.9 脚本执行模型

- 默认解释器 **PowerShell**；`interpreter` 可指定任意可执行文件
- 工作目录 = 扩展包目录
- 退出码 `0` 成功，非零失败，**`2` 打开该扩展的设置界面**
- stdout 作为结果传给 `after` 步骤
- `stdin` 字段指定一个脚本变量名，其值送入标准输入
- **超时**必须有，默认 10 秒；`long running` 标记的动作放宽
- 脚本以当前用户权限运行，**不做沙箱**——与 PopClip 一致，靠安装时的明确警告而非技术隔离

### 5.10 安全模型

- 未签名扩展在**首次启用**时弹出明确警告，说明它能以你的身份运行任意代码
- 包含脚本动作的扩展，警告不可跳过
- `_Signature.plist`：PopClip 的 RSA 签名我们无法验证也无法生成，**读到就忽略**
- 网络访问对应 PopClip 的 `network` entitlement，需在配置里声明

---

## 6. 内置动作

内置动作走与扩展**完全相同**的匹配管线，只是实现在 Rust 里，不经脚本。
配置里用 `command: <名字>` 选中，因此它们同时也是扩展模型的自检——
如果内置动作需要模型表达不了的东西，那说明模型缺了一块。

| 类别 | `command` | 行为 |
|---|---|---|
| 副作用 | `copy` `cut` `paste` | 剪贴板与源程序的编辑命令 |
| 副作用 | `open` | 交给 shell：URL、自定义协议、本地路径同一条路 |
| 副作用 | `mail` / `email` | 拼成 `mailto:` 再交给 shell |
| 变换 | `upper` `lower` `title` `trim` | 只产出文本，**不自己落地** |
| 待做 | 搜索（可配引擎）· 翻译 | 前者是一条 URL 动作，缺设置界面；后者需接入服务 |

变换型动作只返回文本，怎么落地是 `after` 的事——所以 `command: upper` 单独写
看着什么都没干，它要配 `after: paste-result` 才会替换掉用户选中的内容。
这不是别扭，是与 PopClip 一致的组合方式：动作负责算，`after` 负责放。

大小写变换按字符走 Unicode 而非字节：`ß` → `SS`，中日文这类无大小写的文字原样穿过。

---

## 7. 主界面、设置与托盘

动作条不是主界面。动作条只负责在选区附近显示当前可用动作；主界面是一个可主动激活的常规设置窗口，用于长期配置和扩展管理。

### 7.1 主界面结构

主窗口采用左侧导航 + 右侧内容区，不承担划词时的临时交互：

| 页面 | 内容 |
|---|---|
| **概览** | 当前运行状态、自动触发状态、已启用扩展数量、最近一次捕获诊断 |
| **扩展** | 已安装扩展列表、启用/禁用、导入、移除、查看警告与不支持动作 |
| **常规** | 开机启动、语言、动作条显示方式、结果窗口行为、剪贴板兜底开关 |
| **触发** | 自动划词、双击/三击/Shift+点击、被动模式热键、全局快捷键 |
| **应用过滤** | 全局黑名单/白名单、剪贴板兜底豁免名单、分阶段写入应用名单 |
| **关于** | 版本、许可证、第三方声明、诊断信息导出 |

主窗口允许获得焦点，动作条不允许获得焦点。两者使用不同的 Win32 窗口策略，不能复用同一个窗口类。

### 7.2 扩展管理

- 扫描 `%LOCALAPPDATA%\\com.unifan.mioclip\\extensions` 和用户选择的扩展目录
- 支持安装 `.mioclipext` 目录与 `.mioclipextz` 压缩包
- 支持从选中文本安装 `#mioclip` / `#popclip` YAML 片段
- 支持导入 `.popclipext` 目录或 `.popclipextz` 压缩包
- 每个扩展显示：名称、图标、描述、动作数量、启用状态、来源、警告数量
- 脚本、JS、模块扩展首次启用前显示安全警告；用户明确确认后才能启用
- 导入报告必须列出：成功映射的动作、跳过的动作、跳过原因、未知字段和运行时缺口
- 禁用扩展不能参与匹配，但其配置保留在磁盘
- 扩展加载失败不能影响其他扩展和主程序启动
- 扩展目录、配置文件和资源路径必须限制在扩展根目录内，拒绝 `..` 越界引用

### 7.3 设置持久化

- 配置文件：`%LOCALAPPDATA%\\com.unifan.mioclip\\settings.json`
- 写入采用临时文件 + 替换，避免程序中断留下半个 JSON
- 未知设置字段保留，便于未来版本降级运行
- 配置版本号用于迁移；迁移失败时备份原文件并恢复默认值
- `secret` 选项加密存储在本地 `secrets.json`（Windows 使用 DPAPI 加密），不写入扩展配置或设置 JSON

### 7.4 托盘

托盘菜单至少包含：显示主界面、启用/暂停自动划词、打开扩展管理、导入扩展、退出。

托盘、主窗口和动作条共享一个 UI 线程事件循环；捕获线程不得直接操作任何 NSH UI 对象。

---

## 8. 技术方案

### 8.1 crate 划分

```
mioclip-app      NSH 桌面界面、动作条、托盘、热键、设置、同步、更新与装配
mioclip-core     选区引擎：钩子、手势、UIA/OLE/剪贴板捕获
mioclip-ext      扩展模型：配置解析、匹配管线、动作定义、URL 模板、按键翻译
mioclip-exec     动作执行：ShellExecute、SendInput、剪贴板、before/after 步骤、PowerShell 与 QuickJS 宿主
```

依赖单向：`mioclip-app → exec → ext → core`。`core` 不知道扩展存在，`ext` 不知道 UI 存在。

**`ext` 与 `exec` 的分界线是"有没有副作用"**，不是"是不是 Windows 相关"。
URL 模板展开、按键组合翻译、Mac 键码表——这些全是纯函数，留在 `ext` 里，
在任何机器上都能测；真正去调 `SendInput`、`ShellExecuteW`、动剪贴板的那一层才是 `exec`。

### 8.2 线程模型 ★

**这是架构上最要紧的一条：**

| 线程 | 职责 | 约束 |
|---|---|---|
| 钩子线程 | 底层输入钩子 + 消息泵 | 回调内**只做快照**。超过系统超时阈值会被静默摘钩 |
| 捕获线程 | 持有 UIA 的 COM 对象（MTA/STA 协调），跑完整捕获链 | 剪贴板兜底会阻塞，**必须**独立于 UI |
| UI 线程 | NSH 事件循环、托盘、全局热键 | 负责所有界面渲染与状态更新 |
| 脚本执行 | 子进程 / 工作线程 | 带超时，结果回传 UI |

**为什么捕获必须离开 UI 线程**：剪贴板兜底会模拟 Ctrl+C 然后轮询等待目标程序响应。如果目标程序恰好是我们自己，而捕获又跑在 UI 线程上，那就是自己等自己——死锁。Cherry Studio 的 Electron 主进程至今带着这个 bug。我们从架构上排除���。

### 8.3 UI 技术选型

早期原型曾评估并验证 Slint，后续已整体迁移至纯 Rust + **NSH (`0.10.1`)**，统一主窗口、设置页、动作条与系统托盘体验，并通过 `Headless` 测试覆盖深浅色主题渲染。

### 8.4 PopClip 导入策略

分三档处理：

| 档位 | 内容 | 处理 |
|---|---|---|
| 直通 | URL 动作、正则、requirements、before/after、options、Iconify 图标 | 直接映射 |
| 转换 | 按键（Mac 虚拟键码→VK）、`symbol:` 图标（查映射表）、bundle ID→进程名、`path` 语义、shell 脚本→PowerShell | 尽力转换，失败则告警 |
| 拒绝 | AppleScript、macOS 服务、快捷指令 | 跳过该动作，保留其余 |

### 实测数据

以下不是估计，是 `cargo run -p mioclip-ext --example corpus` 跑 217 个官方扩展的结果
（171 个非模块头配置全部解析成功，共 199 个动作）：

| 动作类型 | 数量 | 占比 | 现状 |
|---|---|---|---|
| `url` | 76 | 38.2% | ✅ 直通 |
| 不可移植 | 59 | 29.6% | ❌ AppleScript 22 + macOS 服务 37 |
| JS 模块 | 31 | 15.6% | ⚠️ 需 JS 引擎 |
| shell 脚本 | 13 | 6.5% | ⚠️ 需改写为 PowerShell |
| `key combo` | 11 | 5.5% | ✅ 需 Mac 键码重映射 |
| 内联 JavaScript | 7 | 3.5% | ⚠️ 需 JS 引擎 |
| 纯展示 | 2 | 1.0% | ✅ 直通 |

**今天可直通 44.7%；接上 JS 引擎后 63.8%；剩余 29.6% 是 macOS 独有、注定带不过来。**

导入结束给出**明确报告**：哪些动作没带过来、为什么。宁可导入一半并说清楚，也不要假装成功。

---

## 9. 非目标

- **不做脚本沙箱。** 与 PopClip 一致，靠明确告知而非技术隔离。
- **不追求 100% PopClip 兼容。** AppleScript 类扩展注定带不过来。
- **暂不做键盘触发选区与动作条键盘导航。** 后续视需求再评估。

> 注：早期“不做跨平台 / 不做云同步 / 不做扩展商店”等限制已随 `v0.4.0`（WebDAV/S3 同步、macOS/Linux 核心代码合入）与后续路线图（应用内扩展商店，见 [`docs/ROADMAP.md`](ROADMAP.md)）失效。

---

## 10. 存疑项

以下事实来自对 PopClip 一手资料的核实，但**原始来源本身就没有定义**，实现时需自行决策并记录：

1. 多个 `Config.*` 并存时的优先级 —— 官方文档未定义。我们按 §5.1 的顺序取第一个。
2. `httpurl` / `httpurls` requirement —— 出现在 5 个真实扩展里，任何文档都没有。按 `url` / `urls` 处理。
3. `_Signature.plist` 的签名算法与签名内容 —— 无任何公开描述。忽略。
4. 键名归一化第二步的「词前缀」是否严格按词边界 —— 文档未明说，但 `options` 必须存活，故只能按词边界理解。
5. `text` 与 `copy` 在现代 PopClip 里是否真的等价 —— 文档称同义词，无法独立验证。
6. PopClip 的 `popclip.d.ts` 与文档在 `requirements`、`after`、选项类型上多处不一致。**一律以文档 + 真实扩展数据为准。**
7. URL 模板里的**选项值是否要 URL 编码** —— 文档只说"选项参数可以插入 URL"，没说怎么插。
   我们按语料反推：所有真实用法都是结构性的（主机名、路径段），因此**原样插入**。见 §5.4。
8. Mac 的 **⌘ 与 ⌃ 在 Windows 上如何映射** —— PopClip 没有这个问题，无从查证。
   我们定：⌘ → Ctrl，⌃ → Ctrl，两者同时出现则塌陷并告警。见 §5.4.1。
9. `key combos` 里**某一步解析失败该怎么办** —— 文档未定义。我们定：整个动作失败。见 §5.4.1。
