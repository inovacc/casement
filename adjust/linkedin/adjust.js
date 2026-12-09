// Brought from an earlier application of the same author (its sites/linkedin/adjust.js at 6210583; operator, 2026-11-25: "lo que eliminaba esa franja roja de LinkedIn ... traer para acá"); unchanged but for the names of the function and the attributes.
// Per-site page adjustments (ROADMAP P0, operator 2026-11-15). Plain JavaScript, no dependency. The host injects it at document creation
// as `<this file>;casementAdjust(<adjust.json>);`, top frame only, when the setting of the adjustment is on.
//
// It hides what adjust.json names with injected CSS (`[data-casement-hidden]{display:none !important}`) and a MutationObserver for what the
// page inserts later. It never clicks, never navigates, never reads a cookie and never calls out.
//
// The match is structural where adjust.json gives `selectors`, else by the exact phrase: an element whose whole text is the phrase (in any
// listed language, case and spacing aside) plus at most `slack` characters (a button's label). The element hidden is the INNERMOST one that is
// the banner: the closest ancestor that holds only that text and also holds the dismiss button or is an alert or live region, else the
// text's own block element, within `levels` levels; never html, head, body, main or anything that holds `main` or a `data-view-name` element.
// Every hidden element is checked again on each mutation and shown at once when its text grows past the phrase.
function casementAdjust(config) {
  'use strict';

  var ATTR = 'data-casement-hidden';
  var BY = 'data-casement-by';
  var NEVER = { HTML: 1, HEAD: 1, BODY: 1, MAIN: 1 };

  function norm(text) {
    return String(text || '').replace(/\s+/g, ' ').trim().toLowerCase();
  }

  // The first sentence of a phrase, to find the text nodes worth a closer look.
  function lead(phrase) {
    var at = phrase.indexOf('.');
    return at > 0 ? phrase.slice(0, at) : phrase;
  }

  function fits(text, rule) {
    for (var i = 0; i < rule.phrases.length; i++) {
      var p = norm(rule.phrases[i]);
      if (text.indexOf(p) === 0 && text.length <= p.length + rule.slack) return true;
    }
    return false;
  }

  function longest(rule) {
    var max = 0;
    rule.phrases.forEach(function (p) {
      max = Math.max(max, norm(p).length);
    });
    return max + rule.slack;
  }

  // The page's own content, which is never hidden: an element that is, or holds, `main` or a feed's `data-view-name` element.
  var CONTENT = 'main, [data-view-name], header, nav, #global-nav';

  function holdsContent(el) {
    return el.matches(CONTENT) || !!el.querySelector(CONTENT);
  }

  // How an element was recognised as the banner, for the panel's /tab details: `role` (an alert or live region), `attr` (a stable attribute or
  // class of adjust.json "by_attr") or `text` (only its text matched the phrase).
  function matchesAny(el, selectors) {
    for (var i = 0; i < (selectors || []).length; i++) {
      try {
        if (el.matches(selectors[i])) return true;
      } catch (e) {}
    }
    return false;
  }

  function byOf(el, rule) {
    if (matchesAny(el, rule.by_role)) return 'role';
    if (matchesAny(el, rule.by_attr)) return 'attr';
    return 'text';
  }

  function hide(el, rule) {
    if (holdsContent(el)) return;
    if (!el.hasAttribute(ATTR)) {
      el.setAttribute(ATTR, rule.name);
      el.setAttribute(BY, byOf(el, rule));
    }
  }

  // What marks an element as the banner itself: an alert or live region, or a dismiss control inside it.
  function isBannerRoot(el) {
    return el.matches('[role="alert"], [aria-live]') || !!el.querySelector('button, [role="button"], [role="alert"], [aria-live]');
  }

  var INLINE = { SPAN: 1, A: 1, B: 1, STRONG: 1, EM: 1, I: 1, U: 1, SMALL: 1, LABEL: 1 };

  // The container of a text node that carries the phrase, or null. It is the INNERMOST element that is the banner: of the ancestors
  // whose whole text is the phrase, the closest one that holds the dismiss button or is an alert or live region; else the text's own block
  // element. Never the outermost wrapper: a wrapper that holds only the banner when the script runs may hold the feed a moment later.
  function containerOf(textNode, rule) {
    var data = norm(textNode.data);
    var leads = rule.phrases.map(function (p) {
      return lead(norm(p));
    });
    if (!leads.some(function (l) { return data.indexOf(l) >= 0; })) return null;
    var max = longest(rule);
    var fitting = [];
    var el = textNode.parentElement;
    for (var level = 0; el && level <= rule.levels; level++, el = el.parentElement) {
      if (NEVER[el.tagName]) break;
      var text = norm(el.textContent);
      if (text.length > max) break;
      if (fits(text, rule)) fitting.push(el);
    }
    if (!fitting.length) return null;
    for (var i = 0; i < fitting.length; i++) {
      if (isBannerRoot(fitting[i])) return fitting[i];
    }
    for (var j = 0; j < fitting.length; j++) {
      if (!INLINE[fitting[j].tagName]) return fitting[j];
    }
    return fitting[fitting.length - 1];
  }

  // Shows again what no longer is only the banner: its text grew past the phrase (the page rendered its content into the same element),
  // or it came to hold the page's content.
  function recheck() {
    var hiddenNow = document.querySelectorAll('[' + ATTR + ']');
    for (var i = 0; i < hiddenNow.length; i++) {
      var el = hiddenNow[i];
      var rule = null;
      config.adjustments.forEach(function (r) {
        if (r.name === el.getAttribute(ATTR)) rule = r;
      });
      if (!rule || !rule.phrases || !rule.phrases.length) continue;
      if (holdsContent(el) || !fits(norm(el.textContent), rule)) el.removeAttribute(ATTR);
    }
  }

  function scanTexts(root, rule) {
    var walker = document.createTreeWalker(root, 4 /* NodeFilter.SHOW_TEXT */);
    var node;
    while ((node = walker.nextNode())) {
      var c = containerOf(node, rule);
      if (c) hide(c, rule);
    }
  }

  function scanRule(root, rule) {
    (rule.selectors || []).forEach(function (sel) {
      try {
        var nodes = root.querySelectorAll ? root.querySelectorAll(sel) : [];
        for (var i = 0; i < nodes.length; i++) hide(nodes[i], rule);
      } catch (e) {}
    });
    if (rule.phrases && rule.phrases.length) {
      if (root.nodeType === 3) {
        var c = containerOf(root, rule);
        if (c) hide(c, rule);
      } else {
        // The primary match: an element that LinkedIn marks as an alert (or by a stable class) and whose whole text is the phrase.
        (rule.by_role || []).concat(rule.by_attr || []).forEach(function (sel) {
          try {
            var marked = [];
            if (root.matches && root.matches(sel)) marked.push(root);
            var inner = root.querySelectorAll ? root.querySelectorAll(sel) : [];
            for (var k = 0; k < inner.length; k++) marked.push(inner[k]);
            marked.forEach(function (m) {
              if (!NEVER[m.tagName] && fits(norm(m.textContent), rule)) hide(m, rule);
            });
          } catch (e) {}
        });
        scanTexts(root, rule);
      }
    }
  }

  function scan(root) {
    var at = root || document.documentElement;
    if (!at) return;
    config.adjustments.forEach(function (rule) {
      scanRule(at, rule);
    });
  }

  // What was hidden, by adjustment (the panel's /tab details).
  function status() {
    return config.adjustments.map(function (rule) {
      var els = document.querySelectorAll('[' + ATTR + '="' + rule.name + '"]');
      var by = [];
      for (var i = 0; i < els.length; i++) {
        var b = els[i].getAttribute(BY) || 'text';
        if (by.indexOf(b) < 0) by.push(b);
      }
      return { name: rule.name, hidden: els.length, by: by.sort() };
    });
  }

  function start() {
    var root = document.documentElement;
    if (!root) return false;
    var style = document.createElement('style');
    style.textContent = '[' + ATTR + ']{display:none !important}';
    root.appendChild(style);
    new MutationObserver(function (records) {
      records.forEach(function (r) {
        if (r.type === 'characterData') {
          scan(r.target);
          return;
        }
        for (var i = 0; i < r.addedNodes.length; i++) scan(r.addedNodes[i]);
      });
      recheck();
    }).observe(root, { childList: true, subtree: true, characterData: true });
    scan(root);
    return true;
  }

  var api = { scan: function () { scan(document.documentElement); }, status: status };

  // Only the top document: the host's initialization script reaches every frame on Windows.
  if (typeof window !== 'undefined' && window.top === window) {
    try {
      Object.defineProperty(window, config.global, { value: api, enumerable: false, configurable: false });
    } catch (e) {}
    // At document creation the root may not exist yet: wait for it.
    if (!start()) {
      var waiting = new MutationObserver(function () {
        if (start()) waiting.disconnect();
      });
      waiting.observe(document, { childList: true });
    }
  }
  return api;
}
