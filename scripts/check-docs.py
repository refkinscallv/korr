#!/usr/bin/env python3
"""Checks the Markdown documentation.

    python3 scripts/check-docs.py [path/to/korr]

* every relative link points to an existing file, and every #anchor to an
  existing heading in that file;
* every ```korr code block passes `korr check` (syntax and names), unless its
  first line is `// no-check`.

Uses target/release/korr unless a binary is given. Exits with status 1 when
something is wrong.
"""
import os
import re
import subprocess
import sys
import tempfile
import unicodedata

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
KORR = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "target", "release", "korr")
SKIP_DIRS = {"target", ".git", "node_modules", "korr_modules"}


def markdown_files():
    for folder, dirs, files in os.walk(ROOT):
        dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
        for f in files:
            if f.endswith(".md"):
                yield os.path.join(folder, f)


def without_code(text):
    return re.sub(r"```.*?```", "", text, flags=re.S)


def slug(heading):
    """GitHub's anchor for a heading."""
    h = heading.strip().lower().replace("`", "")
    h = "".join(c for c in h if c.isalnum() or c in " -_" or unicodedata.category(c).startswith("L"))
    return h.replace(" ", "-")


def main():
    files = list(markdown_files())
    anchors = {
        f: {slug(m.group(1)) for m in re.finditer(r"^#+ (.+)$", without_code(open(f, encoding="utf-8").read()), re.M)}
        for f in files
    }
    problems = 0
    for f in files:
        rel = os.path.relpath(f, ROOT)
        for m in re.finditer(r"\]\(([^)\s]+)\)", without_code(open(f, encoding="utf-8").read())):
            link = m.group(1)
            if re.match(r"[a-z]+:", link):
                continue
            path, _, fragment = link.partition("#")
            target = os.path.normpath(os.path.join(os.path.dirname(f), path)) if path else f
            if not os.path.exists(target):
                print(f"{rel}: broken link {link}")
                problems += 1
            elif fragment and target.endswith(".md") and fragment not in anchors.get(target, set()):
                print(f"{rel}: missing heading for {link}")
                problems += 1

    blocks = 0
    with tempfile.TemporaryDirectory() as tmp:
        snippet = os.path.join(tmp, "snippet.krr")
        for f in files:
            if os.sep + "editors" + os.sep in f:
                continue
            rel = os.path.relpath(f, ROOT)
            for i, m in enumerate(re.finditer(r"```korr\n(.*?)```", open(f, encoding="utf-8").read(), re.S)):
                code = m.group(1)
                if code.lstrip().startswith("// no-check"):
                    continue
                blocks += 1
                with open(snippet, "w", encoding="utf-8") as out:
                    out.write(code)
                r = subprocess.run([KORR, "check", snippet], capture_output=True, text=True)
                if r.returncode != 0:
                    first = (r.stderr or r.stdout).strip().splitlines()[0]
                    print(f"{rel}: korr block {i + 1} fails: {first}")
                    problems += 1

    print(f"checked {len(files)} files and {blocks} korr code blocks: {problems} problem(s)")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
