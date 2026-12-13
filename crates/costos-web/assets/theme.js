// The header's light / dark / auto switch (ARCHITECTURE 10.2 W2).
//
// The choice is kept per browser in localStorage ("costos-theme": "light"
// or "dark"; absent = auto, follow the device), not in the settings of
// the installation: it is how this screen should look, not how the
// controller works, and it needs no login. The inline script in every
// page's <head> (page.rs, THEME_HEAD) applies it before the first paint;
// this file only runs the buttons. Without JavaScript the switch stays
// hidden and the page follows the device, as before.
(function () {
  "use strict";
  var KEY = "costos-theme";
  var root = document.documentElement;

  function current() {
    var t = root.getAttribute("data-theme");
    return t === "light" || t === "dark" ? t : "auto";
  }

  function apply(choice) {
    if (choice === "light" || choice === "dark") {
      root.setAttribute("data-theme", choice);
    } else {
      root.removeAttribute("data-theme");
    }
    // Storage can be off (private mode, a locked-down browser): the
    // choice then lasts for this page only, which is fine.
    try {
      if (choice === "auto") { localStorage.removeItem(KEY); } else { localStorage.setItem(KEY, choice); }
    } catch (e) { /* not kept */ }
    mark();
  }

  function mark() {
    var c = current();
    document.querySelectorAll("[data-theme-set]").forEach(function (b) {
      b.setAttribute("aria-pressed", b.getAttribute("data-theme-set") === c ? "true" : "false");
    });
  }

  document.addEventListener("DOMContentLoaded", function () {
    document.querySelectorAll(".theme").forEach(function (g) { g.hidden = false; });
    document.querySelectorAll("[data-theme-set]").forEach(function (b) {
      b.addEventListener("click", function () { apply(b.getAttribute("data-theme-set")); });
    });
    mark();
  });
})();
