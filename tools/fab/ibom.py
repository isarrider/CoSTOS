#!/usr/bin/env python3
"""Interactive BOM of a CoSTOS HAT for the bench test (HAT-development 4.2).

**Why.** The top silkscreen of rev B is dense: about 70 of its 186 part
references sit nearer to a neighbour than to their own part (check of
21 Dec 2026). At the bench, "measure across R312" must not depend on
guessing which text belongs to which resistor. An interactive BOM is one
HTML page (no server, works offline and on a phone): click a reference or
a BOM line and the board drawing highlights that part's pads, top or
bottom; click a part on the drawing and its line lights up. Nets are
included, so a click on a pad shows everything on the same net.

**What it adds to the board file.** Gemini's KiCad 6 file has no part
numbers on its footprints; they live in the bundle's JLCPCB BOM. This
script writes a temporary copy of the board with, per footprint:

- ``LCSC``, ``MPN``, ``Tolerance`` from the JLCPCB BOM (by designator);
- ``DNP`` for the parts the order does not fit: the never-fitted
  footprints (fiducials, holes, test points, jumper, net tie, the D29 TVS
  spots: ``fab.NOT_FITTED``) and the parts this order leaves off
  (``fab.ORDER_LEAVE_OFF``, REL1's driver on the 1-Wire board).

Then it runs InteractiveHtmlBom (``pip install InteractiveHtmlBom``; it
needs KiCad's ``pcbnew`` Python module, e.g. ``apt install kicad``) with
the DNP parts shown greyed out, not hidden, because the bench test also
needs to find test points and the unfitted REL1 spots.

Usage, in a checkout of an upload branch::

    python3 tools/fab/ibom.py                      # every bundle
    python3 tools/fab/ibom.py CoSTOS_HAT_RevB      # one board
    python3 tools/fab/ibom.py --out fab-out        # into fab-out/<board>/

Output: ``<bundle>/ibom/<board>_ibom.html``, or with ``--out DIR``
``DIR/<board>/<board>_ibom.html`` (the HAT check's artifact layout, next to
the order files). ``--allow-none``: no bundle is no error (main, before the
ordered board is merged). The board file itself is never changed.
"""

from __future__ import annotations

import csv
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

# The rules what is fitted live in fab.py, so the interactive BOM and the
# order files can never disagree.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import fab  # noqa: E402  (after the path tweak on purpose)


def bom_fields(bom_csv: Path) -> dict[str, dict[str, str]]:
    """Designator -> the JLCPCB BOM's fields for it.

    The BOM groups designators ("U1,U3,U4") per line; each one gets the
    line's LCSC number, manufacturer part and tolerance.
    """
    out: dict[str, dict[str, str]] = {}
    with bom_csv.open(newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            fields = {
                "LCSC": row.get("LCSC Part #", "").strip(),
                "MPN": row.get("Manufacturer Part", "").strip(),
                "Tolerance": row.get("Tolerance", "").strip(),
            }
            for ref in row.get("Designator", "").split(","):
                ref = ref.strip()
                if ref:
                    out[ref] = fields
    return out


def quote(s: str) -> str:
    """A KiCad s-expression string: backslash and quote escaped."""
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def annotate(pcb_text: str, board: str, fields: dict[str, dict[str, str]]) -> tuple[str, list[str]]:
    """The board text with LCSC/MPN/Tolerance/DNP properties per footprint.

    Each footprint block starts with ``\\n  (footprint "lib:name"`` at two
    spaces of indent (Gemini's files, KiCad 6 format); its reference is the
    ``fp_text reference`` inside. The properties are inserted right after
    the footprint's header line, where KiCad 6 itself writes them. Returns
    the new text and the DNP references (for the summary).
    """
    leave_off = fab.ORDER_LEAVE_OFF.get(board)
    dnp: list[str] = []
    parts: list[str] = []
    pos = 0
    for m in re.finditer(r"\n  \(footprint [^\n]*\n", pcb_text):
        start, header_end = m.start(), m.end()
        nxt = pcb_text.find("\n  (footprint ", header_end)
        block = pcb_text[header_end : nxt if nxt >= 0 else len(pcb_text)]
        ref_m = re.search(r'\(fp_text reference "([^"]+)"', block)
        if not ref_m:
            continue
        ref = ref_m.group(1)
        props: list[tuple[str, str]] = []
        for key, val in fields.get(ref, {}).items():
            if val:
                props.append((key, val))
        if fab.NOT_FITTED.match(ref) or (leave_off and leave_off.match(ref)):
            props.append(("DNP", "DNP"))
            dnp.append(ref)
        parts.append(pcb_text[pos:header_end])
        parts.extend(f"    (property {quote(k)} {quote(v)})\n" for k, v in props)
        pos = header_end
    parts.append(pcb_text[pos:])
    return "".join(parts), dnp


def build(board: str, pcb: Path, bom: Path, dest: Path) -> Path:
    """Writes ``<dest>/<board>_ibom.html``; returns its path."""
    text, dnp = annotate(pcb.read_text(encoding="utf-8"), board, bom_fields(bom))
    dest.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        # The copy keeps the board's file name, so the page's title is the
        # board's name.
        copy = Path(tmp) / pcb.name
        copy.write_text(text, encoding="utf-8")
        # Fill the ground areas: since 23 Dec 2026 Gemini delivers them
        # empty, and the page would show every GND pad as not connected.
        import pcbnew  # KiCad's own module; here so --help works without it

        filled = pcbnew.LoadBoard(str(copy))
        pcbnew.ZONE_FILLER(filled).Fill(filled.Zones())
        pcbnew.SaveBoard(str(copy), filled)
        env = dict(os.environ, INTERACTIVE_HTML_BOM_NO_DISPLAY="1")
        subprocess.run(
            [
                "generate_interactive_bom",
                "--no-browser",
                "--dest-dir", str(dest.resolve()),
                "--name-format", "%f_ibom",
                "--include-nets",          # click a pad: its whole net lights up
                "--include-tracks",        # copper drawn, to follow a net
                "--extra-fields", "LCSC,MPN,Tolerance",
                "--show-fields", "Value,Footprint,LCSC,MPN,Tolerance",
                "--group-fields", "Value,Footprint,LCSC",
                "--dnp-field", "DNP",      # unfitted: greyed out, still findable
                "--checkboxes", "Checked",  # tick parts off while testing
                "--highlight-pin1", "all",  # orientation of ICs, diodes, LEDs
                "--layer-view", "FB",
                "--bom-view", "left-right",
                "--show-fabrication",
                str(copy),
            ],
            check=True,
            env=env,
            stdout=subprocess.DEVNULL,
        )
    out = dest / f"{pcb.stem}_ibom.html"
    # The generator titles every page "Interactive BOM for KiCAD"; with
    # several open (or saved), the board's name is what tells them apart.
    html = out.read_text(encoding="utf-8")
    html = html.replace(
        "<title>Interactive BOM for KiCAD</title>",
        f"<title>{board} interactive BOM</title>",
        1,
    )
    out.write_text(html, encoding="utf-8")
    print(f"{board}: {out} ({out.stat().st_size // 1024} kB), DNP: {', '.join(sorted(dnp))}")
    return out


def main() -> int:
    args = sys.argv[1:]
    out: Path | None = None
    allow_none = "--allow-none" in args
    if allow_none:
        args.remove("--allow-none")
    if "--out" in args:
        i = args.index("--out")
        out = Path(args[i + 1])
        del args[i : i + 2]
    wanted = set(args)
    found = 0
    # The same search as the HAT check: Gemini's upload folders as well as
    # hardware/hat/ on main. The board's name is that of its KiCad file.
    for bundle in fab.find_bundles(Path(".")):
        board = next((bundle / "kicad").glob("*.kicad_pcb")).stem
        if wanted and board not in wanted:
            continue
        pcb = bundle / "kicad" / f"{board}.kicad_pcb"
        boms = sorted((bundle / "jlcpcb").glob("*_JLCPCB_BOM.csv"))
        if not pcb.exists() or not boms:
            print(f"{board}: no board file or JLCPCB BOM, skipped")
            continue
        dest = (out / board) if out else (bundle / "ibom")
        build(board, pcb, boms[0], dest)
        found += 1
    if not found:
        print("no bundle found: run this in a checkout of an upload branch")
        return 0 if allow_none else 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
