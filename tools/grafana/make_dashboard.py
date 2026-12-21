#!/usr/bin/env python3
"""Builds tools/grafana/costos-dashboard.json, the Grafana dashboard for the
costos_* series in VictoriaMetrics (ARCHITECTURE 6.5).

Why a generator: a dashboard JSON is thousands of lines of layout noise;
the panels below are the part worth reading and changing. Run it after a
change and commit both files:

    python3 tools/grafana/make_dashboard.py
    python3 tools/grafana/check_dashboard.py http://localhost:8428   # every query

The dashboard has one variable, the data source (`ds`, any Prometheus-type
data source: VictoriaMetrics is one), so it works imported by hand and
provisioned from a file. Units, colours and thresholds follow the web
interface: the same names for S1-S10, the same 90 °C store maximum and
130 °C collector emergency as reference lines.

The BX's series (`vbus2influx_*`) only show where vbus2influx writes to
the same VictoriaMetrics (shadow mode and before); everything else comes
from CoSTOS alone. Series of the HAT (watchdog, 1-Wire, S1 front end) and
of the Pi (`costos_pi_*`) are empty until CoSTOS runs on the HAT.
"""

import json
import pathlib

OUT = pathlib.Path(__file__).with_name("costos-dashboard.json")

# The data source every panel uses: the dashboard variable.
DS = {"type": "prometheus", "uid": "${ds}"}

# Sensor names as on the web interface (costos-web, the overview).
SENSORS = {
    "01": "S1 collector",
    "02": "S2 store bottom",
    "03": "S3 store top",
    "04": "S4 flow",
    "05": "S5 return",
    "06": "S6 to store",
    "07": "S7 to house",
    "08": "S8 house return",
    "09": "S9 cold water",
    "10": "S10 hot water",
}

_ids = iter(range(1, 1000))


def target(expr, legend, ref=None, **extra):
    """One query of a panel."""
    t = {
        "datasource": DS,
        "expr": expr,
        "legendFormat": legend,
        "refId": ref or chr(ord("A") + extra.pop("_n", 0)),
        "range": True,
    }
    t.update(extra)
    return t


def targets(pairs):
    """Queries from (expr, legend) pairs, refIds A, B, …"""
    return [target(e, l, _n=i) for i, (e, l) in enumerate(pairs)]


def panel(kind, title, grid, tg, desc="", unit=None, **fc):
    """A panel at grid (x, y, w, h) with the field config in fc."""
    x, y, w, h = grid
    defaults = {"custom": {}}
    if unit:
        defaults["unit"] = unit
    for k in ("min", "max", "decimals", "thresholds", "mappings", "color"):
        if k in fc:
            defaults[k] = fc.pop(k)
    if "custom" in fc:
        defaults["custom"] = fc.pop("custom")
    p = {
        "id": next(_ids),
        "type": kind,
        "title": title,
        "description": desc,
        "datasource": DS,
        "gridPos": {"x": x, "y": y, "w": w, "h": h},
        "targets": tg,
        "fieldConfig": {"defaults": defaults, "overrides": fc.pop("overrides", [])},
        "options": fc.pop("options", {}),
    }
    p.update(fc)
    return p


def steps(*pairs):
    """Thresholds: (value or None for the base, colour)."""
    return {
        "mode": "absolute",
        "steps": [{"value": v, "color": c} for v, c in pairs],
    }


def row(title, y, collapsed=False):
    return {
        "id": next(_ids),
        "type": "row",
        "title": title,
        "collapsed": collapsed,
        "gridPos": {"x": 0, "y": y, "w": 24, "h": 1},
        "panels": [],
    }


def lines(fill=0, stack=False, bars=False, points="never", span=True):
    """Time series style: thin lines, gaps bridged up to 2 minutes (the
    pump-dependent series are not written while the pump is off)."""
    c = {
        "drawStyle": "bars" if bars else "line",
        "lineWidth": 2 if not bars else 1,
        "fillOpacity": fill if not bars else 80,
        "showPoints": points,
        "spanNulls": 120000 if span else False,
        "axisBorderShow": False,
        "lineInterpolation": "linear",
    }
    if stack:
        c["stacking"] = {"mode": "normal", "group": "A"}
    return c


TS_OPTS = {
    "legend": {"displayMode": "list", "placement": "bottom", "showLegend": True},
    "tooltip": {"mode": "multi", "sort": "none"},
}

STAT_OPTS = {
    "reduceOptions": {"calcs": ["lastNotNull"], "fields": "", "values": False},
    "colorMode": "value",
    "graphMode": "area",
    "textMode": "value_and_name",
    "justifyMode": "auto",
    "orientation": "auto",
}


def hline(value, name, color):
    """A dashed reference line (a constant query), like the store maximum."""
    return {
        "matcher": {"id": "byName", "options": name},
        "properties": [
            {"id": "color", "value": {"mode": "fixed", "fixedColor": color}},
            {"id": "custom.lineStyle", "value": {"fill": "dash", "dash": [8, 6]}},
            {"id": "custom.lineWidth", "value": 1},
        ],
    }


def by_name(name, **props):
    return {
        "matcher": {"id": "byName", "options": name},
        "properties": [{"id": k.replace("__", "."), "value": v} for k, v in props.items()],
    }


def build():
    panels = []
    y = 0

    # ---- Now: the overview's numbers -------------------------------
    panels.append(row("Now", y))
    y += 1
    temp_steps = steps((None, "blue"), (40, "green"), (70, "orange"), (90, "red"))
    for i, (sensor, name) in enumerate([("01", "Collector (S1)"), ("03", "Store top (S3)"), ("02", "Store bottom (S2)")]):
        panels.append(
            panel(
                "stat", name, (i * 4, y, 4, 4),
                targets([(f"costos_temperature_{sensor}", name)]),
                unit="celsius", decimals=1, thresholds=temp_steps, options=STAT_OPTS,
            )
        )
    panels.append(
        panel(
            "stat", "Pump", (12, y, 3, 4),
            targets([("costos_PWM_0_10V_A", "Pump")]),
            desc="Speed now, %. Manual mode shows on the right.",
            unit="percent", decimals=0, min=0, max=100,
            thresholds=steps((None, "text"), (1, "green")), options=STAT_OPTS,
        )
    )
    panels.append(
        panel(
            "stat", "Heat output", (15, y, 3, 4),
            # Not written while the pump is off: no value then is 0 W.
            targets([("sum(costos_heat_power_w) or vector(0)", "Heat output")]),
            desc="Into the store now (negative: the loop takes heat out). 0 W while the pump is off.",
            unit="watt", decimals=0, thresholds=steps((None, "text"), (100, "orange")), options=STAT_OPTS,
        )
    )
    panels.append(
        panel(
            "stat", "Heat today", (18, y, 3, 4),
            targets([("increase(costos_heat_wh_total[$__range]) / 1000", "Heat today")]),
            desc="Into the store since midnight (the counter CoSTOS keeps across restarts).",
            unit="kwatth", decimals=2, thresholds=steps((None, "orange")),
            options={**STAT_OPTS, "graphMode": "none"},
            timeFrom="now/d", hideTimeOverride=True,
        )
    )
    alarm_map = [
        {"type": "value", "options": {"0": {"text": "OK", "color": "green"}, "1": {"text": "ALARM", "color": "red"}}},
    ]
    panels.append(
        panel(
            "stat", "Alarm / inhibit / manual", (21, y, 3, 4),
            targets([
                ("max(costos_alarm{kind!=\"store_max\"}) or vector(0)", "Alarm"),
                ("costos_inhibit", "Inhibit"),
                ("costos_manual_active", "Manual"),
            ]),
            desc="Alarm: any alarm except the store-maximum notice. Inhibit: the pump held off until acknowledged (Settings → Alarms). Manual: someone runs the pump by hand.",
            mappings=[
                {"type": "value", "options": {"0": {"text": "no", "color": "green"}, "1": {"text": "YES", "color": "red"}}},
            ],
            thresholds=steps((None, "green"), (1, "red")),
            options={**STAT_OPTS, "graphMode": "none", "textMode": "value_and_name", "orientation": "vertical"},
        )
    )
    y += 4

    # ---- Temperatures ------------------------------------------------
    panels.append(row("Temperatures", y))
    y += 1
    solar = [(f"costos_temperature_{n}", SENSORS[n]) for n in ("01", "02", "03", "04", "05")]
    panels.append(
        panel(
            "timeseries", "Solar loop", (0, y, 16, 9),
            targets(solar + [
                ("costos_setting_store_max_celsius", "store maximum"),
            ]),
            desc="S1-S5 as CoSTOS reads them (S1 with its offset). Dashed: the store maximum in force.",
            unit="celsius", decimals=1, custom=lines(),
            overrides=[hline(90, "store maximum", "red")],
            options=TS_OPTS,
        )
    )
    panels.append(
        panel(
            "timeseries", "Heating circuit and fresh water (measured only)", (16, y, 8, 9),
            targets([(f"costos_temperature_{n}", SENSORS[n]) for n in ("06", "07", "08", "09", "10")]),
            desc="S6-S8 heat pump and house, S9/S10 the fresh-water coil (with the HAT). They don't control anything.",
            unit="celsius", decimals=1, custom=lines(), options=TS_OPTS,
        )
    )
    y += 9

    # ---- Pump and control ------------------------------------------
    panels.append(row("Pump and control", y))
    y += 1
    panels.append(
        panel(
            "timeseries", "Pump speed: CoSTOS, requested, BX, manual", (0, y, 12, 8),
            targets([
                ("costos_PWM_0_10V_A", "CoSTOS"),
                ("costos_requested_percent", "requested (before the supervisor)"),
                ("vbus2influx_PWM_0_10V_A", "BX"),
                ("costos_manual_percent >= 0", "manual mode"),
            ]),
            desc="Requested above CoSTOS: the safety supervisor reduced it. BX: only where vbus2influx writes to the same VictoriaMetrics.",
            unit="percent", min=0, max=100, decimals=0, custom=lines(),
            overrides=[
                by_name("requested (before the supervisor)", **{"custom__lineStyle": {"fill": "dash", "dash": [4, 4]}}),
                by_name("manual mode", color={"mode": "fixed", "fixedColor": "purple"}),
            ],
            options=TS_OPTS,
        )
    )
    panels.append(
        panel(
            "timeseries", "ΔT collector - store", (12, y, 12, 8),
            targets([
                ("costos_delta_t", "ΔT"),
                ("costos_setting_delta_t_on_k", "on"),
                ("costos_setting_delta_t_off_k", "off"),
                ("costos_setting_speed_setpoint_k", "speed setpoint"),
            ]),
            desc="The ΔT the control uses, with the switch-on, switch-off and speed-control setpoints in force.",
            unit="kelvin", decimals=1, custom=lines(),
            overrides=[hline(0, "on", "green"), hline(0, "off", "red"), hline(0, "speed setpoint", "blue")],
            options=TS_OPTS,
        )
    )
    y += 8
    panels.append(
        panel(
            "state-timeline", "Control and safety", (0, y, 24, 7),
            targets([
                ("costos_delta_t_status", "ΔT control"),
                ("costos_speed_status", "speed control"),
                ("costos_anti_seize", "anti-seize"),
                ("costos_store_max_reached", "store maximum"),
                ("max(costos_alarm{kind!=\"store_max\"})", "alarm"),
                ("costos_inhibit", "inhibit"),
                ("max({__name__=~\"costos_safety_.*\"})", "safety intervention"),
                ("costos_manual_active", "manual mode"),
            ]),
            desc="What the control did, and when the safety supervisor, an alarm or manual mode stepped in.",
            mappings=[],
            overrides=[
                {"matcher": {"id": "byName", "options": "ΔT control"}, "properties": [{"id": "mappings", "value": [{"type": "value", "options": {
                    "0": {"text": "idle", "color": "transparent"}, "1": {"text": "started", "color": "green"},
                    "2": {"text": "running", "color": "green"}, "3": {"text": "held: flow/return", "color": "yellow"},
                    "4": {"text": "held: min run", "color": "yellow"}, "5": {"text": "stopped", "color": "transparent"},
                    "6": {"text": "below collector min", "color": "transparent"}, "7": {"text": "sensor fault", "color": "red"}}}]}]},
                {"matcher": {"id": "byName", "options": "speed control"}, "properties": [{"id": "mappings", "value": [{"type": "value", "options": {
                    "0": {"text": "off", "color": "transparent"}, "1": {"text": "starting", "color": "blue"}, "2": {"text": "controlling", "color": "green"}}}]}]},
                {"matcher": {"id": "byName", "options": "anti-seize"}, "properties": [{"id": "mappings", "value": [{"type": "value", "options": {
                    "0": {"text": "-", "color": "transparent"}, "1": {"text": "run", "color": "blue"}, "2": {"text": "purge", "color": "blue"}}}]}]},
                {"matcher": {"id": "byRegexp", "options": "store maximum|alarm|inhibit|safety intervention|manual mode"}, "properties": [{"id": "mappings", "value": [{"type": "value", "options": {
                    "0": {"text": "-", "color": "transparent"}, "1": {"text": "on", "color": "red"}}}]}]},
                {"matcher": {"id": "byName", "options": "store maximum"}, "properties": [{"id": "mappings", "value": [{"type": "value", "options": {
                    "0": {"text": "-", "color": "transparent"}, "1": {"text": "reached", "color": "orange"}}}]}]},
                {"matcher": {"id": "byName", "options": "manual mode"}, "properties": [{"id": "mappings", "value": [{"type": "value", "options": {
                    "0": {"text": "-", "color": "transparent"}, "1": {"text": "manual", "color": "purple"}}}]}]},
            ],
            options={"showValue": "never", "mergeValues": True, "rowHeight": 0.8, "alignValue": "left",
                     "legend": {"showLegend": False}, "tooltip": {"mode": "single"}},
        )
    )
    y += 7

    # ---- Energy -------------------------------------------------------
    panels.append(row("Energy", y))
    y += 1
    panels.append(
        panel(
            "timeseries", "Heat output", (0, y, 12, 8),
            targets([("costos_heat_power_w", "into the store")]),
            desc="From the flow table and S4 - S5 while the pump runs (not written while it is off).",
            unit="watt", decimals=0, custom=lines(fill=20, span=False), options=TS_OPTS,
        )
    )
    panels.append(
        panel(
            "timeseries", "Store content", (12, y, 12, 8),
            targets([
                ("costos_store_content_kwh", "content"),
                ("costos_store_mean_celsius", "mean temperature"),
            ]),
            desc="Energy in the store above 20 °C, from S2, S3 and the store's shape (Settings → System → Store).",
            unit="kwatth", decimals=1, custom=lines(fill=10),
            overrides=[by_name("mean temperature", unit="celsius", **{"custom__axisPlacement": "right"})],
            options=TS_OPTS,
        )
    )
    y += 8
    daily = {"interval": "1d"}
    panels.append(
        panel(
            "timeseries", "Per day: heat, pump electricity", (0, y, 12, 8),
            [
                target("increase(costos_heat_wh_total[1d]) / 1000", "heat into the store", "A", interval="1d"),
                target("increase(costos_pump_wh_total[1d]) / 1000", "pump electricity", "B", interval="1d"),
            ],
            desc="Daily totals from CoSTOS's counters (days in UTC, as VictoriaMetrics aligns steps: 1-2 h off midnight).",
            unit="kwatth", decimals=2, custom=lines(bars=True), options=TS_OPTS,
            timeFrom="30d",
        )
    )
    panels.append(
        panel(
            "timeseries", "Per day: pump hours, starts", (12, y, 12, 8),
            [
                target("increase(costos_pump_seconds_total[1d]) / 3600", "pump hours", "A", interval="1d"),
                target("increase(costos_starts_total[1d])", "starts", "B", interval="1d"),
            ],
            desc="Many starts for few hours: the ΔT setpoints may be too close together.",
            decimals=1, custom=lines(bars=True),
            overrides=[by_name("starts", unit="none", decimals=0, **{"custom__axisPlacement": "right"})],
            options=TS_OPTS, timeFrom="30d",
        )
    )
    y += 8

    # ---- Shadow mode --------------------------------------------------
    panels.append(row("Shadow mode: CoSTOS against the BX", y, collapsed=True))
    shadow = [
        panel(
            "stat", "Today", (0, y + 1, 8, 6),
            targets([
                ("costos_shadow_agree_today_percent", "agree"),
                ("costos_shadow_differences_today", "differences"),
                ("costos_shadow_only_costos_today_minutes", "CoSTOS only, min"),
                ("costos_shadow_only_bx_today_minutes", "BX only, min"),
                ("costos_shadow_no_bx_data_today_minutes", "no BX data, min"),
                ("costos_shadow_speed_diff_today_percent", "speed CoSTOS - BX, %"),
            ]),
            desc="The day's comparison, as on the overview in shadow mode.",
            decimals=1, thresholds=steps((None, "text")),
            options={**STAT_OPTS, "graphMode": "none"},
        ),
        panel(
            "state-timeline", "Who runs the pump", (8, y + 1, 16, 6),
            targets([("costos_shadow_class", "pump")]),
            desc="Both off, both on, only CoSTOS, only the BX, or no BX data.",
            mappings=[{"type": "value", "options": {
                "0": {"text": "both off", "color": "transparent"}, "1": {"text": "both on", "color": "green"},
                "2": {"text": "CoSTOS only", "color": "orange"}, "3": {"text": "BX only", "color": "blue"},
                "4": {"text": "no BX data", "color": "red"}}}],
            options={"showValue": "never", "mergeValues": True, "rowHeight": 0.8,
                     "legend": {"showLegend": False}, "tooltip": {"mode": "single"}},
        ),
        panel(
            "timeseries", "Collector: CoSTOS (with offset) and BX", (0, y + 7, 12, 8),
            targets([
                ("costos_temperature_01", "CoSTOS S1"),
                ("vbus2influx_temperature_01", "BX S1"),
            ]),
            desc="The gap is S1's offset (reference installation +8 K): the BX decides on the raw reading.",
            unit="celsius", decimals=1, custom=lines(), options=TS_OPTS,
        ),
        panel(
            "timeseries", "vbus2influx", (12, y + 7, 12, 8),
            targets([
                ("costos_vbus_data_age_seconds", "data age"),
                ("increase(costos_vbus_unusable_seconds_total[$__rate_interval])", "unusable seconds"),
            ]),
            desc="How fresh the BX's data is; CoSTOS treats it as stale after 60 s.",
            unit="s", decimals=0, custom=lines(),
            thresholds=steps((None, "green"), (60, "red")), options=TS_OPTS,
        ),
    ]
    panels[-1]["panels"] = shadow
    y += 1

    # ---- HAT and health ---------------------------------------------
    panels.append(row("HAT, watchdog and health", y, collapsed=True))
    health = [
        panel(
            "stat", "Watchdog", (0, y + 1, 8, 5),
            targets([
                ("costos_watchdog_selftest_ok", "self-test"),
                ("costos_watchdog_selftest_age_seconds / 3600", "last test, h ago"),
                ("costos_heartbeat_beating", "heartbeat"),
                ("costos_pwm_trip", "output tripped"),
            ]),
            desc="Self-test at every start and every night. Tripped: the pump output is held off until a restart.",
            decimals=1,
            overrides=[
                {"matcher": {"id": "byRegexp", "options": "self-test|heartbeat"}, "properties": [{"id": "mappings", "value": [{"type": "value", "options": {
                    "0": {"text": "FAILED", "color": "red"}, "1": {"text": "ok", "color": "green"}}}]}]},
                {"matcher": {"id": "byName", "options": "output tripped"}, "properties": [{"id": "mappings", "value": [{"type": "value", "options": {
                    "0": {"text": "no", "color": "green"}, "1": {"text": "TRIPPED", "color": "red"}}}]}]},
                by_name("last test, h ago", thresholds=steps((None, "green"), (48, "orange"))),
            ],
            options={**STAT_OPTS, "graphMode": "none"},
        ),
        panel(
            "bargauge", "1-Wire faults in the range", (8, y + 1, 8, 5),
            # keep_metric_names (VictoriaMetrics): without it `increase`
            # drops the names and the nine series collide.
            targets([("increase({__name__=~\"costos_onewire_faults_s[0-9]+_total\"}[$__range]) keep_metric_names", "{{__name__}}")]),
            desc="CRC errors and missed conversions per sensor; hundreds point at a cable or a probe.",
            decimals=0, min=0, thresholds=steps((None, "green"), (1, "yellow"), (100, "red")),
            overrides=[],
            options={"reduceOptions": {"calcs": ["lastNotNull"], "fields": "", "values": False},
                     "orientation": "horizontal", "displayMode": "basic", "showUnfilled": True},
            transformations=[{"id": "renameByRegex", "options": {"regex": "costos_onewire_faults_(s[0-9]+)_total", "renamePattern": "$1"}}],
        ),
        panel(
            "timeseries", "S1 front end", (16, y + 1, 8, 5),
            targets([
                ("costos_s1_ohms", "S1 Ω"),
                ("costos_s1_rejected_share * 100", "windows rejected, %"),
            ]),
            desc="The Pt1000's resistance and the share of measurement windows thrown away (interference).",
            decimals=1, custom=lines(),
            overrides=[by_name("windows rejected, %", unit="percent", **{"custom__axisPlacement": "right"})],
            options=TS_OPTS,
        ),
        panel(
            "timeseries", "Pump signal readback", (0, y + 6, 8, 6),
            targets([
                ("costos_PWM_0_10V_A", "set"),
                ("costos_pwm_readback_percent", "measured"),
            ]),
            desc="The PWM the HAT measures on its own output against the duty set.",
            unit="percent", min=0, max=100, decimals=0, custom=lines(), options=TS_OPTS,
        ),
        panel(
            "timeseries", "Metrics buffer", (8, y + 6, 8, 6),
            targets([
                ("costos_metrics_waiting", "waiting samples"),
                ("costos_metrics_buffer_bytes", "buffer bytes"),
                ("increase(costos_metrics_dropped_total[$__rate_interval])", "dropped"),
            ]),
            desc="Grows while VictoriaMetrics can't be reached; sent in order once it can (the gap fills in afterwards).",
            decimals=0, custom=lines(),
            overrides=[by_name("buffer bytes", unit="bytes", **{"custom__axisPlacement": "right"})],
            options=TS_OPTS,
        ),
        panel(
            "timeseries", "Host and timing", (16, y + 6, 8, 6),
            targets([
                ("costos_pi_cpu_celsius", "Pi CPU °C"),
                ("costos_tick_late_ms", "second started late, ms"),
                ("costos_cycle_ms", "cycle, ms"),
                ("costos_pi_throttled > bool 0", "throttled / under-voltage"),
            ]),
            desc="The Pi's temperature and power (only on a Pi), and how punctual the control second is.",
            decimals=1, custom=lines(), options=TS_OPTS,
        ),
    ]
    panels[-1]["panels"] = health
    y += 1

    return {
        "__inputs": [],
        "title": "CoSTOS",
        "uid": "costos",
        "description": "CoSTOS solar thermal controller: the costos_* series in VictoriaMetrics (github.com/isarrider/CoSTOS, ARCHITECTURE 6.5).",
        "tags": ["costos", "solar", "victoriametrics"],
        "timezone": "browser",
        "editable": True,
        "graphTooltip": 1,
        "refresh": "30s",
        "time": {"from": "now-24h", "to": "now"},
        "schemaVersion": 39,
        "version": 1,
        "links": [],
        "annotations": {"list": [
            {
                "builtIn": 1, "datasource": {"type": "grafana", "uid": "-- Grafana --"},
                "enable": True, "hide": True, "iconColor": "rgba(0, 211, 255, 1)",
                "name": "Annotations & Alerts", "type": "dashboard",
            },
            {
                # A marker wherever the settings in force changed.
                "datasource": DS, "enable": True, "iconColor": "purple",
                "name": "Settings changed",
                "expr": "changes(costos_settings_revision[2m]) > 0",
                "step": "60s", "titleFormat": "Settings changed", "textFormat": "revision {{value}}",
            },
        ]},
        "templating": {"list": [
            {
                "name": "ds", "label": "Data source", "type": "datasource",
                "query": "prometheus", "current": {}, "hide": 0, "refresh": 1,
                "regex": "", "includeAll": False, "multi": False, "options": [],
            },
        ]},
        "panels": panels,
    }


if __name__ == "__main__":
    OUT.write_text(json.dumps(build(), indent=2, ensure_ascii=False) + "\n")
    print(f"wrote {OUT}")
