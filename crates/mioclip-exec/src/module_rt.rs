//! PopClip JavaScript module runtime (`module:` / `defineExtension` / CommonJS / ESM).
//!
//! Two execution phases:
//! 1. [`populate_module`]: fast, side-effect-free popup-time evaluation enforcing a
//!    strict interrupt deadline (default 50ms) and memory cap so dynamic `actions()`
//!    and `submenu()` never stall the toolbar.
//! 2. [`execute_module_action`]: click-time execution running inside the full
//!    QuickJS host environment from [`crate::javascript`], with `async/await`,
//!    `fetch`, `run`, `spawn`, `showText`, and full options (incl. secrets).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use rquickjs::{Context, Runtime};
use serde::{Deserialize, Serialize};

use mioclip_ext::model::{ScriptSource, Step};

use crate::{Effect, ExecError, Invocation, javascript, steps};

const POPULATE_MEMORY_LIMIT: usize = 16 * 1024 * 1024;
const MAX_DYNAMIC_ITEMS: usize = 24;
const MAX_DYNAMIC_DEPTH: usize = 4;
const MAX_CACHED_POPULATE_VMS: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum PopulateVmKey {
    File {
        path: PathBuf,
        modified: Option<SystemTime>,
        len: u64,
    },
    Inline(String),
}

struct CachedPopulateVm {
    // Keep `context` declared before `runtime` so Rust drops the Context first.
    context: Context,
    runtime: Runtime,
    last_used: u64,
}

#[derive(Default)]
struct PopulateVmCache {
    entries: HashMap<PopulateVmKey, CachedPopulateVm>,
    clock: u64,
}

impl PopulateVmCache {
    fn take(&mut self, key: &PopulateVmKey) -> Option<CachedPopulateVm> {
        self.entries.remove(key)
    }

    fn insert(&mut self, key: PopulateVmKey, mut vm: CachedPopulateVm) {
        if !self.entries.contains_key(&key)
            && self.entries.len() >= MAX_CACHED_POPULATE_VMS
            && let Some(evict_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&evict_key);
        }
        self.clock = self.clock.wrapping_add(1);
        vm.last_used = self.clock;
        self.entries.insert(key, vm);
    }
}

thread_local! {
    static POPULATE_VM_CACHE: RefCell<PopulateVmCache> = RefCell::new(PopulateVmCache::default());
}

fn resolve_populate_vm_key(
    source: &ScriptSource,
    base: Option<&Path>,
) -> Result<PopulateVmKey, ExecError> {
    match source {
        ScriptSource::Inline(code) => Ok(PopulateVmKey::Inline(code.clone())),
        ScriptSource::File(file_name) => {
            let path = crate::resolve_script_file(base, file_name)?;
            let meta = std::fs::metadata(&path).map_err(|e| ExecError::Io(e.to_string()))?;
            Ok(PopulateVmKey::File {
                path,
                modified: meta.modified().ok(),
                len: meta.len(),
            })
        }
    }
}

fn parse_dynamic_actions_json(json_str: &str) -> Result<Vec<DynamicModuleAction>, ExecError> {
    let raw_items: Vec<DynamicModuleAction> = serde_json::from_str(json_str)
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
}

fn map_js_call_error(ctx: &rquickjs::Ctx<'_>, e: rquickjs::Error) -> ExecError {
    let exc = ctx.catch();
    let msg = exc
        .as_exception()
        .and_then(|ex| ex.message())
        .unwrap_or_else(|| e.to_string());
    if msg.contains("interrupted") {
        ExecError::ScriptTimeout
    } else {
        ExecError::JavaScript(msg)
    }
}

fn invoke_populate_fn(
    vm: &CachedPopulateVm,
    input_json: &str,
    options_json: &str,
    context_json: &str,
    modifiers_json: &str,
    timeout_ms: u64,
) -> Result<Vec<DynamicModuleAction>, ExecError> {
    let started = Instant::now();
    let budget = timeout_ms.max(10);
    vm.runtime.set_interrupt_handler(Some(Box::new(move || {
        started.elapsed().as_millis() as u64 > budget
    })));
    let res = vm
        .context
        .with(|ctx| -> Result<Vec<DynamicModuleAction>, ExecError> {
            let func: rquickjs::Function = ctx
                .globals()
                .get("__mioclip_populate")
                .map_err(|e| map_js_call_error(&ctx, e))?;
            let val: rquickjs::Value = func
                .call((input_json, options_json, context_json, modifiers_json))
                .map_err(|e| map_js_call_error(&ctx, e))?;
            let json_str = val
                .as_string()
                .ok_or_else(|| ExecError::JavaScript("module populate did not return JSON".into()))?
                .to_string()
                .map_err(|e| ExecError::JavaScript(e.to_string()))?;
            parse_dynamic_actions_json(&json_str)
        });
    vm.runtime.set_interrupt_handler(None);
    res
}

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
            let path = crate::resolve_script_file(base, file_name)?;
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

/// Builds the serialized `mioclip.input` JSON once so callers populating
/// multiple dynamic modules for the same selection can reuse it.
pub fn build_populate_input_json(inv: &Invocation<'_>) -> String {
    serde_json::to_string(&javascript::build_input_json(inv)).unwrap_or_else(|_| "{}".into())
}

/// Evaluates a PopClip JS module at popup time with a strict timeout and no side effects.
/// Callers must pass only non-secret options in `inv.options`.
pub fn populate_module(
    source: &ScriptSource,
    base: Option<&Path>,
    inv: &Invocation<'_>,
    timeout_ms: u64,
) -> Result<Vec<DynamicModuleAction>, ExecError> {
    populate_module_with_input_json(source, base, inv, None, timeout_ms)
}

/// Evaluates a PopClip JS module at popup time, optionally reusing a
/// precomputed `mioclip.input` JSON string from [`build_populate_input_json`].
/// Callers must pass only non-secret options in `inv.options`.
pub fn populate_module_with_input_json(
    source: &ScriptSource,
    base: Option<&Path>,
    inv: &Invocation<'_>,
    precomputed_input_json: Option<&str>,
    timeout_ms: u64,
) -> Result<Vec<DynamicModuleAction>, ExecError> {
    let key = resolve_populate_vm_key(source, base)?;
    let input_json = precomputed_input_json
        .map(str::to_owned)
        .unwrap_or_else(|| build_populate_input_json(inv));
    let context_json = serde_json::to_string(&javascript::build_context_json(inv, base))
        .unwrap_or_else(|_| "{}".into());
    let modifiers_json = serde_json::to_string(&javascript::build_modifiers_json(inv))
        .unwrap_or_else(|_| "{}".into());
    let options_json =
        serde_json::to_string(&build_typed_options_value(inv)).unwrap_or_else(|_| "{}".into());

    // Remove while executing so the thread-local RefCell is never held across JS
    // evaluation and any error or timeout automatically evicts the VM.
    if let Some(vm) = POPULATE_VM_CACHE.with(|cache| cache.borrow_mut().take(&key)) {
        let actions = invoke_populate_fn(
            &vm,
            &input_json,
            &options_json,
            &context_json,
            &modifiers_json,
            timeout_ms,
        )?;
        POPULATE_VM_CACHE.with(|cache| cache.borrow_mut().insert(key, vm));
        return Ok(actions);
    }

    let transformed = prepare_module_source(source, base)?;
    let runtime = Runtime::new().map_err(|e| ExecError::JavaScript(e.to_string()))?;
    runtime.set_memory_limit(POPULATE_MEMORY_LIMIT);
    let context = Context::full(&runtime).map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let bootstrap = format!(
        r#"(function(moduleCode, inJson, optJson, ctxJson, modJson) {{
var module = {{ exports: {{}} }};
var exports = module.exports;
var __mioclip_input = JSON.parse(inJson);
var __mioclip_options = JSON.parse(optJson);
var __mioclip_context = JSON.parse(ctxJson);
var __mioclip_modifiers = JSON.parse(modJson);
var __mioclip_loading = true;
var __mioclip_touched_during_load = false;
var noop = function() {{ return false; }};
function __mioclip_mark_touch() {{
    if (__mioclip_loading) __mioclip_touched_during_load = true;
}}
globalThis.mioclip = {{
    copy: noop, copyText: noop, paste: noop, pasteText: noop,
    readClipboard: function() {{ return ""; }},
    openUrl: noop, openPath: noop, openHtml: noop, pressKey: noop, showText: noop,
    showSuccess: noop, showFailure: noop, showSettings: noop,
    sleep: noop, wait: noop,
    clipboard: {{ read: function() {{ return ""; }}, write: noop, get text() {{ return ""; }}, set text(v) {{}} }},
    run: function() {{ return {{ stdout: "", stderr: "", code: -1 }}; }},
    spawn: function() {{ return {{ ok: false, pid: 0, error: "disabled during populate" }}; }},
    fetch: function() {{ throw new Error("network disabled during populate"); }},
    download: function() {{ throw new Error("network disabled during populate"); }},
    downloadAll: function() {{ throw new Error("network disabled during populate"); }},
    storage: {{
        get: function() {{ return null; }},
        set: noop,
        remove: noop,
        clear: noop,
        keys: function() {{ return []; }},
        sync: {{
            get: function() {{ return null; }},
            set: noop,
            remove: noop,
            clear: noop,
            keys: function() {{ return []; }}
        }},
        secret: {{
            get: function() {{ throw new Error("secret storage disabled during populate"); }},
            set: function() {{ throw new Error("secret storage disabled during populate"); }},
            remove: function() {{ throw new Error("secret storage disabled during populate"); }},
            clear: function() {{ throw new Error("secret storage disabled during populate"); }},
            keys: function() {{ throw new Error("secret storage disabled during populate"); }}
        }}
    }}
}};
Object.defineProperty(globalThis.mioclip, "input", {{
    enumerable: true,
    configurable: true,
    get: function() {{ __mioclip_mark_touch(); return __mioclip_input; }},
    set: function(v) {{ __mioclip_mark_touch(); __mioclip_input = v; }}
}});
Object.defineProperty(globalThis.mioclip, "options", {{
    enumerable: true,
    configurable: true,
    get: function() {{ __mioclip_mark_touch(); return __mioclip_options; }},
    set: function(v) {{ __mioclip_mark_touch(); __mioclip_options = v; }}
}});
Object.defineProperty(globalThis.mioclip, "context", {{
    enumerable: true,
    configurable: true,
    get: function() {{ __mioclip_mark_touch(); return __mioclip_context; }},
    set: function(v) {{ __mioclip_mark_touch(); __mioclip_context = v; }}
}});
Object.defineProperty(globalThis.mioclip, "modifiers", {{
    enumerable: true,
    configurable: true,
    get: function() {{ __mioclip_mark_touch(); return __mioclip_modifiers; }},
    set: function(v) {{ __mioclip_mark_touch(); __mioclip_modifiers = v; }}
}});
Object.defineProperty(globalThis.mioclip, "process", {{
    enumerable: true,
    configurable: true,
    get: function() {{ __mioclip_mark_touch(); return __mioclip_context ? __mioclip_context.process : ""; }}
}});
globalThis.mioclip.pasteboard = globalThis.mioclip.clipboard;
globalThis.popclip = globalThis.mioclip;
globalThis.pasteboard = globalThis.mioclip.clipboard;
globalThis.defineExtension = function(def) {{ module.exports = def; return def; }};
globalThis.console = {{ log: noop, debug: noop, info: noop, warn: noop, error: noop }};
{MODULE_HELPERS_JS}
function resolveTitle(v) {{
    if (typeof v === "string") return v.trim();
    if (v && typeof v === "object" && !Array.isArray(v)) {{
        var lang = (__mioclip_context && typeof __mioclip_context.language === "string") ? __mioclip_context.language : "";
        if (lang && typeof v[lang] === "string" && v[lang].trim()) return v[lang].trim();
        var prefix = lang ? lang.split("-")[0] : "";
        if (prefix && typeof v[prefix] === "string" && v[prefix].trim()) return v[prefix].trim();
        if (typeof v["zh-CN"] === "string" && v["zh-CN"].trim()) return v["zh-CN"].trim();
        if (typeof v.en === "string" && v.en.trim()) return v.en.trim();
        var keys = Object.keys(v);
        for (var ki = 0; ki < keys.length; ki++) {{
            if (typeof v[keys[ki]] === "string" && v[keys[ki]].trim()) return v[keys[ki]].trim();
        }}
    }}
    return "";
}}
function collect(arr, prefix, depth) {{
    var out = [];
    if (!Array.isArray(arr) || depth > {MAX_DYNAMIC_DEPTH}) return out;
    var limit = Math.min(arr.length, {MAX_DYNAMIC_ITEMS});
    for (var i = 0; i < limit; i++) {{
        var it = arr[i];
        if (!it) continue;
        if (typeof it === "function") {{
            var fnTitle = resolveTitle(it.title) || "Action";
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
        var title = resolveTitle(it.title);
        if (!title && __mioclip_def) title = resolveTitle(__mioclip_def.name);
        if (!title) title = "Action";
        var after = typeof it.after === "string" ? it.after : (__mioclip_def && typeof __mioclip_def.after === "string" ? __mioclip_def.after : null);
        out.push({{
            title: title,
            icon: typeof it.icon === "string" ? it.icon : (__mioclip_def && typeof __mioclip_def.icon === "string" ? __mioclip_def.icon : null),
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
eval(moduleCode);
var __mioclip_def = (module.exports && module.exports.default) ? module.exports.default : module.exports;
__mioclip_loading = false;
globalThis.__mioclip_cacheable = !__mioclip_touched_during_load;
function __mioclip_run_current() {{
    var list = __mioclip_normalize_actions(__mioclip_def, __mioclip_input, __mioclip_options, __mioclip_context);
    return JSON.stringify(collect(list, [], 0));
}}
globalThis.__mioclip_populate = function(nextInJson, nextOptJson, nextCtxJson, nextModJson) {{
    __mioclip_input = JSON.parse(nextInJson);
    __mioclip_options = JSON.parse(nextOptJson);
    __mioclip_context = JSON.parse(nextCtxJson);
    __mioclip_modifiers = JSON.parse(nextModJson);
    return __mioclip_run_current();
}};
return __mioclip_run_current();
}})"#
    );

    // Start the interrupt clock right before JS evaluation so host Context/JSON setup
    // under CPU contention does not eat into the module's execution budget.
    let started = Instant::now();
    let budget = timeout_ms.max(10);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        started.elapsed().as_millis() as u64 > budget
    })));

    let res = context.with(
        |ctx| -> Result<(Vec<DynamicModuleAction>, bool), ExecError> {
            let init_fn: rquickjs::Function = ctx
                .eval(bootstrap)
                .map_err(|e| map_js_call_error(&ctx, e))?;
            let val: rquickjs::Value = init_fn
                .call((
                    transformed.as_str(),
                    input_json.as_str(),
                    options_json.as_str(),
                    context_json.as_str(),
                    modifiers_json.as_str(),
                ))
                .map_err(|e| map_js_call_error(&ctx, e))?;
            let json_str = val
                .as_string()
                .ok_or_else(|| ExecError::JavaScript("module populate did not return JSON".into()))?
                .to_string()
                .map_err(|e| ExecError::JavaScript(e.to_string()))?;
            let actions = parse_dynamic_actions_json(&json_str)?;
            let cacheable = ctx
                .globals()
                .get::<_, bool>("__mioclip_cacheable")
                .unwrap_or(false);
            Ok((actions, cacheable))
        },
    );
    runtime.set_interrupt_handler(None);

    let (actions, cacheable) = res?;
    if cacheable {
        POPULATE_VM_CACHE.with(|cache| {
            cache.borrow_mut().insert(
                key,
                CachedPopulateVm {
                    context,
                    runtime,
                    last_used: 0,
                },
            );
        });
    }
    Ok(actions)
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
    if let Some(doc) = outcome.show_card {
        return Ok(Effect::ShowCard(Box::new(doc)));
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

/// Statelessly dispatches a declarative UI event (`onUIAction` or fallback `code`)
/// to a PopClip JS module without keeping a persistent JS VM alive.
pub fn execute_module_card_event(
    source: &ScriptSource,
    base: Option<&Path>,
    event: &crate::card::CardEventPayload,
    secret_options: Option<&std::collections::HashSet<String>>,
    inv: &Invocation<'_>,
) -> Result<Effect, ExecError> {
    let transformed = prepare_module_source(source, base)?;
    let module_json = serde_json::to_string(&transformed).unwrap_or_else(|_| "\"\"".into());
    let event_json = serde_json::to_string(event).unwrap_or_else(|_| "{}".into());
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
var __ev = {event_json};
var __secretKeys = {secret_keys_json};
var __mioclip_pop_options = Object.assign({{}}, mioclip.options);
for (var __sk = 0; __sk < __secretKeys.length; __sk++) {{
    delete __mioclip_pop_options[__secretKeys[__sk]];
}}
mioclip.input.uiEvent = __ev;
popclip.input.uiEvent = __ev;
if (__def && typeof __def.onUIAction === "function") {{
    return await __def.onUIAction(__ev, mioclip.options, mioclip.context);
}}
var __curList = __mioclip_normalize_actions(__def, mioclip.input, __mioclip_pop_options, mioclip.context);
var __first = __curList[0];
if (typeof __first === "function") {{
    return await __first(mioclip.input, mioclip.options, mioclip.context);
}}
if (__first && typeof __first.code === "function") {{
    return await __first.code(mioclip.input, mioclip.options, mioclip.context);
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
    if let Some(doc) = outcome.show_card {
        return Ok(Effect::ShowCard(Box::new(doc)));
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
    if outcome.explicit_show {
        return Ok(outcome
            .text
            .map_or(Effect::None, |text| Effect::ShowResult {
                text,
                pastable: outcome.show_preview && inv.can_paste,
                large: outcome.show_large,
                preview: outcome.show_preview,
                window: outcome.show_window,
            }));
    }
    Ok(Effect::None)
}

/// Statelessly opens an extension's custom settings UI (`exports.settingsUI`)
/// or dispatches a settings UI event (`exports.onSettingsAction` / `exports.onUIAction`).
pub fn execute_module_settings_ui(
    source: &ScriptSource,
    base: Option<&Path>,
    event: Option<&crate::card::CardEventPayload>,
    secret_options: Option<&std::collections::HashSet<String>>,
    inv: &Invocation<'_>,
) -> Result<Effect, ExecError> {
    let transformed = prepare_module_source(source, base)?;
    let module_json = serde_json::to_string(&transformed).unwrap_or_else(|_| "\"\"".into());
    let event_json = event
        .map(|ev| serde_json::to_string(ev).unwrap_or_else(|_| "null".into()))
        .unwrap_or_else(|| "null".into());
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
var __ev = {event_json};
var __secretKeys = {secret_keys_json};
var __mioclip_pop_options = Object.assign({{}}, mioclip.options);
for (var __sk = 0; __sk < __secretKeys.length; __sk++) {{
    delete __mioclip_pop_options[__secretKeys[__sk]];
}}
var __shown = false;
var __patched = false;
var __origShow = mioclip.showUI;
var __origPatch = mioclip.patchUI;
mioclip.showUI = function(d) {{
    __shown = true;
    return __origShow(d);
}};
mioclip.patchUI = function() {{
    __patched = true;
    return __origPatch.apply(mioclip, arguments);
}};
if (__ev === null) {{
    if (!__def || typeof __def.settingsUI !== "function") {{
        return null;
    }}
    var __ret = await __def.settingsUI(mioclip.options, mioclip.context);
    if (!__shown && __ret && typeof __ret === "object" && (__ret.blocks || __ret.header || __ret.footer)) {{
        __origShow(__ret);
    }}
}} else {{
    mioclip.input.uiEvent = __ev;
    popclip.input.uiEvent = __ev;
    var __handler = (__def && typeof __def.onSettingsAction === "function")
        ? __def.onSettingsAction
        : ((__def && typeof __def.onUIAction === "function") ? __def.onUIAction : null);
    if (!__handler) {{
        return null;
    }}
    var __evRet = await __handler(__ev, mioclip.options, mioclip.context);
    if (!__shown && !__patched && __evRet && typeof __evRet === "object" && (__evRet.blocks || __evRet.header || __evRet.footer)) {{
        __origShow(__evRet);
    }}
}}
"#
    );

    let outcome = javascript::run_outcome(&ScriptSource::Inline(wrapper), base, None, inv)?;
    if outcome.failure_status {
        return Ok(Effect::ShowStatus { ok: false });
    }
    if let Some(doc) = outcome.show_card {
        return Ok(Effect::ShowCard(Box::new(doc)));
    }
    Ok(Effect::None)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mioclip_ext::keycombo::Modifiers;
    use mioclip_ext::model::ScriptSource;

    use super::{execute_module_action, execute_module_card_event, populate_module};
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

    fn installed_extension_main_js(pkg_dir: &str) -> Option<std::path::PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| {
                    let p = std::path::PathBuf::from(h);
                    #[cfg(target_os = "macos")]
                    {
                        p.join("Library/Application Support")
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        p.join(".local/share")
                    }
                })
            })?;
        let path = base
            .join("com.unifan.mioclip")
            .join("extensions")
            .join(pkg_dir)
            .join("main.js");
        path.is_file().then_some(path)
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
            populate_module(&src, None, &non_math, 300)
                .unwrap()
                .is_empty()
        );

        let math = test_inv("12 * 34", &opts);
        let actions = populate_module(&src, None, &math, 300).unwrap();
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
        let actions = populate_module(&src, None, &inv, 300).unwrap();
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

    #[test]
    fn module_card_event_invokes_on_card_action_with_values_and_state() {
        let src = ScriptSource::Inline(
            r#"
exports.actions = () => [{ title: "Card", code: () => {} }];
exports.onUIAction = (ev, opts) => {
    mioclip.patchUI("deepl", {
        status: "ok",
        children: [mioclip.ui.text(ev.action + ":" + ev.values.to + ":" + ev.state.seed + ":" + opts.key)]
    });
    mioclip.showUI({
        blocks: [mioclip.ui.text(ev.event + "|" + ev.text)]
    });
};
"#
            .into(),
        );
        let mut opts = HashMap::new();
        opts.insert("key".into(), "K".into());
        let inv = test_inv("hello", &opts);
        let mut values = HashMap::new();
        values.insert("to".into(), serde_json::json!("en"));
        let ev = crate::card::CardEventPayload {
            event: "press".into(),
            component: "button".into(),
            id: "retry".into(),
            action: Some("retry".into()),
            payload: Some(serde_json::json!("deepl")),
            value: None,
            values,
            state: serde_json::json!({ "seed": 7 }),
            text: "hello".into(),
        };
        let updates = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let u_cb = std::sync::Arc::clone(&updates);
        let eff = crate::with_live_card(
            std::sync::Arc::new(move |u, _ign| u_cb.lock().unwrap().push(u)),
            || execute_module_card_event(&src, None, &ev, None, &inv).unwrap(),
        );
        assert!(matches!(eff, Effect::None));
        let list = updates.lock().unwrap();
        assert_eq!(list.len(), 2);
        match &list[0] {
            crate::ui::UiUpdate::Batch { ops, .. } => {
                assert_eq!(ops.len(), 2);
                match &ops[0] {
                    crate::ui::UiOp::PatchNode { id, patch } => {
                        assert_eq!(id, "deepl");
                        assert_eq!(patch.status.as_option().map(String::as_str), Some("ok"));
                    }
                    other => panic!("expected PatchNode, got {other:?}"),
                }
                match &ops[1] {
                    crate::ui::UiOp::ReplaceChildren { id, children } => {
                        assert_eq!(id, "deepl");
                        assert_eq!(
                            children[0],
                            serde_json::from_value(serde_json::json!({
                                "type": "text",
                                "text": "retry:en:7:K"
                            }))
                            .unwrap()
                        );
                    }
                    other => panic!("expected ReplaceChildren, got {other:?}"),
                }
            }
            other => panic!("expected batch, got {other:?}"),
        }
    }

    #[test]
    fn execute_module_settings_ui_returns_doc_and_handles_events() {
        use super::execute_module_settings_ui;
        let opts = HashMap::new();
        let inv = test_inv("", &opts);
        let src = ScriptSource::Inline(
            r#"
exports.settingsUI = function() {
    var cur = mioclip.storage.sync.get("flag");
    return {
        title: "Custom Settings",
        blocks: [
            mioclip.ui.toggle("t1", !!cur, { label: "Enable Feature", on: { toggle: { action: "flip" } } })
        ]
    };
};
exports.onSettingsAction = function(ev) {
    if (ev.action === "flip") {
        mioclip.storage.sync.set("flag", !!ev.value);
        mioclip.toast("Saved flag");
    }
};
"#
            .to_owned(),
        );
        let ext_id = "com.test.settings-ui".to_owned();
        let tmp =
            std::env::temp_dir().join(format!("mioclip-exec-settings-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let local_dir = tmp.join("local");
        let sync_dir = tmp.join("sync");
        let data_dir = tmp.join("data");

        let eff = crate::with_extension_scope(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || execute_module_settings_ui(&src, None, None, None, &inv).unwrap(),
        );
        match eff {
            Effect::ShowCard(doc) => {
                assert_eq!(doc.title.as_deref(), Some("Custom Settings"));
                assert_eq!(doc.blocks.len(), 1);
            }
            other => panic!("expected ShowCard, got {other:?}"),
        }

        let ev = crate::card::CardEventPayload {
            event: "toggle".to_owned(),
            component: "toggle".to_owned(),
            id: "t1".to_owned(),
            action: Some("flip".to_owned()),
            payload: None,
            value: Some(serde_json::json!(true)),
            values: HashMap::new(),
            state: serde_json::json!({}),
            text: String::new(),
        };
        let updates = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let u_cb = std::sync::Arc::clone(&updates);
        let eff2 = crate::with_extension_scope(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(data_dir),
            ext_id.clone(),
            || {
                crate::with_live_card(
                    std::sync::Arc::new(move |u, _ign| u_cb.lock().unwrap().push(u)),
                    || execute_module_settings_ui(&src, None, Some(&ev), None, &inv).unwrap(),
                )
            },
        );
        assert!(matches!(eff2, Effect::None));
        let stored = crate::storage::get(&sync_dir, &ext_id, "flag").unwrap();
        assert_eq!(stored, serde_json::json!(true));
        let _ = std::fs::remove_dir_all(&tmp);
        let list = updates.lock().unwrap();
        assert!(matches!(
            list.first(),
            Some(crate::ui::UiUpdate::Batch { ops, .. })
                if matches!(ops.first(), Some(crate::ui::UiOp::Toast { message, .. }) if message == "Saved flag")
        ));
    }

    #[test]
    fn multi_translate_extension_full_lifecycle_in_quickjs() {
        use super::execute_module_settings_ui;
        let Some(path) =
            installed_extension_main_js("pkg-com.mioclip.extension.multi-translate.mioclipext")
        else {
            return;
        };
        let code = std::fs::read_to_string(&path).unwrap();
        let src = ScriptSource::Inline(code);
        let opts = HashMap::new();
        let inv = test_inv("", &opts);
        let ext_id = "com.mioclip.extension.multi-translate".to_owned();
        let tmp =
            std::env::temp_dir().join(format!("mioclip-exec-mt-lifecycle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let local_dir = tmp.join("local");
        let sync_dir = tmp.join("sync");
        let data_dir = tmp.join("data");

        // 1. Open custom settings UI -> single-page reorderable engine list (no mt_tabs).
        let eff = crate::with_extension_scope(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || execute_module_settings_ui(&src, None, None, None, &inv).unwrap(),
        );
        let doc = match eff {
            Effect::ShowCard(doc) => doc,
            other => panic!("expected ShowCard, got {other:?}"),
        };
        assert_eq!(doc.title.as_deref(), Some("多引擎翻译设置"));
        assert!(
            doc.blocks.iter().any(|b| matches!(
                b,
                crate::ui::CardNode::Col {
                    common,
                    reorderable: true,
                    ..
                } if common.id.as_deref() == Some("engine_list")
            )),
            "expected reorderable engine_list col"
        );
        assert!(
            !doc.blocks
                .iter()
                .any(|b| matches!(b, crate::ui::CardNode::Tabs { .. })),
            "expected no top-level tabs"
        );

        // 2. Toggle DeepL on, reorder engines via drag event, push DeepL config subpage, save & pop.
        let ev_toggle = crate::card::CardEventPayload {
            event: "toggle".to_owned(),
            component: "toggle".to_owned(),
            id: "tg_deepl".to_owned(),
            action: Some("toggle_engine".to_owned()),
            payload: Some(serde_json::json!("deepl")),
            value: Some(serde_json::json!(true)),
            values: HashMap::new(),
            state: serde_json::json!({ "mode": "modal" }),
            text: String::new(),
        };
        let ev_reorder = crate::card::CardEventPayload {
            event: "reorder".to_owned(),
            component: "col".to_owned(),
            id: "engine_list".to_owned(),
            action: Some("reorder_engines".to_owned()),
            payload: None,
            value: Some(serde_json::json!({
                "itemId": "youdao",
                "fromIndex": 5,
                "toIndex": 4,
                "order": ["microsoft", "google", "bilibili", "deepl", "youdao", "deeplx"]
            })),
            values: HashMap::new(),
            state: serde_json::json!({ "mode": "modal" }),
            text: String::new(),
        };
        let ev_open_cfg = crate::card::CardEventPayload {
            event: "press".to_owned(),
            component: "button".to_owned(),
            id: "cfg_btn_deepl".to_owned(),
            action: Some("open_engine_config".to_owned()),
            payload: Some(serde_json::json!("deepl")),
            value: None,
            values: HashMap::new(),
            state: serde_json::json!({ "mode": "modal" }),
            text: String::new(),
        };
        let mut save_vals = HashMap::new();
        save_vals.insert(
            "inp_deepl_key".to_owned(),
            serde_json::json!("secret-key-123:fx"),
        );
        save_vals.insert(
            "inp_deepl_url".to_owned(),
            serde_json::json!("https://api-free.deepl.com/v2/translate"),
        );
        let ev_save = crate::card::CardEventPayload {
            event: "press".to_owned(),
            component: "button".to_owned(),
            id: "btn_save_engine_cfg".to_owned(),
            action: Some("save_engine_config".to_owned()),
            payload: Some(serde_json::json!("deepl")),
            value: None,
            values: save_vals,
            state: serde_json::json!({ "mode": "modal", "engineId": "deepl" }),
            text: String::new(),
        };

        let run_ev = |ev: &crate::card::CardEventPayload| {
            let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let cap_cb = std::sync::Arc::clone(&captured);
            crate::with_extension_scope(
                Some(local_dir.clone()),
                Some(sync_dir.clone()),
                Some(data_dir.clone()),
                ext_id.clone(),
                || {
                    crate::with_live_card(
                        std::sync::Arc::new(move |upd, _| {
                            cap_cb.lock().unwrap().push(upd);
                        }),
                        || {
                            execute_module_settings_ui(&src, None, Some(ev), None, &inv).unwrap();
                        },
                    );
                },
            );
            std::mem::take(&mut *captured.lock().unwrap())
        };
        run_ev(&ev_toggle);
        run_ev(&ev_reorder);
        let push_upds = run_ev(&ev_open_cfg);
        assert!(
            push_upds.iter().any(|u| matches!(
                u,
                crate::ui::UiUpdate::Batch { ops, .. }
                    if ops.iter().any(|op| matches!(
                        op,
                        crate::ui::UiOp::PushView { doc }
                            if doc.title.as_deref() == Some("DeepL 参数配置")
                    ))
            )),
            "expected PushView for DeepL config subpage, got {push_upds:?}"
        );
        let save_upds = run_ev(&ev_save);
        assert!(
            save_upds.iter().any(|u| matches!(
                u,
                crate::ui::UiUpdate::Batch { ops, .. }
                    if ops.iter().any(|op| matches!(op, crate::ui::UiOp::PopView))
            )),
            "expected PopView after saving engine config, got {save_upds:?}"
        );

        let prefs = crate::storage::get(&sync_dir, &ext_id, "mt_prefs").unwrap();
        assert!(!prefs.is_null(), "mt_prefs saved in sync");
        assert_eq!(prefs["enabled"]["deepl"], serde_json::json!(true));
        assert_eq!(
            prefs["order"],
            serde_json::json!([
                "microsoft",
                "google",
                "bilibili",
                "deepl",
                "youdao",
                "deeplx"
            ])
        );
        assert_eq!(
            prefs["deeplUrl"],
            serde_json::json!("https://api-free.deepl.com/v2/translate")
        );
        // Secret MUST stay strictly in OS-encrypted secret_storage, never inside sync or local cache!
        assert!(prefs.get("deeplKey").is_none());
        let secret_dir = local_dir.parent().unwrap().join("secret_storage");
        let secrets = crate::storage::secret_get(&secret_dir, &ext_id, "mt_secrets").unwrap();
        assert!(!secrets.is_null(), "mt_secrets saved in secret_storage");
        assert_eq!(secrets["deeplKey"], serde_json::json!("secret-key-123:fx"));
        #[cfg(target_os = "windows")]
        {
            let raw_secret_file = std::fs::read_to_string(
                secret_dir.join(format!("{}.json", crate::storage::sanitize_id(&ext_id))),
            )
            .unwrap();
            assert!(!raw_secret_file.contains("secret-key-123:fx"));
            assert!(raw_secret_file.contains(mioclip_core::secret::DPAPI_SCOPED_PREFIX));
        }
        assert!(
            crate::storage::get(&local_dir, &ext_id, "mt_secrets")
                .unwrap()
                .is_null(),
            "mt_secrets must not remain in plaintext local storage"
        );
        assert!(
            crate::storage::get(&sync_dir, &ext_id, "mt_secrets")
                .unwrap()
                .is_null()
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn populate_module_blocks_download_and_download_all() {
        let opts = HashMap::new();
        let inv = test_inv("hi", &opts);
        for call in [
            r#"mioclip.download("https://example.com/a.png", "a.png")"#,
            r#"mioclip.downloadAll([{ url: "https://example.com/a.png", path: "a.png" }])"#,
        ] {
            let src = ScriptSource::Inline(format!(
                "exports.actions = () => {{ {call}; return [{{ title: 'x', code: () => {{}} }}]; }};"
            ));
            assert!(
                populate_module(&src, None, &inv, 200).is_err(),
                "expected populate_module to reject {call}"
            );
            let caught_src = ScriptSource::Inline(format!(
                "exports.actions = () => {{ try {{ {call}; return [{{ title: 'no-err', code: () => {{}} }}]; }} catch (e) {{ return [{{ title: String(e && e.message ? e.message : e), code: () => {{}} }}]; }} }};"
            ));
            let items = populate_module(&caught_src, None, &inv, 200).unwrap();
            assert_eq!(items.len(), 1);
            assert!(
                items[0].title.contains("network disabled during populate"),
                "expected network disabled error for {call}, got: {}",
                items[0].title
            );
        }
    }

    #[test]
    fn populate_module_blocks_secret_storage() {
        let opts = HashMap::new();
        let inv = test_inv("hi", &opts);
        let src = ScriptSource::Inline(
            r#"exports.actions = () => { mioclip.storage.secret.get("k"); return [{ title: 'x', code: () => {} }]; };"#.into(),
        );
        assert!(populate_module(&src, None, &inv, 200).is_err());

        let caught_src = ScriptSource::Inline(
            r#"exports.actions = () => { try { mioclip.storage.secret.get("k"); return [{ title: 'no-err', code: () => {} }]; } catch (e) { return [{ title: String(e && e.message ? e.message : e), code: () => {} }]; } };"#.into(),
        );
        let items = populate_module(&caught_src, None, &inv, 200).unwrap();
        assert!(
            items[0]
                .title
                .contains("secret storage disabled during populate")
        );
    }

    #[test]
    fn multi_translate_multiple_openai_compatible_engines_lifecycle() {
        use super::execute_module_settings_ui;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let Some(path) =
            installed_extension_main_js("pkg-com.mioclip.extension.multi-translate.mioclipext")
        else {
            return;
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_clone = std::sync::Arc::clone(&seen_requests);
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 8192];
                let mut raw = Vec::new();
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    let s = String::from_utf8_lossy(&raw);
                    if let Some(pos) = s.find("\r\n\r\n") {
                        let headers = &s[..pos];
                        let content_len = headers
                            .lines()
                            .find_map(|l| {
                                let low = l.to_ascii_lowercase();
                                low.strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if raw.len() >= pos + 4 + content_len {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let reply_content = if text.contains("deepseek-chat") {
                    "<think>reasoning</think>\n你好（DeepSeek）"
                } else {
                    "你好（Ollama）"
                };
                seen_clone.lock().unwrap().push(text);
                let body = serde_json::json!({
                    "choices": [{ "message": { "role": "assistant", "content": reply_content } }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });

        let code = std::fs::read_to_string(&path).unwrap();
        let src = ScriptSource::Inline(code);
        let opts = HashMap::new();
        let inv = test_inv("hello", &opts);
        let ext_id = "com.mioclip.extension.multi-translate".to_owned();
        let tmp = std::env::temp_dir().join(format!("mioclip-exec-mt-ai-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let local_dir = tmp.join("local");
        let sync_dir = tmp.join("sync");
        let secret_dir = tmp.join("secret_storage");
        let data_dir = tmp.join("data");

        let make_ev = |action: &str,
                       payload: serde_json::Value,
                       values: HashMap<String, serde_json::Value>| {
            crate::card::CardEventPayload {
                event: "press".to_owned(),
                component: "button".to_owned(),
                id: "btn".to_owned(),
                action: Some(action.to_owned()),
                payload: Some(payload),
                value: None,
                values,
                state: serde_json::json!({ "mode": "modal" }),
                text: "hello".to_owned(),
            }
        };

        // 1. Add Engine 1: DeepSeek (with API key)
        let mut v1 = HashMap::new();
        v1.insert("inp_ai_name".into(), serde_json::json!("DeepSeek"));
        v1.insert(
            "inp_ai_url".into(),
            serde_json::json!(format!("http://{addr}")),
        );
        v1.insert("inp_ai_model".into(), serde_json::json!("deepseek-chat"));
        v1.insert("inp_ai_key".into(), serde_json::json!("sk-deepseek-test"));
        v1.insert(
            "inp_ai_prompt".into(),
            serde_json::json!("Translate into {targetLang}."),
        );
        crate::with_extension_scope_full(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || {
                execute_module_settings_ui(
                    &src,
                    None,
                    Some(&make_ev("save_openai_config", serde_json::json!(""), v1)),
                    None,
                    &inv,
                )
                .unwrap()
            },
        );

        // 2. Add Engine 2: Local Ollama (keyless)
        let mut v2 = HashMap::new();
        v2.insert("inp_ai_name".into(), serde_json::json!("Local Ollama"));
        v2.insert(
            "inp_ai_url".into(),
            serde_json::json!(format!("http://{addr}/v1")),
        );
        v2.insert("inp_ai_model".into(), serde_json::json!("qwen2.5:7b"));
        v2.insert("inp_ai_key".into(), serde_json::json!(""));
        crate::with_extension_scope_full(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || {
                execute_module_settings_ui(
                    &src,
                    None,
                    Some(&make_ev("save_openai_config", serde_json::json!(""), v2)),
                    None,
                    &inv,
                )
                .unwrap()
            },
        );

        // 3. Verify storage separation (sync holds metadata; secret holds DPAPI-encrypted key)
        let prefs = crate::storage::get(&sync_dir, &ext_id, "mt_prefs").unwrap();
        assert_eq!(prefs["customEngines"].as_array().unwrap().len(), 2);
        assert_eq!(prefs["enabled"]["ai_1"], serde_json::json!(true));
        assert_eq!(prefs["enabled"]["ai_2"], serde_json::json!(true));
        let secrets = crate::storage::secret_get(&secret_dir, &ext_id, "mt_secrets").unwrap();
        assert_eq!(
            secrets["aiKeys"]["ai_1"],
            serde_json::json!("sk-deepseek-test")
        );
        assert!(secrets["aiKeys"].get("ai_2").is_none());
        #[cfg(target_os = "windows")]
        {
            let raw_sec = std::fs::read_to_string(
                secret_dir.join(format!("{}.json", crate::storage::sanitize_id(&ext_id))),
            )
            .unwrap();
            assert!(!raw_sec.contains("sk-deepseek-test"));
            assert!(raw_sec.contains(mioclip_core::secret::DPAPI_SCOPED_PREFIX));
        }
        let raw_sync = std::fs::read_to_string(
            sync_dir.join(format!("{}.json", crate::storage::sanitize_id(&ext_id))),
        )
        .unwrap();
        assert!(!raw_sync.contains("sk-deepseek-test"));

        // 4. Reorder ai_1 to front, disable built-ins so only ai_1 & ai_2 run against local mock server
        let mut only_ai_prefs = prefs.clone();
        for b in [
            "microsoft",
            "google",
            "bilibili",
            "deepl",
            "deeplx",
            "youdao",
        ] {
            only_ai_prefs["enabled"][b] = serde_json::json!(false);
        }
        crate::storage::set(&sync_dir, &ext_id, "mt_prefs", only_ai_prefs, None).unwrap();

        let reorder_ev = crate::card::CardEventPayload {
            event: "reorder".to_owned(),
            component: "col".to_owned(),
            id: "engine_list".to_owned(),
            action: Some("reorder_engines".to_owned()),
            payload: None,
            value: Some(serde_json::json!({
                "order": ["ai_1", "ai_2", "microsoft", "google", "bilibili", "deepl", "deeplx", "youdao"]
            })),
            values: HashMap::new(),
            state: serde_json::json!({ "mode": "modal" }),
            text: "".to_owned(),
        };
        crate::with_extension_scope_full(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || execute_module_settings_ui(&src, None, Some(&reorder_ev), None, &inv).unwrap(),
        );
        let reordered = crate::storage::get(&sync_dir, &ext_id, "mt_prefs").unwrap();
        assert_eq!(reordered["order"][0], serde_json::json!("ai_1"));
        assert_eq!(reordered["order"][1], serde_json::json!("ai_2"));

        // 5. Execute translation action -> hits both mock endpoints concurrently
        let updates = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let u_cb = std::sync::Arc::clone(&updates);
        crate::with_extension_scope_full(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || {
                crate::with_live_card(
                    std::sync::Arc::new(move |upd, _| u_cb.lock().unwrap().push(upd)),
                    || execute_module_action(&src, None, &[0], None, false, None, &inv).unwrap(),
                )
            },
        );
        server.join().unwrap();

        let reqs = seen_requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        let ds_req = reqs.iter().find(|r| r.contains("deepseek-chat")).unwrap();
        let ol_req = reqs.iter().find(|r| r.contains("qwen2.5:7b")).unwrap();
        assert!(ds_req.contains("POST /v1/chat/completions"));
        assert!(ds_req.contains("sk-deepseek-test"));
        assert!(ds_req.contains(r#""role":"system""#));
        assert!(ds_req.contains(r#""role":"user","content":"hello""#));
        assert!(ol_req.contains("POST /v1/chat/completions"));
        assert!(!ol_req.to_ascii_lowercase().contains("authorization:"));

        let dumped = format!("{:?}", *updates.lock().unwrap());
        assert!(
            dumped.contains("你好（DeepSeek）"),
            "missing DeepSeek reply: {dumped}"
        );
        assert!(
            !dumped.contains("<think>"),
            "thinking block should be stripped: {dumped}"
        );
        assert!(
            dumped.contains("你好（Ollama）"),
            "missing Ollama reply: {dumped}"
        );

        // 6. Delete ai_1 -> removes metadata and encrypted secret; keeps ai_2
        crate::with_extension_scope_full(
            Some(local_dir),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir),
            ext_id.clone(),
            || {
                execute_module_settings_ui(
                    &src,
                    None,
                    Some(&make_ev(
                        "delete_openai_engine",
                        serde_json::json!("ai_1"),
                        HashMap::new(),
                    )),
                    None,
                    &inv,
                )
                .unwrap()
            },
        );
        let after_del = crate::storage::get(&sync_dir, &ext_id, "mt_prefs").unwrap();
        assert_eq!(after_del["customEngines"].as_array().unwrap().len(), 1);
        assert_eq!(
            after_del["customEngines"][0]["id"],
            serde_json::json!("ai_2")
        );
        assert!(
            !after_del["order"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!("ai_1"))
        );
        let after_sec = crate::storage::secret_get(&secret_dir, &ext_id, "mt_secrets").unwrap();
        assert!(after_sec["aiKeys"].get("ai_1").is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn english_notebook_extension_full_lifecycle_in_quickjs() {
        use super::execute_module_settings_ui;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let Some(path) =
            installed_extension_main_js("pkg-com.mioclip.extension.english-notebook.mioclipext")
        else {
            return;
        };
        let code = std::fs::read_to_string(&path).unwrap();
        let src = ScriptSource::Inline(code);
        let opts = HashMap::new();
        let inv = test_inv("ephemeral", &opts);
        let ext_id = "com.mioclip.extension.english-notebook".to_owned();
        let tmp = std::env::temp_dir().join(format!("mioclip-exec-en-nb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let local_dir = tmp.join("local");
        let sync_dir = tmp.join("sync");
        let secret_dir = tmp.join("secret_storage");
        let data_dir = tmp.join("data");

        // 1. Populate returns 1 direct action with no submenu (no network / no secret reads).
        let actions = populate_module(&src, None, &inv, 300).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].title, "英语学习本");
        assert!(
            actions[0].submenu.is_empty(),
            "v2 should launch directly without submenu"
        );

        // Start local mock OpenAI-compatible server expecting 2 requests:
        // (1) action [0] translate, (2) switch_mode -> cmd_word.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let captured_bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let captured_clone = std::sync::Arc::clone(&captured_bodies);
        let server = std::thread::spawn(move || {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 8192];
                let mut raw = Vec::new();
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    let s = String::from_utf8_lossy(&raw);
                    if let Some(pos) = s.find("\r\n\r\n") {
                        let headers = &s[..pos];
                        let content_len = headers
                            .lines()
                            .find_map(|l| {
                                let low = l.to_ascii_lowercase();
                                low.strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if raw.len() >= pos + 4 + content_len {
                            break;
                        }
                    }
                }
                captured_clone
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&raw).into_owned());
                let content = if idx == 0 {
                    "短暂的"
                } else {
                    "**ephemeral** `/ɪˈfem.ər.əl/`\nadj. 短暂的；转瞬即逝的"
                };
                let body = serde_json::json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": content
                        }
                    }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });

        let make_ev = |action: &str,
                       payload: Option<serde_json::Value>,
                       value: Option<serde_json::Value>,
                       values: HashMap<String, serde_json::Value>| {
            crate::card::CardEventPayload {
                event: "press".to_owned(),
                component: "button".to_owned(),
                id: "btn".to_owned(),
                action: Some(action.to_owned()),
                payload,
                value,
                values,
                state: serde_json::json!({ "mode": "modal" }),
                text: "ephemeral".to_owned(),
            }
        };

        // 2. Configure OpenAI endpoint + encrypted API key, switch service to openai,
        // enable autoSave, add custom AI command.
        let mut svc_vals = HashMap::new();
        svc_vals.insert(
            "inp_openai_url".into(),
            serde_json::json!(format!("http://{addr}")),
        );
        svc_vals.insert("inp_openai_model".into(), serde_json::json!("gpt-4o-mini"));
        svc_vals.insert("inp_openai_key".into(), serde_json::json!("sk-study-test"));
        crate::with_extension_scope_full(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || {
                execute_module_settings_ui(
                    &src,
                    None,
                    Some(&make_ev("save_services_cfg", None, None, svc_vals)),
                    None,
                    &inv,
                )
                .unwrap();
                execute_module_settings_ui(
                    &src,
                    None,
                    Some(&make_ev(
                        "set_service",
                        None,
                        Some(serde_json::json!("openai")),
                        HashMap::new(),
                    )),
                    None,
                    &inv,
                )
                .unwrap();
                execute_module_settings_ui(
                    &src,
                    None,
                    Some(&make_ev(
                        "set_auto_save",
                        None,
                        Some(serde_json::json!(true)),
                        HashMap::new(),
                    )),
                    None,
                    &inv,
                )
                .unwrap();
                let mut cmd_vals = HashMap::new();
                cmd_vals.insert("inp_cmd_name".into(), serde_json::json!("考研词根"));
                cmd_vals.insert(
                    "inp_cmd_prompt".into(),
                    serde_json::json!("解释考研核心词的词根与常考义项。"),
                );
                execute_module_settings_ui(
                    &src,
                    None,
                    Some(&make_ev(
                        "save_cmd",
                        Some(serde_json::json!("")),
                        None,
                        cmd_vals,
                    )),
                    None,
                    &inv,
                )
                .unwrap();
            },
        );

        let secrets = crate::storage::secret_get(&secret_dir, &ext_id, "en_secrets").unwrap();
        assert_eq!(secrets["openaiKey"], serde_json::json!("sk-study-test"));
        #[cfg(target_os = "windows")]
        {
            let raw_sec = std::fs::read_to_string(
                secret_dir.join(format!("{}.json", crate::storage::sanitize_id(&ext_id))),
            )
            .unwrap();
            assert!(!raw_sec.contains("sk-study-test"));
            assert!(raw_sec.contains(mioclip_core::secret::DPAPI_SCOPED_PREFIX));
        }

        // 3. Execute direct action [0] (translate) then switch mode tab to cmd_word (词解).
        let ai_updates = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let ai_cb = std::sync::Arc::clone(&ai_updates);
        let switch_ev = crate::card::CardEventPayload {
            event: "change".to_owned(),
            component: "tabs".to_owned(),
            id: "mode_tabs".to_owned(),
            action: Some("switch_mode".to_owned()),
            payload: None,
            value: Some(serde_json::json!("cmd_word")),
            values: HashMap::new(),
            state: serde_json::json!({ "view": "result", "query": "ephemeral", "modeKey": "translate" }),
            text: "ephemeral".to_owned(),
        };
        crate::with_extension_scope_full(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || {
                crate::with_live_card(
                    std::sync::Arc::new(move |upd, _| ai_cb.lock().unwrap().push(upd)),
                    || {
                        execute_module_action(&src, None, &[0], None, false, None, &inv).unwrap();
                        execute_module_card_event(&src, None, &switch_ev, None, &inv).unwrap();
                    },
                )
            },
        );
        server.join().unwrap();

        // Verify strict system / user separation in both HTTP requests.
        let reqs = captured_bodies.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2);
        for req_raw in &reqs {
            assert!(req_raw.contains("POST /v1/chat/completions"));
            assert!(req_raw.contains("sk-study-test"));
            let req_body = req_raw.split("\r\n\r\n").nth(1).unwrap();
            let req_json: serde_json::Value = serde_json::from_str(req_body).unwrap();
            let msgs = req_json["messages"].as_array().unwrap();
            assert_eq!(msgs.len(), 2);
            assert_eq!(msgs[0]["role"], "system");
            assert!(
                !msgs[0]["content"].as_str().unwrap().contains("ephemeral"),
                "selected text must never be concatenated into system prompt"
            );
            assert_eq!(msgs[1]["role"], "user");
            assert_eq!(msgs[1]["content"], "ephemeral");
        }

        // Verify dual auto-saved records: notebook.jsonl + EnglishNotebook.md in dataDir.
        let ext_data_dir = crate::storage::extension_data_dir(&data_dir, &ext_id);
        let nb_path = ext_data_dir.join("notebook.jsonl");
        let nb_raw = std::fs::read_to_string(&nb_path).unwrap();
        let nb_lines: Vec<&str> = nb_raw.lines().collect();
        assert_eq!(nb_lines.len(), 2);
        let first_line: serde_json::Value = serde_json::from_str(nb_lines[0]).unwrap();
        assert_eq!(first_line["text"], "ephemeral");
        assert_eq!(first_line["service"], "openai");
        assert_eq!(first_line["command"], "翻译");
        let second_line: serde_json::Value = serde_json::from_str(nb_lines[1]).unwrap();
        assert_eq!(second_line["text"], "ephemeral");
        assert_eq!(second_line["service"], "openai");
        assert_eq!(second_line["command"], "词解");
        assert!(second_line["result"].as_str().unwrap().contains("转瞬即逝"));

        let nb_md_path = ext_data_dir.join("EnglishNotebook.md");
        let nb_md_raw = std::fs::read_to_string(&nb_md_path).unwrap();
        assert!(nb_md_raw.contains("# 英语学习本"));
        assert!(nb_md_raw.contains("ephemeral"));
        assert!(nb_md_raw.contains("转瞬即逝"));
        assert!(nb_md_raw.contains("词解"));

        // 4. Verify failure isolation: unconfigured DeepL errors cleanly WITHOUT forwarding to Google/OpenAI.
        let fail_updates = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let fail_cb = std::sync::Arc::clone(&fail_updates);
        crate::with_extension_scope_full(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || {
                execute_module_settings_ui(
                    &src,
                    None,
                    Some(&make_ev(
                        "set_service",
                        None,
                        Some(serde_json::json!("deepl")),
                        HashMap::new(),
                    )),
                    None,
                    &inv,
                )
                .unwrap();
                crate::with_live_card(
                    std::sync::Arc::new(move |upd, _| fail_cb.lock().unwrap().push(upd)),
                    || execute_module_action(&src, None, &[0], None, false, None, &inv).unwrap(),
                )
            },
        );
        let fail_dump = format!("{:?}", *fail_updates.lock().unwrap());
        assert!(
            fail_dump.contains("未配置 DeepL API Key"),
            "expected DeepL unconfigured error without fallback, got: {fail_dump}"
        );

        // 5. Offline review notebook & Anki TSV export (zero network calls).
        crate::with_extension_scope_full(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            ext_id.clone(),
            || {
                let nb_ev = make_ev("open_notebook", None, None, HashMap::new());
                execute_module_card_event(&src, None, &nb_ev, None, &inv).unwrap();
                let tsv_ev = make_ev("export_tsv", None, None, HashMap::new());
                execute_module_card_event(&src, None, &tsv_ev, None, &inv).unwrap();
            },
        );

        let exports_dir = ext_data_dir.join("exports");
        let export_files: Vec<std::path::PathBuf> = std::fs::read_dir(&exports_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        let tsv_file = export_files
            .iter()
            .find(|p| p.extension().is_some_and(|e| e == "tsv"))
            .expect("expected exported .tsv file");
        let tsv_content = std::fs::read_to_string(tsv_file).unwrap();
        let rows: Vec<&str> = tsv_content.lines().collect();
        assert_eq!(rows.len(), 2);
        let word_cols: Vec<&str> = rows[0].split('\t').collect();
        assert_eq!(word_cols.len(), 3, "expected Front\\tBack\\tTags TSV row");
        assert_eq!(word_cols[0], "ephemeral");
        assert!(word_cols[1].contains("<br>"));
        assert!(word_cols[1].contains("短暂的"));

        // 6. Deleting an entry updates both notebook.jsonl and EnglishNotebook.md.
        let del_id = second_line["id"].as_str().unwrap().to_owned();
        crate::with_extension_scope_full(
            Some(local_dir),
            Some(sync_dir),
            Some(secret_dir),
            Some(data_dir),
            ext_id,
            || {
                let del_ev = make_ev(
                    "nb_delete",
                    Some(serde_json::json!(del_id)),
                    None,
                    HashMap::new(),
                );
                execute_module_card_event(&src, None, &del_ev, None, &inv).unwrap();
            },
        );
        let nb_after_raw = std::fs::read_to_string(&nb_path).unwrap();
        assert_eq!(nb_after_raw.lines().count(), 1);
        let md_after_raw = std::fs::read_to_string(&nb_md_path).unwrap();
        assert!(md_after_raw.contains("条目总数：1"));
        assert!(!md_after_raw.contains("转瞬即逝"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn localized_action_title_object_resolves_string() {
        let code = r#"
exports.actions = function() {
  return [{
    title: { en: "Multi-Engine Translate", "zh-CN": "多引擎翻译" },
    requirements: ["text"],
    code: function(input) { return input.text; }
  }];
};
"#;
        let opts = HashMap::new();
        let inv = test_inv("hello", &opts);
        let actions = populate_module(&ScriptSource::Inline(code.into()), None, &inv, 300).unwrap();
        assert_eq!(actions.len(), 1);
        assert_ne!(actions[0].title, "Action");
        assert!(
            actions[0].title == "多引擎翻译" || actions[0].title == "Multi-Engine Translate",
            "unexpected localized title: {:?}",
            actions[0].title
        );
    }

    #[test]
    fn fetch_all_supports_timeout_ms_and_more_than_8_requests() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..10 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let body = "ok";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let js = format!(
            r#"
var reqs = [];
for (var i = 0; i < 10; i++) {{
  reqs.push({{ url: "http://{addr}/" + i, method: "GET", timeoutMs: 2500 }});
}}
var results = mioclip.fetchAll(reqs);
return JSON.stringify(results.map(function(r) {{ return r && r.ok ? r.text() : "ERR"; }}));
"#
        );
        let opts = HashMap::new();
        let inv = test_inv("x", &opts);
        let out =
            crate::javascript::run_outcome(&ScriptSource::Inline(js), None, None, &inv).unwrap();
        server.join().unwrap();
        let parsed: Vec<String> = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
        assert_eq!(parsed.len(), 10);
        assert!(parsed.iter().all(|s| s == "ok"));
    }

    #[test]
    fn populate_vm_cache_reuses_vm_with_fresh_inputs_and_options() {
        let src = ScriptSource::Inline(
            r#"
var runs = 0;
exports.actions = (input, options) => {
  runs += 1;
  return [{
    title: `${runs}:${input.text}:${mioclip.input.text}:${options.prefix}:${popclip.options.prefix}`,
    code: () => {}
  }];
};
"#
            .into(),
        );
        let mut opts1 = HashMap::new();
        opts1.insert("prefix".to_owned(), "A".to_owned());
        let first = populate_module(&src, None, &test_inv("one", &opts1), 300).unwrap();
        assert_eq!(first[0].title, "1:one:one:A:A");

        let mut opts2 = HashMap::new();
        opts2.insert("prefix".to_owned(), "B".to_owned());
        let second = populate_module(&src, None, &test_inv("two", &opts2), 300).unwrap();
        assert_eq!(second[0].title, "2:two:two:B:B");
    }

    #[test]
    fn populate_vm_cache_skips_caching_when_top_level_reads_input() {
        let src = ScriptSource::Inline(
            r#"
exports.actions = [{ title: mioclip.input.text, code: () => {} }];
"#
            .into(),
        );
        let opts = HashMap::new();
        let first = populate_module(&src, None, &test_inv("first", &opts), 300).unwrap();
        assert_eq!(first[0].title, "first");

        let second = populate_module(&src, None, &test_inv("second", &opts), 300).unwrap();
        assert_eq!(second[0].title, "second");
    }

    #[test]
    fn populate_vm_cache_invalidates_when_file_changes() {
        let dir = std::env::temp_dir().join(format!(
            "mioclip-vm-cache-file-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("module.js");
        std::fs::write(
            &file,
            r#"exports.actions = () => [{ title: "v1", code: () => {} }];"#,
        )
        .unwrap();

        let src = ScriptSource::File("module.js".into());
        let opts = HashMap::new();
        let first = populate_module(&src, Some(&dir), &test_inv("x", &opts), 300).unwrap();
        assert_eq!(first[0].title, "v1");

        std::fs::write(
            &file,
            r#"exports.actions = () => [{ title: "v2-updated", code: () => {} }];"#,
        )
        .unwrap();
        let second = populate_module(&src, Some(&dir), &test_inv("x", &opts), 300).unwrap();
        assert_eq!(second[0].title, "v2-updated");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn populate_vm_cache_evicts_after_timeout() {
        let src = ScriptSource::Inline(
            r#"
exports.actions = (input) => {
  if (input.text === "hang") { while (true) {} }
  return [{ title: "ok", code: () => {} }];
};
"#
            .into(),
        );
        let opts = HashMap::new();
        let ok1 = populate_module(&src, None, &test_inv("go", &opts), 300).unwrap();
        assert_eq!(ok1[0].title, "ok");

        let err = populate_module(&src, None, &test_inv("hang", &opts), 50).unwrap_err();
        assert!(matches!(err, super::ExecError::ScriptTimeout), "{err:?}");

        let ok2 = populate_module(&src, None, &test_inv("go", &opts), 300).unwrap();
        assert_eq!(ok2[0].title, "ok");
    }
}
