// The events page (costos-web page::events): the server prints each
// time in UTC; this turns them into the browser's local time, which is
// what a person reads ("08:59", not "07:59 UTC"). Without JavaScript the
// UTC times stay, and the column heading says so.
"use strict";
document.addEventListener("DOMContentLoaded", () => {
  const pad = (n) => String(n).padStart(2, "0");
  for (const t of document.querySelectorAll("table.events time[datetime]")) {
    const ms = Number(t.getAttribute("datetime"));
    if (!Number.isFinite(ms)) continue;
    const d = new Date(ms);
    t.textContent =
      `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ` +
      `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
    t.title = new Date(ms).toISOString();
  }
  const tz = document.querySelector("table.events th .tz");
  if (tz) tz.textContent = "";
});
