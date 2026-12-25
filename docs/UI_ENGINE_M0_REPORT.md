# MioClip 声明式 UI 引擎 M0 验证报告

| 元信息 | 内容 |
| :--- | :--- |
| **执行分支** | `feat/result-cards`（已无冲突 rebase 到 `main` `2e2f4ca`） |
| **当前 HEAD** | `e250e33`（未新增提交、未推送） |
| **设计依据** | `docs/UI_ENGINE_RFC.md`（v2.3 · Frozen） |
| **工作环境** | 主工作区 `D:\program\rust\mioclip\mioclip`（按要求未使用 worktree，正式业务代码零改动） |
| **独立原型 EXE** | `D:\program\rust\mioclip\mioclip\target\release\examples\ui_engine_m0_prototype.exe`（`14.13 MB` / `14,818,816` bytes，`2026-12-24 20:09:09`） |
| **NSH / Rust 工具链** | `nsh-core = 0.11.0`、`nsh-base = 0.11.0`、`nsh-platform-windows = 0.11.0`、`nsh-testing = 0.11.0` |

---

## 1. Rebase 后基线回归结果

| 检查项 | 命令 | 结果 |
| :--- | :--- | :---: |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | ✅ PASS（0 warnings） |
| `mioclip-core` 单测 | `cargo test -p mioclip-core --lib` | ✅ PASS（154 passed） |
| `mioclip-exec` 单测 | `cargo test -p mioclip-exec --lib` | ✅ PASS（86 passed / 2 ignored） |
| `mioclip-app` 单测 | `cargo test -p mioclip-app --lib` | ✅ PASS（101 passed / 4 ignored） |
| M0 专项 Clippy | `cargo clippy -p mioclip-exec --test ui_engine_m0_golden -p mioclip-app --test ui_engine_m0_proto --example ui_engine_m0_prototype -- -D warnings` | ✅ PASS（0 warnings） |

---

## 2. M0-A：原生渲染身份验证（`R01–R10`）

测试文件：`crates/mioclip-app/tests/ui_engine_m0_proto.rs`（`2 passed; 0 failed; 0.91s~1.10s`）

| 编号 | 验证项 | 实测数据 | 结论 |
| :--- | :--- | :--- | :---: |
| **R01** | 末尾追加节点不重挂 | `total_mounts: 102 → 103`, `live: 103`, `unmounts: 0`, `remounts: 0` | ✅ PASS |
| **R02** | 头部前插节点保持身份 | `total_mounts: 103 → 104`, `live: 104`, `unmounts: 0`, `remounts: 0` | ✅ PASS |
| **R03** | 删除/隐藏前方兄弟输入框保焦点 | `foc_before=true`, `foc_after_del=true`, `foc_after_hide=true`, `unmounts=1`, `remounts=0` | ✅ PASS |
| **R04** | 连续更新 Markdown 不重建 Scroll | 20 次 `append_md` 后 `scroll_mounts=1`, `remounts=0` | ✅ PASS |
| **R05** | 选区保留 + 隐藏再显示保表单值 | `selection: Some((2, 7)) → Some((2, 7))`；随后输入 `"!"` 得到 `"he!orld"`（证实选区确实生效）；经 `Visible→KeepSpace→Collapse→Visible` 后值仍为 `"he!orld"` | ✅ PASS（建议在 EXE 复核真实光标视觉） |
| **R06** | **中文输入法（IME）组词期间持续追加不打断输入** | 无头测试无法驱动真实系统 IME | ⏳ **PENDING（需人工运行原型 EXE 实测）** |
| **R07** | 滚到中间后末尾追加不强制回底 | `y_mid=400.0 → append → y_after_append=400.0`（`scroll_events=1`） | ✅ PASS |
| **R08** | 删并重建同业务 ID 分配新 `NodeKey` | `recreate_me keys=[NodeKey(106), NodeKey(107)]` | ✅ PASS |
| **R09** | 跨帧持续增删清理绑定（10×50） | `live_before=105 → live_after=105`, `total_delta=500`, `unmounts_delta=500`, `remounts=0` | ✅ PASS |
| **R10** | `ElementRef` 焦点/滚动 + 连续三态显隐切换 | `focus=true`; `scroll_to(400)→400.0`; `scroll_to_end→3039.0`; 锚点 X：`Visible=134.0 → KeepSpace=134.0 → Collapse=8.0 → Visible=134.0`, `vis_target_mounts=1` | ✅ PASS |

---

## 3. M0-B：协议 Golden Tests（`G01–G14`）

测试文件：`crates/mioclip-exec/tests/ui_engine_m0_golden.rs`（`14 passed; 0 failed; 0.01s`）

| 编号 | 验证项 | 目标模块 | 结论 |
| :--- | :--- | :--- | :---: |
| **G01** | V1 完整文档反序列化与校验 | 正式 `mioclip_exec::card` | ✅ PASS |
| **G02** | V1 全部 17 个节点变体 | 正式 `mioclip_exec::card` | ✅ PASS |
| **G03** | V1 默认值与省略字段（`state=Null`、`tabs.value` 等） | 正式 `mioclip_exec::card` | ✅ PASS |
| **G04** | 未知节点安全降级为 `CardNode::Unknown` | 正式 `mioclip_exec::card` | ✅ PASS |
| **G05** | `NodeCommon` flatten + `hidden: false / true / "collapse" / "keepSpace"` 四写法（非法值拒） | 独立 `mod proto` | ✅ PASS |
| **G06** | `UiOp` `rename_all_fields = "camelCase"`（`copyText` / `durationMs`） | 独立 `mod proto` | ✅ PASS |
| **G07** | `PatchField` 省略字段 → `Absent` | 独立 `mod proto` | ✅ PASS |
| **G08** | `PatchField` 显式 `null` → `Clear` | 独立 `mod proto` | ✅ PASS |
| **G09** | `PatchField` 显式数值/字符串 → `Set(T)` | 独立 `mod proto` | ✅ PASS |
| **G10** | `BatchMode` 默认 `Atomic` | 独立 `mod proto` | ✅ PASS |
| **G11** | `BatchMode::BestEffort` 往返序列化 | 独立 `mod proto` | ✅ PASS |
| **G12** | 未知 `UiOp` 显式拒绝（不静默忽略） | 独立 `mod proto` | ✅ PASS |
| **G13** | 多引擎翻译文档 + V1 `status + children` 混合 Patch 展开与冲突拒绝 | 正式 `card` + 独立 `mod proto` | ✅ PASS |
| **G14** | `CardEventPayload` 往返 + 隐藏表单字段保留在事件快照中 | 正式 `mioclip_exec::card` | ✅ PASS |

---

## 4. M0-C：性能与生命周期基线（Debug 无头模式）

> 注：以下数据测于 **debug/unoptimized** 无头 `nsh-testing` 环境，主要用于 M1/M2 重构前后同口径对照（release 实机体验会显著更快）。

| 指标 | 实测值 | 备注 |
| :--- | :--- | :--- |
| 初始 100 条消息 + 输入框 + Markdown 挂载与 settle | `19.60 ms` | `total_mounts=102`, `scroll_mounts=1` |
| 单帧批量新增 100 节点并 settle | `9.53 ms` | 已有节点 `remounts=0` |
| 单节点普通属性 patch（50 次） | `avg=6.64 ms`, `p50=4.31 ms`, `p95=5.62 ms`, `max=115.52 ms` | 含 1 次长尾毛刺（`max=115.52ms`），M1 需复测排查 |
| Markdown 连续追加 50 次分片 | `total=453.10 ms`, `avg=9.06 ms`, `p95=12.59 ms` | 每次均完整重解析并 settle，印证 RFC §6.4 按帧合并渲染必要性 |
| 跨帧压测 20×(加 50 + 删 50) = 1,000 挂 / 1,000 卸 | `round1=15.33 ms`, `round20=14.30 ms`, `live_pre=202 → live_post=202`, `unmounts_delta=1000`, `remounts=0` | 耗时无劣化趋势、存活数精准归位、零泄漏 |

---

## 5. M0 实测发现的关键框架细节与注意事项

1. **同帧增删会被 NSH 响应式合并**：首次编写 R09 时把 50 个 `append` 和 50 个 `remove` 放在同一个同步 `on_press` 闭包里，结果 `unmounts_delta=0`（NSH 直接消除了瞬态挂载）。改为跨帧 `add → settle → rm → settle` 后精准录得 `total_delta=500, unmounts_delta=500, remounts=0`。这证明 M1/M2 的性能基准与压测必须跨帧触发。
2. **`Signal` API 签名差异**：在 `nsh-core-0.11.0` 中 `Signal<T>` 要求 `T: PartialEq`，且提供 `.update(...)`（无 `.try_update(...)`）；在 `DropGuard::drop` 中应使用 `untracked(|| sig.try_get())` + `sig.try_set(...)`，避免关窗清理时触发 panic。
3. **`style_with` 动态三态显隐可原地生效并恢复布局**：`Visible → KeepSpace → Collapse → Visible` 直接返回 plain `s` 即可恢复初始显示与原布局位置（实测锚点 `x: 134.0 → 134.0 → 8.0 → 134.0`），无需手动重新挂载节点。
4. **单节点 patch 偶发长尾毛刺**：50 次单节点 patch 的 `p50=4.31ms`、`p95=5.62ms`，但 `max=115.52ms`（疑为系统调度或 GC 抖动）；M1 应在 release 模式下用多轮样本复核。

---

## 6. 手动验证 R06（中文 IME）操作指引

运行独立原型 EXE（不会影响你正在使用的 `MioClip.exe`）：

```powershell
D:\program\rust\mioclip\mioclip\target\release\examples\ui_engine_m0_prototype.exe
```

建议重点检查 3 项：
1. **R06（中文 IME）**：点击列表中蓝色边框的输入框，切到中文拼音输入法输入一段拼音并保持**候选框未上屏**，同时点击底部「**持续追加(120ms)**」，观察拼音候选框是否闪烁/中断/丢字、输入框是否丢焦点。
2. **R05（真实光标与选区）**：在输入框里拖选几个字，点击顶部「**更新 Markdown**」「**头部前插**」「**删除前方兄弟**」，确认选区与光标未被重置。
3. **R10（三态显隐视觉）**：连续点击「**切换显隐三态**」，确认顶部橙色「显隐测试块」在 `KeepSpace` 时消失但右侧文字不动、`Collapse` 时文字左移、切回 `Visible` 时原位恢复。

---

## 7. M1 Go / No-Go 结论

- **自动化验证门禁**：**PASS**（`G01–G14` 14/14、`R01–R05, R07–R10` 全部通过、`M0-C` 跨帧压测零重挂零泄漏、基线与 M0 Clippy 零警告）。
- **人工验证待完成**：**`R06` 中文 IME 真实窗口验证为 `PENDING`**。
- **结论**：**条件通过（Conditional Go）**——底层架构假设已获实测验证，无阻塞性框架缺陷；等你用 `ui_engine_m0_prototype.exe` 确认 **R06 中文 IME 不中断** 后，即可正式启动 **M1**。
