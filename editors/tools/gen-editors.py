#!/usr/bin/env python3
"""Builds editor support files from the docs and the VS Code grammar.

    python3 editors/tools/gen-editors.py

Reads docs/en/05-standard-library.md and
editors/vscode/syntaxes/korr.tmLanguage.json, and writes:

  editors/vscode/api.json                   completion/hover data (VS Code)
  editors/sublime/Korr.sublime-completions  completions (Sublime Text)
  editors/sublime/Korr.tmLanguage           syntax highlighting (Sublime Text)

Run it again after changing the standard-library docs or the grammar.
"""
import json
import os
import plistlib
import re

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
EN = os.path.join(ROOT, "docs/en/05-standard-library.md")

MODULES = ["math", "json", "fs", "os", "time", "encoding", "crypto", "html", "http", "db", "log", "re", "path", "csv"]
# Variable names used in the docs for values of a type.
RECEIVERS = {"s": "str", "a": "array", "m": "map", "n": "number", "r": "range", "app": "app", "conn": "connection"}
CONSTANTS = {"math.pi", "math.e", "math.inf", "os.platform", "path.sep", "db.drivers"}
# Parameters the docs leave implicit ("math.sqrt, math.pow, ...").
PARAMS = {
    "math.sqrt": "(x)", "math.pow": "(x, y)", "math.exp": "(x)", "math.log10": "(x)", "math.log2": "(x)",
    "math.sin": "(x)", "math.cos": "(x)", "math.tan": "(x)", "math.min": "(...values)", "math.max": "(...values)",
    "http.put": "(url, options?)", "http.patch": "(url, options?)", "http.delete": "(url, options?)",
    "conn.one": "(sql, params?)", "conn.value": "(sql, params?)", "log.format": '("text" | "json")',
    "log.info": "(msg, fields?)", "log.warn": "(msg, fields?)", "log.error": "(msg, fields?)",
}
# Sections written as prose instead of tables.
EXTRA = [
    ("encoding", "base64_encode", "(s)", "Base64-encodes a string."),
    ("encoding", "base64_decode", "(s)", "Decodes Base64 text."),
    ("encoding", "url_encode", "(s)", "Percent-encodes text for URLs."),
    ("encoding", "url_decode", "(s)", "Decodes URL-encoded text (`+` becomes a space)."),
    ("encoding", "hex_encode", "(s)", "Hex form of the string's bytes."),
    ("type:range", "len", "()", "Number of integers in the range."),
    ("type:range", "contains", "(n)", "`true` if `n` is in the range."),
    ("type:range", "to_array", "()", "The range as an array of ints."),
]
KEYWORDS = ("let const fn return if else while for in break continue match struct impl try "
            "catch finally throw import as true false null and or not self").split()
SPECIAL = [
    ("__dir__", "Directory of the current source file."),
    ("__file__", "Path of the current source file."),
]


def rows(path):
    """[(section, first_cell, description)] for every table row."""
    out, section = [], None
    for line in open(path, encoding="utf-8"):
        if line.startswith("## "):
            section = line[3:].strip()
        elif line.startswith("| `") and section:
            cells = [c.strip() for c in re.split(r"(?<!\\)\|", line.strip())[1:-1]]
            out.append((section, cells[0], cells[1].replace("\\|", "|") if len(cells) > 1 else ""))
    return out


def spans(cell):
    return [t.replace("\\|", "|") for t in re.findall(r"`([^`]+)`", cell)]


def main():
    api = {"keywords": KEYWORDS, "globals": [], "modules": {m: [] for m in MODULES}, "types": {}}
    seen = set()

    def add(owner, name, sig, doc):
        key = (owner, name)
        kind = "constant" if sig is None else "function"
        entry = {"name": name, "kind": kind, "sigs": [] if sig is None else [sig], "doc": doc}
        if key in seen:
            target = find(owner, name)
            if sig and sig not in target["sigs"]:
                target["sigs"].append(sig)
            return
        seen.add(key)
        if owner == "global":
            api["globals"].append(entry)
        elif owner.startswith("type:"):
            api["types"].setdefault(owner[5:], []).append(entry)
        else:
            api["modules"][owner].append(entry)

    def find(owner, name):
        if owner == "global":
            pool = api["globals"]
        elif owner.startswith("type:"):
            pool = api["types"][owner[5:]]
        else:
            pool = api["modules"][owner]
        return next(e for e in pool if e["name"] == name)

    for sec, cell, doc in rows(EN):
        last_params = None
        for t in spans(cell):
            m = re.match(r"^([A-Za-z_]\w*)\.([\w/]+)(\(.*\))?$", t)
            if m:
                q, names, params = m.group(1), m.group(2).split("/"), m.group(3)
                if q in MODULES and not (q == "http" and sec == "http" and names[0] == "app"):
                    owner = q
                elif q in RECEIVERS:
                    owner = "type:" + RECEIVERS[q]
                else:
                    continue
                for name in names:
                    full = f"{q}.{name}"
                    if full in CONSTANTS:
                        add(owner, name, None, doc)
                        continue
                    p = PARAMS.get(full) or params or last_params or "()"
                    add(owner, name, p, doc)
                if params:
                    last_params = params
                continue
            m = re.match(r"^([A-Za-z_]\w*)(\(.*\))$", t)
            if m and sec in ("Global functions",):
                add("global", m.group(1), m.group(2), doc)

    for owner, name, sig, doc in EXTRA:
        add(owner, name, sig, doc)
    for name, doc in SPECIAL:
        api["globals"].append({"name": name, "kind": "constant", "sigs": [], "doc": doc})

    out = os.path.join(ROOT, "editors/vscode/api.json")
    with open(out, "w", encoding="utf-8") as f:
        json.dump(api, f, ensure_ascii=False, indent=1)
        f.write("\n")

    # Sublime Text completions (snippets with the required parameters).
    def snippet(name, sig):
        params = [p.strip() for p in re.split(r",(?![^(]*\))", sig[1:-1]) if p.strip()]
        req = [p for p in params if not p.endswith("?") and "=" not in p and not p.startswith("...")]
        return name + "(" + ", ".join(f"${{{i + 1}:{p}}}" for i, p in enumerate(req)) + ")$0"

    comps = []
    for e in api["globals"]:
        comps.append({"trigger": e["name"], "annotation": "global", "kind": "function" if e["sigs"] else "variable",
                      "details": e["doc"].replace("`", ""), "contents": snippet(e["name"], e["sigs"][0]) if e["sigs"] else e["name"]})
    for mod, items in api["modules"].items():
        comps.append({"trigger": mod, "annotation": "module", "kind": "namespace", "details": f"Built-in {mod} module", "contents": mod})
        for e in items:
            comps.append({"trigger": e["name"], "annotation": mod, "kind": "function" if e["sigs"] else "variable",
                          "details": e["doc"].replace("`", ""), "contents": snippet(e["name"], e["sigs"][0]) if e["sigs"] else e["name"]})
    for ty, items in api["types"].items():
        for e in items:
            comps.append({"trigger": e["name"], "annotation": ty + " method", "kind": "function",
                          "details": e["doc"].replace("`", ""), "contents": snippet(e["name"], e["sigs"][0])})
    for k in KEYWORDS:
        comps.append({"trigger": k, "annotation": "keyword", "kind": "keyword", "contents": k})
    os.makedirs(os.path.join(ROOT, "editors/sublime"), exist_ok=True)
    with open(os.path.join(ROOT, "editors/sublime/Korr.sublime-completions"), "w", encoding="utf-8") as f:
        json.dump({"scope": "source.korr", "completions": comps}, f, ensure_ascii=False, indent=1)
        f.write("\n")

    # Sublime Text reads TextMate grammars in plist form.
    grammar = json.load(open(os.path.join(ROOT, "editors/vscode/syntaxes/korr.tmLanguage.json"), encoding="utf-8"))
    grammar.pop("$schema", None)
    grammar.setdefault("fileTypes", ["krr"])
    with open(os.path.join(ROOT, "editors/sublime/Korr.tmLanguage"), "wb") as f:
        plistlib.dump(grammar, f)

    total = len(api["globals"]) + sum(map(len, api["modules"].values())) + sum(map(len, api["types"].values()))
    print(f"wrote {total} API entries")


if __name__ == "__main__":
    main()
