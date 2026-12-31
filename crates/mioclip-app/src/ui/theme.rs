//! Theme presets and appearance synchronization.

use nsh_base::tokens_of;
use nsh_core::prelude::*;

use crate::i18n::{set_language, set_language_code};
use crate::ui::surface::{WindowMaterial, set_material};

pub const BASE_THEME_JSON: &str = include_str!("../../../../theme.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccentPresetId {
    #[default]
    Blue,
    Graphite,
    Purple,
    Orange,
    Green,
}

impl AccentPresetId {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "graphite" => Self::Graphite,
            "purple" => Self::Purple,
            "orange" => Self::Orange,
            "green" => Self::Green,
            _ => Self::Blue,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Graphite => "graphite",
            Self::Purple => "purple",
            Self::Orange => "orange",
            Self::Green => "green",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AccentPreset {
    pub id: AccentPresetId,
    pub label: &'static str,
    pub swatch_light: u32,
    pub swatch_dark: u32,
    pub primary_light: &'static str,
    pub primary_dark: &'static str,
}

pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset {
        id: AccentPresetId::Blue,
        label: "Blue",
        swatch_light: 0x007AFF,
        swatch_dark: 0x0A84FF,
        primary_light: "#007AFF",
        primary_dark: "#0A84FF",
    },
    AccentPreset {
        id: AccentPresetId::Graphite,
        label: "Graphite",
        swatch_light: 0x6E6E73,
        swatch_dark: 0x8E8E93,
        primary_light: "#636366",
        primary_dark: "#7C7C82",
    },
    AccentPreset {
        id: AccentPresetId::Purple,
        label: "Purple",
        swatch_light: 0x8764B8,
        swatch_dark: 0xA183CB,
        primary_light: "#8764B8",
        primary_dark: "#A183CB",
    },
    AccentPreset {
        id: AccentPresetId::Orange,
        label: "Orange",
        swatch_light: 0xFF9500,
        swatch_dark: 0xFF9F0A,
        primary_light: "#D97706",
        primary_dark: "#FF9F0A",
    },
    AccentPreset {
        id: AccentPresetId::Green,
        label: "Green",
        swatch_light: 0x28A745,
        swatch_dark: 0x30D158,
        primary_light: "#248A3D",
        primary_dark: "#30D158",
    },
];

/// Preferred Windows UI font stack for the active app locale.
///
/// Explicitly listing `Microsoft YaHei UI` right after `Segoe UI` prevents
/// DirectWrite on English Windows systems from falling back to `Yu Gothic UI`
/// (which carries a true Medium 500 weight and Japanese glyph forms such as `令`)
/// while Simplified-only hanzi fall back to Regular 400 YaHei.
#[cfg(any(windows, test))]
pub fn preferred_ui_font_family_for_locale(locale: &str) -> &'static str {
    let norm = locale.trim().to_ascii_lowercase();
    if norm.starts_with("ja") {
        "\"Segoe UI\", \"Yu Gothic UI\", \"Microsoft YaHei UI\", sans-serif"
    } else if norm.starts_with("zh-tw")
        || norm.starts_with("zh-hk")
        || norm.starts_with("zh-mo")
        || norm.starts_with("zh-hant")
    {
        "\"Segoe UI\", \"Microsoft JhengHei UI\", \"Microsoft YaHei UI\", sans-serif"
    } else {
        "\"Segoe UI\", \"Microsoft YaHei UI\", sans-serif"
    }
}

pub fn apply_accent_theme(accent_id: AccentPresetId) {
    let preset = ACCENT_PRESETS
        .iter()
        .find(|p| p.id == accent_id)
        .unwrap_or(&ACCENT_PRESETS[0]);

    let json = if preset.id == AccentPresetId::Blue {
        BASE_THEME_JSON.to_owned()
    } else if let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(BASE_THEME_JSON) {
        if let Some(css_vars) = doc.get_mut("cssVars").and_then(|v| v.as_object_mut()) {
            if let Some(light) = css_vars.get_mut("light").and_then(|v| v.as_object_mut()) {
                for key in ["primary", "ring", "sidebar-primary", "sidebar-ring"] {
                    light.insert(key.into(), serde_json::json!(preset.primary_light));
                }
            }
            if let Some(dark) = css_vars.get_mut("dark").and_then(|v| v.as_object_mut()) {
                for key in ["primary", "ring", "sidebar-primary", "sidebar-ring"] {
                    dark.insert(key.into(), serde_json::json!(preset.primary_dark));
                }
            }
        }
        doc.to_string()
    } else {
        BASE_THEME_JSON.to_owned()
    };

    #[cfg_attr(not(windows), allow(unused_mut))]
    if let Ok(mut toks) = tokens_of(Some(&json)) {
        #[cfg(target_os = "windows")]
        {
            let locale = crate::i18n::active_locale();
            toks.set_font(
                nsh_core::element::FONT_SANS,
                preferred_ui_font_family_for_locale(&locale),
            );
        }
        set_tokens(toks);
    }
}

pub fn apply_appearance(
    language: u8,
    language_code: Option<&str>,
    appearance: u8,
    material_str: &str,
    accent_str: &str,
) {
    if let Some(code) = language_code.map(str::trim).filter(|s| !s.is_empty()) {
        set_language_code(code);
    } else {
        set_language(language);
    }
    set_material(WindowMaterial::parse(material_str));
    let scheme = match appearance {
        1 => Appearance::Dark,
        2 => Appearance::Light,
        _ => Appearance::System,
    };
    set_color_scheme(scheme);
    let is_dark = match scheme {
        Appearance::Dark => true,
        Appearance::Light => false,
        Appearance::System => dark(),
    };
    mioclip_exec::set_context_theme(is_dark);
    apply_accent_theme(AccentPresetId::parse(accent_str));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferred_ui_font_family_avoids_japanese_fallback_for_non_ja_locales() {
        for loc in ["en", "en-US", "zh-CN", "zh-Hans", ""] {
            let stack = preferred_ui_font_family_for_locale(loc);
            assert!(stack.contains("Segoe UI"), "locale={loc}: {stack}");
            assert!(
                stack.contains("Microsoft YaHei UI"),
                "locale={loc}: {stack}"
            );
            assert!(
                !stack.contains("Yu Gothic UI"),
                "locale={loc} should not prefer Yu Gothic UI: {stack}"
            );
        }

        let tw = preferred_ui_font_family_for_locale("zh-TW");
        assert!(tw.contains("Microsoft JhengHei UI"), "tw={tw}");

        let ja = preferred_ui_font_family_for_locale("ja-JP");
        assert!(ja.contains("Yu Gothic UI"), "ja={ja}");
    }

    #[test]
    fn base_theme_tokens_accept_font_sans_override() {
        let mut toks = tokens_of(Some(BASE_THEME_JSON)).expect("BASE_THEME_JSON parses");
        let stack = preferred_ui_font_family_for_locale("en-US");
        toks.set_font(nsh_core::element::FONT_SANS, stack);
        assert_eq!(
            toks.font(nsh_core::element::FONT_SANS).map(|f| &**f),
            Some(stack)
        );
    }
}
