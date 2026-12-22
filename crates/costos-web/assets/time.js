// Times on every page (costos-web timefmt.rs, ARCHITECTURE 6.3 "Time").
//
// CoSTOS works in UTC. Each time on a page is a <time datetime="…Z"
// data-f="…"> (or, in the SVG diagram, an element with data-time and
// data-f); the server's text is in the configured zone with its
// abbreviation, so the page reads correctly without JavaScript. This file
// rewrites every such time in the zone the settings ask for:
// <meta name="costos-tz" content="browser"> for the browser's own zone
// (the default), or an IANA name such as "Europe/Berlin". Times that
// arrive later (the live overview, new events) are converted as they
// appear. history.js formats its axis with window.CoSTOS.timeText, so the
// charts follow the same rule.
"use strict";
(function () {
  const meta = document.querySelector('meta[name="costos-tz"]');
  const setting = meta ? meta.content : "browser";
  // undefined = the browser's own zone.
  const zone = setting === "browser" ? undefined : setting;
  let fmt;
  try {
    fmt = new Intl.DateTimeFormat("en-GB", {
      timeZone: zone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    });
  } catch (e) {
    // A zone this browser doesn't know: keep the server's texts.
    return;
  }
  const zoneName = zone || fmt.resolvedOptions().timeZone || "local time";

  // The parts of an instant in the chosen zone.
  function parts(ms) {
    const o = {};
    for (const p of fmt.formatToParts(new Date(ms))) o[p.type] = p.value;
    return o;
  }

  // "hm" 14:05, "hms" 14:05:07, "d" 2026-12-22, "dm" 22.12.,
  // "dt" 2026-12-22 14:05, "dts" 2026-12-22 14:05:07.
  function timeText(ms, f) {
    const p = parts(ms);
    const hm = `${p.hour}:${p.minute}`;
    const date = `${p.year}-${p.month}-${p.day}`;
    switch (f) {
      case "hm": return hm;
      case "hms": return `${hm}:${p.second}`;
      case "d": return date;
      case "dm": return `${p.day}.${p.month}.`;
      case "dts": return `${date} ${hm}:${p.second}`;
      default: return `${date} ${hm}`;
    }
  }

  // Midnight before `ms` in the chosen zone (the charts align their
  // ticks to it): the zone's offset from the parts of the instant.
  function zoneMidnight(ms) {
    const p = parts(ms);
    const asUtc = Date.UTC(+p.year, +p.month - 1, +p.day, +p.hour, +p.minute, +p.second);
    const offset = asUtc - Math.floor(ms / 1000) * 1000;
    const local = ms + offset;
    return ms - (((local % 86400000) + 86400000) % 86400000);
  }

  function convert(el, iso) {
    const ms = Date.parse(iso);
    if (!Number.isFinite(ms)) return;
    el.textContent = timeText(ms, el.getAttribute("data-f"));
    // The exact instant on hover, in UTC.
    el.setAttribute("title", new Date(ms).toISOString().replace(".000Z", "Z"));
  }

  function localize(root) {
    if (root.matches) {
      if (root.matches("time[datetime][data-f]")) convert(root, root.getAttribute("datetime"));
      else if (root.matches("[data-time][data-f]")) convert(root, root.getAttribute("data-time"));
    }
    for (const t of root.querySelectorAll("time[datetime][data-f]")) {
      convert(t, t.getAttribute("datetime"));
    }
    for (const t of root.querySelectorAll("[data-time][data-f]")) {
      convert(t, t.getAttribute("data-time"));
    }
    // "Times in Europe/Berlin" notes.
    for (const n of root.querySelectorAll("[data-tz-name]")) n.textContent = zoneName;
  }

  window.CoSTOS = Object.assign(window.CoSTOS || {}, {
    timeText,
    zoneMidnight,
    timeZoneName: zoneName,
  });

  document.addEventListener("DOMContentLoaded", () => {
    localize(document);
    new MutationObserver((changes) => {
      for (const c of changes) {
        for (const n of c.addedNodes) if (n.nodeType === 1) localize(n);
      }
    }).observe(document.body, { childList: true, subtree: true });
  });
})();
