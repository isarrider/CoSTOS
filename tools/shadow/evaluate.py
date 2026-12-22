#!/usr/bin/env python3
"""Shadow mode evaluated: is CoSTOS ready for the changeover, as far as
the comparison with the BX Plus can tell? (ARCHITECTURE 9, phase 1)

    docker logs -t costos > costos.log 2>&1       # on the Pi; -t matters
    python3 tools/shadow/evaluate.py costos.log   # here or there

Several files (saved before a `docker rm`) or `-` for standard input work
too, and `journalctl -u costosd -o short-iso` instead of Docker's log.
Nothing but Python's standard library is needed.

The exit criterion of phase 1 is "decisions match, or every difference is
understood". `costosd` logs a line when a difference starts, with what its
control was doing, and one when it ends. This script sorts every one of
them into a kind (the table KINDS), each with a rating:

  🟢  understood: one of the expected differences of ARCHITECTURE 9
  🟡  look at it: possible, but not one of those
  🔴  explain it before the changeover

It adds alarms, sensor faults, crashes and settings changes from the same
log, counts what kind of days were seen, and ends with a verdict.

What it can NOT say: anything about the HAT, the pump output or the
watchdog (bench tests, bring-up.md 6.2), and nothing about the speed,
which winds up in shadow mode (ARCHITECTURE 9).

Exit code: 0 for 🟢, 1 for 🟡, 2 for 🔴, 3 when the log can't be used.
"""

import argparse
import re
import sys
from collections import Counter, defaultdict
from datetime import datetime, timedelta, timezone

OK, LOOK, BAD = "🟢", "🟡", "🔴"

# --- What counts as enough data ---------------------------------------------
# "Weeks of data across sunny/cloudy/hot days" (ARCHITECTURE 9) in numbers.
# The BX decides what kind of day it was: how long its pump ran.
COMPLETE_MIN = 23 * 60  # minutes watched for a complete day
SUNNY_MIN = 240         # BX pump on this long: a sunny day
MIXED_MIN = 20          # ... and from here a mixed one, below: no sun
NEED_COMPLETE, NEED_SUNNY, NEED_MIXED = 14, 5, 3
HOT_STORE = 70.0        # °C at S2: only then the store limit is close

# --- Kinds of differences ---------------------------------------------------
# key: (rating, what it is, why)
KINDS = {
    "timing": (OK, "Same decision, seconds apart", "both act on values 5 s old at most"),
    "bx-pause": (OK, "The BX's 5 s relay pause", "at 12:00 on its own clock, on some days (8.1)"),
    "anti-seize": (OK, "Anti-seize run or weekly purge", "the BX has its blocking protection off"),
    "earlier": (OK, "CoSTOS starts earlier", "S1 +8 K: its ΔT reaches 5 K first"),
    "longer": (OK, "CoSTOS runs on after the BX stopped", "S1 +8 K, or heat still arriving (S4 over S5)"),
    "min-off": (OK, "CoSTOS waits out its minimum off time", "at most a minute after a stop"),
    "earlier-long": (LOOK, "CoSTOS on for hours while the BX never starts", "more than the +8 K explains?"),
    "longer-long": (LOOK, "CoSTOS runs on for hours", "more than the +8 K explains?"),
    "night": (LOOK, "CoSTOS starts in the dark", "S1 or the clock wrong? The sun is down"),
    "sensor": (LOOK, "CoSTOS off for a missing sensor value", "vbus2influx, the network or a sensor"),
    "store-max": (LOOK, "CoSTOS off at the store maximum", "60 or 90 °C set? the BX stops at 95 °C"),
    "later": (LOOK, "BX on, CoSTOS still or already off (1-5 min)", "CoSTOS should not be later than the BX"),
    "inhibited": (BAD, "CoSTOS had inhibited its pump", "after a no-circulation alarm: real or false?"),
    "emergency": (BAD, "CoSTOS's emergency stop", "collector or store limit of the supervisor"),
    "missed": (BAD, "BX on, CoSTOS off for over 5 min", "yield lost, no known reason"),
    "unknown": (BAD, "Not recognised", "a log line this script doesn't know"),
}
SHORT = 20                # s: the same decision, or the BX's relay pause
LONG_EARLIER = 3 * 3600   # s
LONG_LONGER = 4 * 3600    # s
# UTC hours in which no sun can start the pump in southern Germany.
DARK = lambda h: h >= 20 or h < 4  # noqa: E731

# The function checks, by their names in the `alarms:` line.
ALARMS = {
    "no_circulation": "no circulation",
    "delta_t_too_high": "ΔT too high",
    "night_circulation": "circulation at night",
    "flow_return_swapped": "flow and return swapped",
}
# Lines that need an explanation. Not looked for in the "day N HH:MM" lines:
# a status line repeats a standing alarm every 15 minutes.
TROUBLE = [
    (BAD, "panicked at", "a crash of the program"),
    (BAD, "the control loop hangs", "the stall guard ended a hung daemon"),
    (BAD, "ALARM", "an alarm of the HAT"),
    (LOOK, "didn't stop cleanly", "power cut, crash or kill before this start"),
    (LOOK, "no web interface", "the web interface didn't start"),
]


def classify(e):
    """The kind of one finished difference: `class`, `seconds`, `reason`
    (the log's text) and `at` (UTC)."""
    r, s = e["reason"], e["seconds"]
    flag = lambda name: f"{name}: true" in r  # noqa: E731
    if e["class"] == "OnlyCostos":
        # The first run after a start is a purge *and* a normal start:
        # only without a reason of its own is it the purge alone.
        if "anti-seize Pass" not in r and "Started" not in r and "Running" not in r:
            return "anti-seize"
        if "Started" in r:
            if DARK(e["at"].hour):
                return "night"
            return "earlier" if s <= LONG_EARLIER else "earlier-long"
        if "Running" in r or "HeldBy" in r:
            if s <= SHORT:
                # A loop with a healthy ΔT goes on in a moment: the BX's
                # pause. Otherwise both stop within one VBus packet.
                m = re.search(r"ΔT (-?[\d.]+) K Running", r)
                return "bx-pause" if m and float(m[1]) > 5 else "timing"
            return "longer" if s <= LONG_LONGER else "longer-long"
        return "unknown"
    if e["class"] == "OnlyBx":
        # Serious reasons first, however short.
        if "INHIBITED" in r:
            return "inhibited"
        if flag("collector_emergency") or flag("store_emergency"):
            return "emergency"
        if s <= SHORT:
            return "timing"
        if flag("sensor_unknown") or "SensorFault" in r:
            return "sensor"
        if flag("min_off_time") and s <= 90:
            return "min-off"
        if "store max Below" not in r:
            return "store-max"
        if s <= 60:
            return "timing"
        return "later" if s <= 300 else "missed"
    return "unknown"


# --- Reading the log --------------------------------------------------------

STAMP = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)(?:\.\d+)?(Z|[+-]\d\d:?\d\d)\s(?:\S+ \S+\[\d+\]: )?")
TIMED = re.compile(r"^day \d+ (\d\d):(\d\d)  ?(.*)$")
START = re.compile(r"shadow: (\w+) starts; CoSTOS: (.*)")
END = re.compile(r"shadow: (\w+) ends after (\d+) min (\d+) s")
SUMMARY = re.compile(
    r"shadow, (today|day before): agree ([\d.]+) %, CoSTOS only (\d+) min, BX only (\d+) min, "
    r"(\d+) differences, both on (\d+) min \(speed .*?\), no BX data (\d+) min")


class Log:
    """Everything of interest in one or more logs, by UTC date.

    Without time stamps (`docker logs` without -t) the date is counted
    from the first line: it goes up when the time of day jumps back. A
    longer gap between two runs is then invisible.
    """

    def __init__(self):
        self.stamped = False
        self.starts = 0            # daemon starts
        self.differences = []      # finished ones
        self.alarms = []           # (at, text)
        self.faults = []           # (at, text, seconds or None)
        self.trouble = []          # (at, rating, what, line)
        self.settings = []         # (at, text)
        self.watched = defaultdict(float)             # date -> minutes
        self.totals = defaultdict(lambda: [0, 0, 0, 0])  # date -> only CoSTOS, only BX, both, no data
        self.store = {}            # date -> highest S2
        self._clock = datetime(2000, 1, 1, tzinfo=timezone.utc)
        self._tod = None
        self._begin()

    def _begin(self):
        """A new run: nothing of the last one goes on."""
        self._open = None          # the difference in progress
        self._last = None          # last time seen in this run
        self._today = None         # (date, totals) of the last "today" line
        self._fault = None         # the sensor fault in progress
        self._active = set()       # alarms standing

    def _finish(self):
        """The end of a run, clean or not: keep what was in progress."""
        self._close_day()
        if self._open:
            # Cut off by the stop: it lasted at least until the last line.
            self._open["seconds"] = max(0, int((self._last - self._open["at"]).total_seconds()))
            self._open["cut"] = True
            self.differences.append(self._open)
        if self._fault:
            self.faults.append((*self._fault, None))
        self._begin()

    def _close_day(self):
        if self._today:
            date, t = self._today
            self.totals[date] = [a + b for a, b in zip(self.totals[date], t)]
            self._today = None

    def _advance(self, at):
        """Time passes within a run: counts as watched, split at midnight."""
        if self._last and at > self._last:
            a = self._last
            while a.date() < at.date():
                midnight = datetime(a.year, a.month, a.day, tzinfo=timezone.utc) + timedelta(days=1)
                self.watched[a.date()] += (midnight - a).total_seconds() / 60
                a = midnight
            self.watched[a.date()] += (at - a).total_seconds() / 60
        self._last = max(at, self._last) if self._last else at

    def feed(self, lines):
        for raw in lines:
            line = raw.rstrip("\n")
            at = None
            m = STAMP.match(line)
            if m:
                zone = "+00:00" if m[2] == "Z" else m[2][:3] + ":" + m[2][-2:]
                at = datetime.fromisoformat(m[1] + zone).astimezone(timezone.utc)
                self.stamped = True
                line = line[m.end():]
            self._line(re.sub(r"^<\d>", "", line), at)
        self._finish()

    def _line(self, line, at):
        if line.startswith("shadow mode: "):
            self._finish()
            self.starts += 1
        timed = TIMED.match(line)
        if at is None and timed:
            tod = timedelta(hours=int(timed[1]), minutes=int(timed[2]))
            if self._tod is not None and tod < self._tod - timedelta(hours=1):
                self._clock += timedelta(days=1)
            self._tod = tod
            at = self._clock + tod
        if at is not None:
            self._advance(at)
        now = at or self._last or self._clock

        for rating, text, what in TROUBLE:
            if text in line and not timed:
                self.trouble.append((now, rating, what, line.strip()))
                break
        if m := SUMMARY.search(line):
            t = [int(m[3]), int(m[4]), int(m[6]), int(m[7])]
            if m[1] == "today":
                self._today = (now.date(), t)
            else:
                # Printed in the first second after midnight, before that
                # second's own line: it belongs to the day that ended.
                # With a "today" line it replaces that one.
                date = self._today[0] if self._today else (now - timedelta(minutes=5)).date()
                self._today = (date, t)
                self._close_day()
            return
        if "applied from this control second on" in line:
            self.settings.append((now, line.removeprefix("settings: ").strip()))
        if not timed:
            return
        text = timed[3]
        if m := START.search(text):
            self._open = {"at": now, "class": m[1], "reason": m[2], "cut": False}
        elif m := END.search(text):
            if self._open:
                self._open["seconds"] = int(m[2]) * 60 + int(m[3])
                self.differences.append(self._open)
            self._open = None
        elif "alarms: " in text:
            active = {k for k in ALARMS if f"{k}: true" in text}
            for k in sorted(active - self._active):
                self.alarms.append((now, ALARMS[k]))
            self._active = active
            m = re.search(r"sensor: Some\(\((\d+), (\w+)", text)
            if self._fault and not m:
                self.faults.append((*self._fault, (now - self._fault[0]).total_seconds()))
                self._fault = None
            elif m and not self._fault:
                self._fault = (now, f"S{int(m[1]) + 1} {m[2]}")
        elif m := re.search(r"S2 +(-?[\d.]+)", text):
            self.store[now.date()] = max(self.store.get(now.date(), -99.0), float(m[1]))


# --- Judging ----------------------------------------------------------------

def length(seconds):
    if seconds < 60:
        return f"{seconds:.0f} s"
    if seconds < 3600:
        return f"{seconds / 60:.0f} min"
    return f"{seconds // 3600:.0f} h {seconds % 3600 // 60:02.0f} min"


def day_kind(bx_minutes):
    return "sunny" if bx_minutes >= SUNNY_MIN else "mixed" if bx_minutes >= MIXED_MIN else "no sun"


def judge(log):
    """(verdict, reasons why it isn't better, rows for the report)."""
    for e in log.differences:
        e["kind"] = classify(e)
    worst = Counter(KINDS[e["kind"]][0] for e in log.differences)
    worst[BAD] += len(log.alarms) + sum(r == BAD for _, r, _, _ in log.trouble)
    # A fault of a minute or so is a restart of vbus2influx; the control
    # treats it as designed. Longer ones are worth a look.
    worst[LOOK] += sum(s is None or s > 300 for _, _, s in log.faults)
    worst[LOOK] += sum(r == LOOK for _, r, _, _ in log.trouble)

    days = []
    for date in sorted(log.watched):
        only_c, only_b, both, none = log.totals[date]
        watched = log.watched[date]
        known = max(watched - none, 1)
        days.append({
            "date": date, "watched": watched, "complete": watched >= COMPLETE_MIN,
            "agree": max(0.0, 100 * (1 - (only_c + only_b) / known)),
            "only_costos": only_c, "only_bx": only_b, "bx": both + only_b, "none": none,
            "kind": day_kind(both + only_b), "store": log.store.get(date),
        })
    full = [d for d in days if d["complete"]]
    have = {
        "complete days": (len(full), NEED_COMPLETE),
        "sunny days": (sum(d["kind"] == "sunny" for d in full), NEED_SUNNY),
        "mixed days": (sum(d["kind"] == "mixed" for d in full), NEED_MIXED),
    }
    missing = [f"{need - n} more {what}" for what, (n, need) in have.items() if n < need]
    verdict = BAD if worst[BAD] else LOOK if worst[LOOK] or missing else OK
    return verdict, worst, missing, have, days


def report(log, out=print):
    verdict, worst, missing, have, days = judge(log)
    date = (lambda t: t.strftime("%d %b %H:%M")) if log.stamped else (
        lambda t: f"day {(t.date() - datetime(2000, 1, 1).date()).days + 1} {t:%H:%M}")
    out(f"# Shadow mode, evaluated\n\n{len(days)} days, {log.starts} start(s) of CoSTOS. Times in UTC.")
    if not log.stamped:
        out("\nThe log has no time stamps (use `docker logs -t`): days are counted, gaps can't be seen.")

    out("\n## Days\n\n| Day | Watched | Kind | BX pump on | Agree | CoSTOS alone | BX alone | No BX data | S2 max |")
    out("|---|---|---|---|---|---|---|---|---|")
    for d in days:
        name = f"{d['date']:%d %b}" if log.stamped else date(datetime(*d["date"].timetuple()[:3])).rsplit(" ", 1)[0]
        store = f"{d['store']:.0f} °C" if d["store"] is not None else "–"
        out(f"| {name} | {length(d['watched'] * 60)}{'' if d['complete'] else ' (part)'} | {d['kind']} | "
            f"{length(d['bx'] * 60)} | {d['agree']:.1f} % | {d['only_costos']} min | {d['only_bx']} min | "
            f"{d['none']} min | {store} |")

    out("\n## Differences\n")
    if log.differences:
        groups = defaultdict(list)
        for e in log.differences:
            groups[e["kind"]].append(e)
        out("| | What | How often | Longest | Together | Why |\n|---|---|---|---|---|---|")
        for k in KINDS:
            if g := groups.get(k):
                s = [e["seconds"] for e in g]
                out(f"| {KINDS[k][0]} | {KINDS[k][1]} | {len(g)} | {length(max(s))} | {length(sum(s))} | {KINDS[k][2]} |")
        odd = [e for e in log.differences if KINDS[e["kind"]][0] != OK]
        if odd:
            out("\nTo look at (the log's own words):\n")
            for e in sorted(odd, key=lambda e: (KINDS[e["kind"]][0] != BAD, e["at"]))[:20]:
                reason = re.sub(r"supervisor Interventions \{(.*?)\}", lambda m: "supervisor " + (
                    ", ".join(re.findall(r"(\w+): true", m[1])) or "quiet"), e["reason"])
                out(f"- {KINDS[e['kind']][0]} {date(e['at'])}, {length(e['seconds'])}"
                    f"{' (cut off by a stop)' if e['cut'] else ''}, {e['class']}: {reason}")
            if len(odd) > 20:
                out(f"- … and {len(odd) - 20} more")
    else:
        out("None.")

    out("\n## Alarms, faults, restarts\n")
    lines = [f"- {BAD} {date(t)} alarm: {what}. A real fault of the loop, or a false alarm?" for t, what in log.alarms]
    lines += [f"- {r} {date(t)} {what}: `{line[:160]}`" for t, r, what, line in log.trouble]
    lines += [f"- {LOOK if s is None or s > 300 else OK} {date(t)} sensor fault: {what}, "
              f"{'until the end of the run' if s is None else length(s)}" for t, what, s in log.faults]
    lines += [f"- {date(t)} settings: {what[:200]}" for t, what in log.settings]
    for x in lines or ["None."]:
        out(x)

    out("\n## Enough data?\n\n| | Seen | Wanted |\n|---|---|---|")
    for what, (n, need) in have.items():
        out(f"| {OK if n >= need else LOOK} {what} | {n} | {need} |")
    hot = sum((d["store"] or 0) >= HOT_STORE for d in days)
    out(f"| hot store (S2 from {HOT_STORE:.0f} °C) | {hot} | not required here: phase 2 is for it |")

    out("\n## Verdict\n")
    if verdict == BAD:
        out(f"{BAD} **Not yet.** {worst[BAD]} thing(s) to explain first (the {BAD} lines above).")
    elif verdict == LOOK:
        why = ([f"{worst[LOOK]} thing(s) to look at"] if worst[LOOK] else []) + (
            ["keep it running: " + ", ".join(missing)] if missing else [])
        out(f"{LOOK} **Not finished.** Nothing speaks against CoSTOS so far; {'; '.join(why)}.")
    else:
        out(f"{OK} **Phase 1 is done.** Every difference is an expected one, over enough days.")
        out("Before the changeover: the bench tests of the HAT (docs/bring-up.md 6.2).")
    return verdict


def main():
    ap = argparse.ArgumentParser(description="Evaluate CoSTOS's shadow-mode log.")
    ap.add_argument("files", nargs="+", help="logs in the order of time, or -")
    a = ap.parse_args()
    log = Log()
    for f in a.files:
        if f == "-":
            log.feed(sys.stdin)
        else:
            with open(f, encoding="utf-8", errors="replace") as h:
                log.feed(h)
    if not log.starts and not log.differences and not log.totals:
        print("No shadow-mode lines in this log (is it costosd's, started with --shadow?)", file=sys.stderr)
        sys.exit(3)
    sys.exit({OK: 0, LOOK: 1, BAD: 2}[report(log)])


if __name__ == "__main__":
    main()
