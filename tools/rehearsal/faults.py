#!/usr/bin/env python3
"""Shadow-mode rehearsal, part 1 (ARCHITECTURE 8.11): the Docker image,
started as the README says, beside a stand-in for vbus2influx that goes
wrong in every way a real one (or the network, or the VBus) can.

    python3 tools/rehearsal/faults.py --image ghcr.io/isarrider/costos

Needs Docker, root (it kills the container's process from outside) and
ports 8080 and 11110 free. Real time, about 20 min (after each fault the
pump waits out its minimum off time, 1 min); `--quick` takes one fault
instead of 17 and leaves out the taken port, 1 to 3 min: the check of
every new image on a real ARM machine (.github/workflows/docker.yml).

The stand-in sends one midday value of a recording on which the pump runs,
so every fault must show twice: the sensor's fault on /api/status, and the
pump going to 0 %. After each fault the values must be back within seconds
and nothing may have held up the control second (t_ms never jumps by more
than 2.5 s while the daemon runs).
"""

import argparse
import json
import os
import signal
import socket
import struct
import subprocess
import sys
import threading
import time
import urllib.request

sys.path.insert(0, os.path.dirname(__file__))
from fakevbus import FakeVbus, load  # noqa: E402

NAME, VOLUME = "costos-rehearsal", "costos-rehearsal"

# What goes wrong → the fault S1 and S2 must show (None: a normal value).
CASES = [
    # mode, seconds, S1, S2, what it stands for
    ("placeholder", 8, "Stale", "Stale", "vbus2influx started, no VBus packet yet"),
    ("error500", 8, "ReadError", "ReadError", "the web server answers 500"),
    ("html", 8, "ReadError", "ReadError", "another program on that port"),
    ("truncated", 8, "ReadError", "ReadError", "half the JSON"),
    ("short_body", 8, "ReadError", "ReadError", "connection lost in the body"),
    ("reset", 8, "ReadError", "ReadError", "killed while answering"),
    ("hang", 12, "ReadError", "ReadError", "accepts, never answers"),
    ("endless", 8, "ReadError", "ReadError", "an answer that never ends"),
    ("slow", 12, None, None, "0.6 s per answer (a loaded Pi)"),
    ("s1_open", 8, "OpenCircuit", None, "S1 broken (RESOL's 888.8)"),
    ("s2_short", 8, None, "ShortCircuit", "S2 shorted (-888.8)"),
    ("null", 8, "Missing", None, "S1 is null"),
    ("missing", 8, None, "Missing", "S2's field is not there"),
    ("future", 8, None, None, "live data from a clock an hour ahead"),
    ("frozen", 75, "Stale", "Stale", "VBus cable off: the last value stays"),
    ("frozen_ahead", 75, "Stale", "Stale", "the same after this clock was set back an hour"),
    ("down", 12, "ReadError", "ReadError", "vbus2influx stopped"),
]


def sh(*a, check=True):
    r = subprocess.run(a, capture_output=True, text=True)
    if check and r.returncode:
        sys.exit(f"{' '.join(a)}: {r.stderr}")
    return r.stdout.strip()


def status(port=8080):
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/status", timeout=1) as r:
            return json.load(r)
    except Exception:
        return None


def page_alignment(name, path):
    """The smallest alignment of the program's loadable segments, bytes.

    The Raspberry Pi 5's standard kernel has 16 KB memory pages, every
    other machine here 4 KB: a binary aligned to 4 KB runs everywhere
    except there. No test on another machine can show that by running it,
    so the ELF header is read instead (64-bit, little-endian).
    """
    tar = subprocess.run(["docker", "cp", f"{name}:{path}", "-"], capture_output=True, check=True).stdout
    elf = tar[tar.index(b"\x7fELF"):]
    offset, = struct.unpack_from("<Q", elf, 32)
    size, count = struct.unpack_from("<HH", elf, 54)
    headers = [struct.unpack_from("<IIQQQQQQ", elf, offset + i * size) for i in range(count)]
    return min(h[7] for h in headers if h[0] == 1)  # PT_LOAD


class Watch(threading.Thread):
    """Polls /api/status all the time: the longest gap between two control
    seconds while the daemon should be running."""

    def __init__(self):
        super().__init__(daemon=True)
        self.on, self.last, self.gap = False, None, 0.0

    def run(self):
        while True:
            s = status() if self.on else None
            if s:
                t = s["t_ms"] / 1000
                if self.last is not None:
                    self.gap = max(self.gap, t - self.last)
                self.last = t
            elif not self.on:
                self.last = None
            time.sleep(0.2)


def faults(s):
    return s["sensors"][0]["fault"], s["sensors"][1]["fault"]


def wait_for(cond, seconds):
    """Seconds until cond(status), or None."""
    t0 = time.time()
    while time.time() - t0 < seconds:
        s = status()
        if s and cond(s):
            return time.time() - t0
        time.sleep(0.2)
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--image", default="costos:rehearsal")
    ap.add_argument("--recording", default="tests/replay/2026-08-03.csv")
    ap.add_argument("--quick", action="store_true", help="one fault instead of all, no taken port")
    a = ap.parse_args()
    cases = [c for c in CASES if c[0] == "error500"] if a.quick else CASES
    # A steady midday second with the pump on and a clear ΔT.
    row = max((r for r in load(a.recording) if r[2] > 0), key=lambda r: r[1][0] - r[1][1])
    fake = FakeVbus(11110, time.time, lambda t: row[1:])
    results = []

    def report(name, ok, text):
        results.append(ok)
        print(f"{'🟢' if ok else '🔴'} {name:14} {text}", flush=True)

    sh("docker", "rm", "-f", NAME, check=False)
    sh("docker", "volume", "rm", VOLUME, check=False)
    sh("docker", "volume", "create", VOLUME)
    watch = Watch()
    watch.start()

    # 1. Started while vbus2influx is down (the Pi boots, CoSTOS is first).
    sh("docker", "run", "-d", "--name", NAME, "--restart", "unless-stopped",
       "--network", "host", "-v", f"{VOLUME}:/data", a.image,
       "--shadow", "http://localhost:11110/")
    t = wait_for(lambda s: faults(s) == ("ReadError", "ReadError") and s["pump"]["percent"] == 0, 15)
    report("start", t is not None, f"up without vbus2influx after {t and round(t, 1)} s, both sensors ReadError, pump 0 %")
    fake.start()
    normal = lambda s: faults(s) == (None, None) and s["pump"]["percent"] > 0  # noqa: E731
    # The first start runs the weekly purge; wait for the control itself.
    t = wait_for(normal, 150)
    report("ok", t is not None, f"values and pump decision {t and round(t, 1)} s after vbus2influx came up")
    watch.on = True

    # 2. Each fault, and back.
    for mode, seconds, want1, want2, what in cases:
        if mode == "down":
            fake.stop()
        fake.mode = mode
        want = lambda s, w=(want1, want2): faults(s) == w and (  # noqa: E731
            s["pump"]["percent"] == 0 or w == (None, None))
        time.sleep(3)
        t = wait_for(want, seconds - 3)
        # It must stay so for the rest of the time.
        s = status()
        steady = bool(s and want(s))
        seen = (faults(s), s["pump"]["percent"]) if s else "no answer"
        if mode == "down":
            fake.start()
        fake.mode = "ok"
        back = wait_for(lambda s: faults(s) == (None, None), 10)
        pump = wait_for(normal, 120)
        report(mode, t is not None and steady and back is not None and pump is not None,
               f"{what}: S1 {want1 or 'ok'}, S2 {want2 or 'ok'}; "
               f"values back after {back and round(back, 1)} s, pump after {pump and round(pump, 1)} s"
               + ("" if t is not None and steady else f"  SEEN {seen}"))
    report("control second", watch.gap <= 2.5, f"longest gap {watch.gap:.1f} s through all of it")

    # 3. The container: its programs, the web page, health, a crash, a stop.
    arch = sh("docker", "image", "inspect", "-f", "{{.Architecture}}", a.image)
    pages = {p: page_alignment(NAME, p) for p in ("/costosd", "/costos-bringup")}
    # Only ARM machines have pages above 4 KB.
    report("architecture", arch != "arm64" or min(pages.values()) >= 16384,
           f"{arch} on {os.uname().machine}, segments aligned to "
           + ", ".join(f"{v // 1024} KB ({k})" for k, v in pages.items()))
    try:
        with urllib.request.urlopen("http://127.0.0.1:8080/", timeout=5) as r:
            page = r.read().decode()
    except Exception as e:
        page = str(e)
    report("web page", "<svg" in page and "CoSTOS" in page, f"the overview with its diagram, {len(page) // 1024} KB")
    h = sh("docker", "inspect", "-f", "{{.State.Health.Status}}", NAME)
    report("health", h == "healthy", f"docker says {h}")
    mem = sh("docker", "stats", "--no-stream", "--format", "{{.MemUsage}} {{.CPUPerc}}", NAME)
    report("resources", True, mem)
    watch.on = False
    before = status()["counters"]
    pid = int(sh("docker", "inspect", "-f", "{{.State.Pid}}", NAME))
    os.kill(pid, signal.SIGKILL)
    time.sleep(1)
    t = wait_for(lambda s: s["sensors"][0]["celsius"] is not None, 30)
    report("crash", t is not None, f"kill -9: Docker restarted it, values after {t and round(t + 1, 1)} s; "
           f"starts {before['starts']} -> {status()['counters']['starts']}")
    t0 = time.time()
    sh("docker", "stop", NAME)
    code = sh("docker", "inspect", "-f", "{{.State.ExitCode}}", NAME)
    took = time.time() - t0
    report("stop", code == "0" and took < 8, f"docker stop: exit {code} after {took:.1f} s")
    held = status_counters = None
    sh("docker", "start", NAME)
    wait_for(lambda s: True, 20)
    held = status()
    status_counters = held and held["counters"]
    report("restart", bool(status_counters), f"counters after the restart: {status_counters}")
    # 4. Another service has port 8080 (a popular one on a Pi).
    if not a.quick:
        sh("docker", "stop", NAME)
        with socket.socket() as other:
            other.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            other.bind(("0.0.0.0", 8080))
            other.listen()
            sh("docker", "start", NAME)
            time.sleep(3)
            s = status(8081)
            # The health check runs every 30 s and must ask the right port.
            time.sleep(32)
            h = sh("docker", "inspect", "-f", "{{.State.Health.Status}}", NAME)
            report("8080 taken", bool(s) and h == "healthy", f"web on 8081: {bool(s)}; docker says {h}")
    log = subprocess.run(["docker", "logs", NAME], capture_output=True, text=True)
    text = log.stdout + log.stderr
    os.makedirs("tools/rehearsal/out", exist_ok=True)
    with open("tools/rehearsal/out/faults.log", "w") as f:
        f.write(text)
    report("log", "panicked" not in text, f"{len(text.splitlines())} lines (tools/rehearsal/out/faults.log)")
    sh("docker", "rm", "-f", NAME)
    sh("docker", "volume", "rm", VOLUME)
    print(f"{sum(results)} of {len(results)} passed")
    sys.exit(0 if all(results) else 1)


if __name__ == "__main__":
    main()
