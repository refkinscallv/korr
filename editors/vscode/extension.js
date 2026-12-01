// Korr language support for VS Code and the editors built on it.
//
// * completion, hover and parameter hints with types for the built-ins
//   (api.json, generated from the standard library docs) and for your own
//   functions, structs, enums, fields, methods, variables and imports;
// * go to definition (built-ins open stubs/stdlib.krr), find references,
//   highlights, rename, outline;
// * Format Document (`korr fmt -`), errors in the Problems panel
//   (`korr check --json`) with quick fixes for "did you mean" hints.
//
// Plain JavaScript without dependencies. The code reads Korr source with
// regular expressions and a small tokenizer; it is not a full parser, so it
// prefers to show nothing over showing something wrong.
"use strict";

const vscode = require("vscode");
const fs = require("fs");
const os = require("os");
const path = require("path");
const cp = require("child_process");

const API = JSON.parse(fs.readFileSync(path.join(__dirname, "api.json"), "utf8"));
const STUB = path.join(__dirname, "stubs", "stdlib.krr");
const MODULES = new Set(Object.keys(API.modules));
const KEYWORDS = new Set(API.keywords);
const GLOBALS = new Map(API.globals.map((e) => [e.name, e]));
const K = vscode.CompletionItemKind;
const IDENT = /[A-Za-z_]\w*/;

// Fields of the `req` map that HTTP handlers receive (see docs/en/06-web.md).
const REQUEST_FIELDS = [
    ["method", "str", 'HTTP method, e.g. "GET"'],
    ["path", "str", "URL path, decoded"],
    ["params", "map", "route parameters from `:name` and `*`"],
    ["query", "map", "query string values (strings)"],
    ["headers", "map", "request headers, lower-case names"],
    ["cookies", "map", "cookies sent by the client"],
    ["body", "str", "raw body text"],
    ["json", "any", "parsed body for `application/json`, else `null`"],
    ["form", "map", "form fields (urlencoded or multipart)"],
    ["files", "map", "uploaded files by field name"],
    ["session", "map", "the session, when `app.sessions` is on"],
    ["csrf_token", "str", "the CSRF token for this session"],
    ["csrf_field", "html", "hidden `<input>` with the CSRF token, for forms"],
    ["ip", "str", "client address"],
];

// ---------- signatures ----------

/** Splits "a, b = f(1, 2), ...c" at top-level commas. */
function splitTop(text) {
    const out = [];
    let depth = 0, quote = null, cur = "";
    for (const ch of text) {
        if (quote) {
            if (ch === quote) quote = null;
        } else if (ch === '"' || ch === "'") quote = ch;
        else if ("([{".includes(ch)) depth++;
        else if (")]}".includes(ch)) depth--;
        if (ch === "," && depth === 0 && !quote) {
            out.push(cur.trim());
            cur = "";
        } else cur += ch;
    }
    if (cur.trim()) out.push(cur.trim());
    return out;
}

/** Type of a literal expression, or null when it is not a simple literal. */
function literalType(expr) {
    const t = (expr || "").trim();
    if (!t) return null;
    if (/^html"/.test(t)) return "html";
    if (/^["']/.test(t)) return "str";
    if (/^-?\d[\d_]*$/.test(t)) return "int";
    if (/^-?\d[\d_]*\.\d+([eE][+-]?\d+)?$/.test(t)) return "float";
    if (/^(true|false)$/.test(t)) return "bool";
    if (t === "null") return "null";
    if (/^-?\d+\s*\.\.=?\s*-?\w+$/.test(t)) return "range";
    if (t.startsWith("[")) return "array";
    if (t.startsWith("{")) return "map";
    if (/^fn\s*\(/.test(t)) return "fn";
    return null;
}

/** "name?: type = default" (Korr parameter or doc notation) as a structure. */
function parseParam(text) {
    const m = text.trim().match(/^(\.\.\.)?([A-Za-z_]\w*)(\?)?\s*(?::\s*([^=]+?))?\s*(?:=\s*(.+))?$/);
    if (!m) return { name: text.trim(), type: "any", optional: false };
    const p = { name: m[2], type: (m[4] || "").trim(), optional: !!(m[3] || m[5]) };
    if (m[1]) p.variadic = true;
    if (m[5] !== undefined) p.default = m[5].trim();
    if (!p.type) p.type = literalType(p.default) || "any";
    return p;
}

function fmtParam(p) {
    const opt = p.optional && p.default === undefined ? "?" : "";
    const def = p.default !== undefined ? " = " + p.default : "";
    return (p.variadic ? "..." : "") + p.name + opt + ": " + p.type + def;
}

function fmtSig(title, ov) {
    return title + "(" + ov.params.map(fmtParam).join(", ") + ") -> " + (ov.returns || "any");
}

function paramText(p) {
    const bits = ["`" + p.type + "`"];
    if (p.variadic) bits.push("any number of values");
    if (p.default !== undefined) bits.push("optional, default `" + p.default + "`");
    else if (p.optional) bits.push("optional");
    return bits.join(", ");
}

/**
 * Markdown for a function or value: signatures, description, parameters and
 * return type, and where it comes from.
 */
function docFor(title, overloads, doc, where, valueType) {
    const md = new vscode.MarkdownString();
    if (overloads && overloads.length) {
        md.appendCodeblock(overloads.map((o) => fmtSig(title, o)).join("\n"), "korr");
    } else {
        md.appendCodeblock(title + (valueType ? ": " + valueType : ""), "korr");
    }
    if (doc) md.appendMarkdown(doc + "\n\n");
    if (overloads && overloads.length === 1) {
        const ov = overloads[0];
        if (ov.params.length) {
            md.appendMarkdown("**Parameters**\n\n");
            for (const p of ov.params) md.appendMarkdown("* `" + p.name + "`: " + paramText(p) + "\n");
            md.appendMarkdown("\n");
        }
        md.appendMarkdown("**Returns** `" + (ov.returns || "any") + "`\n\n");
    }
    if (where) md.appendMarkdown("*" + where + "*");
    return md;
}

function snippetFor(name, ov) {
    const req = ov ? ov.params.filter((p) => !p.optional && !p.variadic) : [];
    const parts = req.map((p, i) => "${" + (i + 1) + ":" + p.name.replace(/[$}\\]/g, "\\$&") + "}");
    return new vscode.SnippetString(name + "(" + parts.join(", ") + ")$0");
}

function completionItem(label, kind, detail, documentation, insert, sortGroup) {
    const it = new vscode.CompletionItem(label, kind);
    it.detail = detail;
    it.documentation = documentation;
    if (insert) {
        it.insertText = insert;
        it.command = { command: "editor.action.triggerParameterHints", title: "" };
    }
    if (sortGroup !== undefined) it.sortText = sortGroup + label;
    return it;
}

/** Completion item for a built-in entry of api.json. */
function apiItem(entry, owner, kind) {
    const title = owner ? owner + "." + entry.name : entry.name;
    const where = owner ? "built-in, " + owner : "built-in";
    if (!entry.overloads) {
        return completionItem(entry.name, K.Constant, title + ": " + entry.type, docFor(title, null, entry.doc, where, entry.type));
    }
    const ov = entry.overloads[0];
    return completionItem(entry.name, kind, fmtSig(entry.name, ov), docFor(title, entry.overloads, entry.doc, where), snippetFor(entry.name, ov));
}

// ---------- reading Korr source ----------

/**
 * Identifier tokens of a Korr text, skipping comments and string literals
 * (but not the code inside "{...}" interpolations). Returns [{name, line, col}].
 */
function identifiers(text) {
    const out = [];
    let i = 0, line = 0, col = 0;
    const n = text.length;
    const adv = (k) => {
        for (let j = 0; j < k && i < n; j++, i++) {
            if (text[i] === "\n") {
                line++;
                col = 0;
            } else col++;
        }
    };
    const stack = []; // interpolation brace depths for nested strings
    let inString = null; // '"', "'", '"""'
    let braces = 0;
    while (i < n) {
        const c = text[i];
        if (inString) {
            if (inString === "'" ) {
                adv(1);
                if (c === "'") inString = null;
                continue;
            }
            if (inString === '"""' && text.startsWith('"""', i)) {
                adv(3);
                inString = null;
                continue;
            }
            if (c === "\\") {
                adv(2);
                continue;
            }
            if (c === "{" && text[i + 1] === "{") {
                adv(2);
                continue;
            }
            if (c === "{") {
                stack.push({ quote: inString, braces });
                inString = null;
                braces = 0;
                adv(1);
                continue;
            }
            if (inString === '"' && c === '"') inString = null;
            adv(1);
            continue;
        }
        if (c === "/" && text[i + 1] === "/") {
            while (i < n && text[i] !== "\n") adv(1);
            continue;
        }
        if (c === "/" && text[i + 1] === "*") {
            const end = text.indexOf("*/", i + 2);
            adv((end < 0 ? n : end + 2) - i);
            continue;
        }
        if (c === "{" ) braces++;
        if (c === "}") {
            if (braces === 0 && stack.length) {
                const s = stack.pop();
                inString = s.quote;
                braces = s.braces;
                adv(1);
                continue;
            }
            braces--;
        }
        if (text.startsWith('"""', i)) {
            inString = '"""';
            adv(3);
            continue;
        }
        if (c === '"' || c === "'") {
            inString = c;
            adv(1);
            continue;
        }
        if (/[A-Za-z_]/.test(c) && (i === 0 || !/[\w]/.test(text[i - 1]))) {
            const m = text.slice(i).match(/^[A-Za-z_]\w*/);
            const prevDot = /\.\s*$/.test(text.slice(Math.max(0, i - 3), i)) && !/\.\.\s*$/.test(text.slice(Math.max(0, i - 3), i));
            out.push({ name: m[0], line, col, member: prevDot });
            adv(m[0].length);
            continue;
        }
        if (/\d/.test(c)) {
            const m = text.slice(i).match(/^[\d_.]+/);
            adv(m[0].length);
            continue;
        }
        adv(1);
    }
    return out;
}

/** Text of the balanced (...) group starting at text[open]. */
function balanced(text, open) {
    let depth = 0;
    for (let i = open; i < text.length; i++) {
        if (text[i] === "(") depth++;
        else if (text[i] === ")" && --depth === 0) return text.slice(open, i + 1);
        else if (text[i] === "\n" && depth === 0) break;
    }
    return "()";
}

/** The return annotation after a parameter list: "-> T". */
function returnAnnotation(rest) {
    const m = rest.match(/^\s*->\s*(\??[A-Za-z_]\w*)/);
    return m ? m[1] : null;
}

const cache = new Map(); // key -> { version, symbols }

/**
 * Definitions in a Korr file: functions, structs (fields, methods), enums
 * (variants), variables and imports, with positions and `//` doc comments.
 */
function scan(text, file) {
    const lines = text.split(/\r?\n/);
    const syms = { file, fns: new Map(), structs: new Map(), enums: new Map(), vars: new Map(), imports: new Map(), lines };
    let impl = null, implIndent = 0, struct = null, enm = null;
    let comment = [];
    let offset = 0;
    const ensureStruct = (name) => {
        if (!syms.structs.has(name)) syms.structs.set(name, { name, fields: [], methods: [], doc: "", line: -1, col: 0 });
        return syms.structs.get(name);
    };
    for (let i = 0; i < lines.length; i++) {
        const line = lines[i];
        const indent = line.match(/^\s*/)[0].length;
        const t = line.trim();
        const start = offset;
        offset += line.length + 1;
        if (t.startsWith("//")) {
            comment.push(t.replace(/^\/\/\s?/, ""));
            continue;
        }
        const doc = comment.join("\n");
        comment = [];
        if (!t) continue;
        if (impl && indent <= implIndent) impl = null;
        if ((struct || enm) && indent === 0) struct = enm = null;
        const col = (name) => line.indexOf(name, indent);

        let m;
        if ((m = t.match(/^struct\s+([A-Za-z_]\w*)/))) {
            struct = Object.assign(ensureStruct(m[1]), { doc, line: i, col: col(m[1]) });
            continue;
        }
        if ((m = t.match(/^enum\s+([A-Za-z_]\w*)/))) {
            enm = { name: m[1], variants: [], doc, line: i, col: col(m[1]) };
            syms.enums.set(m[1], enm);
            continue;
        }
        if (enm && indent > 0 && (m = t.match(/^([A-Z]\w*)\s*(\(.*\))?\s*$/))) {
            const params = m[2] ? splitTop(m[2].slice(1, -1)).map(parseParam) : [];
            enm.variants.push({ name: m[1], params, doc, line: i, col: col(m[1]) });
            continue;
        }
        if (struct && indent > 0 && (m = t.match(/^([A-Za-z_]\w*)\s*(?::\s*([^=]+?))?\s*(?:=\s*(.+))?$/))) {
            const p = parseParam(t);
            struct.fields.push({ name: m[1], type: p.type, default: m[3], doc, line: i, col: col(m[1]) });
            continue;
        }
        if ((m = t.match(/^impl\s+([A-Za-z_]\w*)/))) {
            impl = m[1];
            implIndent = indent;
            continue;
        }
        if ((m = t.match(/^fn\s+([A-Za-z_]\w*)\s*\(/))) {
            const open = start + line.indexOf("(", line.indexOf(m[1]));
            const group = balanced(text, open);
            const params = splitTop(group.slice(1, -1)).map(parseParam);
            const after = text.slice(open + group.length, text.indexOf("\n", open + group.length) >>> 0);
            const fn = { name: m[1], params, returns: returnAnnotation(after) || "any", doc, line: i, col: col(m[1]) };
            if (impl) {
                fn.isMethod = params.length > 0 && params[0].name === "self";
                if (fn.isMethod) fn.params = params.slice(1);
                fn.owner = impl;
                ensureStruct(impl).methods.push(fn);
            } else if (indent === 0) syms.fns.set(m[1], fn);
            continue;
        }
        if ((m = t.match(/^(let|const)\s+([A-Za-z_]\w*)\s*(?::\s*([^=]+?))?\s*(?:=\s*(.*))?$/))) {
            if (!syms.vars.has(m[2])) {
                syms.vars.set(m[2], { name: m[2], kind: m[1], type: m[3] && m[3].trim(), init: m[4] || "", doc, line: i, col: col(m[2]), indent });
            }
            continue;
        }
        if ((m = t.match(/^import\s+"([^"]+)"(?:\s+as\s+([A-Za-z_]\w*))?/))) {
            const alias = m[2] || path.basename(m[1]).replace(/\.krr$/, "").replace(/-/g, "_");
            const target = !file ? null : /^[a-z0-9][a-z0-9_-]*$/.test(m[1]) ? packageEntry(path.dirname(file), m[1]) : path.resolve(path.dirname(file), m[1]);
            syms.imports.set(alias, { path: target, line: i, col: col(m[2] || m[1]) });
        }
    }
    return syms;
}

/** Entry file of an installed package: korr_modules/<name> in this or a parent folder. */
function packageEntry(dir, name) {
    for (let d = dir; ; d = path.dirname(d)) {
        const pkg = path.join(d, "korr_modules", name);
        if (fs.existsSync(pkg)) {
            let main = "main.krr";
            try {
                const m = JSON.parse(fs.readFileSync(path.join(pkg, "korr.json"), "utf8")).main;
                if (typeof m === "string" && m.endsWith(".krr") && !m.includes("..")) main = m;
            } catch {}
            return path.join(pkg, main);
        }
        if (path.dirname(d) === d) return null;
    }
}

function symbolsOf(document) {
    const key = document.uri.toString();
    const hit = cache.get(key);
    if (hit && hit.version === document.version) return hit.symbols;
    const symbols = scan(document.getText(), document.uri.scheme === "file" ? document.uri.fsPath : null);
    cache.set(key, { version: document.version, symbols });
    return symbols;
}

function fileSymbols(file) {
    try {
        const stat = fs.statSync(file);
        const hit = cache.get(file);
        if (hit && hit.version === stat.mtimeMs) return hit.symbols;
        const symbols = scan(fs.readFileSync(file, "utf8"), file);
        cache.set(file, { version: stat.mtimeMs, symbols });
        return symbols;
    } catch {
        return null;
    }
}

// ---------- types ----------

/** The api.json type section for a Korr type name. */
function apiType(type) {
    const t = (type || "").replace(/^\?/, "");
    if (t === "int" || t === "float" || t === "num") return "number";
    if (t === "response") return "map";
    return API.types[t] ? t : null;
}

/** Return type of a call `callee(...)` (callee may be `mod.fn` or `x.method`). */
function callReturns(callee, ctx) {
    const parts = callee.split(".");
    if (parts.length === 1) {
        const f = ctx.syms.fns.get(callee);
        if (f) return f.returns;
        if (ctx.syms.structs.has(callee)) return callee;
        const g = GLOBALS.get(callee);
        if (g && g.overloads) return g.overloads[0].returns;
        return null;
    }
    const [recv, name] = [parts.slice(0, -1).join("."), parts[parts.length - 1]];
    if (parts.length === 2 && MODULES.has(recv) && !ctx.syms.vars.has(recv)) {
        const e = API.modules[recv].find((x) => x.name === name);
        return e && e.overloads ? e.overloads[0].returns : null;
    }
    if (ctx.syms.structs.has(recv)) {
        const m = ctx.syms.structs.get(recv).methods.find((x) => x.name === name);
        return m ? m.returns : null;
    }
    if (ctx.syms.enums.has(recv)) return recv;
    const t = inferExpr(recv, ctx);
    return t ? memberType(t, name, ctx, true) : null;
}

/** Type of `name` on a value of type `type` (a field, or a method's return type). */
function memberType(type, name, ctx, call) {
    const t = (type || "").replace(/^\?/, "");
    const s = ctx.syms.structs.get(t);
    if (s) {
        const f = s.fields.find((x) => x.name === name);
        if (f && !call) return f.type;
        const m = s.methods.find((x) => x.name === name);
        if (m) return m.returns;
        return null;
    }
    if (t === "request") {
        const f = REQUEST_FIELDS.find((x) => x[0] === name);
        return f ? f[1] : null;
    }
    const section = API.types[apiType(t)];
    const e = section && section.find((x) => x.name === name);
    if (!e) return null;
    return e.overloads ? e.overloads[0].returns : e.type;
}

/** Best guess of the type of an expression; null when unknown. */
function inferExpr(expr, ctx) {
    const t = (expr || "").trim();
    if (!t || (ctx.depth = (ctx.depth || 0) + 1) > 8) return null;
    try {
        const lit = literalType(t);
        if (lit && !t.startsWith("[") ) return lit;
        if (t.startsWith("[")) return "array";
        let m;
        if ((m = t.match(/^([A-Za-z_][\w.]*)\s*\((?:[^()]|\([^()]*\))*\)$/))) return callReturns(m[1], ctx);
        if ((m = t.match(/^([A-Z]\w*)\.([A-Z]\w*)$/)) && ctx.syms.enums.has(m[1])) return m[1];
        if ((m = t.match(/^([A-Za-z_]\w*)\.([A-Za-z_]\w*)$/))) {
            if (MODULES.has(m[1]) && !ctx.syms.vars.has(m[1])) {
                const e = API.modules[m[1]].find((x) => x.name === m[2]);
                return e ? e.type || null : null;
            }
            const base = typeOfName(m[1], ctx);
            return base ? memberType(base, m[2], ctx, false) : null;
        }
        if (/^[A-Za-z_]\w*$/.test(t)) return typeOfName(t, ctx);
        if (/^not\s|\s(==|!=|<=|>=|<|>|and|or|in)\s/.test(t)) return "bool";
        return null;
    } finally {
        ctx.depth--;
    }
}

/** Type of a variable or parameter visible at ctx.position. */
function typeOfName(name, ctx) {
    const { document, position, syms } = ctx;
    if (name === "self" && document) {
        for (let l = position.line; l >= 0; l--) {
            const m = document.lineAt(l).text.match(/^\s*impl\s+([A-Za-z_]\w*)/);
            if (m) return m[1];
        }
        return null;
    }
    if (document) {
        // the nearest enclosing function or lambda that declares it as a parameter
        const re = new RegExp("\\bfn\\b[^\\n]*\\(([^)]*\\b" + name + "\\b[^)]*)\\)");
        for (let l = position.line; l >= 0 && l > position.line - 300; l--) {
            const m = document.lineAt(l).text.match(re);
            if (m) {
                const p = splitTop(m[1]).map(parseParam).find((x) => x.name === name);
                if (p && p.type !== "any") return p.type;
                // an HTTP handler: app.get("/x", fn(req) ...)
                if (name === "req" && /\bapp\.(get|post|put|patch|delete|any|before|not_found)\s*\(/.test(document.lineAt(l).text)) return "request";
                // a WebSocket handler: app.ws("/x", { open: fn(ws) ..., message: fn(ws, text) ... })
                if (name === "ws" && /\b(open|message|close)\s*:|\bapp\.ws\s*\(/.test(document.lineAt(l).text)) return "websocket";
                if (p) return null;
            }
        }
    }
    const v = syms.vars.get(name);
    if (!v) return null;
    if (v.type) return v.type;
    if (v.init && !v.init.includes(name)) return inferExpr(v.init, { ...ctx, depth: ctx.depth });
    return null;
}

// ---------- completion ----------

function fnTitleSig(f, prefix) {
    return { title: (prefix || "") + f.name, ov: { params: f.params, returns: f.returns } };
}

function userFnItem(f, prefix, kind, where) {
    const { title, ov } = fnTitleSig(f, prefix);
    return completionItem(f.name, kind, fmtSig(f.name, ov), docFor(title, [ov], f.doc, where), snippetFor(f.name, ov), "0");
}

function structOverload(s) {
    return { params: s.fields.map((f) => ({ name: f.name, type: f.type || "any", optional: f.default !== undefined, default: f.default })), returns: s.name };
}

function structItem(s, prefix, where) {
    const ov = structOverload(s);
    const it = completionItem(s.name, K.Struct, fmtSig(s.name, ov), docFor((prefix || "") + s.name, [ov], s.doc, where), null, "0");
    const req = s.fields.filter((f) => f.default === undefined);
    it.insertText = new vscode.SnippetString(s.name + "(" + req.map((f, i) => f.name + ": ${" + (i + 1) + ":" + f.name + "}").join(", ") + ")$0");
    it.command = { command: "editor.action.triggerParameterHints", title: "" };
    return it;
}

function structMembers(s) {
    const items = s.fields.map((f) => {
        const title = s.name + "." + f.name;
        return completionItem(f.name, K.Field, f.name + ": " + (f.type || "any"), docFor(title, null, f.doc + (f.default ? "\n\nDefault: `" + f.default + "`" : ""), "field of " + s.name, f.type || "any"), null, "0");
    });
    for (const m of s.methods.filter((x) => x.isMethod)) items.push(userFnItem(m, s.name + ".", K.Method, "method of " + s.name));
    return items;
}

function where(syms, line) {
    return syms.file ? "defined in " + path.basename(syms.file) + ":" + (line + 1) : "defined in this file";
}

function localItems(syms, ctx, prefix, includeVars) {
    const items = [];
    for (const f of syms.fns.values()) items.push(userFnItem(f, prefix, K.Function, where(syms, f.line)));
    for (const s of syms.structs.values()) items.push(structItem(s, prefix, where(syms, s.line)));
    for (const e of syms.enums.values()) {
        items.push(completionItem(e.name, K.Enum, "enum " + e.name, docFor("enum " + e.name, null, e.doc + "\n\nVariants: " + e.variants.map((v) => "`" + v.name + "`").join(", "), where(syms, e.line)), null, "0"));
    }
    for (const v of syms.vars.values()) {
        if (!includeVars && v.kind !== "const" && prefix === "") continue;
        const type = v.type || (ctx ? inferExpr(v.init, ctx) : null) || "any";
        items.push(completionItem(v.name, v.kind === "const" ? K.Constant : K.Variable, v.kind + " " + v.name + ": " + type, docFor(v.kind + " " + prefix + v.name, null, v.doc, where(syms, v.line), type), null, "0"));
    }
    return items;
}

function memberItems(receiver, ctx) {
    const syms = ctx.syms;
    if (MODULES.has(receiver) && !syms.vars.has(receiver)) {
        return API.modules[receiver].map((e) => apiItem(e, receiver, K.Function));
    }
    if (syms.imports.has(receiver)) {
        const imp = syms.imports.get(receiver);
        const other = imp.path && fileSymbols(imp.path);
        if (other) return localItems(other, null, receiver + ".", false);
    }
    if (syms.structs.has(receiver)) {
        return syms.structs.get(receiver).methods.filter((f) => !f.isMethod).map((f) => userFnItem(f, receiver + ".", K.Method, "static method of " + receiver));
    }
    if (syms.enums.has(receiver)) {
        const e = syms.enums.get(receiver);
        return e.variants.map((v) => {
            const ov = { params: v.params, returns: e.name };
            const it = completionItem(v.name, K.EnumMember, v.params.length ? fmtSig(v.name, ov) : e.name + "." + v.name, docFor(e.name + "." + v.name, v.params.length ? [ov] : null, v.doc, "variant of " + e.name, e.name), v.params.length ? snippetFor(v.name, ov) : null, "0");
            return it;
        });
    }
    const type = typeOfName(receiver, ctx);
    if (type === "request") {
        return REQUEST_FIELDS.map(([name, t, d]) => completionItem(name, K.Field, name + ": " + t, docFor("req." + name, null, d, "HTTP request", t), null, "0"));
    }
    const s = type && syms.structs.get(type.replace(/^\?/, ""));
    if (s) return structMembers(s);
    const section = type && apiType(type);
    if (section) return API.types[section].map((e) => apiItem(e, section, K.Method));
    // Unknown type: every built-in method (labelled with its types) and struct member.
    const byName = new Map();
    for (const [ty, list] of Object.entries(API.types)) {
        for (const e of list) {
            if (!byName.has(e.name)) byName.set(e.name, { e, types: [] });
            byName.get(e.name).types.push(ty);
        }
    }
    const items = [];
    for (const { e, types } of byName.values()) {
        const it = apiItem(e, types[0], K.Method);
        it.detail = (e.overloads ? fmtSig(e.name, e.overloads[0]) : e.name + ": " + e.type) + "   (" + types.join(", ") + ")";
        it.sortText = "1" + e.name;
        items.push(it);
    }
    for (const st of syms.structs.values()) items.push(...structMembers(st));
    return items;
}

function insideStringOrComment(before) {
    if (/^\s*\/\//.test(before)) return true;
    const quotes = (before.match(/(?<!\\)"/g) || []).length;
    return quotes % 2 === 1 && before.lastIndexOf("{") <= before.lastIndexOf("}");
}

const completionProvider = {
    provideCompletionItems(document, position) {
        const before = document.lineAt(position.line).text.slice(0, position.character);
        if (insideStringOrComment(before)) return [];
        const syms = symbolsOf(document);
        const ctx = { syms, document, position };
        const member = before.match(/([A-Za-z_]\w*)\s*\.\s*\w*$/);
        if (member && !/\.\.\s*\w*$/.test(before)) return memberItems(member[1], ctx);
        const items = [];
        for (const e of API.globals) items.push(apiItem(e, null, K.Function));
        for (const mod of MODULES) {
            const it = completionItem(mod, K.Module, "module " + mod, new vscode.MarkdownString("Built-in module `" + mod + "`:\n\n" + API.modules[mod].map((e) => "* `" + mod + "." + (e.overloads ? fmtSig(e.name, e.overloads[0]) : e.name + ": " + e.type) + "`").join("\n")));
            it.command = { command: "editor.action.triggerSuggest", title: "" };
            it.insertText = mod + ".";
            items.push(it);
        }
        for (const k of KEYWORDS) items.push(completionItem(k, K.Keyword, "keyword"));
        items.push(...localItems(syms, ctx, "", true));
        for (const [alias, imp] of syms.imports) items.push(completionItem(alias, K.Module, "import " + alias, imp.path ? new vscode.MarkdownString("`" + imp.path + "`") : undefined, null, "0"));
        return items;
    },
};

// ---------- looking a name up ----------

/** The identifier under the cursor and the receiver before a dot. */
function wordAt(document, position) {
    const range = document.getWordRangeAtPosition(position, IDENT);
    if (!range) return null;
    const name = document.getText(range);
    const before = document.lineAt(position.line).text.slice(0, range.start.character);
    const m = before.match(/([A-Za-z_]\w*)\s*\.\s*$/);
    return { name, range, receiver: m && !/\.\.\s*$/.test(before) ? m[1] : null };
}

/**
 * What a name refers to: { title, overloads?, type?, doc, where, location? }.
 * location is { file, line, col } (built-ins point into the stub file).
 */
function resolve(receiver, name, document, position) {
    const syms = symbolsOf(document);
    const ctx = { syms, document, position };
    const here = (line, col) => ({ file: document.uri.fsPath, line, col, uri: document.uri });
    const builtin = (e, owner) => ({
        title: owner ? owner + "." + e.name : e.name,
        overloads: e.overloads,
        type: e.type,
        doc: e.doc,
        where: owner ? "built-in, " + owner : "built-in",
        location: e.stub_line !== undefined ? { file: STUB, line: e.stub_line, col: 0 } : null,
        builtin: true,
    });
    const userFn = (f, prefix, s) => ({
        title: prefix + f.name,
        overloads: [{ params: f.params, returns: f.returns }],
        doc: f.doc,
        where: where(s, f.line),
        location: s === syms ? here(f.line, f.col) : { file: s.file, line: f.line, col: f.col },
    });
    if (!receiver) {
        const f = syms.fns.get(name);
        if (f) return userFn(f, "", syms);
        const s = syms.structs.get(name);
        if (s && s.line >= 0) return { title: name, overloads: [structOverload(s)], doc: s.doc, where: where(syms, s.line), location: here(s.line, s.col) };
        const e = syms.enums.get(name);
        if (e) return { title: "enum " + name, doc: e.doc + "\n\nVariants: " + e.variants.map((v) => "`" + v.name + "`").join(", "), where: where(syms, e.line), location: here(e.line, e.col) };
        if (syms.imports.has(name)) {
            const imp = syms.imports.get(name);
            return { title: "import " + name, doc: imp.path ? "`" + imp.path + "`" : "", where: "module", location: imp.path ? { file: imp.path, line: 0, col: 0 } : here(imp.line, imp.col) };
        }
        const v = syms.vars.get(name);
        const paramType = typeOfName(name, ctx);
        if (v) {
            const type = v.type || paramType || inferExpr(v.init, ctx) || "any";
            return { title: v.kind + " " + name, type, doc: (v.doc ? v.doc + "\n\n" : "") + (v.init ? "`" + name + " = " + v.init + "`" : ""), where: where(syms, v.line), location: here(v.line, v.col) };
        }
        const g = GLOBALS.get(name);
        if (g) return builtin(g, null);
        if (MODULES.has(name)) return { title: "module " + name, doc: "Built-in module `" + name + "`", where: "built-in", builtin: true };
        if (paramType) return { title: name, type: paramType, doc: "", where: "parameter" };
        // a method, field or enum variant named where it is defined
        for (const st of syms.structs.values()) {
            const m = st.methods.find((x) => x.name === name && x.line === position.line);
            if (m) return userFn(m, st.name + ".", syms);
            const f = st.fields.find((x) => x.name === name && x.line === position.line);
            if (f) return { title: st.name + "." + name, type: f.type || "any", doc: f.doc, where: "field of " + st.name, location: here(f.line, f.col) };
        }
        for (const e of syms.enums.values()) {
            const v = e.variants.find((x) => x.name === name);
            if (v) return { title: e.name + "." + name, overloads: v.params.length ? [{ params: v.params, returns: e.name }] : null, type: e.name, doc: v.doc, where: "variant of " + e.name, location: here(v.line, v.col) };
        }
        return null;
    }
    if (MODULES.has(receiver) && !syms.vars.has(receiver)) {
        const e = API.modules[receiver].find((x) => x.name === name);
        return e ? builtin(e, receiver) : null;
    }
    if (syms.imports.has(receiver)) {
        const imp = syms.imports.get(receiver);
        const other = imp.path && fileSymbols(imp.path);
        if (!other) return null;
        const f = other.fns.get(name);
        if (f) return userFn(f, receiver + ".", other);
        const s = other.structs.get(name);
        if (s) return { title: receiver + "." + name, overloads: [structOverload(s)], doc: s.doc, where: where(other, s.line), location: { file: other.file, line: s.line, col: s.col } };
        const v = other.vars.get(name);
        if (v) return { title: receiver + "." + name, type: v.type || inferExpr(v.init, { syms: other, depth: 0 }) || "any", doc: v.doc, where: where(other, v.line), location: { file: other.file, line: v.line, col: v.col } };
        return null;
    }
    if (syms.enums.has(receiver)) {
        const e = syms.enums.get(receiver);
        const v = e.variants.find((x) => x.name === name);
        if (v) return { title: receiver + "." + name, overloads: v.params.length ? [{ params: v.params, returns: receiver }] : null, type: receiver, doc: v.doc, where: "variant of " + receiver, location: here(v.line, v.col) };
    }
    const type = syms.structs.has(receiver) ? receiver : typeOfName(receiver, ctx);
    const s = type && syms.structs.get(type.replace(/^\?/, ""));
    if (s) {
        const f = s.fields.find((x) => x.name === name);
        if (f) return { title: s.name + "." + name, type: f.type || "any", doc: f.doc, where: "field of " + s.name, location: here(f.line, f.col) };
        const m = s.methods.find((x) => x.name === name);
        if (m) return userFn(m, s.name + ".", syms);
    }
    if (type === "request") {
        const f = REQUEST_FIELDS.find((x) => x[0] === name);
        if (f) return { title: "req." + name, type: f[1], doc: f[2], where: "HTTP request" };
    }
    for (const [ty, list] of Object.entries(API.types)) {
        if (type && ty !== apiType(type)) continue;
        const e = list.find((x) => x.name === name);
        if (e) return builtin(e, ty);
    }
    return null;
}

function hoverMarkdown(r) {
    return docFor(r.title, r.overloads, r.doc, r.where, r.type);
}

// ---------- signature help ----------

/** The call around the cursor: { callee, argIndex }. */
function callAt(document, position) {
    const text = document.getText(new vscode.Range(new vscode.Position(Math.max(0, position.line - 30), 0), position));
    let depth = 0, args = 0;
    for (let i = text.length - 1; i >= 0; i--) {
        const ch = text[i];
        if (")]}".includes(ch)) depth++;
        else if ("[{".includes(ch)) {
            if (depth === 0) return null;
            depth--;
        } else if (ch === "(") {
            if (depth === 0) {
                const m = text.slice(0, i).match(/(?:([A-Za-z_]\w*)\s*\.\s*)?([A-Za-z_]\w*)\s*$/);
                return m ? { receiver: m[1], name: m[2], argIndex: args } : null;
            }
            depth--;
        } else if (ch === "," && depth === 0) args++;
    }
    return null;
}

const signatureProvider = {
    provideSignatureHelp(document, position) {
        const call = callAt(document, position);
        if (!call || KEYWORDS.has(call.name)) return null;
        const r = resolve(call.receiver, call.name, document, position);
        if (!r || !r.overloads || !r.overloads.length) return null;
        const help = new vscode.SignatureHelp();
        const title = r.title.replace(/^(let|const|enum) /, "");
        for (const ov of r.overloads) {
            const label = fmtSig(title, ov);
            const sig = new vscode.SignatureInformation(label, new vscode.MarkdownString(r.doc || ""));
            sig.parameters = ov.params.map((p) => new vscode.ParameterInformation(fmtParam(p), new vscode.MarkdownString("`" + p.name + "`: " + paramText(p))));
            help.signatures.push(sig);
        }
        const fits = (s) => s.parameters.length > call.argIndex || s.parameters.some((p) => String(p.label).startsWith("..."));
        help.activeSignature = Math.max(0, help.signatures.findIndex(fits));
        const sig = help.signatures[help.activeSignature];
        const rest = sig.parameters.findIndex((p) => String(p.label).startsWith("..."));
        help.activeParameter = rest >= 0 && call.argIndex >= rest ? rest : call.argIndex;
        return help;
    },
};

const hoverProvider = {
    provideHover(document, position) {
        const w = wordAt(document, position);
        if (!w || KEYWORDS.has(w.name)) return null;
        const r = resolve(w.receiver, w.name, document, position);
        return r ? new vscode.Hover(hoverMarkdown(r), w.range) : null;
    },
};

// ---------- definition, references, rename, outline ----------

function toLocation(loc) {
    const uri = loc.uri || vscode.Uri.file(loc.file);
    return new vscode.Location(uri, new vscode.Position(loc.line, loc.col || 0));
}

const definitionProvider = {
    provideDefinition(document, position) {
        const w = wordAt(document, position);
        if (!w) return null;
        const r = resolve(w.receiver, w.name, document, position);
        return r && r.location ? toLocation(r.location) : null;
    },
};

/** .krr files of the workspace (plus the current one), without packages and build folders. */
async function workspaceKorrFiles(document) {
    const uris = await vscode.workspace.findFiles("**/*.krr", "{**/korr_modules/**,**/target/**,**/node_modules/**,**/.git/**}", 2000);
    const files = new Map(uris.map((u) => [u.toString(), u]));
    files.set(document.uri.toString(), document.uri);
    return [...files.values()];
}

function textOf(uri) {
    const open = vscode.workspace.textDocuments.find((d) => d.uri.toString() === uri.toString());
    if (open) return open.getText();
    try {
        return fs.readFileSync(uri.fsPath, "utf8");
    } catch {
        return null;
    }
}

/** Occurrences of an identifier: members (`x.name`) or plain names. */
function occurrences(text, name, member) {
    return identifiers(text).filter((t) => t.name === name && (member === undefined || t.member === member));
}

const referenceProvider = {
    async provideReferences(document, position) {
        const w = wordAt(document, position);
        if (!w || KEYWORDS.has(w.name)) return [];
        const member = !!w.receiver;
        const out = [];
        for (const uri of await workspaceKorrFiles(document)) {
            const text = textOf(uri);
            if (text === null) continue;
            for (const o of occurrences(text, w.name, member)) {
                out.push(new vscode.Location(uri, new vscode.Range(o.line, o.col, o.line, o.col + w.name.length)));
            }
        }
        return out;
    },
};

const highlightProvider = {
    provideDocumentHighlights(document, position) {
        const w = wordAt(document, position);
        if (!w || KEYWORDS.has(w.name)) return [];
        return occurrences(document.getText(), w.name, !!w.receiver).map(
            (o) => new vscode.DocumentHighlight(new vscode.Range(o.line, o.col, o.line, o.col + w.name.length)),
        );
    },
};

const renameProvider = {
    prepareRename(document, position) {
        const w = wordAt(document, position);
        if (!w || KEYWORDS.has(w.name)) throw new Error("This is not a name you can rename.");
        const r = resolve(w.receiver, w.name, document, position);
        if (r && r.builtin) throw new Error("'" + w.name + "' is built into Korr and cannot be renamed.");
        return w.range;
    },
    async provideRenameEdits(document, position, newName) {
        if (!/^[A-Za-z_]\w*$/.test(newName) || KEYWORDS.has(newName)) throw new Error("'" + newName + "' is not a valid Korr name.");
        const w = wordAt(document, position);
        const edit = new vscode.WorkspaceEdit();
        // a field or method is renamed where it is defined as well as after dots
        const r = resolve(w.receiver, w.name, document, position);
        const member = w.receiver ? true : undefined;
        for (const uri of await workspaceKorrFiles(document)) {
            const text = textOf(uri);
            if (text === null) continue;
            for (const o of occurrences(text, w.name, r && r.where && /field|method/.test(r.where) ? undefined : member)) {
                edit.replace(uri, new vscode.Range(o.line, o.col, o.line, o.col + w.name.length), newName);
            }
        }
        return edit;
    },
};

const symbolProvider = {
    provideDocumentSymbols(document) {
        const syms = symbolsOf(document);
        const S = vscode.SymbolKind;
        const lineRange = (l, c, len) => new vscode.Range(l, c, l, c + len);
        const mk = (name, detail, kind, line, col) => {
            const r = lineRange(line, col, name.length);
            return new vscode.DocumentSymbol(name, detail, kind, new vscode.Range(line, 0, line, document.lineAt(line).text.length), r);
        };
        const out = [];
        for (const f of syms.fns.values()) out.push(mk(f.name, fmtSig("", { params: f.params, returns: f.returns }), S.Function, f.line, f.col));
        for (const s of syms.structs.values()) {
            if (s.line < 0) continue;
            const sym = mk(s.name, "struct", S.Struct, s.line, s.col);
            sym.children = s.fields.map((f) => mk(f.name, f.type || "any", S.Field, f.line, f.col));
            for (const m of s.methods) sym.children.push(mk(m.name, fmtSig("", { params: m.params, returns: m.returns }), S.Method, m.line, m.col));
            out.push(sym);
        }
        for (const e of syms.enums.values()) {
            const sym = mk(e.name, "enum", S.Enum, e.line, e.col);
            sym.children = e.variants.map((v) => mk(v.name, "", S.EnumMember, v.line, v.col));
            out.push(sym);
        }
        for (const v of syms.vars.values()) {
            if (v.indent === 0) out.push(mk(v.name, v.type || "", v.kind === "const" ? S.Constant : S.Variable, v.line, v.col));
        }
        return out.sort((a, b) => a.range.start.line - b.range.start.line);
    },
};

// ---------- the korr program: formatting and diagnostics ----------

function korrBinary() {
    const configured = vscode.workspace.getConfiguration("korr").get("path", "");
    if (configured) return configured;
    if (process.platform === "win32") {
        const local = process.env.LOCALAPPDATA && path.join(process.env.LOCALAPPDATA, "Programs", "Korr", "korr.exe");
        if (local && fs.existsSync(local)) return local;
    }
    return "korr";
}

let warnedMissing = false;
function runKorr(args, input) {
    const r = cp.spawnSync(korrBinary(), args, { input, encoding: "utf8", timeout: 20000, windowsHide: true });
    if (r.error) {
        if (!warnedMissing && r.error.code === "ENOENT") {
            warnedMissing = true;
            vscode.window.showWarningMessage("Korr: the korr program was not found. Install Korr or set \"korr.path\" in settings to get formatting and error checking.");
        }
        return null;
    }
    return r;
}

const formattingProvider = {
    provideDocumentFormattingEdits(document) {
        const r = runKorr(["fmt", "-"], document.getText());
        if (!r) return [];
        if (r.status !== 0) {
            vscode.window.showErrorMessage("Korr: cannot format: " + (r.stderr || "").trim().replace(/^error:\s*/, ""));
            return [];
        }
        if (r.stdout === document.getText()) return [];
        const all = new vscode.Range(0, 0, document.lineCount, 0);
        return [vscode.TextEdit.replace(all, r.stdout)];
    },
};

const diagnostics = vscode.languages.createDiagnosticCollection("korr");
const timers = new Map();

function check(document) {
    if (document.languageId !== "korr" || document.uri.scheme !== "file") return;
    if (!vscode.workspace.getConfiguration("korr").get("diagnostics", true)) return diagnostics.delete(document.uri);
    // check the editor's text (saved or not) through a temporary file
    const tmp = path.join(os.tmpdir(), "korr-check-" + process.pid + "-" + path.basename(document.uri.fsPath));
    try {
        fs.writeFileSync(tmp, document.getText());
    } catch {
        return;
    }
    const r = runKorr(["check", "--json", tmp]);
    try {
        fs.unlinkSync(tmp);
    } catch {}
    if (!r) return;
    let items = [];
    try {
        items = JSON.parse(r.stdout || "[]");
    } catch {
        return;
    }
    const list = items.map((e) => {
        const line = Math.max(0, Math.min(document.lineCount - 1, (e.line || 1) - 1));
        const text = document.lineAt(line).text;
        // underline the name the message is about, else the whole line
        const quoted = (e.message.match(/'([^']+)'/) || [])[1];
        const at = quoted ? text.indexOf(quoted) : -1;
        const range = at >= 0 ? new vscode.Range(line, at, line, at + quoted.length) : new vscode.Range(line, text.length - text.trimStart().length, line, text.length);
        const d = new vscode.Diagnostic(range, e.kind + ": " + e.message + (e.hint ? "\n" + e.hint : ""), vscode.DiagnosticSeverity.Error);
        d.source = "korr";
        d.code = e.kind;
        if (e.hint) d.korrHint = e.hint;
        return d;
    });
    diagnostics.set(document.uri, list);
}

function scheduleCheck(document) {
    const key = document.uri.toString();
    clearTimeout(timers.get(key));
    timers.set(key, setTimeout(() => check(document), 500));
}

const codeActionProvider = {
    provideCodeActions(document, range, context) {
        const actions = [];
        for (const d of context.diagnostics) {
            if (d.source !== "korr") continue;
            const m = (d.message.match(/did you mean '([^']+)'/) || [])[1];
            if (!m) continue;
            const fix = new vscode.CodeAction("Change to '" + m + "'", vscode.CodeActionKind.QuickFix);
            fix.edit = new vscode.WorkspaceEdit();
            fix.edit.replace(document.uri, d.range, m);
            fix.diagnostics = [d];
            fix.isPreferred = true;
            actions.push(fix);
        }
        return actions;
    },
};

function activate(context) {
    const sel = { language: "korr" };
    context.subscriptions.push(
        vscode.languages.registerCompletionItemProvider(sel, completionProvider, "."),
        vscode.languages.registerSignatureHelpProvider(sel, signatureProvider, "(", ","),
        vscode.languages.registerHoverProvider(sel, hoverProvider),
        vscode.languages.registerDefinitionProvider(sel, definitionProvider),
        vscode.languages.registerReferenceProvider(sel, referenceProvider),
        vscode.languages.registerDocumentHighlightProvider(sel, highlightProvider),
        vscode.languages.registerRenameProvider(sel, renameProvider),
        vscode.languages.registerDocumentSymbolProvider(sel, symbolProvider),
        vscode.languages.registerDocumentFormattingEditProvider(sel, formattingProvider),
        vscode.languages.registerCodeActionsProvider(sel, codeActionProvider, { providedCodeActionKinds: [vscode.CodeActionKind.QuickFix] }),
        diagnostics,
        vscode.workspace.onDidOpenTextDocument(check),
        vscode.workspace.onDidSaveTextDocument(check),
        vscode.workspace.onDidChangeTextDocument((e) => scheduleCheck(e.document)),
        vscode.workspace.onDidCloseTextDocument((d) => {
            cache.delete(d.uri.toString());
            diagnostics.delete(d.uri);
        }),
    );
    vscode.workspace.textDocuments.forEach(check);
}

function deactivate() {}

module.exports = { activate, deactivate, _test: { scan, parseParam, fmtSig, identifiers, inferExpr, resolve, callAt, API } };
