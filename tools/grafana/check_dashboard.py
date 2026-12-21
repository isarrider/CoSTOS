#!/usr/bin/env python3
"""Checks tools/grafana/costos-dashboard.json against a VictoriaMetrics.

    python3 tools/grafana/check_dashboard.py http://localhost:8428 [minutes]

For every query of every panel (collapsed rows included) and the
annotation: Grafana's variables are put in ($__range = the window,
$__rate_interval and $__interval = 1 min, 1d stays 1d), the query runs
as `query_range` over the last `minutes` (default 30), and the result is
listed: how many series and points, or the error. Exit 1 if any query is
refused (a typo in PromQL/MetricsQL), so it can run in a test script.
Empty answers are listed but not an error: the HAT's and the Pi's series
only exist on the HAT, the BX's only where vbus2influx writes.

It also checks the layout: unique panel ids, unique refIds per panel,
panels inside the 24-column grid, and no two panels overlapping.
"""

import json
import pathlib
import sys
import time
import urllib.parse
import urllib.request

DASH = pathlib.Path(__file__).with_name("costos-dashboard.json")


def all_panels(panels):
    """Every panel, the ones inside collapsed rows too."""
    for p in panels:
        yield p
        yield from all_panels(p.get("panels", []))


def overlaps(panels):
    """Panels of one level that share a grid cell."""
    errors = []
    cells = {}
    for p in panels:
        g = p["gridPos"]
        hit = next(
            (
                cells[(x, y)]
                for x in range(g["x"], g["x"] + g["w"])
                for y in range(g["y"], g["y"] + g["h"])
                if (x, y) in cells
            ),
            None,
        )
        if hit:
            errors.append(f"{p['title']} overlaps {hit}")
        for x in range(g["x"], g["x"] + g["w"]):
            for y in range(g["y"], g["y"] + g["h"]):
                cells.setdefault((x, y), p["title"])
    return errors


def layout_errors(d):
    # What is visible at once: the top level, and each collapsed row's
    # panels on their own (Grafana keeps them at their expanded place,
    # below their row, and moves the rest down when the row opens).
    errors = overlaps(d["panels"])
    for p in d["panels"]:
        if p.get("collapsed"):
            errors += overlaps(p.get("panels", []))
    seen = set()
    for p in all_panels(d["panels"]):
        if p["id"] in seen:
            errors.append(f"panel id {p['id']} twice")
        seen.add(p["id"])
        g = p["gridPos"]
        if g["x"] < 0 or g["x"] + g["w"] > 24:
            errors.append(f"{p['title']}: outside the 24 columns")
        refs = [t["refId"] for t in p.get("targets", [])]
        if len(refs) != len(set(refs)):
            errors.append(f"{p['title']}: refId twice")
    return errors


def run(base, expr, minutes):
    window = f"{minutes}m"
    e = (
        expr.replace("$__range", window)
        .replace("$__rate_interval", "1m")
        .replace("$__interval", "1m")
    )
    end = int(time.time())
    q = urllib.parse.urlencode(
        {"query": e, "start": end - minutes * 60, "end": end, "step": "15s"}
    )
    try:
        with urllib.request.urlopen(f"{base}/api/v1/query_range?{q}", timeout=30) as r:
            body = json.load(r)
    except urllib.error.HTTPError as err:
        return None, err.read().decode(errors="replace")[:300]
    res = body["data"]["result"]
    return (len(res), sum(len(s["values"]) for s in res)), None


def main():
    base = sys.argv[1].rstrip("/") if len(sys.argv) > 1 else "http://localhost:8428"
    minutes = int(sys.argv[2]) if len(sys.argv) > 2 else 30
    d = json.loads(DASH.read_text())
    bad = 0
    for err in layout_errors(d):
        print(f"LAYOUT  {err}")
        bad += 1
    queries = [
        (p["title"], t["legendFormat"], t["expr"])
        for p in all_panels(d["panels"])
        for t in p.get("targets", [])
    ]
    queries += [
        ("annotation", a["name"], a["expr"])
        for a in d["annotations"]["list"]
        if "expr" in a
    ]
    empty = 0
    for title, legend, expr in queries:
        got, err = run(base, expr, minutes)
        if err:
            print(f"ERROR   {title} / {legend}: {expr}\n        {err}")
            bad += 1
        elif got[0] == 0:
            print(f"empty   {title} / {legend}")
            empty += 1
        else:
            print(f"ok      {title} / {legend}: {got[0]} series, {got[1]} points")
    print(f"\n{len(queries)} queries: {len(queries) - bad - empty} with data, {empty} empty, {bad} errors")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
