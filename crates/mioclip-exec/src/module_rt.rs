//! PopClip JavaScript module runtime (`module:` / `defineExtension` / CommonJS / ESM).
//!
//! Two execution phases:
//! 1. [`populate_module`]: fast, side-effect-free popup-time evaluation enforcing a
//!    strict interrupt deadline (default 50ms) and memory cap so dynamic `actions()`
//!    and `submenu()` never stall the toolbar.
//! 2. [`execute_module_action`]: click-time execution running inside the full
//!    QuickJS host environment from [`crate::javascript`], with `async/await`,
//!    `fetch`, `run`, `spawn`, `showText`, and full options (incl. secrets).

use std::path::Path;
use std::time::Instant;

use rquickjs::{Context, Runtime};
use serde::{Deserialize, Serialize};

use mioclip_ext::model::{ScriptSource, Step};

use crate::{Effect, ExecError, Invocation, javascript, steps};

const POPULATE_MEMORY_LIMIT: usize = 16 * 1024 * 1024;
const MAX_DYNAMIC_ITEMS: usize = 24;
const MAX_DYNAMIC_DEPTH: usize = 4;

/// One dynamically generated action or submenu entry returned by a JS module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicModuleAction {
    pub title: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub stay_visible: bool,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub has_primary: bool,
    #[serde(default)]
    pub path: Vec<usize>,
    #[serde(default)]
    pub submenu: Vec<DynamicModuleAction>,
}

/// Loads module source text (inline or file) and performs lightweight transforms
/// so common PopClip ESM/CommonJS idioms run cleanly inside QuickJS script mode.
pub fn prepare_module_source(
    source: &ScriptSource,
    base: Option<&Path>,
) -> Result<String, ExecError> {
    let raw = match source {
        ScriptSource::Inline(code) => code.clone(),
        ScriptSource::File(file_name) => {
            let Some(base_dir) = base else {
                return Err(ExecError::MissingBase);
            };
            let file_path = Path::new(file_name);
            if file_path.is_absolute()
                || file_path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(ExecError::InvalidScriptPath(file_name.clone()));
            }
            let path = base_dir.join(file_name);
            if !path.is_file() {
                return Err(ExecError::MissingScript {
                    name: file_name.clone(),
                });
            }
            std::fs::read_to_string(&path).map_err(|e| ExecError::Io(e.to_string()))?
        }
    };
    Ok(transform_esm_exports(&raw))
}

fn transform_esm_exports(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 64);
    for line in raw.lines() {
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        if let Some(rest) = trimmed.strip_prefix("export default ") {
            out.push_str(indent);
            out.push_str("module.exports = ");
            out.push_str(rest);
        } else if let Some(rest) = trimmed.strip_prefix("export function ") {
            let fn_name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
                .collect();
            out.push_str(indent);
            if !fn_name.is_empty() {
                out.push_str("exports.");
                out.push_str(&fn_name);
                out.push_str(" = function ");
                out.push_str(rest);
            } else {
                out.push_str("function ");
                out.push_str(rest);
            }
        } else if let Some(rest) = trimmed.strip_prefix("export async function ") {
            let fn_name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
                .collect();
            out.push_str(indent);
            if !fn_name.is_empty() {
                out.push_str("exports.");
                out.push_str(&fn_name);
                out.push_str(" = async function ");
                out.push_str(rest);
            } else {
                out.push_str("async function ");
                out.push_str(rest);
            }
        } else if let Some(rest) = trimmed
            .strip_prefix("export const ")
            .or_else(|| trimmed.strip_prefix("export let "))
            .or_else(|| trimmed.strip_prefix("export var "))
        {
            if let Some((lhs, rhs)) = rest.split_once('=') {
                let name = lhs.trim();
                if name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
                    && !name.is_empty()
                {
                    out.push_str(indent);
                    out.push_str("exports.");
                    out.push_str(name);
                    out.push_str(" = ");
                    out.push_str(rhs.trim_start());
                    out.push('\n');
                    continue;
                }
            }
            out.push_str(line);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

const MODULE_HELPERS_JS: &str = r#"
function __mioclip_normalize_actions(def, input, options, context) {
    if (!def) return [];
    var raw = null;
    if (typeof def === "function") {
        raw = def(input, options, context);
    } else if (typeof def.actions === "function") {
        raw = def.actions(input, options, context);
    } else if (Array.isArray(def.actions)) {
        raw = def.actions;
    } else if (def.action !== undefined) {
        raw = def.action;
    } else if (typeof def.code === "function" || typeof def.url === "string" || def.submenu !== undefined) {
        raw = [def];
    }
    if (!raw) return [];
    return Array.isArray(raw) ? raw : [raw];
}

function __mioclip_resolve_submenu(act, input, options, context) {
    if (!act || act.submenu === undefined || act.submenu === null) return [];
    var sub = typeof act.submenu === "function" ? act.submenu(input, options, context) : act.submenu;
    if (!Array.isArray(sub)) return [];
    return sub;
}
"#;

/// Evaluates a PopClip JS module at popup time with a strict timeout and no side effects.
/// Callers must pass only non-secret options in `inv.options`.
pub fn populate_module(
    source: &ScriptSource,
    base: Option<&Path>,
    inv: &Invocation<'_>,
    timeout_ms: u64,
) -> Result<Vec<DynamicModuleAction>, ExecError> {
    let transformed = prepare_module_source(source, base)?;
    let runtime = Runtime::new().map_err(|e| ExecError::JavaScript(e.to_string()))?;
    runtime.set_memory_limit(POPULATE_MEMORY_LIMIT);

    let started = Instant::now();
    let budget = timeout_ms.max(10);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        started.elapsed().as_millis() as u64 > budget
    })));

    let context = Context::full(&runtime).map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let input_json =
        serde_json::to_string(&javascript::build_input_json(inv)).unwrap_or_else(|_| "{}".into());
    let context_json = serde_json::to_string(&javascript::build_context_json(inv, base))
        .unwrap_or_else(|_| "{}".into());
    let modifiers_json = serde_json::to_string(&javascript::build_modifiers_json(inv))
        .unwrap_or_else(|_| "{}".into());
    let options_json =
        serde_json::to_string(&build_typed_options_value(inv)).unwrap_or_else(|_| "{}".into());
    let module_json = serde_json::to_string(&transformed).unwrap_or_else(|_| "\"\"".into());

    let runner = format!(
        r#"(function() {{
var module = {{ exports: {{}} }};
var exports = module.exports;
var __mioclip_input = {input_json};
var __mioclip_options = {options_json};
var __mioclip_context = {context_json};
var __mioclip_modifiers = {modifiers_json};
var noop = function() {{ return false; }};
globalThis.mioclip = {{
    input: __mioclip_input,
    options: __mioclip_options,
    context: __mioclip_context,
    modifiers: __mioclip_modifiers,
    process: __mioclip_context.process,
    copy: noop, copyText: noop, paste: noop, pasteText: noop,
    readClipboard: function() {{ return ""; }},
    openUrl: noop, openPath: noop, openHtml: noop, pressKey: noop, showText: noop,
    showSuccess: noop, showFailure: noop, showSettings: noop,
    sleep: noop, wait: noop,
    clipboard: {{ read: function() {{ return ""; }}, write: noop, get text() {{ return ""; }}, set text(v) {{}} }},
    run: function() {{ return {{ stdout: "", stderr: "", code: -1 }}; }},
    spawn: function() {{ return {{ ok: false, pid: 0, error: "disabled during populate" }}; }},
    fetch: function() {{ throw new Error("network disabled during populate"); }}
}};
globalThis.mioclip.pasteboard = globalThis.mioclip.clipboard;
globalThis.popclip = globalThis.mioclip;
globalThis.pasteboard = globalThis.mioclip.clipboard;
globalThis.defineExtension = function(def) {{ module.exports = def; return def; }};
globalThis.console = {{ log: noop, debug: noop, info: noop, warn: noop, error: noop }};
{MODULE_HELPERS_JS}
eval({module_json});
var def = (module.exports && module.exports.default) ? module.exports.default : module.exports;
var list = __mioclip_normalize_actions(def, __mioclip_input, __mioclip_options, __mioclip_context);
function collect(arr, prefix, depth) {{
    var out = [];
    if (!Array.isArray(arr) || depth > {MAX_DYNAMIC_DEPTH}) return out;
    var limit = Math.min(arr.length, {MAX_DYNAMIC_ITEMS});
    for (var i = 0; i < limit; i++) {{
        var it = arr[i];
        if (!it) continue;
        if (typeof it === "function") {{
            var fnTitle = typeof it.title === "string" && it.title.trim() ? it.title.trim() : "Action";
            out.push({{
                title: fnTitle,
                icon: typeof it.icon === "string" ? it.icon : null,
                separator: !!it.separator,
                stayVisible: !!it.stayVisible,
                after: typeof it.after === "string" ? it.after : null,
                hasPrimary: true,
                path: prefix.concat([i]),
                submenu: []
            }});
            continue;
        }}
        if (typeof it !== "object") continue;
        var sep = !!it.separator;
        var hasPrimary = (typeof it.code === "function") || (typeof it.url === "string" && !!it.url.trim()) || (typeof it.keyCombo === "string" && !!it.keyCombo.trim());
        var subArr = __mioclip_resolve_submenu(it, __mioclip_input, __mioclip_options, __mioclip_context);
        var path = prefix.concat([i]);
        var sub = collect(subArr, path, depth + 1);
        if (sep && !hasPrimary && sub.length === 0) {{
            if (out.length > 0 && !out[out.length - 1].separator) {{
                out.push({{ title: "", icon: null, separator: true, stayVisible: false, after: null, hasPrimary: false, path: [], submenu: [] }});
            }}
            continue;
        }}
        if (!hasPrimary && sub.length === 0) continue;
        var title = typeof it.title === "string" ? it.title : "";
        if (!title && def && typeof def.name === "string") title = def.name;
        if (!title) title = "Action";
        var after = typeof it.after === "string" ? it.after : (typeof def.after === "string" ? def.after : null);
        out.push({{
            title: title,
            icon: typeof it.icon === "string" ? it.icon : (typeof def.icon === "string" ? def.icon : null),
            separator: sep,
            stayVisible: !!it.stayVisible,
            after: after,
            hasPrimary: hasPrimary,
            path: path,
            submenu: sub
        }});
    }}
    return out;
}}
return JSON.stringify(collect(list, [], 0));
}})()"#
    );

    context.with(|ctx| -> Result<Vec<DynamicModuleAction>, ExecError> {
        let val: rquickjs::Value = ctx.eval(runner).map_err(|e| {
            let msg = e.to_string();
            if msg.contains("interrupted") {
                ExecError::ScriptTimeout
            } else {
                ExecError::JavaScript(msg)
            }
        })?;
        let json_str = val
            .as_string()
            .ok_or_else(|| ExecError::JavaScript("module populate did not return JSON".into()))?
            .to_string()
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let raw_items: Vec<DynamicModuleAction> = serde_json::from_str(&json_str)
            .map_err(|e| ExecError::JavaScript(format!("invalid module actions JSON: {e}")))?;

        // Merge standalone separator markers onto the next real item.
        let mut out = Vec::new();
        let mut pending_sep = false;
        for mut item in raw_items {
            if item.separator && !item.has_primary && item.submenu.is_empty() {
                pending_sep = !out.is_empty();
                continue;
            }
            if pending_sep {
                item.separator = true;
                pending_sep = false;
            }
            out.push(item);
        }
        Ok(out)
    })
}

fn build_typed_options_value(inv: &Invocation<'_>) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (k, v) in inv.options {
        let is_bool_opt = inv.boolean_options.is_none_or(|set| set.contains(k));
        let is_num_opt = inv.number_options.is_some_and(|set| set.contains(k));
        if is_bool_opt && (v == "1" || v.eq_ignore_ascii_case("true")) {
            map.insert(k.clone(), serde_json::Value::Bool(true));
        } else if is_bool_opt && (v == "0" || v.eq_ignore_ascii_case("false")) {
            map.insert(k.clone(), serde_json::Value::Bool(false));
        } else if is_num_opt
            && let Ok(num) = v.trim().parse::<f64>()
            && num.is_finite()
        {
            if let Some(n) = serde_json::Number::from_f64(num) {
                map.insert(k.clone(), serde_json::Value::Number(n));
                continue;
            }
            map.insert(k.clone(), serde_json::Value::String(v.clone()));
        } else {
            map.insert(k.clone(), serde_json::Value::String(v.clone()));
        }
    }
    serde_json::Value::Object(map)
}

/// Executes the clicked action (at `action_path`) of a PopClip JS module using
/// the full QuickJS host environment (network, run, spawn, showText, secrets).
pub fn execute_module_action(
    source: &ScriptSource,
    base: Option<&Path>,
    action_path: &[usize],
    fallback_after: Option<Step>,
    restore_pasteboard: bool,
    secret_options: Option<&std::collections::HashSet<String>>,
    inv: &Invocation<'_>,
) -> Result<Effect, ExecError> {
    let transformed = prepare_module_source(source, base)?;
    let module_json = serde_json::to_string(&transformed).unwrap_or_else(|_| "\"\"".into());
    let path_json = serde_json::to_string(action_path).unwrap_or_else(|_| "[0]".into());
    let secret_keys: Vec<&str> = secret_options
        .map(|s| s.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let secret_keys_json = serde_json::to_string(&secret_keys).unwrap_or_else(|_| "[]".into());

    let wrapper = format!(
        r#"
var module = {{ exports: {{}} }};
var exports = module.exports;
globalThis.defineExtension = function(def) {{ module.exports = def; return def; }};
{MODULE_HELPERS_JS}
eval({module_json});
var __def = (module.exports && module.exports.default) ? module.exports.default : module.exports;
var __path = {path_json};
var __secretKeys = {secret_keys_json};
var __mioclip_pop_options = Object.assign({{}}, mioclip.options);
for (var __sk = 0; __sk < __secretKeys.length; __sk++) {{
    delete __mioclip_pop_options[__secretKeys[__sk]];
}}
var __curList = __mioclip_normalize_actions(__def, mioclip.input, __mioclip_pop_options, mioclip.context);
var __target = null;
for (var __i = 0; __i < __path.length; __i++) {{
    var __idx = __path[__i];
    __target = __curList[__idx];
    if (!__target) break;
    if (__i + 1 < __path.length) {{
        __curList = __mioclip_resolve_submenu(__target, mioclip.input, __mioclip_pop_options, mioclip.context);
    }}
}}
if (!__target) {{
    mioclip.showFailure("Action not found");
    return;
}}
if (typeof __target === "function") {{
    return await __target(mioclip.input, mioclip.options, mioclip.context);
}}
if (typeof __target.code === "function") {{
    return await __target.code(mioclip.input, mioclip.options, mioclip.context);
}}
if (typeof __target.url === "string" && __target.url.trim()) {{
    var __u = __target.url.replace(/\*\*\*/g, encodeURIComponent(mioclip.input.text.trim()));
    mioclip.openUrl(__u);
    return;
}}
if (typeof __target.keyCombo === "string" && __target.keyCombo.trim()) {{
    mioclip.pressKey(__target.keyCombo);
    return;
}}
"#
    );

    let outcome = javascript::run_outcome(&ScriptSource::Inline(wrapper), base, None, inv)?;
    if outcome.show_settings {
        return Ok(Effect::ShowSettings);
    }
    if outcome.failure_status {
        return Ok(Effect::ShowStatus { ok: false });
    }
    if let Some(img) = outcome.show_image {
        return Ok(Effect::ShowImage {
            svg: img.svg,
            data_uri: img.data_uri,
            file_path: img.file_path,
            caption: img.caption,
            width: img.width,
            height: img.height,
            window: img.window,
        });
    }
    match fallback_after {
        Some(step) => steps::after(step, outcome.text.as_deref(), inv, restore_pasteboard),
        None if outcome.explicit_show => {
            Ok(outcome
                .text
                .map_or(Effect::None, |text| Effect::ShowResult {
                    text,
                    pastable: outcome.show_preview && inv.can_paste,
                    large: outcome.show_large,
                    preview: outcome.show_preview,
                    window: outcome.show_window,
                }))
        }
        None => Ok(Effect::None),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mioclip_ext::keycombo::Modifiers;
    use mioclip_ext::model::ScriptSource;

    use super::{execute_module_action, populate_module};
    use crate::{Effect, Invocation};

    fn test_inv<'a>(text: &'a str, options: &'a HashMap<String, String>) -> Invocation<'a> {
        Invocation {
            full_text: text,
            matched: text,
            html: None,
            markdown: None,
            options,
            boolean_options: None,
            number_options: None,
            item: None,
            modifiers: Modifiers::default(),
            can_paste: true,
            can_cut: true,
            app_name: "TestApp",
            process: "test.exe",
            copy_shortcut: Default::default(),
            paste_shortcut: Default::default(),
            paste_settle_ms: None,
        }
    }

    #[test]
    fn define_extension_dynamic_calculator_populates_and_executes() {
        let src = ScriptSource::Inline(
            r#"
defineExtension({
    name: "Calc",
    actions: (input) => {
        if (!/^\d+\s*[+\-*/]\s*\d+$/.test(input.text.trim())) return [];
        const val = String(eval(input.text.trim()));
        return [{
            title: `= ${val}`,
            icon: `text:= ${val}`,
            code: () => popclip.showText(val, { style: "large" })
        }];
    }
});
"#
            .into(),
        );
        let opts = HashMap::new();
        let non_math = test_inv("hello world", &opts);
        assert!(
            populate_module(&src, None, &non_math, 50)
                .unwrap()
                .is_empty()
        );

        let math = test_inv("12 * 34", &opts);
        let actions = populate_module(&src, None, &math, 50).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].title, "= 408");
        assert!(actions[0].has_primary);

        let eff =
            execute_module_action(&src, None, &actions[0].path, None, false, None, &math).unwrap();
        assert_eq!(
            eff,
            Effect::ShowResult {
                text: "408".into(),
                pastable: false,
                large: true,
                preview: false,
                window: Default::default(),
            }
        );
    }

    #[test]
    fn dynamic_submenu_function_populates_and_runs_child() {
        let src = ScriptSource::Inline(
            r#"
exports.actions = (input) => [{
    title: "Cases",
    submenu: () => [
        { title: "Upper", code: () => popclip.showText(input.text.toUpperCase()) },
        { title: "Lower", code: () => popclip.showText(input.text.toLowerCase()) }
    ]
}];
"#
            .into(),
        );
        let opts = HashMap::new();
        let inv = test_inv("AbC", &opts);
        let actions = populate_module(&src, None, &inv, 50).unwrap();
        assert_eq!(actions.len(), 1);
        assert!(!actions[0].has_primary);
        assert_eq!(actions[0].submenu.len(), 2);
        assert_eq!(actions[0].submenu[1].title, "Lower");

        let eff = execute_module_action(&src, None, &[0, 1], None, false, None, &inv).unwrap();
        assert_eq!(
            eff,
            Effect::ShowResult {
                text: "abc".into(),
                pastable: false,
                large: false,
                preview: false,
                window: Default::default(),
            }
        );
    }

    #[test]
    fn infinite_loop_in_populate_times_out_safely() {
        let src = ScriptSource::Inline("exports.actions = () => { while (true) {} };".into());
        let opts = HashMap::new();
        let inv = test_inv("hi", &opts);
        let start = std::time::Instant::now();
        let res = populate_module(&src, None, &inv, 50);
        assert!(res.is_err());
        assert!(start.elapsed().as_millis() < 1500);
    }
}
