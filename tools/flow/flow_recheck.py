#!/usr/bin/env python3
"""Recheck of the flow table from the store's energy balance, with the
hot-water draws taken into account (ARCHITECTURE 8.4, "Recheck").

    python3 tools/flow/flow_recheck.py EXPORT_DIR

EXPORT_DIR holds the VictoriaMetrics exports (jsonl.gz, as from
/api/v1/export) of vbus2influx: the monthly files vbus-2026-MM.jsonl.gz
(S1-S5, relay), *vbus-pwm-a.jsonl.gz (pump PWM) and vbus-s6-s8_jsonl.gz.
Needs numpy, pandas, scipy. Intermediate tables go to a temporary folder.

Steps (each prints its result):
 1. load      everything into one table per minute
 2. cal       the store's pure standing loss from the nights
 3. resid     per 10 minutes: store warming + standing loss - solar heat by
              the current table = what else happened; a strong negative
              value with the pump off is a hot-water draw (fresh-water
              coil, no sensor of its own)
 4. days      the day balances (run window, whole day with the draws seen)
 5. hourly    the draw power by hour of day (from pump-off times), applied
              to the running minutes: the draws hidden in the runs
 6. fit       one factor per PWM band against the current table
              (non-negative least squares over the days, bootstrap range)
"""
import os, sys, tempfile
W = tempfile.mkdtemp(prefix="flowcal-")
U = (sys.argv[1] if len(sys.argv) > 1 else ".").rstrip("/") + "/"

# ---- step: load --------------------------------------------------
print('== load')
"""Load the VictoriaMetrics exports (jsonl.gz) into one per-minute table."""
import gzip, json, glob, collections
import numpy as np, pandas as pd
files = (sorted(glob.glob(U + "*vbus-2026-*.jsonl.gz")) + glob.glob(U + "*vbus-pwm-a.jsonl.gz")
         + glob.glob(U + "*vbus-s6-s8*jsonl.gz"))
ser = collections.defaultdict(lambda: ([], []))
for f in files:
    with gzip.open(f, "rt") as fh:
        for line in fh:
            d = json.loads(line)
            n = d["metric"]["__name__"].replace("vbus2influx_", "")
            ser[n][0].extend(d["timestamps"]); ser[n][1].extend(d["values"])
cols = {}
for n, (t, v) in ser.items():
    s = pd.Series(v, index=pd.to_datetime(np.array(t), unit="ms", utc=True)).sort_index()
    s = s[~s.index.duplicated()]
    cols[n] = s.resample("1min").mean()
df = pd.DataFrame(cols).tz_convert("Europe/Berlin")
df.to_pickle(W + "/min.pkl")
print(df.columns.tolist()); print(df.index.min(), df.index.max(), len(df))
print(df.describe().T[["count","mean","min","max"]].round(1))

# ---- step: cal --------------------------------------------------
print('== cal')
import numpy as np, pandas as pd
df = pd.read_pickle(W + "/min.pkl")
T = {k: df[f"temperature_0{k}"] for k in range(1, 9)}
pwm = df["PWM_0_10V_A"].fillna(0); relay = df["relay_01"].fillna(0)
on = (relay > 0) | (pwm > 0)
# The table the factors are measured against: the one BEFORE this recheck
# (8.4, Nov 2026), so the run reproduces the documented result. To check the
# current table instead, put in FlowSource::REFERENCE (costos-core heat.rs):
# all factors should then come out near 1.
TABLE = [0.0, 0.68, 0.81, 1.13, 1.44, 1.67, 1.80, 2.03, 2.30, 2.52, 2.66]
def flow(d):
    d = np.asarray(d, float); out = np.zeros_like(d)
    lo = (d > 0) & (d < 10); out[lo] = TABLE[1]
    m = d >= 10; x = d[m] / 10; i = np.clip(np.floor(x).astype(int), 1, 10); j = np.clip(i + 1, 1, 10)
    out[m] = np.array(TABLE)[i] + (np.array(TABLE)[j] - np.array(TABLE)[i]) * (x - i)
    return out
RHO_C = 3650.0                       # J/(l K), 40 % glycol
C = 800 * 4180.0                     # J/K, store water
Tm = (T[2] + T[3]) / 2
Q = pd.Series(flow(pwm.where(on, 0)) / 60 * RHO_C * (T[4] - T[5]), index=df.index).where(on, 0)  # W, current table
df2 = pd.DataFrame({"Tm": Tm, "Q": Q, "on": on, "pwm": pwm.where(on), "S6": T[6]})
df2.to_pickle(W + "/d2.pkl")

# --- standing loss UA from nights: 23-05h, pump off, no heating (S6 < 30) ---
ua = []
for day, g in df2.between_time("23:00", "05:00").groupby(lambda t: (t - pd.Timedelta(hours=6)).date()):
    if len(g) < 300 or g["on"].any() or (g["S6"] > 30).any() or g["Tm"].isna().any(): continue
    hours = (g.index[-1] - g.index[0]).total_seconds() / 3600
    drop = g["Tm"].iloc[0] - g["Tm"].iloc[-1]
    ua.append(C * drop / (hours * 3600) / (g["Tm"].mean() - 20))
ua = np.array(ua); print(f"nights {len(ua)}  UA median {np.median(ua):.2f} W/K  p25 {np.percentile(ua,25):.2f}  p75 {np.percentile(ua,75):.2f}")

# ---- step: resid --------------------------------------------------
print('== resid')
import numpy as np, pandas as pd
d = pd.read_pickle(W + "/d2.pkl"); C = 800 * 4180.0
b = d.resample("10min").agg({"Tm": "last", "Q": "mean", "on": "mean", "S6": "max"})
b["Tm0"] = b["Tm"].shift(1)
for UA in [4.0]:
    b["r"] = C * (b["Tm"] - b["Tm0"]) / 600 + UA * ((b["Tm"] + b["Tm0"]) / 2 - 20) - b["Q"]
sel = b[(b.index.month <= 9) & (b["S6"] < 30)]
off = sel[sel["on"] == 0]["r"].dropna(); run = sel[sel["on"] == 1]["r"].dropna()
q = [1, 5, 25, 50, 75, 95, 99]
print("pump off  W:", np.percentile(off, q).round(0), len(off))
print("pump on   W:", np.percentile(run, q).round(0), len(run))
# hour-of-day profile of strong negative events while off
ev = off[off < -1500]
print("off events <-1500 W per hour of day:", ev.groupby(ev.index.hour).size().to_dict())
b.to_pickle(W + "/b10.pkl")

# ---- step: days --------------------------------------------------
print('== days')
import numpy as np, pandas as pd
d = pd.read_pickle(W + "/d2.pkl"); b = pd.read_pickle(W + "/b10.pkl"); C = 800 * 4180.0
# Pure standing loss: per night, the median 10-min cooling (draw blocks don't move a median).
nb = b.between_time("23:00", "05:00")
nb = nb[(nb["on"] == 0) & (nb["S6"] < 30)].dropna(subset=["Tm", "Tm0"])
rate = -C * (nb["Tm"] - nb["Tm0"]) / 600 / ((nb["Tm"] + nb["Tm0"]) / 2 - 20)
ua_n = rate.groupby(lambda t: (t - pd.Timedelta(hours=6)).date()).median()
UA = float(np.median(ua_n)); print(f"pure standing loss UA = {UA:.2f} W/K (median of nightly medians, {len(ua_n)} nights)")
b["r"] = C * (b["Tm"] - b["Tm0"]) / 600 + UA * ((b["Tm"] + b["Tm0"]) / 2 - 20) - b["Q"]
TH = -1000.0   # W over 10 min: ≥ 0.17 kWh beyond expectation = a draw
rows = []
for day in pd.date_range("2026-07-01", "2026-09-15", tz="Europe/Berlin"):
    w = d[day + pd.Timedelta(hours=5): day + pd.Timedelta(hours=29) - pd.Timedelta(minutes=1)]
    if len(w) < 1400 or w["Tm"].isna().sum() > 30 or (w["S6"] > 30).any(): continue
    run_h = w["on"].sum() / 60
    if run_h < 5: continue
    on_idx = w.index[w["on"]]
    first, last = on_idx[0], on_idx[-1]
    # (a) run window, like November
    rw = w[first:last]
    e_a = C * (rw["Tm"].iloc[-1] - rw["Tm"].iloc[0]) + UA * ((rw["Tm"] - 20).sum() * 60)
    q_a = rw["Q"].sum() * 60
    # (b) whole day 05:00-05:00 plus the draws seen while the pump was off
    e_b = C * (w["Tm"].iloc[-1] - w["Tm"].iloc[0]) + UA * ((w["Tm"] - 20).sum() * 60)
    bw = b[w.index[0]: w.index[-1]]
    draws_off = -(bw["r"][(bw["on"] == 0) & (bw["r"] < TH)] * 600).sum()
    draws_in_run = -(bw[first:last]["r"][(bw[first:last]["on"] == 0) & (bw[first:last]["r"] < TH)] * 600).sum()
    q_b = w["Q"].sum() * 60
    rows.append(dict(day=day.date(), run_h=run_h, pwm=w["pwm"].mean(), q_kwh=q_b / 3.6e6,
                     ratio_a=e_a / q_a, ratio_b=(e_b + draws_off) / q_b,
                     draws_kwh=draws_off / 3.6e6, draws_in_run_kwh=draws_in_run / 3.6e6, store_kwh=(e_b + draws_off) / 3.6e6))
r = pd.DataFrame(rows).set_index("day"); r.to_pickle(W + "/days.pkl")
p = lambda s: f"median {s.median():.2f}  p25 {s.quantile(.25):.2f}  p75 {s.quantile(.75):.2f}"
print(f"days {len(r)}, mean run {r.run_h.mean():.1f} h, mean PWM {r.pwm.mean():.0f} %")
print("(a) run window, no draws (Nov method)     ", p(r.ratio_a))
print("(b) whole day + draws seen with pump off  ", p(r.ratio_b))
clean = r[r.draws_in_run_kwh < 0.05]
print(f"(c) = (b) on days without draws between runs ({len(clean)} days)", p(clean.ratio_b))
print(f"draws seen per day: median {r.draws_kwh.median():.2f} kWh, mean {r.draws_kwh.mean():.2f}; heat by today's table {r.q_kwh.mean():.1f} kWh/day, store balance {r.store_kwh.mean():.1f}")

# ---- step: hourly --------------------------------------------------
print('== hourly')
import numpy as np, pandas as pd
d = pd.read_pickle(W + "/d2.pkl"); b = pd.read_pickle(W + "/b10.pkl"); C = 800 * 4180.0
UA = 5.13; TH = -1000.0
b["r"] = C * (b["Tm"] - b["Tm0"]) / 600 + UA * ((b["Tm"] + b["Tm0"]) / 2 - 20) - b["Q"]
s = b[(b.index < "2026-09-16") & (b["S6"] < 30)].dropna(subset=["r"])
off = s[s["on"] == 0]
draw_w = (-off["r"].where(off["r"] < TH, 0))          # W of draws per off block
prof = draw_w.groupby(off.index.hour).mean()           # mean draw power by hour, from pump-off blocks
n = off.groupby(off.index.hour).size()
print("hour  draw W (mean over pump-off 10-min blocks)  blocks")
for h in range(24): print(f"{h:4d}  {prof.get(h, float('nan')):7.0f}  {n.get(h,0):5d}")
r = pd.read_pickle(W + "/days.pkl")
rows = []
for day in r.index:
    t0 = pd.Timestamp(day, tz="Europe/Berlin")
    w = d[t0 + pd.Timedelta(hours=5): t0 + pd.Timedelta(hours=29) - pd.Timedelta(minutes=1)]
    on_idx = w.index[w["on"]]; first, last = on_idx[0], on_idx[-1]
    rw = w[first:last]
    e_a = C * (rw["Tm"].iloc[-1] - rw["Tm"].iloc[0]) + UA * ((rw["Tm"] - 20).sum() * 60)
    q_a = rw["Q"].sum() * 60
    # unseen draws: the hourly draw power, for every running minute
    run_min = rw[rw["on"]]
    unseen = (run_min.index.hour.map(lambda h: prof.get(h, 0.0)).to_numpy() * 60).sum()
    rows.append(dict(day=day, ratio_a=e_a / q_a, ratio_d=(e_a + unseen) / q_a, unseen_kwh=unseen / 3.6e6, q_kwh=q_a / 3.6e6, pwm=rw["pwm"].mean()))
x = pd.DataFrame(rows).set_index("day"); x.to_pickle(W + "/days2.pkl")
p = lambda s: f"median {s.median():.2f}  p25 {s.quantile(.25):.2f}  p75 {s.quantile(.75):.2f}  mean {s.mean():.2f}"
print(f"\n{len(x)} days; unseen draws during runs: median {x.unseen_kwh.median():.2f} kWh/day (heat by table {x.q_kwh.mean():.1f})")
print("ratio, run window, no draws   ", p(x.ratio_a))
print("ratio, + draws during the run ", p(x.ratio_d))
# per PWM band: does the ratio depend on the speed (i.e. is the table's shape off)?
x["band"] = pd.cut(x.pwm, [0, 25, 30, 35, 100])
print(x.groupby("band", observed=True)["ratio_d"].agg(["count", "median"]).round(2))

# ---- step: fit --------------------------------------------------
print('== fit')
import numpy as np, pandas as pd
from scipy.optimize import nnls
d = pd.read_pickle(W + "/d2.pkl"); b = pd.read_pickle(W + "/b10.pkl"); x = pd.read_pickle(W + "/days2.pkl")
C = 800 * 4180.0; UA = 5.13
BANDS = [(0, 25), (25, 35), (35, 101)]
A, y = [], []
for day in x.index:
    t0 = pd.Timestamp(day, tz="Europe/Berlin")
    w = d[t0 + pd.Timedelta(hours=5): t0 + pd.Timedelta(hours=29) - pd.Timedelta(minutes=1)]
    on_idx = w.index[w["on"]]; rw = w[on_idx[0]:on_idx[-1]]
    unseen = x.loc[day, "unseen_kwh"] * 3.6e6
    e = C * (rw["Tm"].iloc[-1] - rw["Tm"].iloc[0]) + UA * ((rw["Tm"] - 20).sum() * 60) + unseen
    row = [rw["Q"][(rw["pwm"] >= lo) & (rw["pwm"] < hi)].sum() * 60 for lo, hi in BANDS]
    A.append(row); y.append(e)
A = np.array(A); y = np.array(y)
k, _ = nnls(A, y)
share = A.sum(0) / A.sum()
for (lo, hi), kk, s in zip(BANDS, k, share): print(f"PWM {lo:3d}-{hi:3d} %: factor {kk:.2f}  (share of the heat {s*100:4.1f} %)")
# bootstrap over days for the uncertainty
rng = np.random.default_rng(1); ks = []
for _ in range(500):
    i = rng.integers(0, len(y), len(y)); kk, _ = nnls(A[i], y[i]); ks.append(kk)
ks = np.array(ks)
for (lo, hi), j in zip(BANDS, range(3)): print(f"  {lo}-{hi}: 90 % range {np.percentile(ks[:,j],5):.2f} … {np.percentile(ks[:,j],95):.2f}")
# minutes at each PWM, to see where the data are
m = d[(d.index < "2026-09-16") & d["on"]]["pwm"].round(-1)
print("running minutes by PWM (Jul-Sep 15):", m.value_counts().sort_index().to_dict())
