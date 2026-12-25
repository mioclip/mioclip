# MioClip AGENTS.md

## 模块结构
- `crates/mioclip-app`：Rust + NSH 桌面端（主界面、动作条、托盘、规则、统计、i18n、更新）— [`lib.rs`](crates/mioclip-app/src/lib.rs), [`shell/mod.rs`](crates/mioclip-app/src/ui/shell/mod.rs), [`backend/mod.rs`](crates/mioclip-app/src/backend/mod.rs)
- `crates/mioclip-runtime`：选区抓词、配置持久化、规则订阅、动作调度 — [`capture.rs`](crates/mioclip-runtime/src/capture.rs), [`settings/mod.rs`](crates/mioclip-runtime/src/settings/mod.rs)
- `crates/mioclip-ext`：PopClip 扩展清单解析、Matcher、动作编译 — [`matching.rs`](crates/mioclip-ext/src/matching.rs), [`runtime.rs`](crates/mioclip-ext/src/runtime.rs)
- `crates/mioclip-exec`：扩展执行引擎（QuickJS / PowerShell / Shell / URL / 按键）— [`lib.rs`](crates/mioclip-exec/src/lib.rs)
- `crates/mioclip-core`：基础模型、选区捕获、规则引擎与清单校验 — [`rules.rs`](crates/mioclip-core/src/rules.rs), [`manifest/mod.rs`](crates/mioclip-core/src/manifest/mod.rs)

## 文档索引（相关改动前优先查阅）
- [`docs/POPUP_LOGIC.md`](docs/POPUP_LOGIC.md)：选区抓词、手势状态机、UIA 流水线、避让布局
- [`docs/NSH.md`](docs/NSH.md)：NSH 架构、`settings.json`/`locals.json` 边界、构建测试
- [`docs/EXTENSIONS.md`](docs/EXTENSIONS.md)：PopClip 扩展清单、脚本与选项规范
- [`docs/RULES.md`](docs/RULES.md)：进程/URL 排除规则与缓存
- [`docs/REQUIREMENTS.md`](docs/REQUIREMENTS.md) / [`docs/ROADMAP.md`](docs/ROADMAP.md)：核心原则（不抢焦点/不打扰/不破坏）与路线图
- [`docs/TOOLS.md`](docs/TOOLS.md) / [`docs/ICONS.md`](docs/ICONS.md)：构建发布、诊断工具与图标规范（24×24, 2px stroke）
- 诊断/脚本：`scripts\dev.bat -Example clipprobe|spike|hooktest|corpus`；TLD 同步 [`scripts/update_tld.py`](scripts/update_tld.py)

## 开发军规
1. **Git 红线**：未经用户明确允许严禁执行 `git commit`。
2. **UI 异步**：耗时 IO/抓词留在 Rust 后台线程，禁止阻塞渲染或高频轮询。
3. **i18n**：禁止硬编码单语言文案，使用 [`i18n.rs`](crates/mioclip-app/src/i18n.rs) 的 `t` / `t_owned` / `tr`。
4. **NSH 状态样式（`FnOnce` 陷阱）**：`.hover`/`.active`/`.focus`/`.focus_visible`/`.disabled_style` 只在挂载时执行一次；严禁外层直接 `if sig.get()` 分支，必须放进属性闭包 `s.bg(move || if sig.get() { ... } else { ... })`（或 `style_when`/`style_with`）。涉及选中/hover/对比度时，用 `nsh_testing::Headless` 在浅色模式（`snapshot.appearance = 2`）下以 `app.hover` + `view_style` 断言。
5. **验证标准**：完成前执行 `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`nsh check`、`nsh test`。
