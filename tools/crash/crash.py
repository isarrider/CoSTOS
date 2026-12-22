#!/usr/bin/env python3
"""Crash-consistency test (ARCHITECTURE 8.10): kill -9 at random moments,
many times, while CoSTOS writes every kind of file it keeps; after each
kill every file must still load and the next start must come up cleanly.

    cargo build --release -p costosd
    python3 tools/crash/crash.py --rounds 500

What happens in a round:

1. `costosd --sim --speed 600` starts on the same state directory (the
   simulator at 600x: the counters, saved every 600 control seconds, are
   written every second of real time; pump starts are events).
2. A writer logs in and keeps CoSTOS writing its other files: a settings
   draft and a new revision (Settings -> Time display, apply), an API
   token added and revoked (tokens.json), a user added and removed
   (users.json), a manual-mode request.
3. After a random 0.05-2 s: SIGKILL, mid-whatever.
4. Offline check: every JSON file parses (settings revisions, the
   draft, counters, alarms, users, tokens), every line of events.jsonl
   but possibly a cut-off last one.
5. The counters (heat, pump hours, starts) never go back.
6. The next round's start is the daemon's own check: it must serve its
   web page within 5 s and log nothing about a damaged file. A damaged
   counters or settings file would stop it (by design: it never starts
   the yield statistics from zero without saying so).

kill -9 is a process crash: what the process wrote is in the kernel's
page cache and survives. A power cut can lose what wasn't flushed yet;
that part rests on the fsync calls (temporary file synced, renamed, the
directory synced), reviewed in the same section.

Out: tools/crash/out/ (state directory, one log per round, summary.json).
"""

import argparse
import glob
import json
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from http.cookiejar import CookieJar

PORT = 18400
BASE = f"http://127.0.0.1:{PORT}"
USER, PASSWORD = "crash", "a long password for the crash test"
# Log lines that mean a file was damaged or couldn't be read.
BAD = re.compile(r"damaged|corrupt|cannot read|can't read|invalid|unexpected end|EOF while", re.I)


def opener():
    return urllib.request.build_opener(urllib.request.HTTPCookieProcessor(CookieJar()))


def get(op, path, timeout=3):
    with op.open(BASE + path, timeout=timeout) as r:
        return r.read().decode("utf-8", "replace")


def post(op, path, data, timeout=5):
    body = urllib.parse.urlencode(data).encode()
    with op.open(urllib.request.Request(BASE + path, data=body), timeout=timeout) as r:
        return r.read().decode("utf-8", "replace")


def csrf(html):
    m = re.search(r'name="csrf"[^>]*value="([^"]+)"', html) or re.search(
        r'value="([^"]+)"[^>]*name="csrf"', html
    )
    return m.group(1) if m else ""


def start(binary, state, log, extra=()):
    f = open(log, "w")
    p = subprocess.Popen(
        [binary, "--state-dir", state, "--sim", "--speed", "600", "--days", "365",
         "--no-watchdog-test", *extra],
        stdout=f, stderr=subprocess.STDOUT,
    )
    return p, f


def wait_web(p, seconds=5.0):
    """True when the page answers; False if the process died or timed out."""
    end = time.time() + seconds
    while time.time() < end:
        if p.poll() is not None:
            return False
        try:
            urllib.request.urlopen(BASE + "/api/status", timeout=0.5).read()
            return True
        except Exception:
            time.sleep(0.05)
    return False


def writer(stop, counts):
    """Keeps CoSTOS writing settings, tokens, users and a manual request."""
    op = opener()
    try:
        page = get(op, "/login")
        post(op, "/login", {"name": USER, "password": PASSWORD, "next": "/"})
    except Exception:
        return
    zones = ["Europe/Berlin", "UTC", "America/New_York", "Asia/Tokyo"]
    k = 0
    while not stop.is_set():
        k += 1
        try:
            what = k % 4
            if what == 0:
                t = csrf(get(op, "/settings/display"))
                post(op, "/settings/display", {"csrf": t, "zone": random.choice(zones), "browser": "on"})
                t = csrf(get(op, "/settings/review"))
                post(op, "/settings/apply", {"csrf": t, "note": f"crash test {k}"})
                counts["settings"] += 1
            elif what == 1:
                t = csrf(get(op, "/settings/tokens"))
                post(op, "/settings/tokens", {"csrf": t, "name": f"t{k}"})
                page = get(op, "/settings/tokens")
                # Revoke all but the newest few, so the list never fills up
                # (adding then keeps working) and both writes happen.
                for tid in re.findall(r'name="id" value="([^"]+)"', page)[:-2]:
                    post(op, "/settings/tokens/revoke", {"csrf": csrf(page), "id": tid})
                counts["tokens"] += 1
            elif what == 2:
                t = csrf(get(op, "/settings/users"))
                name = f"u{k}"
                post(op, "/settings/users/add", {"csrf": t, "name": name, "password": "another long password"})
                t = csrf(get(op, "/settings/users"))
                post(op, "/settings/users/remove", {"csrf": t, "name": name})
                counts["users"] += 1
            else:
                t = csrf(get(op, "/settings/manual"))
                post(op, "/settings/manual", {"csrf": t, "mode": "percent", "percent": "40", "minutes": "1"})
                counts["manual"] += 1
        except Exception:
            # The process went away mid-request (the kill): expected.
            if stop.is_set():
                return
            time.sleep(0.05)


def check_files(state):
    """Every JSON file parses; events.jsonl's lines too (but a cut-off
    last one). Returns the problems."""
    bad = []
    names = sorted(glob.glob(os.path.join(state, "**", "*.json"), recursive=True))
    for p in names:
        if os.path.basename(p).startswith("."):
            continue  # a temporary file left by the kill: ignored by every loader
        try:
            with open(p) as f:
                json.load(f)
        except Exception as e:
            bad.append(f"{os.path.relpath(p, state)}: {e}")
    ev = os.path.join(state, "events.jsonl")
    if os.path.exists(ev):
        with open(ev, "rb") as f:
            lines = f.read().split(b"\n")
        # The last element is "" after a complete line, or a cut-off line.
        for i, line in enumerate(lines[:-1]):
            try:
                json.loads(line)
            except Exception as e:
                bad.append(f"events.jsonl line {i + 1}: {e}")
    return bad


COUNTERS = ("heat_loss_wh", "pump_seconds", "starts", "pump_wh")


def counters(state):
    """The running totals that may only grow (heat_wh stays 0 in this
    short simulated spell, so it isn't compared)."""
    try:
        with open(os.path.join(state, "counters.json")) as f:
            d = json.load(f)
        return {k: d.get(k, 0) for k in COUNTERS}
    except FileNotFoundError:
        return {k: 0 for k in COUNTERS}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=300)
    ap.add_argument("--costosd", default="target/release/costosd")
    ap.add_argument("--out", default="tools/crash/out")
    ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args()
    random.seed(a.seed)
    shutil.rmtree(a.out, ignore_errors=True)
    state = os.path.join(a.out, "state")
    os.makedirs(state)

    # First start: the reference settings, the web on our port, a user.
    subprocess.run([a.costosd, "--state-dir", state, "--sim", "--seconds", "1",
                    "--no-watchdog-test"], capture_output=True)
    rev = sorted(glob.glob(os.path.join(state, "settings", "rev-*.json")))[-1]
    with open(rev) as f:
        d = json.load(f)
    d.get("settings", d)["installation"]["web"] = f"127.0.0.1:{PORT}"
    with open(rev, "w") as f:
        json.dump(d, f, indent=2)
    p, lf = start(a.costosd, state, os.path.join(a.out, "setup.log"))
    if not wait_web(p):
        sys.exit("the first start didn't come up")
    time.sleep(0.5)
    code = re.search(r"setup code ([a-z0-9-]+)", open(os.path.join(a.out, "setup.log")).read())
    op = opener()
    post(op, "/setup", {"code": code.group(1), "name": USER, "password": PASSWORD, "password2": PASSWORD})
    p.send_signal(signal.SIGTERM)
    p.wait(20)
    lf.close()

    results = {"rounds": 0, "kills": 0, "failed_starts": [], "bad_files": [], "bad_logs": [],
               "writes": {"settings": 0, "tokens": 0, "users": 0, "manual": 0},
               "unclean_detected": 0, "counters_back": [], "kill_after_s": []}
    last = counters(state)
    for r in range(a.rounds):
        log = os.path.join(a.out, f"round-{r:04d}.log")
        p, lf = start(a.costosd, state, log)
        if not wait_web(p):
            lf.close()
            results["failed_starts"].append({"round": r, "log": open(log).read()[-2000:]})
            print(f"round {r}: START FAILED", flush=True)
            if p.poll() is None:
                p.kill()
            break
        stop = threading.Event()
        counts = {"settings": 0, "tokens": 0, "users": 0, "manual": 0}
        w = threading.Thread(target=writer, args=(stop, counts), daemon=True)
        w.start()
        after = random.uniform(0.05, 2.0)
        time.sleep(after)
        p.kill()  # SIGKILL
        p.wait()
        stop.set()
        w.join(5)
        lf.close()
        results["kills"] += 1
        results["kill_after_s"].append(round(after, 3))
        for k, v in counts.items():
            results["writes"][k] += v
        text = open(log).read()
        if "didn't stop cleanly" in text or "did not stop cleanly" in text:
            results["unclean_detected"] += 1
        for line in text.splitlines():
            if BAD.search(line):
                results["bad_logs"].append({"round": r, "line": line})
        bad = check_files(state)
        if bad:
            results["bad_files"].append({"round": r, "problems": bad})
            print(f"round {r}: DAMAGED {bad}", flush=True)
        # The counters must never go back: a damaged file would stop the
        # start (persist::load), a silent reset to zero is what this
        # catches. At most SAVE_EVERY (600 control seconds) is lost.
        now_c = counters(state)
        back = {k: (last[k], now_c[k]) for k in COUNTERS if now_c[k] < last[k]}
        if back:
            results["counters_back"].append({"round": r, "back": back})
            print(f"round {r}: COUNTERS WENT BACK {back}", flush=True)
        last = now_c
        results["rounds"] = r + 1
        if r % 25 == 0:
            print(f"round {r}: ok, writes so far {results['writes']}", flush=True)

    # A last clean start and stop after all of it.
    p, lf = start(a.costosd, state, os.path.join(a.out, "final.log"))
    results["final_start"] = wait_web(p)
    p.send_signal(signal.SIGTERM)
    results["final_exit"] = p.wait(30)
    lf.close()
    results["counters_final"] = counters(state)
    with open(os.path.join(a.out, "summary.json"), "w") as f:
        json.dump(results, f, indent=2)
    print(json.dumps({k: v for k, v in results.items() if k != "kill_after_s"}, indent=2))
    ok = (not results["failed_starts"] and not results["bad_files"] and not results["counters_back"]
          and not results["bad_logs"] and results["final_start"] and results["final_exit"] == 0)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
