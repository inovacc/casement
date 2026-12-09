// LinkedIn conversations saved whole (operator, 2026-11-25: "Quiero guardar todos los mensajes de LinkedIn").
// Run in the LinkedIn tab on /messaging/ by `linkedin_inbox.rs`. Three entry points on window.__casementThread:
//   show(i)  brings conversation row i (in the list's order) on screen, so LinkedIn draws it;
//   open(i)  clicks row i and answers its participants' names (null when the row is not drawn yet);
//   read()   a promise: scrolls the open thread to its first message until it stops growing, then answers
//            {url, thread_id, title, profiles, messages: [{date, sender, time, text, links}]}.
// It presses nothing but a conversation row; it types nothing and sends nothing. The class names are those Murmur
// (inovacc/murmur extension/content.js) reads on the same page.
function casementThread(window) {
  'use strict';
  var document = window.document;
  var ROW = 'li.msg-conversation-listitem';
  var GROW_STILL = 4;
  var GROW_MS = 120000;
  var STEP_MS = 1500;

  function clean(s) {
    return String(s || '').replace(/\s+/g, ' ').trim();
  }
  function textOf(el) {
    return el ? clean(el.innerText || el.textContent) : '';
  }
  function first(el, selectors) {
    for (var i = 0; i < selectors.length; i++) {
      var f = el.querySelector(selectors[i]);
      if (f) return f;
    }
    return null;
  }
  function sleep(ms) {
    return new Promise(function (r) { setTimeout(r, ms); });
  }

  function rows() {
    return document.querySelectorAll(ROW);
  }
  function names(row) {
    return textOf(first(row, ['.msg-conversation-listitem__participant-names', '.msg-conversation-card__participant-names']));
  }

  function show(i) {
    var r = rows()[i];
    if (!r) return false;
    r.scrollIntoView({ block: 'center' });
    return true;
  }

  function open(i) {
    var r = rows()[i];
    if (!r) return null;
    var who = names(r);
    if (!who) return null;
    var target = first(r, ['.msg-conversation-listitem__link', '.msg-conversations-container__convo-item-link', '[tabindex="0"]', 'a']) || r;
    target.click();
    return who;
  }

  function list() {
    return document.querySelector('.msg-s-message-list');
  }
  function events() {
    return document.querySelectorAll('li.msg-s-message-list__event');
  }
  function scroller(el) {
    var at = el;
    while (at && at !== document.body) {
      if (at.scrollHeight > at.clientHeight + 2) return at;
      at = at.parentElement;
    }
    return el;
  }

  function messages() {
    var out = [];
    var date = '', sender = '', time = '';
    var all = events();
    for (var i = 0; i < all.length; i++) {
      var ev = all[i];
      var heading = ev.querySelector('.msg-s-message-list__time-heading, time.msg-s-message-list__time-heading');
      if (heading) date = textOf(heading);
      var name = ev.querySelector('.msg-s-message-group__name, .msg-s-event-listitem__name');
      if (name) sender = textOf(name);
      var stamp = ev.querySelector('.msg-s-message-group__timestamp, .msg-s-event-listitem__timestamp');
      if (stamp) time = textOf(stamp);
      var items = ev.querySelectorAll('.msg-s-event-listitem');
      if (!items.length) items = [ev];
      for (var k = 0; k < items.length; k++) {
        var body = items[k].querySelector('.msg-s-event-listitem__body, .msg-s-event__content, .msg-s-message-body');
        var links = [];
        var anchors = items[k].querySelectorAll('a[href]');
        for (var a = 0; a < anchors.length; a++) {
          var href = anchors[a].getAttribute('href');
          if (href && href.indexOf('/in/') < 0 && links.indexOf(href) < 0) links.push(href);
        }
        var text = textOf(body);
        if (!text && !links.length) continue;
        var m = { date: date, sender: sender, time: time, text: text };
        if (links.length) m.links = links;
        out.push(m);
      }
    }
    return out;
  }

  function header() {
    var title = textOf(first(document, ['.msg-entity-lockup__entity-title', '.msg-thread h2', '.msg-title-bar h2', '.msg-overlay-bubble-header__title']));
    var profiles = [];
    var bar = first(document, ['.msg-title-bar', '.msg-thread', '.msg-s-message-list-container']) || document;
    var anchors = bar.querySelectorAll('a[href*="/in/"]');
    for (var i = 0; i < anchors.length; i++) {
      var href = anchors[i].getAttribute('href').split('?')[0];
      if (profiles.indexOf(href) < 0) profiles.push(href);
    }
    return { title: title, profiles: profiles };
  }

  async function read() {
    var start = Date.now();
    while (!list() && Date.now() - start < 15000) await sleep(300);
    if (!list()) return { error: 'no open conversation' };
    var box = scroller(list());
    var last = -1, still = 0;
    // LinkedIn loads a thread 20 messages at a time, when its list is scrolled up: setting scrollTop alone left 15 of 493
    // threads at exactly 20 on 2026-11-25. So the first message is brought into view and the list told it scrolled.
    while (still < GROW_STILL && Date.now() - start < GROW_MS) {
      box.scrollTop = 0;
      var top = events()[0];
      if (top && top.scrollIntoView) top.scrollIntoView({ block: 'start' });
      try { box.dispatchEvent(new window.Event('scroll')); } catch (e) {}
      await sleep(STEP_MS);
      var n = events().length;
      if (n > last) { last = n; still = 0; } else still++;
    }
    var h = header();
    var path = window.location.pathname;
    var id = (path.match(/\/messaging\/thread\/([^/]+)/) || [])[1] || '';
    return { url: window.location.href, thread_id: decodeURIComponent(id), title: h.title, profiles: h.profiles, messages: messages() };
  }

  return { show: show, open: open, read: read, messages: messages };
}
