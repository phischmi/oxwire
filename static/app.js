// Theme handling (light / dark / system). Loaded in <head> to avoid flashing.
(function () {
  var KEY = "oxwire-theme";
  var root = document.documentElement;
  var stored = null;
  try { stored = localStorage.getItem(KEY); } catch (e) {}
  if (stored === "light" || stored === "dark") root.setAttribute("data-theme", stored);

  function current() {
    var t = root.getAttribute("data-theme");
    if (t) return t;
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }

  // The theme-color metas follow the system scheme; a theme picked with the
  // toggle overrides them so the status bar matches the page.
  var BAR = { light: "#ffffff", dark: "#171a21" };
  function syncBar() {
    if (!root.getAttribute("data-theme")) return;
    var metas = document.querySelectorAll('meta[name="theme-color"]');
    for (var i = 0; i < metas.length; i++) metas[i].setAttribute("content", BAR[current()]);
  }

  document.addEventListener("DOMContentLoaded", function () {
    var btn = document.getElementById("theme-toggle");
    if (!btn) return;
    var paint = function () { btn.textContent = current() === "dark" ? "☀︎" : "☾"; syncBar(); };
    paint();
    btn.addEventListener("click", function () {
      var next = current() === "dark" ? "light" : "dark";
      root.setAttribute("data-theme", next);
      try { localStorage.setItem(KEY, next); } catch (e) {}
      paint();
    });
  });
})();

// Keyboard shortcuts. Press "?" for the overview. Elements opt in with
// data-kb="…" attributes in the templates; nothing here knows the URLs.
(function () {
  var de = (document.documentElement.lang || "de").indexOf("de") === 0;
  var HELP = [
    [de ? "Überall" : "Everywhere", [
      ["g h", de ? "Übersicht" : "Dashboard"],
      ["g a", de ? "Artikel" : "Articles"],
      ["g s", de ? "Gemerkt" : "Starred"],
      ["g f", "Feeds"],
      ["g d", "Digests"],
      ["/", de ? "Suchen" : "Search"],
      ["?", de ? "Diese Hilfe" : "This help"]
    ]],
    [de ? "Artikelliste" : "Article list", [
      ["j / k", de ? "Nächster / vorheriger Artikel" : "Next / previous article"],
      ["o, Enter", de ? "Artikel öffnen" : "Open article"],
      ["v", de ? "Original in neuem Tab" : "Original in new tab"],
      ["m", de ? "Gelesen / ungelesen" : "Read / unread"],
      ["s", de ? "Merken" : "Star"],
      ["n", de ? "Ältere laden" : "Load older"],
      ["Shift+A", de ? "Alle als gelesen markieren" : "Mark all as read"]
    ]],
    [de ? "Lesen" : "Reading", [
      ["j / k", de ? "Älterer / neuerer Artikel" : "Older / newer article"],
      ["n", de ? "Nächster ungelesener" : "Next unread"],
      ["u, Esc", de ? "Zurück zur Liste" : "Back to list"],
      ["v", de ? "Original in neuem Tab" : "Original in new tab"],
      ["f", de ? "Vollständigen Artikel laden" : "Load full article"],
      ["m", de ? "Als ungelesen markieren" : "Mark unread"],
      ["s", de ? "Merken" : "Star"]
    ]]
  ];
  var GOTO = { h: "/", a: "/articles", s: "/articles?view=starred", f: "/feeds", d: "/digests" };

  function $(sel, root) { return (root || document).querySelector(sel); }
  function kb(name, root) { return $('[data-kb="' + name + '"]', root); }
  function items() { return Array.prototype.slice.call(document.querySelectorAll("ul.list > li.article")); }

  var focusedId = null;
  function focused() {
    return focusedId ? document.getElementById(focusedId) : null;
  }
  function focusItem(li) {
    var old = focused();
    if (old) old.classList.remove("kb-focus");
    if (!li) { focusedId = null; return; }
    focusedId = li.id;
    li.classList.add("kb-focus");
    li.scrollIntoView({ block: "nearest" });
  }
  function move(step) {
    var list = items();
    if (!list.length) return;
    var i = list.indexOf(focused());
    i = i < 0 ? (step > 0 ? 0 : list.length - 1) : Math.max(0, Math.min(list.length - 1, i + step));
    focusItem(list[i]);
  }
  function click(el) { if (el) { el.click(); return true; } return false; }
  function follow(el) { if (el && el.href) { window.location.href = el.href; return true; } return false; }

  function toggleHelp() {
    var box = document.getElementById("kb-help");
    if (box) { box.remove(); return; }
    box = document.createElement("div");
    box.id = "kb-help";
    box.className = "kb-help";
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-label", de ? "Tastenkürzel" : "Keyboard shortcuts");
    var inner = document.createElement("div");
    inner.className = "card";
    var h = document.createElement("h2");
    h.textContent = de ? "Tastenkürzel" : "Keyboard shortcuts";
    inner.appendChild(h);
    HELP.forEach(function (group) {
      var h3 = document.createElement("h3");
      h3.textContent = group[0];
      inner.appendChild(h3);
      var table = document.createElement("table");
      table.className = "small";
      group[1].forEach(function (row) {
        var tr = document.createElement("tr");
        var th = document.createElement("th");
        row[0].split(/(, | \/ | )/).forEach(function (part) {
          if (/^(, | \/ | )$/.test(part)) { th.appendChild(document.createTextNode(part)); return; }
          var k = document.createElement("kbd");
          k.textContent = part;
          th.appendChild(k);
        });
        var td = document.createElement("td");
        td.textContent = row[1];
        tr.appendChild(th); tr.appendChild(td);
        table.appendChild(tr);
      });
      inner.appendChild(table);
    });
    box.appendChild(inner);
    box.addEventListener("click", function (e) { if (e.target === box) box.remove(); });
    document.body.appendChild(box);
  }

  function search() {
    var q = document.getElementById("q");
    if (!q) { window.location.href = "/articles?view=all"; return; }
    var d = q.closest("details");
    if (d) d.open = true;
    q.focus();
    q.select();
  }

  var pendingG = 0;
  document.addEventListener("keydown", function (e) {
    if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
    var t = e.target;
    if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) {
      if (e.key === "Escape") t.blur();
      return;
    }
    var key = e.key;
    // Enter on a focused link or button keeps its normal meaning.
    if (key === "Enter" && t && /^(A|BUTTON)$/.test(t.tagName)) return;
    var help = document.getElementById("kb-help");
    if (help && (key === "Escape" || key === "?")) { help.remove(); e.preventDefault(); return; }

    if (pendingG && Date.now() - pendingG < 1500) {
      pendingG = 0;
      if (GOTO[key]) { window.location.href = GOTO[key]; e.preventDefault(); }
      return;
    }
    pendingG = 0;

    var reading = !!kb("back");
    var li = focused();
    var done = true;
    switch (key) {
      case "?": toggleHelp(); break;
      case "/": search(); break;
      case "g": pendingG = Date.now(); break;
      case "j":
        if (reading) done = follow(kb("older"));
        else move(1);
        break;
      case "k":
        if (reading) done = follow(kb("newer"));
        else move(-1);
        break;
      case "o": case "Enter":
        done = !reading && follow(kb("open", li));
        break;
      case "v":
        var orig = kb("original", reading ? null : li);
        if (orig) window.open(orig.href, "_blank", "noopener,noreferrer");
        else done = false;
        break;
      case "m": done = click(kb("read", reading ? null : li)); break;
      case "s": done = click(kb("star", reading ? null : li)); break;
      case "f": done = reading && click(kb("fulltext")); break;
      case "n": done = reading ? follow(kb("next-unread")) : follow(kb("more")); break;
      case "u": case "Escape":
        if (reading) done = follow(kb("back"));
        else { focusItem(null); done = key === "Escape"; }
        break;
      case "A": done = !reading && click(kb("mark-all")); break;
      default: done = false;
    }
    if (done) e.preventDefault();
  });

  // htmx replaces list items after read/star: keep the highlight.
  // (htmx:load fires on the new element; afterSwap targets the removed one.)
  document.addEventListener("htmx:load", function () {
    var li = focused();
    if (li) li.classList.add("kb-focus");
  });
})();

// Digest pictures are loaded from the publishers' sites: drop a picture
// that fails instead of leaving an empty frame.
document.addEventListener("error", function (e) {
  var img = e.target;
  if (!img || img.tagName !== "IMG") return;
  var frame = img.closest(".digest-media, .digest-row .thumb");
  if (frame) frame.remove();
}, true);
