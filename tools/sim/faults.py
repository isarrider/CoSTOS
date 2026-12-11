#!/usr/bin/env python3
"""Single-fault simulation of the pump signal path (HAT-development 10).

Every part of the voltage doubler (D25) and the H3 driver chain with the
watchdog switch Q5 (D22, D24), the TVS D4 and the readback divider is
made to fail, one at a time, open and short. For each fault three cases
run in ngspice, the cases that matter for a solar (PWM2) pump:

  run   PWM 50 % at 500 Hz, watchdog on   -> the pump must follow the PWM
  stop  PWM 0 %,             watchdog on  -> the pump must stop
  wd    PWM 50 %,            watchdog off -> the pump must stop (Q5 gates)

At the pump terminal (a normal pump: 2.2 kΩ and an LED, like its
optocoupler) the high and low level decide what the pump sees: above
PUMP_HIGH volts a high, below PUMP_LOW a low, between: undefined. A
PWM2 pump stops on a low or no signal and runs faster with more duty, so
a terminal held high means full speed.

The readback (R31/R32 to GPIO 6) is judged with the Pi's input levels
(high above GPIO_HIGH, low below GPIO_LOW): CoSTOS compares it with the
command every second (pwm readback) and at every watchdog test, so a
fault that changes it is found.

Usage: python3 tools/sim/faults.py [--md] [--h3 | --revb] [--gated] [--threshold]
(needs ngspice; about 4 min on two cores).

With no circuit flag it runs **rev B as ordered** (11 Dec 2026, D35):
Gemini's class-B output stage with D33's watchdog-switched supply
(Q25/Q26/R62/R63, here QW1/QW2/RW1/RW2), R31 = 10 kΩ, +V_DRV 9.17 V.
The other modes reproduce the tables of HAT-development 10:
  --h3         the design these docs described before rev B (doubler,
               H3 chain), 10.1; with --gated / --threshold D33's
               proposals for it, 10.3
  --revb       rev B as uploaded on 2 Dec (R31 22 kΩ, ungated, 7.43 V),
               10.4; with --gated / --threshold the variants there
"""

import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))

# Thresholds.
PUMP_HIGH = 4.0   # V: the pump's input needs a high of at least about 4 V
PUMP_LOW = 1.0    # V: a low below this is a sure low (stop)
GPIO_HIGH = 2.0   # V: Pi input high (3.3 V CMOS, about 0.6 x VDD)
GPIO_LOW = 0.8    # V: Pi input low

# The circuit as on the board (HAT-1wire 4.1, 4.7; designators in
# brackets where the simulation name differs). One element per line, so
# a fault can replace one line. Nodes: vin = the Pi's 5 V (through 0.1 Ω),
# vdrv = +V_DRV, pwm = GPIO 18, wd = WD_OK, term = the pump terminal,
# rb = GPIO 6.
PARTS = """
* doubler (D25): astable Q15/Q16, follower Q17/Q18, D21/D22, C20-C23
R54 vin c1 1k
R55 vin c2 1k
R56 vin b1 10k
R57 vin b2 10k
C20 c1 b2 4.7n
C21 c2 b1 4.7n
Q15 c1 b1 0 Q3904
Q16 c2 b2 0 Q3904
Q17 vin c2 sw Q3904
Q18 0 c2 sw Q3906
C22 sw a 2.2u
D21 vin a D4148
D22 a vdrv D4148
C23 vdrv 0 10u
* H3 chain (D22) with the watchdog switch Q5 (D24) in series with Q4
R7 pwm 0 100k
R33 pwm b4 10k
Q4 n4 b4 e4 Q3904
MQ5 e4 wd 0 0 NAO3400
R35 poff n4 2.7k
R36 vdrv poff 2.2k
Q6 c6 poff vdrv Q3906
R9 c6 term 100
R37 n4 b7 47k
Q7 term b7 0 Q3904
R38 term 0 10k
D4 0 term DTVS
* readback to GPIO 6
R31 term rb 12k
R32 rb 0 8.2k
"""

# Proposal D33 (--gated): the driver's supply switched by the watchdog,
# like the relay supply (Q13, 4.5): a P-MOSFET between +V_DRV and Q6's
# emitter (vdg), its gate pulled up to +V_DRV and pulled down by an
# N-MOSFET on WD_OK. Then a shorted Q6 or Q4 still ends in "stop" once
# the watchdog is off. Designators are placeholders (Q19, Q20, R58, R59).
GATED = """
* D33: watchdog-switched driver supply
MQ19 vdg g19 vdrv vdrv PAO3401
R58 vdrv g19 100k
MQ20 g19 wdb 0 0 NAO3400
R59 wd wdb 1k
"""

# Gemini's rev B board as uploaded on 2 Dec 2026 (branch
# CoSTOS_Hats_2026_12_02_v2, its spice/CoSTOS_HAT_RevB_Full_Sim.cir,
# subsystem 05): a class-B output stage instead of H3. The driver supply
# is an ideal 7.43 V here (its LM393 charge pump is not part of the fault
# list). Node names as ours: pwm = GPIO 18, wd = WD_OK, term = J2 PWM,
# rb = GPIO 6, vdrv = +V_DRV.
PARTS_REVB = """
Vdrv vdrvs 0 7.43
Rdrv vdrvs vdrv 0.5
V33 v33 0 3.3
R33 pwm q4_b 10k
Q4 q4_c q4_b q4_e MMBT3904
MQ5 q4_e wd 0 0 QAO3400A
R35 q4_c q8_b 4.7k
R36 vdrv q8_b 4.7k
Q8 ndrv q8_b vdrv S8550
R37 ndrv 0 2.2k
Q6 vdrv ndrv p_in MMBT3904
Q7 0 ndrv p_in S8550
D4a p_in vdrv D1N4148W
D4b 0 p_in D1N4148W
R9A p_in p_mid 100
R9B p_mid term 100
R38 term 0 4.7k
R31 term rb 22k
R32 rb 0 10k
D18 rb v33 D1N4148W
"""
REVB_MODELS = """
.model MMBT3904 NPN(IS=6.734f BF=220 VAF=74 IKF=0.066 CJE=4.5p CJC=3.6p TF=300p TR=200n)
.model S8550    PNP(IS=5.0f   BF=160 VAF=25 IKF=0.500 CJE=18p  CJC=12p  TF=800p TR=300n)
.model D1N4148W D(IS=2.52n RS=0.568 N=1.752 BV=100 IBV=100u CJO=4p TT=6n)
.model QAO3400A NMOS(LEVEL=1 VTO=1.05 KP=18.0 RD=0.018 RS=0.015)
.model QAO3401A PMOS(LEVEL=1 VTO=-0.95 KP=14.0 RD=0.025 RS=0.020)
"""
# D33 on rev B: the same watchdog-switched supply, in front of Q8, R36,
# Q6 and D4a (QW1/QW2/RW1/RW2: placeholders, Gemini's Q19/Q20/R58/R59
# are taken).
GATED_REVB = """
MQW1 vdg gw vdrv vdrv QAO3401A
RW1 vdrv gw 100k
MQW2 gw wdb 0 0 QAO3400A
RW2 wd wdb 1k
"""
THRESHOLD_REVB = """
RT1 term bt 22k
RT2 bt 0 10k
QT bt_c bt 0 MMBT3904
RT3 v33 bt_c 10k
Rrb bt_c rb 1
"""

# How each kind of part fails.
OPEN, SHORT = "open", "short"


def faulted(line, mode):
    """The netlist line(s) for one failed part."""
    f = line.split()
    name, kind = f[0], f[0][0].upper()
    if mode == OPEN:
        if kind in "RC" or kind == "D":
            # Open: the part is gone (a resistor of 1 GΩ keeps the node
            # defined for the solver).
            return f"R_{name}_open {f[1]} {f[2]} 1G"
        if kind in "QM":
            # A transistor open: no collector/drain current (the
            # junctions gone too); 1 GΩ keeps the nodes defined.
            return f"R_{name}_open {f[1]} {f[3]} 1G"
    # Short: the part's main path shorted (R, C, D: its two pins; Q: C-E,
    # MOSFET: D-S), the rest of the part kept.
    if kind in "RCD":
        return f"R_{name}_short {f[1]} {f[2]} 0.1"
    if kind in "QM":
        ce = (f[1], f[3])  # collector-emitter / drain-source
        return line + f"\nR_{name}_short {ce[0]} {ce[1]} 0.1"
    raise ValueError(line)


CASES = {
    # name: (PWM source, watchdog gate source)
    "run": ("PULSE(0 3.3 0 100n 100n 1m 2m)", "3.0"),
    "stop": ("0", "3.0"),
    "wd": ("PULSE(0 3.3 0 100n 100n 1m 2m)", "0"),
}


# Proposal D33 part 2 (--threshold): the readback through an NPN with a
# threshold of about 2 V instead of the R31/R32 divider. The terminal
# drives the base through R31 (22 kΩ) with R32 (10 kΩ) to GND: the NPN
# conducts above 0.65 V x 32/10 ≈ 2.1 V and pulls GPIO 6 low against a
# 10 kΩ pull-up to 3.3 V (R60, placeholder). The line is inverted:
# low = terminal high; `readback` turns it back.
THRESHOLD = """
* D33: readback with a threshold (inverted at the GPIO)
R31 term b21 22k
R32 b21 0 10k
Q21 rb b21 0 Q3904
R60 v33 rb 10k
V33 v33 0 3.3
"""


def netlist(parts, case):
    pwm, wd = CASES[case]
    if REVB_MODE:
        return f"""* fault case, rev B
{REVB_MODELS}
Vp pwm 0 {pwm}
Vw wd 0 {wd}
{parts}
Rp term pin 2.2k
Dp pin 0 DLED
.model DLED D(Is=1e-18 N=2 Rs=5)
.tran 2u 8m 0 2u uic
.measure tran th AVG v(term) from=6.2m to=6.9m
.measure tran tl AVG v(term) from=7.2m to=7.9m
.measure tran rh AVG v(rb) from=6.2m to=6.9m
.measure tran rl AVG v(rb) from=7.2m to=7.9m
.measure tran vd AVG v(vdrv) from=6m to=8m
.end
"""
    return f"""* fault case
.include {HERE}/models.inc
.model NAO3400 NMOS(Level=1 Vto=1.05 Kp=20 Lambda=0.01)
.model PAO3401 PMOS(Level=1 Vto=-0.9 Kp=10 Lambda=0.01)
Vs vs 0 5.0
Rs vs vin 0.1
Vp pwm 0 {pwm}
Vw wd 0 {wd}
{parts}
Rp term pin 2.2k
Dp pin 0 DLED
.tran 2u 60m 0 2u uic
.measure tran th AVG v(term) from=50.2m to=50.9m
.measure tran tl AVG v(term) from=51.2m to=51.9m
.measure tran rh AVG v(rb) from=50.2m to=50.9m
.measure tran rl AVG v(rb) from=51.2m to=51.9m
.measure tran vd AVG v(vdrv) from=50m to=52m
.end
"""


def run(parts, case):
    with tempfile.NamedTemporaryFile("w", suffix=".cir", delete=False) as f:
        f.write(netlist(parts, case))
        path = f.name
    try:
        out = subprocess.run(["ngspice", "-b", path], capture_output=True,
                             text=True, timeout=120).stdout
    finally:
        os.unlink(path)
    vals = {}
    for k in ("th", "tl", "rh", "rl", "vd"):
        m = re.search(rf"^{k}\s*=\s*([-+0-9.eE]+)", out, re.M)
        vals[k] = float(m.group(1)) if m else float("nan")
    return vals


def level(v, hi, lo):
    if v != v:  # NaN: the simulation failed
        return "?"
    return "H" if v >= hi else "L" if v <= lo else "~"


def pump_sees(v):
    """What the pump makes of the terminal: 'follows', 'stop', 'full',
    or 'unsure' (a level between low and high)."""
    hi, lo = level(v["th"], PUMP_HIGH, PUMP_LOW), level(v["tl"], PUMP_HIGH, PUMP_LOW)
    if (hi, lo) == ("H", "L"):
        return "follows"
    if (hi, lo) == ("L", "L"):
        return "stop"
    if (hi, lo) == ("H", "H"):
        return "full"
    return "unsure"


def readback(v):
    got = level(v["rh"], GPIO_HIGH, GPIO_LOW) + level(v["rl"], GPIO_HIGH, GPIO_LOW)
    if THRESHOLD_MODE:
        # Inverted line: the software reads "high" when the pin is low.
        got = got.translate(str.maketrans("HL", "LH"))
    return got


# What CoSTOS's checks expect from the readback in each case (high
# half, low half): run toggles, stop and the watchdog test stay low.
EXPECT = {"run": "HL", "stop": "LL", "wd": "LL"}


def differs(got, want):
    """A definite difference: a sure high where a low is expected or the
    other way round. A level between (~) is not counted: the Pi may read
    it either way."""
    return any(g != w and g in "HL" for g, w in zip(got, want))


def judge(name, mode, res):
    """Ratings and the words for one fault.

    Two ratings: **today** (a readback mismatch is logged, nothing more)
    and **with the trip** (proposal: a readback that is high while 0 %
    is commanded, or never matches, makes CoSTOS stop the heartbeat for
    good, so the watchdog switches the outputs off; latched alarm). The
    trip helps exactly when the fault is found and the watchdog-off case
    ends in "stop".
    """
    run_, stop, wd = (pump_sees(res[c]) for c in ("run", "stop", "wd"))
    found = [c for c in CASES if differs(readback(res[c]), EXPECT[c])]
    unsure = [c for c in CASES if c not in found and readback(res[c]) != EXPECT[c]]
    words = {"run": "PWM readback", "stop": "readback at 0 %", "wd": "watchdog test"}
    det = ("found: " + ", ".join(words[c] for c in found)) if found else "not seen by the readback"
    if unsure:
        det += " (uncertain: " + ", ".join(words[c] for c in unsure) + ")"
    if stop != "stop":
        # Runs while CoSTOS commands 0 %: at night, against the store.
        what = "pump runs although 0 % is commanded" + (
            "; the watchdog stops it" if wd == "stop" else ", the watchdog can't stop it")
        today = "🔴"
        trip = "🟡" if (found and wd == "stop") else "🔴"
    elif wd != "stop":
        # Normal operation fine, one protection layer gone.
        what = "the watchdog no longer stops the pump (one layer lost)"
        today = trip = "🟡" if "wd" in found else "🔴"
    elif run_ != "follows":
        what = {"stop": "pump can't run (no yield)",
                "full": "pump at full speed",
                "unsure": "pump signal weak (about 3.6 V): runs weakly or not"}[run_]
        today = trip = "🟡"
    else:
        what = "no effect"
        today = trip = "🟢"
    return today, trip, what, det, (run_, stop, wd)


H3_MODE = "--h3" in sys.argv
# The default (neither --h3 nor --revb): rev B as ordered, which is the
# 2 Dec rev B with D33 applied (gated supply, R31 10 kΩ) and Gemini's
# simulated +V_DRV of 9.17 V.
ORDERED_MODE = not H3_MODE and "--revb" not in sys.argv
REVB_MODE = "--revb" in sys.argv or ORDERED_MODE
GATED_MODE = "--gated" in sys.argv or ORDERED_MODE
THRESHOLD_MODE = "--threshold" in sys.argv


def main():
    md = "--md" in sys.argv
    text = PARTS
    if REVB_MODE:
        text = PARTS_REVB
        if ORDERED_MODE:
            # The values of the 11 Dec upload: R31 10 kΩ (D33) and the
            # charge pump's running voltage (Gemini's deck: 9.17 V).
            text = re.sub(r"^(R31 term rb )22k", r"\g<1>10k", text, flags=re.M)
            text = re.sub(r"^(Vdrv vdrvs 0 )7\.43", r"\g<1>9.17", text, flags=re.M)
            assert "R31 term rb 10k" in text and "Vdrv vdrvs 0 9.17" in text
        if GATED_MODE:
            for pat in (r"^(R36 )vdrv", r"^(Q8 ndrv q8_b )vdrv", r"^(Q6 )vdrv", r"^(D4a p_in )vdrv"):
                text = re.sub(pat, r"\1vdg", text, flags=re.M)
            text += GATED_REVB
        if THRESHOLD_MODE:
            text = re.sub(r"^(R31|R32|D18) .*\n", "", text, flags=re.M) + THRESHOLD_REVB
    elif GATED_MODE:
        # Q6's emitter and R36 hang on the switched supply (before the
        # faults are put in, so a shorted Q6 shorts to the switched node).
        text = re.sub(r"^(R36 )vdrv", r"\1vdg", text, flags=re.M)
        text = re.sub(r"^(Q6 c6 poff )vdrv", r"\1vdg", text, flags=re.M)
        text += GATED
    if THRESHOLD_MODE and not REVB_MODE:
        text = re.sub(r"^R3[12] .*\n", "", text, flags=re.M) + THRESHOLD
    lines = [l for l in text.strip().splitlines() if l and not l.startswith("*")]
    # Supplies (V...) are the Pi's, not parts of the board: never failed.
    # Rdrv and Rrb are the model's own links (the supply's source
    # resistance, a wire), not parts.
    parts_idx = [i for i, l in enumerate(lines)
                 if not l.startswith("V") and l.split()[0] not in ("Rdrv", "Rrb")]
    jobs = [("none", None, None)]
    for i in parts_idx:
        l = lines[i]
        for mode in (OPEN, SHORT):
            # MQ5: ngspice wants MOSFETs named M...; the board calls it Q5.
            jobs.append((l.split()[0].removeprefix("M"), mode, i))

    def sim(job):
        name, mode, i = job
        ls = list(lines)
        if i is not None:
            ls[i] = faulted(lines[i], mode)
        parts = "\n".join(ls)
        return job, {c: run(parts, c) for c in CASES}

    with ThreadPoolExecutor(max_workers=os.cpu_count() or 4) as ex:
        results = list(ex.map(sim, jobs))

    if md:
        print("| Part | Fault | +V_DRV | Pump sees: run / 0 % / watchdog off | Outcome | Readback | Today | With the trip |")
        print("|---|---|---|---|---|---|---|---|")
    for (name, mode, _), res in results:
        today, trip, what, det, seen = judge(name, mode, res)
        vd = res["run"]["vd"]
        if md:
            print(f"| {name} | {mode or '-'} | {vd:.1f} V | {' / '.join(seen)} | {what} | {det} | {today} | {trip} |")
        else:
            print(f"{name:5} {mode or '-':5} vdrv={vd:5.2f} term(run)={res['run']['th']:.2f}/{res['run']['tl']:.2f} "
                  f"stop={res['stop']['th']:.2f}/{res['stop']['tl']:.2f} wd={res['wd']['th']:.2f} "
                  f"rb={readback(res['run'])}/{readback(res['stop'])}/{readback(res['wd'])} "
                  f"{today}{trip} {what}; {det}")


if __name__ == "__main__":
    main()
