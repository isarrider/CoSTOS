"""Yield simulation for the CoSTOS reference installation (ARCHITECTURE
8.2; first pass SW7, recalibrated SW10).

Run:
    pip install numba numpy
    LAT=48.14 LON=11.58 TILT=30 AZ=80; curl -s "https://re.jrc.ec.europa.eu/api/v5_3/seriescalc?lat=$LAT&lon=$LON&angle=$TILT&aspect=$AZ&startyear=2020&endyear=2023&components=1&outputformat=csv" -o pvgis.csv
    python3 tools/sim/yield_sim.py pvgis.csv          # all sensitivity cases
    python3 tools/sim/yield_sim.py pvgis.csv base     # base case only
    python3 tools/sim/yield_sim.py pvgis.csv onoff    # ΔTon/ΔToff sweep at ΔTset 8 K
    python3 tools/sim/yield_sim.py pvgis.csv iam      # with incidence angle modifiers
    python3 tools/sim/yield_sim.py pvgis.csv minspeed # minimum pump speed sweep
    python3 tools/sim/yield_sim.py pvgis.csv trees    # fit the tree shading
    python3 tools/sim/yield_sim.py pvgis.csv dynamic  # dynamic ΔTset rules
    python3 tools/sim/yield_sim.py pvgis-components.csv check  # SW10: the calibrated model against the recording
    python3 tools/sim/yield_sim.py pvgis-components.csv sw10   # SW10: all sweeps on the calibrated model

The PVGIS file is not in the repository: it is the EU's data (PVGIS ©
European Union) and one command fetches it.

Which ΔTset (target collector minus store-bottom difference of the speed
control) gives the most solar heat? Lumped model, 5 s steps, PVGIS hourly
irradiance on the collector plane (Munich, 30° tilt, azimuth 80°), 2020-2023.

Two models share this file. The first pass (SW7; the modes base, onoff,
iam, minspeed, trees, dynamic) keeps the data-sheet collector, the coil
seeing S2's temperature and 15 kJ/K, as published in 8.2. The calibrated
model (SW10; the modes check and sw10, and plots.py) adds what the
recording shows (ARCHITECTURE 8.4), the same as costos-sim: P0_FACTOR,
SINK, C_COL, and the collector sensor reading S1_LOW low, which the BX
sees and CoSTOS corrects; with the incidence angle and the trees always
on.

Model (all assumptions marked):
- Collector: data-sheet output 2037/1853/1682 W per collector at 1000 W/m²
  and ΔT 0/30/50 K, scaled to 58 of 60 tubes. Heat pipes are thermal
  diodes, so without sun the manifold only loses a little (1 W/K).
- Collector manifold + fluid: 15 kJ/K (assumed).
- Pipes: DN 16 twin stainless corrugated solar pipe, 2 × 25 m, of which
  about 3 m outdoors (owner); 0.22 W/(m·K) per pipe with the standard
  insulation, inner diameter 15 mm (0.20 l/m with the corrugation), indoor part at 15 °C.
- Incidence angle (optional, IAM): beam light on the tubes is weighted with
  a transversal and a longitudinal incidence angle modifier for evacuated
  tubes (tubes along the slope); BEAM_SHARE sets how much of G(i) is
  treated as beam, because the PVGIS file has no beam/diffuse split.
- Lower coil: UA 650 W/K (2.6 m², assumed 250 W/m²K).
- Store: two nodes of 400 l; every morning at 05:00 UTC both are reset to
  the month's typical morning temperature (from the recorded data for
  Jul-Nov, guessed for the other months), so each day starts like a real
  one in that month and the result is "heat into the store that day".
- Flow: the table FLOW_TABLE below, calibrated from the store's energy
  balance on 67 summer days (ARCHITECTURE 8.4): about 0.45 times the
  first estimate from the transport delay, 1.13 l/min at 30 % and
  2.66 l/min at 100 %; rechecked with the hot-water draws (8.4, Dec
  2026): only about 0.34 l/min at 20 %, 0.30 in the minimum band. Scaled by FMAX/FLOW_TABLE[10] for the sensitivity
  cases (FMAX = flow at 100 %).
"""
import numpy as np, numba, sys, csv

RHO_C = 3650.0  # J/(l K), solar fluid

# Flow in l/min at PWM 0, 10, ..., 100 % (ARCHITECTURE 8.4). 10 % stands for
# the PWM2 minimum band (7-15 %): minimum speed.
# The calibration of SW10, the same as costos-sim's Params::REFERENCE
# (ARCHITECTURE 8.4):
# - the store water around the lower coil is SINK kelvin colder than at the
#   S2 sensor (S2 - S5 is about 7 K while running in the recording; the
#   first-pass modes keep 0, as in 8.2, through run()'s default);
SINK = 7.0
# - the collector gives P0_FACTOR of the data sheet (dirt, the roof, the
#   real sky; clear July days of the recording);
P0_FACTOR = 0.9
# - collector manifold and fluid, J/K (costos-sim: 40 kJ/K);
C_COL = 40000.0
# - the collector sensor S1 reads S1_LOW kelvin below the fluid leaving the
#   collector (S4 - S1 is about +8 K while running). The BX decides on that
#   reading; CoSTOS adds its +8 K offset back (SW4), so its control sees
#   the real temperature. `run(..., s1_bias=...)` is what the control adds
#   to the real collector temperature: -S1_LOW for the BX, 0 for CoSTOS.
S1_LOW = 8.0

FLOW_TABLE = np.array([0.0, 0.30, 0.34, 1.13, 1.44, 1.67, 1.80, 2.03, 2.30, 2.52, 2.66])
DT = 5.0

# Incidence angle modifiers for evacuated tubes (generic curves, as in
# Quaschning, Regenerative Energiesysteme, Bild 3.25): angle in degrees.
IAM_ANG = np.array([0, 10, 20, 30, 40, 50, 60, 70, 80, 85, 90], float)
IAM_T = np.array([1.0, 1.0, 1.02, 1.07, 1.12, 1.16, 1.19, 1.2, 1.17, 0.6, 0.0])
IAM_L = np.array([1.0, 1.0, 0.99, 0.98, 0.96, 0.92, 0.85, 0.7, 0.42, 0.2, 0.0])


def iam_factor(ts, lat=48.14, lon=11.58, tilt=30.0, aspect=80.0, beam_share=0.5):
    """Per-hour factor on G(i): 1 - beam_share + beam_share * K_t * K_l.

    beam_share is a number (assumed for every hour) or an array with the
    real share per hour from a PVGIS file with components.

    Sun position from a simple solar-geometry formula (good to ~1°);
    PVGIS stamps are UTC at hh:10. aspect 0 = south, 90 = west.
    """
    import datetime as _dt
    f = np.ones(len(ts))
    tr, ar, lr = np.radians(tilt), np.radians(aspect), np.radians(lat)
    # collector frame in (east, north, up)
    az_n = np.radians(180.0 + aspect)
    n = np.array([np.sin(tr) * np.sin(az_n), np.sin(tr) * np.cos(az_n), np.cos(tr)])
    a = np.array([-np.cos(tr) * np.sin(az_n), -np.cos(tr) * np.cos(az_n), np.sin(tr)])  # up the slope
    tv = np.cross(n, a)
    shares = np.broadcast_to(np.asarray(beam_share, float), (len(ts),))
    for i, s in enumerate(ts):
        bs = shares[i]
        t = _dt.datetime(int(s[0:4]), int(s[4:6]), int(s[6:8]), int(s[9:11]), int(s[11:13]))
        doy = t.timetuple().tm_yday
        g = 2 * np.pi / 365 * (doy - 1 + (t.hour + t.minute / 60 - 12) / 24)
        decl = 0.006918 - 0.399912 * np.cos(g) + 0.070257 * np.sin(g) - 0.006758 * np.cos(2 * g) + 0.000907 * np.sin(2 * g)
        eqt = 229.18 * (0.000075 + 0.001868 * np.cos(g) - 0.032077 * np.sin(g) - 0.014615 * np.cos(2 * g) - 0.040849 * np.sin(2 * g))
        solar_min = t.hour * 60 + t.minute + eqt + 4 * lon
        ha = np.radians(solar_min / 4 - 180)
        cz = np.sin(lr) * np.sin(decl) + np.cos(lr) * np.cos(decl) * np.cos(ha)
        if cz <= 0:
            continue
        # sun vector (east, north, up)
        sv = np.array([-np.cos(decl) * np.sin(ha),
                       np.sin(decl) * np.cos(lr) - np.cos(decl) * np.cos(ha) * np.sin(lr),
                       cz])
        sn = sv @ n
        if sn <= 0:
            f[i] = 1 - bs
            continue
        th_t = np.degrees(np.arctan2(abs(sv @ tv), sn))
        th_l = np.degrees(np.arctan2(abs(sv @ a), sn))
        k = np.interp(th_t, IAM_ANG, IAM_T) * np.interp(th_l, IAM_ANG, IAM_L)
        f[i] = 1 - bs + bs * k
    return f


def sun_az_el(ts, lat=48.14, lon=11.58):
    """Sun azimuth (degrees from north, clockwise) and elevation per PVGIS
    time stamp (UTC, hh:10), simple solar geometry good to about 1°."""
    import datetime as _dt
    lr = np.radians(lat)
    az = np.zeros(len(ts)); el = np.zeros(len(ts))
    for i, s in enumerate(ts):
        t = _dt.datetime(int(s[0:4]), int(s[4:6]), int(s[6:8]), int(s[9:11]), int(s[11:13]))
        doy = t.timetuple().tm_yday
        g = 2 * np.pi / 365 * (doy - 1 + (t.hour + t.minute / 60 - 12) / 24)
        decl = 0.006918 - 0.399912 * np.cos(g) + 0.070257 * np.sin(g) - 0.006758 * np.cos(2 * g) + 0.000907 * np.sin(2 * g)
        eqt = 229.18 * (0.000075 + 0.001868 * np.cos(g) - 0.032077 * np.sin(g) - 0.014615 * np.cos(2 * g) - 0.040849 * np.sin(2 * g))
        ha = np.radians((t.hour * 60 + t.minute + eqt + 4 * lon) / 4 - 180)
        cz = np.sin(lr) * np.sin(decl) + np.cos(lr) * np.cos(decl) * np.cos(ha)
        el[i] = np.degrees(np.arcsin(np.clip(cz, -1, 1)))
        e = -np.cos(decl) * np.sin(ha)
        n = np.sin(decl) * np.cos(lr) - np.cos(decl) * np.cos(ha) * np.sin(lr)
        az[i] = (np.degrees(np.arctan2(e, n)) + 360) % 360
    return az, el


# Trees directly south of the house (owner), height fitted to the recorded
# pump hours of July-October 2026 (ARCHITECTURE 8.2): 30° above the horizon
# from south-east to south-west.
TREES = (30.0, 135.0, 225.0)


def shade_factor(ts, beam, trees=TREES):
    """Per-hour factor on G(i) for a horizon obstacle: while the sun is in the
    azimuth sector and below the obstacle's elevation, the beam part of the
    light is blocked and only the diffuse part reaches the tubes. The small
    loss of diffuse light from the sky the trees hide is ignored."""
    h, a1, a2 = trees
    az, el = sun_az_el(ts)
    blocked = (az >= a1) & (az <= a2) & (el > 0) & (el < h)
    f = np.ones(len(ts))
    f[blocked] = 1.0 - beam[blocked]
    return f, blocked


def load_pvgis(path):
    """Reads a PVGIS seriescalc CSV, with or without &components=1.

    Returns G(i), T2m, month, hour (UTC), the time stamps, and the beam
    share of G(i) per hour (None if the file has no components). With
    components, G(i) is the sum Gb(i) + Gd(i) + Gr(i).
    """
    g, ta, ts, beam = [], [], [], []
    cols = None
    with open(path) as f:
        for line in f:
            if line.startswith("time,"):
                cols = line.strip().split(",")
                continue
            if cols and line[:2] == "20" and ":" in line[:14]:
                p = dict(zip(cols, line.strip().split(",")))
                ts.append(p["time"])
                ta.append(float(p["T2m"]))
                if "Gb(i)" in p:
                    gb, gd, gr = float(p["Gb(i)"]), float(p["Gd(i)"]), float(p["Gr(i)"])
                    g.append(gb + gd + gr)
                    beam.append(gb / (gb + gd + gr) if gb + gd + gr > 0 else 0.0)
                else:
                    g.append(float(p["G(i)"]))
    months = np.array([int(s[4:6]) for s in ts]); hours = np.array([int(s[9:11]) for s in ts])
    return np.array(g), np.array(ta), months, hours, ts, (np.array(beam) if beam else None)


# Typical store-bottom temperature at 06:00 local per month (index = month).
# Jul-Nov: medians of the recorded data 2026; the other months are guesses.
MORNING = np.array([0, 21, 22, 30, 40, 50, 60, 68, 57, 58, 40, 21, 21], float)  # index = month

@numba.njit(cache=False)
def flow(pwm):
    i = int(pwm // 10.0)
    if i >= 10:
        return FLOW_TABLE[10]
    f = (pwm - 10.0 * i) / 10.0
    return FLOW_TABLE[i] * (1.0 - f) + FLOW_TABLE[i + 1] * f


@numba.njit(cache=False)
def run(g, ta, months, hours, dtset, fmax, ua_coil, c_col, pipe_len, out_month, don=5.0, doff=2.0, pmin=30.0,
        s1_bias=0.0, p0_factor=1.0, sink=0.0):
    # per-collector fit P = P0*G/1000 - k1*dT - k2*dT^2, k1=4.68 W/K, k2=0.0483 W/K²
    scale = 2.0 * 58.0 / 60.0
    p0, k1, k2 = p0_factor * 2037.0 * scale, 4.68 * scale, 0.0483 * scale
    c_pipe = (pipe_len * 0.20 * RHO_C) + pipe_len * 0.15 * 500.0
    ua_pipe = pipe_len * 0.22
    c_node = 400.0 * 4180.0
    tc = 10.0; tf = 20.0; tr = 20.0; tlo = 40.0; thi = 42.0
    on = False; pwm = 0.0; tick = 0.0
    run_s = 0.0
    n = g.shape[0]
    steps = int(3600 / DT)
    for h in range(n - 1):
        m = months[h]
        if hours[h] == 5:
            tlo = MORNING[m]; thi = tlo + 2.0
        for s in range(steps):
            f = s / steps
            G = g[h] * (1 - f) + g[h + 1] * f
            Ta = ta[h] * (1 - f) + ta[h + 1] * f
            tenv = 0.12 * Ta + 0.88 * 15.0
            d = tc - Ta
            q = p0 * G / 1000.0 - k1 * d - k2 * d * d
            # heat pipes are thermal diodes: once the absorber can't deliver,
            # only the manifold loses heat (1 W/K)
            if q < -1.0 * d:
                q = -1.0 * d
            # control (sensors: S1 = tc, S2 = tlo, S4 = tf, S5 = coil outlet)
            if on:
                w = flow(pwm) * fmax / FLOW_TABLE[10] / 60.0 * RHO_C
                tout = (tlo - sink) + (tf - (tlo - sink)) * np.exp(-ua_coil / w)
            else:
                w = 0.0
                tout = tr
            # What the control sees as S1 - S2: the BX the low-reading
            # sensor, CoSTOS the corrected one (s1_bias, above).
            d12 = tc + s1_bias - tlo
            if not on:
                if d12 >= don:
                    on = True; pwm = pmin; tick = 0.0
            else:
                if d12 <= doff and (tf - tout) <= doff:
                    on = False; pwm = 0.0
                else:
                    tick += DT
                    if tick >= 30.0:
                        tick = 0.0
                        # Dynamic ΔTset rules (ARCHITECTURE 8.2), selected by
                        # negative codes; a positive dtset is a fixed value.
                        ds = dtset
                        if dtset == -1.0:    # hot store (> 50 °C): 6 K, else 12 K
                            ds = 6.0 if tlo > 50.0 else 12.0
                        elif dtset == -2.0:  # hot store: 12 K, else 6 K
                            ds = 12.0 if tlo > 50.0 else 6.0
                        elif dtset == -3.0:  # strong sun (> 600 W/m²): 6 K, else 12 K
                            ds = 6.0 if G > 600.0 else 12.0
                        elif dtset == -4.0:  # strong sun: 12 K, else 6 K
                            ds = 12.0 if G > 600.0 else 6.0
                        if d12 > ds + 1.0 and pwm < 100.0:
                            pwm += 1.0
                        elif d12 < ds - 1.0 and pwm > pmin:
                            pwm -= 1.0
            if on:
                w = flow(pwm) * fmax / FLOW_TABLE[10] / 60.0 * RHO_C
                tout = (tlo - sink) + (tf - (tlo - sink)) * np.exp(-ua_coil / w)
                qcoil = w * (tf - tout)
                run_s += DT
            else:
                w = 0.0; qcoil = 0.0; tout = tr
            # nodes
            tc += DT * (q + w * (tr - tc)) / c_col
            tf += DT * (w * (tc - tf) - ua_pipe * (tf - tenv)) / c_pipe
            tr += DT * (w * (tout - tr) - ua_pipe * (tr - tenv)) / c_pipe
            tlo += DT * (qcoil - 2.5 * (tlo - 20.0) - 30.0 * (tlo - thi)) / c_node
            thi += DT * (-2.5 * (thi - 20.0) + 30.0 * (tlo - thi)) / c_node
            if tlo > thi:
                tm = 0.5 * (tlo + thi); tlo = tm; thi = tm
            if qcoil > 0:
                out_month[m, 0] += qcoil * DT / 3.6e6
            out_month[m, 1] += (DT / 3600.0) if on else 0.0
            # pump electricity, Yonos PARA iPWM roughly 3 W + 42 W*(pwm)^2
            if on:
                out_month[m, 3] += pwm * DT / 3600.0
                out_month[m, 2] += (3.0 + 42.0 * (pwm / 100.0) ** 2) * DT / 3.6e6
    return run_s


# The recording, July to November 2026 (ARCHITECTURE 8.1, 8.4): heat by the
# calibrated flow table (the store balance agrees within about 6 %), pump
# hours, mean PWM. November has 23 days of data.
RECORDED = {7: (325, 237, 30), 8: (179, 202, 27), 9: (218, 182, 30), 10: (91, 110, 32), 11: (23, 45, 31)}
RECORDED_DAYS = {7: 31, 8: 31, 9: 30, 10: 31, 11: 23}


def calibrated(g, ta, months, hours, ts, beam, trees=TREES):
    """G(i) with incidence angle and the trees, the input of every SW10 run."""
    return g * iam_factor(ts, beam_share=beam) * shade_factor(ts, beam, trees)[0]


def run_cal(gi, ta, months, hours, dtset, bx=False, don=5.0, doff=2.0, pmin=30.0, sink=None):
    """One run of the calibrated model over the four years, per year.

    bx: the BX's view of S1 (8 K low) instead of CoSTOS's corrected one."""
    out = np.zeros((13, 4))
    run(gi, ta, months, hours, dtset, 2.66, 650.0, C_COL, 25.0, out, don, doff, pmin,
        -S1_LOW if bx else 0.0, P0_FACTOR, SINK if sink is None else sink)
    return out / 4.0


def net_el(o, ref):
    """Net gain against ref in kWh of heat-pump electricity a year: the
    extra heat at COP 3.5 minus the extra pump electricity (as in 8.2)."""
    return (o[:, 0].sum() - ref[:, 0].sum()) / 3.5 - (o[:, 2].sum() - ref[:, 2].sum())


def main():
    g, ta, months, hours, ts, beam = load_pvgis(sys.argv[1])
    if len(sys.argv) > 2 and sys.argv[2] in ("check", "sw10"):
        if beam is None:
            sys.exit("SW10 needs a PVGIS file with &components=1")
    if len(sys.argv) > 2 and sys.argv[2] == "check":
        # The calibrated model with the BX's control (S1 8 K low, ΔTon 5,
        # ΔToff 2, 30 % minimum; its ΔTset isn't known, 10-14 K tried)
        # against the recording, per month. Weather: the 2020-2023 average,
        # not 2026's, so single months may differ by ±30 %.
        for h in (20.0, 25.0, 30.0):
            gi = calibrated(g, ta, months, hours, ts, beam, (h, 135.0, 225.0))
            for dts in (10.0, 12.0, 14.0):
                o = run_cal(gi, ta, months, hours, dts, bx=True)
                line = []
                for m, (heat, hrs, pwm) in RECORDED.items():
                    k = RECORDED_DAYS[m] / {7: 31, 8: 31, 9: 30, 10: 31, 11: 30}[m]
                    line.append(f"{o[m,0]*k:4.0f}/{heat:3d} kWh {o[m,1]*k:3.0f}/{hrs:3d} h {o[m,3]/max(o[m,1],1e-9):3.0f}/{pwm} %")
                tot = sum(o[m, 0] * RECORDED_DAYS[m] / {7: 31, 8: 31, 9: 30, 10: 31, 11: 30}[m] for m in RECORDED)
                hrs = sum(o[m, 1] * RECORDED_DAYS[m] / {7: 31, 8: 31, 9: 30, 10: 31, 11: 30}[m] for m in RECORDED)
                print(f"trees {h:2.0f}° BX dTset {dts:4.1f}: Jul-Nov {tot:4.0f}/836 kWh {hrs:4.0f}/776 h | "
                      + " | ".join(line), flush=True)
        return
    if len(sys.argv) > 2 and sys.argv[2] == "sw10":
        # Every sweep of 8.2 / 8.4 on the calibrated model, with CoSTOS's
        # corrected S1 (the reference settings' +8 K).
        gi = calibrated(g, ta, months, hours, ts, beam)
        ref = run_cal(gi, ta, months, hours, 10.0)
        print(f"reference (10 K, 30 %, on 5 / off 2): {ref[:,0].sum():5.0f} kWh/yr  pump {ref[:,1].sum():5.0f} h  "
              f"{ref[:,2].sum():5.1f} kWh_el  mean pwm {ref[:,3].sum()/ref[:,1].sum():4.1f}  per month "
              + " ".join(f"{ref[m,0]:4.0f}" for m in range(1, 13)), flush=True)
        print("ΔTset:")
        for d in (4, 6, 8, 10, 12, 14, 16):
            o = run_cal(gi, ta, months, hours, float(d))
            print(f"  {d:2d} K: {o[:,0].sum():5.0f} kWh/yr  pump {o[:,1].sum():5.0f} h  {o[:,2].sum():5.1f} kWh_el"
                  f"  mean pwm {o[:,3].sum()/o[:,1].sum():4.1f}  net vs 10 K {net_el(o, ref):+5.1f} kWh el", flush=True)
        print("minimum speed (ΔTset 10 K):")
        for p in (20.0, 30.0, 40.0, 50.0, 60.0):
            o = run_cal(gi, ta, months, hours, 10.0, pmin=p)
            print(f"  {p:3.0f} %: {o[:,0].sum():5.0f} kWh/yr  pump {o[:,1].sum():5.0f} h  {o[:,2].sum():5.1f} kWh_el"
                  f"  net vs 30 % {net_el(o, ref):+5.1f} kWh el", flush=True)
        print("ΔTset × minimum speed, net vs 10 K / 30 % in kWh el (pump electricity a year):")
        print("          " + "".join(f"{p:>8.0f} %" for p in (30.0, 40.0, 50.0, 60.0)))
        for d in (4.0, 6.0, 8.0, 10.0, 12.0):
            cells = []
            for p in (30.0, 40.0, 50.0, 60.0):
                o = run_cal(gi, ta, months, hours, d, pmin=p)
                cells.append(f"{net_el(o, ref):+6.1f}/{o[:,2].sum():4.0f}")
            print(f"  {d:4.0f} K " + " ".join(cells), flush=True)
        print("ΔTon / ΔToff (ΔTset 10 K):")
        for don, doff in [(3, 1), (4, 1.5), (5, 2), (6, 3), (8, 4)]:
            o = run_cal(gi, ta, months, hours, 10.0, don=float(don), doff=float(doff))
            print(f"  on {don} off {doff}: {o[:,0].sum():5.0f} kWh/yr  pump {o[:,1].sum():5.0f} h  starts n/a  "
                  f"net vs 5/2 {net_el(o, ref):+5.1f} kWh el", flush=True)
        print("how much the coil's colder surroundings matter (ΔTset 6 / 10 / 14 K, minimum 30 / 50 %):")
        for sink in (0.0, 7.0, 11.0):
            r10 = run_cal(gi, ta, months, hours, 10.0, sink=sink)
            row = []
            for d, p in ((6.0, 30.0), (14.0, 30.0), (10.0, 50.0)):
                o = run_cal(gi, ta, months, hours, d, pmin=p, sink=sink)
                row.append(f"{d:2.0f} K/{p:2.0f} %: {net_el(o, r10):+5.1f}")
            print(f"  coil {sink:4.1f} K below S2: 10 K/30 % {r10[:,0].sum():5.0f} kWh/yr; vs it " + "  ".join(row), flush=True)
        return
    if len(sys.argv) > 2 and sys.argv[2] == "trees":
        # Fit of the tree height to the recorded pump hours (needs components).
        if beam is None:
            sys.exit("the trees mode needs a PVGIS file with &components=1")
        rec = {7: 242, 8: 201, 9: 186, 10: 112}
        gi = g * iam_factor(ts, beam_share=beam)
        for h in (0.0, 15.0, 20.0, 25.0, 30.0, 35.0):
            f, _ = shade_factor(ts, beam, (h, 135.0, 225.0))
            out = np.zeros((13, 4))
            run(gi * f, ta, months, hours, 10.0, 2.66, 650.0, 15000.0, 25.0, out)
            out /= 4.0
            err = np.mean([abs(out[m, 1] - r) / r for m, r in rec.items()])
            print(f"trees {h:4.0f}°: {out[:,0].sum():6.0f} kWh/yr  pump hours Jul-Nov "
                  + " ".join(f"{out[m,1]:4.0f}" for m in range(7, 12))
                  + f"  mean |error| Jul-Oct {err*100:4.1f} %  (recorded 242 201 186 112)")
        return
    if len(sys.argv) > 2 and sys.argv[2] == "dynamic":
        # Dynamic ΔTset against a fixed 10 K, with incidence angle and trees.
        if beam is None:
            sys.exit("the dynamic mode needs a PVGIS file with &components=1")
        gi = g * iam_factor(ts, beam_share=beam) * shade_factor(ts, beam)[0]
        res = {}
        for code, name in [(10.0, "fixed 10 K"), (-1.0, "hot store > 50 °C: 6 K, else 12 K"),
                           (-2.0, "hot store: 12 K, else 6 K"), (-3.0, "strong sun > 600 W/m²: 6 K, else 12 K"),
                           (-4.0, "strong sun: 12 K, else 6 K")]:
            out = np.zeros((13, 4))
            run(gi, ta, months, hours, code, 2.66, 650.0, 15000.0, 25.0, out)
            res[name] = out / 4.0
        ref = res["fixed 10 K"]
        for name, o in res.items():
            net = (o[:, 0].sum() - ref[:, 0].sum()) / 3.5 - (o[:, 2].sum() - ref[:, 2].sum())
            print(f"{name:40s} {o[:,0].sum():6.0f} kWh/yr  {o[:,2].sum():5.1f} kWh_el  net vs 10 K {net:+5.1f} kWh el")
        # Upper bound of a month-by-month ΔTset.
        fixed = {}
        for d in (4, 6, 8, 10, 12, 14, 16):
            out = np.zeros((13, 4))
            run(gi, ta, months, hours, float(d), 2.66, 650.0, 15000.0, 25.0, out)
            fixed[d] = out / 4.0
        best = 0.0
        for m in range(1, 13):
            best += max((fixed[d][m, 0] - fixed[10][m, 0]) / 3.5 - (fixed[d][m, 2] - fixed[10][m, 2]) for d in fixed)
        print(f"best possible ΔTset per month: net vs 10 K {best:+.1f} kWh el/year")
        return
    if len(sys.argv) > 2 and sys.argv[2] == "minspeed":
        # Minimum pump speed (start value and lower limit of the speed control).
        for pmin in (15.0, 20.0, 30.0, 40.0, 50.0, 60.0):
            for dts in (8.0, 10.0, 12.0):
                out = np.zeros((13, 4))
                run(g, ta, months, hours, dts, 2.66, 650.0, 15000.0, 25.0, out, 5.0, 2.0, pmin)
                out /= 4.0
                print(f"min {pmin:4.0f} % dTset {dts:4.1f}: {out[:,0].sum():6.0f} kWh/yr  pump {out[:,1].sum():5.0f} h"
                      f"  {out[:,2].sum():5.1f} kWh_el  mean pwm {out[:,3].sum()/out[:,1].sum():4.1f}")
        return
    if len(sys.argv) > 2 and sys.argv[2] == "iam":
        shares = [("none", 0.0), ("assumed 50 %", 0.5), ("assumed 80 %", 0.8)]
        if beam is not None:
            shares.append(("from PVGIS components", beam))
        for name, share in shares:
            gi = g * iam_factor(ts, beam_share=share)
            for dts in (6.0, 8.0, 10.0):
                out = np.zeros((13, 4))
                run(gi, ta, months, hours, dts, 2.66, 650.0, 15000.0, 25.0, out)
                out /= 4.0
                print(f"beam share {name:22s} dTset {dts:4.1f}: {out[:,0].sum():6.0f} kWh/yr  {out[:,2].sum():5.1f} kWh_el")
        return
    years = 4.0
    cases = [("base", 2.66, 650.0, 15000.0, 25.0), ("flow -40 %", 1.6, 650.0, 15000.0, 25.0),
             ("flow +50 %", 4.0, 650.0, 15000.0, 25.0), ("coil UA 400", 2.66, 400.0, 15000.0, 25.0),
             ("coil UA 1000", 2.66, 1000.0, 15000.0, 25.0), ("pipes 15 m", 2.66, 650.0, 15000.0, 15.0)]
    if len(sys.argv) > 2 and sys.argv[2] == "onoff":
        for don, doff in [(3, 1), (4, 1.5), (5, 2), (6, 3), (8, 4)]:
            out = np.zeros((13, 4))
            run(g, ta, months, hours, 8.0, 2.66, 650.0, 15000.0, 25.0, out, float(don), float(doff))
            out /= years
            print(f"on {don} off {doff}: {out[:,0].sum():6.0f} kWh/yr  pump {out[:,1].sum():5.0f} h  {out[:,2].sum():5.1f} kWh_el")
        return
    if len(sys.argv) > 2:
        cases = cases[:1]
    sets = [4, 6, 8, 10, 12, 14, 16]
    rows = []
    for name, fmax, ua, cc, pl in cases:
        for s in sets:
            out = np.zeros((13, 4))
            run(g, ta, months, hours, float(s), fmax, ua, cc, pl, out)
            out /= years
            rows.append((name, s, out.copy()))
            print(f"{name:20s} dTset {s:2d}: {out[:,0].sum():7.0f} kWh/yr  pump {out[:,1].sum():6.0f} h  {out[:,2].sum():5.1f} kWh_el  "
                  + " ".join(f"{out[mm,0]:5.0f}" for mm in range(1, 13)) + f"  mean pwm {out[:,3].sum()/out[:,1].sum():4.1f}  h Jul-Nov " + " ".join(f"{out[mm,1]:4.0f}" for mm in range(7,12)), flush=True)

if __name__ == "__main__":
    main()
