//! Web API polyfills and MioClip/PopClip JS runtime bootstrap code.

pub(super) const WEB_POLYFILLS: &str = r##"
(function() {
    if (!globalThis.TextEncoder) {
        globalThis.TextEncoder = function TextEncoder() {
            this.encoding = "utf-8";
        };
        globalThis.TextEncoder.prototype.encode = function(input) {
            var str = input === undefined || input === null ? "" : String(input);
            var bin = unescape(encodeURIComponent(str));
            var out = new Uint8Array(bin.length);
            for (var i = 0; i < bin.length; i++) {
                out[i] = bin.charCodeAt(i);
            }
            return out;
        };
    }

    if (!globalThis.TextDecoder) {
        globalThis.TextDecoder = function TextDecoder() {
            this.encoding = "utf-8";
        };
        globalThis.TextDecoder.prototype.decode = function(bytes) {
            if (!bytes) return "";
            var view = bytes instanceof Uint8Array
                ? bytes
                : (bytes.buffer
                    ? new Uint8Array(bytes.buffer, bytes.byteOffset || 0, bytes.byteLength)
                    : new Uint8Array(bytes));
            var bin = "";
            for (var i = 0; i < view.length; i++) {
                bin += String.fromCharCode(view[i]);
            }
            return decodeURIComponent(escape(bin));
        };
    }

    function decodeQueryPart(str) {
        return decodeURIComponent(String(str).replace(/\+/g, " "));
    }

    function encodeQueryPart(str) {
        return encodeURIComponent(String(str)).replace(/[!'()~]/g, function(ch) {
            return "%" + ch.charCodeAt(0).toString(16).toUpperCase();
        }).replace(/%20/g, "+");
    }

    if (!globalThis.URLSearchParams) {
        globalThis.URLSearchParams = function URLSearchParams(init) {
            this._pairs = [];
            this._onChange = null;
            if (typeof init === "string") {
                this._parse(init);
            } else if (Array.isArray(init)) {
                for (var i = 0; i < init.length; i++) {
                    if (Array.isArray(init[i]) && init[i].length >= 2) {
                        this._pairs.push([String(init[i][0]), String(init[i][1])]);
                    }
                }
            } else if (init && typeof init === "object") {
                var keys = Object.keys(init);
                for (var j = 0; j < keys.length; j++) {
                    this._pairs.push([String(keys[j]), String(init[keys[j]])]);
                }
            }
        };
        globalThis.URLSearchParams.prototype._parse = function(raw) {
            this._pairs = [];
            var q = String(raw || "");
            if (q.charAt(0) === "?") q = q.slice(1);
            if (!q) return;
            var parts = q.split("&");
            for (var i = 0; i < parts.length; i++) {
                if (!parts[i]) continue;
                var eq = parts[i].indexOf("=");
                if (eq < 0) {
                    this._pairs.push([decodeQueryPart(parts[i]), ""]);
                } else {
                    this._pairs.push([decodeQueryPart(parts[i].slice(0, eq)), decodeQueryPart(parts[i].slice(eq + 1))]);
                }
            }
        };
        globalThis.URLSearchParams.prototype._notify = function() {
            if (typeof this._onChange === "function") this._onChange();
        };
        globalThis.URLSearchParams.prototype.append = function(name, value) {
            this._pairs.push([String(name), String(value)]);
            this._notify();
        };
        globalThis.URLSearchParams.prototype.set = function(name, value) {
            var key = String(name), val = String(value), replaced = false, next = [];
            for (var i = 0; i < this._pairs.length; i++) {
                if (this._pairs[i][0] === key) {
                    if (!replaced) {
                        next.push([key, val]);
                        replaced = true;
                    }
                } else {
                    next.push(this._pairs[i]);
                }
            }
            if (!replaced) next.push([key, val]);
            this._pairs = next;
            this._notify();
        };
        globalThis.URLSearchParams.prototype["delete"] = function(name) {
            var key = String(name);
            this._pairs = this._pairs.filter(function(p) { return p[0] !== key; });
            this._notify();
        };
        globalThis.URLSearchParams.prototype.get = function(name) {
            var key = String(name);
            for (var i = 0; i < this._pairs.length; i++) {
                if (this._pairs[i][0] === key) return this._pairs[i][1];
            }
            return null;
        };
        globalThis.URLSearchParams.prototype.getAll = function(name) {
            var key = String(name), out = [];
            for (var i = 0; i < this._pairs.length; i++) {
                if (this._pairs[i][0] === key) out.push(this._pairs[i][1]);
            }
            return out;
        };
        globalThis.URLSearchParams.prototype.has = function(name) {
            return this.get(name) !== null;
        };
        globalThis.URLSearchParams.prototype.keys = function() {
            return this._pairs.map(function(p) { return p[0]; })[Symbol.iterator]();
        };
        globalThis.URLSearchParams.prototype.values = function() {
            return this._pairs.map(function(p) { return p[1]; })[Symbol.iterator]();
        };
        globalThis.URLSearchParams.prototype.entries = function() {
            return this._pairs.map(function(p) { return [p[0], p[1]]; })[Symbol.iterator]();
        };
        globalThis.URLSearchParams.prototype[Symbol.iterator] = globalThis.URLSearchParams.prototype.entries;
        globalThis.URLSearchParams.prototype.forEach = function(cb, thisArg) {
            for (var i = 0; i < this._pairs.length; i++) {
                cb.call(thisArg, this._pairs[i][1], this._pairs[i][0], this);
            }
        };
        globalThis.URLSearchParams.prototype.toString = function() {
            return this._pairs.map(function(p) {
                return encodeQueryPart(p[0]) + "=" + encodeQueryPart(p[1]);
            }).join("&");
        };
    }

    if (!globalThis.URL) {
        function parseUrlParts(raw, base) {
            var input = String(raw || "").trim();
            if (!/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(input)) {
                if (!base) {
                    throw new TypeError("Invalid URL: " + input);
                }
                var b = new globalThis.URL(String(base));
                if (input.indexOf("//") === 0) {
                    input = b.protocol + input;
                } else if (input.charAt(0) === "/") {
                    input = b.origin + input;
                } else if (input.charAt(0) === "?") {
                    input = b.origin + b.pathname + input;
                } else if (input.charAt(0) === "#") {
                    input = b.origin + b.pathname + b.search + input;
                } else {
                    var dir = b.pathname.replace(/[^/]*$/, "");
                    input = b.origin + dir + input;
                }
            }
            var m = input.match(/^([a-zA-Z][a-zA-Z0-9+.-]*:)(\/\/([^/?#]*))?([^?#]*)(\?[^#]*)?(#.*)?$/);
            if (!m) {
                throw new TypeError("Invalid URL: " + input);
            }
            var protocol = m[1].toLowerCase();
            var hasAuthority = !!m[2];
            var auth = m[3] || "";
            var username = "", password = "", host = "", hostname = "", port = "";
            if (hasAuthority) {
                var at = auth.lastIndexOf("@");
                var hostport = at >= 0 ? auth.slice(at + 1) : auth;
                if (at >= 0) {
                    var userinfo = auth.slice(0, at);
                    var uc = userinfo.indexOf(":");
                    username = uc >= 0 ? userinfo.slice(0, uc) : userinfo;
                    password = uc >= 0 ? userinfo.slice(uc + 1) : "";
                }
                host = hostport;
                var hc = hostport.lastIndexOf(":");
                if (hc >= 0 && hostport.indexOf("]") < hc) {
                    hostname = hostport.slice(0, hc);
                    port = hostport.slice(hc + 1);
                } else {
                    hostname = hostport;
                }
            }
            var pathname = m[4] || (hasAuthority ? "/" : "");
            var search = m[5] || "";
            if (search === "?") search = "";
            var hash = m[6] || "";
            if (hash === "#") hash = "";
            return {
                protocol: protocol,
                hasAuthority: hasAuthority,
                username: username,
                password: password,
                host: host,
                hostname: hostname,
                port: port,
                pathname: pathname,
                search: search,
                hash: hash
            };
        }

        globalThis.URL = function URL(input, base) {
            var self = this;
            var state = parseUrlParts(input, base);
            var params = new globalThis.URLSearchParams(state.search);
            params._onChange = function() {
                var q = params.toString();
                state.search = q ? "?" + q : "";
            };

            function formatHref() {
                var auth = "";
                if (state.hasAuthority) {
                    auth = "//";
                    if (state.username || state.password) {
                        auth += state.username + (state.password ? ":" + state.password : "") + "@";
                    }
                    auth += state.host;
                }
                return state.protocol + auth + state.pathname + state.search + state.hash;
            }

            Object.defineProperties(self, {
                protocol: {
                    get: function() { return state.protocol; },
                    set: function(v) { state.protocol = String(v).replace(/:?$/, ":").toLowerCase(); },
                    enumerable: true
                },
                username: {
                    get: function() { return state.username; },
                    set: function(v) { state.username = String(v); },
                    enumerable: true
                },
                password: {
                    get: function() { return state.password; },
                    set: function(v) { state.password = String(v); },
                    enumerable: true
                },
                hostname: {
                    get: function() { return state.hostname; },
                    set: function(v) {
                        state.hostname = String(v);
                        state.host = state.port ? state.hostname + ":" + state.port : state.hostname;
                    },
                    enumerable: true
                },
                port: {
                    get: function() { return state.port; },
                    set: function(v) {
                        state.port = String(v);
                        state.host = state.port ? state.hostname + ":" + state.port : state.hostname;
                    },
                    enumerable: true
                },
                host: {
                    get: function() { return state.host; },
                    set: function(v) {
                        state.host = String(v);
                        var hc = state.host.lastIndexOf(":");
                        if (hc >= 0 && state.host.indexOf("]") < hc) {
                            state.hostname = state.host.slice(0, hc);
                            state.port = state.host.slice(hc + 1);
                        } else {
                            state.hostname = state.host;
                            state.port = "";
                        }
                    },
                    enumerable: true
                },
                origin: {
                    get: function() {
                        return state.hasAuthority ? state.protocol + "//" + state.host : "null";
                    },
                    enumerable: true
                },
                pathname: {
                    get: function() { return state.pathname; },
                    set: function(v) {
                        var s = String(v);
                        state.pathname = s && s.charAt(0) !== "/" && state.hasAuthority ? "/" + s : s;
                    },
                    enumerable: true
                },
                search: {
                    get: function() { return state.search; },
                    set: function(v) {
                        var s = String(v || "");
                        if (s && s.charAt(0) !== "?") s = "?" + s;
                        if (s === "?") s = "";
                        state.search = s;
                        params._parse(s);
                    },
                    enumerable: true
                },
                hash: {
                    get: function() { return state.hash; },
                    set: function(v) {
                        var s = String(v || "");
                        if (s && s.charAt(0) !== "#") s = "#" + s;
                        if (s === "#") s = "";
                        state.hash = s;
                    },
                    enumerable: true
                },
                searchParams: {
                    get: function() { return params; },
                    enumerable: true
                },
                href: {
                    get: formatHref,
                    set: function(v) {
                        state = parseUrlParts(v);
                        params._parse(state.search);
                    },
                    enumerable: true
                }
            });
            self.toString = formatHref;
            self.toJSON = formatHref;
        };
    }
})();
"##;

pub(super) fn build_bootstrap_code(
    input_json: &str,
    context_json: &str,
    modifiers_json: &str,
    item_json: &str,
    identifier_json: &str,
    process_json: &str,
) -> String {
    format!(
        r#"
// Base64 helpers (btoa / atob)
(function() {{
    var b64chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
    globalThis.btoa = globalThis.btoa || function(input) {{
        var str = String(input);
        var output = "";
        for (var block, charCode, idx = 0, map = b64chars;
            str.charAt(idx | 0) || (map = "=", idx % 1);
            output += map.charAt(63 & block >> 8 - idx % 1 * 8)) {{
            charCode = str.charCodeAt(idx += 3/4);
            if (charCode > 0xFF) {{
                throw new Error("InvalidCharacterError: String contains characters outside Latin1 range");
            }}
            block = block << 8 | charCode;
        }}
        return output;
    }};
    globalThis.atob = globalThis.atob || function(input) {{
        var str = String(input).replace(/=+$/, "");
        if (str.length % 4 == 1) {{
            throw new Error("InvalidCharacterError: String is not correctly encoded");
        }}
        for (var bc = 0, bs, buffer, idx = 0, output = "";
            buffer = str.charAt(idx++);
            ~buffer && (bs = bc % 4 ? bs * 64 + buffer : buffer,
                bc++ % 4) ? output += String.fromCharCode(255 & bs >> (-2 * bc & 6)) : 0
        ) {{
            buffer = b64chars.indexOf(buffer);
        }}
        return output;
    }};

    function formatLogArgs(args) {{
        return Array.prototype.slice.call(args).map(function(arg) {{
            if (typeof arg === "object" && arg !== null) {{
                try {{ return JSON.stringify(arg); }} catch(e) {{ return String(arg); }}
            }}
            return String(arg);
        }}).join(" ");
    }}

    globalThis.console = globalThis.console || {{
        log: function() {{ __mioclip_native_log("debug", formatLogArgs(arguments)); }},
        debug: function() {{ __mioclip_native_log("debug", formatLogArgs(arguments)); }},
        info: function() {{ __mioclip_native_log("info", formatLogArgs(arguments)); }},
        warn: function() {{ __mioclip_native_log("warn", formatLogArgs(arguments)); }},
        error: function() {{ __mioclip_native_log("error", formatLogArgs(arguments)); }}
    }};
    globalThis.print = function() {{
        __mioclip_native_log("info", formatLogArgs(arguments));
    }};
    globalThis.__mioclip_make_storage = function(scope, allowTtl) {{
        return {{
            get: function(key) {{
                var raw = (arguments.length === 0 || key === undefined || key === null)
                    ? __mioclip_native_storage_get_all(scope)
                    : __mioclip_native_storage_get(scope, String(key));
                var res = JSON.parse(raw);
                if (!res.ok) throw new Error(res.error || "storage.get failed");
                return res.value;
            }},
            set: function(keyOrObj, value, opts) {{
                if (keyOrObj && typeof keyOrObj === "object" && !Array.isArray(keyOrObj)) {{
                    var batchTtl = (allowTtl && value && typeof value === "object" && typeof value.ttl === "number")
                        ? value.ttl : -1;
                    var batchRes = JSON.parse(__mioclip_native_storage_set_many(scope, JSON.stringify(keyOrObj), batchTtl));
                    if (!batchRes.ok) throw new Error(batchRes.error || "storage.set failed");
                    return true;
                }}
                var ttl = (allowTtl && opts && typeof opts === "object" && typeof opts.ttl === "number")
                    ? opts.ttl : -1;
                var encoded = typeof value === "undefined" ? "null" : JSON.stringify(value);
                var res = JSON.parse(__mioclip_native_storage_set(scope, String(keyOrObj), encoded, ttl));
                if (!res.ok) throw new Error(res.error || "storage.set failed");
                return true;
            }},
            remove: function(key) {{
                var res = JSON.parse(__mioclip_native_storage_remove(scope, String(key)));
                if (!res.ok) throw new Error(res.error || "storage.remove failed");
                return !!res.value;
            }},
            clear: function() {{
                var res = JSON.parse(__mioclip_native_storage_clear(scope));
                if (!res.ok) throw new Error(res.error || "storage.clear failed");
                return true;
            }},
            keys: function() {{
                var res = JSON.parse(__mioclip_native_storage_keys(scope));
                if (!res.ok) throw new Error(res.error || "storage.keys failed");
                return res.value;
            }}
        }};
    }};
    globalThis.__mioclip_window_opts = function(o) {{
        if (!o || typeof o !== "object" || !o.window || typeof o.window !== "object") return "";
        var src = o.window;
        var w = {{}};
        var any = false;
        if (typeof src.movable === "boolean") {{ w.movable = src.movable; any = true; }}
        if (typeof src.closeOnBlur === "boolean") {{ w.closeOnBlur = src.closeOnBlur; any = true; }}
        if (typeof src.alwaysOnTop === "boolean") {{ w.alwaysOnTop = src.alwaysOnTop; any = true; }}
        if (typeof src.rememberPosition === "boolean" || typeof src.rememberPosition === "string") {{
            w.rememberPosition = src.rememberPosition; any = true;
        }}
        if (typeof src.showCopy === "boolean") {{ w.showCopy = src.showCopy; any = true; }}
        if (typeof src.showPin === "boolean") {{ w.showPin = src.showPin; any = true; }}
        if (typeof src.showSettings === "boolean") {{ w.showSettings = src.showSettings; any = true; }}
        if (typeof src.resizable === "boolean") {{ w.resizable = src.resizable; any = true; }}
        if (typeof src.minWidth === "number" && isFinite(src.minWidth)) {{ w.minWidth = src.minWidth; any = true; }}
        if (typeof src.minHeight === "number" && isFinite(src.minHeight)) {{ w.minHeight = src.minHeight; any = true; }}
        return any ? JSON.stringify(w) : "";
    }};
}})();

// MioClip & PopClip runtime objects
globalThis.mioclip = {{
    input: {input_json},
    context: {context_json},
    modifiers: {modifiers_json},
    options: __mioclip_options_obj,
    item: {item_json},
    actionIdentifier: {identifier_json},
    process: {process_json},
    copyText: function(text) {{
        return __mioclip_native_clip_write(String(text));
    }},
    pasteText: function(text) {{
        if (typeof text !== "undefined" && text !== null) {{
            return __mioclip_native_paste(String(text));
        }}
        return __mioclip_native_paste("");
    }},
    copy: function(text) {{
        return __mioclip_native_clip_write(String(text));
    }},
    paste: function(text) {{
        if (typeof text !== "undefined" && text !== null) {{
            return __mioclip_native_paste(String(text));
        }}
        return __mioclip_native_paste("");
    }},
    readClipboard: function() {{
        return __mioclip_native_clip_read();
    }},
    openUrl: function(url) {{
        return __mioclip_native_open_url(String(url));
    }},
    openPath: function(path, opts) {{
        var reveal = !!(opts && typeof opts === "object" && opts.reveal);
        return __mioclip_native_open_path(String(path), reveal);
    }},
    openHtml: function(html) {{
        return __mioclip_native_open_html(String(html));
    }},
    pressKey: function(combo) {{
        return __mioclip_native_press_key(String(combo));
    }},
    showText: function(text, opts) {{
        var o = (opts && typeof opts === "object") ? opts : null;
        var large = !!(o && o.style === "large");
        var preview = !!(o && o.preview);
        return __mioclip_native_show_text(String(text), true, large, preview, __mioclip_window_opts(o));
    }},
    showSuccess: function(text) {{
        if (typeof text !== "undefined" && text !== null) {{
            __mioclip_native_show_text(String(text), false, false, false, "");
        }}
    }},
    showFailure: function(text) {{
        __mioclip_native_show_failure(typeof text !== "undefined" && text !== null ? String(text) : "");
    }},
    showSettings: function() {{
        __mioclip_native_show_settings();
    }},
    showImage: function(src, opts) {{
        var o = (opts && typeof opts === "object") ? opts : null;
        var caption = (o && typeof o.caption !== "undefined" && o.caption !== null) ? String(o.caption) : "";
        var w = (o && typeof o.width === "number") ? o.width : 0;
        var h = (o && typeof o.height === "number") ? o.height : 0;
        return !!__mioclip_native_show_image(String(src || ""), caption, w, h, __mioclip_window_opts(o));
    }},
    showUI: function(doc) {{
        if (!doc || typeof doc !== "object") return false;
        return !!__mioclip_native_show_ui(JSON.stringify(doc));
    }},
    patchUI: function(idOrOps, patchOrOpts) {{
        if (Array.isArray(idOrOps)) {{
            var optsStr = (patchOrOpts && typeof patchOrOpts === "object") ? JSON.stringify(patchOrOpts) : "";
            return !!__mioclip_native_patch_ui_batch(JSON.stringify(idOrOps), optsStr);
        }}
        if (!idOrOps || !patchOrOpts || typeof patchOrOpts !== "object") return false;
        return !!__mioclip_native_patch_ui(String(idOrOps), JSON.stringify(patchOrOpts));
    }},
    setUIState: function(value, opts) {{
        var merge = !(opts && typeof opts === "object" && opts.merge === false);
        return !!__mioclip_native_set_ui_state(JSON.stringify(value === undefined ? null : value), merge);
    }},
    toast: function(message, tone, durationMs) {{
        if (tone && typeof tone === "object") {{
            durationMs = tone.durationMs;
            tone = tone.tone;
        }}
        return !!__mioclip_native_toast(String(message == null ? "" : message), tone ? String(tone) : "", Number(durationMs) || 0);
    }},
    pushUI: function(doc) {{
        if (!doc || typeof doc !== "object") return false;
        return !!__mioclip_native_push_ui(JSON.stringify(doc));
    }},
    popUI: function(doc) {{
        if (doc && typeof doc === "object") {{
            return !!__mioclip_native_pop_ui_replace(JSON.stringify(doc));
        }}
        return !!__mioclip_native_pop_ui();
    }},
    ui: {{
        row: function(children, opts) {{ return Object.assign({{ type: "row", children: children || [] }}, opts || {{}}); }},
        col: function(children, opts) {{ return Object.assign({{ type: "col", children: children || [] }}, opts || {{}}); }},
        canvas: function(children, opts) {{ return Object.assign({{ type: "canvas", children: children || [] }}, opts || {{}}); }},
        scroll: function(children, opts) {{ return Object.assign({{ type: "scroll", children: children || [] }}, opts || {{}}); }},
        group: function(id, title, a, b) {{
            if (Array.isArray(a)) return {{ type: "group", id: String(id), title: String(title || ""), children: a }};
            return Object.assign({{ type: "group", id: String(id), title: String(title || ""), children: b || [] }}, a || {{}});
        }},
        tabs: function(id, value, tabs, opts) {{
            return Object.assign({{ type: "tabs", id: String(id), value: String(value == null ? "" : value), tabs: tabs || [] }}, opts || {{}});
        }},
        listItem: function(opts) {{
            if (typeof opts === "string") return {{ type: "listItem", title: opts }};
            return Object.assign({{ type: "listItem" }}, opts || {{}});
        }},
        text: function(text, opts) {{ return Object.assign({{ type: "text", text: String(text == null ? "" : text) }}, opts || {{}}); }},
        markdown: function(text, opts) {{ return Object.assign({{ type: "markdown", text: String(text == null ? "" : text) }}, opts || {{}}); }},
        icon: function(name, opts) {{ return Object.assign({{ type: "icon", name: String(name || "") }}, opts || {{}}); }},
        image: function(src, opts) {{ return Object.assign({{ type: "image", src: String(src || "") }}, opts || {{}}); }},
        progress: function(a, b) {{
            if (typeof a === "number") return Object.assign({{ type: "progress", value: a }}, b || {{}});
            return Object.assign({{ type: "progress" }}, a || {{}});
        }},
        divider: function(opts) {{ return Object.assign({{ type: "divider" }}, opts || {{}}); }},
        spacer: function(size, opts) {{
            if (size && typeof size === "object") return Object.assign({{ type: "spacer" }}, size);
            return Object.assign(typeof size === "number" ? {{ type: "spacer", size: size }} : {{ type: "spacer" }}, opts || {{}});
        }},
        button: function(opts) {{ return Object.assign({{ type: "button" }}, opts || {{}}); }},
        menu: function(a, b) {{
            if (Array.isArray(a)) return Object.assign({{ type: "menu", items: a }}, b || {{}});
            return Object.assign({{ type: "menu" }}, a || {{}});
        }},
        select: function(id, value, options, opts) {{ return Object.assign({{ type: "select", id: String(id), value: String(value == null ? "" : value), options: options || [] }}, opts || {{}}); }},
        toggle: function(id, checked, opts) {{ return Object.assign({{ type: "toggle", id: String(id), checked: !!checked }}, opts || {{}}); }},
        input: function(id, value, opts) {{ return Object.assign({{ type: "input", id: String(id), value: String(value == null ? "" : value) }}, opts || {{}}); }}
    }},
    fetchAll: function(reqs, onEach) {{
        var raw = __mioclip_native_fetch_all(JSON.stringify(reqs || []), function(idx, itemRaw) {{
            if (typeof onEach === "function") {{
                var r = JSON.parse(itemRaw);
                onEach(idx, {{
                    status: r.status,
                    statusText: r.statusText,
                    ok: r.ok,
                    data: r.body,
                    error: r.error,
                    text: function() {{ return r.body; }},
                    json: function() {{ return JSON.parse(r.body); }}
                }});
            }}
        }});
        var arr = JSON.parse(raw);
        return arr.map(function(r) {{
            if (!r) return null;
            return {{
                status: r.status,
                statusText: r.statusText,
                ok: r.ok,
                data: r.body,
                error: r.error,
                text: function() {{ return r.body; }},
                json: function() {{ return JSON.parse(r.body); }}
            }};
        }});
    }},
    sleep: function(ms) {{
        __mioclip_native_sleep(Number(ms) || 0);
    }},
    wait: function(ms) {{
        __mioclip_native_sleep(Number(ms) || 0);
    }},
    btoa: function(str) {{
        return globalThis.btoa(str);
    }},
    atob: function(b64) {{
        return globalThis.atob(b64);
    }},
    clipboard: {{
        read: function() {{
            return __mioclip_native_clip_read();
        }},
        write: function(text) {{
            return __mioclip_native_clip_write(String(text));
        }},
        get text() {{
            return __mioclip_native_clip_read();
        }},
        set text(val) {{
            __mioclip_native_clip_write(String(val));
        }}
    }},
    run: function(cmd, args, opts) {{
        return JSON.parse(__mioclip_native_run(String(cmd), JSON.stringify(args || []), JSON.stringify(opts || {{}})));
    }},
    spawn: function(cmd, args, opts) {{
        return JSON.parse(__mioclip_native_spawn(String(cmd), JSON.stringify(args || []), JSON.stringify(opts || {{}})));
    }},
    fs: {{
        exists: function(path) {{
            var res = JSON.parse(__mioclip_native_fs_exists(String(path)));
            if (!res.ok) throw new Error(res.error || "fs.exists failed");
            return !!res.value;
        }},
        readText: function(path) {{
            var res = JSON.parse(__mioclip_native_fs_read_text(String(path)));
            if (!res.ok) throw new Error(res.error || "fs.readText failed");
            return res.value;
        }},
        writeText: function(path, content) {{
            var res = JSON.parse(__mioclip_native_fs_write_text(String(path), String(content)));
            if (!res.ok) throw new Error(res.error || "fs.writeText failed");
            return true;
        }},
        appendText: function(path, content) {{
            var res = JSON.parse(__mioclip_native_fs_append_text(String(path), String(content)));
            if (!res.ok) throw new Error(res.error || "fs.appendText failed");
            return true;
        }}
    }},
    storage: Object.assign(__mioclip_make_storage("local", true), {{
        sync: __mioclip_make_storage("sync", false),
        secret: __mioclip_make_storage("secret", false)
    }}),
    fetch: function(url, opts) {{
        if (opts && typeof opts === "object" && typeof opts.onChunk === "function") {{
            var onChunk = opts.onChunk;
            var copy = Object.assign({{}}, opts);
            delete copy.onChunk;
            var rawRes = __mioclip_native_fetch_stream(String(url || ""), JSON.stringify(copy), onChunk);
            var sres = JSON.parse(rawRes);
            if (sres.error) {{
                return Promise.reject(new Error(sres.error));
            }}
            return Promise.resolve({{
                status: sres.status,
                statusText: sres.statusText,
                ok: sres.ok,
                data: sres.body,
                text: function() {{ return sres.body; }},
                json: function() {{ return JSON.parse(sres.body); }}
            }});
        }}
        return new Promise(function(resolve, reject) {{
            var id = __mioclip_native_fetch_async(String(url || ""), JSON.stringify(opts || {{}}));
            if (id < 0) {{ reject(new Error("Too many pending async tasks (limit: 64)")); return; }}
            __mioclip_pending_tasks[id] = {{ resolve: resolve, reject: reject }};
        }});
    }},
    download: function(url, destPath, opts) {{
        return new Promise(function(resolve, reject) {{
            var id = __mioclip_native_download_async(String(url || ""), String(destPath || ""), JSON.stringify(opts || {{}}));
            if (id < 0) {{ reject(new Error("Too many pending async tasks (limit: 64)")); return; }}
            __mioclip_pending_tasks[id] = {{ resolve: resolve, reject: reject }};
        }});
    }},
    downloadAll: function(tasks, onEach, opts) {{
        var cb = typeof onEach === "function" ? onEach : null;
        var options = (opts && typeof opts === "object")
            ? opts
            : ((onEach && typeof onEach === "object" && !cb) ? onEach : {{}});
        var raw = __mioclip_native_download_all(
            JSON.stringify(tasks || []),
            JSON.stringify(options),
            function(idx, itemRaw) {{
                if (cb) {{
                    var r = JSON.parse(itemRaw);
                    cb(idx, {{
                        status: r.status,
                        statusText: r.statusText || "",
                        ok: !!r.ok,
                        path: r.path || "",
                        bytes: r.bytes || 0,
                        contentType: r.contentType || "",
                        cached: !!r.cached,
                        error: r.error || ""
                    }});
                }}
            }}
        );
        return JSON.parse(raw).map(function(r) {{
            return {{
                status: r.status,
                statusText: r.statusText || "",
                ok: !!r.ok,
                path: r.path || "",
                bytes: r.bytes || 0,
                contentType: r.contentType || "",
                cached: !!r.cached,
                error: r.error || ""
            }};
        }});
    }}
}};

globalThis.fetch = globalThis.mioclip.fetch;
globalThis.mioclip.pasteboard = globalThis.mioclip.clipboard;
globalThis.mioclip.run.supportsStdin = true;
globalThis.mioclip.spawn.supportsStdin = true;

(function() {{
    var __cachedDataDir = null;
    Object.defineProperty(globalThis.mioclip.context, "dataDir", {{
        enumerable: true,
        configurable: true,
        get: function() {{
            if (__cachedDataDir === null) {{
                __cachedDataDir = __mioclip_native_ensure_data_dir();
            }}
            return __cachedDataDir;
        }}
    }});
    var __cachedCacheDir = null;
    Object.defineProperty(globalThis.mioclip.context, "cacheDir", {{
        enumerable: true,
        configurable: true,
        get: function() {{
            if (__cachedCacheDir === null) {{
                __cachedCacheDir = __mioclip_native_ensure_cache_dir();
            }}
            return __cachedCacheDir;
        }}
    }});
}})();

// PopClip standard specification alignment
globalThis.popclip = {{
    input: Object.assign({{}}, globalThis.mioclip.input, {{
        text: globalThis.mioclip.input.fullText
    }}),
    context: globalThis.mioclip.context,
    modifiers: globalThis.mioclip.modifiers,
    options: globalThis.mioclip.options,
    clipboard: globalThis.mioclip.clipboard,
    pasteboard: globalThis.mioclip.clipboard,
    pressKey: globalThis.mioclip.pressKey,
    run: globalThis.mioclip.run,
    spawn: globalThis.mioclip.spawn,
    fs: globalThis.mioclip.fs,
    storage: globalThis.mioclip.storage,
    fetch: globalThis.mioclip.fetch,
    readClipboard: globalThis.mioclip.readClipboard,
    copy: globalThis.mioclip.copy,
    paste: globalThis.mioclip.paste,
    copyText: globalThis.mioclip.copyText,
    pasteText: globalThis.mioclip.pasteText,
    openUrl: globalThis.mioclip.openUrl,
    openPath: globalThis.mioclip.openPath,
    openHtml: globalThis.mioclip.openHtml,
    showText: globalThis.mioclip.showText,
    showSuccess: globalThis.mioclip.showSuccess,
    showFailure: globalThis.mioclip.showFailure,
    showSettings: globalThis.mioclip.showSettings,
    showImage: globalThis.mioclip.showImage,
    showUI: globalThis.mioclip.showUI,
    patchUI: globalThis.mioclip.patchUI,
    setUIState: globalThis.mioclip.setUIState,
    toast: globalThis.mioclip.toast,
    pushUI: globalThis.mioclip.pushUI,
    popUI: globalThis.mioclip.popUI,
    fetchAll: globalThis.mioclip.fetchAll,
    ui: globalThis.mioclip.ui
}};

// PopClip global pasteboard object
globalThis.pasteboard = globalThis.mioclip.clipboard;

// PopClip-compatible XMLHttpRequest shim (supports axios and legacy XHR extensions)
globalThis.XMLHttpRequest = globalThis.XMLHttpRequest || (function() {{
    function XHR() {{
        this.readyState = 0;
        this.status = 0;
        this.statusText = "";
        this.responseText = "";
        this.response = "";
        this.responseType = "";
        this.timeout = 0;
        this.onreadystatechange = null;
        this.onload = null;
        this.onerror = null;
        this.ontimeout = null;
        this._method = "GET";
        this._url = "";
        this._headers = {{}};
        this._respHeaders = {{}};
        this._listeners = {{}};
        this._aborted = false;
    }}
    XHR.UNSENT = 0; XHR.OPENED = 1; XHR.HEADERS_RECEIVED = 2; XHR.LOADING = 3; XHR.DONE = 4;
    XHR.prototype._emit = function(type, evt) {{
        var fn = this["on" + type];
        if (typeof fn === "function") fn.call(this, evt || {{ target: this }});
        var list = this._listeners[type] || [];
        for (var i = 0; i < list.length; i++) list[i].call(this, evt || {{ target: this }});
    }};
    XHR.prototype.addEventListener = function(type, fn) {{
        if (typeof fn !== "function") return;
        (this._listeners[type] = this._listeners[type] || []).push(fn);
    }};
    XHR.prototype.removeEventListener = function(type, fn) {{
        var list = this._listeners[type];
        if (!list) return;
        this._listeners[type] = list.filter(function(x) {{ return x !== fn; }});
    }};
    XHR.prototype.open = function(method, url) {{
        this._method = String(method || "GET").toUpperCase();
        this._url = String(url || "");
        this._headers = {{}};
        this._respHeaders = {{}};
        this._aborted = false;
        this.readyState = 1;
        this._emit("readystatechange");
    }};
    XHR.prototype.setRequestHeader = function(name, value) {{
        this._headers[String(name)] = String(value);
    }};
    XHR.prototype.getResponseHeader = function(name) {{
        var key = String(name || "").toLowerCase();
        return Object.prototype.hasOwnProperty.call(this._respHeaders, key) ? this._respHeaders[key] : null;
    }};
    XHR.prototype.getAllResponseHeaders = function() {{
        var keys = Object.keys(this._respHeaders);
        return keys.map(function(k) {{ return k + ": " + this._respHeaders[k]; }}, this).join("\r\n");
    }};
    XHR.prototype.abort = function() {{
        this._aborted = true;
        this.readyState = 4;
        this._emit("abort");
    }};
    XHR.prototype.send = function(body) {{
        if (this._aborted) return;
        var opts = {{ method: this._method, headers: this._headers }};
        if (body !== undefined && body !== null && this._method !== "GET" && this._method !== "HEAD") {{
            opts.body = String(body);
        }}
        if (this.timeout > 0) opts.timeout = this.timeout;
        try {{
            var raw = __mioclip_native_fetch(this._url, JSON.stringify(opts));
            if (this._aborted) return;
            var res = JSON.parse(raw);
            if (res.error) {{
                this.readyState = 4;
                this.status = 0;
                this._emit("readystatechange");
                var errMsg = String(res.error).toLowerCase();
                if (errMsg.indexOf("timed out") >= 0 || errMsg.indexOf("timeout") >= 0) {{
                    this._emit("timeout");
                }} else {{
                    this._emit("error", {{ message: res.error, target: this }});
                }}
                return;
            }}
            this.status = res.status || 0;
            this.statusText = res.statusText || "";
            this.responseText = res.body || "";
            this.response = this.responseType === "json" ? JSON.parse(this.responseText || "null") : this.responseText;
            this._respHeaders = {{}};
            if (res.headers && typeof res.headers === "object") {{
                Object.keys(res.headers).forEach(function(k) {{
                    this._respHeaders[k.toLowerCase()] = String(res.headers[k]);
                }}, this);
            }}
            this.readyState = 2;
            this._emit("readystatechange");
            this.readyState = 4;
            this._emit("readystatechange");
            this._emit("load");
        }} catch (e) {{
            this.readyState = 4;
            this._emit("readystatechange");
            this._emit("error", {{ message: String(e), target: this }});
        }}
    }};
    return XHR;
}})();

var __mioclip_pending_tasks = Object.create(null);
globalThis.__mioclip_resolve_task = function(id, kind, rawJson) {{
    var entry = __mioclip_pending_tasks[id];
    if (!entry) return;
    delete __mioclip_pending_tasks[id];
    if (kind === "sleep") {{
        entry.resolve();
        return;
    }}
    var res = JSON.parse(rawJson);
    if (res.error) {{
        entry.reject(new Error(res.error));
        return;
    }}
    if (kind === "fetch") {{
        entry.resolve({{
            status: res.status,
            statusText: res.statusText,
            ok: res.ok,
            data: res.body,
            text: function() {{ return res.body; }},
            json: function() {{ return JSON.parse(res.body); }}
        }});
    }} else if (kind === "download") {{
        entry.resolve({{
            status: res.status,
            statusText: res.statusText,
            ok: !!res.ok,
            path: res.path,
            bytes: res.bytes,
            contentType: res.contentType || "",
            cached: !!res.cached
        }});
    }}
}};

globalThis.sleep = function(ms) {{
    return new Promise(function(resolve, reject) {{
        var id = __mioclip_native_sleep_async(Number(ms) || 0);
        if (id < 0) {{ reject(new Error("Too many pending async tasks (limit: 64)")); return; }}
        __mioclip_pending_tasks[id] = {{ resolve: resolve, reject: reject }};
    }});
}};
"#
    )
}
