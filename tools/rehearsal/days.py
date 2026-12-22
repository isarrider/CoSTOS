#!/usr/bin/env python3
"""Shadow-mode rehearsal, part 2 (ARCHITECTURE 8.11): the recorded BX
days through the real daemon in shadow mode, against the stand-in for
vbus2influx, with the daemon's clock sped up from outside.

    cargo build --release -p costosd -p costos-replay
    python3 tools/rehearsal/days.py              # about 40 min at 40x

`costosd` runs shadow mode in real time only, on purpose: nothing in it
knows it is a test. `faketime` (package faketime) gives the process a
clock that starts at the recording's first second and runs SPEED times as
fast, so a day takes 24 h / SPEED. The stand-in uses the same clock.

Each day runs twice: with S1's offset set to 0 (the like-for-like
comparison, which must agree with `costos-replay`'s result for the day)
and with the reference settings (+8 K on S1), what the owner will see.

A day passes when nothing in its log needs an explanation, judged by the
same script the owner uses on the real log (tools/shadow/evaluate.py: no
🔴, so no false alarm, no inhibit and no unexplained difference), and when
CoSTOS without the offset agrees with the BX for at least AGREE % of it.
So the weekly run (.github/workflows/rehearsal.yml) also notices when the
log's wording and the evaluation script drift apart.
"""

import argparse
import glob
import json
import multiprocessing
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from bisect import bisect_right

sys.path.insert(0, os.path.dirname(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(__file__), "../shadow"))
import evaluate  # noqa: E402
from fakevbus import FakeVbus, load  # noqa: E402

# Without S1's offset the seven days agree for 99.5 to 100.0 % (8.11).
AGREE = 99.0


def settings(state, change):
    """Edits the newest settings revision in place (before the start)."""
    p = sorted(glob.glob(state + "/settings/rev-*.json"))[-1]
    with open(p) as f:
        d = json.load(f)
    change(d.get("settings", d))
    with open(p, "w") as f:
        json.dump(d, f, indent=2)


class Run:
    def __init__(self, a, path, offset, port):
        self.name = os.path.basename(path)[:-4] + ("" if offset else "-no-offset")
        self.rows = load(path)
        self.times = [r[0] for r in self.rows]
        self.t0, self.speed, self.real0 = self.times[0], a.speed, None
        self.fake = FakeVbus(port, self.clock, self.value)
        self.fake.start()
        out = a.out
        state = f"{out}/state-{self.name}"
        os.makedirs(state)
        subprocess.run([a.costosd, "--state-dir", state, "--sim", "--seconds", "1",
                        "--no-watchdog-test"], capture_output=True, check=True)

        def change(s):
            s["installation"]["web"] = f"127.0.0.1:{port + 1000}"
            if not offset:
                s["offsets"]["collector_k"] = 0.0
        settings(state, change)
        self.log = f"{out}/{self.name}.log"
        # The library directly, not the `faketime` command: that one stays
        # in between and swallows the SIGTERM at the end.
        lib = "/usr/lib/x86_64-linux-gnu/faketime/libfaketimeMT.so.1"
        stamp = time.strftime("%Y-%m-%d %H:%M:%S", time.gmtime(self.t0))
        env = dict(os.environ, TZ="UTC", LD_PRELOAD=lib, FAKETIME=f"@{stamp} x{a.speed}")
        self.p = subprocess.Popen(
            [a.costosd, "--state-dir", state,
             "--shadow", f"http://127.0.0.1:{port}/", "--status-every", "3600"],
            stdout=open(self.log, "w"), stderr=subprocess.STDOUT, env=env)

    def clock(self):
        # Starts with the first request, so both clocks agree.
        if self.real0 is None:
            self.real0 = time.monotonic()
        return self.t0 + (time.monotonic() - self.real0) * self.speed

    def value(self, t):
        _, s, relay, pwm = self.rows[max(0, bisect_right(self.times, t) - 1)]
        return s, relay, pwm

    def done(self):
        return self.p.poll() is not None or (self.real0 and self.clock() >= self.times[-1])


def one(a, path, offset, port, q):
    """One day in a process of its own: start, wait for the end of the
    recording, stop with SIGTERM, read the totals from the log."""
    r = Run(a, path, bool(offset), port)
    t0 = time.time()
    while not r.done() and not (a.minutes and time.time() - t0 > a.minutes * 60):
        time.sleep(0.2)
    early = r.p.poll()
    r.p.send_signal(signal.SIGTERM)
    # Under libfaketime the web server's runtime never ends (its epoll
    # wait; without the library costosd exits in 1 s, checked by
    # faults.py), so the "end:" line after everything is saved counts, and
    # the process is ended by force.
    for _ in range(100):
        text = open(r.log).read()
        if "\nend: " in text:
            break
        time.sleep(0.2)
    r.p.kill()
    r.p.wait()
    whole = re.findall(r"shadow, whole run: (.*)", text)
    good = early is None and "\nend: " in text and bool(whole)
    # Judged as the owner's log will be. A shortened run (--minutes) has
    # nothing to say about the day's agreement.
    log = evaluate.Log()
    log.feed(text.splitlines())
    _, worst, *_ = evaluate.judge(log)
    why = f"{worst[evaluate.BAD]} thing(s) to explain" if worst[evaluate.BAD] else ""
    if not log.starts:
        why = "no shadow mode found in the log"
    if whole and not offset and not a.minutes:
        agree = float(re.search(r"agree ([\d.]+) %", whole[-1])[1])
        if agree < AGREE:
            why += f" agrees for less than {AGREE} %"
    good = good and not why
    q.put((r.name, good, f"{r.name:22} {'ok' if good else 'FAILED'}  "
           f"{r.fake.requests} requests {why}\n    {whole[-1] if whole else 'NO TOTALS'}"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--speed", type=int, default=40)
    ap.add_argument("--costosd", default="target/release/costosd")
    ap.add_argument("--replay", default="target/release/costos-replay")
    ap.add_argument("--out", default="tools/rehearsal/out/days")
    ap.add_argument("--minutes", type=float, help="stop after this real time (a quick look)")
    ap.add_argument("files", nargs="*", default=sorted(glob.glob("tests/replay/*.csv")))
    a = ap.parse_args()
    shutil.rmtree(a.out, ignore_errors=True)
    os.makedirs(a.out)
    # A process per run: the stand-ins answer within milliseconds then (at
    # 40x the daemon's 0.8 s timeout is 20 ms of real time).
    q = multiprocessing.Queue()
    jobs = [(f, off, 21000 + 2 * i + off) for i, f in enumerate(a.files) for off in (0, 1)]
    ps = [multiprocessing.Process(target=one, args=(a, *j, q)) for j in jobs]
    for p in ps:
        p.start()
    results = sorted(q.get() for _ in ps)
    ok = all(good for _, good, _ in results)
    for _, _, text in results:
        print(text)
    for f in a.files:
        out = subprocess.run([a.replay, f], capture_output=True, text=True).stdout
        print("replay " + "\n    ".join(x.strip() for x in out.splitlines()[:2]))
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
