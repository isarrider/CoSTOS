#!/usr/bin/env python3
"""Tests of evaluate.py: python3 tools/shadow/test_evaluate.py

The lines are costosd's own (crates/costosd/src/main.rs, `reason` and the
shadow events), so a change of their wording there needs one here; the
weekly rehearsal (days.py) judges real logs with the same script.
"""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(__file__))
from evaluate import BAD, LOOK, OK, Log, judge, report  # noqa: E402

QUIET = "sensor_unknown: false, collector_emergency: false, store_emergency: false, min_off_time: false"


def reason(dt, status, seize="Pass", store="Below", inter=QUIET, extra=""):
    return (f"ΔT {dt} K {status}, store max {store}, speed Off 0 %, anti-seize {seize}, "
            f"supervisor Interventions {{ {inter} }}{extra}")


def difference(cls, why, seconds, at="10:00"):
    return [f"day 0 {at}  shadow: {cls} starts; CoSTOS: {why}",
            f"day 0 {at}  shadow: {cls} ends after {seconds // 60} min {seconds % 60} s"]


def read(lines):
    log = Log()
    log.feed(["shadow mode: http://localhost:11110/, sensors [1, 2, 3, 4, 5]", *lines])
    return log


def kind(*a, **k):
    log = read(difference(*a, **k))
    judge(log)
    return log.differences[0]["kind"]


def alarms(**on):
    names = ["no_circulation", "delta_t_too_high", "night_circulation", "flow_return_swapped"]
    return (f"Alarms {{ sensor: {on.get('sensor', 'None')}, store_max: false, "
            + ", ".join(f"{n}: {str(n in on).lower()}" for n in names) + " }")


def stamped(day, bx=300, only_bx=0, store=60):
    """One whole December day in Docker's format, status lines every hour."""
    s = (f"agree 99.0 %, CoSTOS only 9 min, BX only {only_bx} min, 1 differences, "
         f"both on {bx} min (speed CoSTOS−BX +60.0 %), no BX data 0 min")
    out = []
    for h in range(24):
        t = f"2026-12-{day:02}T{h:02}:00:00.123456789Z "
        if h == 0:
            out.append(t + "shadow, day before: " + s)
        out.append(t + f"day 3 {h:02}:00  S1  40.0 S2  {store}.0 S3  61.0 S4  30.0 S5  29.0  ΔT -20.0  pump   0 %  Off")
        out.append(t + "shadow, today: " + s)
    return out


class Kinds(unittest.TestCase):
    def test_costos_only(self):
        self.assertEqual(kind("OnlyCostos", reason(5.0, "Started", "Purge"), 511), "earlier")
        self.assertEqual(kind("OnlyCostos", reason(-2.4, "Idle", "AntiSeize"), 10), "anti-seize")
        self.assertEqual(kind("OnlyCostos", reason(16.5, "Running"), 5), "bx-pause")
        self.assertEqual(kind("OnlyCostos", reason(2.2, "Running"), 4), "timing")
        self.assertEqual(kind("OnlyCostos", reason(3.3, "Running"), 8424), "longer")
        self.assertEqual(kind("OnlyCostos", reason(-8.5, "HeldByFlowReturn"), 60), "longer")
        self.assertEqual(kind("OnlyCostos", reason(5.0, "Started"), 4 * 3600), "earlier-long")
        self.assertEqual(kind("OnlyCostos", reason(3.0, "Running"), 5 * 3600), "longer-long")
        self.assertEqual(kind("OnlyCostos", reason(5.0, "Started"), 600, at="23:10"), "night")

    def test_bx_only(self):
        self.assertEqual(kind("OnlyBx", reason(4.8, "Idle"), 4), "timing")
        self.assertEqual(kind("OnlyBx", reason(4.8, "Idle"), 200), "later")
        self.assertEqual(kind("OnlyBx", reason(4.8, "Idle"), 400), "missed")
        # An inhibit is serious even for seconds.
        self.assertEqual(kind("OnlyBx", reason(-12.8, "Idle", extra=", INHIBITED"), 5), "inhibited")
        off = QUIET.replace("min_off_time: false", "min_off_time: true")
        self.assertEqual(kind("OnlyBx", reason(9.0, "Started", inter=off), 55), "min-off")
        hot = QUIET.replace("store_emergency: false", "store_emergency: true")
        self.assertEqual(kind("OnlyBx", reason(9.0, "Running", inter=hot), 5), "emergency")
        blind = QUIET.replace("sensor_unknown: false", "sensor_unknown: true")
        self.assertEqual(kind("OnlyBx", reason(9.0, "Idle", inter=blind), 100), "sensor")
        self.assertEqual(kind("OnlyBx", reason(9.0, "Idle", store="Reached"), 600), "store-max")

    def test_unknown_is_never_green(self):
        self.assertEqual(kind("OnlyCostos", "something new, anti-seize Pass", 5), "unknown")


class Verdict(unittest.TestCase):
    def test_enough_good_days(self):
        lines = []
        for d in range(1, 17):
            lines += stamped(d, bx=300 if d % 2 else 60)
        log = read(lines)
        self.assertTrue(log.stamped)
        verdict, _, missing, have, days = judge(log)
        self.assertEqual((verdict, missing), (OK, []))
        # The last day ends at 23:00 with its last status line: watched for
        # 23 h, still complete.
        self.assertEqual(have["complete days"][0], 16)
        # The totals of a day are those of "day before", counted once.
        self.assertEqual(days[3]["bx"], 300)
        self.assertEqual(days[3]["only_costos"], 9)
        self.assertAlmostEqual(days[3]["agree"], 100 * (1 - 9 / 1440), 3)

    def test_too_few_days(self):
        verdict, _, missing, *_ = judge(read(stamped(1) + stamped(2)))
        self.assertEqual(verdict, LOOK)
        self.assertEqual(len(missing), 3)

    def test_a_gap_is_not_watched(self):
        """Off for a day in between: the time isn't counted."""
        again = "2026-12-03T00:00:00Z shadow mode: http://localhost:11110/"
        log = read([*stamped(1), again, *stamped(3)])
        self.assertEqual(log.starts, 2)
        self.assertEqual([d["date"].day for d in judge(log)[4]], [1, 3])

    def test_alarm_and_inhibit(self):
        log = read([
            "day 0 09:10  alarms: " + alarms(no_circulation=1),
            "day 0 10:00  S1  69.2 S2  56.1 pump   0 %  ALARM " + alarms(no_circulation=1),
            *difference("OnlyBx", reason(13.3, "Running", extra=", INHIBITED"), 185)])
        verdict, worst, *_ = judge(log)
        # The repeated status line doesn't count again.
        self.assertEqual((verdict, worst[BAD]), (BAD, 2))

    def test_sensor_faults_by_length(self):
        def fault(end):
            return judge(read([
                "day 0 09:10  alarms: " + alarms(sensor="Some((0, ReadError))"),
                f"day 0 {end}  alarms: " + alarms()]))[1][LOOK]
        self.assertEqual(fault("09:11"), 0)
        self.assertEqual(fault("09:40"), 1)

    def test_cut_off_by_a_stop(self):
        log = read([difference("OnlyBx", reason(4.8, "Idle"), 0, at="10:00")[0], "day 0 10:15  S1  50.0 S2  50.0"])
        self.assertEqual(judge(log)[0], BAD)
        self.assertEqual(log.differences[0]["seconds"], 900)

    def test_trouble_and_journal_format(self):
        log = Log()
        p = "2026-12-22T01:30:00+0100 pi costosd[812]: "
        log.feed([p + "shadow mode: http://localhost:11110/",
                  p + "<4>the last run didn't stop cleanly (power cut, crash, kill or the stall guard)",
                  p + "thread 'main' panicked at src/main.rs:1:1:"])
        self.assertEqual([(t.day, t.hour, r) for t, r, _, _ in log.trouble], [(22, 0, LOOK), (22, 0, BAD)])

    def test_the_report_prints(self):
        out = []
        self.assertEqual(report(read(stamped(1) + difference("OnlyBx", reason(4.8, "Idle"), 400)), out.append), BAD)
        self.assertIn("BX on, CoSTOS off for over 5 min", "\n".join(out))


if __name__ == "__main__":
    unittest.main()
