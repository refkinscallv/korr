"""Copies the Markdown documentation into the site folder for GitHub Pages.

The site keeps the repository's layout (README.md as the home page, docs/,
ROADMAP.md, ...), so every relative link between Markdown files works.
Links to anything that is not part of the site (source files, folders) are
rewritten to point at the file on GitHub.
"""
import os
import re
import shutil
import sys

ROOT, OUT = sys.argv[1], sys.argv[2]
REPO = "https://github.com/refkinscallv/korr/blob/main/"
PAGES = ["README.md", "ROADMAP.md", "CHANGELOG.md", "CONTRIBUTING.md", "SECURITY.md", "CODE_OF_CONDUCT.md",
         "bench/README.md", "bench/RESULTS.md", "editors/vscode/README.md"]
FOLDERS = ["docs", "brand"]

def copy(rel):
    src, dst = os.path.join(ROOT, rel), os.path.join(OUT, rel)
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copy2(src, dst)

for rel in PAGES:
    copy(rel)
for folder in FOLDERS:
    for base, _, files in os.walk(os.path.join(ROOT, folder)):
        for f in files:
            copy(os.path.relpath(os.path.join(base, f), ROOT))
shutil.copytree(os.path.join(ROOT, ".github", "pages"), OUT, dirs_exist_ok=True,
                ignore=shutil.ignore_patterns("prepare.py"))

LINK = re.compile(r"(\]\()([^)\s]+)(\))")

def fix(md_path):
    rel_dir = os.path.dirname(os.path.relpath(md_path, OUT))
    def repl(m):
        target = m.group(2)
        if re.match(r"^[a-z]+:|^#|^/", target):
            return m.group(0)
        path, _, frag = target.partition("#")
        site_file = os.path.normpath(os.path.join(OUT, rel_dir, path))
        if os.path.exists(site_file) and not os.path.isdir(site_file):
            return m.group(0)
        repo_path = os.path.normpath(os.path.join(rel_dir, path)).replace(os.sep, "/")
        url = REPO + repo_path + (f"#{frag}" if frag else "")
        return m.group(1) + url + m.group(3)
    text = open(md_path, encoding="utf-8").read()
    open(md_path, "w", encoding="utf-8").write(LINK.sub(repl, text))

for base, _, files in os.walk(OUT):
    for f in files:
        if f.endswith(".md"):
            fix(os.path.join(base, f))

# A folder's README is also its index page (docs/en/ -> docs/en/index.html), so
# links to the folder and links to its README both work.
for base, _, files in os.walk(OUT):
    if base != OUT and "README.md" in files and "index.md" not in files:
        shutil.copy2(os.path.join(base, "README.md"), os.path.join(base, "index.md"))
print("site prepared in", OUT)
