//! Vector icons (`nsh::svg`), custom inline SVG validation, and animated sidebar `nav_icon` (`canvas`).

mod nav_icon;
mod svg;

pub use nav_icon::{NavGlyph, nav_icon};
pub use svg::{
    MAX_INLINE_SVG_BYTES, count_svg_primitives, is_inline_svg, svg_icon, valid_inline_svg,
};

use std::fmt::Write as _;

use nsh_core::{element::ImageSrc, prelude::*};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    Gauge,
    Sliders,
    AppWindow,
    Filter,
    Activity,
    Settings,
    Play,
    Pause,
    Plus,
    Minus,
    Search,
    ChevronDown,
    ChevronRight,
    ChevronLeft,
    ChevronUp,
    Check,
    X,
    Trash,
    Copy,
    Clock,
    Shield,
    ShieldAlert,
    Lock,
    Unlock,
    ArrowDown,
    ArrowUp,
    GitBranch,
    Code,
    Layers,
    MoreHorizontal,
    Zap,
    WifiOff,
    RotateCcw,
    RotateCw,
    Folder,
    FolderPlus,
    File,
    AlertCircle,
    Grip,
    Info,
    Globe,
    Edit,
    ExternalLink,
    BarChart,
    Paste,
    Link,
    Mail,
    Translate,
    Scissors,
    Terminal,
    Calculator,
    Github,
    Sparkles,
    Bookmark,
    BookOpen,
    MapPin,
    Pin,
    ShoppingBag,
    Film,
    Music,
    Volume2,
    Hash,
    Type,
    ListOrdered,
    FileText,
    CheckSquare,
    Camera,
    Cloud,
    CloudDownload,
    Package,
    DollarSign,
    Calendar,
    Share2,
    Star,
    Wand,
    Braces,
    Key,
    SeparatorVertical,
    Download,
    Upload,
    Heart,
    Flag,
    Tag,
    Bell,
    AlignLeft,
    Quote,
    MessageSquare,
    Send,
    AtSign,
    Phone,
    Mic,
    Headphones,
    Bug,
    Cpu,
    Database,
    Server,
    Wrench,
    Eye,
    QrCode,
    Box,
    Archive,
    Clipboard,
    Image,
    Video,
    Compass,
    Sun,
    Moon,
    CreditCard,
    Flame,
    Rocket,
    Coffee,
    Lightbulb,
    Briefcase,
    Home,
    User,
    Users,
    Palette,
    Pencil,
    Atom,
    Dna,
    GraduationCap,
    Shuffle,
    ArrowUpDown,
    Unlink,
    Sigma,
    Percent,
    Eraser,
    Award,
    Leaf,
    Newspaper,
}

impl IconName {
    pub const fn camel_name(self) -> &'static str {
        match self {
            Self::Gauge => "gauge",
            Self::Sliders => "sliders",
            Self::AppWindow => "appWindow",
            Self::Filter => "filter",
            Self::Activity => "activity",
            Self::Settings => "settings",
            Self::Play => "play",
            Self::Pause => "pause",
            Self::Plus => "plus",
            Self::Minus => "minus",
            Self::Search => "search",
            Self::ChevronDown => "chevronDown",
            Self::ChevronRight => "chevronRight",
            Self::ChevronLeft => "chevronLeft",
            Self::ChevronUp => "chevronUp",
            Self::Check => "check",
            Self::X => "x",
            Self::Trash => "trash",
            Self::Copy => "copy",
            Self::Clock => "clock",
            Self::Shield => "shield",
            Self::ShieldAlert => "shieldAlert",
            Self::Lock => "lock",
            Self::Unlock => "unlock",
            Self::ArrowDown => "arrowDown",
            Self::ArrowUp => "arrowUp",
            Self::GitBranch => "gitBranch",
            Self::Code => "code",
            Self::Layers => "layers",
            Self::MoreHorizontal => "moreHorizontal",
            Self::Zap => "zap",
            Self::WifiOff => "wifiOff",
            Self::RotateCcw => "rotateCcw",
            Self::RotateCw => "rotateCw",
            Self::Folder => "folder",
            Self::FolderPlus => "folderPlus",
            Self::File => "file",
            Self::AlertCircle => "alertCircle",
            Self::Grip => "grip",
            Self::Info => "info",
            Self::Globe => "globe",
            Self::Edit => "edit",
            Self::ExternalLink => "externalLink",
            Self::BarChart => "barChart",
            Self::Paste => "paste",
            Self::Link => "link",
            Self::Mail => "mail",
            Self::Translate => "translate",
            Self::Scissors => "scissors",
            Self::Terminal => "terminal",
            Self::Calculator => "calculator",
            Self::Github => "github",
            Self::Sparkles => "sparkles",
            Self::Bookmark => "bookmark",
            Self::BookOpen => "bookOpen",
            Self::MapPin => "mapPin",
            Self::Pin => "pin",
            Self::ShoppingBag => "shoppingBag",
            Self::Film => "film",
            Self::Music => "music",
            Self::Volume2 => "volume2",
            Self::Hash => "hash",
            Self::Type => "type",
            Self::ListOrdered => "listOrdered",
            Self::FileText => "fileText",
            Self::CheckSquare => "checkSquare",
            Self::Camera => "camera",
            Self::Cloud => "cloud",
            Self::CloudDownload => "cloudDownload",
            Self::Package => "package",
            Self::DollarSign => "dollarSign",
            Self::Calendar => "calendar",
            Self::Share2 => "share2",
            Self::Star => "star",
            Self::Wand => "wand",
            Self::Braces => "braces",
            Self::Key => "key",
            Self::SeparatorVertical => "separatorVertical",
            Self::Download => "download",
            Self::Upload => "upload",
            Self::Heart => "heart",
            Self::Flag => "flag",
            Self::Tag => "tag",
            Self::Bell => "bell",
            Self::AlignLeft => "alignLeft",
            Self::Quote => "quote",
            Self::MessageSquare => "messageSquare",
            Self::Send => "send",
            Self::AtSign => "atSign",
            Self::Phone => "phone",
            Self::Mic => "mic",
            Self::Headphones => "headphones",
            Self::Bug => "bug",
            Self::Cpu => "cpu",
            Self::Database => "database",
            Self::Server => "server",
            Self::Wrench => "wrench",
            Self::Eye => "eye",
            Self::QrCode => "qrCode",
            Self::Box => "box",
            Self::Archive => "archive",
            Self::Clipboard => "clipboard",
            Self::Image => "image",
            Self::Video => "video",
            Self::Compass => "compass",
            Self::Sun => "sun",
            Self::Moon => "moon",
            Self::CreditCard => "creditCard",
            Self::Flame => "flame",
            Self::Rocket => "rocket",
            Self::Coffee => "coffee",
            Self::Lightbulb => "lightbulb",
            Self::Briefcase => "briefcase",
            Self::Home => "home",
            Self::User => "user",
            Self::Users => "users",
            Self::Palette => "palette",
            Self::Pencil => "pencil",
            Self::Atom => "atom",
            Self::Dna => "dna",
            Self::GraduationCap => "graduationCap",
            Self::Shuffle => "shuffle",
            Self::ArrowUpDown => "arrowUpDown",
            Self::Unlink => "unlink",
            Self::Sigma => "sigma",
            Self::Percent => "percent",
            Self::Eraser => "eraser",
            Self::Award => "award",
            Self::Leaf => "leaf",
            Self::Newspaper => "newspaper",
        }
    }

    pub fn kebab_name(self) -> String {
        let mut out = String::new();
        for ch in self.camel_name().chars() {
            if ch.is_ascii_uppercase() {
                out.push('-');
                out.push(ch.to_ascii_lowercase());
            } else {
                out.push(ch);
            }
        }
        out
    }

    pub const fn keywords(self) -> &'static str {
        match self {
            Self::Search => "搜索 查找 find",
            Self::Copy => "复制 拷贝",
            Self::Paste => "粘贴",
            Self::Scissors => "剪切 剪刀 cut",
            Self::Link => "链接 网址 url",
            Self::ExternalLink => "打开 外链 browser",
            Self::Share2 => "分享 转发 share",
            Self::Download => "下载 保存",
            Self::Upload => "上传 导入",
            Self::RotateCcw => "刷新 重置 更新 undo",
            Self::RotateCw => "重做 redo",
            Self::Check => "完成 勾选 确认",
            Self::CheckSquare => "待办 任务 清单 todo",
            Self::Plus => "添加 新增",
            Self::Minus => "减 减少 缩放",
            Self::Trash => "删除 清空 移除",
            Self::Edit => "编辑 修改",
            Self::Pencil => "笔记 书写 编辑",
            Self::Wand => "魔法 自动 转换",
            Self::Sparkles => "AI 智能 润色 总结",
            Self::Zap => "闪电 快捷 运行",
            Self::Star => "收藏 星标 推荐",
            Self::Heart => "喜欢 收藏 点赞",
            Self::Bookmark => "书签 稍后阅读",
            Self::MapPin => "地图 定位 坐标",
            Self::Pin => "钉住 置顶 固定 pin",
            Self::Flag => "标记 旗帜",
            Self::Tag => "标签 分类",
            Self::Bell => "提醒 通知",
            Self::Sliders => "参数 设置 调节",
            Self::Settings => "设置 配置",
            Self::Filter => "过滤 筛选",
            Self::Translate => "翻译 语言 language",
            Self::Globe => "网页 浏览器 国际 web",
            Self::Type => "文字 字体 大小写",
            Self::AlignLeft => "段落 排版 文本",
            Self::ListOrdered => "列表 排序 编号",
            Self::Quote => "引用 摘录",
            Self::BookOpen => "阅读 词典 文档 wiki",
            Self::FileText => "文档 笔记 markdown",
            Self::MessageSquare => "聊天 对话 评论 ai",
            Self::Mail => "邮件 邮箱 email",
            Self::Send => "发送 提交",
            Self::AtSign => "邮箱 提及",
            Self::Phone => "电话 拨号",
            Self::Volume2 => "朗读 语音 发音",
            Self::Mic => "录音 语音",
            Self::Headphones => "音频 播客 听",
            Self::Code => "代码 编程 dev",
            Self::Terminal => "终端 命令行 shell",
            Self::Braces => "json 格式化 代码",
            Self::Hash => "正则 哈希 标签",
            Self::GitBranch => "git 分支 版本",
            Self::Github => "github 开源 仓库",
            Self::Bug => "调试 bug 问题",
            Self::Cpu => "芯片 系统 硬件",
            Self::Database => "数据库 sql",
            Self::Server => "服务器 主机",
            Self::Wrench => "工具 修复 维护",
            Self::Calculator => "计算 数学",
            Self::Key => "密钥 编码 解码",
            Self::Lock => "加密 锁定 隐私",
            Self::Unlock => "解密 解锁",
            Self::Shield => "安全 规则 防护",
            Self::Eye => "查看 预览 显示",
            Self::QrCode => "二维码 扫码",
            Self::Layers => "层级 扩展 市场",
            Self::Package => "扩展 包 插件",
            Self::Box => "盒子 容器",
            Self::Folder => "文件夹 目录",
            Self::FolderPlus => "新建文件夹 文件夹 目录 folder plus",
            Self::File => "文件",
            Self::Archive => "归档 压缩包",
            Self::Clipboard => "剪贴板",
            Self::Camera => "截图 ocr 相机",
            Self::Image => "图片 图像",
            Self::Film => "电影 影视 视频",
            Self::Video => "视频 录像",
            Self::Music => "音乐 歌曲",
            Self::Play => "播放 运行",
            Self::Clock => "历史 时间 存档",
            Self::Calendar => "日历 日期",
            Self::Compass => "导航 探索 发现",
            Self::Sun => "浅色 晴天 日间",
            Self::Moon => "深色 夜间",
            Self::Cloud => "云端 同步",
            Self::ShoppingBag => "购物 电商 商品",
            Self::CreditCard => "支付 信用卡",
            Self::DollarSign => "货币 汇率 价格",
            Self::Flame => "热门 趋势",
            Self::Rocket => "启动 加速 发布",
            Self::Coffee => "休息 咖啡",
            Self::Lightbulb => "灵感 提示 想法",
            Self::Briefcase => "办公 工作 效率",
            Self::Home => "主页 首页",
            Self::User => "用户 账号 个人",
            Self::Users => "团队 协作",
            Self::Palette => "图标 外观 配色",
            Self::Atom => "科学 论文 物理 arxiv wolfram",
            Self::Dna => "生物 医学 基因 pubmed",
            Self::GraduationCap => "学术 教育 毕业 论文 scholar",
            Self::Shuffle => "打乱 随机 洗牌 shuffle",
            Self::ArrowUpDown => "排序 反转 升降 reverse sort",
            Self::Unlink => "清理 断开 取消链接 clean",
            Self::Sigma => "求和 数学 统计 sum",
            Self::Percent => "百分比 编码 折扣 url encode",
            Self::Eraser => "清除 擦除 去空格 纯文本",
            Self::Award => "认证 学术 doi 奖章",
            Self::Leaf => "环保 自然 生态 ecosia",
            Self::Newspaper => "新闻 文章 资讯 medium",
            _ => "",
        }
    }
}

pub struct IconCategory {
    pub id: &'static str,
    pub zh: &'static str,
    pub en: &'static str,
    pub icons: &'static [IconName],
}

pub const ICON_CATEGORIES: &[IconCategory] = &[
    IconCategory {
        id: "common",
        zh: "常用与操作",
        en: "Common & Actions",
        icons: &[
            IconName::Search,
            IconName::Copy,
            IconName::Paste,
            IconName::Scissors,
            IconName::Link,
            IconName::ExternalLink,
            IconName::Share2,
            IconName::Download,
            IconName::Upload,
            IconName::RotateCcw,
            IconName::Check,
            IconName::CheckSquare,
            IconName::Plus,
            IconName::Trash,
            IconName::Edit,
            IconName::Pencil,
            IconName::Eraser,
            IconName::Wand,
            IconName::Sparkles,
            IconName::Zap,
            IconName::Star,
            IconName::Heart,
            IconName::Bookmark,
            IconName::MapPin,
            IconName::Pin,
            IconName::Flag,
            IconName::Tag,
            IconName::Bell,
            IconName::Sliders,
            IconName::Settings,
            IconName::Filter,
            IconName::Shuffle,
            IconName::ArrowUpDown,
            IconName::Unlink,
        ],
    },
    IconCategory {
        id: "language",
        zh: "语言与文本",
        en: "Language & Text",
        icons: &[
            IconName::Translate,
            IconName::Globe,
            IconName::Type,
            IconName::AlignLeft,
            IconName::ListOrdered,
            IconName::Quote,
            IconName::BookOpen,
            IconName::GraduationCap,
            IconName::Newspaper,
            IconName::Award,
            IconName::FileText,
            IconName::MessageSquare,
            IconName::Mail,
            IconName::Send,
            IconName::AtSign,
            IconName::Phone,
            IconName::Volume2,
            IconName::Mic,
            IconName::Headphones,
        ],
    },
    IconCategory {
        id: "dev",
        zh: "开发与工具",
        en: "Dev & Utilities",
        icons: &[
            IconName::Code,
            IconName::Terminal,
            IconName::Braces,
            IconName::Hash,
            IconName::GitBranch,
            IconName::Github,
            IconName::Bug,
            IconName::Cpu,
            IconName::Database,
            IconName::Server,
            IconName::Wrench,
            IconName::Calculator,
            IconName::Sigma,
            IconName::Percent,
            IconName::Atom,
            IconName::Dna,
            IconName::Key,
            IconName::Lock,
            IconName::Unlock,
            IconName::Shield,
            IconName::Eye,
            IconName::QrCode,
            IconName::Layers,
            IconName::Package,
            IconName::Box,
            IconName::Folder,
            IconName::FolderPlus,
            IconName::File,
            IconName::Archive,
            IconName::Clipboard,
        ],
    },
    IconCategory {
        id: "media",
        zh: "媒体与生活",
        en: "Media & Life",
        icons: &[
            IconName::Camera,
            IconName::Image,
            IconName::Film,
            IconName::Video,
            IconName::Music,
            IconName::Play,
            IconName::Clock,
            IconName::Calendar,
            IconName::Compass,
            IconName::Sun,
            IconName::Moon,
            IconName::Cloud,
            IconName::Leaf,
            IconName::ShoppingBag,
            IconName::CreditCard,
            IconName::DollarSign,
            IconName::Flame,
            IconName::Rocket,
            IconName::Coffee,
            IconName::Lightbulb,
            IconName::Briefcase,
            IconName::Home,
            IconName::User,
            IconName::Users,
            IconName::Palette,
        ],
    },
];

fn icon_body(name: IconName) -> &'static str {
    match name {
        IconName::Gauge => {
            r##"<path d="M12 14l4-4"/><path d="M3.34 19a10 10 0 1 1 17.32 0"/><circle cx="12" cy="14" r="1.5" fill="currentColor" stroke="none"/>"##
        }
        IconName::Sliders => {
            r##"<path d="M4 21v-7"/><path d="M4 10V3"/><path d="M12 21v-9"/><path d="M12 8V3"/><path d="M20 21v-5"/><path d="M20 12V3"/><path d="M2 14h4"/><path d="M10 8h4"/><path d="M18 16h4"/>"##
        }
        IconName::AppWindow => {
            r##"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M3 9h18"/><circle cx="6.5" cy="6.5" r="0.8" fill="currentColor" stroke="none"/><circle cx="9.5" cy="6.5" r="0.8" fill="currentColor" stroke="none"/>"##
        }
        IconName::Filter => r##"<path d="M22 3H2l8 9.46V19l4 2v-8.54L22 3z"/>"##,
        IconName::Activity => r##"<path d="M22 12h-4l-3 9L9 3l-3 9H2"/>"##,
        IconName::Settings => {
            r##"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.08a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.08a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>"##
        }
        IconName::Play => r##"<path d="M7 5l12 7-12 7V5z" fill="currentColor" stroke="none"/>"##,
        IconName::Pause => {
            r##"<rect x="6" y="5" width="4" height="14" rx="1" fill="currentColor" stroke="none"/><rect x="14" y="5" width="4" height="14" rx="1" fill="currentColor" stroke="none"/>"##
        }
        IconName::Plus => r##"<path d="M12 5v14"/><path d="M5 12h14"/>"##,
        IconName::Minus => r##"<path d="M5 12h14"/>"##,
        IconName::Search => r##"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>"##,
        IconName::ChevronDown => r##"<path d="m6 9 6 6 6-6"/>"##,
        IconName::ChevronRight => r##"<path d="m9 6 6 6-6 6"/>"##,
        IconName::ChevronLeft => r##"<path d="m15 18-6-6 6-6"/>"##,
        IconName::ChevronUp => r##"<path d="m18 15-6-6-6 6"/>"##,
        IconName::Check => r##"<path d="m5 12 4.5 4.5L19 7"/>"##,
        IconName::X => r##"<path d="m18 6-12 12"/><path d="m6 6 12 12"/>"##,
        IconName::Trash => {
            r##"<path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/>"##
        }
        IconName::Copy => {
            r##"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"##
        }
        IconName::Clock => r##"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"##,
        IconName::Shield => r##"<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/>"##,
        IconName::ShieldAlert => {
            r##"<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/><path d="M12 8v4"/><circle cx="12" cy="16" r="0.9" fill="currentColor" stroke="none"/>"##
        }
        IconName::Lock => {
            r##"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>"##
        }
        IconName::Unlock => {
            r##"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 7.6-1.7"/>"##
        }
        IconName::ArrowDown => r##"<path d="M12 5v14"/><path d="m18 13-6 6-6-6"/>"##,
        IconName::ArrowUp => r##"<path d="M12 19V5"/><path d="m6 11 6-6 6 6"/>"##,
        IconName::GitBranch => {
            r##"<path d="M6 3v12"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"##
        }
        IconName::Code => r##"<path d="m16 18 6-6-6-6"/><path d="m8 6-6 6 6 6"/>"##,
        IconName::Layers => {
            r##"<path d="M12 3l9 4.5-9 4.5-9-4.5Z"/><path d="M3 12l9 4.5 9-4.5"/><path d="M3 16.5L12 21l9-4.5"/>"##
        }
        IconName::MoreHorizontal => {
            r##"<circle cx="6" cy="12" r="1.4" fill="currentColor" stroke="none"/><circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none"/><circle cx="18" cy="12" r="1.4" fill="currentColor" stroke="none"/>"##
        }
        IconName::Zap => r##"<path d="M13 2 3 14h9l-1 8 10-12h-9l1-8z"/>"##,
        IconName::WifiOff => {
            r##"<path d="M2 2l20 20"/><path d="M8.5 16.5a5 5 0 0 1 7 0"/><path d="M5 12.859a10 10 0 0 1 5.17-2.69"/><path d="M19 12.859a10 10 0 0 0-2.007-1.523"/><circle cx="12" cy="20" r="1" fill="currentColor" stroke="none"/>"##
        }
        IconName::RotateCcw => r##"<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/>"##,
        IconName::RotateCw => r##"<path d="M21 12a9 9 0 1 1-3-6.7L21 8"/><path d="M21 3v5h-5"/>"##,
        IconName::Folder => {
            r##"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"##
        }
        IconName::FolderPlus => {
            r##"<path d="M12 10v6"/><path d="M9 13h6"/><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"##
        }
        IconName::File => {
            r##"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/>"##
        }
        IconName::Grip => {
            r##"<circle cx="9" cy="6" r="1.35" fill="currentColor" stroke="none"/><circle cx="15" cy="6" r="1.35" fill="currentColor" stroke="none"/><circle cx="9" cy="12" r="1.35" fill="currentColor" stroke="none"/><circle cx="15" cy="12" r="1.35" fill="currentColor" stroke="none"/><circle cx="9" cy="18" r="1.35" fill="currentColor" stroke="none"/><circle cx="15" cy="18" r="1.35" fill="currentColor" stroke="none"/>"##
        }
        IconName::AlertCircle => {
            r##"<circle cx="12" cy="12" r="9"/><path d="M12 7v6"/><circle cx="12" cy="16" r="0.9" fill="currentColor" stroke="none"/>"##
        }
        IconName::Info => {
            r##"<circle cx="12" cy="12" r="9"/><path d="M12 16v-4"/><circle cx="12" cy="8" r="0.9" fill="currentColor" stroke="none"/>"##
        }
        IconName::Globe => {
            r##"<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a14 14 0 0 1 0 18"/><path d="M12 3a14 14 0 0 0 0 18"/>"##
        }
        IconName::Link => {
            r##"<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a15 15 0 0 1 0 18"/><path d="M12 3a15 15 0 0 0 0 18"/>"##
        }
        IconName::Edit => {
            r##"<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/>"##
        }
        IconName::ExternalLink => {
            r##"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"##
        }
        IconName::BarChart => r##"<path d="M6 20v-6"/><path d="M12 20V5"/><path d="M18 20v-10"/>"##,
        IconName::Paste => {
            r##"<path d="M15 2H9a1 1 0 0 0-1 1v2a1 1 0 0 0 1 1h6a1 1 0 0 0 1-1V3a1 1 0 0 0-1-1z"/><path d="M18 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/><path d="m10.5 12.5-2 2 2 2"/><path d="m14 14.5 2.5 2.5-4 4"/>"##
        }
        IconName::Mail => {
            r##"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="m3 7 9 6 9-6"/>"##
        }
        IconName::Translate => {
            r##"<path d="m5 8 6 6"/><path d="m4 14 6-6 2-3"/><path d="M2 5h12"/><path d="M7 2h1"/><path d="m22 22-5-10-5 10"/><path d="M14 18h6"/>"##
        }
        IconName::Scissors => {
            r##"<circle cx="6" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M20 4 8.12 15.88"/><path d="M14.47 14.48 20 20"/><path d="M8.12 8.12 12 12"/>"##
        }
        IconName::Terminal => r##"<path d="M4 17l6-6-6-6"/><path d="M12 19h8"/>"##,
        IconName::Calculator => {
            r##"<rect x="4" y="2" width="16" height="20" rx="2"/><path d="M8 6h8"/><path d="M16 14v4"/><circle cx="8" cy="10" r="0.9" fill="currentColor" stroke="none"/><circle cx="12" cy="10" r="0.9" fill="currentColor" stroke="none"/><circle cx="16" cy="10" r="0.9" fill="currentColor" stroke="none"/><circle cx="8" cy="14" r="0.9" fill="currentColor" stroke="none"/><circle cx="12" cy="14" r="0.9" fill="currentColor" stroke="none"/><circle cx="8" cy="18" r="0.9" fill="currentColor" stroke="none"/><circle cx="12" cy="18" r="0.9" fill="currentColor" stroke="none"/>"##
        }
        IconName::Github => {
            r##"<path d="M10.226 17.284c-2.965-.36-5.054-2.493-5.054-5.256 0-1.123.404-2.336 1.078-3.144-.292-.741-.247-2.314.09-2.965.898-.112 2.111.36 2.83 1.01.853-.269 1.752-.404 2.853-.404 1.1 0 1.999.135 2.807.382.696-.629 1.932-1.1 2.83-.988.315.606.36 2.179.067 2.942.72.854 1.101 2 1.101 3.167 0 2.763-2.089 4.852-5.098 5.234.763.494 1.28 1.572 1.28 2.807v2.336c0 .674.561 1.056 1.235.786 4.066-1.55 7.255-5.615 7.255-10.646C23.5 6.188 18.334 1 11.978 1 5.62 1 .5 6.188.5 12.545c0 4.986 3.167 9.12 7.435 10.669.606.225 1.19-.18 1.19-.786V20.63a2.9 2.9 0 0 1-1.078.224c-1.483 0-2.359-.808-2.987-2.313-.247-.607-.517-.966-1.034-1.033-.27-.023-.359-.135-.359-.27 0-.27.45-.471.898-.471.652 0 1.213.404 1.797 1.235.45.651.921.943 1.483.943.561 0 .92-.202 1.437-.719.382-.381.674-.718.944-.943" fill="currentColor" stroke="none"/>"##
        }
        IconName::Sparkles => {
            r##"<path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/><path d="M20 3v4"/><path d="M22 5h-4"/>"##
        }
        IconName::Bookmark => {
            r##"<path d="m19 21-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z"/>"##
        }
        IconName::BookOpen => {
            r##"<path d="M12 7v14"/><path d="M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z"/>"##
        }
        IconName::MapPin => {
            r##"<path d="M20 10c0 4.993-5.539 10.193-7.399 11.799a1 1 0 0 1-1.202 0C9.539 20.193 4 14.993 4 10a8 8 0 0 1 16 0"/><circle cx="12" cy="10" r="3"/>"##
        }
        IconName::Pin => {
            r##"<path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>"##
        }
        IconName::ShoppingBag => {
            r##"<path d="M6 2 3 6v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V6l-3-4Z"/><path d="M3 6h18"/><path d="M16 10a4 4 0 0 1-8 0"/>"##
        }
        IconName::Film => {
            r##"<rect x="2" y="2" width="20" height="20" rx="2.18"/><path d="M7 2v20"/><path d="M17 2v20"/><path d="M2 12h20"/><path d="M2 7h5"/><path d="M2 17h5"/><path d="M17 17h5"/><path d="M17 7h5"/>"##
        }
        IconName::Music => {
            r##"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"##
        }
        IconName::Volume2 => {
            r##"<path d="M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>"##
        }
        IconName::Hash => {
            r##"<path d="M4 9h16"/><path d="M4 15h16"/><path d="M10 3 8 21"/><path d="M16 3l-2 18"/>"##
        }
        IconName::Type => r##"<path d="M4 7V4h16v3"/><path d="M9 20h6"/><path d="M12 4v16"/>"##,
        IconName::ListOrdered => {
            r##"<path d="M10 6h11"/><path d="M10 12h11"/><path d="M10 18h11"/><path d="M4 6h1v4"/><path d="M4 10h2"/><path d="M6 18H4c0-1 2-2 2-3s-1-1.5-2-1"/>"##
        }
        IconName::FileText => {
            r##"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"##
        }
        IconName::CheckSquare => {
            r##"<path d="m9 11 3 3L22 4"/><path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11"/>"##
        }
        IconName::Camera => {
            r##"<path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3l-2.5-3z"/><circle cx="12" cy="13" r="3"/>"##
        }
        IconName::Cloud => r##"<path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/>"##,
        IconName::CloudDownload => {
            r##"<path d="M12 13v8l-4-4"/><path d="m12 21 4-4"/><path d="M4.393 15.269A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.436 8.284"/>"##
        }
        IconName::Package => {
            r##"<path d="M11 21.73a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73z"/><path d="M12 22V12"/><path d="m3.3 7 8.7 5 8.7-5"/>"##
        }
        IconName::DollarSign => {
            r##"<path d="M12 2v20"/><path d="M17 5H9.5a3.5 3.5 0 0 0 0 7h5a3.5 3.5 0 0 1 0 7H6"/>"##
        }
        IconName::Calendar => {
            r##"<path d="M8 2v4"/><path d="M16 2v4"/><rect x="3" y="4" width="18" height="18" rx="2"/><path d="M3 10h18"/>"##
        }
        IconName::Share2 => {
            r##"<circle cx="18" cy="5" r="3"/><circle cx="6" cy="12" r="3"/><circle cx="18" cy="19" r="3"/><path d="m8.59 13.51 6.83 3.98"/><path d="m15.41 6.51-6.82 3.98"/>"##
        }
        IconName::Star => {
            r##"<path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z"/>"##
        }
        IconName::Wand => {
            r##"<path d="m21.64 3.64-1.28-1.28a1.21 1.21 0 0 0-1.72 0L2.36 18.64a1.21 1.21 0 0 0 0 1.72l1.28 1.28a1.2 1.2 0 0 0 1.72 0L21.64 5.36a1.2 1.2 0 0 0 0-1.72"/><path d="m14 7 3 3"/><path d="M5 6v4"/><path d="M19 14v4"/><path d="M10 2v2"/><path d="M7 8H3"/><path d="M21 16h-4"/><path d="M11 3H9"/>"##
        }
        IconName::Braces => {
            r##"<path d="M8 3H7a2 2 0 0 0-2 2v5a2 2 0 0 1-2 2 2 2 0 0 1 2 2v5c0 1.1.9 2 2 2h1"/><path d="M16 21h1a2 2 0 0 0 2-2v-5c0-1.1.9-2 2-2a2 2 0 0 1-2-2V5a2 2 0 0 0-2-2h-1"/>"##
        }
        IconName::Key => {
            r##"<path d="m15.5 7.5 2.3 2.3a1 1 0 0 0 1.4 0l2.1-2.1a1 1 0 0 0 0-1.4L19 4"/><path d="m21 2-9.6 9.6"/><circle cx="7.5" cy="15.5" r="5.5"/>"##
        }
        IconName::SeparatorVertical => {
            r##"<path d="M12 4v16"/><path d="m8 9-3 3 3 3"/><path d="m16 9 3 3-3 3"/>"##
        }
        IconName::Download => {
            r##"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="M7 10l5 5 5-5"/><path d="M12 15V3"/>"##
        }
        IconName::Upload => {
            r##"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="M17 8l-5-5-5 5"/><path d="M12 3v12"/>"##
        }
        IconName::Heart => {
            r##"<path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/>"##
        }
        IconName::Flag => {
            r##"<path d="M4 15s1-1 4-1 5 2 8 2 4-1 4-1V3s-1 1-4 1-5-2-8-2-4 1-4 1z"/><path d="M4 22v-7"/>"##
        }
        IconName::Tag => {
            r##"<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r="0.75" fill="currentColor" stroke="none"/>"##
        }
        IconName::Bell => {
            r##"<path d="M10.268 21a2 2 0 0 0 3.464 0"/><path d="M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326"/>"##
        }
        IconName::AlignLeft => r##"<path d="M21 6H3"/><path d="M15 12H3"/><path d="M17 18H3"/>"##,
        IconName::Quote => {
            r##"<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/><path d="M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/>"##
        }
        IconName::MessageSquare => {
            r##"<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>"##
        }
        IconName::Send => {
            r##"<path d="M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z"/><path d="m21.854 2.147-10.94 10.939"/>"##
        }
        IconName::AtSign => {
            r##"<circle cx="12" cy="12" r="4"/><path d="M16 8v5a3 3 0 0 0 6 0v-1a10 10 0 1 0-4 8"/>"##
        }
        IconName::Phone => {
            r##"<path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6 19.79 19.79 0 0 1-3.07-8.67A2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72 12.84 12.84 0 0 0 .7 2.81 2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45 12.84 12.84 0 0 0 2.81.7A2 2 0 0 1 22 16.92z"/>"##
        }
        IconName::Mic => {
            r##"<path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><path d="M12 19v3"/>"##
        }
        IconName::Headphones => {
            r##"<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/>"##
        }
        IconName::Bug => {
            r##"<path d="m8 2 1.88 1.88"/><path d="M14.12 3.88 16 2"/><path d="M9 7.13v-1a3.003 3.003 0 1 1 6 0v1"/><path d="M12 20c-3.3 0-6-2.7-6-6v-3a4 4 0 0 1 4-4h4a4 4 0 0 1 4 4v3c0 3.3-2.7 6-6 6"/><path d="M12 20v-9"/><path d="M6.53 9C4.6 8.8 3 7.1 3 5"/><path d="M6 13H2"/><path d="M3 21c0-2.1 1.7-3.9 3.8-4"/><path d="M20.97 5c0 2.1-1.6 3.8-3.5 4"/><path d="M22 13h-4"/><path d="M17.2 17c2.1.1 3.8 1.9 3.8 4"/>"##
        }
        IconName::Cpu => {
            r##"<rect x="4" y="4" width="16" height="16" rx="2"/><rect x="9" y="9" width="6" height="6" rx="1"/><path d="M15 2v2M15 20v2M2 15h2M2 9h2M20 15h2M20 9h2M9 2v2M9 20v2"/>"##
        }
        IconName::Database => {
            r##"<path d="M3 5a9 3 0 1 0 18 0 9 3 0 1 0-18 0"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/>"##
        }
        IconName::Server => {
            r##"<rect x="2" y="2" width="20" height="8" rx="2"/><rect x="2" y="14" width="20" height="8" rx="2"/><path d="M6 6h.01"/><path d="M6 18h.01"/>"##
        }
        IconName::Wrench => {
            r##"<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z"/>"##
        }
        IconName::Eye => {
            r##"<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>"##
        }
        IconName::QrCode => {
            r##"<rect x="3" y="3" width="5" height="5" rx="1"/><rect x="16" y="3" width="5" height="5" rx="1"/><rect x="3" y="16" width="5" height="5" rx="1"/><path d="M21 16h-3a2 2 0 0 0-2 2v3"/><path d="M21 21v.01"/><path d="M12 7v3a2 2 0 0 1-2 2H7"/><path d="M3 12h.01"/><path d="M12 3h.01"/><path d="M12 16v.01"/><path d="M16 12h1"/><path d="M21 12v.01"/><path d="M12 21v-1"/>"##
        }
        IconName::Box => {
            r##"<path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/>"##
        }
        IconName::Archive => {
            r##"<rect x="2" y="3" width="20" height="5" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"##
        }
        IconName::Clipboard => {
            r##"<rect x="8" y="2" width="8" height="4" rx="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/>"##
        }
        IconName::Image => {
            r##"<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"##
        }
        IconName::Video => {
            r##"<path d="m16 13 5.223 3.482a.5.5 0 0 0 .777-.416V7.87a.5.5 0 0 0-.752-.432L16 10.5"/><rect x="2" y="6" width="14" height="12" rx="2"/>"##
        }
        IconName::Compass => {
            r##"<path d="m16.24 7.76-1.804 5.411a2 2 0 0 1-1.265 1.265L7.76 16.24l1.804-5.411a2 2 0 0 1 1.265-1.265z"/><circle cx="12" cy="12" r="10"/>"##
        }
        IconName::Sun => {
            r##"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/>"##
        }
        IconName::Moon => r##"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>"##,
        IconName::CreditCard => {
            r##"<rect x="2" y="5" width="20" height="14" rx="2"/><path d="M2 10h20"/>"##
        }
        IconName::Flame => {
            r##"<path d="M8.5 14.5A2.5 2.5 0 0 0 11 12c0-1.38-.5-2-1-3-1.072-2.143-.224-4.054 2-6 .5 2.5 2 4.9 4 6.5 2 1.6 3 3.5 3 5.5a7 7 0 1 1-14 0c0-1.153.433-2.294 1-3a2.5 2.5 0 0 0 2.5 2.5z"/>"##
        }
        IconName::Rocket => {
            r##"<path d="M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09z"/><path d="m12 15-3-3a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.35 22.35 0 0 1-4 2z"/><path d="M9 12H4s.55-3.03 2-4c1.62-1.08 5 0 5 0"/><path d="M12 15v5s3.03-.55 4-2c1.08-1.62 0-5 0-5"/>"##
        }
        IconName::Coffee => {
            r##"<path d="M10 2v2"/><path d="M14 2v2"/><path d="M16 8a1 1 0 0 1 1 1v8a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1h14a4 4 0 1 1 0 8h-1"/><path d="M6 2v2"/>"##
        }
        IconName::Lightbulb => {
            r##"<path d="M15 14c.2-1 .7-1.7 1.5-2.5 1-.9 1.5-2.2 1.5-3.5A6 6 0 0 0 6 8c0 1 .2 2.2 1.5 3.5.7.7 1.3 1.5 1.5 2.5"/><path d="M9 18h6"/><path d="M10 22h4"/>"##
        }
        IconName::Briefcase => {
            r##"<path d="M16 20V4a2 2 0 0 0-2-2h-4a2 2 0 0 0-2 2v16"/><rect x="2" y="6" width="20" height="14" rx="2"/>"##
        }
        IconName::Home => {
            r##"<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"##
        }
        IconName::User => {
            r##"<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>"##
        }
        IconName::Users => {
            r##"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>"##
        }
        IconName::Palette => {
            r##"<circle cx="13.5" cy="6.5" r="0.75" fill="currentColor" stroke="none"/><circle cx="17.5" cy="10.5" r="0.75" fill="currentColor" stroke="none"/><circle cx="8.5" cy="7.5" r="0.75" fill="currentColor" stroke="none"/><circle cx="6.5" cy="12.5" r="0.75" fill="currentColor" stroke="none"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"/>"##
        }
        IconName::Pencil => {
            r##"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"##
        }
        IconName::Atom => {
            r##"<circle cx="12" cy="12" r="1" fill="currentColor" stroke="none"/><path d="M20.2 20.2c2.04-2.03.02-7.36-4.5-11.9-4.54-4.52-9.87-6.54-11.9-4.5-2.04 2.03-.02 7.36 4.5 11.9 4.54 4.52 9.87 6.54 11.9 4.5Z"/><path d="M15.7 15.7c4.52-4.54 6.54-9.87 4.5-11.9-2.03-2.04-7.36-.02-11.9 4.5-4.52 4.54-6.54 9.87-4.5 11.9 2.03 2.04 7.36.02 11.9-4.5Z"/>"##
        }
        IconName::Dna => {
            r##"<path d="m10 16 1.5 1.5"/><path d="m14 8-1.5-1.5"/><path d="M15 2c-1.798 1.998-2.518 3.995-2.807 5.993"/><path d="m16.5 10.5 1 1"/><path d="m17 6-2.891-2.891"/><path d="M2 15c6.667-6 13.333 0 20-6"/><path d="m20 9 .891.891"/><path d="M3.109 14.109 4 15"/><path d="m6.5 12.5 1 1"/><path d="m7 18 2.891 2.891"/><path d="M9 22c1.798-1.998 2.518-3.995 2.807-5.993"/>"##
        }
        IconName::GraduationCap => {
            r##"<path d="M21.42 10.922a1 1 0 0 0-.019-1.838L12.83 5.18a2 2 0 0 0-1.66 0L2.6 9.08a1 1 0 0 0 0 1.832l8.57 3.908a2 2 0 0 0 1.66 0z"/><path d="M22 10v6"/><path d="M6 12.5V16a6 3 0 0 0 12 0v-3.5"/>"##
        }
        IconName::Shuffle => {
            r##"<path d="m18 14 4 4-4 4"/><path d="m18 2 4 4-4 4"/><path d="M2 18h1.973a4 4 0 0 0 3.3-1.7l5.454-8.6a4 4 0 0 1 3.3-1.7H22"/><path d="M2 6h1.972a4 4 0 0 1 3.6 2.2"/><path d="M22 18h-6.041a4 4 0 0 1-3.3-1.8l-.359-.45"/>"##
        }
        IconName::ArrowUpDown => {
            r##"<path d="m21 16-4 4-4-4"/><path d="M17 20V4"/><path d="m3 8 4-4 4 4"/><path d="M7 4v16"/>"##
        }
        IconName::Unlink => {
            r##"<path d="m18.84 12.25 1.72-1.71h-.02a5.004 5.004 0 0 0-.12-7.07 5.006 5.006 0 0 0-6.95 0l-1.72 1.71"/><path d="m5.17 11.75-1.71 1.71a5.004 5.004 0 0 0 .12 7.07 5.006 5.006 0 0 0 6.95 0l1.71-1.71"/><path d="M8 2v3"/><path d="M2 8h3"/><path d="M16 22v-3"/><path d="M22 16h-3"/>"##
        }
        IconName::Sigma => {
            r##"<path d="M18 7V5a1 1 0 0 0-1-1H6.5a.5.5 0 0 0-.4.8l4.5 6a2 2 0 0 1 0 2.4l-4.5 6a.5.5 0 0 0 .4.8H17a1 1 0 0 0 1-1v-2"/>"##
        }
        IconName::Percent => {
            r##"<path d="M19 5 5 19"/><circle cx="6.5" cy="6.5" r="2.5"/><circle cx="17.5" cy="17.5" r="2.5"/>"##
        }
        IconName::Eraser => {
            r##"<path d="m7 21-4.3-4.3c-1-1-1-2.5 0-3.4l9.6-9.6c1-1 2.5-1 3.4 0l5.6 5.6c1 1 1 2.5 0 3.4L13 21"/><path d="M22 21H7"/><path d="m5 11 9 9"/>"##
        }
        IconName::Award => {
            r##"<path d="m15.477 12.89 1.515 8.526a.5.5 0 0 1-.81.47l-3.58-2.687a1 1 0 0 0-1.197 0l-3.586 2.686a.5.5 0 0 1-.81-.469l1.514-8.526"/><circle cx="12" cy="8" r="6"/>"##
        }
        IconName::Leaf => {
            r##"<path d="M11 20A7 7 0 0 1 9.8 6.1C15.5 5 17 4.48 19 2c1 2 2 4.18 2 8 0 5.5-4.78 10-10 10Z"/><path d="M2 21c0-3 1.85-5.36 5.08-6C9.5 14.52 12 13 13 12"/>"##
        }
        IconName::Newspaper => {
            r##"<path d="M15 18h-5"/><path d="M18 14h-8"/><path d="M4 22h16a2 2 0 0 0 2-2V4a2 2 0 0 0-2-2H8a2 2 0 0 0-2 2v16a2 2 0 0 1-4 0v-9a2 2 0 0 1 2-2h2"/><rect x="10" y="6" width="8" height="4" rx="1"/>"##
        }
    }
}

pub fn icon_svg_markup(name: IconName, stroke_width: f32) -> String {
    let mut out = String::with_capacity(512);
    let _ = write!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="{stroke_width:.2}" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        icon_body(name)
    );
    out
}

pub fn icon(
    name: IconName,
    size: f32,
    stroke_width: f32,
    col: impl IntoReactive<AdaptiveColor>,
) -> Svg {
    svg(ImageSrc::svg_markup(&icon_svg_markup(name, stroke_width)))
        .size(px(size))
        .text_color(col)
}

pub fn icon_reactive(
    name: impl Fn() -> IconName + 'static,
    size: f32,
    stroke_width: f32,
    col: impl IntoReactive<AdaptiveColor>,
) -> Svg {
    svg(move || ImageSrc::svg_markup(&icon_svg_markup(name(), stroke_width)))
        .size(px(size))
        .text_color(col)
}

pub fn lookup_exact_icon(lower: &str) -> Option<IconName> {
    Some(match lower {
        "gauge" => IconName::Gauge,
        "sliders" => IconName::Sliders,
        "appwindow" | "app-window" => IconName::AppWindow,
        "filter" => IconName::Filter,
        "activity" => IconName::Activity,
        "settings" => IconName::Settings,
        "play" => IconName::Play,
        "pause" => IconName::Pause,
        "plus" => IconName::Plus,
        "minus" => IconName::Minus,
        "search" => IconName::Search,
        "chevrondown" | "chevron-down" => IconName::ChevronDown,
        "chevronright" | "chevron-right" => IconName::ChevronRight,
        "chevronleft" | "chevron-left" => IconName::ChevronLeft,
        "chevronup" | "chevron-up" => IconName::ChevronUp,
        "check" => IconName::Check,
        "x" => IconName::X,
        "trash" => IconName::Trash,
        "copy" => IconName::Copy,
        "clock" => IconName::Clock,
        "shield" => IconName::Shield,
        "shieldalert" | "shield-alert" => IconName::ShieldAlert,
        "lock" => IconName::Lock,
        "unlock" => IconName::Unlock,
        "arrowdown" | "arrow-down" => IconName::ArrowDown,
        "arrowup" | "arrow-up" => IconName::ArrowUp,
        "gitbranch" | "git-branch" | "git-commit" => IconName::GitBranch,
        "code" => IconName::Code,
        "layers" => IconName::Layers,
        "morehorizontal" | "more-horizontal" | "more" | "ellipsis" => IconName::MoreHorizontal,
        "zap" => IconName::Zap,
        "wifioff" | "wifi-off" => IconName::WifiOff,
        "rotateccw" | "rotate-ccw" | "undo" => IconName::RotateCcw,
        "rotatecw" | "rotate-cw" | "redo" => IconName::RotateCw,
        "folder" => IconName::Folder,
        "folderplus" | "folder-plus" => IconName::FolderPlus,
        "file" => IconName::File,
        "alertcircle" | "alert-circle" => IconName::AlertCircle,
        "grip" => IconName::Grip,
        "info" => IconName::Info,
        "globe" => IconName::Globe,
        "edit" => IconName::Edit,
        "externallink" | "external-link" => IconName::ExternalLink,
        "barchart" | "bar-chart" => IconName::BarChart,
        "paste" => IconName::Paste,
        "link" | "open-link" => IconName::Link,
        "mail" => IconName::Mail,
        "translate" | "st" | "languages" => IconName::Translate,
        "scissors" | "cut" => IconName::Scissors,
        "terminal" => IconName::Terminal,
        "calculator" => IconName::Calculator,
        "github" => IconName::Github,
        "sparkles" | "ai" => IconName::Sparkles,
        "bookmark" => IconName::Bookmark,
        "bookopen" | "book-open" => IconName::BookOpen,
        "mappin" | "map-pin" => IconName::MapPin,
        "pin" => IconName::Pin,
        "shoppingbag" | "shopping-bag" => IconName::ShoppingBag,
        "film" => IconName::Film,
        "music" => IconName::Music,
        "volume2" | "volume-2" => IconName::Volume2,
        "hash" => IconName::Hash,
        "type" => IconName::Type,
        "listordered" | "list-ordered" => IconName::ListOrdered,
        "filetext" | "file-text" => IconName::FileText,
        "checksquare" | "check-square" => IconName::CheckSquare,
        "camera" => IconName::Camera,
        "cloud" => IconName::Cloud,
        "clouddownload" | "cloud-download" => IconName::CloudDownload,
        "package" => IconName::Package,
        "dollarsign" | "dollar-sign" => IconName::DollarSign,
        "calendar" => IconName::Calendar,
        "share2" | "share-2" => IconName::Share2,
        "star" => IconName::Star,
        "wand" => IconName::Wand,
        "braces" => IconName::Braces,
        "key" => IconName::Key,
        "separatorvertical" | "separator-vertical" => IconName::SeparatorVertical,
        "download" => IconName::Download,
        "upload" => IconName::Upload,
        "heart" => IconName::Heart,
        "flag" => IconName::Flag,
        "tag" => IconName::Tag,
        "bell" => IconName::Bell,
        "alignleft" | "align-left" => IconName::AlignLeft,
        "quote" => IconName::Quote,
        "messagesquare" | "message-square" => IconName::MessageSquare,
        "send" => IconName::Send,
        "atsign" | "at-sign" => IconName::AtSign,
        "phone" => IconName::Phone,
        "mic" => IconName::Mic,
        "headphones" => IconName::Headphones,
        "bug" => IconName::Bug,
        "cpu" => IconName::Cpu,
        "database" => IconName::Database,
        "server" => IconName::Server,
        "wrench" => IconName::Wrench,
        "eye" => IconName::Eye,
        "qrcode" | "qr-code" => IconName::QrCode,
        "box" => IconName::Box,
        "archive" => IconName::Archive,
        "clipboard" => IconName::Clipboard,
        "image" => IconName::Image,
        "video" => IconName::Video,
        "compass" => IconName::Compass,
        "sun" => IconName::Sun,
        "moon" => IconName::Moon,
        "creditcard" | "credit-card" => IconName::CreditCard,
        "flame" => IconName::Flame,
        "rocket" => IconName::Rocket,
        "coffee" => IconName::Coffee,
        "lightbulb" => IconName::Lightbulb,
        "briefcase" => IconName::Briefcase,
        "home" => IconName::Home,
        "user" => IconName::User,
        "users" => IconName::Users,
        "palette" => IconName::Palette,
        "pencil" => IconName::Pencil,
        "atom" => IconName::Atom,
        "dna" => IconName::Dna,
        "graduationcap" | "graduation-cap" => IconName::GraduationCap,
        "shuffle" => IconName::Shuffle,
        "arrowupdown" | "arrow-up-down" => IconName::ArrowUpDown,
        "unlink" => IconName::Unlink,
        "sigma" => IconName::Sigma,
        "percent" => IconName::Percent,
        "eraser" => IconName::Eraser,
        "award" => IconName::Award,
        "leaf" => IconName::Leaf,
        "newspaper" => IconName::Newspaper,
        _ => return None,
    })
}

pub fn resolve_icon_name(raw: Option<&str>) -> Option<IconName> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "text" || lower == "none" || lower.starts_with("<svg") || lower.starts_with("text:")
    {
        return None;
    }
    if let Some(found) = lookup_exact_icon(&lower) {
        return Some(found);
    }

    if let Some(body) = lower.strip_prefix("iconify:") {
        let name_part = match body.split_once(':') {
            Some((_, rhs)) => rhs.replace(':', "-"),
            None => body.to_owned(),
        };
        if let Some(found) = lookup_exact_icon(&name_part).or_else(|| {
            let stripped = name_part
                .strip_suffix("-outline")
                .or_else(|| name_part.strip_suffix("-filled"))
                .or_else(|| name_part.strip_suffix("-fill"))
                .unwrap_or(&name_part);
            lookup_exact_icon(stripped)
        }) {
            return Some(found);
        }

        let contains_any = |words: &[&str]| words.iter().any(|w| body.contains(w));
        if contains_any(&["github"]) {
            return Some(IconName::Github);
        }
        if contains_any(&["translate", "language", "deepl", "baidu", "googletranslate"]) {
            return Some(IconName::Translate);
        }
        if contains_any(&[
            "search",
            "google",
            "bing",
            "duckduckgo",
            "brave",
            "kagi",
            "yandex",
            "ecosia",
            "startpage",
            "stackoverflow",
            "arxiv",
            "zhihu",
            "v2ex",
        ]) {
            return Some(IconName::Search);
        }
        if contains_any(&[
            "openai",
            "anthropic",
            "claude",
            "deepseek",
            "sparkle",
            "wand",
        ]) {
            return Some(IconName::Sparkles);
        }
        if contains_any(&["map", "location", "pin", "amap", "osm"]) {
            return Some(IconName::MapPin);
        }
        if contains_any(&["amazon", "taobao", "jd", "ebay", "shop", "cart", "bag"]) {
            return Some(IconName::ShoppingBag);
        }
        if contains_any(&[
            "youtube", "bilibili", "imdb", "film", "video", "movie", "douban", "tomato",
        ]) {
            return Some(IconName::Film);
        }
        if contains_any(&["spotify", "music", "audio"]) {
            return Some(IconName::Music);
        }
        if contains_any(&["volume", "speak", "aloud"]) {
            return Some(IconName::Volume2);
        }
        if contains_any(&[
            "wikipedia",
            "mdn",
            "devdocs",
            "book",
            "read",
            "goodreads",
            "scholar",
            "pubmed",
        ]) {
            return Some(IconName::BookOpen);
        }
        if contains_any(&["bookmark", "raindrop", "pocket"]) {
            return Some(IconName::Bookmark);
        }
        if contains_any(&["obsidian", "notion", "markdown", "note", "file"]) {
            return Some(IconName::FileText);
        }
        if contains_any(&["todoist", "task", "check"]) {
            return Some(IconName::CheckSquare);
        }
        if contains_any(&["camera", "ocr", "photo"]) {
            return Some(IconName::Camera);
        }
        if contains_any(&[
            "clock",
            "history",
            "archive",
            "wayback",
            "timestamp",
            "time",
        ]) {
            return Some(IconName::Clock);
        }
        if contains_any(&["hash", "regex", "md5", "sha"]) {
            return Some(IconName::Hash);
        }
        if contains_any(&["json", "braces", "code", "cyberchef", "html"]) {
            return Some(IconName::Braces);
        }
        if contains_any(&["npm", "pypi", "crates", "docker", "package"]) {
            return Some(IconName::Package);
        }
        if contains_any(&["currency", "dollar", "exchange"]) {
            return Some(IconName::DollarSign);
        }
        if contains_any(&["link", "url", "shorten", "caniuse"]) {
            return Some(IconName::Link);
        }
        if contains_any(&["scissors", "cut"]) {
            return Some(IconName::Scissors);
        }
        if contains_any(&["calc", "math", "sum"]) {
            return Some(IconName::Calculator);
        }
        if contains_any(&["mail", "email"]) {
            return Some(IconName::Mail);
        }
        if contains_any(&["cloud"]) {
            return Some(IconName::Cloud);
        }
        if contains_any(&["key", "lock", "rot13", "base64", "encode"]) {
            return Some(IconName::Key);
        }
        if contains_any(&["sort", "list", "shuffle", "reverse", "comma", "join"]) {
            return Some(IconName::ListOrdered);
        }
        if contains_any(&["text", "case", "slug", "space", "width", "type"]) {
            return Some(IconName::Type);
        }
        if contains_any(&["globe", "world"]) {
            return Some(IconName::Globe);
        }
        if contains_any(&["terminal", "shell", "cmd"]) {
            return Some(IconName::Terminal);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_icon_names_and_iconify_aliases() {
        assert_eq!(
            resolve_icon_name(Some("iconify:simple-icons:github")),
            Some(IconName::Github)
        );
        assert_eq!(
            resolve_icon_name(Some("iconify:tabler:map-pin")),
            Some(IconName::MapPin)
        );
        assert_eq!(
            resolve_icon_name(Some("iconify:simple-icons:deepl")),
            Some(IconName::Translate)
        );
        assert_eq!(resolve_icon_name(Some("atom")), Some(IconName::Atom));
        assert_eq!(resolve_icon_name(Some("dna")), Some(IconName::Dna));
        assert_eq!(
            resolve_icon_name(Some("graduation-cap")),
            Some(IconName::GraduationCap)
        );
        assert_eq!(resolve_icon_name(Some("shuffle")), Some(IconName::Shuffle));
        assert_eq!(
            resolve_icon_name(Some("arrow-up-down")),
            Some(IconName::ArrowUpDown)
        );
        assert_eq!(resolve_icon_name(Some("unlink")), Some(IconName::Unlink));
        assert_eq!(resolve_icon_name(Some("sigma")), Some(IconName::Sigma));
        assert_eq!(resolve_icon_name(Some("percent")), Some(IconName::Percent));
        assert_eq!(resolve_icon_name(Some("eraser")), Some(IconName::Eraser));
        assert_eq!(resolve_icon_name(Some("award")), Some(IconName::Award));
        assert_eq!(resolve_icon_name(Some("leaf")), Some(IconName::Leaf));
        assert_eq!(
            resolve_icon_name(Some("newspaper")),
            Some(IconName::Newspaper)
        );
    }
}
