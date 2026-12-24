/*! Ace Controls for Tauri and Electron apps. https://controls.acemedia.ninja/windows/
 *
 * Turns ordinary buttons into Ace Controls keys, so app markup stays short:
 *
 *   <button data-ace>Play</button>
 *   <button data-ace="small ghost">Cancel</button>
 *   <span class="nav"><button data-ace="round" data-glyph="close" aria-label="Close"></button></span>
 *
 * Inputs work the same way, inside an element with class="ace-controls":
 *
 *   <input data-ace placeholder="Name">   <select data-ace>...</select>   <textarea data-ace></textarea>
 *   <label><input type="checkbox" data-ace> Remember</label>
 *   <label><input type="checkbox" data-ace="switch"> Sound</label>
 *   <input type="range" data-ace>   <progress data-ace value="65" max="100"></progress>
 *
 * The element stays a native control. This file only adds the layer spans
 * and classes that vendor/controls.css (or buttons.css, for keys alone) styles. No inline styles or eval, so it runs
 * under a strict Content Security Policy (script-src 'self'; style-src 'self').
 */
(function () {
  "use strict";
  var root = document.documentElement;
  var LAYERS = ["arc-recess-socket", "arc-recess-rim", "arc-cap-glow", "arc-cap-sheen"];
  var ROUND_LAYERS = ["arc-circle-catch", "arc-circle-shade"];
  var SKINS = ["pixel", "vector", "soft", "wireframe"];
  var inkTimer = 0;

  function layer(name) {
    var span = document.createElement("span");
    span.className = name;
    span.setAttribute("aria-hidden", "true");
    return span;
  }

  function own(el, name) {
    for (var child = el.firstElementChild; child; child = child.nextElementSibling)
      if (child.classList.contains(name)) return child;
    return null;
  }

  function isKey(el) { return el.tagName === "BUTTON" || el.tagName === "A"; }

  /* Put el inside a wrapper with this class, unless it already is. */
  function well(el, tag, name) {
    var parent = el.parentNode;
    if (parent && parent.nodeType === 1 && parent.classList.contains(name)) return parent;
    var box = document.createElement(tag);
    box.className = name;
    parent.insertBefore(box, el);
    box.appendChild(el);
    return box;
  }

  function part(box, name, before) {
    var have = own(box, name.split(" ")[0]);
    if (have) return have;
    have = layer(name);
    box.insertBefore(have, before);
    return have;
  }

  /* Dress one native input, textarea, select, progress or meter in the wells that
     vendor/controls.css styles. The element itself stays native. Safe to call again. */
  function enhanceField(el) {
    var tag = el.tagName, type = (el.getAttribute("type") || "text").toLowerCase();
    var options = (el.getAttribute("data-ace") || "").toLowerCase().split(/\s+/);
    var box;
    if (!el.parentNode || (tag === "INPUT" && (type === "hidden" || type === "image"))) return;
    if (tag === "INPUT" && (type === "checkbox" || type === "radio")) {
      var toggle = type === "checkbox" && (options.indexOf("switch") >= 0 || el.getAttribute("role") === "switch");
      var radio = type === "radio";
      if (toggle) {
        el.classList.add("ace-switch");
        el.setAttribute("role", "switch");
        box = well(el, "span", "ace-toggle-well");
        part(box, "ace-pixel-seat", el);
        part(box, "ace-toggle-cap ace-physical-cap", null);
        part(box, "ace-toggle-state", null);
      } else {
        el.classList.add(radio ? "ace-radio" : "ace-check");
        box = well(el, "span", "ace-choice-well");
        box.classList.toggle("ace-choice-well--radio", radio);
        part(box, "ace-pixel-seat", el);
        part(box, radio ? "ace-physical-cap ace-physical-cap--circle" : "ace-physical-cap", null);
        part(box, "ace-choice-mark", null);
      }
      if (box.parentNode && box.parentNode.tagName === "LABEL") box.parentNode.classList.add("ace-choice");
    } else if (tag === "INPUT" && type === "range") {
      el.classList.add("ace-range");
      box = well(el, "span", "ace-range-well");
    } else if (tag === "PROGRESS" || tag === "METER") {
      el.classList.add(tag === "METER" ? "ace-meter" : "ace-progress");
      box = well(el, "span", "ace-progress-well");
    } else if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
      var action = tag === "INPUT" && (type === "button" || type === "submit" || type === "reset");
      var raised = action || (tag === "SELECT" && !el.multiple);
      el.classList.add(tag === "TEXTAREA" ? "ace-textarea" : tag === "SELECT" ? "ace-select" : "ace-input");
      if (action) el.classList.add("ace-native-action");
      box = well(el, "div", "ace-control-well");
      box.classList.toggle("ace-control-well--raised", raised);
      if (raised) part(box, "ace-physical-cap", el);
    } else return;
    if (!el.closest(".ace-controls") && window.console)
      console.warn("Ace Controls: put inputs inside an element with class=\"ace-controls\".", el);
  }

  /* Add the key layers to one button or link. Safe to call again. */
  function enhance(el) {
    if (!isKey(el)) { enhanceField(el); return; }
    var options = (el.getAttribute("data-ace") || "").toLowerCase().split(/\s+/);
    var round = options.indexOf("round") >= 0;
    el.classList.add("btn");
    el.classList.toggle("btn-small", round || options.indexOf("small") >= 0);
    el.classList.toggle("btn-ghost", options.indexOf("ghost") >= 0);
    ["theme-toggle", "arc-theme-circle"].forEach(function (name) { el.classList.toggle(name, round); });
    if (el.tagName === "BUTTON" && !el.hasAttribute("type")) el.setAttribute("type", "button");

    var text = own(el, "btn-text");
    if (!text) {
      text = document.createElement("span");
      text.className = "btn-text";
    }
    // Anything that is not one of our layers is label content.
    var loose = [];
    for (var node = el.firstChild; node; node = node.nextSibling) {
      var ours = node === text || (node.nodeType === 1 && /(^| )arc-/.test(node.className));
      if (!ours) loose.push(node);
    }
    loose.forEach(function (node) { text.appendChild(node); });

    var before = el.firstChild;
    LAYERS.concat(round ? ROUND_LAYERS : []).forEach(function (name) {
      var have = own(el, name);
      if (!have) el.insertBefore(layer(name), before);
    });
    if (!round) ROUND_LAYERS.forEach(function (name) { var have = own(el, name); if (have) have.remove(); });
    if (text.parentNode !== el || text !== el.lastChild) el.appendChild(text);

    var glyph = el.getAttribute("data-glyph");
    var mark = own(text, "ace-glyph");
    if (glyph) {
      if (!mark) { mark = document.createElement("span"); mark.className = "ace-glyph"; mark.setAttribute("aria-hidden", "true"); text.insertBefore(mark, text.firstChild); }
      mark.setAttribute("data-glyph", glyph);
    } else if (mark) mark.remove();

    // aria-pressed="true" holds the key down, for toggles.
    el.classList.toggle("arc-key-down", el.getAttribute("aria-pressed") === "true");
    if (round && !el.closest(".nav") && window.console)
      console.warn("Ace Controls: put round keys inside an element with class=\"nav\".", el);
    refreshInk();
  }

  function scan(scope) {
    if (scope.nodeType !== 1 && scope.nodeType !== 9) return;
    if (scope.nodeType === 1 && scope.hasAttribute("data-ace")) enhance(scope);
    var found = scope.querySelectorAll("[data-ace]");
    for (var i = 0; i < found.length; i++) enhance(found[i]);
    if (scope.nodeType === 9 || scope.classList.contains("ace-controls") || scope.querySelector(".ace-controls")) syncScopes();
  }

  /* controls.css reads the theme and skin from the ace-controls element itself, not from
     its ancestors. Copy the page's theme and the nearest skin onto each one, unless the
     app set that attribute there itself. */
  var managedTheme = new WeakSet(), managedSkin = new WeakSet();
  function syncScopes() {
    var scopes = document.querySelectorAll(".ace-controls");
    for (var i = 0; i < scopes.length; i++) {
      var el = scopes[i];
      if (!el.hasAttribute("data-theme")) managedTheme.add(el);
      if (managedTheme.has(el) && el.getAttribute("data-theme") !== currentTheme()) el.setAttribute("data-theme", currentTheme());
      var outer = el.parentElement && el.parentElement.closest("[data-ace-skin]");
      if (!el.hasAttribute("data-ace-skin") && outer) managedSkin.add(el);
      if (managedSkin.has(el) && outer && el.getAttribute("data-ace-skin") !== outer.getAttribute("data-ace-skin"))
        el.setAttribute("data-ace-skin", outer.getAttribute("data-ace-skin"));
    }
  }

  /* buttons.js picks black or white label ink for each cap, and redoes it when
     data-theme changes. Setting the attribute again asks it to recheck new keys. */
  function refreshInk() {
    if (inkTimer) return;
    inkTimer = requestAnimationFrame(function () {
      inkTimer = 0;
      if (root.hasAttribute("data-theme")) root.setAttribute("data-theme", root.getAttribute("data-theme"));
      else { root.setAttribute("data-theme", currentTheme()); if (followSystem) root.removeAttribute("data-theme"); }
    });
  }

  var followSystem = !root.hasAttribute("data-theme");
  var darkQuery = window.matchMedia("(prefers-color-scheme: dark)");

  function currentTheme() {
    return root.getAttribute("data-theme") || (darkQuery.matches ? "dark" : "light");
  }

  /* "dark", "light" or "system". */
  function setTheme(mode) {
    followSystem = mode !== "dark" && mode !== "light";
    if (followSystem) root.removeAttribute("data-theme"); else root.setAttribute("data-theme", mode);
    syncScopes();
    refreshInk();
  }

  /* "pixel", "vector", "soft" or "wireframe", for the whole page or one container.
     buttons.css expects the attribute on <body> or below, not on <html>. */
  function setSkin(name, scope) {
    if (SKINS.indexOf(name) < 0) throw new Error("Unknown skin: " + name);
    (scope || document.body).setAttribute("data-ace-skin", name);
    syncScopes();
    refreshInk();
  }

  /* The cap colour as #rrggbb, for the whole page or one container. Null restores the default. */
  function setAccent(colour, scope) {
    var target = (scope || root).style;
    if (colour) target.setProperty("--accent", colour); else target.removeProperty("--accent");
    refreshInk();
  }

  /* 1 is the normal size. Keys inside an element with class="ace-controls" follow it. */
  function setScale(scale, scope) {
    (scope || root).style.setProperty("--ace-control-scale", String(scale));
  }

  new MutationObserver(function (records) {
    records.forEach(function (record) {
      if (record.type === "attributes") { if (record.target.hasAttribute("data-ace")) enhance(record.target); return; }
      for (var i = 0; i < record.addedNodes.length; i++) scan(record.addedNodes[i]);
      // A framework that rewrites a key's text removes the layers. Put them back.
      var host = record.target.nodeType === 1 && record.target.closest("button[data-ace], a[data-ace]");
      if (host && !own(host, "arc-recess-rim")) enhance(host);
      else if (host && host === record.target && record.addedNodes.length && !mutedByUs(record)) enhance(host);
    });
  }).observe(root, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-ace", "data-glyph", "aria-pressed"] });

  function mutedByUs(record) {
    for (var i = 0; i < record.addedNodes.length; i++) {
      var node = record.addedNodes[i];
      if (node.nodeType !== 1 || !/(^| )(arc-|btn-text|ace-glyph)/.test(node.className)) return false;
    }
    return true;
  }

  if (darkQuery.addEventListener) darkQuery.addEventListener("change", syncScopes);

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", function () { scan(document); });
  else scan(document);

  window.AceControls = window.AceControls || {};
  window.AceControls.app = {
    version: "2026.12.24",
    enhance: enhance, scan: scan, setTheme: setTheme, setSkin: setSkin, setAccent: setAccent, setScale: setScale,
    get theme() { return currentTheme(); }
  };
})();
