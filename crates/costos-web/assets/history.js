/* CoSTOS history charts (ARCHITECTURE 7, slice 3).
 *
 * Reads CoSTOS's own in-memory history from /api/history (the last
 * installation.history_days, every second) and, where VictoriaMetrics is
 * set up (data-long="1"), the longer ranges from /api/history/long (read
 * only, up to a year, see vmhistory.rs). Both answer the same JSON. Draws
 * charts on one shared time axis, as small multiples (never two y-scales
 * in one chart):
 *
 *   1. Temperatures, °C: S1 … S8 (sensors without any value are left out)
 *   2. Pump speed, %:    CoSTOS commanded, requested (dashed), the BX
 *                        (shadow mode only)
 *   3. Heat output, W
 *
 * Periods with an alarm or the pump inhibit are shaded in all three.
 *
 * Interaction: one crosshair across all charts, snapped to the nearest
 * point, with one tooltip listing every series at that time (mouse,
 * touch, and the arrow keys once a chart has focus). Legend entries
 * toggle their series. A preset row picks the range; the page refetches
 * every 60 s (a long range: every 10 min, the server keeps its answer for
 * 5 min anyway) and keeps the old drawing (dimmed) while loading. A table
 * view below gives every value without hovering.
 *
 * Plain JavaScript, no build, no library: SVG drawn by hand, like the
 * system diagram. Every label is inserted with textContent.
 */
(function () {
  "use strict";

  const root = document.getElementById("history");
  if (!root) return;
  const capacityS = Number(root.dataset.capacity || 0);
  // VictoriaMetrics set up: the ranges beyond capacityS come from there.
  const long = root.dataset.long === "1";

  const SVGNS = "http://www.w3.org/2000/svg";
  const TEMPS = [
    ["S1", "collector"], ["S2", "store bottom"], ["S3", "store top"],
    ["S4", "flow"], ["S5", "return"], ["S6", "to store"],
    ["S7", "to house"], ["S8", "house return"], ["S9", "cold water"],
    ["S10", "hot water"],
  ];
  // Categorical slots in their fixed order (validated palette, style.css).
  const slot = (i) => "var(--series-" + (i + 1) + ")";

  const PRESETS = [
    ["1 h", 3600], ["6 h", 6 * 3600], ["24 h", 86400],
    ["7 days", 7 * 86400], ["31 days", 31 * 86400],
  ];
  // Only from VictoriaMetrics: beyond what CoSTOS keeps itself.
  const LONG_PRESETS = [["90 days", 90 * 86400], ["1 year", 365 * 86400]];

  // --- state -------------------------------------------------------------
  let rangeS = Math.min(86400, capacityS);
  let data = null; // the last /api/history answer
  let hidden = new Set(); // series keys switched off in the legend
  let cursor = null; // index into data.t
  let charts = []; // per chart: { def, svg, x, ys, ... }

  // --- elements ----------------------------------------------------------
  const presetRow = root.querySelector(".presets");
  const chartBox = root.querySelector(".charts");
  const status = root.querySelector(".hstatus");
  const tip = root.querySelector(".htip");
  const tableBox = root.querySelector("details.htable");

  if (capacityS <= 0 && !long) {
    status.textContent =
      "No history is kept. Set the days on Settings -> Installation.";
    return;
  }
  if (capacityS <= 0) rangeS = 7 * 86400;

  // Presets up to the history length kept, plus "all" when it is longer
  // than the last preset that fits. With VictoriaMetrics, the longer
  // presets too; they are marked (a different source, coarser steps).
  const presets = PRESETS.filter(([, s]) => s <= capacityS);
  if (capacityS > 0 && !presets.some(([, s]) => s === capacityS)) {
    presets.push(["all " + fmtSpan(capacityS), capacityS]);
  }
  if (long) {
    for (const p of PRESETS.concat(LONG_PRESETS)) {
      if (p[1] > capacityS) presets.push(p);
    }
  }
  for (const [label, s] of presets) {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = label;
    b.dataset.seconds = String(s);
    if (s > capacityS) {
      b.classList.add("vm");
      b.title = "from VictoriaMetrics";
    }
    b.addEventListener("click", () => {
      rangeS = s;
      load();
    });
    presetRow.appendChild(b);
  }

  function markPreset() {
    for (const b of presetRow.querySelectorAll("button")) {
      b.setAttribute("aria-pressed", String(Number(b.dataset.seconds) === rangeS));
    }
  }

  // --- formatting --------------------------------------------------------
  function fmtSpan(s) {
    return s % 86400 === 0 ? s / 86400 + " days" : Math.round(s / 3600) + " h";
  }
  // What one point stands for: "10 s", "30 min", "6 h", "1 day".
  function fmtStep(s) {
    if (s >= 86400) return s / 86400 + (s === 86400 ? " day" : " days");
    if (s >= 3600) return s / 3600 + " h";
    return s >= 60 ? s / 60 + " min" : s + " s";
  }
  function two(n) {
    return String(n).padStart(2, "0");
  }
  // withDate: false "14:05", true "03.12. 14:05", "date" "03.12." (axis
  // labels over months, where the time of day is always 00:00). In the
  // zone the display settings ask for (time.js), like every time on the
  // pages; without time.js, the browser's local time.
  const C = window.CoSTOS || {};
  function fmtTime(ms, withDate) {
    let hm, dm;
    if (C.timeText) {
      hm = C.timeText(ms, "hm");
      dm = C.timeText(ms, "dm");
    } else {
      const d = new Date(ms);
      hm = two(d.getHours()) + ":" + two(d.getMinutes());
      dm = two(d.getDate()) + "." + two(d.getMonth() + 1) + ".";
    }
    if (withDate === "date") return dm;
    return withDate ? dm + " " + hm : hm;
  }
  function year(ms) {
    return C.timeText ? C.timeText(ms, "d").slice(0, 4) : String(new Date(ms).getFullYear());
  }
  function fmtNum(v, digits) {
    return v === null || v === undefined || Number.isNaN(v) ? "–" : v.toFixed(digits);
  }

  // "Nice" tick values for a range (1, 2, 5 × 10^n steps).
  function ticks(lo, hi, want) {
    const span = hi - lo || 1;
    const raw = span / Math.max(1, want);
    const mag = Math.pow(10, Math.floor(Math.log10(raw)));
    const step = [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw) || raw;
    const out = [];
    for (let v = Math.ceil(lo / step) * step; v <= hi + step * 1e-9; v += step) {
      out.push(Math.round(v / step) * step);
    }
    return out;
  }

  // Time ticks at whole minutes/hours/days in the shown zone.
  function timeTicks(t0, t1, want) {
    const steps = [60, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400,
      172800, 604800, 1209600, 2419200, 4838400].map((s) => s * 1000);
    const raw = (t1 - t0) / Math.max(1, want);
    const step = steps.find((s) => s >= raw) || steps[steps.length - 1];
    // Align to midnight in the shown zone so "06:00" lands on 06:00.
    let start;
    if (C.zoneMidnight) {
      start = C.zoneMidnight(t0);
    } else {
      const mid = new Date(t0);
      mid.setHours(0, 0, 0, 0);
      start = mid.getTime();
    }
    const out = [];
    for (let t = start; t <= t1; t += step) if (t >= t0) out.push(t);
    return out;
  }

  // --- chart definitions -------------------------------------------------
  function defs(d) {
    // Ten sensors don't fit one chart (eight distinguishable colours at
    // most), so two: the solar loop and the store (S1-S5), and the
    // measured-only heating and fresh water (S6-S10). Each has its own
    // legend and uses the colours in the same fixed order, so a sensor
    // keeps its colour whatever else is shown.
    const temp = (i, c) => ({
      key: "t" + i, label: TEMPS[i][0] + " " + TEMPS[i][1], color: slot(c),
      values: d.temps[i], digits: 1, unit: "°C",
    });
    const present = (s) => s.values.some((v) => v !== null);
    const solar = [0, 1, 2, 3, 4].map((i) => temp(i, i)).filter(present);
    const house = [5, 6, 7, 8, 9].map((i) => temp(i, i - 5)).filter(present);
    const speed = [
      { key: "speed", label: "CoSTOS", color: slot(0), values: d.speed, digits: 0, unit: "%" },
      { key: "req", label: "requested", color: slot(1), values: d.requested, digits: 0,
        unit: "%", dash: true },
    ];
    if (d.bx_speed.some((v) => v !== null)) {
      speed.push({ key: "bx", label: "BX", color: slot(2), values: d.bx_speed, digits: 0, unit: "%" });
    }
    return [
      { id: "temps", title: "Solar loop and store", unit: "°C", height: 220, series: solar },
      ...(house.length > 0
        ? [{ id: "house", title: "Heating and fresh water (measured only)", unit: "°C",
          height: 180, series: house }]
        : []),
      { id: "speed", title: "Pump speed", unit: "%", height: 150, series: speed, min: 0, max: 100 },
      { id: "heat", title: "Heat output", unit: "W", height: 150, floor: 0, minTop: 100,
        series: [{ key: "heat", label: "heat output", color: slot(0), values: d.heat_w,
          digits: 0, unit: "W" }] },
    ];
  }

  // --- drawing -----------------------------------------------------------
  const M = { l: 46, r: 12, t: 8, b: 22 };

  function el(name, attrs, parent) {
    const e = document.createElementNS(SVGNS, name);
    for (const k in attrs) e.setAttribute(k, attrs[k]);
    if (parent) parent.appendChild(e);
    return e;
  }

  function draw() {
    chartBox.textContent = "";
    charts = [];
    if (!data || data.t.length === 0) {
      status.textContent = "No history yet: it fills one second at a time.";
      return;
    }
    const n = data.t.length;
    const t0 = data.t[0];
    const t1 = data.t[n - 1] + data.step_seconds * 1000;
    const withDate = t1 - t0 > 36 * 3600 * 1000;
    // Over a fortnight the axis labels are whole days: the date alone.
    const axisDate = t1 - t0 > 14 * 86400 * 1000 ? "date" : withDate;
    const width = Math.max(320, chartBox.clientWidth);
    const gapMs = data.step_seconds * 1000 * 1.5;
    // Alarm or inhibit at each point.
    const bad = data.t.map((_, i) => data.alarm[i] || data.inhibit[i]);
    const anyBad = bad.some(Boolean);

    for (const def of defs(data)) {
      const card = document.createElement("section");
      card.className = "card hchart";
      const h = document.createElement("h2");
      h.textContent = def.title + " (" + def.unit + ")";
      card.appendChild(h);

      // Legend (only with two or more series): toggles visibility.
      if (def.series.length > 1 || anyBad) {
        const lg = document.createElement("div");
        lg.className = "legend";
        if (def.series.length > 1) {
          for (const s of def.series) {
            const b = document.createElement("button");
            b.type = "button";
            b.setAttribute("aria-pressed", String(!hidden.has(s.key)));
            const key = document.createElement("span");
            key.className = "lkey" + (s.dash ? " dash" : "");
            key.style.borderColor = s.color;
            b.appendChild(key);
            b.appendChild(document.createTextNode(s.label));
            b.addEventListener("click", () => {
              if (hidden.has(s.key)) hidden.delete(s.key);
              else hidden.add(s.key);
              draw();
            });
            lg.appendChild(b);
          }
        }
        if (anyBad) {
          const a = document.createElement("span");
          a.className = "lalarm";
          const sw = document.createElement("span");
          sw.className = "lswatch";
          a.appendChild(sw);
          a.appendChild(document.createTextNode("alarm or pump inhibited"));
          lg.appendChild(a);
        }
        card.appendChild(lg);
      }

      const H = def.height;
      const svg = el("svg", {
        viewBox: "0 0 " + width + " " + H, width: width, height: H,
        class: "hsvg", tabindex: "0", role: "img",
        "aria-label": def.title + ", use the arrow keys to read values",
      });
      card.appendChild(svg);
      chartBox.appendChild(card);

      const shown = def.series.filter((s) => !hidden.has(s.key));
      let lo = def.min !== undefined ? def.min : Infinity;
      let hi = def.max !== undefined ? def.max : -Infinity;
      for (const s of shown) {
        for (const v of s.values) {
          if (v === null) continue;
          if (def.min === undefined) lo = Math.min(lo, v);
          if (def.max === undefined) hi = Math.max(hi, v);
        }
      }
      // `floor`: include this value, but go below it when the data does
      // (a short negative heat flow when a cold pipe is pushed through).
      if (def.floor !== undefined) lo = Math.min(lo, def.floor);
      if (!Number.isFinite(lo) || !Number.isFinite(hi)) { lo = 0; hi = 1; }
      // `minTop`: an all-zero day shows "0 … 100 W", not "0 … 1 W".
      if (def.minTop !== undefined) hi = Math.max(hi, def.minTop);
      if (hi - lo < 1e-6) hi = lo + 1;
      const yt = ticks(lo, hi, Math.round(H / 45));
      lo = Math.min(lo, yt[0]);
      hi = Math.max(hi, yt[yt.length - 1]);
      const pw = width - M.l - M.r;
      const ph = H - M.t - M.b;
      const x = (t) => M.l + ((t - t0) / (t1 - t0)) * pw;
      const y = (v) => M.t + (1 - (v - lo) / (hi - lo)) * ph;

      // Alarm bands, behind everything.
      if (anyBad) {
        let i = 0;
        while (i < n) {
          if (!bad[i]) { i++; continue; }
          let j = i;
          while (j + 1 < n && bad[j + 1]) j++;
          const xa = x(data.t[i]);
          const xb = x(data.t[j] + data.step_seconds * 1000);
          el("rect", { x: xa, y: M.t, width: Math.max(1, xb - xa), height: ph, class: "hband" }, svg);
          i = j + 1;
        }
      }
      // Grid and y labels.
      for (const v of yt) {
        el("line", { x1: M.l, x2: width - M.r, y1: y(v), y2: y(v), class: "hgrid" }, svg);
        const tx = el("text", { x: M.l - 6, y: y(v) + 4, class: "hlabel", "text-anchor": "end" }, svg);
        tx.textContent = String(v);
      }
      // Time labels (only on the last chart, the axes are shared).
      const last = def.id === "heat";
      for (const t of timeTicks(t0, t1, Math.round(pw / 90))) {
        el("line", { x1: x(t), x2: x(t), y1: M.t, y2: M.t + ph, class: "hgrid" }, svg);
        if (last) {
          const tx = el("text", { x: x(t), y: H - 6, class: "hlabel", "text-anchor": "middle" }, svg);
          tx.textContent = fmtTime(t, axisDate);
        }
      }
      el("line", { x1: M.l, x2: width - M.r, y1: M.t + ph, y2: M.t + ph, class: "haxis" }, svg);

      // Lines: a missing value or a time gap breaks the line.
      for (const s of shown) {
        let d = "";
        let pen = false;
        for (let i = 0; i < n; i++) {
          const v = s.values[i];
          if (v === null || (i > 0 && data.t[i] - data.t[i - 1] > gapMs)) pen = false;
          if (v === null) continue;
          const px = x(data.t[i] + data.step_seconds * 500); // bucket middle
          d += (pen ? "L" : "M") + px.toFixed(1) + " " + y(v).toFixed(1);
          pen = true;
        }
        el("path", {
          d, class: "hline" + (s.dash ? " dash" : ""), style: "stroke:" + s.color,
        }, svg);
      }
      const cross = el("line", { x1: 0, x2: 0, y1: M.t, y2: M.t + ph, class: "hcross" }, svg);
      cross.style.display = "none";
      const dots = shown.map((s) => {
        const c = el("circle", { r: 4, class: "hdot", style: "fill:" + s.color }, svg);
        c.style.display = "none";
        return { s, c };
      });
      const chart = { def, svg, x, y, cross, dots, t0, t1, pw };
      charts.push(chart);
      hookPointer(chart);
    }
    if (cursor !== null) showCursor(cursor, null);
  }

  // --- crosshair and tooltip ---------------------------------------------
  function indexAt(chart, clientX) {
    const r = chart.svg.getBoundingClientRect();
    const px = ((clientX - r.left) / r.width) * chart.svg.viewBox.baseVal.width;
    const t = chart.t0 + ((px - M.l) / chart.pw) * (chart.t1 - chart.t0);
    // Binary search for the nearest bucket middle.
    const half = data.step_seconds * 500;
    let a = 0, b = data.t.length - 1;
    while (a < b) {
      const m = (a + b) >> 1;
      if (data.t[m] + half < t) a = m + 1; else b = m;
    }
    if (a > 0 && Math.abs(data.t[a - 1] + half - t) < Math.abs(data.t[a] + half - t)) a--;
    return a;
  }

  function hookPointer(chart) {
    const move = (ev) => showCursor(indexAt(chart, ev.clientX), ev);
    chart.svg.addEventListener("pointermove", move);
    chart.svg.addEventListener("pointerdown", move);
    chart.svg.addEventListener("pointerleave", () => hideCursor());
    chart.svg.addEventListener("keydown", (ev) => {
      if (!data) return;
      const n = data.t.length;
      let i = cursor === null ? n - 1 : cursor;
      if (ev.key === "ArrowLeft") i = Math.max(0, i - 1);
      else if (ev.key === "ArrowRight") i = Math.min(n - 1, i + 1);
      else if (ev.key === "Home") i = 0;
      else if (ev.key === "End") i = n - 1;
      else if (ev.key === "Escape") { hideCursor(); return; }
      else return;
      ev.preventDefault();
      showCursor(i, null, chart);
    });
    chart.svg.addEventListener("blur", () => hideCursor());
  }

  function hideCursor() {
    cursor = null;
    tip.hidden = true;
    for (const c of charts) {
      c.cross.style.display = "none";
      for (const d of c.dots) d.c.style.display = "none";
    }
  }

  function showCursor(i, ev, focusChart) {
    cursor = i;
    const tm = data.t[i] + data.step_seconds * 500;
    for (const c of charts) {
      const px = c.x(tm);
      c.cross.setAttribute("x1", px);
      c.cross.setAttribute("x2", px);
      c.cross.style.display = "";
      for (const d of c.dots) {
        const v = d.s.values[i];
        if (v === null) { d.c.style.display = "none"; continue; }
        d.c.setAttribute("cx", px);
        d.c.setAttribute("cy", c.y(v));
        d.c.style.display = "";
      }
    }
    // One tooltip, every series: values first, names second.
    tip.textContent = "";
    const head = document.createElement("div");
    head.className = "thead";
    const step = data.step_seconds;
    head.textContent = fmtTime(data.t[i], data.step_seconds >= 86400 ? "date" : true) +
      (step > 1 ? "  (" + fmtStep(step) + " mean)" : "");
    tip.appendChild(head);
    if (data.alarm[i] || data.inhibit[i]) {
      const a = document.createElement("div");
      a.className = "talarm";
      a.textContent = data.inhibit[i] ? "⚠ pump inhibited" : "⚠ alarm";
      tip.appendChild(a);
    }
    for (const c of charts) {
      for (const s of c.def.series) {
        if (hidden.has(s.key)) continue;
        const row = document.createElement("div");
        row.className = "trow";
        const k = document.createElement("span");
        k.className = "lkey" + (s.dash ? " dash" : "");
        k.style.borderColor = s.color;
        const v = document.createElement("strong");
        v.textContent = fmtNum(s.values[i], s.digits) + " " + s.unit;
        const l = document.createElement("span");
        l.textContent = s.label;
        row.append(k, v, l);
        tip.appendChild(row);
      }
    }
    tip.hidden = false;
    // Place it beside the pointer (or the crosshair), inside the page.
    const box = root.getBoundingClientRect();
    let cx, cy;
    if (ev) { cx = ev.clientX; cy = ev.clientY; }
    else {
      const c = focusChart || charts[0];
      const r = c.svg.getBoundingClientRect();
      cx = r.left + (c.x(tm) / c.svg.viewBox.baseVal.width) * r.width;
      cy = r.top + 20;
    }
    const tw = tip.offsetWidth;
    let left = cx - box.left + 14;
    if (left + tw > box.width) left = cx - box.left - tw - 14;
    tip.style.left = Math.max(0, left) + "px";
    tip.style.top = (cy - box.top + 10) + "px";
  }

  // --- table view --------------------------------------------------------
  function fillTable() {
    if (!tableBox.open || !data) return;
    const wrap = tableBox.querySelector(".twrap");
    wrap.textContent = "";
    const all = [];
    for (const def of defs(data)) for (const s of def.series) all.push(s);
    const table = document.createElement("table");
    const hr = table.createTHead().insertRow();
    for (const name of ["time"].concat(all.map((s) => s.label + " (" + s.unit + ")"), ["alarm"])) {
      const th = document.createElement("th");
      th.textContent = name;
      hr.appendChild(th);
    }
    const body = table.createTBody();
    for (let i = data.t.length - 1; i >= 0; i--) {
      const r = body.insertRow();
      r.insertCell().textContent = fmtTime(data.t[i], true);
      for (const s of all) r.insertCell().textContent = fmtNum(s.values[i], s.digits);
      r.insertCell().textContent = data.inhibit[i] ? "inhibited" : data.alarm[i] ? "alarm" : "";
    }
    wrap.appendChild(table);
  }
  tableBox.addEventListener("toggle", fillTable);

  // --- loading -----------------------------------------------------------
  // A newer load (a click on another range) wins: the older request is
  // aborted and its answer, should it still come, ignored. A year from
  // VictoriaMetrics can take seconds, and the button clicked meanwhile
  // must be the one whose charts appear.
  let loading = false;
  let lastLoad = 0;
  let seq = 0;
  let ctrl = null;
  async function load() {
    const my = ++seq;
    if (ctrl) ctrl.abort();
    ctrl = new AbortController();
    const signal = ctrl.signal;
    loading = true;
    lastLoad = Date.now();
    markPreset();
    root.classList.add("loading");
    // Beyond what CoSTOS keeps itself: VictoriaMetrics (read only).
    const fromVm = rangeS > capacityS;
    // About a point per pixel; from VictoriaMetrics at most 400, so a
    // year is daily means (12 h points would zigzag between morning and
    // afternoon) and 90 days are 6 h ones (the server rounds the step up
    // to a whole minute, hour or day).
    const points = Math.min(fromVm ? 400 : 1200,
      Math.max(120, Math.round(chartBox.clientWidth || 720)));
    const url = (fromVm ? "/api/history/long" : "/api/history") +
      "?seconds=" + rangeS + "&points=" + points;
    if (fromVm) status.textContent = "Asking VictoriaMetrics …";
    try {
      const r = await fetch(url, { signal });
      // The server's own words (VictoriaMetrics' error, a refused token).
      if (!r.ok) throw new Error(r.status + " " + ((await r.text()) || r.statusText));
      const fresh = await r.json();
      if (my !== seq) return; // a newer load took over
      data = fresh;
      // Over two months the dates get their year ("15.12.2025 – …").
      const longSpan = rangeS > 60 * 86400;
      const fmtEnd = (ms) => longSpan
        ? fmtTime(ms, "date") + year(ms)
        : fmtTime(ms, true);
      const span = data.t.length
        ? fmtEnd(data.t[0]) + " – " + fmtEnd(data.t[data.t.length - 1])
        : "";
      const st = data.step_seconds;
      const kept = data.kept_seconds >= 86400
        ? (data.kept_seconds / 86400).toFixed(1) + " days"
        : (data.kept_seconds / 3600).toFixed(1) + " h";
      status.textContent = span + (st > 1
        ? "  ·  each point is the mean of " +
          fmtStep(st)
        : "") + (fromVm
        ? "  ·  from VictoriaMetrics"
        : "  ·  kept: " + kept + " in " + (data.memory_bytes / 1e6).toFixed(2) + " MB");
      cursor = null;
      tip.hidden = true;
      draw();
      fillTable();
    } catch (e) {
      if (my !== seq) return; // aborted by a newer load: not an error
      if (fromVm) {
        // Don't leave the last range's charts standing as if they were this one.
        data = null;
        draw();
      }
      status.textContent = (fromVm ? "Could not read VictoriaMetrics: " : "Could not load the history: ") +
        e.message;
    } finally {
      if (my === seq) {
        root.classList.remove("loading");
        loading = false;
      }
    }
  }

  let resizeTimer = 0;
  window.addEventListener("resize", () => {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(draw, 150);
  });
  // Every minute; a range from VictoriaMetrics every ten (its points are
  // hours apart, and each refresh is ten queries there).
  // A refresh never interrupts a load still running.
  setInterval(() => {
    if (loading) return;
    if (rangeS <= capacityS || Date.now() - lastLoad >= 600000) load();
  }, 60000);
  load();
})();
