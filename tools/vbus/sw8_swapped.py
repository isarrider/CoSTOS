#!/usr/bin/env python3
"""SW8: a "flow and return swapped" check (ARCHITECTURE 10.2 SW8).

If S4 (flow, from the collector into the store's coil) and S5 (return,
out of the coil to the pump) are fitted or wired the wrong way round,
CoSTOS's flow/return switch-off works backwards and the heat counter
counts negative. In normal operation S5 responds first at a start (the
coil's cold contents pass it), so a start alone can't tell; but once the
loop carries heat (the pump has run a while, the collector clearly warmer
than the store), the flow must be warmer than the return.

This script measures, on the full vbus2influx export (5 s samples, not in
the repository), how often the candidate rule

    pump on for at least RUN min, S1 - S2 >= DT K, and S4 < S5 - MARGIN K,
    continuously for HOLD min

fires on the real data (must be never) and how soon it fires on the same
data with S4 and S5 swapped (should be on the first sunny day):

    python3 -I tools/vbus/sw8_swapped.py all.pkl
"""
import datetime as dt
import pickle
import sys

import numpy as np
from zoneinfo import ZoneInfo

D = pickle.load(open(sys.argv[1], "rb"))
tz = ZoneInfo("Europe/Berlin")
t = D["relay_01"][0]
r = D["relay_01"][1] > 0
S = {i: D[f"temperature_0{i}"][1] for i in range(1, 6)}
d12 = S[1] - S[2]
# How long the pump has been running at each sample, s.
run = np.zeros(len(t))
for k in range(1, len(t)):
    run[k] = run[k - 1] + (t[k] - t[k - 1]) if r[k] and r[k - 1] else 0.0
days = np.array([dt.datetime.fromtimestamp(int(x), tz).date().toordinal() for x in t])


def fires(s4, s5, run_min, dt_k, margin, hold_min):
    """Start index of each episode where the rule holds for hold_min."""
    cond = r & (run >= run_min * 60) & (d12 >= dt_k) & (s4 < s5 - margin)
    out, since = [], None
    for k in range(len(t)):
        if cond[k]:
            if since is None:
                since = k
            elif t[k] - t[since] >= hold_min * 60 and (not out or out[-1] != since):
                out.append(since)
        else:
            since = None
    return out


print("rule                                   real data   swapped: days until it fires / days with it")
for run_min, dt_k, margin, hold in [
    (5, 5, 1, 5), (10, 5, 1, 5), (10, 5, 2, 5), (10, 8, 2, 10), (15, 5, 1, 10), (10, 3, 1, 5),
]:
    real = fires(S[4], S[5], run_min, dt_k, margin, hold)
    sw = fires(S[5], S[4], run_min, dt_k, margin, hold)
    fired_days = sorted(set(days[sw]))
    # Days with any pump run at all, and the first one it fires on.
    run_days = sorted(set(days[r]))
    first = (run_days.index(fired_days[0]) + 1) if fired_days else None
    print(
        f"run>={run_min:2d}min dT>={dt_k}K margin {margin}K hold {hold:2d}min"
        f"   {len(real):3d}         first on pump day {first}, on {len(fired_days)}/{len(run_days)} pump days"
    )
    for k in real[:5]:
        print("     real data fires:", dt.datetime.fromtimestamp(int(t[k]), tz).strftime("%m-%d %H:%M"),
              f"S1-S2 {d12[k]:.1f} S4 {S[4][k]:.1f} S5 {S[5][k]:.1f}")
