#!/usr/bin/env python3
"""A stand-in for vbus2influx's web server, for rehearsing shadow mode
(ARCHITECTURE 8.11): the same JSON as the real one, fed with a recorded
BX Plus day, and able to misbehave on request.

What is copied from vbus2influx (src/main.rs, read on 22 Dec 2026):

- `GET /` returns its latest `Measurements` struct: `time` (UTC, chrono's
  RFC 3339 with nanoseconds and `Z`) and every field of the BX's packet,
  in the struct's order, always as floats;
- until the first VBus packet every value is 0.0 and `time` is the
  program's start (the all-zero placeholder);
- a new value about every 5 s, served unchanged in between;
- when the VBus goes quiet the last value stays, with its old `time`.

The recordings (tests/replay/*.csv) hold S1-S5, the pump relay and PWM A.
The other fields get what the reference installation's BX sends: S6-S8
plausible heating-circuit values, 999.9 for the open inputs, 0 for flow
and pressure.
"""

import json
import socket
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CADENCE = 5.0  # seconds between two VBus packets the BX sends


def load(path):
    """The recording as [(unix s, [s1..s5], relay, pwm)]."""
    rows = []
    with open(path) as f:
        for line in f:
            if line.startswith("#") or line.startswith("unix_s"):
                continue
            v = line.strip().split(",")
            rows.append((int(v[0]), [float(x) for x in v[1:6]], float(v[6]), float(v[7])))
    return rows


def rfc3339(t):
    """Chrono's format: nanoseconds, `Z`."""
    whole = int(t)
    ns = int((t - whole) * 1e9)
    return datetime.fromtimestamp(whole, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S") + f".{ns:09d}Z"


def measurements(t, s, relay, pwm):
    """One `Measurements` object, fields in the struct's order."""
    m = {"time": rfc3339(t)}
    for i, v in enumerate(s, 1):
        m[f"temperature_{i:02}"] = v
    m.update({
        "temperature_06": 38.5, "temperature_07": 31.2, "temperature_08": 36.9,
        "temperature_09": 999.9, "irradiation_10": 1999.0,
        "temperature_11": 999.9, "temperature_12": 999.9,
        "flow_rate_09": 0.0, "flow_rate_11": 0.0, "flow_rate_12": 0.0,
        "pressure_11": 0.0, "pressure_12": 0.0,
        "relay_01": relay, "relay_02": 0.0, "relay_03": 0.0, "relay_04": 0.0,
        "relay_05": 0.0, "PWM_0_10V_A": pwm, "PWM_0_10V_B": 0.0,
    })
    return m


def placeholder(t):
    """vbus2influx before its first packet: everything 0.0."""
    m = measurements(t, [0.0] * 5, 0.0, 0.0)
    return {k: (v if k == "time" else 0.0) for k, v in m.items()}


class FakeVbus:
    """The server. `clock()` gives the current (possibly sped-up) Unix
    time; `value(t)` the (s, relay, pwm) the BX would send at `t`. `mode`
    is what goes wrong right now (see `answer`)."""

    def __init__(self, port, clock, value):
        self.port, self.clock, self.value = port, clock, value
        self.mode = "ok"
        self.requests = 0
        self.frozen = None      # the last value while the VBus is quiet
        self.started = None
        self.server = None
        self.open = set()       # the client connections

    def body(self):
        """The JSON for now, by mode; None for "no usable answer"."""
        now = self.clock()
        packet = now - (now % CADENCE)
        s, relay, pwm = self.value(packet)
        m = measurements(packet, s, relay, pwm)
        if self.mode == "placeholder":
            return placeholder(self.started or now)
        if self.mode in ("frozen", "frozen_ahead"):
            # The last value stays; "_ahead": this machine's clock was set
            # back by an hour since.
            if self.frozen is None:
                if self.mode == "frozen_ahead":
                    m["time"] = rfc3339(packet + 3600)
                self.frozen = m
            return self.frozen
        self.frozen = None
        if self.mode == "s1_open":
            m["temperature_01"] = 888.8
        elif self.mode == "s2_short":
            m["temperature_02"] = -888.8
        elif self.mode == "null":            # serde writes NaN as null
            m["temperature_01"] = None
        elif self.mode == "missing":
            del m["temperature_02"]
        elif self.mode == "future":          # its clock is an hour ahead
            m["time"] = rfc3339(packet + 3600)
        return m

    def answer(self, h):
        """One GET, on the handler `h`."""
        self.requests += 1
        mode = self.mode
        if mode == "hang":                   # accepted, never answered
            time.sleep(5)
            return
        if mode == "slow":                   # slower than a loaded Pi
            time.sleep(0.6)
        if mode == "error500":
            h.send_response(500); h.send_header("Content-Length", "0"); h.end_headers()
            return
        if mode == "reset":                  # killed while answering
            h.connection.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, b"\1\0\0\0\0\0\0\0")
            h.connection.close(); h.close_connection = True
            return
        data = json.dumps(self.body(), separators=(",", ":")).encode()
        if mode == "html":
            data = b"<html><body>It works!</body></html>"
        if mode == "truncated":              # half the JSON, whole length
            data = data[: len(data) // 2]
        h.send_response(200)
        h.send_header("Content-Type", "application/json")
        if mode == "short_body":             # connection lost in the body
            h.send_header("Content-Length", str(len(data)))
            h.end_headers(); h.wfile.write(data[:40]); h.wfile.flush()
            h.close_connection = True
            return
        if mode == "endless":                # a body that never ends
            h.end_headers()
            try:
                for _ in range(400):
                    h.wfile.write(b"[" * 65536)
            except OSError:
                pass
            h.close_connection = True
            return
        h.send_header("Content-Length", str(len(data)))
        h.end_headers(); h.wfile.write(data)

    def start(self):
        """Listens on the port (mode "down" is stop())."""
        outer = self

        class H(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"    # keep-alive, as axum
            disable_nagle_algorithm = True

            def setup(self):
                super().setup()
                outer.open.add(self.connection)

            def finish(self):
                outer.open.discard(self.connection)
                super().finish()

            def log_message(self, *a):
                pass

            def do_GET(self):
                try:
                    outer.answer(self)
                except OSError:
                    self.close_connection = True

        class S(ThreadingHTTPServer):
            daemon_threads = True
            allow_reuse_address = True

            def handle_error(self, *a):
                pass

        self.started = self.clock()
        self.server = S(("127.0.0.1", self.port), H)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def stop(self):
        """vbus2influx gone: the port refuses connections, and the open
        ones are closed, as the kernel does when a process ends."""
        if self.server:
            for c in list(self.open):
                try:
                    c.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
            self.open.clear()
            self.server.shutdown(); self.server.server_close(); self.server = None
