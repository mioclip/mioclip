# MioClip

Windows / macOS 版 NSH `0.11.1` 桌面界面，依托 `mioclip-runtime` 的取词、匹配和动作执行引擎。

在仓库根目录运行 `nsh check` 和 `nsh package --target windows`。解压 `.nsh/out/MioClip.zip` 后，保留 EXE 旁边的 `nsh` 资源目录。

MioClip 默认开启自动划词。安装版和免安装版共用 `%LOCALAPPDATA%\com.unifan.mioclip\`。只运行信任的扩展。

## 配置与同步边界

- `settings.json` 保存可同步且不含密钥的配置，包括自动划词、剪贴板回退、长按及其时长、工具条偏移、扩展排序、禁用列表、扩展来源、图标、按系统分桶的 `app rules`（`windows`/`macos`/`linux`）、跨平台网址规则 `excluded urls`、语言、点击反馈以及普通扩展参数（非 `path`、非 `secret`）。
- `rules/` 存放从本地 `.miocliprules` 导入的规则包（随备份同步）；`local/rules_cache/` 仅存放线上 URL 订阅缓存。
- `local/locals.json` 保存本机专属与显示配置，包括主题颜色、窗口材质、启动选项、静默启动、快捷键、更新来源和 `path` 类型的扩展参数。备份与恢复完全不触碰该文件。
- `local/secrets.json` 单独保存 `secret` 类型的扩展参数，`local/secret_storage/` 保存扩展通过 `mioclip.storage.secret` 写入的系统加密密钥。导出/上传时勾选“包含扩展密钥”才会分别打包为 `secrets.json` 与 `secret_storage.json`，恢复时包内包含该标志才覆盖或清空本机对应密钥存储（并在目标设备重新加密落盘）。
- `local/` 目录下同时存放 `cloud_sync.json`、`stats.json`、`window_positions.json`、`mioclip.log`、`mioclip-crash.log`、`cache/`、`data/`、`icon-cache/` 和 `rules_cache/`。
- 新字段默认只保存在 `local/locals.json`。需要跨设备共享时，在 `mioclip-runtime/src/settings/mod.rs` 的 `Settings::shared` 中明确登记并补充测试。同步导出调用 `Settings::sync_value()`，不要直接序列化完整运行状态或上传整个配置目录。
- 读取时按照相同的字段归属过滤两个文件。只修改本机偏好时，不重写内容未变的 `settings.json`。

## 扩展操作

- 从扩展中心展开「说明与设置」，修改参数后点击「保存设置」（支持编辑 `secret` 密钥与打开自定义 `settings ui: true` 设置页）。
- 清空搜索后拖动扩展左侧的手柄调整顺序。工具条按当前选区匹配可用动作。已知图标使用嵌入式 SVG，未映射的图标回退到动作名称。
- 点回原窗口空白处或滚动可收起工具条。没有空闲计时器。

## 本地验证

在仓库根目录运行 `nsh check`、`nsh test` 和 `cargo test --workspace`。使用 `nsh run` 启动 MioClip，按当前 Windows 用户的正式配置运行。
