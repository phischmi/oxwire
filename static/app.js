// Theme handling: "system" (default) follows the device's light/dark
// setting live, "light" and "dark" override it. Loaded in <head> to avoid
// flashing.
(function () {
  var KEY = "oxwire-theme";
  var AUTO = '<svg class="icon-auto" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6.25" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M8 1.75a6.25 6.25 0 0 0 0 12.5z" fill="currentColor"/></svg>';
  var ICON = { system: AUTO, light: "☀︎", dark: "☾" };
  var BAR = { light: "#ffffff", dark: "#171a21" };
  var root = document.documentElement;
  var media = window.matchMedia("(prefers-color-scheme: dark)");

  function mode() {
    var m = null;
    try { m = localStorage.getItem(KEY); } catch (e) {}
    return m === "light" || m === "dark" ? m : "system";
  }
  function effective(m) {
    return m === "system" ? (media.matches ? "dark" : "light") : m;
  }

  // The theme-color metas carry media queries for the system scheme; an
  // explicit mode overrides both so the status bar matches the page.
  function syncBar(m) {
    var metas = document.querySelectorAll('meta[name="theme-color"]');
    for (var i = 0; i < metas.length; i++) {
      var meta = metas[i];
      if (!meta.dataset.color) meta.dataset.color = meta.getAttribute("content");
      meta.setAttribute("content", m === "system" ? meta.dataset.color : BAR[m]);
    }
  }

  function apply(m) {
    if (m === "system") root.removeAttribute("data-theme");
    else root.setAttribute("data-theme", m);
    syncBar(m);
    var btn = document.getElementById("theme-toggle");
    if (btn) {
      btn.innerHTML = ICON[m];
      var label = btn.getAttribute("aria-label").split(":")[0] + ": " + (btn.dataset["label" + m.charAt(0).toUpperCase() + m.slice(1)] || m);
      btn.title = label;
      btn.setAttribute("aria-label", label);
    }
    var choices = document.querySelectorAll("[data-theme-choice]");
    for (var i = 0; i < choices.length; i++) {
      var on = choices[i].getAttribute("data-theme-choice") === m;
      choices[i].classList.toggle("primary", on);
      choices[i].setAttribute("aria-pressed", on ? "true" : "false");
    }
  }

  function choose(m) {
    try {
      if (m === "system") localStorage.removeItem(KEY);
      else localStorage.setItem(KEY, m);
    } catch (e) {}
    apply(m);
  }

  apply(mode());
  // Switching the theme in another tab, or the device switching between day
  // and night, updates this page too.
  window.addEventListener("storage", function (e) { if (e.key === KEY) apply(mode()); });
  if (media.addEventListener) media.addEventListener("change", function () { apply(mode()); });

  document.addEventListener("DOMContentLoaded", function () {
    apply(mode());
    var btn = document.getElementById("theme-toggle");
    if (btn) btn.addEventListener("click", function () {
      // system -> the opposite of what the system shows -> the other one -> system
      var m = mode(), sys = effective("system");
      var other = sys === "dark" ? "light" : "dark";
      choose(m === "system" ? other : m === other ? sys : "system");
    });
    document.addEventListener("click", function (e) {
      var c = e.target.closest && e.target.closest("[data-theme-choice]");
      if (c) choose(c.getAttribute("data-theme-choice"));
    });
  });
})();

// Keyboard shortcuts. Press "?" for the overview. Elements opt in with
// data-kb="…" attributes in the templates; nothing here knows the URLs.
(function () {
  // Texts come from locales/*.yml via <script id="i18n-kb"> in base.html.
  var L = {};
  try { L = JSON.parse(document.getElementById("i18n-kb").textContent); } catch (e) {}
  function tr(k) { return L[k] || k; }
  var HELP = [
    [tr("everywhere"), [
      ["g h", tr("dashboard")],
      ["g a", tr("articles")],
      ["g s", tr("starred")],
      ["g f", "Feeds"],
      ["g d", "Digests"],
      ["/", tr("search")],
      ["?", tr("this_help")]
    ]],
    [tr("article_list"), [
      ["j / k", tr("next_prev_article")],
      ["o, Enter", tr("open_article")],
      ["v", tr("original_new_tab")],
      ["m", tr("toggle_read")],
      ["s", tr("star")],
      ["n", tr("load_older")],
      ["Shift+A", tr("mark_all_read")]
    ]],
    [tr("reading"), [
      ["j / k", tr("older_newer_article")],
      ["n", tr("next_unread")],
      ["u, Esc", tr("back_to_list")],
      ["v", tr("original_new_tab")],
      ["f", tr("load_full_article")],
      ["m", tr("mark_unread")],
      ["s", tr("star")]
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
    box.setAttribute("aria-label", tr("title"));
    var inner = document.createElement("div");
    inner.className = "card";
    var h = document.createElement("h2");
    h.textContent = tr("title");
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
        done = !reading && click(kb("open", li));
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

// Article list: coming back from an article shows it as read instead of
// dropping it from the unread list. `seen` in the address tells the server
// since when; it is set when an article is opened, so the back button finds
// it too. A page restored from memory is reloaded for the new read state.
(function () {
  document.addEventListener("click", function (e) {
    var a = e.target.closest && e.target.closest('li.article a[href^="/articles/"]');
    var list = a && a.closest("ul[data-seen]");
    if (!list) return;
    var url = new URL(location.href);
    if (url.searchParams.has("seen")) return;
    url.searchParams.set("seen", list.dataset.seen);
    history.replaceState(history.state, "", url);
  }, true);
  window.addEventListener("pageshow", function (e) {
    if (e.persisted && document.querySelector("li.article")) location.reload();
  });
})();

// Statistics: tooltip for chart marks. data-tip holds a heading line and the
// value below it.
(function () {
  var tip = null;
  function show(g, x, y) {
    if (!tip) {
      tip = document.createElement("div");
      tip.className = "chart-tip";
      tip.append(document.createElement("span"), document.createElement("strong"));
      document.body.appendChild(tip);
    }
    var lines = g.getAttribute("data-tip").split("\n");
    tip.firstChild.textContent = lines[0];
    tip.lastChild.textContent = lines[1];
    tip.hidden = false;
    var w = tip.offsetWidth, h = tip.offsetHeight;
    var left = x + 14 + w > innerWidth ? x - 14 - w : x + 14;
    tip.style.left = Math.max(4, left) + "px";
    tip.style.top = Math.max(4, Math.min(y - h / 2, innerHeight - h - 4)) + "px";
  }
  function hide() { if (tip) tip.hidden = true; }
  function onPointer(e) {
    var g = e.target.closest && e.target.closest(".chart [data-tip]");
    if (g) show(g, e.clientX, e.clientY); else hide();
  }
  document.addEventListener("pointermove", onPointer);
  document.addEventListener("pointerdown", onPointer);
  document.addEventListener("scroll", hide, true);
})();

// Digest pictures are loaded from the publishers' sites: drop a picture
// that fails instead of leaving an empty frame.
document.addEventListener("error", function (e) {
  var img = e.target;
  if (!img || img.tagName !== "IMG") return;
  var frame = img.closest(".digest-media, .digest-row .thumb");
  if (frame) frame.remove();
}, true);

// Push notifications: the service worker is registered on every page so it
// stays current; the settings card turns notifications on or off for this
// device.
(function () {
  if (!("serviceWorker" in navigator) || !window.isSecureContext) return;
  navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(function () {});

  document.addEventListener("DOMContentLoaded", function () {
    var box = document.getElementById("push-box");
    if (!box) return;
    var el = function (id) { return document.getElementById(id); };
    var show = function (id, on) { el(id).hidden = !on; };
    if (!("PushManager" in window) || !("Notification" in window)) {
      show("push-unsupported", true);
      return;
    }
    function key() {
      var s = box.dataset.key.replace(/-/g, "+").replace(/_/g, "/");
      var raw = atob(s + "===".slice((s.length + 3) % 4));
      var out = new Uint8Array(raw.length);
      for (var i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
      return out;
    }
    function post(url, body) {
      return fetch(url, {
        method: "POST", credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body)
      }).then(function (r) { if (!r.ok) throw new Error("HTTP " + r.status); });
    }
    function render(sub) {
      var denied = Notification.permission === "denied";
      show("push-denied", denied && !sub);
      show("push-active", !!sub);
      show("push-on", !sub && !denied);
      show("push-off", !!sub);
    }
    function current() {
      return navigator.serviceWorker.ready.then(function (reg) {
        return reg.pushManager.getSubscription().then(function (sub) { return { reg: reg, sub: sub }; });
      });
    }
    function subscribe(reg) {
      return reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key() });
    }
    current().then(function (c) {
      render(c.sub);
      // Keep the server's list in step (e.g. after its database was reset).
      if (c.sub) post("/push/subscribe", c.sub.toJSON()).catch(function () {});
    });
    el("push-on").addEventListener("click", function () {
      var btn = this;
      btn.disabled = true;
      Notification.requestPermission().then(function (perm) {
        if (perm !== "granted") { render(null); return; }
        return current().then(function (c) {
          return subscribe(c.reg).catch(function () {
            // Subscribed with another server key before: start over.
            return c.reg.pushManager.getSubscription()
              .then(function (old) { return old && old.unsubscribe(); })
              .then(function () { return subscribe(c.reg); });
          });
        }).then(function (sub) {
          return post("/push/subscribe", sub.toJSON()).then(function () { location.reload(); });
        });
      }).catch(function (err) { alert(err.message || err); })
        .then(function () { btn.disabled = false; });
    });
    el("push-off").addEventListener("click", function () {
      current().then(function (c) {
        if (!c.sub) return;
        var endpoint = c.sub.endpoint;
        return c.sub.unsubscribe().then(function () {
          return post("/push/unsubscribe", { endpoint: endpoint });
        });
      }).then(function () { location.reload(); });
    });
  });
})();
