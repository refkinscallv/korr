#!/usr/bin/env python3
"""Builds editor support files from the docs and the VS Code grammar.

    python3 editors/tools/gen-editors.py

Reads docs/en/05-standard-library.md and
editors/vscode/syntaxes/korr.tmLanguage.json, and writes:

  editors/vscode/api.json                   completion/hover data (VS Code)
  editors/sublime/Korr.sublime-completions  completions (Sublime Text)
  editors/sublime/Korr.tmLanguage           syntax highlighting (Sublime Text)
  editors/vscode/stubs/stdlib.krr           declarations for go to definition

Run it again after changing the standard-library docs or the grammar.
"""
import json
import os
import plistlib
import re

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
EN = os.path.join(ROOT, "docs/en/05-standard-library.md")

MODULES = ["math", "json", "fs", "os", "time", "encoding", "crypto", "html", "http", "db", "log", "re", "path", "csv", "cli", "term"]
# Variable names used in the docs for values of a type.
RECEIVERS = {"s": "str", "a": "array", "m": "map", "n": "number", "r": "range", "app": "app", "conn": "connection", "f": "file", "ws": "websocket"}
# Sections written as prose instead of tables.
EXTRA = [
    ("encoding", "base64_encode", "(s: str) -> str", "Base64-encodes a string."),
    ("encoding", "base64_decode", "(s: str) -> str", "Decodes Base64 text."),
    ("encoding", "url_encode", "(s: str) -> str", "Percent-encodes text for URLs."),
    ("encoding", "url_decode", "(s: str) -> str", "Decodes URL-encoded text (`+` becomes a space)."),
    ("encoding", "hex_encode", "(s: str) -> str", "Hex form of the string's bytes."),
    ("type:range", "len", "() -> int", "Number of integers in the range."),
    ("type:range", "contains", "(n: int) -> bool", "`true` if `n` is in the range."),
    ("type:range", "to_array", "() -> array", "The range as an array of ints."),
]
KEYWORDS = ("let const fn return if else while for in break continue match struct impl enum try "
            "catch finally throw import as true false null and or not self").split()
SPECIAL = [
    ("__dir__", "str", "Directory of the current source file."),
    ("__file__", "str", "Path of the current source file."),
]


def split_params(inner):
    """Top-level comma split of a parameter list."""
    out, depth, cur = [], 0, ""
    for ch in inner:
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
        if ch == "," and depth == 0:
            out.append(cur.strip())
            cur = ""
        else:
            cur += ch
    if cur.strip():
        out.append(cur.strip())
    return out


def parse_param(text):
    m = re.match(r"^(\.\.\.)?([A-Za-z_]\w*)(\?)?(?:\s*:\s*([^=]+?))?(?:\s*=\s*(.+))?$", text.strip())
    if not m:
        return {"name": text.strip(), "type": "any", "optional": False}
    p = {"name": m.group(2), "type": (m.group(4) or "any").strip(), "optional": bool(m.group(3) or m.group(5))}
    if m.group(1):
        p["variadic"] = True
    if m.group(5):
        p["default"] = m.group(5).strip()
    return p


def overload(sig):
    """'(a: int, b?: str) -> bool' as { sig, params, returns }."""
    m = re.match(r"^\((.*)\)\s*(?:->\s*(.+))?$", sig.strip())
    params = [parse_param(x) for x in split_params(m.group(1))] if m else []
    return {"sig": sig.strip(), "params": params, "returns": (m.group(2) or "any").strip() if m else "any"}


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

    def add(owner, name, sig, doc, const_type=None):
        key = (owner, name)
        kind = "constant" if sig is None else "function"
        entry = {"name": name, "kind": kind, "sigs": [] if sig is None else [sig], "doc": doc}
        if sig is None:
            entry["type"] = const_type or "any"
        else:
            entry["overloads"] = [overload(sig)]
        if key in seen:
            target = find(owner, name)
            if sig and sig not in target["sigs"]:
                target["sigs"].append(sig)
                target["overloads"].append(overload(sig))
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
        for t in spans(cell):
            # receiver.name(params) -> type   |   receiver.name: type   |   name(params) -> type
            m = re.match(r"^([A-Za-z_]\w*)\.([\w/]+)(?:(\(.*\)(?:\s*->\s*.+)?)|:\s*(.+))$", t)
            if m:
                q, names, sig, const_type = m.group(1), m.group(2).split("/"), m.group(3), m.group(4)
                if q in MODULES and not (q == "http" and sec == "http" and names[0] == "app"):
                    owner = q
                elif q in RECEIVERS:
                    owner = "type:" + RECEIVERS[q]
                else:
                    continue
                for name in names:
                    add(owner, name, sig, doc, const_type)
                continue
            m = re.match(r"^([A-Za-z_]\w*)(\(.*\)(?:\s*->\s*.+)?)$", t)
            if m and sec in ("Global functions",):
                add("global", m.group(1), m.group(2), doc)

    for owner, name, sig, doc in EXTRA:
        add(owner, name, sig, doc)
    for name, typ, doc in SPECIAL:
        api["globals"].append({"name": name, "kind": "constant", "sigs": [], "type": typ, "doc": doc})

    # Declaration file for "go to definition" on built-ins; each entry records its line.
    stub = [
        "// Korr standard library",
        "//",
        "// Declarations of every built-in function, module, method and field, used by",
        "// editors for go to definition and hover. Generated from",
        "// docs/en/05-standard-library.md by editors/tools/gen-editors.py.",
        "// Korr does not load this file; it only documents the built-ins.",
    ]

    def declare(title, entry):
        stub.append("")
        for line in entry["doc"].replace("`", "").split("\n"):
            stub.append("// " + line)
        entry["stub_line"] = len(stub)  # 0-based line of the declaration below
        if entry["sigs"]:
            for sig in entry["sigs"]:
                stub.append(f"fn {title}{sig}")
        else:
            stub.append(f"const {title}: {entry.get('type', 'any')}")

    stub += ["", "// ---------- global functions ----------"]
    for e in api["globals"]:
        declare(e["name"], e)
    for mod, items in api["modules"].items():
        stub += ["", f"// ---------- module {mod} ----------"]
        for e in items:
            declare(f"{mod}.{e['name']}", e)
    for ty, items in api["types"].items():
        stub += ["", f"// ---------- {ty} ----------"]
        for e in items:
            declare(f"{ty}.{e['name']}", e)
    os.makedirs(os.path.join(ROOT, "editors/vscode/stubs"), exist_ok=True)
    with open(os.path.join(ROOT, "editors/vscode/stubs/stdlib.krr"), "w", encoding="utf-8") as f:
        f.write("\n".join(stub) + "\n")

    out = os.path.join(ROOT, "editors/vscode/api.json")
    with open(out, "w", encoding="utf-8") as f:
        json.dump(api, f, ensure_ascii=False, indent=1)
        f.write("\n")

    # Sublime Text completions (snippets with the required parameters).
    def snippet(name, sig):
        req = [p["name"] for p in overload(sig)["params"] if not p["optional"] and not p.get("variadic")]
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
            if not e["sigs"]:
                comps.append({"trigger": e["name"], "annotation": f"{ty} field: {e['type']}", "kind": "variable",
                              "details": e["doc"].replace("`", ""), "contents": e["name"]})
                continue
            comps.append({"trigger": e["name"], "annotation": ty + " method", "kind": "function",
                          "details": (e["name"] + e["sigs"][0] + "  " + e["doc"]).replace("`", ""), "contents": snippet(e["name"], e["sigs"][0])})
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
