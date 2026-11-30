// Korr language support for VS Code: completions, hover docs and parameter
// hints for the built-in functions, modules and methods, and for the
// functions, structs, variables and imports in your own files.
//
// Plain JavaScript with no dependencies, so the extension works by copying
// this folder; the built-in API comes from api.json (generated from the
// standard-library docs by editors/tools/gen-api.py).
"use strict";

const vscode = require("vscode");
const fs = require("fs");
const path = require("path");

const API = JSON.parse(fs.readFileSync(path.join(__dirname, "api.json"), "utf8"));
const MODULES = new Set(Object.keys(API.modules));
const K = vscode.CompletionItemKind;

// ---------- helpers ----------

function docOf(entry) {
    return entry.doc;
}

/** Splits "(a, b = f(1), ...rest)" into ["a", "b = f(1)", "...rest"]. */
function params(sig) {
    const inner = sig.trim().replace(/^\(/, "").replace(/\)$/, "");
    const out = [];
    let depth = 0, cur = "";
    for (const ch of inner) {
        if ("([{".includes(ch)) depth++;
        if (")]}".includes(ch)) depth--;
        if (ch === "," && depth === 0) {
            out.push(cur.trim());
            cur = "";
        } else cur += ch;
    }
    if (cur.trim()) out.push(cur.trim());
    return out;
}

function isRequired(p) {
    return !p.endsWith("?") && !p.includes("=") && !p.startsWith("...");
}

/** Snippet inserting the call with placeholders for the required parameters. */
function callSnippet(name, sig) {
    const req = params(sig).filter(isRequired);
    const parts = req.map((p, i) => "${" + (i + 1) + ":" + p.replace(/[$}\\]/g, "\\$&") + "}");
    return new vscode.SnippetString(name + "(" + parts.join(", ") + ")$0");
}

function markdown(title, sigs, doc) {
    const md = new vscode.MarkdownString();
    const lines = sigs.length ? sigs.map((s) => title + s) : [title];
    md.appendCodeblock(lines.join("\n"), "korr");
    if (doc) md.appendMarkdown(doc);
    return md;
}

function item(label, kind, detail, doc, insert) {
    const it = new vscode.CompletionItem(label, kind);
    it.detail = detail;
    if (doc) it.documentation = doc;
    if (insert) {
        it.insertText = insert;
        it.command = { command: "editor.action.triggerParameterHints", title: "" };
    }
    return it;
}

function apiItem(entry, prefix, kind) {
    const title = prefix + entry.name;
    const md = markdown(title, entry.sigs, docOf(entry));
    if (!entry.sigs.length) return item(entry.name, K.Constant, title, md);
    return item(entry.name, kind, title + entry.sigs[0], md, callSnippet(entry.name, entry.sigs[0]));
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

// ---------- symbols of a Korr file ----------

const cache = new Map(); // uri -> { version, symbols }

/**
 * Functions, structs (fields, methods), variables and imports of a file.
 * Doc comments are the `//` lines directly above a definition.
 */
function scan(text, file) {
    const lines = text.split(/\r?\n/);
    const syms = { fns: new Map(), structs: new Map(), vars: new Map(), imports: new Map() };
    let impl = null, implIndent = 0, struct = null;
    let comment = [];
    let offset = 0;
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
        if (struct && indent === 0) struct = null;

        let m;
        if ((m = t.match(/^struct\s+([A-Za-z_]\w*)/))) {
            struct = { name: m[1], fields: [], methods: [], doc, line: i };
            syms.structs.set(m[1], struct);
            continue;
        }
        if (struct && indent > 0 && (m = t.match(/^([A-Za-z_]\w*)\s*(?::\s*([^=]+?))?\s*(?:=\s*(.+))?$/))) {
            struct.fields.push({ name: m[1], type: (m[2] || "").trim(), def: m[3], doc });
            continue;
        }
        if ((m = t.match(/^impl\s+([A-Za-z_]\w*)/))) {
            impl = m[1];
            implIndent = indent;
            continue;
        }
        if ((m = t.match(/^fn\s+([A-Za-z_]\w*)\s*\(/))) {
            const sig = balanced(text, start + line.indexOf("(", line.indexOf(m[1])));
            const fn = { name: m[1], sig, doc, line: i };
            if (impl) {
                if (!syms.structs.has(impl)) syms.structs.set(impl, { name: impl, fields: [], methods: [], doc: "" });
                const ps = params(sig);
                fn.isMethod = ps[0] === "self";
                if (fn.isMethod) fn.sig = "(" + ps.slice(1).join(", ") + ")";
                syms.structs.get(impl).methods.push(fn);
            } else if (indent === 0) syms.fns.set(m[1], fn);
            continue;
        }
        if ((m = t.match(/^(let|const)\s+([A-Za-z_]\w*)\s*(?::\s*[^=]+)?(?:=\s*(.*))?$/))) {
            if (!syms.vars.has(m[2])) syms.vars.set(m[2], { name: m[2], kind: m[1], init: m[3] || "", doc, line: i });
            continue;
        }
        if ((m = t.match(/^import\s+"([^"]+)"(?:\s+as\s+([A-Za-z_]\w*))?/))) {
            const alias = m[2] || path.basename(m[1]).replace(/\.krr$/, "").replace(/-/g, "_");
            const target = !file ? null : /^[a-z0-9][a-z0-9_-]*$/.test(m[1]) ? packageEntry(path.dirname(file), m[1]) : path.resolve(path.dirname(file), m[1]);
            syms.imports.set(alias, target);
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

/** Best guess of what a variable holds: a built-in type or a struct name. */
function typeOf(name, syms, document, position) {
    if (name === "self") {
        // the impl block enclosing the cursor
        for (let l = position.line; l >= 0; l--) {
            const m = document.lineAt(l).text.match(/^\s*impl\s+([A-Za-z_]\w*)/);
            if (m) return m[1];
        }
        return null;
    }
    const v = syms.vars.get(name);
    let init = v ? v.init.trim() : "";
    if (!v) {
        // a parameter with a type annotation: fn f(user: User)
        const re = new RegExp("\\b" + name + "\\s*:\\s*\\??([A-Za-z_]\\w*)");
        for (let l = position.line; l >= 0 && l > position.line - 200; l--) {
            const text = document.lineAt(l).text;
            const m = /^\s*fn\b/.test(text) && text.match(re);
            if (m) return m[1];
        }
        return null;
    }
    let m;
    if ((m = init.match(/^([A-Z]\w*)\s*\(/)) && syms.structs.has(m[1])) return m[1];
    if ((m = init.match(/^([A-Z]\w*)\.\w+\s*\(/)) && syms.structs.has(m[1])) return m[1];
    if (/^(html)?["']/.test(init)) return "str";
    if (/^\[/.test(init) || /^range\(/.test(init)) return "array";
    if (/^\{/.test(init)) return "map";
    if (/^-?\d/.test(init)) return init.includes("..") ? "range" : "number";
    if (/^http\.app\(/.test(init)) return "app";
    if (/^db\.open\(/.test(init)) return "connection";
    return null;
}

// ---------- providers ----------

function memberItems(receiver, syms, document, position) {
    if (MODULES.has(receiver) && !syms.vars.has(receiver)) {
        return API.modules[receiver].map((e) => apiItem(e, receiver + ".", K.Function));
    }
    if (syms.imports.has(receiver)) {
        const other = syms.imports.get(receiver) && fileSymbols(syms.imports.get(receiver));
        if (other) return localItems(other, receiver + ".", false);
    }
    if (syms.structs.has(receiver)) {
        // static methods: User.guest()
        return syms.structs.get(receiver).methods.filter((f) => !f.isMethod).map((f) => fnItem(f, receiver + ".", K.Method));
    }
    const type = typeOf(receiver, syms, document, position);
    if (type && syms.structs.has(type)) return structMembers(syms.structs.get(type));
    if (type && API.types[type]) return API.types[type].map((e) => apiItem(e, type + ".", K.Method));
    // Unknown: every built-in method (labelled with its types) and struct member.
    const byName = new Map();
    for (const [ty, list] of Object.entries(API.types)) {
        for (const e of list) {
            if (!byName.has(e.name)) byName.set(e.name, { e, types: [] });
            byName.get(e.name).types.push(ty);
        }
    }
    const items = [];
    for (const { e, types } of byName.values()) {
        const it = apiItem(e, "", K.Method);
        it.detail = e.name + e.sigs[0] + "  (" + types.join(", ") + ")";
        it.sortText = "1" + e.name;
        items.push(it);
    }
    for (const s of syms.structs.values()) {
        for (const it of structMembers(s)) {
            it.sortText = "0" + it.label;
            items.push(it);
        }
    }
    return items;
}

function structMembers(s) {
    const items = s.fields.map((f) => {
        const title = s.name + "." + f.name + (f.type ? ": " + f.type : "") + (f.def ? " = " + f.def : "");
        return item(f.name, K.Field, title, markdown(title, [], f.doc));
    });
    for (const f of s.methods.filter((f) => f.isMethod)) items.push(fnItem(f, s.name + ".", K.Method));
    return items;
}

function fnItem(f, prefix, kind) {
    return item(f.name, kind, prefix + f.name + f.sig, markdown(prefix + f.name, [f.sig], f.doc), callSnippet(f.name, f.sig));
}

function localItems(syms, prefix, includeVars) {
    const items = [];
    for (const f of syms.fns.values()) items.push(fnItem(f, prefix, K.Function));
    for (const s of syms.structs.values()) {
        const sig = "(" + s.fields.map((f) => f.name + (f.def ? "?" : "")).join(", ") + ")";
        const md = markdown(prefix + s.name, [sig], (s.doc ? s.doc + "\n\n" : "") +
            s.fields.map((f) => "* `" + f.name + (f.type ? ": " + f.type : "") + (f.def ? " = " + f.def : "") + "`").join("\n"));
        const it = item(s.name, K.Struct, "struct " + prefix + s.name, md);
        const req = s.fields.filter((f) => !f.def);
        it.insertText = new vscode.SnippetString(s.name + "(" + req.map((f, i) => f.name + ": ${" + (i + 1) + ":" + f.name + "}").join(", ") + ")$0");
        items.push(it);
    }
    for (const v of syms.vars.values()) {
        if (!includeVars && v.kind !== "const" && prefix === "") continue;
        items.push(item(v.name, v.kind === "const" ? K.Constant : K.Variable, v.kind + " " + prefix + v.name, markdown(v.kind + " " + v.name + (v.init ? " = " + v.init : ""), [], v.doc)));
    }
    return items;
}

const completionProvider = {
    provideCompletionItems(document, position) {
        const before = document.lineAt(position.line).text.slice(0, position.character);
        if (/^\s*\/\//.test(before)) return [];
        if ((before.match(/(?<!\\)"/g) || []).length % 2 === 1) {
            // inside a string: only complete inside a {...} interpolation
            if (before.lastIndexOf("{") <= before.lastIndexOf("}")) return [];
        }
        const syms = symbolsOf(document);
        const member = before.match(/([A-Za-z_]\w*)\s*\.\s*\w*$/);
        if (member) return memberItems(member[1], syms, document, position);

        const items = [];
        for (const e of API.globals) items.push(apiItem(e, "", K.Function));
        for (const mod of MODULES) {
            const it = item(mod, K.Module, "module " + mod, new vscode.MarkdownString(
                API.modules[mod].map((e) => "`" + mod + "." + e.name + (e.sigs[0] || "") + "`").join("  \n")));
            it.command = { command: "editor.action.triggerSuggest", title: "" };
            it.insertText = mod + ".";
            items.push(it);
        }
        for (const k of API.keywords) items.push(item(k, K.Keyword, "keyword"));
        items.push(...localItems(syms, "", true));
        for (const alias of syms.imports.keys()) items.push(item(alias, K.Module, "import " + alias));
        return items;
    },
};

/** The call around the cursor: { name, receiver, argIndex }. */
function callAt(document, position) {
    const text = document.getText(new vscode.Range(new vscode.Position(Math.max(0, position.line - 20), 0), position));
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

/** Signatures + docs for `receiver.name` or `name`. */
function lookup(receiver, name, document, position) {
    const syms = symbolsOf(document);
    const out = [];
    const fromApi = (e, prefix) => out.push({ title: prefix + e.name, sigs: e.sigs, doc: docOf(e) });
    const fromFn = (f, prefix) => out.push({ title: prefix + f.name, sigs: [f.sig], doc: f.doc });
    if (!receiver) {
        if (syms.fns.has(name)) fromFn(syms.fns.get(name), "");
        else if (syms.structs.has(name)) {
            const s = syms.structs.get(name);
            out.push({ title: name, sigs: ["(" + s.fields.map((f) => f.name + (f.def ? "?" : "")).join(", ") + ")"], doc: s.doc });
        } else {
            const g = API.globals.find((e) => e.name === name);
            if (g) fromApi(g, "");
        }
        return out;
    }
    if (MODULES.has(receiver) && !syms.vars.has(receiver)) {
        const e = API.modules[receiver].find((e) => e.name === name);
        if (e) fromApi(e, receiver + ".");
        return out;
    }
    if (syms.imports.has(receiver)) {
        const other = syms.imports.get(receiver) && fileSymbols(syms.imports.get(receiver));
        if (other && other.fns.has(name)) fromFn(other.fns.get(name), receiver + ".");
        return out;
    }
    const type = syms.structs.has(receiver) ? receiver : typeOf(receiver, syms, document, position);
    if (type && syms.structs.has(type)) {
        const f = syms.structs.get(type).methods.find((f) => f.name === name);
        if (f) fromFn(f, type + ".");
        return out;
    }
    for (const [ty, list] of Object.entries(API.types)) {
        if (type && ty !== type) continue;
        const e = list.find((e) => e.name === name);
        if (e) fromApi(e, ty + ".");
    }
    return out;
}

const signatureProvider = {
    provideSignatureHelp(document, position) {
        const call = callAt(document, position);
        if (!call) return null;
        const found = lookup(call.receiver, call.name, document, position);
        if (!found.length) return null;
        const help = new vscode.SignatureHelp();
        for (const f of found) {
            for (const sig of f.sigs) {
                const s = new vscode.SignatureInformation(f.title + sig, new vscode.MarkdownString(f.doc || ""));
                s.parameters = params(sig).map((p) => new vscode.ParameterInformation(p));
                help.signatures.push(s);
            }
        }
        // pick the first signature that has enough parameters
        const idx = help.signatures.findIndex((s) => s.parameters.length > call.argIndex || s.parameters.some((p) => p.label.startsWith("...")));
        help.activeSignature = Math.max(0, idx);
        const sig = help.signatures[help.activeSignature];
        const rest = sig.parameters.findIndex((p) => p.label.startsWith("..."));
        help.activeParameter = rest >= 0 && call.argIndex >= rest ? rest : call.argIndex;
        return help;
    },
};

const hoverProvider = {
    provideHover(document, position) {
        const range = document.getWordRangeAtPosition(position, /[A-Za-z_]\w*/);
        if (!range) return null;
        const name = document.getText(range);
        const before = document.lineAt(position.line).text.slice(0, range.start.character);
        const m = before.match(/([A-Za-z_]\w*)\s*\.\s*$/);
        const syms = symbolsOf(document);
        const found = lookup(m ? m[1] : null, name, document, position);
        if (found.length) {
            const md = new vscode.MarkdownString();
            for (const f of found) {
                md.appendCodeblock(f.sigs.length ? f.sigs.map((s) => f.title + s).join("\n") : f.title, "korr");
                if (f.doc) md.appendMarkdown(f.doc + "\n\n");
            }
            return new vscode.Hover(md);
        }
        if (!m && MODULES.has(name)) return new vscode.Hover(new vscode.MarkdownString("Built-in module `" + name + "`"));
        if (!m && syms.vars.has(name)) {
            const v = syms.vars.get(name);
            return new vscode.Hover(markdown(v.kind + " " + v.name + (v.init ? " = " + v.init : ""), [], v.doc));
        }
        return null;
    },
};

function activate(context) {
    const sel = { language: "korr" };
    context.subscriptions.push(
        vscode.languages.registerCompletionItemProvider(sel, completionProvider, "."),
        vscode.languages.registerSignatureHelpProvider(sel, signatureProvider, "(", ","),
        vscode.languages.registerHoverProvider(sel, hoverProvider),
        vscode.workspace.onDidCloseTextDocument((d) => cache.delete(d.uri.toString())),
    );
}

function deactivate() {}

module.exports = { activate, deactivate, _test: { scan, params, callAt, API } };
