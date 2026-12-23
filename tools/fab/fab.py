#!/usr/bin/env python3
"""Check a CoSTOS HAT upload and build the JLCPCB order files.

Usage:
    python3 tools/fab/fab.py [--out DIR] [--allow-none] [BUNDLE ...]

A BUNDLE is a folder as Gemini uploads it (``CoSTOS_HAT_RevB_KiCad_Complete_Bundle``,
later ``hardware/hat/onewire``) with ``kicad/<name>.kicad_pcb`` and
``jlcpcb/<name>_JLCPCB_BOM.csv``. Without arguments every such folder below
the current directory is checked. Needs KiCad 7 (``kicad-cli`` and its
Python module ``pcbnew``), as on Ubuntu 24.04: ``apt install kicad``.

What it does per board (HAT-development 4.2, "fab script"):

| Step | What | Fails the run when |
|---|---|---|
| 1 Zone refill | Refills all copper zones like KiCad before DRC, into a copy | — |
| 2 DRC | KiCad's own design rule check on that copy, report kept | any violation except "footprint library not found" (the CI has no footprint libraries; the footprints are inside the board file), any unconnected pad |
| 3 Ground rules | The Pt1000 reference returns (U1 pin 4, every Q1… sensor switch, Q2, Q3, Q24 sources) are on AGND (D27/D30 review, 1 Dec 2026) | one of them is on another net |
| 3b Pinouts | Parts whose pin order differs between makers sit on the right nets (``ANODE_PAD3``: the TL431 types) | a pin is on the wrong net |
| 4 BOM | Every part on the board is in the JLCPCB BOM with an LCSC number, except the known never-fitted ones (fiducials, holes, test points, jumper, net tie, the D29 TVS footprints); every BOM designator exists on the board | something would be left off, or the BOM names a part the board lacks |
| 5 Gerbers + drill | From the refilled copy, zipped for JLCPCB | kicad-cli fails |
| 6 BOM + CPL | The BOM, without the parts this order leaves off (``ORDER_LEAVE_OFF`` below); the placement file with JLCPCB's column names, only the remaining BOM parts, rotations corrected by the table below | — |

Outputs in ``DIR/<board>/``: ``drc.rpt``, ``<board>-gerbers.zip``,
``<board>-bom.csv``, ``<board>-cpl.csv``, ``report.md``. ``DIR/report.md``
sums all boards up; in GitHub Actions it also goes to the job summary.

The script only reads the bundles; it never changes them.
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from dataclasses import dataclass, field
from pathlib import Path

# --- rules --------------------------------------------------------------

#: DRC findings that are not about the board: KiCad 7 complains when the
#: footprint *library* a footprint came from is not installed, which is
#: the case in CI. The footprints themselves are stored in the board file.
IGNORED_DRC = {"lib_footprint_issues", "lib_footprint_mismatch"}

#: Pads that must be on AGND: the quiet ground of the Pt1000 front end
#: (comparator ground and every reference/sensor switch source). Regexes
#: on the reference; the pad number follows.
AGND_PADS = [
    (r"U1", "4"),  # comparator ground
    (r"Q1[A-H]?", "2"),  # sensor select switch(es), source
    (r"Q2", "2"),  # 1.0 kΩ reference switch
    (r"Q3", "2"),  # 2.0 kΩ reference switch
    (r"Q24", "2"),  # 1.5 kΩ reference switch (D30)
]

#: Adjustable shunt references ("TL431") in SOT-23, by LCSC number. DRC and
#: the netlist can't see a wrong pin order: they only compare the drawing
#: with itself. The pin order depends on the maker. The one allowed here is
#: C3113, whose datasheet drawing was read: pin 3 is the anode, so it
#: belongs on ground, and pins 1 and 2 don't.
#: Found on 22 Dec 2026: every upload until then had 1 = GND, 2 = REF,
#: 3 = supply (HAT-development 4.2), which would have put the clamp's
#: substrate across +3V3.
ANODE_PAD3 = {
    "C3113",  # JSCJ CJ431, JLCPCB Basic: 1 REF, 2 cathode, 3 anode (datasheet)
}
#: The same function, but never to be ordered: Hottech's pin order couldn't
#: be read anywhere, and JLCPCB lists it as Extended by now (a fee).
NOT_THIS_TL431 = {"C181103": "C3113"}

#: The socket for the Pi. It must sit on the BOTTOM (the Pi is under the
#: HAT, all other parts are on top), and JLCPCB's Economic assembly fits one
#: side only. So it is never in the order files and is soldered by hand.
#: Before 22 Dec 2026 it was, as a part of the top side: the finished boards
#: would not have fitted on a Pi.
PI_SOCKET = "J1"

#: The order files kept in the repository, beside the board they were made
#: from (hardware/hat/<edition>/order/), written by ``--keep``. This file in
#: there holds the SHA-256 of the board file and of the BOM. When either
#: changes later, the check goes red until the order files are made again:
#: files that silently belong to an older board are the worst kind.
ORDER_DIR = "order"
ORDER_SUMS = "made-from.sha256"

#: Parts that are never fitted, so they are not in the BOM on purpose.
NOT_FITTED = re.compile(
    r"^(FID\d+|H\d+|TP\d+|JP\d+|NT\d+"  # fiducials, holes, test points, jumper, net tie
    r"|D10[1-8][AB])$"  # D29: TVS footprints on the sensor inputs, DNP
)

#: Parts the reference order leaves off although the design fits them,
#: by board name. The bundle stays as Gemini made it (the board keeps the
#: footprints); only the order files drop them. Decided 11 Dec 2026: the
#: reference installation doesn't use REL1 (pump permanently powered,
#: stopped over PWM only, D15), so its whole driver is left off: the
#: watchdog-switched +5V_REL switch Q12, the gate resistor R15, the
#: MOSFET Q10, the 130 mA limiter Q11 with its shunt R501A/R501B, the
#: flyback diode D6, the LED D7 with R17 and the terminal J4. R16 (the
#: GPIO 25 pull-down) stays, so the unused pin is held low.
ORDER_LEAVE_OFF: dict[str, re.Pattern[str]] = {
    "CoSTOS_HAT_RevB": re.compile(r"^(Q10|Q11|Q12|R15|R501[AB]|D6|D7|R17|J4)$"),
}

#: JLCPCB placement corrections in degrees by footprint name (regex), added
#: to KiCad's rotation. Empty until the first order's placement preview at
#: JLCPCB shows a part turned; then the correction goes here, once, with
#: the date. (Their library orientations change over time, so tables
#: copied from elsewhere are not trusted.)
ROTATION_FIX: list[tuple[str, float]] = []

# --- helpers ------------------------------------------------------------


@dataclass
class Board:
    name: str
    bundle: Path
    pcb: Path
    bom: Path
    findings: list[str] = field(default_factory=list)  # failures
    notes: list[str] = field(default_factory=list)  # information
    drc_counts: dict[str, int] = field(default_factory=dict)


def find_bundles(root: Path) -> list[Path]:
    """Folders holding kicad/*.kicad_pcb and jlcpcb/*_JLCPCB_BOM.csv."""
    out = []
    for pcb in sorted(root.glob("**/kicad/*.kicad_pcb")):
        b = pcb.parent.parent
        if any(p.startswith(".") for p in b.parts) or "target" in b.parts:
            continue
        if list((b / "jlcpcb").glob("*_JLCPCB_BOM.csv")):
            out.append(b)
    return out


def board_of(bundle: Path) -> Board:
    pcbs = sorted((bundle / "kicad").glob("*.kicad_pcb"))
    boms = sorted((bundle / "jlcpcb").glob("*_JLCPCB_BOM.csv"))
    if len(pcbs) != 1 or len(boms) != 1:
        raise SystemExit(f"{bundle}: expected one .kicad_pcb and one *_JLCPCB_BOM.csv")
    return Board(pcbs[0].stem, bundle, pcbs[0], boms[0])


def run(cmd: list[str]) -> None:
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"{' '.join(cmd)}\n{r.stdout}{r.stderr}")


# --- steps --------------------------------------------------------------


def refill_and_drc(b: Board, work: Path, out: Path) -> Path:
    """Steps 1 and 2. Returns the refilled copy for the exports."""
    import pcbnew  # KiCad's own module; imported here so --help works without it

    board = pcbnew.LoadBoard(str(b.pcb))
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    copy = work / b.pcb.name
    pcbnew.SaveBoard(str(copy), board)
    rpt = out / "drc.rpt"
    pcbnew.WriteDRCReport(board, str(rpt), pcbnew.EDA_UNITS_MILLIMETRES, True)

    text = rpt.read_text()
    counts: dict[str, int] = {}
    for kind in re.findall(r"^\[([a-z_]+)\]", text, re.M):
        counts[kind] = counts.get(kind, 0) + 1
    b.drc_counts = counts
    for kind, n in sorted(counts.items()):
        if kind in IGNORED_DRC:
            b.notes.append(f"DRC: {n} × {kind} (ignored: no footprint libraries installed)")
        else:
            b.findings.append(f"DRC: {n} × {kind} (see drc.rpt)")
    m = re.search(r"Found (\d+) unconnected pads", text)
    if m and int(m.group(1)) > 0:
        b.findings.append(f"DRC: {m.group(1)} unconnected pads")

    # Step 3, on the same loaded board.
    pads = {}
    for fp in board.GetFootprints():
        ref = fp.GetReference()
        for pad in fp.Pads():
            pads[(ref, pad.GetNumber())] = pad.GetNetname()
    for ref_re, num in AGND_PADS:
        hits = [(r, n) for (r, n) in pads if re.fullmatch(ref_re, r) and n == num]
        if not hits and ref_re in ("U1", "Q2", "Q3"):
            b.findings.append(f"ground: {ref_re} pad {num} not on the board")
        for r, n in hits:
            net = pads[(r, n)]
            if net != "AGND":
                b.findings.append(f"ground: {r} pad {n} is on {net}, must be AGND")
    b.notes.append(
        "ground: "
        + ", ".join(sorted({r for (r, n) in pads if any(re.fullmatch(x, r) and n == y for x, y in AGND_PADS)}))
        + " on AGND"
    )
    return copy


def check_pinouts(b: Board, rows: list[dict[str, str]]) -> None:
    """Step 3b, on the nets of the board file."""
    import pcbnew

    lcsc_col = next((c for c in rows[0] if c and "LCSC" in c), None) if rows else None
    refs = {x.strip() for r in rows if lcsc_col and r[lcsc_col].strip() in ANODE_PAD3
            for x in r["Designator"].split(",") if x.strip()}
    for r in rows:
        if lcsc_col and (better := NOT_THIS_TL431.get(r[lcsc_col].strip())):
            b.findings.append(f"BOM: {r['Designator']}: use {better} instead of {r[lcsc_col]} "
                              "(pin order not confirmed)")
            refs |= {x.strip() for x in r["Designator"].split(",") if x.strip()}
    good = []
    for fp in pcbnew.LoadBoard(str(b.pcb)).GetFootprints():
        if fp.GetReference() not in refs:
            continue
        net = {p.GetNumber(): p.GetNetname() for p in fp.Pads()}
        ground = {n for n in ("1", "2", "3") if net.get(n) in ("GND", "AGND")}
        if ground == {"3"}:
            good.append(fp.GetReference())
        else:
            b.findings.append(
                f"pinout: {fp.GetReference()} (TL431 type) has 1={net.get('1')}, 2={net.get('2')}, "
                f"3={net.get('3')}; must be 1=REF, 2=cathode, 3=anode (GND)")
    if good:
        b.notes.append("pinout: " + ", ".join(sorted(good)) + " (TL431 type) with the anode on ground")


def check_bom(b: Board) -> list[dict[str, str]]:
    """Step 4. Returns the BOM rows."""
    import pcbnew

    with b.bom.open(newline="", encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    lcsc_col = next((c for c in rows[0] if c and "LCSC" in c), None) if rows else None
    if not lcsc_col:
        b.findings.append("BOM: no 'LCSC Part #' column")
        return rows
    # J1 may be missing in the BOM: it isn't JLCPCB's to fit (PI_SOCKET).
    in_bom: set[str] = {PI_SOCKET}
    for r in rows:
        refs = [x.strip() for x in r.get("Designator", "").split(",") if x.strip()]
        if not re.fullmatch(r"C\d+", r.get(lcsc_col, "").strip()):
            b.findings.append(f"BOM: {', '.join(refs)} has no valid LCSC number ({r.get(lcsc_col)!r})")
        in_bom.update(refs)
    on_board = {fp.GetReference() for fp in pcbnew.LoadBoard(str(b.pcb)).GetFootprints()}
    missing = sorted(r for r in on_board - in_bom if not NOT_FITTED.match(r))
    extra = sorted(in_bom - on_board)
    if missing:
        b.findings.append("BOM: on the board but not in the BOM (would not be fitted): " + ", ".join(missing))
    if extra:
        b.findings.append("BOM: in the BOM but not on the board: " + ", ".join(extra))
    skipped = sorted(r for r in on_board - in_bom if NOT_FITTED.match(r))
    b.notes.append(f"BOM: {len(in_bom)} parts in {len(rows)} lines; not fitted on purpose: {len(skipped)}")
    return rows


def export(b: Board, refilled: Path, out: Path, rows: list[dict[str, str]]) -> None:
    """Steps 5 and 6."""
    g = out / "gerbers"
    g.mkdir()
    layers = "F.Cu,B.Cu,F.Paste,F.Silkscreen,B.Silkscreen,F.Mask,B.Mask,Edge.Cuts"
    run(["kicad-cli", "pcb", "export", "gerbers", "-o", f"{g}/", "-l", layers, str(refilled)])
    run(["kicad-cli", "pcb", "export", "drill", "-o", f"{g}/", str(refilled)])
    silk = next(g.glob("*F_Silkscreen.gto"), None)
    if silk is not None and silk.stat().st_size < 1024:
        b.notes.append(
            "silkscreen: front layer is empty (no reference designators or polarity marks "
            "printed; fine for assembly, harder for debugging at bring-up)"
        )
    zpath = out / f"{b.name}-gerbers.zip"
    with zipfile.ZipFile(zpath, "w", zipfile.ZIP_DEFLATED) as z:
        for p in sorted(g.iterdir()):
            z.write(p, p.name)
    shutil.rmtree(g)
    b.notes.append(f"gerbers: {zpath.name}")

    leave_off = ORDER_LEAVE_OFF.get(b.name)
    left_off: list[str] = []
    kept_rows = []
    for r in rows:
        refs = [x.strip() for x in r.get("Designator", "").split(",") if x.strip()]
        keep = [x for x in refs if x != PI_SOCKET and not (leave_off and leave_off.match(x))]
        left_off += [x for x in refs if x not in keep]
        if keep:
            kept_rows.append({**r, "Designator": ",".join(keep)})
    with (out / f"{b.name}-bom.csv").open("w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=list(rows[0].keys()) if rows else ["Designator"])
        w.writeheader()
        w.writerows(kept_rows)
    if left_off:
        b.notes.append("order leaves off (ORDER_LEAVE_OFF, and J1: soldered by hand, on the bottom): " + ", ".join(sorted(left_off)))
    rows = kept_rows

    pos = out / "pos.csv"
    run(["kicad-cli", "pcb", "export", "pos", "--format", "csv", "--units", "mm",
         "--side", "front", "-o", str(pos), str(refilled)])
    wanted = set()
    for r in rows:
        wanted.update(x.strip() for x in r.get("Designator", "").split(",") if x.strip())
    placed: set[str] = set()
    with pos.open(newline="") as f, (out / f"{b.name}-cpl.csv").open("w", newline="") as o:
        w = csv.writer(o)
        w.writerow(["Designator", "Mid X", "Mid Y", "Layer", "Rotation"])
        for r in csv.DictReader(f):
            if r["Ref"] not in wanted:
                continue
            rot = float(r["Rot"])
            for pat, fix in ROTATION_FIX:
                if re.search(pat, r["Package"]):
                    rot += fix
            w.writerow([r["Ref"], f"{float(r['PosX']):.3f}mm", f"{float(r['PosY']):.3f}mm",
                        "Top", f"{rot % 360:g}"])
            placed.add(r["Ref"])
    pos.unlink()
    if wanted - placed:
        b.findings.append("CPL: BOM parts without a position: " + ", ".join(sorted(wanted - placed)))
    b.notes.append(f"CPL: {len(placed)} placements")


# --- report -------------------------------------------------------------


def report(boards: list[Board]) -> str:
    lines = ["# HAT check", "", "| Board | Result | Findings |", "|---|---|---|"]
    for b in boards:
        res = "🟢 ready to order" if not b.findings else "🔴 not ready"
        lines.append(f"| {b.name} | {res} | {len(b.findings)} |")
    for b in boards:
        lines += ["", f"## {b.name}", "", f"Bundle: `{b.bundle}`", ""]
        for f in b.findings:
            lines.append(f"- 🔴 {f}")
        for n in b.notes:
            lines.append(f"- {n}")
    lines += ["", "Before the first order: open JLCPCB's placement preview once and check "
              "that diodes, transistors and the comparators sit the right way round; record "
              "any correction in ROTATION_FIX (tools/fab/fab.py)."]
    return "\n".join(lines) + "\n"


def sums(b: Board) -> str:
    """The two sources of the order files, in sha256sum's format."""
    return "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  ../{p.relative_to(b.bundle).as_posix()}\n"
                   for p in (b.pcb, b.bom))


def check_kept(b: Board) -> None:
    """Order files in the repository: still made from this very board?"""
    kept = b.bundle / ORDER_DIR / ORDER_SUMS
    if not kept.exists():
        return  # an upload branch: nothing kept there
    if kept.read_text() == sums(b):
        b.notes.append(f"{ORDER_DIR}/: made from this board and BOM")
    else:
        b.findings.append(f"{ORDER_DIR}/ was made from another board or BOM: "
                          "make it again (fab.py --keep) and commit it")


def keep(b: Board, out: Path) -> None:
    """Copies the order files of a green board into its bundle."""
    dest = b.bundle / ORDER_DIR
    dest.mkdir(exist_ok=True)
    for part in ("gerbers.zip", "bom.csv", "cpl.csv"):
        shutil.copyfile(out / f"{b.name}-{part}", dest / f"{b.name}-{part}")
    shutil.copyfile(out / "drc.rpt", dest / "drc.rpt")
    (dest / ORDER_SUMS).write_text(sums(b))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("bundles", nargs="*", type=Path)
    ap.add_argument("--out", type=Path, default=Path("fab-out"))
    ap.add_argument("--allow-none", action="store_true",
                    help="no bundle found is not an error (main before the merge)")
    ap.add_argument("--keep", action="store_true",
                    help="also write the order files into <bundle>/order/, to be committed")
    a = ap.parse_args()
    bundles = a.bundles or find_bundles(Path("."))
    if not bundles:
        print("no HAT bundle found", file=sys.stderr)
        return 0 if a.allow_none else 2
    if a.out.exists():
        shutil.rmtree(a.out)
    a.out.mkdir(parents=True)
    boards = []
    for bundle in bundles:
        b = board_of(bundle)
        out = a.out / b.name
        out.mkdir()
        print(f"== {b.name} ({bundle})", flush=True)
        with tempfile.TemporaryDirectory() as tmp:
            try:
                refilled = refill_and_drc(b, Path(tmp), out)
                rows = check_bom(b)
                check_pinouts(b, rows)
                export(b, refilled, out, rows)
                if a.keep and not b.findings:
                    keep(b, out)
                check_kept(b)
            except Exception as e:  # report and go on with the next board
                b.findings.append(f"error: {e}")
        for f in b.findings:
            print(f"  FAIL {f}")
        for n in b.notes:
            print(f"  ok   {n}")
        (out / "report.md").write_text(report([b]))
        boards.append(b)
    text = report(boards)
    (a.out / "report.md").write_text(text)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write(text)
    return 1 if any(b.findings for b in boards) else 0


if __name__ == "__main__":
    sys.exit(main())
