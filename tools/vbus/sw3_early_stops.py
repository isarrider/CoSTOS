#!/usr/bin/env python3
"""SW3: the BX Plus's early stops (ARCHITECTURE 8.1, 10.2 SW3).

The replay showed the BX sometimes stopping the pump on S1 - S2 alone
while the solar loop was still warm (S4 - S5 > 2.4 K), where CoSTOS's
flow/return switch-off runs on. This script tests the explanations on the
full vbus2influx export (1 July - 22 November 2026, 5 s samples), which
is not in the repository (about 250 MB):

    python3 -I tools/vbus/sw3_early_stops.py all.pkl

`all.pkl`: {"relay_01": (unix_s, values), "temperature_0N": (unix_s,
values)}, one array per series on the same time stamps, as written from
the export by the first analysis (ARCHITECTURE 8.1).

Output:
1. Every BX stop with S4 - S5 > 2.4 K that is a real stop (the pump stays
   off), with how long the run was.
2. What the BX did at 14:56-15:02 every day: the hypothesis "a daily
   event at 12:00 BX time" (the BX clock runs about 2 h 58 min behind).
3. The rule CoSTOS uses (ΔT on 4.8 K, off when S1 - S2 <= 2.1 K and
   S4 - S5 <= 2.1 K), replayed, beside variants:
   H1  flow/return counts only after the pump has run N minutes;
   H4  during the first N minutes flow/return counts only while the flow
       is warmer than the store bottom (S4 - S2 > X), i.e. while heat
       actually arrives.
   Each with: agreement with the BX, differences longer than a minute,
   how many of the BX's early stops it reproduces (within 1 min), how
   many early stops it makes where the BX ran on, and the pumping hours.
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
assert all(len(S[i]) == len(t) for i in S)
d12, d45, d42 = S[1] - S[2], S[4] - S[5], S[4] - S[2]
loc = [dt.datetime.fromtimestamp(int(x), tz) for x in t]
ON, OFF = 4.8, 2.1
# The values carry one decimal; 2.1 as a float difference can land a hair
# above 2.1, so comparisons with the thresholds allow half a decimal.
EPS = 0.05


def sim(min_run45=0, flow_over_store=None, window=None):
    """CoSTOS's ΔT rule on the recorded readings, with the variants."""
    st = False
    since = 0
    out = np.zeros(len(t), bool)
    for k in range(len(t)):
        if not st and d12[k] >= ON - EPS:
            st, since = True, t[k]
        elif st:
            ran = t[k] - since
            use45 = ran >= min_run45
            early = window is not None and ran < window
            warm = d45[k] > OFF + EPS and (
                flow_over_store is None or not early or d42[k] > flow_over_store
            )
            if d12[k] <= OFF + EPS and (not use45 or not warm):
                st = False
        out[k] = st
    return out


def stops(x):
    """Indices where the pump goes off."""
    return np.where(x[:-1] & ~x[1:])[0] + 1


def stays_off(k):
    """A stop, not a pause: still off 10 s later."""
    return k + 2 < len(r) and not r[k + 1] and not r[k + 2]


real = stops(r)
early = [k for k in real if d45[k - 1] > 2.4 and stays_off(k)]
print(f"1. BX stops {len(real)}; with S4 - S5 > 2.4 K and staying off: {len(early)}")
for k in early:
    run = t[k] - t[np.where(~r[:k])[0][-1] + 1]
    print(
        f"   {loc[k]:%m-%d %H:%M}  ran {run/60:6.1f} min  S1-S2 {d12[k-1]:6.1f}"
        f"  S4-S5 {d45[k-1]:4.1f}  S4-S2 {d42[k-1]:5.1f}"
    )

print("\n2. 14:56-15:02 every day the pump ran then: off at, back on after")
by_day = {}
for k, x in enumerate(loc):
    s = x.hour * 3600 + x.minute * 60 + x.second
    if 14 * 3600 + 56 * 60 <= s <= 15 * 3600 + 2 * 60:
        by_day.setdefault(x.date(), []).append(k)
for d, ks in sorted(by_day.items()):
    if not r[ks[0]]:
        continue
    offs = [k for k in ks[1:] if r[k - 1] and not r[k]]
    if not offs:
        continue
    k = offs[0]
    back = np.where(r[k:])[0]
    gap = t[k + back[0]] - t[k] if len(back) else None
    print(
        f"   {d}  off {loc[k]:%H:%M:%S}  back on after {gap if gap is not None else '-'} s"
        f"  S1-S2 {d12[k-1]:5.1f}  S4-S5 {d45[k-1]:5.1f}"
    )


def report(name, o):
    agree = (o == r).mean() * 100
    bad = np.where(o != r)[0]
    seg = np.split(bad, np.where(np.diff(bad) > 1)[0] + 1) if len(bad) else []
    longer = sum(1 for s in seg if len(s) > 12)
    ms = stops(o)
    hit = sum(1 for k in early if np.any(np.abs(t[ms] - t[k]) <= 60))
    wrong = sum(
        1
        for k in ms
        if d45[k - 1] > 2.4 and not np.any(np.abs(t[real] - t[k]) <= 60)
    )
    print(
        f"   {name:36} {agree:7.3f} %  {longer:4d}  {hit:2d}/{len(early)}  {wrong:4d}"
        f"  {o.sum()*5/3600:6.1f} h"
    )


print(
    "\n3. Replayed (BX: %.1f h pumping)\n   %-36s %9s  %4s  %5s  %4s  %8s"
    % (r.sum() * 5 / 3600, "rule", "agree", ">1m", "early", "new", "pump")
)
report("CoSTOS today", sim())
for n in (4, 6, 8, 10, 15):
    report(f"H1 flow/return after {n} min", sim(min_run45=n * 60))
for n in (5, 10, 15):
    for x in (0.0, 1.0, 2.0):
        report(f"H4 first {n} min: S4-S2 > {x}", sim(flow_over_store=x, window=n * 60))
