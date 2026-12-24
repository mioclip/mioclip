//! Internationalization translation table (Simplified Chinese / English).

use nsh_core::prelude::{SharedString, global, locale};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct AppLanguage(u8);

pub fn language() -> u8 {
    global::<AppLanguage>().get().0
}

pub fn set_language(lang: u8) {
    global::<AppLanguage>().set(AppLanguage(lang));
}

pub fn english() -> bool {
    let lang = language();
    lang == 2 || (lang == 0 && !locale().as_str().to_ascii_lowercase().starts_with("zh"))
}

pub fn tr<'a>(cn: &'a str, en: &'a str) -> &'a str {
    if english() { en } else { cn }
}

pub fn t_owned(text: &str) -> SharedString {
    SharedString::from(t(text).to_owned())
}

pub fn t(text: &str) -> &str {
    if !english() {
        return text;
    }
    translate_en(text).unwrap_or(text)
}

fn translate_en(key: &str) -> Option<&'static str> {
    Some(match key {
        "发现新版本" => "Update available",
        "概览" => "Overview",
        "扩展中心" => "Extensions",
        "规则管理" => "Rules",
        "常规设置" => "Settings",
        "关于" => "About",
        "正在监听划词" => "Selection active",
        "自动划词已暂停" => "Selection paused",
        "暂停划词" => "Pause",
        "开启划词" => "Enable",
        "监听中" => "Active",
        "已暂停" => "Paused",
        "完全静默" => "Disabled",
        "无感取词" => "Non-invasive",
        "剪贴板增强" => "Clipboard",
        "已存在这条应用规则" => "This app already has a rule.",
        "选中文字后显示工具条" => "Show toolbar on selection",
        "长按输入区" => "Press and hold in text fields",
        "扩展" => "Extensions",
        "划词规则" => "Selection rules",
        "划词与长按" => "Selection and long press",
        "工具条动作" => "Toolbar actions",
        "实时预览工具条样式与顺序。实际弹出的动作随选区内容变化。" => {
            "Preview toolbar style and order. Actions adapt to selection."
        }
        "管理扩展" => "Manage",
        "暂无已启用的工具条动作" => "No active toolbar actions",
        "内置" => "Built-in",
        "本地" => "Local",
        "选择要启用的扩展" => "Choose extensions",
        "搜索名称或扩展 ID" => "Search by name or ID",
        "安装扩展" => "Install extension",
        "应用规则" => "Apps",
        "网址规则" => "Websites",
        "在匹配的网页中暂停划词。使用 *.example.com 包含子域名。" => {
            "Pause on matching websites. Use *.example.com to include subdomains."
        }
        "点击应用名切换静默、无感取词和剪贴板增强模式。" => {
            "Select an app to cycle through disabled, non-invasive and clipboard capture."
        }
        "移除" => "Remove",
        "例如 figma.com" => "e.g. figma.com",
        "例如 notepad.exe" => "e.g. notepad.exe",
        "添加规则" => "Add rule",
        "剪贴板取词回退" => "Clipboard fallback",
        "当 UI 自动化读取失败时，临时借用剪贴板取词。" => {
            "Temporarily use the clipboard if UI Automation cannot read the selection."
        }
        "长按时长" => "Press duration",
        "窗口材质" => "Window material",
        "云母" => "Mica",
        "毛玻璃" => "Acrylic",
        "纯色" => "Solid",
        "没有匹配的扩展" => "No matching extensions",
        "分隔线" => "Divider",
        "内置动作" => "Built-in action",
        "收起" => "Collapse",
        "说明与设置" => "Details and options",
        "已配置（留空保持不变，输入新值覆盖）" => {
            "Configured (leave blank to keep, or enter new value)"
        }
        "输入密钥..." => "Enter secret...",
        "清除" => "Clear",
        "已标记清除，保存设置后生效。" => "Marked to clear; save settings to apply.",
        "保存设置" => "Save",
        "取消更改" => "Cancel",
        "打开链接" => "Open link",
        "搜索" => "Search",
        "剪切" => "Cut",
        "复制" => "Copy",
        "粘贴" => "Paste",
        "大写" => "Uppercase",
        "小写" => "Lowercase",
        "发邮件" => "Send email",
        "搜索引擎" => "Search engine",
        "在默认浏览器中打开网址" => "Open URL in the default browser",
        "使用自选搜索引擎搜索所选文本" => {
            "Search selected text with your chosen engine"
        }
        "剪切所选文本到剪贴板" => "Cut selected text",
        "复制所选文本到剪贴板" => "Copy selected text",
        "粘贴剪贴板文本" => "Paste clipboard text",
        "将选中文本转换为大写" => "Convert to uppercase",
        "将选中文本转换为小写" => "Convert to lowercase",
        "向所选邮箱地址撰写邮件" => "Compose a message to the selected address",
        "外观与语言" => "Appearance and language",
        "显示语言" => "Language",
        "主题模式" => "Appearance",
        "跟随系统" => "System",
        "浅色" => "Light",
        "深色" => "Dark",
        "高亮颜色" => "Accent color",
        "蓝色" => "Blue",
        "石墨灰" => "Graphite",
        "紫色" => "Purple",
        "橙色" => "Orange",
        "绿色" => "Green",
        "工具条偏移" => "Toolbar offset",
        "垂直偏移" => "Vertical offset",
        "水平偏移" => "Horizontal offset",
        "全局快捷键" => "Global shortcut",
        "登录时启动" => "Launch at login",
        "登录 Windows 时自动启动 MioClip。" => "Start MioClip when you sign in to Windows.",
        "登录 macOS 时自动启动 MioClip。" => "Start MioClip when you sign in to macOS.",
        "登录系统时自动启动 MioClip。" => "Start MioClip when you sign in.",
        "系统与快捷键" => "System and shortcuts",
        "应用" => "Apply",
        "保存失败" => "Could not save settings",
        "快捷键已被占用或格式无效" => "Shortcut unavailable or invalid",
        "暂停自动划词时也能唤起工具条。" => {
            "Works even when automatic selection is paused."
        }
        "使用系统设置失败" => "Unable to change the system preference",
        "快捷键尚未启用" => "Shortcut inactive",
        "重置" => "Reset",
        "触发与位置" => "Trigger & Bar",
        "按住鼠标" => "Hold for",
        "毫秒后显示粘贴动作。" => "ms to show Paste.",
        "规则订阅" => "Subscriptions",
        "深度适配" => "Adapter",
        "网址" => "Website",
        "添加订阅" => "Add subscription",
        "全部同步" => "Sync all",
        "官方规则库" => "Official rules",
        "需升级应用" => "Upgrade app",
        "检查应用更新" => "Check for updates",
        "仅长按粘贴" => "Long-press only",
        "划词弹出" => "Selection",
        "长按粘贴" => "Long press",
        "使用统计" => "Statistics",
        "弹出次数" => "Toolbar popups",
        "扩展调用" => "Action runs",
        "暂无扩展使用记录" => "No extensions available",
        "今日统计" => "Today's usage",
        "详细统计" => "Details",
        "今日弹出" => "Popups today",
        "动作执行" => "Actions today",
        "最常使用" => "Top action",
        "暂无" => "None",
        "今天" => "Today",
        "近 7 天" => "7 Days",
        "近 30 天" => "30 Days",
        "近 6 个月" => "6 Months",
        "自动保留近 6 个月" => "6-month auto retention",
        "动作转化率" => "Action rate",
        "日均" => "Avg",
        "趋势分析" => "Activity trend",
        "弹出" => "Popups",
        "调用" => "Actions",
        "扩展使用排行" => "Extension breakdown",
        "触发来源" => "Triggers",
        "快捷键" => "Shortcut",
        "静默启动" => "Silent startup",
        "启动时不打开主窗口，仅在后台托盘运行并显示轻提示。" => {
            "Start in the system tray without opening the main window, showing a brief status banner."
        }
        "启动时检查扩展更新" => "Check extension updates on startup",
        "启动时检测一次已安装扩展的新版本，并在侧边栏与扩展页提示。" => {
            "Check installed extensions once at launch and show a badge when updates are available."
        }
        "已在后台就绪" => "Ready in background",
        "选中文本即刻弹出工具条" => "Select text anywhere to show actions",
        "划词即刻弹出，或按" => "Select text or press",
        "长按输入区即可弹出粘贴" => "Hold in any text field to paste",
        "点击托盘图标打开主界面" => "Click the tray icon to open MioClip",
        "显示主界面" => "Open MioClip",
        "打开扩展中心" => "Open Extensions",
        "退出" => "Quit",
        "浏览" => "Browse",
        "点击反馈" => "Click feedback",
        "工具条大小" => "Toolbar size",
        "界面缩放" => "Interface scale",
        "紧凑" => "Compact",
        "标准" => "Standard",
        "舒适" => "Large",
        "超大" => "Extra Large",
        "按钮提示速度" => "Tooltip speed",
        "快速" => "Fast",
        "普通" => "Normal",
        "慢速" => "Slow",
        "确认胶囊" => "Confirmation pill",
        "关闭" => "Off",
        "查看源码" => "View source",
        "显示上次结果" => "Show Last Result",
        "钉住" => "Pin",
        "独立窗口" => "Detached",
        "置顶窗口" => "Always on top",
        "取消置顶" => "Unpin (keep window)",
        "已置顶" => "Pinned",
        "已取消置顶" => "Unpinned",
        "结果" => "Result",
        "已粘贴" => "Pasted",
        "打开目录" => "Open folder",
        "重新加载" => "Reload",
        "已重新加载" => "Reloaded",
        "外部编辑后点击右上角刷新即可生效" => {
            "Click reload after editing externally to apply"
        }
        "创建副本" => "Duplicate",
        "已创建扩展副本" => "Extension duplicated",
        "复制源码" => "Copy source",
        "复制为 Snippet" => "Copy as Snippet",
        "撤销排序" => "Undo layout",
        "重做排序" => "Redo layout",
        "返回" => "Back",
        "已取消" => "Cancelled",
        "自定义图标" => "Custom icon",
        "恢复默认" => "Reset",
        "纯文字" => "Text",
        "应用图标" => "Apply icon",
        "粘贴内联 SVG（≤ 4 KB）或图标名" => "Paste inline <svg> (≤ 4 KB) or icon name",
        "云端" => "Cloud",
        "云端扩展" => "Cloud extension",
        "本地扩展" => "Local extension",
        "内置扩展" => "Built-in extension",
        "更换图标" => "Change icon",
        "图标库" => "Icons",
        "在线图标" => "Online",
        "文字" => "Text",
        "搜索图标…" => "Search icons…",
        "输入英文关键词搜索 Iconify（如 translate、github、ai）…" => {
            "Search Iconify with English keywords (e.g. translate, github, ai)…"
        }
        "正在搜索 Iconify 图标库…" => "Searching Iconify…",
        "未找到匹配的在线图标，可尝试更简短的英文关键词" => {
            "No matching online icons — try a shorter English keyword"
        }
        "重试" => "Retry",
        "快速试试：" => "Quick tries:",
        "全部" => "All",
        "品牌" => "Brands",
        "自定义显示文字" => "Custom label text",
        "留空则显示扩展名称，或输入简短文字（如 译、AI）" => {
            "Leave blank to show the extension name, or enter short text (e.g. AI)"
        }
        "使用扩展名称" => "Use extension name",
        "工具条实时预览" => "Live toolbar preview",
        "保存" => "Save",
        "取消" => "Cancel",
        "SVG 格式无效或超过 4 KB" => "Invalid SVG or exceeds 4 KB",
        "常用与操作" => "Common & Actions",
        "语言与文本" => "Language & Text",
        "开发与工具" => "Dev & Utilities",
        "媒体与生活" => "Media & Life",
        "点击图标可更换外观" => "Click to customize icon",
        "无匹配图标" => "No matching icons",
        "留空将显示扩展完整名称，建议 1–4 个字符以保持工具条紧凑。" => {
            "Leave blank to show the full title. 1–4 characters work best on the floating bar."
        }
        "更新扩展" => "Update extensions",
        "更新所有云端扩展" => "Update all cloud extensions",
        "全选" => "Select all",
        "反选" => "Invert",
        "更新" => "Update",
        "重新加载本地扩展" => "Reload local extensions",
        "删除扩展" => "Delete extension",
        "确认删除" => "Delete",
        "删除" => "Delete",
        "将移除该扩展的本地文件及全部个人配置，此操作无法撤销。" => {
            "This will remove the extension files and its saved settings. This action cannot be undone."
        }
        "正在删除…" => "Deleting…",
        "已启用" => "Enabled",
        "未启用" => "Disabled",
        "拖动调整工具条顺序" => "Drag to reorder toolbar",
        "暂无已启用的扩展，开启下方开关即可在工具条中使用" => {
            "No enabled extensions yet. Turn on an extension below to show it on the toolbar."
        }
        "常用片段" => "Snippets",
        "片段" => "Snippet",
        "内容" => "Content",
        "外观" => "Icon",
        "备份与同步" => "Backup & Sync",
        "本地备份与恢复" => "Local Backup & Restore",
        "导出或导入包含共享设置、扩展目录、扩展选项、规则与订阅的 .zip 备份包。本机热键、启动项与云同步凭据始终保留在本机。" => {
            "Export or restore a .zip archive containing shared settings, extensions, options, rules, and subscriptions. Local hotkey, startup items, and cloud credentials stay on this device."
        }
        "包含扩展密钥（API Key）" => "Include extension secrets (API keys)",
        "导出时剔除 secret 字段；恢复无密钥备份时会保留本机已有密钥。" => {
            "Omit secret fields on export; restoring a secret-free backup preserves existing local keys."
        }
        "导出备份" => "Export Backup",
        "导入备份" => "Import Backup",
        "打开数据目录" => "Open Data Folder",
        "云端同步" => "Cloud Sync",
        "支持坚果云、Nextcloud、Alist、群晖等 WebDAV，或 AWS S3、Cloudflare R2、MinIO、阿里云 OSS、腾讯云 COS 等对象存储。凭据通过 Windows DPAPI 加密保存于本机，且不会打包进备份。" => {
            "Supports Jianguoyun, Nextcloud, Alist, Synology WebDAV, or AWS S3, Cloudflare R2, MinIO, OSS, and COS. Credentials are encrypted locally with Windows DPAPI and excluded from backups."
        }
        "服务器地址" => "Server URL",
        "远程目录" => "Remote Folder",
        "用户名" => "Username",
        "密码 / 应用专用密码" => "Password / App Password",
        "已保存（留空保持不变）" => "Saved (leave blank to keep)",
        "路径前缀" => "Key Prefix",
        "Path-Style 访问" => "Use Path-Style URLs",
        "MinIO、群晖与部分自建对象存储建议开启；AWS S3 与阿里云 OSS 可按需关闭。" => {
            "Recommended for MinIO and self-hosted stores; disable for virtual-host endpoints."
        }
        "同步扩展密钥（API Key）" => "Sync extension secrets (API keys)",
        "上传时包含扩展配置中的 secret 字段（仅同步至你自己的私有云端）。" => {
            "Include secret option fields when uploading to your own private cloud storage."
        }
        "上传到云端" => "Upload",
        "从云端恢复" => "Restore",
        "测试连接" => "Test",
        "保存配置" => "Save",
        "清空云端" => "Clear Remote",
        "确认恢复备份" => "Confirm Restore",
        "确认恢复" => "Restore",
        "确认清空云端备份" => "Clear Remote Backup",
        "确认清空" => "Clear",
        "将删除云端存储中的 mioclip-sync.zip 文件，不影响本机当前数据。" => {
            "This deletes mioclip-sync.zip from your cloud storage. Local data will not be affected."
        }
        "正在处理…" => "Working…",
        "未同步" => "Never synced",
        "上次同步" => "Last sync",
        "云端文件" => "Remote file",
        "已包含密钥" => "Includes secrets",
        "不含密钥（保留本机密钥）" => "No secrets (keeps local keys)",
        "规则" => "Rules",
        "订阅" => "Subscriptions",
        "来源" => "Source",
        "导出时间" => "Exported",
        "来源设备" => "Device",
        "包体积" => "Size",
        "恢复将覆盖共享设置、扩展目录、扩展选项、应用/网站规则与规则订阅，但保留本机热键、启动项与云端凭据。" => {
            "Restoring replaces shared settings, extensions, options, rules, and subscriptions while keeping this device's hotkey, startup settings, and cloud credentials."
        }
        "常规" => "General",
        "服务端点" => "Endpoint",
        "区域" => "Region",
        "存储桶" => "Bucket",
        "配置已保存" => "Configuration saved",
        "已安装" => "Installed",
        "发现扩展" => "Discover",
        "搜索商店扩展、简介或作者" => {
            "Search store extensions, descriptions, or authors"
        }
        "刷新商店索引" => "Refresh store index",
        "在网页浏览" => "Open in browser",
        "网页版" => "Web",
        "作者精选" => "Editor's Picks",
        "翻译与词典" => "Translation",
        "搜索与 AI" => "Search & AI",
        "文本处理" => "Text Tools",
        "开发工具" => "Developer",
        "购物与生活" => "Lifestyle",
        "精选" => "Featured",
        "安装" => "Install",
        "安装中…" => "Installing…",
        "正在加载扩展商店…" => "Loading extension store…",
        "没有匹配的商店扩展" => "No matching store extensions",
        "最大显示数量" => "Max toolbar items",
        "不限制" => "Unlimited",
        "6 个" => "6",
        "8 个" => "8",
        "10 个" => "10",
        "12 个" => "12",
        "15 个" => "15",
        "20 个" => "20",
        "更多" => "More",
        "生效应用" => "Active apps",
        "仅限以下" => "Only in",
        "排除以下" => "Hide in",
        "选择运行中" => "Running apps",
        "添加" => "Add",
        "添加至少一个应用后生效" => "Add at least one app to take effect",
        "暂无运行中的可见应用" => "No visible running apps",
        "例如 code.exe" => "e.g. code.exe",
        "诊断日志" => "Diagnostic Log",
        "记录本会话内的扩展运行与错误信息（单文件上限 5 MiB，每次启动自动重置）。" => {
            "Records extension runs and errors for this session (5 MiB cap, reset on launch)."
        }
        "默认仅记录警告与错误（单文件上限 5 MiB，每次启动自动重置），可在日志窗口开启详细日志。" => {
            "Logs warnings and errors by default (5 MiB cap, reset on launch). Toggle verbose logging in the viewer."
        }
        "详细日志" => "Verbose",
        "开启后记录 Info/Debug、console.log、脚本 stderr 与耗时；关闭时仅记录警告与错误" => {
            "Record Info/Debug, console.log, script stderr, and timings; otherwise warnings and errors only"
        }
        "商店源" => "Sources",
        "全部源" => "All sources",
        "官方源" => "Official",
        "管理扩展商店源" => "Manage Store Sources",
        "官方源始终启用；自定义源支持 HTTPS 或本地 127.0.0.1 / localhost 调试地址。" => {
            "Official source stays enabled. Custom sources allow HTTPS or local 127.0.0.1 / localhost."
        }
        "MioClip 官方源" => "MioClip Official",
        "官方" => "Official",
        "第三方" => "3rd party",
        "个扩展" => "extensions",
        "已停用" => "Disabled",
        "加载失败" => "Failed",
        "编辑" => "Edit",
        "编辑自定义源" => "Edit custom source",
        "添加自定义源" => "Add custom source",
        "源名称，例如：团队扩展源" => "Source name, e.g. Team Store",
        "https://example.com/index.json 或 http://127.0.0.1:8080/index.json" => {
            "https://example.com/index.json or http://127.0.0.1:8080/index.json"
        }
        "测试中…" => "Testing…",
        "取消编辑" => "Cancel",
        "查看日志" => "View log",
        "打开文件" => "Open file",
        "运行日志" => "Run logs",
        "来源筛选" => "Source filter",
        "全部来源" => "All sources",
        "有扩展可更新" => "Extension updates available",
        "更新全部" => "Update all",
        "前往商店" => "Open Store",
        "忽略提示" => "Dismiss",
        "系统核心" => "System core",
        "搜索来源或扩展…" => "Search sources or extensions…",
        "未找到匹配来源" => "No matching sources",
        "加载更早日志" => "Load earlier entries",
        "警告+" => "Warn+",
        "仅错误" => "Errors",
        "搜索关键词…" => "Filter logs…",
        "暂无日志记录" => "No diagnostic logs yet",
        "清空" => "Clear",
        "刷新" => "Refresh",
        "需要辅助功能权限才能划词" => "Accessibility permission required",
        "授权后即可在任意应用中选中文字弹出工具条，开启后会自动生效。" => {
            "Allow MioClip in System Settings to detect text selections. Takes effect automatically once enabled."
        }
        "前往授权" => "Open Settings",
        _ => return None,
    })
}
