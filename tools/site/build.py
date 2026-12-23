#!/usr/bin/env python3
"""Builds the project site (site/README.md) into a folder.

    python3 tools/site/build.py [--out site-out] [--skip-install]

| In the site | From |
|---|---|
| `/` | site/index.html, site/img |
| `/workbench/` | hardware/workbench, built with Vite; a note is put above it |
| `/ibom/` | docs/ibom: the parts finder of the 1-Wire board |
| `/schematics/` | docs/hardware/*-schematic.pdf |

It fails when the Workbench doesn't generate exactly the boards in
hardware/hat (same_board.ts), when a link inside the site leads nowhere, or
when a page would load something from another site. Needs Node.js 22 or
later and Python's standard library.
"""

import argparse
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WORKBENCH = ROOT / "hardware/workbench"

# Above the Workbench: the way back, and what its download buttons are not.
# Put in here and not in Gemini's sources, so a new upload keeps it.
NOTE = """<div style="background:#fff4e0;color:#7a3e00;font:15px/1.5 system-ui,sans-serif;padding:9px 20px">
<a href="../" style="color:inherit;font-weight:600;text-decoration:underline">CoSTOS</a> &nbsp;·&nbsp;
This board has not been built or tested yet. To order it, use the
<a href="https://github.com/isarrider/CoSTOS/tree/main/hardware/hat/onewire/order" style="color:inherit;text-decoration:underline">checked order files</a>,
not the downloads on this page.</div>
"""


def run(*cmd, cwd=WORKBENCH):
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, cwd=cwd, check=True)


def check(out: Path) -> list[str]:
    """Links that lead nowhere, and anything loaded from another site."""
    bad = []
    for page in out.rglob("*.html"):
        text = page.read_text(encoding="utf-8")
        # The parts finder is one generated file with everything inside; its
        # code holds link-like text.
        if page.parent.name == "ibom":
            continue
        for tag, url in re.findall(r"<(\w+)[^>]*?\s(?:href|src|srcset)=\"([^\"]+)\"", text):
            if url.startswith(("#", "data:", "mailto:")):
                continue
            if re.match(r"https?://", url):
                if tag != "a":
                    bad.append(f"{page.relative_to(out)} loads {url}")
                continue
            target = (page.parent / url.split("#")[0]).resolve()
            if target.is_dir():
                target /= "index.html"
            if not target.exists():
                bad.append(f"{page.relative_to(out)} links to {url}, which is missing")
    for css in out.rglob("*.css"):
        if re.search(r"url\(['\"]?https?:|@import\s+['\"]https?:", css.read_text(encoding="utf-8")):
            bad.append(f"{css.relative_to(out)} loads something from another site")
    return bad


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--out", type=Path, default=ROOT / "site-out")
    ap.add_argument("--skip-install", action="store_true", help="node_modules is up to date")
    a = ap.parse_args()
    out = a.out.resolve()
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)

    if not a.skip_install:
        run("npm", "ci", "--no-audit", "--no-fund")
    run("npm", "run", "lint")
    run("npx", "tsx", str(ROOT / "tools/site/same_board.ts"))
    # Relative addresses (--base=./): the site lives below /CoSTOS/.
    run("npx", "vite", "build", "--base=./", "--outDir", str(out / "workbench"), "--emptyOutDir")
    page = out / "workbench/index.html"
    html = page.read_text(encoding="utf-8")
    root = '<div id="root">'
    if html.count(root) != 1:
        sys.exit("the Workbench's index.html has no place for the note")
    page.write_text(html.replace(root, NOTE + root), encoding="utf-8")

    shutil.copy(ROOT / "site/index.html", out)
    shutil.copytree(ROOT / "site/img", out / "img")
    (out / "ibom").mkdir()
    shutil.copy(ROOT / "docs/ibom/CoSTOS_HAT_RevB_ibom.html", out / "ibom/index.html")
    (out / "schematics").mkdir()
    for pdf in (ROOT / "docs/hardware").glob("*-schematic.pdf"):
        shutil.copy(pdf, out / "schematics" / pdf.name.replace("-schematic", ""))

    bad = check(out)
    for b in bad:
        print("FAIL", b)
    size = sum(f.stat().st_size for f in out.rglob("*") if f.is_file())
    print(f"{out}: {size / 1e6:.1f} MB")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
